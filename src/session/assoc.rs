use foldhash::HashMap;
use std::rc::Rc;

use super::array::Elements;
use super::{Session, Variable};

// Store short values in their existing slots. Long values keep ownership of
// the String produced by expansion.
#[derive(Clone)]
enum Text {
    Inline { len: u8, bytes: [u8; 15] },
    Owned(String),
}

impl Text {
    fn new(s: String) -> Self {
        if s.len() > 15 {
            return Self::Owned(s);
        }
        let mut bytes = [0; 15];
        bytes[..s.len()].copy_from_slice(s.as_bytes());
        Self::Inline {
            len: s.len() as u8,
            bytes,
        }
    }

    fn assign(&mut self, value: &str) {
        if value.len() <= 15 {
            let mut bytes = [0; 15];
            bytes[..value.len()].copy_from_slice(value.as_bytes());
            *self = Self::Inline {
                len: value.len() as u8,
                bytes,
            };
        } else if let Self::Owned(s) = self {
            crate::session::copy_text(s, value);
        } else {
            *self = Self::Owned(value.to_owned());
        }
    }

    fn as_str(&self) -> &str {
        match self {
            Self::Owned(s) => s,
            Self::Inline { len, bytes } => {
                // Construction and append only copy complete UTF-8 strings.
                unsafe { std::str::from_utf8_unchecked(&bytes[..usize::from(*len)]) }
            }
        }
    }

    fn push_str(&mut self, suffix: &str) {
        match self {
            Self::Owned(s) => s.push_str(suffix),
            Self::Inline { len, bytes } if suffix.len() <= bytes.len() - usize::from(*len) => {
                let start = usize::from(*len);
                bytes[start..start + suffix.len()].copy_from_slice(suffix.as_bytes());
                *len += suffix.len() as u8;
            }
            _ => {
                let prefix = self.as_str();
                let mut s = String::with_capacity(prefix.len() + suffix.len());
                s.push_str(prefix);
                s.push_str(suffix);
                *self = Self::Owned(s);
            }
        }
    }
}

impl Default for Text {
    fn default() -> Self {
        Self::Inline {
            len: 0,
            bytes: [0; 15],
        }
    }
}

// Bash enumerates the initial 1024 buckets in ascending order and visits the
// newest key first within a bucket. Keep ordinary lookup independent of this
// presentation order, including for keys containing spaces or shell syntax.
#[derive(Clone, Default)]
pub(crate) struct Associative {
    // Value slots survive ordinary inserts, overwrites and removals.
    entries: HashMap<String, usize>,
    values: Vec<(Text, usize)>,
    vacant: Vec<usize>,
    serial: usize,
    order: std::cell::OnceCell<Order>,
    // Lookup capacity after the table was last sized. Removal markers can
    // use up the spare part while the entry count stays the same.
    sized: usize,
}

#[derive(Clone)]
struct Order {
    slots: Vec<(u32, usize)>,
    keys: std::cell::OnceCell<Vec<String>>,
    edits: std::cell::Cell<u8>,
}

impl Order {
    fn editable(cache: &mut std::cell::OnceCell<Self>) -> Option<&mut Self> {
        // Drop the index in a bulk update so repeated Vec::insert cannot become quadratic.
        let edits = cache.get()?.edits.get();
        if edits >= 2 {
            cache.take();
            return None;
        }
        let order = cache.get_mut()?;
        order.edits.set(edits + 1);
        Some(order)
    }
}

fn bucket(key: &str) -> u32 {
    key.bytes().fold(2166136261u32, |hash, c| {
        hash.wrapping_mul(16777619) ^ (c as libc::c_char as u32)
    }) & 1023
}

impl Associative {
    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(|&i| self.values[i].0.as_str())
    }

    pub(super) fn append_value(&mut self, key: &str, suffix: &str) -> bool {
        let Some(&i) = self.entries.get(key) else {
            return false;
        };
        self.values[i].0.push_str(suffix);
        true
    }

    pub(super) fn set_borrowed(&mut self, key: &str, value: &str) {
        if let Some(&slot) = self.entries.get(key) {
            self.values[slot].0.assign(value);
            return;
        }
        self.insert(key.to_owned(), value.to_owned());
    }

    pub(super) fn insert(&mut self, key: String, value: String) {
        use std::collections::hash_map::Entry;
        // A growing table or value list frees its previous block. Darwin keeps
        // freed 64 KiB to 2 MiB blocks dirty, so map the replacement directly.
        let _pages = crate::TransientPages::enter(
            self.values.len() >= 1024
                && (self.entries.len() == self.entries.capacity()
                    || self.values.len() == self.values.capacity()),
        );
        // Replacing keys at a steady count fills the table with removal
        // markers. Once none remain spare, hashbrown doubles a table more than
        // half full. Rebuild it at its current size while at least 3/8 of the
        // slots stay free, so a rolling window keeps one table.
        let spare = self.entries.capacity();
        self.sized = self.sized.max(spare);
        if spare == self.entries.len() && self.sized >= 1024 && spare <= self.sized / 8 * 5 {
            if let Some(&slot) = self.entries.get(key.as_str()) {
                self.values[slot].0 = Text::new(value);
                return;
            }
            let mut table = HashMap::with_capacity_and_hasher(self.sized, Default::default());
            table.extend(self.entries.drain());
            self.entries = table;
        }
        // Expanding a long prefix followed by a short suffix can double the
        // String's capacity. A stored key is immutable for its entire lifetime.
        let value = Text::new(value);
        let spare = key.capacity() - key.len();
        let key = if spare >= 64 && spare >= key.len() / 2 {
            if let Some(&slot) = self.entries.get(key.as_str()) {
                self.values[slot].0 = value;
                return;
            }
            key.as_str().to_owned()
        } else {
            key
        };
        match self.entries.entry(key) {
            Entry::Occupied(entry) => self.values[*entry.get()].0 = value,
            Entry::Vacant(entry) => {
                let slot = if let Some(i) = self.vacant.pop() {
                    self.values[i] = (value, self.serial);
                    i
                } else {
                    self.values.push((value, self.serial));
                    self.values.len() - 1
                };
                self.serial += 1;
                if let Some(order) = Order::editable(&mut self.order) {
                    let group = bucket(entry.key());
                    let at = order.slots.partition_point(|&(b, _)| b < group);
                    order.slots.insert(at, (group, slot));
                    if let Some(keys) = order.keys.get_mut() {
                        keys.insert(at, entry.key().clone());
                    }
                }
                entry.insert(slot);
            }
        }
    }

    pub(super) fn remove(&mut self, key: &str) {
        let Some(slot) = self.entries.remove(key) else {
            return;
        };
        if slot + 1 == self.values.len() {
            self.values.pop();
        } else {
            self.values[slot].0 = Text::default();
            self.vacant.push(slot);
        }
        // A long-lived map may keep just a few entries after a bulk deletion.
        // Repack its remaining value slots at geometric intervals.
        if self.values.capacity() >= 128 && self.len() < self.values.capacity() / 4 {
            // Iterating the hash table visits empty buckets too. Reduce its
            // capacity at the same intervals so each later scan gets smaller.
            self.entries.shrink_to_fit();
            self.sized = self.entries.capacity();
            let mut values = Vec::with_capacity(self.len());
            for index in self.entries.values_mut() {
                values.push(std::mem::take(&mut self.values[*index]));
                *index = values.len() - 1;
            }
            self.values = values;
            self.vacant = Vec::new();
            self.order.take();
        } else if let Some(order) = Order::editable(&mut self.order) {
            let group = bucket(key);
            let start = order.slots.partition_point(|&(b, _)| b < group);
            let offset = order.slots[start..]
                .iter()
                .position(|&(_, i)| i == slot)
                .expect("ordered associative slot");
            order.slots.remove(start + offset);
            if let Some(keys) = order.keys.get_mut() {
                keys.remove(start + offset);
            }
        }
    }

    fn order(&self) -> &Order {
        let order = self.order.get_or_init(|| {
            let mut slots: Vec<_> = self
                .entries
                .iter()
                .map(|(key, &i)| (bucket(key), i))
                .collect();
            slots.sort_unstable_by_key(|&(group, i)| (group, std::cmp::Reverse(self.values[i].1)));
            Order {
                slots,
                keys: Default::default(),
                edits: Default::default(),
            }
        });
        order.edits.set(0);
        order
    }

    pub(super) fn ordered_keys(&self) -> &[String] {
        let order = self.order();
        order.keys.get_or_init(|| {
            let mut positions = vec![0; self.values.len()];
            for (position, &(_, slot)) in order.slots.iter().enumerate() {
                positions[slot] = position;
            }
            let mut keys = vec![String::new(); self.len()];
            for (key, &slot) in &self.entries {
                keys[positions[slot]] = key.clone();
            }
            keys
        })
    }

    pub(super) fn ordered_values(&self) -> impl ExactSizeIterator<Item = &str> {
        self.order()
            .slots
            .iter()
            .map(|&(_, i)| self.values[i].0.as_str())
    }

    pub(super) fn join_values(&self, separator: &str) -> String {
        let mut values = self.ordered_values();
        let Some(first) = values.next() else {
            return String::new();
        };
        // The values can differ greatly in length. Bound the speculative part
        // of the reservation; the separators and first value are always needed.
        let capacity = first.len()
            + values.len() * separator.len()
            + values.len().saturating_mul(first.len()).min(4096);
        let mut text = String::with_capacity(capacity);
        text.push_str(first);
        if first.len() != 1 || separator.len() > 4 {
            for value in values {
                text.push_str(separator);
                text.push_str(value);
            }
            return text;
        }

        fn append<'a, const N: usize>(
            text: &mut Vec<u8>,
            sep: [u8; N],
            values: impl Iterator<Item = &'a str>,
        ) {
            for value in values {
                text.extend_from_slice(&sep);
                match value.as_bytes() {
                    [byte] => text.push(*byte),
                    other => text.extend_from_slice(other),
                }
            }
        }
        // Every branch writes complete UTF-8 separator and value strings.
        let mut bytes = text.into_bytes();
        match separator.as_bytes() {
            [] => append(&mut bytes, [], values),
            [a] => append(&mut bytes, [*a], values),
            [a, b] => append(&mut bytes, [*a, *b], values),
            [a, b, c] => append(&mut bytes, [*a, *b, *c], values),
            [a, b, c, d] => append(&mut bytes, [*a, *b, *c, *d], values),
            _ => unreachable!(),
        }
        unsafe { String::from_utf8_unchecked(bytes) }
    }

    pub(super) fn ordered(&self) -> impl ExactSizeIterator<Item = (&str, &str)> {
        self.ordered_keys()
            .iter()
            .map(String::as_str)
            .zip(self.ordered_values())
    }
}

impl Variable {
    pub(super) fn associative(&self) -> Option<&Associative> {
        match self.elements.as_deref()? {
            Elements::Associative(map) => Some(map),
            _ => None,
        }
    }

    pub(super) fn make_associative(&mut self) -> Result<&mut Associative, &'static str> {
        if self.elements.is_none() {
            self.revive_dynamic = false;
            self.dynamic = false;
            let mut map = Associative::default();
            if let Some(value) = self.scalar_mut().take() {
                map.insert("0".into(), value);
                self.array_assigned = true;
            }
            self.elements = Some(Rc::new(Elements::Associative(map)));
        }
        match Rc::make_mut(self.elements.as_mut().unwrap()) {
            Elements::Associative(map) => Ok(map),
            _ => Err("cannot convert indexed to associative array"),
        }
    }
}

impl Session {
    pub(super) fn live_table(&self, name: &str) -> bool {
        matches!(name, "BASH_ALIASES" | "BASH_CMDS")
            && self.variables.get(name).is_none_or(|v| v.dynamic)
    }

    pub(super) fn table_snapshot(&self, name: &str) -> Associative {
        let mut map = Associative::default();
        if name == "BASH_ALIASES" {
            if let Some(aliases) = &self.aliases.0 {
                for (key, value) in aliases.iter() {
                    map.insert(key.clone(), value.clone());
                }
            }
        } else {
            for (key, value) in self.hashes.items() {
                map.insert(key.into(), value.into());
            }
        }
        map
    }

    pub fn is_associative(&self, name: &str) -> bool {
        let Ok(resolved) = self.reference_name(name) else {
            return false;
        };
        let name = resolved.as_ref();
        self.live_table(name)
            || self
                .variables
                .get(name)
                .and_then(Variable::associative)
                .is_some()
    }

    pub fn assoc_value(&self, name: &str, key: &str) -> Option<&str> {
        let resolved = self.reference_name(name).ok()?;
        let name = resolved.as_ref();
        if self.live_table(name) {
            return if name == "BASH_ALIASES" {
                self.aliases.get(key)
            } else {
                self.hashes.path_value(key)
            };
        }
        self.variables.get(name)?.associative()?.get(key)
    }

    pub(crate) fn begin_assoc_append(&mut self, name: &str) {
        if let Some(var) = self.variables.value_mut(name, false) {
            var.mark_declared();
            var.array_assigned = true;
        }
    }

    pub(crate) fn append_assoc_item(
        &mut self,
        name: &str,
        key: String,
        value: String,
        concat: bool,
    ) -> Result<(), &'static str> {
        if concat && self.append_element_text(name, super::array::Element::Key(&key), &value) {
            return Ok(());
        }
        let old = concat.then(|| self.assoc_value(name, &key)).flatten();
        let value = if self.integer(name) {
            let old = old.map(str::to_owned);
            self.integer_value(old.as_deref(), &value, concat)?
        } else if let Some(old) = old {
            old.to_owned() + &value
        } else {
            value
        };
        self.assign_key(name, key, value)
    }

    pub(crate) fn stored_assoc(&self, name: &str) -> Option<&Associative> {
        if self.live_table(name) {
            return None;
        }
        let var = self.variables.get(name)?;
        if var.dynamic || var.nameref {
            return None;
        }
        let Some(Elements::Associative(map)) = var.elements.as_deref() else {
            return None;
        };
        Some(map)
    }

    pub(crate) fn assign_existing_assoc(&mut self, name: &str, key: &str, value: &str) -> bool {
        if self.allexport
            || self.live_table(name)
            || !Self::ordinary_assignment(name)
            || Self::builtin_readonly(name)
        {
            return false;
        }
        let Some(var) = self.variables.get(name) else {
            return false;
        };
        if var.readonly
            || var.nameref
            || var.integer
            || var.dynamic
            || var.revive_dynamic
            || var.exported
            || var.letter_case.is_some()
            || !matches!(var.elements.as_deref(), Some(Elements::Associative(_)))
        {
            return false;
        }
        let var = self.variables.value_mut(name, false).unwrap();
        if let Ok(map) = var.make_associative() {
            map.set_borrowed(key, value);
            var.array_assigned = true;
            return true;
        }
        false
    }

    pub fn assign_key(
        &mut self,
        name: &str,
        key: String,
        value: String,
    ) -> Result<(), &'static str> {
        let resolved = self.reference_name(name)?;
        let name = resolved.as_ref();
        if self.readonly(name) {
            return Err(crate::session::READONLY);
        }
        if self.live_table(name) {
            if name == "BASH_ALIASES" {
                return self.aliases.insert(&key, &value);
            }
            self.hashes.bind_path(key, value);
            return Ok(());
        }
        let value = self.convert_case(value, self.variables.get(name).and_then(|v| v.letter_case));
        let var = self
            .variables
            .value_mut(name, false)
            .ok_or("missing associative array")?;
        let sets_limit = name == "HISTSIZE" && key == "0";
        var.make_associative()?.insert(key, value);
        var.array_assigned = true;
        if sets_limit {
            self.array_assignment_effects(name);
        } else {
            self.refresh_binding_setting(name);
        }
        Ok(())
    }

    pub(super) fn wait_key(&mut self, source: &str) -> Result<String, &'static str> {
        let Some((prefix, tail)) = crate::parser::tilde_prefix(source, false) else {
            return crate::arithmetic::data_key(source, self);
        };
        // Only the original, unquoted tilde prefix undergoes home lookup.
        // Parameter values and the remainder of the key stay in the data evaluator.
        let captured = std::cell::Cell::new(None);
        let mut key = crate::word::tilde(
            prefix,
            &crate::expansion::Expansion::new(self, 0, &captured),
        );
        if !tail.is_empty() {
            key.push_str(&crate::arithmetic::data_key(tail, self)?);
        }
        if key.is_empty() {
            Err("bad array subscript")
        } else {
            Ok(key)
        }
    }

    pub fn subscript_key(&mut self, source: &str) -> Result<String, &'static str> {
        let captured = std::cell::Cell::new(None);
        crate::expansion::Expansion::new(self, 0, &captured)
            .key(source)
            .map_err(|_| "bad array subscript")
    }

    pub(super) fn remove_key(&mut self, name: &str, key: &str) {
        if let Some(var) = self.variables.value_mut(name, false)
            && let Some(elements) = &mut var.elements
            && let super::array::Elements::Associative(map) = std::rc::Rc::make_mut(elements)
        {
            map.remove(key);
            if key == "0" {
                self.unset_history_size(name);
            }
            self.refresh_binding_setting(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Associative;

    #[test]
    fn joining_mixed_values_preserves_empty_fields_and_utf8() {
        let mut map = Associative::default();
        assert_eq!(map.join_values("🐚"), "");
        for (key, value) in [
            ("a", "x"),
            ("b", ""),
            ("c", "魚🐚"),
            ("d", "a longer value than the inline slot"),
        ] {
            map.insert(key.into(), value.into());
        }
        for initial in ["x", "長い", ""] {
            let first = map.ordered_keys()[0].clone();
            map.insert(first, initial.into());
            let values: Vec<_> = map.ordered_values().collect();
            for separator in ["", ":", "é", "あ", "🐚", "long separator"] {
                assert_eq!(map.join_values(separator), values.join(separator));
            }
        }
    }

    #[test]
    fn oversized_key_buffers_are_released_on_insert_and_overwrite() {
        let mut map = Associative::default();
        let mut key = String::with_capacity(32768);
        key.push('短');
        map.insert(key, "second".into());
        let (name, _) = map.entries.get_key_value("短").unwrap();
        assert!(name.capacity() < 64);
        let _ = map.ordered_keys();
        let mut same = String::with_capacity(32768);
        same.push('短');
        map.insert(same, "third".into());
        assert_eq!(map.ordered().collect::<Vec<_>>(), [("短", "third")]);
    }

    #[test]
    fn appending_multibyte_values_across_the_inline_boundary_preserves_order() {
        let mut map = Associative::default();
        map.insert("k".into(), "界".repeat(4));
        assert_eq!(map.ordered_values().next(), Some("界界界界"));
        assert!(map.append_value("k", "界"));
        let saved = map.clone();
        assert!(map.append_value("k", "é"));
        assert_eq!(map.ordered_values().next(), Some("界界界界界é"));
        assert_eq!(saved.get("k"), Some("界界界界界"));
        map.remove("k");
        map.insert("other".into(), "".into());
        assert_eq!(map.ordered().collect::<Vec<_>>(), [("other", "")]);
    }

    #[test]
    fn rolling_replacement_keeps_the_table_size() {
        let mut map = Associative::default();
        for i in 0..8192 {
            map.insert(format!("k{i}"), i.to_string());
        }
        let sized = map.entries.capacity();
        for i in 8192..8192 * 9 {
            map.remove(&format!("k{}", i - 8192));
            map.insert(format!("k{i}"), i.to_string());
            assert!(map.entries.capacity() <= sized);
        }
        assert_eq!(map.len(), 8192);
        assert_eq!(map.get("k73727"), Some("73727"));
        assert_eq!(map.get("k65535"), None);
        let keys: Vec<_> = map
            .ordered()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
        assert_eq!(keys.len(), 8192);
        assert!(keys.iter().all(|(k, v)| k[1..] == **v));
    }

    #[test]
    fn bulk_removal_releases_the_key_table_alongside_value_slots() {
        let mut map = Associative::default();
        for i in 0..4096 {
            map.insert(i.to_string(), i.to_string());
        }
        for i in 8..4096 {
            map.remove(&i.to_string());
        }
        assert_eq!(map.len(), 8);
        assert!(map.entries.capacity() <= 128);
        for (key, value) in map.ordered() {
            assert_eq!(key, value);
        }
    }
}

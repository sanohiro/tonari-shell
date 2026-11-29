use foldhash::fast::RandomState;
use indexmap::IndexMap;
use std::rc::Rc;

use super::array::Elements;
use super::{Session, Variable};

// Bash enumerates the initial 1024 buckets in ascending order and visits the
// newest key first within a bucket. Keep ordinary lookup independent of this
// presentation order, including for keys containing spaces or shell syntax.
#[derive(Clone, Default)]
pub(crate) struct Associative {
    entries: IndexMap<String, (String, usize), RandomState>,
    serial: usize,
    order: std::cell::OnceCell<Order>,
}

#[derive(Clone)]
struct Order {
    slots: Vec<(u32, usize)>,
    edits: std::cell::Cell<u8>,
}

impl Order {
    fn editable(cache: &mut std::cell::OnceCell<Self>) -> Option<&mut Self> {
        // Keep a short insert/remove sequence cheap between listings. Drop the
        // index in a bulk update so repeated Vec::insert cannot become quadratic.
        let edits = cache.get()?.edits.get();
        if edits >= 2 {
            cache.take();
            return None;
        }
        let order = cache.get_mut()?;
        order.edits.set(edits + 1);
        Some(order)
    }

    fn position(&self, key: &str, index: usize) -> usize {
        let group = bucket(key);
        let start = self.slots.partition_point(|&(b, _)| b < group);
        start
            + self.slots[start..]
                .iter()
                .position(|&(_, i)| i == index)
                .expect("ordered associative entry")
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

    pub(super) fn get(&self, key: &str) -> Option<&String> {
        self.entries.get(key).map(|(value, _)| value)
    }

    pub(super) fn get_mut(&mut self, key: &str) -> Option<&mut String> {
        self.entries.get_mut(key).map(|(value, _)| value)
    }

    pub(super) fn insert(&mut self, key: String, value: String) {
        use indexmap::map::Entry;
        match self.entries.entry(key) {
            Entry::Occupied(mut entry) => entry.get_mut().0 = value,
            Entry::Vacant(entry) => {
                if let Some(order) = Order::editable(&mut self.order) {
                    let group = bucket(entry.key());
                    let at = order.slots.partition_point(|&(b, _)| b < group);
                    order.slots.insert(at, (group, entry.index()));
                }
                entry.insert((value, self.serial));
                self.serial += 1;
            }
        }
    }

    pub(super) fn remove(&mut self, key: &str) {
        let Some((removed, _, _)) = self.entries.swap_remove_full(key) else {
            return;
        };
        let capacity = self.entries.capacity();
        if capacity >= 128 && self.entries.len() < capacity / 4 {
            self.entries.shrink_to_fit();
            self.order.take();
            return;
        }
        if let Some(order) = Order::editable(&mut self.order) {
            let at = order.position(key, removed);
            order.slots.remove(at);
            // The final dense entry now occupies the removed index.
            if let Some((moved, _)) = self.entries.get_index(removed) {
                let at = order.position(moved, self.entries.len());
                order.slots[at].1 = removed;
            }
        }
    }

    pub(super) fn ordered(&self) -> impl ExactSizeIterator<Item = (&str, &str)> {
        let order = self.order.get_or_init(|| {
            let mut slots: Vec<_> = self
                .entries
                .keys()
                .enumerate()
                .map(|(i, k)| (bucket(k), i))
                .collect();
            slots.sort_unstable_by_key(|&(group, i)| (group, std::cmp::Reverse(self.entries[i].1)));
            Order {
                slots,
                edits: Default::default(),
            }
        });
        order.edits.set(0);
        order.slots.iter().map(|&(_, i)| {
            let (key, (value, _)) = self
                .entries
                .get_index(i)
                .expect("ordered associative entry");
            (key.as_str(), value.as_str())
        })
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
        self.variables
            .get(name)?
            .associative()?
            .get(key)
            .map(String::as_str)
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
        var.make_associative()?.insert(key, value);
        var.array_assigned = true;
        self.refresh_binding_setting(name);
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
            self.refresh_binding_setting(name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Associative;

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

// The upstream crate exposes the LC_TIME values as pointer-rich Rust slices.
// Intern their strings and lists once so the static PIE only needs offsets.
use pure_rust_locales::{Locale, locale_match};
use std::{
    collections::{BTreeSet, HashMap},
    env,
    fmt::Write,
    fs,
    path::PathBuf,
};

#[derive(Default)]
struct Tables {
    ids: HashMap<&'static str, u16>,
    lists: HashMap<Vec<u16>, u16>,
}

struct Packed {
    text: String,
    entries: Vec<[u8; 3]>,
    lists: Vec<[u8; 3]>,
}

fn span(start: usize, len: usize) -> [u8; 3] {
    let [lo, hi] = u16::try_from(start)
        .expect("locale table offset")
        .to_le_bytes();
    [lo, hi, u8::try_from(len).expect("locale span length")]
}

// The input is longest first. Keep only words that do not already occur in
// a longer one, then join words with overlapping UTF-8 suffixes and prefixes.
fn text_pool(items: &[(&str, u16)]) -> String {
    let mut suffixes = BTreeSet::new();
    let mut words = BTreeSet::new();
    for &(word, _) in items {
        // A prefix of a suffix of an earlier word occurs inside that word.
        if word.is_empty()
            || suffixes
                .range(word..)
                .next()
                .is_some_and(|s: &&str| s.starts_with(word))
        {
            continue;
        }
        words.insert(word);
        suffixes.extend(word.char_indices().map(|(i, _)| &word[i..]));
    }

    let mut text = String::new();
    while let Some(mut word) = words.pop_first() {
        text.push_str(word);
        loop {
            let next = word.char_indices().skip(1).find_map(|(i, _)| {
                let suffix = &word[i..];
                let next = *words.range(suffix..).next()?;
                next.starts_with(suffix).then_some((next, suffix.len()))
            });
            let Some((next, overlap)) = next else { break };
            words.remove(next);
            text.push_str(&next[overlap..]);
            word = next;
        }
    }
    text
}

impl Tables {
    fn intern(&mut self, s: &'static str) -> u16 {
        let next = self.ids.len();
        *self
            .ids
            .entry(s)
            .or_insert_with(|| u16::try_from(next).unwrap())
    }

    fn pack(&self) -> Packed {
        let mut items: Vec<_> = self.ids.iter().map(|(&s, &id)| (s, id)).collect();
        items.sort_unstable_by_key(|&(s, id)| (std::cmp::Reverse(s.len()), id));
        let text = text_pool(&items);
        let mut slices = vec![[0; 3]; items.len()];
        for (word, id) in items {
            let start = text.find(word).expect("locale string in packed text");
            slices[usize::from(id)] = span(start, word.len());
        }
        // Short weekday/month/format lists can be slices of longer lists.
        // Pack longest first and leave a start and length for each distinct list.
        let mut lists: Vec<_> = self.lists.iter().collect();
        lists.sort_unstable_by_key(|&(ids, &id)| (std::cmp::Reverse(ids.len()), id));
        let mut packed = Vec::new();
        let mut ranges = vec![[0; 3]; lists.len()];
        for (ids, &id) in lists {
            let start = if ids.is_empty() {
                0
            } else if let Some(start) = packed.windows(ids.len()).position(|w| w == ids) {
                start
            } else {
                let overlap = (1..=ids.len().min(packed.len()))
                    .rev()
                    .find(|&n| packed.ends_with(&ids[..n]))
                    .unwrap_or(0);
                let start = packed.len() - overlap;
                packed.extend_from_slice(&ids[overlap..]);
                start
            };
            ranges[usize::from(id)] = span(start, ids.len());
        }
        let entries = packed
            .into_iter()
            .map(|id| slices[usize::from(id)])
            .collect();
        Packed {
            text,
            entries,
            lists: ranges,
        }
    }

    fn list(&mut self, values: &[&'static str]) -> u16 {
        let ids = values.iter().map(|s| self.intern(s)).collect();
        let next = self.lists.len();
        *self
            .lists
            .entry(ids)
            .or_insert_with(|| u16::try_from(next).expect("locale list id"))
    }
}

fn main() {
    println!("cargo:rerun-if-changed=names.txt");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    let mut tables = Tables::default();
    let mut records = Vec::new();
    let mut record_ids = HashMap::new();
    let mut locale_rows = Vec::new();
    let mut fields = Vec::new();
    let mut numeric_names = String::new();
    let mut numeric_offsets = vec![0u16];
    let mut numeric_kinds = Vec::new();
    let mut profiles = Vec::new();
    let mut previous = "";
    for name in include_str!("names.txt").lines() {
        assert!(name > previous, "locale names must be unique and sorted");
        previous = name;
        let locale: Locale = name.parse().unwrap();
        numeric_names.push_str(name);
        numeric_offsets.push(u16::try_from(numeric_names.len()).unwrap());
        let profile = (
            locale_match!(locale => LC_NUMERIC::DECIMAL_POINT),
            locale_match!(locale => LC_NUMERIC::THOUSANDS_SEP),
            locale_match!(locale => LC_NUMERIC::GROUPING),
        );
        let id = profiles
            .iter()
            .position(|p| p == &profile)
            .unwrap_or_else(|| {
                profiles.push(profile);
                profiles.len() - 1
            });
        numeric_kinds.push(u8::try_from(id).unwrap());
        let mut row = Vec::new();
        macro_rules! field {
            ($id:ident, $value:expr) => {{
                if records.is_empty() {
                    fields.push(stringify!($id));
                }
                row.push(tables.list($value));
            }};
        }
        field!(Abday, locale_match!(locale => LC_TIME::ABDAY));
        field!(Day, locale_match!(locale => LC_TIME::DAY));
        field!(Abmon, locale_match!(locale => LC_TIME::ABMON));
        field!(Mon, locale_match!(locale => LC_TIME::MON));
        field!(
            AbAltMon,
            locale_match!(locale => LC_TIME::AB_ALT_MON).unwrap_or_default()
        );
        field!(
            AltMon,
            locale_match!(locale => LC_TIME::ALT_MON).unwrap_or_default()
        );
        field!(AmPm, locale_match!(locale => LC_TIME::AM_PM));
        field!(
            AltDigits,
            locale_match!(locale => LC_TIME::ALT_DIGITS).unwrap_or_default()
        );
        field!(
            Era,
            locale_match!(locale => LC_TIME::ERA).unwrap_or_default()
        );
        field!(
            EraDFmt,
            locale_match!(locale => LC_TIME::ERA_D_FMT).as_slice()
        );
        field!(
            EraDTFmt,
            locale_match!(locale => LC_TIME::ERA_D_T_FMT).as_slice()
        );
        field!(
            EraTFmt,
            locale_match!(locale => LC_TIME::ERA_T_FMT).as_slice()
        );
        field!(DFmt, &[locale_match!(locale => LC_TIME::D_FMT)]);
        // pure-rust-locales 0.8.2 carries the older French d_t_fmt.
        // Modern fr_FR uses %Z only in date_fmt. The euro variant copies LC_TIME.
        let datetime = match locale {
            Locale::fr_FR | Locale::fr_FR_euro => "%a %d %b %Y %T",
            _ => locale_match!(locale => LC_TIME::D_T_FMT),
        };
        field!(DTFmt, &[datetime]);
        field!(TFmt, &[locale_match!(locale => LC_TIME::T_FMT)]);
        field!(TFmtAmpm, &[locale_match!(locale => LC_TIME::T_FMT_AMPM)]);
        let index = *record_ids.entry(row).or_insert_with_key(|row| {
            let index = records.len();
            records.push(row.clone());
            index
        });
        locale_rows.push(u16::try_from(index).unwrap());
    }
    let Packed {
        text,
        entries,
        lists: ranges,
    } = tables.pack();
    fs::write(out.join("text"), text).unwrap();
    let mut code = String::new();
    let posix = include_str!("names.txt")
        .lines()
        .position(|s| s == "POSIX")
        .unwrap();
    writeln!(code, "pub const POSIX: Locale = Locale({posix});").unwrap();
    writeln!(
        code,
        "#[derive(Clone, Copy)] pub enum Field {{ {} }}",
        fields.join(", ")
    )
    .unwrap();
    let mut lists = Vec::new();
    let mut field_offsets = Vec::new();
    let mut compact = vec![Vec::with_capacity(fields.len()); records.len()];
    for column in 0..fields.len() {
        field_offsets.push(u16::try_from(lists.len()).unwrap());
        let mut column_lists = Vec::new();
        for (i, record) in records.iter().enumerate() {
            let list = record[column];
            let id = column_lists
                .iter()
                .position(|&v| v == list)
                .unwrap_or_else(|| {
                    column_lists.push(list);
                    column_lists.len() - 1
                });
            compact[i].push(u8::try_from(id).expect("too many distinct lists for one field"));
        }
        lists.extend(column_lists.into_iter().map(|id| ranges[usize::from(id)]));
    }
    writeln!(
        code,
        "static RECORDS: &[[u8; {}]] = &{compact:?};",
        fields.len()
    )
    .unwrap();
    writeln!(code, "static FIELD_OFFSETS: &[u16] = &{field_offsets:?};").unwrap();
    writeln!(code, "static LISTS: &[[u8; 3]] = &{lists:?};").unwrap();
    writeln!(code, "static LOCALE_ROWS: &[u16] = &{locale_rows:?};").unwrap();
    writeln!(code, "static ENTRIES: &[[u8; 3]] = &{entries:?};").unwrap();
    fs::write(out.join("tables.rs"), code).unwrap();
    let mut numeric = format!(
        "const NAMES: &str = {numeric_names:?};\nconst OFFSETS: &[u16] = &{numeric_offsets:?};\nconst KINDS: &[u8] = &{numeric_kinds:?};\nconst PROFILES: &[Numeric] = &[\n"
    );
    for (decimal, separator, groups) in profiles {
        let groups: Vec<u8> = groups
            .iter()
            .copied()
            .take_while(|&n| n > 0)
            .map(|n| u8::try_from(n).unwrap())
            .collect();
        writeln!(
            numeric,
            "Numeric {{ decimal: {decimal:?}, separator: {separator:?}, groups: &{groups:?} }},"
        )
        .unwrap();
    }
    numeric.push_str("];");
    fs::write(out.join("numeric.rs"), numeric).unwrap();
}

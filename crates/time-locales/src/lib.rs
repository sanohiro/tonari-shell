include!(concat!(env!("OUT_DIR"), "/tables.rs"));
static TEXT: &str = include_str!(concat!(env!("OUT_DIR"), "/text"));

fn range([lo, hi, len]: [u8; 3]) -> std::ops::Range<usize> {
    let start = usize::from(u16::from_le_bytes([lo, hi]));
    start..start + usize::from(len)
}

fn text(entry: &[u8; 3]) -> &'static str {
    &TEXT[range(*entry)]
}

#[derive(Clone, Copy)]
pub struct Locale(usize);

impl Locale {
    pub fn find(name: &str) -> Option<Self> {
        numeric::index(name).map(Self)
    }

    fn entries(self, field: Field) -> &'static [[u8; 3]] {
        let column = field as usize;
        let id = RECORDS[usize::from(LOCALE_ROWS[self.0])][column];
        let list = LISTS[usize::from(FIELD_OFFSETS[column]) + usize::from(id)];
        &ENTRIES[range(list)]
    }

    pub fn get(self, field: Field, index: usize) -> Option<&'static str> {
        self.entries(field).get(index).map(text)
    }

    pub fn values(self, field: Field) -> impl Iterator<Item = &'static str> {
        self.entries(field).iter().map(text)
    }
}

// Keep the much larger LC_TIME data independently removable by the linker.
pub mod numeric {
    #[derive(Clone, Copy)]
    pub struct Numeric {
        pub decimal: &'static str,
        pub separator: &'static str,
        pub groups: &'static [u8],
    }
    pub const C: Numeric = Numeric {
        decimal: ".",
        separator: "",
        groups: &[],
    };
    include!(concat!(env!("OUT_DIR"), "/numeric.rs"));

    pub fn find(name: &str) -> Numeric {
        index(name).map_or(C, |i| PROFILES[usize::from(KINDS[i])])
    }

    pub(super) fn index(name: &str) -> Option<usize> {
        let normalized;
        let name = if let Some((base, codeset)) = name.split_once('.') {
            if let Some((_, modifier)) = codeset.split_once('@') {
                normalized = format!("{base}@{modifier}");
                &normalized
            } else {
                base
            }
        } else {
            name
        };
        match name {
            "" | "C" => return None,
            _ => {}
        }
        let mut lo = 0;
        let mut hi = KINDS.len();
        while lo < hi {
            let mid = (lo + hi) / 2;
            let candidate = &NAMES[usize::from(OFFSETS[mid])..usize::from(OFFSETS[mid + 1])];
            match candidate.cmp(name) {
                std::cmp::Ordering::Equal => return Some(mid),
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        None
    }
}

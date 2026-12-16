// Darwin collation keys for ASCII characters have one weight per level:
// `wcsxfrm_l("a-b")` is L1(a) L1(-) L1(b) 1 L2(...) 1 L3(...) 1 L4(...).
// Comparing those weights level by level reproduces `wcscoll_l` without the
// locale's per-character chain search, unless a multi-character collating
// element starts at one of the characters (Czech "ch", Hungarian "dzs",
// Arabic "u064B"). Those elements are listed only in the locale's LC_COLLATE
// file, so the table reads that file's chain list and leaves every ASCII
// character that starts one to the C library. The file's ASCII weights must
// equal the live `wcsxfrm_l` keys, which ties the file to the loaded locale.
use std::cmp::Ordering;
use std::ffi::{CStr, CString};
use std::fs::File;
use std::os::unix::fs::FileExt;
use std::sync::{Arc, Mutex};

const LEVELS: usize = 4;

pub(crate) struct AsciiCollation {
    // weights[level][byte]; zero marks a byte that must use the C library.
    weights: [[u32; 128]; LEVELS],
}

unsafe extern "C" {
    fn wcsxfrm_l(
        dest: *mut libc::wchar_t,
        src: *const libc::wchar_t,
        len: libc::size_t,
        locale: libc::locale_t,
    ) -> libc::size_t;
}

// The "DARWIN 1.0" LC_COLLATE layout of Apple Libc (locale/FreeBSD/collate.h):
// version (12 bytes), header version (12), collate_info_t, 256 collate_char_t,
// substitution tables, chain table, large table. All integers are native.
mod file {
    pub(super) const VERSION: &[u8; 12] = b"DARWIN 1.0\n\0";
    pub(super) const INFO: u64 = 24;
    pub(super) const WEIGHTS_MAX: usize = 10;
    // directive_count, directive[10], chain_max_len, then i32 fields.
    pub(super) const PRI_COUNT: usize = 12;
    pub(super) const FLAGS: usize = PRI_COUNT + 4 * WEIGHTS_MAX;
    pub(super) const CHAIN_COUNT: usize = FLAGS + 4;
    pub(super) const LARGE_COUNT: usize = CHAIN_COUNT + 4;
    pub(super) const SUBST_COUNT: usize = LARGE_COUNT + 4;
    pub(super) const INFO_LEN: usize = SUBST_COUNT + 8 * WEIGHTS_MAX;
    pub(super) const CHAR_LEN: u64 = 4 * WEIGHTS_MAX as u64;
    pub(super) const STR_LEN: usize = 24;
    pub(super) const CHAIN_LEN: u64 = 4 * STR_LEN as u64 + CHAR_LEN;
    pub(super) const LARGE_LEN: u64 = 4 + CHAR_LEN;
    pub(super) const SUBST_LEN: u64 = 4 + 4 * STR_LEN as u64;
    pub(super) const FORWARD: u8 = 1;
    pub(super) const SUBST_DUP: i32 = 1;
}

fn int(bytes: &[u8], at: usize) -> i32 {
    i32::from_ne_bytes(bytes[at..at + 4].try_into().unwrap())
}

// Per-byte level weights from the file, with chain starters removed.
fn file_weights(name: &CStr) -> Option<[[u32; 128]; LEVELS]> {
    let name = name.to_str().ok()?;
    if name.is_empty() || name.contains('/') || name.starts_with('.') {
        return None;
    }
    // Libc may load another tree for PATH_LOCALE, and a different chain list
    // there would be invisible to the weight checks. Use only the system tree.
    if std::env::var_os("PATH_LOCALE").is_some_and(|path| !path.is_empty()) {
        return None;
    }
    let path = std::path::Path::new("/usr/share/locale")
        .join(name)
        .join("LC_COLLATE");
    let file = File::open(path).ok()?;
    let size = file.metadata().ok()?.len();
    let mut head = [0u8; file::INFO as usize + file::INFO_LEN];
    file.read_exact_at(&mut head, 0).ok()?;
    let info = &head[file::INFO as usize..];
    let directives = usize::from(info[0]);
    if head[..12] != *file::VERSION
        || directives != LEVELS
        || info[1..=LEVELS].iter().any(|&d| d != file::FORWARD)
        || int(info, file::FLAGS) & file::SUBST_DUP != 0
    {
        return None;
    }
    let count = |at: usize| u64::try_from(int(info, at)).ok();
    let chains = count(file::CHAIN_COUNT)?;
    let large = count(file::LARGE_COUNT)?;
    let mut substs = 0;
    for level in 0..LEVELS {
        substs += count(file::SUBST_COUNT + 4 * level)?;
    }
    let chars = head.len() as u64;
    let chain_table = chars + 256 * file::CHAR_LEN + substs * file::SUBST_LEN;
    // The loader rejects any other size; so does this reader.
    if chain_table + chains * file::CHAIN_LEN + large * file::LARGE_LEN != size {
        return None;
    }
    let mut table = vec![0u8; 128 * file::CHAR_LEN as usize];
    file.read_exact_at(&mut table, chars).ok()?;
    let mut weights = [[0u32; 128]; LEVELS];
    for (byte, entry) in table
        .as_chunks::<{ file::CHAR_LEN as usize }>()
        .0
        .iter()
        .enumerate()
    {
        for (level, weights) in weights.iter_mut().enumerate() {
            weights[byte] = u32::try_from(int(entry, 4 * level)).unwrap_or(0);
        }
    }
    let mut chain = vec![0u8; (chains * file::CHAIN_LEN) as usize];
    file.read_exact_at(&mut chain, chain_table).ok()?;
    for entry in chain.as_chunks::<{ file::CHAIN_LEN as usize }>().0 {
        // Callers compare names without their shared directory prefix, which
        // ends in a slash. No element may span it.
        let mut chars = (0..24).map(|i| int(entry, 4 * i)).take_while(|&c| c != 0);
        if chars.any(|c| c == 0x2f) {
            return None;
        }
        if let Ok(first) = usize::try_from(int(entry, 0))
            && first < 128
        {
            weights[0][first] = 0;
        }
    }
    Some(weights)
}

impl AsciiCollation {
    fn new(locale: libc::locale_t, name: &CStr) -> Option<Self> {
        let file = file_weights(name)?;
        let mut table = Self {
            weights: [[0; 128]; LEVELS],
        };
        let mut key = [0; 16];
        let mut usable = false;
        for byte in 1..128u8 {
            let text = [libc::wchar_t::from(byte), 0];
            let n = unsafe { wcsxfrm_l(key.as_mut_ptr(), text.as_ptr(), key.len(), locale) };
            // One positive weight per level, separated by 1, equal to the file
            // and not the start of a chain there.
            let index = usize::from(byte);
            if n == 2 * LEVELS - 1
                && file[0][index] != 0
                && key[0] > 1
                && (1..LEVELS).all(|l| key[2 * l - 1] == 1)
                && (0..LEVELS).all(|l| key[2 * l] >= 1 && key[2 * l] as u32 == file[l][index])
            {
                for level in 0..LEVELS {
                    table.weights[level][index] = file[level][index];
                }
                usable = true;
            }
        }
        usable.then_some(table)
    }

    fn usable(&self, byte: u8) -> bool {
        byte < 128 && self.weights[0][usize::from(byte)] != 0
    }

    // Whether `compare` gives the C library's order for this name.
    pub(crate) fn covers(&self, name: &[u8]) -> bool {
        name.iter().all(|&byte| self.usable(byte))
    }

    // The order of two names without scanning both whole. Before the first
    // first-level difference at position i, every character is a usable
    // ASCII character, so no chain or substitution can reach back to it and
    // the difference is final. In a UTF-8 locale later characters cannot
    // change it. None means the C library must compare them.
    pub(crate) fn order(&self, a: &[u8], b: &[u8]) -> Option<Ordering> {
        self.primary_difference(a, b)
            .or_else(|| (self.covers(a) && self.covers(b)).then(|| self.compare(a, b)))
    }

    pub(crate) fn primary_difference(&self, a: &[u8], b: &[u8]) -> Option<Ordering> {
        let primary = &self.weights[0];
        for (&x, &y) in a.iter().zip(b) {
            if !self.usable(x) || x != y && !self.usable(y) {
                return None;
            }
            let (wx, wy) = (primary[usize::from(x)], primary[usize::from(y)]);
            if wx != wy {
                return Some(wx.cmp(&wy));
            }
        }
        None
    }

    // Both operands must be covered. Equal means equal collation weights;
    // callers keep their byte-order tie-break.
    pub(crate) fn compare(&self, a: &[u8], b: &[u8]) -> Ordering {
        for weights in &self.weights {
            let order = a
                .iter()
                .map(|&c| weights[usize::from(c)])
                .cmp(b.iter().map(|&c| weights[usize::from(c)]));
            if order.is_ne() {
                return order;
            }
        }
        Ordering::Equal
    }
}

// A few recent LC_COLLATE names; each table is built on first use.
static TABLES: Mutex<Vec<(CString, Option<Arc<AsciiCollation>>)>> = Mutex::new(Vec::new());

// The table for `locale`'s LC_COLLATE. Callers must use a UTF-8 LC_CTYPE:
// elsewhere a later conversion failure can change the C library's order.
pub(crate) fn for_locale(locale: libc::locale_t) -> Option<Arc<AsciiCollation>> {
    // The global-locale sentinel is left to strcoll.
    if locale.is_null() || locale as usize == usize::MAX {
        return None;
    }
    let name = unsafe { libc::querylocale(libc::LC_COLLATE_MASK, locale) };
    if name.is_null() {
        return None;
    }
    let name = unsafe { CStr::from_ptr(name) };
    if matches!(name.to_bytes(), b"C" | b"POSIX" | b"") {
        return None;
    }
    let mut tables = TABLES.lock().ok()?;
    if let Some((_, table)) = tables.iter().find(|(known, _)| known.as_c_str() == name) {
        return table.clone();
    }
    let table = AsciiCollation::new(locale, name).map(Arc::new);
    if tables.len() >= 4 {
        tables.remove(0);
    }
    tables.push((name.to_owned(), table.clone()));
    table
}

// The collation of the calling thread, as used by strcoll, when its
// character set is UTF-8.
pub(crate) fn current() -> Option<Arc<AsciiCollation>> {
    let codeset = unsafe { libc::nl_langinfo(libc::CODESET) };
    if codeset.is_null() || unsafe { CStr::from_ptr(codeset) }.to_bytes() != b"UTF-8" {
        return None;
    }
    for_locale(unsafe { libc::uselocale(std::ptr::null_mut()) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wide(text: &[u8]) -> Vec<libc::wchar_t> {
        text.iter()
            .map(|&c| libc::wchar_t::from(c))
            .chain([0])
            .collect()
    }

    unsafe extern "C" {
        fn wcscoll_l(a: *const libc::wchar_t, b: *const libc::wchar_t, l: libc::locale_t) -> i32;
    }

    // Build the table for an installed locale; skip one that is missing.
    fn with_locale(name: &str, test: impl FnOnce(Option<&AsciiCollation>, libc::locale_t)) {
        let name = CString::new(name).unwrap();
        let locale =
            unsafe { libc::newlocale(libc::LC_ALL_MASK, name.as_ptr(), std::ptr::null_mut()) };
        if locale.is_null() {
            return;
        }
        test(AsciiCollation::new(locale, &name).as_ref(), locale);
        unsafe { libc::freelocale(locale) };
    }

    #[test]
    fn ascii_table_matches_wcscoll_and_rejects_chains() {
        let alphabet: Vec<u8> = (b' '..=b'~').collect();
        for name in [
            "ja_JP.UTF-8",
            "en_US.UTF-8",
            "fr_FR.UTF-8",
            "cs_CZ.UTF-8",
            "da_DK.UTF-8",
            "hu_HU.UTF-8",
            "ar_AE.UTF-8",
            "uk_UA.UTF-8",
            "zh_CN.UTF-8",
        ] {
            with_locale(name, |table, locale| {
                let table = table.unwrap_or_else(|| panic!("{name}: no table"));
                let mut seed = 0x9e37_79b9_u32;
                let mut next = |n: usize| {
                    seed ^= seed << 13;
                    seed ^= seed >> 17;
                    seed ^= seed << 5;
                    seed as usize % n
                };
                let mut compared = 0;
                for _ in 0..40_000 {
                    let len = 1 + next(10);
                    let a: Vec<u8> = (0..len).map(|_| alphabet[next(alphabet.len())]).collect();
                    let mut b = a[..next(len + 1)].to_vec();
                    b.extend((0..next(8)).map(|_| alphabet[next(alphabet.len())]));
                    let expected =
                        unsafe { wcscoll_l(wide(&a).as_ptr(), wide(&b).as_ptr(), locale) }.cmp(&0);
                    if let Some(order) = table.order(&a, &b) {
                        assert_eq!(order, expected, "{name}: order {a:?} {b:?}");
                        compared += 1;
                    }
                    if table.covers(&a) && table.covers(&b) {
                        assert_eq!(table.compare(&a, &b), expected, "{name}: {a:?} {b:?}");
                    }
                }
                assert!(compared > 10_000, "{name}: only {compared} decided pairs");
            });
        }
        // Chain starters fall back, including chains whose pairs compose.
        with_locale("cs_CZ.UTF-8", |table, _| {
            let table = table.unwrap();
            assert!(!table.covers(b"chata") && !table.covers(b"cesta"));
            assert_eq!(table.order(b"zzch", b"zzd"), None);
            assert_eq!(table.order(b"azch", b"bzch"), Some(Ordering::Less));
        });
        with_locale("hu_HU.UTF-8", |table, _| {
            assert_eq!(table.unwrap().order(b"1DZ%Kid(t", b"1DZZiGGhmW"), None);
        });
        with_locale("ar_AE.UTF-8", |table, _| {
            assert_eq!(table.unwrap().order(b"zu064B", b"za"), None);
        });
        with_locale("zh_CN.UTF-8", |table, _| {
            assert_eq!(table.unwrap().order(b"z\\uFDD0A", b"za"), None);
        });
        // A backward second level is not modelled.
        with_locale("fr_CA.UTF-8", |table, _| assert!(table.is_none()));
    }
}

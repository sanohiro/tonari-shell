use super::CharacterLocale;
use super::order::{self, Collation};
use std::cell::RefCell;
use std::ffi::CString;

#[derive(Debug)]
pub(crate) struct Cached {
    pub(super) id: u64,
    characters: CharacterLocale,
    pub(super) collate: String,
    pub(super) handle: libc::locale_t,
}

impl Drop for Cached {
    fn drop(&mut self) {
        unsafe { libc::freelocale(self.handle) };
    }
}

impl Cached {
    fn new(ctype: &str, collate: &str) -> Option<Self> {
        let characters = CString::new(ctype).ok()?;
        let handle = if ctype == collate {
            unsafe {
                libc::newlocale(
                    libc::LC_CTYPE_MASK | libc::LC_COLLATE_MASK,
                    characters.as_ptr(),
                    std::ptr::null_mut(),
                )
            }
        } else {
            let ordering = CString::new(collate).ok()?;
            let base = unsafe {
                libc::newlocale(
                    libc::LC_CTYPE_MASK,
                    characters.as_ptr(),
                    std::ptr::null_mut(),
                )
            };
            if base.is_null() {
                return None;
            }
            let handle = unsafe { libc::newlocale(libc::LC_COLLATE_MASK, ordering.as_ptr(), base) };
            // Apple's newlocale duplicates its base even on success. musl may
            // consume the base on success. Both leave it to us on failure.
            if cfg!(target_os = "macos") || handle.is_null() {
                unsafe { libc::freelocale(base) };
            }
            handle
        };
        if handle.is_null() {
            return None;
        }
        // Matchers are thread-local and only need an identity for invalidation.
        thread_local! { static NEXT: std::cell::Cell<u64> = const { std::cell::Cell::new(1) }; }
        Some(Self {
            id: NEXT.replace(NEXT.get() + 1),
            characters: CharacterLocale::from_name(ctype),
            collate: collate.into(),
            handle,
        })
    }
}

// The shell can change its locale variables without exporting them to libc.
// Construct a locale only on the first actual pathname pattern for a setting.
pub(super) fn run<T>(
    lookup: &dyn Fn(&str) -> Option<String>,
    work: impl FnOnce(Collation, CharacterLocale, Option<&std::rc::Rc<Cached>>) -> T,
) -> T {
    let locale = resolve(lookup);
    let Some(locale) = locale else {
        return work(Collation::Bytes, CharacterLocale::Ascii, None);
    };
    let _ranges = (!ASCII_RANGES.get()).then(|| {
        let handle = if matches!(
            locale.collate.as_str(),
            "C" | "POSIX" | "C.UTF-8" | "C.utf8"
        ) {
            std::ptr::null_mut()
        } else {
            locale.handle
        };
        crate::ScopedCell::enter(&RANGE_HANDLE, handle)
    });
    let _guard = super::LocaleGuard::enter(locale.handle);
    let order = if matches!(locale.collate.as_str(), "C" | "POSIX") {
        Collation::Bytes
    } else {
        Collation::FixedLocale
    };
    work(order, locale.characters, Some(&locale))
}

pub(crate) fn resolve(lookup: &dyn Fn(&str) -> Option<String>) -> Option<std::rc::Rc<Cached>> {
    let nonempty = |key| lookup(key).filter(|s| !s.is_empty());
    let (ctype, collate) = if let Some(all) = nonempty("LC_ALL") {
        (all.clone(), all)
    } else {
        let lang = nonempty("LANG").unwrap_or_else(|| "C".into());
        (
            nonempty("LC_CTYPE").unwrap_or_else(|| lang.clone()),
            nonempty("LC_COLLATE").unwrap_or(lang),
        )
    };
    resolve_names(&ctype, &collate)
}

// Darwin rejects overlong locale names; musl maps them to its built-in
// C.UTF-8 locale. A slash has the same native result on both. Keep the
// shell's Turkic case mapping and CString's rejection of embedded NUL.
fn cache_name(name: &str) -> &str {
    if !(cfg!(target_os = "macos") || cfg!(target_env = "musl")) || name.len() <= 4096 {
        return name;
    }
    if memchr::memchr(0, name.as_bytes()).is_some() {
        "\0"
    } else if (name.starts_with("tr") || name.starts_with("az"))
        && CharacterLocale::from_name(name) == CharacterLocale::Turkic
    {
        "tr_/"
    } else {
        "/"
    }
}

pub(super) fn resolve_names(ctype: &str, collate: &str) -> Option<std::rc::Rc<Cached>> {
    struct Entry {
        ctype: String,
        collate: String,
        locale: Option<std::rc::Rc<Cached>>,
    }
    thread_local! { static LAST: RefCell<Option<Entry>> = const { RefCell::new(None) }; }
    let (ctype, collate) = (cache_name(ctype), cache_name(collate));
    LAST.with_borrow_mut(|slot| {
        if let Some(entry) = slot
            && entry.ctype == ctype
            && entry.collate == collate
        {
            return entry.locale.clone();
        }
        let locale = Cached::new(ctype, collate)
            .or_else(|| Cached::new("C", "C"))
            .map(std::rc::Rc::new);
        // Still ask libc about unusual names, but do not pin a script-sized
        // lookup key in the thread after the shell restores its locale.
        *slot = (ctype.len().max(collate.len()) <= 4096).then(|| Entry {
            ctype: ctype.into(),
            collate: collate.into(),
            locale: locale.clone(),
        });
        if !cfg!(target_os = "linux") {
            order::invalidate();
        }
        locale
    })
}

// A script may change LC_COLLATE or the shopt between two matches against
// the same compiled case pattern. Keep the comparison mode out of its AST.
struct RangeCache {
    collate: Box<str>,
    locale: Option<Cached>,
}

thread_local! {
    static ASCII_RANGES: std::cell::Cell<bool> = const { std::cell::Cell::new(true) };
    static RANGE_CACHE: RefCell<Option<RangeCache>> = const { RefCell::new(None) };
    static RANGE_HANDLE: std::cell::Cell<libc::locale_t> = const { std::cell::Cell::new(std::ptr::null_mut()) };
    static LAST_RANGE_SYNC: std::cell::Cell<(u64, bool)> = const { std::cell::Cell::new((u64::MAX, true)) };
}

pub(crate) fn sync_ranges(session: &crate::Session) {
    if let Some(generation) = session.collate_generation() {
        let key = (generation, session.shopt.globasciiranges);
        if LAST_RANGE_SYNC.get() == key {
            return;
        }
        LAST_RANGE_SYNC.set(key);
    } else {
        LAST_RANGE_SYNC.set((u64::MAX, true));
    }
    ASCII_RANGES.set(session.shopt.globasciiranges);
    if session.shopt.globasciiranges {
        RANGE_HANDLE.set(std::ptr::null_mut());
        return;
    }
    let name = session.locale_category("LC_COLLATE").unwrap_or_default();
    let name = cache_name(&name);
    if matches!(name, "" | "C" | "POSIX" | "C.UTF-8" | "C.utf8") {
        RANGE_HANDLE.set(std::ptr::null_mut());
        return;
    }
    RANGE_CACHE.with_borrow_mut(|cached| {
        if cached.as_ref().is_none_or(|x| x.collate.as_ref() != name) {
            RANGE_HANDLE.set(std::ptr::null_mut());
            *cached = Some(RangeCache {
                collate: name.into(),
                locale: Cached::new(name, name),
            });
        }
        RANGE_HANDLE.set(
            cached
                .as_ref()
                .and_then(|x| x.locale.as_ref())
                .map_or(std::ptr::null_mut(), |x| x.handle),
        );
    });
}

pub(super) fn reset_ranges() {
    ASCII_RANGES.set(true);
    RANGE_HANDLE.set(std::ptr::null_mut());
    LAST_RANGE_SYNC.set((u64::MAX, true));
}

pub(super) fn collated_ranges() -> bool {
    !RANGE_HANDLE.get().is_null()
}

pub(super) fn range_order(a: &[u8; 4], b: &[u8; 4]) -> std::cmp::Ordering {
    compare(RANGE_HANDLE.get(), a, b)
}

pub(super) fn in_range(lo: &[u8; 4], value: &[u8; 4], hi: &[u8; 4]) -> bool {
    let locale = RANGE_HANDLE.get();
    if locale.is_null() {
        return lo <= value && value <= hi;
    }
    !compare(locale, lo, value).is_gt() && !compare(locale, value, hi).is_gt()
}

fn compare(locale: libc::locale_t, a: &[u8; 4], b: &[u8; 4]) -> std::cmp::Ordering {
    if locale.is_null() || a == b {
        return a.cmp(b);
    }
    unsafe extern "C" {
        fn strcoll_l(
            a: *const libc::c_char,
            b: *const libc::c_char,
            locale: libc::locale_t,
        ) -> libc::c_int;
    }
    let mut left = [0u8; 5];
    let mut right = [0u8; 5];
    left[..4].copy_from_slice(a);
    right[..4].copy_from_slice(b);
    unsafe { strcoll_l(left.as_ptr().cast(), right.as_ptr().cast(), locale) }.cmp(&0)
}

use std::cell::RefCell;
use std::cmp::Ordering;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Collation {
    Bytes,
    FixedLocale,
    Current,
}

// Keep the enumeration order as NUL-delimited pathnames and the permutation
// that sorted them. Every expansion still reads and matches the live directory.
struct PreviousOrder {
    collation: Collation,
    names: Vec<u8>,
    indices: Vec<usize>,
}

thread_local! {
    static PREVIOUS: RefCell<PreviousOrder> = const { RefCell::new(PreviousOrder {
        collation: Collation::Current, names: Vec::new(), indices: Vec::new(),
    }) };
}

pub(super) fn invalidate() {
    PREVIOUS.with_borrow_mut(|order| {
        order.indices.clear();
        order.names.clear();
        crate::session::trim_vec(&mut order.indices);
        crate::session::trim_vec(&mut order.names);
    });
}

impl PreviousOrder {
    fn matches(&self, paths: &[String], collation: Collation) -> bool {
        if self.collation != collation || self.indices.len() != paths.len() {
            return false;
        }
        let mut rest = self.names.as_slice();
        for path in paths {
            let Some(tail) = rest
                .strip_prefix(path.as_bytes())
                .and_then(|s| s.strip_prefix(&[0]))
            else {
                return false;
            };
            rest = tail;
        }
        rest.is_empty()
    }

    fn update(&mut self, paths: &mut [String], collation: Collation, bytes: usize) {
        self.collation = collation;
        self.names.clear();
        self.names.reserve_exact(bytes);
        for path in paths.iter() {
            self.names.extend_from_slice(path.as_bytes());
            self.names.push(0);
        }
        sort_indices(paths, collation, bytes, &mut self.indices);
    }
}

fn sort_path_indices(paths: &[impl AsRef<str>], indices: &mut [usize]) {
    let compare = |&i: &usize, &j: &usize| paths[i].as_ref().cmp(paths[j].as_ref());
    if indices.is_sorted_by(|i, j| compare(i, j).is_le()) {
        return;
    }
    if indices.is_sorted_by(|i, j| compare(i, j).is_ge()) {
        indices.reverse();
    } else {
        indices.sort_by(compare);
    }
}

// The low bits are increasing input indices. A stable byte pass on each
// prefix byte keeps those indices ordered within equal prefixes.
fn sort_prefixes(keys: &mut Vec<u64>, index_bits: usize) {
    if keys.is_sorted() {
        return;
    }
    if keys.len() < 1024 {
        keys.sort_unstable();
        return;
    }
    let mut scratch = vec![0; keys.len()];
    for shift in (index_bits..64).step_by(8) {
        let digit = |key: u64| ((key >> shift) & 255) as usize;
        let mut counts = [0; 256];
        for &key in keys.iter() {
            counts[digit(key)] += 1;
        }
        if counts[digit(keys[0])] == keys.len() {
            continue;
        }
        let mut start = 0;
        for count in &mut counts {
            let length = *count;
            *count = start;
            start += length;
        }
        for &key in keys.iter() {
            let at = &mut counts[digit(key)];
            scratch[*at] = key;
            *at += 1;
        }
        std::mem::swap(keys, &mut scratch);
    }
}

// Callers supply the indices 0..paths.len(). Compare a fixed-width byte prefix
// first, then resolve every equal prefix (including padding) using the full str.
pub(crate) fn sort_bytes(paths: &[impl AsRef<str>], indices: &mut [usize]) {
    debug_assert_eq!(indices.len(), paths.len());
    if paths.len() < 256 || paths.len() > u32::MAX as usize {
        sort_path_indices(paths, indices);
        return;
    }
    // The known directory prefix is usually identical across this expansion.
    let first = paths[0].as_ref().as_bytes();
    let mut common = first.len();
    for path in &paths[1..] {
        let bytes = path.as_ref().as_bytes();
        common = common.min(bytes.len());
        if first[..common] != bytes[..common] {
            common = first[..common]
                .iter()
                .zip(bytes)
                .take_while(|(a, b)| a == b)
                .count();
        }
        if common == 0 {
            break;
        }
    }
    let index_bits = if paths.len() <= usize::from(u16::MAX) {
        16
    } else {
        32
    };
    let prefix_len = 8 - index_bits / 8;
    let index_mask = (1u64 << index_bits) - 1;
    let mut keys = Vec::with_capacity(paths.len());
    for (index, path) in paths.iter().enumerate() {
        let mut key = [0; 8];
        let bytes = &path.as_ref().as_bytes()[common..];
        let take = bytes.len().min(prefix_len);
        key[..take].copy_from_slice(&bytes[..take]);
        keys.push(u64::from_be_bytes(key) | index as u64);
    }
    sort_prefixes(&mut keys, index_bits);
    let mut tail = indices;
    for group in keys.chunk_by(|a, b| a >> index_bits == b >> index_bits) {
        let (range, rest) = tail.split_at_mut(group.len());
        for (i, key) in range.iter_mut().zip(group) {
            *i = (*key & index_mask) as usize;
        }
        if range.len() > 1 {
            sort_path_indices(paths, range);
        }
        tail = rest;
    }
}

fn sort_indices(
    paths: &mut [String],
    collation: Collation,
    _path_bytes: usize,
    indices: &mut Vec<usize>,
) {
    indices.clear();
    indices.reserve_exact(paths.len());
    indices.extend(0..paths.len());
    if collation == Collation::Bytes {
        sort_bytes(paths, indices);
    } else {
        #[cfg(target_os = "macos")]
        if sort_utf8(paths, _path_bytes, indices) {
            return;
        }
        for path in paths.iter_mut() {
            path.push('\0');
        }
        merge_sort(indices, |&i, &j| unsafe {
            compare_terminated(&paths[i], &paths[j])
        });
        for path in paths {
            path.pop();
        }
    }
}

#[cfg(target_os = "macos")]
const PARALLEL_SORT_MIN: usize = 4096;

#[cfg(target_os = "macos")]
fn sort_large(
    indices: &mut [usize],
    compare: &(impl Fn(&usize, &usize) -> Ordering + Sync),
    workers: usize,
) {
    if workers <= 1 || indices.len() < PARALLEL_SORT_MIN {
        indices.sort_by(compare);
        return;
    }
    let (left, right) = indices.split_at_mut(indices.len() / 2);
    let joined = std::thread::scope(|scope| {
        let worker = std::thread::Builder::new().spawn_scoped(scope, || {
            sort_large(left, compare, workers / 2);
        });
        sort_large(right, compare, workers / 2);
        if let Ok(handle) = worker {
            handle.join().unwrap();
            true
        } else {
            false
        }
    });
    if !joined {
        sort_large(left, compare, workers / 2);
    }
    let mut result = Vec::with_capacity(left.len() + right.len());
    merge_indices(left, right, &mut result, compare);
    indices.copy_from_slice(&result);
}

// strcoll falls back to a byte comparison for a pair it cannot convert, so
// its order need not be transitive. The standard sort can panic on that.
fn merge_sort(indices: &mut [usize], compare: impl Fn(&usize, &usize) -> Ordering) {
    // Finish a sorted or reversed list at once, like the standard sort.
    let run = 1 + indices
        .windows(2)
        .take_while(|p| compare(&p[0], &p[1]).is_le())
        .count();
    if run >= indices.len() {
        return;
    }
    if run == 1 && indices.windows(2).all(|p| compare(&p[0], &p[1]).is_gt()) {
        indices.reverse();
        return;
    }
    split_sort(indices, &mut Vec::with_capacity(indices.len()), &compare);
}

// Even halves need nearly the fewest comparisons, which are the main cost.
fn split_sort(
    indices: &mut [usize],
    scratch: &mut Vec<usize>,
    compare: &impl Fn(&usize, &usize) -> Ordering,
) {
    if indices.len() < 2 {
        return;
    }
    let (left, right) = indices.split_at_mut(indices.len() / 2);
    split_sort(left, scratch, compare);
    split_sort(right, scratch, compare);
    scratch.clear();
    merge_indices(left, right, scratch, compare);
    indices.copy_from_slice(scratch);
}

fn merge_indices(
    mut a: &[usize],
    mut b: &[usize],
    result: &mut Vec<usize>,
    compare: &impl Fn(&usize, &usize) -> Ordering,
) {
    while !a.is_empty() && !b.is_empty() {
        if compare(&a[0], &b[0]) != Ordering::Greater {
            result.push(a[0]);
            a = &a[1..];
        } else {
            result.push(b[0]);
            b = &b[1..];
        }
    }
    result.extend_from_slice(a);
    result.extend_from_slice(b);
}

#[cfg(target_os = "macos")]
fn sort_runs(indices: &mut [usize], compare: &impl Fn(&usize, &usize) -> Ordering) {
    let mut starts = Vec::new();
    for (index, pair) in indices.windows(2).enumerate() {
        if compare(&pair[0], &pair[1]).is_gt() {
            starts.push(index + 1);
            // The compact standard sort is cheaper when runs average only a
            // few names. Large directories can have many useful long runs.
            if starts.len() > indices.len() / 8 {
                indices.sort_by(compare);
                return;
            }
        }
    }
    if starts.is_empty() {
        return;
    }
    starts.insert(0, 0);
    starts.push(indices.len());
    let mut scratch = Vec::with_capacity(indices.len());
    let mut width = 1;
    while width + 1 < starts.len() {
        for pair in (0..starts.len() - width - 1).step_by(2 * width) {
            let (a, mid, b) = (
                starts[pair],
                starts[pair + width],
                starts[(pair + 2 * width).min(starts.len() - 1)],
            );
            if compare(&indices[mid - 1], &indices[mid]).is_le() {
                continue;
            }
            scratch.clear();
            merge_indices(&indices[a..mid], &indices[mid..b], &mut scratch, compare);
            indices[a..b].copy_from_slice(&scratch);
        }
        width *= 2;
    }
}

#[cfg(target_os = "macos")]
fn sort_utf8(paths: &[String], bytes: usize, indices: &mut [usize]) -> bool {
    use std::ffi::CStr;
    unsafe extern "C" {
        fn wcscoll_l(
            a: *const libc::wchar_t,
            b: *const libc::wchar_t,
            locale: libc::locale_t,
        ) -> libc::c_int;
    }
    let codeset = unsafe { libc::nl_langinfo(libc::CODESET) };
    if codeset.is_null() || unsafe { CStr::from_ptr(codeset) }.to_bytes() != b"UTF-8" {
        return false;
    }
    // The glob owns this locale until all workers have joined. Pass it
    // explicitly so every comparison uses the same LC_COLLATE without a
    // thread-local lookup. Leave the global-locale sentinel to strcoll.
    let locale = unsafe { libc::uselocale(std::ptr::null_mut()) } as usize;
    if locale == 0 || locale == usize::MAX {
        return false;
    }
    // ASCII names whose adjacent pairs compose compare through a weight table
    // instead of the locale's per-character chain search.
    let fast = super::ascii_collation::for_locale(locale as libc::locale_t);
    // A verified table excludes chains spanning '/'. Strip an identical
    // parent once, before both ASCII coverage checks and wide conversion.
    let prefix = paths[0].rfind('/').map_or("", |last| &paths[0][..=last]);
    let shared = !prefix.is_empty() && paths.iter().all(|p| p.starts_with(prefix));
    let start = if shared && fast.is_some() {
        prefix.len()
    } else {
        0
    };
    let covered: Vec<bool> = match &fast {
        Some(table) => paths
            .iter()
            .map(|p| table.covers(&p.as_bytes()[start..]))
            .collect(),
        None => vec![false; paths.len()],
    };
    // Darwin strcoll converts both operands to wide strings before wcscoll.
    // In a UTF-8 locale each Rust scalar is exactly one Darwin wchar_t.
    // A mixed comparison needs both wide strings. Skip them only when every
    // name takes the table.
    let all_covered = covered.iter().all(|&c| c);
    let mut wide = Vec::new();
    let mut offsets = Vec::new();
    if !all_covered
        && (wide.try_reserve_exact(bytes).is_err()
            || offsets.try_reserve_exact(paths.len()).is_err())
    {
        return false;
    }
    if !all_covered {
        for path in paths.iter() {
            offsets.push(wide.len());
            wide.extend(path[start..].chars().map(|c| c as libc::wchar_t));
            wide.push(0);
        }
    }
    // Use one comparator type for whole names and suffixes in all sort workers.
    let comparator = |skip: usize| {
        let (wide, offsets, covered, fast) = (&wide, &offsets, &covered, fast.as_deref());
        move |&i: &usize, &j: &usize| {
            if let Some(table) = fast
                && covered[i]
                && covered[j]
            {
                // ASCII: the skipped prefix has as many bytes as characters.
                return table
                    .compare(
                        &paths[i].as_bytes()[start + skip..],
                        &paths[j].as_bytes()[start + skip..],
                    )
                    .then_with(|| paths[i].cmp(&paths[j]));
            }
            let order = unsafe {
                wcscoll_l(
                    wide[offsets[i] + skip..].as_ptr(),
                    wide[offsets[j] + skip..].as_ptr(),
                    locale as libc::locale_t,
                )
            };
            order.cmp(&0).then_with(|| paths[i].cmp(&paths[j]))
        }
    };
    let compare = &comparator(0);
    // Locale order often has long sorted runs in byte order (e.g. numbered
    // paths). The adaptive sort compares with the real locale and merges runs.
    if indices.len() < 256 {
        indices.sort_unstable_by(compare);
        return true;
    }
    // A small sample distinguishes long ordered runs from unrelated byte and
    // collation orders. It chooses an algorithm only; both use the full keys.
    if indices.len() >= PARALLEL_SORT_MIN {
        let stride = indices.len() / 128;
        let mut sample: [usize; 128] = std::array::from_fn(|i| i * stride);
        sort_path_indices(paths, &mut sample);
        if sample
            .windows(2)
            .filter(|pair| compare(&pair[0], &pair[1]).is_gt())
            .count()
            > 16
        {
            // Give four workers a full chunk each before selecting the wider sort.
            let limit = if indices.len() / 4 >= PARALLEL_SORT_MIN {
                4
            } else {
                2
            };
            let workers = std::thread::available_parallelism().map_or(1, |p| p.get().min(limit));
            // Comparing a shared directory thousands of times is expensive in Darwin locales.
            // The final adaptive sort verifies full pathname order, even if collation rules
            // give a different result across the directory boundary.
            let skip = if start == 0 && shared {
                prefix.chars().count()
            } else {
                0
            };
            sort_large(indices, &comparator(skip), workers);
            if skip != 0 && !indices.is_sorted_by(|a, b| compare(a, b).is_le()) {
                indices.sort_by(compare);
            }
            return true;
        }
    }
    sort_bytes(paths, indices);
    sort_runs(indices, compare);
    true
}

// Safety: both paths must have a trailing NUL for the duration of the call.
unsafe fn compare_terminated(a: &str, b: &str) -> Ordering {
    let order = unsafe { libc::strcoll(a.as_ptr().cast(), b.as_ptr().cast()) };
    order.cmp(&0).then_with(|| a.cmp(b))
}

pub(super) fn sort_mode(value: Option<&str>) -> (&str, bool) {
    let mode = value.unwrap_or("").trim_start_matches([' ', '\t']);
    if let Some(key) = mode.strip_prefix('-') {
        (key, true)
    } else {
        (mode.strip_prefix('+').unwrap_or(mode), false)
    }
}

pub(super) fn append_expansion(
    paths: Vec<String>,
    fields: &mut Vec<String>,
    collation: Collation,
    sorting: Option<&str>,
) {
    use std::os::unix::fs::MetadataExt;
    let (key, reverse) = sort_mode(sorting);
    if key == "nosort" {
        fields.extend(paths);
        return;
    }
    let start = fields.len();
    append(paths, fields, collation);
    let paths = &mut fields[start..];
    match key {
        "" | "name" => {}
        "numeric" => paths.sort_by_cached_key(|name| {
            #[derive(Eq, Ord, PartialEq, PartialOrd)]
            enum Number {
                Small(u64),
                Large(usize, Box<str>),
                Text,
            }
            if !name.as_bytes().first().is_some_and(u8::is_ascii_digit) {
                return Number::Text;
            }
            match name.parse::<u64>() {
                Ok(n) => Number::Small(n),
                Err(e)
                    if e.kind() == &std::num::IntErrorKind::PosOverflow
                        && name.bytes().all(|b| b.is_ascii_digit()) =>
                {
                    let digits = name.trim_start_matches('0');
                    Number::Large(digits.len(), digits.into())
                }
                Err(_) => Number::Text,
            }
        }),
        "size" | "blocks" | "mtime" | "ctime" | "atime" => paths.sort_by_cached_key(|p| {
            std::fs::metadata(p).map_or((-1, -1), |m| match key {
                "size" => (m.size() as i64, 0),
                "blocks" => (m.blocks() as i64, 0),
                "mtime" => (m.mtime(), m.mtime_nsec()),
                "ctime" => (m.ctime(), m.ctime_nsec()),
                _ => (m.atime(), m.atime_nsec()),
            })
        }),
        _ => return,
    }
    if reverse {
        paths.reverse();
    }
}

// Native glob throughput measurements and cache byte limits are recorded in
// docs/benchmarks.md. Only keep compact, repeatedly useful directory listings.
const MAX_CACHED_NAME_BYTES: usize = 512 * 1024;
const INDIRECT_BYTE_SORT_NAMES: usize = 16_384;
const INSERTION_SORT_MAX: usize = 20;

pub(super) fn append(mut paths: Vec<String>, fields: &mut Vec<String>, collation: Collation) {
    if collation != Collation::Current && (32..=16384).contains(&paths.len()) {
        let bytes = paths.iter().map(|p| p.len() + 1).sum::<usize>();
        if bytes <= MAX_CACHED_NAME_BYTES {
            PREVIOUS.with_borrow_mut(|previous| {
                if !previous.matches(&paths, collation) {
                    previous.update(&mut paths, collation, bytes);
                }
                append_in_order(&mut paths, fields, &previous.indices);
            });
            return;
        }
    }
    if (collation == Collation::Bytes && paths.len() > INDIRECT_BYTE_SORT_NAMES)
        || (cfg!(target_os = "macos") && collation == Collation::FixedLocale && paths.len() >= 32)
    {
        let bytes = paths.iter().map(|p| p.len() + 1).sum();
        let mut indices = Vec::new();
        sort_indices(&mut paths, collation, bytes, &mut indices);
        append_in_order(&mut paths, fields, &indices);
        return;
    }
    if collation == Collation::Bytes || paths.len() < 2 {
        paths.sort_unstable();
    } else {
        for path in &mut paths {
            path.push('\0');
        }
        let compare = |a: &str, b: &str| unsafe { compare_terminated(a, b) };
        if paths.len() <= INSERTION_SORT_MAX {
            for end in 1..paths.len() {
                let mut at = end;
                while at > 0 && compare(&paths[at - 1], &paths[at]).is_gt() {
                    paths.swap(at - 1, at);
                    at -= 1;
                }
            }
        } else {
            let mut indices: Vec<_> = (0..paths.len()).collect();
            merge_sort(&mut indices, |&i, &j| compare(&paths[i], &paths[j]));
            for path in &mut paths {
                path.pop();
            }
            append_in_order(&mut paths, fields, &indices);
            return;
        }
        for path in &mut paths {
            path.pop();
        }
    }
    fields.append(&mut paths);
}

// Completion lists use byte order and do not retain names between Tab presses.
pub(crate) fn sorted_names(mut names: Vec<String>) -> Vec<String> {
    if names.is_sorted() {
        return names;
    }
    if names.is_sorted_by(|a, b| a >= b) {
        names.reverse();
        return names;
    }
    if names.len() < 512 {
        names.sort_unstable();
        return names;
    }
    let mut indices: Vec<_> = (0..names.len()).collect();
    sort_bytes(&names, &mut indices);
    let mut sorted = Vec::with_capacity(names.len());
    append_in_order(&mut names, &mut sorted, &indices);
    sorted
}

pub(crate) fn sorted_unique(names: Vec<String>) -> Vec<String> {
    let mut names = sorted_names(names);
    names.dedup();
    names
}

fn append_in_order(paths: &mut [String], fields: &mut Vec<String>, indices: &[usize]) {
    fields.extend(indices.iter().map(|&i| std::mem::take(&mut paths[i])));
}

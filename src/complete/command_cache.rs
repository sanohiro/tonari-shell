use crate::pattern::directory;
use std::ffi::CStr;
use std::fs::{File, Metadata};
use std::ops::ControlFlow;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub(super) const MAX_DIRECTORIES: usize = 32;
// Names and the index share a budget. Short names can fill more entries.
// One large PATH directory (tens of thousands of commands) must still fit:
// past the budget every Tab and every typed command word reads it again.
const LISTING_BUDGET: usize = 2 * 1024 * 1024;
// All cached directories together stay within this bound.
const TOTAL_BUDGET: usize = 8 * 1024 * 1024;

#[derive(Clone, PartialEq)]
pub(super) struct Stamp {
    identity: (u64, u64),
    modified: (i64, i64),
    changed: (i64, i64),
}

impl Stamp {
    pub(super) fn can_cache(&self) -> bool {
        self.modified.1 != 0
            || self.changed.1 != 0
            || !self.recent_coarse_time(unsafe { crate::sys::time(std::ptr::null_mut()) })
    }

    // Linux stamps files with the time of the last clock tick, at most 10 ms
    // ago. Another edit in that tick would leave the same times behind.
    fn settled(&self) -> bool {
        if !cfg!(target_os = "linux") {
            return true;
        }
        let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) else {
            return true;
        };
        [self.modified, self.changed].iter().all(|&(secs, nanos)| {
            let time = i128::from(secs) * 1_000_000_000 + i128::from(nanos);
            !(0..20_000_000).contains(&(now.as_nanos() as i128 - time))
        })
    }

    fn recent_coarse_time(&self, now: i64) -> bool {
        self.modified.1 == 0
            && self.changed.1 == 0
            && now.saturating_sub(self.modified.0.max(self.changed.0)) < 2
    }

    pub(super) fn new(meta: &Metadata) -> Self {
        Self {
            identity: (meta.dev(), meta.ino()),
            modified: (meta.mtime(), meta.mtime_nsec()),
            changed: (meta.ctime(), meta.ctime_nsec()),
        }
    }
}

struct Listing {
    complete: bool,
    heads: [u32; 256],
    bytes: Vec<u8>,
    index: Vec<Entry>,
}

struct Entry {
    start: u32,
    next: u32,
    len: u16,
    kind: u8,
}

impl Entry {
    fn name<'a>(&self, bytes: &'a [u8]) -> &'a [u8] {
        &bytes[self.start as usize..self.start as usize + usize::from(self.len)]
    }
}

impl Listing {
    fn visit_prefix(
        &self,
        prefix: &[u8],
        editing: bool,
        visit: &mut impl FnMut(Option<&CStr>, u8) -> ControlFlow<()>,
    ) -> ControlFlow<()> {
        let mut all = 0;
        let mut link = prefix
            .first()
            .map_or(0, |&first| self.heads[usize::from(first)]);
        let mut visited = 0usize;
        while if prefix.is_empty() {
            all < self.index.len()
        } else {
            link != 0
        } {
            let entry = if prefix.is_empty() {
                let index = all;
                all += 1;
                &self.index[index]
            } else {
                &self.index[link as usize - 1]
            };
            link = entry.next;
            if editing && visited.is_multiple_of(256) {
                crate::editor::preview::scan_input();
            }
            visited += 1;
            let bytes = entry.name(&self.bytes);
            if !bytes.starts_with(prefix) {
                continue;
            }
            // SAFETY: push copies the complete CStr including its terminating NUL,
            // and records that exact range in the append-only byte buffer.
            let name = unsafe { CStr::from_bytes_with_nul_unchecked(bytes) };
            // A regular name from a cached listing may have become a directory
            // within one filesystem timestamp tick. Recheck its type on lookup.
            let kind = if cfg!(target_os = "linux") && entry.kind == libc::DT_REG {
                libc::DT_UNKNOWN
            } else {
                entry.kind
            };
            visit(Some(name), kind)?;
        }
        ControlFlow::Continue(())
    }

    fn size(&self) -> usize {
        self.bytes.len() + self.index.len() * size_of::<Entry>()
    }

    fn push(&mut self, name: &CStr, kind: u8, tails: &mut [u32; 256], budget: usize) -> bool {
        let bytes = name.to_bytes_with_nul();
        let Ok(len) = u16::try_from(bytes.len()) else {
            return false;
        };
        if self.size() + bytes.len() + size_of::<Entry>() > budget {
            return false;
        }
        // One-based links reserve zero for the end of a first-byte bucket.
        let bucket = usize::from(bytes[0]);
        let link = self.index.len() as u32 + 1;
        if tails[bucket] == 0 {
            self.heads[bucket] = link;
        } else {
            self.index[tails[bucket] as usize - 1].next = link;
        }
        tails[bucket] = link;
        self.index.push(Entry {
            start: self.bytes.len() as u32,
            len,
            kind,
            next: 0,
        });
        self.bytes.extend_from_slice(bytes);
        true
    }
}

struct Cache {
    directories: Vec<(PathBuf, Stamp, Option<Listing>)>,
    next: usize,
}

// Shared with the idle inline-completion worker, which runs on its own thread
// for each typed command word. A contended lock falls back to a live scan.
static CACHE: Mutex<Cache> = Mutex::new(Cache {
    directories: Vec::new(),
    next: 0,
});

pub(super) fn scan(
    path: &Path,
    prefix: &[u8],
    checked_fd: &mut bool,
    common_only: bool,
    editing: bool,
    visit: &mut impl FnMut(Option<&CStr>, u8) -> ControlFlow<()>,
) -> ControlFlow<()> {
    let open = || {
        File::options()
            .read(true)
            .custom_flags(libc::O_DIRECTORY)
            .open(path)
    };
    let Ok(mut guard) = CACHE.try_lock() else {
        return directory::scan(path, prefix, visit);
    };
    let cache = &mut *guard;
    {
        let slot = cache.directories.iter().position(|(dir, _, _)| dir == path);
        if let Some(i) = slot {
            let (_, old, listing) = &cache.directories[i];
            let Ok(meta) = path.metadata() else {
                cache.directories.swap_remove(i);
                return ControlFlow::Continue(());
            };
            if *old == Stamp::new(&meta) {
                let Some(listing) = listing else {
                    return directory::scan(path, prefix, visit);
                };
                // The stamp includes directory permission changes. Verify that
                // the process can still open a directory under its current fd limit.
                if !*checked_fd {
                    if open().is_err() {
                        return ControlFlow::Continue(());
                    }
                    *checked_fd = true;
                }
                if listing.complete {
                    return listing.visit_prefix(prefix, editing, visit);
                }
                // Two previously seen, still executable names can settle a
                // common prefix without another readdir. A miss still needs
                // the full live scan: a partial index cannot prove uniqueness.
                if common_only && listing.visit_prefix(prefix, editing, visit).is_break() {
                    return ControlFlow::Break(());
                }
            }
            cache.directories.swap_remove(i);
        }

        // Open every alternate spelling independently. Only the names are shared:
        // visit still checks candidates and EXECIGNORE through the current PATH entry.
        let Ok(dir) = open() else {
            return ControlFlow::Continue(());
        };
        let Ok(meta) = dir.metadata() else {
            return ControlFlow::Continue(());
        };
        let stamp = Stamp::new(&meta);
        // A second directory edit can share these whole-second timestamps.
        // Stream it until the current (possibly two-second) clock tick ends
        // so that no ambiguous listing is ever inserted in the cache.
        if !stamp.can_cache() || !stamp.settled() {
            return directory::scan_checked(dir, prefix, visit)
                .unwrap_or(ControlFlow::Continue(()));
        }
        if meta.ino() != 0
            && let Some(listing) = cache.directories.iter().find_map(|(_, old, listing)| {
                listing.as_ref().filter(|l| l.complete && *old == stamp)
            })
        {
            drop(dir);
            return listing.visit_prefix(prefix, editing, visit);
        }
        let slot = cache.directories.len() < MAX_DIRECTORIES;
        let replaced = if slot { None } else { Some(cache.next) };
        let others: usize = cache
            .directories
            .iter()
            .enumerate()
            .filter(|&(i, _)| Some(i) != replaced)
            .filter_map(|(_, (_, _, listing))| listing.as_ref().map(Listing::size))
            .sum();
        let budget = LISTING_BUDGET.min(TOTAL_BUDGET.saturating_sub(others));
        // Directory sizes are filesystem-specific. Bound this initial capacity hint.
        let entries = (meta.len() / 32).min(256) as usize;
        let mut listing = Some(Listing {
            complete: false,
            heads: [0; 256],
            bytes: Vec::with_capacity(entries * 16),
            index: Vec::with_capacity(entries),
        });
        let mut tails = [0; 256];
        let result = directory::scan_checked(dir, b"", &mut |raw, kind| {
            if let (Some(name), Some(active)) = (raw, &mut listing)
                && !active.push(name, kind, &mut tails, budget)
            {
                listing = None;
            }
            // Untouched entries still poll for typeahead. An ambiguous prefix
            // can settle even a partial index as soon as its witnesses agree.
            visit(raw.filter(|s| s.to_bytes().starts_with(prefix)), kind)
        });
        if let Some(flow) = result
            && (flow.is_continue() || listing.is_some())
        {
            if let Some(index) = &mut listing {
                index.complete = flow.is_continue();
            }
            // Remember an oversized directory so the next query can stream it.
            let entry = (path.to_owned(), stamp, listing);
            if slot {
                cache.directories.push(entry);
            } else {
                cache.directories[cache.next] = entry;
                cache.next = (cache.next + 1) % MAX_DIRECTORIES;
            }
        }
        result.unwrap_or(ControlFlow::Continue(()))
    }
}

#[cfg(test)]
mod tests {
    use super::Stamp;

    #[test]
    fn a_coarse_directory_stamp_must_age_before_caching() {
        let mut stamp = Stamp {
            identity: (1, 2),
            modified: (50, 0),
            changed: (51, 0),
        };
        assert!(stamp.recent_coarse_time(51));
        assert!(stamp.recent_coarse_time(52));
        assert!(!stamp.recent_coarse_time(53));
        stamp.changed.1 = 1;
        assert!(!stamp.recent_coarse_time(51));
    }
}

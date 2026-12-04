// Search a large persisted journal by byte offset. A direction change keeps
// the selected occurrence, even when multiple records contain identical text.
use super::*;
use crate::execute::fd::PrivateFile;
use std::ops::Range;

pub(crate) struct Cursor {
    file: PrivateFile,
    limit: u64,
    pub(crate) origin: Range<u64>,
    pub(crate) selected: Range<u64>,
    pub(crate) previous: Option<(String, usize)>,
}

impl Cursor {
    pub(crate) fn open(
        session: &Session,
        query: &str,
        rank: usize,
        selected: &str,
        waiting: &dyn Fn() -> bool,
    ) -> Option<Self> {
        if session.history.as_ref().is_some_and(|h| h.memory_only != 0) {
            return None;
        }
        let (file, meta) = open_journal(&recall_file(session)?).ok()?;
        if meta.len() <= SEARCH_BLOCK as u64 {
            return None;
        }
        let limit = complete_journal_end(&file, meta.len(), waiting).ok()?;
        let (word, pos) = JournalSearch {
            file: &file,
            buffer: &mut Vec::new(),
            window: None,
            waiting,
        }
        .locate(0..limit, query, false, &mut Occurrence::Nth(rank))
        .ok()??;
        if word != selected {
            return None;
        }
        // A short tail is cheaper to keep as decoded rows. For a long tail,
        // take an immutable snapshot so a peer truncating the live inode
        // cannot change the command executed by a search already on screen.
        if limit - pos <= SEARCH_BLOCK as u64 || !crate::temp::fits_file_limit(limit) {
            return None;
        }
        let stamp = window::Stamp::from(&meta);
        let mut snapshot =
            crate::temp::anonymous(std::path::Path::new("/tmp/tonari-search-XXXXXX")).ok()?;
        let mut buf = vec![0; 256 * 1024];
        let mut copied = 0;
        while copied < limit {
            if waiting() {
                return None;
            }
            let n = (limit - copied).min(buf.len() as u64) as usize;
            file.read_exact_at(&mut buf[..n], copied).ok()?;
            snapshot.write_all(&buf[..n]).ok()?;
            copied += n as u64;
        }
        if stamp != window::Stamp::from(&file.metadata().ok()?) {
            return None;
        }
        let file = snapshot;
        let range = record_range(&file, pos, limit).ok()?;
        Some(Self {
            file: PrivateFile::new(file).ok()?,
            limit,
            origin: range.clone(),
            selected: range,
            previous: None,
        })
    }

    pub(crate) fn turn(&mut self) {
        self.origin = self.selected.clone();
        self.previous = None;
    }

    pub(crate) fn find(
        &mut self,
        needle: &str,
        skip: usize,
        forward: bool,
        waiting: &dyn Fn() -> bool,
    ) -> Result<Option<String>, ()> {
        let mut remaining = skip;
        let mut range = if forward {
            self.origin.start..self.limit
        } else {
            0..self.origin.end
        };
        if let Some((last, index)) = &self.previous
            && last == needle
            && *index < skip
        {
            remaining -= *index + 1;
            if forward {
                range.start = self.selected.end;
            } else {
                range.end = self.selected.start;
            }
        }
        let hit = self.file.with_file(|file| {
            if forward {
                scan_forward(file, range, needle, remaining, waiting)
            } else {
                let hit = JournalSearch {
                    file,
                    buffer: &mut Vec::new(),
                    window: None,
                    waiting,
                }
                .locate(range, needle, false, &mut Occurrence::Nth(remaining))?;
                hit.map(|(word, pos)| {
                    Ok((word, record_range(file, pos, self.limit).map_err(|_| ())?))
                })
                .transpose()
            }
        })?;
        if let Some((word, range)) = hit {
            self.selected = range;
            self.previous = Some((needle.to_owned(), skip));
            Ok(Some(word))
        } else {
            Ok(None)
        }
    }
}

fn record_range(mut file: &fs::File, pos: u64, limit: u64) -> std::io::Result<Range<u64>> {
    file.seek(SeekFrom::Start(pos))?;
    let size = BufReader::new(file.take(limit - pos)).skip_until(b'\n')?;
    Ok(pos..pos + size as u64)
}

fn scan_forward(
    file: &fs::File,
    range: Range<u64>,
    needle: &str,
    mut skip: usize,
    waiting: &dyn Fn() -> bool,
) -> Result<Option<(String, Range<u64>)>, ()> {
    let encoded = encoded_fragment(needle);
    let finder = memchr::memmem::Finder::new(encoded.as_bytes());
    let mut block = Vec::new();
    let mut start = range.start;
    let mut width = SEARCH_BLOCK as u64;
    while start < range.end {
        if waiting() {
            return Err(());
        }
        let size = width.min(range.end - start) as usize;
        block.resize(size, 0);
        file.read_exact_at(&mut block, start).map_err(|_| ())?;
        let Some(last) = memchr::memrchr(b'\n', &block) else {
            if size as u64 == range.end - start {
                break;
            }
            width = width.saturating_mul(2);
            continue;
        };
        let complete = &block[..=last];
        let mut pos = 0;
        let mut next_check = window::PAGE;
        while pos < complete.len() {
            if pos >= next_check {
                if waiting() {
                    return Err(());
                }
                next_check = pos.saturating_add(window::PAGE);
            }
            let Some(hit) = finder.find(&complete[pos..]) else {
                break;
            };
            let hit = pos + hit;
            let row = memchr::memrchr(b'\n', &complete[pos..hit]).map_or(pos, |n| pos + n + 1);
            let end = hit + memchr::memchr(b'\n', &complete[hit..]).unwrap();
            if let Some(command) = std::str::from_utf8(&complete[row..end])
                .ok()
                .and_then(command_field)
                .filter(|word| finder.find(word.as_bytes()).is_some())
                .and_then(decode)
                && command.contains(needle)
            {
                if skip == 0 {
                    return Ok(Some((command, start + row as u64..start + end as u64 + 1)));
                }
                skip -= 1;
            }
            pos = end + 1;
        }
        start += complete.len() as u64;
        width = SEARCH_BLOCK as u64;
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn forward_blocks_match_each_command_once_across_boundaries() {
        let mut file =
            crate::temp::anonymous(std::path::Path::new("/tmp/tonari-search-test-XXXXXX")).unwrap();
        writeln!(file, "1\t4\t0\t/needle\t: metadata only").unwrap();
        let wide = "x".repeat(SEARCH_BLOCK + 19);
        writeln!(file, "1\t4\t0\t/\t{wide} needle needle").unwrap();
        let start = file.stream_position().unwrap();
        writeln!(file, "1\t4\t0\t/\tlast needle").unwrap();
        let end = file.stream_position().unwrap();
        assert_eq!(
            scan_forward(&file, 0..end, "needle", 1, &|| false).unwrap(),
            Some(("last needle".into(), start..end))
        );
        assert_eq!(
            scan_forward(&file, start..end, "absent", 0, &|| false).unwrap(),
            None
        );
        assert!(scan_forward(&file, 0..end, "needle", 0, &|| true).is_err());
        let start = file.stream_position().unwrap();
        for _ in 0..2048 {
            writeln!(file, "1\t4\t0\t/needle\tmetadata only").unwrap();
        }
        let end = file.stream_position().unwrap();
        let calls = std::cell::Cell::new(0);
        assert!(
            scan_forward(&file, start..end, "needle", 0, &|| {
                calls.set(calls.get() + 1);
                calls.get() == 2
            })
            .is_err()
        );
    }
}

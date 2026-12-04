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
    mut file: &fs::File,
    range: Range<u64>,
    needle: &str,
    mut skip: usize,
    waiting: &dyn Fn() -> bool,
) -> Result<Option<(String, Range<u64>)>, ()> {
    file.seek(SeekFrom::Start(range.start)).map_err(|_| ())?;
    let mut reader = BufReader::new(file.take(range.end - range.start));
    let mut pos = range.start;
    let mut row = Vec::new();
    let mut text = String::new();
    let encoded = encoded_fragment(needle);
    let finder = memchr::memmem::Finder::new(encoded.as_bytes());
    let mut check_at = pos;
    while pos < range.end {
        if pos >= check_at {
            if waiting() {
                return Err(());
            }
            check_at = pos.saturating_add(16 * 1024);
        }
        row.clear();
        let size = reader.read_until(b'\n', &mut row).map_err(|_| ())?;
        if size == 0 {
            break;
        }
        let start = pos;
        pos += size as u64;
        text.clear();
        if finder.find(&row).is_some()
            && let Some(command) = row
                .strip_suffix(b"\n")
                .and_then(|r| std::str::from_utf8(r).ok())
                .and_then(command_field)
            && decode_into(command, &mut text)
            && text.contains(needle)
        {
            if skip == 0 {
                return Ok(Some((text, start..pos)));
            }
            skip -= 1;
        }
    }
    Ok(None)
}

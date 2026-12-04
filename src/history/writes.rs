// The plain Bash history format has no writer ID. Keep exact local append
// ranges so a later history -n imports peers even after HISTSIZE changes.
use crate::execute::fd::PrivateFile;
use std::borrow::Cow;
use std::io;
use std::ops::Range;
use std::os::unix::fs::{FileExt, MetadataExt};

type Entry = ((u64, u64), Range<u64>, u64);
const BATCH: usize = 256;
const RECORD: usize = 40;

// A timestamp cannot distinguish touching a file from rewriting it in place.
// Check the bytes of each claimed append when importing an ambiguous range.
fn extend_hash(mut state: u64, data: &[u8]) -> u64 {
    for &byte in data {
        state = (state ^ u64::from(byte)).wrapping_mul(0x100000001b3);
    }
    state
}

pub(super) fn file_hash(file: &std::fs::File, span: Range<u64>) -> io::Result<u64> {
    let mut bytes = [0; 8192];
    let mut left = span.end - span.start;
    let mut hash = 0;
    while left != 0 {
        let n = left.min(bytes.len() as u64) as usize;
        file.read_exact_at(&mut bytes[..n], span.end - left)?;
        hash = extend_hash(hash, &bytes[..n]);
        left -= n as u64;
    }
    Ok(hash)
}

pub(super) struct Writer<'a> {
    pub file: &'a std::fs::File,
    pub hash: Option<u64>,
}

impl io::Write for Writer<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.file.write(data)?;
        if let Some(hash) = &mut self.hash {
            *hash = extend_hash(*hash, &data[..n]);
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

#[derive(Clone)]
struct Disk {
    file: PrivateFile,
    end: u64,
    pid: u32,
}

impl Disk {
    fn new() -> io::Result<Self> {
        let file = crate::temp::anonymous(std::path::Path::new("/tmp/tonari-ranges-XXXXXX"))?;
        Ok(Self {
            file: PrivateFile::new(file)?,
            end: 0,
            pid: std::process::id(),
        })
    }

    fn read(&self, mut visit: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
        let mut buf = [0; RECORD * BATCH];
        let mut pos = 0;
        while pos < self.end {
            let n = (self.end - pos).min(buf.len() as u64) as usize;
            self.file
                .with_file(|f| f.read_exact_at(&mut buf[..n], pos))?;
            visit(&buf[..n])?;
            pos += n as u64;
        }
        Ok(())
    }

    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.file.with_file(|f| f.write_all_at(bytes, self.end))?;
        self.end += bytes.len() as u64;
        Ok(())
    }
}

#[derive(Clone, Default)]
pub(super) struct Writes {
    saved: Option<Disk>,
    tail: Vec<Entry>,
    modified: (i64, i64),
}

impl Writes {
    pub(super) fn entries(&self) -> io::Result<Cow<'_, [Entry]>> {
        let Some(saved) = &self.saved else {
            return Ok(Cow::Borrowed(&self.tail));
        };
        let mut entries = Vec::new();
        saved.read(|bytes| {
            for row in bytes.chunks_exact(RECORD) {
                let mut words = row
                    .chunks_exact(8)
                    .map(|b| u64::from_ne_bytes(b.try_into().unwrap()));
                let id = (words.next().unwrap(), words.next().unwrap());
                entries.push((
                    id,
                    words.next().unwrap()..words.next().unwrap(),
                    words.next().unwrap(),
                ));
            }
            Ok(())
        })?;
        entries.extend_from_slice(&self.tail);
        Ok(Cow::Owned(entries))
    }

    pub(super) fn retain(&mut self, keep: impl FnMut(&mut Entry) -> bool) -> io::Result<()> {
        if self.saved.is_some() {
            self.tail = self.entries()?.into_owned();
            self.saved = None;
        }
        self.tail.retain_mut(keep);
        self.flush_large();
        crate::session::trim_vec(&mut self.tail);
        Ok(())
    }

    fn spill(&mut self) -> io::Result<()> {
        let count = self.tail.len() - 1; // The latest interval can still coalesce.
        let end = self.saved.as_ref().map_or(0, |disk| disk.end);
        if !crate::temp::fits_file_limit(
            end.saturating_add((count as u64).saturating_mul(RECORD as u64)),
        ) {
            return Err(io::Error::from_raw_os_error(libc::EFBIG));
        }
        if self.saved.is_none() {
            self.saved = Some(Disk::new()?);
        }
        let saved = self.saved.as_mut().unwrap();
        // Forked or cloned history can still read its published prefix. Each
        // writer only appends beyond that prefix, privately after divergence.
        if saved.pid != std::process::id() || saved.file.metadata()?.len() != saved.end {
            let mut next = Disk::new()?;
            saved.read(|bytes| next.append(bytes))?;
            *saved = next;
        }
        let mut batch = Vec::with_capacity(BATCH * RECORD);
        let original_end = saved.end;
        for chunk in self.tail[..count].chunks(BATCH) {
            batch.clear();
            for ((dev, ino), span, hash) in chunk {
                for n in [*dev, *ino, span.start, span.end, *hash] {
                    batch.extend_from_slice(&n.to_ne_bytes());
                }
            }
            if let Err(e) = saved.append(&batch) {
                saved.end = original_end;
                return Err(e);
            }
        }
        self.tail.drain(..count);
        Ok(())
    }

    fn flush_large(&mut self) {
        // If the private file is unavailable, keep every interval in memory.
        if self.tail.len() > BATCH && (self.tail.len() - 1).is_multiple_of(BATCH) {
            let _ = self.spill();
        }
    }

    pub(super) fn adjacent(&self, meta: &std::fs::Metadata) -> Option<u64> {
        if self.modified != (meta.mtime(), meta.mtime_nsec()) {
            return None;
        }
        let id = (meta.dev(), meta.ino());
        let start = meta.len();
        self.tail
            .last()
            .filter(|(prev, span, _)| *prev == id && span.end == start)
            .map(|entry| entry.2)
    }

    pub(super) fn record(
        &mut self,
        meta: &std::fs::Metadata,
        start: u64,
        hash: u64,
        adjacent: bool,
    ) {
        let id = (meta.dev(), meta.ino());
        self.modified = (meta.mtime(), meta.mtime_nsec());
        if let Some((prev, span, digest)) = self.tail.last_mut()
            && adjacent
            && *prev == id
            && start == span.end
        {
            span.end = meta.len();
            *digest = hash;
        } else {
            self.tail.push((id, start..meta.len(), hash));
            self.flush_large();
        }
    }
}

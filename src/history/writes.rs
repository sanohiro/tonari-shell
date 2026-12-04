// The plain Bash history format has no writer ID. Keep exact local append
// ranges so a later history -n imports peers even after HISTSIZE changes.
use crate::execute::fd::PrivateFile;
use std::borrow::Cow;
use std::io;
use std::ops::Range;
use std::os::unix::fs::{FileExt, MetadataExt};

type Stamp = ((u64, u64), u64, (i64, i64));
type Entry = ((u64, u64), Range<u64>);
const BATCH: usize = 256;
const RECORD: usize = 32;

#[derive(Clone)]
struct Disk {
    file: PrivateFile,
    end: u64,
    pid: u32,
}

impl Disk {
    fn new() -> io::Result<Self> {
        let (file, name) = crate::temp::named(std::path::Path::new("/tmp/tonari-ranges-XXXXXX"))?;
        if unsafe { libc::unlink(name.as_ptr()) } < 0 {
            return Err(io::Error::last_os_error());
        }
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
    last: Option<Stamp>,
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
                entries.push((id, words.next().unwrap()..words.next().unwrap()));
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
        let count = self.tail.len() - 1; // The latest interval can still coalesce.
        let original_end = saved.end;
        for chunk in self.tail[..count].chunks(BATCH) {
            batch.clear();
            for ((dev, ino), span) in chunk {
                for n in [*dev, *ino, span.start, span.end] {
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
        if self.tail.len() > BATCH {
            let _ = self.spill();
        }
    }

    pub(super) fn check_file(&mut self, meta: &std::fs::Metadata) -> io::Result<()> {
        let identity = (meta.dev(), meta.ino());
        if let Some((id, len, time)) = self.last
            && id == identity
            && (meta.len() < len || meta.len() == len && time != (meta.mtime(), meta.mtime_nsec()))
        {
            self.retain(|(id, _)| *id != identity)?;
            self.last = None;
        }
        Ok(())
    }

    pub(super) fn record(&mut self, meta: &std::fs::Metadata, start: u64) {
        let id = (meta.dev(), meta.ino());
        if let Some((prev, span)) = self.tail.last_mut()
            && *prev == id
            && start == span.end
        {
            span.end = meta.len();
        } else {
            self.tail.push((id, start..meta.len()));
            self.flush_large();
        }
        self.last = Some((id, meta.len(), (meta.mtime(), meta.mtime_nsec())));
    }
}

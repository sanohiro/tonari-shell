// The plain Bash history format has no writer ID. Keep exact local append
// ranges so a later history -n imports peers even after HISTSIZE changes.
use crate::execute::fd::PrivateFile;
use std::io;
use std::ops::Range;
use std::os::unix::fs::FileExt;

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
    pub output: io::BufWriter<&'a std::fs::File>,
    pub hash: Option<u64>,
    pub pos: u64,
}

impl io::Write for Writer<'_> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        let n = self.output.write(data)?;
        if let Some(hash) = &mut self.hash {
            *hash = extend_hash(*hash, &data[..n]);
            self.pos += n as u64;
        }
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.output.flush()
    }
}

#[derive(Clone)]
struct Disk {
    file: PrivateFile,
    end: u64,
    pid: u32,
    files: u64,
}

// An archive can span multiple history files. A negative result lets an
// unrelated import use just the tail. Positive results still check dev/ino.
fn file_bits(id: (u64, u64)) -> u64 {
    use std::hash::BuildHasher;
    let h = foldhash::fast::FixedState::default().hash_one(id);
    1 << (h & 63) | 1 << ((h >> 6) & 63)
}

impl Disk {
    fn new() -> io::Result<Self> {
        let file = crate::temp::anonymous(std::path::Path::new("/tmp/tonari-ranges-XXXXXX"))?;
        Ok(Self {
            file: PrivateFile::new(file)?,
            end: 0,
            pid: std::process::id(),
            files: 0,
        })
    }

    fn any_block(&self, mut visit: impl FnMut(&[u8]) -> io::Result<bool>) -> io::Result<bool> {
        let mut buf = [0; RECORD * BATCH];
        let mut pos = 0;
        while pos < self.end {
            let n = (self.end - pos).min(buf.len() as u64) as usize;
            self.file
                .with_file(|f| f.read_exact_at(&mut buf[..n], pos))?;
            if visit(&buf[..n])? {
                return Ok(true);
            }
            pos += n as u64;
        }
        Ok(false)
    }

    fn contains(&self, (dev, ino): (u64, u64)) -> io::Result<bool> {
        self.any_block(|bytes| {
            Ok(bytes
                .as_chunks::<RECORD>()
                .0
                .iter()
                .any(|r| r[..8] == dev.to_ne_bytes() && r[8..16] == ino.to_ne_bytes()))
        })
    }

    fn read(&self, mut visit: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
        self.any_block(|bytes| {
            visit(bytes)?;
            Ok(false)
        })
        .map(|_| ())
    }

    fn entries(&self, mut visit: impl FnMut(Entry) -> io::Result<()>) -> io::Result<()> {
        self.read(|bytes| {
            for row in bytes.as_chunks::<RECORD>().0 {
                let mut words = row
                    .as_chunks::<8>()
                    .0
                    .iter()
                    .map(|&b| u64::from_ne_bytes(b));
                let id = (words.next().unwrap(), words.next().unwrap());
                visit((
                    id,
                    words.next().unwrap()..words.next().unwrap(),
                    words.next().unwrap(),
                ))?;
            }
            Ok(())
        })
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
}

impl Writes {
    fn archive_for(&self, id: (u64, u64)) -> Option<&Disk> {
        self.saved.as_ref().filter(|disk| {
            let bits = file_bits(id);
            disk.files & bits == bits
        })
    }

    pub(super) fn visit_file(
        &self,
        id: (u64, u64),
        mut visit: impl FnMut(&Entry) -> io::Result<()>,
    ) -> io::Result<()> {
        if let Some(disk) = self.archive_for(id) {
            disk.entries(|entry| if entry.0 == id { visit(&entry) } else { Ok(()) })?;
        }
        for entry in &self.tail {
            if entry.0 == id {
                visit(entry)?;
            }
        }
        Ok(())
    }

    pub(super) fn retain_file(
        &mut self,
        id: (u64, u64),
        mut keep: impl FnMut(&mut Entry) -> bool,
    ) -> io::Result<()> {
        if let Some(disk) = self.archive_for(id)
            && disk.contains(id)?
        {
            let mut entries = Vec::new();
            disk.entries(|entry| {
                entries.push(entry);
                Ok(())
            })?;
            entries.append(&mut self.tail);
            self.tail = entries;
            self.saved = None;
        }
        self.tail.retain_mut(|entry| entry.0 != id || keep(entry));
        if self.tail.len() >= BATCH {
            let _ = self.spill();
        }
        crate::session::trim_vec(&mut self.tail);
        Ok(())
    }

    fn spill(&mut self) -> io::Result<()> {
        let count = self.tail.len();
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
            next.files = saved.files;
            *saved = next;
        }
        let mut batch = Vec::with_capacity(BATCH * RECORD);
        let original_end = saved.end;
        let mut files = saved.files;
        for chunk in self.tail[..count].chunks(BATCH) {
            batch.clear();
            for ((dev, ino), span, hash) in chunk {
                files |= file_bits((*dev, *ino));
                for n in [*dev, *ino, span.start, span.end, *hash] {
                    batch.extend_from_slice(&n.to_ne_bytes());
                }
            }
            if let Err(e) = saved.append(&batch) {
                saved.end = original_end;
                return Err(e);
            }
        }
        saved.files = files;
        self.tail.drain(..count);
        Ok(())
    }

    fn flush_large(&mut self) {
        // If the private file is unavailable, keep every interval in memory.
        if !self.tail.is_empty() && self.tail.len().is_multiple_of(BATCH) {
            let _ = self.spill();
        }
    }

    pub(super) fn record(&mut self, id: (u64, u64), span: Range<u64>, hash: u64) {
        self.tail.push((id, span, hash));
        self.flush_large();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn unrelated_import_keeps_archive_and_partial_batch_spills_again() {
        let (a, b) = ((1, 2), (1, 3));
        let mut writes = Writes::default();
        writes.record(b, 0..1, 0);
        for n in 0..(BATCH as u64 * 2 + 1) {
            writes.record(a, n..n + 1, n);
        }
        let inode = |w: &Writes| w.saved.as_ref().unwrap().file.metadata().unwrap().ino();
        let before = inode(&writes);
        // A saturated summary sends even an unrelated file through the exact check.
        writes.saved.as_mut().unwrap().files = u64::MAX;
        writes
            .retain_file((1, 4), |_| panic!("unrelated owner"))
            .unwrap();
        assert_eq!(inode(&writes), before);
        writes.retain_file(b, |_| false).unwrap();
        assert!(writes.tail.len() < BATCH && writes.saved.is_some());
        let mut count = 0;
        writes
            .visit_file(a, |(_, span, hash)| {
                assert_eq!((span.clone(), *hash), (count..count + 1, count));
                count += 1;
                Ok(())
            })
            .unwrap();
        assert_eq!(count, BATCH as u64 * 2 + 1);
    }
}

use std::fs::File;
use std::io::{self, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::fs::MetadataExt;

// Bash can deliver medium documents through a pipe too. Actual capacity may
// be reduced by the kernel; never wait for a reader that has not started yet.
pub(super) const PIPE_LIMIT: usize = 64 * 1024;

pub(super) fn open(
    data: &[u8],
    pipe_limit: usize,
    session: &crate::Session,
) -> io::Result<OwnedFd> {
    if data.is_empty() {
        return File::open("/dev/null").map(Into::into);
    }
    // An empty pipe can take PIPE_BUF bytes before a reader starts.
    // For a larger document, check whether the complete write fits.
    if data.len() <= libc::PIPE_BUF {
        let (reader, mut writer) = io::pipe()?;
        writer.write_all(data)?;
        return Ok(reader.into());
    }
    // Retrying a short write at RLIMIT_FSIZE sends SIGXFSZ to the shell.
    // If a seekable input would exceed the limit, try an empty pipe even
    // for a shared reader. Never wait for a reader that has yet to start.
    let fits_file = crate::temp::fits_file_limit(data.len() as u64);
    if (data.len() <= pipe_limit || !fits_file && data.len() <= PIPE_LIMIT)
        && let Ok((reader, mut writer)) = io::pipe()
        && unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } == 0
        && writer.write_all(data).is_ok()
    {
        return Ok(reader.into());
    }
    if !fits_file {
        return Err(io::Error::from_raw_os_error(libc::EFBIG));
    }
    #[cfg(target_os = "linux")]
    if let Some((mut writer, reader)) = anonymous_file() {
        writer.write_all(data)?;
        return Ok(reader.into());
    }
    let preferred = crate::temp::preferred(session);
    crate::temp::in_directory(preferred.as_deref(), |dir| temporary(data, dir))
}

// Reopen before writing to supply an independent, read-only description at
// offset zero. A kernel or mount without memfd or procfs uses the named file.
#[cfg(target_os = "linux")]
fn anonymous_file() -> Option<(File, File)> {
    // Reopen for reading even under umask 0777, as for the named fallback.
    let writer = crate::temp::memory_file(c"tonari-here", 0o400)?;
    let fd = writer.as_raw_fd();
    let reader = File::open(format!("/proc/self/fd/{fd}")).ok()?;
    Some((writer, reader))
}

fn temporary(data: &[u8], directory: &std::path::Path) -> io::Result<OwnedFd> {
    let (mut writer, path) = crate::temp::named(&directory.join("tonari-here-XXXXXX"))?;
    let fd = writer.as_raw_fd();
    // The open writer can still fill the document. Reopening through
    // /dev/fd should permit reading without allowing truncation.
    if unsafe { libc::fchmod(fd, 0o400) } < 0 {
        let error = io::Error::last_os_error();
        unsafe { libc::unlink(path.as_ptr().cast()) };
        return Err(error);
    }
    // An independently opened read end cannot write to the document or share
    // the writer's offset. Remove the name before storing the document's bytes.
    let fd = unsafe {
        libc::open(
            path.as_ptr().cast(),
            libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC | libc::O_NONBLOCK,
        )
    };
    let reader = if fd < 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(unsafe { File::from_raw_fd(fd) })
    };
    if unsafe { libc::unlink(path.as_ptr().cast()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let reader = reader?;
    let created = writer.metadata()?;
    let reopened = reader.metadata()?;
    if (created.dev(), created.ino()) != (reopened.dev(), reopened.ino()) {
        return Err(io::Error::other("here-document file was replaced"));
    }
    // Opening nonblocking avoids blocking on a substituted FIFO before the
    // identity check. Deliver a normal, blocking regular file to the command.
    let flags = unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_GETFL) };
    if flags < 0
        || unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_SETFL, flags & !libc::O_NONBLOCK) } < 0
    {
        return Err(io::Error::last_os_error());
    }
    writer.write_all(data)?;
    Ok(reader.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    #[test]
    fn named_fallback_is_unlinked_and_read_only() {
        let data = b"first\nsecond\n";
        let mut reader = File::from(temporary(data, &std::env::temp_dir()).unwrap());
        let meta = reader.metadata().unwrap();
        assert_eq!(meta.mode() & 0o777, 0o400);
        assert_eq!(meta.nlink(), 0);
        assert!(reader.write(b"!").is_err());
        let mut contents = Vec::new();
        reader.read_to_end(&mut contents).unwrap();
        assert_eq!(contents, data);
    }

    #[test]
    fn short_and_large_documents_are_read_only_and_preserve_all_bytes() {
        for len in [
            0,
            1,
            libc::PIPE_BUF,
            8193,
            PIPE_LIMIT,
            PIPE_LIMIT + 1,
            PIPE_LIMIT * 2,
        ] {
            let data = (0..len).map(|i| i as u8).collect::<Vec<_>>();
            let mut file = File::from(open(&data, PIPE_LIMIT, &crate::Session::default()).unwrap());
            let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFD) };
            assert!(flags >= 0 && flags & libc::FD_CLOEXEC != 0);
            assert!(file.write(b"!").is_err());
            let mut copy = Vec::new();
            file.read_to_end(&mut copy).unwrap();
            assert_eq!(copy, data);
        }
    }
}

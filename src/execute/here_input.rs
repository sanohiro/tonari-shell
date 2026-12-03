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
    if data.len() <= pipe_limit
        && let Ok((reader, mut writer)) = io::pipe()
        && unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) } == 0
        && writer.write_all(data).is_ok()
    {
        return Ok(reader.into());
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
    let create = |flags| unsafe { libc::memfd_create(c"tonari-here".as_ptr(), flags) };
    let mut fd = create(libc::MFD_CLOEXEC | libc::MFD_NOEXEC_SEAL);
    // Linux before 6.3 does not recognize MFD_NOEXEC_SEAL.
    if fd < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL) {
        fd = create(libc::MFD_CLOEXEC);
    }
    if fd < 0 {
        return None;
    }
    let writer = unsafe { File::from_raw_fd(fd) };
    // Match the permissions of the named-file fallback, including under umask 0777.
    if unsafe { libc::fchmod(fd, 0o600) } < 0 {
        return None;
    }
    let reader = File::open(format!("/proc/self/fd/{fd}")).ok()?;
    Some((writer, reader))
}

fn temporary(data: &[u8], directory: &std::path::Path) -> io::Result<OwnedFd> {
    let (mut writer, path) = crate::temp::named(&directory.join("tonari-here-XXXXXX"))?;
    let fd = writer.as_raw_fd();
    // mkostemp honors the caller's umask. The shell still needs to reopen the
    // file for reading when even owner-read permission was masked off.
    if unsafe { libc::fchmod(fd, 0o600) } < 0 {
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

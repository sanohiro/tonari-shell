use std::borrow::Cow;
use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::FromRawFd;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub(crate) fn preferred(session: &crate::Session) -> Option<Cow<'_, str>> {
    session
        .scalar_setting("TMPDIR")
        .filter(|s| !s.is_empty() && s != "/tmp")
}

pub(crate) fn in_directory<T>(
    preferred: Option<&str>,
    mut create: impl FnMut(&Path) -> io::Result<T>,
) -> io::Result<T> {
    if let Some(dir) = preferred {
        match create(Path::new(dir)) {
            Err(err)
                if matches!(
                    err.raw_os_error(),
                    Some(
                        libc::ENOENT
                            | libc::ENOTDIR
                            | libc::EACCES
                            | libc::EROFS
                            | libc::ENAMETOOLONG
                            | libc::ELOOP
                            | libc::EPERM
                    )
                ) => {}
            result => return result,
        }
    }
    create(Path::new("/tmp"))
}

pub(crate) fn named(template: &Path) -> io::Result<(File, CString)> {
    let mut path = CString::new(template.as_os_str().as_bytes())?.into_bytes_with_nul();
    // macOS 10.12+ and both Linux libc targets expose mkostemp.
    unsafe extern "C" {
        fn mkostemp(template: *mut libc::c_char, flags: libc::c_int) -> libc::c_int;
    }
    let fd = unsafe { mkostemp(path.as_mut_ptr().cast(), libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // mkostemp only replaces the six trailing Xs in the original C string.
    Ok((unsafe { File::from_raw_fd(fd) }, unsafe {
        CString::from_vec_with_nul_unchecked(path)
    }))
}

// Internal temporary storage must never deliver SIGXFSZ to the shell.
pub(crate) fn fits_file_limit(size: u64) -> bool {
    let mut limit = std::mem::MaybeUninit::uninit();
    unsafe {
        libc::getrlimit(libc::RLIMIT_FSIZE, limit.as_mut_ptr()) == 0
            && size <= limit.assume_init().rlim_cur
    }
}

#[cfg(target_os = "linux")]
pub(crate) fn memory_file(name: &std::ffi::CStr, mode: libc::mode_t) -> Option<File> {
    let create = |flags| unsafe { libc::memfd_create(name.as_ptr(), flags) };
    let mut fd = create(libc::MFD_CLOEXEC | libc::MFD_NOEXEC_SEAL);
    // Linux before 6.3 does not recognize MFD_NOEXEC_SEAL.
    if fd < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EINVAL) {
        fd = create(libc::MFD_CLOEXEC);
    }
    if fd < 0 {
        return None;
    }
    let writer = unsafe { File::from_raw_fd(fd) };
    if unsafe { libc::fchmod(fd, mode) } < 0 {
        return None;
    }
    Some(writer)
}

pub(crate) fn anonymous(template: &Path) -> io::Result<File> {
    let (file, name) = named(template)?;
    if unsafe { libc::unlink(name.as_ptr()) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::fd::AsRawFd;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn named_temporaries_are_distinct_private_and_close_on_exec() {
        let template = std::env::temp_dir().join("tonari-test-XXXXXX");
        let make = || {
            let (file, name) = named(&template).unwrap();
            std::fs::remove_file(std::ffi::OsStr::from_bytes(name.to_bytes())).unwrap();
            let flags = unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETFD) };
            assert!(flags >= 0 && flags & libc::FD_CLOEXEC != 0);
            let meta = file.metadata().unwrap();
            assert_eq!(meta.mode() & 0o077, 0);
            assert_eq!(meta.nlink(), 0);
            (file, meta.ino())
        };
        let (_first, a) = make();
        let (_second, b) = make();
        assert_ne!(a, b);
    }
}

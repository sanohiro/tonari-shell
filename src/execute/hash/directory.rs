// Share the parent-directory lookup for the file-type check on a batch of
// automatic command hashes. Permissions are checked on the original spelling.
use super::{Entry, Table};
use std::ffi::{CStr, CString};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;

fn identity(fd: RawFd, name: &CStr, flags: i32) -> Option<(u64, u64)> {
    let mask = libc::STATX_INO | libc::STATX_MNT_ID;
    let mut st = std::mem::MaybeUninit::<libc::statx>::uninit();
    let rc = unsafe {
        libc::syscall(
            libc::SYS_statx,
            fd,
            name.as_ptr(),
            flags,
            mask,
            st.as_mut_ptr(),
        )
    };
    if rc != 0 {
        return None;
    }
    let st = unsafe { st.assume_init() };
    (st.stx_mask & mask == mask).then_some((st.stx_mnt_id, st.stx_ino))
}

pub(super) fn recheck(table: &mut Table) -> bool {
    let relative = |entry: &Entry| !entry.explicit && entry.path.is_relative();
    let mut entries = table.entries.values().filter(|e| relative(e));
    let Some(first) = entries.next() else {
        table.has_relative_searches = false;
        return true;
    };
    let path = first.path.as_os_str().as_bytes();
    let Some(slash) = path.iter().rposition(|&b| b == b'/') else {
        return false;
    };
    let Ok(parent) = CString::new(&path[..=slash]) else {
        return false;
    };
    let child_name = |e: &Entry| {
        e.path
            .as_os_str()
            .as_bytes()
            .strip_prefix(parent.as_bytes())
            .filter(|tail| !tail.contains(&b'/'))
            .is_some()
    };
    if entries.take(7).take_while(|e| child_name(e)).count() != 7 {
        return false;
    }

    let fd = unsafe {
        libc::open(
            parent.as_ptr(),
            libc::O_PATH | libc::O_DIRECTORY | libc::O_CLOEXEC,
        )
    };
    if fd < 0 {
        return false;
    }
    let dir = unsafe { OwnedFd::from_raw_fd(fd) };
    let Some(id) = identity(dir.as_raw_fd(), c"", libc::AT_EMPTY_PATH) else {
        return false;
    };
    let mut bytes = Vec::new();
    let mut modes = Vec::new();
    for e in table
        .entries
        .values()
        .filter(|e| relative(e) && child_name(e))
    {
        bytes.clear();
        bytes.extend_from_slice(&e.path.as_os_str().as_bytes()[parent.as_bytes().len()..]);
        bytes.push(0);
        let Ok(name) = CStr::from_bytes_with_nul(&bytes) else {
            return false;
        };
        let mut st = std::mem::MaybeUninit::uninit();
        let rc = unsafe { libc::fstatat(dir.as_raw_fd(), name.as_ptr(), st.as_mut_ptr(), 0) };
        modes.push(if rc == 0 {
            unsafe { st.assume_init() }.st_mode
        } else {
            0
        });
    }

    // A command symlink may itself refer to /proc/self/fd/N. Close our
    // descriptor before checking whether any command is actually reachable.
    drop(dir);
    if identity(libc::AT_FDCWD, &parent, 0) != Some(id) {
        return false;
    }

    // BTreeMap visits entries in the same key order in values() and retain().
    let mut modes = modes.into_iter();
    table.has_relative_searches = false;
    table.entries.retain(|_, e| {
        if !relative(e) {
            return true;
        }
        bytes.clear();
        bytes.extend_from_slice(e.path.as_os_str().as_bytes());
        bytes.push(0);
        let full = CStr::from_bytes_with_nul(&bytes);
        let keep = if child_name(e) {
            let mode = modes.next().unwrap();
            mode & libc::S_IFMT == libc::S_IFREG
                && full.is_ok_and(|p| super::super::lookup::executable_mode(p, mode))
        } else {
            full.is_ok_and(|p| super::super::lookup::check_candidate(p).unwrap_or(false))
        };
        table.has_relative_searches |= keep;
        keep
    });
    true
}

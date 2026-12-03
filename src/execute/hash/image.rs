// ENOEXEC keeps the command hash and lexical subshell level across a fresh
// interpreter image. Carry only that interpreter state, through private argv.
// A large table spills to an unlinked file if the kernel rejects the argv size.
use super::{Alternate, CwdPaths, Entry, Table};
use std::cell::Cell;
use std::ffi::{CStr, CString, OsStr, OsString};
use std::io::{self, Read, Seek, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

const MARK: &CStr = c"\xfftonari-script-image";
fn invalid() -> io::Error {
    io::Error::from(io::ErrorKind::InvalidData)
}

pub(crate) fn marked(name: &OsStr) -> bool {
    name.as_bytes() == MARK.to_bytes()
}

pub(crate) fn launch<T>(
    session: &crate::Session,
    depth: u32,
    args: &[*const libc::c_char],
    mut run: impl FnMut(&[*const libc::c_char]) -> io::Result<T>,
) -> io::Result<T> {
    if depth == 0 && session.hashes.entries.is_empty() {
        return run(args);
    }
    let mut fields = vec![
        CString::new(depth.to_string())?,
        CString::new(session.hashes.entries.len().to_string())?,
    ];
    for (name, entry) in &session.hashes.entries {
        fields.push(CString::new(name.as_bytes())?);
        fields.push(CString::new(entry.path.as_os_str().as_bytes())?);
        fields.push(CString::new(entry.hits.get().to_string())?);
        fields.push(if entry.explicit { c"1" } else { c"0" }.into());
        match &entry.current_candidate {
            None => fields.push(c"-".into()),
            Some(Alternate::Path(p)) => {
                fields.push(c"p".into());
                fields.push(CString::new(p.as_os_str().as_bytes())?);
            }
            Some(Alternate::Cwd(p)) => {
                fields.push(c"c".into());
                for path in [Some(&p.local), p.relative_winner.as_ref()].into_iter() {
                    fields.push(CString::new(
                        path.map_or(b"".as_slice(), |p| p.as_os_str().as_bytes()),
                    )?);
                }
                for path in &p.candidates {
                    fields.push(CString::new(path.as_os_str().as_bytes())?);
                }
                fields.push(c"".into());
            }
        }
    }
    let mut argv = vec![MARK.as_ptr(), c"a".as_ptr()];
    argv.extend(fields.iter().map(|s| s.as_ptr()));
    argv.extend_from_slice(args);
    match run(&argv) {
        Err(error) if error.raw_os_error() == Some(libc::E2BIG) => {}
        result => return result,
    }
    let mut file = crate::temp::in_directory(crate::temp::preferred(session).as_deref(), |dir| {
        let (file, path) = crate::temp::named(&dir.join("tonari-image-XXXXXX"))?;
        std::fs::remove_file(OsStr::from_bytes(path.to_bytes()))?;
        Ok(file)
    })?;
    {
        let mut w = io::BufWriter::new(&mut file);
        for field in fields {
            w.write_all(field.as_bytes_with_nul())?;
        }
        w.flush()?;
    }
    file.rewind()?;
    let fd = crate::execute::private_fd(file.into())?;
    if unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    let name = CString::new(fd.as_raw_fd().to_string())?;
    argv.clear();
    argv.extend([MARK.as_ptr(), c"f".as_ptr(), name.as_ptr()]);
    argv.extend_from_slice(args);
    run(&argv)
}

pub(crate) fn read(args: &mut impl Iterator<Item = OsString>) -> io::Result<(Table, u32)> {
    match args.next().as_deref().and_then(OsStr::to_str) {
        Some("a") => decode(args),
        Some("f") => {
            let fd: i32 = number(args.next().ok_or_else(invalid)?)?;
            if fd < 3 || unsafe { libc::fcntl(fd, libc::F_GETFD) } < 0 {
                return Err(invalid());
            }
            let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
            use std::os::unix::fs::MetadataExt;
            let info = file.metadata()?;
            if !info.is_file() || info.nlink() != 0 {
                return Err(invalid());
            }
            let mut data = Vec::new();
            file.read_to_end(&mut data)?;
            decode(
                &mut data
                    .split(|&c| c == 0)
                    .map(|s| OsString::from_vec(s.to_vec())),
            )
        }
        _ => Err(invalid()),
    }
}

fn number<T: std::str::FromStr>(text: OsString) -> io::Result<T> {
    text.to_str()
        .and_then(|s| s.parse().ok())
        .ok_or_else(invalid)
}

fn decode(args: &mut impl Iterator<Item = OsString>) -> io::Result<(Table, u32)> {
    let mut next = || args.next().ok_or_else(invalid);
    let depth = number(next()?)?;
    let entries: usize = number(next()?)?;
    let mut table = Table::default();
    for _ in 0..entries {
        let name = next()?;
        let path = PathBuf::from(next()?);
        let hits = Cell::new(number(next()?)?);
        let explicit = match next()?.as_bytes() {
            b"1" => true,
            b"0" => false,
            _ => return Err(invalid()),
        };
        let current_candidate = match next()?.as_bytes() {
            b"-" => None,
            b"p" => Some(Alternate::Path(next()?.into())),
            b"c" => {
                let local = next()?.into();
                let winner = next()?;
                let relative_winner = (!winner.is_empty()).then(|| PathBuf::from(winner));
                let mut candidates = Vec::new();
                loop {
                    let name = next()?;
                    if name.is_empty() {
                        break;
                    }
                    candidates.push(name.into());
                }
                Some(Alternate::Cwd(Box::new(CwdPaths {
                    local,
                    candidates,
                    relative_winner,
                })))
            }
            _ => return Err(invalid()),
        };
        table.insert(
            &name.into_string().map_err(|_| invalid())?,
            Entry {
                path,
                hits,
                explicit,
                current_candidate,
            },
        );
    }
    Ok((table, depth))
}

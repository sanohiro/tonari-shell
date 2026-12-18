use super::array::TargetError;
use super::{Component, DirectoryError, MetadataExt, OsStrExt, PathBuf, Rc, Session};
use crate::Flow;
use std::io::{self, Write};
use std::path::Path;

fn printable_path(path: &Path) -> String {
    crate::word::quote::printable(&path.to_string_lossy()).into_owned()
}

impl DirectoryError {
    fn into_io(self) -> io::Error {
        match self {
            Self::Assignment(e) | Self::Binding(e) | Self::NoPath(e) | Self::Other(e) => e,
        }
    }

    fn report(self, command: &str, status: u8) -> Flow {
        let flow = match &self {
            Self::Assignment(_) => Flow::Unwind(1),
            Self::Binding(_) => Flow::Continue(1),
            _ => Flow::Continue(status),
        };
        diagnostic!(
            "{command}: {}",
            crate::builtins::os_message(&self.into_io())
        );
        flow
    }
}

pub(super) fn physical_path() -> io::Result<std::path::PathBuf> {
    with_physical_path(|path| Ok(path.to_owned()))
}

fn with_physical_path<T>(use_path: impl FnOnce(&Path) -> io::Result<T>) -> io::Result<T> {
    #[cfg(target_os = "macos")]
    if let Some(path) = vnode_cwd(&mut [0; 12 + libc::PATH_MAX as usize]) {
        return use_path(path);
    }
    // Avoid getcwd(NULL, 0)'s growing allocation for ordinary paths.
    let mut path = [std::mem::MaybeUninit::<libc::c_char>::uninit(); 512];
    let result = unsafe { libc::getcwd(path.as_mut_ptr().cast(), path.len()) };
    if !result.is_null() {
        let bytes = unsafe { std::ffi::CStr::from_ptr(result) }.to_bytes();
        return use_path(Path::new(std::ffi::OsStr::from_bytes(bytes)));
    }
    let error = io::Error::last_os_error();
    if !matches!(
        error.raw_os_error(),
        Some(libc::ERANGE | libc::ENAMETOOLONG)
    ) {
        return Err(error);
    }
    let path = match std::env::current_dir() {
        Err(e) if e.raw_os_error() == Some(libc::ENAMETOOLONG) => long_physical_path(),
        result => result,
    }?;
    use_path(&path)
}

// Darwin can resolve the current vnode's physical path in one attribute query.
// Validate the returned name before printing it: the cwd may be unlinked or
// replaced, and volumes can truncate or omit the variable-length attribute.
#[cfg(target_os = "macos")]
fn vnode_cwd(buf: &mut [u8]) -> Option<&Path> {
    let mut attrs = unsafe { std::mem::zeroed::<libc::attrlist>() };
    attrs.bitmapcount = libc::ATTR_BIT_MAP_COUNT as _;
    attrs.commonattr = libc::ATTR_CMN_FULLPATH;
    let status = unsafe {
        libc::getattrlist(
            c".".as_ptr(),
            (&raw mut attrs).cast(),
            buf.as_mut_ptr().cast(),
            buf.len(),
            libc::FSOPT_REPORT_FULLSIZE,
        )
    };
    if status != 0 {
        return None;
    }
    // The packed result is a u32 length followed by an attrreference_t.
    let word = |offset| {
        buf.get(offset..offset + 4)?
            .try_into()
            .ok()
            .map(u32::from_ne_bytes)
    };
    let returned = word(0)? as usize;
    let start = 4usize.checked_add(word(4)? as usize)?;
    let end = start.checked_add(word(8)? as usize)?;
    let bytes = buf.get(..returned)?.get(start..end)?.strip_suffix(&[0])?;
    let path = Path::new(std::ffi::OsStr::from_bytes(bytes));
    (path.is_absolute() && same_directory(path, Path::new("."))).then_some(path)
}

// Validate a cached absolute name component by component when it will not fit
// in a single pathname argument. Physical pwd must reject every symbolic link.
pub(super) fn long_cwd_matches(path: &Path, physical: bool) -> bool {
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let Ok(mut directory) = File::open("/") else {
        return false;
    };
    let mut bytes = Vec::new();
    let flags = libc::O_DIRECTORY
        | libc::O_RDONLY
        | libc::O_CLOEXEC
        | if physical { libc::O_NOFOLLOW } else { 0 };
    for part in path.components() {
        let std::path::Component::Normal(name) = part else {
            continue;
        };
        bytes.clear();
        bytes.extend_from_slice(name.as_bytes());
        bytes.push(0);
        let fd = unsafe { libc::openat(directory.as_raw_fd(), bytes.as_ptr().cast(), flags) };
        if fd < 0 {
            return false;
        }
        directory = unsafe { File::from_raw_fd(fd) };
    }
    match (directory.metadata(), std::fs::metadata(".")) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

// Some getcwd implementations cannot return a name longer than PATH_MAX.
// Walk open directories without changing the shell's working directory.
#[cold]
fn long_physical_path() -> io::Result<std::path::PathBuf> {
    use std::ffi::{CStr, OsStr};
    use std::fs::File;
    use std::os::fd::{AsRawFd, FromRawFd, IntoRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    let mut child = File::open(".")?;
    let mut here = child.metadata()?;
    let mut parts = Vec::new();
    loop {
        let fd = unsafe {
            libc::openat(
                child.as_raw_fd(),
                c"..".as_ptr(),
                libc::O_RDONLY | libc::O_DIRECTORY | libc::O_CLOEXEC,
            )
        };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        let parent = unsafe { File::from_raw_fd(fd) };
        let up = parent.metadata()?;
        if (here.dev(), here.ino()) == (up.dev(), up.ino()) {
            break;
        }
        let reader = parent.try_clone()?;
        let stream = unsafe { libc::fdopendir(reader.as_raw_fd()) };
        if stream.is_null() {
            return Err(io::Error::last_os_error());
        }
        let _ = reader.into_raw_fd();
        let found = loop {
            let entry = unsafe { libc::readdir(stream) };
            if entry.is_null() {
                break None;
            }
            if !matches!(unsafe { (*entry).d_type }, libc::DT_DIR | libc::DT_UNKNOWN) {
                continue;
            }
            let name = unsafe { CStr::from_ptr((*entry).d_name.as_ptr()) };
            if matches!(name.to_bytes(), b"." | b"..") {
                continue;
            }
            let mut st = std::mem::MaybeUninit::uninit();
            if unsafe {
                libc::fstatat(
                    fd,
                    name.as_ptr(),
                    st.as_mut_ptr(),
                    libc::AT_SYMLINK_NOFOLLOW,
                )
            } == 0
            {
                let st = unsafe { st.assume_init() };
                #[allow(
                    clippy::unnecessary_cast,
                    reason = "dev_t is i32 on Darwin and u64 on Linux; MetadataExt::dev returns u64"
                )]
                let device = st.st_dev as u64;
                if device == here.dev() && st.st_ino == here.ino() {
                    break Some(OsStr::from_bytes(name.to_bytes()).to_owned());
                }
            }
        };
        unsafe { libc::closedir(stream) };
        parts.push(found.ok_or_else(|| io::Error::from_raw_os_error(libc::ENOENT))?);
        child = parent;
        here = up;
    }
    let mut path = std::path::PathBuf::from("/");
    path.extend(parts.into_iter().rev());
    Ok(path)
}

impl Session {
    pub(crate) fn stack_index(&self, word: &str) -> Option<usize> {
        let digits = word.strip_prefix(['+', '-']).unwrap_or(word);
        if !digits.as_bytes().first()?.is_ascii_digit() {
            return None;
        }
        let n = digits.parse::<usize>().ok()?;
        if word.starts_with('-') {
            self.dir_stack.len().checked_sub(n)
        } else {
            (n <= self.dir_stack.len()).then_some(n)
        }
    }

    fn stack_path(&self, i: usize) -> Option<&str> {
        if i == 0 {
            return self.logical_directory_ref().ok()?.to_str();
        }
        self.dir_stack
            .len()
            .checked_sub(i)
            .map(|n| self.dir_stack[n].as_str())
    }

    pub(crate) fn stack_entry(&self, i: usize) -> Option<String> {
        self.stack_path(i).map(str::to_owned)
    }

    fn show_stack(
        &self,
        out: &mut dyn Write,
        only: Option<usize>,
        long: bool,
        vertical: bool,
        numbered: bool,
    ) -> u8 {
        let home = (!long).then(|| self.get("HOME")).flatten();
        let first = only.unwrap_or(0);
        let last = only.unwrap_or(self.dir_stack.len());
        for i in first..=last {
            let Some(path) = self.stack_path(i) else {
                return 1;
            };
            let name = home
                .as_deref()
                .filter(|h| !h.is_empty() && *h != "/")
                .and_then(|h| path.strip_prefix(h))
                .filter(|s| s.is_empty() || s.starts_with('/'));
            let result = (|| {
                if numbered {
                    if i < 10 {
                        out.write_all(b" ")?;
                    }
                    out.write_all(itoa::Buffer::new().format(i).as_bytes())?;
                    out.write_all(b"  ")?;
                }
                if let Some(tail) = name {
                    out.write_all(b"~")?;
                    out.write_all(tail.as_bytes())?;
                } else {
                    out.write_all(path.as_bytes())?;
                }
                out.write_all(if vertical || numbered || i == last {
                    b"\n"
                } else {
                    b" "
                })
            })();
            if result.is_err() {
                return 1;
            }
        }
        u8::from(out.flush().is_err())
    }

    pub fn directory_stack(&mut self, command: &str, args: &[String], out: &mut dyn Write) -> Flow {
        #[derive(Clone, Copy, PartialEq)]
        enum StackOp {
            List,
            Push,
            Pop,
        }
        let op = match command {
            "dirs" => StackOp::List,
            "pushd" => StackOp::Push,
            "popd" => StackOp::Pop,
            _ => unreachable!("directory stack builtin dispatch"),
        };
        let (mut long, mut vertical, mut numbered, mut clear, mut no_cd) =
            (false, false, false, false, false);
        let usage = match op {
            StackOp::List => "dirs [-clpv] [+N] [-N]",
            StackOp::Pop => "popd [-n] [+N | -N]",
            StackOp::Push => "pushd [-n] [+N | -N | dir]",
        };
        let mut args = args.iter();
        let mut operand = None;
        let mut index_word = None;
        for arg in args.by_ref() {
            let word = arg.as_str();
            match word {
                "--" => {
                    if op == StackOp::Push {
                        operand = args.next().map(String::as_str);
                    }
                    break;
                }
                "-n" if op != StackOp::List => no_cd = true,
                "-l" if op == StackOp::List => long = true,
                "-p" if op == StackOp::List => vertical = true,
                "-v" if op == StackOp::List => numbered = true,
                "-c" if op == StackOp::List => clear = true,
                _ if word.starts_with(['-', '+']) && !(op == StackOp::Push && word == "-") => {
                    if word[1..].parse::<i64>().is_err()
                        || !word.as_bytes()[1..].iter().all(u8::is_ascii_digit)
                    {
                        diagnostic!("{command}: {word}: invalid number");
                        stderr_line!("{command}: usage: {usage}");
                        return Flow::Continue(2);
                    }
                    index_word = Some(word);
                }
                _ if op == StackOp::Push => {
                    operand = Some(word);
                    break;
                }
                _ => {
                    let reason = if op == StackOp::List {
                        "invalid option"
                    } else {
                        "invalid argument"
                    };
                    diagnostic!("{command}: {word}: {reason}");
                    stderr_line!("{command}: usage: {usage}");
                    return Flow::Continue(2);
                }
            }
        }
        if clear {
            self.dir_stack.clear();
            crate::session::trim_vec(&mut self.dir_stack);
            return Flow::Continue(0);
        }
        let len = 1 + self.dir_stack.len();
        let slot = match index_word {
            Some(text) => match self.stack_index(text) {
                Some(i) => Some(i),
                None => {
                    if self.dir_stack.is_empty() {
                        diagnostic!("{command}: directory stack empty");
                    } else {
                        diagnostic!(
                            "{command}: {}: directory stack index out of range",
                            if op == StackOp::List {
                                &text[1..]
                            } else {
                                text
                            }
                        );
                    }
                    return Flow::Continue(1);
                }
            },
            None => None,
        };
        if op == StackOp::Push && !no_cd && slot.is_none() && args.next().is_some() {
            diagnostic!("{command}: too many arguments");
            return Flow::Continue(1);
        }
        if op == StackOp::List {
            return Flow::Continue(self.show_stack(out, slot, long, vertical, numbered));
        }
        let result = (|| -> Result<(), DirectoryError> {
            if op == StackOp::Pop {
                let i = slot.unwrap_or(0);
                if self.dir_stack.is_empty() {
                    return Err(io::Error::other("directory stack empty").into());
                }
                if i == 0 {
                    if !no_cd {
                        let target = self.dir_stack.last().unwrap().clone();
                        self.change_directory(Path::new(&target), self.physical, false, true)?;
                    }
                    self.dir_stack.pop();
                } else {
                    self.dir_stack.remove(len - 1 - i);
                }
                super::trim_vec(&mut self.dir_stack);
            } else if let Some(i) = slot {
                if !no_cd || i != 0 {
                    let cwd = self
                        .stack_entry(0)
                        .ok_or_else(|| io::Error::other("cannot read current directory"))?;
                    let result = if no_cd {
                        Ok(())
                    } else {
                        let target = if i == 0 {
                            std::borrow::Cow::Borrowed(cwd.as_str())
                        } else {
                            std::borrow::Cow::Owned(self.dir_stack[len - 1 - i].clone())
                        };
                        self.change_directory(
                            Path::new(target.as_ref()),
                            self.physical,
                            false,
                            true,
                        )
                    };
                    // A binding can fail after chdir. The former cwd
                    // still belongs in the stack, unlike a failed chdir.
                    if i != 0 && matches!(result, Ok(()) | Err(DirectoryError::Binding(_))) {
                        self.dir_stack.push(cwd);
                        self.dir_stack.rotate_right(i);
                        self.dir_stack.pop();
                    }
                    result?;
                }
            } else if let Some(dir) = operand {
                if no_cd {
                    self.dir_stack.push(dir.to_owned());
                } else {
                    let cwd = self
                        .stack_entry(0)
                        .ok_or_else(|| io::Error::other("cannot read current directory"))?;
                    if dir == "-" {
                        let old = self
                            .get("OLDPWD")
                            .ok_or_else(|| io::Error::other("OLDPWD not set"))?;
                        self.change_directory(Path::new(&old), self.physical, true, true)?;
                    } else {
                        self.change_directory(Path::new(dir), self.physical, false, true)?;
                    }
                    self.dir_stack.push(cwd);
                }
            } else if !no_cd {
                let cwd = self
                    .stack_entry(0)
                    .ok_or_else(|| io::Error::other("cannot read current directory"))?;
                let next = self
                    .dir_stack
                    .last()
                    .ok_or_else(|| io::Error::other("no other directory"))?
                    .clone();
                let result = self.change_directory(Path::new(&next), self.physical, false, true);
                if matches!(result, Ok(()) | Err(DirectoryError::Binding(_))) {
                    *self.dir_stack.last_mut().unwrap() = cwd;
                }
                result?;
            }
            Ok(())
        })();
        if let Err(e) = result {
            return e.report(command, 1);
        }
        if op == StackOp::Push && no_cd && (operand.is_none() || slot.is_some()) {
            return Flow::Continue(0);
        }
        Flow::Continue(self.show_stack(out, None, false, false, false))
    }
}

impl Session {
    pub(crate) fn initialize_directory(
        &mut self,
        inherited: Option<&Path>,
        interactive_login: bool,
        posix_startup: bool,
    ) {
        if let Some(path) = inherited
            && path.is_absolute()
            && same_directory(path, Path::new("."))
        {
            let bytes = path.as_os_str().as_bytes();
            let normalized = bytes.len() > 1
                && (bytes.ends_with(b"/")
                    || bytes[1..]
                        .split(|&b| b == b'/')
                        .any(|s| matches!(s, b"" | b"." | b"..")));
            if !normalized {
                self.logical_cwd = std::cell::OnceCell::from(path.to_owned());
                return;
            }
            if let Ok(cwd) = normalize_directory(path)
                && same_directory(&cwd, Path::new("."))
            {
                if posix_startup {
                    let value = cwd.to_str().map(str::to_owned);
                    self.variables
                        .insert("PWD".into(), super::Variable::scalar(value, true));
                }
                self.logical_cwd = std::cell::OnceCell::from(cwd);
                return;
            }
        }
        let home = if interactive_login {
            self.personal_home()
                .map(|s| PathBuf::from(s.as_ref()))
                .filter(|p| p.is_absolute() && same_directory(p, Path::new(".")))
        } else {
            None
        };
        let cwd = home.or_else(|| physical_path().ok());
        let value = cwd.as_deref().and_then(Path::to_str).map(str::to_owned);
        if let Some(cwd) = cwd {
            self.logical_cwd = std::cell::OnceCell::from(cwd);
        }
        self.variables
            .insert("PWD".into(), super::Variable::scalar(value, true));
    }

    pub(crate) fn logical_directory_ref(&self) -> io::Result<&Path> {
        if let Some(cwd) = self.logical_cwd.get() {
            return Ok(cwd);
        }
        let cwd = physical_path()?;
        Ok(self.logical_cwd.get_or_init(|| cwd))
    }

    pub(crate) fn query_directory(
        &self,
        update_parent: bool,
    ) -> io::Result<std::borrow::Cow<'_, Path>> {
        // Captured type/command queries must not initialize the parent's cwd cache.
        if !update_parent && self.logical_cwd.get().is_none() {
            return physical_path().map(std::borrow::Cow::Owned);
        }
        self.logical_directory_ref().map(std::borrow::Cow::Borrowed)
    }

    pub fn logical_directory(&self) -> io::Result<PathBuf> {
        self.logical_directory_ref().map(Path::to_owned)
    }

    pub(crate) fn capture_pwd(&mut self, physical: bool, out: &mut dyn Write) -> io::Result<()> {
        let initialized = self.logical_cwd.get().is_some();
        let result = self.write_pwd(physical, out);
        // A substitution must not establish the parent's logical directory.
        if !initialized {
            self.logical_cwd.take();
        }
        result
    }

    pub(crate) fn write_pwd(&mut self, physical: bool, out: &mut dyn Write) -> io::Result<()> {
        if !physical && !self.posix {
            return write_path(self.logical_directory_ref()?, out);
        }
        if physical {
            if let Some(path) = self.logical_cwd.get()
                && path.as_os_str().len() >= libc::PATH_MAX as usize
                && long_cwd_matches(path, true)
            {
                return write_path(path, out);
            }
            return with_physical_path(|path| write_path(path, out));
        }
        let path = {
            self.logical_directory().and_then(|path| {
                if same_directory(&path, Path::new("."))
                    || path.as_os_str().len() >= libc::PATH_MAX as usize
                        && long_cwd_matches(&path, false)
                {
                    Ok(path)
                } else {
                    let actual = physical_path()?;
                    self.logical_cwd = std::cell::OnceCell::from(actual.clone());
                    Ok(actual)
                }
            })
        }?;
        write_path(&path, out)
    }

    pub fn directory_builtin(&mut self, name: &str, args: &[String]) -> Flow {
        let mut physical = self.physical;
        let mut require_pwd = false;
        let mut args = args;
        while let Some(opt) = crate::builtins::flags::next(&mut args) {
            for flag in opt[1..].chars() {
                match flag {
                    'L' => physical = false,
                    'P' => physical = true,
                    'e' if name == "cd" => require_pwd = true,
                    _ => {
                        diagnostic!("{name}: unsupported option {opt}");
                        return Flow::Continue(2);
                    }
                }
            }
        }
        let result = if name == "pwd" {
            self.write_pwd(physical, &mut crate::builtins::StdoutFd(None))
        } else {
            if args.len() > 1 {
                diagnostic!("cd: too many arguments");
                return Flow::Continue(2);
            }
            // POSIX reserves status 1 for a successful physical chdir whose
            // new pathname could not be obtained. GNU mode uses its usual 1.
            let change_failed = if self.posix && physical && require_pwd {
                2
            } else {
                1
            };
            let arg = args.first().map(String::as_str);
            let (target, previous) = match arg {
                None => (self.get("HOME"), false),
                Some("-") => (self.get("OLDPWD"), true),
                Some(s) => (Some(s.into()), false),
            };
            let Some(target) = target else {
                diagnostic!("cd: {} not set", if previous { "OLDPWD" } else { "HOME" });
                return Flow::Continue(change_failed);
            };
            if target.is_empty() && arg == Some("") {
                diagnostic!("cd: null directory");
                return Flow::Continue(change_failed);
            }
            match self.change_directory(Path::new(&target), physical, previous, arg.is_some()) {
                Ok(()) => return Flow::Continue(0),
                Err(DirectoryError::NoPath(e)) => {
                    if require_pwd || !self.posix {
                        diagnostic!(
                            "cd: error retrieving current directory: getcwd: cannot access parent directories: {}",
                            crate::builtins::os_message(&e)
                        );
                    }
                    return Flow::Continue(u8::from(physical && require_pwd));
                }
                Err(e) => return e.report("cd", change_failed),
            }
        };
        Flow::Continue(result.map_or_else(
            |e| {
                diagnostic!("{name}: {}", crate::builtins::os_message(&e));
                1
            },
            |()| 0,
        ))
    }

    pub(crate) fn revisit_directory(&mut self, forward: bool) -> io::Result<bool> {
        let Some(visits) = &mut self.visits else {
            return Ok(false);
        };
        let mut index = visits.current;
        while let Some(next) = index.checked_add_signed(if forward { 1 } else { -1 }) {
            let Some(path) = visits.paths.get(next) else {
                break;
            };
            // Visits already contain normalized absolute paths. Resolve them once in the kernel.
            match std::env::set_current_dir(path) {
                Ok(()) => {
                    let cwd = path.clone();
                    Rc::make_mut(visits).current = next;
                    let old_pwd = self.get("PWD");
                    self.hashes.directory_changed();
                    self.finish_directory_change(cwd, old_pwd)
                        .map_err(DirectoryError::into_io)?;
                    return Ok(true);
                }
                Err(e)
                    if matches!(
                        e.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    index = next
                }
                Err(e) => {
                    return Err(io::Error::new(
                        e.kind(),
                        format!(
                            "{}: {}",
                            printable_path(path),
                            crate::builtins::os_message(&e)
                        ),
                    ));
                }
            }
        }
        Ok(false)
    }

    // Resolve a simple logical cd exactly as change_directory would try it
    // first. The caller must fall back if opening or searching this path fails.
    pub(crate) fn isolated_directory(&self, target: &str) -> Option<PathBuf> {
        if self.physical
            || self.posix
            || self.variables.contains_key("CDPATH")
            || target.is_empty()
            || target.starts_with('-')
            || target.contains('/')
            || matches!(target, "." | "..")
            || ["PWD", "OLDPWD"].iter().any(|name| {
                self.variables.get(*name).is_some_and(|v| {
                    v.readonly
                        || v.integer
                        || v.dynamic
                        || v.nameref
                        || v.elements.is_some()
                        || v.letter_case.is_some()
                })
            })
        {
            return None;
        }
        let base = self.query_directory(false).ok()?;
        normalize_directory(&base.join(target)).ok()
    }

    fn change_directory(
        &mut self,
        target: &Path,
        physical: bool,
        previous: bool,
        explicit: bool,
    ) -> Result<(), DirectoryError> {
        let requested = target;
        // Bash logical cd treats an explicitly empty HOME/OLDPWD as the
        // current directory. An explicitly empty command operand is invalid.
        let target = if !physical && target.as_os_str().is_empty() && (!explicit || previous) {
            Path::new(".")
        } else {
            target
        };
        let old_pwd = self.get("PWD");
        let base = self.logical_directory();
        let cdpath = if explicit
            && !previous
            && matches!(target.components().next(), Some(Component::Normal(_)))
        {
            self.get("CDPATH")
        } else {
            None
        };
        let mut paths = cdpath
            .iter()
            .flat_map(std::env::split_paths)
            .map(|dir| {
                let print = !dir.as_os_str().is_empty();
                (dir.join(target), print)
            })
            .chain(std::iter::once_with(|| (target.to_owned(), previous)));
        let mut variable = target
            .to_str()
            .filter(|_| explicit && !previous && self.shopt.cdable_vars);
        let mut spell = self.interactive && self.shopt.cdspell && explicit && !previous;
        let mut error = io::Error::from(io::ErrorKind::NotFound);
        loop {
            let (candidate, print, via_variable) = if let Some((path, print)) = paths.next() {
                (path, print, false)
            } else if let Some(value) = variable.take().and_then(|name| self.get(name)) {
                (PathBuf::from(value), false, true)
            } else if std::mem::take(&mut spell)
                && let Some(path) = crate::complete::corrected_directory(target)
            {
                (path, false, true)
            } else {
                break;
            };
            if candidate.as_os_str().is_empty() {
                continue;
            }
            let logical = if physical {
                None
            } else {
                let joined = if candidate.is_absolute() {
                    Some(candidate.clone())
                } else {
                    base.as_ref().ok().map(|base| base.join(&candidate))
                };
                joined
                    .as_deref()
                    .and_then(|path| normalize_directory(path).ok())
            };
            // A renamed ancestor can invalidate the logical path while the
            // process still has a valid current directory for a relative chdir.
            let logical = match logical {
                Some(path) => match std::env::set_current_dir(&path) {
                    Ok(()) => Some(path),
                    Err(e)
                        if e.raw_os_error() == Some(libc::ENAMETOOLONG)
                            && candidate.is_relative() =>
                    {
                        // The full name exceeded the kernel argument limit. Relative
                        // chdir still establishes this logical name, including symlinks.
                        if let Err(err) = std::env::set_current_dir(&candidate) {
                            error = err;
                            continue;
                        }
                        Some(path)
                    }
                    Err(e) if self.posix => {
                        error = e;
                        continue;
                    }
                    Err(_) => None,
                },
                None => None,
            };
            if logical.is_none()
                && let Err(e) = std::env::set_current_dir(&candidate)
            {
                error = e;
                continue;
            }
            let cwd = match logical {
                Some(cwd) => cwd,
                None => match physical_path().and_then(|path| {
                    path.to_str().map(|_| ()).ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "non-UTF-8 directory")
                    })?;
                    Ok(path)
                }) {
                    Ok(path) => path,
                    Err(e) => {
                        // Physical names outside Tonari's text domain are rare.
                        // Recover through the previous logical path on this branch
                        // only. If an ancestor was also renamed, forget the stale
                        // name and retain OLDPWD for explicit recovery.
                        if e.kind() == io::ErrorKind::InvalidData
                            && base
                                .as_ref()
                                .is_ok_and(|old| std::env::set_current_dir(old).is_ok())
                        {
                            self.hashes.directory_changed();
                            return Err(DirectoryError::Other(e));
                        }
                        self.hashes.directory_changed();
                        self.logical_cwd.take();
                        if let Some(old) = &old_pwd {
                            self.assign("OLDPWD", old);
                        }
                        let exported = self.is_exported("PWD");
                        self.unset_variable("PWD");
                        if let Some(pwd) = self.variables.get_mut("PWD") {
                            pwd.exported = exported;
                        }
                        return Err(DirectoryError::NoPath(e));
                    }
                },
            };
            self.hashes.directory_changed();
            self.logical_cwd.take();
            if self.interactive && base.as_deref().ok() != Some(cwd.as_path()) {
                Rc::make_mut(self.visits.get_or_insert_with(Rc::default)).record(base.ok(), &cwd);
            }
            // Output and variable assignments both follow a successful
            // chdir. A write failure must not mask an arithmetic failure.
            let written = if previous {
                print_path(requested)
            } else if print {
                print_path(&cwd)
            } else if via_variable {
                print_path(&candidate)
            } else {
                Ok(())
            };
            let result = self.finish_directory_change(cwd, old_pwd);
            if let Err(e) = written {
                if result.is_ok() {
                    return Err(DirectoryError::Binding(e));
                }
                diagnostic!("cd: {}", crate::builtins::os_message(&e));
            }
            return result;
        }
        Err(DirectoryError::Other(io::Error::new(
            error.kind(),
            format!(
                "{}: {}",
                printable_path(target),
                crate::builtins::os_message(&error)
            ),
        )))
    }

    fn finish_directory_change(
        &mut self,
        cwd: PathBuf,
        old_pwd: Option<String>,
    ) -> Result<(), DirectoryError> {
        self.logical_cwd = std::cell::OnceCell::from(cwd.clone());
        let path = cwd
            .to_str()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "non-UTF-8 directory"))?;
        let old = self.bind_directory("OLDPWD", old_pwd.as_deref());
        if matches!(old, Err(DirectoryError::Assignment(_))) {
            return old;
        }
        let current = self.bind_directory("PWD", Some(path));
        if current.is_err() {
            if let Err(e) = old {
                diagnostic!("{}", e.into_io());
            }
            return current;
        }
        old
    }

    fn bind_directory(&mut self, name: &str, value: Option<&str>) -> Result<(), DirectoryError> {
        if self.readonly(name) {
            let target = self
                .reference_name(name)
                .unwrap_or(std::borrow::Cow::Borrowed(name));
            return Err(DirectoryError::Binding(io::Error::other(format!(
                "{target}: readonly variable"
            ))));
        }
        if let Some(value) = value
            && !self.is_nameref(name)
            && !self.integer(name)
        {
            self.assign(name, value);
            return Ok(());
        }
        let result = match value {
            Some(value) => self.assign_shell_target(name, value),
            None => self.clear_oldpwd(),
        };
        result.map_err(|error| {
            let message = |reason| io::Error::other(format!("{name}: {reason}"));
            match error {
                TargetError::Binding(reason) => DirectoryError::Binding(message(reason)),
                TargetError::Arithmetic(reason) => DirectoryError::Assignment(message(reason)),
            }
        })
    }

    // Bash binds a missing PWD as a null value. Preserve the destination's
    // attributes, including an existing name reference and other elements.
    fn clear_oldpwd(&mut self) -> Result<(), TargetError> {
        let target = self.reference_name("OLDPWD")?;
        let (base, index) = super::array::subscript(&target)
            .map_or((target.as_ref(), None), |(base, expr)| (base, Some(expr)));
        if self.integer(base) {
            return self.assign_shell_target("OLDPWD", "0");
        }
        if self.is_associative(base) {
            let key = self.stored_target_key(index.unwrap_or("0"))?;
            self.remove_key(base, &key);
        } else if let Some(expr) = index {
            let n = crate::arithmetic::data_index(expr, self).map_err(TargetError::Arithmetic)?;
            self.unset_element(base, self.relative_index(base, n)?);
        } else if self
            .variables
            .get(base)
            .is_some_and(|v| v.elements.is_some())
        {
            self.unset_element(base, 0);
        } else {
            let exported = self.is_exported(base);
            let old = self.variables.entry(base.into()).or_default();
            old.exported = exported;
            old.mark_assigned();
            *old.scalar_mut() = None;
            self.refresh_binding_setting(base);
        }
        Ok(())
    }
}

pub(crate) fn same_directory(left: &Path, right: &Path) -> bool {
    match (std::fs::metadata(left), std::fs::metadata(right)) {
        (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
        _ => false,
    }
}

fn normalize_directory(path: &Path) -> io::Result<PathBuf> {
    // POSIX leaves exactly two leading slashes implementation-defined, and
    // Bash keeps them in the logical path. Components would fold them to one.
    let bytes = path.as_os_str().as_bytes();
    let double = bytes.starts_with(b"//") && bytes.get(2) != Some(&b'/');
    let mut result = PathBuf::new();
    for component in path.components() {
        if component == Component::ParentDir {
            if !std::fs::metadata(&result)?.is_dir() {
                return Err(io::Error::from_raw_os_error(libc::ENOTDIR));
            }
            result.pop();
        } else {
            result.push(component);
        }
    }
    if double {
        let mut prefixed = std::ffi::OsString::from("/");
        prefixed.push(result.as_os_str());
        result = prefixed.into();
    }
    Ok(result)
}

fn print_path(path: &Path) -> io::Result<()> {
    write_path(path, &mut crate::builtins::StdoutFd(None))
}

fn write_path(path: &Path, out: &mut dyn Write) -> io::Result<()> {
    write_path_bytes(path.as_os_str().as_bytes(), out).map_err(|e| {
        io::Error::new(
            e.kind(),
            format!("write error: {}", crate::builtins::os_message(&e)),
        )
    })
}

fn write_path_bytes(bytes: &[u8], out: &mut dyn Write) -> io::Result<()> {
    let mut line = [0; 512];
    if bytes.len() < line.len() {
        line[..bytes.len()].copy_from_slice(bytes);
        line[bytes.len()] = b'\n';
        out.write_all(&line[..=bytes.len()])?;
    } else {
        out.write_all(bytes)?;
        out.write_all(b"\n")?;
    }
    out.flush()
}

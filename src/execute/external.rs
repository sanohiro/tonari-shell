use super::*;

pub(crate) struct Environment {
    launch: std::cell::RefCell<LaunchPointers>,
    original_underscore: *const libc::c_char,
    buffer: String,
    entries: Vec<EntrySpan>,
    generation: Option<(u64, u64)>,
    has_dynamic: bool,
    parent: Option<Rc<Environment>>,
}

// Keep all owned spellings in one contiguous UTF-8 buffer for cache comparison,
// execve and script reentry. An unset name has no separator; an assigned value
// ends in a C terminator.
#[derive(Clone, Copy)]
struct EntrySpan {
    start: usize,
    name_len: usize,
    end: usize,
}

impl EntrySpan {
    fn push(buffer: &mut String, name: &str, value: Option<&str>) -> Self {
        let start = buffer.len();
        buffer.push_str(name);
        if let Some(value) = value {
            buffer.push('=');
            buffer.push_str(value);
            buffer.push('\0');
        }
        Self {
            start,
            name_len: name.len(),
            end: buffer.len(),
        }
    }

    fn name<'a>(&self, buffer: &'a str) -> &'a str {
        &buffer[self.start..self.start + self.name_len]
    }

    fn value<'a>(&self, buffer: &'a str) -> Option<&'a str> {
        (self.end > self.start + self.name_len)
            .then(|| &buffer[self.start + self.name_len + 1..self.end - 1])
    }

    fn text<'a>(&self, buffer: &'a str) -> &'a str {
        &buffer[self.start..self.end]
    }
}

fn is_dynamic_env_name(name: &str) -> bool {
    matches!(
        name,
        "BASHOPTS" | "SHELLOPTS" | "BASHPID" | "BASH_ARGV0" | "BASH_SUBSHELL" | "LINENO"
    )
}

struct LaunchPointers {
    pointers: Vec<*const libc::c_char>,
    underscore_entry: Vec<u8>,
}

#[derive(Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum ChildEnvironment {
    #[default]
    Inherit,
    Empty,
    ReplaceShell,
    AsyncCommand,
    Exec {
        replace: bool,
    },
}

impl ChildEnvironment {
    pub(super) fn export_command_path(self) -> bool {
        !matches!(self, Self::Empty | Self::Exec { .. })
    }
}

impl Environment {
    fn own_changes(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.entries
            .iter()
            .map(|span| (span.name(&self.buffer), span.value(&self.buffer)))
    }

    pub(super) fn changes(&self) -> impl Iterator<Item = (&str, Option<&str>)> {
        self.parent
            .iter()
            .flat_map(|base| base.own_changes())
            .chain(self.own_changes())
    }

    fn overlay(
        base: &Rc<Self>,
        overrides: &[(&str, Option<&str>)],
        generation: (u64, u64),
    ) -> io::Result<Rc<Self>> {
        let total_bytes: usize = overrides
            .iter()
            .map(|(k, v)| k.len() + v.map_or(0, |s| s.len() + 2))
            .sum();
        let mut buffer = String::with_capacity(total_bytes);
        let mut entries = Vec::with_capacity(overrides.len());
        for (k, v) in overrides {
            entries.push(EntrySpan::push(&mut buffer, k, *v));
        }

        let base_launch = base.launch.borrow();
        let base_entries = &base_launch.pointers[..base_launch.pointers.len() - 2];
        let mut pointers = Vec::with_capacity(base_entries.len() + entries.len() + 2);
        for &ptr in base_entries {
            // Inherited names may be non-UTF-8. Compare just the name once
            // per entry with the sorted prefix list.
            let text = unsafe { CStr::from_ptr(ptr) }.to_bytes();
            let key = text.split(|&b| b == b'=').next().unwrap_or_default();
            if overrides
                .binary_search_by(|(name, _)| name.as_bytes().cmp(key))
                .is_err()
            {
                pointers.push(ptr);
            }
        }
        let mut underscore = base.original_underscore;
        for span in &entries {
            if span.value(&buffer).is_some() {
                let string = CStr::from_bytes_with_nul(span.text(&buffer).as_bytes())
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
                if span.name(&buffer) == "_" {
                    underscore = string.as_ptr();
                } else {
                    pointers.push(string.as_ptr());
                }
            } else if span.name(&buffer) == "_" {
                underscore = std::ptr::null();
            }
        }
        pointers.extend([underscore, std::ptr::null()]);
        Ok(Rc::new(Self {
            original_underscore: underscore,
            launch: std::cell::RefCell::new(LaunchPointers {
                pointers,
                underscore_entry: Vec::new(),
            }),
            buffer,
            entries,
            generation: Some(generation),
            has_dynamic: false,
            parent: Some(base.clone()),
        }))
    }

    pub(super) fn prepare(
        session: &Session,
        assignments: &[(String, String)],
        arrays: &crate::session::array::PrefixArrays,
        replace: bool,
    ) -> io::Result<Rc<Self>> {
        let generation = session.env_generation();
        let cacheable = !replace && assignments.is_empty() && arrays.names().next().is_none();
        if cacheable && let Some(cached) = &*session.external_env.borrow() {
            if !cached.has_dynamic && cached.generation == Some(generation) {
                return Ok(cached.clone());
            }
            let mut live = session.environment_changes(assignments);
            let mut entries = cached.own_changes();
            if live.by_ref().all(|(key, value)| {
                entries
                    .next()
                    .is_some_and(|(k, v)| key == k && value.as_deref() == v)
            }) && entries.next().is_none()
            {
                return Ok(cached.clone());
            }
        }
        if !cacheable && !replace {
            let base = {
                let cached = session.external_env.borrow();
                cached
                    .as_ref()
                    .filter(|env| !env.has_dynamic && env.generation == Some(generation))
                    .cloned()
            };
            if let Some(base) = base {
                let mut overrides: Vec<(&str, Option<&str>)> =
                    Vec::with_capacity(assignments.len() + 2);
                for (k, v) in assignments {
                    overrides.push((k.as_str(), Some(v.as_str())));
                }
                for name in arrays.names() {
                    overrides.push((name, None));
                }
                overrides.reverse();
                overrides.sort_by_key(|&(name, _)| name);
                overrides.dedup_by_key(|(name, _)| *name);

                if let Some(cached) = &*session.external_command_env.borrow()
                    && cached.parent.as_ref().is_some_and(|p| Rc::ptr_eq(p, &base))
                    && cached.generation == Some(generation)
                {
                    if cached.entries.len() == overrides.len()
                        && cached
                            .own_changes()
                            .zip(&overrides)
                            .all(|((key, value), &(k, v))| key == k && value == v)
                    {
                        return Ok(cached.clone());
                    }
                }
                let env = Self::overlay(&base, &overrides, generation)?;
                let retained = env.entries.capacity() * size_of::<EntrySpan>()
                    + env.buffer.capacity()
                    + env.launch.borrow().pointers.capacity() * size_of::<*const libc::c_char>();
                if retained <= crate::session::CHILD_ENVIRONMENT_CACHE_BYTES {
                    *session.external_command_env.borrow_mut() = Some(env.clone());
                }
                return Ok(env);
            }
        }
        let mut changes: Vec<_> = session.environment_changes(assignments).collect();
        let target;
        if replace {
            // Bash adjusts its own binding even when the command prefixes SHLVL.
            // Build the child environment separately so a failed exec leaves the shell intact.
            target = session.reference_name("SHLVL").unwrap_or("SHLVL".into());
            let element = crate::session::array::subscript(&target);
            let name = element.map_or(target.as_ref(), |(base, _)| base);
            let value = if session.subshell_depth > 0 {
                assignments
                    .iter()
                    .rev()
                    .find(|(key, _)| key == name)
                    .map(|(_, value)| value.clone())
            } else {
                None
            }
            .or_else(|| session.get("SHLVL"));
            let level = Session::adjusted_shell_level(
                value
                    .as_deref()
                    .and_then(crate::builtins::integer_operand)
                    .unwrap_or(0),
                -1,
            );
            let value = if session.readonly(name) {
                diagnostic!("{name}: readonly variable");
                value
            } else {
                Some(level.to_string())
            };
            let value = value.filter(|_| element.is_none() && !session.array_parameter(name));
            changes.push((name, value.map(std::borrow::Cow::Owned)));
        }
        // An indexed prefix masks any exported scalar with the same name.
        changes.extend(arrays.names().map(|name| (name, None)));
        // A prefix or inner scope overrides an earlier entry. Keep the latest
        // value for each name, in the order used to compare cached environments.
        if !cacheable {
            changes.reverse();
            changes.sort_by_key(|&(name, _)| name);
            changes.dedup_by_key(|(name, _)| *name);
            if let Some(cached) = &*session.external_command_env.borrow()
                && cached.parent.is_none()
                && cached.entries.len() == changes.len()
                && cached
                    .own_changes()
                    .zip(&changes)
                    .all(|((key, value), (k, v))| key == *k && value == v.as_deref())
            {
                return Ok(cached.clone());
            }
        }
        let total_bytes: usize = changes
            .iter()
            .map(|(k, v)| k.len() + v.as_deref().map_or(0, |s| s.len() + 2))
            .sum();
        let mut buffer = String::with_capacity(total_bytes);
        let mut entries = Vec::with_capacity(changes.len());
        let mut has_dynamic = false;
        for (k, v) in &changes {
            has_dynamic |= is_dynamic_env_name(k);
            entries.push(EntrySpan::push(&mut buffer, k, v.as_deref()));
        }
        let mut effective: Vec<_> = entries.iter().copied().collect();
        if cacheable {
            // Compare raw scope order on the next hit. Only the last value
            // for each name is visible to this child.
            effective.reverse();
            effective.sort_by_key(|e| e.name(&buffer));
            effective.dedup_by_key(|e| e.name(&buffer));
        }
        // SAFETY: ordinary assignments live in Session. Script reentry replaces
        // process variables only after it has abandoned this environment and
        // never returns. Each inherited entry is a NUL-terminated C string.
        let mut pointers = Vec::new();
        let mut underscore = std::ptr::null();
        let mut inherited = inherited_env();
        unsafe {
            while !(*inherited).is_null() {
                let entry = *inherited;
                let bytes = CStr::from_ptr(entry).to_bytes();
                let key = bytes.split(|&b| b == b'=').next().unwrap_or_default();
                if !std::str::from_utf8(key).is_ok_and(|name| {
                    effective
                        .binary_search_by_key(&name, |e| e.name(&buffer))
                        .is_ok()
                }) {
                    if key == b"_" {
                        underscore = entry.cast_const();
                    } else {
                        pointers.push(entry.cast_const());
                    }
                }
                inherited = inherited.add(1);
            }
        }
        for span in effective {
            if span.value(&buffer).is_some() {
                let string = CStr::from_bytes_with_nul(span.text(&buffer).as_bytes())
                    .map_err(|error| io::Error::new(io::ErrorKind::InvalidInput, error))?;
                if span.name(&buffer) == "_" {
                    underscore = string.as_ptr();
                } else {
                    pointers.push(string.as_ptr());
                }
            }
        }
        pointers.extend([underscore, std::ptr::null()]);
        let env = Rc::new(Self {
            original_underscore: underscore,
            launch: std::cell::RefCell::new(LaunchPointers {
                pointers,
                underscore_entry: Vec::new(),
            }),
            buffer,
            entries,
            generation: cacheable.then_some(generation),
            has_dynamic,
            parent: None,
        });
        let cache = if cacheable {
            &session.external_env
        } else {
            &session.external_command_env
        };
        // Bound the snapshot as a whole. Several ordinary exported strings or
        // command prefixes can together exceed a single oversized value.
        let retained = env.entries.capacity() * size_of::<EntrySpan>()
            + env.buffer.capacity()
            + env.launch.borrow().pointers.capacity() * size_of::<*const libc::c_char>();
        if retained <= crate::session::CHILD_ENVIRONMENT_CACHE_BYTES {
            *cache.borrow_mut() = Some(env.clone());
        }
        Ok(env)
    }
}

pub(super) struct External {
    pub(super) program: CString,
    _arg0: Option<CString>,
    // Fully built before taking any pointers, then immutable through spawn/exec.
    pub(super) argument_bytes: Vec<u8>,
    pub(super) argv: Vec<*const libc::c_char>,
    pub(super) search_paths: Option<Vec<CString>>,
    searching_path: bool,
    pub(super) env: Rc<Environment>,
    pub(super) environment: ChildEnvironment,
}

impl External {
    pub(super) fn new(cmd: &PreparedCommand, session: &Session) -> io::Result<Self> {
        Self::for_words(cmd, session, &cmd.words, None, cmd.environment)
    }
    pub(super) fn for_words(
        cmd: &PreparedCommand,
        session: &Session,
        arguments: &[String],
        arg0: Option<String>,
        environment: ChildEnvironment,
    ) -> io::Result<Self> {
        let program = CString::new(arguments[0].as_bytes())?;
        let arg0 = arg0.map(CString::new).transpose()?;
        let tail = &arguments[1..];
        let mut argument_bytes = Vec::with_capacity(tail.iter().map(|w| w.len() + 1).sum());
        for word in tail {
            if word.as_bytes().contains(&0) {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "data provided contains a nul byte",
                ));
            }
            argument_bytes.extend_from_slice(word.as_bytes());
            argument_bytes.push(0);
        }
        let mut argv = Vec::with_capacity(arguments.len() + 1);
        argv.push(arg0.as_ref().unwrap_or(&program).as_ptr());
        let mut offset = 0;
        for word in tail {
            argv.push(argument_bytes[offset..].as_ptr().cast());
            offset += word.len() + 1;
        }
        argv.push(std::ptr::null());
        let cached = cmd.cached_path(session, &arguments[0]);
        let mut searching_path = cached.is_none() && !arguments[0].contains('/');
        let search_paths = if let Some(path) = cached {
            Some(vec![CString::new(path.as_os_str().as_bytes())?])
        } else {
            searching_path.then(|| {
                let path = lookup::path(cmd, session);
                if lookup::path_unset(&path, cmd, session) {
                    // Bash executes the unqualified name directly after unset PATH.
                    searching_path = false;
                    return vec![program.clone()];
                }
                if arguments[0].is_empty()
                    || (cmd.missing_path
                        && cmd.words.first().map(String::as_str) == Some(arguments[0].as_str()))
                {
                    return Vec::new();
                }
                let ignored = IgnoredExecutables::new(session);
                let mut candidate = lookup::Candidate::new();
                let mut found = Vec::new();
                for dir in lookup::search_directories(&path) {
                    let Some(c) = candidate.join(dir, &arguments[0]) else {
                        continue;
                    };
                    let candidate_path =
                        std::path::Path::new(std::ffi::OsStr::from_bytes(c.to_bytes()));
                    if ignored.contains(candidate_path) {
                        continue;
                    }
                    match lookup::candidate_mode(c) {
                        Ok(mode) if mode & libc::S_IFMT == libc::S_IFDIR => continue,
                        Err(e)
                            if matches!(
                                e.raw_os_error(),
                                Some(libc::ENOENT | libc::ENOTDIR)
                            ) =>
                        {
                            continue;
                        }
                        Ok(mode)
                            if mode & libc::S_IFMT == libc::S_IFREG
                                && lookup::executable_mode(c, mode) =>
                        {
                            found.push(c.to_owned());
                            break;
                        }
                        _ => found.push(c.to_owned()),
                    }
                }
                found
            })
        };
        Ok(Self {
            argument_bytes,
            argv,
            program,
            _arg0: arg0,
            search_paths,
            searching_path,
            environment,
            env: if environment == ChildEnvironment::Empty {
                Rc::new(Environment {
                    buffer: String::new(),
                    entries: Vec::new(),
                    generation: None,
                    has_dynamic: false,
                    parent: None,
                    original_underscore: std::ptr::null(),
                    launch: std::cell::RefCell::new(LaunchPointers {
                        pointers: vec![std::ptr::null(); 2],
                        underscore_entry: Vec::new(),
                    }),
                })
            } else {
                Environment::prepare(
                    session,
                    &cmd.assignments,
                    &cmd.prefix_arrays,
                    matches!(
                        environment,
                        ChildEnvironment::ReplaceShell
                            | ChildEnvironment::AsyncCommand
                            | ChildEnvironment::Exec { replace: true }
                    ),
                )?
            },
        })
    }

    // Reserve the last environment slot for _. Only the selected path changes
    // between PATH candidates or two ordinary launches sharing an export cache.
    pub(super) fn environment_for(
        &self,
        path: &CStr,
    ) -> std::cell::RefMut<'_, [*const libc::c_char]> {
        let mut launch = self.env.launch.borrow_mut();
        let slot = launch.pointers.len() - 2;
        launch.pointers[slot] = if self.environment.export_command_path() {
            if launch.underscore_entry.get(2..) != Some(path.to_bytes_with_nul()) {
                launch.underscore_entry.clear();
                launch.underscore_entry.extend_from_slice(b"_=");
                launch
                    .underscore_entry
                    .extend_from_slice(path.to_bytes_with_nul());
            }
            launch.underscore_entry.as_ptr().cast()
        } else {
            self.env.original_underscore
        };
        std::cell::RefMut::map(launch, |launch| launch.pointers.as_mut_slice())
    }

    pub(super) fn with_script<T>(
        &self,
        path: &CStr,
        empty: impl FnOnce() -> io::Result<T>,
        launch: impl FnOnce(&CStr, &[*const libc::c_char]) -> io::Result<T>,
    ) -> io::Result<T> {
        use std::io::Read;
        use std::os::unix::fs::OpenOptionsExt;
        let path_os = std::ffi::OsStr::from_bytes(path.to_bytes());
        // The executable can be replaced between ENOEXEC and this open.
        let mut file = std::fs::OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(path_os)?;
        let mut sample = [0u8; 128];
        let length = file.read(&mut sample)?;
        if !file.metadata()?.is_file()
            || sample[..length]
                .split(|&byte| byte == b'\n')
                .next()
                .unwrap_or_default()
                .contains(&0)
            || crate::input::executable_header(&sample[..length])
        {
            return Err(io::Error::from_raw_os_error(libc::ENOEXEC));
        }
        if length == 0 {
            return empty();
        }
        drop(file);
        // Linux retains a reference to this image across a package update or unlink.
        #[cfg(target_os = "linux")]
        let shell = if std::path::Path::new("/proc/self/exe").exists() {
            CString::from(c"/proc/self/exe")
        } else {
            // Linux current_exe also reads /proc/self/exe.
            CString::default()
        };
        #[cfg(not(target_os = "linux"))]
        let shell = match std::env::current_exe() {
            Ok(path) => CString::new(path.as_os_str().as_bytes())?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => CString::default(),
            Err(error) => return Err(error),
        };
        let mut args = Vec::with_capacity(self.argv.len() + 2);
        args.extend([shell.as_ptr(), c"--".as_ptr(), path.as_ptr()]);
        args.extend_from_slice(&self.argv[1..]);
        launch(&shell, &args)
    }

    fn script_fallback(
        &self,
        path: &CStr,
        session: &Session,
        ordinary_reentry: bool,
        forked: bool,
        env: *const *const libc::c_char,
    ) -> i32 {
        self.with_script(
            path,
            || unsafe { libc::_exit(0) },
            |shell, args| {
                let orphaned = spawn::missing_image(shell);
                if ordinary_reentry || orphaned {
                    self.start_script(
                        session,
                        path,
                        shell,
                        args,
                        env,
                        if orphaned {
                            spawn::ScriptProcess::Orphaned { forked }
                        } else {
                            spawn::ScriptProcess::Replace
                        },
                    );
                }
                let depth = session.subshell_depth.saturating_sub(u32::from(
                    forked && self.environment != ChildEnvironment::AsyncCommand,
                ));
                super::hash::image::launch(session, depth, args, |argv| {
                    unsafe { libc::execve(shell.as_ptr(), argv.as_ptr(), env) };
                    Err::<(), _>(io::Error::last_os_error())
                })
            },
        )
        .unwrap_err()
        .raw_os_error()
        .unwrap_or(libc::ENOEXEC)
    }

    pub(super) fn exec(&self, session: &Session, fallback_in_session: bool) -> u8 {
        self.exec_mode(session, fallback_in_session, false)
    }

    pub(super) fn exec_in_child(&self, session: &Session) -> u8 {
        self.exec_mode(session, false, true)
    }

    fn exec_mode(&self, session: &Session, fallback_in_session: bool, forked: bool) -> u8 {
        let program = &self.program;
        if program.as_bytes().is_empty() {
            return report_exec_error(
                session,
                std::path::Path::new(""),
                self.searching_path,
                libc::ENOENT,
            );
        }
        let mut error = libc::ENOENT;
        let mut failed_path = program.as_c_str();
        let paths = self
            .search_paths
            .as_deref()
            .unwrap_or(std::slice::from_ref(program));
        for path in paths {
            let env = self.environment_for(path);
            unsafe { libc::execve(path.as_ptr(), self.argv.as_ptr(), env.as_ptr()) };
            let failure = errno();
            if !self.searching_path {
                failed_path = path;
            }
            match failure {
                libc::ENOENT | libc::ENOTDIR => {
                    if !self.searching_path {
                        error = failure;
                        break;
                    }
                    if failure == libc::ENOENT {
                        let candidate =
                            std::path::Path::new(std::ffi::OsStr::from_bytes(path.to_bytes()));
                        if candidate.is_file() {
                            error = failure;
                            failed_path = path;
                            break;
                        }
                    }
                    continue;
                }
                libc::ENOEXEC => {
                    failed_path = path;
                    error = self.script_fallback(
                        path,
                        session,
                        fallback_in_session,
                        forked,
                        env.as_ptr(),
                    );
                    break;
                }
                libc::EACCES | libc::EISDIR => {
                    if self.searching_path
                        && std::path::Path::new(std::ffi::OsStr::from_bytes(path.to_bytes()))
                            .is_dir()
                    {
                        continue;
                    }
                    if error == libc::ENOENT {
                        error = failure;
                        failed_path = path;
                    }
                }
                e => {
                    failed_path = path;
                    error = e;
                    break;
                }
            }
        }
        let path = std::path::Path::new(std::ffi::OsStr::from_bytes(failed_path.to_bytes()));
        report_exec_error(
            session,
            path,
            self.searching_path && error == libc::ENOENT,
            error,
        )
    }
}

// ENOENT from execve can identify an absent interpreter in an existing script.
fn missing_interpreter(path: &std::path::Path) -> Option<String> {
    use std::io::Read;
    use std::os::unix::fs::OpenOptionsExt;
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)
        .ok()?;
    if !file.metadata().ok()?.is_file() {
        return None;
    }
    let mut sample = [0; 256];
    let size = file.read(&mut sample).ok()?;
    let header = sample[..size].strip_prefix(b"#!")?;
    let header = header.split(|&byte| byte == b'\n').next()?;
    let path = header
        .split(|&byte| matches!(byte, b' ' | b'\t'))
        .find(|word| !word.is_empty())?;
    Some(String::from_utf8_lossy(path).into_owned())
}

#[cold]
fn finish_epipe(block: &libc::sigset_t, had_pending: bool, error: i32) -> u8 {
    let child_ignores_pipe = crate::traps::disposition(libc::SIGPIPE)
        .is_ok_and(|sa| sa.sa_sigaction == libc::SIG_IGN);
    if !child_ignores_pipe && !had_pending {
        unsafe {
            let mut after: libc::sigset_t = std::mem::zeroed();
            if libc::sigpending(&mut after) == 0 && libc::sigismember(&after, libc::SIGPIPE) == 1 {
                let mut sig: libc::c_int = 0;
                libc::sigwait(block, &mut sig);
            }
        }
    }
    if child_ignores_pipe {
        exec_status(error)
    } else {
        128 + libc::SIGPIPE as u8
    }
}

#[cold]
pub(super) fn try_report_exec_error_pipe(
    session: &Session,
    path: &std::path::Path,
    missing_command: bool,
    error: i32,
) -> Option<u8> {
    if error == libc::ENOENT && missing_interpreter(path).is_some() {
        return None;
    }
    let mut buffer = [0 as libc::c_char; 128];
    let reason: &[u8] = match error {
        _ if missing_command => b"command not found",
        libc::EISDIR => b"Is a directory",
        libc::EACCES if path.is_dir() => b"Is a directory",
        _ if unsafe { libc::strerror_r(error, buffer.as_mut_ptr(), buffer.len()) } == 0 => {
            unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_bytes()
        }
        _ => b"cannot execute",
    };
    let prefix = session.diagnostic_prefix(|| session.line());
    let prefix_bytes = prefix.as_deref().unwrap_or("tonari: ").as_bytes();
    let name_bytes = path.as_os_str().as_bytes();
    let sep: &[u8] = if error == libc::ENOEXEC {
        b": cannot execute binary file: "
    } else {
        b": "
    };
    let total_len = prefix_bytes.len() + name_bytes.len() + sep.len() + reason.len() + 1;
    // POSIX guarantees an atomic non-blocking pipe write up to PIPE_BUF (512 B)
    // once poll() reports POLLOUT. Larger diagnostics fall back to a child.
    if total_len > 512 {
        return None;
    }
    let mut buffers = [prefix_bytes, name_bytes, sep, reason, b"\n"].map(|part| libc::iovec {
        iov_base: part.as_ptr().cast_mut().cast(),
        iov_len: part.len(),
    });
    unsafe {
        let mut block: libc::sigset_t = std::mem::zeroed();
        let mut prev: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut block);
        libc::sigaddset(&mut block, libc::SIGPIPE);
        if libc::sigprocmask(libc::SIG_BLOCK, &block, &mut prev) != 0 {
            return None;
        }
        let mut before: libc::sigset_t = std::mem::zeroed();
        let had_pending = libc::sigpending(&mut before) == 0
            && libc::sigismember(&before, libc::SIGPIPE) == 1;
        let written = loop {
            let n = libc::writev(
                libc::STDERR_FILENO,
                buffers.as_ptr(),
                buffers.len() as libc::c_int,
            );
            if n < 0 && errno() == libc::EINTR {
                continue;
            }
            break n;
        };
        let result = if written == total_len as isize {
            Some(exec_status(error))
        } else if written < 0 && errno() == libc::EPIPE {
            Some(finish_epipe(&block, had_pending, error))
        } else if written <= 0 {
            None
        } else {
            let mut rest = buffers.as_mut_slice();
            let mut used = written as usize;
            while let Some(first) = rest.first_mut() {
                if used < first.iov_len {
                    first.iov_base = first.iov_base.byte_add(used);
                    first.iov_len -= used;
                    break;
                }
                used -= first.iov_len;
                rest = &mut rest[1..];
            }
            let mut status = exec_status(error);
            while !rest.is_empty() {
                let n = libc::writev(
                    libc::STDERR_FILENO,
                    rest.as_ptr(),
                    rest.len() as libc::c_int,
                );
                if n < 0 && errno() == libc::EINTR {
                    continue;
                }
                if n < 0 && errno() == libc::EPIPE {
                    status = finish_epipe(&block, had_pending, error);
                    break;
                }
                if n <= 0 {
                    break;
                }
                let mut u = n as usize;
                while let Some(first) = rest.first_mut() {
                    if u < first.iov_len {
                        first.iov_base = first.iov_base.byte_add(u);
                        first.iov_len -= u;
                        break;
                    }
                    u -= first.iov_len;
                    rest = &mut rest[1..];
                }
            }
            Some(status)
        };
        libc::sigprocmask(libc::SIG_SETMASK, &prev, std::ptr::null_mut());
        result
    }
}

#[cold]
pub(super) fn report_exec_error(
    session: &Session,
    path: &std::path::Path,
    missing_command: bool,
    error: i32,
) -> u8 {
    if error == libc::ENOENT
        && let Some(interpreter) = missing_interpreter(path)
    {
        diagnostic!(
            "{}: {interpreter}: bad interpreter: No such file or directory",
            path.display()
        );
        return 126;
    }
    let mut buffer = [0 as libc::c_char; 128];
    let reason: &[u8] = match error {
        _ if missing_command => b"command not found",
        libc::EISDIR => b"Is a directory",
        libc::EACCES if path.is_dir() => b"Is a directory",
        _ if unsafe { libc::strerror_r(error, buffer.as_mut_ptr(), buffer.len()) } == 0 => {
            unsafe { CStr::from_ptr(buffer.as_ptr()) }.to_bytes()
        }
        _ => b"cannot execute",
    };
    let prefix = session.diagnostic_prefix(|| session.line());
    write_diagnostic(
        prefix.as_deref().unwrap_or("tonari: ").as_bytes(),
        path.as_os_str().as_bytes(),
        if error == libc::ENOEXEC {
            b": cannot execute binary file: "
        } else {
            b": "
        },
        reason,
    );
    exec_status(error)
}

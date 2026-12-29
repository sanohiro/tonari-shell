use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use crate::cli::Invocation;
use crate::{Flow, Session, input};

// A login shell spawned by a normal sudo/su login already has matching IDs.
// When invoked with unequal IDs, drop them before reading shell-controlled
// environment or files. Tonari does not provide a set-ID execution facility.
pub(crate) fn settle_credentials(privileged: bool) -> io::Result<bool> {
    unsafe {
        let uid = libc::getuid();
        let gid = libc::getgid();
        if uid == libc::geteuid() && gid == libc::getegid() {
            return Ok(false);
        }
        if privileged {
            return Err(io::Error::other(
                "retaining elevated effective credentials is unsupported",
            ));
        }
        if libc::setregid(gid, gid) != 0
            || libc::setreuid(uid, uid) != 0
            || libc::geteuid() != uid
            || libc::getegid() != gid
        {
            return Err(io::Error::other("cannot drop elevated credentials"));
        }
    }
    Ok(true)
}

#[derive(Default)]
pub(crate) struct Environment {
    ssh: bool,
    skip_startup_files: bool,
    pub shell_level: i64,
    pub execution_string: bool,
    pub argv0: Option<String>,
    pub posix: bool,
    pub posix_pedantic: bool,
    pub ignore_eof: Option<String>,
    pub compat: Option<String>,
    pub shellopts: Option<String>,
    pub bashopts: Option<String>,
}

impl Environment {
    pub fn read(session: &mut Session, changed_ids: bool, invocation: &Invocation) -> Self {
        use std::ffi::CStr;
        let mut settings = Self {
            skip_startup_files: changed_ids,
            ..Self::default()
        };
        let import = !session.privileged && !changed_ids;
        let mut functions = Vec::new();
        let mut lower_eof = None;
        let mut pwd = None;
        let mut entry = crate::execute::inherited_env();

        // SAFETY: the single interpreter thread is still in initialization.
        // No shell code runs or changes environ, and borrows end before read returns.
        unsafe {
            while !(*entry).is_null() {
                let raw = *entry;
                entry = entry.add(1);
                if !matches!(*raw.cast::<u8>(), b'B' | b'H' | b'P' | b'S' | b'I' | b'i') {
                    continue;
                }
                let bytes = CStr::from_ptr(raw).to_bytes();
                let Some(i) = memchr::memchr(b'=', bytes) else {
                    continue;
                };
                let key = &bytes[..i];
                let value = &bytes[i + 1..];
                let utf8 = || std::str::from_utf8(value).ok();
                match key {
                    b"PWD" => {
                        use std::os::unix::ffi::OsStrExt;
                        pwd = Some(Path::new(std::ffi::OsStr::from_bytes(value)));
                    }
                    b"SSH_CLIENT" | b"SSH2_CLIENT" => settings.ssh = true,
                    b"SHLVL" => {
                        settings.shell_level = utf8()
                            .and_then(crate::builtins::integer_operand)
                            .unwrap_or(0)
                    }
                    b"POSIXLY_CORRECT" => settings.posix = true,
                    b"POSIX_PEDANTIC" => settings.posix_pedantic = true,
                    b"BASH_ARGV0" if !invocation.explicit_arg0 => {
                        settings.argv0 = utf8().map(str::to_owned)
                    }
                    b"PS1" | b"PS2" if !invocation.interactive => {
                        session.mask_imported(if key == b"PS1" { "PS1" } else { "PS2" });
                    }
                    b"BASH_XTRACEFD" => session.set_trace_fd(utf8().unwrap_or(""), None),
                    b"BASH_EXECUTION_STRING" => settings.execution_string = true,
                    // A reader may clear HISTSIZE before its first record. Keep the
                    // effective bound independent of the variable's later storage.
                    b"HISTSIZE" => session.apply_history_limit("HISTSIZE", utf8().unwrap_or("")),
                    b"IGNOREEOF" => settings.ignore_eof = Some(utf8().unwrap_or("").into()),
                    b"ignoreeof" => lower_eof = Some(utf8().unwrap_or("").into()),
                    b"BASH_COMPAT" => settings.compat = utf8().map(str::to_owned),
                    b"PS4" if libc::geteuid() == 0 => session.assign("PS4", "+ "),
                    b"IFS" => session.assign("IFS", crate::word::DEFAULT_IFS),
                    b"SHELLOPTS" | b"BASHOPTS" => {
                        // Preserve the export attribute even when startup ignores inherited options.
                        let list = if import { utf8().unwrap_or("") } else { "" };
                        if key == b"SHELLOPTS" {
                            settings.shellopts = Some(list.into());
                        } else {
                            settings.bashopts = Some(list.into());
                        }
                    }
                    _ if import && !invocation.options.check && key.starts_with(b"BASH_FUNC_") => {
                        functions.push(bytes);
                    }
                    _ => {}
                }
            }
        }
        // Environment entries have no ordering guarantee. Resolve the shell mode
        // before importing any functions, including when its flag appears later.
        let posix = invocation
            .options
            .posix
            .unwrap_or(settings.posix || settings.posix_pedantic);
        for function in functions {
            session.import_function(function, posix);
        }
        session.initialize_directory(
            pwd,
            invocation.interactive && invocation.login,
            settings.posix || posix,
        );
        settings.ignore_eof = settings.ignore_eof.or(lower_eof);
        settings
    }
}

struct Script {
    file: File,
    metadata: std::fs::Metadata,
}

pub(crate) fn open_main_script(
    session: &Session,
    path: &Path,
) -> io::Result<(File, Option<PathBuf>)> {
    match File::open(path) {
        Ok(file) => Ok((file, None)),
        Err(first)
            if first.kind() == io::ErrorKind::NotFound
                && !path.as_os_str().as_encoded_bytes().contains(&b'/') =>
        {
            if let Some(search) = session.scalar_setting("PATH") {
                let dirs = crate::execute::search_directories(search.as_ref().as_ref())
                    .filter(|dir| dir != &Path::new("."));
                if let Some((candidate, script)) = search_scripts(dirs, path).map_err(|(_, e)| e)? {
                    return Ok((script.file, Some(candidate)));
                }
            }
            Err(first)
        }
        Err(e) => Err(e),
    }
}

fn open_script(path: &Path) -> io::Result<Script> {
    let file = File::open(path)?;
    let metadata = file.metadata()?;
    if metadata.is_dir() {
        return Err(io::Error::from_raw_os_error(libc::EISDIR));
    }
    Ok(Script { file, metadata })
}

fn search_scripts<'a>(
    dirs: impl Iterator<Item = &'a Path>,
    name: &Path,
) -> Result<Option<(PathBuf, Script)>, (PathBuf, io::Error)> {
    for dir in dirs {
        let candidate = dir.join(name);
        match open_script(&candidate) {
            Ok(script) => return Ok(Some((candidate, script))),
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(libc::ENOENT | libc::ENOTDIR | libc::EISDIR | libc::EACCES | libc::ELOOP)
                ) => {}
            Err(e) => return Err((candidate, e)),
        }
    }
    Ok(None)
}

fn sourced(
    session: &mut Session,
    script: Script,
    path: &Path,
    args: Vec<String>,
    status: u8,
) -> Flow {
    // Guard the interpreter stack if startup files source one another recursively.
    if crate::stack_budget_exceeded() {
        diagnostic!("source nesting limit exceeded");
        return Flow::Unwind(1);
    }
    let _reader = crate::input::enter_string_reader();
    let explicit = !args.is_empty();
    let tracked_args = explicit && session.shopt.extdebug;
    if explicit && (tracked_args || session.shopt.compat <= 44) {
        session
            .debug_base
            .get_or_init(|| session.positional.as_slice().to_vec());
    }
    let old = explicit.then(|| {
        std::mem::replace(
            &mut session.positional,
            crate::session::Positional::owned(args.into_iter()),
        )
    });
    let outer_set_args = std::mem::take(&mut session.source_set_args);
    session.call_lines.push(session.line());
    let callsite = session.current_command.take();
    let caller_signal_line = session.signal_line;
    session.source_depth += 1;
    session.push_source_path(path);
    if tracked_args {
        session
            .debug_args
            .push(crate::session::DebugArguments::Positional(
                session.positional.snapshot(),
            ));
    } else if !explicit {
        let path = path.to_string_lossy();
        let name = session
            .source_names
            .last()
            .filter(|s| s.as_ref() == path)
            .cloned()
            .unwrap_or_else(|| path.as_ref().into());
        session
            .debug_args
            .push(crate::session::DebugArguments::Filename(
                name,
                Default::default(),
            ));
    }
    session.function_names.push("source".into());
    let saved_debug = session.traps.enter_source(session.functrace);
    let result = input::file_script(
        session,
        script.file,
        Some(script.metadata),
        status,
        false,
        old.as_ref(),
    );
    session.signal_line = caller_signal_line;
    session.pop_call_site();
    session.source_depth -= 1;
    session.current_command = callsite;
    // The filename belongs to the input reader. Explicit debug arguments
    // belong to the source invocation and remain visible to its RETURN trap.
    if !explicit {
        session.debug_args.pop();
    }
    let result = crate::traps::returning(session, result);
    if tracked_args {
        session.debug_args.pop();
    }
    session.traps.leave_source(saved_debug);
    if let Some(old) = old
        && (session.function_depth != 0 || !session.source_set_args)
    {
        session.positional = old;
    }
    session.source_set_args = outer_set_args || !explicit && session.source_set_args;
    result
}

pub fn source_file(
    session: &mut Session,
    words: &mut Vec<String>,
    reusable: bool,
    status: u8,
    fatal: bool,
) -> Flow {
    let command = words[0].as_str();
    let failure = if fatal {
        Flow::Exit(1)
    } else {
        Flow::Continue(1)
    };
    let mut args = &words[1..];
    let mut search = None;
    while let Some(option) = crate::builtins::flags::next(&mut args) {
        let Some(path) = option.strip_prefix("-p") else {
            diagnostic!("{command}: {option}: invalid option");
            return if fatal {
                Flow::Exit(2)
            } else {
                Flow::Continue(2)
            };
        };
        let Some(path) = crate::builtins::flags::value(path, &mut args) else {
            diagnostic!("{command}: -p requires a path");
            return if fatal {
                Flow::Exit(2)
            } else {
                Flow::Continue(2)
            };
        };
        search = Some(path);
    }
    let Some(name) = args.first() else {
        diagnostic!("{command}: filename required");
        return if fatal {
            Flow::Exit(2)
        } else {
            Flow::Continue(2)
        };
    };
    let index = words.len() - args.len();
    let run = |session: &mut Session, words: &mut Vec<String>, file, path: Option<&Path>| {
        // Reusable loop commands need their original words. Otherwise move
        // the operands only after opening the script, leaving the last one
        // for $_. With one operand the two owners still need separate copies.
        let params = if reusable || words.len() <= index + 2 {
            Vec::from(&words[index + 1..])
        } else {
            let params = words.split_off(index + 1);
            words.push(params.last().unwrap().clone());
            params
        };
        let path = path.unwrap_or_else(|| Path::new(&words[index]));
        match sourced(session, file, path, params, status) {
            Flow::Return(n) => Flow::Continue(n),
            other => other,
        }
    };
    let direct = name.contains('/');
    let inherited = (search.is_none() && !direct && session.shopt.sourcepath)
        .then(|| session.scalar_setting("PATH"))
        .flatten();
    if let Some(path) = search.or(inherited.as_deref()).filter(|_| !direct) {
        match search_scripts(
            crate::execute::search_directories(path.as_ref()),
            Path::new(name),
        ) {
            Ok(Some((path, file))) => {
                return run(session, words, file, Some(&path));
            }
            Ok(None) => {}
            Err((path, e)) => {
                diagnostic!(
                    "{command}: {}: {}",
                    path.display(),
                    crate::builtins::os_message(&e)
                );
                return failure;
            }
        }
    }
    if !direct && (search.is_some() || session.posix && words[0] == "." && session.shopt.sourcepath)
    {
        diagnostic!("{command}: {name}: file not found");
        return failure;
    }
    match open_script(Path::new(name)) {
        Ok(file) => run(session, words, file, None),
        Err(e) => {
            diagnostic!("{command}: {name}: {}", crate::builtins::os_message(&e));
            failure
        }
    }
}

pub(crate) fn debugger(session: &mut Session) -> Flow {
    let path = Path::new(
        option_env!("DEBUGGER_START_FILE").unwrap_or("/usr/share/bashdb/bashdb-main.inc"),
    );
    let script = open_script(path);
    let enabled = script.is_ok();
    session.shopt.extdebug = enabled;
    let result = match script {
        Ok(script) => {
            session
                .debug_base
                .get_or_init(|| session.positional.as_slice().to_vec());
            let errexit = std::mem::replace(&mut session.errexit, false);
            let result = sourced(session, script, path, Vec::new(), 0);
            session.errexit = errexit;
            match result {
                Flow::Return(n) => Flow::Continue(n),
                other => other,
            }
        }
        Err(error) => {
            diagnostic!(
                "{}: {}",
                path.display(),
                crate::builtins::os_message(&error)
            );
            diagnostic!("warning: cannot start debugger; debugging mode disabled");
            Flow::Continue(0)
        }
    };
    session.functrace = enabled;
    session.errtrace = enabled;
    result
}

fn optional(session: &mut Session, path: &Path, status: u8) -> Option<Flow> {
    let expanded;
    let path = if let Some(name) = path.to_str().and_then(|s| s.strip_prefix('~')) {
        let (user, suffix) = name.split_once('/').unwrap_or((name, ""));
        let home = if user.is_empty() {
            session.tilde_home().map(|h| h.into_owned())
        } else {
            crate::word::named_home(user)
        };
        expanded = home.map(|home| Path::new(&home).join(suffix.trim_start_matches('/')));
        expanded.as_deref().unwrap_or(path)
    } else {
        path
    };
    match open_script(path) {
        Ok(file) if file.metadata.is_file() && file.metadata.len() == 0 => {
            Some(Flow::Continue(status))
        }
        Ok(file) => Some(match sourced(session, file, path, Vec::new(), status) {
            Flow::Return(_) => Flow::Continue(session.traps.before_return),
            other => other,
        }),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => {
            if e.raw_os_error() == Some(libc::EISDIR) {
                diagnostic!("{}: is a directory", path.display());
            } else {
                diagnostic!("{}: {}", path.display(), crate::builtins::os_message(&e));
            }
            Some(Flow::Continue(status))
        }
    }
}

pub enum ExitReason {
    Builtin,
    Eof,
    Timeout,
}

pub fn defer_interactive_exit(session: &mut Session, reason: ExitReason) -> bool {
    session.interactive
        && session.subshell_depth == 0
        && session.jobs.defer_exit(
            session.shopt.checkjobs,
            session.command_number,
            session.posix,
            matches!(reason, ExitReason::Builtin),
            match reason {
                ExitReason::Builtin => crate::jobs::Jobs::at_prompt(session),
                ExitReason::Eof => true,
                ExitReason::Timeout => false,
            },
        )
}

pub fn logout(session: &mut Session, code: u8, previous: u8) -> u8 {
    if session.interactive && session.subshell_depth == 0 && !session.logout_started {
        stderr_line!("{}", if session.login { "logout" } else { "exit" });
    }
    if !session.login || session.shell_pid() != std::process::id() || session.logout_started {
        return code;
    }
    session.logout_started = true;
    let home = session
        .personal_home()
        .map(|h| Path::new(h.as_ref()).join(".bash_logout"));
    let system = cfg!(target_os = "linux").then(|| PathBuf::from("/etc/bash.bash_logout"));
    for path in home.into_iter().chain(system) {
        if let Some(Flow::Exit(n)) = optional(session, &path, previous) {
            return n;
        }
    }
    code
}

fn bashrc(session: &mut Session, invocation: &Invocation) -> Flow {
    #[cfg(target_os = "linux")]
    let status = match optional(session, Path::new("/etc/bash.bashrc"), 0) {
        Some(Flow::Continue(n)) => n,
        Some(flow) => return flow,
        None => 0,
    };
    #[cfg(not(target_os = "linux"))]
    let status = 0;
    invocation
        .rcfile
        .clone()
        .or_else(|| {
            session
                .personal_home()
                .map(|p| Path::new(p.as_ref()).join(".bashrc"))
        })
        .and_then(|path| optional(session, &path, status))
        .unwrap_or(Flow::Continue(status))
}

fn remote_stdin() -> bool {
    let mut address = std::mem::MaybeUninit::<libc::sockaddr_storage>::uninit();
    let mut size = std::mem::size_of_val(&address) as libc::socklen_t;
    unsafe { libc::getpeername(0, address.as_mut_ptr().cast(), &mut size) == 0 }
}

fn tonari_rc(session: &mut Session, status: u8) -> Flow {
    let directory = session
        .get("XDG_CONFIG_HOME")
        .filter(|dir| Path::new(dir).is_absolute())
        .map(PathBuf::from)
        .or_else(|| {
            session
                .personal_home()
                .filter(|home| Path::new(home.as_ref()).is_absolute())
                .map(|home| Path::new(home.as_ref()).join(".config"))
        });
    directory
        .and_then(|dir| optional(session, &dir.join("tonari/rc"), status))
        .unwrap_or(Flow::Continue(status))
}

pub fn initialize(session: &mut Session, invocation: &Invocation, env: &Environment) -> Flow {
    if invocation.options.check || env.skip_startup_files {
        return Flow::Continue(0);
    }
    if !invocation.login
        && !invocation.norc
        && !invocation.as_sh
        && !session.privileged
        && !invocation.interactive
        && session.command_string
        && (env.shell_level <= 0 || env.shell_level >= 999)
        && (env.ssh || remote_stdin())
    {
        return bashrc(session, invocation);
    }
    let mut status = 0;
    if invocation.login && !invocation.noprofile && !session.posix {
        if let Some(flow) = optional(session, Path::new("/etc/profile"), status) {
            match flow {
                Flow::Continue(n) => status = n,
                other => return other,
            }
        }
        if let Some(home) = session.personal_home().map(|s| PathBuf::from(s.as_ref())) {
            let profiles: &[&str] = if invocation.as_sh {
                &[".profile"]
            } else {
                &[".bash_profile", ".bash_login", ".profile"]
            };
            for name in profiles {
                if let Some(flow) = optional(session, &home.join(name), status) {
                    match flow {
                        Flow::Continue(n) => status = n,
                        other => return other,
                    }
                    break;
                }
            }
        }
    }
    if invocation.interactive && !invocation.as_sh && !session.posix {
        if !invocation.norc {
            if !invocation.login {
                match bashrc(session, invocation) {
                    Flow::Continue(n) => status = n,
                    other => return other,
                }
            }
            if invocation.rcfile.is_none() && !session.privileged && !session.posix {
                return tonari_rc(session, status);
            }
        }
    } else {
        let var = if invocation.interactive {
            "ENV"
        } else if invocation.as_sh || session.posix {
            return Flow::Continue(status);
        } else {
            "BASH_ENV"
        };
        let Some(path) = session.get(var).filter(|p| !p.is_empty()) else {
            return Flow::Continue(status);
        };
        if session.privileged || invocation.as_su && invocation.login {
            return Flow::Continue(status);
        }
        let path = if path.contains(['$', '`', '\\']) {
            let word = match crate::parser::expansion_string(&path) {
                Ok(word) => word,
                Err(error) => {
                    diagnostic!("{var}: {}", error.message());
                    return Flow::Continue(1);
                }
            };
            let mut path_status = status;
            match crate::eval::expand_case(session, word, &mut path_status, false) {
                Ok(path) => path,
                Err(flow) => return flow,
            }
        } else {
            path
        };
        return optional(session, Path::new(&path), status).unwrap_or(Flow::Continue(status));
    }
    Flow::Continue(status)
}

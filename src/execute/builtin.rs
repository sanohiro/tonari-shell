use super::*;

#[derive(Clone, Copy)]
pub(super) enum Builtin {
    Status(u8),
    Exit(u8),
    InvalidExit,
    Control,
    NotLogin,
    History,
    ExtraExitArgs,
    Return(Option<u8>),
    Export,
    Unset,
    Directory,
    Source,
    Eval,
    Function,
    Compound,
    Exec,
    Declare,
    Set,
    Shopt,
    Hash,
    Shift,
    Getopts,
    DirectoryStack,
    Help,
    Umask,
    Ulimit,
    Times,
    Mapfile,
    Let,
    LoopControl,
    AutoCd,
    Echo,
    Test,
    Read,
    Printf,
    Jobs,
    Describe,
    Alias,
    Trap,
    Completion,
    Prefix,
    Unknown,
}

pub(crate) fn special_builtin(name: &str) -> bool {
    matches!(
        name,
        ":" | "."
            | "source"
            | "break"
            | "continue"
            | "eval"
            | "exec"
            | "exit"
            | "export"
            | "readonly"
            | "return"
            | "set"
            | "shift"
            | "times"
            | "trap"
            | "unset"
    )
}

fn posix_special(cmd: &PreparedCommand, session: &Session) -> bool {
    session.posix
        && cmd.search == lookup::Search::Normal
        && cmd.words.first().is_some_and(|w| special_builtin(w))
}

// A POSIX special builtin keeps its prefix assignments after it returns.
fn persistent_prefix(cmd: &PreparedCommand, session: &Session) -> bool {
    !cmd.assignments.is_empty()
        && (posix_special(cmd, session)
            || cmd
                .assignments
                .iter()
                .any(|(key, _)| key == "POSIXLY_CORRECT")
                && cmd.search == lookup::Search::Normal
                && cmd.words.first().is_some_and(|w| special_builtin(w)))
}

// A persistent prefix on another builtin releases the caller's sink after
// its redirections are undone. `exec` keeps its redirections and may replace
// the process, so it releases the sink once they are in place.
pub(super) fn deferred_trace_release(cmd: &PreparedCommand, session: &Session) -> bool {
    persistent_prefix(cmd, session) && !replaces_descriptors(cmd)
}

pub(super) fn exec_trace_release(cmd: &PreparedCommand, session: &Session) -> bool {
    persistent_prefix(cmd, session) && replaces_descriptors(cmd)
}

// `exec` releases the caller's sink once its redirections are in place. One
// that replaced the sink's number must not be closed, so the release waits
// until a failed `exec` has undone it. Returns that deferred release.
pub(super) fn release_exec_trace_fd(
    session: &mut Session,
    pending: Option<RawFd>,
    replaced: impl Fn(RawFd) -> bool,
) -> Option<RawFd> {
    let previous = pending?;
    if replaced(previous) {
        return Some(previous);
    }
    session.release_replaced_trace_fd(previous);
    None
}

fn replaces_descriptors(cmd: &PreparedCommand) -> bool {
    cmd.search == lookup::Search::Normal && cmd.words.first().is_some_and(|w| w == "exec")
}

pub(super) fn builtin(
    cmd: &PreparedCommand,
    last_status: u8,
    session: &Session,
) -> Option<Builtin> {
    if cmd.compound.is_some() {
        return Some(Builtin::Compound);
    }
    builtin_words(
        &cmd.words,
        cmd.search,
        cmd.empty_status,
        last_status,
        session,
        || lookup::path(cmd, session),
    )
}

pub(super) fn builtin_words<'a>(
    words: &[String],
    search: lookup::Search,
    empty_status: u8,
    last_status: u8,
    session: &Session,
    path: impl FnOnce() -> std::borrow::Cow<'a, std::ffi::OsStr>,
) -> Option<Builtin> {
    let Some(name) = words.first() else {
        return Some(Builtin::Status(empty_status));
    };
    if search == lookup::Search::Normal
        && session.functions.contains_key(name)
        && !(session.posix && (special_builtin(name) || name.contains('/')))
    {
        return Some(Builtin::Function);
    }
    if session.disabled_builtins.contains(name) {
        return (search == lookup::Search::BuiltinsOnly).then_some(Builtin::Unknown);
    }
    if words.get(1).is_some_and(|arg| arg == "--help")
        && !matches!(
            name.as_str(),
            ":" | "[" | "echo" | "false" | "test" | "true"
        )
        && builtin_names().contains(&name.as_str())
    {
        return Some(Builtin::Help);
    }
    if name == "logout" && !session.login {
        return Some(Builtin::NotLogin);
    }
    named_builtin(name, &words[1..], last_status)
        .or_else(|| (search == lookup::Search::BuiltinsOnly).then_some(Builtin::Unknown))
        .or_else(|| {
            (session.shopt.autocd
                && session.interactive
                && search == lookup::Search::Normal
                && Path::new(name).is_dir()
                && (name.contains('/')
                    || !std::env::split_paths(&path()).any(|d| lookup::executable(&d.join(name)))))
            .then_some(Builtin::AutoCd)
        })
}

macro_rules! builtin_registry {
    ($args:ident, $last:ident; $( $name:literal => $kind:expr ),+ $(,)?) => {
        pub(crate) const fn builtin_names() -> &'static [&'static str] { &[$($name),+] }
        pub(super) fn named_builtin(name: &str, $args: &[String], $last: u8) -> Option<Builtin> {
            Some(match name { $($name => $kind,)+ _ => return None })
        }
    };
}

builtin_registry! { args, last_status;
    "." => Builtin::Source,
    ":" => Builtin::Status(0),
    "[" => Builtin::Test,
    "alias" => Builtin::Alias,
    "bg" => Builtin::Jobs,
    "bind" => Builtin::Control,
    "break" => Builtin::LoopControl,
    "builtin" => Builtin::Prefix,
    "caller" => Builtin::Control,
    "cd" => Builtin::Directory,
    "command" => Builtin::Describe,
    "compgen" => Builtin::Completion,
    "complete" => Builtin::Completion,
    "compopt" => Builtin::Completion,
    "continue" => Builtin::LoopControl,
    "declare" => Builtin::Declare,
    "dirs" => Builtin::DirectoryStack,
    "disown" => Builtin::Jobs,
    "echo" => Builtin::Echo,
    "enable" => Builtin::Control,
    "eval" => Builtin::Eval,
    "exec" => Builtin::Exec,
    "exit" => exit_builtin(args, last_status),
    "export" => Builtin::Export,
    "false" => Builtin::Status(1),
    "fc" => Builtin::History,
    "fg" => Builtin::Jobs,
    "getopts" => Builtin::Getopts,
    "hash" => Builtin::Hash,
    "help" => Builtin::Control,
    "history" => Builtin::History,
    "jobs" => Builtin::Jobs,
    "kill" => Builtin::Jobs,
    "let" => Builtin::Let,
    "local" => Builtin::Declare,
    "logout" => exit_builtin(args, last_status),
    "mapfile" => Builtin::Mapfile,
    "popd" => Builtin::DirectoryStack,
    "printf" => Builtin::Printf,
    "pushd" => Builtin::DirectoryStack,
    "pwd" => Builtin::Directory,
    "read" => Builtin::Read,
    "readarray" => Builtin::Mapfile,
    "readonly" => Builtin::Declare,
    "return" => Builtin::Return(status_value(status_operands(args), last_status)),
    "set" => Builtin::Set,
    "shift" => Builtin::Shift,
    "shopt" => Builtin::Shopt,
    "source" => Builtin::Source,
    "suspend" => Builtin::Control,
    "test" => Builtin::Test,
    "times" => Builtin::Times,
    "trap" => Builtin::Trap,
    "true" => Builtin::Status(0),
    "type" => Builtin::Describe,
    "typeset" => Builtin::Declare,
    "ulimit" => Builtin::Ulimit,
    "umask" => Builtin::Umask,
    "unalias" => Builtin::Alias,
    "unset" => Builtin::Unset,
    "wait" => Builtin::Jobs,
}

fn status_operands(args: &[String]) -> &[String] {
    if args.first().is_some_and(|s| s == "--") {
        &args[1..]
    } else {
        args
    }
}

fn status_value(args: &[String], previous: u8) -> Option<u8> {
    args.first().map_or(Some(previous), |arg| {
        crate::builtins::integer_operand(arg).map(|n| n as u8)
    })
}

pub(crate) fn discard_arguments(session: &Session, stage: bool) -> Flow {
    if session.command_string && !session.interactive {
        Flow::Exit(1)
    } else {
        Flow::Unwind(reader_status(session, stage))
    }
}

// A direct builtin stage catches DISCARD itself. A compound stage
// re-enters the script reader. Preserve the first reader across nested
// eval, source and substitutions, even through another pair of parentheses.
fn reader_status(session: &Session, stage: bool) -> u8 {
    session
        .discard_status
        .unwrap_or(if stage || session.command_string_option {
            1
        } else {
            2
        })
}

fn exit_builtin(args: &[String], last_status: u8) -> Builtin {
    let args = status_operands(args);
    let Some(status) = status_value(args, last_status) else {
        return Builtin::InvalidExit;
    };
    if args.len() > 1 {
        Builtin::ExtraExitArgs
    } else {
        Builtin::Exit(status)
    }
}

// Share the dispatch body across ordinary, redirected and child evaluations.
#[inline(never)]
pub(super) fn eval_builtin(
    builtin: Builtin,
    cmd: &mut PreparedCommand,
    session: &mut Session,
    last_status: u8,
    in_stage_child: bool,
) -> Flow {
    let _status = crate::ScopedCell::enter(&crate::arithmetic::DATA_STATUS, last_status);
    let persistent = persistent_prefix(cmd, session);
    let preapplied_trace_fd = cmd.preapplied_trace_fd.take();
    if persistent {
        session.persist_prefix(
            &mut cmd.assignments,
            matches!(builtin, Builtin::Eval | Builtin::Source),
            preapplied_trace_fd,
        );
        cmd.prefix_arrays.install(session);
    }
    let restore_ifs = if matches!(builtin, Builtin::Read)
        && let [(name, value)] = cmd.assignments.as_slice()
        && name == "IFS"
        && cmd.prefix_arrays.names().next().is_none()
    {
        Some(session.bind_read_ifs(value))
    } else {
        None
    };
    let has_prefix = restore_ifs.is_none() && !cmd.assignments.is_empty();
    let mut bindings = if has_prefix {
        session.bind_command(&cmd.assignments, &cmd.prefix_arrays, preapplied_trace_fd)
    } else {
        Default::default()
    };
    let args = cmd.words.get(1..).unwrap_or_default();
    let scope_prefix =
        has_prefix && matches!(builtin, Builtin::Eval | Builtin::Source | Builtin::Unset);
    if scope_prefix {
        session.enter_scope(&mut bindings, true);
    }
    let result = match builtin {
        Builtin::Help => {
            crate::builtins::control::help(&cmd.words[..1], session.shopt.glob.extglob);
            Flow::Continue(2)
        }
        Builtin::History => {
            crate::history::commands::run(session, &cmd.words, last_status, in_stage_child)
        }
        Builtin::Control if cmd.words[0] == "suspend" => {
            crate::builtins::control::suspend(session, args, in_stage_child)
        }
        Builtin::Control => Flow::Continue(match cmd.words[0].as_str() {
            "bind" => crate::editor::bindings::builtin(session, args),
            "caller" => crate::builtins::control::caller(session, args),
            "enable" => crate::builtins::control::enable(session, args),
            _ => crate::builtins::control::help(args, session.shopt.glob.extglob),
        }),
        Builtin::NotLogin => {
            write_error(b"logout", b": not login shell: use `exit'");
            Flow::Continue(1)
        }
        Builtin::Compound => {
            let body = cmd.compound.take().unwrap();
            let leaf = matches!(
                body.as_ref(),
                crate::parser::Command::Test(_) | crate::parser::Command::Arithmetic(_)
            );
            let flow = if cmd.environment == external::ChildEnvironment::AsyncCommand
                && session.function_depth != 0
                && let crate::parser::Command::Group(statements) = body.as_ref()
            {
                crate::eval::borrowed_program(session, statements, last_status, true)
            } else {
                crate::eval::compound(session, body, last_status, in_stage_child)
            };
            if leaf
                && let Flow::Continue(code) = flow
                && code != 0
                && session.tested_depth == 0
            {
                let handled = crate::traps::error(session, code);
                if session.exit_on_error() && matches!(handled, Flow::Continue(_)) {
                    Flow::Exit(code)
                } else {
                    handled
                }
            } else {
                flow
            }
        }
        Builtin::Exec => exec_builtin(cmd, session, args),
        Builtin::Function => {
            // Bash only marks a final simple command in an asynchronous
            // function. A -c reader must have consumed its last input line.
            let replace = cmd.environment == external::ChildEnvironment::AsyncCommand
                && !session.evaluating
                && session.source_depth == 0
                && (!session.command_string || session.command_string_at_end)
                && session
                    .functions
                    .get(&cmd.words[0])
                    .is_some_and(|function| {
                        let body = function.definition.body.statements();
                        // Definition-time redirects wrap the original brace group.
                        let body = match body {
                            [one]
                                if let Some(stage) = one.single_stage()
                                    && !stage.redirects.is_empty()
                                    && let Some(crate::parser::Command::Group(inner)) =
                                        stage.compound.as_deref() =>
                            {
                                inner.as_ref()
                            }
                            original => original,
                        };
                        (body.len() > 1 || session.command_string)
                            && body.last().is_some_and(|s| {
                                !s.negated
                                    && (matches!(s.command, crate::parser::Command::Simple(_))
                                        || s.single_stage().is_some_and(|stage| {
                                            stage.compound.is_none() && stage.redirects.is_empty()
                                        }))
                            })
                    });
            crate::eval::call_with_bindings(
                session,
                std::mem::take(&mut cmd.words),
                last_status,
                replace,
                &mut bindings,
                cmd.read_redirect_word,
            )
        }
        Builtin::Trap => Flow::Continue(session.traps.builtin(
            args,
            session.interactive,
            session.posix,
        )),
        Builtin::Alias => Flow::Continue(crate::alias::builtin(&cmd.words[0], args, session)),
        Builtin::Completion => Flow::Continue(crate::completion_spec::run(
            &cmd.words[0],
            args,
            last_status,
            session,
        )),
        Builtin::Describe => Flow::Continue(lookup::describe(cmd, session)),
        Builtin::Prefix => {
            if let Some(opt) = args.first()
                && opt.starts_with('-')
                && opt != "-"
                && opt != "--"
            {
                let flag = opt[1..].chars().next().unwrap();
                diagnostic!(
                    "builtin: -{flag}: invalid option\nbuiltin: usage: builtin [shell-builtin [arg ...]]"
                );
                Flow::Continue(2)
            } else {
                Flow::Continue(0)
            }
        }
        Builtin::Unknown => {
            write_error(cmd.words[0].as_bytes(), b": not a shell builtin");
            Flow::Continue(1)
        }
        Builtin::Printf => {
            crate::session::printf::execute(session, args, None, Some(&mut bindings))
        }
        Builtin::Jobs => crate::jobs::dispatch(&cmd.words, session, last_status),
        Builtin::Times => Flow::Continue(crate::builtins::times(session, args)),
        Builtin::Ulimit => Flow::Continue(crate::builtins::limits::run(
            args,
            &mut crate::builtins::stdout_for("ulimit"),
            session.posix,
        )),
        Builtin::Umask => Flow::Continue(crate::builtins::umask::run(args, session.posix)),
        Builtin::Mapfile | Builtin::Read => {
            // The reader checks the installed descriptor against -u. A
            // self-dup is a no-op, but an alias could expose the offset.
            let mut redirects = cmd.redirects.iter().filter(|r| !action(r).same_fd());
            let here = match (redirects.next(), redirects.next()) {
                (Some(r), None)
                    if matches!(r.target, Target::HereDoc { .. } | Target::HereString) =>
                {
                    Some((r.fd, r.word.as_bytes()))
                }
                _ => None,
            };
            if matches!(builtin, Builtin::Read) {
                session.read(
                    args,
                    here,
                    last_status,
                    cmd.read_redirect_word,
                    cmd.line_sizes.as_deref_mut(),
                )
            } else {
                crate::session::mapfile::run(
                    session,
                    &cmd.words[0],
                    args,
                    last_status,
                    here,
                    cmd.line_sizes.as_deref_mut(),
                )
            }
        }
        Builtin::Set => Flow::Continue(session.set(&mut cmd.words)),
        Builtin::Hash => Flow::Continue(hash::run(session, args)),
        Builtin::Shopt => Flow::Continue(session.shopt(args)),
        Builtin::Getopts => session.getopts(args, &mut bindings),
        Builtin::Let => crate::arithmetic::let_builtin(args, session),
        Builtin::Shift => session.shift(args, in_stage_child),
        Builtin::Declare => session.declare(&cmd.words[0], args, None, last_status, &mut bindings),
        Builtin::Echo => Flow::Continue(crate::builtins::echo(args, session)),
        Builtin::Test => crate::builtins::test(&cmd.words, session),
        Builtin::LoopControl => {
            let args = status_operands(args);
            if session.loop_depth == 0 && session.parent_loop_in_subshell {
                write_error(
                    cmd.words[0].as_bytes(),
                    b": loop control cannot cross a subshell boundary",
                );
                Flow::Exit(1)
            } else if session.loop_depth == 0 {
                if !(session.posix || in_stage_child && session.pipeline_subshell) {
                    write_error(
                        cmd.words[0].as_bytes(),
                        b": only meaningful in a `for', `while', or `until' loop",
                    );
                }
                Flow::Continue(0)
            } else if args.len() > 1 && crate::builtins::integer_operand(&args[0]).is_some() {
                write_error(cmd.words[0].as_bytes(), b": too many arguments");
                discard_arguments(session, in_stage_child)
            } else {
                let depth = args
                    .first()
                    .map_or(Some(1), |n| crate::builtins::integer_operand(n));
                match depth {
                    Some(n) if n > 0 => {
                        let levels = (n as u64).min(u64::from(session.loop_depth)) as u32;
                        if cmd.words[0] == "break" {
                            Flow::Break(levels, 0)
                        } else {
                            Flow::LoopContinue(levels)
                        }
                    }
                    None => {
                        diagnostic!("{}: {}: numeric argument required", cmd.words[0], args[0]);
                        Flow::Exit(2)
                    }
                    Some(_) => {
                        diagnostic!("{}: {}: loop count out of range", cmd.words[0], args[0]);
                        Flow::Break(session.loop_depth, 1)
                    }
                }
            }
        }
        Builtin::Export => {
            if args
                .iter()
                .take_while(|s| crate::builtins::flags::cluster(s))
                .any(|s| s.contains(['a', 'A']))
            {
                session.declare("export", args, None, last_status, &mut bindings)
            } else {
                session.export(args, &mut bindings)
            }
        }
        Builtin::Unset => session.unset(args, &cmd.expanded_subscripts),
        Builtin::DirectoryStack => session.directory_stack(
            &cmd.words[0],
            args,
            &mut crate::builtins::listing_stdout(&cmd.words[0]),
        ),
        Builtin::AutoCd => {
            stderr_line!("cd -- {}", cmd.words.join(" "));
            cmd.words.insert(0, "--".into());
            let status = session.directory_builtin("cd", &cmd.words);
            cmd.words.remove(0);
            status
        }
        Builtin::Directory => session.directory_builtin(&cmd.words[0], args),
        Builtin::Source | Builtin::Eval => {
            let saved = session.tested_eval;
            let reader = session.discard_status;
            session.discard_status = Some(reader_status(session, in_stage_child));
            session.tested_eval |= session.tested_depth > 0;
            let flow = if matches!(builtin, Builtin::Source) {
                let fatal = !session.interactive && posix_special(cmd, session);
                crate::source_file(
                    session,
                    &mut cmd.words,
                    cmd.reusable_words,
                    last_status,
                    fatal,
                )
            } else {
                crate::input::eval_builtin(session, args, last_status, posix_special(cmd, session))
            };
            session.tested_eval = saved;
            session.discard_status = reader;
            flow
        }
        Builtin::Return(status) => {
            if status.is_none() {
                diagnostic!(
                    "return: {}: numeric argument required",
                    status_operands(args)[0]
                );
            }
            if status.is_some() && status_operands(args).len() > 1 {
                write_error(b"return", b": too many arguments");
                discard_arguments(session, in_stage_child)
            } else if session.source_depth == 0 && session.function_depth == 0 {
                write_error(
                    b"return",
                    b": can only `return' from a function or sourced script",
                );
                Flow::Continue(2)
            } else if let Some(code) = status {
                session.traps.before_return = last_status;
                let code = if status_operands(args).is_empty() {
                    session
                        .traps
                        .implicit_status(session.function_depth + session.source_depth, false)
                        .unwrap_or(code)
                } else {
                    code
                };
                Flow::Return(code)
            } else {
                Flow::Return(2)
            }
        }
        Builtin::Status(code) => Flow::Continue(code),
        Builtin::Exit(_)
            if crate::startup::defer_interactive_exit(
                session,
                crate::startup::ExitReason::Builtin,
            ) =>
        {
            Flow::Continue(1)
        }
        Builtin::Exit(code) if status_operands(args).is_empty() => {
            Flow::Exit(crate::startup::logout(
                session,
                session
                    .traps
                    .implicit_status(session.function_depth + session.source_depth, true)
                    .unwrap_or(code),
                last_status,
            ))
        }
        Builtin::Exit(code) => Flow::Exit(crate::startup::logout(session, code, last_status)),
        Builtin::InvalidExit => {
            diagnostic!(
                "exit: {}: numeric argument required",
                status_operands(args)[0]
            );
            Flow::Continue(2)
        }
        Builtin::ExtraExitArgs => {
            write_error(b"exit", b": too many arguments");
            discard_arguments(session, in_stage_child)
        }
    };
    if scope_prefix {
        session.leave_scope();
    }
    // Bash exits a function in its dynamic execution environment, including
    // the function's redirections and positional parameters.
    let result = if session.function_depth != 0 && session.source_depth == 0 {
        crate::traps::leaving_scope(session, result)
    } else {
        result
    };
    if let Some(restore) = restore_ifs {
        restore(session);
    } else if has_prefix && !scope_prefix {
        session.restore(bindings);
    }
    if let Flow::Continue(status @ 1..) = result
        && !session.interactive
        && session.tested_depth == 0
        && posix_special(cmd, session)
        && (matches!(
            builtin,
            Builtin::Export
                | Builtin::Declare
                | Builtin::Unset
                | Builtin::Set
                | Builtin::Return(_)
                | Builtin::Times
                | Builtin::InvalidExit
                | Builtin::ExtraExitArgs
        ) || matches!(builtin, Builtin::Trap | Builtin::Shift | Builtin::Exec) && status == 2)
    {
        return Flow::Exit(status);
    }
    result
}

#[inline(never)]
fn exec_builtin(cmd: &PreparedCommand, session: &mut Session, mut args: &[String]) -> Flow {
    let mut clear = false;
    let mut login = false;
    let mut arg0 = None;
    while let Some(opt) = crate::builtins::flags::next(&mut args) {
        let mut flags = opt[1..].chars();
        while let Some(flag) = flags.next() {
            match flag {
                'c' => clear = true,
                'l' => login = true,
                'a' => {
                    let Some(v) = crate::builtins::flags::value(flags.as_str(), &mut args) else {
                        diagnostic!("exec: -a: option requires an argument");
                        stderr_line!(
                            "exec: usage: exec [-cl] [-a name] [command [argument ...]] [redirection ...]"
                        );
                        return Flow::Continue(2);
                    };
                    arg0 = Some(v.to_owned());
                    break;
                }
                _ => {
                    diagnostic!("exec: -{flag}: invalid option");
                    stderr_line!(
                        "exec: usage: exec [-cl] [-a name] [command [argument ...]] [redirection ...]"
                    );
                    return Flow::Continue(2);
                }
            }
        }
    }
    let Some(program) = args.first() else {
        return Flow::Continue(0);
    };
    if login {
        arg0 = Some(format!("-{}", arg0.as_ref().unwrap_or(program)));
    }
    let environment = if clear {
        external::ChildEnvironment::Empty
    } else {
        external::ChildEnvironment::Exec {
            replace: !session.parenthesized_subshell,
        }
    };
    let exits = session.subshell_depth != 0 || !(session.interactive || session.shopt.execfail);
    let found = if !program.contains('/') && cmd.cached_path(session, program).is_none() {
        match hash::search_in(program, session, &lookup::path(cmd, session)) {
            Ok(entry) => entry.map(|e| e.path),
            Err(hash::Absent) if !std::path::Path::new(program).is_dir() => {
                diagnostic!("exec: {program}: not found");
                return if exits {
                    Flow::Exit(127)
                } else {
                    Flow::Continue(127)
                };
            }
            Err(hash::Absent) => Some(std::path::PathBuf::from(program)),
        }
    } else {
        None
    };
    let selected = cmd
        .cached_path(session, program)
        .or(found.as_deref())
        .or_else(|| program.contains('/').then(|| std::path::Path::new(program)));
    if selected.is_some_and(std::path::Path::is_dir) {
        diagnostic!("exec: {program}: cannot execute: Is a directory");
        return if exits {
            if program.contains('/') {
                session.traps.discard_exit();
            }
            Flow::Exit(126)
        } else {
            Flow::Continue(126)
        };
    }
    let mut normalized;
    let exec_args = if let Some(selected) = selected.filter(|p| p.is_relative())
        && let Ok(cwd) = std::env::current_dir()
    {
        normalized = args.to_vec();
        normalized[0] = cwd
            .join(selected.strip_prefix(".").unwrap_or(selected))
            .to_string_lossy()
            .into_owned();
        if arg0.is_none() {
            arg0 = Some(program.clone());
        }
        &normalized[..]
    } else {
        args
    };
    let status = match External::for_words(cmd, session, exec_args, arg0, environment) {
        Ok(external) => {
            let released = session.jobs.restore_initial_group();
            let previous = session
                .traps
                .child_ignores_chld()
                .then(|| crate::traps::disposition(libc::SIGCHLD).ok())
                .flatten();
            if previous.is_some() {
                session.traps.export_child_dispositions();
            }
            let status = external.exec(session, false);
            if let Some(previous) = previous {
                unsafe {
                    libc::sigaction(libc::SIGCHLD, &previous, std::ptr::null_mut());
                }
            }
            if released {
                session.jobs.resume_after_failed_exec();
            }
            status
        }
        Err(error) => {
            diagnostic!("exec: {error}");
            126
        }
    };
    if exits {
        session.traps.discard_exit();
        Flow::Exit(status)
    } else {
        Flow::Continue(status)
    }
}

// Only these forms produce bytes without changing shell variables, reading a
// descriptor or issuing diagnostics. Use the usual echo and printf renderers.
pub(super) enum PlainOutput<'a> {
    Echo(&'a [String]),
    Printf(&'a [String]),
    DirectoryStack(&'a str, &'a [String]),
    Pwd(Option<bool>),
    Limits(&'a [String]),
}

impl<'a> PlainOutput<'a> {
    pub(super) fn new(
        builtin: Builtin,
        cmd: &'a PreparedCommand,
        limit: usize,
        pipe: Option<&OwnedFd>,
    ) -> Option<Self> {
        // Probe capacity only after all syntax and side-effect checks.
        let fits = |bytes| {
            bytes <= limit || pipe.is_some_and(|fd| reserve_pipe_output(fd.as_raw_fd(), bytes))
        };
        if !cmd.assignments.is_empty() {
            return None;
        }
        let words = cmd.words.get(1..)?;
        match builtin {
            Builtin::Echo => {
                // Separators plus the newline cost one byte per argument.
                // Options and decoded escapes can only reduce this bound.
                let bound = words
                    .iter()
                    .try_fold(0usize, |n, s| n.checked_add(s.len() + 1))?
                    .max(1);
                fits(bound).then_some(Self::Echo(words))
            }
            Builtin::Printf => {
                let options_end = words.first().is_some_and(|s| s == "--");
                let (format, values) = words[usize::from(options_end)..].split_first()?;
                if !options_end && format.starts_with('-') && format != "-" {
                    return None;
                }
                // Bound validation work too. A long format may render fewer
                // bytes, but scanning it twice can cost more than the shortcut.
                if format.len() > limit {
                    return None;
                }
                let mut slots = 0;
                let mut literals = format.len();
                let mut rest = format.as_bytes();
                while let Some(i) = memchr::memchr2(b'%', b'\\', rest) {
                    rest = match &rest[i..] {
                        [b'%', b's', tail @ ..] => {
                            slots += 1;
                            literals -= 2;
                            tail
                        }
                        [b'%', b'%', tail @ ..] | [b'\\', b'n', tail @ ..] => {
                            literals -= 1;
                            tail
                        }
                        // An unknown printf escape preserves the backslash. The
                        // following percent still starts a real conversion.
                        [b'\\', b'%', ..] => &rest[i + 1..],
                        [b'\\', b'x' | b'u' | b'U', tail @ ..]
                            if tail.first().is_none_or(|b| !b.is_ascii_hexdigit()) =>
                        {
                            return None;
                        }
                        [b'\\', _, tail @ ..] => tail,
                        [b'\\'] => break,
                        _ => return None,
                    };
                }
                // Each %s consumes at most one value. A partial last pass
                // still emits all literals, and a format without slots runs
                // just once. Other escapes never grow beyond their spelling.
                if limit != usize::MAX {
                    let bound = if slots == 0 {
                        literals
                    } else {
                        let passes = values.len().div_ceil(slots).max(1);
                        literals
                            .saturating_mul(passes)
                            .saturating_add(values.iter().map(String::len).sum::<usize>())
                    };
                    if !fits(bound) {
                        return None;
                    }
                }
                Some(Self::Printf(words))
            }
            _ => None,
        }
    }

    fn for_redirect(builtin: Builtin, cmd: &'a PreparedCommand) -> Option<Self> {
        if !cmd.assignments.is_empty() {
            return None;
        }
        let args = cmd.words.get(1..)?;
        match builtin {
            Builtin::DirectoryStack
                if cmd.words[0] == "dirs" || args.first().is_some_and(|s| s == "-n") =>
            {
                Some(Self::DirectoryStack(&cmd.words[0], args))
            }
            Builtin::Ulimit
                if args.iter().all(|arg| {
                    arg.strip_prefix('-')
                        .is_some_and(|flags| flags.bytes().all(|b| b.is_ascii_alphabetic()))
                }) =>
            {
                Some(Self::Limits(args))
            }
            Builtin::Directory if cmd.words[0] == "pwd" => match args {
                [] => Some(Self::Pwd(None)),
                [opt] if opt == "-L" || opt == "-P" => Some(Self::Pwd(Some(opt == "-P"))),
                _ => None,
            },
            _ => Self::new(builtin, cmd, usize::MAX, None),
        }
    }

    pub(super) fn render(self, session: &mut Session) -> (Vec<u8>, u8) {
        let mut bytes = Vec::new();
        let status = match self {
            Self::Echo(words) => {
                crate::builtins::echo_into(words, &mut bytes, session);
                0
            }
            Self::Printf(words) => crate::session::printf::run(session, words, Some(&mut bytes)),
            Self::Pwd(physical) => {
                match session.write_pwd(physical.unwrap_or(session.physical), &mut bytes) {
                    Ok(()) => 0,
                    Err(e) => {
                        diagnostic!(
                            "pwd: error retrieving current directory: {}",
                            crate::builtins::os_message(&e)
                        );
                        1
                    }
                }
            }
            Self::DirectoryStack(command, args) => session
                .directory_stack(command, args, &mut bytes)
                .child_status(),
            Self::Limits(args) => crate::builtins::limits::run(args, &mut bytes, session.posix),
        };
        (bytes, status)
    }
}

// A direct read knows the first record boundary from its redirect. Shell
// functions, groups and persistent descriptors can have several consumers:
// keep medium inputs seekable so buffered reads can return any unused bytes.
pub(super) fn here_pipe_limit(builtin: Option<Builtin>, cmd: &PreparedCommand) -> usize {
    if builtin.is_none() || matches!(builtin, Some(Builtin::Read)) && cmd.redirects.len() == 1 {
        here_input::PIPE_LIMIT
    } else {
        libc::PIPE_BUF
    }
}

pub(super) fn redirect_failure(cmd: &PreparedCommand, session: &Session) -> Flow {
    if !session.interactive && posix_special(cmd, session) {
        Flow::Exit(1)
    } else {
        Flow::Continue(1)
    }
}

pub(super) fn can_install_trap(builtin: Builtin, cmd: &PreparedCommand, session: &Session) -> bool {
    if matches!(builtin, Builtin::Mapfile) {
        return !cmd.assignments.is_empty()
            || crate::session::mapfile::can_install_trap(session, &cmd.words[1..]);
    }
    matches!(
        builtin,
        Builtin::Trap | Builtin::Function | Builtin::Eval | Builtin::Source
    ) || matches!(builtin, Builtin::Compound)
        && !matches!(
            cmd.compound.as_deref(),
            Some(crate::parser::Command::Subshell(_))
        )
}

fn silent_redirect(
    code: u8,
    dest: RawFd,
    path: &str,
    flags: i32,
    cmd: &PreparedCommand,
    session: &mut Session,
    status: u8,
) -> io::Result<Flow> {
    if (0..=2).contains(&dest)
        && path == "/dev/null"
        && null_device_available()
        && reserve_null_descriptors(dest)
    {
        return Ok(Flow::Continue(code));
    }
    // A silent builtin needs the open's effects (including a blocking FIFO),
    // but never reads or writes the destination. Open before reserving any
    // backup, so /dev/fd paths see the caller's descriptor table.
    let fd = match open_redirect(path, flags, session, status) {
        Ok(Some(fd)) => fd,
        Ok(None) => return Ok(redirect_failure(cmd, session)),
        Err(flow) => return Ok(flow),
    };
    // Bash can still fail to save a live destination at its descriptor limit.
    // This reservation drops before the single-threaded shell can exec.
    if fd.as_raw_fd() != dest {
        let backup =
            unsafe { libc::fcntl(dest, libc::F_DUPFD, crate::execute::fd::FIRST_NONSTANDARD) };
        if backup >= 0 {
            unsafe { libc::close(backup) };
        } else if errno() == libc::EBADF {
            if let Err(error) = duplicate(fd.as_raw_fd(), dest) {
                diagnostic!(
                    "redirection: {dest}: {}",
                    crate::builtins::os_message(&error)
                );
                return Ok(redirect_failure(cmd, session));
            }
            unsafe { libc::close(dest) };
        } else {
            Action::Open(dest, path, flags).report_save_error(io::Error::last_os_error());
            return Ok(redirect_failure(cmd, session));
        }
    }
    Ok(Flow::Continue(code))
}

pub(super) fn output_status(name: &str, result: io::Result<()>, status: u8) -> u8 {
    if let Err(error) = result {
        if error.kind() == io::ErrorKind::BrokenPipe && crate::traps::terminating_pipe() {
            return 1;
        }
        diagnostic!(
            "{name}: write error: {}",
            crate::builtins::os_message(&error)
        );
        1
    } else {
        status
    }
}

// Both ends are closed at once, so they need no close-on-exec flags. Darwin
// has no pipe2, and std sets each flag there with a further system call.
fn pipe_available() -> bool {
    let mut fds = [0; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return false;
    }
    unsafe {
        libc::close(fds[0]);
        libc::close(fds[1]);
    }
    fds[0] > 2 && fds[1] > 2
}

pub(super) fn run_builtin(
    builtin: Builtin,
    cmd: &mut PreparedCommand,
    session: &mut Session,
    last_status: u8,
    final_command: bool,
) -> io::Result<Flow> {
    // The substitution child can become the function's last external command.
    // Keep the normal function scope and let each statement recheck active traps.
    if final_command
        && matches!(builtin, Builtin::Function)
        && session.substitution_shell
        && cmd.redirects.is_empty()
        && cmd.assignments.is_empty()
        && session.substitutions.scope() == 0
    {
        return Ok(crate::eval::call_with_bindings(
            session,
            std::mem::take(&mut cmd.words),
            last_status,
            true,
            &mut Default::default(),
            cmd.read_redirect_word,
        ));
    }
    if cmd.redirects.is_empty() {
        return Ok(eval_builtin(builtin, cmd, session, last_status, false));
    }
    run_redirected_builtin(builtin, cmd, session, last_status, final_command)
}

// Preserve descriptor restoration while the body runs. Keep this frame off
// the call stack for ordinary functions and eval without redirections.
#[inline(never)]
fn run_redirected_builtin(
    builtin: Builtin,
    cmd: &mut PreparedCommand,
    session: &mut Session,
    last_status: u8,
    final_command: bool,
) -> io::Result<Flow> {
    let one;
    let pair;
    let multiple;
    let actions: &[Action] = match cmd.redirects.as_slice() {
        [redirect] => {
            one = [action(redirect)];
            &one
        }
        [first, second] => {
            // A descriptor move expands to a duplicate followed by a close.
            pair = [action(first), action(second)];
            &pair
        }
        _ => {
            multiple = actions(cmd);
            &multiple
        }
    };
    protect_fds(actions)?;
    // A short here input normally needs an empty pipe. Keep that resource
    // check, including EMFILE. An inert reader can consume the bytes without
    // writing the pipe or replacing stdin. Callbacks and alternate fds use the
    // normal installation, as do closed standard streams.
    if matches!(builtin, Builtin::Read | Builtin::Mapfile)
        && let [Action::HereInput(0, bytes)] = actions
        && !bytes.is_empty()
        && bytes.len() <= here_input::PIPE_LIMIT
        && !session.traps.observes_commands()
        && (cmd.assignments.is_empty()
            || matches!(cmd.assignments.as_slice(), [(key, _)] if key == "IFS" && !session.is_nameref(key) && !session.integer(key)))
    {
        let _status = crate::ScopedCell::enter(&crate::arithmetic::DATA_STATUS, last_status);
        if let Some(input) = session.memory_input(
            matches!(builtin, Builtin::Read),
            &cmd.words[1..],
            bytes,
            cmd.read_redirect_word,
        ) && pipe_available()
        {
            let bindings = session.bind_command(&cmd.assignments, &cmd.prefix_arrays, None);
            let result = input.run(session, &cmd.words[0], last_status);
            session.restore(bindings);
            return Ok(result);
        }
    }
    if !final_command
        && let [Action::Dup(src, 1, _)] = actions
        && *src != 1
        && let Some(output) = PlainOutput::new(builtin, cmd, 512, None)
        && let Ok(reservation) = fd::duplicate_except(*src, 0, |_| false)
        && (reservation.as_raw_fd() >= 1 || {
            let mut limit = std::mem::MaybeUninit::uninit();
            unsafe {
                libc::getrlimit(libc::RLIMIT_NOFILE, limit.as_mut_ptr()) == 0
                    && limit.assume_init().rlim_cur > 1
            }
        })
    {
        // GNU can reserve a vacant standard descriptor at the file limit.
        // Release it before rendering so diagnostics still see the caller's
        // stderr. Neither byte-only builtin can close the validated source.
        drop(reservation);
        use std::io::Write;
        let (data, status) = output.render(session);
        return Ok(Flow::Continue(output_status(
            &cmd.words[0],
            crate::builtins::OutputFd(*src).write_all(&data),
            status,
        )));
    }
    if !final_command
        && let [Action::Open(1, path, flags)] = actions
        && let Some(output) = PlainOutput::for_redirect(builtin, cmd)
    {
        if *path == "/dev/null"
            && writable_null_flags(*flags)
            && null_device_available()
            && reserve_null_descriptors(1)
        {
            let status = match output {
                PlainOutput::Echo(_) => 0,
                PlainOutput::Printf(words) => {
                    let fmt = if words.first().is_some_and(|s| s == "--") {
                        words[1].as_str()
                    } else {
                        words[0].as_str()
                    };
                    if !fmt.contains("\\u") && !fmt.contains("\\U") {
                        0
                    } else {
                        output.render(session).1
                    }
                }
                other => other.render(session).1,
            };
            return Ok(Flow::Continue(status));
        }
        // Keep the direct writer's reserve-before-open guarantee. With
        // one spare descriptor a truncating open could destroy the file
        // before the attempt to save stdout reports the failure.
        let reservation = SavedFd::capture(&actions[0], actions)?;
        let fd = match open_redirect(path, *flags, session, last_status) {
            Ok(Some(fd)) => fd,
            Ok(None) => return Ok(redirect_failure(cmd, session)),
            Err(flow) => return Ok(flow),
        };
        drop(reservation);
        use std::io::Write;
        let mut file = std::fs::File::from(fd);
        if let PlainOutput::Pwd(physical) = output
            && !physical.unwrap_or(session.physical)
            && !session.posix
        {
            let path = match session.logical_directory_ref() {
                Ok(path) => path.as_os_str().as_bytes(),
                Err(e) => {
                    diagnostic!(
                        "pwd: error retrieving current directory: {}",
                        crate::builtins::os_message(&e)
                    );
                    return Ok(Flow::Continue(1));
                }
            };
            let mut line = [0u8; 512];
            if path.len() < line.len() {
                line[..path.len()].copy_from_slice(path);
                line[path.len()] = b'\n';
                return Ok(Flow::Continue(output_status(
                    "pwd",
                    file.write_all(&line[..=path.len()]),
                    0,
                )));
            }
        }
        let (data, status) = output.render(session);
        let result = file.write_all(&data);
        return Ok(Flow::Continue(output_status(&cmd.words[0], result, status)));
    }
    if cmd.assignments.is_empty()
        && let (Builtin::Status(code), [Action::Open(dest, path, flags)]) = (builtin, actions)
    {
        return silent_redirect(code, *dest, path, *flags, cmd, session, last_status);
    }
    if !final_command
        && cmd.assignments.is_empty()
        && session.trace_fd.is_none()
        && !session.traps.has_explicit_traps()
        && matches!(
            (builtin, cmd.words.first().map(String::as_str)),
            (Builtin::Unset, _) | (Builtin::Jobs, Some("kill"))
        )
        && let [Action::Open(2, "/dev/null", flags)] = actions
        && writable_null_flags(*flags)
        && null_device_available()
        && reserve_null_descriptors(2)
    {
        let _silence = crate::SilenceStderr::enter();
        return Ok(eval_builtin(builtin, cmd, session, last_status, false));
    }
    // GNU assigns the prefix before redirecting. A descriptor the prefix
    // releases is then closed when the redirection saves its original.
    let persistent = deferred_trace_release(cmd, session);
    let exec_release = exec_trace_release(cmd, session);
    let (preapplied, pending) = preapply_trace_fd(cmd, session, persistent || exec_release);
    let mut deferred = pending.filter(|_| persistent);
    let exec_pending = pending.filter(|_| exec_release);
    let mut saved = [const { SavedFd::Unchanged }; 3];
    let mut stdin_replaced = false;
    let mut extra = Vec::new();
    let restore = !stage_owns_redirects(cmd, session, final_command)
        && (!final_command || can_install_trap(builtin, cmd, session) || session.traps.catches(0));
    let redirection = apply_protected(
        actions,
        here_pipe_limit(Some(builtin), cmd),
        session,
        last_status,
        restore.then_some(Undo {
            exec: matches!(builtin, Builtin::Exec),
            standard: &mut saved,
            stdin_replaced: &mut stdin_replaced,
            extra: &mut extra,
        }),
    );
    // Only a descriptor that the undo below reopens can carry the caller's
    // sink again. A body may have closed and reused that number.
    let restored_outer_trace = preapplied.flatten().filter(|&fd| {
        saved.get(fd as usize).map_or_else(
            || extra.iter().any(|(n, _)| *n == fd),
            |s| !matches!(s, SavedFd::Unchanged),
        )
    });
    let applied = redirection.is_ok();
    let old_input = session.stdin_redirected;
    if applied && actions.iter().any(|a| a.destination() == 0) {
        session.stdin_redirected = true;
    }
    let flow = if applied {
        if exec_pending.is_some() {
            deferred = release_exec_trace_fd(session, exec_pending, |fd| {
                actions
                    .iter()
                    .any(|a| !a.same_fd() && a.destination() == fd)
            });
        }
        cmd.preapplied_trace_fd = preapplied;
        let outer = std::mem::replace(&mut session.owed_trace_release, deferred);
        let flow = eval_builtin(builtin, cmd, session, last_status, false);
        deferred = std::mem::replace(&mut session.owed_trace_release, outer);
        flow
    } else {
        if let Some(saved) = preapplied {
            session.release_temp_trace_fd(saved);
        }
        if let Err(ApplyFailure::Trap(flow)) = redirection {
            flow
        } else {
            redirect_failure(cmd, session)
        }
    };
    if !matches!(builtin, Builtin::Exec) || !matches!(flow, Flow::Continue(0)) {
        session.stdin_redirected = old_input;
    }
    if applied && matches!(builtin, Builtin::Exec) && matches!(flow, Flow::Continue(0)) {
        for (fd, original) in &extra {
            original.commit(*fd);
        }
        for action in cmd.redirects.iter().map(action) {
            if !action.same_fd() {
                fd_replaced(session, action.destination(), action.closes_fd());
            }
        }
        return Ok(flow);
    }
    if let Err(error) = SavedFd::restore_all(
        session,
        stdin_replaced,
        saved
            .into_iter()
            .enumerate()
            .map(|(fd, v)| (fd as RawFd, v))
            .chain(extra),
    ) {
        diagnostic!("redirection: cannot restore file descriptor: {error}");
        if matches!(flow, Flow::Continue(_)) {
            return Ok(Flow::Continue(1));
        }
    }
    if !applied {
        if let Some(saved) = preapplied {
            session.reattach_trace_fd(saved);
        }
    } else if let Some(fd) = restored_outer_trace {
        session.reattach_restored_trace_fd(fd);
    }
    // A persistent switch releases the caller's sink after the redirections
    // succeeded and were undone, so a failed redirection keeps it.
    if applied && let Some(previous) = deferred {
        session.release_replaced_trace_fd(previous);
    }
    // Failures in a compound command's body are tested by its own statement
    // list. A redirect failure happens before that list can run.
    if let Err(ApplyFailure::At(index)) = redirection
        && matches!(builtin, Builtin::Compound)
    {
        return Ok(compound_redirect_failure(
            session,
            1,
            cmd.redirects[index].line,
        ));
    }
    Ok(flow)
}

// Returns the caller's sink and, when `release` is set, the sink that a
// persistent switch still has to release later.
pub(super) fn preapply_trace_fd(
    cmd: &PreparedCommand,
    session: &mut Session,
    release: bool,
) -> (Option<Option<RawFd>>, Option<RawFd>) {
    if !cmd
        .assignments
        .iter()
        .any(|(name, _)| name == "BASH_XTRACEFD")
    {
        return (None, None);
    }
    let saved = session.trace_fd;
    // A persistent binding does not shadow the caller's sink, so an empty
    // value closes it at once, as GNU `xtrace_reset` does.
    let persistent = persistent_prefix(cmd, session);
    let protected = if persistent { None } else { saved };
    let mut closed = false;
    for (name, value) in &cmd.assignments {
        if name == "BASH_XTRACEFD" {
            closed |= persistent && value.is_empty() && session.trace_fd == saved;
            session.step_prefix_trace_fd(value, protected);
        }
    }
    // A sink the assignments already closed is never released again: its
    // number may be reused by a redirection.
    let pending =
        saved.filter(|&previous| release && !closed && session.trace_fd != Some(previous));
    (Some(saved), pending)
}

pub(super) fn compound_redirect_failure(session: &mut Session, status: u8, line: usize) -> Flow {
    session.pipe_status.single(status);
    if session.tested_depth == 0 {
        if session.traps.active() {
            if let Some(location) = &mut session.current_command {
                location.set_line(line);
            }
            let trap = crate::traps::error(session, status);
            if !matches!(trap, Flow::Continue(_)) {
                return trap;
            }
        }
        if session.exit_on_error() {
            return Flow::Exit(status);
        }
    }
    Flow::CompoundRedirect(status)
}

use crate::{Session, execute::builtin_names};
use std::io::Write;

const SPECIAL: &[&str] = &[
    ":", ".", "break", "continue", "eval", "exec", "exit", "export", "readonly", "return", "set",
    "shift", "source", "times", "trap", "unset",
];

pub fn caller(session: &Session, args: &[String]) -> u8 {
    let Some(first) = session.call_lines.last() else {
        return 1;
    };
    let mut args = args;
    if let Some(flag) = crate::builtins::flags::next(&mut args) {
        diagnostic!("caller: {flag}: invalid option");
        return 2;
    }
    let mut sources = session.source_names.iter().rev().skip(1);
    let mut out = crate::builtins::stdout_for("caller");
    let line = if let Some(arg) = args.first() {
        let Some(depth) = crate::builtins::integer_operand(arg) else {
            diagnostic!("caller: {arg}: invalid number");
            return 2;
        };
        let Ok(depth) = usize::try_from(depth) else {
            return 1;
        };
        let Some(((name, source), line)) = session
            .function_names
            .iter()
            .rev()
            .skip(1)
            .nth(depth)
            .zip(sources.nth(depth))
            .zip(session.call_lines.iter().rev().nth(depth))
        else {
            return 1;
        };
        writeln!(out, "{line} {name} {source}")
    } else {
        writeln!(
            out,
            "{first} {}",
            sources.next().map_or("NULL", AsRef::as_ref)
        )
    };
    u8::from(line.is_err())
}

pub fn enable(session: &mut Session, mut args: &[String]) -> u8 {
    let (mut disable, mut list, mut all, mut special) = (false, false, false, false);
    while let Some(opt) = crate::builtins::flags::next(&mut args) {
        for c in opt[1..].chars() {
            match c {
                'n' => disable = true,
                'p' => list = true,
                'a' => all = true,
                's' => special = true,
                _ => {
                    diagnostic!("enable: unsupported option -{c}");
                    return 2;
                }
            }
        }
    }
    if list || args.is_empty() {
        let mut names = builtin_names().to_vec();
        names.sort_unstable();
        let mut out = crate::builtins::stdout_for("enable");
        for name in names {
            let off = session.disabled_builtins.contains(name);
            if (!special || SPECIAL.contains(&name))
                && (all || disable == off)
                && writeln!(out, "enable {}{name}", if off { "-n " } else { "" }).is_err()
            {
                return 1;
            }
        }
        return 0;
    }
    let mut status = 0;
    for name in args {
        if !builtin_names().contains(&name.as_str()) {
            diagnostic!("enable: {name}: not a shell builtin");
            status = 1;
        } else if disable {
            session.disabled_builtins.insert(name.clone());
        } else {
            session.disabled_builtins.remove(name);
        }
    }
    status
}

pub fn suspend(session: &Session, mut args: &[String]) -> crate::Flow {
    let force = args.first().is_some_and(|s| s == "-f");
    if force {
        args = &args[1..];
    }
    if args.first().is_some_and(|s| s == "--") {
        args = &args[1..];
    }
    if !args.is_empty() {
        if args[0].starts_with('-') {
            diagnostic!("suspend: expected suspend [-f]");
            return crate::Flow::Continue(2);
        }
        diagnostic!("suspend: too many arguments");
        return crate::execute::discard_arguments(session);
    }
    if !force && (session.login || !session.jobs.monitor) {
        diagnostic!("suspend: cannot suspend this shell");
        return crate::Flow::Continue(1);
    }
    // A nested shell can share a process group with its launcher when job control is off.
    // Signal its own group only when it owns that group.
    let pid = unsafe { libc::getpid() };
    let target = if unsafe { libc::getpgrp() } == pid {
        -pid
    } else {
        pid
    };
    crate::Flow::Continue(u8::from(unsafe { libc::kill(target, libc::SIGSTOP) } != 0))
}

#[inline(never)]
pub fn help(mut args: &[String]) -> u8 {
    let mut mode = ' ';
    while let Some(opt) = crate::builtins::flags::next(&mut args) {
        for c in opt[1..].chars() {
            if !"dms".contains(c) {
                diagnostic!("help: -{c}: invalid option");
                return 2;
            }
            mode = c;
        }
    }
    let mut out = crate::builtins::stdout_for("help");
    static TOPICS: std::sync::OnceLock<Vec<(&str, &str, &str)>> = std::sync::OnceLock::new();
    let topics = TOPICS.get_or_init(|| {
        include_str!("help.txt")
            .lines()
            .map(|row| {
                let (syntax, description) = row.split_once('|').unwrap();
                (syntax.split(' ').next().unwrap(), syntax, description)
            })
            .collect()
    });
    if args.is_empty() {
        for &(_, syntax, _) in topics {
            if writeln!(out, "{syntax}").is_err() {
                return 1;
            }
        }
        return 0;
    }
    let mut any = false;
    for pattern in args {
        let literal = topics.binary_search_by_key(&pattern.as_str(), |&(name, _, _)| name);
        let extended = crate::pattern::extended::Pattern::new(pattern);
        let basic = crate::pattern::Matcher::new(pattern);
        let matches = |name: &str| {
            extended
                .as_ref()
                .map_or_else(|| basic.matches(name), |p| p.accepts(name, false))
        };
        let candidates = match literal {
            Ok(i) => &topics[i..=i],
            Err(_) => topics.as_slice(),
        };
        let exact = literal.is_ok() || candidates.iter().any(|&(name, _, _)| matches(name));
        for &(name, syntax, description) in candidates {
            if literal.is_err() && !(matches(name) || !exact && name.starts_with(pattern)) {
                continue;
            }
            any = true;
            let result = match mode {
                's' => writeln!(out, "{name}: {syntax}"),
                'd' => writeln!(out, "{name} - {description}"),
                'm' => writeln!(
                    out,
                    "NAME\n    {name} - {description}\n\nSYNOPSIS\n    {syntax}\n\nDESCRIPTION\n    {description}"
                ),
                _ => writeln!(out, "{name}: {syntax}\n    {description}"),
            };
            if result.is_err() {
                return 1;
            }
        }
    }
    if !any {
        diagnostic!("help: no help topics match the requested pattern");
    }
    u8::from(!any)
}

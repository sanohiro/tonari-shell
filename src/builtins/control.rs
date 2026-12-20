use crate::{Session, execute::builtin_names};
use std::io::Write;

fn is_special(name: &str) -> bool {
    matches!(
        name,
        ":" | "."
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
            | "source"
            | "times"
            | "trap"
            | "unset"
    )
}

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
        let mut out = crate::builtins::listing_stdout("enable");
        for &name in builtin_names() {
            let off = session.disabled_builtins.contains(name);
            if (!special || is_special(name))
                && (all || disable == off)
                && writeln!(out, "enable {}{name}", if off { "-n " } else { "" }).is_err()
            {
                return 1;
            }
        }
        return u8::from(out.flush().is_err());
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

pub fn suspend(session: &Session, mut args: &[String], stage: bool) -> crate::Flow {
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
        return crate::execute::discard_arguments(session, stage);
    }
    if !force && (session.login || !session.jobs.monitor) {
        diagnostic!("suspend: cannot suspend this shell");
        return crate::Flow::Continue(1);
    }
    // A nested shell can share a process group with its launcher when job control is off.
    // Signal its own group only when it owns that group.
    let pid = unsafe { libc::getpid() };
    let target = if unsafe { crate::sys::getpgrp() } == pid {
        -pid
    } else {
        pid
    };
    crate::Flow::Continue(u8::from(unsafe { libc::kill(target, libc::SIGSTOP) } != 0))
}

const HELP: &str = include_str!("help.txt");
// Each row stores the byte positions of its syntax/description separator and newline.
const HELP_ROWS: [(u16, u16); builtin_names().len()] = {
    let bytes = HELP.as_bytes();
    assert!(bytes.len() <= u16::MAX as usize);
    let mut rows = [(0, 0); builtin_names().len()];
    let (mut row, mut i) = (0, 0);
    while i < bytes.len() {
        match bytes[i] {
            b'|' if rows[row].0 == 0 => rows[row].0 = i as u16,
            b'\n' => {
                assert!(rows[row].0 != 0);
                rows[row].1 = i as u16;
                row += 1;
            }
            _ => {}
        }
        i += 1;
    }
    assert!(row == rows.len());
    rows
};

fn help_row(i: usize) -> (&'static str, &'static str) {
    let start = if i == 0 {
        0
    } else {
        usize::from(HELP_ROWS[i - 1].1) + 1
    };
    let (divider, end) = HELP_ROWS[i];
    (
        &HELP[start..usize::from(divider)],
        &HELP[usize::from(divider) + 1..usize::from(end)],
    )
}

const KEYWORDS: &[(&str, &str, &str)] = &[
    (
        "(( ... ))",
        "(( expression ))",
        "Return success for a nonzero arithmetic value.",
    ),
    (
        "[[ ... ]]",
        "[[ expression ]]",
        "Evaluate a conditional expression.",
    ),
    (
        "case",
        "case WORD in PATTERN) COMMANDS ;; esac",
        "Run the matching branch.",
    ),
    (
        "coproc",
        "coproc [NAME] COMMAND",
        "Start a command with pipes for input and output.",
    ),
    (
        "for",
        "for NAME [in WORDS ... ] ; do COMMANDS; done",
        "Repeat commands for each word.",
    ),
    (
        "for (( ... ))",
        "for (( init; test; step )); do COMMANDS; done",
        "Repeat commands while the test is true.",
    ),
    (
        "function",
        "function NAME { COMMANDS; }",
        "Define a shell function.",
    ),
    (
        "if",
        "if COMMANDS; then COMMANDS; [else COMMANDS;] fi",
        "Choose a branch by exit status.",
    ),
    (
        "select",
        "select NAME [in WORDS ... ]; do COMMANDS; done",
        "Read a choice from a numbered menu.",
    ),
    ("time", "time [-p] PIPELINE", "Report elapsed and CPU time."),
    (
        "until",
        "until COMMANDS; do COMMANDS-2; done",
        "Repeat while the condition fails.",
    ),
    (
        "while",
        "while COMMANDS; do COMMANDS-2; done",
        "Repeat while the condition succeeds.",
    ),
    ("{ ... }", "{ COMMANDS; }", "Group commands in this shell."),
];

#[inline(never)]
pub fn help(mut args: &[String], extglob: bool) -> u8 {
    let (mut short, mut description_only, mut manual) = (false, false, false);
    while let Some(opt) = crate::builtins::flags::next(&mut args) {
        for c in opt[1..].chars() {
            match c {
                'd' => description_only = true,
                'm' => manual = true,
                's' => short = true,
                _ => {
                    diagnostic!("help: -{c}: invalid option");
                    return 2;
                }
            }
        }
    }
    let mode = if description_only {
        'd'
    } else if manual {
        'm'
    } else if short {
        's'
    } else {
        ' '
    };
    let mut out = crate::builtins::listing_stdout("help");
    let names = builtin_names();
    let topics = || {
        names
            .iter()
            .enumerate()
            .map(|(i, &name)| {
                let (syntax, description) = help_row(i);
                (name, syntax, description)
            })
            .chain(KEYWORDS.iter().copied())
    };
    if args.is_empty() {
        for (_, syntax, _) in topics() {
            if writeln!(out, "{}", syntax).is_err() {
                return 1;
            }
        }
        return u8::from(out.flush().is_err());
    }

    let mut show = |(name, syntax, description): (&str, &str, &str)| match mode {
        's' => writeln!(out, "{name}: {syntax}"),
        'd' => writeln!(out, "{name} - {description}"),
        'm' => writeln!(
            out,
            "NAME\n    {name} - {description}\n\nSYNOPSIS\n    {syntax}\n\nDESCRIPTION\n    {description}"
        ),
        _ => writeln!(out, "{name}: {syntax}\n    {description}"),
    };
    let mut any = false;
    for pattern in args {
        let exact = names
            .binary_search(&pattern.as_str())
            .ok()
            .map(|i| {
                let (syntax, description) = help_row(i);
                (names[i], syntax, description)
            })
            .or_else(|| KEYWORDS.iter().copied().find(|t| t.0 == pattern));
        if let Some(topic) = exact {
            if show(topic).is_err() {
                return 1;
            }
            any = true;
            continue;
        }
        if pattern.contains(['*', '?', '[', '\\'])
            || extglob && crate::pattern::extended::has_group(pattern)
        {
            let matcher = crate::pattern::extended::Compiled::new(pattern, extglob);
            let mut matched = false;
            for topic in topics() {
                if matcher.accepts(topic.0) {
                    if show(topic).is_err() {
                        return 1;
                    }
                    matched = true;
                }
            }
            if matched {
                any = true;
                continue;
            }
        }
        for topic in topics().filter(|t| t.0.starts_with(pattern)) {
            if show(topic).is_err() {
                return 1;
            }
            any = true;
        }
    }
    if !any {
        diagnostic!("help: no help topics match the requested pattern");
    }
    u8::from(!any || out.flush().is_err())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn help_topics_follow_the_sorted_builtin_registry() {
        let names = builtin_names();
        assert!(names.windows(2).all(|pair| pair[0] < pair[1]));
        for (i, name) in names.iter().enumerate() {
            assert_eq!(help_row(i).0.split(' ').next(), Some(*name));
        }
    }
}

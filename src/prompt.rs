use std::ffi::CStr;

use crate::Session;

pub fn render(session: &mut Session, secondary: bool, status: u8, editing: bool) -> String {
    let name = if secondary { "PS2" } else { "PS1" };
    let Some(prompt) = session.get(name) else {
        return String::new();
    };
    render_mode(session, prompt, status, editing)
}

pub fn render_text(session: &mut Session, prompt: String, status: u8) -> String {
    render_mode(session, prompt, status, false)
}

fn render_mode(session: &mut Session, mut prompt: String, status: u8, editing: bool) -> String {
    let bytes = prompt.as_bytes();
    let mut escapes = memchr::memchr3_iter(b'\\', b'$', b'`', bytes);
    let first = escapes.next();
    let posix_bang = session.posix && bytes.contains(&b'!');
    if first.is_none() && !posix_bang {
        return prompt;
    }
    // An already-rendered ANSI prompt often contains only Readline width markers.
    // Strip those literal pairs without allocating shell words or expanding anything.
    let marker = |i: usize| bytes[i] == b'\\' && matches!(bytes.get(i + 1), Some(b'[' | b']'));
    if !posix_bang && first.is_some_and(marker) && escapes.all(marker) {
        if editing {
            return prompt.replace(r"\[", "\x01").replace(r"\]", "\x02");
        }
        let mut bracket = false;
        prompt.retain(|c| {
            if bracket {
                bracket = false;
                false
            } else {
                bracket = c == '\\';
                !bracket
            }
        });
        return prompt;
    }
    if session.initial_history.is_some() && (posix_bang || prompt.contains(r"\!")) {
        session.load_initial_history();
    }
    let parse = |session: &Session, expand| {
        crate::parser::prompt_word(&prompt, expand, session.posix, |c, chars, output| match c {
            '[' if editing => output.push('\x01'),
            ']' if editing => output.push('\x02'),
            _ => escape(session, c, chars, output),
        })
    };
    let expand = session.shopt.promptvars || session.posix;
    let mut prompt_status = status;
    parse(session, expand)
        .ok()
        .and_then(|word| crate::eval::expand_case(session, word, &mut prompt_status, false).ok())
        .or_else(|| {
            parse(session, false)
                .ok()
                .and_then(|word| word.as_literal().map(str::to_owned))
        })
        .unwrap_or(prompt)
}

// A directory, host or program name is data. Show its control characters in
// caret form, as GNU Bash does, so that entering a hostile directory cannot
// send terminal commands through the prompt.
fn push_visible(output: &mut String, text: &str) {
    if !text.chars().any(char::is_control) {
        output.push_str(text);
        return;
    }
    for c in text.chars() {
        // Bash leaves a tab as it is.
        if c.is_control() && c != '\t' {
            output.push('^');
            output.push(if c.is_ascii() {
                (c as u8 ^ 64) as char
            } else {
                '?'
            });
        } else {
            output.push(c);
        }
    }
}

fn escape(session: &Session, c: char, chars: &mut std::str::Chars, output: &mut String) {
    use std::fmt::Write;
    match c {
        '[' | ']' => {}
        'e' => output.push('\x1b'),
        'n' => output.push('\n'),
        'r' => output.push('\r'),
        'a' => output.push('\x07'),
        '\\' => output.push('\\'),
        '$' => output.push(if unsafe { libc::geteuid() } == 0 {
            '#'
        } else {
            '$'
        }),
        's' => push_visible(
            output,
            session
                .arg0
                .rsplit('/')
                .next()
                .unwrap_or("tonari")
                .trim_start_matches('-'),
        ),
        'v' => output.push_str(crate::session::BASH_SERIES),
        'V' => output.push_str(crate::session::BASH_RELEASE),
        '!' => {
            let _ = write!(output, "{}", session.history_number());
        }
        '#' => {
            let _ = write!(output, "{}", session.command_number + 1);
        }
        'j' => {
            let _ = write!(output, "{}", session.jobs.count());
        }
        'l' => {
            let mut buf = [0u8; 256];
            if unsafe { libc::ttyname_r(0, buf.as_mut_ptr().cast(), buf.len()) } == 0 {
                let tty = unsafe { CStr::from_ptr(buf.as_ptr().cast()) }.to_string_lossy();
                output.push_str(tty.rsplit('/').next().unwrap_or("tty"));
            } else {
                output.push_str("tty");
            }
        }
        'd' | 't' | 'T' | '@' | 'A' | 'D' => {
            let fmt = match c {
                'd' => "%a %b %d",
                't' => "%H:%M:%S",
                'T' => "%I:%M:%S",
                '@' => "%I:%M %p",
                'A' => "%H:%M",
                _ => {
                    if let Some(rest) = chars.as_str().strip_prefix('{')
                        && let Some((fmt, tail)) = rest.split_once('}')
                    {
                        *chars = tail.chars();
                        if fmt.is_empty() { "%X" } else { fmt }
                    } else {
                        output.push_str("\\D");
                        return;
                    }
                }
            };
            output.push_str(&crate::shell_time::format(session, fmt, unsafe {
                crate::sys::time(std::ptr::null_mut())
            }));
        }
        '0'..='7' => {
            let octet = |first: char, rest: &mut std::str::Chars<'_>| -> Option<u8> {
                let mut probe = rest.clone();
                let mut value = first.to_digit(8)?;
                for _ in 0..2 {
                    let Some(ch) = probe.next() else { break };
                    value = value * 8 + ch.to_digit(8)?;
                }
                *rest = probe;
                Some(value as u8)
            };
            let Some(first) = octet(c, chars) else {
                output.push('\\');
                output.push(c);
                return;
            };
            if first.is_ascii() {
                if first != 0 {
                    output.push(first as char);
                }
            } else {
                let mut bytes = vec![first];
                loop {
                    let mut next = chars.clone();
                    if next.next() != Some('\\') {
                        break;
                    }
                    let Some(byte) = next.next().and_then(|c| octet(c, &mut next)) else {
                        break;
                    };
                    if byte != 0 {
                        bytes.push(byte);
                    }
                    *chars = next;
                }
                output.push_str(&String::from_utf8_lossy(&bytes));
            }
        }
        'u' => {
            if let Some(user) = crate::word::effective_user() {
                push_visible(output, user);
            }
        }
        c @ ('h' | 'H') => {
            if let Some(host) = crate::session::hostname() {
                push_visible(
                    output,
                    if c == 'h' {
                        host.split('.').next().unwrap_or("")
                    } else {
                        host
                    },
                );
            }
        }
        c @ ('w' | 'W') => {
            let path = session
                .scalar_setting("PWD")
                .or_else(|| {
                    session
                        .logical_directory_ref()
                        .ok()?
                        .to_str()
                        .map(std::borrow::Cow::Borrowed)
                })
                .unwrap_or_default();
            let home = session
                .scalar_setting("HOME")
                .filter(|h| !h.is_empty() && h.as_ref() != "/");
            // Trim the directory as stored, then make control characters visible.
            let mut shown = String::new();
            if home.as_ref() == Some(&path) {
                shown.push('~');
            } else if c == 'W' {
                // Bash keeps `/` and `//`, and otherwise prints the text after
                // the last slash, which is empty for a trailing slash.
                shown.push_str(match path.as_ref() {
                    "/" | "//" => &path,
                    _ => path.rsplit('/').next().unwrap_or_default(),
                });
            } else if let Some(rest) = home
                .as_ref()
                .and_then(|h| path.strip_prefix(h.as_ref()))
                .filter(|s| s.starts_with('/'))
            {
                shown.push('~');
                shown.push_str(rest);
            } else {
                shown.push_str(&path);
            }
            if c == 'w'
                && let Some(limit) = session
                    .scalar_setting("PROMPT_DIRTRIM")
                    .and_then(|s| s.parse::<usize>().ok())
                    .filter(|n| *n > 0)
            {
                let pwd = shown.as_str();
                let prefix = if pwd.starts_with("~/") { "~/" } else { "" };
                let path = pwd.strip_prefix("~/").unwrap_or(pwd);
                if let Some((i, _)) = path.rmatch_indices('/').nth(limit - 1)
                    && i > 3
                    && path[..i].chars().take(4).count() == 4
                {
                    let short = format!("{prefix}.../{}", &path[i + 1..]);
                    shown = short;
                }
            }
            push_visible(output, &shown);
        }
        c => {
            output.push('\\');
            output.push(c);
        }
    }
}

// Text and width are measured before adding SGR. Only numeric SGR parameters
// from the environment are sent to the terminal.
use crate::Session;
use crate::complete::{Completion, Kind};

pub(super) struct Styles {
    directory: String,
    command: String,
    file: String,
    marks: bool,
}

pub(super) fn supports_color(session: &Session) -> bool {
    let term = session.scalar_setting("TERM").unwrap_or_default();
    let term = term.trim_start_matches("screen.");
    !(session
        .scalar_setting("NO_COLOR")
        .is_some_and(|s| !s.is_empty())
        || session.scalar_setting("CLICOLOR").as_deref() == Some("0")
        || matches!(term, "" | "dumb" | "xterm-r6" | "vt100" | "vt220")
        || term.ends_with("-mono")
        || term.ends_with("-m")
        || !(term.contains("color")
            || term.ends_with("-direct")
            || matches!(
                term,
                "xterm"
                    | "xterm-kitty"
                    | "screen"
                    | "tmux"
                    | "rxvt"
                    | "rxvt-unicode"
                    | "linux"
                    | "ansi"
                    | "alacritty"
                    | "foot"
                    | "kitty"
                    | "wezterm"
                    | "st"
                    | "konsole"
                    | "cygwin"
                    | "putty"
                    | "vte"
                    | "Eterm"
            )
            || session
                .scalar_setting("COLORTERM")
                .is_some_and(|s| !s.is_empty())))
}

impl Styles {
    pub(super) fn new(session: &Session) -> Self {
        let mut styles = Self {
            directory: String::new(),
            command: String::new(),
            file: String::new(),
            marks: !session.bindings.hide_stats,
        };
        if session.bindings.no_colored_stats || !supports_color(session) {
            return styles;
        }
        let (directory, command) = if cfg!(target_os = "macos") {
            ("\x1b[34m", "\x1b[32m")
        } else {
            ("\x1b[01;34m", "\x1b[01;32m")
        };
        styles.directory = directory.into();
        styles.command = command.into();
        if let Some(value) = session.scalar_setting("LS_COLORS") {
            for part in value.split(':') {
                let Some((key, value)) = part.split_once('=') else {
                    continue;
                };
                let dest = match key {
                    "di" => &mut styles.directory,
                    "ex" => &mut styles.command,
                    "fi" => &mut styles.file,
                    _ => continue,
                };
                if value.bytes().all(|b| b.is_ascii_digit() || b == b';') {
                    *dest = if value.is_empty() || value == "0" {
                        String::new()
                    } else {
                        format!("\x1b[{value}m")
                    };
                }
            }
        } else if let Some(value) = session.scalar_setting("LSCOLORS") {
            for (i, dest) in [(0, &mut styles.directory), (8, &mut styles.command)] {
                if let Some(pair) = value.as_bytes().get(i..i + 2)
                    && pair
                        .iter()
                        .all(|c| matches!(c.to_ascii_lowercase(), b'a'..=b'h' | b'x'))
                {
                    let mut codes = Vec::new();
                    if pair[0].is_ascii_uppercase() {
                        codes.push("1".into());
                    }
                    if pair[1].is_ascii_uppercase() {
                        codes.push("4".into());
                    }
                    for (&letter, base) in pair.iter().zip([30, 40]) {
                        let letter = letter.to_ascii_lowercase();
                        if letter != b'x' {
                            codes.push((base + letter - b'a').to_string());
                        }
                    }
                    *dest = if codes.is_empty() {
                        String::new()
                    } else {
                        format!("\x1b[{}m", codes.join(";"))
                    };
                }
            }
        }
        styles
    }

    pub(super) fn decorated(&self) -> bool {
        self.marks
            || !self.directory.is_empty()
            || !self.command.is_empty()
            || !self.file.is_empty()
    }

    pub(super) fn row<'a>(
        &'a self,
        completion: &'a Completion,
        i: usize,
        kind: impl FnOnce() -> Kind,
    ) -> Row<'a> {
        let name = &completion.choices[i];
        if !self.decorated() {
            return Row::plain(name);
        }
        let (color, suffix) = match kind() {
            Kind::Directory if self.marks => {
                return Row {
                    name: name.strip_suffix('/').unwrap_or(name),
                    color: &self.directory,
                    suffix: "/",
                };
            }
            Kind::Directory => (&*self.directory, ""),
            Kind::Command if matches!(name.as_str(), "." | ":") => (&*self.command, ""),
            Kind::Command => (&*self.command, "*"),
            Kind::File => (&*self.file, ""),
            Kind::Plain => ("", ""),
        };
        Row {
            name,
            color,
            suffix: if self.marks { suffix } else { "" },
        }
    }
}

pub(super) struct Row<'a> {
    pub(super) name: &'a str,
    color: &'a str,
    suffix: &'static str,
}

impl<'a> Row<'a> {
    pub(super) fn width(&self) -> usize {
        use unicode_width::UnicodeWidthStr;
        if self.name.bytes().all(|b| (32..127).contains(&b)) {
            return self.name.len() + self.suffix.len();
        }
        self.name.width()
            + self.suffix.len()
            + self.name.chars().filter(|c| c.is_control()).count() * 2
    }
    pub(super) fn trim_parent(mut self, skip: usize) -> Self {
        self.name = self.name.get(skip..).unwrap_or(self.name);
        self
    }
    pub(super) fn plain(name: &'a str) -> Self {
        Self {
            name,
            color: "",
            suffix: "",
        }
    }

    pub(super) fn draw(&self, out: &mut String, cells: usize, picker: bool) {
        out.push_str(self.color);
        if cells == usize::MAX {
            super::push_visible(out, self.name);
        } else if picker {
            super::picker::compact_label(out, self.name, cells.saturating_sub(self.suffix.len()));
        } else {
            super::picker::label(out, self.name, cells.saturating_sub(self.suffix.len()));
        }
        if cells > 0 {
            out.push_str(self.suffix);
        }
        if !self.color.is_empty() {
            out.push_str("\x1b[0m");
        }
    }
}

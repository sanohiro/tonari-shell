// Keep decoration outside the editable bytes. Scanning an unfinished command
// must never expand a word, run a callback, or read from the filesystem.
use super::{Position, draw_text};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Quote,
    Variable,
    Operator,
    Comment,
    Command,
    Missing,
    Path,
}

impl Style {
    fn sgr(self) -> &'static str {
        match self {
            Self::Quote => "\x1b[33m",
            Self::Variable => "\x1b[36m",
            Self::Operator => "\x1b[35m",
            Self::Comment => "\x1b[90m",
            Self::Command => "\x1b[32m",
            Self::Missing => "\x1b[31m",
            Self::Path => "\x1b[4m",
        }
    }
}

#[derive(Default)]
pub(super) struct Highlight {
    pub(super) enabled: bool,
    pub(super) comments: bool,
    source: String,
    previous: Vec<(Range<usize>, Style)>,
    spans: Vec<(Range<usize>, Style)>,
    command: Option<(String, Style)>,
    path: Option<String>,
}

const LIMIT: usize = 8192;

impl Highlight {
    pub(super) fn prepare(&mut self, text: &str) {
        if !self.enabled || text.len() > LIMIT {
            self.spans.clear();
            self.source.clear();
            return;
        }
        if self.source == text && !text.is_empty() {
            return;
        }
        self.source.clear();
        self.source.push_str(text);
        std::mem::swap(&mut self.previous, &mut self.spans);
        self.spans.clear();
        scan(text, self.comments, &mut self.spans);
        if let Some((word, style)) = &self.command
            && first_word(text) == Some(word)
        {
            let start = text.len() - text.trim_start_matches([' ', '\t']).len();
            self.spans.insert(0, (start..start + word.len(), *style));
        }
        if self.path.as_deref() == Some(text) {
            let raw = text.trim_start_matches([' ', '\t']);
            let start = raw.find([' ', '\t']).unwrap();
            let operand = raw[start..].trim_start_matches([' ', '\t']);
            self.spans
                .push((text.len() - operand.len()..text.len(), Style::Path));
        }
        // Changing SGR in the middle of a grapheme can split the terminal cell.
        if !self.spans.is_empty() && !text.is_ascii() {
            let mut edges = text
                .grapheme_indices(true)
                .map(|(i, _)| i)
                .chain([text.len()])
                .peekable();
            for (range, _) in &mut self.spans {
                for edge in [&mut range.start, &mut range.end] {
                    while edges.peek().is_some_and(|i| i < edge) {
                        edges.next();
                    }
                    *edge = *edges.peek().unwrap();
                }
            }
        }
    }

    pub(super) fn can_append(&mut self, text: &str, start: usize) -> bool {
        if !self.enabled || start > LIMIT {
            return true;
        }
        let same = self.source == text[..start];
        self.prepare(text);
        // Appending a name to '$' changes an already displayed cell. Repaint
        // whenever the token styles before the insertion point have changed.
        same && text.len() <= LIMIT
            && self
                .previous
                .iter()
                .map(|(r, s)| (r.start, r.end, s))
                .eq(self
                    .spans
                    .iter()
                    .take_while(|(r, _)| r.start < start)
                    .map(|(r, s)| (r.start, r.end.min(start), s)))
    }

    pub(super) fn draw(
        &self,
        text: &str,
        view: Range<usize>,
        width: usize,
        out: &mut String,
        pos: &mut Position,
    ) {
        let mut offset = view.start;
        for (range, style) in &self.spans {
            if range.start >= view.end {
                break;
            }
            let start = range.start.max(view.start);
            let end = range.end.min(view.end);
            if start >= end {
                continue;
            }
            draw_text(&text[offset..start], width, out, pos);
            out.push_str(style.sgr());
            draw_text(&text[start..end], width, out, pos);
            out.push_str("\x1b[0m");
            offset = end;
        }
        draw_text(&text[offset..view.end], width, out, pos);
    }

    pub(super) fn verify(
        &mut self,
        text: &str,
        session: &crate::Session,
        waiting: &impl Fn() -> bool,
    ) -> bool {
        if !self.enabled || text.len() > LIMIT {
            return false;
        }
        let Some(word) = first_word(text) else {
            return false;
        };
        let mut changed = false;
        if self.command.as_ref().is_none_or(|(prior, _)| prior != word) && !waiting() {
            let known = crate::completion_spec::KEYWORDS.contains(&word)
                || session.functions.contains_key(word)
                || session.reads_aliases() && session.aliases.get(word).is_some()
                || crate::execute::builtin_names().contains(&word)
                    && !session.disabled_builtins.contains(word);
            let found = if known {
                Some(true)
            } else if word.contains('/') {
                let path = word.to_owned();
                check_path(waiting, move || crate::execute::executable(path.as_ref()))
            } else {
                super::history_hint::verify_literal(word, Some(word), session, waiting)
            };
            if let Some(found) = found {
                self.command = Some((
                    word.into(),
                    if found {
                        Style::Command
                    } else {
                        Style::Missing
                    },
                ));
                changed = true;
            }
        }
        let line = text.trim_start_matches([' ', '\t']);
        if self.path.as_deref() != Some(text)
            && !waiting()
            && let Some((file, directory)) = session
                .passive_lookup(|| crate::complete::inline::required_path(line, session))
                .flatten()
            && line.strip_prefix(word).is_some_and(|s| {
                s.trim_start_matches([' ', '\t'])
                    .chars()
                    .all(|c| c.is_alphanumeric() || "/._-+".contains(c))
            })
            && check_path(waiting, move || {
                file.metadata().is_ok_and(|m| !directory || m.is_dir())
            }) == Some(true)
        {
            self.path = Some(text.into());
            changed = true;
        }
        if changed {
            self.source.clear();
        }
        changed
    }
}

fn check_path(
    waiting: &impl Fn() -> bool,
    test: impl FnOnce() -> bool + Send + 'static,
) -> Option<bool> {
    thread_local! { static WORKER: super::probe::Worker = Default::default(); }
    WORKER.with(|w| {
        w.run(
            std::time::Instant::now() + std::time::Duration::from_millis(20),
            waiting,
            move |_| Some(test()),
        )
    })
}

// Only diagnose an unquoted command after a word separator. Other command
// positions and computed names still receive lexical highlighting.
fn first_word(text: &str) -> Option<&str> {
    let (word, _) = text
        .trim_start_matches([' ', '\t'])
        .split_once([' ', '\t', '\n'])?;
    (!word.is_empty()
        && word
            .chars()
            .all(|c| c.is_alphanumeric() || "/._+-".contains(c)))
    .then_some(word)
}

fn scan(text: &str, comments: bool, spans: &mut Vec<(Range<usize>, Style)>) {
    let b = text.as_bytes();
    let mut quote = 0;
    let mut stack = Vec::new();
    let mut boundary = true;
    let mut heredoc = false;
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = b[i];
        i += 1;
        let next = b.get(i).copied();
        let quoted = quote != 0;
        let mut style = quoted.then_some(Style::Quote);
        let mut next_boundary = false;
        if stack.last().is_some_and(|&(close, _)| close == c) && !quoted {
            quote = stack.pop().unwrap().1;
            style = Some(Style::Operator);
        } else if c == b'\\' && quote != b'\'' {
            if next.is_some() {
                i += text[i..].chars().next().unwrap().len_utf8();
            }
            style = Some(Style::Quote);
        } else if quoted && (c == quote || quote == 1 && c == b'\'') {
            quote = 0;
        } else if !quoted && matches!(c, b'\'' | b'"') {
            quote = c;
            style = Some(Style::Quote);
        } else if !quoted && c == b'$' && next == Some(b'\'') {
            quote = 1; // ANSI-C quoted string
            i += 1;
            style = Some(Style::Quote);
        } else if quote != b'\'' && quote != 1 && c == b'$' {
            match next {
                Some(b'(' | b'{') => {
                    let open = next.unwrap();
                    i += 1;
                    if open == b'{' {
                        let n = crate::word::name_chars_len(&text[i..]);
                        if n != 0 && b.get(i + n) == Some(&b'}') {
                            i += n + 1;
                            spans.push((start..i, Style::Variable));
                            boundary = false;
                            continue;
                        }
                        i += n;
                    }
                    stack.push((if open == b'(' { b')' } else { b'}' }, quote));
                    quote = 0;
                    next_boundary = open == b'(';
                    style = Some(Style::Variable);
                }
                Some(v) if v.is_ascii_alphabetic() || v == b'_' => {
                    i += 1;
                    while b
                        .get(i)
                        .is_some_and(|v| v.is_ascii_alphanumeric() || *v == b'_')
                    {
                        i += 1;
                    }
                    style = Some(Style::Variable);
                }
                Some(b'0'..=b'9' | b'@' | b'*' | b'#' | b'?' | b'-' | b'$' | b'!') => {
                    i += 1;
                    style = Some(Style::Variable);
                }
                _ => {}
            }
        } else if quote != b'\'' && quote != 1 && c == b'`' {
            stack.push((b'`', quote));
            quote = 0;
            next_boundary = true;
            style = Some(Style::Operator);
        } else if !quoted
            && c == b'#'
            && comments
            && boundary
            && stack.last().is_none_or(|&(close, _)| close != b'}')
        {
            i = text[i..].find('\n').map_or(b.len(), |n| i + n);
            style = Some(Style::Comment);
        } else if !quoted && b"|&;()<>".contains(&c) {
            if c == b'(' {
                stack.push((b')', 0));
            }
            if c == b'<' && next == Some(b'<') {
                let here_string = b.get(i + 1) == Some(&b'<');
                heredoc |= !here_string;
                i += if here_string { 2 } else { 1 };
            }
            next_boundary = true;
            style = Some(Style::Operator);
        } else if !quoted && matches!(c, b' ' | b'\t' | b'\n') {
            if c == b'\n' && heredoc {
                break;
            }
            next_boundary = true;
        }
        if !c.is_ascii() {
            i = start + text[start..].chars().next().unwrap().len_utf8();
        }
        if let Some(style) = style {
            if let Some((prior, prior_style)) = spans.last_mut()
                && *prior_style == style
                && prior.end == start
            {
                prior.end = i;
            } else {
                spans.push((start..i, style));
            }
        }
        boundary = next_boundary;
    }
}

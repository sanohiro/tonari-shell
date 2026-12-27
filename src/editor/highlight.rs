// Keep decoration outside the editable bytes. Scanning an unfinished command
// must never expand a word, run a callback, or read from the filesystem.
use super::{Position, draw_text, paint_boundary};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Style {
    Quote,
    Variable,
    Operator,
    Comment,
    Command,
    Missing,
    Selection,
    Path,
}

impl Style {
    fn sgr(self) -> &'static str {
        match self {
            Self::Quote => "\x1b[0;33m",
            Self::Variable => "\x1b[0;36m",
            Self::Operator => "\x1b[0;35m",
            Self::Comment => "\x1b[0;90m",
            Self::Command => "\x1b[0;32m",
            Self::Missing => "\x1b[0;31m",
            Self::Selection => "\x1b[0;4;36m",
            Self::Path => "\x1b[0;4m",
        }
    }
}

#[derive(Default, Clone)]
pub(super) struct Highlight {
    pub(super) command_prompt: bool,
    shift_cells: bool,
    pub(super) enabled: bool,
    pub(super) comments: bool,
    source: String,
    previous: Vec<(Range<usize>, Style)>,
    word_tail: Option<Style>,
    spans: Vec<(Range<usize>, Style)>,
    command: Option<(String, Style)>,
    path: Option<(String, Vec<Range<usize>>)>,
}

const LIMIT: usize = 8192;

impl Highlight {
    pub(super) fn refresh(&mut self, session: &crate::Session) {
        self.shift_cells = session.passive_lookup(|| {
            matches!(
                session.scalar_setting("TERM").as_deref(),
                Some(
                    "xterm"
                        | "xterm-256color"
                        | "screen"
                        | "screen-256color"
                        | "tmux"
                        | "tmux-256color"
                )
            )
        }) == Some(true);
        self.enabled = self.command_prompt
            && session.passive_lookup(|| {
                super::listing::supports_color(session)
                    && session.scalar_setting("TONARI_SYNTAX_HIGHLIGHT").as_deref() != Some("0")
            }) == Some(true);
        self.comments = session.shopt.interactive_comments;
        self.command = None;
        self.path = None;
        self.source.clear();
        self.spans.clear();
    }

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
        self.word_tail = scan(text, self.comments, &mut self.spans);
        if let Some((word, style)) = &self.command
            && first_word(text) == Some(word)
            && (*style != Style::Missing || text.trim_start().len() > word.len())
        {
            let start = text.len() - text.trim_start_matches([' ', '\t']).len();
            self.spans.insert(0, (start..start + word.len(), *style));
        }
        if let Some((line, paths)) = &self.path {
            for range in paths {
                if line.get(range.clone()) == text.get(range.clone())
                    && line[..range.end] == text[..range.end]
                    && text[range.end..]
                        .chars()
                        .next()
                        .is_none_or(|c| " \t\n;|&<>".contains(c))
                {
                    self.spans
                        .retain(|(span, _)| span.end <= range.start || span.start >= range.end);
                    let at = self
                        .spans
                        .partition_point(|(span, _)| span.end <= range.start);
                    self.spans.insert(at, (range.clone(), Style::Path));
                }
            }
        }
        // Changing SGR in the middle of a grapheme can split the terminal cell.
        if !self.spans.is_empty() && !text.is_ascii() {
            let mut aligned = 0;
            for (range, _) in &mut self.spans {
                for edge in [&mut range.start, &mut range.end] {
                    if *edge > aligned {
                        aligned = paint_boundary(text, *edge);
                    }
                    *edge = aligned;
                }
            }
        }
    }

    // The preview lives for one frame. Never let its spans enter the
    // incremental paint cache for the real draft.
    pub(super) fn preview(&mut self, text: &str, range: Range<usize>) {
        self.prepare(text);
        if self.enabled && text.len() <= LIMIT && !range.is_empty() {
            let start = paint_boundary(text, range.start);
            let end = paint_boundary(text, range.end);
            self.spans.retain(|(r, _)| r.end <= start || r.start >= end);
            let i = self.spans.partition_point(|(r, _)| r.end <= start);
            self.spans.insert(i, (start..end, Style::Selection));
        }
    }
    pub(super) fn clear_preview(&mut self) {
        self.source.clear();
        self.spans.clear();
    }

    pub(super) fn can_append(&mut self, text: &str, start: usize) -> bool {
        if !self.enabled || start > LIMIT {
            return true;
        }
        let same = self.source == text[..start];
        let suffix = &text[start..];
        if same
            && self.path.as_ref().is_none_or(|(line, _)| line != text)
            && text.len() <= LIMIT
            && (start == 0 && self.spans.is_empty() && self.word_tail.is_none()
                || self.simple_tail(start))
            && (suffix
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'_')
                || suffix == "\n" && self.word_tail.is_none())
            && self
                .command
                .as_ref()
                .is_none_or(|(word, _)| word != text.trim_start_matches([' ', '\t']))
        {
            self.source.push_str(suffix);
            if let Some(style) = self.word_tail {
                if let Some((last, role)) = self.spans.last_mut()
                    && *role == style
                    && last.end == start
                {
                    last.end = text.len();
                } else {
                    self.spans.push((start..text.len(), style));
                }
            }
            return true;
        }
        self.prepare(text);
        same && text.len() <= LIMIT && self.same_prefix(start)
    }

    // A simple ASCII continuation cannot change the spelling to its left.
    // Semantic styles apply to the entire word and must be looked up again.
    fn simple_tail(&self, end: usize) -> bool {
        end != 0
            && self.source.as_bytes()[end - 1].is_ascii_alphanumeric()
            && self.spans.last().is_none_or(|(range, role)| {
                range.end != self.source.len()
                    || !matches!(role, Style::Command | Style::Missing | Style::Path)
            })
    }

    pub(super) fn can_erase(&mut self, text: &str) -> bool {
        if !self.enabled || text.len() > LIMIT {
            return true;
        }
        let end = text.len();
        let same = self.source.len() == end + 1 && self.source.starts_with(text);
        if same
            && self.simple_tail(end)
            && self.source.as_bytes()[end].is_ascii_alphanumeric()
            && self
                .command
                .as_ref()
                .is_none_or(|(word, _)| word != text.trim_start_matches([' ', '\t']))
            && self.path.as_ref().is_none_or(|(line, _)| line != text)
        {
            self.source.truncate(end);
            if let Some((range, _)) = self.spans.last_mut() {
                range.end = range.end.min(end);
                if range.start == range.end {
                    self.spans.pop();
                }
            }
            return true;
        }
        self.prepare(text);
        same && self.same_prefix(end)
    }

    // Moving a styled cell could retain the wrong attributes after an edit.
    pub(super) fn can_shift(&self, start: usize) -> bool {
        self.shift_cells
            && (!self.enabled
                || [&self.previous, &self.spans]
                    .iter()
                    .all(|spans| spans.last().is_none_or(|(r, _)| r.end <= start)))
    }

    pub(super) fn can_edit(&mut self, text: &str, start: usize, cursor: usize) -> bool {
        if !self.enabled {
            return true;
        }
        let old_end = if start == cursor { start + 1 } else { start };
        if text.len() > LIMIT
            || self.source.get(..start) != text.get(..start)
            || self.source.get(old_end..) != text.get(cursor..)
        {
            return false;
        }
        self.prepare(text);
        self.same_prefix(start)
    }

    fn same_prefix(&self, end: usize) -> bool {
        fn prefix(
            spans: &[(Range<usize>, Style)],
            end: usize,
        ) -> impl Iterator<Item = (usize, usize, Style)> + '_ {
            spans
                .iter()
                .take_while(move |(r, _)| r.start < end)
                .map(move |(r, s)| (r.start, r.end.min(end), *s))
        }
        prefix(&self.previous, end).eq(prefix(&self.spans, end))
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
        let mut active = None;
        let first = self
            .spans
            .partition_point(|(range, _)| range.end <= view.start);
        for (range, style) in &self.spans[first..] {
            if range.start >= view.end {
                break;
            }
            let start = range.start.max(view.start);
            let end = range.end.min(view.end);
            if start >= end {
                continue;
            }
            if offset < start {
                if active.take().is_some() {
                    out.push_str("\x1b[39;24m");
                }
                draw_text(&text[offset..start], width, out, pos);
            }
            if active != Some(*style) {
                out.push_str(style.sgr());
                active = Some(*style);
            }
            draw_text(&text[start..end], width, out, pos);
            offset = end;
        }
        if active.is_some() {
            out.push_str("\x1b[39;24m");
        }
        draw_text(&text[offset..view.end], width, out, pos);
    }

    fn known(word: &str, session: &crate::Session) -> bool {
        crate::completion_spec::KEYWORDS.contains(&word)
            || session.functions.contains_key(word)
            || session.reads_aliases() && session.aliases.get(word).is_some()
            || crate::execute::builtin_names().contains(&word)
                && !session.disabled_builtins.contains(word)
    }

    // A full redraw can include names resolved entirely in memory. Leave
    // filesystem probes until after the first frame, as for incremental edits.
    pub(super) fn prime_command(&mut self, text: &str, session: &crate::Session) {
        if self.enabled
            && text.len() <= LIMIT
            && let Some(word) = first_word(text)
            && self.command.as_ref().is_none_or(|(prior, _)| prior != word)
            && Self::known(word, session)
        {
            self.command = Some((word.into(), Style::Command));
            self.source.clear();
        }
    }

    fn update_paths(&mut self, text: &str, paths: Vec<Range<usize>>) -> bool {
        // Compare with the underlines actually painted. A cached
        // operand can have the same offsets but different spelling.
        let changed = self.source != text
            || self
                .spans
                .iter()
                .filter_map(|(range, style)| (*style == Style::Path).then_some(range))
                .ne(paths.iter());
        self.path = Some((text.into(), paths));
        changed
    }

    pub(super) fn verify(
        &mut self,
        text: &str,
        session: &crate::Session,
        has_hint: bool,
        waiting: &dyn Fn() -> bool,
    ) -> bool {
        if !self.enabled || text.len() > LIMIT {
            return false;
        }
        let Some(word) = first_word(text) else {
            return false;
        };
        let mut changed = false;
        if self.command.as_ref().is_none_or(|(prior, _)| prior != word) && !waiting() {
            let found = if Self::known(word, session) {
                Some(true)
            } else if session.shopt.autocd {
                // A directory can be a command. Leave ambiguous names neutral.
                None
            } else if has_hint && text.trim_start() == word && super::input::poll_readable(0, 1) {
                // While the user types through a suggestion, let the next
                // key cancel this speculative PATH lookup before spawning.
                return false;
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
                // A missing name stays neutral until the first word ends.
                changed = found || text.trim_start().len() > word.len();
            }
        }
        let line = text.trim_start_matches([' ', '\t']);
        if crate::complete::inline::checks_operands(word)
            && self.path.as_ref().is_none_or(|(line, _)| line != text)
            && !waiting()
            && let Some(operands) =
                session.passive_lookup(|| crate::complete::inline::operands(line, session))
            && !operands.is_empty()
        {
            let offset = text.len() - line.len();
            if let Some(paths) = super::probe::Worker::Highlight.run(
                std::time::Instant::now() + std::time::Duration::from_millis(20),
                waiting,
                move |stop| {
                    let mut found = Vec::new();
                    for (range, file, directory) in operands {
                        if stop() {
                            return None;
                        }
                        if file.metadata().is_ok_and(|m| !directory || m.is_dir()) {
                            found.push(offset + range.start..offset + range.end)
                        }
                    }
                    Some(found)
                },
            ) {
                changed |= self.update_paths(text, paths);
            }
        }
        if changed {
            self.source.clear();
        }
        changed
    }
}

fn check_path(
    waiting: &dyn Fn() -> bool,
    test: impl FnOnce() -> bool + Send + 'static,
) -> Option<bool> {
    super::probe::Worker::Highlight.run(
        std::time::Instant::now() + std::time::Duration::from_millis(20),
        waiting,
        move |_| Some(test()),
    )
}

// Only diagnose a simple, literal first command. Other command
// positions and computed names still receive lexical highlighting.
fn first_word(text: &str) -> Option<&str> {
    let text = text.trim_start_matches([' ', '\t']);
    let word = text.split([' ', '\t', '\n', '|', ';', '&']).next()?;
    (!word.is_empty()
        && word
            .chars()
            .all(|c| c.is_alphanumeric() || "/._+-:".contains(c)))
    .then_some(word)
}

fn scan(text: &str, comments: bool, spans: &mut Vec<(Range<usize>, Style)>) -> Option<Style> {
    let b = text.as_bytes();
    let mut quote = 0;
    let mut stack = Vec::new();
    let mut boundary = true;
    let mut heredocs = Vec::new();
    let mut subjects = crate::complete::CaseSubjects::default();
    // Start of this simple command and whether its command word is known.
    let mut segment = (0, false);
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = b[i];
        i += 1;
        let next = b.get(i).copied();
        let quoted = quote != 0;
        let mut style = quoted.then_some(Style::Quote);
        let mut next_boundary = false;
        if stack.last().is_some_and(|&(close, _, _, _, _)| close == c) && !quoted {
            let (_, outer, starts_word, _, parent) = stack.pop().unwrap();
            segment = parent;
            quote = outer;
            next_boundary = starts_word;
            style = Some(if c == b'}' {
                Style::Variable
            } else {
                Style::Operator
            });
        } else if c == b'\\' && quote != b'\'' {
            if let Some(after) = next {
                next_boundary = after == b'\n' && boundary;
                i += text[i..].chars().next().unwrap().len_utf8();
            }
            style = Some(Style::Quote);
        } else if quoted && (quote != 1 && c == quote || quote == 1 && c == b'\'') {
            quote = 0;
        } else if !quoted && matches!(c, b'\'' | b'"') {
            quote = c;
            style = Some(Style::Quote);
            // Inside ordinary single quotes even backslashes are literal.
            if c == b'\'' {
                if let Some(close) = memchr::memchr(b'\'', &b[i..]) {
                    i += close + 1;
                    quote = 0;
                } else {
                    i = b.len();
                }
            }
        } else if !quoted
            && boundary
            && !stack.is_empty()
            && c == b'c'
            && !segment.1
            && subjects.header(text, start)
            && {
                let prefix = &text[segment.0..start + 4];
                // A keyword still needs its subject and branches. A complete
                // command ending here has already consumed "case" as a word,
                // including after assignments, time options and coproc names.
                let argument = crate::parser::parse(prefix).is_ok();
                if argument {
                    segment.1 = true;
                }
                !argument
            }
        {
            return None;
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
                    let arithmetic = open == b'(' && b.get(i) == Some(&b'(');
                    stack.push((
                        if open == b'(' { b')' } else { b'}' },
                        quote,
                        false,
                        arithmetic,
                        segment,
                    ));
                    segment = (i, false);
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
            stack.push((b'`', quote, false, false, segment));
            segment = (i, false);
            quote = 0;
            next_boundary = true;
            style = Some(Style::Operator);
        } else if !quoted
            && c == b'#'
            && comments
            && boundary
            && stack
                .last()
                .is_none_or(|&(close, _, _, arithmetic, _)| close != b'}' && !arithmetic)
        {
            i = text[i..].find('\n').map_or(b.len(), |n| i + n);
            style = Some(Style::Comment);
        } else if !quoted
            && b"|&;()<>".contains(&c)
            && stack
                .last()
                .is_none_or(|&(close, _, _, _, _)| close != b'}')
        {
            if c == b'(' {
                let arithmetic = next == Some(b'(') || stack.last().is_some_and(|s| s.3);
                let group = !arithmetic
                    && (boundary || start == 0)
                    && !b[..start].ends_with(b"<")
                    && !b[..start].ends_with(b">");
                stack.push((b')', 0, group, arithmetic, segment));
                segment = (i, false);
            }
            if matches!(c, b';' | b'|' | b'&') {
                segment = (i, false);
            }
            if c == b'<' && next == Some(b'<') {
                let here_string = b.get(i + 1) == Some(&b'<');
                i += if here_string { 2 } else { 1 };
                if !here_string && !stack.last().is_some_and(|s| s.3) {
                    let strip = b.get(i) == Some(&b'-');
                    i += usize::from(strip);
                    let tail = text[i..].trim_start_matches([' ', '\t']);
                    if let Some((doc, size)) =
                        crate::parser::DraftHereDoc::parse(tail, strip, comments)
                    {
                        heredocs.push((stack.len(), Some(doc)));
                        spans.push((start..i, Style::Operator));
                        let label = text.len() - tail.len();
                        i = label + size;
                        spans.push((label..i, Style::Quote));
                        if i == b.len() {
                            return Some(Style::Quote);
                        }
                        boundary = false;
                        continue;
                    }
                    heredocs.push((stack.len(), None));
                }
            }
            next_boundary = true;
            style = Some(Style::Operator);
        } else if !quoted && matches!(c, b' ' | b'\t' | b'\n') {
            if c == b'\n' {
                segment = (i, false);
            }
            if c == b'\n'
                && let Some(first) = heredocs.iter().position(|(level, _)| *level >= stack.len())
            {
                for (level, doc) in heredocs.drain(first..) {
                    if level != stack.len() {
                        return None;
                    }
                    i += doc?.skip_body(&text[i..])?;
                }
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
        if i == b.len() {
            let token = &b[start..i];
            if style == Some(Style::Comment)
                || style == Some(Style::Variable)
                    && (token.get(1).is_some_and(|&c| crate::word::is_name_start(c))
                        || token.starts_with(b"${")
                            && token.last().is_some_and(u8::is_ascii_alphanumeric))
            {
                return style;
            }
        }
        boundary = next_boundary;
    }
    (quote != 0).then_some(Style::Quote)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enabled() -> Highlight {
        Highlight {
            enabled: true,
            comments: true,
            ..Default::default()
        }
    }

    #[test]
    fn only_repaint_changed_underlines() {
        let mut h = enabled();
        let file_span = || std::iter::once(4..8).collect();
        h.path = Some(("cat file".into(), file_span()));
        h.prepare("cat file x");
        assert!(!h.update_paths("cat file x", file_span()));
        // Same offsets, new spelling. The old underline was not painted.
        h.prepare("cat next x");
        assert!(h.update_paths("cat next x", file_span()));
        h.source.clear();
        h.prepare("cat next x");
        assert!(h.update_paths("cat next x", vec![]));
    }

    #[test]
    fn case_pattern_after_then_does_not_close_the_substitution() {
        let mut h = enabled();
        let text = r#"echo "$(if true; then case 'x x' in x) printf 'Hi';; esac; fi)""#;
        h.prepare(text);
        assert!(
            h.spans
                .iter()
                .all(|(r, _)| r.end <= text.find("case").unwrap())
        );
        for line in [
            r#": "$(time -p case x in x) printf FOO;; esac)""#,
            r#": "$(coproc WHO case x in x) printf FOO;; esac)""#,
        ] {
            h.prepare(line);
            assert!(
                h.spans
                    .iter()
                    .all(|(r, _)| r.end <= line.find("case").unwrap())
            );
        }
        for text in [
            r#"echo "$(printf %s case "$HOME")""#,
            r#"echo "$(X=1 printf %s case x in "$HOME")""#,
            r#"echo "$(time -p printf %s case x in "$HOME")""#,
        ] {
            h.prepare(text);
            assert!(
                h.spans
                    .iter()
                    .any(|(r, role)| *role == Style::Variable && &text[r.clone()] == "$HOME")
            );
        }
    }

    #[test]
    fn incremental_typing_and_rubout_match_a_fresh_paint() {
        let mut cached = enabled();
        let mut fresh = enabled();
        for input in [
            r#"echo 'one | two' "$v/$xyz" $other3"#,
            "echo '$abc' a\\bc $a$1abc ${foo}x ${bar:-abc}",
            "echo a#word # abcdef",
            "echo (word)\nnext",
            "cat <<'EOF'\n$here\nEOF\necho $variable",
            "cat <<EOF_END\n$here\nEOF_END",
            "echo 日本語 $var",
        ] {
            let mut line = String::new();
            cached.prepare("");
            for ch in input.chars() {
                let old = line.len();
                line.push(ch);
                cached.can_append(&line, old);
                cached.prepare(&line);
                fresh.source.clear();
                fresh.prepare(&line);
                assert!(cached.spans == fresh.spans, "append {line:?}");
            }
            while line.pop().is_some() {
                cached.can_erase(&line);
                cached.prepare(&line);
                fresh.source.clear();
                fresh.prepare(&line);
                assert!(cached.spans == fresh.spans, "erase {line:?}");
            }
        }
    }
}

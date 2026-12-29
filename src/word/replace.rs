use super::modifier::ReplaceMode;

fn write_replacement(out: &mut String, template: &str, matched: &str, expand_amp: bool) {
    if !expand_amp {
        out.push_str(template);
        return;
    }
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\' && matches!(chars.peek(), Some('\\' | '&')) {
            out.push(chars.next().unwrap());
        } else if c == '&' {
            out.push_str(matched);
        } else {
            out.push(c);
        }
    }
}

fn literal_replacement<'a>(
    template: &'a str,
    needle: &str,
    amp: bool,
) -> std::borrow::Cow<'a, str> {
    if amp && template.contains(['\\', '&']) {
        let mut rendered = String::new();
        write_replacement(&mut rendered, template, needle, true);
        rendered.into()
    } else {
        template.into()
    }
}

pub(super) fn literal(
    text: &str,
    needle: &str,
    template: &str,
    mode: ReplaceMode,
    amp: bool,
) -> String {
    let mut out = String::new();
    if literal_into(&mut out, text, needle, template, mode, amp) {
        trim_string(out)
    } else {
        text.to_owned()
    }
}

// Find the first match and retain the searcher for later elements and hits.
fn literal_index<'a>(
    text: &str,
    needle: &'a str,
    mode: ReplaceMode,
    finder: &mut Option<memchr::memmem::Finder<'a>>,
) -> Option<usize> {
    use ReplaceMode::*;
    if needle.len() > text.len() {
        return None;
    }
    match mode {
        Prefix => text.starts_with(needle).then_some(0),
        Suffix => text.strip_suffix(needle).map(str::len),
        First | All if needle.is_empty() => None,
        First | All => finder
            .get_or_insert_with(|| memchr::memmem::Finder::new(needle))
            .find(text.as_bytes()),
    }
}

// Write into a reusable assignment buffer. On a miss or an identity
// replacement the caller can keep an owned subject without copying it.
pub(crate) fn literal_into(
    out: &mut String,
    text: &str,
    needle: &str,
    template: &str,
    mode: ReplaceMode,
    amp: bool,
) -> bool {
    let mut finder = None;
    let Some(index) = literal_index(text, needle, mode, &mut finder) else {
        return false;
    };
    // Expanding each & can multiply the pattern and template lengths.
    let replacement = literal_replacement(template, needle, amp);
    let replacement = replacement.as_ref();
    if needle == replacement {
        return false;
    }
    let all = if mode == ReplaceMode::All {
        finder.as_ref()
    } else {
        None
    };
    write_literal(out, text, index, needle, replacement, all);
    true
}

// A single expansion applies the same literal to every array element.
// Render the template only after a hit: repeated & can produce a large result.
pub(super) fn literal_mapper<'a>(
    needle: &'a str,
    template: &'a str,
    mode: ReplaceMode,
    amp: bool,
) -> impl FnMut(String) -> String + 'a {
    let mut finder = None;
    let mut rendered = None;
    let identity = amp && template == "&";
    move |mut text| {
        if identity {
            return trim_string(text);
        }
        let Some(index) = literal_index(&text, needle, mode, &mut finder) else {
            return trim_string(text);
        };
        let replacement =
            rendered.get_or_insert_with(|| literal_replacement(template, needle, amp));
        if needle == replacement.as_ref() {
            return trim_string(text);
        }
        let end = index + needle.len();
        // Reuse the element when there is no room for another match.
        if mode != ReplaceMode::All || text.len() - end < needle.len() {
            text.replace_range(index..end, replacement);
        } else {
            let mut out = String::new();
            write_literal(&mut out, &text, index, needle, replacement, finder.as_ref());
            text = out;
        }
        trim_string(text)
    }
}

// Passing the two bytes by value lets LLVM vectorize the map.
#[inline(never)]
fn append_ascii_replacement(out: &mut String, text: &str, from: u8, to: u8) {
    assert!(from.is_ascii() && to.is_ascii());
    out.reserve(text.len());
    // SAFETY: Neither byte can be part of a multibyte character. The
    // infallible map appends a complete UTF-8 string to the reserved space.
    unsafe { out.as_mut_vec() }.extend(text.bytes().map(|b| if b == from { to } else { b }));
}

fn write_literal(
    out: &mut String,
    text: &str,
    index: usize,
    needle: &str,
    replacement: &str,
    all: Option<&memchr::memmem::Finder<'_>>,
) {
    if all.is_some()
        && let ([from], [to]) = (needle.as_bytes(), replacement.as_bytes())
    {
        out.reserve(text.len());
        out.push_str(&text[..index]);
        append_ascii_replacement(out, &text[index..], *from, *to);
        return;
    }
    // Deleting repeated matches can leave a tiny result in a long-lived variable.
    if all.is_none() || replacement.len() >= needle.len() {
        out.reserve(text.len() - needle.len() + replacement.len());
    }
    out.push_str(&text[..index]);
    out.push_str(replacement);
    let mut end = index + needle.len();
    if let Some(finder) = all {
        let mut adjacent = 1;
        while end < text.len() {
            let rest = &text[end..];
            if rest.starts_with(needle) {
                adjacent += 1;
            } else if let Some(next) = finder.find(rest.as_bytes()) {
                out.push_str(&rest[..next]);
                end += next;
                adjacent = 1;
            } else {
                break;
            }
            out.push_str(replacement);
            end += needle.len();
            // Append short runs directly. Once four adjacent matches are confirmed,
            // double the run by comparing its input and copying its rendered output.
            if adjacent == 4 {
                let run_start = end - needle.len() * adjacent;
                let output_start = out.len() - replacement.len() * adjacent;
                let bytes = text.as_bytes();
                while bytes[end..].starts_with(&bytes[run_start..end]) {
                    out.extend_from_within(output_start..);
                    end += end - run_start;
                }
                adjacent = 0;
            }
        }
    }
    out.push_str(&text[end..]);
}

fn trim_string(mut text: String) -> String {
    if text.capacity() > 8192 && text.len() < text.capacity() / 4 {
        text.shrink_to_fit();
    }
    text
}

// Stream one folded scalar at a time. The failure links reuse overlapping
// prefixes without allocating a folded copy or an offset map for the subject.
fn folded_starts(
    text: &str,
    needle: &str,
    locale: crate::session::CharacterLocale,
    mut emit: impl FnMut(usize, usize) -> bool,
) {
    // Skip entire matches. Pay for preprocessing only after failed probes.
    let lower = |c| crate::pattern::lower_char(c, locale);
    let first = needle.chars().next().unwrap();
    let folded_first = lower(first);
    let mut offset = 0;
    let mut misses = 0;
    while misses < 4 {
        let Some(i) = text[offset..].find(|c| c == first || lower(c) == folded_first) else {
            return;
        };
        offset += i;
        if let Some(n) = crate::pattern::folded_prefix(&text[offset..], needle, locale) {
            if emit(offset, n) {
                return;
            }
            offset += n;
        } else {
            misses += 1;
            offset += text[offset..].chars().next().unwrap().len_utf8();
        }
    }
    let text = &text[offset..];
    // Each remaining scalar can match at most four pattern bytes. Avoid
    // building tables for a long pattern against many tiny array values.
    if needle.len() > text.len().saturating_mul(4) {
        return;
    }
    let pattern: Vec<_> = needle.chars().map(lower).collect();
    let links = crate::pattern::kmp_links(&pattern);
    let mut n = 0;
    for (at, c) in text.char_indices() {
        n = crate::pattern::kmp_step(&pattern, &links, n, &lower(c));
        if n == pattern.len() {
            // Folded and original UTF-8 widths can differ. Only walk back
            // over completed, non-overlapping matches.
            let start = text[..at + c.len_utf8()]
                .char_indices()
                .nth_back(n - 1)
                .unwrap()
                .0;
            if emit(offset + start, at + c.len_utf8() - start) {
                return;
            }
            n = 0;
        }
    }
}

pub(crate) fn substitute(
    text: String,
    compiled: &crate::pattern::ParameterPattern<'_>,
    template: &str,
    mode: ReplaceMode,
    expand_amp: bool,
) -> String {
    substitution_mapper(compiled, template, mode, expand_amp)(text)
}

pub(super) fn substitution_mapper<'a>(
    compiled: &'a crate::pattern::ParameterPattern<'_>,
    template: &'a str,
    mode: ReplaceMode,
    expand_amp: bool,
) -> impl Fn(String) -> String + 'a {
    let expand_amp = expand_amp && template.contains(['\\', '&']);
    let identity = expand_amp && template == "&";
    let pattern = compiled.text;
    let trailing = !identity && crate::pattern::trailing_escape(pattern);
    // ParameterPattern has already compiled every folded glob and extglob.
    // The remaining literal and its encoding are shared by all the fields.
    let literal = compiled
        .fold
        .filter(|_| !identity && !trailing && !pattern.is_empty() && compiled.group.is_none())
        .map(|locale| {
            let needle = crate::pattern::unescape(pattern);
            let ascii = needle.is_ascii();
            (locale, needle, ascii)
        });
    move |text| {
        if identity {
            return trim_string(text);
        }
        let folded = literal
            .as_ref()
            .map(|(locale, needle, ascii)| (*locale, needle.as_ref(), *ascii));
        trim_string(substitute_inner(
            text, compiled, template, mode, expand_amp, trailing, folded,
        ))
    }
}

fn substitute_inner(
    mut text: String,
    compiled: &crate::pattern::ParameterPattern<'_>,
    template: &str,
    mode: ReplaceMode,
    expand_amp: bool,
    trailing: bool,
    folded: Option<(crate::session::CharacterLocale, &str, bool)>,
) -> String {
    let pattern = compiled.text;
    let fold = compiled.fold;
    let extglob = compiled.extended;
    use ReplaceMode::*;
    if trailing {
        if mode == Suffix
            && !pattern[..pattern.len() - 1].bytes().all(|c| c == b'?')
            && let Some(cut) = crate::pattern::trim_boundary(&text, compiled, false, true)
        {
            let suffix = text.split_off(cut);
            write_replacement(&mut text, template, &suffix, expand_amp);
        }
        return text;
    }
    if pattern == "?" {
        if mode == All {
            if template.is_empty() {
                return String::new();
            }
            if !expand_amp {
                return template.repeat(text.chars().count());
            }
            let mut out = String::with_capacity(text.len());
            for (i, c) in text.char_indices() {
                write_replacement(&mut out, template, &text[i..i + c.len_utf8()], expand_amp);
            }
            return out;
        }
        let mut chars = text.char_indices();
        let selected = if mode == Suffix {
            chars.next_back()
        } else {
            chars.next()
        };
        if let Some((i, c)) = selected {
            let range = i..i + c.len_utf8();
            if expand_amp {
                let mut rendered = String::new();
                write_replacement(&mut rendered, template, &text[range.clone()], true);
                text.replace_range(range, &rendered);
            } else {
                text.replace_range(range, template);
            }
        }
        return text;
    }
    // A single bracket expression consumes one character. Avoid trying every
    // possible suffix when deleting matching characters from a string.
    if mode == All
        && fold.is_none()
        && let Some(body) = pattern.strip_prefix('[')
        && body.ends_with(']')
        && crate::pattern::bracket_end(body) == Some(body.len() - 1)
        && !body.contains("[.")
        && !body.contains("[=")
    {
        let matcher = compiled.basic();
        let mut bytes = [0; 4];
        let mut accepts = crate::pattern::cache_character_filter(text.len() >= 256, |c| {
            matcher.matches(c.encode_utf8(&mut bytes))
        });
        if template.is_empty() {
            text.retain(|c| !accepts(c));
            return text;
        }
        let mut out = String::with_capacity(text.len());
        for (i, c) in text.char_indices() {
            let value = &text[i..i + c.len_utf8()];
            if accepts(c) {
                write_replacement(&mut out, template, value, expand_amp);
            } else {
                out.push(c);
            }
        }
        return out;
    }
    if let Some((locale, needle, ascii)) = folded {
        if mode == Suffix {
            if let Some(prefix) = crate::pattern::strip_folded_suffix(&text, needle, locale) {
                let cut = prefix.len();
                let replacement = literal_replacement(template, &text[cut..], expand_amp);
                let replacement = replacement.into_owned();
                text.replace_range(cut.., &replacement);
            }
            return text;
        }
        let mut out = String::new();
        let mut copied = 0;
        let mut emit = |start, width: Option<usize>| {
            if start < copied {
                return false;
            }
            let Some(n) =
                width.or_else(|| crate::pattern::folded_prefix(&text[start..], needle, locale))
            else {
                return false;
            };
            out.push_str(&text[copied..start]);
            copied = start + n;
            write_replacement(&mut out, template, &text[start..copied], expand_amp);
            mode != All
        };
        let mut replace_at = |start| emit(start, None);
        if mode == Prefix {
            replace_at(0);
        } else if locale != crate::session::CharacterLocale::Turkic && text.is_ascii() && ascii {
            if needle.len() > text.len() {
                return text;
            }
            let first = needle.as_bytes()[0];
            let mut starts = memchr::memchr2_iter(
                first.to_ascii_lowercase(),
                first.to_ascii_uppercase(),
                text.as_bytes(),
            );
            if needle.len() <= 32 {
                starts.any(&mut replace_at);
            } else if !starts.by_ref().take(4).any(&mut replace_at) && starts.next().is_some() {
                // Fold only after repeated candidate starts. Search from zero
                // to preserve non-overlap. emit skips consumed matches.
                let lower = text.to_ascii_lowercase();
                let pattern = needle.to_ascii_lowercase();
                memchr::memmem::find_iter(lower.as_bytes(), pattern.as_bytes())
                    .any(&mut replace_at);
            }
        } else if let Some(first) = needle.chars().next()
            && first.len_utf8() == needle.len()
        {
            // A folded scalar may have a different UTF-8 width. Emit the
            // original span directly, including for ampersand expansion.
            let folded = crate::pattern::lower_char(first, locale);
            for (at, c) in text.char_indices() {
                if (c == first || crate::pattern::lower_char(c, locale) == folded)
                    && emit(at, Some(c.len_utf8()))
                {
                    break;
                }
            }
        } else if needle.len() <= 32 {
            text.char_indices().any(|(start, _)| replace_at(start));
        } else {
            folded_starts(&text, needle, locale, |start, n| emit(start, Some(n)));
        }
        if copied == 0 {
            return text;
        }
        out.push_str(&text[copied..]);
        return out;
    }
    let group = compiled.group.as_ref();
    if group.is_none() && !crate::pattern::has_magic(pattern, false) {
        let literal = crate::pattern::unescape(pattern);
        let needle = literal.as_ref();
        if mode == All {
            let mut out = String::new();
            return if literal_into(&mut out, &text, needle, template, mode, expand_amp) {
                out
            } else {
                text
            };
        }
        let first = match mode {
            First if !needle.is_empty() => text.find(needle),
            Prefix => text.starts_with(needle).then_some(0),
            Suffix => text.strip_suffix(needle).map(str::len),
            _ => None,
        };
        if let Some(index) = first {
            let replacement = literal_replacement(template, needle, expand_amp);
            text.replace_range(index..index + needle.len(), &replacement);
        }
        return text;
    }
    if pattern == "*" {
        let mut out = String::new();
        write_replacement(&mut out, template, &text, expand_amp);
        return out;
    }
    let mut copied = 0;
    let mut i = 0;
    let escaped_end = pattern.bytes().rev().take_while(|&b| b == b'\\').count() % 2 != 0;
    let basic = group.is_none().then(|| compiled.basic());
    let width = basic.as_ref().and_then(|_| compiled.width());
    // At an anchored edge only the scalar and byte cuts can match.
    // Avoid indexing the entire value or retrying every shorter suffix.
    if width.is_some() && matches!(mode, Prefix | Suffix) {
        if let Some(cut) = crate::pattern::trim_boundary(&text, compiled, mode == Prefix, true) {
            let range = if mode == Prefix {
                0..cut
            } else {
                cut..text.len()
            };
            let replacement = literal_replacement(template, &text[range.clone()], expand_amp);
            text.replace_range(range, &replacement);
        }
        return text;
    }
    let max_width = width.as_ref().map(|f| f.width);
    let ascii = width.as_ref().filter(|_| text.is_ascii());
    if ascii.is_none()
        && let Some((_, literal)) = width.and_then(|f| f.literal_span(pattern))
        && !literal.is_empty()
        && memchr::memmem::find(text.as_bytes(), literal).is_none()
    {
        return text;
    }
    let mut out = String::new();
    if let Some(fixed) = ascii
        && matches!(mode, First | All)
    {
        let width = fixed.width;
        debug_assert_ne!(width, 0);
        // Search the literal once per unconsumed region. Starting the
        // search at its offset leaves room for the leading question marks.
        let literal = fixed
            .literal_span(pattern)
            .filter(|(_, span)| !span.is_empty() && !text.contains('\0'))
            .map(|(offset, span)| (offset, memchr::memmem::Finder::new(span)));
        while i + width <= text.len() {
            if let Some((offset, finder)) = &literal {
                let Some(delta) = finder.find(&text.as_bytes()[i + offset..]) else {
                    break;
                };
                i += delta;
                if i + width > text.len() {
                    break;
                }
            } else if !fixed.matches_ascii(pattern, &text[i..i + width], basic.as_ref().unwrap()) {
                i += 1;
                continue;
            }
            out.push_str(&text[copied..i]);
            write_replacement(&mut out, template, &text[i..i + width], expand_amp);
            i += width;
            copied = i;
            if mode == First {
                break;
            }
        }
        if copied == 0 {
            return text;
        }
        out.push_str(&text[copied..]);
        return out;
    }
    // A deterministic edge needs no table of every possible start.
    // Keep the shell's empty-input rules in the general path below.
    if let Some(group) = group
        && !text.is_empty()
    {
        let edge = if mode == Suffix {
            group
                .repeated_suffix(&text, true)
                .map(|start| start.map(|i| i..text.len()))
        } else {
            group
                .repeated_prefix(&text, true)
                .map(|end| end.map(|i| 0..i))
        };
        match edge {
            Some(Some(range)) if mode != All || range.end == text.len() => {
                let replacement = literal_replacement(template, &text[range.clone()], expand_amp);
                text.replace_range(range, &replacement);
                return text;
            }
            Some(None) if matches!(mode, Prefix | Suffix) => return text,
            _ => {}
        }
    }
    if let Some(ends) =
        crate::pattern::extended::spans::match_ends(compiled, &text, mode == Suffix, true)
    {
        if ends.is_empty() {
            return text;
        }
        // Offsets inside a multibyte character are marked as misses.
        while i < text.len() {
            let end = ends[i];
            if end != crate::pattern::extended::spans::MISS {
                out.push_str(&text[copied..i]);
                write_replacement(&mut out, template, &text[i..end], expand_amp);
                copied = end;
                if mode != All {
                    break;
                }
                i = end.max(i + 1);
            } else {
                if mode == Prefix {
                    break;
                }
                i += 1;
            }
        }
        if copied == 0 && out.is_empty() {
            // Nullable tail matches have additional shell-specific rules.
            if mode != Suffix || ends[text.len()] == crate::pattern::extended::spans::MISS {
                return text;
            }
        } else {
            out.push_str(&text[copied..]);
            return out;
        }
        i = 0;
    }
    let offsets = (!text.is_ascii()).then(|| {
        text.char_indices()
            .map(|(i, _)| i)
            .chain(std::iter::once(text.len()))
            .collect::<Vec<_>>()
    });
    let boundaries = offsets.as_ref().map_or(text.len() + 1, Vec::len);
    let at = |n: usize| offsets.as_ref().map_or(n, |pos| pos[n]);
    let index_of = |byte: usize| {
        offsets
            .as_ref()
            .map_or(byte, |pos| pos.partition_point(|&i| i < byte))
    };
    let starts = (max_width.is_none() && group.is_none() && !escaped_end && mode != Suffix)
        .then(|| compiled.starts());
    let accepts = |candidate: &str| {
        if let Some(width) = ascii {
            return width.matches_ascii(pattern, candidate, basic.as_ref().unwrap());
        }
        group.as_ref().map_or_else(
            || basic.as_ref().unwrap().matches(candidate),
            |g| g.accepts(candidate, false),
        )
    };
    if mode == Suffix
        && let Some(width) = max_width
    {
        i = boundaries.saturating_sub(width + 1);
    }
    while i + 1 < boundaries {
        let start = at(i);
        let end = if mode == Suffix {
            accepts(&text[start..]).then_some(boundaries - 1)
        } else if let Some(end) = group.and_then(|g| g.run_prefix(&text[start..], true)) {
            end.map(|length| index_of(start + length))
        } else if let Some(fixed) = width {
            // Like trimming, a fixed pattern can end only at its scalar
            // boundary or (in a byte locale) its byte boundary.
            let last = i + fixed.scalars;
            if last < boundaries && accepts(&text[start..at(last)]) {
                Some(last)
            } else if let Some(positions) = &offsets {
                let byte = start + fixed.width;
                (positions.get(last) != Some(&byte) && text.get(start..byte).is_some_and(accepts))
                    .then(|| index_of(byte))
            } else {
                None
            }
        } else if starts
            .as_ref()
            .is_none_or(|matcher| matcher.matches(&text[start..]))
        {
            (i..boundaries)
                .rev()
                .find(|&j| accepts(&text[start..at(j)]))
        } else {
            None
        };
        if let Some(j) = end {
            out.push_str(&text[copied..start]);
            write_replacement(&mut out, template, &text[start..at(j)], expand_amp);
            copied = at(j);
            i = if i == j { i + 1 } else { j };
            if mode != All {
                break;
            }
        } else {
            if mode == Prefix
                || mode != Suffix && group.is_some_and(|g| g.starts_with_independent_star())
            {
                break;
            }
            i += 1;
        }
    }
    if copied == 0 && out.is_empty() {
        let insert_at_end = if mode == Suffix && accepts("") {
            let anchored = format!("*{pattern}");
            match fold {
                Some(locale) => {
                    crate::pattern::extended::insensitive_match(&text, &anchored, extglob, locale)
                }
                None if extglob => crate::pattern::extended::matches(&text, &anchored),
                None => crate::pattern::matches(&text, &anchored),
            }
        } else {
            text.is_empty() && pattern.starts_with('*') && accepts("")
        };
        if insert_at_end {
            write_replacement(&mut text, template, "", expand_amp);
        }
        return text;
    }
    out.push_str(&text[copied..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn byte_replacement_reuses_the_assignment_buffer() {
        let text = format!("{}-a", "雪".repeat(32768));
        let mut out = String::with_capacity(text.len());
        let start = out.as_ptr();
        for _ in 0..2 {
            out.clear();
            assert!(literal_into(
                &mut out,
                &text,
                "-",
                "_",
                ReplaceMode::All,
                false
            ));
            assert_eq!(out.as_ptr(), start);
            assert_eq!(out.strip_suffix("_a"), text.strip_suffix("-a"));
        }
    }

    #[test]
    fn shrinking_large_text_releases_excess_capacity() {
        let big = "a".repeat(256 * 1024);
        let q = crate::pattern::ParameterPattern::new("?", false, None);
        let cleared = substitute(big.clone(), &q, "", ReplaceMode::All, false);
        assert!(cleared.is_empty());
        assert!(cleared.capacity() <= 8192);

        let bracket = crate::pattern::ParameterPattern::new("[a-z]", false, None);
        let retained = substitute(big.clone(), &bracket, "", ReplaceMode::All, false);
        assert!(retained.is_empty());
        assert!(retained.capacity() <= 8192);

        let lit = literal(&big, "a", "", ReplaceMode::All, false);
        assert!(lit.is_empty());
        assert!(lit.capacity() <= 8192);
    }
}

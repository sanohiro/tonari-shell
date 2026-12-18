// Bash enables extended glob operators on the pattern side of [[ == ]].
//
// Evaluate each alternative as a set of reachable character boundaries.
// Empty alternatives and nested repetition can reach the same boundary more
// than once. Each repetition visits a reachable boundary only once.
pub(crate) mod spans;

use super::{Matcher, bracket};

#[derive(Debug)]
enum Atom {
    Text(Box<str>),
    FoldedText(Box<str>, super::CharacterLocale),
    CharacterClass(bracket::CharacterClass),
    Any,
    Star,
    Class(Matcher<Box<str>>, std::cell::Cell<(u128, u128)>),
    Choice(Vec<Box<str>>),
    Group(u8, Vec<Vec<Atom>>),
}

fn sequence(source: &mut &str, depth: usize, extended: bool, pathname: bool) -> Option<Vec<Atom>> {
    let mut atoms = Vec::new();
    let mut literal_parens = 0usize;
    let last_close = std::cell::OnceCell::new();
    while !source.is_empty() {
        let rest = *source;
        let bytes = rest.as_bytes();
        if depth != 0 && (bytes[0] == b'(' || literal_parens > 0 && matches!(bytes[0], b')' | b'|'))
        {
            if bytes[0] == b'(' {
                literal_parens += 1;
            }
            if bytes[0] == b')' {
                literal_parens -= 1;
            }
            atoms.push(Atom::Text(rest[..1].into()));
            *source = &rest[1..];
            continue;
        }
        if depth != 0 && matches!(bytes[0], b'|' | b')') {
            break;
        }
        if extended
            && matches!(bytes[0], b'@' | b'!' | b'?' | b'*' | b'+')
            && bytes.get(1) == Some(&b'(')
        {
            *source = &rest[2..];
            if depth >= 64
                || depth >= 8 && depth.is_multiple_of(8) && crate::stack_budget_exceeded()
            {
                return None;
            }
            let mut alternatives = Vec::new();
            let closed = loop {
                let Some(sequence) = sequence(source, depth + 1, extended, pathname) else {
                    break false;
                };
                alternatives.push(sequence);
                let Some(&sep) = source.as_bytes().first() else {
                    break false;
                };
                *source = &source[1..];
                if sep == b')' {
                    break true;
                }
            };
            if !closed {
                atoms.push(Atom::Text(rest.into()));
                *source = "";
                break;
            }
            if !pathname
                && matches!(bytes[0], b'*' | b'+' | b'@')
                && let [only] = alternatives.as_mut_slice()
                && let [Atom::Group(inner, _)] = only.as_slice()
                && (bytes[0] == b'@' || matches!(*inner, b'*' | b'+'))
            {
                let Atom::Group(inner, options) = only.pop().unwrap() else {
                    unreachable!()
                };
                let outer = bytes[0];
                let kind = if outer == b'@' {
                    inner
                } else if inner == b'*' || outer == b'*' {
                    b'*'
                } else {
                    b'+'
                };
                atoms.push(Atom::Group(kind, options));
                continue;
            }
            if bytes[0] == b'@'
                && alternatives
                    .iter()
                    .all(|seq| matches!(seq.as_slice(), [Atom::Text(_)]))
            {
                let choices = alternatives
                    .into_iter()
                    .map(|mut seq| {
                        let Atom::Text(text) = seq.pop().unwrap() else {
                            unreachable!()
                        };
                        text
                    })
                    .collect();
                atoms.push(Atom::Choice(choices));
            } else {
                atoms.push(Atom::Group(bytes[0], alternatives));
            }
            continue;
        }
        let class = &bytes[1..];
        if bytes[0] == b'['
            && last_close
                .get_or_init(|| memchr::memrchr(b']', bytes).map(|i| bytes.len() - i))
                .is_some_and(|distance| distance <= class.len())
            && let Some(end) = bracket::class_end(class)
            && !(pathname && class[..=end].contains(&b'/'))
        {
            let len = end + 2;
            atoms.push(Atom::Class(
                Matcher::new(rest[..len].into()),
                Default::default(),
            ));
            *source = &rest[len..];
            continue;
        }
        let (atom, count) = match bytes[0] {
            b'?' => (Atom::Any, 1),
            b'*' => (Atom::Star, 1),
            b'[' if depth != 0 => return None,
            // An unfinished escape after a wildcard has no matching alternative.
            b'\\' if bytes.len() == 1 && matches!(atoms.last(), Some(Atom::Star)) => {
                (Atom::Choice(Vec::new()), 1)
            }
            b'\\' if bytes.len() > 1 => {
                let end = 1 + rest[1..].chars().next()?.len_utf8();
                (Atom::Text(rest[1..end].into()), end)
            }
            _ => {
                let end = rest
                    .char_indices()
                    .skip(1)
                    .find(|&(i, c)| {
                        matches!(c, '*' | '?' | '[' | '\\')
                            || depth != 0 && matches!(c, '(' | ')' | '|')
                            || matches!(c, '@' | '+' | '!') && rest[i + 1..].starts_with('(')
                    })
                    .map_or(rest.len(), |(i, _)| i);
                (Atom::Text(rest[..end].into()), end)
            }
        };
        atoms.push(atom);
        *source = &rest[count..];
    }
    Some(atoms)
}

fn prepare_classes_and_case(atoms: &mut [Atom], fold: Option<super::CharacterLocale>) {
    for atom in atoms {
        match atom {
            Atom::Text(text) if let Some(locale) = fold => {
                *atom = Atom::FoldedText(std::mem::take(text), locale)
            }
            Atom::Choice(choices) if let Some(locale) = fold => {
                let alternatives = std::mem::take(choices)
                    .into_iter()
                    .map(|s| vec![Atom::FoldedText(s, locale)])
                    .collect();
                *atom = Atom::Group(b'@', alternatives);
            }
            Atom::Group(_, alternatives) => {
                for branch in alternatives {
                    prepare_classes_and_case(branch, fold);
                }
            }
            Atom::Class(class, _) if !class.source().is_empty() => {
                *atom = Atom::CharacterClass(bracket::CharacterClass::new(class.source(), fold))
            }
            _ => {}
        }
    }
}

fn one_character<const PATHNAME: bool>(atom: &Atom, value: &str, pos: usize) -> Option<usize> {
    one_character_in_range(
        atom,
        value,
        pos,
        !super::glob_locale::collated_ranges(),
        PATHNAME,
    )
}

fn one_character_in_range(
    atom: &Atom,
    value: &str,
    pos: usize,
    cache_ascii: bool,
    pathname: bool,
) -> Option<usize> {
    let c = value[pos..].chars().next()?;
    if pathname && c == '/' {
        return None;
    }
    let end = pos + c.len_utf8();
    if let Atom::CharacterClass(class) = atom {
        return class.accepts(c).then_some(end);
    }
    if let Atom::Class(class, cache) = atom {
        let (known, matched) = cache.get();
        let local_class = matches!(class, Matcher::Bracket(b, _) if b.needs_locale);
        let bit = if c.is_ascii() && cache_ascii && !local_class {
            1u128 << (c as u32)
        } else {
            0
        };
        if known & bit != 0 {
            return (matched & bit != 0).then_some(end);
        }
        let mut buffer = [0u8; 5];
        let bytes = c.encode_utf8(&mut buffer[..4]).as_bytes();
        let length = bytes.len();
        let name = std::ffi::CStr::from_bytes_with_nul(&buffer[..=length]).ok()?;
        let accepted = class.accepts(name.to_bytes(), false, Some(name));
        if bit != 0 {
            cache.set((known | bit, if accepted { matched | bit } else { matched }));
        }
        if !accepted {
            return None;
        }
    }
    Some(end)
}

// Different paths through nested repetitions revisit the same branch and
// starting offset. Keep results for one match only and bound their total size.
#[derive(Default)]
struct Search {
    pathname: bool,
    truncated: bool,
    ends: foldhash::HashMap<(usize, usize), Vec<usize>>,
    units: usize,
}

fn match_text(search: &mut Search, value: &str, pos: usize, text: &str) -> Option<usize> {
    if value[pos..].starts_with(text) {
        Some(pos + text.len())
    } else {
        if !search.truncated && pos + text.len() > value.len() && text.starts_with(&value[pos..]) {
            search.truncated = true;
        }
        None
    }
}

fn subsumed_by_earliest_start(mut atoms: &[Atom]) -> bool {
    // Outside pathname matching, consuming the same number of '?' units
    // preserves the order of starts. The following star spans every later one.
    while let [Atom::Any, rest @ ..] = atoms {
        atoms = rest;
    }
    match atoms {
        [Atom::Star, rest @ ..] => !matches!(rest.first(), Some(Atom::Group(b'!', _))),
        [Atom::Group(b'@', alternatives), ..] => {
            !alternatives.is_empty()
                && alternatives
                    .iter()
                    .all(|seq| subsumed_by_earliest_start(seq))
        }
        _ => false,
    }
}

// Repetition from several starting offsets is one reachability problem. A
// boundary can be both an original start and the result of a nonempty path.
fn repeat_ends(
    search: &mut Search,
    options: &[Vec<Atom>],
    value: &str,
    starts: &[usize],
    period: bool,
    empty: bool,
    out: &mut Vec<usize>,
) {
    // A deterministic run reaches each boundary once, already in order.
    if let [start] = starts
        && let Some(run) = deterministic_run(options, true)
    {
        let mut pos = *start;
        if empty {
            out.push(pos);
        }
        let cache_ascii = !super::glob_locale::collated_ranges();
        loop {
            let next = match run {
                Run::Character(_) if period && pos == 0 => None,
                Run::Character(_) => {
                    search.truncated |= pos == value.len();
                    run.advance(value, pos, cache_ascii, search.pathname)
                }
                Run::Literals(branches) => branches.iter().find_map(|seq| {
                    let Atom::Text(text) = &seq[0] else {
                        unreachable!()
                    };
                    match_text(search, value, pos, text)
                }),
            };
            let Some(end) = next else { return };
            out.push(end);
            pos = end;
        }
    }
    let mut visited = vec![0u8; value.len() - starts[0] + 1];
    let mut frontier = starts.to_vec();
    let mut next_frontier = Vec::new();
    let first = starts[0];
    for &i in starts {
        visited[i - first] = if empty { 3 } else { 1 };
    }
    let mut first_wave = true;
    while !frontier.is_empty() {
        next_frontier.clear();
        let mut reach = |end: usize| {
            let entry = &mut visited[end - first];
            if *entry == 0 {
                next_frontier.push(end);
            }
            *entry = 3;
        };
        for branch in options {
            if !first_wave && !search.pathname && !period && subsumed_by_earliest_start(branch) {
                continue;
            }
            match branch.as_slice() {
                [] => frontier.iter().copied().for_each(&mut reach),
                [Atom::Text(text)] => {
                    for &i in &frontier {
                        if let Some(end) = match_text(search, value, i, text) {
                            reach(end);
                        }
                    }
                }
                [Atom::FoldedText(text, locale)] => {
                    for &i in &frontier {
                        if let Some(n) = super::folded_prefix(&value[i..], text, *locale) {
                            reach(i + n);
                        } else {
                            search.truncated = true;
                        }
                    }
                }
                [Atom::Choice(words)] => {
                    for &i in &frontier {
                        for text in words {
                            if let Some(end) = match_text(search, value, i, text) {
                                reach(end);
                            }
                        }
                    }
                }
                [a @ (Atom::Any | Atom::Class(..) | Atom::CharacterClass(_))] => {
                    let cache_ascii = !super::glob_locale::collated_ranges();
                    for &i in &frontier {
                        if i == value.len() {
                            search.truncated = true;
                        } else if (!period || i != 0)
                            && let Some(end) =
                                one_character_in_range(a, value, i, cache_ascii, search.pathname)
                        {
                            reach(end);
                        }
                    }
                }
                _ if frontier.len() == 1 => {
                    let i = frontier[0];
                    let key = (branch.as_ptr() as usize, i);
                    if let Some(ends) = search.ends.get(&key) {
                        ends.iter().copied().for_each(&mut reach);
                        continue;
                    }
                    let ends = endings_from(search, branch, value, &frontier, period);
                    ends.iter().copied().for_each(&mut reach);
                    if search.units + ends.len() < 64 * 1024 {
                        search.units += ends.len() + 1;
                        search.ends.insert(key, ends);
                    }
                }
                _ => {
                    let ends = endings_from(search, branch, value, &frontier, period);
                    ends.iter().copied().for_each(&mut reach);
                }
            }
        }
        if next_frontier.len() > 1 {
            next_frontier.sort_unstable();
        }
        std::mem::swap(&mut frontier, &mut next_frontier);
        first_wave = false;
    }
    out.extend(
        visited
            .into_iter()
            .enumerate()
            .filter_map(|(i, state)| (state == 3).then_some(first + i)),
    );
}

fn endings<const PATHNAME: bool>(
    atoms: &[Atom],
    value: &str,
    start: usize,
    period: bool,
) -> Vec<usize> {
    let mut search = Search {
        pathname: PATHNAME,
        truncated: true,
        ..Default::default()
    };
    endings_from(&mut search, atoms, value, &[start], period)
}

fn endings_from(
    search: &mut Search,
    atoms: &[Atom],
    value: &str,
    starts: &[usize],
    period: bool,
) -> Vec<usize> {
    let mut points = starts.to_vec();
    let mut next = Vec::new();
    for (i, atom) in atoms.iter().enumerate() {
        next.clear();
        let mut holes: Option<Vec<usize>> = None;
        for &pos in &points {
            if period
                && pos == 0
                && matches!(
                    atom,
                    Atom::Any
                        | Atom::Class(..)
                        | Atom::CharacterClass(_)
                        | Atom::Star
                        | Atom::Group(b'!', _)
                )
            {
                continue;
            }
            match atom {
                Atom::Text(text) => {
                    if let Some(end) = match_text(search, value, pos, text) {
                        next.push(end);
                    }
                }
                Atom::FoldedText(text, locale) => {
                    if let Some(length) = super::folded_prefix(&value[pos..], text, *locale) {
                        next.push(pos + length);
                    } else {
                        search.truncated = true;
                    }
                }
                Atom::Choice(choices) => {
                    for text in choices {
                        if let Some(end) = match_text(search, value, pos, text) {
                            next.push(end);
                        }
                    }
                }
                Atom::Any | Atom::Class(..) | Atom::CharacterClass(_) => {
                    if pos == value.len() {
                        search.truncated = true;
                    } else if let Some(end) = one_character_in_range(
                        atom,
                        value,
                        pos,
                        !super::glob_locale::collated_ranges(),
                        search.pathname,
                    ) {
                        next.push(end);
                    }
                }
                Atom::Star => {
                    search.truncated = true;
                    if search.pathname
                        && atoms.get(i + 1).is_some()
                        && let Some(slash) = value[pos..].find('/')
                    {
                        next.extend(value[pos..pos + slash].char_indices().map(|(i, _)| pos + i));
                        next.push(pos + slash);
                        continue;
                    }
                    next.extend(value[pos..].char_indices().map(|(i, _)| pos + i));
                    // GNU Bash gives a trailing empty input its own result for
                    // a following negation; nullable @/+ groups and choices can
                    // still match empty input after a star consumes the subject.
                    match atoms.get(i + 1) {
                        Some(Atom::Group(b'!', _)) => {
                            if points.last() == Some(&value.len()) {
                                next.push(value.len());
                            }
                        }
                        _ => next.push(value.len()),
                    }
                    // points is sorted, so all later starting positions are covered.
                    break;
                }
                Atom::Group(op, alternatives) => {
                    if *op == b'!' {
                        search.truncated = true;
                        // The first start reaches every boundary except its
                        // excluded ends. Later starts need only fill those holes.
                        if holes
                            .as_ref()
                            .is_some_and(|v| v.last().is_none_or(|&end| end < pos))
                        {
                            break;
                        }
                        let mut excluded = Vec::new();
                        for seq in alternatives {
                            excluded.extend(endings_from(search, seq, value, &[pos], period));
                        }
                        excluded.sort_unstable();
                        if let Some(missing) = &mut holes {
                            missing.retain(|&end| {
                                let keep = end < pos || excluded.binary_search(&end).is_ok();
                                if !keep {
                                    next.push(end);
                                }
                                keep
                            });
                        } else {
                            next.extend(
                                value[pos..]
                                    .char_indices()
                                    .map(|(i, _)| pos + i)
                                    .chain(std::iter::once(value.len()))
                                    .filter(|i| excluded.binary_search(i).is_err()),
                            );
                            excluded.dedup();
                            holes = Some(excluded);
                        }
                    } else if matches!(op, b'+' | b'*') {
                        repeat_ends(
                            search,
                            alternatives,
                            value,
                            &points,
                            period,
                            *op == b'*',
                            &mut next,
                        );
                        break;
                    } else {
                        if *op == b'?' {
                            next.extend_from_slice(&points);
                        }
                        let mut covered: Option<usize> = None;
                        for seq in alternatives {
                            if !search.pathname
                                && !period
                                && let Some((Atom::Star, head)) = seq.split_last()
                            {
                                let until = covered.unwrap_or(value.len() + 1);
                                let limit = points.partition_point(|&p| p < until);
                                if limit == 0 {
                                    continue;
                                }
                                let from = if head.is_empty() {
                                    points[0]
                                } else {
                                    let Some(&min_end) =
                                        endings_from(search, head, value, &points[..limit], period)
                                            .first()
                                    else {
                                        continue;
                                    };
                                    min_end
                                };
                                if from < until {
                                    search.truncated = true;
                                    next.extend(
                                        value[from..]
                                            .char_indices()
                                            .map(|(i, _)| from + i)
                                            .chain(std::iter::once(value.len()))
                                            .take_while(|&i| i < until),
                                    );
                                    covered = Some(from);
                                }
                                continue;
                            }
                            match seq.as_slice() {
                                [] => next.extend_from_slice(&points),
                                [Atom::Text(text)] => {
                                    for &pos in &points {
                                        if let Some(end) = match_text(search, value, pos, text) {
                                            next.push(end);
                                        }
                                    }
                                }
                                _ => {
                                    next.extend(endings_from(search, seq, value, &points, period));
                                }
                            }
                            if next.len() > 2 * (value.len() + 1) {
                                next.sort_unstable();
                                next.dedup();
                            }
                        }
                        break;
                    }
                }
            }
        }
        if next.is_empty() {
            return next;
        }
        // Repetitions already enumerate distinct reachable boundaries in order.
        if next.len() > 1 && !matches!(atom, Atom::Group(b'+' | b'*', _)) {
            next.sort_unstable();
            next.dedup();
        }
        std::mem::swap(&mut points, &mut next);
    }
    points
}

// With a single possible end per step, matching needs only a cursor.
// Equal-width literals can share the same loop as single-character units.
enum Run<'a> {
    Character(&'a Atom),
    Literals(&'a [Vec<Atom>]),
}

impl Run<'_> {
    fn advance(&self, value: &str, pos: usize, cache_ascii: bool, pathname: bool) -> Option<usize> {
        match self {
            Self::Character(unit) => {
                one_character_in_range(unit, value, pos, cache_ascii, pathname)
            }
            Self::Literals(options) => options.iter().find_map(|seq| match &seq[0] {
                Atom::Text(s) if value[pos..].starts_with(&**s) => Some(pos + s.len()),
                _ => None,
            }),
        }
    }
}

fn strip_last_literal<'v>(options: &[Vec<Atom>], value: &'v str) -> Option<&'v str> {
    options.iter().find_map(|seq| match &seq[0] {
        Atom::Text(s) => value.strip_suffix(&**s),
        _ => None,
    })
}

fn unit_run(atom: &Atom, prefix: bool) -> Option<(Run<'_>, bool)> {
    let Atom::Group(op @ (b'+' | b'*'), alternatives) = atom else {
        return None;
    };
    Some((deterministic_run(alternatives, prefix)?, *op == b'*'))
}

// Different lengths are safe when the edge being consumed determines
// a unique length. Bound pairwise work for large mixed-width unions.
fn unambiguous_literals(options: &[Vec<Atom>], prefix: bool) -> bool {
    if options.len() > 8 {
        return false;
    }
    options.iter().all(|seq| {
        let [Atom::Text(text)] = seq.as_slice() else {
            return false;
        };
        !text.is_empty()
            && options.iter().all(|other| {
                let [Atom::Text(s)] = other.as_slice() else {
                    return false;
                };
                s.len() <= text.len()
                    || if prefix {
                        !s.starts_with(&**text)
                    } else {
                        !s.ends_with(&**text)
                    }
            })
    })
}

fn deterministic_run(alternatives: &[Vec<Atom>], prefix: bool) -> Option<Run<'_>> {
    Some(match alternatives.first()?.as_slice() {
        [unit @ (Atom::Any | Atom::Class(..) | Atom::CharacterClass(_))]
            if alternatives.len() == 1 =>
        {
            Run::Character(unit)
        }
        [Atom::Text(text)]
            if !text.is_empty()
                && (alternatives.iter().skip(1).all(
                    |seq| matches!(seq.as_slice(), [Atom::Text(s)] if s.len() == text.len()),
                ) || unambiguous_literals(alternatives, prefix)) =>
        {
            Run::Literals(alternatives)
        }
        _ => return None,
    })
}

fn literal_edge<'v>(atom: &Atom, value: &'v str, prefix: bool) -> Result<Option<&'v str>, ()> {
    let strip = |text: &str| {
        if prefix {
            value.strip_prefix(text)
        } else {
            value.strip_suffix(text)
        }
    };
    match atom {
        Atom::Text(text) => Ok(strip(text)),
        Atom::FoldedText(text, locale) => {
            let edge = if prefix {
                value.get(..text.len())
            } else {
                value
                    .len()
                    .checked_sub(text.len())
                    .and_then(|n| value.get(n..))
            };
            if !matches!(locale, super::CharacterLocale::Turkic)
                && let Some(edge) = edge
                && edge.is_ascii()
                && text.is_ascii()
            {
                return Ok(edge.eq_ignore_ascii_case(text).then(|| {
                    if prefix {
                        &value[text.len()..]
                    } else {
                        &value[..value.len() - text.len()]
                    }
                }));
            }
            if prefix {
                return Ok(super::folded_prefix(value, text, *locale).map(|n| &value[n..]));
            }
            Ok(super::case::strip_folded_suffix(value, text, *locale))
        }
        Atom::Choice(options) => {
            let mut matches = options.iter().filter_map(|s| strip(s));
            let first = matches.next();
            if matches.next().is_some() {
                Err(())
            } else {
                Ok(first)
            }
        }
        _ => Err(()),
    }
}

#[derive(Debug)]
pub(crate) struct Pattern {
    atoms: Vec<Atom>,
    single_run: Option<usize>,
    max_len: Option<usize>,
    bytewise_path: bool,
    independent_prefix: bool,
}

fn max_bytes(atoms: &[Atom]) -> Option<usize> {
    let mut total = 0usize;
    for atom in atoms {
        let len = match atom {
            Atom::Text(s) => s.len(),
            Atom::Choice(options) => options.iter().map(|s| s.len()).max().unwrap_or(0),
            Atom::Any | Atom::Class(..) | Atom::CharacterClass(_) => 4,
            Atom::Group(b'@' | b'?', alternatives) => {
                let mut best = 0usize;
                for seq in alternatives {
                    best = best.max(max_bytes(seq)?);
                }
                best
            }
            Atom::FoldedText(..) | Atom::Star | Atom::Group(..) => return None,
        };
        total = total.checked_add(len)?;
    }
    Some(total)
}

fn pathname_units(text: &str, bytewise: bool) -> std::borrow::Cow<'_, str> {
    if bytewise && !text.is_ascii() {
        std::borrow::Cow::Owned(text.bytes().map(char::from).collect())
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

impl Pattern {
    pub(crate) fn new(text: &str) -> Option<Self> {
        if !has_group(text) {
            return None;
        }
        Some(Self::parse(text, true))
    }

    pub(crate) fn insensitive(text: &str, extended: bool, locale: super::CharacterLocale) -> Self {
        let mut pattern = Self::parse(text, extended);
        prepare_classes_and_case(&mut pattern.atoms, Some(locale));
        pattern.single_run = None;
        pattern.max_len = None;
        pattern
    }

    pub(super) fn for_path(
        text: &str,
        extended: bool,
        nocase: bool,
        locale: super::CharacterLocale,
    ) -> Self {
        // In the C locale each byte is a matching unit for ?, brackets and
        // extended patterns. Literal edges around a star can use the original UTF-8.
        let bytewise = matches!(locale, super::CharacterLocale::Ascii)
            && (text.contains(['?', '[']) || extended && has_group(text));
        let text = pathname_units(text, bytewise);
        let mut pattern = Self::parse_mode::<true>(&text, extended);
        if nocase || bytewise {
            prepare_classes_and_case(&mut pattern.atoms, nocase.then_some(locale));
            pattern.single_run = None;
            if nocase {
                pattern.max_len = None;
            }
        }
        pattern.bytewise_path = bytewise;
        pattern
    }

    pub(crate) fn parse(text: &str, extended: bool) -> Self {
        Self::parse_mode::<false>(text, extended)
    }

    fn parse_mode<const PATHNAME: bool>(mut text: &str, extended: bool) -> Self {
        if extended
            && matches!(text.as_bytes().first(), Some(b'@' | b'+' | b'*'))
            && text.as_bytes().get(1) == Some(&b'(')
        {
            let op = &text.as_bytes()[..2];
            let wrappers = text
                .as_bytes()
                .as_chunks::<2>()
                .0
                .iter()
                .take_while(|s| *s == op)
                .count();
            let closing = text
                .as_bytes()
                .iter()
                .rev()
                .take_while(|&&b| b == b')')
                .count();
            if wrappers > 1
                && closing == wrappers
                && 3 * wrappers <= text.len()
                && !text[2 * wrappers..text.len() - wrappers].contains(['(', ')', '[', '\\'])
            {
                // Nested copies of the same union or repetition have the language of one.
                text = &text[2 * (wrappers - 1)..text.len() - (wrappers - 1)];
            }
        }
        let original = text;
        let atoms = sequence(&mut text, 0, extended, PATHNAME)
            .unwrap_or_else(|| vec![Atom::Text(original.into())]);
        let mut variable = atoms.iter().enumerate().filter(|(_, atom)| {
            !matches!(atom, Atom::Text(_) | Atom::Choice(_))
                && (PATHNAME || !matches!(atom, Atom::Any))
        });
        let single_run = variable
            .next()
            .and_then(|(i, atom)| unit_run(atom, true).map(|_| i))
            .filter(|_| variable.next().is_none());
        fn independent(atoms: &[Atom]) -> bool {
            atoms.iter().enumerate().all(|(i, atom)| match atom {
                Atom::Group(b'!', _) => false,
                Atom::Star => !matches!(atoms.get(i + 1), Some(Atom::Group(b'!', _))),
                Atom::Group(_, alternatives) => alternatives.iter().all(|seq| independent(seq)),
                _ => true,
            })
        }
        let independent_prefix = !PATHNAME && independent(&atoms);
        let max_len = if independent_prefix {
            max_bytes(&atoms)
        } else {
            None
        };
        Self {
            atoms,
            independent_prefix,
            single_run,
            max_len,
            bytewise_path: false,
        }
    }

    fn match_run<const PATHNAME: bool>(&self, value: &str, i: usize, period: bool) -> Option<bool> {
        let mut rest = value;
        for atom in &self.atoms[..i] {
            if !PATHNAME && matches!(atom, Atom::Any) {
                let mut chars = rest.chars();
                if period && rest.len() == value.len() || chars.next().is_none() {
                    return Some(false);
                }
                rest = chars.as_str();
                continue;
            }
            let Some(next) = literal_edge(atom, rest, true).ok()? else {
                return Some(false);
            };
            rest = next;
        }
        let at_start = rest.len() == value.len();
        for atom in self.atoms[i + 1..].iter().rev() {
            if !PATHNAME && matches!(atom, Atom::Any) {
                let mut chars = rest.chars();
                if period || chars.next_back().is_none() {
                    return None;
                }
                rest = chars.as_str();
                continue;
            }
            let Some(next) = literal_edge(atom, rest, false).ok()? else {
                return Some(false);
            };
            rest = next;
        }
        let (unit, empty) = unit_run(&self.atoms[i], true)?;
        if rest.is_empty() {
            return Some(empty);
        }
        if at_start && period && matches!(unit, Run::Character(_)) {
            return Some(false);
        }
        let mut pos = 0;
        let cache_ascii = !super::glob_locale::collated_ranges();
        while pos < rest.len() {
            let Some(end) = unit.advance(rest, pos, cache_ascii, PATHNAME) else {
                return Some(false);
            };
            pos = end;
        }
        Some(true)
    }

    pub(crate) fn starts_with_independent_star(&self) -> bool {
        self.independent_prefix && matches!(self.atoms.first(), Some(Atom::Star))
    }

    // Without negation, a reachable prefix end is independent of the bytes
    // following it. Bounded patterns need one slice pass; unbounded shortest
    // trims probe exponentially growing prefixes so an early match avoids
    // scanning the remaining subject.
    pub(crate) fn run_prefix(&self, value: &str, longest: bool) -> Option<Option<usize>> {
        if let [Atom::Choice(options)] = self.atoms.as_slice() {
            let mut best: Option<usize> = None;
            for text in options {
                if value.starts_with(text.as_ref()) {
                    let len = text.len();
                    best = Some(match best {
                        Some(cur) if longest => cur.max(len),
                        Some(cur) => cur.min(len),
                        None => len,
                    });
                }
            }
            return Some(best);
        }
        if let Some(result) = self.repeated_prefix(value, longest) {
            return Some(result);
        }
        self.independent_prefix.then(|| {
            super::localized(|| {
                let upper = self
                    .max_len
                    .map_or(value.len(), |max_len| max_len.min(value.len()));
                if !longest {
                    let mut limit = if upper <= 64 { upper } else { 8 };
                    loop {
                        while limit < value.len() && !value.is_char_boundary(limit) {
                            limit += 1;
                        }
                        let mut search = Search {
                            truncated: limit >= upper,
                            ..Default::default()
                        };
                        if let Some(&end) =
                            endings_from(&mut search, &self.atoms, &value[..limit], &[0], false)
                                .first()
                        {
                            return Some(end);
                        }
                        if limit >= upper || !search.truncated {
                            return None;
                        }
                        limit = limit.saturating_mul(2).min(upper);
                    }
                }
                let mut limit = upper;
                while limit < value.len() && !value.is_char_boundary(limit) {
                    limit += 1;
                }
                endings::<false>(&self.atoms, &value[..limit], 0, false).pop()
            })
        })
    }

    // Walk unambiguous literal alternatives backwards. Every step has
    // one possible start, even if more than one branch matches.
    pub(crate) fn repeated_suffix(&self, value: &str, longest: bool) -> Option<Option<usize>> {
        let [atom] = self.atoms.as_slice() else {
            return None;
        };
        let (Run::Literals(options), empty) = unit_run(atom, false)? else {
            return None;
        };
        let mut rest = value;
        if longest || !empty {
            while let Some(before) = strip_last_literal(options, rest) {
                rest = before;
                if !longest {
                    break;
                }
            }
        }
        Some((empty || rest.len() < value.len()).then_some(rest.len()))
    }

    pub(crate) fn repeated_prefix(&self, value: &str, longest: bool) -> Option<Option<usize>> {
        let [atom] = self.atoms.as_slice() else {
            return None;
        };
        let (unit, empty) = unit_run(atom, true)?;
        let cache_ascii = !super::glob_locale::collated_ranges();
        Some(super::localized(|| {
            if !longest && empty {
                return Some(0);
            }
            let mut end = 0;
            while let Some(next) = unit.advance(value, end, cache_ascii, false) {
                end = next;
                if !longest {
                    break;
                }
            }
            (empty || end != 0).then_some(end)
        }))
    }

    pub(crate) fn accepts(&self, value: &str, period: bool) -> bool {
        super::localized(|| self.matches_in_locale::<false>(value, period))
    }

    // In a string match the star absorbs any remaining repetitions.
    // Taking the shortest edge leaves the most room for the opposite edge.
    fn star_edge<'v, const PATHNAME: bool>(
        atom: &Atom,
        value: &'v str,
        prefix: bool,
        period: bool,
    ) -> Result<Option<&'v str>, ()> {
        if !PATHNAME
            && !period
            && let Some((unit, empty)) = unit_run(atom, prefix)
        {
            if empty {
                return Ok(Some(value));
            }
            if prefix {
                return Ok(unit
                    .advance(value, 0, false, false)
                    .map(|end| &value[end..]));
            }
            return Ok(match unit {
                Run::Character(a) => value.char_indices().next_back().and_then(|(pos, _)| {
                    one_character_in_range(a, value, pos, false, false).map(|_| &value[..pos])
                }),
                Run::Literals(options) => strip_last_literal(options, value),
            });
        }
        literal_edge(atom, value, prefix)
    }

    // The star consumes the gap between literal edges. Bash also lets a final
    // star consume slashes when it tests the whole pathname against GLOBIGNORE.
    fn match_star<const PATHNAME: bool>(&self, value: &str, period: bool) -> Option<bool> {
        use Atom::Star;
        let (head, tail) = match self.atoms.as_slice() {
            [Star] => return Some(!period),
            [head, Star] => (Some(head), None),
            [Star, tail] => (None, Some(tail)),
            [head, Star, tail] => (Some(head), Some(tail)),
            _ => return None,
        };
        let mut gap = value;
        if let Some(head) = head {
            let Some(rest) = Self::star_edge::<PATHNAME>(head, gap, true, period).ok()? else {
                return Some(false);
            };
            gap = rest;
        }
        if period && gap.len() == value.len() {
            return Some(false);
        }
        if let Some(tail) = tail {
            let Some(rest) = Self::star_edge::<PATHNAME>(tail, gap, false, period).ok()? else {
                return Some(false);
            };
            return Some(!PATHNAME || !rest.contains('/'));
        }
        Some(true)
    }

    pub(super) fn matches_in_locale<const PATHNAME: bool>(
        &self,
        value: &str,
        period: bool,
    ) -> bool {
        let units = pathname_units(value, self.bytewise_path);
        let value = units.as_ref();
        if let [Atom::Choice(options)] = self.atoms.as_slice() {
            return options.iter().any(|s| s.as_ref() == value);
        }
        let period = period && value.starts_with('.');
        // A nullable group cannot consume the literal required after it.
        if let Some(tail @ (Atom::Text(_) | Atom::FoldedText(..) | Atom::Choice(_))) =
            self.atoms.last()
            && matches!(literal_edge(tail, value, false), Ok(None))
        {
            return false;
        }
        if let Some(result) = self.match_star::<PATHNAME>(value, period) {
            return result;
        }
        if let Some(i) = self.single_run
            && let Some(result) = self.match_run::<PATHNAME>(value, i, period)
        {
            return result;
        }
        match_atoms_slice::<PATHNAME>(&self.atoms, value, 0, period)
    }
}

fn match_atoms_slice<const PATHNAME: bool>(
    mut atoms: &[Atom],
    value: &str,
    mut pos: usize,
    period: bool,
) -> bool {
    while let [
        edge @ (Atom::Text(_) | Atom::FoldedText(..) | Atom::Choice(_)),
        remaining @ ..,
    ] = atoms
    {
        match literal_edge(edge, &value[pos..], true) {
            Ok(Some(rest)) => pos = value.len() - rest.len(),
            Ok(None) => return false,
            Err(()) => break, // overlapping alternatives need backtracking
        }
        atoms = remaining;
    }
    while let [
        unit @ (Atom::CharacterClass(_) | Atom::Class(..) | Atom::Any),
        rest @ ..,
    ] = atoms
    {
        if period && pos == 0 {
            return false;
        }
        let Some(end) = one_character::<PATHNAME>(unit, value, pos) else {
            return false;
        };
        pos = end;
        atoms = rest;
    }
    match atoms {
        [] => return pos == value.len(),
        [Atom::Star] => return !period || pos != 0,
        [Atom::Star, tail @ (Atom::Text(_) | Atom::FoldedText(..))] => {
            if period && pos == 0 {
                return false;
            }
            if let Ok(rest) = literal_edge(tail, &value[pos..], false) {
                return rest.is_some_and(|s| !PATHNAME || !s.contains('/'));
            }
        }
        [Atom::Group(b'@', alternatives)] => {
            return alternatives
                .iter()
                .any(|seq| match_atoms_slice::<PATHNAME>(seq, value, pos, period));
        }
        [Atom::Group(b'?', alternatives)] => {
            return pos == value.len()
                || alternatives
                    .iter()
                    .any(|seq| match_atoms_slice::<PATHNAME>(seq, value, pos, period));
        }
        _ => {}
    }
    endings::<PATHNAME>(atoms, value, pos, period)
        .binary_search(&value.len())
        .is_ok()
}

pub(crate) fn has_group(text: &str) -> bool {
    if !text.contains('(') {
        return false;
    }
    let mut bytes = text.as_bytes().iter().copied().peekable();
    while let Some(byte) = bytes.next() {
        if byte == b'\\' {
            bytes.next();
        } else if matches!(byte, b'@' | b'!' | b'?' | b'*' | b'+') && bytes.peek() == Some(&b'(') {
            return true;
        }
    }
    false
}

pub(crate) fn matches(value: &str, pattern: &str) -> bool {
    Pattern::new(pattern).map_or_else(
        || super::matches(value, pattern),
        |p| p.accepts(value, false),
    )
}

pub(crate) fn insensitive_match(
    value: &str,
    pattern: &str,
    extended: bool,
    locale: super::CharacterLocale,
) -> bool {
    insensitive_match_with(value, pattern, extended, locale, || {
        Pattern::insensitive(pattern, extended, locale).accepts(value, false)
    })
}

#[derive(Debug)]
pub(crate) enum Compiled {
    Basic(Matcher<String>),
    Extended(Pattern),
}

impl Compiled {
    pub(crate) fn new(source: &str, extended: bool) -> Self {
        if extended && has_group(source) {
            Self::Extended(Pattern::parse(source, true))
        } else {
            Self::Basic(Matcher::new(source.to_owned()))
        }
    }

    pub(crate) fn case_filter(source: String, extended: bool) -> Option<Self> {
        if source.is_empty() || source == "?" {
            None
        } else if extended && has_group(&source) {
            Some(Self::Extended(Pattern::parse(&source, true)))
        } else {
            Some(Self::Basic(Matcher::new(source)))
        }
    }

    pub(crate) fn accepts(&self, value: &str) -> bool {
        match self {
            Self::Basic(p) => p.matches(value),
            Self::Extended(p) => p.accepts(value, false),
        }
    }
}

pub(crate) fn session_match(
    value: &str,
    source: &str,
    extended: bool,
    session: &crate::Session,
) -> bool {
    let fold = session
        .shopt
        .nocasematch
        .then(|| session.character_locale());
    if let Some(fold) = fold {
        return insensitive_match_with(value, source, extended, fold, || {
            cached_match(value, source, extended, Some(fold), session)
        });
    }
    cached_match(value, source, extended, None, session)
}

#[derive(Default)]
pub struct StaticMatcher(std::cell::Cell<Option<std::rc::Rc<CachedPattern>>>);

#[cfg(all(test, target_pointer_width = "64"))]
const _: () = assert!(std::mem::size_of::<StaticMatcher>() == 8);

impl std::fmt::Debug for StaticMatcher {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StaticMatcher").finish()
    }
}

#[derive(Debug, PartialEq)]
struct MatchOptions {
    locale: Option<u64>,
    ascii_ranges: bool,
    extended: bool,
    fold: Option<super::CharacterLocale>,
}

impl MatchOptions {
    fn new(
        source: &str,
        extended: bool,
        fold: Option<super::CharacterLocale>,
        session: &crate::Session,
    ) -> (Self, Option<std::rc::Rc<super::PatternLocale>>) {
        if source.contains('[') && !session.shopt.globasciiranges {
            super::sync_ranges(session);
        }
        let locale = (source.contains(['[', '?']) || fold.is_some())
            .then(|| super::session_locale(session))
            .flatten();
        (
            Self {
                locale: locale.as_ref().map(|l| l.id),
                ascii_ranges: session.shopt.globasciiranges,
                extended,
                fold,
            },
            locale,
        )
    }
    fn compile(&self, source: &str) -> Compiled {
        match self.fold {
            Some(fold) => Compiled::Extended(Pattern::insensitive(source, self.extended, fold)),
            None => Compiled::new(source, self.extended),
        }
    }
}

#[derive(Debug)]
struct CachedPattern {
    source: Option<Box<str>>,
    options: MatchOptions,
    matcher: Compiled,
}

const MAX_CACHED_PATTERN: usize = 4096;

fn with_shared_pattern<R>(
    source: &str,
    options: MatchOptions,
    use_pattern: impl FnOnce(&std::rc::Rc<CachedPattern>) -> R,
) -> R {
    const LIMIT: usize = 12;
    thread_local! {static RECENT: std::cell::RefCell<Vec<std::rc::Rc<CachedPattern>>> = const {std::cell::RefCell::new(Vec::new())};}
    RECENT.with_borrow_mut(|recent| {
        if let Some(entry) = recent
            .iter()
            .rev()
            .find(|e| e.source.as_deref() == Some(source) && e.options == options)
        {
            return use_pattern(entry);
        }
        let matcher = options.compile(source);
        let entry = std::rc::Rc::new(CachedPattern {
            source: Some(source.into()),
            options,
            matcher,
        });
        let result = use_pattern(&entry);
        if recent.len() == LIMIT {
            recent.remove(0);
        }
        recent.push(entry);
        result
    })
}

impl StaticMatcher {
    pub(crate) fn matches(
        &self,
        value: &str,
        source: &str,
        extended: bool,
        session: &crate::Session,
    ) -> bool {
        self.match_at(value, source, extended, session, false)
    }

    pub(crate) fn matches_dynamic(
        &self,
        value: &str,
        source: &str,
        extended: bool,
        session: &crate::Session,
    ) -> bool {
        self.match_at(value, source, extended, session, true)
    }

    fn match_at(
        &self,
        value: &str,
        source: &str,
        extended: bool,
        session: &crate::Session,
        dynamic: bool,
    ) -> bool {
        let fold = session
            .shopt
            .nocasematch
            .then(|| session.character_locale());
        let (options, locale) = MatchOptions::new(source, extended, fold, session);
        let _guard = locale.as_ref().and_then(|l| l.enter());
        if dynamic && source.len() > MAX_CACHED_PATTERN {
            return options.compile(source).accepts(value);
        }
        let mut cached = self.0.take();
        if let Some(entry) = cached.as_ref()
            && (!dynamic || entry.source.as_deref() == Some(source))
            && entry.options == options
        {
            let yes = entry.matcher.accepts(value);
            self.0.set(cached);
            return yes;
        }
        let entry = if dynamic {
            with_shared_pattern(source, options, std::rc::Rc::clone)
        } else {
            let matcher = options.compile(source);
            std::rc::Rc::new(CachedPattern {
                source: None,
                options,
                matcher,
            })
        };
        let yes = entry.matcher.accepts(value);
        cached = Some(entry);
        self.0.set(cached);
        yes
    }
}

pub(crate) fn case_sensitive_session(value: &str, source: &str, session: &crate::Session) -> bool {
    cached_match(value, source, session.shopt.glob.extglob, None, session)
}

fn cached_match(
    value: &str,
    source: &str,
    extended: bool,
    fold: Option<super::CharacterLocale>,
    session: &crate::Session,
) -> bool {
    let (options, locale) = MatchOptions::new(source, extended, fold, session);
    let _guard = locale.as_ref().and_then(|l| l.enter());
    if source.len() > MAX_CACHED_PATTERN {
        return options.compile(source).accepts(value);
    }
    with_shared_pattern(source, options, |entry| entry.matcher.accepts(value))
}

fn insensitive_match_with(
    value: &str,
    pattern: &str,
    extended: bool,
    locale: super::CharacterLocale,
    complex_match: impl FnOnce() -> bool,
) -> bool {
    let complex = pattern
        .bytes()
        .any(|b| matches!(b, b'?' | b'[' | b'\\' | 0))
        || extended && has_group(pattern);
    if !complex {
        match pattern.split_once('*') {
            None => return super::folded_prefix(value, pattern, locale) == Some(value.len()),
            Some((head, tail)) if !tail.contains('*') => {
                let Some(offset) = super::folded_prefix(value, head, locale) else {
                    return false;
                };
                return super::case::strip_folded_suffix(&value[offset..], tail, locale).is_some();
            }
            _ => {}
        }
    }
    complex_match()
}

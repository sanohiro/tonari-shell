// Bash quotes individual bracket members. libc fnmatch implementations disagree
// on backslashes in these lists and on how to resume after an unclosed '['.
use std::ffi::{CStr, CString};

pub(crate) fn posix_list_item(input: &[u8]) -> Option<(usize, u8)> {
    let [b'[', mark @ (b':' | b'=' | b'.'), rest @ ..] = input else {
        return None;
    };
    // Either bracket is also a single-character collating or equivalence
    // operand. Recognize it before looking for the next list delimiter.
    if matches!(mark, b'.' | b'=')
        && matches!(rest, [b'[' | b']', close, b']', ..] if close == mark)
    {
        return Some((5, *mark));
    }
    // A new list delimiter cannot be part of a character-class name.
    let end = memchr::memchr2(b'[', b']', rest)?;
    (end > 0 && rest[end] == b']' && rest[end - 1] == *mark).then_some((end + 3, *mark))
}

fn posix_item_len(input: &[u8]) -> Option<usize> {
    let (end, mark) = posix_list_item(input)?;
    // Bash's glob grammar treats an escaped equivalence operand or a
    // leading closing bracket as ordinary list members. ERE accepts both brackets.
    let operand = &input[2..end - 2];
    (!(mark == b'=' && (operand == b"]" || operand.contains(&b'\\')))).then_some(end)
}

// Input starts immediately after '['. The initial ']' is a literal member.
pub(super) fn class_end(body: &[u8]) -> Option<usize> {
    let mut i = usize::from(matches!(body.first(), Some(b'!' | b'^')));
    let first = i;
    while i < body.len() {
        if body[i] == b']' && i != first {
            return Some(i);
        }
        let item = posix_item_len(&body[i..]);
        let range_start = item.is_none() || body[i + 1] == b'.';
        i += item.unwrap_or_else(|| if body[i] == b'\\' { 2 } else { 1 });
        if range_start && body.get(i) == Some(&b'-') && body.get(i + 1).is_some_and(|&c| c != b']')
        {
            i += 1;
            i += if body[i] == b'\\' {
                2
            } else if body[i..].starts_with(b"[.") {
                posix_item_len(&body[i..]).unwrap_or(1)
            } else {
                1
            };
        }
    }
    None
}

// Directory enumeration amortizes compilation across all entries.
pub(super) fn simple_list(pattern: &str) -> bool {
    let Some((prefix, rest)) = pattern.split_once('[') else {
        return false;
    };
    let Some((members, suffix)) = rest.split_once(']') else {
        return false;
    };
    !members.is_empty()
        && members.bytes().all(|b| b.is_ascii_alphanumeric())
        && !prefix.contains('\\')
        && !suffix.contains(['[', '\\'])
}

pub(super) fn needs_parser(source: &[u8]) -> bool {
    let mut i = 0;
    while i < source.len() {
        match source[i] {
            b'\\' => i += 2,
            b'[' => {
                let body = &source[i + 1..];
                let Some(end) = class_end(body) else {
                    return true;
                };
                // The reference shells default to globasciiranges. Native
                // fnmatch may put accented letters between ASCII endpoints.
                if body[..end].iter().any(|b| matches!(b, b'\\' | b'-'))
                    || body[..end].split(|&b| b == b'[').skip(1).any(|item| {
                        matches!(item.first(), Some(b'.' | b'='))
                            || item.starts_with(b":ascii:]")
                            || item.starts_with(b":word:]")
                            || (item.starts_with(b":") && !item.ends_with(b":]"))
                    })
                {
                    return true;
                }
                i += end + 2;
            }
            _ => i += 1,
        }
    }
    false
}

// Each unit is either a UTF-8 scalar or one byte in the C character locale.
// UTF-8 byte order also preserves scalar order for Bash's character ranges.
fn unit(input: &[u8], utf8: bool) -> (&[u8], &[u8]) {
    let len = if utf8 && input[0] >= 0xc0 {
        input[0].leading_ones() as usize
    } else {
        1
    };
    input.split_at(len)
}

fn packed(value: &[u8]) -> [u8; 4] {
    let mut bytes = [0; 4];
    bytes[..value.len()].copy_from_slice(value);
    bytes
}

// Names in the portable character set identify one collating element even on
// systems whose native fnmatch does not supply the corresponding locale table.
pub(crate) fn portable_symbol(name: &[u8]) -> Option<u8> {
    macro_rules! packed_symbols {
        ($(($name:literal, $val:expr)),+ $(,)?) => {
            const NAMES: &[u8] = concat!($($name),+).as_bytes();
            const COUNT: usize = 0 $(+ { let _ = $name; 1 })+;
            const META: [(u16, u8, u8); COUNT] = {
                let lens: [u8; COUNT] = [$($name.len() as u8),+];
                let vals: [u8; COUNT] = [$($val),+];
                let mut meta = [(0u16, 0u8, 0u8); COUNT];
                let mut off = 0u16;
                let mut i = 0;
                while i < COUNT {
                    meta[i] = (off, lens[i], vals[i]);
                    off += lens[i] as u16;
                    i += 1;
                }
                meta
            };
        };
    }
    packed_symbols!(
        ("ACK", 6),
        ("BS", 8),
        ("CAN", 24),
        ("CR", 13),
        ("DC1", 17),
        ("DC2", 18),
        ("DC3", 19),
        ("DC4", 20),
        ("DEL", 127),
        ("DLE", 16),
        ("EM", 25),
        ("ENQ", 5),
        ("EOT", 4),
        ("ESC", 27),
        ("ETB", 23),
        ("ETX", 3),
        ("FF", 12),
        ("FS", 28),
        ("GS", 29),
        ("HT", 9),
        ("IS1", 31),
        ("IS2", 30),
        ("IS3", 29),
        ("IS4", 28),
        ("LF", 10),
        ("NAK", 21),
        ("NUL", 0),
        ("RS", 30),
        ("SI", 15),
        ("SO", 14),
        ("SOH", 1),
        ("STX", 2),
        ("SUB", 26),
        ("SYN", 22),
        ("US", 31),
        ("VT", 11),
        ("alert", 7),
        ("ampersand", b'&'),
        ("apostrophe", b'\''),
        ("asterisk", b'*'),
        ("backslash", b'\\'),
        ("backspace", 8),
        ("carriage-return", 13),
        ("circumflex", b'^'),
        ("circumflex-accent", b'^'),
        ("colon", b':'),
        ("comma", b','),
        ("commercial-at", b'@'),
        ("dash", b'-'),
        ("dollar-sign", b'$'),
        ("eight", b'8'),
        ("equals-sign", b'='),
        ("exclamation-mark", b'!'),
        ("five", b'5'),
        ("form-feed", 12),
        ("four", b'4'),
        ("full-stop", b'.'),
        ("grave-accent", b'`'),
        ("greater-than-sign", b'>'),
        ("hyphen", b'-'),
        ("hyphen-minus", b'-'),
        ("left-brace", b'{'),
        ("left-curly-bracket", b'{'),
        ("left-parenthesis", b'('),
        ("left-square-bracket", b'['),
        ("less-than-sign", b'<'),
        ("low-line", b'_'),
        ("minus", b'-'),
        ("newline", 10),
        ("nine", b'9'),
        ("number-sign", b'#'),
        ("one", b'1'),
        ("percent-sign", b'%'),
        ("period", b'.'),
        ("plus-sign", b'+'),
        ("question-mark", b'?'),
        ("quotation-mark", b'"'),
        ("reverse-solidus", b'\\'),
        ("right-brace", b'}'),
        ("right-curly-bracket", b'}'),
        ("right-parenthesis", b')'),
        ("right-square-bracket", b']'),
        ("semicolon", b';'),
        ("seven", b'7'),
        ("six", b'6'),
        ("slash", b'/'),
        ("solidus", b'/'),
        ("space", b' '),
        ("tab", 9),
        ("three", b'3'),
        ("tilde", b'~'),
        ("two", b'2'),
        ("underline", b'_'),
        ("underscore", b'_'),
        ("vertical-line", b'|'),
        ("vertical-tab", 11),
        ("zero", b'0'),
    );
    // Build a small open-addressed index at compile time. Verify the full name
    // after probing because several names can have the same initial slot.
    const fn slot(key: &[u8]) -> u8 {
        key[0]
            .wrapping_mul(31)
            .wrapping_add(key[1])
            .wrapping_add(key[key.len() - 1])
            .wrapping_add(key.len() as u8)
    }
    const INDEX: [u8; 256] = {
        assert!(COUNT < u8::MAX as usize);
        let mut index = [u8::MAX; 256];
        let mut i = 0;
        while i < COUNT {
            let (off, len, _) = META[i];
            let (_, rest) = NAMES.split_at(off as usize);
            let (known, _) = rest.split_at(len as usize);
            let mut at = slot(known);
            while index[at as usize] != u8::MAX {
                at = at.wrapping_add(1);
            }
            index[at as usize] = i as u8;
            i += 1;
        }
        index
    };
    if name.len() < 2 {
        return None;
    }
    let mut at = slot(name);
    loop {
        let &(off, len, value) = META.get(INDEX[at as usize] as usize)?;
        let known = &NAMES[off as usize..off as usize + len as usize];
        if name == known {
            return Some(value);
        }
        at = at.wrapping_add(1);
    }
}

#[derive(Debug)]
enum Member {
    Literal([u8; 4]),
    Equivalence([u8; 4], CString),
    Range([u8; 4], [u8; 4]),
    Native(CString),
    Ascii,
    Word,
    Never,
}

impl Member {
    fn read(input: &[u8], utf8: bool) -> (Self, &[u8]) {
        if let Some(len) = posix_item_len(input) {
            let item = &input[..len];
            let native = || {
                let mut pattern = Vec::with_capacity(item.len() + 2);
                pattern.push(b'[');
                if item[1] == b':' {
                    pattern.extend(item.iter().filter(|&&b| b != b'\\'));
                } else {
                    pattern.extend_from_slice(item);
                }
                pattern.push(b']');
                CString::new(pattern).unwrap()
            };
            match item[1] {
                b'.' if item.contains(&b'\\') => return (Self::Never, &input[len..]),
                b':' if &item[2..len - 2] == b"word" => return (Self::Word, &input[len..]),
                b':' if &item[2..len - 2] == b"ascii" => return (Self::Ascii, &input[len..]),
                b'.' if let Some(byte) = portable_symbol(&item[2..len - 2]) => {
                    return (Self::Literal(packed(&[byte])), &input[len..]);
                }
                b'.' | b'=' if len > 4 => {
                    let (first, rest) = unit(&item[2..len - 2], utf8);
                    if rest.is_empty() {
                        let member = if item[1] == b'=' {
                            Self::Equivalence(packed(first), native())
                        } else {
                            Self::Literal(packed(first))
                        };
                        return (member, &input[len..]);
                    }
                }
                _ => {}
            }
            return (Self::Native(native()), &input[len..]);
        }
        let (value, rest) = unit(input.strip_prefix(b"\\").unwrap_or(input), utf8);
        (Self::Literal(packed(value)), rest)
    }

    fn accepts(&self, value: &[u8; 4]) -> bool {
        match self {
            Self::Literal(v) => v == value,
            Self::Equivalence(v, _) if v == value => true,
            Self::Range(lo, hi) => super::glob_locale::in_range(lo, value, hi),
            Self::Never => false,
            Self::Ascii => value[0].is_ascii(),
            Self::Word => std::str::from_utf8(value)
                .ok()
                .and_then(|s| s.chars().next())
                .is_some_and(|c| c == '_' || c.is_alphanumeric()),
            Self::Native(pattern) | Self::Equivalence(_, pattern) => {
                let mut name = [0u8; 5];
                name[..value.len()].copy_from_slice(value);
                unsafe { libc::fnmatch(pattern.as_ptr(), name.as_ptr().cast(), 0) == 0 }
            }
        }
    }
}

#[derive(Debug)]
enum Token {
    Star,
    Any,
    Literal([u8; 4]),
    AsciiList(u128),
    List { negated: bool, members: Vec<Member> },
}

fn ascii_member(mask: u128, byte: u8) -> bool {
    byte.is_ascii() && mask & (1u128 << byte) != 0
}

fn parse_members(mut body: &[u8], utf8: bool) -> (bool, Vec<Member>) {
    let negated = matches!(body.first(), Some(b'!' | b'^'));
    body = &body[usize::from(negated)..];
    let mut members = Vec::new();
    while !body.is_empty() {
        let (mut member, rest) = Member::read(body, utf8);
        body = rest;
        if let (Member::Literal(lo), [b'-', _, ..]) = (&member, rest)
            && let (Member::Literal(hi), after) = Member::read(&rest[1..], utf8)
        {
            member = Member::Range(*lo, hi);
            body = after;
        }
        members.push(member);
    }
    (negated, members)
}

fn ascii_list(body: &[u8], fold: bool) -> Option<u128> {
    if body.is_empty() {
        return None;
    }
    body.iter().try_fold(0, |mask, &byte| {
        byte.is_ascii_alphanumeric().then(|| {
            let member = if fold {
                byte.to_ascii_lowercase()
            } else {
                byte
            };
            mask | (1u128 << member)
        })
    })
}

impl Token {
    fn list(body: &[u8], utf8: bool) -> Self {
        if let Some(mask) = ascii_list(body, false) {
            return Self::AsciiList(mask);
        }
        let (negated, members) = parse_members(body, utf8);
        Self::List { negated, members }
    }

    fn accepts(&self, value: &[u8; 4]) -> bool {
        match self {
            Self::Any => true,
            Self::Literal(literal) => literal == value,
            Self::AsciiList(mask) => ascii_member(*mask, value[0]),
            Self::List { negated, members } => members.iter().any(|m| m.accepts(value)) != *negated,
            Self::Star => unreachable!(),
        }
    }
}

// POSIX named classes test the original character, even when literal
// members and range endpoints use case-insensitive comparison.
#[derive(Debug)]
pub(super) struct CharacterClass {
    members: ClassMembers,
    fold: Option<super::CharacterLocale>,
}

#[derive(Debug)]
enum ClassMembers {
    Ascii(u128),
    General { negated: bool, members: Vec<Member> },
}

impl CharacterClass {
    pub(super) fn new(pattern: &str, fold: Option<super::CharacterLocale>) -> Self {
        let body = &pattern.as_bytes()[1..pattern.len() - 1];
        // Turkish I can fold outside ASCII even when every member is ASCII.
        let members = if !matches!(fold, Some(super::CharacterLocale::Turkic))
            && let Some(mask) = ascii_list(body, fold.is_some())
        {
            ClassMembers::Ascii(mask)
        } else {
            let (negated, members) = parse_members(body, true);
            ClassMembers::General { negated, members }
        };
        Self { members, fold }
    }

    fn compare(&self, a: char, b: char) -> std::cmp::Ordering {
        if super::glob_locale::collated_ranges() {
            let (mut left, mut right) = ([0u8; 4], [0u8; 4]);
            a.encode_utf8(&mut left);
            b.encode_utf8(&mut right);
            return super::glob_locale::range_order(&left, &right);
        }
        a.cmp(&b)
    }

    pub(super) fn accepts(&self, c: char) -> bool {
        let (negated, members) = match &self.members {
            ClassMembers::Ascii(mask) => {
                let folded = self
                    .fold
                    .map_or(c, |locale| super::mapped_char(c, false, locale));
                return folded.is_ascii() && ascii_member(*mask, folded as u8);
            }
            ClassMembers::General { negated, members } => (*negated, members),
        };
        let scalar = |bytes: &[u8; 4]| std::str::from_utf8(bytes).ok()?.chars().next();
        let mut buffer = [0; 4];
        let original = packed(c.encode_utf8(&mut buffer).as_bytes());
        let Some(locale) = self.fold else {
            return members.iter().any(|m| m.accepts(&original)) != negated;
        };
        let lower = |c| super::mapped_char(c, false, locale);
        let folded = lower(c);
        members.iter().any(|m| match m {
            Member::Equivalence(_, _) if m.accepts(&original) => true,
            Member::Literal(bytes) | Member::Equivalence(bytes, _) => {
                scalar(bytes).is_some_and(|v| lower(v) == folded)
            }
            Member::Range(lo, hi) => scalar(lo).zip(scalar(hi)).is_some_and(|(lo, hi)| {
                !self.compare(lower(lo), folded).is_gt() && !self.compare(folded, lower(hi)).is_gt()
            }),
            other => other.accepts(&original),
        }) != negated
    }
}

#[derive(Debug)]
pub(crate) struct BracketPattern {
    tokens: Vec<Token>,
    edges: Vec<u8>,
    prefix_len: usize,
    pub(super) needs_locale: bool,
    pub(super) utf8: bool,
}

impl BracketPattern {
    pub(super) fn utf8_locale() -> bool {
        super::localized(|| {
            let codeset = unsafe { libc::nl_langinfo(libc::CODESET) };
            !codeset.is_null()
                && unsafe { CStr::from_ptr(codeset) }
                    .to_bytes()
                    .eq_ignore_ascii_case(b"UTF-8")
        })
    }

    pub(super) fn new(mut source: &[u8]) -> Option<Self> {
        if source.contains(&0) {
            return None;
        }
        let utf8 = Self::utf8_locale();
        let mut tokens = Vec::new();
        let last_close = memchr::memrchr(b']', source).map(|i| source.len() - i);
        while !source.is_empty() {
            let (c, rest) = unit(source, utf8);
            source = rest;
            tokens.push(match c {
                b"*" => Token::Star,
                b"?" => Token::Any,
                b"[" => match last_close
                    .filter(|&distance| distance <= rest.len())
                    .and_then(|_| class_end(rest))
                {
                    Some(end) => {
                        source = &rest[end + 1..];
                        Token::list(&rest[..end], utf8)
                    }
                    None => Token::Literal(packed(c)),
                },
                b"\\" if !rest.is_empty() => {
                    let (literal, after) = unit(rest, utf8);
                    source = after;
                    Token::Literal(packed(literal))
                }
                _ => Token::Literal(packed(c)),
            });
        }
        // Compare literal runs on both ends in bulk. A star in the middle
        // cannot consume a byte belonging to the anchored suffix.
        let head = tokens
            .iter()
            .take_while(|t| matches!(t, Token::Literal(_)))
            .count();
        let tail = tokens[head..]
            .iter()
            .rposition(|t| !matches!(t, Token::Literal(_)))
            .map_or(head, |i| head + i + 1);
        let mut edges = Vec::new();
        let mut append = |tokens: &[Token]| {
            for token in tokens {
                if let Token::Literal(bytes) = token {
                    edges.extend(bytes.iter().copied().take_while(|b| *b != 0));
                }
            }
            edges.len()
        };
        let prefix_len = append(&tokens[..head]);
        append(&tokens[tail..]);
        tokens.truncate(tail);
        tokens.drain(..head);
        let needs_locale = tokens.iter().any(|t| {
            matches!(t, Token::List { members, .. }
            if members.iter().any(|m| matches!(m, Member::Native(_) | Member::Equivalence(_, _))))
        });
        Some(Self {
            tokens,
            edges,
            prefix_len,
            needs_locale,
            utf8,
        })
    }

    // The caller has verified ASCII input and a star-free fixed-width pattern.
    pub(super) fn accepts_fixed_ascii(&self, text: &[u8]) -> bool {
        let (prefix, suffix) = self.edges.split_at(self.prefix_len);
        text.strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(suffix))
            .is_some_and(|middle| {
                middle.len() == self.tokens.len()
                    && self
                        .tokens
                        .iter()
                        .zip(middle)
                        .all(|(token, &byte)| token.accepts(&[byte, 0, 0, 0]))
            })
    }

    pub(super) fn accepts(&self, text: &[u8], period: bool) -> bool {
        let (prefix, suffix) = self.edges.split_at(self.prefix_len);
        if period && text.starts_with(b".") && !prefix.starts_with(b".") {
            return false;
        }
        let Some(mut text) = text
            .strip_prefix(prefix)
            .and_then(|s| s.strip_suffix(suffix))
        else {
            return false;
        };
        let utf8 = self.utf8;
        if utf8 && std::str::from_utf8(text).is_err() {
            return false;
        }
        // The literal prefix and suffix have already been consumed. In this
        // common pathname shape the star accepts everything after the member.
        if let [Token::AsciiList(mask), Token::Star] = self.tokens.as_slice() {
            return text.first().is_some_and(|&b| ascii_member(*mask, b));
        }
        let mut tokens = self.tokens.as_slice();
        let mut retry = None;
        loop {
            match tokens.split_first() {
                Some((Token::Star, [])) => return true,
                Some((Token::Star, after)) => {
                    tokens = after;
                    retry = Some((after, text));
                    continue;
                }
                Some((token, after)) if !text.is_empty() => {
                    let (value, rest) = unit(text, utf8);
                    if token.accepts(&packed(value)) {
                        tokens = after;
                        text = rest;
                        continue;
                    }
                }
                None if text.is_empty() => return true,
                _ => {}
            }
            // Consume one more unit with the most recent star, then retry its suffix.
            let Some((after, start)) = retry else {
                return false;
            };
            if start.is_empty() {
                return false;
            }
            (_, text) = unit(start, utf8);
            retry = Some((after, text));
            tokens = after;
        }
    }
}

use super::{Atom, Pattern, one_character};
use crate::pattern::{CharacterLocale, ParameterPattern, kmp_links, kmp_step};

pub(crate) const MISS: usize = usize::MAX;

// Each row gives the best end at every starting offset of a suffix pattern.
// Compute rows backwards to share work between successive search positions.
pub(crate) fn match_ends(
    pattern: &ParameterPattern<'_>,
    text: &str,
    anchored: bool,
    longest: bool,
) -> Option<Vec<usize>> {
    if text.len() < 256
        || !pattern.text.contains(['*', '+'])
        || text.as_bytes().contains(&0)
        || pattern.text.ends_with('\\')
        || !single_character_symbols(pattern.text)
    {
        return None;
    }
    let ascii =
        text.is_ascii() && pattern.text.is_ascii() && pattern.fold != Some(CharacterLocale::Turkic);
    let parsed;
    let group = if let Some(group) = pattern.group.as_deref() {
        group
    } else {
        parsed = Pattern::parse(pattern.text, false);
        &parsed
    };
    let atoms = &group.atoms;
    // A star adjacent to an extended group has special empty-match rules.
    if atoms.iter().any(|a| matches!(a, Atom::Star))
        && atoms
            .iter()
            .any(|a| matches!(a, Atom::Group(..) | Atom::Choice(_)))
    {
        return None;
    }
    // A non-optional literal is required even if the final atom is a wildcard.
    // Check one longest literal before a non-ASCII '?' can select native fnmatch.
    if pattern.group.is_none()
        && pattern.fold.is_none()
        && atoms
            .iter()
            .filter_map(|atom| match atom {
                Atom::Text(s) if !s.is_empty() => Some(s.as_ref()),
                _ => None,
            })
            .max_by_key(|s| s.len())
            .is_some_and(|s| !text.contains(s))
    {
        return Some(Vec::new());
    }
    if atoms
        .last()
        .is_some_and(|atom| !possible_tail(atom, text, ascii, anchored))
    {
        return Some(Vec::new());
    }
    let mut ends: Vec<_> = (0..=text.len())
        .map(|i| {
            if !text.is_char_boundary(i) || anchored && i != text.len() {
                MISS
            } else {
                i
            }
        })
        .collect();
    let bytes = text.as_bytes();
    for atom in atoms.iter().rev() {
        let (repeat, optional) = match atom {
            Atom::Text(s) | Atom::FoldedText(s, _) => {
                literal_row(&mut ends, atom, s, text, ascii);
                continue;
            }
            Atom::Star => (true, true),
            Atom::Any | Atom::Class(..) | Atom::CharacterClass(_) => (false, false),
            Atom::Group(op @ (b'+' | b'*'), options) if options.iter().all(|seq| {
                matches!(seq.as_slice(), [Atom::Any | Atom::Class(..) | Atom::CharacterClass(_)]) ||
                matches!(seq.as_slice(), [Atom::Text(s) | Atom::FoldedText(s, _)] if s.chars().count()==1)
            }) => (true, *op == b'*'),
            Atom::Group(op @ (b'+' | b'*'), options) if options.iter().all(|seq| {
                matches!(seq.as_slice(), [Atom::Text(s)] if !s.is_empty())
            }) => {
                repeat_literals(&mut ends, bytes, options, *op == b'+', longest);
                continue;
            }
            _ => return None,
        };
        let mut stop = ends[text.len()];
        if !optional {
            ends[text.len()] = MISS;
        }
        let mut step = |i: usize, accepts: bool| {
            let tail = ends[i];
            let take = if accepts { stop } else { MISS };
            stop = if !repeat || take == MISS {
                tail
            } else if tail == MISS {
                take
            } else if longest {
                take.max(tail)
            } else {
                take.min(tail)
            };
            ends[i] = if optional { stop } else { take };
        };
        if ascii {
            let mask = match atom {
                Atom::Star => u128::MAX,
                Atom::Group(_, options) => options
                    .iter()
                    .try_fold(0, |m, seq| unit_mask(&seq[0]).map(|u| m | u))?,
                unit => unit_mask(unit)?,
            };
            for (i, b) in bytes.iter().enumerate().rev() {
                step(i, mask & (1 << b) != 0);
            }
        } else {
            // A native basic '?' can have byte-oriented semantics in the C locale.
            if pattern.group.is_none() && matches!(atom, Atom::Any) {
                return None;
            }
            crate::pattern::localized(|| {
                for (i, c) in text.char_indices().rev() {
                    let unit = |a: &Atom| match a {
                        Atom::Text(s) => s.starts_with(c),
                        Atom::FoldedText(s, locale) => s
                            .chars()
                            .next()
                            .is_some_and(|ch| super::super::same_letter(c, ch, *locale)),
                        _ => one_character::<false>(a, text, i).is_some(),
                    };
                    let ok = match atom {
                        Atom::Star => true,
                        Atom::Group(_, alternatives) => alternatives.iter().any(|s| unit(&s[0])),
                        a => unit(a),
                    };
                    step(i, ok);
                }
            });
        }
    }
    Some(ends)
}

// First compute zero or more copies in reverse. Every nonempty branch
// points to a completed cell. For +, walk forward to require one copy
// while the cells to the right still describe zero or more.
fn repeat_literals(
    ends: &mut [usize],
    text: &[u8],
    options: &[Vec<Atom>],
    required: bool,
    longest: bool,
) {
    let step = |i: usize, row: &[usize], mut best: usize| {
        for branch in options {
            let Atom::Text(s) = &branch[0] else {
                unreachable!()
            };
            if text[i..].starts_with(s.as_bytes()) {
                let end = row[i + s.len()];
                if end != MISS && (best == MISS || if longest { end > best } else { end < best }) {
                    best = end;
                }
            }
        }
        best
    };
    for i in (0..text.len()).rev() {
        ends[i] = step(i, ends, ends[i]);
    }
    if required {
        for i in 0..text.len() {
            ends[i] = step(i, ends, MISS);
        }
        ends[text.len()] = MISS;
    }
}

// The bulk matcher advances one scalar per list. Single-character
// collating symbols and equivalence members preserve that invariant.
fn single_character_symbols(pattern: &str) -> bool {
    let mut rest = pattern.as_bytes();
    while let Some(i) = memchr::memchr(b'[', rest) {
        rest = &rest[i..];
        if matches!(rest.get(1), Some(b'.' | b'=')) {
            let Some((n, _)) = crate::pattern::posix_list_item(rest) else {
                return false;
            };
            let member = &rest[2..n - 2];
            if std::str::from_utf8(member)
                .ok()
                .is_none_or(|name| name.chars().count() != 1)
                && !(rest[1] == b'.' && crate::pattern::bracket::portable_symbol(member).is_some())
            {
                return false;
            }
            rest = &rest[n..];
        } else {
            rest = &rest[1..];
        }
    }
    true
}

// A required literal outside every group must occur in the match. Rejecting it
// here avoids allocating a row when the subject cannot contain the pattern.
fn possible_tail(atom: &Atom, text: &str, ascii: bool, anchored: bool) -> bool {
    if let Atom::Group(b'+' | b'@', alternatives) = atom {
        return alternatives.iter().any(|sequence| {
            sequence
                .last()
                .is_none_or(|last| possible_tail(last, text, ascii, anchored))
        });
    }
    if anchored {
        return !matches!(super::literal_edge(atom, text, false), Ok(None));
    }
    match atom {
        Atom::Text(s) => memchr::memmem::find(text.as_bytes(), s.as_bytes()).is_some(),
        Atom::FoldedText(s, locale) => {
            if s.is_empty() {
                return true;
            }
            if ascii {
                let b = s.as_bytes()[0];
                memchr::memchr2(
                    b.to_ascii_uppercase(),
                    b.to_ascii_lowercase(),
                    text.as_bytes(),
                )
                .is_some()
            } else if s.len() <= 32 {
                text.char_indices()
                    .any(|(i, _)| crate::pattern::folded_prefix(&text[i..], s, *locale).is_some())
            } else {
                let mut found = false;
                kmp_folded(text, s, *locale, |_, _| {
                    found = true;
                    true
                });
                found
            }
        }
        _ => true,
    }
}

fn kmp_folded(
    text: &str,
    needle: &str,
    locale: CharacterLocale,
    mut emit: impl FnMut(usize, usize) -> bool,
) {
    if needle.is_empty() || needle.len() > text.len().saturating_mul(4) {
        return;
    }
    let lower = |c| crate::pattern::lower_char(c, locale);
    let pattern: Vec<_> = needle.chars().map(lower).collect();
    let m = pattern.len();
    let links = kmp_links(&pattern);
    // Original byte offsets are needed for overlapping matches when
    // folding changes UTF-8 width. Keep just the last m scalar starts.
    let mut starts = vec![0; m];
    let mut slot = 0;
    let mut n = 0;
    for (at, c) in text.char_indices() {
        starts[slot] = at;
        slot += 1;
        if slot == m {
            slot = 0;
        }
        n = kmp_step(&pattern, &links, n, &lower(c));
        if n == m {
            if emit(starts[slot], at + c.len_utf8()) {
                return;
            }
            n = links[n - 1];
        }
    }
}

fn kmp_bytes(text: &[u8], needle: &[u8], fold_ascii: bool, mut emit: impl FnMut(usize)) {
    let m = needle.len();
    if m == 0 || m > text.len() {
        return;
    }
    let pattern: std::borrow::Cow<'_, [u8]> = if fold_ascii {
        std::borrow::Cow::Owned(needle.to_ascii_lowercase())
    } else {
        std::borrow::Cow::Borrowed(needle)
    };
    let links = kmp_links(&pattern);
    let mut n = 0usize;
    for (i, &b) in text.iter().enumerate() {
        let b = if fold_ascii {
            b.to_ascii_lowercase()
        } else {
            b
        };
        n = kmp_step(&pattern, &links, n, &b);
        if n == m {
            emit(i + 1 - m);
            n = links[n - 1];
        }
    }
}

fn literal_row(ends: &mut [usize], atom: &Atom, needle: &str, text: &str, ascii: bool) {
    if !ascii && let Atom::FoldedText(_, locale) = atom {
        if needle.len() <= 32 {
            for (i, _) in text.char_indices() {
                ends[i] = crate::pattern::folded_prefix(&text[i..], needle, *locale)
                    .map_or(MISS, |n| ends[i + n]);
            }
            ends[text.len()] = MISS;
        } else if !needle.is_empty() {
            let mut cleared = 0;
            kmp_folded(text, needle, *locale, |start, end| {
                ends[cleared..start].fill(MISS);
                ends[start] = ends[end];
                cleared = start + 1;
                false
            });
            ends[cleared..].fill(MISS);
        }
        return;
    }
    let fold_ascii = matches!(atom, Atom::FoldedText(..));
    if needle.len() > 32 {
        let m = needle.len();
        let mut cleared = 0;
        kmp_bytes(text.as_bytes(), needle.as_bytes(), fold_ascii, |start| {
            ends[cleared..start].fill(MISS);
            ends[start] = ends[start + m];
            cleared = start + 1;
        });
        ends[cleared..].fill(MISS);
        return;
    }
    for i in 0..ends.len() {
        ends[i] = text
            .as_bytes()
            .get(i..i + needle.len())
            .filter(|candidate| {
                if fold_ascii {
                    candidate.eq_ignore_ascii_case(needle.as_bytes())
                } else {
                    *candidate == needle.as_bytes()
                }
            })
            .map_or(MISS, |_| ends[i + needle.len()]);
    }
}

fn unit_mask(atom: &Atom) -> Option<u128> {
    match atom {
        Atom::Any => Some(u128::MAX),
        Atom::Text(s) | Atom::FoldedText(s, _) if s.len() == 1 => {
            let b = s.as_bytes()[0];
            let mut bits = 1 << b;
            if matches!(atom, Atom::FoldedText(..)) && b.is_ascii_alphabetic() {
                bits |= 1 << (b ^ 0x20);
            }
            Some(bits)
        }
        Atom::Class(..) | Atom::CharacterClass(_) => Some(crate::pattern::localized(|| {
            let mut bits = 0;
            for b in 1..=127u8 {
                let buf = [b];
                if one_character::<false>(atom, std::str::from_utf8(&buf).unwrap(), 0).is_some() {
                    bits |= 1 << b;
                }
            }
            bits
        })),
        _ => None,
    }
}

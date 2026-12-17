// Argument completion is demand-driven. Read a bounded snapshot of the existing
// journal; never source a history line or expand one of its words.
use super::{decode, recall_file};
use crate::{Session, parser};
use foldhash::{HashMap, HashMapExt as _};
use std::borrow::Cow;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

fn project(dir: &Path) -> Option<&Path> {
    dir.ancestors().find(|p| p.join(".git").exists())
}

fn recent_journal<'a>(
    session: &Session,
    history: Option<&'a super::History>,
) -> Option<(Cow<'a, [u8]>, std::ops::Range<usize>)> {
    const WINDOW: u64 = 256 * 1024;
    let (mut input, meta) = super::open_journal(&recall_file(session)?).ok()?;
    // One byte of lookbehind distinguishes a complete first row from a fragment.
    let count = meta.len().min(WINDOW + 1);
    if count == 0 {
        return None;
    }
    let start = meta.len() - count;
    let data = if let Some((bytes, _)) = history
        .and_then(|h| h.window.matching(&meta))
        .and_then(|window| window.range(start, count as usize))
    {
        Cow::Borrowed(bytes)
    } else {
        let mut bytes = Vec::with_capacity(count as usize);
        input.seek(SeekFrom::Start(start)).ok()?;
        input.take(count).read_to_end(&mut bytes).ok()?;
        Cow::Owned(bytes)
    };
    let end = memchr::memrchr(b'\n', &data)?;
    let first = if count <= WINDOW {
        0
    } else {
        memchr::memchr(b'\n', &data[..end])? + 1
    };
    Some((data, first..end))
}

fn successful_rows<'a>(
    bytes: &'a [u8],
    needle: &str,
    editing: bool,
) -> Vec<(&'a str, &'a str, usize)> {
    // Group identical journal commands before parsing words and probing paths.
    // The first occurrence in the reverse scan sets the recency tie-break.
    let mut groups = Vec::new();
    let mut positions = HashMap::new();
    let finder = memchr::memmem::FinderRev::new(needle.as_bytes());
    // Reject several unrelated records with one search. Split only at
    // newlines so a long command or a quoted fragment stays in one block.
    let quote = |s: &[u8]| memchr::memrchr3(b'\\', b'\'', b'"', s);
    let mut rest = bytes;
    let blocks = std::iter::from_fn(|| {
        if rest.is_empty() {
            return None;
        }
        let end = rest.len().saturating_sub(2048);
        let start = memchr::memrchr(b'\n', &rest[..end]).map_or(0, |i| i + 1);
        let block = &rest[start..];
        rest = &rest[..start.saturating_sub(1)];
        Some(block)
    });
    let rows = blocks
        .filter(|block| {
            // A quote already requires row inspection. Avoid a second
            // literal search over the whole block in that common case.
            if quote(block).is_some() || finder.rfind(block).is_some() {
                return true;
            }
            if editing {
                crate::editor::preview::scan_input();
            }
            false
        })
        .flat_map(|block| block.rsplit(|&b| b == b'\n'));
    for (i, row) in rows.enumerate() {
        if editing && i % 64 == 0 {
            crate::editor::preview::scan_input();
        }
        // Most rows can be rejected before UTF-8 validation and field
        // parsing. A quoted or escaped argument may span multiple pieces.
        let Some(pos) = finder.rfind(row).or_else(|| quote(row)) else {
            continue;
        };
        let Ok(row) = std::str::from_utf8(row) else {
            continue;
        };
        let Some(record) = super::journal_record(row) else {
            continue;
        };
        if record.status != "0" {
            continue;
        }
        let (raw_dir, raw_line) = (record.dir, record.command);
        // A match in the metadata alone cannot produce an argument.
        if pos < row.len() - raw_line.len() && !raw_line.contains(['\\', '\'', '"']) {
            continue;
        }
        let index = *positions.entry((raw_dir, raw_line)).or_insert_with(|| {
            groups.push((raw_dir, raw_line, 0usize));
            groups.len() - 1
        });
        groups[index].2 += 1;
    }
    groups
}

// A journal escape, shell syntax, assignment prefix or reserved command
// needs the real decoder and parser. Borrow only unambiguous literal fields.
fn plain_command(line: &str) -> Option<(&str, impl Iterator<Item = &str>)> {
    if !line.bytes().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b' ' | b'-' | b'_' | b'.' | b'/' | b'=' | b':')
    }) {
        return None;
    }
    let mut fields = line.split_ascii_whitespace();
    let program = fields.next()?;
    (!program.contains('=') && !parser::reserved(program)).then_some((program, fields))
}

pub(crate) fn candidates(
    history: Option<&super::History>,
    session: &Session,
    words: &[String],
    current: usize,
    dirs: bool,
    mut origins: Option<&mut Vec<crate::complete::Origin>>,
) -> Vec<String> {
    let prefix = &words[current];
    let command = &words[0];
    let option = current
        .checked_sub(1)
        .filter(|&n| n > 0)
        .map(|n| words[n].as_str())
        .filter(|s| s.starts_with('-') && *s != "--");
    if current == 0 || prefix.starts_with('-') || (prefix.is_empty() && option.is_none()) {
        return Vec::new();
    }
    let Some((data, range)) = recent_journal(session, history) else {
        return Vec::new();
    };
    let bytes = &data[range];
    let Ok(cwd) = std::env::current_dir() else {
        return Vec::new();
    };
    let logical = session.get("PWD").unwrap_or_default();
    let root = std::cell::LazyCell::new(|| project(&cwd));
    let needle = if prefix.is_empty() {
        option.unwrap_or("")
    } else {
        prefix
    };
    // An idle tty poll costs tens of microseconds on macOS; asking for the
    // queued byte count keeps typeahead responsive without that cost.
    let editing = crate::editor::preview::active();
    let groups = successful_rows(bytes, needle, editing);
    let mut directories = HashMap::new();
    let mut path_kinds = HashMap::new();
    let mut best = 0;
    let mut scores = HashMap::new();
    for (i, (raw_dir, raw_line, occurrences)) in groups.into_iter().enumerate() {
        if editing && i % 64 == 0 {
            crate::editor::preview::scan_input();
        }
        let resolved = directories.entry(raw_dir).or_insert_with(|| {
            let dir = decode(raw_dir)?;
            let dir = Path::new(&dir);
            if dir == cwd || dir == Path::new(&logical) {
                return Some(cwd.clone());
            }
            let resolved = dir.canonicalize().ok()?;
            (resolved == cwd
                || root.is_some_and(|r| resolved.starts_with(r) && project(&resolved) == Some(r)))
            .then_some(resolved)
        });
        let Some(dir) = resolved.as_deref() else {
            continue;
        };
        let same_dir = dir == cwd;
        // Outside this directory only an option match can beat rank one.
        if !same_dir && best > 1 && option.is_none() {
            continue;
        }
        // A quoted or escaped spelling can produce a literal that does
        // not occur verbatim. Otherwise the rank bounds apply before parsing.
        if (best >= 3 || !same_dir && best > 1)
            && (!raw_line.contains(command)
                || (best == 4 || !same_dir) && option.is_some_and(|o| !raw_line.contains(o)))
            && !raw_line.contains(['\\', '\'', '"'])
        {
            continue;
        }
        let mut consider = |program: &str, previous: Option<&str>, arg: &str| {
            if arg.is_empty() || arg.starts_with('-') {
                return;
            }
            let same_option = program == command && option.is_some() && previous == option;
            if prefix.is_empty() && !same_option {
                return;
            }
            if !arg.starts_with(prefix) && !arg.split('/').any(|s| s.starts_with(prefix)) {
                return;
            }
            let path = Path::new(arg);
            let rank = if same_option && (same_dir || !arg.contains('/') || path.is_absolute()) {
                4
            } else if program == command && same_dir {
                3
            } else if same_dir {
                2
            } else {
                1
            };
            if rank < best {
                return;
            }
            let absolute;
            let lookup = if same_dir || path.is_absolute() {
                path
            } else {
                absolute = dir.join(path);
                absolute.as_path()
            };
            // Path equality ignores a trailing slash and "/.", both of
            // which require the preceding component to be a directory.
            let key = lookup.as_os_str();
            let is_dir = if let Some(kind) = path_kinds.get(key) {
                *kind
            } else {
                let kind = lookup.metadata().ok().map(|m| m.is_dir());
                path_kinds.insert(key.to_owned(), kind);
                kind
            };
            if (dirs && is_dir != Some(true)) || (rank < 4 && is_dir.is_none()) {
                return;
            }
            if rank > best {
                scores.clear();
                best = rank;
            }
            let mut value = if rank < 4 && !same_dir && !path.is_absolute() {
                lookup
                    .strip_prefix(&cwd)
                    .unwrap_or(lookup)
                    .to_str()
                    .filter(|s| !s.is_empty())
                    .unwrap_or(arg)
                    .to_owned()
            } else {
                arg.to_owned()
            };
            if is_dir == Some(true) && !value.ends_with('/') {
                value.push('/');
            }
            let order = scores.len();
            let origin = if is_dir == Some(true) {
                crate::complete::Origin::Directory
            } else if rank < 4 {
                crate::complete::Origin::Path
            } else {
                crate::complete::Origin::Word
            };
            let (count, _, last_row, _) =
                scores
                    .entry(value)
                    .or_insert((0usize, order, usize::MAX, origin));
            if *last_row != i {
                *count += occurrences;
                *last_row = i;
            }
        };
        if let Some((program, args)) = plain_command(raw_line) {
            let mut previous = program;
            for arg in args {
                consider(program, Some(previous), arg);
                previous = arg;
            }
            continue;
        }
        let Some(line) = decode(raw_line) else {
            continue;
        };
        let Ok(statements) = parser::parse_final(&line) else {
            continue;
        };
        for statement in statements {
            let mut single_words = None;
            let stages: &[parser::SimpleCommand<parser::Word>] = match &statement.command {
                parser::Command::Pipeline(pipeline) => pipeline,
                parser::Command::Simple(words) => {
                    single_words = Some(words.as_ref());
                    &[]
                }
                _ => continue,
            };
            let word_lists = single_words
                .into_iter()
                .chain(stages.iter().map(|s| s.words.as_slice()));
            for words in word_lists {
                let Some(program) = words.first().and_then(|w| w.as_literal()) else {
                    continue;
                };
                for pair in words.windows(2) {
                    let Some(arg) = pair[1].as_literal() else {
                        continue;
                    };
                    consider(program, pair[0].as_literal(), arg);
                }
            }
        }
    }
    let mut ranked: Vec<_> = scores.into_iter().collect();
    ranked.sort_unstable_by_key(|(_, (count, order, _, _))| (std::cmp::Reverse(*count), *order));
    ranked
        .into_iter()
        .map(|(word, (_, _, _, origin))| {
            if let Some(rows) = &mut origins {
                rows.push(origin);
            }
            word
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn borrowed_tail_needs_a_complete_matching_range() {
        let root = std::env::temp_dir().join(format!("tonari-args-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        std::fs::create_dir(root.join("tonari")).unwrap();
        let mut session = Session::default();
        session.assign("HOME", root.to_str().unwrap());
        session.assign("XDG_STATE_HOME", root.to_str().unwrap());
        session.assign("HISTFILE", root.join(".bash_history").to_str().unwrap());
        let path = super::super::file(&session).unwrap();
        let rows = "1\t1\t0\t/\t: padding\n".repeat(40000);
        std::fs::write(&path, format!("{rows}1\t1\t0\t/\t: amber\npartial")).unwrap();
        let mut history = crate::history::History::default();
        let check = |h: &crate::history::History, borrowed, last: &str| {
            let (data, range) = recent_journal(&session, Some(h)).unwrap();
            assert_eq!(matches!(data, Cow::Borrowed(_)), borrowed);
            let (disk, tail) = recent_journal(&session, None).unwrap();
            assert_eq!(data[range.clone()], disk[tail]);
            assert!(data[range].ends_with(last.as_bytes()));
        };
        let polls = std::cell::Cell::new(0);
        history.prepare_search(&session, &|| {
            polls.set(polls.get() + 1);
            polls.get() > 2
        });
        check(&history, false, "amber");
        history.prepare_search(&session, &|| false);
        check(&history, true, "amber");
        let replacement = path.with_extension("new");
        std::fs::write(&replacement, format!("{rows}1\t1\t0\t/\t: green\npartial")).unwrap();
        std::fs::rename(replacement, &path).unwrap();
        check(&history, false, "green");
        let first = "1\t1\t0\t/\t: amber\n";
        let tail = format!("{first}{}\n", "x".repeat(256 * 1024 - first.len() - 1));
        for prefix in ["z\n", "z", ""] {
            std::fs::write(&path, format!("{prefix}{tail}")).unwrap();
            let mut fresh = crate::history::History::default();
            fresh.prepare_search(&session, &|| false);
            for source in [None, Some(&fresh)] {
                let (data, range) = recent_journal(&session, source).unwrap();
                assert_eq!(data[range].starts_with(first.as_bytes()), prefix != "z");
            }
        }
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn block_filter_keeps_whole_rows_and_newest_group_order() {
        let padding = "1\t1\t0\t/\t: padding\n".repeat(300);
        let long = format!(": {}nee''dle", "p".repeat(3000));
        let hit = "1\t1\t0\t/\t: needle";
        for tail in [2047, 2048, 2049] {
            let rows = format!(
                "{hit}\n{padding}1\t1\t0\t/\t{long}\n{hit}\n{}",
                "x".repeat(tail)
            );
            assert_eq!(
                successful_rows(rows.as_bytes(), "needle", false),
                [("/", ": needle", 2), ("/", long.as_str(), 1)]
            );
        }
    }

    #[test]
    fn matching_metadata_does_not_hide_a_split_literal() {
        let rows = b"1\t1\t0\t/needle\t: other\n1\t1\t0\t/needle\t: nee''dle\n1\t1\t0\t/\t: needle";
        assert_eq!(
            successful_rows(rows, "needle", false),
            [("/", ": needle", 1), ("/needle", ": nee''dle", 1)]
        );
    }
}

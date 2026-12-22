use super::{Entries, History, InitialJournal, Session};
use crate::Flow;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

#[inline(never)]
pub(crate) fn run(session: &mut Session, words: &[String], status: u8, stage: bool) -> Flow {
    let args = &words[1..];
    if let Some(snapshot) = session.initial_history.take() {
        if words[0] == "history" && args.len() == 1 && args[0] == "-c" {
            let mut seen = std::rc::Rc::unwrap_or_clone(snapshot);
            seen.pinned = None;
            session.history_mut().imported = Some(seen);
        } else {
            let _ = snapshot.load(session);
        }
    }
    if words[0] == "fc" {
        match fc(session, args, status) {
            Ok(flow) => flow,
            Err(e) => {
                diagnostic!("fc: {}", crate::builtins::os_message(&e));
                Flow::Continue(1)
            }
        }
    } else {
        match history(session, args, stage) {
            Ok(flow) => flow,
            Err(e) => {
                diagnostic!("history: {}", crate::builtins::os_message(&e));
                Flow::Continue(if e.kind() == io::ErrorKind::InvalidInput {
                    2
                } else {
                    1
                })
            }
        }
    }
}

fn error(message: &str) -> io::Error {
    io::Error::other(message)
}

// A replacement owns only the last slot. Keep surviving physical
// lines with the original submission until its cwd and result are known.
fn discard_replaced_line(session: &mut Session) {
    let interactive = session.interactive;
    let h = session.history_mut();
    h.discard_current();
    if interactive && let Some(last) = h.current.take() {
        h.deferred = true;
        let start = (last + 1).saturating_sub(h.current_lines);
        for row in &mut h.state[start..=last] {
            row.deferred = true;
        }
    }
}

fn history(session: &mut Session, mut args: &[String], stage: bool) -> io::Result<Flow> {
    let mut file_operation = None;
    let (mut clear, mut store, mut print) = (false, false, false);
    let mut position_arg = None;
    while let Some(flag) = crate::builtins::flags::next(&mut args) {
        let mut flags = flag[1..].chars();
        while let Some(c) = flags.next() {
            match c {
                'a' | 'n' | 'r' | 'w' => {
                    if file_operation.is_some_and(|prior| prior != c) {
                        return Err(error("cannot use more than one of -anrw"));
                    }
                    file_operation = Some(c);
                }
                'c' => clear = true,
                's' => store = true,
                'p' => print = true,
                'd' => {
                    position_arg = Some(
                        crate::builtins::flags::value(flags.as_str(), &mut args).ok_or_else(
                            || {
                                io::Error::new(
                                    io::ErrorKind::InvalidInput,
                                    "-d: option requires an argument",
                                )
                            },
                        )?,
                    );
                    break;
                }
                _ => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("-{c}: invalid option"),
                    ));
                }
            }
        }
    }
    if clear {
        let h = session.history_mut();
        let revision = h.lines.revision.wrapping_add(1);
        *h = Entries {
            lines: super::LocalLines {
                revision,
                last_nonappend: revision,
                ..Default::default()
            },
            edited_in_memory: true,
            imported: h.imported.take(),
            local_writes: std::mem::take(&mut h.local_writes),
            incomplete_files: std::mem::take(&mut h.incomplete_files),
            ..Entries::default()
        };
        if args.is_empty() {
            return Ok(Flow::Continue(0));
        }
    }
    let operation = if store {
        Some('s')
    } else if print {
        Some('p')
    } else if position_arg.is_some() {
        Some('d')
    } else {
        file_operation
    };
    match operation {
        Some('s') => {
            if !args.is_empty() {
                if session
                    .history
                    .as_deref()
                    .is_some_and(|h| h.current.is_some())
                {
                    discard_replaced_line(session);
                }
                let text = match args {
                    [single] => std::borrow::Cow::Borrowed(single.as_str()),
                    _ => std::borrow::Cow::Owned(args.join(" ")),
                };
                if session.record_replay(text) && session.interactive && !session.history_deferred()
                {
                    let line = session.history_lines().last().unwrap().clone();
                    let cwd = session.get("PWD");
                    History::persist(session, &line, cwd.as_deref(), 0);
                }
            }
        }
        Some('d') => {
            let arg = position_arg
                .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "position required"))?;
            let h = session.history_mut();
            let range = arg.char_indices().skip(1).find(|&(_, c)| c == '-');
            let (first, last) = match range {
                None => {
                    let i = position(h, arg, h.lines.len())?;
                    (i, i)
                }
                // Like Bash, a non-numeric endpoint reports the whole range and
                // an out-of-range number reports itself. Position 0 is the first entry.
                Some((i, _)) => {
                    let end = h.lines.len();
                    let endpoint = |text: &str| {
                        let n = crate::builtins::integer_operand(text).ok_or_else(|| {
                            error(&format!("{arg}: history position out of range"))
                        })?;
                        let index = match n {
                            0 => 0,
                            1.. => n - 1 - h.base()? as i64,
                            _ => end as i64 + n,
                        };
                        usize::try_from(index)
                            .ok()
                            .filter(|&i| i < end)
                            .ok_or_else(|| error(&format!("{text}: history position out of range")))
                    };
                    let (first, last) = (endpoint(&arg[..i])?, endpoint(&arg[i + 1..])?);
                    if first > last {
                        return Ok(Flow::Continue(1));
                    }
                    (first, last)
                }
            };
            h.remove_range(first, last + 1);
            h.edited_in_memory = true;
        }
        Some('p') => {
            if args.is_empty() {
                return Ok(Flow::Continue(0));
            }
            session.history_mut().discard_current();
            let mut out = io::LineWriter::new(crate::builtins::StdoutFd(None));
            let mut status = 0;
            for arg in args {
                match super::expand::expand(session, arg) {
                    Ok(result) => writeln!(out, "{}", result.text)?,
                    Err(_) => {
                        diagnostic!("history: {arg}: history expansion failed");
                        status = 1;
                    }
                }
            }
            return Ok(Flow::Continue(status));
        }
        Some(op) => {
            if let Err(e) = history_file(session, op, args) {
                if e.raw_os_error().is_some() {
                    if op == 'a' {
                        let path = args
                            .first()
                            .cloned()
                            .or_else(|| session.get("HISTFILE"))
                            .unwrap_or_default();
                        diagnostic!(
                            "history: {path}: cannot create: {}",
                            crate::builtins::os_message(&e)
                        );
                    }
                    return Ok(Flow::Continue(1));
                }
                return Err(e);
            }
        }
        None => {
            let count = match args.first() {
                Some(value) => crate::builtins::integer_operand(value)
                    .map(i64::unsigned_abs)
                    .ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::InvalidInput,
                            format!("{value}: numeric argument required"),
                        )
                    })? as usize,
                None => usize::MAX,
            };
            if args.len() > 1 {
                diagnostic!("history: too many arguments");
                return Ok(crate::execute::discard_arguments(session, stage));
            }
            if let Some(h) = session.history.as_deref() {
                let format = session.get("HISTTIMEFORMAT").filter(|s| !s.is_empty());
                let mut out = io::BufWriter::new(crate::builtins::StdoutFd(None));
                let mut list = |stamp: &dyn Fn(i64) -> String| -> io::Result<()> {
                    let mut last_time = None;
                    let mut timestamp = String::new();
                    let base = h.base()?;
                    for i in h.lines.len().saturating_sub(count)..h.lines.len() {
                        let time = h.timestamps[i];
                        if format.is_some() && last_time != Some(time) {
                            timestamp = if time == super::UNKNOWN_TIME {
                                "??".into()
                            } else {
                                stamp(time)
                            };
                            last_time = Some(time);
                        }
                        writeln!(out, "{:5}  {timestamp}{}", base + i + 1, h.lines[i])?;
                    }
                    out.flush()
                };
                if let Some(f) = &format {
                    crate::shell_time::with_formatter(session, f, list)?;
                } else {
                    list(&|_| String::new())?;
                }
            }
        }
    }
    Ok(Flow::Continue(0))
}

fn position(h: &Entries, arg: &str, end: usize) -> io::Result<usize> {
    let n = crate::builtins::integer_operand(arg)
        .ok_or_else(|| error(&format!("{arg}: invalid number")))?;
    let i = if n < 0 {
        end as i64 + n
    } else {
        n - 1 - h.base()? as i64
    };
    usize::try_from(i)
        .ok()
        .filter(|i| *i < end)
        .ok_or_else(|| error(&format!("{arg}: history position out of range")))
}

// Read just the retained suffix, including both bytes of a marker when its
// start crosses a block boundary. Ignore empty lines and a trailing orphan marker.
fn timestamped_suffix(
    file: &File,
    len: u64,
    mut budget: usize,
    count_markers: bool,
) -> io::Result<u64> {
    const BLOCK: usize = 16384;
    let mut buf = [0u8; BLOCK + 2];
    let mut end = len;
    let mut content_lines = 0usize;
    while end > 0 {
        let start = end.saturating_sub(BLOCK as u64);
        let n = (end - start) as usize;
        let used = n + (len - end).min(2) as usize;
        file.read_exact_at(&mut buf[..used], start)?;
        for newline in memchr::memrchr_iter(b'\n', &buf[..n]) {
            let index = newline + 1;
            let tail = &buf[index..used];
            match tail {
                [b'#', digit, ..] if digit.is_ascii_digit() => {
                    if content_lines > 0 {
                        let lines = content_lines.saturating_add(usize::from(count_markers));
                        if lines >= budget {
                            return Ok(start + index as u64);
                        }
                        budget -= lines;
                    }
                    content_lines = 0;
                }
                [] | [b'\n', ..] | [b'\r', b'\n', ..] => {}
                _ => content_lines = content_lines.saturating_add(1),
            }
        }
        end = start;
    }
    Ok(0)
}

fn create_temp_file(path: PathBuf) -> io::Result<(File, PathBuf)> {
    let (file, name) = crate::temp::named(&path)?;
    Ok((file, std::ffi::OsString::from_vec(name.into_bytes()).into()))
}

// Replace the target only after writing and restoring its owner permissions.
// Group and other access is dropped, as GNU Bash does when it rewrites history.
fn replace_history(
    path: &Path,
    original: &std::fs::Metadata,
    write: impl FnOnce(&mut File) -> io::Result<()>,
) -> io::Result<std::fs::Metadata> {
    let (mut copy, temp) = create_temp_file(path.with_file_name(".tonari-history-XXXXXX"))?;
    let result = (|| {
        write(&mut copy)?;
        let meta = copy.metadata()?;
        if (meta.uid(), meta.gid()) != (original.uid(), original.gid())
            && unsafe { libc::fchown(copy.as_raw_fd(), original.uid(), original.gid()) } < 0
        {
            return Err(io::Error::last_os_error());
        }
        copy.set_permissions(std::fs::Permissions::from_mode(original.mode() & 0o600))?;
        let published = copy.metadata()?;
        std::fs::rename(&temp, path)?;
        Ok(published)
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}

pub(super) fn limit_plain_file(
    path: &Path,
    limit: usize,
    timed: bool,
    history: Option<&mut Entries>,
) -> io::Result<()> {
    let path = std::fs::canonicalize(path)?;
    let (mut source, metadata) = super::locked_history(
        &path,
        OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(libc::O_NONBLOCK),
    )?;
    if !metadata.is_file() || metadata.len() <= limit as u64 {
        return Ok(());
    }
    let mut pos = metadata.len();
    let mut header = [0; 2];
    if limit > 0
        && source.read_at(&mut header, 0)? == 2
        && header[0] == b'#'
        && header[1].is_ascii_digit()
    {
        pos = timestamped_suffix(&source, metadata.len(), limit, !timed)?;
        if pos == 0 {
            return Ok(());
        }
    } else if limit > 0 {
        pos = super::tail_lines_offset(&source, pos, limit)?;
        if pos == 0 {
            return Ok(());
        }
    }
    source.seek(SeekFrom::Start(pos))?;
    let new = replace_history(&path, &metadata, |copy| {
        io::copy(&mut source, copy).map(|_| ())
    })?;
    if let Some(history) = history {
        let identity = (metadata.dev(), metadata.ino());
        let new_identity = (new.dev(), new.ino());
        if let Some(seen) = history.imported.as_mut()
            && seen.identity == identity
        {
            seen.identity = new_identity;
            seen.len = seen.len.saturating_sub(pos);
            seen.modified = (new.mtime(), new.mtime_nsec());
        }
        history
            .local_writes
            .retain_file(identity, |(id, span, digest)| {
                if span.start < pos && pos < span.end {
                    if super::writes::file_hash(&source, span.clone()).ok() != Some(*digest) {
                        return false;
                    }
                    let Ok(hash) = super::writes::file_hash(&source, pos..span.end) else {
                        return false;
                    };
                    *digest = hash;
                }
                *id = new_identity;
                *span = span.start.saturating_sub(pos)..span.end.saturating_sub(pos);
                !span.is_empty()
            })?;
    }
    Ok(())
}

// A history file may be copied and extended under another name. Only skip
// previously imported bytes when that prefix still denotes the same commands.
fn imported_prefix(
    seen: &InitialJournal,
    file: &File,
    path: &Path,
    meta: &std::fs::Metadata,
) -> io::Result<u64> {
    if seen.len > meta.len() {
        return Ok(0);
    }
    if seen.identity == (meta.dev(), meta.ino()) {
        return Ok(seen.len);
    }
    if path == seen.path {
        return Ok(0);
    }
    let Ok(old) = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(&seen.path)
    else {
        return Ok(0);
    };
    let original = old.metadata()?;
    if (original.dev(), original.ino()) != seen.identity
        || original.len() < seen.len
        || !original.is_file()
    {
        return Ok(0);
    }
    let (mut left, mut right) = ([0u8; 4096], [0u8; 4096]);
    let mut pos = 0;
    while pos < seen.len {
        let n = (seen.len - pos).min(left.len() as u64) as usize;
        old.read_exact_at(&mut left[..n], pos)?;
        file.read_exact_at(&mut right[..n], pos)?;
        if left[..n] != right[..n] {
            return Ok(0);
        }
        pos += n as u64;
    }
    Ok(seen.len)
}

fn import_entry(
    h: &mut Entries,
    value: String,
    time: i64,
    limit: usize,
    private: bool,
    after: &Option<std::rc::Rc<super::JournalPosition>>,
) {
    h.append_line(value, false, false, !private);
    h.state.last_mut().unwrap().after.clone_from(after);
    h.timestamps.push(time);
    // Trim bounded batches while the intermediate window is unobservable.
    if h.lines.len().saturating_sub(limit) >= 1024 {
        h.trim_to(limit);
    }
}

fn bash_timestamp(line: &str) -> Option<i64> {
    let value = line.strip_prefix('#')?;
    let end = value
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(value.len());
    value[..end].parse().ok()
}

// Validate complete buffered lines together. Read through a boundary only
// when a single line spans buffers, or when an error needs its exact line.
// Skip an undecodable line and report it after the rest: one stray byte must
// not hide every later command. The visitor gets an empty block and the raw length.
fn read_history_blocks(
    reader: &mut impl BufRead,
    private: bool,
    mut visit: impl FnMut(&str, usize),
) -> io::Result<()> {
    let mut spill = Vec::new();
    let mut result = Ok(());
    loop {
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() {
            return result;
        }
        if let Some(end) = memchr::memrchr(b'\n', bytes) {
            let lines = std::str::from_utf8(&bytes[..=end]).or_else(|e| {
                // Import the complete valid prefix together before reporting the
                // bad line; retrying one valid line at a time rescans the buffer.
                let last = memchr::memrchr(b'\n', &bytes[..e.valid_up_to()]).ok_or(e)?;
                std::str::from_utf8(&bytes[..=last])
            });
            if let Ok(lines) = lines {
                let consumed = lines.len();
                visit(lines, consumed);
                reader.consume(consumed);
                continue;
            }
        }
        spill.clear();
        reader.read_until(b'\n', &mut spill)?;
        let partial = private && !spill.ends_with(b"\n");
        match std::str::from_utf8(&spill) {
            Ok(_) if partial => return result,
            Ok(line) => visit(line, spill.len()),
            Err(e) if partial && e.error_len().is_none() => return result,
            Err(_) => {
                result = Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "stream did not contain valid UTF-8",
                ));
                if partial {
                    return result;
                }
                visit("", spill.len());
            }
        }
    }
}

// The visitor gets None for a skipped line, which is not a blank line of a
// multiline command.
fn read_history_lines(
    reader: &mut impl BufRead,
    private: bool,
    mut visit: impl FnMut(Option<&str>, usize),
) -> io::Result<()> {
    read_history_blocks(reader, private, |block, len| {
        if block.is_empty() {
            visit(None, len);
        }
        for raw in block.split_inclusive('\n') {
            let line = raw.strip_suffix('\n').unwrap_or(raw);
            visit(Some(line.strip_suffix('\r').unwrap_or(line)), raw.len());
        }
    })
}

// Only the final HISTSIZE commands of a validated block can survive the
// import. Count the earlier events without storing their text or timestamps.
fn read_bounded_plain(
    reader: &mut impl BufRead,
    h: &mut Entries,
    limit: usize,
    after: &Option<std::rc::Rc<super::JournalPosition>>,
    offset: &mut u64,
) -> io::Result<()> {
    read_history_blocks(reader, true, |block, len| {
        *offset += len as u64;
        if limit == 0 {
            return;
        }
        let text = block.trim_matches('\n');
        let commands = text
            .split_terminator('\n')
            .map(|line| line.strip_suffix('\r').unwrap_or(line))
            .filter(|line| !line.is_empty());
        let mut skip = 0;
        if memchr::memchr_iter(b'\n', text.as_bytes()).count() >= limit {
            let count = commands.clone().count();
            skip = count.saturating_sub(limit);
            h.trim_to(limit.saturating_sub(count));
            h.base += skip;
        }
        for command in commands.skip(skip) {
            import_entry(
                h,
                command.to_owned(),
                super::UNKNOWN_TIME,
                limit,
                false,
                after,
            );
        }
    })
}

pub(super) fn history_file(session: &mut Session, op: char, args: &[String]) -> io::Result<()> {
    if args.len() > 1 {
        return Err(error("too many arguments"));
    }
    let timestamped = session.get("HISTTIMEFORMAT").is_some();
    let histfile = session.get("HISTFILE");
    let chosen = args.first().map(String::as_str).or(histfile.as_deref());
    let chosen = chosen
        .filter(|s| !s.is_empty())
        .ok_or_else(|| error("HISTFILE: parameter null or not set"))?;
    let private = args.is_empty() && super::default_history(session, Path::new(chosen));
    if private && matches!(op, 'a' | 'w') {
        return Ok(());
    } // The private journal is written when a command finishes.
    let path = if private {
        super::file(session)
    } else {
        Some(PathBuf::from(chosen))
    };
    let Some(path) = path else { return Ok(()) };
    if matches!(op, 'r' | 'n') {
        read_history_file(session, path, op, private, timestamped)
    } else {
        write_history_file(session, &path, op, timestamped)
    }
}

// Only the final HISTSIZE valid records can survive an explicit private
// import. Count the earlier events for Bash's numbering without allocating
// or decoding their commands. Malformed tails use the ordinary reader.
fn bounded_journal(file: &mut File, len: u64, limit: usize) -> io::Result<Option<(u64, usize)>> {
    if len < 128 * 1024 || limit == 0 || limit as u64 > len / 8 {
        return Ok(None);
    }
    let start = super::tail_lines_offset(file, len, limit)?;
    if start == 0 {
        return Ok(None);
    }
    let mut count = |start, bytes| -> io::Result<usize> {
        file.seek(SeekFrom::Start(start))?;
        super::count_records((&*file).take(bytes))
    };
    if count(start, len - start)? < limit {
        return Ok(None);
    }
    Ok(Some((start, count(0, start)?)))
}

fn read_history_file(
    session: &mut Session,
    path: PathBuf,
    op: char,
    private: bool,
    timestamped: bool,
) -> io::Result<()> {
    let mut file = match File::open(&path) {
        Ok(file) => file,
        Err(e) if private && e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => {
            // A write-only history file also has unread contents to preserve.
            if let Ok(meta) = std::fs::metadata(&path)
                && meta.is_file()
            {
                session
                    .history_mut()
                    .mark_incomplete((meta.dev(), meta.ino()), true);
            }
            return Err(e);
        }
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::from_raw_os_error(libc::EINVAL));
    }
    let identity = (meta.dev(), meta.ino());
    if op == 'n'
        && meta.is_file()
        && session
            .history
            .as_deref()
            .and_then(|h| h.imported.as_ref())
            .is_some_and(|seen| seen.identity == identity && seen.len == meta.len())
    {
        return Ok(());
    }
    let limit = session.history_limit();
    let skip = if op == 'r' && private && meta.is_file() {
        let retained = bounded_journal(&mut file, meta.len(), limit).ok().flatten();
        file.seek(SeekFrom::Start(0))?;
        if let Some((offset, skipped)) = retained {
            let history = session.history_mut();
            history.trim_to(0);
            history.base += skipped;
            offset
        } else {
            0
        }
    } else if op == 'n' && meta.is_file() {
        session
            .history
            .as_deref()
            .and_then(|h| h.imported.as_ref())
            .map_or(Ok(0), |seen| imported_prefix(seen, &file, &path, &meta))?
    } else {
        0
    };
    let mut skip = skip;
    let mut local = Vec::new();
    if op == 'n'
        && !private
        && let Some(h) = &session.history
    {
        h.local_writes.visit_file(identity, |(_, span, digest)| {
            if span.end <= meta.len()
                && span.end > skip
                && super::writes::file_hash(&file, span.clone())? == *digest
            {
                if span.start <= skip {
                    skip = skip.max(span.end);
                } else {
                    local.push(span.clone());
                }
            }
            Ok(())
        })?;
    }
    if !local.is_sorted_by_key(|span| span.start) {
        local.sort_unstable_by_key(|span| span.start);
    }
    const PLAIN_BLOCK: usize = 64 * 1024;
    let _pages = super::import_pages(limit, meta.len().saturating_sub(skip));
    // A full block cannot contain more than one nonempty command per two bytes.
    let bounded_plain = op == 'r'
        && !private
        && !timestamped
        && meta.is_file()
        && meta.len() >= 2 * PLAIN_BLOCK as u64
        && limit < PLAIN_BLOCK / 2
        && limit as u64 <= meta.len() / 8;
    let mut reader = if meta.len() >= 2 * PLAIN_BLOCK as u64 {
        BufReader::with_capacity(PLAIN_BLOCK, file)
    } else {
        BufReader::new(file)
    };
    let marked = if private || !meta.is_file() {
        false
    } else if skip > 0 {
        let mut header = [0; 2];
        reader.get_ref().read_at(&mut header, 0)? == 2
            && header[0] == b'#'
            && header[1].is_ascii_digit()
    } else {
        matches!(reader.fill_buf()?, [b'#', digit, ..] if digit.is_ascii_digit())
    };
    let mut offset = skip;
    let mut timestamp = None;
    let mut marker_offset = None;
    let mut multiline = marked && timestamped;
    let mut recognize = marked || timestamped;
    let default_time = if timestamped || marked {
        unsafe { crate::sys::time(std::ptr::null_mut()) }
    } else {
        super::UNKNOWN_TIME
    };
    if skip > 0 {
        reader.seek(SeekFrom::Start(skip))?;
    }
    let owner = session.shell_pid();
    let after = (!private)
        .then(|| super::JournalPosition::snapshot(session))
        .flatten();
    let h = session.history_mut();
    let mut pending: Option<(String, i64)> = None;
    let mut previous = if !private && skip > 0 {
        h.state.iter().rposition(|s| !s.pending)
    } else {
        None
    };
    let result = if private {
        super::read_journal(
            &mut reader,
            || false,
            &mut offset,
            |record| {
                if limit == 0 || op == 'n' && record.pid.parse::<u32>().ok() == Some(owner) {
                    return;
                }
                if let Some(value) = super::decode(record.command) {
                    let seconds = record
                        .time
                        .and_then(|s| s.parse().ok())
                        .unwrap_or(super::UNKNOWN_TIME);
                    import_entry(h, value, seconds, limit, true, &after);
                }
            },
        )
        .map(|_| ())
    } else {
        let visit = |line: Option<&str>, n: usize| {
            let start = offset;
            offset += n as u64;
            if !local.is_empty() {
                let i = local.partition_point(|span| span.end <= start);
                if local.get(i).is_some_and(|span| span.contains(&start)) {
                    if let Some((value, time)) = pending.take() {
                        import_entry(h, value, time, limit, private, &after);
                    }
                    previous = None;
                    timestamp = None;
                    marker_offset = None;
                    return;
                }
            }
            let Some(line) = line else { return };
            if offset == n as u64
                && line.starts_with('#')
                && line.as_bytes().get(1).is_some_and(u8::is_ascii_digit)
            {
                recognize = true;
                multiline = timestamped;
            }
            if recognize && let Some(ts) = bash_timestamp(line) {
                if let Some((value, time)) = pending.take() {
                    import_entry(h, value, time, limit, private, &after);
                }
                previous = None;
                timestamp = Some(ts);
                marker_offset = Some(offset - n as u64);
                return;
            }
            if multiline
                && timestamp.is_none()
                && let Some(last) = pending.as_mut().map(|(text, _)| text).or_else(|| {
                    previous.and_then(|i| {
                        h.erase_counts = None;
                        h.lines.get_mut(i)
                    })
                })
            {
                let added = 1 + line.len();
                if last.capacity() - last.len() < added {
                    // Only multiline entries need headroom for continuation lines.
                    last.reserve(added.max(32));
                }
                last.push('\n');
                last.push_str(line);
                return;
            }
            if line.is_empty() {
                return;
            }
            marker_offset = None;
            let seconds = timestamp.take().unwrap_or(default_time);
            if limit != 0 {
                if multiline {
                    pending = Some((line.to_owned(), seconds));
                } else {
                    import_entry(h, line.to_owned(), seconds, limit, false, &after);
                }
            }
        };
        if bounded_plain && !marked && reader.buffer().len() >= 2 {
            read_bounded_plain(&mut reader, h, limit, &after, &mut offset)
        } else {
            read_history_lines(&mut reader, meta.is_file(), visit)
        }
    };
    if let Some((value, time)) = pending {
        import_entry(h, value, time, limit, private, &after);
    }
    h.trim_to(limit);
    if result.is_err() || !private && meta.is_file() && offset < meta.len() {
        h.mark_incomplete(identity, result.is_err());
    } else {
        h.incomplete_files
            .retain(|(id, hard)| *id != identity || *hard && op != 'r');
    }
    h.local_writes.retain_file(identity, |(_, span, _)| {
        span.end > offset && span.end <= meta.len()
    })?;
    h.imported = Some(InitialJournal {
        path,
        identity,
        len: marker_offset.unwrap_or(offset),
        modified: (meta.mtime(), meta.mtime_nsec()),
        events: Default::default(),
        pinned: None,
    });
    result
}

fn write_history_file(
    session: &mut Session,
    path: &Path,
    op: char,
    timestamped: bool,
) -> io::Result<()> {
    let (file, meta) = super::locked_history(
        path,
        OpenOptions::new()
            .write(true)
            .create(true)
            .append(matches!(op, 'a' | 'S'))
            .mode(0o600),
    )?;
    let h = session.history_mut();
    let op = if op == 'S' {
        if !meta.is_file()
            || h.imported.as_ref().is_none_or(|seen| {
                seen.identity != (meta.dev(), meta.ino())
                    || seen.len != meta.len()
                    || seen.modified != (meta.mtime(), meta.mtime_nsec())
            })
        {
            'a'
        } else {
            'w'
        }
    } else {
        op
    };
    if op == 'w' && h.incomplete_inode((meta.dev(), meta.ino())) {
        return Err(error("refusing to overwrite incompletely read history"));
    }
    let previous = (meta.dev(), meta.ino());
    let tracked = op == 'a'
        && meta.is_file()
        && !h.imported.as_ref().map_or(meta.len() == 0, |seen| {
            seen.identity == previous && (meta.len() == 0 || seen.len == meta.len())
        });
    let mut recorded = Vec::new();
    let first = if op == 'a' { h.written } else { 0 };
    let mut write = |target: &File| -> io::Result<()> {
        let mut output = super::writes::Writer {
            output: io::BufWriter::new(target),
            hash: tracked.then_some(0),
            pos: meta.len(),
        };
        if op == 'a'
            && meta.is_file()
            && meta.len() > 0
            && h.state[first..].iter().any(|s| s.pending)
        {
            // Retain write-only and FIFO semantics on the primary descriptor.
            // Only a readable regular file needs this optional boundary check.
            let input = OpenOptions::new()
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .open(path);
            if let Ok(input) = input {
                let original = input.metadata()?;
                if (original.dev(), original.ino()) == (meta.dev(), meta.ino()) {
                    let mut last = [0];
                    input.read_exact_at(&mut last, meta.len() - 1)?;
                    if last != *b"\n" {
                        output.write_all(b"\n")?;
                    }
                }
            }
        }
        for i in first..h.lines.len() {
            if op == 'a' && !h.state[i].pending {
                continue;
            }
            let start = output.pos;
            if tracked {
                output.hash = Some(0);
            }
            let time = h.timestamps[i];
            if timestamped && time != super::UNKNOWN_TIME {
                writeln!(output, "#{time}")?;
            }
            writeln!(output, "{}", h.lines[i])?;
            if let Some(hash) = output.hash {
                recorded.push((start..output.pos, hash));
            }
        }
        output.flush()
    };
    let completed = if op == 'w' && meta.is_file() {
        let target = std::fs::canonicalize(path)?;
        let new = replace_history(&target, &meta, |file| write(file))?;
        h.local_writes
            .retain_file((meta.dev(), meta.ino()), |_| false)?;
        Some((new, 0))
    } else {
        write(&file)?;
        if meta.is_file() && h.state[first..].iter().any(|s| s.pending) {
            Some((file.metadata()?, meta.len()))
        } else {
            None
        }
    };
    if let Some((new, start)) = completed {
        let identity = (new.dev(), new.ino());
        let previous = (meta.dev(), meta.ino());
        if h.imported.as_ref().map_or(start == 0, |seen| {
            seen.identity == previous && (start == 0 || seen.len == start)
        }) {
            h.imported = Some(InitialJournal {
                path: path.to_owned(),
                identity,
                len: new.len(),
                modified: (new.mtime(), new.mtime_nsec()),
                events: Default::default(),
                pinned: None,
            });
        } else if start < new.len() {
            for (span, hash) in recorded {
                h.local_writes.record(identity, span, hash);
            }
        }
    }
    for state in &mut h.state[first..] {
        state.pending = false;
    }
    h.written = h.lines.len();
    h.lost_pending = false;
    Ok(())
}

// Bash's fc_gethnum accepts only an optional minus sign. `+1` is a prefix to
// search for, like any other text.
fn event_number(value: &str) -> Option<i64> {
    if value.starts_with('+') {
        return None;
    }
    match value.parse::<i64>() {
        Ok(n) => Some(n),
        Err(e)
            if value
                .trim_start_matches(['-', '+'])
                .bytes()
                .all(|b| b.is_ascii_digit()) =>
        {
            match e.kind() {
                std::num::IntErrorKind::PosOverflow => Some(i64::MAX),
                std::num::IntErrorKind::NegOverflow => Some(i64::MIN),
                _ => None,
            }
        }
        Err(_) => None,
    }
}

fn fc_usage(reason: &str) -> Flow {
    diagnostic!("fc: {reason}");
    stderr_line!("fc: usage: fc [-e ename] [-lnr] [first] [last] or fc -s [pat=rep] [command]");
    Flow::Continue(2)
}

fn fc(session: &mut Session, mut args: &[String], status: u8) -> io::Result<Flow> {
    let (mut list, mut reverse, mut numbers, mut substitute) = (false, false, true, false);
    let mut editor = None;
    while let Some((arg, rest)) = args.split_first() {
        if arg == "--" {
            args = rest;
            break;
        }
        if !arg.starts_with('-') || arg == "-" || event_number(arg).is_some() {
            break;
        }
        args = rest;
        let mut flags = arg[1..].chars();
        while let Some(flag) = flags.next() {
            match flag {
                'l' => list = true,
                'r' => reverse = true,
                'n' => numbers = false,
                's' => substitute = true,
                'e' => {
                    let Some(value) = crate::builtins::flags::value(flags.as_str(), &mut args)
                    else {
                        return Ok(fc_usage("-e: option requires an argument"));
                    };
                    editor = Some(value);
                    break;
                }
                _ => return Ok(fc_usage(&format!("-{flag}: invalid option"))),
            }
        }
    }
    substitute |= editor == Some("-");
    list &= !substitute;
    let replacements = if substitute {
        args.iter().take_while(|word| word.contains('=')).count()
    } else {
        0
    };
    let (replacements, args) = args.split_at(replacements);
    if session.posix && args.len() > if substitute { 1 } else { 2 } {
        return Err(error("too many arguments"));
    }
    // GNU fc -s takes all leading substitutions and replays only the
    // first event operand. In ordinary mode trailing operands are ignored.
    let args = if substitute {
        &args[..args.len().min(1)]
    } else {
        args
    };
    let h = session.history.as_deref();
    let end = h.map_or(0, |h| h.current.unwrap_or(h.lines.len()));
    if end == 0 {
        return if list && !substitute {
            Ok(Flow::Continue(0))
        } else {
            Err(error("no command found"))
        };
    }
    let h = h.unwrap();
    let select = |arg: &String, first: bool| {
        if let Some(n) = event_number(arg) {
            if n < 0 {
                return Ok(end.saturating_sub(n.unsigned_abs() as usize));
            }
            if n == 0 {
                return if arg.starts_with('-') {
                    if list {
                        Ok(h.lines.len() - 1)
                    } else {
                        Err(error(if substitute {
                            "no command found"
                        } else {
                            "invalid history specification"
                        }))
                    }
                } else {
                    Ok(end - 1)
                };
            }
            if n == i64::MAX {
                return Ok(end - 1);
            }
            let index = (n as usize).checked_sub(h.base()? + 1);
            Ok(index
                .filter(|i| *i < end)
                .unwrap_or(if first && !substitute { 0 } else { end - 1 }))
        } else {
            h.lines[..end]
                .iter()
                .rposition(|s| s.starts_with(arg))
                .ok_or_else(|| error("no command found"))
        }
    };
    let mut first = args
        .first()
        .map(|arg| select(arg, true))
        .transpose()?
        .unwrap_or_else(|| end.saturating_sub(if list { 16 } else { 1 }));
    let mut last = args
        .get(1)
        .map(|arg| select(arg, false))
        .transpose()?
        .unwrap_or(if list { first.max(end - 1) } else { first });
    if first > last {
        std::mem::swap(&mut first, &mut last);
        reverse = true;
    }
    let mut source = String::new();
    let mut out = list.then(|| io::LineWriter::new(crate::builtins::StdoutFd(None)));
    let base = if list && numbers { h.base()? } else { 0 };
    for step in 0..=last - first {
        let i = if reverse { last - step } else { first + step };
        if list && numbers {
            source.push_str(itoa::Buffer::new().format(base + i + 1));
        }
        if list {
            source.push_str(if session.posix { "\t" } else { "\t " });
        }
        source.push_str(&h.lines[i]);
        source.push('\n');
        if source.len() >= 16384
            && let Some(out) = &mut out
        {
            out.write_all(source.as_bytes())?;
            source.clear();
        }
    }
    if let Some(mut out) = out {
        out.write_all(source.as_bytes())?;
        return Ok(Flow::Continue(0));
    }
    for replacement in replacements {
        let (before, after) = replacement.split_once('=').unwrap();
        if !before.is_empty() && source.contains(before) {
            source = source.replace(before, after);
        }
    }
    // An editor function may inspect, replace or clear history. Remove
    // the invocation first and keep its admission decision across the call.
    let excluded = session.interactive && h.current.is_none();
    if !excluded {
        discard_replaced_line(session);
    }
    if !substitute {
        let program = editor
            .map(str::to_owned)
            .filter(|s| !s.is_empty())
            .or_else(|| session.get("FCEDIT").filter(|s| !s.is_empty()))
            .or_else(|| session.get("EDITOR").filter(|s| !s.is_empty()))
            .unwrap_or_else(|| if session.posix { "ed" } else { "vi" }.into());
        source = match edit_text(session, &program, &source, status)? {
            Ok(s) => s,
            Err(f) => return Ok(f),
        };
    }
    // An ignored interactive invocation has no history slot to replace.
    // Replaying it must neither expose excluded text nor leave a stale
    // current entry for the next fc. Scripted fc still records its replay.
    stderr_text!("{source}");
    if !substitute {
        return Ok(crate::input::replay_text(
            session, &source, status, !excluded,
        ));
    }
    if !excluded {
        let entry = source.strip_suffix('\n').unwrap_or(&source);
        if session.record_replay(std::borrow::Cow::Borrowed(entry)) && session.interactive {
            let h = session.history_mut();
            h.current = h.lines.len().checked_sub(1);
            h.current_lines = 1;
        }
    }
    Ok(crate::eval_text(session, &source, status))
}

pub(crate) fn edit_text(
    session: &mut Session,
    program: &str,
    source: &str,
    status: u8,
) -> io::Result<Result<String, Flow>> {
    let (mut file, path) =
        crate::temp::in_directory(crate::temp::preferred(session).as_deref(), |dir| {
            create_temp_file(dir.join("tonari-fc.XXXXXX"))
        })?;
    let edited: io::Result<Result<String, Flow>> = (|| {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        file.write_all(source.as_bytes())?;
        drop(file);
        let name = path
            .to_str()
            .ok_or_else(|| error("expected UTF-8 temporary path"))?;
        let mut command = String::with_capacity(program.len() + name.len() + 3);
        command.push_str(program);
        command.push(' ');
        crate::word::quote::push_single_quote(&mut command, name);
        let flow = crate::eval_text(session, &command, status);
        if !matches!(flow, Flow::Continue(0)) {
            return Ok(Err(flow));
        }
        Ok(Ok(std::fs::read_to_string(&path)?))
    })();
    let _ = std::fs::remove_file(path);
    edited
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_records_survive_buffer_boundaries() {
        let bytes = "雪\r\n\nlast".as_bytes();
        for capacity in 1..=bytes.len() + 1 {
            for private in [true, false] {
                let mut reader = BufReader::with_capacity(capacity, bytes);
                let mut seen = Vec::new();
                read_history_lines(&mut reader, private, |s, n| {
                    seen.push((s.map(str::to_owned), n))
                })
                .unwrap();
                let mut expected = vec![(Some("雪".to_owned()), 5), (Some(String::new()), 1)];
                if !private {
                    expected.push((Some("last".to_owned()), 4));
                }
                assert_eq!(seen, expected);
            }
            let mut invalid = BufReader::with_capacity(capacity, &b"one\n\xffx\ntwo\n"[..]);
            let mut seen = Vec::new();
            let result = read_history_lines(&mut invalid, false, |s, n| {
                seen.push((s.map(str::to_owned), n))
            });
            assert_eq!(result.unwrap_err().kind(), io::ErrorKind::InvalidData);
            assert_eq!(
                seen,
                [
                    (Some("one".to_owned()), 4),
                    (None, 3),
                    (Some("two".to_owned()), 4)
                ]
            );
        }
    }
}

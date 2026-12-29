use std::fs::{self, OpenOptions};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, FileExt, MetadataExt, OpenOptionsExt};
use std::path::PathBuf;

use crate::Session;

pub(super) const DEFAULT_HISTSIZE: usize = 500;

fn tail_lines_offset(file: &fs::File, len: u64, lines: usize) -> std::io::Result<u64> {
    tail_start(file, len, lines, false)
}

fn tail_start(file: &fs::File, len: u64, mut lines: usize, backfill: bool) -> std::io::Result<u64> {
    if lines == 0 {
        return Ok(len);
    }
    let mut pos = len;
    let mut block = [0u8; 16384];
    while pos > 0 {
        let n = pos.min(block.len() as u64) as usize;
        pos -= n as u64;
        file.read_exact_at(&mut block[..n], pos)?;
        for i in memchr::memrchr_iter(b'\n', &block[..n]) {
            if lines == 0 {
                // On malformed input reuse the rest of this block, without
                // pulling in a potentially huge command from the next block.
                let boundary = if backfill {
                    memchr::memchr(b'\n', &block[..i]).unwrap_or(i)
                } else {
                    i
                };
                return Ok(pos + boundary as u64 + 1);
            }
            lines -= 1;
        }
    }
    Ok(0)
}

pub(crate) struct SearchQuery {
    pub text: String,
    pub skip: usize,
    // Earliest prefix produced by this edit, at a UTF-8 boundary.
    pub shortest: usize,
    // A paste or recalled query is one edit. Its interior prefixes were never requested.
    pub atomic: Vec<(usize, usize)>,
}

type HistoryLookup<'a, T> = dyn FnMut(&str, usize) -> Result<Option<T>, ()> + 'a;

enum Hint {
    Local(usize),
    Shared(usize),
    Older,
}

const MAX_HINT_PREFIX: usize = 64 * 1024;

#[derive(Clone, Default)]
struct PrefixHint {
    query: String,
    matched: Option<usize>,
    missed: Option<Miss>,
}

#[derive(Clone, Copy)]
enum Miss {
    // A full scan bounds the longest prefix that any row shares.
    Shared(usize),
    // A failed extension still knows the winner before the edit.
    Resumed { length: usize, index: usize },
}

impl PrefixHint {
    // Extending a prefix can only remove matches. Resume before the previous
    // winner if it no longer matches, and remember only completed searches.
    fn find<'a>(
        &mut self,
        prefix: &str,
        mut end: usize,
        block: usize,
        get: impl Fn(usize) -> &'a str,
        mut may_scan: impl FnMut() -> bool,
    ) -> Result<Option<usize>, ()> {
        let matches = |line: &str| line.len() > prefix.len() && line.starts_with(prefix);
        let mut resumed = None;
        if !self.query.is_empty() && prefix.starts_with(&self.query) {
            let Some(index) = self.matched else {
                return Ok(None);
            };
            if matches(get(index)) {
                return Ok(Some(index));
            }
            end = index;
            resumed = Some(Miss::Resumed {
                length: self.query.len(),
                index,
            });
        } else if self.query.starts_with(prefix) {
            match self.missed {
                Some(Miss::Shared(n)) if prefix.len() > n => return Ok(None),
                Some(Miss::Resumed { length, index }) if prefix.len() == length => {
                    // Restore the hit for queued refinements too. Pending
                    // acceptance can prevent another scan on the next key.
                    self.query.truncate(length);
                    self.matched = Some(index);
                    self.missed = None;
                    return Ok(Some(index));
                }
                _ => {}
            }
        }
        // Only a search over the whole population can bound shorter queries.
        let mut shared = (resumed.is_none() && prefix.len() <= MAX_HINT_PREFIX).then_some(0);
        let mut found = None;
        while end != 0 {
            if !may_scan() {
                return Err(());
            }
            let start = end.saturating_sub(block);
            found = (start..end).rev().find(|&i| {
                let line = get(i);
                // A mismatch at the next byte rules out both a hit and a
                // longer shared prefix. An exact-length row has no suffix,
                // so keep checking older rows even if the bound is full.
                if let Some(n) = shared
                    && n < prefix.len()
                    && line.as_bytes().get(n) != Some(&prefix.as_bytes()[n])
                {
                    return false;
                }
                if matches(line) {
                    return true;
                }
                if let Some(shared) = &mut shared {
                    let common = line
                        .bytes()
                        .zip(prefix.bytes())
                        .take_while(|(a, b)| a == b)
                        .count();
                    *shared = (*shared).max(common);
                }
                false
            });
            if found.is_some() {
                break;
            }
            end = start;
        }
        // A large pasted draft can disappear at Ctrl-C without a history edit.
        // The previous, shorter query is still valid for the same population.
        if prefix.len() <= MAX_HINT_PREFIX {
            crate::session::copy_text(&mut self.query, prefix);
            self.matched = found;
            self.missed = resumed
                .or_else(|| shared.map(Miss::Shared))
                .filter(|_| found.is_none());
        }
        Ok(found)
    }
}

pub(crate) struct DirectionalRows {
    pub start: u64,
    pub preceding: usize,
    pub selected: usize,
    pub rows: Vec<String>,
}

#[derive(Default)]
pub struct History {
    journal_cursor: Option<(window::Stamp, String, usize, usize)>,
    pub(crate) last_missing: Option<std::rc::Rc<str>>,
    pub(crate) last_search: String,
    displayed: Option<Hint>,
    shared: JournalEntries,
    shared_hint: PrefixHint,
    journal: Option<(u64, u64)>,
    snapshot: (u64, i64, i64),
    pending_tail: bool,
    offset: u64,
    tail_start: u64,
    older_prefix: String,
    older_match: Option<String>,
    search_buffer: Vec<u8>,
    window: window::Window,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum View {
    Unread,
    Recent,
    All,
}

fn default_history(session: &Session, path: &std::path::Path) -> bool {
    path.file_name().is_some_and(|s| s == ".bash_history")
        && session
            .personal_home()
            .is_some_and(|home| path.parent() == Some(std::path::Path::new(home.as_ref())))
}

fn custom_history(session: &Session) -> Option<String> {
    let path = session.scalar_setting("HISTFILE")?;
    if path.is_empty()
        || path == "/dev/null"
        || default_history(session, std::path::Path::new(path.as_ref()))
    {
        return None;
    }
    Some(path.into_owned())
}

pub(crate) fn load_script_history(session: &mut Session) {
    if session.get("HISTSIZE").is_none() && session.history_capacity.is_none() {
        session.assign("HISTSIZE", "500");
    }
    if let Some(path) = custom_history(session)
        && fs::metadata(&path).is_ok_and(|m| m.is_file())
    {
        let _ = commands::history_file(session, 'r', &[path]);
    }
}

pub(crate) fn start_interactive(session: &mut Session) {
    let hist_size = session.get("HISTSIZE").unwrap_or_else(|| {
        let value = DEFAULT_HISTSIZE.to_string();
        session.assign("HISTSIZE", &value);
        value
    });
    if session.get("HISTFILESIZE").is_none() {
        session.assign("HISTFILESIZE", &hist_size);
    }
    if let Some(path) = custom_history(session) {
        if fs::metadata(&path).is_ok_and(|m| m.is_file())
            && let Err(e) = commands::history_file(session, 'r', &[path])
        {
            diagnostic!("history: {}", crate::builtins::os_message(&e));
        }
    } else {
        session.initial_history = InitialJournal::snapshot(session).map(std::rc::Rc::new);
    }
}

pub(crate) fn finish_interactive(session: &mut Session) {
    if session
        .history
        .as_ref()
        .is_none_or(|h| h.written == h.lines.len())
    {
        return;
    }
    if let Some(path) = custom_history(session) {
        let limit = session
            .scalar_setting("HISTFILESIZE")
            .and_then(|s| history_size(&s));
        let timestamped = session.get("HISTTIMEFORMAT").is_some();
        let incomplete = session
            .history
            .as_ref()
            .is_some_and(|h| h.incomplete(std::path::Path::new(&path)));
        let limit = limit.filter(|&n| !incomplete && n != usize::MAX);
        // Startup code can add history and exit before this file is loaded.
        // Preserve existing entries when saving to a different or unread file.
        let imported = session.history.as_ref().and_then(|h| h.imported.as_ref());
        let unread = imported.is_none_or(|h| h.path != std::path::Path::new(&path));
        let op = if session.shopt.histappend
            || incomplete
            || unread
            || !session.history.as_ref().unwrap().lost_pending
        {
            'a'
        } else {
            'S' // Replace only if the file still matches the imported snapshot.
        };
        if let Err(e) =
            commands::history_file(session, op, std::slice::from_ref(&path)).and_then(|()| {
                limit.map_or(Ok(()), |n| {
                    commands::limit_plain_file(std::path::Path::new(&path), n, timestamped, None)
                })
            })
        {
            diagnostic!("history: {}", crate::builtins::os_message(&e));
        }
    }
}

// Another shell rewriting a large history file holds the lock for longer than
// one append. Wait long enough for that, so that the line is not lost, but
// only once: while that file's lock stays held, later writes to it give up
// almost at once. Other files still get the full wait.
const LOCK_WAIT: std::time::Duration = std::time::Duration::from_secs(2);
const HELD_LOCK_WAIT: std::time::Duration = std::time::Duration::from_millis(20);
thread_local! {
    // A few files at most: HISTFILE, the journal and explicit history -w FILE.
    static LOCK_HELD: std::cell::RefCell<Vec<(u64, u64)>> = const { std::cell::RefCell::new(Vec::new()) };
}

// A writer can open the old inode before waiting on the replacing writer.
fn lock_if_current(
    file: &fs::File,
    path: &std::path::Path,
) -> std::io::Result<Option<fs::Metadata>> {
    // Pipes and terminals have no shared contents to protect, and Darwin
    // rejects flock on a pipe. `history -w /dev/stdout | cat` still writes.
    let opened = file.metadata()?;
    if !opened.is_file() {
        return Ok(Some(opened));
    }
    // Any process that can open the file for reading can hold this lock.
    // Writers hold it for one append or rewrite, so wait for a bounded time
    // and then skip this write instead of stalling the prompt.
    let id = Some((opened.dev(), opened.ino()));
    let held = |id: (u64, u64)| LOCK_HELD.with_borrow(|files| files.contains(&id));
    let limit = if id.is_some_and(held) {
        HELD_LOCK_WAIT
    } else {
        LOCK_WAIT
    };
    let started = std::time::Instant::now();
    let mut pause = std::time::Duration::from_micros(500);
    loop {
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            if let Some(id) = id {
                LOCK_HELD.with_borrow_mut(|files| files.retain(|&file| file != id));
            }
            break;
        }
        let error = std::io::Error::last_os_error();
        match error.kind() {
            std::io::ErrorKind::Interrupted => continue,
            std::io::ErrorKind::WouldBlock if started.elapsed() < limit => {
                std::thread::sleep(pause);
                pause = (pause * 2).min(std::time::Duration::from_millis(16));
            }
            std::io::ErrorKind::WouldBlock => {
                if let Some(id) = id.filter(|&id| !held(id)) {
                    LOCK_HELD.with_borrow_mut(|files| {
                        if files.len() == 16 {
                            files.remove(0);
                        }
                        files.push(id);
                    });
                }
                return Err(error);
            }
            _ => return Err(error),
        }
    }
    let opened = file.metadata()?;
    // Follow a user-configured HISTFILE symlink to its current target.
    match fs::metadata(path) {
        Ok(current) if (opened.dev(), opened.ino()) == (current.dev(), current.ino()) => {
            Ok(Some(opened))
        }
        Ok(_) => Ok(None),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn locked_history(
    path: &std::path::Path,
    options: &OpenOptions,
) -> std::io::Result<(fs::File, fs::Metadata)> {
    for _ in 0..16 {
        let file = options.open(path)?;
        if let Some(opened) = lock_if_current(&file, path)? {
            return Ok((file, opened));
        }
    }
    Err(std::io::Error::other("history file repeatedly replaced"))
}

// Open nonblocking before checking the descriptor: a renamed journal can be a FIFO.
fn open_journal(path: &std::path::Path) -> std::io::Result<(fs::File, fs::Metadata)> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK)
        .open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    Ok((file, metadata))
}

// An explicit clear/delete edits the shell's recall list. Older shared records
// remain durable and can still be imported explicitly with history -r/-n.
fn recall_file(session: &Session) -> Option<PathBuf> {
    if session
        .history
        .as_deref()
        .is_some_and(|h| h.edited_in_memory)
    {
        None
    } else {
        file(session)
    }
}

fn file(session: &Session) -> Option<PathBuf> {
    let setting = session.scalar_setting("HISTFILE")?;
    if setting.is_empty()
        || setting == "/dev/null"
        || session.scalar_setting("HISTFILESIZE").as_deref() == Some("0")
    {
        return None;
    }
    let history = std::path::Path::new(setting.as_ref());
    if !default_history(session, history) {
        return None;
    }
    let dir = session
        .get("XDG_STATE_HOME")
        .filter(|v| PathBuf::from(v).is_absolute())
        .map(PathBuf::from)
        .or_else(|| {
            session
                .personal_home()
                .map(|h| std::path::Path::new(h.as_ref()).join(".local/state"))
        })?;
    Some(dir.join("tonari/history"))
}

fn encode(value: &str, out: &mut String) {
    for c in value.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(c),
        }
    }
}

// Commands share one allocation, so loading or discarding a million journal
// records does not require a million separate heap operations.
#[derive(Default)]
struct JournalEntries {
    text: String,
    ends: Vec<usize>,
}

impl JournalEntries {
    fn get(&self, index: usize) -> &str {
        let start = index.checked_sub(1).map_or(0, |i| self.ends[i]);
        &self.text[start..self.ends[index]]
    }

    fn push(&mut self, value: &str) {
        let start = self.text.len();
        if !decode_into(value, &mut self.text) {
            self.text.truncate(start);
            return;
        }
        self.ends.push(self.text.len());
    }
}

// Versions share pid, status, directory and command fields. Timestamped
// journals add a Unix second after the version. Search skips it as text.
fn journal_fields(row: &str) -> Option<(&str, Option<&str>)> {
    if let Some(body) = row.strip_prefix("1\t") {
        return Some((body, None));
    }
    let (timestamp, body) = row.strip_prefix("2\t")?.split_once('\t')?;
    Some((body, Some(timestamp)))
}

struct JournalRecord<'a> {
    time: Option<&'a str>,
    pid: &'a str,
    status: &'a str,
    dir: &'a str,
    command: &'a str,
}

fn journal_record(row: &str) -> Option<JournalRecord<'_>> {
    let (body, time) = journal_fields(row)?;
    let (pid, rest) = body.split_once('\t')?;
    let (status, rest) = rest.split_once('\t')?;
    let (dir, command) = rest.split_once('\t')?;
    Some(JournalRecord {
        time,
        pid,
        status,
        dir,
        command,
    })
}

// Borrow complete rows from the reader. Only records crossing a buffer
// boundary need a copy. Keep the offset at the last complete newline even
// when the record is malformed or the final row is still being written.
fn read_journal(
    mut reader: impl BufRead,
    mut input_ready: impl FnMut() -> bool,
    offset: &mut u64,
    mut visit: impl FnMut(JournalRecord<'_>),
) -> std::io::Result<bool> {
    let mut partial = Vec::new();
    loop {
        if input_ready() {
            return Ok(false);
        }
        let chunk = match reader.fill_buf() {
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            result => result?,
        };
        if chunk.is_empty() {
            return Ok(true);
        }
        let mut start = 0;
        for end in memchr::memchr_iter(b'\n', chunk) {
            let line = &chunk[start..end];
            start = end + 1;
            *offset += (partial.len() + line.len() + 1) as u64;
            let row = if partial.is_empty() {
                line
            } else {
                partial.extend_from_slice(line);
                &partial
            };
            if let Ok(row) = std::str::from_utf8(row)
                && let Some(record) = journal_record(row.strip_suffix('\r').unwrap_or(row))
            {
                visit(record);
            }
            partial.clear();
        }
        partial.extend_from_slice(&chunk[start..]);
        let length = chunk.len();
        reader.consume(length);
    }
}

// Share the record parser with imports, including its treatment of invalid
// rows. Dispatch once per input block rather than specializing for each reader.
fn count_records(mut input: impl Read) -> std::io::Result<usize> {
    let reader: &mut dyn Read = &mut input;
    let mut count = 0;
    read_journal(
        BufReader::with_capacity(64 * 1024, reader),
        || false,
        &mut 0,
        |row| {
            if !row.command.contains('\\') || decode(row.command).is_some() {
                count += 1;
            }
        },
    )?;
    Ok(count)
}

fn command_field(row: &str) -> Option<&str> {
    Some(journal_record(row)?.command)
}

// Old journals and unmarked Bash files may have no creation timestamp.
const UNKNOWN_TIME: i64 = i64::MIN;

fn decode(value: &str) -> Option<String> {
    let mut out = String::with_capacity(value.len());
    decode_into(value, &mut out).then_some(out)
}

fn decode_into(value: &str, out: &mut String) -> bool {
    let mut rest = value;
    while let Some((literal, escaped)) = rest.split_once('\\') {
        out.push_str(literal);
        let byte = match escaped.as_bytes().first() {
            Some(b'n') => '\n',
            Some(b'r') => '\r',
            Some(b't') => '\t',
            Some(b'\\') => '\\',
            _ => {
                return false;
            }
        };
        out.push(byte);
        rest = &escaped[1..];
    }
    out.push_str(rest);
    true
}

pub(crate) mod arguments;
mod filter;
pub(crate) use filter::Filter;
pub(crate) mod commands;
pub(crate) mod direction;
pub(crate) mod expand;
mod window;
mod writes;

// Keep the live window contiguous for prefix and reverse searches. Dropping
// an entry frees its string immediately, but moves the live suffix in batches.
#[derive(Clone, Default)]
struct HistoryWindow<T> {
    values: Vec<T>,
    head: usize,
}

impl<T> std::ops::Deref for HistoryWindow<T> {
    type Target = [T];

    fn deref(&self) -> &[T] {
        &self.values[self.head..]
    }
}

impl<T> std::ops::DerefMut for HistoryWindow<T> {
    fn deref_mut(&mut self) -> &mut [T] {
        &mut self.values[self.head..]
    }
}

impl<T: Default> HistoryWindow<T> {
    fn push(&mut self, value: T) {
        self.values.push(value);
    }

    fn remove(&mut self, start: usize, end: usize) {
        if start == 0 {
            self.discard(end);
        } else {
            self.values.drain(self.head + start..self.head + end);
            crate::session::trim_vec(&mut self.values);
        }
    }

    fn discard(&mut self, count: usize) {
        self.head += count;
        if self.head >= self.len() || self.head >= 256 && self.head >= self.len() / 4 {
            self.values.drain(..self.head);
            crate::session::trim_vec(&mut self.values);
            self.head = 0;
        } else {
            self.values[self.head - count..self.head].fill_with(T::default);
        }
    }

    fn prepend(&mut self, mut prefix: Vec<T>) {
        prefix.extend(self.values.drain(self.head..));
        self.values = prefix;
        self.head = 0;
    }
}

#[derive(Clone)]
struct JournalPosition {
    identity: (u64, u64),
    end: u64,
}

impl JournalPosition {
    fn snapshot(session: &Session) -> Option<std::rc::Rc<Self>> {
        if !session.interactive {
            return None;
        }
        let (file, meta) = open_journal(&recall_file(session)?).ok()?;
        Some(std::rc::Rc::new(Self {
            identity: (meta.dev(), meta.ino()),
            end: complete_journal_end(&file, meta.len(), || false).ok()?,
        }))
    }
}

// Writers publish complete newline-terminated records. Ignore an unfinished
// tail when positioning a memory-only import between journal records.
fn complete_journal_end(
    file: &fs::File,
    mut end: u64,
    waiting: impl Fn() -> bool,
) -> std::io::Result<u64> {
    if end == 0 {
        return Ok(0);
    }
    let mut last = [0];
    file.read_exact_at(&mut last, end - 1)?;
    if last == *b"\n" {
        return Ok(end);
    }
    // Only a torn tail needs a backwards scan. Batch long partial writes
    // without reserving a large stack buffer for the common case.
    let mut block = vec![0; end.min(128 * 1024) as usize];
    while end > 0 {
        if waiting() {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let count = end.min(block.len() as u64) as usize;
        end -= count as u64;
        file.read_exact_at(&mut block[..count], end)?;
        if let Some(i) = memchr::memrchr(b'\n', &block[..count]) {
            return Ok(end + i as u64 + 1);
        }
    }
    Ok(0)
}

#[derive(Clone, Default)]
struct RecordState {
    deferred: bool,
    pending: bool,
    memory_only: bool,
    after: Option<std::rc::Rc<JournalPosition>>,
}

// Keep a local suggestion with the rows it searched. Every mutable access
// invalidates the match, including deletion, prepending and bounded eviction.
#[derive(Clone, Default)]
struct LocalLines {
    rows: HistoryWindow<String>,
    words: expand::WordCache,
    revision: u64,
    last_nonappend: u64,
    hint: std::cell::RefCell<PrefixHint>,
}

impl LocalLines {
    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
        crate::session::copy_text(&mut self.hint.get_mut().query, "");
    }

    fn remove(&mut self, start: usize, end: usize) {
        self.changed();
        self.last_nonappend = self.revision;
        self.words.forget(&self.rows[start..end]);
        self.rows.remove(start, end);
    }

    fn push(&mut self, line: String) {
        self.changed();
        self.rows.push(line);
    }
}

impl std::ops::Deref for LocalLines {
    type Target = HistoryWindow<String>;

    fn deref(&self) -> &Self::Target {
        &self.rows
    }
}

impl std::ops::DerefMut for LocalLines {
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.changed();
        self.last_nonappend = self.revision;
        self.words.clear();
        &mut self.rows
    }
}

// Keep the same inode across rotation until the first absolute lookup.
// A positional read lets forked shells count without sharing a seek offset.
enum PrefixCount {
    Pending(crate::execute::fd::PrivateFile, u64),
    Known(usize),
}

struct PrefixReader<'a> {
    file: &'a fs::File,
    offset: u64,
    end: u64,
}

impl Read for PrefixReader<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        let want = (self.end - self.offset).min(out.len() as u64) as usize;
        if want == 0 {
            return Ok(0);
        }
        let n = self.file.read_at(&mut out[..want], self.offset)?;
        if n == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        self.offset += n as u64;
        // Truncation followed by a rewrite can leave enough bytes but
        // split a record at what was the saved window's first boundary.
        if self.offset == self.end && out[n - 1] != b'\n' {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(n)
    }
}

#[derive(Clone, Default)]
pub(crate) struct Entries {
    lines: LocalLines,
    erase_counts: Option<foldhash::HashMap<u64, usize>>,
    timestamps: HistoryWindow<i64>,
    base: usize,
    // Absolute event numbers need the count outside the saved window.
    // Ordinary recall only uses indices within the window.
    startup: Option<std::rc::Rc<std::cell::RefCell<PrefixCount>>>,
    current: Option<usize>,
    current_lines: usize,
    // Continuations were admitted with the first line, even if deletion
    // or HISTSIZE later leaves just one of them.
    current_block: bool,
    replay_context: Option<(Option<String>, u8)>,
    deferred: bool,
    // A later history -r/-n can interleave imported entries with local edits.
    state: HistoryWindow<RecordState>,
    memory_only: usize,
    written: usize,
    lost_pending: bool,
    edited_in_memory: bool,
    incomplete_files: Vec<((u64, u64), bool)>,
    imported: Option<InitialJournal>,
    // Local appends beyond an unread prefix must be skipped by history -n.
    local_writes: writes::Writes,
}

#[derive(Clone)]
pub(crate) struct InitialJournal {
    path: PathBuf,
    identity: (u64, u64),
    len: u64,
    modified: (i64, i64),
    events: std::cell::OnceCell<usize>,
    pinned: Option<crate::execute::fd::PrivateFile>,
}

// Large imports grow several parallel vectors. Release superseded buffers
// during growth and the final buffers when the shell clears its history.
fn import_pages(limit: usize, bytes: u64) -> crate::TransientPages {
    crate::TransientPages::enter(limit >= 4096 && bytes >= 64 * 1024)
}

impl InitialJournal {
    pub(crate) fn snapshot(session: &Session) -> Option<Self> {
        let path = file(session)?;
        let (journal, m) = open_journal(&path).ok()?;
        if session
            .history
            .as_deref()
            .and_then(|h| h.imported.as_ref())
            .is_some_and(|seen| seen.path == path && seen.identity == (m.dev(), m.ino()))
        {
            return None;
        }
        // A later append can truncate an unfinished record. Only committed
        // bytes belong to the startup snapshot and the history -n cursor.
        let len = complete_journal_end(&journal, m.len(), || false).ok()?;
        (len > 0).then(|| Self {
            path,
            identity: (m.dev(), m.ino()),
            len,
            modified: (m.mtime(), m.mtime_nsec()),
            events: Default::default(),
            pinned: None,
        })
    }

    fn open(&self) -> Option<fs::File> {
        if let Some(saved) = &self.pinned {
            return saved.with_file(|f| {
                (f.metadata().ok()?.len() >= self.len).then(|| f.try_clone().ok())?
            });
        }
        let (file, meta) = open_journal(&self.path).ok()?;
        ((meta.dev(), meta.ino()) == self.identity && meta.len() >= self.len).then_some(file)
    }

    // The snapshot ends at a complete newline. A long or invalid last
    // record needs the normal reader to find the most recent valid command.
    fn last_matches(&mut self, text: &str) -> Option<bool> {
        let file = self.open()?;
        let mut buf = [0; 4096];
        let n = self.len.min(buf.len() as u64) as usize;
        file.read_exact_at(&mut buf[..n], self.len - n as u64)
            .ok()?;
        let bytes = buf[..n].strip_suffix(b"\n")?;
        let start = match memchr::memrchr(b'\n', bytes) {
            Some(i) => i + 1,
            None if n as u64 == self.len => 0,
            None => return None,
        };
        let row = std::str::from_utf8(&bytes[start..]).ok()?;
        let command = command_field(row.strip_suffix('\r').unwrap_or(row))?;
        let matched = if command.contains('\\') {
            decode(command)? == text
        } else {
            command == text
        };
        // Once a saved command determines admission, a rename before
        // recall must not make that same command disappear.
        if matched && self.pinned.is_none() {
            self.pinned = Some(crate::execute::fd::PrivateFile::new(file).ok()?);
        }
        Some(matched)
    }

    fn events(&self) -> usize {
        if let Some(count) = self.events.get() {
            return *count;
        }
        // A temporary failure to open the file must not become a cached zero.
        if let Some(file) = self.open()
            && let Ok(count) = count_records(PrefixReader {
                file: &file,
                offset: 0,
                end: self.len,
            })
        {
            let _ = self.events.set(count);
            return count;
        }
        0
    }

    // The editor already reads the shared journal in windows. History builtins
    // need only the startup suffix permitted by HISTSIZE, on first access.
    fn load(&self, session: &mut Session) -> std::io::Result<()> {
        let Some(journal) = self.open() else {
            // Keep event numbers already published by HISTCMD on rotation.
            session.history_mut().base += self.events.get().copied().unwrap_or(0);
            return Ok(());
        };
        // Select the same saved window as an immediate recall. Local
        // commands evict its oldest entries and advance the history base.
        let limit = session.history_limit();
        let mut end = self.len;
        let mut start = tail_lines_offset(&journal, end, limit)?;
        let _pages = import_pages(limit, end - start);
        let mut older = Vec::new();
        let mut timestamps = Vec::new();
        loop {
            let reader = BufReader::new(PrefixReader {
                file: &journal,
                offset: start,
                end,
            });
            let mut complete = start;
            let first = older.len();
            read_journal(
                reader,
                || false,
                &mut complete,
                |record| {
                    if let Some(text) = decode(record.command) {
                        older.push(text);
                        timestamps.push(
                            record
                                .time
                                .and_then(|s| s.parse().ok())
                                .unwrap_or(UNKNOWN_TIME),
                        );
                    }
                },
            )?;
            if complete != end {
                return Ok(());
            }
            let done = start == 0 || older.len() >= limit;
            // Malformed records do not occupy history slots. Only when
            // backfilling, collect batches newest first and reverse once.
            if !done || end != self.len {
                older[first..].reverse();
                timestamps[first..].reverse();
            }
            if done {
                break;
            }
            end = start;
            start = tail_start(&journal, end, limit - older.len(), true)?;
        }
        let extra = older.len().saturating_sub(limit);
        if end != self.len {
            older.truncate(limit);
            timestamps.truncate(limit);
            older.reverse();
            timestamps.reverse();
        }
        // Resolve short prefixes with the open file. For large journals
        // defer the scan until a number is needed, and skip the loaded rows.
        let mut skipped = extra;
        let mut prefix = None;
        if limit != 0 && start != 0 {
            if let Some(count) = self.events.get() {
                skipped = count.saturating_sub(older.len());
            } else if start <= 16384 {
                skipped += count_records(PrefixReader {
                    file: &journal,
                    offset: 0,
                    end: start,
                })?;
            } else {
                let file = crate::execute::fd::PrivateFile::new(journal)?;
                prefix = Some(std::rc::Rc::new(std::cell::RefCell::new(
                    PrefixCount::Pending(file, start),
                )));
            }
        }
        let h = session.history_mut();
        let n = older.len();
        h.erase_counts = None;
        h.lines.prepend(older);
        h.current = h.current.map(|index| index + n);
        h.timestamps.prepend(timestamps);
        h.state.prepend(vec![RecordState::default(); n]);
        h.written += n;
        h.base += skipped;
        h.startup = prefix;
        h.trim_to(limit);
        h.imported = Some(Self {
            pinned: None,
            ..self.clone()
        });
        Ok(())
    }
}

fn history_size(value: &str) -> Option<usize> {
    if value.is_empty() {
        return Some(usize::MAX);
    }
    let n = crate::builtins::integer_operand(value)?;
    Some(usize::try_from(n).unwrap_or(usize::MAX))
}

struct HistoryInsertion {
    ignore_duplicates: bool,
    erase_duplicates: bool,
}

impl Session {
    pub(crate) fn history_number(&self) -> usize {
        self.history.as_ref().map_or(1, |h| {
            h.base().unwrap_or(h.base) + h.current.unwrap_or(h.lines.len()) + 1
        })
    }
    pub(crate) fn history_command_number(&self) -> usize {
        self.initial_history
            .as_ref()
            .filter(|_| self.history_limit() != 0)
            .map_or(0, |journal| journal.events())
            + self
                .history
                .as_ref()
                .map_or(0, |h| h.base().unwrap_or(h.base) + h.lines.len())
    }
    pub(crate) fn history_lines(&self) -> &[String] {
        self.history.as_deref().map_or(&[], |h| &h.lines[..])
    }
    pub(crate) fn history_revision(&self) -> u64 {
        self.history.as_deref().map_or(0, |h| h.lines.revision)
    }

    pub(crate) fn history_appends_since(&self, revision: u64) -> Option<usize> {
        let rows = &self.history.as_ref()?.lines;
        (rows.last_nonappend <= revision).then(|| rows.revision.wrapping_sub(revision) as usize)
    }

    fn history_mut(&mut self) -> &mut Entries {
        std::rc::Rc::make_mut(self.history.get_or_insert_with(Default::default))
    }
    pub(crate) fn apply_history_limit(&mut self, name: &str, value: &str) {
        let Some(limit) = history_size(value) else {
            if name == "HISTSIZE" {
                self.history_capacity.get_or_insert(usize::MAX);
            }
            return;
        };
        if name == "HISTSIZE" {
            // Apply the old bound before changing it, just as if the user
            // had already recalled an entry. Raising it cannot undo eviction.
            if self.initial_history.is_some() && self.history_limit() != limit {
                self.load_initial_history();
            }
            self.history_capacity = Some(limit);
            if let Some(history) = self.history.as_mut() {
                std::rc::Rc::make_mut(history).trim_to(limit);
            }
        } else if limit != usize::MAX
            && let Some(path) = self
                .get("HISTFILE")
                .filter(|s| !s.is_empty() && s != "/dev/null")
        {
            let path = std::path::Path::new(&path);
            // The default history is Tonari's shared journal. The user's Bash
            // file remains independent. Explicit plain history uses line limits.
            if default_history(self, path) {
                return;
            }
            let timed = self.get("HISTTIMEFORMAT").is_some();
            let history = self.history.as_mut().map(std::rc::Rc::make_mut);
            if history.as_ref().is_some_and(|h| h.incomplete(path)) {
                return;
            }
            if let Err(e) = commands::limit_plain_file(path, limit, timed, history)
                && e.kind() != std::io::ErrorKind::NotFound
            {
                diagnostic!("{}: {}", path.display(), crate::builtins::os_message(&e));
            }
        }
    }

    pub(crate) fn load_initial_history(&mut self) {
        if let Some(snapshot) = self.initial_history.take() {
            let _ = snapshot.load(self);
        }
    }

    fn history_limit(&self) -> usize {
        self.history_capacity.unwrap_or(usize::MAX)
    }
    pub(crate) fn begin_history_line(&mut self, text: &str) -> bool {
        if !self.history_enabled {
            return false;
        }
        self.begin_replay_line(text)
    }

    pub(crate) fn begin_replay_line(&mut self, text: &str) -> bool {
        let limit = self.history_limit();
        if limit == 0 {
            return false;
        }
        let text = text.strip_suffix('\n').unwrap_or(text);
        let normalized;
        let text = if self.shopt.cmdhist && !self.shopt.lithist && text.contains('\n') {
            normalized = crate::parser::history_command(text);
            &normalized
        } else {
            text
        };
        // When cmdhist is off, only the first physical line is tested
        // against HISTCONTROL and HISTIGNORE. Continuations stay together.
        let first = if self.shopt.cmdhist {
            text
        } else {
            text.split('\n').find(|line| !line.is_empty()).unwrap_or("")
        };
        // A pattern containing the previous command needs its text, not
        // just the exact-match result of the bounded tail probe.
        if self.initial_history.is_some()
            && self.history_lines().is_empty()
            && self
                .scalar_setting("HISTIGNORE")
                .is_some_and(|s| split_histignore(&s).any(|p| p != "&" && p.contains('&')))
        {
            self.load_initial_history();
        }
        let Some(mut policy) = self.history_insertion(first, self.history_lines().last()) else {
            return false;
        };
        if policy.ignore_duplicates
            && self.history_lines().is_empty()
            && let Some(saved) = &mut self.initial_history
        {
            match std::rc::Rc::make_mut(saved).last_matches(first) {
                Some(true) => return false,
                Some(false) => {}
                None => {
                    self.load_initial_history();
                    if self
                        .history_lines()
                        .last()
                        .is_some_and(|last| last == first)
                    {
                        return false;
                    }
                }
            }
        }
        if policy.erase_duplicates {
            self.load_initial_history();
        }
        if !text.contains('\n') || self.shopt.cmdhist {
            self.push_history_limited(std::borrow::Cow::Borrowed(text), true, limit, &policy);
        } else {
            let mut count = 0;
            for line in text.split('\n').filter(|s| !s.is_empty()) {
                self.push_history_limited(std::borrow::Cow::Borrowed(line), true, limit, &policy);
                policy.erase_duplicates = false;
                count += 1;
            }
            let h = self.history_mut();
            h.current_lines = count.min(limit);
            h.current_block = count > 1;
        }
        true
    }
    #[cfg(test)]
    fn push_history(&mut self, text: &str, current: bool) {
        let limit = self.history_limit();
        self.push_history_limited(
            std::borrow::Cow::Borrowed(text),
            current,
            limit,
            &HistoryInsertion {
                ignore_duplicates: false,
                erase_duplicates: false,
            },
        );
    }

    fn push_history_limited(
        &mut self,
        text: std::borrow::Cow<'_, str>,
        current: bool,
        limit: usize,
        policy: &HistoryInsertion,
    ) {
        if limit == 0 {
            return;
        }
        let h = self.history_mut();
        h.append_line(text.into_owned(), policy.erase_duplicates, true, true);
        h.timestamps
            .push(unsafe { crate::sys::time(std::ptr::null_mut()) });
        h.trim_to(limit);
        h.replay_context = None;
        h.current = current.then(|| h.lines.len() - 1);
        h.current_lines = usize::from(current);
        h.current_block = false;
    }
    pub(crate) fn finish_history_line(&mut self) {
        if let Some(data) = &mut self.history {
            std::rc::Rc::make_mut(data).current = None;
        }
    }

    pub(crate) fn keep_replay_context(&mut self, cwd: Option<String>, status: u8) {
        let h = self.history_mut();
        if h.current.is_some() && h.replay_context.is_none() {
            h.replay_context = Some((cwd, status));
        }
    }

    pub(crate) fn history_deferred(&self) -> bool {
        self.history.as_ref().is_some_and(|h| h.deferred)
    }

    pub(crate) fn persist_current_history(
        &mut self,
        cwd: Option<&str>,
        status: u8,
        history: Option<&mut History>,
    ) {
        let window = history.map(|h| &mut h.window);
        let Some(h) = self.history.as_deref() else {
            return;
        };
        // When a builtin replaces the tail of a block, the original
        // input loop owns the final status. Imports are never part of it.
        let deferred = h.deferred;
        let (start, index) = if deferred {
            let Some(start) = h.state.iter().position(|r| r.deferred) else {
                self.history_mut().deferred = false;
                return;
            };
            (start, h.state.iter().rposition(|r| r.deferred).unwrap())
        } else {
            let Some(index) = h.current else { return };
            ((index + 1).saturating_sub(h.current_lines.max(1)), index)
        };
        let (cwd, status) = h
            .replay_context
            .as_ref()
            .map_or((cwd, status), |(dir, code)| (dir.as_deref(), *code));
        let accepted = self.history_enabled
            && (deferred
                || h.current_block
                || self.accept_history(&h.lines[index], h.lines[..index].last()));
        let position = if accepted {
            let mut rows = (start..=index)
                .filter(|&i| !deferred || h.state[i].deferred)
                .map(|i| (h.lines[i].as_str(), h.timestamps[i]));
            History::append(self, &mut rows, cwd, status, window)
        } else {
            None
        };
        let after = if position.is_none() {
            JournalPosition::snapshot(self)
        } else {
            None
        };
        let h = self.history_mut();
        h.deferred = false;
        h.replay_context = None;
        for i in start..=index {
            if deferred && !std::mem::take(&mut h.state[i].deferred) {
                continue;
            }
            if position.is_some() {
                h.mark_journaled(i);
            } else {
                h.state[i].after.clone_from(&after);
            }
        }
        // Only imports after the block need its final offset.
        if let Some(position) = position
            && h.memory_only != 0
            && index + 1 < h.state.len()
        {
            let after = Some(std::rc::Rc::new(position));
            for state in &mut h.state[index + 1..] {
                if state.memory_only {
                    state.after.clone_from(&after);
                }
            }
        }
    }

    fn accept_history(&self, source: &str, previous: Option<&String>) -> bool {
        self.history_limit() > 0 && self.history_insertion(source, previous).is_some()
    }

    fn record_replay(&mut self, text: std::borrow::Cow<'_, str>) -> bool {
        let limit = self.history_limit();
        if limit != 0
            && let Some(policy) = self.history_insertion(&text, self.history_lines().last())
        {
            let after = JournalPosition::snapshot(self);
            self.push_history_limited(text, false, limit, &policy);
            if after.is_some() {
                self.history_mut().state.last_mut().unwrap().after = after;
            }
            return true;
        }
        false
    }

    fn history_insertion(
        &self,
        source: &str,
        previous: Option<&String>,
    ) -> Option<HistoryInsertion> {
        let session = self;
        let text = source.strip_suffix('\n').unwrap_or(source);
        if text.is_empty() || session.interactive && text.trim().is_empty() {
            return None;
        }
        let previous = previous.map(String::as_str);
        let control = session.scalar_setting("HISTCONTROL").unwrap_or_default();
        let mut ignore_duplicates = false;
        let mut erase_duplicates = false;
        for rule in control.split(':') {
            if rule == "erasedups" {
                erase_duplicates = true;
            }
            if matches!(rule, "ignorespace" | "ignoreboth") && text.starts_with(' ') {
                return None;
            }
            if matches!(rule, "ignoredups" | "ignoreboth") {
                ignore_duplicates = true;
                if previous == Some(text) {
                    return None;
                }
            }
        }
        if session.scalar_setting("HISTIGNORE").is_some_and(|s| {
            split_histignore(&s).any(|p| {
                !p.is_empty()
                    && (if p == "&" {
                        ignore_duplicates = true;
                        previous == Some(text)
                    } else {
                        let pattern = expand_histignore(p, previous);
                        crate::pattern::extended::case_sensitive_session(text, &pattern, session)
                    })
            })
        }) {
            return None;
        }
        Some(HistoryInsertion {
            ignore_duplicates,
            erase_duplicates,
        })
    }
}

fn expand_histignore<'a>(pattern: &'a str, previous: Option<&str>) -> std::borrow::Cow<'a, str> {
    let Some(previous) = previous.filter(|_| pattern.contains('&')) else {
        return std::borrow::Cow::Borrowed(pattern);
    };
    let mut expanded = String::new();
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                expanded.push(c);
                expanded.extend(chars.next());
            }
            '&' => crate::pattern::quote_pattern(&mut expanded, previous, true),
            _ => expanded.push(c),
        }
    }
    std::borrow::Cow::Owned(expanded)
}

fn split_histignore(s: &str) -> impl Iterator<Item = &str> {
    let bytes = s.as_bytes();
    let mut pos = 0usize;
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let start = pos;
        let mut i = pos;
        while i < bytes.len() {
            match bytes[i] {
                b':' => {
                    pos = i + 1;
                    return Some(&s[start..i]);
                }
                b'\\' if i + 1 < bytes.len() => i += 2,
                b'[' => {
                    if let Some(end) = crate::pattern::bracket_end(&s[i + 1..]) {
                        i += 1 + end + 1;
                    } else {
                        // Bash's ignore-list scanner consumes the remainder of
                        // an unterminated bracket expression as one pattern.
                        i = bytes.len();
                    }
                }
                _ => i += 1,
            }
        }
        done = true;
        Some(&s[start..])
    })
}

impl Entries {
    fn base(&self) -> std::io::Result<usize> {
        let Some(prefix) = &self.startup else {
            return Ok(self.base);
        };
        let mut prefix = prefix.borrow_mut();
        let count = match &*prefix {
            PrefixCount::Known(n) => *n,
            PrefixCount::Pending(file, len) => {
                let n = file.with_file(|file| {
                    count_records(PrefixReader {
                        file,
                        offset: 0,
                        end: *len,
                    })
                })?;
                *prefix = PrefixCount::Known(n);
                n
            }
        };
        Ok(self.base + count)
    }

    fn mark_incomplete(&mut self, identity: (u64, u64), hard: bool) {
        if let Some((_, prior)) = self
            .incomplete_files
            .iter_mut()
            .find(|(id, _)| *id == identity)
        {
            *prior |= hard;
        } else {
            self.incomplete_files.push((identity, hard));
        }
    }

    fn incomplete_inode(&self, identity: (u64, u64)) -> bool {
        self.incomplete_files.iter().any(|(id, _)| *id == identity)
    }

    fn incomplete(&self, path: &std::path::Path) -> bool {
        !self.incomplete_files.is_empty()
            && fs::metadata(path).is_ok_and(|m| self.incomplete_inode((m.dev(), m.ino())))
    }

    fn mark_journaled(&mut self, i: usize) {
        self.state[i].after = None;
        if std::mem::take(&mut self.state[i].memory_only) {
            self.memory_only -= 1;
        }
    }

    fn append_line(&mut self, line: String, erase: bool, pending: bool, memory_only: bool) {
        use std::hash::BuildHasher;
        if erase {
            let counts = self.erase_counts.get_or_insert_with(|| {
                let mut counts = foldhash::HashMap::default();
                for entry in self.lines.iter() {
                    let hash = counts.hasher().hash_one(entry);
                    *counts.entry(hash).or_default() += 1;
                }
                counts
            });
            let hash = counts.hasher().hash_one(&line);
            let mut remaining = counts.get(&hash).copied().unwrap_or(0);
            if remaining > 1 {
                self.erase_repeated(&line);
                remaining = 0;
            } else if remaining == 1 && self.lines.first() == Some(&line) {
                self.remove(0);
                remaining = 0;
            }
            let mut i = self.lines.len();
            while remaining != 0 && i != 0 {
                i -= 1;
                if self.lines[i] == line {
                    self.remove(i);
                    remaining -= 1;
                }
            }
            *self.erase_counts.as_mut().unwrap().entry(hash).or_default() += 1;
        } else if let Some(counts) = &mut self.erase_counts {
            let hash = counts.hasher().hash_one(&line);
            *counts.entry(hash).or_default() += 1;
        }
        if !pending && self.written == self.lines.len() {
            self.written += 1;
        }
        self.state.push(RecordState {
            deferred: self.deferred && pending,
            pending,
            memory_only,
            after: None,
        });
        self.memory_only += usize::from(memory_only);
        self.lines.push(line);
    }
    // Move survivors into the holes in order, then discard all matches
    // together. Repeated middle deletions shift the same suffix many times.
    fn erase_repeated(&mut self, text: &str) {
        let mut kept = 0;
        let mut written = 0;
        let mut current = None;
        let lines = &mut self.lines[..];
        for i in 0..lines.len() {
            if lines[i] == text {
                continue;
            }
            written += usize::from(i < self.written);
            if self.current == Some(i) {
                current = Some(kept);
            }
            if i != kept {
                lines.swap(kept, i);
                self.timestamps.swap(kept, i);
                self.state.swap(kept, i);
            }
            kept += 1;
        }
        self.remove_range(kept, self.lines.len());
        self.current = current;
        self.written = written;
    }

    fn forget_lines(&mut self, start: usize, end: usize) {
        use std::hash::BuildHasher;
        if let Some(counts) = &mut self.erase_counts {
            for line in &self.lines[start..end] {
                let key = counts.hasher().hash_one(line);
                if let std::collections::hash_map::Entry::Occupied(mut entry) = counts.entry(key) {
                    *entry.get_mut() -= 1;
                    if *entry.get() == 0 {
                        entry.remove();
                    }
                }
            }
            if counts.capacity() >= 512 && counts.len() < counts.capacity() / 4 {
                counts.shrink_to_fit();
            }
        }
    }
    fn trim_to(&mut self, limit: usize) {
        if self.lines.len() > limit {
            let count = self.lines.len() - limit;
            self.forget_lines(0, count);
            self.lines.remove(0, count);
            self.timestamps.discard(count);
            self.lost_pending |= self.state[..count].iter().any(|s| s.pending);
            self.memory_only -= self.state[..count].iter().filter(|s| s.memory_only).count();
            self.state.discard(count);
            self.base += count;
            self.written = self.written.saturating_sub(count);
            self.adjust_current(0, count);
        }
    }

    fn remove(&mut self, index: usize) {
        self.remove_range(index, index + 1);
    }

    fn remove_range(&mut self, start: usize, end: usize) {
        self.forget_lines(start, end);
        self.lines.remove(start, end);
        self.timestamps.remove(start, end);
        self.memory_only -= self.state[start..end]
            .iter()
            .filter(|s| s.memory_only)
            .count();
        self.state.remove(start, end);
        self.written -= end.min(self.written).saturating_sub(start);
        self.adjust_current(start, end);
    }

    // Map both boundaries of the submitted block through the deletion.
    // Removing its last row can still leave earlier rows to journal.
    fn adjust_current(&mut self, start: usize, end: usize) {
        let Some(last) = self.current else { return };
        let shift = |i: usize| i - i.min(end).saturating_sub(start);
        let next = shift(last + 1);
        self.current_lines = next - shift((last + 1).saturating_sub(self.current_lines));
        self.current = (self.current_lines != 0).then(|| next - 1);
    }

    fn discard_current(&mut self) {
        self.replay_context = None;
        if let Some(i) = self.current {
            self.remove(i);
        }
    }
}

// Only complete records are passed to this matcher. A hit in the PID or
// directory, or two hits in one command, never consume a second history entry.
fn encoded_fragment(needle: &str) -> std::borrow::Cow<'_, str> {
    // A tab or CR can also occur literally in the command field of an
    // existing journal. Either spelling still contains this encoded part.
    let part = needle.split(['\t', '\r']).max_by_key(|s| s.len()).unwrap();
    if part.contains(['\\', '\n']) {
        let mut encoded = String::new();
        encode(part, &mut encoded);
        std::borrow::Cow::Owned(encoded)
    } else {
        std::borrow::Cow::Borrowed(part)
    }
}

type CommandLookup<'a> = dyn FnMut(&str, &mut Occurrence<'_>) -> Result<Option<String>, ()> + 'a;

// Relocation uses the same traversal as Ctrl-R so the next repeat starts at
// the right occurrence even when local and journal commands are interleaved.
enum Occurrence<'a> {
    Nth(usize),
    Eligible(&'a mut dyn FnMut(&str) -> bool),
    Selected(&'a str, &'a mut usize),
}

impl Occurrence<'_> {
    fn take(&mut self, line: &str) -> bool {
        match self {
            Self::Eligible(check) => check(line),
            Self::Nth(0) => true,
            Self::Nth(skip) => {
                *skip -= 1;
                false
            }
            Self::Selected(selected, rank) => {
                if line == *selected {
                    return true;
                }
                **rank += 1;
                false
            }
        }
    }
}

fn journal_matcher<'a>(
    needle: &'a str,
    prefix: bool,
    raw: &'a str,
) -> impl Fn(&[u8], &mut Occurrence<'_>) -> Option<(String, usize)> + 'a {
    let at_start = prefix && !needle.contains(['\t', '\r']);
    let non_ascii = raw.bytes().find(|b| !b.is_ascii());
    let finder = memchr::memmem::Finder::new(raw.as_bytes());
    let reverse = memchr::memmem::FinderRev::new(raw.as_bytes());
    move |rows: &[u8], occurrence: &mut Occurrence<'_>| {
        let raw = finder.needle();
        // Only candidate blocks need record parsing and UTF-8 validation.
        if non_ascii.is_none_or(|b| memchr::memchr(b, rows).is_some())
            && finder.find(rows).is_some()
        {
            let mut remaining = rows;
            while !remaining.is_empty() {
                let Some(hit) = reverse.rfind(remaining) else {
                    break;
                };
                let start = memchr::memrchr(b'\n', &remaining[..hit]).map_or(0, |i| i + 1);
                let end =
                    memchr::memchr(b'\n', &remaining[hit..]).map_or(remaining.len(), |i| hit + i);
                let line = &remaining[start..end];
                // Skip the entire record, including further hits in its
                // metadata or the same command, before looking for an older hit.
                remaining = &remaining[..start.saturating_sub(1)];
                if let Ok(line) = std::str::from_utf8(line)
                    && let Some(word) = command_field(line)
                    && if at_start {
                        word.as_bytes().starts_with(raw)
                    } else {
                        finder.find(word.as_bytes()).is_some()
                    }
                    && let Some(command) = decode(word)
                    && if prefix {
                        command.len() > needle.len() && command.starts_with(needle)
                    } else {
                        command.contains(needle)
                    }
                    && occurrence.take(&command)
                {
                    return Some((command, start));
                }
            }
        }
        None
    }
}

const SEARCH_BLOCK: usize = 240 * 1024;

struct JournalSearch<'a> {
    file: &'a fs::File,
    window: Option<&'a window::Window>,
    buffer: &'a mut Vec<u8>,
    waiting: &'a dyn Fn() -> bool,
}

impl JournalSearch<'_> {
    fn find(
        &mut self,
        range: std::ops::Range<u64>,
        needle: &str,
        prefix: bool,
        occurrence: &mut Occurrence<'_>,
    ) -> Result<Option<String>, ()> {
        self.locate(range, needle, prefix, occurrence)
            .map(|hit| hit.map(|(word, _)| word))
    }

    fn locate(
        &mut self,
        range: std::ops::Range<u64>,
        needle: &str,
        prefix: bool,
        occurrence: &mut Occurrence<'_>,
    ) -> Result<Option<(String, u64)>, ()> {
        let encoded = encoded_fragment(needle);
        let unicode = !encoded.is_ascii();
        let matches = journal_matcher(needle, prefix, &encoded);
        let mut end = range.end;
        let block = &mut self.buffer;
        let mut width = SEARCH_BLOCK as u64;
        while end > range.start {
            if (self.waiting)() {
                return Err(());
            }
            let start = end.saturating_sub(width).max(range.start);
            let size = (end - start) as usize;
            let (buf, possible) = if let Some((bytes, pages)) =
                self.window.and_then(|window| window.range(start, size))
            {
                (bytes, !unicode || pages.contains(&true))
            } else {
                block.resize(size, 0);
                self.file.read_exact_at(block, start).map_err(|_| ())?;
                (&block[..], true)
            };
            let boundary = if start == range.start {
                0
            } else {
                memchr::memchr(b'\n', buf).map_or(buf.len(), |index| index + 1)
            };
            if boundary == buf.len() {
                width = width.saturating_mul(2);
                continue;
            }
            width = SEARCH_BLOCK as u64;
            let rows = &buf[boundary..];
            if possible && let Some((hit, i)) = matches(rows, occurrence) {
                return Ok(Some((hit, start + boundary as u64 + i as u64)));
            }
            end = start + boundary as u64;
        }
        Ok(None)
    }
}

impl History {
    pub fn persist(session: &mut Session, source: &str, cwd: Option<&str>, status: u8) {
        let stamp = session
            .history
            .as_ref()
            .and_then(|h| h.timestamps.last())
            .copied()
            .unwrap_or(UNKNOWN_TIME);
        if Self::append(
            session,
            &mut std::iter::once((source, stamp)),
            cwd,
            status,
            None,
        )
        .is_some()
        {
            let h = session.history_mut();
            h.mark_journaled(h.lines.len() - 1);
        }
    }

    pub(crate) fn begin_edit(&mut self) {
        if self
            .older_match
            .as_ref()
            .is_some_and(|s| s.capacity() > MAX_HINT_PREFIX)
        {
            self.older_match = None;
            self.older_prefix.clear();
            self.displayed = None;
        }
    }

    pub fn prepare_search(&mut self, session: &Session, waiting: &dyn Fn() -> bool) {
        if session
            .history
            .as_deref()
            .is_some_and(|h| h.edited_in_memory)
        {
            self.reset_journal(None);
            return;
        }
        if self.search_buffer.capacity() > 2 * SEARCH_BLOCK {
            self.search_buffer = Vec::new();
        }
        self.window.prepare(session, waiting);
    }

    fn append(
        session: &Session,
        rows: &mut dyn Iterator<Item = (&str, i64)>,
        cwd: Option<&str>,
        status: u8,
        window: Option<&mut window::Window>,
    ) -> Option<JournalPosition> {
        let path = file(session)?;
        let dir = path.parent().unwrap();
        if !dir.is_dir()
            && fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(dir)
                .is_err()
        {
            return None;
        }
        let (mut journal, meta) = locked_history(
            &path,
            OpenOptions::new()
                .append(true)
                .read(true)
                .custom_flags(libc::O_NONBLOCK)
                .create(true)
                .mode(0o600),
        )
        .ok()?;
        if !meta.is_file() {
            return None;
        }
        // A writer that exited mid-record left no complete newline. Discard
        // just that suffix while holding the same lock used by every writer.
        let mut len = meta.len();
        // A matching copy already contains the committed final newline. Its
        // stamp is checked against the metadata obtained under the writer lock.
        let tracked = window.filter(|cache| cache.committed_tail(&meta));
        if tracked.is_none() {
            let complete = complete_journal_end(&journal, len, || false).ok()?;
            if complete < len {
                journal.set_len(complete).ok()?;
                len = complete;
            }
        }
        // One line per entry, including pastes with embedded tabs and newlines.
        use std::fmt::Write as _;
        let timed = session.get("HISTTIMEFORMAT").is_some();
        let mut entry = String::new();
        let pid = std::process::id();
        let mut flushed = 0;
        for (source, timestamp) in rows {
            // Bound scratch space even when a long cwd repeats on every row.
            if entry.len() >= 64 * 1024 {
                if journal.write_all(entry.as_bytes()).is_err() {
                    let _ = journal.set_len(len);
                    return None;
                }
                flushed += entry.len() as u64;
                entry.clear();
            }
            if timed {
                let timestamp = if timestamp == UNKNOWN_TIME {
                    unsafe { crate::sys::time(std::ptr::null_mut()) }
                } else {
                    timestamp
                };
                write!(entry, "2\t{timestamp}\t{pid}\t{status}\t").unwrap();
            } else {
                write!(entry, "1\t{pid}\t{status}\t").unwrap();
            }
            encode(cwd.unwrap_or(""), &mut entry);
            entry.push('\t');
            encode(source.strip_suffix('\n').unwrap_or(source), &mut entry);
            entry.push('\n');
        }
        if journal.write_all(entry.as_bytes()).is_err() {
            // Keep the next writer from joining its record to a partial write.
            let _ = journal.set_len(len);
            return None;
        }
        if let Some(cache) = tracked.filter(|_| flushed == 0) {
            cache.appended(&journal, entry.as_bytes());
        }
        Some(JournalPosition {
            identity: (meta.dev(), meta.ino()),
            end: len + flushed + entry.len() as u64,
        })
    }

    // Return false when input is waiting. The offset always points to the end
    // of the last complete record, so the next idle interval can resume there.
    pub fn ensure(
        &mut self,
        session: &Session,
        view: &mut View,
        waiting: &dyn Fn() -> bool,
    ) -> bool {
        if *view != View::Unread {
            return true;
        }
        *view = View::Unread;
        if !self.refresh_unless(session, waiting) {
            return false;
        }
        *view = if self.tail_start != 0 {
            View::Recent
        } else {
            View::All
        };
        true
    }

    fn reset_journal(&mut self, identity: Option<(u64, u64)>) {
        const REUSE_BYTES: usize = 64 * 1024;
        if identity.is_none()
            || self.shared.text.capacity() > REUSE_BYTES
            || self.shared.ends.capacity() > REUSE_BYTES / size_of::<usize>()
        {
            self.shared = JournalEntries::default();
        } else {
            self.shared.text.clear();
            self.shared.ends.clear();
        }
        if identity.is_none() {
            self.window = window::Window::default();
            self.search_buffer = Vec::new();
        }
        crate::session::copy_text(&mut self.shared_hint.query, "");
        self.displayed = None;
        self.journal_cursor = None;
        self.journal = identity;
        self.pending_tail = false;
        self.tail_start = 0;
        crate::session::copy_text(&mut self.older_prefix, "");
        self.older_match = None;
        self.offset = 0;
    }

    fn refresh_unless(&mut self, session: &Session, input_ready: &dyn Fn() -> bool) -> bool {
        if input_ready() {
            return false;
        }
        let journal = recall_file(session).and_then(|path| open_journal(&path).ok());
        let Some((mut journal, metadata)) = journal else {
            self.reset_journal(None);
            return true;
        };
        let identity = (metadata.dev(), metadata.ino());
        let snapshot = (metadata.len(), metadata.mtime(), metadata.mtime_nsec());
        let rewritten = snapshot.0 < self.snapshot.0
            || snapshot.0 == self.snapshot.0 && snapshot != self.snapshot;
        if self.pending_tail && self.journal == Some(identity) && snapshot == self.snapshot {
            return true;
        }
        self.pending_tail = false;
        const RECENT: u64 = 16 * 1024;
        let mut end = metadata.len();
        if self.journal != Some(identity)
            || rewritten
            || end < self.offset
            || end.saturating_sub(self.tail_start) > 4 * RECENT
        {
            // Keep a bounded decoded suffix across appends from other shells.
            // Older rows remain searchable at their original file offsets.
            let mut start = 0;
            if end > 2 * RECENT {
                let Ok(last) = complete_journal_end(&journal, end, input_ready) else {
                    return false;
                };
                end = last;
                if last > RECENT {
                    let from = last - RECENT;
                    if journal.seek(SeekFrom::Start(from)).is_err() {
                        return false;
                    }
                    let Ok(n) = BufReader::new((&mut journal).take(RECENT)).skip_until(b'\n')
                    else {
                        return false;
                    };
                    start = from + n as u64;
                }
            }
            self.reset_journal(Some(identity));
            self.offset = start;
            self.tail_start = start;
        }
        self.snapshot = snapshot;
        if end == self.offset {
            self.pending_tail = end < metadata.len();
            return true;
        }
        if journal.seek(SeekFrom::Start(self.offset)).is_err() {
            return false;
        }
        // Writers append under an exclusive lock. Reading up to this snapshot
        // and accepting only newline-terminated rows also works mid-append.
        let done = self.read_records(BufReader::new(journal.take(end - self.offset)), input_ready);
        self.pending_tail = done && self.offset == end && end < metadata.len();
        done
    }

    fn read_records(&mut self, reader: impl BufRead, input_ready: impl FnMut() -> bool) -> bool {
        crate::session::copy_text(&mut self.shared_hint.query, "");
        read_journal(reader, input_ready, &mut self.offset, |record| {
            self.shared.push(record.command);
        })
        .unwrap_or(true)
    }

    // Search complete blocks backwards. Most blocks can be ruled out with
    // one byte substring search, without decoding or allocating any commands.
    fn older_match(
        &mut self,
        session: &Session,
        needle: &str,
        prefix: bool,
        occurrence: &mut Occurrence<'_>,
        waiting: &dyn Fn() -> bool,
    ) -> Result<Option<String>, ()> {
        let path = recall_file(session).ok_or(())?;
        let (journal, m) = open_journal(&path).map_err(|_| ())?;
        if Some((m.dev(), m.ino())) != self.journal || m.len() < self.offset {
            return Err(());
        }
        JournalSearch {
            file: &journal,
            window: self.window.matching(&m),
            buffer: &mut self.search_buffer,
            waiting,
        }
        .find(0..self.tail_start, needle, prefix, occurrence)
    }

    pub fn older_suggestion<'a>(
        &'a mut self,
        session: &Session,
        view: &mut View,
        prefix: &str,
        waiting: &dyn Fn() -> bool,
    ) -> Option<&'a str> {
        if waiting() || *view != View::Recent {
            return None;
        }
        let reusable = !self.older_prefix.is_empty()
            && prefix.starts_with(&self.older_prefix)
            && self
                .older_match
                .as_ref()
                .is_none_or(|s| s.starts_with(prefix) && s.len() > prefix.len());
        if reusable {
            let unchanged = recall_file(session)
                .and_then(|path| fs::metadata(path).ok())
                .is_some_and(|m| {
                    self.journal == Some((m.dev(), m.ino()))
                        && self.snapshot == (m.len(), m.mtime(), m.mtime_nsec())
                });
            if !unchanged {
                *view = View::Unread;
                crate::session::copy_text(&mut self.older_prefix, "");
                if !self.ensure(session, view, waiting) {
                    return None;
                }
                let _ = self.suggestion(None, prefix, true, || !waiting());
                if self.displayed.is_some() {
                    return self.displayed(&[]).and_then(|s| s.strip_prefix(prefix));
                }
                if *view != View::Recent {
                    return None;
                }
            }
        }
        if !reusable || self.older_prefix.is_empty() {
            let found =
                match self.older_match(session, prefix, true, &mut Occurrence::Nth(0), waiting) {
                    Ok(found) => found,
                    Err(()) => {
                        *view = View::Unread;
                        if !self.ensure(session, view, waiting) {
                            return None;
                        }
                        let _ = self.suggestion(None, prefix, true, || !waiting());
                        if self.displayed.is_some() || *view != View::Recent {
                            return self.displayed(&[]).and_then(|s| s.strip_prefix(prefix));
                        }
                        self.older_match(session, prefix, true, &mut Occurrence::Nth(0), waiting)
                            .ok()?
                    }
                };
            self.older_match = found;
            let key = if prefix.len() <= MAX_HINT_PREFIX {
                prefix
            } else {
                ""
            };
            crate::session::copy_text(&mut self.older_prefix, key);
        }
        self.displayed = Some(Hint::Older);
        self.older_match.as_deref().map(|s| &s[prefix.len()..])
    }

    // Direction changes need row positions, including journal entries outside
    // HISTSIZE and imports inserted between two persisted commands.
    pub(crate) fn directional_rows(
        session: &Session,
        anchor: Option<(&str, usize, &str)>,
        prior_start: u64,
        selected_start: u64,
        waiting: &dyn Fn() -> bool,
    ) -> Option<DirectionalRows> {
        let (mut file, meta) = open_journal(&recall_file(session)?).ok()?;
        let length = complete_journal_end(&file, meta.len(), waiting).ok()?;
        let id = (meta.dev(), meta.ino());
        let mut end = length;
        let mut imports = Vec::new();
        if let Some(entries) = session.history.as_deref().filter(|h| h.memory_only > 0) {
            for (i, (line, state)) in entries
                .lines
                .iter()
                .zip(entries.state.iter())
                .rev()
                .enumerate()
            {
                if i.is_multiple_of(256) && waiting() {
                    return None;
                }
                if state.memory_only {
                    end = state
                        .after
                        .as_ref()
                        .filter(|p| p.identity == id && p.end <= end)
                        .map_or(0, |p| p.end);
                    imports.push((end, line));
                }
            }
        }
        let mut position = 0;
        if imports.is_empty()
            && let Some((needle, rank, word)) = anchor
            && !needle.is_empty()
        {
            let mut block = Vec::new();
            let mut search = JournalSearch {
                file: &file,
                window: None,
                buffer: &mut block,
                waiting,
            };
            if let Some((matched, start)) = search
                .locate(0..length, needle, false, &mut Occurrence::Nth(rank))
                .ok()?
                && matched == word
            {
                position = start;
            }
        }
        let start = position;
        file.seek(SeekFrom::Start(start)).ok()?;
        let mut rows = Vec::new();
        let mut preceding = 0;
        let mut selected = 0;
        let mut record = Vec::new();
        let mut input = BufReader::new(file.take(length - start));
        let mut records = 0usize;
        loop {
            if records.is_multiple_of(256) && waiting() {
                return None;
            }
            records += 1;
            while imports.last().is_some_and(|(i, _)| *i <= position) {
                rows.push(imports.pop().unwrap().1.clone());
            }
            if position == selected_start {
                selected = rows.len();
            }
            if position == prior_start {
                preceding = rows.len();
            }
            record.clear();
            let n = input.read_until(b'\n', &mut record).ok()?;
            if n == 0 {
                break;
            }
            position += n as u64;
            if let Some(line) = record
                .strip_suffix(b"\n")
                .and_then(|r| std::str::from_utf8(r).ok())
                .and_then(command_field)
                .and_then(decode)
            {
                rows.push(line);
            }
        }
        Some(DirectionalRows {
            start,
            preceding,
            selected,
            rows,
        })
    }

    pub fn find_command(
        &mut self,
        session: &Session,
        view: &mut View,
        queries: &[SearchQuery],
        mut selected: Option<(&str, usize, &mut usize)>,
        waiting: &dyn Fn() -> bool,
    ) -> Result<Option<String>, ()> {
        let mut choose = |find: &mut CommandLookup<'_>| {
            if let Some((line, preferred, rank)) = &mut selected {
                **rank = 0;
                let Some(query) = queries.first() else {
                    return Ok(None);
                };
                // A destructive edit can leave multiple equal commands. Keep the old
                // occurrence when it still names the selected command.
                if let Some(hit) = find(&query.text, &mut Occurrence::Nth(*preferred))?
                    && &hit == line
                {
                    **rank = *preferred;
                    return Ok(Some(hit));
                }
                return find(&query.text, &mut Occurrence::Selected(line, rank));
            }
            Self::best_match(queries, &mut |needle, skip| {
                find(needle, &mut Occurrence::Nth(skip))
            })
        };
        if let Some(entries) = session.history.as_deref().filter(|h| h.memory_only > 0)
            && let Some((file, meta)) =
                recall_file(session).and_then(|path| open_journal(&path).ok())
        {
            let end = complete_journal_end(&file, meta.len(), waiting).map_err(|_| ())?;
            let identity = (meta.dev(), meta.ino());
            let mut journal = JournalSearch {
                file: &file,
                window: self.window.matching(&meta),
                buffer: &mut self.search_buffer,
                waiting,
            };
            return choose(&mut |needle, occurrence| {
                let mut end = end;
                for (lines, states) in entries.lines.rchunks(1024).zip(entries.state.rchunks(1024))
                {
                    if waiting() {
                        return Err(());
                    }
                    for (line, state) in lines.iter().zip(states).rev() {
                        // Only a matching import can split a journal search.
                        // Skip other imports so their journal ranges stay contiguous.
                        if !state.memory_only || !line.contains(needle) {
                            continue;
                        }
                        let pos = state
                            .after
                            .as_ref()
                            .filter(|p| p.identity == identity && p.end <= end)
                            .map_or(0, |p| p.end);
                        if pos < end
                            && let Some(hit) = journal.find(pos..end, needle, false, occurrence)?
                        {
                            return Ok(Some(hit));
                        }
                        end = pos;
                        if occurrence.take(line) {
                            return Ok(Some(line.clone()));
                        }
                    }
                }
                journal.find(0..end, needle, false, occurrence)
            });
        }
        if let Some((bytes, pages)) = self.window.complete(session) {
            let stamp = self.window.stamp().unwrap();
            let result = choose(&mut |needle, occurrence| {
                let encoded = encoded_fragment(needle);
                let matches = journal_matcher(needle, false, &encoded);
                let unicode = !encoded.is_ascii();
                let mut end = bytes.len();
                let mut rank = None;
                if let Occurrence::Nth(skip) = occurrence {
                    rank = Some(*skip);
                    if let Some((prior_stamp, prior, prior_rank, before)) = &self.journal_cursor
                        && *prior_stamp == stamp
                        && prior == needle
                        && *skip > *prior_rank
                    {
                        *skip -= prior_rank + 1;
                        end = *before;
                    }
                }
                while end != 0 {
                    if waiting() {
                        return Err(());
                    }
                    let split = end.saturating_sub(SEARCH_BLOCK);
                    let start = if split == 0 {
                        0
                    } else {
                        memchr::memrchr(b'\n', &bytes[..split]).map_or(0, |i| i + 1)
                    };
                    if (!unicode
                        || pages[start / window::PAGE..=(end - 1) / window::PAGE].contains(&true))
                        && let Some((hit, offset)) = matches(&bytes[start..end], occurrence)
                    {
                        if let Some(rank) = rank {
                            self.journal_cursor =
                                Some((stamp, needle.into(), rank, start + offset));
                        }
                        return Ok(Some(hit));
                    }
                    end = start;
                }
                Ok(None)
            })?;
            return Ok(result);
        }
        if !self.ensure(session, view, waiting) {
            return Err(());
        }
        for attempt in 0..2 {
            if *view != View::Recent {
                break;
            }
            let result = choose(&mut |query, occurrence| {
                if let Some(hit) = self.search_query(&[], query, occurrence, waiting)? {
                    return Ok(Some(hit.to_owned()));
                }
                self.older_match(session, query, false, occurrence, waiting)
            });
            match result {
                Ok(hit) => {
                    if hit.is_some()
                        || !self.shared.ends.is_empty()
                        || session.history_lines().is_empty()
                    {
                        return Ok(hit);
                    }
                    // An empty decoded tail can follow an unusually long last
                    // command. Prefer the journal if it contains any valid row.
                    if self
                        .older_match(session, "", false, &mut Occurrence::Nth(0), waiting)?
                        .is_some()
                    {
                        return Ok(None);
                    }
                    break;
                }
                Err(()) if attempt == 0 && !waiting() => {
                    *view = View::Unread;
                    if !self.ensure(session, view, waiting) {
                        return Err(());
                    }
                }
                Err(()) => return Err(()),
            }
        }
        choose(&mut |query, occurrence| {
            Ok(self
                .search_query(session.history_lines(), query, occurrence, waiting)?
                .map(str::to_owned))
        })
    }

    // A failed refinement keeps the newest match for the longest successful
    // prefix. Prefixes with the same skip count form a monotonic predicate.
    pub(crate) fn best_match<T>(
        queries: &[SearchQuery],
        find: &mut HistoryLookup<'_, T>,
    ) -> Result<Option<T>, ()> {
        for query in queries.iter().rev() {
            let mut end = query.text.len();
            for &(before, shortest) in query.atomic.iter().rev().chain([&(0, query.shortest)]) {
                if shortest > end {
                    break;
                }
                if let Some(found) = find(&query.text[..end], query.skip)? {
                    return Ok(Some(found));
                }
                if shortest < end {
                    // Search only valid UTF-8 boundaries, without collecting every
                    // offset of a pasted query before the first lookup.
                    let (mut lo, mut hi) = (shortest, end);
                    let mut best = None;
                    while lo < hi {
                        let mut mid = lo + (hi - lo) / 2;
                        while !query.text.is_char_boundary(mid) {
                            mid -= 1;
                        }
                        if let Some(found) = find(&query.text[..mid], query.skip)? {
                            best = Some(found);
                            lo = mid + 1;
                            while !query.text.is_char_boundary(lo) {
                                lo += 1;
                            }
                        } else {
                            hi = mid;
                        }
                    }
                    if best.is_some() {
                        return Ok(best);
                    }
                }
                end = before;
            }
        }
        Ok(None)
    }

    fn search_query<'a>(
        &'a self,
        local: &'a [String],
        query: &str,
        occurrence: &mut Occurrence<'_>,
        waiting: &dyn Fn() -> bool,
    ) -> Result<Option<&'a str>, ()> {
        let use_local = self.shared.ends.is_empty();
        let mut end = if use_local {
            local.len()
        } else {
            self.shared.ends.len()
        };
        while end > 0 {
            if waiting() {
                return Err(());
            }
            let start = end.saturating_sub(1024);
            for index in (start..end).rev() {
                let value = if use_local {
                    local[index].as_str()
                } else {
                    self.shared.get(index)
                };
                if value.contains(query) && occurrence.take(value) {
                    return Ok(Some(value));
                }
            }
            end = start;
        }
        Ok(None)
    }

    pub fn displayed<'a>(&'a self, local: &'a [String]) -> Option<&'a str> {
        match self.displayed.as_ref()? {
            Hint::Local(i) => local.get(*i).map(String::as_str),
            Hint::Shared(i) if *i < self.shared.ends.len() => Some(self.shared.get(*i)),
            Hint::Shared(_) => None,
            Hint::Older => self.older_match.as_deref(),
        }
    }

    // A recent matching command may refer to a deleted input. Look behind it
    // in the in-memory local and shared history before falling back to a filename.
    pub(crate) fn earlier_usable_hint(
        &mut self,
        session: &Session,
        view: View,
        prefix: &str,
        mut eligible: impl FnMut(&str) -> bool,
        waiting: &dyn Fn() -> bool,
    ) {
        let local = session.history_lines();
        let (end, shared_end) = match self.displayed {
            Some(Hint::Local(i)) => (i.min(local.len()), self.shared.ends.len()),
            Some(Hint::Shared(i)) => (0, i),
            Some(Hint::Older) => (0, 0),
            _ => {
                self.displayed = None;
                return;
            }
        };
        let rejected = self.displayed(local).unwrap_or_default();
        let locals = (0..end).rev().map(|i| (Hint::Local(i), local[i].as_str()));
        let shared = (0..shared_end)
            .rev()
            .map(|i| (Hint::Shared(i), self.shared.get(i)));
        let deadline = std::time::Instant::now() + std::time::Duration::from_millis(20);
        let mut selected = None;
        for (i, (id, line)) in locals.chain(shared).enumerate() {
            if i.is_multiple_of(128) && (waiting() || std::time::Instant::now() >= deadline) {
                break;
            }
            if line != rejected
                && let Some(suffix) = line.strip_prefix(prefix)
                && !suffix.is_empty()
            {
                if waiting() || std::time::Instant::now() >= deadline {
                    break;
                }
                if eligible(suffix) {
                    selected = Some(id);
                    break;
                }
            }
        }
        let busy = || waiting() || std::time::Instant::now() >= deadline;
        if selected.is_none() && view == View::Recent && self.tail_start > 0 && !busy() {
            let rejected = rejected.to_owned();
            let mut accept =
                |line: &str| busy() || line != rejected && eligible(&line[prefix.len()..]);
            if let Ok(Some(line)) = self.older_match(
                session,
                prefix,
                true,
                &mut Occurrence::Eligible(&mut accept),
                &busy,
            ) && !busy()
            {
                self.older_match = Some(line);
                // A replacement may cease to be the newest eligible row after a
                // callback or a new prompt. Repeat validation on the next lookup.
                crate::session::copy_text(&mut self.older_prefix, "");
                selected = Some(Hint::Older);
            }
        }
        self.displayed = selected;
    }

    pub(crate) fn suggestion<'a>(
        &'a mut self,
        entries: Option<&'a Entries>,
        prefix: &str,
        shared: bool,
        mut may_scan: impl FnMut() -> bool,
    ) -> Option<&'a str> {
        self.displayed = None;
        if prefix.is_empty() {
            return None;
        }
        let suffix = |s: &str| s.len() > prefix.len() && s.starts_with(prefix);
        if let Some(entries) = entries
            && let Some((last, earlier)) = entries.lines.split_last()
        {
            if suffix(last) {
                self.displayed = Some(Hint::Local(earlier.len()));
                return Some(&last[prefix.len()..]);
            }
            // The immediate frame can inspect a short, fixed local suffix
            // without delaying typeahead for an unbounded history walk.
            let immediate = if prefix.len() <= 128 {
                earlier.len().min(16)
            } else {
                0
            };
            let split = earlier.len() - immediate;
            if let Some(i) = earlier[split..].iter().rposition(|s| suffix(s)) {
                self.displayed = Some(Hint::Local(split + i));
                return Some(&earlier[split + i][prefix.len()..]);
            }
            if split != 0 {
                let index = entries
                    .lines
                    .hint
                    .borrow_mut()
                    .find(prefix, split, 1024, |i| earlier[i].as_str(), &mut may_scan)
                    .ok()?;
                if let Some(i) = index {
                    self.displayed = Some(Hint::Local(i));
                    return Some(&earlier[i][prefix.len()..]);
                }
            }
        }
        if !shared || self.shared.ends.is_empty() {
            return None;
        }
        let command = self.shared.get(self.shared.ends.len() - 1);
        if suffix(command) {
            self.displayed = Some(Hint::Shared(self.shared.ends.len() - 1));
            return Some(&command[prefix.len()..]);
        }
        let found = self
            .shared_hint
            .find(
                prefix,
                self.shared.ends.len(),
                4096,
                |i| self.shared.get(i),
                may_scan,
            )
            .ok()?;
        self.displayed = found.map(Hint::Shared);
        found.map(|i| &self.shared.get(i)[prefix.len()..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hint_reuses_the_previous_winner_only_when_undoing_a_failed_extension() {
        let lines = ["echo old", "echo oxen", "echo o", "echo newer"];
        let get = |i: usize| lines[i];
        let mut hint = PrefixHint::default();
        // The exact-length row has no suffix. Continue to the older hit.
        assert_eq!(hint.find("echo o", 4, 2, get, || true), Ok(Some(1)));
        assert_eq!(hint.find("echo oz", 4, 2, get, || true), Ok(None));
        assert_eq!(hint.find("echo o", 4, 2, get, || false), Ok(Some(1)));
        assert_eq!(hint.find("echo ox", 4, 2, get, || false), Ok(Some(1)));
        assert_eq!(hint.find("echo ol", 4, 2, get, || true), Ok(Some(0)));
        assert_eq!(hint.find("echo ola", 4, 2, get, || true), Ok(None));
        assert_eq!(hint.find("echo ", 4, 2, get, || true), Ok(Some(3)));
    }

    #[test]
    fn a_complete_miss_bounds_shorter_queries_without_rescanning() {
        let lines = ["echo alpha", "echo beta", "ls"];
        let get = |i: usize| lines[i];
        let mut hint = PrefixHint::default();
        assert_eq!(hint.find("echo zzzz", 3, 1024, get, || true), Ok(None));
        // Every line shares at most `echo ` with the missed query.
        assert_eq!(hint.find("echo zz", 3, 1024, get, || false), Ok(None));
        assert_eq!(hint.find("echo z", 3, 1024, get, || false), Ok(None));
        // `echo ` itself can match, so it must scan again.
        assert_eq!(hint.find("echo ", 3, 1024, get, || false), Err(()));
        assert_eq!(hint.find("echo ", 3, 1024, get, || true), Ok(Some(1)));
        // A diverging query is not bounded by the earlier miss.
        let mut hint = PrefixHint::default();
        assert_eq!(hint.find("echo zzzz", 3, 1024, get, || true), Ok(None));
        assert_eq!(hint.find("l", 3, 1024, get, || true), Ok(Some(2)));
    }

    #[test]
    fn appending_after_rotation_locks_the_published_history_file() {
        use std::os::unix::ffi::OsStrExt;
        use std::path::Path;
        let template = std::env::temp_dir().join("tonari-history-XXXXXX");
        let (old, name) = crate::temp::named(&template).unwrap();
        let path = Path::new(std::ffi::OsStr::from_bytes(name.as_bytes()));
        let (mut next, replacement) = crate::temp::named(&template).unwrap();
        next.write_all(b"first\n").unwrap();
        fs::rename(std::ffi::OsStr::from_bytes(replacement.as_bytes()), path).unwrap();
        // This is the descriptor a waiting writer holds when replacement ends.
        assert!(lock_if_current(&old, path).unwrap().is_none());
        let (mut current, _) = locked_history(path, OpenOptions::new().append(true)).unwrap();
        current.write_all(b"second\n").unwrap();
        assert_eq!(fs::read(path).unwrap(), b"first\nsecond\n");
        assert_eq!(old.metadata().unwrap().len(), 0);
        fs::remove_file(path).unwrap();
        assert!(lock_if_current(&current, path).unwrap().is_none());
    }

    #[test]
    fn refine_search_finds_the_longest_valid_prefix_and_propagates_cancellation() {
        let text = "日a🇯🇵👩‍💻末";
        let boundaries: Vec<_> = text
            .char_indices()
            .map(|(i, _)| i)
            .chain([text.len()])
            .collect();
        for &shortest in &boundaries {
            let query = SearchQuery {
                text: text.into(),
                shortest,
                skip: 2,
                atomic: Vec::new(),
            };
            for &last_match in &boundaries {
                let result =
                    History::best_match(std::slice::from_ref(&query), &mut |prefix, skip| {
                        assert_eq!(skip, 2);
                        Ok((prefix.len() <= last_match).then_some(prefix.len()))
                    });
                assert_eq!(result, Ok((last_match >= shortest).then_some(last_match)));
            }
            let cancelled =
                History::best_match::<usize>(std::slice::from_ref(&query), &mut |_, _| Err(()));
            assert_eq!(cancelled, Err(()));
        }
    }

    #[test]
    fn journal_reader_resumes_at_complete_records_across_short_reads() {
        struct InterruptedOnce<'a>(&'a [u8], bool);
        impl Read for InterruptedOnce<'_> {
            fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
                if std::mem::take(&mut self.1) {
                    return Err(std::io::ErrorKind::Interrupted.into());
                }
                self.0.read(out)
            }
        }
        let bytes = b"1\t1\t0\t/\ta\n\xff\nbad\n2\t42\t1\t0\t/\tb\tmore\npartial";
        for size in 1..=bytes.len() {
            let reader = BufReader::with_capacity(size, InterruptedOnce(bytes, true));
            let mut offset = 7;
            let mut rows = Vec::new();
            assert!(
                read_journal(
                    reader,
                    || false,
                    &mut offset,
                    |r| {
                        rows.push((r.time.map(str::to_owned), r.command.to_owned()));
                    }
                )
                .unwrap()
            );
            assert_eq!(offset, 7 + (bytes.len() - b"partial".len()) as u64);
            assert_eq!(
                rows,
                [(None, "a".into()), (Some("42".into()), "b\tmore".into())]
            );
        }
    }

    #[test]
    fn lazy_builtin_history_keeps_complete_rows_and_resumes_after_rotation() {
        let root = std::env::temp_dir().join(format!("tonari-fc-journal-{}", std::process::id()));
        fs::create_dir_all(root.join("tonari")).unwrap();
        let mut session = Session::default();
        session.assign("HOME", root.to_str().unwrap());
        session.assign("XDG_STATE_HOME", root.to_str().unwrap());
        session.assign("HISTFILE", root.join(".bash_history").to_str().unwrap());
        session.assign("HISTSIZE", "3");
        let path = file(&session).unwrap();
        let rows = format!(
            "1\t1\t0\t/\t{}\n1\t1\t0\t/\tbefore\\n雪\n1\t1\t0\t/\tpartial",
            "a".repeat(17000)
        );
        fs::write(&path, rows).unwrap();
        let snapshot = InitialJournal::snapshot(&session).unwrap();
        session.push_history("local", true);
        snapshot.load(&mut session).unwrap();
        assert_eq!(session.history_lines()[1..], ["before\n雪", "local"]);
        assert_eq!(session.history.as_ref().unwrap().current, Some(2));
        OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap()
            .write_all(b"-done\n")
            .unwrap();
        let read_new = ["history".into(), "-n".into()];
        commands::run(&mut session, &read_new, 0, false);
        assert_eq!(
            session.history_lines(),
            ["before\n雪", "local", "partial-done"]
        );
        fs::rename(&path, path.with_extension("old")).unwrap();
        fs::write(&path, b"1\t1\t0\t/\treplaced\n").unwrap();
        commands::run(&mut session, &read_new, 0, false);
        assert_eq!(
            session.history_lines(),
            ["local", "partial-done", "replaced"]
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn local_hint_refinements_reuse_only_complete_current_searches() {
        let mut history = History::default();
        let mut entries = Entries::default();
        let append = |entries: &mut Entries, line| {
            entries.append_line(line, false, false, true);
            entries.timestamps.push(UNKNOWN_TIME);
        };
        for line in ["test older", "test newer"] {
            append(&mut entries, line.to_owned());
        }
        for i in 0..2048 {
            append(&mut entries, format!(": row-{i}"));
        }
        let mut polls = 0;
        assert_eq!(
            history.suggestion(Some(&entries), "test", false, || {
                polls += 1;
                polls == 1
            }),
            None
        );
        assert_eq!(polls, 2);
        assert_eq!(
            history.suggestion(Some(&entries), "test", false, || true),
            Some(" newer")
        );
        for (prefix, suffix) in [("test", " newer"), ("test n", "ewer")] {
            assert_eq!(
                history.suggestion(Some(&entries), prefix, false, || panic!("cached hit")),
                Some(suffix)
            );
        }
        assert_eq!(
            history.suggestion(Some(&entries), "test o", false, || true),
            Some("lder")
        );
        assert_eq!(
            history.suggestion(Some(&entries), "empty", false, || true),
            None
        );
        assert_eq!(
            history.suggestion(Some(&entries), "empty x", false, || panic!("cached miss")),
            None
        );

        // Same population, new contents. Move the oldest row out and append
        // enough others that the new winner lies beyond the immediate suffix.
        entries.remove_range(0, 19);
        append(&mut entries, "empty x fresh".into());
        for i in 0..18 {
            append(&mut entries, format!(": new-{i}"));
        }
        assert_eq!(entries.lines.len(), 2050);
        assert_eq!(
            history.suggestion(Some(&entries), "empty x", false, || true),
            Some(" fresh")
        );
    }

    #[test]
    fn interrupted_hints_and_journal_appends_preserve_the_newest_match() {
        let mut history = History::default();
        history.read_records(
            b"1\t1\t0\t/tmp\tword one\n1\t1\t0\t/tmp\tword two\n".as_slice(),
            || false,
        );
        for i in 0..5000 {
            history.shared.push(&format!("padding {i}"));
        }
        let mut polls = 0;
        assert_eq!(
            history.suggestion(None, "word", true, || {
                polls += 1;
                polls == 1
            }),
            None
        );
        assert_eq!(polls, 2);
        assert_eq!(
            history.suggestion(None, "word", true, || true),
            Some(" two")
        );
        assert_eq!(
            history.suggestion(None, "word t", true, || false),
            Some("wo")
        );
        assert_eq!(
            history.suggestion(None, "word o", true, || true),
            Some("ne")
        );
        assert_eq!(history.suggestion(None, "word z", true, || true), None);
        assert_eq!(
            history.suggestion(None, "word zz", true, || panic!("known miss")),
            None
        );
        history.read_records(
            b"1\t2\t0\t/tmp\tword zzz\n1\t2\t0\t/tmp\tother\n".as_slice(),
            || false,
        );
        assert_eq!(
            history.suggestion(None, "word zz", true, || true),
            Some("z")
        );
    }

    #[test]
    fn older_matches_skip_metadata_and_count_each_record_once() {
        let state =
            std::env::temp_dir().join(format!("tonari-history-test-{}", std::process::id()));
        fs::create_dir_all(state.join("tonari")).unwrap();
        let mut session = Session::default();
        session.assign("XDG_STATE_HOME", state.to_str().unwrap());
        session.assign("HOME", state.to_str().unwrap());
        session.assign("HISTFILE", state.join(".bash_history").to_str().unwrap());
        session.assign("HISTFILESIZE", "100000");
        let path = file(&session).unwrap();
        let mut rows = String::from("1\t1\t0\t/hit\thit oldest\n");
        // The oldest hit is outside the snapshot and the Unicode hit is inside it.
        for _ in 0..230000 {
            rows.push_str("1\t1\t0\t/hit\tpadding\n");
        }
        rows.push_str("1\t1\t0\t/hit\tcmd hit hit\\n雪\n1\t1\t0\t/hit\tfinal\\tword\n");
        fs::write(&path, &rows).unwrap();
        let m = fs::metadata(&path).unwrap();
        let mut history = History {
            journal: Some((m.dev(), m.ino())),
            offset: m.len(),
            tail_start: m.len(),
            ..History::default()
        };
        history.prepare_search(&session, &|| false);
        let mut search = |query, prefix, skip| {
            history
                .older_match(&session, query, prefix, &mut Occurrence::Nth(skip), &|| {
                    false
                })
                .unwrap()
        };
        assert_eq!(search("hit", false, 0).as_deref(), Some("cmd hit hit\n雪"));
        assert_eq!(search("hit", false, 1).as_deref(), Some("hit oldest"));
        assert_eq!(search("hit", false, 2), None);
        assert_eq!(search("hit", true, 0).as_deref(), Some("hit oldest"));
        assert_eq!(
            search("hit\n雪", false, 0).as_deref(),
            Some("cmd hit hit\n雪")
        );
        assert_eq!(search("\t", false, 0).as_deref(), Some("final\tword"));
        assert_eq!(search("", false, 0).as_deref(), Some("final\tword"));
        fs::remove_file(path).unwrap();
        fs::remove_dir(state.join("tonari")).unwrap();
        fs::remove_dir(state).unwrap();
    }

    #[test]
    fn search_window_tracks_complete_commands_and_journal_replacement() {
        let root = std::env::temp_dir().join(format!("tonari-window-{}", std::process::id()));
        fs::create_dir_all(root.join("tonari")).unwrap();
        let mut session = Session::default();
        session.assign("HOME", root.to_str().unwrap());
        session.assign("HISTFILE", root.join(".bash_history").to_str().unwrap());
        session.assign("XDG_STATE_HOME", root.to_str().unwrap());
        let path = file(&session).unwrap();
        let pad = "1\t1\t0\t/needle\tcommon\n".repeat(2400);
        let first = format!("1\t1\t0\t/tmp\tfirst needle\n{pad}1\t1\t0\t/tmp\t雪 needle\n");
        fs::write(&path, first).unwrap();
        let mut history = History::default();
        history.prepare_search(&session, &|| false);
        let lookup = |h: &mut History, text: &str, skip| {
            h.find_command(
                &session,
                &mut View::Unread,
                &[SearchQuery {
                    text: text.into(),
                    skip,
                    shortest: text.len(),
                    atomic: Vec::new(),
                }],
                None,
                &|| false,
            )
            .unwrap()
        };
        assert_eq!(
            lookup(&mut history, "needle", 1).as_deref(),
            Some("first needle")
        );
        History::append(
            &session,
            &mut std::iter::once(("new 🌱", UNKNOWN_TIME)),
            None,
            0,
            Some(&mut history.window),
        );
        assert!(history.window.complete(&session).is_some());
        assert_eq!(lookup(&mut history, "🌱", 0).as_deref(), Some("new 🌱"));
        let next = path.with_extension("next");
        fs::write(
            &next,
            format!("{pad}1\t2\t0\t/needle\tnew text\n1\t1\t0\t/\tincomplete 🌱"),
        )
        .unwrap();
        fs::rename(next, &path).unwrap();
        assert!(history.window.complete(&session).is_none());
        history.prepare_search(&session, &|| false);
        assert!(lookup(&mut history, "🌱", 0).is_none());
        assert!(lookup(&mut history, "needle", 0).is_none());
        assert_eq!(lookup(&mut history, "text", 0).as_deref(), Some("new text"));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn refreshed_hint_suffix_stays_bounded_and_preserves_long_and_unfinished_rows() {
        let root = std::env::temp_dir().join(format!("tonari-suffix-{}", std::process::id()));
        fs::create_dir_all(root.join("tonari")).unwrap();
        let mut session = Session::default();
        session.assign("HOME", root.to_str().unwrap());
        session.assign("XDG_STATE_HOME", root.to_str().unwrap());
        session.assign("HISTFILE", root.join(".bash_history").to_str().unwrap());
        let path = file(&session).unwrap();
        fs::write(&path, b"1\t1\t0\t/\toriginal\n").unwrap();
        let mut writer = OpenOptions::new().append(true).open(&path).unwrap();
        let mut history = History::default();
        let refresh = |h: &mut History| assert!(h.refresh_unless(&session, &|| false));
        refresh(&mut history);
        let pad = "1\t1\t0\t/\tpadded command\n".repeat(5000);
        for _ in 0..3 {
            writer.write_all(pad.as_bytes()).unwrap();
            refresh(&mut history);
            assert!(history.shared.text.len() < 16 * 1024);
        }
        let long = "x".repeat(20000);
        writeln!(writer, "1\t1\t0\t/\tlong {long}").unwrap();
        writer.write_all(b"1\t1\t0\t/\tpartial").unwrap();
        // Force a recenter with the long command as the last complete row.
        let mut history = History::default();
        refresh(&mut history);
        assert!(history.shared.ends.is_empty());
        assert_eq!(history.tail_start, history.offset);
        let search = |h: &mut History, text: &str| {
            h.find_command(
                &session,
                &mut View::Unread,
                &[SearchQuery {
                    text: text.into(),
                    skip: 0,
                    shortest: text.len(),
                    atomic: Vec::new(),
                }],
                None,
                &|| false,
            )
            .unwrap()
        };
        assert_eq!(
            search(&mut history, "long ").unwrap(),
            format!("long {long}")
        );
        assert_eq!(
            search(&mut history, "original").as_deref(),
            Some("original")
        );
        assert_eq!(search(&mut history, "partial"), None);
        assert!(history.shared.ends.is_empty());
        writer.write_all(b"-done\n").unwrap();
        assert_eq!(
            search(&mut history, "partial").as_deref(),
            Some("partial-done")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn older_hint_refreshes_when_the_journal_changes_during_an_edit() {
        let root = std::env::temp_dir().join(format!("tonari-hint-replace-{}", std::process::id()));
        fs::create_dir_all(root.join("tonari")).unwrap();
        let mut session = Session::default();
        session.assign("HOME", root.to_str().unwrap());
        session.assign("XDG_STATE_HOME", root.to_str().unwrap());
        session.assign("HISTFILE", root.join(".bash_history").to_str().unwrap());
        let path = file(&session).unwrap();
        let pad = "1\t1\t0\t/\tpadding\n".repeat(2400);
        fs::write(&path, format!("1\t1\t0\t/\tlookup first\n{pad}")).unwrap();
        let mut h = History::default();
        let mut view = View::Unread;
        assert!(h.ensure(&session, &mut view, &|| false));
        assert_eq!(
            h.older_suggestion(&session, &mut view, "look", &|| false),
            Some("up first")
        );
        let replacement = path.with_extension("replacement");
        fs::write(&replacement, format!("{pad}1\t1\t0\t/\tlookup second\n")).unwrap();
        fs::rename(replacement, &path).unwrap();
        assert_eq!(
            h.older_suggestion(&session, &mut view, "looku", &|| false),
            Some("p second")
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn interrupted_read_restarts_at_the_first_unfinished_row() {
        let data = b"1\t1\t0\t/a\tfirst\n1\t2\t0\t/b\tsecond\\nline\n1\t3\t0\t/c\tlast\n";
        let mut history = History::default();
        // Stop after two short buffers, in the middle of the second record.
        let mut polls = 0;
        let input = BufReader::with_capacity(10, data.as_slice());
        assert!(!history.read_records(input, || {
            polls += 1;
            polls == 3
        }));
        assert_eq!(
            (0..history.shared.ends.len())
                .map(|i| history.shared.get(i))
                .collect::<Vec<_>>(),
            ["first"]
        );
        let offset = history.offset as usize;
        // The writer has yet to append the final newline.
        let partial = &data[offset..data.len() - 1];
        assert!(history.read_records(BufReader::with_capacity(3, partial), || false));
        assert_eq!(
            (0..history.shared.ends.len())
                .map(|i| history.shared.get(i))
                .collect::<Vec<_>>(),
            ["first", "second\nline"]
        );
        let rest = &data[history.offset as usize..];
        assert!(history.read_records(rest, || false));
        assert_eq!(
            (0..history.shared.ends.len())
                .map(|i| history.shared.get(i))
                .collect::<Vec<_>>(),
            ["first", "second\nline", "last"]
        );
        assert_eq!(history.offset, data.len() as u64);
    }
}

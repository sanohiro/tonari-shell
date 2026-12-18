#[cfg(target_os = "linux")]
mod directory;
pub(crate) mod image;
use crate::Session;
use std::cell::{Cell, LazyCell};
use std::collections::BTreeMap;
use std::io::{self, Write};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

#[derive(Clone)]
struct CwdPaths {
    local: PathBuf,
    candidates: Vec<PathBuf>,
    relative_winner: Option<PathBuf>,
}

#[derive(Clone)]
enum Alternate {
    Path(PathBuf),
    Cwd(Box<CwdPaths>),
}

impl Alternate {
    fn relative_spelling(path: &Path) -> Option<PathBuf> {
        (path.is_relative() && !path.as_os_str().as_bytes().starts_with(b"./"))
            .then(|| Path::new(".").join(path))
    }

    fn earlier_cwd<'a>(
        directories: impl Iterator<Item = &'a Path>,
        name: &str,
        winner: &Path,
    ) -> Option<Self> {
        let mut candidates = Vec::new();
        for dir in directories.filter(|d| d.as_os_str().as_bytes().starts_with(b".")) {
            if dir == Path::new(".") || crate::session::same_directory(dir, Path::new(".")) {
                candidates.push(dir.join(name));
            }
        }
        (!candidates.is_empty()).then(|| {
            Self::Cwd(Box::new(CwdPaths {
                local: Path::new(".").join(name),
                candidates,
                relative_winner: Self::relative_spelling(winner),
            }))
        })
    }

    fn executable(
        &self,
        exclusions: impl FnOnce() -> super::lookup::IgnoredExecutables,
    ) -> Option<&Path> {
        let path = match self {
            Self::Path(path) => path,
            Self::Cwd(paths) => {
                if super::lookup::executable(&paths.local) {
                    let ignored = exclusions();
                    if paths.candidates.iter().any(|candidate| {
                        !ignored.contains(candidate)
                            && candidate.parent().is_some_and(|dir| {
                                dir == Path::new(".")
                                    || crate::session::same_directory(dir, Path::new("."))
                            })
                    }) {
                        return Some(&paths.local);
                    }
                }
                paths.relative_winner.as_ref()?
            }
        };
        super::lookup::executable(path).then_some(path)
    }
}

#[derive(Clone)]
pub(crate) struct Entry {
    pub(super) path: PathBuf,
    hits: Cell<u64>,
    explicit: bool,
    current_candidate: Option<Alternate>,
}
impl Entry {
    fn relative_candidate(path: &Path) -> Option<Alternate> {
        Alternate::relative_spelling(path).map(Alternate::Path)
    }

    fn dot_relative(&self) -> bool {
        self.path.as_os_str().as_bytes().starts_with(b".")
    }

    fn resolved(
        &self,
        exclusions: impl FnOnce() -> super::lookup::IgnoredExecutables,
    ) -> Option<&Path> {
        if let Some(path) = self
            .current_candidate
            .as_ref()
            .and_then(|alternate| alternate.executable(exclusions))
        {
            return Some(path);
        }
        // A dotted directory can be an alias for cwd. Re-search PATH if its
        // cached command vanished, even without POSIX mode or checkhash.
        if self.dot_relative()
            && !super::lookup::executable(&self.path)
            && self.path.parent().is_some_and(|dir| {
                dir == Path::new(".") || crate::session::same_directory(dir, Path::new("."))
            })
        {
            return None;
        }
        Some(&self.path)
    }

    // Filesystem checks for an editor suggestion run on its worker thread.
    pub(crate) fn probe(&self, verify: bool) -> Option<bool> {
        let available =
            super::lookup::executable(self.resolved(super::lookup::IgnoredExecutables::default)?);
        (available || !verify).then_some(available)
    }
}

#[derive(Clone)]
pub(crate) struct Table {
    pub enabled: bool,
    entries: BTreeMap<String, Entry>,
    has_relative_searches: bool,
}

impl Default for Table {
    fn default() -> Self {
        Self {
            enabled: true,
            entries: BTreeMap::new(),
            has_relative_searches: false,
        }
    }
}

impl Table {
    pub(crate) fn items(&self) -> impl Iterator<Item = (&str, &str)> {
        self.entries
            .iter()
            .filter_map(|(k, e)| Some((k.as_str(), e.path.to_str()?)))
    }

    pub(crate) fn path_value(&self, key: &str) -> Option<&str> {
        self.entries.get(key)?.path.to_str()
    }

    pub(crate) fn bind_path(&mut self, key: String, value: String) {
        if self.enabled {
            self.entries.insert(
                key,
                Entry {
                    current_candidate: Entry::relative_candidate(Path::new(&value)),
                    path: value.into(),
                    hits: Cell::new(0),
                    explicit: true,
                },
            );
        }
    }

    fn record(&mut self, name: &str, entry: Entry) -> PathBuf {
        entry.hits.set(1);
        let path = entry.path.clone();
        self.insert(name, entry);
        path
    }

    fn insert(&mut self, name: &str, entry: Entry) {
        self.has_relative_searches |= !entry.explicit && entry.path.is_relative();
        self.entries.insert(name.into(), entry);
    }

    pub(crate) fn clear(&mut self) {
        self.has_relative_searches = false;
        self.entries.clear();
    }

    pub(crate) fn directory_changed(&mut self) {
        if !self.has_relative_searches {
            return;
        }
        #[cfg(target_os = "linux")]
        if self.entries.len() >= 16 && directory::recheck(self) {
            return;
        }
        self.has_relative_searches = false;
        let mut path = Vec::new();
        self.entries.retain(|_, e| {
            if e.explicit || e.path.is_absolute() {
                return true;
            }
            path.clear();
            path.extend_from_slice(e.path.as_os_str().as_bytes());
            path.push(0);
            let keep = std::ffi::CStr::from_bytes_with_nul(&path)
                .ok()
                .is_some_and(|name| super::lookup::check_candidate(name).unwrap_or(false));
            self.has_relative_searches |= keep;
            keep
        });
    }

    // The editor verifies both paths off the input thread. A relative PATH
    // component can make the current directory take precedence over a cached hit.
    pub(crate) fn correction_entry(
        &self,
        name: &str,
        verify: bool,
        session: &Session,
    ) -> (Option<Entry>, bool) {
        let entry = self.enabled.then(|| self.entries.get(name)).flatten();
        let search = verify || entry.is_none_or(Entry::dot_relative);
        let mut cached = entry.cloned();
        if let Some(Alternate::Cwd(paths)) =
            cached.as_mut().and_then(|e| e.current_candidate.as_mut())
        {
            let ignored = super::lookup::IgnoredExecutables::new(session);
            paths.candidates.retain(|p| !ignored.contains(p));
        }
        (cached, search)
    }

    pub(super) fn get(&self, name: &str, session: &Session) -> Option<&Path> {
        self.lookup(name, false, session)
    }

    pub(super) fn lookup(&self, name: &str, count: bool, session: &Session) -> Option<&Path> {
        if !self.enabled {
            return None;
        }
        let entry = self.entries.get(name)?;
        if count {
            entry.hits.set(entry.hits.get().saturating_add(1));
        }
        entry.resolved(|| super::lookup::IgnoredExecutables::new(session))
    }
}

// Err(Absent) means every PATH candidate was definitively missing.
// Ok(None) leaves permission failures and existing non-executables to exec.
pub(super) struct Absent;

pub(super) fn search(name: &str, session: &Session) -> Result<Option<Entry>, Absent> {
    let path = session.search_path(&[]);
    let mut entry = search_in(name, session, &path)?;
    if path.is_empty()
        && session.scalar_setting("PATH").is_none()
        && let Some(e) = &mut entry
    {
        e.current_candidate = Some(Alternate::Path(std::mem::replace(&mut e.path, name.into())));
    }
    Ok(entry)
}

pub(super) fn search_in(
    name: &str,
    session: &Session,
    directories: &std::ffi::OsStr,
) -> Result<Option<Entry>, Absent> {
    let ignored = super::lookup::IgnoredExecutables::new(session);
    let mut seen_dotted = false;
    let mut absent = true;
    let mut candidate = super::lookup::Candidate::new();
    // Keep the original index for relative hash rechecks, but avoid
    // probing the same spelling twice inside this one search.
    let mut visited = foldhash::HashSet::default();
    for (index, dir) in super::lookup::search_directories(directories).enumerate() {
        if !visited.insert(dir.as_os_str()) {
            continue;
        }
        let check_earlier = seen_dotted;
        seen_dotted |= dir.as_os_str().as_bytes().starts_with(b".");
        let Some(c) = candidate.join(dir, name) else {
            absent = false;
            continue;
        };
        let path = Path::new(std::ffi::OsStr::from_bytes(c.to_bytes()));
        if ignored.contains(path) {
            continue;
        }
        match super::lookup::check_candidate(c) {
            Ok(true) => {
                return Ok(Some(Entry {
                    path: path.to_owned(),
                    hits: Cell::new(0),
                    explicit: false,
                    current_candidate: (if check_earlier {
                        Alternate::earlier_cwd(
                            super::lookup::search_directories(directories).take(index),
                            name,
                            path,
                        )
                    } else {
                        None
                    })
                    .or_else(|| Entry::relative_candidate(path)),
                }));
            }
            Err(e)
                if matches!(
                    e.raw_os_error(),
                    Some(libc::ENOENT | libc::ENOTDIR | libc::EISDIR)
                ) => {}
            _ => absent = false,
        }
    }
    if absent { Err(Absent) } else { Ok(None) }
}

pub(super) fn resolve(session: &mut Session, name: &str) -> Result<Option<PathBuf>, Absent> {
    if session.substitution_path || !session.hashes.enabled || name.contains('/') || name.is_empty()
    {
        return Ok(None);
    }
    if let Some(path) = session.hashes.lookup(name, true, session) {
        if !(session.posix || session.shopt.checkhash) || super::lookup::executable(path) {
            return Ok(Some(path.into()));
        }
        session.hashes.entries.remove(name);
    }
    Ok(search(name, session)?.map(|entry| session.hashes.record(name, entry)))
}

// Bash resolves a foreground external name in its parent before command
// redirections, including redirections whose operands are evaluated in a child.
pub(super) fn resolve_command(
    session: &mut Session,
    cmd: &super::PreparedCommand,
) -> Result<Option<PathBuf>, Absent> {
    resolve_name(
        session,
        &cmd.words[0],
        cmd.default_path,
        cmd.assignments.iter().any(|(key, _)| key == "PATH"),
    )
}

pub(super) fn resolve_name(
    session: &mut Session,
    name: &str,
    default_path: bool,
    temporary_path: bool,
) -> Result<Option<PathBuf>, Absent> {
    if temporary_path {
        session.hashes.clear();
        return Ok(None);
    }
    if !default_path {
        return resolve(session, name);
    }
    if !session.hashes.enabled || name.is_empty() || name.contains('/') {
        return Ok(None);
    }
    // command -p bypasses an old hash and records the standard-path result.
    Ok(
        search_in(name, session, super::lookup::default_system_path())?
            .map(|entry| session.hashes.record(name, entry)),
    )
}

pub(super) fn run(session: &mut Session, mut args: &[String]) -> u8 {
    if !session.hashes.enabled {
        diagnostic!("hash: hashing disabled");
        return 1;
    }
    let (mut list, mut remove, mut print, mut clear, mut supplied) =
        (false, false, false, false, None);
    while let Some(opt) = crate::builtins::flags::next(&mut args) {
        let mut flags = opt[1..].chars();
        while let Some(flag) = flags.next() {
            match flag {
                'l' => list = true,
                'd' => remove = true,
                't' => print = true,
                'r' => clear = true,
                'p' => {
                    let Some(path) = crate::builtins::flags::value(flags.as_str(), &mut args)
                    else {
                        diagnostic!("hash: -p requires a pathname");
                        return 2;
                    };
                    supplied = Some(path);
                    break;
                }
                _ => {
                    diagnostic!("hash: {opt}: invalid option");
                    return 2;
                }
            }
        }
    }
    if args.is_empty() {
        let error = if remove {
            Some("-d")
        } else if print {
            Some("-t")
        } else {
            None
        };
        if let Some(flag) = error {
            diagnostic!("hash: {flag}: option requires an argument");
            return 1;
        }
        if supplied.is_some() {
            diagnostic!("hash: command name required");
            return 2;
        }
    }
    if clear {
        session.hashes.clear();
        if args.is_empty() {
            return 0;
        }
    }
    let print_entry = |out: &mut dyn Write, name: &str, path: &Path| -> io::Result<()> {
        let path = path.to_string_lossy();
        use crate::word::quote::shell_quote as quote;
        writeln!(out, "builtin hash -p {} {}", quote(&path), quote(name))
    };
    if args.is_empty() {
        let mut out = crate::builtins::listing_stdout("hash");
        let header = if session.hashes.entries.is_empty() {
            (!session.posix && (!list || session.shopt.compat <= 50))
                .then_some("hash: hash table empty")
        } else {
            (!list).then_some("hits\tcommand")
        };
        if let Some(header) = header
            && writeln!(out, "{header}").is_err()
        {
            return 1;
        }
        let mut decimal = itoa::Buffer::new();
        let mut row = Vec::new();
        for (name, e) in &session.hashes.entries {
            let result = if list {
                print_entry(&mut out, name, &e.path)
            } else {
                let hits = decimal.format(e.hits.get()).as_bytes();
                row.clear();
                row.resize(4usize.saturating_sub(hits.len()), b' ');
                row.extend_from_slice(hits);
                row.push(b'\t');
                row.extend_from_slice(e.path.to_string_lossy().as_bytes());
                row.push(b'\n');
                out.write_all(&row)
            };
            if result.is_err() {
                return 1;
            }
        }
        return out.flush().map_or(1, |()| 0);
    }
    let is_directory = LazyCell::new(|| supplied.is_some_and(|path| Path::new(path).is_dir()));
    let mut output = None;
    let mut status = 0;
    for name in args {
        let entry = if print {
            if let Some(path) = session.hashes.lookup(name, true, session) {
                let out = output.get_or_insert_with(|| crate::builtins::stdout_for("hash"));
                let result = if list {
                    print_entry(out, name, path)
                } else if args.len() > 1 {
                    writeln!(out, "{name}\t{}", path.display())
                } else {
                    writeln!(out, "{}", path.display())
                };
                if result.is_err() {
                    return 1;
                }
                continue;
            }
            None
        } else if name.contains('/') {
            continue;
        } else if let Some(path) = supplied {
            if *is_directory {
                diagnostic!("hash: {path}: Is a directory");
                status = 1;
                continue;
            }
            if let Some(entry) = session.hashes.entries.get_mut(name) {
                entry.path.clear();
                entry.path.push(path);
                entry.hits.set(0);
                entry.current_candidate = Entry::relative_candidate(&entry.path);
                entry.explicit = true;
                continue;
            }
            Some(Entry {
                path: path.into(),
                hits: Cell::new(0),
                explicit: true,
                current_candidate: Entry::relative_candidate(Path::new(path)),
            })
        } else if remove {
            if session.hashes.entries.remove(name).is_some() {
                continue;
            }
            None
        } else {
            if !session.disabled_builtins.contains(name)
                && super::named_builtin(name, &[], 0).is_some()
                || session.functions.contains_key(name)
            {
                continue;
            }
            session.hashes.entries.remove(name);
            search(name, session).ok().flatten()
        };
        if let Some(entry) = entry {
            session.hashes.insert(name, entry);
        } else {
            diagnostic!("hash: {name}: not found");
            status = 1;
        }
    }
    output.map_or(status, |mut out| out.flush().map_or(1, |()| status))
}

// Classification travels with the generator. A programmable word can have the
// same spelling as an executable or directory in the current working directory.
use super::*;
use std::borrow::Cow;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Origin {
    #[default]
    Word,
    Command,
    Path,
    Directory,
}

#[derive(Default)]
pub(crate) enum Origins {
    #[default]
    Words,
    Uniform(Origin),
    SiblingPaths(Origin, usize),
    VariableNames {
        at_end: bool,
    },
    CommandsWithDirectory(String),
    Ranked(Vec<Origin>),
    Mixed(Box<foldhash::HashMap<String, Origin>>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Plain,
    Command,
    Directory,
    File,
}

impl Completion {
    pub(crate) fn label_start(&self) -> usize {
        if !matches!(
            self.origins,
            Origins::Uniform(Origin::Path | Origin::Directory) | Origins::SiblingPaths(..)
        ) {
            return 0;
        }
        let Some(first) = self.choices.first() else {
            return 0;
        };
        if self.choices.len() == 1 || first.starts_with(['$', '~']) {
            return 0;
        }
        let Some((dir, _)) = first.trim_end_matches('/').rsplit_once('/') else {
            return 0;
        };
        let parent = &first[..dir.len() + 1];
        if self
            .choices
            .iter()
            .all(|name| name.starts_with(parent) && name.len() > parent.len())
        {
            parent.len()
        } else {
            0
        }
    }

    pub(crate) fn origin(&self, index: usize) -> Origin {
        let word = &self.choices[index];
        match &self.origins {
            Origins::Words | Origins::VariableNames { .. } => Origin::Word,
            Origins::Ranked(kinds) => kinds[index],
            Origins::CommandsWithDirectory(dir) => {
                if word == dir {
                    Origin::Directory
                } else {
                    Origin::Command
                }
            }
            Origins::Uniform(origin) | Origins::SiblingPaths(origin, _) => *origin,
            Origins::Mixed(map) => map
                .get(word.as_str())
                .or_else(|| word.strip_suffix('/').and_then(|name| map.get(name)))
                .copied()
                .unwrap_or_default(),
        }
    }

    // The generator verified these bytes in every basename before quoting.
    pub(crate) fn shared_leaf_prefix(&self) -> Option<&str> {
        let Origins::SiblingPaths(_, len) = self.origins else {
            return None;
        };
        let first = self.choices.first()?.trim_end_matches('/');
        first.rsplit('/').next()?.get(..len)
    }

    pub(crate) fn match_name(&self, index: usize) -> &str {
        let word = &self.choices[index];
        if matches!(self.origins, Origins::VariableNames { .. }) {
            word.trim_end_matches(['}', '\'', '"'])
        } else if let Some(path) = word.strip_suffix('/')
            && !self.literal_slashes.contains(index)
            && self.origin(index) != Origin::Word
        {
            path
        } else {
            word
        }
    }

    pub(crate) fn variable_directory(&self, word: &str, session: &Session) -> bool {
        matches!(self.origins, Origins::VariableNames { at_end: true })
            && session.variable_is_directory(word.trim_end_matches(['}', '\'', '"']))
    }

    pub(crate) fn kind(&self, index: usize, session: &Session) -> Kind {
        self.known_kind(index, session)
            .unwrap_or_else(|path| file_kind(&path))
    }

    // Classify every row of a listing. Only the per-file checks leave the
    // session's thread; they dominate a large listing on macOS, where an
    // executable-permission check costs several microseconds.
    pub(crate) fn kinds(&self, session: &Session) -> Vec<Kind> {
        let mut kinds = Vec::with_capacity(self.choices.len());
        let mut pending = Vec::new();
        for i in 0..self.choices.len() {
            kinds.push(match self.known_kind(i, session) {
                Ok(kind) => kind,
                Err(path) => {
                    pending.push((i, path));
                    Kind::File
                }
            });
        }
        let workers = if pending.len() >= PARALLEL_FILE_KINDS {
            std::thread::available_parallelism().map_or(1, |n| n.get().min(4))
        } else {
            1
        };
        // Typeahead stays visible while this thread classifies its rows.
        let classify_own = |kinds: &mut [Kind], rows: &[(usize, Cow<'_, Path>)]| {
            for (n, (i, path)) in rows.iter().enumerate() {
                if n % 64 == 63 {
                    crate::editor::preview::scan_input();
                }
                kinds[*i] = file_kind(path);
            }
        };
        if workers == 1 {
            classify_own(&mut kinds, &pending);
            return kinds;
        }
        let chunk = pending.len().div_ceil(workers);
        std::thread::scope(|scope| {
            let mut parts = pending.chunks(chunk);
            let own = parts.next().unwrap_or_default();
            let threads: Vec<_> = parts
                .map(|part| {
                    let spawned = std::thread::Builder::new().spawn_scoped(scope, move || {
                        part.iter()
                            .map(|(_, path)| file_kind(path))
                            .collect::<Vec<_>>()
                    });
                    (part, spawned)
                })
                .collect();
            classify_own(&mut kinds, own);
            for (part, spawned) in threads {
                let classified = match spawned {
                    Ok(worker) => worker.join().unwrap(),
                    Err(_) => part.iter().map(|(_, path)| file_kind(path)).collect(),
                };
                for ((i, _), kind) in part.iter().zip(classified) {
                    kinds[*i] = kind;
                }
            }
        });
        kinds
    }

    // Err carries the path whose file type and permissions decide the kind.
    fn known_kind(&self, index: usize, session: &Session) -> Result<Kind, Cow<'_, Path>> {
        let word = &self.choices[index];
        Ok(match self.origin(index) {
            Origin::Word if self.variable_directory(word, session) => Kind::Directory,
            Origin::Word => Kind::Plain,
            Origin::Directory => Kind::Directory,
            Origin::Command if crate::completion_spec::KEYWORDS.contains(&word.as_str()) => {
                Kind::Plain
            }
            Origin::Command
                if !word.ends_with('/') && self.unmarked.binary_search(&index).is_err() =>
            {
                Kind::Command
            }
            _ if self.unmarked.binary_search(&index).is_ok()
                || word.ends_with('/') && !self.literal_slashes.contains(index) =>
            {
                Kind::Directory
            }
            _ => {
                let expanded = if let Some((len, parent)) = &self.display_parent {
                    // A repeated separator must not make the rest absolute.
                    Some(parent.join(word[*len..].trim_start_matches('/')))
                } else if word.starts_with('~') && self.quoting.home.tilde {
                    crate::completion_spec::tilde_word_path(session, word)
                } else if let Some(tail) = word.strip_prefix("$HOME/")
                    && self.quoting.home.variable
                {
                    // Only a kept variable spelling expands once accepted. Join as
                    // the shell does: "$HOME//x" is not the absolute path "/x".
                    session
                        .scalar_setting("HOME")
                        .map(|home| PathBuf::from(format!("{home}/{tail}")))
                } else {
                    None
                };
                return Err(expanded.map_or(Cow::Borrowed(Path::new(word)), Cow::Owned));
            }
        })
    }
}

// Spawning workers costs more than a few hundred permission checks.
const PARALLEL_FILE_KINDS: usize = 512;

fn file_kind(path: &Path) -> Kind {
    match crate::execute::check_executable(path) {
        Ok(true) => Kind::Command,
        Err(err) if err.raw_os_error() == Some(libc::EISDIR) => Kind::Directory,
        _ => Kind::File,
    }
}

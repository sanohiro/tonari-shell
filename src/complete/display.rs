// Classification travels with the generator. A programmable word can have the
// same spelling as an executable or directory in the current working directory.
use super::*;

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
    pub(crate) fn kind(&self, index: usize, session: &Session) -> Kind {
        let word = &self.choices[index];
        let origin = match &self.origins {
            Origins::Words => Origin::Word,
            Origins::Ranked(kinds) => kinds[index],
            Origins::CommandsWithDirectory(dir) => {
                if word == dir {
                    Origin::Directory
                } else {
                    Origin::Command
                }
            }
            Origins::Uniform(origin) => *origin,
            Origins::Mixed(map) => map
                .get(word.as_str())
                .or_else(|| word.strip_suffix('/').and_then(|name| map.get(name)))
                .copied()
                .unwrap_or_default(),
        };
        match origin {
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
                    Some(parent.join(&word[*len..]))
                } else if let Some(tail) = word.strip_prefix("~/") {
                    session.tilde_path(tail)
                } else if let Some((user, tail)) =
                    word.strip_prefix('~').and_then(|w| w.split_once('/'))
                {
                    crate::word::named_home(user).map(|home| Path::new(&home).join(tail))
                } else {
                    None
                };
                match crate::execute::check_executable(
                    expanded.as_deref().unwrap_or_else(|| Path::new(word)),
                ) {
                    Ok(true) => Kind::Command,
                    Err(err) if err.raw_os_error() == Some(libc::EISDIR) => Kind::Directory,
                    _ => Kind::File,
                }
            }
        }
    }
}

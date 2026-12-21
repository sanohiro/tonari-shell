use std::collections::BTreeMap;
use std::io::{self, Read, Write};
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use crate::Session;

macro_rules! actions {
    ($($variant:ident => $name:literal [$($key:literal),*]),+ $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(super) enum Action { $($variant),+ }
        const ACTIONS: &[(Action, &str, &[&[u8]])] = &[$((Action::$variant, $name, &[$($key),*])),+];
    }
}
actions! {
    Abort => "abort" [b"\x07", b"\x18\x07", b"\x1b\x07"],
    Accept => "accept-line" [b"\n", b"\r"],
    Back => "backward-char" [b"\x02", b"\x1bOD", b"\x1b[D"],
    Rubout => "backward-delete-char" [b"\x08", b"\x7f"],
    KillBack => "backward-kill-line" [b"\x18\x7f"],
    KillBackWord => "backward-kill-word" [b"\x1b\x08", b"\x1b\x7f"],
    BackWord => "backward-word" [b"\x1b[1;5D"],
    PreviousToken => "tonari-history-token-backward" [b"\x1b[1;3A", b"\x1b[1;9A"],
    NextToken => "tonari-history-token-forward" [b"\x1b[1;3B", b"\x1b[1;9B"],
    PreviousDirectory => "tonari-previous-directory" [b"\x1b[1;3D", b"\x1bb"],
    NextDirectory => "tonari-next-directory" [b"\x1b[1;3C", b"\x1bf"],
    FirstHistory => "beginning-of-history" [b"\x1b<"],
    Home => "beginning-of-line" [b"\x01", b"\x1bOH", b"\x1b[H", b"\x1b[1~", b"\x1b[7~"],
    Paste => "bracketed-paste-begin" [b"\x1b[200~"],
    Clear => "clear-screen" [b"\x0c"],
    Complete => "complete" [b"\t", b"\x1b\x1b"],
    Copy => "copy-region-as-kill" [b"\x1bw"],
    Delete => "delete-char" [b"\x04", b"\x1b[3~"],
    LastHistory => "end-of-history" [b"\x1b>"],
    End => "end-of-line" [b"\x05", b"\x1bOF", b"\x1b[F", b"\x1b[4~", b"\x1b[8~"],
    SwapMark => "exchange-point-and-mark" [b"\x18\x18"],
    Forward => "forward-char" [b"\x06", b"\x1bOC", b"\x1b[C"],
    ForwardWord => "forward-word" [b"\x1b[1;5C"],
    UpperWord => "upcase-word" [b"\x1bu"],
    LowerWord => "downcase-word" [b"\x1bl"],
    CapitalWord => "capitalize-word" [b"\x1bc"],
    TransposeWords => "transpose-words" [b"\x1bt"],
    WholeLine => "kill-whole-line" [],
    RubFilename => "unix-filename-rubout" [],
    Newline => "tonari-insert-newline" [b"\x1b\r", b"\x1b\n", b"\x1b[13;3u", b"\x1b[27;3;13~"],
    TabInsert => "tab-insert" [],
    Filter => "tonari-filter-completions" [],
    Menu => "menu-complete" [],
    MenuBack => "menu-complete-backward" [],
    ReverseComplete => "tonari-previous-completion" [b"\x1b[Z"],
    Reload => "re-read-init-file" [b"\x18\x12"],
    HistoryExpand => "history-expand-line" [b"\x1b^"],
    MagicSpace => "magic-space" [],
    Comment => "insert-comment" [b"\x1b#"],
    Kill => "kill-line" [b"\x0b"],
    Cut => "kill-region" [],
    KillWord => "kill-word" [b"\x1b[3;5~", b"\x1bd"],
    Redraw => "redraw-current-line" [],
    Emacs => "emacs-editing-mode" [],
    EditAndExecute => "edit-and-execute-command" [b"\x18\x05"],
    ViEditAndExecute => "vi-edit-and-execute-command" [],
    Vi => "vi-editing-mode" [],
    ViCommand => "vi-movement-mode" [],
    ViInsert => "vi-insertion-mode" [],
    ViAppend => "vi-append-mode" [],
    ViAppendEnd => "vi-append-eol" [],
    ViFirst => "vi-insert-beg" [],
    ViFirstPrint => "vi-first-print" [],
    ViDigit => "vi-arg-digit" [],
    ViNextWord => "vi-next-word" [],
    ViPrevWord => "vi-prev-word" [],
    ViEndWord => "vi-end-word" [],
    ViChange => "vi-change-to" [],
    ViSubstitute => "vi-subst" [],
    ViDelete => "vi-delete-to" [],
    ViYank => "vi-yank-to" [],
    ViFetch => "vi-fetch-history" [],
    ViUndo => "vi-undo" [],
    ViEof => "vi-eof-maybe" [],
    ViPut => "vi-put" [],
    ViFind => "vi-char-search" [],
    ViReplaceChar => "vi-change-char" [],
    ViToggleCase => "vi-change-case" [],
    Down => "next-history" [b"\x0e"],
    PrefixDown => "history-search-forward" [b"\x1bOB", b"\x1b[B"],
    List => "possible-completions" [b"\x1b=", b"\x1b?"],
    Up => "previous-history" [b"\x10"],
    PrefixUp => "history-search-backward" [b"\x1bOA", b"\x1b[A"],
    Quote => "quoted-insert" [b"\x11", b"\x16"],
    ViSearch => "vi-search" [],
    ViRepeatSearch => "vi-search-again" [],
    ForwardSearch => "forward-search-history" [b"\x13"],
    Search => "reverse-search-history" [b"\x12"],
    Insert => "self-insert" [],
    Overwrite => "overwrite-mode" [b"\x1b[2~"],
    Mark => "set-mark" [b"\0", b"\x1b "],
    Transpose => "transpose-chars" [b"\x14"],
    Discard => "unix-line-discard" [b"\x15"],
    RubWord => "unix-word-rubout" [b"\x17"],
    Undo => "undo" [b"\x18\x15", b"\x1f"],
    LastArg => "yank-last-arg" [b"\x1b.", b"\x1b_"],
    YankPop => "yank-pop" [b"\x1by"],
    Yank => "yank" [b"\x19"],
}

fn named_actions() -> impl Iterator<Item = (Action, &'static str, &'static [&'static [u8]])> {
    ACTIONS
        .iter()
        .copied()
        .flat_map(|entry @ (action, _, keys)| {
            std::iter::once(entry).chain((action == Action::LastArg).then_some((
                action,
                "insert-last-argument",
                keys,
            )))
        })
}

// Group by length and first letter so lookup only compares a few action names.
// The catalog stays in display order for bind -p and bind -l.
const fn name_bucket(name: &[u8]) -> usize {
    (name.len() ^ name[0].to_ascii_lowercase() as usize) % 64
}

const NAME_INDEX: ([Option<Action>; 64], [Option<Action>; ACTIONS.len()]) = {
    let mut heads = [None; 64];
    let mut next = [None; ACTIONS.len()];
    let mut i = 0;
    while i < ACTIONS.len() {
        let (action, name, _) = ACTIONS[i];
        let bucket = name_bucket(name.as_bytes());
        next[i] = heads[bucket];
        heads[bucket] = Some(action);
        i += 1;
    }
    (heads, next)
};

fn action_named(name: &str) -> Option<Action> {
    if name.eq_ignore_ascii_case("insert-last-argument") {
        return Some(Action::LastArg);
    }
    if name.is_empty() {
        return None;
    }
    let mut entry = NAME_INDEX.0[name_bucket(name.as_bytes())];
    while let Some(action) = entry {
        let i = action as usize;
        if ACTIONS[i].1.eq_ignore_ascii_case(name) {
            return Some(action);
        }
        entry = NAME_INDEX.1[i];
    }
    None
}

pub(crate) fn names() -> impl Iterator<Item = &'static str> {
    named_actions().map(|(_, name, _)| name)
}

// Built from the same definitions as bind -p, including vi command prefixes.
const fn default_keys(map: Keymap, prefix: &[u8]) -> [(Option<Action>, bool); 128] {
    let mut table = [(None, false); 128];
    let mut a = 0;
    while a < ACTIONS.len() {
        let (action, _, emacs) = ACTIONS[a];
        let keys = map.defaults(action, emacs);
        let mut k = 0;
        while k < keys.len() {
            let key = keys[k];
            let mut index = 0;
            while index < prefix.len() && index < key.len() && key[index] == prefix[index] {
                index += 1;
            }
            if index != prefix.len() || index == key.len() {
                k += 1;
                continue;
            }
            let entry = &mut table[key[index] as usize];
            if key.len() > index + 1 {
                entry.1 = true;
            } else if entry.0.is_none() {
                entry.0 = Some(action);
            }
            k += 1;
        }
        a += 1;
    }
    table
}
const fn keymaps(prefix: &[u8]) -> [[(Option<Action>, bool); 128]; 3] {
    [
        default_keys(Keymap::Emacs, prefix),
        default_keys(Keymap::Insert, prefix),
        default_keys(Keymap::Command, prefix),
    ]
}
static FIRST_KEY: [[(Option<Action>, bool); 128]; 3] = keymaps(b"");
static ESC_KEY: [[(Option<Action>, bool); 128]; 3] = keymaps(b"\x1b");
static CSI_KEY: [[(Option<Action>, bool); 128]; 3] = keymaps(b"\x1b[");

#[derive(Clone)]
pub(super) enum Binding {
    Edit(Action),
    Macro(Rc<[u8]>),
    Shell(Rc<str>),
    Removed,
}
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Keymap {
    #[default]
    Emacs,
    Insert,
    Command,
}
impl Keymap {
    fn parse(name: &str) -> Result<Self, String> {
        match name {
            "emacs" | "emacs-standard" => Ok(Self::Emacs),
            "vi" | "vi-move" | "vi-command" => Ok(Self::Command),
            "vi-insert" | "vi-insertion" => Ok(Self::Insert),
            _ => Err(format!("{name}: unsupported keymap")),
        }
    }
    const fn defaults(
        self,
        action: Action,
        emacs: &'static [&'static [u8]],
    ) -> &'static [&'static [u8]] {
        use Action::*;
        match self {
            Self::Emacs => emacs,
            Self::Insert => match action {
                ViCommand => &[b"\x1b"],
                ViEof => &[b"\x04"],
                Delete => &[b"\x1b[3~"],
                // Bash's vi-insert map has no Meta-Return or Meta-Escape. Keeping
                // them would treat Esc followed by Enter, Esc or an arrow key as
                // one key instead of leaving insert mode first.
                Newline => &[b"\x1b[13;3u", b"\x1b[27;3;13~"],
                Complete => &[b"\t"],
                Accept | Rubout | Clear | Paste | Quote | RubWord | Discard | Yank | Overwrite
                | Undo | Search | ForwardSearch | Transpose => emacs,
                Home => &[b"\x1bOH", b"\x1b[H"],
                End => &[b"\x1bOF", b"\x1b[F"],
                Back => &[b"\x1bOD", b"\x1b[D"],
                Forward => &[b"\x1bOC", b"\x1b[C"],
                Up | Down | PrefixUp | PrefixDown => emacs,
                PreviousToken | NextToken => emacs,
                PreviousDirectory => &[b"\x1b[1;3D"],
                NextDirectory => &[b"\x1b[1;3C"],
                _ => &[],
            },
            Self::Command => match action {
                ViFetch => &[b"G"],
                ViUndo => &[b"u", b"\x1f"],
                ViEof => &[b"\x04"],
                ViPut => &[b"p", b"P"],
                ViFind => &[b"f", b"F", b"t", b"T", b";", b","],
                ViReplaceChar => &[b"r"],
                ViToggleCase => &[b"~"],
                ViEditAndExecute => &[b"v"],
                ViInsert => &[b"i"],
                ViAppend => &[b"a"],
                ViAppendEnd => &[b"A"],
                ViFirst => &[b"I"],
                Home => &[b"0", b"\x1b[H"],
                ViFirstPrint => &[b"^"],
                ViDigit => &[b"1", b"2", b"3", b"4", b"5", b"6", b"7", b"8", b"9"],
                End => &[b"$", b"\x1b[F"],
                Back => &[b"h", b"\x08", b"\x1b[D"],
                Forward => &[b"l", b" ", b"\x1b[C"],
                ViNextWord => &[b"w", b"W"],
                ViPrevWord => &[b"b", b"B"],
                ViEndWord => &[b"e", b"E"],
                ViChange => &[b"c", b"C"],
                ViSubstitute => &[b"s", b"S"],
                ViDelete => &[b"d", b"D"],
                ViYank => &[b"y", b"Y"],
                Delete => &[b"x", b"\x1b[3~"],
                Rubout => &[b"X"],
                Up => &[b"k", b"-", b"\x10"],
                Down => &[b"j", b"+", b"\x0e"],
                Yank | Discard | RubWord | Kill | Transpose => emacs,
                Search => &[b"\x12"],
                ViSearch => &[b"/", b"?"],
                ViRepeatSearch => &[b"n", b"N"],
                Accept | Clear | Paste | PrefixUp | PrefixDown => emacs,
                PreviousToken | NextToken => emacs,
                PreviousDirectory => &[b"\x1b[1;3D"],
                NextDirectory => &[b"\x1b[1;3C"],
                _ => &[],
            },
        }
    }
}
#[derive(Clone, Default)]
struct KeyTable {
    sequences: BTreeMap<Vec<u8>, Binding>,
    // Removed bindings still override defaults and must reach the dispatcher.
    first_bytes: [u64; 4],
}

impl KeyTable {
    fn prefix_bit(byte: u8) -> (usize, u64) {
        (usize::from(byte / 64), 1u64 << (byte % 64))
    }
    fn set(&mut self, key: Vec<u8>, binding: Binding) {
        if let Some(&first) = key.first() {
            let (word, bit) = Self::prefix_bit(first);
            self.first_bytes[word] |= bit;
        }
        self.sequences.insert(key, binding);
    }
    fn starts_with(&self, first: u8) -> bool {
        let (word, bit) = Self::prefix_bit(first);
        self.first_bytes[word] & bit != 0
    }
}

#[derive(Clone, Default)]
pub(crate) struct Bindings {
    keys: [Option<Rc<KeyTable>>; 3],
    pub(crate) map: Keymap,
    prefer_vi: Option<bool>,
    pub(super) blink_matching_paren: bool,
    pub(super) disable_completion: bool,
    pub(super) hide_stats: bool,
    pub(super) no_colored_stats: bool,
    pub(crate) ignore_case: bool,
    pub(crate) map_case: bool,
    pub(crate) hide_dotfiles: bool,
    pub(crate) duplicate_suffix: bool,
    pub(crate) unmarked_dirs: bool,
    pub(crate) mark_symlinked_dirs: bool,
    pub(super) comment_begin: Option<Rc<str>>,
    bracketed_paste: Option<bool>,
    timeout: Option<i32>,
    initialized: bool,
    other_settings: Option<Rc<BTreeMap<String, String>>>,
}
impl Bindings {
    pub(super) fn listing_limits(&self) -> (usize, bool) {
        let setting = |name: &str| self.other_settings.as_ref()?.get(name);
        let query = setting("completion-query-items")
            .and_then(|v| v.parse().ok())
            .unwrap_or(100);
        let page =
            setting("page-completions").is_some_and(|s| s.eq_ignore_ascii_case("on") || s == "1");
        (query, page)
    }
    pub(super) fn paste(&self) -> bool {
        self.bracketed_paste.unwrap_or(true)
    }
    pub(super) fn timeout(&self) -> i32 {
        self.timeout.unwrap_or(500)
    }
    fn set(&mut self, key: Vec<u8>, binding: Binding) {
        Rc::make_mut(self.keys[self.map as usize].get_or_insert_with(Default::default))
            .set(key, binding);
    }
    fn unbind(&mut self, key: Vec<u8>) {
        if key.is_empty() {
            return;
        }
        // An implicit self-insert binding also needs an explicit override.
        let (current, prefix) = self.lookup(&key);
        if prefix
            || matches!(current, Some(Binding::Removed))
            || matches!(key.as_slice(), [32..=126 | 128..=255]) && self.map != Keymap::Command
            || current.is_some()
                && ACTIONS.iter().any(|&(action, _, keys)| {
                    self.map.defaults(action, keys).contains(&key.as_slice())
                })
        {
            self.set(key, Binding::Removed);
            return;
        }
        let slot = &mut self.keys[self.map as usize];
        let Some(table) = slot
            .as_mut()
            .filter(|table| table.sequences.contains_key(&key))
        else {
            return;
        };
        let table = Rc::make_mut(table);
        table.sequences.remove(&key);
        if table.sequences.is_empty() {
            *slot = None;
        } else if let Some(&first) = key.first() {
            use std::ops::Bound::{Included, Unbounded};
            let next = table
                .sequences
                .range::<[u8], _>((Included(&[first][..]), Unbounded))
                .next();
            if next.is_none_or(|(k, _)| k.first() != Some(&first)) {
                let (word, bit) = KeyTable::prefix_bit(first);
                table.first_bytes[word] &= !bit;
            }
        }
    }
    pub(super) fn literal_byte(&self, byte: u8) -> bool {
        byte >= b' ' && byte != 0x7f && !self.custom_start(byte)
    }

    pub(super) fn custom_start(&self, byte: u8) -> bool {
        self.keys[self.map as usize]
            .as_deref()
            .is_some_and(|keys| keys.starts_with(byte))
    }
    pub(super) fn toggles_filter(&self, seq: &[u8]) -> bool {
        matches!(
            self.lookup(seq).0,
            Some(Binding::Edit(Action::Filter | Action::ForwardSearch))
        )
    }
    pub(super) fn filter_prefix(&self, seq: &[u8]) -> bool {
        use std::ops::Bound::{Excluded, Unbounded};
        self.keys[self.map as usize].as_ref().is_some_and(|keys| {
            keys.sequences
                .range::<[u8], _>((Excluded(seq), Unbounded))
                .take_while(|(key, _)| key.starts_with(seq))
                .any(|(_, binding)| {
                    matches!(
                        binding,
                        Binding::Edit(Action::Filter | Action::ForwardSearch)
                    )
                })
        })
    }
    pub(super) fn explicit(&self, seq: &[u8]) -> bool {
        self.keys[self.map as usize]
            .as_ref()
            .is_some_and(|table| table.sequences.contains_key(seq))
    }
    pub(super) fn lookup(&self, seq: &[u8]) -> (Option<Binding>, bool) {
        let (mut exact, mut longer) = (None, false);
        if let Some(keys) = self.keys[self.map as usize].as_deref() {
            use std::ops::Bound::{Included, Unbounded};
            let mut items = keys.sequences.range::<[u8], _>((Included(seq), Unbounded));
            if let Some((key, binding)) = items.next() {
                if key.as_slice() == seq {
                    exact = Some(binding.clone());
                    longer = items.next().is_some_and(|(next, _)| next.starts_with(seq));
                } else {
                    longer = key.starts_with(seq);
                }
            }
        }
        let defaults = match seq {
            [byte @ 0..=127] => Some(FIRST_KEY[self.map as usize][*byte as usize]),
            [0x1b, byte @ 0..=127] => Some(ESC_KEY[self.map as usize][*byte as usize]),
            [0x1b, b'[', byte @ 0..=127] => Some(CSI_KEY[self.map as usize][*byte as usize]),
            _ => None,
        };
        if let Some((default, prefix)) = defaults {
            return (
                exact.or_else(|| default.map(Binding::Edit)),
                longer || prefix,
            );
        }
        for &(action, _, keys) in ACTIONS {
            for &key in self.map.defaults(action, keys) {
                if key.starts_with(seq) {
                    if key.len() == seq.len() {
                        exact.get_or_insert(Binding::Edit(action));
                    } else {
                        longer = true;
                    }
                }
            }
        }
        (exact, longer)
    }
    fn keys_for(&self, action: Action, defaults: &'static [&'static [u8]]) -> Vec<Vec<u8>> {
        let mut result: Vec<Vec<u8>> = self
            .map
            .defaults(action, defaults)
            .iter()
            .map(|k| k.to_vec())
            .collect();
        if action == Action::Insert && self.map != Keymap::Command {
            result.extend((32..127).map(|c| vec![c]));
        }
        if let Some(map) = self.keys[self.map as usize].as_deref() {
            result.retain(|k| !map.sequences.contains_key(k));
            result.extend(
                map.sequences
                    .iter()
                    .filter(|&(_k, v)| matches!(v, Binding::Edit(a) if *a==action))
                    .map(|(k, _v)| k.clone()),
            );
            result.sort_unstable();
        }
        result
    }
}

fn quoted_end(s: &str) -> Option<usize> {
    s.starts_with('"').then(|| closing_quote(s)).flatten()
}

fn closing_quote(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    let quote = *bytes.first()?;
    memchr::memchr_iter(quote, &bytes[1..])
        .map(|i| i + 1)
        .find(|&i| bytes[..i].iter().rev().take_while(|&&b| b == b'\\').count() % 2 == 0)
}
fn decode(s: &str) -> Result<Vec<u8>, String> {
    let s = if let Some(end) = quoted_end(s) {
        &s[1..end]
    } else {
        s
    };
    decode_bytes(s)
}

fn decode_bytes(s: &str) -> Result<Vec<u8>, String> {
    let mut input = s.bytes().peekable();
    let mut out = Vec::new();
    while let Some(mut c) = input.next() {
        if c == b'\\' {
            c = input.next().ok_or("incomplete key escape")?;
            let mut control = false;
            let mut escaped = true;
            while matches!(c, b'M' | b'm' | b'C' | b'c') && input.next_if_eq(&b'-').is_some() {
                if c.eq_ignore_ascii_case(&b'M') {
                    out.push(27);
                } else {
                    control = true;
                }
                c = input.next().ok_or("incomplete key escape")?;
                if c == b'\\' {
                    c = input.next().ok_or("incomplete key escape")?;
                } else {
                    escaped = false;
                    break;
                }
            }
            c = if control {
                if c == b'?' { 127 } else { c & 31 }
            } else if !escaped {
                c
            } else {
                match c {
                    b'e' | b'E' => 27,
                    b'n' => 10,
                    b'r' => 13,
                    b't' => 9,
                    b'a' => 7,
                    b'b' => 8,
                    b'd' => 127,
                    b'f' => 12,
                    b'v' => 11,
                    b'x' | b'0'..=b'7' => {
                        let hex = c == b'x';
                        let radix = if hex { 16 } else { 8 };
                        let mut n = if hex { 0 } else { c - b'0' };
                        for _ in 0..2 {
                            let Some(d) = input.peek().and_then(|&b| (b as char).to_digit(radix))
                            else {
                                break;
                            };
                            input.next();
                            n = n.wrapping_mul(radix as u8).wrapping_add(d as u8);
                        }
                        n
                    }
                    _ => c,
                }
            }
        }
        out.push(c);
    }
    Ok(out)
}
fn encode(seq: &[u8], meta: bool) -> String {
    if meta
        && let Some(rest) = seq.strip_prefix(&[27])
        && !rest.is_empty()
    {
        let encoded = encode(rest, false);
        return format!("\"\\M-{}", &encoded[1..]);
    }
    let mut s = String::from("\"");
    for &c in seq {
        match c {
            27 => s.push_str("\\e"),
            0..=31 | 127 => {
                s.push_str("\\C-");
                if c == 28 {
                    s.push('\\');
                }
                s.push(if c == 127 {
                    '?'
                } else if c == 0 {
                    '@'
                } else if c >= 28 {
                    (c + 64) as char
                } else {
                    (c + 96) as char
                });
            }
            b'\\' | b'"' => {
                s.push('\\');
                s.push(c as char);
            }
            32..=126 => s.push(c as char),
            _ => s.push_str(&format!("\\{c:03o}")),
        }
    }
    s.push('"');
    s
}

fn named_key(name: &str) -> Result<Vec<u8>, String> {
    let mut name = name;
    let mut control = false;
    let mut meta = false;
    while let Some((prefix, rest)) = name.split_once('-') {
        match prefix.to_ascii_lowercase().as_str() {
            "control" | "ctrl" | "c" => control = true,
            "meta" | "m" => meta = true,
            _ => break,
        }
        name = rest;
    }
    let byte = match name.to_ascii_lowercase().as_str() {
        "tab" => b'\t',
        "space" | "spc" => b' ',
        "newline" | "lfd" => b'\n',
        "return" | "ret" => b'\r',
        "escape" | "esc" => 27,
        "rubout" | "del" => 127,
        "backspace" => 8,
        _ if name.len() == 1 => name.as_bytes()[0],
        _ => return Err(format!("unknown key name: {name}")),
    };
    let byte = if control {
        if byte == b'?' { 127 } else { byte & 31 }
    } else {
        byte
    };
    Ok(if meta { vec![27, byte] } else { vec![byte] })
}

// Preserve explicitly configured GNU Readline presentation options so inputrc
// files round-trip even where Tonari uses its own terminal renderer.
fn readline_setting(name: &str) -> bool {
    matches!(
        name,
        "bind-tty-special-chars"
            | "byte-oriented"
            | "colored-completion-prefix"
            | "convert-meta"
            | "echo-control-characters"
            | "enable-active-region"
            | "enable-keypad"
            | "enable-meta-key"
            | "expand-tilde"
            | "force-meta-prefix"
            | "history-preserve-point"
            | "horizontal-scroll-mode"
            | "input-meta"
            | "mark-modified-lines"
            | "menu-complete-display-prefix"
            | "meta-flag"
            | "output-meta"
            | "page-completions"
            | "prefer-visible-bell"
            | "print-completions-horizontally"
            | "revert-all-at-newline"
            | "search-ignore-case"
            | "show-all-if-ambiguous"
            | "show-all-if-unmodified"
            | "show-mode-in-prompt"
            | "bell-style"
            | "completion-display-width"
            | "completion-prefix-display-length"
            | "completion-query-items"
            | "emacs-mode-string"
            | "history-size"
            | "vi-cmd-mode-string"
            | "vi-ins-mode-string"
            | "isearch-terminators"
    )
}

// Inputrc and bind -v expose the same booleans, including the two with
// inverted internal storage. Keep parsing and listing in the same table.
macro_rules! boolean_settings {
    ($($name:literal => $field:ident, $inverted:literal);+ $(;)?) => {
        impl Bindings {
            fn set_boolean(&mut self, name: &str, value: bool) -> bool {
                match name {
                    $($name => self.$field = value ^ $inverted,)+
                    _ => return false,
                }
                true
            }

            fn booleans(&self) -> impl Iterator<Item = (&'static str, bool)> {
                [$(($name, self.$field ^ $inverted)),+].into_iter()
            }
        }
    }
}
boolean_settings! {
    "completion-ignore-case" => ignore_case, false;
    "completion-map-case" => map_case, false;
    "skip-completed-text" => duplicate_suffix, true;
    "match-hidden-files" => hide_dotfiles, true;
    "mark-directories" => unmarked_dirs, true;
    "mark-symlinked-directories" => mark_symlinked_dirs, false;
    "visible-stats" => hide_stats, true;
    "colored-stats" => no_colored_stats, true;
    "disable-completion" => disable_completion, false;
    "blink-matching-paren" => blink_matching_paren, false;
}

fn strip_directive<'a>(line: &'a str, keyword: &str) -> Option<&'a str> {
    let rest = line.strip_prefix(keyword)?;
    rest.strip_prefix([' ', '\t'])
}

fn configure(bindings: &mut Bindings, spec: &str, shell: bool) -> Result<(), String> {
    let spec = spec.trim();
    if !shell && let Some(set) = strip_directive(spec, "set") {
        let set = set.trim();
        let (name, value) = set.split_once(char::is_whitespace).unwrap_or((set, ""));
        let value = value.trim();
        let on = || value.is_empty() || value == "1" || value.eq_ignore_ascii_case("on");
        if bindings.set_boolean(name, on()) {
            return Ok(());
        }
        match name {
            "comment-begin" => {
                bindings.comment_begin = Some(if let Some(end) = quoted_end(value) {
                    value[1..end].into()
                } else {
                    value.into()
                })
            }
            "enable-bracketed-paste" => bindings.bracketed_paste = Some(on()),
            "keyseq-timeout" => {
                let value = value
                    .trim_start()
                    .strip_prefix('+')
                    .unwrap_or(value.trim_start());
                let digits = value.bytes().take_while(u8::is_ascii_digit).count();
                bindings.timeout = Some(if digits == 0 {
                    0
                } else {
                    value[..digits].parse().unwrap_or(i32::MAX)
                });
            }
            "keymap" => bindings.map = Keymap::parse(value)?,
            "editing-mode" if matches!(value, "emacs" | "vi") => {
                bindings.prefer_vi = Some(value == "vi");
                bindings.map = if value == "vi" {
                    Keymap::Insert
                } else {
                    Keymap::Emacs
                };
            }
            _ if readline_setting(name) => {
                Rc::make_mut(bindings.other_settings.get_or_insert_with(Default::default))
                    .insert(name.into(), value.into());
            }
            _ => {
                diagnostic!("bind: {name}: unknown readline variable or value");
            }
        }
        return Ok(());
    }
    let (key, value, translate) = if let Some(end) = quoted_end(spec) {
        let tail = &spec[end + 1..];
        // bind -X uses whitespace and a Readline-escaped string. A colon
        // introduces a literal shell command, including all interior escapes.
        let translate = shell && tail.starts_with(char::is_whitespace);
        let value = if translate {
            tail
        } else {
            tail.trim_start().strip_prefix(':').ok_or("expected ':'")?
        };
        (decode_bytes(&spec[1..end])?, value, translate)
    } else {
        let (name, value) = spec.split_once(':').ok_or("expected ':'")?;
        (named_key(name.trim())?, value, false)
    };
    if key.is_empty() {
        return Err("empty key sequence".into());
    }
    let value = value.trim_start();
    let binding = if shell {
        let command: Rc<str> = if translate {
            let end = quoted_end(value).ok_or("expected double-quoted command")?;
            let mut bytes = decode_bytes(&value[1..end])?;
            // Readline stores translated shell commands as C strings.
            if let Some(nul) = memchr::memchr(0, &bytes) {
                bytes.truncate(nul);
            }
            String::from_utf8(bytes)
                .map_err(|_| "command is not UTF-8")?
                .into()
        } else if value.starts_with(['"', '\'']) {
            let end = closing_quote(value).ok_or("missing closing quote")?;
            value[1..end].into()
        } else {
            value.into()
        };
        Binding::Shell(command)
    } else if value.starts_with('"') {
        Binding::Macro(decode(value)?.into())
    } else {
        let name = value.split_whitespace().next().unwrap_or("");
        let Some(action) = action_named(name) else {
            diagnostic!("bind: {name}: unknown readline function");
            return Ok(());
        };
        Binding::Edit(action)
    };
    bindings.set(key, binding);
    Ok(())
}
fn load_file(
    session: &mut Session,
    path: &Path,
    ancestors: &mut Vec<(u64, u64)>,
    explicit: bool,
) -> Result<(), String> {
    if ancestors.len() > 16 {
        return Err("inputrc include nesting limit".into());
    }
    let read_error = |e| {
        format!(
            "{}: cannot read: {}",
            path.display(),
            crate::builtins::os_message(&e)
        )
    };
    // A descriptor explicitly supplied to bind -f may be a live writer's pipe.
    // Keep automatic configuration and named FIFOs nonblocking.
    let descriptor = explicit
        && path.to_str().is_some_and(|name| {
            matches!(name, "/dev/stdin" | "/dev/stdout" | "/dev/stderr")
                || crate::execute::path_fd(name).is_some()
        });
    let file = std::fs::OpenOptions::new()
        .read(true)
        .custom_flags(if descriptor { 0 } else { libc::O_NONBLOCK })
        .open(path)
        .map_err(read_error)?;
    let meta = file.metadata().map_err(read_error)?;
    let pipe = descriptor && meta.file_type().is_fifo();
    if !meta.is_file() && !pipe {
        // Readline reads at most st_size bytes. /dev/null is a common empty inputrc.
        if meta.file_type().is_char_device() && meta.len() == 0 {
            return Ok(());
        }
        return Err(format!(
            "{}: expected a regular inputrc file",
            path.display()
        ));
    }
    let identity = (meta.dev(), meta.ino());
    if ancestors.contains(&identity) {
        return Err("recursive inputrc include".into());
    }
    let mut text = String::new();
    file.take(if pipe { u64::MAX } else { meta.len() })
        .read_to_string(&mut text)
        .map_err(read_error)?;
    ancestors.push(identity);
    let mut levels = Vec::new();
    let mut active = true;
    let mut error = None;
    for (i, line) in text.lines().map(str::trim).enumerate() {
        if let Some(cond) = strip_directive(line, "$if") {
            levels.push(active);
            let cond = cond.trim();
            let vi = session.bindings.prefer_vi.unwrap_or(session.vi);
            active &= matches!(cond, "Bash" | "bash" | "Tonari" | "tonari")
                || cond == if vi { "mode=vi" } else { "mode=emacs" }
                || cond.strip_prefix("term=").is_some_and(|t| {
                    session
                        .get("TERM")
                        .is_some_and(|v| v == t || v.split('-').next() == Some(t))
                });
        } else if line == "$endif" {
            active = levels.pop().unwrap_or(true);
        } else if line == "$else" {
            active = levels.last().copied().unwrap_or(true) && !active;
        } else if active && !line.is_empty() && !line.starts_with('#') {
            let result = if let Some(name) = strip_directive(line, "$include") {
                let name = name.trim();
                let file = if let Some(s) = name.strip_prefix("~/") {
                    let Some(home) = session.personal_home() else {
                        continue;
                    };
                    Path::new(home.as_ref()).join(s)
                } else {
                    path.parent().unwrap_or(Path::new(".")).join(name)
                };
                load_file(session, &file, ancestors, explicit)
            } else {
                configure(&mut session.bindings, line, false)
            };
            if let Err(message) = result {
                diagnostic!("{}:{}: {message}", path.display(), i + 1);
                error = Some(format!("{}: invalid inputrc", path.display()));
            }
        }
    }
    ancestors.pop();
    error.map_or(Ok(()), Err)
}
pub(crate) fn initialize(session: &mut Session) {
    if session.bindings.initialized {
        return;
    }
    session.bindings.initialized = true;
    session.bindings.hide_dotfiles = true;
    reload(session);
}

pub(super) fn reload(session: &mut Session) {
    let explicit = session.get("INPUTRC").filter(|v| !v.is_empty());
    let path = explicit
        .map(PathBuf::from)
        .or_else(|| {
            session
                .personal_home()
                .map(|p| Path::new(p.as_ref()).join(".inputrc"))
                .filter(|p| p.is_file())
        })
        .unwrap_or_else(|| PathBuf::from("/etc/inputrc"));
    let _ = load_file(session, &path, &mut Vec::new(), false);
    if let Some(vi) = session.bindings.prefer_vi.take() {
        session.vi = vi;
        session.emacs = !vi;
    }
}

#[inline(never)]
pub(crate) fn builtin(session: &mut Session, args: &[String]) -> u8 {
    if !session.interactive {
        stderr_line!(
            "{}: line {}: bind: warning: line editing not enabled",
            session.arg0,
            session.line()
        );
    }
    initialize(session);
    let old = session.bindings.map;
    let mut temporary_map = false;
    let result = run(session, args, &mut temporary_map);
    if temporary_map {
        session.bindings.map = old;
    }
    if let Some(vi) = session.bindings.prefer_vi.take() {
        session.vi = vi;
        session.emacs = !vi;
    }
    match result {
        Ok(status) => status,
        Err(e) => {
            stderr_line!("{}: line {}: bind: {e}", session.arg0, session.line());
            1
        }
    }
}
fn run(session: &mut Session, args: &[String], temporary_map: &mut bool) -> Result<u8, String> {
    let meta = matches!(
        session.character_locale(),
        crate::session::CharacterLocale::Ascii
    );
    let dumb = session.get("TERM").as_deref() == Some("dumb");
    let encode = |s: &[u8]| encode(s, meta);
    // Readline selects the keymap before acting on any dump or binding.
    const ORDER: &str = "mlpPsSvVfqurxX";
    const USAGE: &str = "bind: usage: bind [-lpsvPSVX] [-m keymap] [-f filename] [-q name] [-u name] [-r keyseq] [-x keyseq:shell-command] [keyseq:readline-function or readline-command]";
    let mut specs = args;
    let mut options = [None; ORDER.len()];
    while let Some(word) = crate::builtins::flags::next(&mut specs) {
        let mut flags = word[1..].chars();
        while let Some(flag) = flags.next() {
            let Some(index) = ORDER.find(flag) else {
                diagnostic!("bind: -{flag}: invalid option");
                stderr_line!("{USAGE}");
                return Ok(2);
            };
            if "mfqurx".contains(flag) {
                let Some(value) = crate::builtins::flags::value(flags.as_str(), &mut specs) else {
                    diagnostic!("bind: -{flag}: option requires an argument");
                    stderr_line!("{USAGE}");
                    return Ok(2);
                };
                options[index] = Some(value);
                break;
            }
            options[index] = Some("");
        }
    }
    let mut out = io::LineWriter::new(crate::builtins::StdoutFd(None));
    let ioerr = |e: io::Error| format!("write error: {}", crate::builtins::os_message(&e));
    let mut consumed = false;
    let mut status = 0;
    for (flag, value) in ORDER.chars().zip(options) {
        let Some(value) = value else { continue };
        match flag {
            'm' => {
                session.bindings.map = Keymap::parse(value)?;
                *temporary_map = true;
            }
            'l' => {
                for name in names() {
                    writeln!(out, "{name}").map_err(ioerr)?;
                }
            }
            'f' => load_file(session, Path::new(value), &mut Vec::new(), true)?,
            'x' => configure(&mut session.bindings, value, true)?,
            'r' => {
                session.bindings.unbind(decode(value)?);
                return Ok(0);
            }
            'q' | 'u' | 'p' | 'P' => {
                let target = matches!(flag, 'q' | 'u').then_some(value);
                let modern = session.shopt.compat > 52;
                let filtered = matches!(flag, 'p' | 'P') && modern && !specs.is_empty();
                consumed |= filtered;
                let all = (target.is_none() && !filtered)
                    .then(named_actions)
                    .into_iter()
                    .flatten()
                    .map(|(a, n, d)| (Some((a, d)), n));
                let requested = target
                    .into_iter()
                    .chain(
                        (if filtered { specs } else { &[] })
                            .iter()
                            .map(String::as_str),
                    )
                    .map(|name| {
                        let definition = action_named(name).map(|a| (a, ACTIONS[a as usize].2));
                        (definition, name)
                    });
                for (definition, name) in all.chain(requested) {
                    let Some((action, defaults)) = definition else {
                        if target.is_some() {
                            return Err(format!("`{name}': unknown function name"));
                        }
                        if flag == 'p' {
                            writeln!(out, "# {name} (not bound)").map_err(ioerr)?;
                        } else {
                            writeln!(out, "{name} is not bound to any keys").map_err(ioerr)?;
                        }
                        continue;
                    };
                    let mut keys = session.bindings.keys_for(action, defaults);
                    if dumb && action == Action::Delete {
                        keys.retain(|k| k != b"\x1b[3~");
                    }
                    if flag == 'u' {
                        for key in keys {
                            session.bindings.unbind(key);
                        }
                        continue;
                    }
                    if flag == 'p' {
                        if keys.is_empty() {
                            writeln!(out, "# {name} (not bound)").map_err(ioerr)?;
                        }
                        for k in keys {
                            writeln!(out, "{}: {name}", encode(&k)).map_err(ioerr)?;
                        }
                    } else if keys.is_empty() {
                        let punctuation = if flag == 'q' { "." } else { "" };
                        writeln!(out, "{name} is not bound to any keys{punctuation}")
                            .map_err(ioerr)?;
                        if flag == 'q' {
                            status = 1;
                        }
                    } else {
                        let mut names = String::new();
                        for key in keys.iter().take(5) {
                            if !names.is_empty() {
                                names.push_str(", ");
                            }
                            names.push_str(&encode(key));
                        }
                        writeln!(
                            out,
                            "{name} {} {names}{}",
                            if flag == 'P' {
                                "can be found on"
                            } else {
                                "can be invoked via"
                            },
                            if keys.len() > 5 { ", ..." } else { "." }
                        )
                        .map_err(ioerr)?;
                    }
                }
            }
            's' | 'S' | 'X' => {
                for (key, value) in session.bindings.keys[session.bindings.map as usize]
                    .iter()
                    .flat_map(|m| m.sequences.iter())
                {
                    match value {
                        Binding::Shell(v) if flag == 'X' => {
                            writeln!(out, "{} {}", encode(key), encode(v.as_bytes()))
                                .map_err(ioerr)?
                        }
                        Binding::Macro(v) if flag == 's' => {
                            writeln!(out, "{}: {}", encode(key), encode(v)).map_err(ioerr)?
                        }
                        Binding::Macro(v) if flag == 'S' => {
                            writeln!(out, "{} outputs {}", encode(key), encode(v)).map_err(ioerr)?
                        }
                        _ => {}
                    }
                }
            }
            'v' | 'V' => {
                let yes = |on| if on { "on" } else { "off" };
                let b = &session.bindings;
                for (name, value) in
                    b.booleans()
                        .map(|(name, value)| (name, yes(value).to_owned()))
                        .chain([
                            (
                                "comment-begin",
                                b.comment_begin.as_deref().unwrap_or("#").into(),
                            ),
                            (
                                "editing-mode",
                                if session.vi { "vi" } else { "emacs" }.into(),
                            ),
                            ("enable-bracketed-paste", yes(b.paste()).into()),
                            (
                                "keymap",
                                match b.map {
                                    Keymap::Emacs => "emacs",
                                    Keymap::Insert => "vi-insert",
                                    Keymap::Command => "vi-command",
                                }
                                .into(),
                            ),
                            ("keyseq-timeout", b.timeout().to_string()),
                        ])
                        .chain(b.other_settings.iter().flat_map(|settings| {
                            settings.iter().map(|(n, v)| (n.as_str(), v.clone()))
                        }))
                {
                    if flag == 'V' {
                        writeln!(out, "{name} is set to \u{60}{value}'")
                    } else {
                        writeln!(out, "set {name} {value}")
                    }
                    .map_err(ioerr)?;
                }
            }
            _ => unreachable!(),
        }
    }
    if !consumed {
        for spec in specs {
            if let Err(err) = configure(&mut session.bindings, spec, false) {
                diagnostic!("bind: {err}");
            }
        }
    }
    out.flush().map_err(ioerr)?;
    Ok(status)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn escape_prefix_table_matches_each_keymap() {
        for (prefix, table) in [
            (b"\x1b".as_slice(), &ESC_KEY),
            (b"\x1b[".as_slice(), &CSI_KEY),
        ] {
            for map in [Keymap::Emacs, Keymap::Insert, Keymap::Command] {
                for byte in 0..128_u8 {
                    let mut seq = prefix.to_vec();
                    seq.push(byte);
                    let mut expected = (None, false);
                    for &(action, _, keys) in ACTIONS {
                        for &binding in map.defaults(action, keys) {
                            if binding == seq {
                                expected.0.get_or_insert(action);
                            } else if binding.starts_with(&seq) {
                                expected.1 = true;
                            }
                        }
                    }
                    assert!(table[map as usize][byte as usize] == expected, "{seq:?}");
                }
            }
        }
    }

    #[test]
    fn custom_starts_follow_the_keymap_and_its_snapshot() {
        let mut bindings = Bindings::default();
        for first in [0, 63, 64, 127, 128, 191, 192, 255] {
            bindings.set(vec![first, b'x'], Binding::Removed);
        }
        let snapshot = bindings.clone();
        bindings.set(vec![b'q'], Binding::Edit(Action::Home));
        for byte in 0..=255 {
            let expected = matches!(byte, 0 | 63 | 64 | 127 | 128 | 191 | 192 | 255);
            assert_eq!(snapshot.custom_start(byte), expected);
            assert_eq!(bindings.custom_start(byte), expected || byte == b'q');
        }
        bindings.map = Keymap::Command;
        assert!(!bindings.custom_start(b'q'));
    }

    #[test]
    fn printed_meta_bindings_round_trip() {
        for c in 0..=127 {
            assert_eq!(decode(&encode(&[27, c], true)).unwrap(), [27, c]);
        }
    }
}

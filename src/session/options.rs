use super::{print_variable_value, set_value};
use std::io::{self, Write};

use super::Session;

#[derive(Clone)]
pub struct ShellOptions {
    pub compat: u8,
    pub autocd: bool,
    pub array_expand_once: bool,
    pub extquote: bool,
    pub gnu_errfmt: bool,
    pub globasciiranges: bool,
    pub cdable_vars: bool,
    pub cdspell: bool,
    pub dirspell: bool,
    pub direxpand: bool,
    pub complete_fullquote: bool,
    pub checkhash: bool,
    pub checkjobs: bool,
    pub mailwarn: bool,
    pub nocasematch: bool,
    pub noexpand_translation: bool,
    pub extdebug: bool,
    pub promptvars: bool,
    pub braceexpand: bool,
    pub lastpipe: bool,
    pub localvar_inherit: bool,
    pub localvar_unset: bool,
    pub inherit_errexit: bool,
    pub huponexit: bool,
    pub histappend: bool,
    pub cmdhist: bool,
    pub lithist: bool,
    pub histverify: bool,
    pub histreedit: bool,
    pub no_empty_cmd_completion: bool,
    pub nolog: bool,
    pub hostcomplete: bool,
    pub checkwinsize: bool,
    pub sourcepath: bool,
    pub bash_source_fullpath: bool,
    pub force_fignore: bool,
    pub interactive_comments: bool,
    pub shift_verbose: bool,
    pub execfail: bool,
    pub varredir_close: bool,
    pub xpg_echo: bool,
    pub expand_aliases: bool,
    pub progcomp: bool,
    pub progcomp_alias: bool,
    pub glob: crate::pattern::GlobOptions,
    pub patsub_replacement: bool,
    last_size: Option<(u16, u16)>,
}

impl Default for ShellOptions {
    fn default() -> Self {
        Self {
            compat: CURRENT_COMPAT,
            autocd: false,
            array_expand_once: false,
            extquote: true,
            gnu_errfmt: false,
            globasciiranges: true,
            cdable_vars: false,
            cdspell: false,
            dirspell: false,
            direxpand: false,
            complete_fullquote: true,
            checkhash: false,
            checkjobs: false,
            mailwarn: false,
            nocasematch: false,
            noexpand_translation: false,
            extdebug: false,
            promptvars: true,
            braceexpand: true,
            lastpipe: false,
            localvar_inherit: false,
            localvar_unset: false,
            inherit_errexit: false,
            huponexit: false,
            histappend: false,
            cmdhist: true,
            lithist: false,
            histverify: false,
            histreedit: false,
            no_empty_cmd_completion: false,
            nolog: false,
            hostcomplete: true,
            checkwinsize: true,
            sourcepath: true,
            bash_source_fullpath: false,
            force_fignore: true,
            interactive_comments: true,
            shift_verbose: false,
            execfail: false,
            varredir_close: false,
            xpg_echo: false,
            expand_aliases: false,
            progcomp: true,
            progcomp_alias: false,
            glob: Default::default(),
            patsub_replacement: true,
            last_size: None,
        }
    }
}

#[derive(Clone, Copy)]
struct OptionId {
    set: bool,
    index: u8,
}

const fn option_slice(blob: &'static str, offsets: &[u16], index: usize) -> &'static str {
    let start = offsets[index] as usize;
    let end = offsets[index + 1] as usize - 1;
    let bytes = blob.as_bytes();
    let (_, rest) = bytes.split_at(start);
    let (slice, _) = rest.split_at(end - start);
    match std::str::from_utf8(slice) {
        Ok(s) => s,
        Err(_) => unreachable!(),
    }
}

const fn compute_offsets<const N: usize, const M: usize>(blob: &str) -> [u16; M] {
    assert!(M == N + 1);
    let bytes = blob.as_bytes();
    let mut offsets = [0u16; M];
    let mut idx = 0;
    let mut pos = 0;
    while pos < bytes.len() {
        if bytes[pos] == 0 {
            idx += 1;
            offsets[idx] = (pos + 1) as u16;
        }
        pos += 1;
    }
    assert!(idx == N);
    offsets
}

const CURRENT_COMPAT: u8 = 53;

// Derive both the lookup table and the direct snapshot reads from the same
// order. Function return only visits hooks for bits which actually changed.
macro_rules! set_options {
    ($( $name:literal $( ( $short:literal ) )? => $($field:ident).+ ),+ $(,)?) => {
        const SET_COUNT: usize = 0 $(+ { let _ = $name; 1 })+;
        const _: () = assert!(SET_COUNT <= 31);
        const SET_NAMES: &str = concat!($($name, "\0"),+);
        const SET_OFFSETS: [u16; SET_COUNT + 1] = compute_offsets::<SET_COUNT, { SET_COUNT + 1 }>(SET_NAMES);

        fn read_set_option(s: &Session, index: u8) -> bool {
            let mut i = 0u8;
            $(
                if index == i { return s.$($field).+; }
                i += 1;
            )+
            let _ = i;
            unreachable!()
        }

        fn write_set_option(s: &mut Session, index: u8) -> &mut bool {
            let mut i = 0u8;
            $(
                if index == i { return &mut s.$($field).+; }
                i += 1;
            )+
            let _ = i;
            unreachable!()
        }

        impl Session {
            pub(crate) fn short_option_name(flag: char) -> Option<&'static str> {
                match flag {
                    $( $( $short => Some($name), )? )+
                    _ => None,
                }
            }
            fn short_enabled(&self, flag: char) -> bool {
                $( set_options!(@read self, flag, $($field).+ $(, $short)?); )+
                match flag {
                    'i' => self.interactive || self.interactive_invocation,
                    'c' => self.command_string_option || self.command_string,
                    's' => self.stdin_script,
                    _ => false,
                }
            }
        }
        fn set_short_option(s: &mut Session, flag: char, enabled: bool) -> bool {
            $( set_options!(@apply s, flag, enabled, $($field).+ $(, $short)?); )+
            false
        }
        fn set_bits(s: &Session) -> u32 {
            let mut bits = 0;
            for (i, enabled) in [$(s.$($field).+),+].into_iter().enumerate() {
                bits |= u32::from(enabled) << i;
            }
            bits
        }
    };
    (@read $s:ident, $flag:ident, $($field:ident).+, $short:literal) => {
        if $flag == $short { return $s.$($field).+; }
    };
    (@read $s:ident, $flag:ident, $($field:ident).+) => {};
    (@apply $s:ident, $flag:ident, $enabled:ident, $($field:ident).+, $short:literal) => {
        if $flag == $short { $s.$($field).+ = $enabled; return true; }
    };
    (@apply $s:ident, $flag:ident, $enabled:ident, $($field:ident).+) => {};
}

macro_rules! shopt_options {
    ($( $kind:ident($name:literal $(, $($arg:tt)+)?) ),+ $(,)?) => {
        const SHOPT_COUNT: usize = 0 $(+ { let _ = $name; 1 })+;
        const SHOPT_NAMES: &str = concat!($($name, "\0"),+);
        const SHOPT_OFFSETS: [u16; SHOPT_COUNT + 1] = compute_offsets::<SHOPT_COUNT, { SHOPT_COUNT + 1 }>(SHOPT_NAMES);

        fn read_shopt_option(s: &Session, index: u8) -> bool {
            let mut i = 0u8;
            $(
                if index == i { return shopt_options!(@read s, $kind $(, $($arg)+)?); }
                i += 1;
            )+
            let _ = i;
            unreachable!()
        }

        fn write_shopt_option(s: &mut Session, index: u8) -> Option<&mut bool> {
            let mut i = 0u8;
            $(
                if index == i { return shopt_options!(@write s, $kind $(, $($arg)+)?); }
                i += 1;
            )+
            let _ = i;
            unreachable!()
        }

        fn shopt_compat_level(index: u8) -> Option<u8> {
            let mut i = 0u8;
            $(
                if index == i { return shopt_options!(@compat $kind $(, $($arg)+)?); }
                i += 1;
            )+
            let _ = i;
            None
        }
    };
    (@read $s:ident, field, $($field:ident).+) => { $s.$($field).+ };
    (@read $s:ident, compat, $level:literal) => { $s.shopt.compat == $level };
    (@read $s:ident, readonly, $expr:expr) => { ($expr)($s) };
    (@write $s:ident, field, $($field:ident).+) => { Some(&mut $s.$($field).+) };
    (@write $s:ident, compat, $level:literal) => { None };
    (@write $s:ident, readonly, $expr:expr) => { None };
    (@compat field, $($field:ident).+) => { None };
    (@compat compat, $level:literal) => { Some($level) };
    (@compat readonly, $expr:expr) => { None };
}

impl OptionId {
    fn name(self) -> &'static str {
        if self.set {
            option_slice(SET_NAMES, &SET_OFFSETS, self.index as usize)
        } else {
            option_slice(SHOPT_NAMES, &SHOPT_OFFSETS, self.index as usize)
        }
    }
    fn read(self, s: &Session) -> bool {
        if self.set {
            read_set_option(s, self.index)
        } else {
            read_shopt_option(s, self.index)
        }
    }
    fn write(self, s: &mut Session) -> Option<&mut bool> {
        if self.set {
            Some(write_set_option(s, self.index))
        } else {
            write_shopt_option(s, self.index)
        }
    }
    fn compat(self) -> Option<u8> {
        if self.set {
            None
        } else {
            shopt_compat_level(self.index)
        }
    }
}
set_options! {
    "allexport" ('a') => allexport,
    "braceexpand" ('B') => shopt.braceexpand,
    "emacs" => emacs,
    "errexit" ('e') => errexit,
    "errtrace" ('E') => errtrace,
    "functrace" ('T') => functrace,
    "hashall" ('h') => hashes.enabled,
    "histexpand" ('H') => histexpand,
    "history" => history_enabled,
    "ignoreeof" => ignoreeof,
    "interactive-comments" => shopt.interactive_comments,
    "keyword" ('k') => keyword,
    "monitor" ('m') => jobs.monitor,
    "noclobber" ('C') => noclobber,
    "noexec" ('n') => noexec,
    "noglob" ('f') => noglob,
    "nolog" => shopt.nolog,
    "notify" ('b') => jobs.notify,
    "nounset" ('u') => nounset,
    "onecmd" ('t') => onecmd,
    "physical" ('P') => physical,
    "pipefail" => pipefail,
    "posix" => posix,
    "privileged" ('p') => privileged,
    "verbose" ('v') => verbose,
    "vi" => vi,
    "xtrace" ('x') => xtrace,
}
shopt_options! {
    field("array_expand_once", shopt.array_expand_once),
    field("assoc_expand_once", shopt.array_expand_once),
    field("autocd", shopt.autocd),
    field("bash_source_fullpath", shopt.bash_source_fullpath),
    field("cdable_vars", shopt.cdable_vars),
    field("cdspell", shopt.cdspell),
    field("checkhash", shopt.checkhash),
    field("checkjobs", shopt.checkjobs),
    field("checkwinsize", shopt.checkwinsize),
    field("cmdhist", shopt.cmdhist),
    compat("compat31", 31),
    compat("compat32", 32),
    compat("compat40", 40),
    compat("compat41", 41),
    compat("compat42", 42),
    compat("compat43", 43),
    compat("compat44", 44),
    field("complete_fullquote", shopt.complete_fullquote),
    field("direxpand", shopt.direxpand),
    field("dirspell", shopt.dirspell),
    field("dotglob", shopt.glob.dotglob),
    field("execfail", shopt.execfail),
    field("expand_aliases", shopt.expand_aliases),
    field("extdebug", shopt.extdebug),
    field("extglob", shopt.glob.extglob),
    field("extquote", shopt.extquote),
    field("failglob", shopt.glob.failglob),
    field("force_fignore", shopt.force_fignore),
    field("globasciiranges", shopt.globasciiranges),
    field("globskipdots", shopt.glob.globskipdots),
    field("globstar", shopt.glob.globstar),
    field("gnu_errfmt", shopt.gnu_errfmt),
    field("histappend", shopt.histappend),
    field("histreedit", shopt.histreedit),
    field("histverify", shopt.histverify),
    field("hostcomplete", shopt.hostcomplete),
    field("huponexit", shopt.huponexit),
    field("inherit_errexit", shopt.inherit_errexit),
    field("interactive_comments", shopt.interactive_comments),
    field("lastpipe", shopt.lastpipe),
    field("lithist", shopt.lithist),
    field("localvar_inherit", shopt.localvar_inherit),
    field("localvar_unset", shopt.localvar_unset),
    readonly("login_shell", |s: &Session| s.login),
    field("mailwarn", shopt.mailwarn),
    field("no_empty_cmd_completion", shopt.no_empty_cmd_completion),
    field("nocaseglob", shopt.glob.nocaseglob),
    field("nocasematch", shopt.nocasematch),
    field("noexpand_translation", shopt.noexpand_translation),
    field("nullglob", shopt.glob.nullglob),
    field("patsub_replacement", shopt.patsub_replacement),
    field("progcomp", shopt.progcomp),
    field("progcomp_alias", shopt.progcomp_alias),
    field("promptvars", shopt.promptvars),
    readonly("restricted_shell", |_: &Session| false),
    field("shift_verbose", shopt.shift_verbose),
    field("sourcepath", shopt.sourcepath),
    field("varredir_close", shopt.varredir_close),
    field("xpg_echo", shopt.xpg_echo),
}
fn write_option_line(
    out: &mut dyn Write,
    name: &str,
    value: bool,
    reusable: bool,
    width: usize,
) -> io::Result<()> {
    if reusable {
        writeln!(out, "set {}o {name}", if value { '-' } else { '+' })
    } else {
        writeln!(out, "{name:width$}\t{}", if value { "on" } else { "off" })
    }
}

impl Session {
    pub(super) fn apply_compat(&mut self, value: &str) {
        self.shopt.compat = if value.is_empty() {
            CURRENT_COMPAT
        } else {
            let digits = match value.as_bytes() {
                [a, b] | [a, b'.', b] if a.is_ascii_digit() && b.is_ascii_digit() => {
                    (a - b'0') * 10 + b - b'0'
                }
                _ => 0,
            };
            if (31..=CURRENT_COMPAT).contains(&digits) {
                digits
            } else {
                diagnostic!("BASH_COMPAT: {value}: compatibility value out of range");
                CURRENT_COMPAT
            }
        };
    }

    // Only the seven registered shopt names are accepted; numeric levels also
    // exist for releases without a corresponding option.
    fn toggle_compat(&mut self, level: u8, enable: bool) {
        if enable {
            self.assign("BASH_COMPAT", itoa::Buffer::new().format(level));
        } else {
            let active = self.shopt.compat;
            self.assign(
                "BASH_COMPAT",
                &if level == active {
                    CURRENT_COMPAT
                } else {
                    active
                }
                .to_string(),
            );
        }
    }

    pub fn set_posix(&mut self, enabled: bool) {
        let name = "POSIXLY_CORRECT";
        let bound = self
            .reference_name(name)
            .is_ok_and(|target| self.array_parameter(&target))
            || self.get(name).is_some();
        if enabled && !bound {
            self.assign("POSIXLY_CORRECT", "y");
        } else if !enabled && bound {
            self.unset_variable("POSIXLY_CORRECT");
        }
        self.apply_posix_mode(enabled);
    }

    pub(crate) fn apply_posix_mode(&mut self, enabled: bool) {
        if !self.interactive {
            crate::traps::shell_quit_mode(enabled);
        }

        self.posix = enabled;
        self.shopt.shift_verbose = enabled;
        self.jobs.quiet = self.substitution_shell || enabled && !self.interactive;
        self.jobs.posix_interactive = enabled && self.interactive;
        self.shopt.expand_aliases = enabled || self.interactive;
        if enabled {
            self.shopt.interactive_comments = true;
            self.shopt.inherit_errexit = true;
            self.shopt.sourcepath = true;
        }
    }

    pub(crate) fn exit_on_error(&self) -> bool {
        self.errexit && !self.startup_errexit_suspended
    }

    pub(super) fn option_changed(&mut self, name: &str, enabled: bool) {
        use crate::editor::bindings::Keymap;
        if name == "errexit" {
            self.startup_errexit_suspended = false;
        }
        if name == "noexec" && self.interactive {
            self.noexec = false;
        }
        if name == "monitor" {
            self.jobs.inherited_monitor = false;
        }
        if name == "monitor" && enabled {
            self.jobs.init(self.interactive);
        }
        if name == "history" && enabled && !self.interactive && self.history_lines().is_empty() {
            crate::history::load_script_history(self);
        }
        if name == "histexpand" {
            self.command_history_expansion = enabled;
        }
        if name == "posix" {
            self.set_posix(enabled);
        }
        if name == "ignoreeof" {
            self.unset_variable("ignoreeof");
            if enabled {
                self.assign("IGNOREEOF", "10");
            } else {
                self.unset_variable("IGNOREEOF");
            }
        }
        if enabled && name == "emacs" {
            self.vi = false;
            self.bindings.map = Keymap::Emacs;
        }
        if enabled && name == "vi" {
            self.emacs = false;
            self.bindings.map = Keymap::Insert;
        }
    }
    pub(crate) fn set_eof_variable(&mut self, value: Option<&str>) {
        self.ignoreeof = value.is_some();
        let Some(text) = value else { return };
        self.ignoreeof_limit = Some(text)
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse().ok())
            .unwrap_or(10);
    }

    pub(crate) fn read_comments(&self) -> bool {
        !self.interactive || self.source_depth != 0 || self.shopt.interactive_comments
    }

    pub fn refresh_terminal_size(&mut self) -> Option<(u16, u16)> {
        if !self.interactive || !self.shopt.checkwinsize {
            return None;
        }
        let (rows, columns) = [libc::STDERR_FILENO, libc::STDIN_FILENO]
            .into_iter()
            .find_map(crate::interactive::terminal_size)?;
        if rows > 0 && columns > 0 && self.shopt.last_size != Some((rows, columns)) {
            self.assign("LINES", &rows.to_string());
            self.assign("COLUMNS", &columns.to_string());
            self.shopt.last_size = Some((rows, columns));
        }
        Some((rows, columns))
    }

    fn option_count(set: bool) -> usize {
        if set { SET_COUNT } else { SHOPT_COUNT }
    }

    fn find_option(name: &str, set: bool) -> Option<OptionId> {
        let (mut lo, mut hi) = (0usize, Self::option_count(set));
        while lo < hi {
            let mid = lo + (hi - lo) / 2;
            let entry = OptionId {
                set,
                index: mid as u8,
            };
            match entry.name().cmp(name) {
                std::cmp::Ordering::Equal => return Some(entry),
                std::cmp::Ordering::Less => lo = mid + 1,
                std::cmp::Ordering::Greater => hi = mid,
            }
        }
        None
    }

    pub(super) fn save_local_options(&mut self) {
        if let Some(index) = self.declaration_scope("-")
            && self.locals[index].set_options.is_none()
        {
            self.locals[index].set_options = Some(set_bits(self));
        }
    }

    pub(super) fn restore_set_options(&mut self, bits: u32) {
        let mut changed = set_bits(self) ^ bits;
        while changed != 0 {
            let index = changed.trailing_zeros();
            changed &= changed - 1;
            let entry = OptionId {
                set: true,
                index: index as u8,
            };
            let enabled = bits & (1 << index) != 0;
            *write_set_option(self, entry.index) = enabled;
            self.option_changed(entry.name(), enabled);
        }
    }

    pub(crate) fn options(&self, set: bool) -> impl Iterator<Item = (&'static str, bool)> {
        (0..Self::option_count(set)).map(move |index| {
            let entry = OptionId {
                set,
                index: index as u8,
            };
            (entry.name(), entry.read(self))
        })
    }

    pub(crate) fn set_option_enabled(&self, name: &str) -> bool {
        Self::find_option(name, true).is_some_and(|entry| entry.read(self))
    }

    pub(super) fn option_list(&self, set: bool) -> String {
        let mut result = String::new();
        for (name, enabled) in self.options(set) {
            if enabled {
                if !result.is_empty() {
                    result.push(':');
                }
                result.push_str(name);
            }
        }
        result
    }

    pub fn inherit_options(&mut self, env: &crate::startup::Environment) {
        if let Some(value) = &env.compat {
            self.apply_compat(value);
        }

        for (variable, set, list) in [
            ("SHELLOPTS", true, &env.shellopts),
            ("BASHOPTS", false, &env.bashopts),
        ] {
            if let Some(list) = list {
                for name in list.split(':') {
                    if set && name == "posix" && self.posix {
                        continue;
                    }
                    if !set
                        && let Some(level) =
                            Self::find_option(name, false).and_then(OptionId::compat)
                    {
                        self.toggle_compat(level, true);
                    } else if let Some(value) = self.option_value(name, set) {
                        *value = true;
                        if set {
                            self.option_changed(name, true);
                        }
                    } else if set && !name.is_empty() {
                        diagnostic!("{name}: invalid option name");
                    }
                }
                let var = self.declared_variable(variable, false).unwrap();
                self.variables.insert(variable.into(), var);
            }
        }
    }

    pub(super) fn option_value(&mut self, name: &str, set: bool) -> Option<&mut bool> {
        Self::find_option(name, set).and_then(|entry| entry.write(self))
    }

    pub(crate) fn startup_shopt(&mut self, name: &str, enable: bool) -> u8 {
        let Some(entry) = Self::find_option(name, false) else {
            diagnostic!("shopt: {name}: unsupported option");
            return 1;
        };
        self.apply_shopt(entry, enable);
        0
    }

    fn apply_shopt(&mut self, entry: OptionId, enable: bool) {
        let name = entry.name();
        let set = entry.set;
        if let Some(level) = entry.compat() {
            self.toggle_compat(level, enable);
        } else if entry.write(self).is_some() {
            if name == "hostcomplete" && !set && !self.word_breaks_unset {
                let breaks = self.completion_breaks();
                if enable != breaks.contains('@') {
                    let adjusted = if enable {
                        format!("@{breaks}")
                    } else {
                        breaks.replace('@', "")
                    };
                    self.assign("COMP_WORDBREAKS", &adjusted);
                }
            }
            *entry.write(self).unwrap() = enable;
            if !set && name == "globasciiranges" {
                crate::pattern::sync_ranges(self);
            }
            if set {
                self.option_changed(name, enable);
            }
            if name == "extdebug" && !set {
                if enable {
                    self.debug_base
                        .get_or_init(|| self.positional.as_slice().to_vec());
                }
                self.errtrace = enable;
                self.functrace = enable;
            }
        }
    }

    pub fn shopt(&mut self, args: &[String]) -> u8 {
        let (mut enable, mut disable, mut reusable, mut quiet, mut set) =
            (false, false, false, false, false);
        let mut names = args;
        while let Some(option) = crate::builtins::flags::next(&mut names) {
            for c in option[1..].chars() {
                match c {
                    's' => enable = true,
                    'u' => disable = true,
                    'p' => reusable = true,
                    'q' => quiet = true,
                    'o' => set = true,
                    _ => {
                        diagnostic!("shopt: {option}: invalid option");
                        return 2;
                    }
                }
            }
        }
        if enable && disable {
            diagnostic!("shopt: cannot set and unset options simultaneously");
            return 1;
        }
        let mut status = 0;
        let mut out: Option<std::io::BufWriter<_>> = None;
        let all = names.is_empty();
        let listed = if all { Self::option_count(set) } else { 0 };
        let requested = names
            .iter()
            .map(|name| Self::find_option(name, set).ok_or(name));
        for entry in (0..listed)
            .map(|index| {
                Ok(OptionId {
                    set,
                    index: index as u8,
                })
            })
            .chain(requested)
        {
            let entry = match entry {
                Ok(entry) => entry,
                Err(name) => {
                    if out.as_mut().is_some_and(|w| w.flush().is_err()) {
                        return 1;
                    }
                    diagnostic!("shopt: {name}: unsupported option");
                    status = 1;
                    continue;
                }
            };
            let name = entry.name();
            if !all && (enable || disable) {
                self.apply_shopt(entry, enable);
                continue;
            }
            let value = entry.read(self);
            if !all && !value {
                status = 1;
            }
            if quiet || (enable && !value) || (disable && value) {
                continue;
            }
            let writer = out.get_or_insert_with(|| crate::builtins::listing_stdout("shopt"));
            let result = if reusable && !set {
                writeln!(writer, "shopt -{} {name}", if value { 's' } else { 'u' })
            } else {
                write_option_line(
                    writer,
                    name,
                    value,
                    reusable,
                    if set && all { 15 } else { 20 },
                )
            };
            if result.is_err() {
                return 1;
            }
        }
        out.map_or(Ok(()), |mut out| out.flush())
            .map_or(1, |()| status)
    }
}

impl Session {
    pub fn option_flags(&self) -> String {
        "abefhikmnptuvxBCEHPTcs"
            .chars()
            .filter(|&flag| self.short_enabled(flag))
            .collect()
    }

    pub(super) fn empty_array_listing(&self, name: &str) -> bool {
        match name {
            "BASH_ARGV" | "BASH_ARGC" => {
                self.function_depth == 0
                    && self.debug_base.get().is_none()
                    && self.debug_args.is_empty()
            }
            "BASH_ALIASES" => self
                .aliases
                .0
                .as_ref()
                .is_none_or(|aliases| aliases.is_empty()),
            "BASH_CMDS" => self.hashes.items().next().is_none(),
            "BASH_SOURCE" => self.source_names.is_empty(),
            "BASH_LINENO" => self.call_lines.is_empty(),
            "GROUPS" => !self.dynamic.groups_read.get(),
            "DIRSTACK" => !self.dynamic.stack_read.get(),
            _ => false,
        }
    }

    pub fn set(&mut self, words: &mut Vec<String>) -> u8 {
        let args = words.get(1..).unwrap_or_default();
        if args.is_empty() {
            let mut out = io::BufWriter::new(crate::builtins::StdoutFd(Some("set")));
            let locale = self.character_locale();
            self.listed_environment();
            for name in self.visible_names("", super::NameList::Declared) {
                let stored = self.variables.get(name);
                let snapshot;
                let empty_snapshot = stored.is_none() && self.empty_array_listing(name);
                let result = if name == "BASH_VERSINFO" && stored.is_none() {
                    // The executable version is immutable across shell scopes.
                    static VERSION: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
                    out.write_all(VERSION.get_or_init(|| {
                        let mut bytes = name.as_bytes().to_vec();
                        let version = self.declared_variable(name, false).unwrap();
                        print_variable_value(&mut bytes, &version, locale)
                            .expect("in-memory write");
                        bytes
                    }))
                } else if empty_snapshot {
                    writeln!(out, "{name}=()")
                } else if self.array_parameter(name) {
                    let var = if let Some(var) = stored.filter(|v| !v.dynamic) {
                        var
                    } else {
                        let Some(value) = self.declared_variable(name, false) else {
                            // PIPESTATUS has no declaration before the first command completes.
                            continue;
                        };
                        snapshot = value;
                        &snapshot
                    };
                    if !var.array_assigned
                        || name == "PIPESTATUS" && self.pipe_status.first.is_none()
                    {
                        continue;
                    }
                    write!(out, "{name}").and_then(|_| print_variable_value(&mut out, var, locale))
                } else {
                    let value = self.listed_scalar(name, stored);
                    let Some(value) = value else { continue };
                    writeln!(out, "{name}={}", set_value(&value, self.posix, locale))
                };
                if result.is_err() {
                    return 1;
                }
            }
            if !self.posix {
                for name in self.functions.names("") {
                    if self.print_function(&mut out, name, false).is_err() {
                        return 1;
                    }
                }
            }
            return out.flush().map_or(1, |()| 0);
        }
        let mut i = 0;
        // GNU set validates short flags before applying any. A bad name after
        // -o is diagnosed during application and preserves preceding changes.
        let has_option_name = |name: &String| !name.is_empty() && !name.starts_with(['-', '+']);
        let mut flags = args.iter().peekable();
        while let Some(opt) = flags.next() {
            let Some((prefix @ ("-" | "+"), rest)) = opt.split_at_checked(1) else {
                break;
            };
            if matches!(opt.as_str(), "--" | "-") {
                break;
            }
            for flag in rest.chars() {
                if flag == 'o' {
                    // In the validation pass Bash consumes an empty operand or
                    // a lone sign here, so a later invalid short flag still fails.
                    flags.next_if(|name| !name.starts_with(['-', '+']) || name.len() == 1);
                } else if Self::short_option_name(flag).is_none() {
                    diagnostic!("set: {prefix}{flag}: invalid option");
                    return 2;
                }
            }
        }
        let mut replace_positionals = false;
        while let Some(opt) = args.get(i) {
            if opt == "--" {
                i += 1;
                replace_positionals = true;
                break;
            }
            if opt == "+" {
                i += 1;
                continue;
            }
            if opt == "-" {
                self.xtrace = false;
                self.verbose = false;
                i += 1;
                break;
            }
            let Some(prefix) = opt.as_bytes().first() else {
                break;
            };
            if !matches!(prefix, b'-' | b'+') || opt.len() < 2 {
                break;
            }
            let enable = *prefix == b'-';
            i += 1;
            for flag in opt[1..].chars() {
                match flag {
                    'e' => {
                        self.errexit = enable;
                        self.startup_errexit_suspended = false;
                    }
                    'n' => self.noexec = enable && !self.interactive,
                    'H' => {
                        self.histexpand = enable;
                        self.command_history_expansion = enable;
                    }
                    'o' => {
                        let Some(name) = args.get(i).filter(|name| has_option_name(name)) else {
                            let mut out = io::BufWriter::with_capacity(
                                512,
                                crate::builtins::StdoutFd(Some("set")),
                            );
                            for (name, on) in self.options(true) {
                                let result = write_option_line(&mut out, name, on, !enable, 15);
                                if result.is_err() {
                                    return 1;
                                }
                            }
                            if out.flush().is_err() {
                                return 1;
                            }
                            continue;
                        };
                        i += 1;
                        if let Some(value) = self.option_value(name, true) {
                            *value = enable;
                            self.option_changed(name, enable);
                        } else {
                            diagnostic!("set: {name}: unsupported option");
                            return 2;
                        }
                    }
                    'm' => {
                        self.jobs.inherited_monitor = false;
                        self.jobs.monitor = enable;
                        self.option_changed("monitor", enable);
                    }
                    short if set_short_option(self, short, enable) => {}
                    _ => {
                        diagnostic!("set: {opt}: unsupported option");
                        return 2;
                    }
                }
            }
        }
        if i < args.len() || replace_positionals {
            // Skip the builtin and its options in the owned buffer, keeping the arguments in place.
            self.positional = super::Positional::owned(std::mem::take(words).into_iter());
            self.positional.advance(i + 1);
            self.source_set_args = true;
        }
        0
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn option_names_are_strictly_sorted() {
        for (set, count) in [(true, super::SET_COUNT), (false, super::SHOPT_COUNT)] {
            let names: Vec<_> = (0..count)
                .map(|i| {
                    (super::OptionId {
                        set,
                        index: i as u8,
                    })
                    .name()
                })
                .collect();
            assert!(names.windows(2).all(|pair| pair[0] < pair[1]));
        }
    }

    use super::Session;

    fn options(s: &str) -> Vec<String> {
        s.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn shopt_control_and_query_share_the_actual_shell_options() {
        let mut s = Session::default();
        assert_eq!(s.shopt(&options("-q sourcepath")), 0);
        assert_eq!(s.shopt(&options("-u sourcepath")), 0);
        assert!(!s.shopt.sourcepath);
        assert_eq!(s.shopt(&options("-q checkwinsize sourcepath")), 1);
        assert_eq!(s.shopt(&options("-so pipefail")), 0);
        assert!(s.pipefail);
    }
}

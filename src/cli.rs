use std::ffi::OsString;
use std::os::unix::ffi::OsStrExt;
use std::path::PathBuf;

pub enum Input {
    Command(String),
    File(PathBuf),
    Stdin,
}

pub enum OptionRequest {
    Shopt(bool, Option<String>),
    ListSet(bool),
}

#[derive(Default)]
pub struct StartupOptions {
    pub check: bool,
    pub privileged: bool,
    pub history: Option<bool>,
    pub vi: Option<bool>,
    pub emacs: Option<bool>,
    pub notify: bool,
    pub ignoreeof: Option<bool>,
    pub errexit: bool,
    pub verbose: bool,
    pub errtrace: bool,
    pub functrace: bool,
    pub nounset: bool,
    pub noglob: bool,
    pub noclobber: bool,
    pub hashall: bool,
    pub allexport: bool,
    pub onecmd: bool,
    pub xtrace: bool,
    pub histexpand: Option<bool>,
    pub monitor: Option<bool>,
    pub braceexpand: bool,
    pub pipefail: bool,
    pub physical: bool,
    pub keyword: bool,
    pub nolog: bool,
    pub requests: Vec<OptionRequest>,
    pub entered_posix: bool,
    pub history_init_export: Option<bool>,
    pub interactive_comments: Option<bool>,
    pub posix: Option<bool>,
}

impl StartupOptions {
    fn set(&mut self, name: &str, enabled: bool) -> Result<(), String> {
        match name {
            "privileged" => self.privileged = enabled,
            "history" => {
                if enabled && self.history_init_export.is_none() {
                    self.history_init_export = Some(self.allexport);
                }
                self.history = Some(enabled);
            }
            "vi" => {
                self.vi = Some(enabled);
                if enabled {
                    self.emacs = Some(false);
                }
            }
            "emacs" => {
                self.emacs = Some(enabled);
                if enabled {
                    self.vi = Some(false);
                }
            }
            "braceexpand" => self.braceexpand = enabled,
            "posix" => {
                self.entered_posix |= enabled;
                if enabled {
                    self.interactive_comments = Some(true);
                }
                self.posix = Some(enabled);
            }
            "physical" => self.physical = enabled,
            "nolog" => self.nolog = enabled,
            "keyword" => self.keyword = enabled,
            "interactive-comments" => self.interactive_comments = Some(enabled),
            "pipefail" => self.pipefail = enabled,
            "errexit" => self.errexit = enabled,
            "verbose" => self.verbose = enabled,
            "errtrace" => self.errtrace = enabled,
            "functrace" => self.functrace = enabled,
            "nounset" => self.nounset = enabled,
            "allexport" => self.allexport = enabled,
            "onecmd" => self.onecmd = enabled,
            "xtrace" => self.xtrace = enabled,
            "histexpand" => self.histexpand = Some(enabled),
            "monitor" => self.monitor = Some(enabled),
            "hashall" => self.hashall = enabled,
            "noclobber" => self.noclobber = enabled,
            "noexec" => self.check = enabled,
            "notify" => self.notify = enabled,
            "ignoreeof" => self.ignoreeof = Some(enabled),
            "noglob" => self.noglob = enabled,
            _ => return Err(format!("{name}: invalid option name")),
        }
        Ok(())
    }
}

pub struct Invocation {
    pub options: StartupOptions,
    pub input: Input,
    pub arg0: String,
    pub explicit_arg0: bool,
    pub stdin_flag: bool,
    pub positional: Vec<String>,
    pub interactive: bool,
    pub login: bool,
    pub as_sh: bool,
    pub as_su: bool,
    pub norc: bool,
    pub noprofile: bool,
    pub noediting: bool,
    pub rcfile: Option<PathBuf>,
    pub pretty: bool,
    pub debugger: bool,
}

pub enum Action {
    Run(Invocation),
    Help,
    Version,
}

fn utf8(value: OsString) -> Result<String, String> {
    value
        .into_string()
        .map_err(|_| "expected a UTF-8 argument".into())
}

pub fn parse(
    mut args: impl Iterator<Item = OsString>,
    terminal: impl FnOnce() -> bool,
) -> Result<Action, String> {
    let name = args.next().unwrap_or_else(|| "tonari".into());
    let mut login = name.as_bytes().starts_with(b"-");
    let basename = name
        .as_bytes()
        .rsplit(|b| *b == b'/')
        .next()
        .unwrap_or_default();
    let basename = if login {
        basename.strip_prefix(b"-").unwrap_or(basename)
    } else {
        basename
    };
    if basename == b"rbash" {
        return Err("restricted shell mode is unsupported".into());
    }
    let as_su = basename == b"su";
    let as_sh = basename == b"sh";
    let mut options = StartupOptions {
        hashall: true,
        braceexpand: true,
        ..Default::default()
    };
    let mut args = args.peekable();
    let mut interactive = false;
    let mut command = false;
    let mut stdin = false;
    let mut norc = false;
    let mut noprofile = false;
    let mut noediting = false;
    let mut rcfile = None;
    let mut pretty = false;
    let mut debugger = false;
    let mut long_options = true;
    let mut help = false;
    let mut version = false;
    while args
        .peek()
        .and_then(|a| a.to_str())
        .is_some_and(|s| s.starts_with(['-', '+']))
    {
        let option = args.next().unwrap();
        let arg = option.to_str().unwrap();
        let long = if long_options {
            arg.strip_prefix("--").or_else(|| arg.strip_prefix('-'))
        } else {
            None
        };
        match long {
            Some("help") => help = true,
            Some("version") => version = true,
            Some("pretty-print") => pretty = true,
            Some("debugger") => debugger = true,
            Some("verbose") => options.verbose = true,
            Some("posix") => options.posix = Some(true),
            Some("login") => login = true,
            Some("norc") => norc = true,
            Some("noediting") => noediting = true,
            Some("noprofile") => noprofile = true,
            Some("rcfile") | Some("init-file") => {
                rcfile = Some(PathBuf::from(args.next().ok_or_else(|| {
                    format!("{}: option requires an argument", long.unwrap())
                })?));
            }
            _ if matches!(arg, "-" | "--") => break,
            _ => {
                if help || version {
                    if arg.starts_with("--") {
                        return Err(format!("unsupported option: {arg}"));
                    }
                    break;
                }
                long_options = false;
                let enabled = arg.starts_with('-');
                for flag in arg[1..].chars() {
                    match flag {
                        'c' => command = true,
                        'i' => interactive = enabled,
                        'l' => login = true,
                        's' => stdin = true,
                        'O' => options.requests.push(OptionRequest::Shopt(
                            enabled,
                            args.next().map(utf8).transpose()?,
                        )),
                        'o' => {
                            if let Some(name) = args.next() {
                                options.set(&utf8(name)?, enabled)?;
                            } else {
                                options.requests.push(OptionRequest::ListSet(enabled));
                            }
                        }
                        c => {
                            let name = crate::Session::short_option_name(c)
                                .ok_or_else(|| format!("unsupported option: {arg}"))?;
                            options.set(name, enabled)?;
                        }
                    }
                }
            }
        }
    }
    if help {
        return Ok(Action::Help);
    }
    if version {
        return Ok(Action::Version);
    }
    let mut arg0 = utf8(name)?;
    let mut explicit_arg0 = false;
    let input = if command {
        let source = utf8(args.next().ok_or("-c requires a UTF-8 command string")?)?;
        if let Some(name) = args.next() {
            arg0 = utf8(name)?;
            explicit_arg0 = true;
        }
        Input::Command(source)
    } else if !stdin && args.peek().is_some() {
        let file = args.next().unwrap();
        arg0 = file.to_string_lossy().into_owned();
        explicit_arg0 = true;
        Input::File(file.into())
    } else {
        interactive = interactive || terminal();
        Input::Stdin
    };
    let positional = args.map(utf8).collect::<Result<_, _>>()?;
    Ok(Action::Run(Invocation {
        options,
        input,
        arg0,
        explicit_arg0,
        stdin_flag: stdin,
        positional,
        interactive,
        login,
        as_sh,
        as_su,
        norc,
        noprofile,
        noediting,
        rcfile,
        pretty,
        debugger,
    }))
}

# Round three interactive shell and startup review / 第3回 対話シェルと起動の監査

The comparison starts at `ee9287c`. The reference is native GNU Bash 5.3.20 on Apple arm64. All shell witnesses use temporary home directories. A custom Bash-format history file and Tonari’s default shared journal have separate persistence rules.

比較元は `ee9287c`、参照実装は Apple arm64 実機の GNU Bash 5.3.20。シェルの試験はすべて一時 HOME で実施する。明示した Bash 形式の履歴ファイルと Tonari の既定の共有ジャーナルでは保存の仕様が異なる。

## History persistence / 履歴の保存

Ordinary exits append the pending records. When the session itself has evicted unwritten entries, a non-histappend shell may replace the imported file. It compares the locked file’s device, inode and length first to preserve entries added by another writer. The regression starts two real shells before the first exits and checks their exact file order. It also checks a clear followed by more input and a session that exceeds its own capacity.

通常の終了処理は未保存分を追記する。このセッション自身の未保存行が上限で失われた場合だけ、histappend 無効時に置き換えが生じる。ロック後にデバイス、inode、長さを比較して他の書き手の追記を守る。回帰試験は実際の二つのシェルを使い、ファイル内の順序、履歴クリア後の追記、メモリ上限超過時の動作を確認する。

Empty and explicitly unset HISTSIZE allow unbounded history. Invalid assignments keep the prior effective limit. The ordinary initial setting is 500. The test checks 550 existing rows, a new command, and exit, plus bounded and invalid settings.

空文字または明示的に unset した HISTSIZE は無制限となり、不正な値では直前の有効な上限を維持する。最初の既定値は 500。既存 550 行、追加行、exit の保存と、数値・非数値の設定をテストする。

In a shell using the default shared journal, `history -c` and `history -d` make this shell’s edited memory list authoritative for recall. The append-only journal still contains commands already recorded, including commands from peers. A later shell can import those records. To export the edited list, use `history -w "$HOME/edited-history"` with an explicit destination. With a custom plain HISTFILE, explicit `history -w` writes the edited list there. For the private journal, `history -w` with no filename leaves previously persisted entries on disk.

既定ジャーナルを使うシェルで `history -c`、`history -d` を実行すると、そのシェルの呼び出し候補には編集後のメモリ一覧を使う。共有ファイルには保存済みの行と別シェルの行が残り、次のセッションで読み込まれうる。編集後の一覧は `history -w "$HOME/edited-history"` と書き出せる。明示した通常の HISTFILE に対する `history -w` は一覧を置き換える。私的ジャーナルへの引数なしの `history -w` には過去の行を消す効果はない。

## Dispositions / 判定

Fixed = 修正、partial = 一部修正、retained = 既存仕様、refuted = 所見と反する証拠あり、open = 対応未完了。Rows marked shared reference the owning subsystem’s changes. A source-only entry describes the observed control flow and does not claim a native measurement.

| Report IDs | Disposition | Evidence |
|---|---|---|
| R3-EDIT-01, R3-EDIT-21, R3-EDIT-31 | Fixed for word rubout | `EditorState::kill` searches the prefix ending at point. ASCII space and tab delimit a rubout. The result is bounded even when point lies within a combined grapheme. The remaining cursor units represent the UTF-8 buffer, Readline character offsets and terminal cells. |
| R3-HIST-01, R3-HIST-04 | Fixed | `expanded_path` restores a typed variable only when the common candidate still starts with its expanded parent. A directory name corrected by dirspell is quoted literally. An open quote before a tilde path now gets a physical home spelling. |
| R3-HIST-02, R3-HIST-03, R3-HIST-15 | Fixed | `finish_interactive`, `Entries::trim_to` and `history_size` implement the behaviors and witnesses above. |
| R3-HIST-05 | Partial | Normal exit appends without changing owner/group. Explicit atomic replacement still refuses a change of ownership when fchown fails. Silently replacing a differently owned file with the writer’s file would change who can access the history. |
| R3-HIST-06 | Fixed for current-shell recall, retained shared journal durability | See the two persistence rules above. The editor's search window, argument completion, picker and autosuggestion consult the edited view. |
| R3-EDIT-02, R3-EDIT-03, R3-EDIT-04, R3-EDIT-05, R3-EDIT-12, R3-EDIT-34 | Shared input audit | The source is `input::still_open`, `input::buffered_compound` and their parser entry points. stdin/source buffering and alias visibility require a common parser decision. |
| R3-EDIT-06, R3-EDIT-07 | Partial | While a vi command-mode search is active, printable input edits the query. The vi insertion map exposes Ctrl-R and Ctrl-T. Forward incremental search requires a separate forward search action. |
| R3-EDIT-08 | Fixed | The interactive syntax-error branch records rejected command text, making it available for correction. |
| R3-EDIT-09 | Shared job warning | The EOF path calls `defer_interactive_exit`; the job table compares the command counter with the previous warning. An intervening command and repeated EOF must be distinguished. |
| R3-EDIT-10, R3-EDIT-11, R3-EDIT-28 | Shared input audit | File descriptor offsets are handled at open/read time, invalid compound input at parser recovery, and diagnostic line numbering by the input driver. |
| R3-EDIT-13, R3-EDIT-15, R3-EDIT-16 | Partial | `vi-eof-maybe`, `vi-undo`, and `vi-put` now have their own bindings. Put leaves point on the last inserted character. Vertical recall still uses the ordinary recall action. |
| R3-EDIT-14, E-BUG-12 | Partial | The vi command table now binds p/P and existing kill/yank/transpose operations. Character seek/repeat, replacement, repeat-last-edit and multi-command undo require vi transaction state beyond the existing operator count. |
| R3-EDIT-17, R3-EDIT-18 | Fixed | `bind -X` emits a space between quoted operands. Shell binding return clamps READLINE_MARK in characters. |
| R3-EDIT-19, E-BUG-01 | Fixed | A grapheme wider than the entire row is drawn scalar by scalar. Subsequent printable ASCII sees a column within the row width. |
| R3-EDIT-20 | Fixed | Trusted prompt tabs advance to the next eight-column stop, including across rows. Input control characters continue to use a visible caret glyph. |
| R3-EDIT-22, R3-EDIT-23, R3-BOOT-08 | Fixed | Timed input emits the bell and auto-logout message. `startup::logout` emits exit or logout for an interactive top-level shell. |
| R3-EDIT-24 | Retained | `ReverseSearch` operates on matching entries, and Backspace recomputes the search for the shorter query. GNU Readline can revisit multiple positions in a single history event. |
| R3-EDIT-25, E-BUG-02 | Partial | The interactive loop drops queued complete paste lines after a parse error or interrupted execution. A terminal interrupt during receipt of a still-open bracketed paste is a separate path in `Keys::resume_paste`. |
| R3-EDIT-26 | Fixed | Inputrc resolution detects a canonical path already in the active include chain. Legitimate repeat includes after returning are permitted. |
| R3-EDIT-27 | Shared foreground jobs | Foreground child status and terminal echo are owned by the job wait path. |
| R3-EDIT-29 | Shared builtins | Builtin help must run before per-builtin operand evaluation. |
| R3-EDIT-30, E-PERF-01 | Open | `editor::line` permits an immediate suggestion, then an idle search. When the newest local command differs, the first pass cannot scan earlier history. A reusable result must remain ordered after shorten, delete, bind and peer changes. |
| R3-EDIT-32, R3-EDIT-33 | Retained | The editor read retry handles resize, caught traps and cancellation independently at interrupted operations. Picker and normal editing differ in accepted keys. No structural substitution was timed. |
| R3-HIST-07, E-BUG-06 | Fixed | Quick substitution uses the event modifier parser and expands later events. A history prefix can contain a hyphen. History comments after shell separators protect the remainder. GNU 5.3.20 itself expands some hyphenated prefixes incorrectly. |
| R3-HIST-08 | Fixed | `parser::completion_words` marks unquoted braces and ranges before expansion of a -W list. Quoted braces remain data. |
| R3-HIST-09 | Partial | History expansion materializes the initial private snapshot when a history marker requires events. Numbering without a history operation still depends on when the startup snapshot has been materialized. |
| R3-HIST-10, R3-HIST-11 | Fixed | The editing status reaches the completion function, command and word-list expansion. Callback argument 2 omits a leading open quote while COMP_WORDS retains the source spelling. |
| R3-HIST-12 | Open | `expand_markers` tracks nested dollar-parenthesis quote state. Backtick commands require separate nested quote handling. |
| R3-HIST-13 | Fixed | GNU bashline.c includes a fully typed directory name among command words. With no command match, interactive completion can extend a directory prefix. Tonari keeps the command and nonexecutable-file checks separate. |
| R3-HIST-14, F-BUG-04 | Partial | A unique directory ends the open quote before the slash. A unique nospace candidate closes it without adding a separator. Existing suffixes at point stay in their current quote context. |
| R3-HIST-16, R3-HIST-18 | Fixed | The x modifier preserves empty fields between whitespace. Missing substitution delimiters leave trailing whitespace intact. The second dash in a numeric range remains literal. |
| R3-HIST-17 | Retained | `expand_markers` follows ANSI-C quoting of escaped quotes, which can differ from Readline history expansion. Removing quotes around syntactically literal input would expand the wrong event. |
| R3-HIST-19 | Fixed | Each persisted multiline record takes its timestamp by memory index. The final row’s timestamp is no longer reused for earlier rows. |
| R3-HIST-20, F-BUG-24 | Partial | A PATH directory that fails metadata lookup is evicted. Nanosecond mtime/ctime and device/inode check cache validity. Coarse filesystem timestamp collisions remain possible. |
| R3-HIST-21 | Open | `older_suggestion` can reuse an older hit while an edit's recent view is active. `reset_journal` clears it upon refresh; same-edit replacement needs its own generation check. |
| R3-HIST-22, R3-HIST-25 | Partial | `history -p` prints the missing event once. HISTFILESIZE uses the OS message without the Rust error suffix. Bash's silent write-error conventions differ from Tonari’s reporting. |
| R3-HIST-23 | Fixed | Top-level invocation completion saves custom HISTFILE when history is enabled. Subshell completion uses a separate unsaved finish path. |
| R3-HIST-24, E-BUG-09 | Partial | A saturated positive event selects the latest entry. Finite fc list indices outside the window keep GNU's separate endpoint semantics. Replay and replacement are handled in `history::commands::fc`. |
| R3-HIST-26 | Shared jobs, fixed | Signal completion consumes the same pseudo-signal list as traps. |
| R3-HIST-27, R3-HIST-28, R3-HIST-29 | Open performance/refactor | `Window::prepare` rereads its bounded suffix when its stamp changes. `bounded_journal` counts valid earlier records even when only a suffix fits. Reverse block walkers have distinct timestamp, decoding and interrupt semantics. |
| R3-HIST-30, R3-HIST-31 | Partial | `default_history` and the active history limit control persistence and insertion. The history builtin still resolves its explicit-path behavior separately. Filtering at record and persistence time can observe commands changing HISTCONTROL. |
| R3-BOOT-01, R3-BOOT-07, R3-BOOT-16 | Shared stack policy | `stack_budget_exceeded` guards recursive evaluation. Stack discovery failure and unlimited RLIMIT_STACK need separate fallback policies from the normal depth budget. |
| R3-BOOT-02, F-BUG-10 | Fixed | Startup-file opening now resolves an initial ~ or ~user after variable expansion. This applies to BASH_ENV, ENV and the explicit rcfile. |
| R3-BOOT-03, R3-BOOT-17, F-BUG-09 | Fixed | Explicit POSIX startup bypasses login profiles and the remote bashrc branch. The remote check accounts for SHLVL wrapping at 1000. Invocation as sh turns on implicit POSIX mode after startup files. |
| R3-BOOT-04, F-BUG-20 | Fixed | CLI parsing recognizes one- and two-dash long names in the initial long-option phase. After short options start, a later --version cannot short-circuit execution and print the shell version. |
| R3-BOOT-05, R3-BOOT-06 | Fixed | Directory initialization preserves a valid inherited absolute PWD spelling. It uses a separately normalized logical cwd if that still reaches the current directory. Interactive login can use an equivalent symlinked HOME. |
| R3-BOOT-09 | Fixed | Interactive startup applies inherited IGNOREEOF. A noninteractive shell can inherit the variable without enabling the interactive option. |
| R3-BOOT-10 | Fixed | SHELLOPTS emits a diagnostic for each unknown nonempty option. |
| R3-BOOT-11 | Open | `Session::import_function` parses the declaration body against a synthetic name and checks the result. Its rejection diagnostics, reserved-name check and handling of rejected inherited entries differ from GNU. |
| R3-BOOT-12, R3-BOOT-13 | Fixed | TIMEFORMAT precision is bounded at six decimal places, using microseconds. Duration fractions and CPU percentage use the numeric locale's decimal separator. |
| R3-BOOT-14 | Fixed | Standalone epoch formatting passes through the same calendar-range validation as a mixed format. Both fall back to epoch on conversion failure. |
| R3-BOOT-15, R3-BOOT-25 | Open | Darwin runs timezone/epoch conversions in shell_time and delegates other fields to system strftime. The musl regional pass and padding bound have distinct parsers today. |
| R3-BOOT-18 | Retained | A leading dash in argv[0] selects login startup on this Bash-compatible build. GNU builds may differ in noninteractive login startup depending on NON_INTERACTIVE_LOGIN_SHELLS. |
| R3-BOOT-19 | Open | Pretty-print delegates to the existing AST printer. Its function body layout can differ from GNU's pretty printer. |
| R3-BOOT-20, R3-BOOT-21 | Partial | Missing debugger startup reports the OS error and the disable warning. The required argument diagnostic names the selected rc option. Errors in expansion or startup-file execution still use Tonari’s parser/source-location conventions. |
| R3-BOOT-22, F-PERF-05 | Partial | TZ borrowing and inherited LC_TIME, LC_ALL, LANG and TZ slots avoid repeated copies on clock cache hits. The cached zone and locale currently rebuild together. |
| R3-BOOT-23 | Shared allocator | Allocator class selection owns in-place shrink policy; time and binary-size comparisons belong to that workload. |
| R3-BOOT-24, R3-BOOT-26, R3-BOOT-27 | Retained | CLI intent and live options differ in defaulting and startup ordering. A sourced return can restore its saved pre-return status. Startup precedence has direct tests for modes, profiles and ssh. These are refactoring suggestions without new behavior witnesses. |
| E-BUG-03 | Open | `Keys::binding` requeues a sequence after its longest matched binding. An unassigned terminal CSI/SS3 sequence can therefore replay printable suffix bytes. Custom chords require separate handling. |
| E-BUG-04, E-BUG-05 | Partial | After completion, the editor invalidates hint state together with the old tail. Control-character suffixes get a full geometry calculation. A visible end-of-line tail in the viewport still supports short append/delete, covered by the long-paste redraw budget. |
| E-BUG-07 | Mostly refuted | GNU builtins/bind.def takes the last argument for repeated options and returns immediately after removing a sequence. GNU bashline.c isolates a quoted command segment. The printed whitespace-separated bind -X form is now accepted by Tonari. |
| E-BUG-08 | Partial | Attached history deletion positions and -- operands are consumed explicitly. Custom file exit saves new entries after a memory-only clear without discarding old disk records, as verified against Bash 5.3.20. |
| E-BUG-10 | Partial | A clear or deletion selects the memory list as the session’s recall source. In an unmodified shell, shared journal hits still precede local-only imported commands in reverse search. |
| E-BUG-11 | Partial | A failed magic-space expansion still inserts the typed space. Last-argument insertion and transposition retain their existing undo and cursor policy. |
| E-BUG-13 | Partial | PROMPT_DIRTRIM checks the character length of the abbreviation, prompt tabs expand to stops, and consecutive ESC bytes inside an OSC keep the terminator state. Timestamped truncation and very short viewports have separate contracts. |
| F-BUG-01 | Refuted | GNU pcomplete.c tries the default completion specification before progcomp_alias. Tonari's Registry::lookup uses the same ordering. |
| F-BUG-02 | Fixed | Assignment and redirection suffixes try expanded paths, variables and named users before file lookup. |
| F-BUG-03 | Fixed | User-name completion preserves the leading tilde in its common prefix. An explicitly escaped tilde directory uses the unambiguous relative spelling ./~/. |
| F-BUG-05 | Partially refuted | Native Bash 5.3.20 completes a variable inside a leading single quote and leaves a braced length prefix unfinished. Directory suffix insertion and quotes closed before a variable need separate handling. |
| F-BUG-06 | Fixed | The generated and native fallback paths limit -o default to filename matches. A PTY callback yielding no words leaves a variable prefix unchanged, matching Bash. |
| F-BUG-07 | Open | The padding scan handles %% only as an adjacent pair. Flagged percent and negative zero-padding require scanning a conversion as one unit and applying padding after its sign. |
| F-BUG-08, F-BUG-25 | Refuted | Native Bash 5.3.20 with +o posix and inherited POSIXLY_CORRECT still runs POSIX mode; inherited BASHOPTS enables nullglob after +O nullglob. With SHELLOPTS=posix, a non-POSIX function name is imported before the shell applies that option. Existing tests cover the observable order. |
| F-BUG-11 | Fixed | POSIX special dot propagates fatal argument errors with status 2. Ordinary source retains the nonfatal flow. |
| F-BUG-12 | Fixed for unset PATH; empty-PATH claim refuted | Native Bash returns a current-directory executable with PATH explicitly empty, and omits it when PATH is unset. The scanner distinguishes these cases. |
| F-BUG-13 | Partially refuted | A native callback after “echo ok;” sees only its current command segment in both COMP_LINE and COMP_POINT. The request type for subsequent callbacks is still constant. |
| F-BUG-14 | Fixed | With default mark-symlinked-directories off, a partial symlink name completes without a slash and an exact name gets its slash on the next Tab. Ordinary directories retain their directory mark. |
| F-BUG-15, F-BUG-16 | Fixed for covered lexical contexts | Completion expands a leading quoted variable parent and resolves named-user homes under direxpand. Unquoted shell control keywords restart command completion in the scanner. |
| F-BUG-17 | Fixed for command names; other categories refuted | Native Bash completes qwerex to QwErExec with ignore-case on. Variable, user, hostname and registered -W prefixes remain case-sensitive in the direct PTY probes. |
| F-BUG-18 | Fixed for command names | A command action with nosort bypasses the sorted native list. Directory/file action generators themselves return sorted filenames in GNU, distinct from the final candidate list sorting. |
| F-BUG-19 | Fixed | Programmable word splitting recognizes shell blanks even with empty COMP_WORDBREAKS. |
| F-BUG-21 | Platform difference | Bash 5.3.20 on Darwin prints :z/::z/:::z literally for colon-offset conversions. Linux musl's regional parser does not implement GNU date's colon-offset extension. |
| F-BUG-22, F-BUG-23 | Partial | Empty HOSTFILE uses the system hosts path. Compopt rejects +D/+E/+I and avoids the trailing space with an empty target. Hostname recognition checks the raw unquoted @ delimiter. |
| E-PERF-02 | Source confirmed, open | Burst input reads one byte to avoid consuming foreground application input past Enter. draw_text builds grapheme iterators at non-ASCII boundaries. The initial 256-byte frame is a latency bound. |
| E-PERF-03, E-PERF-04, E-PERF-05 | Open | Picker partial frames deliver a first hit before the full scan. move_short serializes styled prompt and prefix for rare geometry cases. viewport::extent traverses only the visible cell budget; a printable ASCII shortcut needs native visible-frame timings. |
| E-PERF-06, E-PERF-07 | Partial | A non-erasing insertion updates existing duplicate counts. fc uses an itoa stack buffer. History output reuses the most recent formatted timestamp. Other keymap/preview/terminal-size suggestions require individual PTY measurements. |
| F-PERF-01, Y-PERF-06 | Open | Checked directory open preserves file-descriptor limit behavior. The cache serves both initial prefixes and repeated queries. A lower polling frequency trades throughput against typing latency and needs native Linux measurements. |
| F-PERF-02 | Open | Bytewise sorted endpoints suffice on Linux. Locale sorting on Darwin cannot establish a bytewise common prefix from only the first and last entry. The full-list query and first-Tab query are distinct paths. |
| F-PERF-03 | Partially refuted | generate_for_tab already omits metadata checks for bare multiple names on a first Tab. Lists with slash-containing names still sort and can probe each directory before the picker opens. |
| F-PERF-04 | Open | Inherited PWD is validated at startup so children receive a corrected spelling. Deferring it requires considering the first exported environment as well as pwd/cd. |
| F-PERF-06 | Partial | Export completion filters by the requested prefix before populating its ordered set. Hostfile caching and EXECIGNORE path scratch reuse are separate optimizations. |

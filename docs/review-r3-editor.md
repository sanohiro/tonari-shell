# Round three interactive shell and startup review / 第3回 対話シェルと起動の監査

The comparison starts at `ee9287c`. The reference is native GNU Bash 5.3.20 on Apple arm64. All shell witnesses use temporary home directories. A custom Bash-format history file and Tonari’s default shared journal have separate persistence rules.

比較元は `ee9287c`、参照実装は Apple arm64 実機の GNU Bash 5.3.20。シェルの試験はすべて一時 HOME で実施する。明示した Bash 形式の履歴ファイルと Tonari の既定の共有ジャーナルでは保存の仕様が異なる。

## History persistence / 履歴の保存

Ordinary exits append the pending records. When the session itself has evicted unwritten entries, a non-histappend shell may replace the imported file. It compares the locked file’s device, inode, nanosecond modification time and length first to preserve entries added by another writer. The regression starts two real shells before the first exits and checks their exact file order. It also checks a clear followed by more input and a session that exceeds its own capacity.

通常の終了処理は未保存分を追記する。このセッション自身の未保存行が上限で失われた場合だけ、histappend 無効時に置き換えが生じる。ロック後にデバイス、inode、ナノ秒精度の変更時刻、長さを比較して他の書き手の追記を守る。回帰試験は実際の二つのシェルを使い、ファイル内の順序、履歴クリア後の追記、メモリ上限超過時の動作を確認する。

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
| R3-EDIT-06, R3-EDIT-07 | Fixed | Vi / and ? search history on Enter and support an initial ^ anchor. Readline binds n to reverse repeat and N to forward repeat. Emacs and vi insert support forward incremental search from recalled history. PTY tests check the selected event and point after changing direction, repeating a query and missing a match. |
| R3-EDIT-08 | Fixed | The interactive syntax-error branch records rejected command text, making it available for correction. |
| R3-EDIT-09 | Shared job warning | The EOF path calls `defer_interactive_exit`; the job table compares the command counter with the previous warning. An intervening command and repeated EOF must be distinguished. |
| R3-EDIT-10, R3-EDIT-11, R3-EDIT-28 | Shared input audit | File descriptor offsets are handled at open/read time, invalid compound input at parser recovery, and diagnostic line numbering by the input driver. |
| R3-EDIT-13, R3-EDIT-15, R3-EDIT-16 | Fixed bindings and cursor behavior | vi-eof-maybe, vi-undo and vi-put have distinct bindings; put leaves point on the last inserted character. Command-mode k/j land on character zero. Native PTY tests inspect READLINE_POINT. |
| R3-EDIT-14, E-BUG-12 | Fixed common vi motions and editing | Character searches f/F/t/T, repeat ; and comma, r, ~, G, counted k/j, and p/P have PTY coverage. A change followed by plain insertion is one undo operation. Unsupported vi commands include repeat-last-edit (.) and modal replace (R). |
| R3-EDIT-17, R3-EDIT-18 | Fixed | `bind -X` emits a space between quoted operands. Shell binding return clamps READLINE_MARK in characters. |
| R3-EDIT-19, E-BUG-01 | Fixed | A grapheme wider than the entire row is drawn scalar by scalar. Subsequent printable ASCII sees a column within the row width. |
| R3-EDIT-20 | Fixed | Trusted prompt tabs advance to the next eight-column stop, including across rows. Input control characters continue to use a visible caret glyph. |
| R3-EDIT-22, R3-EDIT-23, R3-BOOT-08 | Fixed | Timed input emits the bell and auto-logout message. `startup::logout` emits exit or logout for an interactive top-level shell. |
| R3-EDIT-24 | Retained | `ReverseSearch` operates on matching entries, and Backspace recomputes the search for the shorter query. GNU Readline can revisit multiple positions in a single history event. |
| R3-EDIT-25, E-BUG-02 | Fixed | Queued complete paste lines are discarded after syntax failure or interruption. After interrupting an incoming bracketed paste, the next editor discards packets through its terminator. A second Ctrl-C resumes editing if the terminal abandoned the transfer. The isolated byte-queue test verifies the first byte following the terminator is retained. |
| R3-EDIT-26 | Fixed | Inputrc resolution detects a canonical path already in the active include chain. Legitimate repeat includes after returning are permitted. |
| R3-EDIT-27 | Shared foreground jobs | Foreground child status and terminal echo are owned by the job wait path. |
| R3-EDIT-29 | Shared builtins | Builtin help must run before per-builtin operand evaluation. |
| R3-EDIT-30, E-PERF-01 | Measured optimization | The immediate frame searches up to 16 additional local entries for prefixes up to 128 bytes. Longer searches stay interruptible. The local-hint workload below records frame bytes and latency. |
| R3-EDIT-32, R3-EDIT-33 | Retained | The editor read retry handles resize, caught traps and cancellation independently at interrupted operations. Picker and normal editing differ in accepted keys. No structural substitution was timed. |
| R3-HIST-07, E-BUG-06 | Fixed | Quick substitution uses the ordinary event modifier parser and expands later events. An ordinary hyphen can be part of an event prefix, while !cmd-2 selects words zero through two. The five-operand history-event-words regression compares the output and status with GNU. A comment after a shell separator protects the remainder. |
| R3-HIST-08 | Fixed | `parser::completion_words` marks unquoted braces and ranges before expansion of a -W list. Quoted braces remain data. |
| R3-HIST-09 | Fixed | History expansion loads its lazy startup snapshot on a history marker. Prompt history numbering loads the snapshot before expansion of a numbered prompt. Vi nonincremental search materializes it when the first query needs past commands. |
| R3-HIST-10, R3-HIST-11 | Fixed | The editing status reaches the completion function, command and word-list expansion. Callback argument 2 omits a leading open quote while COMP_WORDS retains the source spelling. |
| R3-HIST-12 | Fixed | Backtick command substitutions save and restore the outer quote separately from dollar-parenthesis nesting. A single-quoted history event inside a backtick nested under outer double quotes stays literal in both shells. |
| R3-HIST-13 | Fixed | GNU bashline.c includes a fully typed directory name among command words. With no command match, interactive completion can extend a directory prefix. Tonari keeps the command and nonexecutable-file checks separate. |
| R3-HIST-14, F-BUG-04 | Fixed directory and nospace cases; other quote claims refuted | A unique directory closes an open quote before its slash and reuses an existing quote or slash at point. A unique nospace word closes its quote at end of line. GNU leaves an ordinary file in its existing quote context when a suffix follows. Within a double-quoted command substitution, GNU completes an unquoted filename and leaves a filename starting with another quote untouched. A backslash-escaped double quote in a filename completes and retains the escape so the resulting command reads the intended file. PTY checks cover each result. |
| R3-HIST-16, R3-HIST-18 | Fixed | The x modifier preserves empty fields between whitespace. Missing substitution delimiters leave trailing whitespace intact. The second dash in a numeric range remains literal. |
| R3-HIST-17 | Retained | `expand_markers` follows ANSI-C quoting of escaped quotes, which can differ from Readline history expansion. Removing quotes around syntactically literal input would expand the wrong event. |
| R3-HIST-19 | Fixed | Each persisted multiline record takes its timestamp by memory index. The final row’s timestamp is no longer reused for earlier rows. |
| R3-HIST-20, F-BUG-24 | Fixed | The command cache evicts a directory on failed metadata lookup and checks device, inode, mtime and ctime. A recent whole-second timestamp is ambiguous on coarse filesystems. The scanner bypasses the cache until two seconds have elapsed, and the unit test checks both sides of this boundary. |
| R3-HIST-21 | Fixed | Reusing an older query result checks journal identity, length and modification time. Replacement or growth refreshes the view, tries its newer rows and then searches the older range. |
| R3-HIST-22, R3-HIST-25 | Fixed | history -p names the complete argument once on an expansion failure. Explicit history -w returns status 1 silently for an OS write error. An append failure names the path and its cause. HISTFILESIZE uses the OS error text without a Rust suffix. The incomplete-input guard keeps its specific diagnostic. |
| R3-HIST-23 | Fixed | Top-level invocation completion saves custom HISTFILE when history is enabled. Subshell completion uses a separate unsaved finish path. |
| R3-HIST-24, E-BUG-09 | Fixed the reported selection and replay paths | A saturated positive fc index lists the latest command. A finite out-of-range list endpoint has different GNU behavior. fc -s applies all leading replacements, selects the first remaining operand, and ignores the later operands outside POSIX mode. An interactive replay is recorded once with its actual status. In a script where fc itself was never recorded, Tonari keeps the earlier unrelated command that GNU removes. |
| R3-HIST-26 | Shared jobs, fixed | Signal completion consumes the same pseudo-signal list as traps. |
| R3-HIST-27, R3-HIST-28, R3-HIST-29 | Retained validated snapshots and separate readers | A growing file can have rewritten its earlier bytes on the same inode. Only the local append performed while holding the lock proves those bytes unchanged. Window::prepare therefore validates an external change by rereading its bounded suffix. bounded_journal counts valid earlier records for numbering. The reverse readers differ in timestamp decoding, escaped rows and cancellation. Peer-only incremental snapshotting would require a writer generation protocol. |
| R3-HIST-30, R3-HIST-31 | Centralized target and limit; retained completion-time filtering | history explicitly distinguishes a filename argument from the implicit default journal using default_history. Entries caches its active size on assignment. Final journal persistence rechecks HISTCONTROL and HISTIGNORE because the command can change either policy while running. |
| R3-BOOT-01, R3-BOOT-07, R3-BOOT-16 | Shared stack policy | `stack_budget_exceeded` guards recursive evaluation. Stack discovery failure and unlimited RLIMIT_STACK need separate fallback policies from the normal depth budget. |
| R3-BOOT-02, F-BUG-10 | Fixed | Startup-file opening now resolves an initial ~ or ~user after variable expansion. This applies to BASH_ENV, ENV and the explicit rcfile. |
| R3-BOOT-03, R3-BOOT-17, F-BUG-09 | Fixed login policy; POSIX exclusion for remote shells refuted | Explicit POSIX startup skips the ordinary login profiles. For a top-level noninteractive -c over SSH, GNU applies its remote test before the POSIX branch. The SSH_CLIENT environment marker depends on the GNU build option SSH_SOURCE_BASHRC. Tonari supports the marker. The regression checks GNU in normal mode first, compares both explicit and inherited POSIX mode with that same build, and separately requires Tonari to read the private .bashrc in all three modes. |
| R3-BOOT-04, F-BUG-20 | Fixed | CLI parsing recognizes one- and two-dash long names in the initial long-option phase. After short options start, a later --version cannot short-circuit execution and print the shell version. |
| R3-BOOT-05, R3-BOOT-06 | Fixed | Directory initialization preserves a valid inherited absolute PWD spelling. It uses a separately normalized logical cwd if that still reaches the current directory. Interactive login can use an equivalent symlinked HOME. |
| R3-BOOT-09 | Fixed | Interactive startup applies inherited IGNOREEOF. A noninteractive shell can inherit the variable without enabling the interactive option. |
| R3-BOOT-10 | Fixed | SHELLOPTS emits a diagnostic for each unknown nonempty option. |
| R3-BOOT-11 | Fixed diagnostics and reserved names; retained rejected-body handling | Function import rejects shell reserved words and diagnoses bodies that fail declaration parsing. A rejected body is excluded from the outgoing function table. The existing import-mode tests check option ordering and guarding. |
| R3-BOOT-12, R3-BOOT-13 | Fixed | TIMEFORMAT precision is bounded at six decimal places, using microseconds. Duration fractions and CPU percentage use the numeric locale's decimal separator. |
| R3-BOOT-14 | Fixed | Standalone epoch formatting passes through the same calendar-range validation as a mixed format. Both fall back to epoch on conversion failure. |
| R3-BOOT-15, R3-BOOT-25 | Consolidated width/flag tokenization | The allocation bound, zone/epoch formatter and musl regional date expansion consume the same flags, width, locale modifier and single conversion character. The numeric-only path retains its dedicated common-case fast path. |
| R3-BOOT-18 | Retained | A leading dash in argv[0] selects login startup on this Bash-compatible build. GNU builds may differ in noninteractive login startup depending on NON_INTERACTIVE_LOGIN_SHELLS. |
| R3-BOOT-19 | Formatting compatibility gap | Pretty-print delegates to the source/AST printer shared by function declaration and traps. GNU pretty-print lays out a function body differently. Changing the shared printer would also affect declaration round-tripping; a separate pretty-print rendering mode remains unimplemented. |
| R3-BOOT-20, R3-BOOT-21 | Partial | Missing debugger startup reports the OS error and the disable warning. The required argument diagnostic names the selected rc option. Errors in expansion or startup-file execution still use Tonari’s parser/source-location conventions. |
| R3-BOOT-22, F-PERF-05 | Partial | TZ borrowing and inherited LC_TIME, LC_ALL, LANG and TZ slots avoid repeated copies on clock cache hits. The cached zone and locale currently rebuild together. |
| R3-BOOT-23 | Shared allocator | Allocator class selection owns in-place shrink policy; time and binary-size comparisons belong to that workload. |
| R3-BOOT-24, R3-BOOT-26, R3-BOOT-27 | Retained | CLI intent and live options differ in defaulting and startup ordering. The sourced-return path can restore the pre-return status. Startup precedence has direct tests for modes, profiles and ssh. These are refactoring suggestions without new behavior witnesses. |
| E-BUG-03 | Fixed | For an unbound terminal key, lookup consumes through the first failing byte. The native PTY shows ESC [ 9 9 ~ leaves 9~ and ESC O Z leaves nothing. An explicitly bound shorter custom chord retains its typed suffix. |
| E-BUG-04, E-BUG-05 | Partial | After completion, the editor invalidates hint state together with the old tail. Control-character suffixes get a full geometry calculation. A visible end-of-line tail in the viewport still supports short append/delete, covered by the long-paste redraw budget. |
| E-BUG-07 | Mostly refuted | GNU builtins/bind.def takes the last argument for repeated options and returns immediately after removing a sequence. GNU bashline.c isolates a quoted command segment. The printed whitespace-separated bind -X form is now accepted by Tonari. |
| E-BUG-08 | Fixed option handling; retained shared journal durability | History accepts attached deletion positions and -- operands, applies GNU option precedence and rejects conflicting file operations before changing state. A custom HISTFILE preserves previously saved rows after a memory-only clear. The shared journal rules for clear, delete and explicit export are described above. |
| E-BUG-10 | Fixed | Each record tracks whether a journal write succeeded or whether it exists only in memory. Ctrl-R tries memory-only matches and can then scan the shared journal without counting journaled local commands twice. The fixture imports an otherwise absent command and recalls it in a live PTY. |
| E-BUG-11 | Fixed magic-space; other claims refuted | When expansion fails, magic-space still inserts the requested space. Native Bash and Tonari both empty an exhausted one-entry M-. cycle, keep a first-word M-t unchanged and transpose “one two  ” to “two   one”. |
| E-BUG-13 | Fixed prompt and one-row rendering; timestamp claim refuted | PROMPT_DIRTRIM measures characters. Trusted tabs advance to stops and a repeated ESC inside an OSC keeps the terminator state. The viewport now honors the remaining one-row budget and can hide an oversized prompt to show input. GNU and Tonari both preserve each timestamped multiline record when HISTTIMEFORMAT is active. Limits 1 and 2 keep one sample record, and limits 3 and 4 keep two. Tonari also protects timestamp markers when formatting is off, where GNU can split a record. |
| F-BUG-01 | Refuted | GNU pcomplete.c tries the default completion specification before progcomp_alias. Tonari's Registry::lookup uses the same ordering. |
| F-BUG-02 | Fixed | Assignment and redirection suffixes try expanded paths, variables and named users before file lookup. |
| F-BUG-03 | Fixed | User-name completion preserves the leading tilde in its common prefix. An explicitly escaped tilde directory uses the unambiguous relative spelling ./~/. |
| F-BUG-05 | Fixed variable suffix and closed-quote cases; other claims refuted | GNU and Tonari complete a variable that starts a word, including after its opening single or double quote. A unique directory-valued variable takes a slash outside the quote at end of line. A prefix after a literal or a closed quote stays intact, as do braced length and indirect prefixes. The test captures the real editor buffer after Tab. |
| F-BUG-06 | Fixed | The generated and native fallback paths limit -o default to filename matches. A PTY callback yielding no words leaves a variable prefix unchanged, matching Bash. |
| F-BUG-07 | Fixed decorated percent, zone width and negative calendar year; epoch claim refuted | A decorated percent consumes its entire directive. GNU on Linux prints 000-3 for %05s with epoch -3. For JST it prints +900 for %-z and 0000000+00000900 for %08z. Tonari implements those GNU zone widths on Darwin and musl. The Linux fixture also covers zero and blank padding for calendar year -1. |
| F-BUG-08, F-BUG-25 | Refuted | Native Bash 5.3.20 with +o posix and inherited POSIXLY_CORRECT still runs POSIX mode; inherited BASHOPTS enables nullglob after +O nullglob. With SHELLOPTS=posix, a non-POSIX function name is imported before the shell applies that option. Existing tests cover the observable order. |
| F-BUG-11 | Fixed | POSIX special dot propagates fatal argument errors with status 2. Ordinary source retains the nonfatal flow. |
| F-BUG-12 | Fixed for unset PATH; empty-PATH claim refuted | Native Bash returns a current-directory executable with PATH explicitly empty, and omits it when PATH is unset. The scanner distinguishes these cases. |
| F-BUG-13 | Fixed callback type and key; command segment claim refuted | Native callbacks after a separator receive the current command segment in COMP_LINE and COMP_POINT. First Tab, second Tab and Meta-? report COMP_TYPE/COMP_KEY of 9/9, 63/9 and 63/63 respectively. The regression observes the callback itself. |
| F-BUG-14 | Fixed | With default mark-symlinked-directories off, a partial symlink name completes without a slash and an exact name gets its slash on the next Tab. Ordinary directories retain their directory mark. |
| F-BUG-15, F-BUG-16 | Fixed for covered lexical contexts | Completion expands a leading quoted variable parent and resolves named-user homes under direxpand. Unquoted shell control keywords restart command completion in the scanner. |
| F-BUG-17 | Fixed for command names; other categories refuted | Native Bash completes qwerex to QwErExec with ignore-case on. Variable, user, hostname and registered -W prefixes remain case-sensitive in the direct PTY probes. |
| F-BUG-18 | Fixed for command names | A command action with nosort bypasses the sorted native list. Directory/file action generators themselves return sorted filenames in GNU, distinct from the final candidate list sorting. |
| F-BUG-19 | Fixed | Programmable word splitting recognizes shell blanks even with empty COMP_WORDBREAKS. |
| F-BUG-21 | Refuted for the Bash formatter | GNU Bash with glibc prints %:z, %::z and %:::z literally. On Darwin Bash prints :z, ::z and :::z. These are GNU date conversions, outside the Bash strftime interface. Linux musl Tonari matches the glibc Bash behavior. |
| F-BUG-22, F-BUG-23 | Fixed and refuted against live Bash | An escaped @ remains literal. At the beginning of an open quoted word, @ still selects a host. Native GNU Bash disables host lookup with an empty HOSTFILE and consults the system file when unset. compopt accepts +D, +E and +I, reports the correct missing-specification name, and prints the active registered command or special selector inside a callback. Removing an absent name succeeds before the first registration and fails after an initialized table has been emptied. Nested compgen functions share the enclosing Tab callback’s target and options. Changes inside command substitution remain local to the subshell. |
| E-PERF-02 | Retained the foreground-reader boundary | Burst input reads one byte to avoid consuming foreground application input past Enter. draw_text builds grapheme iterators at non-ASCII boundaries. The initial 256-byte frame is a latency bound. |
| E-PERF-03, E-PERF-04, E-PERF-05 | Adopted printable ASCII viewport path | Verify only the bytes in the visible budget and the neighboring cluster boundary. Controls and Unicode use the existing grapheme path. Geometry tests cover combining marks, prepends, keycaps, controls and emoji. The picker already renders partial frames and short cursor movement retains its cached geometry. |
| E-PERF-06, E-PERF-07 | Partial | A non-erasing insertion updates existing duplicate counts. fc uses an itoa stack buffer. History output reuses the most recent formatted timestamp. Other keymap/preview/terminal-size suggestions require individual PTY measurements. |
| F-PERF-01, Y-PERF-06 | Retained the interrupt polling interval | Checked directory open preserves file-descriptor limit behavior. The cache serves both initial prefixes and repeated queries. A lower polling frequency trades throughput against typing latency and needs native Linux measurements. |
| F-PERF-02 | Optimized common prefix for sorted lists | pattern::sorted_names orders completion names by bytes on both operating systems. With no case folding, its first and last names suffice to determine the complete common prefix; other candidates need no second traversal. Case folding still scans the matching names. |
| F-PERF-03 | Measured optimization | On a first Tab with multiple filename candidates, the shortest word is the only one whose directory mark could extend the common prefix. Stat it only if all other words start with that parent and a slash. The picker still marks all displayed directories. See the 256-candidate measurement below. |
| F-PERF-04 | Retained eager validation | Inherited PWD is validated at startup so children receive a corrected spelling. Deferring it requires considering the first exported environment as well as pwd/cd. |
| F-PERF-06 | Partial | Export completion filters by the requested prefix before populating its ordered set. Hostfile caching and EXECIGNORE path scratch reuse are separate optimizations. |
| X-BUG-06 | Fixed | watch_resize marks installation complete only after sigaction succeeds. When startup left a user WINCH trap installed, following edits retry after the trap is reset. While a trap is active, read_trap recomputes terminal dimensions. |
| Z-BUG-02 | Refuted | Native Bash 5.3.20 with a controlling PTY and -i -c reports himBHc for its defaults, +m, and +o monitor. Tonari returns the same flags in all three runs. |
| Z-BUG-10 | Fixed | Extdebug inherited through BASHOPTS, -O or startup files enters the existing debugger startup path. When bashdb is absent, Bash and Tonari disable the option and trace hooks and issue a diagnostic. |

### Ctrl-R after importing plain history / 通常ファイルを読み込んだ後の履歴検索

A plain `history -r` import records its position between complete shared-journal records. Ctrl-R merges matching imported rows, locally persisted commands and peer commands in reverse chronological order. Repeated Ctrl-R consumes each matching occurrence once. The PTY test checks two imported commands, the importing command itself, and commands typed on either side of the import. A second Tonari session appends a matching command before the newest local command. [Regression](../tests/review_r3_editor.py)

`history -r` で通常ファイルを読み込むと、その時点で共有ジャーナルに確定していた位置を記録する。Ctrl-R は取り込んだ行、この端末の入力、他端末の追記を新しい順に検索する。PTY 試験では Ctrl-R を繰り返し、読み込み元の 2 行、読み込み操作自体、その前後に入力した行、別端末の追記の順序と件数を確認する。[回帰試験](../tests/review_r3_editor.py)

## Native measurements / 実機計測

Apple M1, macOS, native arm64 release programs, temporary home and filesystem. The command workloads use a readiness handshake, 3 discarded warmups and 21 rotated samples. The PTY measurements use 3 warmups and 31 alternating samples. Times below are median / p95 in milliseconds.

Apple M1、macOS、arm64 実機のリリースバイナリと一時 HOME を使用。シェル内処理は準備完了後から計測し、3 回の暖機を除いて順番を変えながら 21 回実行した。PTY は 3 回の暖機後に順番を交互にして 31 回計測した。数値は中央値 / p95（ミリ秒）。

| Workload / 操作 | ee9287c | Candidate / 修正後 | Bash 5.3.20 |
|---|---:|---:|---:|
| Insert 1,000 history entries / 履歴 1,000 行挿入 | 3.174 / 4.103 | 3.214 / 4.344 | 6.064 / 8.717 |
| Format 16 × 1,000 equal timestamps / 同一時刻の履歴を整形 | 7.093 / 8.380 | 5.279 / 6.147 | 53.085 / 57.399 |
| 500 export completions / export 補完 500 回 | 2.340 / 2.866 | 2.333 / 2.542 | 4.180 / 4.765 |
| Second-newest local hint / 直近から 2 件目の入力候補 | 0.096 / 0.196 | 0.053 / 0.266 | Tonari feature / 独自機能 |
| First Tab, 256 slash candidates / パス候補 256 件の初回 Tab | 0.273 / 0.482 | 0.061 / 0.106 | See native compatibility fixtures / 互換試験は別途実施 |

The local hint wrote a median 45 → 39 bytes. Its tail latency increased in this sample. Completion wrote 30 bytes in both releases. Timestamp reuse improved repeated formatting. Simple insertion and narrowly filtered export completion had similar median times in both Tonari builds. End-to-end instructions are in tests/review_r3_editor.py. The measured release was 2,561,088 bytes; the original was 2,461,824 bytes. Those sizes include changes by all review sections.

ローカル候補の中央値では送信量が 45 → 39 バイトに減ったが、p95 は伸びた。補完は両版とも 30 バイト。時刻の再利用は履歴表示を短縮した。単純な挿入、export の狭い接頭辞での補完では Tonari 二版の中央値は近かった。再試験用ドライバは tests/review_r3_editor.py。計測したバイナリは修正後 2,561,088 バイト、旧版 2,461,824 バイトで、他分野の変更も含む。

### Replay and completion follow-up / 再実行と補完の追加計測

The following Apple M1 measurements used 3 warmups and 21 rotated samples. The initial release produced a wrong separator for a directory-valued variable. Its timing is omitted from that row. The fc median changed by 0.046 ms per 1,000 replays. The p95 increased in this sample.

Apple M1 で暖機 3 回を除き、順番を変えて 21 回計測した。旧版はディレクトリを指す変数の後ろに正しい区切りを付けなかったため、その操作の旧版の時間は比較から外した。fc は 1,000 回あたり中央値が 0.046 ミリ秒増え、この組の p95 も増えた。

| Operation / 操作 | ee9287c median / p95 ms | Candidate / 修正後 | GNU Bash 5.3.20 |
|---|---:|---:|---:|
| 1,000 fc -s replays / fc 再実行 1,000 回 | 5.528 / 12.533 | 5.574 / 14.068 | 9.981 / 13.494 |
| Tab on a directory variable / ディレクトリを指す変数の Tab 補完 | — | 0.093 / 0.167 | 0.078 / 0.161 |

## Compatibility observations / 互換性の観測

- A callback can distinguish the first Tab, a repeated Tab and Meta-?. The tests also inspect the active completion target, existing quote and slash at point, shell startup and the persisted result of fc replay. 回帰試験では初回と二度目の Tab、Meta-? の区別、compopt の対象、カーソル位置に既にある引用符とスラッシュ、fc の再実行が履歴に一度だけ保存されることを調べた。
- GNU can be built to use SSH_CLIENT as a startup signal. The isolated reference check first establishes the build’s ordinary behavior and compares both POSIX variants. Tonari reads the private startup file in all three cases. GNU の SSH 判定はビルド設定に依存するため、同じバイナリの通常起動を対照に明示・継承の両 POSIX モードを比較した。Tonari は三条件とも一時 HOME の .bashrc を読む。
- Unicode word rubout uses an ASCII blank as its delimiter and bounds deletion at the actual point. A UTF-8 locale is explicitly selected in the PTY startup file. ディレクトリ名の訂正や未合成文字を含む削除は、表示幅とバイト数を区別して検証した。
- Private journal rows, imports from a separate history file and unpersisted replay all remain searchable. A session that explicitly deletes history consults its edited list. 別ファイルから取り込んだ行も Ctrl-R で再利用できる。共有ジャーナルに書けた行は二重に数えず、履歴削除後はそのシェルの編集後の一覧を使う。
- GNU Bash and Tonari agree on a partial symlink directory, a second exact Tab and case-insensitive command lookup. GNU Bash on Ubuntu and macOS also agree that an inherited relative PWD is repaired, and that a valid absolute path containing dot components is canonicalized separately from the ordinary exported spelling. シンボリックリンクの途中補完と完全一致を区別する。PWD の実体、論理パス、エクスポート値を別々に調べ、POSIX 起動では変数値も正規化する。
- The remaining unmeasured refactors and unsupported vi transaction operations are explicitly indicated in the ledger. 性能上の仮説を採用しなかった箇所、vi の操作単位をまたぐ繰り返しと undo などには未対応の範囲がある。

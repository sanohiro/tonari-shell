# Runtime review, round three / 第3回実行系監査

**Follow-up to R3-EXEC-16, R3-JOB-05, R3-BOOT-01 and C-PERF-01.** The partial dispositions below describe the #60 snapshot. The shared executor now grows its own bounded stack and the release suite checks 3,000 evals, 5,000 function calls, 512 sourced files and mixed calls with observable results on return. #60 時点で残したネイティブスタック依存と、今回も維持する構文・算術の制限は区別する。[Current behavior](compatibility.md#nested-evaluation-and-active-shell-settings--入れ子実行と特殊変数)

Bash comparisons use GNU Bash 5.3.20 and the ee9287c baseline on macOS arm64. Each row identifies its source boundary and current disposition. “Open” indicates a remaining difference. The regression driver uses temporary directories and test-owned children. [Runtime checks](../tests/review_r3_runtime.py)

比較対象は macOS arm64 の GNU Bash 5.3.20 と基準コミット ee9287c。各行の「対応」「一部」「保留」「仕様」「参照」は修正済み、一部修正、残存差、維持した設計、別項の検証を表す。再現試験は一時ディレクトリに限定した。

Run `python3 tests/review_r3_runtime.py /path/to/tonari` and repeat with the reference Bash. The optional --bench mode prints medians for word evaluation, child polling and redirection. The source report skips C-BUG-01 and C-BUG-15.


## Verification / 検証

The macOS arm64 distribution build and GNU Bash 5.3.20 pass all 32 contract tests. The 32-case runtime differential driver passes against GNU Bash 5.3.20 and Ubuntu GNU Bash 5.2.21. The native Rust suite passes 98 tests. The stopped-job comparison checks each completion order with two test-owned children. The foreground PTY check reads command-produced markers after the stopped listing, resumed listing and interrupt status, and verifies the foreground process group returns to the shell. The flat status expansion at a low stack budget is verified by a synthetic guard address.

自分で生成した子プロセスで SIGINT、SIGQUIT、停止ジョブを検証した。停止ジョブと兄弟の終了順を固定し、両順序で印を照合した。プロセス置換の wait -n を一度消費した後も、通常の wait は終了状態を取得できる。リダイレクト内での作業ディレクトリ変更は、親で外部の /bin/pwd -P を使って検証した。通常の Bash モードと POSIX モードは文書化されたシグナル処理の差を保持する。各表で日本語の見出しは原報の指摘を示し、太字の判定と英語の説明が今回の結論を示す。

An explicit relative hash survives a directory change. An external run by command -p in POSIX mode records the default-path hash in the parent even when a dynamic redirect executes in its child. / 明示した相対 hash は cd 後も保持し、command -p の標準パス探索結果は動的リダイレクト時にも親へ記録する。

POSIX mode retains redirection-before-assignment for an ordinary utility. With a dynamic redirection on an external utility, the prefix expression also runs in that child. GNU Bash 5.3.20 with --posix expands the prefix first and retains its arithmetic side effects in the parent. Tests cover POSIX redirection ordering and parent-directory isolation.

POSIX モードで外部コマンドに動的リダイレクトがあると、前置代入の右辺も子で評価する。GNU Bash 5.3.20 の --posix では前置代入が先に評価され、算術の副作用が親に残る。

A failed redirection on a compound pipeline stage supplies a process status. The parent runs ERR once if the pipeline fails in an eligible context. A command that fails inside an already executing body can separately run its inherited ERR action. GNU Bash 5.3.20 can invoke the parent action twice when the final stage is parenthesized, even when that stage succeeds and only an earlier stage fails under pipefail. Tonari deliberately reports the pipeline failure once. / パイプライン要素を開始する前のリダイレクト失敗は、その要素の終了状態になる。親は失敗したパイプラインに対して ERR を一度実行する。開始済みの本体内で失敗したコマンドには、継承した ERR が別に適用される。

### Wait lifecycle / 終了状態の寿命

Both witnesses start a child that exits 7. The first value combines the exit status with a check that `wait -p` identified the expected PID. A value of 1 is a match.

| Witness / 操作 | ee9287c | GNU 5.2.21 | GNU 5.3.20 | Candidate / 今回 |
| --- | --- | --- | --- | --- |
| Background job: selected `wait -n -p`, selected `wait -n`, ordinary `wait` | 7:1, 7, 7 | 7:1, 127, 7 | 7:1, 7, 7 | 7:1, 127, 7 |
| Process substitution: selected `wait -n -p`, ordinary `wait` | 7:1, 7 | 127:0, 7 | 7:1, 7 | 7:1, 7 |

The intermediate revision 8ccefc5 produced 7:1, 127 for the second case on Linux. The regression check now covers the ordinary wait after the one-shot notification. / 中間版ではプロセス置換に対する通常の wait まで 127 になっていた。通知を消費した後も、子の終了状態を取得できることを検証した。

## R3-EXEC

| ID | Source / 対象 | Disposition and evidence / 検証結果 |
| --- | --- | --- |
| R3-EXEC-01 | `src/parser.rs` | **対応** · 関数定義に含まれる語の複製・解放のスタック使用量<br>Fixed. WordParts uses shared copy-on-write parts and iterative final release. The function witness reaches cloning, expansion and removal on a bounded tree. |
| R3-EXEC-02 | `src/eval.rs` | **対応** · リダイレクト付きの `( … )`・`[[ … ]]`・`(( … ))` が失敗しても、`set -e` で終了せず ERR トラップも実行しない<br>Fixed. Arithmetic and conditional reports run inside their redirections. Failure of a parenthesized list reaches the parent after restoring its descriptors. |
| R3-EXEC-03 | `src/main.rs` | **対応** · 非対話シェルが前景の子を待っている間に SIGINT を受けると、子が SIGINT を処理して正常終了してもシェルが死ぬ（bash の wait-and-cooperative-exit がない）<br>Fixed by mode. ForegroundInterrupt records INT and the child's terminating signal separately. Explicit traps and inherited ignores retain their dispositions. POSIX mode keeps its previous behavior. |
| R3-EXEC-04 | `src/execute/prepare.rs` | **対応** · 前景の子がシグナルで死んだときの報告（`Terminated: 15 …`）が、ループのリテラル経路・遅延リダイレクト経路・サブシェル `( )` で出ない<br>Fixed. Literal loop, named descriptor and explicit subshell paths now call wait_foreground with the command location. |
| R3-EXEC-05 | `src/execute.rs` | **対応** · パイプライン段と `&` の子で、`trap … EXIT` 付きのリダイレクトを戻してから EXIT トラップを実行する（bash は戻さない）<br>Fixed by mode. GNU-compatible mode keeps terminal-stage redirections through EXIT. POSIX mode restores the final command’s local redirections first. A redirection around an explicit parenthesized subshell covers its EXIT action in both modes. Tests cover asynchronous and piped commands, a function, and invocation as sh. [POSIX.1-2024 trap](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#trap) |
| R3-EXEC-06 | `src/execute/prepare.rs` | **対応** · 前置代入の `+=` が、整数属性と大文字小文字変換の属性を無視して単純な連結になる<br>Fixed. Temporary append evaluates integer addition and applies case conversion. Plain prefix assignment keeps its untyped value. |
| R3-EXEC-07 | `src/execute/prepare.rs` | **対応** · 前景の `( … )` に付けたリダイレクトの語を親シェルで展開する（`$((x+=1))` や `${y:=…}` が親に残り、`$BASHPID` が親の PID になる）<br>Fixed. named_fd::run launches the explicit subshell before expanding or installing redirects. Its process owns the effects. |
| R3-EXEC-08 | `src/execute/builtin.rs` | **仕様** · ループの中のサブシェルで `break`・`continue` を実行すると、独自の文言を出してサブシェルを 1 で終える（bash は経路ごとに違うが、どれも続行して 0）<br>Retained. The external-case matrix loop/14 and test_subshell_loop_control_reports_failure require a diagnostic and status 1 if loop control crosses the subprocess boundary. |
| R3-EXEC-09 | `src/execute/redirect.rs` | **対応** · リダイレクトの退避コピーを fd 3 から確保するので、本体の中の `[ -e /dev/fd/3 ]` や `/dev/fd/*` のグロブから退避 fd が見える<br>Fixed. SavedFd first reserves numbers at or above ten with a low-limit fallback. Collisions use the existing private descriptor registry. |
| R3-EXEC-10 | `src/execute/external.rs` | **対応** · `#!` のインタープリタが存在しないスクリプトを、127「No such file or directory」と報告する（bash 5.3 は 126「bad interpreter」）<br>Fixed. A missing interpreter on an executable script produces its own diagnostic and status 126. |
| R3-EXEC-11 | `src/execute/redirect.rs` | **対応** · FIFO を開くリダイレクトで待っている間は trap が実行されず、TERM トラップで抜けられずにハングする<br>Fixed. A trapped signal interrupts the blocked FIFO open. A returning action retries the open, while exit or return propagates through descriptor restoration. The FIFO test writes only after the handler confirms delivery. |
| R3-EXEC-12 | `src/execute/external.rs` | **対応** · シェルの実行ファイルが消えた後は、shebang のないスクリプトが 127「No such file or directory」になる（対話シェルと trap の設定中）<br>Fixed for ordinary script execution. Linux reexec uses /proc/self/exe. When the macOS image pathname disappears, a dedicated child reenters after closing close-on-exec descriptors and resetting caught dispositions. The disposable executable test checks the caller’s hash and depth. Recursive interpreter reentry, active editor previews and dynamic-loader environment changes still require an executable image. |
| R3-EXEC-13 | `src/execute/process_substitution.rs` | **対応** · 非対話シェルのプロセス置換の子が SIGINT・SIGQUIT を無視しない<br>Fixed. Noninteractive process substitution with job control off uses the async INT and QUIT dispositions. |
| R3-EXEC-14 | `src/execute/here_input.rs` | **対応** · 64 KiB を超えるヒアドキュメント（一時ファイル経路）の stdin に O_NONBLOCK が付いたまま子へ渡る<br>Fixed. After checking the opened inode, temporary here-document readers clear O_NONBLOCK. |
| R3-EXEC-15 | `src/traps.rs` | **対応** · 非対話シェルが SIGQUIT で死ぬ（bash は posix モードでも常に SIGQUIT を無視する）<br>Fixed by mode. Ordinary noninteractive execution catches QUIT internally so image replacement restores the default; POSIX mode retains its default disposition. |
| R3-EXEC-16 | `src/main.rs` | **一部** · 関数再帰と eval の入れ子の許容深さが、既定のスタックで bash の 1/6 程度にとどまる<br>Partial. Pseudo-trap snapshots no longer carry three inline sigaction records through function calls. Native stack depth remains platform and build dependent. |
| R3-EXEC-17 | `src/execute/prepare.rs` | **対応** · 外部コマンドのリダイレクト語に置換・算術・`${x/…}` があると、そのたびに Session 全体を clone する<br>Fixed. External redirection expansion runs after fork for ordinary and ordered POSIX execution, avoiding a full Session clone and process-state leakage. |
| R3-EXEC-18 | `src/execute/process_substitution.rs` | **対応** · プロセス置換の未回収 PID を、文を 1 つ実行するたびに WNOHANG で全件 waitpid する<br>Fixed. Scope cleanup always drops its endpoints and polls pending children once per observed child-event generation. |
| R3-EXEC-19 | `src/execute.rs` | **対応** · よく使う `cmd >/dev/null 2>&1` と `cmd &>/dev/null` が posix_spawn 経路に乗らず、シェル全体を fork する<br>Fixed for a verified /dev/null open followed by descriptor copies. Spawn and its fallback apply the copies in order. |
| R3-EXEC-20 | `src/execute/hash.rs` | **対応** · PATH で `.` が先にあるのに後方の絶対パスで hash した後、`.` に同名コマンドができても古い hash を使い続ける（bash の HASH_CHKDOT がない）<br>Fixed. When PATH passes . before finding a program, hash hits recheck ./name for execution and hash -t. BASH_CMDS retains the recorded path. |
| R3-EXEC-21 | `src/execute/hash.rs` | **対応** · PATH に相対要素があると、cd で絶対パスのエントリまで hash 表から消え、`hash -t` の表示も bash と違う<br>Fixed. Absolute entries and explicit relative mappings survive cd. An automatic relative result that vanished is searched again. hash -t qualifies a live relative PATH result. An explicit hash can still run on returning to its original directory. |
| R3-EXEC-22 | `src/execute/hash.rs` | **対応** · 引数のない `hash -t` の診断が bash と違う<br>Fixed. The missing operand of hash -t identifies the option requiring a command name. |
| R3-EXEC-23 | `src/execute/builtin.rs` | **一部** · `pwd`、ヒアドキュメント、`/dev/tcp`、`coproc` などの診断に Rust の `(os error N)` が漏れ、bash の前置き（`write error:`、`error retrieving current directory:`）もない<br>Partial. IO errors in execution, pwd, network redirects, and here-documents now use os_message. Context and prefixes still depend on the builtin. |
| R3-EXEC-24 | `src/execute/builtin.rs` | **対応** · `return` の範囲外エラーの文言が bash と違う<br>Fixed. The return diagnostic now uses the Bash spelling of the quoted builtin. |
| R3-EXEC-25 | `src/execute/redirect.rs` | **対応** · リダイレクトの診断で、bash は元の語（`$fd`、`$f`、`{w}` の変数名）を出すが、tonari は展開後の値を出すか語を出さない<br>Fixed. Nonliteral redirect operands retain their spelling for ambiguous redirects and duplication errors. A failed named assignment uses its variable name. |
| R3-EXEC-26 | `src/execute/redirect.rs` | **対応** · 範囲外の fd へのリダイレクト（`99999>/dev/null`）の診断が `PATH: cannot redirect` になる（bash は `N: Bad file descriptor`）<br>Fixed. A failed dup2 after open reports the destination descriptor and system error. |
| R3-EXEC-27 | `src/execute/named_fd.rs` | **対応** · `{a[-9]}>file` の添字エラーで、名前と 2 行目の診断が欠ける<br>Fixed. A failed subscript assignment closes the allocated fd and identifies the target in both diagnostic lines. A private-file witness checks both messages. |
| R3-EXEC-28 | `src/execute/named_fd.rs` | **対応** · `{var}>&-` が前後に空白を含む変数値（`" 3 "`）を拒否する<br>Fixed. Closing a named descriptor trims whitespace before validating its nonnegative numeric value. |
| R3-EXEC-29 | `src/execute/coprocess.rs` | **仕様** · `NAME`・`NAME_PID` が readonly のとき、bash は警告だけ出してコプロセスを起動する（状態 0）が、tonari は起動せずに 1 を返す<br>Retained. The shell checks readonly coprocess control variables before launch, avoiding a running process without writable control bindings. |
| R3-EXEC-30 | `src/execute/coprocess.rs` | **対応** · fd 上限が小さい（`ulimit -n` ≤ 11 程度）と `coproc` が起動できない<br>Fixed. Coprocess allocation can retain the original nonstandard pipe ends when both high allocation ranges fail. |
| R3-EXEC-31 | `src/execute/builtin.rs` | **一部** · `exec` の失敗診断が bash と違う（PATH で見つからないとき `exec: NAME: not found` にならず、相対パスを絶対化しない）<br>Partial. exec distinguishes an unresolved bare command and renders a relative explicit executable as an absolute pathname. |
| R3-EXEC-32 | `src/execute/builtin.rs` | **対応** · `exec` のオプション誤りの診断が bash と違い、usage 行も出ない<br>Fixed. Missing -a operands and invalid exec options identify the flag and print the usage line. |
| R3-EXEC-33 | `src/execute/builtin.rs` | **対応** · `exec` が execve の段階で失敗して非対話シェルが終了するとき、bash は EXIT トラップを実行しないが tonari は実行する<br>Fixed. A failed image replacement that terminates the shell discards EXIT. A command-search failure still follows ordinary shell exit. |
| R3-EXEC-34 | `src/execute.rs` | **一部** · `jobs` やシグナル報告のジョブ名で、展開を含む語が文字列 `command` に置き換わり、引用符・前置代入・リダイレクト・コプロセスの本体が落ちる<br>Partial. Job labels use the parsed source including expansion spelling, assignments and redirects. Coprocess labels still omit their body. |
| R3-EXEC-35 | `src/execute/external.rs` | **一部** · shebang のないスクリプトを起動したとき、スクリプトの中で BASH_SUBSHELL が 0 になり、親の hash 表も引き継がない（bash は fork したシェルの状態を引き継ぐ）<br>Partial. In-process ENOEXEC reentry inherits subshell depth and the hash table. Fresh-image paths, including the optimized command-substitution spawn, cannot inherit that table. |
| R3-EXEC-36 | `src/execute/external.rs` | **対応** · shebang のないスクリプトの「バイナリ判定」が、最初の改行より後の NUL でも実行を拒否する（bash は 1 行目に NUL があるときだけ拒否する）<br>Fixed. The fallback checks the first line for NUL and performs binary-header detection separately. |
| R3-EXEC-37 | `src/execute/prepare.rs` | **仕様** · POSIX モードの `-c` で、特殊組み込みの前置代入が readonly エラーになったときの終了コードが bash（127）と違う<br>Retained. A readonly assignment error is a failed assignment. Bash's -c-specific choice of 127 would report the command-search status. |
| R3-EXEC-38 | `src/execute.rs` | **対応** · `-c` で起動したとき、サブシェルやコマンド置換の中の `$-` から `c` が消え、`set -m` の `m` と `[[ -o monitor ]]` も変わる<br>Fixed. Subshells preserve the command-string and monitor option bits. Process-group control separately tracks ownership of the inherited setting. |
| R3-EXEC-39 | `src/execute/builtin.rs` | **対応** · 複合コマンド（`{ }`・`if`・`while`）のリダイレクトが失敗したとき、PIPESTATUS を 1 に変え、`!` も適用する（bash はどちらもしない）<br>Fixed. Compound redirect setup failures preserve PIPESTATUS and bypass negation. The next statement still observes failure. |
| R3-EXEC-40 | `src/execute.rs` | **対応** · PATH を unset した状態で見つからないコマンドを実行すると、`command_not_found_handle` を呼んでしまう（bash は呼ばずに 127）<br>Fixed. Both paths selecting command_not_found_handle test the effective PATH unset state. |
| R3-EXEC-41 | `src/execute.rs` | **対応** · `command_not_found_handle` の中で設定した EXIT トラップが、フックの子プロセスの終了時に実行される（bash は実行しない）<br>Fixed. The missing-command subprocess discards an EXIT action installed by the hook before exiting. Its ordinary output and status are preserved. |
| R3-EXEC-42 | `src/execute/builtin.rs` | **対応** · 定義にリダイレクトを持つ関数を `&` で起動すると、最後の外部コマンドで SHLVL を減らさない<br>Fixed. A function-definition redirection now carries asynchronous tail execution into its brace group. Literal and dynamic output filenames preserve SHLVL, while an ordinary foreground call keeps the parent level. |
| R3-EXEC-43 | `src/input/eval.rs` | **参照** · `--help` を処理するのは `eval` だけで、ほかの組み込みは引数として解釈するため、`let --help` が変数 `help` を書き換える<br>Cross-reference. The builtin audit owns centralized --help handling. |
| R3-EXEC-44 | `src/execute.rs` | **対応** · `copies` の判定が先頭のリダイレクトしか見ないため、`External::new` を作っては捨てる<br>Fixed. The spawn gate checks the full list of descriptor copies, avoiding preparation for an unsupported tail. |
| R3-EXEC-45 | `src/execute.rs` | **一部** · 1 回の外部コマンドで `builtin()` を 2〜3 回評価し、パイプラインの段では hash 済みの名前に stat と access を最大 3 回行う<br>Partial. Ordered execution reuses the first command-prefix lookup. Other selectors and pathname checks remain on their respective launch paths. |
| R3-EXEC-46 | `src/execute/prepare.rs` | **一部** · 単純コマンドの各語と動的な case パターンを、実行のたびに Part の木ごと複製する<br>Partial. Cloning a compound word increments its shared reference count. Mutation on expansion still copies the immediate parts as needed. |
| R3-EXEC-47 | `src/execute/builtin.rs` | **仕様** · echo・printf を「親で描画してよいか」の判定が 6〜8 か所に分散し、printf 書式の許可条件が 3 通りある<br>Retained. Capture, pipeline and redirected rendering have different write bounds, callback eligibility and output error contracts. |
| R3-EXEC-48 | `src/execute.rs` | **対応** · 「語が副作用なしで親で展開してよいか」の判定が 4 系統あり、動的変数の除外リストが食い違う<br>Fixed in scope. Process identity and random parameters share one predicate. Eliminating a full substitution frame additionally excludes frame-sensitive variables such as LINENO. |
| R3-EXEC-49 | `src/execute/fd.rs` | **仕様** · スクリプトの読み取り fd などの内部 fd が 10 番から割り当てられ、`{var}>` が 11 番以降になる<br>Retained. Bash guarantees an available named descriptor at least ten. Private descriptors use high available numbers and relocate on collisions. |

## R3-JOB

| ID | Source / 対象 | Disposition and evidence / 検証結果 |
| --- | --- | --- |
| R3-JOB-01 | `src/parser.rs` | **対応** · 関数定義に含まれる語の複製・解放のスタック使用量<br>Fixed. See R3-EXEC-01 for shared ownership and iterative destruction of words. |
| R3-JOB-02 | `src/main.rs` | **対応** · 非対話シェルが前景の子を待っている間に SIGINT を受けると即座に死ぬ。子が SIGINT を処理して正常終了しても、bash のように続行しない（WCE がない）<br>Fixed by mode. See R3-EXEC-03. The regression sends signals only to the positive PIDs of the shell and child created for the test. |
| R3-JOB-03 | `src/eval.rs` | **一部** · coproc が生きている間、文ごとに全ジョブの全子へ waitpid する（実行中のジョブ数 N に対して超線形）<br>Partial. Coprocess refresh skips the waitpid scan without a new child generation. The live PID lookup still scans job entries. |
| R3-JOB-04 | `src/jobs/builtins.rs` | **対応** · `kill`、`jobs`、`disown`、`fg`、`bg` が、実行のたびに全ジョブの子を 1 つずつ waitpid で poll する（実行中のジョブ数に対して超線形）<br>Fixed for unchanged jobs. jobs, bg, fg, disown and kill refresh their table once per child-event generation. Explicit waits poll according to their own mask. |
| R3-JOB-05 | `src/session/functions.rs` | **一部** · 関数再帰と eval の入れ子の許容深さが、bash 5.3 の約 1/6<br>Partial. See R3-EXEC-16. Native stack and FUNCNEST are separate limits. |
| R3-JOB-06 | `src/jobs.rs` | **一部** · ジョブ指定の解析が bash と違う（`%+1`、`%-1`、`%+x`、`%--`）。解決する対象の表も組み込みごとに違い、`kill` が別のジョブに届く<br>Partial. A signed-looking %+ or %- prefix selects its marker consistently. Inherited listings and waitable jobs have different ownership. |
| R3-JOB-07 | `src/jobs/builtins.rs` | **対応** · 終了済みで未報告のジョブに `kill %N` を送ると、独自の診断（`could not signal target`）で 1 を返す<br>Fixed. A completed ungrouped job needs no signal. A completed managed job reports ESRCH using its former group number, avoiding delivery to a reused ID. |
| R3-JOB-08 | `src/eval.rs` | **対応** · 非対話シェルでも `set -mb` の非同期終了通知を文の境目で stderr に出し、後の `jobs` の出力から消える<br>Fixed. Boundary notifications require an interactive shell. A script may still collect a completed job with jobs. |
| R3-JOB-09 | `src/traps.rs` | **対応** · if や while の条件の中で処理された trap では、`set -e` と ERR trap が無効になる（条件の文脈を引き継ぐ）<br>Fixed. Trap execution saves the enclosing tested_depth and establishes its own test context. |
| R3-JOB-10 | `src/traps.rs` | **対応** · 同時に保留された複数の trap が入れ子で走り、実行順が bash と逆になる<br>Fixed. Signals already pending run in signal-number order. A different signal arriving inside a trap can nest before the interrupted action resumes. Tests cover both delivery orders. |
| R3-JOB-11 | `src/jobs.rs` | **一部** · EXIT trap だけを設定しているとき、前景コマンドの実行中に届いた SIGTERM などで即座に終了しない<br>Partial. A single foreground child with an EXIT watch uses a masked wait on termination. Managed job-control paths still have separate ownership rules. |
| R3-JOB-12 | `src/startup.rs` | **対応** · `. file >/dev/null` の中で `exit` すると、EXIT trap をリダイレクト中の fd と source のスコープのまま実行する<br>Fixed. Sourced-file exit unwinds its scope and redirections. A function keeps its dynamic EXIT context. |
| R3-JOB-13 | `src/jobs.rs` | **対応** · 停止中のジョブがあるとき、Ctrl-D による終了の警告が、間にコマンドを挟んでも 2 回目には出ず、停止中のジョブごと終了する<br>Fixed. The stopped-job warning distinguishes a second EOF from an intervening command and an explicit exit. |
| R3-JOB-14 | `src/traps.rs` | **対応** · 非対話シェルが SIGQUIT で死ぬ（bash は常に SIGQUIT を無視する）<br>Fixed by mode. See R3-EXEC-15. |
| R3-JOB-15 | `src/traps.rs` | **対応** · `set -mb` のまま CHLD に trap（`trap '' CHLD` を含む）があると、文ごとの全ジョブ poll に戻る<br>Fixed. Boundary notifications only run interactively. An explicit CHLD handler updates child generation while preserving trap accounting. |
| R3-JOB-16 | `src/jobs/builtins.rs` | **対応** · 引数なしの `wait` が、開始前に死んでいたバックグラウンドジョブのシグナル終了を報告する（`-c` では bash にない出力）<br>Fixed. No-operand wait in a command string skips notifications for jobs already done when the call starts. |
| R3-JOB-17 | `src/jobs/builtins.rs` | **対応** · ジョブ指定の診断の文言が bash と違う（`bg` と `disown` で現在のジョブがないとき、`%?str` と `%str` が曖昧なとき）<br>Fixed. bg and disown name the current job for a missing default operand. Ambiguity messages identify the pattern and failed job specification. |
| R3-JOB-18 | `src/jobs/builtins.rs` | **対応** · `wait -n` と `wait -p` の診断が bash と違う（数値の PID、`%` なしの名前、オプションの誤り、readonly の変数）<br>Fixed. Wait classifies unrecognized IDs separately and diagnoses missing option arguments, invalid options and a readonly -p destination. |
| R3-JOB-19 | `src/jobs/builtins.rs` | **対応** · 停止中のジョブを `wait` するとき、bash が出す警告を出さない<br>Fixed. Ordinary wait reports the stopped-job warning; wait -f retains its termination-only behavior. |
| R3-JOB-20 | `src/traps.rs` | **対応** · trap の実行中に届いた同じシグナルが、ハンドラーの直後ではなく、外側の次のコマンドの後まで遅れる<br>Fixed. dispatch checks the live pending bitset after each action. |
| R3-JOB-21 | `src/traps/wait_mask.rs` | **対応** · `wait` の途中で致死シグナル（EXIT trap 用の暗黙のハンドラー）を受けると、EXIT trap の `$?` が 128+sig になる<br>Fixed. The interrupted statement uses the status from before an implicitly terminated wait when entering EXIT. |
| R3-JOB-22 | `src/eval.rs` | **対応** · SIGPIPE が保留されたときの EXIT trap の `$?` が、最内のコマンドではなく、外側の文の直前の status になる<br>Fixed. The outer evaluator preserves the innermost Flow::Exit status for a terminating broken pipe. |
| R3-JOB-23 | `src/eval/timing.rs` | **対応** · TIMEFORMAT の精度指定が 3 桁で頭打ちになる（bash 5.3 は 6 桁、マイクロ秒まで出す）<br>Fixed. TIMEFORMAT accepts six fractional digits based on elapsed or CPU microseconds. |
| R3-JOB-24 | `src/eval/timing.rs` | **対応** · TIMEFORMAT の不正な書式文字の診断の文言が bash と違う<br>Fixed. The TIMEFORMAT diagnostic quotes the invalid character before the reason. |
| R3-JOB-25 | `src/traps/signals.rs` | **対応** · `SIGEXIT` を EXIT として受け付ける（trap と kill -l）<br>Fixed. SIGEXIT is rejected. EXIT remains a valid pseudo-signal. |
| R3-JOB-26 | `src/jobs/builtins.rs` | **対応** · `%` のない数字だけのジョブ指定に対する「leading `%'」の警告を出さない<br>Fixed. The jobs, fg and bg selectors diagnose operands with a missing percent sign. |
| R3-JOB-27 | `src/eval.rs` | **対応** · `time` の報告と ERR trap の順序が bash と逆。関数内の `time return` でも報告を出す<br>Fixed. A timed leaf calls ERR before reporting its duration. A nonlocal function return suppresses that timing report. |
| R3-JOB-28 | `src/traps.rs` | **対応** · シグナル、ERR、DEBUG の trap のアクションの xtrace が `+` のまま（bash は eval と同じく 1 段深い `++`）<br>Fixed. An action for a signal, DEBUG, ERR or RETURN increments and restores trace depth. |
| R3-JOB-29 | `src/jobs/builtins.rs` | **対応** · 停止中のカレントジョブを kill した後の終了一覧で、`+` と `-` の印が bash と違う<br>Fixed. When a formerly stopped job finishes, both marks reset to jobs alive after that reap cycle. If its sibling completed first, both final rows are unmarked. If the sibling completed later, it keeps +. The previous baseline showed − and + for both orders. |
| R3-JOB-30 | `src/traps.rs` | **対応** · `trap -P` の使用法メッセージが bash と違う<br>Fixed. Missing -P operands and simultaneous -p/-P have separate diagnostics. |
| R3-JOB-31 | `src/jobs/builtins.rs` | **対応** · `kill -l -1` がエラーになる（bash はシグナル表を出して 0）<br>Fixed. kill -l -1 prints the active signal table. |
| R3-JOB-32 | `src/jobs/builtins.rs` | **対応** · `kill -l` が擬似シグナル名（ERR、DEBUG、RETURN）を受け付けない。擬似シグナルの列挙が trap 側と補完側で別々にある<br>Fixed. Signal listing uses shell pseudo-signal numbers; completion shares the names. |
| R3-JOB-33 | `src/jobs.rs` | **対応** · 対話シェルで前景ジョブを Ctrl-C で止めると、"^C" の後に改行がなく、次のプロンプトが同じ行に出る<br>Fixed. A real SIGINT termination in the foreground group starts a new prompt line when the terminal echoes input. An ordinary status 130 leaves the cursor alone. |
| R3-JOB-34 | `src/traps.rs` | **対応** · `stop_for_terminal` が `raise` の戻り値（-1）を errno として扱う<br>Fixed. stop_for_terminal captures errno before restoring the signal disposition after a failed raise. |
| R3-JOB-35 | `src/eval.rs` | **参照** · 照合順序のハンドル（RANGE_HANDLE）を文の先頭でしか同期しないので、同じ文の中で変えた LC_ALL や LC_COLLATE が範囲式に効かない<br>Cross-reference. Pattern handling now synchronizes the active locale during parameter operations and pathname matching. See PAT-11 and B-BUG-20. |
| R3-JOB-36 | `src/eval.rs` | **対応** · `for ((…))` のヘッダーで起きた算術エラーだけ、診断に `((: ` が付かない<br>Fixed. Arithmetic for-header errors carry the (( context. Additional arithmetic token wording is tracked in the language review. |
| R3-JOB-37 | `src/jobs.rs` | **対応** · サブシェルとコマンド置換で、`$-` から `c` と `m` が消え、`[[ -o monitor ]]` も off になる<br>Fixed. See R3-EXEC-38. |
| R3-JOB-38 | `src/eval.rs` | **一部** · 評価ループの io::Error の診断に、Rust の "(os error N)" と文脈のない文言が出る（pipe、fork、EMFILE、coproc）<br>Partial. execution_error and coprocess handling format system errors consistently. Individual setup calls retain separate context. |
| R3-JOB-39 | `src/input/eval.rs` | **対応** · 複数行の trap 文字列は解析結果がキャッシュされず、発火のたびに再解析される<br>Fixed for complete word-only action lines. TrapLines caches the parsed physical statements and rechecks parser settings before each line. A handler that enables aliases falls back to the regular reader before its next line. General shell syntax uses the per-command cache. |
| R3-JOB-40 | `src/eval.rs` | **対応** · DEBUG trap 付きの算術 for で、反復ごとに `format!("(({}))", expr.trim())` を作る<br>Fixed. A OnceCell per expression lazily retains its DEBUG label across loop iterations. |
| R3-JOB-41 | `src/traps.rs` | **仕様** · trap の action を実行するたびに `pipe_status` を clone する<br>Retained pending measurement. Trap code can read the interrupted PIPESTATUS; moving it out without a visible replacement would change results. |
| R3-JOB-42 | `src/eval.rs` | **一部** · 単純コマンドの語と case の語を、実行のたびに Part 木ごと複製する<br>Partial. See R3-EXEC-46. |
| R3-JOB-43 | `src/eval.rs` | **仕様** · `dispatch`（借用）と `run_command`（所有）が、variant ごとの分岐をほぼ二重に持つ<br>Retained. Owned and borrowed dispatch share the statement evaluator and differ in how they consume nodes. A shared arm must avoid forcing a deep clone. |
| R3-JOB-44 | `src/jobs.rs` | **一部** · ジョブ指定の解決が 3 系統（`select`、`select_job`、`list_position`）と `report_missing` に分かれ、意味が少しずつ違う<br>Partial. Marker parsing is consistent across the two job tables. Inherited jobs remain listable but are not waitable by the forked interpreter. |
| R3-JOB-45 | `src/jobs/builtins.rs` | **一部** · fg と bg が、operand の解析、ジョブの選択、診断を別々に実装している<br>Partial. Missing defaults now agree across fg and bg. Foreground terminal transfer and multioperand background operations remain separate. |
| R3-JOB-46 | `src/eval.rs` | **一部** · `Command` の分類の match が `eval.rs` に 3 つあり、含める種類が少しずつ違う<br>Partial. Failure classification now recognizes the redirected subshell wrapper. Stack sampling and pipeline publication have different criteria. |
| R3-JOB-47 | `src/traps.rs` | **一部** · SIGCHLD 関係の静的状態が 4 つ重なり、意味の境界が分かりにくい<br>Partial. Child generation serves notification and nonblocking polling. Counted SIGCHLD actions remain independent of kernel signal coalescing. |
| R3-JOB-48 | `src/traps.rs` | **仕様** · trap 実行中の状態が、bool 4 個と `running` のビット集合と `current_action` に散っている。`debug`、`returning`、`error` が同じ手順を 3 回書いている<br>Retained. Signal actions now serialize dispatch. Pseudo-traps keep distinct recursive invocation and function-inheritance contracts. |
| R3-JOB-49 | `src/eval.rs` | **対応** · `run_for` で、DEBUG trap と xtrace の見出しを出す処理が select 用と for 用に二重にある<br>Fixed. For and select use one trace-header operation while retaining distinct nameref assignment semantics. |
| R3-JOB-50 | `src/traps.rs` | **一部** · シグナルの処分の設定に `libc::signal` と `set_disposition`（sigaction）が混在している<br>Partial. Terminal signal handling and failed exec restore previous dispositions. A few child-only defaults and ignores use signal(). |
| R3-JOB-51 | `src/jobs.rs` | **対応** · `Job::wait` の 2 つの `.unwrap()` が、ループ条件と WNOHANG の暗黙の不変条件に頼っている<br>Fixed. Job::wait handles an absent waitable process and conditional nonblocking waits without unwrapping a signal mask or child selection. |

## C-BUG

| ID | Source / 対象 | Disposition and evidence / 検証結果 |
| --- | --- | --- |
| C-BUG-02 | `src/execute/builtin.rs` | **参照との差を確認** · 非数値引数の `exit abc` がシェルを終了せず後続コマンドを継続実行してしまう<br>Reference mismatch. GNU 5.3.20 also continues after a nonnumeric exit operand in the tested -c script. |
| C-BUG-03 | `src/jobs/builtins.rs` | **対応** · `wait -n [pid...]` が完了済み PID を消費せず何度でも同じ PID を返し続ける（ワーカープールで無限ループ）<br>Fixed as a one-shot completion event. Both background jobs and process substitutions deliver a selected wait -n event once. Ordinary wait PID still retrieves the cached final status. GNU Bash 5.3.20 repeats an ordinary background completion, and GNU 5.2 handles selected process substitutions differently. |
| C-BUG-04 | `src/execute/coprocess.rs` | **参照との差を確認** · 短命な `coproc` が終了すると読み取り前に毎文の `coprocess::refresh` が `COPROC[0]` を閉じ `COPROC` 配列を即座に unset してしまう<br>Reference mismatch. A short named coprocess followed by foreground sleep leaves both array and PID variable unset on GNU 5.3.20. The descriptor can be duplicated while the process is live. |
| C-BUG-05 | `src/execute/process_substitution.rs` | **対応** · 複数のプロセス置換 `tee >(cmd1) >(cmd2)` で後続の子プロセスが先行プロセス置換のパイプ FD を閉じずに継承し EOF 遅延・デッドロックを起こす<br>Fixed. New substitution children close sibling endpoints from the current command scope and retain endpoints supplied to an outer function. |
| C-BUG-06 | `src/execute/builtin.rs` | **対応** · `trap '' CHLD` または親から `SIGCHLD=SIG_IGN` を継承した状態で `exec cmd` すると `SIGCHLD=SIG_IGN` が引き継がれない<br>Fixed. exec exposes an ignored CHLD to the executable and restores the shell's prior disposition if image replacement fails. |
| C-BUG-07 | `src/execute/builtin.rs` | **対応** · `break` / `continue` が `--` オプション終端を受け付けずエラー・シェル強制終了になる<br>Fixed. break and continue use the common status-operand option terminator. |
| C-BUG-08 | `src/execute/prepare.rs` | **参照との差を確認** · 外部コマンドのリダイレクト内でプロセス置換を起動したとき `$!` (`last_background`) が親シェルに反映されない<br>Reference mismatch. Both shells leave parent last_background unset for external redirection process substitution. A parent builtin has different visibility. |
| C-BUG-09 | `src/jobs/builtins.rs` | **仕様** · 引数なしの `wait` が未完了のプロセス置換すべてを待たず `$!` の 1 個しか待たない<br>Retained. No-operand wait includes background jobs and the last process substitution when that substitution supplied the last background PID. |
| C-BUG-10 | `src/jobs/builtins.rs` | **参照との差を確認** · `set -m` 下で `-f` なしの `wait -n` が停止ジョブ（`SIGSTOP`/`SIGTSTP`）を返さずステータス 127 で失敗する<br>Reference check. A stopped test-owned child returned 127 and left -p unset with both Tonari and GNU 5.3.20. Tonari wait -nf waits for that child to continue and terminate. |
| C-BUG-11 | `src/traps.rs` | **対応** · `shopt -s extdebug` で `DEBUG` トラップが 2 を返した際の擬似 `return` が `source`/`.` スクリプト内で機能しない<br>Fixed. A DEBUG action returning 2 under extdebug can return from a sourced file. |
| C-BUG-12 | `src/eval.rs` | **対応** · `for` / `select` のループ変数エラー（readonly・不正識別子等）で `set -e` と `ERR` トラップが発火しない<br>Fixed to the reference. A readonly header obeys errexit and POSIX fatal errors. GNU Bash 5.3.20 runs no ERR action for this particular assignment failure. |
| C-BUG-13 | `src/execute/hash.rs` | **対応** · `hash` と `PATH=` プレフィックスに 3 つの Bash 非互換バグ（一時 `PATH=` で全ハッシュ消去、`hash -r cmd` が `cmd` を無視、無効化ビルトインをハッシュ不能）<br>Fixed. hash -r with a name rebuilds it; disabled builtins may be explicitly hashed. GNU 5.3.20 does clear the ordinary hash table for an external command's temporary PATH. |
| C-BUG-14 | `src/execute/builtin.rs` | **参照との差を確認** · `shopt -s execfail` 下で `exec /nonexistent 3</dev/null` が失敗したときリダイレクトが永続化されず復元されてしまう<br>Reference mismatch. Both shells restore a temporary fd 3 input after a failed exec with execfail enabled. |
| C-BUG-16 | `src/execute/redirect.rs` | **対応** · `set -C` (`noclobber`) で既存の読み取り専用ファイルや壊れたシンボリックリンクへの `>` リダイレクトが誤ったエラーメッセージを出す<br>Fixed. An existing noclobber target whose permitted-device check fails with ENOENT or EACCES reports the overwrite failure. |
| C-BUG-17 | `src/subshell.rs` | **参照との差を確認** · nofork コマンド置換 `${ set -e; }`（`inherit_errexit` 無効時）で本体内の `set -e` / `set +e` が終了時に上書き消滅する<br>Reference mismatch. Both shells restore the caller's errexit setting after the tested current-shell substitution, including an explicit set change in its body. |
| C-BUG-18 | `src/subshell.rs` | **参照との差を確認** · POSIX 非対話モードの `$(<$var)` 高速経路が単語分割・`ambiguous redirect`・グロブ展開をバイパスする<br>Reference mismatch. GNU 5.3.20 in POSIX mode reads an unquoted stored filename containing a space on this file-capture path. |
| C-BUG-19 | `src/execute/lookup.rs` | **一部** · `type -aP` がハッシュ済みコマンドを二重出力する / `executable_mode` が `eaccess` ではなく実 UID の `access` を使っている<br>Partial. faccessat uses effective identities for execute eligibility. GNU 5.3.20 also prints the cached path plus the search result for type -aP. |
| C-BUG-20 | `src/execute/named_fd.rs` | **対応** · 非ジョブ制御時の 3 経路（`named_fd::run`・ループキャッシュ `run_literal`・フォアグラウンドサブシェル `launch_list`）で `wait_foreground` ではなく `wait` を呼んでおり、シグナル異常終了メッセージが出力されない<br>Fixed. See R3-EXEC-04. |
| C-BUG-21 | `src/execute/external.rs` | **対応** · `ENOEXEC` スクリプトフォールバックの NUL 検査が最初の改行以降（先頭 128B 全体）まで検査し、2 行目にバイナリを含む自己展開シェルスクリプトを誤拒否する<br>Fixed. See R3-EXEC-36. |
| C-BUG-22 | `src/traps.rs` | **一部** · `EXIT` トラップ登録時の `TERMINATING` 処理が (1) WCE に違反し SIGINT を処理した子プロセスの後に親を終了させ、(2) 関数内 `EXIT` トラップの明示 `exit N` を握りつぶす<br>Partial. Foreground INT cooperation is mode-specific. An explicit exit in a function's EXIT action can override the implicit terminating signal. |
| C-BUG-23 | `src/eval/select.rs` | **対応** · `select` ループ変数の代入が nameref を解決せず、POSIX 非対話モードの readonly エラーで終了しない<br>Fixed in scope. Select assigns through a nameref and preserves the declared target attributes. For retargets the reference. POSIX readonly failure exits through the shared loop-header check. |
| C-BUG-24 | `src/jobs.rs` | **対応** · 対話ジョブ制御シェルが `SIGTTIN`/`SIGTTOU` を無視/捕捉しておらず、バックグラウンド端末操作やシグナルでシェル自身が停止する<br>Fixed. The interactive job controller catches terminal input/output stop signals along with TSTP. Children reset catches and preserve inherited ignores. |
| C-BUG-25 | `src/execute/coprocess.rs` | **仕様** · `coproc` で nameref 名を指定したとき配列名と `*_PID` 変数名が食い違う<br>Retained the documented naming rule. Descriptors go in the referenced array, and the literal coprocess name determines its PID variable. GNU Bash 5.3.20 changes the PID name depending on whether the array already existed. A pipe handshake verifies both cases while the coprocess is live. |
| C-BUG-26 | `src/execute.rs` | **対応** · (1) `lastpipe` 最終ステージの `exec < file` が終了時に復元され無効化される / (2) `wait -n notapid` が `status 127` + `"no such job"` を返す（`wait` 本体は `status 1` + `"not a pid or valid job spec"`）<br>Fixed. Lastpipe retains a permanent stdin replacement. GNU returns 127 for an invalid wait -n operand and distinguishes malformed text from a missing job. |

## C-PERF

| ID | Source / 対象 | Disposition and evidence / 検証結果 |
| --- | --- | --- |
| C-PERF-01 | `src/traps.rs` | **一部** · 疑似トラップに 152B `libc::sigaction` × 3 を埋め込み、さらに巨大 match 群と `PreparedCommand` が LLVM インライン合体して 1 段あたり ~9.8KB 消費している<br>Partial. Synthetic trap entries no longer carry physical sigaction values. Depth above the platform-specific stack boundary remains unsupported. |
| C-PERF-02 | `src/execute.rs` | **仕様** · Linux で全 `pipe()` 呼び出しごとに `F_GETPIPE_SZ` + `F_SETPIPE_SZ(128KB)` の 2 余分 syscall と余分カーネルページ確保が発生<br>Retained pending Linux-native measurement. Increasing pipe capacity changes data-throughput workloads as well as small pipelines. |
| C-PERF-03 | `src/execute.rs` | **一部** · 通常のファイルリダイレクト（`< file`, `> file`, `>> file`, `2>&-`）付き外部コマンドが `posix_spawn` を使えず毎回 `fork()` している<br>Partial. A verified device and trailing duplicates can use spawn. Arbitrary FIFO and file opens stay in a child because spawn can block startup of the next stage or repeat a side effect on fallback. |
| C-PERF-04 | `src/execute/external.rs` | **一部** · コマンド置換 `$(ext)`（`ReplaceShell`）やプレフィックス代入 `FOO=1 ext` ごとに `environ` 全走査＋`BTreeMap`＋`CString` 再構築が発生、キャッシュヒット時も O(E) 文字列比較<br>Partial. Prefix and replacement launches share a second environment cache keyed by the final exported delta, including SHLVL. A hit skips inherited environ scanning and remarshal. Comparing the delta is still linear in exported bindings. |
| C-PERF-05 | `src/jobs.rs` | **一部** · `Jobs::poll()` が全ジョブ・全 detached PID に個別の `waitpid(pid, WNOHANG)` を発行しており、N ジョブ回収が O(N²) syscall になる<br>Partial. The child-event generation skips unchanged tables without stealing status from substitution owners. One event can still require a full scan. |
| C-PERF-06 | `src/execute/prepare.rs` | **対応** · 外部コマンドの動的リダイレクト展開ごとに `Session` 全体（全変数・関数・エイリアス・ハッシュ・補完・ジョブ）を丸ごと `session.clone()` している<br>Fixed. External redirect isolation no longer relies on a cloned Session. |
| C-PERF-07 | `src/execute/builtin.rs` | **仕様** · `read <<<`（毎回 `pipe2` + `close`×2 = 3 syscall）、`echo >&2` / `echo > file` / `: > file`（毎回 `fcntl(F_DUPFD)` + `close` = 2 syscall）が `EMFILE` 検査だけのために無駄な syscall を連発している<br>Retained. A high RLIMIT_NOFILE does not establish free descriptor capacity. The reservation checks protect established failure and restoration behavior. |
| C-PERF-08 | `src/eval.rs` | **仕様** · ループ内の毎文実行ごとに `Location` (`Rc<str>` + `Aliases`, 48B+) を `clone()` している<br>Retained pending measurement. Location shares source and alias metadata; a trap can keep the interrupted location beyond dispatch. |
| C-PERF-09 | `src/execute/redirect.rs` | **対応** · macOS の `${ ...; }` (`capture_stdout`) が毎回 `libc::tmpfile()` で APFS 上に一時ファイル作成＋削除＋`fcntl`＋`fclose` を行っている（かつ `TMPDIR` 無視）<br>Fixed in scope. Captures create private unlinked files in the shell TMPDIR; Linux attempts O_TMPFILE there first. A durable duplicate of captured stdout may outlive the substitution, so a general backing-file pool would alias independent outputs. |
| C-PERF-10 | `src/execute/here_input.rs` | **対応** · macOS で 16KB 超〜64KB 以下の here-doc / here-string が 1 回目の部分書き込みで即パイプを破棄し `/tmp` 一時ファイル（6 syscall + FS 操作）へフォールバックする<br>Fixed. The medium-document path continues a partial nonblocking write until success or WouldBlock; an incomplete private pipe is discarded. |
| C-PERF-11 | `src/execute.rs` | **一部** · `spawn_redirected` 失敗時の `External` 再構築、`connect_pipe` の毎回 `Vec` 確保、`run_ordered` の `scan_prefix` 重複呼び出し、`Jobs::finished` (最大 4096 件) と `FinishedStatuses::take` の O(N) 線形走査<br>Partial. Ordered prefix scans and unsupported copy detection do less work. Completed PID histories remain bounded and fallback launch may still build another External. |
| C-PERF-12 | `src/execute.rs` | **仕様** · `set -x` 毎行での `BASH_XTRACEFD` 再パース＋`fcntl(F_GETFD)`、および `PrivateFile::track`/`is_private` の毎回線形走査＋`retain`<br>Retained pending measurement. Descriptor reuse and relocation invalidate cached descriptor numbers, so xtrace qualification remains dynamic. |

## R3-BOOT

| ID | Source / 対象 | Disposition and evidence / 検証結果 |
| --- | --- | --- |
| R3-BOOT-01 | `src/main.rs` | **一部** · 再帰の深さ上限（スタック予算）が bash 5.3 より大幅に浅い。シェル内で `ulimit -s` を下げると、再帰していないトップレベルのコマンドまで失敗する<br>Partial. Lowering the soft limit permits flat scalar and status expansions even inside the guard reserve. A synthetic stack-floor unit verifies this without lowering the process limit. Recursive syntax still uses the physical guard; see EXEC-16. |
| R3-BOOT-07 | `src/main.rs` | **仕様** · スタック境界を取得できないと `STACK_FLOOR = usize::MAX` になり、すべてのコマンドが「nesting limit exceeded」で失敗する（fail-closed）<br>Retained pending a portable bound. If both kernel and pthread bounds are unavailable, an assumed floor can lie outside mapped memory. Native targets in this check reported their physical bounds. |
| R3-BOOT-16 | `src/main.rs` | **対応** · `ulimit -s unlimited` で起動すると、深さの予算は 8 MiB に固定され、有限の大きな値（64 MiB など）より浅くなる<br>Fixed. Unlimited soft stack uses the measured mapping bound, avoiding an artificial advantage for larger finite limits. |

## R3-HIST

| ID | Source / 対象 | Disposition and evidence / 検証結果 |
| --- | --- | --- |
| R3-HIST-26 | `src/jobs/builtins.rs` | **対応** · `kill -l` が擬似シグナル名（ERR、DEBUG、RETURN）を受け付けない。擬似シグナルの列挙が trap 側と補完側で別々にある<br>Fixed. See R3-JOB-32 for pseudo-signal numbering and completion names. |

## Cross-cutting findings / 横断項目

| ID | Source / 対象 | Disposition and evidence / 検証結果 |
| --- | --- | --- |
| X-BUG-01 | src/execute/prepare.rs, src/execute/named_fd.rs | **対応** · 外部コマンドのリダイレクトは子で展開する。The cwd witness changes directory inside a redirect and checks the physical parent directory with /bin/pwd -P. A copied Session previously shared that process state. |
| Y-PERF-03 | src/traps.rs | **一部** · 明示的な EXIT 監視の子側解除は保持する。watch_exit(false) restores each saved disposition directly. Inspection rules out a query-and-reset pair for every watched signal on this path. An immediate ordinary spawn relies on exec to reset caught handlers. Native shell children still require real resets. |
| Y-PERF-04 | src/main.rs | **仕様** · musl の初回起動時にはカーネルのマッピングを参照する。STACK_FLOOR caches the computed address across control structures. Linux musl reads its maps once per interpreter thread, then after an explicit stack-budget update. The fallback pthread API reports only the current mapped main stack. |
| Y-PERF-07 | src/execute/hash.rs, src/execute/prepare.rs | **一部** · 外部リダイレクトの Session 全体の複製を削除した。Dynamic external redirects avoid the Session clone. The command hash retains its ordered BTreeMap for stable listing and predictable name lookup. The runtime microbenchmark measures redirect execution with 1,500 shell variables. |

## Runtime timings / 実行時間

Apple silicon macOS distribution builds, one warmup and nine process samples with rotated shell order. Medians include startup. The six workloads are defined in the runtime regression driver. Repeat with its --bench --compare options. / 同一の macOS 向け配布ビルドで、実行順を入れ替えながら測定した中央値（起動時間込み、単位 ms）。

| Workload / 対象 | ee9287c | Candidate / 今回 | GNU Bash 5.3.20 |
| --- | ---: | ---: | ---: |
| word | 6.975 | 7.639 | 24.572 |
| jobs | 5.582 | 4.888 | 19.035 |
| redirect | 39.450 | 40.454 | 47.193 |
| environment | 27.372 | 27.321 | 46.793 |
| multiline trap | 6.234 | 5.918 | 19.748 |
| EXIT | 3.722 | 4.000 | 22.501 |

Child polling improved against ee9287c. The nested-word workload slowed and the dynamic redirect workload remained above two thirds of Bash time. These timings describe the listed workloads on this machine. / ジョブ監視では基準版より短縮した。入れ子の語の処理は基準版より遅く、動的リダイレクトは Bash の 2/3 という目標に達していない。

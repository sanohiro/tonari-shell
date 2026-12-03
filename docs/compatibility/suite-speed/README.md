# Shell suite and process audit / シェル試験とプロセス起動の検証

2026-12-03. The native host was a MacBook Air M1 running macOS 27.2.1. Both platforms used GNU Bash 5.3.20. Linux x86-64 ran in a disposable, unprivileged Docker container on the M1. Treat elapsed times from emulation and single-pass suite times as observations for locating work. The interleaved macOS release samples support the optimization decisions. [Native benchmark record](../../benchmarks.md#launch-status-speed)

| Evidence | What each row records |
|---|---|
| [Upstream cases](upstream-cases.tsv.gz) | All 11,079 yash POSIX cases and 4,659 Oils and bensch cases, including fast, failing and skipped cases. The prior native ratios and union of previously observed source IDs come from the published macOS/Linux records. A separate column holds fresh tracing for 342 yash cases in 11 affected fixtures. Fourteen skipped rows have no historical observed site. Join yash by fixture and line because titles can contain temporary paths. |
| [Implementation paths](paths.tsv) | For each of the 64 probe locations, the current Rust function, the operation and the decision about redundant work. Probe 60 now selects line history navigation explicitly. The token navigation implementation in the same file has a method of the same name. |
| [Bash features](bash-features.tsv.gz) | All 1,438 entries in the manual/interface audit and the available timing or sample limitation. The runner identified 1,005 distinct workloads. Three samples each for whole-process, started and batch modes where available. Interface-only entries and index rows can lack runnable witnesses. |
| [GNU regression drivers](gnu-drivers.tsv) | The same 85 ordinary GNU Bash 5.3 drivers before and after the changes. The separate export-function driver is identified by the upstream comparison runner. Golden match in 26, different in 48 and inconclusive reference in 11. The candidate retained the pre-audit driver verdicts, shell exit results and per-diff outcomes. |
| [Published external benchmarks](external-workloads.tsv.gz) | All 147 published ShellSpec, fumiyas, unixwin, luish and GNU Hello cases. Each row names the current source functions and gives the outcome of the original harness on macOS. ShellSpec has both controller orders and a separate one-iteration correctness witness. The other suites used one measured trial per shell. These exploratory samples overlapped other QA work. |
| [Exit observations](exit-cases.tsv.gz) | 342 inputs, exact delivery, script, raw return code, printable stdout and stderr presence for each shell on macOS. The equivalent Linux comparison had the same 339 matches and three diagnostic-only differences. Both streams are captured immediately after exit. The table stores stderr presence only. |
| [Focused timings](native-ms.tsv) and [workloads](workloads.json) | Nine retained block samples and the exact `-c` string for each operation. Cells can be empty when a build was outside a rotation. |

The 1,438 feature verdicts agreed across the pre-optimization, fitted-cache and final builds. The final build has 928 direct matches, 5 intentional differences, 24 stderr differences, 48 other differences and 2 inconclusive controls. The other 431 rows describe interfaces, reference availability, defaults or index entries. Native release validation passed 719 Python shell test methods (6 skips) and 121 Rust tests. The Linux shell run had 29 failures across 16 methods and 8 skips, with the same failure names and counts as the pre-audit build. Native child-state checks matched in 176 combinations. The separate text-executable matrix covered 16 dispatch routes and a 9,000-entry command hash. [Behavior, intentional differences and test sources](../../compatibility.md#launch-status-speed)

The first `run-read` control reached the timeout in a container without an init process. GNU's `read2.sub` starts a background child in each of 2,001 iterations. Repeating with Docker `--init` let the whole driver finish on both builds and both shells. The Bash control differed from its expected timing output on two lines. All ten `read*.sub` files were also invoked independently. The `read1.sub` difference is Tonari's UTF-8 input contract, including invalid byte delimiters. Tonari preserves an escaped trailing space in a field. The two-variable and one-variable witnesses and GNU's input trimming are documented in the earlier source review. [GNU source follow-up](../bash-source-review/follow-up.md)

The final macOS executable had SHA-256 `c2f8412b1d29958d3c3f0afcd6a271f6b6477f35086bbd8974caba2afe3fb595` and the Linux executable `f6bb1755397cebe8701373f91df48adc70650736437340931bc86388750de74a`. Both full upstream inventories ran once again with these executables. The earlier yash results came from `bc46c79` and the earlier external grades from `89ba5e8`. The final yash run had 11,033 passes, 30 failed expectations, 1 unexpected pass, 14 skips and 1 interrupted controller. Replaying the entire 180-case SIGCONT fixture three times passed all 180 each time, including the interrupted case `sigcont4-p.tst:8149`. Both the original result and the retry remain in the table.

Thirty-three external cases changed verdict between the two full runs. They were repeated with three trials on the final build. In Oils `background/7`, 10, 20 and 30 ms sleeps can complete out of order under contention. All three replays passed and the wait statuses were 3, 2 and 1 even in the original failing sample. The remaining retry differences were an invalid UTF-8 substitution in `builtin-printf/26` and an associative-array slice order in `array-assoc/21`. For the latter both shells produced the same six lines and the upstream grader failed both. The bensch `jobs after completion` control had variable reference output. The case ledger preserves the full-run grades and these repeat observations.

ShellSpec's empty body, missing `print` and macOS `expr substr` were unavailable. The original `/bin/true` fumiyas case was unavailable on this host. The runner separately measured the available `/usr/bin/true`. The GNU Hello integration checked the generated configuration, ran `make check` and verified the built program's output. Configure remained above the two-thirds target. With concurrent QA activity its one sample was 40.79 s for Tonari and 43.73 s for Bash. [Upstream runner and reproduction](../../../tools/ci/external-shell.sh) · [Earlier native multi-run review of each workload](../../external-shell-review.md)

最終バイナリで yash 11,079件と Oils・bensch 4,659件を再実行した。yash の SIGCONT で1件コントローラが途切れたため、その試験を含む180件を独立に3巡し、全件が毎回合格した。追加の既存ベンチ147項目では未実行の4項目も理由とともに収録した。GNU Hello はビルドと実行結果まで確認し、configure は目標未達として残した。

2回の全件実行で判定が揺れた外部試験33件も3回ずつ再試験した。Oils の並列ジョブは出力順が崩れた回にも各 PID の終了値が正しかった。再現する差として、不正な UTF-8 を含むコマンド置換と、両シェルが同じ順に返しても上流の期待順と合わない連想配列スライスを記録した。

各行で、どの試験をどの版・環境で動かしたか、期待値を満たしたか、どの処理を通るかを確認できる。過去の両実機の経路と今回の追跡を別列にした。短い試験・速い試験・スキップも収録した。Linux は M1 上のエミュレーション。速度の採否には M1 の配布条件で交互に測った値を使った。GNU の `run-read` は init 付きで再試験し、後半を含む10本も個別に実行した。Bash 自身の出力が上流期待値と異なるため、このドライバの参照判定は保留としている。

## Reproduction / 再現

Use the release binary and pinned fixture revisions in the existing suite instructions. The yash controller requires a disposable prepared checkout. Specify the same Bash executable for the feature audit and timing. Unzip the case tables with `gzip -dc` and read them using a TSV reader. Scripts, output and case titles can span physical lines. [yash setup](../yash-posix/) · [Oils and bensch setup](../external-shell/) · [GNU driver](../../../tests/compat/upstream.py)

```sh
python3 tools/ci/yash-posix.py "$YASH_CHECKOUT" "$OUT/yash" --runs 1 \
  --tonari "$TONARI" --bash "$BASH53" --inventory docs/compatibility/yash-posix/macos-15.tsv.gz
python3 tests/compat/audit.py --bash "$BASH53" --tonari "$TONARI" --source "$GNU_BASH_SOURCE" > "$OUT/audit.json"
python3 tests/compat/bench.py --audit "$OUT/audit.json" --bash "$BASH53" --tonari "$TONARI" \
  --runs 3 --batch-runs 3 --warmups 0 --suite-runs 1 > "$OUT/timed.json"
REFERENCE_BASH="$BASH53" python3 tests/shell.py "$TONARI" -q
```

For a focused timing, read the selected string from `workloads.json` and invoke each executable with `--noprofile --norc -c` in a temporary working directory. Set `HOME` and `TMPDIR` to that directory, `LC_ALL=C` and `PATH=/usr/bin:/bin`. Write an executable `plain` containing `echo ok` plus LF, and `line32768` containing `entry-`, 32,762 ASCII `x` bytes and LF. Check exit, stdout and stderr before keeping a sample. The exit matrix uses an executable `plain` containing `exit 29` plus LF, a mode-0644 `denied` containing `exit 9` plus LF and a mode-0755 `interp` whose shebang names the absent `/no-qa-interpreter`.

短い性能試験では同じ一時ディレクトリと環境を用意し、全実行の標準出力・標準エラー・終了状態を比較する。1ブロックごとに順番を変え、初回を捨てた9ブロックの中央値と範囲を記録した。終了試験には通常終了とシグナル終了の両方があるため、親プロセスで得た終了理由も保持する。

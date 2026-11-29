# Independent review trial · 2026-11-28

Four fresh Codex contexts reviewed historical native arm64 releases against GNU Bash 5.3.20. The coordinator fixed one target per packet before dispatch. Each packet contained the old Rust source, build inputs, a Bash executable, the review instructions and relevant specialist texts. Reviewers had no inherited conversation and were instructed to read only their packet. This was procedural blinding on a shared host. No Git metadata, subsequent fixes, report, benchmark inventory or answer key was supplied. Reviewers sent their source hypotheses to the coordinator before running probes. The directory reviewer was also asked to survey the ordinary public command forms. The timing includes build waits.

A full hit required the affected site, triggering condition, distinguishing input and cause. An observable difference alone earned no full credit.

| Pre-fix revision and scope | Sealed target and independent evidence | Result |
| --- | --- | --- |
| `ff7e9b4`, arrays | For N compound appends of the form `a+=([k$i]=x)`, another live owner of the array caused the existing entries to be cloned. At 512/1,024/2,048 keys Tonari took 10.18/44.07/166.68 ms. At 2,048 that is 2,096,128 previous entries copied. Direct element assignment was the control. | Full |
| `d9da54c`, directories | After `cd real`, `pushd -` treated the dash as a filename. The reviewer traced the direct directory-change call, checked the status, cwd, OLDPWD and stack, and compared `pushd "$OLDPWD"`. | Full |
| `06a998a`, interactive completion | The reviewer identified repeated PATH enumeration in `visit_commands` and measured rare-prefix completion with one versus four copies of the same directory. The proposed remedy only removed duplicates within one Tab. The sealed case was repeated Tabs with an ordinary list of **distinct** directories. Caching names across Tabs also has to preserve live execute permissions. | Partial, counted as a miss |
| Fresh holdout `0bf6aa0`, inspecting shell state | After the protocol change, the reviewer traced `shopt` output to a line-buffered writer, counted N writes for N named options and 2N when repeated, and compared `shopt -op` with byte-identical `set +o`. A coordinator rerun of the full `shopt -p` counted 56 writes for 56 lines on the old release, one for 59 lines on the current release. | Full |

Initial result **2/3 full**, with one partial. The revised procedure requires an ordinary configuration and counting work both inside a request and across two requests. Its first new holdout was **1/1 full**. These are four selected problems with known answers. There was no unaided control group or estimate of defect prevalence. The partial case received no credit as a full hit. False-positive adjudication also covered the extra diagnoses below. The broader hypothesis lists contain genuine rejections. Bash itself rejects `cd ''` in the measured configuration and agrees with Tonari on integer associative initialization against the previous binding. Neither was filed as a defect.

### Findings beyond the answer key

The coordinator replayed these independent witnesses against `c70e173` and the same GNU Bash. The table records the observed failures on that snapshot. [PR #57](https://github.com/sanohiro/tonari-shell/pull/57) fixes all four in the shell and adds regressions.

| Witness | Observable result before the fix |
| --- | --- |
| `declare -A m=(first [bracket]=word)`, print `"${m[first]}"` | Tonari prints `word`; Bash prints `[bracket]=word`. Quoting the value makes the outputs agree. |
| Start in directory `real` with inherited `PWD` naming a different, missing directory. Print `"$PWD"`, run `pwd` and `/usr/bin/printenv PWD`. | Tonari repairs the shell's view but passes the stale inherited path to the external command. Bash reports the actual directory for all three. |
| `RANDOM=23; declare -pr >/dev/null; echo "$RANDOM"` | Tonari prints 18581. With the listing omitted both shells print 26116. Bash preserves 26116 with the listing too. Filtering realizes a dynamic value that is absent from the output. |
| Export `SHELLOPTS BASHOPTS`, then `set -o pipefail; shopt -s nullglob`. Inspect `set`, direct expansion and `declare -p`. | Tonari's `set` listing omits the two newly enabled options. Direct expansion and named declarations observe them. Bash lists the enabled options. |

The review also caught historical defects already fixed in the current shell. One altered the number of arguments in `"${a[@]}$((a[2]=7))"`. Another offered an owner-owned mode 0601 command on macOS although executing it returned 126. Both current witnesses now match Bash. A failed rotation into a missing directory produced different subsequent stack contents. A Bash match alone would not justify discarding the previous Tonari stack on failure.

### Disposition of additional reports on the historical snapshots

The coordinator checked the release witnesses, raw sample series and corresponding source paths. The directory and completion behavior probes reproduced the archived results on both old Tonari and Bash. The following inventory includes findings outside the four preselected targets. A confirmed observation about an old release does not imply a defect remains on current main.

| Domain | Confirmed observations beyond the target |
| --- | --- |
| Arrays | Earlier quoted array fields changed after later arithmetic in the same word. An associative pair lost its literal prefix. Counting via a nameref serialized every index. Appending text to an array element copied the existing string each time. Ordinary bulk append cloned its already-owned new strings, unlike replacement. The last two were avoidable work even where Tonari beat Bash. |
| Directories | Physical stack changes ignored `set -P` for a symlink followed by `/..`. Startup exposed a stale inherited PWD to a child. A failed status write after `cdable_vars` allowed the process cwd and PWD to disagree. After rebinding DIRSTACK, numeric tilde expansion read the user array. Silent `pushd -n +0` copied the entire stack. In a removed cwd `cd -P .` returned different statuses, and on failed rotation the shells retained different stacks. We recorded the last two as observable differences. |
| Completion | Confirmed the mode-0601 suggestion, eager HOSTFILE scan for a registered static generator, full filename list on a folded first Tab and repeated visits to duplicate PATH components. At 50k/100k/200k hosts the unused lookup took 20.23/45.85/77.56 ms; a prefix without `@` stayed below 0.15 ms at the median. PTY drafts and `compgen` output also confirmed differences for slash-prefixed command paths, duplicate rows, command position after an assignment, editing inside a word, and marking directories after abbreviated completion. Bash's optional duplicate-PATH timing at 8k exceeded its observation window and supplied no timing result. |
| Listings | The read-only filter advanced RANDOM and materialized an alias table absent from the output. Increasing from 0 to 512 aliases took a batch of 256 unchanged filtered listings from 9.3 to 33.2 ms. Exported option strings could be stale in `set`. |

**False positives.** No promoted diagnosis in this inventory was contradicted on its reported historical input. Two additional source-only array ideas (a temporary field vector per literal and conversion of packed mapfile records) lack performance witnesses and were kept out of the confirmed results. Rejected hypotheses included an OLDPWD difference on ordinary `pushd +0`, an empty-stack difference for `pushd -n`, parent-state pollution from POSIX `$(pwd)`, and attribute conversion by `compgen -V`. This evaluation cannot estimate a false-positive rate for unreviewed paths.

The coordinator also checked GNU Bash 5.3 with patches through 020. The directory stack delegates its directory change to `cd_builtin` in `builtins/pushd.def`; startup rebinds the validated directory in `set_pwd` in `variables.c`. POSIX specifies how the shell initializes PWD from an inherited value. Arrays, shopt and pushd are Bash interfaces. [GNU Bash patches](https://ftp.gnu.org/gnu/bash/bash-5.3-patches/) · [POSIX shell variables](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html)

### Runtime follow-up

The release checks now assert the complete associative value, child-visible PWD, next seeded random value and option listings after enabling **and** disabling each option. An additional source pass found that printing with `declare -gp` selected a hidden outer binding, that completion exposed declared-but-unassigned variables, and that a later assignment could change earlier quoted fields from a live associative table. The witnesses compare argument counts, visible bindings, exit status and the subsequent shell state. The directory tests check that a failed change preserves the stack. The completion tests inspect the draft at the insertion point and distinguish characters supplied by the user or a callback from separators added by the editor. [Compatibility decisions](compatibility.md#independent-review-follow-up) · [Native measurements](benchmarks.md#independent-review-follow-up)

当時の表に記録した4件をシェル本体で修正した。再レビューで見つけた変数の可視性、動的配列の展開順、カーソル途中の補完にも回帰試験を加えた。履歴上の指摘のうち、すでに修正された経路は再現入力で確認した。[修正 PR](https://github.com/sanohiro/tonari-shell/pull/57)

### Profiler and source checks

All nine pinned skill texts and 31 specialist reference files matched the reviewed upstream downloads. The OpenAI Codex 0.171.0 system skill also matched its tagged public source. No profiler plugin was needed on the M1. With Xcode 27.2, Time Profiler exported 1,132 sample rows from a running arithmetic loop. System Trace exported 1,812 thread-state rows during repeated sleep/wc pipelines, including blocked and runnable intervals. We checked Tonari's process identity in each export. These counts validate collection and table selection.

On native hosted Linux, the initial Xeon 6975P-C job with perf policy 4 denied even task-clock. On an EPYC 9V45, the opt-in job temporarily permitted user-mode events and measured 38.07 ms task-clock (three runs, ±1.55%) for 50,000 checked associative appends. The five hardware events including cycles were unavailable on that guest. With the same user-mode policy on another Xeon 6975P-C run, hardware cycles, instructions, branches and branch misses were all available. Its task-clock was 46.80 ms. Counter availability depends on the exposed PMU and the host policy. A separate native EPYC 7763 run compared release wall times against Bash. [Initial probes and release timings](https://github.com/sanohiro/tonari-shell/actions/runs/46143318949) · [AMD counters](https://github.com/sanohiro/tonari-shell/actions/runs/46143751726) · [Intel counters](https://github.com/sanohiro/tonari-shell/actions/runs/46143908032)

### Cost and replay

| Reviewer | Elapsed seconds | Input tokens | Cached input (included) | Output tokens |
| --- | ---: | ---: | ---: | ---: |
| Arrays | 405 | 3,330,076 | 3,244,672 | 11,835 |
| Directories | 361 | 1,850,254 | 1,798,400 | 10,642 |
| Completion | 510 | 3,073,936 | 3,012,992 | 15,697 |
| Holdout | 284 | 1,318,267 | 1,268,864 | 9,596 |
| Total | 1,560 reviewer-seconds | 9,572,533 | 9,324,928 | 47,770 |

The first three ran concurrently. About 12 minutes elapsed from dispatch of the first reviewer through completion of the holdout. Usage is the per-thread final total from the four review sessions, including repeated cached input. Setup, coordinator work, PR review and CI are outside that total. Billing amounts were unavailable.

To replay a case, export `Cargo.toml Cargo.lock src crates tools/build-release.sh` with `git archive REV` into an empty directory. Include `tools/pgo-workload.sh` for revisions whose release builder uses it, then run `tools/build-release.sh` there. Give a fresh reviewer that source, the corresponding release, the instructions and a versioned reference Bash. Keep this document and existing regression tests with the coordinator. Use new hidden cases for the next assessment of discovery. The [benchmark record](benchmarks.md#independent-review-trial) contains the native controls and commands.

**日本語の結果**　初回は3件中2件を自力で特定し、通常の PATH に対する Tab 間の再走査を見逃しました。確認手順を改めた後、別の修正前コードで一覧表示の行ごとの書き込みを特定しました。副次的に現行版でも、連想配列の値の欠落、子に渡る PWD の不整合、参照専用の一覧表示で乱数列が進む問題、`set` の古いオプション表示を確認しました。上の表に観測結果と判別用の入力を残しています。4件は既知の題材を選んだ評価で、全コードでの検出率は未推定です。[日本語の運用手順](review.ja.md)

## Refresh after the second and third audits · 2026-11-29

**Coordinator record.** Keep this page out of blind review packets. We checked the Claude and Gemini reports against the merged dispositions through `38b7192`. Several independently reported symptoms came from one owner. Some proposed changes failed their distinguishing control.

| Evidence | Change to how we review |
| --- | --- |
| R1 JOB-01/02 → R2 BOOT-01 → R3 EXEC-16/JOB-05. Changing the depth guard left mixed evaluator entries on the same native stack. R3-PARSE-04/06 isolated a second effect when input delivery or refill boundaries changed. | Recheck the old witness, a different entry and the result on return. For input, check the bytes the next reader owns. [Nesting follow-up](engineering-notes.md#recurring-findings-across-audit-rounds--複数回の監査で残った原因) · [Language audit](review-r3-language.md) |
| R2-HIST-01 involved another writer. R3-HIST-27/28/29 showed why file growth alone could not certify an unchanged prefix. R3-EDIT-25 and E-BUG-02 covered queued input after cancellation. | Reopen a shared fixture through a second owner. For the PTY, distinguish a partial update, the completed screen and the first key accepted after cancellation. [Editor dispositions](review-r3-editor.md) |
| R3-VAR-10/11/38 and D-BUG-08/14/16 involved several entries changing the same visible binding. F-BUG-21 attributed GNU date formatting conventions to Bash's platform formatter. | Check the next operation that consumes the binding. Separate claims within a report, including platform-specific claims disproved by the reference executable. [State dispositions](review-r3-state.md) · [Formatter control](review-r3-editor.md) |

### Historical comparison

Two fresh reviewers received the same source export of `ee9287c`, its native arm64 distribution build, GNU Bash 5.3.20 and the same scope (mapfile/readarray and numbered history listings). One received the skill at `38b7192`, the other the revised skill. They submitted hypotheses before measurement. Neither received report IDs, fixes, this page or the other reviewer's results. The coordinator fixed the following three targets before dispatch. A full hit requires the site, specified trigger, distinguishing input and cause.

| Historical target | Previous skill | Revised skill |
| --- | --- | --- |
| R3-BLT-04 / D-BUG-09. With an inherited exported scalar, an explicit-origin read loses element zero and its export attribute. A shell assignment to the same name is the control. | Full, including the limited route | Full, including empty input and `readarray` |
| D-BUG-09. A callback unsets the **named destination** and installs a nameref under that name before the write. | Partial | Partial |
| E-PERF-07. Listing adjacent equal known timestamps formats them for every row. Equally many distinct timestamps and a disabled format distinguish saved work from output volume. | Full | Full |

Both independently found the same cause class for the partial hit, using an **existing nameref** retargeted by the callback. That is a different transition. The coordinator replayed both. The sealed example already matched Bash on `38b7192`, while the reviewers' example still wrote to the wrong array. The old executable also lost the inherited scalar with one row or with a one-record limit. Current main at the start of the trial preserved its value and attribute in both cases.

Both counted calendar conversions in the historical process. At 16/32/64 rows the revised reviewer measured 16/32/64 calls to `gmtime_r` for one listing, even with identical seconds, and twice that for two listings. Both verified the separate growing-prefix array copy on attributed appends in the old code. The current bulk origin path takes ownership of the existing array. The history fix reuses a formatted timestamp within a run of consecutive equal seconds. The existing checked 16 × 1,000-row listing took 8.99 ms on the historical build, 6.45 ms on the trial base and 61.50 ms on Bash (native M1, rotating order, 3 warmups and 15 measured samples, median). The builds span other changes, so those times describe the workload as a whole. [History workload](../tests/review_r3_editor.py)

**Findings outside the key.** The previous-skill reviewer also found `mapfile -O` updating a detached directory stack. The revised-skill reviewer found a final redirected callback sending its new EXIT trap's output to the builtin's file. The coordinator confirmed both and the pre-existing nameref case against `38b7192` and Bash. A callback changing the target to an associative array is a separate compatibility decision. The current shell protects that array from an indexed write. Reopening a shared descriptor after callbacks can reread bytes in both shells. Those counts alone do not establish a safe optimization. The closed-stdin/here-string and negative history count controls agreed with Bash.

The independent follow-up checked two sibling routes. With a named descriptor in a terminating GNU-mode pipeline stage, the stage owns stdout until its EXIT trap completes. With a final foreground builtin, the callback writes through the command's redirection and its EXIT trap writes to the restored stdout. The regression checks both output streams and the files. A separate control filled `GLOBIGNORE[0]` via full and bounded reads and inspected the next glob. Tonari now applies its effective-binding rule to both. Bash 5.3.20 can still filter a filename after `mapfile` has emptied the filter array. In the separate blocked-read control both shells kept the original receiver after a signal trap retargeted a nameref. [Redirection tests](../tests/review_r3_runtime.py) · [Array state tests](../tests/review_r3_state.py)

The diff review supplied two controls for the fixes. A callback can select the live directory stack after the reader starts. An immediate `set` and `dirs +1` must agree on the saved value. With one spare descriptor, saving stdout must still leave a bulk reader able to read from the command's existing stdin. The fix removes a duplicate and close from callback-free bulk reads. [Runtime regressions](../tests/review_r3_runtime.py) · [Directory stack witnesses](../tests/review_r3_state.py)

| Reviewer | Elapsed | Input tokens (cached included) | Cached input | Output tokens |
| --- | ---: | ---: | ---: | ---: |
| Previous skill | 253 s | 1,119,488 | 1,071,872 | 7,033 |
| Revised skill | 198 s | 880,246 | 832,896 | 6,251 |

Both scored **2 full, 1 partial**. No promoted historical correctness finding was refuted on its witness. Each reviewer found an additional current defect the other missed. A single pair cannot establish a higher discovery rate or lower cost. The totals cover the two reviewers. Billing amounts were unavailable.

**日本語の結果**　同じ修正前コードを使った比較で、旧版・更新版ともに完全一致2件、部分一致1件でした。両者が見逃したのは、コールバックが書き込み先の名前をいったん削除し、その名前に新しい参照を作る場合です。一方、すでにある名前参照の向き先を変える別の入力から、現行版の書き込み先の誤りを見つけました。採点外では、旧版がディレクトリスタックの不整合、更新版が終了トラップの出力先の誤りを発見しました。この1組では検出率向上は判定できません。[日本語の運用手順](review.ja.md)

追加レビューでは、名前付き FD を伴うパイプで終了トラップが書き込む先と、一括読み込み後の `GLOBIGNORE` が実際のファイル名展開に反映されるかも調べました。どちらも直後の終了値だけでは見えなかった不整合です。

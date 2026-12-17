# Startup and execution / 起動と実行性能

<a id="sibling-rank"></a>
## 2026-12-17 · Sibling ranking and history blocks / 同一親の候補順位と履歴の走査

Apple M1, macOS 27.2.1, APFS, native arm64 PGO via `sh tools/build-release.sh`.
44c92a9 → 74813d2 → 8539319. Private xterm-256color PTYs under Python 3.14,
three warmups then rotating binary order. Key to visible result in ms,
median/p95. Both scripts check the accepted arguments. These are Tonari
bindings and journal completion, without a GNU Bash equivalent. Linux unmeasured.

```sh
python3.14 tools/bench_reuse.py "$base" "$new" --runs 31
python3.14 tools/bench_picker.py "$base" "$new" --runs 21 --files 20000
python3.14 tools/bench_reuse.py "$new" "$base" --runs 25
```

The first trial (5e033af, 2,182,720 B, 1,972,868 B of machine code)
searched only basenames after excluding the shared parent. With 23 runs
of the first command, matching all report suffixes fell from 1.150 to
0.756 ms, but narrowing to the last file rose from 0.281 to 0.456 ms.
In 13 picker runs the late match also rose from 0.298 to 0.489 ms.
Keep the full string for the substring search and use the known offset
only when ranking hits. Slash queries and parent matches retain full
path ranking.

初回案では親を除いて短い名前だけを検索した。全件一致は速くなったが末尾の1件に
絞る操作が両方の試験で遅くなった。部分文字列の検索はフルパスのままにして、
一致後の順位付けに限り親を省く。親に一致する検索やスラッシュを含む検索では
元の順位付けを使う。

| Case / 操作 | Base | First block scan (74813d2) |
|---|---:|---:|
| 16k unrelated rows, first Tab | .463/.570 | .222/.351 |
| Repeat Tab | .409/.549 | .173/.313 |
| Tab after file replacement | .464/.559 | .231/.377 |
| 20k suffix hits | 1.175/1.371 | .616/.922 |
| Filter footprint delta KiB | 48/64 | 48/64 |
| Narrow suffix to one | .291/.351 | .270/.602 |
| Open 20k choices | 9.852/10.979 | 9.860/10.562 |
| Late file match | .296/.371 | .290/.339 |
| 2,001 repeated history rows, Tab | .504/.577 | .487/.554 |
| 2,001 distinct history rows, Tab | 1.036/1.251 | 1.006/1.120 |

Reversing the order reproduced the first Tab (.462 → .222), repeat
(.401 → .172), replacement (.460 → .226) and all-hit gains (1.150 →
.593). Narrowing was .273/.329 → .264/.366. Its p95 was higher in
both trials. In 101 additional runs the same narrowing was .282/.413 → .272/.346.
No speedup claimed for narrowing or opening. File size
2,182,720 → 2,182,736 B (+16), `__text` 1,972,996 → 1,973,020 B (+24).
Both link only libSystem. Retain the small increase above the 2 MB
guideline for faster broad ranking, sparse journal scans and correct
selection at the page and journal boundaries.

順序を逆にしても初回、反復、履歴差し替え後の Tab と全件一致で改善を確認。
1件へ絞る操作は両試行とも p95 が上がった。展開と1件への絞り込みは高速化と
みなさない。全体は16バイト増え維持目安を超えるが、検索と履歴走査の改善に加え
ページと履歴の境界で正しい候補が選べるため採用した。

For mixed histories, replace every fourth, 32nd or 256th padding record
with a quoted word in complete batches. All runs still check the argument
after replacing the journal. At 74813d2 a block with quotes but no search
term paid for a full reverse search before falling back to individual rows.
Check quotes first at block level. The per-row search still prefers the
literal position to distinguish metadata from the command.

```sh
python3.14 tools/bench_reuse.py "$base" "$new" --mixed --runs 21
```

4、32、256行ごとに引用符付きの履歴を混ぜた。74813d2 では検索語がない
範囲を最後まで逆検索した後、引用符のために各行を再検索していた。範囲全体では
引用符を先に調べ、各行ではメタデータとコマンドを区別するため検索語の位置を
優先する。

| First Tab / 初回 Tab | Base | 74813d2 | Base rerun | 8539319 |
|---|---:|---:|---:|---:|
| Quoted every 4 | .762/.881 | .824/1.088 | .813/1.555 | .837/3.206 |
| Every 32 | .505/.658 | .580/1.336 | .522/.663 | .532/.589 |
| Every 256 | .459/.544 | .382/.438 | .486/.784 | .363/.654 |

Final 8539319 against 44c92a9 on the original commands above.
2,182,736 B (+16), `__text` 1,974,612 B (+1,616), libSystem only.
The distribution is still above the 2,000,000 B maintenance guideline.

| Case / 操作 | Base | Final |
|---|---:|---:|
| First Tab | .452/.558 | .221/.249 |
| Repeated Tab | .400/.476 | .175/.260 |
| Tab after replacement | .469/.515 | .246/.369 |
| All suffix hits | 1.124/1.276 | .596/.767 |
| Filter delta KiB | 48/64 | 64/64 |
| Narrow to one | .272/.338 | .267/.302 |
| Open 20k choices | 9.887/11.159 | 9.828/10.687 |
| Late match | .295/.316 | .289/.327 |
| Repeated history Tab | .500/1.179 | .480/.580 |
| Distinct history Tab | 1.067/1.344 | 1.032/1.416 |

With reversed order the first Tab fell from .467 to .218 ms and all
suffix hits from 1.187 to .625 ms. The footprint increase while filtering
was again 48 → 64 KiB at the median. This measures the edit, not idle
memory. Prioritize the measured latency reduction.

順序を入れ替えても初回 Tab と全件一致の改善は再現した。絞り込み操作中の
メモリ増分の中央値は48から64 KiB になった。待機時の測定ではない。
今回は応答速度の改善を優先した。

With `tools/bench_reuse.py "$new" "$base" --mixed --runs 81` first Tab
was .731/.836 → .740/.884 (every 4), .498/.623 → .524/.685 (every 32)
and .456/.517 → .351/.404 (every 256). Dense quotes still cost
9–26 µs at the median. The 3.206 ms p95 did not repeat. Keep the change
for sparse searches and avoid caching prior results across file changes.

逆順81回でも引用符が多いと初回 Tab の中央値は9〜26 µs 遅い。p95 の
3.206 ms は再現しなかった。該当行が少ない場合の改善が大きいため採用し、
ファイル変更をまたぐ結果の再利用は行わない。

<a id="completion-reuse"></a>
## 2026-12-17 · Argument history and picker indices / 引数履歴と候補番号

Apple M1, macOS 27.2.1, local APFS, arm64 PGO via `sh tools/build-release.sh`.
Base bae655b → 54cd7a1. File size 2,182,720 B each. `__text` 1,970,972 →
1,972,996 B. Only libSystem linked. Python 3.14, xterm-256color private
PTYs, three warmups and rotating order. Tonari-specific operations.
Times from key to visible marker, median/p95 in ms. Linux unmeasured.

For arguments, populate 16,000 unrelated rows then one `save --model amber`.
Measure Tab twice after the visible hint, then replace the file with an
equal-sized journal ending in green before the third Tab. The filter test
starts from Ctrl-S after opening file choices. Type report, sample the
change in live footprint, prepend the last filename number, then check
the submitted argument. 19 runs with 20,000 files.

| Case / 操作 | Base | Candidate |
|---|---:|---:|
| First Tab | 1.725/1.871 | .446/.510 |
| Repeated Tab | 1.728/2.115 | .399/.450 |
| Tab after rotation | 1.699/2.020 | .455/.511 |
| All suffix matches | 1.275/2.083 | 1.135/1.262 |
| Filter delta KiB | 192/192 | 48/64 |
| Narrow to last | .306/2.253 | .274/2.271 |

Reversed the order with `tools/bench_reuse.py "$new" "$base" --files 20000 --runs 41`
at f0ff7d8 with explicit argument boundaries. In base → candidate order
the medians were 1.756 → .455, 1.685 → .405, 1.744 → .465, 1.177 → 1.131,
192 → 48 KiB and .271 → .271 ms. The memory delta covers filtering only.
実行順を逆にした41回でも、初回と再度の Tab と絞り込み中の追加メモリの差を確認した。

At 5k/10k files, median broad filter time was .342/.617 → .325/.598 ms,
footprint delta 144/208 → 64/48 KiB. The 5k candidate p95 was noisy at
8.154 ms. Single-rank results write N indices instead of 2N. At 20k that
saves 160,000 logical bytes on arm64, independent of allocator page reuse.
Mixed ranks still keep both orders. The separate 2,001-row repeated and
distinct history controls (15 runs) took .539/.659 → .481/.966 and
1.054/1.140 → 1.022/1.518 ms. Japanese folded first match took
.424/.638 → .428/.489 ms.

An intermediate build (2,182,720 B, text 1,972,328 B) only reused the
history bytes for arguments. Its first and repeated medians were
1.738 → 1.714 and 1.680 → 1.680 ms. On a window hit it removed a read
of up to 256 KiB and its buffer. Both paths still visited about 14,560
records. The final byte prefilter passed only one row to journal parsing
in this fixture, including on rotation. It keeps the 64-row input checks.

The same prototype borrowed search terms from a copy of the Ctrl-R query
and retained a reverse finder. It prepared once instead of five times
for the first hit, the rest of the page and three further pages. Times for
24 Down keys over an externally changed 100k journal were .448/.523 →
.448/.528 ms (41 runs), query extension .019/.028 → .022/.030 ms. Drop
that prototype to preserve the 1,024-byte retention bound.

一致しない履歴が多い場合、既読範囲の再利用だけでは時間差が小さかった。
約1万4560行を走査しても、該当する1行だけ履歴形式を解析すると初回・再度・
ファイル交換後のいずれも短縮した。2万件が同じ順位なら候補番号の書き込みは
4万回から2万回になる。Ctrl-R は準備回数を5回から1回にしても移動が速くならず、
検索語の保持上限を残した。

```sh
for n in 5000 10000 20000; do
  python3.14 tools/bench_reuse.py "$base" "$new" --files "$n" --runs 19
done
python3.14 tools/bench_picker.py "$base" "$new" --files 20000 --runs 15
python3.14 tools/bench_picker.py "$base" "$new" --files 20000 --runs 15 --filter-edits 報告
python3.14 tools/bench_editor_damage.py "$base" "$trial" --entries 100000 --runs 41
```

<a id="shift-read"></a>
## 2026-12-17 · Journal reads and cell shifts / 履歴の読み込みと文字の移動

Apple M1, macOS 27.2.1, APFS, native arm64 PGO (`sh tools/build-release.sh`),
eeb1348 → 256e62d. Whole files 2,182,720 B each, `__text` 1,969,292 →
1,970,972 B, libSystem only. Prototype with 16 KiB reuse and direct draft
assembly 2,182,720 B / 1,971,608 B. Python 3.14, fresh xterm-256color PTYs,
syntax off. Three warmups then 41 rotating samples twice. Median/p95 ms in
the first series. Each insert or Backspace sequence has 12 separate PTY
round trips, with Ctrl-L and the final argument check outside the timer.

| Operation / 操作 | Base | Candidate | Bash 5.3.20 | Bytes before → after |
|---|---:|---:|---:|---:|
| Insert before 3 cells | .146/.197 | .129/.198 | .414/.508 | 132 → 48 |
| Backspace before 3 cells | .125/.220 | .118/.171 | .400/.469 | 870 → 48 |
| Insert before 40 cells | .138/.167 | .131/.161 | .433/.523 | 588 → 48 |
| Backspace before 40 cells | .122/.150 | .119/.140 | .425/.486 | 870 → 48 |
| Open after external append | .123/.144 | .123/.140 | | |
| Down 24 times | .437/.510 | .439/.562 | | |

Second series medians in row order were .139/.122/.137/.122/.128/.500 →
.131/.117/.130/.116/.122/.452. Bash used 60 bytes for each 12-key sequence.
Timings include protocol-dependent PTY handling. For single operations
see [the earlier screen check](#editor-damage).

On 100,000 rows after an external append, the median footprint delta at
open and after cancellation was +16 → 0 KiB twice. The new reader still
allocates 4 KiB, below a 16 KiB page. In a separate instrumented debug
build log `part.len()` just before `read_exact_at` in `Filter::fill`.
With the same memory fixture and 10,000 rows, Tab read 2 × 16 KiB and
three further pages raised that to 5 × 16 KiB. Reuse reduced both to one
16 KiB read. A smaller first read reduced both to one 4 KiB read. Keep
this for less I/O and memory. Local 24-key time was flat. Old match,
typeahead and mixed duplicate page controls took .532/.643, .081/.098,
5.088/5.553 → .551/.593, .080/.100, 5.109/5.757 ms.

Rejected the direct prefix + selection + suffix draft prototype. It saves
one suffix move when the replacement length changes, but the draft is
still laid out again. For 56 moves over 64 choices with 0/1/2/4 KiB
after the cursor, two rotating 31-run series gave median milliseconds
.763/1.902/2.383/3.244 → .796/1.857/2.331/3.242 and
.792/1.861/2.306/3.246 → .798/1.877/2.342/3.256.
No repeatable win. The final binary retains the original draft code.

3桁・40桁の手前で挿入と後退削除を各12回実行。2回の測定とも中央値が短縮し、
出力は各48バイトになった。履歴は外部追記後の一覧と24回の移動で合計80 KiB
読んでいたものが4 KiBになった。追加の物理メモリの中央値が0 KiBでも
バッファ自体は確保する。移動時間は同等。補完中の仮入力を3分割して組み立てる
案は効果が安定しなかったので戻した。Linux は未計測。

```sh
python3.14 tools/bench_editor_damage.py "$base" "$new" --entries 100000 --runs 41 --bash /opt/homebrew/bin/bash
for n in 0 1024 2048 4096; do
  python3.14 tools/bench_plan.py "$base" "$trial" --move --suffix "$n" --runs 31
done
python3.14 tools/bench_history_fields.py "$base" "$new" --entries 100000 --runs 21
python3.14 tools/bench_history_fields.py "$base" "$new" --entries 100000 --runs 13 --deep-page --mixed-records --alternating
```

<a id="editor-damage"></a>
## 2026-12-17 · Editor redraw and history / 再描画と履歴

Apple M1, macOS 27.2.1, local APFS, native arm64 PGO via
`sh tools/build-release.sh`, 8f770be → e718e4d. File size 2,182,736 → 2,182,720 B,
`__text` 1,967,812 → 1,969,292 B. Only libSystem in `otool -L` on the
candidate. Python 3.14, fresh private PTYs, three warmups then 31 rotating
samples per build. Milliseconds, median/p95 to PTY output, including the
reader. No emulator rendering time. GNU Bash 5.3.20 has the same middle
edit, the two pickers are Tonari controls.

| Operation / 操作 | Base | Candidate | PTY bytes before → after |
|---|---:|---:|---:|
| Insert 12 times before `end` | .153/.193 | .137/.194 | 882 → 132 |
| Ctrl-R, pick token, time Tab | .121/.189 | .123/.162 | 338 → 338 |
| Down seven then Up seven | .235/.294 | .217/.350 | 3,262 → 616 |
| Extend query with `-0` | .075/.141 | .019/.052 | 344 → 235 |
| Recent match visible | .139/.194 | .145/.178 | |
| Old match visible | .569/.678 | .567/.675 | |
| Typeahead match visible | .079/.105 | .079/.109 | |

Bash middle insertion took .445/.569 ms and 60 B. Syntax highlighting was
disabled for the first four rows. The draft had 40 x's before the caret.
The history held 100,000 distinct entries. After appending externally
between search and Tab, the median extra live footprint relative to pre-Tab
was 144 → 16 KiB both at the page and after Ctrl-G. At 50k/200k entries
the corresponding open deltas were 128 → 16 and 144 → 16 KiB. Refinement
medians at those sizes were .079 → .018 and .081 → .021 ms.
The memory figures measure incremental cost inside a running shell.

A first prototype delayed intermediate frames by up to 250 µs between
polls. Opening took .126 → .099 ms but typeahead echo went from .046
to .087 ms (15 samples of the fields control). Keep immediate progress and
skip redundant frames only when known results suffice. The final echo
control was .045 → .045 ms. Down after mixed duplicate rows took
5.027/5.547 → 5.052/5.742 ms (15 samples).

Tab and Shift-Tab across the same page used 166.4 → 149.1 B per move.
Median times for 14/28/56 moves were .215/.404/.790 → .214/.395/.787 ms
(71 runs). Forward/reverse traversal through 1,024 directories took
2.249/2.050 → 2.101/2.075 ms (15 runs). At 20k files first match, typo
correction and prepend took .507/.034/.047 → .506/.038/.054 ms (11 runs).
These controls show no clear speed win for completion. Keep the smaller
output and bounded visits on stable pages. They still rebuild the draft.

The terminal-model check (pyte 0.8.2, 21 runs, visible text and caret,
then verify the whole draft) gave these median/p95 times in milliseconds.
A single insertion remains slower than Bash by tens of microseconds.
The 12-edit test above includes repeated PTY round trips and different
redisplay sequences. Neither result establishes general Bash parity.
The emoji and long command exercise unchanged fallbacks.

| Input | Base | Candidate | Bash |
|---|---:|---:|---:|
| Single ASCII | .075/.120 | .064/.144 | .051/.112 |
| Single emoji | .105/.161 | .090/.145 | .060/.087 |
| Insert into 4 KiB line | .141/.218 | .136/.225 | .091/.127 |

同じ端末で実行順を交替し、入力から PTY 出力までを計測した。履歴10万件で
外部追記後の一覧表示と取消後の追加メモリはともに中央値 144 → 16 KiB。
検索語の追加と行途中の挿入は短縮した。一定時間待って描画をまとめる案は
先行入力の表示を遅らせたため不採用。補完移動は時間短縮を確認できず、
同一ページで調べるセル数と出力の削減に効果があった。単発の挿入でカーソル位置まで確認すると
Bash の方が数十 µs 速い。Linux は未計測。

```sh
for n in 50000 100000 200000; do
  python3.14 tools/bench_editor_damage.py "$base" "$new" --bash /opt/homebrew/bin/bash --entries "$n" --runs 31
done
python3.14 tools/bench_history_fields.py "$base" "$new" --entries 100000 --runs 31
python3.14 tools/bench_history_fields.py "$base" "$new" --entries 100000 --runs 15 --deep-page --mixed-records --alternating
python3.14 tools/bench_plan.py "$base" "$new" --move --runs 71
python3.14 tools/bench_plan.py "$base" "$new" --traverse 1024 --runs 15
python3.14 tools/bench_picker.py "$base" "$new" --files 20000 --runs 11 --filter-edits report
python tools/ci/whole-editor.py --shell base="$base" --shell final="$new" --shell bash=/opt/homebrew/bin/bash --case single-key --case single-emoji --case mid-insert --runs 21 --require final --output editor.jsonl
```

<a id="pr101-replay"></a>
## 2026-12-17 · Replay review / 再実行のレビュー後

Same machine, commands, warmups and medians as [edited history](#edited-history-20261217).
Use 0ce2664 and 9fad0c4 with `tools/bench_history_replay.py`. First submission in ms.

| Input | 0ce2664 | 9fad0c4 | Bash 5.3.20 |
|---|---:|---:|---:|
| range | .405 | .399 | .445 |
| replacement | .235 | .235 | .260 |
| 128 | .608 | .597 | 1.216 |
| 512 | .986 | 1.020 | 3.229 |
| 1,024 | 1.491 | 1.648 | 6.033 |
| 2,048 | 2.504 | 2.557 | 11.396 |

Keep the corrections for chained fc, excluded edits and composite history
filters. The 1,024-line median increased but remains below half of Bash time.
At 2,048 lines the ranges overlap (2.385–2.707 and 2.392–2.871 ms).
macOS arm64 file / code bytes 2,182,720 / 1,966,692 → 2,182,736 / 1,967,812.
The new replay and filter handling adds 1,120 code bytes. Only libSystem linked.

前節と同じ条件で初回入力を比較。1,024行は中央値が増えたが Bash の半分未満。
2,048行は測定範囲が重なる。連続した fc、除外した編集結果、複合履歴フィルターを
正しく扱う修正を採用。機械語は1,120 B、配布物は16 B 増、依存の追加なし。

<a id="edited-history-20261217"></a>
## 2026-12-17 · Edited history and block writes / 編集履歴と一括保存

M1, macOS 27.2.1, APFS, Python 3.14, GNU Bash 5.3.20. Native builds
via `sh tools/build-release.sh`. FIRST is 90a7725, the initial per-unit
implementation. NEW is 89afcfc. 9d7222a failed the range and replacement
witnesses. Run the following with absolute paths to the two saved executables.

```sh
python3.14 tools/bench_history_replay.py "$FIRST" "$NEW" --bash /opt/homebrew/bin/bash
python3.14 tools/bench_history_replay.py "$NEW" "$FIRST"
```

Fresh private PTYs, HISTSIZE and HISTFILESIZE 20,000, ignorespace, initial
`echo a` and `echo b`. Rotate shells, discard two warmups. Time input to
the next primary prompt twice per session, then verify the full numbered
list and every Tonari journal command. Median ms, first / second.
11 samples for `fc -e : 1 2` and the three-line replacement with cmdhist off.
Five for each N-line brace group with distinct `: i` statements written by
an editor function under `shopt -u cmdhist`. Timings include editor execution,
parsing, output and immediate persistence. Bash writes its file on exit.
Linux unmeasured.

各回専用の端末で実行順を交替し、最初の2回を除く。入力から次のプロンプトまでの
中央値を初回・2回目の順に記載。全履歴と Tonari の保存結果を照合する。範囲再実行と
複数行中の置換は11回、編集関数で作る N 行のブロックは各5回。編集処理、構文解析、
出力、即時保存を含む。Bash の終了時の保存は含まない。Linux 未測定。

| Operation | FIRST | NEW | Bash |
|---|---:|---:|---:|
| fc range | 0.384 / 0.343 | 0.369 / 0.336 | 0.361 / 0.240 |
| history -s | 0.269 / 0.209 | 0.225 / 0.166 | 0.223 / 0.210 |
| 128 | 5.411 / 5.354 | 0.541 / 0.672 | 1.076 / 0.962 |
| 512 | 20.589 / 20.400 | 0.912 / 0.843 | 3.035 / 2.895 |
| 1,024 | 41.938 / 41.662 | 1.384 / 1.314 | 5.685 / 5.331 |
| 2,048 | 92.133 / 94.219 | 2.320 / 2.316 | 11.234 / 10.777 |

At 2,048 rows NEW ranged from 2.283 to 2.51 ms on first use. Reverse
Tonari order gave 93.458 → 2.275 ms.
Keep the bounded block writer. One lock and one trailing-position update
replace per-row locks and triangular updates. Short edits still include
a temporary file and terminal I/O, and do not consistently meet the
two-thirds target.

2,048行で順序を逆にしても短縮を確認し、まとめて保存する方式を採用。
ファイルロックと後続の位置更新がブロックごとに1回になる。短い編集では
一時ファイルと端末入出力が残り、Bash 比3分の2の目標を常には満たさない。

Repeat the previous [interactive controls](#history-replay-20261217) under
the same conditions. Median repeated times for 9d7222a / 89afcfc / Bash
were .105 / .105 / .067 ms for echo, .060 / .059 / .064 for excluded fc
and .185 / .146 / .186 for deletion. The file grew 16,512 bytes and
machine code grew 2,008 bytes. No new native library.

前回と同じ反復条件で通常の echo は新旧とも .105 ms、対象外の fc は .060 → .059 ms、
削除は .185 → .146 ms。ファイルは16,512 B、機械語は2,008 B 増。依存の追加なし。

- 9d7222a · 2,166,208 B / 1,964,684 B
- 90a7725 · 2,166,192 B / 1,965,168 B
- 89afcfc · 2,182,720 B / 1,966,692 B

Whole file / machine code. The new input handling, retained metadata and
batch writer are above the whole-file guideline but below the release limit.
Only libSystem is linked. The 864e6e0 build failed three new nested replacement
checks, all rerun on 89afcfc.

ファイル全体・機械語の順。入力処理・メタデータ保持・一括保存の変更後も
維持目安超過、配布上限内。864e6e0 で失敗した入れ子の置換3例を最終版で再試験。

<a id="history-replay-20261217"></a>
## 2026-12-17 · Interactive replay and deletion / 対話時の履歴再実行と削除

Apple M1, macOS 27.2.1, APFS, Python 3.14, GNU Bash 5.3.20.
`sh tools/build-release.sh` for 4c00cfc (OLD), 8313569 (FIRST), 3145b05 (NEW).
OLD duplicates entries. FIRST failed the single surviving space-prefixed
continuation test, fixed in NEW. The measured block has two survivors.
Use private homes, default journal and `tools/bench_history.py` terminal with
`prompt=PROMPT`. Set PS1 to `tonari$ `, PS2 to `cont> `, HISTCONTROL=ignorespace,
HISTSIZE=500 and `shopt -u cmdhist`. Submit `echo before` once. Time each
input below through the next bracketed-paste enable and primary prompt,
first alone and then 20 more times in the same shell. Rotate shell order
for 17 rounds after two warmups. Check ` history >out` and the Tonari journal
against the expected rows. Medians in ms, first / repeated per submission.
Linux unmeasured. Reproduce correctness checks with

```sh
REFERENCE_BASH=/opt/homebrew/bin/bash python3.14 tests/shell.py "$NEW" -k history_ignored_fc -k history_delete_current
```

専用の端末で上記設定を使い、各入力から次のプロンプトまでを初回と同じシェルでの
20回反復に分けて測定。順番を交替し、最初の2回を除く17回の中央値（ms）。
旧版は重複があり、初版は空白付き継続行が1行だけ残る試験で保存に失敗した。
計測では2行が残る。Linux 未測定。

| Input | OLD | FIRST | NEW | Bash |
|---|---|---|---|---|
| ` fc -s` | .122 / .084 | .084 / .064 | .078 / .067 | .094 / .090 |
| `if true; then`, `history -d -2`, `fi` on separate lines | .327 / .247 | .270 / .200 | .295 / .197 | .230 / .211 |
| `echo before` | .123 / .112 | .136 / .110 | .139 / .117 | .104 / .095 |

NEW first-input ranges were .073–.114, .259–.406 and .118–.194 ms.
A second run in reverse Tonari order gave repeated OLD → NEW times
.085 → .065, .241 → .201 and .117 → .114 ms. Excluded fc skips replay
insertion and deletion avoids an extra journal append. No clear change
in ordinary repeated input. First block submission and ordinary input
remain above the Bash target. OLD / FIRST / NEW file sizes were
2,166,192 / 2,166,192 / 2,166,208 bytes, __text 1,964,392 / 1,964,748 /
1,964,684. NEW adds 292 code bytes for replay and range handling, above
the maintenance guideline for the whole file but under the hard limit.
Only libSystem linked.

逆順でも対象外の fc の追加処理と、削除時の余計な追記を省いた効果を確認。
通常入力の反復に明確な差はない。複数行の初回と通常入力は Bash 比の目標未達。
修正前より機械語292 B、ファイル全体16 B 増。維持目安を超えるが配布上限内。

<a id="history-duplicates-20261217"></a>
## 2026-12-17 · First duplicate before recall / 初回参照前の履歴重複

M1, macOS 27.2.1, APFS, Python 3.14, GNU Bash 5.3.20. Native releases
via `sh tools/build-release.sh`. Fresh private PTYs, HISTSIZE and HISTFILESIZE
both N+10, v1 journal and plain Bash history. Rotate shell order, discard two
warmups, median ms. Time through prompt, re-enter the last command through the
next prompt, enter a new command, then list the last three entries through an
output marker. Check numbers and commands. FIRST is a local prototype on
3866a87 with the new rule flags, loading the retained window unconditionally
on the first duplicate check (replace the last_matches call at f42882c with
its None branch). NEXT is f42882c before compaction, NEW is 86a3f4e.
The original 3866a87 failed the duplicate witness. Linux unmeasured.

各回専用の端末で順序を交替し、最初の2回を除いた中央値。保存件数より10件多く保持。
起動、末尾の再入力、別コマンド、履歴3件の表示を別々に測り番号と内容を照合した。
FIRST は初回判定時に保持範囲を読む試作、NEXT は一括削除前、NEW は採用版。
3866a87 は重複判定が誤るため対象外。Linux 未測定。

```sh
python3.14 tools/bench_history_duplicates.py "$FIRST" "$NEW" /opt/homebrew/bin/bash
python3.14 tools/bench_history_duplicates.py "$NEW" "$FIRST"
python3.14 tools/bench_history_duplicates.py --count 500 --runs 13 "$FIRST" "$NEW" /opt/homebrew/bin/bash
for n in 16000 32000 64000; do
  python3.14 tools/bench_history_duplicates.py --dense --count "$n" --runs 5 "$NEXT" "$NEW" /opt/homebrew/bin/bash
done
```

50,000 distinct `echo N` entries, 11 rounds. Columns show startup / duplicate / new / list.

| HISTCONTROL | FIRST | NEW | Bash |
|---|---|---|---|
| default | 5.098 / .169 / .099 / 4.882 | 5.066 / .165 / .098 / 4.884 | 18.481 / .190 / .126 / .322 |
| ignoredups | 5.099 / 4.796 / .198 / .173 | 5.076 / .089 / .150 / 4.863 | 18.610 / .199 / .130 / .314 |
| erasedups | 5.190 / 5.927 / .128 / .171 | 5.174 / 5.887 / .130 / .160 | 18.619 / .334 / .310 / .415 |
| ignoredups:erasedups | 5.166 / 4.782 / 1.218 / .186 | 5.016 / .089 / 5.927 / .172 | 18.704 / .190 / .320 / .428 |

Keep the 4096-byte probe. Reverse order confirmed 4.755 → .090 ms for
ignoredups. At 500 rows it took .150 → .085 ms (Bash .089), erasedups
.260 → .248 (Bash .094). Loading moves to the first listing or the first
accepted erasedups entry. Those operations still miss the Bash target.
Bash pays more at startup. The default path skips the probe.

末尾4096バイトの確認を採用。逆順と500件でも短縮を確認。全体の読込は最初の一覧表示か
erasedups で初めて追加する時点に移り、そこは Bash 比の目標未達。Bash は起動時の負担が大きい。
既定設定では末尾の確認を行わない。

First Enter with erasedups, 5 rounds. Alternate `: i` with `:` and submit
`:`, or use distinct `: i` and repeat the last. Each cell is NEXT / NEW / Bash.

| Rows | Alternating / 交互 | Distinct / 重複なし |
|---:|---|---|
| 16,000 | 31.337 / 2.213 / 3.998 | 2.163 / 2.189 / .167 |
| 32,000 | 122.365 / 4.073 / 15.213 | 4.042 / 4.075 / .266 |
| 64,000 | 480.572 / 7.958 / 75.526 | 8.017 / 8.077 / .455 |

Repeated removals shifted up to one suffix per match in three parallel
buffers. A single pass now moves each survivor at most once before truncating.
At 64k the following distinct command took .222 / .171 / .238 ms.
Whole file / __text bytes for 3866a87, FIRST, NEXT and NEW were
2,166,208 / 1,962,584, 2,166,208 / 1,963,040, 2,166,192 / 1,963,700
and 2,166,192 / 1,964,392. NEW adds 1,808 code bytes over 3866a87
for admission, snapshot handling and compaction. Still above the 2 MB
guideline and below the 2.5 MB limit. Only libSystem in `otool -L`.

一致ごとに3配列の後続部分をずらす処理を、残す各行を最大1回移す方法に変更。
64,000件で次の別コマンドは上記順に .222 / .171 / .238 ms。判定・履歴保持・一括削除で
機械語は修正前より1,808 B 増、ファイル全体は16 B 減。維持目安超過、配布上限内。

<a id="history-count-20261217"></a>
## 2026-12-17 · History numbers beyond HISTSIZE / 履歴上限を超えた番号

M1, macOS 27.2.1, APFS, Python 3.14 and GNU Bash 5.3.20. Native
`sh tools/build-release.sh` at 8efcd4e (OLD), e5b1cf1 (FIRST), d04c012 (BLOCK) and c7ac015 (NEW).
OLD displayed incorrect event numbers. The other versions must match Bash.
100,000 commands with HISTSIZE=500, HISTFILESIZE=200000, 17 measured rounds after
two warmups. Medians in ms. Rotate starting shell, then reverse Tonari order.
Times run from fork through prompt, Up to visible recall, Ctrl-U and first
numbered listing through a completion marker, then a repeated listing. Linux unmeasured.

保存10万件、保持上限500件で起動からプロンプト、↑から表示、Ctrl-U と初回の番号付き表示、
再表示を個別に測定。最初の2回を除く17回の中央値。順序を交替し Tonari の逆順も確認。
変更前の番号は誤りで、初回修正版以降は Bash と同じ番号を確認した。Linux は未測定。

| Revision / 版 | Prompt | Up | First list | Repeat |
|---|---:|---:|---:|---:|
| OLD | 5.337 | 0.126 | 0.185 | 0.209 |
| FIRST | 5.173 | 0.137 | 6.037 | 0.218 |
| BLOCK | 5.276 | 0.133 | 6.596 | 0.240 |
| NEW | 5.164 | 0.134 | 6.049 | 0.259 |
| Bash | 27.531 | 0.040 | 0.268 | 0.295 |
| NEW reverse | 5.166 | 0.135 | 6.044 | 0.209 |
| BLOCK reverse | 5.202 | 0.133 | 6.584 | 0.208 |
| FIRST reverse | 5.228 | 0.133 | 6.017 | 0.216 |
| OLD reverse | 5.234 | 0.126 | 0.177 | 0.204 |

The first absolute lookup counts valid entries outside the retained window. Keep this
cost off normal recall. FIRST could lose the count on rotation. BLOCK pinned the file
and specialized counting of UTF-8 blocks. Reusing the ordinary parser with dynamic
dispatch at the input buffer boundary saved about 0.54 ms vs BLOCK in both orders.
A separate 50k case within HISTSIZE took 16.656 → 17.171 ms (p95 18.240 → 18.817)
and 16.665 → 16.738 reversed, vs Bash 0.859. At 100k, Tab took 0.156 → 0.172,
hint 0.188 → 0.190 and old Ctrl-R 0.541 → 0.536 ms. OLD → NEW file size
2,166,176 → 2,166,208 B, __text 1,952,636 → 1,962,584 B. Only libSystem linked.
A pre-fix release failed the rewrite test. All 123 focused tests passed on NEW.

正しい番号を得るため初回の番号参照時に保持範囲外を集計する。↑ での呼び出しは引き続き
保持範囲だけを読む。初回修正版にはファイル移動で件数を失う問題があった。記述子を保持した
うえで、ブロック専用の集計を通常の読込処理に戻すと両順序で約0.54 ms短縮した。
上限内5万件の初回表示は0.073〜0.515 ms増。ファイル書き直し試験は対策前に失敗し、
最終版は関連123件を通過した。

Reproduce from the repository root with the four archived executables.
同一の作業ツリーから保存した各実行ファイルを指定して再現する。

```sh
PYTHONPATH=tools python3.14 - "$OLD" "$FIRST" "$BLOCK" "$NEW" /opt/homebrew/bin/bash <<'PY'
import os, statistics, sys, tempfile, time
from pathlib import Path
from bench_history import PROMPT, read_until, terminal
old, first, block, new, bash = sys.argv[1:]
with tempfile.TemporaryDirectory() as tmp:
    home = Path(tmp)
    journal = home / ".local/state/tonari/history"
    journal.parent.mkdir(parents=True)
    rc = home / "rc"
    rc.write_text("PS1='tonari$ '; HISTSIZE=500; HISTFILESIZE=200000\n")
    rows = [f"echo row-{i:06d}\n".encode() for i in range(100000)]
    journal.write_bytes(b"".join(b"1\t15\t0\t/\t" + row for row in rows))
    (home / ".bash_history").write_bytes(b"".join(rows))
    size = journal.stat().st_size
    now = time.perf_counter_ns
    for order in ([old, first, block, new, bash], [new, first, old]):
        samples = {s: [] for s in order}
        for i in range(19):
            for shell in order:
                os.truncate(journal, size)
                start = now()
                with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
                    ready = now()
                    os.write(fd, b"\x1b[A")
                    read_until(fd, rows[-1].rstrip())
                    recall = now()
                    times = [start, ready, recall]
                    for j in range(2):
                        os.write(fd, (b"" if j else b"\x15") + b"history 3 >out; echo DON''E\r")
                        read_until(fd, b"DONE\r\n")
                        times.append(now())
                        out = (home / "out").read_bytes().splitlines()
                        n = (500 if shell == old else 100000) + j
                        assert [int(row.split()[0]) for row in out] == [n-1, n, n+1]
                        assert rows[-1].rstrip() in out[1-j]
                    if i >= 2:
                        samples[shell].append([(b-a)/1e6 for a,b in zip(times, times[1:])])
            order = order[1:] + order[:1]
        for shell, data in samples.items():
            print(shell, *map(statistics.median, zip(*data)))
PY
python3.14 tools/bench_shell_memory.py "$OLD" "$NEW" /opt/homebrew/bin/bash --saved-history --runs 17
python3.14 tools/bench_shell_memory.py "$NEW" "$OLD" --saved-history --runs 17
python3.14 tools/bench_history.py "$OLD" "$NEW" --entries 0 100000 --bursts --runs 15
```

<a id="journal-recovery-20261217"></a>
## 2026-12-17 · Startup history recovery / 保存履歴の復旧

Apple M1, macOS 27.2.1, APFS, Python 3.14, Bash 5.3.20. Independent native
`sh tools/build-release.sh` at 523cd33 (OLD), b38e8f4 (FIX), eda635d (NEW).
17 runs, median / p95 ms, exact numbered output, private PTYs. Linux not measured.

| Saved 50k / 保存5万件 | OLD | NEW | Bash |
|---|---:|---:|---:|
| First display / 初回 | 17.551 / 24.325 | 16.355 / 25.033 | 1.078 / 1.733 |
| Repeat / 再表示 | 0.774 / 1.738 | 0.787 / 1.486 | 0.853 / 1.032 |
| First, reversed / 逆順初回 | 15.819 / 23.167 | 16.573 / 20.868 | — |
| Repeat, reversed / 逆順再表示 | 0.707 / 1.067 | 0.723 / 1.542 | — |

First display varied by order. At 100k, Tab took 0.212 → 0.192, hint 0.222 → 0.231
and old Ctrl-R 0.616 → 0.609 ms (15 runs). Whole files all 2,166,176 B,
__text 1,952,720 → 1,953,408 → 1,952,636 B. NEW links libSystem only.

```sh
REFERENCE_BASH=/opt/homebrew/bin/bash python3.14 tests/shell.py "$NEW" -k test_startup_history_
python3.14 tools/bench_shell_memory.py "$OLD" "$NEW" /opt/homebrew/bin/bash --saved-history --runs 17
python3.14 tools/bench_shell_memory.py "$NEW" "$OLD" --saved-history --runs 17
python3.14 tools/bench_history.py "$OLD" "$NEW" --entries 0 100000 --bursts --runs 15
```

Recovery trials use tools/bench_history.py terminal with a private rc setting HISTSIZE=3
and HISTFILESIZE=500. Rewrite the private journal before each run with three v1
`echo N` records (0–2). Time launch to PS1 and `history >result; echo DON''E` to
DONE separately. Check numbers 2–4 and text. Alternate FIX and NEW for 19 pairs,
discard two warmups, repeat in reverse order. A clean launch took 5.513 → 5.681 and
5.094 → 4.996 ms. Prepend a v1 command of 8 MiB of x and append `bad\n`.
Display fell from 4.656 → 0.357 and 4.807 → 0.358 ms by bounding the extra reads to
the current block. Instead append an 8 MiB v1 command without a newline. Larger
scan blocks reduced launch time from 8.090 → 7.455 and 8.453 → 7.338 ms. The scan
still depends on incomplete tail length. An early PTY fixture waited for a prompt
or a newline immediately before DONE and could read stale output or time out.
The final test waits for the command marker regardless of preceding terminal controls.

保存5万件の初回表示は実行順で差が逆転。各17回の中央値と95パーセンタイルを掲載。
復旧試験は上限3件で echo 0〜2 を保存し、初回修正版と最終版を交互に測定。
先頭に8 MiBのコマンド、末尾に不正行を置くと、余分な読込範囲を制限して表示が
約4.7 msから0.36 msに短縮。末尾だけを8 MiBの未完の行に替えると、読み取り単位の
拡大で起動が約7.4 msに短縮した。未完部分の長さには依存する。初期試験の出力待ちで
前回の結果を読んだり時間切れになったため、端末制御列に依存せず実行完了を待つよう修正。

<a id="journal-read-20261217"></a>
## 2026-12-17 · Reading the startup journal / 起動時の保存履歴の読み込み

Apple M1, macOS 27.2.1, APFS, Python 3.14, Bash 5.3.20. Use `sh tools/build-release.sh`
and save d96fcd6 as OLD and 7b26b1c as READ. Private PTYs with HISTSIZE and HISTFILESIZE
60,000. Each Tonari home contains 50,000 v1 rows, each Bash home the equivalent plain
history. Measure from sending `history 3 >result` through prompt redraw, check all three
numbered lines including the command itself, repeat and verify `history -c; history >result`.
Bash loads the file at startup. Tonari defers it to first use. Compare each run against
its interleaved control. Linux not measured.

独立した端末とホームで保存履歴5万件を用意。上限6万件で3件の表示指示から次のプロンプトまでを
測り、履歴番号を含む全文と再実行、消去後の出力を確認した。Bash は起動中、Tonari は初回使用時に
読み込む。各回の比較対象と交互に実行。Linux は未測定。

| Median / p95 ms, first display / 初回表示 | OLD | READ | Bash |
|---|---:|---:|---:|
| 17 runs | 17.597 / 24.071 | 16.290 / 21.269 | 1.139 / 5.099 |
| 17 reverse | 16.500 / 19.996 | 16.383 / 21.429 | — |
| 41 including prototype | 17.323 / 20.353 | 16.553 / 18.957 | — |

The prototype shared the editor's slice splitter. With a concurrent build the first 15-run
sample varied widely (OLD 8.876 / 56.135, prototype 8.167 / 16.942). In isolation the prototype
took 17.294 / 19.126. Keep the newline iterator and direct tab splits in READ. The 41-run
repeat was 0.879 → 0.818 ms, clear 2.558 → 2.417. Peak at first display stayed 5344 KiB.
At 100k, hint and old Ctrl-R medians were 0.202 → 0.208 and 0.625 → 0.594 ms (11 runs),
then 0.234 → 0.214 and 0.607 → 0.610 (41 reversed). Distinct history first Tab took
1.044 → 1.028 ms (19 runs). File bytes 2,166,160 → 2,166,176, __text 1,952,532 → 1,952,720.
Only libSystem linked on macOS.

行のコピーだけを省く試作では、ビルドと重なった15回の測定が不安定だった。単独の41回で
試作はほぼ変化なし。改行検索とタブ区切り処理も変えた版では初回の中央値が約4%改善した。
ピークは同じで、10万件のヒントと古い履歴の検索は測定順により増減した。

```sh
python3.14 tools/bench_shell_memory.py "$OLD" "$READ" /opt/homebrew/bin/bash --saved-history --runs 17
python3.14 tools/bench_shell_memory.py "$READ" "$OLD" --saved-history --runs 17
python3.14 tools/bench_shell_memory.py "$READ" "$PROTO" "$OLD" --saved-history --runs 41
python3.14 tools/bench_history.py "$OLD" "$READ" --entries 0 100000 --bursts --runs 11
python3.14 tools/bench_history.py "$READ" "$OLD" --entries 100000 --bursts --runs 41
python3.14 tools/bench_picker.py "$OLD" "$READ" --files 20000 --runs 19
```

Reject reservation trial 9393907 (trainer started before the final capacity adjustment,
so treat this as exploratory). Use the same saved-history driver with 21 runs each in
RESERVE/OLD/READ/Bash and OLD/READ/RESERVE order. First display took 19.885/19.401/20.141/1.452
and 18.821/17.397/17.817 ms respectively. Repeat READ → RESERVE took 0.762 → 0.802 and
0.589 → 0.601 ms. Live footprint rose from 4960 and 4976 to 5632 KiB both times.
File bytes matched READ but __text rose to 1,953,304 B. No consistent first-use win.
事前確保は初回の優位が安定せず、2回目が両方で遅くなり、初回表示後のメモリも増えたので撤回。
学習用ビルド開始後に確保容量を調整したため、この案の値は参考値。

Final OLD/READ check with 35 runs, same driver, first median / p95 18.452 / 19.640 →
17.331 / 19.215 ms, repeat 0.573 → 0.576 ms. First live footprint 4976 → 5296 KiB,
peak 5328 for both. Live values varied in both directions. No memory gain claimed.
最終35回は初回の中央値が約6%短縮し、再表示は3 µs増。表示後のメモリは測定順で逆転し、
ピークは同じ。省メモリ効果は確認できなかった。

<a id="scalar-memory-20261216"></a>
## 2026-12-16 · Scalar variables / 通常変数

Apple M1, macOS 27.2.1, APFS, Python 3.14, Bash 5.3.20, bash-completion 2.18.0.
Independent PGO via `sh tools/build-release.sh` at d0ae01e and a2f8031. Rotating shell order,
private homes. Medians for shell PID physical footprint (KiB, proc_pid_rusage) and elapsed ms.
17 samples each, 5 for four cycles. Empty editor time measures Tab. Linux was not measured.

各欄はシェル単体の物理メモリ KiB と時間 ms の中央値。順序を入れ替え各17回、
作成と削除の4周は各5回。空の対話待機は Tab の時間。Linux は未測定。

| Case / 条件 | d0ae01e | a2f8031 | Bash |
|---|---:|---:|---:|
| Empty / 空の対話待機 | 1184 / 0.073 | 1184 / 0.073 | 2736 / 0.054 |
| Site login / 補完定義あり | 8720 / 33.134 | 8720 / 32.825 | 8992 / 57.705 |
| Create 10k / 1万個作成 | 4048 / 6.562 | 2864 / 5.983 | 3376 / 26.322 |
| Rewrite 10k / 上書き | 4112 / 4.477 | 2912 / 4.431 | 3376 / 26.405 |
| Create and unset, cycle 4 / 作成と削除の4周目 | 4144 / 10.099 | 2112 / 9.765 | 3456 / 44.205 |

Peak for cycle 4 was 4144 → 3888 KiB (Bash 3456). The larger saving is after release.
In two 51-run comparisons starting in opposite orders, creation took 6.669 → 5.950 and
6.631 → 6.003 ms (p95 7.070 → 6.736 and 7.040 → 6.395). Rewrite medians fell by
0.157 and 0.164 ms, with mixed p95 (4.903 → 5.116 and 5.000 → 4.846). Cycle 4
in 13-run comparisons took 10.365 → 9.698 and 10.207 → 9.621 ms.
For 4096 names, use the same scalar-vars body with limit 4096 and verify
`answer=$var0/$var4095` equals `0/4095` via bench_shell_memory.sample. The allocation change
alone (b1bdd80) took 2.880 → 2.915 and 3.094 → 3.162 ms. With lookup reuse, two
81-run checks gave 2.915 → 2.657 and 2.913 → 2.665 ms. Keep both changes.
Whole file 2,166,176 → 2,166,160 B, __text 1,952,480 → 1,952,532 B, libSystem only.

4周目のピークは 4144 → 3888 KiB で Bash の 3456 KiB より大きい。削除後の削減が特に大きい。
4,096個の作成は割り当て変更だけで少し遅くなったが、検索結果の再利用も加えると
順序を変えた2回とも約9%速くなったため両方を採用。上書きの p95 は上下した。

```sh
REF=/opt/homebrew/bin/bash
python3.14 tools/bench_shell_memory.py "$OLD" "$NEW" "$REF" --only scalar-vars --runs 17
python3.14 tools/bench_shell_memory.py "$OLD" "$NEW" "$REF" --growth --only scalar-release --cycles 4 --runs 5
python3.14 tools/bench_shell_memory.py "$OLD" "$NEW" "$REF" --pty --runs 17
python3.14 tools/bench_loaded_completion.py "$OLD" "$NEW" "$REF" --bash-completion /opt/homebrew/share/bash-completion/bash_completion --compat-dir /opt/homebrew/etc/bash_completion.d --runs 17
python3.14 tools/bench_picker.py "$OLD" "$NEW" --files 20000 --runs 31
```

The 20k picker took 9.601 → 9.638 ms. Loaded first Tab took 0.152 → 0.149 ms
(Bash 2.455). At 16,384 names the 15-run sweep gave 6672 → 4272 KiB (Bash 4160)
and a slower rewrite (7.108 → 7.223 ms). Two 81-run checks with the first and last
values verified gave 7.271 → 6.943 and 6.776 → 6.668 ms. No repeatable slowdown.
2万件の一覧展開の差は約0.04 ms。16,384個では Bash より112 KiB多かった。
上書きの遅れは各81回の再測定で再現しなかった。

Recheck a2f8031 against Bash 5.3.20 with the first command above replacing
`--only scalar-vars --runs 17` with `--bash-completion /opt/homebrew/share/bash-completion/bash_completion --runs 5`.
Of 25 cases Tonari had lower median footprint in 22 after first use and 23 after repeat.
Exceptions in KiB (Tonari/Bash) were assoc-index on first use (5808/5760), functions
(3120/3008 then 3120/3088) and sourcing bash-completion (3616/3408 then 3952/3616).
25種の物理メモリ中央値は初回22種、反復後23種で Tonari が小さかった。例外は初回の
連想配列、関数定義と bash-completion の読み込み。

<a id="idle-memory-20261216"></a>
## 2026-12-16 · Memory while waiting / 入力待ちのメモリ

Apple M1, macOS 27.2.1, APFS, Python 3.14, GNU Bash 5.3.20, Homebrew bash-completion 2.18.0.
Use `sh tools/build-release.sh` with independent PGO at 6475afa and b15b429. Save as OLD and NEW.
[All 25 script cases, PTYs and release cycles](native-2026-12-16-memory.csv) include RSS, footprint,
peak footprint and latency. Tables show median physical footprint in KiB from `proc_pid_rusage` for the
shell PID only. RSS includes shared code. The live measurement can differ substantially from the peak.
Rotate shells in private homes. Linux memory was not measured.

同一実機で旧版・変更後・Bash を交互に実行。表はシェル本体の物理フットプリントの中央値（KiB）。
共有コードを含む RSS、ピーク、各操作の時間は CSV に記録。各試験は一時 HOME を使用。Linux は未測定。

| Checkpoint / 測定点 | 6475afa | b15b429 | Bash |
|---|---:|---:|---:|
| Empty editor / 履歴なしの対話待機 | 1,168 | 1,184 | 2,736 |
| Site completion login / 補完定義ありのログイン | 8,400 | 8,720 | 9,040 |
| 50k saved commands at prompt / 保存履歴5万件で起動 | 2,384 | 2,400 | 7,024 |
| Same shell after history 3 / 履歴を表示 | 6,032 | 5,360 | 7,024 |
| Same shell after history -c / 履歴を消去 | 6,016 | 3,440 | 7,040 |
| Explicit history -r, 50k / 別途5万件を手動読込 | 6,624 | 3,296 | 8,800 |
| 1k choices closed ×3 / 1千件の一覧を3回開閉後 | 1,504 | 1,472 | 3,120 |
| 5k choices closed ×3 / 5千件を同様に開閉後 | 2,112 | 1,856 | 3,504 |
| 20k choices closed ×3 / 2万件を同様に開閉後 | 3,600 | 2,528 | 4,240 |
| 10k named variables, recheck / 通常変数1万個の再測定 | 4,128 | 4,096 | 3,376 |
| 50k associative keys, recheck / 連想配列5万件の再測定 | 5,856 | 5,856 | 6,304 |
| 150k array released ×4 / 15万要素の配列を4回解放後 | 5,216 | 5,200 | 9,088 |

```sh
CORE=/opt/homebrew/share/bash-completion/bash_completion
SITE=/opt/homebrew/etc/bash_completion.d
REF=/opt/homebrew/bin/bash
memory_trial() { python3.14 tools/bench_shell_memory.py "$OLD" "$NEW" "$REF" "$@"; }
memory_trial --bash-completion "$CORE" --runs 5
memory_trial --growth --cycles 4 --runs 3
memory_trial --saved-history --runs 9
memory_trial --pty --runs 11
memory_trial --only history-import --runs 17
memory_trial --only scalar-vars --only assoc-index --runs 11
memory_trial --picker 1000 --runs 5
memory_trial --picker 5000 --runs 5
memory_trial --picker 20000 --runs 9
python3.14 tools/bench_loaded_completion.py "$OLD" "$NEW" "$REF" --bash-completion "$CORE" --compat-dir "$SITE" --runs 21
python3.14 tools/bench_picker.py "$OLD" "$NEW" --files 20000 --runs 31
python3.14 tools/bench_history.py "$OLD" "$NEW" --entries 0 100000 --bursts --runs 17
python3.14 tools/bench_login_memory.py "$NEW" --name tonari --cycles 128 --prefill
```

The picker fixture adds one sentinel to prevent common-prefix insertion. Tonari uses Tab, Ctrl-S,
a filter, Ctrl-G and a suffix. Bash pages on Tab and quits with q. Both must pass files/item-Z.
Idle is 100 ms after the third return. Peak at 20k was 3,600 → 3,632 KiB despite lower idle usage.
With stock Cargo release builds, prepending the preview into the full vector alone left 3,248 KiB
unchanged after three shared-prefix filter cycles. Transient allocations reduced that to 2,176 from 3,232
in a second comparison but required 9.674 vs 9.550 ms to open the full list. Combining both took
9.625 ms. Reusing an identical prefix directly avoids the temporary hash and moves.

In the distribution builds the full list opened in 9.577 → 9.532 ms (31 trials), then 9.881 → 9.474
with reversed starting order. Another 61 trials measured 9.933 → 9.697. A late match took
0.276 → 0.283, 0.277 → 0.287 and 0.281 → 0.285 ms respectively. Explicit import took
3.422 → 3.344 ms vs Bash 7.747. Native saved history defers materialization in Tonari.
The first history display took 17.601 → 16.106 vs Bash 1.125 ms. Old Ctrl-R over 100k took
0.567 → 0.571 ms and 0.656 → 0.651 in 41 reversed trials. Keep the 4 MiB read window for speed.

With 438 functions and 166 registrations the login medians were 33.910 → 33.677 vs 58.974 ms.
First Tab took 0.151 → 0.143 vs 2.525. Footprint ranges were 8,112–8,784 → 8,592–8,880 vs
8,928–9,152 KiB. The live malloc count in bytes in a separate login with the same site definitions
was 4,220,496 on both Tonari builds. The increased median footprint remains a cost.
Another login control with HISTSIZE=64 and 50k long entries recorded 5,888 → 5,920 vs 2,624 KiB
after 128 mixed cycles in single sessions. At 32 cycles Bash still held 7,248 KiB in a separate
seven-run comparison. A supplemental mixed-login run stopped on a child setpgid diagnostic from
a -bash session, implementation unconfirmed. The complete repeat passed.

The signed file grew 2,166,160 → 2,166,176 B. Machine code fell 1,953,740 → 1,952,480 B.
Only libSystem is linked. 159 Rust tests passed and 142 focused shell tests completed with one skip.

共通接頭辞の自動挿入を防ぐ1件を加えた。Tonari は Tab、Ctrl-S、絞り込み、Ctrl-G、Bash は
Tab のページ表示を q で終了し、両方とも末尾を追加入力して実引数を確認。3回目の終了から100 ms後に測定。
2万件のピークは3,600 → 3,632 KiB。配列の再利用だけでは待機時に効果がなく、一時領域の利用だけでは
一覧展開が微増した。先頭一致時のハッシュ作成を省いて採用。配布版で一覧展開は9.577 → 9.532 ms、
末尾一致は0.276 → 0.283 ms。履歴の手動読込は3.422 → 3.344 ms。保存履歴の初回表示は遅延読込のため
16.106 ms と Bash の1.125 msより遅い。古い履歴の検索速度を守るため先読み4 MiBは維持した。

補完定義ありのログインは33.910 → 33.677 ms、初回 Tab は0.151 → 0.143 ms。確保中のヒープは同量でも
フットプリントの中央値は320 KiB増えた。長い履歴5万件、HISTSIZE=64 のログインで128回の混合操作後は
単発で5,888 → 5,920 KiB、Bash 2,624 KiB。別の32回試験では Bash も7,248 KiBを保持した。
追加のログイン試験で一度、実装未確認の -bash が子の setpgid 診断を出し中断、再試験は完走。
配布版は全体で16 B増、機械語1,260 B減。Rust 159件成功、関連シェル試験142件中1件スキップ。

<a id="picker-redraw-20261216"></a>
## 2026-12-16 · Moving within a picker page / 同一ページの選択移動

Apple M1, macOS 27.2, APFS, Python 3.14. Save native PGO builds from `sh tools/build-release.sh`
at 2422434 and 8d5af6b as old and post. Rotate fresh PTYs, TERM=xterm-256color, default 80×24.
With 64 words from `complete -W`, show 32, then repeat seven Tabs and seven Shift-Tabs.
Wait for each counter and final cursor restoration. Check Enter passes item-00.
This measures terminal output arrival, excluding initial Tab and emulator painting.
Bash lacks this picker. Median [min–max] ms per sequence, 51 runs.

```sh
python3.14 tools/bench_plan.py ./old ./post --move --runs 51
python3.14 tools/bench_plan.py ./post ./old --move --runs 51
python3.14 tools/bench_plan.py ./old ./post --traverse 1024 --runs 11
```

| Moves / 移動回数 | 2422434 | 8d5af6b | Reversed start, medians / 逆順の中央値 |
|---:|---:|---:|---:|
| 14 | 0.258 [0.236–0.365] | 0.218 [0.196–0.345] | 0.258 → 0.219 |
| 28 | 0.492 [0.454–0.582] | 0.420 [0.372–0.505] | 0.502 → 0.412 |
| 56 | 0.946 [0.887–1.229] | 0.801 [0.723–0.948] | 0.969 → 0.782 |

Mean bytes per move fell from 568 to 166.4. With stock Cargo release builds the initial prototype
cut 56 moves from 0.894 to 0.790 ms over 21 runs. Keep the guarded version, which resolves names
before drafting and preserves full redraw for arbitrary prompt control sequences. Page traversal
controls measured 2.030 → 2.009 ms backwards and 2.136 → 2.020 forwards. Both distributions are
2,166,160 B, above the maintenance guideline. Mach-O `__text` grew 1,952,088 → 1,953,740 B.
Only libSystem in `otool -L`. Linux unmeasured.

tmux 3.8 pane captures with attributes and cursor coordinates matched for both releases through
navigation, paging, resizing to 40×12, filtering and Escape. Checked plain, highlighted, SGR and
erase-screen prompts and Japanese labels. Independent diff and source review at 8d5af6b,
159 Rust tests and 128 editor-related tests passed for the changed behavior.

64候補のうち32件を表示して Tab 7回と Shift-Tab 7回を反復し、毎回件数とカーソル復帰まで待つ。
Enter で item-00 を確認。初回 Tab と端末側の描画は含めず、操作列ごとの中央値［最小–最大］を
ms で示す。Bash に同じ操作はない。1移動の平均は568 → 166.4 B。通常 release の試作も21回の
中央値で56移動が0.894 → 0.790 ms。候補の解決順とプロンプト制御の安全性を保つ版を採用した。
別ページ移動は逆順2.030 → 2.009 ms、順方向2.136 → 2.020 ms。配布物全体は維持目安を超えたまま
同サイズで機械語は1,652 B 増。Linux は未測定。tmux 3.8 で装飾の有無、色・画面消去付きプロンプト、
日本語候補を比較し、移動・ページ切替・縮小・絞り込み・取消後の属性とカーソル位置を含め一致した。

<a id="oss-filter-20261216"></a>
## 2026-12-16 · Picker edits and Alt-Up / 絞り込みの編集と履歴単語

Apple M1, macOS 27.2, APFS, Python 3.14. Run `sh tools/build-release.sh` at 7526130 and 7798988
and save the executables as old and post. Rotate fresh PTYs with isolated HOME, no locale variables
and verified argv. These Tonari editing operations have no direct Bash benchmark.

```sh
for n in 5000 10000 20000; do
  for q in report 報告; do
    python3.14 tools/bench_picker.py ./old ./post --files "$n" --filter-edits "$q" --runs 11
  done
done
python3.14 tools/bench_picker.py ./old ./post --runs 11
python3.14 tools/bench_plan.py ./old ./post --recall --runs 9
```

Ctrl-S after Tab, case ignored. Search for the last number and suffix, add Z, delete it, then
prepend a hyphen with Ctrl-A. Median/p95 ms to visible response after three warmups.
Tab 後に Ctrl-S で大小を区別せず末尾の番号と接尾語を検索。Z を余分に打ち、削除してから
Ctrl-A で先頭にハイフンを追加。各版を交互に実行し、予備3回を除く11回の表示までの中央値/p95（ms）。
一時 HOME で毎回端末を開き、確定した引数も照合。Bash に直接対応する操作はない。

| Files / 件数 | Edit / 操作 | 7526130 | 7798988 |
|---|---|---:|---:|
| 5000 report | First match | 0.159/0.168 | 0.163/0.253 |
| 5000 report | Correct typo | 0.138/0.142 | 0.026/0.057 |
| 5000 report | Prepend | 0.150/0.160 | 0.041/0.047 |
| 5000 報告 | First match | 0.676/0.750 | 0.219/0.279 |
| 5000 報告 | Correct typo | 0.542/0.620 | 0.033/0.042 |
| 5000 報告 | Prepend | 0.549/0.578 | 0.042/0.053 |
| 10000 report | First match | 0.280/0.361 | 0.296/0.352 |
| 10000 report | Correct typo | 0.263/0.438 | 0.033/0.048 |
| 10000 report | Prepend | 0.268/0.313 | 0.046/0.070 |
| 10000 報告 | First match | 1.173/1.260 | 0.307/0.348 |
| 10000 報告 | Correct typo | 1.034/1.129 | 0.036/0.055 |
| 10000 報告 | Prepend | 1.044/1.094 | 0.052/0.082 |
| 20000 report | First match | 0.486/0.495 | 0.503/0.626 |
| 20000 report | Correct typo | 0.461/0.483 | 0.038/0.044 |
| 20000 report | Prepend | 0.483/0.506 | 0.046/0.060 |
| 20000 報告 | First match | 2.247/2.443 | 0.429/0.965 |
| 20000 報告 | Correct typo | 2.013/2.354 | 0.036/0.083 |
| 20000 報告 | Prepend | 2.034/2.216 | 0.057/0.079 |
| Control / 対照 | Open file choices | 9.943/10.747 | 9.921/11.043 |
| Control / 対照 | Filter, many matches | 0.045/0.070 | 0.045/0.060 |
| Control / 対照 | Filter, late match | 0.252/0.274 | 0.276/0.317 |
| Control / 対照 | Extend a single match | 0.037/0.082 | 0.039/0.050 |
| Control / 対照 | Extend a miss | 0.036/0.053 | 0.031/0.041 |
| Control / 対照 | Repeated history, first Tab | 0.532/0.567 | 0.523/0.578 |
| Control / 対照 | Repeated history, open choices | 0.027/0.036 | 0.025/0.043 |
| Control / 対照 | Distinct history, first Tab | 0.992/1.086 | 0.975/1.018 |
| Control / 対照 | Distinct history, open choices | 0.026/0.034 | 0.027/0.029 |

Alt-Up after pasting a query of N/2 copies of a followed by b. Skip the newer word of N copies
of a and the indicated suffix. Accept the older query plus WIN. Median [min–max] ms over nine runs.
検索語は a を N/2 個と b。貼り付け後の Alt＋↑ で a が N 個と表の末尾文字からなる新しい単語を飛ばし、
古い一致語（検索語＋WIN）を確定。9回の中央値［最小–最大］（ms）。é は C ロケールでの非 ASCII 入力。

| N | Suffix / 末尾 | 7526130 | 7798988 |
|---:|---|---:|---:|
| 4096 | x | 3.927 [3.826–5.744] | 0.19 [0.154–0.297] |
| 4096 | é | 5.927 [5.601–7.82] | 0.321 [0.301–0.452] |
| 8192 | x | 14.91 [14.681–15.429] | 0.268 [0.251–0.291] |
| 8192 | é | 21.824 [21.456–22.326] | 0.37 [0.336–0.406] |
| 16384 | x | 58.181 [57.682–58.662] | 0.388 [0.373–0.424] |
| 16384 | é | 85.006 [84.16–85.374] | 0.504 [0.453–0.542] |

Reversing the initial order for 31 runs at 20k confirmed a small cost on ASCII first search
(0.484 → 0.498 ms) and the late-match control (0.248 → 0.267). Correction fell from 0.462
to 0.031 ms. Keep the change for edits, mixed names and long near misses. With plain
`cargo build --release --locked`, 17 runs on 20k 報告 names gave baseline / first prototype /
b5e81ee medians of 1.046 / 0.364 / 0.383 ms for first search and 0.886 / 0.038 / 0.034 for
correction. Sharing a finder slot and reading saved rows directly saved 16 B (3,107,904 to
3,107,888) with mixed timing results. The first unbracketed 16k PTY trial stalled during input.
Use bracketed paste before starting the timer and different command names to exclude line hints.

Native PGO file bytes fell from 2,166,176 to 2,166,160, above the maintenance guideline.
Mach-O `__text` grew from 1,951,468 to 1,952,088 B. Only libSystem appears in `otool -L`.
Independent review of b5e81ee and recheck through 7798988 covered interrupted scans, ranking,
locale boundaries and history recall. 159 Rust tests and 127 picker/completion/recall/history
tests passed. Linux timing remains unmeasured.

2万件で先に実行する版を逆にして31回測定。ASCII 初回は 0.484 → 0.498 ms、末尾一致の対照は
0.248 → 0.267 ms と微増した。訂正は 0.462 → 0.031 ms。訂正・混在名・長い不一致語での効果から採用。
通常 release の「報告」2万件17回で、変更前・初版・b5e81ee の順に初回は 1.046 / 0.364 / 0.383 ms、
訂正は 0.886 / 0.038 / 0.034 ms。探索器の格納先を共用し保存した番号を直接読む変更は速度に一長一短が
あり、16 B 小さい版を残した。16k の通常入力で計測前に停止したため貼り付けモードを使い、履歴の
コマンド名も変えて行のヒントを除外した。配布版は全体で16 B 減、機械語は620 B 増。維持目安は超過。
独立レビューと再確認で走査中断・順位・ロケール境界・履歴を検証。Rust 159件と関連端末試験127件が通過。
Linux の速度は未測定。

<a id="reverse-fields-20261216"></a>
## 2026-12-16 · Picker traversal and printf fields / 候補巡回と書式の繰り返し

Apple M1, macOS 27.2, APFS, Python 3.14, GNU Bash 5.3.20. Compare 1130bb7 and 70864f3 built with
`sh tools/build-release.sh` and fresh native PGO. Rotate binaries between runs. Median [min–max] in ms.

| Workload / 操作 | 1130bb7 | 70864f3 | Bash |
|---|---:|---:|---:|
| source | 27.207 [26.115–47.502] | 28.093 [26.237–58.146] | 50.065 [48.59–56.574] |
| fields | 10.459 [9.994–10.926] | 9.785 [9.424–10.878] | 57.513 [55.852–61.953] |
| fixed-2 | 14.069 [14.026–15.266] | 12.925 [12.78–13.036] | 60.897 [60.468–61.567] |
| fixed-4 | 14.807 [14.748–14.982] | 13.104 [12.93–15.296] | 61.477 [60.265–65.521] |
| fixed-8 | 15.81 [15.39–16.782] | 14.603 [14.093–15.413] | 66.429 [60.235–81.362] |
| single | 5.271 [5.205–5.593] | 5.394 [5.243–6.491] | 71.343 [70.242–81.777] |
| fallback | 0.632 [0.599–0.664] | 0.623 [0.571–0.738] | 135.162 [134.603–136.993] |
| parameters | 9.002 [8.881–9.893] | 9.062 [8.748–9.359] | 134.977 [133.684–139.162] |
| nosort slash 4096 | 5.299 [5.206–5.431] | 0.108 [0.106–0.109] | — |
| unmarked slash 4096 | 5.487 [5.299–10.835] | 0.082 [0.08–0.163] | — |
| reverse 4096 | 10.098 [9.743–14.017] | 8.678 [8.454–9.524] | — |
| forward 4096 | 8.837 [8.455–9.026] | 8.596 [8.45–8.908] | — |
| nosort slash 8192 | 10.484 [10.299–10.664] | 0.177 [0.173–0.182] | — |
| unmarked slash 8192 | 10.639 [10.286–10.892] | 0.134 [0.13–0.145] | — |
| reverse 8192 | 22.469 [21.965–22.843] | 17.444 [17.142–18.856] | — |
| forward 8192 | 18.086 [17.673–18.379] | 17.846 [17.382–18.164] | — |
| nosort slash 16384 | 20.61 [20.19–20.829] | 0.298 [0.288–0.352] | — |
| unmarked slash 16384 | 21.838 [20.627–22.688] | 0.247 [0.24–0.255] | — |
| reverse 16384 | 53.763 [53.595–56.114] | 34.543 [34.066–35.037] | — |
| forward 16384 | 35.167 [35.016–35.928] | 34.471 [33.8–34.93] | — |

```sh
python3.14 tools/bench_plan.py BASE FINAL /opt/homebrew/bin/bash --runs 9
for n in 4096 8192 16384; do
    python3.14 tools/bench_plan.py BASE FINAL --traverse "$n" --runs 5
done
python3.14 tools/bench_picker.py BASE FINAL --runs 9
python3.14 tools/bench_picker.py BASE FINAL --runs 9 --accept-first
python3.14 tools/bench_completion.py BASE FINAL --listing --runs 5
```

- **Picker.** With a filename callback and 32 choices per screen, start at the first or last row, time
  the sequence of PageDown or PageUp keys through each visible counter and verify the resulting argument.
  The 16,384-entry result covers 511 page turns. The slash cases time one `/` in Ctrl-S through the
  updated footer or empty result. Both continue typing after selection and check the saved argument.
  A first driver waited for an uncolored filename after Backspace and timed out on SGR. Use the footer.
- **Printf.** Format 512 integers 500 times per sample in an already running shell, varying only the
  number of `%04d,` conversions in the format. Check the complete last output, stderr and status.
  An ordinary release comparison (11 rotations, 3,107,888 → 3,107,904 → 3,107,904 B) at four
  conversions took 11.463 → 10.310 → 9.933 ms with four cached slots then the one-byte separator shortcut.
  The mixed `%s:%04d,` control took 8.337 → 8.388 → 7.804 ms. These exploratory runs overlapped compilation.
  Only use the separate distribution comparison above for final timings.

M1 実機で配布版を個別に学習し、交互に測った。表はミリ秒の中央値と範囲。
1画面32件で順方向と逆方向に移動し、各ページの表示を待つ。16,384件の値は511回の合計。
絞り込みは Ctrl-S 内の `/` 1打から表示まで。どちらも続けて入力し、確定後の実引数を検証する。
初回の試験は色付きの名前を待ち損ねたためフッターを使った。printf は整数512個を500回処理し、
1書式内の変換数だけを変えて結果を検証した。通常リリースの試作比較はビルドが並行したため参考値。

**Size and verification / サイズと検証.** At 1130bb7 / cc6a103 / 70864f3 the signed file was
2,166,160 / 2,166,176 / 2,166,176 B. Machine code was 1,951,480 / 1,950,552 / 1,951,468 B.
The changes to the bit sets, format loop and filter left whole-file size 16 B higher and machine code
12 B smaller. The final build links only libSystem and exceeds the maintenance guideline by 166,176 B.
No Linux or network filesystem measurements. Independent diff and source review of cc6a103
and incremental review of 70864f3 found no outstanding defects. A separate 100-pair comparison
on ordinary releases matched Bash stdout, stderr and status. Pair the ten conversions
`%d %02d %*s %.*d %.2Q %q %s %b %02x %+d` as A and B, use `A:B%%A!B%s%04d\n` and pass
`3 2 4 1` eight times per call. See also the [compatibility checks](compatibility.md).

変更前から配布ファイルは16バイト増え、機械語は12バイト減った。維持目安を166,176バイト超える。
Linux とネットワーク上は未計測。差分・関連コードの独立レビューと追加差分の再確認で未解決の指摘はない。
通常リリースの上記100組の試験では Bash と出力、診断、終了値が一致した。

**Controls / 対照試験.** A reversed 17-run comparison without Bash gave 14.707 → 13.092 ms
for four fields (outliers at 90.485 and 60.025), 5.356 → 5.341 for one group and 28.331 → 28.324
for sourcing. Second Tab at 20,000 files took 0.077 → 0.075 ms, late filtering 0.247 → 0.252,
listing 10,000 files 16.829 → 16.915. The speedups are specific to repeated fields, reverse
paging and slash filters. Rust tests passed (155 + 4). The final distribution executable passed
141 tests with two skips in `tests/shell.py FINAL -k completion -k picker -k printf -k slash -k quote -k compgen`
using Homebrew Bash.

順番を逆にした17回の再計測でも固定4変換は短縮し、1組だけの書式と再読込はほぼ同じ。
効果を確認した範囲は複数の反復変換、逆方向のページ送り、スラッシュによる絞り込み。
Rust 試験159件、配布版の関連試験141件が成功し、2件はスキップした。

<a id="plan-trials-20261216"></a>
## 2026-12-16 · First performance trials / 高速化計画の初回試行

Apple M1, macOS 27.2, APFS, GNU Bash 5.3.20, Python 3.14, Homebrew bash-completion 2.18.0.
Native `sh tools/build-release.sh` with independent stock training on e60e10b and bc71b22.
Rebuild both revisions and run the following drivers from the updated tree with the two paths.
Script timings exclude process startup. Terminal timings include the visible response.
All times are milliseconds. Scripts and paged Alt-? show median [min–max], PTYs show median / p95 unless noted.

Apple M1 実機で上記2版を通常の配布手順で個別に学習し、交互に測定した。単位はミリ秒。
スクリプトは起動済みシェルで中央値と範囲、端末は特記以外は入力から画面までの中央値と95パーセンタイル。

| Workload / 操作 | e60e10b | bc71b22 | Bash |
|---|---:|---:|---:|
| 20k files, second Tab / 2万件の2回目 | 9.736/10.259 | 0.079/0.193 | — |
| Accept and execute / 確定と実行 | 0.630/0.690 | 0.428/0.510 | — |
| Direct Ctrl-S / 直接絞り込み | 9.745/10.981 | 9.583/10.127 | — |
| Filter last / 末尾まで絞る | 0.252/0.270 | 0.250/0.274 | — |
| Alt-? first screen / 1万件の先頭画面 | 33.102 [30.870–36.472] | 5.755 [5.447–6.021] | — |
| List 10k / 1万件全表示 | 36.819/38.907 | 17.586/18.432 | 92.701/95.372 |
| List 10 / 10件全表示 | 0.239/0.388 | 0.236/0.331 | 0.142/0.227 |
| Source ×2,000 / 再読込 | 31.550 [31.335–33.147] | 27.310 [26.771–28.133] | 50.049 [49.748–50.795] |
| Format ×256 ×500 / 複数組 | 10.740 [10.617–11.021] | 10.126 [9.997–10.650] | 56.522 [55.988–57.054] |
| Single ×30k / 1組 | 5.373 [5.154–5.711] | 5.564 [5.253–5.799] | 72.903 [70.714–78.596] |
| Two parameters ×50k / 引数2つ | 9.675 [9.521–10.373] | 9.135 [8.969–9.482] | 137.529 [135.466–145.599] |
| Unset fallback / 未設定 | 0.630 [0.596–0.714] | 0.638 [0.608–0.678] | 138.433 [135.591–145.574] |
| Loaded login, range / 定義読込あり | 33.336 [31.190–44.863] | 33.897 [31.821–43.677] | 58.641 [56.507–64.555] |
| First Tab, range / 初回補完 | 0.150 [0.132–0.168] | 0.147 [0.138–0.221] | 2.503 [2.249–2.831] |
| Empty rc / 設定なし | 3.260/3.564 | 3.232/3.624 | 8.089/8.833 |
| Append / 末尾入力 | 0.032/0.079 | 0.029/0.039 | — |
| Insert near head / 先頭付近 | 0.115/0.137 | 0.116/0.198 | — |
| Oldest of 32k hints / 最古の履歴候補 | 0.597/0.667 | 0.553/0.685 | — |

Signed file / 署名済みファイル 2,149,568 → 2,166,160 B (+16,592).
Mach-O `__text` 1,947,368 → 1,951,480 B (+4,112). Both link only libSystem. The batch adds a Darwin
attribute reader, deferred picker and pager paths, and specialized format and argument handling.
The result exceeds the maintenance guideline by 166,160 B and remains 333,840 B below the hard limit.
The independently trained final release had no profile warnings.

属性一括読取、選択・一覧での遅延処理、書式と引数の専用処理を加えた。維持目安を166,160バイト超過し、
上限まで333,840バイト。最終配布版は個別に再学習し、プロファイル警告なし。

```sh
BASH_REF=/opt/homebrew/bin/bash
python3.14 tools/bench_plan.py BASE FINAL "$BASH_REF" --runs 11
python3.14 tools/bench_plan.py BASE FINAL --page --runs 11
python3.14 tools/bench_picker.py BASE FINAL --accept-first --runs 11
python3.14 tools/bench_picker.py BASE FINAL --runs 11
python3.14 tools/bench_completion.py BASE FINAL --listing --bash "$BASH_REF" --runs 11
python3.14 tools/bench_loaded_completion.py BASE FINAL "$BASH_REF" --runs 13 \
  --bash-completion /opt/homebrew/share/bash-completion/bash_completion --compat-dir /opt/homebrew/etc/bash_completion.d
python3.14 tools/bench_editing.py BASE FINAL --runs 17 --case append --case 'insert near head'
python3.14 tools/bench_history.py BASE FINAL --runs 11 --local-hints --entries 32000
python3.14 tools/bench_login.py FINAL --previous BASE --bash "$BASH_REF" --runs 21 --rcfile /dev/null
```

- **Picker.** First prototype, ordinary release, seven runs. Deferring expansion on Ctrl-S cut open time
  from 10.048 to 0.081 but the first filter key went from 0.042 to 9.773. Skipping expansion for a shared
  prefix moved the cost to a later match (0.226 → 9.713). Retain eager filter entry. Time ordinary Tab
  separately through the saved argument. Bash has no equivalent live picker.
- **Parsing.** A temporary timer around `session_source_at` during noninteractive sourcing of the installed
  core with the site directory above summed 29.1–29.3 ms across calls over 10 µs in three runs. Nested calls
  may overlap. This is a diagnostic, not a breakdown of interactive login. Test reuse with 2,000 reads of a
  function containing a 512-byte literal. A fresh shell has no entries. Avoid persisting the AST until the
  cost and correctness of serializing read options, diagnostics and source locations can be checked.
- **Arguments.** The first prototype copied earlier arguments before discovering a missing parameter.
  For the `fallback` case at 1,000,000 bytes × 1,500 iterations, six review trials took 47–57 → 91–106 ms.
  After resolving the pair first, independent replay gave 37.07 → 38.11 ms median with a 475 ms cold outlier.
  Bash exceeded the driver timeout at full scale. The shared control uses 131,072 bytes × 128.
- **Listing.** `--page` times Alt-? through the first More prompt with confirmation off and checks the
  next key after q. The full listing checks all 10,000 executable names with paging disabled. Only bare
  names qualify for Darwin bulk reads. Network storage and Linux were unavailable for this run.

Ctrl-S 遅延案は最初の絞り込み、次の試作は末尾への絞り込みに走査時間が移ったため見送った。
通常の Tab を確定まで別に測る。解析時間の計装値は入れ子の可能性があり、対話起動の内訳には使わない。
同一プロセスでの再読込を対象とし、永続化は解析条件・診断・位置情報の保存と復元の検証まで保留。
引数の未設定時の二重コピーは2つの値を先に確認して解消。大きい再現例で Bash が時間切れになったため
共通比較は縮小した。ページ送りは最初の画面、全件表示は最後まで検証した。ネットワーク上と Linux は未測定。

**PGO trial / 学習条件の試行.** At 9e5c8f4 use the same trainer and stock workload, then merge one
extra raw profile running the following with `LC_ALL=C` and `--norc --noprofile -c`.

```bash
a=one; b=two
for ((i=0;i<128;i++)); do printf -v s "%s:%04d," "$a" 1 "$b" 2; done
[[ $s == one:0001,two:0002, ]]
```

Compare both with `TONARI_PGO_PROFILE` using the drivers above (9 trials, 21 edits and startups).
Both files were 2,166,160 B. Machine code grew from 1,951,744 to 1,955,416 B. Repeated fields
improved from 10.680 to 9.511, empty startup 3.312 to 3.227. Append was 0.028 to 0.032 and
oldest hint 0.590 to 0.634. Both experimental profiles discarded the same zero-count listing function
after a control-flow edit. Keep stock training given mixed timings and no file saving. Retrain the final
candidate from scratch.

同じ学習用実行ファイルに上の処理を追加した試作は、書式の繰り返しが速くなった一方で履歴と入力に
改善がなく、全体サイズは同じで機械語は3,672バイト増えた。両試作で一覧関数の未実行の計数が
制御フロー変更により破棄された。学習手順は維持し、最終版は改めて学習した。

**Controls / 対照試験.** Reversing the two Tonari builds (21 script, 31 loaded login, 51 edit trials)
gave 31.080 → 26.541 for source, 10.653 → 10.092 for repeated fields and 9.637 → 9.050 for argument
pairs. The single-group median rose again, 5.191 → 5.330 per 30,000 (about 5 ns per call). Keep
the repeated-field gain. Loaded login was 32.982 → 32.986 with 438 functions and 166 registrations.
Head insertion p95 was 0.137 → 0.136. No cold login improvement established. The 10-name listing
remains slower than Bash by 0.094 ms in the main run.

順番を逆にしても再読込、複数組の書式、引数2つで短縮した。書式1組は1回約5 ns 遅くなったが、
複数組の短縮を採った。定義読込ありの起動はほぼ同じで、初回起動の短縮は確認できなかった。
10件の全表示は Bash より0.094 ms 遅い。

**Review / レビュー.** Independent diff and source review at 9e5c8f4, incremental fallback review at
bc71b22. The final native binary passed 207 shell tests with two skips (`tests/shell.py FINAL -k picker
-k completion -k printf -k source -k loop -k eval -k history`, Homebrew Bash reference).
The earlier isolated hint timeout did not recur. Rust tests passed (154 + 4). Strict Clippy on the base
and the trial both reported the same 16 test-target diagnostics. Future measurements could cover reverse
paging with directory marks disabled and multiple fixed conversions per format.

差分と関連ソースの独立レビュー後、引数未設定の修正を再確認した。最終配布版の関連試験は207件成功、
2件スキップ。途中で一度出たヒントのタイムアウトは再現しなかった。Rust は158件成功。
厳格な Clippy では基準と試作の両方でテスト対象に同じ16件の診断が出た。
ディレクトリ印なしの逆順ページ移動と、書式内の複数の固定変換は追加計測の候補。

<a id="shell-quoting-20261216"></a>
## 2026-12-16 · Shell quoting / 引用処理

Apple M1, macOS 27.2, LC_ALL=C, GNU Bash 5.3.20. Ordinary `cargo build --release --locked` binaries are all 3,107,824 B before packaging. The driver checks stdout, stderr and status against the expected bytes and Bash. It starts each shell, waits for a ready line, then sources the script, with one warmup and nine rotating samples. The three long cases use `printf -v dst %q` 2,000 times on 1,792-byte operands. Short cases print 12 arguments per invocation. Medians in ms.

| Case / 入力 | 1910926 | Fixes e5e8598 | Shared predicate 4e36640 | Bash |
|---|---:|---:|---:|---:|
| Short / 短い語 | 3.775 | 3.624 | 3.554 | 13.055 |
| Newline / 改行 | 3.642 | 3.687 | 3.470 | 13.098 |
| Single quoting / 単一引用 | 3.740 | 3.757 | 3.660 | 18.828 |
| Path / パス | 18.561 | 9.509 | 8.070 | 58.339 |
| Spaces / 空白あり | 17.311 | 9.638 | 8.711 | 59.030 |
| Dense punctuation / 記号のみ | 16.304 | 16.355 | 16.259 | 61.043 |

```sh
python3 tools/bench_loop_allocations.py BASE FIXES FINAL /opt/homebrew/bin/bash --bash /opt/homebrew/bin/bash --samples 9 --only quote quote-ansi quote-single quote-path quote-spaces quote-dense
```

Path ranges were 18.250–18.863 and 7.542–8.540 ms, spaces 17.067–17.712 and 8.540–10.690. Dense punctuation stayed within noise. The initial optimization alone (d97cc10) measured 9.268 and 9.280 ms for the first two long cases. Sharing all ASCII whitespace tests increased the latter from 9.317 to 11.942 ms in a separate run. Keep the common punctuation predicate and let printf check only space after ANSI quoting has handled controls. Apple Bash 3.2 differed on tilde spelling, so the exact check requires Bash 5.3. An early test invocation ran before the binary copy finished and failed. Rerunning on the completed artifact passed 114 with two skipped.

同じ実機の起動済みシェルで1回予熱し、順番を交替して9回測った。長い入力は1,792バイトを2,000回引用する。通常のパスの範囲は18.250～18.863から7.542～8.540 ms、空白ありは17.067～17.712から8.540～10.690 ms。記号だけでは差は小さい。最初の高速化だけではそれぞれ9.268、9.280 ms。空白判定も共通化した試作は空白ありで9.317から11.942 ms に伸びた。制御文字を処理済みの printf はスペースだけを判定し、記号の判定を共有する。Apple Bash 3.2 はチルダの出力が異なる。バイナリのコピー前に開始した試験は失敗し、コピー完了後の再試験で114件成功、2件スキップ。

### Apple arm64 shipping build / macOS arm64 配布版

At 4e36640, `tools/build-release.sh` on the M1 (nightly-2026-11-20) produced 2,165,936 B, including 1,954,608 B in `__TEXT,__text`. Reuse its saved profile with `TONARI_PGO_PROFILE` and build cb7ef75 at threshold 56. The signed file measured 2,149,584 B and machine code 1,947,324 B. The whole file fell by 16,352 B and machine code by 7,284 B. A threshold-48 screen used separate training and measured 2,149,728 B. Its associative join was slower twice (3.973 → 4.219 and 3.870 → 4.035 ms). Training differs, so this does not isolate the effect of 48.

| Native median, ms / 実機中央値 | 64 | 56 | Bash 5.3.20 |
|---|---:|---:|---:|
| Clean startup / 起動 | 3.149 | 3.086 | 7.933 |
| Startup, 8 MiB journal / 履歴あり | 3.948 | 3.898 | — |
| Associative joins / 連想配列の結合 | 3.848 | 3.868 | 23.279 |
| Function definitions / 関数定義 | 1.294 | 1.281 | 3.631 |
| Indexed listing / 添字配列の表示 | 2.379 | 2.359 | 4.506 |
| Scalar declaration / 変数の表示 | 6.688 | 6.645 | 16.974 |
| Open picker / 一覧の展開 | 9.860 | 9.900 | — |
| Filter to last / 末尾へ絞り込み | 0.233 | 0.234 | — |
| Distinct history, first Tab / 異なる履歴 | 0.952 | 0.944 | — |
| Plain ASCII key / 英字入力 | 0.052 | 0.052 | — |
| Japanese commit / 日本語入力 | 0.129 | 0.132 | — |

```sh
python3 tools/bench_startup.py T64 T56 --bash /opt/homebrew/bin/bash --runs 11
python3 tools/bench_scripts.py T56 --previous T64 --bash /opt/homebrew/bin/bash --runs 31 --timing started --case r7-array-assoc --case function-definitions --case declare-indexed-list --case r7-declare
python3 tools/bench_picker.py T56 T64 --runs 31 --locale ja_JP.UTF-8
python3 tools/bench_key_paint.py T56 --previous T64 --runs 31 --case 'plain ASCII' --case 'Japanese commit'
```

An initial 11-run filter sample raised p95 from 0.279 to 0.584 ms. Reversing the order and running in isolation gave 0.241 and 0.242 ms. Reversing key tests for 41 samples gave 0.122 → 0.123 ms for ASCII and 0.081 → 0.074 ms for Japanese. The small differences varied between runs. Keep 56 on Apple arm64. Linux flags are unchanged.

M1 で同一の学習結果を使い、LLVM が繰り返し現れる機械語を共通化する閾値を64から56に変更した。配布ファイルは16,352バイト、機械語は7,284バイト減った。48の試作では連想配列の結合が2回とも遅くなったが、別途学習したため閾値単独の影響は未確定。初回11回の比較では絞り込みの95パーセンタイルが0.279から0.584 ms に伸びた。順序を逆にし、他の計測と重ねず31回測ると0.241と0.242 ms だった。キー入力も順序を逆にして41回測り、英字は0.122 → 0.123 ms、日本語は0.081 → 0.074 ms。差は試行ごとに変わるため macOS arm64 だけ56を採用した。

**Fresh training.** The shipping recipe at cb7ef75 produced 2,149,568 B (1,946,824 B machine code), versus 2,165,936 B (1,954,492 B) at 1910926. Both use only libSystem. Repeat the first loop command with these two artifacts and Bash. In that order the medians were 24.887 / 11.559 / 58.451 ms for paths, 22.427 / 12.491 / 56.416 ms with spaces and 23.657 / 23.784 / 58.327 ms for dense punctuation. The latter ranges overlapped (23.623–23.716 vs 23.324–24.430 ms). The new shipping build passed 114 focused checks with two platform skips.

**再学習。** 通常の配布手順で学習し直すと、1910926 の2,165,936バイトから2,149,568バイトに縮んだ。維持目安を149,568バイト超える。上のループ試験で通常のパスは24.887から11.559 ms、空白ありは22.427から12.491 ms に短縮した。記号だけの入力は23.657から23.784 ms で測定範囲が重なった。配布版で関連試験114件が成功し、プラットフォーム依存の2件をスキップした。

<a id="completion-grid"></a>
## 2026-12-16 · Completion layout and navigation / 補完一覧と候補移動

macOS arm64 M1, APFS, GNU Bash 5.3.20, `cargo build --release --locked`, fresh PTYs and rotating order. Median / p95 in ms. Base bc33211 (3,107,808 B), first working grid (3,107,824 B), a9ce86d (3,107,824 B), before distribution packaging. The prototype measured each cell again during output and copied the basename before the collation cutoff. The final version reuses measured widths, counts ASCII cells directly and rejects losing symlinks before copying names.

| Key to visible response / 入力から表示まで | Base | Prototype | Final | Bash |
|---|---:|---:|---:|---:|
| Tab, 4,000 symlinks / リンク4千件 | 2.262 / 2.673 | 2.649 / 2.900 | 2.678 / 2.942 | 38.113 / 40.356 |
| Next character / 次の文字 | 0.020 / 0.033 | 0.021 / 0.067 | 0.021 / 0.071 | — |
| Open picker, 20,000 files / 2万件を展開 | 9.989 / 10.306 | 9.869 / 10.367 | 9.930 / 10.136 | — |
| Last match / 末尾へ絞り込み | 0.235 / 0.382 | 0.214 / 0.252 | 0.211 / 0.224 | — |
| List 10 / 10件表示 | 0.210 / 0.254 | 0.211 / 0.292 | 0.217 / 0.250 | 0.153 / 0.202 |
| List 10,000 / 1万件表示 | 36.619 / 46.267 | 36.427 / 49.791 | 36.603 / 44.241 | 92.769 / 101.884 |

```sh
python3 tools/bench_picker.py BASE PROTOTYPE FINAL --locale ja_JP.UTF-8 --files 4000 --symlinks --first-page --runs 13 --bash /opt/homebrew/bin/bash
python3 tools/bench_picker.py BASE PROTOTYPE FINAL --locale ja_JP.UTF-8 --runs 9
python3 tools/bench_completion.py BASE PROTOTYPE FINAL --listing --runs 19 --bash /opt/homebrew/bin/bash
```

The first marker is the eighth visible filename. The test checks the continued argument. Bash uses show-all-if-ambiguous. The listing fixture disables confirmation and paging and checks all names plus a queued character. Bash has no equivalent live picker. A separate 13-run list comparison gave 33.224, 33.860 and 32.901 ms for 10,000 names. Width reuse avoided duplicate scans but the timing gain varied. At 80×24 the 14-file fixture now shows all 14 on Tab instead of eight. Retaining up to 32 names adds about 0.42 ms to the link-heavy first page. Keep the bounded page for visibility. A ten-entry listing took 0.064 ms longer than Bash and missed the ratio target.

同じ実機で通常リリース版を交互に実行し、中央値と95パーセンタイルを記録した。初回は8件目が見えるまでを測り、続けて入力した引数を確認した。全件表示は確認とページ送りを無効にし、全候補と先行入力を検証した。試作後は表示幅を再利用し、ASCII は直接数え、照合順で圏外のリンクは名前のコピー前に除外した。別の13回比較で1万件表示は順に33.224、33.860、32.901 ms。重複走査は減ったが短縮幅にはばらつきがある。80桁24行で14件中8件しか見えなかった例が全件表示になった。最大32件を保持するためリンクが多い初回表示は約0.42 ms 増えたが、表示件数を優先した。10件表示は Bash より0.064 ms 長く目標比に届いていない。

<a id="completion-continuation-20261216"></a>
## 2026-12-16 · Completion after #97 / #97 後の補完

macOS arm64 M1, APFS, GNU Bash 5.3.20, `cargo build --release --locked` at 0609d8f and 9f90c25 (3,091,264 → 3,091,296 B before distribution packaging). Fresh PTYs, three warmups and rotating order. Each trial checks the resulting argument. Medians / p95 in ms, ja_JP.UTF-8.

| Operation / 操作 | Base / 変更前 | Candidate / 変更後 | Bash |
|---|---:|---:|---:|
| Next key during 100 ms lstat / 遅延中の次のキー | 110.069 / 110.351 | 1.520 / 1.599 | — |
| First page, 4,000 symlinks / リンク4千件 | 14.155 / 15.021 | 2.278 / 2.440 | 37.925 / 38.905 |
| Expand picker, 20,000 files / 2万件を展開 | 10.334 / 10.911 | 10.093 / 10.812 | — |
| Filter to last file / 末尾の1件 | 1.682 / 1.964 | 0.225 / 0.268 | — |
| First Tab, 2,001 distinct records / 異なる履歴 | 3.393 / 3.514 | 0.863 / 0.931 | — |
| First Tab, repeated records / 重複履歴 | 0.465 / 0.529 | 0.444 / 0.495 | — |

```sh
python3 tools/bench_inline_completion.py BASE NEW --slow-lstat --runs 11
python3 tools/bench_picker.py BASE NEW --locale ja_JP.UTF-8 --files 4000 --symlinks --first-page --runs 15 --bash /opt/homebrew/bin/bash
python3 tools/bench_picker.py BASE NEW --locale ja_JP.UTF-8 --runs 21
```

The injected delay starts when typing the e in `echo sample` along the hint for `sample-long`. The measured key is the following x. A first picker run waited for the ASCII selection mark under UTF-8 and timed out. The locale fixture now requests that mark explicitly. Bash has no equivalent journal, idle hint or filter. The first working literal scanner and directory cache took 1.097 / 1.183 ms for distinct rows. Skipping impossible ranks and borrowing current-directory paths for metadata cache hits reduced that to 0.855 / 0.963 in 15 interleaved trials. In a separate 21-trial comparison the filter still took 1.804 / 2.086 before replacing 157 idle polls with queued-byte checks, then 0.221 / 0.250. The shared-prefix filter (`item`) stayed at 0.037–0.038 ms. The full picker still enumerates the directory.

We dropped per-worker Candidate buffers. With `python3 tools/bench_completion.py A B --listing --runs 31`, 10,000 executable marks measured 35.331 / 38.073 vs 35.090 / 38.883 ms. A preceding 15-run comparison gave 36.005 vs 33.730 ms (Bash 91.635). A local C control alternating 10,000 fstatat/faccessat pairs on executable files seven levels down gave 63–65 ms with both AT_FDCWD and a parent descriptor after warmup. The small differences do not justify extra path and descriptor handling.

実機の通常リリース版で3回予熱し、順番を交替した。表は中央値と95パーセンタイル。薄い候補に沿って e を打つと検査を100 ms 遅らせ、続く x の描画を測る。初回は UTF-8 の選択記号が違って時間切れになり、試験側で ASCII 表示を指定した。履歴・薄い候補・絞り込みは独自機能。単純行の読み取りとディレクトリ再利用を実装した時点の1.097 ms から、順位による除外と現在地のパスの借用で0.855 ms になった。絞り込みは157回の空振りの poll を入力バイト数の確認に替え、1.804 ms から0.221 ms に短縮した。一覧の作業バッファ再利用と親ディレクトリの記述子を使う案は安定した効果が小さく見送った。

**Review rerun at 8eea3fa** (3,107,808 B). The same commands gave 110.103 → 1.519 ms during lstat, 13.411 → 2.120 ms for symlinks (Bash 36.664), 9.397 → 9.073 ms to open, 1.737 → 0.202 ms to filter and 3.139 → 0.797 ms for distinct history. In C order, `python3 tools/bench_inline_completion.py BASE NEW --runs 11` gave 7.619 → 7.629 ms for the initial 20,000-file hint and 0.106 → 0.157 ms for its continuation. The extra 51 µs validates the directory after mutation. A separate 11-run rotating check of `set -- 場所/folder/…/*; printf '%s\n' "$@"` (eight folder levels, 2,000 files item-0000 through item-1999, ja_JP.UTF-8, full output checked, fresh shells) gave medians 10.880 → 5.787 ms vs Bash 73.471. Before skipping the shared parent, the first implementation took 10.951 ms.

**レビュー後の再測定。** 上記コマンドで遅延中の入力、リンク、絞り込み、履歴の改善を再確認した。C 順で通常ファイル候補を引き継ぐ場合は親の更新を調べるため51 µs 増えた。日本語の親の下に8階層を置いた2千件の展開では共通部分の省略で10.951 ms が5.787 ms になった。

<a id="completion-speed-20261216"></a>
## 2026-12-16 · Completion speed audit after #94 / #94 後の補完速度の見直し

macOS arm64, base e23f8f8, local `cargo build --release --locked` (3,074,608 → 3,074,624 B), GNU Bash 5.3.20, fresh PTYs, three warmups and alternating order at each tool's default run count. Every trial verifies the result or argv.

| Median / p95 ms | Base / 変更前 | Final / 変更後 | Bash |
|---|---:|---:|---:|
| `--listing`, 10,000 executable files / 実行ファイル1万件の一覧 | 71.670 / 73.536 | 28.120 / 28.287 | 87.361 / 88.601 |
| `--listing`, 10 files / 10件 | 0.186 / 0.203 | 0.191 / 0.200 | 0.127 / 0.134 |
| Picker: Distinct history, first Tab / 異なる履歴2,001件 | 3.686 / 3.760 | 3.139 / 3.199 | — |
| Picker: Repeated history, first Tab / 重複履歴 | 0.682 / 0.752 | 0.408 / 0.430 | — |
| `--project` cross-command path / 他コマンドのパス | 1.015 / 1.117 | 0.593 / 0.632 | — |
| `--project` empty option value / 空のオプション値 | 0.865 / 0.991 | 0.449 / 0.468 | — |
| `--scan-key` key 1 ms after Tab / Tab 直後のキー | 0.099 / 0.118 | 0.081 / 0.121 | — |

Commands: `python3 tools/bench_completion.py BASE NEW --bash /opt/homebrew/bin/bash --listing`, `python3 tools/bench_picker.py BASE NEW`, `python3 tools/bench_completion.py BASE NEW --project` and `--scan-key`. Unchanged cases: default mode (recent hint 0.032 → 0.030, files Tab 0.182 → 0.183, Bash 89.588), picker file filters, abbreviated paths and the scan Tab.

- **Listing.** A sampled profile of the 10,000-entry listing attributed about 85% of the time to per-row `stat` and `faccessat` for the executable mark. On this Mac `faccessat(X_OK)` took about 5 µs per file and `stat` 1.25 µs. The listing now resolves paths on the interpreter thread and checks files on up to four scoped workers from 512 files (a C probe gave 59 → 21 ms; more threads did not help). With 0644 files the listing went from 19.4 to about 10–14 ms. The permission rule is unchanged.
- **History arguments.** The journal scans called `poll` on the terminal every 64 rows. An interposed counter found 69 calls taking 1.8 ms in one Tab (about 26 µs each). They now ask `FIONREAD` like the native file scans. The wait loops and callbacks keep `poll` for hang-up detection; a bash-completion Tab made only two such calls.
- **History arguments, remaining cost.** After the change, parsing the 2,001 distinct journal lines is about half of the completion time in that Tab. A key sent 1 ms after Tab on 4,001 saved rows (`save --model zeb`) appeared after 0.27–0.31 ms in both builds, and Enter passed `--model`, `zebra-unique` and `@` in all 21 trials of each.
- **Rejected.** `getattrlistbulk` returned type and access for a directory in 8 ms but needs a directory-size estimate and symlink fallbacks; deferred. A 1 MiB `__getdirentries64` buffer read 20,000 names in 6.7 ms vs 7.0 ms with `readdir`, so the 20,000-file Tab, hint and picker expansion stay readdir-bound in the C locale. Re-reading the directory on picker expansion is the existing low-memory design. The folded common prefix of `--ignored-fallback` is about a quarter of that Tab (readdir most of the rest), already far below Bash.
- **Collated order since #94.** Under ja_JP.UTF-8, Darwin `wcscoll_l` took about 375 ns per comparison. Above 16,384 names the Tab sort checked every byte-adjacent pair with it, and the hint called `strcoll` once per visible entry. ASCII names now compare through a per-locale table of the four weight levels. The table is built once per LC_COLLATE name from the locale's `LC_COLLATE` file in the Apple Libc "DARWIN 1.0" layout (`locale/FreeBSD/collate.h`); the file size must match the layout exactly. A byte takes the table only when its single-character `wcsxfrm_l` key has one positive weight per level, those weights equal the file's, and no multi-character element in the file's chain list starts with it. Locales with a backward level (fr_CA) get no table. Other names keep `wcscoll_l` and `strcoll`, and the hint and preview use the table only with a UTF-8 character set. In the 82 installed UTF-8 locales with a collation file, the ASCII weights of the files equalled `wcsxfrm_l` for all 7,790 regular characters. Chains start with ASCII characters in 14 of them: `c`/`C` in cs_CZ and sk_SK, `a`/`A` in da_DK, nb_NO and nn_NO, 16 letters in hu_HU, `u` in the six Arabic locales and uk_UA (`u064B`, `uA676`) and `\` in zh_CN (`\uFDD0A`). A comparison stops at the first first-level difference. Before it every character is a usable ASCII character, so no chain or substitution reaches it, and in UTF-8 later characters cannot change the result. In 81 locales with a table (fr_CA excluded), 2,680,670 decided random pairs, some with `é`, `あ`, `ß`, `Å` or `ч` after the decision, agreed with `strcoll`. In a C probe, 20,000 adjacent comparisons took 10.67 ms with `wcscoll_l` and 0.18 ms with the table. Fresh-shell medians below (a scratch PTY script, 11 alternating runs per build). Glob is ten `a=(*)` in one process minus an empty `-c`, 11 alternating runs; only 20,000 names exceed the order cache, so smaller globs are not listed.

| ja_JP.UTF-8, ms | f97aab4 (before #94) | No table / 表なし | Final / 最終 | C locale / C ロケール |
|---|---:|---:|---:|---:|
| Tab, 200 files | 0.51 | 0.83 | 0.78 | 0.37 |
| Tab, 1,000 | 0.70 | 1.48 | 0.88 | 0.67 |
| Tab, 4,000 | 1.79 | 4.58 | 2.04 | 1.80 |
| Tab, 20,000 | 7.77 | 21.35 | 8.36 | 7.73 |
| Hint, 200 / 薄い候補 | 0.42 | 0.65 | 0.60 | 0.42 |
| Hint, 1,000 | 0.70 | 1.23 | 0.88 | 0.69 |
| Hint, 4,000 | 1.78 | 3.48 | 2.07 | 1.84 |
| Hint, 20,000 | 7.70 | 15.06 | 8.46 | 7.94 |
| `a=(*)`, 20,000 files / glob 2万件 | 16.08 | — | 8.99 | 8.48 |

All columns come from one alternating run. Two further changes produce the final column. The hint and preview comparisons stop at the first first-level difference. The preview Tab keeps its first eight rows in collated order (`first_page`) instead of collecting and sorting every name. Two repeated 200-file runs gave Tab 0.38–0.48 ms before #94 and 0.58–0.69 ms final. The first version verified each adjacent pair against `wcsxfrm_l` instead of reading the chain list. The independent review showed that Arabic `u064B`, Ukrainian `uA676` and Chinese `\uFDD0A` are single elements whose pairs all compose; that version ordered `zu064B` after `za` in ar_AE. It also used the early comparison under a Shift_JIS `LC_CTYPE`, where `strcoll` sees a conversion failure after the deciding character, and the preview appended an exact Hungarian file `dz` as `dz/`. In a profile of the 20,000-file Tab the table code is about 1% of samples, and reading the directory dominates. f97aab4 did not collate filenames. Bash 5.3.20 took 135 ms for the same glob. `test_ascii_glob_collation_matches_strcoll` compares 4,200 ASCII names and a few others with Bash in ja_JP, en_US, cs_CZ, da_DK, hu_HU, ar_AE, uk_UA, zh_CN and fr_CA. `test_completion_inline_locale_order` checks an en_US hint where byte order differs, a cs_CZ `ch` hint, a 14-name preview page with a directory in en_US and cs_CZ, and the three review witnesses. The build before the review fixes failed both tests in those cases.

Against f97aab4 (before #94), 15 interleaved runs of the default `bench_completion.py` mode gave the same typing, hint and Tab times for f97aab4, the base and this change (recent hint 0.030 / 0.029 / 0.029 ms, files Tab 0.181 / 0.187 / 0.187 ms). `bench_key_paint.py --previous` also matched. `bench_picker.py` cannot drive f97aab4 because its footer lacks `Tab select`. With bash-completion 2.18 loaded, a `cargo` subcommand Tab took about 30 ms on its first use in every build (Bash 25 ms; both wait for `cargo --list`) and 2.2–3.2 ms afterwards (Bash 5.0–10.9 ms). The distribution builds differed by less than 0.25 ms in either direction.

The `sh tools/build-release.sh` distribution build measured 2,149,232 → 2,149,248 B (+16 B) and `__text` 1,936,780 → 1,939,428 B (+2,648 B), each with a fresh profile. The collation table and collated page added 176 B to the file (2,149,424 B) and 2,964 B to `__text` (1,942,392 B), measured after the review fixes; the table itself is built at run time (2 KiB per locale, at most four locales). Only libSystem appears in `otool -L`. The file remains 149,424 B above the guideline and 350,576 B below the hard limit. Linux was not measured. `tests/shell.py` passed four of five full runs on the final build; one run reported 13 failures whose names were not captured, and the next three runs passed (cause unconfirmed). `tools/ci/whole-editor.py` was not run because `pyte` is not installed. On the build with the table, `cargo test --release` (154 + 4), `tests/shell.py` with `REFERENCE_BASH` set to GNU Bash 5.3.20 (823, seven skipped) and the review suites passed. `/bin/bash` 3.2 is not a valid reference for that suite. One of four full runs again reported 13 failures, all startup-file tests and failing for GNU Bash as well as Tonari; they passed alone and in the other runs. The `x86_64-unknown-linux-musl` `cargo check --all-targets` passed with only the existing `time_t` deprecation warnings.

1万件の一覧は時間の約85%が実行権限の表示判定（`faccessat` 約5 µs/件、`stat` 約1.25 µs/件）だった。パスの解決は対話スレッドで行い、512件以上ではファイル検査だけを最大4スレッドに分けた。判定規則は変えていない。履歴引数の走査は64行ごとに端末を `poll` しており、1回の Tab で69回・1.8 ms を占めた。ファイル走査と同じく `FIONREAD` で待機バイト数だけを確認する。待機ループと補完関数の実行中は切断検出のため `poll` を残した。`getattrlistbulk`、大きな `getdirentries` バッファ、一覧展開時の再読込の省略は、効果が小さいか前提が必要なため見送った。ja_JP.UTF-8 では #94 で照合順に揃えた結果、2万件のディレクトリで Tab が約8 ms から約21 ms、薄い候補が約8 ms から約15 ms になっていた。Darwin の `wcscoll_l` は1回約375 ns かかる。ASCII だけの名前は、ロケールごとに初回だけ作る4段階の重み表で比べるようにした。表はロケールの `LC_COLLATE` ファイル（Apple Libc の DARWIN 1.0 形式）から作り、1文字の `wcsxfrm_l` 鍵と重みが一致し、多文字の照合単位の先頭にならない ASCII 文字だけを載せる。逆向きの段階を持つ fr_CA には表を作らない。最初の版は隣り合う2文字を `wcsxfrm_l` と照らす方式だったが、独立レビューでアラビア語の `u064B` など、どの2文字も合成どおりなのに全体で1単位になる例が見つかり、ファイルの単位一覧を読む方式に改めた。薄い候補とプレビューは文字コードが UTF-8 のときだけ表を使う（Shift_JIS では後続の変換失敗が順序を変える）。ハンガリー語で完全一致のファイル `dz` を `dz/` と表示していた不具合も直した。比較は最初に1段階目の重みが違う位置で打ち切り、Tab のプレビューは全件を並べ替えず照合順の先頭8行だけを保つ。表を作れる81ロケールで無作為な約268万組が `strcoll` と一致した。同じ回の計測で、2万件の Tab は #94 前7.8 ms、表なし21.4 ms、最終8.4 ms（C ロケール7.7 ms）、薄い候補は7.7、15.1、8.5 ms、glob は16.1 ms から9.0 ms。Linux 版は照合順を使わないため対象外。配布用は照合表の追加で176 B 増（2,149,424 B）、維持目安を超えたまま上限内。

<a id="search-navigation-20261215"></a>
## 2026-12-15 · Leaving Ctrl-R with Ctrl-P / 逆検索からの履歴移動

macOS arm64, local `cargo build --release --locked` (both builds 3,074,608 B), GNU Bash 5.3.20. Run `python3 tools/bench_completion_keys.py FIRST target/release/tonari --bash /opt/homebrew/bin/bash --search-navigation --runs 31`. Fresh PTYs, 8,003 saved commands, three warmups, alternating order. After Ctrl-R Z displays save ZMIDDLE, time Ctrl-P through visible OLDER. Enter verifies the previous command passed OLDER. A preliminary Bash probe expected contiguous text across Readline highlight escapes. The final probe waits for the unhighlighted suffix in both shells.

| Median / p95 ms | First working / 初版 | Final / 最終版 | Bash |
|---|---:|---:|---:|
| 31 trials after build / ビルド後 | 0.075 / 0.089 | 0.019 / 0.051 | 0.051 / 0.073 |
| 15 trials with concurrent builds and tests / 並行負荷あり | 0.137 / 0.602 | 0.055 / 1.340 | 0.092 / 0.367 |

The first version counted substring hits to recover a rank even for the newest match. Reverse equality lookup avoids that scan for the usual case. Keep rank lookup for duplicates selected by repeated search and for directional searches. The median improved in both comparisons. The loaded p95 varied substantially.

The final `sh tools/build-release.sh` artifact measured 2,149,232 B (+16,512 B). Mach-O __text was 1,936,620 B (+4,996 B) compared with the preceding local build below. The changes cover quote and parent resolution, command scanning, history positioning and one-result navigation. This is a whole-build comparison with a fresh profile, not per-function attribution. Only libSystem appeared in `otool -L`. The file is 149,232 B above the guideline and 350,768 B below the hard limit.

実機で予備3回の後、順序を変えて交互に計測した。8,003件の保存履歴から Ctrl-R Z で一致行を表示し、Ctrl-P から直前の行が見えるまでを測り、Enter 後の引数も検査した。初版では最新の一致でも部分一致を数えていた。通常は同一行を末尾から探し、繰り返し検索や方向指定時だけ出現位置を区別する処理を維持した。両計測で中央値が改善したため採用。並行負荷時の p95 は変動が大きい。

前回の配布用ビルドに対して全体で16,512 B、機械語部分で4,996 B 増えた。引用と検索先、リダイレクト、履歴位置、絞り込み後の移動を含むビルド全体の差で、関数別の増分は未計測。維持目安を超えるが、配布上限内で追加の動的依存はない。

<a id="filter-review-20261215"></a>
## 2026-12-15 · Filter edits and filename order / 絞り込み編集とファイル名順

macOS arm64, en_US.UTF-8 PTY, fresh shells, one warmup and 11 alternating samples per size, median / max in ms. Local builds via `cargo build --release --locked`. Run `python3 tools/bench_interactive_review.py PREVIOUS target/release/tonari --focus --runs 11`. The first comparison uses the pre-review build (3,058,080 B) and f8ba08b0 (3,074,608 B). Tests and compilation also ran on this host. Every trial verifies argv.

| Action / 操作 | Size / 規模 | Previous / 修正前 | Reviewed / 修正後 |
|---|---:|---:|---:|
| Filter edits / 絞り込み編集 | 1,024 B | 0.671 / 0.771 | 0.141 / 0.175 |
| | 8,192 B | 4.000 / 4.024 | 0.139 / 0.160 |
| | 32,768 B | 15.532 / 15.605 | 0.173 / 0.224 |
| Filename hint / ファイル予測 | 32 | 0.336 / 0.630 | 0.472 / 0.767 |
| | 1,024 | 0.711 / 0.984 | 1.084 / 1.138 |
| | 4,096 | 1.831 / 2.082 | 2.814 / 3.227 |

The filter starts with a pasted query. Time 32 insert/backspace pairs, Ctrl-U and bet through the visible filter, including Undo recording. Ctrl-_ playback is checked separately in PTY tests. Range-only recording in 5d75871e (3,074,608 B) eliminated full copies but still took 15.146 / 15.357 ms at 32 KiB. Skipping matcher construction for intermediate queued edits reduced that to 0.197 / 0.431 ms in the same run. A separate comparison with 07e01d5a (3,074,608 B) measured 16.159 / 22.558 vs 0.349 / 1.363 ms. The first correct locale-aware hint took 3.461 / 3.734 ms for 4,096 matching names vs 3.011 / 4.609 ms with reusable comparison buffers. Keep the buffers and accept the remaining cost over byte order for consistency with Tab. Bash lacks both passive hints and this filter.

`python3 tools/bench_completion_keys.py PREVIOUS target/release/tonari --bash /opt/homebrew/bin/bash --runs 15` gave median / p95 in ms (three warmups). Down 0.079 / 0.131 → 0.082 / 0.186, Alt-Up 0.383 / 1.560 → 0.371 / 2.457, static hint 0.199 / 0.309 → 0.194 / 0.223, Right 0.071 / 0.112 → 0.066 / 0.078. Bash 5.3.20 Tab for the static word took 12.817 / 13.036 ms. This is a different operation.

上表は実機で各1回予備、11回交互に計測した中央値と最大値。同じマシンでビルドとテストも実行した。貼り付け後に1文字入力と削除を32往復し、Ctrl-U と bet を送って表示までを測った。Undo の記録を含み、取り消し操作自体は別途端末で検証した。変更範囲だけの記録にしても中間状態の検索準備が残っていたため、移動・決定時の検索を維持しながら連続入力中の準備を省いた。ファイル名の予測は Tab と同じ順にするためにバイト順より時間がかかる。比較用の文字列を再利用して初版より中央値を短縮した。Bash の Tab は操作の起点が異なるため速度比は算出していない。

A second 11-sample comparison after compilation, while the test suite was running, measured 14.925 / 15.206 → 0.146 / 0.152 ms for the 32 KiB filter and 1.852 / 2.188 → 2.846 / 2.896 ms for 4,096 filenames. The final native macOS arm64 distribution build (`sh tools/build-release.sh`, fresh profile) measured 2,132,720 B overall and 1,931,624 B in `__text` (`stat -f %z`, `size -m`). The file grew 32 B from the previous local distribution build below. It exceeds the maintenance guideline by 132,720 B and fits the 2,500,000 B hard limit. `otool -L` lists only libSystem. No Linux distribution measurement in this run.

ビルド終了後、全体テストと並行した再測定でも、32 KiB の絞り込み編集は約15 ms から0.15 ms、4,096件の予測は約1.85 ms から2.85 ms になった。macOS 配布用は前回のローカル計測から32 B 増。維持目安を超えるが配布上限内で、追加の動的依存はない。Linux 配布用は今回未計測。

<a id="editing-preview-20261215"></a>
## 2026-12-15 · Preview and selection / 選択中の行表示

macOS arm64, PTY, default Emacs, fresh shells with argv checks. `python3 tools/bench_completion_keys.py /path/to/v1 target/release/tonari --bash /opt/homebrew/bin/bash --runs 21`. Three warmups, alternating order. Both local builds use `cargo build --release --locked`. v1 is the first working preview before reusing its draft buffer (3,041,552 B). The revised build (3,058,080 B) also includes the safety checks, selection styling and filter changes. The separate native distribution build with `sh tools/build-release.sh` is 2,132,688 B and links only libSystem. The larger local builds are not distribution artifacts.

| PTY action / 操作 | v1 median / p95 ms | Revised / 変更後 ms |
|---|---:|---:|
| ↓ to first selection / 先頭選択 | 0.037 / 0.069 | 0.050 / 0.074 |
| Alt-↑ / 引数履歴 | 0.128 / 0.216 | 0.127 / 0.190 |
| Input to static hint / 薄い候補 | 0.149 / 0.247 | 0.147 / 0.203 |
| → to insertion / 採用 | 0.037 / 0.079 | 0.036 / 0.050 |

Bash 5.3.20 Tab for the same static word took 12.561 / 14.320 ms. It has no equivalent passive hint. Buffer reuse removes an allocation on repeated navigation. The first Down still allocates. Before selection styling, a separate 21-run comparison measured 0.035 ms median for both versions on first Down. No reliable speedup on that action. Kept the shared buffer for repeated draws and the visual cue for the inserted range. The later first-selection measurement includes ANSI marker processing by the driver.

実機 PTY で各3回予備、21回交互に実行。毎回引数を検査。選択中の下書きを再利用して移動ごとの割り当てを減らした。初回の ↓ では割り当てが必要で、強調表示前の別計測でも両版とも中央値 0.035 ms。初回の高速化は確認できず、強調表示を含む最終版では表の差が出た。連続移動時の再利用と挿入位置の識別を優先した。Bash の Tab と予測は開始点が異なる。配布用は上限内、維持目安超過。

<a id="completion-keys-20261215"></a>
## 2026-12-15 · Completion keys / 補完キー

macOS arm64, native PTY, `f97aab4`, `cargo build --release --locked` (3,041,568 B, local build, no packaging), Bash 5.3.20. Run `python3 tools/bench_completion_keys.py target/release/tonari --bash /opt/homebrew/bin/bash --runs 15`. Three warmups, 15 samples per action. Each trial starts a new shell. The harness checks the submitted arguments. / 実機のローカルビルド（配布用処理なし）。各操作で予備3回、計測15回。毎回新しいシェルで実行引数も検証。

| Operation / 操作 | Median / 中央値 (ms) | p95 (ms) |
|---|---:|---:|
| Tonari ↓ after first page, 8 matching files among 8,008 / 一覧から選択 | 0.048 | 0.060 |
| Tonari Alt-↑, 8,001 history lines / 履歴の引数 | 0.121 | 0.182 |
| Tonari input to hint, 8,001 static words / 入力から薄い表示 | 0.147 | 0.167 |
| Tonari → after that hint / 表示後の採用 | 0.036 | 0.057 |
| Bash Tab for the same word / 同じ語の補完 | 12.445 | 12.909 |

These intervals start at different keys. They do not measure installed callbacks, terminal rendering or an end-to-end speed ratio. / 起点のキーが異なる。外部補完関数や端末の描画時間、操作全体の速度比は測っていない。

<a id="noninteractive-unset-histsize"></a>

## 2026-12-15 · Non-interactive unset `HISTSIZE` and `history -s` allocation / 非対話 `HISTSIZE` 未設定と `history -s` の割り当て削減

Native macOS arm64, `cargo build --release --offline` (`9ee2821` + fix `3,041,552 B` → optimized `3,041,552 B`, `+0 B`), GNU Bash 5.3.20 (`/opt/homebrew/bin/bash`). Nine interleaved samples per workload after one warmup, with a 60-variable environment (`DUMMY_ENV_VAR_0..59`), medians in ms.

| Workload (`HISTSIZE` unset) | First working (ms) | Optimized (ms) | Delta | Bash 5.3.20 (ms) | Ratio vs Bash |
|---|---:|---:|---:|---:|---:|
| `for ((i=1;i<=20000;i++)); do history -s "entry-$i"; done; history \| wc -l` | 18.79 | 18.06 | -3.9% | 68.75 | 0.26x |
| `for ((i=1;i<=20000;i++)); do history -s entry "$i"; done; history \| wc -l` | 14.54 | 14.35 | -1.4% | 70.87 | 0.20x |
| Alternating `history -s a$i; HISTCONTROL=erasedups history -s b$i` (N=1,000, 5 samples) | 27.12 | 8.45 | -68.8% | 30.93 | 0.27x |
| Alternating `history -s a$i; HISTCONTROL=erasedups history -s b$i` (N=2,000, 5 samples) | 84.48 | 10.02 | -88.1% | 53.39 | 0.19x |
| Alternating `history -s a$i; HISTCONTROL=erasedups history -s b$i` (N=4,000, 5 samples) | 296.09 | 12.55 | -95.8% | 111.52 | 0.11x |

Passing `Cow<'_, str>` through `record_replay` and `push_history_limited` removes the `args.join(" ")` allocation on single-argument `history -s` and moves owned strings into `HistoryData::append_line` without a second clone, while guarding `discard_current` and `state.last_mut().after` skips unnecessary `Rc::make_mut` calls in non-interactive runs. Retaining `erase_counts` across ordinary insertions lets `append_line` maintain the map incrementally instead of rebuilding it on every `HISTCONTROL=erasedups` call (23.6x faster at N=4,000). Kept because it improves all workloads with zero binary-size increase and preserves all compatibility checks (`ShellTests.test_noninteractive_unset_histsize`).

`record_replay` と `push_history_limited` に `Cow<'_, str>` を通すことで、1 引数 `history -s` での `args.join(" ")` 確保と `append_line` での二重複製を省き、非対話実行時の不要な `Rc::make_mut` も抑えた。さらに通常挿入時に `erase_counts` を破棄せず `append_line` で差分維持することで、`HISTCONTROL=erasedups` との交互挿入時の $O(N^2)$ 再構築を解消した（N=4,000 で 23.6 倍高速化）。バイナリサイズ増なしで全ワークロードが短縮し、互換性試験もすべて一致したため採用した。

<a id="queued-tab-down"></a>

## 2026-12-14 · Queued Tab and Down / Tab と ↓ の連続入力

Pengwin WSL2 Linux x86-64, CPU 4, `cargo build --release --locked` (local GNU builds, not shipping packages). Two interleaved runs of 31 fresh PTYs per revision after three warmups, alternating order. Median / p95 in ms from writing Tab and ↓ together to reading `> far`. Bash has no equivalent picker.

| Revision | File bytes | Callback calls | Run 1 | Run 2 |
|---|---:|---:|---:|---:|
| b6e84e3 | 3,689,600 | 2 | 0.299 / 0.386 | 0.309 / 0.444 |
| 388b06d | 3,689,504 | 1 | 0.279 / 0.321 | 0.270 / 0.312 |

Use `taskset -c 4 python3 tests/shell.py target/release/tonari -k queued_tab_down` for the stateful regression. For timing use the same PTY helper with INPUTRC=/dev/null, NO_COLOR=1 and bind CSI Down to history-search-forward. Register `choices(){ echo called >>calls; COMPREPLY=(far foo); }` with `complete -F choices pick`. Wait for `pick f` before the timed write, then send Enter twice and check that pick receives only `far`. Keeping the reply removes a second call, reduces latency in both runs and prevents early execution when replies change. The intermediate version 0352131 still replayed functions delegating to default completion.

同じ候補を毎回返す関数で、Tab と ↓ をまとめて送ってから選択が見えるまでを計測した。初回の候補を保持すると両試行で短縮し、関数の実行も1回になった。標準補完に委ねた場合も再実行を防ぎ、候補が変わっても最初の Enter でコマンドを実行しない。

<a id="round7-lang-restore-copy"></a>

## 2026-12-11 · Round 7 fixes: no copy of the restored `LANG` / 第 7 回修正: 復元時の `LANG` 複製の廃止

Native macOS arm64. With `LC_ALL=C` and a 64 KiB `val`, 4,000 × `LANG=$val true` took 74 ms on `5adc487` and 57 ms on the final build. The review measured 54–57 ms on `2c098ed`. The saved value is moved into the copy that the `LANG` hook replaces, so it is no longer cloned.

`LANG` の復元で保存値を複製せず移動するようにし、74 ms → 57 ms に戻した。

<a id="round6-own-hook-read"></a>

## 2026-12-11 · Round 6 fixes: own-variable hook reads / 第 6 回修正: フック自身の変数の読み取り

Native macOS arm64, `cargo build --release`: `2c098ed` `3,025,040 B` → `3,041,552 B` (one 16 KiB `__TEXT` page, the same size as `f1d0711`). 100,000 × `LC_TIME=C true`, five interleaved runs each, medians.

| `LANG` | `f1d0711` (ms) | Final (ms) |
|---|---:|---:|
| `ja_JP.UTF-8` | 41 | 42 |
| `C` | 38 | 40 |

Each hook now reads its own variable first, as GNU's `sv_locale` does. A second `LC_TIME` read happens only for a dynamic or nameref value, because a plain variable returns the same value. Without that shortcut the loop took 44 and 43 ms. 20,000 × `BASH_XTRACEFD=7 true >/dev/null`: 241 ms on both builds.

各フックが GNU と同じく最初に自分の変数を読むようになった。`LC_TIME` の再読み取りは動的変数・名前参照の場合だけに限定し、増加を 1〜2 ms/10 万回に抑えた。

<a id="round5-lazy-locale"></a>

## 2026-12-11 · Round 5 fixes: lazy locale reads / 第 5 回修正: ロケール変数の遅延読み取り

Native macOS arm64, `cargo build --release`: `f1d0711` `3,041,552 B` → `3,025,040 B`, because `__TEXT` dropped back by one 16 KiB page. 100,000 × `LC_TIME=C true`, five interleaved runs each, medians.

| `LANG` | `4dee46d` (ms) | Final (ms) |
|---|---:|---:|
| `ja_JP.UTF-8` | 40 | 39 |
| `C` | 38 | 38 |

The restore shortcut was replaced by a lazy replay that reads each locale variable only as GNU's hooks do. With `declare -n LANG=big` and a 64 KiB `big`, 10,000 × `LC_ALL=C true` took 162 ms on `4dee46d`, 132 ms on the final build and 89 ms in Bash.

復元の近道を廃止し、GNU のフックと同じ範囲だけ変数を読む遅延再現にした。速度は `4dee46d` と同じだった。

<a id="round4-nameref-length"></a>

## 2026-12-11 · Round 4 fixes: nameref element length / 第 4 回修正: 名前参照の要素長

Native macOS arm64, `cargo build --release`, GNU Bash 5.3.20. Each cell is the median of seven interleaved `4dee46d`/final runs and three Bash runs in a running shell. `__text` grew by 2,176 B. The file grew from `3,025,024 B` to `3,041,552 B` because `__TEXT` crossed into one more 16 KiB page.

| Workload | `4dee46d` (ms) | Final (ms) | Bash (ms) |
|---|---:|---:|---:|
| 10,000 × `n=${#r}`, inherited 64 KiB `P`, `declare -n r='P[j]'`, `j=1` | 100 | 53 | 17 |
| 20,000 × `LC_TIME=C true` (`LANG=ja_JP.UTF-8`) | 8 | 8 | 173 |
| 20,000 × `n=${#s[0]}`, 64 KiB scalar | 22 | 21 | 852 |
| 20,000 × `n=${#r}`, `r` → `a[i]` | 15 | 13 | 33 |
| 20,000 × `n=${#BASH_ALIASES[k]}` | 10 | 11 | 35 |
| 20,000 × `BASH_XTRACEFD=7 true >/dev/null` | 225 | 224 | 1,825 |

The first Round 4 working version replayed the locale hooks whenever a temporary value differed from the earlier selection. With `LANG=ja_JP.UTF-8` it took 41 ms for 100,000 `LC_TIME=C true`, against 39 ms on `4dee46d`. The final version also accepts `C`, `POSIX` and empty values in the shortcut, keeps them without allocation, and reads each locale variable once (39 ms).

`4dee46d` tested the inherited scalar for an assigned value twice: once in the nameref branch, then again in the direct `${#P[1]}` path it re-entered. The nameref branch now calls the shared element-length helper directly. The remaining gap to Bash comes from the direct path, which materializes the inherited scalar.

`4dee46d` は継承スカラーの存在確認を名前参照側と直接経路で 2 回行っていた。要素長の共通処理を直接呼び、100 ms → 53 ms にした。ロケール復元の近道は `C`・`POSIX`・空値も既知として扱い、変数を 1 回ずつ読むことで `4dee46d` と同じ速度を保った。Bash との差は直接経路が継承値を複製するためで、既存の挙動。

<a id="round3-locale-order"></a>

## 2026-12-11 · Round 3 fixes: ordered locale restoration / 第 3 回修正: 順序付きロケール復元

Native macOS arm64, `cargo build --release` (`86c5aab` `3,025,024 B` → `3,025,024 B`, `+0 B`), GNU Bash 5.3.20. Each cell is the median `time` of the loop in a running shell; seven interleaved base/new runs and three Bash runs. The same workloads as [Round 2](#round2-locale-restore).

| Workload (20,000 iterations) | `86c5aab` (ms) | First working (ms) | Final (ms) | Bash (ms) |
|---|---:|---:|---:|---:|
| `LC_TIME=C true` | 8 | 9 | 8 | 111 |
| `n=${#s[0]}`, 64 KiB scalar | 22 | 22 | 22 | 860 |
| `n=${#r}`, `r` → `a[i]` | 15 | 16 | 15 | 32 |
| `n=${#BASH_ALIASES[k]}` | 11 | 11 | 11 | 35 |
| `BASH_XTRACEFD=7 true >/dev/null` | 224 | 225 | 226 | 1,821 |

The first working version copied all three locale variables before and after each restore. The final version copies only the restored variables. They are copied before the scope is restored, while the pre-command shortcut and the hook replay run afterwards (*corrected 2026-12-11 in Round 4*). Behavior is checked by `ShellTests.test_round2_trace_fd_subscript_coproc_and_locale_restoration`.

最初の版は復元のたびにロケール変数 3 つを複製して 8 ms → 9 ms になった。復元された変数だけを複製して 8 ms に戻した（複製はスコープ復元前、近道の判定は復元後。第 4 回で訂正）。他の計測は誤差の範囲で同じだった。

<a id="round2-locale-restore"></a>

## 2026-12-11 · Round 2 fixes: locale restoration fast path / 第 2 回修正: ロケール復元の近道

Native macOS arm64, `cargo build --release` (baseline `8f63f7c` `3,025,008 B` → optimized `3,025,024 B`, `+16 B`), GNU Bash 5.3.20 (`/opt/homebrew/bin/bash`). Each cell is the median `time` of the loop in a running shell; seven base/new interleaved runs and three Bash runs.

| Workload (20,000 iterations unless noted) | Baseline `8f63f7c` (ms) | First working (ms) | Optimized (ms) | Bash (ms) |
|---|---:|---:|---:|---:|
| `LC_TIME=C true` | 8 | 10 | 7 | 109 |
| `n=${#s[0]}`, 64 KiB scalar | 22 | 22 | 22 | 850 |
| `n=${#r}`, `r` → `a[i]` | 15 | 15 | 15 | 32 |
| `n=${#BASH_ALIASES[k]}` | 11 | 11 | 11 | 35 |
| `BASH_XTRACEFD=7 true >/dev/null` | 222 | 222 | 222 | 1,724 |
| 700 × `. /dev/null`, fds 16–239 occupied, `ulimit -n 240` | 9 | 9 | 9 | 9 |

The first working version retried every restored locale variable, which validated the restored selection with `newlocale` on each command. The optimized version keeps the pre-command effective locale (an `Rc` clone instead of a new string) and reuses it without validation when the restored selection is the same string. That selection was already in effect, so it cannot warn. Behavior is checked by `ShellTests.test_round2_trace_fd_subscript_coproc_and_locale_restoration` and `ShellTests.test_clock_invalid_locale_retains_last_working_locale`.

最初の版は復元のたびに `newlocale` で選択を検証していた。コマンド前の有効ロケールを `Rc` で保持し、復元後の選択が同じ文字列なら検証を省くことで 10 ms → 7 ms（修正前 8 ms、Bash 109 ms）にした。他の計測は修正前と同じだった。

Reproduction: for each workload `w`, run `tonari --noprofile --norc -c "TIMEFORMAT=%3R; time { for ((i=0;i<20000;i++)); do $w; done; }"` alternately with the baseline and candidate binaries, then once per sample with Bash.

<a id="compat-overnight-findings"></a>

## 2026-12-11 · Single-evaluation zero-copy `${#a[...]}` length lookup / `${#a[...]}` の単一評価・ゼロコピー化

Native macOS arm64, `cargo build --release` (baseline `c4dc7ba` `3,025,008 B` → first working `3,025,008 B` → optimized `3,025,008 B`, `+0 B`), GNU Bash 5.3.20, `LC_ALL=C`, `PATH=/usr/bin:/bin`. Running-shell timing via `$EPOCHREALTIME` across 9 rotating 4-way interleaved samples (1 warmup dropped).

| Workload | Baseline (ms) | First working (ms) | Optimized (ms) | Bash (ms) | Opt / Bash | First / Opt |
|---|---:|---:|---:|---:|---:|---:|
| `${#a[-1]}` (4 KiB element × 20,000) | 16.321 | 15.084 | 13.072 | 37.814 | 0.35x | 1.15x |
| `${#a[0]}` (4 KiB element × 20,000) | 14.908 | 15.589 | 12.794 | 37.363 | 0.34x | 1.22x |
| `${#a[idx]}` (4 KiB element × 20,000) | 15.374 | 16.610 | 13.696 | 40.109 | 0.34x | 1.21x |

Reproduction command (set `BASE`, `FIRST`, `AFTER`, `REF_BASH` to the baseline, first-working, optimized, and reference Bash binaries):

```sh
python3 - <<'PY'
import os, statistics, subprocess
SHELLS = [("base", os.environ["BASE"]), ("first", os.environ["FIRST"]), ("after", os.environ["AFTER"]), ("bash", os.environ["REF_BASH"])]
ENV = {"LC_ALL": "C", "PATH": "/usr/bin:/bin"}
def bench(label, expr, rounds=9):
    script = f's=$(printf "%04096d" 0); a=("$s" "$s"); idx=1; t0=$EPOCHREALTIME; i=0; while (( i < 20000 )); do n={expr}; (( i += 1 )); done; t1=$EPOCHREALTIME; (( n == 4096 )) || exit 9; awk -v a="$t0" -v b="$t1" \'BEGIN{{printf "%.6f\\n", b-a}}\''
    med = {k: [] for k, _ in SHELLS}
    for r in range(rounds + 1):
        for k, exe in SHELLS[r % 4:] + SHELLS[:r % 4]:
            out = subprocess.check_output([exe, "--noprofile", "--norc", "-c", script], text=True, env=ENV)
            if r > 0:
                med[k].append(float(out.strip()) * 1000.0)
    print(label, {k: round(statistics.median(v), 3) for k, v in med.items()})
for expr in ('${#a[-1]}', '${#a[0]}', '${#a[idx]}'):
    bench(expr, expr)
PY
```

macOS arm64 実機（4 者交互実行 9 回の中央値、ローカル release 増分 `+0 B`）で、`${#base[index]}` の単一評価化・`stored_indexed_element` による要素クローン削減・`itoa::Buffer` 整形を適用し、初回修正版の `${#a[i++]}` 二重評価バグを解消しつつ 4 KiB 要素 20,000 回の文字数参照を初回修正版比 **1.15〜1.22 倍高速化（Bash 比 0.34〜0.35x）**した。

<a id="missing-command-pipe-stderr"></a>

## 2026-12-10 · Single-scan `PATH` misses on child-fallback paths / 子プロセス経路での未発見コマンド重複 `PATH` 走査の解消

Native macOS arm64, `cargo build --release` (baseline `6e238d8` `3,025,008 B` → revised `3,025,008 B`, `+0 B`), GNU Bash 5.3.20, `LC_ALL=C`, `PATH=/usr/bin:/bin`. Running-shell timing via `$EPOCHREALTIME` across 5 rotating 3-way interleaved samples (1 warmup dropped; `stderr` connected to a pipe via `subprocess.run(..., capture_output=True)` and verified to contain every `command not found` line).

| Workload | Before (ms) | After (ms) | Bash (ms) | After / Bash | Speedup |
|---|---:|---:|---:|---:|---:|
| 1,024 missing cmds × 1,026-entry relative `PATH` (piped `stderr`) | 2,049.4 | 1,084.3 | 1,333.8 | 0.81x | 1.89x |
| 1,024 missing cmds × 1,026-entry relative `PATH` (`trap ':' USR1` fallback) | 2,053.2 | 1,073.9 | 1,328.1 | 0.81x | 1.91x |
| 256 missing cmds × 1,026-entry relative `PATH` (pipeline `missing \| :`) | 464.6 | 350.7 | 354.8 | 0.99x | 1.32x |

Reproduction command (set `BASE`, `AFTER`, `REF_BASH` to the baseline, candidate, and reference Bash binaries):

```sh
python3 - <<'PY'
import os, statistics, subprocess
SHELLS = [("base", os.environ["BASE"]), ("after", os.environ["AFTER"]), ("bash", os.environ["REF_BASH"])]
ENV = {"LC_ALL": "C", "PATH": "/usr/bin:/bin"}
def run(label, script, expected_errs, rounds=5):
    med = {k: [] for k, _ in SHELLS}
    for r in range(rounds + 1):
        for k, exe in SHELLS[r % 3:] + SHELLS[:r % 3]:
            p = subprocess.run([exe, "--noprofile", "--norc", "-c", script], capture_output=True, text=True, env=ENV, check=True)
            assert p.stderr.count("command not found") == expected_errs
            if r > 0:
                med[k].append(float(p.stdout.strip()) * 1000.0)
    print(label, {k: round(statistics.median(v), 1) for k, v in med.items()})
run("piped stderr", "export PATH=$(printf '%s:' $(seq 1 1024))/usr/bin:/bin; t0=$EPOCHREALTIME; for i in $(seq 1 1024); do restore_bindings; done; t1=$EPOCHREALTIME; awk -v a=\"$t0\" -v b=\"$t1\" 'BEGIN{printf \"%.6f\\n\", b-a}'", 1024)
run("trap USR1", "trap ':' USR1; export PATH=$(printf '%s:' $(seq 1 1024))/usr/bin:/bin; t0=$EPOCHREALTIME; for i in $(seq 1 1024); do restore_bindings; done; t1=$EPOCHREALTIME; awk -v a=\"$t0\" -v b=\"$t1\" 'BEGIN{printf \"%.6f\\n\", b-a}'", 1024)
run("pipeline", "export PATH=$(printf '%s:' $(seq 1 1024))/usr/bin:/bin; t0=$EPOCHREALTIME; for i in $(seq 1 256); do restore_bindings | :; done; t1=$EPOCHREALTIME; awk -v a=\"$t0\" -v b=\"$t1\" 'BEGIN{printf \"%.6f\\n\", b-a}'", 256)
PY
```

macOS arm64 実機（パイプ `stderr`・3 者交互実行 5 回の中央値、ローカル release 増分 `+0 B`）で、未発見コマンドが子プロセス経路へフォールバックする際の重複 `PATH` 走査（パイプ `stderr`・トラップ監視は 3 回→1 回、パイプラインは 2 回→1 回）を `PreparedCommand::missing_path` で 1 回に削減し、候補ゼロ時の `Environment::prepare` も省略した。1,024 件相対 `PATH` × 1,024 回未発見は **2,049.4 → 1,084.3 ms（1.89 倍高速化、Bash 比 0.81x）**、`trap ':' USR1` フォールバックも **2,053.2 → 1,073.9 ms（1.91 倍、Bash 比 0.81x）**、パイプライン `missing | :` は **464.6 → 350.7 ms（1.32 倍、Bash 比 0.99x）**に改善した（残余時間は同じ 100 万回 `stat` + 子 `fork` の OS コスト律速）。

<a id="source-review-preexisting"></a>

## 2026-12-10 · Pre-existing compatibility fixes and single `Atom::Choice` matching / 既存互換不具合修正と単一 `Atom::Choice` 照合の高速化

Native macOS arm64, `cargo build --release` (baseline `2c78748` `2,991,904 B` → revised `2,991,920 B`, `+16 B`), GNU Bash 5.3.20, `LC_ALL=C`, `PATH=/usr/bin:/bin`. Running-shell timing via `$EPOCHREALTIME` across 9 rotating interleaved samples (7 for the 160k scalar-copy loops; 1 warmup dropped).

| Workload | Before (ms) | After (ms) | Bash (ms) | After / Bash | vs Before |
|---|---:|---:|---:|---:|---:|
| Choice K=32 `first/last/first` × 2,048 | 5.159 | 3.509 | 27.199 | 0.13x | 1.47x |
| Choice K=32 `first_only` × 2,048 | 4.959 | 3.555 | 25.816 | 0.14x | 1.39x |
| Choice K=64 `first/last/first` × 2,048 | 7.523 | 5.129 | 39.966 | 0.13x | 1.47x |
| Choice K=64 `first_only` × 2,048 | 8.176 | 4.177 | 33.052 | 0.13x | 1.96x |
| Choice K=128 `first/last/first` × 2,048 | 12.445 | 7.374 | 57.606 | 0.13x | 1.69x |
| Choice K=128 `first_only` × 2,048 | 12.265 | 5.935 | 50.063 | 0.12x | 2.07x |
| `*@(*b|)a` shortest prefix N=2,000 | 0.042 | 0.047 | 0.028 | 1.68x | 0.89x |
| `*@(*b|)a` shortest prefix N=4,000 | 0.046 | 0.052 | 0.036 | 1.44x | 0.88x |
| `*@(@(*b)|)a` longest prefix N=4,000 | 0.196 | 0.141 | — (stalls >60s) | — | 1.39x |
| `*@(@(*b)|)a` shortest miss N=4,000 | 0.194 | 0.255 | — (stalls >60s) | — | 0.76x |
| `+(*b\|a)` longest prefix `a`×4,000 | 75.686 | 0.321 | — | — | 235.78x |
| `*@(w001*\|…\|w128*)!` longest 16 KiB | 3.194 | 0.389 | 0.366 | 1.06x | 8.21x |
| `x?(a)^2000` shortest prefix `x`+`a`×4,000 | 102.988 | 0.499 | 0.155 | 3.22x | 206.39x |
| `Choice128` prefix miss × 10,000 (4,000 `z`) | 24.402 | 23.799 | — | — | 1.03x |
| `Choice128?x` prefix miss × 10,000 (4,000 `z`) | 25.256 | 25.374 | — | — | 1.00x |
| `x=$y` × 160,000 (1-byte dst name) | 46.144 | 46.877 | 374.613 | 0.13x | 0.98x |
| `x=$y` × 160,000 (4,096-byte dst name) | 103.622 | 101.979 | 2,727.756 | 0.04x | 1.02x |

Reproduction command (set `BASE`, `AFTER`, `REF_BASH` to the baseline, candidate, and reference Bash binaries):

```sh
python3 - <<'PY'
import os, statistics, subprocess
SHELLS = [("base", os.environ["BASE"]), ("after", os.environ["AFTER"]), ("bash", os.environ["REF_BASH"])]
ENV = {"LC_ALL": "C", "PATH": "/usr/bin:/bin"}
def run(label, script, rounds=9, shells=SHELLS):
    med = {k: [] for k, _ in shells}
    for r in range(rounds + 1):
        for k, exe in shells[r % len(shells):] + shells[:r % len(shells)]:
            out = subprocess.check_output([exe, "--noprofile", "--norc", "-c", script], text=True, env=ENV)
            if r > 0:
                med[k].append(float(out.splitlines()[-1]) * 1000.0)
    print(label, {k: round(statistics.median(v), 3) for k, v in med.items()})
for k in (32, 64, 128):
    pat = "@(" + "|".join(f"w{i:03d}" for i in range(k)) + ")"
    for mode, seq in [("first/last/first", f"w000 w{k-1:03d} w000"), ("first_only", "w000 w000 w000")]:
        run(f"Choice K={k} {mode}", f"shopt -s extglob; t0=$EPOCHREALTIME; hits=0; i=0\nwhile (( i < 2048 )); do for w in {seq}; do case $w in {pat}) (( hits += 1 ));; esac; done; (( i += 1 )); done\nt1=$EPOCHREALTIME; (( hits == 6144 )) || exit 9; awk -v a=\"$t0\" -v b=\"$t1\" 'BEGIN{{printf \"%.6f\\n\", b-a}}'")
for n in (2000, 4000):
    run(f"*@(*b|)a shortest N={n}", f"shopt -s extglob; p='*@(*b|)a'; s=\"a$(printf '%0{n}d' 0)\"; t0=$EPOCHREALTIME; r=${{s#$p}}; t1=$EPOCHREALTIME; (( ${{#r}} == {n} )) || exit 9; awk -v a=\"$t0\" -v b=\"$t1\" 'BEGIN{{printf \"%.6f\\n\", b-a}}'")
run("*@(@(*b)|)a longest N=4000", "shopt -s extglob; p='*@(@(*b)|)a'; s=\"a$(printf '%04000d' 0)\"; t0=$EPOCHREALTIME; r=${s##$p}; t1=$EPOCHREALTIME; (( ${#r} == 4000 )) || exit 9; awk -v a=\"$t0\" -v b=\"$t1\" 'BEGIN{printf \"%.6f\\n\", b-a}'", shells=SHELLS[:2])
run("*@(@(*b)|)a shortest miss N=4000", "shopt -s extglob; p='*@(@(*b)|)a'; s=\"$(printf '%04000d' 0)\"; t0=$EPOCHREALTIME; r=${s#$p}; t1=$EPOCHREALTIME; (( ${#r} == 4000 )) || exit 9; awk -v a=\"$t0\" -v b=\"$t1\" 'BEGIN{printf \"%.6f\\n\", b-a}'", shells=SHELLS[:2])
run("+(*b|a) longest a*4000", "shopt -s extglob; p='+(*b|a)'; s=\"$(printf 'a%.0s' {1..4000})\"; t0=$EPOCHREALTIME; r=${s##$p}; t1=$EPOCHREALTIME; [[ -z $r ]] || exit 9; awk -v a=\"$t0\" -v b=\"$t1\" 'BEGIN{printf \"%.6f\\n\", b-a}'", rounds=7, shells=SHELLS[:2])
pat_stars = "*@(" + "|".join(f"w{i:03d}*" for i in range(1, 129)) + ")!"
words_16k = "".join(f"w{(i % 128) + 1:03d}" for i in range(4000)) + "!"
run("*@(w001*|..|w128*)! 16k", f"shopt -s extglob; p='{pat_stars}'; s='{words_16k}'; t0=$EPOCHREALTIME; r=${{s##$p}}; t1=$EPOCHREALTIME; [[ -z $r ]] || exit 9; awk -v a=\"$t0\" -v b=\"$t1\" 'BEGIN{{printf \"%.6f\\n\", b-a}}'", rounds=7)
run("x?(a)^2000 # x+a*4000", f"shopt -s extglob; p='x{'?(a)'*2000}'; s=\"x$(printf 'a%.0s' {{1..4000}})\"; t0=$EPOCHREALTIME; r=${{s#$p}}; t1=$EPOCHREALTIME; (( ${{#r}} == 4000 )) || exit 9; awk -v a=\"$t0\" -v b=\"$t1\" 'BEGIN{{printf \"%.6f\\n\", b-a}}'", rounds=7)
pat128 = "@(" + "|".join(f"w{i:03d}" for i in range(128)) + ")"
for label, pat in [("Choice128 miss 10k", pat128), ("Choice128?x miss 10k", pat128 + "?x")]:
    run(label, f"shopt -s extglob; p='{pat}'; s=\"$(printf 'z%.0s' {{1..4000}})\"; t0=$EPOCHREALTIME; i=0; while (( i < 10000 )); do r=${{s#$p}}; (( i += 1 )); done; t1=$EPOCHREALTIME; (( ${{#r}} == 4000 )) || exit 9; awk -v a=\"$t0\" -v b=\"$t1\" 'BEGIN{{printf \"%.6f\\n\", b-a}}'", rounds=7, shells=SHELLS[:2])
for dlen in (1, 4096):
    d = "x" * dlen
    run(f"x=$y 160k ({dlen}B dst)", f"{d}=old; src=y; t0=$EPOCHREALTIME; i=0; while (( i < 160000 )); do {d}=$src; (( i += 1 )); done; t1=$EPOCHREALTIME; [[ ${d} == y ]] || exit 9; awk -v a=\"$t0\" -v b=\"$t1\" 'BEGIN{{printf \"%.6f\\n\", b-a}}'", rounds=7)
PY
```

macOS arm64 実機（実行中シェル計測・中央値、ローカル release 増分 `+16 B`）で、単一 `Atom::Choice` の二重走査を省く直接一致により K=32〜128 の `case` 照合は 1.39〜2.07 倍高速化した（Bash 比 0.12〜0.14x）。`endings_from` / `repeat_ends` の開始位置集合一括伝搬・先頭 `*` 分岐の初回限定評価・末尾 `*` 分岐の既覆範囲スキップ、および `run_prefix` の上限キャップ付き指数探索により、早期一致時は二次時間の走査を避けつつ（残余文字列のコピー自体は長さに比例する）、`*@(w001*|…|w128*)!`（0.389 ms・3.95 MiB RSS、基準版比 8.21x）、`+(*b|a)`（0.321 ms、基準版比 235.78x）、`x?(a)^2000`（0.499 ms、基準版比 206.39x）、`*@(@(*b)|)a` 最長除去（0.141 ms、基準版比 1.39x）、128 択有界ミスマッチ（23.80 ms、基準版比 1.03x）を大幅に改善または維持した。なお `*@(@(*b)|)a` の 4,000 B 最短ミスマッチ（0.255 ms 対 基準版 0.194 ms）は線形時間を保つ一方、指数探索の追加反復分だけ基準版より約 30% 遅い。`copy_existing_scalar` は `reaches_child_with` で二重ハッシュ検索を省き、4,096 B 変数名 16 万回コピーで基準版と同等（101.98 ms 対 103.62 ms、Bash 比 0.04x）を維持した。

<a id="overnight-pack-five"></a>

## 2026-12-10 · `/dev/null` redirect cache, parameter expansion fast paths, `: $((...))`, `arr+=("$x")`, and extended `eval` / `/dev/null` リダイレクトキャッシュ・パラメータ展開・`: $((...))`・配列追記・拡張 `eval` の高速化

Native macOS arm64, `cargo build --release` (baseline `e9c768e` `3,008,448 B` → final post-review `3,025,008 B`), GNU Bash 5.3.20, `LC_ALL=C`, `PATH=/usr/bin:/bin`. Each row runs 1 warmup plus 9 rotating 3-way interleaved samples (full `-c` execution, verifying identical stdout and exit status across before, after, and Bash), with total process heap allocations via `tools/ci/count-heap.c`.

| Workload | Before (ms) | After (ms) | Bash (ms) | After / Bash | Speedup | Total mallocs (before → after) |
|---|---:|---:|---:|---:|---:|---:|
| 5,000 × `printf "%s\n" "$S" >/dev/null` (stateless 2-FD check) | 81.92 | 8.79 | 101.37 | 0.09x | 9.32x | 50,211 → 234 |
| 5,000 × `echo "$S" >/dev/null` (stateless 2-FD check) | 74.75 | 9.63 | 104.09 | 0.09x | 7.76x | 45,209 → 230 |
| 5,000 × `unset _no_such_var 2>/dev/null` (`SilenceStderr`) | 74.29 | 12.07 | 98.85 | 0.12x | 6.16x | 5,224 → 5,225 |
| 2,000 × `kill -0 $$ 2>/dev/null` (`SilenceStderr`) | 35.12 | 8.85 | 41.90 | 0.21x | 3.97x | 24,207 → 24,208 |
| 5,000 × `: >/dev/null` (stateless 2-FD check) | 61.54 | 9.18 | 86.53 | 0.11x | 6.70x | 218 → 220 |
| 20,000 × `r="${S:-fallback}"; r="${U:-fallback}"` | 27.04 | 10.52 | 81.10 | 0.13x | 2.57x | 260,222 → 223 |
| 20,000 × `r="${S:4:10}"` (ASCII prefix slice) | 19.28 | 9.41 | 59.41 | 0.16x | 2.05x | 160,213 → 214 |
| 2,048 × `${s:0:1}` / `${t:0:1}` on 64 KiB strings | 16.65 | 13.71 | 823.61 | 0.02x | 1.21x | — |
| 10,000 × `r="${S,,}"` (ASCII case conversion) | 12.69 | 6.92 | 35.29 | 0.20x | 1.83x | 70,214 → 215 |
| 10,000 × `r="${S//beta/BETA}"` (literal replace) | 15.31 | 7.87 | 44.69 | 0.18x | 1.95x | 120,217 → 218 |
| 20,000 × `: $((i+=1))` | 16.91 | 10.37 | 73.25 | 0.14x | 1.63x | 120,236 → 236 |
| 10,000 × `arr+=("$x")` | 9.30 | 7.67 | 40.81 | 0.19x | 1.21x | 30,217 → 10,217 |
| 2,000 × `eval "nv_$i=hello"` (new scalar) | 8.56 | 7.95 | 18.22 | 0.44x | 1.08x | 32,318 → 20,215 |
| 2,000 × `eval "va_$k+=x"` (append) | 7.55 | 6.35 | 18.42 | 0.34x | 1.19x | 24,640 → 16,344 |
| 5,000 × `eval "arr[$i]=x"` (indexed array) | 13.49 | 9.47 | 31.63 | 0.30x | 1.42x | 75,214 → 45,213 |
| Review scaling fix: 3 × 8,000 literal prefixes on `true` | 82.16 | 13.76 | — | — | 5.97x | — |
| Review scaling fix: 65,536 private vars + 70 × `X=tmp true; /usr/bin/true` | 244.55 | 174.38 | — | — | 1.40x | — |
| Discarded trial: 10,000 × `f() { local a=1 b=2; ... }` (`spare_bindings` in `enter_scope`) | 16.74 | 17.00 | 68.66 | 0.25x | 0.98x | 140,222 → 130,223 |

Core `tools/bench.py --case core --runs 7` confirmed `100 builtin redirections` improved to `3.858 ms` vs Bash `6.533 ms` (`0.591x`). Full validation passed `cargo test` (153 + 4), `tests/review_runtime.py` (32), `tests/review_r3_runtime.py` (36), `tests/review_whole_process.py` (21 Tonari checks), `tests/review_language.py`, `tests/review_r3_language.py` (79), `tests/review_r3_state.py` (61), and `tests/shell.py` (795 tests, 7 skipped, including `test_overnight_review_regressions`).

macOS arm64 実機（3 者交互実行の中央値）で、永続 FD を一切残さない 2-FD 予約検査と `SilenceStderr` による `/dev/null` 高速化は `printf`/`echo`/`: >/dev/null` が **6.7〜9.3 倍**、`unset`/`kill 2>/dev/null` が **4.0〜6.2 倍**、`${S:-d}`/`${S:4:10}`/`${S,,}`/`${S//a/b}` は **1.83〜2.57 倍**（反復内確保ゼロ化）、`: $((i+=1))` は **1.63 倍**、`arr+=("$x")` は **1.21 倍**、拡張 `eval` は **1.08〜1.42 倍**高速化した。独立レビューで検出された 8,000 前置代入（5.97 倍改善）・65,536 変数環境キャッシュ（1.40 倍改善）・64 KiB 固定長スライス（Bash 比 0.02x）も解消した。`enter_scope` での `spare_bindings` 再利用は不採用とした。

<a id="overnight-pack-four"></a>

## 2026-12-10 · Associative/indexed reads & writes, in-place array join, plain `eval` assignment, and trim fast paths / 連想・添字配列アクセス、配列結合、単純 `eval` 代入、トリム展開の高速化

Native macOS arm64, `cargo build --release` (baseline `4b4c6fb` `2,991,920 B` → revised `3,008,448 B`, `+16,528 B` = +1 Mach-O page), GNU Bash 5.3.20, `LC_ALL=C`, `PATH=/usr/bin:/bin`. Each row runs 1 warmup plus 9 rotating 3-way interleaved samples (full `-c` execution including setup, verifying identical stdout and exit status across before, after, and Bash), with total process heap allocations via `tools/ci/count-heap.c`.

| Workload | Before (ms) | After (ms) | Bash (ms) | After / Bash | Speedup | Total mallocs (before → after) |
|---|---:|---:|---:|---:|---:|---:|
| 20,000 × `r="${MAP[key$k]}"` (64-entry assoc array) | 19.71 | 11.11 | 75.16 | 0.15x | 1.77x | 140,955 → 956 |
| 20,000 × `r="${arr[$k]}"` (64-entry indexed array) | 23.64 | 12.02 | 75.13 | 0.16x | 1.97x | 200,625 → 626 |
| 10,000 × `B["k$k"]="${A[k$k]}"` (assoc copy/overwrite) | 15.87 | 8.74 | 44.43 | 0.20x | 1.82x | 120,970 → 1,098 |
| 10,000 × `s="${arr[*]}"` (64-entry array, `IFS=:`) | 14.99 | 11.92 | 93.46 | 0.13x | 1.26x | 60,625 → 626 |
| 10,000 × `s="${arr[@]}"` (64-entry array, `IFS=:`) | 12.46 | 11.92 | 104.26 | 0.11x | 1.05x | 30,625 → 626 |
| 5,000 × `eval "v_$k=hello_world"` (existing scalar) | 10.06 | 8.92 | 33.64 | 0.27x | 1.13x | 61,368 → 41,368 |
| 20,000 × `r="${P#*beta_}"` (prefix shortest wildcard trim) | 16.99 | 9.18 | 67.81 | 0.14x | 1.85x | 140,215 → 216 |
| 20,000 × `r="${P##*beta_}"` (prefix longest wildcard trim) | 17.14 | 8.80 | 69.54 | 0.13x | 1.95x | 140,215 → 216 |
| 20,000 × `r="${S%.*}"` (suffix shortest wildcard trim) | 17.06 | 8.58 | 60.08 | 0.14x | 1.99x | 140,215 → 216 |
| 20,000 × `r="${S%%.*}"` (suffix longest wildcard trim) | 16.50 | 8.65 | 66.64 | 0.13x | 1.91x | 140,215 → 216 |
| 10,000 × `r="$S"; r="${r#*/}"; r="${r%%/*}"` (>128 B self-trim) | 18.60 | 9.18 | 81.92 | 0.11x | 2.03x | 140,247 → 247 |
| 20,000 × `r="${P#prefix_}"; r="${r%_suffix}"` (literal trims) | 27.98 | 11.23 | 99.51 | 0.11x | 2.49x | 280,223 → 224 |

Full validation passed `cargo test` (153 unit + 4 allocator_fork), `tests/review_language.py`, `tests/review_r3_language.py` (79 checks), `tests/review_r3_state.py` (61 cases), and `tests/shell.py` (790 tests, 7 skipped, including 4 new regression suites).

macOS arm64 実機で 3 者を交互実行し（各 9 回の中央値、ローカル release バイナリ増分 `+16,528 B` = Mach-O 1 ページ）、連想/添字配列の要素参照・連想上書き代入は 1.77〜1.97 倍（反復内確保ゼロ化）、`IFS=:` 下の `s="${arr[*]}"` 配列結合は 1.26 倍（確保 60,625 → 626）、単純 `eval` 代入は 1.13 倍、`#`/`##`/`%`/`%%` のワイルドカード・自己代入・リテラルトリムは 1.85〜2.49 倍（反復内確保ゼロ化、Bash 比 0.11〜0.14x）それぞれ高速化した。

<a id="overnight-pack-three"></a>

## 2026-12-10 · Unquoted scalar reuse, direct extglob groups, `trap` lookup, and indexed array assignment / 引用なし変数・extglob・`trap`・配列代入の高速化

Native macOS arm64, `cargo build --release` (baseline `38e353b` `2,991,904 B` → revised `2,991,920 B`, `+16 B`), GNU Bash 5.3.20, `LC_ALL=C`, `PATH=/usr/bin:/bin`. Each row runs 1 warmup plus 11 rotating 3-way interleaved samples (`BODY_SH` only), checking identical stdout and exit status, with net `BODY_SH` allocations via `tools/ci/count-heap.c`.

| Workload | Before (ms) | After (ms) | Bash (ms) | After / Bash | Speedup | Net mallocs (before → after) |
|---|---:|---:|---:|---:|---:|---:|
| 20,000 × `while [ $i -lt 20000 ]; do s=$((s+i)); i=$((i+1)); done` | 14.16 | 7.68 | 74.13 | 0.10x | 1.84x | 180,043 → 20,057 |
| 20,000 × `echo $x` (unquoted, redirected once) | 35.87 | 27.06 | 70.00 | 0.39x | 1.33x | 120,025 → 40 |
| 20,000 × `[[ ab == @(a\|ab\|abc\|a*b) ]]` (literal arm hit) | 14.05 | 8.06 | 48.44 | 0.17x | 1.74x | 180,058 → 58 |
| 20,000 × `[[ axxxb == @(a\|ab\|abc\|a*b) ]]` (star arm hit) | 14.94 | 8.12 | 49.92 | 0.16x | 1.84x | 160,058 → 58 |
| 20,000 × `[[ axxxc == @(a\|ab\|abc\|a*b) ]]` (miss) | 12.34 | 5.48 | 36.55 | 0.15x | 2.25x | 160,056 → 56 |
| 2,000 × `trap "" HUP INT TERM USR1 USR2 ALRM PIPE; trap - ...` | 11.43 | 9.40 | 22.72 | 0.41x | 1.22x | 28,092 → 93 |
| 20,000 × `a[$i]=$i` | 19.09 | 5.70 | 40.26 | 0.14x | 3.35x | 180,025 → 20,025 |
| 20,000 × `a[i]=$i` | 14.33 | 6.18 | 39.49 | 0.16x | 2.32x | 100,025 → 20,025 |

Full validation passed `cargo test` (153 unit + 4 allocator_fork), `tests/review_language.py`, `tests/review_r3_language.py` (79 checks), and `tests/shell.py` (786 tests, 7 skipped).

macOS arm64 実機で 3 者を交互実行し（各 11 回の中央値、リリースサイズ増分 `+16 B`）、`a[$i]=$i` は 3.35 倍、`a[i]=$i` は 2.32 倍、extglob 照合は 1.74〜2.25 倍（ヒープ確保ほぼゼロ化）、引用なし `while [ $i -lt 20000 ]` は 1.84 倍、`echo $x` は 1.33 倍（確保ゼロ化）、`trap` 反復設定・解除は 1.22 倍（確保ほぼゼロ化）それぞれ高速化した。

<a id="overnight-literal-builtins"></a>

## 2026-12-10 · Literal fast paths for `IFS= read` and quoted `[` / `test` / `IFS= read` と引用付き `[` / `test` の高速化

Native macOS arm64, `cargo build --release` (both baseline `595c4c4` and revised binary `2,991,904 B`, `+0 B`), GNU Bash 5.3.20, `LC_ALL=C`, `PATH=/usr/bin:/bin`. Each row runs 1 warmup plus 11 rotating 3-way interleaved samples (`BODY_SH` only), verifying identical stdout and status, with net `BODY_SH` allocations measured via `tools/ci/count-heap.c`.

| Workload | Before (ms) | After (ms) | Bash (ms) | After / Bash | Speedup | Net mallocs (before → after) |
|---|---:|---:|---:|---:|---:|---:|
| 5,000 × `while IFS= read -r line; do n=$((n+1)); done` | 12.34 | 10.42 | 26.94 | 0.39x | 1.18x | 60,054 → 25,069 |
| 5,000 × `while IFS=, read -r a b c; do n=$((n+1)); done` | 13.47 | 11.04 | 31.25 | 0.35x | 1.22x | 80,067 → 30,088 |
| 20,000 × `while [ "$i" -lt 20000 ]; do s=$((s+i)); i=$((i+1)); done` | 10.78 | 7.40 | 74.30 | 0.10x | 1.46x | 120,040 → 20,051 |
| 20,000 × `test "$a" = "$b" && n=$((n+1))` | 9.57 | 7.00 | 74.89 | 0.09x | 1.37x | 100,032 → 20,045 |
| 64 × `f` (256-iter `while [ "$i" -lt 256 ]` inside function) | 8.49 | 6.37 | 61.68 | 0.10x | 1.33x | 99,735 → 18,519 |
| 50,000 × `X=1 :` (existing `X=0`) | 28.21 | 26.34 | 165.26 | 0.16x | 1.07x | 500,022 → 450,021 |

Full validation passed `cargo test` (153 unit + 4 allocator_fork), `tests/review_r3_state.py` (61 cases), and `tests/shell.py` (782 tests, 7 skipped).

macOS arm64 実機で 3 者を交互実行し（各 11 回の中央値、リリースサイズ差分 `+0 B`）、`while [ "$i" -lt 20000 ]` は 1.46 倍高速化（malloc 約 10 万回削減・Bash 比 `0.10x`）、`test "$a" = "$b"` は 1.37 倍高速化、`IFS= read` / `IFS=, read` は 1.18〜1.22 倍高速化（malloc 3.5〜5 万回削減）、`X=1 :` も 1.07 倍高速化した。

<a id="overnight-path-and-complete"></a>

## 2026-12-10 · Long-PATH misses and repeated `complete` registrations / 長い PATH の未発見探索と `complete` 反復登録

Native macOS arm64, `cargo build --release` (untrained release profile, both baseline `2c78748` and revised binary `2,991,904 B`, `+0 B`), GNU Bash 5.3.20, `LC_ALL=C`, `PATH=/usr/bin:/bin`. Each row runs 1 warmup plus 11 rotating 3-way interleaved samples after `SETUP_SH` completes (`BODY_SH` only), checking identical stdout and exit status across before, after, and Bash. Heap counts measure net `BODY_SH` allocations via `tools/ci/count-heap.c`.

| Workload | Before (ms) | After (ms) | Bash (ms) | After / Bash | Speedup | Net mallocs (before → after) |
|---|---:|---:|---:|---:|---:|---:|
| 256-entry `PATH`, 20 × `nonexistent_cmd 2>/dev/null` | 187.58 | 3.77 | 26.44 | 0.14x | 49.7x | 5,366 → 140 |
| 256-entry `PATH`, 20 × `nonexistent_cmd >/dev/null 2>&1` | 168.55 | 3.69 | 25.51 | 0.14x | 45.7x | 5,387 → 161 |
| 256-entry `PATH`, 20 × `x=$(nonexistent_cmd 2>/dev/null)` | 185.48 | 22.29 | 44.16 | 0.50x | 8.3x | (child) |
| 256 × `complete -o filenames -S / -W "a b c" "${cmds[@]}"` (256 cmds) | 8.97 | 6.09 | 26.09 | 0.23x | 1.47x | 201,295 → 69,961 |
| 256 × `complete $SPEC` (256-word split into command names) | 9.61 | 6.68 | 9.36 | 0.71x | 1.44x | 201,025 → 70,204 |
| Discarded trial: 256 × `. ./f$i.sh` (`< 512 B` stack read) | 5.36 | 5.34 | 6.32 | 0.85x | 1.00x | 3,863 → 3,607 |

Core `tools/bench.py --case core --runs 7` medians remained within target with no regression (`first prompt` 5.383 vs 5.406 ms, `-c :` 3.156 vs 3.146 ms, `external true` 4.433 vs 5.133 ms, `boolean builtins` 3.107 vs 3.169 ms, `100 builtin redirections` 4.435 vs 4.460 ms). Full validation passed `cargo test` (153 unit + 4 allocator_fork), `tests/shell.py` (780 tests, 7 skipped), `tests/review_runtime.py` (32 witnesses), and `tests/review_r3_runtime.py` (36 tests).

macOS arm64 実機で変更前・変更後・GNU Bash 5.3.20 の 3 者を交互実行し（各 11 回の中央値、出力と終了値の一致を照合、リリースバイナリ増分 `+0 B`）、長い PATH での未発見コマンドは `2>/dev/null` で 49.7 倍、`>/dev/null 2>&1` で 45.7 倍、コマンド置換内でも 8.3 倍高速化した。`complete` の 256 コマンド反復登録も 1.47 倍高速化し、ヒープ確保を約 13.1 万回削減した。小ファイル `. file` のスタック読み込み試作は時間改善がなく不採用とした。

<a id="home-tab-pengwin"></a>

## 2026-12-08 · Selecting a home directory / ホームのディレクトリを選択する

Ryzen 9 5950X, Pengwin WSL2 6.18.58.1, CPU 4, generic x86-64 static PIE. Base `2c78748` was 2,804,984 B. The corrected build was 2,804,344 B. Both used their own release PGO profiles. Each sample started a fresh PTY in `~/elsewhere` with visible directories `~/Documents` and `~/elsewhere` and one regular file. Time starts at the key write. For Tonari, the Tab marker was the first-page footer and the ↓ marker was the selected `> ~/Documents/` row. Every timed selection ended in a check of `$PWD`. Values are median / p95 milliseconds for 31 interleaved samples after three warmups.

| Release and Down binding | First Tab | ↓ to selection |
|---|---:|---:|
| Base, default | 0.197 / 0.305 | 0.100 / 0.207 |
| Corrected, default | 0.145 / 0.241 | 0.093 / 0.215 |
| Base, explicit `history-search-forward` | Page shown | Page dismissed |
| Corrected, explicit `history-search-forward` | 0.203 / 0.334 | 0.096 / 0.149 |
| GNU Bash 5.2.37, explicit binding | 0.179 / 0.245 | — |

Bash used `complete -o filenames -d cd` and `show-all-if-ambiguous on`. Its marker was the visible `Documents/` candidate. Typing `Doc<Tab><Enter>` after the list reached the same directory. Reproduce the Tonari interaction with `python3 tests/shell.py /path/to/tonari -k cd_home_tab_with_explicit`. The fix restores selection with Pengwin’s key binding.

<a id="amd64-overnight-fixes"></a>

## 2026-12-07 · Replaying the overnight findings / 夜間に検出した入力の追試

Ryzen 9 5950X, WSL2 Linux 6.18.58.1, GNU Bash 5.2.37, generic x86-64 static PIE. The baseline rebuilt from checkout `88830a9102cd6a893fb0fdb33b59c4a2a621ab66` was byte-identical to the [overnight binary](#amd64-overnight-382) from runtime `62038ed`. The after column uses the independently reviewed runtime and tests from local snapshot `82c8976d944a0d42cf5236a3f6fad5e743cc7ef4` with its own freshly trained release profile. The working branch stayed at `88830a9`. Each cell gives median milliseconds in **before / after / Bash** order, with 31 interleaved measured samples per executable and CPU. Round 22 used 16 successful directory changes and a checked child. Round 170 checked both the number of lines and the first variable name. Generated cases ran in a private tmpfs. Repository cases used the normal disk-backed fixture. [Drivers, input, sample CSVs, p95s and build identities](native-2026-12-06-amd64/verified-findings.zip)

| Input | CPU 4 | CPU 16 |
|---|---:|---:|
| Round 22, 4 relative hashes | 0.703 / 0.695 / 0.784 | 0.707 / 0.708 / 0.786 |
| Round 22, 512 relative hashes | 17.750 / 17.364 / 0.807 | 17.666 / 17.516 / 0.826 |
| `hash-cd-relative`, 256 symlinked executables | 16.932 / 15.555 / 1.038 | 16.960 / 15.562 / 1.049 |
| `hash-cd-switch`, alternating between two directories | 16.857 / 15.493 / 1.049 | 17.010 / 15.626 / 1.077 |
| `hash-cd-absolute` | 0.735 / 0.676 / 0.997 | 0.750 / 0.698 / 1.021 |
| `hash-cd-explicit-many` | 0.793 / 0.747 / 1.624 | 0.800 / 0.744 / 1.652 |
| Round 170, one matching variable | 0.515 / 0.348 / 0.442 | 0.514 / 0.347 / 0.435 |
| Round 170, 256 matches | 0.601 / 0.412 / 2.031 | 0.605 / 0.401 / 2.064 |
| `compgen` alone, one match | 0.074 / 0.060 / 0.074 | 0.073 / 0.064 / 0.073 |
| `mapfile` from a one-line regular file | 0.109 / 0.098 / 0.081 | 0.111 / 0.099 / 0.084 |
| `mapfile` from a one-line `printf` process substitution | 0.477 / 0.336 / 0.402 | 0.479 / 0.325 / 0.403 |

A separate comparison using the baseline PGO profile for both builds also reduced both repository relative-hash cases by about 1.5 ms and the one-name process substitution by about 0.17 ms. The hash path shares the parent lookup for file metadata. It still checks each live file's effective execute permission after every successful `cd`. Bash's stale-hash behavior accounts for much of the remaining difference. In round 170 the largest saving followed the anonymous pipe. The syscall trace shows a helper thread before the change, zero helper threads afterwards and a real read-only open of the same descriptor path in both versions. [Raw timings and traces](native-2026-12-06-amd64/verified-findings.zip)

相対 PATH の既存2ケースは約8%短縮した。実ファイル512個を使う第22巡では短縮幅は0.15〜0.39 msで、無効な登録を `cd` 時に取り除くための再検査が残る。第170巡は変数1件でも約0.17 ms短縮し、変数列挙を `printf` に替えた対照でもパイプ経路の改善を再現した。

| Small overnight lead, 128 repetitions and checked output each time | CPU 4 | CPU 16 |
|---|---:|---:|
| Round 176, pathname expansion with two matching files | 2.016 / 2.052 / 2.973 | 1.972 / 2.045 / 3.001 |
| Round 185, two scalar assignments with changes to IFS, 64 bytes | 0.383 / 0.384 / 1.807 | 0.377 / 0.365 / 1.711 |
| Round 235, two associative key reads, four unrelated keys | 0.247 / 0.225 / 1.153 | 0.236 / 0.231 / 1.092 |

In the single-operation replay, the fresh binary's small glob took 0.081 ms against Bash at 0.080 ms on both CPUs. Its 512-file control and all three throughput controls were faster than Bash. Scalar assignments in round 185 never triggered field splitting. The two keyed reads in round 235 never enumerated the array. These three inputs supplied no reason to change those subsystems. The complete executable grew from 2,776,088 to 2,778,584 B (+2,496), and ELF `.text` from 2,539,789 to 2,542,301 B (+2,512). The native build passed the static PIE and dependency checks. It remains above the 2,700,000 B maintenance guideline and below the 3,000,000 B release limit.

第176・185・235巡は元の式と同一シェル128回の両方で検証した。小規模な glob の単発差は約1〜2 µsで、繰り返すと3件とも両CPUでTonariの方が速い。第185巡はスカラーへの代入、第235巡は指定した2キーの参照だった。配布バイナリは2,496 B増えた。性能上の採用理由は上表の相対 PATH とプロセス置換の短縮である。

The final release passed all 150 Rust unit tests and all 30 focused hash, FIFO, process-substitution and mapfile tests. The Ubuntu 24.04 shell suite ran 761 tests, with 752 passing and nine skipping, using GNU Bash 5.2.21 and generated UTF-8 locales. The Pengwin suite had 20 distinct failing test names. Nineteen reproduced in the baseline and final named-executable comparison. The remaining PTY timing failure reproduced on both builds in repeated trials. See the [environment comparison and control](native-2026-12-06-amd64/verified-findings.zip).

Rust 単体150件・対象のシェル試験30件が通った。Ubuntu 24.04 で全761件を実行し、752件成功、9件スキップだった。Pengwin で失敗した20試験名はすべて変更前にも再現した。端末の一件は繰り返すと再現し、後続コマンドを待つ対照は全回成功した。

<a id="amd64-mixed-hash-review"></a>

### 2026-12-07 · Mixed command hashes on integrated main / 統合後の混在ハッシュ表

Independent review on main `062807e` found extra full-table walks in the first integrated draft `dcd999b`. Hash 8,192 explicit names and 1, 8 or 16 ordinary executables from a relative PATH directory. Change directory to `.` 256 times, then verify the explicit binding and invoke a relative command. The key order places the relative names first or last. Each cell gives median milliseconds for **main / first draft / final** on the Ryzen 9 5950X, with 15 interleaved, checked samples per executable after two warm-ups.

| Automatic relative names among 8,192 explicit names | CPU 4 | CPU 16 |
|---|---:|---:|
| 1, first | 7.46 / 14.15 / 7.44 | 9.83 / 19.95 / 9.86 |
| 1, last | 7.33 / 13.90 / 7.44 | 9.91 / 19.86 / 9.95 |
| 8, first | 13.65 / 21.85 / 13.45 | 18.34 / 30.83 / 18.38 |
| 8, last | 13.65 / 28.93 / 13.83 | 18.69 / 41.24 / 18.64 |
| 16, first | 27.15 / 39.34 / 27.20 | 21.08 / 29.24 / 21.07 |
| 16, last | 28.37 / 50.19 / 27.86 | 20.81 / 35.64 / 20.76 |

The first correction bounded the search for a relative entry and limited metadata collection to neighboring keys with the same parent. At 16 relative names sorted first, the fixed minimum still paid the cost of opening a directory among thousands of explicit entries. The final check requires at least 16 neighboring names and at least one sixteenth of the table. The ordinary retain pass covers every remaining entry. To repeat the repository controls, run `python3 tools/bench_scripts.py FINAL --previous MAIN --timing started --runs 21 --case hash-cd-mixed-first --case hash-cd-mixed-last --case hash-cd-relative`. [Inputs, samples and executable digests](native-2026-12-06-amd64/integrated-hash-check.zip)

明示登録8,192件に相対PATHの自動登録を混ぜ、キーの先頭と末尾の両方に配置した。初回案は適用可否やメタデータ収集のために表を余分に走査した。修正版は先頭16件の範囲で探し、連続する同一親の登録件数が16件以上かつ表の1/16以上の場合に親ディレクトリを共有する。疎な場合も自動の相対登録はすべて再確認し、明示登録と絶対パスの登録は保持する。

<a id="amd64-overnight-382"></a>

## 2026-12-07 · Eight hours on native amd64 / amd64 実機での夜間計測

From December 6 at 21:28 to December 7 at 05:28 JST, OpenCode queried `alignllm/qwen4-35b-a3b-openuncensored` across 12 topics on the Ryzen 9 5950X (Pengwin/WSL2, Linux 6.18.58.1). All 382 completed rounds used the [generic musl build from 62038ed](#amd64-qwen-hash) and GNU Bash 5.2.37. The working checkout was at `88830a9` with local changes at every recorded round boundary. The systemd eight-hour limit interrupted round 383 before it recorded any timing. The driver alternated shell order and ran 15 measured samples per shell and input on each of logical CPUs 4 and 16.

Model-selected levels passed in 26 of 191 rounds, and model-written fixtures passed in 29 of 191. The remaining 327 rounds measured existing benchmarks. Among these, 152 parameterized rounds repeated an already proposed workload. Of the 12 fallback cases, only `hash-cd-relative` had a higher Tonari median than Bash when aggregated over the night on both CPUs. Its 26 round medians had medians of 16.796 / 0.957 ms (Tonari / Bash) on CPU 4 and 16.799 / 0.967 ms on CPU 16.

| Checked input | CPU 4 Tonari / Bash (ms) | CPU 16 Tonari / Bash (ms) |
|---|---:|---:|
| 16 × `cd .` and one checked child, 4 relative hashes (round 22) | 0.946 / 1.039 | 0.952 / 1.058 |
| Same input, 512 relative hashes | 24.499 / 1.060 | 24.679 / 1.065 |
| `mapfile -t hits < <(compgen -A variable bench_var_)`, one matching name (round 170) | 0.640 / 0.576 | 0.644 / 0.579 |
| Same input, 256 matching names | 0.779 / 2.873 | 0.780 / 2.869 |
| One name, independent 31-sample replay | 0.506 / 0.444 | 0.512 / 0.443 |
| 256 names, independent 31-sample replay | 0.609 / 2.047 | 0.600 / 2.031 |

Round 22 checked the child's `ok` output. Round 170 checked the count and first variable name. It measured the complete operation, including process substitution. Extract the archive and run `python3 replay.py 170/proposal.json "$tonari" "$repo/tools" 4 31` on Linux with bubblewrap; stdout is the per-sample CSV. Substitute case 022 to replay the hash scaling. [Input, raw samples, runner and all 382 round summaries](native-2026-12-06-amd64/overnight-382.zip)

12テーマを382巡した。Qwen の指定条件・生成入力で実測できたのが55巡、既存ベンチによる計測が327巡。383巡目は8時間の上限で終了した。相対パスのコマンド登録を4件から512件に増やすと、Tonari の中央値は両 CPU で約0.95 ms から約24.6 ms に増えた。変数列挙とプロセス置換を組み合わせた入力では、一致1件で Tonari が約0.06 ms 遅く、256件で速かった。翌朝の独立した追試でも大小関係は同じだった。

<a id="amd64-qwen-hash"></a>

## 2026-12-06 · Relative command hashes on Ryzen / Ryzen での相対コマンド探索

OpenCode v2.4.5 with `alignllm/qwen4-35b-a3b-openuncensored` selected two published cases before seeing their results. On a Ryzen 9 5950X, Pengwin under WSL2 (kernel 6.18.58.1, ext4), the generic static musl build from `62038ed` (2,776,088 B, SHA-256 `5eaf3247…`) and GNU Bash 5.2.37 ran `hash-cd-absolute` and `hash-cd-relative`. Each populated 256 names before the timer, ran `cd .` 16 times, then executed `p255 ok`. On CPU 4, Tonari took 0.747 and 16.861 ms respectively, Bash 1.001 and 1.010 ms. On CPU 16 with case order reversed the medians were 0.952 and 16.778 ms for Tonari, 1.295 and 1.021 ms for Bash. Each case used five warmups and 21 interleaved samples per shell.

The follow-up used the same directory and symbolic links for both path spellings (`d` and `"$PWD/d"`). Every sample performed the same 16 directory changes and one checked launch of `p0 ok`. Only the entries inserted before the ready signal and the spelling of `PATH` varied. The driver shuffled the six conditions within each block and alternated shell order. The timer starts after setup and includes script execution and shell exit. Every run returned status zero, printed `ok` followed by a newline and produced empty stderr. Values are medians in milliseconds.

| Cached names | Tonari absolute / relative, CPU 4 | Bash absolute / relative, CPU 4 | Tonari absolute / relative, CPU 16 | Bash absolute / relative, CPU 16 |
|---:|---:|---:|---:|---:|
| 1 | 0.720 / 0.806 | 0.946 / 0.971 | 0.721 / 0.810 | 0.941 / 0.956 |
| 16 | 0.718 / 1.659 | 0.941 / 0.953 | 0.722 / 1.632 | 0.948 / 0.962 |
| 256 | 0.745 / 14.347 | 0.973 / 0.982 | 0.737 / 14.291 | 0.966 / 0.986 |

Replay the stock cases with `taskset -c 4 python3 tools/bench_scripts.py "$tonari" --bash /usr/bin/bash --timing started --runs 21 --case hash-cd-absolute --case hash-cd-relative`. Extract the archive and run `python3 hash_scale.py "$tonari" --tools "$repo/tools" --cpu 4 --out cpu4.csv`, then repeat on CPU 16 with a new output path. [Scaling driver, model proposal and raw samples](native-2026-12-06-amd64/hash-cd-pilot.zip)

M1 で確認済みの相対パス再検査の負荷を、amd64 の配布設定でも確認した。登録件数に伴う遅れは相対パスでのみ拡大した。Qwen が選んだ比較と、その説明を検証するために追加した件数別の追試を個別に記録した。[以前の M1 計測とキャッシュの互換条件](#qa24-relative)

The overnight runner uses the generic binary from `62038eda41099e23c102cb69bbe1840aefc3c2e7`, SHA-256 `5eaf32479f1a672abfda155241d1bf6ad3ae77efc2c5b7450207e66fba93ca06`. Its copies of `tools/bench_scripts.py`, `tools/bench_io.py` and `tools/bench.py` match `88830a9102cd6a893fb0fdb33b59c4a2a621ab66`. At preparation on December 6, the working checkout was on `perf/amd64-deallocation` at that latter commit with uncommitted changes. Each new run records the checkout HEAD, branch and dirty flag at launch and at both ends of each round. To review a run on the Ryzen host, open `~/.local/state/tonari-amd64-lab.FtJyH5v3/latest/morning.md`. The dated sibling directories retain previous runs, including rejected proposals and the raw samples.

夜間計測では上記 SHA-256 の Tonari を使い続ける。12月6日の準備時点では作業ブランチが `88830a9` を指し、未コミット変更があった。各巡の開始・終了時点の HEAD と作業ツリーの状態は各巡の `result.json` に残る。後日の追試では計測したバイナリのコミットとハッシュを照合し、Qwen の仮説・棄却理由・実測値を各回のディレクトリからたどれる。

The amd64 launcher runs one experiment at a time for up to eight hours. After saving a round it immediately asks OpenCode for the next proposal. The number of completed rounds depends on inference and measurement time.

amd64 の夜間計測は最長8時間、1巡ずつ直列で行う。各巡の結果を保存したら、すぐ OpenCode に次の実験案を依頼する。巡回数は推論と実測にかかる時間で決まる。

<a id="amd64-size-024"></a>

## 2026-12-06 · Linux amd64 package size / Linux amd64 配布サイズ

These are the installed generic x86-64 executables from the published Debian packages. Verify the package against its release’s `SHA256SUMS`, extract it with `dpkg-deb -x PACKAGE DIR`, then run `stat -Lc %s DIR/usr/bin/tonari` and `size -A -d DIR/usr/libexec/tonari/bash`. The command in `usr/bin` is a symlink. The table counts only bytes stored in the ELF file. [v0.2.3 package](https://github.com/sanohiro/tonari-shell/releases/tag/v0.2.3) · [v0.2.4 package](https://github.com/sanohiro/tonari-shell/releases/tag/v0.2.4)

| On-disk bytes | v0.2.3 | v0.2.4 | Change |
|---|---:|---:|---:|
| Whole executable | 2,795,128 | 2,823,768 | +28,640 |
| Machine code (`.text`) | 2,558,675 | 2,587,870 | +29,195 |
| Read-only data (`.rodata`) | 199,862 | 201,046 | +1,184 |
| Data made read-only after relocation (`.data.rel.ro`) | 25,384 | 22,216 | −3,168 |
| Initialized thread-local data (`.tdata`) | 4,184 | 5,736 | +1,552 |
| All other file bytes, including headers and gaps | 7,023 | 6,900 | −123 |

v0.2.3 already exceeded the 2,700,000 B guideline by 95,128 B. In v0.2.4, machine code occupies 91.65% of the file, gaps account for 61 B, and the excess is 123,768 B.

For symbol attribution, both tags were rebuilt on a Ryzen 9 5950X under WSL2 (Pengwin 13, Linux 6.18.58.1), with `TONARI_AMD64_BASELINE=generic tools/build-release.sh`, the pinned nightly-2026-11-20, and a separate native PGO training run for each tag. A final-link map was collected with the wrapper in `tools/ci/release-size-build.sh` and analyzed with `tools/ci/release-size.py capture` and `compare`. These builds measured 2,787,320 → 2,823,672 B. The largest increases by linked symbol group were `tonari::expansion` (+26,478 B), Rust `alloc` (+22,337 B) and `tonari::parser` (+21,561 B). `tonari::word` shrank by 69,389 B. Inlined code is charged to the surviving caller. The published packages have no symbol table, so the section totals above are the exact release comparison.

### Linux allocator trials

The v0.2.4 map contains a 2,401 B `ShellHeap::dealloc` and a 2,398 B `__rust_dealloc`. We tried adding `#[inline(never)]` to `ShellHeap::dealloc` and `realloc` in `src/allocator.rs`. Reusing the baseline PGO profile produced a 2,755,800 B executable, but LLVM discarded counters for four functions, including `__rust_realloc`. Training the trial from scratch produced 2,757,592 B (−66,080 B) with 2,521,560 B of machine code (−66,213 B). The code for releasing the final reference to an `Rc<[Part]>` shrank from 15,700 to 3,430 B, and the generated destructor for `Command` from 13,688 to 4,516 B. Both binaries passed the static PIE and shared-dependency checks.

A second trial started from v0.2.4 and moved just the two `GlobalDlmalloc.dealloc` calls inside `ShellHeap::dealloc` to one `#[inline(never)]` helper accepting the pointer and its computed layout. The cache-hit path stayed inline. With its own PGO training this build measured 2,775,128 B, saving 48,544 B of file and 48,919 B of machine code. It passed the same ELF checks. All three builds and GNU Bash 5.2.37 produced the expected lengths after creating, appending, truncating in a subshell and unsetting strings around 16 B, 512 B and 256 KiB.

| Workload, median ms | v0.2.4 rebuild | Shared dealloc/realloc | Shared fallback only | Bash |
|---|---:|---:|---:|---:|
| Strip directory and extension from 2,000 paths | 2.524 | 2.620 | 2.503 | 8.749 |
| Call a function with a local 4,000 times | 3.382 | 3.347 | 3.308 | 15.615 |
| Define 2,000 functions | 1.217 | 1.199 | 1.197 | 3.701 |
| Replace digit runs in 500 array elements, 20 passes | 3.007 | 2.982 | 2.999 | 51.943 |
| Format 1,024 printf lines | 1.709 | 1.733 | 1.707 | 4.983 |

For the table, the four executables rotated on logical CPU 4 for 41 samples after five warmups. The script driver checks output, stderr and exit status. Replay each pair with `taskset -c 4 python3 tools/bench_scripts.py TRIAL --previous BASE --bash /bin/bash --timing started --runs 41 --case strings --case functions --case function-definitions --case review-array-extglob --case printf-formats`. The first 21-sample run of the path workload also showed a cost for sharing the entire deallocation path (2.499 → 2.620 ms).

| PTY action, median / p95 ms | v0.2.4 rebuild | Shared fallback only | Samples per binary |
|---|---:|---:|---:|
| First prompt, empty rc plus prompt marker | 0.737 / 0.870 | 0.715 / 0.825 | 151 |
| Append to a 64 KiB line | 0.078 / 0.131 | 0.078 / 0.109 | 15 |
| Insert near the start of that line | 0.242 / 0.293 | 0.240 / 0.293 | 15 |
| Tab among 10,000 fixed words, unique match | 0.218 / 0.290 | 0.223 / 0.282 | 61 |
| Tab among 10,000 dynamically expanded words, unique match | 0.741 / 0.869 | 0.653 / 0.775 | 61 |
| First visible hint for the oldest of 32,000 history entries | 0.243 / 0.314 | 0.227 / 0.313 | 61 |
| Ctrl-L redraw after refining the oldest match | 0.159 / 0.175 | 0.162 / 0.184 | 61 |

Use `tools/bench_login.py --rcfile /dev/null`, `tools/bench_editing.py --case append --case 'insert near head'`, `tools/bench_completion.py --word-list` and `tools/bench_history.py --local-hints --entries 32000` with the same CPU affinity and the sample counts above. In the first, shorter runs, the baseline and fallback measured 0.729 / 0.746 ms to the first prompt (31 each), 0.219 / 0.229 ms for fixed-word unique completion and 0.106 / 0.162 ms for that redraw (15 each). The repeat reversed the prompt difference and narrowed the other two.

公式 amd64 版では機械語がファイルの約92%を占める。メモリ解放と再確保の全体を共通化すると 66,080 B 縮んだが、パスの文字列処理が2回とも遅くなった。小ブロックのキャッシュを残し、下位アロケータに返す2か所だけを共通化する試作は 48,544 B 縮み、同じ文字列処理も 2.524 → 2.503 ms だった。固定語補完の中央値は 0.218 → 0.223 ms。維持目安までなお 75,128 B あり、両案とも調査用の試作に留めた。

#### 2026-12-06 follow-up · Checking the small completion difference

The 5 µs increase for a unique fixed-word completion in the 61-sample run did not repeat. On the same Ryzen/WSL2 host and binaries, the original `--word-list` workload ran 121 samples per binary on each of two logical CPUs. The candidate ran first on CPU 16, the baseline first on CPU 4, and the order alternated within each run. A second fixture compared the same baseline under two names with the candidate in all six orders. Every sample started a fresh shell. It timed Tab through the visible suffix, then pressed Enter and checked the argument count and value. A separate input queued `@` after Tab and checked both arguments.

| Fixed-word unique completion, baseline → trial (median µs) | CPU 4 | CPU 16 |
|---|---:|---:|
| Original workload, Tab and queued key (121 per binary) | 220 → 211 | 222 → 221 |
| Tab to visible suffix (180 per binary) | 217.5 → 214.2 | 216.9 → 211.0 |
| Tab and queued key, argv checked on Enter (180 per binary) | 222.3 → 218.0 | 219.5 → 215.5 |

The second copy of the baseline took 219.1 and 216.1 µs for the visible suffix on CPU 4 and 16. [Trial patch, PTY driver and samples](native-2026-12-04-memory/amd64-size-024-pty.zip)

With 32,000 history entries, the first hint for the oldest match took 248 → 229 µs on CPU 4 and 246 → 229 µs on CPU 16 (120 samples each). One earlier CPU 4 run showed 139 → 165 µs for refining the newest match. In the 120-sample controls, that refinement took 158 / 163 / 163 µs on CPU 4 and 163 / 163 / 165 µs on CPU 16 (baseline / identical baseline / trial). These results support the 48,544 B reduction for the tested binaries on this host.

同じ実行ファイルを2つの名前で対照に加え、論理 CPU 4 と 16 で順序を入れ替えて再測定した。Tab の先のキー入力まで測る元の試験でも、Tab 単独で表示を待って Enter の引数まで照合した試験でも、前回の 5 µs の遅れは再現しなかった。履歴の最新候補を絞り込む時間は計測間でばらついた。48,544 B 削減した試作について、このホストで調べた範囲では一貫した応答時間の悪化は見られなかった。

**2026-12-06 implementation decision.** The Linux amd64 build now shares the dlmalloc fallback. The cache still takes a freed small block directly. Other musl architectures inline the wrapper at its two call sites. The full deallocation and resize trial remains rejected after its repeated slowdown in path processing.

**2026-12-06 採用判断。** Linux amd64 では dlmalloc に返す処理だけを共通化した。小ブロックをキャッシュに戻す経路は従来どおりで、他の musl ターゲットではラッパーを呼び出し元にインライン化する。解放・再確保の全体を共通化した案はパス処理で遅れが再現したため見送った。

Rebuilding the allocator-only trial with its saved profile reproduced the amd64 executable byte for byte (`e7886ff5…`). Fresh native training produced a 2,771,768 B executable with 2,535,474 B of machine code. The allocator-only change produced identical 2,768,984 B static PIEs in same-toolchain arm64 cross-builds (`57462fdb…`).

<a id="amd64-first-tab"></a>

#### 2026-12-06 · Shipping build and first fixed-word Tab / 配布ビルドと固定語の初回 Tab

On the same Ryzen 9 5950X and generic musl release configuration, a second independently trained v0.2.4 binary measured 2,824,248 B, including 2,588,341 B of machine code. With both the allocator and completion changes (`62038ed`), it measured **2,776,088 B**, including **2,539,789 B** of machine code. This saves **48,160 B** of file and **48,552 B** of machine code and leaves the file 76,088 B above the maintenance guideline. The Debian package contained the same static PIE (SHA-256 `5eaf3247…`). Linux arm64 cross-builds measured 2,768,984 → 2,769,368 B (+384 B, all machine code).

Independent PGO training exposed a fixed-word Tab cost that the original prototype had missed. With 180 samples per executable, median Tab to the visible suffix rose from 212.8 to 219.3 µs on CPU 4 and from 214.5 to 221.4 µs on CPU 16. The final version searches for the first possible prefix once, skips the field if that hit is inside a word, then uses the usual field iterator and sort order. An earlier version checked every occurrence of the prefix, which slowed lists with repeated substrings in many paths. Another rewound to a field start, which slowed a single long field. The following PTY comparisons check the arguments on Enter after every measurement.

| First Tab, median µs | v0.2.4 | Final |
|---|---:|---:|
| One match in 10,000 words, preview | 234.0 | 118.7 |
| One match, Tab followed immediately by `@` | 259.8 | 149.2 |
| All 10,000 match, preview | 725.5 | 735.3 |
| All match, Tab followed immediately by `@` | 311.8 | 297.9 |
| Three interior occurrences in each of 16,000 paths, preview | 250.1 | 251.3 |
| Same paths, queued key | 279.6 | 280.4 |
| Interior hit near the end of an 800 kB field, preview | 165.4 | 157.8 |

These rows used logical CPU 14 and 61 fresh PTYs per binary after three warmups, rotating the baseline, allocator-only build and final build in shuffled order. Replay from the repository root with `PYTHONPATH=tools taskset -c 14 python3 first_tab.py 61 BASE ALLOCATOR_ONLY FINAL`. On CPUs 4 and 16 the final build also shortened the unique-match preview and both broad previews. The independent reviewer also checked the 16,000-path case after the draft had settled. [Driver and samples for the table](native-2026-12-04-memory/amd64-size-024-pty.zip)

| Operation, median ms on CPU 12 | v0.2.4 | Final | Bash 5.2.37 |
|---|---:|---:|---:|
| First prompt, empty rc (101 samples) | 0.773 | 0.762 | 1.345 |
| Append to a 64 KiB line (21) | 0.097 | 0.093 | 0.637 |
| Insert near the start of the line (21) | 0.271 | 0.256 | 2.410 |
| First visible oldest hint in 32,000 history entries (61) | 0.253 | 0.240 | — |
| Refine the newest hint (61) | 0.169 | 0.166 | — |
| Strip directory and extension from 2,000 paths (41) | 2.868 | 2.843 | 9.937 |
| Call a function with a local 4,000 times (41) | 3.770 | 3.720 | 17.297 |

A second CPU 4 run with 81 PTYs per binary measured 210.2 → 129.0 µs for a unique preview, 689.4 → 665.2 µs for the broad preview and 232.9 → 229.4 µs for 16,000 paths with interior hits. In the matching CPU 4 suite the first prompt measured 0.738 → 0.748 ms and append measured 0.079 → 0.079 ms. The archive includes the interleaved driver commands and p95 results. On CPU 12, the newest-hint redraw measured 0.162 → 0.167 ms (p95 0.175 → 0.197 ms); repeated runs with the same two binaries under duplicate names showed variation between copies. The startup run uses an empty rc. The shell tests used Ubuntu 24.04 amd64, and the packaged executable passed the string allocation boundary witness.

再学習した v0.2.4 と最終版を比べると、実行ファイルは 48,160 B、機械語は 48,552 B 縮んだ。アロケータだけ変えた版で再現した固定語補完の遅れは、初回 Tab で一致し得る位置まで一度だけ進むことで解消した。単語の途中に同じ綴りが何度も現れる場合と、非常に長い語の末尾付近に現れる場合も端末で測り、Enter の引数を照合した。全件一致の一覧表示や履歴の再描画には数 µs の揺れが残る。上の値は圧縮前の配布サイズと、同じ実機・同じ入力で交互に測った中央値。

<a id="local-main-audit-review"></a>

## 2026-12-07 · Review of the local main audit / ローカル main の監査修正の再測定

Native Apple M1, local release builds, five interleaved samples after one warmup, randomized shell order, `LC_ALL=C`, `PATH=/usr/bin:/bin`. Timing includes launch. Every sample checked stdout, stderr and status. The target was the Claude sweep. The first integrated candidate was `6bf5f65`. The rows below compare its implementation with the reviewed fixes.

| Workload | Target | First candidate | Reviewed | GNU Bash 5.3.20 |
|---|---:|---:|---:|---:|
| Literal argument `case`, 200 / 400 / 800 brace groups, ms | 8.28 / 5.02 / 4.98 | 11.68 / 21.65 / 66.04 | 5.77 / 5.48 / 4.80 | 11.96 / 11.45 / 12.13 |
| 12 launches, 256 / 512 / 1,024 changing prefix assignments and inherited names, ms | 26.72 / 29.99 / 37.78 | 29.87 / 54.20 / 133.41 | 24.47 / 29.70 / 36.29 | 44.49 / 61.21 / 108.61 |
| 1,024 identical prefixes, ms | 36.15 | 44.31 | 36.88 | 108.45 |

For the parser, run the generated string with each shell's `-c`. In Python, `'printf "<%s>\\n" "${ : case; ' + '{ :; }; ' * n + 'printf ok; }"; printf "after\\n"'` prints two lines, `<ok>` and `after`. Moving `: case` to the end reduced the first candidate's 800-group time to 5.13 ms. Only a command-position `case` needs the parser's case-clause lookahead.

For environment construction, inherit N disjoint names `ZBASE0000` onward with 80-byte values and first run `/usr/bin/true` to warm the base environment. Repeat `P0000=$i P0001=a … /usr/bin/true` twelve times with N prefixes, incrementing `i`. Each inherited entry now looks up its name in the sorted overrides. Omitting the warmup command gave 34.47 / 33.59 ms for first candidate / reviewed at N=1,024.

A separate five-run interleaved replay with 200 live `/bin/sleep 90` jobs and 200 iterations of `true & wait -n` took 339 / 294 / 310 ms for target / reviewed / Bash. The test checks that all 200 jobs started and kills and waits for the sleepers at the end. Exporting 5,000 variables (`export V$i=x`) and running `/usr/bin/true` 200 times took 720 / 602 / 837 ms. The previous wildcard-reaping timings below predate the ownership fix. The reviewed release preserves the earlier pipe stage's status in the lastpipe witness. [Witnesses](compatibility.md#local-main-audit-review)

引数として渡した `case` で後続の全グループを再解析していた。コマンド位置を確認すると 800 組で 66.04 ms から 4.80 ms に短縮した。外部コマンドの一時環境を作るときは、重複を整理した変数名から二分探索する。1,024 個を差し替える 12 回の起動で 133.41 ms から 36.29 ms になった。ジョブの終了は所有する PID だけを回収しても、200 回の待機ではマージ先より速かった。

<a id="audit-2026-12-07"></a>

## 2026-12-07 · Whole-shell audit hot-path and memory improvements / 全般監査での高速化とメモリ削減

Native macOS arm64 interleaved release medians (host toolchain `cargo build --release`, comparing `b1fc6c6` before vs `f25aa54` after and GNU Bash 5.3.20; 7 runs for parser/expansion/locale cases and 5 runs for process/job cases). The distribution PGO binary built via `tools/build-release.sh` measured 2,082,976 B (417,024 B below the 2,500,000 B macOS hard release limit).

| Workload | GNU Bash 5.3.20 | Tonari before (`b1fc6c6`) | Tonari after (`f25aa54`) | After / before | After / Bash |
|---|---:|---:|---:|---:|---:|
| `extglob` replace `*[b]@(a)` (`N=800`) | 7.71 ms | 804.60 ms | 4.57 ms | 0.006x | 0.59x |
| `$(...)` with `if :; then case ...; fi` (`N=900`) | 24.71 ms | 263.76 ms | 16.35 ms | 0.062x | 0.66x |
| `globasciiranges` off, invalid `LC_COLLATE` (20,000 loops) | 28.27 ms | 91.04 ms | 7.89 ms | 0.087x | 0.28x |
| `globasciiranges` off, `en_US.UTF-8` (20,000 loops) | 27.53 ms | 9.00 ms | 7.68 ms | 0.85x | 0.28x |
| 200 live background jobs + 200 `wait -n` | 246.71 ms | 350.28 ms | 225.21 ms | 0.64x | 0.91x |
| 5,000 exported vars × 200 `/usr/bin/true` spawns | 675.63 ms | 587.07 ms | 476.89 ms | 0.81x | 0.71x |
| 200 KiB exported var × 200 `/usr/bin/true` spawns | 397.28 ms | 258.10 ms | 258.39 ms | 1.00x | 0.65x |
| 400 exported vars × 200 `FOO=$i /usr/bin/true` | 396.70 ms | 221.50 ms | 220.64 ms | 1.00x | 0.56x |

**Retained RSS (`word::replace` shrinking 50×2.1 MB strings to empty)**: `b1fc6c6` measured 111,345,664 B max RSS; `f25aa54` measured 9,797,632 B max RSS (−91.2%).

macOS arm64 の同一実機・リリース条件で `b1fc6c6`（修正前）、`f25aa54`（修正後）、GNU Bash 5.3.20 を交互実行した中央値。`tools/build-release.sh` で生成した配布用 macOS arm64 バイナリは 2,082,976 B（ハード上限 2,500,000 B 以下）。巨大文字列を空文字列に置換して配列に 50 回蓄積する試験では最大常駐メモリが 111.3 MB から 9.8 MB に減少した。

<a id="audit-sweep-2026-12"></a>

## 2026-12-06 · Audit sweep: job scans, multi-line parsing and pattern cuts / 総点検: ジョブ走査・複数行解析・パターン切り出し

Apple M1, macOS 27.2.1, GNU Bash 5.3.20. Before is `b1fc6c6`, after is branch `audit/sweep-2026-12`. Both are local `cargo build --release` binaries without distribution PGO, so compare the columns with each other rather than with the release tables above. Each row is the median of five runs. The order alternated: before, after, Bash, then the reverse. Child shells used `PATH=/usr/bin:/bin` and a temporary HOME. "same" means equal stdout and exit status in all three shells. Peak RSS came from one extra run per shell (`RUSAGE_CHILDREN`). The PTY row types `zq`, then times Tab until `zqunique` appears. The completion runs among 20,001 executables in the only PATH directory. Two warm-up rounds are discarded.

```
python3 tools/bench_audit_sweep.py BEFORE AFTER /opt/homebrew/bin/bash --runs 5
```

| Workload, median ms | Before | After | Bash | Output |
|---|---:|---:|---:|---|
| 1,000 background `sleep`, then 200 × `/usr/bin/true` | 5,550.3 | 729.2 | 844.1 | same |
| 1,000 background `sleep`, then 200 × `x=$(/usr/bin/true)` | 5,677.1 | 727.6 | 862.0 | same |
| 1,000 background `sleep`, then 200 × `true & wait $!` | 7,016.2 | 666.3 | 682.5 | same |
| `cat 400k-lines \| { trap : USR1; while read -r l; … }` | 1,764.8 | 1,284.3 | 2,039.6 | same |
| `while read -r l; … done < <(cat 400k-lines)` | 1,624.3 | 1,156.6 | 2,245.4 | same |
| 400,000 × `X=1 :` | 177.8 | 164.3 | 1,104.0 | same |
| `printf "%10000000s\n" a b c d e f g h` (peak RSS) | 22.5 (78 MiB) | 22.7 (11 MiB) | 95.6 (6 MiB) | same |
| `[[ $s == @(a*)@(a*) ]]`, 8,000 bytes (peak RSS) | 410.2 (250 MiB) | 4.4 (4 MiB) | 32.1 (7 MiB) | same |
| `${s%%?い}` on 80,000 characters | 537.5 | 4.3 | 2,127.6 | same |
| `-c` with 2,000 backslash-continued `printf` words | 251.4 | 4.8 | 11.5 | same |
| `-c` with a 2,000-line continued `[[ … ]]` | 447.3 | 4.9 | 11.5 | same |
| Piped script, 2,000-line `a=( … )` | 432.0 | 13.1 | 19.4 | same |
| Piped script, 2,000-line `( … )` | 631.6 | 15.4 | 22.2 | same |
| PTY: Tab to a unique command among 20,001 | 36.233 | 0.618 | 49.130 | — |

The job rows include the cost of starting 1,000 background processes. Before the change, each foreground wait polled every job with `waitpid`. Now it first asks the kernel once, with `waitid(…, WNOWAIT)`, whether any child changed state. In separate runs of the loop alone, 200 × `/usr/bin/true` took 2.865 s → 0.210 s (Bash 0.353 s). 200 × `true & wait $!` took 4.424 s → 0.137 s (Bash 0.171 s).

Separate measurements, not covered by the script:

| Workload | Before | After | Bash |
|---|---:|---:|---:|
| Inline hint after typing `cmd`, 20,000 PATH entries, ms | 8.93 | 0.85 | — |
| Inline hint after typing `cmd`, 10,000 PATH entries, ms | 4.74 | 0.61 | — |
| Tab to a unique command among 80,000, ms | 44.9 | 0.075 | 67.5 |
| Backspace after a paste, 800,000-line history, ms per key | 2.71 | 0.14 | — |
| `[[ $s == @(a*)@(a*) ]]`, 8,000 bytes, s | 0.42 | 0.01 | 0.04 |

The local release executable grew from 2,958,816 to 2,958,848 bytes. `__text` grew from 2,638,908 to 2,650,428 bytes (+11,520), mostly from the per-atom extglob ending sets and the new multi-line parse check. The distribution build with PGO was not rebuilt for this sweep.

ジョブが1,000個ある状態での外部コマンド・コマンド置換・`wait` は約8〜10倍速くなり、Bash より速い。複数行のスクリプト解析、extglob の連続グループ、非ASCII文字列の固定幅削除は二次的な処理をなくし、Bash より速くなった。どの行も3つのシェルで標準出力と終了値が一致した。サイズ欄はPGOなしのローカルビルドで、配布ビルドとは別条件。

### 2026-12-07 review replay / レビュー再計測

On the Apple M1 with GNU Bash 5.3.20, the revised driver checks every timed sample's status, stdout and stderr. Its Tab witness waits for the accepted trailing space and verifies that Enter passes one argument containing a space to the selected executable. RSS is now collected for the measured process in each sample. Before is `116a7c2`, a documentation and QA tooling update to the original runtime. Both Tonari binaries use `cargo build --release`.

| Workload, median of 3 | Before | Revised | Bash |
|---|---:|---:|---:|
| Eight 10 MB printf fields, ms / MiB peak | 41.4 / 78 | 38.0 / 11 | 147.3 / 6 |
| Two extglob groups, 8,000 bytes, ms / MiB peak | 438.1 / 250 | 5.1 / 4 | 35.1 / 7 |
| Tab to accepted command, 20,001 names, ms | 14.011 | 0.108 | 13.414 |

Replay with `python3 tools/bench_audit_sweep.py BEFORE AFTER BASH --runs 3 --only printf-wide-fields extglob-groups-8000 tab-unique-command-20000`. 両版と Bash で全サンプルの出力と終了状態を照合した。Tab は薄い候補の出現後も確定時の空白まで待ち、Enter 後の引数を確認した。RSS は同じ実行の中央値。

<a id="size-024"></a>

## 2026-12-05 · Distribution size after the resident-memory changes / 常駐量改善後の配布サイズ

<a id="published-size-024"></a>

**2026-12-06 · Published executables / 公開バイナリの差分**. Extract the regular `libexec/tonari/bash` file from each macOS archive and `usr/libexec/tonari/bash` from each Debian package. Compare the file length and the Mach-O `__TEXT,__text` or ELF `.text` section length in decimal bytes. [v0.2.3 packages](https://github.com/sanohiro/tonari-shell/releases/tag/v0.2.3) · [v0.2.4 packages](https://github.com/sanohiro/tonari-shell/releases/tag/v0.2.4)

| Published target | v0.2.3 file, B | v0.2.4 file, B | Whole-file change, B | Code change, B | Other bytes, net change |
|---|---:|---:|---:|---:|---:|
| macOS arm64 | 2,098,704 | 2,049,920 | −48,784 | −48,396 | −388 |
| Linux amd64 | 2,795,128 | 2,823,768 | +28,640 | +29,195 | −555 |
| Linux arm64 | 2,725,184 | 2,768,984 | +43,800 | +44,752 | −952 |

The release-to-release changes include the earlier memory work. In a separate native amd64 build comparing just the final size pass with `0c4d955`, the executable shrank 1,472 B. 計測条件を揃えて最後のサイズ施策だけを比較すると、Linux amd64 でも 1,472 B 減った。公開版同士で増えたのは機械語の部分で、他の領域の合計は両 Linux 版とも減少した。[Native comparison / 実機比較](https://github.com/sanohiro/tonari-shell/actions/runs/47532014745)

<a id="published-size-gap"></a>

**2026-12-06 · Linux and Mac size history / Linux と Mac のサイズ差の推移**

Each row uses the uncompressed executable from the three packages for the same tag. The downloads matched the tag's `SHA256SUMS`. The two rightmost columns subtract macOS arm64, in decimal bytes. [Published packages / 公開パッケージ](https://github.com/sanohiro/tonari-shell/releases)

| Tag | macOS arm64, B | Linux amd64, B | Linux arm64, B | amd64 − Mac, B | arm64 − Mac, B |
|---|---:|---:|---:|---:|---:|
| v0.1.0 | 2,064,992 | 2,762,424 | 2,630,784 | 697,432 | 565,792 |
| v0.2.0 | 2,114,672 | 2,808,184 | 2,697,256 | 693,512 | 582,584 |
| v0.2.1 | 2,131,280 | 2,860,312 | 2,803,896 | 729,032 | 672,616 |
| v0.2.2 | 2,032,144 | 2,752,888 | 2,677,920 | 720,744 | 645,776 |
| v0.2.3 | 2,098,704 | 2,795,128 | 2,725,184 | 696,424 | 626,480 |
| v0.2.4 | 2,049,920 | 2,823,768 | 2,768,984 | 773,848 | 719,064 |

Before the first public tag, native CI measured an amd64–Mac gap of 509,160 B at `49cab9a` on November 26, and 662,696 B after the calendar and history changes at `3c9cdcb`. To isolate the calendar change, we rebuilt `05aeade` and its immediate child `52d1554` with the historical nightly (2026-11-20) and release settings. On M1, `tools/build-release.sh` produced 1,566,176 B at both commits. Cross-building x86-64-v3 static musl on that M1 produced 2,089,624 → 2,227,000 B (+137,376 B), including +119,360 B in `.rodata`. In the two Linux executables, `LC_ALL=de_DE.UTF-8 TZ=UTC` with `printf '%(%A %B)T\n' 0` produced `Thursday January` and `Donnerstag Januar`. Darwin obtains these names from the OS. The earlier arm64 Linux guest trial independently measured +131,072 B for compact regional data. [Native CI at 49cab9a](https://github.com/sanohiro/tonari-shell/actions/runs/45740024248) · [Native CI at 3c9cdcb](https://github.com/sanohiro/tonari-shell/actions/runs/45752854550) · [Calendar measurements](#calendar-and-expansion)

For v0.2.0 → v0.2.1, machine code grew by 110,272 B in the published Linux arm64 packages and 17,812 B on Mac. The initial M1 cross-builds used `-Zbuild-std-features=optimize_for_size` and measured +110,432 B on Linux arm64, including +31,860 B in `execute` and +26,348 B in `session`.

On 2026-12-07 we repeated the arm64 linker-map builds with the empty `-Zbuild-std-features=` setting shipped by both tags. Their whole-file and `.text` sizes matched the corresponding packages. The maps attributed 32,912 B of the 110,272 B increase to `execute` and 26,640 B to `session`. Module counts describe the mapped rebuilds. For v0.2.3 → v0.2.4 both tags used `optimize_for_size`. The arm64 maps reproduced the published +44,752 B code delta, with +16,344 B in `session`, +15,580 B in `parser` and +10,324 B in `expansion`. On Mac, the outliner comparison below holds source fixed.

At `0c4d955` the M1 cross-build of generic amd64 measured 2,627,000 B and the native M1 build measured 2,164,880 B, a gap of 462,120 B. The native Linux benchmark built amd64 at 2,835,992 B. Repeating the cross-build with the native profile trained at `0c4d955` gave 2,626,232 B for generic amd64 and 2,627,960 B for x86-64-v3. Those two controls account for only a small part of the cross/native difference. Use the packaged executable to assess headroom. [Development measurements](#resident-followup) · [Native Linux run](https://github.com/sanohiro/tonari-shell/actions/runs/47532014745)

v0.2.4 の Linux 上限 3,000,000 B までの余裕は amd64 が 176,232 B、arm64 が 231,016 B。amd64 は維持目安 2,700,000 B を 123,768 B 上回る。`python3 tests/compat/test_release_size.py` で上下 1 B と境界値を検証した。両アーキテクチャの配布実行ファイルの**コピー**にゼロを追加して 3,000,001 B にし、それぞれ対応する Linux コンテナで `tools/packaging/package.sh` に渡すと、どちらも 1 B 超過を報告して終了し、deb は作られなかった。

Apple M1, macOS 27.2.1, nightly-2026-11-20, independent native distribution PGO per build. The baseline was `0c4d955`. The two finalists share the Darwin deallocation and reallocation functions across callers and compact the portable collation symbols and fixed builtin flags. Their only difference is the macOS machine outliner. The previous setting is `always` at benefit threshold 384, the selected setting is `conservative-pgo` at 64. Neither changes Linux compiler flags. The release runtime is `6abb083`. [Measurements and replay inputs](native-2026-12-04-memory/size-024.zip)

| M1 workload, median unless indicated | Baseline | Previous outliner, new source | Selected |
|---|---:|---:|---:|
| Whole signed executable, B | 2,164,880 | 2,131,840 | 2,066,432 |
| Loaded login to prompt, ms (41 per build) | 33.607 | 33.807 | 33.661 |
| Loaded login physical footprint, KiB | 8,096 | 8,288 | 8,080 |
| First Tab, ms | 0.146 | 0.139 | 0.144 |
| Single key to glyph and caret, ms (51) | 0.042 | 0.040 | 0.039 |
| Mid-line insert to glyph and caret, ms (51) | 0.134 | 0.129 | 0.138 |
| 500 joins of 500 associative values, ms (11) | 3.809 | 3.439 | 3.538 |
| 4,000 function calls with locals, ms (11) | 7.235 | 6.880 | 7.085 |
| Eight expansions of 4,096 UTF-8 filenames, ms (31) | 18.025 | 17.716 | 18.187 |
| Footprint after 256 load/clear cycles in one login PID, KiB (one process each) | 9,552 | 9,728 | 9,472 |

The 41-login comparison also included a second baseline build (32.998 ms). Interquartile ranges were 32.315–35.162 ms for the baseline and 32.552–36.799 ms for the selected release. Every PTY loaded 437 functions and 165 definitions, then verified the completed argument on Enter. The selected executable saved 98,448 whole-file bytes and 98,104 machine-code bytes. It remained 66,432 B above the macOS maintenance guideline.

The full prototype reached 1,966,400 B. A captured printf trial that deferred to a child after expanding its operands doubled a diagnostic and slowed 100 captures of `printf 'label%n' count` from 5.43 to 111.55 ms in the same trial. The alias hash table changed completion order; sorted path vectors shifted 3,275,520 records in a 2,560-row history. Clearing a 16,384-entry command hash retained about twice the baseline footprint increase. Keep the ordered tables and original capture path. The redirected-count regression now checks files, duplicated descriptors and a literal percent against GNU Bash 5.3.20.

同じソースでコンパイラ設定を比較し、以前の設定からさらに65,408 B縮小する設定を採用した。起動・補完は実際のログインから画面表示、Enterで渡った引数まで確認した。サイズを最小にした試作では `printf` の副作用、エイリアス候補の順序、履歴候補の速度、表を空にした後の常駐量が悪化した。これらを維持するため、2,000,000 Bの維持目安との差を残した。上の数値はMac実機の配布ビルドで、ホステッドランナーや圧縮済みアーカイブのサイズとは計測条件が異なる。

<a id="resident-followup"></a>

## 2026-12-05 · Completion file buffers, rolling arrays and child environments / 補完・連想配列・子環境

Previous source `d209002` (runtime `5490799`), selected runtime `d32b4f2` (same Git tree as independently reviewed `d718fdf`). Apple M1, macOS 27.2.1, GNU Bash 5.3.20 and Homebrew bash-completion 2.18.0. Both Mac binaries used independent distribution PGO training. The loaded login interquartile ranges were 31.23–32.30 ms before and 30.87–32.33 ms after. The 21 interleaved loaded logins per shell verified 437 functions, 165 completion registrations and the argument from Tab/Enter. Physical footprint includes direct mappings. Each of the three operation orders ran in a separate login PID for 256 cycles per shell. The eight-pass array result is the median from three sessions. Linux used a Docker arm64 VM on the M1 with Bash 5.2; AMD64 emulation supplied functional checks only.

| Workload | Previous | Selected | Bash |
|---|---:|---:|---:|
| Loaded login footprint, KiB | 9,600 | 8,112 | 8,784 |
| Loaded login RSS, KiB | 12,000 | 10,560 | 14,496 |
| Loaded login, ms | 31.77 | 31.82 | 56.16 |
| Tab first, ms | 0.132 | 0.136 | 2.444 |
| Tab repeat, ms | 0.138 | 0.144 | 2.680 |
| Tab changed, ms | 0.146 | 0.142 | 2.513 |
| Full clear after 256 cycles, KiB | 10,992 | 8,768 | 9,184 |
| Array first, then full clear after 256 cycles, KiB | 12,096 | 9,504 | 9,120 |
| Partial function clear after 256 cycles, KiB | 10,528 | 8,608 | 9,408 |
| Array created and unset after full clears after 256 cycles, KiB | 11,872 | 9,552 | 9,472 |
| 8,192 rolling keys after eight passes, Mac footprint KiB | 4,176 | 2,912 | 2,608 |
| Same rolling keys, Linux arm64 PSS KiB | 4,456 | 3,940 | 3,204 |

The following running-shell times exclude array or environment setup. Each operation verified its output. For joins and separate arguments the before/after comparison used nine interleaved samples. Five additional rounds provided the Bash reference. The child workload sets 24,000 private names. Its native child checks every exported record, checks that the private name is absent and prints a dot. All 25 dots must arrive (one warmup and 24 timed launches). Parent CPU comes from the first line of `times`.

| Running-shell workload | Previous | Selected | Bash |
|---|---:|---:|---:|
| 1,024 short values, ASCII IFS / join, µs/operation | 8.65 | 6.52 | 75.15 |
| 2,048 short values, Japanese IFS / join, µs/operation | 38.65 | 16.57 | 218.81 |
| 1,024 short values, empty IFS / join, µs/operation | 8.33 | 5.14 | 66.45 |
| 1,024 mixed-width values, emoji IFS / join, µs/operation | 13.24 | 15.53 | 159.60 |
| 2,048 16-byte values, em dash IFS / join, µs/operation | 25.88 | 30.38 | 451.58 |
| 1,024 separate arguments in set --, µs/operation | 18.79 | 20.31 | 377.36 |
| 4 exports, padding 16 B, local, parent CPU ms / 24 children | 7 | 4 | 10 |
| 900 exports, padding 1024 B, plain, parent CPU ms / 24 children | 36 | 32 | 13 |
| 900 exports, padding 1024 B, local, parent CPU ms / 24 children | 40 | 33 | 14 |

The separate first-child control (eleven samples, no warmup) took 7.24 → 7.46 ms with 900 long names. Bash took 20.04 ms. With four short names and the same 24,000 private bindings it took 3.13 → 3.43 ms (Bash 3.52 ms). For 96 launches of `/usr/bin/true` with a local change before each one, parent CPU fell from 24 to 15 ms and wall time from 134.83 to 117.46 ms. For 20,000 calls of a plain three-local function, a 29-round control gave 14.82 and 15.16 ms on two baseline builds, and 14.94 ms on the selected build. One real 351 KiB completion file sourced twenty times took 72.19 → 75.70 ms; the additional cost was 0.18 ms per source. Twenty dense 150 KiB evals took 37.56 → 36.69 ms after narrowing the parser scope.

At 1,024 names with 1,024 bytes of padding, macOS `ARG_MAX=1048576` rejected the initial exec with status 126 for both implementations in every round. Claude’s reported 2.2 ms per child measured rejected launches at that size. The successful 900-name row still shows a parent CPU gap. Large environments remain above the existing 256 KiB snapshot budget. Sorting an oversized sparse name index once saved about 5 ms per 24 checked children in a seven-round prototype without increasing that budget.

| Distribution executable, decimal bytes | Previous file | Selected file | Previous code | Selected code |
|---|---:|---:|---:|---:|
| macOS-arm64 | 2,131,808 | 2,164,880 | 1,929,808 | 1,959,896 |
| Linux-x86_64 | 2,622,232 | 2,627,000 | 2,385,941 | 2,390,721 |
| Linux-arm64 | 2,766,400 | 2,771,040 | 2,540,528 | 2,545,168 |

The Mac file remains above the 2,000,000 B maintenance guideline. The growth includes the scoped VM allocator, environment membership index and UTF-8 join paths. Both Linux candidates were cross-built static PIEs with no interpreter or shared dependencies. The x86-64 cross-build reused a native profile. Linux x86-64 native PSS and timing remain unmeasured.

The full-width inline copy prototype slowed ASCII and Japanese joins. Claude’s A and D prototypes respectively slowed repeated large key listing and ordinary function calls. The selected code keeps the existing key enumeration and PGO training workload. File lookahead scopes page-backed scratch to parsing. Dense `eval`, comments and short substitutions were checked separately. Compare the native runs, units and ranges in the [raw observations and reproduction scripts](native-2026-12-04-memory/resident-followup-evidence.zip).

<a id="wave3-resident"></a>

## 2026-12-05 · Wave 3 resident memory in a login shell / ログインシェルの常駐量

Baseline runtime `9f6aa2f` on `ee2bf62`, selected runtime `5490799`. Apple M1, macOS 27.2.1, GNU Bash 5.3.20 and bash-completion 2.18.0. Each Mac build used its own distribution PGO training. The PTY loaded 437 functions and 165 completion registrations, verified visible completion and checked the actual argument at Enter. Medians cover 31 alternating loaded logins, three separate heap samples, three independent 256-cycle sessions, seven array/environment runs and eleven expansion-throughput runs. The environment row measures the parent's live malloc bytes just before and just after the first child returns. A 256-cycle clear removed every function and completion registration in the isolated profile. The following array was allocated and unset in the same PID.

| M1 workload | Previous | Selected | GNU Bash |
|---|---:|---:|---:|
| Loaded login, physical KiB | 10,704 | 9,616 | 8,800 |
| Loaded login, live malloc bytes | 4,314,000 | 4,313,264 | 4,010,016 |
| Loaded login to first prompt, ms | 31.657 | 31.652 | 55.560 |
| First Tab to visible completion, ms | 0.145 | 0.143 | 2.620 |
| Physical KiB after 256 complete load/clear cycles | 12,800 | 11,184 | 9,360 |
| Physical KiB after the following 50,000-entry array is unset | 15,392 | 12,000 | 9,648 |
| 50,000 short associative entries, physical KiB | 7,936 | 7,168 | 5,824 |
| Create the 50,000 entries, ms | 28.79 | 29.04 | 99.29 |
| First child after 96 exported 4 KiB names and 4,000 private bindings, additional live malloc bytes | 396,352 | 1,312 | 839,184 |
| Join 1,024 values with 2 KiB keys, 240 repeats, ms | 2.111 | 2.131 | 19.049 |
| Expand those values as separate arguments, 240 repeats, ms | 4.165 | 4.828 | 83.356 |

The lexer reserves Darwin virtual pages only after a multiline input of at least 64 KiB passes the 4,096-token reusable-buffer limit with at least 16 KiB still to read. A short brace substitution followed by 72 KiB of unrelated comments previously triggered allocation per substitution in a trial. At 1,024 sites the rejected trial took 1,492 minor faults. The narrowed path stays around the original 468. The physical savings at login largely come from transient lexer pages. The loaded syntax heap is still about 4.31 MB. Repeated large prompt hooks can reuse their token/span pair. The independent PTY found 96 KiB plus 32 KiB after the second and third 1,800-word hook and neither block after the next small turn.

Lowering Darwin's global mapping threshold to 64 KiB doubled 2,000 ordinary 96 KB argument expansions from 16.4 to 32.2 ms. Both 64 and 128 KiB thresholds took over 132 ms for 420 KB arguments against 29.7 ms at baseline. The selected threshold stays at 2 MiB. The single-table associative prototype rehashed long keys on every warm value traversal. For 120 joins at 1,024 entries it took 19.05 ms against 0.98 ms before. The selected version keeps direct value slots and stores values up to 15 UTF-8 bytes inline. Associative joins consume ordered values directly and append a one-byte IFS character without copying a separator slice for each element. The separate-argument workload above still costs about 2.8 µs extra per expansion of 1,024 one-byte values (240 repeats). With 2,048 one-byte values and a Japanese IFS character, 160 joins took 4.624 / 6.005 ms, an extra 8.6 µs per join. Empty and single-byte separators were checked separately. Dense, sparse and mapfile joins retain their existing code. The rolling 8,192-entry key table can still grow during replacement. Darwin still retains more physical pages than Bash after cleanup.

A fixed 16 KiB name-copy cap increased parent CPU for 96 child launches from 15 to 27 ms with 24,000 private bindings and 96 moderately long exported names. The selected budget grows with binding count. On the selected build this case took 128.66 ms wall / 18 ms CPU, against 129.74 ms wall / 18 ms CPU before. With 4,000 private variables and 96 names of 4 KiB it took 221.82 ms wall / 44 ms CPU, against 228.72 ms wall / 48 ms CPU. All children saw the exported sentinel and omitted the private variable. A shared-name alternative raised the 8,192-variable footprint from 4,016 to 4,256 KiB at 15-byte names. Ordinary variable keys keep their existing ownership.

| Executable | Previous bytes | Selected bytes | Previous text bytes | Selected text bytes |
|---|---:|---:|---:|---:|
| macOS arm64 | 2,131,808 | 2,131,808 | 1,927,980 | 1,929,808 |
| Linux x86-64 | 2,619,608 | 2,622,232 | 2,383,325 | 2,385,941 |
| Linux arm64 | 2,750,848 | 2,766,400 | 2,524,976 | 2,540,528 |

Debian 13 arm64 on the M1 Linux VM, Bash 5.2.37, 13 rotations. PSS for 50,000 associative entries was 9,424 / 7,868 / 8,238 KiB in table order. Both Linux executables were cross-built with the distribution flags and checked for static PIE without a dynamic interpreter or shared dependencies. The x86-64 binary passed associative regression cases under translation. Native x86-64 PSS and execution timings remain open. The Mac executable passes the signing check and links only libSystem.

Reproduce startup with `python3 tools/bench_loaded_completion.py BEFORE AFTER BASH --runs 31 --bash-completion /opt/homebrew/share/bash-completion/bash_completion --compat-dir /opt/homebrew/etc/bash_completion.d`. For the long session run `PYTHONPATH=$PWD/tools python3 mixed.py BEFORE AFTER BASH --cycles 256 --runs 3` from the repo with the archived driver. Use `tools/bench_shell_memory.py BEFORE AFTER BASH --only assoc-index --only assoc-list --runs 13` for the Linux comparison. The archive includes the primary-prompt, array, child-environment and discarded-prototype controls. [Measurements and witnesses](native-2026-12-04-memory/wave3-resident-evidence.zip)

Apple M1で実際のログインシェルに補完を読み込み、Tabで渡る引数、全解除256巡後に残る物理ページ、続けて配列を作成・解除した場合まで確認した。大きな構文を実際に読んだときだけページを予約し、通常の引数展開には従来のアロケータを使う。連想配列では短い値を既存のスロット内に置き、値だけの列挙でキーを再探索するコストを避けた。export名は、複製量と非公開変数の走査量を比較して索引を使う。Linux arm64でPSSと速度を測り、x86-64はサイズ・静的リンク・機能を確認した。

<a id="variable-name-memory"></a>

## 2026-12-05 · Variable-name storage, export completion and freed pages / 変数名・export補完・解放後のページ

Compared runtime `3b0547b` on baseline `db7d05f` with `9f6aa2f` on Apple M1, macOS 27.2.1, GNU Bash 5.3.20 and bash-completion 2.18.0. Both Mac executables used their own distribution PGO training. Measurements rotate the executables. The Linux arm64 comparison uses Debian 13 on an arm64 VM, static musl Tonari and Debian Bash 5.2.37. [Samples and witnesses](native-2026-12-04-memory/variable-name-evidence.zip)

| macOS measurement | Previous | Selected | Bash |
|---|---:|---:|---:|
| Create 10,000 ordinary variables, physical footprint in KiB | 4,320 | 4,048 | 3,376 |
| Create those variables, ms | 6.148 | 6.010 | 26.673 |
| One export match among 512 private 8 KiB names, additional live malloc bytes | 5,269,584 | 2,192 | 176 |
| 80 export queries, 2,048 private 1 KiB names and one match, first batch in ms | 21.963 | 4.181 | 5.356 |
| First list all variables, then run that batch, ms | 24.496 | 6.281 | 18.605 |
| 437 completion functions and 165 registrations loaded, live malloc bytes | 4,315,024 | 4,314,000 | 4,010,016 |
| Loaded login to first prompt, ms | 31.213 | 31.464 | 54.792 |
| First / repeat / changed-prefix Tab to visible completion, ms | 0.138 / 0.145 / 0.133 | 0.135 / 0.146 / 0.130 | 2.463 / 2.573 / 2.601 |
| Clean shell to first prompt, ms | 2.979 | 2.927 | 7.582 |
| 50,000 associative entries before the first listing, footprint in KiB | 7,888 | 7,872 | 5,744 |
| Create those entries, ms | 20.395 | 20.179 | 88.639 |

Run `python3 tools/bench_shell_memory.py BEFORE AFTER BASH --caches --only export-prefix --only export-after-variables --runs 21` and repeat without `--caches` for `--only scalar-vars --only assoc-index --only assoc-list`. Each export query writes its result to a file. The driver checks the single name in the final result. A separate 81-result witness checked every emitted line. The 8 KiB heap witness takes Darwin heap snapshots at a read barrier before and after the public command. At 128, 256 and 512 private names the old heap increases were 1,318,992, 2,635,856 and 5,269,584 B. The selected increase was 2,192 B at all three sizes. Linux arm64 PSS after creating 10,000 variables went from 4,544 to 4,408 KiB. Its 2,048-name export query ended at 7,312 and 5,088 KiB in the two Tonari builds.

The original general prefix cache kept all matching keys before testing the export flag, even when the caller emitted one name. Variable-table keys now have fixed-length ownership. A filtered prefix cache keeps exported matches. The general cache can continue to serve both operations with up to 32 KiB of private candidate names and headers. A broad query that narrows to two names reuses that narrow result. Ordinary value overwrites preserve the cache. Promoting an existing scalar under `set -a` invalidates an export-only result when the name matches its prefix. An actual `unset` of a binding invalidates both name and child-environment indexes. Removing a missing name preserves them. The Rust tests exercise cache ownership through widening and narrowing. The shell witness checks promotion by literal assignment and scalar copy, demotion, deletion and widening to ordinary variables.

Two rejected intermediate versions illustrate why the transition matters. Keeping the entire general cache while switching to repeated export queries still rehashed the private names. Always discarding the cache on a reader change doubled the cost of 160 narrow alternating queries across 12,000 bindings (4.872 to 9.771 ms). With 40,000 unrelated bindings, a broad-to-two-name narrowing followed by a single export query cost 169–186 µs on the next prototype and 4 µs on the selected one. An initial 11-run sample of 32 alternating queries on 1,024 short names and one export took 4.322 and 4.726 ms. A separate 61-run comparison gave 3.994 and 3.985 ms (Bash 72.170 ms). Promoting 500 unrelated scalar names in a 24,000-name shell similarly exposed excessive invalidation in an intermediate build. GNU Bash 5.3.20 and the final shell agreed on the tested exported names, child values, demotions and restoration.

Empty-history Tab took 0.073 ms on both builds. With 50,000 saved commands Ctrl-R took 0.083 and 0.086 ms (17 sessions per shell). In an 81-round external environment check, the two launches on a repeated 64 KiB environment workload took 5.114 and 5.248 ms. Their p95s were 5.887 and 5.710 ms. The first pass took 5.128 and 5.083 ms. The separate environment-mutation repeat took 18.463 and 18.263 ms. The installed-completion comparison used 41 login PTYs per shell and checked the real submitted argument. The selected runtime passed 148 Rust tests and 752 of 752 executed macOS shell tests, with six platform skips. Python 3.15 supplies the terminal window-size API for these tests. The Linux x86-64 build also passed three focused export-completion tests under translation.

### Returning to the same login prompt / 同じログインシェルでの再利用

In a private PTY start the actual executable with `argv[0]=-bash`, disable saved history, source the installed completion, then run `complete -r`, enumerate the functions to a file, and remove them with `unset -f`. Verify removal before continuing. After 256 cycles create a 50,000-entry associative array in the same process, check its last value, unset it, create and unset 10,000 scalar bindings, then reload completion and repeat the array. All measurements below follow the same PID within each column. The retained pages vary across new processes.

| Checkpoint on M1 | Selected malloc bytes | Selected physical KiB | Bash malloc bytes | Bash physical KiB |
|---|---:|---:|---:|---:|
| After the 256th clear | 381,616 | 14,080 | 720,224 | 9,376 |
| After creating the array | 1,981,920 | 19,376 | 4,443,136 | 9,312 |
| After unsetting it | 381,680 | 16,704 | 718,720 | 9,312 |

At the first checkpoint `vmmap -summary` attributed 12.8 MiB dirty to DefaultMallocZone with about 369 KiB allocated. Darwin `heap` excludes Tonari's directly mapped large allocations, so the separate footprint matters for the array. In the second array pass the selected process reached 19,472 KiB and returned to 16,800 KiB. Reuse depends on the allocation sizes in the next operation. A scratch build called `malloc_zone_pressure_relief(NULL, 0)` after bulk function removal. Three 64-cycle trials did not show a useful return to idle. An instrumented build confirmed nine calls returned zero. The selected build adds no per-prompt allocator work.

**Associative and variable-name prototypes.** Boxing associative keys alone saved 672 KiB at 50,000 keys, but the warm short-key update rose from 4.464 to 4.646 ms. A borrowed lookup before boxing plus a fresh exact-size copy for oversized keys still increased the retained footprint after four bulk create/delete phases from 5,584 to 7,312 KiB. Using insertion slot as ordinal saved 576 KiB during initial creation but raised the footprint of the fourth 8,192-entry rolling replacement from 4,272 to 5,904 KiB. Lazy ordinal storage saved 608 KiB initially, then retained 7,296 KiB against 5,504 KiB after four bulk deletions. The existing associative layout won these lifetime controls. Sharing every ordinary variable name with `Rc<str>` cost 160 KiB relative to fixed-length keys at 10,000 short variables. A sparse environment index with 96 exported 4 KiB names can still retain an additional copy. Its allocation and next child-launch latency are separate follow-up targets.

| Distribution executable | Previous file B | Selected file B | Previous text B | Selected text B |
|---|---:|---:|---:|---:|
| macOS arm64 | 2,131,808 | 2,131,808 | 1,926,064 | 1,927,980 |
| Linux x86-64 static PIE | 2,617,144 | 2,619,608 | 2,380,848 | 2,383,325 |
| Linux arm64 static PIE | 2,757,024 | 2,750,848 | 2,531,152 | 2,524,976 |

Mac SHA-256 `f9bc913408de5e338b68ac848c848ddafb7f23cb13bb2da0e150088385c92e95`. The macOS executable links only libSystem. Both Linux binaries pass the static PIE and dependency checks. x86-64 used the same previously trained native profile and ran functional checks under translation. Native x86-64 timing remains open. The Mac file remains 131,808 B above its maintenance guideline. Shell versions, return values, output and file size were checked separately from elapsed time.

通常変数1万件の物理メモリは272 KiB減り、export候補を1件選ぶために長い非公開変数名を複製していた箇所を直した。候補を全変数から公開変数へ切り替える順序、絞り込み、既存変数のexport昇格・解除、ローカルを抜けた後の子環境も比較した。5万キーの連想配列は作成時に有利な案でも、削除と追加を続けた後に高止まりするため採用を見送った。補完を全解除した後には生存オブジェクトを大きく上回る物理ページが残る。次に異なるサイズの割り当てを行うと追加のページが必要になった。Linux x86-64 の速度は実機での追試が残る。

<a id="wave2-syntax"></a>

## 2026-12-05 · Smaller loaded syntax with installed completion / 補完関数を保持する構文の追加削減

Apple M1, macOS 27.2.1, bash-completion 2.18.0 and GNU Bash 5.3.20. Compare `019a937` to `3b0547b` and the original six-part Gemini build. Each corrected macOS candidate trained its distribution PGO profile on the M1. The final comparison used 61 rotating PTY sessions per shell, three separate instrumented login sessions per build, and the same unmodified 437 functions and 165 registrations. The login shell ran as `-bash`. Every Tab measurement verified the visible suffix and the argument received by the external Zellij stand-in on Enter. The same corpus also ran on Debian 13 arm64 with Bash 5.2.37, with 21 rotating sessions. [Samples, controls, sizes and output digests](native-2026-12-04-memory/wave2-syntax.csv.gz)

| Checkpoint | 019a937 | 3b0547b | GNU Bash |
|---|---:|---:|---:|
| macOS live heap, B | 5,772,288 | 4,315,024 | 4,010,016 |
| macOS RSS, KiB | 14,400 | 12,864 | 14,496 |
| macOS physical footprint, KiB | 12,016 | 10,464 | 8,784 |
| Login to prompt, ms | 33.855 | 37.571 | 59.882 |
| First Tab, ms | 0.124 | 0.129 | 2.100 |
| Repeated Tab, ms | 0.313 | 0.304 | 5.970 |
| Changed prefix, ms | 0.256 | 0.250 | 4.535 |
| Linux arm64 first-prompt PSS, KiB | 10,164 | 8,368 | 14,166 |

The live heap fell by 1,457,264 B (25.2%) and finished 305,008 B above Bash. The earlier starting point used 7,921,520 B. After 256 completions the selected shell held 4,318,576 B, and after changing prefix it held 4,318,576 B. The interquartile ranges for loaded login were 32.41–37.43 ms and 34.54–39.81 ms. In a second run with the initial shell order reversed and GNU Bash omitted (101 sessions per shell), the loaded medians were 28.465 and 28.874 ms. A third comparison sampled the login process with `proc_pid_rusage(RUSAGE_INFO_V0)` as soon as its prompt appeared. The median combined user and system CPU times were 25.524 and 25.843 ms (41 sessions per shell). Its wall times were 28.392 and 28.687 ms. Loading this corpus has a small repeatable cost. The largest observed wall-time difference was 3.716 ms. Clean prompt times (31 runs) were 2.955 and 2.687 ms. RSS, physical footprint and live heap measure different resources. The Linux result uses proportional resident pages. [Prior layout and comparison](#compact-live-functions)

The original six measures reproduced 4,093,776 B. Removing the general short-string representation brought that to 4,303,584 B. Restoring observable assignment and substitution behavior gave 4,315,024 B on `a9f7946`. In the final version, a plain literal can still hand its owned String directly to command execution. Composed words share their fixed sequence of parts, single patterns stay with their case arms, and static conditional globs keep their parsed spelling. A substitution retains its own replacement cache and can represent physical lines beyond 32 bits.

| Full script, ms | 019a937 | All six | Selected |
|---|---:|---:|---:|
| 2,500 commands, 128 plain arguments | 21.531 | 23.471 | 21.811 |
| 2,500 commands, 128 quoted scalars | 50.144 | 37.674 | 35.645 |
| 2,500 iterations, 128 plain arguments | 3.698 | 3.618 | 3.554 |
| 32 substitution sites, after enabling extglob | 20.269 | 21.825 | 19.029 |
| 32 substitution sites, after adding an alias | 20.403 | 21.830 | 19.024 |
| 16 nested defaults, 24 words, 300 calls | 17.420 | 23.821 | 16.012 |

The literal controls rotate nine runs with verified exit, stdout and stderr. For the nested default, leave `z` unset and set `x=ok`. Generate 24 copies of a double-quoted word with 16 nested `${z:-…}` operators around `$x`, use `set --` inside a function, and call it 300 times. Eleven runs check argc, first and last argv. For the substitution control, define 32 distinct `: "$(echo labelN longliteral …)"` lines before changing read options, then call the function 500 times. For the ownership check, define eight functions with 5,500 literal operands per substitution and enable extglob after definition. After running and removing all eight, the previous and selected versions each held 214,880 B.

| Native macOS workload, ms | 019a937 | 3b0547b | GNU Bash |
|---|---:|---:|---:|
| dense-array | 20.446 | 13.789 | 87.310 |
| functions | 2.101 | 2.109 | 2.948 |
| expand | 2.811 | 2.587 | 8.699 |
| eval | 0.435 | 0.409 | 4.661 |
| printf | 4.621 | 4.631 | 9.576 |
| loop-if-case | 0.609 | 0.607 | 5.912 |
| 512 calls, case with 32 arms | 0.382 | 0.318 | 4.687 |
| 512 calls, case with 128 arms | 0.467 | 0.381 | 14.494 |
| 512 calls, case with 512 arms | 0.816 | 0.596 | 59.171 |
| Loaded case function, repeated | 3.260 | 3.463 | 66.515 |

Script medians use 51 rotations in a warm shell. The three generated case rows time 512 invocations with 41 rotations. The separate loaded case function uses the cache workload with 31 rotations. At 128 arms the first corrected candidate took 0.498 ms against 0.467 ms on the previous shell (101 rotations). Rejecting impossible short literals by byte length and endpoints avoids the full match on most misses. The borrowed scan resolves an ordinary locale once when a literal needs case folding. The first folded candidate read a locale nameref before a wildcard, which consumed RANDOM and could change which arm ran. The selected version defers the first read and consults dynamic bindings at each reached literal. When execution or expansion resumes, a later arm reads its current options again. The first locale-correct build (`285a044`) took 1.021 ms across 512 calls of a generated 512-arm case. The selected loop skips each consecutive group of provable misses in a single scan. The table includes the same original workload measured again with a fresh distribution profile.

A separate script calls a 512-arm function 768 times and checks the selected body. Its literal keys run from `key0000` to `key0511`. Each operand in that range has the same length and the same initial bytes. With a match in the last arm, medians were 5.388 and 4.413 ms. For same-length misses with matching prefix they were 5.284 and 4.426 ms. Case-insensitive matching in the last arm took 12.871 and 8.605 ms. The archive also covers first and middle matches, different initial bytes, and widths of 32 and 128. Each pair used 11 rotations. The dispatch, guard, unified, folded and scan trials used existing profiles to compare alternatives. The selected results use fresh training.

| Executable | Previous bytes | Selected bytes | Previous code, B | Selected code, B |
|---|---:|---:|---:|---:|
| macOS arm64 | 2,115,264 | 2,131,808 | 1,911,592 | 1,926,064 |
| Linux arm64 | 2,750,224 | 2,757,024 | 2,524,880 | 2,531,152 |
| Linux x86-64 | 2,607,576 | 2,617,144 | 2,371,961 | 2,380,848 |

The macOS binary links only libSystem. The added word, array and pattern dispatch costs 16,544 B on disk and saves 1,457,264 B of live heap at login. The final file is 131,808 B above the 2,000,000 B maintenance guideline and 368,192 B below the hard limit. Its SHA-256 is `f7cb44e9d99fcc27264f715c88ca17870d450e6ae15e7c90bcf9bf7fd05e0227`. Both Linux builds passed the static PIE and shared-dependency checks. Both x86-64 builds used the same previously trained native profile. Native x86-64 timing was unavailable. All three files fit the decimal hard limits.

Rust tests passed (146), as did the macOS release shell suite (757 discovered, six skipped). The background array test checks the parent DEBUG count and child expansion failure status, and the PTY test checks partial capture and status 130 for both assignment operators. An EXIT trap under xtrace prints the initializer's own spelling. On this installed corpus `declare -f` was byte-identical across the baseline, both prototypes and the corrected builds (861,484 B). Bash and Tonari each reported 437 functions and 165 completions. Ten GNU Bash 5.3.20 drivers ran on Linux x86-64 under translation. The Tonari outputs for `run-array2` and `run-extglob` matched the GNU golden files. The other eight emitted the same differences as `019a937`. The GNU `run-cond` control also failed on this system's regex collation diagnostics.

An earlier associative-array difference remains reproducible. Use separate physical lines so the shell continues after the assignment error.

```bash
declare -A a
k=; n=0
a=([ok]=A [$k]=$((++n)) [tail]=$((++n)))
s=$?
echo "$s:$n:${a[ok]}:${a[tail]}"
```

Bash 5.3.20 prints `1:0:A:`. Previous and selected Tonari print `1:1:A:`. The value expression with the empty subscript runs once in Tonari. This compatibility difference preceded the compact command. An existing locale difference is also observable if LC_CTYPE is a nameref to an indexed array with a RANDOM subscript. Tonari can evaluate that subscript for a reached literal under nocasematch. The candidate preserves the prior result across successive real comparisons, while empty and wildcard cases leave the counter alone in both shells.

Reproduce the main controls with `python3 tools/bench_loaded_completion.py BEFORE AFTER BASH --bash-completion CORE --compat-dir SITE --runs 61` and repeat with `--heap --runs 3` or `--heap --repeats 256 --runs 1`. For runtime use `python3 tools/bench_shell_memory.py BEFORE AFTER BASH --only dense-array --only functions --only printf --only expand --only loop-if-case --only eval --runs 51` and `python3 tools/bench_function_storage.py BEFORE AFTER BASH --shape branch --width 32 --width 128 --width 512 --runs 41`. Build the native executable with `sh tools/build-release.sh`.

補完定義を常時読み込んだままでも、実行に必要な構文を保って常駐量を減らせた。全6施策の試作も再現したが、短いリテラルを広く埋め込む案では大量の引数と入れ子の既定値展開が遅くなった。採用版は配列代入のジョブ・トラップ・割り込み時の結果を保ち、長いcaseでの不一致も早く判定する。配列の空添字エラー時の副作用には変更前からのBashとの差がある。補完込みの起動は、101回の再測定でも約0.4 ms長かった。クリーン起動は約0.3 ms短く、Tab応答と分けて測った。

<a id="wave2-session-memory"></a>

### 2026-12-05 · Memory after clearing completion and while keeping arrays / 補完解除後と大規模配列のメモリ

Apple M1, macOS 27.2.1, distribution runtime `3b0547b`, GNU Bash 5.3.20. The five rotating rounds of `python3 tools/bench_shell_memory.py TONARI BASH --only assoc-index --only assoc-list --only scalar-vars --runs 5` checked the final array size, value, key count or scalar. Footprint and time are whole-shell medians in separate fixtures.

| Operation | Tonari footprint, KiB | Bash footprint, KiB | Tonari time, ms | Bash time, ms |
|---|---:|---:|---:|---:|
| Build 50,000 associative entries, first pass | 7,888 | 5,744 | 19.185 | 84.514 |
| Enumerate all 50,000 keys, first pass | 11,792 | 11,680 | 12.023 | 50.943 |
| Enumerate the same keys again | 11,792 | 11,696 | 5.326 | 50.707 |
| Create 10,000 scalar variables, first pass | 4,320 | 3,392 | 5.867 | 25.471 |

In a private login PTY, set `HISTSIZE=0`, `HISTFILE=/dev/null` and `BASH_COMPLETION_USER_FILE=/dev/null`. At the prompt source the installed bash-completion 2.18.0, verify 437 functions and 165 registrations, then run `complete -r`, save `compgen -A function` to a file and `unset -f` each listed function. Verify both counts are zero before sampling the same PID. At cycle 64 in separate Tonari and Bash logins the cleared heaps were 382,640 and 720,064 B, and the physical footprints were 11,984 and 9,168 KiB. A second Tonari login using `argv[0]=-bash` ran 512 cycles. At every sampled power of two from 2 through 512 it held 4,576,256 B loaded. These are its cleared checkpoints, sampled with Darwin `heap --noContent`, process resource usage and `lsof`.

| Reload cycles | Live heap, B | Physical footprint, KiB | RSS, KiB | Open FDs |
|---:|---:|---:|---:|---:|
| 2 | 382,640 | 11,008 | 13,424 | 4 |
| 64 | 382,640 | 11,184 | 13,600 | 4 |
| 128 | 382,640 | 11,200 | 13,616 | 4 |
| 256 | 382,640 | 14,736 | 17,152 | 4 |
| 512 | 382,640 | 14,736 | 17,152 | 4 |

補完を解除した直後の生存ヒープとFD数は2～512回の各観測点で一定だった。一方、OSがプロセスに計上したページは初期状態まで戻らない。5万キーの連想配列は作成時にBashより2,144 KiB多く使うが、同じキーの列挙を繰り返す場合には目に見える速度差もある。

<a id="compact-live-functions"></a>

## 2026-12-05 · Compact stored functions and the lifetime of reparsed substitutions / 補完関数の構文と再解析結果の寿命

Apple M1, macOS 27.2.1, Homebrew bash-completion 2.18.0, GNU Bash 5.3.20. The baseline was `e42e590` (runtime `e18d002`). Gemini supplied a Trial 3 patch for this tree. The corrected prototypes each used fresh native macOS distribution PGO. The selected runtime commit is `b76afa6`. The PTY used login argv[0] `-bash`, loaded the original 437 functions and 165 completion definitions, and checked both the displayed completion and the external command's submitted argv. Timing medians use 61 rotating runs per executable after the other workloads exited. Darwin live bytes use three separate instrumented sessions. Debian 13 arm64 used the same scripts, static musl Tonari and Bash 5.2.37 in a native arm64 container, with 21 rotating sessions. [Measurements for all candidates](native-2026-12-04-memory/compact-syntax.csv.gz)

| Checkpoint | Previous Tonari | Selected Tonari | GNU Bash |
|---|---:|---:|---:|
| Darwin first-prompt live heap, B | 7,921,520 | 5,772,288 | 4,010,016 |
| Darwin RSS, KiB | 16,448 | 14,464 | 14,512 |
| Darwin physical footprint, KiB | 14,112 | 12,080 | 8,800 |
| Login to prompt, ms | 34.465 | 34.570 | 60.713 |
| First Tab to attach, ms | 0.162 | 0.153 | 2.502 |
| Repeated Tab, ms | 0.161 | 0.171 | 2.923 |
| Changed prefix to watch, ms | 0.144 | 0.155 | 2.689 |
| Linux arm64 first-prompt PSS, KiB | 11,856 | 10,160 | 14,174 |

The selected candidate held 5,775,856 B after 256 consecutive completions and 5,775,856 B after changing prefix. The original Gemini build independently reproduced 5,604,096 B on the same login. A first correction with full-width inline positions used 5,860,816 B. Packing small positions with full-width coordinates available for larger inputs used 5,772,736 B. All corrected versions keep one replacement cache per live substitution site. The compact form keeps larger byte offsets and line numbers in a separate full-width allocation. The regression tests cover values above 2³² and mutation of cloned locations.

| macOS script control, ms | Previous Tonari | Selected Tonari | GNU Bash |
|---|---:|---:|---:|
| `loop-if-case`, warm | 0.625 | 0.624 | 6.197 |
| `expand`, warm | 2.977 | 2.964 | 9.150 |
| `eval`, warm | 0.470 | 0.446 | 4.852 |
| `printf`, warm | 4.780 | 4.749 | 9.916 |
| `dense-array`, warm | 21.696 | 21.553 | 91.483 |
| `functions`, warm | 2.210 | 2.177 | 3.077 |
| 512 stored calls, plain × 128 | 2.498 | 2.382 | 28.018 |
| 512 stored calls, argv × 128 | 1.523 | 1.518 | 15.992 |
| 512 stored calls, function × 49 | 1.223 | 1.168 | 14.153 |
| 512 stored calls, branch × 128 | 0.494 | 0.479 | 14.898 |

The original patch stored eight reparsed substitutions for the process. Nine or more active sites could evict one another after changing read options. The replacement tree also outlived an unset function. Reproduce by defining a function with N distinct lines of `: "$(echo labelI longliteral …)"` (14 copies of the literal), then enabling extglob and calling the function 500 times. Compare unchanged options and installing an unrelated alias after the initial parse. For argument handling, use 2,500 physical lines of `: v0 … v127`, the same command in a loop, and a script with 128 quoted scalar arguments. Each script prints a checked `ok` at the end. Times include starting the shell, reading the script and the final output. Medians use nine rotating sessions per executable. The quoted-only trial benefited from borrowing every word. One-shot commands in the corrected versions use the established owned expansion path.

| Native script, ms | Previous | Original Trial 3 | Full-width positions | Compact positions |
|---|---:|---:|---:|---:|
| 8 sites, extglob enabled | 9.72 | 9.75 | 9.53 | 9.60 |
| 9 sites, extglob enabled | 9.87 | 17.15 | 11.35 | 10.46 |
| 32 sites, extglob enabled | 21.23 | 43.31 | 21.30 | 20.62 |
| 32 sites, unrelated alias added | 21.24 | 44.73 | 21.12 | 20.95 |
| 32 sites, identical read options | 21.19 | 20.86 | 21.03 | 20.63 |
| 2,500 commands, 128 literals | 22.96 | 27.22 | 22.48 | 23.49 |
| 2,500 commands, 128 quoted scalars | 51.20 | 35.60 | 52.32 | 52.04 |
| One loop with 128 literals | 4.08 | 4.16 | 4.29 | 4.20 |

The final parser revision was also checked against the previous Tonari and original Trial 3 in a separate 25-rotation run after the shell suite and other timing runs finished.

| Final native script control, ms | Previous | Original Trial 3 | Selected |
|---|---:|---:|---:|
| 32 sites after enabling extglob | 21.78 | 43.46 | 21.62 |
| 32 sites after installing an alias | 21.60 | 45.59 | 21.63 |
| 128 literal arguments, 2,500 one-shot commands | 22.82 | 27.30 | 22.89 |
| 128 quoted scalar arguments, 2,500 one-shot commands | 51.03 | 35.36 | 51.70 |

The earlier compact prototype `7ac2db2` sourced 2,000 two-assignment functions in 2.263 ms against 2.185 ms on the starting version. A second run in reverse order with 101 samples measured 2.274 and 2.219 ms. In the same runs the warm 50,000-element array loop moved from 21.113 to 21.353 ms and from 21.365 to 21.514 ms.

For a single decorated command, the parser can allocate its one pipeline stage directly. Prefix assignments were first sized by scanning up to four following tokens (`7c9b539`). At eight assignments per command that reservation grew from five to ten entries. A final prototype (`b76afa6`) checks just the next token and reserves a second slot for a pair. At three or more consecutive assignments the vector grows in powers of two. With 700 functions containing two scalar assignments, the compact prototype used 630,208 B of live heap, and the one-token lookahead used 551,808 B. For eight assignments the early prototype used 1,109,152 B, against 974,752 B for compact positions and 974,752 B for the one-token lookahead. These snapshots stop after executing the last function. Reproduce by sourcing 700 ordinary functions of the form `f0() { A0=x A1=x :; }`, varying the number of assignments from 1 to 16, and sampling the blocked shell with `heap -s --noContent PID`. The 61-run comparison of 2,000 functions measured 2.275 ms for the starting version, 2.338 ms for the compact prototype and 2.267 ms with the one-token lookahead.

The selected runtime keeps the direct single-stage allocation and checks one following assignment token. In the final 61-run PTY comparison its first-prompt footprint was 12,080 KiB. The compact candidate before this last adjustment used 11,744 KiB. The final version traded 336 KiB of footprint in that fixture for smaller two-assignment function definitions and faster reloading. The first-prompt time had overlapping interquartile ranges of 32.30–37.56 ms on the starting version and 33.36–38.55 ms on the selected version. The repeated Tab interquartile ranges were 0.149–0.186 ms and 0.156–0.188 ms.

For the substitution lifetime check, define eight functions, one per read, each containing `: "$(echo N …)"` with 5,500 literal operands. Enable extglob, call them all, then `unset -f` all eight and wait in the same shell. On Darwin, live heap measured 214,992 B on the starting version, 2,625,312 B in Trial 3 and 214,880 B on the selected version. A later unrelated reparse brought the original trial back down to 216,448 B. This observes the lifetime of the replacement AST directly. The Rust regression holds weak references to 16 separate reparses, proves their identity across a second execution on cloned words, then checks that all are freed with the last owner.

Reproduce completion and script measurements with `python3 tools/bench_loaded_completion.py BEFORE AFTER BASH --bash-completion CORE --compat-dir SITE --runs 61` (separate `--heap --runs 3` and `--heap --runs 1 --repeats 256`), `python3 tools/bench_shell_memory.py BEFORE AFTER BASH --only loop-if-case --only expand --only eval --only printf --only dense-array --only functions --runs 51` and `python3 tools/bench_function_storage.py BEFORE AFTER BASH --runs 15`. The archive also records seven startup configurations and their first echo, including a clean shell and saved history. [Previous measurement and baseline](#function-storage)

| Distribution executable | Previous bytes | Selected bytes | Previous machine code, B | Selected machine code, B |
|---|---:|---:|---:|---:|
| macOS arm64 | 2,082,208 | 2,115,264 | 1,888,484 | 1,911,592 |
| Linux arm64 | 2,735,728 | 2,750,224 | 2,510,384 | 2,524,880 |
| Linux x86-64 | 2,595,960 | 2,607,576 | 2,360,466 | 2,371,961 |

The M1 executable links only libSystem. Both Linux builds passed the static PIE, ELF interpreter and shared-dependency checks. The local x86-64 build used the previous native PGO profile for both versions. The GNU drivers ran under translation for functionality. Native x86-64 timings remain unmeasured. The M1 file grew by 33,056 B and is 115,264 B above the 2,000,000 B maintenance guideline. All three files fit the 2,500,000 B macOS and 3,000,000 B Linux hard limits. The compact syntax and command dispatch add machine code and save 2,149,232 B of live heap in the measured login.

The macOS release shell suite ran 752 tests with six skips, and all 145 Rust tests passed. GNU Bash 5.3.20 passed all eight selected GNU drivers in the x86-64 fixture. The Tonari `run-array2` output matched the golden file. Seven other groups (arith, arith-for, array, assoc, case, comsub and heredoc) produced the identical diff output as the previous Tonari. Each output digest is in the archive. Independent review also checked late aliases, DEBUG/ERR/RETURN, job-control labels, actual arguments and status after resuming a stopped foreground function. Two observations also reproduced on the starting version. Importing an exported function with an extglob case pattern can fail with `-O extglob`. Also, `builtin -x` returns 1 where Bash returns 2.

同じ437関数・165補完定義で比較した。macOS の RSS は Bash を下回った。プロセスの physical footprint と生存ヒープは引き続き Bash の方が小さい。補完を同じだけ読み込んだときの Tonari の生存ヒープは 7,921,520 B から 5,772,288 B に減った。領域の削減元は、保存した文・引数・分岐の表現と未使用容量である。初回の表示・繰り返し・接頭辞の変更に加え、読み取り条件を後から変えた同じ関数の実行、関数の削除、1回だけ実行するコマンドの引数展開でも比較した。

<a id="function-storage"></a>

## 2026-12-05 · Array initializers, case assignments and idle lexer buffers / 配列・case・ログイン後の作業領域

Apple M1, macOS 27.2.1, Homebrew bash-completion 2.18.0 and Bash 5.3.20. Both Tonari executables were built with fresh native distribution PGO. The candidate runtime is `e18d002`. A PTY started each shell with login argv[0] `-bash`, loaded the same 437 functions and 165 specs, and checked the submitted argument after each visible completion. The comparison starts at `14ab86c`, which includes the preceding substitution changes. After the other benchmarks finished, the timing run rotated all three shells for 61 sessions each. Separate `heap --noContent` runs sampled three sessions. Debian 13 arm64 used the same files and Bash 5.2.37 in a native arm64 container on the M1, with 23 rotating sessions per shell. [Samples and trial comparisons](native-2026-12-04-memory/function-storage.csv.gz)

| Checkpoint | Previous Tonari | Candidate | GNU Bash |
|---|---:|---:|---:|
| Live heap, B | 8,403,376 | 7,921,520 | 4,010,016 |
| RSS, KiB | 16,480 | 16,416 | 14,496 |
| Physical footprint, KiB | 14,128 | 14,080 | 8,784 |
| Login to first prompt, ms | 30.739 | 30.457 | 53.667 |
| First Tab to visible `attach`, ms | 0.157 | 0.155 | 2.313 |
| Repeated Tab, ms | 0.156 | 0.154 | 2.571 |
| Changed prefix to visible `watch`, ms | 0.136 | 0.135 | 2.368 |
| Linux arm64 first-prompt PSS, KiB | 12,252 | 11,852 | 14,150 |

The candidate held 7,925,040 B after 256 repeated completions and 7,925,040 B after changing prefix. GNU Bash and Tonari returned the expected argv. A bounded lexer scratch pair above 64 KiB is now released once on entering interactive input. At 2,048 short arguments the earlier parser retained 196,608 token bytes plus 65,536 span bytes, even after a subsequent short command. A same-length quoted word or many short commands did not reproduce that allocation. Shell scripts continue to reuse both buffers across reads.

| Stored function workload | Previous heap, B | Candidate heap, B | Previous 512 calls, ms | Candidate, ms | Bash, ms |
|---|---:|---:|---:|---:|---:|
| 128 ordinary array words | 216,832 | 151,296 | 3.776 | 2.449 | 27.349 |
| 128 explicitly subscripted entries | 262,816 | 262,816 | 5.622 | 5.597 | 47.487 |
| One explicit subscript among 128 words | 217,088 | 217,088 | 6.499 | 5.038 | 28.041 |
| 65 words, newline before closing parenthesis | 184,960 | 98,944 | 2.462 | 1.714 | 14.045 |
| 49 scalar statements | 252,064 | 153,760 | 1.185 | 1.193 | 13.474 |
| 128 inline case alternatives | 1,004,288 | 611,840 | 0.482 | 0.487 | 15.023 |

Sixteen separately named functions stay defined at the heap checkpoint. The call loop varies the last argument and checks its value after 512 invocations. A 128-word ordinary assignment previously required 281 malloc/calloc calls per invocation, and the candidate requires 154. The argv control remained at 139. Counts use the difference between four and eight invocations in native arm64 processes.

| Warm running-shell control, ms | Previous Tonari | Candidate | Bash |
|---|---:|---:|---:|
| `dense-array` | 22.720 | 21.889 | 93.994 |
| `loop-if-case` | 0.644 | 0.618 | 6.108 |
| `printf` | 4.950 | 4.897 | 10.163 |
| `eval` | 0.476 | 0.471 | 4.935 |
| `expand` | 3.207 | 3.002 | 9.106 |
| `zellij-completion` | 0.034 | 0.034 | 2.163 |
| `bash-completion` | 23.668 | 23.256 | 38.232 |
| `stored-cases` | 1.761 | 1.369 | 3.314 |
| `case-calls` | 3.512 | 3.483 | 68.298 |

To test the first use of scratch space, the rc file sources a line containing `check a0 … aN`. The function verifies the number of arguments and the exact last argument. The PTY pretypes `. "$HOME/words" && echo ok-$?` and measures Enter to the next prompt, including the expected `ok-0`. The next invocation uses the same file. Medians use 51 rotating sessions.

| Words | Previous first / repeat, ms | Candidate first / repeat, ms |
|---:|---:|---:|
| 16 | 0.103 / 0.075 | 0.105 / 0.075 |
| 512 | 0.152 / 0.087 | 0.153 / 0.089 |
| 1800 | 0.245 / 0.117 | 0.266 / 0.121 |

With 16 functions, going from 48 to 49 scalar statements used an extra 99,200 B on the base. Completed nested lists can return their spare slots without changing the execution layout. At a case-arm terminator, the lexer has already identified standalone assignments. A body such as `k) result=ok;;` can use the same assignment executor as when a newline precedes the terminator.

The first array trial used a separate sparse metadata vector. It saved 65,536 B on sixteen 128-word ordinary initializers but added 49,152 B on explicitly indexed ones. The selected representation keeps the original mixed-entry layout when a subscript first occurs. Both the direct and multiline single-word forms keep that word inline. In a subsequent trial, 32 stored 129-word initializers still retained 81,920 B of allocator slack after `Vec::shrink_to_fit()`. Darwin's `malloc_size` for shrinking from 256 to 129 word slots remained 6,144 B. A fresh allocation needed 3,584 B. The candidate moves the entries once when more than a quarter of the original capacity is spare. A literal element can be moved into the expansion result without constructing a separate vector for that word.

The independent case control also found a separate time-memory tradeoff. Under `shopt -s nocasematch`, misses across 12, 13 and 24 distinct fixed `keyNN?` patterns needed 4, 56 and 100 allocations per function call on the base. The 12-entry shared cache bounds resident matcher storage. First-arm hits and case-sensitive controls took four allocations per call. Above 12 distinct patterns, rotating misses trigger repeated matcher construction.

Run `tools/bench_loaded_completion.py BEFORE AFTER BASH --bash-completion CORE --compat-dir SITE --runs 61` with Python, then add `--heap --runs 3` to sample live memory separately. For stored definitions use `python3 tools/bench_function_storage.py BEFORE AFTER BASH --runs 21`. Select `--shape multiline --width 1 --width 33 --width 65 --width 129 --heap --runs 1` for allocator boundaries. Run `python3 tests/shell.py AFTER -k stored_array_words` with `REFERENCE_BASH` set to the reference executable for the indexed/associative and fall-through cases.

The array-storage candidate at `ceaa474` slowed the warm `loop-if-case` control by about 7% in two opposite starting orders. The final 151-session rotation gave 0.644 ms at `14ab86c`, 0.692 ms at `ceaa474`, 0.629 ms at `e18d002` and 6.170 ms in Bash. The final version decodes comparisons once in an arithmetic loop header and checks for empty clauses once while preserving the original spelling for DEBUG and xtrace. To compare this path, run `python3 tools/bench_shell_memory.py BEFORE ARRAY_CANDIDATE FINAL BASH --only loop-if-case --runs 151`.

To isolate the cost of scanning the header, set `limit=5000` and call a function containing `for ((i=0; i<limit; i++)); do :; done; echo "$i"` twice in the same shell. Vary the number of spaces after each semicolon in the arithmetic expression. Each call must print 5000. The table shows medians for the second call, timed to its output in 12 rotating sessions after a warmup.

| Spaces before each clause | Array candidate, ms | Final, ms | Bash, ms |
|---:|---:|---:|---:|
| 0 | 0.568 | 0.488 | 7.002 |
| 256 | 2.403 | 0.489 | 6.948 |
| 512 | 4.114 | 0.491 | 7.032 |
| 1,024 | 7.721 | 0.509 | 7.171 |

An independent review found an external-command regression in a trial that attempted the decimal scalar write before resolving namerefs. Create 65,536 private scalar variables with `printf -v "data$i" %s 1`, then run `export actual=0; declare -n r=actual; j=0; set -a; /usr/bin/true; times; for ((j=0;j<48;j++)); do ((r+=1)); /usr/bin/true; done; times; echo "$actual/$r"`. All runs produced `48/48`. Across five interleaved native sessions, median parent-shell CPU for the 48 launches was 17 ms at `ceaa474`, 44 ms in the trial and 17 ms after retaining the original write order. Updating `actual` directly took 17, 17 and 16 ms. The candidate also matched Bash on body and DEBUG mutations, namerefs, integer wrap, xtrace, readonly errors, nounset and export.

The macOS release suite ran 752 shell tests (six skipped) and all 142 Rust tests passed. In a translated x86-64 Linux container, the GNU 5.3 `run-array2` driver matched its golden output. Five GNU drivers (`run-array`, `run-assoc`, `run-case`, `run-arith`, `run-arith-for`) retained the exact same golden-file differences as the starting Tonari, including the diagnostic prefix on a readonly variable in `run-case`. The Bash 5.3.20 control passed all six drivers. Each before/after diff-output digest is in the measurement archive.

| Distribution executable | Previous bytes | Candidate bytes | Previous machine code, B | Candidate machine code, B |
|---|---:|---:|---:|---:|
| macOS arm64 | 2,082,208 | 2,082,208 | 1,888,316 | 1,888,484 |
| Linux arm64 static PIE | 2,730,304 | 2,735,728 | 2,505,088 | 2,510,384 |
| Linux x86-64 static PIE | 2,593,560 | 2,595,960 | 2,358,070 | 2,360,466 |

The M1 build retained only libSystem as a dynamic dependency. Both ELF files passed the static PIE, interpreter and shared-dependency checks. The x86-64 cross-build used the same previously collected native PGO profile as its baseline. Native x86-64 timings were unavailable. All three executables are within their hard limits. The M1 file is 82,208 B above its maintenance guideline. This change saves 481,856 B of live heap after loading the installed completions with the same whole-file size.

macOS の生存ヒープは前回比で 5.7%、v0.2.3 比で 18.0% 減った。補完を読み込んだ状態では Bash の約1.98倍で、ヒープ・RSS・物理 footprint の差はそれぞれ異なる。補完を256回使った後と、別の接頭辞で使った後にも生存ヒープを採取した。配列を使わない混在ループと、参照変数への代入に外部起動が続く場合の速度も確認した。Bash との差のうち、初回補完で構文を再利用する効果は[前回の対照試験](#retained-substitutions)で測定している。

<a id="retained-substitutions"></a>

## 2026-12-04 · Storage and first use of installed completion functions / 補完関数の常駐量と初回Tab

Apple M1, macOS 27.2.1, packaged v0.2.3, candidate `061d9fb` with fresh distribution PGO and GNU Bash 5.3.20. Homebrew bash-completion 2.18.0 loaded the original site scripts. The real PTY launched each executable with login argv[0] `-bash`, checked 437 functions and 165 specs, and checked the external command’s argv after every Tab and Enter. Times and resident pages are medians of 51 sessions in rotating order after the test suite and instrumented trials had exited. A separate 61-session comparison during validation is included with the raw data. Darwin live-heap figures come from three separate sessions. MB denotes 1,000,000 bytes. [Interleaved measurements, including rejected trials](native-2026-12-04-memory/retained-substitutions.csv.gz)

| Checkpoint | v0.2.3 | Candidate | Bash |
|---|---:|---:|---:|
| Live heap at first prompt, B | 9,661,168 | 8,403,376 | 4,010,016 |
| RSS at first prompt, KiB | 18,656 | 16,448 | 14,496 |
| Physical footprint at first prompt, KiB | 16,288 | 14,096 | 8,784 |
| Login to first prompt, ms | 31.571 | 30.455 | 53.072 |
| First Tab to visible `attach`, ms | 0.135 | 0.134 | 2.213 |
| Repeated Tab to visible `attach`, ms | 0.156 | 0.153 | 2.819 |
| Changed prefix to visible `watch`, ms | 0.128 | 0.123 | 2.549 |
| Debian arm64 PSS at first prompt, KiB | 13,896 | 12,256 | 14,142 |

Debian 13 on the same M1 ran native arm64 static-musl Tonari and Bash 5.2.37 with the same site scripts (23 sessions). Linux PSS apportions shared pages. On the Mac the candidate held 8,406,560 live bytes after the 256th repeated Tab and 8,406,560 after switching prefix.

どの保持が速度に効くかを、同じ候補版で比べた。全定義を読み込んだ後、`_zellij` だけを初回Tabで元のファイルを読み直す関数に置き換えると、待機時の生存ヒープは 8,403,376 B から 5,528,992 B に減った。初回Tabは 0.134 ms から 3.316 ms、読み直した後の2回目は 0.150 ms（時間21巡、ヒープ3巡）。実際の argv と補完登録は同じで、パッケージの初期化は両方とも済ませている。この差が示すのは元のファイルを読み直す費用。Bashとのヒープ差のうち、速度に必須なバイト数は未確定である。解放後もアロケータに残るページはRSSに計上される。

With 2,048 substitutions per definition, adding twelve operands changes its size independently of the number of sites. Times below are medians of 55 rotating trials in a running shell. The wrapper passes all results as arguments to one command. The harness verifies every argument in a separate process. Heap trials are separate from timings.

| Definition shape | Source, ms before / after | First invocation, ms before / after | Loaded live heap, B before / after |
|---|---:|---:|---:|
| Distinct operands | 1.566 / 1.573 | 1.116 / 1.098 | 2,148,240 / 2,117,008 |
| Distinct, twelve more operands | 3.141 / 3.199 | 2.534 / 2.429 | 3,606,640 / 3,575,408 |
| Repeated spelling | 1.535 / 0.613 | 1.056 / 1.065 | 2,148,240 / 1,298,608 |
| Repeated spelling in one command | 2.921 / 0.357 | 0.509 / 0.518 | 1,413,888 / 564,256 |

Across the 55 paired source timings, the distinct-long candidate minus baseline median was +0.018 ms (interquartile range −0.175 to +0.205 ms), and the short distinct median was −0.003 ms (−0.095 to +0.095 ms). After removing the function, the wrapper fixture retained 23,456 B versus 21,792 B in v0.2.3. The bounded weak slots can retain allocation headers after the syntax drops. An earlier implementation copied a second operand list when each distinct site first ran. In the selected version, the distinct-long heap after that first call was 3,575,968 B. An intermediate implementation sampled only every eighth slot after a miss streak. Moving a unique marker one position within eight sites then changed live heap by 350,400 B for a 1,024-site definition. The selected implementation probes several consecutive sites after a variable-length gap. On the release binary, moving the marker in a 1,024-site definition now changed heap by 1,600 B (843,136 / 844,736 B). The `mixed-first` and `mixed-last` fixtures exercise the same boundary. The builtins, fallback child, alias changes, source lines and actual argv were checked independently through file, pipe, source and eval. The short-circuit storage check found that increasing from 512 to 513 operands raised live heap by 16 B with compact storage, versus 32,784 B previously.

同じシェルで繰り返す処理も比較した（各47巡、表記は v0.2.3 / 候補版の中央値、ms）。5,000回の文字列置換は 4.036 / 3.882、4,000回の条件分岐は 0.769 / 0.776、2,000回の printf は 5.905 / 5.893、1,000回の eval は 0.524 / 0.532。複数回コピーしていた単独のパターン断片は、引用状態に応じて必要な変換がない場合に直接出力する。別案で `case` の全パターン・本体を連続領域にするとログイン時のヒープは8,276,256 Bになったが、39巡のログイン中央値は35.398 msで、同時に測った共有のみの案は33.179 msだった。分岐本体の表現を維持した。

At `061d9fb`, `cargo test` passed 139 unit tests and three integration tests. The macOS shell suite ran 751 cases with six platform/version skips and no failures against GNU Bash 5.3.20. Independent reviews checked alias and line resolution, short-circuit term storage, and the mixed-site admission regression. The three focused shell witnesses also passed on Debian arm64 with Bash 5.2.37.

The Mac executable measured 2,082,208 B including 1,888,316 B of machine code, versus 2,098,704 / 1,906,268 B in the published package. `otool -L` reported only libSystem. Local static PIE cross-builds measured 2,730,304 B for Linux arm64 and 2,593,560 B for x86-64. ELF checks found no interpreter or shared dependencies. The x86-64 build used an existing PGO profile and a functional emulation check. A native x86-64 distribution build and timings remain for release CI.

```sh
python3 tools/bench_loaded_completion.py "$BEFORE" "$AFTER" "$BASH5" --bash-completion "$CORE" --compat-dir "$SITE" --runs 51
python3 tools/bench_loaded_completion.py "$AFTER" "$BASH5" --bash-completion "$CORE" --compat-dir "$SITE" --runs 3 --heap
python3 tools/bench_loaded_completion.py "$AFTER" "$BASH5" --bash-completion "$CORE" --compat-dir "$SITE" --reload-zellij-on-first-tab --runs 21
python3 tools/bench_substitution_storage.py "$BEFORE" "$AFTER" --count 2048 --runs 55
python3 tools/bench_substitution_storage.py "$BEFORE" "$AFTER" --count 2048 --runs 2 --heap
```

<a id="loaded-completion-023"></a>

## 2026-12-04 · v0.2.3 loaded completion / 補完を有効にしたログインシェル

Apple M1, macOS 27.2.1, Homebrew bash-completion 2.18.0 with the complete local site directory and GNU Bash 5.3.20. Each fresh login ran as `-bash` in a real PTY with an isolated home. The harness checked the implementation, registered Zellij callback and the external command's actual argument after each Tab and Enter. All three shells kept 437 functions and 165 completion specs. Medians of 31 interleaved sessions for time and resident pages, three separate sessions for Darwin live heap. The “before” runtime is the implementation at `6fdd539`, immediately before the loaded-syntax changes; the v0.2.3 runtime is `247862c`. Both used the distribution build. The local final executable measured 2,098,704 B. [Per-session measurements](native-2026-12-04-memory/loaded-completion-023.csv.gz)

| Workload | Before | v0.2.3 | Bash |
|---|---:|---:|---:|
| Live heap at the first prompt (B) | 11,481,664 | 9,661,168 | 4,010,016 |
| RSS at the first prompt (KiB) | 20,848 | 18,560 | 14,496 |
| Physical footprint at the first prompt (KiB) | 18,512 | 16,192 | 8,784 |
| Login through first prompt (ms) | 31.407 | 31.755 | 52.578 |
| First Tab through visible `attach` (ms) | 0.146 | 0.148 | 2.192 |
| Repeated Tab through visible `attach` (ms) | 0.157 | 0.158 | 2.844 |
| Changed prefix through visible `watch` (ms) | 0.130 | 0.119 | 2.548 |
| Debian arm64 PSS at the first prompt (KiB) | 16,228 | 13,892 | 14,146 |

The last row used the same completion definitions in native arm64 Debian 13 in Docker on the M1 and Debian's Bash 5.2.37 (15 rounds). PSS apportions shared pages. On macOS the candidate reached 9,664,352 live bytes after 256 repeated completions and 9,664,352 after selecting a different argument. On the same Mac, the published v0.2.2 package used 12,631,936 live bytes in three additional sessions; its median full-site login took 11,546.845 ms. The earlier named-source reader change accounts for the large startup difference across releases.

macOS の前回記録から、補完を読み込んだままの生存ヒープと常駐ページの両方が減った。初回Tab・再試行・別候補とも、入力した接頭辞から表示までを測り、Enterで渡った引数を照合した。MacではBashの方が引き続き省メモリで、Debian arm64では今回の組み合わせでTonariのPSSが小さかった。両OSでの差を比較する際は、ページの集計方法とBashの版も異なる。

On the same Mac, one fresh PTY per published executable ran the following steps in order with an isolated home and empty history. At each prompt, counts from `declare -F` and `complete -p` were checked and Darwin `/usr/bin/heap --noContent PID` measured live bytes.

| Step | Functions / specs | v0.2.3 (B) | Bash 5.3.20 (B) |
|---|---:|---:|---:|
| Source Homebrew's `bash_completion` | 437 / 165 | 9,660,944 | 4,014,688 |
| `complete -r` | 437 / 0 | 9,635,152 | 4,001,440 |
| `unset -f _zellij` | 436 / 0 | 6,007,520 | 2,796,592 |
| `compgen -A function >names; while IFS= read -r f; do unset -f "$f"; done <names` | 0 / 0 | 379,760 | 720,224 |

The allocation trial reduced the live heap from 11.48 MB to 10.23 MB. Sharing identical single-parameter syntax reduced it further. An additional prototype packed if/while lists, reaching 9.25 MB. In 51 interleaved rounds of 4,000 arithmetic-loop iterations with `if` and `case`, the warm medians were 0.629 ms before, 0.628 ms with the selected representation and 0.652 ms with packed branches. Moving two invariant string scans out of the loop recovered only part of the difference in an earlier trial (0.682 to 0.676 ms); a fresh comparison measured 0.644 ms for this trial. Each final comparison candidate used new training for its own v0.2.3 build. We kept the faster branch layout. After 64 load/remove cycles the adopted implementation held 9,661,488 B loaded and 380,096 B cleared, with four FDs in both states. Removing definitions can leave allocator pages resident.

分岐も圧縮するとさらに約0.41 MB削減できたが、4,000回のループでは遅くなった。算術式の一部をループ外に移す試作も計測し、条件分岐には従来の表現を採用した。

A separate history check recorded 2,048 local writes to file A, then timed 40 appends and incremental imports of peer file B. Median times were 18.30/2.12/2.29 ms for the first release candidate, the fixed candidate and Bash (seven interleaved runs). A saturated identity filter also preserves the existing spill inode on an unrelated refresh; 513 surviving records remain archived. Run `cargo test unrelated_import_keeps_archive` for that boundary and `python3 tests/shell.py "$AFTER" -k history_import_checks_owner` for UTF-8 split across two appends.

```sh
python3 tools/bench_loaded_completion.py "$BEFORE" "$AFTER" "$BASH5" --bash-completion "$CORE" --compat-dir "$SITE" --runs 31
python3 tools/bench_loaded_completion.py "$BEFORE" "$AFTER" "$BASH5" --bash-completion "$CORE" --compat-dir "$SITE" --runs 3 --heap
python3 tools/bench_loaded_completion.py "$AFTER" "$BASH5" --bash-completion "$CORE" --compat-dir "$SITE" --runs 1 --heap --repeats 256
```

<a id="login-suite-memory"></a>

## 2026-12-04 · Long-lived login shells and the published suites / ログインシェルと全試験台帳

Measured the runtime at `5850979` against `387e759` on an Apple M1, macOS 27.2.1, using GNU Bash 5.3.20. The two-cycle workload now covers 39 cases. Each process checks the result after allocating, releasing and reusing the state. Sampling the process from outside also catches retention while the shell is waiting for the next input. Linux arm64 measurements use a Debian VM with static musl Tonari. [All 39 cases, including macOS live allocations, RSS and footprint, and Linux PSS for Tonari and Bash](native-2026-12-04-memory/repeated-session-memory.tsv.gz)

| State at the next input or barrier | Before, live B | After, live B | Bash, live B |
|---|---:|---:|---:|
| Replace a 512 KiB positional argument with two short literals | 551,680 | 27,408 | 141,312 |
| Narrow a list of 16,384 variable names to one | 943,680 | 550,496 | 2,775,136 |
| Complete a 512 KiB variable prefix with zero matches | 565,904 | 41,616 | 155,776 |
| Restore the locale after an invalid 512 KiB collating locale | 552,880 | 28,608 | 316,528 |
| Read a 256 KiB physical line ending in a short command, then wait on stdin | 303,344 | 24,848 | 970,832 |
| Wait at the editor prompt after evaluating that line | 583,648 | 305,168 | 1,668,912 |

The variable table itself remains live after narrowing. Querying just the one matching name directly used 550,560 B. A separate control with 512 names of more than 4,000 bytes each caught an intermediate version that copied 2,636,096 B on a miss. The final version added 2,432 B. With 2,000 repeated queries that exactly match a 65,537-byte variable, the immediate predecessor consumed 87–102 ms of shell CPU time and the accepted version consumed 30–34 ms. Rare nonmatching cases also exercise the bounded fallback and declared, invisible, exported, local and removed variables. Reusing one counted POSIX regex used 43,024 B. Trying 64, 128 and 256 different counted regexes used 713,104, 713,552 and 714,112 B respectively. The cache retains up to 64 compiled patterns, and their working size depends on the pattern.

**ログイン状態。** 一時ホーム・実PTY・先頭がハイフンの `argv[0]` で起動し、プロファイル、`shopt login_shell`、PID、`BASH_VERSION`、ログアウト時のファイルを確認した。5万件の保存履歴とHomebrew bash-completion 2.18.0を読み込むと、実際の登録数は両者とも関数437個・補完定義165個。補完・履歴・カーソル編集・貼り付け・パイプ・waitを256巡した後の生存ヒープはTonari **11,532,144 B**、Bash **4,088,048 B**、FDは各4本だった。Bashの一部の試行はパイプ実行中に `child setpgid: Operation not permitted` の診断が加わり、出力照合で失格になった。表には256巡すべての出力とログアウトを確認できた試行を収録した。[ログイン状態の推移](native-2026-12-04-memory/login-memory.tsv.gz)

We also launched the candidate as `-bash` with the executable exposed under the name `bash`. The harness required `$0` to report `-bash` and `BASH_VERSION` to identify Tonari. This installation shape completed 1,024 mixed cycles with the installed completion definitions and ran the private logout file. The separate wait-only run measured exactly 74,768 live bytes and four FDs at all three checkpoints from 4,096 through 16,384. A negative control expecting GNU Bash rejected that same executable.

With a mature journal, waiting for children that exit with status 7 left **74,768 B, 5,904 KiB physical footprint and 4 FDs** at each of 4,096, 8,192 and 16,384 waits. The running shell can retrieve a recent PID's exit status again. Its status history is bounded at 4,096. With shell history disabled the corresponding 4,096 and 8,192 readings were 61,520 B and four FDs. A new disk journal also has a growing in-memory window during warmup. These histories have different lifetimes. A native Linux arm64 control sent `printf value > >(cat >out); wait; cat out` 16,384 times in one shell. Each iteration returned `value`. Tonari had 2,372 KiB PSS and four FDs from the second sample through the last. The Debian Bash 5.2.37 control ended at 2,526 KiB and three FDs.

In a separate login PTY with `HISTSIZE=0` and `HISTFILE=/dev/null`, we sourced the same completion file, counted the 437 functions and 165 specs, cleared them with `complete -r` and `unset -f`, confirmed both counts were zero, and repeated 2,048 times. From cycle 2 through the end, every Tonari sample gave 11,482,032 B when loaded and 376,512 B after clearing; Bash gave 4,029,136 B and 720,064 B. File descriptors stayed at four. Darwin's allocator kept pages resident after the objects were released. At the last cleared sample Tonari's RSS was 24,544 KiB with an 11,248 KiB physical footprint. `vmmap -summary` showed 603 allocations totaling 364 KiB in the default malloc zone at both 64 and 2,048 cycles. The latter still had 20.7 MiB resident in that zone. This is a measurable steady-state cost on this Mac. [All sampled load and release cycles](native-2026-12-04-memory/completion-reload-memory.tsv.gz)

**試験範囲。** 公開済み台帳の各行に元の判定と計測結果を対応付けた。プロセスが終了する試験は終了時の高水位、PTY試験は動作直後の生存プロセスを観測する。前者だけでは長時間使用時のリークを判定できない。空欄は未観測を表す。

| Original suite / workload | Inventory | Rows with Tonari measurement | Method and case results |
|---|---:|---:|---|
| Yash POSIX | 11,079 | 11,065 | Existing controller's per-case wait4, 14 skips. [Case ledger](native-2026-12-04-memory/upstream-memory.tsv.gz) |
| Oils | 2,770 | 2,770 | Original code and grader, per-case wait4. [Case ledger](native-2026-12-04-memory/upstream-memory.tsv.gz) |
| bensch builtins / PTY | 875 / 1,014 | 875 / 1,011 | wait4 / RSS of the live terminal shell. [Case ledger](native-2026-12-04-memory/upstream-memory.tsv.gz) |
| Bash manual and interface index | 1,438 | 1,123 | 1,066 paired process witnesses, 58 PTY rows, other rows include indices and unavailable interfaces. [Original and repeated observations](native-2026-12-04-memory/feature-memory.tsv.gz) |
| GNU regression groups | 85 plus one separately catalogued probe | 65 with native arm64 shell-image samples | Sampled the tested executable's inode. Short-lived processes can escape polling. The amd64 translation layer identifies its own executable in procfs. Its shell-image samples were empty. Linux wait4 includes inherited launcher RSS. [Both architectures and separate driver-tree readings](native-2026-12-04-memory/gnu-memory.tsv.gz) |
| Local shell tests | 747 | 741 | 741 passed, six platform skips. Peak of children reaped by the test, including helpers and reference shells. [Per test](native-2026-12-04-memory/local-test-memory.tsv.gz) |
| Exit codes | 342 | 342 | Checked process status, stdout and presence of stderr with file, stdin and command-line delivery. [Per invocation](native-2026-12-04-memory/exit-memory.tsv.gz) |
| ShellSpec and external workloads | 147 | 146 | Native macOS lacks the literal `/bin/true` in one original. The separately listed `/usr/bin/true` run completed. [Per workload](native-2026-12-04-memory/external-workload-memory.tsv.gz) |

The Linux manual replay sent each eligible script eight times to the same shell. Of 916 executable witnesses in the final inventory, Tonari reproduced its fresh status and output across all eight in 771 cases. In 128 the sourced or repeated context changed the observation, 15 exited or changed stdout, and two did not return to the sampling point. All 771 had the same FD count at observations 1 and 8. In five cases the fresh Linux Bash and Tonari observations themselves differed (two locale and three signal names). The remaining 522 inventory rows had no reusable command-line witness. The ledger keeps fresh cross-shell agreement, agreement with the macOS inventory and within-shell stability individually. An earlier replay from a different inventory included two extra coprocess rows.

Upstream verdicts include existing differences. Across the first and last sweeps all 11,079 Yash, 2,770 Oils and 1,014 bensch PTY verdicts for Tonari were unchanged. The bensch fortsh extension `defun say echo; say hello world` changed from FAIL to TIMEOUT in both shells. Its second command invokes the host's `say`. With a private executable recording its two arguments, both builds and Bash reported the missing `defun` and invoked that executable. The 85 GNU amd64 driver verdicts were unchanged (26 golden matches, 48 differences, 11 inconclusive controls). Two POSIX job-notice witnesses were sensitive to stop timing in Bash. A fast coprocess can also exit before the parent reads its shell-owned descriptors, affecting two index rows. Duplicating the read FD before sending input gave the expected bytes both before and after an explicit wait, 48 times in each shell. Under load three local command-correction checks missed their interactive deadline. The subsequent full run passed, as did eight focused rounds. Rust passed 136 primary and three additional tests. Clippy and formatting passed.

**速度と配布サイズ。** 同じM1で新旧とBashを交互に17回計測した。短い位置引数の置換12,000回は5.617 → 5.619 ms、変数補完1,000回は6.618 → 5.956 ms、ロケール比較12,000回は4.896 → 4.556 ms、外部起動の試験は40.508 → 40.328 ms。新規PTYの初回プロンプトは19回の中央値で2.948 → 2.747 ms、8 MiBの履歴では3.707 → 3.741 ms。1万件の履歴でTabまでの合計は0.139 → 0.144 ms、ヒント描画は0.164 → 0.158 msだった。[スクリプト時間の中央値・最小・最大](native-2026-12-04-memory/session-throughput.tsv.gz)

| Executable | Whole file before → after (bytes) | Machine code before → after (bytes) |
|---|---:|---:|
| macOS arm64 | 2,098,688 → 2,098,688 | 1,895,848 → 1,898,588 |
| Linux amd64 static PIE | 2,582,264 → 2,584,120 | 2,348,482 → 2,350,334 |
| Linux arm64 static PIE | 2,715,952 → 2,720,128 | 2,492,304 → 2,496,480 |

The macOS distribution build reused the immediately preceding native PGO profile. LLVM reported a changed hash for `append_visible` with up to zero counts discarded. Its SHA-256 was `d1081581088f980ee9e2212963acdfaa684f3e603e734e8ffdd7ffe8c2b8e6f7`. Strict code signing passed and `otool -L` showed only libSystem. Mac remains 98,688 B above its maintenance guideline. The bounded name lookup and ownership fixes increased code size. Both Linux cross-builds passed static PIE and dependency checks. Linux amd64 reused an existing native profile and was available here only under translation.

```sh
python3 tools/bench_login_memory.py "$FINAL" --name tonari --argv0=-bash --prefill --cycles 256 --bash-completion "$CORE"
python3 tools/bench_login_memory.py "$FINAL" --name tonari --prefill --operation wait --cycles 16384
python3 tools/bench_session_release.py "$FINAL" "$BASH5" --repeats 2
python3 tools/bench_session_release.py "$BASE" "$FINAL" "$BASH5" --timings 17 --case visible-hot
python3 tools/bench_history.py "$BASE" "$FINAL" --entries 10000 --runs 17
```

Add `--memory` to the existing Yash (with `--prepare` on a fresh checkout), spec-pairs, bensch PTY, manual audit and GNU driver commands. Run `python3 tests/compat/reuse_memory.py INVENTORY BASH TONARI --cycles 8` in a disposable non-root Linux container. `tools/bench_unittest_memory.py FINAL results.tsv` runs the local shell suite with child-resource accounting. The independent runtime review closed at `5850979` and the measurement-harness review closed at `c273a88`, including the name-only login case.

<a id="session-release-audit"></a>

## 2026-12-04 · Memory after an operation ends / 操作終了後のメモリ再監査

Compared code at `41e943c` with the reviewed runtime `1f4093b`. Each of 27 witnesses used a private home and a fresh shell, ran twice in that process, and checked shell state after cleanup and reuse. For macOS 27.2.1 arm64 on an M1, the table gives **all live malloc bytes** after the second release, sampled at a blocked shell with `heap --noContent`. The reference was GNU Bash 5.3.20. Each row is a separate process. [All 27 cases, including idle, occupied and released heap, physical footprint and Linux PSS](native-2026-12-04-memory/session-release.csv)

| Operation completed | Tonari before (B) | Tonari after (B) | Bash (B) |
|---|---:|---:|---:|
| Remove a delivered 4,096-line USR1 trap | 1,545,440 | 27,904 | 145,840 |
| Remove a twice-delivered single-line trap with 4,096 commands | 1,391,824 | 27,920 | 168,896 |
| Return from a local EXECIGNORE lookup with 4,000 exclusions | 1,641,328 | 33,536 | 146,800 |
| Reduce a nameref's exclusion list to one small value | 1,698,864 | 91,072 | 144,080 |
| Select the last word of a 32,768-word history event and delete the event | 1,160,960 | 30,336 | 148,528 |
| Reduce erasedups history from 16,384 entries to one | 600,288 | 26,992 | 293,552 |
| Shift 16,383 of 16,384 positional arguments | 437,104 | 27,536 | 146,288 |
| Replace a 512 KiB scalar with the arithmetic result 2 | 548,640 | 24,368 | 142,080 |
| Return from a function with 16,384 short exported locals after launching a child | 1,119,072 | 53,888 | 557,264 |

The selected builtin operations previously retained one old allocation or cache at its high-water mark. With the final build the released heap at cycles 2 and 10 was identical in six cases. The values were 27,920 B for a fallback trap, 30,336 B for event deletion, 34,368 B for a local indirect exclusion list, 27,488 B for a temporary exported environment, 27,632 B for shifting during a traversal, and 26,992 B for erasedups. Alias, command hash and completion registry removal, FD reuse, regex captures and the caller's positional arguments passed their state checks.

In a separate run without attaching `heap`, the macOS physical footprint at cycles 128 and 256 was identical within each of five workloads. For event deletion, local indirect exclusions, command prefixes, traversal/shift and fallback traps, the final readings were 2,592, 1,824, 2,224, 3,440 and 3,584 KiB respectively. Freed malloc blocks can remain resident. Removing the multiline trap changed the two-cycle footprint from 2,800 to 2,896 KiB while reducing live allocations by 1.52 MB. Returning from a local exclusion lookup reduced the footprint from 3,328 to 1,616 KiB. [Resident measurements across 256 cycles](native-2026-12-04-memory/session-release-resident.csv)

Linux arm64 ran the equivalent cases in a native-architecture Debian 13 VM with static musl Tonari and GNU Bash 5.2.37. PSS after a local exclusion lookup was 4,668 / 2,692 / 2,768 KiB (before / after / Bash), and after history deletion it was 3,396 / 2,964 / 2,576 KiB. Some cases still use more resident memory than Bash. For short-lived command prefixes, Tonari's two-cycle PSS changed from 3,136 to 3,212 KiB despite the reduction in live Mac allocations. The Linux amd64 executable also passed all 27 two-cycle functional witnesses under translation.

速度は同じ M1 上で旧版・修正版・Bash の順を回しながら各操作を17回計測した。2,000回の短い位置引数操作は 4.456 → 4.412 ms、40,000回の数値代入は 14.348 → 14.305 ms、2種類のトラップの交互配送は 8.597 → 8.622 ms。同じ内容の別の履歴行を100回消して元の行から選ぶ操作は 9.023 → 8.826 ms だった。通常の外部起動36回は 43.877 → 44.362 ms、大きな環境を継承する起動は 67.803 → 68.703 ms。後者の Bash は 99.571 ms だった。500個の一時除外規則を毎回再コンパイルする試作は棄却した。最後の案は、単純な除外リストの末尾に一致し得ない候補を早く落とす。別の19回交互計測では、一時指定100回が旧版 10.083、直前案 13.055、採用版 9.859、Bash 28.225 ms。ワイルドカード末尾・Unicode・トルコ語の大文字小文字を含めて照合した。[時間の中央値・最小・最大](native-2026-12-04-memory/session-release-timing.csv)

On Linux arm64 the 47-run recheck for 1,500 word-only multiline handlers gave 7.032 → 7.012 ms and fallback handlers gave 7.535 → 7.735 ms. In a running shell we also timed 15,000 deliveries per batch after warmup (12 rotating samples). The word-only path took 26.459 → 27.133 ms, or 45 ns extra per delivery. The arithmetic fallback took 29.108 → 30.287 ms, or 79 ns extra per delivery. Bash took 110.346 and 112.598 ms. The owner checks and cache handoff release the handler's parser storage on removal. This remaining cost is confined to delivering a trap. A running-shell batch of 15,000 ordinary `type -P sh` searches took 20.952 → 21.066 ms (observed ranges 20.639–21.670 and 20.601–21.459 ms). On this VM, ordinary 36-process launches in the 47-run recheck took 11.460 → 11.097 ms, Bash 9.481 ms. The process launch benchmark remains above the Bash target on this platform.

Linux arm64 では、1回の操作に時間がかからない経路を起動済みのシェルでも再計測した。実際にトラップを15,000回配送すると、通常の複数行で約2.5%、算術を含む経路で約4.1%遅くなった。1回あたり45～79 nsで、シグナルを配送してハンドラーの寿命を追跡する経路に限られる。通常のコマンド探索の実測範囲は前後で重なった。

Clean exec to first prompt (13 runs) was 3.136 → 3.176 ms, Bash 8.096 ms. With an 8 MiB journal it was 3.933 → 3.994 ms. In nine PTY runs, median saved-history search was 0.075 → 0.076 ms and saved-history Tab was 0.048 → 0.048 ms. An independent PTY control completed a candidate with Tab, executed it, checked its argv and removed the specification. Lookup through a nameref to an indexed `EXECIGNORE` binding remains an observable version difference. With `rules=("*/sh" "*/never"); index=0`, a function doing `local -n EXECIGNORE="rules[index]"; type -P sh` returns 1 in both Tonari builds and 0 in GNU Bash 5.3.20. Both find `sh` after switching to index 1 and after returning.

| Distribution | Whole file before → after (B) | Machine code before → after (B) |
|---|---:|---:|
| macOS arm64 | 2,082,176 → 2,098,688 | 1,890,388 → 1,895,848 |
| Linux amd64 static PIE | 2,575,256 → 2,582,264 | 2,341,461 → 2,348,482 |
| Linux arm64 static PIE | 2,709,464 → 2,715,952 | 2,485,824 → 2,492,304 |

The Mac release used the distribution build and native PGO. It links libSystem and passed strict code-signature verification. The extra parser ownership and lookup code crossed a Mac file page boundary. The file is 98,688 B over the maintenance guideline and 401,312 B under the hard limit. Both Linux cross-builds passed static PIE checks for absence of an interpreter and shared dependencies. Linux amd64 used a previously collected native profile. Native amd64 timings and retraining were unavailable.

Reproduce with `python3 tools/bench_session_release.py BASE FINAL BASH` for memory and `--timings 17` for latency. Use `--repeats 10` for the longer heap runs, or `--resident --repeats 256` with individual `--case` selections for low-interference resident sampling. For prompt and terminal interaction, run `python3 tools/bench_startup.py --runs 13 --bash BASH BASE FINAL` and `python3 tools/bench_shell_memory.py --pty --runs 9 BASE FINAL`. 同じシェル内で2回目と10回目、別計測で128回目と256回目を比較した。OSの常駐量とシェルがなお所有している割り当ては別々に記録した。


The independent source pass covered the starting runtime. Incremental diff reviews of `04a8166`, `a9397da`, `47ee71e` and `1f4093b` covered the corrections and their callers. The last review compared 53,100 executable searches across C, US English UTF-8 and Turkish UTF-8. The final release passed the 747-case shell suite (six platform skips), 134 Rust unit tests and three additional Cargo tests. To reproduce the running-shell signal measurements, execute the following in the Linux arm64 environment with the baseline, final and reference shell paths in `BASE`, `FINAL` and `BASH_REF`.

```sh
PYTHONPATH=tools python3 - "$BASE" "$FINAL" "$BASH_REF" <<'PYBENCH'
import statistics, sys, tempfile
from pathlib import Path
from bench_shell_memory import sample
with tempfile.TemporaryDirectory() as tmp:
    root = Path(tmp)
    shells = sys.argv[1:]
    for action, expected in [(": one\nseen=yes", "yes"), (": one\n((seen++))", "15000")]:
        case = (f"trap '{action}' USR1", "seen=0; for ((j=0;j<15000;j++)); do kill -USR1 $$; done; answer=$seen", expected)
        times = {shell: [] for shell in shells}
        for i in range(13):
            start = i % len(shells)
            for shell in shells[start:] + shells[:start]:
                ms = sample(shell, root, case, None, root, 2)[-1][-1]
                if i:
                    times[shell].append(ms)
        print(action, {s: statistics.median(v) for s, v in times.items()})
PYBENCH
```

<a id="second-long-session"></a>

## 2026-12-04 · Independent memory audit and FIFO transfers / メモリ再監査と FIFO 転送

Apple M1, macOS 27.2.1, warm APFS, GNU Bash 5.3.20, `LC_ALL=C`, temporary homes and separately trained Tonari distribution builds. The baseline is the runtime at `a3802ca`; the final runtime is `ff7f4fa`. Each shell paused on a separate input after validating its output and releasing the tested objects. Live bytes come from `heap --noContent PID`; physical footprint comes from Darwin rusage. [All memory checkpoints](native-2026-12-04-memory/independent-heap.csv)

| After release in the same shell | Baseline live B | Final live B | Bash live B | Physical footprint, baseline → final KiB |
|---|---:|---:|---:|---:|
| Discard 2,048 aliases and their saved subscript function | 2,361,296 | 28,960 | 149,200 | 8,224 → 8,240 |
| Unwind 1,024 function frames, then undefine the function | 354,592 | 28,192 | 178,080 | 4,400 → 4,544 |
| Format epoch zero with a 1 MiB TZ, then unset TZ | 1,101,136 | 50,992 | 164,592 | 5,472 → 5,472 |

The alias workload defines 2,048 aliases with 1,024-byte values under `set -o posix; shopt -s expand_aliases`, defines `f(){ a[$(picked)]=ok; }` while `picked='echo 2'`, switches off POSIX mode, re-enables alias expansion and changes `picked` to `echo 4`. Call `f`, verify `${a[2]}`, then `unset -f f; unalias -a; unset pad a`. A frozen-only control ended at 29,760 B in both Tonari builds. For time zones use `printf -v TZ '%01048576d' 0; export TZ; printf -v h '%(%H)T' 0; unset TZ` and measure before the next date call. New York and London separately returned 19 and 01 for epoch zero.

2,048 個のエイリアスを破棄した場合と深い再帰から復帰した場合は、生存ヒープが減った。macOS がプロセスに計上するページは同じ程度残った。巨大な TZ の効果は、次の時刻表示でキャッシュを置き換える前に測る。Qwen が挙げた他の候補では、64 ディレクトリを切り替えるコマンド検索は 32・64 個目の両方で 117,808 B、ヒアドキュメント警告は 128・256・512 回とも 26,864 B だった。変数・関数・補完登録を作って消す操作、プロセス置換と wait、動的正規表現と eval も反復した。[各段階の値](native-2026-12-04-memory/independent-heap.csv)

In a separate PTY with 16,000 saved rows, cancelling 128 and 256 KiB drafts left 563,872 live bytes, equal to the starting checkpoint. Comparing a 262,148-character `read -er -i` across seven prompts on the baseline also returned to 34,976 B each time. Masking a merged alias left 29,904 B against 29,648 B for the literal control. Compacting the prefix shared with a tiny function left 30,576 vs 30,512 B. These independent controls distinguish live shell state from allocator-retained pages.

Executable sizes were 2,082,080 → **2,082,176 B** on macOS arm64 (machine code 1,885,184 → 1,890,388 B), 2,570,904 → **2,575,256 B** on Linux amd64 (2,337,131 → 2,341,461 B of code), and 2,705,176 → **2,709,464 B** on Linux arm64 (2,481,536 → 2,485,824 B). The Mac links only libSystem and passes strict signature verification. Both Linux cross-builds are static PIE without a dynamic interpreter or shared libraries. Linux amd64 reused its native PGO profile and ran functional tests under translation; native amd64 retraining and timings were unavailable. The Mac exceeds its maintenance guideline by 82,176 B and fits its hard release limit. The Linux files fit their 3,000,000 B limits.

初回の独立プロセス案は不採用。CHLD トラップを登録し、相手がすでに接続済みで、測定ループ中に子が終了しない読み取り 128 回でも、旧版 12.94 ms に対して試作は 101.18 ms かかった。各反復で子を実際に終了させ、コールバックが 128 回以上走ったことを検証する場合も 96.59 → 145.86 ms だった。独立プロセス案は、FD 上限 8 でトラップが FD 3～5 を使う場合に残り 1 枠で結果を受け取れなかった。

A process per open kept both FIFO directions alive across arbitrary callbacks but made an idle CHLD registration observable in timing and required an extra receive descriptor. It is excluded from the final runtime. With an explicit CHLD action on the retained path, an independent 180-trial run observed 13 failed reader transfers and six writer hangs. Shipping Tonari and Bash 5.3.20 reproduced both outcomes. [Compatibility and scope](compatibility.md#darwin-fifo-child-exit)

The following are elapsed medians in ms on the same M1. Run `python3 tools/bench_pipe_controls.py --fifo --runs 17 BASELINE FINAL BASH`. The driver rotates the three binaries after warmup and checks every payload. All 17 final-series samples per shell and case completed. A preceding four-binary run timed out on the **baseline** during the fresh-peer loop; its incomplete series is excluded. [Median and p95 for every mode](native-2026-12-04-memory/independent-fifo.csv)

| User operation | Baseline | Final | Bash |
|---|---:|---:|---:|
| 32 ordinary external pipelines | 50.485 | 50.383 | 81.309 |
| 160 regular-file write/read pairs | 12.894 | 13.219 | 19.140 |
| 160 connected FIFO writes, no child | 6.404 | 6.419 | 12.488 |
| 160 connected FIFO reads, no child | 6.504 | 6.590 | 12.698 |
| 160 connected FIFO writes, child alive | 13.519 | 7.882 | 13.357 |
| 160 connected FIFO reads, child alive | 13.006 | 12.893 | 13.539 |
| 160 connected FIFO reads, unused USR1 trap | 13.062 | 12.789 | 13.723 |
| 160 connected FIFO reads, EXIT cleanup | 13.039 | 12.958 | 13.617 |
| 80 transfers, each with a new peer | 56.555 | 57.397 | 69.203 |
| 80 new peers, unused USR1 trap | 57.144 | 58.241 | 69.026 |
| 80 new peers, EXIT cleanup | 57.294 | 57.545 | 69.096 |

新しい相手を毎回起動する場合の増加は、通常で 80 回あたり 0.842 ms、USR1 を登録して受け取らない場合は 1.097 ms。後者は 1 回あたり約 14 µs で、旧版の p95 は 58.375 ms、修正版は 59.617 ms。通常ファイルや子のいない FIFO も個別に掲載した。接続済み書き込みで回避したスレッド作成は、子のいない経路にはもともと存在しない。

For the memory changes, 11 interleaved timing rounds gave **15.460 / 15.456 / 106.750 ms** (baseline/final/Bash) for 40,000 shallow function calls, **23.783 / 24.235 / 726.163 ms** for 12 descents to depth 1,024, and **24.858 / 16.535 / 51.462 ms** for 24 alternating alias changes with a 2,048-entry table. The two Tonari ranges for deep calls were 23.269–24.492 and 23.467–24.530 ms. The frozen alias continued to win in every timed run.

The payload-instrumented three-stage input previously timed out **27/5,000** times; each stopped reader recorded status 1 with an empty string. In the final run all 5,000 received `release` and returned member/job status `23/0`. Another 2,600 trials of the original uninstrumented input finished within 600 ms. Forced child-exit and peer-connection orderings passed in both directions (6 schedules × 25). The suite ran 747 macOS shell tests, with 741 passes and six platform skips; Rust passed 133 unit and three allocator tests. Both Linux architectures passed six focused cases. Mac executable SHA-256 `40574e031106624e602d006969073eb13c6ec77889abe4692774f2384212cc22`.

以前の「途中段を待つと停止する」試験は、本文を観測する 5,000 回と元の入力 2,600 回を通過した。読み書きと順序を変えた別の 150 回でも、本文・子の終了値・シェルの終了を確認した。保留済みの USR2 が USR1 トラップ内の FIFO を誤って中断する入力は、途中版で失敗し修正版で通ることを確かめた。[回帰試験](../tests/shell.py)

<a id="long-session-growth"></a>

## 2026-12-04 · Memory after repeated releases / 解放後のメモリ

The baseline runtime was `ea4b5ea` (unchanged through `7b2626a`, including the reports' `af574a7`), and the final runtime was `3ed3b8e`. Apple M1, macOS 27.2.1, independently trained release PGO binaries and GNU Bash 5.3.20. Debian 13 arm64 ran natively in a VM on the same M1, using static musl builds and Bash 5.2.37. Each sample verified the result in the original shell before measuring it. Nine rounds on macOS and seven on Linux rotated the shell order. The time includes creation, verification of length/last element in the shell, and unset. Captures still invoke `/bin/cat`.

表は **変更前 / 変更後 / Bash** の順。8 回目の処理で値を破棄した直後の中央値を示す。macOS の physical footprint と Linux の PSS は別の指標。初回・各反復・p95・ピークも保存した。[全チェックポイント](native-2026-12-04-memory/long-session.csv)

| System | Input per cycle | Memory after cycle 8 (KiB) | Cycle 1 (ms) | Cycle 8 (ms) |
|---|---|---:|---:|---:|
| macOS | 9,000,000-byte command substitution | 82,864 / 2,512 / 83,856 | 6.009 / 5.854 / 37.065 | 5.906 / 6.087 / 39.022 |
| macOS | mapfile, 300,000 lines | 75,376 / 4,704 / 4,544 | 9.074 / 8.759 / 48.010 | 8.627 / 8.591 / 46.076 |
| macOS | 150,000 array appends | 33,728 / 5,456 / 9,072 | 49.071 / 50.130 / 266.630 | 47.756 / 48.251 / 265.112 |
| Linux arm64 | 9,000,000-byte command substitution | 2,756 / 2,632 / 2,414 | 9.156 / 9.493 / 52.184 | 9.015 / 9.164 / 49.935 |
| Linux arm64 | mapfile, 300,000 lines | 3,088 / 3,020 / 30,398 | 10.025 / 9.927 / 66.023 | 9.633 / 9.568 / 58.283 |
| Linux arm64 | 150,000 array appends | 7,232 / 7,112 / 13,994 | 73.868 / 74.320 / 424.079 | 72.575 / 73.421 / 423.655 |

A separate 160-cycle M1 run on the final build gave the same post-release footprint at cycles 64, 128 and 160 for each of the three operations (2,768, 5,072 and 5,568 KiB). The large Darwin malloc control allocated 4 MiB, touched it, reallocated to 8 MiB, touched the extension and freed it twenty times. The final footprint rose ~160 MiB. Large anonymous mappings stopped the per-cycle growth. The smaller allocator classes still retain reusable pages. A one-million-byte scalar shrink reduced live malloc bytes from 1,042,672 to 26,880, while physical footprint after shrinking measured 4,176 KiB for **both** binaries. Direct VM mappings are absent from the malloc object count.

160 回連続の別測定では、上記 3 操作とも 64・128・160 回目で同じ使用量になった。小さいサイズの割り当てやアロケータが再利用する領域まで起動直後に戻るわけではない。100 万バイトの変数を短くした場合、生きている malloc 領域は減ったが、OS が計上する使用量は同じだった。

**History and prompt.** A 28,000,054-byte Tonari journal contains 200,000 padding records between two matching commands. Five interleaved PTY rounds each selected the oldest matching row with Ctrl-R, turned with Ctrl-S, selected the newer row with a second Ctrl-S, checked its displayed text, and cancelled. At cycle 12, selecting the newer row took 45.507 → 16.148 ms. Footprint after cancelling fell from 71,216 to 5,920 KiB. The full interactive tests also execute a selected assignment after concurrent history changes. A first correct immutable-snapshot build took 20.23 ms across the twelve cycle medians. Skipping blocks without a match in a prototype took 18.13 ms under the same profile. The final scanner additionally polls for typeahead inside candidate-dense blocks. Short suffixes keep the in-memory fast path.

28 MB の履歴は合成データを使い、プロンプトに戻った後も同じプロセスを測った。通常のカーソル移動だけでは検出できないため、古い一致から新しい一致へ検索方向を変えて確認した。入力が届いた場合は検索を中断できる。[PTY の条件と実装](../tools/bench_shell_memory.py)

With HISTSIZE=20, alternate `echo peer-$i >> log` and `history -s mine-$i; history -a log` for 100,000 commands in one shell. At 50,000 / 100,000 writes the baseline footprint was 3,072 / 6,704 KiB. The release measured 1,536 / 1,536 KiB. After `history -n log; history -w checked`, the file contained the last twenty peer commands in order in both versions. / 共有する通常形式の履歴に自分と相手が交互に書いた。変更後は 5 万回・10 万回で同じ使用量となり、未読の行を取り込んだ後の内容も一致した。

**Other retention witnesses.** After 64 switches between `en_US.UTF-8` and `de_DE.UTF-8` with `[[ x == [[:lower:]] ]]`, live malloc bytes were 7,696,288 / 146,848 / 262,320. After 64 distinct regexes of about 1 KiB each they were 8,533,808 / 165,392 / 145,936. For 16,384 distinct unbound `bind -r` sequences, Tonari fell from 1,908,144 to 24,800 bytes. Defining 64 tiny functions, each with an unrelated 32 KiB literal in the same eval, then discarding the input variables used 3,211,952 / 68,272 / 273,408 bytes. Use `/usr/bin/heap --noContent PID` while the process is blocked on a separate `read`. In a pipe-fed interactive shell under `set +m`, starting 4,000 background jobs in eight batches took footprint to 2,336 / 1,760 / 2,480 KiB. All three returned 23 for a final `wait "$p"`. The after-build remained at 1,760 KiB between 3,500 and 4,000 jobs. These source-specific checks were taken on the reviewed implementation preceding the forward-search scan tuning.

ロケール切替と正規表現の測定には生存ヒープを使い、ジョブ制御のない対話シェルではプロセス全体の footprint を使った。無制限のリークと、上限まで温まるキャッシュは別々に記録した。入力・補完・起動の比較には通常の端末操作を使った。[関連する互換試験](compatibility.md)

Fresh exec to a clean prompt took 2.916 / 2.739 / 7.603 ms in 41 interleaved rounds. The first Tab with empty history took 0.069 / 0.068 / 0.049 ms. With 50,000 saved rows, the first search took 0.072 / 0.074 / 0.132 ms. / 起動時間は新しいプロンプトが見えるまで、補完と検索はキー入力から表示までを測った。

A 27-round native Linux arm64 trial isolated the NUL scan of a 9 MB capture. The median of the seven repeat-cycle medians was 8.330 ms on the baseline, 9.933 ms with the memchr crate and 8.374 ms with the standard slice search. On macOS the corresponding 31-round values were 5.908, 6.163 and 6.369 ms. Keep the standard scan on Linux and the memchr scan on macOS. Empty, NUL-containing, and plain captures preserved their output, warning count and exit status. / 大きなコマンド置換の NUL 検索だけを切り分け、計測の速い方式を各 OS で選んだ。

| Target | Executable B, before → after | Machine code B, before → after | Hard limit B |
|---|---:|---:|---:|
| macOS arm64 | 2,048,704 → 2,082,080 | 1,858,620 → 1,885,184 | 2,500,000 |
| Linux arm64 | 2,685,368 → 2,705,176 | 2,461,952 → 2,481,536 | 3,000,000 |
| Linux x86-64 | 2,549,144 → 2,570,904 | 2,315,595 → 2,337,131 | 3,000,000 |

The larger code includes large VM allocations on macOS, history snapshots, write ownership and cache cleanup. The macOS file exceeds the 2,000,000-byte maintenance guideline. macOS links only libSystem and passes signature verification. Both Linux binaries passed the static PIE/no-interpreter/no-NEEDED checks. Linux amd64 used the existing native PGO profile and translated functional checks. Native amd64 timing and fresh training require an amd64 runner. Linux arm64 uses the regular no-PGO release configuration.

macOS の維持目安超過と、Linux amd64 の実機計測が未実施であることを残す。ハード上限は 3 ターゲットとも確認した。メモリ対策はすべての操作を速くするものではない。速度の近い項目は中央値と p95 の両方で読める。[計測の全行](native-2026-12-04-memory/long-session.csv)

```sh
python3 tools/bench_shell_memory.py --growth --runs 9 "$BEFORE" "$AFTER" "$BASH5"
python3 tools/bench_shell_memory.py --growth --runs 1 --cycles 160 "$AFTER"
python3 tools/bench_shell_memory.py --journal-turns --runs 5 "$BEFORE" "$AFTER"
python3 tools/bench_startup.py --runs 41 "$BEFORE" "$AFTER" --bash "$BASH5"
python3 tools/bench_shell_memory.py --pty --runs 9 "$BEFORE" "$AFTER" "$BASH5"
```

Final macOS validation passed 132 Rust unit tests, three allocator integration tests and strict Clippy. Of 744 shell-suite cases, six were platform skips and the other 738 passed on the second full run. The first run timed out on one pipeline/FIFO case. The same timeout was observed on the baseline in repetition. Both Linux architectures passed six focused shell cases and checks for output, warnings and status with NUL-containing command substitutions. [Pipeline observations](engineering-notes.md)

macOS では Rust 単体試験 132 件、アロケータ結合試験 3 件、Clippy を通過。シェル試験 744 件のうち 6 件は環境条件でスキップし、同じバイナリでの全体再試験は 738 件が成功した。初回に停止したパイプと FIFO のケースは変更前でも再現した。Linux の両アーキテクチャでは対象を絞った 6 件と、NUL を含むコマンド置換の出力・警告・終了値を確認した。[反復回数と未解明の点](engineering-notes.md)

<a id="qwen-function-memory"></a>

## 2026-12-04 · Qwen-assisted memory review / Qwen を使ったメモリ再調査

Compared `afd34c4` (runtime `82f1673`) with `ea4b5ea`. OpenCode queried the local `llm-server/align-qwen36-35b` four times. Two prompts covered associative storage, one covered retained function syntax, and one asked for public ordering witnesses. Codex wrote and tested the prototypes. A separate source review located the POSIX alias snapshots, retained read-unit suffixes and executable trees materialized by printing.

The rows give before / after / Bash medians at the **first completed operation**. The Mac is an Apple M1 running macOS 27.2.1 and GNU Bash 5.3.20, with independently trained distribution PGO binaries. Debian 13 arm64 ran natively in a VM on the M1 with static musl builds and Bash 5.2.37. Mac memory is physical footprint in KiB, Linux memory is PSS in KiB, and time is in milliseconds. Each process paused at the same checkpoint before sampling. Eleven Mac and seven Debian rounds rotated shell order. See the CSVs for the ready state, second operation, p95 and platform peak. [macOS checkpoints](native-2026-12-04-memory/qwen-mac.csv) · [Linux checkpoints](native-2026-12-04-memory/qwen-linux.csv)

| First operation | Mac footprint, KiB | Linux PSS, KiB | Mac time, ms |
|---|---:|---:|---:|
| Source 400 alternating aliases and plain functions | 12016 / 1568 / 2096 | 14772 / 2916 / 2704 | 4.18 / 1.194 / 1.321 |
| Source the same 400 aliases, then the functions | 1616 / 1568 / 2080 | 2896 / 2916 / 2700 | 1.228 / 1.195 / 1.275 |
| Alternate aliases and functions with a pipeline | 12256 / 1840 / 2224 | 14956 / 3108 / 2916 | 4.248 / 1.289 / 2.653 |
| Alternate aliases and functions with a for loop | 12256 / 1824 / 2176 | 14912 / 3060 / 2908 | 4.491 / 1.615 / 1.636 |
| Print 2,048 uncalled functions with 20 literal arguments | 5616 / 2592 / 4992 | 7412 / 3708 / 11808 | 2.696 / 0.868 / 25.675 |
| Load 32 small functions, each followed by a 128 KiB comment | 6128 / 1792 / 6752 | 6752 / 2800 / 2644 | 3.431 / 3.103 / 39.413 |
| Load 32 literal wrappers, each followed by 128 KiB of spaces | 6128 / 1792 / 6752 | 6796 / 2852 / 2644 | 8.341 / 8.124 / 41.23 |
| Load 200 functions, each with 16 two-pattern case arms | 3360 / 3264 / 2800 | 4772 / 4700 / 5100 | 1.713 / 1.683 / 3.594 |
| Call the last case arm 10,000 times | 3376 / 3296 / 2880 | 4904 / 4828 / 5084 | 3.707 / 3.7 / 69.811 |
| Print 8,192 keys with 256-byte prefixes | 9664 / 8160 / 9280 | 11444 / 10428 / 5168 | 6.677 / 6.617 / 8.391 |
| Overwrite those 8,192 keys | 7008 / 5504 / 4992 | 7836 / 6752 / 5104 | 7.343 / 6.833 / 21.708 |
| Print 8,192 short keys | 3200 / 3216 / 2688 | 4512 / 4524 / 3304 | 1.399 / 1.439 / 0.82 |

The two `declare` benchmarks separately check all emitted data before timing. The function check verifies 2,048 entire definitions. The array check unsets the table, sources its printed declaration and verifies every name and value. The main measurements write the declarations to a file or /dev/null. A separate shell witness verifies colliding keys through overwrite, reinsertion, compaction, UTF-8 keys and a subshell mutation. Source, export, line numbers and printed-definition roundtrips were also checked. An older POSIX difference remains when an expandable pipeline here-document reads an array subscript containing a command substitution. Tonari preserves an alias present at the function definition, whereas Bash 5.3.20 calls the function of that name in this case.

**Prototype decisions.** The hash table holds one owned key before the first enumeration. A value is stored separately, and key enumeration builds an ordered list. Sharing `Rc<str>` keys cut the first long-key listing from 9,680 to 5,456 KiB on M1. Before listing 8,192 short keys the same trial grew from 2,864 to 3,120 KiB. A dense indexed map grew from 7,424 to 9,360 KiB for 50,000 short keys before listing. An inline short-key prototype cut that to 6,640 KiB but increased the median for 200 repeated expansions of 500 keys from 2.313 to 2.869 ms. Skipping UTF-8 revalidation reduced the latter gap to 2.367 vs 2.496 ms in a separate run. Keeping the existing ordered strings while storing short keys inline also cost time on the 50,000-key build. The accepted change copies a newly inserted key only when it would otherwise retain at least 64 spare bytes and the excess is at least half its length. An overwrite in that path updates the existing slot directly. [Isolated prototypes](native-2026-12-04-memory/qwen-prototypes.csv)

Each completed case arm now owns immutable pattern and statement slices. The tuple header on M1 falls from 56 to 40 bytes. In a 41-round comparison against the same candidate with growable vectors restored, sourcing the 200 functions took 1.645 ms with vectors and 1.658 ms with slices. The first checkpoint dropped from 3,344 to 3,280 KiB. The last branch of an already defined function ran 10,000 times in 3.671 vs 3.609 ms. In the separate 35-round `case-function-late` test the medians were 13.954 vs 13.503 ms. Both implementations have the same matching and fallthrough logic.

**Speed controls and remaining gaps.** In 23 M1 rounds the clean first prompt took 3.114 / 2.996 / 8.072 ms before / after / Bash. In a started shell, 200 enumerations of 500 keys took 2.271 / 2.284 / 41.231 ms. The associative lookup loop took 1.280 / 1.274 / 3.704 ms, and the DEBUG loop took 2.452 / 2.434 / 18.472 ms. Empty-history Tab took 0.068 ms in both Tonari builds. With 50,000 saved commands, Ctrl-R took 0.074 / 0.071 / 0.172 ms. The unchanged Homebrew Zellij completion produced exactly `attach` on both calls. First-use times were 0.069 / 0.073 / 2.245 ms. At the first checkpoint Tonari used less physical memory than Bash in 19 of the 25 general M1 cases. Before listing 50,000 short keys it still used 7,424 KiB vs Bash's 5,728 KiB on M1 and 9,312 vs 8,244 KiB PSS on Debian.

The first Mac sample put the repeated long-key declaration at 2.781 vs 3.028 ms. Over 41 rounds it took 2.712 vs 2.633 ms. On Debian the same repeat went from 2.555 to 2.679 ms over 31 rounds, then from 2.546 to 2.473 ms over 41 rounds with the starting order reversed. The 31-round Debian short-key update took 5.539 vs 5.521 ms on first use, and the long-key update took 6.957 vs 7.012 ms. The repeat timings do not establish a consistent speed gain for key printing. Mac first PATH lookup also reversed from 0.748 vs 0.804 ms in the general matrix to 0.700 vs 0.697 ms in a 31-round check.

**Verification.** Independent source review covered the existing owners and the final diff review closed at `ea4b5ea`. Rustfmt, strict Clippy, all 131 Rust tests, and the release shell suite passed on macOS (738 cases including six skips). Captured operands and exit statuses agreed for nested DEBUG, ERR and RETURN handlers, foreground and background pipeline stages, child shells, and the command that resumed after a trap.

**Distribution bytes.** On macOS the whole file stayed at 2,048,704 B, 48,704 B above the maintenance guideline and under the 2,500,000 B release limit. Machine code went from 1,854,284 to 1,858,620 B. It passed strict signature verification and links only libSystem. Both Linux comparisons used the pinned nightly, a rebuilt standard library, static PIE link flags and no shared libraries. The arm64 cross-build went from 2,681,664 to 2,685,368 B (machine code 2,458,288 to 2,461,952 B). Generic amd64 used one saved native PGO profile for both cross-builds and went from 2,543,128 to 2,549,144 B (machine code 2,309,729 to 2,315,595 B). Both comparisons passed the 3,000,000 B limit. Native amd64 retraining and native amd64 timings remain for release CI. The translated amd64 run verified shell behavior.

```sh
python3 tools/bench_shell_memory.py "$BEFORE" "$AFTER" "$BASH5" --caches --runs 11
python3 tools/bench_shell_memory.py "$BEFORE" "$AFTER" "$BASH5" --bash-completion "$CORE" --runs 7
python3 tools/bench_shell_memory.py "$BEFORE" "$AFTER" "$BASH5" --pty --runs 7
python3 tools/bench_scripts.py "$AFTER" --previous "$BEFORE" --bash "$BASH5" --timing started --runs 23 \
  --case assoc-keys --case associative-lookup --case assoc-churn --case assoc-values \
  --case r7-trap --case error-trap --case r7-source-case
python3 tools/bench_startup.py "$BEFORE" "$AFTER" --bash "$BASH5" --runs 23
```

<a id="retained-shell-memory"></a>

## 2026-12-04 · Shell memory, cold and repeated operations / シェルの使用メモリと速度

Compared runtime revisions `7834bdd` and `82f1673` against GNU Bash. Each script workload ran in a fresh shell, paused after setup, then ran twice in that shell. Execution order rotated across rounds and the driver verified each result. Time starts when the parent releases the shell and stops at its reply, before memory sampling. In the editor, time starts at the key and ends at the visible response. The driver accepts the result and verifies the executed command or argv. Builtin probes run the original repository inputs and compare stdout, stderr and status including binary output. Measurements cover the shell process itself. External child memory, OS filesystem cache, and a sum across all open terminals are outside these counters.

macOS 27.2.1, physical Apple M1, 16 KiB pages, Homebrew GNU Bash 5.3.20 and bash-completion 2.18.0. Both Tonari executables used nightly-2026-11-20 and the native distribution build including PGO. The CSVs report RSS, current physical footprint and lifetime peak physical footprint from Darwin rusage_info_v4. The following table uses median **current physical footprint in KiB** after the first operation. The service database and collation are those of this host. Nine samples per shell.

| Operation | Before KiB | After KiB | Bash KiB | Median ms, before / after / Bash |
|---|---:|---:|---:|---:|
| Idle control | 1,152 | 1,136 | 1,872 | 0.051 / 0.058 / 0.066 |
| 50,000 dense elements | 3,504 | 3,488 | 4,336 | 30.351 / 24.250 / 127.270 |
| 10,000 sparse elements | 2,096 | 2,096 | 2,432 | 8.875 / 10.201 / 25.915 |
| 50,000 associative keys | 7,456 | 7,424 | 5,744 | 25.497 / 25.322 / 105.167 |
| Enumerate 50,000 keys | 11,936 | 11,968 | 11,712 | 14.447 / 13.987 / 54.920 |
| 10,000 scalar variables | 4,352 | 4,272 | 3,376 | 6.528 / 6.410 / 26.710 |
| 50,000 mapfile rows | 2,688 | 2,704 | 4,224 | 1.214 / 1.208 / 4.295 |
| Edit middle and final mapfile rows | 4,688 | 2,688 | 4,224 | 0.901 / 0.051 / 0.216 |
| Load 2,000 functions | 4,304 | 3,488 | 3,008 | 2.357 / 2.291 / 3.608 |
| Load the bash-completion core | 4,304 | 4,112 | 3,392 | 4.438 / 4.390 / 11.149 |
| Import 50,000 history lines | 6,656 | 6,656 | 6,160 | 3.660 / 3.734 / 8.126 |
| First lookup of ssh services | 2,336 | 2,016 | 3,360 | 1.746 / 1.566 / 6.201 |
| 200 service lookups | 2,400 | 2,112 | 4,176 | 21.721 / 14.058 / 1092.718 |
| Children with eight 64 KiB exports | 4,032 | 3,056 | 3,952 | 17.516 / 17.247 / 19.770 |

The complete records include ready, first and repeat states, median and p95 time, 25 script workloads and 35 named builtin probes. For the two editor fixtures, eleven samples per shell include an empty session and a fresh session with 50,000 saved lines. Each shell imports the same plain file. The separate shared-journal test below covers Tonari's default cross-terminal history. [Script cases](native-2026-12-04-memory/common.csv) · [PTY cases](native-2026-12-04-memory/editor.csv) · [Builtin cases, seven samples per shell](native-2026-12-04-memory/probes.csv)

| PTY checkpoint | Before KiB | After KiB | Bash KiB | Median ms, before / after / Bash |
|---|---:|---:|---:|---:|
| Empty prompt | 1,168 | 1,152 | 2,768 | — |
| Empty session, Tab visible | 1,168 | 1,152 | 2,768 | 0.123 / 0.119 / 0.080 |
| Imported history, Ctrl-R result | 6,608 | 6,608 | 8,816 | 0.123 / 0.120 / 0.226 |
| Following Tab, verified argv on Enter | 6,608 | 6,608 | 8,832 | 0.091 / 0.082 / 0.075 |

Debian 13.8 arm64, Docker Linux VM on the same physical M1, native AArch64 execution, GNU Bash 5.2.37. Tonari used the locked Cargo release profile cross-built for aarch64-unknown-linux-musl for both revisions. These binaries provide a Linux runtime comparison separate from native distribution CI. The first three columns below are median **PSS in KiB**, which apportions shared pages. Linux RSS and PSS come from smaps_rollup. Linux peak is the kernel's VmHWM, which uses different accounting and can read below smaps RSS for small processes. Compare within each OS. On the first-operation checkpoints Tonari used less memory than Bash in 19 of 25 macOS cases (physical footprint) and 5 of 24 Debian cases (PSS). All 35 separate builtin probes used less physical footprint on macOS. The installed Debian service file is also much smaller. Seven samples per shell. [All 24 Linux workloads](native-2026-12-04-memory/linux.csv)

| Operation | Before KiB | After KiB | Bash KiB | Median ms, before / after / Bash |
|---|---:|---:|---:|---:|
| Idle control | 2,680 | 2,776 | 2,244 | 0.126 / 0.198 / 0.055 |
| 50,000 dense elements | 5,624 | 5,544 | 6,164 | 30.103 / 30.372 / 141.371 |
| 50,000 associative keys | 9,696 | 9,676 | 8,240 | 29.165 / 30.282 / 154.629 |
| 10,000 scalar variables | 4,740 | 4,732 | 4,420 | 7.875 / 8.091 / 40.132 |
| Edit middle and final mapfile rows | 5,604 | 4,268 | 6,164 | 0.987 / 0.065 / 0.289 |
| Load 2,000 functions | 5,680 | 5,148 | 4,876 | 3.029 / 2.950 / 4.818 |
| Children with eight 64 KiB exports | 5,948 | 4,800 | 3,860 | 2.032 / 1.694 / 2.558 |

起動直後・初回・同じシェルでの再実行を分けた。macOS の表は現在の物理フットプリント、Linux の表は共有ページを按分した PSS。RSS とピークは各 CSV に別列で残した。配列の編集や関数の保持量は両 OS で改善した一方、連想配列と多数の変数は引き続き Bash より大きい。Linux の空シェルの大小関係も macOS と異なる。全テストの親プロセスをひとまとめに測ると、これらの差は分からない。

### Shared history, installed completions and cache decisions / 履歴・補完・キャッシュの採否

The next table uses **live RSS in KiB** after each operation, from a separate PTY or a shell waiting immediately after top-level source. Measurements used synthetic homes and journals. The first history row is the last of four external append checkpoints, ending with 12,532,124 bytes. A fresh terminal on exactly the same file used 7,200 KiB before and 7,184 KiB after. Five samples per shell. Older commands remain searchable from disk.

| Workload | Before RSS | After RSS | Bash RSS | Median ms, before / after / Bash |
|---|---:|---:|---:|---:|
| Long-lived terminal observing another writer | 16,592 | 7,184 | — | — |
| Latest journal row wider than 16 KiB, older suggestion visible | 23,056 | 7,120 | — | — |
| 1,024 functions with 16 scalar prefixes each | 7,296 | 5,504 | 7,968 | 2.966 / 2.808 / 5.720 |
| One 4 KiB prefix shared by 2,048 completion names | 12,160 | 3,424 | 7,232 | 1.559 / 0.598 / 0.875 |
| 256 calls building a 128-element array | 3,168 | 3,200 | 6,704 | 2.077 / 2.061 / 12.606 |
| Unmodified bash-completion with empty site directory | 6,448 | 6,240 | 9,024 | 4.273 / 4.271 / 10.657 |
| Same core with the actual Homebrew site directory | 23,232 | 20,560 | 14,064 | 10,843.288 / 24.157 / 38.547 |

The loading microbenchmarks used eleven rounds, or five with the actual Homebrew site directory. The installed 351,614-byte Zellij script accounted for the slow source. The standard reader could repeatedly parse an unfinished inner compound across its 128 KiB buffer. The wider probe verifies the complete unit and that an ordinary reader would have reached the same footer. A blanket 512 KiB source snapshot changed the behavior of self-modifying files. On the accepted path a 302 kB self-writing direct script still prints the replacement `NEW`, including when it appends the footer before the function definition. The full site's source p95 was 11,718.409 / 26.261 / 41.420 ms. On first use, all three returned exactly `attach` for `zellij att`. Median first/repeat callback times were 0.075/0.035 ms before, 0.066/0.034 ms after, and 2.073/2.006 ms for Bash (three rounds). [First-use checkpoints](native-2026-12-04-memory/site-first-use.csv)

On 100,000 entries the retained raw history window gave an old Ctrl-R hit in 0.541 ms median / 0.564 ms p95, versus 0.547/0.663 ms before. A rejected 256 KiB window on the same workload changed 0.620/0.744 to 1.277/1.442 ms in its own run. Recent hits changed from 0.124 to 0.803 ms with that prototype. Clean exec to visible prompt was 2.871/2.949 ms before, 2.676/2.876 ms after and 7.496/7.695 ms in Bash (31 rounds). First key echo was 0.027/0.028, 0.025/0.029 and 0.028/0.031 ms. With a 4 MiB journal the Tonari prompt medians were 3.592 and 3.610 ms.

Repeated arithmetic on very small packed arrays exposed a throughput cost that a single-edit memory sample missed. In 15 interleaved rounds, incrementing the middle of a three-record array 40,000 times under `set -a` took 13.677 ms on the baseline, 14.225 ms with in-place packed updates, 13.359 ms when converting only small numeric arrays to dense storage, and 78.722 ms in Bash. With `set +a`, the medians were 13.622 / 14.224 / 13.385 / 78.873 ms. A one-row counter and a two-row tail counter followed the same pattern. Every run printed 1040000. The size cutoff was exercised at 7/8/9 rows and 127/128/129 content bytes. Reproduce with the following script.

```bash
mapfile -t r < <(printf '%s\n' a 1000000 b)
set -a
for ((i=0; i<40000; i++)); do ((r[1]++)); done
printf '%s' "${r[1]}"
```

- Preserve the directory-completion cache and eval cache. Under mutation the directory cache discovers a new executable on the next lookup. Eval admits repeated short sources and caps the working set at 16 entries. For eight repeatedly evaluated strings with 2,048 commands each, promotion took about 3.5 ms and reuse about 1.4 ms. Bypassing those caches would move work back into typing or execution.
- Preserve the service-name order and duplicate aliases while pooling the strings. A maximum-length check avoids scanning even a very long unmatched prefix. The complete macOS list has 9,898 entries in both Tonari builds. GNU Bash reports 9,869 on this host. The shared `ssh` workload verifies its match. Environment-cache trials cover unchanged export bytes, a command prefix and a changed or unset export.
- The general associative array remains larger than Bash at 50,000 keys on both systems. Before enumeration Tonari holds one owned key per entry. Building the ordering cache can retain a second copy. Scalar variable tables and large sets of parsed functions also remain above Bash's footprint on these inputs. Custom small-string storage, a new hash table, 32-bit AST locations, paste/token buffer policies, and eliminating the lazy session copy for printf %n need separate evidence. The cache measurements here concern repeated shell operations and retained pages. They do not establish hardware L1/L2 hit rates. The figures above do not assume those proposals save memory.

長時間開いた端末の履歴、同じ定義を共有する補完、mapfile の局所更新では、保持量の削減を実測した。4 MiB の履歴先読みを小さくする試作は初回検索が遅いため見送った。Zellij は補完ファイルの読み込みと初回の候補取得を別々に測った。大量の連想配列や読み込んだ関数の常駐量は依然として改善対象である。

Native M1 executable size was 2,048,672 → 2,048,704 B (machine code 1,853,092 → 1,854,284 B). The revised file exceeds the 2,000,000 B maintenance guideline by 48,704 B and fits the 2,500,000 B hard limit. It links only libSystem and passes strict signature verification. SHA-256 is `385284c30db3855106786a8a3bf0a57145c835e71d08d65e75965731bd042a51`. The Linux amd64 cross-build passed static PIE and shared dependency checks and eight focused tests under translation. Linux distribution size and native amd64 performance were not measured here.

To reproduce, point `BEFORE` and `AFTER` at release-script executables built in separate worktrees and `REFERENCE` at the reference Bash. Set `CORE` to the installed bash-completion script and `SITE` to its supplemental completion directory. Omit the site directory to measure core initialization alone in the load harness.

```sh
python3 tools/bench_shell_memory.py "$BEFORE" "$AFTER" "$REFERENCE" --bash-completion "$CORE" --runs 9
python3 tools/bench_shell_memory.py "$BEFORE" "$AFTER" "$REFERENCE" --pty --runs 11
python3 tools/bench_shell_memory.py "$BEFORE" "$AFTER" "$REFERENCE" --probes --runs 7
python3 tools/bench_retained_memory.py "$BEFORE" "$AFTER" --history --runs 5
python3 tools/bench_retained_memory.py "$BEFORE" "$AFTER" "$REFERENCE" --bash-completion "$CORE" --compat-dir "$SITE" --runs 5
python3 tools/bench_shell_memory.py "$BEFORE" "$AFTER" "$REFERENCE" --bash-completion "$CORE" --compat-dir "$SITE" --only zellij-completion --runs 3
python3 tools/bench_history.py "$BEFORE" "$AFTER" --escaped --entries 100000 --runs 31
python3 tools/bench_startup.py "$BEFORE" "$AFTER" --bash "$REFERENCE" --runs 31
```

<a id="release-child-notifications"></a>

## 2026-12-04 · v0.2.2 child notifications / 子の終了通知

Physical Apple M1, macOS 27.2.1, GNU Bash 5.3.20, pinned nightly-2026-11-20. Both Tonari builds used the native release script. The worker PR at `63d1e0d` was 2,048,656 B. The release fix at `69e39bf` was 2,048,672 B (SHA-256 `aaf11f46224b1ac4a7216cc1686fac1fc78a188ff0c32342cc7681f076ecb8a4`). The published v0.2.1 macOS executable was 2,131,280 B. Timings include a fresh shell, the children and the final output. Order was shuffled in every round, using `--noprofile --norc -c`, `LC_ALL=C` and `PATH=/usr/bin:/bin`.

| Script, median / p95 ms | Worker PR | Release fix | Bash 5.3.20 | Trials per shell |
|---|---:|---:|---:|---:|
| 24 background children with a CHLD counter | 15.084 / 17.990 | 14.957 / 17.907 | 20.198 / 23.815 | 200 |
| Same 24 children, plain wait with no trap | 14.998 / 18.022 | 15.247 / 18.576 | 20.180 / 24.389 | 91 |
| 240 sequential foreground children with the counter | 252.802 / 262.071 | 252.152 / 266.455 | 402.197 / 520.506 | 21 |

The background burst printed 24 with empty stderr in 167/200 runs on the worker PR, 200/200 with the fix, and 188/200 with GNU Bash. Two Bash runs also emitted a trap-list warning. Every foreground trial printed 240. To reproduce the first row, pass the following script to each executable. The no-trap control drops the assignment and trap and prints `ok` after `wait`. For the foreground control use 240 iterations and omit the ampersand and final wait.

```bash
n=0
trap '((++n))' CHLD
for ((i=0; i<24; i++)); do /usr/bin/true & done
wait
echo "$n"
```

独立した24個の子を数える試験は修正前 167/200 回、修正後 200/200 回で24回の通知を確認した。順次実行する240個の子はすべてのシェルで全件一致した。トラップの中でさらに子を起動する対照例と、後続の `wait` で得られる終了値も別に確認した。[FIFO で順序を固定した回帰試験](compatibility.md#child-notifications-022)

The final runtime at `7b74bde` distinguishes explicit and bare wait targets while collecting their siblings. Its native executable was 2,048,672 B (SHA-256 `ce77ee0c9a16ec5d7700beda9cd405c5b372ceadd1c032ec91605904fea7b145`). Repeating the interleaved run with the same inputs gave the following results. The 24-child count with empty stderr was correct in 165/200 trials before the release fixes, 200/200 on the final runtime and 195/200 on Bash. The six explicit-wait and six bare-wait FIFO cases are in the shell integration suite.

| Script, median / p95 ms | Worker PR | Final runtime | Bash 5.3.20 | Trials per shell |
|---|---:|---:|---:|---:|
| 24 background children with a CHLD counter | 14.755 / 15.349 | 14.774 / 15.488 | 19.915 / 20.706 | 200 |
| Same 24 children, plain wait with no trap | 14.801 / 24.419 | 14.809 / 24.456 | 19.851 / 32.447 | 91 |
| 240 sequential foreground children with the counter | 246.853 / 272.586 | 247.129 / 276.927 | 394.207 / 513.204 | 21 |

引数あり・なしの待機対象を区別した最終版でも、独立した子24個の通知は200回すべてで一致した。M1 の実行ファイルは 2,048,672 B。3種類の入力の中央値は修正前と同等だった。

<a id="worker-distribution-size"></a>

## 2026-12-04 · Worker notifications and code size / ワーカー通知と配布サイズ

The baseline is the size branch at `0235605` (PR 76). The candidate is `0f9a794` with a unit fixture added at `3520c5d`. The hosted runs identify `3f78976`, which adds only benchmark-driver changes to `0f9a794`. Each revision used the nightly-2026-11-20 distribution script. macOS and generic amd64 trained separate PGO profiles for each build. Linux arm64 used its shipping profile without PGO. Values below count the complete executable and its machine-code section in bytes. Linux amd64 uses the generic CPU baseline. The Linux builds passed static PIE and shared-dependency checks. The physical M1 build passed strict code-signature verification and links only libSystem. [Native builds, maps and PTY samples](https://github.com/sanohiro/tonari-shell/actions/runs/47212697598)

| Native host | File before → after (B) | Change (B) | Machine code before → after (B) |
|---|---:|---:|---:|
| Physical Apple M1, macOS 27.2.1 | 2,081,600 → 2,048,656 | −32,944 | 1,890,292 → 1,849,452 |
| Hosted Apple M1, macOS 15.8.2 | 2,081,600 → 2,032,128 | −49,472 | 1,890,300 → 1,849,780 |
| Linux generic amd64 | 2,801,656 → 2,753,112 | −48,544 | 2,566,105 → 2,517,741 |
| Linux arm64 | 2,752,888 → 2,674,208 | −78,680 | 2,529,624 → 2,451,120 |

The physical M1 is 48,656 B above the macOS maintenance guideline and the hosted M1 is 32,128 B above. The generic amd64 build is 53,112 B above its guideline. The per-host training and Mach-O segment alignment affect final file size. On the physical M1, packaging these binaries via `tools/packaging/package.sh` produced tarballs of 1,333,309 and 1,310,347 B. The extracted executable matched the measured candidate by SHA-256 and the installed entry point printed 42 for an array arithmetic check. The local link map attributed 19,096 B to names containing `::mpmc` or `::mpsc` before the change and zero after. The generic amd64 map attributed 33,985 fewer bytes to the standard library and 16,432 fewer to the editor. Inlined code is counted in its caller.

| Operation, median / p95 ms | Before | After |
|---|---:|---:|
| M1, clean exec through visible prompt (15 samples) | 3.002 / 3.237 | 2.876 / 3.354 |
| M1, Ctrl-R, 100,000 history entries (15) | 1.418 / 1.826 | 1.442 / 1.833 |
| M1, Tab, 10,000 files (15) | 4.090 / 4.553 | 4.074 / 4.774 |
| M1, first Tab across 12 directories, one match (61) | 5.360 / 8.139 | 5.396 / 8.047 |
| M1, same case with shell order reversed (41) | 5.909 / 9.461 | 5.789 / 9.114 |
| Hosted M1, first Tab across 12 directories (21) | 8.203 / 14.600 | 7.251 / 13.788 |
| Generic amd64, first Tab across 12 directories (25) | 1.850 / 2.498 | 1.922 / 2.647 |
| Generic amd64, first hint for oldest local entry among 32,000 (25) | 0.167 / 0.193 | 0.159 / 0.180 |
| Linux arm64, first Tab across 12 directories (17) | 1.632 / 1.703 | 1.667 / 1.758 |

With 75 interleaved M1 samples, a single typed character was visible in 0.043 / 0.069 ms (median / p95). Two labels for the identical baseline executable measured 0.044 / 0.065 and 0.047 / 0.076 ms. The visible M1 prompt, history search and 10,000-file Tab medians for GNU Bash 5.3.20 were 7.893, 3.565 and 8.074 ms. The 12-directory shorthand is a Tonari feature. With 64 directories and 83,200 files, a repeat with every file matching took 50.92 → 50.23 ms and a sparse match took 27.55 → 30.49 ms. In an earlier pass those medians were 43.72 → 45.38 and 27.38 → 27.68 ms. A quiet ABBA repeat used 40 session medians per binary, with three Tabs per session. The sparse result was 20.151 / 21.437 → 20.248 / 21.832 ms and the all-match result was 36.455 / 38.023 → 36.314 / 38.129 ms (median / p95). The paired median changes were +0.141 and −0.127 ms. Linux's smaller 12-directory run also increased slightly. Generic amd64 running-shell controls were 4.986 → 4.994 ms for functions and 5.612 → 5.587 ms for printf.

The source and diff reviews exercised the interval between a slow stat, an editing key and fork. The candidate displayed the edit in 1.23 ms during a 100 ms lookup. Submitting the background child through visible confirmation of its exit status took 105.03 ms with the lookup pending and 1.19 ms once released. With worker creation failing after zero, one or two successful spawns, and with all three successful, the PTY still accepted the same argv. A worker held after its directory scan also allowed a queued edit before release. For both FIFO directions a child exited with status 7 while the shell was opening the FIFO. With an injected gap immediately before the syscall, Tonari displayed the CHLD trap once before the peer opened (44.34 / 45.20 ms for the two directions). After connecting the peer the test observed the child's wait status of 7. Bash 5.3.20 waited for the peer in this forced ordering. Host-toolchain tests check zero workers, notifications preceding the wait and notification during unwinding.

### Other proposals / ほかの試作

The M1 control replayed the saved baseline profile byte for byte. The component screens each changed one design on that same source and profile. The final combined build and the macOS unwind trial trained independently. Deltas below are against the M1 control. Each row is a separate build.

| Trial | File Δ B | Machine code Δ B | Observation |
|---|---:|---:|---|
| Shared completion and editor worker body | −16,416 | −28,064 | Removed all production channel specializations |
| Shared input-wait predicate only | −32 | −2,424 | Kept with the workers after measuring them together |
| Shared cold pathname index comparator | +16 | −312 | 40,000-name glob 73.610 → 71.658 ms median, p95 76.965 → 82.328 |
| Here-document ordering and borrowed binding keys | 0 | +620 | 150 binding listings 45.021 → 44.193 ms |
| Finished process-substitution PIDs in a hash map | +16,496 | +3,604 | Waiting on 64 substitutions returned the same status sum, 46.929 → 46.972 ms |
| Five string sets using hash tables | +16,464 | +2,288 | 1,000 traced functions 5.266 → 5.244 ms |
| One value type for two history path caches | 0 | +144 | The directory-kind cache also acquired the larger value layout |
| Command hash with sorted display views | +16,496 | +5,416 | Twenty listings of 512 entries slowed from 7.397 to 8.270 ms |
| macOS `-Cforce-unwind-tables=no` | 0 | +912 | Compact unwind stayed at 15,016 B |

The original Gemini estimate described a different source revision. On PR 76 the standard slice-sort symbol total was 5,764 B. The cold comparator reduced this subset to 4,736 B, while the entire file grew by 16 B. Here-document storage guarantees body start order, so the prototype ordered by both closer and start to preserve ties. Alias hints use the ordered map's lower bound on every matching prefix. Replacing it with a hash table would also need an efficient prefix index. [Independent Linux trial builds](https://github.com/sanohiro/tonari-shell/actions/runs/47213220683)

A second native generic-amd64 run rebuilt eight sources. The same baseline was 2,813,528 B (+11,872 B vs the first training). The accepted worker changes still saved 51,168 B of file and 50,952 B of machine code. Relative to this second baseline, the finished-PID hash, binding/here-document changes, cold comparator and path-cache trials saved 14,272, 11,680, 13,408 and 4,832 B of file. The string sets grew by 13,856 B. With the cold comparator the 40,000-name glob in a running shell took 34.763 → 35.181 ms (p95 38.498 → 36.074). Binding copy took 4.575 → 4.604 ms. These samples include changes in the training data as well as changes in the source. [Native profiles and timing for each trial](https://github.com/sanohiro/tonari-shell/actions/runs/47213220683) · [Generic amd64 replay with one baseline profile and a same-source control](https://github.com/sanohiro/tonari-shell/actions/runs/47217179237)

配布条件で比較し、macOS と amd64 は基準版・採用版を個別に PGO 学習、Linux arm64 は通常の PGO なしの設定でビルドした。実機 M1 で 32,944 B、汎用 amd64 で 48,544 B、arm64 Linux で 78,680 B 縮んだ。打鍵と fork は低速なファイル照会中にも確認した。12 ディレクトリの Tab は M1 で試行順を逆にすると中央値の前後関係が入れ替わり、Linux では 0.035〜0.072 ms 増えた。M1 の固定プロファイルでの試作では、標準ソートのシンボルを減らしても配布ファイルはほぼ同じで、コマンドハッシュの変更では一覧が遅くなった。amd64 の再学習では PID 表やソート単独でも削減が出たが、同じ基準ソースの2回の学習でも全体が 11,872 B 動いた。ワーカー案での削減は2回とも約5万バイトだった。macOS のアンワインド指定を変えた版は再学習しても該当セクションが同じ大きさだった。

Build both revisions on the same host. For the editor suite install pyte 0.8.2 in the benchmark Python environment. Set `BEFORE` and `AFTER` to the two executable paths and `BASH_REFERENCE` to GNU Bash.

```sh
OUT=$(mktemp -d)
BENCH_RUNS=15 BENCH_EDITOR_CONTROL_RUNS=75 bash tools/ci/size-performance.sh "$BEFORE" "$AFTER" "$BASH_REFERENCE" "$OUT"
python3 tools/bench_completion.py "$BEFORE" "$AFTER" --branches --runs 61
python3 tools/bench_completion.py "$AFTER" "$BEFORE" --branches --runs 41
python3 tools/bench_history.py --local-hints --entries 8000 32000 --runs 25 "$BEFORE" "$AFTER"
cargo test --locked thread_completion
```

<a id="v021-compact-distribution"></a>

## 2026-12-03 · Shrinking the v0.2.1 executable / 配布バイナリの縮小

Apple M1, macOS 27.2.1, pinned Rust nightly-2026-11-20, GNU Bash 5.3.20. Measurements count signed or stripped executables, including padding. The published v0.2.1 binaries were 2,131,280 B on macOS and 2,860,312 B for Debian amd64. Rebuilding the tag with the recorded M1 profile produced 2,147,808 B. The trainer, host linker and file alignment matter when comparing the two numbers.

| Physical M1 trial | File B | Machine code B | Observation |
|---|---:|---:|---|
| v0.2.1, recorded native profile | 2,147,808 | 1,947,276 | Control for fixed-profile trials |
| Final crate at `-Oz`, same profile | 1,800,608 | 1,608,360 | Arithmetic +19%, functions +30%, printf +50%; compiler reported profile mismatches |
| Whole build and trainer at `-Oz` | 1,965,552 | 1,767,392 | Defining 2,000 functions still took 1.578 vs 1.275 ms, printf 4.350 vs 3.701 ms |
| Conservative PGO machine outlining, threshold 8 | 2,020,064 | 1,801,304 | Associative join +20% in the screen |
| Apply LLVM minsize to all recorded Rust functions | 1,850,128 | 1,643,216 | Longer function and printf workloads |
| One evaluator for owned and borrowed statement streams | 2,147,792 | 1,940,940 | Saved 16 file bytes, with slower repeated small array edits |
| Compact standard library with its own native training | 2,081,584 | 1,884,748 | Exposed large collation and completion-index costs |
| Compact build with byte-prefix sorting, locale-run merging and direct regional-date slices, first integrated build | 2,081,600 | 1,887,980 | 723 shell tests, 6 platform skips |

The fixed-profile measurements changed only the final rustc invocation with a private wrapper. Other probes tested cold-call inlining, function merging, machine-outliner thresholds 16–192, tail merging, homogeneous prologues, hot/cold splitting, a smaller dependency profile, Mach-O LLD identical code folding and MIR optimization level 4. Cold-call tuning and early merging produced the baseline byte count. Hot/cold splitting grew the file to 2,182,000 B; MIR level 4 reached 2,312,352 B. `-Zbuild-std-features=optimize_for_size` changes the standard library and needs its own training profile. A replay of the old profile made arithmetic appear 38% slower, while independently training the compact library gave 1.941 vs 2.030 ms in the same screen. Some exploratory builds ran alongside compilation. Use native release comparisons for acceptance.

| M1 operation, median ms | Base | Compact sort before tuning | Tuned trial | Runs per binary |
|---|---:|---:|---:|---:|
| UTF-8 glob, 4,096 names, one expansion | 4.881 | 6.944 | 4.876 | 25 for tuned comparison, 15 for initial trial |
| Same expansion eight times | 18.879 | 20.340 | 18.904 | 25 / 15 |
| UTF-8 glob, 40,000 mixed names | 88.341 | 96.532 | 86.686 | 25 / 15 |
| Second Tab, shuffled 10,000-word definition | 1.248 | 1.636 | 0.602 | 23 / 13 |

The tuned columns use interleaved samples with the base. The earlier trials ran separately. Each mixed-name run compares the complete argv with Bash. The completion benchmark checks the visible completion. The Linux date check compared 336 locales × 31 fields × 3 epochs with v0.2.1, including empty fields, multibyte strings and the French date-time override. All 31,248 outputs matched; SHA-256 of the NUL-separated values was `83c869014d63a3e7ea4e3eb9caf62f3fbf48078ce5b7c87a43128f2d12d05501`. With the same generic amd64 training profile the date packing alone reduced read-only data by 6,400 B and the complete static PIE by 6,464 B. The x86-64 cross-build supplied layout and output checks. A native generic-amd64 trial of the compact library saved 51,136 B including 51,149 B of machine code. [Native Linux size, timings and PTY](https://github.com/sanohiro/tonari-shell/actions/runs/47112148277)

Separate native builds tested progressively more aggressive compiler profiles with their own training. Both executables in each comparison used the same native host and the same CPU baseline. The generic amd64 target is the Debian package baseline.

| Rejected profile | macOS file, before → after (B) | Linux amd64 file, before → after (B) | Native reason |
|---|---:|---:|---|
| More outlining with compact std | 2,131,280 → 1,982,704 | 2,854,552 → 2,737,432 | Hosted macOS array/extglob 4.459 → 5.161 ms and function definitions 1.164 → 1.304 ms. [Native run](https://github.com/sanohiro/tonari-shell/actions/runs/47114392036) |
| Size-oriented code generation | 2,131,280 → 1,932,032 | 2,858,616 → 2,615,576 | amd64 printf 3.286 → 3.938 ms and functions 3.755 → 4.364 ms. [Native run](https://github.com/sanohiro/tonari-shell/actions/runs/47114819910) |
| Most aggressive size profile | 2,131,280 → 1,721,984 | 2,857,848 → 2,467,192 | amd64 printf 5.328 → 7.878 ms and functions 5.299 → 6.819 ms. macOS printf 3.007 → 4.899 ms. [Native run](https://github.com/sanohiro/tonari-shell/actions/runs/47117297359) |

The M1 review exercised the default and explicit completion order, a changed IFS, a common byte prefix containing NUL in a unit fixture, and inputs in ascending, descending and shuffled order. A callback and a literal definition both reached the sorted-list path. It also measured four expansions of `/usr/share/man/man*/*` and repeated lengths of an 8,192-character multibyte variable. The initial compact build took 40.71 vs 35.32 ms on the directory control and about 9.7 vs 8.0 ms on the Unicode control. The revised runs and UTF-8 count brought these to 35.21 and 8.3 ms respectively. In another PTY trial, the borrowed-word implementation reduced the second Tab on 16,384 shuffled entries with sixteen distinct matches from 0.721 to 0.546 ms (15 interleaved samples per shell). A first implementation kept capacity for all 16,384 offsets even for sixteen adjacent groups. The final boxed slice uses 256 bytes for that cached index.

速度条件を外すと、Linux amd64 は次の削減目標の 250 万バイトを下回る。起動済みシェルの `printf` と関数呼び出しがそれぞれ 48%、29% 遅くなったため、その設定は見送った。補完は初回・索引作成時・索引作成後を区別し、重複が多い定義では保持メモリも調べた。

For the independently trained candidate at `8cf62f3`, the **physical M1** executable occupied **2,081,600 B**, with **1,889,112 B** of machine code. This is 49,680 B smaller than the installed v0.2.1 package. For **generic Linux amd64**, the two builds on the same runner were **2,859,672 → 2,804,312 B** (−55,360), with text **2,617,712 → 2,568,758 B** (−48,954). Linux arm64 static PIE measured **2,803,896 → 2,752,760 B** (−51,136) and text **2,574,232 → 2,529,496 B** (−44,736). All Linux binaries passed the static PIE and shared-dependency checks. [Native sizes, maps and timing artifacts](https://github.com/sanohiro/tonari-shell/actions/runs/47119622824)

| Visible action or verified script | Published macOS v0.2.1 → candidate, physical M1 | Rebuilt v0.2.1 → candidate, generic amd64 |
|---|---:|---:|
| Clean interactive startup through visible prompt, median ms | 3.160 → 3.116 | 0.528 → 0.537 (full suite) |
| Ctrl-R in 100,000 history entries, median / p95 ms | 1.319 / 1.933 → 1.308 / 1.958 | 0.948 / 0.981 → 0.947 / 0.999 |
| First Tab among 10,000 files, median / p95 ms | 3.788 / 4.058 → 3.779 / 3.970 | 1.466 / 1.494 → 1.471 / 1.511 (full suite) |
| First indexed search, shuffled 10,000 words, median / p95 ms | 0.604 / 0.639 → 0.494 / 0.763 | 1.336 / 1.533 → 0.928 / 0.955 |
| UTF-8 glob, 40,000 names, median / p95 ms | 84.905 / 93.437 → 82.794 / 94.368 | 27.445 / 27.712 → 27.487 / 28.015 |
| Repeated printf, started shell, median / p95 ms | 3.511 / 3.684 → 3.285 / 3.430 | 3.929 / 4.066 → 3.924 / 4.005 |
| Function calls, started shell, median / p95 ms | 4.512 / 4.699 → 4.590 / 4.803 | 3.969 / 4.248 → 3.840 / 3.924 |

The physical M1 ran 19 interleaved samples, the targeted amd64 job 31. The M1 shuffled-word index reached the visible result sooner at the median, while its p95 increased. Subsequent searches had matching 0.035 ms medians. On a presorted 10,000-word definition the second Tab took 0.178 → 0.209 ms. Checking ascending and descending order while collecting the borrowed words reduced the median from 0.216 to 0.181 ms in the follow-up 35-sample trial. The tabulated full-suite Linux prompt and file Tab use the previous borrowed-word revision. Both builds still exceeded the maintenance guidelines of 2,000,000 B on macOS and 2,700,000 B on amd64. CI also measures both executables under the ordinary PR CPU settings. [Broader native controls for the borrowed-word change](https://github.com/sanohiro/tonari-shell/actions/runs/47119025489)

The release candidate at `8cf62f3` passed 123 Rust tests and ran 723 shell integration cases on the physical M1 with GNU Bash 5.3.20 (six platform skips). `cargo fmt --all --check`, `cargo clippy --locked --all-targets -- -D warnings` and `codesign --verify --strict` succeeded. `otool -L` reported only `/usr/lib/libSystem.B.dylib`. The scope of the independent review included related completion callers. Its APFS observation about the enumeration order of `compgen -f` also reproduces on the release tag.

The one-pass implementation at `642a79a` rebuilt to **2,081,600 B** on the physical M1 with **1,889,768 B** of machine code (SHA-256 `dbde7e91c51317dd75e688305abdd60a55628caeffd32218a4b2c7a9119c0044`). Against the installed v0.2.1 package, clean exec to prompt was 3.192 → 3.183 ms (41 trials), and the static 10,000-word indexing Tab was **0.184 / 0.213 → 0.177 / 0.200 ms** in order and **0.617 / 0.718 → 0.472 / 0.527 ms** shuffled (median / p95, 31 trials). In 23 interleaved trials, started functions took 4.396 → 4.325 ms, printf 3.499 → 3.258 ms and the 40,000-name glob 79.789 → 78.585 ms. The independent reviewer checked 32 first/reused previews through order changes, prefix filters, live IFS and explicit declaration order. This build passed the same Rust, shell, lint, linkage and signature checks. [One-pass source on all three native package targets](https://github.com/sanohiro/tonari-shell/actions/runs/47121369116)

An additional prototype shared the cleanup for 26 discarded parser tokens. A replayed profile suggested a 33,040 B reduction on M1, but independent training changed machine code by only −2,972 B and left the file at 2,081,600 B in both builds. Generic amd64 saved 17,504 B, but the time to define 2,000 functions increased from 1.545 / 1.571 to 1.584 / 1.658 ms (median / p95, 27 trials). We kept the existing parser. [Parser experiment](https://github.com/sanohiro/tonari-shell/actions/runs/47120415968)

この版では順序判定と読み取りを一度に行う。実機 M1 の配布条件で 2,081,600 バイトになり、公開済み v0.2.1 より 49,680 バイト小さい。整列済み 1 万語の索引作成は中央値 0.184 → 0.177 ms、順を混ぜると 0.617 → 0.472 ms。さらに構文トークンの解放を共有する案まで試したが、再学習後の M1 でファイルが縮まず、amd64 で関数定義が遅くなったため採用を見送った。

The final source at `76ae401` uses the default-IFS field iterator directly when indexing. The existing eligibility check already requires the default separators. A custom IFS still selects the live field splitter when the first Tab displays its matches. On generic Linux amd64 the preceding implementation's ordered indexing Tab took 0.303 → 0.340 ms against its control. In the final paired run this was **0.258 / 0.282 → 0.258 / 0.297 ms** and shuffled indexing **1.374 / 1.412 → 0.971 / 1.080 ms** (median / p95, 31 trials). The generic executable changed from **2,860,920 to 2,807,448 B**, including **2,618,942 → 2,571,875 B** of machine code. Function calls took 4.910 → 4.904 ms and printf 5.551 → 5.551 ms. On native Linux arm64, file size was **2,803,896 → 2,752,888 B**, machine code **2,574,232 → 2,529,624 B**. Ordered indexing was 0.342 → 0.353 ms median (p95 0.405 → 0.372 ms) and shuffled indexing 1.320 → 0.754 ms. [Final package-baseline builds and complete PTY samples](https://github.com/sanohiro/tonari-shell/actions/runs/47123033198)

On the physical M1 the final executable was **2,081,600 B**, with **1,887,540 B** of machine code. The 10,000-word index took **0.181 / 0.198 → 0.163 / 0.181 ms** for ordered words (39 trials) and **0.603 / 0.619 → 0.455 / 0.483 ms** shuffled (23 trials). Published-package bytes and exact final PR archive comparisons are also recorded on [PR 76](https://github.com/sanohiro/tonari-shell/pull/76).

最終版では索引を作成できる条件で `IFS` が既定だと既に分かっているため、既定の区切り処理を直接使う。Linux amd64 で整列済み 1 万語の索引作成は公開版相当と同じ中央値 0.258 ms、未整列では 1.374 → 0.971 ms。arm64 Linux の整列済み索引は 0.342 → 0.353 ms で、p95 は 0.405 → 0.372 ms だった。異なる IFS や明示的な候補順は、実際の Tab 表示と Enter で確定する引数を照合した。

Reproduce with two checkouts, one at `v0.2.1`. Run `tools/build-release.sh` in each and set `TONARI_AMD64_BASELINE=generic` on Linux amd64. Pass the returned file paths as `BEFORE` and `AFTER` below. The PTY harness uses pyte 0.8.2.

```sh
bash tools/ci/size-performance.sh "$BEFORE" "$AFTER" "$BASH_REFERENCE" "$OUT"
python3 tools/bench_scripts.py "$AFTER" --previous "$BEFORE" --bash "$BASH_REFERENCE" --timing started --runs 25 --case glob-utf8-large --case glob-utf8-large-repeat --case glob-utf8-mixed-40k
python3 tools/bench_completion.py "$BEFORE" "$AFTER" --bash "$BASH_REFERENCE" --runs 23 --reuse-words --shuffled
```

<a id="release-contract-controls"></a>

## 2026-12-03 · Public behavior controls / 公開済みの挙動の確認

Apple M1, macOS 27.2.1, arm64. The previous release candidate and the corrected candidate used the same profile from native training at `a7b8f50`. GNU Bash was 5.3.20. Times are milliseconds for a fresh process including the indicated workload. One warmup preceded nine shuffled blocks.

| Workload | Earlier candidate | Corrected candidate | Bash |
|---|---:|---:|---:|
| Unquoted positional operand, 2,000 iterations | 4.902 | 5.155 | 11.319 |
| Quoted here-document, 512 lines | 4.194 | 3.916 | 7.000 |
| Read group count 2,000 times | 4.571 | 4.503 | 9.695 |
| Expand a complete date prompt 512 times | 4.542 | 4.373 | 8.621 |

Run each executable with `--noprofile --norc -c`. The first workload sets `IFS=:; set -- 'a:b' 'c d'; unset v` and repeats `: ${v:-$@}`. A function that counts its arguments verifies that the corrected shell produces three fields. The here-document uses `: <<'MARK'` with 512 copies of the line `0123456789abcdefghij`. The group loop assigns `n=${#GROUPS[@]}`; the prompt loop uses `p='\D{literal %%}'; x=${p@P}`. We retained the positional change to preserve the published field boundaries. The local macOS executable changed from 2,147,808 to 2,131,296 bytes.

位置引数は実際の引数境界を優先した。512行の通常のヒアドキュメント、グループ件数、閉じた日付書式も同じ実機で起動から終了まで計測した。未完の書式、本文中に閉じ括弧を含む行、グループ要素を削除した後の動作は別の回帰試験で確認した。

<a id="release-alias-timing"></a>

## 2026-12-03 · Backquote alias lookup in the 0.2.1 candidate / 0.2.1 候補のエイリアス検索

Apple M1, macOS 27.2.1 arm64, Bash 5.3.20, C locale. Each shell sourced a script defining N single-line aliases and `alias hit='printf ok'`. A function captured the output of the backquoted command 180 times. Each run printed exactly `ok` and returned zero with empty stderr. Nine shuffled blocks after a warmup include script startup and alias definition. The initial and fixed release candidates shared a PGO profile. They measured 2,147,808 and 2,131,296 bytes respectively.

| Aliases and backquoted command | Previous main (ms) | First candidate (ms) | Fixed (ms) | Bash (ms) |
|---|---:|---:|---:|---:|
| 16, `hit` | 4.692 | 4.890 | 4.403 | 154.681 |
| 512, `hit` | 4.815 | 5.948 | 5.622 | 159.117 |
| 4,096, `hit` | 6.029 | 10.560 | 6.140 | 150.049 |
| 16,000, `hit` | 11.650 | 30.753 | 12.902 | 187.587 |
| 4,096, `printf ok` | 7.073 | 6.592 | 6.349 | 170.588 |

To reproduce, write `shopt -s expand_aliases` to a script and generate the definitions on the next line with `print("alias " + " ".join(f"a{i:05d}='printf ok'" for i in range(N)))` in Python. Append the following four lines and run each shell with `--noprofile --norc script`. For the control, put `printf ok` between the backquotes.

```bash
alias hit='printf ok'
f() { v=`hit`; }
for ((i=0;i<180;i++)); do f; done
printf %s "$v"
```

16,000件のエイリアスを定義して180回実行した中央値は、最初の候補の 30.753 ms から 12.902 ms に短縮した。定義時に改行を含む件数を記録するため、毎回の全件走査がなくなった。表は同一プロファイルで計測したローカル候補で、配布パッケージのサイズは最終のネイティブ CI で別途確認する。

<a id="launch-status-speed"></a>

## 2026-12-03 · Process launches and shell suite workloads / プロセス起動と既存試験の高速化

Apple M1, macOS 27.2.1 arm64, GNU Bash 5.3.20. The launch baseline was `76ee0d0`, the first process change `34240bf`, the pre-optimization evaluator `565a14a` and the reviewed runtime `7026f6b`. Each block shuffled the release executables, checked process status and both streams, then recorded elapsed wall time from launch to exit. The first of ten blocks warmed the caches. Startup uses the median of eight launches within each block. The two capture controls ran in a separate rotation. [All 16 primary workloads, the capture control and individual samples](compatibility/suite-speed/native-ms.tsv) · [Exact scripts](compatibility/suite-speed/workloads.json)

| Operation, median milliseconds | Tonari comparison | Reviewed Tonari | Bash |
|---|---:|---:|---:|
| Start and run `:` | 3.70 | 3.85 | 8.63 |
| One pair of parentheses, 20 iterations | 16.23 | 16.15 | 23.05 |
| Eight adjacent pairs, 20 iterations | 86.24 | 15.29 | 22.92 |
| 12 plain-text executable launches with a command-hash entry | 33.32 | 34.93 | 18.89 |
| Repeated `eval` with one quoted `<`, 2,048 iterations | 8.07 | 5.25 | 23.92 |
| Same with `>` | 5.25 | 5.41 | 23.80 |
| Quoted dynamic `case` pattern, 32 KiB subject, 1,024 iterations | 6.81 | 3.94 | 60.46 |
| 16 dynamic `case` arms, no match | 52.46 | 17.00 | 37.29 |
| 16 dynamic arms, last matches | 55.96 | 19.45 | 44.21 |
| 16 literal arms, no match | 7.70 | 8.05 | 32.13 |
| 16 dynamic bracket patterns, no match | 61.66 | 21.98 | 40.21 |
| Two alternating compiled patterns, 48,000 comparisons | 33.50 | 25.57 | 107.51 |

The first four comparison cells are the pre-audit baseline and the remaining cells are the evaluator at `565a14a`. Eight adjacent wrappers go from eight forks to one. The first process change took 15.38 ms on that workload. The unchanged startup control ranged from 3.50 to 4.01 ms before and 3.48 to 3.99 ms on the reviewed build. Case matching now borrows an ordinary stored scalar, tests simple stars directly and reuses compiled matchers for complex patterns. A separate compile counter verified two compilations in eight alternating checks and one for a stable pattern. Optimizing for a single stable pattern alone had caused eight compilations for the alternating control.

The intermediate literal-input capture took 53.71 ms for 25 `v=$(/bin/cat <sample)` operations, the reviewed version 70.50 and Bash 78.58. A child inspecting its PPID disproved the intermediate shortcut. In the separate baseline rotation, file redirection measured 96.20 / 84.62 / 97.42 ms and a here-string measured 31.61 / 47.39 / 69.08 ms (pre-audit / reviewed / Bash). The here-string slowdown pays for its required parent. Repeated plain-text executable launch, which now preserves the command hash, still exceeds Bash time. Small, homogeneous regular-file reads improved with an adaptive refill, but alternating 16-byte and 4 KiB lines slowed from 45.03 to 51.92 ms. The shipping refill stays at 4 KiB. The format-cache proposal for `printf` offered little benefit in a multi-argument control, with 10.49 ms for 100 times 2,048 arguments and 10.09 ms for the specialized newline format.

| Distribution artifact, same target-specific PGO profile for both builds | Before bytes | Reviewed bytes | Difference | Machine code before → reviewed |
|---|---:|---:|---:|---:|
| macOS arm64 | 2,114,704 | 2,131,232 | +16,528 | 1,914,348 → 1,930,012 |
| Linux x86-64-v3 static musl PIE | 2,753,304 | 2,780,792 | +27,488 | 2,512,217 → 2,539,847 |

Both files exceed their maintenance guidelines. Added paths cover script-image state handoff, process ownership, status propagation and live pattern reuse. The macOS release links only libSystem. The Linux ELF has static PIE flags and no interpreter or shared dependency. Both builds reused the same profile per target, with stale-counter warnings for changed functions. Linux x86-64 was emulated for functional tests. [Suite coverage, reproduction and timing limits](compatibility/suite-speed/)

8重の括弧を20回実行した中央値は 86.24 → 15.29 ms。動的な16分岐の不一致は 52.46 → 17.00 ms、単一の `<` を含む `eval` の2,048回反復は 8.07 → 5.25 ms。いずれも M1 実機で、起動から終了まで同じ入力・出力・終了状態を確かめた。リダイレクト付きコマンド置換では外部プロセスの親 PID を優先し、ヒアストリング25回で 31.61 → 47.39 ms。空起動の測定範囲は重なり、shebang のないテキストの連続起動は Bash より遅い。配布サイズは両対象で増え、Linux の経過時間は実機との速度比較には用いていない。

<a id="invocation-dynamic-variables"></a>

## 2026-12-03 · Invocation and dynamic variable access / 起動と動的変数の参照

Apple M1, macOS 27.2.1 arm64, GNU Bash 5.3.20 with the same temporary working directory, HOME, PATH and C locale. All Tonari builds used the same distribution release options and pinned PGO input. The three Tonari measurements are the signal-audit result (8c625bc), the first invocation/variable fix (0848ae8), and the reviewed revision (76ee0d0). The distribution profiles were reused across revisions with the usual LLVM warnings for functions whose control flow changed.

| Operation, milliseconds, median [min–max] | Before | First fix | Reviewed | Bash |
|---|---:|---:|---:|---:|
| Start, `--noprofile --norc -c :` | 4.187 [3.456–4.692] | 4.092 [3.480–5.250] | 3.929 [3.519–5.766] | 9.459 [8.703–10.191] |
| Same, 512 extra environment names and PS2 | 4.920 [3.927–6.888] | 4.870 [4.174–5.878] | 4.645 [3.898–5.751] | 10.166 [9.231–11.670] |
| Startup with 48 pairs of `-O nullglob +O nullglob` | 4.435 [3.575–4.790] | 4.426 [3.676–5.823] | 4.175 [3.604–4.843] | 9.590 [8.646–11.323] |
| 12,000 reads of exported BASH_SUBSHELL in one shell | 2.320 [2.265–2.436] | 7.911 [7.785–8.470] | 8.310 [8.066–8.751] | 16.483 [16.129–17.352] |

For the startup rows, call `subprocess.run([shell, "--noprofile", "--norc", *args], cwd=workdir, env=env, capture_output=True, timeout=3)`, time start to exit with `perf_counter_ns`, and check status 0, stderr empty and the expected stdout at each launch. Use `args=["-c", ":"]` for rows one and two. For row two add `PS2=more` and `START_0=v` through `START_511=v`. For row three use `args=["-O","nullglob","+O","nullglob"]*48+["-c","shopt -q nullglob; echo $?"]` and check `1\n`. Rotate the order of the four shells for 12 blocks. Discard the first block, retain the per-shell median of 12 launches in each remaining block and report the median and range of those 11 values. For the running-shell test use `tools/bench_scripts.py::sample` with `started=True`, the same shell rotation, once per block. The script is `export BASH_SUBSHELL; for ((i=0;i<12000;i++)); do v=$BASH_SUBSHELL; done; echo "$v/$i"`, expecting `0/12000`.

The first fix used the general unset operation to hide imported prompts and allocated synthetic builtin argv for every named shopt request. The retained implementation masks each known prompt directly and shares the builtin's option setter without rebuilding and parsing argv. Top-level reads of the old snapshotted variable were much cheaper, but its value was wrong in a subshell. The corrected workload is 0.50× Bash time. Startup timings are end-to-end figures; their ranges overlap.

A second interleaved run with 2,048 extra environment names yielded 6.521 [5.907–6.995] ms on the first fix and 5.997 [5.412–7.162] on the reviewed build. Before the audit this was 6.032 [5.657–6.456], Bash 12.087 [11.272–12.597]. Repeating the 48 shopt pairs in that run gave 4.499 [3.959–4.713] and 4.447 [4.010–4.825] for first and reviewed respectively. The timing evidence is stronger for avoiding the environment sort as the input grows.

| Distribution file, bytes | Before | Reviewed | Change |
|---|---:|---:|---:|
| macOS arm64, whole file | 2,098,192 | 2,114,704 | +16,512 |
| macOS arm64, machine code | 1,902,172 | 1,914,348 | +12,176 |
| Linux x86-64 static PIE, whole file | 2,749,368 | 2,753,304 | +3,936 |
| Linux x86-64 static PIE, machine code | 2,508,257 | 2,512,217 | +3,960 |

Both files exceed the maintenance guidelines. The increase accompanies the added option ordering and binding/descriptor lifetime rules. `otool -L` showed only libSystem. The Linux build passed the static PIE and shared-dependency checks. Linux execution used x86-64 emulation and supplied functional results only. Relative to the signal-audit baseline, all 29 failing subtests across 16 methods and the eight skips remained. These affected clocks, globbing, file descriptors and limits, script monitor mode, an edited read, parameter transformations and the accounting of child CPU time. The 15 new methods passed on both targets. The final independent review repeated 46 scalar and array setter checks against GNU Bash.

通常起動では中央値が約3.93 ms、Bash は約9.46 ms。PS2を継承した環境での全件ソートと、多数の起動時 shopt を内部コマンド引数に組み直す処理を削った。起動のばらつきが重なるため、小さな差を一般的な高速化率として扱わない。動的変数12,000回の参照は、子でも親の値を返していた旧版より遅くなり、修正後は8.31 ms、Bash は16.48 ms。サイズ増と Linux の既存失敗も上記の条件で記録した。[Compatibility / 互換性](compatibility.md#invocation-dynamic-variables)

<a id="signal-lifetimes"></a>

## 2026-12-03 · Signal dispatch and terminal cancellation / シグナルと端末割り込み

Apple M1, macOS 27.2.1 arm64, GNU Bash 5.3.20, fixed distribution PGO profile, LC_ALL=C and separate temporary HOME. Each running-shell workload used `tools/bench_scripts.py::sample` with `started=True`, rotated order, one warmup and eleven measured trials. Time in milliseconds for the complete loop, median [minimum–maximum].

| In-process loop | Before audit | First working fix | Release candidate | Bash |
|---|---:|---:|---:|---:|
| 14,000 `kill -0 "$p"`, p=$BASHPID | 8.396 [8.115–8.537] | 8.529 [8.367–8.791] | 8.834 [8.595–9.073] | 31.854 [30.949–32.310] |
| 2,400 `kill -USR1 "$BASHPID"`, trap increments n | 7.576 [7.508–7.634] | 7.703 [7.611–8.906] | 7.754 [7.679–7.853] | 18.122 [18.029–18.226] |
| 2,400 `kill -l >/dev/null` | 27.893 [27.276–28.320] | 28.065 [27.308–28.922] | 28.164 [27.709–28.613] | 61.286 [59.550–65.690] |

The numeric zero case bypasses signal-name lookup. Lazy signal-table formatting now writes separators directly in one pass. The initial side-by-side trial for the lookup shortcut gave 9.36 vs 9.21 ms with overlapping ranges. The final release timings in the table include the subsequent correctness changes. Both changes remove work and the formatting change also restores the final separator on a partial row. To reproduce the first workload, source `p=$BASHPID; for ((i=0;i<14000;i++)); do kill -0 "$p" || exit 1; done; echo "$i"` after the ready marker and verify `14000`. For delivery use `n=0; trap '((++n))' USR1`, replace the loop body with the USR1 command and verify 2400. For listing use the third row's body and verify 2400.

端末応答は個別の PTY で受信準備を確認してから Ctrl-C を書き、次の PS1 までを9回測定した。下表は中央値 [最小–最大]、単位は ms。変更前の最初の2項目は、キャンセル後に余計なコマンドを実行した時間を含む。`test_terminal_interrupt_while_expanding_a_command_or_waiting_without_monitor` で副作用と次の入力を確認できる。

| Ctrl-C to prompt | Before | Candidate | Bash |
|---|---:|---:|---:|
| `set +m`, foreground child | 0.984 [0.899–1.168] | 0.804 [0.684–1.456] | 0.836 [0.755–4.558] |
| Command substitution in printf argv | 1.203 [0.923–1.477] | 0.703 [0.665–0.913] | 0.881 [0.803–1.007] |
| Edited read with partial input | 0.128 [0.119–0.14] | 0.125 [0.112–0.142] | 0.214 [0.184–0.249] |

At reviewed head `8c625bc`, compared with `1f740de`, macOS arm64 measured 2,098,192 bytes (−16,512) and machine code 1,902,172 (−12,632). Linux static PIE measured 2,749,368 bytes (+1,408), machine code 2,508,257 (+1,283). Both exceed the maintenance guidelines. Linux testing used x86-64 emulation for behavior only. macOS linked only libSystem.

<a id="arrays-clock-recursion"></a>

## 2026-12-03 · Arrays, clocks, debugger frames and arithmetic tape / 配列・日時・再帰・互換モードの実測

Native measurements used an Apple M1, macOS 27.2.1, Homebrew Bash 5.3.20, the distribution build flags and a fixed PGO profile for both Tonari revisions. The workload ran on the local filesystem with LC_ALL=C, TZ=UTC0 and a fresh HOME. The `sample` function in `tools/bench_scripts.py` started each shell, waited for its ready marker, then timed the workload through the verified output. The first trial warmed the inputs. Each of nine subsequent trials rotated the executable order. Times are milliseconds per whole workload. Brackets show the minimum and maximum.

| Workload | Starting implementation | Final candidate | Bash |
|---|---:|---:|---:|
| Read 2,048 lines with mapfile, append, remove last and absent, repeat 120 times | 12.101 [11.578–12.799] | 6.953 [6.583–7.622] | 21.773 [20.562–24.288] |
| 5,000 `[[ -v 'a[i++]' ]]` probes, resetting i before each | 1.442 [1.285–2.391] | 1.760 [1.649–3.544] | 11.573 [11.103–13.259] |
| 3,000 associative compound appends with a later sibling read | 3.348 [3.093–3.937] | 3.097 [2.975–3.409] | 9.932 [9.775–10.514] |
| 1,500 integer element declarations in a 1,024-element array | 1.039 [0.928–1.484] | 1.173 [1.094–1.244] | 5.037 [4.860–6.281] |
| 200 finite direct calls to depth 20 | 6.133 [5.705–7.040] | 6.419 [6.115–7.377] | 15.473 [15.097–17.584] |
| 100 finite calls to depth 16 through eval | 3.587 [3.321–5.319] | 3.989 [3.508–5.908] | 12.643 [11.053–13.248] |
| 4,000 literal calendar stamps with `printf -v x '%(日時)T' 0` | 2.336 [2.281–2.666] | 1.208 [1.160–1.315] | 14.905 [14.605–15.454] |
| 4,000 UTC stamps with `printf -v x '%(%F %T)T' 0` | 2.688 [2.502–2.890] | 2.599 [2.428–2.697] | 16.352 [16.215–17.149] |
| 1,800 extdebug calls with 32 arguments, function sources a one-command file with those arguments | 29.955 [29.488–30.897] | 28.155 [27.802–28.809] | 62.953 [62.547–64.358] |
| 3,000 ordinary sources of the same one-command file | 39.320 [38.720–43.105] | 39.410 [38.346–40.821] | 49.537 [48.403–50.711] |
| 4,000 increments of the same associative arithmetic tape cell in compatibility 5.1 | 5.667 [5.526–5.833] | 5.602 [5.456–6.266] | 9.293 [9.007–9.692] |

The first six rows use the pre-audit implementation `8503efd`. For the existence check that implementation returned i=0. The corrected implementation increments once and finishes with i=1. The last five compare the first working clock, debug-frame or tape implementation with the final candidate. Separate trials also reduced literal-format time from 2.896 to 1.385 ms and the extdebug workload from 37.322 to 32.234 ms. Normal sourcing remained within variation and missed the two-thirds target in the quieter trial. Avoiding a second allocation for an already plain tape key gave comparable time. No acceleration is attributed to that change. The tests require distinct saved values and correct unwind even when a source or function changes its live positional arguments.

配列や再帰の比較元は調査前の版、日付・デバッガー引数・互換キーの比較元は最初に正しく動いた版。存在確認では旧版が省略していた添字の副作用を新版が実行している。固定表示の不要な時計準備を省き、可変長引数のスナップショットを共用した。通常の source はばらつきの範囲内で Bash 比 2/3 の目標には届いていない。通常キーの再確保削減は速度差を断定できなかった。

For a direct throughput reproduction, create a file containing only `:` named `noop`, set the environment above and source a script holding one of these loops in an already-running shell. Compare the last observable result on every run. Apply the same method to the other expressions in the table.

```bash
# Last output is 32. The explicit arguments must survive the source call.
shopt -s extdebug
f() { . ./noop "$@"; }
set -- {1..32}
for ((i=0;i<1800;i++)); do f "$@"; done
echo "$#"
```

```bash
# Last output is 4000.
BASH_COMPAT=5.1
declare -A tape
ptr=0
for ((i=0;i<4000;i++)); do (( ++tape['$ptr'] )); done
echo "${tape[0]}"
```

| Release bytes | Before | After | Change |
|---|---:|---:|---:|
| macOS arm64 file | 2,098,160 | 2,114,704 | +16,544 |
| macOS arm64 machine code | 1,893,812 | 1,914,804 | +20,992 |
| Linux x86-64 static PIE file | 2,726,680 | 2,747,960 | +21,280 |
| Linux x86-64 machine code | 2,485,870 | 2,506,974 | +21,104 |

Compatibility handling for array and arithmetic operands, timezone rules, localized formatting and source debug state contributed to the increase. The final files exceed the existing maintenance guidelines by 114,704 and 47,960 bytes. The local measurements compare the combined work against the same initial source, using a fixed profile per target. The macOS binary linked only libSystem. The Linux cross-build passed the static PIE, no interpreter and no shared dependency checks. Linux timings under x86 translation were excluded. Use `python3 tools/ci/release-size.py report BEFORE AFTER --base-sha 8503efd --merge-sha 1f740de` with the binaries for one target. The short hashes identify private QA snapshots of the working tree.

配布サイズ増加の見返りは、配列の副作用や入出力の復元、過去のタイムゾーン境界、デバッガー引数の修正。両ターゲットとも従来の維持目安を超えている。ネイティブ CI の PR 比較は行っていない。[Behavior witnesses](compatibility.md#arrays-clock-recursion) · [Investigation notes](engineering-notes.md#arrays-clock-recursion)

<a id="loop-allocation-audit"></a>

## 2026-12-03 · Heap allocations in shell loops / シェルのループ内の確保

Apple M1, macOS 27.2.1, warm APFS, GNU Bash 5.3.20, `LC_ALL=C`. The prior runtime includes the uncommitted shell-input fixes and corresponds to scratch snapshot `3bf74bb`. The revised runtime is `8503efd`. Both arm64 executables were built with the distribution script and trained separately. For counts, each executable runs the script once. A Darwin interposer counts process-wide `malloc` and `calloc` calls, `realloc` calls and non-null `free` calls separately. The table shows the first counter. For timing, the interposer is removed. Each row checks the expected bytes, stderr and status against Bash and rotates the binaries after warmup. Time is in milliseconds from the ready handshake through completion of the sourced script, with eleven samples per executable. [Workload definitions](../tools/bench_loop_allocations.py) · [Qwen and review findings](engineering-notes.md#loop-allocation-audit)

| Workload | Allocations before → after | Prior median ms | Revised median [min, max] ms | Bash median ms |
|---|---:|---:|---:|---:|
| `for-64` | 10,227 → 477 | 0.674 | 0.473 [0.442, 0.485] | 1.988 |
| `for-128` | 19,891 → 541 | 0.878 | 0.471 [0.441, 0.478] | 3.642 |
| `for-256` | 39,219 → 669 | 1.176 | 0.488 [0.466, 0.517] | 6.792 |
| `for-all` | 11,052 → 692 | 1.150 | 0.923 [0.911, 0.950] | 8.818 |
| `for-mixed` | 21,413 → 21,412 | 1.506 | 1.505 [1.479, 1.532] | 10.948 |
| `for-same` | 36,125 → 24,125 | 2.159 | 1.920 [1.893, 1.952] | 13.991 |
| `quote` | 24,166 → 165 | 4.280 | 3.878 [3.854, 3.929] | 12.230 |
| `padded-b` | 24,164 → 163 | 4.226 | 3.834 [3.803, 3.854] | 37.150 |
| `quote-ansi` | 24,333 → 332 | 4.214 | 3.591 [3.544, 3.614] | 12.417 |
| `quote-single` | 24,166 → 165 | 5.856 | 4.197 [4.162, 4.232] | 17.839 |
| `plain` | 163 → 163 | 3.011 | 2.983 [2.971, 3.088] | 11.085 |
| `target` | 12,124 → 125 | 2.720 | 2.496 [2.464, 2.512] | 24.390 |
| `target-live` | 84,111 → 126 | 4.399 | 2.756 [2.693, 2.791] | 27.096 |
| `copy` | 12,111 → 110 | 1.893 | 1.913 [1.859, 1.923] | 15.684 |
| `copy-large` | 4,117 → 116 | 1.052 | 1.034 [1.000, 1.070] | 20.091 |
| `copy-self` | 6,112 → 111 | 3.979 | 1.221 [1.177, 1.281] | 326.981 |
| `copy-changing` | 24,120 → 120 | 1.859 | 1.576 [1.551, 1.605] | 10.429 |
| `copy-positional` | 12,112 → 111 | 1.745 | 1.599 [1.570, 1.663] | 15.454 |
| `map-u` | 31,579 → 859 | 3.995 | 3.016 [2.988, 3.201] | 7.947 |
| `map-l` | 31,579 → 859 | 3.936 | 3.010 [2.983, 3.059] | 8.025 |
| `map-plain` | 858 → 858 | 2.885 | 2.896 [2.852, 2.934] | 5.309 |

For `for-256`, 150 traversals stop after the first argument. Frees fell from 39,185 to 635. A literal list is borrowed, a sole quoted positional list shares the original argv, and mixed quoted expansion still forms its own fields. The `for-mixed` workload checks that path. `for-same` changes the positional list to the same literals while the unshifted snapshot is still live. Its allocation count fell from 39,124 to 24,125 between the first sharing implementation and the equality check. The remaining loop work includes the conditional command. The `copy-changing` workload assigns three distinct values per pass through a positional loop.

In a separate scale check, the same arithmetic loop ran 1,000, 2,000 and 4,000 times. With `src=stable; dst=old` set before the loop, a two-field quoted `printf -v out '[%q][%q]' 'a b' 'c d'` used 141 allocations and 107 frees at each size. A live `printf -v out %08d "$i"` stayed at 136 and 102, and `dst=$src` stayed at 110 and 76. Old allocation counts for these three workloads grew by three, seven and one per extra iteration respectively. `quote-single` also reduced reallocations from 24,010 to 9 over 24,000 fields. Bulk case conversion removed 30,720 allocation/free pairs across 120 reads of 256 lines. Its 1,683 reallocations for input and growing packed storage matched the untreated control.

The independent review compared 2,160 ordinary `printf` combinations against the base and Bash. An intermediate build retained bytes from a failed padded field. Under a Linux data-segment limit the final build keeps only the preceding `prefix` for `%b`, `%q` and `%Q`. During locale review, Turkish uppercase of 20,000 ASCII records without `i` went from 7.08 ms to 22.53 ms in the initial prototype. Restoring in-place conversion for insensitive rows brought it to 6.79 ms. Dotted and dotless letters still use the locale conversion. A function override and a later unset parameter exposed a redundant copy of a 256 KiB operand. For 800 calls, guarding fallback before copying reduced 11.44 to 7.83 ms and 11.19 to 8.36 ms respectively in the incremental native comparison.

A separate host-release prototype tried resolving both nameref names before copying long values. At 6,000 assignments of 2,048 bytes, reading through a nameref went from 1.859 to 2.113 ms and writing through one from 2.067 to 2.098 ms. With 32,768 bytes, they went from 4.904 to 4.964 and 5.060 to 5.064 ms. The extra lookups removed one allocation per iteration without a timing gain, so long namerefs keep the existing owned fallback. The ordinary self-assignment improvement was retained. In that same 32,768-byte trial it went from 4.212 to 1.429 ms. Short aliases can stage the RHS on the stack. Scalar attributes, readonly errors and assignments through array references keep their regular checks.

macOS arm64 grew from 2,114,672 to 2,114,704 bytes, with machine code from 1,908,404 to 1,909,600 bytes. Both link only to libSystem. Linux x86-64-v3 static PIE grew from 2,718,072 to 2,726,680 bytes, with machine code from 2,477,147 to 2,485,870 bytes. This cross-build used the same earlier profile for both revisions and reported stale counters. The static executable passed the ELF checks for PIE and shared dependencies. Both targets remain above their maintenance guidelines. The added code covers positional sharing, in-place formatting and scalar copies, and validation of cached arguments. Linux timings require native x86-64 hardware.

The existing running-shell suite also checked `printf-assign-number` (0.782 → 0.732 ms), `printf-formats` (1.264 → 1.275 ms), `printf-list-newline` (0.656 → 0.645 ms), and `review-mapfile` (4.707 → 4.696 ms). `printf-list-count` does two builtin calls inside a substitution, observes the updated count there and keeps the parent value. It remained above the two-thirds target at 54.204 → 53.956 ms against Bash at 68.349 ms. These are medians from 13 samples with `tools/bench_scripts.py --timing started`.

Validation on the final native arm64 distribution ran 661 integration tests with four skips and no failures, plus 121 Rust tests. In the x86-64 Docker functional run, 34 failed subcases matched the prior binary across 17 methods. One additional PTY assertion observed an empty result immediately after file creation and passed on its standalone rerun. Keeping the same binding and looking at the result as soon as the path appeared reproduced an empty file followed by `ready\n` on both binaries, six out of six times each. The Linux allocation-failure regression passed. The container used the Debian reference Bash and lacked some of the fixtures and environment available on the native macOS host.

同じシェル内で反復回数を増やし、ループ前の引数読み込み、レコード保存用領域の拡張、各回で破棄される一時領域を区別した。比較には通常のシェル構文、組み込み、関数の上書き、ロケール変更、メモリ上限での失敗を含む。長い名前参照の試作は、確保数が減っても実行時間が改善しなかったため見送った。

With `OLD` and `NEW` set to the release executable paths and `BASH5` to GNU Bash 5.3.20, run

```sh
python3 tools/bench_loop_allocations.py "$OLD" "$NEW" --bash "$BASH5" --count
python3 tools/bench_loop_allocations.py "$OLD" "$NEW" "$BASH5" --bash "$BASH5"
REFERENCE_BASH="$BASH5" python3 tests/shell.py "$NEW" -k test_loop_
python3 tests/shell.py "$NEW" -k test_printf_failed_field
```

<a id="shell-input-qa"></a>

## 2026-12-03 · Shell input and redirect ownership / シェル入力とリダイレクト

Apple M1, macOS 27.2.1, warm APFS, GNU Bash 5.3.20. The runtime comparisons used review snapshots `c34bd32` and `3bf74bb`. Both arm64 releases used the distribution script with their own native PGO training. Elapsed milliseconds below run from the ready handshake through completion of the sourced script. Each row uses 13 samples per shell after one warm-up, rotates the shell order and verifies the result. Brackets give the range for the revised version.

| Workload in one shell | Prior Tonari | Revised Tonari [min–max] | Bash |
|---|---:|---:|---:|
| 384 literal here-input reads | 1.285 | 1.269 [1.237–1.407] | 3.882 |
| 768 separately parsed plain markers | 3.515 | 3.387 [3.257–3.497] | 4.557 |
| 512 selected backquotes | 0.701 | 0.706 [0.657–0.840] | 360.405 |
| 1,024 eval calls | 0.699 | 0.707 [0.666–0.840] | 3.981 |
| 24 two-stage pipefail pipelines | 0.500 | 0.498 [0.456–0.635] | 24.101 |
| 512 skipped backquote assignments | 1.094 | 0.852 [0.811–0.952] | 1.433 |

| Binary | Whole file, before / after / change (bytes) | Machine code, before / after / change (bytes) |
|---|---:|---:|
| macOS arm64, independent PGO | 2,081,536 / 2,114,672 / +33,136 | 1,890,428 / 1,908,404 / +17,976 |
| Linux x86-64-v3 musl, fixed PGO | 2,684,984 / 2,718,072 / +33,088 | 2,444,085 / 2,477,147 / +33,062 |

The 768-document workload takes 74.3% of Bash time, above the two-thirds shell-work target. The plain-marker optimization reduced the repeated parse cost. The remaining interval includes opening and installing each input. The macOS binary links only libSystem. Linux used the same saved x86-64-v3 profile in both cross-builds. LLVM reported stale counters for changed functions. The resulting ELF passed the static PIE, no interpreter and no dynamic dependency checks. Linux timings on native x86-64 hardware were unavailable. Both final files exceed their maintenance guideline. This change buys correct input, descriptor and child-status behavior. It adds parser state for preserved bodies and aliases, signal-aware FIFO opening and retained wait statuses.

Linux は同じ保存済みプロファイルでクロスビルドし、静的 PIE と依存ライブラリなしを検査した。速度は Apple M1 の実測のみ。サイズ増加は、本文・エイリアスの再読、FIFO の open 中の子回収と wait 終了値の正しい保存を含む修正一式の差分である。

**Functional replay.** GNU Bash 5.3.20, macOS arm64. Run `python3 tools/ci/shell-io-audit.py "$NEW" --bash "$BASH_REF"` for 1,647 comparisons through three input routes. The driver compares bytes in stdout, stderr and the named output files, plus exit status. Syntax and compact-closer diagnostics compare presence and warning counts. The closed-stderr control accepts the specific deferred GNU diagnostic described in [compatibility](compatibility.md#shell-input-qa). The earlier operand driver replays 776 expansion, 276 case and 209 if cases. The independent pipeline recheck added 252 comparisons. Rust passed 121 tests. The native shell suite ran 656 with three skipped. The complete translated Debian x86-64 run reported 34 failures across the same 17 test methods as the previous build, with the same failure counts by method. Six tests were skipped.

The GNU 5.3 `tests/heredoc.tests` driver ran through its last case. All ten numbered sub-scripts also ran independently. Exit statuses and warning counts matched the reference. Function listings preserve Tonari's original source layout and diagnostic wording differs. The large-input test compared its output with three LF-terminated files, including the upstream generated parser. The build-header inputs used a configuration template and a size-controlled fixture. The script's own `recho` helper was built from `support/recho.c`.

互換性ドライバーに加え、GNU のヒアドキュメント試験本体と子スクリプト10本を個別に再生した。終了値と警告数を照合し、関数定義の再表示やメッセージ書式の差も区別した。Linux の全体試験は修正前と同じ17メソッドで34件の失敗が残る。

For the delimiter optimization, two ordinary host release binaries differed only in the plain marker scan. An ASCII or UTF-8 word made entirely from the lexer's plain bytes can be copied from its source span. Quotes, continuations, groups and process substitutions use the delimiter reader. For 768 separately parsed `END_OF_SECTION` documents, the two interleaved runs went from 4.021 to 3.724 ms and 3.684 to 3.554 ms. Syntax-only medians were 6.479 to 6.487 and 5.074 to 5.046 ms. Kept the shorter scan for the improvement through normal execution.

速度比較には準備完了後の同じシェル入力を使い、実行結果も確認した。単純な終端語だけを元のバイト列から直接コピーする試作では、768個の文書をそれぞれ読む通常実行の中央値が2回とも短くなった。構文検査だけでは変動幅内だった。

To reproduce the release measurements, run this from the checkout with `OLD`, `NEW` and `BASH_REF` set to absolute executable paths. Use `sh tools/build-release.sh --offline` separately for each arm64 release.

```python
from pathlib import Path
from statistics import median
from tempfile import TemporaryDirectory
import os
import sys
sys.path.insert(0, "tools")
from bench_scripts import sample

cases = [
    ("here-input", "v=; for ((i=0;i<384;i++)); do IFS= read -r v <<'END'\nword\nEND\ndone; echo \"$v\"", b"word\n"),
    ("marker-reads", ": <<END_OF_SECTION\nvalue\nEND_OF_SECTION\n" * 768 + "echo 768", b"768\n"),
    ("backquote", 'for ((i=0;i<512;i++)); do v=`printf x`; done; echo "$v"', b"x\n"),
    ("eval", """for ((i=0;i<1024;i++)); do eval 'v=雪'; done; echo "$v" """, "雪\n".encode()),
    ("pipefail", 'set -o pipefail; for ((i=0;i<24;i++)); do false | true; done; echo "$?"', b"1\n"),
    ("skip", 'false && v=`printf skipped`\n' * 512 + 'echo ok', b"ok\n"),
]
bins = [Path(os.environ[k]) for k in ("OLD", "NEW", "BASH_REF")]
with TemporaryDirectory() as home:
    env = {"PATH": "/usr/bin:/bin", "LC_ALL": "C", "HOME": home}
    for name, source, output in cases:
        path = Path(home, name)
        path.write_text(source + "\n")
        samples = {b: [] for b in bins}
        for i in range(14):
            for b in bins[i % 3:] + bins[:i % 3]:
                elapsed = sample(b, path, output, env, True)
                if i:
                    samples[b].append(elapsed)
        print(name, [(median(v), min(v), max(v)) for v in samples.values()])
```

<a id="resource-operand-audit"></a>

## 2026-12-03 · Shell state, operands and conditions / 資源・展開・条件式

Apple M1, macOS 27.2.1, warm APFS, GNU Bash 5.3.20. Tonari starts at `04140f2` with the earlier locale-data change in the working tree. The reviewed runtime ends at `c34bd32`. The locale change produces the same macOS binary. Linux comparisons below include that change in both executables. Each row uses the ordinary shell entry point. [Decisions and Qwen's contribution](engineering-notes.md#resource-operand-audit) · [Compatibility witnesses](compatibility.md#resource-operand-audit)

**Live resources.** Three alternating runs. One persistent shell per workload and build, with checkpoints at 0, 512, 1,024, 2,048 and 4,096 iterations. The parent measured RSS with `ps -o rss=` while the shell waited for an acknowledgement. The table shows medians in KiB with a native profile trained for each release. `lsof -a -p PID -Ff` counted three numerical FDs at both endpoints for all five operations, including repeated redefinition of the same exported function. The local `leaks` diagnostic had read-only visibility into the release process. Internal entry counts, resident memory and kernel child state are distinct measurements.

| Operation | Old, 0 → 4,096 | Revised, 0 → 4,096 |
|---|---:|---:|
| Set and unset distinct scalar names | 2,864 → 4,576 | 2,864 → 3,104 |
| Set and unset one repeated name | 2,864 → 2,944 | 2,864 → 2,944 |
| Define, export and remove distinct functions | 2,864 → 4,688 | 2,864 → 3,232 |
| Source a returning file with redirection | 2,864 → 3,056 | 2,864 → 3,008 |

For scalar names use `name=qa_tmp_$i; printf -v "$name" %s val; unset -v "$name"`, and for functions use `name=qa_fn_$i; eval "$name () { :; }"; export -f "$name"; unset -f "$name"`. The retained global and function tables have direct unit witnesses. A gated background job and a gated process substitution exercised script stdin, `read` and `mapfile`. The parent checked that each process-table entry disappeared **before delivering the next input**, then checked wait status 7. A second reader drained a shared pipe under normal and inherited blocked signal masks. All 20 final checks reaped the child and restored the observed masks; an installed CHLD trap fired once. The quiet job retention cap used synthesized job rows in a unit test.

**Native execution time.** Milliseconds. The script rows use 11 rotation-interleaved samples after warm-up, start after a ready handshake, and validate output, status and stderr. Both distribution builds trained their own profiles. Values in brackets show the observed range for revised Tonari. PTY rows give median / p95 over 31 interleaved launches.

| Workload | Previous | Revised | Bash |
|---|---:|---:|---:|
| 2,048 distinct variable assignments and removals | 2.792 | 2.747 [2.644–3.034] | 8.726 |
| 512 distinct function definitions, exports and removals | 1.476 | 1.421 [1.367–1.565] | 4.250 |
| 2,000 function calls with `"${v:-$@}"`, two arguments | 2.525 | 2.522 [2.504–2.773] | 8.954 |
| 4,000 stored subjects, late dynamic case match | 2.131 | 2.113 [2.051–2.359] | 7.961 |
| 4,000 numeric and string `[[ ]]` conditions | 2.087 | 2.139 [2.075–2.267] | 11.676 |
| Clean interactive startup | 2.988 / 3.349 | 2.918 / 3.368 | 7.925 / 8.357 |
| First command after the prompt | 0.103 / 0.132 | 0.101 / 0.138 | 0.128 / 0.152 |

An intermediate direct reference reduced the 2,000-call quoted-default loop from 2.517 to 2.129 ms with a common profile, but a later current-shell substitution could replace an earlier argument. The adopted implementation snapshots the positional fields. Its final time is comparable to the original shell and it preserves the earlier arguments after `set --` or `shift`. The 4,000-condition loop cost an additional 0.052 ms, within the observed ranges. In an earlier shared-input prototype polling before every one-byte refill took 60.9 ms for a 64 KiB streamed command with a live background child. Allowing the child signal to interrupt a blocked read took 24.3 ms in the follow-up prototype (Bash 29.9 ms). Additional checks covered a second reader and signal restoration. These stream numbers refer to the two prototypes.

| Target and profile | Before file / code, bytes | Revised file / code, bytes |
|---|---:|---:|
| macOS arm64, native PGO training for each release | 2,065,008 / 1,871,308 | 2,081,536 / 1,890,428 |
| macOS arm64, common saved PGO | 2,065,008 / 1,871,308 | 2,031,952 / 1,840,380 |
| Linux x86-64-v3 musl, cross-built with common saved PGO | 2,724,920 / 2,483,209 | 2,684,984 / 2,444,085 |

The normally trained Mac distribution grew 16,528 bytes and is 81,536 bytes above its maintenance guideline. The common profile reports mismatches for changed functions and gives a different direction. `otool -L` reports only libSystem. Linux passed ELF PIE, no interpreter and no shared dependencies checks. Translated Linux supplied functional evidence. Native Linux latency and fresh native Linux PGO size are outstanding.

起動は実機のプロンプト表示まで、スクリプトは起動後の実行を測った。標準の再学習 PGO では Mac 版が16,528バイト増えた。過去のプロファイルをそのまま使ったときだけ小さくなるため、配布サイズの判断には再学習値を使う。引数をその時点で保存する実装では、変数展開の反復時間は旧版とほぼ同じだった。4,000回の条件式で中央値が0.052 ms増えた。Linux 版の時間は実機未計測。

The replay driver runs 776 expansion cases, 276 case statements and 209 if statements. It compares NUL-delimited arguments or script output, exit status and the presence of diagnostics. It accounts for Tonari’s single-evaluation subscript rule. Focused regression tests cover the bugs found beyond this cross-product. [Replay driver](../tools/ci/shell-operand-audit.py)

On the final Mac build, 121 Rust tests passed and the shell suite completed 643 tests with three skips. All 1,261 replay cases met their recorded expectations. The translated Linux build passed the nine focused shell tests. Its full suite ran 643 tests with six skips and 34 failing subtests in 17 test methods. Rerunning those methods with the pre-audit executable in the same container produced the same 34 failures.

Mac 実機では Rust の121件が通り、シェル試験643件は3件スキップで成功した。比較試験1,261件も期待値と一致した。変換実行の Linux では対象の9件が成功した。全体では643件中6件スキップ、17試験で計34件のサブテストが失敗した。修正前の実行ファイルでも同じ環境でその17試験を実行し、失敗した34件が一致することを確認した。

```sh
python3 tools/ci/shell-operand-audit.py "$TONARI" --bash "$BASH_REFERENCE"
cargo test --locked removing_shell_only_names_releases_their_bindings_and_export_changes
cargo test --locked script_job_compaction_preserves_live_jobs_and_recent_wait_statuses
REFERENCE_BASH=/opt/homebrew/bin/bash python3 tests/shell.py "$TONARI" \
    ShellTests.test_idle_noninteractive_input_reaps_children_and_keeps_wait_status \
    ShellTests.test_selected_parameter_operand_keeps_quoted_empty_and_ifs_fields \
    ShellTests.test_positional_lists_precede_current_shell_argument_changes \
    ShellTests.test_case_pattern_uses_first_field_after_resolving_the_whole_word \
    ShellTests.test_status_from_case_and_conditional_substitutions \
    ShellTests.test_if_indirect_arithmetic_observes_condition_status
PYTHONPATH=tools python3 tools/ci/whole-startup.py "$PREVIOUS" "$TONARI" "$BASH_REFERENCE" \
    --only clean-interactive --runs 31
```

<a id="qwen-size-20261203"></a>

## 2026-12-03 · Packing time locale strings / 時刻ロケールの配布サイズ

Base `04140f2`, first working generator `f163a3d`, reviewed generator `9b8fc39`. Both generators emit byte-identical locale data. The raw UTF-8 string pool fell from 43,790 to 41,925 bytes. The first prototype searched every retained word for each candidate. The reviewed version indexes borrowed suffixes once. Standalone generator times on Apple M1 with the distribution host build were 166 ms for the base, 1,169 ms for the first prototype and 131 ms for the reviewed version (interleaved medians, six measured generations each).

| Common PGO profile within each target, bytes | Base | Reviewed | Change |
|---|---:|---:|---:|
| Linux x86-64 static PIE, whole file | 2,726,840 | 2,724,920 | −1,920 |
| Linux `.rodata` | 208,054 | 206,134 | −1,920 |
| Linux `.text` | 2,483,209 | 2,483,209 | 0 |
| macOS arm64, whole file | 2,065,008 | 2,065,008 | 0 |
| macOS `__TEXT,__text` | 1,871,308 | 1,871,308 | 0 |

The Linux fixed-profile pair was cross-built on M1 with the distribution musl flags. Both ELF files passed the static PIE check and contained no interpreter or shared dependency. The two macOS executables had the same SHA-256 (`3a6acab15864497761d6058ac5aa28ea6758dc6f8474a80658c5644d020e414e`) and linked only libSystem. Cross-built files were used for a functional comparison of every bundled Linux locale under x86-64 translation. The 336 locales × 31 formats × 3 dates yielded 31,248 matching strings, including empty fields, alternative numerals and era forms. The NUL-delimited results had SHA-256 `5ae04a62a2d29d04d1882210a4cfc9fa4a720d71ef28279252f8284da0a599c0`.

**Native Linux measurements.** The Ubuntu 24.04 jobs train PGO separately for each executable. On the first generator, the locale job measured 2,739,096 → 2,734,584 bytes. The median / p95 for 2,000 German weekday, month and date conversions was 2.527 / 2.674 → 2.533 / 2.622 ms, with Bash at 9.155 / 9.292 ms (41 trials per shell). All seven installed reference locales matched GNU Bash. A separate startup job measured 0.541 / 0.574 → 0.550 / 0.589 ms to the clean prompt and 0.550 → 0.550 ms for forced interactive startup. [First locale run](https://github.com/sanohiro/tonari-shell/actions/runs/47018256948) · [First startup and editing run](https://github.com/sanohiro/tonari-shell/actions/runs/47018370144)

On the reviewed generator, the locale job measured 2,738,808 → 2,736,952 bytes (−1,856). Independently trained startup and editing jobs measured −21,984 and −1,280 bytes respectively. With the profile fixed, the reduction attributable to the new table was 1,920 bytes. The native runs used Intel Xeon 6975P-C runners and GNU Bash 5.2.21. Entries below are median / p95 milliseconds. All seven installed glibc locales again matched Bash. [Reviewed locale run](https://github.com/sanohiro/tonari-shell/actions/runs/47019181480) · [Reviewed size, startup and editing runs](https://github.com/sanohiro/tonari-shell/actions/runs/47019339661)

The native linker-map job measured **2,736,248 → 2,736,312 bytes (+64)**. Read-only data shrank by the same 1,920 bytes. Machine code grew from 2,492,606 to 2,494,580 (+1,974), including +2,252 in `tonari::session`, and alignment added 10 bytes. Each revision trained its own profile. The final file on this runner was 36,312 bytes over the 2,700,000-byte maintenance guideline. A new profile can outweigh the data saving on an individual build.

| Reviewed native workload | Trials per shell | Base | Reviewed |
|---|---:|---:|---:|
| 2,000 German date conversions | 41 | 2.566 / 2.638 | 2.538 / 2.616 |
| Clean first prompt | 61 | 0.544 / 0.571 | 0.545 / 0.589 |
| First echo after clean prompt | 61 | 0.040 / 0.045 | 0.041 / 0.059 |
| Forced interactive first prompt | 61 | 0.551 / 0.580 | 0.545 / 0.582 |
| Find old entry in 100,000 saved entries | 31 | 0.319 / 0.417 | 0.314 / 0.340 |
| Paste into short line | 21 | 0.044 / 0.061 | 0.048 / 0.064 |
| Undo and type into short line | 21 | 0.037 / 0.055 | 0.036 / 0.049 |
| Paste into 1 MiB line | 21 | 0.062 / 0.074 | 0.062 / 0.067 |

Short-line paste moved in opposite directions on the two ordinary editing runs (0.077 → 0.073 and 0.044 → 0.048 ms). Single-CPU trials had wider spreads, including 0.033 / 0.081 → 0.068 / 0.556 ms for that paste in the final run. The locale workload showed no repeatable slowdown, and the table change adds no work to the input or startup paths.

**macOS alternatives.** Apple M1, macOS 27.2.1. Replacing per-option getter and setter pointers with a safe shared match saved 496 bytes in the executable, added 492 bytes of machine code, and took 3.514 ms to run 200 `shopt -p` listings against 3.442 ms on its paired base. An alternative using typed field offsets saved 512 bytes and took 3.304 ms against 3.343 ms. It required new unsafe field accesses. Both trials were dropped. Changing the ad-hoc signature's hash page from 4 to 16 KiB saved 11,904 bytes with identical machine code. Both signatures passed `codesign --verify --strict`. In two 121-sample series the median clean prompt moved from 2.926 to 2.950 ms and from 2.920 to 2.963 ms. Rotating four binaries across the same four paths (360 observations each) gave the following medians.

| Apple M1 launch, ms | Linker signature | Identical file copy | Re-signed, 4 KiB | Re-signed, 16 KiB |
|---|---:|---:|---:|---:|
| First clean prompt | 2.989 | 2.993 | 3.005 | 3.004 |
| Launch to exit | 3.834 | 3.858 | 3.841 | 3.904 |

Re-signing and file identity also affected the control. The repeated small startup cost was enough to retain the shipping signature. [Qwen proposals and checks](engineering-notes.md#qwen-size-20261203)

To repeat the native checks, build each revision with `tools/build-release.sh` on the same host and set `OLD` and `NEW` to the resulting executables. To isolate storage differences, give both builds the same saved `TONARI_PGO_PROFILE` and use the same checkout path. The project’s native locale, release-size, startup and edit-actions jobs retain their per-host data.

```sh
python3 tools/ci/release-size.py report "$OLD" "$NEW" --base-sha 04140f2 --merge-sha 9b8fc39
python3 tools/ci/time-locales.py "$NEW" /bin/bash --require-match
python3 tools/ci/spec-fix-timings.py "$NEW" "$OLD" /bin/bash --trials 41 --case 'regional time'
python3 tools/bench_startup.py "$OLD" "$NEW" --bash /bin/bash --runs 61
python3 tools/bench_edit_actions.py "$OLD" "$NEW" /bin/bash --runs 21
PYTHONPATH=tools python3 tools/ci/whole-startup.py "$OLD" "$NEW" /bin/bash --runs 121 --only clean-interactive
```

To reproduce the all-locale digest on Linux, pass both absolute binary paths to the existing formatter fixture.

```sh
python3 - "$OLD" "$NEW" <<'PY'
import hashlib, runpy, sys
fixture = runpy.run_path("tools/ci/time-locales.py")
digest = hashlib.sha256()
for name in fixture["NAMES"].read_text().splitlines():
    base, sep, modifier = name.partition("@")
    locale = base + ".UTF-8" + sep + modifier
    before, after = (fixture["sample"](shell, locale) for shell in sys.argv[1:])
    assert before == after, locale
    for value in after:
        digest.update(value.encode() + b"\0")
print(digest.hexdigest())
PY
```

Linux 実機の配布ビルドでは PGO の学習によって完成サイズも変動する。同じプロファイルで比較すると削減は1,920バイトで、全量が読み取り専用データに現れた。個別に学習したリンクマップ計測では、データが同じだけ縮んでも機械語と配置の差でファイル全体は64バイト増えた。macOS では同じ変更で配布ファイルの SHA-256 まで一致した。署名だけを変える試作はさらに縮んだものの、優先度の高い起動時間で小さな不利が続いたため見送った。

<a id="ten-qwen-trials"></a>

## 2026-12-03 · Ten performance investigations / 優先順に調べた10巡

Apple M1, macOS 27.2.1, warm APFS, GNU Bash 5.3.20, fish 4.8.0. The two macOS distributions used the same release script with separately trained PGO. The prior runtime was `26eae1c` and the reviewed runtime was `57313a6`. Startup measured exec to the first prompt and then submitted an edited command. Picker timings end at visible PTY output and the driver checks the selected argument on Enter. Script timings begin after a ready handshake and check stdout, stderr and exit status. Participants rotated or were shuffled between samples. Entries are median / p95 milliseconds. [Decisions for all ten Qwen requests](engineering-notes.md#ten-qwen-trials)

| Operation | Previous Tonari | Revised Tonari | Bash |
|---|---:|---:|---:|
| Clean prompt, 31 samples | 2.777 / 3.098 | 2.766 / 3.075 | 7.420 / 7.817 |
| First command after clean prompt | 0.098 / 0.124 | 0.097 / 0.117 | 0.126 / 0.139 |
| rc with 80 functions, first prompt | 3.165 / 3.453 | 3.122 / 3.433 | 8.065 / 8.640 |
| inputrc, 128 binding lines | 3.039 / 3.305 | 2.877 / 3.228 | 7.707 / 8.152 |
| inputrc, 1,024 binding lines | 3.310 / 3.581 | 3.175 / 3.323 | 8.586 / 9.189 |
| inputrc, 4,096 binding lines | 4.648 / 5.024 | 4.010 / 4.214 | 11.487 / 11.945 |
| First bound key through command result, 4,096 lines | 0.100 / 0.111 | 0.101 / 0.105 | 0.151 / 0.173 |
| Open file picker, 2,048 files, 25 samples | 1.019 / 1.058 | 1.008 / 1.038 | — |
| Filter with many visible matches | 0.034 / 0.037 | 0.026 / 0.030 | — |
| Filter to a late match | 0.245 / 0.263 | 0.251 / 0.270 | — |
| Distinct saved history, first Tab | 4.010 / 4.226 | 3.981 / 4.188 | — |
| Full marked listing, 4,096 files, 15 samples | 13.846 / 14.422 | 13.543 / 14.214 | 99.697 / 104.159 |
| Short printf, 2,000 iterations, 11 samples | 1.770 / 1.813 | 1.787 / 1.911 | 6.252 / 6.480 |
| Colored status lines, 2,000 iterations | 1.994 / 2.132 | 2.014 / 2.093 | 7.705 / 7.842 |
| Print four arguments on separate lines, 2,000 iterations | 2.079 / 2.147 | 2.075 / 2.146 | 11.652 / 11.919 |

Reversing the Tonari positions in a second 31-sample startup series gave 4.891 → 4.102 ms for 4,096 bindings and 2.531 → 2.593 ms for clean startup. The inputrc fixtures add a final working binding to every size, including the zero-line control. The first case-insensitive implementation scanned the catalog. In a common-profile trial with 4,096 bindings, a compact linear scan, the small bucket index and a generated string match took 4.667, 4.286 and 4.285 ms. The indexed trial occupied 2,064,992 bytes and the generated-match trial 2,081,504 bytes. The catalog remains the single definition of action names and default keys.

| Script, 15 samples | Previous Tonari | Revised Tonari | Bash |
|---|---:|---:|---:|
| 12 fixed misses, then a fixed match, 2,000 passes | 0.903 / 0.927 | 0.869 / 0.937 | 5.979 / 6.068 |
| 12 fixed misses, then a dynamic match | 1.714 / 1.831 | 1.475 / 1.516 | 6.074 / 6.241 |
| 48 misses, then a dynamic match | 2.382 / 2.432 | 1.632 / 1.676 | 11.050 / 11.231 |
| 192 misses, then a dynamic match | 4.919 / 5.191 | 2.280 / 2.481 | 31.258 / 32.862 |
| 192 alternatives in one arm, then a dynamic match | 4.269 / 4.502 | 1.837 / 1.968 | 30.928 / 32.301 |
| 192 misses before a match with `;;&` | 4.919 / 5.046 | 2.139 / 2.240 | 33.807 / 34.010 |
| 30,000 function calls, 64 arms, early match | 8.653 / 8.920 | 8.717 / 8.972 | 314.214 / 319.396 |
| Same function, all miss | 14.001 / 14.156 | 10.952 / 11.244 | 430.841 / 438.338 |
| Same function, late fixed match | 16.022 / 16.240 | 13.079 / 13.198 | 448.015 / 456.269 |
| Same function, late dynamic match | 36.097 / 36.667 | 22.328 / 22.582 | 452.296 / 457.310 |

The first correct empty-arm implementation took 5.003 ms for 192 misses and a dynamic match. Resuming at the current alternative reduced this to 3.449 ms with the same training profile. Independent review found a slowdown on the all-static function control. Direct literal comparison kept the case-folding and NUL rules and removed the regression on the independently trained distribution. An additional nine-sample whole-process test used an empty builtin as the matched body and 30,000 function calls. All-miss, late fixed and late dynamic results were 18.00 → 14.65, 20.98 → 18.01 and 41.19 → 27.18 ms respectively, with an early match at 13.04 → 12.96 ms. Fourteen focused Bash witnesses and a 675-case matrix covered scripts, sourcing and repeated function bodies. [Compatibility results](compatibility.md#ten-qwen-trials)

**Editing and process controls.** The direct-coordinate cursor prototype took 0.0167, 0.0161 and 0.0171 ms per acknowledged motion at 16, 544 and 896 bytes. The unchanged path took 0.0158, 0.0163 and 0.0163 ms. Each series used 13 sessions and 22 acknowledged motions per session. The implementation was dropped. In a 512-byte draft the final build took 0.071 ms to append, 0.081 to insert near the head, 0.079 to delete, 0.038 for left/right, 0.074 for copy/yank and 0.058 for multiline paste. In a separate 1 MiB draft, a paste took 0.117 ms and undo followed by typing took 0.027 ms. After loading 10,000 entries, Ctrl-R for an older entry took 0.147 / 0.156 ms before and 0.143 / 0.152 on the indexed trial. On the final release first Tab through the eighth visible filename took 0.979 ms for 2,048 files and the next typed character took 0.015 ms. Readline configured to show the full list took 17.071 ms to the eighth name. The quoted colored glyph took 0.039 / 0.068 ms in Tonari and 0.076 / 0.115 in fish. Independent PTY comparisons checked 48 completion selections, 42 history selections and 69 wrap-edge operations.

| 16 external operations, 11 samples, median ms | Previous Tonari | Revised Tonari | Bash | Direct C |
|---|---:|---:|---:|---:|
| Launch /usr/bin/true | 16.848 | 16.857 | 26.515 | 16.623 |
| printf with stderr duplication | 18.509 | 18.353 | 28.142 | 18.140 |
| printf piped to cat | 21.984 | 21.818 | 33.571 | 21.407 |
| Same pipeline with merged stderr | 21.783 | 21.684 | 33.462 | 21.394 |

An early redirection sample exceeded two thirds of Bash time, at 48.030 vs 69.144 ms. The interleaved native C control above places Tonari close to the cost of starting and waiting on those processes. With a private variable filled before the handshake, sixteen launches on the final build took 16.685, 17.514 and 17.904 ms at 0, 16 and 32 MiB. The corresponding Bash times were 26.447, 27.755 and 28.201 ms. The trial retained the process and descriptor code. The final seven-sample scripted controls for alias evaluation, a conditional test and arithmetic with variable copies took 7.963, 2.680 and 2.609 ms against Bash at 29.721, 26.781 and 30.735 ms.

| Executable, bytes | Previous whole file | Revised whole file | Previous machine code | Revised machine code |
|---|---:|---:|---:|---:|
| macOS arm64, fresh PGO | 2,065,008 | 2,065,008 | 1,871,696 | 1,872,892 |
| Linux x86-64 static PIE, cross-built with a shared saved profile | 2,731,608 | 2,726,168 | 2,488,224 | 2,482,528 |

The signed macOS binary has SHA-256 `b568901d4ea0936eed874e04518c1f4fe3c9b0332608753f805e826b5fabf355`. It links only libSystem. The file exceeds the macOS maintenance guideline by 65,008 bytes. Machine code grew by 1,196 bytes across the inputrc, display and case changes. The Linux file exceeds its guideline by 26,168 bytes. It passed the PIE, interpreter and dependency checks. Translated Linux runs verified behavior with Debian Bash 5.2.15 and Bash 5.2.37. Native Linux latency remains unmeasured.

The macOS release completed 632 shell tests with 629 passes and three skips. All 118 Rust tests, Clippy, formatting and both editor PTY suites passed. The changed Linux routes passed 29 selected binding, picker, cursor and case tests, plus the new grapheme-edge picker fixture. The quoted shell-binding replay also ran with both GNU Bash 5.2 references. [Shell witnesses](../tests/shell.py)

再調査で効果が続いたのは、大きな inputrc を読む起動、表示中の補完候補の絞り込み、後半に動的パターンや再照合がある case。初期設定なしの起動は測定順で小差が逆転した。キーを押してから結果を見るまでを個別に測り、編集内容や選択された引数も確認した。補完の遅い一致、外部起動、通常の色付き出力など、改善が見えなかった対照も表に含む。macOS 配布用ファイルは同じサイズ、Linux 交差ビルドは 5,440 バイト減。速度の数値は M1 実機の値。

Reproduce with paths to the locally built distributions in `OLD`, `NEW` and the reference in `REF`.

```sh
PYTHONPATH=tools python3 tools/ci/whole-startup.py "$OLD" "$NEW" "$REF" --runs 31 --only clean-interactive --only configured-interactive --only inputrc-actions
python3 tools/bench_picker.py "$OLD" "$NEW" --files 2048 --runs 25
python3 tools/bench_completion_display.py "$OLD" "$NEW" --bash "$REF" --runs 15
python3 tools/bench_editing.py "$NEW" --size 512 --runs 5
python3 tools/bench_draft_editing.py "$NEW" --bash "$REF" --runs 5
python3 tools/bench_edit_actions.py "$NEW" --runs 9
python3 tools/bench_history.py "$OLD" "$NEW" --escaped --entries 10000 --runs 7
python3 tools/bench_output.py "$OLD" "$NEW" "$REF" --only short-printf --only color-status --only list-of-strings --runs 11
python3 tools/bench_scripts.py "$NEW" --previous "$OLD" --bash "$REF" --timing started --runs 15 --case case-dynamic-192 --case case-group-192 --case case-retest-192 --case case-function-early --case case-function-miss --case case-function-late --case case-function-dynamic
cc -O2 tools/bench_spawn.c -o "$TMPDIR/tonari-bench-spawn"
python3 tools/bench_scripts.py "$NEW" --previous "$OLD" --bash "$REF" --spawn-control "$TMPDIR/tonari-bench-spawn" --timing started --runs 11 --case external --case redirect-stderr --case pipeline --case merged-pipeline
```

<a id="editor-color-paint"></a>

## 2026-12-03 · Syntax colors and terminal redraws / 入力行の色付けと再描画

Apple M1, macOS 27.2.1, warm APFS. Previous and revised macOS arm64 releases used fresh PGO. Each participant ran in a fresh 24×120 PTY, rotated across three warmups and 31 measured trials, with GNU Bash 5.3.20 and fish 4.8.0. Each trial submits the edited command and verifies its argument count and bytes. Times below are median / p95 milliseconds from the key to receipt of the colored glyph at the PTY. The plain ASCII, color-disabled and Bash cases measure the first glyph. The consecutive-keys row pools four individually acknowledged keystrokes per trial. These timings include shell work and PTY delivery.

| Input | Previous Tonari | Revised Tonari | Revised, colors off | fish | Bash |
|---|---:|---:|---:|---:|---:|
| plain ASCII | 0.045 / 0.072 | 0.041 / 0.090 | 0.042 / 0.077 | 0.100 / 0.142 | 0.040 / 0.060 |
| quoted ASCII | 0.053 / 0.079 | 0.044 / 0.074 | 0.042 / 0.077 | 0.095 / 0.168 | 0.038 / 0.079 |
| command becomes valid | 0.132 / 0.162 | 0.131 / 0.165 | 0.056 / 0.101 | 0.151 / 0.204 | 0.047 / 0.080 |
| variable start | 0.052 / 0.081 | 0.045 / 0.079 | 0.050 / 0.098 | 0.148 / 0.193 | 0.043 / 0.060 |
| Japanese commit | 0.062 / 0.098 | 0.066 / 0.101 | 0.067 / 0.091 | 0.116 / 0.154 | 0.057 / 0.095 |
| consecutive quoted keys | 0.027 / 0.051 | 0.026 / 0.066 | 0.026 / 0.058 | 0.050 / 0.132 | 0.020 / 0.063 |
| 1541B Japanese prefix | 0.068 / 0.099 | 0.063 / 0.092 | 0.055 / 0.080 | 0.129 / 0.184 | 0.088 / 0.129 |
| 3077B Japanese prefix | 0.067 / 0.109 | 0.052 / 0.087 | 0.061 / 0.104 | 0.141 / 0.186 | 0.113 / 0.150 |
| 6149B Japanese prefix | 0.069 / 0.096 | 0.050 / 0.074 | 0.057 / 0.107 | 0.317 / 0.347 | 0.178 / 0.217 |
| 128 colored variables | 0.065 / 0.086 | 0.067 / 0.101 | 0.063 / 0.092 | 0.141 / 0.195 | 0.056 / 0.093 |
| 512 colored variables | 0.084 / 0.123 | 0.079 / 0.113 | 0.060 / 0.104 | 0.177 / 0.225 | 0.064 / 0.101 |
| 2048 colored variables | 0.143 / 0.176 | 0.106 / 0.147 | 0.060 / 0.093 | 0.638 / 0.791 | 0.119 / 0.161 |

The Japanese prefixes place a single-quoted literal before the final key. The variable fixture puts repeated `$Q,` inside double quotes and then appends 猫. These paths exercise the literal scanner and the alignment of many ASCII style boundaries in a mixed-script draft. In a second run with the two Tonari executables reversed, the 6,149-byte literal took 0.075 → 0.058 ms, the 2,048-variable draft took 0.140 → 0.111 ms, and plain ASCII took 0.051 → 0.060 ms. The data support a gain for the larger drafts. For ordinary short keys differences are small and vary between runs.

For Ctrl-L, each field is the literal text `branch=$Q/path=$Q ` inside a quoted argument, followed by a final @ marker. The longer drafts wrap or use a viewport. Times end at that marker. Byte counts include the prompt and terminal control sequences through the marker. Each cell gives median / p95 ms · median bytes. Bash and fish have their own screen layouts.

| Full repaint | Previous Tonari | Revised Tonari | fish | Bash |
|---|---:|---:|---:|---:|
| redraw 1 status fields | 0.072 / 0.119 · 125 | 0.070 / 0.115 · 93 | 0.214 / 0.277 · 163 | 0.064 / 0.105 · 39 |
| redraw 8 status fields | 0.065 / 0.118 · 674 | 0.071 / 0.112 · 418 | 0.216 / 0.281 · 437 | 0.080 / 0.123 · 165 |
| redraw 128 status fields | 0.235 / 0.286 · 6,226 | 0.111 / 0.149 · 3,698 | 0.470 / 0.553 · 5,201 | 0.146 / 0.172 · 2,325 |

In a second 31-sample rotation, the 128-field median was 0.224 → 0.115 ms. Every trial sent 6,226 → 3,698 bytes up to the marker. Adjacent syntax colors now transition directly, and neutral gaps and the end of a drawing range still restore foreground and underline. This reduces PTY traffic even for short lines. Eight fields show why fewer output bytes alone do not establish a latency improvement for a small repaint.

| Distribution build | Previous file / machine code, bytes | Revised file / machine code, bytes |
|---|---:|---:|
| Signed macOS arm64 with fresh PGO | 2,065,008 / 1,871,920 | 2,065,008 / 1,871,696 |
| Linux x86-64-v3 static musl PIE, common profile | 2,730,072 / 2,486,674 | 2,731,608 / 2,488,224 |

Both whole files remain above the project guidelines. Linux adds 1,536 bytes while macOS machine code shrinks by 224 bytes. Seven Linux editor tests passed under x86-64 translation on Debian with GNU Bash 5.2.15. Native Linux latency was unmeasured. The independent check compared 110 full redraws with color attributes and cursor movement normalized, plus 22 submitted-output checks and 40 targeted Unicode/CRLF cases. [Wrap and cursor witness](compatibility.md#editor-color-paint)

日本語の長い単一引用符内は閉じ引用符までまとめて走査する。色境界の両側が ASCII なら CRLF を考慮して即座に位置を決め、隣り合う色は次の色を直接指定する。短い英字入力では前後差が試行順で逆転した。大きな入力は色の決まった文字が届くまで、Ctrl-L は再描画の末尾までを実機で測り、どちらも最後に Enter が渡す引数を照合した。

```sh
python3 tools/bench_key_paint.py "$after" --previous "$before" --fish "$fish" --bash "$bash" --runs 31
python3 tools/bench_key_paint.py "$after" --previous "$before" --fish "$fish" --bash "$bash" --runs 31 --redraw
```

<a id="builtin-output-trial"></a>

## 2026-12-03 · Display with echo and printf / echo・printf の表示速度

Apple M1, macOS 27.2.1, arm64 native distribution binaries built with fresh PGO, GNU Bash 5.3.20, LC_ALL=C. Each row gives the median / p95 in milliseconds across 31 samples per shell after two warmups, with shuffled execution order. The PTY sample starts at the first write of the interactive command and ends when its formatted status line is visible. In the loop tests the shell has already started and the operand is in a variable. The timer includes sourcing the short loop, writing all output through a pipe, draining it and exiting. The harness checks the exact bytes and exit status for every sample. Short and colored output uses 2,000 calls, and the 1/2/4 KiB and escape-density tests use 600. The decimal row number changes with every call. The list prints four arguments per call. An operand marked sparse ends in a single escaped tab. The colored status includes two ANSI SGR escapes. [Workloads and byte checks](../tools/bench_output.py)

| Operation | Previous Tonari | Revised Tonari | Bash |
|---|---:|---:|---:|
| pty-status-line | 0.126 / 0.170 | 0.130 / 0.162 | 0.143 / 0.168 |
| short-echo | 1.954 / 2.195 | 1.953 / 2.123 | 6.528 / 7.271 |
| short-printf | 1.835 / 2.088 | 1.803 / 1.986 | 6.357 / 6.689 |
| status-line | 2.054 / 2.230 | 2.001 / 2.188 | 7.606 / 7.840 |
| short-echo-e | 1.975 / 2.369 | 1.982 / 2.235 | 6.907 / 7.201 |
| short-printf-b | 2.025 / 2.329 | 2.008 / 2.773 | 7.251 / 8.011 |
| list-of-strings | 2.390 / 2.662 | 2.250 / 2.671 | 11.883 / 12.424 |
| printf-b-plain-1024 | 2.890 / 3.079 | 1.222 / 1.435 | 10.658 / 11.068 |
| echo-e-plain-1024 | 1.182 / 1.364 | 1.192 / 1.348 | 10.720 / 11.235 |
| printf-b-sparse-1024 | 2.906 / 3.145 | 1.205 / 1.358 | 10.691 / 11.005 |
| echo-e-sparse-1024 | 2.508 / 2.719 | 1.203 / 1.419 | 10.754 / 11.125 |
| printf-b-plain-2048 | 4.498 / 5.240 | 1.513 / 1.691 | 18.690 / 19.177 |
| echo-e-plain-2048 | 1.530 / 1.801 | 1.497 / 1.749 | 18.802 / 19.229 |
| printf-b-sparse-2048 | 4.428 / 4.754 | 1.528 / 1.812 | 18.628 / 18.963 |
| echo-e-sparse-2048 | 4.100 / 4.311 | 1.524 / 1.836 | 18.861 / 19.170 |
| printf-b-plain-4096 | 7.583 / 7.931 | 2.191 / 2.379 | 33.544 / 34.103 |
| echo-e-plain-4096 | 2.273 / 3.428 | 2.242 / 2.498 | 34.119 / 34.594 |
| printf-b-sparse-4096 | 7.458 / 7.858 | 2.148 / 2.598 | 32.863 / 33.888 |
| echo-e-sparse-4096 | 7.300 / 7.605 | 2.250 / 2.430 | 34.010 / 34.697 |
| printf-b-consecutive | 2.146 / 2.759 | 1.849 / 3.333 | 9.902 / 10.694 |
| printf-b-alternating | 2.536 / 2.765 | 2.265 / 2.527 | 9.849 / 10.102 |
| printf-b-gap-4 | 2.648 / 2.812 | 2.397 / 2.726 | 9.982 / 10.392 |
| printf-b-gap-8 | 2.690 / 2.930 | 2.365 / 2.549 | 9.994 / 10.283 |
| color-status | 2.169 / 2.326 | 1.952 / 2.105 | 7.480 / 7.817 |

With the Tonari participants reversed over 25 samples, sparse 1 KiB `printf '%b'` took 2.758 → 1.115 ms, and 4 KiB took 7.317 → 2.106 ms. Four short strings per call took 2.197 → 2.116 ms. For the colored status, 41 reversed samples gave 2.144 → 1.932 ms per 2,000 calls. On the short status line the reversed medians were 1.940 → 1.948 ms. One ordinary line at the prompt and an escape-free `echo -e` showed little change.

`echo` and ordinary stdout `printf` now share one reusable buffer with a 4 KiB retention limit. A stdout call owns its buffer across any nested call and drops oversized buffers after writing. A separate-buffer prototype compared to the revised decoder alone took 2.054 vs 2.242 ms for the four-string list in 31 common-profile samples. The shared version keeps only one idle buffer. For `%b` with the default width and precision, `render` decodes directly into the final destination. Its diagnostic callback exposes only complete lines preceding the current operand. The first decoder trial searched for the next backslash at every literal run. That slowed alternating literal bytes and escapes from 2.491 to 3.512 ms. Retaining the byte loop for the first four literal bytes of a run removed that regression. Both decoders handle any remaining long span with a bulk copy.

| Distribution | Before, file / machine code (bytes) | After, file / machine code (bytes) |
|---|---:|---:|
| macOS arm64, fresh PGO, linker-signed | 2,064,992 / 1,872,488 | 2,065,008 / 1,871,920 |
| Linux x86-64-v3, same PGO profile, static musl PIE | 2,731,704 / 2,488,320 | 2,730,072 / 2,486,674 |

Both whole files remain over the maintenance guidelines. The macOS file grew by 16 bytes as machine code shrank by 568. Linux machine code shrank by 1,646 bytes. Linux checks ran under x86-64 translation with GNU Bash 5.2.15 on Debian and the de_DE.UTF-8 locale installed. The earlier Alpine run lacked the locale command and its musl-linked reference Bash returned different strftime results. Linux native timings are unmeasured.

再現は下記のコマンドで行う。短い対話表示は入力送信から実際の表示まで、繰り返しは起動済みシェルが出す通番付きの全バイトを検証する。長い文字列のエスケープ解釈と、複数行の短い文字列出力で短縮を確認した。通常の1行表示は測定のばらつきの範囲だった。Linux は静的リンクと動作を確認し、実機での速度測定は macOS で行った。

```sh
python3 tools/bench_output.py "$before" "$after" "$bash" --runs 31
python3 tools/bench_output.py "$after" "$before" --runs 25 --only printf-b-sparse --only list-of --only status-line
```

<a id="qwen-startup-history"></a>

## 2026-12-03 · Startup with a custom text history / テキスト履歴を使う場合の起動時間

Apple M1, macOS 27.2.1, warm APFS, GNU Bash 5.3.20. A fresh controlling PTY launched each shell. The history fixture sets an explicit non-default HISTFILE, HISTSIZE=500 and HISTFILESIZE=-1, allowing all saved rows to remain on disk. Every sample verifies that the first Up and Enter executes the final saved command and returns its unique output. The fixture also checks that its history file is unchanged. Participants ran in shuffled order, with two warmups and 41 measured samples each. Values are median / p95 milliseconds. Both native release builds used fresh PGO. [Trial design and Qwen's suggestions](engineering-notes.md)

| Operation | Previous Tonari | Revised Tonari | Bash |
|---|---:|---:|---:|
| Clean PTY, first prompt | 3.328 / 4.507 | 3.231 / 6.060 | 8.516 / 15.155 |
| Interactive rc defining 80 functions, first prompt | 3.485 / 3.819 | 3.490 / 3.993 | 8.547 / 9.401 |
| Short noninteractive command, launch through exit | 4.111 / 4.902 | 4.200 / 5.447 | 9.460 / 11.363 |
| 500 saved commands, first prompt | 3.200 / 3.875 | 3.182 / 3.670 | 8.236 / 9.393 |
| 40,000 saved commands, first prompt | 5.571 / 6.133 | 4.927 / 5.362 | 14.206 / 15.716 |
| 160,000 saved commands, first prompt | 11.897 / 12.674 | 9.539 / 10.224 | 31.046 / 32.975 |
| 500 saved commands, first Up and Enter through output | 0.118 / 0.142 | 0.118 / 0.148 | 0.096 / 0.131 |
| 40,000 saved commands, first Up and Enter through output | 0.133 / 0.174 | 0.135 / 0.178 | 0.097 / 0.155 |
| 160,000 saved commands, first Up and Enter through output | 0.149 / 0.187 | 0.145 / 0.183 | 0.101 / 0.155 |

A second series reversed the Tonari participants. First-prompt medians for 40,000 commands were 5.509 → 5.021 ms, and for 160,000 commands 12.094 → 9.786 ms. The clean-prompt medians in that series were 3.141 → 3.100 ms. In a separate 31-sample run of `tools/bench_startup.py`, the user inputrc scenario measured 3.363 → 3.372 ms and an 8 MiB default journal measured 4.223 → 4.228 ms to the first prompt.

At `read_history_file`, a regular unmarked text file of at least 128 KiB with a bounded history limit can use the new path. `read_history_blocks` validates complete lines in file order. `read_bounded_plain` counts the commands displaced within each 64 KiB block, updates the event base, and materializes the surviving rows. A partial UTF-8 error still imports the complete preceding lines. Timestamped and multiline input, incremental reads and very large limits use the existing decoder. The first prototype held whole input blocks until enough subsequent entries arrived. On the same saved training profile, 31 interleaved sessions measured first prompt for the prototype and final implementation at 4.095 / 4.802 ms for 40,000 commands and 6.506 / 9.619 ms for 160,000 commands.

The first approach retained blank padding with each command. For 540 blocks of 64 KiB, each with a single short command and blank lines, the previous release needed 3.16 MiB peak RSS, the rejected prototype 34.5 MiB and the direct block reader 3.20–3.22 MiB. A later trial counted every logical command twice even when the entire file fit in memory. With 100,000 rows and HISTSIZE=100000, independent paired runs measured a single import at 12.421 → 12.356 ms on the previous and final common-profile releases. With HISTSIZE=4096, the medians were 11.458 → 10.435 ms. The final code selects the one-pass reader when a full block cannot displace the configured number of commands.

| Distribution build | Before, file / machine code (bytes) | After, file / machine code (bytes) |
|---|---:|---:|
| Signed macOS arm64, fresh PGO | 2,064,992 / 1,869,940 | 2,064,992 / 1,872,488 |
| macOS arm64, same profile | 2,064,992 / 1,869,940 | 2,064,992 / 1,873,672 |
| Linux x86-64-v3 static musl PIE, same profile | 2,728,088 / 2,484,677 | 2,731,704 / 2,488,320 |

Both complete executables are above the maintenance guidelines. The added code handles bounded plain history and preserves the partial read position. The macOS release passed strict signature verification and linked only libSystem. Both cross-built Linux executables passed the static PIE and shared-dependency checks. Docker ran the candidate's history cases with translated amd64 executables and GNU Bash 5.2.37. Alpine's BusyBox grep was also exposed at the /usr/bin/grep path used by the suite. Native Linux startup timings remain open.

```sh
PYTHONPATH=tools python3 tools/ci/whole-startup.py "$before" "$after" "$bash" --runs 41 \
  --only clean-interactive --only agent-c --only configured-interactive --only custom-plain-history
PYTHONPATH=tools python3 tools/ci/whole-startup.py "$after" "$before" "$bash" --runs 41 \
  --only clean-interactive --only custom-plain-history
python3 tools/bench_startup.py "$before" "$after" --bash "$bash" --runs 31
```

独自指定のテキスト履歴を保持件数500で読み、最初のプロンプトと、最初の上矢印・Enterから保存コマンドの出力までを別々に測定した。ファイル上の古い履歴を検証する処理は残し、捨てる行の文字列割り当てを削った。空行が多いファイルでメモリを余計に保持する試作と、保持上限が十分大きい場合にも二度走査する試作は見直した。通常のジャーナル、タイムスタンプ付き履歴と Linux 実機の速度には、この短縮量を当てはめていない。

<a id="qa24-relative"></a>

## 2026-12-03 · Relative hashes on directory change / 相対コマンドキャッシュの再検査

The first automated coverage review repeated the previous missed target on the signed M1 build. With 256 automatic relative hashes, 16 × `cd .` took 42.949 ms, and eight directory round trips took 42.969 ms (Bash 5.3.20 took 2.874 and 2.935 ms). Each directory change rechecks all 256 paths. The old implementation built a separate `CString` for each of the 4,096 checks. The change reuses one growable buffer per directory change, retaining the checks for NUL, file type and effective execute permission. [Previous measurements](#supervised-lookup) · [Implementation](../src/execute/hash.rs)

Native Apple M1, macOS 27.2.1, warm APFS, five warmups and 31 interleaved samples per shell, timed after cache setup. Cells show median / p95 milliseconds. Both signed versions used their respective native release PGO training.

| Already-started shell | Before | After | Bash |
|---|---:|---:|---:|
| 16 × `cd .`, 256 relative paths | 42.894 / 45.710 | 42.417 / 44.081 | 2.827 / 3.043 |
| 8 round trips, 256 relative paths | 42.641 / 43.622 | 42.236 / 43.126 | 2.840 / 3.113 |
| 8 round trips, order reversed | 42.927 / 44.753 | 42.395 / 42.964 | 2.803 / 3.102 |
| 16 × `cd .`, order reversed | 43.823 / 58.986 | 43.857 / 52.179 | 3.050 / 3.695 |
| 16 × `cd .`, 256 absolute paths | 1.681 / 2.136 | 1.649 / 1.829 | 2.811 / 3.029 |
| 256 × `cd .`, 2,048 explicit bindings | 0.841 / 0.888 | 0.836 / 0.864 | 2.654 / 2.713 |
| 512 × `hash p0`, first PATH entry wins | 5.696 / 5.864 | 5.679 / 6.316 | 8.450 / 9.080 |

In two additional 21-sample trials, both versions used the same saved PGO profile. Round-trip medians fell from 43.134 to 42.778 ms and from 43.114 to 42.752 ms with participant order reversed. The common-profile `cd .` medians fell from 43.242 to 42.847 ms and 43.031 to 42.721 ms. With fresh PGO, the reversed `cd .` run was noisier and showed no median gain. The round trips improved in all four comparisons. The unchanged controls do not establish a speed change. An independent smaller-cache witness found no clear change with one cached name and a 0.46% paired reduction with eight. Both relative workloads remain around 15 times Bash time. Bash kept stale hashes that Tonari deliberately dropped when an executable disappeared during a directory change.

| Distribution build | Before, file / code (bytes) | After, file / code (bytes) |
|---|---:|---:|
| macOS arm64, fresh PGO | 2,064,992 / 1,870,792 | 2,064,992 / 1,869,940 |
| macOS arm64, same saved profile | 2,064,992 / 1,870,792 | 2,064,992 / 1,871,064 |
| Linux x86-64-v3 musl static PIE, same saved profile | 2,727,928 / 2,484,536 | 2,728,088 / 2,484,677 |

The macOS file size was constant and machine-code size depended on training. The Linux cross-build grew 160 file bytes and 141 machine-code bytes, passed static PIE and dependency checks and six regression tests under translation. Native Linux timing remains open. Both files remain over their size guidelines. We kept the change for the repeatable directory-switch improvement with the existing cache invalidation behavior. On macOS, the independent reviewer also verified failed directory changes, `pushd`, `popd`, interactive backward/forward navigation and long relative paths.

```sh
python3 tools/bench_scripts.py "$after" --previous "$before" --bash "$bash" --timing started --runs 31 \
  --case hash-cd-relative --case hash-cd-switch --case hash-cd-absolute \
  --case hash-cd-explicit-many --case hash-dotted-winner
python3 tools/bench_scripts.py "$before" --previous "$after" --bash "$bash" --timing started --runs 31 \
  --case hash-cd-switch --case hash-cd-relative
```

自動登録した相対パス256件を保持し、ディレクトリを8往復する実測では、バイナリ順と学習条件を変えた4回とも中央値が約0.4〜0.5 ms短縮した。毎回の検査で使うパス領域だけを再利用し、移動時に消えた実行先は以前どおり失効させる。`cd .` 単独の改善は再学習・逆順の測定で再現しなかった。Linux は変換実行での機能確認とサイズ比較まで。

<a id="supervised-lookup"></a>

## 2026-12-02 · Command hashing and directory changes / コマンドキャッシュとディレクトリ移動

Apple M1, macOS 27.2.1, warm APFS, GNU Bash 5.3.20. Each cell gives median / p95 milliseconds for 21 interleaved samples after five warmups per shell. The runner populated the cache before the timing marker, then checked the script's output and exit status. “Before” is the signed post-audit release, “After” the signed candidate that also fixes the later `REMOVE RUN LOOK` finding. Both include PGO. [Behavior and regressions](compatibility.md#supervised-lookup)

| Already-started shell workload | Tonari before | Tonari after | Bash |
|---|---:|---:|---:|
| 256 × `cd .`, 2,048 explicit bindings | 1.891 / 2.095 | 0.961 / 1.021 | 2.922 / 3.129 |
| 16 × `cd .`, 256 automatic absolute paths | 2.078 / 2.367 | 1.955 / 2.370 | 3.308 / 3.697 |
| 16 × `cd .`, 256 automatic relative paths | 45.196 / 46.986 | 45.377 / 46.644 | 3.312 / 3.723 |
| 8 directory round trips, 256 automatic relative paths | 45.459 / 47.489 | 45.454 / 46.066 | 3.414 / 3.706 |
| 512 × `hash p0`, first PATH entry `./hash-bin` | 6.333 / 6.671 | 6.548 / 7.113 | 9.246 / 9.826 |

`Table::directory_changed` can skip walking the table when it has no automatic relative bindings. For relative bindings it still verifies that each path survives every change of directory. Deferring that check took 1.990 ms for the third workload, previously 44.306 ms in that trial. The candidate revived a stale entry and could change the parent's lookup after a query in command substitution. We discarded it. The two relative-directory workloads remain over 13× Bash time. [Regression tests](../tests/shell.py)

In the first working alias fix, `hash::search_in` checked directory identity even when the first entry won. The final version inspects earlier dotted components only when they preceded the winner. A separate interleaved comparison of the last row measured 7.325 / 7.805 ms for the first fix, 6.495 / 7.177 for the final build and 9.328 / 9.818 for Bash. The final median still exceeds two thirds of Bash time. The first fix used the baseline training profile and the final build used fresh training. An earlier comparison using the same training profile also improved from 7.016 to 6.026 ms.

```sh
python3 tools/bench_scripts.py "$after" --previous "$before" --bash "$bash" --timing started --runs 21 \
  --case hash-cd-explicit-many --case hash-cd-absolute --case hash-cd-relative \
  --case hash-cd-switch --case hash-dotted-winner
python3 tools/bench_scripts.py "$after" --previous "$first_fix" --bash "$bash" \
  --timing started --runs 21 --case hash-dotted-winner
```

| Distribution build | Before, file / machine code (bytes) | After, file / machine code (bytes) | Change (bytes) |
|---|---:|---:|---:|
| macOS arm64, signed, fresh native PGO | 2,064,992 / 1,865,068 | 2,064,992 / 1,870,792 | 0 / +5,724 |
| Linux x86-64-v3, static musl PIE, common PGO profile | 2,732,152 / 2,488,751 | 2,727,928 / 2,484,536 | −4,224 / −4,215 |

The macOS build passed strict signature verification and linked only libSystem. The Linux pair used the same source path, nightly-2026-11-20, `opt-level=s` and the baseline training profile from translated Docker. The final ELF passed static PIE and dependency checks and six shell regression tests under translation with GNU Bash 5.2.37. Native Linux timings and native CI size remain open. Both files exceed the project size guidelines.

M1 実機では、明示登録2,048件を保持したままの `cd` 256回が中央値1.891 msから0.961 msになった。一方、自動登録した相対パスはディレクトリを離れた時点で失効させる必要がある。確認を遅らせる試作は古い実行先を復活させたため採用しなかった。相対パス256件での移動と、先頭のドット付きディレクトリからの反復探索は引き続き速度目標を超える。Linux は変換実行で機能を確認した。

<a id="qwen-hash-control"></a>

## 2026-12-02 · Native control for a local-model diagnosis / ローカルモデルの速度診断の対照

The local model saw the earlier implementation and the workload for `hash -p`. The following measurements were withheld from it. The M1 ran the saved signed releases on macOS 27.2.1 and warm APFS. Five warmups preceded eleven interleaved samples per shell. The runner checked the result and timed the script in an already-started shell. [Prior audit](#builtin-lookup-audit)

| 128 names bound to one pathname, 128 calls | Median ms | p95 ms |
|---|---:|---:|
| Tonari before the lookup audit | 54.559 | 56.788 |
| Tonari after the lookup audit | 2.625 | 3.108 |
| GNU Bash 5.3.20 | 55.656 | 57.804 |

`python3 tools/bench_scripts.py "$after" --previous "$before" --bash "$bash" --runs 11 --timing started --case hash-bind-many`. 両版とも `hash -p / a b` は終了値1・診断2行で、通常のファイルを指定すると両方の名前が同じパスに解決された。これは既存修正の再計測である。

<a id="audit-pgo"></a>

## 2026-12-02 · PGO on the audited shell / 監査後のシェルでの PGO 比較

Both source snapshots are from the [builtin and lookup audit](#builtin-lookup-audit). The starting snapshot includes the earlier Gemini audit fixes over `f4dac07`. The final snapshot adds the builtin, lookup, startup and locale-table changes. To isolate the effect of profile-guided optimization (PGO), compare the two `s` rows within a column. To measure the effect of the source changes, compare the two columns within a row.

| Linux x86-64-v3 static PIE | Starting file / .text (bytes) | Final file / .text (bytes) | Source change, file / .text (bytes) |
|---|---:|---:|---:|
| `opt-level=2`, PGO off, preceding audit | 3,117,464 / 2,849,042 | 3,109,720 / 2,846,290 | −7,744 / −2,752 |
| `opt-level=s`, PGO off | 2,423,032 / 2,176,814 | 2,416,824 / 2,175,611 | −6,208 / −1,203 |
| `opt-level=s`, fresh PGO | 2,736,408 / 2,488,157 | 2,732,152 / 2,488,751 | −4,256 / +594 |

The four `s` builds used nightly-2026-11-20 on the same M1 host and source path with rebuilt std and panic_abort, LTO, self-contained musl, ICF and packed relative relocations. Each instrumented binary ran the unmodified project workload once under Docker Desktop with `--platform linux/amd64` and BusyBox 1.37. Each training run checked its output. The merged profiles had 18,431,334 and 18,439,888 total counts. The two PGO builds passed the same workload again after instrumentation had been removed. All four final ELFs passed the static PIE and dependency checks. The Linux figures measure cross-built files. Native Linux latency and the CI-produced file size remain open. [Release flags](../tools/build-release.sh) · [Training workload](../tools/pgo-workload.sh)

On native Apple M1, the final signed file at `opt-level=s` grew from 1,965,472 to 2,064,992 bytes with PGO (+99,520). Its `__TEXT,__text` grew from 1,769,376 to 1,865,068 bytes (+95,692). Both binaries passed strict signature verification and linked only libSystem. The PGO binary is the same signed distribution measured in the preceding audit.

macOS 27.2.1, warm APFS, GNU Bash 5.3.20. Each row reports median / p95 milliseconds across 21 interleaved samples per program. Script runs used five warmups and timed from the ready marker through shell exit, checking output, diagnostics and status. Interactive runs used three warmups and a PTY, recorded the visible prompt and first echoed key, then verified the command entered.

| Native M1 operation | Tonari, PGO off | Tonari, PGO on | Bash |
|---|---:|---:|---:|
| Arithmetic loop, 10,000 additions | 2.588 / 2.855 | 1.757 / 2.317 | 15.164 / 15.833 |
| 4,000 function calls with a local and addition | 5.609 / 5.869 | 3.982 / 4.420 | 17.649 / 18.373 |
| Split 32 fields of 128 bytes, 400 times | 2.338 / 2.530 | 2.260 / 2.382 | 18.142 / 18.587 |
| Full help listing, 512 times | 1.740 / 1.870 | 1.681 / 1.899 | 33.830 / 35.316 |
| Bind 128 hash names, 128 times | 2.742 / 3.019 | 2.577 / 2.805 | 55.804 / 59.251 |
| Clean interactive startup to first prompt | 3.105 / 3.412 | 2.936 / 3.598 | 7.825 / 8.555 |
| First key echo at that prompt | 0.039 / 0.046 | 0.033 / 0.047 | 0.032 / 0.049 |
| Startup to prompt with user inputrc | 3.085 / 3.804 | 3.090 / 3.624 | 7.944 / 9.389 |
| Startup to prompt with 8 MiB Tonari history | 3.917 / 4.528 | 3.889 / 4.550 | — |

A second 21-sample run reversed the order of the Tonari participants and tested functions before arithmetic. Median function time fell from 5.480 to 3.871 ms with PGO (Bash 17.270), and arithmetic fell from 2.555 to 1.666 ms (Bash 14.879).

```sh
python3 tools/bench_scripts.py "$pgo" --previous "$plain" --bash "$bash" --runs 21 --timing started \
  --case arithmetic --case functions --case field-split --case builtin-help-list --case hash-bind-many
python3 tools/bench_startup.py "$plain" "$pgo" --bash "$bash" --runs 21
```

4通りの Linux ビルドで336ロケール・3日付の `printf` 出力が前回と同じ SHA-256 になった。最終 PGO 版では組み込み順序・コマンド探索・起動環境・時刻設定に関するテスト5件も通過した。同じ最終ソース、同じ `opt-level=s` で PGO を加えると、Linux ファイル全体は315,328バイト増えた。M1 実機では算術と関数呼び出しの所要時間が約3割減った。最初のプロンプトまでの差は設定により小さく、初回キー表示の差も小さかった。

<a id="builtin-lookup-audit"></a>

## 2026-12-02 · Builtin listing, hash lookup and locale tables / 組み込み一覧・コマンド探索・時刻表

Apple M1 on macOS 27.2.1, warm APFS, GNU Bash 5.3.20. The baseline is the preceding audit's signed local build over `f4dac07`. Each throughput sample starts after the shell's ready marker. Thirteen measured samples follow three warmups, rotating the programs on each round. The first corrected listing build has the revised builtin order and help flags, with its earlier sorting, indexing and output path. It replays the baseline PGO profile. The integrated macOS distributions use independent native training. [Audit and checks](engineering-notes.md#builtin-lookup-audit)

| Operation | Baseline (ms) | First version (ms) | Final (ms) | Bash (ms) |
|---|---:|---:|---:|---:|
| 512 enabled-builtin listings | 33.723 | 33.193 | 1.944 | 34.919 |
| 512 full help listings | 32.011 | 32.001 | 1.569 | 32.616 |
| 2,048 exact help topics | 2.977 | 2.949 | 2.850 | 9.114 |
| 2,048 prefix help topics | 4.867 | 4.868 | 2.892 | 9.787 |
| 128 hash names bound to one path, 128 calls | 53.075 | 52.842 | 2.499 | 54.139 |

Final p95 was 2.057 ms for the enabled-builtin list, 1.614 ms for full help, and 2.529 ms for hash binding. The corresponding baseline p95 values were 35.436, 32.134 and 53.565 ms. The first version of the hash workload used the previous per-operand pathname check. A 31-sample clean `-c :` control took 3.353 → 3.200 ms, with 7.694 ms for Bash. With inherited IFS, PS4 and both option lists, the results were 3.368 → 3.204 ms, with 7.774 ms for Bash. Thirteen PTY runs with `tools/bench_key_paint.py` measured a median 0.097 → 0.060 ms to display a plain ASCII key (Bash 0.072, fish 4.8.0 0.116). Its p95 was 0.127 → 0.143 ms.

`enable -p` and bare `help` previously made one output write per newline. Both now buffer the listing, check the final flush, and share the sorted builtin registry. Bash's bare help screen has different contents. The synopsis and prefix tests select the same `printf` topic in both shells. With 128 names and 128 invocations, `hash -p` previously performed 16,384 directory checks on the supplied pathname. The updated implementation performs 128. The operand loop still applies each binding and emits each applicable diagnostic.

```sh
python3 tools/bench_scripts.py "$new" --previous "$old" --bash "$bash" --runs 13 --timing started \
  --case builtin-enable-list --case builtin-help-list --case builtin-help-synopsis \
  --case builtin-help-prefix --case hash-bind-many --case locale-time-names
```

| Architecture and build | Starting file / machine code (bytes) | Final file / machine code (bytes) | Change |
|---|---:|---:|---:|
| Native macOS arm64, signed distribution, fresh PGO | 2,064,992 / 1,866,960 | 2,064,992 / 1,865,068 | 0 / −1,892 |
| Linux x86-64-v3 musl, cross-built on M1 without PGO | 3,117,464 / 2,849,042 | 3,109,720 / 2,846,290 | −7,744 / −2,752 |

On Linux, the same final source with the preceding locale representation produced 3,114,808 bytes, including 2,846,274 bytes of machine code. The table change alone saved 5,088 file bytes. Its .rodata fell from 232,886 to 227,766 bytes. Two offset and length tables with 6,256 entries each became 6,457 offsets and 808 lengths. Of the new offsets, 201 are padding. Three dates for each of 336 locales gave identical 118,193 output bytes across all three Linux binaries through the shell's normal printf entry point. The output SHA-256 was `6bf2d893634e85e8d0784a59c3b5c26c293175de6746dfd90842b24890f7cf48`.

The Linux comparison uses nightly-2026-11-20, the same source directory for each build, rebuilt std and panic_abort, release LTO, x86-64-v3, self-contained musl, ICF and packed relative relocations. All three were stripped static PIE executables without INTERP or NEEDED entries. Docker Desktop supplied translated Linux functional checks. Native x86-64 release training, size and latency remain unmeasured. The native Apple distribution passed the strict signature check and linked only libSystem. Its complete file remains 64,992 bytes over the maintenance guideline. The Darwin build does not link the musl LC_TIME tables.

On the M1, a direct native Rust reader of the bundled tables visited the day, month, AM/PM and era entries of every named locale 384 times per sample and consumed the length of each returned string through a compiler barrier. The median of 31 samples was 7.907 → 7.962 ms (p95 7.918 → 8.034). This measures a sub-1% cost in the isolated reader. For the ordinary native shell, 4,096 complete `printf -v` calls using `%(%A %B)T` took 3.034 → 2.967 ms, with 15.089 ms for Bash. Darwin uses its system strftime for this workload.

日本語の曜日や月名を含む全336ロケールを3日付で照合した。Linux のファイル差は M1 で同条件にクロスビルドした実測で、配布用のネイティブ PGO ビルドは今回の計測に含まない。macOS の署名済み配布ファイル全体は同じサイズで、機械語が1,892バイト減った。一覧出力と一括登録では、登録件数や表示内容を維持したまま書き込みとファイル照会の回数を減らした。

<a id="gemini-020"></a>

## 2026-12-02 · v0.2.0 external audit / 外部監査の追試

Apple M1, macOS 27.2.1, warm APFS, GNU Bash 5.3.20. The distribution uses the pinned nightly, rebuilt standard library and native PGO workload from `sh tools/build-release.sh`. Check the signed file with `stat -f %z`, `otool -l` (`__TEXT,__text`), `otool -L` and `codesign --verify --strict`. The table distinguishes isolated experiments from independently trained distributions. [All 47 dispositions](engineering-notes.md#gemini-020)

| Native arm64 image | Signed file (B) | Machine code (B) | Condition |
|---|---:|---:|---|
| v0.2.0, f4dac07 | 2,131,200 | 1,927,460 | Fresh native training |
| Out-of-line eval_builtin alone | 2,081,664 | 1,880,540 | Baseline profile replay |
| Collating-name index and deferred native allocation alone | 2,114,688 | 1,915,628 | Baseline profile replay |
| Out-of-line scalar_setting alone | 2,114,688 | 1,924,000 | Baseline profile replay |
| Borrowed variable keys alone | 2,131,184 | 1,926,644 | Fresh native training |
| Five size and speed changes together (S1/S7/S13/S14 and P4 join) | 2,065,056 | 1,868,936 | Fresh native training |
| Combined audit candidate after independent review | 2,064,992 | 1,866,960 | Fresh native training |

The saved baseline profile SHA-256 was `2193a739f1a05454da1887a8b2b52ccfda90ddce1748ece2776cc5b0a0677a2a`. Replaying it on the five-change build gave the same file size and 1,866,684 text bytes. Borrowed keys alone appeared to save 47,784 text bytes with replay, versus 816 with fresh training. Individual symbol sizes, compiler profile mismatches, placement and segment rounding can all change the whole-file result. Linux read-only-filesystem and PTY checks used translated static musl x86-64 on Docker Desktop. Linux native size and speed remain unmeasured for this candidate.

The reviewed distribution removes 66,208 bytes from the signed file and 60,500 bytes from machine code relative to v0.2.0. It is 64,992 bytes above the macOS guideline and links only to libSystem. The combined build includes the additional signal and terminal-state handling, restart and FD checks along with the size reductions.

The following medians are milliseconds. Runs rotate the binaries on the same machine. Array, alias, locale and printf throughput start after the shell is ready. Binding registration includes startup. Old refers to f4dac07 except where the operation needs a first working implementation for comparison.

| Public entry and sample count | Old / first working | Selected implementation | Bash |
|---|---:|---:|---:|
| 100 captures of `printf '%s%n%s' a count b`, 4 MiB other shell state, 15 | 12.922 | 0.752 | 87.581 |
| Same capture, ordinary session, 21 | 0.656 | 0.592 | 75.691 |
| 500 associative array joins, 23 | 4.311 | 4.037 | 23.954 |
| 500 sparse array joins, 23 | 4.922 | 4.518 | 22.532 |
| 180 evals, alias chain depth 2 / 64 / 150, 11 | 0.794 / 4.946 / 10.168 | 0.790 / 4.676 / 9.530 | 1.406 / 2.888 / 4.905 |
| 1,800 changing patterns, 32 instances of SOH / commercial-at / six, 17 | 8.192 / 8.187 / 8.069 | 7.342 / 7.161 / 7.530 | 9.310 / 16.115 / 12.460 |
| 16,000 uppercase expansions, inherited en_US.UTF-8 / explicit C, 19 | 9.317 / 9.238 | 8.743 / 8.863 | 25.228 / 24.861 |
| 500 export completions, 2 names per call, 21 | 3.178 / 3.181 | 3.056 | 4.634 |
| 2,800 `bind -x` registrations, 256 / 1,024 / 4,096 payload bytes, 6 | 9.43 / 11.94 / 17.78 (first correct) | 8.88 / 9.49 / 10.02 | 27.37 / 48.85 / 131.15 |
| 80 shebangless scripts, 64 / 128 additional FDs, 7 | 112.25 / 95.62 (directory listing) | 90.89 / 85.58 | 111.85 / 105.93 |

For count capture with the 4 MiB variable, p95 was 18.213 → 0.942 ms. Shell state is copied only if a later operation can observe the assignment. Array joins reserve the guaranteed separator bytes in one pass. Summing all lengths first took 5.252 ms for sparse joins. Replacing bulk BTree construction with individual inserts took 6.913 ms versus 2.661 for twelve 8,192-element arrays. Bash took 0.971 ms. Keep bulk construction. Deep alias chains still take about twice Bash time, and linear recursion tracking reached 12.838 ms at depth 150. A sorted symbolic-name table took about 10.1 ms on the changing-pattern workload. The accepted index checks the full spelling after selecting a bucket. Three out-of-line dispatch annotations together slowed 8,000 iterations of `builtin true; command printf %s ''` by 4.1%. The single eval_builtin annotation measured 3.314 ms versus 3.276 on the baseline.

The first correct export implementation sorted visible names and then filtered exports. The selected version filters the live attributes during collection. The p95 for 500 completions was 4.767 ms for the first version and 4.223 for the selected one. In the binding test the editor receives identical `bind -X` output. The 4,096-byte six-run ranges were 17.14–18.65 → 9.79–11.69 ms, and 129.95–137.51 in Bash. For 80 scripts with 128 extra FDs, the old and new ranges were 89.03–112.94 and 82.86–94.41 ms. Darwin's descriptor API also covers FDs above a lowered limit.

On the independently reviewed distribution, a second 21-sample export run gave 2.131 ms for v0.2.0, 2.125 for the first correct version, 2.108 for the final build and 4.052 for Bash. For plain ASCII input to the visible glyph, 13 samples gave medians of 0.020 → 0.021 ms, with 0.018 for Bash and 0.069 for fish 4.8.0. A command changing from invalid to valid reached its new color in 0.087 → 0.091 ms. Repeating a filename hint with 200 unrelated files took 0.097 → 0.111 ms (p95 0.106 → 0.119). The probe lifetime fix adds a small cost on this workload. The measurement uses `sample(shell, "file ghost repeat", 200, home)` from `tools/bench_interactive_review.py` and checks the argument received after Right and Enter.

Reproduce the public workloads with the paths to the compared releases. Use `--state-mib 4` for the resident-state printf row. The changing-pattern loop checks 1,800 successful matches. For the sparse conversion, initialize twelve dense arrays with `({0..8191})` before timing one interior unset in each. For alias depth N, define `a0` through `aN` as a chain ending in `hit=ok`, then run `eval a0` 180 times and verify `hit`. For binding registration, pass two distinct colon-form command bindings of the listed sizes as positional arguments, bind both in a 1,400-iteration loop and compare the resulting dump. The export-completion row uses `timed_operation(shell, home, "completion-export")` from the existing round-three editor driver.

```sh
python3 tools/bench_scripts.py "$new" --previous "$old" --bash "$bash" \
  --timing started --case size-printf-count-capture --state-mib 4 --runs 15
python3 tools/bench_scripts.py "$new" --previous "$old" --bash "$bash" \
  --timing started --case r7-array-assoc --case r7-array-sparse --runs 23
python3 tools/bench_key_paint.py "$new" --previous "$old" --bash "$bash" --fish "$fish" --runs 13
```

M1 の同一 APFS 上でプログラムを交互に起動し、通常の入口から出力・終了状態を検証した。PGO を取り直した配布ファイルを維持目安と比較する。機械語の単独差を合算すると、特にインライン化を共有する変更で過大評価になる。Linux のコンテナは機能検証用であり、ネイティブの経過時間は今回の表に含めていない。

独立レビュー後の配布物は元の版から全体で66,208バイト、機械語で60,500バイト縮小した。維持目安まで残り64,992バイト。通常の1文字の表示は中央値で0.001 ms、200個の無関係なファイルがある場所での候補の再表示は0.014 ms長くなった。

<a id="draft-review"></a>

## 2026-12-01 · Editing, clipboard and startup follow-up / 行編集・コピペ・起動の追加計測

Apple M1, macOS 27.2.1, warm APFS, native locked Cargo release, Homebrew Bash 5.3.20. Programs alternate in private PTYs. Editing times end when the terminal emits the visible marker. Checks read the entire editing buffer or the submitted arguments. A physical display's refresh interval is outside these measurements. The earlier picker, correction, history-ghost and syntax-color measurements are [in the interactive audit](#interactive-review).

| Operation | Earlier | Updated | Bash | Unit |
|---|---:|---:|---:|---|
| Up + visible character, 32 / 64 / 128 KiB per row | 1.508 / 2.938 / 5.610 | 0.184 / 0.235 / 0.275 | — | median ms |
| Down + visible character, same rows | 1.481 / 2.854 / 5.610 | 0.124 / 0.174 / 0.239 | — | median ms |
| 32 Alt-Enter then one character, 4 KiB | 0.763 | 0.761 | 2.074 | median ms |
| 32 Alt-Enter, 64 KiB past the syntax-color limit | 0.234 | 0.230 | 19.530 | median ms |
| vi 2,048 puts before a 16 / 64 KiB suffix | 1.891 / 2.778 | 0.305 / 0.212 | 25.253 / 62.323 | median ms |

The arrow and newline series used 11 sessions per program after two warmups. At 128 KiB the p95 for Up was 5.885 → 0.370 ms. Bash uses quoted-insert for literal newline. Its default Up recalls history. The nine-sample counted-put comparison uses the first correct repeating implementation as its baseline. It moved the suffix on every insert. The revised implementation appends the repetitions together and records the undo ranges. Earlier Tonari applied a count of one. A five-byte vi register is separately undoable per put and consecutive single bytes group in twenties. All sizes round-trip through a real command.

A follow-up marks the inserted region using its byte offset and converts it to a character index for a shell binding. Pasting 32 bytes at the end of a 1 MiB line measured 0.169 → 0.137 ms median in 15 rotated trials. The pre-fix executable that left a stale mark took 0.133 ms and Bash took 12.588 ms. Consecutive puts across separate vi commands reuse an adjacent undo range. An 11-run repeat of the 2,048-put test measured 2.079 → 0.135 ms before a 64 KiB suffix (Bash 57.012 ms).

The full suite exposed a test synchronization error after a bound shell command. The driver now waits for the replacement edit buffer to be drawn before sending control keys, and for the next prompt after submission.

**Controls.** Comparing the feature baseline `4057ac9` and the merged interactive changes `0202752` on this M1 gave the following medians. Native release build flags and workloads differ from the packaged-size CI.

| Route reached by the PTY | Baseline | Merged | Bash |
|---|---:|---:|---:|
| Append / insert near head / Delete, 180-byte fixture | 0.024 / 0.039 / 0.044 | 0.023 / 0.035 / 0.042 | 0.033 / 0.065 / 0.068 |
| Backspace / character motion / word-left | 0.042 / 0.032 / 0.034 | 0.043 / 0.029 / 0.034 | 0.069 / 0.054 / 0.042 |
| Home / End / overwrite | 0.033 / 0.035 / 0.053 | 0.030 / 0.034 / 0.051 | 0.046 / 0.056 / 0.067 |
| Copy-yank / kill-yank / multiline paste into a 16 KiB line | 0.207 / 0.091 / 0.129 | 0.202 / 0.091 / 0.132 | 1.585 / 1.046 / 0.688 |
| Bracketed paste, 16 KiB / 1 MiB arriving over the PTY | 2.362 / 141.381 | 2.365 / 140.350 | 17.077 / 1,108.618 |
| Undo then type in a 1 MiB draft | 0.036 | 0.032 | 24.264 |
| Recent / old selected history row, 100k entries | 0.111 / 0.507 | 0.107 / 0.498 | — |
| First prompt / first echo, clean environment | 3.263 / 0.032 | 3.138 / 0.033 | 7.848 / 0.032 |
| First prompt, 4 / 8 MiB private journal | 4.124 / 4.186 | 4.201 / 4.208 | — |
| First login prompt | 4.819 | 4.737 | 10.410 |
| Real Starship 1.27.0, first plain / project prompt | 47.067 / 59.587 | 45.742 / 59.238 | 56.133 / 71.662 |

Input decoding, undo and viewport painting are shared by insertion, deletion, motion, word transforms, IME-style committed text and paste. Bulk paste reads bounded chunks so the next foreground reader can consume input after the closing marker. The history picker repaints up to eight visible entries. With 8, 2,048 and 8,192 cached entries the same-page move wrote 238 terminal bytes and took about 0.03–0.05 ms. A seven-session deep-navigation series had a 17.558 ms tail sample. A 31-session repeat measured 0.718/0.952 → 0.750/0.894 ms median/p95. The XDG rc and login checks execute the first command. The unmodified fzf 0.74.0 hook took 16.85 ms to its first prompt and 24.04 ms to accept its first Ctrl-T match (Bash 24.30 / 24.36 ms, nine sessions). A custom plaintext history file with 40,000 rows and HISTSIZE=500 still reads all records and took 5.09 ms to first prompt. The private journal has a different bounded reader.

The first hosted macOS startup attempt stopped before measurement because the host Bash rejected an empty options array under `set -u`. The runner now passes the common arguments on both systems and adds syscall tracing on Linux.

**Startup experiment.** Compare `load_file` with canonicalization limited to nested inputrc or root files containing an include. Two rotating 51-sample series compared the existing reader and the trial on the same M1. For a small user inputrc, medians were 3.240 → 3.241 and 3.541 → 3.574 ms. For a redirected XDG rc they were 3.383 → 3.359 and 3.597 → 3.668 ms. The existing implementation remains. Earlier prefetch deferral shifted work to the first history search. [Startup and history prefetch trial](#startup-review-0ec497f)

複数行の上下移動は、行幅をバイト数で求められる場合の走査を軽くした。32 回連続の改行は各改行を含めた引数で検証した。大容量の貼り付け本体と、すでに長い行への短い貼り付けは別々に計った。起動では最初のプロンプトに加え、最初の文字、ログイン、XDG rc、外部フックの初回操作も確認した。

```sh
python3 tools/bench_draft_editing.py "$previous" "$current" --bash "$bash" --runs 11
python3 tools/bench_draft_editing.py "$current" --bash "$bash" --counted-put --runs 9
python3 tools/bench_editing.py "$previous" "$current" "$bash" --size 180 --runs 9
python3 tools/bench_editing.py "$previous" "$current" "$bash" --size 16384 --runs 7
python3 tools/bench_editor_input.py "$previous" "$current" "$bash" --case paste --large --runs 7
python3 tools/bench_edit_actions.py "$previous" "$current" "$bash" --runs 15
python3 tools/bench_history_fields.py "$previous" "$current" --entries 100000 --deep-page --runs 31
python3 tools/bench_startup.py "$previous" "$current" --bash "$bash" --runs 51
python3 tools/bench_login.py "$current" --previous "$previous" --bash "$bash" --prompt --runs 19
python3 tools/bench_starship.py "$previous" "$current" "$bash" --starship "$(command -v starship)" --runs 7
```

<a id="interactive-review"></a>

## 2026-12-01 · Completion, history and key latency after reviewing the interactive PRs / 補完・履歴・打鍵の再点検

Reviewed the interactive changes in PRs #67–#70 and their callers back through #60–#66. Compare the released feature set at `4057ac9` with this branch using two release executables on the same host. The PTY checks the selected argument, saved variable or canceled draft. The timer covers key write to visible terminal bytes. It excludes emulator painting and physical display refresh. Each row below is the median of nine interleaved samples after one warmup. The full report also gives sample maxima and smaller populations. The 1,024-step Ctrl-R row is the **total** for separately observed redraws.

| Operation | Input that reaches the implementation | Native Linux x86-64 before → after, ms |
|---|---|---:|
| ↓ from displayed first page | `Completion::resolve_filename` resolves visible directory marks among 4,096 filename callback replies | 2.463 → 0.055 |
| Second Tab | Re-run the callback, rank its 4,096 replies and draw the selected row | 2.857 → 0.541 |
| First Tab with `-o nosort` | `Source::LiteralWords` needs only the first eight distinct rows, proof of more and a settled common prefix | 0.448 → 0.069 |
| Japanese picker filter | `picker::query_matcher` folds each of 4,096 labels once and searches the folded text | 0.923 → 0.379 |
| Overlapping Japanese substring | 28 repetitions of 資料 per label, query ending in 葉 | 8.590 → 2.062 |
| Alt-Up | `Tokens::navigate` parses a 4,096-word history row and copies the next distinct match | 0.843 → 0.486 |
| Ctrl-R × 1,024 | `History::find_command` resumes from a record boundary in a validated 10,000-row journal window | 83.461 → 35.277 |
| Punctuation in an unfinished nested substitution | `Highlight::scan` and `CaseSubjects::header` reuse the ends of nested subjects at depth 1,024 | 37.039 → 0.242 |

Ubuntu 24.04 x86-64, native static musl release, `7ead645` and the same runner's build of `4057ac9`. The overlapping substring and incomplete nested command deliberately exercise scaling. Ordinary small-list timings, the 1,024-item controls and all sample maxima are in the run artifacts. [Native comparison](https://github.com/sanohiro/tonari-shell/actions/runs/46519990810)

**Typing.** The isolated worker change on Ubuntu reduced the p95 across 204 consecutive colored glyphs from 1.116 to 0.083 ms (Bash 0.067 ms); a separate run with the picker/history changes measured 1.154 to 0.168 ms (Bash 0.079 ms). On the M1, macOS 27.2.1, 21 rotated trials with Homebrew Bash 5.3.20 and fish 4.8.0, one committed character after a 6,149-byte Japanese prefix reached its expected quote color in 0.117 / 0.141 ms median/p95 before and 0.070 / 0.092 ms after aligning syntax span endpoints. Fish measured 0.309 / 0.397 ms and Bash's glyph 0.169 / 0.193 ms. An earlier M1 sample failed its fish argv check during preparation; the driver waits for the PTY to enter noncanonical mode before writing the draft. The repeat verified all shell results. [Worker-only measurement](https://github.com/sanohiro/tonari-shell/actions/runs/46516142827) · [Picker and navigation controls](https://github.com/sanohiro/tonari-shell/actions/runs/46518713148)

**Other routes.** `Directory::first_page` still has to establish the first page in filesystem order. With 6,000 symlinks, first Tab to eight visible names measured 2.913 → 2.908 ms on Ubuntu (Bash 6.279 ms). With 20,000 filenames, opening the full picker measured 10.792 → 10.806 ms. Widening a filter starts from all rows, narrowing reuses matching indices. Byte-order tie breaks, exact/prefix/suffix/substring priorities and explicit generator order are checked via accepted arguments. The first ghost for a new directory prefix also still scans the directory. Repeating an identical prefix with 4,096 decoys took 2.406 → 0.172 ms median on the M1 in this run. The symlink test changes its target without touching the parent directory and then creates an earlier filename. Both changes must affect the next acceptance. Plain Up still materializes the initial Bash history table; the previous 100,000-entry measurement remains applicable to that path. [Cold navigation controls](#key-to-paint)

For corrections and list marks, `editor::correction` verifies a transposed command and `listing::Styles::row` classifies visible choices. `bench_completion_display.py` checks the miss, the prompt, Right and queued typing separately. `bench_navigation.py` also covers recent and distant matches, forward/backward revisits and directory navigation. The M1 distant-match medians were 0.311 → 0.306 ms (Bash 0.987 ms). `bench_syntax.py` checks literal multiline editing, and `bench_inline_completion.py --slow-stat` checks that typing remains responsive during blocked metadata lookup. No ranking change was needed for ordinary exact, prefix and substring examples.

```sh
python3 tools/bench_interactive_review.py /path/to/before /path/to/current --runs 9
python3 tools/bench_key_paint.py /path/to/current --previous /path/to/before --bash /path/to/bash --fish /path/to/fish --runs 51
python3 tools/bench_picker.py /path/to/before /path/to/current --files 20000 --runs 31
python3 tools/bench_completion_keys.py /path/to/before /path/to/current --bash /path/to/bash --runs 15
python3 tools/bench_completion_display.py /path/to/before /path/to/current --bash /path/to/bash --runs 9
python3 tools/bench_navigation.py /path/to/before /path/to/current --bash /path/to/bash --entries 100000 --runs 7
```

上の表は同じ Linux 実機で旧版・変更後を交互に動かした中央値。↓ と2回目の Tab は8行が表示されるまでを測り、確定した引数も検証した。日本語の検索は通常の語と、同じ文字列が長く重なる条件を分けた。Ctrl-R は1打鍵ごとに表示を待つ1,024回の合計である。ディレクトリの初回全走査、全件一覧、初回の通常の ↑ には別のコストがある。

<a id="key-to-paint"></a>

## 2026-12-01 · Individual keystrokes with highlighting enabled / ハイライト有効時の打鍵から表示まで

Apple M1, macOS 27.2.1, warm APFS, `6a2b9fa`, host `cargo build --release --locked` with Rust 1.96.1, 2,693,520 bytes. Tonari on/off uses the same binary with only `TONARI_SYNTAX_HIGHLIGHT=0` changed. fish 4.8.0 uses its editor and explicit quote/variable/command colors. Homebrew Bash 5.3.20 uses its normal uncolored Readline. All use private startup settings, fresh 24×120 xterm-256color PTYs and the same UTF-8 inputs. Timing begins just before the key write and stops at receipt of the glyph at the PTY master. For a styled glyph the driver also waits for that glyph under the expected syntax SGR. Each trial executes the finished buffer and verifies the count and bytes of all arguments. The consecutive case sends four distinct keys one at a time as soon as the preceding response is observed. No think time is added. Japanese input measures the already committed UTF-8 character.

The table gives first-glyph p50 / p95 in milliseconds across 51 rotated trials after three warmups, or 204 individual keys for the consecutive case.

| Input | Tonari on | Tonari off | fish | Bash |
|---|---:|---:|---:|---:|
| plain ASCII | 0.117 / 0.174 | 0.116 / 0.162 | 0.128 / 0.263 | 0.049 / 0.104 |
| quoted ASCII | 0.115 / 0.168 | 0.110 / 0.204 | 0.141 / 0.272 | 0.051 / 0.153 |
| variable start | 0.055 / 0.155 | 0.113 / 0.171 | 0.123 / 0.219 | 0.049 / 0.101 |
| command becomes valid | 0.100 / 0.166 | 0.109 / 0.161 | 0.139 / 0.242 | 0.061 / 0.139 |
| Japanese commit | 0.100 / 0.202 | 0.139 / 0.193 | 0.136 / 0.278 | 0.060 / 0.148 |
| consecutive quoted keys | 0.055 / 0.149 | 0.049 / 0.141 | 0.056 / 0.155 | 0.023 / 0.072 |
| 1541B Japanese prefix | 0.089 / 0.158 | 0.060 / 0.116 | 0.143 / 0.225 | 0.096 / 0.125 |
| 3077B Japanese prefix | 0.086 / 0.114 | 0.055 / 0.092 | 0.144 / 0.208 | 0.109 / 0.159 |
| 6149B Japanese prefix | 0.105 / 0.140 | 0.061 / 0.105 | 0.275 / 0.359 | 0.163 / 0.183 |

First-glyph and styled-glyph p50/p95 matched for Tonari's measured quote, variable and Japanese edits. A semantic change (the last character completing the shell function `base_j`) took **0.172 / 0.284 ms** through the green glyph, including lookup and repaint. fish took 0.175 / 0.288 ms for the green command and 0.165 / 0.304 ms through the variable color. The highest observed first-glyph time among Tonari's short plain, quoted, variable, Japanese and consecutive edits was 0.566 ms. Long Japanese drafts cost more with coloring enabled. Measurements are shell output at the PTY, before the emulator renders its pixels or the monitor scans out a frame.

### Completion, history and screen redraw on the same revision

| M1 operation (31 trials unless indicated) | Tonari p50 / p95 ms | Control or next action |
|---|---:|---|
| First Tab to eighth filename, 20,001 entries | 7.933 / 8.257 | Pre-highlighting release 7.864 / 8.023. Bash 195.298 / 197.301 with paging disabled. Tonari next typed character 0.023 / 0.029. |
| Second Tab, then filter 20,000 names to one | 8.680 / 10.065 to open | 1.852 / 2.224 to narrow, 0.037 / 0.050 to extend the unique match |
| Idle ghost from 20,000 files | 7.932 / 9.729 | Typing the next character in the ghost 0.090 / 0.108. Before highlighting 7.838 / 8.265 and 0.036 / 0.047. |
| Static ghost, 8,001 words | 0.133 / 0.155 | Right to accept 0.038 / 0.050. Before highlighting 0.106 / 0.127 and 0.016 / 0.023. |
| Type while a file check is held for 100 ms (21 trials) | 1.187 / 1.271 | Confirmed that Right did not accept the stale result |
| First key to newest history ghost, 1k / 10k / 100k rows | 0.205 / 0.390 · 0.151 / 0.187 · 0.162 / 0.221 | At 100k, first key of a separate prefix echoed in 0.029 / 0.044 |
| Ctrl-R to oldest Japanese result in 100k saved rows | 0.238 / 0.260 | Bash 0.658 / 0.775. Saved token recall with Alt-Up in 8,001 rows took 0.121 / 0.130. |
| First pair of Up keys in a session with 100k saved rows | 8.938 / 9.287 | Bash 0.062 / 0.081. Launch to first prompt was 5.765 / 6.226 vs 23.896 / 24.491. |
| Queue about 520 characters / bracketed paste about 16 KiB, 100k saved rows | 0.283 / 0.338 · 2.168 / 2.299 | Timer ends at the final character and the submitted length is checked |
| Screen cells **and caret** after a single key / emoji | 0.074 / 0.141 · 0.068 / 0.157 | Bash 0.035 / 0.096 · 0.047 / 0.105 |
| Mid-line Backspace to correct cells and caret | 0.201 / 0.262 | Bash 0.072 / 0.103. Tonari mid-line insertion was 0.081 / 0.110. |

File completion samples show run-to-run variation. An independent run with the same 20,001-entry fixture returned 8.614 / 16.113 ms for first Tab. The interleaved pre-highlighting comparison used the 2,660,448-byte host build of `12bb529`. The GNU Readline control prints its whole filename list with the configured one-Tab listing and paging disabled. The 100k arrow/search fixture sets `HISTSIZE=100000`. The cold Up result includes deferred history materialization on the key path. Keep its cost visible separately from startup. For sub-millisecond common operations, the timing spread matters: e.g. some ASCII keys are faster in Bash, and the measured mid-line Backspace and cold Up exceed the Bash-time target. File-ghost refinements and Right increased by tens of microseconds versus the earlier release.

On native Linux x86-64 (Ubuntu 24.04 static musl), 6,000 symlinks took 1.287 / 1.352 ms through the first eight filenames, Ctrl-R in 100k took 0.140 / 0.149 ms (Bash 0.857 / 0.919), opening the full 20k picker took 7.040 / 7.356 ms and filtering to the last row took 0.245 / 0.303 ms. In the history picker, the old-match query echo was 0.059 / 0.252 ms while the selected row appeared at 5.342 / 11.734 ms. [Shipping runner and artifacts](https://github.com/sanohiro/tonari-shell/actions/runs/46465403537) · [Key-paint drivers, review and final native CI](https://github.com/sanohiro/tonari-shell/pull/70)


The native Ubuntu 24.04 key-paint run used a 2,794,808-byte x86-64 static executable, an Intel Xeon Platinum 8573C and Bash 5.2.21. Among 204 consecutive key events the long tail persisted with syntax coloring off. Its source has not been isolated. This runner provided the Bash control. The direct fish comparison used the local M1.

| Linux, p50 / p95 ms | Tonari on | Tonari off | Bash |
|---|---:|---:|---:|
| Single quoted ASCII key | 0.059 / 0.075 | 0.055 / 0.078 | 0.057 / 0.075 |
| Japanese commit | 0.064 / 0.083 | 0.057 / 0.072 | 0.059 / 0.078 |
| Four consecutive quoted keys, per key | 0.069 / 1.103 | 0.097 / 1.112 | 0.052 / 0.074 |
| Append a Japanese character after 6,149 bytes | 0.133 / 0.157 | 0.056 / 0.074 | 0.146 / 0.260 |

On the M1, a separate 31-trial control put 512, 1,024 and 2,048 copies of `$Q,` inside double quotes, followed by `base_`. Appending `猫` under its quote color took 0.084 / 0.125, 0.111 / 0.120 and 0.176 / 0.187 ms respectively. Each submitted argument contained the correct number of expanded `value,` fields. A side-by-side ghost check on the same Mac seeded one recent history command or one matching filename among 19,999 unrelated files. The history suffix appeared in 0.025 / 0.030 ms in Tonari and 0.131 / 0.168 ms in fish. The filename suffix took 7.214 / 7.302 ms and 29.695 / 29.862 ms respectively. Right then Enter had to pass the saved argument or open the matching file. In a directory where all 20,000 filenames matched, the shells could suggest different first names; the single-match fixture checks an identical answer. [Native key-paint results](https://github.com/sanohiro/tonari-shell/actions/runs/46468181949)

```sh
python3 tools/bench_key_paint.py target/release/tonari --fish "$(command -v fish)" --bash "$(command -v bash)" --runs 51
python3 tools/bench_picker.py /path/to/previous/tonari target/release/tonari --first-page --files 20000 --runs 31 --bash /path/to/bash53
python3 tools/bench_picker.py target/release/tonari --files 20000 --runs 31
python3 tools/bench_inline_completion.py /path/to/previous/tonari target/release/tonari --files 20000 --runs 31
python3 tools/bench_inline_completion.py target/release/tonari --slow-stat --runs 21
python3 tools/bench_completion_keys.py /path/to/previous/tonari target/release/tonari --runs 31
python3 tools/bench_history.py target/release/tonari --runs 31 --entries 1000 10000 100000
python3 tools/bench_history.py target/release/tonari --runs 31 --bursts --entries 100000
python3 tools/bench_editor_input.py target/release/tonari /path/to/bash53 --entries 100000 --case Up --case Ctrl-R --prompt-time --runs 31
# Use the Python venv with pyte==0.8.2 described in tools/ci/whole-editor.py.
python tools/ci/whole-editor.py --shell Tonari=target/release/tonari --shell Bash=/path/to/bash53 --require Tonari --require Bash --case single-key --case single-emoji --case mid-insert --case mid-backspace --runs 31 --output /tmp/tonari-caret.jsonl
```

引用符・変数・日本語の入力では、端末が受け取る最初の文字とその色を別々に確認した。入力の準備にも通常の打鍵を使い、Bash の貼り付け選択状態が次のキーに持ち越されるのを避けた。構文色の有無は同一バイナリで切り替え、連打・長い入力・入力途中の削除も比較した。大きなフォルダーでは一覧と薄い候補の初回表示、履歴10万件では初回の ↑ にまとまった時間がかかる。履歴読み込みや候補検索を待つ時間と、打った文字そのものが出る時間を区別する。端末アプリと物理ディスプレイの描画、および日本語入力の変換中は計測に含まない。

<a id="syntax-editing"></a>

## 2026-11-30 · Syntax highlighting and editable newlines / 構文の色分けと改行挿入

Apple M1, macOS 27.2.1, host `cargo build --release --locked`. Warm local filesystem, fresh 1,000-column PTY per trial, 3 warmups and 31 rotating trials per executable. Timings are median / p95 milliseconds from input to the visible character or line break. Each sample checks the arguments written by the final submitted command. The draft has 120 plain fields before the measured edit. Bash 5.3.20 uses quoted-insert for a literal newline and its usual uncolored display.

| Input | First working version (`a74651e`) | Revised implementation | Bash 5.3.20 |
|---|---:|---:|---:|
| Type Z inside an open single quote | 0.068 / 0.107 | 0.056 / 0.110 | 0.112 / 0.157 |
| Insert a newline after a complete command | 0.076 / 0.118 | 0.062 / 0.111 | 0.138 / 0.166 |

A second 31-trial run on the final runtime (`3de846b`) measured 0.044 / 0.102 → 0.035 / 0.088 ms for the quoted edit and 0.051 / 0.142 → 0.048 / 0.157 ms for the newline. Bash medians were 0.091 and 0.114 ms. The small newline difference varied between runs. A separate 800-byte variable-rich draft reduced one end-of-line rubout from 3,239 output bytes to 7.

The first implementation repainted the full draft after each edit. The retained version emits only the suffix or erased cells when the old text keeps its styles. It reuses validated literal words and paths until a shell callback changes the environment. The host executable was 2,660,448 bytes on main, 2,676,992 bytes in the first version and 2,693,520 bytes in the reviewed build. The host binary links libSystem and libiconv.

`python3 tools/bench_syntax.py /path/to/first/tonari /path/to/after/tonari --bash /path/to/bash53 --runs 31`

M1 実機で、引用した語に1文字を足したときと、完成したコマンドに改行を入れたときの表示までを計測した。確定前にはファイルが作られず、Enter 後に正しい引数が渡ることも試行ごとに確かめた。色が変わらない末尾編集では、入力行の前半を描き直すコストを省ける。

<a id="first-release-completion"></a>

## 2026-11-30 · First release completion checks / 初回リリースの補完検証

Apple M1, macOS 27.2.1, host `cargo build --release --locked`, warm APFS. Values are median / p95 milliseconds from input through the visible result, with 3 warmups and 15 interleaved trials per executable. Each trial checked the final argument. Bash 5.3.20 used Readline's show-all-if-ambiguous setting.

| Input and visible result | Before review (`6a4ef06`) | After review (`f2dc01d`) | Bash 5.3.20 |
|---|---:|---:|---:|
| First Tab to eighth visible filename, 6,000 symlinks | 19.513 / 19.727 | 2.809 / 2.875 | 55.991 / 56.459 |
| Paste to inline hint after 1,200 literal hashes | 20.264 / 21.553 | 0.540 / 0.569 | — |
| Paste to inline hint after a quoted parenthesis and 1,200 quoted hashes | 26.668 / 27.512 | 0.563 / 0.607 | — |

A bounded first page only needs the type of symlinks that can reach that page, unless the generator filters by type. The idle hint checks command and quote boundaries in one traversal of the command scopes. Bash has no idle filename suggestion in this configuration. The host executable grew from 2,660,416 to 2,660,448 bytes and links libSystem and libiconv. Native CI measures shipping binaries separately.

```sh
python3 tools/bench_picker.py --first-page --symlinks --files 6000 --runs 15 --bash /path/to/bash53 /path/to/before/tonari /path/to/after/tonari
python3 tools/bench_completion_keys.py --hashes 1200 --runs 15 /path/to/before/tonari /path/to/after/tonari
```

同じ M1 上で修正前後と Bash を交互に起動し、最初の8候補が描画されるまで、または貼り付け後に薄い候補が見えるまでを計った。各試行で確定後の引数も確認した。型で絞らない一覧では表示圏外のリンク先の照会を省き、コメント判定は引用やコマンド置換の範囲を使って同じ入力の読み直しを避ける。

<a id="completion-navigation"></a>

## 2026-11-30 · Selecting a candidate and recalling an argument / 候補の選択と履歴の引数

Apple M1, macOS 27.2.1, Rust 1.96.1 host release, warm local filesystem. The driver opens a fresh PTY for each sample. Values are median / p95 milliseconds after three warmups and 31 interleaved samples per executable. Every trial runs the selected command and checks its arguments.

| Input and visible result | First working version (`fc24247`) | Reviewed version (`9b68247`) | Bash 5.3.20 |
|---|---:|---:|---:|
| Down to the first selected filename, 8 matches among 8,008 entries | 2.765 / 2.855 | 0.035 / 0.045 | — |
| Alt-Up to an argument in the oldest of 8,001 history lines | 2.419 / 2.512 | 0.113 / 0.119 | — |
| Type `pick zebra` to the dim suffix from 8,001 static words | 0.689 / 0.765 | 0.103 / 0.110 | — |
| Right to the committed `pick zebrablue ` on the input line | 0.023 / 0.026 | 0.016 / 0.017 | — |
| Tab in Bash to the same committed word and separator | — | — | 11.790 / 11.906 |

The first version rescanned a directory when exactly eight names matched. The revised scan records whether a ninth match exists. Token recall checks the query against a history line before lexing it. A sufficiently long, selective prefix can use the word list’s existing field-boundary search. Both ways of completing `zebrablue` passed it and the immediately typed `X` as separate arguments. Bash's default keys provide no first-page selector, token search or idle ghost in these trials.

`python3 tools/bench_completion_keys.py --runs 31 --bash /path/to/bash53 /path/to/first/tonari /path/to/reviewed/tonari`

macOS arm64 executable bytes / `__text` bytes were 2,643,856 / 2,348,468 before this change, 2,660,416 / 2,365,232 for the first version and 2,660,416 / 2,368,904 after review. The additional code retains the displayed page, locates historical shell tokens and inserts the appropriate argument separator. The final binary links libSystem and libiconv. This run covered the host release.

8件すべてが最初の一覧に収まる場合の ↓、8,001行前の引数を探す Alt-↑、静的な単語の薄い候補が見えるまでと → で確定するまでを測った。候補がすべて揃う場合はディレクトリを読み直さず、履歴は該当しそうな行だけをシェルの字句解析に渡す。表示後は Enter で渡った実引数まで確認した。Bash の Tab は同じ単語と区切りの空白を挿入する。

<a id="first-tab-page"></a>

## 2026-11-30 · First Tab to visible candidates / 最初の Tab から候補表示まで

Apple M1, macOS 27.2.1, Rust 1.96.1 release, warm local filesystem. A fresh PTY typed `save files/item-` in a directory with 20,000 numbered names and one additional name to prevent any common extension. The timer runs from Tab to receiving the eighth filename. The next key was `Z`; Enter had to pass exactly `files/item-Z`. Values are median / p95 in milliseconds after three warmups and 31 interleaved samples per executable.

| Operation | First working page | Partial sort (`db8de7a`) | Bounded page (`79b781e`) | Bash 5.3.20 |
|---|---:|---:|---:|---:|
| Tab to eighth filename | 9.154 / 9.445 | 8.695 / 9.297 | 8.211 / 8.559 | 198.588 / 202.292 |
| Next letter to visible edit | 0.200 / 0.232 | 0.200 / 0.222 | 0.020 / 0.030 | — |

Bash used `show-all-if-ambiguous on` with paging and the query prompt disabled so a single Tab displayed filenames. Readline printed the entire list. Its argument was verified after the list completed. Tonari's final first page scans matching directory entries once and retains up to eight rows plus a possible exact directory. Taking the next key no longer drops thousands of owned pathnames. The full picker still regenerates candidates, including Bash callbacks with the list-specific `COMP_TYPE`. The three macOS executables occupy 2,627,344, 2,643,872 and 2,643,856 bytes respectively. Their `__text` sections occupy 2,343,112, 2,348,536 and 2,348,468 bytes. The final executable links libSystem and libiconv.

`python3 tools/bench_picker.py --first-page --files 20000 --runs 31 --bash /path/to/bash53 /path/to/partial-sort /path/to/final`

2万件の番号付きファイルと共通部分を伸ばさないための1件を用意し、Tab で8件目の名前が出るまでと、続けて打った `Z` が入力行に出るまでを測った。最初の試作は全件を保持し、8件だけ並べ替える版でも次のキーを受け取った後に全件を解放していた。最終版は通常のファイル補完で先頭ページだけを保持する。Enter で渡った引数も各回で確認した。Bash は全一覧を出力する設定で測った。

<a id="inline-completion"></a>

## 2026-11-30 · Typing before Tab / Tab 前の補完候補

Apple M1, macOS 27.2.1, Rust 1.96.1 host release, warm local filesystem. A fresh PTY types a prefix, waits for the exact dim suffix, types one more matching character, then presses Right and verifies the resulting arguments. Three warmups preceded 31 interleaved samples per executable. Values are median / p95 milliseconds. Fish 4.8.0 was the interaction reference for the empty-history cases. GNU Bash 5.3.20 leaves the input unchanged until an editing key such as Tab is pressed.

| Input | First visible suffix, initial → final | Next character to updated suffix, initial → final |
|---|---|---|
| `cd Pr` | 0.151 / 0.167 → 0.161 / 0.174 | 0.096 / 0.107 → 0.027 / 0.032 |
| `qra` (executable in PATH) | 0.162 / 0.182 → 0.170 / 0.189 | 0.106 / 0.123 → 0.027 / 0.029 |
| `cat files/it` (20,000 files) | 9.255 / 9.405 → 7.502 / 7.749 | 8.990 / 9.170 → 0.032 / 0.046 |
| `cat files/ta` (newest history operand deleted, previous one exists) | 7.230 / 8.608 → 0.177 / 0.200 | 0.015 / 0.017 → 0.039 / 0.044 |

The first three rows compare the first working version at `27d117b` with `640ebf0`. Select one eligible directory entry without copying the full population, and reuse the remaining displayed suffix when the user types along it. In the fourth row, the first context-aware version at `5fa2188` scanned the directory after rejecting the newest history match. The final version found the older usable history row directly. In a separate 21-sample macOS test, typing another character during an injected 100 ms directory stat took 1.473 / 1.531 ms to echo, and Right subsequently left the new draft intact. Host-release sizes were 2,561,152 bytes before the feature, 2,577,696 bytes at `27d117b` and 2,627,344 bytes at `640ebf0`. The final binary links libSystem and libiconv.

```sh
python3 tools/bench_inline_completion.py --runs 31 --files 20000 /path/to/27d117b /path/to/640ebf0
python3 tools/bench_inline_completion.py --saved --runs 31 --files 20000 /path/to/5fa2188 /path/to/640ebf0
python3 tools/bench_inline_completion.py --slow-stat --runs 21 /path/to/640ebf0
```

2万ファイルの中で候補に沿ってもう1文字打つ場合、実機での再描画の中央値は 8.990 ms から 0.032 ms に下がった。履歴中の最新のファイルを削除した場合は、同じ接頭辞の古い有効な履歴を先に探すことで、ディレクトリの全件走査を省けた。いずれも確定後の引数まで照合した。ファイル情報の取得を遅延させる別試験では、調査中に打ち足した文字が表示され、古い候補が確定されないことも確認した。

<a id="picker-order"></a>

## 2026-11-30 · Ranking the visible completion list / 補完候補の表示順

Apple M1, macOS 27.2.1, Rust 1.96.1 host release, warm local filesystem. Each cell gives median / p95 milliseconds from a real PTY keystroke to the expected candidate row or no-match message. Three warmups and 31 samples per executable, interleaved, with builds and the test suite finished. The fixture opens 20,000 files, narrows to `files/item-19999-report`, then checks the argument written by the accepted command. Bash 5.3.20 supplies the reference for Tab insertion and Alt-? listing. The typed picker filter and its selection preview are Tonari editor features.

| Operation | Original list (`d2e8270`) | First ranked prototype | Ranked list with preview (`e9a2a7c`) |
|---|---:|---:|---:|
| Second Tab to first file page | 8.393 / 8.566 | 8.388 / 8.598 | 8.427 / 8.868 |
| Type `item`, all names match | 0.027 / 0.039 | 2.198 / 2.346 | 0.030 / 0.042 |
| Append `-19999`, one name matches | 1.714 / 1.810 | 2.129 / 2.225 | 1.682 / 1.901 |
| Extend the unique match with `-report` | 0.023 / 0.026 | 2.076 / 2.210 | 0.034 / 0.040 |
| Append another character after a miss | 0.013 / 0.018 | 2.259 / 2.351 | 0.014 / 0.029 |

The first ranked prototype scanned and stably sorted matches on every filter edit. The final implementation groups matches by quality as it scans. When a longer basename prefix is already verified for every file, it can display the existing order immediately. Extending a completed query visits only its previous matches in generator order. Backspacing to a broader query can revisit the full list. Reproduce with `python3 tools/bench_picker.py --files 20000 --runs 31 /path/to/before /path/to/after`. The original and final macOS host executables both occupy 2,561,152 bytes. Machine code grew by 6,876 bytes. Both link libSystem and libiconv.

2万ファイルからの選択を端末への入力から表示まで計測した。全件が前方一致する場合は生成時に確認した共通部分を利用する。入力を足して候補がさらに絞られる場合は前回の一致分を使い、0件になった後の追加入力で全件を再検索しない。古い版は `cat` で部分一致の別のコマンドを選ぶため、元の版の速度は表示順も正しい版との単純な優劣を表さない。

<a id="tonari-interactive-rc"></a>

## 2026-11-30 · Interactive rc startup / 対話用 rc の起動時間

Apple M1, macOS 27.2.1, Rust 1.96.1 host release, warm local filesystem. Times below are median / p95 milliseconds from exec to the first verified PTY prompt. The default-path file either did not exist or exported the user's Bash lookup path before setting the prompt marker. GNU Bash 5.3.20 sourced the same file explicitly from its Bash rc. Five warm-ups per shell preceded each rotating series.

| Default config | First implementation (`518073d`, 61 samples) | GNU Bash |
|---|---:|---:|
| Missing | 3.139 / 3.617 | 7.834 / 8.692 |
| Present, exports PATH | 3.166 / 3.468 | 7.904 / 8.273 |

Two trials removed the intermediate directory copy by joining the complete suffix to a borrowed base. One used two join sites, the other a single site. With the rc present, the single-site trial measured 3.239 vs 3.287 ms for the original in 151 samples. Reversing the binary order gave 3.297 vs 3.240 ms. The two-site trial also changed rank with order (3.287 vs 3.336, then 3.298 vs 3.253 ms). All host executables were 2,561,152 bytes. Both trials added machine code (+340 and +352 bytes, respectively). We kept the original implementation.

```sh
python3 tools/bench_login.py target/release/tonari --bash /path/to/bash-5.3.20 --tonari-rc --runs 61
```

専用 rc で PATH を設定した場合、最初のプロンプトまでの中央値は Tonari で 3.166 ms、同じファイルを明示的に読み込む GNU Bash で 7.904 ms だった。中間パスのコピーを省く2案は実行順を逆にすると優劣が入れ替わった。速度差を再現できず機械語も増えたため、最初の実装を採用した。

<a id="completion-display-correction"></a>

## 2026-11-30 · Completion lists and command correction / 補完一覧とコマンド名訂正

Native Apple M1, macOS 27.2.1, local filesystem, warm caches, fresh PTYs with identical RC, PATH and history settings. Each cell shows median / p95 milliseconds to verified PTY output. Three warm-ups preceded 31 interleaved samples per executable. The base was `a7181b05`. The first working Rust 1.96.1 release classified all picker rows up front and synchronously probed swapped names after drawing the prompt. The optimized implementation at `02a3b05` classified visible rows on demand and ran filesystem probes against an owned snapshot with a 16 ms display budget. The later change to the default palette does not affect these `NO_COLOR=1` fixtures. GNU Bash 5.3.20 used `visible-stats on`. [PTY driver](../tools/bench_completion_display.py)

| Operation | Base | First working | Optimized | Bash |
|---|---:|---:|---:|---:|
| Missing command Enter to next prompt | 0.743 / 0.814 | 0.719 / 0.841 | 0.724 / 0.779 | 0.934 / 0.961 |
| Enter to verified corrected line | — | 0.843 / 0.984 | 0.891 / 0.942 | — |
| Enter plus queued character to visible character | 0.671 / 0.765 | 0.667 / 0.813 | 0.671 / 0.718 | 0.786 / 0.871 |
| Character typed during injected 100 ms candidate stat | — | 102.807 / 110.515 | 1.515 / 1.546 | — |
| Second Tab to first eight rows of 4,096 files | 1.705 / 1.801 | 12.508 / 12.877 | 1.729 / 1.802 | — |
| Alt-? through last filename, 4,096 files | 2.379 / 2.458 | 11.229 / 11.881 | 13.238 / 13.358 | 98.526 / 99.003 |

The listing includes one executable per four regular filenames. Filtering checks raw names and caches classification for rows visited in the picker. Alt-? prints every row and pays for each executable check. With both color and extra marks off, the independent review measured 2.116 ms median for a 4,096-file listing against 2.079 ms on the original binary. The delayed-stat trial sends the key only after the slow call starts and also checks for a stale hint after the call returns. A separate series keeps those deliberate pauses out of ordinary latency measurements. Release executable sizes were 2,528,064 / 2,544,608 / 2,561,152 bytes for base / first / optimized with the host Rust toolchain.

最初の実装は4,096件すべての実行属性を調べてから一覧を表示した。最初の8件だけ確認し、次に表示した行を追加で調べると、一覧待ちの中央値は 12.508 ms から 1.729 ms に短縮した。全件を出す Alt-? は表示する全件の属性を確認するため、印のない旧版より時間がかかる。コマンド訂正では、一つの照会に 100 ms かかる条件で次の入力の p95 を 110.515 ms から 1.546 ms に短縮した。通常の失敗は短く、GNU Bash との差はサブミリ秒である。

The “First working” column used a local development binary saved before the first commit. To reproduce the base, reviewed candidate and Bash columns from a checkout, put GNU Bash 5.3.20 on `PATH` and run the commands below. On macOS, add `--delay-stat` to include the injected-delay trial. 初回版の列は初コミット前に手元に保存した実行ファイルの記録。基準版・レビュー済み候補・Bash の比較は次の手順で再計測できる。

```sh
work=$(mktemp -d)
git worktree add --detach "$work/base" a7181b05
git worktree add --detach "$work/candidate" 710db65
cargo build --release --locked --manifest-path "$work/base/Cargo.toml" --target-dir "$work/base-target"
cargo build --release --locked --manifest-path "$work/candidate/Cargo.toml" --target-dir "$work/candidate-target"
python3 "$work/candidate/tools/bench_completion_display.py" "$work/candidate-target/release/tonari" \
  --base "$work/base-target/release/tonari" --bash "$(command -v bash)" --runs 31
```

The original measurements used the following commands with the local snapshot and distribution binaries.

```sh
python3 tools/bench_completion_display.py "$first" "$candidate" --base "$base" --bash "$bash53" --runs 31 --delay-stat
python3 tools/bench_completion_display.py "$shipping_candidate" --base "$shipping_base" --bash "$bash53" --runs 21
python3 tools/bench_startup.py "$shipping_base" "$shipping_candidate" --bash "$bash53" --runs 21
```

In a second series using independently trained macOS distribution binaries at `a7181b05` and `02a3b05`, median / p95 startup to the clean prompt was 3.085 / 3.192 ms at base, 2.835 / 2.920 ms with the feature, and 7.785 / 7.904 ms in Bash. First-key echo was 0.041 / 0.050, 0.041 / 0.043 and 0.040 / 0.053 ms respectively. Missing-command Enter through the next queued key was 0.689 / 0.764, 0.679 / 0.742 and 0.776 / 0.935 ms. The candidate displayed a verified correction in 0.896 / 0.972 ms. Prompt and key endpoints are the controlling PTY, excluding terminal-emulator painting. [Startup fixture](../tools/bench_startup.py)

Pay Respects v0.9.0 used its unmodified generated Bash integration in all three distribution/reference PTYs, with the same private PATH, real Git repository, and Bash 5.3.20 available to its helper. In a temporary PATH containing an executable `tncheck`, enter `tnchekc cnf` after `eval "$(pay-respects bash --alias)"`. Its handler opens the Pay Respects picker. Confirm and verify the helper received `cnf` exactly once. Repeat in a fresh shell with `eval "$(pay-respects bash --alias --nocnf)"` and `tnchekc nocnf`; in Tonari, wait for the native hint and type `f`. The picker offers the command from the actual failed history entry. Both modes also corrected `git statsu` via `f`. With five trials per mode, initialization medians for base / candidate / Bash were 5.16 / 5.25 / 5.86 ms. First handler picker medians were 8.64 / 8.50 / 8.70 ms, and confirmation through verified output and prompt took 84.24 / 79.86 / 86.20 ms. Manual `f` through the picker after a typo in `--nocnf` mode took 15.91 / 16.18 / 16.30 ms. Package, AI and multiplexer lookups were disabled in this fixture. [Upstream release](https://github.com/iffse/pay-respects/releases/tag/v0.9.0)

Pay Respects の標準ハンドラーを登録した場合は同ツールの一覧から確定し、一度だけ実行された。`--nocnf` では Tonari の薄い訂正を表示した後で `f` と入力しても、Pay Respects は失敗した元の行を参照できた。`git statsu` のようにコマンドが起動した後のエラーでも `f` による訂正が通った。

With the native macOS distribution profile, the executable grew from 1,998,672 bytes at `a7181b05` to 2,015,232 at `710db65` (+16,560), crossing the maintenance guideline by 15,232 bytes. Machine code (`__TEXT,__text`) grew from 1,797,492 to 1,818,724 bytes (+21,232). The change distinguishes command, directory and file candidates in the picker and offers corrections for swapped letters after a failed lookup while keeping typing responsive on slow filesystems. `otool -L` showed only libSystem. Linux arm64 and x86-64 musl builds passed the static PIE and shared dependency checks and 11 focused terminal tests each. Linux x86-64 ran under translation on Apple silicon.

macOS arm64 配布版は 16,560 バイト増えて 2,015,232 バイトになり、維持目安を 15,232 バイト超えた。機械語部分は 21,232 バイト増えた。補完一覧で候補の種類を見分けられるようになり、コマンド名の隣接文字を打ち違えた場合も、遅いファイル照会の完了を待たずに次の入力を受け付ける。macOS のリンク先は libSystem のみ。Linux の両アーキテクチャで静的 PIE・共有依存なしの確認と各11件の端末試験が通った。

**2026-11-30 native CI update.** PR #67 compared the base with the proposed merge on each runner using the distribution build script. Both CI executables fit their maintenance guidelines. The local M1 build above crossed its guideline. The macOS CI and local builds have different base sizes and independently generated profiles. [Distribution checks](https://github.com/sanohiro/tonari-shell/actions/runs/46321674953)

| Runner | Whole file, base → candidate (bytes) | Machine code, base → candidate (bytes) | Headroom (bytes) |
|---|---:|---:|---:|
| macOS arm64 | 1,982,144 → 1,998,720 (+16,576) | 1,795,520 → 1,818,488 (+22,968) | 1,280 |
| Linux x86-64 static PIE | 2,646,872 → 2,681,912 (+35,040) | 2,402,670 → 2,437,135 (+34,465) | 18,088 |

On Linux the existing file picker opened in 6.941 ms at base and 6.964 ms with the candidate (31-sample medians). On macOS it took 10.592 and 9.961 ms. Showing all 10,000 names took 19.272 ms in Tonari and 24.638 in Bash on Linux, and 81.668 and 64.045 ms on macOS (21-sample medians). [Native picker and listing results](https://github.com/sanohiro/tonari-shell/actions/runs/46321680307)

11月30日に Linux x86-64 と macOS arm64 の CI 実機で比較した。配布サイズの維持目安までの余裕はそれぞれ 18,088、1,280 バイト。手元の M1 と macOS CI では基準版のサイズも訓練プロファイルも異なる。補完一覧を開く時間は両 OS とも基準版に近く、1万件を全件表示した場合は Linux で Tonari、macOS で Bash が速かった。

<a id="shared-expansion-and-input"></a>

## Shared expansion and interactive input / 展開処理の共有と対話入力

November 30, 2026. Native Apple M1. The merge base was `bf35be6` (PR #65). Both executables were built with `tools/build-release.sh`, including fresh profile training for each source tree. The whole file went from 2,031,712 to 1,982,160 bytes; Mach-O `__TEXT,__text` went from 1,831,008 to 1,795,692. Earlier builds from another training run can differ in text and padding.

| Operation, median ms | #65 | Candidate | GNU Bash 5.3.20 |
|---|---:|---:|---:|
| Register seven distinct completion actions with one repeat, 2,000 times | 1.305 | 1.142 | 6.413 |
| Join scalar parts in a function, 10,000 times | 8.595 | 8.445 | 29.612 |
| Join array, positional and default expansions, 10,000 times | 16.283 | 15.374 | 55.913 |
| Evaluate a defined alias, 10,000 times | 8.180 | 8.090 | 29.862 |
| Clean exec to first interactive prompt | 2.867 | 2.872 | 7.706 |
| Configured exec to first interactive prompt | 3.104 | 3.080 | 7.955 |

Scripts used 25 interleaved trials after shell readiness and checked the full output. Prompt measurements used 35 fresh launches. For a single emoji, elapsed time to the correct screen and caret had p95 values of 0.228, 0.220 and 0.226 ms on PR #64, PR #65 and this candidate, respectively (121 trials per shell). In a separate 35-trial parser comparison, 600 nested commands without aliases took 5.865 and 5.796 ms before and after sharing the alias loop, and the corresponding alias workload took 5.261 and 5.270 ms. The standing native distribution benchmark includes the scalar, array and completion fixtures. [Script cases](../tools/bench_scripts.py) · [Distribution benchmark](../tools/ci/size-performance.sh)

M1 で配布用プロファイルを新旧それぞれ作り直した。ファイル全体は 49,552 バイト、機械語は 35,316 バイト減った。スクリプトは起動済みシェルで25回、最初のプロンプトは35回測定した。補完登録と複数の配列を連結する代入が短縮した。

An earlier build also forced sharing of the general word renderer and the copy-on-write clone. This reached 1,965,632 bytes on M1, but on native AMD EPYC 7763 scalar joins took 10.456 ms against 9.914 ms at the merge base, and array joins took 20.280 ms against 19.415 ms (10,000 calls). The final build keeps the compiler's faster specialization, borrows the parsed parts before testing for self-append, and joins a quoted array directly from storage. A separator such as `declare -n IFS=RANDOM` is read exactly once when a scalar or live table needs the fallback.

単語展開のループと複製処理を強制的に共有した試作は M1 でさらに 16,528 バイト小さくなったが、Linux のスカラー連結が 5.5%、配列連結が 4.5% 遅くなった。最終版では速い展開経路を残し、判定のための複製と配列連結の一時領域を削った。

An editor experiment flushed a frame after the first Unicode scalar. On M1 over 73 interleaved trials, inserting one emoji inside the line changed the median from 65.8 to 57.9 µs, but committing a whole 👩‍💻 changed it from 61.2 to 69.1 µs. A 16-scalar IME commit also took longer (95.1 to 100.2 µs). The prototype probe inserted each packet between `abc` and `TAIL` and sent `日本語🌱` four times in a single write for the IME case. Its grapheme-aware screen observer waited for the entire line and the expected caret. The shipping editor retains burst handling. The PTY regression checks the suffix after overwriting one grapheme. [Underlying PTY helper](../tools/ci/whole-editor.py) · [Regression tests](../tests/shell.py)

最初の Unicode スカラー値で表示を更新する試作は、単独の絵文字では中央値が短くなる一方、👩‍💻 全体や日本語 IME の確定が遅くなったため見送った。上書き後に後続の文字列が保存されることを PTY 試験に追加した。

## Post-64 history, prefix expansion and editor measurements / 履歴・一時代入・編集の計測

November 30, 2026. Native Apple M1, arm64 Darwin, shipping release builds and GNU Bash 5.3.20. Each shell opened the same script, signalled readiness, then read a start byte. The driver checks stdout, stderr, exit status and the history entry or caller state for each sample. It rotates the shell order, discards one warmup and reports elapsed milliseconds. Reproduce with `python3 tools/ci/post64.py BASE CANDIDATE BASH --runs 11`. [Driver](../tools/ci/post64.py)

| Checked operation | Size | PR #64 median | First fix median | Bash median |
| --- | ---: | ---: | ---: | ---: |
| Fold a history entry | 2,048 blank lines | 1.563 | 0.857 | 0.793 |
| Fold a history entry | 4,096 blank lines | 4.306 | 1.164 | 0.849 |
| Fold a history entry | 8,192 blank lines | 17.272 | 1.910 | 1.036 |
| Parse with history disabled | 8,192 blank lines | 0.634 | 0.636 | 0.878 |
| Read the preceding scalar prefix | 2,000 calls | 2.811 | 3.139 | 9.732 |

A separate 25-sample interleaved run compared the first working implementation with the optimization under the same conditions. Reading `a=$i v=$a f` changed from 2.959 to 2.386 ms median (p95 3.049 to 2.512 ms). GNU Bash took 9.333 ms median and 9.400 ms p95. Reading a single staged scalar can reuse its stored value without temporarily installing each variable. For a nameref write that promotes the prefix to an indexed array, medians were 7.434, 7.366 and 13.728 ms respectively. PR #64 changed the caller's array, which excludes that binary from the typed-array timing comparison.

Apple M1 の配布設定でシェルの準備完了後から測った。8,192空行で履歴を整形する中央値は17.272 msから1.910 msになった。空行を1行ずつ処理するたびに次の単語まで走査していた実装を改め、各区間を一度だけ先読みする。一時配列対応の初回版では単純なスカラー読み出しも遅くなった。直前の一時値を直接読める経路を使い、同時比較の2,000回で2.959 msから2.386 msに短縮した。配列を変更する経路では関数内の値と呼び出し元の値を両方確認した。

Full-diff review found a different cost when ten calls each had 256 computed prefixes. At `e73cc20` each operand rebuilt the preceding variable bindings. On Apple M1 the median was 37.78 ms for constant arithmetic, against 1.73 ms with proven read-only expressions reading the pending scalars directly and 2.56 ms for Bash. With an array promotion preceding a chain of 256 ordinary decimal reads, medians were 39.47, 2.02 and 3.07 ms. The driver includes sizes 64, 128 and 256 with literal controls. Recursive arithmetic and subscript writes require a mutable view.

一つの呼び出しに多数の一時値を渡す場合は、右辺ごとに先行する変数をすべて退避するコストも生じた。256個の定数式を使う関数を10回呼ぶ試験で、中央値は37.78 msから1.73 msになった。書き込みのない式は先行値を直接参照し、再帰的に解釈する算術変数や添字への代入には変更可能な一時変数を使う。

A subsequent nine-trial comparison included repeated reads through a simple nameref to element zero of a promoted prefix. Across ten calls with 256 prefixes, keeping only the referenced scalar values reduced the median from 40.59 to 3.66 ms, with GNU Bash at 3.14 ms. A mixed two-link reference, text and arithmetic workload took 9.72 ms against Bash at 5.42 ms. Each sample checks the visible value and the next caller operation.

昇格した配列の要素0を名前参照経由で繰り返し読んだ場合も、必要な値だけを一時的に保持すると40.59 msから3.66 msに短縮できた。2段の名前参照・文字列・算術を混ぜた場合は9.72 msで、同じ条件の Bash は5.42 msだった。

A nine-trial shipping-build comparison at 256 prefixes per call, repeated ten times, isolated ordinary arithmetic on the parent. Reading an absent variable took 39.15 ms at `8ba6d1a`, 2.84 ms with the optimized operand check and 3.12 ms in GNU Bash 5.3.20. Incrementing a parent counter took 39.72, 2.37 and 3.40 ms. Every sample checked both the function operand and the parent's next value. The shared arithmetic lexer proves which names the expression touches. Recursive values, subscripts and writes involving earlier prefixes retain the full temporary scope.

同じ M1 で256個の一時代入を伴う関数を10回呼んだ。未設定変数の算術読み取りは39.15 msから2.84 ms、親のカウンターの増分は39.72 msから2.37 msになった。各試行で関数に渡る値と実行後の親変数を確認した。[Native workload](../tools/ci/post64.py)


The earlier compatibility timings for last-argument editing, line undo and prefix-history arrows ran a shared alias dialogue. Use a fresh run of the corrected named operations for those rows. A reference-version difference is identified separately in matrix reports. Native PR measurements retain raw key-to-visible samples, including p95, p99 and maximum. [PR #65 measurements](https://github.com/sanohiro/tonari-shell/pull/65)

従来の対話計測のうち、最後の引数の挿入、行の取り消し、履歴の前方一致の3項目は別の操作を測っていた。修正後は各項目の実際の操作を呼び、参照 Bash の版による差も明示する。両 OS の入力遅延は PR の実測結果に掲載する。


A subsequent M1 test isolated the cost of replacing element zero with a prefixed scalar. At 1,024, 2,048, 4,096 and 8,192 keys, 300 `a=next export a` operations took 5.913, 11.502, 22.614 and 44.755 ms at `857b12e`. Moving ownership of the existing elements into the destination gave 0.254, 0.254, 0.250 and 0.252 ms. GNU Bash 5.3.20 took 1.020, 1.019, 1.003 and 0.991 ms. These are medians of seven interleaved runs after one warmup, timed in the ready shell with setup and checks outside the interval. Each run checked the first, middle and last values, array attributes and count. The candidate reused the baseline PGO profile for this comparison. Sparse, associative and uppercase conversions at 4,096 keys also preserved their contents.

要素ゼロを一時スカラーで更新する処理では、通常の代入時に共有配列全体をコピーしていた。8,192要素・300回の更新は44.755 msから0.252 msになった。M1 実機上で初期化後に時間を測り、終了後に値・個数・属性を確認した。整数変換が失敗する際の復元は回帰試験で確認している。

<a id="mapfile-destinations"></a>

## Mapfile callbacks and directory stack writes / mapfile の書き込み先

Apple M1, macOS 27.2.1, November 29, 2026. Times are median milliseconds from process start to exit for 12 samples per executable after one warmup, rotating order in an isolated C locale. Tonari used its distribution release profile. The first correct implementation of `mapfile -O` committed the temporary indexed array through the directory stack setter. The tuned bulk reader retained only rows corresponding to existing stack slots. With one saved directory and 32,000 rows this reduced the number of retained paths to one per call.

| Operation | 38b7192 | First correct | Tuned | Bash 5.3.20 |
|---|---:|---:|---:|---:|
| Final ordinary `mapfile -t a < rows`, two rows | 3.889 | 3.950 | 3.771 | 8.554 |
| 500 reads of two rows, callback retargets existing nameref | 13.643 | 13.687 | 13.504 | 23.259 |
| One `mapfile -O1 -t DIRSTACK`, 32,000 rows | 5.201 | 5.231 | 4.251 | 10.236 |
| Same 32,000 rows, 100 reads in one shell | 104.807 | 266.907 | 37.741 | 133.512 |
| 1,000 bounded one-row directory stack updates | 17.632 | 17.622 | 17.556 | 26.412 |
| 1,000 / 2,000 / 4,000 one-row appends to `declare -au a` | 6.333 / 8.557 / 13.033 | 6.072 / 8.559 / 13.040 | 6.254 / 8.383 / 12.947 | 16.413 / 24.009 / 39.071 |
| 1,000 pairs of bulk reads alternating two `GLOBIGNORE` patterns | 9.914 | 9.957 | 10.039 | 24.558 |

The base missed the callback retarget and the bulk directory stack update. The bounded base updated the stack but exposed a stale variable listing. The base, first correct directory stack version and Bash retained the prior filter between the two bulk GLOBIGNORE assignments. The tuned version applied both changes. For the 100 bulk reads, the first correct version ranged from 264.793 to 270.246 ms, the tuned version from 37.200 to 38.550 ms and Bash from 132.728 to 134.457 ms. The 1,000 bounded reads took 0.665 of Bash time on this machine. Ordinary attributed appends already took ownership of the existing array before inserting. Counting those writes and varying the number of calls confirmed linear growth. Reproduce with `python3 tests/review_r3_state.py CANDIDATE BASH --before BASE --runs 12`. The signed base and tuned executables used in this table measured 1,982,064 and 1,982,080 bytes. Their Mach-O machine code measured 1,781,928 and 1,786,364 bytes. The tuned executable also includes the final redirection restoration change. [State and timing driver](../tests/review_r3_state.py)

M1 実機で各12回の中央値を計測した。保存先が1箇所のとき、32,000行を100回読み込む時間は、一時配列を反映する初回修正版の266.907 msから37.741 msになった。全行を検証し、スタックに入る行だけを保持する。通常の大文字属性付き配列への1行追記は、修正前から既存の配列を再利用している。

On the M1, the picker comparison timed an uninterrupted paste through the visible selected row. The first 41 interleaved pairs measured 0.040/0.059 ms before and 0.043/0.063 ms after the fix (median/p95). Reversing the starting order gave 0.037/0.046 and 0.037/0.049 ms. Each series had three warmups, a private PTY and otherwise matching Cargo release builds. The interrupted-input check also verified the accepted draft at every interior byte boundary of the paste.

補完候補の選択行が表示されるまでを M1 の疑似端末で測った。開始順を反転した2組の計測で p95 の差は 0.003〜0.004 ms。割り込み時の正しさは確定後のコマンド行で別に確認した。[PTY regression](../tests/shell.py)

## Distribution builds after PR 62 / PR 62 以降の配布ビルド

The signed M1 distribution shrank from 2,162,816 to 1,982,048 bytes. The static Linux x86-64 release shrank from 2,856,888 to 2,648,952 bytes on AMD EPYC. Reusing the saved M1 profile reproduced the measured binary byte for byte. The report includes all section sizes, visible-input controls, first prompt, short and long pathname prefixes and the numeric-array regression. [Size and latency](distribution-size.md#shipping-build-measured-against-pr-62)

署名済み M1 版は 2,162,816 → 1,982,048 バイト、AMD EPYC 7763 で測った静的リンクの Linux x86-64 版は 2,856,888 → 2,648,952 バイト。M1 は保存した学習結果から同一のファイルを再ビルドできた。入力の画面反映、初回プロンプト、短いパスと長いパスの glob、数値配列で残った差も記録した。[サイズと速度の実測](distribution-size.ja.md#pr-62-と採用版の比較)

## Export through an array-element nameref

Native Apple M1, distribution build, November 29, 2026. The table gives median shell CPU milliseconds from `times` around 12,000 builtin calls. Twelve measured runs per executable followed four warmups, with rotating order. GNU Bash 5.3.20 prints a diagnostic for each successful element export. All four shells redirected the loop's stderr to `/dev/null`.

| Operand | 390bf32 | First correct version | In-place append | GNU Bash 5.3.20 |
|---|---:|---:|---:|---:|
| Ordinary `export v=$i` | 7 | 7 | 7 | 21 |
| `r='a[0]'`, `export r+=x` | 11 | 9 | 4 | 63 |
| `r='a[(j++)%2]'`, `export r+=x` | 10 | 9.5 | 6 | 63 |
| Same index, integer array, `export r+=1` | 10 | 8 | 8 | 56 |

For the indexed string case, run `a=(A B); j=0; declare -n r='a[(j++)%2]'; times; { for ((i=0;i<12000;++i)); do export r+=x; done; } 2>/dev/null; echo "$j/${#a[0]}/${#a[1]}"; times`. The result is `12000/6001/6001`. The parent produced `12000/1/1`. For the integer case, start with `declare -ia a=(10 20)` and verify `6010 6020`. The parent produced `1 1`. The first correct version copied the previous contents. The in-place path reuses the selected element's existing string storage when its attributes permit it. [Behavior and diagnostics](compatibility.md#export-through-an-array-element-nameref--配列要素を指す名前参照の-export)

配布版と GNU Bash 5.3.20 を同じ Apple M1 で交互に実行した。添字を評価して選んだ文字列へ直接追記すると、12,000 回の添字付き追記に使うシェル CPU 時間の中央値は最初の修正版の 9.5 ms から 6 ms に下がった。通常のスカラーの `export` は各 Tonari 版とも 7 ms だった。

## Shipping binary size and latency / 配布サイズと応答時間

The shipping binaries built from the same Rust toolchain are 132,176 bytes smaller on Apple M1 and 142,400 bytes smaller on Linux x86-64 than at `b55dcac`. The comparison includes the first prompt, full editor updates, history and completion, script execution and verified pipe transfers through 256 MiB. [Measurements and isolated trials](distribution-size.md)

着手時の Tonari と、通常の配布条件で再ビルドした過去版・統合版を比較した。ファイルサイズ、機械語、読み取り専用データ、応答時間の中央値と p95、速度低下で採用を見送った実装を記録している。[配布サイズと応答時間](distribution-size.ja.md)

## Recurring evaluator, history and binding paths / 入れ子実行・履歴・特殊変数

The base is `5b6daf2`. The table gives median milliseconds from process start through verified output, exit status and stderr for that base, the integrated candidate `cfa3ed1` and GNU Bash 5.3.20. The physical Apple M1 ran 15 samples per executable. The native Ubuntu x86-64 runner used an Intel Xeon 6975P-C and nine samples, rotating the executable order after a warmup. [Nesting driver](../tests/review_nesting.py) · [Hosted artifacts](https://github.com/sanohiro/tonari-shell/actions/runs/46232875667)

| Workload | Apple M1 base / candidate / Bash (ms) | Linux x86-64 base / candidate / Bash (ms) |
|---|---:|---:|
| Startup through `-c :` | 4.838 / 4.621 / 10.549 | 0.249 / 0.232 / 0.631 |
| 128 nested evals | 4.570 / 4.690 / 10.460 | 0.750 / 0.731 / 1.646 |
| 128 function calls with local state | 4.782 / 4.718 / 11.690 | 0.864 / 0.831 / 3.186 |
| 128 sourced files on the active chain | 7.180 / 6.682 / 12.623 | 1.567 / 1.009 / 2.294 |
| Mixed calls, 64 levels | 11.496 / 11.057 / 19.667 | 2.633 / 2.252 / 4.760 |
| 1,000 sequential small sources | 24.357 / 23.608 / 32.831 | 3.126 / 2.548 / 5.145 |

On the M1, repeating a 64-level chain 32 times within one process took 6.515 / 6.640 / 26.184 ms for eval, 8.268 / 8.404 / 31.805 ms for functions and 44.175 / 38.577 / 59.408 ms for source. Shallow eval and function timings are close to their previous values. Multiple source levels benefit from a reusable parse for repeated one-line files, and from reading once into a sized buffer while advancing the shared description's offset. A native address probe at the bottom of eight sourced files measured 15,040 bytes per level in the first working segmented version. Moving only the file contents to the heap left that figure at 15,040. Keeping the independent, 4 KiB large-file probe in its own frame reduced it to 11,072. The same zero-signal probe is described below under interpreter stack use.

M1 の `source` 1,000 回は Bash 所要時間の約 72% で、目標の 2/3 には届いていない。1回の起動内で64段の入れ子を32回繰り返す場合は約65%。スタックの計測では短いファイル本文をヒープへ移しただけでは効果がなく、大きいファイル専用の先読みフレームを分離して初めて実際の使用量が減った。ファイルの内容・読み込み位置・エイリアスが変わる対照も検査する。

The macOS 15.8.2 arm64 hosted runner showed higher variance. On the same candidate, 128 nested sources took 8.245 / 7.138 / 9.382 ms and 1,000 sequential sources took 18.120 / 20.195 / 27.027 ms. The physical M1 and hosted machine disagree on the direction of that small-file throughput change. The successful regular-file read now advances the open description without a subsequent seek. The physical M1 and Linux x86-64 results support the source change, and the hosted Mac sample is recorded as a slower result. CI 上の Mac では短いファイルの連続読み込みが前版より遅い回があった。すべての環境で高速化したという判定には含めていない。

For a 32,000-row plain history file on the native Xeon runner, refining an old prefix took 0.117 / 0.125 ms (median / p95) on the base and 0.037 / 0.044 ms with the prefix match reused. The first old match was 0.133 / 0.163 and 0.145 / 0.192 ms respectively. GNU Bash has no matching inline suggestion facility. In the separate physical M1 trial with 32,000 rows, a refinement was 0.457 / 0.583 ms before and 0.015 / 0.025 ms after. Each sample waited for the full visible suggestion marker. 履歴の初回探索と、同じ候補を追加の打鍵で絞る操作は分けて測った。古い一致を繰り返し探す時間は消え、初回探索は残る。[PTY driver](../tools/bench_history.py)

<a id="third-review"></a>

## Third external review / 第3回外部レビュー

These medians include shell startup, completion of the script and process exit. Each sample checked the observable result in an isolated HOME. The base was `ee9287c`. The Apple M1 run used nine interleaved measurements per executable after warm-up; the Ubuntu 24.04 x86-64 job used five. Both used GNU Bash 5.3.20. The Linux measurements below are from `7613077` on a Xeon 6975P-C. The state suite completed on that runner; a later, separate language check reported a locale difference. [Run and artifacts](https://github.com/sanohiro/tonari-shell/actions/runs/46224311809)

| Workload | Machine | Base (ms) | Changed (ms) | Bash (ms) |
|---|---|---:|---:|---:|
| Integer indexed append ×2,000 | M1 | 38.564 | 5.675 | 12.533 |
| Lowercase indexed append ×2,000 | M1 | 38.171 | 5.063 | 12.173 |
| Integer associative append ×2,000 | M1 | 82.153 | 5.787 | 13.240 |
| Integer indexed append ×2,000 | Xeon | 110.274 | 2.136 | 4.206 |
| Lowercase indexed append ×2,000 | Xeon | 108.531 | 1.643 | 3.918 |
| Integer associative append ×2,000 | Xeon | 231.596 | 2.662 | 4.865 |

The Linux base took 14.944, 57.707 and 231.596 ms for 500, 1,000 and 2,000 associative appends. The changed path took 0.832, 1.446 and 2.662 ms. Keeping an extra shared owner during numeric append previously forced the entire table to be copied before insertion. A different workload populated 800 shell variables and ran 100 command substitutions assigning a literal index with printf. On M1 this took 7.753, 4.940 and 85.431 ms for the base, changed shell and Bash. In the corresponding 800-variable creation control the medians were 4.639, 4.617 and 10.949 ms; the change in that control is within timing variation.

配列へ500、1,000、2,000回と追記し、要素数を毎回検証した。変更前の連想配列では追記のたびに既存の表を複製していた。通常の変数作成だけを測った対照では明確な改善を確認できず、高速化の件数には含めていない。再実行は `python3 tests/review_r3_state.py CURRENT BASH --before BASE --runs 9`。[State cases](../tests/review_r3_state.py) · [Language measurements](review-r3-language.md) · [Interactive measurements](review-r3-editor.md) · [Runtime measurements](review-r3-runtime.md)

Native measurements for the whole-shell review of `1754509` cover startup, editing, parsing, expansion and process control. 入力の裾の遅延と Bash との比較は全体監査にまとめた。 [Whole-shell review / 全体監査](whole-shell-audit.md)

### Whole-shell measurements on the review branch / 全体の再計測

The five whole-shell suites (startup, keys, editor, language and process control) completed on both native targets at `0b3f79b`. The table compares that revision with `ee9287c` and GNU Bash 5.3.20 on the same runner. PTY latency ends when the edited text and caret are visible. Startup and process times are medians. [Whole-shell artifacts](https://github.com/sanohiro/tonari-shell/actions/runs/46227046129) · [Review and completion at 6823d92](https://github.com/sanohiro/tonari-shell/actions/runs/46228298045)

| Operation 操作 (ms) | Runner | Previous | Changed | GNU Bash |
|---|---|---:|---:|---:|
| Single key, p99 | macOS arm64 | 1.500 | 0.862 | 0.390 |
| Single key, p99 | Linux x86-64 | 0.076 | 0.066 | 0.092 |
| Insert in the middle, p99 | macOS arm64 | 0.646 | 0.350 | 0.442 |
| Insert in the middle, p99 | Linux x86-64 | 0.275 | 0.088 | 0.216 |
| Clean interactive startup to prompt | macOS arm64 | 3.857 | 3.904 | 10.505 |
| Clean interactive startup to prompt | Linux x86-64 | 0.403 | 0.427 | 0.921 |
| 32 external commands | macOS arm64 | 38.188 | 36.503 | 55.168 |
| 32 external commands | Linux x86-64 | 12.128 | 12.279 | 16.623 |

Linux took 12.781 ms for the corresponding native spawn/wait control. Hosted macOS showed substantial tail variation with all three binaries. For example, the medians for a single visible keystroke were 0.144, 0.147 and 0.147 ms. The hosted macOS result still exceeds the Bash p99. The physical M1 long-line measurements below have a different workload and sample population.

ネイティブの両OSで各5系統を完走した。行中挿入は両OSで改善した。ホスト型macOSでは、単独キーの中央値は3本とも約0.15 msで、p99はBashの方が短い。Linuxの32連続起動はBashの74%で、対応するOS対照の12.781 msに近い。初回プロンプト、初回コマンド、単一CPUでの表示、キャッシュ更新後の補完は各成果物で確認できる。

On the physical M1, a Time Profiler control sourced a regular file with 2,048 unmatched literal case arms and a matching final arm 64 times. It yielded 50 samples on the base and 47 on the release at `6823d92`. This small difference does not establish a CPU gain for that regular-file workload. A separate System Trace on 48 two-stage pipelines recorded 48 pipe calls, 96 posix_spawn calls and 96 wait4 calls in the parent. Wait4 accounted for 81.9 ms of cumulative traced duration, including 10.3 ms on CPU. Profiling adds overhead. For uninstrumented timings see the process-control rows above. The Linux UTF-8 append-and-length control retired 65.55 million instructions on the base and 63.94 million on the reviewed branch. [Linux perf counters](https://github.com/sanohiro/tonari-shell/actions/runs/46228126154)

M1実機で通常ファイルから読む `case` とパイプ由来の入力を区別した。前者のCPUサンプルは50対47で明確な差は出なかった。別計測の48組のパイプでは親が子96個を起動しており、wait4の累積81.9 msのうちCPU実行は10.3 msだった。待機時間をシェルがCPUで実行した処理時間として数えていない。

### Ctrl-R across 128 history imports / 128 回の履歴取り込みをまたぐ検索

On 2026-11-29, native arm64 `cargo build --release` executables on an Apple M1 running macOS 27.2.1 searched for the oldest command after 128 alternating local commands and plain-file imports. The timer runs from the Ctrl-R input packet through a binding that prints the selected line. Each sample uses a fresh PTY and home. Three warmups precede 21 rotated samples. `python3 tests/review_r3_editor.py CURRENT BASH --previous FIRST --timing 21` includes this case as `journal-search-order`.

| Shell | Median ms | p95 ms | Range ms |
|---|---:|---:|---:|
| First ordered merge | 0.224 | 0.518 | 0.185–1.811 |
| Ordered merge scanning across nonmatching imports | 0.176 | 0.398 | 0.127–0.540 |
| GNU Bash 5.3.20 | 0.338 | 0.690 | 0.293–0.755 |

The first implementation searched a separate journal interval at every imported row. The revision searches one contiguous interval when none of the imported rows match. An earlier 21-sample run gave medians of 0.177 / 0.117 / 0.287 ms. Concurrent build activity increased variation in the final run.

Apple M1 の実機で、128 回の通常履歴取り込みとローカル入力のあと、最も古いコマンドを Ctrl-R で検索した。監査用バインドが選択行を出力するまでを計測した。取り込んだ行に一致がなければ共有ジャーナルの区間をまとめて検索できる。各回の HOME と PTY を分け、3 回の暖機後に順番を変えて 21 回計測した。最終計測では並行ビルドによりばらつきが大きかった。[回帰試験と計測](../tests/review_r3_editor.py)

## Editing a long visible line / 長い行の編集

On M1, 25 rotated PTY samples started with a 16 KiB pasted line. The timer stopped at the visible edit marker. A binding then checked the complete buffer. Values are median / p95 milliseconds.

| Operation | Before ASCII viewport change | After | GNU Bash 5.3.20 |
|---|---:|---:|---:|
| Insert near the beginning | 0.209 / 0.222 | 0.133 / 0.150 | 0.883 / 0.932 |
| Delete near the beginning | 0.275 / 0.406 | 0.169 / 0.189 | 0.893 / 0.941 |
| Home followed by insertion | 0.114 / 0.137 | 0.064 / 0.084 | 0.455 / 0.466 |

端末が表示できる範囲に限って印字可能な ASCII と隣接境界を検査する。複合文字を含む場合は既存の書記素処理に戻る。計測は目的の文字が PTY に現れるまでで、物理ディスプレイの描画時間は含まない。[Editing driver](../tools/bench_editing.py)

On the same M1, forward history search from a recalled entry now compiles the query once and resumes at the previous occurrence on repeated keys. For a single search over 1,000 / 2,000 / 4,000 entries, the first working implementation took 0.177 / 0.195 / 0.299 ms. A reusable substring finder took 0.110 / 0.147 / 0.225 ms and Bash took 0.066 / 0.123 / 0.168 ms. The previous release did not implement this operation. Repeating search through 64 / 128 / 256 matching rows, separated by 24 unrelated rows each, took 4.34 / 13.83 / 47.49 ms before caching the selected position and 4.39 / 8.47 / 17.23 ms after. Bash took 1.12 / 2.17 / 4.28 ms. The 256-match single-key p95 was 0.334 / 0.081 / 0.020 ms respectively.

前方検索の連打で、それまでに通過した行を毎回検索する処理を取り除いた。256 回の合計と一打の p95 は改善し、Bash との速度差は残った。既に表示できる一致行の目印を PTY で読み取り、次のキーを送る方法で計測した。[Forward search checks](../tests/review_r3_editor.py)

## Copying an existing scalar / 既存スカラーへの代入

A plain assignment from another stored variable took an owned snapshot and then copied it again into the destination. The plain assignment now moves the snapshot. Literal and append operations still reuse the destination buffer. On a native Apple M1, UTF-8 text of 16,384 ASCII bytes assigned 1,024 / 2,048 / 4,096 times took 9.574 / 11.272 / 11.957 ms before and 8.619 / 9.641 / 11.027 ms after. GNU Bash 5.3.20 took 68.480 / 122.061 / 217.433 ms. Each sample launched a release shell in an isolated directory and verified the length. Nine interleaved timings followed three warmups per executable. Other processes were active. The absolute gains on short inputs were small.

16 KiB の変数を別の既存変数へ代入する経路で、所有済みの文字列を移動して2回目のコピーを省いた。入力の長さと反復回数を分け、短い値、文字列の連結、配列要素への代入と追記も対照として調べた。配列の2経路では一貫した効果を確認できず、この変更の高速化実績には含めていない。

## Second external review, whole-input scaling (2026-11-29)

The driver checks the exact output, exit status and stderr of each sample. It opens a new shell with a real file or seekable stdin, shuffles the executable order, drops one warmup and reports seven-run medians. The baseline is `80cce30`. At N = 1,024, wall times in milliseconds were as follows. The linked artifacts include N = 256 and 512, host details and the Bash versions. [Driver](../tools/ci/second-review.py) · [Native measurements](https://github.com/sanohiro/tonari-shell/actions/runs/46157814490)

| Workload | Apple arm64 previous / candidate / Bash | Linux x86-64 previous / candidate / Bash |
|---|---:|---:|
| Nested `if` statements, regular file | 465.48 / 5.51 / 11.61 | 618.98 / 2.81 / 5.68 |
| Same script on seekable stdin | 483.93 / 7.55 / 13.63 | 611.84 / 3.89 / 5.59 |
| Separate `case` statements in one substitution | 243.88 / 6.16 / 17.80 | 375.02 / 3.91 / 8.47 |
| Replace a two-character pattern in UTF-8 text | 40.20 / 3.74 / 10.19 | 26.78 / 0.73 / 5.70 |

計測対象は各シェルの起動から結果の取得まで。実行順を入れ替え、毎回終了値・標準出力・標準エラーを検査した。Linux の標準入力経由では候補版は Bash の約 70% で、目標の 2/3 にわずかに届かなかった。数値は上記の CI が計測した候補コミット `524fabe` のもの。

<a id="r2-hosted-2026-11-29"></a>

### Six-workload follow-up / 6項目の追加計測

Hosted native run 46161126355 compared the distribution build at `bd4370b` with `80cce30`. The macOS 15.8.2 runner used a virtual Apple M1, arm64 Bash 5.3.20 and `en_US.UTF-8`. Ubuntu 24.04 used an Intel Xeon 6975P-C, x86-64 Bash 5.2.21 and `C.UTF-8`. Both used Rust nightly 1.102.0 (6905905bb). The driver launched each shell in a fresh process, checked output, stderr and status, shuffled shell order, discarded one warm-up and took the median of seven runs. [Workload definitions](../tools/ci/second-review.py) · [Native run and downloadable artifacts](https://github.com/sanohiro/tonari-shell/actions/runs/46161126355)

| Workload | N | Apple arm64 baseline / revised / Bash (ms) | Linux x86-64 baseline / revised / Bash (ms) |
|---|---:|---:|---:|
| Nested if, regular file | 256 | 33.436 / 4.159 / 9.221 | 34.714 / 0.945 / 2.210 |
| Nested if, regular file | 512 | 125.411 / 5.033 / 11.721 | 145.589 / 1.551 / 3.163 |
| Nested if, regular file | 1,024 | 501.794 / 5.987 / 13.345 | 615.606 / 2.592 / 4.880 |
| Nested if, seekable stdin | 256 | 32.191 / 4.472 / 9.294 | 34.055 / 1.207 / 2.001 |
| Nested if, seekable stdin | 512 | 122.007 / 5.154 / 10.770 | 144.183 / 2.015 / 3.119 |
| Nested if, seekable stdin | 1,024 | 491.293 / 6.180 / 12.292 | 603.686 / 3.646 / 4.718 |
| Case statements in one substitution | 256 | 20.706 / 5.124 / 11.647 | 24.527 / 1.496 / 3.086 |
| Case statements in one substitution | 512 | 75.291 / 5.754 / 16.157 | 92.418 / 2.470 / 4.691 |
| Case statements in one substitution | 1,024 | 273.253 / 5.983 / 16.442 | 401.679 / 4.010 / 7.590 |
| Associative insert, delete and ordered listing | 256 | 6.050 / 6.178 / 18.362 | 6.356 / 4.139 / 9.611 |
| Associative insert, delete and ordered listing | 512 | 9.016 / 6.430 / 27.505 | 12.294 / 7.761 / 18.515 |
| Associative insert, delete and ordered listing | 1,024 | 13.487 / 8.362 / 46.167 | 24.163 / 14.790 / 35.662 |
| Create named variables with printf -v | 256 | 3.634 / 3.446 / 8.253 | 0.754 / 0.747 / 1.877 |
| Create named variables with printf -v | 512 | 4.627 / 4.717 / 12.063 | 1.059 / 1.107 / 3.100 |
| Create named variables with printf -v | 1,024 | 4.336 / 4.612 / 13.474 | 1.859 / 1.902 / 6.578 |
| Replace a two-character UTF-8 pattern | 256 | 5.106 / 3.807 / 8.710 | 1.512 / 0.403 / 1.195 |
| Replace a two-character UTF-8 pattern | 512 | 13.552 / 5.580 / 11.470 | 6.161 / 0.440 / 1.996 |
| Replace a two-character UTF-8 pattern | 1,024 | 47.430 / 4.019 / 13.165 | 31.171 / 0.588 / 5.169 |

| Distribution executable | Baseline (bytes) | Revised (bytes) | Increase |
|---|---:|---:|---:|
| macOS arm64 Mach-O | 2,063,232 | 2,129,632 | 66,400 (3.2%) |
| Linux x86-64 static PIE | 2,712,728 | 2,804,056 | 91,328 (3.4%) |

At N = 1,024 the candidate took 77.3% of Bash time on Linux seekable stdin, above the two-thirds target. The other eleven candidate/host combinations at that size met the target. Variable creation took 6.4% longer than baseline on macOS and 2.3% longer on Linux. The artifact records medians for these six workloads. It provides no individual trials or uncertainty estimates, and the two runners used different Bash versions. Later corrections to process replacement, signal handling and deferred redirection postdate this measured revision.

両機種で配布版を比較し、256・512・1,024の各サイズで起動から終了までの7回の中央値を記録した。表の値は順に基準版・候補版・各機種の Bash、単位は ms。N = 1,024 では Linux の seekable stdin が Bash の 77.3% で目標の 2/3 を超え、ほかの11組は目標内だった。変数作成は基準版より macOS で 6.4%、Linux で 2.3% 遅い。配布物はそれぞれ66,400バイト、91,328バイト増えた。計測コミットより後の修正や、端末入力・共有パイプの待ち時間はこの表の対象外。[実機計測](https://github.com/sanohiro/tonari-shell/actions/runs/46161126355)

<a id="ordered-redirection-review"></a>

## Ordered redirection operands / リダイレクト語の評価順

Native macOS arm64 on Apple M1, Rust 1.96.1 release, Bash 5.3.20, local APFS temporary directory. Two warmups preceded 15 rotating samples per executable with `LC_ALL=C`, `PATH=/usr/bin:/bin`, and `--noprofile --norc -c`. Times cover launch through verified output. The first implementation installed each redirection separately when a later word required expansion. The second reused the normal descriptor actions for plain paths and quoted, stored scalars. Both Tonari executables were 2,395,520 bytes. Bash was 873,872 bytes.

| Script | First median (ms) | Optimized median (ms) | Bash median (ms) |
| --- | ---: | ---: | ---: |
| `f=/dev/null; for ((i=0;i<700;i++)); do : >/dev/null >"$f"; done; echo "$i"` | 19.541 | 18.801 | 27.900 |
| `for ((i=0;i<65;i++)); do printf hi >first >"$(test -f first && echo after)"; done; cat after` | 66.390 | 66.608 | 86.706 |
| `f=3-; for ((i=0;i<500;i++)); do printf x >&"$f"; done; cat 3-` | 35.785 | 35.241 | 43.395 |

A second 15-sample run of the quoted path measured 22.815, 22.305 and 33.248 ms respectively. Its first run ranged from 18.360–57.468 ms before to 18.513–26.746 ms after. Reusing descriptor actions gave a small repeated improvement on the quoted path. File truncation and child waits remained above the two-thirds time target in the first run. The tests use fresh paths to check creation order, visible fd state and scope. [Witnesses](../tests/shell.py)

<a id="evaluation-stack-interrupt"></a>

## November 28 · Evaluation stack and interrupt handling / 評価スタックと割り込み

On an Apple M1 MacBook Air, Darwin 27.2.0 arm64, Rust 1.96.1 release, two warmups preceded 15 measured launches per executable in rotating order. Each command ran with `--noprofile --norc -c`, `LC_ALL=C` and `PATH=/usr/bin:/bin`. The first version checked the native stack floor while maintaining an expansion depth counter. The second checked the floor directly and moved builtin redirection handling into a separate frame. The binaries were 2,395,504 and 2,378,992 bytes respectively. The Bash 5.3.20 reference was 873,872 bytes.

| Script | First median (ms) | Second median (ms) | Bash median (ms) |
| --- | ---: | ---: | ---: |
| `f(){ if (( $1 )); then f $(( $1 - 1 )); fi; }; for ((i=0;i<300;i++)); do f 8; done; echo "$i"` | 8.819 | 8.904 | 20.889 |
| `x=abc; for ((i=0;i<3000;i++)); do : "$x" "$x" "$x" "$x"; done; echo "$i"` | 6.397 | 6.571 | 20.777 |
| `f(){ { { :; } 3>&1; } 3>&1; }; for ((i=0;i<300;i++)); do f; done; echo "$i"` | 5.793 | 5.840 | 12.605 |

The output was 300, 3000 and 300. In a separate interleaved run the first/second function times were 12.065/11.786 ms and the redirected group times were 7.959/7.404 ms. The timing differences varied across runs. A native stack sample gave a repeatable reduction from 10,960 to 9,872 bytes per function level. Bash used 1,010 bytes per level in the same script. To measure, run `f(){ if (( $1 )); then f $(( $1 - 1 )); else kill -0 "$$"; fi; }; f 0; f 8; :` and record the stack address at both calls to libc `kill` using a debugger or interposer. Divide the address difference by eight. Signal zero checks the PID without sending a signal. The saved stack space and smaller executable justified the change. [Bounded native and terminal regressions](../tests/shell.py)

Apple M1 の同一環境で各シェルの実行順を入れ替え、出力と時間を確認した。通常の関数呼び出しでは、リダイレクト専用フレームを分離した結果、1 段のスタック使用量が 10,960 バイトから 9,872 バイトになった。実行時間の差は試行間で変動した。Bash はこの例で 1 段 1,010 バイトだった。時間・スタックの値はこの入力とビルドに対する実測である。

<a id="independent-review-follow-up"></a>

## November 28 · Fixes from the independent review / 独立レビューで見つけた不具合の修正

Each cell gives median elapsed milliseconds for **previous Tonari / fixed Tonari / GNU Bash**. The previous release was `437fc20`, the runtime under test was `8669b95`. Linux used a native AMD EPYC 7763 64-Core Processor with Bash 5.2.21. macOS used Apple M1 (Virtual) with Bash 5.3.20. Script timings use 15 interleaved trials after five warmups in an already-started shell. The 11-sample PTY measurements time Tab through a bound key displaying the resulting draft. The startup suite uses 31 samples. Full median and p95 results for all cases are in the [native run](https://github.com/sanohiro/tonari-shell/actions/runs/46147939793).

| Checked workload | Native Linux x86-64, ms | Native macOS arm64, ms |
| --- | ---: | ---: |
| 256 readonly listings with 1,024 aliases | 40.929 / 1.435 / 3.654 | 21.677 / 1.198 / 3.547 |
| 40 declarations of 1,024 inherited names | 336.449 / 16.996 / 168.691 | 219.083 / 10.459 / 106.309 |
| 256 live option listings | 3.807 / 4.099 / 8.362 | 3.608 / 3.720 / 8.582 |
| 512 nameref lengths over 1,024 elements | 10.241 / 0.710 / 1.788 | 5.782 / 0.683 / 1.561 |
| 2,048 appends of 256 bytes to one array element | 283.855 / 2.456 / 384.684 | 29.234 / 1.554 / 105.812 |
| 2,400 silent rotations of a 129-entry directory stack | 12.934 / 4.481 / 7.452 | 9.432 / 2.133 / 7.297 |
| First Tab, 10,000 filenames with folded matches | 6.269 / 0.189 / 8.266 | 4.946 / 0.260 / 56.785 |
| First Tab, one folded filename match among 10,000 | 3.826 / 3.796 / 3.703 | 3.821 / 3.846 / 7.294 |
| First Tab, one PATH directory with 10,001 entries | 3.827 / 4.102 / 3.709 | 3.868 / 3.992 / 7.207 |
| Second Tab, one PATH directory with 10,001 entries | 3.605 / 0.095 / 3.690 | 3.653 / 0.149 / 7.467 |
| Second Tab, same 10,001-entry PATH directory four times | 14.028 / 0.106 / 14.431 | 14.641 / 0.152 / 29.843 |
| Plain shell startup | 0.375 / 0.372 / 0.894 | 3.531 / 3.513 / 7.773 |
| Exec to first interactive login prompt | 18.013 / 18.239 / 26.025 | 5.093 / 5.078 / 10.229 |

The directory contains 10,000 non-executable files with the shared prefix and one executable with the rare prefix. The ambiguous filename search can stop once additional entries cannot change the common prefix. A unique match needs a full search. Command completion builds the directory index on first use and checks permissions on subsequent requests. Sharing its space budget between names and index entries lets the 10,001 entries fit. Interactive completion visits repeated PATH components once. `compgen -c` preserves their output multiplicity. Live option listings compute the current flags after changes; the previous release could time a stale value. The startup rows include the cost of validating inherited PWD. Absolute startup and filesystem timings depend on the host. [Terminal measurements](../tools/bench_completion.py) · [Startup workload](../tools/bench_login.py)

On the EPYC, the first Tab for the single PATH directory cost 0.393 ms more than Bash. The second Tab saved 3.595 ms. A unique folded filename also took 0.093 ms longer than Bash. Keep both cold controls in future comparisons. For 256 `declare -prx` calls the fixed Linux shell took 2.581 ms versus Bash at 4.474 ms. The fixture separately verifies the contents of the union of the readonly and exported bindings.

The physical M1 also ran separate first-working and tuned builds. For 10,000 checked associative key/value replacements the first correct version took 14.588 ms, the tuned version 12.923 ms and Bash 50.397 ms. For 2,400 silent one-slot directory rotations with long names, the previous / first / tuned / Bash times were 7.506 / 7.831 / 0.674 / 5.213 ms. For 256 readonly declarations with 512 aliases, a first correct build took 8.356 ms and borrowing the visible names reduced that to 5.264 ms in the same interleaved run. The final implementation selects the readonly names directly. A 100-launch startup control with valid inherited PWD measured 4.555 / 4.492 / 12.565 ms for previous / fixed / Bash. With stale PWD it measured 4.786 / 4.658 / 12.160 ms.

The Linux static PIE grew from 2,674,232 to 2,712,728 bytes. The native macOS CI executable grew from 2,030,144 to 2,063,232 bytes. The build adds no runtime library dependency. To reproduce, dispatch `native-benchmarks.yml` with `previous=437fc20`, the `review-findings` suite and the `ubuntu-24.04` and `macos-15` runners. For a single script use `python3 tools/bench_scripts.py NEW --previous OLD --bash BASH --timing started --runs 15 --case witness-inherited-declare-1024`. For the terminal cases use `python3 tools/bench_completion.py OLD NEW --bash BASH --review-completion --runs 11`.

各セルは変更前・修正後・Bash の順で、単位は ms。補完用ディレクトリには接頭辞が共通する通常ファイル1万件と、別の接頭辞を持つ実行可能ファイル1件を置いた。初回の一意な補完にはディレクトリ全体の走査が必要で、PATH 索引も初回に作る。候補が多い初回、該当が1件だけの初回、2回目の Tab を個別に計測した。配列・変数・子プロセスの回帰試験では、値だけでなく引数の境界、終了状態、子に渡った環境も確認する。[レビューの追試](review-evaluation.md#runtime-follow-up)


<a id="independent-review-trial"></a>

## November 28 · Independent reviewer controls / 独立レビューの対照計測

Native release medians in milliseconds for old Tonari, shell revision `c70e173` and Bash, interleaved on the same host. The M1 ran GNU Bash 5.3.20. The Ubuntu x86-64 array run used an EPYC 7763 and the system Bash. Times for appends and listings start after shell setup. Tab timing covers input through visible response in the same PTY session. The first Tab builds the command index. It is important to report that cost as well as later savings.

| Operation | Old revision | M1 old / current / Bash | Linux old / current / Bash |
| --- | --- | --- | --- |
| 5,000 associative compound appends | `ff7e9b4` | 484.040 / 3.914 / 11.333 | 1,480.813 / 5.736 / 15.133 |
| First command Tab | `06a998a` | 0.894 / 0.957 / 2.411 | [Previous native comparison](#priority-implementation) |
| Second command Tab | `06a998a` | 0.843 / 0.079 / 1.598 | [Previous native comparison](#priority-implementation) |
| 200 full shopt listings | `0bf6aa0` | 14.840 / 3.299 / 16.805 | [Previous native comparison](#listings-expansion-native) |

Reproduce using the corresponding old release in each command. M1 used 9 array and listing samples and 19 PTY sessions. M1 p95 for the append case was 488.458 / 4.103 / 11.721 ms. Earlier samples concurrent with building the holdout showed substantial contention and were repeated after the build finished. See the [Linux run](https://github.com/sanohiro/tonari-shell/actions/runs/46143318949) and the [blind scores](review-evaluation.md).

```sh
python3 tools/bench_scripts.py "$current" --previous "$old" --bash "$bash" --timing started --runs 9 --case r8-append-assoc-5000
python3 tools/bench_completion.py "$old" "$current" --bash "$bash" --command-cache --runs 19
python3 tools/bench_scripts.py "$current" --previous "$old" --bash "$bash" --timing started --runs 9 --case shopt-list
```

別コンテキストの仮説を受け取った後に比較した。ビルドと同時に採った M1 の測定では分散が大きかったため、上の表にはビルド終了後の計測値を載せた。Linux の Tab と一覧表示へのリンク先は各修正当時の測定で、今回の再計測は配列追記である。

## Source-review workloads / ソース監査の実測

<a id="review-2026-11-28"></a>

Release executables were timed in interleaved order on a native Apple M1 and a native Ubuntu 24.04 x86-64 runner. Each cell shows previous Tonari (#54), the review build and the local GNU Bash in milliseconds. These measurements include process startup, execution and exit. The Linux control was Bash 5.2 and the M1 control was GNU Bash 5.3.20. The builtin driver takes 11 measured samples after warmup. [Measurement driver](../tests/review_builtins.py)

| Workload | Apple M1 (ms) | Linux x86-64 (ms) |
| --- | ---: | ---: |
| 1,500-line function via redirected stdin | 643.668 / 8.793 / 21.922 | 914.811 / 3.537 / 8.146 |
| 800 physical directory changes | 8.267 / 8.782 / 21.203 | 1.116 / 1.107 / 3.208 |
| Read about 1 MiB line by line | 12.345 / 7.997 / 33.119 | 4.695 / 1.701 / 14.656 |
| Count-limited mapfile, 1,200 lines | 10.507 / 7.019 / 17.655 | 2.269 / 0.952 / 3.178 |
| 5,000 formatted integers | 15.200 / 14.943 / 40.493 | 2.021 / 2.046 / 8.990 |
| Startup with BASH_ENV | 5.071 / 5.907 / 13.100 | 0.254 / 0.248 / 0.620 |

PTY latency uses an already running shell and measures from input to the corresponding visible response. With 10,000 records or directory entries on M1, median / p95 for the review build were 0.107 / 0.111 ms for Ctrl-R and 3.651 / 3.724 ms for Tab. GNU Bash measured 0.281 / 0.299 and 7.360 / 7.768 ms. A 16 KiB bracketed paste measured 2.409 / 2.435 ms for Tonari and 17.080 / 17.480 ms for Bash across interleaved trials. [Input harness](../tools/bench_editor_input.py)

Linux PTY measurements (current Tonari median / p95) were 0.060 / 0.072 ms for one committed scalar, 1.420 / 1.523 ms for a 16 KiB paste and 0.101 / 0.118 ms for Ctrl-R with 10,000 entries. Filename completion over 10,000 files took 1.417 / 1.449 ms versus Bash at 1.597 / 1.620 ms. This end-to-end completion time exceeds the two-thirds target. A separate M1 run measured 3.61 ms from exec to the clean first prompt, versus 3.68 ms for #54 and 9.57 ms for GNU Bash. [Native Linux run](https://github.com/sanohiro/tonari-shell/actions/runs/46140024935) · [Startup harness](../tools/bench_startup.py)

At revision `06c2e21`, the stripped macOS arm64 executable grew from 1,913,968 to 2,030,160 bytes and imported only libSystem. The stripped Linux x86-64 static PIE grew from 2,529,112 to 2,674,168 bytes and had no shared-library dependency. The change includes the grapheme segmenter and its Unicode data as well as the shell and parser corrections. Linux peak sampled RSS while holding a 16 MiB variable was 20,056 KiB in Tonari and 21,896 KiB in Bash. The 800-alias Linux benchmark took 40.639 / 1.191 / 1.597 ms; it remains above two thirds of Bash time. [Executable and memory measurements](https://github.com/sanohiro/tonari-shell/actions/runs/46140024935)

Fourteen parser and expansion fixtures measured on the M1 all finished within two thirds of GNU Bash wall time. For 800 literal POSIX alias definitions the previous build, current build and Bash took 17.881 / 5.104 / 10.534 ms. A 400-arm case statement took 34.185 / 5.368 / 11.055 ms. The UTF-8 character-count fixture checks its 100-character result before reporting the time. [Language benchmark](../tests/review_language.py)

A function called with a command-prefix assignment can declare the same name local, unset it and reassign it. The reassigned value must reach a child and the original global must survive the call. On M1, 8,000 calls through the corrected scope path took 17.149 ms, compared with 16.472 ms before the correction and 57.242 ms in Bash. Ordinary local unset took 11.883 ms versus 12.323 and 45.753 ms. [Execution and scope witnesses](../tests/review_runtime.py)

4,000 行の関数では、M1 のファイル起動は 14.19 ms、リダイレクトは 14.27 ms、共有パイプ経由は 65.28 ms でした。Bash は同順に 30.47、30.70、81.30 ms です。パイプ入力では子が次に読む文字を残す必要があり、この条件では 2/3 目標に届いていません。シェル操作・ジョブ制御を測る別の23ケースでは、M1 の Tonari は Bash より全件速く、21件が 2/3 以内でした。残る2件はリダイレクト付き PATH 探索（51.962 → 39.118 ms）と EXIT トラップ付きサブシェル（38.263 → 29.082 ms）です。

<a id="shell-scaling"></a>

## November 28 · Scaling of shell input, matching, arrays and history / 入力・照合・配列・履歴の計算量

Cells are **previous Tonari / current Tonari / Bash** in milliseconds. N is 1,000 and 2N is 2,000. The source rows measure the interval from an already-running shell starting the fixture until it exits. The pipe row includes process creation, writing the script to stdin and waiting for exit. The driver checks the output and status. Shells rotate order across two warmups and seven measurements. For a sample taking at least one second, the driver reports that observation and stops repeating it. `>12000` indicates a 12-second timeout. The binaries were built from `4148b46` and `ea746bb` on an Apple M1 with native GNU Bash 5.3.20, and on an AMD EPYC 7763 running Ubuntu 24.04 with Bash 5.2.21. [Native Linux measurements](https://github.com/sanohiro/tonari-shell/actions/runs/46125786404) · [Executable fixtures](../tools/ci/shell-scaling.py)

N は入力の行数・文字数・要素数。表は旧 Tonari・今回の Tonari・同じ実機の Bash の順で、単位は ms。宣言は N 要素の配列を準備して同じ要素を200回更新し、自己連結は 4N 回実行する。計測には準備処理も含む。通常は7回の中央値を使い、1秒以上かかった試行は単回の値、12秒を超えた試行は打ち切りとして示した。

| Workload | M1, N | M1, 2N | Linux x86-64, N | Linux x86-64, 2N |
|---|---:|---:|---:|---:|
| array literal | 32.985 / 0.628 / 1.363 | 126.358 / 0.747 / 1.925 | 52.016 / 0.487 / 1.255 | 208.046 / 0.836 / 2.389 |
| subshell | 72.978 / 1.551 / 2.669 | 281.843 / 1.874 / 3.689 | 113.707 / 1.367 / 2.333 | 508.344 / 2.342 / 4.120 |
| substitution | 22.145 / 0.915 / 3.019 | 85.108 / 1.332 / 4.350 | 38.220 / 1.065 / 2.758 | 147.501 / 2.002 / 4.798 |
| subshell with inner closers | 99.154 / 2.022 / 3.033 | 380.070 / 2.776 / 4.470 | 169.281 / 2.269 / 3.074 | 726.208 / 4.018 / 5.344 |
| subshell from pipe | 102.809 / 7.881 / 13.649 | 386.672 / 11.361 / 17.427 | 174.772 / 6.574 / 8.090 | 736.193 / 12.166 / 14.492 |
| UTF-8 array | 48.939 / 0.635 / 1.563 | 187.715 / 0.851 / 2.229 | 66.399 / 0.573 / 1.415 | 267.545 / 0.919 / 2.777 |
| continued word | 5.976 / 0.493 / 0.688 | 21.360 / 0.592 / 0.805 | 9.987 / 0.226 / 0.289 | 38.300 / 0.295 / 0.363 |
| double quote | 1.572 / 0.486 / 0.699 | 4.338 / 0.519 / 0.741 | 1.338 / 0.199 / 0.303 | 3.992 / 0.239 / 0.366 |
| arithmetic | 1.939 / 0.561 / 0.716 | 5.505 / 0.643 / 0.876 | 1.606 / 0.279 / 0.346 | 5.110 / 0.372 / 0.475 |
| braces | 2.249 / 1.040 / 6.821 | 6.925 / 2.313 / 24.019 | 2.410 / 1.124 / 5.558 | 8.295 / 3.259 / 21.117 |
| braces with a close | 1.484 / 0.869 / 4.334 | 3.998 / 1.826 / 14.361 | 1.493 / 0.849 / 3.681 | 4.754 / 2.286 / 13.572 |
| repeated extglob miss | 125.842 / 0.531 / 2811.152 | 488.305 / 0.516 / >12000 | 110.152 / 0.232 / 3034.917 | 483.909 / 0.217 / >12000 |
| extglob alternatives hit | 2.781 / 1.426 / 16.872 | 1.426 / 0.576 / 38.494 | 0.520 / 0.204 / 8.698 | 0.909 / 0.244 / 33.166 |
| extglob suffix | 118.529 / 0.447 / 2814.311 | 492.786 / 0.481 / >12000 | 107.381 / 0.214 / 3077.108 | 482.463 / 0.251 / >12000 |
| extglob trim | 118.592 / 0.456 / 2593.339 | 569.837 / 0.487 / >12000 | 113.470 / 0.213 / 3067.135 | 484.608 / 0.249 / >12000 |
| star replace | 0.712 / 0.442 / 0.655 | 2.196 / 0.768 / 1.128 | 0.497 / 0.174 / 0.319 | 1.172 / 0.197 / 0.382 |
| folded star | 35.943 / 0.434 / 0.635 | 155.892 / 0.523 / 0.820 | 30.418 / 0.187 / 0.348 | 120.279 / 0.244 / 0.437 |
| class star | 6.296 / 0.451 / 0.693 | 25.826 / 0.538 / 0.772 | 16.750 / 0.183 / 0.327 | 65.960 / 0.243 / 0.411 |
| class prefix trim | 11.207 / 0.469 / 22.025 | 46.183 / 0.588 / 92.229 | 22.202 / 0.227 / 25.398 | 87.682 / 0.311 / 100.065 |
| class suffix trim | 11.273 / 0.469 / 22.466 | 45.743 / 0.562 / 88.285 | 22.373 / 0.239 / 25.400 | 87.549 / 0.295 / 100.234 |
| class suffix replace | 11.150 / 0.496 / 0.722 | 45.829 / 0.544 / 0.839 | 22.599 / 0.216 / 0.366 | 89.127 / 0.289 / 0.464 |
| UTF-8 repeat | 0.599 / 0.464 / 5.742 | 0.781 / 0.548 / 20.188 | 0.316 / 0.224 / 3.648 | 0.481 / 0.314 / 12.495 |
| UTF-8 class trim | 0.485 / 0.480 / 0.853 | 0.550 / 0.550 / 0.952 | 0.271 / 0.234 / 0.653 | 0.386 / 0.324 / 0.874 |
| negated extglob | 5.711 / 0.475 / >12000 | 34.571 / 0.928 / >12000 | 7.026 / 0.166 / >12000 | 29.079 / 0.201 / >12000 |
| negation with match | 5.529 / 0.481 / 0.689 | 32.690 / 0.862 / 1.105 | 7.124 / 0.206 / 0.287 | 29.933 / 0.247 / 0.331 |
| indexed declaration | 3.781 / 0.556 / 1.359 | 8.203 / 0.663 / 1.830 | 8.503 / 0.366 / 1.283 | 17.096 / 0.538 / 1.765 |
| assoc declaration | 8.536 / 1.174 / 2.936 | 17.578 / 1.729 / 4.400 | 19.254 / 1.334 / 3.164 | 40.386 / 2.381 / 5.517 |
| mapfile origin | 11.401 / 2.411 / 4.862 | 39.314 / 4.314 / 8.892 | 25.245 / 2.910 / 5.700 | 93.887 / 5.654 / 11.129 |
| history erasedups | 4.437 / 2.927 / 7.876 | 7.083 / 4.036 / 15.264 | 5.254 / 1.931 / 6.088 | 11.240 / 2.926 / 14.845 |
| indexed self append | 3.438 / 1.825 / 71.264 | 6.936 / 3.217 / 262.299 | 4.414 / 1.876 / 42.834 | 9.276 / 3.619 / 142.112 |
| assoc self append | 3.690 / 1.814 / 71.290 | 7.233 / 3.170 / 260.228 | 4.390 / 1.970 / 42.301 | 9.265 / 3.789 / 141.378 |

The negative extglob miss requires a final `y`. Bash and the previous release can accept the subject without it. The small differential test records that difference. A timeout above has no observed result within the time limit. The adjacent positive control exercises the same negative groups with the literal present. [Compatibility rationale](compatibility.md)

The original 4,000-line array also ran as a named script and as a command string. Including launch and exit, M1 measured 522.287 / 4.735 / 12.096 ms as a file and 524.212 / 4.735 / 11.783 ms through `-c`. A ready shell executing `echo ok` and exiting measured 0.402 / 0.394 / 0.624 ms. In the streamed subshell fixture the parent's input remains available to commands such as `read` at their original position.

A follow-up compared the first working M1 implementation, the final build and GNU Bash on identical inputs. A sourced subshell with 2,000 nested arithmetic expansions took 390.208 / 3.260 / 4.625 ms. Early rejection of an unfinished escape after a wildcard took 49.746 / 0.453 / 0.818 ms for two substitutions and trims on 300 backslashes. Both ordinary and case-insensitive matching preserve the subject. The shell tests also check that an escaped literal backslash still matches. [Regression tests](../tests/shell.py)

4,000行の配列はファイルとして起動する場合と `-c` の両方で出力を照合した。パイプ入力では、サブシェル内に2,000個の内側の括弧があっても、子コマンドが使う入力位置を維持したまま全体の再解析を省ける。

The isolated PTY test imports 10,000 entries with `HISTCONTROL=erasedups`, submits a duplicate from the middle, then presses Up and verifies the recalled text. Times run from the key to the visible response. Each cell gives the median for previous Tonari / current Tonari / Bash across 15 trials after three warmups. [PTY driver](../tools/ci/scaling-history.py)

| PTY action | M1 (ms) | Linux x86-64 (ms) |
|---|---:|---:|
| Enter to prompt | 0.043 / 0.049 / 0.115 | 0.056 / 0.054 / 0.164 |
| Up to recalled command | 0.053 / 0.036 / 0.023 | 0.154 / 0.102 / 0.057 |

At 2N the cases above two-thirds of Bash time were continued word (0.74×), double quote (0.70×), arithmetic (0.73×), star replace (0.68×), class star (0.70×), negation with match (0.78×) on M1 and subshell with inner closers (0.75×), subshell from pipe (0.84×), continued word (0.81×), arithmetic (0.78×), negation with match (0.75×) on Linux. A sub-millisecond result includes shell dispatch and process exit. The history index skips searches for previously unseen commands. An exact duplicate in the middle still requires moving part of the live window. Compound or side-effecting subscripts still require ordinary evaluation. The timing data cover the listed pattern shapes and input sizes. [Implementation notes and controls](engineering-notes.md)

The native arm64 release measured 1,880,896 → 1,913,968 bytes and uses libSystem. The stripped Linux x86-64 static PIE measured 2,505,560 → 2,529,112 bytes. No crate or shared-library dependency was added.

履歴は既出コマンドを実際に Enter で確定した後、↑で同じ内容を呼び戻すまで確認した。履歴の途中にある重複行を消す際には、後続要素の移動が残る。パターンは終端が必要なケース、失敗するケース、UTF-8 の文字幅が異なるケースを個別に比較した。

<a id="round-eight-array-evaluation"></a>

## November 28 · Array growth, completion and shell evaluation / 配列追記・補完・シェル評価

Cells give the median in milliseconds for **previous Tonari / current Tonari / Bash**. Both Tonari builds used the same release settings. The previous revision was `ff7e9b4` and the measured Rust source was `eda9f82`. Each script had five warmups and 15 interleaved measurements, from an already-running shell through exit, with output and status verified. The source-return row ends when the caller resumes. Hosts were an Apple M1 on macOS 27.2.1 with native GNU Bash 5.3.20, and an Intel Xeon 6975P-C on Ubuntu 24.04 (ext4) with distribution Bash 5.2.21. [Native Linux run](https://github.com/sanohiro/tonari-shell/actions/runs/46121795574) · [Reproduction driver](../tools/ci/array-evaluation.sh)

各欄は旧 Tonari・今回の Tonari・同一実機の Bash の順で、単位は ms。配列サイズと格納値、補完候補、終了値などを照合してから比較した。`here-N` の N は行の内容のバイト数で、実際の入力は末尾改行を含む N+1 バイト。`group-echo` の出力先は /dev/null。対話入力の表では中央値と p95 を併記した。

| Workload | Apple M1 (ms) | Linux x86-64 (ms) |
|---|---:|---:|
| `append-assoc-500` | 5.305 / 0.855 / 1.858 | 14.653 / 0.578 / 1.077 |
| `append-assoc-2000` | 76.408 / 1.920 / 5.043 | 229.500 / 1.963 / 3.870 |
| `append-assoc-5000` | 482.108 / 4.029 / 11.195 | 1598.309 / 4.527 / 9.423 |
| `append-indexed-500` | 2.995 / 0.975 / 1.962 | 7.191 / 0.512 / 1.094 |
| `append-indexed-2000` | 36.077 / 2.128 / 5.249 | 109.641 / 1.727 / 3.951 |
| `append-indexed-5000` | 224.048 / 4.561 / 11.548 | 684.487 / 4.064 / 9.654 |
| `declare-append-assoc` | 84.350 / 2.518 / 11.071 | 230.889 / 2.285 / 7.555 |
| `declare-append-indexed` | 36.847 / 2.577 / 10.214 | 110.159 / 2.053 / 7.506 |
| `physical-cd` | 18.534 / 6.740 / 17.060 | 1.670 / 1.680 / 4.275 |
| `compgen-words` | 41.557 / 0.815 / 48.783 | 7.264 / 0.229 / 12.681 |
| `compgen-variables` | 41.343 / 0.760 / 49.088 | 7.472 / 0.211 / 12.803 |
| `compgen-commands` | 28.804 / 1.617 / 1633.730 | 22.180 / 1.357 / 19.469 |
| `compgen-files` | 17.499 / 2.983 / 64.580 | 3.669 / 0.690 / 5.960 |
| `mapfile-here-256` | 1.148 / 1.195 / 19.173 | 0.646 / 0.645 / 9.816 |
| `read-here-256` | 1.177 / 1.153 / 19.028 | 0.656 / 0.667 / 10.379 |
| `mapfile-here-512` | 37.939 / 1.135 / 33.079 | 0.651 / 0.653 / 18.147 |
| `read-here-512` | 1.431 / 1.149 / 34.072 | 0.674 / 0.690 / 19.188 |
| `mapfile-here-4096` | 48.440 / 1.270 / 258.819 | 3.242 / 0.767 / 136.711 |
| `read-here-4096` | 1.591 / 1.442 / 278.735 | 1.078 / 0.838 / 143.175 |
| `mapfile-here-16384` | 42.550 / 1.906 / 1002.627 | 3.821 / 1.099 / 539.407 |
| `read-here-16384` | 4.273 / 1.934 / 1041.761 | 1.591 / 1.333 / 569.154 |
| `mapfile-here-65536` | 45.618 / 43.123 / 138.037 | 5.765 / 5.874 / 61.240 |
| `read-here-65536` | 49.548 / 47.843 / 272.936 | 6.210 / 6.352 / 150.581 |
| `test-empty` | 2.968 / 0.862 / 211.782 | 3.286 / 0.578 / 217.246 |
| `test-less` | 2.829 / 0.795 / 202.784 | 3.310 / 0.598 / 217.169 |
| `test-hit` | 9.374 / 2.670 / 226.716 | 7.457 / 1.731 / 215.587 |
| `test-miss` | 8.862 / 0.853 / 208.421 | 7.486 / 0.625 / 217.721 |
| `test-case` | 8.938 / 2.483 / 955.050 | 7.545 / 1.781 / 398.658 |
| `group-status` | 28.646 / 0.474 / 35.101 | 6.032 / 0.119 / 10.819 |
| `group-echo` | 31.661 / 1.288 / 39.646 | 6.570 / 0.274 / 11.322 |
| `group-assign` | 29.827 / 0.467 / 37.315 | 6.211 / 0.121 / 10.764 |
| `group-cwd` | 32.334 / 31.505 / 37.468 | 6.946 / 6.881 / 11.266 |
| `quote-spaces` | 13.609 / 3.507 / 67.151 | 11.939 / 2.502 / 49.647 |
| `quote-ticks` | 41.197 / 10.977 / 179.282 | 251.396 / 12.056 / 94.429 |
| `quote-escapes` | 40.116 / 1.901 / 58.396 | 430.753 / 0.985 / 49.549 |
| `quote-assignment` | 15.229 / 5.688 / 67.774 | 12.784 / 3.279 / 51.126 |
| `case-upper` | 8.087 / 1.926 / 41.965 | 3.088 / 1.301 / 41.627 |
| `case-lower` | 6.542 / 1.958 / 44.522 | 2.980 / 2.118 / 41.642 |
| `case-toggle` | 7.643 / 2.338 / 45.212 | 3.505 / 2.227 / 36.566 |
| `test-regex` | 2.395 / 1.493 / 22.317 | 1.271 / 1.000 / 17.537 |
| `case-varied` | 14.135 / 14.042 / 52.149 | 3.295 / 3.288 / 35.995 |
| `control-shift` | 1.579 / 1.597 / 7.173 | 1.565 / 1.561 / 5.407 |
| `control-stat` | 14.072 / 14.082 / 19.725 | 2.320 / 2.338 / 5.794 |
| `control-pipe` | 0.617 / 0.612 / 35.626 | 0.262 / 0.263 / 10.765 |
| `control-glob` | 7.881 / 7.776 / 537.743 | 2.443 / 2.434 / 3.496 |
| `while-arithmetic` | 0.663 / 0.645 / 2.750 | 0.421 / 0.424 / 1.758 |
| `source-functions-mixed` (return) | 1.048 / 1.059 / 2.124 | 1.424 / 1.441 / 2.153 |
| _filedir, source and first filename completion | 4.514 / 3.751 / 7.333 | 3.524 / 3.301 / 4.574 |
| _filedir, filename completion after source | 79.345 / 41.308 / 131.605 | 22.225 / 12.048 / 38.776 |
| _filedir, directory completion after source | 75.963 / 40.932 / 130.502 | 20.574 / 11.422 / 37.305 |

**Interactive latency.** Each cell gives previous Tonari · current Tonari · Bash in milliseconds, each as median/p95. The paste fixture contains 16 KiB and waits for the final marker on the terminal.

| PTY action | Apple M1 | Linux x86-64 |
|---|---:|---:|
| commit (scalars: 1) | 0.038/0.052 · 0.041/0.072 · 0.053/0.398 | 0.059/0.087 · 0.061/0.094 · 0.084/0.088 |
| commit (scalars: 17) | 0.067/0.098 · 0.067/0.098 · 0.140/0.149 | 0.074/0.085 · 0.074/0.084 · 0.125/0.140 |
| commit (scalars: 257) | 0.438/1.900 · 0.442/0.458 · 1.309/2.798 | 0.285/0.316 · 0.288/0.314 · 0.936/0.965 |
| paste 16384 B + marker | 2.427/10.826 · 2.398/2.466 · 17.566/19.296 | 1.374/1.497 · 1.370/1.496 · 17.147/17.577 |

With the distributed bash-completion script loaded on M1, an actual Tab completed `r8-` to `r8-target` in **2.110 / 1.095 / 3.245 ms**. The PTY driver then executed the line and checked the argument on disk. The [interactive driver](../tools/ci/array-completion.py) also runs on [native Linux](https://github.com/sanohiro/tonari-shell/actions/runs/46122172237). The `_filedir` rows above include the first use with sourcing, then 50 file or directory completions after sourcing. The actual M1 login prompt appeared in **5.359 / 5.337 / 11.596 ms** across 61 interleaved trials.

The final Apple arm64 executable stayed at 1,880,896 bytes and links to libSystem. The stripped Linux x86-64 static PIE measured **2,499,832 → 2,505,560 bytes**. No dependencies were added. A separate M1 comparison against Apple's bundled Bash 3.2.57 measured physical cd at **16.117 / 5.705 / 14.829 ms** and 50 word completions at **32.771 / 0.693 / 35.158 ms**. These comparisons use the same script for all three binaries.

**Limits and controls.** Of the 46 ready-shell scripts, medians above two-thirds of Bash time were group-cwd (0.84×), control-stat (0.71×) on M1 and control-glob (0.70×) on Linux. Loading 400 functions on Linux reached 66.9% of Bash time. Loading bash-completion and producing its first filename candidates reached 72.2% on Linux, compared with 31.1% for 50 completions in a running shell. A native C loop performing the same 4,000 file checks on M1 took 13.00 ms. Groups that change the current directory still execute in a child. On M1, 50 foreground echo groups writing to a pipe measured 29.910 / 28.407 / 37.887 ms. The child isolates a possible SIGPIPE from the parent. A 65,535-byte line plus newline fit exactly in the 64 KiB memory limit (46.617 / 3.022 / 3973.398 ms for 200 here-strings). A 65,536-byte line plus newline crossed that boundary. Pure 50,000-iteration for and while controls measured 5.639 / 5.623 / 64.325 ms and 5.450 / 5.286 / 47.220 ms, respectively.

An initial quote-escaping prototype that searched for each single quote took 60.10 ms on dense input. Counting the required output bytes and copying sequentially reduced that workload to 11.34 ms in the interleaved prototype comparison. Diverse Unicode text and repeated characters are both represented above. The existing M1 source profile attributes much of function parsing to object allocation and destruction. This change leaves the AST representation in place. The existing bracketed paste reader bounds read-ahead so a subsequent command can consume its own terminal input. [Engineering notes](engineering-notes.md)

M1 では、配布版 bash-completion を読み込んだ状態で Tab から候補の描画までを測り、Enter 後に実際に渡された引数も確認した。前景グループは、カレントディレクトリを変更する場合やパイプに書き込む場合に子を起動する。64 KiB 境界の前後、異なる文字を含む UTF-8、ファイル検査の C 対照を使い、どの部分にシェルの処理時間が残るかを記録した。

<a id="round-seven-paths"></a>

## November 28 · Command substitution, expansion and interactive history / コマンド置換・展開・対話履歴

Cells show **previous Tonari / current Tonari / Bash** in milliseconds. Revisions were `fc6b21e` and `800e8fe`. Each script ran five warmups and 15 interleaved measured trials in an already-running shell, through exit, with output and status checked. The hosts were an Apple M1 on macOS 27.2.1 (arm64 GNU Bash 5.3.20) and an Intel Xeon 6975P-C running Ubuntu 24.04 on ext4 (x86-64 distribution Bash 5.2.21). The first eight workloads each execute 50 substitutions. [Native Linux timings and build](https://github.com/sanohiro/tonari-shell/actions/runs/46115555563) · [Reproduction driver](../tools/ci/shell-paths.sh)

各欄は旧Tonari・今回のTonari・Bashの中央値（ms）。起動後に同一のスクリプトを実行し、終了までを測った。末尾に、関数を読み込んで呼び出し元へ戻るまでの時間と、履歴10万件での入力・ページ送りの時間を別に掲載した。

| Audit | Workload | Apple M1 (ms) | Linux x86-64 (ms) |
|---|---|---:|---:|
| R7-1 | Logical pwd | 30.604 / 0.513 / 38.104 | 6.678 / 0.157 / 11.983 |
| R7-1 | Physical pwd | 31.352 / 0.681 / 38.232 | 6.757 / 0.173 / 12.296 |
| R7-1 | Command lookup | 30.974 / 0.541 / 37.874 | 6.731 / 0.170 / 12.109 |
| R7-1 | Command type | 31.480 / 0.794 / 39.901 | 6.912 / 0.218 / 12.274 |
| R7-2 | Local then echo | 33.073 / 0.561 / 38.902 | 7.690 / 0.187 / 12.753 |
| R7-2 | Local with positional arithmetic | 32.641 / 0.575 / 38.226 | 7.785 / 0.212 / 12.818 |
| R7-2 | Helper with binary test | 33.417 / 0.582 / 38.163 | 7.742 / 0.199 / 12.972 |
| R7-2 | Helper with conditional glob | 30.865 / 0.565 / 37.535 | 7.197 / 0.186 / 12.749 |
| R7-3 | Case-insensitive filenames | 6.623 / 6.232 / 1023.625 | 2.724 / 2.372 / 3.251 |
| R7-3 | Case-sensitive prefix control | 6.189 / 6.262 / 1035.006 | 2.281 / 2.317 / 2.836 |
| R7-4 | Load 200 functions | 0.690 / 0.675 / 1.120 | 0.401 / 0.408 / 0.611 |
| R7-4 | Load 400 mixed functions | 1.482 / 1.430 / 2.807 | 1.511 / 1.494 / 2.267 |
| R7-4 | Load 400 functions with case arms | 1.138 / 1.097 / 2.095 | 1.191 / 1.134 / 1.702 |
| R7-5 | Complete executable names | 15.560 / 15.443 / 1459.263 | 17.876 / 17.592 / 77.249 |
| R7-6 | Trim a 64 KiB scalar | 3.009 / 2.217 / 148.936 | 2.391 / 1.691 / 81.605 |
| R7-6 | Replace repeated literal, hits | 3.832 / 2.920 / 711.643 | 12.017 / 11.316 / 214.004 |
| R7-6 | Replace literal, no match | 7.394 / 4.745 / 137.605 | 6.181 / 2.713 / 93.787 |
| R7-7 | Slice after a UTF-8 character | 22.428 / 2.490 / 104.355 | 12.303 / 1.443 / 240.652 |
| R7-8 | Join 500 dense elements | 5.551 / 1.722 / 21.351 | 22.462 / 9.245 / 21.554 |
| R7-8 | Join 500 sparse elements | 6.177 / 2.232 / 21.967 | 23.100 / 9.813 / 21.462 |
| R7-8 | Join 500 associative elements | 7.633 / 3.822 / 23.322 | 27.070 / 10.838 / 22.486 |
| R7-8 | Expand 500 indexed keys | 4.660 / 4.622 / 99.511 | 17.718 / 17.105 / 108.737 |
| R7-10 | Case-insensitive case pattern | 6.013 / 3.785 / 9.234 | 7.442 / 4.927 / 7.681 |
| R7-10 | Case-insensitive conditional pattern | 5.719 / 3.480 / 8.590 | 7.058 / 4.334 / 7.001 |
| R7-11 | Print one scalar declaration | 7.329 / 6.950 / 16.662 | 2.999 / 3.009 / 8.681 |
| R7-12 | Read 10,000 delimited records | 24.874 / 24.470 / 74.369 | 20.222 / 19.853 / 40.149 |
| R7-13 | Run DEBUG trap | 3.054 / 2.847 / 18.776 | 3.434 / 3.266 / 13.907 |
| R7-14 | Expand working-directory prompt | 5.496 / 4.968 / 451.323 | 4.645 / 3.652 / 8.477 |
| R7-15 | Zero-padded decimal | 6.288 / 5.300 / 28.522 | 7.386 / 5.233 / 20.181 |
| R7-15 | Zero-padded hexadecimal | 5.868 / 4.978 / 25.777 | 7.871 / 5.718 / 20.331 |
| C | Source a tiny file | 3.068 / 3.051 / 4.029 | 0.462 / 0.458 / 0.966 |
| C | Output to /dev/null | 23.841 / 24.822 / 33.551 | 2.958 / 2.948 / 7.564 |
| C | Complete filenames | 10.334 / 9.486 / 1434.520 | 7.479 / 6.359 / 8.564 |
| C | Observe process substitution and wait | 31.556 / 31.356 / 38.408 | 6.480 / 6.572 / 12.116 |
| C | Expand names by prefix | 13.518 / 14.025 / 213.656 | 23.823 / 23.874 / 282.078 |
| R7-4 | 200 functions, through return | 0.328 / 0.305 / 0.553 | 0.346 / 0.348 / 0.533 |
| R7-4 | 400 mixed functions, through return | 1.064 / 1.036 / 2.181 | 1.427 / 1.421 / 2.141 |
| R7-4 | 400 functions with case arms, through return | 0.798 / 0.777 / 1.661 | 1.113 / 1.071 / 1.597 |

The history table gives **before → after** timings as median/p95 in milliseconds. Each PTY run uses 100,000 records. The first three rows time Down through a page of duplicate candidates. The following rows time typing while a search is active. Bash has no equivalent history picker.

履歴は変更前 → 変更後、それぞれ中央値/p95（ms）。コマンドが同じでも時刻やディレクトリが異なる記録と、2種類のコマンドが交互に現れる記録を含む。

| R7-9 · History operation | Apple M1 | Linux x86-64 |
|---|---:|---:|
| Identical records | 0.707/0.855 → 0.696/1.044 | 0.933/1.206 → 0.936/0.988 |
| Same command, changing metadata | 6.053/6.382 → 5.103/5.760 | 1.730/1.758 → 1.428/1.471 |
| Alternating commands, changing metadata | 8.683/9.468 → 4.919/5.498 | 5.378/5.547 → 1.806/1.886 |
| Old search, query echo | 0.039/0.139 → 0.035/0.108 | 0.043/0.045 → 0.044/0.064 |
| Old search, selected row visible | 0.630/2.614 → 0.625/1.561 | 0.137/0.141 → 0.140/0.165 |
| Typeahead, query echo | 0.061/0.190 → 0.057/0.104 | 0.081/0.104 → 0.083/0.108 |

The C controls below time the corresponding file operations on the same host. The filename-completion control counts prefix matches. Shells also produce the candidate list. The glob controls count matching names before sorting or materializing shell arguments. These are elapsed times for a different implementation and do not measure the fraction spent in the kernel.

C対照は同じファイルを同じ回数処理した中央値（ms）。補完のC対照は候補数を数え、シェルは候補を出力する。この差引きからカーネル時間の比率は求められない。

| Direct C workload | Apple M1 | Linux x86-64 |
|---|---:|---:|
| Source, file operations | 2.759 | 0.307 |
| Open/write/close /dev/null | 21.382 | 1.693 |
| Enumerate completion candidates | 7.909 | 2.770 |
| Match filename prefix | 6.044 | 2.125 |
| Match folded filename prefix | 6.140 | 2.159 |

**Release and input.** On M1 the executable grew from 1,847,824 to 1,880,896 bytes. Its only dynamic dependency is libSystem. The stripped x86-64 Linux static PIE grew from 2,462,776 to 2,499,832 bytes. No new crates were required. In a separate 31-trial M1 PTY comparison with 5,000 history entries, one-character input took 0.045/0.108 ms (median/p95). A 16 KiB paste took 2.326/2.511 ms in Tonari and 17.626/18.471 ms in GNU Bash.

**Executable completion on macOS.** System Apple Bash 3.2.57 and the arm64 GNU Bash 5.3.20 build gave substantially different absolute filename and command-completion times on the same host. In a second interleaved run against Apple Bash, Tonari / Apple Bash was 6.501 / 7.041 ms for the folded filename prefix, 15.553 / 20.636 ms for command names, and 9.569 / 32.153 ms for filenames. A separate permissions-only loop of 1,320 stat and eligible access checks on M1 took 12.318 ms. Cached command names still receive a live permission check. On Linux, the filename-counting C control omits sorting and emitting candidates. A follow-up trial removed a second stdout buffer and applied the existing byte-key sort to lists of 512 or more names. In the 35-trial M1 comparison against the first implementation, filename completion fell from 10.107 to 9.442 ms.

**Function source and traps.** The mixed 400-function source has no case arms. The isolated M1 single-pattern AST trial measured 0.709 → 0.718 ms through return on the separate case-heavy fixture. The previous `Command::Call` trial measured 1.593 → 1.596 ms. The release retains the smaller cached conditional representation and preallocates case arm vectors. DEBUG, ERR and RETURN share trap dispatch. It reuses the option-sensitive parse cache for eligible single-line trap bodies. EUID is read live. Process substitution retains the child observed by `wait`. The GNU references and Tonari return 7 in the status fixture, while Apple Bash 3.2.57 returns 127.

M1 script medians exceeded two thirds of Bash time for `null-builtin-out`, `r7-control-source`, `r7-control-process`.
Linux x86-64 script medians exceeded two thirds of Bash time for `runtime-glob-nocase`, `runtime-glob-prefix`, `core-parse-functions`, `r7-control-files`.

Both native releases ran all 399 shell tests (396 passed, three skipped on each). The M1 build passed 72 Rust tests and matched GNU Bash 5.3.20 on all 198 source-derived witnesses. An additional differential run matched 819 lines of output, stderr and exit status for substring boundaries, literal replacement, numeric formats and trap changes. The separate Linux replay also measured the preceding 33 script workloads. [Linux full shell tests and preceding workloads](https://github.com/sanohiro/tonari-shell/actions/runs/46115573032)

On the Linux case-heavy source through return, Tonari used 1.071 ms and Bash 1.597 ms. This sits on the two-thirds boundary across native runs.

2/3目標の判定は同じ機種のGNU Bashとの中央値で行った。macOS付属のApple Bashでは、同じファイル名展開と補完でも絶対時間が大きく異なる。ファイル名補完のC対照は候補を数えるところまでなので、Linuxで残る差にはソート・文字列化・出力も含まれる。単一パターン専用の構文木はM1の再試験で速くならず、case節の初期容量と条件式の配置を見直した。履歴の応答、OS別バイナリサイズ、プロセス置換の終了値をあわせて確認した。

<a id="round-six-runtime"></a>

## November 28 · Expansion, function loading and history paging / 展開・関数読み込み・履歴のページ送り

Each cell below shows **previous Tonari / current Tonari / Bash**, in milliseconds. Both native hosts built the release at `068e1f0` and the baseline at `207db28`. The driver ran 15 interleaved trials per workload and checked stdout, stderr and status on every trial. M1 ran macOS 27.2.1 with arm64 GNU Bash 5.3.20. Ubuntu 24.04 x86-64 ran on Intel(R) Xeon(R) 6975P-C with distribution Bash 5.2.21. The two current-shell substitutions used Bash 5.3 on Linux because that syntax was introduced in 5.3. Script timings start in an already-running shell and include exit. The two “through return” rows end when `source` hands control back to its caller. [Native Linux run and timing reports](https://github.com/sanohiro/tonari-shell/actions/runs/46091909996) · [Reproduction driver](../tools/ci/runtime-review.sh)

各欄は旧Tonari・今回のTonari・Bashの中央値（ms）。ファイル名展開は毎回実際のディレクトリを読み、関数の読み込みでは呼び出し元に戻るまでとプロセス終了までを別々に計測した。OSと参照Bashが異なるため、比率は各マシン内で比較する。

| Audit | Workload | Apple M1 (ms) | Linux x86-64 (ms) |
|---|---|---:|---:|
| R6-1 | Current-shell `echo`, 200 | 27.510 / 0.613 / 30.333 | 2.035 / 0.304 / 2.258 |
|  | Current-shell `printf`, 128 | 17.698 / 0.539 / 19.950 | 1.308 / 0.217 / 1.552 |
| R6-2 | Comma product, 100 words | 3.562 / 0.482 / 2.673 | 6.540 / 0.425 / 1.878 |
|  | Three ranges, 100 words | 3.307 / 0.475 / 2.576 | 5.814 / 0.425 / 1.830 |
|  | Nested brace alternatives | 1.003 / 0.419 / 1.518 | 0.968 / 0.157 / 0.843 |
| R6-3 | `GLOBIGNORE`, bracket + star | 2.920 / 2.654 / 335.477 | 1.875 / 1.702 / 2.632 |
|  | Literal filename prefix | 6.016 / 5.908 / 993.507 | 2.473 / 2.302 / 2.849 |
|  | Case-insensitive filenames | 6.266 / 6.309 / 995.968 | 2.740 / 2.758 / 3.241 |
|  | Extended filename pattern | 7.245 / 6.679 / 998.270 | 3.591 / 3.102 / 4.749 |
| R6-4 | Four regular expressions | 4.826 / 4.912 / 30.252 | 5.176 / 5.126 / 32.715 |
|  | Five regular expressions | 20.865 / 4.945 / 30.448 | 19.844 / 5.171 / 32.549 |
|  | Twenty regular expressions | 21.468 / 5.086 / 31.034 | 30.371 / 5.415 / 33.166 |
| R6-5 | `${s^^[aeiou]}` | 9.500 / 3.745 / 12.545 | 8.363 / 3.554 / 11.527 |
| R6-6 | Character count, 64 KiB ASCII | 0.694 / 0.457 / 1.307 | 0.494 / 0.207 / 0.632 |
|  | Character count, 64 KiB + UTF-8 | 0.717 / 0.476 / 11.375 | 0.498 / 0.227 / 11.368 |
| R6-7 | Source 200 functions, through exit | 0.640 / 0.598 / 0.995 | 0.485 / 0.394 / 0.622 |
|  | Source 400 functions, through exit | 1.569 / 1.306 / 2.498 | 1.970 / 1.512 / 2.265 |
| R6-8 | Scalar self-append, 10,000 | 4.077 / 1.456 / 381.711 | 4.318 / 1.700 / 126.166 |
| R6-8/9 | Arithmetic assignment, 10,000 | 5.289 / 1.578 / 15.779 | 5.521 / 1.721 / 15.033 |
| R6-9 | Compound arithmetic command | 7.643 / 3.653 / 33.925 | 9.110 / 4.233 / 32.341 |
| R6-10 | Eight literal loop words | 2.576 / 1.999 / 15.725 | 3.230 / 2.588 / 15.105 |
| R6-11 | Read scalar through nameref | 6.221 / 1.942 / 12.929 | 6.897 / 2.204 / 12.127 |
|  | Write scalar through nameref | 4.140 / 1.612 / 11.240 | 4.267 / 2.207 / 10.465 |
| R6-12 | Unset indexed array element | 3.667 / 3.404 / 11.414 | 4.992 / 4.615 / 9.897 |
|  | Set and unset associative key | 5.458 / 4.471 / 13.440 | 6.258 / 5.438 / 11.363 |
| R6-14 | `hash -p` | 7.295 / 7.047 / 10.994 | 1.586 / 1.436 / 4.049 |
|  | `echo -ne` with two operands | 6.158 / 5.870 / 16.010 | 1.862 / 1.737 / 9.976 |
|  | Read a small file 500 times | 7.378 / 7.428 / 9.222 | 1.352 / 1.341 / 2.402 |
|  | Split 32 fields, two IFS characters | 4.057 / 1.989 / 17.556 | 3.522 / 1.853 / 12.571 |
|  | Split 32 fields, three IFS characters | 5.494 / 1.999 / 17.543 | 3.927 / 1.860 / 12.527 |
|  | Split 32 fields, five IFS characters | 6.565 / 3.144 / 17.628 | 4.770 / 3.255 / 12.832 |
|  | Split four short fields | 3.002 / 3.063 / 10.414 | 3.572 / 3.777 / 8.593 |
|  | Six alternating multi-statement evals | 6.126 / 3.582 / 22.330 | 6.179 / 3.818 / 19.365 |
| R6-7 | Source 200 functions, through return | 0.286 / 0.286 / 0.527 | 0.380 / 0.350 / 0.528 |
| R6-7 | Source 400 functions, through return | 1.078 / 0.995 / 2.032 | 1.519 / 1.446 / 2.157 |

The system Bash 3.2.57 and the separate Bash 5.3.20 build gave very different times for these APFS directory fixtures. A supplementary 15-run comparison used the system binary. The 5.3 column comes from the main comparison above.

| APFS workload | Tonari (ms) | Apple Bash 3.2 (ms) | GNU Bash 5.3 (ms) |
|---|---:|---:|---:|
| glob-ignore-simple-class | 2.762 | 4.380 | 335.477 |
| runtime-glob-prefix | 6.277 | 6.775 | 993.507 |
| runtime-glob-nocase | 6.658 | 7.037 | 995.968 |
| runtime-glob-ext | 7.117 | 10.071 | 998.270 |

**Interactive response.** The same PTY operation requests the 129th distinct match after 100,000 duplicates. The mixed fixture alternates the journal version, timestamp, PID, status and directory. Every sample checks the selected command. Each pair gives median/p95 in milliseconds. The arrow goes from the previous release to this release. Bash has no equivalent fragment picker.

| Operation | Apple M1, previous → current | Linux x86-64, previous → current |
|---|---:|---:|
| R6-13 · Down past identical records | 11.202/11.702 → 0.602/0.678 | 9.165/9.208 → 0.963/1.263 |
| R6-13 · Down past matching commands with different metadata | 13.222/13.704 → 5.254/5.473 | 9.638/9.704 → 1.755/1.797 |
| Echo a query during queued typing | 0.050/0.059 → 0.048/0.060 | 0.073/0.089 → 0.079/0.099 |
| Show an old Japanese match | 0.466/0.541 → 0.464/0.511 | 0.132/0.163 → 0.135/0.166 |

On M1, a one-character terminal commit took 0.043/0.049 ms (median/p95, Bash 0.054/0.059) and a 16 KiB bracketed paste plus a marker took 2.237/2.259 ms (Bash 16.887/17.079) across 21 sessions. With 61 warm starts, exec to first prompt took 2.717 / 2.621 / 7.324 ms. With real nvm loading an installed Node, first prompt took 166.583/173.755 / 167.609/172.066 / 216.589/226.530 ms across 15 trials. Switching installed Node versions took 105.845/107.487 / 106.406/107.376 / 129.824/138.928 ms. These full hook measurements include external processes.

**Two-thirds target.** On M1, reading a small file 500 times took 0.805× the Bash time. On Linux, three medians exceeded the target: sourcing 400 functions through exit (0.668×), a literal filename prefix (0.808×), and case-insensitive filename expansion (0.851×). Through source return, the 200/400-function ratios on Linux were 0.663× and 0.670×. The direct C read loop took 6.610 ms on M1 and 0.928 ms on Linux for the same 500 small-file reads, including the final EOF read. Counting matching names directly in C over the same 15 directory passes took 5.738 / 2.148 ms on M1 / Linux for the literal prefix and 5.879 / 2.171 ms for the folded prefix. The shell also materializes and sorts the matching arguments.

履歴は同一レコードの連続と、時刻やディレクトリが変わった重複を別々に確認した。測定はキー送信から候補表示まで。小さなファイルの読み込みではCの対照群にも最終のEOF確認を含めた。nvmの値にはNodeなどの外部プロセスの時間も含む。M1でBash比2/3を超えたのは小さなファイル500回の読み込み。Linuxでは400関数の読み込みが呼び出し元に戻るまでで0.670倍、通常のファイル名前方一致と大文字小文字を区別しない展開がそれぞれ0.808倍・0.851倍だった。

A follow-up trial (`434a8e6`) preallocated the function table. After an isolated comparison the release retained the runtime measured above. [Trial against the preceding optimized build](https://github.com/sanohiro/tonari-shell/actions/runs/46092818622)

The arm64 Mach-O grew from 1,814,752 to 1,847,824 bytes and links to libSystem. The stripped, static x86-64 Linux PIE grew from 2,429,976 to 2,462,776 bytes. [Engineering notes / 開発知見](engineering-notes.md)

<a id="expansion-command-review"></a>

## November 28 · Function parsing, shell expansion and command lookup / 関数の解析・展開・コマンド探索

Each cell gives **previous Tonari / current Tonari / GNU Bash** in milliseconds. The baseline is `a0dae14` and the runtime is `11cde87`. Apple M1 ran macOS 27.2.1 and GNU Bash 5.3.20. Native Ubuntu 24.04 x86-64 ran on Intel(R) Xeon(R) 6975P-C with Bash 5.2.21. The script driver ran 15 interleaved sessions per workload, started the clock after each ready marker and checked the result on every sample. The PATH was `/usr/bin:/bin`. These tables time the complete workload including setup, sourcing and shell exit. [Native Linux release, regression tests and timings](https://github.com/sanohiro/tonari-shell/actions/runs/46086008308)

| Workload | Apple M1 | Linux x86-64 |
|---|---:|---:|
| Source 400 functions with local defaults and conditional commands | 1.857 / 1.656 / 2.654 | 2.316 / 1.943 / 2.232 |
| Source 200 functions with a conditional assignment | 0.725 / 0.686 / 1.068 | 0.491 / 0.485 / 0.600 |
| 50 captures of a helper with a local and `case` | 31.608 / 0.558 / 36.397 | 7.652 / 0.202 / 12.863 |
| 50 captures of a helper with a local, `if` and `printf` | 30.336 / 0.547 / 36.654 | 7.716 / 0.216 / 13.257 |
| Replace `+(foo\|bar)` in 500 array elements × 20 | 81.499 / 6.202 / 143.053 | 51.778 / 5.412 / 96.212 |
| Replace overlapping repeated alternatives × 500 | 4.377 / 2.047 / 6.812 | 2.706 / 1.191 / 4.718 |
| Replace repeated digit classes in 500 elements × 20 | 24.203 / 5.601 / 75.718 | 18.832 / 4.566 / 60.580 |
| Trim repeated digit classes in 500 elements × 20 | 7.586 / 1.785 / 28.618 | 7.962 / 2.319 / 24.385 |
| List commands with `compgen -c l` × 20 | 17.574 / 15.629 / 1446.101 | 26.607 / 17.623 / 76.423 |
| Find an external command with `command -v` × 2,000 | 19.093 / 11.721 / 17.996 | 3.218 / 2.923 / 9.541 |
| Classify an external command with `type -t` × 2,000 | 18.373 / 11.738 / 18.209 | 2.650 / 2.690 / 9.550 |
| Conditional with a static wildcard × 10,000 | 3.916 / 1.930 / 15.273 | 3.855 / 1.726 / 12.606 |
| Conditional with a static extended pattern × 5,000 | 6.412 / 1.688 / 9.958 | 6.243 / 1.188 / 7.625 |
| Counted 10-character reads from a seekable file × 2,000 | 4.547 / 4.647 / 11.185 | 2.728 / 2.662 / 6.617 |
| Plain `read -r` from a here string × 2,000 | 7.309 / 5.146 / 17.886 | 6.761 / 4.624 / 13.502 |
| `mapfile -t` from a here string × 2,000 | 7.641 / 5.025 / 16.503 | 6.582 / 4.404 / 12.138 |
| Count-limited here-string reads × 2,000 | 10.236 / 4.658 / 18.020 | 8.587 / 4.453 / 13.597 |
| Delimiter-limited here-string reads × 2,000 | 8.086 / 4.889 / 17.501 | 7.210 / 4.412 / 13.181 |
| Read here strings into an array × 2,000 | 8.015 / 4.740 / 17.189 | 7.399 / 4.597 / 13.109 |
| Set, nonempty 64 KiB scalar with `${s:+yes}` × 5,000 | 7.494 / 2.662 / 338.062 | 9.581 / 2.255 / 126.265 |
| Unset scalar with a literal default × 20,000 | 10.005 / 9.226 / 37.343 | 9.994 / 9.158 / 33.656 |
| Copy 1,000 array elements × 500 | 18.487 / 10.950 / 201.192 | 58.975 / 30.949 / 214.055 |
| Copy a 20-element slice × 5,000 | 12.411 / 10.506 / 73.052 | 19.520 / 15.835 / 58.795 |
| Expand the last array index × 10,000 | 6.754 / 5.464 / 17.187 | 7.972 / 5.352 / 15.750 |
| Count 256 ASCII characters × 20,000 | 8.911 / 8.153 / 27.005 | 9.878 / 9.309 / 25.048 |
| Count 64 KiB of ASCII × 250 | 1.314 / 0.746 / 1.424 | 0.699 / 0.475 / 0.623 |
| Count 64 KiB of ASCII followed by 雪 × 250 | 1.306 / 0.757 / 11.957 | 0.703 / 0.483 / 11.303 |
| Physical working directory × 5,000 | 70.361 / 18.880 / 33.799 | 3.431 / 2.631 / 10.473 |
| Logical working directory × 5,000 | 7.152 / 6.822 / 14.454 | 2.383 / 1.721 / 7.085 |

**Parser controls.** The file-mode comparisons below include process startup, over 19 interleaved samples. Direct script execution batches adjacent function definitions with the same checks as sourcing. Keyword operand positions use an inline mask, common short parameter names and conditional tokens borrow their spelling, and eligible parse buffers are reused. The 400-function fixture uses conditional parsing, variable defaults and command bodies in every definition.

| Workload | Apple M1 | Linux x86-64 |
|---|---:|---:|
| Whole script, 400 functions | 5.574 / 5.222 / 10.825 | 2.787 / 2.151 / 2.803 |
| Whole script, 200 functions | 4.248 / 4.100 / 9.162 | 0.715 / 0.640 / 1.111 |
| Syntax check (-n), 400 functions | 5.456 / 4.931 / 10.577 | 1.799 / 1.693 / 1.993 |
| Syntax check (-n), 200 functions | 4.205 / 4.109 / 9.125 | 0.510 / 0.589 / 0.914 |

**Target coverage.** All 29 M1 workloads in the first table met the two-thirds target. On Linux, 26 of 29 met it. Sourcing 400 and 200 functions took 87.1% and 80.8% of Bash time. Counting 64 KiB of ASCII 250 times took 76.2%. The real integration and parser-launch controls have their own timing boundaries. Apple system Bash 3.2.57 was also measured on M1. With that reference, 20 single-letter `compgen` requests took 17.150 / 15.032 / 19.404 ms. GNU Bash 5.3.20 spent much longer listing commands on the same PATH. Repeated Tab in a real PTY used a separate readiness check. Second Tab median / p95 in old Tonari → current Tonari → Bash was 0.064 / 0.084 → 0.081 / 0.092 → 1.557 / 1.640 ms on M1 and 0.058 / 0.076 → 0.053 / 0.062 → 0.383 / 0.412 ms on Linux.

**Real startup scripts.** On M1, sourcing the unmodified Ubuntu bash-completion script through the first visible prompt took 5.587 / 5.461 / 11.519 ms (19 sessions). With nvm 0.40.3 and installed Node v24.1.0 and v18.13.0, the first prompt took 188.020/311.324 → 186.716/268.422 → 241.196/289.027 ms and launch through the first verified `node --version` and next prompt took 205.270/340.991 → 204.254/288.153 → 259.228/309.085 ms (old Tonari → current Tonari → GNU Bash, each median/p95 over 15 sessions). These measurements include nvm’s Node selection and external commands. Isolated helper gains do not carry over proportionally to normal nvm startup.

**Boundary cases.** A 64 KiB ASCII prefix followed by one Japanese character exposed a second scan in the first length optimization. Checking complete ASCII blocks before counting the remaining UTF-8 reduced that fixture from 1.660 to 0.860 ms on M1. For physical `pwd`, a separate M1 comparison of 5,000 calls using the verified Darwin attribute path took 18.639 ms vs 67.910 ms using the stack-based `getcwd` implementation and 34.084 ms with GNU Bash. Both Tonari implementations report the correct directory after rename and replacement. A separate trial of the attribute API for executable permissions cost more than the existing permission checks. Short here inputs keep pipe allocation for FD exhaustion and skip installation only for reads that cannot observe the descriptor.

**Bracket class regression.** The previous release aborted while filtering simple member lists in `GLOBIGNORE`. On M1, filtering 1,000 files five times took 3.073 / 3.118 / 350.238 ms and 10,000 case-insensitive extended matches took 11.914 / 10.216 / 21.010 ms (first working fix / final / Bash). Linux measured 1.864 / 2.630 and 8.309 / 18.843 ms respectively (final / Bash). The Linux file-filter case reached 70.9% of Bash time. The M1 source audit now matches GNU Bash 5.3.20 on all 198 witnesses. A separate differential covered 352 pattern/input/option combinations across six parameter operations, comparing the previous release, current release and Bash.

The M1 distribution executable went from 1,798,096 to 1,814,752 bytes and links only libSystem. The stripped Linux static PIE went from 2,403,256 to 2,429,976 bytes. Reproduce the script runs with `python3 tools/bench_scripts.py TONARI --previous OLD --bash BASH --timing started --runs 15 --case review-helper-case`, selecting another case from the table as desired. The native workflow's `expansion-review` suite runs all of them and the PTY and parser controls. The two previously crashing bracket cases can be run with the new binary and Bash.

M1 では起動済みシェルの29項目すべてが Bash の2/3以内、Linux では26項目が達成した。Linux の未達は200・400関数の読み込みと64 KiBのASCII文字数取得。修正前は異常終了していた別枠の2項目では、Linux のファイル名除外が Bash 比70.9%だった。各回の出力も確認した。400関数を読み込む場合は、起動済みのシェルに読み込む時間、プロセス起動込みの実行時間、構文検査を個別に記録した。補完についても `compgen` の一覧作成と端末で Tab を押してから表示されるまでを分けた。nvm 型の小さな関数は大幅に改善したが、実際の nvm は Node の選択や外部コマンドに時間を使う。FD 不足時の失敗と、作業中のディレクトリを改名したときの `pwd -P` の結果も回帰試験に含めた。

<a id="capture-parser-review"></a>

## November 28 · Command substitution, null redirection and function parsing / コマンド置換・リダイレクト・関数定義

Medians are milliseconds in the order **previous Tonari / new Tonari / GNU Bash**. The compared revisions were `a7b977f` and `d797312`. We measured 25 interleaved sessions per workload on Apple M1 with GNU Bash 5.3.20 and on native Ubuntu 24.04 x86-64 (INTEL(R) XEON(R) PLATINUM 8573C) with Bash 5.2.21. The driver waits for shell readiness before sourcing the fixture. It includes loading, evaluating, checking the output and exiting. [Linux release, samples and host](https://github.com/sanohiro/tonari-shell/actions/runs/46079487163)

| Workload | Apple M1 | Linux x86-64 |
|---|---:|---:|
| 50 × `$(echo "$1")` | 26.922 / 0.465 / 33.316 | 6.754 / 0.178 / 12.619 |
| 50 × `$(echo "${p##*/}")` | 27.465 / 0.490 / 33.819 | 6.667 / 0.197 / 12.742 |
| 50 × `$(echo "${p:-def}")` | 27.270 / 0.494 / 33.616 | 6.588 / 0.191 / 12.640 |
| 50 × `$(echo "$((i+1))")` | 27.298 / 0.479 / 33.751 | 6.488 / 0.190 / 12.468 |
| 50 × helper forwarding `"$@"` | 28.936 / 0.510 / 34.102 | 6.954 / 0.219 / 13.256 |
| 50 × helper printing `"$1"` | 27.577 / 0.493 / 33.944 | 6.904 / 0.193 / 13.068 |
| 50 × `command printf` helper with stderr redirected | 28.522 / 1.091 / 34.822 | 7.085 / 0.314 / 13.490 |
| 2,000 × `echo hi >/dev/null` | 21.380 / 21.320 / 28.722 | 3.459 / 3.468 / 8.643 |
| 2,000 × `: 2>/dev/null` | 18.667 / 18.582 / 25.682 | 2.711 / 2.709 / 7.758 |
| Source 200 conditional functions | 0.710 / 0.655 / 0.992 | 0.640 / 0.556 / 0.687 |
| Source 200 conditional functions 25 times | 7.328 / 5.562 / 10.454 | 8.405 / 7.638 / 10.244 |
| Source 400 functions with local defaults and tests | 1.942 / 1.749 / 2.506 | 2.991 / 2.660 / 2.605 |
| Source 400 single-command literal wrappers | 0.561 / 0.575 / 1.149 | 0.387 / 0.407 / 0.923 |
| 1,000 assignments in a redirected group | 0.654 / 0.641 / 1.422 | 0.725 / 0.647 / 1.125 |
| Repeated case matching | 4.364 / 4.314 / 35.339 | 5.672 / 5.574 / 38.352 |
| Repeated conditional tests | 6.187 / 5.892 / 26.657 | 8.033 / 8.039 / 28.638 |
| Repeated arithmetic | 7.908 / 7.791 / 33.905 | 9.953 / 10.005 / 36.824 |
| External pipelines | 21.136 / 21.174 / 32.873 | 7.789 / 7.659 / 10.420 |

**Real scripts.** Sourcing Ubuntu bash-completion through the first visible prompt took 5.113 / 5.028 / 10.686 ms on M1 and 5.207 / 5.101 / 7.437 ms on Linux. Loading unmodified nvm 0.40.3 with `--no-use`, calling its own `nvm_echo "$i" "two words"` 50 times and checking the result took 39.893 / 6.442 / 45.751 ms on M1 (21 sessions). Loading nvm normally through its first prompt took 165.781 / 166.460 / 215.168 ms. Starting that shell through the first `node --version` and next prompt took 181.919 / 182.617 / 232.216 ms. These PTY comparisons used installed Node 24.1.0 and 18.13.0. GNU Hello 2.12.2 full configure took 25.686 / 25.548 / 27.700 seconds on M1 (three measured clean builds per shell after warm-up, identical config.h). On the native EPYC 9V74, five clean builds per shell took 7.556 s with Tonari and 8.186 s with Bash (0.923×). [Native Linux configure](https://github.com/sanohiro/tonari-shell/actions/runs/46078759505)

**Redirection.** On M1, 2,000 fresh write opens with create/truncate and closes took 16.957 ms. Removing both flags took 16.866 ms. Duplicating and closing an existing descriptor took 0.627 ms. A child setting `O_NONBLOCK` on a duplicate changed the next duplicate's flags. A fresh open had its own flags. Normal input/output redirections keep fresh opens. The optimized string-only formatter opens the device independently on each capture. With `ulimit -n` from 5 through 32 the tested formatter behaved identically to the Bash reference. At 4, the fallback's pipe allocation failed. Both Tonari revisions reported failure to the caller and continued, while the noninteractive GNU Bash 5.3.20 command string exited. A capture that needs no descriptors can still succeed in Tonari.

The AMD EPYC 9V45 also ran the same workloads before the equivalent short-body guard simplification. There, sourcing 200 functions took 0.697 / 0.596 / 0.715 ms and the 400 mixed functions took 2.960 / 2.471 / 2.430 ms. [Independent x86-64 run](https://github.com/sanohiro/tonari-shell/actions/runs/46078683473)

**Parser trials.** On arm64, `Statement` went from 184 to 112 bytes, `Command` from 128 to 56 and `SimpleCommand<Word>` from 136 to 96. Boxing the three loop/case variants alone left the statement at 144 bytes. Boxing the conditional expression reduced it further. Batching adjacent sourced definitions reduced the cost of repeated parses. Sending one-command literal wrappers through the general parser increased the M1 time for 400 wrappers from 0.662 to 0.803 ms in an isolated trial. They now retain their existing literal parser. Restricting the nested line-index scan to braced command substitutions changed a separate mixed-functions trial from 2.035 to 1.997 ms and the repeated-source trial from 7.508 to 7.555 ms. We retained the original scan. The distribution executable changed from 1,798,080 to 1,798,096 bytes on macOS and 2,403,288 to 2,403,256 on Linux.

**Large inputs.** We also checked 15 M1 workloads against both shells (nine interleaved samples). They cover 5,000 shifts, string concatenation, indexed-array append/unset/iteration, 50,003-byte string operations, 10,000 IFS fields, literal and expanded here-documents, printing a quoted array and 100 nested calls. Tonari took less time than GNU Bash in all 15 cases.

| Stress case | M1, previous / new / Bash (ms) |
|---|---:|
| shift-5000 | 1.034 / 1.023 / 8.205 |
| concat-10000 | 1.412 / 1.383 / 15.262 |
| replace-large | 0.662 / 0.646 / 41.762 |
| heredoc-1000 | 0.535 / 0.534 / 0.767 |

**Reproduction.** Use the native `capture-parser` suite or run `python3 tools/bench_scripts.py TONARI --previous BASELINE --bash BASH --timing started --runs 25 --case capture-helper-stderr --case source-functions-repeat --case source-functions-mixed`. The nvm PTY fixture is `tools/bench_tool_hooks.py --case nvm`. For full configure use `tools/bench_external.py gnu-hello SOURCE TONARI BASH --previous BASELINE --case 'GNU Hello configure' --runs 3`.

表は起動済みシェルで計測した中央値を旧Tonari・新Tonari・GNU Bashの順で示す。位置引数や安全な算術を使う置換では子プロセスを省ける。nvmのヘルパー単体の短縮と、ユーザーが待つ初期化全体の時間は区別して測った。関数定義のまとめ読みは単純なラッパー専用のパーサーを残す。通常の `/dev/null` は外部コマンドのファイル状態フラグの独立性を保つため毎回開く。

<a id="function-table-review"></a>

## November 28 · Function dispatch, completion and alias expansion / 関数探索・補完・エイリアス展開

The medians below are milliseconds in the order **previous Tonari / new Tonari / GNU Bash**. The releases are `aaa37ca` and `95a8842`. Apple M1 used GNU Bash 5.3.20 and 25 measured sessions. Ubuntu 24.04 x86-64 used Bash 5.2.21 and 21 sessions on AMD EPYC 7763 64-Core Processor. Each script ran after a fresh shell populated its tables and signaled readiness. The timed interval includes sourcing the script, its output check and shell exit. Five warm-ups preceded the interleaved measurements. [Native Linux release and samples](https://github.com/sanohiro/tonari-shell/actions/runs/46072880612)

| Workload | Apple M1 | Linux x86-64 |
|---|---:|---:|
| `functions-0-call` | 4.561 / 4.559 / 26.151 | 5.132 / 5.550 / 31.390 |
| `functions-0-printf` | 2.632 / 2.671 / 12.412 | 3.204 / 3.349 / 15.437 |
| `functions-0-colon` | 2.608 / 2.627 / 26.609 | 3.019 / 3.102 / 33.084 |
| `functions-200-call` | 6.246 / 4.521 / 25.228 | 6.218 / 5.600 / 31.319 |
| `functions-200-printf` | 2.989 / 2.701 / 12.442 | 3.543 / 3.480 / 15.486 |
| `functions-200-colon` | 2.918 / 2.697 / 26.470 | 3.285 / 3.226 / 33.157 |
| `functions-1000-call` | 7.381 / 4.808 / 25.840 | 6.968 / 5.848 / 31.589 |
| `functions-1000-printf` | 3.268 / 2.857 / 12.170 | 3.851 / 3.705 / 15.780 |
| `functions-1000-colon` | 3.104 / 2.760 / 26.277 | 3.558 / 3.483 / 33.575 |
| `functions-1000-prefix` | 6.450 / 4.834 / 12.495 | 5.458 / 2.790 / 10.563 |
| `core-parse-functions` | 0.809 / 0.801 / 1.127 | 0.930 / 0.901 / 1.004 |
| `function-list` | 1.700 / 1.041 / 30.160 | 2.088 / 1.203 / 10.388 |
| `export-function-list` | 1.423 / 1.025 / 29.867 | 1.892 / 1.207 / 10.400 |
| `aliases-0-miss` | 0.781 / 0.797 / 4.237 | 0.610 / 0.651 / 4.538 |
| `aliases-200-miss` | 1.178 / 1.175 / 4.189 | 1.238 / 1.270 / 4.591 |
| `aliases-1000-miss` | 1.282 / 1.249 / 4.090 | 1.373 / 1.394 / 4.722 |
| `aliases-200-hit` | 9.517 / 1.581 / 4.255 | 19.992 / 1.590 / 4.784 |
| `aliases-200-braced` | 9.470 / 1.598 / 4.600 | 19.766 / 1.658 / 5.443 |
| `aliases-200-list` | 1.127 / 1.126 / 26.198 | 1.329 / 1.340 / 13.214 |
| `assoc-values` | 4.152 / 2.932 / 45.576 | 6.546 / 5.642 / 64.380 |
| `assoc-keys` | 2.380 / 2.401 / 43.383 | 4.859 / 4.887 / 62.224 |
| `assoc-churn` | 7.976 / 6.791 / 47.585 | 13.832 / 12.891 / 64.821 |

The two-thirds target was met for 21 of 22 script workloads on both hosts. Sourcing 200 functions was the exception. With zero preloaded functions, the EPYC took 5.550 ms for 10,000 calls against the previous 5.132 ms. The function workload calls `myf() { :; }` 10,000 times. The builtin workloads run 5,000 formatted assignments and 20,000 colons. The loop and its final check are included. Prefix completion queries 1,000 functions 300 times. Listing benchmarks print 100 exported functions 50 times. The 200-function source includes parsing the function bodies, registration and a call to the last function. Its M1 sampling profile concentrated in the parser and lexer. A trial advancing past newline tokens without running their drop code changed 25 successive loads from 7.798 to 7.767 ms and the single redirected group from 0.761 to 0.781 ms. The release retains the original token consumption.

On M1, changing only the alias container to a hash table moved 1,000 successful expansions among 200 aliases from 8.863 to 8.080 ms. Printing the ordered aliases 100 times increased from 1.032 to 2.014 ms. Keeping the tree and sharing the existing table while lexing simple parameter references took 1.418 ms on the same successful expansion trial. Nested substitutions still mask the active aliases. The final suite checks both `x=$i` and `x="${i}"`.

The next rows time actual PTY responses in milliseconds. Ordered callbacks contain 10,000 distinct names and repeated entries. The literal listing contains 10,002 entries drawn from three names and verifies their full display order. Bash's Readline offered to display all 10,002 possibilities on the same literal fixture. Project-history suggestions and the deep picker are Tonari features. The deep picker traverses 100,000 duplicate history records.

| Visible response | Apple M1 | Linux x86-64 |
|---|---:|---:|
| ordered callback, 10000 replies | 0.972 / 0.759 / 7.772 | 2.077 / 1.906 / 9.641 |
| static, all | 0.156 / 0.156 / 29.949 | 0.268 / 0.297 / 19.011 |
| static, unique | 0.059 / 0.060 / 28.581 | 0.072 / 0.073 / 17.372 |
| dynamic, unique | 0.441 / 0.431 / 4.057 | 0.919 / 0.918 / 3.872 |
| display 10002 entries as 3 names | 0.308 / 0.205 / — | 0.452 / 0.344 / — |
| abbreviated path | 4.015 / 4.006 / — | 3.689 / 3.688 / — |
| cross-command path | 1.278 / 1.285 / — | 1.297 / 1.351 / — |
| empty option value | 1.020 / 1.084 / — | 1.129 / 1.155 / — |
| Show next distinct history entry | 13.947 / 13.228 / — | 14.438 / 13.209 / — |
| bash-completion, first prompt | 5.579 / 5.585 / 11.537 | 6.399 / 6.339 / 9.359 |

On M1, starting with nvm 0.40.3 and an installed default Node took 187.621 / 187.025 / 241.702 ms through the first prompt, and 204.618 / 204.174 / 260.102 ms through the first checked Node invocation and next prompt (17 sessions). The bash-completion fixture loads Ubuntu's unmodified script and requires three registered completion functions before displaying the prompt. M1 used 35 measured sessions and Linux used 31.

The macOS distribution executable changed from 1,798,160 to 1,798,080 bytes. The Linux static PIE changed from 2,418,232 to 2,403,288 bytes. The hash table aliases come from the existing foldhash dependency. Run the `function-tables` native suite, or `python3 tools/bench_scripts.py TONARI --previous PREVIOUS --bash BASH --timing started --case functions-1000-call` for the dispatch case.

各欄は旧Tonari・新Tonari・Bashの中央値。同じセッション状態で関数呼び出し、組み込み、関数定義の読み込みを別々に測った。エイリアスの表は木を維持し、単純な変数展開で全定義をコピーする処理を省いた。候補一覧は先頭からの順序と重複も検証した。初回プロンプトは実際の bash-completion と nvm 初期化後に測定した。

With the function-table change held constant on M1, switching the remaining candidate and associative lookup tables to foldhash reduced the 500-element value expansion from 3.816 to 2.745 ms and ordered callback completion from 0.835 to 0.666 ms. The project-history argument medians were close. Some individual samples and workloads are unchanged or slightly slower. The comparison uses the terminal-visible result where the shell provides it.

Clean M1 startup through first prompt took 3.162 / 3.084 / 8.121 ms. The corresponding first-key echo p95 was 0.050 / 0.051 / 0.043 ms over 41 measured sessions. The M1 integration suite passed 363 of 366 cases with three skips. Twenty extra default/POSIX-mode alias cases matched GNU Bash 5.3.20, including nested substitutions, braced parameters and arithmetic. The 198 source-review cases retained the previous `globignore-separators` difference.

<a id="deep-core-engine"></a>

## November 28 · Session variables and repeated evaluation / セッション変数と繰り返し実行

Each cell gives median milliseconds in the order **PR #46 / PR #47 / Bash**. The Tonari release revisions were `83224cd` and `13b804d`. Apple M1 ran macOS 27.2.1 and GNU Bash 5.3.20. Native Ubuntu 24.04 x86-64 ran on EPYC 9V74 with Bash 5.2.21. The driver rotated the three binaries with five warm-ups and 25 measured runs on M1 or 21 on Linux. A fresh shell populated the requested number of variables before signaling readiness. The measured interval covered sourcing the same script, its result check and shell exit. [Linux release binaries and timings](https://github.com/sanohiro/tonari-shell/actions/runs/46046262357)

| Workload | Apple M1 | Linux x86-64 |
|---|---:|---:|
| `bindings-0-copy` | 11.824 / 3.071 / 24.750 | 10.745 / 3.399 / 27.364 |
| `bindings-0-sum` | 6.057 / 3.779 / 28.082 | 4.746 / 4.865 / 27.345 |
| `bindings-0-locals` | 4.998 / 2.659 / 7.597 | 5.088 / 3.057 / 7.121 |
| `bindings-200-copy` | 21.827 / 3.098 / 24.743 | 14.719 / 3.445 / 27.633 |
| `bindings-200-sum` | 12.720 / 3.890 / 28.142 | 7.313 / 4.979 / 27.584 |
| `bindings-200-locals` | 6.383 / 2.972 / 7.584 | 6.718 / 3.189 / 7.418 |
| `bindings-1000-copy` | 30.620 / 3.079 / 24.641 | 18.122 / 3.553 / 27.638 |
| `bindings-1000-sum` | 18.468 / 3.789 / 27.937 | 9.585 / 5.026 / 27.802 |
| `bindings-1000-locals` | 7.675 / 2.722 / 7.586 | 7.359 / 3.207 / 7.628 |
| `bindings-1000-prefix` | 6.860 / 6.701 / 814.482 | 4.071 / 4.051 / 1047.210 |
| `core-function` | 9.720 / 3.912 / 27.569 | 8.953 / 3.548 / 28.598 |
| `core-indexed` | 15.061 / 5.617 / 40.801 | 13.265 / 6.581 / 40.203 |
| `core-arithmetic` | 10.580 / 7.890 / 33.985 | 10.127 / 9.135 / 33.982 |
| `core-copy-arithmetic` | 12.756 / 9.937 / 30.787 | 13.065 / 11.717 / 33.468 |
| `core-trim` | 14.661 / 10.846 / 34.324 | 14.023 / 12.043 / 40.919 |
| `core-default` | 13.138 / 9.932 / 29.470 | 11.732 / 10.488 / 33.362 |
| `core-printf` | 13.326 / 7.325 / 41.976 | 11.983 / 7.462 / 44.732 |
| `core-case` | 7.978 / 4.330 / 35.398 | 5.974 / 4.185 / 37.154 |
| `core-test` | 8.535 / 5.942 / 26.680 | 7.448 / 5.461 / 28.228 |
| `core-parse-functions` | 0.735 / 0.724 / 0.993 | 0.803 / 0.789 / 0.798 |
| `local-eighty` | 6.878 / 2.416 / 6.176 | 7.790 / 2.867 / 6.281 |
| `redirected-group` | 0.699 / 0.660 / 1.436 | 0.773 / 0.739 / 1.363 |
| `redirected-if` | 0.697 / 0.665 / 1.439 | 0.777 / 0.746 / 1.340 |
| `redirected-loop` | 0.791 / 0.676 / 1.453 | 0.794 / 0.723 / 1.362 |
| `redirected-case` | 0.760 / 0.644 / 1.416 | 0.774 / 0.719 / 1.338 |
| `redirected-group-control` | 0.695 / 0.660 / 1.429 | 0.761 / 0.744 / 1.347 |

The copy and sum loops use 20,000 iterations. The ten-local function runs 1,000 times and the eighty-local function runs 150 times. The associative and indexed semantics are exercised separately by the shell regression suite. For the two variable lookups, changing only the container to a standard randomly seeded HashMap took copy from 12.03 / 22.30 / 31.32 ms at 0 / 200 / 1,000 bindings to 10.07 / 10.04 / 10.09 ms on M1. Holding the final source constant and changing only the hasher, copy with 1,000 bindings took 4.142 ms with std and 3.065 ms with foldhash in an otherwise identical build at `097a78a`. The corresponding sum took 5.170 and 3.883 ms. Prefix completion with 1,000 bindings initially regressed from 4.36 to 11.05 ms on an EPYC 7763 before prefix reuse. [Intermediate Linux run](https://github.com/sanohiro/tonari-shell/actions/runs/46044138889)

The M1 met the two-thirds target on 25/26 script workloads and the EPYC 9V74 on 25/26. Sourcing 200 function definitions was the one workload above the threshold on both machines. With no extra bindings, the sum loop on EPYC 9V74 took 4.865 ms against the previous 4.746 ms and Bash at 27.345 ms. On a second native runner (AMD EPYC 7763 64-Core Processor), 25 of 26 script medians met the two-thirds target. Its 200-function source took 0.921 / 0.916 / 0.991 ms and 80 locals took 9.859 / 3.602 / 8.073 ms. [EPYC 7763 samples](https://github.com/sanohiro/tonari-shell/actions/runs/46046267343) · [Third native run](https://github.com/sanohiro/tonari-shell/actions/runs/46046817576)

At the intermediate revision `097a78a` on an Intel Xeon 6975P-C, the five redirected compounds took 64.9–66.3% of Bash time. The 80-local workload still took 5.652 ms against Bash at 5.595 ms. Switching the per-scope save table to a hash map cut that workload from 4.249 to 2.606 ms in an M1 prototype. Full local listings still sort their output, and restoring a scope with special variables retains its previous order. [Intermediate Xeon results](https://github.com/sanohiro/tonari-shell/actions/runs/46045556792)

The syntax checks below include launching a fresh binary with `-n`. The small control exposes the launch cost. The five redirected-compound controls also include execution. The 200-function source benchmark above executes declarations and verifies the final function. Across 27 M1 samples an extra ASCII lexer loop took 0.828 ms for that source, alongside 0.829 ms with the existing loop. The release keeps the existing loop.

| Syntax-only workload | Apple M1 | Linux x86-64 |
|---|---:|---:|
| `syntax-control` | 3.511 / 3.274 / 7.960 | 0.363 / 0.354 / 0.834 |
| `redirected-group` | 3.752 / 3.599 / 8.355 | 0.941 / 0.905 / 1.337 |
| `core-parse-functions` | 3.799 / 3.616 / 8.311 | 0.671 / 0.666 / 1.207 |

The command-name completion fixture uses a PTY, six PATH directories and 2,031 executables. The same session completes four commands. The first Tab builds the directory index. Later Tabs validate its contents. Linux used 31 sessions per binary and M1 used 41.

| Visible response | Apple M1 | Linux x86-64 |
|---|---:|---:|
| Tab 1 | 0.904 / 0.886 / 2.230 | 0.779 / 0.755 / 0.730 |
| Tab 2 | 0.065 / 0.065 / 1.512 | 0.071 / 0.072 / 0.694 |
| Tab 3 | 0.056 / 0.054 / 1.484 | 0.056 / 0.056 / 0.685 |
| Tab 4 | 0.050 / 0.050 / 1.484 | 0.055 / 0.055 / 0.681 |

On M1 the first prompt with the unmodified nvm 0.40.3 script and an installed default Node took 169.34 / 168.03 / 216.99 ms. Startup through the first successful `node --version` and next prompt took 185.55 / 184.20 / 233.86 ms. The fixture switched existing Node versions 24.1.0 and 18.13.0. The switch took 107.14 / 106.47 / 129.95 ms over 17 measured sessions. With an empty temporary NVM_DIR and `--no-use`, sourcing nvm and checking its function in an already running shell took 3.38 / 3.44 / 5.80 ms. Clean exec-to-first-prompt on M1 took 2.920 / 2.676 / 7.447 ms, and first-key echo p95 took 0.033 / 0.038 / 0.029 ms.

An external launch control at `097a78a` with 8,192 shell variables took 51.521 / 51.461 / 81.513 ms on M1. The comparison keeps the child environment and the reference command identical.

The stripped M1 binary grew from 1,781,632 to 1,798,160 bytes, linked only to libSystem. The stripped Linux static PIE changed from 2,437,272 to 2,418,232 bytes. All 71 Rust tests passed. The M1 shell/PTY suite passed 361 cases and skipped three. Additional checks covered the exported environment after scope changes, array-subscript side effects, physical line numbers, quoted arguments and prefix completion after insertions and removals. The local source-review suite against GNU Bash 5.3.20 retained the existing `globignore-separators` difference. Run the `core-engine` native suite or select the rows above with `python3 tools/bench_scripts.py PATH_TO_TONARI --previous PREVIOUS_TONARI --bash PATH_TO_BASH --timing started --case NAME`. Use `--timing syntax` for the syntax-only rows and `python3 tools/bench_completion.py PATH_TO_TONARI --bash PATH_TO_BASH --command-cache` for PTY completion.

各欄は旧版・新版・同じマシンのBashの中央値（ms）。変数を用意する時間はループ計測から除いた。1,000変数でも参照と代入は小さいセッションとほぼ同じ時間になった。関数・配列算術にも改善がある一方、関数定義200個の読み込みやnvm初期化全体の短縮は小さい。補完は最初のTabと同じセッションの再検索を別々に比較した。初回Tabやスクリプトの目標達成状況には機種差がある。

<a id="compound-listings-release"></a>

## November 28 · Redirected compounds, arrays and listings / 複合コマンドのリダイレクト・連想配列・一覧出力

Each cell gives **PR #45 / PR #46 / Bash** in median milliseconds. The release binaries come from `738f1e0` and `1ca2028`. The Apple M1 ran macOS 27.2.1 with GNU Bash 5.3.20. The native Ubuntu 24.04 x86-64 runner used an AMD EPYC 9V74 and Bash 5.2.21. `tools/bench_scripts.py --timing started --runs 31` rotates the shell order. After five warm-ups, each sample sources the fixture in a fresh shell that has finished setting up its data. Timing ends after the result check and shell exit. [Linux samples, host and distribution binaries' sizes](https://github.com/sanohiro/tonari-shell/actions/runs/46034627949)

| Workload | Apple M1 | Linux x86-64 |
|---|---:|---:|
| Brace group | 106.485 / 0.865 / 1.652 | 143.613 / 0.809 / 1.367 |
| Conditional | 107.246 / 0.813 / 1.631 | 142.297 / 0.804 / 1.360 |
| Loop | 106.826 / 0.955 / 1.822 | 144.450 / 0.849 / 1.371 |
| Case | 106.382 / 0.948 / 1.675 | 144.066 / 0.823 / 1.353 |
| Brace on its own line | 0.912 / 0.846 / 1.607 | 1.044 / 0.763 / 1.338 |
| Quoted associative values | 25.127 / 4.459 / 46.094 | 25.394 / 5.098 / 51.948 |
| Quoted associative keys | 8.797 / 2.360 / 42.084 | 13.028 / 3.650 / 50.542 |
| Unquoted associative values | 26.533 / 8.621 / 36.552 | 26.385 / 10.664 / 42.800 |
| Delete/reinsert and expand | 25.556 / 8.366 / 46.969 | 25.775 / 10.742 / 52.626 |
| Completion definitions | 40.252 / 3.667 / 40.600 | 25.980 / 3.506 / 20.878 |
| Command hash table | 12.133 / 1.034 / 12.725 | 6.518 / 0.703 / 6.377 |
| Directory stack | 2.837 / 0.838 / 3.430 | 1.436 / 0.431 / 2.069 |
| Function definitions | 22.922 / 1.743 / 29.708 | 13.302 / 1.602 / 10.459 |
| Exported functions | 23.482 / 1.435 / 29.671 | 13.860 / 1.427 / 10.459 |
| All traps | 2.235 / 0.941 / 1.833 | 5.970 / 0.565 / 1.086 |
| Three named traps | 1.370 / 1.342 / 2.326 | 0.773 / 0.728 / 1.209 |

The first five workloads use 1,000 physical lines of `v=1`. Four place the terminator and a redirection on the last command's line. The control places the brace on its own line. The array holds 500 keys and each test expands it 200 times. Full listings share one outer redirection per loop. They print 300 completion definitions 100 times, 50 hashed paths or ten directories 200 times, and 100 functions 50 times. Trap tests install HUP, USR1 and USR2 and print all or those three names 200 times.

On an earlier Linux run, finding the four close tokens brought the scripts down to 1.30–1.35 ms, or 74–78% of Bash. Limiting allocation for a scalar assignment and tokenizing a plain right-hand side in one pass brought them to 1.04–1.09 ms on another EPYC 7763 runner. The final parser consumes a lone assignment token followed by a statement boundary directly. A bulk search for the only possible terminator can also avoid the per-line scan. A file with several candidates still uses nested-header hints and parser validation. Each step keeps the assignment AST and its runtime effects. On a pair of Xeon 6975P-C runners the first bulk hash listing still took 2.87 ms for 200 calls against Bash at 2.55–2.56 ms. The final build writes the padded hit count and pathname into a reusable row, formats directory numbers directly, and looks up exported function attributes once. [Xeon comparison before row formatting](https://github.com/sanohiro/tonari-shell/actions/runs/46033740308) · [Paired comparison after row formatting](https://github.com/sanohiro/tonari-shell/actions/runs/46034633053). [First Linux comparison](https://github.com/sanohiro/tonari-shell/actions/runs/46031321503) · [Assignment lexer comparison](https://github.com/sanohiro/tonari-shell/actions/runs/46032541955)

All sixteen final medians were within two thirds of Bash on the M1 and the EPYC 9V74 in the table, as well as on a second EPYC 7763 runner. The target varies by host. With the same parser on the earlier Xeon pair, the four redirected compounds took 67–78% of Bash time. The paired EPYC 7763 run of the final listing changes took 1.489 → 0.904 ms for `hash` and 2.951 → 1.973 ms for `export -fp`. The paired Xeon 6975P-C run took 2.857 → 1.293 ms for `hash` (Bash 2.529 ms). Nine of sixteen final medians met the two-thirds target there. The five parser workloads took 67.5–75.5% of Bash time and the two trap listings took 72.6–80.3%. On an EPYC 9V45, fourteen of sixteen met the target. The loop and case took 69.1% and 68.0% of Bash time. [Paired Xeon results](https://github.com/sanohiro/tonari-shell/actions/runs/46035104130) · [Paired EPYC 9V45 results](https://github.com/sanohiro/tonari-shell/actions/runs/46035108972)

The M1 release passed the shell integration suite with GNU Bash 5.3.20 (356 passed, three skipped). Using Apple Bash 3.2 as the reference for the same suite produced the same 32 failed assertions as before this PR. Of the 198 independent source-review witnesses against GNU Bash 5.3.20, the sole difference was the existing `globignore-separators` case. The regression tests also check exact output formatting and failures on closed stdout.

The M1 executable went from 1,781,616 to 1,781,632 bytes and links libSystem. The stripped Linux static PIE went from 2,428,536 to 2,437,272 bytes. A separate M1 PTY check waited for the visible response on every action. Across 200 warm cycles, the previous and current median/p95 were 0.009/0.033 and 0.008/0.035 ms for typing `:`, then 0.034/0.057 and 0.028/0.055 ms for Enter through the next prompt.

各欄は旧版・新版・Bashの順。ファイルを読む時間、構文解析、実行、結果確認、シェル終了までを含む。4種類の終端は同じ先読みで扱い、実際の構文はパーサーで確認する。新しい回帰試験では、1,000行に対する先読み中の構文解析呼び出しが1回であることも検証した。全16項目がBashより短時間で完了した。Bash時間の2/3以内だったのはM1・EPYC 9V74・7763で16項目、Xeon 6975P-Cで9項目、EPYC 9V45で14項目だった。 [回帰試験](../src/input/lookahead.rs)

<a id="post-45-performance-review"></a>

## November 28 · Associative arrays, builtin listings, traps and script input / 連想配列・組み込み一覧・スクリプト入力

Apple M1, macOS 27.2.1, native release at `738f1e0`, experimental builds from the same revision, GNU Bash 5.3.20. The benchmark used fresh processes in randomized order with `LC_ALL=C`. Setup finished before the shell signaled readiness. Medians in milliseconds cover release of the input gate through process exit, including the result check. Listings shared one outer redirection to `/dev/null`. Arrays and listings used two warm-ups and 21 timed samples per shell. The prototype column describes experiments, including a follow-up for unquoted arrays and compound input. These are M1 measurements.

| Workload | Tonari at PR #45 | Prototype | GNU Bash |
|---|---:|---:|---:|
| 500 associative values, quoted, ×200 | 25.550 | 4.341 | 41.379 |
| 500 associative keys, quoted, ×200 | 8.650 | 2.267 | 41.243 |
| 500 associative values, unquoted, ×200 | 26.345 | 8.330 | 31.901 |
| Delete and reinsert one key before each quoted expansion, ×200 | 24.926 | 7.737 | 39.695 |
| 300 completion definitions, `complete -p` ×100 | 39.651 | 8.652 | 39.752 |
| 50 hashed paths, `hash` ×200 | 11.644 | 1.189 | 12.378 |
| Ten directories, `dirs -v` ×200 | 2.624 | 0.783 | 3.229 |
| 100 functions, `declare -f` ×50 | 16.313 | 1.081 | 23.259 |
| 100 exported functions, `export -fp` ×50 | 24.399 | 2.435 | 30.690 |
| Three installed traps, `trap -p` ×200 | 2.276 | 0.914 | 1.838 |
| Same traps named explicitly, ×200 | 1.343 | 1.349 | 2.079 |
| 1,000 loop iterations with default `PS4` | 4.437 | 4.482 | 6.064 |
| Same loop with `PS4='+ ${LINENO}: '` | 5.479 | 5.160 | 6.652 |
| Same loop with tracing disabled | 0.657 | 0.666 | 1.807 |

Ten targeted integration tests passed on the final prototype, including closed stdout, mixed diagnostics, associative expansion, heredocs, aliases and multiline `eval`. The M1 executable was 1,781,616 bytes at PR #45 and 1,798,144 bytes with all trials combined. Both link libSystem. In a separate interactive control with `PS1='\u@\h:\w READY> '`, each keystroke waited for visible echo and each Enter waited for the next prompt. Over 200 warm cycles, main's median/p95 for typing `:` was 0.006/0.031 ms and for Enter it was 0.028/0.055 ms. GNU Bash measured 0.015/0.023 and 0.104/0.137 ms respectively.

### Closing a redirected group on the last command's line

With tracing disabled, run a group starting with `{ :`, followed by 1,000 physical lines of `v=1`, then `:; } 2>/dev/null`. Check that `v` is 1 after the group. A control moves only the closing brace and its redirection to the next line. The table uses 15 timed samples per shell. For the traced case, `set -x` and `set +x` take the place of the two `:` commands.

| Input | Tonari at PR #45 | Parser prototype | GNU Bash |
|---|---:|---:|---:|
| `-c`, same-line close, tracing off | 105.922 | 0.910 | 1.597 |
| `-c`, next-line close, tracing off | 0.933 | 0.873 | 1.621 |
| Source a file, same-line close, tracing off | 105.627 | 0.984 | 1.647 |
| Source a file, next-line close, tracing off | 0.943 | 0.959 | 1.626 |
| `-c`, same-line close, tracing on | 108.205 | 2.459 | 3.086 |

現行版では同じ行で閉じた場合、250行で7.91 ms、500行で27.56 ms、1,000行で105.92 msになった。終端の候補を先読みで拾い、構文解析器で確認する試作では、ファイルを `source` する場合も1 ms前後になった。対話計測は1打鍵ごとにエコーを待った。表の試作値はリリース前のもので、Linuxでの比較は今回の対象外。

<a id="listings-expansion-native"></a>

## November 28 · Native release results for listings and expansion / 一覧表示と展開のリリース計測

Distribution builds at `0bf6aa0` and `26c6542`. Each cell gives previous Tonari / current Tonari / Bash in median milliseconds. The driver rotates execution order with five warm-ups and 31 samples. Each shell sets up its data before a readiness handshake. The timed interval includes sourcing the workload and checking its result. macOS 27.2.1 uses GNU Bash 5.3.20 for script workloads and Apple Bash 3.2.57 for the directory glob. Both Ubuntu 24.04 runs use the system Bash 5.2.21. The directory contains 1,000 files and produces 200 matches. Compare the three binaries within each host. [Linux run A](https://github.com/sanohiro/tonari-shell/actions/runs/46020610963) · [Linux run B](https://github.com/sanohiro/tonari-shell/actions/runs/46020615875)

| Workload | M1 | Linux A · AMD EPYC 9V74 | Linux B · AMD EPYC 9V74 |
|---|---:|---:|---:|
| All shell options ×200 | 14.854 / 3.231 / 16.751 | 8.978 / 1.984 / 9.397 | 8.974 / 1.982 / 9.404 |
| 50 additional exports ×200 | 17.428 / 5.070 / 19.992 | 10.898 / 2.797 / 12.724 | 10.914 / 2.808 / 12.761 |
| 1,000 indexed elements ×50 | 5.561 / 1.613 / 4.176 | 5.528 / 1.037 / 3.797 | 5.555 / 1.058 / 3.830 |
| 2,600-word brace product ×20 | 10.428 / 1.834 / 13.325 | 12.008 / 2.640 / 15.645 | 12.062 / 2.652 / 15.673 |
| Ten locals ×1,000 | 5.769 / 5.156 / 7.817 | 5.232 / 5.207 / 7.122 | 5.363 / 5.194 / 7.121 |
| Eighty locals ×150 | 8.625 / 6.982 / 6.343 | 8.161 / 7.659 / 6.280 | 8.162 / 7.670 / 6.294 |
| 1,000-file bracket glob ×50 | 22.889 / 19.658 / 23.235 | 15.420 / 13.996 / 16.722 | 15.729 / 14.056 / 16.789 |
| Scalar bracket match ×4,000 | 3.374 / 3.297 / 6.776 | 2.349 / 2.463 / 6.086 | 2.345 / 2.457 / 6.092 |
| Two builtin descriptions ×400 | 5.187 / 5.095 / 7.189 | 2.480 / 2.459 / 4.302 | 2.486 / 2.476 / 4.314 |

The M1 executable grew from 1,765,104 to 1,781,616 bytes (+16,512) and links libSystem. Linux static PIE size went from 2,410,200 to 2,428,536 bytes (+18,336). On M1, a separate 41-sample comparison of two correct listing implementations took 2.320 ms with per-value formatting and 1.795 ms when short values needing no escaping went directly into the chunk. Large values stream to the outer writer. For braces the release reuses the first output row and needs no auxiliary vector of inner spellings.

On the first Linux Xeon trial, sending the plain member list through the general bracket token loop took 10.142 ms against 9.518 ms in the previous release. The final implementation compiles ASCII members to a bitset and can decide a list followed by a star from the first remaining byte after checking the literal edges. The shared implementation also keeps scalar matches on their previous dispatch path. Eighty locals remain slower than Bash. The implementation keeps the existing scope representation. [Initial Xeon run](https://github.com/sanohiro/tonari-shell/actions/runs/46018237138)

For short indices and values, copying up to seven bytes inline reduced the M1 median from 1.792 to 1.578 ms in a separate 41-sample comparison. Two Linux runs comparing that change on the same machine went from 2.130 to 1.368 ms on EPYC 7763 and from 1.669 to 1.054 ms on EPYC 9V74. The common implementation keeps larger fields on the slice copy path. A separate compatibility sweep compared 100 literal, quoted and computed two-range products against GNU Bash 5.3.20 on M1. All 1,135 argument lines matched. [EPYC 7763](https://github.com/sanohiro/tonari-shell/actions/runs/46019539382) · [EPYC 9V74](https://github.com/sanohiro/tonari-shell/actions/runs/46019555821)

Before the short-field copy change, a separate full run on Intel Xeon 6975P-C measured 9.536 / 8.303 / 10.316 ms for the bracket glob and 14.321 / 3.951 / 2.838 ms for the indexed listing (previous / candidate / Bash). The EPYC ratios in the table are specific to those machines. [Xeon measurements](https://github.com/sanohiro/tonari-shell/actions/runs/46018854677) · [Additional native release run](https://github.com/sanohiro/tonari-shell/actions/runs/46021024951)

Reproduce each row with `python3 tools/bench_scripts.py CURRENT --previous PREVIOUS --bash BASH --timing started --runs 31 --case NAME`. The `listings-expansion` suite in `tools/ci/native-bench.sh` lists all nine case names. The Linux job also verifies mixed output/diagnostic order, closed descriptors, brace products and indexed-array quoting.

MacとLinuxで、同じホスト上の旧版・新版・Bashを交互に比較した。組み込み一覧では出力先を閉じたときの終了値と診断の順序も検証した。角括弧globは1,000ファイル中200件を展開する。ローカル変数80個の宣言にはBashより時間が掛かる。 [実測に使ったスクリプト](../tools/bench_scripts.py)


<a id="remaining-audit-review"></a>

## November 27 · Four proposals after PR #44 / PR #44 後の四案の追試

Apple M1, macOS 27.2.1, native distribution builds based on `0bf6aa0`, Apple Bash 3.2.57 and GNU Bash 5.3.20 arm64. Each fresh shell used `--noprofile --norc`, a temporary HOME, `PATH=/usr/bin:/bin` and `LC_ALL=C`. It ran setup, wrote a readiness line and waited for a newline on stdin. The parent timed from releasing the shell to its exit, checking stdout, stderr and final status. The figures are median milliseconds after two warm-ups, with shell order shuffled each round. Use the separate single-call output checks for builtin statuses. These are reconstructed workloads for four proposals in the external audit, run on M1 only. Each trial was built outside the repository.

| Workload | Repetitions per shell | Main | Trial | Apple Bash | GNU Bash |
|---|---:|---:|---:|---:|---:|
| `shopt -p`, all options | 200 | 14.957 | 3.254 | 11.118 | 16.514 |
| `shopt -p`, 12 common names | 200 | 5.344 | 2.892 | 6.746 | 6.637 |
| `export -p`, 50 added exports | 200 | 17.690 | 5.115 | 18.953 | 20.027 |
| `declare -p a`, 200 indexed elements | 200 | 6.297 | 3.322 | 5.813 | 5.910 |
| `declare -p a`, 1,000 indexed elements | 50 | 5.611 | 1.813 | 4.044 | 4.209 |
| `declare -p a`, one element | 400 | 5.144 | 5.101 | 6.821 | 6.670 |
| `set -- p_{a..z}_{0..99}` | 20 | 10.354 | 1.746 | 15.092 | 13.372 |
| Ten local assignments including two arguments | 1,000 | 5.793 | 5.159 | 7.920 | 7.870 |
| Eighty local assignments | 150 | 8.761 | 7.039 | 6.410 | 6.487 |
| `set -- file_0[56]*.txt`, pathname-only trial | 50 | 23.513 | 20.343 | 23.647 | see below |
| `set -- file_0[5-6]*.txt`, existing range matcher | 50 | 20.631 | 20.583 | 23.513 | — |
| `[[ $v == file_0[56]*.txt ]]`, pathname-only trial | 4,000 | 3.351 | 3.318 | 9.523 | — |

The table uses 21 samples per cell. The builtin and local rows use the refined listing/lookup trial. The brace row uses the initial two-range trial. In the final pathname-only build, an independent 11-sample brace run gave 10.366 / 1.712 / 13.387 ms for main / trial / GNU Bash. The main and experimental Tonari release executables were all 1,765,104 bytes. The final trial linked only libSystem. For the bracket pathname workload a separate five-sample run gave 23.471 / 20.109 / 3,428.476 ms with the local GNU Bash 5.3.20 build. A single expansion also took about 69 ms in that build. The Apple Bash control gives the more competitive comparison on this host. The cause of the GNU timing was not profiled.

- **Listings.** Set up arrays once with `a=({0..999})` or `a=({0..199})`. Add exported names with `for ((j=0;j<50;++j)); do export "V$j=value$j"; done`. Redirect each listing to `/dev/null` inside an arithmetic loop. For the equal-length control, request `cdspell checkwinsize dotglob expand_aliases extglob histappend hostcomplete huponexit lithist nocaseglob nullglob promptvars`. All three released shells print 233 bytes and return 1 for this control. The unrestricted listing emits 56 / 34 / 59 lines on main / Apple / GNU. In separate instrumented builds, count each nonempty call to `StdoutFd::write` before its `libc::write`. Main/trial writes per command were 56/1 (all options), 12/1 (common options), 56/1 (exports) and 12/2 (1,000 elements). Each pair produced the same byte count. Buffering alone took 3.843 ms for the large array. Formatting indexed elements in chunks brought that to 1.813 ms. For `export -p`, buffering alone took 5.574 ms and borrowing shell binding names and skipping their unused value copies took 5.115 ms.
- **Brace expansion.** Check all generated words against GNU Bash in both the C and UTF-8 locales. The timed product ends with `p_z_99` at position 2,600. The restricted trial accepts ordinary literal fragments and two numeric or same-case letter ranges, caches the inner range and checks a conservative bound on the output. The generic path retains substitutions, wildcard interpretation, and the documented mixed-case backslash behavior. The bare `{1..2600}` control took 1.685 / 1.663 ms on main / initial trial.
- **Local bindings.** Call `f 7 8` in a loop. Its body for ten names is `local a=$1 b=$2 c=3 d=4 e=5 h=1 i0=2 j=3 k=4 m=5`; the larger body is one declaration assigning `x0=0` through `x79=79`. Reusing the failed lookup alone took 5.468 / 7.850 ms at ten / eighty names. Skipping the current and newer scopes during the outer-shadow check gave the table results. At eighty names the trial still took 8.5% longer than GNU Bash. No change to saved-binding data structures was measured.
- **Bracket glob.** Create an APFS directory with `file_0000.txt` through `file_0999.txt`. Both bracket spellings select the same 200 names from `file_0500.txt` through `file_0699.txt`. With `v=file_0533.txt`, routing all bracket matches through the compiled matcher slowed scalar matching from 3.419 to 4.066 ms. Compiling only simple ASCII member lists during directory expansion produced the final rows. For the pathname row, the middle 50% was 23.149–23.671 ms on main and 20.250–20.602 ms in the trial. These elapsed times include directory reads, matching and assembling the ordered output.

Sixteen existing end-to-end tests passed on the final trial, covering closed output, brace limits and effects, prefixed `eval`, local inheritance, quoting and globbing. Additional checks used C and `en_US.UTF-8`, including sparse array values containing quotes and newlines, export masking and declaration/diagnostic ordering. Apple Bash returned 0 on the three tested closed-output listings. Main, the trial and GNU Bash returned 1 and issued one diagnostic. A backslash generated by a mixed-case brace range remained literal in both Tonari builds. [Existing compatibility decision](compatibility/external-shell/shared-failures.md)

M1実機で起動・配列作成・関数定義を計測の外に置き、シェル内で繰り返す時間を比較した。出力のある組み込みでは表示内容と書き込み回数も別に確認した。角括弧の2種類は同じ200件を返す。ローカル変数80個は試作後もGNU Bashを超えて時間が掛かる。この追試の対象は4案で、43ケース全体の再測定やLinuxの測定は含まない。

<a id="priority-implementation"></a>

## November 27 · Repeated command completion and filtered history / 補完キャッシュと履歴の絞り込み

Native distribution builds compared with `06a998a`. The Mac PTY test used the real six-directory PATH and the four prefixes described below, rotating builds over 51 sessions. Ubuntu 24.04 x86-64 used six fixture directories, 2,031 entries and 41 sessions. Each Tab ends when the unique completed name and its trailing space appear. The table gives medians in milliseconds. [Linux samples, p95 and host details](https://github.com/sanohiro/tonari-shell/actions/runs/46010969786)

| Workload | M1 previous | M1 current | GNU Bash 5.3.20 | Linux previous | Linux current | Ubuntu Bash |
|---|---:|---:|---:|---:|---:|---:|
| First command-name Tab | 1.018 | 1.070 | 2.332 | 0.377 | 0.530 | 0.425 |
| Second Tab, a different command | 0.931 | 0.058 | 1.520 | 0.347 | 0.053 | 0.401 |
| Third Tab, a different command | 0.933 | 0.058 | 1.513 | 0.339 | 0.043 | 0.383 |
| Fourth Tab, first command again | 0.924 | 0.055 | 1.521 | 0.338 | 0.042 | 0.381 |
| Oldest Japanese history match, 100,000 entries | 0.572 | 0.460 | — | 0.253 | 0.136 | — |
| Query echo during history typeahead | 0.040 | 0.040 | — | 0.059 | 0.077 | — |

On M1, a separate string per entry with sorting took 1.225 ms on the first Tab. Sorting offsets into packed names took 1.187 ms. Scanning a packed list linearly on reuse took 1.097 ms on the first Tab and 0.077–0.083 ms afterwards. The release groups offsets by the first byte, preserves early exit on a cold lookup and bounds stored names per directory. Apple Bash 3.2.57 took 1.023 ms on the first Tab and 0.930–0.958 on the next three. The first Ubuntu Tab took 0.105 ms longer than Bash. The second Tab recovered the additional build cost on both machines.

On Ubuntu the older history match improved at p95 from 0.357 to 0.160 ms. During typeahead, query-echo p95 changed from 0.099 to 0.091 ms, while the selected-row median changed from 0.068 to 0.099 ms. Preparing additional substring searchers on every fill also increased the Linux typeahead median. The release uses the Unicode page index and retains the existing substring search for secondary terms. Reproduce with `tools/bench_completion.py PREVIOUS CURRENT --bash BASH --command-cache --runs 41` and `tools/bench_history_fields.py PREVIOUS CURRENT --entries 100000 --runs 31`. [Earlier Linux trial](https://github.com/sanohiro/tonari-shell/actions/runs/46010353235)

| Started-shell workload, 41 samples | M1 previous/current/Bash (ms) | Linux previous/current/Bash (ms) |
|---|---:|---:|
| 2,000 function definitions | 1.315 / 1.313 / 3.505 | 1.514 / 1.506 / 3.473 |
| 2,000 compound function redefinitions | 4.690 / 4.692 / 7.061 | 4.427 / 4.382 / 5.998 |
| 32 uncached PATH launches | 39.252 / 39.342 / 61.860 | 10.354 / 10.292 / 14.389 |
| 1,024 formatted prints | 1.557 / 1.532 / 4.158 | 2.073 / 2.046 / 3.070 |
| Numeric printf assignment | 1.339 / 1.342 / 5.228 | 1.280 / 1.275 / 3.896 |
| Symbolic umask query | 0.901 / 0.911 / 3.907 | 0.590 / 0.592 / 2.714 |

Linux compound definitions and uncached launches still took 73% and 72% of Bash time. The M1 whole-invocation control resolving a command 128 times after 16 missing PATH entries took 9.019/8.634/14.194 ms (previous/current/Bash). For 2,000 multiline functions passed via `-c`, the same comparison was 8.409/8.392/14.246 ms. The time difference for the latter was within sample variation. A symbolic umask trial replaced a heap-allocated output string and line writer with a bounded stack buffer and one write. On M1 this reduced the first corrected implementation from 1.050 to 0.960 ms in a paired run. The native CI suite `priority-review` runs the paired script workloads via `tools/bench_scripts.py --timing started`.

macOSの配布バイナリは1,748,544バイトから約1,765,100バイト、Linux x86-64の静的PIEは2,406,904から2,410,200バイトになった。初回Tabの追加コストと2回目からの短縮を別々に記録した。履歴ピッカーも、検索結果が見えるまでと、追加入力が表示されるまでを分けて計測した。

<a id="priority-review-06a998a"></a>

## November 27 · Command completion, filtered history and file reads / コマンド補完・履歴の絞り込み・ファイル入力

Apple M1, macOS 27.2.1, native distribution build of `06a998a`. The figures below are from local research builds. Linux pipe numbers in the engineering notes come from the earlier native Xeon experiment.

**Command-name Tab.** Each sample opened a fresh PTY with an empty home, `--noprofile --norc` and `INPUTRC=/dev/null`. The six PATH directories were `/opt/homebrew/bin:/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin`, containing 2,030 entries. In one session type the four prefixes below in order, wait for the prefix to echo, send Tab, and wait for the completed name and its trailing space. Use Ctrl-C to clear the line between completions. All four executables rotated over 31 sessions each. Elapsed milliseconds are median/p95.

| Prefix | Tonari | Name-cache trial | GNU Bash 5.3.20 | Apple Bash 3.2.57 |
|---|---:|---:|---:|---:|
| `sw_ver`, first Tab | 0.993/1.214 | 1.221/1.510 | 2.341/3.440 | 1.031/1.351 |
| `osacomp` | 0.932/1.127 | 0.044/0.111 | 1.532/1.902 | 0.969/1.237 |
| `xcode-selec` | 0.939/1.169 | 0.045/0.062 | 1.528/1.824 | 0.954/1.210 |
| `sw_ver`, repeat | 0.933/1.049 | 0.041/0.054 | 1.535/1.794 | 0.951/1.149 |

The trial sorted directory names on first use and searched by prefix on reuse. The live executable checks and PATH order were retained. Current Tonari took 61% of GNU Bash time on the three warm completions in this run. Populating the cache added 0.228 ms to the first Tab. This measurement covers unique matches on a warm filesystem. A separate PTY check warmed the directory, toggled executable permission, created and removed a symlink target, removed and restored directory read permission, and renamed an executable. Both builds returned the expected edited line on all ten Tabs.

**Filtered history.** A separate change in the same trial used the existing Unicode page flags and prepared the secondary term matchers once per fill. Run `python3 tools/bench_history_fields.py BASELINE TRIAL --entries 100000 --runs 31`. The driver types two terms, waits for the matching row and checks the accepted command. The oldest Japanese match went from 0.608/0.745 to 0.500/0.576 ms. A recent match went from 0.123/0.170 to 0.126/0.175 ms. During typeahead, the query echo was 0.057/0.076 and 0.057/0.073 ms. The distribution binaries measured 1,748,544 and 1,765,104 bytes respectively for baseline and the combined Tab/picker trial.

**Regular-file read.** An instrumented baseline running `while read -r a b c d` on 2,000 copies of `aaaa bbbb cccc dddd\n` (40,000 bytes) counted 2,001 position queries, 2,001 reads including EOF, 1,999 rewinds and 7,774,616 bytes returned by `read`. These are bytes delivered to the process through the kernel cache. The parent/child offset witness is in the [engineering notes](engineering-notes.md).

In an uninstrumented trial each builtin started with a 256-byte read and could grow to 4 KiB within that call. For timing, start each shell, wait for its ready marker, then release it to count four-field rows in a warm file. Verify the count from the running shell. Each row below is the median/p95 of 31 rotating trials after three warmups. The long-row case had 16,377 ASCII characters in the first field followed by ` b c d\n`.

| Workload | Tonari | 256-byte first read | GNU Bash 5.3.20 | Apple Bash 3.2.57 |
|---|---:|---:|---:|---:|
| 2,000 × 20-byte rows | 5.264/6.762 | 5.143/5.883 | 9.779/10.385 | 9.123/10.463 |
| 256 × 16 KiB rows | 1.889/2.078 | 2.147/2.534 | 76.438/79.817 | 56.600/58.919 |

**Parser counts.** Instrumenting the outer source-line map construction, `Reader::new` and the function source-name allocation distinguished the same 2,000 definitions written as one line each or three lines each. The body was `if test -n "$1"; then :; else :; fi` and the last command invoked the last function. Direct files built the outer map 0 and 2,000 times respectively, and constructed 2,001 readers in each case. Sourcing the files gave the same map counts and one extra reader. Both file entry points reused the source name for all 2,000 functions. Passing the same text via `-c` allocated the fallback source name 2,000 times for either layout. Counts came from a debug build and were kept separate from release timings.

実機の端末で、初回の Tab、同じセッションでの別候補・同一候補、履歴での古い一致・近い一致・入力中の表示を個別に計測した。ファイルの `read` は行の長さによって先読み量の影響が逆転した。関数定義の行番号表は、スクリプトの行構成と読み込み方で構築回数が変わる。

<a id="startup-journal-launch"></a>

## November 27 · Journal reads, first search and process launch / 履歴先読み・初回検索・プロセス起動

Native distribution builds compared with `0ec497f`. Startup used warm filesystem caches and a fresh PTY with profiles and rcfiles disabled. The startup driver alternates shells, checks that the first typed character reaches the editor and verifies the journal size after the run. Apple M1 on macOS 27.2.1 used 81 samples against GNU Bash 5.3.20. Ubuntu x86-64 used 61 samples against its system Bash. First search times include sending the query through to its visible result. The miss includes pressing Enter and verifying the unchanged command. All times below are medians in milliseconds. [Linux run and syscall traces](https://github.com/sanohiro/tonari-shell/actions/runs/45989338025)

| Workload | Mac before | Mac after | Linux before | Linux after |
|---|---:|---:|---:|---:|
| First prompt, empty history | 3.399 | 3.359 | 0.533 | 0.520 |
| First prompt, 4 MiB journal | 4.332 | 4.297 | 2.234 | 1.950 |
| First prompt, 8 MiB journal | 4.348 | 4.255 | 2.046 | 1.883 |
| First echo, 4 MiB journal | 0.045 | 0.045 | 0.045 | 0.045 |
| Japanese Ctrl-R, oldest of 260,000 mostly ASCII entries | 0.868 | 0.790 | 0.522 | 0.420 |
| Japanese query absent from the same history | 1.522 | 1.188 | 1.717 | 1.048 |

The empty-history Bash controls took 8.572 ms on M1 and 1.104 ms on Linux. A separate 61-sample M1 run with Apple Bash 3.2.57 took 3.158 ms before, 3.016 ms after and 3.671 ms for Apple Bash. With a 4 MiB journal that repeat took 3.926 and 3.994 ms. The Mac journal startup differences were within run-to-run variation. On the 100,000-entry Japanese hit, the M1 medians were 0.210 ms before, 0.218 ms after and 0.723 ms for GNU Bash. The index helps when whole pages contain only ASCII. The 260,000-entry mixed-language M1 control took 3.407 and 3.444 ms.

The Linux 4 MiB trace went from 33 reads to 17, including the inputrc read. Lazy Unicode classification increased first Japanese search time from 0.103 to 0.190 ms on one Linux runner. Retaining only 256 KiB for large journals increased the M1 260,000-entry miss from 1.591 to 2.488 ms. A 2 MiB indexed tail took 1.800 ms against 1.520 ms in its paired control. [Lazy index](https://github.com/sanohiro/tonari-shell/actions/runs/45987414630) · [Short tail](https://github.com/sanohiro/tonari-shell/actions/runs/45988506229)

Combining bracketed-paste enable and the prompt reduced two writes to one but placed the enable after the journal reads. Keep paste available throughout prefetch. Reusing the home inputrc's file size saved one fstat. On Linux the user-inputrc prompt took 0.605 ms before the combined trial and 0.612 ms after. Checking for PS1 and HISTFILE during the initial environment scan also showed no clear gain with 512 extra variables (0.835 and 0.832 ms). Explicit `-i` saved two tty ioctls. Preserve the checks after startup files and inherited ignored signals. [Combined trial and traces](https://github.com/sanohiro/tonari-shell/actions/runs/45987874754)

Removing the standard-library command launcher reduced the M1 release from 191 to 182 undefined symbols and from 1,782,096 to 1,748,544 bytes. The Linux static PIE went from 2,443,640 to 2,406,904 bytes with anonymous-file capture included. On M1, 32 unredirected external `cat /dev/null` commands with hashing disabled took 38.402 ms before, 37.833 ms after and 58.156 ms in GNU Bash 5.3.20. On Linux the same workload took 16.907, 17.082 and 22.533 ms. This Linux run reached 76% of Bash time and missed the two-thirds target.

For 128 current-shell substitutions with nonliteral output, the named `mkstemp` prototype on M1 took 18.380 ms against 17.319 ms for the original `tmpfile` implementation. Keep the macOS implementation. On Linux, opening an anonymous regular file with `O_TMPFILE` took 4.877 ms against 8.484 ms for the original. The trace shows the original opening and unlinking a name on each capture. Unsupported filesystems retain the existing fallback. Ubuntu's system Bash predates this syntax. The corresponding M1 GNU Bash 5.3.20 control took 21.214 ms against 17.978 ms in Tonari. [Linux capture trace and timings](https://github.com/sanohiro/tonari-shell/actions/runs/45989750314)

Linux では 4 MiB の読み込み回数が半減し、初回打鍵の中央値を保てた。Mac の履歴あり起動にはばらつきがあり、26万件の古い履歴を日本語で検索する場合に差が出た。比較には下記のコマンドを使う。大きな履歴は Tonari 固有のジャーナルで、Bash の検索比較では同じコマンドを Bash の履歴ファイルにも用意する。

```sh
python3 tools/bench_startup.py BASELINE CURRENT --bash BASH --runs 61
python3 tools/bench_editor_input.py BASELINE CURRENT BASH --entries 260000 --case Ctrl-R --case Miss --runs 41
python3 tools/bench_scripts.py CURRENT --previous BASELINE --bash BASH --case uncached-path-spawn --case current-shell-file-capture --timing started --runs 41
```

<a id="startup-review-0ec497f"></a>

## November 27 · First prompt and first input / 初回プロンプトと初回入力

Apple M1, macOS 27.2.1, native releases, Tonari `0ec497f`. Each PTY child timestamped immediately before exec. The parent waited for a marker at the end of the prompt, typed `Z`, timed its visible echo and used that character in an assignment to verify that the editor consumed it. The shells ran with `--noprofile --norc -i`, a temporary home, `LC_ALL=C`, `TERM=xterm-256color`, `INPUTRC=/dev/null` and the default history path. Each row reports the median of 61 interleaved warm samples after four warmups.

| First prompt, empty history (ms) | Tonari | Apple Bash 3.2.57 | GNU Bash 5.3.20 |
|---|---:|---:|---:|
| Literal prompt | 2.851 | 3.177 | 7.207 |
| Add username (`\u`) | 3.926 | 3.135 | 7.218 |
| Host, directory and prompt sign (`\h:\w\$`) | 2.866 | 3.185 | 7.426 |
| Username, host, directory and prompt sign | 3.938 | 3.153 | 7.449 |

All three shells displayed the OS account when `USER` and `LOGNAME` contained a different name. The first character echoed in 0.028–0.029 ms on Tonari across the four prompts.

Two separate trials used Tonari's own journal. In the first trial the prototype removed the call to `history.prepare_search` before drawing. In the second, the prototype moved it after drawing, waited up to 8 ms for input first and checked for queued input between 64 KiB reads. Each trial ran alongside the unmodified release. Search times run from sending Ctrl-R and the query through the display of the oldest matching entry in 100,000 records (31 samples).

| Workload (ms) | Original | Remove prefetch | Original in second trial | Prefetch after idle |
|---|---:|---:|---:|---:|
| First prompt, 4 MiB journal | 3.907 | 3.159 | 3.547 | 2.921 |
| First character echo, 4 MiB journal | 0.031 | 0.027 | 0.026 | 0.029 |
| Immediate oldest-entry search | 0.520 | 0.918 | 1.123 | 1.968 |

The first search trial used the escaped-entry fixture. The second used plain entries and explicitly sent the query as soon as the prompt appeared. The 8 ms prototype also increased the 95th percentile for a keystroke sent 8 ms after the prompt from 0.124 to 1.586 ms in this run. Both prototypes were evaluated on a warm filesystem. These trials did not measure cold storage or Linux.

4 MiB の履歴ではどちらの試作も表示が早まった。表示直後の Ctrl-R は両方とも遅くなり、8 ms 待つ試作は先読み開始と重なった打鍵の応答にも影響した。履歴を使う起動では、表示時刻・最初の打鍵・最初の検索結果を個別に測る。空の履歴での比較には `python3 tools/bench.py CURRENT --compare-tonari previous BASELINE --bash /bin/bash --case prompt --runs 61`、履歴検索には `python3 tools/bench_history.py BASELINE TRIAL --escaped --entries 100000 --runs 31` を使える。前者は固定プロンプトと `HISTFILE=/dev/null` を使うため、上の表では各条件の PS1 と履歴を設定した。

<a id="helper-output-audit"></a>

## November 27 · Measurement helper failures / 計測ツールの失敗時の扱い

Apple M1, `cc -O2`, 101 interleaved median wall times in milliseconds. Each invocation includes process startup from the same Python parent. The helpers execute a fixed native workload and can be verified independently of the shell.

| Invocation | Original | Corrected |
|---|---:|---:|
| configure-clock /usr/bin/true, writable append log | 6.055 | 5.900 |
| oils-argv with two arguments | 3.774 | 3.847 |
| oils-printenv HOME | 3.442 | 3.487 |

The logging precondition and explicit stream flush change the result when output fails. Successful invocations keep the same data and exit status. 事前検査とバッファの書き出しは測定用実行ファイルに限定される。

The cumulative native Linux x86-64 probe compared the distribution build to 01901b2 and the runner's Bash. Its 35 script workloads checked their outputs in 41 samples. Times below are medians in milliseconds; the interactive row has 31 samples. [Native Linux artifacts](https://github.com/sanohiro/tonari-shell/actions/runs/45967483809)

| Linux workload | Before audit | After runtime fixes | Bash |
|---|---:|---:|---:|
| Here-string builtin read | 0.708 | 0.683 | 87.429 |
| Descriptor moves | 0.460 | 0.447 | 0.788 |
| External commands | 4.729 | 4.700 | 6.869 |
| Pipelines | 7.048 | 7.003 | 9.592 |
| Functions | 6.330 | 6.513 | 15.119 |
| Tab with 10,000 callback replies | 1.633 | 1.613 | 6.514 |

<a id="read-descriptor-audit"></a>

## November 27 · Read errors and traps / read のエラーとトラップ

Apple M1, Bash 5.3.20, 21 interleaved release medians in milliseconds after the ready handshake. Verify the final field, record or error status for each run. The first corrected build checks descriptor validity on all reads. The selected version lets an ordinary read perform that check itself, and waits on high-numbered descriptors using a sized fd_set.

| Workload | First correct on these inputs | Selected | Bash |
|---|---:|---:|---:|
| 512 reads on fd 7 | 1.507 | 1.422 | 3.504 |
| 512 timed reads on fd 7 | 1.774 | 1.791 | 3.828 |
| 512 zero-length reads on a closed fd, diagnostics redirected | 3.494 | 3.482 | 3.167 |
| mapfile, 512 records with a USR1 trap installed | 0.635 | 0.657 | 0.825 |
| mapfile, 512 records without a trap | 0.577 | 0.574 | 0.788 |

Create input with `yes abcd | head -512 >readlines`. Use `exec 7<readlines` then repeat `read -r -u7 x`, with or without `-t 1`. For the error case start with `x=keep` and repeat `read -n 0 -u7 x` on a closed fd. For mapfile run `mapfile -t a <readlines`, with or without `trap : USR1`. The closed-fd row includes 512 diagnostic emissions; the Bash control was faster on this error workload. 短い正常読み込みと異常時の診断を個別に測定した。

<a id="typed-loop-audit"></a>

## November 27 · Typed loops and options / ループ代入の監査

Apple M1, Bash 5.3.20, 21 interleaved release medians in milliseconds after the ready handshake in `tools/bench_scripts.py`. The optimized interpreter first tries updating an existing ordinary scalar in place. Values are checked after each sample.

| Workload | First correct | Optimized | Bash |
|---|---:|---:|---:|
| 6,000 integer for-loop assignments plus two expressions | 2.272 | 1.127 | 6.964 |
| 6,000 ordinary for-loop assignments | 1.690 | 1.061 | 6.081 |
| 600 getopts calls with integer option and OPTARG | 1.230 | 1.249 | 2.655 |
| 80 select assignments of an integer expression | 1.028 | 0.986 | 1.528 |

Use `declare -i n; for n in {1..6000} 010 n+1; do :; done; echo "$n"` for the integer loop. Omit the declaration and two final expressions for the plain loop. For getopts, set `a=7; declare -i o OPTARG` and repeat `OPTIND=1; getopts a: o -a3+4`. For select use `declare -i x; select x in 3+4; do break; done <<< 1` with the menu redirected to /dev/null. 正しい初回実装とも比較し、主に for の変数ごとの重複検索と文字列の再確保を削減した。

<a id="input-attributes"></a>

## November 27 · Input attributes / 入力先の属性

Apple M1, distribution builds and Bash 5.3.20, median milliseconds of 21 interleaved samples after a startup handshake. Each sample verifies the resulting count and values. The first corrected build uses per-record assignment for attributed arrays; the final build buffers case-converted records and recognizes canonical decimal integers before arithmetic parsing.

| Workload | First correct | Optimized | Bash |
|---|---:|---:|---:|
| mapfile, uppercase, 4,096 rows | 1.265 | 0.794 | 1.601 |
| mapfile, integer, 4,096 rows | 1.268 | 1.137 | 1.544 |
| read, seven integer fields, 180 iterations | 1.490 | 1.500 | 4.160 |
| mapfile, ordinary array, 4,096 rows | 0.613 | 0.617 | 1.082 |

Reproduce the workloads with `yes alpha | head -4096 >case-data`, `yes 51 | head -4096 >int-data`, then `declare -au a; mapfile -t a <case-data`, `declare -ai a; mapfile -t a <int-data`, or the first command without the declaration. For read, repeat `read -ra a <<< "123 456 010 a[1]+9 18 34 52"` on an integer array. Use the ready-handshake sampler in `tools/bench_scripts.py`.

整数読み込みでは途中の式が失敗する場合があるため、先に成功した代入を保持する。4,096行の整数配列は Bash の約74%の時間で、2/3 の目標には届かなかった。

<a id="static-audit-final"></a>

## 2026-11-27 · Full-source audit, cumulative comparison / 全走査前後の実測

All rows compare the same initial revision 5670567 with the final release code. Medians in milliseconds. Apple M1 used GNU Bash 5.3.20 and the native Ubuntu x86-64 runner used Bash 5.2.21. The interactive rows time a visible edit or selection in a PTY. Script timings start after the ready handshake. Bash has no equivalent for the deep history picker. M1 used 21 samples for history, 31 for Tab and expansions, 41 for launches and 81 for startup. Linux used 15 for history, 31 for Tab and 41 for scripts. A warm static Tab has ten samples per session.

| Host | Workload | Initial | Final | Bash |
|---|---|---:|---:|---:|
| M1 | ordered static Tab, warm | 0.169 | 0.031 | 26.076 |
| M1 | ordered callback Tab | 2.457 | 0.830 | 7.006 |
| M1 | deep history page | 36.379 | 12.277 | — |
| M1 | substitute-fixed-class | 24.136 | 0.480 | 0.926 |
| M1 | array-slice-dense | 9.069 | 0.519 | 20.339 |
| M1 | array-slice-reference | 9.093 | 0.524 | 20.310 |
| M1 | external-wide-argv | 70.921 | 70.594 | 85.564 |
| M1 | external-many-locals | 53.151 | 51.733 | 84.722 |
| M1 | external | 18.312 | 17.900 | 29.509 |
| M1 | pipeline | 21.686 | 21.699 | 34.787 |
| Linux | ordered static Tab, warm | 0.204 | 0.040 | 11.500 |
| Linux | ordered callback Tab | 5.471 | 1.624 | 6.466 |
| Linux | deep history page | 191.067 | 10.182 | — |
| Linux | substitute-fixed-class | 80.551 | 0.297 | 0.466 |
| Linux | array-slice-dense | 30.628 | 0.344 | 28.190 |
| Linux | array-slice-reference | 30.780 | 0.348 | 27.903 |
| Linux | external-wide-argv | 14.514 | 14.168 | 27.888 |
| Linux | external-many-locals | 17.997 | 16.055 | 24.950 |
| Linux | external | 4.666 | 4.649 | 6.691 |
| Linux | pipeline | 6.701 | 6.647 | 8.999 |
| M1 | exec to first prompt | 2.768 | 2.759 | 7.411 |

The callback fixture returns 10,000 distinct words in declaration order plus 313 repetitions. Time Tab through the visible common prefix and verify the edited line after a full redraw. On the immediately preceding release and the callback change alone, medians fell 2.384 → 0.831 ms on M1 and 5.099 → 1.619 ms on Linux. Run tools/bench_completion.py with --reply-list --runs 31. [Isolated native Linux callback run](https://github.com/sanohiro/tonari-shell/actions/runs/45956783316)

配布バイナリは初版との比較で M1 が 1,748,896 → 1,765,472 バイト、Linux static PIE が 2,430,104 → 2,433,272 バイト。補完の最初の Tab、p95、個別コマンドの直接 C 対照群、ホスト・ツールチェーンは Linux の成果物に収録した。 [Cumulative native Linux measurements](https://github.com/sanohiro/tonari-shell/actions/runs/45956914628)

<a id="shortlist-and-references"></a>

## 2026-11-27 · Reference slices, release layout and locale storage / 名前参照・配布サイズ

For 8,192 elements accessed through `declare -n`, the median for 32 three-member slices on M1 fell from 4.675 to 0.633 ms (Bash 21.331). On native Linux x86-64 it fell from 5.807 to 0.331 ms (Bash 22.296). Use `bench_scripts.py --case array-slice-reference --timing started` with 31 or 41 samples respectively. [Native Linux array run](https://github.com/sanohiro/tonari-shell/actions/runs/45955604175)

Eleven extra `inline(never)` attributes gave the same M1 file size, and 2,438,072 → 2,440,248 bytes on native Linux. On the M1 function workload the medians were 6.420 → 6.590 ms. On Linux they were 7.135 → 7.035 ms. The variant was dropped. In a separate M1 comparison an ordered vector for saved local bindings took 11.118 ms (previous 5.252, Bash 6.263) for eight functions each declaring 1,024 distinct names in descending order. [Linux outlining controls](https://github.com/sanohiro/tonari-shell/actions/runs/45955650980)

The shipped locale packing changes the Linux static PIE from 2,438,072 to 2,432,568 bytes. M1 stays at 1,765,472. For 2,000 German date formats in 41 interleaved trials, M1 median/p95 ms was 8.148/8.639 → 8.189/8.837 (Bash 21.968/23.261). Linux was 2.826/2.876 → 2.745/2.783 (Bash 8.964/9.086). The Linux suite exercised 336 Tonari locales and directly paired seven installed Bash locales across 31 directives and three epochs. 配布版は従来と同じ案1A。336ロケールのうち Bash と直接比較できた7件に差分はなかった。 [Linux format checks and release sizes](https://github.com/sanohiro/tonari-shell/actions/runs/45956113287)

<a id="array-static-audit"></a>

## 2026-11-27 · Indexed slices and associative iteration / 配列の切り出しと列挙

Native release medians/p95 in ms. Compare the immediately preceding release to the new release and Bash. M1 used Bash 5.3.20 and 31 samples. Linux x86-64 used Bash 5.2.21 and 41. Run `tools/bench_scripts.py CURRENT --previous PREVIOUS --bash BASH --timing started --runs 31` with the cases below. The driver populates the arrays before its ready signal.

| Host and workload | Previous | Current | Bash |
|---|---:|---:|---:|
| M1, array-slice-dense | 9.006/9.031 | 0.501/0.511 | 20.261/20.371 |
| M1, array-slice-sparse | 9.693/9.762 | 0.511/0.606 | 20.028/20.472 |
| M1, array-index-fields | 5.849/6.122 | 1.994/2.159 | 33.541/34.434 |
| M1, array-assoc-order | 8.514/8.987 | 2.536/2.711 | 16.069/16.159 |
| M1, array-assoc-small | 0.707/0.782 | 0.712/0.773 | 1.956/2.053 |
| Linux x86-64, array-slice-dense | 30.751/30.988 | 0.330/0.356 | 28.083/28.562 |
| Linux x86-64, array-slice-sparse | 32.001/32.557 | 0.360/0.415 | 24.950/25.290 |
| Linux x86-64, array-index-fields | 18.477/18.731 | 5.288/5.419 | 34.400/34.876 |
| Linux x86-64, array-assoc-order | 8.243/8.454 | 3.801/3.866 | 12.620/12.728 |
| Linux x86-64, array-assoc-small | 0.412/0.436 | 0.412/0.448 | 1.238/1.290 |

The slice cases request three members near the end of an 8,192-element array, 32 times. The sparse array has a hole between every two occupied indices. The key tests verify all printed fields and their order. Indexed keys are enumerated eight times, 768 associative keys 24 times and four associative keys 240 times. 8,192件の数値キーを一旦ひとつのバッファに書く試作は M1 で 4.739 ms、引用したキーを直接引数にする実装は同じ計測で 2.020 ms だった。

Release size for this change was 1,765,456 → 1,765,472 bytes on M1 and 2,446,872 → 2,439,384 on Linux. Across all five audit changes the increase was 16,576 and 9,280 bytes respectively. M1 exec to first prompt, before all five changes / final / Bash, was 2.761/2.932 / 2.634/2.843 / 7.331/7.566 ms (median/p95 per binary). [Native Linux measurements](https://github.com/sanohiro/tonari-shell/actions/runs/45954023557)

<a id="picker-static-audit"></a>

## 2026-11-27 · Ordered completion and deep history / 順序付き補完と履歴

`tools/bench_completion.py CURRENT PREVIOUS --bash BASH --nosort --reuse-words --runs 31`. The PTY waits for the completed suffix and verifies the entire input after a redraw. The list contains 10,000 terms in mixed declaration order and 79 duplicates. Each shell handles 12 different prefixes per session. Median/p95 ms.

| Host and Tab | Previous | Current | Bash |
|---|---:|---:|---:|
| M1, first | 0.181/0.215 | 0.044/0.061 | 27.437/28.202 |
| M1, second | 0.169/0.187 | 0.038/0.056 | 27.020/27.483 |
| M1, warm | 0.170/0.191 | 0.030/0.045 | 27.054/27.763 |
| Linux, first | 0.207/0.234 | 0.055/0.063 | 11.964/12.288 |
| Linux, second | 0.198/0.213 | 0.041/0.057 | 11.127/11.453 |
| Linux, warm | 0.193/0.217 | 0.039/0.061 | 11.217/11.528 |

`tools/bench_history_fields.py CURRENT PREVIOUS --deep-page --entries 100000`. After 128 distinct matches, time the Down key until the next distinct command appears past 100,000 duplicate journal rows. Accept the selection and verify the draft. M1 used 21 samples and Linux used 15. This picker is specific to Tonari.

| Host | Previous | Current |
|---|---:|---:|
| M1 | 38.542/39.220 | 13.353/14.146 |
| Linux | 95.395/95.670 | 10.157/10.279 |

Release sizes were 1,765,440 → 1,765,456 bytes on M1 and 2,438,712 → 2,446,872 bytes for Linux static PIE. The sorted-list control uses `--reuse-words` with the default registration order. 初回・2回目・ウォーム時を別々に測定し、参照する索引を作る費用も含めた。 [Native Linux controls](https://github.com/sanohiro/tonari-shell/actions/runs/45952891766)

On M1, comparing all four changes to `5670567`, `-c :` took 2.780 → 2.756 ms (Bash 7.560). From exec until the first prompt the medians were 3.168 → 3.134 ms (Bash 8.196). A repeat with 81 interleaved samples from an already-running shell measured ordinary external commands at 20.038 → 20.326 ms (Bash 33.934), commands with an environment override at 21.114 → 20.985 ms (Bash 33.599), and pipelines at 24.836 → 25.020 ms (Bash 39.412).

補完はキー送信から補完文字が端末に現れるまで、履歴は次の異なる候補が表示されるまでを測った。通常の外部起動やパイプは、Mac では変更前からの短縮が一貫して見られなかった。Linux でも OS が時間の大半を占めるケースがある。たとえば同じランナーで、通常の外部起動は Tonari 4.682 ms・直接 C 4.735 ms・Bash 6.796 ms、パイプは順に 6.829・6.692・9.192 ms だった。 [Linux control workloads](https://github.com/sanohiro/tonari-shell/actions/runs/45951891199)

<a id="bounded-parameter-globs"></a>

## 2026-11-27 · Fixed-width substitution and trim / 変数置換と切り詰め

Median/p95 ms on M1, 31 interleaved native release samples against the preceding sparse-environment release and GNU Bash 5.3.20. `tools/bench_scripts.py CURRENT --previous PREVIOUS --bash BASH --timing started --runs 31` with the named cases. The replacement cases verify the full result across 128 matches. The trim case removes both ends of a 2,058-byte scalar 32 times.

| Workload | Previous | Current | Bash |
|---|---:|---:|---:|
| substitute-fixed-width | 54.367/55.847 | 0.506/0.570 | 0.874/1.068 |
| substitute-fixed-class | 24.132/26.551 | 0.575/0.671 | 1.014/1.149 |
| trim-fixed-width | 19.103/20.431 | 0.551/0.616 | 7.171/7.387 |
| substitute-class | 2.941/3.135 | 2.931/3.106 | 5.399/5.552 |
| strings | 4.849/5.061 | 4.687/4.906 | 10.052/10.576 |

The native runner includes the three new cases in `probe`. The existing single bracket and ordinary path string cases serve as controls. 文字数に上限を付けた最初の M1 試作は疑問符の置換で 0.666 ms だった。ASCII の比較で文字ごとの C 文字列生成も省いた。

The first bounded implementation on Linux x86-64 took 0.477 ms for bracket replacement (Bash 0.447 ms) and 0.229 ms for question marks (Bash 0.319 ms). Following that result, the ASCII global replacement scans byte slices directly, class matching skips the star backtracking loop when width is fixed, and the replacement template is inspected once per expansion. [First Linux run](https://github.com/sanohiro/tonari-shell/actions/runs/45950300521)

On Linux the streaming bracket replacement reached 0.284 ms (previous 80.756, Bash 0.460). The question-mark case still took 0.228 ms versus 0.325 for Bash, 11 µs above the target. A further pass tests the literal span between leading/trailing wildcards and directly consumes single-character replacements. The UTF-8 throughput control replaces 3,072 scalars 16 times. [Streaming Linux run](https://github.com/sanohiro/tonari-shell/actions/runs/45950987058)

Final native median/p95 ms for the width, streaming and single-scalar changes together. Native M1 used 31 samples and native Linux x86-64 used 41. The single-scalar case uses UTF-8 and checks the complete output length after replacing 49,152 scalar values.

| Host and workload | Previous | Current | Bash |
|---|---:|---:|---:|
| M1 substitute-fixed-width | 56.150/57.281 | 0.530/0.623 | 0.913/1.057 |
| M1 substitute-fixed-class | 25.279/26.111 | 0.605/0.749 | 1.091/1.398 |
| M1 trim-fixed-width | 19.512/20.444 | 0.619/0.784 | 7.309/7.779 |
| M1 substitute-single-scalar | 1.121/1.278 | 0.537/0.701 | 957.374/997.943 |
| Linux substitute-fixed-width | 47.837/48.199 | 0.235/0.270 | 0.341/0.363 |
| Linux substitute-fixed-class | 81.461/81.800 | 0.294/0.331 | 0.466/0.497 |
| Linux trim-fixed-width | 17.297/17.552 | 0.204/0.243 | 3.204/3.250 |
| Linux substitute-single-scalar | 2.167/2.233 | 0.184/0.233 | 1134.761/1163.237 |

[Final Linux parameter expansion run](https://github.com/sanohiro/tonari-shell/actions/runs/45951891199)

<a id="sparse-environment"></a>

## 2026-11-27 · Launches with private variables / シェル内変数の多い起動

`python3 tools/bench_scripts.py CURRENT --previous PREVIOUS --bash BASH --timing started --runs 41 --case external-many-locals --case external-env --case arithmetic --case functions`. The ready handshake excludes setup of 8,192 private variables. Each timed script launches `printenv` 48 times and the driver verifies all 48 values. Median/p95 ms.

| 48 external launches | Previous | Sparse name index | Bash |
|---|---:|---:|---:|
| M1 | 59.235/65.737 | 57.292/60.664 | 92.425/107.041 |
| Linux x86-64 | 20.115/21.311 | 18.404/19.849 | 27.314/29.324 |

With 32 exported keys the medians were 25.557 → 25.499 ms on M1 and 6.260 → 6.280 ms on Linux. The M1 arithmetic control took 3.836 → 4.016 ms and function calls took 6.987 → 7.168 ms. Linux reached 0.674 of Bash time for the 48 launches. M1 の配布バイナリは 1,748,896 → 1,748,912 バイト、Linux の静的 PIE は 2,428,440 → 2,431,576 バイト。 [Native Linux measurements](https://github.com/sanohiro/tonari-shell/actions/runs/45948451490)

The first index build exposed a scalar arithmetic regression. Two invalidation variants still cost 2–5% on the M1 loop. The final implementation formats an integer directly into a stack buffer with `itoa` and reuses the existing shell string. In 41 interleaved M1 samples, median times (previous → final, Bash) were 3.850 → 3.762 ms (15.900) for arithmetic, 3.352 → 3.252 ms (13.658) for a changing loop bound, 6.358 → 6.314 ms (17.582) for functions and 60.495 → 57.240 ms (91.878) for the sparse environment. macOS の配布サイズとリンク先は最初の候補と同じ。

Final native Linux medians (previous → final, Bash) were 28.644 → 25.559 ms (36.187) for 48 launches, 3.550 → 3.285 ms (19.126) for arithmetic, 3.096 → 2.885 ms (17.035) for a changing loop bound and 8.181 → 7.977 ms (23.492) for functions. The final static PIE is 2,431,768 bytes. [Linux run with decimal formatting](https://github.com/sanohiro/tonari-shell/actions/runs/45949317136)

<a id="packed-argv"></a>

## 2026-11-27 · External argument storage / 外部起動時の引数

`python3 tools/bench_scripts.py CURRENT --previous PREVIOUS --bash BASH --case external-wide-argv --timing started --runs 41`. Each shell expands 4,096 numbers, an empty string and Japanese text for 12 external `/bin/echo` launches. The driver checks the complete final output. Median/p95 ms against `5670567`.

| Host | Previous | Packed argv | Bash |
|---|---:|---:|---:|
| Apple M1 | 76.754/81.118 | 76.726/84.184 | 94.523/99.835 |
| Linux x86-64 | 14.902/15.175 | 14.446/14.736 | 28.864/29.590 |

M1 remains above the two-thirds target on this workload. Release sizes were 1,748,896 bytes for both M1 builds and 2,430,104 → 2,428,440 bytes for static Linux PIE. Mac の通常起動、パイプ、コマンド置換は旧版と同水準。 [Linux controls and host](https://github.com/sanohiro/tonari-shell/actions/runs/45947076665)

<a id="external-command-underscore"></a>

### November 29 · Child executable path / 子プロセスに渡す起動パス

Apple M1, macOS 27.2.1, native Cargo release, GNU Bash 5.3.20. Seven interleaved samples in an isolated HOME with `LC_ALL=C`. Times are medians in ms. Startup samples average 18 fresh processes. For throughput the shell exported the variables, wrote a readiness line and waited on stdin before the timer started. Each loop launched 80 `/usr/bin/true` processes. The last row alternated it with a symlink to the same executable and supplied the same prefix assignment each time.

| Operation | 390bf32 | Updated | Bash |
|---|---:|---:|---:|
| `-c :` | 4.087 | 4.063 | 9.057 |
| `-c /usr/bin/true` | 5.402 | 5.366 | 10.469 |
| 80 launches | 91.272 | 89.830 | 159.512 |
| 80 launches after 256 distinct exports | 97.184 | 96.845 | 169.630 |
| 80 alternating paths after 256 exports | 100.005 | 99.389 | 184.225 |

The 80-launch ranges were 89.230–109.389 ms before and 88.631–94.249 ms after. The first correct version rewrote the path bytes on every launch and took 91.284 ms (89.314–96.797) on that row. Reusing the existing entry when the path matches removes 79 rewrites. The timing ranges overlap. The ordinary M1 release measured 2,478,448 bytes before and 2,478,416 after. Run `python3 tests/shell.py target/release/tonari ShellTests.test_external_command_sets_child_underscore_to_its_selected_path` with `REFERENCE_BASH` set to the reference executable to reproduce the behavior check.

<a id="editor-binding-starts"></a>

## 2026-11-27 · Configured key sequences, editing and undo / キーバインドと編集

Native release latency from input until the expected edit was visible, median/p95 in ms. The 256-binding fixture verifies the complete buffer after typing 3,073 ASCII bytes or 2,926 UTF-8 bytes. M1 used Bash 5.3.20 with 41 burst and 31 edit samples. Linux x86-64 used Bash 5.2.21 with 31 burst and 15 single-CPU edit samples.

| Host and operation | Previous | Current | Bash |
|---|---:|---:|---:|
| M1, ASCII typeahead | 1.951/2.451 | 1.680/1.964 | 5.472/6.565 |
| M1, UTF-8 typeahead | 1.921/2.658 | 1.653/2.413 | 5.528/6.759 |
| M1, append | 0.029/0.079 | 0.029/0.068 | 0.743/1.443 |
| M1, overwrite | 0.104/0.272 | 0.098/0.202 | 3.554/5.511 |
| M1, kill and yank | 0.095/0.379 | 0.098/0.593 | 3.909/6.341 |
| M1, IME at head | 0.073/0.119 | 0.074/0.268 | 1.531/1.945 |
| M1, Alt-. many | 0.060/0.165 | 0.054/0.089 | 0.369/0.947 |
| M1, Undo + type into 1 MiB line | 0.038/0.098 | 0.035/0.074 | 29.863/41.001 |
| Linux, ASCII typeahead | 2.644/2.926 | 2.422/2.722 | 7.837/8.778 |
| Linux, UTF-8 typeahead | 2.777/2.801 | 2.584/2.599 | 8.467/8.542 |
| Linux, one CPU, Alt-. many | 0.060/0.066 | 0.061/0.083 | 0.491/0.552 |
| Linux, one CPU, Undo + type into 1 MiB line | 0.077/0.089 | 0.079/0.087 | 11.590/14.960 |

Both Tonari releases registered all 256 bindings. A 61-sample M1 trial of checking the first-byte index a second time during full sequence lookup yielded 0.039 → 0.041 ms for character motion and 0.096 → 0.098 ms for overwrite. Only callers that need the single-byte answer use the index. PTY の長い入力では双方向の読み書きを進め、描画待ちと入力待ちが互いを塞がないようにした。計測は `tools/bench_editing.py --binding-bursts`、`tools/bench_edit_actions.py`、`tools/bench_completion.py --callback` で再現できる。Linux 静的 PIE は 2,429,560 → 2,430,104 バイト、M1 は 1,748,896 バイト。 [Native Linux results for 73741c2](https://github.com/sanohiro/tonari-shell/actions/runs/45944681080)

<a id="shell-child-state"></a>

## 2026-11-27 · Shell child setup, traps and wait / 子プロセスとシグナル

Started-shell medians in ms for `46bbbdb` and `e784e9c`. M1 used 31 interleaved samples with Bash 5.3.20, Ubuntu x86-64 used 41 with Bash 5.2.21. The job-control and trap witnesses on Linux ran against Bash 5.3.9.

| Host and workload | Previous | Current | Bash |
|---|---:|---:|---:|
| M1, pipeline | 26.607 | 26.469 | 43.365 |
| M1, external command substitutions | 22.937 | 23.255 | 37.923 |
| M1, background subshell and wait | 20.761 | 20.603 | 25.449 |
| M1, redirected subshells | 89.793 | 87.820 | 100.896 |
| Linux, pipeline | 7.066 | 6.937 | 9.360 |
| Linux, external command substitutions | 5.390 | 5.332 | 8.792 |
| Linux, background subshell and wait | 3.980 | 3.991 | 8.091 |
| Linux, redirected subshells | 17.650 | 17.609 | 29.947 |

Linux の独立した21回のシグナル計測は、`trap-signal` が Bash / 新版 / 旧版の順に 12.009 / 6.031 / 6.005 ms、`child-trap-wait` が 64.936 / 53.119 / 52.539 ms。M1 の `managed-background-spawn` の2回の計測では Bash が終了値 0 と期待どおりの標準出力を返したが、標準エラーを出したため集計から除外した。再試行で捉えた診断は `child setpgid … Operation not permitted`。Linux では同じ検証を通過した。配布物は M1 が 1,748,896 バイト、Linux が 2,427,512 → 2,429,560 バイト。 [Native Linux measurements](https://github.com/sanohiro/tonari-shell/actions/runs/45943578012)

<a id="word-grammar-readers"></a>

## 2026-11-27 · Word and grammar readers / 語と構文の解析

Started-shell medians in ms for `772d8f5` and `82e9ded`. M1 used 41 interleaved samples with Bash 5.3.20, Ubuntu x86-64 used 61 for functions with Bash 5.2.21.

| Host and workload | Previous | Current | Bash |
|---|---:|---:|---:|
| M1, arithmetic loop with changing bound | 3.283 | 3.210 | 13.218 |
| M1, regex | 1.617 | 1.616 | 7.059 |
| M1, character class substitution | 2.837 | 2.814 | 5.239 |
| M1, case with character classes | 3.470 | 3.711 | 6.119 |
| M1, changing eval | 2.051 | 2.041 | 6.639 |
| M1, redefine 2,000 distinct compound bodies | 4.510 | 4.583 | 6.766 |
| Linux, redefine 2,000 distinct compound bodies | 4.338 | 4.405 | 5.955 |
| Linux, function definitions | 1.494 | 1.483 | 3.416 |
| Linux, function redefinitions | 0.615 | 0.601 | 2.112 |

The compound case exceeded two thirds of Bash on both hosts. A separate 61-sample M1 trial of reusing a thread-local newline buffer yielded 4.560 → 4.535 ms for compound definitions and 2.036 → 2.067 ms for changing eval. The release omits that pool. macOS のサイズは 1,748,896 バイト、Linux の静的 PIE は 2,434,776 → 2,427,512 バイト。 `tools/bench_scripts.py --timing started` で再測定できる。 [Native Linux results](https://github.com/sanohiro/tonari-shell/actions/runs/45941917002)

<a id="history-editor-input"></a>

## 2026-11-27 · History search and terminal editing / 履歴検索と行編集

Interleaved native release medians in ms. M1 compares `dc568dd` and `92f10e8` with Bash 5.3.20. Editor trials verify the resulting buffer or selected command.

| M1 workload | Previous | Current | Bash |
|---|---:|---:|---:|
| Select the final word from a 64 KiB event 300 times (31 runs) | 5.052 | 4.592 | 25.535 |
| Append to a 64 KiB line (25) | 0.022 | 0.021 | 0.695 |
| Insert near the start of that line (25) | 0.062 | 0.059 | 2.682 |
| Insert a Japanese UTF-8 sequence at the start (25) | 0.065 | 0.065 | 1.473 |
| Filter 20,000 filenames down to a late match (21) | 0.091 | 0.085 | — |
| Show an old match in 100,000 history entries (15) | 0.525 | 0.517 | — |

On M1, 3,073 bytes of ASCII typeahead took 1.552/1.569/1.563/5.050 ms (previous/first refactor/direct append/Bash, 31 runs). UTF-8 typeahead took 1.486/1.505/1.493/4.836 ms. Direct append removes a scratch copy with comparable latency. The distribution binary stayed at 1,748,896 bytes.

Linux x86-64 の静的 PIE は 2,439,640 → 2,434,776 バイト。CPU を一つに固定して履歴100万件の古い候補が見えるまで 4.649 → 4.633 ms。10万件の Ctrl-R は Tonari 0.119 ms、Bash 0.700 ms。2万件のファイル候補の遅い位置にある一致は 0.165 → 0.177 ms だった。`tools/bench_scripts.py` の `history-long-event-word`、`tools/bench_editing.py --size 65536`、`tools/bench_picker.py`、`tools/bench_history_fields.py` で再測定できる。 [Linux results, including single-CPU and p95](https://github.com/sanohiro/tonari-shell/actions/runs/45941002331)

<a id="declaration-transform"></a>

## 2026-11-27 · Declaration transforms / 宣言属性と配列展開

Interleaved release medians in ms. On M1, the first implementation and the final implementation produce the same result on the timed valid reference chain. Each of 2,000 iterations expands an array declaration, its key/value fields and the quoted pairs.

| Workload | First fix | Final | Bash 5.3.20 |
|---|---:|---:|---:|
| M1 nameref transforms | 9.436 | 9.140 | 22.531 |
| M1 declaration word boundaries | 6.116 | 6.047 | 15.187 |
| M1 scalar declaration transform | 5.829 | 5.983 | 14.952 |
| M1 temporary binding and local declaration | 11.359 | 11.235 | 39.251 |
| M1 array declaration and printing | 10.283 | 10.328 | 17.463 |

`python3 tests/compat/source_review.py BASH CURRENT --first FIRST_FIX --case nameref-transform --runs 31`. On native Linux x86-64 (21 samples), the reference transforms took 5.885 ms with the fix and 17.452 ms with Bash. The old implementation returned empty key/value fields, so its timing for that case measures less work. The working prefix declaration workload took 10.096/9.817/43.354 ms (previous/current/Bash). M1 の配布サイズは変更前後とも 1,748,896 バイト。Linux の静的 PIE は 2,441,400 → 2,439,640 バイト。 [Linux samples](https://github.com/sanohiro/tonari-shell/actions/runs/45939931495)

<a id="script-read-state"></a>

## 2026-11-27 · Incremental script state / 入力経路の共通化

Release medians in milliseconds after shell startup. Each row checks its script output. The M1 distribution binaries were both 1,748,896 bytes. The Linux x86-64 static PIE changed from 2,441,656 to 2,441,400 bytes.

| Host and case | Previous | Current | Bash |
|---|---:|---:|---:|
| M1, 2,000 multiline evals | 3.087 | 3.122 | 9.804 |
| M1, 2,000 compound function redefinitions | 4.589 | 4.608 | 6.877 |
| Ubuntu x86-64, 2,000 distinct function definitions | 2.023 | 1.954 | 5.629 |
| Ubuntu x86-64, 2,000 compound function redefinitions | 5.826 | 5.707 | 8.552 |

M1 は Bash 5.3.20 で各71回、Linux は Bash 5.2.21 で各61回の交互測定。複合関数の再定義は両環境とも Bash 比 0.67 前後。実装の境界を整理した変更であり、M1 での短縮は観測していない。`tools/bench_scripts.py CURRENT --previous PREVIOUS --bash BASH --timing started --case eval-multiline --case function-compound-redefinitions --runs 71` reproduces the M1 comparison. [Linux run and raw results](https://github.com/sanohiro/tonari-shell/actions/runs/45938507112)

<a id="shared-shell-rules"></a>

## 2026-11-27 · Shared parsing and terminal input / 共通化後の測定

Apple M1, distribution releases `62206db` and `9ae5ff0`, GNU Bash 5.3.20. Times are interleaved medians in milliseconds. The script workloads start timing after the interpreter is ready (23 samples). PTY workloads measure visible output and check the resulting completion or command.

| M1 workload | Previous | Current | Bash |
|---|---:|---:|---:|
| 10,000 registered words, unique static match (21 samples) | 0.183 | 0.185 | 28.052 |
| 10,000 registered words, unique dynamic match (21) | 0.406 | 0.400 | 3.964 |
| Display and verify all 10,000 filenames (15) | 12.652 | 12.621 | 83.575 |
| Paste into a 1 MiB line (31) | 0.127 | 0.127 | 12.649 |
| Exec to first prompt (61) | 2.764 | 2.682 | 7.388 |
| Arithmetic loop with variable bound | 3.190 | 3.114 | 13.252 |
| External command substitutions | 18.125 | 18.117 | 28.517 |
| Pipeline | 21.489 | 21.403 | 33.327 |
| Background subshell and wait | 18.192 | 17.944 | 21.902 |

Under LC_ALL=POSIX, 4,096 calls to `printf -v v '%.2f' 123` took 2.923 ms before refactoring, 3.111 ms when the shared lookup performed a binary search, and 2.916 ms after restoring the direct POSIX index (Bash 9.387 ms, 41 interleaved samples after startup). Under C, the same four values were 2.904/2.890/2.890/9.390 ms.

10万件の履歴で、古い一致の逆検索は 0.531 → 0.546 ms（21回）。ロケール修正前の同じ検索コードでも実行順を逆にして41回測り、0.505 → 0.502 ms だった。M1 の配布バイナリは 1,748,880 → 1,748,896 バイト（+16）。通常のキー操作には短いケースで Bash より時間を要するものがあり、バックグラウンド起動と待機も Bash 比 2/3 に届かない。

On native Ubuntu 24.04 x86-64, the stripped static PIE changed from 2,441,816 to 2,441,656 bytes. Pasting into a 1 MiB line took 0.055/0.055/4.666 ms (previous/current/Bash), while undo followed by typing took 0.036/0.043/9.206 ms. Listing all 10,000 candidates took 5.427 ms with Tonari and 23.311 ms with Bash. The variable-bound arithmetic loop including startup took 2.787/2.657/12.176 ms. Script timings on Linux include startup.

Reproduce with `python3 tools/bench_history.py PREVIOUS CURRENT --entries 100000 --bursts --runs 21`, `python3 tools/bench_completion.py PREVIOUS CURRENT --bash BASH --word-list --runs 21` (or `--listing --files 10000 --runs 15`), and `python3 tools/bench_scripts.py CURRENT --previous PREVIOUS --bash BASH --timing started --case pipeline --case background-subshell-wait --case external-substitutions --runs 23`. The Linux artifacts include per-workload p95, executable sizes, and host details. [Native Linux x86-64 run](https://github.com/sanohiro/tonari-shell/actions/runs/45936594965)

<a id="runtime-audit-v3"></a>

## 2026-11-27 · Third runtime audit / 第3回監査の実測

The previous release is `8349230` and the new interpreter is `2ae4a52`. Times are interleaved medians in milliseconds. The M1 used GNU Bash 5.3.20 and measured each script **after startup** (23 samples). Ubuntu 24.04 on a native x86-64 Xeon used the distribution Bash 5.2 and measured the **whole script** (21 samples). Compare the three columns within each host. Each run checks the result of the workload. [Linux host, workloads, startup and PTY samples](https://github.com/sanohiro/tonari-shell/actions/runs/45932332461)

| Workload | M1 previous | M1 Tonari | M1 Bash | Linux previous | Linux Tonari | Linux Bash |
|---|---:|---:|---:|---:|---:|---:|
| Add 16,384 history entries, HISTSIZE=8,192 | 54.382 | 11.726 | 32.763 | 83.782 | 13.016 | 168.450 |
| Mixed printf formats | 1.829 | 1.615 | 4.104 | 2.401 | 2.275 | 3.685 |
| Assign a formatted number | 1.692 | 1.407 | 5.340 | 1.632 | 1.451 | 4.402 |
| Symbolic umask operations | 1.454 | 0.907 | 3.942 | 1.234 | 0.750 | 3.202 |
| Loop with variable bound and explicit step | 4.211 | 3.401 | 13.808 | 3.610 | 2.759 | 12.195 |
| Brace range | 1.165 | 1.145 | 5.057 | 1.745 | 1.727 | 4.960 |
| Function calls | 6.656 | 6.577 | 17.876 | 6.735 | 6.607 | 15.689 |
| Completion registration | 1.258 | 1.286 | 3.161 | 1.155 | 1.167 | 2.662 |
| Write pwd to a regular file 1,000 times | 42.676 | 42.317 | 47.113 | 66.969 | 65.603 | 67.871 |
| Write pwd to /dev/null 1,000 times | 11.449 | 11.102 | 14.993 | 1.804 | 1.688 | 4.178 |

Both hosts also timed startup. M1 `-c :` took 2.772/2.753/7.635 ms (previous/current/Bash, 81 samples), and exec to first prompt took 3.191/3.144/8.174 ms. Linux measured 0.270/0.264/0.741 ms and 0.608/0.609/1.264 ms respectively. Including the PTY harness before exec brings the Linux first-prompt medians to 1.308/1.310/1.960 ms. With 150 extra environment variables the same M1 startup comparison measured 3.271/3.172/8.532 ms.

The first working implementation of attached and repeated `printf -v` options took 1.737 ms on M1 for 2,048 assignments using `printf -va -vb '%+08d' -31`. The tuned version took 1.476 ms and Bash took 5.706 ms. Alternating `umask g+X` and `umask g-x` 1,024 times from 077 measured 1.592/1.051/4.191 ms for the first version, the tuned version and Bash (41 samples after startup). For 4,096 runtime bracket matches against `[[.colon.]]`, a trial replacing the name match with a sorted table took 3.241 ms, versus 3.102 ms with the existing match and 7.943 ms with Bash (27 samples). Both Tonari binaries were 1,748,880 bytes on M1, so the release keeps the match.

履歴の上限到達後、古い1件を外すたびに全件を移動していた。使用中の範囲を管理してまとめて詰め直す変更で、同じ追加処理は M1 で約4.6倍、Linux で約6.4倍速くなった。通常ファイルへの `pwd` は両機種で Bash 比 2/3 に届かない。シェル内部でパスと改行をまとめて書いても、ファイルを1,000回開き直して切り詰める費用が残る。補完登録の中央値も両機種でわずかに増えた。Linux の固定上限の算術ループは 2.996 → 3.170 ms（Bash 13.338 ms）で、変数上限のループとは差がある。

For terminal latency, `tools/bench_edit_actions.py PREVIOUS CURRENT BASH --runs 31` checks the executed command after timing the visible echo. On M1, inserting the last argument from a long history entry took 0.056/0.053/0.363 ms and the short case took 0.025/0.022/0.018 ms. Pasting into a 1 MiB line took 0.135/0.136/13.179 ms. The Linux run with normal affinity measured 0.059/0.058/4.646 ms for that paste. With the driver and all three shells pinned to one CPU the paste measured 0.090/0.309/4.736 ms, with p95 of 0.564/0.530/4.827 ms. An independent one-CPU repeat measured 0.080/0.089/4.712 ms (p95 0.404/0.635/4.887 ms). Both repeats put the new median above the previous release under affinity, with substantially different magnitudes. [One-CPU repeat and host details](https://github.com/sanohiro/tonari-shell/actions/runs/45932890441)

With a 100,000-entry M1 journal, the previous/current medians for a recent hint were 0.174/0.178 ms, and reverse search for an old entry took 0.487/0.515 ms (11 runs). With a registered list of 10,000 words, completing a unique static match took 0.174/0.172/26.143 ms (previous/current/Bash). For a dynamic match it took 0.363/0.374/3.697 ms. The PTY drivers include the already visible prefix when waiting for appended text. Completion ordering is checked by a full redraw outside the timed interval. Reproduce with `tools/bench_history.py PREVIOUS CURRENT --entries 100000 --bursts --runs 11` and `tools/bench_completion.py PREVIOUS CURRENT --bash BASH --word-list --runs 11` under Python 3.

配布バイナリのサイズは M1 が 1,765,472 → 1,748,880 バイト、Linux x86-64 が 2,469,720 → 2,441,816 バイト。macOS は libSystem のみをリンクし、Linux は strip 済みの static PIE。再現には `tools/build-release.sh` で両リビジョンをビルドし、`python3 tools/bench_scripts.py CURRENT --previous PREVIOUS --bash BASH --case history-at-limit --case printf-formats --case arithmetic-live-bound --case redirected-pwd --runs 23 --timing started` を使う。[Native Linux suite and workload selection](../tools/ci/native-bench.sh)

<a id="runtime-audit-v2"></a>

## 2026-11-27 · Second runtime audit / 第2回監査の実測

The release flags were compared at the same source revision (`0520f10`) with the pinned compiler and rebuilt standard library. Sizes are bytes in the executable. The hosted machines ran macOS arm64 and Linux x86-64-v3 static PIE natively. Rust panic text remained readable in an independent M1 witness with 1A; 1B terminated before printing the message. Across 15 interleaved samples per variant for arithmetic, functions, strings, regex, globs and printf, neither policy won every workload. [Diagnostic variants and samples](https://github.com/sanohiro/tonari-shell/actions/runs/45904444231)

| Host | Former distribution flags | 1A, keep panic text | 1B, immediate abort | Extra bytes saved by 1B |
|---|---:|---:|---:|---:|
| Linux x86-64 | 2,585,784 | 2,469,464 | 2,398,392 | 71,072 |
| macOS arm64 | 1,831,920 | 1,765,440 | 1,732,016 | 33,424 |

現行設定には 1A を採用した。1A 単独で Linux は 116,320 バイト、macOS は 66,480 バイト縮小。別の試験では関数マージとリンカー配置を変えても双方でハッシュが元と一致した。依存別のサイズ最適化は Linux で 2,592 バイト減、Mac で 16 バイト増だった。入力速度に関わる `unicode-width` と日付処理の共通設定を維持した。[配置と依存別プロファイルの測定](https://github.com/sanohiro/tonari-shell/actions/runs/45905931458)

The next table isolates the execution and editor changes through `0411a40` from the later cold-diagnostic and French-locale changes. The script driver starts each executable afresh, checks its output, and takes 21 interleaved samples. Medians are milliseconds. The previous version is `2d81b68` in a separate Cargo target directory. The CI artifact includes p95 and host details for each workload. [Full native results](https://github.com/sanohiro/tonari-shell/actions/runs/45907035783) · [Final release comparison](https://github.com/sanohiro/tonari-shell/actions/runs/45907715039)

| Workload | macOS previous | macOS Tonari | macOS Bash | Linux previous | Linux Tonari | Linux Bash |
|---|---:|---:|---:|---:|---:|---:|
| here-string-builtin-read | 4.431 | 4.205 | 183.859 | 2.325 | 2.077 | 226.779 |
| mapfile-here | 9.982 | 8.322 | 24.248 | 15.899 | 13.454 | 28.915 |
| redirected-pwd | 88.095 | 89.944 | 97.118 | 181.599 | 179.688 | 186.427 |
| redirected-pwd-null | 10.729 | 10.105 | 17.579 | 6.424 | 5.295 | 10.334 |
| external-null-output | 85.403 | 66.694 | 92.571 | 28.061 | 23.741 | 35.265 |
| conditional-chain | 7.431 | 7.342 | 17.227 | 4.773 | 4.692 | 12.803 |
| eval-conditionals | 5.875 | 5.737 | 17.412 | 3.238 | 3.117 | 10.026 |
| printf-formats | 5.000 | 5.775 | 13.522 | 3.513 | 3.487 | 6.988 |
| strings | 9.677 | 8.838 | 20.399 | 5.848 | 5.511 | 14.376 |
| regex | 4.440 | 4.582 | 13.900 | 3.089 | 3.082 | 16.605 |
| substitute-class | 12.378 | 5.837 | 12.952 | 9.491 | 3.566 | 8.092 |
| trim-middle-star | 4.910 | 4.818 | 11.953 | 2.806 | 2.550 | 7.240 |
| arithmetic | 6.461 | 6.382 | 23.925 | 3.869 | 3.723 | 19.826 |
| functions | 9.454 | 9.742 | 27.917 | 9.026 | 8.721 | 24.442 |
| case-classes | 7.219 | 7.436 | 15.486 | 4.300 | 4.322 | 8.997 |
| glob | 10.590 | 10.648 | 906.532 | 7.600 | 7.551 | 13.087 |

Mac の M1 でも採用候補を個別比較した。外部コマンドを48回 `>/dev/null` 付きで起動する中央値は 76.045 から 51.476 ms に短縮した（Bash 84.877 ms、17回）。開く対象を全ファイルに広げた試作では 1 バイトと 1 MiB のパイプも速くなったが、FIFO の読み手が後続の書き手を待つ既存の回帰試験がタイムアウトした。採用版は FIFO の open を子で実行する。通常ファイルを1,000回切り詰めて書く `pwd` はストレージの待ち時間が大きく、Bash 比 2/3 を両機種で保証できない。

With a shared journal of one million commands on M1, removing the forward block filter changed the median old-hint latency from 4.549 to 14.883 ms and old reverse search from 4.493 to 9.966 ms (15 runs, `tools/bench_history.py --bursts`). Keep the filter. With one CPU on the native Linux runner, pasting into a 1 MiB line took 0.060 ms median and 0.072 ms p95, versus Bash at 3.756/3.996 ms. Undo followed by typing took 0.046/0.094 ms versus 7.273/7.662 ms. Some short-key actions are at or above Bash latency. [Interactive samples](https://github.com/sanohiro/tonari-shell/actions/runs/45907035783)

A trial sharing the stderr formatter across shell diagnostics reduced the M1 machine-code section by 4,992 bytes, while the signed file shrank by 32 bytes. Segment alignment matters when comparing macOS executables. A same-toolchain cross-build of both x86-64 variants saved 10,496 bytes before distribution-specific relocation packing. Timings use native machines. Linux retains a stripped static PIE, and the single Mach-O links only to libSystem. [Decisions and witnesses](compatibility/runtime-audit-v2.md)

<a id="shell-core-refactoring"></a>

## 2026-11-27 · Shell core refactoring / シェル内部の整理

The native release comparison uses `7cf373e` before the refactor and `0930c96` after it. Each of 45 workloads has 15 interleaved timed samples per executable, plus warmups. The macOS 27.2.1 host was an Apple M1 with GNU Bash 5.3.20. The Linux runner was a native x86-64 CPU (AMD EPYC 7763) with GNU Bash 5.3.9. Numbers in the tables are medians in milliseconds. [All 45 workloads on both machines](compatibility/bash-source-review/shell-core-refactoring.tsv) · [Individual samples](compatibility/bash-source-review/shell-core-samples.jsonl.gz) · [Linux release run](https://github.com/sanohiro/tonari-shell/actions/runs/45896992491)

45 項目のうち Bash より速かったのは M1 で 45件、Linux で 44件。Linux の残る1件は inputrc の単語編集で、どちらも 0.134 ms だった。Bash の所要時間の 2/3 以下だったのは両方とも37件。端末上のキー応答は入力から画面出力まで、スクリプトの項目は指定回数の処理全体を計測した。M1 で履歴10万件から古い一致が表示されるまでの中央値は 0.523 ms（変更前 0.564 ms）、直近の一致は 0.113 ms（変更前 0.114 ms）だった。

| Workload | Iterations | M1 Bash | M1 previous | M1 Tonari | Linux Bash | Linux previous | Linux Tonari |
|---|---:|---:|---:|---:|---:|---:|---:|
| Register and print completion actions | 1200 | 30.059 | 19.807 | 19.538 | 16.81 | 10.519 | 9.96 |
| Call a function with nested loops and a case | 2000 | 18.757 | 7.643 | 7.386 | 13.439 | 4.636 | 4.284 |
| Read a script of literal assignments | 1000 | 9.944 | 4.471 | 4.458 | 2.272 | 0.94 | 0.935 |
| Evaluate unary and binary conditions | 3500 | 15.678 | 6.009 | 5.856 | 9.461 | 2.709 | 2.679 |
| Query five commands on the OS default path | 500 | 33.175 | 29.475 | 30.618 | 77.795 | 27.762 | 27.374 |
| Edit a word via an inputrc binding | 1 | 0.081 | 0.059 | 0.056 | 0.134 | 0.135 | 0.134 |

| Interactive and startup workloads on M1 | Bash | Previous | Tonari |
|---|---:|---:|---:|
| First interactive prompt, 81 samples | 9.643 | 4.836 | 4.724 |
| Empty command (`-c :`), 81 samples | 7.390 | 2.762 | 2.635 |
| 16 external commands, 81 samples | 35.941 | 20.404 | 20.476 |
| Paste into a 1 MiB line, 21 samples | 13.080 | 0.135 | 0.134 |
| Undo and type on a 1 MiB line, 21 samples | 26.037 | 0.036 | 0.035 |
| Transpose two UTF-8 characters on a 64 KiB line, 21 samples | 2.651 | 0.050 | 0.046 |
| Transpose two words on a 64 KiB line, 21 samples | 2.726 | 0.053 | 0.050 |
| Recall the last argument from a short command, 21 samples | 0.018 | 0.024 | 0.023 |
| File completion with 10,000 entries, first visible response, 13 samples | 90.969 | 0.175 | 0.172 |
| Pipe 64 bytes, 15 samples | 11.292 | 6.406 | 6.326 |
| Pipe 16 MiB, 15 samples | 18.945 | 13.575 | 13.782 |
| Evaluate 300 nested conditionals 8 times, script file, 25 samples | 17.009 | 13.050 | 6.218 |
| Same script in a running shell, 25 samples | 8.381 | 9.087 | 2.340 |

The `eval` fixture contains 300 inner `if` statements in a single quoted multiline value. Deferring a reparse until the quote can close and admitting a repeated compound of this size to the bounded eval cache removed the largest measured parser cost. Separate witnesses change alias settings, exercise EOF and malformed input, and check physical line boundaries. In the native Linux rcfile run (Intel Xeon 6975P-C, system Bash 5.2.21), the same running-shell fixture took 1.971 ms in Tonari, 7.892 ms before the refactor and 5.921 ms in Bash. The editing benchmark reads back the entire buffer after each timed operation. On a short draft the two shells differed by 5 µs on last-argument recall. [Script fixtures](../tools/bench_scripts.py) · [PTY verification](../tools/bench_editing.py)

`command -pv` now uses the OS default search path. On the M1 that path starts with `/usr/bin` followed by `/bin`. All five utilities in this fixture live in `/bin`, so preserving lookup order costs five extra failed probes per iteration compared with the former hardcoded path. The Linux static PIE is stripped and measures 2,620,824 bytes (previously 2,627,352). The M1 release measures 1,848,512 bytes (previously 1,865,088) and links to `libSystem`. There are no new crate dependencies. [Lookup implementation](../src/execute/lookup.rs) · [Changes by phase / 各段階の変更](engineering-notes.md)

M1 の起動、貼り付け、取り消し、`eval` は上表のとおり。Linux の実行形式にはシステムの glibc への動的依存がなく、macOS はシステムの `libSystem` のみを使う。GNU Bash、yash、Oils、bensch の試験には、それぞれの上流の期待値を使った。GNU の差分には診断文、Oils には Bash 固有のバグを期待する項目もある。Oils 2,770件の通常期待値で変更前と合否差はゼロ。FD の一時移動を検査するケースでは、Tonari は復元後に両方の行を書き込める。Bash 固有の注釈は片方だけを書き込む挙動を期待する。[Existing case decisions / 個別差異の判断](compatibility/bash-source-review/gnu-cases.md) · [Full external comparison](https://github.com/sanohiro/tonari-shell/actions/runs/45896992491) · [POSIX regression run](https://github.com/sanohiro/tonari-shell/actions/runs/45896983190)

To reproduce the comparison, point `bash_ref`, `tonari` and `previous` at the three release executables. The TSV supplies the same workloads to both hosts.

```bash
python3 tests/compat/source_review.py "$bash_ref" "$tonari" --first "$previous" --runs 15 \
  $(awk -F '\t' 'NR > 1 {print "--case", $1}' docs/compatibility/bash-source-review/shell-core-refactoring.tsv)
python3 tools/bench_scripts.py "$tonari" --bash "$bash_ref" --previous "$previous" --case eval-conditionals --runs 25
python3 tools/bench_editing.py "$tonari" "$bash_ref" "$previous" --size 65536 --runs 21 --case 'transpose UTF-8 characters'
```

## 2026-11-27 · Native measurements for the GNU case review / 個別修正の実機計測

The review measured 117 distinct workloads on each platform. In the same final release (a3f77c7), using interleaved medians, Tonari finished ahead of Bash on 116 of 117 on the Apple M1 and 114 of 117 on native x86-64 Linux. 92 Mac workloads and 91 Linux workloads completed in at most two thirds of the Bash time. The table below gives milliseconds for the complete workload, including shell startup. All final rows use the same executable revision on both hosts. The full table also keeps the earlier trials and comparison revisions. For forced interactive keymaps the preceding release returned the wrong option state under TERM=dumb. Bash and the final candidate both return the selected state.

| Workload | Iterations | M1 Bash | M1 Tonari | x86-64 Bash | x86-64 Tonari |
|---|---:|---:|---:|---:|---:|
| Temporary descriptor move | 600 | 11.2 | 5.261 | 3.834 | 2.978 |
| Quote variables for set output | 500 | 42.776 | 15.324 | 15.573 | 9.406 |
| Read physical lines with history expansion | 1000 | 9.613 | 4.187 | 2.04 | 1.075 |
| Source lines in two command substitutions | 250 | 340.075 | 7.523 | 129.761 | 2.498 |
| Associative destinations and lookup | 1400 | 15.099 | 6.809 | 5.221 | 3.088 |
| Literal bracket keys from command substitution | 300 | 221.555 | 4.61 | 76.367 | 1.028 |
| Import timestamped history with blank lines | 160 | 18.794 | 8.799 | 8.021 | 4.842 |
| GLOBIGNORE with directory separators | 100 | 1767.292 | 128.069 | 79.613 | 66.669 |
| Start and wait for a monitored external command | 100 | 168.005 | 102.513 | 54.518 | 35.253 |
| Resolve a deep physical working directory | 18 | 89.182 | 38.753 | 34.367 | 8.259 |
| Edit a command using the vi external editor | 1 | 8.059 | 8.243 | 1.544 | 1.582 |

Mac は Bash 5.3.20、Linux は Bash 5.3.9 と比較した。同じホスト・データでウォームアップ後に実行順を入れ替え、中央値を採用した。外部エディターは起動、端末の切り替え、編集結果の読み戻しまで含み、ジョブの停止・再開には OS の待ち時間も入る。いずれも実際の待ち時間として表に残した。両プラットフォームで同じ最終コミット a3f77c7 の全項目を再計測した。

The final macOS arm64 executable was 1,865,088 bytes and linked to libSystem. The Linux x86-64 executable was a 2,627,352-byte stripped static PIE. The comparison uses native CPUs on both platforms. The stopped-job selection timing starts with a child that has already stopped itself. The fc replay timing resets the input history each iteration to ensure equal output. [All before/after medians](compatibility/bash-source-review/native-case-review.tsv) · [Individual trials](compatibility/bash-source-review/native-case-samples.jsonl.gz) · [Test and timing harness](../tests/compat/source_review.py) · [Final Linux run](https://github.com/sanohiro/tonari-shell/actions/runs/45871886321)

The full sweep used nine timed samples per executable on each host. In a separate 51-sample run, the three external-editor shortcuts took Tonari 7.214–7.426 ms on the M1 and Bash 7.552–7.603 ms. On Linux, Emacs took 1.456 ms in Tonari and 1.481 ms in Bash. The two vi invocations took 1.484 and 1.487 ms in Tonari, and 1.468 and 1.445 ms in Bash. The timer runs from the keypress to the edited command's output. It includes a temporary file, an external editor script, its grep child and the terminal handoff. The implementation reopens the edited path because editors can replace the file. [51-sample measurements](compatibility/bash-source-review/editor-recheck.tsv) · [Linux repeat](https://github.com/sanohiro/tonari-shell/actions/runs/45872366046)

51回の追試では、Linux の外部エディター呼び出しで vi の2経路が Bash より 0.016 ms と 0.042 ms 長かった。履歴展開1,000行は Bash 1.784 ms、Tonari 0.983 ms。変数一覧500回は Bash 14.276 ms、Tonari 8.752 ms だった。

## Native timings for individual GNU regression fixes / GNU 個別修正の実機計測

The table lists elapsed milliseconds for Bash, the first working implementation and the tuned implementation on Apple M1 and native x86-64 Linux. The archive retains individual trials. Reading 110 regular files through an unquoted POSIX pathname variable took 69.165 ms in the first M1 implementation, 5.923 ms after using the stored name, and 10.962 ms in Bash. The corresponding Linux medians were 22.570, 2.500 and 3.293 ms. The fixture uses a literal asterisk in the file name.

一覧は各 OS ごとに、同じマシンで Bash、初回実装、高速化後を交互に計測した値を載せている。ファイル名にアスタリスクを含む試験では、シェルが別のパスへ展開していないことも確認した。[Native comparisons](compatibility/bash-source-review/native-case-review.tsv) · [Individual trials](compatibility/bash-source-review/native-case-samples.jsonl.gz)

The follow-up compares the revised execution, expansion, trap and editor paths on native Apple M1 and Linux x86-64. Each workload has individual samples and a Bash reference. キーの表示応答と、シェル起動を含むスクリプト全体の時間は測定区間を分けている。[Follow-up results / 追試の実測](compatibility/bash-source-review/follow-up.md) · [All follow-up timings](compatibility/bash-source-review/follow-up-timings.tsv)

<a id="gnu-source-review"></a>

## 2026-11-26 · GNU Bash source review / 互換機能の実測

We timed 35 release workloads through their normal shell entry points at `40fd68f`. The Apple M1 ran macOS 27.2.1 and Bash 5.3.20. The native x86-64 runner used Ubuntu 26.04 Bash 5.3.9 and a stripped static musl PIE. Each shell ran once to warm up, then seven times on the Mac and nine times on Linux in shuffled order. The table gives median elapsed milliseconds for the entire indicated workload. Tab timing starts after the input is visible and ends when the result is visible. A separate assertion checks the accepted argument. The TCP and UDP receivers check each of the 80 payloads. [All medians and reviewed code paths](compatibility/bash-source-review/timings.tsv) · [Individual samples](compatibility/bash-source-review/samples.jsonl.gz) · [Workload source](../tests/compat/source_review.py)

| Workload | Repetitions | macOS Bash | macOS Tonari | Linux Bash | Linux Tonari |
|---|---:|---:|---:|---:|---:|
| Tab among 1,025 matching filenames with FIGNORE | 1 | 68.362 | 0.426 | 0.772 | 0.494 |
| Tab to a callback after 32 option/value pairs | 1 | 0.687 | 0.311 | 0.485 | 0.341 |
| Capture a literal printf in the current shell | 700 | 111.227 | 4.174 | 20.278 | 1.182 |
| Read a trap handler inside command substitution | 800 | 526.063 | 4.413 | 327.685 | 1.349 |
| Generate and store 512 completion candidates | 80 | 28.519 | 5.258 | 29.427 | 3.588 |
| Capitalized variable assignment | 2,200 | 12.332 | 4.737 | 6.533 | 2.343 |
| Toggle case throughout a parameter | 2,400 | 13.130 | 5.168 | 8.622 | 2.868 |
| Complete service names beginning with http | 40 | 174.221 | 5.364 | 4.266 | 0.970 |
| Read the physical current directory with redirected output | 900 | 23.607 | 24.478 | 12.437 | 7.445 |
| Source a file and resolve its full path | 600 | 20.654 | 20.879 | 12.845 | 8.880 |
| Expand 256 names sorted by file size | 100 | 1693.315 | 34.647 | 90.566 | 83.324 |
| Pass 700 hashtag arguments with interactive comments disabled | 700 | 10.512 | 4.789 | 3.977 | 2.095 |

In a separate interleaved M1 run, removing the child process from handler lookup reduced the 800-call median from 437.537 to 4.465 ms. The guarded literal-output path reduced the 700-command median from 94.293 to 4.511 ms. Service completion fell from 36.525 to 5.369 ms for 40 queries. The Linux before/after comparators used distinct executable digests. The three runs record the runtime revision and executable hashes. [Full suite and inventories](https://github.com/sanohiro/tonari-shell/actions/runs/45787712939) · [Original substitution implementation](https://github.com/sanohiro/tonari-shell/actions/runs/45787717070) · [Socket and completion comparison](https://github.com/sanohiro/tonari-shell/actions/runs/45787721905)

For plain arguments the completion callback can reuse the ordinary input scan. In two further 35-trial M1 runs with 64 plain arguments the median fell from 0.412 to 0.401 ms and from 0.410 to 0.403 ms. Bash measured 1.039 and 1.045 ms. With 32 punctuation-heavy arguments the optimization had no consistent timing advantage across operating systems. The callback arguments and executed line were verified on every trial.

Bash の所要時間の 2/3 以内は Mac 29/35、Linux 29/35。Bash の中央値以下は Mac 33/35、Linux 35/35。Mac の物理 pwd は Bash 比 1.037、source の実体パス解決は 1.011。Linux のサイズ順 glob は毎回 256 件の最新メタデータを読み、Bash 比 0.920 だった。Mac の配布バイナリは 1,682,768 バイトで libSystem のみ、Linux x86-64 は 2,416,024 バイトの静的 PIE。[最終 CI 計測](https://github.com/sanohiro/tonari-shell/actions/runs/45794524355) · [参照実装と動作差](compatibility/bash-source-review/README.md)

On the same physical M1, 21 interleaved batches of 32 warm launches ran `--noprofile --norc -c :`. The median wall time per launch from a Python parent through process exit was 7.649 ms with Bash 5.3.20, 3.108 ms with the pre-audit Tonari (`9dd5c8c`) and 3.151 ms with `40fd68f`. The comparison includes the parent’s spawn and wait time.

In an additional 25-trial M1 run with interactive comments disabled, scanning the literal tag in one span reduced the 700-line median from 4.835 to 4.753 ms. Bash took 10.525 ms. Native Linux took 2.371 ms on the first implementation, 2.095 ms with the optimization and 3.977 ms with Bash. A PTY also checked the arguments accepted before and after toggling the option, in eval, and in a sourced file. [Measurements and reproduction](compatibility/bash-source-review/timings.tsv)

<a id="shipped-shell-timings"></a>

## 2026-11-26 · Final native release / 最終バイナリでの計測

Tonari 42f53ff ran 43 workloads with 13 alternating trials per executable. Each workload checks the expected output and status before recording time. The first macOS run stopped before timing because the regression test expected the Bash 5.2 rule for a punctuated POSIX function name. Bash 5.3 allows it as an extension. The test records the two versions separately at d52b53a. The native replay used the identical release binary digest. The Linux x86-64 release is a stripped static PIE. The macOS arm64 executable links to libSystem. [All samples and physical rechecks](compatibility/external-shell/release-shell-timings.tsv.gz) · [Native release audit](https://github.com/sanohiro/tonari-shell/actions/runs/45766999152) · [Corrected macOS reference and timings](https://github.com/sanohiro/tonari-shell/actions/runs/45771041245) · [Workloads](../tools/ci/spec-fix-timings.py)

| Native host | Median below Bash | At most ⅔ of Bash | Bytes |
| --- | ---: | ---: | ---: |
| Linux x86-64 | 43/43 | 42/43 | 2,306,456 |
| macOS arm64 | 43/43 | 43/43 | 1,632,400 |
| Physical Apple M1 | 43/43 | 38/43 | 1,615,936 |

| Native host | Workload | Bash ms | Tonari ms | Ratio |
| --- | --- | ---: | ---: | ---: |
| Linux x86-64 | startup | 1.082 | 0.492 | 0.455 |
| Linux x86-64 | alias in indexed assignment | 35.534 | 0.634 | 0.018 |
| Linux x86-64 | scalar index with aliases | 7.649 | 3.093 | 0.404 |
| Linux x86-64 | failed compound redirects | 4.727 | 2.230 | 0.472 |
| Linux x86-64 | indirect pure index | 12.474 | 5.565 | 0.446 |
| Linux x86-64 | vi | 1.473 | 0.985 | 0.669 |
| macOS arm64 | startup | 12.830 | 3.929 | 0.306 |
| macOS arm64 | alias in indexed assignment | 122.830 | 3.966 | 0.032 |
| macOS arm64 | scalar index with aliases | 16.864 | 5.558 | 0.330 |
| macOS arm64 | failed compound redirects | 18.639 | 5.766 | 0.309 |
| macOS arm64 | indirect pure index | 21.940 | 8.756 | 0.399 |
| macOS arm64 | vi | 32.219 | 0.633 | 0.020 |
| Physical Apple M1 | startup | 13.310 | 11.132 | 0.836 |
| Physical Apple M1 | alias in indexed assignment | 85.469 | 6.173 | 0.072 |
| Physical Apple M1 | scalar index with aliases | 11.148 | 8.136 | 0.730 |
| Physical Apple M1 | failed compound redirects | 9.621 | 5.816 | 0.605 |
| Physical Apple M1 | indirect pure index | 13.984 | 7.625 | 0.545 |
| Physical Apple M1 | vi | 3.211 | 2.003 | 0.624 |

The upstream alias/40 test calls an alias in an indexed assignment. It originally passed with a wrong index computation because both paths produced zero. The local regression requires a nonzero index, verifies stderr, exercises indexed, compound and associative assignments and changes alias definitions between parsing and calling the function. Plain scalar subscripts can bypass alias parsing. On the physical M1, 17 rotated trials for 120 assignments using a command substitution took 85.517 ms in Bash, 3.825 ms with the first correction and 3.558 ms after tuning. For 3,000 plain scalar indices with aliases enabled, the medians were 11.176, 5.160 and 5.128 ms. [Direct regression](../tests/shell.py) · [Oils fixture](https://github.com/oils-for-unix/oils/blob/d114978ca467143f171a835cbcbe8ab6ccc009a7/spec/alias.test.sh#L480-L492)

物理 M1 で全 43 項目の初回計測が Bash の 2/3 を超えた5項目を、各シェルでさらに41回実行しました。全件計測と再計測のサンプルは両方保存しています。外部試験では同じ OS の同じ Bash を参照し、擬似端末の最初の応答とコマンド完了までの時間を個別に掲載しています。[全外部試験](compatibility/external-shell/shared-failures.md#shell-behavior)

| Physical M1, 41-trial replay | Bash ms | Tonari ms | Ratio |
| --- | ---: | ---: | ---: |
| startup | 5.850 | 3.437 | 0.587 |
| scalar index with aliases | 10.460 | 5.129 | 0.490 |
| conditional tracing | 18.836 | 10.110 | 0.537 |
| completion fallback | 35.909 | 26.342 | 0.734 |
| signal names | 45.129 | 31.498 | 0.698 |

<a id="shell-scope-timings"></a>

## 2026-11-26 · Variable scopes, traces and redirection failures / スコープ・トレース・リダイレクト

The release at 4ae605d ran 41 focused workloads with 13 interleaved trials per executable on each machine. The script checks the output, exit status and errors before recording a duration. Script timings include process launch. The Vi row measures the delay from sending an edit sequence to receiving the submitted result on a PTY. [All trials](compatibility/external-shell/shell-behavior-timings.tsv.gz) · [Workloads](../tools/ci/spec-fix-timings.py) · [Native CI](https://github.com/sanohiro/tonari-shell/actions/runs/45762847028)

| Workload | Linux Bash ms | Linux Tonari ms | Ratio | macOS Bash ms | macOS Tonari ms | Ratio |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| startup | 0.782 | 0.305 | 0.391 | 11.092 | 5.521 | 0.498 |
| temporary scopes | 15.358 | 5.673 | 0.369 | 34.122 | 9.328 | 0.273 |
| seeded random | 17.000 | 7.028 | 0.413 | 27.905 | 11.142 | 0.399 |
| case attributes | 7.133 | 2.603 | 0.365 | 20.653 | 6.643 | 0.322 |
| function definition cycle | 9.926 | 2.393 | 0.241 | 23.937 | 5.826 | 0.243 |
| punctuated function names | 10.059 | 2.431 | 0.242 | 26.863 | 5.598 | 0.208 |
| indirect pure index | 8.311 | 3.906 | 0.470 | 19.809 | 7.381 | 0.373 |
| array serialization | 8.828 | 3.907 | 0.443 | 20.934 | 7.160 | 0.342 |
| conditional tracing | 4.761 | 2.629 | 0.552 | 23.902 | 10.402 | 0.435 |
| failed compound redirects | 3.131 | 1.551 | 0.495 | 14.384 | 5.435 | 0.378 |
| regex conditional | 11.673 | 2.508 | 0.215 | 22.663 | 5.692 | 0.251 |
| vi | 0.812 | 0.599 | 0.737 | 29.549 | 0.613 | 0.021 |

On a physical Apple M1 with GNU Bash 5.2.37, gathering a redirection diagnostic into one write and retaining the resolved numeric subscript gave the following medians. Each row uses the same three executables in 15 interleaved trials. The optimized redirection keeps the native error reason. The array test verifies the final element. A separate seeded-RANDOM witness verifies that resolving the index has one observable side effect.

| Physical M1 workload | Bash ms | Before tuning ms | After tuning ms |
| --- | ---: | ---: | ---: |
| 600 failed opens with an ERR trap | 10.613 | 8.646 | 6.318 |
| 3,000 indirect indexed reads | 14.984 | 8.272 | 7.675 |
| 700 traced conditional/arithmetic pairs | 20.686 | 11.406 | 11.902 |

The final function-name check also ran on the physical M1. In 31 interleaved trials, 3,000 definitions, calls and removals of an ordinary function took 16.49 ms in Bash, 5.55 ms before the change and 5.42 ms afterwards. Names containing a comma and percent sign took 16.55 ms in Bash and 5.37 ms in Tonari in the paired run. Functions imported from the environment keep their name separate from their parsed body.

CI の全 41 項目中、Bash の所要時間の 2/3 以内は Linux 40 項目、macOS 41 項目でした。表の比率は Tonari の時間を Bash の時間で割った値です。物理 M1 の追加比較には別の Bash ビルドを使い、CI の時間とは直接比較していません。正しい結果を返したケースごとの経路と未達も記録しています。[外部試験の全件記録](compatibility/external-shell/shared-failures.md#shell-behavior)

All 41 focused median durations were lower than Bash on both CI hosts and the physical M1. The only hosted miss against two thirds was Linux Vi response at 0.599 / 0.812 ms. On the physical M1, 36 of 41 met two thirds in the full series. Repeating its five misses in a separate interleaved 41-trial series gave 3.366 / 5.737 ms for startup, 9.809 / 18.336 ms for tracing, and 5.388 / 9.338 ms for failing redirections. Two remained above the target there. Completion fallback took 26.123 / 35.680 ms for 1,000 directory scans and signal-name listing took 31.237 / 44.522 ms for 3,000 invocations including output and invalid-operand diagnostics. Times in this paragraph are Tonari / Bash.

The shipping executable was 2,300,216 bytes on native Linux x86-64 (stripped static PIE) and 1,615,888 bytes on native macOS arm64. The physical M1 release was 1,615,920 bytes and links to libSystem. The previous physical release in the same checkout was 1,566,208 bytes. These are the target-specific release builds produced by tools/build-release.sh.

### POSIX function definitions and waiting for signals / POSIX 関数定義とシグナル待ち

The physical M1 ran the previous revision 4ae605d, the corrected bfaeab9 and Bash 5.2.37 in rotating order for 17 trials each. The function benchmark repeatedly defines `register_a_valid_name` in a loop, then calls it. The wait benchmark starts `/bin/sh -c 'kill -HUP $$'` 24 times and checks status 129 from each wait. The final POSIX-mode shell also checks that stderr stays empty. The time includes all child launches and waits. [Upstream POSIX measurements](compatibility/yash-posix-followup/README.md#signal-wait-and-names) · [Regression cases](../tests/shell.py)

| Workload | Previous Tonari ms | Tonari ms | Bash ms |
| --- | ---: | ---: | ---: |
| 10,000 POSIX function definitions of the same name | 5.423 | 5.471 | 17.118 |
| 24 external children that terminate with SIGHUP, each explicitly waited for | 105.596 | 104.851 | 110.781 |

関数名の検査は同じ定義が再利用される場合にも必要です。POSIX 用の名前検査に通れば通常モード用の名前の再走査を省きます。シグナル終了を待つ測定では子の起動と待機も含めており、Bash 比の 2/3 を超えました。

<a id="calendar-and-expansion"></a>

## 2026-11-26 · Dates, expansions and completion output / 日時・展開・補完出力

A physical Apple M1 running macOS 27.2.1 and GNU Bash 5.2.37 produced the following medians. Each interleaved series uses 15 trials per binary and checks stdout, stderr and status. The array and mixed-date rows share a series. The first date row shows the early cache experiment. File completion uses 2,048 real names, collects 61,440 output lines, and checks the count. [Workload definitions](../tools/ci/spec-fix-timings.py)

| Workload | Initial Tonari (ms) | Optimized Tonari (ms) | Bash (ms) |
| --- | ---: | ---: | ---: |
| Format 2,000 timestamps with a named time zone | 47.809 | 7.746 | 16.053 |
| Format 4,000 epoch values | 84.606 | 5.598 | 27.333 |
| Format 2,401 different timestamps across a DST transition | 9.789 | 8.124 | 19.167 |
| Test a 512-element array for a default operator, 500 times | 44.660 | 4.920 | 24.508 |
| Return all 512 array fields, 200 times | 26.106 | 11.468 | 45.778 |
| Emit 2,048 filename candidates, 30 times | 168.566 | 36.206 | 175.755 |
| Scan two completion candidates, 1,000 times | 31.670 | 32.105 | 40.697 |

The two-entry workload includes creating its fixtures, repeatedly reading a directory, and validating the last two lines. Buffering improved large outputs. The difference between the two small-output implementations in this run was 0.435 ms over 1,000 scans. A separate 401-trial warm-start comparison on this Mac gave 4.004 ms for the pre-fix distribution, 4.135 ms after the expansion and completion fixes, and 7.155 ms for Bash. The Tonari interdecile ranges overlapped (3.482–4.582 and 3.564–4.613 ms).

A further small-output experiment on the same M1 compared the direct-write path with a 256-byte output buffer over 31 interleaved trials. The two-entry workload fell from 29.617 to 27.271 ms, against 37.206 ms for Bash. Keep the larger buffer for long lists and skip the allocation when there are no results. この変更では少数の候補でも改行と候補名をまとめて出力します。空のリストにはバッファを確保しません。

日時の計測は同じ入力の反復と、夏時間をまたいで秒数が毎回変わる入力を分けました。ファイル候補は実際に全部書き出して測定しました。大量候補では出力のまとめ書きが効き、2 件だけの繰り返しでは差が小さくなります。

### Timestamped history and prompts / 日時付きの履歴とプロンプト

The physical M1 test imports a 2,000-entry file with a different timestamp for every command, formats each line in UTC, and compares every output byte with an independently generated UTC fixture. Over 31 interleaved trials the first correct import and display took 6.375 ms. Resolving the formatter once per listing and buffering stdout reduced it to 4.772 ms. GNU Bash 5.2.37 took 9.083 ms. The timing process starts both shells with TZ=UTC0 because assigning TZ inside the script alone left this Bash build's history display in the launch zone. A separate PTY check sent one command at a time and waited for a complete date-bearing prompt. The median round trip was 0.047 ms for Tonari and 0.062 ms for Bash across 21 sessions of 21 submissions per shell. [History workload](../tools/ci/spec-fix-timings.py)

Trimming a 100,000-entry timestamped file now reads backwards in 16 KiB blocks until the retained entries are complete. With timestamp display enabled, the first implementation scanned the file forwards in 6.713 ms. The backward scan took 3.882 ms across 41 alternating trials. With timestamp display unset and a two-line limit, both Tonari and Bash kept the last timestamp plus command. The corresponding medians were 3.969 and 6.903 ms. The file was recreated before each timed process and checked after exit.

履歴 2,000 件の出力は行数・日時・コマンド名を含む全バイトで照合しました。日付入りプロンプトは 1 コマンドごとに再表示を待ち、次の入力を送っています。履歴一覧と対話時の再表示は別々の待ち時間として測定しています。

### Regional data on static Linux / Linux 静的版の地域データ

The storage experiment ran in an ARM64 Linux guest on Apple silicon, using the same guest filesystem for the three executables and working files. Each elapsed time includes launching a shell. There were 61 alternating runs per binary for formatting and 201 for startup. The distributor's native x86-64 results are recorded separately. The uncompressed pointer-table build and compact offset-table build format the same German output across 2,000 changing timestamps (`%A %B %F %T`). Only the requested time fields are compiled into the release.

| ARM64 Linux experiment | Before locale support | Direct locale tables | Compact locale tables | GNU Bash |
| --- | ---: | ---: | ---: | ---: |
| Stripped executable, bytes | 2,102,704 | 2,626,992 | 2,233,776 | — |
| Start and run `:`, ms | 0.306 | 0.358 | 0.308 | 0.534 |
| Format 2,000 regional timestamps, ms | — | 3.046 | 2.004 | 16.764 |

In a separate 41-run comparison, reading numeric padding directly from the converted calendar reduced 2,000 `%_d %0e` conversions from 2.271 to 1.717 ms. Bash took 13.326 ms. The English and German displays, time zone, and number of output bytes are checked before timings are accepted. To reproduce a single workload, run `python3 tools/ci/spec-fix-timings.py --case 'regional time' --trials 61 /path/to/tonari /path/to/bash` with the German locale available to Bash. The regional audit runs with `python3 tools/ci/time-locales.py /path/to/static-tonari /path/to/bash`. It records every differing locale, directive, epoch and pair of strings as JSON Lines.

Linux ARM64 の比較では、重複を除いた表にすることで起動時間が地域対応前と同水準に戻りました。GNU 地域データはビルド時に取り込み、日時表示にも起動にも glibc の共有ライブラリは不要です。x86-64 の速度判定には実機 CI の値を使います。

### Final native script timings / 実機での最終計測

Release binaries at 3c9cdcb ran 13 interleaved trials per shell and case. Each cell contains median elapsed milliseconds for Tonari and GNU Bash, followed by their ratio. The Linux x86-64 runner used Bash 5.2.21. The Apple arm64 runner used Bash 5.3.20. Startup includes the parent spawning the shell and reading its exit status. The vi test times the PTY response after entering command mode. [Native runs and raw samples](https://github.com/sanohiro/tonari-shell/actions/runs/45752854550)

| Workload | Linux Tonari / Bash (ms) | Ratio | macOS Tonari / Bash (ms) | Ratio |
| --- | ---: | ---: | ---: | ---: |
| history dates | 1.430 / 3.043 | 0.470 | 6.041 / 16.683 | 0.362 |
| startup | 0.316 / 0.866 | 0.365 | 4.027 / 10.752 | 0.375 |
| printf time | 1.805 / 6.171 | 0.292 | 6.505 / 22.691 | 0.287 |
| regional time | 2.428 / 7.191 | 0.338 | 8.379 / 24.370 | 0.344 |
| padded time | 2.163 / 6.112 | 0.354 | 7.947 / 21.703 | 0.366 |
| changing timestamps | 2.868 / 7.707 | 0.372 | 8.727 / 28.468 | 0.307 |
| printf epoch | 1.430 / 28.972 | 0.049 | 6.251 / 37.156 | 0.168 |
| default tilde | 3.082 / 6.773 | 0.455 | 7.799 / 22.582 | 0.345 |
| brace tilde | 2.577 / 4.849 | 0.531 | 6.851 / 20.740 | 0.330 |
| indexed argument | 2.846 / 6.861 | 0.415 | 6.950 / 23.702 | 0.293 |
| bracket arithmetic | 4.689 / 8.717 | 0.538 | 8.641 / 23.958 | 0.361 |
| read readiness | 1.366 / 4.584 | 0.298 | 6.018 / 19.589 | 0.307 |
| test option | 0.813 / 6.828 | 0.119 | 4.893 / 24.441 | 0.200 |
| set listing | 15.614 / 44.802 | 0.349 | 22.833 / 96.887 | 0.236 |
| echo escapes | 2.633 / 1051.406 | 0.003 | 6.537 / 2677.918 | 0.002 |
| large completion | 25.490 / 72.611 | 0.351 | 35.664 / 211.002 | 0.169 |
| completion fallback | 9.005 / 13.059 | 0.690 | 25.021 / 58.473 | 0.428 |
| array defaults | 0.698 / 11.523 | 0.061 | 4.023 / 37.382 | 0.108 |
| array default fields | 13.727 / 32.758 | 0.419 | 11.727 / 71.294 | 0.164 |
| attributes | 19.400 / 63.192 | 0.307 | 14.881 / 116.191 | 0.128 |
| last argument | 1.297 / 10.421 | 0.124 | 6.129 / 31.079 | 0.197 |
| array index | 1.506 / 5.911 | 0.255 | 5.217 / 21.215 | 0.246 |
| associative arithmetic | 7.578 / 14.152 | 0.535 | 11.739 / 38.606 | 0.304 |
| signal names | 12.709 / 20.924 | 0.607 | 26.421 / 53.396 | 0.495 |
| regex home | 4.263 / 22.801 | 0.187 | 11.076 / 86.452 | 0.128 |
| lastpipe | 1.526 / 31.154 | 0.049 | 4.760 / 131.056 | 0.036 |
| vi | 0.762 / 1.214 | 0.628 | 1.068 / 31.592 | 0.034 |

Tonari took less time than Bash in all 27 targeted workloads on both native hosts. All 27 met the two-thirds target on macOS. On Linux, 26 met it. Scanning a directory with two matching entries 1,000 times took 0.690 of Bash on an AMD EPYC 9V45 runner and 0.649 on an earlier Intel Xeon 6975P-C runner after small-output buffering. The case deliberately rescans the filesystem each time. The raw full-suite timings below and in the corpus are separate measurements. On the final CI builds the stripped static x86-64 PIE occupied 2,245,368 bytes and the arm64 Mach-O occupied 1,582,672 bytes. On the local M1 the signed distribution was 1,566,208 bytes with libSystem as its sole dynamic dependency. [Earlier small-output measurements](https://github.com/sanohiro/tonari-shell/actions/runs/45751256343) · [Full suite comparisons](compatibility/external-shell/shared-failures.md#date-and-expansion-replay)

修正箇所を中心に選んだ 27 項目は、どちらの実機 CI でもすべて Bash より速くなっています。Linux の少数ファイル補完は実行環境によって 2/3 の前後に分かれました。全外部試験の中には Bash より遅い計測や、結果が異なるため時間を比べられないケースが残っています。

## 2026-11-26 · Timings after external compatibility fixes / 互換性修正後の計測

On a physical Apple M1 running macOS 27.2.1, interleaved tests checked stdout, stderr and exit status for each shell. The vi case times 30 pairs of motions over a 400-character word, a change and submission through the PTY. It stops when the called function prints the expected edited arguments. The first three rows and the lastpipe and vi rows use the same 13-trial run. The associative arithmetic and signal diagnostics rows use separate, respectively 31- and 25-trial comparisons. Values are median milliseconds. [Workloads](../tools/ci/spec-fix-timings.py)

| Workload | First working Tonari | After tuning | Bash 5.2.37 |
| --- | ---: | ---: | ---: |
| Array attributes, 1,500 elements × 100 | 58.977 | 31.512 | 108.964 |
| Update the last argument 10,000 times | 7.230 | 6.846 | 21.988 |
| Initialize dependent indexed elements 1,800 times | 8.494 | 7.251 | 14.727 |
| 120 `printf \| read` pipelines using `lastpipe` | 5.748 | 6.015 | 92.635 |
| vi word motions, change and submit | 1.830 | 2.041 | 3.253 |
| Increment an associative element 8,000 times | 12.314 | 11.387 | 25.433 |
| Signal lookup with valid and invalid operands, 3,000 lists | 44.828 | 33.339 | 48.135 |

Compute attributes once per expanded array, use integer indices through the common initializer, and avoid quoting and rescanning simple associative keys. A whole stderr diagnostic in one write reduced signal-list time. The tuned signal workload took 69% of Bash time on this Mac. The inputs include redirected output and two diagnostics per iteration. A separate 13-trial vi experiment measured 1.924 ms with the common Unicode walk, 2.046 ms with a special ASCII walk and 2.175 ms with a second traversal variant. Retain the common implementation. The lastpipe follow-up did not improve the initial median. [Full native per-case replays](compatibility/external-shell/shared-failures.md)

配列属性は要素ごとに作り直さず、数値添字は整数のまま扱います。シグナル名の診断を1回の書き込みにまとめると、中央値が 44.828 ms から 33.339 ms に短縮しました。vi の ASCII 専用処理には実測上のメリットがなく、Unicode と共通の処理を採用しました。誤った結果を返す旧版の短さは互換機能の速度としていません。

On the same physical Mac, a 50,000-line plain history file held 700,000 bytes. With 15 interleaved fresh-shell trials, reading that file then importing a copy with one additional line took 7.361 ms in Tonari and 13.688 ms in Bash 5.2.37. Both returned entry 50,001 with the expected command. Assigning `HISTFILESIZE=100` to a fresh copy took 4.263 ms and 7.190 ms respectively and retained the same final 1,400 bytes. The fixture consisted of `command-00000` through `command-49999`, each followed by a newline. Set `HISTSIZE=100001`, run `HISTFILE=first history -r; HISTFILE=second history -n; history 1`. For the limit check run `HISTFILE=copy; HISTFILESIZE=100`. File creation and verification were outside the timer. 5万行の履歴で追加取り込みとファイル上限の適用を比較し、結果の件数・内容も照合しました。

Final native runs used the distributed binary and each host's default benchmark Bash (Ubuntu 5.2.21 and macOS 5.3.20). The table shows median milliseconds over 13 interleaved trials. The regex workload sets the same HOME containing metacharacters at startup for both shells.

| Workload | Ubuntu Tonari | Ubuntu Bash | macOS Tonari | macOS Bash |
| --- | ---: | ---: | ---: | ---: |
| Array attributes | 24.491 | 124.981 | 21.601 | 122.754 |
| Last argument | 2.167 | 20.419 | 6.137 | 39.203 |
| Indexed initializer | 2.235 | 10.449 | 7.511 | 30.062 |
| Associative increment | 10.659 | 27.243 | 11.035 | 50.910 |
| Signal list with errors | 16.748 | 31.161 | 29.450 | 72.560 |
| Literal HOME in a regex | 6.825 | 42.288 | 11.232 | 91.403 |
| Parent-side pipeline read | 2.192 | 44.805 | 4.728 | 198.191 |
| vi edit and submit | 1.402 | 2.058 | 0.809 | 32.059 |

The Linux x86-64 executable was 2,042,072 bytes, stripped and static PIE. The macOS arm64 CI executable was 1,532,912 bytes. The physical M1 build was 1,532,960 bytes and linked only libSystem. 各行は同じ実機内での比較です。

Reproduce with `python3 tools/ci/spec-fix-timings.py /path/to/tonari /path/to/bash --trials 13`. Use `--case vi` or another listed workload to isolate a path. The native CI records CPU, binary size and raw samples for each machine. [Final native benchmarks](https://github.com/sanohiro/tonari-shell/actions/runs/45740024248)

<a id="external-shell-specs"></a>

## 2026-11-26 · bensch and Oils / 対話操作・組み込み・言語仕様の外部試験

The [external comparison](compatibility/external-shell/README.md) records each case's functional result, timings, and execution sites. Script cases use the native distribution binary and the host GNU Bash, with fresh identical inputs and isolated working directories. The [native workflow](https://github.com/sanohiro/tonari-shell/actions/runs/45712166512) includes machine details and raw samples.

On a physical Apple M1, macOS 27.2.1, the following medians are milliseconds. The reference is GNU Bash 5.2.37 arm64. Each trial waits for the completed expansion, submitted edit, or visible completion. The variable-completion trial verifies the resulting command afterwards. [Measurement driver](../tools/ci/spec-hot.py)

| Workload | Earlier correct Tonari version | Optimized Tonari | Bash | Trials |
| --- | ---: | ---: | ---: | ---: |
| 160 Ctrl-B / Ctrl-F pairs, then edit and submit | 1.122 | 0.283 | 0.882 | 27 |
| 160 Left / Right pairs, then edit and submit | 1.646 | 0.584 | 1.621 | 27 |
| Unique variable Tab among 10,000 shell variables | 1.979 | 0.062 | 134.358 | 25 |
| Dynamic indexed assignment, 6,000 iterations | | 8.017 | 16.195 | 27 |
| Indexed append, 6,000 iterations | | 7.359 | 17.610 | 27 |
| Empty history listing, 3,000 iterations | | 3.897 | 11.025 | 27 |
| Resize an active prompt and print the new dimensions | | 0.133 | 0.134 | 27 |

For indexed append, a separate 23-pair comparison of the first working and optimized implementation measured 8.451 → 7.754 ms. It removed the reconstructed variable name and its second subscript lookup. The resize comparison with 23 trials measured 0.151 → 0.116 ms when the editor reused the dimensions already read for the prompt. The previous production build produced the wrong result for the dynamic subscript, empty listing, variable Tab and live resize. Each such timing is marked `MISMATCH` in the release comparison. The physical Mac executable remained 1,499,808 bytes with only libSystem as a dynamic dependency.

Mac 実機の表は中央値（ms）です。左右移動は320キーのあとで挿入・確定した変数値、変数名補完は実際に挿入された候補と展開値まで確認しました。配列の追記では添字を文字列に戻して再解釈する処理を省きました。リサイズの試験では、プロンプト表示後に変更した端末サイズを、いま入力したコマンドが参照できることを確認します。

With 100,000 real history entries, the M1 PTY medians for Tonari / Bash were 0.029 / 0.019 ms for the most recent match, 0.262 / 0.543 ms for a distant match, and 0.018 / 0.500 ms on a forward revisit (19 trials). Listing all 10,000 filename candidates took 10.684 / 33.595 ms. Listing ten took 0.128 / 0.119 ms (11 trials). 履歴を有効にした実測では、10万件の遠い一致と再訪で差が出ました。直近の一致と10件の候補表示では、この実機では Bash がわずかに速い結果です。[History inputs](../tools/bench_navigation.py) · [Candidate listing](../tools/bench_completion.py)


To measure visible input with a populated line, the physical M1 also received 300 individually acknowledged CJK characters in each of 11 sessions per shell. The initial line was approximately 1,800 bytes. Append latency at p50 / p95 / p99 was 0.011 / 0.012 / 0.015 ms in Tonari and 0.041 / 0.048 / 0.050 ms in Bash. Repeated insertion near the beginning measured 0.026 / 0.040 / 0.044 ms and 0.158 / 0.206 / 0.210 ms respectively. The check compares the entire edited buffer after each session. [Reproduce with `--size 1800 --steady 300 --runs 11`](../tools/bench_editing.py)

日本語の一文字ずつの描画は、各回で文字が実際に端末に届いてから次を送りました。計3,300回の99パーセンタイルは行末への追加で 0.015 ms、行頭付近への挿入で 0.044 ms でした。数値には疑似端末での入出力が含まれます。




In the macOS CI Oils run, 51 comparable cases took longer in Tonari. Of these, 41 ran `argv.py` or `printenv.py`. All 41 ran faster than Bash in the native-helper control on macOS CI. The remaining ten cover five explicit sleeps, three `stdout_stderr.py` calls and two redirection or subshell scripts. A 25-trial replay of each unmodified script on the physical M1 with Bash 5.2.37 gave Tonari a lower median in all ten. These physical measurements use a different host and Bash version. The original 51 CI measurements stay in the case table. [Mac case replays](compatibility/external-shell/mac-replays.tsv) · [Helper controls](compatibility/external-shell/helpers.tsv.gz)

All four macOS builtin cases above Bash time launch a 100 ms sleep and exercise `fg` or `wait`. On the physical M1 the original medians for Tonari were 124.85–133.24 ms, compared with 130.55–142.96 ms for Bash. Replacing only the sleep duration with zero retained the same per-shell output and status on both sides, and measured 5.06–5.83 ms and 8.27–8.73 ms respectively. The shell still launches and waits for the child. [All four sleep and zero-sleep pairs](compatibility/external-shell/mac-replays.tsv)

macOS CI で Bash より遅かったスクリプトも、補助プログラムを変えた同じ CI と、元の入力を使う M1 実機の再測定で個別に調べました。CI と実機は環境・Bash の版が異なるため、元の結果を併記しています。再実行するには掲載したケース ID の manifest 行を抽出し、ペア計測に `--runs 25` を指定します。

### Optimization level on every script / 全スクリプトでの最適化設定の比較

We built the same runtime with the shipping `-O2` and with `-O3`. Each build ran every one of the 3,645 scripts three times in alternating order with the original upstream helpers. Each row below uses only stable cases with byte-identical outputs and equal status between builds. The ratio is measured time at `-O3` divided by time at `-O2`. A three-trial difference in an individual short case can include scheduler noise. [Case-level compiler comparison](compatibility/external-shell/profiles.tsv.gz) · [Linux profile run](https://github.com/sanohiro/tonari-shell/actions/runs/45716192920)

| Host | Suite | Comparable | Median case ratio | More than 10% faster at `-O3` | More than 10% slower at `-O3` |
| --- | --- | ---: | ---: | ---: | ---: |
| Physical M1 | bensch builtins | 874 | 1.006 | 11 | 24 |
| Physical M1 | Oils | 2,766 | 1.004 | 8 | 16 |
| Linux x86-64 CI | bensch builtins | 875 | 0.994 | 60 | 43 |
| Linux x86-64 CI | Oils | 2,768 | 0.999 | 63 | 73 |

The resulting `-O2` / `-O3` executables were 1,499,808 / 1,582,368 bytes on the physical Mac and 2,006,680 / 2,080,568 bytes on Linux. 全3,645件で同じソースから作った2つのバイナリを比較しました。標準設定 `-O2` を採用しています。`-O3` は両環境でサイズが増え、各ケースの時間比の中央値はすべての組み合わせで 1% 以内でした。

### Native CI and timing controls / ネイティブ CI と追加計測

The native jobs used Bash 5.2.21 on Linux and Bash 5.3.20 on macOS. These medians in milliseconds use 19 trials per shell. The Linux static PIE changed from 1,999,096 to 2,006,680 bytes. The macOS arm64 binary changed from 1,499,776 to 1,499,776 bytes. [Build metadata and raw samples](https://github.com/sanohiro/tonari-shell/actions/runs/45712166512)

| Verified operation | Linux Tonari | Linux Bash | macOS Tonari | macOS Bash |
| --- | ---: | ---: | ---: | ---: |
| 6,000 dynamic indexed assignments | 4.801 | 9.502 | 9.413 | 31.220 |
| 6,000 indexed appends | 3.514 | 9.783 | 7.822 | 24.483 |
| 3,000 empty history listings | 0.662 | 4.585 | 3.647 | 15.117 |
| 160 Ctrl-B / Ctrl-F pairs | 0.195 | 0.812 | 0.401 | 1.020 |
| 160 Left / Right pairs | 0.372 | 1.341 | 0.812 | 1.848 |
| Resize and accept | 0.084 | 0.111 | 0.140 | 0.189 |
| Unique variable Tab among 10,000 names | 0.055 | 226.931 | 0.068 | 147.635 |

We repeated eight PTY cases for which Linux's original first-byte observation was slower, comparing the time from submitting a command line to receiving its expected output and exit status. Each median below uses 41 trials per shell and host. The two-line integer test was submitted on one line while preserving the immediate read of `$?`. [Native reruns](https://github.com/sanohiro/tonari-shell/actions/runs/45714697709)

| bensch case, output and status verified | Linux Tonari | Linux Bash | macOS Tonari | macOS Bash |
| --- | ---: | ---: | ---: | ---: |
| `posix_core/94` | 0.103 | 0.125 | 0.345 | 0.363 |
| `posix_untested_auto/6` | 0.100 | 0.142 | 0.367 | 0.414 |
| `posix_gaps_auto/92` | 0.106 | 0.161 | 0.315 | 0.361 |
| `posix_basic_auto/16` | 0.098 | 0.138 | 0.253 | 0.343 |
| `posix_core/112` | 0.101 | 0.134 | 0.351 | 0.321 |
| `posix_core/1` | 0.087 | 0.112 | 0.234 | 0.293 |
| `posix_basic_auto/75` | 0.092 | 0.120 | 0.283 | 0.266 |
| `posix_extended_auto/24` | 0.094 | 0.135 | 0.246 | 0.371 |

Linux の上流 PTY で最初のバイトが遅く届いた項目を再測定しました。表は実際の出力と終了状態が届くまでの時間（ms）です。範囲外の項目についても最初の実測値を個別表に残しています。

| Native host | Isolated helper | Source cases | Stable identical outcomes | Median original ratio | Median native-helper ratio |
| --- | --- | ---: | ---: | ---: | ---: |
| Linux x86-64 | `argv.py` | 333 | 273 | 0.960 | 0.521 |
| Linux x86-64 | `printenv.py` | 42 | 32 | 0.965 | 0.515 |
| macOS arm64 | `argv.py` | 333 | 271 | 0.876 | 0.498 |
| macOS arm64 | `printenv.py` | 42 | 31 | 0.880 | 0.494 |

All 27 comparable Oils cases above Bash time in the main Linux run used one of these two Python 2 helpers. Replacing just that helper placed all 27 below Bash time in the control. The original Linux run still has 27 misses. The two helper subsets may overlap. The ratio is calculated per case before taking the median. [Per-case helper comparison](compatibility/external-shell/helpers.tsv.gz)

Oils 公式の入力と補助プログラムで測った値が本表の出発点です。補助プログラムを置き換えた実験では、各シェルについて標準出力・標準エラー・終了状態を元と照合しました。上流の試験を実際に動かす時間と、補助プログラムの起動コストを減らした場合の時間比を両方残しています。

## 2026-11-26 · POSIX assignment and redirection order / 代入とリダイレクトの順序

The original yash case `simple-p.tst:18` passed 11/11 times on native Linux x86-64 and macOS arm64 with release `8c31058`. Median time for its passing execution was 1.365 ms on Linux and 7.949 ms on macOS. Both Bash and previous Tonari failed its stderr assertion on every trial. The loops below have the same validated output and exit status across shells. Each iteration runs a prefix assignment, `true`, and a real file redirect on descriptor 3. Times are medians in milliseconds for 3,000 iterations. [Native release samples and host details](https://github.com/sanohiro/tonari-shell/actions/runs/45702341425) · [Benchmark inputs](../tools/ci/yash-throughput.py)

| Native host | Prefix | Trials | Comparison Tonari | Final Tonari | Bash |
| --- | --- | ---: | ---: | ---: | ---: |
| Physical M1 | `v=x` | 17 | 39.637 | 37.962 | 50.997 |
| Physical M1 | `v=$(printf x)` | 17 | 41.266 | 41.003 | 2,504.648 |
| Linux x86-64 | `v=x` | 13 | 6.373 | 6.583 | 16.524 |
| Linux x86-64 | `v=$(printf x)` | 13 | 7.589 | 8.994 | 733.894 |
| macOS arm64 | `v=x` | 13 | 36.039 | 36.463 | 54.714 |
| macOS arm64 | `v=$(printf x)` | 13 | 34.236 | 33.109 | 2,653.015 |

The M1 comparison uses the first working implementation, which always installed temporary descriptors before expanding a prefix. Final Tonari skips that bookkeeping for infallible literal assignments with literal file redirects and ordinary literal arguments. An earlier paired M1 run measured 38.903 to 37.061 ms on the literal loop (13 trials). The CI comparison uses the previous main revision `eea584d`. The Linux expanded loop costs 1.405 ms more per 3,000 commands than the previous revision. A real substitution that reads the newly installed descriptor is covered by the direct shell regression. Stripped Linux grew by 6,944 bytes and macOS CI by 16 bytes. [Regression inputs](../tests/shell.py) · [POSIX verdict review](compatibility/yash-posix-followup/README.md#posix-verdict-review)

実機 M1 の比較対象は正しい結果を返す最初の実装、CI の比較対象は修正前の main です。定数代入では副作用も失敗も生じないことを確認できた場合にだけ追加の FD 保存・復元を省きます。Linux で動的な代入に増えた時間も上表に含めています。再現には `tools/ci/yash-throughput.py` に `--case literal-prefix-redirect --case expanded-prefix-redirect` と比較する3つの実行ファイルを指定します。

## 2026-11-26 · Bash-passing POSIX cases / POSIX 互換性修正後の性能

The three-run comparison covers 11,079 cases per host, including the generated signal tests. The table gives the median of the per-case Tonari/Bash ratios. The last column counts cases that still took at least as long as Bash when every initial miss of the 2/3 target was repeated 11 times. [Case tables and replay method](compatibility/yash-posix-followup/README.md)

| Native host | Joint passes | Median ratio | At most 2/3 on the first sweep | At least Bash time on replay |
| --- | ---: | ---: | ---: | ---: |
| Linux x86-64 | 9,311 | 0.430 | 9,037 | 5 |
| macOS arm64 | 9,310 | 0.478 | 8,640 | 0 |

Linux の共有標準入力で1,500行の代入を実行する時間は、変更前 3.31 ms、修正後 0.511 ms、Bash 1.997 msでした。`#!` のない実行ファイルを30回続けて呼ぶと、M1 で 90.736 ms から 24.655 ms に短縮しました。Bash は 30.342 ms でした。外部プログラム100回の起動は同じランナーの C 対照と併記しています。[Shared stdin and process launches](compatibility/yash-posix-followup/throughput.tsv) · [Executable text](compatibility/yash-posix-followup/executable-text.tsv)

<a id="yash-posix"></a>

## 2026-11-25 · POSIX sh workloads / sh モードの項目別計測

The same pinned yash inputs run on native Linux x86-64 and macOS arm64. The full record links every case to its assertion results, timed samples and observed Rust functions, with a separate total per fixture. [Comparison and case tables](compatibility/yash-posix/README.md) · [Full native samples](https://github.com/sanohiro/tonari-shell/actions/runs/45615699784) · [Higher-repeat measurements](https://github.com/sanohiro/tonari-shell/actions/runs/45616001148)

The physical Apple M1 comparison uses `a5ea7db` (first working sh-mode implementation), `10e63fd` and Bash 5.2.37. One warmup, 61 shuffled samples for startup and 17 for each repeated workload. Every sample validates stdout, stderr and exit status against Bash. Times are wall-clock medians in milliseconds.

| M1 workload | First | Tonari | Bash | Tonari / Bash |
| --- | ---: | ---: | ---: | ---: |
| Start and execute `:` | 3.335 | 3.300 | 5.894 | 0.560 |
| 10,000 special builtin prefixes | 18.227 | 16.735 | 34.748 | 0.482 |
| 12,000 builtin writes | 27.528 | 27.285 | 51.395 | 0.531 |
| 100 absolute external launches | 102.443 | 102.582 | 163.733 | 0.627 |
| 500 aliases in one compound | 6.706 | 4.253 | 7.454 | 0.571 |
| 3,000 aliases in one compound | 92.554 | 8.517 | 14.122 | 0.603 |
| 1,500 assignment lines on stdin | 5.453 | 5.414 | 7.210 | 0.751 |

変数の接頭代入では準備済みの名前と値を移動し、エイリアスでは後続の全トークンの移動とソース全体の繰り返し保存を省きました。通常の外部起動では不要な `posix_spawn` 属性を省略しましたが、M1 の100回起動では初回実装に対して測定上の改善はありません。3,000回のエイリアスは Bash 比0.603でした。共有標準入力の1,500行は改善後も Bash 比2/3に届きませんでした。M1 のリリースサイズは変更前 `d858d41` の1,450,016バイトから1,466,560バイトになり、動的依存先は引き続き libSystem のみです。[Raw M1 samples](compatibility/yash-posix/throughput-m1.jsonl) · [Reproduction driver](../tools/ci/yash-throughput.py)

On Linux x86-64 the final 3,000-alias group took 5.762 ms against 10.155 ms for Bash. On the macOS arm64 CI runner the corresponding medians were 11.070 and 20.537 ms. One hundred external program launches remained above the 2/3 target on both CI hosts, at 51.455 / 72.122 ms and 230.386 / 300.692 ms respectively. The earlier working implementation on the same runners measured 52.881 and 212.507 ms. The physical M1 and both CI samples therefore give no repeatable external-launch speedup for this change. [All repeated workloads by host](compatibility/yash-posix/throughput-native.tsv)

The shared-stdin experiment keeps the command text and the input descriptor identical and changes the seekable reader's capacity in a disposable build. There are 17 measured runs per executable after warmup. The short workload executes 1,500 scalar assignments. Medium lines carry 600-byte values and long lines carry 16,000-byte values. The shared-read workload consumes the following physical line inside the script. [Native buffer experiment](https://github.com/sanohiro/tonari-shell/actions/runs/45617420882) · [Inputs](../tools/ci/yash-stdin.py)

| Host | Shared stdin | 512 B, ms | 8 KiB, ms | 32 KiB, ms | Bash, ms |
| --- | --- | ---: | ---: | ---: | ---: |
| Linux x86-64 | short | 1.668 | 1.720 | 1.723 | 1.653 |
| Linux x86-64 | medium | 3.728 | 3.516 | 4.212 | 8.402 |
| Linux x86-64 | long | 6.489 | 5.705 | 5.705 | 20.504 |
| Linux x86-64 | shared read | 1.683 | 1.741 | 1.733 | 2.458 |
| macOS arm64 | short | 5.510 | 5.353 | 5.280 | 6.890 |
| macOS arm64 | medium | 8.170 | 8.379 | 10.448 | 18.291 |
| macOS arm64 | long | 12.331 | 10.860 | 10.316 | 34.737 |
| macOS arm64 | shared read | 5.882 | 5.875 | 5.891 | 9.060 |

512バイトは Linux の短い入力を約0.05 ms縮める一方、長い行は両OSで遅くなりました。32 KiBでは600バイト幅の入力が両OSで遅くなり、総合では8 KiBを維持しました。標準入力のオフセットは `read` や子プロセスと共有するため、先読みした内容を実行前に正しく戻す必要があります。

On the Linux recheck the kernel's core pattern points to `systemd-coredump`. The soft core-size limit was zero. A second run emitted a single byte immediately before the real shell builtin `kill`, then timed until the parent reaped the process. With SIGSEGV, Tonari spent 1.477 ms before the marker and 157.781 ms afterwards. Bash spent 2.198 and 175.468 ms respectively. With SIGTERM, the corresponding times were 0.388 and 0.061 ms for Tonari and 0.911 and 0.148 ms for Bash. Thus a fatal-signal case can measure a substantially different operation from ordinary shell startup. The marker-to-reap interval includes the builtin, kernel, handler and scheduler. [Native signals and samples](https://github.com/sanohiro/tonari-shell/actions/runs/45616001148) · [Split measurement](../tools/ci/yash-signals.py)

Linux `kill1-p.tst:24` only prints the name of signal 14. Its three-sample medians were 1.451 ms for Tonari and 1.203 ms for Bash. On the physical M1, the exact stdin script `kill -l 14` took 3.991 / 6.948 ms and a loop of 5,000 lookups with every output line checked took 12.464 / 26.539 ms (17 interleaved samples). The Linux observation remains in the above-target table. In the eleven-trial Linux recheck, `shift-p.tst:19` moved from a ratio of 1.316 to 0.576 and `path-p.tst:54` from 1.222 to 0.588. [Per-case repeats](compatibility/yash-posix/above-target.tsv)

<a id="configure-pairs"></a>

## 2026-11-25 · Why a full configure can lose to Bash / 個別の処理が速くても configure が逆転した理由

The previous macOS CI result (20.484 s Tonari, 19.488 s Bash) measured the entire configure. The three original Tonari samples were 20.763, 19.267 and 20.484 s. Bash took 20.737, 19.488 and 17.419 s. Those samples retain total elapsed time only. We repeated the comparison with the same absolute interpreter path, fresh build path and compiler on both sides. We alternated the order and checked all progress results, the generated header, the config.status interpreter, exit status and stderr. A separate diagnostic copy timed the actual compiler and its generated executables within each run. [Original samples](https://github.com/sanohiro/tonari-shell/actions/runs/45562340445) · [Paired runs before the change](https://github.com/sanohiro/tonari-shell/actions/runs/45579287698) · [Driver](../tools/ci/configure-pairs.py)

変更前の macOS CI では、計測用の6組中3組で Tonari と Bash の順位が逆転しました。以下はその3組の内訳で、正の値は Tonari のほうが長いことを示します。各行は同じ組の実測です。「その他」にはシェル本体、計時対象外の外部コマンド、ファイル操作、計測器、スケジューリングが入ります。両方とも毎回コンパイラを229回、生成した検査プログラムを46回実行しました。別に実行した計測器なしの6組では Tonari が4勝、Bash が2勝でした。[イベントと実行順](https://github.com/sanohiro/tonari-shell/actions/runs/45579287698)

| Previous macOS CI, Tonari minus Bash (s) | Compiler | Generated tests | Other elapsed | Whole run |
|---|---:|---:|---:|---:|
| Pair 3 | +0.461 | +0.083 | +0.536 | +1.080 |
| Pair 4 | +1.055 | −0.013 | +0.128 | +1.170 |
| Pair 5 | +1.281 | +0.031 | −0.218 | +1.094 |

A second native run recorded the compiler’s kernel-reported user and system CPU time with `wait4`. In macOS pair 1, Tonari took 1.991 s longer overall. Compiler elapsed time was 1.762 s longer, and its charged CPU time was 1.645 s higher. Of the 229 compiler calls, 156 took longer elapsed time in invocation order. In pair 2 the compiler was 2.155 s faster under Tonari. In pair 4 the compiler was 0.244 s faster, but the other elapsed time excluding the generated probes was 1.537 s longer. The records localize elapsed time and CPU time to these operations. The underlying host-level cause remains undetermined. On the Linux x86-64 runner, the six uninstrumented pairs all favored Tonari by 0.265–0.349 s. [Both shells’ wall time, CPU time and individual child records](https://github.com/sanohiro/tonari-shell/actions/runs/45582195287)

The release had also been doing extra filesystem work. On the physical M1, GNU Hello invoked `cat` 218 times with an expanded here-document on fd 0 followed by a file open on fd 1. It also used other redirection orders. Across the entire configure, Tonari opened 261 here-inputs and created 128 temporary files, ranging from 514 to 53,335 bytes. The new version created zero for those same 261 inputs. Both builds produced the same header and all 240 checks. The count came from separate diagnostic builds that recorded calls to `here_input::open` and `temporary`. All release timing below excludes these counters. [Implementation and reader behavior](engineering-notes.md) · [Benchmarked code](https://github.com/sanohiro/tonari-shell/commit/026d8a2)

A separate untimed M1 run recorded the compiler argument vector for every invocation and SHA-256 of each named C, assembly or preprocessed source argument. The two shells issued the same 229 compiler argument vectors in the same order. All 222 calls with named source files supplied byte-identical source. The other seven calls had no such named input. The 240 checks and `config.h` matched. The final build repeated that comparison and also inspected the exported environment in a clean startup. The differences were `SHLVL` after configure re-executed the shell, `_` for every call and `PWD` on 16 calls. The working directory was identical. Replaying the two captured environments directly with the same C source and compiler gave medians of 28.62 / 28.96 ms for compilation and 57.94 / 58.83 ms for compilation and linking (Tonari environment / Bash environment, 64 runs). In this M1 control the compiler took slightly less time with the Tonari environment. [Physical samples](native-2026-11-25/configure-m1.json)

起動だけを見ると、最初の修正版の macOS CI で、起動済みシェルから外部プログラムの `main` までの中央値は Tonari **2.128 ms**、Bash **3.030 ms**、子が終了を始めて親が処理を再開するまでは **0.183 / 0.222 ms** でした。Linux x86-64 は順に **0.303 / 0.430 ms**、**0.094 / 0.110 ms** でした。各条件384回の測定です。コンパイラで頻出するログ fd の複製を追加した場合、子に入るまでは macOS **2.120 / 2.928 ms**、Linux **0.304 / 0.442 ms** でした。[子と親で対応づけたタイムスタンプ](https://github.com/sanohiro/tonari-shell/actions/runs/45580598108)

The final release uses the direct launch path when a quoted positional parameter or scalar supplies the absolute executable in a command substitution. The following fresh-directory measurements rotate the previous release (`57e91ba`), the final release (`819a255`) and Bash on the same machine. Each shell has one warmup and six measured full runs. On CI a fourth build with opt-level 3 rotates through the same experiment. Warmup builds the configured program, runs its checks and verifies its output. [Final native CI samples, binaries and host records](https://github.com/sanohiro/tonari-shell/actions/runs/45584252377) · [M1 samples](native-2026-11-25/configure-m1.json)

| Real GNU Hello configure (s) | Previous | Final | Bash | Final / Bash |
|---|---:|---:|---:|---:|
| Physical M1 | 26.337 | 26.032 | 27.583 | 0.944 |
| macOS arm64 CI | 15.701 | 15.434 | 16.042 | 0.962 |
| Linux x86-64 CI | 6.129 | 6.131 | 6.430 | 0.953 |

同じ配布版で、外部コマンドに入力を渡す処理と、外部コマンドの出力を取り込む処理を測り直しました。各欄は「以前の Tonari → 最終版 / Bash」のミリ秒で、実行回数は M1 が各15回、両 CI が各41回です。Bash は M1 が5.2.37、macOS CI のこの短時間テストが5.3.20、Linux が5.2.21です。[短時間テストと p95](https://github.com/sanohiro/tonari-shell/actions/runs/45584252377)

| Workload (repetitions per sample) | Physical M1 | macOS arm64 CI | Linux x86-64 CI |
|---|---:|---:|---:|
| Here-document → external `cat` → file (120) | 350.64 → 231.47 / 242.69 | 619.54 → 348.67 / 399.78 | 55.00 → 55.23 / 67.87 |
| Here-string → captured external `cat` (120) | 341.88 → 134.28 / 298.58 | 587.86 → 339.12 / 624.74 | 38.99 → 39.17 / 102.07 |
| Here-string → `read -r` (120) | 25.18 → 1.10 / 139.06 | 57.95 → 1.38 / 246.13 | 0.68 → 0.67 / 86.69 |
| Captured program passed as `"$1"` (96) | 160.27 → 106.03 / 169.26 | 306.13 → 218.27 / 325.62 | 38.40 → 29.68 / 48.34 |
| Captured program passed as `"$tool"` (96) | 160.90 → 105.54 / 170.05 | 263.95 → 185.94 / 286.10 | 38.43 → 29.88 / 48.51 |

計測器を入れた独立の実験では、実機 M1 の変更前でコンパイラと生成した実行ファイル内の合計が中央値21.00秒、最初の修正版の Linux x86-64 で6.46秒でした。同じ各実験で計測器なしの Bash の2/3はそれぞれ18.96秒、5.69秒です。今回の最終版も実 configure 全体の 2/3 には届いていません。macOS CI ではコンパイラ以外の区間でも秒単位の変動を観測しました。実機の旧版ペアの一部はローカルの開発作業と重なりました。最終版の実機ベンチは順次実行しています。

最終版は Rust 58件を通過し、M1 のシェル試験は229件中227件通過、OS固有の2件をスキップしました。互換性の既存判定は M1 の1,411件、Debian x86-64 の1,525件とも変更前と一致しました。配布用バイナリは M1 で1,450,016バイト、追加の動的ライブラリなし。Linux x86-64 は strip 済みの静的 PIE で1,952,344バイト（変更前より1,760バイト増）です。macOS CI の20ジョブの測定は各31回で Tonari 180.10 ms、Bash 179.94 ms、以前の Tonari 168.23 ms でした。[正確性・バイナリ・ジョブの全記録](https://github.com/sanohiro/tonari-shell/actions/runs/45584252377)

In the previous review, the luish build was almost tied on hosted macOS. A new 15-run interleaved comparison took **2.776 s Tonari / 3.049 s Bash**, with the previous Tonari at 2.861 s. The physical M1's upstream `jobs.bg_many@20` ran in **40.32 / 42.81 ms** (31 samples, Tonari / Bash). Timing within the already-running shell, the launch loop for 20 external `sleep 0.02` processes took **8.40 / 8.13 ms** and the final `wait` took **26.78 / 28.17 ms**. These are medians across trials; the actual children run concurrently. These controls used the first here-input release. [luish samples](https://github.com/sanohiro/tonari-shell/actions/runs/45581338139) · [Physical samples](native-2026-11-25/configure-m1.json)

To repeat the whole comparison, run `python3 tools/ci/configure-pairs.py /path/to/hello-2.12.2/configure /path/to/tonari /path/to/bash results`. For a three-way release comparison use `python3 tools/bench_external.py gnu-hello /path/to/hello-2.12.2 /path/to/tonari /path/to/bash --previous /path/to/previous --case 'GNU Hello configure' --runs 6`. For a focused case use `python3 tools/bench_scripts.py /path/to/tonari --bash /path/to/bash --previous /path/to/previous --timing started --case heredoc-external-file --runs 15`.

<a id="external-case-review"></a>

## 2026-11-25 · Performance and implementation review of 147 workloads / 147項目の実装と実測

Each row in the ledger identifies the operation, its source functions, the implementation decision and the native measurements. The shipping release is `350959e`, the comparison release is `135e4bb`. Each CI timing job rotated Bash, the previous release, the shipping release and an `-O3` build of the same source. The reference was Bash 5.2.37 on macOS and 5.2.21 on Ubuntu x86-64. The counts below are **at or below two-thirds of Bash time / faster than Bash / supported**. [Per-case review](external-shell-review.md) · [Raw values and observed functions](external-shell-review.csv) · [Native timings and release hashes](https://github.com/sanohiro/tonari-shell/actions/runs/45562340445)

全147項目について、スクリプトが実際に行う処理、通る関数、削れる処理と残す理由を記録しました。表は **Bash の所要時間の 2/3 以下 / Bash より速い / 比較成立** の件数です。unixwin は従来から掲載している50項目で、上流の全4,302項目から選んだものです。ShellSpec の空の計時本体と `print` は両環境で比較できません。macOS の `expr substr` と、環境に存在しない外部 `true` のパスも個別に明記しました。[項目別のソースと判断](external-shell-review.md)

| Suite | Published | macOS arm64 | Linux x86-64 |
|---|---:|---:|---:|
| shellspec | 70 | 61 / 67 / 67 | 45 / 68 / 68 |
| fumiyas | 17 | 15 / 16 / 16 | 15 / 16 / 16 |
| unixwin | 50 | 39 / 50 / 50 | 41 / 50 / 50 |
| luish | 7 | 5 / 7 / 7 | 5 / 7 / 7 |
| gnu-hello | 3 | 0 / 2 / 3 | 0 / 3 / 3 |
| **Total** | 147 | 120 / 142 / 143 | 106 / 144 / 144 |

実装を変更した経路を測る項目は74件、既存の経路を確認して維持した項目は62件、複数の経路を個別に調べた統合試験は9件でした。両方の CI で旧版と正しく比較できた141項目のうち、中央値が両方で10%以上短くなったのは40件、両方で10%以上長くなったのは0件です。旧版と Bash を分母にした所要時間の比を各項目に併記しました。[全項目の比較](external-shell-review.md)

| Elapsed ms, Tonari / Bash | macOS arm64 CI | Linux x86-64 CI | Physical M1 |
|---|---:|---:|---:|
| startup.empty_c | 5.59 / 10.52 | 0.23 / 0.64 | 4.94 / 8.27 |
| funcs.redefine | 7.08 / 16.80 | 0.67 / 3.63 | 5.17 / 11.80 |
| expand.nested_cmdsubst | 6.12 / 976.67 | 1.22 / 429.71 | 6.10 / 1,345.36 |
| strings.concat_subst | 9.61 / 83.05 | 1.98 / 23.35 | 6.95 / 61.47 |
| subst.cmd_ext_date | 451.37 / 538.08 | 34.01 / 55.33 | 174.19 / 274.16 |
| jobs.bg_many@20 | 183.97 / 190.63 | 23.79 / 25.27 | 47.31 / 46.15 |
| strings | 388.79 / 1,039.81 | 378.88 / 750.03 | 309.58 / 748.75 |
| functions | 305.98 / 951.86 | 298.30 / 806.28 | 206.68 / 554.09 |
| build | 3,133.60 / 3,147.95 | 434.18 / 621.54 | 1,561.65 / 2,187.93 |
| configure syntax check | 24.90 / 30.00 | 23.55 / 23.85 | 16.25 / 26.14 |
| GNU Hello configure | 20,483.70 / 19,488.42 | 9,337.47 / 9,859.86 | 28,766.37 / 30,121.75 |

On hosted macOS, GNU Hello configure took 1.051 times as long as Bash. Tonari finished every other supported macOS workload and all supported Linux x86-64 workloads faster than Bash. The real GNU Hello configure includes the compiler and generated test executables. Each sample used an empty build directory and verified config.h and the config.status interpreter. Warmup also built the program and ran `make check`. [Direct measurements of compiler and probe waits](#configure-foreground)

直前の段階でも別のランナーで、`adbde41`、`aad5e23`、Bash の順を入れ替えて再検証しました。GNU Hello の実 configure は各7回の中央値で、macOS が **22.905 / 21.195 / 22.382 秒**、Linux が **6.478 / 6.467 / 6.610 秒** です。同じ macOS 再試験で20ジョブの待機を31回測ると **179.98 / 195.84 / 190.68 ms** でした。値はすべて `adbde41` / `aad5e23` / Bash です。[独立した再測定と全サンプル](https://github.com/sanohiro/tonari-shell/actions/runs/45560988354)

全ファイル名を展開する `glob.star_all@300` は、macOS の全項目測定（各16回）で旧版 5.68 ms、採用版 8.43 ms、Bash 37.32 ms でした。同じコミット、同じスクリプトを使い、別の macOS arm64 ランナーで各64回、旧版・採用版・Bash・O3 の順を回して再測定すると、旧版 **3.445 ms**、採用版 **3.065 ms**、Bash **19.635 ms** でした。M1 実機でも旧版 4.90 → 採用版 4.69 ms でした。全項目表には最初の16回の結果をそのまま残しています。[64回の全サンプルとビルド情報](https://github.com/sanohiro/tonari-shell/actions/runs/45565017544)

**実機での変更前後。** 次の数字はミリ秒で、同じ M1 上の配布設定ビルドです。各比較で実行順を回し、標準出力、標準エラー、終了状態を照合しました。「変更前」はそれぞれの改善を入れる直前の版です。小さい引数列・大きい引数列の関数呼び出しも比較し、1024引数の転送は 21.37 → 22.90 ms（Bash 266.53 ms）でした。不要な引数移動を除いても、この条件では経過時間の短縮は確認できませんでした。

| M1 workload | Before | After | Bash | Timed runs per shell |
|---|---:|---:|---:|---:|
| Register the same function 100,000 times | 18.95 | 15.28 | 111.58 | 11 |
| Slice three characters from a 64 Ki-character variable 1,800 times, before/after borrowing | 9.86 | 6.65 | 326.06 | 7 |
| Read that variable’s UTF-8 length 1,800 times | 16.28 | 13.17 | 81.61 | 7 |
| Replace the first delimiter in a short string 40,000 times | 32.43 | 29.99 | 79.39 | 11 |
| Postincrement an ordinary decimal with `let` 40,000 times | 12.23 | 11.14 | 79.91 | 11 |
| Capture external `cut` with a here-string 100 times | 252.53 | 173.23 | 358.58 | 11 |
| Expand 100,000 unquoted words 20 times | 61 | 42 | 252 | 11 |
| Capture a list of three printf calls containing a newline format 250 times, after shell startup | 186.85 | 0.89 | 227.79 | 15 |

前の実装では、大きな変数の冒頭を切り出すために全文を複製し、全文の文字数を数えていました。現在は保存値を借用し、必要な UTF-8 の文字境界まで走査します。関数の再定義では、同じソースの同じ本体を登録済みなら再挿入を省きます。コマンド置換内の外部コマンドは、その呼び出しにだけ有効な探索結果を使って fd を渡せるので、親の hash 表に副作用を残しません。[Bash witnesses](../tests/shell.py) · [Large field-splitting control](https://github.com/sanohiro/tonari-shell/actions/runs/45553655231)

An additional control outside the published 147, with several printf calls in one substitution, exposed a false positive in the child-isolation check. A literal `n` anywhere in a format containing `%` could force a fork. Tonari now checks for a count conversion after each percent using the formatter’s flags and length modifiers. A list that really assigns a byte count via `%n` still runs in its private environment. On the M1, 100 such captures took 74.18 ms versus 72.84 ms previously and 99.18 ms in Bash. Reproduce with `python3 tools/bench_scripts.py ./release/tonari --bash /path/to/bash --case printf-list-newline --case printf-list-count --timing started`. [Paired native controls](https://github.com/sanohiro/tonari-shell/actions/runs/45562343811) · [Output and isolation witnesses](../tests/shell.py)

複数の printf を含む置換で、改行の `\n` を変数への書き込みとして扱い、余計な子プロセスを作る箇所を見つけました。`%n` が本当に書き込む値は後続のコマンドから見え、親の変数は保たれることを照合しました。改行の250回は CI でも旧版から macOS 124.429 → 0.691 ms、Linux 33.939 → 0.491 ms になりました。本当に書き込む100回は macOS 70.450 → 78.830 ms、Linux 14.026 → 13.973 ms でした。追加で、絵文字を含む部分文字列と置換1,920例、算術の境界値・配列・名前参照64例を Bash で照合しました。

Earlier controls during this review also compared pure builtin captures with parent signal traps, short writers on a real pipe, array length and in-place concatenation. On the physical M1, 250 captures of a function returning `echo 1` took 141.19 → 4.03 ms (Bash 178.48), 120 short `printf | cut` captures took 212.51 → 137.04 ms (Bash 338.79), and 40,000 self-prefixed eight-byte concatenations took 315.63 → 22.11 ms (Bash 18,782.32). Discarding complete top-level trees during large syntax checks cut peak RSS from about 24.5 to 15.6 MB. An alternative that chunked input at 32 KiB slowed the M1 syntax check from 17.23 to 25.36 ms and was discarded. [Parser control](https://github.com/sanohiro/tonari-shell/actions/runs/45552486120) · [Engineering notes](engineering-notes.md)

ShellSpec reports operations per second. Every host reverses shell order for a second independent pass, with one warmup second and one scored second for each shell. Elapsed ratios invert throughput. Other suites use medians after one warmup and rotate shell order. CI uses three timed samples per shell, except hosted macOS unixwin (16) and luish (9). Physical M1 adds unixwin (9), luish (5), GNU Hello (3), and two ShellSpec orders with the three distribution/reference binaries. Physical M1 fumiyas does not have a complete timing series. Individual short samples on the hosted runners varied substantially. A 40-sample identical-binary macOS control produced medians of 7.17 and 7.09 ms with individual samples from 4.46 to 16.46 ms. [Identical-binary control](https://github.com/sanohiro/tonari-shell/actions/runs/45556912758)

M1 実機では配布版の対話操作も検証しました。PTY を通じて、入力を送ってから応答が画面に現れるまでを測っています。ファイル補完の行は Tab に続けて送ったキーが表示されるまでの時間で、計時後に補完済みの行も照合しました。起動は51回、入力と履歴は15回、ファイル補完は13回です。[入力試験](../tools/bench_editor_input.py) · [補完試験](../tools/bench_completion.py)

| Physical M1, ms | Tonari median | Tonari p95 | Bash median | Bash p95 |
|---|---:|---:|---:|---:|
| 非対話起動から `-c :` 終了 | 2.763 | 3.035 | 5.822 | 6.740 |
| 対話起動から最初のプロンプト | 5.073 | 10.283 | 8.429 | 14.753 |
| 17文字の一括入力 | 0.092 | 0.194 | 0.156 | 0.556 |
| 16 KiB 貼り付けと後続キー | 2.469 | 5.272 | 18.508 | 99.369 |
| 10万件の履歴で Ctrl-R | 0.261 | 0.400 | 0.648 | 0.807 |
| 10万ファイルで Tab に続けたキーの表示 | 0.199 | 0.443 | 122.527 | 181.251 |

同じソースを一律に `-O3` でビルドした場合も全項目で試しました。配布設定に対し所要時間が10%以上短い件数 / 10%以上長い件数は、macOS は 143件中 20件 / 18件（全項目の比の中央値 0.988）、Linux は 144件中 0件 / 1件（全項目の比の中央値 0.993）でした。対象 CPU による実装分岐は追加していません。[設定別の実測値](external-shell-review.csv)

LLVM coverage was collected separately from release timing. It recorded at least one inspected source function for **143 macOS and 144 Linux cases**. The per-case CSV distinguishes unavailable samples and any function visible only in source inspection. The profiler uses actual source positions and executed function counts. Timings and correctness checks use independent drivers. ShellSpec includes a one-iteration observable-result witness. The fumiyas diagnostic shortens loop counts and runs the timed body in the instrumented process so its counters can be written. The timing runs always use the original upstream workload. [Linux source profiles](https://github.com/sanohiro/tonari-shell/actions/runs/45562373504) · [Coverage driver](../tools/ci/trace-external-paths.py) · [ShellSpec output checks](../tools/ci/check-shellspec.py)

配布バイナリの実時間と、診断ビルドの通過関数は別々に測りました。macOS arm64 と Linux x86-64 の順で、CI 配布バイナリのバイト数は **1,449,872 → 1,466,496 / 1,933,016 → 1,950,584**（旧版 → 採用版）です。Linux は静的 musl PIE、macOS の動的リンク先は libSystem のみです。物理 M1 では Rust の58テストが通り、シェル統合テストは227件中225件成功・OS 固有の2件スキップでした。参照照合は macOS 1,411件、Debian 1,525件。どちらも名前付きユーザーのチルダ展開が Bash と一致するようになり、ほかの判定の変化はありませんでした。

<a id="configure-foreground"></a>

## 2026-11-25 · Child environments and the full configure budget / 子プロセスの環境と configure 全体の目標

GNU Hello 2.12.2 ran its distributed `configure --disable-nls --cache-file=/dev/null` with `CC=/usr/bin/cc` in a fresh directory for every sample. Each host rotated the previous Tonari (`ce1e766`), the release with the inherited-variable lookup change (`c15db28`), and Bash. The table gives the median of three timed runs after one warmup per shell. The warmup also ran `make -j2 check` and verified the executable's output. Every timed run checked `config.h` and the interpreter in `config.status`. [Native CI runs and samples](https://github.com/sanohiro/tonari-shell/actions/runs/45546618314) · [Benchmark driver](../tools/bench_external.py)

| Native host | Previous Tonari (s) | Tonari (s) | Bash (s) | Bash × 2/3 (s) | Tonari / Bash |
|---|---:|---:|---:|---:|---:|
| Linux x86-64 CI | 8.246 | 8.105 | 8.507 | 5.671 | 0.953 |
| macOS arm64 CI | 21.954 | 21.841 | 20.825 | 13.883 | 1.049 |
| Physical M1 | 29.879 | 28.448 | 30.674 | 20.449 | 0.927 |

On the physical M1, the raw release times were 27.292, 29.358 and 28.448 s. Bash took 29.503, 30.674 and 30.675 s. Hosted macOS was sensitive to the run. Its three release times spanned 20.105–22.073 s and Bash spanned 20.614–22.648 s. All three hosts missed the two-thirds target.

In a separate experiment each host rotated the uninstrumented release, Bash and a diagnostic build of the same Tonari source. The diagnostic times synchronous waits after launch returns. It merges overlapping intervals, counts the compiler, its generated test executables and selected system utilities, and excludes shells, make, sleeps launched by the shell and pipelines. A sleep inside a C test is part of that test's runtime. The script, compiler and generated programs run unmodified in all three cases. Each run checks the same header, stderr and all progress checks (251 Linux, 240 macOS). The release and Bash columns below are independent whole-run measurements from this experiment. [Foreground timings and raw events](https://github.com/sanohiro/tonari-shell/actions/runs/45546793668) · [Driver and category definitions](../tools/ci/configure-waits.py)

| Native host | Release (s) | Bash (s) | Bash × 2/3 (s) | Median combined waits (s) | Range of waits (s) |
|---|---:|---:|---:|---:|---:|
| Linux x86-64 CI | 8.709 | 9.107 | 6.071 | 7.332 | 7.315–7.334 |
| macOS arm64 CI | 20.964 | 22.094 | 14.729 | 15.567 | 13.733–15.698 |
| Physical M1 | 28.663 | 30.517 | 20.345 | 25.410 | 24.399–26.903 |

Counting only the waits for the compiler and generated probes gave medians of 6.720 s on Linux (238 compiler calls and 54 probes) and 22.953 s on the physical M1 (225 and 46). Every individual sample on both hosts exceeded the corresponding budget in the second table. A second timer around the actual compiler and generated probes on the Linux profile runner measured 6.321 s in Tonari and 6.367 s in Bash. Both exceed the 5.671 s budget in the first table. On hosted macOS the combined wait including utilities was below budget in one trial. These timings describe the observed hardware, scheduler and compiler. [Compiler timing method](../tools/ci/configure-profile.py)

The inherited-variable optimization also has a direct control. With 2,000 local variables, one exported result and 250 launches of an external `true`, Linux took 90.819 ms versus 117.400 ms previously and 130.961 ms in Bash. Hosted macOS took 427.309 ms versus 419.958 and 646.010 ms, and the physical M1 took 331.797 ms versus 323.322 and 560.645 ms. These component tests used a three-variable input environment and seven timed trials. A physical M1 repeat rotated the shell order through all six permutations for 12 timed runs. It took 300.107 ms versus 318.894 ms previously (Bash 501.042 ms). Inheriting 64 additional variables named `EXPORTED_SETTING_0` through `EXPORTED_SETTING_63`, each set to `yes`, gave 306.837 ms versus 354.890 ms (Bash 513.259 ms). The small-environment Mac measurements varied in direction. Linux and the larger inherited environment on the M1 support keeping the shared implementation.

The stripped x86-64 static PIE grew by 96 bytes to 1,933,016 bytes. The arm64 executables kept their previous sizes (1,433,392 bytes on the physical M1 and 1,449,872 on CI). The physical binary links only to libSystem. All 58 Rust tests passed. The Mac shell suite ran 211 tests with two platform skips. All 1,411 macOS and 1,525 Debian differential verdicts matched the previous release. [Release sizes and Debian audit artifact](https://github.com/sanohiro/tonari-shell/actions/runs/45546618314)

配布版の GNU Hello、システムのコンパイラ、毎回空のビルドディレクトリで実測しました。最初の表は `configure` の起動から終了までの秒数です。Linux と M1 実機では Bash より短く、macOS CI では測定回によって前後しました。Bash の 2/3 にはいずれも届いていません。2つ目の表では、子プロセスの起動がシェルに戻った後から終了を受け取るまでの時間を別ビルドで測っています。Linux ではコンパイラと検査プログラムだけを別の方法で計時しても目標を超えました。変数が多い場合の子プロセスの環境構築には Linux で改善が見られ、両 OS に共通の実装を採用しました。

<a id="configure-latency"></a>

## 2026-11-25 · GNU Hello configure from start to exit / configure 全体の実行時間

GNU Hello 2.12.2 ran its distributed `configure --disable-nls --cache-file=/dev/null` with the same `/usr/bin/cc` in fresh build directories. The columns are elapsed seconds. Each host built and tested the project during warmup, then timed three clean configurations per shell with the first shell rotated each round. The same host ran the previous release (`200a71f`), the new release (`fa9c5cf`) and Bash. Every run checked the generated `config.h` and `config.status` interpreter. The two-thirds target applies to the entire command. The stripped Linux x86-64 static PIE grew from 1,930,008 to 1,932,920 bytes. The physical Mac binary grew from 1,433,376 to 1,433,392 bytes and links only libSystem. [Native results and raw samples](https://github.com/sanohiro/tonari-shell/actions/runs/45536959010)

| Native host | Previous | Tonari | Bash | Target | Tonari / Bash |
|---|---:|---:|---:|---:|---:|
| Linux x86-64 CI | 7.457 | 6.098 | 6.284 | 4.189 | 0.970 |
| macOS arm64 CI | 26.638 | 24.712 | 25.532 | 17.021 | 0.968 |
| Physical M1 | 31.043 | 30.117 | 31.961 | 21.307 | 0.942 |

The macOS CI samples for the new build ranged from 24.11 to 25.13 s, and Bash ranged from 25.28 to 26.53 s. The Linux samples for the new build ranged from 6.090 to 6.114 s.

A separate diagnostic used a small launcher to time the actual compiler and the generated test programs. The intervals start immediately before spawning the real program and end when it finishes. The total is the union of those intervals. The diagnostic instruments a copy of the configure script, verifies the resulting header and logs each invocation. Unmodified full-run timings appear in the table above. On Linux one generated test executes itself again and the outer invocation includes that time. The working-`fcntl.h` check contains a one-second sleep in the compiled C program. [Diagnostic](../tools/ci/configure-profile.py)

| Host and shell | Compiler calls | Compiler seconds | Direct test calls | Test seconds | Combined seconds |
|---|---:|---:|---:|---:|---:|
| Linux x86-64, Tonari | 244 | 3.767 | 54 | 1.023 | 4.789 |
| Linux x86-64, Bash | 244 | 3.747 | 54 | 1.022 | 4.769 |
| macOS CI, Tonari | 229 | 12.320 | 46 | 1.179 | 13.499 |
| macOS CI, Bash | 229 | 10.245 | 46 | 1.213 | 11.458 |
| Physical M1, Tonari | 229 | 9.477 | 46 | 14.872 | 24.349 |
| Physical M1, Bash | 229 | 9.749 | 46 | 13.653 | 23.402 |

On the Linux profiling runner the earlier host detection phase took 761 ms in Tonari and 26 ms in Bash. The reader had parsed a 39,222-byte case statement more than 1,200 times. With the final release the complete upstream helper took 23.9 ms on Linux, down from 559.8 ms in the previous release on the same runner. `config.sub x86_64-linux-gnu` fell from 108.7 to 2.5 ms. An external command writing to inherited fd 5 took 70.7 ms for 250 launches, down from 86.4 ms. On the physical M1 a 17.6 kB loop straddling a 128 KiB buffer boundary took 40.4 ms before repositioning the read window and 5.7 ms afterwards, compared with Bash at 8.8 ms. [Earlier phase trace](https://github.com/sanohiro/tonari-shell/actions/runs/45535633215)

The release passed all 58 Rust tests. The Mac integration suite ran 210 tests with two Linux-only skips, and all 1,411 Mac differential verdicts matched the previous build. The Debian x86-64 audit ran 1,525 feature checks including 83 GNU regression groups and retained every published match from the native comparison inventory. [Debian audit artifact](https://github.com/sanohiro/tonari-shell/actions/runs/45537822602)

Autoconf の結果キャッシュを無効にし、各回で新しいビルドディレクトリを使いました。最初の表は配布版 `configure` の起動から終了までです。修正前・修正後・Bash の順番を回し、各3回の中央値を比較しました。2/3 の合格条件は未達です。Linux ではコンパイラと生成したテストの待ち時間だけで、同じホストの Bash 全体の 2/3 を超えました。2つ目の表は別走行でこの2種類の外部処理を直接計測し、重複する時間を除いた値です。macOS の CI と実機にはテスト実行時間に大きな差があり、それぞれのホストで比較しました。

```sh
python3 tools/bench_external.py gnu-hello "$gnu_hello_source" "$tonari" "$bash" --previous "$previous_tonari"
```

<a id="external-suites"></a>

## 2026-11-25 · Independent shell workloads / 外部シェルベンチマーク

The paired results use native Ubuntu 24.04 x86-64 with its Bash 5.2.21 and native macOS 15 arm64 with Bash 5.2.37. The macOS runner reports an Apple M1 virtual machine with three cores. Counts below refer to individual workloads. The CSV contains both measurements, slower cases and unavailable commands. The local columns cover a physical M1 on macOS 27.2.1. ShellSpec there used a two-second sample and reversed shell order, and the luish and unixwin measurements used five timed trials. The elapsed-time ratio is Tonari / Bash, so a smaller value is better. For ShellSpec throughput it is Bash ops/s divided by Tonari ops/s. [All case measurements](external-shell-benchmarks.csv)

Counts show faster cases / comparable cases, followed in parentheses by the number at or below two thirds of Bash time.

| Suite | Linux x86-64 | macOS arm64 CI | Physical M1 |
|---|---:|---:|---:|
| ShellSpec samples | 68/68 (57) | 45/67 (35) | 67/67 (42) |
| fumiyas sh-benchmark | 16/16 (15) | 16/16 (15) | — |
| unixwin cross-section | 50/50 (42) | 47/50 (37) | 50/50 (40) |
| luish scripts | 7/7 (4) | 6/7 (5) | 7/7 (5) |

- **ShellSpec** ran every directive in all 12 sample files, using the upstream controller and its one-second preparation and measurement settings. Both shells reject the empty loop and lack the `print` builtin. The macOS `expr` also rejects GNU's `substr` syntax. The driver measures loop overhead together with the body. [Upstream samples](https://github.com/shellspec/shellbench/tree/4b04d18ecd170948fcbb52a130c708fd3e08e1af/sample)
- **Fumiyas** ran all 16 original workloads with the original sizes and a shared system zsh to generate the large inputs. The elapsed time comes from each shell's `time` around the original body, after setup. Linux has `/bin/true`. The macOS installation lacks it, so the unmodified fork/exec row is unavailable and a separately labeled row runs the same 40,000 calls to `/usr/bin/true`. A separate check confirmed one million array elements and 50 observable writes by process substitutions. [Original workloads](https://github.com/fumiyas/fumiyas.github.io/blob/d188b4fa60eca66f2bcd9f5a48a3c80a5c4fc307/2013/12/01/sh-benchmark-scripts.sh)
- **unixwin** has 4,302 cases at the pinned revision. We selected the first two in registration order from each of its 19 categories, plus 12 named cases for startup, expansion, functions, pipelines, globbing, data and mixed scripts. The harness uses the upstream fixtures, script generator and original iteration counts. Both shells receive identical work, with one warmup and three timed runs in alternating order on CI. It checks the expected status, output patterns, matching stdout and unexpected diagnostics. The two failing-command loops must each emit 500 diagnostics. Several other cases suppress output in the supplied workload. [Pinned corpus](https://github.com/unixwin/shellbench/tree/4fecc23d226ac5854cc2f1bbf74a6acf310c8ba8)
- **luish** ran all seven scripts at scale one, with the shell under test also set as `SH` for the build recipes. The harness compares stdout byte for byte, checks exit status and requires empty stderr on each run. The scripts cover arithmetic, arrays, a simulated build, a configure-style script, functions, strings and text processing. [Upstream scripts](https://github.com/luispedro/luish/tree/b43b78dd25fbd671c90b9e3265525d741089414d/bench/scripts)
- **GNU Hello 2.12.2** ran its distributed `configure --disable-nls --cache-file=/dev/null` in a fresh directory with `CC=/usr/bin/cc` and `CONFIG_SHELL` set to the shell being measured. The warmup also builds and runs `make check` and checks the resulting executable's output. Each timed run checks the generated header and the interpreter in `config.status`. Compilation and project tests after configuration are outside the timer. [GNU release](https://ftp.gnu.org/gnu/hello/hello-2.12.2.tar.gz)

The complete GNU Hello configuration took **7.27 / 6.15 s** on Linux, **24.15 / 22.90 s** on the macOS runner and **30.15 / 30.66 s** on the physical M1 (Tonari / Bash). On the physical Mac a separate compiler trace counted 229 compiler invocations in each shell. The 229 includes compiler identity and version queries. The real configuration remains a separate headline workload from luish's simulated configure. The physical M1 syntax check of GNU Hello fell from 396.87 to 16.53 ms, compared with 25.15 ms for Bash in that paired run.

All 67 comparable ShellSpec cases favored Tonari in the physical Mac rerun with shell order reversed. On the macOS 15 runner, 21 of its 22 slower results involved external `cut` or `sed` and the other used an explicit subshell. The runner's luish build took 3083.944 / 2630.056 ms, compared with 1342.323 / 1888.728 ms on the physical M1. Both are arm64 measurements on different OS releases and hosts.

ShellSpec and fumiyas used release `7d7d0d9`. luish used `78d762c`, before the final syntax-check-only refinement. Unixwin and GNU Hello used `a234864`. The physical Mac used `ca2bcd3` for the reverse-order ShellSpec pass and `a234864` for unixwin, luish and GNU Hello. Each CI artifact contains the host, binary metadata and full results. [ShellSpec and fumiyas](https://github.com/sanohiro/tonari-shell/actions/runs/45531064181) · [luish](https://github.com/sanohiro/tonari-shell/actions/runs/45532863391) · [unixwin and GNU Hello](https://github.com/sanohiro/tonari-shell/actions/runs/45533610889)

On the physical M1, a five-trial comparison of 100,000 successive shifts took 2.683 s before and 0.022 s after the change, against 0.099 s for Bash. Iterating a million quoted array elements five times took 1.183 s immediately before direct field expansion and 0.101 s afterwards, against 1.835 s for Bash in that run. The array count and low and high elements matched. Repeated appends in the 12,001-element sieve inside luish's arrays script went from 1.616 s to 0.079 s in a diagnostic run. Parent argument scopes, sparse indices, empty fields and literal wildcards have direct shell tests.

The first whole-file syntax-check implementation improved GNU Hello but regressed unixwin's Linux parse workloads. On three separate native runner pairs, the original, whole-file and final Tonari / Bash elapsed ratios for 5,000 mixed statements were 0.77, 1.53 and 0.66. The final reader streams short complete statements and tries a bounded parse of the remaining input after a compound stays incomplete. [Initial survey](https://github.com/sanohiro/tonari-shell/actions/runs/45529486446) · [Whole-file version](https://github.com/sanohiro/tonari-shell/actions/runs/45532863391) · [Final reader](https://github.com/sanohiro/tonari-shell/actions/runs/45533610889)

The original luish functions result was excluded because Tonari emitted an error at 128 nested calls. Both shells now finish the Ackermann workload with identical output. The evaluator still limits deep calls and accounts for the process stack limit. One Mac runner lacked `stdbuf` for the unixwin co-process case. Its rerun used Homebrew's GNU `stdbuf` and `tr` for that case only. On the physical Mac, GNU Hello produced identical results for 240 configuration checks, including 219 logged compiler command lines. There were six passes and one platform skip in each package test run.

Linux x86-64 では ShellSpec の 68 件、fumiyas の 16 件、unixwin の 50 件、luish の 7 本がすべて Bash より短い所要時間でした。Mac は、手元の M1 と macOS 15 の CI で傾向が異なります。CI の ShellSpec では外部の `cut` や `sed` を使う処理で遅れが残りました。GNU Hello の構成全体は手元で 30.15 秒対 30.66 秒と近く、Linux CI では 7.27 秒対 6.15 秒、macOS CI では 24.15 秒対 22.90 秒と Bash の方が速い結果でした。

再現には下のコマンドをプロジェクト直下で実行します。比較する二つのシェルには絶対パスを渡します。ShellSpec は毎秒の処理回数、fumiyas は準備を除いた処理時間、それ以外はプロセスの起動を含む経過時間を記録します。短い測定では実行順やホストの違いでも順位が動くため、個別の値と再測定結果も残しています。[計測コード](../tools/bench_external.py)

```sh
for suite in shellspec fumiyas unixwin luish gnu-hello; do
  bash tools/ci/external-shell.sh "$suite" "$tonari" "$bash"
done
```

<a id="tool-hooks"></a>

## 2026-11-25 · Interactive tool latency / 日常の開発操作

Each cell gives **previous Tonari / current Tonari / Bash**, in median milliseconds. Previous is `ef5a286`. Two warmups preceded the rotating trials, with each shell staged under its own `bash` basename and a disposable home. Measurements end at visible terminal output. Node versions, the applied and removed directory environment, the fzf selection after editing and VS Code's command and exit-status messages were also verified. The combined rc activates nvm, bash-completion, Git, gh, fzf, direnv and mise, then VS Code wraps the prompt. [Benchmark](../tools/bench_tool_hooks.py) · [Native Linux results and p95](https://github.com/sanohiro/tonari-shell/actions/runs/45500490573)

| Operation | Apple M1 | Linux x86-64 | Linux arm64 |
|---|---:|---:|---:|
| All integrations, exec to first prompt | 372.384 / 366.542 / 457.426 | 144.401 / 141.328 / 207.749 | 185.504 / 180.651 / 264.302 |
| All integrations, key to echo | 0.031 / 0.033 / 0.033 | 0.052 / 0.050 / 0.048 | 0.058 / 0.061 / 0.057 |
| All integrations, `false` to next prompt | 33.599 / 32.791 / 35.677 | 12.670 / 12.314 / 15.220 | 16.806 / 16.165 / 19.419 |
| All integrations, enter project | 92.793 / 86.061 / 91.982 | 33.611 / 33.110 / 36.261 | 38.900 / 37.957 / 42.153 |
| All integrations, leave project | 34.376 / 32.596 / 37.298 | 13.767 / 13.474 / 16.538 | 17.860 / 17.481 / 20.873 |
| nvm, activate installed default Node | 252.543 / 234.779 / 308.192 | 101.313 / 101.218 / 154.282 | 131.047 / 130.560 / 194.596 |
| nvm, switch installed Node | 162.725 / 161.452 / 185.429 | 63.751 / 64.698 / 89.319 | 84.539 / 82.808 / 116.906 |
| Git, source completion to first prompt | 6.800 / 6.632 / 12.298 | 4.809 / 4.764 / 7.122 | 4.548 / 4.538 / 7.144 |
| Git, first branch Tab with 1,000 distractor branches | 56.804 / 57.521 / 60.446 | 10.401 / 10.228 / 13.791 | 11.509 / 11.666 / 15.654 |
| Git, repeat branch Tab | 57.384 / 57.290 / 61.091 | 10.271 / 10.206 / 13.715 | 11.835 / 11.699 / 16.207 |
| GitHub CLI and bash-completion, first prompt | 7.665 / 7.133 / 12.325 | 6.125 / 6.181 / 9.627 | 5.912 / 5.924 / 10.064 |
| GitHub CLI, first `gh iss<Tab>` | 34.975 / 34.383 / 35.950 | 33.768 / 34.018 / 35.231 | 32.460 / 32.675 / 34.227 |
| GitHub CLI, repeat Tab | 33.454 / 34.086 / 35.860 | 33.859 / 33.842 / 35.804 | 32.704 / 32.705 / 34.640 |
| direnv, enter and load .envrc | 59.729 / 58.231 / 59.891 | 22.153 / 21.796 / 23.079 | 22.442 / 22.141 / 23.232 |
| direnv, leave project | 9.536 / 8.639 / 10.835 | 2.822 / 2.695 / 3.416 | 2.944 / 2.632 / 3.630 |
| direnv, unchanged directory | 9.237 / 8.495 / 10.433 | 2.457 / 2.244 / 3.114 | 2.568 / 2.319 / 3.284 |
| mise, activate to first prompt | 30.758 / 29.286 / 34.858 | 12.187 / 12.422 / 15.227 | 16.709 / 16.472 / 19.192 |
| mise, enter project | 13.780 / 14.435 / 14.329 | 6.351 / 6.463 / 6.918 | 9.640 / 9.580 / 9.996 |
| mise, leave project | 13.644 / 14.081 / 13.908 | 6.061 / 6.058 / 6.308 | 8.988 / 8.840 / 9.470 |
| mise, unchanged directory | 13.496 / 13.466 / 13.529 | 5.370 / 5.310 / 5.667 | 7.951 / 7.958 / 8.271 |
| VS Code integration, first prompt | 16.166 / 13.550 / 22.414 | 5.952 / 5.213 / 9.345 | 6.842 / 5.923 / 10.963 |
| VS Code, `false` to next prompt with exit status | 5.941 / 5.871 / 7.443 | 2.087 / 2.094 / 3.150 | 2.514 / 2.503 / 3.986 |
| fzf Ctrl-T, display selected file among 1,025 | 28.242 / 27.248 / 30.602 | 19.955 / 19.808 / 20.874 | 20.653 / 20.561 / 21.964 |
| fzf Ctrl-T, return quoted file to editor | 1.778 / 1.862 / 2.408 | 1.078 / 1.079 / 1.432 | 1.238 / 1.271 / 1.529 |
| Explicit import of 100,001 history entries | — / 5.069 / 12.661 | — / 8.784 / 15.926 | — / 9.767 / 18.071 |
| fzf installed, first prompt with saved history | — / 19.164 / 40.626 | — / 10.204 / 29.592 | — / 10.380 / 34.371 |
| fzf Ctrl-R, first candidate from saved history | — / 42.589 / 44.038 | — / 32.311 / 35.760 | — / 32.745 / 37.898 |
| fzf Ctrl-R, return selected command to editor | — / 30.714 / 60.649 | — / 25.975 / 92.611 | — / 27.348 / 73.992 |

The macOS 27.2.1 run used Bash 5.2.37, Apple Git 2.54.0, gh 2.96.0, nvm 0.40.3, Node 24.1.0 and 18.13.0, direnv 2.38.2, mise 2026.11.14, fzf 0.74.0 and VS Code 1.144.0. Linux used Ubuntu 24.04's Bash 5.2.21, and the same completion source and VS Code integration script. The harness applies a project-local variable through mise and direnv. Node installs, remote gh completions and graphical rendering time fall outside these timings. macOS used 15 trials per shell for each individual tool, 17 for the combined rc, 9 for Ctrl-T and 41 for Ctrl-R against saved history. Linux used 15. Both Linux builds passed the stripped static PIE checks. The Mac executable links only to libSystem.

The macOS binary grew from 1,433,360 to 1,433,392 bytes. Linux x86-64 grew from 1,917,304 to 1,927,384 and Linux arm64 from 1,658,088 to 1,667,104. No new runtime dependencies were added. The M1 Bash differential audit retained all 1,411 previous verdicts. The release passed the 204-case shell suite with two platform skips on macOS and one on each Linux runner.

With all integrations loaded, p95 key echo for current Tonari / Bash was 0.087 / 0.178 ms on M1, 0.067 / 0.064 ms on Linux x86-64, 0.089 / 0.068 ms on Linux arm64. The old Ctrl-R widget could not produce a valid editable selection. In the first working M1 implementation importing 100,001 entries took 25.678 ms, compared with 5.069 ms after batching. A separate 41-trial M1 run measured p95 45.887 ms from Ctrl-R to a candidate and 34.219 ms from selection to the editable line.

A diagnostic trace of four M1 Git Tabs saw four Git processes per Tab, including two overlapping remote-reference queries. Each gh Tab launched one `gh __complete iss`. Those four subprocesses took 29–33 ms apiece in the instrumented run. The shell calls the installed helpers on each Tab so another process can change branches and configuration. A separate control that launched the upstream executables directly took 34 ms for gh, 15 ms for mise hook-env and 11 ms for direnv export on this Mac. These controls used independent runs and include process launch. Their times cannot be subtracted from the PTY medians. Several full interactions remain above two thirds of Bash time.

The Linux x86-64 mise directory-entry sample had a 6.46 ms median and 108.50 ms p95 for Tonari, and a 6.92 ms median and 119.12 ms p95 for Bash. A separate native run gave 4.87 / 5.19 ms for Tonari and 5.02 / 5.43 ms for Bash. The long tail did not reproduce in both runs. [Independent run](https://github.com/sanohiro/tonari-shell/actions/runs/45500299066)

On M1, a follow-up ran the stock nvm 0.40.3 startup script with default Node v24.1.0 and no nvm-managed Node on the inherited PATH. The first command was `node --version`. The harness checked both the output and the selected executable path. Times below are median / p95 in milliseconds from the same 15 interleaved trials per shell.

| Operation | Tonari | Bash 5.2.37 |
|---|---:|---:|
| Shell launch to first prompt | 205.54 / 211.41 | 271.93 / 287.68 |
| Shell launch through first `node --version` and next prompt | 223.70 / 229.59 | 291.04 / 307.15 |
| Subsequent `nvm use --silent` between installed versions | 139.56 / 146.78 | 161.97 / 170.74 |

In a separate startup trace, PATH wrappers around common command-line utilities counted 56 invocations in each shell before the first prompt. These included eight each of `dirname`, `awk`, `tail` and `sed`, seven of `grep`, six of `tr`, five each of `head` and `uname`, and one of `which`. The timed trials ran the utilities directly.

```sh
PATH=/opt/homebrew/bin:/usr/bin:/bin:/usr/sbin:/sbin python3 tools/bench_tool_hooks.py \
  "$tonari" "$bash" --case nvm --nvm-script "$NVM_DIR/nvm.sh" --nodes "$node24" "$node18"
```

7 ツールを同時に読み込む条件でも、キーを押して表示されるまでと、Enter を押して次のプロンプトに戻るまでを別々に計測しました。Git と gh は実際の Tab、fzf は候補が描画された時点と選択後に編集へ戻った時点を測っています。履歴の検証では選んだ行に追記して実行し、前のセッションの履歴も対象にしました。VS Code はインストール済みの統合スクリプトでコマンドと終了値を照合し、Mac の実アプリでも自動認識を確認しました。

On macOS, resolve the integration script using `code --locate-shell-integration-path bash`. Supply paths to an installed bash-completion, Git's Bash completion and two installed Node prefixes. The Linux runner downloads the pinned inputs and verifies their digests. [Fixture setup](../tools/ci/tool-hooks.sh)

```sh
python3 tools/bench_tool_hooks.py "$tonari" "$previous" "$bash" --case combined \
  --vscode-script "$(code --locate-shell-integration-path bash)" --nvm-script "$NVM_DIR/nvm.sh" \
  --nodes "$node24" "$node18" --git-completion "$git_completion" --bash-completion "$bash_completion"
python3 tools/bench_tool_hooks.py "$tonari" "$bash" --case fzf --entries 100000 --saved-history
```

<a id="eval-rc"></a>

## 2026-11-25 · Generated startup scripts and eval / 初期化スクリプトと eval

Each cell gives **previous Tonari / current Tonari / Bash** in median milliseconds. Previous is `3713253`. Startup measures exec through the first visible interactive prompt with an isolated home and five warmups, rotating shells for 41 measured launches each. The second table times verified scripts in an already running shell, with 31 repetitions on Apple M1 and 25 in CI. All executables ran natively. The local M1 used macOS 27.2.1 and Bash 5.2.37. The Ubuntu 24.04 runners used the static musl release and Bash 5.2.21. [Linux job logs, p95 and binary inspection](https://github.com/sanohiro/tonari-shell/actions/runs/45495710662)

| .bashrc workload | Apple M1 | Linux x86-64 | Linux arm64 |
|---|---:|---:|---:|
| Empty | 3.699 / 3.664 / 7.493 | 1.126 / 1.106 / 1.865 | 1.559 / 1.544 / 2.401 |
| Light configuration | 3.415 / 3.413 / 6.639 | 1.143 / 1.121 / 1.896 | 1.610 / 1.620 / 2.535 |
| Git completion, 94,826 bytes | 6.187 / 6.236 / 11.035 | 3.762 / 3.535 / 5.398 | 4.444 / 4.301 / 6.741 |
| 760-line function, directly in file | 3.793 / 3.567 / 8.085 | 1.536 / 1.506 / 3.025 | 2.142 / 2.101 / 4.172 |
| Same function through `eval` | 78.909 / 4.225 / 7.777 | 104.048 / 1.938 / 3.418 | 136.790 / 2.510 / 4.388 |
| 300 nested conditionals through `eval` | 107.941 / 4.232 / 7.295 | 154.110 / 2.210 / 2.993 | 206.250 / 2.723 / 3.675 |
| Nested conditionals plus a literal `if` in a here-document | 115.643 / 4.501 / 8.145 | 154.030 / 2.292 / 3.021 | 206.949 / 2.732 / 3.712 |
| 4,000 foreground builtins | 4.826 / 4.433 / 12.910 | 2.847 / 2.302 / 7.364 | 2.887 / 2.684 / 9.644 |

| Running-shell workload (2,000 loop iterations) | Apple M1 | Linux x86-64 | Linux arm64 |
|---|---:|---:|---:|
| Fixed expression | 1.454 / 1.060 / 7.692 | 1.123 / 0.865 / 5.750 | 1.243 / 0.912 / 7.775 |
| Generated literal assignment | 2.337 / 2.004 / 7.017 | 1.996 / 1.664 / 5.329 | 1.864 / 1.394 / 7.214 |
| Multiple arguments with `--` | 1.615 / 1.272 / 9.082 | 1.364 / 1.092 / 6.602 | 1.289 / 0.951 / 8.824 |
| Alternating expressions | 3.303 / 2.444 / 14.429 | 2.611 / 1.957 / 10.074 | 2.807 / 2.026 / 13.654 |
| Nested `eval` | 3.011 / 2.074 / 13.622 | 2.210 / 1.553 / 9.314 | 2.452 / 1.585 / 12.535 |
| Multiline text | 4.030 / 3.154 / 10.594 | 3.172 / 2.416 / 7.980 | 3.178 / 2.440 / 10.663 |
| Function definition and invocation | 4.095 / 2.565 / 12.200 | 3.548 / 2.132 / 9.872 | 3.651 / 2.174 / 13.257 |
| Changing aliases | 4.111 / 4.191 / 15.945 | 3.536 / 3.532 / 12.620 | 3.413 / 3.514 / 16.975 |

The long startup function contains 760 padding statements following an early return. Sourcing and invoking the function checks the registration. Reading the same file with `eval "$(<file)"` also measures capture and parsing. The 300-condition fixture executes the body of each inner `if`. The quoted variant puts an extra literal `if` in a here-document before the outer terminator. All three shells also load the same Git completion source. The light local fixture defines a directory helper and the CI fixture defines a lazy version-manager wrapper.

On the M1 an 8 KiB lookahead alone took 78.989 ms for the large generated function. Looking through the full command took 4.257 ms in the same 41-sample experiment. This change alone still spent 31.538 ms on 300 inner conditionals. Skipping inner terminators reduced that cost. A prototype that failed to reconsider the last deferred terminator took 88.482 ms with the literal here-document versus 4.201 ms after validation. In Git completion, treating every line ending in an opening brace as another shell block pushed startup to 90.951 ms on M1. Restricting recognition to shell headers restored the timing in the table.

Borrowing a cached syntax tree instead of cloning it reduced fixed-expression throughput from 1.161 to 1.025 ms and nested eval from 2.001 to 1.782 ms in an interleaved M1 comparison. Distinct literal assignments measured 1.915 and 1.925 ms. Preserving parse diagnostics and active alias changes requires reparsing those inputs. For foreground builtins, delaying construction of literal job labels reduced the 4,000-call M1 profile from 4.804 to 4.408 ms against the build that already deferred terminal-state capture.

Previously Ubuntu’s 76,898-byte bash-completion 2.11-8 script stopped while defining `_parse_help`. The release handles the continued regex operand and registers `_parse_help`, `_parse_usage` and `_completion_loader`. The startup fixture requires all three. Searching CDPATH lazily and looking up a directory variable after ordinary directory candidates reduced a mixed 400-iteration `cdable_vars` workload from 21.746 to 20.818 ms on M1, versus Bash at 66.707 ms.

On M1 the real Starship 1.27.0 Git prompt took 64.910 / 68.171 / 78.981 ms to first paint (previous / current / Bash). Enter took 39.005 / 38.241 / 42.884 ms and key echo took 0.033 / 0.032 / 0.033 ms. Evaluating its actual precmd function definition 100 times took 10.999 / 6.481 / 20.069 ms. Sourcing pregenerated Starship code and painting the real Git prompt took 50.960 / 49.937 / 58.717 ms, with p95 at 54.111 / 55.591 / 66.622 ms. A dedicated 101-session first-prompt repeat gave 67.357 / 66.551 / 78.058 ms, with p95 of 73.310 / 75.017 / 86.798 ms. The old and new Tonari medians changed order between the two series. The complete Starship launch shows no consistent improvement over the previous release.

The nested first prompt took 73.8% of Bash time on Linux x86-64 and 74.1% on Linux arm64. The upper shell-work target is 66.7%. Eight evaluations in an already running shell took 3.830 ms on x86-64 and 5.584 ms on arm64, versus Bash at 5.980 and 8.164 ms (64.0% and 68.4%). We also tried storing the first arm of an `if` inline. Eight evaluations of the 300-condition block took 3.574 → 3.576 ms on M1, 4.543 → 4.540 ms on Linux x86-64 and 5.653 → 5.494 ms on Linux arm64. We retained the existing representation. The Ubuntu bash-completion first prompt took 5.429 ms on M1, 4.466 ms on Linux x86-64 and 4.891 ms on Linux arm64. [Native conditional-storage experiment](https://github.com/sanohiro/tonari-shell/actions/runs/45494566940)

The shipped runtime is `0d774f0`. Executable sizes changed from 1,416,832 to 1,433,360 bytes on macOS arm64, 1,907,128 to 1,917,304 bytes on Linux x86-64 and 1,650,000 to 1,658,088 bytes on Linux arm64. The signed Mach-O links only libSystem. Both ELF files are stripped static PIE. The macOS Bash 5.2.37 comparison covers 1,411 audit entries. The directory-variable option moved from missing to a behavior match and every other verdict was unchanged. The 203-test integration suite passed on the Mac and both Ubuntu 24.04 CI architectures, and in arm64 Debian 13 (Bash 5.2.37) and Ubuntu 26.04 (Bash 5.3.9) containers. Platform-specific tests were skipped on other operating systems. The shell suite covers temporary bindings, aliases, line numbers, EOF, heredocs, continued regex patterns, declarations, control flow, job labels and terminal handoff. A separate 38-case comparison checked exit status, stdout, diagnostic presence and warning count. [Native release verification](https://github.com/sanohiro/tonari-shell/actions/runs/45495710662)

Reproduce interactive timings with `python3 tools/bench_login.py CURRENT --previous OLD --bash BASH --rcfile FILE --runs 41`. Use `python3 tools/bench_scripts.py CURRENT --previous OLD --bash BASH --timing started --runs 31 --case eval-fixed --case eval-changing --case eval-nested` for throughput. The native workflow’s `rcfiles` suite defines the remaining fixture files, runs each case and records release linkage and size. For the upstream hook use `python3 tools/bench_starship.py OLD CURRENT BASH --starship /path/to/starship --runs 21`. [Fixtures and CI commands](../tools/ci/native-bench.sh)

表は旧 Tonari、新 Tonari、Bash の順の中央値（ms）です。上段は端末の初回表示まで、下段は起動済みシェルでの反復を測定しました。大きな関数を直接読む場合と、同じ関数を文字列として評価する場合を分けています。実際の Git 補完と Ubuntu の bash-completion は、関数が登録されたことまで確かめています。[開発知見](engineering-notes.md)

<a id="starship-phases"></a>

## 2026-11-25 · Where the official Starship hook spends time / 公式フックの所要時間の内訳

Previous Tonari is `4ff9ac3`, current Tonari is `86bead7`. All shells ran the upstream Starship 1.27.0 Bash integration with a clean home, a clean repository of 200 tracked files, a 120 × 32 PTY, and the default theme. The full integration checks success and failure prompts, pipeline status, job count and command duration. The replay fixture runs the same initialization and prompt hooks and launches the same number of subprocesses. A small compiled executable returns the official initialization text, samples the actual clock for each timestamp and returns captured PS1/PS2 bytes for a successful colon command. The harness verifies the replayed prompt values. The difference between genuine and replay timings includes executable loading, Starship initialization, rendering and Git work. Replay still includes process launch, the clock call, pipes and terminal I/O. Run `python3 tools/bench_starship.py OLD CURRENT BASH --starship /path/to/starship --runs 25`. [Native comparisons and artifacts](https://github.com/sanohiro/tonari-shell/actions/runs/45482196177)

### Release builds through the terminal

Each cell reports the median/p95 in milliseconds. Shell order rotated over 21 measured sessions on the local M1 and 25 on each native CI host, with three Enter samples per session and two warmups. macOS used Bash 5.2.37, Linux Bash 5.2.21. Compare releases within one host and run.

| Native host | Workload | Previous Tonari | Current Tonari | Bash |
|---|---|---:|---:|---:|
| Apple M1 (local) | Genuine, first | 57.308/60.653 | 55.651/66.794 | 64.964/69.837 |
| Apple M1 (local) | Replay, first | 14.707/16.467 | 13.614/15.315 | 22.812/25.102 |
| Apple M1 (local) | Genuine, Enter | 33.800/36.558 | 32.640/37.764 | 36.853/39.348 |
| Apple M1 (local) | Replay, Enter | 5.880/7.140 | 5.087/6.062 | 8.687/10.154 |
| Linux x86-64 | Genuine, first | 14.584/15.771 | 13.038/15.294 | 16.192/16.936 |
| Linux x86-64 | Replay, first | 4.969/5.509 | 3.446/3.597 | 6.444/6.688 |
| Linux x86-64 | Genuine, Enter | 8.613/9.329 | 8.511/9.476 | 9.799/10.770 |
| Linux x86-64 | Replay, Enter | 1.262/1.477 | 1.222/1.298 | 2.443/2.676 |
| Linux arm64 | Genuine, first | 16.076/16.546 | 14.876/15.577 | 18.253/18.888 |
| Linux arm64 | Replay, first | 6.159/6.356 | 4.738/4.962 | 8.308/8.771 |
| Linux arm64 | Genuine, Enter | 9.195/10.010 | 9.080/9.739 | 10.730/11.379 |
| Linux arm64 | Replay, Enter | 1.801/1.884 | 1.547/1.648 | 3.304/3.431 |
| macOS arm64 (CI) | Genuine, first | 86.374/183.232 | 95.112/149.061 | 115.194/260.850 |
| macOS arm64 (CI) | Replay, first | 24.173/42.161 | 21.379/32.723 | 35.831/58.541 |
| macOS arm64 (CI) | Genuine, Enter | 57.772/105.948 | 55.818/114.244 | 64.325/138.191 |
| macOS arm64 (CI) | Replay, Enter | 11.706/37.983 | 8.508/14.745 | 13.633/25.593 |

The first M1 series had a higher startup and redisplay p95 in current Tonari than in the previous build despite lower medians. A dedicated repeat rotated the two releases and Bash over 101 fresh sessions each (303 Enter submissions). First-prompt median/p95 was 63.155/79.172 ms previously, 61.822/71.041 ms currently and 72.197/81.502 ms in Bash. Enter measured 37.138/43.989, 36.202/43.970 and 40.334/47.573 ms respectively. The median gain repeated and the previous and current Enter p95 were within 0.02 ms in this larger sample. The hosted macOS arm64 runner showed wider variation. Genuine startup took 86.374 ms previously and 95.112 ms currently, with p95 falling from 183.232 to 149.061 ms. Its genuine startup median therefore did not reproduce the local improvement. Its replay startup and genuine Enter medians improved.

The following elapsed times include shell startup. The first workload repeatedly evaluates the exact multiline upstream precmd definition and checks its presence. The second captures a shell function whose body is a single external printf. Both check the result. The raw artifacts also contain individual keystroke echo, saved initialization, long-prompt and array-expansion timings.

| Native host | Workload | Previous Tonari | Current Tonari | Bash |
|---|---|---:|---:|---:|
| Apple M1 (local) | 100 precmd definitions | 56.606/58.239 | 9.989/10.772 | 18.687/19.345 |
| Apple M1 (local) | 100 wrapper captures | 230.407/264.564 | 154.601/225.389 | 246.571/296.936 |
| Linux x86-64 | 100 precmd definitions | 63.601/65.651 | 5.963/6.074 | 12.493/13.068 |
| Linux x86-64 | 100 wrapper captures | 44.363/46.291 | 34.400/37.022 | 57.479/58.840 |
| Linux arm64 | 100 precmd definitions | 61.126/61.383 | 6.057/6.249 | 12.255/12.435 |
| Linux arm64 | 100 wrapper captures | 65.568/68.224 | 52.037/54.602 | 79.927/83.613 |
| macOS arm64 (CI) | 100 precmd definitions | 79.505/98.110 | 12.726/23.409 | 23.022/29.449 |
| macOS arm64 (CI) | 100 wrapper captures | 441.562/742.840 | 397.543/612.595 | 490.429/766.340 |

A second M1 run rotated four combinations of shell and child implementation in one series (31 measured startup sessions and 93 Enter submissions per combination). With the genuine binary, Enter took 32.022 ms in Tonari and 36.048 ms in Bash. With replay it took 5.026 and 8.660 ms. Switching to the genuine binary added 27.0 and 27.4 ms respectively. Initial display took 54.545 vs 64.514 ms with Starship and 13.522 vs 23.112 ms with replay. Both experiments include child launch and wait. In a reference check with the same release executable, standalone `starship time` took 7.812 ms from Python including launch and output collection, `prompt` took 20.599 ms, and Starship’s own `timings` reported 11 ms in `git_status` on the clean fixture. The executable initializes its logger and Rayon pool before dispatching the time command. A separate 61-sample check gave 7.44 ms at the upstream default and 7.32 ms with one worker. Changing the thread count explained little of the standalone latency on this machine. [Starship startup](https://github.com/starship/starship/blob/v1.27.0/src/main.rs#L161-L175) · [Time command](https://github.com/starship/starship/blob/v1.27.0/src/main.rs#L270-L277)

The release executables had the following sizes in bytes. Apple M1 1,400,320 → 1,416,832, Linux x86-64 1,903,800 → 1,907,128, Linux arm64 1,645,496 → 1,650,000, macOS arm64 (CI) 1,400,272 → 1,433,312. The local Mach-O gained one 16 KiB page in the `__DATA_CONST` segment and 128 bytes in `__LINKEDIT`. Its `__text` section grew by 4,032 bytes within an unchanged `__TEXT` segment size. The only linked library was libSystem. The Linux binaries passed the stripped static PIE checks.

M1 の配布版で Enter から表示完了までを測ると、実際の Starship は Tonari 32.64 ms、Bash 36.85 ms、同じ表示と起動回数の対照は 5.09 ms と 8.69 ms でした。実際の Starship に戻すと、それぞれに約 28 ms が加わります。Linux x86-64 の対照は 1.22 ms と 2.44 ms、実際の表示は 8.51 ms と 9.80 ms です。シェルが稼ぐ時間は実際のフックにも現れます。初回パース、関数実行、引数展開のそれぞれが Bash の 2/3 に達したかは、下の個別計測で判定できます。

### Time inside the two shells on an Apple M1

Separate diagnostic builds of GNU Bash 5.2.37 and Tonari on macOS 27.2.1 recorded parent-side monotonic times at the same two visible boundaries. Shell order rotated over 31 fresh sessions per shell after two warmups. Each session submitted three colon commands. Rows are medians in milliseconds. Timed functions subtract nested instrumented intervals. Parser entry counts refer to each implementation's own parser. Bash's timed parser handles string input and excludes the blocking Readline call. The launch row measures time in the parent handing work to the OS. Bash returns from fork before its child execs. Tonari's direct path uses `posix_spawn`. Pipe drain and child wait can therefore include different amounts of child setup. Each median is taken independently.

| Phase | Previous Tonari | Current Tonari | Bash |
|---|---:|---:|---:|
| First prompt, open and read rcfile (µs, open + read) | 21 + 2 | 21 + 3 | 17 + 1 |
| First prompt, parser (entries) | 1.379 (159) | 0.290 (22) | 0.265 (55) |
| First prompt, register four functions | 0.001 | 0.001 | 0.011 |
| First prompt, prepare command arguments | 0.449 | 0.441 | 0.552 |
| First prompt, function execution excluding measured nested work | 0.107 | 0.110 | 0.125 |
| First prompt, parent launch | 1.659 | 1.598 | 2.253 |
| First prompt, pipe drain and child wait | 53.293 | 52.561 | 58.560 |
| Enter, parser | 0.010 | 0.008 | 0.026 |
| Enter, prepare command arguments | 0.113 | 0.113 | 0.245 |
| Enter, function execution excluding measured nested work | 0.124 | 0.108 | 0.136 |
| Enter, pipe drain and child wait | 33.984 | 33.391 | 36.361 |
| Enter, time outside the three external substitutions | 0.479 | 0.442 | 1.553 |

With only the string-reader change in place, a separate four-way M1 comparison measured the additional wrapper optimization. Enter went from 35.412 to 34.639 ms with the genuine executable and from 6.498 to 5.590 ms with the lightweight control. At initial display the time calls already dispatched directly. [Native run with the parser change alone](https://github.com/sanohiro/tonari-shell/actions/runs/45481626738)

Initial display executes two `init` commands (13.558 ms combined in current Tonari, 15.405 in Bash), two `time` commands (13.346 vs 15.211 ms), and the continuation and main prompts (27.437 vs 29.718 ms). Enter has three external calls. The following wall times start on entry to the outer substitution and end when the shell has its output and status. They overlap the phases above. On Enter, previous Tonari handed off two direct launches and one fork, current Tonari three direct launches (0.803 ms combined), and Bash four forks (1.410 ms, including its jobs substitution).

| Enter, external substitution | Previous Tonari | Current Tonari | Bash |
|---|---:|---:|---:|
| Start time via the PS0 function | 7.641 | 6.862 | 7.703 |
| End time | 6.746 | 6.695 | 7.658 |
| Render prompt | 20.352 | 20.444 | 21.504 |

A separate M1 control tested executable startup for the two timestamp calls. The same tiny C program called `clock_gettime(CLOCK_REALTIME)` and printed milliseconds. Compiled with `cc -O2`, its median/p95 was 2.898/3.213 ms for launch, output and wait from Python. Adding only `-Wl,-needed_framework,AppKit` gave 5.744/6.471 ms. Linking every direct system dependency listed by `otool -L` on the published Starship executable gave 5.849/6.571 ms. The real `starship time` measured 7.221/7.792 ms in the same rotation (81 samples each after three warmups). The clock code and printed data were identical across the three control builds. This isolates nearly 3 ms of extra launch latency in the control with the matching framework set. The remaining difference includes Starship's code, its executable layout and its startup environment.

前回の 98.8% は Tonari が外部コマンド置換に入ってから戻るまでの割合でした。両シェルの内訳を見ると、起動時には Tonari のパースに余分な時間があり、Enter 後には開始時刻を返す関数の起動にも差がありました。時刻を取る前後で同じ実行ファイルを 2 回起動し、さらに Git を含むプロンプトを描画します。ホスト型 macOS CI の初回表示中央値は旧版 86.37 ms、修正版 95.11 ms、Bash 115.19 ms で、ローカル M1 で見られた旧版からの短縮は再現しませんでした。各コマンドの計測値には親の準備、OS による起動、子の処理、出力回収と待機が含まれます。対照実験ではフックと起動回数を保ち、外部プログラムの処理を軽くしたときの応答時間も実際に比較します。[公式フック](https://github.com/starship/starship/blob/v1.27.0/src/init/starship.bash)

<a id="starship-filter"></a>

## 2026-11-25 · Remaining Starship prompt latency / Starship の再表示待ち時間

The same upstream Starship 1.27.0 binary ran for previous Tonari (`65d6acf`), current Tonari (`2f61716`) and Bash. All used the same rcfile, a 120 × 32 PTY and a clean Git repository with 200 tracked files. The main comparison used the default theme. An additional test used the upstream directory, branch and character modules plus 256 or 1,024 literal ASCII characters to vary the work performed on the full prompt string. Compare shells within each row. Medians/p95 are milliseconds. Shell order rotated on each iteration, with two warmups, 31 local or 25 hosted runs for the standard theme and three submissions per session. The longer prompts used 21 local or 15 hosted runs. macOS used Bash 5.2.37 and Linux used Bash 5.2.21. [Standard native runs](https://github.com/sanohiro/tonari-shell/actions/runs/45475684304) · [Long prompts on native Linux](https://github.com/sanohiro/tonari-shell/actions/runs/45476695004)

| Host | Measurement | Previous Tonari | Current Tonari | Bash |
|---|---|---:|---:|---:|
| Local Apple M1 | Default, first prompt | 61.504/67.183 | 61.414/66.975 | 68.789/74.914 |
| Local Apple M1 | Default, typed character | 0.030/0.062 | 0.030/0.052 | 0.027/0.068 |
| Local Apple M1 | Default, next prompt | 36.526/40.809 | 35.977/40.370 | 38.731/44.314 |
| Local Apple M1 | Saved init, first prompt | 45.694/51.228 | 45.464/48.327 | 53.740/59.319 |
| Local Apple M1 | +256 characters, next prompt | 31.934/37.920 | 23.355/27.211 | 27.511/34.374 |
| Local Apple M1 | +1024 characters, next prompt | 116.164/123.294 | 20.550/23.785 | 31.643/35.414 |
| Linux x86-64 | Default, first prompt | 12.481/12.789 | 12.005/12.328 | 13.534/13.884 |
| Linux x86-64 | Default, typed character | 0.042/0.071 | 0.042/0.068 | 0.042/0.061 |
| Linux x86-64 | Default, next prompt | 7.363/7.738 | 6.738/7.303 | 7.869/8.329 |
| Linux x86-64 | Saved init, first prompt | 9.521/9.876 | 9.041/9.520 | 11.168/11.581 |
| Linux x86-64 | +256 characters, next prompt | 12.135/12.313 | 3.678/3.832 | 5.667/5.825 |
| Linux x86-64 | +1024 characters, next prompt | 118.069/118.992 | 3.827/4.036 | 14.221/14.531 |
| Linux arm64 | Default, first prompt | 17.888/19.013 | 17.598/18.200 | 20.490/21.167 |
| Linux arm64 | Default, typed character | 0.056/0.066 | 0.056/0.070 | 0.059/0.081 |
| Linux arm64 | Default, next prompt | 10.466/11.173 | 10.043/10.700 | 11.817/12.463 |
| Linux arm64 | Saved init, first prompt | 14.112/14.704 | 13.650/14.402 | 16.982/17.425 |
| Linux arm64 | +256 characters, next prompt | 11.922/12.264 | 6.183/6.477 | 9.322/9.668 |
| Linux arm64 | +1024 characters, next prompt | 97.601/99.494 | 6.113/7.431 | 20.318/22.249 |
| macOS arm64 CI | Default, first prompt | 75.614/125.325 | 77.376/130.042 | 91.263/140.823 |
| macOS arm64 CI | Default, typed character | 0.053/0.098 | 0.047/0.127 | 0.046/0.116 |
| macOS arm64 CI | Default, next prompt | 46.398/106.407 | 45.803/91.946 | 50.282/99.968 |
| macOS arm64 CI | Saved init, first prompt | 52.343/126.691 | 50.595/103.823 | 60.638/125.833 |

The standard-theme first prompt was effectively flat on the local M1. On the hosted Mac its median rose from 75.61 to 77.38 ms with wide p95 variation. The function capture batch improved on both Linux architectures and was close to Bash on the hosted Mac.

The shell batches below include starting the shell. The filter handles a 256-byte UTF-8 string followed by a newline, repeated 24 times. The wrapper returns the result of `/usr/bin/printf ok` through command substitution 100 times. Both batches check output.

| Host | Batch | Previous Tonari | Current Tonari | Bash |
|---|---|---:|---:|---:|
| Local Apple M1 | Bracket deletion ×24 | 46.239/50.053 | 4.828/5.821 | 12.292/14.114 |
| Local Apple M1 | Function captures ×100 | 245.040/268.599 | 241.343/304.066 | 257.408/286.589 |
| Linux x86-64 | Bracket deletion ×24 | 40.869/41.005 | 0.524/0.555 | 5.862/5.934 |
| Linux x86-64 | Function captures ×100 | 49.859/50.331 | 41.932/42.695 | 53.379/53.896 |
| Linux arm64 | Bracket deletion ×24 | 28.446/28.653 | 0.874/0.921 | 8.498/8.678 |
| Linux arm64 | Function captures ×100 | 84.773/88.088 | 73.540/76.055 | 92.123/95.043 |
| macOS arm64 CI | Bracket deletion ×24 | 63.361/71.658 | 7.129/10.026 | 15.062/22.077 |
| macOS arm64 CI | Function captures ×100 | 361.172/519.692 | 371.800/574.469 | 371.705/451.631 |

On an Apple M1 an instrumented release timed each top-level command substitution from entry to return and marked each primary editor prompt. This includes the launch, capture, wait and any function dispatch inside that substitution. The external time helper ran twice and the renderer once per submission. For 21 warm Git sessions with three submissions each, the median time outside those three calls was 0.397 ms. Their median share of the full PTY interval was 98.788%. These measurements describe that machine and theme. The release benchmark above uses the uninstrumented binary.

With the same current shell, a separate 25-run local startup comparison rotated all three configurations across both shells. The default `eval "$(starship init bash)"` measured 61.19 ms on Tonari and 68.97 ms on Bash. Requesting the full hook directly with `eval "$(starship init bash --print-full-init)"` took 53.75 ms and 62.00 ms respectively. Sourcing the exact upstream code generated in advance took 44.43 ms and 54.33 ms. Regenerate a saved script after upgrading or moving the executable. Each configuration also passed the status, duration and job-count checks.

標準設定では、Enter 後の大半は時刻取得2回とプロンプト描画1回の呼び出しに費やされます。長いプロンプトでは、描画後に Tonari が行う改行抽出にも大きな費用がありました。長さを変えた実験では同じ Starship 設定を3つのシェルに渡しています。初回表示では `--print-full-init` を付けるだけでも起動を1回省けます。この効果は Bash にもあります。

Release sizes in bytes, previous → current.

- Local Apple M1 · 1,400,320 → 1,400,320
- Linux x86-64 · 1,902,648 → 1,903,800
- Linux arm64 · 1,644,344 → 1,645,496
- macOS arm64 CI · 1,400,272 → 1,400,272

Reproduce both terminal comparisons with native release executables.

```sh
python3 tools/bench_starship.py /path/to/previous /path/to/current /path/to/bash --starship /path/to/starship --runs 25
python3 tools/bench_starship.py /path/to/previous /path/to/current /path/to/bash --starship /path/to/starship --runs 15 --long-prompts-only
```

<a id="starship"></a>

## 2026-11-25 · Interactive Starship prompts / Starship 利用時の対話性能

Starship 1.27.0, upstream executable and default configuration. Each shell reads `eval "$(starship init bash)"` from the same isolated rcfile. Previous Tonari is `6756278`, current is `37e275b`. The local Apple M1 ran macOS 27.2.1. The native macOS hosts used GNU Bash 5.2.37 and the Ubuntu 24.04 hosts used GNU Bash 5.2.21. The PTY is 120 columns by 32 rows, with a temporary home, disabled history file and a PATH containing only the fixture tools and `/usr/bin:/bin`. The clean Git fixture contains 200 tracked files on branch `prompt-bench`. Timings include warm filesystem caches, a fresh shell for every first prompt and three submissions of `:` per session. The benchmark rotates shell order, discards two warmups and takes 31 samples locally or 25 on each CI runner. [Native run and host manifests](https://github.com/sanohiro/tonari-shell/actions/runs/45422420218)

The first-prompt clock starts immediately before exec and stops at the visible prompt character. The next-prompt clock starts at Enter and waits for a fresh character after the terminal leaves input mode. All timing cells give median/p95 in milliseconds.

| Native host | Directory | Operation | Previous Tonari | Current Tonari | Bash |
|---|---|---|---:|---:|---:|
| Apple M1, local | Empty | first prompt | 48.188/51.798 | 46.280/50.557 | 55.215/59.016 |
| Apple M1, local | Empty | next prompt | 24.533/26.025 | 22.685/24.521 | 25.588/27.621 |
| Apple M1, local | Git | first prompt | 61.612/98.481 | 60.047/74.092 | 68.962/91.062 |
| Apple M1, local | Git | next prompt | 37.412/50.560 | 36.225/47.444 | 38.302/52.495 |
| macOS arm64, CI | Empty | first prompt | 76.418/94.251 | 65.196/110.472 | 77.106/108.219 |
| macOS arm64, CI | Empty | next prompt | 38.658/67.424 | 30.679/59.039 | 33.836/65.341 |
| macOS arm64, CI | Git | first prompt | 90.753/161.214 | 82.284/149.559 | 82.579/146.793 |
| macOS arm64, CI | Git | next prompt | 51.007/95.887 | 48.541/104.365 | 52.696/114.336 |
| Linux x86-64, CI | Empty | first prompt | 10.316/10.591 | 9.946/10.264 | 11.215/11.471 |
| Linux x86-64, CI | Empty | next prompt | 4.992/5.178 | 4.684/4.827 | 5.425/5.595 |
| Linux x86-64, CI | Git | first prompt | 13.339/13.799 | 12.963/13.277 | 13.918/14.271 |
| Linux x86-64, CI | Git | next prompt | 7.895/8.485 | 7.510/7.911 | 8.115/8.576 |
| Linux arm64, CI | Empty | first prompt | 13.211/13.750 | 12.659/13.273 | 14.547/15.166 |
| Linux arm64, CI | Empty | next prompt | 6.408/6.713 | 5.926/6.141 | 7.187/7.586 |
| Linux arm64, CI | Git | first prompt | 17.017/17.625 | 16.537/17.010 | 18.425/18.864 |
| Linux arm64, CI | Git | next prompt | 10.166/10.725 | 9.756/10.372 | 10.873/11.600 |

With the Git prompt visible, one typed ASCII character at the end of an empty line produced the following response. The byte counts include the terminal control sequences.

| Native host | Previous ms | Current ms | Bash ms | Bytes before → after / Bash |
|---|---:|---:|---:|---:|
| Apple M1, local | 0.031/0.054 | 0.031/0.046 | 0.030/0.059 | 80 → 1 / 1 |
| macOS arm64, CI | 0.049/0.109 | 0.049/0.138 | 0.046/0.143 | 80 → 1 / 1 |
| Linux x86-64, CI | 0.043/0.072 | 0.042/0.068 | 0.042/0.064 | 80 → 1 / 1 |
| Linux arm64, CI | 0.056/0.078 | 0.053/0.068 | 0.057/0.072 | 80 → 1 / 1 |

Each batch starts one shell and repeatedly executes ordinary shell syntax. The first repeats an empty `$(jobs -p)`. The second captures `/usr/bin/printf` with a quoted array containing a space, an empty argument and a literal wildcard. The third expands a UTF-8 prompt with repeated ANSI width markers through `${p@P}`. Each measured batch checks its final output.

| Native host | Batch | Previous Tonari | Current Tonari | Bash |
|---|---|---:|---:|---:|
| Apple M1, local | 200 empty jobs captures | 120.910/134.922 | 4.409/5.226 | 157.249/169.613 |
| Apple M1, local | 200 external array captures | 462.346/489.224 | 316.673/383.075 | 487.308/539.707 |
| Apple M1, local | 2000 styled prompt expansions | 6.258/6.866 | 5.912/6.535 | 16.210/16.901 |
| macOS arm64, CI | 200 empty jobs captures | 174.844/391.690 | 6.232/8.880 | 213.083/478.146 |
| macOS arm64, CI | 200 external array captures | 792.074/1090.149 | 672.941/871.365 | 799.466/1243.355 |
| macOS arm64, CI | 2000 styled prompt expansions | 7.448/12.506 | 7.334/11.064 | 22.804/32.323 |
| Linux x86-64, CI | 200 empty jobs captures | 25.306/25.863 | 0.463/0.542 | 47.874/48.553 |
| Linux x86-64, CI | 200 external array captures | 89.227/90.242 | 69.594/70.624 | 111.478/113.716 |
| Linux x86-64, CI | 2000 styled prompt expansions | 1.920/1.967 | 1.609/1.665 | 9.278/9.365 |
| Linux arm64, CI | 200 empty jobs captures | 33.712/34.705 | 0.723/0.791 | 73.461/75.297 |
| Linux arm64, CI | 200 external array captures | 134.881/137.808 | 107.757/111.463 | 164.744/168.134 |
| Linux arm64, CI | 2000 styled prompt expansions | 2.462/2.536 | 2.022/2.051 | 11.315/11.431 |

Standalone Apple M1 medians (31 warm samples, Python subprocess launch through exit) were 7.5 ms for `starship time`, 9.1 ms for `starship prompt` in an empty directory and 19.9 ms for the renderer in the Git fixture. The official hook calls the time helper and runs the renderer on each submission. The complete prompt still takes more than two thirds of Bash time. The editor emits one byte for a plain append to the Git prompt. An active suggestion or a mid-line edit can require a redraw. On the hosted Mac the Git first-prompt medians were within 0.3 ms of one another, with p95 around 150 ms. The 200 external captures also exceeded the two-thirds target there. Without Starship, a separate 51-run local control measured exec to first prompt at 3.074 → 3.085 ms (Bash 6.090 ms).

単位はミリ秒で、各セルは中央値/p95 です。Starship は公式配布版の標準設定で測りました。起動から初回表示までと Enter 後の再表示には、時刻取得や Git 状態を調べる外部処理の待ち時間も含みます。入力は端末に文字が届いたところまでを測定しました。成功・失敗の色、パイプ各段の終了状態、実行時間、バックグラウンドジョブ数も、同じ疑似端末で確認します。Mac の CI では Git での初回表示は Bash とほぼ同じで、p95 のばらつきも大きくなりました。

Release sizes in bytes (previous → current).

- Apple M1, local · 1,400,304 → 1,400,320
- macOS arm64, CI · 1,400,272 → 1,400,272
- Linux x86-64, CI · 1,900,504 → 1,902,648
- Linux arm64, CI · 1,641,848 → 1,644,344

Reproduce with release binaries and the Starship 1.27.0 executable for the native architecture.

```sh
python3 tools/bench_starship.py /path/to/previous /path/to/current /path/to/bash --starship /path/to/starship --runs 25
```

<a id="edit-actions"></a>

## 2026-11-24 · Per-line undo and last-argument recall / 取り消しと末尾引数の再利用

Median time from input to a visible response in a real PTY, in milliseconds. Each cell gives the first implementation (`5216862`), optimized release (`c8dc765`), and Bash. The long history entry has 4,096 ordinary arguments before a single-quoted final token. The long draft is a recalled variable assignment with 1 MiB of padding. The driver pastes a short suffix into that line, sends Ctrl-_ followed by a marker, waits for the marker, and checks the length and final value in the shell. Each shell starts in a fresh PTY per trial. The executable order rotates and the first two trials are discarded. Local M1 used 31 runs, native CI used 21. Ubuntu used Bash 5.2.21 and macOS used Bash 5.2.37.

| Operation | Local M1 | Linux x86-64 | Linux arm64 | macOS CI arm64 |
| --- | ---: | ---: | ---: | ---: |
| Alt-. short | 0.025 / 0.026 / 0.022 | 0.036 / 0.036 / 0.036 | 0.037 / 0.037 / 0.037 | 0.037 / 0.036 / 0.032 |
| Alt-. many | 0.287 / 0.055 / 0.363 | 0.636 / 0.057 / 0.365 | 0.661 / 0.062 / 0.415 | 0.306 / 0.068 / 0.323 |
| Paste into short line | 0.037 / 0.038 / 0.060 | 0.041 / 0.042 / 0.062 | 0.046 / 0.046 / 0.078 | 0.056 / 0.059 / 0.088 |
| Undo + type into short line | 0.029 / 0.027 / 0.021 | 0.035 / 0.036 / 0.036 | 0.033 / 0.033 / 0.035 | 0.028 / 0.030 / 0.028 |
| Paste into 1 MiB line | 0.233 / 0.144 / 7.605 | 0.428 / 0.059 / 4.717 | 0.402 / 0.079 / 6.422 | 0.449 / 0.074 / 8.088 |
| Undo + type into 1 MiB line | 0.097 / 0.036 / 14.974 | 0.415 / 0.042 / 9.280 | 0.441 / 0.054 / 12.502 | 0.318 / 0.060 / 14.956 |

When the driver and shell share one Linux CPU, the optimized median/p95 and Bash median/p95 over 15 measured trials were as follows.

| Operation | Linux x86-64, 1 CPU | Linux arm64, 1 CPU |
| --- | ---: | ---: |
| Alt-. short | 0.023/0.438 · 0.021/0.318 | 0.051/0.052 · 0.050/0.060 |
| Alt-. many | 0.086/0.467 · 0.371/0.717 | 0.077/0.094 · 0.457/0.497 |
| Paste into short line | 0.032/0.062 · 0.057/0.269 | 0.051/0.067 · 0.097/0.154 |
| Undo + type into short line | 0.026/0.069 · 0.025/0.069 | 0.044/0.060 · 0.053/0.075 |
| Paste into 1 MiB line | 0.091/0.640 · 4.753/4.836 | 0.081/0.109 · 6.418/6.460 |
| Undo + type into 1 MiB line | 0.065/0.550 · 9.319/9.415 | 0.081/0.107 · 12.508/12.579 |

Undo now stores only the range inserted and the bytes removed. This avoids copying a megabyte to make a short edit undoable. Bare history words and a simple single-quoted tail can be sliced from the original command. Complex syntax still goes through the lexer. Short-line recall and undo are generally in the same tens-of-microseconds range as Bash. The large cases all meet the two-thirds target.

With approximately 64 KiB of existing UTF-8 input, ordinary append on the M1 measured 0.027 ms before and after the feature. In five sessions with 128 individually acknowledged edits after warm-up, repeated append p99 was 0.026 ms before and 0.021 ms after, and near-head insertion p99 was 0.051 and 0.046 ms. Insert near the head went from 0.073 to 0.075 ms, a Japanese text commit near the head from 0.066 to 0.069 ms, and a multiline paste near the head from 0.089 to 0.098 ms (15-run medians). The shipping executable is 1,400,304 bytes on macOS arm64, 1,900,504 on Linux x86-64, and 1,641,848 on Linux arm64. The Mac executable grew by 16,528 bytes. It links libSystem. Both Linux builds passed the stripped static PIE checks. [Native run and p95 measurements](https://github.com/sanohiro/tonari-shell/actions/runs/45417604845)

表の数値は初回実装・差分を保存する採用版・Bash の順です。1 MiB の行を計測前に履歴から呼び出し、短い文字列の貼り付け、取り消し直後の一文字が見えるまでを個別に測りました。実行した結果で行の長さと末尾も検証しています。

```sh
python3 tools/bench_edit_actions.py /path/to/first /path/to/final /path/to/bash --runs 21
python3 tools/bench_editing.py /path/to/prior /path/to/final /path/to/bash --size 65536 --runs 15 --case append --case 'insert near head' --case 'IME at head'
```

<a id="navigation"></a>

## 2026-11-24 · Prefix history arrows and directory navigation / 前方一致履歴とディレクトリ移動

Median milliseconds from a keypress to visible output in a PTY. Each cell lists the first working release (`de46191`), the optimized release (`896c2c0`), and Bash where it has an equivalent binding. The 100,000-line active history contains a matching assignment at either end. After recalling the distant match, the driver reverses direction twice and verifies the executed value. The directory case revisits two logical paths below twelve parent directories and waits for the new directory name in the prompt. The Bash comparison uses Readline’s prefix-search bindings. The directory keys are a Tonari extension.

| Operation | Mac M1 | Linux x86-64 | Linux arm64 | macOS CI arm64 |
| --- | ---: | ---: | ---: | ---: |
| Recent match | 0.032 / 0.027 / 0.017 | 0.063 / 0.059 / 0.057 | 0.045 / 0.041 / 0.040 | 0.059 / 0.049 / 0.036 |
| Distant match | 0.266 / 0.253 / 0.517 | 0.504 / 0.419 / 0.981 | 0.330 / 0.336 / 0.741 | 0.336 / 0.328 / 0.823 |
| Forward revisit | 0.254 / 0.017 / 0.473 | 0.465 / 0.055 / 0.925 | 0.318 / 0.046 / 0.667 | 0.308 / 0.031 / 0.656 |
| Backward revisit | 0.246 / 0.018 / 0.476 | 0.478 / 0.051 / 0.939 | 0.311 / 0.034 / 0.650 | 0.283 / 0.024 / 0.689 |
| Back to directory | 0.079 / 0.064 | 0.100 / 0.084 | 0.072 / 0.065 | 0.092 / 0.089 |
| Forward to directory | 0.054 / 0.045 | 0.085 / 0.066 | 0.048 / 0.041 | 0.066 / 0.075 |

Both the shell and the PTY reader were also pinned to the same Linux CPU. Each cell gives the optimized release’s median/p95, followed by the Bash median/p95 when applicable, in milliseconds.

| Operation | Linux x86-64, 1 CPU | Linux arm64, 1 CPU |
| --- | ---: | ---: |
| Recent match | 0.056/0.093 · 0.056/0.061 | 0.053/0.067 · 0.052/0.056 |
| Distant match | 0.415/0.499 · 0.960/1.050 | 0.339/0.369 · 0.730/0.783 |
| Forward revisit | 0.052/0.058 · 0.889/1.136 | 0.052/0.075 · 0.681/0.737 |
| Backward revisit | 0.048/0.069 · 0.911/0.994 | 0.042/0.050 · 0.678/0.690 |
| Back to directory | 0.084/0.134 | 0.064/0.083 |
| Forward to directory | 0.064/0.098 | 0.070/0.084 |

On the local M1 with **one million** entries, the first lookup of the distant match took 3.199/4.132 ms median/p95 (Bash 5.607/6.535). Moving forward then back over the same gap took 0.042/0.063 and 0.025/0.066 ms. Caching visited indices removes the repeated scan. On one CPU an earlier build could keep the terminal waiting about half a millisecond for the newest hit while it looked for an optional longer suggestion. The editor now gives the terminal up to one millisecond to paint the result or supply the next key before starting that optional scan. Reusing the resolved path and reading available escape bytes directly improved both directory directions on the M1 and the Linux runners. On macOS CI the forward direction varied from 0.066 to 0.075 ms. For the newest history match, the optimized build takes 0.001–0.013 ms longer than Bash across the unrestricted runs. The distant lookup meets the two-thirds target on all four hosts.

Local M1 used 31 measured trials (11 at one million rows), CI used 21, and single-CPU CI used 15. The driver rotates executable order and discards the first two trials. macOS used GNU Bash 5.2.37, Ubuntu 24.04 used 5.2.21. The shipping sizes are 1,383,776 bytes on the local Mac, 1,892,856 on Linux x86-64, and 1,633,992 on Linux arm64. macOS links libSystem. Linux releases are stripped static PIEs. [Native run](https://github.com/sanohiro/tonari-shell/actions/runs/45413127931)

10万件の表は初回実装・採用版・Bash の順に中央値を示します。離れた候補を初めて探すときだけ履歴を走査し、往復時は以前見つけた位置を再利用します。空行のディレクトリ移動は保存済みパスを直接使います。入力後の計測から、シェルの起動・履歴の読み込み・ディレクトリの準備を除きました。

```sh
python3 tools/bench_navigation.py /path/to/first /path/to/final --bash /path/to/bash --runs 21
python3 tools/bench_navigation.py /path/to/first /path/to/final --bash /path/to/bash --entries 1000000 --runs 11
```

<a id="history-fields"></a>

## 2026-11-24 · Alt-F and multi-fragment Ctrl-R / 履歴候補の部分採用と複数語検索

Each cell gives median/p95 milliseconds from a keystroke to visible PTY output on a local Mac M1 and two native Linux CI runners, first working implementation (`03f6714`) → final release (`d643c88`). For each binary the benchmark uses three warm-ups and 21 measured fresh shells with a million command records. It alternates binaries, verifies the accepted argument, and times echo separately from the first matching row. The long Alt-F case has 4,096 trailing words. The old match is the first row of the journal. The typeahead case replaces a Japanese search term after the first hit appears for a query with only one matching row. [Native results and host details](https://github.com/sanohiro/tonari-shell/actions/runs/45406685611) · [Benchmark driver](../tools/bench_history_fields.py)

| Workload | Local M1 | Linux x86-64 | Linux arm64 |
| --- | ---: | ---: | ---: |
| Alt-F, short | 0.049/0.058 → 0.035/0.046 | 0.087/0.457 → 0.091/0.406 | 0.072/0.081 → 0.067/0.072 |
| Alt-F, long | 0.295/0.334 → 0.050/0.061 | 0.796/1.017 → 0.298/0.417 | 0.633/0.738 → 0.073/0.088 |
| recent, query echo | 0.031/0.039 → 0.033/0.076 | 0.043/0.051 → 0.047/0.087 | 0.047/0.060 → 0.047/0.053 |
| recent, selected row visible | 133.019/144.445 → 0.120/0.162 | 105.708/106.816 → 0.058/0.094 | 83.232/84.097 → 0.078/0.085 |
| old, query echo | 0.027/0.059 → 0.031/0.075 | 0.047/0.074 → 0.046/0.050 | 0.046/0.048 → 0.045/0.047 |
| old, selected row visible | 194.702/205.510 → 7.354/9.721 | 120.494/121.369 → 6.104/6.256 | 102.745/103.560 → 9.575/10.003 |
| typeahead, query echo | 0.065/0.098 → 0.052/0.078 | 0.092/0.393 → 0.059/0.089 | 0.089/0.097 → 0.072/0.075 |
| typeahead, selected row visible | 0.179/0.202 → 0.073/0.106 | 0.142/0.409 → 0.065/0.092 | 0.130/0.139 → 0.080/0.085 |

Linux also ran the PTY driver and the shell together under the same single-CPU affinity mask. The following cells are final-build median/p95 milliseconds over 15 trials.

| One CPU | Linux x86-64 | Linux arm64 |
| --- | ---: | ---: |
| old, query echo | 2.410/3.293 | 0.059/0.061 |
| old, selected row visible | 6.365/6.811 | 9.412/10.012 |
| typeahead, query echo | 0.074/0.210 | 0.152/0.182 |
| typeahead, selected row visible | 0.117/0.217 | 0.191/0.226 |

手元の M1 では100万件の最古の候補を表示する時間が初回 194.702/205.510 ms、最終版 7.354/9.721 ms（中央値/p95）でした。候補を探している間に打ち直した日本語の表示は 0.052/0.078 ms でした。このため全件を読み込む実装から、先に検索語を描いて必要な候補数だけ履歴を逆向きに読む実装へ切り替えました。今回の配布バイナリは手元の M1 で 1,383,744 バイト（前版 1,367,216）、ネイティブ CI の Linux x86-64・Linux arm64 でそれぞれ 1,884,888, 1,628,832 バイトです。

A literal single-term Ctrl-R lookup through 100,000 rows also ran alongside GNU Bash (31 trials on the local M1 and 21 on Linux). Tonari/Bash median milliseconds were 0.215/0.537 on the local M1, 0.113/1.183 on Linux x86-64, and 0.145/1.015 on Linux arm64. The feature comparison uses Tonari's first implementation for the multi-fragment list and partial autosuggestion. The Mac audit retained all 1,408 previous verdicts. The PTY suite also compares ordinary Alt-F word motion with Bash.

Ordinary UTF-8 commit medians on the local M1 were 0.039 ms for one scalar and 0.430 ms for 257, compared with 0.042 and 0.431 ms in the release before these features. In the same 31-trial run Bash took 0.052 and 1.254 ms. On a single logical CPU the Python PTY reader shares its scheduling time with the shell. The query-echo column includes that scheduling delay.

Reproduce the feature timings with `python3 tools/bench_history_fields.py FIRST CURRENT --entries 1000000 --runs 21` and the Bash control with `python3 tools/bench_editor_input.py CURRENT BASH --case Ctrl-R --runs 21`.

<a id="completion-picker"></a>

## 2026-11-24 · Filtering Tab completions and ranking learned arguments / 補完候補の絞り込みと使用頻度

Each cell shows median/p95 milliseconds, first working picker (`e616cea`) → page-limited search and grouped history (`6102a03`). A fresh interactive shell receives real keys through a PTY. Trials use 20,000 files or 2,001 successful journal records, three warm-ups and 31 interleaved samples per binary. The driver verifies the selected argument after Enter returns it to the command line. “Many matches” types `item`; the next edit targets the lexicographically last filename. The distinct-history fixture adds a unique tag to every recorded command. [Native CI and raw results](https://github.com/sanohiro/tonari-shell/actions/runs/45401078101)

| Operation | macOS arm64 | Linux x86-64 | Linux arm64 |
| --- | ---: | ---: | ---: |
| Open file choices | 11.349/17.936 → 12.192/19.525 | 9.160/9.765 → 8.527/8.636 | 8.600/8.695 → 8.535/8.612 |
| Filter, many matches | 0.290/1.104 → 0.052/0.172 | 0.205/0.250 → 0.044/0.064 | 0.504/0.527 → 0.052/0.062 |
| Filter, late match | 0.829/2.539 → 0.125/0.397 | 0.648/0.673 → 0.132/0.187 | 0.823/0.862 → 0.274/0.293 |
| Repeated history, first Tab | 5.528/13.435 → 1.540/4.454 | 2.440/2.465 → 0.318/0.334 | 2.687/2.735 → 0.394/0.416 |
| Repeated history, open choices | 5.523/12.939 → 1.595/2.982 | 2.399/2.424 → 0.279/0.300 | 2.652/2.687 → 0.351/0.391 |
| Distinct history, first Tab | 6.171/14.566 → 5.790/14.520 | 2.694/2.712 → 2.359/2.417 | 2.959/2.989 → 2.398/2.443 |
| Distinct history, open choices | 6.180/13.212 → 5.802/12.640 | 2.663/2.683 → 2.235/2.256 | 2.923/2.952 → 2.277/2.345 |

画面に収まる候補まで探し、次のページに進んだ時点で続きを探します。候補末尾の一件だけが一致する場合も計測しました。履歴は重複コマンドが多い場合と、すべて異なる行で同じ引数を使う場合を分けています。初回版と高速化版は同じ候補を同じ順で表示し、最終的にコマンドに渡った引数まで確認しています。

A second comparison isolated the cost of ordering filenames on open. The final build (`0430a2b`) uses packed prefix keys for large filename lists on all three targets. Each comparison below interleaves two binaries on one host. The 10,000-name listing uses the final build and the host's GNU Bash. [Native comparison, release sizes and Bash versions](https://github.com/sanohiro/tonari-shell/actions/runs/45401825828)

| Operation, median/p95 ms | macOS arm64 | Linux x86-64 | Linux arm64 |
| --- | ---: | ---: | ---: |
| Open 20,000 names, before → after sorting change | 10.639/11.901 → 10.347/11.685 | 8.590/8.835 → 6.913/7.242 | 8.562/8.697 → 6.285/6.421 |
| Filter many, final | 0.052/0.073 | 0.044/0.058 | 0.054/0.074 |
| Filter to last name, final | 0.114/0.157 | 0.125/0.251 | 0.283/0.369 |
| Print 10 names, Tonari / Bash medians | 0.190 / 0.223 | 0.063 / 0.070 | 0.080 / 0.089 |
| Print 10,000 names, Tonari / Bash medians | 13.890 / 63.529 | 5.739 / 23.341 | 5.692 / 31.731 |
| Final executable, bytes | 1,367,168 | 1,862,712 | 1,605,824 |

手元の M1 でも、初回実装と最終版を31回交互に計測しました。中央値は、2万ファイルの一覧を開くまでが 9.212 → 8.678 ms、数多く一致する部分入力が 0.196 → 0.030 ms、末尾にある一件への絞り込みが 0.623 → 0.095 ms でした。成功履歴2,001件から最初の Tab が応答するまでは、重複が多い場合で 4.572 → 0.815 ms、全行が異なる場合で 4.860 → 4.141 ms でした。ローカル配布版は機能追加前の 1,350,672 バイトから 1,367,216 バイトになりました。リンク先は引き続き libSystem 一つで、Linux は両アーキテクチャとも静的 PIE です。Mac の既存の Bash 互換判定1,408件を前回と照合し、変化はありませんでした。

To reproduce with two release executables, run `python3 tools/bench_picker.py FIRST CURRENT --files 20000 --runs 31`. For the full listing shared with Bash, run `python3 tools/bench_completion.py CURRENT --bash BASH --listing --runs 21`. The latter types Alt-? in Tonari and a second Tab in Bash, verifies every name, and includes the echo of the following keystroke. The filtered picker itself is a Tonari extension. [Picker benchmark](../tools/bench_picker.py) · [Listing benchmark](../tools/bench_completion.py)

<a id="required-glob-extension"></a>

## 2026-11-24 · Required filename extensions in the release build / 必須拡張子による候補の絞り込み

Each cell gives **previous Tonari → current Tonari / Bash**. Release binaries at `baa07c6` and `4c78f6d` ran on the same machine and filesystem. Each row used five warm-ups and 31 interleaved measurements per shell after a readiness handshake. The directory contained 20,000 names with fixed-width numbers and an ASCII, Japanese or emoji character. On the local M1, the complete NUL-delimited lists from both builds and Bash matched in all five cases. Native CI also compared Bash's full argument list for case folding, extended patterns, quoted metacharacters, directory components and hidden files. [Benchmark cases](../tools/bench_scripts.py) · [Release regression test](../tests/shell.py) · [All native timings](native-2026-11-24/required-extension.tsv)

| 20,000 entries, median ms | Local M1 | macOS arm64 CI | Linux x86-64 CI | Linux arm64 CI |
| --- | ---: | ---: | ---: | ---: |
| `entry-?????-?.log` · 5% | 11.422 → **9.258** / 26.252 | 11.714 → **9.492** / 27.433 | 4.703 → **3.798** / 8.418 | 5.466 → **4.370** / 10.805 |
| `entry-?????-?.zip` · 0% | 10.994 → **8.725** / 22.256 | 12.419 → **9.677** / 25.282 | 4.381 → **3.457** / 8.019 | 5.274 → **4.136** / 10.374 |
| `entry-?????-?.txt` · 95% | 19.399 → **19.309** / 130.572 | 20.758 → **20.971** / 147.640 | 8.448 → **8.231** / 17.002 | 8.407 → **8.388** / 20.641 |
| `*.log` · 5% | 9.268 → **9.135** / 25.617 | 9.378 → **9.380** / 26.547 | 3.861 → **3.878** / 8.051 | 4.409 → **4.406** / 10.306 |
| `entry-?????-?.*` · 100% | 19.185 → **19.250** / 137.084 | 20.853 → **20.610** / 159.910 | 8.829 → **8.496** / 17.360 | 8.616 → **8.607** / 21.120 |

2万件のうち1,000件または0件が一致するケースのほか、ほぼ全件が一致する場合、単純な星印だけの場合、固定拡張子が存在しない場合も同じ方法で測りました。各 OS の UTF-8 ロケールで比較し、Linux は x86-64 と arm64 のネイティブランナーを使用しました。 [実機 CI とバイナリ情報](https://github.com/sanohiro/tonari-shell/actions/runs/45381485844) · [Linux 互換性監査](https://github.com/sanohiro/tonari-shell/actions/runs/45381518013)

Across the 72 script workloads, all three native CI runners recorded lower medians than Bash. Tonari took at most two-thirds of Bash time in 58/72 on macOS arm64, 63/72 on Linux x86-64 and 62/72 on Linux arm64. The 95%-matching pattern was 0.213 ms (1.0%) slower than the previous build on the hosted Mac.

The Mac release executable measured 1,350,672 bytes locally, exactly the previous size. The native Linux x86-64 release was 1,838,008 bytes (+544) and arm64 was 1,584,808 bytes (+384), both stripped static PIE executables. The current and previous feature-inventory verdicts agreed in all 7,558 platform/case observations (macOS 1,408, Debian 1,522 and Ubuntu 1,553 on each Linux architecture). All five large fixtures also produced the same ordered NUL-delimited results as Bash in functional checks on both Linux targets.

8ファイルだけのディレクトリでも、手元の M1 で256回の展開を一組として31回測定しました。全件一致する `x?.txt` は前版6.535 ms、今回6.460 ms、一致しない `x?.log` は5.676 → 5.656 ms、単純な `*.txt` は6.352 → 6.350 msでした。

<a id="ripgrep-16-trials"></a>

## 2026-11-24 · ripgrep 16 transfer experiments / ripgrep 16 の手法を使った試作

On a native Apple M1, build both the control at `7342e88` and each separate experimental change with `tools/build-release.sh --host-toolchain` (Homebrew rustc 1.96.1, arm64). These timings compare experimental builds. They are separate from the distribution-build timings below. For the glob experiment, create 20,000 files named `entry-{i:05}-{mark}.{ext}`, cycling through `a`, `雪` and `🐟`. Use `log` every 20th entry and `txt` elsewhere. Run `shopt -s nullglob; set -- fixture/PATTERN; echo "$#"` after the ready marker under `en_US.UTF-8`. Rotate the two Tonari builds and Bash 5.2.37 for three warm-ups and 15 samples each. Repeat with the Tonari order reversed. Check the complete NUL-separated path list against Bash before timing each workload. [Script timer](../tools/bench_scripts.py) · [Upstream GlobSet strategies](https://github.com/BurntSushi/ripgrep/blob/16.0.0/crates/globset/src/glob.rs#L51-L70)

| Pattern | Matches | Current / prototype / Bash, median ms | Repeat, current / prototype ms |
| --- | ---: | ---: | ---: |
| `entry-?????-?.log` | 1,000 | 11.450 / 9.341 / 25.912 | 11.542 / 9.302 |
| `entry-?????-?.txt` | 19,000 | 18.830 / 18.757 / 118.761 | 18.663 / 18.404 |
| `entry-?????-?.zip` | 0 | 11.171 / 8.780 / 22.196 | 11.106 / 8.692 |
| `*.log` | 1,000 | 9.311 / 9.197 / 25.309 | 9.304 / 9.205 |
| `entry-?????-?.*` | 20,000 | 18.696 / 18.286 / 124.250 | 18.527 / 18.920 |

試作では、大文字・小文字を区別する一般の照合器に渡す前に、パターンが要求する英数字の拡張子を一度取り出し、末尾が違う候補を除外しました。一致が5%以下の2条件で短縮が再現しました。通常の `*.log` はすでに末尾を直接比較します。ドットファイル、引用、文字クラス、拡張パターンなどを組み合わせた別の37条件でも、試作・現行・Bash の出力を照合しました。2つの Tonari 実験ビルドはともに1,566,800バイトでした。Linux 実機での速度は今回の計測範囲外です。

A separate Ctrl-R experiment accepted a plain substring hit directly when it lay in the unescaped command field of a valid history record. On 100,000 mixed entries, the oldest Japanese match took 1.368 → 1.374 ms (p95 1.624 → 1.587 ms). Swapping execution order gave 1.386 → 1.332 ms (p95 1.565 → 1.522 ms). For a missing query through Enter, medians were 1.187 → 1.141 ms and 1.134 → 1.157 ms. Each run rotated 41 fresh PTYs per variant and checked the executed command after recall. These comparisons did not establish a repeatable latency reduction. [PTY workload](../tools/bench_editor_input.py) · [Engineering notes](engineering-notes.md)

Ctrl-R の試作では、履歴の一致箇所がコマンド欄内で、エスケープを含まない場合に再照合を省きました。入力から表示までの時間を測ると、10万件の日本語検索では初回と再計測で中央値の差の符号が変わりました。

<a id="native-glob-launch-io"></a>

## 2026-11-24 · Large globs, short-lived processes and bulk input / 大量展開・外部起動・一括読み込み

On a local Apple M1, tests alternated the new build, `be82bcf` and GNU Bash 5.2.37 on the same filesystem. Values are median milliseconds. Interactive timings end at the verified output of the 16th external command. Script timings start at a readiness handshake. The glob fixture uses a literal directory prefix and six-digit Japanese filenames. The mapfile fixture contains exactly 16 MiB. Each named script ran 17 measured trials. The final foreground build ran 81 PTY trials per shell. [Script driver](../tools/bench_scripts.py) · [Foreground driver](../tools/bench_foreground.py)

| Local M1 | Previous | Tonari | Bash |
| --- | ---: | ---: | ---: |
| `set -- numbered/*.txt`, 100,000 files | 291.689 | 87.121 | 799.336 |
| 40,000 unstructured multilingual filenames | 115.436 | 83.240 | 479.585 |
| 4,096 mixed filenames, one expansion | 6.379 | 4.073 | 17.192 |
| 16 foreground launches in a terminal | 25.661 | 17.405 | 26.897 |
| 16 MiB into `mapfile -t`, 4,096 records | 11.327 | 4.761 | 23.706 |

端末内で16個の外部コマンドを実行する計測には、キー送信から結果が疑似端末に届くまでを含みます。設定なしの非対話シェルでは、別の41回の比較で外部起動16回が 16.777 ms、同じ処理を直接書いた C が 16.527 ms でした。2段パイプ16回は 21.654 / 21.431 ms、標準エラーの複製付き16回は 18.240 / 18.010 ms でした。C の対照には起動したプログラム自身の実行と終了待ちを含みます。[C の対照](../tools/bench_spawn.c)

A broader fixture exposed a regression in the initial byte-presort prototype. On 40,000 randomly intermixed Latin, Greek, Cyrillic, Japanese and emoji names in the English locale, it took 99.605 ms versus 66.357 ms previously. The final sample-based choice took **52.905 ms**. In the Japanese locale the three times were 235.863, 141.439 and **100.619 ms**. A trial building full `wcsxfrm` keys took 115.803 ms (English) and 160.528 ms (Japanese) in a separate rotation. The exact filename order matched the previous build and Bash in English, Swedish and Japanese. The CI workload uses the same alphabet and seed, with a literal directory prefix.

連番だけの結果で判断すると、無関係な綴りが混在するディレクトリで遅くなることがわかりました。両者を判別する処理を加え、最速だった連番の経路を維持しつつ、混在する4万件でも前版を上回りました。判別はソート方法だけを選び、最終的な順序は全件を実際のロケールで比較して決めます。

A separate paired mapfile experiment varied buffer size after switching the delimiter scan to memchr. For 16 MiB of 4 KiB records, 8 KiB versus 64 KiB took 5.475 versus 4.653 ms. With 1 MiB records the medians were 5.956 and 5.059 ms. For 65,536 small records they were 3.938 and 3.871 ms. A separate 2,000-line fixture repeated 16 times took 1.208 ms with either buffer.

起動では Mach-O の12シンボルを先頭にまとめるリンク配置を2回比較しました。最初の201回は `-c ':'` が 2.790 → 2.717 ms、順序を逆にした241回は 2.173 → 2.172 ms でした。チェーン形式の dyld 修正情報も試し、201回で 2.176 → 2.193 ms。10万件の履歴を予約済み領域に直接読み込む試作でも、71回のプロンプト表示は 5.191 → 5.251 ms でした。既定のリンク配置と履歴読み込みを維持しました。別の201回の起動から終了までの比較では最小 C 実行ファイルが 2.524 ms、Tonari のバージョン表示が 3.027 ms、`-c ':'` が 3.026 ms でした。これらは温まったファイルキャッシュでの観測です。

On the M1, exec to a configuration-free prompt took 2.689 ms in Tonari, 2.730 ms in the previous build and 5.309 ms in Bash. Starting and exiting with `-c :` took 2.229, 2.264 and 4.522 ms. A separate 101-trial check used a temporary HOME with a copy of the user's 2,052-byte Bash rc file. Exec through its final prompt took 2.837 ms in Tonari, 2.905 ms in the previous build and 5.418 ms in Bash. The generated local arm64 distribution executable is 1,350,672 bytes (+16,640). It passes strict signature verification, contains no DWARF segment and directly links only to libSystem. [Startup driver](../tools/bench_login.py) · [Release checks](../tools/build-release.sh)

通常の外部 `cat` についても、入出力リダイレクトと3段のパイプの全出力を23回ずつ照合しました。64 B のパイプは現行5.760 ms、前版5.753 ms、Bash 8.459 ms。16 MiB では順に12.610 / 12.514 / 15.687 ms。16 MiB のリダイレクトは14.085 / 13.881 / 16.341 msで、今回の読み込み改善はデータを処理する組み込みコマンドで計測されました。[転送と全バイト検証](../tools/bench_streams.py)

| Native medians, ms (previous → Tonari / Bash) | macOS arm64 | Linux x86-64 | Linux arm64 |
| --- | ---: | ---: | ---: |
| 100,000 numbered UTF-8 filenames | 327.446 → **95.283** / 881.375 | 77.028 → **65.337** / 140.970 | 62.438 → **57.295** / 125.448 |
| 40,000 mixed UTF-8 filenames | 136.370 → **135.839** / 551.523 | 38.796 → **33.154** / 71.488 | 28.005 → **21.678** / 60.839 |
| 16 external commands, ready PTY | 34.195 → **29.354** / 37.358 | 9.227 → **9.210** / 11.292 | 9.776 → **9.715** / 11.870 |
| 16 MiB via mapfile | 12.814 → **5.538** / 56.120 | 19.543 → **17.195** / 68.080 | 16.772 → **10.854** / 62.690 |
| Exec to first prompt | 2.669 → **2.694** / 7.120 | 0.709 → **0.716** / 1.479 | 0.859 → **0.867** / 1.570 |

実機 CI では各ランナーで67種類のスクリプトを各31回、シェルの起動を各71回、起動済み端末での外部コマンドを各31回測定しました。各列の前版・今回・Bash は同じランナーで交互に実行したものです。Linux x86-64 の配布形式は strip 済みの静的 PIE で 1,837,464 バイト（前版比 +416 バイト）です。 [全216件の計測結果](native-2026-11-24/glob-launch-io.tsv) · [macOS arm64](https://github.com/sanohiro/tonari-shell/actions/runs/45374234907) · [Linux x86-64](https://github.com/sanohiro/tonari-shell/actions/runs/45373366933/job/138373038689) · [Linux arm64](https://github.com/sanohiro/tonari-shell/actions/runs/45373366933/job/138373038104)

All 67 script medians were faster than Bash on each native runner. The two-thirds target held for 55/67 on macOS, 58/67 on Linux x86-64 and 57/67 on Linux arm64. On the hosted Mac, the mixed 40,000-name expansion was essentially unchanged from the previous version. Interactive launching improved by 14% there, reaching 79% of Bash time, versus 65% of Bash time on the local Mac. The hosted Mac's previous release returned status 1 from `true` in an earlier trial. The benchmark now identifies the offending executable and retries an invalid historical control at most twice. A failure from the current release or Bash fails the run. All foreground samples were valid on the final hosted run. Empty measurements in the TSV are marked `NA`. [Earlier historical-control failure](https://github.com/sanohiro/tonari-shell/actions/runs/45373366933/job/138373038934)

Comparing the feature inventory to the preceding release gave the same verdict for all 1,408 macOS cases, all 1,522 Debian cases on each Linux architecture and all 1,553 Ubuntu x86-64 cases. On Ubuntu arm64, one of 1,553 labels changed from an inconclusive Bash control to the known GNU `run-trap` DEBUG difference, with the same first differing line as the three preceding-release retries. The local suite passed 55 Rust tests and 162 integration tests, with the two Linux-only cases skipped on macOS. [Native Linux compatibility runs](https://github.com/sanohiro/tonari-shell/actions/runs/45374000358) · [Previous trap results](native-2026-11-24/history-parity.md)

Linux 実機で前版と照合した結果、新しい互換性の差は見つかりませんでした。Ubuntu arm64 では、前回 Bash 自身の出力が安定しなかった1件で既知の DEBUG トラップの差を再確認しました。Mac の端末試験では、子が最初に端末を読めること、停止と再開、シグナルマスクの継承も確認しています。

## 2026-11-24 · Reverse-history latency against Bash / Bash との履歴検索比較

In a fresh PTY with 100,000 entries on a native M1 runner, recalling the oldest Japanese match took **0.668/1.357 ms** in Tonari and **1.063/2.034 ms** in Bash (median/p95). The previous Tonari took 1.584/2.685 ms on the same host. Including startup, the medians were 7.272 ms for Tonari and 32.901 ms for Bash. The native comparisons also cover mixed-language journals, misses through Enter, and a million entries. [Results, regressions and release sizes](native-2026-11-24/history-parity.md) · [Command timings](native-2026-11-24/history-parity.tsv)

Mac・Linux x86-64・Linux arm64 の履歴検索は計30条件すべてで中央値・p95 ともに Bash より速く、28条件で中央値が 2/3 以内でした。同じ試行で起動時間と入力応答を記録し、Bash より中央値が遅ければ CI の履歴検証が失敗するようにしました。シェルスクリプトと機能別ベンチの結果も掲載しています。 [実測と再現手順](native-2026-11-24/history-parity.md)

## 2026-11-24 · Matched trials for the previous misses / 速度未達の実装比較

The four native implementation trials cover all 852 previous misses. The fixed batches met the two-thirds target in **214** observations, with **38** more in a 1,024-iteration batch. **472** tried observations remain above target after applying the measured allowances. 前回未達の全行について、変更前後・コンパイラ別・Bash 比と入力から表示までの実測を公開しました。 [Final results / 最終結果](native-2026-11-24/replay.md) · [Per-feature timings](native-2026-11-24/replay.tsv)

<a id="shell-workloads"></a>

## 2026-11-24 · Native shell workloads / シェルの実行時間

Each cell shows **Tonari p50/p95 · Bash p50/p95**, in milliseconds. The production build at `bef7103` ran natively on three CPU/OS combinations. The throughput driver rotates shells, waits for readiness, checks the output and status, then reports 31 timed samples per shell. Startup uses 71 samples and Ctrl-R uses 41. PTY latency ends when the requested result becomes visible. Both Tab cases open a fresh shell per sample. With 10,000 files the timer ends when the unique UTF-8 completion is visible. With 100,000 files it ends when the character queued after Tab is echoed. The completed line is checked on a subsequent redraw. [Native CI](https://github.com/sanohiro/tonari-shell/actions/runs/45320000020) · [All measurements](native-2026-11-24/workload-budget.tar.gz)

| Workload, p50/p95 ms | Linux x86-64 | Linux arm64 | macOS arm64 |
| --- | ---: | ---: | ---: |
| Ctrl-R, 100,000 history entries | 0.480/0.570 · 1.083/1.630 | 0.568/0.624 · 1.014/1.113 | 1.121/1.971 · 0.924/1.685 |
| Tab, unique UTF-8 completion in 10,000 entries | 2.757/2.848 · 2.975/3.001 | 1.857/1.891 · 2.046/2.063 | 3.943/5.860 · 7.951/10.336 |
| Key echo after Tab, 100,000 entries | 0.119/0.142 · 76.483/77.223 | 0.099/0.107 · 57.916/60.087 | 0.226/0.906 · 659.553/902.687 |
| Display all 10,000 completion candidates | 9.140/9.291 · 56.591/60.324 | 6.399/6.512 · 32.350/33.229 | 12.961/14.563 · 66.236/86.970 |
| Paste 16 KiB, packet to visible marker | 3.107/3.629 · 44.824/47.732 | 1.992/2.240 · 38.735/40.332 | 4.987/9.348 · 31.452/42.610 |
| Exec to first prompt | 0.519/0.560 · 1.074/1.128 | 0.835/0.885 · 1.480/1.562 | 2.658/4.667 · 7.085/11.342 |
| Start and exit, `-c :` | 0.173/0.215 · 0.576/0.637 | 0.376/0.437 · 0.874/0.952 | 2.785/4.926 · 8.182/11.364 |
| Parse 2,000 different multiline function bodies | 3.647/3.703 · 5.985/6.088 | 3.744/3.799 · 7.871/7.939 | 3.916/4.596 · 7.704/9.298 |
| Replace one literal function 2,000 times | 0.564/0.584 · 2.130/2.237 | 0.635/0.672 · 2.896/2.931 | 0.724/0.795 · 2.786/3.052 |
| 4,096 UTF-8 names, one expansion | 1.918/1.992 · 2.912/3.037 | 1.660/1.701 · 3.603/3.658 | 10.754/18.832 · 25.209/41.526 |
| Read lines into an array | 2.005/2.037 · 3.105/3.200 | 0.993/1.028 · 4.228/4.314 | 1.476/3.838 · 4.651/10.622 |
| 2,000 integer increments by assignment | 0.695/0.721 · 2.393/2.432 | 0.633/0.666 · 3.275/3.357 | 0.912/1.921 · 3.536/8.294 |
| List all resource limits 128 times | 0.807/0.831 · 1.290/1.334 | 0.830/0.854 · 2.041/2.077 | 0.934/1.694 · 2.608/4.881 |
| Read 2,000 lines in a shell loop | 4.198/4.285 · 6.740/6.923 | 4.873/4.928 · 9.842/9.939 | 7.026/13.709 · 16.069/28.618 |
| 16 external two-stage pipelines | 6.972/7.898 · 9.323/9.582 | 11.821/12.104 · 14.527/14.949 | 42.702/56.151 · 49.119/64.457 |

On Linux x86-64, launching and waiting for 16 external `true` processes took **4.808 / 4.819 / 6.976 ms** for Tonari, the direct C program and Bash respectively. Across the script workloads, the counts above two-thirds of Bash time were Linux x86-64 9/61 · Linux arm64 9/61 · macOS arm64 9/61. The full scripts file identifies which of these workloads have an equivalent C measurement. The feature inventory covers additional workloads. A separate native arm64 trial on Debian measured 128 full limit listings at 1.542 ms before direct label formatting, 1.170 ms after, and 3.152 ms in Bash. Each output byte was checked against the same shell’s untimed result. The C controls are provided for individual process, pipe and directory workloads. Other rows remain open when the measured shell exceeds the target. Stripped release sizes in column order were 1,790,968/1,543,168/1,300,768 bytes. [C workload definitions](../tools/bench_spawn.c) · [All measurements](native-2026-11-24/workload-budget.tar.gz)

各セルは「Tonari の中央値/p95 · Bash の中央値/p95」で単位は ms です。履歴と補完は実際の疑似端末で、起動は exec から最初のプロンプトまで、関数再定義は2,000件を読み込んで最後に定義した関数の結果が返るまでを測りました。外部コマンドには同じ実行ファイルを同じ回数起動する C 版も含めました。反復可能な機能のうち Bash の2/3以内は 1,928/2,780 件でした。未達 852 件の各行には絶対時間も残しています。 [機能別結果](compatibility.md#repeated-workloads) · [All measurements](native-2026-11-24/workload-budget.tar.gz)

On the local M1, reading the oldest of one million records took 6.208/7.241 ms with 128 KiB blocks, 5.074/5.527 ms with 240 KiB and 4.425/5.001 ms with 512 KiB (median/p95). The 512 KiB build increased the native x86-64 Ctrl-R median for 100,000 entries from 0.424 to 0.558 ms. At 240 KiB the same-run comparison was 0.394 to 0.417 ms, and Linux arm64 measured 0.647 to 0.641 ms. On the hosted M1, 240 KiB reduced the same cold 100,000-entry search from 1.881/3.223 to 1.361/2.454 ms. Bash took 0.878/1.878 ms. Tonari uses 240 KiB on all three targets. Starting a fresh PTY session on the local M1 and finding the oldest matching entry in a 100,000-row journal took 6.032/6.656 ms with the 240 KiB build and 22.208/23.173 ms with Bash 5.2.37. This interval includes startup and history loading. [240 KiB trial](https://github.com/sanohiro/tonari-shell/actions/runs/45316981578) · [All measurements](native-2026-11-24/workload-budget.tar.gz)

履歴の読み取り単位は全 CPU 共通の 240 KiB にしました。512 KiB では手元の Mac で古い履歴の検索時間がさらに短くなる一方、Linux 実機では10万件の Ctrl-R が arm64 と x86-64 の両方で遅くなりました。表の Ctrl-R は入力から表示まで、PTY を開くところから測った値にはシェル起動と履歴の読み込みも含みます。 [All measurements](native-2026-11-24/workload-budget.tar.gz)

<a id="function-redefinitions"></a>

## 2026-11-24 · Function definitions and calls / 関数の再定義と呼び出し

Each cell gives **previous Tonari → current Tonari / Bash**, in milliseconds. The driver starts the shell, waits for its ready marker, then times sourcing the script through process exit. It checks every byte of output and the exit status. Each shell ran five warmups and 61 measured samples per workload, rotating the execution order on the same native CI runner. Linux used Bash 5.2.21 and macOS used Bash 5.3.20. The two Tonari revisions are `fc45276` and `5958ee7`. [Workload definitions](../tools/bench_scripts.py) · [Native jobs and host details](https://github.com/sanohiro/tonari-shell/actions/runs/45306401686)

| Workload, median ms | Linux x86-64, Xeon 6975P-C | Linux arm64, Neoverse-N2 | macOS arm64, Apple M1 |
| --- | ---: | ---: | ---: |
| Replace one name with 2,000 different literal bodies, then call the last | 2.654 → **0.730** / 2.104 | 3.314 → **0.975** / 2.917 | 2.189 → **0.805** / 3.108 |
| Replace a quoted `"$@"` wrapper 2,000 times | 2.994 → 1.753 / 2.937 | 3.971 → 2.154 / 4.005 | 2.520 → 1.354 / 4.250 |
| Define 2,000 distinct names | 3.268 → 1.405 / 3.409 | 4.226 → 1.416 / 4.724 | 2.863 → 1.259 / 3.870 |
| Replace 2,000 multiline bodies containing `local` and `if` | 6.711 → 4.941 / 5.874 | 8.797 → 6.382 / 7.881 | 7.331 → 5.221 / 9.532 |
| Execute one parsed compound definition 2,000 times in a loop | 3.231 → 0.816 / 3.045 | 3.906 → 1.162 / 4.072 | 2.374 → 1.053 / 3.891 |
| Call every new literal body and verify all 2,000 results | 7.099 → 4.510 / 7.762 | 9.420 → 6.623 / 11.452 | 7.576 → 4.156 / 17.119 |
| Call one literal function 2,000 times | 3.698 → 3.675 / 6.347 | 4.396 → 4.426 / 9.797 | 4.105 → 4.331 / 13.880 |

For the original redefinition case, Tonari's p95 was 0.760, 1.007 and 1.817 ms in column order. Replacing distinct multiline compound bodies still took 84% and 81% of Bash time on Linux. On the hosted M1 the warmed literal-call median increased by 0.226 ms over 2,000 calls and its p95 changed from 7.996 to 8.011 ms. The stripped CI executables grew by 13,088, 9,192 and 16,544 bytes respectively. The TSV includes whole-script timings, the general function-call control, startup (101 samples), sizes and all p95 values. [All 60 measurements](native-2026-11-24/functions.tsv)

On a separate local Apple M1 with Bash 5.2.37, exec to the first interactive prompt with Git's 94,826-byte completion script took 5.400 → 5.220 / 9.465 ms. With a 760-line function in `.bashrc` it took 3.003 → 2.807 / 6.334 ms. Both fixtures use 61 interleaved samples per shell. [PTY benchmark](../tools/bench_login.py) · [Reproducible rc files](../tools/ci/native-bench.sh)

On the same M1, supplying the 2,000 literal definitions through `-c` took 5.154 → 3.682 / 8.179 ms including launch and exit. Writing the script to a pipe on standard input took 15.694 → 14.165 / 18.700 ms. For the multiline compound fixture those two entry points took 13.757 → 10.944 / 12.606 ms and 53.613 → 50.483 / 52.546 ms. Each test rotated three shells, discarded three warmups, measured 41 samples and verified the final output. 同じ台本でも入力元で差が出ます。単純な2,000回再定義の起動込み中央値は `-c` で 3.682 ms、標準入力のパイプ経由で 14.165 ms でした。

On that M1, sourcing a 20,888,892-byte file which replaced the same function a million times took 0.815 → 0.203 / 1.065 seconds. Median peak resident size was 3,080,192 → 2,834,432 / 27,164,672 bytes (`/usr/bin/time -l`, one warmup and seven interleaved samples per shell). The file used the literal fixture above with its count increased to one million and printed `999999` on every run. 同じ名前を100万回再定義する試験では、Tonari の中央値が 0.815 秒から 0.203 秒に短縮し、ピーク常駐メモリの中央値も約 3.08 MB から 2.83 MB に減少しました。

表はシェル起動後の中央値で、各欄は「旧 Tonari → 新 Tonari / Bash」(ms) です。単純な関数の再定義は Bash の26～35%の時間になり、定義の直後に毎回呼んで出力を検証するケースでも3環境とも短縮しました。`local` と `if` を含む異なる複数行の本体を毎回読み直す場合は、Linux では Bash より速いものの目標の 2/3 に届いていません。手元の M1 では Git 補完を読み込む対話起動も 5.400 ms から 5.220 ms に短縮しました。

The full inventory preserved all 7,558 earlier feature verdicts. Against the published snapshot, 146 whole-process medians crossed above the 2/3 target and 91 crossed back within it. In the already-started measurements those counts were 79 and 83. The Debian x86-64 feature snapshot ran on an Intel Xeon 6975P-C and its rerun on an AMD EPYC 9V45. Each function comparison in the table above used one host for all three binaries. The archive contains the platform matrices, every crossing with both shells' times, host details and the raw function reports. 全機能一覧も5環境で再計測しました。以前の計測から目標の境界をまたいだ項目は、両方向とも機能名・実測値つきで収録しています。 [Full audit and native reports](native-2026-11-24/function-audit.tar.gz)

<a id="native-x86-completion"></a>
<a id="native-ci"></a>

## 2026-11-24 · Native CPU measurements / ネイティブ CPU での再計測

The x86-64 jobs have run on AMD EPYC 7763 and 9V74, Intel Xeon 6975P-C, and Intel Xeon Platinum 8573C. The Linux arm64 runner reports Arm Neoverse-N2, and the macOS arm64 runner reports Apple M1. Linux exposed four vCPUs and macOS three. Historical Rosetta timings below describe the Apple silicon translation environment. Use the native data for algorithm and compiler decisions. [Timings, hardware and design decisions](native-2026-11-24/README.md) · [Full feature matrix](native-2026-11-24/matrix.md) · [Workflow](../.github/workflows/native-benchmarks.yml)

With 12 independent directory branches on AMD, the shared completion implementation reduced median/p95 to 3.523/3.612 ms, from 8.687/8.778 ms in the former serial-only implementation. With affinity restricted to one CPU, the shared policy ran serially at 8.727/8.827 ms versus 8.643/8.696 ms. The benchmark interleaved 41 samples per binary and verified the inserted path. [Native completion job](https://github.com/sanohiro/tonari-shell/actions/runs/45286039424/job/138082515521)

x86-64 専用の直列化を撤回しました。AMD の4 vCPU では12ディレクトリの補完が約2.47倍速くなり、1 CPU では両方が直列で中央値の差は0.084 msでした。以下の旧表に含まれる Rosetta の値は、当時の測定条件を追跡するために残しています。

<a id="editing-operations"></a>

## 2026-11-24 · Editing latency and CPU budget / 編集遅延と CPU 数

The first table measures a key sequence and its final visible marker on an approximately 64 KiB command. For example the Delete sample sends Home, Forward, Delete and `@`. After every sample the driver reads the actual editor buffer with `bind -x` and compares every byte with the expected result. Tonari and Bash use the same Insert and Alt-W bindings. The previous release had no overwrite mode. Each cell gives the previous Tonari median → current Tonari median / p95, followed by the Bash median in parentheses, all in milliseconds. [Editing benchmark](../tools/bench_editing.py)

Linux measurements in this section used one available CPU with both affinity and cgroup quota, except where the directory table lists a different count. macOS ran on an Apple M1. For the large and short commands, macOS used 9 and 13 samples per shell and operation, Debian arm64 used 9 and Debian x86-64 used 7. The driver discarded two warmups and rotated the shell order. With these sample counts p95 is the largest observed sample. These are PTY measurements on a ready shell. They exclude graphical rendering and IME preedit.

| Edit at ~64 KiB | macOS arm64 | Debian arm64, 1 CPU | Debian x86-64, 1 CPU (Rosetta) |
| --- | ---: | ---: | ---: |
| append | 0.519 → 0.027/0.029 (0.613) | 0.878 → 0.063/0.067 (0.620) | 1.176 → 0.398/0.424 (1.417) |
| insert near head | 1.852 → 0.068/0.074 (2.595) | 2.296 → 0.122/0.137 (5.646) | 2.843 → 0.474/0.477 (5.008) |
| Delete near head | 1.898 → 0.091/0.105 (10.104) | 2.345 → 0.160/0.166 (82.231) | 2.800 → 0.553/0.563 (12.632) |
| Backspace near head | 2.700 → 0.088/0.092 (10.622) | 3.246 → 0.164/0.179 (82.767) | 3.762 → 0.608/0.619 (13.678) |
| character left/right | 3.615 → 0.052/0.058 (2.754) | 3.860 → 0.088/0.103 (2.754) | 4.319 → 0.453/0.456 (5.496) |
| word left | 1.095 → 0.037/0.057 (1.158) | 1.438 → 0.078/0.086 (1.287) | 1.993 → 0.514/0.519 (2.634) |
| word right | 1.133 → 0.065/0.072 (2.106) | 1.690 → 0.126/0.131 (5.638) | 2.155 → 0.551/0.649 (4.118) |
| Home | 0.565 → 0.055/0.063 (1.501) | 0.893 → 0.122/0.161 (4.326) | 1.097 → 0.432/0.445 (3.826) |
| End | 1.783 → 0.068/0.080 (1.755) | 2.304 → 0.091/0.106 (1.691) | 2.581 → 0.502/0.512 (3.593) |
| overwrite | — → 0.102/0.112 (3.421) | — → 0.156/0.170 (9.596) | — → 0.644/0.670 (6.562) |
| copy and yank | 5.712 → 0.118/0.121 (11.352) | 5.554 → 0.231/0.240 (80.320) | 6.377 → 0.768/0.780 (15.465) |
| kill and yank | 1.821 → 0.074/0.085 (3.537) | 2.204 → 0.089/0.136 (2.880) | 2.714 → 0.601/0.624 (5.248) |
| IME at head | 0.552 → 0.063/0.069 (1.607) | 0.912 → 0.125/0.138 (4.432) | 1.184 → 0.435/0.452 (3.433) |
| multiline paste at head | 1.192 → 0.090/0.097 (9.516) | 1.553 → 0.161/0.186 (80.300) | 2.097 → 0.533/0.541 (11.292) |

On the short fixture (about 96 bytes plus the sentinel text) the ranges below give the smallest and largest per-operation medians across the same 14 operations. The last column identifies the largest per-operation p95.

| Platform | Current median range (ms) | Highest current p95 (ms) |
| --- | ---: | ---: |
| macOS arm64 | 0.016–0.059 | 0.065 (copy and yank) |
| Debian arm64 | 0.060–0.091 | 0.103 (overwrite) |
| Debian x86-64 (Rosetta) | 0.316–0.610 | 0.646 (Backspace near head) |

To measure occasional stalls, the steady-state run sent 512 individually acknowledged UTF-8 edits in each of three sessions, after 16 warmup edits per session. Each acknowledgement is a distinct visible character. The near-head sequence moves left one character before each insertion. After each session the driver checks the entire 64 KiB command including all insertions. Cells give previous Tonari / current Tonari / Bash p99, followed by the maximum observed for current Tonari in parentheses, all in milliseconds. Run with `--size 65536 --steady 512 --runs 3`. [Steady-state driver](../tools/bench_editing.py)

| Repeated edit (1,536 samples each) | macOS arm64 | Debian arm64, 1 CPU | Debian x86-64, 1 CPU (Rosetta) |
| --- | ---: | ---: | ---: |
| Append | 3.996 / 0.020 / 0.579 (0.051) | 1.044 / 0.070 / 0.622 (0.102) | 1.093 / 0.073 / 1.155 (0.105) |
| Left and insert near the head | 14.821 / 0.049 / 9.754 (0.054) | 3.108 / 0.222 / 119.217 (0.771) | 2.831 / 0.138 / 17.687 (0.169) |

キーを連続入力した試験では、1 操作ごとにその文字が表示されたことを確認して次を送っています。3 セッション計 1,536 操作の p99 と最大値を記録しました。

The following fixture contains 100,000 history records. Up recalls active-session history, Down restores a draft and Ctrl-R searches for the oldest matching saved command. The paste clock starts with the first write and stops when the last scalar is visible. The driver checks the entire value after Enter. The table uses the same previous median → current median / p95 (Bash median) format. [History and paste benchmark](../tools/bench_editor_input.py)

| History or paste | macOS arm64 | Debian arm64, 1 CPU | Debian x86-64, 1 CPU (Rosetta) |
| --- | ---: | ---: | ---: |
| paste 16384 B + marker | 2.473 → 2.333/2.341 (16.940) | 2.837 → 2.655/3.114 (21.947) | 5.133 → 4.797/5.364 (23.620) |
| paste 1048576 B + marker | 154.766 → 143.454/149.800 (1094.225) | 157.768 → 148.396/162.197 (1881.410) | 155.886 → 135.123/138.411 (1827.504) |
| Up twice (100k entries) | 0.042 → 0.041/0.044 (0.056) | 0.724 → 0.432/0.752 (0.088) | 2.487 → 2.297/2.374 (0.424) |
| Down to draft (100k entries) | 0.022 → 0.022/0.053 (0.044) | 0.302 → 0.302/0.311 (0.080) | 0.413 → 0.416/0.433 (0.131) |
| Ctrl-R (100k entries) | 0.825 → 0.831/0.878 (0.573) | 0.837 → 0.544/0.942 (0.811) | 3.773 → 3.336/3.962 (3.058) |

The branching fixture resolves one abbreviated path across 12 directories with 2,048 unrelated files per directory. The sequential build already supports this path syntax. Both builds return the same unique result. Cells give median / p95 in milliseconds. [Completion benchmark](../tools/bench_completion.py)

| Host and available CPUs | Sequential implementation | Current implementation | Samples |
| --- | ---: | ---: | ---: |
| macOS arm64 · host | 8.956 / 9.438 | 4.731 / 5.144 | 21 |
| Debian arm64 · 8 CPUs | 2.951 / 3.003 | 1.018 / 1.354 | 19 |
| Debian arm64 · 1 CPU | 2.911 / 2.971 | 2.928 / 2.968 | 17 |
| Debian x86-64 (Rosetta) · 8 CPUs | 5.302 / 5.438 | 5.100 / 5.587 | 19 |
| Debian x86-64 (Rosetta) · 1 CPU | 5.229 / 5.731 | 5.070 / 5.206 | 17 |

The arm64 release selects up to four participants. At eight available CPUs, the translated x86-64 prototype took 9.039 ms against 5.325 ms for the sequential comparison on this fixture. The serial-only x86-64 binary in this table was 38,632 bytes smaller than that prototype. The correction above restores the shared scan policy.

During a separate 10,001-file scan, the driver injects a key 1 ms after Tab. The first pair of measurements covers the entire scan on an uninterrupted invocation. The next pair covers key arrival to visible echo on a separate invocation. The final column is a committed IME string after a declared terminal-independent callback has started its 100 ms helper. Values are current Tonari median / p95 in milliseconds. macOS used 31 scan and 21 callback samples. The single-CPU Linux runs used 13 and 9.

| Host | Tab to filename | Key during scan | IME during helper |
| --- | ---: | ---: | ---: |
| macOS arm64 | 3.475 / 3.721 | 0.080 / 0.110 | 1.197 / 1.543 |
| Debian arm64, 1 CPU | 1.363 / 1.409 | 0.062 / 0.074 | 1.116 / 1.390 |
| Debian x86-64 (Rosetta), 1 CPU | 2.987 / 3.390 | 0.106 / 0.760 | 3.157 / 3.224 |

64 KiB の編集表は操作列を送ってから最後の文字が疑似端末に届くまでを測り、毎回、画面外を含む全文を検証しました。Linux の 1 CPU 条件では CPU 割り当てと使用時間の上限をどちらも 1 に固定しています。大容量ペーストは最後の文字までの転送時間を含み、途中の描画更新とは別の指標です。日本語は IME が確定した UTF-8 文字列を測っています。

<a id="completion-typeahead"></a>

## 2026-11-24 · Typeahead, project arguments and long lines / 補完中の入力・引数履歴・長い行

Each cell below is previous Tonari / current Tonari / Bash 5.2.37, in median milliseconds. The PTY measures delivery of visible text. The callback waits 100 ms in an external helper. The driver verifies that Tab took effect before the following key. For the IME row it sends committed UTF-8 only after receiving the callback’s readiness marker. For the long line it times a single `@` after the paste is visible and checks all 65,536 payload bytes plus the suffix after Enter. All three current binaries emitted one byte for this edit, compared with 68,048 for their predecessors. [Completion driver](../tools/bench_completion.py) · [Unicode input driver](../tools/bench_editor_input.py) · [Startup and loop driver](../tools/bench.py)

The M1 runs macOS natively and hosts a Debian arm64 VM. Debian x86-64 timings use Rosetta. Callback, long-line and project cases rotated binaries after three warmups and used 21 / 19 / 13 samples on macOS / Debian arm64 / Debian x86-64. The Unicode and filename rows used 17 / 19 / 13. Startup and loop rows used 51 samples per binary. The project fixture has 100,000 history padding records and 10,001 files in the final directory. These PTY measurements exclude the terminal emulator’s painting and IME composition time.

| Workload | macOS arm64 | Debian arm64 | Debian x86-64 (Rosetta) |
| --- | ---: | ---: | ---: |
| Tab + key, ordinary Bash callback | 117.665 / 116.735 / 117.116 | 107.829 / 110.237 / 112.590 | 140.210 / 135.310 / 134.382 |
| Tab + key, terminal-independent callback | 117.669 / 1.294 / 116.993 | 109.774 / 0.483 / 110.499 | 133.555 / 7.430 / 130.726 |
| IME commit after callback starts | 117.362 / 1.197 / 116.976 | 110.684 / 0.273 / 111.432 | 133.821 / 3.164 / 129.715 |
| Append one ASCII character after a 64 KiB paste | 0.456 / 0.022 / 0.597 | 0.613 / 0.065 / 0.620 | 1.098 / 0.389 / 1.415 |
| Single emoji | 0.035 / 0.034 / 0.051 | 0.083 / 0.076 / 0.087 | 1.141 / 1.477 / 1.472 |
| 17 Unicode scalars | 0.060 / 0.058 / 0.135 | 0.097 / 0.089 / 0.137 | 1.074 / 1.112 / 1.324 |
| 257 Unicode scalars | 0.429 / 0.422 / 1.255 | 0.311 / 0.312 / 0.877 | 0.644 / 0.720 / 2.493 |
| Tab with 10,000 filenames | 3.457 / 3.429 / 6.753 | 1.321 / 1.325 / 1.408 | 4.406 / 4.208 / 5.369 |
| Exec to first interactive prompt | 2.730 / 2.678 / 5.422 | 0.339 / 0.336 / 0.700 | 8.738 / 9.348 / 27.838 |
| Startup through exit, `-c :` | 2.328 / 2.251 / 4.697 | 0.197 / 0.203 / 0.411 | 8.754 / 9.170 / 22.354 |
| 1,000 builtin loop iterations | 2.775 / 2.693 / 6.013 | 0.703 / 0.705 / 2.201 | 12.323 / 12.658 / 27.116 |

Current Tonari median / p95, in milliseconds. The Backspace row measures the erase and the immediately following marker after the first edit has appeared. The project rows wait for the actual candidate to appear.

| Workload | macOS arm64 | Debian arm64 | Debian x86-64 (Rosetta) |
| --- | ---: | ---: | ---: |
| IME commit after callback starts | 1.197 / 1.543 | 0.273 / 0.371 | 3.164 / 3.330 |
| Backspace and a marker following the IME commit | 0.108 / 0.143 | 0.236 / 0.272 | 0.251 / 0.275 |
| Append after a 64 KiB paste | 0.022 / 0.029 | 0.065 / 0.073 | 0.389 / 0.484 |
| Abbreviated multi-level path to one of 10,001 files | 3.528 / 3.625 | 1.364 / 1.414 | 3.442 / 5.503 |
| Previous path argument from another command | 1.180 / 1.339 | 0.946 / 0.988 | 3.493 / 4.708 |
| Previous value for the same tool and option | 1.014 / 1.078 | 0.882 / 0.940 | 1.665 / 2.229 |

The 10,000-file Tab medians were 51% of Bash on macOS, 94% on Debian arm64 and 78% on translated x86-64. In a separate run of 31 fresh sessions per binary, the first committed character on translated x86-64 took 0.767 ms (previous 0.648 ms), with the next ten ASCII keys at a pooled median of 0.067 ms (previous 0.067 ms). On native Debian arm64 the first and subsequent medians were 0.067 and 0.059 ms in both builds. The ordinary callback keeps terminal ownership throughout its wait. For an explicitly terminal-independent callback the editor can display edits during that wait. [Completion option and scope](compatibility.md#interactive-tab)

11 月 24 日の配布物は macOS arm64 が 1,251,104 バイト（前回比 +66,496）、Linux arm64 が 1,462,632 バイト（+98,800）、Linux x86-64-v3 が 1,202,032 バイト（+38,304）です。macOS の動的リンクは libSystem のみで、Linux 版は共有ライブラリなしの static PIE です。Linux x86-64 の速度は Rosetta 上の計測です。QEMU 上の Debian x86-64 では 144 件の統合テストを別途実行しました。 [互換性の検証](compatibility.md)

<a id="editor-bulk-input"></a>

## 2026-11-23 · Committed UTF-8 text, paste and history / 日本語入力・貼り付け・履歴・補完

The PTY sends committed UTF-8 in a burst or encloses a paste in `CSI 200~` and `CSI 201~`. The timer starts before the first write to a ready shell and stops when the PTY produces the final marker. The driver drains output while writing large packets. After timing, it accepts the line and compares the entire resulting variable byte for byte. The interval excludes IME composition and terminal-emulator painting. [Benchmark driver](../tools/bench_editor_input.py) · [xterm bracketed paste](https://invisible-island.net/xterm/ctlseqs/ctlseqs.html#h2-Bracketed-Paste-Mode)

Each shell starts with the same 100,000 history commands and 10,000 filename candidates. Before timing Up twice, the driver executes two lines in the active session. The second Up recalls the first of those lines. Ctrl-R searches for the oldest command, with a recent decoy matching all but the final scalar of the query. Tab receives the whole UTF-8 prefix immediately before the Tab key. Timing includes reading each fresh shell's history or directory as needed. The paste sizes exclude the assignment prefix, final four-byte scalar and protocol markers.

Each cell gives previous Tonari / adopted Tonari / Bash 5.2.37 median milliseconds. Three warmups preceded 23 samples per binary on native M1 macOS, 21 in the native Debian arm64 VM and 11 on Debian x86-64 under Rosetta. Shell order rotated after each sample. The translated lane omitted the 1 MiB paste.

| Workload | macOS arm64 | Debian arm64 | Debian x86-64 (translated) |
| --- | ---: | ---: | ---: |
| One emoji | 0.064 / 0.065 / 0.087 | 0.096 / 0.104 / 0.101 | 0.704 / 0.437 / 1.559 |
| 17 Unicode scalars | 0.122 / 0.070 / 0.146 | 0.145 / 0.118 / 0.153 | 0.759 / 0.457 / 1.594 |
| 257 Unicode scalars | 2.152 / 0.465 / 1.338 | 2.318 / 0.328 / 0.945 | 3.221 / 0.675 / 2.823 |
| 16 KiB paste | 2.365 / 2.238 / 17.417 | 2.250 / 1.985 / 20.232 | 3.633 / 2.821 / 21.174 |
| 1 MiB paste | 154.822 / 139.979 / 1144.632 | 162.580 / 136.785 / 1464.821 | — |
| Up twice, 100k history entries | 0.048 / 0.046 / 0.064 | 0.094 / 0.100 / 0.110 | 0.174 / 0.245 / 0.490 |
| Ctrl-R, 100k entries | 0.945 / 0.935 / 0.705 | 0.997 / 0.910 / 1.075 | 4.256 / 4.074 / 3.519 |
| Tab, 10k files | 3.875 / 3.849 / 7.375 | 1.450 / 1.425 / 1.517 | 3.497 / 3.838 / 5.979 |

On macOS, p95 for the 257-scalar commit, 1 MiB paste, Ctrl-R and Tab, in the same binary order, was 2.355 / 0.494 / 1.389 ms, 166.298 / 156.583 / 1196.291 ms, 1.229 / 1.132 / 0.831 ms, 3.998 / 4.078 / 7.565 ms. In a separate empty-history check, all 21 one-write sessions on the M1 produced 258 full redraws in the previous build and one in the adopted build for the 257-scalar commit. For 17 scalars the counts were 18 and one. The assignment prefix is included in these counts.

The cold oldest-entry Ctrl-R exceeded two-thirds of Bash time on all three lanes. Bash loads its history before the first prompt and Tonari reads the journal on demand. Other misses on native arm64 were the single emoji and session recall on both operating systems, and the 17-scalar commit and Tab on Debian. All 1,408 macOS, 1,522 Debian and 1,553 Ubuntu compatibility verdicts matched the previous snapshot. Distribution sizes were 1,184,608 bytes on macOS arm64 (+16), 1,363,832 on Linux arm64 (+4,032) and 1,163,728 on Linux x86-64-v3 (+3,456).

確定済みの日本語を受け取った時点から、編集後の表示が疑似端末に届くまでを計測します。通常入力ではすでに届いた範囲をまとめて処理します。ブラケットペーストでは末尾の改行も文字列に含め、終端を受け取ってから1回で挿入します。終端直後の1バイトが Enter の可能性があるため、端末からの読み取りは最大7バイトに制限します。これにより、同じ書き込みで届いた後続データを外部コマンドが自分で読めます。[実装](../src/editor/input.rs) · [疑似端末テスト](../tests/shell.py)

~~~sh
python3 tools/bench_editor_input.py ./previous ./current /path/to/bash --large --runs 23
~~~

<a id="literal-file-capture"></a>

## 2026-11-23 · File command substitution / ファイルを読むコマンド置換

**Previous Tonari / adopted Tonari / Bash 5.2.37**, median milliseconds. Each sample starts in a fresh shell that has signalled readiness. It assigns the complete file to the same variable the indicated number of times. The timer stops at a second marker before writing the final value to disk. Every sample checks the output bytes and shell status. ASCII input at least two bytes long ends in two newlines. The zero-byte input is genuinely empty.

| Input | Captures | macOS arm64 | Debian x86-64 (translated) | Debian arm64 |
| --- | ---: | ---: | ---: | ---: |
| 0 B | 24 | 13.074 / 0.484 / 0.508 | 30.811 / 7.040 / 6.451 | 3.540 / 0.174 / 0.245 |
| 5 B | 256 | 3.872 / 3.682 / 4.267 | 8.537 / 7.848 / 8.515 | 0.946 / 0.842 / 1.665 |
| 4 KiB | 128 | 2.089 / 1.985 / 3.883 | 8.018 / 7.391 / 9.224 | 0.576 / 0.519 / 3.369 |
| 256 KiB | 16 | 1.007 / 0.913 / 13.211 | 9.159 / 8.364 / 19.610 | 1.371 / 1.254 / 21.972 |
| 4 MiB | 4 | 4.421 / 3.405 / 54.818 | 16.098 / 14.718 / 59.818 | 7.741 / 7.355 / 82.839 |
| 16 MiB | 1 | 5.834 / 5.187 / 64.062 | 16.023 / 13.970 / 63.196 | 7.272 / 6.151 / 81.042 |
| 64 MiB | 1 | 23.421 / 20.381 / 430.420 | 35.779 / 30.878 / 226.443 | 26.910 / 23.155 / 324.253 |

Warm filesystem cache, Apple M1, macOS 27.2.1 and Debian 13 on Linux 6.11.11-linuxkit. The Linux binaries and fixtures ran on the guest filesystem. The previous build was `36a580f`. The binaries ran in rotating order, with three warm-ups per binary followed by 19 samples (nine for 64 MiB). The timer includes the gate, script loop and marker. Close timings for short commands on translated x86-64 also include scheduler variation.

The two-thirds-of-Bash target was missed at 0 and 5 B on macOS, at 0 B on Debian arm64, and at 0 B, 5 B and 4 KiB on translated x86-64. In a longer 21-sample check on translated x86-64, 2,048 five-byte captures took 16.781 / 14.992 / 19.904 ms. For 1,024 four-KiB captures the times were 12.873 / 11.574 / 25.326 ms. The previous-snapshot correctness comparison kept all 1,408 macOS, 1,522 Debian and 1,553 Ubuntu statuses.

5 バイトと 16 MiB のファイルで、開いた FD に対する `fstat` は2回から1回、`lseek` は1回から0回になりました。空ファイルでは通常のストレージかを追加確認してから読みます。サイズ0を返す仮想ファイルでは実際の EOF まで読みます。初期確保の上限は 64 MiB で、それ以上の入力も最後まで取り込みます。配布バイナリのサイズは macOS arm64 が 1,184,592 バイト（+96）、Linux x86-64-v3 が 1,160,240 バイト（+2,400）、Linux arm64 が 1,359,752 バイト（+1,816）でした。実機 x86-64 と WSL2 は未計測です。[開発知見](engineering-notes.md#literal-file-capture)

```sh
python3 tools/bench_file_capture.py ./previous ./tonari /path/to/bash --runs 19
python3 tools/bench_file_capture.py ./previous ./tonari /path/to/bash --case 67108864 1 --runs 9
```

<a id="external-stream-controls"></a>

## 2026-11-23 · External redirections and pipes after the capture change / 通常のリダイレクトとパイプ

**Previous Tonari (`36a580f`) / current Tonari (`e7cd570`) / Bash 5.2.37**, median milliseconds from shell launch to exit. Each shell read the same script and each output file was compared byte for byte. The redirect runs `/bin/cat <input >out`. The pipeline adds two more `/bin/cat` stages. The kernel supplied the default pipe capacity throughout. The binaries ran in rotating order with two warm-ups and 31 measured samples per configuration on the M1. The Linux executables and data ran on the Debian 13 guest filesystem.

| Input and operation | macOS arm64 | Debian arm64 | Debian x86-64 under Rosetta |
| --- | ---: | ---: | ---: |
| 64 B, redirect | 6.023 / 6.107 / 9.562 | 0.593 / 0.562 / 0.978 | 26.769 / 26.936 / 42.030 |
| 64 B, pipeline | 6.818 / 6.905 / 9.682 | 0.744 / 0.703 / 1.147 | 31.296 / 31.240 / 45.652 |
| 16 MiB, redirect | 14.896 / 15.039 / 18.328 | 3.789 / 3.772 / 3.978 | 32.067 / 31.927 / 47.155 |
| 16 MiB, pipeline | 15.477 / 15.050 / 18.864 | 11.818 / 11.210 / 11.831 | 47.720 / 47.709 / 62.950 |

In a separate control, one native arm64 Python parent launched both release binaries inside the same Linux VM. The median elapsed time over 81 alternating warm samples for `--noprofile --norc -c ':'` through exit was 0.355 ms on arm64 and 8.543 ms under Rosetta. A pipe handshake in a ready shell (send newline to `read`, receive the marker after `:`) took 0.048 and 2.808 ms. Adding 256 five-byte captures inside the handshake gave 0.853 and 7.817 ms. The ready-shell measurements exclude process launch and exit. Inspection of `/proc/PID/maps` from the native parent found `/run/rosetta/rosetta` in the x86-64 Tonari process. These figures characterize the M1 VM and its translator. Native Intel and AMD hardware remains unmeasured.

外部コマンドはシェルが接続した FD を直接読み書きします。今回の計測でも、ファイルをシェル変数に取り込む最適化による一貫した差は確認できませんでした。小さいパイプでは接続と起動の時間が効きます。Linux で大きなストリームを流す場合は、別の試作でパイプ容量を広げる効果が出ています。[計測スクリプト](../tools/bench_streams.py) · [パイプ容量の比較](#linux-pipe-capacity)

```sh
python3 tools/bench_streams.py ./previous ./current /path/to/bash --case redirect --case pipe --sizes 64 16777216 --runs 31
```

<a id="macos-pipe-capacity"></a>

## 2026-11-23 · Native macOS pipe capacity / macOS のパイプ自動拡張

Apple M1, macOS 27.2.1, Darwin 27.2.0, all three executables native arm64. The release at `9d879ac` lets XNU size each pipe. An isolated build used the same distribution profile and primed each new pipeline connection before starting the children. It temporarily enabled nonblocking writes, wrote up to 16 KiB of zeros, restored blocking mode and drained exactly the bytes written. A downstream child running after an empty producer observed `fstat(0).st_blksize` of 16 KiB in the release and 64 KiB in the trial. A separate nonblocking 128 KiB write to a fresh empty pipe accepted 64 KiB with the reader idle. Both Tonari binaries occupied 1,184,592 bytes.

Median milliseconds from shell launch to exit, warm cache, no startup files. Three warm-ups preceded the measured samples for each binary. The launcher shuffled all six execution orders in blocks. Both external `dd` processes used a 64-byte block for 64 B and 64 KiB blocks for the larger transfers. The test verified the byte count reported by the receiving `dd`, all bytes of the three-stage file output and the one-byte loops, and the exit statuses of the early-close pipeline (141 and 0).

| Workload | Samples per binary | Tonari, automatic | Tonari, pre-expanded | GNU Bash 5.2.37 |
| --- | ---: | ---: | ---: | ---: |
| 32 one-byte external pipelines in one shell | 25 | 51.207 | 53.320 | 83.388 |
| 64 B, two external `dd` processes | 49 | 5.741 | 5.763 | 9.296 |
| 4 MiB, two `dd` processes | 31 | 6.649 | 6.854 | 10.180 |
| 256 MiB, two `dd` processes | 25 | 54.393 | 53.408 | 58.222 |
| 16 MiB file through three `cat` processes | 31 | 13.628 | 13.466 | 16.877 |
| `yes` piped to `head -n 1` | 31 | 5.370 | 5.521 | 9.283 |

A second workload with `wc -c` as the consumer took 45.945 / 46.182 / 49.442 ms for 256 MiB in the same column order. In that session the repeated one-byte pipelines took 55.866 / 57.655 / 89.492 ms. The trial slowed down this short-command workload in both sessions. The automatic release missed the two-thirds-of-Bash target on the 256 MiB transfer and the three-stage file copy.

Mac では OS の自動拡張を採用。子プロセスの起動前に毎回 64 KiB まで拡張すると、短いパイプ32回が両方の計測で約3〜4%遅くなりました。256 MiB 転送は受け手が `dd` のときに約1 ms 短縮し、`wc -c` のときは差が 0.3 ms 未満でした。[Apple XNU の書き込み時の拡張処理](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/sys_pipe.c#L948-L971)

<a id="balanced-linux-pipes"></a>

## 2026-11-23 · Choosing a Linux pipeline capacity / Linux のパイプ容量の選定

Each timing cell gives **kernel default (64 KiB) / 128 KiB / 256 KiB** median milliseconds from shell launch to exit. All three used Tonari `e7cd570` with the same distribution build profile. The two candidates queried each new pipeline's capacity and requested an increase for capacities from 64 KiB up to the target. A downstream process verified all three capacities. This kernel rounded a 96 KiB request to 128 KiB and a 192 KiB request to 256 KiB. Single-stage file redirections use a separate execution path.

| Workload | Debian arm64, 8 CPUs available | Debian arm64, pinned to 1 CPU | Debian x86-64 under Rosetta |
| --- | ---: | ---: | ---: |
| 64 B, two external `dd` processes | 0.672 / 0.662 / 0.661 | 2.975 / 2.983 / 2.975 | 30.847 / 30.783 / 30.891 |
| 256 KiB, two `dd` processes | 0.764 / 0.732 / 0.634 | 2.999 / 2.990 / 3.028 | 30.052 / 29.888 / 29.701 |
| 4 MiB, two `dd` processes | 3.084 / 1.600 / 1.470 | 3.672 / 3.895 / 3.812 | 31.352 / 31.171 / 30.771 |
| 256 MiB, two `dd` processes | 121.520 / 51.726 / 43.699 | 45.100 / 43.204 / 41.856 | 73.810 / 72.818 / 71.778 |
| 16 MiB file through three `cat` processes | 12.692 / 9.209 / 7.404 | 11.652 / 11.059 / 10.626 | 44.585 / 40.343 / 38.851 |
| `yes` piped to `head -c 64` | 0.640 / 0.645 / 0.632 | 2.926 / 2.963 / 2.986 | 32.697 / 32.242 / 32.668 |
| 32 one-byte external pipelines in one shell | 10.975 / 10.857 / 11.050 | 10.909 / 10.737 / 10.719 | 479.772 / 478.165 / 478.405 |

The M1 ran a Debian 13 VM with Linux 6.11.11-linuxkit, 4 KiB pages and warm caches. Each workload cycled through all six execution orders in shuffled blocks. After three warm-ups, the seven rows used 61, 31, 25, 17, 21, 41 and 19 samples per binary per session (13 for the last row under Rosetta). Each arm64 column pools two sessions. The translated column has one. The one-CPU restriction applied to the launcher, shell and both ends of each pipe. The 64 B transfer used one 64-byte block. The larger `dd` transfers used 64 KiB blocks from `/dev/zero` to `/dev/null` with `pipefail`. The three-stage test verified every file byte. The early-close test verified the 64 output bytes and stage statuses 141 and 0.

128 KiB は、8 CPU を使える arm64 で 256 MiB 転送の短縮分の約 90% を得つつ、256 KiB 案の半分の容量で済みました。32本の短いパイプでは差が小さく、同じ条件の p95 は 12.643 / 13.014 / 12.387 ms でした。1 CPU での 4 MiB 転送は 128 KiB の方が中央値で 0.223 ms 長くなりました。Linux の主対象であるネイティブ x86-64 と WSL2 は未計測です。[採用した実装](../src/execute.rs) · [バイト単位の検証](../tools/bench_streams.py)

A separate session added Debian Bash 5.2.37 to the rotation. Each cell gives **128 KiB Tonari / Bash** median milliseconds. Bold cells took more than two-thirds of Bash time. Each case ran 27 times per binary, or 61 for the translated 256 MiB transfer.

| Transfer | arm64, 8 CPUs available | arm64, pinned to 1 CPU | x86-64 under Rosetta |
| --- | ---: | ---: | ---: |
| 64 B | **0.627 / 0.928** | **2.010 / 2.998** | 26.648 / 41.250 |
| 4 MiB | 1.426 / 3.377 | **3.999 / 4.756** | **28.248 / 41.900** |
| 256 MiB | 43.794 / 108.020 | **42.035 / 44.969** | **68.568 / 83.730** |

Under translation the 128 KiB build's 256 MiB p95 changed from 176.685 ms in the first 17 samples to 72.851 ms in the separate 61-sample run. The kernel-default build's p95 went from 75.577 to 154.967 ms across those sessions. The tail timings varied across sessions for both builds.

On arm64, a separate test ran as a private UID and held empty pipes near the kernel's per-user soft limit. Both trial binaries completed a pipeline with the original 64 KiB when an increase was denied. After crossing the limit, the child observed the kernel's reduced 8 KiB capacity and the test still transferred all bytes. [Linux pipe capacity accounting](https://man7.org/linux/man-pages/man7/pipe.7.html)

<a id="linux-pipe-capacity"></a>

## 2026-11-23 · Linux pipeline capacity / Linux のパイプ容量

Tonari at `36a580f` and a distribution build from the same source were run on an M1 in a Debian 13 VM with Linux 6.11.11-linuxkit and 4 KiB pages. The trial added one `fcntl(reader, F_SETPIPE_SZ, 256 * 1024)` immediately after Tonari created each pipeline connection. A child queried its stdin with `F_GETPIPE_SZ` and observed 65,536 bytes in the release and in Bash 5.2.37, and 262,144 in the trial. The x86-64 binaries and external tools ran under translation on the same arm64 kernel.

Each cell gives **release / trial / Bash** median milliseconds from shell launch through exit. Executables ran in rotating order with three warm-ups for the two-stage workloads. The byte-checked three-stage workload used two warm-ups. Each architecture ran separately.

| Workload | Samples per binary | arm64, 8 CPUs available | arm64, pinned to 1 CPU | x86-64 translated, 8 CPUs available |
| --- | ---: | ---: | ---: | ---: |
| `dd \| dd`, 64 B | 61 | 0.849 / 0.815 / 1.260 | 2.995 / 2.993 / 3.991 | 31.884 / 31.855 / 46.475 |
| `dd \| dd`, 4 MiB | 25 | 2.802 / 2.224 / 3.770 | 3.986 / 3.995 / 4.975 | 32.250 / 32.211 / 46.828 |
| `dd \| dd`, 256 MiB | 13 | 116.865 / 51.826 / 131.376 | 47.793 / 44.519 / 49.932 | 75.395 / 75.162 / 91.826 |
| `yes \| head -c 64` | 41 | 0.725 / 0.718 / 1.188 | 2.893 / 2.988 / 3.983 | 33.641 / 34.007 / 51.398 |
| 32 one-byte external pipelines in one shell | 23 | 12.742 / 13.353 / 15.806 | 11.608 / 11.818 / 18.651 | 533.204 / 547.302 / 591.060 |
| Three `cat` stages, 16 MiB file to file | 13 | 12.322 / 5.667 / 12.064 | — | 50.283 / 42.001 / 62.272 |

The 256 MiB command used `set -o pipefail` and two external `dd` processes. The early-close case checked the 64 output bytes and both stage statuses (141 and 0). The three-stage case checked every output byte after timing. The one-byte case ran `/usr/bin/printf x | /bin/cat` 32 times and checked the resulting 32 bytes. The native arm64 256 MiB samples had wide tails with eight CPUs available (release/trial p95 about 217/190 ms). A second run on the same VM gave release/trial medians of 124.827/45.514 ms for 256 MiB, 13.403/6.827 ms for the 16 MiB file, and 10.373/10.520 ms for 32 one-byte pipes. CPU affinity and host scheduling matter when interpreting these numbers.

```sh
set -o pipefail
/bin/dd if=/dev/zero bs=65536 count=4096 status=none | /bin/dd of=/dev/null bs=65536 status=none
python3 tools/bench_streams.py ./base ./trial /bin/bash --case pipe --sizes 64 4096 262144 4194304 16777216 --runs 13
```

256 KiB は Debian arm64 の連続転送で効果が大きく、16 MiB のファイルを3段の `cat` で渡すケースでも短縮しました。1 CPU に固定すると 256 MiB 転送での差は約 3 ms でした。短いパイプを32回起動するケースでは、どの条件でも試作版の中央値が少し長くなりました。実機 x86-64 と WSL2 は未計測です。[設計上の判断](engineering-notes.md#pipeline-capacity-and-input)

<a id="profile-startup"></a>

## 2026-11-23 · Startup with Bash profiles / 設定を含むシェルの起動

Each cell lists previous Tonari (`8ec0b7d`), current Tonari and GNU Bash 5.2.37, in that order. Each pair is median/p95 milliseconds. The reference executables ran in rotating order on the same M1 with warm filesystem caches. Linux ran in a Debian VM. The amd64 userspace used translation. PTY measurements start immediately before exec and end when the launcher reads the prompt. For the three rc cases, the last line sets the marker after loading the configuration.

| Workload | macOS arm64 | Debian x86-64 (translated) | Debian arm64 |
| --- | ---: | ---: | ---: |
| Fresh shell through exit, `-c ':'` | 2.677/3.165 · 2.615/3.217 · 5.505/6.260 | 9.504/10.066 · 9.204/9.828 · 24.057/25.246 | 0.223/0.408 · 0.217/0.350 · 0.475/0.860 |
| Exec to first prompt, no rc | 3.129/3.528 · 3.078/3.687 · 6.163/6.859 | 9.374/10.093 · 9.223/9.935 · 29.406/30.732 | 0.285/0.385 · 0.284/0.387 · 0.642/0.832 |
| Aliases, PATH and a lazy nvm function | 3.394/3.808 · 3.363/3.938 · 6.406/7.090 | 27.550/28.584 · 27.927/29.416 · 44.643/46.566 | 0.554/0.869 · 0.581/0.785 · 1.102/1.456 |
| Apple Git completion in the rc | 14.468/19.434 · 6.364/8.008 · 11.030/15.638 | 54.547/56.020 · 39.304/40.849 · 57.810/59.153 | 10.482/10.835 · 2.718/3.010 · 4.499/4.903 |
| One 760-line function in the rc | 108.282/109.464 · 3.542/4.088 · 7.233/7.815 | 237.314/240.306 · 21.809/22.584 · 42.389/43.400 | 106.080/109.749 · 0.803/0.964 · 2.253/2.696 |
| System and user login profiles | 4.878/5.331 · 4.723/5.422 · 8.999/9.744 | 74.219/77.098 · 74.728/75.802 · 94.412/96.891 | 1.590/1.952 · 1.582/1.955 · 2.410/2.748 |

Mac の軽量 rc は前版とほぼ同じで、Git 補完を読む場合は中央値が56%短縮しました。変換実行の Debian x86-64 では Git 補完が Bash の68%、ログインが79%で、2/3 の目標を超えています。前版と比べると、この環境の軽量 rc は0.377 ms、ログインは0.509 ms遅くなりました。互換性監査の判定は macOS の1,408項目、Debian の1,522項目、Ubuntu の1,553項目すべてで前版と一致しました。

設定なしは各201回、rc の3条件は各41回、ログインは各31回の測定で、それぞれ最初の5回を除きました。軽量な rc は2,052バイトの設定を一時ホームにコピーし、`ll` と `nvm` の定義を確認しました。Git の rc は Apple Command Line Tools の `git-completion.bash`（94,826バイト）を読み込み、`__git_complete` の定義を確認しました。大きな関数の rc は760行の組み込みコマンドを含む定義を読み、関数の先頭で return します。ログインでは実際の `/etc/profile` と、Debian では配布版のスケルトン設定を使いました。[プロンプトの計測](../tools/bench_login.py) · [設定なしの計測](../tools/bench.py)

A separate link-format trial used identical interpreter sources, equal-length executable paths and 241 warm samples per binary on macOS arm64. With the existing dyld encoding, `-c ':'` and exec to the no-rc prompt took 2.516 and 2.956 ms. Forcing `-Wl,-fixup_chains` gave 2.656 and 3.054 ms. Both binaries targeted macOS 11.0. In a separate 301-run control, a local minimal C executable took 1.805 ms, Tonari's version command took 2.558 ms and `-c ':'` took 2.556 ms from spawn to exit, with stdout redirected to the null device. [Link-format investigation](engineering-notes.md)

The distribution binaries are 1,184,496 bytes on macOS arm64, 1,157,840 bytes on Linux x86-64-v3 and 1,357,936 bytes on Linux arm64. The Mac binary links directly to libSystem. Both Linux binaries passed the static PIE check and executed in an otherwise empty root filesystem.

```sh
printf '%s\n' '. /Library/Developer/CommandLineTools/usr/share/git-core/git-completion.bash' \
  'declare -F __git_complete >/dev/null || exit 1' > git-profile.bash
python3 tools/bench_login.py /path/to/tonari --previous /path/to/previous \
  --bash /path/to/bash --rcfile git-profile.bash --runs 41
```

<a id="escaped-history"></a>

## 2026-11-23 · History queries containing backslashes / バックスラッシュを含む履歴検索

One million history entries, one matching command at the beginning of the journal. A fresh PTY received `foo\ bar` for Ctrl-R or the command prefix for autosuggestion. Each cell gives median / p95 milliseconds from input to the verified PTY output. The table compares the `dc96c84` distribution with the updated build. Each workload ran three warmups and 21 measured sessions per executable, with warm filesystem caches. Debian x86-64 uses translated userspace on the Apple M1. [Benchmark driver](../tools/bench_history.py)

| Workload | macOS arm64 previous → current | Debian x86-64 previous → current | Debian arm64 previous → current |
| --- | ---: | ---: | ---: |
| Escaped prefix visible | 0.054/0.073 → 0.052/0.071 | 0.559/0.702 → 0.584/0.803 | 1.078/2.337 → 1.048/1.660 |
| Escaped prefix to visible suggestion | 110.822/119.850 → 6.289/7.237 | 95.495/105.934 → 8.178/9.158 | 62.733/67.004 → 5.962/7.281 |
| Escaped Ctrl-R to oldest match | 144.470/154.036 → 6.496/7.771 | 132.426/141.818 → 8.717/9.881 | 86.506/90.499 → 6.083/7.339 |
| Plain Ctrl-R to oldest match | 6.423/7.716 → 6.587/8.125 | 8.576/9.493 → 8.736/9.515 | 6.343/7.271 → 6.423/7.503 |
| Plain Ctrl-R to newest match | 0.246/0.322 → 0.249/0.321 | 2.062/2.196 → 2.239/2.597 | 0.185/0.231 → 0.189/0.223 |

入力文字の表示と、その後の履歴候補の表示を別々に確認しました。改善幅が大きいのは、最近の履歴に一致がなく、古いコマンドのエスケープを検索する場合です。通常の検索は旧版に近く、変換実行の Debian x86-64 では直近の検索が中央値で 0.177 ms 遅くなりました。配布サイズは macOS arm64 が 1,184,496 バイト、Linux x86-64 が 1,157,360 バイト（+800）、Linux arm64 が 1,357,360 バイト（+336）です。

```sh
python3 tools/bench_history.py /path/to/previous /path/to/current --escaped --entries 1000000 --runs 21
```

A separate PTY trial sent Ctrl-R, `foo\ bar` and Enter in one write after the first prompt. The oldest of one million commands was `printf 'found:%s\n' foo\ bar`. The timer stopped when the PTY received the output line `found:foo bar`. Each fresh shell used its native history format. Bash 5.2.37 had `HISTSIZE=1000001` and loaded its history before the measured interval. Each shell ran three warmups and 21 measured sessions in rotating order. The release comparison found the same named compatibility outcomes as `dc96c84` for all 1,408 macOS, 1,522 Debian and 1,553 Ubuntu observations. [Shared Ctrl-R regression](../tests/shell.py)

| Ctrl-R and Enter to command output, median / p95 ms | Previous Tonari | Tonari | Bash |
| --- | ---: | ---: | ---: |
| macOS arm64 | 91.250/93.475 | 3.858/4.476 | 22.859/24.576 |
| Debian x86-64 (translated) | 140.618/143.755 | 17.153/18.466 | 49.773/53.061 |
| Debian arm64 | 84.335/85.569 | 7.342/9.076 | 49.639/53.582 |

こちらは起動済みシェルに検索語と Enter をまとめて送り、選択したコマンドの出力まで測った値です。上の表で測った候補表示とは操作の終点も、履歴の最古のコマンドも異なります。

<a id="nocaseglob"></a>

## 2026-11-23 · Pathname filters and case-insensitive globs / ファイル名の除外と大小文字の照合

Previous Tonari / current Tonari / reference Bash, median milliseconds in a running shell. Measurements alternate executables after warmup. Each script checks the result count, stderr and exit status. The previous release comes from `ed056ca`. The Bash reference is 5.2.37. The Debian arm64 VM runs on the M1. Debian x86-64 is translated userspace on that machine. All Linux timings use the guest filesystem. The Mac uses `en_US.UTF-8` and Linux uses `C.UTF-8`.

| Workload | macOS arm64 | Debian arm64 | Debian x86-64 (translated) |
| --- | ---: | ---: | ---: |
| 4,096 files, one expansion | 6.940 / 6.969 / 17.892 | 1.718 / 1.728 / 3.879 | 10.244 / 10.550 / 11.430 |
| 4,096 files, eight expansions | 21.329 / 21.474 / 133.378 | 8.218 / 8.195 / 29.055 | 21.030 / 21.738 / 41.164 |
| 4,096 files, eight expansions with GLOBIGNORE | 25.150 / 23.284 / 123.046 | 9.417 / 8.435 / 33.357 | 24.758 / 23.020 / 45.591 |
| 4,096 files, eight case-insensitive expansions | — / 20.882 / 132.556 | — / 8.645 / 31.030 | — / 23.753 / 44.670 |
| 100,000 files, one expansion | 231.836 / 233.632 / 590.653 | 43.094 / 43.355 / 115.585 | 94.546 / 95.327 / 130.466 |
| 100,000 files, one expansion with GLOBIGNORE | 199.181 / 190.166 / 490.969 | 42.380 / 38.051 / 117.358 | 93.268 / 82.088 / 134.973 |
| 100,000 files, one case-insensitive expansion | — / 233.796 / 595.698 | — / 43.429 / 119.248 | — / 115.922 / 157.150 |

4,096件は21回、10万件は9回の中央値です。10万件は `large/` 配下に `a-`、`B-`、`雪-`、`🌱-` で始まる番号付きの `.txt` を同数作りました。`GLOBIGNORE=large/B-*.txt` の結果は75,000件、通常の展開と `shopt -s nocaseglob` を使った `large/*.TXT` は100,000件です。大小文字を無視する設定に未対応だった旧版は、その行では計測対象から外しています。[再現用の4,096件ベンチマーク](../tools/bench_scripts.py)

The feature harness re-timed 15 matching witnesses per reference platform, including all five extended glob operators and `GLOBIGNORE`. It interleaved 15 measured samples per shell after two warmups. For the one-file `nocaseglob` witness, starting after shell readiness, Tonari / Bash took 2.675 / 4.307 ms on the Mac, 0.385 / 0.508 ms on Debian arm64, and 1.465 / 1.777 ms on Ubuntu arm64. The witness also launches `touch`. Compared with the earlier published snapshot, four short witnesses moved above the two-thirds time target. These were Debian’s already-started `failglob`, the Mac’s already-started `?(...)` and `GLOBIGNORE`, and the Mac’s whole-run `failglob`. Each still completed faster than Bash. The TSV includes absolute times for both snapshots. [Per-feature medians and p95](compatibility/pathname-timings.tsv)

10万件を除外条件なしで展開する中央値は、3環境とも前版の約1%以内でした。除外条件を使うと3環境とも短縮しました。大小文字を無視する10万件の展開は macOS と Debian arm64 で Bash の半分以下、変換実行の Debian x86-64 では Bash の約74%で、2/3 の目標を上回っています。

The shipped executable sizes in bytes are macOS arm64 1,184,496, Debian arm64 1,357,024, Debian x86-64-v3 1,156,560. [Compatibility witnesses](compatibility.md) · [Matching algorithm](engineering-notes.md)

<a id="release-footprint"></a>

## 2026-11-23 · Stripped executable size and sourced functions / 配布サイズと関数定義の読み込み

The distribution builds already stripped symbols. Rebuilding the Rust standard library without in-process backtrace symbolization released space for faster arm64 code. Compare the trial sizes at equal optimization levels, then the two candidate profiles on the same source. Sizes cover the executable alone. The reference is GNU Bash 5.2.37 on the Mac and the distribution package on Debian. [Build settings](../tools/build-release.sh) · [Link-map analysis](engineering-notes.md)

| Target / 対象 | Previous Tonari (`9a095b8`) | Trace-only change at `-Os` | Full changes at `-Os` | Full changes at `-O2` | Shipped (bytes) | Bash (bytes) |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| macOS arm64 | 1,103,088 | 986,768 | 986,720 | 1,184,480 | **1,184,480** | 1,208,904 |
| Debian x86-64-v3 | 1,297,424 | 1,158,736 | 1,153,872 | 1,553,424 | **1,153,872** | 1,298,416 |
| Debian arm64 | 1,218,640 | 1,089,160 | 1,085,232 | 1,353,392 | **1,353,392** | 1,412,096 |

全配布版で strip を確認しました。旧 x86-64 版の機械語 1,148,345 バイトのうち musl 由来は 95,770 バイトでした。Rust のバックトレース・DWARF 解析関連のシンボルには約 102 KB ありました。後者は LTO 後の関数名に基づく概算です。配布版の機械語は x86-64 で 1,017,404 バイト、macOS で 1,018,792 バイトです。Debian の Bash の機械語は 819,477 バイトで、libc と libtinfo は共有ライブラリから読み込みます。

Both Linux releases executed a builtin pipeline through each entry point in a chroot containing only the staged distribution. ELF inspection confirmed static PIE with no interpreter or shared library requirements. The Mac executable passed signature verification and directly links only to libSystem. The release SHA-256 fingerprints are `77291dd9800aaad38f45a46080855990aae42249bd53b2e406c3f8c900409c30` (Mac), `2014c336f28b0bc4cbb011fa92be904f5d6465a44c356ae2d018defa923af74d` (x86-64), and `f5aced640afff70fea714499b8e151d9f9907350ca0633c569c95a7aa8d977c1` (Linux arm64).

Each cell gives **`-Os` / `-O2` / Bash** in milliseconds. Each executable ran 31 times in rotating order after four warmups on an M1. Debian arm64 ran in a native-arm64 VM. Debian amd64 used translation. All Linux executables were on the guest filesystem. The first prompt used a controlling PTY without startup files. Script timings start after the readiness handshake and check stdout, stderr and exit status. The Mac glob used `en_US.UTF-8` and Linux used `C.UTF-8`.

| Workload / 操作 | macOS arm64 | Debian arm64 | Debian x86-64 (translated) |
| --- | ---: | ---: | ---: |
| Start and exit | 4.173 / 4.026 / 7.687 | 0.294 / 0.299 / 0.716 | 11.597 / 13.585 / 32.959 |
| Exec to first prompt | 3.249 / 3.224 / 6.711 | 0.302 / 0.304 / 0.828 | 7.548 / 8.645 / 32.695 |
| Source 2,000 distinct definitions | 3.254 / 2.971 / 3.845 | 3.022 / 3.036 / 4.013 | 12.723 / 13.552 / 10.226 |
| Source 2,000 redefinitions | 2.744 / 2.568 / 3.360 | 2.413 / 2.348 / 2.792 | 10.907 / 12.122 / 8.851 |
| Call a function 4,000 times | 8.858 / 7.877 / 17.843 | 7.723 / 7.555 / 26.044 | 23.453 / 24.035 / 35.074 |
| Arithmetic loop | 7.418 / 5.672 / 15.361 | 5.610 / 4.439 / 23.489 | 15.892 / 15.540 / 30.134 |
| Glob 4,096 UTF-8 filenames | 7.188 / 7.024 / 17.440 | 1.800 / 1.705 / 3.814 | 10.331 / 12.224 / 10.539 |
| Echo command substitutions | 0.659 / 0.617 / 55.430 | 0.229 / 0.219 / 15.176 | 9.430 / 10.664 / 151.313 |
| 16 external commands | 21.508 / 21.134 / 35.268 | 3.554 / 3.560 / 4.894 | 162.503 / 165.127 / 173.851 |

At equal `-Os` settings, eliminating lookahead on complete source lines reduced the 2,000 distinct definitions from 7.506 to 3.036 ms on the Mac, 6.816 to 3.019 ms on Debian arm64 and 21.410 to 13.293 ms under amd64 translation. The original binaries took 8.077, 7.262 and 19.525 ms respectively in that series. On both arm64 targets the selected profile beats Bash on this case while still exceeding two-thirds of Bash time. Under translation it takes longer than Bash. Native x86-64 timings remain open.

| Interactive workload (median / p95 ms) | macOS `-Os` | macOS `-O2` | Debian x86-64 `-Os` | Debian x86-64 `-O2` |
| --- | ---: | ---: | ---: | ---: |
| Typed key, recent prefix | 0.015 / 0.028 | 0.014 / 0.025 | 0.069 / 0.106 | 0.069 / 0.358 |
| Oldest Ctrl-R match, 1M entries | 7.404 / 8.751 | 6.974 / 9.602 | 9.986 / 10.649 | 11.288 / 12.774 |
| File completion, 100k files | 40.147 / 49.304 | 40.763 / 50.709 | 17.467 / 28.860 | 17.206 / 24.345 |
| PATH completion, 100k commands | 41.001 / 57.704 | 40.776 / 50.892 | 18.255 / 22.137 | 17.981 / 19.753 |

The first 21-run Mac comparison gave file-completion p95 of 49 / 155 ms. Reversing binary order and taking 61 samples gave the values above. The Debian arm64 61-run repeat gave file-completion median / p95 of 16.272 / 20.747 ms at `-Os` and 15.863 / 23.515 ms at `-O2`. Oldest Ctrl-R search used 17 sessions per Mac build and 13 on each Linux platform. Translated x86-64 completion used 15 sessions per build. [History harness](../tools/bench_history.py) · [Completion harness](../tools/bench_completion.py)

arm64 はスクリプトが速くなる `-O2` を採用しました。入力や10万件の補完では、中央値はほぼ同じでした。x86-64 の変換実行では `-Os` の方が起動・履歴検索・ファイル名展開で速いため、こちらを採用しました。サイズの上限は設けず、キー入力・補完の遅延と実行速度を優先しています。

<a id="release-latency"></a>

## 2026-11-23 · Distribution binaries and interactive latency / 配布バイナリと入力応答

| Target / 対象 | Previous Tonari (bytes) | Tonari (bytes) | Reference Bash (bytes) | Tonari SHA-256 |
| --- | ---: | ---: | ---: | --- |
| macOS arm64 | 1,202,848 | 1,103,088 | 1,208,904 | `73892b708dc1da885a258b938bde9e85d17661dc1527c89855ffcea8e1798193` |
| Debian x86-64-v3 | 1,420,928 | 1,297,424 | 1,298,416 | `e14a5dec6002a5aa0a049381794b1b019cf66149163c539afaf1bd7aa2679509` |
| Debian arm64 | 1,369,056 | 1,218,640 | 1,412,096 | `4d732a9e9a064c4273440441a8b04fbe582a2f1f4c5870051ba371b9f1e76550` |

On x86-64, switching from the former glibc binary to the first static musl release grew the file by 141,744 bytes. Its `.text` grew by 123,502 bytes and `.rodata` by 29,464, while `.eh_frame` grew by 212. The static executable contains runtime code and data that would otherwise be provided partly by shared libraries. These section deltas measure the complete Rust target change. Bash sizes in the table exclude shared libraries. The final standalone x86-64 executable is 18,240 bytes larger than the former Tonari binary which required glibc. For the new release, rebuilding the Rust standard library and changing compiler settings reduced unwind metadata enough to spend more bytes on faster interpreter code. The final x86-64 `.eh_frame` and `.eh_frame_hdr` total 2,476 bytes, down from 163,124. Its `.text` is 1,148,345 bytes, up from 1,100,867. The x86-64 disassembly includes AVX2 byte comparisons and BMI2 shifts. On macOS, Mach-O `__text` fell from 1,006,052 to 945,256 bytes and the arm64 disassembly contains NEON vector operations. The smaller `-Oz` trial was 1,173,296 bytes. In an interleaved translated Linux run, arithmetic took 26.99 ms with that profile and 15.65 ms with the selected profile, and functions took 34.67 and 23.73 ms respectively. On arm64, full standard-library sorting with `-Os` fit both targets. macOS `-O2` improved arithmetic in the trial but produced 1,317,328 bytes. [Release profile](../tools/build-release.sh)

x86-64 の旧 glibc 版から初回の静的版への増加は、主に機械語の 123,502 バイトと読み取り専用データの 29,464 バイトでした。今回の配布版では標準ライブラリも同じ設定でビルドし、x86-64 のフレームポインタと最適化設定を比較しました。速度を優先した設定でも、実行ファイルは Debian の Bash より 992 バイト小さくなりました。x86-64 のアンワインド情報は合計 163,124 バイトから 2,476 バイトに減り、逆アセンブルでも AVX2 と BMI2 の命令を確認しました。macOS は署名・arm64・libSystem への直接リンク、Linux は ELF の機種・PIE・動的ローダーと共有ライブラリ依存がゼロであることを検査します。両方の Linux バイナリで空のルートから二つの起動名を使い、計算結果をパイプで受け取れました。

On Debian arm64, the first allocator trial retained 35,484 KiB of RSS after a 16 MiB variable was unset. The final build uses the reusable Rust heap for allocations below 256 KiB and the statically linked musl allocator for larger blocks. This lets the OS reclaim the large buffers on free. The median RSS of seven sessions is shown below. The 10,000 glob results were held as positional parameters, then cleared before creating the variable. [RSS checkpoints](../tools/bench_heap.py)

| RSS (KiB) | Ready | 10k glob matches | Cleared | 16 MiB variable | Unset |
| --- | ---: | ---: | ---: | ---: | ---: |
| Previous Tonari | 1,172 | 2,200 | 1,664 | 18,024 | 1,636 |
| Rust heap for every size (trial) | 1,240 | 2,644 | 2,648 | 35,484 | 35,484 |
| Tonari | 1,228 | 2,636 | 2,640 | 19,028 | 2,640 |
| Bash | 2,952 | 4,924 | 4,924 | 21,312 | 4,924 |

最終版は16 MiBの変数を解放すると、作成前の 2,640 KiB まで常駐メモリが戻りました。1万件のファイル名展開後に再利用用として保持するメモリは前の配布版より約1 MiB多く、同じ処理後の Bash より約2.2 MiB少なくなっています。大きな割り当てに使う musl は実行ファイルに含まれます。x86-64 の Debian でも同じ手順を5回実行し、変換実行下の `unset` 後の RSS は試作の 38,636 KiB から 5,800 KiB に低下しました。

The M1 ran macOS 27.2.1 and an arm64 Linux VM. The Debian x86-64 timings use translated amd64 userspace on this machine. The separate QEMU system guest checks real x86-64 Linux process and terminal semantics. The results below give medians in milliseconds. The detailed table includes p95 when collected and uses `NA` for unavailable measurements. Previous refers to the distribution binaries from `5b47da7`. Bash is 5.2.37 on macOS and Debian. [All priority measurements](compatibility-2026-11-23-release/priority.tsv)

| Workload / 操作 | macOS arm64 (previous / Tonari / Bash) | Debian x86-64 translated (previous / Tonari / Bash) |
| --- | ---: | ---: |
| Keystroke echo, recent prefix (100k history) | 0.013 / 0.015 / — | 0.069 / 0.068 / — |
| Oldest suggestion (1M history) | 9.463 / 7.165 / — | 15.120 / 11.053 / — |
| Oldest Ctrl-R match (1M history) | 9.538 / 6.939 / — | 14.374 / 11.632 / — |
| Cancel search (1M history) | 0.048 / 0.043 / — | 0.921 / 1.147 / — |
| File completion (100k files) | 39.317 / 39.584 / 110.349 | 17.703 / 17.362 / 65.435 |
| Command completion (100k PATH entries) | 39.249 / 39.423 / 1620.146 | 17.851 / 18.885 / 850.326 |
| Login, exec to first prompt | 4.836 / 4.671 / 8.778 | 71.318 / 74.330 / 94.763 |
| 16 external commands | 23.281 / 23.262 / 37.712 | 162.369 / 163.581 / 189.239 |
| 4,096 UTF-8 filenames | 7.109 / 6.970 / 17.851 | 11.107 / 10.640 / 11.102 |
| Functions | 8.965 / 8.874 / 16.939 | 33.995 / 24.435 / 34.144 |
| 4 MiB through three external processes | 8.950 / 9.663 / 12.503 | 39.465 / 42.155 / 51.731 |
| 4 MiB through counted read | 30.367 / 12.805 / 85.864 | 95.617 / 54.753 / 162.292 |

100万件の履歴は PTY でキー入力から表示までを21回、10万件のファイル・PATH 補完は9回計測しました。スクリプト47件は起動後の実行時間を取り、すべての出力と終了値を検査します。ストリームは0バイトから4 MiBまで、次の読み手に渡る内容も含めて確認しました。機能ごとの目標は Bash の所要時間の 2/3 以下です。x86-64 の変換実行の値には、実行ファイルの起動やシステムコールにかかる変換コストが含まれます。

- macOS arm64 had 37/47 script workloads at or below two-thirds of Bash time, 47/47 faster than Bash.
- Translated Debian x86-64 had 12/47 script workloads at or below two-thirds of Bash time, 35/47 faster than Bash. The full feature audit also times the individual matching witnesses. [Feature matrix](compatibility-2026-11-23-release/matrix.md) · [Changes against the preceding timing snapshots](compatibility-2026-11-23-release/target-crossings.tsv)

On the M1, an interleaved comparison of otherwise identical builds before and after bulk copying in `read -r -N` measured 33.753 / 12.575 ms at 4 MiB (Bash 86.612 ms), 9.212 / 7.660 ms at 256 KiB, and 7.212 / 7.220 ms at 4 KiB. Each binary ran 31 times per size after warmup.

| Native arm64 Linux VM / 操作 | Former glibc | Previous static | Tonari | Bash |
| --- | ---: | ---: | ---: | ---: |
| Debian start and exit | 0.377 | 0.250 | 0.245 | 0.492 |
| Debian interactive login and exit | 1.763 | 1.943 | 1.573 | 2.213 |
| Debian exec to first login prompt | 1.825 | — | 1.650 | 2.485 |
| Ubuntu start and exit | 0.371 | 0.247 | 0.245 | 0.485 |
| Ubuntu interactive login and exit | 2.603 | 2.792 | 2.426 | 3.335 |
| Ubuntu exec to first login prompt | 2.703 | — | 2.599 | 3.668 |

Under x86-64 translation, 31 rotating samples gave 10.51 ms for plain start/exit with the selected build and 10.70 ms with the smaller `-Oz` trial. Interactive login through exit took 73.43 and 69.83 ms respectively. The `-Oz` trial predates the bulk counted-read and large-allocation changes. The selected profile favored arithmetic and function throughput. Native x86-64 performance remains unmeasured.

x86-64 の変換実行では、サイズをさらに削った試作にログイン時間で優位がありました。通常起動と繰り返し実行する算術・関数は採用した設定の方が速く、実機での判断は今後の課題です。両ターゲットとも、2/3 を超えた項目や、Bash・前の Tonari が速かった項目を実測表に残しています。

The arm64 Linux login comparison used 201 alternating runs, with a private HOME copied from each distribution’s skeleton. The PTY measurement (101 runs) ends when the prompt set by the last profile line appears. The interactive-login row times `--login -ic :` through exit. [Login harness](../tools/bench_login.py) · [History](../tools/bench_history.py) · [Completion](../tools/bench_completion.py) · [Scripts](../tools/bench_scripts.py) · [Byte streams](../tools/bench_streams.py)

<a id="static-linux"></a>

## First static Linux releases / 初回の Linux 静的配布版

The release script produced static PIEs on both GNU/Linux rustup hosts using Rust 1.96.1. Each ELF had zero `PT_INTERP` and `DT_NEEDED` entries. We copied just the executable into an empty root, then ran arithmetic, a function and a builtin pipeline under `chroot`. Each architecture printed `static 42`. Linux pathname expansion now sorts in Rust by UTF-8 bytes in every locale. [Build](../tools/build-release.sh) · [Behavioral comparison](compatibility.md#intentional-differences)

| Build / ビルド | Tonari bytes | Previous glibc bytes | Debian Bash bytes | Tonari SHA-256 |
| --- | ---: | ---: | ---: | --- |
| Linux arm64 | 1,369,056 | 1,257,592 | 1,412,096 | `1a783c0b803c1abfa1fe37d71ccd9de808e8d245c332ec8d1da261f7555c4055` |
| Linux x86-64-v3 | 1,420,928 | 1,279,184 | 1,298,416 | `71a43c60a2c3d57eea8a63ee4528d9c228d8f270c571ef59ef0db1263df9b2c5` |

On x86-64-v3 the standalone executable exceeds Debian Bash by 122,512 bytes. An otherwise identical build forcing LLVM machine outlining grew to 1,439,104 bytes. The native Alpine arm64 toolchain produced a 1,348,816-byte static PIE and passed the Debian integration suite. The timings below use the rustup arm64 release on the same Apple M1 Linux VM. Bash is 5.2.37 on Debian 13 and 5.3.9 on Ubuntu 26.04. The tables give median / p95 in milliseconds. Five warmups preceded 151 rotating process-launch samples or 45 already-started glob samples per shell. The glob fixtures use `LC_ALL=C.UTF-8`. [Launch benchmark](../tools/bench_login.py) · [Glob benchmark](../tools/bench_scripts.py)

| OS | Workload / 操作 | Previous glibc | Static Tonari | Bash |
| --- | --- | ---: | ---: | ---: |
| Debian | Start and exit | 0.361 / 0.585 | 0.240 / 0.409 | 0.465 / 0.704 |
| Debian | Login and exit | 1.163 / 1.389 | 1.162 / 1.453 | 1.422 / 1.739 |
| Debian | Interactive login and exit | 1.684 / 2.051 | 1.804 / 2.169 | 2.100 / 2.480 |
| Debian | 16 external launches | 3.758 / 4.301 | 3.403 / 3.986 | 4.816 / 5.577 |
| Debian | 4,096 UTF-8 filenames | 1.946 / 2.127 | 1.962 / 2.284 | 3.743 / 4.139 |
| Debian | Same glob, eight times | 9.421 / 10.306 | 9.034 / 9.870 | 28.645 / 29.433 |
| Ubuntu | Start and exit | 0.373 / 0.726 | 0.246 / 0.460 | 0.475 / 0.898 |
| Ubuntu | Login and exit | 1.014 / 1.278 | 1.036 / 1.242 | 1.322 / 1.590 |
| Ubuntu | Interactive login and exit | 2.427 / 3.010 | 2.544 / 3.136 | 3.060 / 3.726 |
| Ubuntu | 16 external launches | 3.742 / 4.309 | 3.373 / 4.010 | 4.734 / 5.230 |
| Ubuntu | 4,096 UTF-8 filenames | 1.950 / 2.361 | 2.015 / 2.280 | 3.721 / 4.097 |
| Ubuntu | Same glob, eight times | 9.396 / 9.725 | 8.997 / 9.697 | 27.747 / 29.499 |

空のルートで実行できることを両アーキテクチャで確認しました。arm64 の通常起動は両環境で旧 glibc 版より約34%短くなりました。プロファイルを読む対話ログインは旧版より遅く、外部コマンド16回の連続起動は Bash の約71%です。x86-64-v3 のサイズは Debian Bash を約120 KiB 上回っています。x86-64 の機能試験には QEMU を使い、実機や WSL2 の速度は測定していません。[Linux 機能別の計測](compatibility-2026-11-23-static/matrix.md)

With the same 4,096 filenames and `--utf8-locale ja_JP.UTF-8`, the chosen ordering changes the amount of work. In a separate byte-for-byte check all three shells returned the same set, Tonari in byte order and the other two in the Japanese locale's collation order. The timings use 45 samples in already-started shells. [Glob workload and locale option](../tools/bench_scripts.py)

| OS | ja_JP.UTF-8 | Previous glibc | Static Tonari | Bash |
| --- | --- | ---: | ---: | ---: |
| Debian | One glob | 21.976 / 22.552 | 1.963 / 2.248 | 20.864 / 21.521 |
| Debian | Eight globs | 29.225 / 32.163 | 9.161 / 10.461 | 164.699 / 168.002 |
| Ubuntu | One glob | 21.983 / 23.066 | 2.015 / 2.273 | 20.905 / 21.544 |
| Ubuntu | Eight globs | 29.330 / 31.247 | 9.025 / 10.316 | 165.078 / 170.049 |

日本語ロケールの4,096件では、各ファイル名が1回ずつ含まれることと、Tonari の全引数がバイト順であることも確認しました。Debian の単発展開は旧版 21.976 ms から 1.963 ms に短縮しました。旧版と Bash はロケールの照合順序を計算しています。

The complete Linux feature run verified every timed observation. With shell startup included, 510 of 777 matching Debian checks and 495 of 773 matching Ubuntu checks ran in at most two-thirds of Bash time. The comparison with the preceding static arm64 snapshot found 133 feature/mode pairs moving above the two-thirds threshold. These include short process and synchronization measurements. The TSV gives both shells’ medians in each run. [Full matrix](compatibility-2026-11-23-static/matrix.md) · [Threshold crossings](compatibility-2026-11-23-static/target-crossings.tsv)

Linux の全項目計測で起動時間を含めた中央値が Bash の 2/3 以下だったのは Debian 510/777件、Ubuntu 495/773件です。前回の静的版より閾値を超えた133組についても、両者の絶対時間を記録しました。

<a id="macos-runtime-dependencies"></a>

## macOS release linkage / macOS 配布版のリンク

On 2026-11-23 we rebuilt the release from `52e2148` on an Apple M1 running macOS 27.2.1 with Rust 1.96.1 and added `-dead_strip_dylibs` to the release profile. Both builds were 1,202,848 bytes. For `-c :`, 201 interleaved samples per executable gave median / p95 times of 2.660 / 3.165 ms with the flag, 2.702 / 3.198 ms for the previous release and 5.567 / 6.324 ms for Bash 5.2.37. The new executable's SHA-256 is `270d22e641edbfabefc6fe73c432c98e7f5116f38b6608e25981517573d60241`. The feature matrix below identifies the earlier binary by its own digest. [Startup benchmark](../tools/bench.py) · [Release profile](../tools/build-release.sh)

同一のシェル実装で未使用の共有ライブラリを除く設定を比較しました。macOS の統合テストは123件通過、Linux 専用の1件はスキップでした。起動時間の差は小さく、採用理由は直接リンクするライブラリが1本減ったことです。[依存方針と検証方法](engineering-notes.md#runtime-dependencies)

<a id="interactive-response"></a>

## Interactive response and sustained work / 対話応答と連続実行

We timed the staged binaries from `8e9963e` on an Apple M1 and on Debian 13 and Ubuntu 26.04 arm64 in a Linux VM on the same machine. The table gives elapsed milliseconds. Parentheses give the 95th percentile. In the TSV, `NA` means the benchmark reported only a median. The Previous column uses the release preceding this series, including its static musl build on Linux arm64. Each history measurement opens a fresh PTY with a million journal entries. Keystroke and completion times end when the expected bytes arrive at the PTY. The whole-prompt measurement starts in the launching parent. [Measurements including sample counts](compatibility-2026-11-23-response/priority.tsv) · [Benchmark programs](../tools)

| macOS workload / 操作 | Previous Tonari | Tonari | GNU Bash 5.2.37 |
| --- | ---: | ---: | ---: |
| First visible recent suggestion, 1M entries / 最近の履歴候補 | 107.444 (117.439) | 0.176 (0.187) | — |
| First visible oldest suggestion, 1M entries / 最古の履歴候補 | 112.680 (119.178) | 8.657 (9.073) | — |
| Ctrl-R, oldest match / 最古の履歴検索 | 213.210 (224.823) | 8.395 (9.332) | — |
| Cancel Ctrl-R / 検索の取り消し | 71.979 (72.738) | 0.037 (0.050) | — |
| 512 bytes of typeahead / 連続入力 | 6.709 (7.063) | 0.284 (0.301) | — |
| 16 KiB bracketed paste / 貼り付け | 22.995 (49.680) | 2.523 (3.751) | — |
| Filename Tab among 10,000 / ファイル補完1万件 | 5.168 (5.410) | 3.639 (3.857) | 10.023 (10.478) |
| Filename Tab among 100,000 / ファイル補完10万件 | 51.489 (53.491) | 37.635 (38.493) | 105.384 (105.838) |
| List 10,000 candidates / 候補1万件の一覧 | 11.162 (15.082) | 8.760 (11.586) | 39.522 (49.462) |
| Reused 10,000-word completion / 固定候補の反復 | 0.237 (0.475) | 0.023 (0.067) | 24.357 (26.204) |
| Start and show first prompt / 初回プロンプト | — | 4.189 (4.446) | 6.740 (6.967) |
| Expand 4,096 mixed UTF-8 names once / ファイル名展開 | 11.217 (18.195) | 9.408 (12.850) | 19.524 (26.742) |
| Same expansion eight times / 同じ展開を8回 | 83.482 (125.611) | 25.829 (38.246) | 145.854 (211.414) |
| Read 4 MiB from a pipe with `read -N` | 2403.384 | 35.275 | 94.657 |
| Capture a 4 MiB file with `$(<file)` | 15.628 | 9.273 | 62.941 |
| String expansion workload / 文字列展開 | 5.114 (5.290) | 5.296 (5.556) | 11.598 (11.711) |
| Function workload / 関数呼び出し | 8.917 (9.211) | 9.011 (9.156) | 17.485 (17.899) |

普段の1打鍵も別に測りました。macOS では最近の候補がある場合、入力から再描画まで中央値0.013 ms、p95 は0.018 ms でした。初めて古い履歴を探す場合と、既に表示中の行を編集する場合とでは仕事量が違います。短い履歴の最古候補を表示する別の試験では、旧版0.651 ms、今回0.909 msでした。10万ファイルの初回補完は38.493 ms（p95）かかり、利用者が登録した補完関数が100 ms待つ例では、Tab の直後の文字が見えるまで中央値113.459 msでした。端末エミュレーターが描画を終えるまでの時間は含みません。[入力と補完の全結果](compatibility-2026-11-23-response/priority.tsv)

| Debian arm64 workload / 操作 | Tonari (glibc) | GNU Bash 5.2.37 | Tonari / Bash |
| --- | ---: | ---: | ---: |
| First prompt / 初回プロンプト | 0.759 | 0.968 | 0.78 |
| Filename Tab among 100,000 / ファイル補完10万件 | 15.365 | 54.303 | 0.28 |
| Expand 4,096 mixed UTF-8 names / ファイル名展開 | 1.882 | 4.031 | 0.47 |
| Launch and wait for 16 external commands / 外部コマンド16連続 | 3.488 | 4.785 | 0.73 |
| 4 MiB redirected through three external commands / 3段パイプ | 5.279 | 5.584 | 0.95 |
| Read 4 MiB with `read -N` / パイプ入力 | 28.003 | 95.637 | 0.29 |
| 4 MiB input redirect / 入力と出力のリダイレクト | 2.869 | 3.037 | 0.94 |
| 4 MiB `$(<file)` / ファイルのコマンド置換 | 9.599 | 71.233 | 0.13 |
| Function workload / 関数呼び出し | 9.803 | 24.320 | 0.40 |
| Unicode field splitting / 絵文字を区切りにした単語分割 | 3.616 | 23.544 | 0.15 |

The direct C launch/wait control took 3.500 ms for those same 16 children. All 47 longer scripts had lower median times than Bash on each of the three platforms. The counts at or below two-thirds were 39, 35 and 31 respectively. The per-feature audit also times short invocations, external helpers, sleeps, and tests shared by several names. Its raw ratios differ substantially from the longer scripts. OS caches were warm. Separate audit lanes used the same host. After the audits finished, we repeated macOS history and first Tab and repeated startup and first prompt on all three platforms. A second TSV retains the measurements during the concurrent run. The seven-run 100,000-file p95 is the slowest measured sample. The byte-stream benchmark checks every byte and reports medians at 0 bytes, 1 byte, 4 KiB, 256 KiB and 4 MiB. [Whole and already-started feature matrix](compatibility-2026-11-23-response/matrix.md) · [Measurements during concurrent audits](compatibility-2026-11-23-response/priority-concurrent.tsv) · [Per-feature threshold crossings](compatibility-2026-11-23-response/target-crossings.tsv)

機能別の短い呼び出しも起動込みで再計測しました。中央値が Bash の2/3以下になったのは、macOS 620/757件、Debian 46/778件、Ubuntu 28/774件です。[判定した全項目の実測](compatibility-2026-11-23-response/matrix.md)

CPUを1個に制限した Debian でも、100万件中の最古側の検索は10.906 ms、UTF-8 ファイル4,096件の展開は1.906 ms（Bash 4.500 ms）でした。外部プロセスの起動や大容量パイプでは OS の時間も含めて測っています。同じホスト上で監査を並行実行した計測もあります。実機の x86-64、WSL2、低速ストレージ上のコールドスタートは今回の計測対象外です。[CPU 1個と各環境の実測](compatibility-2026-11-23-response/priority.tsv)

GNU’s `ifs-posix.tests` performs 6,856 assertions and repeatedly uses a parenthesized pipeline stage inside command substitution. Running that stage in the child already created for the pipe also fixes the observable subshell depth. On Ubuntu the seven-run median was 2031.257 ms, compared with 2995.191 ms before this fix and 2465.075 ms with Bash. Every run matched the upstream output. [Pipeline and subshell regression](../tests/shell.py)

### Release binaries / 配布バイナリ

| Target | Bytes | Reference Bash bytes | SHA-256 |
| --- | ---: | ---: | --- |
| macOS arm64 | 1,202,848 | 1,208,904 | `c6f84927cc5352311cc74315e01393126aa43e08de93227799cdd952b0f49ac2` |
| Linux arm64 glibc | 1,257,592 | 1,412,096 Debian · 1,609,176 Ubuntu | `52116bd709de110790d9f2b20a3ae91daebdaf6418be14de69268ab63e600ca0` |
| Linux arm64 static musl | 1,359,104 | 1,412,096 Debian · 1,609,176 Ubuntu | `67b9facb2bc45a40e9515826f9ed1bfc93414ea7d082b5c05c4125b3575960ec` |
| Linux x86-64-v3 glibc | 1,279,184 | 1,298,416 Debian | `0964bc2cdc5d38cbf9897adb0524771dd22fcaeeaa9030e4ed09a0f45eaa7957` |

The Linux glibc build uses the installed locale data for filename order. In the same Debian startup run, `-c :` took 0.341 ms with glibc, 0.241 ms with static musl and 0.447 ms with Bash. The previous release used musl on arm64. At the time of this comparison, `linux-arm64` contained the glibc build and `linux-arm64-musl` contained the static build. A fully static glibc trial started in 0.370 ms compared with 0.467 ms for dynamic glibc in that run, and grew to 2,169,008 bytes. In a separate 301-sample build comparison, linking GCC’s unwind support into the executable reduced the glibc startup median from 0.352 to 0.325 ms and p95 from 0.439 to 0.391 ms. The release script records the compiler and linker options used for each target. [Build recipe](../tools/build-release.sh) · [Static musl measurements](compatibility-2026-11-23-response/musl/matrix.md)

Linux arm64 では日本語を含む名前付きロケールのファイル順を扱える glibc 版を標準としました。起動の速さを優先してバイト順でよい環境には、静的 musl 版があります。どちらもインストールする実行ファイルは1本です。検証した4本はそれぞれの比較用 Bash より小さく、アカウントでのログイン試験には配布用の実体を使いました。[互換性と適用条件](compatibility.md) · [採用・見送りの根拠](engineering-notes.md)

On macOS set `REFERENCE_BASH` to a modern GNU Bash for the full script suite. On the two Linux reference systems the packaged interpreter is `/bin/bash`. macOS では全スクリプト計測に使う GNU Bash 5.2 以降のパスを `REFERENCE_BASH` に設定します。

```sh
binary=$(tools/build-release.sh)
reference_bash=${REFERENCE_BASH:-/bin/bash}
python3 tools/bench_history.py "$binary" --entries 1000000 --bursts --runs 17
python3 tools/bench_completion.py "$binary" --bash "$reference_bash" --files 100000 --runs 7
python3 tools/bench_completion.py "$binary" --bash "$reference_bash" --reuse-words --runs 15
python3 tools/bench_scripts.py "$binary" --bash "$reference_bash" --timing started --runs 17
python3 tools/bench_streams.py "$binary" "$reference_bash" --case 'read -N' --sizes 4096 262144 4194304 --runs 7
```

<a id="performance-target"></a>

## Performance target / 性能目標

For each workload, divide Tonari's elapsed time by GNU Bash's elapsed time on the same machine and in the same run. A ratio of **0.50** is the goal and **2/3** is the upper target. For very short operations and workloads dominated by the same OS call or wait, parity with Bash is acceptable. Use the absolute time difference and observed variation to judge parity. A loop in an already-started shell can show whether a small per-operation difference accumulates. The harness reports both median and p95 ratios, and labels the median result. Direct executable launch time and binary size are reported separately.

各処理で、同じマシン・同じ計測での Tonari の所要時間を GNU Bash の所要時間で割ります。目標は **0.50**、許容する上限は **2/3** です。ごく短い単発処理や、共通の OS 呼び出し・待ち時間が支配的な場合は Bash と同程度なら許容します。同等かどうかは絶対時間差と測定のばらつきから判断し、頻繁に繰り返す操作は起動済みシェルでの反復時間も見ます。計測器は中央値と p95 の比を表示し、中央値に対する達成状況を示します。実行ファイルの直接起動とバイナリサイズは別項目です。

```sh
python3 tools/bench.py target/release/tonari --bash /bin/bash --runs 300
python3 tools/bench.py target/release/tonari --case session --runs 300
python3 tools/bench.py target/release/tonari --case core --compare-tonari Previous /path/to/previous/tonari --runs 300
```

The default run includes a session workload covering assignment, export, parameter expansion, `cd`, `pwd`, `&&`, redirection and `unset`. It also times 1,000 arithmetic-loop iterations and 16 consecutive external commands inside one shell. For the latter it rotates in a Python parent launching the same 16 executables with `posix_spawn` and waiting for each. The launcher configures standard descriptors before timing; each child inherits them. Use `--case core` for comparisons with binaries predating session support. The primary prompt time spans the complete PTY launch. The harness also timestamps the child immediately before exec to show how much of that same sample follows the launcher's terminal setup and fork.

既定の計測には、代入・export・変数展開・`cd`・`pwd`・`&&`・リダイレクト・`unset` を同じシェルで実行する項目が含まれます。算術ループ1,000回と、一つのシェルから外部プログラム16個を順に起動する項目もあります。後者では同じプログラム16個を Python 親プロセスから直接 `posix_spawn` し、その都度終了を待つ条件も交互に計測します。標準入出力は計時前に用意し、各子プロセスに継承させます。セッション機能の実装前との比較には `--case core` を使います。プロンプト表示の主指標は疑似端末での起動全体です。子プロセスの exec 直前にも時刻を記録し、同じ測定サンプルのうち、端末の準備と fork の後に経過した時間も表示します。

<a id="nocasematch"></a>

## Case-insensitive matching and login / 大文字小文字の照合とログイン

We tested release `fc25e76` against Bash on the same Apple M1 and its Linux guests. Each login and prompt row used 101 samples. The running-shell scripts used 51 samples and verified their output on every run. After the full feature audit and its timings finished, we reran these focused benchmarks one platform and one workload at a time. The full feature matrices used parallel Linux guests. The Bash and Tonari binaries were on the same local filesystem. [Login harness](../tools/bench_login.py) · [PTY harness](../tools/bench.py) · [Script workloads](../tools/bench_scripts.py)

各セルは中央値 / p95（ms）です。`--login -ic :` はシステムとユーザーの起動設定を読んで終了するまで、PTY は設定を無効にした実際の端末で最初のプロンプトが見えるまでを計ります。照合スクリプトは1,500回、通常の `case` は3,000回繰り返しました。

| Platform | Operation | Tonari | Bash | Median ratio |
|---|---|---:|---:|---:|
| Debian | `-c :` | 0.252 / 0.369 | 0.476 / 0.686 | 0.529 |
| Debian | `--login -ic :` | 1.847 / 2.173 | 2.118 / 2.391 | 0.872 |
| Debian | first prompt (PTY) | 0.659 / 1.023 | 1.045 / 1.664 | 0.631 |
| Debian | `nocasematch` | 3.918 / 4.361 | 9.093 / 10.316 | 0.431 |
| Debian | case-edges | 3.485 / 3.884 | 9.591 / 10.241 | 0.363 |
| Ubuntu | `-c :` | 0.254 / 0.550 | 0.469 / 1.281 | 0.541 |
| Ubuntu | `--login -ic :` | 2.659 / 3.482 | 3.179 / 3.912 | 0.836 |
| Ubuntu | first prompt (PTY) | 0.724 / 1.306 | 1.129 / 2.007 | 0.642 |
| Ubuntu | `nocasematch` | 3.893 / 4.208 | 7.715 / 8.146 | 0.505 |
| Ubuntu | case-edges | 3.524 / 3.878 | 8.039 / 8.316 | 0.438 |
| macOS | `-c :` | 3.778 / 4.594 | 6.572 / 7.360 | 0.575 |
| macOS | `--login -ic :` | 5.652 / 6.756 | 9.355 / 10.278 | 0.604 |
| macOS | first prompt (PTY) | 4.457 / 5.074 | 7.326 / 8.120 | 0.608 |
| macOS | `nocasematch` | 4.871 / 6.320 | 7.617 / 9.245 | 0.640 |
| macOS | case-edges | 4.083 / 4.490 | 7.529 / 8.108 | 0.542 |

On macOS the earlier run, alongside the audit, recorded 7.234 ms for the 1,500-iteration script, 8.762 ms before the single-star optimization and 10.945 ms for Bash. After that change, whole-string comparison for common prefix/suffix patterns avoids constructing candidate endpoints. The serial sample above uses the same executables. 起動設定を含む対話ログインは、並列検証中の中央値でも Debian 0.922、Ubuntu 0.792、macOS 0.600（Bash 比）でした。

In a running macOS PTY with 100,000 history entries, typing a key with no matching suggestion took 0.021 ms median and 0.113 ms p95. Tab with 10,000 PATH executables took 5.744 / 7.253 ms for Tonari and 181.275 / 223.520 ms for Bash over 41 samples. [Input and completion benchmark](../tools/bench_completion.py)

Upper-target crossings compare to the preceding session-controls release. The table counts named checks. More than one name may use the same workload. Exact timings include any waits, process launches and terminal I/O in that check. [Before/after timings for crossings](compatibility-2026-11-23-nocasematch/target-crossings.tsv) · [Complete matrix](compatibility-2026-11-23-nocasematch/matrix.md)

| Platform | Mode | Measured | ≤ 1/2 | ≤ 2/3 | ≤ Bash | Crossed 2/3 |
|---|---|---:|---:|---:|---:|---:|
| Debian | whole | 777 | 14 | 457 | 766 | 80 |
| Debian | started | 677 | 6 | 42 | 570 | 20 |
| Ubuntu | whole | 773 | 16 | 430 | 758 | 63 |
| Ubuntu | started | 675 | 7 | 25 | 579 | 22 |
| macOS | whole | 757 | 2 | 629 | 756 | 38 |
| macOS | started | 674 | 8 | 76 | 655 | 25 |

前の版で一致した項目の再判定と再計測に成功しました。すべての処理が目標の2/3以内に達したわけではありません。特に Linux の起動設定を含む対話ログインでは上限を超えています。

| Executable | Tonari bytes | Reference Bash bytes | SHA-256 |
|---|---:|---:|---|
| macOS arm64 | 1,202,336 | 1,208,904 | `272154ae6c75fa1a7dfffdb6a393380d0d4d83d2df613aa6d9824f9c876eba42` |
| Debian / Ubuntu arm64 | 1,411,976 | 1,412,096 / 1,609,176 | `864a1e2d32aef82cea7609cb7f89334c25ca850780b7ed92d405572894bb414c` |
| Debian x86-64-v3 | 1,296,328 | 1,298,416 | `4d03b17446eff610f1d7e414b878fd3b8ba48ed40a06fbf1d04ec9b2948a1ca4` |

Linux arm64 shares one static musl executable. On Debian its on-disk size is 120 bytes below Bash. The x86-64-v3 binary uses the system glibc and libgcc. x86-64 functional tests ran under QEMU. 実機 x86-64 と WSL2 の性能は未検証です。

<a id="session-controls"></a>

## 2026-11-23 · Session controls and process descriptors / 対話操作とプロセスの計測

We tested `67c48d6` on Apple M1 arm64 with macOS and two Linux guests. The macOS reference was GNU Bash 5.2.37, Debian 13 used its Bash 5.2.37 and Ubuntu 26.04 used 5.3.9. Every core timing below used the same Tonari binary as its compatibility audit. [Per-feature matrix](compatibility-2026-11-23-shell/matrix.md) · [Fingerprints and run settings](compatibility-2026-11-23-shell/environment.json)

For startup we copied the three executables to the same filesystem under the name `bash`, rotated launch order, used five warm-ups and kept 101 samples per shell. The previous Tonari was `1507031`. Login cases read the real system profile and a temporary home with the distribution skeleton. The parent measured process launch through exit with stdin disconnected. Values are **median / p95 in milliseconds**. [Login benchmark](../tools/bench_login.py)

起動試験では同じファイルシステム上に各実行ファイルを配置し、実行順序を交替しました。ログイン試験にはシステムとユーザーの設定を読む時間も含まれます。Linux の対話ログインは `--login -ic :` の起動から終了までで、端末の最初の画面を描く時間は別の指標です。3環境は同じ物理マシンを共有し、検証作業の一部は並行して実行しました。

```sh
python3 tools/bench_login.py target/release/tonari --bash "$reference_bash" --previous "$previous_tonari" --runs 101
```

| Platform | Workload | Bash | Previous | Tonari | Tonari / Bash median |
|---|---|---:|---:|---:|---:|
| Debian | `-c :` | 0.850/1.911 | 0.428/0.947 | 0.451/1.100 | 0.531 |
| Debian | `-lc :` | 2.558/5.023 | 2.505/3.729 | 2.157/3.311 | 0.843 |
| Debian | `-lic :` | 4.383/7.984 | 4.331/7.632 | 3.653/6.837 | 0.833 |
| Debian | 16 × `/usr/bin/true` | 11.345/25.519 | 8.177/17.520 | 8.329/16.659 | 0.734 |
| Ubuntu | `-c :` | 0.708/1.937 | 0.368/1.385 | 0.388/1.713 | 0.548 |
| Ubuntu | `-lc :` | 1.804/3.115 | 1.487/2.753 | 1.336/2.218 | 0.741 |
| Ubuntu | `-lic :` | 3.759/4.994 | 4.111/5.920 | 3.252/4.212 | 0.865 |
| Ubuntu | 16 × `/usr/bin/true` | 5.438/7.382 | 3.841/6.000 | 3.858/5.047 | 0.709 |
| macOS | `-c :` | 7.503/8.675 | 4.356/4.970 | 4.326/5.194 | 0.577 |
| macOS | `-lc :` | 10.562/11.922 | 6.536/7.488 | 6.525/7.590 | 0.618 |
| macOS | `-lic :` | 10.887/11.928 | 6.654/7.840 | 6.763/7.883 | 0.621 |
| macOS | 16 × `/usr/bin/true` | 44.142/49.372 | 26.470/30.191 | 26.712/32.969 | 0.605 |

The time from creating a controlling terminal to seeing the first prompt was measured separately with 101 fresh sessions, with user profiles and rc files disabled. Times are median / p95 in milliseconds. 実際の疑似端末を開いてから最初のプロンプトが届くまでの時間です。 [Prompt benchmark](../tools/bench.py)

| Platform | Tonari | Bash | Median ratio |
|---|---:|---:|---:|
| Debian | 0.970 / 2.170 | 1.527 / 2.926 | 0.635 |
| Ubuntu | 1.009 / 1.757 | 1.515 / 3.634 | 0.666 |
| macOS | 4.948 / 6.126 | 8.178 / 10.450 | 0.605 |

We also measured 16 consecutive external commands inside an already-running shell against a C program issuing the same `posix_spawn` and `waitpid` calls, with 51 samples. On Debian the median was 3.866 ms for Tonari, 3.894 ms for C and 5.374 ms for Bash. On Ubuntu it was 3.950 ms, 3.868 ms and 5.229 ms respectively. The Linux launch series exceeded the two-thirds ratio on both guests and ran within 0.09 ms of the direct C control. [Native control](../tools/bench_spawn.c)

外部プロセスを16回直列に起動した場合、Tonari の中央値は Debian で Bash 比0.719、Ubuntu で0.755でした。各起動を待つ C の対照と照合すると、16回全体での差は Debian で −0.028 ms、Ubuntu で +0.082 ms でした。

The script harness measured 21 checked samples in a running shell. Cells show **Tonari median / Bash median in milliseconds**, followed by the ratio in parentheses. The source specifies the loop counts and checks the output after every launch. [Workload definitions](../tools/bench_scripts.py)

スクリプトの反復処理では起動済みシェルを使い、実行結果も毎回確認しました。各セルは Tonari と Bash の中央値とその比率です。

| Workload | Debian | Ubuntu | macOS |
|---|---:|---:|---:|
| arithmetic | 7.526 / 27.217 (0.277) | 6.599 / 22.438 (0.294) | 9.188 / 20.148 (0.456) |
| functions | 10.252 / 26.760 (0.383) | 10.459 / 25.285 (0.414) | 15.796 / 27.364 (0.577) |
| case-edges | 4.288 / 10.645 (0.403) | 3.875 / 8.642 (0.448) | 5.235 / 11.428 (0.458) |
| substitutions | 0.523 / 18.459 (0.028) | 0.481 / 15.607 (0.031) | 0.812 / 72.677 (0.011) |
| read-lines | 7.625 / 11.642 (0.655) | 7.274 / 10.743 (0.677) | 7.186 / 11.154 (0.644) |

For input latency we measured from a key sent to a running macOS PTY to the visible result. The history journal contained 100,000 entries. The directory contained 10,000 executable files and the completion trials ran 41 times. [Completion benchmark](../tools/bench_completion.py)

キーを送ってから画面に反映されるまでを測りました。古い履歴候補の検索中でも入力できるため、入力文字と候補の描画時間を個別に記録しています。単位は中央値 / p95 のミリ秒です。

| Keystroke or result | Tonari | Bash |
|---|---:|---:|
| recent hint | 0.016 / 0.051 | — |
| no hint | 0.017 / 0.049 | — |
| oldest hint: typed key | 0.018 / 0.039 | — |
| oldest hint: visible suggestion | 0.766 / 1.287 | — |
| files | 5.857 / 7.848 | 11.839 / 13.314 |
| complete -f | 5.902 / 8.300 | 12.366 / 15.062 |
| PATH | 5.655 / 6.688 | 179.967 / 236.761 |

For programmable completion and the second-Tab listing we used 31 samples per shell. Times are median / p95 in milliseconds. 登録済み候補と2回目の Tab による一覧を、起動済み端末で測っています。

| Operation | Tonari | Bash |
|---|---:|---:|
| static, all | 0.348 / 0.920 | 26.904 / 48.136 |
| static, unique | 0.243 / 0.512 | 26.040 / 34.223 |
| dynamic, unique | 1.170 / 2.019 | 2.692 / 4.675 |
| list 10 | 0.085 / 0.118 | 0.122 / 0.187 |
| list 10000 | 8.146 / 9.193 | 38.336 / 40.772 |

| Executable bytes | Tonari | Reference Bash |
|---|---:|---:|
| macOS arm64 | 1,202,304 | 1,208,904 |
| Debian arm64 | 1,403,584 | 1,412,096 |
| Ubuntu arm64 | 1,403,584 | 1,609,176 |
| Debian x86-64-v3 | 1,289,112 | 1,298,416 |

The arm64 Linux guests share one static musl executable. The x86-64-v3 build links to the distro’s `libc.so.6` and `libgcc_s.so.1`. macOS links to system libraries. The table measures executable bytes on disk. Debian x86-64 passed all 116 integration tests under its own kernel in QEMU. Native x86-64 and WSL2 performance measurements are pending.

Linux arm64 は静的 musl、x86-64-v3 は OS の共有ライブラリにリンクして、各ターゲットに実行ファイルを1本配置しました。x86-64 の機能試験では QEMU 上の Debian カーネル 6.12.117 と Bash 5.2.37 を使用しました。最終版の x86-64 実行ファイルの SHA-256 は `1235d91e038cac44e9f1813eff8f0ba8cfd96d1f8e8752082da842168b9ee4d1` です。

Build the x86-64 artifact on Debian 13 with Rust 1.96.1 and the system linker. The executable requires an x86-64-v3 CPU and a runtime that supports packed relative relocations. x86-64-v3 版の再ビルド条件は次のとおりです。

```sh
CARGO_PROFILE_RELEASE_OPT_LEVEL=z \
  RUSTFLAGS='-C target-cpu=x86-64-v3 -C link-arg=-Wl,-z,pack-relative-relocs' \
  cargo build --release --locked
```

### Per-feature timings / 機能別の計測

Each count is a named compatibility check with verified timing samples. Some names exercise the same operation. The thresholds use raw median times, including waits and external processes. Every previously matched and timed case still matched and produced samples. [All measurements](compatibility-2026-11-23-shell/matrix.md) · [Cases that crossed the upper target since the login snapshot](compatibility-2026-11-23-shell/target-crossings.tsv)

| Platform | Mode | Measured | ≤ 1/2 | ≤ 2/3 | ≤ Bash |
|---|---|---:|---:|---:|---:|
| Debian | whole | 776 | 16 | 456 | 763 |
| Debian | started | 676 | 11 | 42 | 594 |
| Ubuntu | whole | 772 | 19 | 448 | 757 |
| Ubuntu | started | 674 | 6 | 37 | 594 |
| macOS | whole | 756 | 1 | 631 | 756 |
| macOS | started | 673 | 10 | 59 | 655 |

以前の測定で 2/3 以内だった項目のうち、今回上限を超えた件数は、起動込み／起動後の順で Debian 75／30、Ubuntu 50／26、macOS 22／14 です。各機能の正しい出力を確認してから同じ処理を計時しました。個別テストには子プロセスや端末、固定の待ち時間を含むものがあります。Bash を超えた時間や計測回ごとの揺れも比較できるように、環境別 TSV に中央値と p95 を掲載しました。[前回と今回の中央値](compatibility-2026-11-23-shell/target-crossings.tsv)

<a id="path-expansion-order"></a>

## Wildcard expansion and collation / ワイルドカード展開と並べ替え

On 2026-11-22 we rotated Tonari `c2bd297`, the updated native release and GNU Bash 5.2.37 on an M1 running macOS 27.2.1 and a Debian 13 arm64 VM on the same computer. Each fresh noninteractive shell signaled readiness before sourcing a script using `set -- pattern`. Times include expansion, setting the positional arguments, printing the checked result, and shell exit. The local filesystem cache was warm. Five warm-ups preceded each set of samples. Mac used 45 samples per multilingual workload and 15 otherwise. Debian used 65 per workload. Values are **median / p95 ms per script**. [Script definitions](../tools/bench_scripts.py)

M1 の Mac と同じマシンの Debian VM で、新版・旧版・GNU Bash の実行順を交替した。起動済みの新しい非対話シェルで展開し、結果を位置パラメーターに設定して件数を確認した。ファイルシステムのキャッシュは温めた。各条件5回のウォームアップ後、Mac の多言語名は45回、他は15回、Debian は各65回を集計。表の回数は1スクリプト内での展開回数で、初回の行は毎回新しいシェルで1回だけ展開した。値はスクリプト全体の中央値 / p95（ms）。

| Expansion / 展開 | Mac previous | Mac Tonari | Mac Bash | Debian previous | Debian Tonari | Debian Bash |
|---|---:|---:|---:|---:|---:|---:|
| `*`, 512 names × 30 | 8.198 / 9.586 | 7.873 / 8.850 | 1096.298 / 1149.446 | 5.581 / 6.116 | 4.076 / 4.544 | 8.335 / 9.003 |
| `*.txt`, 512 matches × 30 | 8.126 / 8.871 | 7.872 / 8.205 | 1096.822 / 1325.614 | 5.585 / 6.389 | 4.125 / 4.595 | 8.754 / 9.155 |
| `item-000*.txt`, one match × 30 | 6.592 / 7.195 | 6.545 / 7.255 | 1085.448 / 1163.648 | 2.172 / 2.453 | 2.002 / 2.204 | 2.704 / 2.986 |
| `*em*07.txt`, six matches × 30 | 8.702 / 9.166 | 6.521 / 7.101 | 1077.425 / 1085.483 | 2.799 / 3.164 | 2.021 / 2.277 | 3.219 / 3.686 |
| `*/*.rs`, eight matches × 30 | 26.757 / 31.335 | 10.387 / 11.076 | 1144.234 / 1296.926 | 11.520 / 12.257 | 2.583 / 3.042 | 11.051 / 11.642 |
| `**/*.rs`, 80 matches × 10 | 44.780 / 46.499 | 41.330 / 44.253 | 1061.469 / 1101.253 | 8.495 / 9.537 | 6.787 / 7.434 | 23.588 / 25.369 |
| UTF-8 collation, 512 matches × 1 | 2.237 / 2.413 | 1.681 / 1.880 | 3.044 / 3.475 | 0.366 / 0.441 | 0.374 / 0.460 | 0.587 / 0.651 |
| UTF-8 collation, 512 matches × 30 | 46.986 / 48.267 | 8.949 / 9.419 | 55.039 / 57.364 | 6.250 / 7.349 | 4.335 / 4.701 | 12.181 / 13.614 |
| UTF-8 collation, 4,096 matches × 1 | 15.104 / 15.733 | 9.806 / 10.958 | 17.664 / 18.478 | 1.789 / 2.195 | 1.703 / 1.899 | 3.846 / 4.211 |

On Mac, the first UTF-8 expansion took 55% of Bash's median at both 512 and 4,096 names. On Debian, dense `*.txt` took 47% of Bash's median, while the one-match prefix still took 74%. In 150 separate Mac startup samples, startup through exit for `-c ':'` took 2.549 / 3.103 ms (previous 2.634 / 3.077). PTY launch through first prompt took 4.350 / 5.000 ms (previous 4.381 / 4.968). [Startup harness](../tools/bench.py)

Mac の UTF-8 名の初回展開は512件・4,096件の両方で Bash の中央値の約55%。Debian の `*.txt` 全件一致は約47%、固定の接頭辞で1件に絞る場合は約74%だった。Mac の起動を別に150回計測し、最初のプロンプトまでの中央値は旧版 4.381 ms、新版 4.350 ms だった。

Flat ASCII fixtures contain 512 files. The two-component case contains 512 ordinary files alongside eight directories, each with a `lib.rs`. The recursive case enables `globstar` and visits a tree with 16 parents and 80 leaf directories, each containing one Rust source and 15 other files. These rows use `LC_ALL=C`. Multilingual names mix case, accents, Japanese text and emoji in `en_US.UTF-8` on Mac or `C.UTF-8` on Debian. The 4,096-name workload exceeds Tonari's retained-order limit. The separate compatibility test checks the complete sorted output after renaming, adding or removing a name. A 4,096-name check compared all 55,478 bytes of NUL-delimited output against GNU Bash on both systems. [Tests](../tests/shell.py)

通常の条件は `LC_ALL=C`。2階層の条件は通常ファイル512件とディレクトリ8件を混在させ、再帰条件は親16個・末端80個の各末端に Rust ファイル1件と他のファイル15件を置いた。多言語名は大小のラテン文字・アクセント付き文字・日本語・絵文字を混在させ、Mac は `en_US.UTF-8`、Debian は `C.UTF-8`。4,096件はソート順を保持する上限を超える。別の4,096件の検証では NUL 区切りの出力55,478バイトが両 OS で GNU Bash と一致した。

A separate Linux `strace -qq -c -e trace=openat,getdents64` run expanded one pattern in a directory of 512 files and one subdirectory holding a Rust source. For `item*.txt` the number of directory-read syscalls fell from 10 to 2 including EOF. For `*/*.rs` the previous build attempted 514 opens, with 512 errors. The new build opened the two directories successfully and read them in four calls including EOF. The Mac binary measured 869,632 bytes, previously 852,992. The Linux static executable measured 1,020,616 bytes, previously 1,009,640. [Design and comparison with Apple's libc](engineering-notes.md)

Linux のシステムコールを別に数えると、512ファイルと1ディレクトリでの `item*.txt` はディレクトリ読み取りが EOF 込みで10回から2回になった。`*/*.rs` は旧版で open が514回、うち512回は通常ファイルへの失敗だった。新版はディレクトリ2件を開き、各2回の読み取りで完了した。単一バイナリの増分は Mac が16,640バイト、Linux が10,976バイト。

```sh
python3 tools/bench_scripts.py /path/to/tonari --previous /path/to/previous --bash /path/to/bash --timing started --case glob --case glob-all --case glob-sparse --case glob-multi-star --case glob-subdirs --case glob-recursive --runs 15
python3 tools/bench_scripts.py /path/to/tonari --previous /path/to/previous --bash /path/to/bash --timing started --case glob-utf8-once --case glob-utf8-sort --case glob-utf8-large --runs 45
```


<a id="external-descriptor-copies"></a>

## External commands with standard-stream redirection / 標準入出力をつなぎ替える外部コマンド

On 2026-11-22 an M1 ran macOS 27.2.1 natively and Debian 13 arm64 in a VM. We rotated the new release, Tonari `d471f0f` and GNU Bash 5.2.37. Each script ran a foreground command or pipeline 16 times after shell startup with job control off. The driver checked all 38 output bytes, stderr and exit status, with five warm-ups then 65 samples on Mac and 85 on Debian. Times are **median / p95 in ms per 16 iterations**. Both external commands use absolute paths. [Scripts and harness](../tools/bench_scripts.py)

M1 上の macOS と Debian 13 arm64 VM で、新旧 Tonari と Bash 5.2.37 を交互に実行した。起動済みの非対話シェルで各コマンドを16回実行し、毎回スクリプト全体の出力38バイト・標準エラー・終了値を照合した。最初の5回を除き、Mac は65回、Debian は85回の中央値 / p95 を示す。外部の `printf` と `cat` はどちらも絶対パスで起動した。

| Workload / 処理 | Mac previous | Mac Tonari | Mac Bash | Debian previous | Debian Tonari | Debian Bash |
|---|---:|---:|---:|---:|---:|---:|
| External `printf … 2>&1` | 34.714 / 42.517 | 22.760 / 29.488 | 35.731 / 44.748 | 4.451 / 4.919 | 3.917 / 4.544 | 5.141 / 5.771 |
| External `printf … \|& cat 2>&1` | 35.461 / 45.837 | 25.781 / 34.749 | 39.645 / 53.063 | 5.965 / 6.673 | 5.356 / 6.019 | 6.652 / 7.729 |
| External `printf … \|& cat` | 27.142 / 33.982 | 26.974 / 33.238 | 43.303 / 52.806 | 5.446 / 6.217 | 5.512 / 6.220 | 6.729 / 7.549 |
| Builtin `printf … \|& /bin/cat` | 31.430 / 43.813 | 30.712 / 49.884 | 45.136 / 80.124 | — | — | — |
| Builtin `printf …`, direct output | 0.555 / 0.868 | 0.544 / 0.710 | 0.765 / 1.072 | — | — | — |

The Mac median fell 34% for standalone stderr duplication and 27% with the same duplication on the receiving command. The plain merged pipe already used a spawn path. In a separate 24-sample trial, passing its descriptor copies directly to libc gave 26.700 ms versus 27.231 ms using Rust's existing spawn path. For the built-in producer, Tonari still forks to run it as a pipeline stage. Writing the same 16 lines directly from the builtin took 0.544 ms in the final build. [Direct launches](#pipe-process-timing) · [Loader traces](#macos-child-loader)

標準エラーを標準出力にまとめる単体コマンドで旧版比34%、パイプの受信側でもまとめる場合は27%短縮した。通常の `|&` はすでに spawn で起動していた。別の24回の試作比較でも、パイプの複製操作を libc に直接渡すと 26.700 ms、既存経路が 27.231 ms だった。組み込みの `printf` もパイプの一段として実行する場合は fork する。同じ16行を端末や呼び出し側に直接出す用途ではパイプを省ける。

We also rotated 200 Mac launches per shell. From launch through exit, `-c ':'` took 2.735 / 3.211 ms (previous 2.756 / 3.225, Bash 5.866 / 6.669). PTY launch to first prompt took 4.515 / 5.181 ms (previous 4.596 / 5.160, Bash 7.817 / 8.427). The Mac binary grew from 836,416 to 852,992 bytes. Its machine-code section grew by 1,116 bytes, and the Mach-O `__TEXT` segment crossed a 16 KiB boundary. The Linux static PIE grew from 1,008,248 to 1,009,640 bytes.

Mac の起動も各200回測った。新版の `-c ':'` は中央値 2.735 ms、疑似端末の起動からプロンプトまでは 4.515 ms だった。Mac の機械語部分は1,116バイト増え、セグメントの16 KiB境界をまたいだためファイル全体は16,576バイト増えた。Linux の静的リンク版は1,392バイト増えた。

```sh
python3 tools/bench_scripts.py /path/to/tonari --previous /path/to/previous --bash /path/to/bash --timing started --case redirect-stderr --case merged-pipeline-redirect --case merged-pipeline --case builtin-merged-pipeline --case builtin-output --runs 65
python3 tools/bench.py /path/to/tonari --compare-shell Previous /path/to/previous --bash /path/to/bash --case startup --case prompt --runs 200
```

<a id="borrowed-glob-names"></a>

## Hyphenated path prefixes and directory scans / ハイフン付きファイル名とディレクトリ走査

On 2026-11-22 we compared revision `3c03267`, the updated release and GNU Bash 5.2.37 on the M1 with macOS 27.2.1 and its Debian 13 arm64 VM. Each shell signaled readiness before sourcing the script. The driver rotated shell order, checked output, stderr and exit status, and ran five warm-ups followed by 35 samples on Mac or 85 on Debian. Each glob script expands its pattern 30 times in a directory with 512 files on the local filesystem. The character-class `case` control runs 3,000 iterations without reading that directory. Values are **median / p95 ms**. The single executables grew by 48 bytes on Mac (836,416 bytes) and 2,160 bytes on Linux (1,008,248 bytes). [Script definitions](../tools/bench_scripts.py)

同じ M1 の macOS と Debian 13 arm64 VM で旧版、新版、Bash 5.2.37 の順番を入れ替えながら測定した。起動済みのシェルにスクリプトを読ませ、出力・標準エラー・終了値を毎回確認した。各5回のウォームアップ後、Mac は35回、Debian は85回を集計。ファイル名展開は512ファイルがあるディレクトリで30回繰り返し、対照の文字クラス付き `case` はディレクトリを読まずに3,000回繰り返す。単位は中央値 / p95（ms）。

| Workload / 処理 | Mac previous | Mac Tonari | Mac Bash | Debian previous | Debian Tonari | Debian Bash |
|---|---:|---:|---:|---:|---:|---:|
| `item-000*.txt`, one match | 10.289 / 13.354 | 6.927 / 8.412 | 1119.627 / 1175.226 | 3.447 / 3.783 | 2.237 / 2.439 | 2.733 / 3.029 |
| `*.txt`, 512 matches | 10.665 / 13.329 | 8.373 / 9.758 | 1128.396 / 1186.428 | 6.310 / 6.829 | 5.721 / 6.300 | 8.865 / 9.568 |
| `case` with `[0-9]` | 5.356 / 6.313 | 5.351 / 7.506 | 7.223 / 9.050 | 4.949 / 5.740 | 4.939 / 5.495 | 8.891 / 9.498 |

The Debian one-match workload fell from 126.1% to 81.8% of Bash's median. All 512 matches took 64.5% of Bash's median and 65.8% of its p95. In a separate Debian ablation, changing only the internal quoting of the initial literal reduced the one-match median from 3.468 to 2.904 ms (65 samples, Bash 2.802). The final build also borrows the names during matching.

Debian で1件だけ一致する条件は Bash の中央値比 126.1% から 81.8% に短縮した。全512件が一致する条件は中央値で 64.5%、p95 で 65.8% だった。別に先頭の固定文字のエスケープだけ直した中間版を65回測ると、1件一致は旧版 3.468 ms、中間版 2.904 ms、Bash 2.802 ms だった。最終版ではディレクトリ内の名前のコピーも省いた。

```sh
python3 tools/bench_scripts.py /path/to/tonari --previous /path/to/old-tonari --bash /path/to/bash --timing started --case glob-sparse --case glob --case case-classes --runs 85
```

<a id="completion-and-case"></a>

## Registered completion, case and globs / 登録した補完・case・ファイル名展開

On 2026-11-22 we compared `0a3a293`, the updated native release, and GNU Bash 5.2.37 on an M1 Mac (macOS 27.2.1) and Debian 13 arm64 in a Linux VM on the same machine. Each OS used local binaries and fixtures, warm caches, and rotating shell order. All times below are **median / p95 in milliseconds**. The Mac binary grew from 836,336 to 836,368 bytes. The Linux static PIE grew from 987,496 to 1,006,088 bytes. The Bash binaries measured 1,208,904 and 1,412,096 bytes respectively.

同じ M1 の macOS と Debian 13 arm64 VM で、旧 Tonari・新 Tonari・Bash 5.2.37 を交互に測定した。実行ファイルと入力ファイルは各 OS のローカルディスクに置き、キャッシュを温めた。表は中央値 / p95（ms）。旧版とのサイズ差は Mac が +32 バイト、静的リンクの Linux 版が +18,592 バイト。

| Workload / 処理 | Mac previous | Mac Tonari | Mac Bash | Debian previous | Debian Tonari | Debian Bash |
|---|---:|---:|---:|---:|---:|---:|
| Tab, 10,000 fixed words, all match | 2.370 / 3.378 | 0.321 / 0.592 | 26.589 / 30.556 | 2.692 / 4.407 | 0.373 / 0.421 | 270.014 / 280.553 |
| Tab, 10,000 fixed words, one match | 2.229 / 2.551 | 0.231 / 0.271 | 26.214 / 28.864 | 2.279 / 3.540 | 0.319 / 0.403 | 268.520 / 279.456 |
| Tab, 10,000 words in a variable, one match | 0.964 / 1.259 | 1.005 / 1.490 | 2.563 / 2.859 | 1.235 / 1.726 | 1.237 / 1.588 | 3.779 / 4.911 |
| 3,000 `case` decisions, literal prefix and suffix | 8.599 / 10.305 | 4.673 / 6.365 | 7.821 / 9.563 | 6.853 / 8.746 | 4.243 / 5.434 | 10.350 / 13.731 |
| 3,000 `case` decisions, `[0-9]` and wildcard | 7.029 / 9.938 | 5.167 / 7.492 | 7.240 / 10.112 | 6.985 / 9.759 | 5.302 / 7.684 | 9.548 / 11.058 |
| 30 × `set -- fixtures/*.txt`, 512 files | 14.455 / 18.523 | 11.115 / 12.950 | 1206.226 / 1517.805 | 8.577 / 11.883 | 6.882 / 8.913 | 9.590 / 11.384 |
| Shell launch through exit, `-c ':'` | 2.854 / 4.030 | 2.832 / 5.511 | 6.058 / 10.257 | 0.208 / 0.422 | 0.207 / 0.334 | 0.469 / 1.039 |
| PTY launch through first prompt | 4.581 / 5.362 | 4.505 / 5.189 | 7.714 / 8.688 | 0.608 / 0.990 | 0.585 / 1.771 | 1.034 / 2.245 |

The three Tab rows use a fresh interactive shell and a list named `option-00000-flag` through `option-09999-flag`. After the rc file registers the list, the driver sends the prefix and waits for its echo. It then times Tab plus a following `@` until that character comes back through the PTY. A separate redraw verifies the entire completed line. Each case has three warm-ups and 40 timed samples per shell. The variable control registers the literal expression `$choices`, expanded on Tab. Its median was within 0.05 ms of the previous build on both systems. [Completion driver](../tools/bench_completion.py)

補完は各回、新しい対話シェルの設定ファイルで1万件を登録してから入力した。接頭辞が表示されたところで Tab と続く `@` を送り、PTY に `@` が戻るまでを測った。計時後に行全体を再描画して、補完結果と後続の入力を照合した。ウォームアップ3回、計測40回。変数を使う対照では `$choices` という式を登録して Tab ごとに展開する。この対照の中央値は両 OS とも旧版との差が 0.05 ms 未満だった。

The script rows use `LC_ALL=C`, five warm-ups and 35 timed samples. The driver sources each script after the shell signals readiness and checks stdout, stderr and exit status. The literal-edge `case` workload tries two nonmatching patterns before the matching `src/*.rs`. Its Tonari/Bash median ratio was 0.597 on Mac and 0.410 on Debian. The Mac character-class case (0.714) and Debian pathname expansion (0.718) exceeded the two-thirds target. Startup rows use five warm-ups, 200 runs and `--noprofile --norc` for every participant. The Debian run also timed the same revision linked with GNU ld; its startup and first-prompt times were 0.207 / 0.320 and 0.578 / 1.088 ms respectively. [Script driver](../tools/bench_scripts.py) · [Startup driver](../tools/bench.py)

スクリプトは `LC_ALL=C`、ウォームアップ5回、計測35回。起動済みのシェルにスクリプトを読ませ、毎回出力・診断・終了値を検証した。固定の前後を持つ `case` は、先に2個の不一致を判定してから `src/*.rs` に一致する。Bash に対する中央値の比は Mac で 0.597、Debian で 0.410。Mac の文字クラス付き `case`（0.714）と Debian のファイル名展開（0.718）には 2/3 の目標まで差がある。起動の2項目は全シェルに `--noprofile --norc` を渡し、ウォームアップ5回、計測200回。Debian では同じソースを GNU ld でもリンクし、起動が 0.207 / 0.320 ms、最初のプロンプトまでが 0.578 / 1.088 ms だった。

In a second batch of 300 samples the Mac `-c ':'` p95 was 3.161 ms (previous 3.206), and the Debian first-prompt p95 was 0.815 ms (previous 0.880, same-source GNU ld 0.809). Neither higher p95 from the first batch repeated. The Debian first-prompt medians were 0.588, 0.585 and 0.596 ms respectively.

起動をさらに300回測ると、Mac の `-c ':'` の p95 は 3.161 ms（旧版 3.206）、Debian の最初のプロンプトの p95 は 0.815 ms（旧版 0.880、同じソースの GNU ld 版 0.809）だった。最初の計測で見られた両項目の p95 の増加は再現しなかった。Debian のプロンプトまでの中央値は順に 0.588、0.585、0.596 ms。

```sh
python3 tools/bench_completion.py /path/to/tonari /path/to/previous --bash /path/to/bash --word-list --runs 40
python3 tools/bench_scripts.py /path/to/tonari --previous /path/to/previous --bash /path/to/bash --timing started --case case-edges --case case-classes --case glob --runs 35
python3 tools/bench.py /path/to/tonari --compare-shell Previous /path/to/previous --bash /path/to/bash --case startup --case prompt --runs 200
```

<a id="pipe-process-timing"></a>

### Where merged-pipe time is spent / 標準エラーをつなぐパイプの時間内訳

Tonari `98e1614`, GNU Bash 5.2.37, macOS 27.2.1 and Debian 13 arm64 on the same M1, 2026-11-22. The workload prints the numbers 0–15 with 16 separate `/usr/bin/printf` and `/bin/cat` pairs. All 38 output bytes and the exit statuses were checked. Shell timings begin after startup. An already running Python parent also made the pipe, wired stdout and stderr with `POSIX_SPAWN_DUP2`, called `os.posix_spawn` twice, and waited for both children before the next pair. The parent captured the same output. Five warm-ups and 35 measured samples per condition in rotating order. Values are **median / p95 ms**. Each statistic is computed independently.

同じ M1 の2環境で外部の `printf` と `cat` を16組起動し、38バイトの出力と終了値を確認した。シェルの起動は計時外。対照では起動済みの Python 親プロセスから同じパイプを作り、2プロセスを直接起動して両方の終了を待った。各条件を交互に実行し、最初の5回を除く35回の中央値 / p95（ms）を示す。区間ごとに計算しているため、中央値の和は全体の中央値と一致する必要がない。

| 16 pairs / 16組 | macOS | Debian |
|---|---:|---:|
| Tonari, ordinary pipe | 27.498 / 42.688 | 5.302 / 6.289 |
| Tonari, merged pipe | 28.827 / 37.007 | 5.457 / 6.548 |
| Tonari, explicit stderr duplication then pipe | 29.147 / 39.010 | 5.483 / 6.596 |
| Bash, merged pipe | 46.001 / 81.871 | 6.465 / 8.963 |
| Direct merged pipe, total | 27.712 / 35.754 | 5.894 / 7.086 |
| Direct, inside the 32 spawn calls | 5.665 / 7.761 | 3.478 / 4.241 |
| Direct, close pipe ends and wait after launching each pair | 22.160 / 27.790 | 2.429 / 2.782 |

In a separate control, a small native C parent launched the same executable as its child. The first statement of `main` read `CLOCK_MONOTONIC`; the child wrote that timestamp to a pipe and returned. The parent recorded time immediately before and after `posix_spawn` and after `waitpid`. Each OS used its local C compiler with `-O2`, normal dynamic linking, 15 warm-ups, then 200 launches. Most of the cross-host difference in this control accumulated before entry to `main`. Each system runs different executable and loader formats. These measurements do not give separate costs for loading, kernel work or scheduling.

別の対照では、それぞれの OS で同じ小さな C ソースを `-O2` で動的リンクした。親が自分自身を起動し、子は `main` の先頭で時刻を取り、パイプにその値を書いて終了した。親は `posix_spawn` の直前・直後と `waitpid` 完了後に時刻を取った。すべて `CLOCK_MONOTONIC` を使い、最初の15回を除く200回を計測した。この対照の OS 間の差は大部分が子の `main` に入るまでに生じた。ローダー・カーネル・スケジューラごとの寄与は未計測。

| Single native child / 子プロセス1個 | macOS | Debian |
|---|---:|---:|
| Launch request to child entering `main` | 1.470 / 1.920 | 0.158 / 0.206 |
| Entry to parent observing exit | 0.255 / 0.330 | 0.038 / 0.064 |
| Entire launch and wait | 1.728 / 2.242 | 0.197 / 0.274 |
| Inside the parent's spawn call | 0.136 / 0.233 | 0.102 / 0.128 |

The same Debian run compared equivalent `case` patterns on the same input. Replace the case arms in `case-edges` with `src/u*.rs) last=$i ;; *) exit 1 ;;`, then change only `u` to `[u]`. A separate pathname control changed `fixtures/*.txt` to `fixtures/item-000*.txt` in the 512-file fixture and checked the resulting count and first name. In both pathname cases the shell still scans the directory 30 times. [Script and fixture definitions](../tools/bench_scripts.py)

Debian の同じ計測で、同じ入力・分岐数の `case` を用意し、固定の `u` を同じ文字だけに一致する `[u]` に替えた。ファイル名展開では512ファイルを置いたまま、全件に一致する `*.txt` と1件だけ一致する `item-000*.txt` を比較した。どちらもディレクトリを30回走査する。

| Debian workload / 処理 | Tonari | Bash |
|---|---:|---:|
| 3,000 × `case`, `src/u*.rs` | 4.435 / 5.793 | 8.733 / 9.983 |
| 3,000 × `case`, `src/[u]*.rs` | 4.614 / 5.323 | 8.751 / 10.006 |
| 30 globs, 1 of 512 names returned | 3.477 / 4.125 | 2.771 / 3.241 |
| 30 globs, all 512 names returned | 6.427 / 7.478 | 8.764 / 9.932 |

A follow-up used two directories of 512 files, changing the separator in every name and its pattern together. Each glob returned index 000. Each script made 30 expansions; the eight shell/script combinations rotated through five warm-ups and 45 measurements. For literal source spelling, Tonari took 3.853 / 5.434 ms for `item-000*.txt` and 3.134 / 4.430 for `item_000*.txt` (Bash 3.091 / 4.413 and 3.008 / 5.984). With the same patterns supplied via an unquoted variable, Tonari took 3.264 / 7.106 and 3.052 / 5.601 ms. Tonari escapes a hyphen in the accumulated literal prefix when it first encounters the star; the resulting backslash selects the generic matcher for each directory entry. The lower median with an underscore or a variable is consistent with that code path.

追加計測では512個すべてのファイル名と対応するパターンで、区切りを一緒にハイフンまたはアンダースコアに替えた。各スクリプトで30回展開し、どれも番号000の1件に一致する。各条件45回の計測で、直接書いた場合の Tonari の中央値はハイフンで 3.853 ms、アンダースコアで 3.134 ms、同じパターンを非引用の変数に入れた場合は 3.264 ms と 3.052 ms だった。ソースに直接書いたハイフンは最初の星印に達した段階でエスケープされ、各候補の照合が汎用経路に入る。

The later build avoids escaping the initial hyphen and copying every candidate. 更新後は先頭のハイフンをそのまま照合し、一致した候補だけをコピーする。[Updated glob measurements / 更新後の計測](#borrowed-glob-names)

<a id="macos-child-loader"></a>

### Loader activity inside the two external commands / 外部2コマンドのローダー内訳

On the same M1 (macOS 27.2.1 build 26B131), Xcode 27.2 Instruments recorded three separate launches each of `/bin/cat /dev/null` and `/usr/bin/printf x`. The App Launch template reports a dyld interval named *Launch Executable*, with nested *Static Initializer* and *Apply Fixups* events. The initializer row below selects the event for `libSystem.B.dylib`. Values are **median [min–max] milliseconds** from the three traces. These are instrumented standalone launches; the earlier pipeline stopwatch includes overlap between the two children. Both executables list libSystem as their only direct dylib dependency in `otool -L`.

同じ M1 上で Xcode 27.2 の Instruments を使い、実際にパイプにつなぐ2本のコマンドを個別に各3回記録した。表は中央値［最小–最大］、単位は ms。dyld の起動区間の内側に、システムライブラリの初期化やアドレスの修正が含まれる。プロファイラを付けた単独起動と、子プロセスが並行して動くパイプ全体では測定区間が異なる。

| Instruments event / 区間 | `/bin/cat` | `/usr/bin/printf` |
|---|---:|---:|
| dyld Launch Executable | 1.089 [1.080–1.183] | 0.949 [0.923–2.849] |
| Run static initializer, libSystem | 0.572 [0.563–0.668] | 0.492 [0.487–0.533] |
| Apply Fixups | 0.128 [0.113–0.134] | 0.122 [0.115–0.619] |

```sh
xcrun xctrace record --template 'App Launch' --no-prompt --output cat.trace --launch -- /bin/cat /dev/null
xcrun xctrace export --input cat.trace --xpath '/trace-toc/run[@number="1"]/data/table[@schema="dyld-activity-interval"]'
```

<a id="align-experiments"></a>

## Parent memory, pipes and delimiter search / 親シェルのメモリ・パイプ・区切り検索

On 2026-11-22, on an Apple M1 with macOS 27.2.1 and a Debian 13 arm64 VM, we compared Tonari `0e091ca`, the updated native release and GNU Bash 5.2.37. Each case used five warm-ups followed by 30 samples per shell in rotating order. The fixtures and binaries were local to each OS. The timer starts after the ready marker from a fresh, noninteractive shell and includes sourcing the script and collecting the child and its output. The driver checks stdout, stderr and exit status every time. Values are **median / p95 in milliseconds**. The Unicode IFS row uses `en_US.UTF-8` on macOS and `C.UTF-8` on Debian. Other rows use `LC_ALL=C`. [Script driver](../tools/bench_scripts.py)

同じ M1 上の macOS と Debian 13 arm64 VM で、旧 Tonari、新 Tonari、Bash 5.2.37 を順番に入れ替えながら各30回測定した。各条件の最初の5回を除き、起動済みのシェルにスクリプトを読ませて完了するまでを計時している。毎回、標準出力・標準エラー・終了値を照合した。表は中央値 / p95（ms）。絵文字の区切りだけ各 OS の UTF-8 ロケールで測った。

### Fresh shell / 通常の起動状態

| Workload / 処理 | Mac previous | Mac Tonari | Mac Bash | Debian previous | Debian Tonari | Debian Bash |
|---|---:|---:|---:|---:|---:|---:|
| 16 sequential `/usr/bin/true` | 16.540 / 16.975 | 16.449 / 17.043 | 25.659 / 26.740 | 3.172 / 3.977 | 3.179 / 3.502 | 4.380 / 4.732 |
| 16 × `$(/usr/bin/printf …)` | 18.206 / 19.130 | 18.258 / 19.060 | 28.772 / 32.272 | 4.256 / 4.630 | 3.557 / 3.918 | 5.314 / 5.796 |
| 16 × `/usr/bin/printf … \|& /bin/cat` | 29.434 / 32.600 | 21.667 / 23.309 | 33.463 / 37.443 | 5.096 / 5.351 | 5.154 / 5.570 | 6.289 / 6.829 |
| 16 × `/usr/bin/printf … \| /bin/cat` | 23.364 / 34.105 | 22.066 / 34.865 | 34.326 / 42.694 | 5.006 / 5.611 | 4.992 / 5.435 | 6.117 / 6.798 |
| 400 splits, 32 fields, `IFS=:` | 4.816 / 5.100 | 3.224 / 3.266 | 16.505 / 16.803 | 5.907 / 6.375 | 4.428 / 4.790 | 18.204 / 19.136 |
| 400 splits, 32 fields, `IFS=😀` | 7.524 / 7.880 | 3.192 / 3.381 | 18.707 / 18.946 | 8.457 / 8.802 | 4.283 / 4.508 | 21.912 / 22.381 |
| 2,000 short path trims (basename and extension) | 5.136 / 5.291 | 4.954 / 5.271 | 10.750 / 10.865 | 4.567 / 4.829 | 4.472 / 4.784 | 13.756 / 14.542 |
| 400 basename trims, 2,048-byte final component | 4.863 / 4.929 | 1.529 / 1.631 | 615.173 / 688.967 | 3.519 / 3.677 | 1.445 / 1.510 | 821.893 / 827.673 |
| 2,000 lines via `IFS= read -r` | 6.067 / 6.161 | 5.993 / 6.102 | 9.528 / 9.765 | 4.955 / 5.247 | 4.924 / 5.175 | 10.033 / 10.368 |

### Shell holding a 16 MiB variable / 16 MiB の変数を保持した状態

The driver fills a private, unexported shell variable before the ready marker. Its contents stay out of the child process environment. This deliberately increases parent memory to distinguish process creation and session copying from the work done by the launched program. The pipe workloads start 32 real external processes per sample. [Subshell implementation](../src/subshell.rs)

開始合図の前に未エクスポートのシェル変数を16 MiBのデータで埋める。変数を用意する時間は計測外で、起動する外部コマンドの環境にも含めない。親のメモリ量に依存するコストを見るための条件である。パイプの項目では1サンプルにつき外部プロセスを32個起動する。

| Workload / 処理 | Mac previous | Mac Tonari | Mac Bash | Debian previous | Debian Tonari | Debian Bash |
|---|---:|---:|---:|---:|---:|---:|
| 16 × `$(/usr/bin/printf …)` | 29.121 / 31.489 | 19.100 / 20.138 | 29.923 / 35.012 | 32.208 / 33.367 | 3.903 / 4.349 | 5.899 / 6.490 |
| 16 × `/usr/bin/printf … \|& /bin/cat` | 30.251 / 31.605 | 22.500 / 24.389 | 34.495 / 37.449 | 5.647 / 5.903 | 5.404 / 6.223 | 6.855 / 7.652 |
| 64 × `$(printf …)` | 31.379 / 38.031 | 0.954 / 0.991 | 45.333 / 47.300 | 73.942 / 80.318 | 0.422 / 0.547 | 14.949 / 15.185 |
| 16 × `$(printf v; printf …)` | 60.884 / 64.197 | 9.622 / 11.125 | 12.303 / 12.623 | 28.288 / 29.697 | 2.693 / 2.765 | 4.162 / 4.370 |

The ordinary Debian launch and plain pipe controls changed little. For `|&` with a fresh Debian shell, the new median was 5.154 ms versus 5.096 ms previously and 6.289 ms for Bash. With the larger variable the median improved, but its p95 rose from 5.903 to 6.223 ms. On macOS the fresh-shell median for `|&` fell from 29.434 to 21.667 ms. The binaries measured 836,336 bytes on macOS and 987,496 bytes on Linux (static musl with packed relative relocations). [Design and syscall counts](engineering-notes.md)

Debian の通常の連続起動と `|` の差は小さい。変数を追加しない場合の `|&` は旧版 5.096 ms、新版 5.154 ms、Bash 6.289 ms で、2/3 目標に届いていない。大きな変数がある場合は中央値が改善したものの p95 は 5.903 ms から 6.223 ms になった。Mac の通常状態の `|&` は 29.434 ms から 21.667 ms に短縮した。単一実行ファイルは macOS が 836,336 バイト、Linux が 987,496 バイト。

```sh
python3 tools/bench_scripts.py /path/to/tonari --previous /path/to/previous --bash /path/to/bash --timing started --runs 30 --case external --case external-substitutions --case merged-pipeline --case pipeline --case field-split --case field-split-unicode --case strings --case long-trim --case read-lines
python3 tools/bench_scripts.py /path/to/tonari --previous /path/to/previous --bash /path/to/bash --timing started --runs 30 --state-mib 16 --case external-substitutions --case merged-pipeline --case substitutions --case compound-substitutions
```

<a id="capture-and-spawn"></a>

## Command substitution, process launch and patterns / コマンド置換・プロセス起動・パターン

On 2026-11-22 an Apple M1 ran macOS 27.2.1 natively and Debian 13 arm64 in a VM. We rotated the previous release (`dbde5fe`), the updated release and GNU Bash 5.2.37. Each condition used five warm-ups, then 30 measured runs on macOS or 250 on Debian. The temporary home, scripts, fixtures and executables were on each OS's local filesystem. All shells used `LC_ALL=C`, warm caches and disabled startup files. Every run checked stdout, stderr and exit status. Tables show **median / p95 in milliseconds**. Whole spans launch through exit. Started begins after the ready marker and includes sourcing the script and collecting the result. [Script driver](../tools/bench_scripts.py)

2026-11-22、M1 のネイティブ macOS と同じマシン上の Debian 13 arm64 VM で、旧版・新版・Bash 5.2.37 を交互に実行した。各条件で5回ウォームアップした後、Mac は30回、Debian は250回測定した。各 OS のローカルディスクと温まったキャッシュを使い、出力・標準エラー・終了値を毎回確認している。表は中央値 / p95（ms）。Whole は起動から終了まで、Started は起動済みシェルへ実行許可を送ってからスクリプトを読み込み、終了結果を受け取るまで。

### macOS arm64

| Workload / 処理 | Timing / 区間 | Previous | Tonari | Bash |
|---|---|---:|---:|---:|
| 64 × `$(printf …)` | Whole | 45.225 / 57.215 | 4.391 / 6.480 | 59.866 / 74.905 |
| 64 × `$(printf …)` | Started | 44.217 / 56.791 | 0.695 / 1.542 | 52.581 / 65.089 |
| 16 × `$(/usr/bin/printf …)` | Whole | 35.486 / 51.407 | 25.173 / 34.495 | 43.085 / 53.650 |
| 16 × `$(/usr/bin/printf …)` | Started | 32.277 / 46.950 | 21.006 / 28.854 | 35.450 / 48.887 |
| 1,000 × `[[ =~ ]]` | Whole | 12.054 / 14.025 | 6.570 / 8.419 | 15.664 / 19.997 |
| 1,000 × `[[ =~ ]]` | Started | 7.819 / 9.031 | 2.611 / 3.720 | 8.310 / 9.527 |
| 30 × `set -- fixtures/*.txt` (512 files) | Whole | 31.911 / 48.623 | 17.759 / 21.911 | 1148.808 / 1662.967 |
| 30 × `set -- fixtures/*.txt` (512 files) | Started | 28.573 / 40.128 | 14.095 / 18.297 | 1162.199 / 1529.108 |
| 2,000 basename / extension trims | Whole | 8.890 / 9.811 | 9.094 / 10.132 | 18.058 / 19.634 |
| 2,000 basename / extension trims | Started | 5.227 / 5.812 | 5.436 / 5.821 | 11.286 / 13.308 |

### Debian arm64

| Workload / 処理 | Timing / 区間 | Previous | Tonari | Bash | Direct C |
|---|---|---:|---:|---:|---:|
| 16 × `/usr/bin/true` | Whole | 3.774 / 5.269 | 3.749 / 5.221 | 5.391 / 7.330 | 3.438 / 4.471 |
| 16 × `/usr/bin/true` | Started | 3.659 / 6.302 | 3.621 / 5.071 | 5.031 / 7.347 | 3.503 / 5.106 |
| 32 exports, 16 × `/usr/bin/printenv` | Whole | 5.095 / 7.201 | 4.733 / 8.043 | 6.573 / 11.040 | — |
| 32 exports, 16 × `/usr/bin/printenv` | Started | 4.448 / 7.569 | 4.191 / 7.561 | 5.538 / 8.930 | — |

The native C control was built with Alpine musl and used the same pipes, environment and ready protocol as Tonari. It directly launches `/usr/bin/true` 16 times and waits for each. In the started-shell run the C control also exceeded two-thirds of Bash's median. A loop with a fixed executable bounds what we can save in the shell on this machine. With 32 exports, the started-shell median fell from 4.448 to 4.191 ms. The whole-script p95 rose from 7.201 to 8.043 ms. [Native control](../tools/bench_spawn.c)

C の対照は Alpine の musl でビルドし、同じパイプ・環境・開始合図を使った。起動後の計測では C で直接起動して毎回終了を待っても Bash の中央値の 2/3 を超えた。ここでは実行ファイルと待ち方が同じなので、シェル内部で短縮できる時間は限られる。32変数を export し、子が値を受け取るケースでは起動後の中央値が 4.448 ms から 4.191 ms に短縮した。起動込みの p95 は 7.201 ms から 8.043 ms に増えた。

The macOS release was 836,336 bytes, up from 819,776. The Linux static PIE was 987,496 bytes with packed relative relocations. The ordinary link of the same source was 1,053,032 bytes. Packing produced an ELF `.relr.dyn` section, avoided the extra file padding and retained the single-executable layout. Debian and Ubuntu both ran the packed binary through the shell test suite. [Linux release recipe](#linux-arm64-static-pie)

macOS 版は 819,776 バイトから 836,336 バイトになった。Linux arm64 静的 PIE は相対再配置情報を圧縮して 987,496 バイト。同じソースの通常リンクで観測した 1,053,032 バイトには、セグメント境界のパディングも含まれていた。圧縮後の単一バイナリは Debian と Ubuntu でテストした。

```sh
# Build the native control with the Alpine musl compiler for the Linux run.
cc -Os -static-pie tools/bench_spawn.c -o /tmp/bench-spawn
python3 tools/bench_scripts.py /path/to/tonari --previous /path/to/previous --bash /bin/bash --spawn-control /tmp/bench-spawn --case external --case external-env --runs 250
python3 tools/bench_scripts.py /path/to/tonari --previous /path/to/previous --bash /path/to/bash-5.2.37 --case substitutions --case external-substitutions --case regex --case glob --case strings --runs 30
```

<a id="script-execution"></a>

## Running shell scripts / シェルスクリプトの実行

Each named script ran in two modes. Whole-script timing spans the Python launch request through child exit. In the started-shell mode, the driver first waits for a ready marker from a fresh noninteractive shell. It then starts the clock, releases the shell from a builtin read, and sources the same file. That interval includes opening, parsing, executing the script and collecting its result. Both modes verify stdout, stderr and exit status every time. [Reproducible scripts and driver](../tools/bench_scripts.py)

同じスクリプトを、ファイル名を渡して起動する場合と、起動済みのシェルで source する場合で測った。後者は準備完了を受け取ってから計時を始め、ファイルの読み込み・解析・実行・終了の確認までを含む。各回で出力と終了値を照合した。

The Apple M1 ran native macOS and a Debian 13 arm64 VM. Each host ran locally stored release binaries and fixtures, GNU Bash 5.2.37, a temporary home, `LC_ALL=C` and warm filesystem caches. The driver rotated the updated Tonari, Bash and Tonari `903f975` for five warm-ups and 30 measured runs per case and mode. Cells report median / nearest-rank p95 in milliseconds.

M1 のネイティブ macOS と Debian 13 arm64 の VM で、各 OS のローカルファイルシステムにバイナリと入力を置いた。各条件で旧版・新版・Bash 5.2.37 の起動順を入れ替え、5回のウォームアップ後に各30回計測した。表は中央値 / 95 パーセンタイル（ms）。

### Script timings on macOS 27.2.1 arm64

| Script / 処理 | Whole Tonari | Whole Bash | Started Tonari | Started Bash |
|---|---:|---:|---:|---:|
| 10,000 integer additions | 13.838 / 19.157 | 21.354 / 23.313 | 10.122 / 11.643 | 14.787 / 15.288 |
| 4,000 function calls with local variables | 13.034 / 14.418 | 23.487 / 25.129 | 9.593 / 10.248 | 16.820 / 17.338 |
| 2,000 basename and extension trims | 8.996 / 9.423 | 17.680 / 19.701 | 5.137 / 5.654 | 11.168 / 12.381 |
| 2,000 lines via `IFS= read -r` | 10.315 / 15.211 | 17.618 / 34.060 | 6.679 / 9.624 | 10.713 / 13.918 |
| 64 builtin command substitutions | 44.078 / 45.762 | 58.038 / 63.804 | 40.756 / 44.604 | 52.720 / 57.455 |
| 16 sequential `/usr/bin/true` calls | 23.576 / 25.424 | 39.243 / 41.398 | 20.342 / 23.535 | 33.466 / 40.545 |

### Script timings on Debian 13 arm64

| Script / 処理 | Whole Tonari | Whole Bash | Started Tonari | Started Bash |
|---|---:|---:|---:|---:|
| 10,000 integer additions | 10.233 / 11.905 | 23.842 / 24.354 | 9.408 / 10.483 | 23.417 / 25.234 |
| 4,000 function calls with local variables | 12.116 / 13.933 | 24.925 / 25.676 | 10.228 / 12.063 | 24.232 / 27.205 |
| 2,000 basename and extension trims | 5.232 / 6.933 | 14.748 / 15.521 | 4.929 / 5.559 | 14.299 / 15.117 |
| 2,000 lines via `IFS= read -r` | 5.360 / 6.003 | 11.053 / 12.477 | 5.249 / 6.129 | 10.609 / 11.415 |
| 64 builtin command substitutions | 8.562 / 9.853 | 14.691 / 15.467 | 8.228 / 9.209 | 14.096 / 16.344 |
| 16 sequential `/usr/bin/true` calls | 3.628 / 3.966 | 5.176 / 5.939 | 3.302 / 4.151 | 4.604 / 5.069 |

The previous M1 build took 13.837 ms median on the started-shell string workload. The updated build took 5.137 ms, versus 11.168 ms for Bash. The 64 command substitutions on that host still took over two-thirds of Bash's time in both timing modes. The selected fast path kept the release binaries at 819,776 bytes on macOS and 987,496 bytes for static arm64 musl. [Engineering notes](engineering-notes.md)

M1 で起動後にパスを加工する処理は、変更前 13.837 ms、変更後 5.137 ms、Bash 11.168 ms だった。M1 のコマンド置換64回は起動込み・起動後ともに Bash の所要時間の 2/3 を超えている。

A separate 50-run check loaded the real nvm 0.40.5 with `--no-use` from an empty `NVM_DIR` and verified the resulting function definition. Time includes shell startup.

実際の nvm 0.40.5 を空の `NVM_DIR` から読み込み、関数が定義されたことを確認した。起動を含む各50回の値。

| Host | Tonari | Bash |
|---|---:|---:|
| macOS 27.2.1 arm64 | 6.013 / 6.953 | 12.385 / 12.997 |
| Debian 13 arm64 | 4.502 / 5.065 | 7.620 / 8.755 |

```sh
python3 tools/bench_scripts.py target/release/tonari --bash /path/to/bash --runs 30
python3 tools/bench_scripts.py target/release/tonari --bash /path/to/bash --previous /path/to/old/tonari --case strings
python3 tools/bench.py target/release/tonari --bash /path/to/bash --case nvm --nvm-script /path/to/nvm.sh --runs 50
```

## Integrated release build / 統合リリースビルド

Measured on 2026-11-22, after process substitution, shell command hashing, parameter modifiers, and parser allocation changes. The source subtree is `527055de2275e45b0ef7c5a83bcb72d826a96e94`. From a checkout, run `git rev-parse HEAD:src` to compare. The harness is blob `1f7f36916222e276727e0cdd8802381c9e15fdf1`. Build flags, hardware, reference binaries and workloads match the interactive-shell milestone below. Each workload had five warm-ups and 300 rotated samples per shell, with 100 measured for nvm. Time cells are **median / p95 in milliseconds**, ratio cells are the two corresponding Tonari/Bash ratios.

プロセス置換、PATH 検索キャッシュ、追加のパラメータ展開とパーサーのメモリ確保改善を含む統合版を、下記マイルストーンと同一条件で測定しました。各5回のウォームアップ後、起動順を入れ替えて各300回、nvm は各100回計測しました。時間は **中央値 / p95（ミリ秒）**、比はそれぞれの統計量を Bash で割ったものです。

### Debian 13 arm64

| Metric / 項目 | Tonari | GNU Bash 5.2.37 | Tonari/Bash |
|---|---:|---:|---:|
| First prompt / プロンプト | 0.623 / 0.847 | 0.969 / 1.360 | 0.643 / 0.623 |
| Exec to prompt / exec 以降 | 0.334 / 0.462 | 0.681 / 0.967 | 0.490 / 0.477 |
| `-c ':'` | 0.196 / 0.252 | 0.418 / 0.566 | 0.468 / 0.446 |
| One external / 外部1個 | 0.303 / 0.384 | 0.526 / 0.642 | 0.576 / 0.598 |
| Pipeline / パイプ | 0.542 / 0.672 | 0.839 / 1.057 | 0.646 / 0.636 |
| Boolean builtins / 真偽値 | 0.194 / 0.247 | 0.414 / 0.510 | 0.467 / 0.485 |
| 100 redirects / リダイレクト100回 | 0.451 / 0.563 | 0.886 / 1.066 | 0.510 / 0.529 |
| Session builtins / セッション | 0.219 / 0.279 | 0.429 / 0.511 | 0.510 / 0.546 |
| 16 external programs / 外部16個 | 3.396 / 4.778 | 4.930 / 7.573 | 0.689 / 0.631 |
| 1,000 loop iterations / ループ1,000回 | 0.914 / 1.135 | 2.338 / 2.934 | 0.391 / 0.387 |
| nvm 0.40.5 `--no-use` | 4.377 / 5.444 | 7.584 / 9.600 | 0.577 / 0.567 |

### macOS 27.2.1 arm64

| Metric / 項目 | Tonari | GNU Bash 5.2.37 | Apple Bash 3.2.57 | Tonari/5.2.37 | Tonari/3.2.57 |
|---|---:|---:|---:|---:|---:|
| First prompt / プロンプト | 4.806 / 5.926 | 7.906 / 9.752 | 5.573 / 6.818 | 0.608 / 0.608 | 0.862 / 0.869 |
| Exec to prompt / exec 以降 | 3.236 / 4.070 | 6.443 / 8.295 | 4.049 / 5.072 | 0.502 / 0.491 | 0.799 / 0.802 |
| `-c ':'` | 2.587 / 3.195 | 5.654 / 7.148 | 3.248 / 4.356 | 0.458 / 0.447 | 0.796 / 0.733 |
| One external / 外部1個 | 3.892 / 5.351 | 7.165 / 9.058 | 4.640 / 6.127 | 0.543 / 0.591 | 0.839 / 0.873 |
| Pipeline / パイプ | 4.332 / 5.894 | 8.450 / 10.715 | 5.819 / 7.435 | 0.513 / 0.550 | 0.744 / 0.793 |
| Boolean builtins / 真偽値 | 2.693 / 3.928 | 5.701 / 7.212 | 3.293 / 4.339 | 0.472 / 0.545 | 0.818 / 0.905 |
| 100 redirects / リダイレクト100回 | 3.744 / 5.045 | 7.028 / 8.447 | 4.627 / 5.960 | 0.533 / 0.597 | 0.809 / 0.846 |
| Session builtins / セッション | 2.779 / 4.120 | 5.894 / 8.271 | 3.370 / 5.158 | 0.472 / 0.498 | 0.825 / 0.799 |
| 16 external programs / 外部16個 | 22.234 / 31.298 | 37.592 / 46.769 | 34.522 / 43.780 | 0.591 / 0.669 | 0.644 / 0.715 |
| 1,000 loop iterations / ループ1,000回 | 3.619 / 4.600 | 7.303 / 9.829 | 5.559 / 7.454 | 0.496 / 0.468 | 0.651 / 0.617 |
| nvm 0.40.5 `--no-use` | 5.907 / 7.854 | 12.068 / 14.147 | 9.494 / 11.518 | 0.489 / 0.555 | 0.622 / 0.682 |

Against GNU Bash 5.2.37, every macOS median meets the 2/3 target. Debian meets it on every case except 16 consecutive external commands, at 0.689. In this build nvm loads in 4.377 ms on Debian, ratio 0.577. Against Apple’s system Bash 3.2.57, every Tonari median is faster and the 16-external series, arithmetic loop and nvm meet 2/3. Direct single `/usr/bin/true` launch was 0.210 / 0.257 ms on Debian and 1.174 / 1.888 ms on macOS.

GNU Bash 5.2.37 比の中央値は、macOS では全項目が 2/3 以下、Debian では外部16個（0.689）以外が 2/3 以下でした。Debian の nvm 読み込みは 4.377 ms、Bash 比 0.577 です。Apple 同梱の Bash 3.2.57 と比べても中央値は全項目で短く、外部16個・算術ループ・nvm が 2/3 以下でした。`/usr/bin/true` 一つの直接起動は Debian が 0.210 / 0.257 ms、macOS が 1.174 / 1.888 ms です。

| Host / ホスト | Tonari (bytes) | GNU Bash 5.2.37 | Apple Bash 3.2.57 |
|---|---:|---:|---:|
| Debian 13 arm64 | 987,496 | 1,412,096 | — |
| macOS 27.2.1 | 819,760 | 1,119,952 | 1,961,872 universal / 667,584 arm64e slice |

The measured Tonari executables have SHA-256 `09e9f4e0ce62a47cb916a3f476d5abae4c360019a8a894f6e2769858779c7c52` on Linux and `96bc503b5575fac344da3d6cdb17e335d3ef27533dc022a286028723075b86fb` on macOS.

A separate 300-sample rotation timed a persistent C launcher as well as the Python control for 16 child processes. C uses the same libc as Tonari; its own startup is outside the clock. The [control methodology](#starting-16-real-child-processes--外部16プロセスの直接起動) gives the exact timing boundaries.

外部16個の再計測では、同じ libc の常駐 C プロセスも加えて各300回交互に測りました。C 版の計時区間には親自身の起動は含まれません。

| Host / ホスト | Tonari | GNU Bash 5.2.37 | Apple Bash 3.2.57 | Direct C | Direct Python |
|---|---:|---:|---:|---:|---:|
| Debian 13 arm64 | 3.338 / 4.148 | 4.845 / 6.399 | — | 3.062 / 4.091 | 3.454 / 4.693 |
| macOS 27.2.1 | 21.912 / 28.357 | 37.052 / 45.151 | 34.643 / 42.971 | 19.007 / 24.170 | 19.260 / 23.717 |

<a id="first-key-history"></a>

## First keystroke with shared history / 共有履歴と最初のキー入力

On an Apple M1 running macOS 27.2.1, each sample launched the native release build of `76cc5f1` in a fresh PTY and a temporary home with `--noprofile --norc`, `TERM=xterm-256color` and `PS1='tonari$ '`. After reading the initial prompt, the driver timed writing `z` until reading the redrawn `tonari$ z`. Each journal contained 31-byte ASCII rows of the form `1\t1\t0\t/tmp\tprintf entry-000000\n`, with actual tabs and a newline and a six-digit counter starting at zero. No row matched the prefix. Sizes rotated between launches, with three warm-ups then 30 samples per size. p95 uses the nearest rank.

| Journal entries / 履歴件数 | Bytes | Median (ms) | p95 (ms) |
|---:|---:|---:|---:|
| 0 | 0 | 0.063 | 0.091 |
| 1,000 | 31,000 | 0.301 | 0.363 |
| 100,000 | 3,100,000 | 20.635 | 21.060 |

macOS 27.2.1 の M1 で、各回新しい疑似端末と一時ホームを使いました。起動済みのプロンプトに最初の `z` を送ってから、その文字が再描画されるまでを測っています。初回の履歴読み込みと、一致する候補がない場合の検索を含みます。履歴件数を入れ替え、各条件3回のウォームアップ後に30回計測しました。

### Input-priority history refresh / 履歴読み込み中のキー応答

We reran the preceding warm-cache M1 test with the old and updated releases and the same journals. Three warm-ups and 30 measured runs rotated through the builds, entry counts and actions. Immediately after observing the first character, the PTY driver sent Tab to complete the sole command `zcomplete`, or Enter to run `:` and return to the next prompt. A separate run sent `p` and waited for the newest matching history suggestion to become visible. Each cell is **median / p95 in milliseconds**. [Reproducible harness](../tools/bench_history.py)

同じ M1 と履歴で旧版・新版を交互に起動しました。各条件3回のウォームアップ後に30回計測しています。最初の一文字を読み取った直後に Tab でコマンド名を補完するか、Enter で `:` を実行して次のプロンプトを待ちました。別の試行で `p` を入力してから履歴候補そのものが表示されるまでも測りました。

| Entries / 件数 | Interval / 計測区間 | Previous | Updated |
|---:|---|---:|---:|
| 0 | First `z` → redraw | 0.067 / 0.086 | 0.029 / 0.041 |
| 1,000 | First `z` → redraw | 0.300 / 0.345 | 0.024 / 0.038 |
| 100,000 | First `z` → redraw | 20.499 / 21.161 | 0.036 / 0.050 |
| 100,000 | Tab → completed word | 0.355 / 0.399 | 0.090 / 0.167 |
| 100,000 | First `z` → completed word after Tab | 20.858 / 21.512 | 0.132 / 0.207 |
| 100,000 | Enter → next prompt | 0.299 / 0.352 | 0.191 / 0.236 |
| 100,000 | First `:` → next prompt after Enter | 20.953 / 21.982 | 0.218 / 0.271 |
| 100,000 | First `p` → visible history suggestion | 20.270 / 21.711 | 12.448 / 13.258 |

Repeat with `python3 tools/bench_history.py /path/to/previous/tonari target/release/tonari`. Both macOS arm64 executables were 819,760 bytes.

<a id="completion-latency"></a>

## Tab followed by typing / Tab 直後の打鍵

Each fresh PTY received a prefix, then Tab and `@` in a single write. The timer stopped when the PTY delivered `@`. A full redraw outside the timed interval verified the line ended in `item-0@`. One directory contained 10,000 executable files named `item-00000.dat` through `item-09999.dat` and was the only directory on PATH. The completion cases used an empty history and an rc file registering `complete -f demo`. Caches were warm. The builds rotated through three warm-ups and 30 measured sessions per case. All times are **median / p95 milliseconds**, with nearest-rank p95. [Benchmark driver](../tools/bench_completion.py)

各回新しい疑似端末を開き、入力済みの文字列に続けて Tab と `@` を同時に送った。`@` が端末に返るまでを測り、計測後に行を再表示して、補完した文字列の後ろに `@` が入ったことを確認した。一つのディレクトリに実行可能ファイル1万個を用意し、PATH にもそのディレクトリだけを指定した。各条件3回のウォームアップ後、順番を入れ替えながら各30回計測した。表示値は中央値 / 95 パーセンタイル（ms）。

| Host / ホスト | Tab case / 対象 | Tonari `c23b986` | Updated / 変更後 | GNU Bash 5.2.37 |
|---|---|---:|---:|---:|
| macOS M1 | File | 23.541 / 24.566 | 5.306 / 5.775 | 10.466 / 11.204 |
| macOS M1 | Registered `complete -f` | 36.043 / 37.955 | 5.316 / 5.622 | 11.241 / 11.681 |
| macOS M1 | Command on PATH | 22.024 / 23.707 | 5.160 / 5.539 | 159.168 / 162.314 |
| Debian 13 arm64 | File | 15.485 / 17.599 | 2.165 / 2.345 | 4.603 / 4.907 |
| Debian 13 arm64 | Registered `complete -f` | 22.118 / 23.763 | 2.125 / 2.287 | 5.932 / 6.718 |
| Debian 13 arm64 | Command on PATH | 14.892 / 16.178 | 1.919 / 2.115 | 66.534 / 70.168 |

A separate Tonari-only run started after loading 100,000 journal entries. The PTY sent one character per redraw for a prefix matching the newest entry (390 keystrokes) and a prefix with no match (330 keystrokes including UTF-8). The oldest-entry case measured the same keystroke twice, first to the appearance of the typed character and then to its suggestion. These timings end at the PTY and exclude terminal-emulator rendering and display refresh.

履歴候補の計測では10万件の読み込みを終えてから、一文字が再描画されるたびに次の文字を送った。最新履歴に一致する390打鍵と、日本語を含み候補がない330打鍵を集計した。最古の履歴だけに一致する試行は、同じ打鍵から入力文字と履歴候補がそれぞれ返るまでを測定した。計測の終点は疑似端末の出力で、端末アプリの描画やディスプレイの更新時間は含まない。

| Host / ホスト | Interval / 計測区間 | Tonari `c23b986` | Updated / 変更後 |
|---|---|---:|---:|
| macOS M1 | Keystroke, newest match | 0.013 / 0.027 | 0.012 / 0.023 |
| macOS M1 | Keystroke, no match | 0.269 / 0.384 | 0.013 / 0.026 |
| macOS M1 | Oldest match, typed character | 0.378 / 0.410 | 0.015 / 0.047 |
| macOS M1 | Oldest match, visible hint | 0.381 / 0.424 | 0.682 / 0.852 |
| Debian 13 arm64 | Keystroke, newest match | 0.061 / 0.094 | 0.060 / 0.086 |
| Debian 13 arm64 | Keystroke, no match | 0.269 / 0.335 | 0.060 / 0.258 |
| Debian 13 arm64 | Oldest match, typed character | 0.269 / 0.331 | 0.231 / 0.273 |
| Debian 13 arm64 | Oldest match, visible hint | 0.276 / 0.338 | 0.263 / 0.305 |

The M1 ran macOS 27.2.1 natively and Debian 13 arm64 in a Linux VM with the fixture on the VM filesystem. The updated release executables were 819,776 bytes on macOS (16 additional bytes) and 987,496 bytes on Debian (static musl). [Implementation notes](engineering-notes.md)

M1 の macOS 27.2.1 と、その上の Linux VM で動く Debian 13 arm64 で計測した。Debian のテストデータは VM 内に作成した。変更後の実行ファイルは macOS が 819,776 バイト（16 バイト増）、Debian の静的 musl 版が 987,496 バイト（同サイズ）。

```sh
python3 tools/bench_completion.py /path/to/previous/tonari target/release/tonari --bash /path/to/bash
```

<a id="completion-listing"></a>

### Second Tab and full candidate list / 2回目の Tab と候補一覧

In a fresh PTY, the driver typed the full common prefix and pressed Tab once. After the shell acknowledged it, the driver sent a second Tab and `@` together. It timed the interval to the echoed `@`, then verified that every expected filename had arrived and that the editable line still ended in `@`. For full output at 10,000 entries, Bash ran with Readline's `completion-query-items` set to zero and `page-completions` off. Tonari used its default listing. Each shell ran three warm-ups and 30 measured sessions with warm local filesystems, alternating shell order. These are PTY timings, in milliseconds, for Tonari `130ecd8` and GNU Bash 5.2.37.

共通部分をすべて入力して最初の Tab を押し、その応答後に2回目の Tab と `@` を一緒に送った。全候補の後に `@` が返るまでを計り、ファイル名の集合と入力行を検証した。1万件を最後まで出力できるよう、Bash は件数確認とページ送りを無効にし、Tonari は既定設定で測った。各条件は3回のウォームアップ後に各30回。端末アプリの描画時間は含まない。

| Host / ホスト | Files / 件数 | Tonari median / p95 | Bash median / p95 |
|---|---:|---:|---:|
| macOS M1 | 10 | 0.068 / 0.108 | 0.097 / 0.127 |
| macOS M1 | 10,000 | 7.954 / 8.559 | 34.246 / 36.265 |
| Debian 13 arm64 | 10 | 0.088 / 0.101 | 0.101 / 0.141 |
| Debian 13 arm64 | 10,000 | 5.938 / 6.576 | 27.616 / 31.348 |

```sh
python3 tools/bench_completion.py target/release/tonari --bash /path/to/bash --listing
```

## Interactive shell milestone / 対話シェル統合版

Source tree `119e729ae01cef7d8d0883fdd92bb5fbd0bf447f`, measured on 2026-11-22. The harness is Git blob `1f7f36916222e276727e0cdd8802381c9e15fdf1`. Both arm64 release builds use Rust 1.96.1, native CPU tuning, `opt-level=s`, fat LTO, stripped symbols and one codegen unit. The Linux distribution build statically links musl 1.2.6; its host was Debian 13 userspace on a Linux 6.11.11 VM on Apple M1. The macOS run used the same M1 with macOS 27.2.1. All shells received `--noprofile --norc`, a temporary home, a fixed prompt, and used their normal interactive editor. Cases had five warm-ups and 300 measured samples per shell in rotating order, except nvm (100). Each time cell is **median / p95 in milliseconds**. Each ratio cell is **median / p95**, divided by the corresponding Bash statistic.

2026-11-22、上記の同一ソースを Apple M1 の macOS と Linux VM で計測しました。Rust 1.96.1、CPU ネイティブ最適化、`s`、fat LTO、strip、codegen unit 一つを使用し、Linux 版は musl 1.2.6 を静的リンクしています。どのシェルも設定ファイルを無効にし、一時ホーム・同一のプロンプト・通常の対話エディターで起動しました。ウォームアップ5回後、各条件・各シェルを順番を入れ替えながら300回、nvm は100回測定しました。時間は **中央値 / p95（ミリ秒）**、比は各々を同じ統計量の Bash で割った値です。

### Debian 13 arm64 · GNU Bash 5.2.37

| Metric / 項目 | Tonari | GNU Bash | Tonari/Bash |
|---|---:|---:|---:|
| First prompt / プロンプト | 0.685 / 1.034 | 1.108 / 1.492 | 0.618 / 0.693 |
| Exec to prompt / exec 以降 | 0.362 / 0.504 | 0.776 / 1.088 | 0.466 / 0.464 |
| `-c ':'` | 0.188 / 0.229 | 0.416 / 0.500 | 0.451 / 0.458 |
| One external / 外部1個 | 0.308 / 0.403 | 0.550 / 0.720 | 0.560 / 0.561 |
| Pipeline / パイプ | 0.563 / 0.704 | 0.917 / 1.099 | 0.614 / 0.641 |
| Boolean builtins / 真偽値 | 0.194 / 0.243 | 0.431 / 0.515 | 0.449 / 0.472 |
| 100 redirects / リダイレクト100回 | 0.450 / 0.522 | 0.894 / 1.024 | 0.503 / 0.510 |
| Session builtins / セッション | 0.220 / 0.285 | 0.447 / 0.562 | 0.493 / 0.507 |
| 16 external programs / 外部16個 | 3.314 / 3.707 | 4.820 / 5.441 | 0.688 / 0.681 |
| 1,000 loop iterations / ループ1,000回 | 0.981 / 1.090 | 2.295 / 2.555 | 0.427 / 0.427 |
| nvm 0.40.5 `--no-use` | 5.482 / 10.953 | 8.179 / 15.695 | 0.670 / 0.698 |

Direct `/usr/bin/true` measured 0.208 / 0.246 ms. Tonari was 987,496 bytes, Bash was 1,412,096. Two medians exceeded 2/3 of Bash elapsed time, the 16-external-command series at 0.688 and nvm at 0.670. The overall prompt met the median target; its p95 ratio was 0.693.

`/usr/bin/true` 直接起動は 0.208 / 0.246 ms。サイズは Tonari 987,496 バイト、Bash 1,412,096 バイト。中央値で 2/3 を超えたのは外部16個の 0.688 と nvm の 0.670 です。プロンプト表示は中央値が目標範囲で、p95 の比は 0.693 でした。

### macOS 27.2.1 arm64 · GNU Bash 5.2.37 and system Bash 3.2.57

| Metric / 項目 | Tonari | GNU Bash 5.2.37 | System Bash 3.2.57 | Tonari/5.2.37 | Tonari/3.2.57 |
|---|---:|---:|---:|---:|---:|
| First prompt / プロンプト | 4.572 / 5.217 | 7.588 / 8.403 | 5.409 / 6.110 | 0.603 / 0.621 | 0.845 / 0.854 |
| Exec to prompt / exec 以降 | 3.071 / 3.565 | 6.156 / 6.845 | 3.938 / 4.468 | 0.499 / 0.521 | 0.780 / 0.798 |
| `-c ':'` | 2.707 / 3.124 | 5.658 / 6.339 | 3.160 / 3.699 | 0.478 / 0.493 | 0.857 / 0.845 |
| One external / 外部1個 | 3.356 / 3.892 | 6.256 / 7.039 | 3.841 / 4.554 | 0.537 / 0.553 | 0.874 / 0.855 |
| Pipeline / パイプ | 3.872 / 5.596 | 7.719 / 9.175 | 5.166 / 7.047 | 0.502 / 0.610 | 0.750 / 0.794 |
| Boolean builtins / 真偽値 | 2.671 / 6.006 | 5.755 / 10.886 | 3.258 / 7.529 | 0.464 / 0.552 | 0.820 / 0.798 |
| 100 redirects / リダイレクト100回 | 3.968 / 6.639 | 7.560 / 11.709 | 4.869 / 7.432 | 0.525 / 0.567 | 0.815 / 0.893 |
| Session builtins / セッション | 2.561 / 2.985 | 5.467 / 6.313 | 3.022 / 3.708 | 0.468 / 0.473 | 0.847 / 0.805 |
| 16 external programs / 外部16個 | 21.085 / 32.224 | 34.903 / 51.203 | 32.256 / 51.388 | 0.604 / 0.629 | 0.654 / 0.627 |
| 1,000 loop iterations / ループ1,000回 | 3.503 / 5.261 | 7.213 / 10.757 | 5.408 / 8.037 | 0.486 / 0.489 | 0.648 / 0.655 |
| nvm 0.40.5 `--no-use` | 5.616 / 6.010 | 11.787 / 12.582 | 9.327 / 9.944 | 0.476 / 0.478 | 0.602 / 0.604 |

Direct `/usr/bin/true` measured 1.200 / 1.865 ms. Tonari was 770,096 bytes. Native GNU Bash 5.2.37 was 1,119,952 bytes. Apple’s system Bash was 1,961,872 bytes including three architecture slices, with 667,584 bytes in the arm64e slice. Every measured Tonari median fell within 2/3 of native GNU Bash 5.2.37. Against system Bash, the 16-external series, the 1,000-iteration loop and nvm met that threshold. Every other median was faster than system Bash and above the target.

`/usr/bin/true` 直接起動は 1.200 / 1.865 ms。サイズは Tonari 770,096 バイト、ネイティブの GNU Bash 5.2.37 が 1,119,952 バイト、OS 同梱 Bash は3アーキテクチャ合計 1,961,872 バイト（arm64e 部分 667,584 バイト）です。GNU Bash 5.2.37 比では全項目の中央値が 2/3 以下でした。OS 同梱版と比べて 2/3 以下になったのは外部16個・ループ1,000回・nvm で、それ以外の中央値も同梱版より速く、目標には届きませんでした。

### Starting 16 real child processes / 外部16プロセスの直接起動

A separate 300-sample run added a persistent native C parent. It timed 16 calls to `posix_spawn` on `/usr/bin/true`, each followed by a blocking `waitpid`, using `CLOCK_MONOTONIC` inside the parent. The C process inherited the same environment and configured `/dev/null` once before timing. It used the same musl libc as Tonari on Linux and libSystem on macOS. The Python harness rotated the four launch paths, adding system Bash as a fifth on macOS. The C parent’s own startup and communication with the harness were outside the timer. The shell cases include their own startup. These are empirical controls for this workload.

別計測では、常駐する C の親プロセスから `/usr/bin/true` を16回、`posix_spawn` と `waitpid` で一つずつ起動・待機しました。親の起動と計測器との通信は計時外で、シェル側にはシェル自身の起動も含まれます。Linux の C 版は Tonari と同じ musl を使用しました。各条件を交互に300回実行しています。

| Host / ホスト | Tonari | GNU Bash 5.2.37 | System Bash 3.2.57 | Direct C | Direct Python |
|---|---:|---:|---:|---:|---:|
| Debian 13 arm64 | 3.492 / 5.535 | 5.048 / 8.063 | — | 3.257 / 5.663 | 3.576 / 5.349 |
| macOS 27.2.1 | 20.905 / 28.666 | 34.625 / 48.050 | 32.015 / 44.899 | 17.972 / 24.555 | 18.116 / 25.018 |

For the nvm case, source `nvm.sh` v0.40.5 (`cd6f374433a22ec01919a834cf59d03e0ba07c226bed460a50ef5eecc38c39ef` SHA-256) with `--no-use` and an empty `NVM_DIR`. The shell checks that the `nvm` function was defined before returning success. The figures cover sourcing with warm filesystem caches. [nvm v0.40.5](https://github.com/nvm-sh/nvm/tree/v0.40.5)

nvm の項目は、空の `NVM_DIR` を用意して v0.40.5 の `nvm.sh` を `--no-use` で読み込み、最後に `nvm` 関数の定義を確認します。キャッシュが温まった状態での読み込み時間です。

```sh
python3 tools/bench.py target/release/tonari --bash /path/to/bash-5.2.37 --compare-shell System /bin/bash --runs 300
python3 tools/bench.py target/release/tonari --bash /path/to/bash-5.2.37 --compare-shell System /bin/bash --nvm-script /path/to/nvm.sh --case nvm --runs 100
```

## Parser allocation experiment / パーサーのメモリ確保

Starting from `119e729` on Debian 13 arm64, we changed the initial capacity of three parser vectors. A statement list starts with one slot, command words and expansion parts start with two. In the same rotating 250-sample run, sourcing nvm 0.40.5 improved by 12% at the median. Both static musl binaries were 987,496 bytes. The table shows **median / p95 in milliseconds**.

Debian 13 arm64 で `119e729` を基に、文リストの初期確保を1要素、コマンドの単語列と展開部分列を2要素に変えました。各250回の交互計測で nvm 読み込みの中央値が12%短くなりました。静的 musl バイナリはどちらも 987,496 バイトです。各欄は **中央値 / p95（ミリ秒）** です。

| Metric / 項目 | Tonari before / 変更前 | Tonari after / 変更後 | GNU Bash 5.2.37 |
|---|---:|---:|---:|
| Source nvm `--no-use` | 5.044 / 6.755 | 4.436 / 5.247 | 7.716 / 9.471 |
| 1,000 loop iterations / ループ1,000回 | 0.858 / 1.167 | 0.831 / 1.019 | 2.447 / 2.922 |
| `-c ':'` | 0.183 / 0.250 | 0.181 / 0.233 | 0.422 / 0.598 |

## Selecting release optimization on macOS / macOS の最適化レベル

The following Apple M1 run compares three builds of Git tree `dffc90bd24207a49ce4d148aa506f07128ff2c81`. Rust 1.96.1 used native CPU tuning, fat LTO, one codegen unit, symbol stripping and panic abort throughout. Each cell is a median in milliseconds. The basic cases used 200 measured iterations, the last two used 100. All five binaries ran in rotating order on macOS 27.2.1. GNU Bash 5.2.37 and system Bash 3.2.57 are distinct macOS references. Bash 5.2.37 used the bundled Readline and Apple Clang 21.0.0 with `CFLAGS='-O3 -mcpu=native -flto' LDFLAGS='-flto' ./configure --prefix=…`, `make -j4`, and `strip`. Its tarball SHA-256 is `9599b22ecd1d5787ad7d3b7bf0c59f312b3396d1e281175dd1f8a4014da621ff`. [GNU Bash release source](https://ftp.gnu.org/gnu/bash/bash-5.2.37.tar.gz)

Apple M1 の macOS 27.2.1 で同一ソースの最適化レベルを比較しました。Rust 1.96.1、CPU ネイティブ最適化、fat LTO、codegen unit 一つ、strip、panic abort は共通です。各欄はミリ秒の中央値です。通常項目は200回、末尾2項目は100回、5本の実行順を入れ替えて計測しました。上流ソースからビルドした Bash 5.2.37 と OS 同梱の Bash 3.2.57 はそれぞれ独立した比較対象です。

| Metric / 項目 | Tonari `3` | Tonari `s` | Tonari `z` | Bash 5.2.37 | System Bash 3.2.57 |
|---|---:|---:|---:|---:|---:|
| First prompt / プロンプト | 4.836 | 4.880 | 4.816 | 8.113 | 5.711 |
| `-c ':'` | 2.681 | 2.574 | 2.617 | 5.748 | 3.232 |
| One external / 外部1個 | 3.877 | 3.968 | 3.889 | 7.314 | 4.649 |
| Pipeline / パイプ | 4.256 | 4.278 | 4.240 | 8.370 | 5.750 |
| 100 redirects / リダイレクト100回 | 3.676 | 3.658 | 3.702 | 7.004 | 4.541 |
| 1,000 loop iterations / ループ1,000回 | 3.350 | 3.338 | 4.143 | 7.274 | 5.327 |
| 16 external programs / 外部16個 | 26.525 | 26.201 | 26.386 | 44.889 | 41.702 |
| Executable bytes / バイト数 | 769,504 | 687,088 | 605,952 | 1,119,952 | 1,961,872 |

The system executable includes three architectures. Its arm64e slice occupies 667,584 bytes. Level `s` reduced Tonari by 82,416 bytes compared with level 3 and kept the loop at 3.338 ms. Level `z` made the loop 24% slower than `s`. The release profile now uses `s`, which was already the static Linux arm64 distribution setting.

OS 同梱版には3種のアーキテクチャが含まれ、arm64e の部分は 667,584 バイトです。レベル `s` はレベル3より 82,416 バイト小さく、ループは 3.338 ms でした。`z` ではループが `s` より24%遅くなります。この結果を受け、Linux arm64 の静的配布版ですでに使っていた `s` を共通のリリース設定にしました。

## Executor baseline / 実行系の初期計測

The tables compare release builds on an Apple M1, with 5 warm-ups and 300 measured runs per case and executable. Each timing is **median / p95 in milliseconds**. The harness rotates the executables each round. The original Tonari is commit `2874dc8`, rebuilt with the same Rust version (1.96.1) and native CPU settings. Bash skips profile and rc files.

`-c` timing now starts at a native `posix_spawn` call and ends after `waitpid`. The direct `/usr/bin/true` measurement uses the same launcher. Prompt timing includes the Python parent creating a pseudo-terminal, forking and reading the first prompt. Use results from the same run to compare builds.

Apple M1 上でリリースビルドを使い、各項目・実行ファイルにつきウォームアップ5回の後、起動順を入れ替えながら300回計測しました。各欄はミリ秒で **中央値 / p95** を示します。旧版はコミット `2874dc8` を同じ Rust 1.96.1、同じ CPU 向け設定で再ビルドしたものです。Bash は profile と rc を無効にしています。

今回から `-c` は OS の `posix_spawn` 呼び出し直前から `waitpid` の完了までを測ります。`/usr/bin/true` の直接起動も同じ方法です。プロンプト表示には Python の親が疑似端末を作り、fork して最初のプロンプトを読み取る時間を含みます。変更前後は同じ回の測定値で比較してください。

### Debian 13 arm64

| Metric / 計測項目 | Tonari @ 2874dc8 | Tonari (glibc) | Tonari (static musl) | Bash 5.2.37 |
|---|---:|---:|---:|---:|
| First prompt / プロンプト表示 | 0.732 / 0.920 | 0.725 / 0.902 | 0.602 / 0.746 | 1.027 / 1.229 |
| `-c ':'` | 0.300 / 0.372 | 0.303 / 0.379 | 0.170 / 0.212 | 0.430 / 0.519 |
| `/usr/bin/true` | 0.412 / 0.499 | 0.408 / 0.503 | 0.286 / 0.358 | 0.547 / 0.660 |
| `/usr/bin/printf x \| /usr/bin/wc -c` | 0.688 / 0.831 | 0.679 / 0.840 | 0.509 / 0.628 | 0.878 / 1.074 |
| `true; false; true` | 0.863 / 1.024 | 0.300 / 0.376 | 0.170 / 0.214 | 0.439 / 0.550 |
| `: >/dev/null` × 100 | 0.643 / 0.756 | 0.473 / 0.571 | 0.664 / 0.778 | 0.927 / 1.082 |
| Size / バイト数 | 397,968 | 397,968 | 397,560 | 1,412,096 |

Direct `/usr/bin/true` / 同じランチャーからの直接起動 **0.219 / 0.262 ms**。

Both new builds use the same source. The GNU build uses the release profile and glibc. The static build uses Alpine's compiler, musl and size optimization. It reached the prompt sooner and finished short commands faster. The GNU build completed the 100 file redirections faster.

新版2本は同じソースです。通常版は GNU ツールチェーンと glibc、静的リンク版は Alpine のコンパイラと musl、サイズ最適化を使用しました。今回、静的リンク版はプロンプト表示と短いコマンドの完了が速く、ファイルへのリダイレクト100回は通常版の方が速い結果でした。

### macOS 27.2.1 arm64

| Metric / 計測項目 | Tonari @ 2874dc8 | Tonari | System Bash 3.2.57 |
|---|---:|---:|---:|
| First prompt / プロンプト表示 | 4.478 / 5.217 | 4.422 / 5.071 | 5.501 / 6.392 |
| `-c ':'` | 2.489 / 2.887 | 2.412 / 2.891 | 3.149 / 3.635 |
| `/usr/bin/true` | 3.591 / 4.375 | 3.575 / 4.300 | 4.445 / 5.098 |
| `/usr/bin/printf x \| /usr/bin/wc -c` | 4.089 / 4.843 | 4.107 / 4.864 | 5.781 / 6.479 |
| `true; false; true` | 6.221 / 7.313 | 2.379 / 2.894 | 3.111 / 3.610 |
| `: >/dev/null` × 100 | 3.772 / 4.384 | 3.587 / 4.268 | 4.734 / 5.743 |
| Size / バイト数 | 370,736 | 354,048 | 1,961,872 |

Direct `/usr/bin/true` / 同じランチャーからの直接起動 **1.172 / 1.493 ms**。

The shell now executes `true` and `false` internally. File redirections on builtins save fewer descriptors. The release profile uses `panic = "abort"`; the macOS executable is smaller. The shell also copies single-quoted arguments in one span, which reduces parsing time for long literal arguments.

`true` と `false` は組み込みで実行し、組み込みのファイルリダイレクトでは記述子の退避を減らしました。リリースビルドには `panic = "abort"` を使い、macOS の実行ファイルも小さくなりました。単一引用符の中身はまとめてコピーするため、長いリテラル引数の解析時間も短縮されています。

## Linux arm64 static PIE

The static build links musl into a position-independent executable. It runs on the Debian and Ubuntu arm64 test systems without a separate musl installation. The tested build uses Alpine's native Rust 1.96.1 package (`aarch64-alpine-linux-musl`), musl development files, a C compiler driver and LLD 22.1.3. Build on the target CPU when using `target-cpu=native`. LLD packs the segments with 64 KiB load alignment. [File sizes and startup timings](#completion-and-case)

静的リンク版は musl を実行ファイルに組み込んだ PIE（位置独立実行形式）です。検証した Debian と Ubuntu の arm64 環境では musl の追加インストールなしで動きます。下記は Alpine のネイティブ Rust パッケージ 1.96.1（`aarch64-alpine-linux-musl`）、musl の開発ファイル、C コンパイラドライバ、LLD 22.1.3 を使ったビルド手順です。`target-cpu=native` はビルドした CPU 向けの設定です。LLD はロード時に 64 KiB 境界で整列できるよう、ファイル内に各セグメントを配置します。

```sh
CARGO_PROFILE_RELEASE_OPT_LEVEL=s \
RUSTFLAGS='-C target-cpu=native -C target-feature=+crt-static' \
cargo rustc --locked --release --target aarch64-alpine-linux-musl -- \
  -C link-arg=-fuse-ld=lld -C link-arg=-Wl,-z,pack-relative-relocs,-z,max-page-size=65536
objcopy --remove-section=.comment target/aarch64-alpine-linux-musl/release/tonari tonari-linux-arm64
```

For the case-insensitive matching release we used GNU objcopy from Debian 13 for arm64. Removing the compiler comment saved 200 bytes. The executable code segment and writable load segments had the same sizes and byte contents. コンパイラの識別文字列を外した配布ファイルで動作と速度を再検証しました。

## First prototype / 初回試作

First prototype, measured 2026-11-22. Each timing is **median / p95 in milliseconds**. The prompt test ends when the first prompt is visible on a pseudo-terminal. The other tests start a fresh shell for each command and wait for its exit.

初回試作を 2026-11-22 に計測しました。時間の単位はミリ秒で、各欄に **中央値 / p95** を示します。プロンプトの計測は、疑似端末に最初のプロンプトが出力されるまでです。ほかの計測では毎回新しいシェルを起動し、その終了までを測っています。

### Debian 13 arm64

Linux VM on Apple M1, Debian userspace, GNU Bash 5.2.37, brush 0.4.0. The executables ran on the VM's local filesystem.

Apple M1 上の Linux 仮想マシンで Debian のユーザーランドを使い、VM 内のファイルシステムに置いた実行ファイルで計測しました。

| Metric / 計測項目 | Tonari | GNU Bash | brush |
|---|---:|---:|---:|
| First prompt / プロンプト表示 | 0.895 / 1.381 | 1.148 / 1.444 | 1.761 / 2.362 |
| `-c ':'` | 0.335 / 0.416 | 0.451 / 0.559 | 1.149 / 1.398 |
| `-c '/usr/bin/true'` | 0.457 / 0.587 | 0.602 / 0.750 | 1.664 / 2.077 |
| `-c '/usr/bin/printf x \| /usr/bin/wc -c'` | 0.722 / 0.885 | 0.902 / 1.339 | 2.009 / 3.101 |
| Executable bytes / 実行ファイルのバイト数 | 397,968 | 1,412,096 | 6,381,288 |

### macOS 27.2.1 arm64

Apple M1, system Bash 3.2.57, brush 0.4.0. The macOS system Bash is older than the project's compatibility baseline. Its universal executable contains three architecture slices. The arm64e slice is 667,584 bytes. Tonari and brush are single-architecture arm64 builds.

Apple M1 で OS 同梱の Bash 3.2.57 と brush 0.4.0 を使用しました。macOS 同梱の Bash は互換性の基準にしている版より古く、実行ファイルには三つのアーキテクチャが含まれます。うち arm64e 部分は 667,584 バイトです。Tonari と brush は arm64 単体のビルドです。

| Metric / 計測項目 | Tonari | GNU Bash | brush |
|---|---:|---:|---:|
| First prompt / プロンプト表示 | 4.905 / 7.973 | 5.810 / 9.159 | 9.129 / 12.498 |
| `-c ':'` | 3.856 / 4.467 | 4.597 / 5.327 | 7.536 / 8.894 |
| `-c '/usr/bin/true'` | 5.183 / 6.447 | 5.975 / 6.877 | 9.960 / 11.260 |
| `-c '/usr/bin/printf x \| /usr/bin/wc -c'` | 5.609 / 6.594 | 7.144 / 8.168 | 10.915 / 13.067 |
| Executable bytes / 実行ファイルのバイト数 | 370,736 | 1,961,872 | 5,621,680 |

### Initial measurement conditions / 初回の計測条件

- Tonari was built with Rust 1.96.1, fat LTO, one codegen unit and symbol stripping. The reference shells were the OS-provided Bash and the upstream brush release binary. File sizes exclude shared libraries. [brush 0.4.0 binaries](https://github.com/reubeno/brush/releases/tag/brush-shell-v0.4.0)
- The harness uses five warm-ups and 100 measured launches per shell per case, rotating shell order. All shells receive the same minimal environment, temporary home, prompt and `PATH`. Bash and brush skip profile and rc files. brush also skips its own config. Interactive editors retain their defaults.
- Timings include the Python parent's process-launch overhead. First-prompt timing starts before the PTY fork. The harness answers cursor-position queries and stops timing when it reads the prompt. This run covers warm caches, an empty home and one arm64 machine. Real rc files, history, completion, sustained workloads and agent end-to-end latency need separate measurements.

Tonari は Rust 1.96.1 で CPU ネイティブ向けにビルドし、fat LTO、codegen unit 一つ、シンボル除去を使用しました。Bash は各 OS の配布物、brush は上流のリリースバイナリです。サイズは実行ファイル本体の値です。

計測項目ごとに各シェルを5回ウォームアップし、起動順を入れ替えながら各100回計測しました。最小限の環境変数、一時ホーム、プロンプト、`PATH` は共通です。Bash と brush は profile と rc の読み込みを無効にし、brush 固有の設定も無効にしました。対話エディタはそれぞれの既定値です。

時間には Python の親プロセスが起動要求を出すコストも含みます。プロンプト表示の計時は疑似端末の fork 直前に始まり、カーソル位置の問い合わせにはハーネスが応答し、プロンプトを受信した時点で終了します。今回は arm64 の1台で、キャッシュが温まりホームが空の条件です。実際の rc、履歴、補完、連続実行、エージェント全体の待ち時間は別途計測する対象です。

## Benchmark against GNU Bash / GNU Bash との比較

GNU Bash is the ongoing reference for speed and executable size. The initial three-shell run used the benchmark script at commit `33204d5`.

今後は速度と実行ファイルのサイズを GNU Bash と比較します。初回に3種類のシェルを計測したスクリプトはコミット `33204d5` にあります。

```sh
RUSTFLAGS='-C target-cpu=native' cargo build --release --locked
python3 tools/bench.py target/release/tonari --bash /bin/bash --runs 300
```

Use `--compare-tonari Original /path/to/previous/tonari` and, on Linux arm64, `--compare-tonari Static /path/to/static/tonari` to interleave the builds in the same run.

旧版は `--compare-tonari Original /path/to/previous/tonari`、Linux arm64 の静的リンク版は `--compare-tonari Static /path/to/static/tonari` で同じ計測に加えられます。

## Repeated PATH lookup / PATH 検索の繰り返し

On macOS 27.2.1 arm64 (Apple M1), the same Tonari release executable ran 40 commands named `helper` followed by `:`. The last directory on PATH contained a symlink named `helper` to `/usr/bin/true`. Every preceding directory was empty. The benchmark set PATH in the parent environment and ran `tonari --noprofile --norc -c` with either `set +h` or `set -h` at the start of the command string. Each cell is the median wall time for a whole session over 24 paired runs. Launch order alternated and the first pair was discarded. Rust 1.96.1, release profile, `-C target-cpu=native`.

| PATH directories / ディレクトリ数 | Cache disabled / `set +h` | Cache enabled / `set -h` |
| ---: | ---: | ---: |
| 1 | 49.503 ms | 50.392 ms |
| 17 | 94.143 ms | 49.873 ms |

macOS 27.2.1 arm64（Apple M1）で、同じリリース版を使い、`helper` を40回呼び出して最後に `:` を実行しました。親から渡す PATH の末尾に `/usr/bin/true` へのリンクを置き、それより前のディレクトリは空にしています。シェル起動から終了までを計り、キャッシュ有効・無効の実行順を毎回交互に入れ替えました。最初の1組を除いた24組の中央値です。1ディレクトリでは差は約0.9 ms、17ディレクトリではキャッシュにより約44.3 ms 短縮しました。

<a id="feature-audit"></a>

## 2026-11-22 — Timings across the Bash feature inventory / Bash 機能一覧の速度

The shell code was `39b0e6e`. We used native ARM64 release binaries on an Apple M1 with macOS 27.2.1 and a Docker Desktop Linux 6.11.11 VM. Debian 13 used GNU Bash 5.2.37, Ubuntu 26.04 used 5.3.9 and macOS used 5.2.37. The Linux Tonari was a 1,053,592-byte static musl executable. The macOS executable was 886,400 bytes. Bash was 1,412,096, 1,609,176 and 1,208,904 bytes respectively. This is a warm-cache run. The two shell executables were staged on the same filesystem, and shell order alternated between samples. [Environment and binary hashes, Bash then Tonari](compatibility/environment.json)

Each row below counts names with a verified behavioral match, including shared witnesses and GNU golden matches. The denominators for the two timings differ because only canonical command strings support the readiness handshake. Interface-only checks are available in the detailed matrix. The comparison uses the median per executable, with two warmups and 15 measured samples per executable (seven for a GNU driver). The TSVs retain absolute medians and p95 values for every measured feature. [Full matrix](compatibility/matrix.md) · [Method and release gates](compatibility.md)

各セルは「達成した名前の数 / 計測できた名前の数」です。左側は起動込み、右側は起動済みシェルに処理を渡してから終了までです。名前には同じテストを参照する予約語等が含まれます。シェル起動後に再度同期できる形式だけが右側の母数に入ります。中央値で 1/2 が目標、2/3 が上限です。

| Platform | Whole ≤ 1/2 | Whole ≤ 2/3 | Whole ≤ Bash | Started ≤ 1/2 | Started ≤ 2/3 | Started ≤ Bash |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Debian 13 | 7/481 | 324/481 | 471/481 | 6/429 | 23/429 | 360/429 |
| Ubuntu 26.04 | 6/481 | 312/481 | 473/481 | 6/429 | 14/429 | 358/429 |
| macOS | 4/473 | 434/473 | 471/473 | 9/432 | 62/432 | 424/432 |

The checked command substitution `v=$(printf 'a\n\n')` took 0.34× Bash's started time on both Linux systems. The three-stage `printf | tr | wc` pipeline took 0.85× on Debian, 0.88× on Ubuntu and 0.72× on macOS. Waiting for a background subshell’s exit status took 1.05×, 1.07× and 1.17× respectively. These are elapsed times for small, complete programs, so the scheduler, external commands and shell exit contribute to each result. A script that repeats work inside one shell answers a different performance question.

起動済みの Bash と比べると、末尾改行を除去するコマンド置換は両 Linux で 0.34 倍でした。3段のパイプは Debian で 0.85 倍、Ubuntu で 0.88 倍、macOS で 0.72 倍です。バックグラウンドのサブシェルの終了値を `wait` で取得する例はそれぞれ 1.05、1.07、1.17 倍でした。この単発計測には、OS による起床や終了処理も含まれます。

The companion workload run covers repeated scripts (15 samples per shell), startup and command execution (65), and completion, candidate listing and keyboard latency (12 sessions; individual keystroke counts are recorded). The shared editor cases verify the completed text or the set of displayed candidates. Tonari-only history suggestions have absolute latency measurements. [All script, startup and editor measurements](compatibility/workloads.tsv)

反復スクリプト、起動と外部実行、入力・補完・候補一覧の数値も別表に収録しました。キーボード操作では入力が画面に返るまで測り、補完結果の文字列または候補集合を照合しました。履歴からの入力候補については Tonari 自身の遅延を記録しています。

All 30 repeated scripts finished faster than Bash after startup on each platform. At the 2/3 target, Debian and Ubuntu passed 21 of 30 and macOS passed 25 of 30. For an interactive example, listing 10,000 candidates took a median of 4.24 ms in Tonari and 21.52 ms in Bash on Ubuntu. Ordinary filename Tab completion in the 10,000-file fixture took 2.32 ms versus 3.06 ms. The first operation clears the upper target and the second exceeds it.

起動済みシェルで繰り返し処理を行うスクリプト30本は、3環境ともすべて Bash より速く完了しました。上限の 2/3 まで達したのは Debian と Ubuntu で各21本、macOS で25本です。Ubuntu での候補1万件の一覧表示は Tonari が中央値 4.24 ms、Bash が 21.52 ms でした。同じ規模のディレクトリで通常のファイル名補完を行うと 2.32 ms と 3.06 ms で、こちらは上限に届いていません。

<a id="2026-11-23-runtime"></a>

## 2026-11-23 · Corrected operations / 修正した経路

Each cell reports median / p95 in milliseconds. Each script runs inside an already-started shell. Five warmups preceded 25 measured runs per executable, with rotating execution order and verified stdout and status. The previous release is the executable used for the November 22 inventory. All three binaries in each comparison were copied to the same local filesystem. macOS arm64 uses Bash 5.2.37. The arm64 Linux guests use Debian 13 Bash 5.2.37 and Ubuntu 26.04 Bash 5.3.9. Tonari uses the native release configuration on macOS and the static size-optimized musl release on Linux.

修正した経路を、起動済みシェルで同じスクリプトを実行して比較しました。表の値は中央値 / p95（ms）、比は Tonari の中央値を Bash の中央値で割った値です。以前の実装では結果が一致しない新機能の欄は空欄です。パイプには外部の `/usr/bin/printf` と `/bin/cat` の起動・実行・終了待ちが含まれます。

| Platform | Workload | Bash | Previous Tonari | Current Tonari | Current / Bash |
|---|---|---:|---:|---:|---:|
| macOS | `echo-substitutions` | 43.824 / 45.487 | 35.080 / 35.719 | 0.507 / 0.525 | 0.012 |
| macOS | `compound-substitutions` | 11.418 / 11.691 | 9.150 / 9.989 | 0.452 / 0.501 | 0.040 |
| macOS | `pipeline` | 33.457 / 36.377 | 21.711 / 22.222 | 21.605 / 22.175 | 0.646 |
| macOS | `merged-pipeline` | 33.558 / 34.964 | 21.693 / 23.210 | 21.731 / 22.781 | 0.648 |
| macOS | `external-substitutions` | 28.928 / 29.421 | 18.358 / 18.622 | 18.335 / 19.232 | 0.634 |
| macOS | `extended-patterns` | 1.659 / 1.719 | — | 1.021 / 1.065 | 0.615 |
| macOS | `resource-limits` | 4.636 / 4.664 | — | 3.730 / 3.940 | 0.805 |
| macOS | `brace-range` | 4.743 / 5.055 | — | 1.481 / 1.607 | 0.312 |
| macOS | `getopts-clusters` | 1.762 / 1.803 | — | 1.016 / 1.048 | 0.576 |
| macOS | `mapfile-lines` | 3.154 / 3.252 | — | 1.877 / 1.911 | 0.595 |
| macOS | `case-fallthrough` | 2.992 / 3.033 | — | 1.864 / 1.903 | 0.623 |
| macOS | `directory-stack` | 6.154 / 6.302 | — | 5.219 / 5.348 | 0.848 |
| macOS | `descriptor-moves` | 3.628 / 3.677 | — | 3.139 / 3.187 | 0.865 |
| macOS | `integer-assignments` | 3.274 / 3.308 | — | 2.191 / 2.221 | 0.669 |
| Debian | `echo-substitutions` | 14.606 / 24.716 | 8.652 / 9.760 | 0.253 / 0.330 | 0.017 |
| Debian | `compound-substitutions` | 3.865 / 4.856 | 2.540 / 3.350 | 0.230 / 0.365 | 0.060 |
| Debian | `pipeline` | 6.815 / 8.640 | 5.666 / 8.273 | 5.892 / 7.541 | 0.865 |
| Debian | `merged-pipeline` | 6.362 / 7.511 | 5.300 / 6.132 | 5.142 / 6.074 | 0.808 |
| Debian | `external-substitutions` | 5.462 / 6.322 | 3.655 / 4.341 | 3.606 / 4.799 | 0.660 |
| Debian | `extended-patterns` | 1.705 / 1.782 | — | 0.732 / 0.798 | 0.429 |
| Debian | `resource-limits` | 2.090 / 2.185 | — | 1.097 / 1.204 | 0.525 |
| Debian | `brace-range` | 6.336 / 7.006 | — | 1.457 / 1.581 | 0.230 |
| Debian | `getopts-clusters` | 1.757 / 1.781 | — | 0.762 / 0.784 | 0.433 |
| Debian | `mapfile-lines` | 4.261 / 4.472 | — | 1.858 / 1.948 | 0.436 |
| Debian | `case-fallthrough` | 3.564 / 3.947 | — | 1.572 / 1.727 | 0.441 |
| Debian | `directory-stack` | 2.210 / 2.260 | — | 1.216 / 1.248 | 0.550 |
| Debian | `descriptor-moves` | 1.140 / 1.186 | — | 0.987 / 1.002 | 0.865 |
| Debian | `integer-assignments` | 4.259 / 4.758 | — | 1.819 / 2.074 | 0.427 |
| Ubuntu | `echo-substitutions` | 12.487 / 13.228 | 7.732 / 8.187 | 0.220 / 0.260 | 0.018 |
| Ubuntu | `compound-substitutions` | 3.591 / 3.702 | 2.381 / 2.489 | 0.203 / 0.236 | 0.057 |
| Ubuntu | `pipeline` | 18.821 / 19.333 | 16.795 / 17.235 | 16.869 / 19.291 | 0.896 |
| Ubuntu | `merged-pipeline` | 18.879 / 19.387 | 16.895 / 17.295 | 16.833 / 17.307 | 0.892 |
| Ubuntu | `external-substitutions` | 16.051 / 16.495 | 14.347 / 14.595 | 14.265 / 14.604 | 0.889 |
| Ubuntu | `extended-patterns` | 1.442 / 1.466 | — | 0.701 / 0.734 | 0.486 |
| Ubuntu | `resource-limits` | 1.956 / 2.119 | — | 1.078 / 1.236 | 0.551 |
| Ubuntu | `brace-range` | 6.607 / 6.775 | — | 1.399 / 1.424 | 0.212 |
| Ubuntu | `getopts-clusters` | 1.506 / 1.548 | — | 0.758 / 0.795 | 0.503 |
| Ubuntu | `mapfile-lines` | 4.853 / 4.909 | — | 1.835 / 1.891 | 0.378 |
| Ubuntu | `case-fallthrough` | 2.963 / 3.000 | — | 1.559 / 1.608 | 0.526 |
| Ubuntu | `directory-stack` | 2.095 / 2.162 | — | 1.210 / 1.239 | 0.577 |
| Ubuntu | `descriptor-moves` | 1.073 / 1.121 | — | 0.988 / 1.001 | 0.921 |
| Ubuntu | `integer-assignments` | 3.730 / 3.832 | — | 1.820 / 1.944 | 0.488 |

The two builtin substitutions run 16 compound or 64 single-echo captures. The pipeline and external substitution scripts run 16 times each. The range workload expands 1,000 zero-padded numbers 16 times. The option workload parses a cluster and a value across 128 loops. The array workload reads 2,000 lines into an indexed array 16 times. The extended-pattern workload tests 500 case arms containing a repeated character class and a choice of suffixes. The resource-limit workload performs 256 soft-limit updates and queries. The full inventory’s earlier ratios remain attached to its original binary. [Workload definitions](../tools/bench_scripts.py) · [Compatibility changes](compatibility/changes.tsv)
### Startup and executable sizes / 起動時間とサイズ

The tested shell is commit `7144562`, source tree `d3eb7e7529fb8cc293923cc281408bacb2208a2f`. The macOS executable SHA-256 is `1079993cd86465306eacf1b69dcb62f45ec99e15fa4558ffb41a49624606bf35` and the static Linux executable SHA-256 is `03882e6c7cfceff66607382451a02d540b8c6abab3e2ceb99000a622c4e4e52e`. The host was an Apple M1 running macOS 27.2.1. The Linux guests ran native arm64 code. The empty-command and PTY benchmarks rotated each binary through five warmups and 51 measured launches. The Linux PTY fixture provided an empty system bashrc so the prompt marker was stable. The Bash column below is the executable size. Dynamic system libraries are outside that figure.

起動は各実行ファイルを51回測定しました。表は中央値 / p95（ms）です。最初のプロンプトには PTY 子プロセスの起動を含みます。同じ試行から exec の直前から表示までの区間も計測しました。

| Platform | Interval | Bash | Previous Tonari | Current Tonari | Current / Bash |
|---|---|---:|---:|---:|---:|
| macOS | empty command | 4.781 / 5.220 | 2.327 / 2.613 | 2.234 / 2.544 | 0.467 |
| macOS | first prompt | 6.356 / 6.772 | 3.791 / 4.057 | 3.571 / 3.969 | 0.562 |
| macOS | exec to first prompt | 5.268 / 5.615 | 2.571 / 2.727 | 2.470 / 2.692 | 0.469 |
| Debian | empty command | 0.420 / 0.635 | 0.195 / 0.277 | 0.196 / 0.279 | 0.468 |
| Debian | first prompt | 0.903 / 1.181 | 0.548 / 0.685 | 0.524 / 0.760 | 0.580 |
| Debian | exec to first prompt | 0.647 / 0.833 | 0.277 / 0.335 | 0.264 / 0.418 | 0.408 |
| Ubuntu | empty command | 0.414 / 0.488 | 0.190 / 0.232 | 0.194 / 0.226 | 0.468 |
| Ubuntu | first prompt | 0.924 / 1.298 | 0.567 / 0.839 | 0.553 / 1.151 | 0.598 |
| Ubuntu | exec to first prompt | 0.652 / 0.835 | 0.284 / 0.401 | 0.280 / 0.673 | 0.429 |

| Platform | Bash bytes | Previous Tonari bytes | Current Tonari bytes |
|---|---:|---:|---:|
| macOS | 1,208,904 | 886,400 | 969,360 |
| Debian | 1,412,096 | 1,053,592 | 1,146,920 |
| Ubuntu | 1,609,176 | 1,053,592 | 1,146,920 |

Across the 42 script and platform pairs, 17 reached half of Bash's elapsed time and 31 met the two-thirds upper target. These counts apply to these 14 checked workloads on three platforms. The following medians exceeded the upper target.

- macOS — `resource-limits` (0.805), `directory-stack` (0.848), `descriptor-moves` (0.865), `integer-assignments` (0.669).
- Debian — `pipeline` (0.865), `merged-pipeline` (0.808), `descriptor-moves` (0.865).
- Ubuntu — `pipeline` (0.896), `merged-pipeline` (0.892), `external-substitutions` (0.889), `descriptor-moves` (0.921).

The intermediate macOS directory-stack run took 10.902 ms (1.687× Bash) before caching the logical directory. The first implementation of the extended-pattern workload took 1.669 ms (1.008× Bash). An additional 41-run comparison of the compiled matcher measured 1.157 ms against 1.853 ms for Bash. The tables use a fresh 25-run series on each platform. Each external-pipeline workload includes the child programs, their startup and the final wait.

macOS のディレクトリスタックは論理パスをキャッシュする前は Bash の1.687倍、拡張パターンの反復は構文と照合結果を再利用する前は1.008倍かかっていました。上の表には修正後の同じ実行ファイルで計測した結果を掲載しています。全1,552項目の速度表は11月22日のバイナリの記録です。

```sh
python3 tools/bench_scripts.py "$tonari" --bash "$bash" --timing started --runs 25 \
  --case echo-substitutions --case compound-substitutions --case pipeline --case merged-pipeline \
  --case external-substitutions --case extended-patterns --case resource-limits --case brace-range \
  --case getopts-clusters --case mapfile-lines --case case-fallthrough --case directory-stack \
  --case descriptor-moves --case integer-assignments
python3 tools/bench.py "$tonari" --bash "$bash" --runs 51 --case startup --case prompt
```

<a id="2026-11-23-compatibility"></a>

## 2026-11-23 · Associative arrays, read-only locals and traps / 連想配列・読み取り専用変数・トラップ

Source commit `2af2f21` was measured on Apple M1 arm64. The macOS 27.2.1 and Debian 13 controls used Bash 5.2.37. Ubuntu 26.04 used Bash 5.3.9. For the first four workloads the driver alternates shells, discards five warmups and measures 30 checked scripts after startup. For the remaining three intervals it measures 150 launches per shell. The two prompt intervals use the same PTY samples. Each cell is **Tonari median / Bash median in milliseconds (elapsed-time ratio)**. [Workloads and expected output](../tools/bench_scripts.py) · [Startup harness](../tools/bench.py)

Apple M1 で同じバイナリを使い、先頭の4項目は起動済みのシェルから30回ずつ、起動とプロンプトは150回ずつ測定しました。表は「Tonari の中央値 / Bash の中央値（比）」です。最初のプロンプトまでの全体と、そのうち exec の直前から表示までの区間を同じ試行で記録しています。

| Workload | macOS | Debian | Ubuntu |
|---|---:|---:|---:|
| Associative assignments and lookups | 2.422 / 3.918 (0.618) | 2.500 / 4.972 (0.503) | 2.456 / 4.388 (0.560) |
| Read-only function locals | 2.965 / 5.544 (0.535) | 2.752 / 6.811 (0.404) | 2.779 / 6.066 (0.458) |
| ASCII upper/lower expansions | 2.701 / 4.252 (0.635) | 2.112 / 6.054 (0.349) | 2.068 / 5.589 (0.370) |
| Handling 600 failures with `ERR` | 1.278 / 3.133 (0.408) | 0.944 / 3.220 (0.293) | 0.961 / 3.233 (0.297) |
| Empty command `-c :` | 2.927 / 5.970 (0.490) | 0.225 / 0.495 (0.455) | 0.233 / 0.494 (0.472) |
| First interactive prompt | 4.613 / 8.008 (0.576) | 0.577 / 0.987 (0.585) | 0.613 / 1.000 (0.613) |
| Exec to first interactive prompt | 3.196 / 6.516 (0.490) | 0.285 / 0.702 (0.406) | 0.312 / 0.694 (0.450) |

The four script medians range from 0.293 to 0.635 of Bash time. ASCII conversion on macOS measured 0.693 before the in-place change in a seven-sample trial and 0.635 in the release run. The elapsed interval includes parsing and running the loop. UTF-8 mapping and the C locale have separate correctness tests. The widest first-prompt tail in the Linux runs was Ubuntu at 1.246 ms for Tonari and 1.357 ms for Bash (p95). [Unicode and locale checks](../tests/shell.py)

反復した4処理の中央値は各環境とも Bash の3分の2以内でした。macOS の大小文字変換は予備計測で0.693倍でした。ASCII の文字列をその場で変換するようにした版では0.635倍です。Ubuntu での対話起動の p95 は Tonari が1.246 ms、Bash が1.357 ms でした。

| Executable bytes | Previous Tonari | Current Tonari | Reference Bash |
|---|---:|---:|---:|
| macOS | 969,360 | 1,019,504 | 1,208,904 |
| Debian | 1,146,920 | 1,202,144 | 1,412,096 |
| Ubuntu | 1,146,920 | 1,202,144 | 1,609,176 |

Adding this behavior grew the macOS executable by 50,144 bytes and the static Linux executable by 55,224 bytes. The macOS release SHA-256 is `2c1a1e4cadbda45058988cc014b9641d637712b4a7bc5f28eb23eadd633c3c55`. Both Linux guests ran `1135d98a18a792f9be7a0f6fd3042a4ea7f2e4bfd613b2be4c5f297cd6ea4897`. The same releases ran the direct checks and the full feature timing matrix. [Current results for individual features](compatibility-2026-11-23/matrix.md)

機能追加による増分は macOS で50,144バイト、Linux の静的バイナリで55,224バイトです。両方とも配布版 Bash の実行ファイルより小さく収まっています。[全機能の判定と計測値](compatibility-2026-11-23/matrix.md)

```sh
python3 tools/bench_scripts.py "$tonari" --bash "$bash" --timing started --runs 30 \
  --case associative-lookup --case readonly-locals --case case-conversion --case error-trap
python3 tools/bench.py "$tonari" --bash "$bash" --runs 150 --case startup --case prompt
```

### Timings across the current inventory / 現行版の機能別計測

The inventory contains 1,554 distinct names across all three platforms. Each denominator below counts matching names with checked timing samples. Several names can use one script. The two verified UTF-8 differences are listed with their observed bytes. A complete run uses 15 samples per shell for each direct case and seven for a matching GNU group. Each sample must reproduce the earlier observation. [Full per-feature results, median and p95](compatibility-2026-11-23/matrix.md) · [Release fingerprints](compatibility-2026-11-23/environment.json)

| Platform | Whole ≤ 1/2 | Whole ≤ 2/3 | Whole ≤ Bash | Started ≤ 1/2 | Started ≤ 2/3 | Started ≤ Bash |
|---|---:|---:|---:|---:|---:|---:|
| Debian | 13/649 | 450/649 | 639/649 | 7/584 | 26/584 | 558/584 |
| Ubuntu | 16/646 | 441/646 | 638/646 | 7/583 | 20/583 | 561/583 |
| macOS | 2/629 | 562/629 | 629/629 | 8/581 | 70/581 | 567/581 |

All matching names received a verified whole-run timing. Compared with the November 22 measurements, four Debian and four Ubuntu whole-run medians crossed above 2/3. On macOS, 12 whole-run and 33 already-started medians crossed above it. The snapshot comparison found no lost matching observations or missing earlier measurements. These counts can include multiple names for one script. The absolute target remains unmet for a number of existing workloads, particularly one-shot commands measured from a ready shell through exit.

機能が一致した全項目で起動込みの計測ができました。起動済みの計測では、短い処理に同期・出力の回収・シェルの終了待ちまで含まれます。新たに一致した36項目のうち起動込みの中央値が Bash の3分の2以内だったのは Debian 25件、Ubuntu 30件、macOS 28件です。この36項目と反復スクリプトの4処理は別の測定条件です。11月22日の計測で達成していた上限を今回超えたのは、Debian と Ubuntu の起動込みが各4件、macOS の起動込みが12件・起動済みが33件です。[現行版の各項目](compatibility-2026-11-23/matrix.md) · [11月22日の比較元](compatibility/matrix.md)


<a id="login-profiles"></a>

## 2026-11-23 — Login profiles / ログイン設定

Median and p95 in milliseconds from parent launch to shell exit. Each environment ran 101 samples after five warmups per executable, rotating Bash, the previous Tonari release (`f3f5539`) and the new release. All three executables were named `bash` in separate directories on the same filesystem. The Python parent used a temporary working directory and home, `TERM=dumb`, `LC_ALL=C`, `PATH=/usr/bin:/bin` and standard descriptors connected to `/dev/null`. Linux used the distribution's `/etc/profile` and copies of its skeleton `.profile` and `.bashrc`. macOS used its system profile and an empty user home. These figures include Python's subprocess setup. On Linux the earlier binary skipped the Bash-gated rc body, so its interactive login did less work. Two GNU correctness runs were active in the Linux VM during sampling.

各セルは起動から終了までの中央値 / p95（ms）です。通常の `-c :`、`-lc :`、対話フラグを付けた `-lic :`、同一シェルからの外部コマンド16回を比較しました。対話フラグを付けた行では端末描画を測定していません。Linux の旧版では標準設定の一部を読み飛ばしていたため、この行の新旧では実行した仕事が異なります。

| Platform | Workload | Bash | Previous Tonari | Tonari |
|---|---|---:|---:|---:|
| macOS arm64 | `-c :` | 6.942/7.762 | 3.999/4.572 | 3.867/4.694 |
| macOS arm64 | `-lc :` | 9.827/11.107 | 5.888/7.299 | 5.865/6.923 |
| macOS arm64 | `-lic :` | 9.691/10.668 | 5.685/6.507 | 5.686/6.677 |
| macOS arm64 | 16 × `/usr/bin/true` | 37.743/46.777 | 23.853/29.467 | 23.527/26.695 |
| Debian 13 arm64 | `-c :` | 0.513/0.953 | 0.246/0.784 | 0.244/0.478 |
| Debian 13 arm64 | `-lc :` | 1.509/1.881 | 1.409/1.861 | 1.445/1.753 |
| Debian 13 arm64 | `-lic :` | 2.216/2.800 | 1.675/2.125 | 2.325/2.777 |
| Debian 13 arm64 | 16 × `/usr/bin/true` | 5.011/6.761 | 3.547/4.021 | 3.505/4.307 |
| Ubuntu 26.04 arm64 | `-c :` | 0.535/1.276 | 0.262/0.606 | 0.260/0.656 |
| Ubuntu 26.04 arm64 | `-lc :` | 1.528/2.484 | 1.337/1.837 | 1.282/2.471 |
| Ubuntu 26.04 arm64 | `-lic :` | 3.642/4.560 | 1.954/3.257 | 3.795/5.168 |
| Ubuntu 26.04 arm64 | 16 × `/usr/bin/true` | 4.989/6.258 | 3.542/4.308 | 3.589/4.115 |

The macOS executable is 1,052,928 bytes (+33,424), compared with 1,208,904 for the native reference Bash. The static arm64 Linux executable is 1,243,040 bytes (+40,896), compared with 1,412,096 for Debian Bash and 1,609,176 for Ubuntu Bash. Plain command startup meets the two-thirds target in all three environments here. Both Linux interactive logins with stock profiles take about as long as Bash. The 16-process Linux timings are also above two-thirds. [Session checks](../tests/shell.py)

macOS 版は 1,052,928 バイト、静的 Linux 版は 1,243,040 バイトで、各参照 Bash の実行ファイルより小さいサイズです。通常のコマンド起動はいずれの環境でも目標内でした。Linux の標準設定を読む対話ログインは Bash とほぼ同じ所要時間で、16プロセスの連続起動も両ディストリビューションで 2/3 を超えました。


In a macOS arm64 PTY, the completion harness separately timed the typed key, its grey history suggestion and Tab completion over 10,000 names. Values are median / p95 in milliseconds, 15 samples per executable. The Bash measurements cover Tab. macOS でキー入力から表示までと Tab 補完を分けて測定しました。[PTY benchmark](../tools/bench_completion.py)

| Operation | Previous Tonari | Tonari | Bash 5.2.37 |
|---|---:|---:|---:|
| recent hint | 0.021 / 0.070 | 0.027 / 0.092 | — |
| no hint | 0.038 / 0.117 | 0.036 / 0.117 | — |
| oldest hint: typed key | 0.027 / 0.100 | 0.031 / 0.138 | — |
| oldest hint: visible suggestion | 1.238 / 1.685 | 1.230 / 2.329 | — |
| files | 6.411 / 8.457 | 6.720 / 8.742 | 12.899 / 15.840 |
| complete -f | 6.286 / 10.557 | 6.222 / 6.892 | 14.077 / 15.662 |
| PATH | 6.121 / 11.437 | 6.390 / 8.192 | 200.342 / 207.434 |

### Full timing matrix for the login changes / ログイン対応後の全件計測

The candidate is `c9f74e5`. The check compared its full matrix with the previous release snapshot before publication. Each cell counts named observations, including shared workloads. The three counts are **half or better / two-thirds or better / parity or better**. The denominator counts cases with valid timing. The raw comparisons apply no short-operation allowance. [Current matrix and paired observations](compatibility-2026-11-23-login/matrix.md) · [Previous matrix](compatibility-2026-11-23/matrix.md)

| Platform | Whole command | Measured | Already started | Measured | Previously within two-thirds, now above (whole / started) |
|---|---:|---:|---:|---:|---:|
| Debian | 27 / 419 / 682 | 692 | 8 / 50 / 531 | 623 | 86 / 7 |
| Ubuntu | 41 / 413 / 674 | 689 | 5 / 40 / 531 | 622 | 60 / 9 |
| macOS | 1 / 580 / 672 | 672 | 5 / 38 / 602 | 620 | 29 / 45 |

The first macOS started sample set for `set -o monitor` stopped when the Bash reference observation changed. A separate run with the same executable hashes, warmups and 15 samples passed the output checks. The published started interval uses that run. All previously measured matching names retained a validated interval. The complete benchmark passes correctness for those timed cases. The raw two-thirds target still has misses on every platform.

全環境で照合できた処理について、起動込みと起動後の測定を更新しました。macOS の `set -o monitor` は最初の実行で参照 Bash の結果が途中で変わったため、同一バイナリでの独立した再計測を採用しました。表の右端は前版で 2/3 以内だった項目のうち今回上回った件数です。短い処理を含むので、各件の絶対時間とばらつきは TSV に記録しています。

The three full timing runs overlapped on one arm64 host and its Linux VM. A subsequent serial Linux check ran 51 samples for 12 selected workloads. On Debian, the started `${v##a*}` probe took 0.736 ms against 0.735 ms previously and 0.982 ms on Bash. The complete interactive `COMP_TYPE` callback probe took 3.177 ms against 2.955 ms previously and 2.920 ms on Bash. On Ubuntu those callback medians were 2.880, 2.806 and 2.394 ms. The latter includes PTY startup and command dispatch. The key-to-display measurements above exercise a running editor.

Linux の再計測では、短い変数展開や記述子操作の一部で並列計測時と異なる比率が出ました。入力への応答と、シェル起動を含む補完コールバックは別々に測定しており、コールバックの起動込み所要時間には改善余地が残ります。

<a id="second-review-stored-subscripts"></a>

## Stored subscripts and quoted slice bounds / 保存された添字と引用付きスライス

Apple M1, arm64 macOS 27.2. The shell was built with `cargo build --release`. Each measurement starts a shell, executes 12,000 expansions in a loop, verifies the final value and includes process exit. The driver warms up once and takes the median of 15 further shuffled trials per shell. Each Tonari executable was 2,395,504 bytes, and the native GNU Bash 5.3.20 executable was 873,872 bytes. These are local Cargo release builds.

| Workload | First correct Tonari (ms) | Tuned Tonari (ms) | Bash (ms) |
| --- | ---: | ---: | ---: |
| Arithmetic through an associative element nameref | 15.955 | 15.114 | 34.073 |
| Arithmetic through a stored indexed array expression | 15.671 | 14.056 | 35.207 |
| String slice with a quoted variable offset and literal length | 12.762 | 12.265 | 33.943 |

The first implementation built a word for every stored `$key`. The retained implementation reads a lone parameter directly and consumes a stored decimal directly for a numeric index. Compound forms still use the data evaluator. The slice loop measures the normal parser and expansion path for an independent operation. Reproduce with `python3 tests/review_r2_language.py target/release/tonari /path/to/bash --benchmark --first /path/to/first-tonari`. [Workloads and output checks](../tests/review_r2_language.py)

A second interleaved run, including the subsequent parameter error-handling fixes, measured 16.224 / 15.192 / 34.253 ms for the associative case, 15.896 / 14.487 / 35.725 ms for the indexed case, and 12.622 / 12.325 / 34.145 ms for the slice. Values follow the same column order as the table.

Apple M1 実機で各ループを 12,000 回実行し、終了時の値と標準エラーを検査した。初回の正常実装は添字の `$key` を毎回パースしていた。単独の変数参照は直接読み出し、数値の添字では保存済み十進数を使う変更を採用した。複合式は従来どおりデータ用の評価器を通る。表はウォームアップ後に各シェルを交互に測った 15 回の中央値。

After restoring length, case and pattern operations in stored subscripts, the same M1 driver measured 12,000 reads of a nameref to `a[${#args[@]}]`. Resolving the entire subscript as an array count reduced the median from 16.535 to 14.623 ms. GNU Bash 5.3.20 measured 40.502 ms. Each local Cargo release executable was 2,412,064 bytes. 初回実装は長さの展開ごとに単語を生成していた。添字全体が配列の長さであり、要素数が既知の場合は、数値を直接返す。[Reproduction driver](../tests/review_r2_language.py)

### Static case arms and shell assignments (2026-11-29)

Apple M1, Darwin 27.2.0 arm64, local temporary directory, native release, GNU Bash 5.3.20. The table gives median milliseconds from launch to verified output over seven rotating samples after one warm-up. Each command used `--noprofile --norc -c`, `LC_ALL=en_US.UTF-8` and `PATH=/usr/bin:/bin`. The baseline was rebuilt from the PR #58 working tree immediately before this pattern/exec pass. Changes by other reviewers were present, so the small differences outside the static-case row cannot be attributed to this cache.

| Workload | Baseline | Revised | Bash |
|---|---:|---:|---:|
| 20 static extglob arms, last matches, 3,000 calls | 24.318 | 9.559 | 46.140 |
| Delete `é?` from 256 copies of é, 40 times | 5.956 | 5.621 | 20.124 |
| `x="$a$b"`, 12,000 assignments | 9.885 | 10.051 | 31.550 |
| `a[2]=$i`, 12,000 assignments | 10.568 | 10.834 | 29.884 |
| `a+=($i)`, 12,000 appends | 12.146 | 11.338 | 32.590 |

To reproduce the case workload, generate a script with the following Python and run it with each shell. The expected output is 19. The min–max timings were 23.784–28.688 ms for baseline, 8.719–10.528 ms for revised, and 43.240–54.218 ms for Bash. The baseline executable was 2,412,064 bytes. A later combined-check build was 2,412,192 bytes, and Bash was 873,872 bytes.

```python
print("shopt -s extglob\nf() { case \"$1\" in")
for i in range(20):
    print(f"@(a{i}|b{i})) hit={i};;")
print('esac; }\nfor ((i=0;i<3000;i++)); do f b19; done; echo "$hit"')
```

### R2 parser and expansion follow-up / パーサ・展開追試

Apple M1 macOS native release executables, GNU Bash 5.3.20, one discarded warm-up and seven interleaved measured runs per program, deterministic shuffled order, process startup included. Every run checked stdout, stderr and exit status. The earlier and updated Tonari builds measured 2,412,064 and 2,428,768 bytes; the GNU executable measured 873,872 bytes. Values are median elapsed milliseconds with the observed range in parentheses.

| Workload | Earlier Tonari | Updated Tonari | Bash |
|---|---:|---:|---:|
| POSIX multiword aliases, 1,200 definitions | 41.44 (38.24–47.77) | 8.15 (6.61–9.78) | 13.07 (11.47–15.61) |
| Indexed array declaration, 4,000 operands | 19.79 (18.53–22.53) | 7.41 (6.66–13.10) | 17.98 (14.41–21.63) |
| Array length in loop header, 12,000 iterations | 13.19 (12.35–17.28) | 7.92 (7.57–8.77) | 40.55 (37.49–45.05) |
| Single-entry associative slices, 1,000 reads over 500 entries | 82.66 (73.21–119.97) | 8.25 (7.07–9.06) | 95.36 (84.61–135.14) |

Run the four workloads in tests/review_r2_language.py with the benchmark switch. The development host also had other work running, so use interleaved medians to compare programs. POSIX alias definitions met the two-thirds upper target. The other three workloads also met the one-half target.

Apple M1 上で 3 種の実行ファイルの実行順を毎回変え、出力と終了状況を照合しました。各値は 7 回の中央値と最小・最大値です。

### Job notifications and trap dispatch (2026-11-29)

Native Apple M1, Darwin 27.2.0 arm64, Rust release and GNU Bash 5.3.20, `LC_ALL=C`, `PATH=/usr/bin:/bin`. Median elapsed milliseconds from starting each shell with `--noprofile --norc -c` until its stdout printed the expected marker, one warm-up and seven rotating samples. The baseline predates the pattern and execution pass on PR #58. The revised build includes concurrent changes to other subsystems. Sizes were 2,412,064 / 2,445,296 / 873,872 bytes.

| Workload, 20,000 iterations | Baseline | Revised | Bash |
|---|---:|---:|---:|
| `set -mb`, four background `sleep .4` children, loop body `:` | 38.425 | 23.792 | 59.349 |
| Nonempty INT and TERM traps, loop body `: a b` | 8.913 | 9.101 | 40.102 |
| Dynamic `case beta in $p1\|$p2) :;; esac`, patterns a* and b* | 15.187 | 14.910 | 44.678 |
| `shopt -u globasciiranges`, loop body `:` | 8.306 | 8.217 | 35.989 |
| `f(){ :; }`, loop body `f arg` | 11.850 | 12.054 | 63.356 |

The notification sample's ranges were 23.394–95.738 / 10.239–26.093 / 49.676–91.147 ms. The runner read the output marker before waiting for all children to finish. Unconditional kernel polling previously visited each live child at every statement. The common signal-disposition path now polls on state changes. The trap-only samples measured 8.464–9.931 / 9.000–9.436 / 39.303–50.394 ms. Caching the trap-table predicate did not show an elapsed-time gain with two actions.

### Shell level during command substitution

On 2026-11-29, a MacBook Air M1 running macOS 27.2.1 compared native release executables with `LC_ALL=C`, `PATH=/usr/bin:/bin` and no inherited `SHLVL`. Each fresh shell ran `for ((i=0;i<32;i++)); do v=$(/usr/bin/printenv SHLVL); done; echo "$v"`. After one warmup, the driver shuffled each round's order, checked output and status, and measured nine runs.

| 32 captures | Median wall time | Observed range | Printed level |
|---|---:|---:|---:|
| Previous local Tonari release | 81.892 ms | 77.708–118.194 ms | 1 |
| Revised Tonari, direct capture | 86.269 ms | 78.490–350.127 ms | 0 |
| Revised Tonari, `set -u` before the loop | 128.799 ms | 114.484–301.782 ms | 0 |
| GNU Bash 5.3.20 | 147.430 ms | 131.401–167.971 ms | 0 |

All variables in the loop were set before they were read. Enabling `nounset` selects the general command-substitution path in Tonari. The direct capture retained the same child environment and avoided starting a separate shell process for each substitution. Compiler activity on the host widened the timing ranges.

macOS arm64 の実機で、同じシェル内のコマンド置換を 32 回計測した。修正版は高速経路でも通常経路でも参照 Bash と同じレベル 0 を返した。高速経路では置換ごとにシェルプロセスを起動する必要がなく、中央値は通常経路の 128.799 ms に対して 86.269 ms だった。並行してビルドが走っていたため、表には全サンプルの範囲も示した。

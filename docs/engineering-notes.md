# Engineering notes / 開発知見

<a id="marked-resize"></a>
## 2027-01-02 · Resizing an edited command / 編集中の幅変更

On macOS arm64, Tonari 1.0.3 at `c685fc67` with `PS1='host> '` and
`echo 0123456789 abcdefghij ABCDEFGHIJ klmnopqrst` before Enter
wrote 49 + 5 cells at width 50. At 30 it sent CR, CUU 1, ED 0 twice.
Replaying the PTY bytes with bcon's unmarked editor rule left
`host> echo 0123456789 abcdefgh` above the draft. The 49-cell hard
row had split in two. CUU 2 would erase previous output on a clipping
terminal. A cursor report alone cannot distinguish reflow above the
prompt from reflow within it.

bcon `8c834ba` (`Grid::edited_row`, `handle_osc_133`) fixes rows from A
until C while reading keys. Mark the prompt and input on bcon and kitty,
restore clipped upper prompt rows, and end the region before handing
control to a command or callback. Keep conservative cursor movement
elsewhere. At a key boundary resume the editing loop directly. A partial
key or paste still needs repainting before the decoder waits again.
After a shell binding, re-read the terminal size. In
`test_resize_mark_during_binding` a nested `read -e` consumed SIGWINCH
and the restored 40-cell draft otherwise stayed on one row at width 30.
In `test_resize_marks_cover_one_submission`, a paste ending in `false`
must yield D;1 after the last program. Closing at the first program
gave D;0. Ctrl-X Ctrl-E and vi v must carry the external editor's C
through execution. A second C/D pair loses the output association in bcon.
See [PTY measurements](benchmarks.md#marked-resize) and
[coverage](compatibility.md#marked-resize).

macOS arm64 の Tonari 1.0.3（`c685fc67`）で上記の入力を確定せずに
80 → 50 → 30 桁と変更した。50 桁では 49 + 5 セル、30 桁では
CR・1 行上移動・画面末尾までの消去を 2 回出力した。bcon の印なしの
規則で PTY 出力を再生すると、49 セルの行が分割され、先頭 30 セルが
残った。一律に 2 行戻ると切り取り型で直前の出力を消す。現在位置だけでは
プロンプトより前の折り返しと入力内の折り返しを区別できない。

bcon の上記実装ではキー入力中に A から C までの編集範囲が固定される。
bcon と kitty ではプロンプトと入力開始に印を付け、切れた上段も復元する。
コマンドやキー割り当てなどに端末を渡す前に編集範囲を閉じる。
それ以外では上に戻る量を増やさない。通常のキー待ちでは編集ループで
一度だけ描画し、キー列や貼り付けの途中では読み取り再開前にも描画する。
`test_resize_mark_during_binding` では入れ子の `read -e` が SIGWINCH を
消費し、30 桁に縮めても元の 40 セルが 1 行に描かれた。キー割り当てから
戻った時点で端末サイズを再取得する。
`test_resize_marks_cover_one_submission` では貼り付けの最初のコマンドで
閉じると、末尾が `false` でも D;0 になった。最後まで待って D;1 を返す。
Ctrl-X Ctrl-E と vi の v では外部エディターに渡す時点の C を実行まで
引き継ぐ。C/D を二度出すと bcon で出力とプロンプトの対応が失われる。
[計測](benchmarks.md#marked-resize)・[確認範囲](compatibility.md#marked-resize)を参照。

## 2026-12-30 · Remembering the substitution delimiter / 置換の終端を記憶する

Following the [re2c state example](https://github.com/skvadrik/re2c/blob/4.2/examples/rust/state/push.re#L17-L69),
carry the opening quote flag in `ShortHeader`. This removes the second
search for `$(`. Consume the flag on the first continuation, including
a failed match. Keep the outer nesting check active. Later lines such
as `)` and `fi` can be here-document data. Check both output and the
next `read` with `test_pipe_body_fragments_return_stdin_to_read`.
[Native comparison](benchmarks.md#remember-subst-close)

開始時の引用符の有無を保存し、`$(` の再探索を省いた。直後の行だけで使い、
一致しなければ深さの検査を残して通常の解析に戻る。さらに後の行の `)` や
`fi` はヒアドキュメントの本文かもしれない。上記の試験で出力と次の
`read` の内容を確認できる。

## 2026-12-30 · Closing a simple substitution / 単純な置換の終端

[re2c's refill example](https://github.com/skvadrik/re2c/blob/4.2/examples/rust/state/push.re#L17-L69)
keeps the scanner state across reads. In `BodyFragment::extend`,
`body_opener` already checked the words before and after the final
`$(`. When the second line consists of independent words and the
matching close, skip the temporary parse even for a nonempty opening
line. The complete compound is still parsed. See [timings](benchmarks.md#simple-subst-close)
and `test_pipe_body_fragments_return_stdin_to_read`. The test must put
`; fi` on a later line to exercise this path.

開始行の最後の `$(` の前後は検査済み。2 行目が独立した語と対応する
閉じ括弧だけなら、一時的な解析を省き、複合コマンド全体の解析は残す。
試験では `; fi` を後ろの行に置き、後続の `read` が入力を受け取ることも確認する。

Separate observation on WSL2 x86-64, `/tmp/tonari-next.MZjTA2eG/base`
(`b1c26c8`). With the writer held open, `if true; then\nx=$(printf A\nprintf B | )\n`
with real newlines waits until EOF and can consume following input.
Bash 5.3.20 exits 2 immediately. This also reproduces outside a compound
with `x=$(printf B | )`. Cause unconfirmed.
別件。上のパイプ末尾の構文エラーで、変更前の Tonari は EOF まで待ち、
Bash は直ちに 2 で終了する。単独でも再現。原因未確認。

## 2026-12-30 · System profiles and terminal tests / システム設定と端末試験

During the [combined release checks](benchmarks.md#parser-glob-pipe-release)
on Pengwin WSL2, the first GNU run at `f900ed4`
(`/tmp/tonari-loops.GNvekRr9/together-gnu`, `5.2.0(1)-tonari`)
reported 12 failures and one error across 11 tests. All reproduced
on `22a4fb7` (`/tmp/tonari-loops.GNvekRr9/base-gnu`). With a symlink
to a folder, typing `pick syml` showed `ink/` instead of `ink` in
`test_accepted_completion_uses_argument_separator`. Bash 5.3.20 also
produced `symlink/X|` instead of `symlinkX|` after Tab and X.
`/etc/inputrc` sets `mark-symlinked-directories On`. The Alt-Enter
test did not create `firstX`. Other failures involved completion,
the picker, reverse search and styled prompts. Login tests got
`Welcome to Pengwin` or a missing `rbenv` diagnostic.

All 11 passed on the baseline with an empty inputrc and profile.d
mounted only inside the test process tree. Individual causes remain
unconfirmed. Reproduce with and without the mounts below, filtering
with `-k accepted_completion_uses_argument_separator -k distribution_login_profile`
for two examples. No host settings were changed.

Pengwin の WSL2 で GNU 版の全件試験中に発生した 11 項目の失敗 12 件と
エラー 1 件は、変更前にも全て再現した。`pick syml` の薄い表示に末尾の
スラッシュが加わり、Bash でも確定結果が変わった。Alt-Enter 後のファイルが
作られず、補完・検索・プロンプトにも差が出た。ログイン時には Pengwin の
挨拶や `rbenv` の診断が混ざった。試験内だけで下記の 2 箇所を空にすると
変更前の 11 項目が全て通った。個々の原因は未確認。ホストの設定は変更していない。

```sh
temp=$(mktemp -d)
mkdir "$temp/profiles"
touch "$temp/inputrc"
REFERENCE_BASH="$bash53" bwrap --bind / / --dev-bind /dev /dev \
  --ro-bind "$temp/inputrc" /etc/inputrc --ro-bind "$temp/profiles" /etc/profile.d \
  -- /usr/bin/python3 tests/shell.py "$new"
rm "$temp/inputrc"
rmdir "$temp/profiles" "$temp"
```

## 2026-12-30 · Job control during distribution checks / 配布版試験中のジョブ制御

On x86-64 WSL2 Linux, the first full musl run of
`7cf6975` (`5.2.0(1)-tonari`,
`/tmp/tonari-loops.GNvekRr9/dist-release/target/x86_64-unknown-linux-musl/release/tonari`)
failed `test_audit117_terminated_stopped_job` once. Stop a foreground
`/bin/sh -c 'echo job""READY; exec sleep 5'` with Ctrl-Z after the
marker, then enter `kill %1; fg; echo job''STATUS=$?`. Expected
`jobSTATUS=143`. Observed `fg: current: no such job`, `jobSTATUS=1`
and a termination notification. In `src/jobs/builtins.rs` this
diagnostic means selection of the current job failed. Why it failed
is unconfirmed. The case passed 80 then 800 isolated repetitions on
each of `22a4fb7` and `7cf6975` with ordinary scheduling. Pinning the
driver and its children to CPU 18 reproduced the same diagnostic on
both builds, 6/300 on the baseline and 5/300 on the new build in
repeated unittest suites. This predates the changes. To exercise it,
repeat `taskset -c 18 python3 tests/shell.py "$new" -k audit117_terminated_stopped_job`.

WSL2 Linux x86-64 の musl 版の初回全件試験で、上の起動コマンドの
出力後に Ctrl-Z で停止して `kill %1; fg` を実行すると、期待値 143 に対して
現在のジョブを選べず 1 が返り、その後に終了通知が出た。原因未確認。
通常の単独試験では変更前後とも 80 回、さらに 800 回繰り返しても再現せず。
CPU 18 に固定すると変更前 300 回中 6 回、変更後 300 回中 5 回で同じ診断が出た。
今回の変更前からある現象として切り分けた。

## 2026-12-30 · Words after a substitution opener / コマンド置換の開始行にある語

The [re2c refill example](https://github.com/skvadrik/re2c/blob/4.2/examples/rust/state/push.re#L17-L69)
suggests retaining the state needed to resume at a line break. For
`x=$(echo one` in a piped compound, `body_opener` can recognize an
unfinished substitution when both sides of the opener contain only
independent words. Look for the **last** `$(` because an earlier one
can be literal text in single quotes. Leave ambiguous syntax and NUL
bytes to the parser. A nonempty body still needs fragment validation
on closing, and the enclosing command is parsed before execution.
[Timings and the rejected first split](benchmarks.md#piped-subst-inline)

パイプで届く複合コマンドでは、`x=$(echo one` のように開始行に語があっても、
`$(` の両側が独立した語だけなら未完の状態を保存できる。先に単一引用符内の
`$(` が現れる場合に備え、末尾から探す。判定が曖昧な構文や NUL はパーサーに
任せる。本文があるときは閉じる行で断片を検査し、実行前に全体を解析する。

Check a literal opener repeated 3,000 times, a following `read`,
a here document and errors while stdin stays open in `tests/shell.py`.
単一引用符を含む入力の 3,000 回反復、後続の `read`、ヒアドキュメントと
入力が開いたままの構文エラーは次で確認できる。

```sh
python3 tests/shell.py "$new" -k piped_compound_commands_are_read_once \
  -k pipe_body_fragments_return_stdin_to_read -k piped_syntax_errors_do_not_wait_for_more_input
```

## 2026-12-30 · Linux pipe capacity and lastpipe traps / Linux のパイプ容量と lastpipe のトラップ

[GNU Bash](https://github.com/gnu-mirror-unofficial/bash/blob/9439ce094c9aa7557a9d53ac7b412a23aa66e36b/redir.c#L432-L451)
checks pipe capacity for here documents. For a plain foreground
`printf` or `echo`, use the bound on rendered bytes after validating
the format. Above `PIPE_BUF`, check the actual capacity of the private
Linux pipe and verify that it is empty. [Capacity alone](https://man7.org/linux/man-pages/man2/F_GETPIPE_SZ.2const.html)
cannot predict the remaining usable space. [Linux packs the write into
pages](https://github.com/torvalds/linux/blob/v6.12/fs/pipe.c#L423-L520).
Set only the writer nonblocking and never replay partial output. Require
the parent to hold the unused reader and exclude tracing because `PS4`
can execute code. If any check fails, launch the child normally.
[Measurements and controls](benchmarks.md#pipeline-capacity-1230)

Linux の空のパイプに限り、組み込みの出力の上限が `PIPE_BUF` を超えても、
実際の容量と未読データの有無を確認して読み手の起動前に書く。親が
読み端を保持し、`PS4` の展開がない場合に限定する。書き端だけを
ノンブロッキングにし、書いたデータは再送しない。検査に通らなければ
従来の子プロセスで実行する。

Review reproduced a missing `CHLD` on x86-64 WSL2. With the
[one-byte witness](compatibility.md) the `22a4fb7` executable
`/tmp/tonari-loops.GNvekRr9/base-gnu` printed `x/0` instead of `x/1`.
The capacity trial extended it to 16,384 bytes. Even after retaining
a child for functions, `/tmp/tonari-loops.GNvekRr9/c3-gnu`
(`5.2.0(1)-tonari`) missed the trap in
`test_lastpipe_read_subscript_installs_child_trap`. With 100,000
bytes and the target `y[${ trap "seen=1" CHLD; echo k; }]` the array
count and callback flag were `1/0` instead of `1/1`. The tail can
install a trap before collection. Keep the child unless the tail is
a simple status builtin or a plain read with literal options and
ordinary variables. Check both literal and expanded subscript targets.

`lastpipe` の最後の段は子の回収前にトラップを追加できる。1バイトの
既存の差が試作では16,384バイトでも発生し、関数に対策した後も配列の
添字から設定した `CHLD` が届かなかった。末尾が単純な状態を返す組み込み、
または固定オプションで通常の変数に読む `read` の場合以外は子を残した。
添字を直接書いた場合と引数展開で渡す場合の両方で `1/1` を確認した。

## 2026-12-30 · Command substitutions after arguments / 引数に続くコマンド置換

After `e846767`, `printf "%s" "$(` at the end of a physical line
still reparsed the entire outer compound on each occurrence. Apply
`self_contained_words` to the prefix, after dropping the optional
opening double quote. A reserved word, operator, comment or other
unresolved syntax still needs the enclosing parser. The same
[fragment measurements](benchmarks.md#piped-subst-arguments) cover
simple assignments, arguments and declarations.

代入だけに使っていた読み取り状態を、単純な引数列の後に置換が続く場合にも
使う。予約語や演算子、コメント、未完の構文がある場合は全体の解析に戻す。

Review caught a regression in `/tmp/tonari-loops.GNvekRr9/prefix-gnu`
(`5.2.0(1)-tonari`, trial based on `e846767`, Linux x86-64 WSL2).
Write `b"if :; then\necho 'a\0' $(\n"` to an open pipe. Previous
Tonari reported `NUL in command text` and exited 2. The trial waited
until EOF because the single-quote scan skipped the NUL. Reject NUL
and embedded newlines before the shortcut. Both new witnesses in
`test_piped_syntax_errors_do_not_wait_for_more_input` now exit 2 before EOF.
Bash 5.3.20 skips NUL on streamed input.

単一引用符内の NUL を読み飛ばすため、試作は即時エラーのはずの入力で
EOF まで待った。先頭部分に NUL または途中の改行があれば全体の解析に
戻す修正を行い、開いたパイプの2例で終了コード2を確認した。
Bash はパイプの NUL を読み飛ばすので、この2例は Tonari だけで検査する。

## 2026-12-30 · Share globstar traversal across literal extensions / 再帰 glob の固定拡張子を一度の探索で照合

[fast-glob 3.3.3](https://github.com/mrmlnc/fast-glob/blob/3.3.3/src/managers/tasks.ts#L62-L89)
groups patterns by directory after brace expansion. At `f4634ed` Tonari
visits every directory twice for `tree/**/*.{rs,txt}`. The shared walk runs
`descendants` once and sorts each result group separately. The lexer
already unquotes a literal directory prefix. Reusing that prefix directly
preserves literal wildcard characters. Repeated extensions retain their
own groups. Other brace forms and name references in expansion settings
keep per-alternative evaluation. See [argv and timing checks](benchmarks.md#glob-extensions).

`f4634ed` では `tree/**/*.{rs,txt}` で各ディレクトリを2回開く。
fast-glob の起点別のグループ化を参考に、固定拡張子だけのリストを
`descendants` の1回の探索で照合した。引用を解除済みの親パスは
そのまま使い、拡張子ごとに並べ替え、同じ拡張子の重複も残す。
設定値が名前参照の場合や、展開に副作用があり得る語は従来どおり
1語ずつ処理する。[引数と速度の検証](benchmarks.md#glob-extensions)

## 2026-12-30 · Name references during ordinary globbing / 通常の glob と名前参照

Separate reproducible observation on Linux x86-64 WSL2, Tonari 1.0.2
(`5.2.0(1)-tonari`, `/tmp/tonari-loops.GNvekRr9/g2-gnu` at `f4634ed` and
`/tmp/tonari-loops.GNvekRr9/brace/trial/tonari`) and GNU Bash 5.3.20.
In a directory containing just `a.rs` and `b.txt`, run

```sh
shopt -s globstar
unset LC_ALL
declare -n GLOBSORT='arr[RANDOM]'
RANDOM=49
set -- **/*.{rs,txt}
echo "$1 $2 $RANDOM"
```

Bash prints `a.rs b.txt 4347`. Both Tonari versions print `a.rs b.txt 5766`.
Spelling the patterns separately as `**/*.rs **/*.txt` gives the same
difference. Replacing `GLOBSORT` with `LANG`, `LC_ALL`, `LC_COLLATE` or
`LC_CTYPE` reproduced it under C.UTF-8. Cause unconfirmed.

別件。上の入力で Bash 5.3.20 は `4347` を返すが、変更前と試作版の
Tonari はどちらも `5766` を返した。波括弧を使わず2個のパターンを
別々に書いても同じ差になる。ロケール変数への名前参照でも再現。
原因未確認。

## 2026-12-30 · Long lines and function boundaries / 長い行と関数の終端

[esbuild's line tracker](https://github.com/evanw/esbuild/blob/master/internal/logger/logger.go#L1163-L1190)
reuses a known line range. Tonari passes the entire remaining suffix
to `lex_words` at each command substitution. In `with_source_lines`
check existing coverage before trimming or searching that suffix.
Remember an already scanned single line for the duration of lexing.
A separate scoped range leaves `FIRST_LINE` and alias mappings untouched.

For `f() { x=$(echo first)` the opening brace already identifies the
outer delimiter. `compound_boundary` previously tried closing parentheses
in subsequent assignments, reparsing successively longer prefixes.
Use the same function-header check as `file_compound`. Only the parser
can accept a candidate. [Measurements](benchmarks.md#parse-subst-lines)

置換のたびに未読部分の末尾まで改行を探していた。既存の改行索引か、
現在の字句解析で1行と確認済みの範囲に入れば再走査を省く。
関数の先頭行にコマンド置換もある場合は、内側の `)` ごとに先頭から
解析し直すのを避け、関数の `}` を先に探す。終端はパーサーが検証する。

Review found a regression on x86-64 WSL2 in
`/tmp/tonari-loops.GNvekRr9/line2-gnu` (`5.2.0(1)-tonari`,
experimental build from `22a4fb7`). With the following file on stdin,
the new probe printed `<//>` without a warning. Bash 5.3.20 and
the baseline printed `<A/)/}>` and one here-document warning.

```bash
f() { : $(:)
: $(: <<A
A)
}
read a; read b; read c
A
)
}
echo "<$a/$b/$c>"
```

Confirmed cause and fix. The speculative parser lost `SHARED_INPUT`
and treated `A)` as data until the later `A`. Scope it across both
lookahead paths and restore it before execution. Run
`test_function_lookahead_keeps_compact_heredoc_input` with and without
9,000 bytes of padding. Named files and `-c` still prefer the later
exact delimiter as [documented](compatibility.md).

試作では通常ファイルを標準入力にすると、先読み中に共有入力の設定が外れ、
後続の `read` に渡す3行を消費した。2種類の先読み中にもこの設定を保ち、
実行前に戻して修正した。ファイル名指定と `-c` は従来どおり後の完全な
終端を優先する。

## 2026-12-30 · Prefill a new pipe with builtin output / 組み込みの出力を空のパイプに先に書く

[GNU Bash checks](https://github.com/gnu-mirror-unofficial/bash/blob/9439ce094c9aa7557a9d53ac7b412a23aa66e36b/redir.c#L432-L451)
whether a here document can fit before starting a reader. Tonari already
uses the platform's `PIPE_BUF` for a fresh here-input pipe. Apply the
same bound in `execute::start` for plain `printf` and `echo`, retaining
the existing exclusions for input, job control, background execution,
traps and redirections other than merging stderr. The parent still owns
the unused reader. Larger writes need a live consumer and keep their
child. Check `test_pipeline_builtin_prefill_boundaries` and the
[interleaved comparison](benchmarks.md#pipeline-prefill-1230).

GNU Bash のヒアドキュメントでは読み手の起動前に書き切れるかを調べる。
Tonari のヒアドキュメントが使う `PIPE_BUF` を、副作用のない `printf` と
`echo` にも適用した。親がまだ読み端を保持する空のパイプに限定し、
大きな出力・ジョブ制御・バックグラウンド・トラップ等は従来どおり
子プロセスで処理する。

Each `echo` argument adds at most one separator or final newline.
Allow one byte for no arguments. For a finite bound, limit the length
of the `printf` format itself before scanning it. Review found that
scanning large formats twice slowed writes through duplicated descriptors.
The [capacity probe](benchmarks.md#pipeline-prefill-1230) on here strings
did not consistently improve the existing nonblocking path.

`echo` の区切りと末尾の改行は引数ごとに最大1バイト、引数なしなら
1バイトを見込む。FD 複製での長い書式の二重走査は遅くなるので、
`printf` の書式自体も走査前に長さを制限する。ヒアストリング用の
容量照会は安定して速くならず見送った。

## 2026-12-30 · Count printf format passes / printf の書式を適用する回数

[GNU Bash's printf loop](https://github.com/gnu-mirror-unofficial/bash/blob/9439ce094c9aa7557a9d53ac7b412a23aa66e36b/builtins/printf.def#L300-L311)
repeats the format while arguments remain. Tonari's
`session::printf::render` treats a missing `%s` as an empty string.
A format with 64 `%s` fields and 64 one-byte values emits 64 bytes.
The earlier upper bound was 8,256 and forced a child for this pipe.

Count `%s` fields during `PlainOutput::new` validation. Charge all
literals for a partial final pass, or just one pass without fields.
Each value contributes its bytes once if there are any fields.
Count `%%` and `\n` as one byte each. Keep other escapes at their
spelled length. In particular `\%s` emits a backslash and still
consumes a value. Only narrow the bound on validated formats.
A bad estimate could block the writer before the reader starts.
See `test_pipeline_printf_repeated_formats` for pipe and fd 3 checks
and the [timings](benchmarks.md#pipeline-format-1230).

GNU Bash と同じく、書式を引数が残る間だけ繰り返し、不足する `%s` は
空文字列で埋める。64 個の `%s` に 1 B ずつ渡すと出力は 64 B だが、
以前は 8,256 B と見積もって子プロセスを起動していた。
検証時に `%s` の個数を数え、最後の端数でもリテラル分は全て加える。
変換がなければ書式は 1 回だけ。 `%%` と `\n` は各 1 B、それ以外の
エスケープは元の長さで見積もる。`\%s` はバックスラッシュに続く
変換を消費する。過小評価は読み手の起動前に書き込みを止める恐れが
あるため、検証済みの書式に限り、パイプと FD 3 の両方で確認した。

## 2026-12-30 · Resume short command substitutions / 短いコマンド置換の続き

The [multiline substitution control](benchmarks.md#pr150-pipe-control)
reparsed the entire enclosing compound for each assignment. The
[re2c Rust example](https://github.com/skvadrik/re2c/blob/4.2/examples/rust/state/push.re#L17-L69)
keeps a token and its pending state during a refill, and
[mvdan/sh](https://github.com/mvdan/sh/blob/v3.13.0/syntax/parser.go#L1393-L1401)
preserves the enclosing context across a nested command. For Tonari,
`BodyFragment::extend` already has this state for array openers.
Use it for an exact `$(` or `"$(` on its own or after a simple `=`
or `+=` assignment. Alias, history, stack and syntax depth guards
still apply. A here-document requiring input from the outer reader
returns control to the full parser. Execution always uses the complete
original source. The second trial skips building a throwaway syntax tree
for a two-line substitution when the closing line contains only
`self_contained_words` and the matching delimiter.

複数行のコマンド置換を含む代入のたびに、外側の複合コマンドを
先頭から解析していた。配列の開始行で使う未完の状態を、単独または
単純な代入・追記の右辺にある `$(` と `"$(` にも使う。別名、履歴、
スタック、構文の深さの制約を維持し、外側の読み取りが必要な
ヒアドキュメントは全体の解析に戻す。次の行が独立した語と対応する
閉じ記号だけなら、確認用の構文木も作らない。実行時には元の入力全体を解析する。

[Timings and verification / 計測と検証](benchmarks.md#piped-command-substitutions)

### 2026-12-30 · Separate observation / 別件

With the pipe writer held open on Linux x86-64 WSL2,
`/tmp/tonari-loops.GNvekRr9/base-gnu` (`22a4fb7`, `5.2.0(1)-tonari`)
and both substitution prototypes waited on
`if :; then\nx="$(\nif)"\n` with physical newlines. GNU Bash 5.3.20
reported a syntax error at `)` and exited 2 before EOF. Tonari reported
an unfinished compound command at EOF. Reproduced locally, cause
unconfirmed. Replacing the inner `if` with `;` gave the expected immediate
error in both shells.

パイプの書き手を閉じずに上記を実行すると、GNU Bash は `)` の位置で
すぐに終了コード2を返し、Tonari は変更前と試作2版で EOF を待った。
再現済み、原因未確認。内側の `if` を `;` にすると両方とも直ちにエラーになった。

Independent review also reproduced the wait on `if :; then\nx=$(\n: &&)\n`,
`: |)` and `for 3)` in the same open pipe, on the base and adopted
build. Bash 5.3.20 exited 2 immediately. Cause unconfirmed.
同じパイプで引用のない置換の `: &&)`、`: |)`、`for 3)` でも
変更前後とも待機した。Bash は直ちに終了した。原因未確認。

## 2026-12-30 · Match during globstar descent / 再帰探索中の照合

Following [Bun's walker](https://github.com/oven-sh/bun/blob/bun-v1.4.0/src/glob/GlobWalker.rs#L1737-L1759),
`paths` now feeds names to the next wildcard while `descendants` has
the directory open. Apply the wildcard's prefix filter only to matches.
A directory that fails it may still contain a match. A symlink below an
explicit prefix can supply names for that component without recursively
following it. Keep the two passes for `GLOBSORT=nosort` because the stack
changes discovery order. Keep separate matches from different paths
through `**/a/**`. [Checks and timings](benchmarks.md#glob-one-walk)

`**` で列挙した名前を次のワイルドカードにも渡す。接頭辞に合わない
ディレクトリにも探す名前があり得る。明示した親の下のリンクは次の
1要素の照合に使えても再帰しない。列挙順が見える `nosort` は従来の
2回の探索を維持し、複数の `**` の対応の違いで生じる重複も残した。

Separate observation on Linux x86-64 WSL2, reproducible on
`/tmp/tonari-loops.GNvekRr9/base-gnu` (`22a4fb7`, `5.2.0(1)-tonari`)
and the candidate. In an empty directory run
`mkdir a; touch file a/file; ln -s a link; shopt -s globstar; echo **//file`.
GNU Bash 5.3.20 prints `a/file link/file`, Tonari prints `a/file file`.
With `**/file` both give `a/file file`. Cause unconfirmed.

別件。上の例で区切りが2個のとき、Bash はリンク先を含め、Tonari は
変更前後とも直下のファイルを含めた。区切り1個では一致。再現済み、原因未確認。

## 2026-12-30 · Where recursive globs revisit directories / 再帰 glob で同じ場所を開く理由

At `48e5ce4`, [`paths`](../src/pattern.rs) collects directories with
`descendants` for `**`, then calls `visit_names` again for the next
wildcard. `Field::finish` repeats the walk for each brace alternative.
Linux already batches names with `getdents64`. The
[open counts and argv check](benchmarks.md#glob-open-counts) suggest
testing [Bun's traversal and fast-glob's grouping](performance-references.md#directory-walks)
separately. Check dotfiles, symlinks, duplicate matches and order within
each group before timing `glob-recursive`. Run
`python3 tests/shell.py target/debug/tonari -k test_glob_options_and_recursive_symlinks`.

`**` で `descendants` がディレクトリを集め、次のワイルドカードで
`visit_names` が同じ場所を開く。波括弧でパターンが増えると、その都度
`Field::finish` から探索する。Linux は既に名前をまとめて読んでいる。
[オープン回数と引数の検証](benchmarks.md#glob-open-counts)から、探索中の
名前照合と、複数パターン間での列挙の共有を別々に試す価値がある。
隠しファイル・リンク・重複・各展開内の順序を守った場合の速度は未測定。

## 2026-12-30 · Long IFS near the end of a field / 長い IFS と入力の末尾

PR #150 review of `8a35c85` found two costs in `word::long_separators`.
With 127 colons and U+10FFFD in `IFS`, 126 evictions scan 16,506 bytes.
For `!aġš` repeated 32 times this leaves one character. Building a
139,264-byte bitmap for it costs more than another search. Use the
remaining byte count to gate construction and keep using an existing
bitmap to the end. Keep two displaced results so a cycle of three keys
can reuse hits and misses. With more colliding keys, a previous hit
justifies checking the first eight scalars before preparing a finder.
Always search the full set on a prefix miss. The callback still stops
the scan on request.

PR #150 の初版で、`IFS` にコロン127個と U+10FFFD、入力に `!aġš` を
32回指定すると、最後の1文字の直前で探索量が上限を超え、139,264 B の表を
作っていた。残りのバイト数で作成を判断し、作成済みなら末尾まで使う。
同じ場所に入る3文字には、追い出された2件の一致・不一致を再利用する。
さらに多くの文字が衝突する場合、前回一致していれば先頭8文字を先に調べる。
そこになければ全体を検索し、呼び出し側が終了を指示したら走査を止める。

Check both sides of the cutoff and the late match with
`REFERENCE_BASH="$bash53" python3 tests/shell.py "$new" -k long_ifs`.
`set --` と `read` の2形式で境界前後と末尾の区切りを照合した。
[Timing and controls / 計測と対照例](benchmarks.md#pr150-ifs-review)

## 2026-12-30 · Separate observations during PR #150 review / PR #150 のレビューで確認した別件

Reproduced with both `/tmp/tonari-merge.AAllJdQs/base-release` (`15e8240`)
and `head-release` (`8a35c85` in the same directory), `5.2.0(1)-tonari`
on Linux x86-64 WSL2, C.UTF-8. Reference GNU Bash 5.3.20. Both
revisions exhibit these differences. Causes remain unconfirmed.

- `a=1; printf '<%s>' "${a[@]}$((a++))" "$a"` prints `<21><2>`
  instead of `<11><2>`. With `unset a` and
  `printf '<%s>' "${a[@]}${a:=new}" "$a"` it prints `<newnew><new>`
  instead of `<new><new>`. The first expansion appears to see the later
  write. With `check` as `$0`, `"${00}" "${#00}" "${00:0:2}"` also
  gives `<><0><>` instead of `<check><5><ch>` without `set -u`.
- Feed the script below on stdin, first through a pipe and then from a
  regular file. Bash prints `1:E` with a here-document warning both
  times. Tonari does the same on the pipe and prints `2:z` without a
  warning on the file.
- For the quoted form, send `a="$(cat <<E\nx\nE)"\nread x\n:\necho "got $x $a"\n`
  with actual newlines through either input. Bash prints `got : x` and
  Tonari prints `got  x`. The line containing `:` should reach `read`.
- With `sep=:; declare -n IFS=sep; f(){ sep=Y; }; g(){ printf "<%s>" "$*"; }`,
  run `sep=, msg=$(f <<< x; g left right) eval 'printf "%s\n" "$msg"'`
  twice in a loop. Both Tonari versions print `<leftYright>` twice.
  GNU Bash prints `<left:right>` twice.
- A piped `if false; then` containing repeated multiline `x=$(` assignments
  still shows increasing work per statement. See the
  [separate control](benchmarks.md#pr150-pipe-control).

```sh
{
a=$(cat <<E
a
E)
read x
echo "1:$x"
exit
}
E
)
read y
echo "2:$y"
exit
}
z
```

Linux x86-64 WSL2、C.UTF-8 で変更前後の両方に再現した。引用した
`${a[@]}` に続けて同じ変数を書き換えると、スカラーや未設定の変数では
先の展開にも変更後の値が現れた。`${00}` とその長さ・部分文字列は
`set -u` なしでも `$0` と異なる。上の入力は通常ファイルを標準入力にした
ときだけ、パイプなら `read` に渡る `E` が渡らず、後の `z` まで進んだ。
引用付きの短縮終端ではどちらの入力でも `:` の行が `read` に渡らなかった。
`IFS` を名前参照にした上記の例では、結合に使われた文字が Bash の
`:` に対して `Y` だった。パイプで複数行のコマンド置換を繰り返す場合も、
変更前後ともに文あたりの時間が増えた。
いずれも原因未確認で、今回の変更とは別に記録する。

## 2026-12-30 · Combined verification after #149 / #149 後のまとめての検証

Compared the code at `6a1bd74` and review tree `539c8a33` on Linux
x86-64 WSL2. [Native distribution measurements](benchmarks.md#perf-loop-1230)
include the controls, file size and .text. No new dependency. Formatting,
174 Rust tests, Clippy with warnings denied and `cargo check --locked`
for `aarch64-unknown-linux-gnu` and `aarch64-apple-darwin` passed.
No native arm64 or macOS timings. Docker was unavailable.

`REFERENCE_BASH=/path/to/bash53 taskset -c 26,28,30 python3 tests/shell.py /path/to/tonari`
on the GNU builds gave 1,124 tests, 12 failures, 1 error and 10 skips
on the base. The final run gave 1,142 tests, 13 failures, 2 errors and
10 skips. The two extra names also failed on the base in separate reruns.
See the CHLD and export completion observations below. Rerunning 13
affected methods with the same final test driver gave 12 failures and
2 errors on the original executable and 12 failures and 1 error on the
candidate. Outstanding results include login profile output from Pengwin
and `rbenv` in `/etc/profile.d/ruby.sh`, Alt-Enter, completion, reverse
search and prompt editing. The complete local suite remains red.

Focused coverage of field splitting, replacement, slices, source arguments,
pipe input and array reads passed 125 tests on each of GNU and static musl
with Bash 5.3.20. Repeated on musl with Bash 5.2.37. An extra 600 scripts
(seed 20261230, eight edits each) compared assignment, append, `unset`,
`read`, `printf -v`, `mapfile` and `readarray` with mixed UTF-8 and empty
rows. Status, indices, contents, joins and slices matched Bash and the
base across both builds. Both memory-limit checks for array growth and
the 44 MiB replacement checks passed on the final builds.

Linux x86-64 WSL2 で配布版を含めて測定した。Rust の174件と関連する
シェル試験125件、4,800回の配列操作が通った。Linux arm64 と macOS arm64 は
コンパイル検査のみ。GNU 版の全体試験は1,142件中、失敗13・エラー2・スキップ10。
変更前の全体試験と比べて増えた2件も、変更前の実行ファイルで再現した。
ログイン設定・対話操作・子プロセス待機に関する既存の失敗は解消していない。

## 2026-12-30 · One interior record edit / 配列の途中の1行を編集する

Update to [the packed array measurements](benchmarks.md#retained-shell-memory).
The first change of byte length in the middle of `Records` previously
allocated one string per row. [Arrow's variable-length views](https://github.com/apache/arrow-rs/blob/57.0.0/arrow-array/src/array/byte_view_array.rs#L326-L338)
can refer to separate buffers, but a 16-byte view would double the
per-row offset storage on 64-bit systems. Keep the single end offset
and use [String::replace_range](https://github.com/rust-lang/rust/blob/1.96.0/library/alloc/src/string.rs#L2075-L2092)
once when the new row fits the allocation and is at most 64 KiB.
Adjust all following offsets. A second width change inside the array
uses the general representation to bound the cumulative work. Equal
width writes and last-row changes still take the original paths.
[Timing, memory and behavior checks](benchmarks.md#map-edit-1230)

On Linux x86-64 with `ulimit -v 45056`, `mapfile -t a <<< $'w\nx\ny'`
then `printf -v 'a[0]' '%16776960s' q` should leave `16776960/x/y`
for `echo "${#a[0]}/${a[1]}/${a[2]}"`. Rejected trial
`/tmp/tonari-perf2.DSnkv8DT/shift1` (`9a904b91`, `5.2.0(1)-tonari`)
aborted on an extra copy of the large value. The revised writer and the
base passed, including bounded and bulk reads. GNU Bash 5.3.20 needed
more memory under that limit. Compare normal behavior without the cap.

従来は配列の途中で1行の長さが変わるだけで全行を個別に確保した。全行に
16 B の参照を持つ案ではオフセットの領域が倍になる。既存の領域に収まる
64 KiB 以下の値なら、一度だけ後続の文字列と位置をずらす。2回目は通常の
配列に移して連続編集の計算量を抑える。同じ長さや末尾行の書き込みは従来どおり。
初案は上記の44 MiB制限で巨大な値を余分にコピーして異常終了した。修正版は
`printf -v` と行数制限の有無を変えた `mapfile` のすべてで成功した。

## 2026-12-30 · Intermittent suite results / 全体試験の非定常な結果

On Linux x86-64 WSL2, `tests/shell.py` against GNU Bash 5.3.20.
The executables below are `5.2.0(1)-tonari` under
`/tmp/tonari-perf2.DSnkv8DT/`.

- `last` (tree `49a8be90`), `test_process_substitution_wait_visible_to_inner_and_outer_wait`.
  Let a gated job exit 3, release a process substitution from the CHLD trap,
  `wait "$slow"` there and `wait -n -p got` outside. Reproduced the
  December 6 observation of `T42T42W3/isfast0` instead of `T42W3/isfast0`
  with exit status zero. In 18 interleaved retries on CPUs 26, 28 and
  30 it occurred zero times on `base` and once each on `last` and
  `prod` (`539c8a33`). Pinned to CPU 26 alone it occurred 6, 5 and
  7 times respectively in 12 attempts. The cause remains unconfirmed.
- `test_editor_inputrc_macro_and_shell_binding` with `rep4` (`c293b128`)
  and Bash, C.UTF-8. Type `猫🌸`, Ctrl-X m, Ctrl-B, Ctrl-X r, Enter.
  The result file existed but was empty instead of `ready` plus newline.
  The failing assertion did not identify which interpreter was running.
  Six isolated reruns each with `base` (`6a1bd74`) and `rep4` passed.
  Cause unconfirmed.

Linux x86-64 WSL2 の全体試験で、12月6日にも記録した CHLD トラップ内の
待機結果が2回出る現象を再確認した。CPU 26 に固定すると12回のうち変更前6回、
途中の版5回、最終候補7回で再現した。別の入力マクロ試験では作成直後のファイルが
一度だけ空だった。失敗時のシェルは特定できず、変更前と試作版で各6回の単独
再試験は成功した。いずれも原因未確認。

## 2026-12-30 · UTF-8 at a buffer boundary / バッファ境界の UTF-8

[ripgrep's line buffer](https://github.com/BurntSushi/ripgrep/blob/14.1.1/crates/searcher/src/line_buffer.rs#L406-L472)
separates complete records from the unfinished tail.
[simdutf8's basic API](https://github.com/rusticstuff/simdutf8/blob/v0.1.5/src/basic.rs#L1-L44)
illustrates whole-block validation. Tonari can use `std::str::from_utf8`
once on complete short lines with an ASCII delimiter. Sample the first and
last 128 bytes of blocks of at least 256 bytes. Keep per-record checks
for a non-ASCII prefix, a pending line, skipped or limited input, embedded
NULs in non-NUL-separated data and failed validation. That preserves
completed records and the seekable file position on error.
[Boundary and throughput checks](benchmarks.md#map-block-1230)

区切りが ASCII で短い行が続くときは、最後の区切りまでまとめて UTF-8 を
検証する。先頭が非 ASCII の場合や、持ち越し行、件数制限、読み飛ばし、
行中の NUL、一括検証の失敗時は行単位で処理する。異常行の前までの代入と、
通常ファイルで次に読める位置を保つ。依存ライブラリは追加しなかった。

## 2026-12-30 · Reusing mapfile destinations / mapfile の上書き先の再利用

[Rust's Cow](https://github.com/rust-lang/rust/blob/1.96.0/library/alloc/src/borrow.rs#L196-L212)
and [str::clone_into](https://github.com/rust-lang/rust/blob/1.96.0/library/alloc/src/str.rs#L206-L220)
illustrate reusing owned storage. Pass borrowed rows from `mapfile -O`
directly to the packed writer. For dense arrays reuse only exact capacities.
Growing every row by one byte could otherwise double the allocation.
On Linux x86-64 with a 100 MiB address space, the rejected
`/tmp/tonari-perf2.DSnkv8DT/origin1` (`df9fe71c`, `5.2.0(1)-tonari`)
aborted on 1,024 rows growing from 64,000 to 64,001 bytes and on a second
wide array after shrinking the first. The original and revised binaries
and Bash 5.3.20 succeeded. See [workloads and outputs](benchmarks.md#map-origin-1230).

`mapfile -O` は入力行を一時文字列に変換せず、まとめて保持した領域に
直接書き込める。通常の配列では確保済み容量と新しい行長が同じときだけ
再利用する。初案は各行が1 B 伸びると全体の確保量が倍になり、短縮時にも
古い領域を保持した。100 MiB 制限で再現し、修正版で両方の完走を確認した。

Separate existing observation on Linux x86-64 in `base` (`6a1bd74`)
and `end8` (`b19a7660`) under the same path, `5.2.0(1)-tonari`.
Pass `alpha\n\xff\ntail\n` in one pipe write to
`mapfile -t x; echo "$?:${x[*]}"; IFS= read -r next; echo "$?:$next"`.
After reporting invalid UTF-8 both print `1:alpha` then `1:`.
A regular file and a bounded `-n9` pipe leave `0:tail` as expected.
`read_all` tries to rewind a nonseekable descriptor. GNU Bash 5.3.20
accepts the invalid byte as data. The pipe discrepancy predates this
change and remains open.

同じ Linux で変更前から、不正な UTF-8 の直後に続く正常な行をパイプに
まとめて送ると、全件読み込みのエラー後に次の `read` が EOF となる。
通常ファイルや件数制限付きでは `tail` が残る。パイプは読み戻せず、
GNU Bash は不正なバイトも格納する。この既存の差は未修正。

## 2026-12-30 · UTF-8 separator positions / UTF-8 区切り文字の位置

`long_separators` charges the bytes searched on a cache eviction. It
therefore needs a position, even for a late hit. Rust's `find(char)` can
verify many candidates when different characters end in the same byte.
Use [memchr's ranking hook](https://github.com/BurntSushi/memchr/blob/2.8.3/src/memmem/mod.rs#L677-L691)
to favor the suffix in its [byte pair filter](https://github.com/BurntSushi/memchr/blob/2.8.3/src/arch/all/packedpair/mod.rs#L163-L202).
The full encoded scalar still determines the match. Test a shared prefix,
a shared final byte, late delimiters and small sets with `tests/shell.py`
`-k long_ifs` and the [scaling cases](benchmarks.md#ifs-suffix-1230).

長い `IFS` でキャッシュの項目が入れ替わるときは、走査量を数えるため
一致位置が要る。東と山のように最終バイトが共通の文字や、先頭が共通の
絵文字では候補が増える。memchr に末尾側のバイトを優先させ、最終判定には
文字全体を使う。小さい集合で準備のほうが高くつく場合も回帰試験に含めた。

## 2026-12-30 · Empty replacement subjects / 空の位置引数・配列の置換

The [memchr prefilter](https://github.com/BurntSushi/memchr/blob/2.8.3/src/memmem/searcher.rs#L877-L939)
avoids preparation that will not pay off. In `Modification::Replace` a
list always needs its fields. Check the list after resolving the operands
and before looking up the locale or compiling a pattern. This removes the
remaining preparation measured in the [previous test](benchmarks.md#fold-array-1230).
Keep scalars eligible for the borrowed path. See the
[updated comparison](benchmarks.md#empty-replace-1230).

展開対象が配列や位置引数の一覧なら、パターンを準備する前に要素があるか
確認する。オペランドの展開は維持し、空のときのロケール参照とパターンの
コンパイルを省いた。スカラーの値を借りる経路は維持した。

On Linux x86-64, unset `LC_ALL`, enable `nocasematch`, set `names=(C C)`
and `declare -n LC_CTYPE='names[RANDOM%2]'`, then `set -u`, `set --`,
`RANDOM=1`, `d=("${@//x/X}")` and `echo "${#d[@]}/$RANDOM"`.
`/tmp/tonari-perf2.DSnkv8DT/final5` (tree `4a2d8aec`, `5.2.0(1)-tonari`)
printed `0/10791`. With `a=()` and `d=("${a[@]//[0-9]/X}")` it printed
`0/19566`. Resolving the locale for a match that never runs consumed
random values. `empty1` and GNU Bash 5.2.37 and 5.3.20 all print
`0/16807` for both. Use `tests/shell.py -k empty_replacement`.
For nonempty `b=(xx yy)`, `d=("${b[@]//x/X}")` still leaves
`10791` next in Tonari and `16807` in Bash. Cause of this separate
difference unconfirmed.

照合を行わない空の一覧でも、変更前はロケールを参照して `RANDOM` が進んだ。
上記 2 例は修正後、両方の Bash と同じ値になる。要素がある場合の別の差は
以前から残っている。こちらの原因は未確認。

## 2026-12-30 · Single-character folded matches / 大文字小文字を無視する 1 文字の照合

[Go EqualFold](https://github.com/golang/go/blob/go1.25.0/src/strings/strings.go#L1194-L1256)
handles exact character equality before case conversion. Keep Tonari's
locale-dependent mapping. With one folded scalar, compute the pattern
value once, test each original character and pass its original byte
span directly to the replacement writer. A single non-ASCII character
used to cause a full prefix test at every position. Confirm with
`tests/shell.py -k folded_single_character` and
[the mixed-text controls](benchmarks.md#single-fold-1230).
The first version reused the multi-character search for short patterns.
It slowed dense hits, so keep this optimization specific to one scalar.

1 文字を検索するときは照合用の小文字を一度求め、元の文字と同じなら変換を
省く。対象に非 ASCII が 1 文字混ざるだけで全ての位置から接頭辞を比較していた。
一致箇所は元の文字のバイト幅で渡す。`K` と `K` が一致しても `&` は元の表記を使う。
複数文字用の検索を短いパターン全般に広げる案は密な一致で遅くなり見送った。

## 2026-12-30 · Case-insensitive array substitution / 大文字小文字を無視する配列置換

[The memchr Finder](https://github.com/BurntSushi/memchr/blob/2.8.3/src/memmem/mod.rs#L411-L469)
retains the prepared pattern. In Tonari the case-sensitive literal mapper
already did this. With `nocasematch`, `substitute_inner` still removed
escapes from the same pattern for each array element. An N-byte escaped
pattern and N short fields caused N allocations and quadratic copying,
even on misses. Prepare the literal, ASCII flag and replacement options
once in `substitution_mapper`. A matched `&` still uses the spelling
in each subject. Skip preparation on an empty list. Check
`tests/shell.py -k folded_literal_mapper` with Bash 5.3.20 and
[the size sweep](benchmarks.md#fold-array-1230).

`nocasematch` でエスケープを含む N バイトのパターンを短い N 要素に適用すると、
全て不一致でも要素ごとにエスケープを外し、コピー量が N の二乗で増えていた。
パターンと置換書式を展開ごとに一度準備し、`&` は一致した元の文字を使う。
空の要素列では置換の準備を省く。配列、位置引数、接頭・接尾の指定で照合した。

Separate observations on Linux x86-64 with GNU Bash 5.3.20 and
`/tmp/tonari-perf2.DSnkv8DT/short2` (`102a081`, `5.2.0(1)-tonari`).
For `set --` and `x=0`, `d=("${@//$((x+=1))/$((x+=2))}")` leaves
`x=3` instead of Bash's `0`. For `a=(aaa ab)`, `"${a[@]//a/$((a[0]=3))}"`
gives `333` and `3b` versus `3` and `3b` in Bash. For `v=abcabc` and
`pat='#a'`, `"${v/$pat/Z}"` gives `abcabc` versus `Zbcabc`. These
differences reproduce before this optimization. Cause unconfirmed.

別件。空の位置引数での算術式の副作用、置換中に配列を変更したときに
使われる値、変数経由で指定した先頭の `#` の扱いは変更前から GNU Bash と
異なる。上記の入力で再現。原因未確認。今回の最適化では扱いを変えていない。

## 2026-12-30 · One-byte substitutions / 1 バイトの一括置換

Reading [Rust str::replace](https://github.com/rust-lang/rust/blob/1.96.0/library/alloc/src/str.rs#L703-L712)
and [CPython replace_1char_inplace](https://github.com/python/cpython/blob/v3.13.0/Objects/stringlib/replace.h#L8-L35)
suggested separating the first search from the repeated byte operation.
In Tonari, N separated hits of `a` in `aXaY…` used N more searches
and N adjacency checks after the first match. For an ASCII-to-ASCII
global substitution, copy the prefix and append the mapped suffix into
the reserved destination. A valid one-byte string cannot match any byte
of a multibyte scalar. Keep multi-byte patterns, deletions, misses,
first-only substitutions and identity replacements on their own paths.

`aXaY…` のように一致が離れると、一致のたびに次の検索と隣接判定が必要だった。
ASCII 1 文字同士の全置換は、最初の一致より前をコピーし、残りをまとめて
既存の領域に書き込む。UTF-8 の複数バイト文字に ASCII のバイトは含まれない。
複数バイトの置換、削除、一致なし、最初だけの置換、同じ値への置換は従来どおり。

On Linux x86-64, `ulimit -v 45056` with
`printf -v s "%16777216s" -a` then `d=`, `d=${s//-/_}` twice and
`echo "${#d}"` should print `16777216`. The `str::replace` trial
`/tmp/tonari-perf2.DSnkv8DT/rep4` (`c293b128`, `5.2.0(1)-tonari`)
reproducibly aborted while allocating another 16 MiB. The existing
destination was still live. The [revised implementation](benchmarks.md#byte-map-1230)
passed even with a 40 MiB limit. Run `cargo test byte_replacement_reuses`
and `tests/shell.py -k ascii_replacement`.

標準ライブラリに処理全体を渡した試作は、元の出力を保持したまま新しい領域を
確保する。上記の 44 MiB 制限で 2 回目に異常終了を再現した。領域を再利用
すると 40 MiB 制限でも 16777216 を出力した。単体試験で再利用を確認する。

## 2026-12-30 · Short records and long IFS / 短い入力と長い IFS

For a non-ASCII `IFS` over 64 bytes, use the repeated lookup cache
even when the subject has fewer than 32 bytes. Checking each character
separately was more expensive than using the cache on a longer input.
Use `memchr` for ASCII. For other scalars use `contains` when no search
distance is needed. Rust's [char searcher](https://github.com/rust-lang/rust/blob/1.96.0/library/core/src/str/pattern.rs#L432-L464)
tries each copy of the final UTF-8 byte. [Containment](https://github.com/rust-lang/rust/blob/1.96.0/library/core/src/str/pattern.rs#L583-L590)
can search the complete encoding. With `東` and `山`, both ending
in `0xb1`, this distinction determined whether the change was viable.
Check `tests/shell.py -k long_ifs_short` with Bash 5.3.20 and the
[31/32-byte boundary](benchmarks.md#short-ifs-1230).

64 バイトを超える非 ASCII の IFS は、入力が 32 バイト未満でも検索結果を
使い回す。ASCII は `memchr`、それ以外で検索距離が不要な場合は `contains`
を使う。`東` と `山` は末尾が同じ `0xb1` なので、末尾の一致箇所を順に
調べると大幅に遅くなる。通常の分割、`read` の配列と名前付き変数で検証した。

## 2026-12-30 · Distant positional slices / 位置引数の末尾付近の切り出し

[Ruby rb_str_subpos](https://github.com/ruby/ruby/blob/v3_4_0/string.c#L2885-L2923)
can walk backwards for a short distance. Tonari's `stored_slice` already
chooses the nearer end for a known length. Pass positional operands through
that path in both prepared assignments and word expansion. A first distant
request records the physical slot. A second request may count it. A slice
must never discard a completed count for another argument. Otherwise two
short suffixes with a large length bound can force two full scans per visit.
Check `tests/shell.py -k positional_slice` with Bash 5.3.20 and the
[alternating operands](benchmarks.md#arg-far-1230).

位置引数でも、文字数が分かるときは近い端から切り出す。初回は場所だけ
記録し、同じ引数への再要求で初めて数える。他の引数ですでに調べた文字数は
切り出しのために追い出さない。これで長い引数を交互に使うときの全走査を
防げる。通常の展開とループ用代入の両方で、`shift` 後の参照位置も確認した。

Separate observation on Linux x86-64, cause unconfirmed. With
`set -- abc` followed by `echo "${#18446744073709551615}/${18446744073709551615:0:1}/${1:0:1}"`,
GNU Bash 5.3.20 prints `0/a/a`. Both
`/tmp/tonari-perf2.DSnkv8DT/base` (`6a1bd74`) and `deep3` (`ef1a5011`)
print `0//a` reproducibly. No change to index semantics here.

別件。上記の極端な引数番号では GNU Bash の `0/a/a` に対し、変更前後の
Tonari で `0//a` を再現した。原因未確認。今回の変更対象外とした。

## 2026-12-30 · Arguments passed to source / source に渡す引数

GNU Bash 5.3.20 `builtins/source.def` and `remember_args` in
`builtins/common.c` save the caller's positional parameters for explicit
operands. Tonari already owned the expanded strings. After the file opens,
use [Rust Vec::split_off](https://github.com/rust-lang/rust/blob/1.96.0/library/alloc/src/vec/mod.rs)
to move the string handles to the temporary argument list. Keep a copy
of the last operand for `$_`. With at most one argument or a reusable
literal loop template, use the original copy path. With no arguments
the script still uses its caller's frame.

引数を明示した `source` では呼び出し元の位置引数を退避する。展開済みの
文字列を再度すべて複製していたので、ファイルが開けてから引数用の領域へ
所有権を移す。末尾は `$_` のために残す。引数が 1 個以下の場合とループで
使い回す固定のコマンドは従来どおり。引数なしなら呼び出し元の位置引数を使う。

The first owning-iterator trial (`ea7cc62b`) cloned the last word even
on an open failure. The revised tree `e250312c` passed 72 probes,
including interrupted calls, redirects, `RETURN` traps and `source -p`.
Run `REFERENCE_BASH="$bash53" python3 tests/shell.py "$new" -k source_arguments`
and the [source comparisons](benchmarks.md#source-argv-1230).
The four visits exercise setup on iteration three and reuse on four.

初版では開けなかったときにも末尾をコピーしていた。修正後は割り込み、
リダイレクト、`RETURN` トラップなど 72 件を独立に確認した。上記の試験は
ループを 4 周し、3 周目に作るテンプレートが次の周でも使えることを確認する。

## 2026-12-30 · Counting positional arguments / 位置引数の文字数

A variable remembered its UTF-8 character count while every `${#1}`
scanned the full operand again. For 4,096 reads of a 64 KiB argument,
`word::character_count` visited 262,144 blocks instead of 64.
[OpenJDK String](https://github.com/openjdk/jdk/blob/jdk-21%2B35/src/java.base/share/classes/java/lang/String.java#L2260-L2279)
and [CPython Unicode](https://github.com/python/cpython/blob/v3.13.0/Objects/unicodeobject.c#L10764-L10779)
keep a derived value with the immutable data. For Tonari, remember
one count with the owning `Arguments`. Shared traversals include the
physical offset. Clear the count on consuming a prefix or replacing
literals in place. An alternating pair still scans each time.

変数では文字数を再利用できたが、位置引数では同じ値を毎回数えていた。
64 KiB を 4,096 回読む例で 1 KiB の処理回数が 262,144 回から 64 回になる。
引数列の所有者が 1 件だけ記憶し、共有中の位置にはオフセットを含める。
先頭を消費したり同じ領域に別の値を上書きしたりするときは無効にする。
2 つの引数を交互に数えると引き続き毎回走査する。

Run `REFERENCE_BASH="$bash53" python3 tests/shell.py "$new" -k positional`
and the [count benchmarks](benchmarks.md#argv-count-1230). Review of
`eff37caa` checked 10 tests and 15 further cases, including failed
shifts, interrupted loops, nested snapshots and compaction.
The same change on the selected assignment layout passed the frame checks.

上記の試験で同じバイト数で文字数が違う値、関数、ファイル読み込み、
`shift` の失敗、共有状態の解放を確認した。独立レビューは 10 試験と
追加 15 件で問題なし。

### Separate observation / 別件

On Linux x86-64 WSL2, `/tmp/tonari-perf2.DSnkv8DT/base` (`6a1bd74`,
Tonari 1.0.2, `5.2.0(1)-tonari`) with
`-c 'set -u; echo "${00}"' shell first` reproducibly reports an unbound
parameter and exits 127. GNU Bash 5.2.37 and 5.3.20 print `shell` and exit
zero. The difference predates this change. Cause unconfirmed.

上記の `${00}` は変更前にも再現した別件。Bash は `$0` として扱うが、
Tonari は未設定と報告した。原因は未確認。

## 2026-12-30 · Borrowing a slice subject / 部分文字列の元の値を借りる

Like the guarded [Luau indexed lookup](https://github.com/luau-lang/luau/blob/658989e5a686c2983fc47bbf28c20a4733aef232/VM/src/lvmexecute.cpp#L765-L792),
`execute::resolve_simple_rhs` can borrow a present indexed element or a
positional argument when both bounds are simple reads. Prepared loop
arguments need a fresh lookup on every execution. An absent element,
an ambiguous index or a bound with side effects still needs normal
expansion. A missing element of a populated array can have length zero
under `set -u` while slicing that element is an error.

単純な読み取りだけなら、配列要素や位置引数の値を借りて部分文字列を
取り出せる。ループ中でも毎回現在の値を引き直す。未設定の要素、複雑な
添字や副作用のある範囲指定は通常の展開で処理する。`set -u` では、値の入った
配列の欠損要素で長さは 0 でも部分文字列はエラーになることがある。

GNU Bash 5.3.20 `subst.c` preserves the subject before evaluating bounds.
With `a=(a雪é😃); i=0; x=; x=${a[i]:(a[0]=1):2}; echo "$x/${a[0]}"`,
Tonari and Bash 5.3 print `雪é/1`. Bash 5.2.37 gave inconsistent text.
Use `REFERENCE_BASH="$bash53" python3 tests/shell.py "$new" -k indexed_and_positional`
and the [assignment checks](benchmarks.md#borrowed-slices-1230).

範囲の計算中に元の要素を書き換える例では、Tonari と Bash 5.3 は
変更前の値から切り出して `雪é/1` と表示する。Bash 5.2 では出力が
安定しなかったため、この例は 5.3 以降で照合する。

Independent review found duplicate scans when a long assignment fell
back after preparing its result. At 1 MiB, assigning the length to a
bare array in 1,500 iterations took 26.59 → 45.50 ms. Check the destination
before costly scans. Preserve small cuts near either end even for
indexed writers. Review through `51e8bfef` checked 1,400 boundary cases
against both Bash versions. The 1-byte indexed write went from 110.55
to 15.54 ms compared with the overly broad guard under compiler load.

独立レビューで、長い値の走査後に代入先の属性で通常展開に戻ると二重に
走査する例が見つかった。高コストの走査前に代入先を調べ、両端付近の短い
切り出しは配列への書き込みにも残した。両方の Bash と境界条件 1,400 件を
比較した。上の 1 バイトの例は他のビルド中の参考値。

## 2026-12-30 · Export completion timing / export 補完試験のタイミング

On Pengwin WSL2 x86-64, `taskset -c 26 python3 tests/shell.py "$shell"
ShellTests.test_export_completion_tab_submits_array_variable_name` again
intermittently missed `selection` after `save QQQ_AR<Tab><Enter>`.
Both `/tmp/tonari-pr149.Ry2gRMHF/fixed` and
`/tmp/tonari-slices.G2VDSyM0/trial1` (Tonari 1.0.2, 5.2.0(1)-tonari)
showed it. Expected file content was `QQQ_ARRAY`. The 112-test subset
passed on CPUs 26,28,30 with GNU Bash 5.3.20 as reference. This resembles
the existing prompt race. The cause of this instance is unconfirmed.

Pengwin WSL2 x86-64 の上記試験で、`save QQQ_AR<Tab><Enter>` の直後に
`QQQ_ARRAY` が入るはずの `selection` が時々見つからなかった。変更前と
試作の両方で再現した。CPU 26,28,30、比較対象を GNU Bash 5.3.20 として
112 試験を再実行すると全て通過した。既知の再描画との競合に似ているが
今回の原因は未確認。

## 2026-12-30 · Small commands inside an open body / 複合コマンド内の短い入力

In `input::BodyFragment::extend`, a standalone `a=(`, `a+=(`, `(` or
function header restarted parsing at the beginning of the enclosing
condition or loop. The sum of those prefixes grew quadratically.
[mvdan/sh's assignment parser](https://github.com/mvdan/sh/blob/v3.11.0/syntax/parser.go#L1606-L1646)
and GNU Bash 5.3 `parse.y` (`parse_compound_assignment`) keep track of
the local construct. Tonari remembers the expected delimiter and validates
the original fragment. It still parses the complete command before running
it. Keep aliases, history expansion, case patterns and closing parentheses
with their original readers.

`a=(`、`a+=(`、`(` や関数の定義開始行が単独で現れると、毎回外側の条件文や
ループの先頭から解析していた。内側の終端を覚えて原文の断片を検証し、実行前は
全体を解析する。別名、履歴展開、case のパターン、外側の閉じ括弧に関わる
入力は従来の経路で読む。

Review of tree `a31573ca` found the same repeated work moved into a
long inner subshell. With 800 inner `if` commands it went from 14.2
to 429.3 ms. A fixed cap and a check for two more levels (`5af9c2cb`)
still delayed syntax errors across multiple headers. It also forced
the parent to parse even plain commands again at depth 510.
Carry the remaining syntax depth in `CompoundEnd` and bound the new
fragment by that many bytes, since each nested level consumes at least
one byte with alias expansion off. Keep ordinary command handling even
at depth 510. Near the native stack floor the full parser must see
the header too. On the GNU build `feea8dae` with `ulimit -s 512`,
207 opening braces followed by `(` on a new line delayed a diagnostic
until EOF. The depth depends on the build and stack. Check by flushing
the pipe without closing the writer.

初版は内側に長いサブシェルを置くと同じ再解析を起こした。固定長の上限と
残り 2 段の確認だけでは、複数行にまたがる入れ子のエラー通知が遅れ、
深さ 510 の単純な入力でも毎行再解析された。残りの深さを伝えて断片のバイト数を
制限し、スタックの余裕が少ないときは外側で解析する。上記の行数はビルドに
依存する。書き込み側を開いたまま診断を確認する。

Run `REFERENCE_BASH="$bash53" python3 tests/shell.py "$new" -k piped_ -k pipe_body`
and the [pipe benchmarks](benchmarks.md#pipe-fragments-1230).
The tests check the next `read`, status, long nested groups and prompt
errors with the writer open.

上記の試験で次の `read` が受け取る行、終了状態、大きな入れ子、
書き込み側を閉じる前の構文エラーを確認できる。

Independent review of tree `75579b19` passed 54 reduced-stack checks.
A separate 24-run comparison at 512 and 768 KiB delayed all 24 nesting
errors in `feea8dae`. Both `74072cd` and the final build gave 23 immediate
errors and one genuinely incomplete command, verified by closing stdin.
The 13 focused tests passed with both GNU Bash references, as did 72
checks of the next reader.

スタックを制限した独立レビュー 54 件が通過。別に 24 回確認したところ、
中間版では 24 回ともエラーが遅れた。変更前と修正後は各 23 回が即時に
エラーとなり、残り 1 回は EOF でも深さ超過がないことを確認した。
両方の Bash で関連試験 13 件と次の読み手の確認 72 件が通過した。

## 2026-12-30 · Open pipe diagnostics / 閉じていないパイプの診断

On Pengwin WSL2 x86-64 write `if :; then\na=(\n;\n` to a pipe, flush
and leave the writer open. Bash 5.2.37 and 5.3.20 report the syntax error
on stderr while waiting. Tonari 1.0.2 at `6a1bd74`
(`/tmp/tonari-pr149.Ry2gRMHF/fixed`, `5.2.0(1)-tonari`) also waits,
but the diagnostic only appears after `)` or EOF. Reproduced with a
250 ms open-writer check. No body command ran. Cause unconfirmed.

上記の入力をパイプに書き、書き込み側を閉じずに 250 ms 待った。
両方の Bash は構文エラーを直ちに標準エラーに出し、入力を待ち続けた。
Tonari は `)` または EOF まで診断が出なかった。変更前から再現し、本文は
実行されていない。原因未確認。

## 2026-12-30 · Repeated IFS lookups / 長い IFS の再検索

In `word::separators`, `!` and `a` used the same one of 64 slots. Alternating
them forced one linear search of the whole IFS per character. Keep the last
displaced result for pairs. For larger working sets, adapt to observed
search effort as in [memchr's prefilter](https://github.com/BurntSushi/memchr/blob/2.8.3/src/memmem/searcher.rs#L877-L939).
Only replacements consume the budget, since at most 64 first touches are free.
Use [memchr's byte search](https://github.com/BurntSushi/memchr/blob/2.8.3/src/arch/x86_64/memchr.rs)
for ASCII, which cannot be part of a multibyte scalar.
For records of at least 128 bytes, after searching 32 IFS lengths or
16 KiB, whichever is larger, use an exact bit per scalar on subsequent
misses. See [unicode-ident's bit lookup](https://github.com/dtolnay/unicode-ident/blob/1.0.24/src/lib.rs).
The index is local to a split. At U+10FFFF it uses 139,264 bytes of bits
plus any spare vector capacity. The callback still stops the scan early.

長い IFS の検索で `!` と `a` が同じ場所を使い、交互に現れるたび全体を
読み直していた。追い出された結果を 1 件覚え、置換時の探索量が増えた場合には
今回の分割中だけ文字ごとのビットを引く。最初の登録は最大 64 件なので数えない。
128 バイト以上の入力で、置換時の探索量が IFS の 32 倍と 16 KiB の大きい方に
達した場合だけ索引を作る。ASCII は UTF-8 の途中に現れないのでバイトで探せる。

Run `REFERENCE_BASH="$bash53" python3 tests/shell.py "$new" -k ifs`
and the [collision and control cases](benchmarks.md#long-ifs-1230).
The regression checks expansion, named and array `read`, a non-BMP
separator and replacing IFS between records.

上記の試験で単語分割、変数と配列への `read`、補助面の区切り文字、
レコード間の IFS 変更を照合できる。

Independent review of `89494d59` and `92b85c38` found premature builds
on 33 distinct keys and a single final collision. Incremental review of
`bf04a1c8` passed both cases with positional, named and array destinations,
820 Bash comparisons, 200 randomized probes and escaped input at EOF.

独立レビューで 33 文字が異なる場合と最後の 1 文字だけ衝突する場合の
不要な索引作成を指摘された。修正後は 3 通りの分割先、Bash 比較 820 件、
乱数試験 200 件、エスケープと入力終端を確認した。

## 2026-12-30 · Continued simple names / 単純な変数名の行継続

Independent review of `d3ab5bb` found that `input::joined_quote` asked
the parser to read every growing prefix of a multiline quote when each
`${abc}` had a backslash and newline between `$` and `{abc}`. The same
happened with a literal escaped dollar before a continuation and `$abc` or
`(foo)` on the next line. The summed prefix lengths grow quadratically.
Only an opener that can change the quote context needs the full parser.
Check for a plain braced identifier and escaped dollars while preserving
the fallback for nested substitutions, including history expansion.
Run `python3 tests/shell.py "$new" -k double_quote_continu`
and the [scaling checks](benchmarks.md#simple-joined-1230).

`d3ab5bb` の独立レビューで、二重引用符内の `${abc}` を `$` の直後で
行継続して繰り返すと、毎回それまでの入力全体を解析することが分かった。
エスケープ済みのドル記号の後で改行し、次の行を `$abc` や `(foo)` で始めても
同様だった。単純な変数名とエスケープを判別し、入れ子の置換や履歴展開で
引用の文脈が変わり得る場合は全体解析を残した。上記の試験では展開結果と
次の `read` が消費する行を確認する。

Incremental review of tree `75c050de` passed 423 differential cases,
12 targeted tests and three PTY checks. Files, sourcing and pipes returned
to baseline scaling. Separate probes found that repeated multiline array
assignments in a piped conditional still reparse the enclosing body, and
alternating characters can still evict one another from the long IFS
cache. Both costs were present on `9b7d008`.

修正の差分レビューで比較 423 件、関連試験 12 件、端末試験 3 件が通った。
パイプ内の条件文に複数行の配列代入を並べたときの再解析と、長い IFS の
キャッシュ衝突時の再検索は、変更前にもある別件として残る。

## 2026-12-30 · Two bytes before decoding / 復号前に 2 バイトを調べる

`word::separators` can see the same UTF-8 final byte for `±`, `東`, `🌱`
and `山`. Inspired by [memchr's byte pair filter](https://github.com/BurntSushi/memchr/blob/master/src/arch/generic/packedpair.rs#L17-L27),
track the low six bits of each nonfinal IFS byte in a 64-byte table.
ASCII-only sets fill the final-byte table directly.
After a non-ASCII final-byte hit at a character boundary, there must be
a preceding byte. A missing table entry rules out the delimiter. Two
matching bytes still need a full scalar check, since separate characters
can set both entries. This leaves single-character searches, short
Unicode records and the large Unicode set cache unchanged.

Run `REFERENCE_BASH="$bash53" python3 tests/shell.py "$new" -k mixed_ifs_byte_collisions`
in a UTF-8 locale. The test uses three widths in one IFS and keeps `山` in
the first field of both `set -- $v` and `read -r -a`. Independent review of
`ad77b3e5` through the added fixtures in `da49d428` checked 306 first-byte
and two-byte collision cases, 448 width combinations in both orders,
576 other collisions and 19 boundary or failure cases.
Incremental review of `7f70ae56` covered the ASCII loop and 180 cases on
both builds including IFS changes, escaped input, cursor position and EOF.
See the [filter trials](benchmarks.md#ifs-filter-1230).

ASCII のみの IFS は各バイトを直接登録する。`±`、`東`、`🌱`、`山` は UTF-8 の末尾が同じ。
IFS の各文字の末尾以外の
バイトを下位 6 ビットで表に記録する。非 ASCII の文字の終端で候補に当たれば
必ず直前のバイトがあり、表にない場合は復号せずに除外できる。別の文字が
それぞれの表に一致することもあるので、残った候補は文字全体で確認する。
単一の区切り文字、短い Unicode レコード、長い Unicode の IFS は従来通り。
上記の試験では 3 種類の長さを混ぜ、単語分割と `read` の両方で `山` が
最初のフィールドに残ることを確かめる。

The final static build passed all 50 focused tests. On GNU, run
`REFERENCE_BASH="$bash53" python3 tests/shell.py "$binary"` on both
`9b7d008` and `7f70ae56` with the same 1,123 tests. The baseline had
13 failures, two errors and ten skips. The final run had 12 failures,
two errors and ten skips, all also seen on the baseline. Both runs
included the intermittent missing `selection` file described below.
The one extra baseline failure was the history recall timeout below.

配布版で関連 50 件に合格。GNU 版は同じ 1,123 件を変更前後で実行し、
変更前は失敗 13、エラー 2、スキップ 10、最終版は失敗 12、エラー 2、
スキップ 10。失敗とエラーはすべて変更前にも発生し、両方で環境変数の
補完試験が失敗した。変更前だけで発生した 1 件は次の履歴呼び出し。

## 2026-12-30 · History recall during a baseline rerun / 変更前の履歴呼び出しの再試験

Linux x86-64 WSL2, `/tmp/tonari-oss-9b7d008/base` (`9b7d008`, Tonari 1.0.2,
`5.2.0(1)-tonari`). During a full `tests/shell.py` rerun the Up key in the
`truncate` subtest of `test_history_cold_prefix_stays_with_recalled_file`
recalled `history >out; echo DON''E` from the preceding subtest instead of
`echo 2499` after rewriting 2,500 rows. The wait timed out before the
truncate step. It passed on the same binary in the earlier full run.
Eight interleaved reruns per binary with `-k history_cold_prefix_stays`
all passed on `9b7d008` and `7f70ae56`. Cause unconfirmed.

変更前の同じ実行ファイルで全体試験を再実行した際、2,500 行の履歴を
書き直した後の上矢印が `echo 2499` ではなく前の試験のコマンドを呼び出し、
ファイルを空にする前にタイムアウトした。初回の全体試験と、変更前後を交互に
各 8 回実行した個別試験では成功。原因未確認。

## 2026-12-30 · Separate observations during performance work / 性能改善中に見つけた別件

Linux x86-64 WSL2, C.UTF-8. The following differences reproduced on
`/tmp/tonari-oss-9b7d008/base` (`9b7d008`) and `join1` (tree `e4284937`),
Tonari 1.0.2, `5.2.0(1)-tonari`. Run each line with `-c` in a fresh shell.
No cause or compatibility disposition is assumed here. They are outside
the changes to scanning and preparation.

以下は Linux で変更前と変更後の両方に再現した。各行を独立したシェルの `-c`
で実行した。原因と互換性上の扱いは未確定。今回の走査・準備処理の変更からは
分けて記録する。

| Input / 入力 | Tonari | Bash 5.2.37 | Bash 5.3.20 |
|---|---|---|---|
| `printf '%s' $'\xc3'$'\xa9'` | UTF-8 error, status 2 | `é` | `é` |
| `v='\c\\n'; printf '%s' "${v@E}"` | `1c 6e` | `1c 6e` | `1c 0a` |
| `x=A; printf '[%s]' "${v:=$'\x24x'}"` | `[$x]` | `[A]` | `[A]` |
| `set --; set -u; a=(); : "${@//x/$missing}"; echo OK` | unbound, status 127 | `OK` | `OK` |
| `a=(1 3); printf '<%s>' "${a[@]//3/$((a[0]=7))}"` | `<1><7>` | `<7><7>` | `<7><7>` |
| `a=(ab a#ab); p='#ab'; printf '<%s>' "${a[@]/$p/X}"` | `<ab><aX>` | `<X><a#ab>` | `<X><a#ab>` |
| `printf '<%.Q>' x` | `<''>` | `<>` | `<>` |
| `printf '<%.*Q>' 2 xxxx` | `<xx>` | `<xxxx>` | `<xx>` |

A separate shared-history probe on `8f008b3` found that after another
session appended `echo zed NEW`, Right still accepted `echo zed OLD`
during an active edit on a small journal. With 4,200 entries it accepted
the new line. The intended mid-edit refresh point is unresolved.

別セッションで `echo zed NEW` を追加した直後、編集中の右矢印が短い共有履歴では
`echo zed OLD` を、4,200 件の履歴では新しい行を採用した。編集中の更新時点は
仕様を含めて未確認。

The large-function review also reproduced two line-number differences
on `0995955` and `e4284937`. Start with `name=seed` on line 1, then split
the first `name` on line 2 after `na` with a backslash and newline.
`echo "${name+$name}$(echo $LINENO):$LINENO"` prints `seed3:2` in both
Tonari builds and `seed2:2` in Bash 5.3.20. In the analogous
`k=${name:+$LINENO}x` assignment, Tonari stores `2x` and Bash stores
`3x`. The review found no change in those outcomes.

1 行目で `name=seed` とし、2 行目の最初の変数名を `na` の直後で行継続すると、
上記の 2 例では展開後の行番号が Bash 5.3.20 と異なる。いずれも大きな関数の
高速化の前後で同じ結果だった。

### Script and PTY regression checks / スクリプトと端末の回帰確認

For the [distribution comparison](benchmarks.md#oss-musl-1230) through
`9e68b0a`, 50 focused tests passed on the static build. With GNU builds
on Pengwin WSL2 x86-64, `REFERENCE_BASH="$bash53" python3 tests/shell.py "$new"`
ran 1,123 tests with 12 failures, one error and ten skips. The same failing
names and counts reproduced on `9b7d008` in its 1,120-test run. The three
tests added later also pass on the original binary. The root causes remain
unconfirmed. Reproduce with `-k` and the suffixes below.

| Test name after `test_` | Observation / 観測 |
|---|---|
| `distribution_login_profile`, `interactive_tonari_rc`, `login_flags_and_plain_command_startup` | Pengwin banner or missing rbenv during login / ログイン時のバナーや rbenv の診断 |
| `accepted_completion_uses_argument_separator`, `native_completion_insertion_listing_and_typeahead`, `quoted_directory_completion_keeps_plain_component_open` | Extra slash on a directory symlink / ディレクトリのリンクに余分なスラッシュ |
| `picker_expansion_keeps_preview_order_after_directory_changes` | 80 vs 81 entries / 候補数の差 |
| `reverse_search_accepts_same_escaped_command_as_bash` | Timed out waiting for `selected=second-foo bar` / 期待する出力に到達せず |
| `styled_prompt_echo_and_midline_edit` | Prompt redrawn during edit / 編集時にプロンプトを再描画 |
| `alt_enter_edits_multiline_as_one_draft` | Missing `firstX` file / 期待したファイルなし |

Separately `test_export_completion_tab_submits_array_variable_name` intermittently
missed the `selection` file on two trial builds. Repeating the single test
12 times each on `base` and `lex3` produced six errors each. It passed in
the final run. No test expectations were relaxed.

静的配布版で関連 50 試験が通った。GNU 版の全体試験では失敗 12、エラー 1、
スキップ 10。変更前と失敗・エラーの名前と
件数が一致し、後から追加した 3 試験も変更前で個別に通った。原因は未確定。
試作で別途失敗した環境変数の補完は、変更前と試作を各 12 回試すとともに
6 回ファイルが見つからなかった。最終実行では成功した。期待値は緩めていない。

## 2026-12-30 · A function larger than its read buffer / 読み込みバッファを超える関数

On Linux x86-64 WSL2, `/tmp/tonari-oss-9b7d008/lex5` (`0995955`,
`5.2.0(1)-tonari`) repeatedly took seconds for the 8,192-argument
[continued-name case](benchmarks.md#joined-1230) despite finishing half
that input in milliseconds. The output `8192 aa` was correct. A function
with its first command on the opening line missed the larger file probe.
Every retry copied the remaining source for each joined name with a
variable operand. Like [mvdan/sh's literal spans](https://github.com/mvdan/sh/blob/master/syntax/lexer.go#L165-L204),
limit copying to the affected token where its end is unambiguous. Leave
nested operands on the existing mapped path. Probe the header through
the opening brace and validate a conditional brace group as a fragment
when a long footer prevents reading the entire function in advance.
Check `tests/shell.py -k continued_parameter_names -k large_inline_function`.

関数の開き括弧と最初の命令が同じ行にあると、大きなファイルの先読みが働かず、
再解析するたびに行継続した名前ごとに残りのソース全体をコピーしていた。
引数が 4,096 から 8,192 に増えるとミリ秒から秒単位になったが、出力は一致した。
境界が明確な場合にコピーをその展開までに限定し、複雑なオペランドは従来の
位置対応を保つ。関数は開き括弧までで判定し、長い後続部分のため先読みできない
場合は条件付きグループを断片として検証する。

Independent review of tree `e4284937` found no introduced differences in
400 differential cases. Local checks added 891 continued operands and
128 conditional groups. Run `tests/shell.py -k continued_parameter_names
-k large_inline_function -k compound -k heredoc` against Bash 5.2 and 5.3.

独立レビューの 400 件に加え、行継続したオペランド 891 件と条件付きグループ
128 件を照合した。今回の変更による新しい差は見つからなかった。

## 2026-12-30 · Continued dollar before a backtick / 行継続したドル記号とバッククォート

Linux x86-64 WSL2, `/tmp/tonari-oss-9b7d008/lex1`, Tonari 1.0.2
(`5.2.0(1)-tonari`, trial source tree `eb2478d9`). Feed these lines on stdin.

```bash
v="$\
(printf '%s' '`')"; read -r a  # `
a=wrong
echo "$v:$a"
```

The trial reproducibly printed a backtick and `:wrong`. Bash 5.2.37,
5.3.20 and the previous Tonari printed a backtick and `:a=wrong` because
`read` should consume that input. The standalone probe paired the literal
backtick with the one in the comment, missing the actual closing quote.

上の試作は標準入力で毎回バッククォートに続いて `:wrong` を出した。
Bash 両版と変更前は `read` で次の行を読み `:a=wrong` を出す。
継続行だけの解析がリテラルとコメントのバッククォートを対と解釈し、
本来の閉じ引用符を見落とした。

In the same build, `set -o history -H` and `v=cat` followed by the
input below produced an event lookup error and `[]` instead of
`[!NoSuchEvent]` on both stdin and PTY. The trial lost the here-document
context. Reparse the line after the joined dollar, including across several
empty continuations. Check `tests/shell.py -k double_quote_continuation_rechecks`.

```bash
x="$\
(${v} <<'EOF'
!NoSuchEvent
EOF
)"
echo "[$x]"
```

同じ試作で履歴展開を有効にして上記を送ると、標準入力でも端末でもヒアドキュメントの
文脈を失い、履歴検索エラーと `[]` になった。期待値は `[!NoSuchEvent]`。
ドル記号から継続した次の行は元の文脈で解析する。空の継続行を挟む場合も試験した。

The next trial (`/tmp/tonari-oss-9b7d008/lex4`, tree `d36eba6d`) had the
same failures when `history -s` inserted the continued newline and opening
parenthesis through `!!`. Skip leading continuations within expanded text
as well. See `tests/shell.py -k double_quote_continuation_inside_history`.

Following [simdjson's separate delimiter checks](https://github.com/simdjson/simdjson/blob/master/src/generic/stage1/json_string_scanner.h#L55-L65),
bound both searches in `quoted_literal_len` to the same block. For complete
backticks, reuse the physical line probe. A plain braced identifier cannot
close a double quote even with aliases enabled. Independent review covered
stdin, files, sourced text, interactive input and interruption. See the
[measured scaling and rejected guards](benchmarks.md#quoted-lines-1230).

次の試作でも履歴展開で継続行と開き括弧を挿入すると同じ問題が再現した。
展開後の行頭にある継続も読み飛ばして判定する。通常文字列は同じ範囲内で
区切りを探し、完結したバッククォートは物理行を検査する。単純な変数名は
別名の有無によらず二重引用符を閉じない。標準入力、ファイル、読み込み、
端末、中断を確認した。

## 2026-12-30 · Mixed field separators / 複数文字の IFS

For `Word` expansion and `read`, combine [StringZilla's byte set](https://github.com/ashvardanian/StringZilla/blob/main/include/stringzilla/find/serial.h#L116-L121)
with [Rust's final-byte filter](https://github.com/rust-lang/rust/blob/master/library/core/src/str/pattern.rs#L482-L507).
A candidate ending inside a character cannot match. Verify the complete
scalar before passing its byte offset and original span to the caller.
For large Unicode sets, remember up to 64 answers within the current record.
Check the scalar on each cache hit. Colliding keys can still need repeated
searches. Short records skip setup. Sorting a large set per record was
expensive even when every character matched the first delimiter.
See `tests/shell.py -k mixed_ifs -k ifs_separators` and the
[short records and collisions](benchmarks.md#mixed-ifs-1230).

単語分割と `read` で区切り文字の最終バイトを表にし、文字の途中を除外して
文字全体を照合する。先頭バイトは漢字同士で一致しやすかった。長い IFS は
レコードごとに最大 64 文字の照合結果を保存する。位置が衝突した場合は
文字を照合して再検索する。短いレコードでは準備を省き、先頭の区切り文字
ばかりの入力でも毎回ソートする負担を避けた。

## 2026-12-30 · Quoting runs / 引用時の一括コピー

Like [sonic-rs's formatter](https://github.com/cloudwego/sonic-rs/blob/main/src/format.rs#L452-L489),
copy printable runs into the destination. A final newline can put the whole
argument through `push_ansi_quote`. Consume failed blocks before probing again.
For `%q`, classify the full input, then bound the work by precision plus enough
bytes to complete a scalar. `%Q` cuts its input first. Check `cargo test ansi_runs`
and `tests/shell.py -k printf_q_precision`. Independent review of `2c038023`
checked 455 boundary inputs and the [short TSV regression](benchmarks.md#ansi-output-1230).

末尾の改行だけで引数全体が ANSI 引用になる。通常部分はまとめてコピーし、
一括処理できなかった区間の再検査を避ける。`%q` は入力全体で引用形式を決め、
精度の境界にある文字を読み切れる範囲だけ変換する。`%Q` は先に入力を切る。
上記の境界試験と短い列を含む計測で確認した。

## 2026-12-30 · Restoring a history hint / 履歴候補の復元

Following [memchr's byte filtering](https://github.com/BurntSushi/memchr/blob/master/src/arch/generic/packedpair.rs#L17-L27),
`PrefixHint::find` checks the byte after the longest shared prefix so far.
A mismatch rules out both a hit and a longer prefix. A failed refinement
can retain the earlier winner for [Backspace](benchmarks.md#hint-prefix-1230).
Independent review covered local and shared history, Japanese input and
queued acceptance on the corrected tree `97088dec`.

既知の最長共通部分の次の 1 バイトが違えば、候補にも最長記録の更新にも
ならない。絞り込みに失敗した場合は元の候補を保存し、元の入力に戻ったら
再利用する。修正版は通常履歴と共有履歴、日本語、先行入力でも確認した。

Linux x86-64 WSL2, `/tmp/tonari-oss-9b7d008/hint2`, Tonari 1.0.2
(`5.2.0(1)-tonari`, source tree `2c9cc727`). With `save apple fruit`
behind 18 unrelated lines, type `save a`, wait for the hint, type `!`,
Backspace, then send `p`, Right and Enter together after the hint returns.
The trial repeatedly passed only `ap` instead of `apple` and `fruit`.
It returned the cached index while retaining the failed query, so queued
input could prevent a new scan. Restoring both the query and the index
fixes `python3 tests/shell.py target/debug/tonari -k history_hint_acceptance_after`.

上記の試作では、入力ミスを消して候補が戻った直後に 1 文字と右矢印、Enter を
続けて送ると、期待の 2 引数の代わりに `ap` だけが繰り返し渡った。不一致の
検索文字列を残したまま行番号だけ返しており、先行入力で再検索できなかった。
検索文字列と行番号の両方を復元して、上記の端末試験で確認した。

## 2026-12-30 · One literal search per expansion / 配列置換の検索準備

One array expansion prepared the same pattern and replacement for every element.
Following [memchr's repeated-search example](https://github.com/BurntSushi/memchr/blob/master/src/memmem/mod.rs#L51-L65),
prepare the literal once, build the finder at the first possible search and render
the replacement at the first hit. Check for the identity `&` before searching.
Run `python3 tests/shell.py target/release/tonari -k array_literal_replacement`
and the [long needle and template cases](benchmarks.md#array-find-1230).

配列の各要素で同じパターンと置換文字列を処理していた。memchr の例を参考に、
展開ごとにリテラルを一度だけ準備し、検索可能な長さの要素が現れたら検索器を作る。
置換文字列は初めて一致したときに組み立てる。元の文字列をそのまま返す `&` は
検索前に判定する。上記テストで配列、位置引数、引用と引数境界を確認できる。

## 2026-12-30 · Dense ANSI-C escapes / 連続するエスケープ

[yyjson](https://github.com/ibireme/yyjson/blob/0.12.0/src/yyjson.c#L4755) delays copying until
an escape. [sonic-rs](https://github.com/cloudwego/sonic-rs/blob/main/src/parser.rs) handles
escapes directly in the scalar loop. Tonari now passes the first escape offset to the decoder
and handles gaps of zero or one byte locally. Locate the closing quote independently because
a decoded NUL stops output while the parser still has to consume the full fragment.
Run `python3 tests/shell.py target/release/tonari -k ansi_escape_runs` and the
[density comparison](benchmarks.md#ansi-runs-1230).

yyjson と sonic-rs の走査を参考に、最初のエスケープ位置を復号側に渡し、
間隔が 0〜1 バイトなら直接処理する。NUL で出力が終わっても閉じ引用符まで
入力を消費するため、引用範囲の確定は独立させた。上記の回帰試験と密度別計測で確認できる。

**Separate observations / 別件の観測** — Linux x86-64 WSL2, Tonari 1.0.2
`/tmp/tonari-oss-9b7d008/base` (`9b7d008`) and `second` (candidate),
`BASH_VERSION=5.2.0(1)-tonari`. Both repeatedly showed `[1/80]` instead of
`[1/81]` on Ctrl-S after a directory change between preview and selection.
Typing `record 'lin<Tab>/two words'` produced `linkdir//two words` instead of
`linkdir/two words` in both and in /bin/bash 5.2.37. Reproduce with
`python3 tests/shell.py BINARY -k test_picker_expansion_keeps -k test_quoted_directory_completion`.
Causes unconfirmed.

変更前後で同じ補完試験が繰り返し失敗した。プレビュー後にファイルを入れ替えて
Ctrl-S を押すと期待の 81 件に対し 80 件、引用中のリンク先補完ではスラッシュが
1 個余る。後者はシステムの Bash でも再現。どちらも原因未確認。

## 2026-12-30 · Finding fast implementations / 高速な実装の探し方

The [OSS reading list](performance-references.md) groups sources by operation.
Even within one project, results vary. Filtering by [required extension](benchmarks.md#required-glob-extension)
helped selective globs, while [skipping a Ctrl-R recheck](benchmarks.md#ripgrep-16-trials)
gave no repeatable gain. Both ideas came from ripgrep.

[OSS 参考実装一覧](performance-references.md)を処理別に整理した。以前 ripgrep を参考にした時も、
[必須拡張子での絞り込み](benchmarks.md#required-glob-extension)は一致率の低い glob に効いたが、
[Ctrl-R の再照合省略](benchmarks.md#ripgrep-16-trials)では短縮が再現しなかった。
効果は対象の操作ごとにリンク先の試験で確認できる。

## 2026-12-28 · Sampling QA proposals / QA の提案を生成する設定

In OpenCode 2.6.7, naming the standard Qwen4 model for a QA batch
bypassed the interactive 128K preset. With a provider temperature of zero,
the proposal request inherited greedy decoding. To let Qwen propose
different action sequences, the temporary project now sets temperature 0.7,
top-p 0.8, top-k 20 and presence penalty 1.5 on the standard model.
Thinking and reasoning history are off. The runner checks both service
and standalone configuration for overrides before requesting proposals.
Run `python3 tests/compat/test_qwen_cases.py` to check the settings and
override handling without a model. These checks do not measure coverage.

OpenCode 2.6.7 で QA 用に Qwen4 の通常版を指定すると、対話用の
128K 設定は適用されず、プロバイダーの温度 0 を引き継いだ。
異なる操作列を提案できるよう、一時プロジェクトで通常版の温度を 0.7、
top-p を 0.8、top-k を 20、presence penalty を 1.5 に指定し、思考と
思考履歴の保持をオフにした。要求前にサービスと単独起動の両方で
上書きの有無を確かめる。`python3 tests/compat/test_qwen_cases.py` で
モデルを使わず設定と上書き時の動作を検証できる。試験範囲が広がるかは未測定。

## 2026-12-27 · Repeated one-line file reads / ファイルを1行ずつ繰り返し読む場合

Linux x86-64 WSL2, Tonari 1.0.1. With 4,096 eight-byte lines,
`while IFS= read -ru7 v; do last=$v; done` and repeated
`mapfile -tn1 -u7 v` each fetched 15,730,688 bytes from a 32 KiB file
on both `b7272ca` and GNU Bash 5.3.20. Each call read up to 4 KiB and
rewound the surplus. Repeating the pass in the same shell gave the
same counts. This is bounded work per call but expensive for short lines.

Linux x86-64 WSL2 の Tonari 1.0.1 と GNU Bash 5.3.20 で、8バイト
4,096行を上記の2通りで読むと、毎回最大4 KiBを読んで余りを
巻き戻すため、32 KiBの入力から計15,730,688バイトを読んだ。
同じシェルで2巡しても各回の量は同じ。1回の仕事量には上限が
あるが、短い行ほど無駄が大きい。

`Input::record_chunk` shares the literal loop's existing prediction
of up to 32 newline lengths. Each call reads fresh bytes, checks for
a delimiter and returns the unused suffix. Only the first block at
the observed offset can use predictions. A second reader can move the
offset, the file can change in place, and a new pipe has no offset.
Record lengths give no permission to bypass target validation, hold
pipe bytes or skip checking a live descriptor. Verify with
`python3 tests/shell.py target/release/tonari -k record_predictions`
and the [native measurements](benchmarks.md#record-reads-1227).

`Input::record_chunk` で既存の最大32行の長さ予測を共有する。
観測した位置の最初のブロックだけに予測を使い、実データは毎回
読み直して区切りを探し、余りを戻す。別の読み手による位置の変更、
同じ位置での内容の書き換え、パイプへの切り替えに対応する。
長さの予測と、代入先の検証、パイプの先読み、記述子の有効性確認は
独立に扱う。上記テストと[実測](benchmarks.md#record-reads-1227)で確認できる。

During review, `/tmp/pr8new` at `2c77e92` (Tonari 1.0.1,
`BASH_VERSION=5.2.0(1)-tonari`) repeatedly printed `ééÉÉ` for the
[locale nameref case](compatibility.md#read-ifs-locale-1227).
GNU Bash 5.2.37 and 5.3.20 and the separated flags printed `éééé`.
The third visit began skipping the temporary IFS binding. A locale
nameref still needs it during case conversion. The older stdin path
on `b7272ca` also skipped it. Verify with `-k read_ifs_locale`.

レビュー中に上記の実行ファイルで[ロケールの名前参照の例](compatibility.md#read-ifs-locale-1227)
が繰り返し `ééÉÉ` を返した。期待値は GNU Bash 2版とオプションを
分けた場合の `éééé`。3回目から IFS の一時設定を省くと、大文字変換が
名前参照を介して外側の値を見ていた。変更前の標準入力にも同じ問題が
あり、両方を上記テストで確認できる。

## 2026-12-27 · Child processes inside a capture / 取り込み中に起動する子プロセス

Linux x86-64 WSL2, Tonari 1.0.1 `/tmp/pr6new` at `f5d9018`,
`BASH_VERSION=5.2.0(1)-tonari`. Running
`ulimit -Sn 5; x=${ { read -ru3 v 3<<<ok; echo "$?/${#v}"; } & wait; }; echo "$x"`
repeatedly gave `Too many open files` and `1/0`. The same background
group outside the capture printed the expected `0/2`. GNU Bash 5.3.20
also failed inside the capture. The child retained a copy of the
private file used by the parent to read back the output.

上記環境と入力で、バックグラウンドの処理を単独で実行すると
期待どおり `0/2` を返すが、出力を取り込むと繰り返し記述子不足で
`1/0` になった。GNU Bash 5.3.20 でも再現した。親が後から出力を
読むための内部ファイルを、子も開いたままにしていた。

A close-on-exec flag cannot release a file while the child is running
builtins. Register the capture handle with the parent's redirection
backups. `Session::fork_shell_then` drops these before the child runs
commands. Public copies of stdout survive. Verify with
`python3 tests/shell.py target/release/tonari -k capture_child` and
the [child descriptor counts](benchmarks.md#capture-child-1227).

子が組み込みコマンドを実行中は close-on-exec が効かない。
取り込み用の記述子を親のリダイレクト復元用と同じ扱いで登録し、
`Session::fork_shell_then` で子のコマンド実行前に解放する。
標準出力とその明示的な複製は残す。上記のテストと
[子の記述子数](benchmarks.md#capture-child-1227)で確認できる。

## 2026-12-27 · Temporary files for shell I/O / シェル内部の一時ファイル

Linux x86-64 WSL2, Tonari 1.0.1 `/tmp/pr5final` at `9ebfc9d`,
`BASH_VERSION=5.2.0(1)-tonari`. Running
`ulimit -c 0; ulimit -f 1; printf -v x '%70000s' X; : <<< "$x"; echo "$?/alive"`
repeatedly terminated the shell with SIGXFSZ. A trap caught that signal
during redirection setup. GNU Bash 5.3.20 reported the redirection
error and printed `1/alive` without running the trap. Tonari retried
a short write at the limit while preparing an internal file. The
GNU `redir.c` function `heredoc_write` stops at the first short write.
The same symptom occurs with `exec 7<<< "$x"` and `IFS= read -r y <<< "$x"`.

同環境・同版の上記の入力で、内部ファイルへの書き込みが途中まで
成功した後、制限位置で再試行して SIGXFSZ によりシェルが終了した。
トラップを指定すると準備中に発火した。複数回再現し、記述子7への
リダイレクトと read でも同じ結果になった。GNU Bash 5.3.20 は短い
書き込みの時点でエラーにし、トラップを呼ばずに `1/alive` と表示した。

The same release gave status 153 for `cat <<< "$x"` under that
limit. Check the file limit before writing the internal file. A fresh
nonblocking pipe can still deliver a complete medium input. Verify
with `tests/shell.py -k here_input_file_limit -k here_input_above`.

On the same host as a normal user, reopening the backing file with
`printf changed >/dev/fd/7` truncated the 70,000-byte input. Conversely
`umask 777; x=${ printf ok >/dev/stdout; }; echo "$?/$x"` repeatedly
gave `1/` with Permission denied. Use 0400 for stored input and 0600
for captured output. Each substitution needs its own file because
`exec 9>&1` can keep the old one alive. Run `tests/shell.py -k current_shell_capture -k here_input_cannot`.
The [measurements](benchmarks.md#compound-storage-1227) cover both
memory-backed and selected directories.

同条件の cat の終了値は153だった。内部ファイルへ書く前に上限を確認し、
中程度の入力なら空の非ブロッキングパイプで全体を渡せるか試す。
同環境の一般ユーザーで、上記の記述子7を開き直すと7万文字の入力が
失われ、umask 777 で標準出力を開き直すと権限エラーで `1/` になることも
再現した。入力ファイルは0400、出力は0600にする。exec で出力を残せるので
置換ごとに新しいファイルを使う。上記試験と[計測](benchmarks.md#compound-storage-1227)を参照。

## 2026-12-27 · Closing relocated files and capturing output / 移動後の解放と出力の取得

Linux x86-64 WSL2, Tonari 1.0.1. Follow-up to the parallel abort
recorded under Inherited settings. When restoring a closed descriptor
or a pipe whose owner is gone, `SavedFd::restore` now uses the result
of `fd::protect` for that exact number. Moving a private File already
closes its original descriptor. A second close risks a new owner.
On `73e6878`, the two-thread reproduction below exercised both paths
and passed 2,000 times. All 32 parallel runs of the Rust suite passed.

On `66b8b3c`, adding `|| exit 88` to an eval around
`x=${ printf %s ok; }` added two reads and one write per substitution.
The enclosing condition determines how a failure propagates. Keep that
decision separate from the choice of output buffer. Run
`tests/shell.py -k current_shell_substitution` with GNU Bash 5.3.20 and
see the [measurements](benchmarks.md#tested-capture-1227).

同環境で下記の並列テストの異常終了を調べた。閉じていた記述子と、
所有者がなくなったパイプを復元するときは、その番号のファイルを
移動したか確認する。移動時に元の番号は解放済みで、もう一度閉じると
別の所有者のファイルまで閉じるおそれがある。修正後の上記の版で
両経路を通る2スレッドの再現試験は2,000回、Rust の並列全体試験は
32回連続で成功した。

上記の版では eval の末尾に条件を付けるだけで、置換ごとに読み取り2回と
書き込み1回が増えた。失敗時に処理を続ける条件を、出力の保存方法から
切り離した。上記の試験と[計測結果](benchmarks.md#tested-capture-1227)で確認できる。

On the same host, Tonari 1.0.1 `/tmp/pr5new` (`0e39b14`) gave
`0:hi` for the %foo example below, `1::1435` for the indirect IFS
case and `0:/dev/fd/1/one` with a directory on fd 1. All three
reproduced. Shortcuts bypassed job lookup, consumed the separator
again after failed expansion, or searched the caller's stdout.
Check the [three witnesses](compatibility.md#capture-lookup-1227).
Ordinary command substitution shared the lookup and glob issues.

同環境の上記の版では下記の %foo の例で `0:hi`、間接参照の IFS では
`1::1435`、記述子1にディレクトリを指定すると `0:/dev/fd/1/one` を
繰り返し確認した。ジョブ検索の省略、展開失敗後の区切り文字の再取得、
呼び出し元の標準出力を使った検索が原因。通常のコマンド置換でも検索の
2件を確認した。[再現例](compatibility.md#capture-lookup-1227)を参照。

## 2026-12-27 · Inherited settings / 引き継いだ設定

Linux x86-64 WSL2, Tonari 1.0.1 (`/tmp/pr3end`, tree of `bde7888`).
An inherited HISTSIZE=0 was lost after `mapfile -tn1 HISTSIZE </dev/null`.
With history initialized and cleared, `history -s saved; history`
repeatedly displayed saved. An explicit assignment kept it empty.
Capture the effective limit during the existing startup environment scan
before an array can replace the scalar. Check the first line, callbacks
and later assignments in `tests/shell.py -k history_limit -k input_array_limit`.

With X inherited as the bytes `62 61 64 ff`, `export -n X; printenv X`
still printed the value, and `export X` alone hid it. Attribute changes
must distinguish an inherited non-UTF-8 value from an unset name.
Keep the original bytes in the process environment. See
`tests/shell.py -k inherited_non_utf8`.

After `printf -v x '%*s' 1048576 ''; "./$x" y; unset x; :; /bin/true`,
the session retained about 1 MiB in the cached entry for the last
command path. The original environment cache check ran before appending
that entry. Pass the full path to the OS but omit the extra copy for
paths exceeding PATH_MAX including the terminator. See
`cargo test failed_long_paths` and the [measurements](benchmarks.md#environment-1227).

同環境・同版で、環境から引き継いだ HISTSIZE=0 は入力が空の mapfile で失われ、
初期化して消去した履歴に saved が残る現象が繰り返し起きた。明示代入時と同様に
上限を守るため、配列が値を上書きする前に起動時の環境走査で上限を保持する。
上記の試験で1行目とコールバック、後続の代入を確認する。

上記バイト列の X では export -n 後も子から値が見え、export だけの場合に
消えていた。UTF-8 以外の継承値と未設定を区別し、元の環境のバイト列を
そのまま子に渡す。上記の試験で確認できる。

長過ぎる実行パスの例では、キャッシュ容量の判定後にパスの領域が拡大し、
次のコマンドの後も約1 MiB が残った。終端込みで PATH_MAX を超える場合は
環境用のコピーを省き、元のパスを OS に渡す。上記の単体試験と
[計測結果](benchmarks.md#environment-1227)を参照。

On `106f51f`, running `BIG=x /bin/true` repeatedly with a 4 MiB
exported BIG copied its original value into an oversized parent each
time. Check the borrowed lengths before attempting reuse. See the
masked rows in the [benchmark record](benchmarks.md#environment-1227).

`106f51f` では export 済みの4 MiB の値を一時代入で隠しても、上記の
コマンドごとに元の値がコピーされた。長さを先に確認し、上限を超える
環境を組み立てない。[上書き時の計測](benchmarks.md#environment-1227)を参照。

In the same build, inherited HISTSIZE=0 survived an uninitialized
local even inside the function. Recompute the setting on declaration
and restoration without evaluating subscripted namerefs. Also, a
function containing `local -I X` for the raw X above left subsequent
launches scanning unrelated inner scopes. Index only active names.
Run `tests/shell.py -k inherited_history_limit -k inherited_non_utf8`.

同版では関数内で未初期化のローカル変数を作っても継承した上限0が
残った。宣言時と復元時に設定を確認し、名前参照の添字は実行しない。
上記の X を local -I で取り込んだ関数から戻った後も関係のないスコープを
走査していたため、有効な名前だけを追跡する。上記の試験で確認できる。

On the same host, `cargo test --locked -q` aborted with an IO Safety
violation in 4/32 trials of `bde7888` and 2/30 repeat trials of
`106f51f`. The runner was `/usr/libexec/tonari/bash` 1.0.1. The abort
was in the parallel Rust test executable. GDB showed that restoring a
closed slot closed fd 255 again after relocation had freed it and a
second test had acquired it. Run the test binary with
`--test-threads=2 only_effective_actions_relocate_private_files restore_relocates_a_tracked_file_before_reusing_its_number`.
This also failed in isolation in run 221. With one thread it passed 300 runs.

同環境の上記の試験は `bde7888` で32回中4回、`106f51f` の再試験で
30回中2回、IO Safety 違反で異常終了した。実行元は上記 Tonari 1.0.1。
停止したのは Rust の並列テストで、記述子255を移動して解放した後に
別のテストが同じ番号を取得し、元の処理が再度閉じたことを GDB で確認した。
上記2件だけでも221回目で再現し、直列では300回通過した。

## 2026-12-27 · Input ownership / 入力の所有と読み取り

Linux x86-64 WSL2, Tonari 1.0.1 (`/tmp/pr2ready`, tree of `feec55e`).
Repeated runs of `x=old; mapfile -tu7 -u0 x <<<fresh; echo "$? $x"`
with 7 closed gave `0 fresh` instead of `1 old`. Validate each explicit
descriptor in order once redirections are installed. The earlier trap
preflight cannot tell whether a redirect will open a descriptor.

While `mapfile -tn2 a` waited after one line, a USR1 trap running
`readonly a` caused a silent loss of the second line with status 0.
Recheck the target on resuming, using the same lookup as a callback.
Verify with `tests/shell.py -k mapfile_rechecks_target_after_signal`.

`IFS= read -ru3 x 3<<<"$a"` on a 4,095-byte string made 4,096 read
calls. Pass the prepared bytes to the reader for a single effective
here input, then match the actual descriptor. A shared pipe still
has to preserve the next consumer's bytes. See the [measurements](benchmarks.md#here-readers-1227)
and [witnesses](compatibility.md#here-readers-1227).

同環境・同版で記述子7を閉じた上記の例は、繰り返し `1 old` の代わりに
`0 fresh` になった。リダイレクトで記述子が開く可能性があるので、事前の
トラップ判定と分け、設定後に各 `-u` を指定順に検証する。

1行読んだ後の待機中に USR1 のトラップで配列を読み取り専用にすると、
2行目を捨てて成功を返していた。コールバック後と同じ処理で再開時にも
代入先を確認する。上記のテストは後続の read が受け取る行も確認する。

4,095 バイトの文字列を上記の記述子3から読むと read を4,096回呼んだ。
実効的な入力指定が1つなら展開済みの内容を渡し、読み手が記述子の一致を
確認する。共有パイプでは次の読み手の分を残す。[計測](benchmarks.md#here-readers-1227)
と[動作例](compatibility.md#here-readers-1227)を参照。

Same host, `/tmp/pr3ready` at `deb1d78`. With `exec 0<<<$'42\n43'; mapfile -tn1 SECONDS <<<99; read -r x; echo "$x"`
the result was repeatedly 43 instead of 42. The shortcut checked only
stored attributes. An implicit integer then took the normal reader
without installing its input. Check the implicit attribute too. Scope
the previous status around early reads, validate the first name before
a zero-count assignment, and apply element-zero setting changes to
bulk arrays. Run `tests/shell.py` with `-k here_input -k zero_count -k input_array_setting`.

同環境の `deb1d78` で上記の例は 42 ではなく 43 と繰り返し表示した。
保存済みの属性だけを見て入力の設定を省いたため、暗黙の整数属性を持つ
変数で通常の読み手が呼び出し元の標準入力を消費した。暗黙の属性も確認し、
先行処理でも直前の終了値を使い、0文字の代入前に変数名を検証する。
配列の一括読み込みにも要素0の設定変更を反映する。上記試験で確認できる。

In `81a67e5`, `HISTSIZE=0; history -c; exec 3<<<invalid; mapfile -tn1 -u3 HISTSIZE; history -s saved; history`
repeatedly printed saved instead of nothing. Initializing the receiver
reset the limit before the invalid value arrived. Only apply history
limits when index zero is present. See `-k pending_history_limit`.

同環境の `81a67e5` では、上記の例で出力なしのはずが saved が表示された。
無効な値を読む前に配列の初期化で上限が解除されていた。要素0が存在する
場合だけ履歴上限を反映する。上記の試験で空レコードとも区別する。

## 2026-12-27 · Redirect backups / リダイレクトの退避

Linux x86-64 WSL2, `/tmp/pr1ship` (release, tree of `c8f1c10`).
In `test_temporary_pipe_redirect_child_releases_duplicate` a background
shell given `3>&-` still held the writer saved by its parent. It timed
out instead of reading `done` after the parent restored and closed 3.
The timeout repeated with `3>other` and `3>&1`. The old cleanup covered
tracked endpoints only. Tag ordinary undo copies in the private file
registry too, so the child drops them while keeping scripts and its tty.

With `ulimit -n 5; echo foo >x 2>&1; echo "$?"` Tonari repeatedly
reported 1 without creating x instead of writing foo and reporting 0.
The builtin saved both destinations up front. Open each source before
saving its own destination. This also lets a here string reuse its
closed writer's slot. Run `tests/review_builtins.py` with Tonari and
Bash. See [measurements](benchmarks.md#redirect-backups-1227).

同環境・同版で、親が記述子3を復元して閉じても、上記の子シェルに
退避した書き込み端が残り、`done` を読めず時間切れになった。閉じる場合も
ファイルや標準出力へ切り替える場合も再現。追跡中のパイプに加え、通常の
退避用記述子も子で破棄し、スクリプトと制御端末は維持する。

上記の上限5の例では、両方を先に退避していたため x が作られず終了値1に
なった。各入力元を開いた後で個別に退避すると x に foo が書かれ終了値0に
なる。ヒアストリングも書き込み端を閉じた後の番号を再利用できる。
検証は上記のテストと[計測結果](benchmarks.md#redirect-backups-1227)を参照。

Same environment. With `shopt -s lastpipe; exec <<<outer; f(){ exec <<<inner; }; echo piped | f <<<temp; read a; echo "$a"`
the base repeatedly printed `piped` instead of `outer`. Restore the
replacement flag alongside fd 0. With a FIFO, a USR1 trap can run
`exec >out` while an open blocks. Saving after the open preserves the
trap's output destination. See the [regressions](compatibility.md#2026-12-27--redirect-order-and-eof--リダイレクトの順序と-eof).

同条件で上記の入力は outer の代わりに piped を繰り返し出力した。
記述子0の復元時に恒久変更の印も戻す。FIFO の open 待ちで USR1 の
トラップが `exec >out` を実行した場合も、開いた後で退避すれば
トラップが選んだ出力先が残る。

On this host, `exec 7>&1; ulimit -Sn 5; exec -- 7>&-; echo "$?"`
repeatedly printed 1 instead of 0 with `2ebfeda`. The temporary-close
guard treated exec options as a temporary command. Deferring the close
in `3db38b1` let `3>"$(echo leaked >&20; echo /dev/null)"` still write
after `exec 20>&1; ulimit -Sn 15; exec 20>&-` in the same redirect list.
Close immediately instead. If rollback cannot reach the old number, raise
only the soft limit for that dup2 within the current hard limit, then reset
it. No shell code runs during the retry. Run `tests/shell.py` with
`-k above_limit`.

同環境の `2ebfeda` では上記の例で 0 の代わりに 1 が再現した。
オプション付き exec も一時変更とみなしていた。`3db38b1` のように
閉じるのを遅らせると、同じ指定一覧にある後続のコマンド置換が
閉じたはずの記述子20へ書けた。指定順に閉じ、失敗時に元の番号を
復元できない場合だけ、ハード上限の範囲内でソフト上限を上げて
dup2 を再試行し、すぐに戻す。この間シェルの入力は実行しない。
上記テストで確認できる。

## 2026-12-27 · printf output state / printf の出力状態

Linux x86-64 WSL2, Tonari 1.0.1 (`/usr/libexec/tonari/bash`, also
`/tmp/tonari-base` built at `12f37b2`). Repeated runs of
`x=old; x=new printf 'foo%n' x; echo ":$?:$x"` printed `foo:0:old`
instead of `foo:0:3`. With `declare -n r='a[-1]'; printf 'xx%nOK' r`
a failed write returned 0 instead of 1. With `printf '%d\n' a b c >/dev/full`
the write error appeared three times instead of once. The prefix restore overwrote %n, the setter discarded errors and the line flush ignored failed writes.

同環境・同版で上記の入力を繰り返すと、期待した `foo:0:3` が
`foo:0:old` になり、負の添字への代入失敗は終了値 1 のところ 0、
満杯の出力先では書き込みエラーが1回のところ3回になった。一時代入の復元で %n の結果を消し、代入と行出力の失敗を見落としていた。

On the same binary, `exec 9>&1; BASH_XTRACEFD=9; x=$(printf -v BASH_XTRACEFD 2); echo alive >&9`
repeatedly failed with a bad descriptor instead of printing `alive`.
A cloned Session shares the process descriptor table. Use a child for
effectful destinations and indirect locale lookups. A warning flush
also retained bytes it had written until the next 64 KiB of *pending*
output. Drop the written prefix between passes and retain the partial
line. Run `python3 tests/shell.py target/release/tonari -k printf`.
See [measurements](benchmarks.md#printf-state-1227).

同じ実行ファイルで上記のコマンドを繰り返すと、`alive` の代わりに
記述子エラーになった。Session を複製しても記述子は共有されるため、
副作用を持つ代入やロケールの間接参照は子プロセスで実行する。
警告前に書いた行も未出力分が 64 KiB に達するまで残っていたため、
書式の反復の間に書き込み済みの部分だけを捨てる。検証は上記の
printf テストと[計測記録](benchmarks.md#printf-state-1227)を参照。

## 2026-12-22 · Failed redirect reservations / リダイレクト退避失敗

Linux x86-64 WSL2, `de13bd8`. With `ulimit -Sn 3`, a close redirect
can close its target even when the undo copy fails. Its previous owner
could then close an unrelated pipe after number reuse. Retire the owner
on that error path. Run `tests/shell.py` with `-k failed_reservation`
for both orders of process substitution and coprocess cleanup.
In C.UTF-8, a final unpaired backslash also bypassed GNU wildcard
character matching. Check `-k anchored_question` for one and two question
marks followed by a literal backslash.

Linux x86-64 WSL2 の同版で `ulimit -Sn 3` を設定すると、退避に失敗しても
閉じる指定の記述子は閉じられる。元の所有者が再利用後の別のパイプを
閉じていたため、この失敗時にも所有関係を解除した。上記の failed_reservation
でプロセス置換とコプロセスの終了順を入れ替えて確認できる。C.UTF-8 の
GNU 版では末尾の単独のバックスラッシュで文字単位の照合を通らなかった。
上記の anchored_question で疑問符1個と2個の両方を検証できる。

## 2026-12-22 · Pipe lifetime, recall and UTF-8 / パイプの寿命・履歴・UTF-8

Linux x86-64 WSL2, `6133bee` through `cdbe83f`. See the
[measurements](benchmarks.md#runtime-audit-1222) and
[compatibility witnesses](compatibility.md#runtime-audit-1222).

- Closing a temporarily redirected process substitution could strand a
  writer and hang `wait`. Coprocess cleanup could close a file occupying
  its old number. Track the endpoint across save, retirement and restore.
  Restore close-on-exec and release hidden copies in forked children.
  Run `tests/shell.py` with `-k temporary_pipe` for both redirect paths.
- Prefix recall copied each distinct command. Keep row indices and compare
  the text on hash collisions. Key edits by row to avoid searching every
  edited row on each move. Defer resolving a search hit until navigation.
  Clear incremental paint state on leaving search and keep earlier edits
  when passing through an unchanged preview. Check `-k history_prefix_duplicate
  -k reverse_search_navigation -k motion_after_search -k leaving_search_preview`.
- Double-width characters leave unusable cells at wraps. A 19×6 terminal
  could lose the first row while moving to the start of 49 wide characters.
  Retry only an overflowing frame, and erase the prior frame even if the
  new one has no text. Run `cargo test viewport`.
- Fixed-width edge substitution can reuse trim boundaries. Rechecking
  every suffix made long misses quadratic. In UTF-8 glibc could also match
  one scalar as several bytes. Check `-k anchored_question` for literal,
  mixed and negated bracket patterns.

同じ環境と版で以下を確認した。計測値と再現手順は上記リンクを参照。

- プロセス置換の一時リダイレクト中に閉じた書き込み端が残り、`wait` が
  戻らなかった。コプロセス終了時には同じ番号の別ファイルを閉じていた。
  退避・破棄・復元を端点ごとに管理し、復元時に close-on-exec を戻す。
  子では退避した複製を解放する。上記の temporary_pipe で両経路を確認できる。
- 前方一致のたびに行全体を複製していた。行番号を保持し、ハッシュ衝突時は
  本文を照合する。編集も行番号で引き、移動ごとの全件探索を省く。
  検索結果の位置は移動時に解決する。検索を抜けたら通常表示に戻し、
  保存行を見ただけなら以前の一時編集を残す。上記の履歴テストで確認できる。
- 全角文字が折り返す際の余りで、19行6列で全角49文字の先頭に移動すると
  先頭行が消えた。実際にあふれた場合だけ描画範囲を縮め、表示内容が空でも
  古い画面を消す。`cargo test viewport` で確認できる。
- 固定長の先頭・末尾置換は削除処理と境界判定を共有し、末尾不一致での
  二次時間の再照合を省いた。glibc では UTF-8 の1文字が複数バイトとしても
  一致したため、上記の anchored_question で混合パターンや否定集合も検証する。

## 2026-12-22 · Test runner signals / テスト実行時のシグナル

On Linux WSL2, launching `python3 tests/shell.py … -q &` from
`/usr/libexec/tonari/bash` 1.0.0 (`BASH_VERSION=5.2.0(1)-tonari`) produced
32 failures, including both Bash 5.3.20 and Tonari ignoring SIGQUIT.
The test expected status 131 from `v=$(kill -QUIT $BASHPID; echo bad)`
but observed 0 and `bad`. The background launcher passes ignored SIGINT
and SIGQUIT to the driver. Reproduced with
`python3 -c 'import signal; print(signal.getsignal(signal.SIGQUIT))'`
which prints 0 in foreground and 1 when followed by `& wait`.
Run the driver in the foreground to test ordinary signal handling.

Linux WSL2 の上記 Tonari でテストをバックグラウンド起動すると32件失敗し、
Bash 5.3.20 と Tonari の両方が SIGQUIT を無視した。上記の置換で期待した
状態 131 に対し、状態 0 と `bad` を得た。非対話のバックグラウンド起動で
SIGINT・SIGQUIT の無視を引き継ぐ。上の Python コマンドでも前景の 0 に対して
`& wait` では 1 となり再現した。通常のシグナル処理の検証は前景で実行する。

## 2026-12-22 · Interrupted bracketed paste (#124) / 貼り付けの中断

The tty can flush the opening marker on VINTR or VQUIT before the editor
sees it. While editing with bracketed paste, save the signal characters
and read them in order with ISIG off. Restore signal handling for callbacks,
nested reads and terminal handoff. A physical interrupt within a packet
discards through its terminator before dispatching the trap once.
A second interrupt abandons the wait if the sender has stopped.
Do not consume a byte beyond the marker. Otherwise a trapped interrupt
immediately after the paste can have different effects depending on the
packet length. Run `python3 tests/shell.py target/release/tonari -k paste`.
See [measurements](benchmarks.md#paste-124).

端末が VINTR や VQUIT を受けると、エディタが読む前に開始マーカーが
消える場合がある。貼り付け対応の編集中はシグナル文字を保存し、ISIG を
外して順に読む。コールバック、入れ子の読み取り、端末の引き渡しでは元に戻す。
中断した貼り付けは終端まで捨ててからトラップを一度実行する。送信が止まった
場合は再度の中断で待機を解く。終端の次の1バイトまで読むと、貼り付けの
長さによって直後のトラップの作用が変わる。上記のテストと
[計測結果](benchmarks.md#paste-124)を参照。

## 2026-12-22 · Audit after 1.0.0 / 1.0.0 後の監査

Compare with v1.0.0 (`8d8ab9c8`), the first build to contain none of
the fixes below. Each has a witness in `tests/shell.py`.

**Sorting names.** Apple's `strcoll` compares bytes for a pair that it
cannot convert, so the order in EUC-JP, EUC-KR, GBK or Big5 need not be
transitive. The standard sort may panic on such an order, and `echo *`
or Tab over 36 files ended the shell. Use a merge that accepts any
answer. Even halves also need fewer of the costly comparisons. An
uneven bottom-up merge and binary insertion were both slower than
v1.0.0 for some orders of 21 names.

**Directory times on Linux.** A file system stamps an edit with the time
of the last clock tick. Two edits within one tick leave the same times,
and the command cache kept the older listing.
`test_shell_paths_completions_and_wait` failed in 10 of 36 runs in
v1.0.0 and in none of 36 after listings younger than 20 ms stay out of
the cache. Do not dismiss an intermittent failure because the previous
release has it too.

**Quotes on piped input.** Lines inside an open compound command skip the
full parse, so history expansion does not know about a quote opened
there and expands `!!` in it. A scanner that followed the quote over
those lines was withdrawn after several review rounds had each found
another wrong state or quadratic case. The remaining work is filed as
#128. Here-documents were up to 41 times slower in one version, which
the wall time of a script that starts `cat` had hidden.

**Commands in parentheses.** On piped input every line in `( … )`, `$( … )`
or `f() ( … )` parsed the command again from its start. 1,200 short `if`
commands took 22 billion instructions and now take 0.2 billion. The first
version was 9 times slower for one long `if` in the group. Limit the
square of a fragment's length by the bytes already read, so that its
repeated parses stay a small part of one full parse. A here-document
that closes with `E)` must return to the full parser, or the group
swallows the lines after it. The same idea for `elif` arms was withdrawn
and is filed as #129.

**Stopped jobs.** Bash lets the command after `jobs` exit without a
warning. An attempt to do the same was withdrawn (#130). Listings with
filters, new background jobs, prompt hooks, traps and completion
functions each hid a warning, and a lost warning ends the job.

**Measuring.** Wall times varied by several percent. Instructions
retired (`/usr/bin/time -l` on macOS) repeat to about 0.2% and found the
regressions of 0.4% to 54% that were removed before the final build.
Generate several orders and sizes. A sort that won with 20 and 31 names
lost with 3, 11 and 21.

比較対象は、以下の修正を含まない v1.0.0（`8d8ab9c8`）。各修正の確認例は
`tests/shell.py` にある。

**名前の並べ替え。** Apple の `strcoll` は変換できない組をバイトで比べるため、
EUC-JP、EUC-KR、GBK、Big5 では順序が推移的とは限らない。標準ソートは
そのような順序で panic することがあり、36 個のファイルに対する `echo *` や
Tab でシェルが終了した。どんな比較結果でも動くマージに替えた。半分ずつ
分けると、重い比較の回数も減る。下から積むマージと二分挿入は、21 個の
並び方によって v1.0.0 より遅かった。

**Linux のディレクトリ時刻。** 変更時刻には直前のクロック刻みの値が入る。
同じ刻みの中で2回変更すると時刻が変わらず、コマンド名のキャッシュに古い
一覧が残った。`test_shell_paths_completions_and_wait` は v1.0.0 で 36 回中
10 回失敗した。変更から 20 ms 未満の一覧をキャッシュしないようにすると
36 回とも成功した。前の版でも失敗するという理由で、不安定な試験を
見過ごさないこと。

**パイプ入力の引用符。** 複合コマンドの途中の行は全体の構文解析を省くため、
そこで開いた引用符が履歴展開に伝わらず、引用符内の `!!` が展開される。
省いた行の引用を追う処理は、レビューのたびに別の誤りや行数の2乗の時間が
かかる例が見つかったので取り下げ、#128 に残した。途中の版では
ヒアドキュメントが最大 41 倍遅かったが、`cat` を起動するスクリプトの経過時間
では気付けなかった。

**括弧の中のコマンド。** パイプ入力では、`( … )`、`$( … )`、`f() ( … )` の中の
各行で、コマンドを先頭から解析し直していた。短い `if` 1,200 個で 220 億命令
かかっていたのが 2 億命令になった。最初の版は、括弧の中に長い `if` が1つある
だけで 9 倍遅かった。断片の長さの2乗を読み込み済みのバイト数以下に抑えると、
断片の解析の繰り返しは全体の解析1回の一部で済む。`E)` で閉じるヒアドキュメントは
全体の解析に戻す。戻さないと、後の行まで括弧の中に取り込む。`elif` の腕に同じ
方法を使う変更は取り下げ、#129 に残した。

**停止中のジョブ。** Bash は `jobs` の直後のコマンドなら警告なしで終了する。
同じ動作にする変更は取り下げた（#130）。絞り込んだ一覧、後から始めた
ジョブ、プロンプトのフック、トラップ、補完関数のそれぞれで必要な警告が消え、
警告が消えるとジョブも失われる。

**計測。** 経過時間は数 % ばらついた。実行命令数（macOS の `/usr/bin/time -l`）の
ばらつきは約 0.2% で、最終版までに取り除いた 0.4〜54% の低下を検出できた。
並び順と件数は複数試す。20 個と 31 個で速かったソートが、3 個、11 個、21 個では
遅かった。

## 2026-12-22 · Visible job states (#130) / 端末に表示したジョブの状態

A recent listing alone cannot justify ending a job. For example, `jobs -r`
omits a stopped process. Record the prompt number on each job whose state
was printed on the controlling terminal. Invalidate it on state changes.
Compare the executing command's source and range to the prompt submission
so a hook, trap or nested command cannot stand in for the user.
Run `python3 tests/shell.py target/release/tonari -k jobs_listing -k exit_after_visible_jobs`.
See [PTY measurements](benchmarks.md#jobs-list-130).

`jobs -r` は停止ジョブを表示しない。直近に一覧を出しただけでは終了の根拠に
ならないため、制御端末に状態を出したジョブごとにプロンプトの番号を記録し、
状態が変われば無効にする。実行中のコマンドと入力のソース・範囲を照合し、
フック、トラップ、入れ子の呼び出しを除外する。上記のテストと
[端末計測](benchmarks.md#jobs-list-130)で確認できる。

## 2026-12-22 · Ctrl-Z after a pipeline tail exits / パイプライン末尾の終了後の Ctrl-Z

On Linux x86-64 in a PTY, run the following in interactive Bash 5.2.37
and PR #131 at `258c15ae` (`/tmp/tonari131/target/release/tonari`,
1.0.0, `BASH_VERSION=5.2.0(1)-tonari`). Press Ctrl-Z after `true` exits
while `sleep` is running, then clean up with `kill -9 %1`.

```sh
for i in 1; do sleep 4 | true; echo inner; done; echo rc=$?
```

Both reported a stopped job. Bash printed only `rc=148` after the notice.
Tonari ran the remaining loop body and printed `inner` and `rc=0`.
Removing `| true` gave `rc=148` in both. In `Jobs::note_suspended`,
`Job::status()` returns the completed last stage's zero before reaching
the stopped stage. Loop control needs the stop signal independently of
the pipeline exit status.

Linux x86-64 の PTY で上記の Bash と Tonari を対話起動し、`true` 終了後、
`sleep` の実行中に Ctrl-Z を押した。確認後に `kill -9 %1` で片付ける。
両方とも停止を表示したが、Bash はその後に `rc=148` だけを出し、Tonari は
ループの残りを実行して `inner` と `rc=0` を出した。`| true` を除くと両方とも
`rc=148` になった。`Jobs::note_suspended` が使う `Job::status()` は停止した
段に達する前に末尾の終了値 0 を返す。ループの中断判定にはパイプラインの
終了値とは別に停止シグナルが必要になる。

The converse also reproduces. Replace `sleep 4 | true` with
`sh -c 'kill -STOP $$' | sh -c 'exit 148'` and press no keys after Enter.
Only the PR breaks the loop. A numeric exit status cannot identify Ctrl-Z.

逆に `sleep 4 | true` を `sh -c 'kill -STOP $$' | sh -c 'exit 148'` に替え、
Enter 後はキーを押さないと、PR 版だけがループを抜けた。数値だけでは
Ctrl-Z を判定できない。

### Running jobs at exit / 終了時の実行中ジョブ

In separate fresh PTYs on the same system, enter the first line of each
pair, wait 250 ms and enter the second. Keep the PTY open to read the result.

同じ環境で各組を別の新しい PTY で試す。1 行目の実行から 250 ms 後に
2 行目を入力し、出力が届くまで PTY を開いておく。

```sh
sh -c 'trap "" HUP; kill -STOP $$; sleep .3' | sh -c 'trap "" HUP; trap "echo got-term >&2; exit" TERM; sleep .7; echo survived >&2' &
jobs -l; exit; exit
```

```sh
sh -c 'trap "" HUP; trap "echo got-term >&2; exit" TERM; kill -STOP $$; sleep .3; echo survived >&2' &
jobs -l; trap 'kill -CONT %1' EXIT; exit; exit
```

Bash and the local main build printed `survived` in both cases. PR #131
printed `got-term` twice across the two runs. `Jobs::end_stopped` signals
the whole group if any member is stopped, even when another is running.
The second job resumes in the EXIT trap, but the kill builtin leaves the
recorded stop in place. Cleanup needs the current state of the whole job
so that running work can finish.

両例とも Bash と手元の main 版は `survived`、PR 版は `got-term` を出した。
`Jobs::end_stopped` は一部のプロセスだけが停止していてもグループ全体へ
TERM を送る。後者では EXIT トラップ内で再開しても kill 組み込みが停止記録を
更新しない。実行中の処理を打ち切らないよう、終了処理にはジョブ全体の
最新の状態が必要になる。

**2026-12-22 follow-up.** Check each child's recorded stop signal in
`note_suspended`. After the EXIT trap, poll without waiting for a SIGCHLD
notification and require a stopped member and no running members before
sending TERM and CONT. All four failures above now pass, as does the
control where a fully stopped job must receive TERM. Run
`python3 tests/shell.py target/release/tonari -k test_exit_only -k test_loop_uses_stopped`.
See [PTY timings](benchmarks.md#job-stop-20261222).

**2026-12-22 追記。** `note_suspended` で各子プロセスの停止シグナルを確認する。
EXIT トラップ後は SIGCHLD の通知を待たずに状態を再取得し、停止中の子がいて
実行中の子がいない場合だけ TERM と CONT を送る。上記の失敗 4 例と、
停止したままのジョブが TERM を受ける対照例が上記コマンドで通った。
[端末での計測](benchmarks.md#job-stop-20261222)も参照。

## 2026-12-22 · Existing input behavior / 既存の入力処理

On `8d8ab9c8`, `17d05f8` and Bash 5.2.37, passing the following to `-c` executes
`echo BODY` and exits 2. Dash keeps both lines as data and exits 0.
The compact `EOF)` path in `parser::here_doc::body` commits before checking
for the later exact delimiter. Separately, a file with `x=${u:-` followed by
N lines of `$((1+2))` and a final `}` reparses the growing prefix on each
line in `input::run`. With u unset, `echo ${#x}` prints 2N+1 at N = 200,
400 and 800. Neither observation is new to this PR.

```sh
x=$(cat <<'EOF'
EOF)
echo BODY
EOF
)
printf '<%s>\n' "$x"
```

`8d8ab9c8`、`17d05f8` と Bash 5.2.37 で上記を `-c` に渡すと `echo BODY` が実行され、
状態 2 で終了した。Dash は 2 行ともデータとして扱い状態 0 で終了した。
`parser::here_doc::body` は後続の完全一致を調べる前に `EOF)` で打ち切る。
別件で、ファイルに `x=${u:-`、N 行の `$((1+2))`、`}` を順に書くと
`input::run` が毎行それまでの入力を再解析する。u が未設定の場合、
N = 200、400、800 で `echo ${#x}` は 2N+1 を出した。どちらも既存の挙動。

### Follow-up on 2026-12-22 / 同日の追記

In a command string or seekable script, look for an exact delimiter before
accepting a compact close and remember the decision until the surrounding
command ends. Shared stdin must stop immediately to leave the next line for
`read`. Check `test_compact_heredoc_preserves_next_input_unit`, including
verbose files, a literal closing parenthesis and aliases after an `if`.

For #128, the innermost unfinished fragment already carries the lexer's
quote and here-document state. Use it before expanding history. For #129,
only a nonempty then-body permits another branch. Parse short branch
headers and nested arms separately within the prefix budget, and use the
operand lexer to skip balanced expansions. This avoids parsing the growing
prefix at each boundary. See [pipe measurements](benchmarks.md#input-128).

コマンド文字列とシーク可能なスクリプトでは、完全一致の終端を探してから
短縮形の採否を決め、外側のコマンドが終わるまで保持する。共有標準入力は
`read` に次の行を残すため即座に閉じる。上記テストは `-v`、右括弧を含む
終端、`if` の後のエイリアスも検証する。

履歴展開の前に最も内側の解析断片から字句解析器の引用とヒアドキュメントの
状態を取得する（#128）。空でない then 節の後だけ次の分岐を許す（#129）。
既読量に応じて短い分岐や入れ子の節を個別に解析し、閉じた展開はオペランドの
字句解析器で確認する。これにより毎回先頭から解析せずに済む。
[パイプ入力の計測](benchmarks.md#input-128)を参照。

## 2026-12-21 · GitHub branch maintenance / GitHub のブランチ管理

Tonari needs only one permanent branch, `main`. The tag workflow in
[packages.yml](../.github/workflows/packages.yml) deploys the APT and RPM
artifact to the `github-pages` environment. Its push to `main` updates the
separate Homebrew tap. Protecting Tonari's `main` therefore leaves both
publication paths intact. Only the eight regular PR checks are required
because the package workflow filters PRs by path. After changing a ready
PR, return it to draft and mark it ready again to run checks on the new head.

Tonari の常設ブランチは `main` だけでよい。タグから起動する
[packages.yml](../.github/workflows/packages.yml) は APT・RPM の成果物を
`github-pages` 環境にデプロイする。`main` への push 先は別リポジトリの
Homebrew tap なので、Tonari の `main` を保護しても両方の公開手順を維持できる。
パッケージ検査は変更パスで対象を絞るため、必須にしたのは通常の PR 検査 8 件。
Ready 後に修正する場合は Draft に戻し、修正後に再び Ready にして最新の先端を検査する。

Verify Pages mode (`workflow`), protection and automatic deletion (`true`) /
Pages の公開方式（`workflow`）、保護設定、自動削除（`true`）の確認

```sh
gh api repos/sanohiro/tonari-shell/pages --jq .build_type
gh api repos/sanohiro/tonari-shell/branches/main/protection
gh api repos/sanohiro/tonari-shell --jq .delete_branch_on_merge
```

## 2026-12-21 · Linux preview memory and PTY boundaries / Linux のメモリ測定と端末出力の境界

On WSL2, `tools/bench_shell_memory.py --picker 20000` could time out
waiting for Bash's pager after Tonari had printed “Tab select”.
Reproduced with `/tmp/k4/pkg/shell-current/tonari` (22e2b7e CI, 0.2.9).
The PTY command `printf '%s\n' "${BASH_VERSION-}"` confirmed
`5.2.0(1)-tonari`. The submitted `echo "$BASH_VERSION"` frame contained
the old prompt before the paste-mode reset. The version arrived in
the next read. The driver now waits for bracketed paste to resume and
looks for the next prompt after that boundary. Repeat the picker in
both shell orders and verify the argument after each dismissal.

Use both PSS and RSS for the same process at the same checkpoint.
Sharing changes the order between shells. Also check the first history
command after startup, since the prompt can precede history loading.
[Linux measurements and commands](benchmarks.md#preview-memory)

WSL2 で上記の補完試験を行うと、Tonari が候補を表示しているのに測定側が
Bash のページ送りを待って停止する現象を再現した。バージョン確認の入力を
確定した画面には直前のプロンプトが含まれ、バージョンは次の読み取りで
届いた。測定側でブラケットペーストの再開を待ち、その後のプロンプトを
確認するように修正した。実行順を入れ替え、一覧を閉じた後の引数も検証した。
メモリの大小は共有ページの数え方や履歴の初回利用で変わるため、同じ時点で
PSS と RSS を記録する。[測定結果とコマンド](benchmarks.md#preview-memory)

## 2026-12-21 · Timing the completed command / 補完後の出力までの計測

On Apple M1, most of the time Homebrew Bash 5.3.20 took to launch,
complete a path and print it elapsed between Tab and the completed
filename. The first prompt alone misses this wait. Keep the two
measurements separate. Run the [same PTY sequence as on Linux](benchmarks.md#preview-macos)
and compare the `prompt`, `tab` and `startup-output` columns. The
driver checks the completed name and the output after Enter.

Apple M1 の Homebrew Bash 5.3.20 では、起動からパスを補完して出力するまでの
時間の大半を、Tab を押してからファイル名が表示されるまでに費やした。
初回プロンプトだけではこの待ち時間が分からないので、出力までの時間も
別に示す。[Linux と同じ端末試験](benchmarks.md#preview-macos)で補完した
名前と Enter 後の出力を確認し、`prompt`、`tab`、`startup-output` の列を比べる。

## 2026-12-21 · Five-shell comparisons / 5シェルの比較

A two-shell pass count cannot be reused for a five-shell table. Bash and
zsh can both run a local declaration that fails in ksh93, and dash
rejects here strings. Run each ShellBench witness once in every shell,
using `command -v foo` only for the function check outside timing. Keep
the same successful cases across all columns. A median speed ratio of
one can still hide differences in individual pipelines. Publish per-case
measurements alongside the summary. [Inputs, commands and results](benchmarks.md#preview-five)

2シェルの比較件数を5シェルの表に流用できない。例えば ksh93 では
`local`、dash ではヒアストリングを使う項目が失敗した。ShellBench の
計時前に各ケースを全シェルで1回ずつ確認し、関数の有無だけは
`command -v foo` で調べる。全列の対象をそろえ、中央値だけでは見えない
パイプラインごとの違いを[実測と再現手順](benchmarks.md#preview-five)に残した。

## 2026-12-21 · Queued input and exported values / 連続入力と環境変数

A PTY can return the typed command before its output. End the argument
with two single quotes in the warm editing probe. Only the executed
`echo` can now put the measured word directly before CRLF. In
`editor::line`, a kill followed immediately by ordinary text can skip the
empty draft. An unbound queued Enter can paint the final frame with its
newline. Keep the edit actions, key bindings and foreground input boundary.
Exercise `test_replaced_draft_keeps_bindings_and_foreground_input`.

An equal export reassignment advances the generation without changing
the external environment. Once `Environment::prepare` has verified the
snapshot, remember that generation in the session. Clones can share the
same snapshot and have different bindings. Keep checking dynamic exports.
For small redirected captures, prepare the reusable `_=` buffer before
fork. The substitution shell still parents the utility. Run
`test_revalidated_exports_and_prefixed_commands` and
`test_here_capture_context`. [Linux measurements](benchmarks.md#queued-input)

端末ではコマンドの入力表示を実行結果と取り違えることがある。起動済みの
シェルの試験では引数の末尾に空の引用符を付け、実行結果だけが計測対象語の
直後に改行を出すようにした。行の削除直後に通常文字が届いていれば空行の
描画を省ける。標準の Enter が続くときは確定行と改行を一度に出力する。
編集操作とキー設定、子プロセスが読む入力の境界は維持する。

同じ値の再代入でも環境変数の世代は進む。全項目が一致したら照合済みの世代を
セッションごとに更新する。複製先と共有する環境本体に世代を書き戻すと、
別々の代入を区別できない。動的な値は毎回確認する。小さなヒア入力を伴う
コマンド置換では `_=` の領域を fork 前に用意し、実行するコマンドの親には
置換用シェルを残す。上記の回帰試験と[Linux 実測](benchmarks.md#queued-input)を参照。

Separate observation on 2026-12-21, WSL2 x86-64. The previous
`/tmp/k4/base` (CI 0f13909, Tonari 0.2.9, BASH_VERSION 5.2.0(1)-tonari)
and the development build `/tmp/k4/field` consistently print `1 0` for
`export BASH_SUBSHELL; a=$(/usr/bin/printenv BASH_SUBSHELL <<<hi); echo "$a $BASH_SUBSHELL"`.
Bash 5.3.20 prints `0 0`. Tonari exports the active depth through
`environment_changes`. This predates the launch changes and is outside
this performance pass.

別件の観測。同じ入力で Bash 5.3.20 の期待値は `0 0`、変更前の Tonari
と試作版は繰り返し `1 0` になった。Tonari は現在の置換の深さを環境に
反映する。今回の高速化より前からの差で、ここでは挙動を変更していない。

## 2026-12-21 · Python process timing / Python のプロセス計時

In CPython 3.14.6 on Linux, `Popen._wait(timeout=...)` uses nonblocking
waitpid followed by sleeps starting at 1 ms. A process can close its
output before it is reapable. On WSL2 this affected short Tonari and
Bash commands at different rates and reversed comparisons. Count
`subprocess.time.sleep` calls and repeat with blocking waitpid. Keep
a timeout around the driver to bound the run. [Both measurements](benchmarks.md#ci-wait)

Linux の CPython 3.14.6 でタイムアウト付きの終了待ちを使うと、出力が
閉じた時点で終了状態を回収できない場合にまず 1 ms 休止する。WSL2 では
シェルごとに発生率が異なり、短い処理の順位が逆転した。上記の関数の
呼び出し回数を数え、計測全体に制限時間を設けた通常の終了待ちでも比較する。
[両方式の実測](benchmarks.md#ci-wait)を参照。

## 2026-12-21 · Editor redraws and separate observations / 再描画と別件の観測

`Highlight::update_paths` compares validated operands with the underlines
in the rendered frame. Two spellings can occupy the same range. Verify
with `cargo test --locked only_repaint_changed_underlines`. When a history
hint is already on screen, an unfinished command can start a PATH worker
for every keystroke. Give the next input up to 1 ms to cancel that work.
An idle external name can therefore receive its color up to one polling
interval later. See [Linux PTY measurements](benchmarks.md#editor-input).

下線の更新は実際に描いた範囲と照合する。文字数が同じ別のパスへの
置き換えも上記テストで確認できる。履歴候補を表示済みのとき、コマンド名の
入力途中で毎回 PATH 探索を始めず、最大 1 ms の間に次の入力が来れば
そちらを優先する。外部コマンドの色付け開始はその分遅れる場合がある。
[Linux の計測](benchmarks.md#editor-input)を参照。

Separate PTY observations on WSL2, reproduced on Tonari 0.2.9 at
`/tmp/keys/final` (43686e1 source) and `/tmp/k2/quiet` (editor trial).
`printf '%s\n' "${BASH_VERSION-}"` gave `5.2.0(1)-tonari`. Causes unconfirmed.
These predate the redraw work.

- After `bind '"xy": self-insert'`, typing `echo xy` prints x. Bash 5.3
  inserts y. With `complete -W 'alphabet' echo` and `bind '"h": self-insert'`,
  type `echo alp`, wait for the hint and send h, Right and Enter together.
  It prints alph instead of accepting alphabet.
- Underline an existing foo in `cat foo`, remove foo from another process,
  then send x and DEL together. Ctrl-L still underlines the absent file.
  With a private PATH containing zzabcdef, type zzab, create executable
  zzabc externally and type c. The longer suffix remains visible although
  typing zzabc at a fresh prompt offers none.

上記2つの実行ファイルで再現した既存の別件で、原因は未確認。
複数キーの self-insert は Bash の末尾文字と異なり先頭文字を挿入し、
明示的に割り当てた h と右矢印を続けて送ると表示中の候補を受理しない。
編集中に外部でファイルを削除すると下線が残る場合がある。完全一致する
実行ファイルを追加した場合にも、以前の長い候補が残ることがある。

## 2026-12-20 · Command color on recall / 履歴呼び出し時のコマンド色

On WSL2, a PTY trace showed a plain line followed by the same line with
a green builtin name after recall. The second write can overlap the next
keystroke. For full redraws, `EditorState::render_frame` now resolves
keywords, functions, active aliases and enabled builtins in memory before
painting. Keep filesystem checks in `Highlight::verify` after display.
Incremental edits can emit adjacent spans of the same color. Use Ctrl-L
when checking contiguous spans and check the first frame separately with
`python3 tests/shell.py "$T" -k recall_colors -k syntax_colors`.
[PTY measurements and controls](benchmarks.md#linux-redraw)

WSL2 の疑似端末で履歴を呼び出すと、組み込み名を緑にするために同じ行を
もう一度書き出していた。次のキー操作と重なるため、全体を描くときは
予約語、関数、有効なエイリアスと組み込みを先にメモリ上で判定する。
ファイルの確認は初回表示後に残す。差分描画では同色の範囲が分かれるので、
連続した色の検査では Ctrl-L で再描画し、履歴の初回表示は別に検査する。
上記コマンドと[計測記録](benchmarks.md#linux-redraw)で確認できる。

## 2026-12-20 · Repeated record processing / レコード処理の反復

In `PreparedCommand::literal_builtin`, classify the spelling of literal
`read -r` targets once. Never cache the binding. `assign_fields` still
checks export state, references and variable attributes at each write.
Keep the input offset check for other consumers and file edits. The direct
top-level dispatch retains arithmetic status and substitution cleanup.
Verify with `python3 tests/shell.py "$T" -k raw_read_fields -k loop_read`.

In `Matcher::matches_session` and `matches`, a simple `?` pattern with
an ASCII subject prefix can reject a longer value without allocating a
C string. Compiling that distinction once avoids scanning a long pattern
for each short subject. The trial at `bdb8d90` scanned every time, which
made the inverse workload slower. Keep the locale-aware fallback when
the relevant bytes include non-ASCII text. Test with
`python3 tests/shell.py "$T" -k question_pattern_width -k fixed_question_case`. See [measurements](benchmarks.md#linux-records).

リテラルの `read -r` では代入先の名前の種類を初回に判定する。変数の
参照先、属性、export 状態は毎回確認し、他の読み手やファイルの変更を
見落とさないよう入力位置も確認する。トップレベルで直接呼ぶ場合も
算術展開用の終了状態とプロセス置換の後処理を維持した。

単純な `?` パターンでは先頭の必要な範囲が ASCII なら、長すぎる値の
全体を C 文字列にコピーせずに不一致を判定できる。逆に短い値と長い
パターンでは、試作版 `bdb8d90` がパターン全体を毎回調べて遅くなった。
種類の判定をコンパイル時に移し、非 ASCII の照合はロケールに従う。
上記テストと[計測記録](benchmarks.md#linux-records)を参照。

## 2026-12-20 · Decimal output in printf / printf の十進出力

In `session::printf::render`, bare `%d`, `%i` and `%u` were still parsing
a field specification and formatting through `write!`. Reusing the operand
parsers preserves octal, hex and character input and diagnostic ordering.
Append the decimal digits from the existing itoa buffer directly. These
fields consume no cache slot on any repetition. Keep widths, precision
and flags on the general path. Check `tests/shell.py -k printf` and the
[loop and bulk measurements](benchmarks.md#bare-decimal). ShellBench's
literal `printf "test\n"` does not exercise numeric formatting.

`session::printf::render` では、幅などの指定がない `%d`、`%i`、`%u` にも
書式解析と `write!` が残っていた。引数の読み取りは共通にして、八進・
十六進・文字入力と診断順を保ち、itoa の十進表現を出力に直接追加する。
繰り返し時もこれらの変換にキャッシュ枠は使わない。幅・精度・フラグ付きは
従来どおり。上記テストと[一括出力・反復実行](benchmarks.md#bare-decimal)
で確認できる。ShellBench の printf は固定文字列なので対象外。

## 2026-12-20 · Here input in command substitution / コマンド置換の標準入力

On Linux x86-64 WSL2, the trial executable `/tmp/wins/cached` printed
`0:2` for the following input. Bash 5.3 and Tonari at `2715c26` printed
`0:3`. The trial sampled exported LINENO before entering the child.

```sh
export LINENO
a=$(
 printenv LINENO <<<hi)
echo "$?:$a"
```

A second reproducible trial regression in `/tmp/wins/candidate` (`3a886d6`)
printed `hi` for `echo "${ set -n; }$(cat <<<hi)"`. Bash 5.3 and the
previous Tonari printed an empty line. Direct launch bypassed the
statement evaluator's noexec check after the first expansion changed it.

Linux x86-64 WSL2 の試作版 `/tmp/wins/cached` は、上の入力で
子シェルに入る前に export 済みの LINENO を読み、Bash 5.3 と
`2715c26` の `0:3` に対して `0:2` を返した。次の試作版
`/tmp/wins/candidate`（`3a886d6`）では上の echo が空行の代わりに
`hi` を出力した。先の展開で有効になった noexec を文の評価器で
確認する前に起動したため。どちらも再現を確認した。

`prepare_here_capture` now checks noexec and dynamic exports before
preparing a launch. It counts borrowed input bytes before cloning so
large values expand once. For a short, inert input it builds argv, the
environment and stdin file actions before fork. The substitution shell
still launches the external command and waits for it. Removing that
process would change the utility's parent. Check `tests/shell.py` with
`-k here_capture` and `-k redirected_capture_parent_identity`. The
[measurements](benchmarks.md#here-capture) separate launch savings from
variation between ShellBench runs.

`prepare_here_capture` は起動準備の前に noexec と動的変数の export を
確認する。入力の長さをコピー前に数え、大きな値の展開を一度に抑える。
副作用のない短い入力では、引数・環境・標準入力の設定を fork 前に用意し、
置換用シェルが外部コマンドを起動して終了を待つ。このプロセスを省くと
外部コマンドから見える親が変わる。上記のテストで確認できる。
[実測記録](benchmarks.md#here-capture)では、起動準備の短縮と
ShellBench の実行ごとのばらつきを分けて示す。

## 2026-12-20 · Reusing raw read lengths / 行長の再利用

With the [log report](benchmarks.md#field-read-preview), `strace -c` showed
2,001 lseek calls for 1,000 records. Extending the loop's byte-count
predictions to literal `read -r k v` cut that to 1,035. Never retain unread
file contents. A body reader, file edits and changed IFS must remain
visible. Check `tests/shell.py` with `-k raw_read_fields -k loop_read`.
Keep [public suite results](benchmarks.md#public-preview) tied to the
tested build. Linux also runs GNU expr substr, so its denominator differs.

[ログ集計](benchmarks.md#field-read-preview)の1,000行で lseek は2,001回。
固定名の `read -r k v` でも行のバイト数だけを予測すると1,035回に減った。
未読の内容は保持せず、途中の読み取り、書き換え、IFS 変更を反映する。
上記テストで確認。[公開ベンチ](benchmarks.md#public-preview)は測定版を明記。
Linux は GNU expr substr も実行できるため比較件数が異なる。

## 2026-12-20 · Queued acceptance / 連続入力での補完確定

On WSL2 x86-64, the experimental 0.2.9 binary `/tmp/opt/second` (based on
`f8236ab`) reproduced a regression with no history and a file named
`zebrazz`. Type `echo z`, wait for the dim suffix, then send `e`, Right,
Enter in one packet. It printed `ze` instead of `zebrazz`. The extra
worker-side check for readable stdin saw the queued Enter even during
explicit acceptance. Removing that check restored the result in
`/tmp/opt/third`. Keep cancellation under the caller's predicate.
Run `tests/shell.py` with `-k accept_before_queued_enter`.

WSL2 x86-64 で試作版 `/tmp/opt/second`（0.2.9、`f8236ab` ベース）に再現。
履歴なしで `zebrazz` を置き、`echo z` の薄い補完が出たら e、右矢印、Enter を
一括送信すると、期待した `zebrazz` が `ze` になった。試作で追加したワーカーの
入力確認が明示的な確定時にも後続の Enter を検知したため。確認を外し、
中断の判断を呼び出し元に戻した `/tmp/opt/third` で上記の回帰テストが通った。

## 2026-12-20 · Timing the release / 配布版の計測

The static musl CI build already launched faster than dash here. The GNU
link change cannot explain that result. Keep the build identity with each
measurement and check interaction separately. A shorter time to first
prompt did not predict Tab or history latency. Reproduce with
[the PTY, hyperfine and UnixBench commands](benchmarks.md#readme-preview).

この環境で静的 musl 配布版は GNU 版のリンク変更前から dash より起動が速い。
ビルドを明記し、初回表示とキー操作を分けて測る。初回表示の優位は Tab や
履歴呼び出しには及ばなかった。[再現手順](benchmarks.md#readme-preview)

## 2026-12-20 · Linux startup and the unwinder / Linux 起動時のリンク

The original README comparison used a local Cargo release. On native x86-64
GNU/Linux, `strace -e openat,mmap target/release/tonari -c true` showed
that even a shell doing no I/O mapped libgcc_s. The compiler's libgcc_eh
archive can satisfy Rust's unwind references during linking. Check
`readelf -d target/release/tonari | grep NEEDED` after a locked release
build. On Pengwin the list changed from libgcc_s and libc to libc alone.
Cargo's build script did not expose the final crate's abort policy in
the initial probe. Check `panic = "abort"` in the binary itself.
Skip the optimization for cross builds, missing archives, non-GNU targets
and builds that unwind panics. This keeps the static musl release path
independent of the host compiler's unwinder.
[Measurements and controls](benchmarks.md#linux-gnu-launch)

旧 README で使った通常の Cargo ビルドでは、`true` だけでも libgcc_s の読み込みが
発生した。GNU/Linux のネイティブビルドでコンパイラ付属の libgcc_eh が
利用できる場合は、リンク時にアンワインド用シンボルを解決する。
上記の readelf で Pengwin 上の共有依存が libc のみになることを確認した。
最初の試行ではビルドスクリプトで最終バイナリの panic 設定を判定できなかったため、
実行ファイル側で確認する。クロスビルド、アーカイブのない環境、panic を
巻き戻す設定、配布用の静的 musl ビルドは従来のリンク方法を維持する。

## 2026-12-20 · Closing the December 19 audit / 12 月 19 日の監査の残件

The earlier status rollback is superseded. GNU `builtins/common.c` sets
`EX_BADUSAGE` in `no_args`. The reader that catches the discard determines
the visible status. In `test_audit117_discard_routes`, a script and a group
stage report 2, a direct builtin stage, command substitution and `-c` report 1.
Unwind through nested `eval` and source readers. A further pair of parentheses
in `$(…)` must retain the outer reader even after the child clears its
immediate substitution flag. The first nested reader wins. In a script,
a substitution inside eval preserves 2, while eval inside a substitution
preserves 1. Validate a numeric operand before counting extras.

A conditional assignment does not automatically test the body of a
current-shell substitution. Compare GNU `execute_cmd.c` and `builtins/evalstring.c`
with `current_substitution`. With `inherit_errexit`, a tested `eval` or `source`
can suppress the effect of `-e` while an explicit `set +e` still changes the
caller. The regression uses a following `false` to check that change.
Reset the shell's QUIT handler in command substitutions. In an async shell,
`trap - QUIT` reinstates the Bash-mode handler so a later exec resets it.
POSIX mode uses the default. A pipeline stage drops coprocess endpoints
before applying its redirects, leaving the parent able to read the same pipe.

Take the brace option before expanding arguments, preserve declaration
quoting and distinguish unset scalars within `"$u$@"` from separate quotes.
An initial change dropped a bound empty scalar too. The existing
[quoted argument guarantee](compatibility/bash-source-review/gnu-cases.md)
requires one argument for a bound empty value. Check both cases with
the audit tests and `python3 tests/compat/source_review.py BASH TONARI --runs 0`.
Keep the accepted paste as one journal entry but expand `!$` against the
previous command within it. Render PS0 after insertion. Check
`test_audit117_terminal` with the editor enabled, including `[!!:1]` and
invalid job options. A removed working directory with a valid parent
(`mkdir d; cd d; rmdir ../d; cd ..`) succeeded in both Linux shells.
[Witnesses and retained differences](compatibility.md#audit-117-disposition)
· [Timings and Linux RSS controls](benchmarks.md#audit-117-follow-up).

PR #118 removed the musl warnings. #125 covered nounset, range padding,
compound redirects and exit 130. [#124](https://github.com/sanohiro/tonari-shell/issues/124)
still tracks interrupts before paste decoding and nested input ownership.

前回差し戻した引数超過時の終了値を再検証した。GNU の `no_args` は 2 を設定し、
どの読み取り処理に戻るかで結果が変わる。スクリプトとグループの段は 2、
組み込みを直接実行する段、コマンド置換、`-c` は 1。`eval` や `source` を
越えてその入力単位を打ち切る。置換中にさらに丸括弧を使っても元の入力種別を保つ。
スクリプトでは eval 内の置換は 2、置換内の eval は 1 と、先に入った読み取り処理が決める。\n数値の妥当性は引数の個数より先に調べる。

条件式内の代入と、現在のシェルで動く置換の本体を区別する。`inherit_errexit`
が有効なとき、条件として呼んだ `eval` や `source` が失敗による終了を抑えても、
本体の `set +e` は呼び出し側に残る。直後の `false` で検証する。
非同期シェルの `trap - QUIT` では Bash モードのハンドラを戻し、外部コマンドに
無視設定を残さない。POSIX モードでは既定動作に戻す。パイプの子では
リダイレクト前にコプロセスの記述子を閉じ、親側からは引き続き読めることを確認する。

引数展開前にブレース展開の設定を保存し、宣言の引用と `"$u$@"` の引用範囲を保つ。
当初は空文字を設定済みの場合も引数が消えた。既存の引用規則に従い、
未設定の場合だけ省略し、設定済みの空文字は 1 引数として残す。上記の
GNU ソース比較試験でも確認できる。
複数行の貼り付けは履歴に 1 件として残し、`!$` は直前のコマンドから展開する。
履歴へ登録後に PS0 を表示する。上記端末試験で履歴参照とジョブ制御を確認できる。
Linux で削除した作業ディレクトリから親に戻る操作は両シェルで成功した。
musl 警告は #118、未設定変数、数値範囲、複合リダイレクトと終了値 130 は #125 で対応した。
貼り付けの認識前の割り込みと入れ子の入力処理は #124 で継続する。

## 2026-12-20 · Issue 117 follow-ups / 展開と終了状態の修正

On Linux x86-64, the formatting width in `Range::append_value` could
panic before the brace expansion byte limit applied. Write the sign and
zeros separately. For indirect expansion, GNU subst.c distinguishes an
undeclared pointer from a declared variable without a value. Preserve
that distinction through default operators, transforms and child shells.
Handle compound redirect expansion and installation errors in the same
scope so ERR observes the current failure. In the interactive loop refresh
PIPESTATUS on parse errors. An initial fix checked only Flow::Unwind.
With an INT trap, the evaluator can consume the foreground signal and
resume with 130. Remember the interruption for this input, including
when the trap dispatcher receives it directly. Check a single job, a
pipeline and a subsequent ordinary exit 130 with
`test_pasted_exit_130_and_interrupt`.
These changes address accepted input. The [terminal paste issue](https://github.com/sanohiro/tonari-shell/issues/124)
remains open. See [witnesses](compatibility.md#issue-117) and
[measurements](benchmarks.md#audit-117).

Linux x86-64 で数値範囲の桁数が書式処理の上限を超えると、展開サイズの
許容範囲内でも異常終了した。符号とゼロを分けて出力する。間接参照では
未宣言と宣言済みで値がない状態を区別する。複合コマンドの転送先の展開と
適用の失敗を同じ経路にまとめ、ERR が今回の失敗を参照できるようにした。
対話時には構文エラーで PIPESTATUS も更新する。初版では Flow::Unwind
だけを見たため、INT トラップで評価を再開すると中断を見落とした。
前景処理またはトラップ処理で受けた中断を入力ごとに記録し、単独の
コマンドとパイプラインの中断、その次の通常終了 130 をテストした。端末が貼り付け開始を失う問題は #124 に残る。
[確認手順](compatibility.md#issue-117)・[実測](benchmarks.md#audit-117)。

## 2026-12-20 · Interrupted paste recheck / 貼り付け割り込みの再確認

[Issue #117](https://github.com/sanohiro/tonari-shell/issues/117), Pengwin
WSL2 x86-64, Tonari 0.2.9 release at `0b653e8` (same runtime as
`7d3d556`) and GNU Bash 5.2.37. In a fresh PTY per trial, start
`--noprofile --norc -i` with TERM=xterm-256color. At the prompt send
`ESC[200~draft`, Ctrl-C or Ctrl-\\, `printf '%s%s\n' LEFT RIGHT`, CR and
`ESC[201~` in one write. Expect no execution before explicit acceptance.
With Ctrl-\\ both shells printed the joined word in all five trials.
With Ctrl-C neither printed it in five trials, but a separate trace showed
Tonari trying to run the remaining arguments after canceling `printf`.
Check diagnostics as well as output when verifying a fix.

In Tonari, waiting for visible `draft` before sending the rest prevented
the joined output in all five trials per key. Ctrl-\\ could still leave
text in the editor. The existing split-marker test sends SIGINT after
display, so it cannot establish behavior before the opener is decoded.
The earlier workaround remains withdrawn. No macOS retest here.

Pengwin WSL2 x86-64、Tonari 0.2.9 の上記リリースビルドと GNU Bash
5.2.37 で、毎回新しい PTY を開き、上記の入力を一度に送った。明示的に
確定するまでは実行しないのが期待値。Ctrl-\\ では両者とも5回すべてで
連結した文字列を出力した。Ctrl-C では両者とも5回中出力なし。ただし
別の記録で Tonari は `printf` を取り消した後、残りの引数をコマンドとして
処理しようとした。修正確認では出力と診断の両方を調べる必要がある。

Tonari で `draft` の表示を待って残りを送ると両キーとも5回ずつ連結出力は
なかったが、Ctrl-\\ では編集行に文字列が残る場合がある。既存の
`test_canceling_paste_preserves_split_end_marker_and_next_command` は
表示後に SIGINT を送るので、開始記号の認識前は検証できない。以前の
回避策は取り下げたまま。今回は macOS では再検証していない。

## 2026-12-20 · Inline demos / README 内での再生

At `5d7c609`, GitHub rendered the three MP4 links as file anchors and
a reader reported downloads. Embed animated GIFs in disclosure panels
so readers can watch each demo in the README. Check the rendered HTML
for three GIF images inside `details` and expand each panel on GitHub.

`5d7c609` では GitHub が MP4 をファイルへのリンクとして表示し、クリックで
ダウンロードになったとの報告があった。README 内で各デモを見られるように
折りたたみ欄に動画の GIF 版を埋め込む。次のコマンドで HTML の `details` 内に
GIF が3本あることを確認し、GitHub 上で各欄を展開する。

```sh
gh api -H 'Accept: application/vnd.github.html+json' repos/sanohiro/tonari-shell/readme
```

## 2026-12-20 · README demo / README のデモ

On WSL2, `ls src/` in a 72-column PTY showed a dim suggestion. Tab
replaced it with a list and a second Tab selected the first entry.
The README pairs these two states. Replay with Starship 1.28.1 via
`eval "$(starship init bash)"`, then Ctrl-S and `session` to narrow
the list. Login prompt latency and a short command through exit cover
different work. Keep their [measurements](benchmarks.md#readme-preview)
separate when refreshing the clips.

WSL2 の72桁の PTY で `ls src/` と打つと薄い候補が出て、Tab で一覧に
切り替わり、もう一度 Tab で先頭を選択した。README では入力時と選択時を
上下に並べた。Starship 1.28.1 を `eval "$(starship init bash)"` で読み込み、
同じ操作の後に Ctrl-S、`session` で絞り込みも確認できる。ログイン時の
初回表示と短いコマンドの終了までは処理が違うので、動画を更新する際も
[計測結果](benchmarks.md#readme-preview)を区別する。

<a id="darwin-small-blocks"></a>
## 2026-12-20 · Small blocks on macOS / macOS の小さなメモリブロック

Sampling a host build of 9dfd503d on an Apple M1 with `sample <pid> 2 1`,
about a quarter of the samples in a loop of function calls with `local` were
in Darwin's `malloc` and `free`. `_tlv_get_addr` held about 5% in every script
loop. On macOS each thread-local read is a call. In `Heap::alloc`, LLVM had
moved the read of `TRANSIENT_SCOPE` above the size test, so every allocation
made that call.

Three changes, measured in the [benchmark record](benchmarks.md#darwin-small-blocks):

- The macOS allocator keeps up to 16 freed blocks for each 16-byte size up to
  512 bytes in one process-wide table behind a try-lock. The interpreter
  thread takes the lock uncontended. A thread that finds it held calls
  `malloc` or `free` directly, and so does a child forked while another
  thread held it. The classes match Darwin's own rounding, so a request
  reserves no more than before. The table holds at most 132 KiB.
- `Variables::insert` asked whether each new name came from the process
  environment by binary search over the inherited names. A 256-bit filter over
  length, first byte and last byte now rejects most names first. In the
  `local` loop the search had been 7% of samples.
- `read` from a short here-string probes for a free pipe and closes it at
  once. The probe now calls `pipe` directly. `std::io::pipe` on macOS adds one
  `ioctl` per end for close-on-exec.

Verify with `cargo test --locked` (163 unit and 4 allocator fork tests),
`REFERENCE_BASH=/opt/homebrew/bin/bash python3 tests/shell.py <binary> -q`
(968 tests) and the `tests/review_*.py` suites. All passed on the release
build. Linux builds were not run for this change. The allocator file is
macOS only and the other two changes use no platform API beyond `pipe`.

Still open, from the same profiles:

- Other thread-local reads (`DATA_STATUS` on every builtin and arithmetic
  command, the stack budget on every expanded word) are about 3% of script
  loops on macOS. Unit tests run sessions on several threads, so these cannot
  become process globals as they are.
- `plan::Program` does not compile `?:`, `&&`, `||`, `,` or unary operators.
  Such an expression runs the token parser on every evaluation. In a loop of
  `$((i*3+1))`, `$((a%7))` and `$((a>b?a:b))`, that parser took 19% of samples.
- `while read` from a regular file spends 83% of its time in one `read` and
  one `lseek` per line. A loop of `echo` to one redirected file spends 84% in
  one `write` per command. Deferring either needs a rule for every point where
  another process or descriptor can observe the file.

M1 上で 9dfd503d をプロファイルすると、`local` を含む関数呼び出しのループでは
約 4 分の 1 が Darwin の `malloc` と `free`、どのスクリプトでも約 5% が
`_tlv_get_addr` だった。macOS ではスレッドローカルの参照が毎回関数呼び出しに
なる。`Heap::alloc` では LLVM がサイズ判定より前に `TRANSIENT_SCOPE` を
読んでいたため、すべての確保でこの呼び出しが発生していた。

変更は 3 点で、実測は[計測記録](benchmarks.md#darwin-small-blocks)にある。

- macOS のアロケータは、512 バイトまでを 16 バイト刻みに分け、解放された
  ブロックを各 16 個までプロセス全体の表に保持する。表は試行ロックで守り、
  インタープリターのスレッドは競合なく取得する。ロック中に来た別スレッドと、
  別スレッドがロック中に fork された子は `malloc` と `free` を直接呼ぶ。
  刻みは Darwin の切り上げと同じなので、確保量は増えない。保持は最大 132 KiB。
- `Variables::insert` は、新しい名前が環境変数由来かを継承名の二分探索で
  調べていた。長さ・先頭・末尾のバイトによる 256 ビットのフィルタで先に除外
  する。`local` のループではこの探索が 7% を占めていた。
- 短い here-string を読む `read` は、空きパイプを確かめてすぐ閉じる。この確認
  で `pipe` を直接呼ぶ。macOS の `std::io::pipe` は両端に `ioctl` を 1 回ずつ
  追加する。

上記のテストはリリースビルドですべて通過した。Linux のビルドは今回実行して
いない。アロケータのファイルは macOS 専用で、残りの 2 点は `pipe` 以外に
OS 固有の API を使わない。

同じプロファイルで見つかり、未着手のもの。

- ほかのスレッドローカル参照（組み込みコマンドと算術コマンドごとの
  `DATA_STATUS`、単語の展開ごとのスタック残量）は macOS のスクリプトで約 3%。
  単体テストが複数スレッドでセッションを動かすため、そのままプロセス全体の
  変数にはできない。
- `plan::Program` は `?:`、`&&`、`||`、`,`、単項演算子をコンパイルしない。
  これらを含む式は評価のたびにトークンを解析する。`$((i*3+1))`、`$((a%7))`、
  `$((a>b?a:b))` のループでは、この解析が 19% を占めた。
- 通常ファイルからの `while read` は時間の 83% が 1 行ごとの `read` と
  `lseek`、1 つのファイルに向けた `echo` のループは 84% がコマンドごとの
  `write` である。まとめて行うには、ほかのプロセスや記述子からファイルが
  見えるすべての箇所で同期する規則が要る。

## 2026-12-19 · Homebrew Bash path checks / Homebrew 版 Bash のパス判定

On macOS arm64, a shared `~/.bashrc` skipped its Pay Respects setup in Tonari 0.2.9, because `[[ $BASH -ef /opt/homebrew/bin/bash ]]` tests file identity. With the version check in the [README](../README.md#macos-with-homebrew), Homebrew Bash 5.3.20 and Tonari run the block and macOS Bash 3.2.57 skips it.

macOS arm64 の Tonari 0.2.9 で、共用の `~/.bashrc` にある Pay Respects の設定が省かれた。`[[ $BASH -ef /opt/homebrew/bin/bash ]]` は同じファイルかを調べるためである。[README の版判定](../README.ja.md#macos-で-homebrew-を使っている場合)に替えると、Homebrew 版 Bash 5.3.20 と Tonari は中のコマンドを実行し、標準の Bash 3.2.57 は省く。

## 2026-12-19 · Raised size limits / 配布サイズ上限の引き上げ

The owner raised the size limits on 2026-12-19, because speed has priority over size. The Linux x86-64 executable of [PR #116](https://github.com/sanohiro/tonari-shell/actions/runs/50417410903) was 2,983,480 B, 16,520 B under the 3,000,000 B hard limit, and the macOS arm64 release was 2,199,424 B. Both were above their guidelines, so every PR carried the size advisory.

| Native release (bytes) | Hard limit | Guideline | Next target |
|---|---:|---:|---:|
| macOS arm64 | 2,500,000 → 3,000,000 | 2,000,000 → 2,500,000 | 1,900,000 → 2,200,000 |
| Linux x86-64 | 3,000,000 → 4,000,000 | 2,700,000 → 3,300,000 | 2,500,000 → 3,000,000 |
| Linux arm64 | 3,000,000 → 4,000,000 | — | — |

The file keeps growing: Linux x86-64 was 2,823,768 B in v0.2.4, so it gained 159,712 B in five releases. Removing repeated source would not offset that. In a host `cargo build --release` based on 3749f069, with symbols, 0.7% of code lines sat in a repeated run of six or more lines, and Tonari's own generic functions compiled for more than one type held about 26 kB beyond their largest copy. Most bytes are large functions that inline their callees for speed, such as `editor::line` at 85 kB. The PR size report still shows each change, and the advisory returns when a file passes its new guideline.

速度をサイズより優先するため、2026-12-19 に所有者の判断で上限を引き上げた。[PR #116](https://github.com/sanohiro/tonari-shell/actions/runs/50417410903) の Linux x86-64 は 2,983,480 B で、絶対上限 3,000,000 B まで 16,520 B だった。macOS arm64 のリリースは 2,199,424 B だった。どちらも維持目安を超えていて、すべての PR にサイズの注意が出ていた。新旧の値は上の表のとおり。

ファイルは増え続けている。Linux x86-64 は v0.2.4 で 2,823,768 B だったので、5 回のリリースで 159,712 B 増えた。ソースの重複を除いてもこの増加は埋まらない。3749f069 を基にシンボル付きで `cargo build --release` した版では、6 行以上の同じ並びに含まれるコード行は 0.7% で、複数の型でコンパイルされた Tonari 自身の汎用関数が最大の複製を超えて占めるのは約 26 kB だった。大半は、速度のために呼び出し先を展開した大きな関数で、`editor::line` は 85 kB ある。PR のサイズ報告は引き続き変更ごとの増減を示し、新しい目安を超えると注意が再び出る。
## 2026-12-19 · Shorter PR checks and warning-free CI / PR の検証時間と CI の警告

In [PR #116's last run](https://github.com/sanohiro/tonari-shell/actions/runs/50417410903) the checks took about 13 minutes before a result: `build` spent 343 s on two PGO release builds, one after the other, and the slowest `compare` shard took 7 min. Of its 344 s in Bash, 264 s went to `sigstop3-p.tst`, whose 32 cases each waited out the 8 s timeout; job control does not work for Bash on the hosted runner. The published inventory records no Bash pass for `sigstop3-p.tst`, `kill4-p.tst` or `testtty-p.tst`, so they cannot require a Tonari pass. `--skip-bash-without-passes` leaves Bash out of those fixtures in PR CI; full measurements still run every shell. The target branch and the proposed merge now build at the same time on one runner. Separate jobs would be faster still, but each build trains its own PGO profile, and sizes from different hosts are not comparable. The inventory's `|`-joined verdicts count as a Bash pass when any trial passed.

The same runs printed warnings that did not come from a change under review: Node 20 deprecation for `upload-artifact`, `download-artifact` and `deploy-pages` (now v7.0.2, v8.0.2 and v5.0.1, with `upload-pages-artifact` v5.0.1), `libc::time_t` deprecation on musl (the fields are `i64`, which `time_t` is on every shipped target), `rpmsign` asking for a terminal (`GPG_TTY` is set to empty for batch signing), and 36 compiler warnings from GNU Bash's own sources when building the reference (now kept in `build.log` and printed only when the build fails). `dpkg-scanpackages` warned that the package was missing from an empty override file (the file is no longer passed; the index is identical), and a unit test wrote the shell's own here-document warning to stderr (it now holds and asserts it). An aarch64 Linux Clippy warning about casting `c_char` to `u8` is fixed with a pointer cast, since `c_char` is signed on the other targets. The size advisory stays: it reports every PR while the executable is above the guideline.

[PR #116 の最後の実行](https://github.com/sanohiro/tonari-shell/actions/runs/50417410903)では、結果が出るまで約 13 分かかった。`build` は 2 つの PGO リリースビルドを順に行って 343 秒、最も遅い `compare` の分割は 7 分だった。そのうち Bash の 344 秒のうち 264 秒は `sigstop3-p.tst` で、32 件がそれぞれ 8 秒のタイムアウトを待っていた。ホスト型ランナーでは Bash のジョブ制御が動かない。公開済みの一覧では `sigstop3-p.tst`、`kill4-p.tst`、`testtty-p.tst` に Bash の合格がなく、Tonari の合格を求める根拠にならない。PR の CI では `--skip-bash-without-passes` でこれらの Bash 実行を省く。資料用の測定は従来どおりすべてのシェルを実行する。マージ先と変更後のビルドは、同じランナー上で同時に実行する。別ジョブに分ければさらに速いが、ビルドごとに PGO の学習を行うため、別のマシンで作ったサイズは比較できない。一覧で `|` でつながれた判定は、1 回でも合格があれば Bash の合格として数える。

同じ実行では、レビュー対象の変更と関係のない警告も出ていた。`upload-artifact`・`download-artifact`・`deploy-pages` の Node 20 非推奨（v7.0.2・v8.0.2・v5.0.1 と `upload-pages-artifact` v5.0.1 に更新）、musl での `libc::time_t` 非推奨（出荷する全ターゲットで `time_t` と同じ `i64` に変更）、`rpmsign` が端末を探す警告（バッチ署名では `GPG_TTY` を空にする）、参照用 GNU Bash のソースが出すコンパイラ警告 36 件（`build.log` に残し、失敗時だけ表示）である。`dpkg-scanpackages` は、空の override ファイルにパッケージがないと警告していた（ファイルを渡すのをやめた。索引の内容は同じ）。単体テストの 1 つは、シェル自身のヒアドキュメントの警告を標準エラーに書いていた（テスト内で受け止めて検証する）。aarch64 Linux の Clippy が出した `c_char` から `u8` へのキャストの警告は、他のターゲットでは `c_char` が符号付きなので、ポインタのキャストで直した。サイズの注意は残す。実行ファイルが目安を超えている間は PR ごとに報告する仕組みである。

## 2026-12-19 · History fixture lifetime / 履歴テストの書き込み完了

[macOS arm64 CI](https://github.com/sanohiro/tonari-shell/actions/runs/50323766821)
saw four rows instead of two in the startup snapshot test. On Linux x86-64
v0.2.9, append `while [[ ! -e gate ]]; do :; done` after the first PTY's
`echo DON''E` (separated by a semicolon). Reset the journal after seeing
`DONE`, then create `gate`. The first shell appends its command into the
next fixture, so the last entry no longer suppresses a repeated `echo hi`.
Wait for the next prompt with `read_edit_prompt` before resetting the journal.
Verify with `python3 tests/shell.py ./tonari -k test_startup_history_duplicate -k test_startup_event_numbers_beyond_retained_window`.

macOS arm64 の起動時履歴テストで、期待した2行が4行になった。Linux x86-64
の v0.2.9 でも、前の端末の `echo DON''E` に
`; while [[ ! -e gate ]]; do :; done` を続け、`DONE` を見て履歴を初期化してから
`gate` を作ると再現する。前のコマンドが次のケースの履歴末尾に追記され、
`echo hi` が連続した重複として扱われなくなる。初期化前に `read_edit_prompt`
で次のプロンプトまで待つ。上記のコマンドで起動時の重複と番号を検証する。

## 2026-12-18 · Release environment / 配布時の環境変数

The v0.2.8 tag did not publish. The amd64 job exported
`TARGET=x86_64-unknown-linux-musl` and Pnut 1193e7e rejected it at
Makefile line 62 before building the sh backend. The earlier PR smoke
run lacked that variable. Remove it only from make's environment so
Pnut can detect the host. Run
`TARGET=x86_64-unknown-linux-musl python3 tools/bench_pnut.py smoke "$binary" /bin/bash`
on Linux x64 and use the same environment for the full pre-publication
check. The macOS integration job timed out once after building Bash
and passed unchanged on retry. The cause is unconfirmed. Print each
test name so a subsequent stall can be located.

v0.2.8 はタグ作成後の amd64 検査で止まり、未公開。Rust 用の TARGET を
Pnut が自分のターゲット指定と解釈し、sh 版の生成前に拒否した。make の
子プロセス環境からだけ除き、PR でも配布時の値を渡して上記の試験を行う。
macOS の統合試験は Bash のビルド後に一度時間切れになり、同じ版の再試行で
通過した。原因未確認。再発時に停止箇所が分かるよう試験名を出力する。

## 2026-12-18 · Linux arm64 distribution / Linux arm64 配布

The generic arm64 musl release exceeded the packaging limit on PR #113.
Use the LLVM machine outliner at final link-time optimization to share
repeated instruction sequences. Keep opt-level 2, the generic CPU and
the byte limit. Run `tools/build-release.sh` on Linux arm64 and
`python3 tools/ci/release-size.py check Linux "$binary"`.
[Measurements](benchmarks.md#linux-arm-outlining)

Linux arm64 の静的 musl 版が配布上限を超えたため、最終 LTO の際に LLVM で
重複する命令列を共通化した。最適化レベル2、汎用 CPU、配布上限は維持する。
上記コマンドで検証する。

## 2026-12-18 · Release review / リリース前の確認

On Linux x86-64, delaying journal import until a key needs older rows
requires rebasing the selected row before an edit clears a prefix search.
History expansion can import rows too. With saved `echo saved` and local
`echo local`, Up then Alt+. then Enter prints `localsaved`. Ctrl+P, a
space, `!!`, Esc ^, Ctrl+P and Enter prints `saved`. Check
`test_recall_import_keeps_row_for_argument_and_expansion`.

With `trap '' CHLD`, the fork fallback must use the same private lookup
as spawn. Put a self-referential directory symlink before /bin in PATH.
Both `$(cat)` and `$(echo hi | cat)` must find the later executable
without populating the parent hash. Run
`test_capture_ignored_sigchld_uses_valid_path_entry`.

Linux x64 で保存履歴の読み込みを遅らせる際、前方一致検索が編集で解除される
前に履歴位置を補正する。履歴展開も読み込みの契機になる。上記のキー操作で
順に `localsaved`、`saved` を確認する。SIGCHLD を無視した場合も fork の前に
同じ PATH 探索を通し、先頭の循環リンクの後にある cat を使う。親のコマンド
ハッシュを変更しないことも上記テストで確認する。

<a id="x64-audit"></a>
## 2026-12-18 · Cost of matching and process identity / パターン照合と親プロセス

[Case inventory, syscall counts and native timings](benchmarks.md#x64-audit)

* On x86-64 Linux, a fixed ASCII pattern with question marks around a
  literal could compare the same long prefix at each offset. Search for
  that literal with a reusable finder, leaving room for both edges and
  advancing by the entire match. A failed first-byte comparison can also
  reject a dynamic case arm before scanning the pattern for metacharacters
  when the initial byte is alphanumeric and matching is case sensitive.
* In `[[ $v == +([0-9])? ]]`, reserve a single character for the suffix
  before consuming the digit run. The old general matcher tracked reachable
  boundaries throughout the string. This shortcut also handles a leading
  question mark. Keep the pathname rules separate. Run
  `test_pattern_edges_and_repeated_path` and the linked scaling checks.
* The previous short-pipeline shortcut let an external reader observe
  the outer shell as its parent. A command-not-found function could also
  inherit the wrong errexit state. Use the substitution environment in
  both cases. Check `test_capture_pipeline_parent_and_missing_hook` and
  `test_redirected_capture_parent_identity`. The extra process affects
  `cutpipe` even when the input fits in a pipe. In `hash::search_in`, use
  the original PATH index when skipping duplicate spellings so relative
  command rechecks still inspect earlier directories.

Linux x64 で前後に `?` のある固定幅の置換を調べた。長い共通部分を各位置で
比較すると、終端付近だけ違う入力で時間が二次的に増える。リテラルを検索して
両端の長さを確認し、一致した全幅だけ進める。変数をパターンとする case は
大文字小文字を区別し、先頭が ASCII 英数字なら、そこで不一致を判定できる。
数字の反復に続く `?` は末尾の1文字を先に確保すると、到達位置の集合を作らずに
済む。先頭側も同様。パス名の照合には適用しない。

短いパイプでも外部コマンドは親 PID を観測できる。未検出コマンドの関数も
置換先の errexit 設定を観測する。どちらも置換シェルの環境を守るよう修正した。
このため前回の cutpipe の所要時間は現行の見積もりには使えない。コマンド探索で
同じ表記の PATH を飛ばす間も、相対パスの再確認用に元の添字を保持する。
上記の回帰試験とリンク先の比較で検証する。

### 2026-12-18 · Virtual subshell / 仮想サブシェル

[Debian ksh93u+m 1.0.10](https://deb.debian.org/debian/pool/main/k/ksh93u+m/ksh93u+m_1.0.10.orig.tar.gz)
calls `sh_subshell` from `src/cmd/ksh93/sh/macro.c`. In `sh/subshell.c`,
`sh_subfork` materializes a virtual subshell when needed. Check
`strace -f -qq -e trace=process` on the [cut loop](benchmarks.md#x64-audit)
with PATH=/usr/bin:/bin on the same WSL2 host. All three shells executed
/usr/bin/cut 30 times. ksh93 used 30 clone3 calls, Tonari 30 forks plus
30 clones and Bash 60 clones. Both ksh93 and Tonari used CLONE_VM and
CLONE_VFORK to launch cut. Compare the external command's PPID with
the exported outer $$ to see why removing the extra fork changes behavior.

ksh93 はコマンド置換のスコープを内部で管理し、必要なときだけプロセスを
作る。上記の条件で3シェルとも外部の cut を30回実行した。Tonari も
ksh93 も cut 起動には同じ2フラグを使う。差は Tonari が別途作る置換用
プロセス30個で、外側の $$ と外部コマンドの親 PID の比較で観測できる。

### 2026-12-18 · Separate read observation / read の別件

A deliberate boundary probe on Pengwin Linux x64 reproduced on
`/tmp/tonari-x64.b6tHdj9J/base` (eb600e1) and
`/tmp/tonari-x64.b6tHdj9J/audit/revised` (Tonari 0.2.7).
`printf '%s\n' "${BASH_VERSION-}"` printed `5.2.0(1)-tonari`.
Feed bytes `78 5c 00 41 0a 59 0a` to
`IFS= read -n 3 x; echo "$?<$x>"; IFS= read -r y; echo "$?<$y>"`.
The Bash 5.2.37 reference prints `0<x>` then `0<>`. Both Tonari
versions print `0<xA>` then `0<Y>`. Tonari retains the printable
suffix. The cause is unconfirmed. None of the timed records has an
escaped NUL or uses this character limit.

上記の環境でエスケープした NUL と文字数指定を組み合わせると、参照した
Bash の `x`、空文字に対して Tonari は `xA`、`Y` を返し、表示可能な
後続文字が残る。変更前後で再現し原因未確認。今回の計測入力には含まれない。

<a id="x64-input"></a>
## 2026-12-18 · Repeated work on Linux x86-64 / x64 での反復処理

[Native comparison and reproduction](benchmarks.md#x64-dec18)

* With static musl, comparing unchanged arguments in 32-byte blocks
  reduced the cost of `reuse/tail8192`. Keep the length, last byte,
  complete contents and current IFS checks. Verify with
  `test_loop_long_argument_rechecks_field_splitting`.
* In `session::read`, escaped bytes in regular files can be handled
  inside a block when no deadline or signal watch needs control.
  When the last character is data, the final named field can take the
  remaining text after the earlier fields are known. Arrays and trailing
  separators need the full scan. Check
  `test_read_escape_crosses_block_and_keeps_remainder`.
* For `git ls-files | while IFS= read -r f; do case "$f" in *.rs) echo
  "${f##*/}";; esac; done`, `strace -f -e trace=read` counted 21,444
  stdin reads before and 99 in the first optimized build. The first
  iterations precede loop caching. The child can then keep unread bytes
  only when the new pipe feeds that loop alone and its commands cannot
  read or pass on stdin. A group, trap, dynamic arm, function or other
  consumer must retain the original descriptor position. Check
  `test_pipeline_private_read_and_shared_consumers`.
* Two Up keys can reach commands in the active session without loading
  the saved journal. Preserve the distance from the end when prepending
  older commands. Check `test_recall_across_session_boundary_preserves_draft`.
* Deduplicate PATH spellings only within a single-answer lookup for one
  operand. A later command can create an earlier match and `type -ap` must
  still display repeated paths. See
  `test_lookup_repeated_path_entries_and_new_executable`.
* `strace -f -e trace=process` on `v=$(cut -c3-5 <<< string); echo "$v"`
  showed Tonari forking a substitution shell which spawned cut. ksh93
  launched cut directly. Both printed `rin`. Removing the intermediate
  process would change the observable PPID in
  `test_redirected_capture_parent_identity`. Preserve Bash's parentage.

静的 musl では長い引数の比較を 32 バイトずつ進めると再利用の負担が減った。
長さ・末尾・全内容・現在の IFS は引き続き照合する。通常ファイルの read は
期限やシグナル監視がないときブロック内でエスケープを処理し、末尾がデータなら
最後の変数に渡す残りを再分割しない。配列や末尾の区切りは最後まで調べる。
上の Git 一覧では標準入力の read が 21,444 回から 99 回に減った。
専用パイプを読むループで、ほかに入力を使う処理がないと確認できる場合だけ
先読みする。グループや関数、トラップ等には元の読み取り位置を残す。

↑ で自セッション内を移動する間は保存履歴の読み込みを遅らせ、過去の行を
取り込むとき末尾からの距離を保つ。PATH の重複は 1 件検索の 1 引数内だけ
省き、次の検索では新しいファイルを検出する。全件表示では重複を維持する。
上記の cut は両者とも `rin` を出力。Tonari は Bash と同じ親 PID の関係を
守るため、ksh93 が省く置換シェルを残す。各項目は上記のテストで検証できる。

The final release passed 185 selected integration checks. Two Darwin
checks were skipped (shared /dev/fd offset and executable ACLs).
A Bash PTY timeout in the first history numbering run cleared on repeat.
Reset the newly created file between shells in the PATH witness.
The 162 Rust unit tests passed.

最終版の関連統合試験は 185 件成功。Darwin 専用の /dev/fd と ACL の
2 件は対象外。履歴番号試験で初回に Bash 側の端末がタイムアウトしたが
再実行では成功した。PATH 試験ではシェルごとに生成ファイルをリセットした。
Rust の単体試験は 162 件成功。

## 2026-12-18 · Linux x86-64 PTY configuration / x64 の端末設定

On Pengwin WSL2, `tests/shell.py` launched
`target/x86_64-unknown-linux-musl/release/tonari` (0.2.7, eb600e1 and
the local candidate, `BASH_VERSION=5.2.0(1)-tonari`). In
`test_history_cold_prefix_stays_with_recalled_file`, Up recalled
`echo 2499`. Ctrl-U then typing the test command ending in `echo DON''E`
produced `DONEecho 2499` instead of `DONE`. All three file changes
reproduced it on both builds. The host's `/etc/inputrc` explicitly binds
Up to history-search-backward, anchoring the cursor at column zero.
Ctrl-U has no prefix to erase there. The same file binds Space to
magic-space. Setting `self.env["INPUTRC"] = "/dev/null"` in the fixture
restored the expected result in all six affected tests, including the
fragment picker, multiline arrows and inline completion. This isolates
the host configuration as a factor. The individual bindings behind the
other five failures remain unconfirmed. The timing driver already
isolates INPUTRC. [Native measurements](benchmarks.md#x64-dec18)

Pengwin の WSL2 で上記の Tonari 0.2.7 を実行。保存履歴の試験で ↑ により
`echo 2499` を呼び出し、Ctrl-U のあと末尾が `echo DON''E` のコマンドを
入力すると、期待した `DONE` に `echo 2499` が続いた。変更前後ともファイルの
変更方法 3 通りすべてで再現。システムの inputrc が ↑ を明示的な前方一致検索に
割り当てるためカーソルが行頭に残り、Ctrl-U が消す範囲がない。空白にも
magic-space の設定がある。テスト環境で INPUTRC を /dev/null にすると
6 件すべて成功。ほかの 5 件は個々のキー設定との因果は未確認。端末ベンチでは
元からシステム設定を読み込まない。[実測](benchmarks.md#x64-dec18)

## 2026-12-18 · Wait for the next editor prompt / 次のプロンプトを待つ

[Linux CI](https://github.com/sanohiro/tonari-shell/actions/runs/50287996039/job/155113820700)
ran `bin/tonari` at 8789188d. After Ctrl-C in histverify the test sent
`echo cancel-''verified` and observed `cho: command not found` on both attempts.
On macOS arm64 the same PTY driver could mistake terminal echo for command
output and match the old prompt before the cancel frame's ^C. The Linux
trace also shows ^C after the test had advanced. The precise point of byte
loss is unconfirmed. Wait for the verified line and the prompt following
its cancellation. Check with `python3 tests/shell.py "$TONARI" -k cancel_histverify`.
Ten runs per PTY read limit (1, 2, 5, 13, 4096 bytes) passed on both
224b4fe7 and 8789188d. No editor code changed.

上記 Linux CI で履歴展開の確認を Ctrl-C で取り消した直後、echo が再実行でも
cho になった。macOS で試験が端末エコーを実行結果と誤認し、^C より前の
プロンプトにも反応することを確認した。先頭文字が失われる正確な場所は
未確認。確認対象の行と取り消し後のプロンプトを順に待つ。上記の試験で
読み取り幅を5通りに変え、両版で各50回成功した。エディタ本体の変更はない。

## 2026-12-18 · Command boundaries and lookup / コマンドの境界と検索順

Reproduced on macOS arm64 with
`/tmp/tonari027.2WyOQCTA/next/num/m/light/lines` (17e8bacc).
Run `python3 tests/shell.py "$TONARI" -k split_esac -k current_capture_posix`
with Bash 5.3.20 as reference.

- After `case x in`, `*) read v; echo "$v";;`, and backslash-continued
  `esac` split after `es`, the next lines were `: data` and `echo after`.
  Tonari printed only `echo after` even on 224b4fe7. Bash printed `: data`
  then `after`. When a synthetic case fragment parses without an appended
  terminator, recheck the command before reading ahead.
- Define a literal-output function named `eval`, then enable POSIX mode.
  In `x=${ eval "a=set"; }`, the shortcut returned the function output
  and left a unset. Bash set a and returned empty output. Leave special
  builtins and slash-containing names to normal POSIX lookup.

上記の macOS 実機で再現。行継続で es と ac に分かれると、変更前から
read が `: data` を飛ばし、次の `echo after` を読んでいた。仮の終端を
足さずに case が成立したら、次の行を読む前にコマンド全体を再確認する。
また POSIX モードの現在シェルでの置換で eval 関数が優先され、代入が
消える回帰があった。特殊組み込みとスラッシュを含む名前は通常の検索に
任せる。上記の試験で Bash と出力および代入結果を照合できる。

## 2026-12-18 · Reuse line numbers under -n / 構文検査の行番号を再利用

The syntax reader already indexes the physical newlines in each input window.
A nested substitution could trigger a second index over the same bytes.
Lend the reader's vector to the lexer during each refill and restore both
indexes before propagating errors. Run `cargo test syntax_refills_restore`
and the [native comparisons](benchmarks.md#shared-newlines).

構文検査では読み込み時に改行位置を記録している。コマンド置換があると同じ
一覧をもう一つ作っていたため、字句解析の間だけ既存の一覧を貸し、エラーを
返す前に元に戻す。`cargo test syntax_refills_restore` と
[実機比較](benchmarks.md#shared-newlines)で確認する。

## 2026-12-18 · Directory queries inside a child / 子シェルのディレクトリ照会

The last three large ksh93 leads shared a directory change followed by a
query. An ordinary `chdir` in the parent affects every thread. Instead, for
a literal child directory on regular storage, open the logical destination
once and perform a direct entry test relative to that descriptor. A successful
lookup already required directory search permission. For captured `pwd`,
check search permission explicitly. A failed open, lookup or permission
check returns to normal execution, as do CDPATH, special PWD bindings,
physical mode, overridden commands and directory symlinks. This keeps
the real cwd and the parent's logical cache untouched. Run
`tests/shell.py -k isolated_directory_queries` and the
[repeated measurements](benchmarks.md#directory-query).

ksh93 に大きく負けていた 3 件はいずれも、子シェルで cd の直後に照会していた。
親で chdir すると別スレッドにも影響する。単純な子ディレクトリを一度開いて
記述子を基準にファイルを調べ、pwd の出力を取る場合は検索権限を別途確認する。
失敗時、CDPATH、特殊な PWD 代入、物理モード、コマンドの上書き、移動先が
シンボリックリンクの場合は通常実行に戻す。親の作業ディレクトリと論理パスの
キャッシュを変えない。`tests/shell.py -k isolated_directory_queries` と
[反復計測](benchmarks.md#directory-query)で確認する。

## 2026-12-18 · Bounded syntax reads / 構文検査のメモリ

- Whole-script validation kept all the words and token spans live at once.
  On the M1, the 1.76 MB Coreutils configure script reached 21 MB of peak
  footprint. A file split alone retried incomplete compounds. A single
  function in ltmain.sh covers 129,790 bytes. Refill tokens at lexical
  newlines, including inside compounds. Retain the pending and/or chain and
  a nonempty body witness. Only a complete top-level newline commits a
  partial file read. Replay warnings and errors with the ordinary reader.
  Check `tests/shell.py -k syntax_reader_refills` and the
  [peak measurements](benchmarks.md#syntax-footprint).
- Coreutils の 1.76 MB の configure では、全単語とトークン位置を一度に保持し、
  M1 のピークは 21 MB に達した。ファイルの単純分割では複合コマンドを再解析し、
  ltmain.sh には約 130 KB の関数もある。複合コマンドの途中でも字句上の改行で
  トークンを補充し、未完の論理式と本体が空でないことを示す文を残す。ファイルの
  途中では最上位のコマンドが完結した改行までを確定し、警告・エラーは通常の
  読み込みで出す。`tests/shell.py -k syntax_reader_refills` と
  [ピークの実測](benchmarks.md#syntax-footprint)で確認する。

## 2026-12-18 · Integer helpers and syntax checks / 整数関数と構文検査

- [ksh93's subshell implementation](https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/subshell.c)
  saves state in `sh_subshell` and can fork later in `sh_subfork`. Recursive
  integer helpers showed why that matters. Each nested capture in Tonari
  could create another process just to return a number. Use private integer
  slots and the existing arithmetic evaluator for one decimal argument,
  local integers and a final numeric echo or printf. The speculative path
  cannot write to the session. Discard it on an unsupported operation,
  an observable frame, or a depth or work limit. Verify with
  `tests/shell.py -k integer_output` and the recursive sum control.
- Under `-n`, locating command boundaries repeatedly cost more than validating
  the whole script on large generated inputs. Reuse `validate_tail` on bounded
  regular UTF-8 files. Keep short dense lines on the incremental reader to
  limit token storage. Replay errors through that reader for diagnostics.
  Check `tests/shell.py -k syntax_check_requires` and the
  [native time and footprint comparison](benchmarks.md#integer-checks).

- ksh93 は `sh_subshell` で状態を保存し、必要になった時点で `sh_subfork`
  を呼ぶ。Tonari では整数を返すだけの関数でも、再帰するコマンド置換のたびに
  プロセスを作っていた。十進引数1個、ローカル整数、数値出力で完結する場合は
  独立した変数領域と既存の算術評価器で計算する。親には書き込まず、未対応の
  処理や呼び出しを観測できる設定、深さ・作業量の上限では通常実行に戻す。
  `tests/shell.py -k integer_output` と再帰和で確認する。
- 大きな生成スクリプトの `-n` ではコマンドの区切りを何度も探すコストが大きい。
  サイズを制限した通常の UTF-8 ファイルでは `validate_tail` でまとめて検査する。
  短い行が密集する場合はトークンの保持量を抑えるため従来の読み方を使い、
  エラー時も通常の読み方で診断を出す。`tests/shell.py -k syntax_check_requires`
  と[実機での時間・メモリ比較](benchmarks.md#integer-checks)で確認する。

## 2026-12-18 · shbench and Oils / shbench と Oils

- In `${ f; }`, a function that only prints literal text still paid for a
  temporary file and stdout restoration on every call. Reuse the builtin
  output buffer for a plain literal call to a single unredirected builtin
  (`echo` or simple string `printf`). Resolve both names on each call, keep
  the caller's last argument in `$_` and retain the frame for observers,
  dynamic operands or state changes. Check `tests/shell.py -k current_output_function`.
- The Oils Coreutils script embeds C conditionals. Counting their `if` tokens
  as shell nesting made `compound_boundary` speculate far beyond the command.
  On macOS arm64 the original 1.76 MB file triggered 12.88 MB of probes larger
  than 5 KB. Try nearby lines first and suppress opener hints inside simple
  here-documents. The ordinary parser still verifies the close. Run
  `cargo test embedded_conditionals` and the [workload comparison](benchmarks.md#external-iterations).
- A large shell conditional can also exceed the reader window. In util-linux
  2.40, validation at line 1 of a temporary body fragment revisited 33.6 MB
  across 1,796 parses of at least 2 KB. A wider read window moved the
  boundary and made it worse. Retain one inner fragment after 4 KiB instead.
  Always reparse the original unit before execution. Run
  `tests/shell.py -k nested_fragment` to check the closing line, subsequent
  input, syntax errors and `-n`.
- Fixed-width replacement can reuse the two lengths considered by trimming.
  The C locale may match three question marks against the bytes of one
  character. Check both lengths at UTF-8 boundaries. A missing required
  literal rules out the whole match. See `tests/shell.py -k fixed_width`.

- `${ f; }` で固定文字列を出力するだけの関数でも、毎回一時ファイルを作って
  標準出力を復元していた。引数がリテラルで、関数内の処理がリダイレクトのない
  `echo` または単純な文字列の `printf` だけなら、組み込みの出力バッファを使う。
  関数と組み込みは毎回解決し、`$_` は呼び出し側の最後の引数を保つ。
  トラップや動的な展開、状態変更がある場合は通常実行する。
- Oils の Coreutils ではヒアドキュメント内の C の `if` で入れ子の予測が外れた。
  短い範囲から探し、単純なヒアドキュメントでは開始語の推測を抑える。
  終端は従来どおりパーサーで確認する。
- util-linux 2.40 では読み取り範囲をまたぐ条件文の内側を繰り返し解析していた。
  バッファの拡大は逆効果だったため、4 KiB 以上の本体では未完の断片をもう一段
  だけ保持する。実行前には元の入力全体を解析する。
- 固定幅の置換でもトリムと同じく文字数とバイト数の両方を試す。C ロケールでは
  `???` が 3 バイトの 1 文字に一致し得る。切れ目は UTF-8 境界に限定し、
  必須のリテラルがなければ全体を省く。再現手順は上記と[計測記録](benchmarks.md#external-iterations)を参照。

## 2026-12-18 · Indirect IFS in command substitution / コマンド置換中の IFS 参照

On macOS arm64, `/tmp/tonari027.2WyOQCTA/merge111/tonari` (998bb661,
`5.2.0(1)-tonari`) reproduces the following difference from Bash 5.3.20.
The parent should print `17772:abc` but prints `26794:abc`. The unquoted expansion reads
IFS while running in the parent. Use a child for a nameref IFS.

macOS arm64 の上記実行ファイルで再現。親シェルでは Bash 5.3.20 と同じ
`17772:abc` を期待したが、実際は `26794:abc`。親で引用なしの展開が IFS を
読むため、IFS が名前参照なら子で実行する。

```sh
declare -n IFS=RANDOM; x=abc; RANDOM=42; v=$(true && echo $x); echo "$RANDOM:$v"
```

Run `tests/shell.py` with `-k capture_keeps_indirect_ifs`. Check the parent's
next draw against a freshly seeded control. Bash 5.3.20 varied the child’s
split fields across runs, so the witness checks isolation only.

`tests/shell.py` の `-k capture_keeps_indirect_ifs` で、親の次の乱数を同じ
種から得た値と比較する。Bash 5.3.20 では子の分割結果に揺れがあったため、
親の状態が保たれることを検証する。

<a id="pnut-upstream"></a>
## 2026-12-18 · Pnut upstream checks / Pnut 公式試験

On macOS arm64, `/tmp/tonari027.2WyOQCTA/pn/step` (a737b60a,
`5.2.0(1)-tonari`) reproduces `LC_ALL=C; v=💣; echo "${v#?}"` retaining
the whole value instead of consuming one scalar. Pnut's generated
`read-unicode.sh` repeats the same nonempty buffer and times out.
`read-all-chars.c` also differs from its binary golden file. Causes
unconfirmed at discovery.

macOS arm64 の上記実行ファイルで再現。先頭の 1 文字が消えず、Pnut の
Unicode 読み込みが同じ文字列を処理し続けて時間切れになる。全バイト入力の
出力にも差があった。発見時点ではいずれも原因未確認。

**Confirmed on 2026-12-18.** The native C-locale matcher can consume a
single byte, but `trim_boundary` only offers complete UTF-8 slices.
Handle a lone `?` directly at either edge. GNU Bash's `subst.c` uses
`remove_upattern` for the byte path. Exercise both short and long forms
with `test_question_mark_trim_advances_one_character`. Pnut now terminates.
Its byte loop still assumes that removing one unit consumes the same unit
returned by `printf %d` for a quoted character. Tonari's
`src/session/printf.rs` returns the first byte in C. Separately,
`src/session/read.rs` rejects invalid UTF-8. The
[upstream inventory](compatibility.md#pnut) distinguishes those two
outcomes from regressions. [Timing and reproduction](benchmarks.md#pnut-ci).

**2026-12-18 に確認。** C ロケールの照合は 1 バイトで一致するが、Tonari は
UTF-8 の境界でのみ切り出すため、多バイト文字を削除できなかった。単独の
`?` は両端とも直接 1 文字削除し、ループの停止を確認した。C ロケールの
`printf` が文字の先頭バイトを返す点と、`read` が不正な UTF-8 を拒否する点は
維持する。[公式試験の内訳](compatibility.md#pnut)と[再現手順](benchmarks.md#pnut-ci)を参照。

<a id="pnut-ifs"></a>
## 2026-12-18 · Arithmetic assignment to IFS / 算術展開での IFS 代入

On macOS arm64, `/tmp/tonari027.2WyOQCTA/idx17` (075776b2) and
`target/debug/tonari` both reproduce this on every call. Bash 5.3.20
prints `<>` twice. Tonari (`5.2.0(1)-tonari`) prints `<2>` twice.
The unquoted result must split using the new IFS. Cause initially unconfirmed.

macOS arm64 の変更前と試作版の両方で毎回再現。展開後の IFS で分割され、
Bash と同じく空の引数が残るはずだが、Tonari は 2 を返す。発見時は原因未確認。

```sh
f(){ unset IFS; : $((IFS=2)); printf '<%s>\n' "$_"; }; f; f
```

**Confirmed and fixed on 2026-12-18.** `run_simple_words` assumed that
the IFS observed before expanding a colon argument still applied after
the assignment. Check the compiled target before using that shortcut.
`Expansion::append_resolved_fields` evaluates once, then reads IFS for an
unquoted number. Check the direct write in `tests/review_r3_language.py`.
GNU Bash 5.3 `expr.c:expr_bind_variable` calls the special-variable hook
with the original spelling. A nameref write misses `variables.c:sv_ifs`.
Tonari uses the live separator in both cases. See the
[reference witness](compatibility.md) and `test_arithmetic_write_through_ifs_reference`.

**2026-12-18 に原因を確認し修正。** 関数内の `:` の高速経路は、算術代入前の
IFS が代入後も同じと仮定していた。代入先が IFS や名前参照なら分割を省略せず、
式を一度だけ評価してから区切り文字を読む。Bash は名前参照で代入すると元の名前で
特殊変数の更新処理を呼び、分割用の IFS を更新しない。Tonari は現在の値を使う。

<a id="pnut-expansion"></a>
## 2026-12-18 · Repeated arithmetic expansions / 算術展開の反復

[Trials, controls and native results / 試作・対照・実測](benchmarks.md#pnut-expansion)

On macOS arm64, sampling the Pnut bootstrap (`sample PID 5 1`, unstripped
release) showed repeated subscript lexing, word resolution and allocations.
Keep either immutable tokens or scalar parts on the parsed expression.
Learn the parts during normal expansion to avoid reading syntax twice.
Only a final nested operation with literal suffix can write during direct
rendering. Otherwise fallback could apply an increment twice. Recheck
`tests/review_r3_language.py` with Bash 5.3.20. The remaining costs include
argument preparation, dispatch and live lookups. Skipping these for `:`
requires preserving splitting, command resolution, tracing and `$_`.

macOS arm64 で Pnut の自己コンパイルをサンプリングすると、同じ式の字句解析と
単語展開で繰り返しメモリを確保していた。固定式はトークン、動的な式は初回の
通常展開で得た単語の構造だけを保持する。後続が文字列だけと確定した場合に限り、
内側の代入を直接実行する。途中で通常経路に戻って増分を二重に適用するのを防ぐ。
残る引数準備や変数探索を `:` で省く場合にも、分割・コマンド解決・トレース・
`$_` を保つ必要がある。Bash 5.3.20 と上記テストで確認する。

<a id="pnut-shell"></a>
## 2026-12-18 · Shell startup and Pnut / 起動と Pnut

[Measurements and reproduction / 計測と再現手順](benchmarks.md#pnut-shell)

On M1, `otool -L /bin/dash /path/to/tonari` lists only libSystem for both.
Direct library count cannot explain the launch gap. Upstream
[dash](https://kernel.googlesource.com/pub/scm/utils/dash/dash/+/0a896bfccbefdd5e79ae8ef6061f7e17e20c03f4/src/)
imports borrowed environment entries in `initvar` and reclaims temporary
storage at stack marks in `memalloc.c`. Tonari already filters keys in
`startup::Environment::read`, defers the environment snapshot in
`session.rs` and dispatches builtins with static matches. Measure redundant
work before changing lifetimes. Keep signal and credential handling intact.

M1 で両者の直接リンク先は libSystem のみ。ライブラリ数だけでは起動差を説明できない。
上流 dash は環境変数の文字列を借用し、一時領域をまとめて解放する。
Tonari も起動時に読むキーを絞り、環境全体の取得を遅延し、組み込みを静的に判定する。
シグナルや権限の処理を維持し、メモリ管理を変える前に重複処理のコストを測る。

Inspect `build/fib.sh` after the linked run. Its recursive `_fib` uses
script-defined `let` and `endlet` to save and restore locals via computed
variable names in arithmetic expansions. This stresses function calls,
positional arguments and variable lookup. The [Pnut paper](https://github.com/udem-dlteam/pnut/blob/1193e7ece69d530383a8bac093b179887488858f/doc/paper-SLE24.pdf)
also varies variable counts in Tables 1 and 2.

生成した `build/fib.sh` の再帰関数は、スクリプト内の関数で変数名を組み立て、
算術展開で値を退避・復元する。関数呼び出し、位置引数、変数探索の複合試験になる。
論文の表 1・2 は変数が増えたときの性能を調べる参考になる。

<a id="array-recheck"></a>
## 2026-12-18 · Array operands and repeated literals / 配列の添字とリテラルの反復

[Native comparisons, scripts and rejected trials](benchmarks.md#recheck-arrays).
On macOS arm64, compare 5429a351 and 075776b2 with Bash 5.3.20.

- The assignment reader and writer recognized the same constant or
  variable subscript separately. Both fell back to full expansion for
  ordinary offsets and strides. `arithmetic::simple_index` shares that
  check and applies an existing arithmetic operator to stored decimal
  operands. A failed fast assignment may run again. Leave increments,
  octal, indirect arithmetic and diagnostics to the normal evaluator.
  Recheck with `test_repeated_array_operands_fall_back_without_replay`.
- Inspect the storage type before expanding an associative key. A write
  needs no prior search for the key. Prepared builtins borrow quoted
  elements afresh, including after a change of type. See
  `test_repeated_array_operands_read_the_current_binding`. Stage a short
  value on the stack across mutable lookup. Move a larger owned value
  into indexed storage. Check `test_long_indexed_array_values_keep_independent_storage`.
- `PreparedCommand::run_literal` used to compare or copy the entire final
  field for `$_`. Recycle the old buffer for quoted parameters of at least
  8 KiB. Unquoted arguments need the previous bytes to skip field splitting.
  Check `test_long_prepared_last_argument_is_refreshed`.
- A literal run can advance by a unique length even if widths differ.
  Check the edge being consumed. For example, `a|ab` is ambiguous on the
  left and unambiguous on the right. Check up to eight unequal-width
  alternatives to bound pairwise work. Preserve the equal-width path
  for any count. See `test_repetition_distinguishes_ambiguous_edges`.
- For overlapping words, retrying each cut can rescan the same long
  prefix. In `spans::repeat_literals`, a backward pass computes the best
  end including zero copies. A forward pass for `+` requires one branch,
  reading the later cells before they change. Test
  `test_long_repeated_literal_trims_and_replacements`. Review caught a
  regression when the answer lay at the start of a long string. Try a
  deterministic edge before paying for the table.

Independent reviews covered 5c47eda5, 2f7398fc, e6a9ef5b through a4fb7a2d,
the 008e1078 correction and 075776b2. No new behavior discrepancy remained in
the probes. A separate, pre-existing difference involves empty branches.
For `[[ b == +(a|bb|)*+(a|bb|) ]]`, both Tonari builds return success
and Bash 5.3.20 returns failure. Empty branches bypass the new literal
checks. This observation remains outside this optimization.

配列の読み書きで添字の判定を共有し、保存された十進数の加減算などは既存の
演算で処理する。失敗して通常経路に戻っても二度評価しないよう、インクリメント、
八進数、間接的な算術評価やエラー処理は通常の評価器に任せる。連想配列の書き込み
直前のキー検索を省き、引用した要素はループの各回で型と値を確認する。
短い値はスタックに一時保存し、長い値は所有権を配列に移す。
末尾の引用した引数が 8 KiB 以上ならバッファを `$_` に渡す。引用なしでは
次回の分割を省けるよう、検査した内容を保持する。

長さの違う選択肢でも、読む側から一致長が一意なら順に処理できる。
`a|ab` は先頭からは曖昧だが末尾からは一意。長さが違う場合の組み合わせの
確認は 8 候補までに抑える。一致が重なる場合は末尾から各位置の結果を求め、
1 回以上の反復なら先頭からもう一度走査して空の一致を除く。独立レビューで
長文の先頭一致が遅くなることが分かり、表の作成前に端の一致を試すよう変更した。
空の選択肢を含む上記の例は変更前から Bash と異なり、今回の高速経路の対象外。

## 2026-12-18 · Directory assignments and implicit IFS / 移動時の代入と暗黙の IFS

[Native measurements](benchmarks.md#directory-bindings) ·
[Witnesses and retained differences](compatibility.md#directory-bindings)

Update to the integer OLDPWD, indirect IFS and repeated negation observations
below. On macOS arm64, compare b7d738f0 and dd087f70 with Bash 5.3.20.
GNU Bash 5.3 `builtins/cd.def` binds OLDPWD then PWD after the directory
change. Tonari's old scalar assignment lost errors. Use the target assignment
path and distinguish a rejected binding from failed arithmetic by origin.
Both can report a readonly variable. Only the latter unwinds the input.
Never retry a successful chdir to recover from assignment or output errors.
Check `test_directory_arithmetic_readonly_is_fatal` and the stack tests.
Independent review closed at dd087f70 after checking assignment,
`printf -v`, `read`, `wait -n -p`, `cd` and `popd`. Recheck lint cleanup with
`cargo fmt --all -- --check`, `cargo clippy --locked --all-targets -- -D warnings`
and `cargo +1.88.0 check --locked --all-targets` for the minimum Rust version.

GNU `sv_ifs` and `setifs` prepare separators when a binding changes.
Tonari used to evaluate a stored subscript during splitting and even read
IFS for adjacent quoted fragments. Skip both reads and keep explicit
parameter expansion intact. GNU `sm_loop.c` tests repeated groups through
prefix matches. Tonari's `repeat_ends` already accepts a single valid
match with a nullable suffix. Keep the regression witness for this case.

下記の整数 OLDPWD、間接 IFS、否定の反復の調査を更新した。旧版では移動後の
単純代入でエラーを失っていた。移動後は OLDPWD、PWD の順に代入し、同じ
読み取り専用エラーでも代入先の拒否と算術評価中の失敗を区別する。後者だけが
入力を中断する。出力や代入に失敗しても移動をやり直さない。
dd087f70 の独立レビューでは通常の代入と上記の組み込みも確認した。
Clippy の修正後も最低対応版の Rust 1.88 で検査する。

Bash は変数の変更時に区切り表を用意する。Tonari では分割時の添字評価と、
引用済みの文字列をつなぐ際の IFS 参照が乱数列を進めていたため省いた。
明示的な参照は維持する。空にも一致する接尾辞を持つパターンが 1 回一致すれば
反復も成立するため、既存の動作を回帰試験で保護した。

## 2026-12-18 · Repetition beside a star / 反復とワイルドカード

[Measurements and controls](benchmarks.md#korn-star).
The [ksh93 fixed-width study](ksh93.md) also suggests asking whether the
caller needs all reachable ends. In bcef44b, `Pattern::star_edge` needs
only the shortest valid repetition on either side for whole-string
matching. For `+(ab)*+(ab)`, one ab cannot serve both sides. Test
`test_extglob_star_has_room_for_both_edges`, including empty and
single-character inputs. Preserve all intermediate ends in trimming,
and use the existing path logic for dots and slashes.
Independent review covered 95595e6, the 7502db7 allocation fix, d14acae,
d171731 and bcef44b including the amended ninth-field witness.
The last review matched Bash 5.3.20 on 24,674 string comparisons and
checked pathname expansion, GLOBIGNORE and suffix removal.

一致する終端がすべて必要かを呼び出し側で判断する。文字列全体で
`+(ab)*+(ab)` を照合するとき、左右に ab が一つずつ必要で、同じ ab は
共有できない。両端で最短の一致を取れば十分。空文字と一文字の試験も加えた。
削除位置を選ぶ処理や、ドット・区切りを扱うパス照合は従来の規則を使う。
独立レビューで一時配列の指摘を直し、最終版の文字列比較 24,674 件は
Bash 5.3.20 と一致した。パス展開、GLOBIGNORE、末尾削除も確認した。

## 2026-12-18 · Work after the first match / 最初の一致以降の処理

[Timings and controls](benchmarks.md#korn-continuations) ·
[Source study](ksh93.md)

- `isolated_list` buffers `pwd` via the same cache-preserving query as
  standalone substitution. A direct file predicate uses one no-follow
  metadata snapshot on known filesystems. A followed link, slash,
  missing entry or access check still takes the child path. Run
  `test_isolated_pwd_list`, `test_capture_direct_entries` and
  `test_capture_predicates_see_the_pipe`. Restarting after buffered output
  must produce exactly one copy.
- `PreparedCommand::run_literal` refreshes joined quoted scalar arguments
  from live bindings. The first wide version borrowed all results in a
  temporary vector. Review found an allocation even for one variable
  plus eight literals. Stack batches of eight bound the temporary space.
  At 7502db7 this still scanned trailing literals. At d171731 the refresh
  range ends with the last dynamic word. The 20,000-iteration literal8
  control fell from 2.827 to 2.496 to 2.136 ms (base 2.313).
  A late failure abandons dispatch. `test_joined_loop_fields` changes the
  ninth field from scalar to unset, scalar and array.
- `repeat_ends` can emit ordered ends directly for a single start and a
  deterministic unit. Preserve truncated-prefix retries. In non-pathname
  matches, consuming a fixed number of question marks before a star
  preserves start order. Repeating the star search from later starts was
  quadratic. Keep the negated-group exception and variable-width fallback.
  Check `test_repetition_before_wildcards`. The nullable suffix
  exception is unchanged. On `[[ az == +(??*!(a)|a) ]]`
  both Tonari builds return 0 and Bash 5.3.20 returns 1. Both accept the
  unwrapped `??*!(a)`. This pre-existing difference remains separate.
- With `PATH=first:second`, put an executable called `probe` only in
  `second`. Run `p=$(command -v probe)`, copy it into `first` using
  `/bin/cp "$p" first/probe`, then repeat the query. With absolute PATH
  entries Bash 5.3.20 and Tonari select the new executable. Apple ksh
  93u+ returns the old one. Do not seed the parent's command hash from
  the captured lookup. Testing the old path alone misses the new entry.

- `isolated_list` の `pwd` は単独の置換と同じ方法で親のディレクトリ情報を
  保つ。既知のファイルシステムで直下の項目を調べるときは、リンクを追わず
  一度の取得結果で判定する。リンク先の参照、スラッシュを含む名前、存在しない
  項目、アクセス権の判定は子に任せる。上記の試験で出力の重複とパイプの誤認を防ぐ。
- 引用した変数をつなぐ引数は毎回現在値から作る。初案では変数一つと固定引数
  八つでも一時配列をヒープに確保していた。レビュー後はスタック上で八つずつ処理し、
  末尾の固定引数を毎回調べる処理も省いた。途中で失敗すれば実行前に通常展開へ
  戻す。九番目の未設定化と配列化も試験する。
- 開始位置が一つで次の位置が一意なら、反復の終端を順に出せる。短い接頭辞での
  再試行を保つ。通常の文字列照合で `?` を同数消費しても開始位置の順は変わらない。
  後続の `*` による同じ範囲の再走査を省き、二次時間を解消した。否定グループの
  例外と可変長の一般経路を残す。上記の否定を含む式は変更前から Bash と結果が
  異なる。反復を外すと両者とも一致する。今回は変更していない。
- PATH の二番目で見つけた実行ファイルを一番目にもコピーすると、Bash と Tonari は
  次の検索で新しい方を選ぶ。macOS 標準の ksh は古い方を返した。古いパスの
  存在確認だけでは新規の優先候補を見落とすので、置換の結果を親に保存しない。

## 2026-12-18 · Integer OLDPWD / 整数属性付きの OLDPWD

On macOS arm64 from the repository root, run the following in
`/Users/hiro/Projects/tonari-shell/target/debug/tonari` 0.2.7 (95595e6).

```sh
printf '%s\n' "${BASH_VERSION-}"
declare -i OLDPWD
v=$(cd src && pwd)
echo "$?:$v"
```

Tonari reports `5.2.0(1)-tonari` and prints `0:` followed by the path.
The pre-change release at 0b3f3b3 reproduces this. Bash 5.3.20 reports
an arithmetic syntax error on the old absolute path and prints `1:`.
Cause unconfirmed. Keep directory assignments in the normal child path.

macOS arm64 の上記実行ファイルでリポジトリ直下から実行した。
Tonari は成功してパスを表示し、変更前の 0b3f3b3 でも再現する。
Bash 5.3.20 は元の絶対パスを整数に変換できず、算術エラーと
`1:` を返す。原因未確認。ディレクトリ変更時の代入は子に任せる。

A second probe with `unset OLDPWD; declare -n OLDPWD="a[1/0]"`
instead of the integer declaration produced a division diagnostic in
both shells, but the same status difference. Reproduced with
`/tmp/tonari027.2WyOQCTA/argfour` (0.2.7, 0b3f3b3 runtime).
A directory descriptor prototype omitted the diagnostic entirely.
Discarded before release timing. A successful path lookup alone cannot
establish the effects of `cd`.

整数宣言を上記の名前参照に置き換えても、両者はゼロ除算を報告するが終了値は異なる。
変更前の実行ファイルで再現した。ディレクトリ記述子で代用した試作は診断自体を
失ったため、リリース計測前に不採用とした。パスの確認だけでは `cd` の副作用は分からない。

## 2026-12-18 · Mixed arguments and suffixes / 引数の再利用と末尾照合

[Measurements, controls and build sizes](benchmarks.md#korn-arguments) ·
[ksh93 background](ksh93.md)

At a7de1f9, a prepared builtin can borrow a quoted scalar trim, simple
slice or literal default from the assignment evaluator. Resolve the
current binding before deciding to reuse a field. Values at least 256
bytes long can benefit from comparing against the already validated
slot. Check the last byte first for changing numeric suffixes. Preserve
normal expansion when splitting, glob settings or attributes require it.
See `test_loop_argument_transformations` and
`test_loop_long_argument_rechecks_field_splitting`.

An equal-width sequence of nonempty literal alternatives reaches only one
boundary per repetition count. `Run` shares that property between prefix
and whole-string matching. `repeated_suffix` walks from the other end.
For a run of a's followed by baa, retrying `+(aa)` from each position
revisited the long run even though only the final aa could be removed.
Keep unequal lengths and empty alternatives on the general path. See
`test_extglob_fixed_literal_runs`.

引用したスカラーの前後の削除、単純な部分文字列、固定の既定値は代入用の
評価処理から借りられる。参照先は毎回確認し、長い値は検証済みの引数と比べる。
末尾に連番を持つ場合は最後のバイトから確認する。引数の境界、IFS の変更、
参照先の変更は上の回帰試験で確認できる。

空でない同一バイト長の固定文字列なら、反復回数ごとに境界は一意になる。
末尾の `+(aa)` を削る場合、長い a の列の後ろに baa が続くと、従来は手前の
列を何度も走査した。末尾から直接たどると最後の aa だけを確認して止まれる。
異なる長さや空の選択肢は従来の処理を使う。

## 2026-12-18 · Indirect IFS in a loop / ループ中の間接 IFS

On macOS arm64, `target/debug/tonari` 0.2.7 at 43dde5f and the prior
release build at `/tmp/tonari027.2WyOQCTA/isolated` (318d6e4) both print
an extra `<x>` on the sixth iteration below. GNU Bash 5.3.20 prints only
`<0><e>` six times. Reproduced with the same seed. The reason is
unconfirmed. This also happens without the new argument reuse.

macOS arm64 の上記 2 版とも、下記の 6 回目で余分な `<x>` を出す。
Bash 5.3.20 は毎回 `<0><e>`。同じ乱数シードで再現。原因未確認。
今回の引数再利用を入れる前からある差。

```bash
printf -v v '%0300d' 1
v=$v:x
a=(' ' ':' ' ')
declare -n IFS='a[RANDOM%3]'
RANDOM=12
for i in 1 2 3 4 5 6; do
    printf '<%.1s>' $v end
done
```

Follow-up on 2026-12-18. A quoted control exposed a separate extra lookup
at 43dde5f. With `a=(: :); declare -n IFS='a[RANDOM%2]'; v=ok; RANDOM=12`,
four iterations of `printf '%s' "${v%k}"` followed by `echo " $RANDOM"`
printed `oooo 20865` at 43dde5f, `oooo 2375` at 318d6e4 and `oooo 5079`
in Bash 5.3.20. The single-field probe read IFS before checking whether
the word was a parameter. Check the word first. The quoted control now
matches Bash. See `test_loop_quoted_trim_does_not_consult_indirect_ifs`.
The unquoted case above now uses ordinary splitting. The extra field
appears on iteration three instead of six. The underlying difference in
ordinary indirect IFS handling remains open.

同日追記。引用した `"${v%k}"` でも引数の種類を判定する前に IFS を参照し、
RANDOM が進んだ。先に引数を確認するよう修正し、引用した対照例は Bash と一致。
上の非引用の例は通常の分割経路に戻り、余分なフィールドが 6 回目から 3 回目に
移った。通常の間接 IFS の扱いには従来からの差が残る。

## 2026-12-18 · ksh93 source follow-up / ksh93 の上流調査

The [source and literature review](ksh93.md) separates the previously
[timed builds](benchmarks.md#korn-mechanisms) from 1.0 at ef487d3e and
dev at c7d05538. Both branches reuse a saved directory descriptor where
openat is available. See `git show 3d7b7e19` in ksh93/ksh for the reason
to defer descriptor work. The default loop optimizer can invalidate an
individual argument on a variable write. Trace `sh_macexpand` through
`nv_optimize` and `put_optimize`. A future Tonari experiment should keep
one transformed field stable while changing its neighbor, then change
the source binding or shadow it. No new timings or runtime changes.

[上流ソースと文献の調査](ksh93.md#ja)では[前回計測した版](benchmarks.md#korn-mechanisms)
と 1.0、dev の先端を区別した。両ブランチの openat 対応経路は保存した
ディレクトリ記述子を共有する。上流の `git show 3d7b7e19` に理由がある。
ループで変数の書き込みが引数単位の再利用を取り消す流れは `sh_macexpand`、
`nv_optimize`、`put_optimize` で確認できる。次に試すなら加工済みの引数を
固定し、隣の引数だけ変える場合と、元の変数を変更・隠蔽する場合を分ける。
今回は実装変更と追加計測は行っていない。

The README credits reflect adopted work. See the [picker and search
decisions](performance-plan.md#trial-credits), [Align string work](#align-string-work)
and [ksh93 comparison](ksh93.md). README の謝辞には実際に設計や実装に
取り入れた例を選んだ。調査のみの候補は実験計画に残す。

## 2026-12-18 · What to borrow from ksh93 / ksh93 に学ぶ実行の仕組み

[Measurements and controls](benchmarks.md#korn-mechanisms) on M1 macOS.
Read the [maintained source](https://github.com/ksh93/ksh/tree/f0999ab76dd2e0d977298348ec5c4535a360710d/src/cmd/ksh93)
separately from the two timed binaries. These are source observations, not
a claim that either binary enables every optional optimization.

| Path | Mechanism and implication for Tonari |
|---|---|
| `sh/lex.c`, `parse.c`, `args.c`, `macro.c` | `ARG_RAW` and `COMSCAN` let `sh_argbuild` return an argument vector directly. Optional expansion caching depends on build flags. Prefer reusing literal words across commands over more builtin-specific parsers. |
| `sh/parse.c`, `streval.c`, `name.c`, `array.c` | Compile fixed arithmetic at parse time and use a small evaluation stack. The eight-entry name cache checks scope and flags. Measure repeated lookup against Tonari's prepared loops before adding invalidation rules for shadowing, namerefs and arrays. |
| `sh/xec.c`, `subshell.c`, `io.c`, `fault.c`, `bltins/cd_pwd.c` | Enter a virtual subshell, save affected names on first write, switch to a process when isolation requires it. Directory restoration needs a usable saved directory. A process-wide chdir would also affect Tonari workers. Keep cd in a child until directory-relative operations can share one safe context. |
| `sh/init.c`, `path.c`, `xec.c` | Separate environment import, PATH traversal and conditional spawn from interpreter throughput. Compare the portable startup, Git and external cases separately. |
| `sh/io.c`, `edit/history.c`, `bltins/read.c` | Buffered streams serve several consumers. A shell loop can share its file offset with other processes. Check the live position, including before the loop exits. |

Tonari's `isolated_list` borrows literal assignments in a private map.
Both entry points use the same evaluator. It can discard buffered output and
retry in a child before any visible write. This is a bounded set of operations.
ksh93 can transition to a real child mid-execution. A Tonari fallback
restarts the list and must have no irreversible prefix. Test with
`tests/shell.py -k isolated_builtin_lists` and `-k capture_predicates`.
The independent review's relative `fd/1` with closed stdout and the alias
below both pass at 318d6e4. Keep file tests in a child for captures.

On Apple ksh and ksh93u+m, the input position reached EOF after the first
four-byte line in the 64 KiB probe. Tonari keeps Bash's offset, predicting
only lengths for each prepared read. A shared predictor slowed alternating
inputs. At 2f12f3d, `IFS=0.04; declare -n TMOUT=IFS` before a loop with
`IFS= read -r line` caused a delayed fourth line to be missed. The reference
can observe the temporary binding. Keep normal binding at 82d14c5 and later.
Replay `tests/shell.py -k test_loop_read` for delayed input and offset reuse.

M1 macOS での[計測と再現方法](benchmarks.md#korn-mechanisms)。
保守版ソースの調査と配布バイナリ 2 種の計測を区別した。ビルド時に選択する
最適化が両方で有効とは限らない。

- 字句解析で固定引数を区別し、展開不要なら引数列をそのまま使う。固定の算術式も
  解析時に準備する。変数名の 8 枠のキャッシュにはスコープや属性の確認がある。
  Tonari では既存のループ処理と比較し、再探索が支配的な場合に再検討する。
- ksh93 は変更した変数を初回だけ保存し、必要になった時点でプロセスを分ける。
  Tonari は括弧とコマンド置換で一時変数表を使う共通処理を採用した。表は実行ごとに
  独立し、値は構文木から借りる。未対応の操作は先頭から子でやり直すため、外部に
  書き込む前に限る。親の cd は他スレッドにも影響するため、引き続き子で実行する。
  置換中のファイル判定も子に残す。標準出力を閉じた相対パスと下の別名は修正済み。
- 起動時の環境取り込み、PATH 探索、外部コマンドの起動は個別に測る。
  ksh93 の入出力と履歴はバッファを活用する。両 ksh は先頭 4 バイトを読んだ時点で
  64 KiB 先まで進んだ。Tonari は Bash と同じ位置を保ち、各 read で長さだけを予測する。
  2f12f3d で TMOUT が IFS の参照変数だと遅い 4 行目を逃したため、82d14c5 で
  一時代入を残した。`test_loop_read` で再現と修正を確認できる。

## 2026-12-18 · Descriptor aliases in captures / コマンド置換と記述子の別名

At c4bd011, `target/debug/tonari` (0.2.7, M1 macOS) reproducibly prints
`file` for the following input. Bash 5.3.20 and 82d14c5 print `other`.
The optimized predicate saw the parent's regular stdout through a symlink.
The substitution should see a pipe. Checking the path spelling misses aliases.

c4bd011 の `target/debug/tonari` で下記は毎回 `file` になった。Bash と
82d14c5 は `other`。置換内のパイプの代わりに親の通常ファイルを参照した。
パスの文字列だけでは記述子への別名を除外できない。

```sh
ln -s /dev/fd/1 alias
echo "$(test -f alias && echo file || echo other)" > out
cat out
```

## 2026-12-18 · Fastest peer per operation / 処理ごとの比較相手

On this M1, compare short invocations with system dash and file scans
with Apple's ksh93 as well as ksh93u+m 1.0.10. Keep Bash as the behavior
reference. Use the [portable controls](benchmarks.md#portable-rivals).
Measure a single external command separately from repeated launches.
Tonari wins the latter but trails dash on the former. `main::invoke`
returns before Session construction for `--version`, yet its latency is
close to `-c :`. Measure loader and pre-session costs before tuning
variable setup. Compare the read loop in `eval::run_while` and
`session::read::run` on equal-sized files and pipes.

この M1 では短い起動を dash、ファイル走査を macOS 付属の ksh93 と保守版
ksh93u+m でも比較する。互換性は Bash が基準。
[共通入力での測定](benchmarks.md#portable-rivals)で外部コマンドの単発と
反復では勝敗が変わる。Session を作らない `--version` と `-c :` の時間が
近いため、変数の初期化を削る前にロードと初期処理を切り分ける。読み込みは
同じ量のファイルとパイプを比較する。

## 2026-12-18 · Noninteractive loops / 非対話の反復処理

ShellBench counts iterations with `__count=$(($__count+1))`. A faster
decimal load changes nearly every score, including simple assignments.
Check fixed iteration counts, file scans and complete pipelines separately.
Only a plain decimal can replace the leading parameter in the selected
arithmetic forms. In `x=2+3; echo $(($x*2))`, expansion must still yield
8. A signal trap can change arguments between iterations. Refresh them
and keep normal dispatch for DEBUG and active trap actions. A caught
CHLD requires a real child even for `(true)`.
See [the comparisons](benchmarks.md#noninteractive-loops).

ShellBench は `__count=$(($__count+1))` で回数を数える。十進数の参照を
速くすると単純な代入を含む多くの点数が上がるため、固定回数、ファイル走査、
パイプライン全体の時間を別に測る。式の先頭の変数が単純な十進数でない場合は
展開を省けない。`x=2+3; echo $(($x*2))` の答えは 8 になる。
シグナル処理後は引数を読み直し、DEBUG やトラップの実行中は通常の経路を使う。
CHLD を捕捉する場合は `(true)` にも子プロセスが必要。
[実測結果](benchmarks.md#noninteractive-loops)を参照。

## 2026-12-18 · IFS during a blocked read / 読み取り待ち中の IFS

On macOS arm64, run the following with a pipe on stdin. Send lines
`1:a`, `2:b`, `3:c`, send USR1 to the waiting shell, then send `4:d`
and `5:e`. Both `/tmp/tonari027.2WyOQCTA/direct` (1e1dbcf) and
`/tmp/tonari027.2WyOQCTA/fixed` (2f93523) reproduce `4:d,` then
`5,e`. Bash 5.3.20 prints `4,d` then `5,e`. This predates argument
reuse. The cause remains unconfirmed.

macOS arm64 で下記にパイプから `1:a` ～ `3:c` を渡し、読み取り待ち中に
USR1 を送ってから `4:d`、`5:e` を渡すと、変更前後とも 4 行目が
Bash 5.3.20 の `4,d` と異なり `4:d,` になる。5 行目は共に `5,e`。
再現性のある既存の差で原因未確認。

```bash
IFS=,
trap 'echo "SIG:$IFS"; IFS=+' USR1
while IFS=: read -r k v; do echo "$k$IFS$v"; done
```

## 2026-12-18 · Nested ERR observation / 入れ子の ERR の観察

On macOS arm64, `/tmp/tonari027.2WyOQCTA/direct` (1e1dbcf)
repeatedly prints `err:1` then `err:0` for
`set -E; trap 'echo err:$BASH_SUBSHELL' ERR; ( (exit 3) )`.
Bash 5.3.20 prints only `err:0`. Inserting `:;` before the inner group
gives both lines on both shells. This predates the loop changes.
The cause remains unconfirmed. Check `explicit_body` and inherited ERR
before changing nested group handling.

macOS arm64 の変更前の 1e1dbcf でも、上記の例で Bash 5.3.20 の
`err:0` の前に `err:1` が毎回出る。内側の括弧の前に `:;` を入れると
両方が 2 行出す。今回の高速化とは別件で原因未確認。入れ子の扱いを
変える前に `explicit_body` と ERR の継承を調べること。

## 2026-12-18 · Live pipeline status / パイプラインの終了値

On macOS arm64, `/tmp/tonari027.2WyOQCTA/unified` (fbf96dd,
`5.2.0(1)-tonari`) reproducibly printed 8 and 0 for the input below.
GNU Bash 5.3.20 and Tonari 1e1dbcf printed 2 and 1. The decimal
lookup reused the assigned 7 instead of reading the current pipeline.

macOS arm64 の fbf96dd で下記を繰り返すと 8、0。Bash 5.3.20 と変更前は
2、1。数値の取得時に、直近のパイプラインの終了値よりも代入済みの 7 が
優先された。

```bash
unset PIPESTATUS; PIPESTATUS=7; n=0
false | true; n=$(($PIPESTATUS+1)); echo "$n"
false; ((--PIPESTATUS)); echo $?
```

Use the same stored-scalar eligibility check for decimal loads.
Run `tests/shell.py` with `-k decimal_steps` for all three callers.

十進数の取得にも通常のスカラーと同じ判定を使うように修正した。
`tests/shell.py` の `-k decimal_steps` で 3 経路を検証できる。

## 2026-12-18 · Temporary separators in file loops / ファイル走査の一時的な区切り文字

In a loop such as `while IFS= read -r line; do …; done < file`, the saved
variable belongs only to that read. Keep the previous binding directly and
restore it after scope traps, including on a partial final line. Multiple
prefixes and array prefixes still go through the general binding table.
Only names with deferred actions need a second pass after restoration.
See `test_read_loop_restores_ifs_after_each_record_and_partial_eof` and
[the measurements](benchmarks.md#developer-commands).

`while IFS= read -r line` のようなループでは、退避した変数を使うのは
その回の read だけ。元の値を直接保持し、末尾に改行がない場合も含めて
トラップの後に戻す。複数の代入や配列では通常の変数表を使う。
復元後に処理が残る変数だけを再走査する。上記の回帰テストと
[測定結果](benchmarks.md#developer-commands)で確認できる。

## 2026-12-18 · Existing getopts discrepancy / 既存の getopts の差

Separate observation by the independent reviewer with
`/tmp/tonari027.2WyOQCTA/opt` (macOS arm64, 7ac1b44 source) and
`/opt/homebrew/bin/bash` 5.3.20. Run each with `-c` and the following input.

```sh
g() { OPTIND=1 local OPTIND=1; }
set -- -ab
getopts ab opt
g
getopts ab opt
echo "$? <$opt> <$OPTIND>"
```

Bash resumes at `0 <b> <2>`. Tonari repeats `0 <a> <1>`. The reviewer also
reproduced the difference with declare and typeset. Plain `local OPTIND=1`
resumes correctly. Cause unconfirmed. This predates the read optimization.

上記の実機と入力で、独立レビュアーが既存の差を確認した。Bash は次の
オプション b に進み、Tonari は a を繰り返す。declare と typeset でも
再現し、通常の `local OPTIND=1` では次へ進む。原因未確認。
今回の read 高速化の対象外。

## 2026-12-18 · Named read fields / read の変数への分割

With default IFS and no escaped bytes, `read -r key value` needs the first
field and the trimmed remainder. Splitting every word in a long value wastes
work. With custom separators the final span can depend on later fields, so
keep scanning but store only the named spans. Array reads still need all
spans. Escaped positions and separators arrive in increasing byte order and
can be merged in one pass. Check `test_read_named_remainder` in
`tests/shell.py` and the [native comparison](benchmarks.md#noninteractive-zsh).

既定の IFS でエスケープがなければ、`read -r key value` は先頭の項目と
前後の空白を除いた残りを使う。長い値の内部まで分割する必要はない。
独自の区切り文字では末尾の扱いを決めるために走査を続け、変数の数だけ
範囲を保存する。配列では全範囲を残す。エスケープと区切り位置はともに
昇順なので一度の走査で照合できる。`tests/shell.py` の
`test_read_named_remainder` と[実機比較](benchmarks.md#noninteractive-zsh)で確認する。

## 2026-12-18 · Reading the shell comparisons / シェル比較結果の読み方

The two M1 summaries use different runs. Compare `ms` for matching `case` values in
[the first-run timings](benchmarks.md#idle-memory-20261216) at `b15b429`. For memory after
first use, use the [footprint recheck](benchmarks.md#scalar-memory-20261216) at `a2f8031`.
The idle control illustrates why a smaller median alone can mean little to someone at a terminal.

M1 の 2 つの集計は測定時点が異なる。起動後の[初回実行時間](benchmarks.md#idle-memory-20261216)は
`b15b429` の CSV で同じ `case` の `ms` を照合し、実行直後の[物理メモリ](benchmarks.md#scalar-memory-20261216)は
`a2f8031` の再測定で確認する。待機時の対照試験のように、中央値の差が体感できないほど小さい場合もある。

## 2026-12-18 · Console login with SELinux / SELinux 有効時のログイン

In isolated x86_64 QEMU guests with SELinux enforcing, install the signed
0.2.6 test RPM, register `/usr/libexec/tonari/bash` in `/etc/shells`, and
use `usermod -s` to switch an ordinary test account from `/usr/bin/bash`
to that path between console logins. Compare `getenforce`, `ls -Z` and
the following `~/.bash_profile` on each login through serial-getty and PAM.

```sh
echo "LOGIN-OK $0 $BASH_VERSION"
id -Z
a=(6 7); echo $((a[0]*a[1]))
```

Fedora Cloud 45, openSUSE Leap 16.0 and Tumbleweed Minimal VM all printed
`-bash 5.2.0(1)-tonari` and 42. The distro shells printed 5.3.15, 5.2.37
and 5.3.20 respectively and 42. Both sessions ran in `unconfined_t` even
though the executable types were `bin_t` for Tonari and `shell_exec_t`
for Bash. No local policy changes were required. The guests used
agetty autologin on a disconnected serial port, so this checks session
startup, not password authentication or confined accounts.

Do not substitute a direct `login -f` from cloud-init for serial-getty.
On Fedora that probe reported `no shell: Permission denied`. The AVC
identified a denied transition from `cloud_init_t` to `unconfined_t`.
The console test started login in `local_login_t`.

SELinux が Enforcing の x86_64 仮想マシン3環境で、テスト鍵による
0.2.6 の RPM を導入し、専用の bash パスを /etc/shells に登録した。
一般ユーザーのログインシェルを切り替え、上記の設定ファイルを実行した。
実行ファイルのラベルは Tonari が bin_t、システムの Bash が shell_exec_t
だったが、どちらも unconfined_t で起動し、計算結果は42だった。独自の
ポリシーは不要だった。隔離したシリアル端末での自動ログインのため、
パスワード認証と制限付きアカウントは対象外。Fedora の cloud-init から
直接 login を呼ぶとドメイン遷移を拒否された。通常のコンソールからの
login は local_login_t で動作するため、実際の起動経路で確認する。

On both openSUSE guests, run `su -s /usr/bin/bash - tntrial -c 'echo "$BASH_VERSION"'`
and `su - tntrial -c 'echo "$BASH_VERSION"'` with Tonari as the account's
shell. Both commands failed under cloud-init. The audit log showed the
same denied transition for each executable. From a root console session
both printed the corresponding version, still in enforcing mode.

openSUSE の両環境で、Tonari を登録した試験アカウントに対し、上記2通りの
su を cloud-init から起動するとシステムの Bash も同じ遷移で拒否された。
通常の管理者コンソールから実行すると、Enforcing のまま両方の版を確認できた。

## 2026-12-18 · RPM installation and cached updates / RPM の導入と更新

On Docker Desktop for M1, Fedora 45, openSUSE Leap 16.0 and Tumbleweed
installed, upgraded and erased test-signed packages made from the 0.2.5
and 0.2.6 Debian releases on aarch64 and emulated x86_64. The
[package test](../tools/packaging/rpm-test.sh) checks the private login path,
version, arithmetic and executable hash. Changing repomd.xml after signing
failed verification on all three arm64 images. A test key was used only in
temporary repositories. [Compression measurements](benchmarks.md#rpm-payload)

Fedora can still request an earlier RPM after Pages changes. Install 0.2.4,
run `dnf --refresh --repo=tonari makecache` against 0.2.5, then replace
the repository with 0.2.6 at the same URL. Without the earlier RPM,
`dnf --repo=tonari upgrade tonari` can fail on download. With the earlier
file retained, the cached upgrade reached 0.2.5 and repeating with
`--refresh` reached 0.2.6. Preserve prior URLs when deploying the current
signed index. Releases predating RPM support have no RPMs to download.

M1 の Docker Desktop で上記3環境の aarch64 とエミュレーションの
x86_64 に対し、一時鍵で署名した RPM の導入、更新、削除を確認した。
実行ファイルは Debian 版と一致し、arm64 の3環境では署名後の一覧の
改変を検出した。[圧縮の計測](benchmarks.md#rpm-payload)

Fedora で 0.2.4 を導入し、0.2.5 の一覧を上記コマンドで保存してから
同じ配布先を 0.2.6 に切り替える。古い RPM を消すと取得に失敗するため、
最新の署名付き一覧を公開した後も以前の URL を維持する。保存済みの
一覧で 0.2.5、再取得後は 0.2.6 に更新できた。RPM 配布開始前の版は除外する。

## 2026-12-18 · Script read boundaries / スクリプトの読み込み境界

On macOS arm64, the generated case in [the measurements](benchmarks.md#case-file-106)
slowed down when it crossed a 128 KiB read boundary even for a first-arm hit.
The named-file reader can use the function reader's bounded lookahead after
exhausting its buffer. Keep the 512 KiB remaining-file limit, length check
and footer checks. A probe cannot commit if it would change which later
commands a self-modifying file sees. Run `test_case_file_crosses_read_window`
and the large function file tests. The extra joined-buffer prototype had
no consistent advantage.

Use GNU Bash 5 or newer for `tests/shell.py`. On macOS check Homebrew before
the system Bash 3.2, with REFERENCE_BASH taking precedence. On case-insensitive
APFS the first spelling created survives collisions. Sort fixture creation
to make it independent of Python set iteration. Rerun
`test_ascii_glob_collation_matches_strcoll` with PYTHONHASHSEED=1, 2 and 3.
See the [job and parser witnesses](compatibility.md) and
[FIFO retest](benchmarks.md#case-file-106).

macOS arm64 の生成スクリプトは、先頭が一致しても 128 KiB の読み込み境界を
またぐと遅くなった。通常のバッファで足りない場合に、関数用の先読みを
case にも使う。残り 512 KiB の上限、長さ、後続部分の検査を維持し、
自己書き換え時に読めるコマンドが変わる場合は通常経路に戻す。上記の
境界試験と大きな関数の試験で確認する。バッファをまとめる追加案には
安定した改善がなかった。[計測と FIFO の再試験](benchmarks.md#case-file-106)

比較試験は GNU Bash 5 以上を使う。macOS では明示した REFERENCE_BASH、
Homebrew、システムの順に探す。大文字小文字を区別しない APFS では先に
作成した綴りが残るため、試験用の名前をソートしてから作る。上記の3種類の
ハッシュシードで照合試験を再実行できる。[互換性の確認例](compatibility.md)

## 2026-12-18 · Optimized path boundaries / 高速経路の適用条件

On macOS arm64 the debug build of a77da43, Tonari 0.2.6
(`/tmp/tn105.1797527080825/pr`, BASH_VERSION 5.2.0(1)-tonari), reproduced
five differences from 223cc65 and GNU Bash 5.3.20. Check
`test_alias_join_complex_quotes`, `test_append_declaration_attributes` and
`test_braced_substitution_parser_state` in `tests/shell.py`.

* An alias ending in `echo $'a\'b' #` ran the following command. With
  `<<EOF` it ran the body as code. Only skip joined parsing for simple
  quotes. A hash within a word still needs no join.
* In `${ case x in x) echo esac;; }) echo y;; esac; }`, the argument closed
  the case early (status 2 instead of printing esac). The same happened
  with an array element or conditional. Only use the shortcut directly
  after an explicit arm terminator.
* After `declare -n r=x; x=a; declare +n r+=b; r=changed`, x became
  changed instead of ab. Under `set -a`, `declare +x x+=b` lost export.
  Route attribute changes through full declaration handling.
* In `x=a; echo "${x/${ shopt -s extglob; }'@(a)'/X}"` the quoted text
  matched and printed X instead of a. Read extglob after expanding the
  operand so quoting and pattern compilation agree.

上記の5件は同じ環境で再現した。ANSI-C 引用を含む別名ではコメントの後続や
ヒアドキュメント本体まで実行したため、複雑な引用を通常の解析に戻した。
単語内の # では後続の入力を結合しない。引数・条件式・配列内の esac を終端と
誤認しないよう、短縮判定は分岐の明示的な終端直後に限る。属性付きの追記は
通常の宣言処理に任せ、名前参照の解除と自動エクスポートを維持する。引用した
パターンの解釈にはオペランド展開後の extglob を使う。
[計測 / Measurements](benchmarks.md#audit-appends-2026-12-18)

<a id="audit-appends-2026-12-18"></a>
## 2026-12-18 · Reference Bash for the shell suite / 試験の参照 Bash

On macOS, `tests/shell.py` compares against `/bin/bash` unless
`REFERENCE_BASH` is set. With Bash 3.2.57 the audit tree reported 53 failures
and 4 errors, and 223cc65 reported 56 and 4. Besides the new audit test, the
difference came from `test_ascii_glob_collation_matches_strcoll`, whose failing
locales varied between repeated runs of either binary. With
`REFERENCE_BASH=/opt/homebrew/bin/bash` (5.3.20), the audit tree ran 889 tests,
`OK (skipped=7)`. Base 223cc65 failed only `test_audit_fixes_2026_12_17`, which
covers the new fixes. Always set the reference before comparing failure counts.
Differential checks of 33–45 byte needles against 223cc65 matched in C,
en_US.UTF-8 and tr_TR.UTF-8. They covered prefix, suffix and replacement
forms, with and without `nocasematch`.
[Timings](benchmarks.md#audit-appends-2026-12-18)

macOS では `REFERENCE_BASH` を指定しないと `/bin/bash`（3.2.57）と比べるため、
変更後で 53 件、223cc65 で 56 件の失敗と各 4 件のエラーが出た。新しい試験以外の差は
`test_ascii_glob_collation_matches_strcoll` で、失敗するロケールは両版とも実行ごとに
変わった。Homebrew の Bash 5.3.20 を指定すると変更後は 889 件が `OK (skipped=7)` となり、
223cc65 では新しい修正の試験だけが失敗した。
失敗数を比べる前に参照 Bash を確認する。33〜45 バイトの検索語による差分照合は、
C・en_US.UTF-8・tr_TR.UTF-8 の前方・後方削除と置換、`nocasematch` の有無で
223cc65 と一致した。

<a id="agent-short-commands"></a>
## 2026-12-17 · Shell per tool call / ツール実行ごとのシェル

With the default command runner here, three separate calls to
`printf '%s %s %s %s %s\n' "$BASH_VERSION" "$0" "$$" "$PPID" "$-"`
showed different shell PIDs under one parent. The first pair ran concurrently.
The shell was Homebrew Tonari 0.2.6 (`5.2.0(1)-tonari`, flags `hBc`).
`shopt -q login_shell` returned 1. Compare fresh noninteractive commands for
this runner. Interactive login timings answer a different question.
[Local process measurements](benchmarks.md#agent-short-commands)

この環境でコマンド実行ツールを3回呼ぶと、親 PID は同じで Tonari の PID は
毎回異なった（先の2回は並行実行）。上記の版と起動フラグ、ログイン判定を
確認した。ここでの起動コストは非対話の短いコマンドで比べる。実行環境ごとに
シェルを使うか、使い回すかを確かめてから所要時間を見積もる。

<a id="mac-login-session"></a>
## 2026-12-17 · First use and shared history / 初回操作と共有履歴

On macOS arm64, Tonari 0.2.6 reached the first login prompt in about one third
of the time of /bin/zsh 5.9 in the two main runs. The first command with Tab
and Enter had a much larger relative difference. On the second completion,
zsh was slightly quicker. Quote the operation and absolute times together.
[Run conditions, controls and reproducer](benchmarks.md#mac-login-session)

macOS arm64 の主試験2回では、Tonari 0.2.6 のログイン起動から最初のプロンプト
までの時間は標準 zsh 5.9 の約3分の1。初回の補完を含むコマンドでは差が広がったが、
2回目の補完では zsh がわずかに速かった。倍率は対象操作と実時間を添えて示す。

Separately, two open terminals and a fresh third one shared a private HOME.
The same six filenames entered by literal input, bracketed paste and Tab gave
18 passing sequences in the Homebrew build. The saved argument log checks
that cancelling Ctrl-R restores the draft and caret, that selecting a history
line permits editing before execution, and that a new shell can retrieve
the edited command. Count each call and record NUL-separated arguments so
an extra execution or split argument fails the check.

別途、同じ一時 HOME で2端末を同時に開いた。ファイル名6種類を直接入力、
ブラケットペースト、Tab で渡す18通りで、別端末での履歴検索の取消後に元の
カーソル位置に挿入でき、選択後に引数を追加できた。両端末を閉じて開いた新しい
端末でも編集後の行を呼び出せた。呼び出しごとの引数の個数と値を NUL 区切りで
照合すると、意図しない実行や引数の分割を検出できる。

<details>
<summary>Replay the 18 sequences / 18通りの再現手順</summary>

```sh
PYTHONPATH=tools python3.14 -B - <<'PY'
import os, shlex, tempfile
from pathlib import Path
from bench_history import terminal, PROMPT
from bench_io import read_until
def run(name, method):
    with tempfile.TemporaryDirectory() as d:
        home = Path(d)
        (home / name).touch()
        rc = home / "rc"
        rc.write_text(r"""tnpick() { printf '%s\0' "$#" "$@" >> "$HOME/args"; }
""")
        def session():
            return terminal("/opt/homebrew/bin/tonari", home, "/usr/bin:/bin", rc, prompt=PROMPT)
        expect = bytearray()
        def check(fd, keys, *args):
            os.write(fd, keys + b"\r")
            read_until(fd, b"\x1b[?2004h", timeout=2)
            for arg in (str(len(args)), *args):
                expect.extend(arg.encode() + b"\0")
            got = (home / "args").read_bytes()
            if got != expect:
                raise ValueError((name, method, got, expect))
        direct = b"tnpick " + shlex.quote(name).encode()
        start = {"tab": b"tnpick repo\t", "typed": direct,
                 "paste": b"\x1b[200~" + direct + b"\x1b[201~"}[method]
        with session() as a, session() as b:
            check(a, start, name)
            os.write(b, b"tnpick AC\x02\x12repo\t")
            read_until(b, b"history> repo", timeout=2)
            check(b, b"\x07B\x05", "ABC")
            check(b, b"\x12repo\t\r extra", name, "extra")
        with session() as c:
            check(c, b"\x12extra\t\r", name, "extra")
for name in ["report 雪.txt", "report Alice's.txt", "report 🌱.txt", "report (v2).txt", "report $2.txt", "report [a].txt"]:
    for method in ["tab", "typed", "paste"]:
        run(name, method)
        print(name, method, "OK")
PY
```

</details>

## 2026-12-17 · FIFO reader on Tonari 0.2.6 / Tonari 0.2.6 の FIFO 読み取り

The [macOS FIFO reproducer](compatibility.md#darwin-fifo-child-exit) still fails
on macOS 27.2.1 arm64 with Homebrew Tonari 0.2.6 (`/opt/homebrew/bin/tonari`,
`BASH_VERSION=5.2.0(1)-tonari`). With `trap : CHLD`, 26 of 100 trials printed
`1//141/7` instead of `0/msg/0/7`. The read missed `msg` and the producer exited
with status 141. The final printf returned 0 even on failure, so check the payload
and both wait results. Removing just the trap gave 100 expected results in 100 trials.
The cause of these failures remains unconfirmed. [Earlier trials](benchmarks.md#second-long-session)

Run the linked script with `--norc --noprofile -c`, prepending
`printf '%s\n' "${BASH_VERSION-}" >&2`. Use a fresh directory, HOME and FIFO
`gate` per trial, `LC_ALL=C` and a one-second timeout. Alternate the order with
GNU Bash 5.3.20, which returned the same wrong output eight times and timed out
five times in 100 trials. Four of its 87 expected outputs came with a trap warning.

macOS 27.2.1 arm64 の Homebrew 版 Tonari 0.2.6 で上記の再現例を追試した。
毎回新しい作業場所と HOME、名前付きパイプ `gate` を用意し、上記の版確認を
先頭に加えた。`trap : CHLD` があると100回中26回は `msg` を受け取れず、
期待する `0/msg/0/7` に対して `1//141/7` となった。末尾の printf は成功するため、
本文と両方の wait の結果を照合する。トラップだけを除くと100回とも成功した。
交互に実行した GNU Bash 5.3.20 でも同じ失敗が8回、1秒での打ち切りが5回あり、
期待した出力の87回のうち4回はトラップの警告を伴った。今回の原因は未確認。

## 2026-12-18 · Two-column picker check / 2列の候補の確認

On macOS arm64 with pyte, 223cc65 and 89d08ce rendered the same 80×24
screen after deleting the combining kana filter. The test expected only
`»apple` on the row. The second column correctly contained banana at
offset 12. Check both candidates, the edited command and the filter caret
together with `python3 tests/review_whole_editor.py "$release" /opt/homebrew/bin/bash`.

macOS arm64 の pyte で結合文字を含むかなのフィルターを消すと、両版とも
80×24 の同じ行に2候補を表示した。試験が先頭の候補しか想定せず停止したため、
12桁目（0起算）の banana も含め、入力行とフィルターのカーソルを同時に検査する。
上記コマンドで確認できる。

## 2026-12-17 · Empty suffix witness / 空の末尾の照合

On macOS arm64, en_US.UTF-8, `tests/compat/nocasematch.bash` unexpectedly
differed from the historical 572-line match with GNU Bash. Tonari 0.2.5
(`/tmp/tndraw.5fBu/unifold`, d085068, BASH_VERSION 5.2.0(1)-tonari)
and eb5a75a agree on every line. Five lines differ from Bash 5.3.20.
`shopt -s extglob nocasematch; p='@(|q)'; s=A; echo "${s/%$p/[&]}"`
reproduces A[] vs A. This follows the [empty alternative rule](compatibility.md)
in Tonari. The empty alternative consumes zero characters at the end.

上記の照合で従来の572行一致とは異なり、GNU Bash 5.3.20 と5行の差が出た。
上記の入力で再現し、Tonari の変更前後では全行が一致した。空の選択肢は末尾で
0文字に一致するので、Tonari では A の後に [] が付く。この挙動を維持する。

## 2026-12-17 · Overlapping literal searches / 重なる検索開始位置

On eb5a75a with `nocasematch`, searching 2N copies of 雪 for N copies
followed by z retried N matched scalars at each of the first N positions.
One emoji also moved an otherwise ASCII subject onto this path.
After four failed probes, `word::replace::folded_starts` now reuses matched
prefixes with Knuth–Morris–Pratt failure links. It walks back only over
complete, disjoint hits to recover the original bytes for `&`. Temporary
storage scales with the pattern. The first prototype also prepared the
table on dense hits and tiny array values. Count failed probes only and
skip setup when even four pattern bytes per remaining input byte cannot
fit. See [native controls and commands](benchmarks.md#unicode-literal)
and `test_unicode_literal_replacement` in `tests/shell.py`.

eb5a75a で `nocasematch` を有効にし、雪を 2N 個並べた文字列から雪 N 個と
末尾の z を探すと、先頭 N か所で毎回 N 文字を比較し直した。ASCII の末尾に
絵文字が1つあるだけでもこの経路を通る。4回の照合失敗後は KMP 法で一致した
接頭辞の情報を再利用する。置換時の `&` には元の表記が必要なので、一致した
範囲だけ文字数をさかのぼる。各範囲は重ならず、作業領域は検索語の長さに比例する。
試作版では連続して一致する場合や短い配列要素でも表を作っていた。失敗だけを
数え、残りの入力バイト数の4倍を超える検索語では表を作らない。
[実測と再現手順](benchmarks.md#unicode-literal)と上記の回帰試験で確認できる。

## 2026-12-17 · Picker QA frames / ピッカーの画面判定

The QA fixture failed even on 8f770be without launching a shell.
With pyte 0.8.2 on macOS arm64, the real 80×24 PTY put apple, berry
and 雪 山 on one row at columns 1, 11 and 21 including selection marks.
The oracle expected three rows and timed out before checking argv.
At 48×2 only the preview and filter remain. Keep exact frame and caret
checks at both sizes. Run
`TONARI_QA_BINARY="$release" python3 -m unittest discover -s tests/compat -p test_qwen_cases.py`
with pyte installed to include the PTY cases.

8f770be でもシェルを起動しない QA テストが失敗した。macOS arm64 と
pyte 0.8.2 で確認すると、80×24 では選択記号を含む3候補の開始位置は同じ行の
1、11、21列だった。判定側は縦3行を待ち続け、確定した引数の検査まで進まなかった。
48×2 では入力行とフィルターだけが残る。上記コマンドで両サイズの表示と
カーソル位置、確定した引数を検査する。

## 2026-12-17 · Scalar bounds and literal substitution / 部分文字列の境界と文字列置換

[Native comparisons and commands / 実測と再現手順](benchmarks.md#scalar-reuse).

Tonari 0.2.5 at 25a94d0 (/tmp/tndraw.5fBu/final, macOS arm64)
evaluated the length in `set -- abc; i=0; echo "${1:9:i++}" "$i"`
and printed 1 instead of 0. GNU Bash 5.3.20 checks the offset first.
Reproduced for offsets past either end. At 4ab23b8 the dynamic case
passed but `set --; echo "<${2:0:-1}>"` still raised a negative length
error. The constant path had collapsed an absent subject into an empty
one. Resolve the subject once before evaluating expressions that may
modify it. An absent subject skips both bounds unless nounset requires
an error. An explicitly empty subject still checks the length.

On large stored strings, a known character count lets either end locate
the same cut. Small prefixes can use the requested bytes alone. Count
UTF-8 lead bytes independently in each mixed block, including characters
split at byte 1024. See `cargo test --locked substring_boundaries` and
`tests/shell.py -k slice`. Check assignment, quoted expansion, append,
shift and changes through a nameref.

macOS arm64 の Tonari 0.2.5（25a94d0、/tmp/tndraw.5fBu/final）では上の
位置引数の例で範囲外でも長さ式を評価し、GNU Bash 5.3.20 の 0 に対し 1 を
出力した。両端で再現した。4ab23b8 でも定数の場合は未設定と空文字列を同一視し、
負の長さのエラーになった。副作用を持つ式より先に対象を一度だけ取り出す。
未設定なら nounset によるエラーを除き両方の式を省く。空文字列では長さを検査する。

長い文字列の文字数が分かる場合は近い端から境界を探す。短い接頭辞なら全体を
数えない。1024バイト境界に文字がまたがっても UTF-8 の先頭バイトを各区間で
数えればよい。上記試験で代入、引用、追記、shift、名前参照を確認できる。

The general literal path already had a reusable finder. The existing
destination path rebuilt a search at every match. Use the same writer
and keep the destination buffer, but do not preallocate a full copy
when shrinking. At b531af5 a 1 MiB source could leave nearly 1 MiB in an
empty variable. The capacity assertion and sparse control at 2703281
cover this (`cargo test --locked deleting_all_matches`). On a miss an
ampersand template needs no rendering. With long folded ASCII patterns,
a leading-byte search compared most of a failing pattern at each offset.
Retain the original bytes for matched text. See
`test_reused_literal_assignment_and_long_folded_matches` and
`test_literal_replacement_with_adjacent_and_separated_matches`.

通常の置換で検索に使う処理を既存変数への代入でも再利用し、一致のたびに
検索を準備し直す処理を省いた。b531af5 では 1 MiB の全削除後にほぼ 1 MiB が
空変数に残り得た。2703281 では縮小時の一括確保をやめ、全削除と1文字だけの
削除の両方を確認した。不一致時は & の展開を省く。長い ASCII パターンで
大小文字を無視するときは、各位置から同じ接頭辞を比較し直す処理を避け、
一致した文字列には元の表記を使う。

At 2703281, lowercasing a full 64 KiB subject for a long ASCII pattern
regressed both a hit at byte zero and an absent first byte. At fb742e6,
try up to four first-byte positions directly. Only fold when another
candidate exists. Restart the non-overlapping search from the beginning
and suppress already consumed matches. Test the overlap with 100 zeros
and a 33-zero pattern. The output is XXX0.

2703281 では長い ASCII パターンのために 64 KiB 全体を小文字にすると、
先頭一致と先頭バイトがない場合がともに遅くなった。fb742e6 では最初の
4候補を直接調べ、さらに候補があれば小文字に変換する。重なりの規則を保つ
ため先頭から検索し、処理済みの一致を省く。0 が100個の入力で33個の 0 を
X に置換すると XXX0 になる。

A printf variable target with repeated %s fields needs no numeric
operand scan. Concatenating into a temporary String hurt the two-word
case at eb76721. Use the same output buffer as other formats and keep
the first-NUL and UTF-8 checks before assignment. A variable's dynamic
setter can change its metadata, so reuse the pre-write lookup only for
ordinary bindings. Single-line traps can reuse the newline check. Keep
the parser options and source equality checks on cache hits.

printf の変数代入で %s を繰り返す場合は数値引数の確認を省く。eb76721 で
一時文字列に連結すると2引数の場合に遅くなったので、通常の出力バッファを
使い、最初の NUL と UTF-8 の検査を残した。動的変数は設定時に属性が変化
し得るため、書き込み前の参照結果は通常の変数だけで再利用する。トラップは
改行判定を再利用し、解析オプションとソースの照合は残す。

Independent reviews covered scalar counts and callers at 4ab23b8 and
1e84e6c, literal replacement at b531af5 and 2703281, printf, assignments
and traps at eb76721, then the revised probes and buffer at fb742e6.
A final check for repeated calls within ten source lines left mainly
exclusive branches, small flag tests, lookups in different tables or
checks after mutation. For example, assignment still reads case flags
again after a dynamic setter. The two finds in simple trimming serve
different arms. These checks do not rule out costs in other workloads.

独立レビューは部分文字列、置換、printf、代入、トラップと修正差分を対象にした。
最後に10行以内の同じ呼び出しを再確認した。別分岐、軽いフラグ検査、別の表の
参照や変更後の再確認が主に残った。動的変数の設定後は属性を再取得し、文字列の
切り詰めでは別々の分岐に検索がある。別の負荷での改善余地は残る。

## 2026-12-17 · Filter order and history blocks / 絞り込み順と履歴の走査

[Native trials / 実測](benchmarks.md#sibling-rank).
On macOS arm64, Tonari 0.2.5 at 44c92a9 (/tmp/tndraw.5fBu/reuse2)
repeatedly passed ./aa/ instead of ./aa!33 for the 33rd result after
Tab, Ctrl-S and a in the C locale. The preview added an exact entry
outside its sorted page. Expansion treated it as part of that page.
Keep exact promotion for the empty filter and restore the extra entry
to generator order for ties. In the first fix (2ec578f, target/debug/tonari),
opening the picker before filtering on !33 still displayed aa!33/ because
the cached mark stayed at index 32. Invalidate marks beyond the sorted
page. See tests/shell.py with -k restores_exact and -k filters_sibling.

macOS arm64 の Tonari 0.2.5（44c92a9、/tmp/tndraw.5fBu/reuse2）で
C ロケールの Tab、Ctrl-S、a の後に33番目を選ぶと、./aa!33 の代わりに
./aa/ が渡る現象を再現した。先頭ページの外から追加した完全一致を展開後も
ページ内として扱っていた。空の検索では先頭に出し、絞り込みの同順位では
生成順に戻す。初回修正（2ec578f、target/debug/tonari）では先にピッカーを
開いて !33 で絞ると aa!33/ と表示された。移動前の位置に残った属性を再利用
しないよう、先頭ページを超えた分を破棄する。上記の端末試験で確認できる。

The same release passed am instead of amber after Tab when a saved
argument started exactly 262,144 bytes from EOF. Reproduced with
`test_project_argument_starting_exactly_at_window_boundary`. Read one
preceding byte to distinguish that complete record from a fragment.
Search whole blocks before splitting rows. Only skip a block if it has
neither the literal nor quotes or escapes. Align to newlines and poll
input even when skipping. See `cargo test --locked history::arguments`.

同じ版で末尾からちょうど262,144バイトの位置に始まる保存行を使うと、Tab 後に
amber が渡らず am のままだった。上記のテストで再現した。直前の1バイトで
完全な行か断片かを判定する。改行で区切った範囲に検索語も引用符もエスケープも
ない場合は行ごとの処理を省く。読み飛ばすときも入力確認を続ける。

At 74813d2, independent reviews checked both callers of expand_preview
and both journal read paths. Reran the picker and project argument
reproductions. For an additional PTY comparison against 44c92a9, create
item/ and files item-日本, item-枝, ix-日, ix-枝, item-早朝, ix-朝 and
item-file under 親/枝/. Type pick 親/枝/i, Tab, Ctrl-S, then one of 親,
枝, /枝/i, 日, item, 朝, ix-, 枝/ix or file and accept twice. Toggle
directory marks and case folding independently. Include ITEM and FILE
when folding. All 40 accepted argument lists matched the base.

74813d2 の独立レビューで展開の呼び出し元と履歴のメモリ・ファイル両経路を
確認し、端末で再現試験を行った。さらに上記の日本語パスで記号表示と大小文字の
設定を切り替え、40通りすべてで確定した引数が 44c92a9 と一致した。

At 8539319 check quotes before searching an entire block and defer
the project walk until another directory needs it. Dense quotes limit
the benefit and still incur a small cost. Incremental review found no
remaining issue. The 40 PTY cases also passed on the final release.

8539319 では範囲全体の逆検索より先に引用符を調べる。プロジェクトの探索は
別のディレクトリとの比較が必要な場合に限る。引用符が多いと小さな負担は残る。
差分レビューの指摘はなく、最終配布用ビルドでも端末40例が一致した。

## 2026-12-17 · Reuse in history and completion / 履歴・補完での再利用

[Native trials and commands / 実測・再現手順](benchmarks.md#completion-reuse).
The editor can lend argument completion the last 256 KiB when the open
file still matches the window stamp and every requested byte is present.
A matching stamp alone is insufficient after interrupted preparation.
Clip partial rows on both paths. Still resolve the current directory and
check paths for each request. The byte prefilter must admit quotes and
escapes even when the only literal occurrence is in the directory field.
See `cargo test --locked history::arguments` and `tests/shell.py` with
`-k project_argument -k history_argument`. The rotation witness changes
amber to green in a file of the same length between the hint and Tab.
Also append a different option before the next Tab.

A single rank is already in generator order. Read the matching indices
directly and create rank buckets on the first rank change, including the
earlier matches. This avoids a second vector without rescanning on
refinement. Test `-k picker_one_rank -k picker_filter_correction`. Compare
`pick` with aaab, aab, caab and other. Filter by b, prepend aa, cause a
miss, undo the miss, then move down. The exact aab precedes aaab and
Enter must pass aaab. Keep the existing bounded query copy in Ctrl-R.
The prepared-search trial saved repeated construction but added retained
data without a reliable interactive gain.

履歴引数補完は、開いたファイルの識別情報などが一致し、必要な末尾最大256 KiBを
すべて保持している場合に既読範囲を借りる。中断時には一致しても読みかけの場合が
ある。前後の不完全な行は除外し、ディレクトリとパスは毎回確認する。引用・エスケープで
分割された単語は、検索語がディレクトリ欄だけに現れる場合も解析対象に残す。
上記試験ではヒント表示後の同じ長さのファイルへの差し替えと、別のオプションの
外部追記について Tab の結果を確認する。

同じ順位だけなら一致した候補番号を直接使う。別の順位が初めて出た時点で、それまでの
一致も含めて順位別に分ける。先頭への追加、0件からの復元、確定後の引数は上記の
試験で確認する。Ctrl-R の検索準備の保持は速度差が安定しないため見送った。

Independent review closed at f0ff7d8. The rotation and append test and
the benchmark with separate argument checks passed.
f0ff7d8 で差分レビューを完了し、履歴の交換・追記と引数境界の検証が通った。

## 2026-12-17 · Reusing reads and shifting cells / 再読の削減と文字の移動

[Native results / 実測](benchmarks.md#shift-read) supersede the 16 KiB
initial read in the earlier redraw trials. On a history window miss,
`Filter::fill` can serve the first hit and following pages from one read,
as in the head-buffer check in [less](https://github.com/gwsw/less/blob/master/ch.c).
Remember the start only after a complete read. Limit the slice to the
unvisited prefix. A partial record at the boundary still needs an earlier
read. Use `-k history_resume_uncached -k history_fragment` in tests/shell.py
to check an external append, a 150 kB row and unfinished records.

Like [tmux](https://github.com/tmux/tmux/blob/master/tty.c), restrict
ICH/DCH to terminals where we expect cell shifts. Use the xterm, screen
and tmux names with or without the -256color suffix. Only shift one
printable ASCII cell on an unwrapped line with a plain prompt and no styled
suffix before or after the edit. Repaint if the syntax changes. Test with
`-k middle_shift -k middle_quoted -k replay_middle`. In the pyte 0.8.2
model from tools/ci/whole-editor.py, compare the top four rows including
attributes and caret after typing `echo abc` followed by end, 40 x's,
a quoted word, Japanese text or $USER. Move back over that suffix, insert
two letters, Backspace, Ctrl-D and repeat around Home and End. With
highlighting on/off and 36/80 columns, 300 snapshots agreed. Real
terminal implementations beyond the model were not checked individually.

The direct picker assembly trial saved a copy but had no consistent
effect on movement through a PTY. Retain the original code. Check
`tools/bench_plan.py --move --suffix 4096` for the selected word and
remaining argument. Independent review closed at 81cbb50. Split PTY reads could
charge Readline's Ctrl-L cursor restoration to Backspace. Drain the full
sequence before timing. Force one-byte reads to verify both Bash erase
counts stay at 60 B per 12 keys.

前回の初回16 KiB読み込みを見直した。履歴キャッシュ外では4 KiBから始め、
読み切ったバッファだけを使い回す。既読部分を除き、行頭が欠ける場合は前の
範囲を読み直す。上記テストで外部追記、長い行、未完の行を確認した。

xterm・screen・tmux と各 -256color で、単純なプロンプト、折り返しのない
印字可能 ASCII 1行、編集前後とも後半に装飾がない場合に限り、1文字の
挿入・削除に端末命令を使う。色の有無と幅を変えた端末モデルで300時点の
文字・属性・カーソルが一致した。各端末の実機では未検証。補完の仮入力を
直接組み立てる案は速度差が安定せず不採用。独立レビューで見つかった
Ctrl-L 後の計測誤差を修正し、1バイトずつ受信しても Bash の後退削除12回が
60バイトになることを確認した。

## 2026-12-17 · Work per visible frame / 画面更新ごとの処理

[Measurements / 実測](benchmarks.md#editor-damage) on native macOS arm64.
At e718e4d a stable completion page resolves no filenames again and visits
at most two cells instead of walking up to 32 twice. It jumps to the
footer only when the page is already present. History moves erase the old
marker and repaint the selected entry, preserving the header. A single
printable ASCII line can repaint from an insertion if the prefix styles
match. Wrapped lines, complex prompts and Unicode keep full layout.

Completion already checks for input every 128 candidates. In the history
picker, a literal query extension can only remove matches from the scanned
prefix. Keep at most 32 hits for refinement and remember queries up to
1,024 bytes. Resume the existing cursor for more hits. Rewind on widening.
Skip progress frames for complete retained pages. An uncached recent page
starts with 16 KiB and scans older blocks at 128 KiB. Run
`tests/shell.py` with `-k middle_insert -k page_refine -k history_fragment`.
Check the initial page, movement, zero hits, widening, page crossings,
cancellation and executed arguments.

同一ページ内の補完移動では最大32件を二度たどる処理を省き、変更する最大2件と
フッターに直接移動する。履歴では旧選択印を消して新しい選択行だけを書き直す。
行途中の挿入は、印字可能な ASCII 1行で前半の色が変わらないときだけ部分更新する。
折り返しや日本語、複雑なプロンプトは従来の描画を使う。

補完には既に128件ごとの入力確認がある。履歴検索語の末尾への追加入力では
既読範囲の候補が増えないため、最大32件を絞って続きから読む。保持する検索語は
1,024バイトまでとし、条件が広がると先頭から検索する。表示分が揃えば途中経過は
描かない。キャッシュ外の読み込みは直近16 KiBから始め、以後は128 KiBを使う。
上記テストで該当なしからの復元、ページ移動、取消と実引数を再確認できる。

For a screen check, use the PTY and pyte model in
`tools/ci/whole-editor.py` at 80×24, 36×6 and 120×30. Compare the visible
characters and caret after each key packet, allowing 25 ms of quiet.
With 70 `name-NN` choices, use Tab, Shift-Tab, arrows and page keys.
With 32 `echo pick-NN 桜` records, use Ctrl-R, `pick-`, Tab, nine Down,
four Up, `02x`, Backspace, Down and Ctrl-G. Also insert text, quotes
and 桜 before the end of `echo helloend`. All 207 snapshots agreed
between 8f770be and e718e4d. This comparison does not check color.

上記3サイズで補完70件の移動、履歴32件の絞り込み・取消、英字・引用符・桜の
途中挿入を比較した。色を除く表示文字とカーソル位置は計207時点で一致した。

Independent review found a stale prefix on 0.2.5 c7f5d42
(`/tmp/tndraw.5fBu/next`). With highlighting off, bind Ctrl-T to
`\t\C-hAZ\C-hB`, type `zzzzfoo`, Ctrl-B three times, then Ctrl-T.
The display showed `zzzzBfoo` until Ctrl-L revealed `zzzABfoo`. Replay
skips paints so matching columns do not guarantee equal prefixes. Reproduced
and fixed in e718e4d. Only ordinary text dispatch can request a partial
insert. Replay, traps and resizes invalidate it. Use `-k replay_middle`
and `-k picker_marker` for the adjacent-row CRLF and marker widths in five
locale/override combinations. Independent review closed at 9173876 after
the Bash 3.2 and 5.3 command-output witness passed. An independent source
read also suggested that resizing while ranking a queued completion could
lose a pending action. This is an unverified pre-existing hypothesis about
the interrupted ranking loop, outside the redraw changes.

独立レビューで上記の再生操作を確認した。c7f5d42 では描画を省いた間に同じ列の
手前の文字が変わり、実際は `zzzABfoo` なのに `zzzzBfoo` と見えていた。
e718e4d で通常入力だけを部分更新の対象にし、再生・トラップ・サイズ変更後には
使わない。隣接行への移動は CRLF を使い、5条件の選択印も確認した。Bash 3.2 と
5.3 で実行結果を照合し、9173876 で再レビューを完了した。別途、補完の順位計算中に
端末サイズを変えると保留中のキー操作を失う可能性が挙がった。従来の中断処理に
関する未再現の仮説で、今回の描画変更の対象外。

## 2026-12-17 · Long hint timing probe / 長いヒントの計測

With the native 8f770be release copied to `/tmp/tndraw.5fBu/base`,
`tools/bench_history_fields.py --entries 10000 --runs 1` (base and
`target/debug/tonari`) timed out once on Alt-F after typing ` save long-`.
The probe expected the full prefix followed immediately by the dim suffix.
The captured tail ended at the prefix after a viewport redraw. Cause and
reproducibility initially unconfirmed. The picker measurements also require
Tab after Ctrl-R and the query to open the list.

同日の上記比較で ` save long-` の後の Alt-F が一度タイムアウトした。
計測側は補った全文の直後に薄い表示を期待したが、取得した末尾は再描画後の
接頭辞だった。記録時点で原因・再現性は未確認。履歴一覧の計測には
Ctrl-R と検索語に続く Tab も必要。

Confirmed on 0.2.5 at 8f770be and the prototype. With 4,096 trailing
words the viewport ends in an ellipsis. Enter passed `long-` both immediately
and after waiting. `Screen::window_frame` deliberately disables acceptance
of clipped hints. Use 128 trailing words to time a visible acceptance.
The old long-hint numbers used a different workload.

0.2.5 の 8f770be と試作版で再現。後続4,096語では末尾が省略され、待ってからでも
実引数は `long-` だった。画面に収まらない候補の採用を防ぐ仕様を確認したので、
採用時間の測定は後続128語に変更した。旧測定と直接比較しない。

## 2026-12-17 · Replay admission and replacement / 再実行の記録と置換

At 0ce2664 the admission decision also selected the evaluator. In a private
interactive session with ignorespace, an excluded fc editor returning
`echo !!` after `echo old` printed literal exclamation marks. A second fc
on the same input line also lost its replacement slot. At 9fad0c4, edited
input always follows the parser's replay path. Exclusion controls recording,
including print-only expansion. Keep the last slot with its directory and
status until the enclosing line finishes. Composite HISTIGNORE patterns need
the actual previous command. Read the retained window on that path and
keep the bounded tail probe for standalone `&`.

Recheck with `tests/shell.py` filters `-k history_excluded_editor -k history_replay_boundaries
-k history_ignore_previous`. Independent review closed at 9fad0c4.
[Native comparison / 実測](benchmarks.md#pr101-replay)

0ce2664 では履歴対象外の fc が別の評価経路を通り、上記の入力で感嘆符が展開されなかった。
同じ入力行で次の fc が置換する対象も失われた。9fad0c4 では編集結果の解析経路を統一し、
表示専用の展開も含めて履歴への記録だけを制御する。末尾の行と実行時の場所・終了状態を
外側の入力が完了するまで保つ。HISTIGNORE の複合パターンでは前の入力そのものを使うため
保持範囲を読み、単独の `&` は末尾だけを調べる。上記テストと独立レビューで確認した。

## 2026-12-17 · Edited commands and surviving rows / 編集したコマンドと残存行

[PTY results / 端末実測](benchmarks.md#edited-history-20261217) ·
[Compatibility / 互換性](compatibility.md#edited-history-20261217)

Update to the observations below. At 9d7222a, edited text was inserted as
one command or preloaded by physical line. A builtin could see future inputs,
and erasedups could make the recorded count exceed the surviving rows.
90a7725 uses the existing parser to admit edits as they are consumed and removes
the fc invocation before the editor runs. At 63a3c55 the review found that
comments and failing units were skipped and a surviving prefix could inherit
the previous status and a changed working directory. With cmdhist off, try
`if true; then`, `cd /; false; history -s newer`, `fi` on separate lines in
`target/debug/tonari`. The prefix should have the original directory and
status 0. 864e6e0 tracks affected rows through the outer submission, excluding
imports, and handles history expansion, comments and failed units. A replay
does not read commands past a syntax error or exit.

Journal each physical row separately under one lock per block. Bound the
encoding buffer by flushing between records at 64 KiB, and update trailing
imports once. At 2,048 rows the old loop visited 2,096,128 later slots even
without imports. On write failure roll back to the previous complete boundary.
Run `tests/shell.py` with `-k history_replay -k history_replacement -k history_large_replay`
for the submitted rows, resulting journal and metadata.

下記の別件を更新。9d7222a は編集結果を1件にまとめるか、全行を先に登録していた。
後のコマンドが先に見え、erasedups で消えた分だけ過去の行まで再保存していた。
90a7725 は編集前に fc を取り除き、既存のパーサーが読み終えた単位で登録する。
63a3c55 のレビューでコメント・構文エラーの記録漏れと、上記入力の先頭部分に
移動後の場所と直前の失敗状態が付く問題を確認。864e6e0 では置換時に対象行を
追跡し、取込行を除いて元の入力の実行場所と終了状態で保存する。履歴展開と
コメント・構文エラーも扱い、終了や構文エラーより後の未実行分は記録しない。

各行の形式は維持し、ブロック単位でロックする。64 KiB に達したら行間で書き出し、
後続の取込行の位置更新を1回にした。従来は2,048行で後続を延べ2,096,128回
確認していた。書込失敗時は直前の完結行まで戻す。上記の回帰試験で確認する。

At 864e6e0 a replacement inside the edited block could remain pending until
all edits ended. In `target/debug/tonari +O cmdhist -i`, edit to a block with
`history -s newer` followed by separate `cd /` and `false` commands. The
block incorrectly inherited status 1. A later `set +o history` or HISTSIZE=2
could instead lose rows. 89afcfc checks who owns the pending block on entry
to each unit. All three `test_history_replacement_inside_replay` cases pass.
The independent review closed at 89afcfc.

864e6e0 では編集入力内の置換が後続の別コマンドまで保留され、上記の例で
成功したブロックに終了状態1が付いた。履歴無効化や上限変更によっては保存が
漏れた。89afcfc で各実行単位の開始時に保存の担当を判定し、3例とも修正した。
同版で独立レビューを完了。

PTY check, macOS, `target/debug/tonari` 89afcfc (5.2.0(1)-tonari).
After `fc -e : 1 2`, Up, Ctrl-C, `fc -s`, a probe initially reported
an empty response. The next read contained the expected echo bb. The driver
matched a redraw of PS1 before the next input cycle. Waiting for bracketed
paste enable plus PS1 passed with new and saved history after changing
directory, including Bash 5.3.20. No shell data loss reproduced.

上記端末試験で最初は fc -s の出力が空に見えたが、次の読込に echo bb があった。
試験側が Ctrl-C 後の再描画を次の入力開始と誤認していた。ブラケットペースト開始と
プロンプトを組で待つと、新規・保存済み履歴で場所を変えた後も両シェルで成功した。

## 2026-12-17 · History replay and deletion / 履歴の再実行と削除

[Native timings / 実測](benchmarks.md#history-replay-20261217) ·
[Bash witnesses / Bash との照合](compatibility.md#history-replay-20261217)

Update to the two observations below. At 4c00cfc the input loop skipped both
persistence and cleanup for an excluded command, but interactive fc still created
a replacement entry. Execute the replay without allocating a replacement when
there is no current entry. This keeps excluded text out of subsequent recall.
When deleting rows, transform both ends of the current range. Tracking only its
last index could reappend older rows or lose the entire block. At 8313569
a single surviving continuation was rechecked against ignorespace and lost.
3145b05 keeps the original admission decision across deletion and trimming.
Run `tests/shell.py -k history_ignored_fc -k history_delete_current` with the
executable as the first argument.

下記2件の追記。4c00cfc では履歴対象外の入力に保存・後処理がない一方、fc が
置換用の履歴を作っていた。対話時に置換対象がなければ実行だけを行う。
また、削除時に現在の入力の末尾だけを追うと、過去の行を再保存したり入力全体を
失ったりするため、両端を更新する。8313569 では継続行だけが1行残ると ignorespace
で除外されていた。3145b05 では削除・上限による切り詰めの後も入力時の判定を保つ。
上記の回帰試験で表示と保存結果を確認する。

Separate pre-existing observations, macOS, `/tmp/tnfc.p6LK/old` (4c00cfc)
and `target/debug/tonari` (3145b05), piped `--noprofile --norc -i`.
With `+O cmdhist`, enter `echo before`, `if true; then`,
`history -d -1; history -s replacement`, `fi` on separate lines.
The visible opener is missing from the private journal, also with
`fc -s before=after echo` in place of `history -s replacement`.
With default cmdhist, `echo aa`, `echo bb`, `fc -e : 1 2` replays both
but records one combined event where Bash 5.3.20 records two.
Causes not independently confirmed. A separate scaling concern is that
mark_journaled revisits later memory-only rows after each append of a large
block. No timing conclusion for that path here.

別件。上記の両版で再現。cmdhist 無効で末尾削除と履歴置換を同じ行で続けると、
表示には残る if の開始行が保存されない。既定設定で fc の編集で2件を再実行すると、
Bash の2件に対し1件にまとめて記録する。原因は未確定。大きな入力の保存中に
mark_journaled が後続行を繰り返し処理する点も別途計測が必要。

## 2026-12-17 · Duplicate checks before recall / 初回の履歴参照前の重複判定

[Native PTY results / 端末での実測](benchmarks.md#history-duplicates-20261217)

Update to the observation at e5b1cf1 below. At 3866a87 the first admission check
only saw local commands. A prior recall could change the result. Compare the last
complete startup record for ignoredups, ignoreboth and HISTIGNORE's standalone
`&`. Fall back to the normal decoder for long or malformed tails. A match keeps
one private descriptor until import, clear or exit so renaming the journal cannot
undo that decision. Reads use explicit offsets even in a subshell. This protects
against rename, not in-place replacement of bytes in the same inode.

For erasedups, import the retained window before inserting. When several records
match, compact commands, timestamps and write state together, checking actual text
even on hash hits. With cmdhist off, testing continuations independently could
delete a prior line of the same block and write an unrelated command again.
Test the first line and retain the continuations. Run `tests/shell.py` with
`-k startup_history_duplicate` for Bash witnesses, rotation and malformed input.

下記 e5b1cf1 の記録を更新。3866a87 では最初の重複判定がセッション内の入力しか見ず、
先に履歴を呼び出したかで結果が変わった。ignoredups、ignoreboth、HISTIGNORE の単独の
`&` では起動時の末尾を比較し、長い行や不正な行なら通常の読込に戻す。一致時には
読込・消去・終了まで専用の記述子を1本保持し、改名後も同じ履歴を参照する。子でも
読込位置を明示する。同じ inode 内での上書きまでは保護しない。

erasedups は保持範囲を先に読み、同じ行が複数あれば本文も照合して時刻・書込状態ごと
一巡で詰める。cmdhist 無効時に継続行にも削除を適用すると、同じ入力内の行が消え、
無関係な履歴まで再保存されていた。先頭行で判定し、継続行を残す。上記テストで
Bash との照合、改名、不正な末尾を確認する。

Separate observations on macOS, reproduced with `/tmp/tndup.7RIg/old` (3866a87)
and `target/debug/tonari` (86a3f4e), piped `--noprofile --norc +O cmdhist -i`.
With ignorespace and empty history, `echo before`, ` fc -s`, ` history` execute
twice but list two entries instead of GNU Bash 5.3.20's one. With one saved
`echo saved`, empty HISTCONTROL and separate lines `if true; then`, `history -d 2`,
`fi`, `history`, `exit`, both list the saved command once but Tonari persists it
twice. Causes unconfirmed. These predate the startup fix.

別件。上記両版でパイプ入力により再現。ignorespace で空の履歴から空白付きの
`fc -s` を実行すると、実行は2回でよいが履歴は Bash の1件に対し2件。保存1件、
重複設定なしで上記の複数行入力中に `history -d 2` を実行すると、表示は1件でも
保存済みコマンドが再び書かれる。どちらも修正前からあり原因未確認。

## 2026-12-17 · Event numbers outside HISTSIZE / 保持範囲外の履歴と番号

[Native PTY comparison / 端末での実測](benchmarks.md#history-count-20261217)

Update to the two separate observations below. At 8efcd4e the startup reader discarded the
number of older valid commands. With five saved commands and HISTSIZE=3, event 4 could delete
the current command instead of the fourth saved command. Use the same base for listing,
absolute expansion, fc and deletion. Count short prefixes on load. For larger prefixes,
keep a private descriptor until the first absolute request and use positional reads so a
rename or a child sharing the file offset cannot redirect the count. Reject absolute
deletion if truncation prevents counting. A fork before the parent fills the cache can
still count in each child. Reading HISTCMD before recall counts the snapshot on demand.
A disabled history starts at zero.

The private incremental importer now uses the same reader as startup. Skip invalid complete
rows, advance past their bytes and leave incomplete rows for a later read. Keep plain
file errors distinct. Test with `tests/shell.py` filters `-k startup_event -k history_cold_prefix
-k history_event_count -k history_zero_capacity -k incremental_import_skips`.

下記の別件2件を更新。8efcd4e では保持範囲より古い有効な履歴の件数を失い、保存5件、
上限3件で4番を削除すると現在の入力を消すことがあった。表示、番号指定の展開、fc、削除で
起点を統一した。短い範囲は読込時に数える。長い範囲では最初の番号参照まで専用の記述子を
保持し、ファイル名変更や子プロセスの読み取り位置に左右されないよう位置指定で読む。
切り詰めで件数を確定できない場合は番号指定の削除を止める。親で件数を確定する前に
fork すると、子ごとに再計算する場合がある。HISTCMD の先行参照時は必要な時点で数える。
上限0での起動は0番とする。

共有履歴の追加読込は起動時と同じ処理を使い、不正な完結行のバイトを読み飛ばして
未完の行だけを次回に残す。通常ファイルのエラー処理は維持した。上記の端末テストで検証する。

Separate pre-existing observation from the macOS debug review (target/debug/tonari,
e5b1cf1). Six saved `echo N` rows, HISTSIZE=4, HISTCONTROL=ignoredups and a plain prompt,
then `echo 6` followed by `echo $HISTCMD`, produced 8 instead of Bash 5.3.20's 7.
A numbered prompt gave 7. A sibling erasedups probe also retained a duplicate. The order
of duplicate checks and lazy loading needs separate investigation.
別件として、保存6件、上限4件、ignoredups で最後の echo 6 を再入力した後の HISTCMD は
通常プロンプトで8、番号付きプロンプトと Bash では7。erasedups でも重複が残った。
重複判定と遅延読込の順序は別途確認が必要。

## 2026-12-17 · Startup journal fixes / 起動時の履歴の修正

[Measurements / 実測](benchmarks.md#journal-recovery-20261217)

The December 16 numbering and repair cases reproduced on 523cd33. The lazy import
subtracted live rows before loading, bypassing the normal eviction that advances
the base. It also treated physical lines as valid entries and saved the raw length
of a journal that the writer could shorten. Snapshot the last complete newline,
backfill missing valid rows in bounded blocks and trim the combined list. Apply
the old limit before changing or unsetting HISTSIZE. Check with
`REFERENCE_BASH=/opt/homebrew/bin/bash python3.14 tests/shell.py "$NEW" -k test_startup_history_`.
The PTY waits for an explicit completion marker after cancellation because a prompt
redraw can precede the command's output.

12月16日に記録した番号と末尾修復の問題を 523cd33 で再現。遅延読込時に現在の行数を
先に引いたため、通常の追い出しで起点番号が進まなかった。また、不正な行を件数に含め、
書き込み時に短くなるファイルの長さを保存していた。最後の改行までを起動時の対象とし、
不足分を前のブロックから補い、結合後に件数制限を適用する。HISTSIZE の変更・解除前にも
元の上限を適用する。取消後のプロンプト再描画と実行完了を区別するため、上記の端末試験では
完了を示す出力を待つ。

Separate observations on macOS arm64, `/tmp/tnfix.wvjB/old` (523cd33) and debug
eda635d, private PTYs. With five saved commands and HISTSIZE=3, the first `history`
on eda635d shows the retained commands and input numbered 2–4. Bash 5.3.20 shows
4–6. The private journal counts the startup window. Also, after a successful initial
list, append byte FF, newline and a valid peer record to the journal. Two `history -n`
calls both returned 1 and omitted the peer in both revisions. Expected the later
record to be reachable. The explicit import error policy needs separate review.

別件として、保存5件で HISTSIZE=3 のとき、初回表示の番号は修正後の Tonari で2〜4、
Bash 5.3.20 で4〜6。共有履歴は起動時の保持範囲から数える。また初回表示後に不正な
バイト FF と改行、続けて正常な他端末の行を追記すると、新旧とも history -n が2回とも
終了状態1になり、後続の行を取り込めない。正常な行まで到達できることを期待した。
明示的な追加読込のエラー処理は別件として要確認。

## 2026-12-17 · Reading complete journal records / 履歴の完全な行を読む

[Native PTY measurements and commands / 実測と再現手順](benchmarks.md#journal-read-20261217)

The first `history 3` in a fresh shell loads the saved window. Later deletion, numbering,
recall and edits depend on its state even after file replacement. Keep that behavior.
Share the editor's buffered reader with startup import. Scan for newlines, borrow whole
rows and copy only fragments across buffers. Advance the offset even for invalid complete
records and retry interrupted reads. Test with
`cargo test --locked history` and the saved-history driver. Independent review of
7b26b1c found no regression. Up then Enter preserved quoted arguments across nine
buffer-boundary cases. Reserving vectors from raw line counts did not pay off on M1.

新しいシェルで最初に history 3 を実行すると、保持対象の保存履歴を読み込む。
履歴ファイルの置換後も削除、番号、再呼び出し、編集がこの状態に依存するため維持した。
エディタと初回読み込みで同じ処理を使い、改行を検索してバッファをまたぐ行だけをコピーする。
不正な完結行も読み取り位置に反映し、割り込み時は再試行する。独立レビューで新たな回帰はなく、
バッファ境界9条件で ↑ と Enter による引用引数を確認。行数に基づく領域の事前確保は M1 で見送った。

## 2026-12-16 · Startup journal numbering and incomplete tails / 起動時の履歴番号と未完の末尾

Independent PTY checks on macOS arm64 with `/tmp/tnhist.fEsm/old` (d96fcd6,
`--norc --noprofile -i`, private HOME and XDG_STATE_HOME) exposed pre-existing differences.
Seed three newline-terminated rows `1\t15\t0\t/\techo N` for N=0,1,2. With HISTSIZE=3,
first `history` numbered echo 1 through history as 1–3. Up then Ctrl-C before the
same command produced 2–4, as did Bash 5.3.20 on plain history with either sequence.
First `history -d 2; history` deleted echo 2 directly and echo 1 after recall. Adding a
malformed final row `bad\n` also lost echo 1 on direct display. With HISTSIZE=10,
append a header and 8,192 x bytes without a newline instead. Running `:` before
`history` hid all three saved rows. The complete rows should remain visible.
Suspect startup limits applied after local insertion and the snapshot length check after
tail repair. Causes unconfirmed. Track these baseline issues separately from read throughput.

macOS arm64 で上記の変更前実行ファイルを隔離した端末で検証。履歴3件、HISTSIZE=3 で
最初に history を実行すると番号は1〜3、先に ↑ と Ctrl-C を押すと Bash と同じ2〜4。
history -d 2 の削除対象も echo 2 と echo 1 に分かれた。末尾に不正な行があると直接表示で
echo 1 が消えた。HISTSIZE=10 で末尾に改行なしの長い行を置き、先に : を実行すると、
表示されるはずの保存済み3件がすべて消えた。初回の上限適用順と末尾修復後の長さ判定を
疑っているが原因未確認。読み込み速度の変更とは別の既存課題として記録する。

## 2026-12-16 · Large variable tables / 大量の変数とメモリ

[Measurements and commands / 実測と再現手順](benchmarks.md#scalar-memory-20261216)

The earlier 10k scalar case exceeded Bash on M1. Darwin retained pages from successive hash
table allocations. Use the existing transient allocation scope at large table growth and keep
capacity for reuse. Growth alone slightly slowed 4,096 assignments. A single mutable lookup
and reuse of the process environment miss for a newly created private binding reversed that
cost. Exported bindings still need a separate inheritance check when export is removed.
Check child visibility with `test_scalar_exports_after_variable_table_growth`. Independent
review through a2f8031 also matched Bash with 0, 64 and 1,024 extra bindings.

前回 M1 で Bash よりメモリを使った通常変数1万個のケースでは、表の拡張で不要になった
領域が macOS に残っていた。大きな表を拡張するときに既存の一時割り当て機構を使い、
現在の表の容量は再利用する。この変更だけだと4,096個の作成が少し遅くなったため、
更新時の二重検索を省き、新規の非公開変数では継承元に名前がなかった結果も再利用した。
公開変数は公開解除後に継承元の確認が必要になる。上記のテストで子プロセスからの見え方を
検証し、独立レビューでも追加変数が0、64、1,024個の場合に Bash と一致した。

The [25-case recheck](benchmarks.md#scalar-memory-20261216) on M1 usually favored Tonari.
Separate sourcing bash-completion in a script from interactive login with site definitions.
The footprint ordering reversed between those workloads.
M1 の25種の再測定では多くの場合 Tonari が小さかった。スクリプトから補完を読み込む場合と
サイト定義込みの対話ログインでは大小関係が逆転するため区別する。

## 2026-12-16 · Memory at the next prompt / 次の入力待ちで残るメモリ

[Measurements and commands / 実測と再現手順](benchmarks.md#idle-memory-20261216)

Measure a live shell at the prompt and after dismissal. An empty editor, the shared journal,
a plain history import and loaded site definitions have different owners. Darwin can retain
freed pages of growing vectors. Use the existing transient allocation scope during large history
imports and preview expansion. When the full list has the exact preview prefix and no spelling
rewrites are required, keep the returned vector. Rebuild from the visible rows when the directory
changed their order. Do not shrink the 4 MiB journal search window. Earlier trials delayed old hits.

起動直後と操作を閉じた後を同じプロセスで測る。空のエディタ、共有履歴の先読み、通常形式の履歴読込、
補完定義の保持は別々に扱う。macOS は伸長中に解放した配列のページも保持することがある。大量の履歴読込と
プレビュー展開では既存の一時領域の仕組みを使う。表示済みの先頭候補と全件の先頭が同じで表記を変える必要が
なければ取得結果をそのまま使う。並びが変わった場合は表示済みの順を復元する。共有履歴の先読みは以前の
縮小試験で古い項目の検索が遅くなったため4 MiBを維持した。

### Separate history observation / 別件の履歴調査

Independent review on macOS with `target/debug/tonari` at b15b429 reproduced a short initial
history when a private journal contains malformed records. With HISTSIZE=4, store records for
`echo A`, `echo B`, a line containing only `bad`, and `echo C`. Run `history` interactively.
Expected A, B, C and the current command. Observed B, C and the current command.
`history -c` followed by `history -r` recovers A. The existing initial load counts physical
lines before validating records. This remains open outside the memory change.

macOS の b15b429、`target/debug/tonari` で再現。HISTSIZE=4 で専用履歴に echo A、echo B、
不正な1行 bad、echo C があると、最初の history で期待する A、B、C、実行中のコマンドのうち
A が出ない。history -c と history -r で A が戻る。初回読込では検証前に物理行を数える。
メモリ変更とは別件で未修正。

## 2026-12-16 · Picker redraw / ピッカーの差分描画

[Measurements / 実測](benchmarks.md#picker-redraw-20261216) · [Neovim grid](https://github.com/neovim/neovim/blob/86f6103d35474337aa38a8a0468d5493dc3d645e/src/nvim/grid.c#L766-L817)

Moving the selection changes two cells, including their attributes. Within one picker invocation
remember the previous selection and repaint both cells in full. Keep repainting the draft and footer,
clearing each line to remove stale suffixes. A page change, a wrapped draft, a new candidate set,
filter editing, prompt escapes other than SGR or a fresh picker after resize requires a full frame.
The work still includes visiting up to 32 visible entries and preparing the draft on every move.

選択移動で内容や属性が変わる候補は2件。ピッカー内で前の選択位置だけを覚え、新旧のセルを丸ごと描く。
入力行とフッターは行末の残りを消して毎回描き直す。ページ切替、折り返し、候補集合の変更、絞り込み編集、
色や装飾以外のプロンプト制御、リサイズ後の再開時は全面描画する。最大32件の表示範囲の走査と入力行の
組み立ては毎回行う。

### Open observation / 未解決の観測

On a 1×80 PTY both macOS releases (`/tmp/tnmove.BHlJ/old` at 2422434 and
`/tmp/tnmove.BHlJ/post` at 8d5af6b) reproduce a separate issue. Run
`complete -W 'q00 q01 q02 q03 q04 q05 q06 q07' echo`, type `echo q` and press Tab three times.
The selected draft should stay visible. The unconditional newline before the footer scrolls it
away, leaving [2/8]. Enter still selects q01. Selective repaint is disabled below three rows.

上記の macOS 変更前後の両版で高さ1行・幅80桁にすると再現する別件。上記の補完定義で
`echo q` に Tab 3回。選択した入力行を残したいが、フッター直前の改行で画面外へ流れ
[2/8] の案内だけが残る。Enter は q01 を選択する。3行未満では差分描画を使わない。

## 2026-12-16 · Reusing filter results / 絞り込み結果の再利用

[Source review / 参照実装](performance-plan.md#oss-filter-20261216) · [PTY measurements / 端末計測](benchmarks.md#oss-filter-20261216)

A substring matching a longer query also matches its prefix and suffix. Keep one completed subset
in generator order within the picker (up to 1,024 indices and 256 query bytes). Recheck membership
and rank after a correction. Discard incomplete scans. A required run of two or more ASCII digits
survives case folding, so its absence rules out a mixed name before conversion. Independent review
also found repeated prefix comparisons in Alt-Up. Above 32 ASCII bytes use the same linear substring
search as folded Unicode. The threshold bounds comparisons even when the anchor occurs everywhere.

部分文字列が長い検索語に一致すれば、その先頭・末尾の部分にも一致する。ピッカー内で走査が完了した
結果を生成順に1組だけ保存し（候補番号1,024件、検索語256バイトまで）、訂正後は一致と順位を再計算する。
中断した結果は使わない。連続した ASCII 数字2桁以上は大小変換でも変わらず、含まない候補は変換前に除外できる。
独立レビューで Alt＋↑ の接頭辞の反復比較も判明した。ASCII 検索語が32バイトを超えたら Unicode と同じ
線形の部分文字列探索を使い、同じ文字が続く場合の比較量を抑える。

## 2026-12-16 · Reverse paging and repeated fields / 逆順のページ移動と繰り返し書式

[Native trials and controls](benchmarks.md#reverse-fields-20261216)

A filename callback can supply a literal trailing slash or a directory with its slash hidden by
`mark-directories off`. Both used sorted row numbers. Visiting earlier pages shifted the entire
recorded suffix on each insertion. Separate bit sets keep those two meanings distinct and let
the picker resolve rows in any order. Run `marks_survive_reverse_and_sparse_selection`,
`test_registered_word_ending_in_slash_preserves_argument_boundaries` and the forward and reverse
PTY traversal. The bit sets grow to the highest marked row, so a single late mark can cost more
memory than a sparse list.

Each pass of a repeated printf starts at the same format byte. Cache up to four parsed fields in
encounter order. The simple %s and %% paths bypass those slots every time. A dynamic field occupies a
position but reads fresh arguments on each pass. Precision mutations use a copy. A one-byte separator
immediately before the next field needs no search. Compare Bash in
`test_printf_repeated_fields_keep_dynamic_width_and_fallback`.

補完関数が返した末尾のスラッシュと、`mark-directories off` で印を隠したディレクトリは意味が違う。
両方とも行番号を整列していたため、前のページを調べるたびに後続の番号が移動していた。
それぞれをビット集合にして順序に依存せず記録する。末尾の1件だけに印がある場合はメモリが増え得る。
上記の境界試験、実引数試験、端末での双方向のページ送りで検証する。

printf の書式は毎回同じ順に読み始める。単純な %s と %% を除き、先頭4か所まで解析結果を保持する。
可変幅の位置でも順番は進め、引数は毎回読み直す。精度の変更はコピーに限定する。
次の変換まで区切りが1バイトなら探索を省く。上記の Bash 比較試験で確認する。

In the slash filter a word already ending in `/` keeps that spelling. With `nosort` it also keeps
its rank. With directory marking off, an unmarked word cannot gain a slash. Skip offscreen
classification in these two cases. Visible and accepted rows still need the directory check for
spacing. Test with `test_picker_slash_filter_preserves_literal_and_hidden_directories`.

末尾に既に `/` があれば照合文字列は変わらず、`nosort` なら順位も変わらない。印を付けない設定なら
末尾に `/` がない語へ新たに付くこともない。この2条件で画面外の分類を省き、表示・確定する行は
従来どおり調べる。上記の端末試験で空白の有無と実引数を確認する。

## 2026-12-16 · First performance trials / 高速化の初回試行

[Trial results and reproduction](benchmarks.md#plan-trials-20261216) · [Plan](performance-plan.md)

- A preview already fixes the order of its visible siblings. A forward Tab can select them before the tail
  is read. Deferring the tail on Ctrl-S, however, moved the scan to the first discriminating keystroke.
  Expand on entering filter mode. Measure both acceptance and late filtering with `bench_picker.py`.
- For paged Alt-?, reserve space for a mark and classify rows as they are drawn. For a dense unpaged
  listing of bare filenames, Darwin can return mode and user access in one pass. Require both to mark
  regular files executable. Let normal lookup follow links. Check `test_completion_large_listing_marks_and_paging`.
- The source cache is process-local. Reuse parsed units under the existing source, line, EOF and parser-option
  checks. Always execute initialization. Check a same-length edit with `test_sourced_function_cache_rechecks_text_and_runs_initializers`.
- The fixed printf field is local to one invocation. Nine decimal digits fit in an i32, so limiting a cached
  spec to ten bytes including its conversion avoids suppressing overflow diagnostics. Dynamic widths still read arguments.
  For a loop with two parameter arguments, resolve both before copying. A missing second value otherwise doubles
  the copy of a large first value. Run `bench_plan.py` and `test_loop_parameter_refresh_after_fallback`.

- 表示済みの同じ親の候補は順番が固定される。通常の Tab では残りを読まずに選べる。
  Ctrl-S まで遅延すると絞り込みを決める最初の打鍵で走査を待つので、絞り込み開始時に全件展開する。
  上記ピッカー試験で確定と末尾への絞り込みを両方測る。
- Alt-? のページ送りでは印の幅を確保して描画時に分類する。macOS で現在地の名前を大量に一覧する場合は
  モードと利用者権限を一括取得し、両方が許す通常ファイルに実行印を付ける。リンクは従来通り追跡する。
- 同じシェルで再読込した解析単位は本文・行・EOF・解析設定を照合して再利用し、初期化は毎回実行する。
  上記の回帰試験で同じ長さの書き替えを検出できることを確認する。
- printf の書式再利用は1回の呼び出し内に限定する。変換文字込みで10バイト以内なら十進数は最大9桁で
  i32 の桁あふれ警告を飛ばさない。可変幅は毎回読む。ループ内の引数2つは両方を解決してからコピーする。
  後者が未設定だと前者を二重にコピーしていたため、上記の試験に再現例を追加した。

**PTY observation, 2026-12-16.** On macOS arm64, `/tmp/tonopt.VASF/current` (9e5c8f4,
`BASH_VERSION=5.2.0(1)-tonari`) once displayed the history suffix `wxyz ` for `echo ne` in
`test_completion_inline_directory_order_and_mutation` under en_US.UTF-8. The test expected the
file suffix `wde` after creating `newde`. Ten isolated reruns each on e60e10b and 9e5c8f4 passed.
Cause unconfirmed.

**端末試験の観測、2026-12-16。** macOS arm64 の上記実行ファイルと試験で、en_US.UTF-8 に切り替え
`newde` 作成後に `echo ne` と打つと、期待したファイルの続き `wde` に代わり履歴と一致する
`wxyz ` が一度出た。変更前後とも単独10回では再現せず、原因未確認。

## 2026-12-16 · Planned performance experiments / 高速化の実験予定

The [six-stage plan](performance-plan.md) starts with the second Tab. In the [M1 picker measurements](benchmarks.md#completion-grid),
opening 20,000 choices took much longer than filtering them. Test whether the visible choices can be selected
before expanding the rest. Time selection and cancellation as well as the first mark so delays remain visible.
The plan tracks proposed trials, earlier evidence and reasons to revisit deferred ideas.

[全6段階の計画](performance-plan.md)は2回目の Tab から始める。[M1 での計測](benchmarks.md#completion-grid)では
2万件を開く時間が絞り込みより長かった。表示済みの候補を残りの展開前に選べるか試す。
待ち時間が後に移っていないか、選択印が出るまでと確定・取消までを測る。試す案、過去の実測、
保留案を再検討する条件は計画にまとめた。

## 2026-12-16 · Shell quoting and array listings / 引用と配列の表示

On macOS arm64 with LC_ALL=en_US.UTF-8, `/Users/hiro/Projects/tonari-shell/target/release/tonari` 0.2.5 (1910926, `BASH_VERSION=5.2.0(1)-tonari`) reproduced two differences from GNU Bash 5.3.20.

- `printf '%#q' "'"` returned six bytes instead of Bash's two bytes `\'`. Both parsed as one apostrophe. The generic single-quoted writer added empty quote pairs on either side. Handle this one-byte operand once for alternate printf output, parameter quoting, aliases, traps and completion definitions. Run `test_lone_quote_output_and_reparse`.
- `a=($'\302\205'); declare -p a` and `${a[@]@A}` showed a raw U+0085 in short indexed values. Bash emitted `$'\302\205'`. The 4,096-byte chunk shortcut checked ASCII controls alone under UTF-8. Route high bytes through the scalar formatter and let the locale decide printability. Run `test_array_nonprinting_unicode_listing` at both sides of the boundary.

In `printf %q`, ASCII controls require ANSI quoting in either locale. Only high bytes require reading LC_CTYPE. Copy whole unescaped spans. Share shell punctuation with assignment output and keep the comma rule local to printf. See [measurements](benchmarks.md#shell-quoting-20261216).

macOS arm64 の上記実行ファイルとロケールで、GNU Bash 5.3.20 と異なる挙動を2件再現した。

- `printf '%#q' "'"` は Bash の2バイト `\'` に対して6バイト。どちらも読み直すと単一引用符1文字だが、汎用の引用処理が両側に空の引用を加えていた。単独の引用符を共通処理で扱い、パラメーター展開、エイリアス、トラップ、補完定義も上記試験で確認する。
- `a=($'\302\205'); declare -p a` と `${a[@]@A}` が短い添字配列で U+0085 をそのまま出力した。Bash は `$'\302\205'`。4,096バイト未満の経路は UTF-8 で ASCII 制御文字しか調べていなかった。非 ASCII の値を通常の表示処理に渡し、ロケールに応じて判定する。上記試験で境界の前後を確認する。

`printf %q` は ASCII 制御文字をどのロケールでも引用するため、非 ASCII を含む場合だけ LC_CTYPE を調べる。通常の文字はまとめてコピーし、変数一覧と記号判定を共通化した。コンマの扱いは printf に残した。[実測](benchmarks.md#shell-quoting-20261216)

**Shipping decision, 2026-12-16.** Keep the Apple arm64 outliner threshold at 56 after comparing 64 and 56 with the same training profile. Reversed key and picker runs showed no consistent slowdown. A separate threshold-48 trial with independent training slowed associative joins. Verify with the [native timings and build conditions](benchmarks.md#shell-quoting-20261216).

**2026-12-16 配布設定。** Apple arm64 は同一の学習データで64と56を比べ、機械語を共通化する閾値に56を採用した。キー入力と候補選択は順序を逆にしても一貫した遅延がなかった。別途学習した48の試作は連想配列の結合が遅かった。[実機計測と条件](benchmarks.md#shell-quoting-20261216)

## 2026-12-16 · Completion through Enter / 補完から Enter まで

Reproduced in isolated tmux sessions on macOS arm64 with `/Users/hiro/Projects/tonari-shell/target/release/tonari` 0.2.5 (bc33211, `BASH_VERSION=5.2.0(1)-tonari`). The original observations follow. See the follow-up below for the diagnosis and regression checks.

- From a scratch working directory with `"$HOME/Project One"` under the real home, type `cd "$HOM`, accept the hint with Right, type `Pr`, then Tab and Enter. Expect to enter the home directory's child. The hint leaves `cd "$HOME"/`. The next completion leaves `Pr` incomplete, or escapes the dollar sign with bash-completion 2.18.0. Both fail. Add a second directory with `mkdir -p '$HOME/Project One'` in the working directory and repeat. Both now succeed **in the wrong directory**. Verify `pwd`, not just status. Bash 5.3.20 starting at `cd "$HOME"/Pr` also chooses the literal local path when present. Without it Bash goes home as intended. Typing `cd "$HOME/Pr` directly works in both shells.
- With only `aa01/` through `aa05/`, type `echo aa`, Tab, Down, Right, Enter. At 96×24 Right exits the picker and Enter runs `echo aa01/`. At 97×24 Right selects the second item and Enter only inserts `aa02/`. At that width Down on the second item stays there because the second row only has one item. A change of width can thus change whether the same keys execute the line.
- With only `Book.txt`, complete `Bo│.txt` and print the argument. Tonari and Bash 5.3.20 with `skip-completed-text on` pass `Book.txt.txt`. Only the end of the added `ok.txt` overlaps. fish 4.9.3 passes the existing name `Book.txt`. All three pass it from `Book│.txt`.

macOS arm64 の隔離した tmux で上記実行ファイルと版を確認し、次の挙動を再現した。原因と回帰試験は下の追記に記載した。

- ホームに `Project One/` を作り、別の作業ディレクトリで `cd "$HOM`、→ で薄い候補を採用、`Pr`、Tab、Enter と入力。ホーム配下へ移るはずが、`cd "$HOME"/` に続く `Pr` が補完されない。bash-completion 2.18.0 を読み込むとドル記号がエスケープされ、やはり失敗する。作業場所にも `mkdir -p '$HOME/Project One'` で文字どおりの名前を作ると、どちらもそちらへ移って成功する。終了値だけでなく `pwd` を確認する。Bash 5.3.20 も `cd "$HOME"/Pr` から補完すると、同名のローカルパスがある場合のみ誤った場所へ移る。`cd "$HOME/Pr` からなら両者とも期待どおり。
- `aa01/` ～ `aa05/` のみの場所で `echo aa`、Tab、↓、→、Enter。96×24 では → で選択を抜け、Enter で `echo aa01/` が実行される。97×24 では → で2件目に移り、Enter は `aa02/` の挿入まで。2行目に1件しかないため、2件目で ↓ を押しても動かない。端末幅で同じ打鍵が実行に至るかどうかまで変わる。
- `Book.txt` のみの場所で `Bo│.txt` を補完して引数を表示する。追加する `ok.txt` の末尾だけが重なるため、Tonari と `skip-completed-text on` の Bash 5.3.20 は `Book.txt.txt`、fish 4.9.3 は実在する `Book.txt` を渡す。`Book│.txt` からなら3者とも `Book.txt` になる。

**2026-12-16 follow-up.** In the same build family, breaking a quote before the slash left a trailing quote in the variable name used for lookup. Accept the head only when it is a direct variable reference. Keep it expandable while quoting the leaf separately. At 29f5cca, with D set to `my dir`, completing `"$D"/'x` passed literal `$D/xFile`. A quote after `~/` also stopped home expansion, while choosing a local directory named `~` expanded it. Escaped `\~root/x` stayed incomplete. At 3852a85 the initial fix also escaped a callback's `~/src`. Carry the origin of literal directory entries separately from the callback's filename flag. Check `test_completion_path_source_and_quoted_leaf`, including the actual arguments. The picker keeps the same selection mode across widths. The extension rule applies to a completed file and a literal extension at point. See [measurements](benchmarks.md#completion-grid).

**Pager check.** On 29f5cca with `page-completions on`, a 20×5 terminal let four 26-cell labels scroll through without pausing. At a page break a bracketed paste of `hi` and `hello` on separate lines lost its leading Escape, submitting the first line. Count wrapped rows and return any unrecognized input byte to the editor. Reproduce with `test_completion_wrapped_pager_paste`. The paste must leave the command unexecuted.

**2026-12-16 追記。** スラッシュの直前で引用を閉じると、検索する変数名に引用符が残っていた。直接の変数参照だけを認識し、末尾の名前とは分けて引用する。同じ実行ファイルの 29f5cca では D が `my dir` のとき `"$D"/'x` の補完が文字どおりの `$D/xFile` を渡した。`~/` の後で引用を開くとホームが展開されず、逆にローカルの `~` を選ぶと展開された。`\~root/x` も補完されなかった。3852a85 の修正では補完関数が返す `~/src` までエスケープしたため、実際のディレクトリから得た名前と補完関数のファイル指定を区別した。上記試験で引数まで確認する。端末幅が変わっても複数候補の選択を維持し、末尾の重複抑止はファイル補完でカーソル右に通常の拡張子がある場合に広げた。[実測](benchmarks.md#completion-grid)

**一覧の確認。** 29f5cca で `page-completions on` にすると、20桁5行で26桁の候補4件が一度に流れた。またページ送り待ちで `hi` と `hello` の2行を貼り付けると、貼り付け開始の Esc を読み捨てて1行目が実行された。折り返し行を数え、応答に該当しないキーは先頭バイトからエディタに戻す。上記の貼り付け試験で未実行を確認する。

## 2026-12-16 · PR runners / PR のランナー

In [PR #98](https://github.com/sanohiro/tonari-shell/actions/runs/49755043367/attempts/1) GitHub cancelled macOS arm64 checks after 15 minutes without assigning a runner. PR verification runs on Linux, including both Linux package architectures when packaging changes. Use local macOS builds for PR measurements. Manual benchmarks default to Linux and restrict runner selection to Linux on branches other than main, even for custom matrices. The macOS integration workflow accepts a comparison base on main or a tag. Tagged packages still require the macOS build and Homebrew test before publication. Run `ruby tools/ci/check-pr-runners.rb` and check that a ready PR allocates only Linux jobs.

[PR #98](https://github.com/sanohiro/tonari-shell/actions/runs/49755043367/attempts/1) では macOS arm64 のランナーが割り当てられず15分でキャンセルされた。今後の PR は Linux のみで検証し、パッケージ変更時は Linux 2機種を対象にする。PR の macOS 計測には手元の Mac を使う。手動ベンチマークの既定は Linux とし、main 以外のブランチは行列を指定しても Linux のみに制限する。macOS 統合試験は main またはタグで比較元を指定して手動実行できる。リリース公開には引き続き macOS 版のビルドと Homebrew 試験が必要。上記のコマンドと Ready 後のジョブ一覧で Linux のみであることを確認する。

## 2026-12-16 · Following a collated hint / 照合順の候補に沿った入力

On macOS arm64 at 0609d8f, the exact-name check added in #97 ran before echoing an edit. A delayed `lstat` held up the next key. Keep the exact-name rule, echo first and recheck on the cancellable inline worker. A regular file cannot supersede a directory hint, and executable hints require a directory or an executable. A possible match still goes through the scanner for case-sensitive spelling. Replay `bench_inline_completion.py --slow-lstat` and `test_completion_inline_locale_order`.

A first page already has display order. Only the full list needs a locale sort, and only folded matching needs byte order before that sort. The verified UTF-8 table excludes chains crossing a slash, so the shared parent can be omitted. Skip following a symlink only when a primary weight before either end proves both spellings lose. The picker checks queued bytes during a bounded scan and keeps polling at the boundary. Journal ranking borrows plain fields, resolves each encoded directory once per request and retains the parser for syntax. See [PTY evidence](benchmarks.md#completion-continuation-20261216).

macOS arm64 の 0609d8f では、#97 で加えた完全一致の確認が入力の描画より先に走り、遅い `lstat` が次のキーを止めた。入力を描画してから中断可能なワーカーで調べる。ディレクトリ補完では通常ファイルを、実行可能名の補完では実行できない通常ファイルを除く。一致の可能性があれば走査で大文字小文字も確かめる。再現は上記の端末試験を使う。

先頭ページは既に表示順なので全件表示だけを照合順に並べる。その前にバイト順を要するのは大小文字などを同一視するときだけ。検証済みの UTF-8 表では `/` をまたぐ照合要素がないため共通の親を省ける。末尾より前の一次重みで圏外と確定するリンクだけ追跡を省く。ピッカーの走査中は入力バイト数を調べ、走査の境界では poll を保つ。履歴は単純な語を借用し、同じ符号化済みディレクトリを毎回の補完で一度だけ解決する。構文を含む行には従来のパーサーを使う。[実測](benchmarks.md#completion-continuation-20261216)

**Review update, 2026-12-16.** The independent source pass reproduced three problems on 0609d8f. With a directory `abc/` and a file `abc-file`, C order put the file first on Tab but the hint compared unmarked names. Compare the marked spelling in both file scanners, preserving priority for an exact typed leaf. Removing `newde` while a hint was visible still allowed Right to accept it after another character. Validate the parent stamp before continuing in either order. Finally, Rust Path equality merges `foo/abc`, `foo/abc/` and `foo/abc/.`. A regular file only satisfies the first spelling. Cache metadata under the exact OS string. The diff review caught a regression at 9f90c25. A queued Right cancelled the check triggered by the preceding character. Revalidate the visible suffix on explicit acceptance. This also covers Ctrl-F, Ctrl-E, End, Alt-F and Ctrl-Right. Run `tests/shell.py` with `-k directory_order_and_mutation -k directory_requirements -k queued_hint`.

**2026-12-16 レビュー追記。** 0609d8f で3件再現した。C ロケールで `abc/` と `abc-file` があると、Tab と違って薄い候補は末尾の印を除いて比較していた。両走査で印を含めて比較し、入力と完全に一致する名前は優先する。表示中に `newde` を削除した場合も次の打鍵で古い候補を引き継いでいたため、どちらの順序でも親の更新を確認する。履歴の検査結果は OS 文字列をキーにする。Rust の Path では上記3通りの綴りが等しくても、通常ファイルを指せるのは最初だけである。9f90c25 では文字と右矢印の連続入力で検査が中断される回帰も見つかった。明示的な確定時に直前の表示内容を再検証する。再現は上記の3試験を使う。

**Incremental review, 8eea3fa.** Replacing the directory targeted by `files/abc -> ../target` with a file changes the order against `abc-file` without updating `files/`. Discard both the cached winner and the continuation when a link or unknown type required a lookup. Check `test_completion_inline_link_target_changes` with and without FIGNORE, both while typing and after Ctrl-U.

**追加レビュー、8eea3fa。** 上記リンクの参照先をディレクトリからファイルに替えると、親の更新時刻が変わらなくても順位が逆転する。リンクや種類不明の項目を調べたときは、先頭候補のキャッシュも入力中の候補も再利用しない。上記のテストで FIGNORE の有無と、続けて入力する場合・Ctrl-U で打ち直す場合を確認する。

## 2026-12-16 · Completion follow-ups / 補完の残件

macOS arm64, base 5ce5727. Four issues left open by the completion speed audit, each covered by a terminal test that fails on the base build:

- Listing classification expands a callback word spelled `$HOME/...` the way the programmable directory check does, only when insertion keeps the variable (the typed word starts with `$HOME/` and every candidate does, or `-o noquote`, which also overrides a quoted typed prefix), and joins it as the shell does. The `-o filenames` directory slash follows the same rule (`completion_spec::HomeSpelling`), so a literal `$HOME//dir` gains no slash. A quote the typed word leaves open, wherever it began, stays around the inserted word, so after `'` neither `$HOME` nor `~` expands and after `"` only `$HOME` does, `-o noquote` included; closed quotes are respelled unquoted. Classification takes insertion's own decisions (`HomeSpelling::from_insertion` over the open quote, `quote_first`, the bytes copied as typed and `-o noquote`): a `$HOME/` copied before a quote opened mid-word still expands, and a tilde followed by a quoted slash does not. Tilde prefixes resolve through the shell's `tilde_with`, so `~+`, `~-`, `~N` and `~user/tail` name the same directory as on execution. A slashless `~+`, `~-` or `~N` is not treated as a directory: insertion escapes the tilde of a slashless word unless the mark adds a slash, so recognizing it made a unique result expand while the same word picked with marks off stayed literal. Two attempts to unescape such picks (treating any directory as a tilde expression, then also checking that no file of that exact name exists, as Bash does) broke a filesystem entry named `~` and a typed `~/` beside a literal `~` directory; they were withdrawn. Insertion keeps the base build's rule, and slashless tilde words keep the base classification: a known user counts as a directory even when its home is missing (macOS `~_amavisd` expands to `/var/virusmails`), a bare `~` checks the literal path as before, and other slashless forms, including an existing `./~+`, stay literal (third review P2; a `~/` candidate after `"$HOME/` was already classified under HOME on the base build), so `$HOME//x` stays under HOME. `test_completion_display_marks_colors_and_raw_choice` lists `$HOME/mark-run*` and `$HOME//mark-run*`, and no mark when Tab would insert `\$HOME` literally.
- A `possible-completions` listing classifies its files inside the editor preview. The classifying thread calls `scan_input` every 64 files, so a key typed meanwhile is drawn before the rows and replayed once. The listing also clears the screen's append position; otherwise a replayed key drew only itself below the rows (review P2, also reachable on the base build with early input). The ordering assertion runs on macOS only, where 4,000 executable checks take several milliseconds.
- Typing along a hint used to keep the displayed suffix. In locale order a longer name can precede an exact shorter one (`fa_IR.UTF-8/` before `fa_IR/` in en_US), so a collated hint now remembers its directory and typed leaf and looks up again when the extended leaf exists. A cached file lookup in locale order is discarded when the leaf may exist, and is keyed by the parent's spelling when the C library compared parent-prefixed spellings. Keying it unconditionally made alternating `d/fi` and `./d/fi` rescan 20,000 entries each time (about 20 ms instead of 0.9 ms; second review P2). `lstat` alone cannot confirm the exact name: on a case-insensitive volume `ColorS` finds `Colors` (review P2), so the directory scan decides. With 20,000 files in ja_JP.UTF-8, typing along a hint measured 0.33 ms per key against 0.28 ms on the base build.
- Without the ASCII table, the hint compares the same spelling as Tab, parent included. Shift_JIS cannot convert the UTF-8 parent `あ/`, so `strcoll` compares whole strings by bytes and `あ/zB` precedes `あ/za`. With the table, basenames order like full paths because the table also requires that no chain contains a slash; none of the 291 installed collation files has one.

基準は 5ce5727。補完速度の見直しで残した4件を直し、どれも修正前のビルドで失敗する端末テストを加えた。補完関数が `$HOME/...` と綴った候補は、確定時に変数のまま挿入される場合（入力が `$HOME/` で始まるか `-o noquote`）だけ `$HOME` を展開して種類を決める。連結はシェルと同じく文字列でつなぐので `$HOME//x` もホーム以下を指す。`-o filenames` のディレクトリの `/` も同じ規則で決め、変数のまま挿入されない `$HOME//dir` には付けない。入力で開いたまま閉じていない引用符は（語の途中で開いたものも）挿入後も残るため、`'` の後では `$HOME` も `~` も展開せず、`"` の後では `$HOME` だけを展開する（`-o noquote` でも同じ）。閉じた引用符は引用なしに綴り直されるので展開する。判定は挿入側の決定（開いた引用符、引用符を先頭に置くか、入力どおり写す接頭辞、`-o noquote`）からそのまま導く（`HomeSpelling::from_insertion`）。語の途中で開いた引用符の前に写された `$HOME/` は展開され、引用された `/` が続くチルダは展開されない。チルダはシェルの `tilde_with` で解決するので、`~+`・`~-`・`~N`・`~user/x` も実行時と同じディレクトリを指す。`/` を含まない `~+`・`~-`・`~N` はディレクトリとして扱わない。挿入は `/` のない語の先頭チルダをエスケープするため、これを認識すると単一候補では展開され、印なしでピッカーから選ぶと展開されない食い違いが生じた。そうした選択も展開させる修正を2通り試したが（ディレクトリならチルダを残す、同名ファイルが実在しないときだけ残す）、名前が `~` のディレクトリや、隣に `~` ディレクトリがある場合の `~/` 入力を壊したため取り下げ、挿入の規則は修正前のままにした。`/` のないチルダ語の判定も修正前と同じで、実在するユーザーならホームがなくてもディレクトリとして扱い（macOS の `~_amavisd` は `/var/virusmails` に展開される）、単独の `~` は従来どおり実在するパスを調べ、それ以外は `./~+` が実在しても文字どおりのまま。`possible-completions` の一覧はファイルの検査をプレビュー中に行い、64件ごとに `scan_input` を呼ぶので、その間に打った文字は一覧より前に表示され、一度だけ再入力される。一覧の後は追記位置を無効にし、再入力した文字だけが一覧の下に描かれる不具合を防ぐ。表示中の候補に沿って打ったときは候補をそのまま使っていたが、ロケール順では長い名前が完全一致の短い名前より前に来ることがある（en_US の `fa_IR.UTF-8/` と `fa_IR/`）。照合順の候補はディレクトリと入力済みの名前を覚え、延ばした名前が実在すれば検索し直す。ロケール順のキャッシュは、入力した名前が実在しうるときは使わず、C ライブラリが親ディレクトリ込みで比べたときだけ、その綴りもキーに含める（常に含めると `d/fi` と `./d/fi` を交互に打つたびに2万件を読み直し、約0.9 ms が約20 ms になった）。大文字小文字を区別しないボリュームでは `lstat` が `ColorS` で `Colors` を見つけるため、判定はディレクトリの走査に任せる。ja_JP.UTF-8 の2万件で、候補に沿った打鍵は1文字0.33 ms（修正前0.28 ms）。ASCII 表を使えないときは、薄い候補も Tab と同じく親ディレクトリを含めて比べる。Shift_JIS では UTF-8 の親 `あ/` を変換できず、`strcoll` が全体をバイト順で比べるため `あ/zB` が先になる。表を使うときは、多文字単位に `/` を含むロケールでは表を作らないので、名前だけの比較で全体と同じ順になる（導入済みの291ファイルに該当なし）。

## 2026-12-16 · Completion speed audit / 補完速度の見直し

macOS arm64, base e23f8f8. On a PTY, `poll(fd 0, 0)` cost about 26 µs while the editor ran, while `ioctl(FIONREAD)` cost about 0.3 µs. History-argument and directory-correction scans now use `preview::scan_input`. Keep `poll_typeahead` where a wait loop or callback must notice a hung-up terminal. On Darwin, `faccessat(X_OK)` cost about four times `stat`; large `possible-completions` listings classify files on scoped workers. A repeated separator after an expanded parent, such as `D=/bin; : $D//ba` Esc-?, used to make the remaining path absolute and lose the executable mark; `test_completion_display_marks_colors_and_raw_choice` covers it, together with a 900-row listing whose 882 files reach four workers (confirmed once with a temporary counter). The `bench_completion.py` typing case had failed since an older redraw change because the hint is cleared before the key is echoed. It now rebuilds the edited row without dim hint cells. The independent review also reported, outside this change, that callback candidates spelled `$HOME/...` are classified as ordinary files and that a large listing does not show typeahead until it is drawn. Both are fixed in the follow-up below. Since #94, ja_JP.UTF-8 completion follows locale order; above 16,384 names the Tab sorted with `wcscoll_l` and took about 22 ms for 20,000 files instead of 8 ms, and the idle hint cost one `strcoll` per entry. `src/pattern/ascii_collation.rs` (macOS only) builds, per LC_COLLATE name, a table of the four weight levels and compares ASCII names level by level, with the same byte tie-break. It reads the locale's `LC_COLLATE` file in the Apple Libc "DARWIN 1.0" layout, requires all levels forward and the exact file size, and drops every ASCII character that starts an entry in the file's chain list. Each remaining character's file weights must equal its single-character `wcsxfrm_l` key. An earlier version verified adjacent pairs against `wcsxfrm_l`; the independent review found chains whose pairs all compose (Arabic `u064B`, Ukrainian `uA676`, Chinese `\uFDD0A`). Comparisons (`order`) stop at the first first-level difference: every earlier character is usable, so no chain or substitution can reach it. That argument needs a UTF-8 `LC_CTYPE`; under Shift_JIS a later conversion failure changes `strcoll`, so the hint and preview take the table only in UTF-8, like `sort_utf8`. A nonempty `PATH_LOCALE` disables the table, because libc may load another tree whose chain list the weight checks cannot see (incremental review P2). The collated sort, the hint minimum, the preview page and glob ordering use it. The preview keeps its first rows in collated order; its appended exact name now keeps its real directory flag, since a collating locale can place an exact file after eight longer names (Hungarian `dz`). Linux builds order by bytes and do not include it. See [measurements](benchmarks.md#completion-speed-20261216).

端末の `poll` は1回約26 µs、`FIONREAD` は約0.3 µs だった。履歴引数とディレクトリ補正の走査は `scan_input` を使い、切断を検出する必要がある待機ループと補完関数の実行中は `poll_typeahead` を残す。macOS では `faccessat(X_OK)` が `stat` の約4倍かかるため、大きな一覧ではファイル検査をスレッドに分ける。展開した親の後に `/` が重なると残りが絶対パス扱いになり実行ファイルの印が消える既存の不具合を直し、882件のファイルが4スレッドに分かれる900件の一覧と合わせて端末テストに加えた。打鍵ベンチは薄い候補を消してから文字を出す描画に合わせ、確定した入力だけで判定する。独立レビューで別件として、補完関数が返す `$HOME/...` 候補の表示分類と、大きな一覧の描画中に先行入力が表示されない点が報告された。どちらも下記の続きで修正した。#94 以降の ja_JP.UTF-8 ではロケール順に並べるため、2万件のディレクトリで Tab が約8 ms から約22 ms になり、薄い候補も候補ごとに照合していた。macOS 専用の `ascii_collation.rs` で、ロケールの `LC_COLLATE` ファイル（Apple Libc の DARWIN 1.0 形式）から4段階の重み表を作り、ASCII だけの名前を段階ごとに比べる。同順位はバイト順で決める。全段階が前向きでファイルサイズが形式どおりのときだけ使い、多文字の照合単位の先頭になる ASCII 文字は外す。残る文字はファイルの重みが1文字の `wcsxfrm_l` 鍵と一致することを確かめる。最初は隣り合う2文字を `wcsxfrm_l` と照らしていたが、独立レビューで、どの2文字も合成どおりなのに全体で1単位になる例（アラビア語 `u064B` など）が見つかり改めた。比較は最初に1段階目の重みが違う位置で打ち切る。それより前は使える ASCII 文字だけなので、多文字単位や置換が届かない。この前提には UTF-8 の `LC_CTYPE` が要るため、薄い候補とプレビューは UTF-8 のときだけ表を使う。`PATH_LOCALE` が空でなければ表を使わない（別のデータを読み込まれると多文字単位の違いを重みの照合で検出できないため）。Tab のプレビューは全件を並べ替えず照合順の先頭行だけを保ち、末尾に足す完全一致の名前は実際の種類で綴る（ハンガリー語ではファイル `dz` が長い名前8件の後ろに来る）。Linux 版はバイト順なので含めない。

## 2026-12-15 · Directory quotes before a blank / 空白直前のディレクトリ補完

On macOS arm64 at 73e0caf, completing `echo "sub d│ rest` left the quote open. GNU Bash 5.3.20 closes it before the slash so that `rest` stays separate. Scan a blank-leading suffix with the existing quote state. A later closing quote keeps that blank inside the path. Check `editor_checks` in `tests/review_r3_editor.py` and `test_completion_quoted_absolute_middle` in `tests/shell.py` for the draft and executed arguments.

macOS arm64 の 73e0caf では上記の Tab 補完で引用符が閉じず、後続引数を分けられなかった。GNU Bash 5.3.20 と同様にスラッシュの前で引用を閉じる。右側に閉じ引用符があれば空白をパスに残す。上記の端末テストで入力行と実引数を検証する。

## 2026-12-15 · Follow-up to the second full review / 再点検後の修正

macOS arm64, `target/debug/tonari` and `target/release/tonari` 0.2.4, base f97aab4. The five cases in the next section are fixed. File and directory generators resolve the physical parent for lookup and keep the original spelling for insertion, including later pages. A quote opened by the user stays open while the rest of the quoted path remains to the right. The command scanner retains the command name before an attached redirection. The picker decides whether a horizontal key returns to editing from the number of actual matches as well as the layout width.

When Up/Down or Ctrl-P/N ends an incremental search, the editor transfers the matched occurrence to ordinary recall. The newest hit can use reverse equality lookup. A repeated search still needs the occurrence rank. A fresh session with saved history, repeated commands and the return to a partially typed draft are covered. See [compatibility](compatibility.md) and [measurements](benchmarks.md#search-navigation-20261215).

Incremental review of a98c6ff8 also reproduced a stale parent after `complete -W 'x y' -o default save`. Only resolve the parent when the fallback actually runs. The native and fallback cases passed re-review on 8103fb7b. The draft-cursor regression witness passed on c0f1029c (prefixes of `git diff -- src tests/shell.py | shasum -a 256`). Run `REFERENCE_BASH=/opt/homebrew/bin/bash python3 tests/shell.py target/release/tonari -v -k adjacent_redirect -k quoted_absolute_middle -k native_home_roots -k filtered_single_arrow -k reverse_search_navigation`. An initial Bash fixture used multiple history -s commands in one interactive line and failed to populate all three rows. The cross-shell test now starts from a saved history file.

次節の5件を修正した。ファイルとディレクトリの補完では実際に検索する親ディレクトリと行に残す表記を分け、後のページでも同じ変換を行う。カーソル右側に引用中のパスが続く場合は引用符を閉じない。コマンド名に続くリダイレクトを補完定義の検索キーに含めない。左右キーは端末幅に加えて絞り込み後の件数も考慮する。

逆検索から履歴移動に切り替えるときは、一致した行の位置を引き継ぐ。最新の一致なら末尾から同じ行を探し、繰り返し検索では重複する履歴の何番目かを維持する。保存履歴を使った新規セッション、重複行、下書きとカーソルの復元を上記テストで確認。初期の試験では Bash の同一入力行の history -s で3件が揃わなかったため、共通試験の初期状態には保存済みファイルを使用した。

再レビューでは単語リストからファイル補完へ切り替わった場合にもホームの取り違えを確認し、実際にファイル検索に入る時点で親を解決するよう修正した。追加の端末試験を含め、再レビューで残る指摘はなかった。

## 2026-12-15 · Second full completion review / 補完の再点検

A fresh full review after the incremental passes below found additional cases. macOS arm64 PTY, `target/release/tonari` 0.2.4, `5.2.0(1)-tonari`, base f97aab4 with source and shell-test diff 1f641cac, GNU Bash 5.3.20. Each case reproduced. Use `save(){ printf '<%s>' "$@"; }` to inspect arguments. The bar │ denotes the cursor.

- `save "/tm│/File Name"` Tab Enter becomes `save "/tmp"/File Name"` and waits at PS2. Bash passes one argument. The absolute-directory quote closes before the remaining component.
- Set HOME to Example Home, create Example Home/Projects and a literal ~/Private. Ordinary Tab completes `save \~/Pr` to the literal Private directory. With `complete -f save` or `complete -d save` it looks up Projects in HOME and passes the nonexistent literal ~/Projects/. The same generators leave `save $HOME/Pr` incomplete and split the argument. The nested callback guard does not cover native generators.
- Add echo oldest, echo middle, echo newest in that order via history -s. Ctrl-R middle then Up or Ctrl-P recalls newest, Down or Ctrl-N stays on middle. Bash goes to oldest or newest, respectively. The editor transfers text without updating the recall index.
- With `complete -W 'alpha beta gamma' save`, type `save ` Tab Tab Ctrl-S bet Ctrl-S Left Z Enter. At 80 columns this passes betaZ. At 110 columns it passes beta and Z separately because the one remaining candidate still uses grid navigation.
- Separate existing scanner issue with `complete -F _foo echo`, a function returning zuper, and a local zulu directory. `echo>out zu` Tab skips the callback in Tonari. Bash calls it. With a space before > both call it.

前節までの差分レビューに続き、全体の再確認で上記を再現した。引用した絶対パスは行途中で引用が閉じて継続入力になる。組み込みのファイル・ディレクトリ補完ではエスケープしたチルダの検索先と実行先が食い違い、空白を含む HOME でも引数が分かれる。逆検索から上下キーで抜けると履歴位置が一致しない。絞り込み後の1件から左へ移動すると、端末幅によって引数の数が変わる。別件として、コマンドに空白なしでリダイレクトを続けた場合の既存の補完関数呼び出し漏れも確認した。いずれも今回のレビュー時点で未修正。

## 2026-12-15 · Completion review follow-up / 補完の再レビュー

macOS arm64, `target/debug/tonari` 0.2.4 (`5.2.0(1)-tonari`), base f97aab45e5937cade8ee0a83786213a67c95fa8c. The open cases below were fixed. The review revisions are prefixes of `git diff -- src tests/shell.py | shasum -a 256`. Reproduce via `REFERENCE_BASH=/opt/homebrew/bin/bash python3 tests/shell.py target/debug/tonari -v -k completion -k picker -k inline_variable`.

- 5d75871e kept Meta chords inside the filter, replayed one-column arrows verbatim and honored alternate filter bindings. Undo records the changed span. The variable directory check runs on the bounded worker before display. The hint and Tab use the macOS collation for filenames. Each worker owns its locale and the filename cache includes its ordering. The callback's raw prefix and actual results determine literal home handling and directory marks.
- In that build the shell opened a double quote around a space-containing HOME but could leave it open at an untouched argument or on cancellation. 07e01d5a balanced generated quotes and reused filename comparison buffers. The next review reproduced a duplicated tail inside Projects. 516bdd1b compared the quoted spelling after removing the generated quotes. This also let the space in Foo bar consume part of the separate argument barista. f8ba08b0 restricts that comparison to literal characters. The final incremental review verified unique and ambiguous insertions, cancellation, trailing arguments, a semicolon and disabled overlap. No remaining in-scope finding.
- The interrupted paste test once stalled before its first picker frame. Its setup printed ttyREADY before the editor disabled IXON. Wait for bracketed paste enable before sending Ctrl-S. The filter no longer constructs a matcher for each queued edit when the next key is ready. Navigation and acceptance still wait for the current results. [Measurements](benchmarks.md#filter-review-20261215)

上記の未コミット差分で下記の未解決例を修正した。検索欄内の Meta キーを元の行へ流さず、1列表示の矢印は元のキー列で渡し、別の絞り込みキーにも対応。Undo は変更範囲だけを記録する。変数の値がディレクトリかどうかは表示前に時間制限付きで調べ、ファイルの予測と Tab で macOS の並び順を揃えた。補完関数に渡す前の引用状態を保持し、候補の追加やディレクトリ判定で関数の結果を尊重する。

再レビューでは、空白のある HOME の補完で行途中や取り消し時に引用符が閉じない、Projects の途中で末尾が二重になる、Foo bar の補完が別引数 barista の先頭を消す、の順に再現した。自動追加した引用符を閉じ、重複判定をその外側でも文字どおり扱える部分に限定。単一・複数候補、取り消し、別引数、セミコロン、重複防止を無効にした場合まで最終差分で再確認し、対象内の指摘は残っていない。

貼り付け中断テストで初回表示前に一度タイムアウトした。ttyREADY の出力時にはまだ端末が Ctrl-S を受け取る可能性があるので、編集開始を確認してから送るようにした。絞り込みの連続入力では中間状態の検索準備を省き、移動や確定の前には必ず最新結果を使う。上記の端末試験と計測で確認できる。

The final release suite timed out in `test_inline_completion_never_reads_dynamic_locale` before its assertion. The driver had already consumed the prompt and received only `: unseen`. Test-only snapshot 1f641cac waits for this typed text, preserving the idle interval and RANDOM check. The incremental review and ten repetitions of `-k never_reads_dynamic_locale -k picker_resumes` passed.

リリース版で上記テストが検証前にタイムアウトした。プロンプトを前の読み取りで受け取り済みのとき、差分描画では入力した文字だけが届く。テスト側でその文字を待つように修正。待機時間と RANDOM の検査は維持し、追加レビューと10回の反復試験で確認した。

## 2026-12-15 · Completion review, open cases / 補完レビューでの未解決例

Native macOS arm64 PTY, `target/release/tonari` 0.2.4, `5.2.0(1)-tonari`, working diff on f97aab45e5937cade8ee0a83786213a67c95fa8c (SHA-256 80e2591a5e8afdb680c0d0666cda5608b3b72db52cda98e91a5728012b3ee3c0 before this note). All cases below reproduced. Use `save(){ printf '<%s>' "$@"; }` to see arguments. No fixes in this review.

- With `complete -W 'alpha beta' save`, type `save `, Tab, Ctrl-S, Alt-Enter (ESC CR). Instead of staying local, the existing escape fallback requeues CR and runs the draft. Alt-F inserts f. On an 80-column terminal with Ctrl-F bound to unix-line-discard, Tab twice then Right clears the draft because replay synthesizes Ctrl-F. A Ctrl-T binding for tonari-filter-completions opens the filter from the first page but fails once selection starts. Preserve key identity and focus through dispatch.
- With `HOME='/Example Home'` and a filenames callback returning only literal `$HOME/Projects`, `save $HOME/Pr` Tab Enter passes two arguments. Bash 5.3.20 quotes the path and passes one. With the same callback returning only `~root/`, `save ~` Tab adds an unrelated `~/` in Tonari. Bash completes the unique result. With bash-completion 2.18.0, ~/Projects/ present and no local directory named ~, `cd \~/Pr` Tab Enter inserts a home match that fails as a literal relative path. Preserve quoting context in nested compgen.
- In en_US.UTF-8 with zzz and zzé, `save zz` hints zzz but Tab lists zzé first. Inline lookup still compares bytes. With `ZDIRECTORY=.`, accepting the dim variable completion for `save "$ZDIRE` adds a slash absent from the preview.

同じ端末で上記を再現。検索欄で Alt-Enter を押すと既存の Esc 処理が改行だけを元の行へ送り、下書きを実行する。選択時は右矢印が Ctrl-F に変換され、再割り当てによっては行全体が消える。絞り込み用の別キーも選択中は効かない。補完関数が返したホーム参照は空白で引数が分かれ、ユーザー候補には定義にないホームが加わる。エスケープしたチルダは検索先と実行先が異なる。さらに予測のバイト順と一覧のロケール順、変数の薄い表示と採用時の末尾スラッシュが一致しない。上記操作と実引数で検証可能。レビューのみで修正は未実施。

## 2026-12-15 · Selection marker / 一覧の選択記号

Selected UTF-8 rows now use `»name` and unselected rows reserve one space. This frees one cell for long names without moving the text on each arrow press. The ASCII fallback keeps `> name` and two spaces. Check `-k picker_marker -k picker_clips` for alignment and grapheme clipping.

UTF-8 では選択行を `»名前`、ほかの行を先頭に空白1個として、移動時の桁を揃えながら長い名前に1桁多く使えるようにした。ASCII 表示は `> 名前` と空白2個を維持。上記テストで位置と長い文字列の省略を確認する。

On macOS arm64, Core Text at 14 pt returned glyphs with equal advances for `>` and `»` (U+00BB) in Menlo, Monaco, Courier and Courier New. Osaka-Mono returned glyph 0 for U+00BB. Recheck with `CTFontGetGlyphsForCharacters` and `CTFontGetAdvancesForGlyphs` on the pair. A terminal can substitute another font. The shell cannot observe the rendered glyph. Use the single-cell marker in explicit UTF-8 locales and keep the ASCII marker for other locales, dumb terminals and `TONARI_ASCII_MARKER=1`. Run `tests/shell.py` with `-k picker_marker` to check the bytes for completion and history, including an ASCII override in a UTF-8 locale.

macOS arm64 の Core Text で上記2文字を14ポイントで調べた。Menlo、Monaco、Courier、Courier New は同じ幅。Osaka-Mono の U+00BB はグリフ番号0で、フォント自体にはなかった。端末が別のフォントで補うかどうかはシェルから判定できない。UTF-8 が明示された環境では `»`、それ以外や `TERM=dumb` では `>` を使う。手動で `TONARI_ASCII_MARKER=1` を指定した場合も含め、上記の端末試験で補完・履歴の両方を確認できる。

## 2026-12-15 · Keeping selection on the command line / 選択中も入力行を保つ

macOS arm64, local `target/debug/tonari` and `target/release/tonari`, 0.2.4 working tree based on f97aab4, `printf '%s\n' "${BASH_VERSION-}"` reports 5.2.0(1)-tonari. The earlier observations below describe the old editor. Selection now previews on the original prompt. Only Ctrl-S directs ordinary input to the filter. The editor reuses the ambiguous page and starts fresh after a unique insertion. Tab callbacks still own programmable results. A skipped callback cannot establish that its file fallback applies. Hints suppress speculative fallback for opaque callbacks except simple directory navigation. An explicit Tab still invokes the definition.

Intermediate builds reproduced a redraw loop with Alpha/ and Alps/ and `save A` Tab Ctrl-S zzz Ctrl-S X, lost filter focus on resize and accepted an extra history argument after selecting alpha and pressing Ctrl-F. The toggle now waits for the pending scan. Focus, pinned selection, caret and undo survive a resize. A replayed edit cannot accept a new hint. A clipped hint on a 4×24 terminal also used to accept the hidden final argument. Only a full display enables acceptance. Both unique and common prefix insertion and selection skip an exact suffix at point. Verify with `tests/shell.py` cases `completion_selection_and_filter_keep_the_draft`, `picker_resize_keeps_filter_cursor_and_choice`, `completion_replay_and_menu_bindings` and `completion_accept_only_visible_hint`. [Measurements](benchmarks.md#editing-preview-20261215)

同じ macOS arm64 の開発版で確認。以下の旧版の観測を受け、選択中もプロンプトに仮表示し、Ctrl-S で明示的に検索欄に移る構成に変更した。候補が複数のときは一覧を再利用し、一意に確定したら次を新しい補完として扱う。補完関数を実行していない段階では通常ファイルへのフォールバックが成立したか分からないため、単純なディレクトリ移動を除き予測を控える。

開発途中に上記キーの連打で再描画ループ、リサイズで入力先の切り替わり、alpha の選択直後の Ctrl-F で履歴の余分な引数が入る現象を再現した。検索結果が確定してから切り替え、検索欄の状態はリサイズ前後で維持する。選択直後のキーは新しい予測を採用しない。4行24列で省略された末尾の引数も入っていたため、表示が収まる場合だけ採用できるようにした。行途中の重複防止は単一候補・共通部分・選択に共通化した。上記の端末試験で Enter 後の実引数も確認できる。

## 2026-12-15 · Editing focus and decoration / 補完中の入力先と行装飾

macOS arm64, `target/release/tonari` 0.2.4 at `f97aab4`, `5.2.0(1)-tonari`, fresh PTYs. With Alpha/ and Alps/, `cd A<Tab><Tab>s` filters to Alps/. Ctrl-U cleared the draft and Ctrl-W left only `cd ` instead of editing the query. The picker requeues both keys on cancellation. With Apple.txt as the only match, `cat Ap<Right><Enter>`, `cd Beta` into a directory without that file, then `cat Ap` still offered the missing file. Tab reproduced it. Deleting the automatic trailing space before the first Enter restored the underline and prevented the stale suggestion. The simple path check excludes a final separator. Pausing at `ec` painted it red beside dim `ho`. At command position `.<Tab>` added a space instead of / and `~ro<Tab>` listed ~root/ twice. With qa!zz as the only match and history expansion active, `save "qa<Tab><Enter>` failed with event not found while Right passed qa!zz. With history `save some-text/else tail` then `save so`, Ctrl-R, soZ, Right, Enter executed the longer command despite the failed search showing the shorter one. This affects which command actually executes. See the [interaction proposal and witnesses](completion-design.ja.md) for scope and open causes.

macOS arm64、上記の対話版で再現。Alpha/ と Alps/ があるとき `cd A<Tab><Tab>s` で絞ってから Ctrl-U で下書き全体が消え、Ctrl-W で `cd ` だけ残った。検索欄を閉じてキーを元の行に渡している。Apple.txt が唯一の一致のとき `cat Ap<→><Enter>`、ファイルのない Beta に cd 後の `cat Ap` でも古い候補が出た。Tab でも再現。最初の Enter 前に自動挿入された空白を消すと下線が戻り、古い候補も出ない。末尾に区切りがあると単純パスの検査から外れる。`ec` は赤、続く ho は薄くなる。コマンド位置の `.<Tab>` は / の代わりに空白を挿入し、`~ro<Tab>` は ~root/ を重複表示。履歴展開が有効で qa!zz だけが一致すると `save "qa<Tab><Enter>` は履歴展開エラー、→ は qa!zz を渡した。また `save some-text/else tail`、`save so` の順に履歴を入れ、Ctrl-R、soZ、→、Enter で検索失敗時に表示していた短い行と異なる長い方が実行された。実行内容に影響する。[操作案と再現例](completion-design.ja.md)に調査範囲と未確認点を記載。

Additional PTY controls on the same release. With history `save prefix1`, `save prefix2`, `save new`, type `save pre`, Up twice, Ctrl-R, `save`, Enter using explicit prefix-search arrow bindings. Tonari ran new, GNU Bash 5.3.20 ran prefix1. The recalled index resets before reverse search. In a separate session, failing `zzmissingcmda` then `zzmissingcmdb` made the first failure eligible again at `zzmissingcmd`. An external removal of Apple.txt while refining `cat Ap` could also leave a stale suggestion. Recheck selection lifetime before trusting a preview. In en_US.UTF-8, `save zz<Tab>` ordered zzA, zzz, zzé by bytes, whereas `save zz*` kept macOS locale order. The difference is in completion only.

同じ版で履歴を上記の順で入れ、矢印に前方一致検索を明示して `save pre`、↑↑、Ctrl-R、`save`、Enter を送ると、逆検索前に履歴位置が戻り Tonari は new、GNU Bash 5.3.20 は prefix1 を実行した。別の端末で未検出のコマンドを続けて2種類試すと、先の失敗が再び候補になった。入力中に Apple.txt を外から削除した場合も古い予測が残り得る。採用前の候補の有効性に注意。上記3ファイルの一覧はバイト順、glob は macOS のロケール順で、差は補完に限られた。

While recording this entry through `/opt/homebrew/opt/tonari/libexec/tonari/bash` 0.2.4, `python3 - <<'PY'` with a bilingual note on stdin once reported a non-UTF-8 byte 0xe5 at line 10 rather than updating the file. A shorter Japanese heredoc decoded normally. Cause unconfirmed, including whether the text arrived intact. / 上記インストール版で日英の記録をヒアドキュメントで Python 3.9.6 に渡した際、更新の代わりに10行目で UTF-8 エラーが一度出た。短い日本語の入力では再現せず、入力の伝送を含め原因未確認。

## 2026-12-15 · Completion keys / 補完キー

On macOS arm64, `target/release/tonari` 0.2.4 at `f97aab4` (`BASH_VERSION=5.2.0(1)-tonari`, default Emacs bindings) reproduced two surprises in fresh PTYs. With only Book.txt matching, type `save Boo` and wait for dim `k.txt`. Ctrl-F leaves `Boo`, Right accepts `Book.txt`. Both map to forward-char, but only Right reaches hint acceptance (src/editor.rs). With Alpha/ and Alps/, `cd A<Tab><Up>` closes the list instead of selecting the last match as in fish 4.9.3. This matters when switching between history and completion. The first page intercepts only Down (src/editor.rs:1354). With history `save Alps/ EXTRA`, `save A<Tab><Up><Enter>` executes both arguments, whereas Down then Enter only inserts Alpha/.

macOS arm64、上記リリースの標準 Emacs 設定で再現。Book.txt だけが一致するとき、`save Boo` に薄く `k.txt` が出てから Ctrl-F を押しても Boo のまま。→ は Book.txt を採用する。同じ forward-char でも src/editor.rs で右矢印だけが採用処理に進む。また Alpha/ と Alps/ がある場所で `cd A<Tab><↑>` は fish 4.9.3 のように末尾を選ばず一覧が閉じる。履歴移動との使い分けに影響する。最初の一覧で選択に切り替えるのは ↓ のみ（src/editor.rs:1354）。履歴に `save Alps/ EXTRA` があると `save A<Tab><↑><Enter>` は2引数で実行され、↓ なら Alpha/ の挿入で止まる。

Load Homebrew bash-completion 2.18.0 in both shells, create ~/Projects/ and Book.txt, then try `cd ~<Tab><Enter>`, `ls ~/Pr<Tab>` and `ls "Boo<Tab>`. Tonari escapes the bare tilde (literal directory lookup) and leaves the last two prefixes unchanged. Bash 5.3.20 reaches HOME and completes both. Tonari without the script also succeeds. With either configuration, `cd ..<Tab><Tab>` already selects a row if the parent has multiple matches, unlike typing `cd ../<Tab>`. With Book.txt and the cursor just before .txt, Tab duplicates .txt in both Bash and Tonari. See [reproductions and open findings](completion-audit-2026-12-15.ja.md) and [PTY timings](benchmarks.md#completion-keys-20261215). No behavior changes.

同じ環境で Homebrew 版 bash-completion 2.18.0 を読み、~/Projects/ と Book.txt を用意。上記の3操作で Tonari は ~ をエスケープして文字どおりの名前を探し、残り2件は補えない。Bash 5.3.20 と定義なしの Tonari はホームに移動し、両方を補完した。定義の有無を問わず、親に複数候補があると `cd ..<Tab><Tab>` は `cd ../<Tab>` と違って選択中になる。Book.txt の .txt 直前で Tab を押すと両シェルとも拡張子が重複した。[再現手順と未解決点](completion-audit-2026-12-15.ja.md)・[実測](benchmarks.md#completion-keys-20261215)。動作変更なし。

## 2026-12-15 · Non-interactive unset `HISTSIZE` / 非対話シェルで `HISTSIZE` 未設定時の履歴上限

In a non-interactive shell with `HISTSIZE` unset (`set +o history`), `Session::history_limit` fell back to `DEFAULT_HISTSIZE` (500) instead of unlimited (`usize::MAX`). As a result, `history -s` and `history -r` silently truncated history at 500 entries, whereas GNU Bash 5.3.20 keeps all entries until `set -o history` (or startup `-o history`) initializes `HISTSIZE=500` or a numeric `HISTSIZE` is assigned (matching `HISTSIZE=`, `HISTSIZE=-1`, `HISTSIZE=abc`, and prefix restoration such as `HISTSIZE=10 true`). Startup `-o history` in `src/main.rs` now also initializes `HISTSIZE=500` when unset so `-o history -c` and `-o history` stdin retain the 500-entry limit. During the optimization and review pass, `history -s` and `record_replay` were updated to pass `Cow<'_, str>` into `push_history_limited` (avoiding `args.join(" ")` for single-argument calls and eliminating the redundant `String` clone on every call), skip `Rc::make_mut` when `current` / `JournalPosition::snapshot` are `None`, and stop clearing `erase_counts` on ordinary non-`erasedups` insertions (`HistoryData::append_line` already maintains it incrementally, removing an $O(N^2)$ rebuild when alternating `history -s` and `HISTCONTROL=erasedups history -s`). Verify with `REFERENCE_BASH=/opt/homebrew/bin/bash python3 tests/shell.py target/release/tonari ShellTests.test_noninteractive_unset_histsize`. [Measurements / 実測](benchmarks.md#noninteractive-unset-histsize)

非対話シェルで `HISTSIZE` が未設定（`set +o history`）のとき、`Session::history_limit` が無制限（`usize::MAX`）ではなく `DEFAULT_HISTSIZE`（500）にフォールバックしていた。そのため `history -s` や `history -r` が 500 件で暗黙に切り捨てられ、`set -o history`（または起動時の `-o history`）で `HISTSIZE=500` が初期化されるか数値の `HISTSIZE` が代入されるまで無制限に保持する GNU Bash 5.3.20 と食い違っていた。起動時の `-o history` でも未設定時に `HISTSIZE=500` を初期化するようにして `-o history -c` と標準入力での 500 件上限を維持した。あわせて `history -s` と `record_replay` で `Cow<'_, str>` を `push_history_limited` まで渡して 1 引数時の `args.join(" ")` と毎回の余分な `String` 複製を省き、`current` や `JournalPosition::snapshot` が `None` のときの不要な `Rc::make_mut` を避け、通常挿入で `erase_counts` を毎回破棄しないようにした（`append_line` が差分更新を既に持つため、`erasedups` との交互挿入時の $O(N^2)$ 再構築を解消）。上記テストで検証する。[実測](benchmarks.md#noninteractive-unset-histsize)

## 2026-12-14 · Queued Tab and Down / Tab と ↓ の連続入力

On Linux x86-64 under Pengwin WSL2, `target/debug/tonari` at `b6e84e3` (BASH_VERSION `5.2.0(1)-tonari`) reproduced an early submission. With an explicit Down history binding and a completion function returning `far foo` only on its first call, sending `pick f<Tab><Down><Enter>` together executed `pick f`. A pause after Tab left `pick far` ready to edit. Typeahead skipped the preview and Down ran the function again. Retaining generated choices and their insertion metadata lets Down use the original result. At `0352131`, a callback setting `compopt -o default` only on its first call still reproduced the problem with files `far` and `foo`. Keep the fallback page too, including `bashdefault`. Verify both cursor modes, one callback and the final arguments with `python3 tests/shell.py target/debug/tonari -k queued_tab_down`. [PTY measurements / 実測](benchmarks.md#queued-tab-down)

Pengwin WSL2 の上記デバッグ版で、↓ に履歴検索を割り当て、初回だけ候補を返す補完関数を登録した。Tab、↓、Enter を続けて送ると、候補の選択で止まるはずが未補完の `pick f` を実行した。先行入力で一覧表示を省いたときに ↓ が関数を再実行していた。初回のみ `compopt -o default` を指定する場合も同じ現象が起きたため、標準補完に委ねた場合を含めて候補と挿入に必要な情報を保持し、上記テストで両方のカーソルキーモード、呼び出し回数、確定後の引数を検証する。

## 2026-12-14 · Overnight compat r1235: unterminated here-document in a printed function / 夜間互換性 r1235: 関数表示での未終端ヒアドキュメント

`declare -f` printed `f() { cat <<EOF; echo done; }`, whose body reached end of input, without a closing `EOF`. Reading the output back with `eval "$def"$'\necho after'` swallowed the following line into the body. Bash 5.3.20 adds the delimiter. The lexer now records the missing delimiter with the body's source extent, and the function's rendered text appends it after the body. An unquoted body ending in a line continuation gets an empty line before the delimiter, so the backslash does not join the two (review of PR #91; Bash fails to read its own output here). A final backslash with no newline is body data, so it is doubled instead. An empty delimiter's closing line is kept: the rendered text now drops only its final newline, not all of them. Limitation: Tonari prints a body after the function's closing brace, so `$(declare -f f)` strips the empty line that closes an empty delimiter, terminated or not; reading the output from a file works. Covered by `ShellTests.test_printed_function_closes_unterminated_heredoc`.

The other findings of the run were intentional differences or Bash defects: `BASH_LOADABLES_PATH` in `compgen -v` (no `enable -f`), Bash crashing with SIGSEGV on infinite recursion (r1409, r1483), and a Bash-only timeout (r1240).

入力末尾で終わったヒアドキュメント本文を含む関数を `declare -f` が終端語なしで出力し、読み直すと後続行が本文に吸い込まれていた。字句解析で本文範囲と一緒に不足した終端語を記録し、関数の表示テキストで本文の後に補う（Bash 5.3.20 と同じ）。クォートなしの本文が行継続で終わる場合は、終端語の前に空行を入れて連結を防ぐ（PR #91 のレビュー指摘。Bash は自分の出力を読み直せない）。改行のない末尾のバックスラッシュは本文のデータなので二重にして残す。空の終端語の終端行は、表示テキストの末尾改行を 1 つだけ落とすようにして残す。**制約**: Tonari は本文を関数の `}` の後に出力するため、空の終端語を閉じる空行は `$(declare -f f)` で落ちる（終端済みでも同じ。ファイル経由なら読み直せる）。同じ実行の他の差分は意図的な差分か Bash 側の不具合だった。

## 2026-12-11 · Round 8 review of the Round 7 fixes / 第 7 回修正の第 8 回レビュー対応

The Round 8 review of `35273a7` reported two findings, both fixed in the follow-up commit. The user ended the review cycle here, so this commit has not been reviewed again.

1. **A redirected persistent `eval` closed a descriptor its body reopened.** `BASH_XTRACEFD=8 eval 'exec 7>&-; exec 7>&2' 4>&1` released fd 7 by number after the body had reopened it. The single-prefix form has failed this way since `4dee46d`. `35273a7` extended it to `BASH_XTRACEFD=8 BASH_XTRACEFD=`. The owed release is now held in the session. A permanent redirection of that number in the body cancels it.
2. **Locale reads resolved a scalar nameref chain twice.** A nameref is now resolved once and its final target read directly.

Anomaly, cause unconfirmed: the 13 startup-file failures in `tests/shell.py` and the one in `tests/review_builtins.py` (GNU Bash failing the same checks) appeared in two consecutive runs, then both files passed.

`35273a7` に対する第 8 回レビューの 2 件を修正した。利用者の判断でレビューはここで打ち切ったため、この修正は再レビューしていない。

1. **永続前置代入付きのリダイレクトあり `eval` が、本体で開き直した fd を閉じていた**: 保留中の解放をセッションに持たせ、本体で同じ番号を恒久的にリダイレクトしたら取り消す（単一前置代入の形は `4dee46d` から発生）。
2. **ロケール読み取りで名前参照を 2 回たどっていた**: 1 回だけ解決して最終的な参照先を直接読む。

**異常（原因未確認）**: 起動ファイル関連の失敗（GNU Bash 側も同じ）が 2 回続けて出た後、両ファイルとも通った。

## 2026-12-11 · Round 7 review of the Round 6 fixes / 第 6 回修正の第 7 回レビュー対応

The Round 7 review of `5adc487` (macOS arm64, GNU Bash 5.3.20) reported three regressions. All are fixed in the follow-up commit and covered by `ShellTests.test_round2_trace_fd_subscript_coproc_and_locale_restoration`.

1. **The release decision was inferred from the final trace setting.** With `BASH_XTRACEFD=8 BASH_XTRACEFD= exec … 4>&1`, the final empty value hid the release still owed for fd 7, so the program inherited it. With `BASH_XTRACEFD= BASH_XTRACEFD=8 exec / {x}>&1 10>&2` under `execfail`, the empty value had already closed fd 10, `{x}` reused it, and the release after the failed launch closed the script's descriptor. Prefix assignment now records whether it closed the caller's sink.
2. **A hook evaluated the subscript of an element reference.** `declare -n LC_TIME='a[RANDOM%1]'` advanced `RANDOM` even under `LC_ALL=C`. GNU's hooks look variables up by name and do not follow a reference to an array element, so it reads as unset. Tonari now does the same. As a side effect, `a=(fr_FR.UTF-8); declare -n LC_TIME='a[0]'` no longer selects French, which matches Bash.
3. **Restoring `LANG` cloned its saved value.** The value is now moved into the copy that the hook replaces. 4,000 × `LANG=<64 KiB> true` under `LC_ALL=C`: 74 ms → 57 ms. `2c098ed` measured 54–57 ms.

Anomaly, cause unconfirmed: one full run failed 13 startup-file tests in `tests/shell.py` and one in `tests/review_builtins.py`. GNU Bash failed the same checks, and both files passed on rerun. The same 13 failures appeared once in Round 6.

`5adc487` に対する第 7 回レビューの 3 件（今回の修正による回帰）をすべて修正した。

1. **解放判定を最終的なトレース設定から推測していた**: 前置代入の段階で呼び出し元のトレース先を閉じたかどうかを記録する。
2. **配列要素への名前参照の添字をフックが評価していた**: GNU と同じく未設定として扱い、添字を評価しない（`a=(fr_FR.UTF-8); declare -n LC_TIME='a[0]'` も Bash と同じくフランス語を選ばない）。
3. **`LANG` の復元で保存値を複製していた**: 複製せず移動する（74 ms → 57 ms）。

**異常（原因未確認）**: 全体実行の 1 回で起動ファイル関連の 13 件（`tests/shell.py`）と 1 件（`tests/review_builtins.py`）が GNU Bash 側も含めて失敗し、再実行では通った。第 6 回でも同じ 13 件が 1 回出た。

## 2026-12-11 · Round 6 review of the Round 5 fixes / 第 5 回修正の第 6 回レビュー対応

The Round 6 review of `2c098ed` (macOS arm64, GNU Bash 5.3.20) reported six regressions in the changed paths. All are fixed in the follow-up commit and covered by `ShellTests.test_round2_trace_fd_subscript_coproc_and_locale_restoration`.

1. **The named-descriptor `exec` path predicted replacements from literal numbers.** `BASH_XTRACEFD= exec {x}>&2` let `{x}` reuse the number the empty value had just closed, and the release then closed it. `exec {x}>&1 >&/dev/null` missed the implicit fd 2. The release now checks the descriptors the scope actually installed. A sink that the empty value closed during assignment is never released again. This also fixes `BASH_XTRACEFD= : {x}>&2`, which has failed the same way since `4dee46d`.
2. **`7>&7` counted as a replacement.** A self-duplication installs nothing, so the program inherited the former sink. Both paths now ignore it.
3. **A failed launch reopened the retired sink.** With `execfail`, `BASH_XTRACEFD=8 exec / 7>&2` skipped the release because fd 7 was replaced, then undo restored the old sink. A skipped release now runs after a failed `exec` undoes its redirections.
4. **Named `exec --help` skipped the release.** It dispatches as the help builtin. The release now depends on the command word, as on the ordinary path.
5. **A hook did not read its own variable.** GNU's `sv_locale` reads the variable whose hook fired before selecting, and `LC_TIME` is read again through `get_locale_var`, and once more for a warning. `LC_TIME=C; declare -n LANG=RANDOM` now consumes one draw, `declare -n LC_TIME=RANDOM` three, as in Bash.
6. **Restoration read `LANG` twice.** A later hook now reuses the `LC_ALL` or `LANG` copy an earlier restoration hook read, instead of reading the variable again.

**Pre-existing, not changed:** a prefix assignment to a locale variable that is a nameref to `RANDOM` assigns through it in Bash and draws differently (`LC_TIME=C; declare -n LANG=RANDOM; RANDOM=1; LANG=fr_FR.UTF-8 true`). The same counts appear at `8f63f7c`. Outside a restoration, Tonari reads `LC_ALL` and `LANG` live where GNU uses copies kept since their last hook. The two differ only for dynamic or nameref values.

`2c098ed` に対する第 6 回レビューの 6 件（今回の修正による回帰）をすべて修正した。

1. **名前付き fd 経路の `exec` がリテラルの番号で置き換えを予測していた**: スコープが実際に設置した記述子で判定する。空文字で代入時に閉じたトレース先は再解放しない（`4dee46d` から生じていた `BASH_XTRACEFD= : {x}>&2` の失敗も解消）。
2. **`7>&7` を置き換えとみなしていた**: 自己複製は何も設置しないため除外した。
3. **起動失敗で旧トレース先が復活していた**: 置き換えで見送った解放を、失敗した `exec` の取り消し後に行う。
4. **名前付き fd 経路の `exec --help` が解放しなかった**: コマンド語で判定する。
5. **フックが自分の変数を読んでいなかった**: GNU と同じく最初に自分の変数を読み、`LC_TIME` は選択時と警告時に再度読む。
6. **復元で `LANG` を 2 回読んでいた**: 先のフックが読んだ `LC_ALL`・`LANG` の複製を再利用する。

**既存の差（未修正）**: `RANDOM` への名前参照になったロケール変数への前置代入は Bash では参照先に代入され、乱数の消費が異なる（`8f63f7c` から同じ）。復元以外では `LC_ALL`・`LANG` を毎回読み、GNU は直近のフック時の複製を使う（動的変数・名前参照の場合だけ差が出る）。

## 2026-12-11 · Round 5 review of the Round 4 fixes / 第 4 回修正の第 5 回レビュー対応

The Round 5 review of `f1d0711` (macOS arm64, GNU Bash 5.3.20) reported five findings. The two regressions from this batch are fixed in the follow-up commit and covered by `ShellTests.test_round2_trace_fd_subscript_coproc_and_locale_restoration`. That test fails on `4dee46d`. The other three already behave the same at `8f63f7c` and are recorded below.

1. **A failed `exec` redirection closed the caller's sink.** Round 4 released it before the redirections. `exec` now releases the sink after its redirections succeed and before the builtin runs. It skips the release when a redirection already replaced that number. The ordinary and named-descriptor paths behave alike. `BASH_XTRACEFD=8 exec >&99` and `exec {x}>&1 >&99` keep fd 7 for the `EXIT` trap, as in Bash. `BASH_XTRACEFD=8 exec --help 4>&7` can again duplicate fd 7.
2. **Locale handling read masked dynamic variables.** With `declare -n LC_TIME=RANDOM` or `declare -n LANG=RANDOM`, `LC_ALL=C true` and `LC_TIME=C` consumed one or two draws. GNU's hooks read none. The locale decision is now a function that reads `LC_ALL`, then `LC_TIME`, then `LANG` lazily, only as far as GNU consults them. Restoration always replays the hooks through it, replacing the separate shortcut. A selection that was in effect before the command is reused without validation or allocation. Timings are unchanged: 100,000 `LC_TIME=C true` took 39 ms with `LANG=ja_JP.UTF-8` and 38 ms with `LANG=C`, the same as `4dee46d`. The 285-case locale sweep still matches Bash.

**Pre-existing, not changed (unchanged since `8f63f7c`, cause per the review):**
- `LANG=bad_A; LC_TIME=fr_FR.UTF-8; LC_ALL=C true` prints `janvier`, while Bash prints `January`. GNU keeps the temporary C locale when the `LANG` base fails. `LANG=bad_A; LC_TIME=C true` emits no warning, while Bash warns once.
- `LANG=C; LC_ALL=C eval 'LANG='` selects C, while Bash passes the empty name to libc and gets the host default (`1月` on this Mac).
- With an inherited invalid `LC_TIME`, `LC_TIME=C X=$? /usr/bin/true; :` does not warn on return from an external command, while Bash warns once. `LC_TIME=bad_A; f(){ unset LC_TIME; }; LC_TIME=C f` warns twice instead of three times.
- In POSIX mode, `exec --help` returns status 2 without exiting the shell, while Bash exits.

`f1d0711` に対する第 5 回レビューの 5 件のうち、今回の修正で生じた 2 件を直した。残りは `8f63f7c` から同じ挙動の既存差として記録した。

1. **`exec` のリダイレクト失敗で呼び出し元のトレース先を閉じる**: リダイレクト成功後・本体実行前に解放する。リダイレクトが同じ番号を置き換えた場合は解放しない。
2. **ロケール処理が名前参照越しに動的変数を読む**: `LC_ALL`・`LC_TIME`・`LANG` を GNU が参照する範囲だけ遅延して読む関数に統一し、復元は常にフックを再現する（近道を廃止）。直前に有効だった選択は検証も確保もせず再利用する。性能は `4dee46d` と同じ。

**既存の差（未修正）**: 無効な `LANG` を基準にした復元、空の `LANG` によるホスト既定ロケール、外部コマンド後の前置代入復元と関数内 `unset LC_TIME` の警告回数、POSIX モードで `exec --help` がシェルを終了しない点。

## 2026-12-11 · Round 4 review of the Round 3 fixes / 第 3 回修正の第 4 回レビュー対応

The Round 4 review of `4dee46d` (macOS arm64, GNU Bash 5.3.20) reported eleven sibling findings. Nine are fixed in the follow-up commit and covered by `ShellTests.test_round2_trace_fd_subscript_coproc_and_locale_restoration`. Two are recorded as known differences:

1. **`exec` closed the descriptor it had just installed.** After `BASH_XTRACEFD=8 exec 7>&2`, the delayed release closed the new fd 7 by number. When `exec` replaced the process, the release never ran and the program inherited the old sink. `exec` keeps its redirections and may not return, so it now releases the caller's sink before running. Other persistent prefixes still release it after their redirections are undone.
2. **`]](){ :; }` defined a function.** A function header without `function` puts the name in command position, which GNU rejects with status 2. `function ]] { :; }` is still accepted in both shells.
3. **The restore shortcut skipped an intermediate warning.** In `LC_ALL=C; LC_TIME=bad_A; LC_ALL= LC_TIME=C true` the final selection equals the earlier `C`, but GNU's `LC_TIME` hook runs while its `LC_ALL` copy is still empty, so it warns. The shortcut now requires every value a hook can see to be empty or the earlier selection. A value is known when it is empty, `C`, `POSIX`, or the earlier selection. Otherwise the hooks are replayed, and the earlier selection is not validated again.
4. **Staging a prefix adopted an unvalidated inherited locale.** `LC_TIME=fr_FR.UTF-8 X=$? true`, with an invalid inherited `LC_TIME`, stored the inherited name as the effective selection. Staging now validates it first.
5. **An unset binding still ran its hook.** `unset LC_ALL` inside `LC_ALL=C f` removed the prefix binding, but its name stayed in the recorded order. The replay now skips bindings that are no longer restored.
6. **The locale refresh read masked names eagerly.** With `declare -n LC_TIME=RANDOM`, assigning `LC_ALL=C` advanced `RANDOM`. A non-empty `LC_ALL` now decides without reading `LC_TIME` or `LANG`.
7. **Nameref element length checked presence twice.** See [measurements](benchmarks.md#round4-nameref-length): 100 ms → 53 ms, matching the direct form.
8. **The benchmark and these notes overstated the copy optimization.** Both now say that the restored values are copied before the shortcut.
9. **The `BASH_XTRACEFD=7 true >/dev/null` median (235 ms vs. 224 ms recorded) was unconfirmed.** Interleaved runs gave 225 ms on `4dee46d` and 224 ms on the final build.

Known differences, not fixed (cause confirmed): GNU runs restoration hooks in the order of its temporary-variable hash table. With seven or more ordinary prefix assignments (`… a= b= c= d= e= f= g= true`), or with a local that is unset and reinserted, its order and warning count change. Up to six extra assignments matched. Tonari keeps declaration order ([compatibility guide](compatibility.md#invocation-dynamic-variables)). A redirected `eval` under a persistent prefix can still write to the former sink while its body runs. The sink is released after the command, and GNU never releases it.

`4dee46d` に対する第 4 回レビューの 11 件のうち 9 件を修正し、2 件を既知の差として記録した。

1. **`exec` が直前に設置した fd を閉じる**: `exec` はリダイレクトを残しプロセスを置き換えうるため、実行前に呼び出し元のトレース先を解放する。
2. **`]](){ :; }` が関数定義になる**: `function` なしの関数名はコマンド位置なので構文エラー（終了 2）にする。
3. **復元の近道が途中の警告を省く**: フックが見るすべての値が空か直前の選択と等しい場合だけ近道し、それ以外はフックを再現する（直前の選択は再検証しない）。
4. **前置代入の準備で未検証の継承ロケールを採用**: 準備時に検証する。
5. **unset した束縛のフックが動く**: 復元対象から外れた変数は再現しない。
6. **ロケール更新が名前参照越しに動的変数を読む**: 非空の `LC_ALL` があれば他を読まない。
7. **名前参照の要素長で存在確認が 2 回**: 100 ms → 53 ms。
8. **性能記録の記述過多**: 複製は近道の判定より前に行われると訂正した。
9. **`BASH_XTRACEFD=7` ループの計測差**: 交互実行では `4dee46d` 225 ms、最終版 224 ms だった。

**既知の差（未修正・原因確認済み）**: GNU の復元フックは一時変数のハッシュ表の順で動くため、7 個以上の前置代入や、unset して再挿入したローカルでは順序と警告回数が変わる。Tonari は宣言順を保つ。永続前置代入付きのリダイレクトあり `eval` は、本体の実行中はまだ旧トレース先に書ける（解放はコマンド後。GNU は解放しない）。

## 2026-12-11 · Round 3 review of the Round 2 fixes / 第 2 回修正の第 3 回レビュー対応

The Round 3 review of `86c5aab` (macOS arm64, GNU Bash 5.3.20) reported nine findings. All are fixed in the follow-up commit. `ShellTests.test_round2_trace_fd_subscript_coproc_and_locale_restoration` covers them and fails on `86c5aab`:

1. **A persistent prefix could reselect a released sink.** In `BASH_XTRACEFD= BASH_XTRACEFD=7 :` under `set -o posix`, the empty value kept the caller's fd 7 as if it were shadowed, so `7` selected it again and `echo stale >&7` succeeded. A persistent binding shadows nothing, so the empty value now closes fd 7 at once, as GNU `xtrace_reset` does. Also fixed with `7>&-` and `{x}>&1` redirections.
2. **A failed redirection closed the caller's sink.** `BASH_XTRACEFD=8 : >&99` released fd 7 before the redirection failed, so an `EXIT` trap writing to fd 7 printed nothing. The valid→valid release now runs only after the redirections succeeded and were undone, in both the ordinary and the named-descriptor path.
3. **The nameref length evaluated the subscript of an unassigned array.** `i=0; declare -n r='a[i++]'; echo "${#r} i=$i"` incremented `i`. As with `${#a[i++]}`, an unassigned array now yields `0` (or the `set -u` error) without evaluation.
4. **An empty key was not fatal through a nameref.** For an initialized associative array, `${#r}` with `r='a[$k]'` and `k=` reported the error and continued. It now stops the command line with status 1, like `${#a[$k]}`.
5. **`coproc ]] [[ 1 ]]` ran.** GNU rejects an unquoted `]]` in command position, including `]] x` and `coproc ]]`. The simple-command parser now does too, and `"]]"`, `echo ]]` and `x=1 ]]` still run. Remaining difference: `coproc x ]]` still runs in Tonari, while Bash reports a syntax error.
6. **Locale restoration order.** GNU flushes the whole temporary scope and only then runs each variable's hook, the last assignment first. The `LC_TIME` hook sees the restored value, while the `LC_ALL` and `LANG` hooks consult private copies that earlier hooks still see as the command's values. So `LC_TIME=bad_A; LC_ALL=C LC_TIME=C true` warns once, and the reversed prefix warns twice. Tonari now records the prefix or local declaration order and replays the hooks with that view. A 285-case sweep matched Bash: 15 prefix shapes × 3 command kinds × 6 initial states, plus locals and inherited values.
7. **An inherited invalid `LC_TIME` bypassed validation.** The restore shortcut compared against an unvalidated startup value. Only a selection that was put into effect is now reused, so with `LC_TIME=bad_A` in the environment, `LC_TIME=fr_FR.UTF-8 true` warns once and keeps `janvier`, as in Bash.
8. **The compatibility guide overclaimed.** The inner-failure rule applies to braced `${…}` lookups. The unbraced `outer[inner[-10]]` is an arithmetic operand, which both shells read as 0.
9. **The compatibility guide lacked three rules:** the empty associative key length (`declare -A a` versus `declare -A a=()`), the locale restoration warnings, and the private descriptor minimums.

Timings were unchanged from `86c5aab` ([measurements](benchmarks.md#round3-locale-order)). An earlier draft kept the whole locale view per restore. The per-command cost rose from 8 ms to 9 ms for 20,000 `LC_TIME=C true`, so only restored variables are copied. *Corrected in Round 4:* those copies are taken before the shortcut, not after it.

`86c5aab` に対する第 3 回レビュー（macOS arm64、GNU Bash 5.3.20）で指摘された 9 件をすべて修正した。回帰は `ShellTests.test_round2_trace_fd_subscript_coproc_and_locale_restoration` で防ぎ、このテストは `86c5aab` では失敗する。

1. **永続前置代入が解放済みのトレース先を再選択**: POSIX モードの `BASH_XTRACEFD= BASH_XTRACEFD=7 :` で、空値が呼び出し元の fd 7 を一時的な束縛と同様に残していた。永続束縛は何も隠さないため、空値で GNU の `xtrace_reset` と同じく直ちに閉じる。
2. **リダイレクト失敗で呼び出し元のトレース先を閉じる**: 有効値から有効値への解放を、リダイレクトの成功と取り消しの後に行う（通常経路と名前付き fd 経路の両方）。
3. **未代入配列でも名前参照の長さが添字を評価**: `${#a[i++]}` と同じく、未代入なら評価せず `0`（`set -u` ではエラー）を返す。
4. **名前参照経由の空キーが致命的でない**: 初期化済み連想配列では `${#a[$k]}` と同じく終了値 1 でコマンド行を止める。
5. **`coproc ]] [[ 1 ]]` が実行される**: コマンド位置の引用なしの `]]` を構文エラーにする。`"]]"`、`echo ]]`、`x=1 ]]` は実行される。`coproc x ]]` だけは Bash が構文エラー、Tonari は実行する差が残る。
6. **ロケール復元の順序**: GNU は一時スコープの値をすべて戻してから、後ろの代入から順にフックを実行する。`LC_TIME` のフックは戻した値を読み、`LC_ALL` と `LANG` は内部の写しを使う。前置代入・ローカル宣言の順序を記録して同じ見え方で再現し、285 ケースで Bash と一致した。
7. **継承された無効な `LC_TIME` が検証を素通り**: 近道は実際に有効になった選択だけを再利用する。
8. **互換性ガイドの記述過多**: 内部失敗の規則は波括弧付きの `${…}` に限る。波括弧なしの `outer[inner[-10]]` は両シェルとも 0 として読む。
9. **互換性ガイドの不足**: 連想配列の空キー長、ロケール復元の警告、内部 fd の下限列を追記した。

性能は `86c5aab` と同じだった。途中の版は復元のたびにロケール変数を複製して 8 ms → 9 ms になったため、復元された変数だけを複製するようにした（第 4 回で訂正: 複製は近道の判定より前に行われる）。

## 2026-12-11 · Round 2 review of the overnight fix batch / 夜間修正の第 2 回レビュー対応

The incremental Round 2 review of `8f63f7c` (macOS arm64, GNU Bash 5.3.20) reported ten findings. All are fixed in the follow-up commit and covered by `ShellTests.test_round2_trace_fd_subscript_coproc_and_locale_restoration`:

1. **Redirect undo reopened a released trace sink.** `exec 7>&1; BASH_XTRACEFD=7; set -o posix; BASH_XTRACEFD= : 7>&-; echo stale >&7` printed `stale`. The persistent prefix released fd 7 while the redirection held a saved copy. The prefix and the permanent release now run before the redirection saves descriptors, so undo restores a closed fd 7.
2. **A redirection changed which intermediate fd survived.** The redirected path applied only the final assignment; the unredirected path closed the previous fd on every valid assignment. Both now use `step_prefix_trace_fd`. `BASH_XTRACEFD=8 BASH_XTRACEFD= true >/dev/null` closes fd 8 and `BASH_XTRACEFD=8 BASH_XTRACEFD=9 true` keeps it, with or without a redirection, as in Bash.
3. **Reattachment claimed a reused descriptor.** After `f(){ exec 7>&-; exec 7>&1; }; BASH_XTRACEFD=8 f 4>&1`, undo reattached the caller's sink to the function's new fd 7 by number, so `unset BASH_XTRACEFD` closed it. Reattachment now requires that the undo restored that descriptor. This is an intentional difference: Bash closes fd 7 in both forms ([compatibility guide](compatibility.md#invocation-dynamic-variables)).
4. **`${#r}` re-expanded a stored subscript as shell syntax.** With `declare -n r='a[${k:=0}]'`, the length assigned `k`; `'a[$(…)]'` ran the command. The length now uses the stored-subscript evaluator of `"$r"` and fails with `invalid indirect array subscript`.
5. **Arithmetic nameref reads swallowed inner subscript errors.** `read_name` now evaluates the stored index first and maps only the outer element's range error to an unset value.
6. **Special-array element lengths ignored live and rebound arrays.** `has_assigned_value` consults `BASH_ALIASES`/`BASH_CMDS`, a stored binding that replaced an unset special array, and the unset state of `GROUPS` and `FUNCNAME`. A sweep of 11 special arrays × {initial, unset, unset+reassigned} × {top level, function} matched Bash except for the `BASH_SOURCE` file name and translated messages.
7. **`coproc ]] { :; }` ran.** `]]` is now a reserved coprocess name (status 2); every other reserved word matched Bash.
8. **Restoring an invalid `LC_TIME` reused the pre-command locale and could omit its warning.** Restoration now retries each restored variable (see item 8 below; the order was corrected in Round 3).
9. **The month-name tests skipped silently.** The locale check normalized `de_DE.UTF-8` to `dede.utf8`. It now uses `de_de.utf8` and asserts on macOS that the locales exist.
10. **These notes described earlier behavior.** Items 4, 5, 7 and 8 below now match the implementation in both languages.

**Observation, cause unconfirmed (2026-12-11):** Tonari 0.2.4 (`/opt/homebrew/opt/tonari/libexec/tonari/bash`, `BASH_VERSION=5.2.0(1)-tonari`) ran a Claude Code tool command that wrote a script through `cat > perf.sh <<'EOF'` and then piped a loop into a multi-line single-quoted `python3 -c '…'` argument. It printed `tonari: warning: here-document reached end of input (wanted 'EOF')` and ran nothing. Bash was expected to write the file and run the loop. Replaying the same text from a file or through `-c` in Tonari 0.2.4, the current build and GNU Bash 5.3.20 did not reproduce it, so the tool's command wrapping may be involved. 原因未確認: Claude Code のツール経由で、引用付きヒアドキュメントの後に複数行の単一引用符引数を含むパイプラインを続けたコマンドが、終端 `EOF` を見つけられず何も実行しなかった。同じ本文をファイルや `-c` で再実行しても再現しない。

**Not changed (pre-existing, outside this batch, cause confirmed):** in POSIX mode, `run_ordered` installs a regular builtin's redirections before it expands the prefix assignments. `exec 8>&1 9>&1; set -o posix; BASH_XTRACEFD=8 BASH_XTRACEFD=9 true 9>&-; echo a >&8` therefore warns that fd 9 is invalid and closes fd 8 in Tonari, both at `8f63f7c` and after this batch, while Bash prints `a`. A Bash-compatible fix needs the prefix applied before that ordered redirection path.

`8f63f7c` に対する第 2 回の差分レビュー（macOS arm64、GNU Bash 5.3.20）で指摘された 10 件をすべて修正し、`ShellTests.test_round2_trace_fd_subscript_coproc_and_locale_restoration` で回帰を防ぐ。

1. **復元で解放済みのトレース先が復活**: POSIX 特殊組み込みの永続前置代入が fd 7 を解放した後、リダイレクトの退避コピーから fd 7 が戻っていた。前置代入と恒久的な解放をリダイレクトの退避より前に行う。
2. **リダイレクトの有無で途中の fd の扱いが変わる**: リダイレクトありは最終値のみ、なしは有効値ごとに前の fd を閉じていた。両経路を `step_prefix_trace_fd` に統一し、Bash と同じく `8 → 空` では 8 を閉じ、`8 → 9` では 8 を残す。
3. **再利用された番号への再接続**: 関数内で fd 7 を閉じて開き直した後、復元処理が番号だけで呼び出し元のトレース先とみなし、`unset BASH_XTRACEFD` が関数の新しい fd 7 を閉じていた。復元処理が実際に戻した記述子にだけ再接続する。Bash はどちらの形でも fd 7 を閉じるが、Tonari は記述子の所有権を優先する（意図した差）。
4. **`${#r}` が格納添字をシェル展開していた**: `a[${k:=0}]` で `k` へ代入し、`a[$(…)]` ではコマンドを実行していた。`"$r"` と同じ格納添字の評価器を使い、`invalid indirect array subscript` で失敗させる。
5. **算術の名前参照が内側の添字エラーを握りつぶす**: 添字を先に評価し、外側要素の範囲外だけを未設定扱いにする。
6. **特殊配列の要素長**: `BASH_ALIASES`・`BASH_CMDS` の実テーブル、unset 後に再代入した配列、`GROUPS`・`FUNCNAME` の unset 状態を参照する。特殊配列 11 種 × 3 状態 × 2 文脈で、ファイル名と翻訳文言以外は Bash と一致した。
7. **`coproc ]] { :; }`**: `]]` を予約語として構文エラー（終了 2）にした。他の予約語も Bash と一致。
8. **無効な `LC_TIME` の復元**: 復元した変数ごとに再試行する（下記 8 を参照。順序は第 3 回で訂正）。
9. **月名テストのスキップ**: ロケール名の正規化を `de_de.utf8` に直し、macOS ではロケールの存在を確認する。
10. **この記録の記述**: 下記 4・5・7・8 を実装に合わせて日英とも修正した。

**別件（今回は未修正・既存・原因確認済み）**: POSIX モードの `run_ordered` は通常の組み込みのリダイレクトを前置代入の展開より先に適用する。そのため `exec 8>&1 9>&1; set -o posix; BASH_XTRACEFD=8 BASH_XTRACEFD=9 true 9>&-; echo a >&8` は修正前後とも fd 9 を無効と警告して fd 8 を閉じ、Bash は `a` を出力する。

## 2026-12-11 · Overnight compatibility fixes and GNU Bash 5.3.20 defect catalog / 夜間互換探索の修正と GNU Bash 5.3.20 側不具合の記録

An overnight compatibility and scaling sweep (2,303 rounds across `scale` 1,075/1,075 functions with zero scaling regressions and `compat` 1,228/1,459 functions) surfaced 8 genuine Tonari compatibility gaps against GNU Bash 5.3.20 and 6 cases where GNU Bash 5.3.20 itself is demonstrably wrong. All 8 Tonari fixes land with `+0 B` local release delta (`3,025,008 B` → `3,025,008 B`):

1. **Assignment words before `()` (`src/parser.rs`)**: Unquoted assignment words (`foo=bar()`, `a+=b()`, `a[0]=b()`) no longer enter `function(false)` without the `function` keyword (syntax error status 2, matching Bash), while `function foo=bar`, `1=2()`, and `[0]=b()` continue to work.
2. **Dynamic `coproc` name expansion (`src/parser.rs`, `src/parser/ast.rs`, `src/eval.rs`)**: `Command::Coprocess` stores `Option<Word>` (excluding reserved words like `if`/`then`/`do` from acting as a coproc name), expands dynamic or quoted names as a scalar at runtime (fast-pathing `Word::Literal` without `Expansion`), and diagnoses invalid identifiers with status 1.
3. **Negative subscripts on non-array scalars and single-eval `${#a[...]}` (`src/session/array.rs`, `src/session.rs`, `src/word/modifier.rs`, `src/arithmetic/data.rs`)**: Added `read_last_index` / `read_relative_index` / `resolve_read_index` so reads (`${a[-1]}`, `${PATH[-1]}`, `$(( a[-1] ))`) and lengths (`${#a[-1]}`, `${#a[1-2]}`, `a=(); ${#a[-1]}`) reject negative subscripts on scalars and empty arrays while assignment targets (`a[-1]=x`, `printf -v 'a[-1]'`, `read 'a[-1]'`) still promote scalars to index 0. In `word::modifier::value`, consolidating `${#base[index]}` into a single pass fixes double arithmetic evaluation on `${#a[i++]}` (and skips evaluation on unset/unassigned arrays, matching Bash), avoids cloning stored elements via `stored_indexed_element`, and formats lengths with `itoa::Buffer` (`1.15–1.22x` faster than the first working version on 4 KiB elements, `0.34–0.35x` Bash; [Measurements](benchmarks.md#compat-overnight-findings)).
4. **Associative empty subscript in parameter expansion (`src/word/modifier.rs`)**: `${seen[$p]}` and its modifiers (`:-0`, `:+yes`, `:?boom`, `set -u`) emit `seen: bad array subscript` and treat the value as unset instead of aborting the whole RHS expansion (so `seen[$p]=$(( ${seen[$p]:-0} + 1 ))` reaches the fatal LHS subscript error). `${#seen[$p]}` returns `0` without a diagnostic only while the map has no assigned value; for an initialized map it reports `[$p]: bad array subscript` and exits 1, as GNU Bash 5.3.20 does.
5. **High-fd placement for `PrivateFile` (`src/execute/fd.rs`)**: `PrivateFile::new`, `PrivateFile::duplicate`, and `protect` place internal descriptors at `PRIVATE_FD_MAX` (255) in one `fcntl(F_DUPFD_CLOEXEC)` call, falling back across a fixed list of minimums (`255, 128, 64, 32, 16, 11, 10, 3`). Each minimum costs one call unless the returned descriptor is reserved by the redirect list; under a low `ulimit -n` the search can reach the eighth minimum, as `ulimit -n 10; . /dev/null` does. It never scans the descriptor range one number at a time, and it leaves fd 10 free so `exec {fd}>/dev/null` inside a script file yields `fd=10`.
6. **Non-regular files in `history -r` / `history -n` (`src/history/commands.rs`)**: Reject `!meta.is_file()` (such as `/dev/null` and FIFOs) with `EINVAL` (status 1), matching GNU Readline’s `read_history_range`.
7. **Prefix `BASH_XTRACEFD` ordering before redirections (`src/execute/builtin.rs`, `src/execute/named_fd.rs`, `src/session.rs`)**: Builtin and `exec` prefix assignments to `BASH_XTRACEFD` validate against the pre-redirect descriptor table before redirects open or close descriptors, and restore before redirect undo (so `BASH_XTRACEFD=4 exec 4>&2` warns while `exec 4>&2; BASH_XTRACEFD=4 true 4>&-; echo still >&4` succeeds without closing fd 4). Redirected and unredirected commands share one transition per prefix assignment (`Session::step_prefix_trace_fd`): a valid value keeps the intermediate descriptor open, as GNU `xtrace_set` does, and an empty value closes it. The prefix is applied before the redirection saves descriptors, so a sink that the prefix closes or that a POSIX special builtin releases stays closed after redirect undo. Undo reattaches the caller's sink only to a descriptor it actually restored.
8. **`LC_TIME` setlocale warning scope (`src/session.rs`)**: Only a non-empty invalid `LC_ALL`, or (when `LC_ALL` is unset/empty) `LC_TIME`, emits a setlocale warning. Setting `LANG` or clearing/unsetting `LC_ALL` establishes the `LANG` base and retries `LC_TIME` silently. Restoring a prefix or local scope first restores every value, then runs each restored variable's hook, the last prefix assignment or local declaration first (*corrected in Round 3*); the `LC_TIME` hook reads the live value, while the `LC_ALL` and `LANG` hooks update copies that earlier hooks still see as the command's values: a restored invalid `LC_TIME` warns again, and the failure keeps the locale that was in effect during the command (`LC_TIME=bad_A; LC_TIME=C true` warns twice and leaves month names in the C locale).

All 6 GNU Bash 5.3.20 defects surfaced during the same sweep (ANSI-C `$'...'` quote escaping inside associative subscripts, `SIGSEGV` on unbounded recursive functions, macOS `tr_TR.UTF-8` `${var^}`/`${var^^}`, macOS `LC_ALL=C` `printf '%S'`/`'%lS'` `EILSEQ` UB, `wait` leaking `this_shell_builtin` into the next command’s `$(...)` `SIGCHLD` trap timing, and `wait %1` marking finished jobs notified in `wait_for_job` while deferring deletion to a later cleanup pass so `;` vs newline diverge), plus GNU’s `set -u` `${#a[0]}` scalar bug surfaced in review, are preserved as intentional Tonari behavior in [the compatibility guide](compatibility.md#intentional-differences--tonari-が採用する動作) with regression tests in `ShellTests.test_intentional_differences_where_bash_53_is_wrong` and `ShellTests.test_overnight_compat_fixes_match_bash`.

夜間探索（`scale` 1,075/1,075 関数完走・性能退行 0 件、`compat` 1,228/1,459 関数）から見つかった Tonari 側の互換修正 8 件を `+0 B`（`3,025,008 B` のまま）で一括反映し、GNU Bash 5.3.20 側が明らかに誤っている 6 件を [互換性ガイド](compatibility.md#intentional-differences--tonari-が採用する動作) と回帰テストに記録した。

1. **代入語による `foo=bar()` 関数定義の拒否**: `function` キーワードなしの `foo=bar()`・`a+=b()`・`a[0]=b()` を構文エラー（終了 2）にし、`function foo=bar`・`1=2()`・`[0]=b()` は維持した。
2. **`coproc` 名の展開と予約語除外**: `Command::Coprocess` に `Option<Word>` を持たせて予約語を除外し、`coproc CP_$i { ... }` や引用付き名前を実行時にスカラ展開して識別子検証する（`Word::Literal` は `Expansion` を省く）。
3. **非配列スカラへの負添字参照と `${#a[...]}` の単一評価・ゼロコピー化**: 参照専用の `read_last_index` / `read_relative_index` / `resolve_read_index` を導入し、代入時のスカラ→配列変換を保ったまま `${a[-1]}`・`${PATH[-1]}`・`${#a[-1]}` を正しく拒否する。あわせて `${#base[index]}` の添字二重評価（`${#a[i++]}`）を解消し、`stored_indexed_element` と `itoa::Buffer` で 4 KiB 要素の文字数取得を初回修正版比 **1.15〜1.22 倍高速化（Bash 比 0.34〜0.35x）**した。[実測値](benchmarks.md#compat-overnight-findings)
4. **連想配列の空キー展開**: `${seen[$p]}` 系を警告＋未設定扱いに統一し、`${seen[$p]:-0}` 等と `seen[$p]=$(( ${seen[$p]:-0} + 1 ))` の左辺エラーを Bash と揃えた。`${#seen[$p]}` が無警告で `0` を返すのは値が一つも代入されていない連想配列だけで、要素のある連想配列では `[$p]: bad array subscript` を出して終了値 1 で止まる（GNU Bash 5.3.20 と同じ）。
5. **スクリプト FD の高位配置**: `PrivateFile` を 1 回の `fcntl(F_DUPFD_CLOEXEC, 255)` で高位へ移し、失敗時は固定の下限列 `255, 128, 64, 32, 16, 11, 10, 3` を順に試す。リダイレクトが予約した番号に当たらなければ下限ごとに 1 回の呼び出しで済み、低い `ulimit -n` では `ulimit -n 10; . /dev/null` のように 8 番目の下限まで進む。番号を 1 つずつ走査することはない。スクリプト実行中でも `exec {fd}>/dev/null` が `fd=10` から割り当たる。
6. **`history -r` / `-n` の非通常ファイル拒否**: `/dev/null` や FIFO など `!meta.is_file()` を `EINVAL`（終了 1）で拒否した。
7. **前置 `BASH_XTRACEFD` のリダイレクト前検証**: 組み込み・`exec` の前置 `BASH_XTRACEFD` をリダイレクト適用前に検証し、リダイレクト復元前に戻すことで `BASH_XTRACEFD=4 exec 4>&2` と `exec 4>&2; BASH_XTRACEFD=4 true 4>&-` の双方を一致させた。リダイレクトの有無にかかわらず前置代入ごとに同じ遷移（`Session::step_prefix_trace_fd`）を適用し、有効な値では途中の記述子を開いたまま残し（GNU の `xtrace_set` と同じ）、空文字では閉じる。前置代入はリダイレクトが記述子を退避する前に適用するため、前置代入が閉じた記述子や POSIX 特殊組み込みが手放した記述子はリダイレクトの復元後も閉じたままになる。呼び出し元のトレース先は、復元処理が実際に戻した記述子にだけ再接続する。
8. **`LC_TIME` 警告の範囲**: 無効な非空の `LC_ALL`、または `LC_ALL` が空/未設定のときの `LC_TIME` だけが `setlocale` 警告を出す。`LANG` の変更と `LC_ALL` の解除は `LANG` を基準に設定してから `LC_TIME` を無警告で再試行する。前置代入やローカル変数のスコープ復元では、すべての値を戻してから、前置代入・ローカル宣言の後ろから順に変数ごとのフックを実行する（第 3 回で訂正）。`LC_TIME` のフックは現在値を読み、`LC_ALL` と `LANG` は自身のフックが動くまでコマンド中の値として扱う。無効な `LC_TIME` を復元すると再び警告し、失敗した場合はコマンド実行中のロケールを保つ（`LC_TIME=bad_A; LC_TIME=C true` は警告 2 回で、月名は C ロケールのまま）。

同時に確認した Bash 5.3.20 側の不具合 6 件（連想添字内 `$'a\'b'` の誤解析、無限再帰での `SIGSEGV`、macOS `tr_TR.UTF-8` の `${var^}`/`${var^^}`、macOS `printf '%S'`/`'%lS'` の未定義動作、`wait` 直後のコマンド置換への `this_shell_builtin` リーク、`wait %1` の `;` と改行でのジョブ削除不整合）は Tonari の正しい挙動を維持し、証拠と回帰テストを残した。

## 2026-12-10 · Single-scan `PATH` misses and shebang-probe guard / 未発見コマンドの重複 `PATH` 走査解消と不要 `#!` 探索の抑止

When a missing `PATH` command fell back to a child process, Tonari previously scanned every `PATH` directory **three times** on piped `stderr` or observed traps (`hash::resolve_command` in `run_simple`, `hash::search` in `start`, and `External::for_words`), and **two times** on pipelines such as `missing | :` (entering `start` directly through `start_raw`, then `External::for_words`), serialized the entire child environment for an empty candidate list, and then probed `missing_interpreter(Path::new(cmd_name))` in `report_exec_error` — opening any unrelated same-named file in the current directory (e.g., a symlink to `/dev/fd/3` advanced a caller-owned descriptor by 256 bytes and reported `126: bad interpreter` instead of `127: command not found`).

Three surgical changes resolve all of these for `+0 B` local release delta (`3,025,008 B`):
1. `PreparedCommand::missing_path` records an `Err(hash::Absent)` result from `run_simple` or `start`, reducing piped `stderr` / trap fallback from 3 scans to 1 and pipelines from 2 scans to 1 across `start`, `prepare_missing_hook`, and `External::for_words`.
2. `External::for_words` skips `Environment::prepare` when `search_paths` is `Some(&[])` (zero `execve` candidates).
3. `report_exec_error` guards `missing_interpreter(path)` with `!missing_command`, while `External::exec_mode` tracks `found_file` so a confirmed executable whose shebang names a missing interpreter passes `missing_command = false` (preserving `126: bad interpreter`) while a genuine `PATH` miss never opens a CWD file. Keeping pipe `stderr` diagnostics in the child preserves exact blocking, foreground `SIGINT`, inherited `SIGPIPE` mask, and external `SIGPIPE` semantics (`ShellTests.test_missing_command_pipe_stderr_preserves_sigpipe_and_long_diagnostics`; [Measurements](benchmarks.md#missing-command-pipe-stderr)).

未発見コマンドが子プロセス経路へフォールバックするとき、従来はパイプ `stderr`・`trap ':' USR1` で `run_simple`・`start`・`External::for_words` の **3 回**、パイプライン `missing | :` では `start`・`External::for_words` の **2 回** `PATH` 全件を走査し、さらに候補ゼロなのに `Environment::prepare` を実行していた。加えて `report_exec_error` が `missing_command == true` でも `missing_interpreter` を呼んでいたため、`.` が `PATH` 外でもカレントディレクトリの同名ファイル（`/dev/fd/3` へのシンボリックリンク等）を 256 B 読み進めて `126: bad interpreter` を返す不具合があった。

`PreparedCommand::missing_path` でフォールバック時の走査を 3 回→1 回（パイプラインは 2 回→1 回）にまとめ、候補ゼロ時の環境構築を省略し、`report_exec_error` の `#!` 検査を `!missing_command` でガードしつつ実在ファイルの `ENOENT`（欠損インタプリタ）は `found_file` で `126: bad interpreter` を維持した（ローカル release 増分 `+0 B`）。パイプ `stderr` の診断出力自体は子プロセスに維持することで、競合ブロッキング・`SIGINT`・継承 `SIGPIPE` マスク・外部 `SIGPIPE` の正確な挙動を保ったまま、1,024 件相対 `PATH` の未発見連打を **1.89〜1.91 倍高速化（Bash 比 0.81x）**、パイプラインを **1.32 倍高速化（Bash 比 0.99x）**した。[実測値](benchmarks.md#missing-command-pipe-stderr)

## 2026-12-10 · Pre-existing bugs surfaced by independent source review / 独立ソースレビューで見つかった既存不具合の修正

An independent blind source review surfaced six pre-existing defects and one avoidable double scan on `main` (`2c78748`), fixed together with `+16 B` local release delta (`2,991,904 B` → `2,991,920 B`).

1. **`Session::copy_existing_scalar` stale environment and collation state**: `export x=old; y=new; /usr/bin/printenv x; x=$y; /usr/bin/printenv x` reused the cached child environment because `copy_existing_scalar` mutated `self.variables.entries` via `get_disjoint_mut` without bumping `env_generation` or `collate_generation` (leaving `LC_COLLATE=$v` stale too). `copy_existing_scalar` now updates `collate_generation`, `env_generation`, and `allexport` caches whenever `assign_existing` succeeds, checking `Variables::reaches_child_with` directly on the already-fetched destination entry so unexported copies avoid a second hash lookup (`ShellTests.test_scalar_copy_refreshes_child_env_and_collation`).
2. **`complete -pr` precedence**: `completion_spec::apply` and `run` gave `-r` precedence over `-p`, deleting entries (or the whole registry when no operands were passed) instead of printing them. Matching GNU Bash 5.3.20, `-p` now takes precedence over `-r` (`ShellTests.test_complete_pr_lookup_nonregular_empty_command_and_histcmd_attr`).
3. **Shared Bash extglob bug on `*@(a|)` / `*+(a|)` and single `Atom::Choice` double scan**: In `pattern::extended`, `Atom::Star` omitted `value.len()` before `Atom::Group(b'@' | b'+', _) | Atom::Choice(_)`, reproducing GNU Bash 5.3.20's false negative on `p='*@(a|)'; [[ b == $p ]]`. Including `value.len()` (while keeping `Atom::Group(b'!', _)` negation rules intact) fixes `*@(a|)` and `*+(a|)` and simplifies `independent()`. To keep prefix trims such as `${s#\*@(*b|)a}` and nested transparent groups such as `*@(@(*b)|)a` fast on long subjects, `endings_from` and `repeat_ends` propagate entire sets of starting positions through `@`/`?`/`+`/`*` groups in one pass, and `run_prefix` takes a single bounded-slice pass for finite-width patterns (plus a direct zero-allocation scan for `[Atom::Choice]`) while probing exponentially growing char-boundary prefixes only for unbounded shortest trims. Separately, `matches_in_locale` handles `[Atom::Choice(options)]` in a single short-circuiting exact-equality pass (`options.iter().any(|s| s.as_ref() == value)`), removing a redundant full scan (`ShellTests.test_extglob_star_followed_by_nullable_choice_or_plus_matches_empty_suffix`; [Measurements](benchmarks.md#source-review-preexisting)).
4. **Smaller compatibility fixes**: `execute::lookup` PATH queries now accept any non-directory file (`mode & S_IFMT != S_IFDIR`) through the normal execute-permission and single-result non-POSIX fallback ranking (so `/dev/null` is retained as fallback while an executable FIFO later in `PATH` still outranks a non-executable FIFO earlier in `PATH`); empty command execution (`execute::external`) routes through `report_exec_error` so `unset PATH; ""` reports `No such file or directory` while normal `PATH` reports `command not found`; `dynamic::integer_attribute` now includes `HISTCMD` so `HISTCMD=99; ${HISTCMD@a}` retains `i` (`ShellTests.test_complete_pr_lookup_nonregular_empty_command_and_histcmd_attr`).

独立ソースレビューで `main`（`2c78748`）既存コードから見つかった 6 件の不具合と 1 件の二重走査を `+16 B` でまとめて修正した。

1. **`copy_existing_scalar` の環境・照合キャッシュ更新漏れ**: `get_disjoint_mut` で直接書き換えた際に `env_generation` と `collate_generation` を進めていなかったため、`export x=old; x=$y` や `LC_COLLATE=$v` で古い状態が残っていた。代入成功時に取得済みエントリから `reaches_child_with` で直接判定し、二重検索を避けつつ両世代と `allexport` キャッシュを更新するようにした。
2. **`complete -pr` の優先順位**: GNU Bash 5.3.20 と一致させ、`-p` を `-r` より優先して削除せず表示するようにした。
3. **`*@(a|)` / `*+(a|)` の Bash 共通不具合修正と単一 `Atom::Choice` 二重走査解消**: `Atom::Star` の後ろに空一致可能な `@`/`+`/`Choice` が来るとき末尾位置 `value.len()` を候補に含めるようにし（`!(...)` の既存仕様は維持）、開始位置集合の一括伝搬（`endings_from` / `repeat_ends`）と有界パターンの単一パス化・非有界最短除去の指数探索で、透過グループを含むパターンでの二次時間劣化や有界ミスマッチの重複走査を防いだ。あわせて単一 `Atom::Choice` を 1 回の短絡完全一致で済ませて K=32〜128 の `case` 照合を 1.39〜2.07 倍高速化した。[実測値](benchmarks.md#source-review-preexisting)
4. **その他の小差分修正**: `execute::lookup` の PATH 探索でディレクトリ以外のファイルを通常ファイルと同じ実行権限判定・非 POSIX フォールバック順位に通し（`/dev/null` を保持しつつ `0600` FIFO より後続の `0700` FIFO を優先）、`unset PATH; ""` を `report_exec_error` 経由にして `No such file or directory` 診断を合わせ、`dynamic::integer_attribute` に `HISTCMD` を追加した。

## 2026-12-10 · `/dev/null` redirect cache, parameter expansion fast paths, `: $((...))`, `arr+=("$x")`, and extended `eval` / `/dev/null` リダイレクトキャッシュ・パラメータ展開・`: $((...))`・配列追記・拡張 `eval` の高速化

A fifth optimization pass cleared the remaining shell-internal hotspots from the 257-round overnight scan for a net local release delta of `+32 B` (`3,008,448` → `3,008,480 B`).

1. **Stateless `/dev/null` redirect fast paths and `literal_builtin` with literal redirects**: macOS `sample` showed 79–89% of wall time in `printf ... >/dev/null` and `unset _x 2>/dev/null` went into `open("/dev/null")` on every loop iteration. A first prototype kept persistent `PrivateFile` descriptors for `/dev/null`, but independent review (`7dd9f7c`) showed that any persistent fd remains visible to `[[ -c /dev/fd/10 ]]`, shifts `{fd}` allocation, can collide with pending `: >/dev/null 2>&12` redirections, and bypasses `EMFILE` when 63 of 64 fds are already open. The final implementation keeps **zero persistent FDs**: `null_device_available()` verifies `/dev/null` once and closes the probe fd immediately, `writable_null_flags()` rejects read-only `1</dev/null`, and `reserve_null_descriptors(dest)` proves two spare descriptors exist under `RLIMIT_NOFILE` via two `fcntl(F_DUPFD_CLOEXEC)` + `close` calls before eliding `open`/`dup2`/`write` for `PlainOutput`, `silent_redirect`, or `SilenceStderr`-guarded `unset`/`kill 2>/dev/null`. `PreparedCommand::literal_builtin` also allows `refresh_from` parameter reuse on `printf`/`echo`/`:`/`[`/`test` with literal redirects and caps prefix-assignment templates at 8 entries to avoid quadratic duplicate scans. Verify with `ShellTests.test_devnull_redirect_cache_respects_ulimit_fd_protection_and_errors` and `ShellTests.test_overnight_review_regressions`.
2. **Parameter alternative, slice, case conversion, and literal replacement fast paths**: `execute::resolve_simple_rhs` and `assign_existing_word` now cover `${S:-d}`/`${S-d}`/`${S:+a}`/`${S+a}` (guarded by `plain_prefix_operand` so live `PIPESTATUS` etc. never read stale backing slots), O(`off + len`) ASCII-prefix `${S:off:len}` with arithmetic-only whitespace `[' ', '\t', '\n', '\r']`, non-Turkic ASCII empty-pattern case conversion (`${S,,}`, `${S^^}`, etc., excluding collation variables), and exact-literal replacement (`${S/a/b}`, `${S//a/b}`, `${S/#a/b}`, `${S/%a/b}`, falling back on `nocasematch`, collation destinations, and `&`/`\` for `patsub_replacement`). Verify with `ShellTests.test_parameter_alternative_slice_case_and_replace_fast_paths` and `ShellTests.test_overnight_review_regressions`.
3. **`: $((expr))`, single-element `arr+=("$x")`, and `Variables::replace_or_insert`**: `execute::run_simple_words` evaluates single-argument `: $((expr))` through `expression.compiled(session, true)` when quoted or under default `IFS` (preserving field splitting of `$_` under custom `IFS`), updating `$_` in place; `execute::run_array_assignment` pushes literal or strictly double-quoted `arr+=("$x")` directly into `Elements::Dense`/`Records`; `Variables::replace_or_insert` updates existing prefix bindings in place without invalidating the sparse `environment_names` index (eliminating a 65,536-variable rescan regression flagged in review). Verify with `ShellTests.test_colon_arithmetic_and_single_array_append_fast_paths`.
4. **Extended plain `eval` assignments**: `input::eval::plain_eval_assignment` handles existing scalar updates/appends, genuinely unset lowercase new scalars (`Session::assign_new_plain_literal`, keeping uppercase dynamic/synthesized names like `RANDOM`, `GROUPS`, `PS4`, `OPTERR` on the full setter path), and non-negative decimal `arr[i]=val` updates. Verify with `ShellTests.test_eval_new_append_and_indexed_fast_paths` and `ShellTests.test_overnight_review_regressions`. A trial reusing `spare_bindings` in `Session::enter_scope` cut 10,000 `HashMap` allocations across 10,000 `local` function calls but showed no wall-time improvement (16.74 → 17.00 ms) and was discarded. [Measurements and heap counts](benchmarks.md#overnight-pack-five)

257 巡の夜間探索で残っていたシェル内部ホットスポットを一掃した（初回レビュー `7dd9f7c` の指摘 20 件を一括修正済み）。

1. **永続 FD を持たない `/dev/null` リダイレクト高速化とリテラルリダイレクト付き `literal_builtin`**: `sample` で `printf >/dev/null` や `unset 2>/dev/null` の 79〜89% が毎回の `open("/dev/null")` に費やされていた。初版では `PrivateFile` で永続キャッシュしたが、独立レビューで `[[ -c /dev/fd/10 ]]` への露出、`{fd}` 番号のずれ、`: >/dev/null 2>&12` との衝突、63/64 FD 使用時の `EMFILE` 回避が判明した。最終版は永続 FD を一切残さず、`null_device_available()` で初回のみ文字デバイスを確認して即閉じ、`writable_null_flags()` で読取専用 `1</dev/null` を除外し、`reserve_null_descriptors(dest)` で 2 枠の `RLIMIT_NOFILE` 余裕を確かめたうえで `PlainOutput`・`silent_redirect`・`SilenceStderr` 保護下の `unset`/`kill 2>/dev/null` の `open`/`dup2`/`write` を省く。あわせて `literal_builtin` の前置代入テンプレートは 8 件以下に制限し二次時間走査を防いだ。
2. **代替値・スライス・大小文字変換・リテラル置換のゼロ確保経路**: `${S:-d}`/`${S:+a}`（`plain_prefix_operand` で `PIPESTATUS` 等の動的変数を除外）、必要長のみ ASCII 判定する O(`off + len`) `${S:off:len}`（算術空白 `[' ', '\t', '\n', '\r']` のみ許容）、照合ロケール変数を除外した非トルコ語 ASCII 大小文字変換、`nocasematch`・照合変数・`&`/`\` をフォールバックする完全リテラル置換を追加した。
3. **`: $((expr))`・単一要素 `arr+=("$x")`・`Variables::replace_or_insert`**: `: $((expr))` は引用付きまたは既定 `IFS` のときのみ直接評価して `$_` の分割互換性を保ち、`arr+=("$x")` はリテラルまたは厳密な二重引用のみ高速追記する。また `bind_variables`/`restore_binding` は `DerefMut` 経由で `environment_names` 疎キャッシュを消さない `Variables::replace_or_insert` へ改めた。
4. **拡張 `eval` 代入と不採用試作**: 新規変数の直接挿入は小文字開始の通常変数に限定し、`RANDOM`/`GROUPS`/`PS4+=`/`OPTERR+=` 等の動的・合成変数は通常経路へ残した。`enter_scope` での `spare_bindings` 再利用は時間改善がなく不採用とした。[実測値と再現入力](benchmarks.md#overnight-pack-five)

## 2026-12-10 · Associative/indexed access, in-place array join, plain `eval` assignment, and trim fast paths / 連想・添字配列アクセス、配列結合、単純 `eval` 代入、トリム展開の高速化

Four further allocation-heavy shell paths from the overnight scan were given zero-allocation in-place fast paths on Apple Silicon (`+16,528 B` local release delta, one Mach-O page, `2,991,920` → `3,008,448 B`).

1. **Associative & indexed element reads and associative writes (`r="${MAP[key$k]}"`, `r="${arr[$k]}"`, `B["k$k"]="${A[k$k]}"`)**: `Assoc::set_borrowed` updates an existing entry's `Text` in place via `Text::assign` without allocating a fresh key `Box<str>` or value `String`, and `Session::stored_assoc_element` / `Session::stored_indexed_element` borrow elements directly for ordinary non-builtin arrays. `execute::expand_simple_key` expands single-variable subscripts into a 128 B stack buffer (allowing simple outer quotes on LHS `B["k$k"]=` / `B['k$k']=` while keeping RHS `${MAP[...]}` unquoted; unset, array, and dynamic variables fall back cleanly via `referenced_scalar`). Verify with `ShellTests.test_assoc_and_indexed_fast_read_write_edge_cases`.
2. **In-place array join (`s="${arr[*]}"`, `s="${arr[@]}"`)**: `Elements::join_into` and `Session::assign_existing_joined_array` temporarily take the destination scalar's `String` buffer, clear it, and join elements in place using either `' '` (for `[@]`) or the first UTF-8 character of `self.ifs()` encoded on the stack (for `[*]`), guarding against self-assignment, `allexport`, `nounset`, builtin/live arrays, and attribute-bearing targets. Verify with `ShellTests.test_array_join_fast_assign_respects_ifs_at_star_empty_and_self`.
3. **Plain single-line `eval` scalar assignment (`eval "v_$k=hello"`)**: When `xtrace`, `verbose`, command/DEBUG traps, and alias expansion are all inactive, `input::eval::builtin` checks `plain_eval_assignment` (`name=plain_bytes` or `name='single_quoted'`) and delegates directly to `Session::assign_existing_literal`, skipping lexing, parsing, and AST construction for hot dynamic variable updates while falling back on new variables, tilde, attributes, or multi-statement inputs. Verify with `ShellTests.test_eval_plain_assignment_fast_path_respects_guards_and_quotes`.
4. **Parameter prefix/suffix trim (`#`, `##`, `%`, `%%`)**: `execute::simple_trim_needle` recognizes exact literal needles (`Word::Literal` or glob-free `Word::Expanded`) and single-`*` wildcard needles (`*needle` for `#`/`##`, `needle*` for `%`/`%%`, including mixed quoted `Part::Text` fragments such as `${P#*"a?b"}` while treating `Word::Literal("*foo")` strictly as an exact literal). `resolve_simple_rhs` slices the borrowed scalar directly with `strip_prefix`/`strip_suffix`/`find`/`rfind`, staging short values on the stack for safe self-trims (`r="${r#*/}"`). Verify with `ShellTests.test_trim_fast_assign_handles_wildcard_literal_quoted_self_and_fallback`. [Measurements and heap counts](benchmarks.md#overnight-pack-four)

夜間探索で見つかった残りの高頻度確保パス 4 件に、インプレースのゼロ確保高速経路を追加した（ローカル release 差分 `+16,528 B` = Mach-O 1 ページ）。

1. **連想・添字配列の要素参照と連想配列の上書き代入**: `Assoc::set_borrowed` と `Text::assign` で既存キーの値をインプレース更新し、`Session::stored_assoc_element` / `stored_indexed_element` で通常配列の要素を借用参照する。`expand_simple_key` は単一変数を含む添字を 128 B スタックバッファへ展開し、未設定・配列・動的変数は `referenced_scalar` で通常経路へフォールバックする。
2. **配列結合のインプレース代入（`s="${arr[*]}"` / `s="${arr[@]}"`）**: 代入先変数の既存 `String` バッファを一時取り出しして `Elements::join_into` で再利用する。`[@]` は常に空白、`[*]` は `self.ifs()` 先頭 UTF-8 文字（空 `IFS` は空文字）をスタック上で組み立てる。
3. **単純 `eval` 代入の直接実行（`eval "v_$k=hello"`）**: `xtrace`/`verbose`/コマンド・DEBUG トラップ/エイリアス展開がすべて無効なとき、`plain_eval_assignment` で単純な 1 行代入（プレーン文字または単一引用）を検出し、字句解析・構文解析を省いて `assign_existing_literal` へ直接渡す。
4. **前後トリム展開（`#`/`##`/`%`/`%%`）**: `simple_trim_needle` で完全リテラル（`Word::Literal` または glob メタ文字なし）および単一 `*` の前後ワイルドカード（引用済み `Part::Text` 混在を含む）を抽出し、`strip_prefix`/`strip_suffix`/`find`/`rfind` で直接スライスする（自己トリム `r="${r#*/}"` も安全に処理）。[実測値と再現入力](benchmarks.md#overnight-pack-four)

## 2026-12-10 · Unquoted scalar fast path, direct extglob groups, O(1) signal lookup, and indexed array assignment / 引用なし変数再利用・extglob 直接照合・シグナル O(1) 解決・配列代入の高速化

Four more shell-internal hotspots from the 257-round overnight scan were resolved together for a net binary growth of +16 B (`2,991,904` → `2,991,920 B`).

1. **Unquoted single-field parameters in `literal_builtin`**: `Word::stored_single_field_parameter` accepts an unquoted `$var`/`${var}` when `IFS` is default, the stored scalar is nonempty, and its bytes contain no whitespace/control or glob/escape characters (`*`, `?`, `[`, `(`, `\`). This lets `while [ $i -lt N ]` and `echo $x` reuse the `PreparedCommand::literal_builtin` argv slots in place while falling back cleanly if the variable becomes empty, splits, globs, or `IFS` changes (`ShellTests.test_unquoted_single_field_fast_path_respects_ifs_glob_and_empty`).
2. **Direct `@(...)` and `?(...)` extglob matching**: `pattern::extended::matches_in_locale` previously routed `[Atom::Group(b'@' | b'?', _)]` through `endings`, allocating `Vec`s per alternative (8–9 allocations per match). Factoring the tail matcher into `match_atoms_slice` evaluates trailing `@(...)` and `?(...)` alternatives directly on the stack without heap allocations, preserving `period` handling and falling back to `endings` for complex shapes (`ShellTests.test_extglob_direct_group_matches_dotfile_and_nested_alternatives`).
3. **`trap` signal lookup and entry storage**: `traps::signals::number` now uses binary search on `SIGNALS` for numeric inputs and a stack-uppercased match table for standard names (preserving `SIGEXIT` rejection and Linux `RTMIN`/`RTMAX` offsets). Storing `Entry.original` inline as `Option<libc::sigaction>` and sharing a single thread-local `Rc<str>` for empty ignore commands removes per-signal heap allocations during `trap '' ...; trap - ...` (`ShellTests.test_trap_signal_number_lookup_and_ignored_reset`).
4. **Dynamic indexed array assignment (`a[$i]=$i`, `a[i]=$i`)**: `execute::assign_existing_word` and `Session::assign_existing_indexed` now handle plain non-negative decimal subscripts (literal or identifier/`$var` resolving to `plain_decimal`) on existing ordinary indexed arrays with plain scalar RHS, bypassing `SimpleCommand` / `prepare_expanded` allocation churn while leaving octal, negative, indirect arithmetic names, associative arrays, and readonly/integer/nameref targets on the full path (`ShellTests.test_indexed_array_fast_assign_handles_octal_negative_assoc_and_aliasing`). [Measurements and heap counts](benchmarks.md#overnight-pack-three)

257 巡の夜間探索からさらに 4 件のシェル内部ホットスポットを一括改善した（サイズ増分 `+16 B`）。

1. **引用なし単純変数の `literal_builtin` 再利用**: `IFS` が既定かつ値が非空で空白・glob・エスケープ文字を含まない `$x` / `${x}` を `Word::stored_single_field_parameter` で受け入れ、`while [ $i -lt N ]` や `echo $x` の引数スロットをインプレース再利用する。
2. **extglob `@(...)` / `?(...)` の直接照合**: 末尾の単一 `@(...)`・`?(...)` グループを `endings` の `Vec` 確保に通さず `match_atoms_slice` でスタック上直接照合し、1 照合あたり 8〜9 回の確保をゼロ化した。
3. **`trap` の O(1) シグナル解決と確保削減**: `signals::number` を数値の二分探索＋標準名の直接 `match` に変更し、`Entry.original` の `Option<libc::sigaction>` 直置きと空コマンド `""` の `Rc` 共有で反復設定・解除時の確保をほぼゼロ化した。
4. **動的添字配列代入 `a[$i]=$i` / `a[i]=$i`**: 既存の通常インデックス配列への非負 10 進添字・単純スカラ右辺の代入を `assign_existing_word` で直接処理し、1 反復 9 回の確保を 1 回へ削減した（8 進数・負添字・間接名・連想配列・`readonly` 等は通常経路へフォールバック）。[実測値と再現入力](benchmarks.md#overnight-pack-three)

## 2026-12-10 · Literal fast paths for `IFS= read` and quoted `[` / `test` loops / `IFS= read` と引用付き `[` / `test` ループの高速経路

Two further findings from the same overnight sweep (`src/eval.rs::call_with_bindings` and `read` loops) traced back to `PreparedCommand::literal_builtin` and command-prefix binding churn.

First, `while IFS= read -r line` bypassed `PreparedCommand::literal_builtin` solely because of its literal prefix assignment (`IFS=`), causing 12 heap allocations per line compared with 0.04/line for `while read -r line`. `literal_builtin` now accepts simple literal scalar prefix assignments on non-special builtins (distinct plain identifiers excluding `PATH` and `POSIXLY_CORRECT`), and `run_literal` falls back to normal expansion whenever the builtin is shadowed/disabled or any prefix name becomes readonly, nameref, or integer. In `Session::bind_variables` and `Session::restore_binding`, overwriting an existing entry via `get_mut` avoids re-allocating a `Box<str>` key on every bind and restore. Verify with `ShellTests.test_literal_prefix_builtin_respects_attributes_and_restores`.

Second, `while [ "$i" -lt N ]` and `test "$a" = "$b"` bypassed `literal_builtin` because quoted scalar parameter reuse (`refresh_from`) only listed `printf`, `echo`, and `:`. Including `[` and `test` eliminates 5 heap allocations per iteration (copying into the reused `String` slots in place). Verify with `ShellTests.test_literal_quoted_bracket_and_test_follow_live_bindings`. A separate check on `command -v env >/dev/null` (`0.99x` Bash) showed 99.2% of samples in kernel syscalls (`__open` 50.7%, `stat` 19.7%, `faccessat` 17.9%), matching Bash's OS cost. [Measurements and heap counts](benchmarks.md#overnight-literal-builtins)

同じ夜間探索で見つかったループ内確保 2 件の原因は、`PreparedCommand::literal_builtin` の適用漏れと前置代入時のキー再確保だった。

`while IFS= read -r line` は前置代入 `IFS=` があるだけで `literal_builtin` から外れ、1 行あたり 12 回確保していた（`IFS=` なしは 0.04 回/行）。非スペシャルビルトインの単純リテラル前置代入（`PATH`・`POSIXLY_CORRECT` 以外の重複しない識別子）を `literal_builtin` で受け入れ、実行時に `readonly`・`nameref`・`integer` や関数上書きがあれば通常経路へ戻すようにした。あわせて `Session::bind_variables` と `restore_binding` で既存変数を `get_mut` で差し替え、毎回の `Box<str>` キー確保を省いた。

また `while [ "$i" -lt N ]` や `test "$a" = "$b"` は、引用付き変数のインプレース再利用対象に `[` と `test` が入っていなかったため 1 反復 6 回確保していた。両者を追加して 1 反復あたり 5 回の確保を削減した。なお `command -v env >/dev/null`（Bash 比 `0.99x`）は `sample` で 99.2% がカーネル syscall（`__open`・`stat`・`faccessat`）であり OS 律速と確認した。[実測値と再現入力](benchmarks.md#overnight-literal-builtins)

## 2026-12-10 · Long-PATH missing commands and repeated `complete` registrations / 長い PATH での未発見コマンド探索と `complete` 反復登録の高速化

A profile-guided overnight sweep (257 rounds across 263 functions using OpenCode + local Qwen4 35B, deduplicated by macOS `sample` CPU hotspot signatures and `count-heap.c` allocation counters) surfaced two clear shell costs on Apple Silicon.

When a command is absent across a long `PATH`, `hash::resolve_command` already confirms `Err(hash::Absent)` in the parent. Previously, any redirection such as `2>/dev/null` or `>/dev/null 2>&1` bypassed the parent fast path, built a full `Vec<CString>` of every `PATH` entry in `External::for_words`, forked a child, and ran `execve` plus a follow-up `is_file()` `stat` on every entry. `External::for_words` now pre-filters `PATH` candidates with the stack-buffered `lookup::Candidate` and `stat` (`lookup::candidate_mode`), skipping `ENOENT`/`ENOTDIR`/`S_IFDIR` with zero heap allocations and stopping at the first executable regular file while retaining non-executable files and stat errors for exact `exec_mode` diagnostics. In addition, when `Err(hash::Absent)` occurs in the parent with no job group or command traps and only a validated `/dev/null` discard redirect (`2>/dev/null`, `>/dev/null 2>&1`, or `>/dev/null` when the parent can report stderr), Tonari returns 127 without forking. Verify with `ShellTests.test_missing_command_null_redirects_and_path_search_edge_cases`. [Measurements and heap counts](benchmarks.md#overnight-path-and-complete)

`complete` registrations previously cloned all operand command names twice (`Request::parse` and `Request::targets`) and inserted fresh `Cow::Owned` keys into `BTreeMap<Target<'static>, Registered>` even when overwriting existing names. Borrowing `operands: &'a [String]` in `Request<'a>` and splitting `Registry` into `commands: BTreeMap<String, Registered>` plus three special slots (`-D`/`-E`/`-I`) lets overwrites, lookups, `compopt`, and removals operate on `&str` with zero key allocations while preserving exact output and lookup precedence. Verify with `ShellTests.test_complete_overwrite_and_target_order_matches_bash`. A separate stack-buffer trial for small sourced files (`< 512 B` in `input::file_script`) cut 256 heap allocations across 256 `. file` calls but showed no wall-time improvement (5.36 vs 5.34 ms) and was discarded. [Measurements and heap counts](benchmarks.md#overnight-path-and-complete)

プロファイル駆動の夜間探索（OpenCode + ローカル Qwen4 35B による 257 巡・263 関数、`sample` の CPU ホットスポット指紋と `count-heap.c` で重複排除）で、2 件の大きなコストを特定した。

長い `PATH` で存在しないコマンドを実行すると、親の `hash::resolve_command` が既に `Err(hash::Absent)` を確定しているにもかかわらず、`2>/dev/null` や `>/dev/null 2>&1` が付くだけで親の早期返却を外れ、`External::for_words` が全 `PATH` 要素の `CString` を確保して `fork` し、子で全要素へ `execve` と `stat` をやり直していた。`External::for_words` でスタックバッファ `lookup::Candidate` と `stat` を使って存在しない項目やディレクトリを 0 確保で飛ばし、最初の実行可能ファイルで打ち切るようにした（非実行ファイル・bad `#!`・権限エラーの診断は維持）。さらに親で `Err(hash::Absent)` かつ検証済み `/dev/null` リダイレクト（`2>/dev/null`、`>/dev/null 2>&1`、および親出力可能な `>/dev/null`）のときは `fork` せず 127 を返す。

また `complete` の登録では、`Request::parse` と `Request::targets` でコマンド名を二重複製したうえ、既存コマンドの上書き時も毎回キーを再確保していた。`Request<'a>` で引数スライスを借用し、`Registry` をコマンド用 `BTreeMap<String, Registered>` と特殊 3 枠（`-D`/`-E`/`-I`）に分けることで、上書き・検索・削除を 0 確保化した。あわせて試した小規模 `. file`（512 B 未満）のスタック読み込みは時間差が出なかったため不採用とした。[実測値と再現入力](benchmarks.md#overnight-path-and-complete)

## 2026-12-08 · Home directory completion on Pengwin / Pengwin のホームディレクトリ補完

In a fresh 80×42 login PTY on Linux amd64, `/usr/libexec/tonari/bash` 0.2.4 and main `2c78748` both showed eight of 19 home directories after `cd ~/<Tab>`. A second Tab, typing `Documents`, and pressing Enter twice changed to `~/Documents`. With Pengwin’s `"\e[B": history-search-forward` inputrc binding, pressing ↓ on the first page instead dismissed it despite the on-screen selection hint. The shell reported `5.2.0(1)-tonari` with `printf '%s\n' "${BASH_VERSION-}"`. The reported absence of the **first** page has not been reproduced.

Linux amd64 の Pengwin でログイン端末を開き、`cd ~/` に続けて Tab を押すと、インストール版と上記コミットの両方で候補19件の先頭8件が表示された。Tab をもう一度押し、`Documents` を入力して Enter を2回押すと移動できた。一方、Pengwin の inputrc では最初の一覧で案内どおりに ↓ を押すと、選択に入らず一覧が消えた。報告にあった「最初の Tab で候補が見えない」症状の原因は未確認。

The editor used an explicit history binding to rule out a ↓ selection, even when inputrc repeated the default action. The corrected check recognizes ↓ in both cursor-key modes and checks its assigned action. Verify selection, the resulting working directory and a custom Down action with `python3 tests/shell.py target/debug/tonari -k cd_home_tab_with_explicit`. [Native PTY timings](benchmarks.md#home-tab-pengwin)

inputrc で ↓ に既定と同じ履歴操作を指定した場合も、エディタが候補選択から除外していた。修正後は端末が送る2種類の ↓ と割り当て先の操作を確認する。上記の端末試験で、候補選択、Enter 後の移動先、↓ に別の操作を割り当てた場合を検証できる。[実機の端末計測](benchmarks.md#home-tab-pengwin)

## 2026-12-07 · Validated amd64 findings / amd64 で検証した夜間の所見

A successful `cd .` can invalidate an automatically hashed relative executable even when the directory itself stays the same. Mode bits, broken links, ACLs and noexec mounts affect which entries survive. Linux can share the lookup of a common parent directory for the file-type checks. After closing its temporary descriptor, Tonari checks effective execute permission through each original spelling and immediately removes stale entries. `BASH_CMDS`, `hash -t`, and invoking the command all observe the result. GNU Bash 5.2.37 can keep the obsolete spelling and fail to run an executable in the next PATH directory. Verify with `ShellTests.test_cd_rechecks_mixed_relative_hashes_in_shared_directory` and `ShellTests.test_cd_drops_stale_relative_hash_before_a_later_file_appears`. [Measurements and reproductions](benchmarks.md#amd64-overnight-fixes)

同じ場所への `cd .` でも、相対 PATH から自動登録したファイルは、削除・権限変更などで使えなくなる。Linux 版ではファイル種別の確認で親ディレクトリを共有し、一時 FD を閉じたあと元のパスで実効実行権限を確認する。無効な登録をその場で消すため、次の PATH にあるコマンドを実行できる。明示指定した `hash -p` の登録は維持する。[実測・回帰入力](benchmarks.md#amd64-overnight-fixes)

During independent review, the initial prototype at `/tmp/tonari-hash-dec07.NdDhZtJW/candidate` (Tonari 0.2.4, `BASH_VERSION=5.2.0(1)-tonari`, snapshot `bf5e51b`) reproducibly kept a dangling `bin/q3 -> /proc/self/fd/3/leaf` after `cd`. The temporary lookup descriptor made the path appear executable. The expected fallback command succeeded on the baseline. The prototype instead exited 127. The corrected ordering also passed with a different PATH prefix, with a genuinely inherited directory descriptor and at the Linux symlink traversal limit. The executable regression is `ShellTests.test_cd_cannot_resolve_hashes_through_its_own_temporary_fd`. [Verified revision and tests](benchmarks.md#amd64-overnight-fixes)

独立レビュー中、初回試作の `cd` が一時FD経由で切れたリンクを有効と判定した。基準版は次の PATH のコマンドで成功したが、試作は誤った登録を残し127で失敗した。原因は一時FDを開いた状態で到達性を判定したことだった。元の入力と別の接頭辞の両方で修正を確認した。[検証した版と試験](benchmarks.md#amd64-overnight-fixes)

A one-name `mapfile -t hits < <(compgen -A variable bench_var_)` exposed the cost of a FIFO wake helper on Linux. Opening an anonymous pipe on pipefs through `/dev/fd/N` does not wait for a peer. Opening a named FIFO through the same spelling can block and must continue reaping children. Check the filesystem type, preserve the actual open and its flags, and retain child status polling on both paths. Verify with a delayed writer in `ShellTests.test_blocked_fifo_open_collects_other_children`, a producer status check and the one-line `printf` control. [Timings and syscall traces](benchmarks.md#amd64-overnight-fixes)

変数1件で見えた差の主因は Linux のプロセス置換で起動する補助スレッドだった。匿名パイプは相手の接続を待たずに開ける。同じ `/dev/fd/N` 表記でも名前付き FIFO は待つことがある。実際のファイルシステムを確認し、通常の open と子の終了状態の回収を維持する。遅延させた書き手、`wait` の終了値、`printf` を生産側にした入力で検証できる。[実測・システムコール](benchmarks.md#amd64-overnight-fixes)

The first collector spent 327 rounds on 12 fallback benchmarks. After their first measurements, 315 were repeat runs. Keep coverage across restarts using the Tonari and Bash binary digests and the benchmark source revision. Give each discovery case one completed measurement, exclude previously measured scripts even if the model changes the levels, and retire confirmed mechanisms from discovery. Use deliberate, labelled repetitions for verification. A real one-round OpenCode run rejected a Bash diagnostic, measured an unused fallback and recorded the live checkout SHA. Its seed disappeared from the next queue. The default interval is zero and discovery stops when the queue is empty. [Runner, replay and resume check](native-2026-12-06-amd64/verified-findings.zip)

初版は固定ベンチ12種を327回実行し、315回が重複だった。今は両シェルのバイナリとベンチ側コミットが同じなら過去の結果を引き継ぐ。測定済みの入力、数値だけ替えた同じ式、確認済みの2所見を除外し、未測定の候補を1件ずつ進める。言い換えられた任意のシェルコードの意味まで自動判定できるわけではない。作業ツリーの SHA は各巡の開始・終了時に別途記録する。[再開の検証](native-2026-12-06-amd64/verified-findings.zip)

The same validation on Pengwin also exposed a pre-existing PTY test race. In `ShellTests.test_export_completion_tab_submits_array_variable_name`, type `save QQQ_AR<Tab><Enter>` and check the output file. A prompt redraw sometimes arrived before the file existed. With the host inputrc, `/tmp/tonari-hash-dec07.NdDhZtJW/before` and `fresh` (Tonari 0.2.4) missed the file in 14/24 and 19/24 trials, respectively. GNU Bash 5.2.37 passed 24/24. Waiting for output from a subsequent command made all three pass 24/24. The final Ubuntu 24.04 full suite also passed. [Test environments and terminal control](native-2026-12-06-amd64/verified-findings.zip)

Pengwin では同じ端末試験で `save QQQ_AR<Tab><Enter>` の直後に出力ファイルがまだ無いことがあった。ローカルの inputrc で基準版は24回中14回、変更後は19回再現した。次のコマンドの出力を待ってから確認すると両版・Bash とも24回すべて成功した。[再現入力と環境](native-2026-12-06-amd64/verified-findings.zip)

On the merged source, testing an all-relative table and an all-explicit table missed the cost of mixing them. Filtering a sorted table *before* taking a bounded sample can visit every key. Limit the probe before filtering and measure small groups at both ends of a large table. Keep the directory descriptor closed while validating reachability. The mixed regression test also crosses into another relative parent and back. [Scaling controls and final timings](benchmarks.md#amd64-mixed-hash-review)

相対登録だけの表と明示登録だけの表では、両者を混ぜた場合の余分な走査を検出できなかった。抽出してから件数を制限すると、抽出対象が少ないほど多くのキーに触れる。抽出前に探索範囲を絞り、少数の該当キーが先頭・末尾にある両方を測る。[比較条件と最終実測](benchmarks.md#amd64-mixed-hash-review)

## 2026-12-07 · Reviewing the amd64 overnight run / amd64 夜間計測の読み方

Group repeated fallbacks by workload before ranking. The first ten rows of the original morning ranking all measured relative command hashes. The 512-name control reinforced the earlier finding about rechecking valid relative paths on `cd`. A smaller difference in `mapfile` with `compgen` and process substitution changed direction between one and 256 matching names on both CPUs, including an independent replay. Attribute that difference to the complete input until its component costs have been measured. [Native measurements and replay](benchmarks.md#amd64-overnight-382)

朝の上位10行はすべて相対コマンドハッシュだった。既存ベンチへの切り替えで同じ入力を繰り返すので、入力単位でまとめてから順位を読む。登録512件の対照でも `cd` 時の再検査の負荷を確認した。別の変数列挙では一致が1件と256件で両シェルの速度関係が逆転した。プロセス置換と `mapfile` を含むため、各処理への帰属には個別の計測が要る。[実測と再現手順](benchmarks.md#amd64-overnight-382)

Rounds 56 and 80 changed the positional parameters with `set --` during setup. The timed driver then sourced `"$1"`, which named an empty log in one case and a log containing the command `x` in the other. The preflight sourced a literal filename and missed the change. To verify, create `x.log` and run `set -- ./x.log; . "$1"` in the recorded Tonari build and Bash. Both returned 0 for the empty file and 127 with a diagnostic for a file containing `x` followed by a newline. Exclude those generated inputs when investigating shell compatibility.

第56・80巡は準備処理の `set --` が位置引数を変更した。本計測の `. "$1"` がログを読み、空なら終了値0、中身が `x` なら診断と127を返した。固定ファイル名を使う事前検査では見つからず、両シェルで同じ結果を再現した。この2件は実験側の入力不備として扱う。

## 2026-12-06 · Relative command hashes on native amd64 / amd64 実機での相対コマンド探索

OpenCode/Qwen chose absolute and relative `PATH` entries as a comparison. It predicted a delay with relative paths, but attributed it to lookup of the final command. With 16 calls to `cd .` and one child launch, increasing the number of valid cached names from 1 to 256 added about 13.5 ms on a Ryzen 9 5950X under WSL2. The absolute-path control stayed within 0.03 ms on each CPU. In `src/execute/hash.rs`, `Table::directory_changed` checks each automatic relative entry after a directory change. Any proposal to skip these checks needs to preserve the handling of files removed or replaced between commands. [Native measurements, input and scaling control](benchmarks.md#amd64-qwen-hash)

OpenCode の Qwen は絶対・相対 `PATH` の比較を選び、相対側が遅くなると予測した。理由に挙げたのは最後のコマンド探索だった。`cd .` を16回、子の実行を1回に固定して、有効な登録名だけを1件から256件に増やすと、Ryzen 9 5950X の WSL2 では相対側が約13.5 ms 遅くなった。絶対側の差は各 CPU で0.03 ms 以内だった。`Table::directory_changed` はディレクトリ移動のたび、自動登録された相対パスを1件ずつ検査する。検査を省く案では、コマンド間にファイルを削除・置換した場合の動作も照合する。[実機計測・入力・登録件数による対照](benchmarks.md#amd64-qwen-hash)

In a separate generated array-slice trial, both shells printed the expected three fields at both input levels. The fixture had assigned `N=1` during setup, so both measured the same slice. Declare the runner's input read-only before sourcing the setup and inspect the expression that consumes it. Replay the setup failure with `N=2 bash -c 'readonly N; N=1'`. [Rejected proposal in the pilot archive](native-2026-12-06-amd64/hash-cd-pilot.zip)

別の配列スライス案では、両シェルとも両条件で期待した3フィールドを出力した。しかし準備処理が `N=1` を代入したため、同じスライスを2回測っていた。準備処理の前に実験変数を読み取り専用にし、その変数を使う式も確認する。上記の Bash コマンドで上書きの拒否を再現できる。[棄却した入力](native-2026-12-06-amd64/hash-cd-pilot.zip)

## 2026-12-06 · Machine code in the amd64 package / amd64 配布物の機械語

The published generic amd64 executable grew by 28,640 B between v0.2.3 and v0.2.4. Its `.text` grew by 29,195 B, while other file contents together shrank by 555 B. Use `stat -L` on the installed entry point and `size -A -d` on its target to verify. For a symbol-level comparison, build both tags with `TONARI_AMD64_BASELINE=generic` and a linker map. The default x86-64-v3 benchmark build uses a different CPU setting. [Package sections and native measurements](benchmarks.md#amd64-size-024)

amd64 の公式配布物は v0.2.3 から v0.2.4 で 28,640 B 増えた。内訳は機械語が 29,195 B 増、その他の合計が 555 B 減。インストールしたコマンドはシンボリックリンクのため、実体の長さは `stat -L`、セクション別のバイト数は `size -A -d` で確認する。関数別に比べる際は両タグを Debian パッケージと同じ `TONARI_AMD64_BASELINE=generic` でビルドし、リンクマップを取る。既定の計測ビルドは x86-64-v3 を使用する。[配布物の内訳と実機計測](benchmarks.md#amd64-size-024)

On Linux, large generated destructors include copies of the allocator’s fallback code. Sharing the two calls that return blocks to dlmalloc reduced the complete generic binary by 48,544 B on the Ryzen host. Sharing the entire release and resize paths saved more bytes but slowed the 2,000-path string loop in both runs. Train each variant with its own PGO counters and check both script throughput and key-to-display time. [Allocator trials](benchmarks.md#amd64-size-024)

Linux の大きなデストラクタには、下位アロケータに領域を返す機械語が繰り返し入る。dlmalloc に返す2か所だけを共通化すると、Ryzen 実機で配布用ビルドが 48,544 B 縮んだ。解放・再確保を丸ごと共通化した案では、2,000件のパスを処理するループが2回とも遅くなった。試作ごとに PGO を取り直し、スクリプトの処理時間とキーを押してから表示されるまでを両方測る。[試作のサイズと応答時間](benchmarks.md#amd64-size-024)

In the follow-up on the same binaries, the initial 5 µs increase for fixed-word completion did not repeat on either logical CPU. Time both Tab alone and Tab followed immediately by another key, and confirm the actual arguments on Enter. A second name for the baseline executable gives a same-code control for small PTY differences. [Driver and samples](native-2026-12-04-memory/amd64-size-024-pty.zip)

同じバイナリを使った追試では、固定語補完で見えた 5 µs の増加はどちらの論理 CPU でも再現しなかった。Tab 単独と、Tab の直後にもう1文字打つ場合を別々に測り、Enter で渡った引数を確認する。数 µs の差を見るときは、同一バイナリを別名でも実行すると測定のばらつきと比較できる。[再現手順と実測値](native-2026-12-04-memory/amd64-size-024-pty.zip)

After the PTY follow-up on 2026-12-06, we selected the shared fallback for Linux amd64. The allocator computes the original layout at each call site and shares the call to dlmalloc. [Decision and measurements](benchmarks.md#amd64-size-024)

2026-12-06 の端末計測を受け、Linux amd64 で下位アロケータへの解放処理を共通化した。解放時のサイズとアラインメントは各呼び出し元で従来どおり求める。[採用判断と比較](benchmarks.md#amd64-size-024)

A freshly trained allocator-only build reproduced a small first-Tab delay. On first use, a large fixed `complete -W` list has no sorted index. Searching once for the first possible prefix lets the shell skip earlier fields. If that hit is inside a field, resume after the next separator. Checking every interior occurrence slows lists of paths, and searching backward for the field start rereads long names. Verify Tab alone and with a queued key, including duplicates, custom IFS and a long nonmatching field. [Final sizes and first-Tab controls](benchmarks.md#amd64-first-tab)

アロケータだけ変えて PGO を取り直すと、固定語の初回 Tab に小さな遅れが再現した。長い `complete -W` リストの初回には整列済み索引がないため、接頭辞が最初に出現する位置まで一度だけ進める。語中で見つけたら次の区切りから従来の語照合を続ける。語中の出現を毎回調べるとパス一覧で遅くなり、語頭へ読み戻すと長い単語で遅くなる。重複・変更した `IFS`・長い不一致語を含め、Tab 単独と続けてキーを打つ場合の両方で確かめた。[最終サイズと補完の実測](benchmarks.md#amd64-first-tab)

During validation on 2026-12-06, a single-CPU Ubuntu 24.04 amd64 container ran `/usr/bin/tonari` (0.2.4, runtime `e7dc7bf`). In `python3 tests/shell.py /usr/bin/tonari ShellTests.test_process_substitution_wait_visible_to_inner_and_outer_wait`, a gated background job exited with 3 and a process substitution exited with 42. The CHLD trap printed the inner wait status twice. The test expected `T42W3/isfast0` and received `T42T42W3/isfast0`, with status zero and empty stderr. This occurred in 11/48 baseline and 44/48 allocator-only trials. A second interleaved run on logical CPU 6 saw it in 90/96 freshly trained v0.2.4 trials and 86/96 allocator-only trials. The cause is unconfirmed.

2026-12-06、Ubuntu 24.04 amd64 コンテナで CPU を1個に固定して `/usr/bin/tonari`（0.2.4、実装 `e7dc7bf`）を試験した。上記のテストで、終了値 3 のジョブと終了値 42 のプロセス置換を待つと、CHLD トラップ内の `wait` の結果が2回出た。期待値は `T42W3/isfast0`、実測は `T42T42W3/isfast0` で、終了値は 0、標準エラーは空。変更前で 48 回中 11 回、アロケータだけ変更した版で 44 回再現した。論理 CPU 6 で順番を入れ替えた追試では、PGO を取り直した v0.2.4 が 96 回中 90 回、アロケータ変更版が 86 回だった。原因未確認。

## 2026-12-07 · Reviewing the local main audit / ローカル main の監査修正を再検証

On an Apple M1, the release built from `6bf5f65` (`/private/tmp/tonari-pr-review.G4XXXtTu/second-initial`, Tonari 0.2.4, `BASH_VERSION=5.2.0(1)-tonari`) repeatedly lost the status of a foreground pipeline member. With three background sleepers, `shopt -s lastpipe; set -o pipefail; (exit 37) | { /bin/sleep .02; :; }` must leave status 37 and `PIPESTATUS=(37 0)`. A nested command had consumed the foreground child via `waitpid(-1)`. The reviewed implementation peeks with `waitid(WNOWAIT)` and reaps registered PIDs. It first checks the newest job when that job owns the pending PID. The original wildcard-reaping measurement below describes the superseded implementation. Changing the availability of a saved PID according to the last background PID or foreground wait made two equivalent pipelines behave differently. The final review retained the original audit’s single delivery to an explicit wait-next query.

The same release treated an exact filename as a permanent completion miss. With files `q` and `qexample`, type `printf '<%s>\\n' q`, pause, type `e`, then Right and Enter. The corrected shell prints `<qexample>`. Ctrl-C during history verification now discards the remaining lines of a paste. A trace descriptor replaced with `exec 9>second` remains the trace destination. Closing or moving it before reuse in the same command relinquishes ownership. Changing the target of a locale nameref updates the range matcher on its next use. The shell suite checks the resulting argv, files, descriptor and range matches. [Compatibility witnesses](compatibility.md#local-main-audit-review) · [Measurements](benchmarks.md#local-main-audit-review)

同じ M1 の Tonari 0.2.4 で、バックグラウンドに 3 件あると lastpipe の内側で別コマンドを実行した際に先行段の終了状態が失われた。子全体を対象にした回収が原因だった。修正版は終了した PID を消費せずに確認し、ジョブが所有する PID だけを回収する。ファイル名と完全一致した後の追加入力は再検索し、履歴展開を Ctrl-C で取り消したら貼り付けの残りも破棄する。トレース先を同じ番号で開き直した場合と、照合ロケールの名前参照先だけを書き換えた場合も回帰試験で検証した。

The GNU source-derived `encoded-parameter-name` witness caught a here-document regression in `67698c4`. With `x1=not; x=notOK`, the body `${x#${$'x1'%'t'}}` must print `tOK`. The body `${$'x1'}` instead diagnoses an invalid name. GNU Bash parses trim patterns and substitution operands as shell words, while default-value text in the here-document retains literal ANSI-C quote spelling. Here-document expansion sees the current `extquote` option. Ordinary quoted words see the option when their complete input unit is read. Recheck with `python3 tests/compat/source_review.py /path/to/bash target/release/tonari --runs 0 --case encoded-parameter-name`.

展開するヒアドキュメントでも、削除・置換パターンの中と、パラメータ名・既定値の中では引用規則が異なる。Bash 5.3.20 と 5.2 系の互換性試験で、前者の入れ子は `tOK`、最外の引用付き変数名はエラーになることを確認した。

## 2026-12-07 · Whole-shell audit: FD ownership, retained buffers, Bash compatibility and hot paths / 全般監査：FD所有権・保持メモリ・Bash互換・ホットパス

Keep `BASH_XTRACEFD` and `fd_replaced` synchronized in both directions. Closing a previous trace descriptor in `switch_trace_fd` without calling `fd_replaced` left coprocess and process-substitution tables holding stale FD numbers that could double-close a reused descriptor. Conversely, `exec N>&-` cleared coprocess and substitution ownership without clearing `Session.trace_fd` or saved local `scope.trace_fd`. Prefix assignments on `local BASH_XTRACEFD=...` must also move `bindings.trace_fd` rather than `self.trace_fd` into the function scope. Interactive Tab completion with `-W` wordlists can expand process substitutions outside `eval::dispatch`, so `completion_spec::for_tab` now scopes and finishes `session.substitutions` on each candidate pass.

In-place shrinking in `word::replace` (`text.clear()`, `text.retain()`, `replace_range`, `split_off`) and `literal` preallocation could pin multi-megabyte `String` capacities inside variables and arrays; trimming excess capacity above 8 KiB when `len < cap / 4` reduced 50×2.1 MB replacement RSS from 111.3 MB to 9.8 MB. For hot paths, marking safe star-prefixed `extglob` patterns as prefix-independent (when the star is not followed by negation or a nullable group/choice) eliminated an O(N³) substitution fallback, expanding `closes_case_pattern` to accept all `command_position` prefixes removed quadratic token cloning inside `$(...)`, caching `(collate_generation, globasciiranges)` plus invalid locales removed per-statement `newlocale` calls, draining exited jobs via `waitpid(-1, WNOHANG)` when no process substitutions are pending cut `wait -n` polling from O(live) to O(exited), and flattening child `Environment` buffers with generation tracking reduced allocation overhead across large export tables while preserving the 256 KiB cache cap. Non-interactive `set -m` also no longer prints `[job] pid` banners when a controlling tty exists, and `wait -n` honors unconsumed `jobs.finished` entries while preserving single-delivery semantics. [Measurements and binary size](benchmarks.md#audit-2026-12-07)

`BASH_XTRACEFD` と `fd_replaced` の所有権追跡は双方向で揃える必要がある。`switch_trace_fd` で旧 FD を閉じる際に `fd_replaced` を呼ばないとコプロセスやプロセス置換が古い番号を保持して再利用済み FD を二重クローズし、逆に `exec N>&-` で `trace_fd` を無効化しないと別用途で開き直した FD を `unset BASH_XTRACEFD` が閉じてしまう。また対話 Tab 補完の `-W` 展開は `eval::dispatch` の外でプロセス置換を起動し得るため、`completion_spec::for_tab` で置換スコープを回収する。

`word::replace` で巨大文字列を縮小・空化した際に過大な `String` 容量が変数や配列にピン留めされていた問題は、8 KiB 超かつ使用率 1/4 未満で `shrink_to_fit` することで最大 RSS を 111.3 MB から 9.8 MB に抑えた。速度面では、`extglob` 置換の O(N³) フォールバック、`$(...)` 内 `case` の O(N²) 再パース、`globasciiranges` 無効時の毎文 `newlocale`、`Jobs::poll` の生存ジョブ数比例 `waitpid`、および子環境構築時の個別文字列確保をそれぞれ改善した。非対話シェルで `set -m` 実行時に端末が存在すると `[1] PID` が出てしまう既存バグも `Terminal.interactive` の判定で修正し、`wait -n` は未配信の `jobs.finished` を誤診断なく即返しつつ 1 回配信を維持する。[実測値と配布サイズ](benchmarks.md#audit-2026-12-07)

Verified with `cargo test` (152 unit + 4 allocator fork tests), `REFERENCE_BASH=/opt/homebrew/bin/bash python3 tests/shell.py target/release/tonari </dev/null` (764 tests passed), and the `tests/review_*.py` runtime/language/state/editor suites.

## 2026-12-07 · Audit PR review / 監査 PR の検証

On macOS arm64, the local release at `a2725a8` in `/Users/hiro/Projects/tonari-shell-audit/target/release/tonari` identifies itself as `5.2.0(1)-tonari`. With an inherited variable, `unset FOO; echo "${!FOO[1]-ok}"` repeatedly printed `ok`. Bash 5.3.20 reports an invalid indirect expansion. A second witness, `declare -n a='arr[1]'; unset 'a[0]'; declare -p a`, removed the reference after diagnosing the invalid subscript. An unset inherited variable retains an entry to hide its original value. The entry's declaration flag and the specific nameref lookup error decide which operations can proceed.

macOS arm64 の同じ実行ファイルで両方とも再現した。継承した変数を unset すると内部に残る記録を宣言済みと誤認し、間接展開が既定値を返していた。また添字の二重指定を循環参照と同じ経路で扱い、参照変数まで消していた。宣言フラグと解決時のエラーの種類を区別する。

A descriptor name immediately after `>&` or `<&` still belongs to the next redirection. An invalid indirect assignment evaluates its operand before reporting the missing target. The multiline fast path must defer to the grammar when a quoted command line contains list operators. In `(echo a) | true` either 0 or 141 is possible for the writer, depending on when the reader exits. The direct shell and PTY witnesses in `tests/shell.py` cover these cases. [Repeat measurements](benchmarks.md#audit-sweep-2026-12)

`>&`・`<&` の直後でも名前付き FD は次のリダイレクトに属する。無効な間接代入でも診断前に右辺を展開する。引用符とリスト演算子を含む継続行のエラーはその行で報告する。`(echo a) | true` の書き手は実行順序により正常終了と SIGPIPE のどちらもあり得る。回帰試験では実際の終了値と pipefail の整合性を確認する。

<a id="audit-sweep-2026-12"></a>

## 2026-12-06 · Audit sweep: waiting with many jobs, parse restarts and pattern cuts / 総点検: 多数ジョブの待機・解析のやり直し・パターン切り出し

A sweep looked for bugs, slow paths, leaks and excess memory, starting from `b1fc6c6`. Speed had priority. Every change below was compared with GNU Bash 5.3.20 and with the previous build. [Measurements and reproduction](benchmarks.md#audit-sweep-2026-12) · [Regression cases](../tests/shell.py)

- **Waiting with many jobs.** Every foreground wait polled every job with `waitpid`, so 1,000 background jobs made each command cost about 14 ms. One `waitid(P_ALL, …, WNOWAIT)` now tells whether any child changed state, and the full scan runs only then. `wait $!` polls only the requested job first. The SIGCHLD generation is sampled before the wait mask installs its handler, so a status that arrives in between is not lost. [Jobs](../src/jobs.rs) · [Wait loop](../src/execute.rs)
- **Child fds and pipelines.** A forked external command closed its inherited coprocess fds before applying its own redirections, so `/bin/echo x >&"${COPROC[1]}"` failed. The close now runs after the redirections. A final pipeline stage of `true`, `false` or `exit` was finished in the parent and closed the pipe while the writer was still running, so the writer could die from SIGPIPE (status 141). The parent now takes that shortcut only when no live stage writes into it.
- **Reading pipes.** `read` asked `FIONREAD` before every byte on a pipe. It now keeps the queued count and decrements it, so a 400,000-line read loop with a trap fell from 1.76 s to 1.28 s.
- **Completion and hints.** Each inline hint for a command name rescanned the PATH directories. The command-name cache is now a global `Mutex` shared with the hint worker. A worker that cannot take the lock without waiting does a live scan instead of blocking. Listings are capped at 2 MiB per directory and 8 MiB in total, with 32-bit links. After a paste, the history prefix hint remembers the longest prefix shared with any line that missed, so Backspace does not rescan 800,000 lines.
- **Output and memory.** `printf` with eight 10-million-byte fields held the whole 80 MB result before writing it. It now flushes every 64 KiB between format repetitions and stops writing after the first failure (peak RSS 78 → 11 MiB). Temporary `X=1 cmd` bindings reuse a pooled small table.
- **Quadratic parsing.** A multi-line command was reparsed from its first line each time a continuation, array or subshell line arrived. A linear check (`self_contained_words`) now decides whether the accumulated text can already be complete. Parsing 2,000 continued lines fell from 251–632 ms to 5–15 ms, with identical output.
- **Patterns.** Consecutive extglob groups such as `@(a*)@(a*)` kept every ending of every alternative, which grew quadratically (250 MiB for 8,000 bytes). Endings are now merged per atom for star-terminated alternatives and deduplicated when the set grows. Removing a fixed-width suffix from non-ASCII text tried every byte cut. It now tries only the scalar cut and the byte cut. Fuzzing 8 seeds × 300 extglob cases and the fixed-width cases in UTF-8 and C locales found no differences from Bash or the previous build.
- **Bash differences fixed.** `2>&1>file` (the digits after `>&` belong to it), a reserved word after a leading redirection (`>/dev/null if …`), `unset` of a circular nameref, `cd //`, `compgen -X '!(…)'` with extglob, `history -d` ranges, `fc +N`, a pending trap that now runs before the `time` report, vi-insert Alt-Enter and Tab, `\W` for `/` and `//`, `${!name}` for an unset element of a declared array, `${v^^@(a)}`, and writes longer than `INT_MAX`.

**Review follow-up.** An independent review of the branch found three regressions, now fixed with tests that fail on the previous commit. `history -d 1-4` deleted entries before the first remaining one; Bash maps only position 0 there and rejects other out-of-range numbers, naming that endpoint. `${!a[1]=v}` on an unset element tried to assign to an empty name; Bash rejects it as an invalid indirect expansion, and every `?` diagnostic names `!reference` (also for `${!x?msg}`, which differed before this sweep). The fast multi-line check accepted `&& done` and redirections, so `(` followed by `echo x && done` reported its error only after `)`.

**Local Qwen4 35B.** Six whole-tree review sessions and four 16–36 KB diff prompts timed out at the gateway; one request let the model read files until each turn carried the growing transcript. Split into 33 hunks of at most 4 KB, each request returned in 11–27 s. A request for a verdict produced a wrong one: it read a write clamped to `INT_MAX - 1` as data loss, although the caller retries the remainder. Asking instead for four short witnesses and one control per hunk gave 113 runnable scripts. Running them on the previous build, this branch and Bash found no regression; the only differences were PIDs and diagnostic prefixes, and two cases confirmed the `cd //` fix.

Not adopted: boxed associative keys (memory gain but slower lookups), changing the echo-first redraw (intentional), `(( a[-4]=1 ))` returning 0 (Tonari's documented difference), arithmetic errors inside `eval` (needs an error-path redesign), treating `]]` as reserved only in `[[` (the lexer converts reserved words by position), and quadratic paths already 100× faster than Bash (`${s:i:1}` loops, brace ranges).

独立レビューで見つかった3件の後退（`history -d` の範囲、間接参照の診断、`&&` 直後の予約語の報告時期）は、修正前に落ちる回帰試験を付けて直した。ローカル Qwen4 35B は、木全体や大きな差分を渡すとゲートウェイで時間切れになった。4 KB 以下の33塊に分けると1件11〜27秒で返った。判定を頼むと誤った指摘を返したため、塊ごとに短い試験4本と対照1本を書かせ、変更前・変更後・Bash で実行した。113件で後退はなく、差はPIDと診断の接頭辞だけだった。

ジョブが多いと、前景コマンドの待機ごとに全ジョブを `waitpid` で調べていた。`waitid` の `WNOWAIT` で状態変化の有無を1回だけ問い合わせ、変化があるときだけ全件を調べる。複数行のコマンドは行が届くたびに先頭から解析し直していたので、線形の判定で不要な再解析を省いた。extglob の連続グループと非ASCIIの固定幅削除も二次的な処理をなくした。Bash との差は回帰試験で固定し、出力は変更前・変更後・Bash の3者で比較した。

## 2026-12-05 · Size trials and local QA model attribution / サイズ試作とローカルQAのモデル記録

On 2026-12-06 we checked the published executables. The net increase on both Linux architectures came from machine code across the v0.2.4 release. Darwin also gained size reductions from sharing allocator routines and outlining repeated instruction sequences. Compare the two package versions to explain what shipped, and hold the runtime source fixed to measure the outliner. [Release and controlled comparisons](benchmarks.md#published-size-024)

2026-12-06 に公開パッケージを再確認した。Linux 2対象での純増分は機械語に現れ、Mac では Darwin 専用アロケータの共通化と繰り返し命令列の関数化が効いた。リリース全体の差は配布物を展開して測り、コンパイラ設定の効果は同一ソースの比較から読む。[配布物と単独試験の内訳](benchmarks.md#published-size-024)

The pre-release native amd64–Mac gap was about 500 kB. Rebuilding the single commit that added localized calendar output to static Linux accounted for 137,376 B of widening on x86-64, mostly read-only data. Darwin already had the translations in its system library. Later development snapshots again showed about 500 kB when Linux was cross-built on M1. For release decisions, check the architecture and compare the uncompressed executables extracted from successive published tags. The package script rejected copies padded to 3,000,001 B on both Linux architectures. [Size history, calendar witness and package-boundary check](benchmarks.md#published-size-gap) · [Native Linux follow-up](distribution-size.md#linux-size-followup)

公開前はネイティブの Linux amd64 と Mac の差も約 500 KB だった。静的 Linux で曜日や月名を各言語で表示できるようにしたコミットだけを再ビルドすると、x86-64 は主に読み取り専用データで 137,376 B 増えた。Mac は以前から OS の翻訳データを使う。最近の M1 からのクロスビルドにも約 500 KB 差の記録がある。出荷余裕を判断するときは対象 CPU を明記し、各タグの公開パッケージから取り出した実行ファイル同士で比較する。Linux 両対象の実行ファイルのコピーを 3,000,001 B にすると、通常のパッケージ手順はどちらも出荷前に止まった。[サイズ推移・日付表示例・上限の確認](benchmarks.md#published-size-gap) · [Linux 実機での引き継ぎ手順](distribution-size.ja.md#linux-size-followup)

On 2026-12-07 the v0.2.0 and v0.2.1 Linux arm64 rebuilds matched both published size measurements after restoring the tags’ Rust standard-library feature setting. Record the exact setting with linker-map estimates of per-module growth. [Rebuild and module deltas](benchmarks.md#published-size-gap)

2026-12-07 に Linux arm64 の v0.2.0 と v0.2.1 を各タグと同じ Rust 標準ライブラリ設定で再ビルドすると、ファイル全体と機械語部分のサイズがともに配布物と一致した。リンカーマップからモジュールごとの増分を報告する際は、この設定も記録する。[再計測とモジュール別の増分](benchmarks.md#published-size-gap)

Check shell state as well as bytes when sharing an output path. In a printf format, a backslash before a percent can be literal while the percent starts a conversion. After `printf 'ab\%n' n >f`, the file contains three bytes and the calling shell has `n=3`. An optimization trial lost this distinction and could abort. A separate trial moved alias prefix selection from an ordered tree to a full scan and changed the order returned by `compgen -a`. The release keeps ordered alias lookup. [Size and latency measurements](benchmarks.md#size-024)

出力経路を共通化する際は、表示するバイト列と呼び出し元の状態を一緒に確認する。`printf 'ab\%n' n >f` はファイルに3バイト書き、呼び出し元に `n=3` を残す。サイズ試作ではこの違いを取りこぼし、シェルが異常終了した。エイリアスのハッシュ表化も、接頭辞検索が全件走査になり、`compgen -a` の順序を変えたため採用を見送った。[サイズと応答時間の実測](benchmarks.md#size-024)

The one-off QA runs used OpenCode model ID `llm-server/qwen4-35b-a3b-openuncensored` on the pre-size baseline. Both command-lookup batches supplied six usable sequences. The first picker reply repeated numbered labels in its explanation, so all six executed cases came from the seeded generator. With an explicit instruction to stop after the sixth sequence, the next picker batch supplied six usable cases. This is one retry per topic. Future manual runs record the requested model in `batch_models`, independently of the generator that supplied each accepted case. Previous Qwen 3.6 observations retain their original attribution.

Qwen4 35B の単発試験はサイズ変更前の版で実施した。コマンド探索は2回ともモデル案6件を実行できた。選択画面の初回は説明文で同じ番号を振り直し、実行した6件はすべて固定シードの代替案だった。「6番で出力を終える」と指示した後の選択画面ではモデル案6件が通った。各テーマの再試行は1回で、モデル全体の採用率を示すものではない。今後の手動試験では `batch_models` にモデルID、`cases.source` に実際に使った案の出所を残す。過去の Qwen 3.6 の記録は当時のモデルの知見として読む。

## 2026-12-06 · Gateway for local QA / QA 用のゲートウェイ

`tools/ci/qwen-cases.py` sends proposals through OpenCode's `alignllm` provider at `http://llm-gateway.local/v1`. A lookup query with OpenCode 2.4.5 returned six proposals from `qwen4-35b-a3b-openuncensored`.

`tools/ci/qwen-cases.py` は、OpenCode の `alignllm` プロバイダーから `http://llm-gateway.local/v1` を経由して Qwen 4 を呼び出す。OpenCode 2.4.5 でコマンド探索の試験を一度実行し、6 件の提案を受け取った。

## 2026-12-05 · Memory after completion and temporary child environments / 補完解除後のメモリと子環境

A long-lived Darwin shell can free an entire parser buffer while its malloc pages still count toward physical footprint. Record both a login with completion loaded and the same PID after clearing it, creating another array and removing it. Use VM-backed scratch in the file reader where the retention occurs. Applying the policy to every large parse also charged dense `eval` strings. Exceeding the small mapping registry falls back to the system allocator. A cross-thread resize test covers both owners. [Measurements and replay](benchmarks.md#resident-followup)

A sparse child-environment index can survive transient prefixes and private function locals. Re-summing all exported name lengths on insertion or finding each old name in a long vector makes bulk mutation quadratic. Maintain a byte count and at most eight added names, then rebuild lazily. The sorted shell-name list marks which entries actually existed in the process environment. This avoids repeated `getenv` scans for `local OPTIND=1` while preserving synthesized shell variables. Measure bulk export, removal, scope restoration and the next successful child launch. An external child’s own marker caught an `E2BIG` run previously counted as successful. Local Qwen suggested distinguishing exec errors; its suggestions to truncate input or add a probabilistic filter did not provide valid shell tests. [Results and commands](benchmarks.md#resident-followup)

macOS では補完の構文木を解放した後も、解放済みのページが物理メモリに残る。読み込み済みのログインと、同じ PID で補完を解除し、別の配列を作成・削除した後を測ると違いが見える。大きな入力すべてに適用すると多数の単語を含む `eval` も遅くなるため、ページを直接返す範囲をファイル読み込み側に絞った。64枠を使い切った状況と、別スレッドでの拡張・縮小も試験した。[計測条件と実測](benchmarks.md#resident-followup)

子環境の名前の索引は、短命な前置代入や非公開のローカル変数が出入りしても再利用できる。追加のたびに全名前の長さを合計したり、削除のたびに全件を探したりすると一括操作が二次時間になる。バイト総数と最大8件の追加分を保持し、それを超えたら次に子を起動するときに作り直す。暗黙のシェル変数と実際に継承した環境名に区別を付け、通常のローカル変数と `OPTIND` の両方で再探索を省いた。巨大環境では起動した子自身の出力と終了値を照合する。Qwenの提案では、この成功判定を採用した。[試験と判断根拠](benchmarks.md#resident-followup)

## 2026-12-05 · Wave 3 login memory and latency / 常駐メモリと応答時間

On macOS, reserve mapped token storage after the lexer has seen enough real tokens to outgrow its cache. File length alone counts unparsed suffixes, comments and here-document bodies. Moving the same 72 KiB comment before or after short brace substitutions exposed the difference in minor faults. At a primary prompt, a one-off large read can relinquish its scratch, while consecutive large hooks benefit from retaining the token/span pair until the first small turn. Check the actual login PID after unloading completion and after an unrelated array has used its pages. [PTY and allocation measurements](benchmarks.md#wave3-resident)

Long associative keys should have no effect on the work needed to join short values. Stable value slots retain this property, and short value text fits inside each slot. Time both a joined string and separate arguments from the same ordered map. A byte cap on cached export names also needs a private-table-size control. With 24,000 private variables, rescanning the table at each child launch cost more CPU than retaining the sparse index. OpenCode/Qwen suggested probing variable names on either side of the inline cutoff. At 8,192 variables, 15-byte names exposed a memory increase that the shorter fixture missed. Its proposal to retain many snapshots needed a shell-visible lifetime, so the control warmed both key and value lists, mutated a subshell and checked the parent's values. [Comparisons and reproductions](benchmarks.md#wave3-resident)

macOSの字句解析では、実際のトークン数が再利用上限を超えたことを確認してページを予約する。入力バイト数だけで判断すると、短い置換の後ろにコメントがあるだけで予約を繰り返す。大きなプロンプトフックでは連続した2回目からスクラッチを使い回し、小さい入力に戻った時点で解放する。常駐量は、同じログインPIDで補完の全解除、その後の配列の作成と削除まで測る。連想配列はキーが長くても値の列挙を直接行える構造を残した。Qwenが提案した14・15バイト境界の追試では、短い変数名で有利だった共有案が15バイトから逆にメモリを増やした。子環境の索引は非公開変数の数も変えて、コピー量と起動時間の両方を確認する。[実測と再現方法](benchmarks.md#wave3-resident)

## 2026-12-05 · Variable names across listing modes / 変数名を列挙するモードと寿命

A completion cache can retain names that the user never sees. On M1, with 512 private variables whose names contain 8 KiB of padding, returning a single exported name added 5,269,584 live bytes. Fixed-length table keys and filtering the export candidates reduced the same increment to 2,192 bytes. Check both directions between ordinary and exported names, a prefix narrowed to two bindings, and `set -a` assignments that promote an existing name. A missing `unset` can preserve the indexes. OpenCode's local Qwen 3.6 35B suggested probing both the prefix and child caches and overwriting one associative key 10,000 times. We checked those routes through shell commands, including order among colliding keys after reinsertion. Its proposed RSS cutoff could not identify an allocation owner, and its shared-pointer identity assertion did not apply to boxed strings. The separate heap, footprint, child-output and Bash observations established the results. [Reproduction and measurements](benchmarks.md#variable-name-memory)

M1で8 KiBの長い名前を持つ非公開変数512個を作ると、公開候補を1個表示するだけで約5.27 MBを余分に保持していた。読み手に応じた候補と固定長の変数名に切り替え、増分を2,192 Bにした。通常候補との往復、絞った直後の公開候補、同じ名前と無関係な名前のexport昇格を別々に測る。Qwenの名前キャッシュ、子環境、同一キー上書きの案は、Bashでの結果とメモリの所有元を確認して使った。補完の一括解除後は同じPIDで別種の作業まで続けると、解放後のページをどの程度再利用するかも分かる。[実測と再現手順](benchmarks.md#variable-name-memory)

## 2026-12-05 · The memory cost of a loaded completion function / 読み込み済み補完関数の常駐量

The same login loaded 437 functions and 165 completion definitions. A standalone array initializer can retain its source span and items in one command. Single-pattern case arms can carry their pattern directly. Compound words can share an immutable slice of parts. A substitution only needs its full read context when its original line is wide or its read options change. Keep the reparse with its owning site. Verify this by changing an alias after definition, running the function repeatedly, then measuring the live heap immediately after `unset -f`. These changes retain the instant first completion while bringing the live heap close to Bash. [Measurements and reproductions](benchmarks.md#wave2-syntax)

同じ437関数・165補完定義を保持したまま、配列初期化、単一パターンの `case`、単語の断片列、コマンド置換の読み取り条件を小さくできた。再解析結果は引き続き呼び出し箇所が所有し、関数を解除すると解放される。読み取りオプションの変更前後、256回のTabと接頭辞の変更後、複数の大きな関数を削除した直後で測った。短い引数をすべてインラインにする追加案は、1回だけ実行するコマンドと、既定値を深く入れ子にした展開で遅くなったため見送った。[実測と再現方法](benchmarks.md#wave2-syntax)

A shorter AST must still enter the same job and expansion paths. For `a=(...) &`, verify the parent's DEBUG side effect and the result of `wait "$!"` after an unset parameter causes expansion to fail. For foreground assignment, send Ctrl-C only after an external child has acknowledged startup and the substitution has already emitted text. Check both the array and status 130 on the next prompt. The operand of xtrace inside an EXIT trap must come from the array initializer's own source. These differences were found in the prototype and are covered in `tests/shell.py`. [Release checks](benchmarks.md#wave2-syntax)

配列代入を小さな構文で表す場合も、親でのDEBUGトラップ、バックグラウンドジョブの終了値、割り込みまでに取り込んだ出力はユーザーから観測できる。PTY試験では、子が起動を通知してからCtrl-Cを送り、次のプロンプトで配列と終了値を読む。EXITトラップの中で `set -x` が出す配列代入は、割り込まれたコマンドと別のソース位置を持つ。[配布版での検証](benchmarks.md#wave2-syntax)

OpenCode's Qwen 3.6 35B suggested changing an array binding between calls and using a dynamic case pattern. Its example redeclared a local indexed array every time. Its proposed two-line output for two arms ending in `;;` also disagreed with Bash, which printed only the first line. Exercise the compact command by calling the same assignment function under indexed and associative callers. Exercise continuing arms by changing the pattern before `;;&` and placing a nonmatching arm after `;&`. Both checked inputs matched Bash. [Case and array controls](benchmarks.md#wave2-syntax)

Qwenの「2回目に配列の型を変える」「動的なcaseパターンを使う」という着眼点を検証に使った。提案例の `declare -a` は毎回同じ型のローカル変数を作り、`;;` が並ぶ例の期待出力は実機と違った。呼び出し元で配列の型を変え、同じ代入関数を呼ぶ形に直した。caseではパターン変更後の `;;&` と、次のパターンを無条件に通る `;&` を組み合わせ、BashとTonariの実出力を照合した。[照合記録](benchmarks.md#wave2-syntax)

When optimizing a borrowed `case` subject, a failed literal comparison can often be rejected on length or an end byte. The case-folding locale is stable for ordinary scalar settings during the borrowed scan. A locale nameref can evaluate an array subscript with an observable read. With `shopt -s nocasematch`, `names=(C C)` and `declare -n LC_CTYPE='names[RANDOM%2]'`, both an empty case and a wildcard-only case must leave a seeded RANDOM untouched. Only request the setting on a literal that needs it. After a continuing arm or expansion, consult the current binding again. [Case timings and Bash witness](benchmarks.md#wave2-syntax)

大文字小文字を区別するcaseでは、短いリテラルの長さ・両端のバイトで不一致を早く判定できる。区別しない場合、通常のスカラ設定なら同じ走査でロケールを再利用できる。一方、ロケール変数が配列要素への参照なら、読み取るだけで添字内の `RANDOM` が進む場合がある。空のcaseや `*` だけのcaseを通して乱数列を確かめ、比較が必要になった時だけ設定を読むようにした。次の腕まで実行が続くときは、その間の設定変更も反映する。[実測と照合](benchmarks.md#wave2-syntax)

Comparing idle and loaded bytes alone misses the pages a long-lived login retains after removing all completion functions. At each clear, check the function and registration counts, then sample both the live heap and physical footprint of the same waiting process. The Wave 2 build had a constant cleared heap through 512 cycles on M1 while its footprint stayed elevated. For arrays, compare building and first and repeated key enumeration separately. The ordered key cache has a measurable benefit on repeat. [Post-release and collection measurements](benchmarks.md#wave2-session-memory)

補完関数を解除したら、定義数がゼロになった同じシェルで生存ヒープと物理メモリの両方を読む。M1のWave 2版では、512回まで解除後の生存ヒープは一定でも物理メモリは高いままだった。連想配列では作成・初回列挙・再列挙を分けることで、キー順序の保持に見合う実行時間の差を確かめられる。[解除後の測定と配列比較](benchmarks.md#wave2-session-memory)

## 2026-12-05 · Compact syntax and who owns a reparse / 構文の小型化と再解析結果の所有者

Keeping parsed completion functions can preserve a submillisecond first Tab while their stored layout gets smaller. Use a word slice for a command whose syntax has no redirect, assignment, keyword operand or compound stage. An owned command can move its literal strings to argv. A function executing borrowed syntax needs the definition again. Check both paths through a real script. Measure the source spelling, byte offsets and physical line separately when changing their representation, including aliases, DEBUG, eval, return traps and command substitution sites. [Layout and native controls](benchmarks.md#compact-live-functions)

補完関数を読み込んだままでも、通常のコマンドには単語列だけを持たせ、分岐本体には実際に必要な数の文を持たせられる。読み捨てるコマンドでは引数の文字列を移動し、繰り返し使う関数では元の構文を保つ。実行ファイルのサイズ、生存ヒープと実際のプロンプト・Tab応答を一緒に測る。ソース位置を詰めるときは、通常の行に加えて32ビットを超える行番号で検査する。[配布ビルドの比較](benchmarks.md#compact-live-functions)

A substitution can read its original spelling from the source attached to its parsed statement, while keeping the alias-dependent replacement with the site that owns it. An eight-entry process-wide cache looked smaller in idle completion benchmarks. With 32 active sites and a later read-option change it repeatedly evicted live results, and after removing eight large functions it still held over 2 MB of dead syntax. Check immediately after `unset -f` and again after one unrelated cache insertion. This distinguishes owner lifetime from delayed eviction and allocator high-water memory. [Replacement lifetime and timings](benchmarks.md#compact-live-functions)

コマンド置換の元の表記は構文木と共有できる。alias や extglob の変更後に作り直した構文は、その置換箇所を使う関数が所有する。共有キャッシュの上限を8件にした試作では、32か所を順に使うだけで再解析を繰り返し、関数削除後も次の挿入まで古い構文を保持した。定常時、設定変更後の2回目、`unset -f` 直後を別々に測ることで検出できる。[入力と計測結果](benchmarks.md#compact-live-functions)

For commands with several prefix assignments, one token of lookahead saves a reallocation for the common pair. Reserving five slots after inspecting four following tokens raised the capacity to ten for six to eight assignments and kept the excess for the lifetime of a stored function. Check the next growth boundary as well as the intended pair. [Assignment counts and native results](benchmarks.md#compact-live-functions)

代入を前置するコマンドは直後のトークンを1個見れば、2個並んだときの再確保を省ける。先読みを4個に増やした試作では5枠から10枠に増え、代入が8個の関数で余りが残った。読み込み時間と、生存する関数が1・2・3・4・6・8・12・16個の代入をそれぞれ持つ場合の保持量を確かめた。[試作の採否と実測値](benchmarks.md#compact-live-functions)

## 2026-12-05 · What a login shell keeps after parsing / ログイン後に残る構文と作業領域

A stored function needs its parsed words on the first Tab. A completed statement list can give back its unused slots, and an initializer consisting entirely of plain words can omit per-word subscript storage. Keep the original spelling of mixed associative initializers. The same function can be called first with an indexed destination and later with an associative destination. A literal array element produces precisely one field. Preserving the live GLOBIGNORE refresh still allows that field to move directly into the result. The focused shell witness checks actual keys, argument boundaries and the exit status after all three case terminators. Its associative pair syntax requires GNU Bash 5.1 or newer for the reference run. Qwen proposed four behavior checks covering arrays, case dispatch, their combination and an ordinary scalar. To distinguish storage layouts, also place one explicit subscript late in the list and vary widths across an allocation boundary. [Verified inputs and measurements](benchmarks.md#function-storage)

After an rc file, the lexer may hold 4,096 empty token and span slots. A startup command with 2,048 short arguments kept 256 KiB at the next prompt on the M1. Splitting the same words into small commands kept the heap within 336 bytes of a clean startup. Large paired buffers can be released once on entering the interactive loop. A first command with comparable syntax can allocate them again, and the next command reuses them. Compare the first large command, short commands, real Tab and the resident page count as well as the live heap. The choice of temporary storage during parsing affected Darwin's footprint even for trial builds with nearly identical live heap sizes. [First-prompt and reuse trials](benchmarks.md#function-storage)

関数本体が48文から49文に増えたとき、16個の関数で約99 KBの空き領域が残っていた。構文が確定した時点で余分な文の容量を返し、添字のない配列初期化では単語だけを保持し、明示的な添字が現れた時点で添字付きの表現に移す。連想配列では同じ入力の解釈が変わるので、キー・値の組に使う元の表記も残す。Qwenの配列・case・両者の組み合わせ・対照の4案は、候補版とBashで出力と終了値を照合できた。メモリの差を判別するにはさらに、添字を一つだけ途中に足す、要素数を確保容量の境界の前後に振る、プロンプトでシェルを止めて生存ヒープを読む、という対照が必要だった。[試験と実測](benchmarks.md#function-storage)

ログイン時の設定ファイルで大きくなった字句解析用バッファは、対話入力に移る際に一度だけ整理できる。大きなコマンドを続けて使う場合の初回と2回目も別々に測る。macOSでは生存ヒープを減らしても、解放したページがアロケータに残って常駐量が増える試作があった。実行前の容量、手放した後の常駐ページ、実際の入力待ち時間を同じシェルで確かめる。[macOS・Debianの比較](benchmarks.md#function-storage)

In arithmetic `for` loops, the comparison operator and whether a clause is empty are properties of the stored header. Decode both once. Keep looking up operands and attributes on each execution so that the loop body, DEBUG or a nameref can change the next step. With two whitespace-padded clauses, doing the whitespace scan on every iteration made the previous implementation progressively slower as padding grew. A mixed `if` / `case` loop without arrays caught a speed regression in an earlier storage candidate. It belongs alongside the affected array workloads. [Arithmetic and mixed-loop controls](benchmarks.md#function-storage)

算術 `for` で実行のたびに変わり得るのは変数や属性で、比較演算子や節が空かどうかは最初に決まる。空白を1,024個ずつ入れたヘッダーを5,000回回すと、節を毎回検査していたコストが見えた。配列を使わない混在ループも対照にすると、メモリ削減の途中で別経路が約7%遅くなったことを検出できた。各ステップでの値の再取得、DEBUG、xtrace、参照変数、読み取り専用、整数境界もBashと照合した。[対照試験と再現方法](benchmarks.md#function-storage)

An attempted early decimal write on a nameref also called the variable table's mutable lookup before discovering the reference. Under `set -a` this discarded the cached list of names for external programs. The reference and the exported target have separate export attributes. Check the reference before attempting the scalar write. With a large table of private variables, compare parent CPU for `((r+=1)); /usr/bin/true` and assignment to the target itself. [Exported-name cache measurements](benchmarks.md#function-storage)

参照変数と参照先では export 属性を別々に持つ。`set -a` 中に `((r+=1))` が参照先の値だけを変えても、試作では外部コマンドに渡す変数名の一覧を毎回捨てていた。参照を先に解決する順序を保ち、未 export の変数が多いシェルでも子プロセスを起動するたびに一覧を作り直すコストを避けた。[外部起動を含む対照](benchmarks.md#function-storage)

## 2026-12-04 · What keeping a completion function buys / 補完関数の保持と実際の待ち時間

Generated definitions repeat identical command substitutions on different lines. Large reads can reuse the parsed words of a short, validated plain command when the full spelling, quoting and parser options match. Keep each site's physical line and re-read under changed aliases. Captured output, variable values and the command selected at execution still belong to the current invocation. A weak index of 32 slots bounds the idle overhead. An earlier design cloned the saved operands the first time each site ran, so the memory test now calls every site twice and checks again after removing the function. Immutable `[[ && ]]` and `[[ || ]]` term lists can shed unused slots without changing short-circuit evaluation. [Login and execution measurements](benchmarks.md#retained-substitutions)

自動生成された補完では、別の行でも同じ短い `$(...)` が繰り返される。読み込み時の条件と表記が一致する場合は構文を共有し、行番号は呼び出し箇所ごとに、変数・コマンド・出力は実行ごとに決める。最初の試作では2,048か所を実行すると引数が二重に残った。採用した方式では共有先を弱参照にし、定義を解除した後と、すべて異なる式を並べた場合も測る。条件式は完成後に増えないので、使う項数だけを残せる。[実測値と再現方法](benchmarks.md#retained-substitutions)

To price the cached syntax, replace only the installed Zellij callback with a one-use wrapper which reloads its original file on Tab. The rest of the login profile, registration options and resulting argv stay identical. This measures the cost of reparsing that callback. Comparison of two different shells alone cannot assign the entire heap gap to speed. OpenCode's Qwen 3.6 35B suggested changing values, filesystem matches and short-circuit state between calls. Those are useful witnesses after sharing syntax. Its suggestion to freeze shell options with `readonly` does not implement that control. [Paired experiments](benchmarks.md#retained-substitutions)

どの保持が速度に効くかは、同じTonariでZellijの関数だけを初回Tabで読み直す対照を作って調べた。補完登録と実際に渡す引数を保ったまま、構文を持つ分のメモリと初回の待ち時間を測れる。Qwenの提案は、読み込み後に変数やファイルを変更する試験と、短絡する右辺の副作用確認に使える。シェルオプションを `readonly` で固定するという提案は採用しなかった。[計測記録](benchmarks.md#retained-substitutions)

The rendering check also turned up an existing difference for array elements in a case pattern. With `IFS=; a=('a?' Z); s=abZ; case "$s" in ${a[*]}) echo match;; *) echo miss;; esac`, published Tonari v0.2.3 and the candidate both print `match`, while GNU Bash 5.3.20 prints `miss` (status 0 throughout). This goes through the multiple-element path. Its compatibility disposition remains open.

配列の確認中に、空のIFSと未引用の `${a[*]}` を組み合わせた `case` で既存の差分も見つかった。上の入力では配布版と候補版のTonariがともに `match`、Bash 5.3.20が `miss`。この経路は複数要素を展開するもので、互換性の判断は別件として記録した。

## 2026-12-04 · Memory while completion stays loaded / 補完を有効にしたままの常駐量

Clearing all 165 completion registrations freed only 26 kB in Tonari. Removing the Zellij function next freed 3.63 MB in Tonari and 1.20 MB in Bash. Measure registrations and function definitions separately when attributing the cost of installed completions. [Stepwise removal on macOS](benchmarks.md#loaded-completion-023)

補完登録165件を解除しても、Tonariで解放されたのは26 kBだった。続いてZellijの関数を1個削除すると、Tonariでは3.63 MB、Bashでは1.20 MB減った。補完の常駐量を調べる際は、登録と関数本体を別々に外して測る。[macOSでの段階別実測](benchmarks.md#loaded-completion-023)

The installed Zellij completion repeatedly assigns a one-word array to `COMPREPLY`. Darwin allocation stacks showed 1,728 assignment buffers and 1,340 item buffers at 256 B each in this script alone. One entry fits in the 64 B class. Size the first allocation from the actual syntax and share single-parameter words only when their name and quoting match. The denser branch representation slowed the arithmetic-loop control and was discarded. The 64 weak slots release the parsed data with the last word. Each use still looks up the current value. The sorted function-name index is useful on command-name Tab and stays stable after its first use. [Login PTY measurements and reproduction](benchmarks.md#loaded-completion-023)

Zellij が `COMPREPLY` に1語の配列を代入するとき、代入と配列要素の両方で4枠ずつ確保していた。1枠で足りる場合は初回から適量を確保する。分岐の構文木を詰める試作は算術ループが遅くなったため見送った。同じ引用状態の単独変数参照は構文だけを共有し、値は呼ぶたびに取得する。実機では空の履歴、読み込み済みの全定義、初回・再試行・別の候補を実際のTabとEnterで確認した。コマンド名一覧のキャッシュは初回の構築後に安定したため維持した。

Qwen 3.6 35B via OpenCode suggested interning repeated strings and changing variables between calls. The mutation control helped check quoting and copy-on-write. A global string pool would retain arbitrary inputs; the measured implementation shares only a bounded number of weak references. Its suggestion to inline four statements would enlarge recursive syntax nodes. Attribute live allocations to the installed workload before selecting a representation.

Qwen の「変数を変えてもう一度補完する」という案を、値・引用・引数境界の検証に使った。文字列を全体で共有する案と文を4個埋め込む案は、それぞれ寿命と再帰構造への影響がある。実際の割り当て元を調べ、短い構文に限定して採否を決めた。

When importing a peer's history, use the recorded device and inode to rule out unrelated archived writes before opening or rebuilding their private range file. The fixed-size summary permits false positives; an exact identity comparison controls every update. Retain a partial final UTF-8 character until the next incremental read completes its line. A completed invalid line still blocks a destructive rewrite. [History and login checks](benchmarks.md#loaded-completion-023)

別ファイルの `history -n` で自分の追記範囲を読み戻すコストは、書き込んだファイルの識別子で回避できる。絞り込み後もデバイスとinodeを直接照合する。日本語の途中まで書かれた最終行は次の追記で読み直し、壊れた行が改行まで確定した場合は上書き防止を維持する。

## 2026-12-04 · Login-shell memory across compatibility suites / ログインシェルと既存試験のメモリ監査

On macOS arm64, replacing one 512 KiB positional argument with two short literals in a compiled loop left the old allocation attached to the first argument. Check the overlapping strings when the argument count changes, including inside an active traversal. Variable completion has two independent high-water marks. Narrowing 16,384 names to one previously kept 393,120 B of empty slots. A query with no matches also held on to the entire query string. Ordinary queries now retain only their exact matches and trim a large narrowed vector. For a file-sized query, length and a bounded number of mismatching bytes can rule out longer names. A possible exact match still checks the current binding and visibility. Mutating the name table discards the evidence. The same namespace containing 512 long, similar names distinguishes a true miss from a costly cache of unrelated names.

macOS arm64 では、ループ内の `set --` で512 KiBの引数1個を短い引数2個に替えると、先頭の文字列に元の領域が残っていた。引数個数が変わる経路と、外側で引数を走査中の経路を試す。変数補完では、16,384候補を1件に絞った際の空き領域393,120 Bと、候補ゼロでも保持した検索文字列の両方を確認した。通常の補完は一致した名前だけを保持し、大きく絞り込んだ配列の余白を返す。極端に長い検索は名前の長さと少数の不一致位置を利用し、完全一致する可能性があれば実際の変数と表示属性を照合する。名前の追加・削除時には判定を破棄する。共通部分を持つ長い変数名512個がある状態でも、検索失敗が無関係な名前を複製しないことを確かめた。

For source-text ownership, sample from outside the shell at the idle prompt or while its stdin reader waits. Running a diagnostic builtin can overwrite `BASH_COMMAND` and free the evidence before measurement. One physical line with a large first assignment and a short last command held the entire line alive. Keeping the last command's text, line and alias context allows the unrelated bytes to be released. Also test temporary invalid locale settings, including a repeated comparison before restoring the setting. Darwin rejects both an overlong name and one containing a slash. Musl maps each to its built-in UTF-8 locale. Short equivalent cache keys preserve each libc's behavior and the shell's Turkic case classification.

ソース文字列の寿命は、プロンプト表示直後や標準入力待ちに、外から測る。シェル内の計測コマンドは `BASH_COMMAND` を上書きし、残留を隠すことがある。巨大な代入と短い最終コマンドを同じ物理行に書いた場合、最終コマンドの本文・行番号・エイリアスの文脈を保ちながら前の部分を解放できる。一時的に無効なロケール名を設定する試験では、解除後のメモリと、設定中に同じ比較を繰り返す速度を両方測る。長すぎる名前に対するDarwinとmuslの扱い、およびトルコ語系の文字変換を維持した。[Darwin newlocale](https://github.com/apple-oss-distributions/Libc/blob/main/locale/xlocale.c) · [musl locale lookup](https://git.musl-libc.org/cgit/musl/tree/src/locale/locale_map.c)

Qwen 3.6 35B through OpenCode proposed heredoc cleanup, explicit waits, dynamic descriptor reuse and timestamped history. Check the actual output or descriptor at the next use. The suggested requirement for a waited job to remain in `jobs` failed as a general oracle. Bash can also reuse a just-closed descriptor internally while redirecting a diagnostic. Check the descriptor directly before another redirect. Turning history off did not remove the job-status cache or the login shell's open descriptors. Normal repeats, input-size sweeps, a reference shell and a separately reviewed ownership path distinguish a useful suggestion from its proposed explanation.

OpenCodeのQwen 3.6 35Bからヒアドキュメント、子の明示的なwait、可変番号FD、時刻付き履歴を試す案を採用した。Qwenが挙げた「wait後もjobsに残る」「履歴を止めればヒープもFDもゼロになる」は期待値に使えない。Bashは診断用リダイレクトの途中で、閉じたばかりのFD番号を内部で再利用する場合もある。再利用前の状態、次の操作の結果、所有元の実装まで確認した。[Measurements and case ledgers / 計測とケース別の結果](benchmarks.md#login-suite-memory)

Tonari and Bash loaded 437 functions and 165 completion specs in an actual login terminal with the same Homebrew profile. Removing the definitions after each load drove Tonari's live heap down to 376,512 B every sampled time from cycle 2 through 2,048. Darwin still accounted for resident malloc pages. At cycle 2,048 the default malloc zone contained 603 allocations occupying 364 KiB and had 20.7 MiB resident. Count live allocations and FDs as well as physical footprint when investigating this route. Use a PTY for login comparisons. A noninteractive process with a dash in its name can select a different startup-file policy in different Bash builds. In a fourth OpenCode pass Qwen suggested counting `munmap` calls using Linux strace. A missing unmap alone cannot establish ownership. Darwin heap and vmmap report both outstanding allocations and their resident regions.

同じログイン用プロファイルから補完定義を読み、関数437個と補完定義165個を削除して2,048巡した。Tonariが所有する生存ヒープは2巡目以降の解放直後に376,512 Bで一定だった。一方、macOSのアロケータには使い終えたページが残った。この場合、RSSだけを見ると実際に残っているシェルの状態を過大評価する。ログイン時の比較にも実PTYを使う。非対話の起動名だけを `-bash` にした場合、GNU Bashではビルドによってプロファイルを読まない。Qwenの4巡目が挙げたLinuxのstraceとmunmap回数だけでは、macOSで誰が領域を保持しているかは判定できない。実機のheapとvmmapを照合した。[Case results / ケース別結果](benchmarks.md#login-suite-memory) · [Login startup behavior / 起動仕様](compatibility.md#session-controls-and-script-execution--対話操作とスクリプト)

During this audit `/opt/homebrew/bin/cargo fmt --check` reported success even though dyld could not load libLLVM for Homebrew rustfmt. The invoking shell was Tonari 0.2.2 (`/opt/homebrew/opt/tonari/libexec/tonari/bash`, version variable ending in `-tonari`). Direct subprocess execution, GNU Bash 5.3.20 and this Tonari candidate all reproduced the same exit code 0 and loader diagnostic. The Rustup 1.96.1 toolchain completed the actual formatting check with empty stderr.

監査中、Homebrew版の `cargo fmt --check` はrustfmtのLLVM読み込みエラーを出しながら終了値0を返した。実行シェルはログイン用のTonari 0.2.2だった。シェルを介さない起動、GNU Bash、修正版Tonariでも同じ結果になり、Rustup 1.96.1のcargoとrustfmtを明示して検証を通した。

## 2026-12-04 · State released inside a running shell / シェルを使い続けたときの解放

Each time a handler fires, its installed action owns the parsed program, including single-line commands and multiline actions that fall back to the ordinary reader. Replacing or removing a handler releases its cached programs. Alternating active signals share a bounded working set. History word selection has a different owner. The row's immutable string storage identifies its token spans, so deleting a newer duplicate preserves the index for the surviving row. Current-line `!#` spans last for one expansion. The saved search word and substitution remain available according to shell history semantics. Check `trap-fallback`, `trap-self`, `event-equal` and `event-current` in the release benchmark.

トラップは通常の読み取り処理に戻る場合も含め、登録されたアクション単位で解析結果を解放する。交互に呼ぶシグナルは上限付きで解析結果を再利用する。履歴の単語位置は元の行の文字列に紐づく。同じ内容の別の行を削除しても元の行の索引は引き続き使え、入力中の行を表す `!#` は展開が終わると解放される。直前の検索語や置換指定は次の履歴操作から参照できるので保持する。

Measure partial deletion as well as a final clear. Bulk and individual `shift` must free old argument slots while preserving a running loop's view. Shrink the slot vector only after most of a large original list has been consumed. Arithmetic assignment to a scalar or indexed element can replace half a megabyte with one digit. History deduplication and directory stacks can likewise discard backing storage after deletion. Count both strings and the pointer and entry arrays when deciding whether to cache a child's environment. Check inherited, local, prefixed and indirectly selected `EXECIGNORE` values separately. Use `tools/bench_session_release.py` to replay the release and subsequent use in the same process. [Native timings and live-memory measurements](benchmarks.md#session-release-audit)

一括クリアに加え、1個だけ残す経路と、何回にも分けて減らす経路を試す。位置引数は実行中のループが参照している間は保持し、大きな引数列の大半を消費した時点で残った分に詰め直す。数値代入ではスカラと配列、履歴では重複索引、ディレクトリスタックでは個別の `popd` が解放の入口になる。子プロセスの環境キャッシュには文字列のほかにポインタ列・項目配列の容量も算入する。`EXECIGNORE` は親から継承した値・ローカル・コマンド限定・間接参照で所有期間が異なる。[実機での検証手順と測定値](benchmarks.md#session-release-audit)

Qwen 3.6 35B in read-only OpenCode identified history word selection, `shift`, and executable lookup as candidates. Asking for a release and a second use in the same process produced better controls than asking for a list of leaks. It also inferred a reference cycle from an `Rc`, suggested observing Rust references in FD listings, and expected deleting one of two identical history entries to remove both. Validate the expected result and storage owner before running a proposal. A bounded second round with concrete code and witnesses is more productive than asking it to keep inventing topics.

読み取り専用の OpenCode で Qwen 3.6 35B に候補を出してもらうと、履歴の単語指定・`shift`・実行ファイル探索の着眼点が得られた。「同じプロセスで解放し、もう一度使う」という指定が有効だった。一方、`Rc` があるだけで循環参照と判断したり、同じ履歴を2件入れて1件消せば両方消えると予想したりした。試験案は、期待する出力とソース上の所有者を人手で確定してから採用する。追加調査では実際のソースと既に通った試験を渡す。


## 2026-12-04 · Independent long-session audit / 長時間使用の再監査

A saved POSIX function can retain the aliases used in an array subscript. When that snapshot differs from the live table, the lookup cache must release the merged table as soon as either input disappears. Also check masking an alias, an alias-expanded function beside a large literal, and a filename inside an optimized `$(<...)` capture. The latter must still use the definition-time subscript. Unwinding 1,024 function calls released the variables but used to leave their empty frame and call-site vectors allocated. Both normal return and eval return now trim oversized spare capacity. The measurements sample a running shell after `unset`. [Memory witnesses and timings](benchmarks.md#second-long-session)

POSIX 関数が定義時のエイリアスを配列添字に使う場合、現在の表と合成した結果は、元のどちらかを破棄した時点で解放する。エイリアスの一時無効化、巨大リテラルの隣で定義した関数、`$(<...)` のファイル名に含む添字でも確認した。1,024 段の再帰では、変数が消えても呼び出し枠の空き容量が残っていた。通常の関数復帰と eval からの復帰の両方を対象にした。macOS ではヒープ上の生存バイトとプロセスの physical footprint を別々に記録している。

Cancelling a large terminal draft can leave its prefix in archived history search, or its visible match in the idle hint. Check the next edit with a journal large enough to reach the archived rows. OpenCode's local Qwen 3.6 35B proposed alternating time zones, command directories and malformed here-documents. Its suggested external `date` would have measured another process. Tonari's builtin `printf -v h "%(%H)T" 0` exposed an oversized TZ key retained until the next date operation. With ordinary-sized keys, exhaustive command directory listings and repeated warning input, the measured caches levelled off. [Measurements](benchmarks.md#second-long-session)

長い入力の取り消し後は、過去の履歴検索のプレフィックスと、画面に残っていた候補を次の編集まで確認する。Qwen はタイムゾーン、コマンド検索ディレクトリ、ヒアドキュメント警告の反復を提案した。外部の `date` を組み込み `printf` に置き換え、時刻の出力も確認すると、巨大な TZ を解除しても次の日付処理まで保持する箇所を検出できた。通常長のキーや警告の反復では、試験範囲で増え続ける現象はなかった。

When repairing a slow exceptional path, measure the same operation with the feature absent, registered but idle, and actually invoked. A small cost on invocation is acceptable only when it is confined to that user-visible case. Try to recover it in the same operation and report the remaining difference. The FIFO benchmark times a regular file, a connected pair and a new peer separately. [FIFO benchmark](../tools/bench_pipe_controls.py)

まれな経路の修正では、同じ処理を機能なし・登録だけ・実際に発動の条件で測る。わずかな負担を認める場合も、その機能を実際に使う処理に限る。まず同じ操作の中で取り戻せるかを試し、残った差を示す。今回の FIFO では通常ファイル、接続済みの相手、毎回新しい相手を別々に測る。

The earlier three-stage timeout was reproduced with an EOF at the FIFO reader, after the member PID had already returned 23. Darwin publishes the provisional endpoint before its blocking sleep and can withdraw it on a child signal. Tonari keeps an ordinary macOS FIFO open alive across unrelated child exits. A connected writer can open immediately, and a waiting reader shares its resulting descriptor with the shell. A real pending non-child signal can interrupt the opener before its callback runs. A callback already reserved behind the currently executing trap must stay queued. Compare an unused USR1 or EXIT action with an actual CHLD action, and inspect the peer's payload as well as the two wait statuses. [Darwin FIFO implementation](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/miscfs/fifofs/fifo_vnops.c) · [Compatibility and remaining case](compatibility.md#darwin-fifo-child-exit)

前回未解明だった 3 段パイプの停止では、途中段はすでに 23 で終了し、読み手が FIFO から早すぎる EOF を受け取っていた。macOS では無関係な子の終了で接続待ちを取り消さないようにした。相手がいる書き込みはその場で接続できる。実際のシグナル処理のために待機を中断する場合は、既に実行中のトラップの後に予約されたシグナルと、新しく届いたものを区別する。終了コード、読み手に届いた本文、スクリプトが最後まで終了したことの三つを確かめる。[比較記録](benchmarks.md#second-long-session)


## 2026-12-04 · Memory growth across commands / コマンドを繰り返したときのメモリ

The Gemini and Claude reports used af574a7. Measure the same process after the command releases its value. On macOS, physical footprint catches freed Darwin malloc pages still charged to the process, while `heap --noContent PID` counts live malloc objects and excludes direct VM mappings. Linux PSS measures a different quantity. Run the growth driver in a temporary HOME and verify the number of rows, last value and child status before sampling. [Measurements and reproduction](benchmarks.md#long-session-growth)

両レポートは af574a7 を対象にしている。値を消した後も同じシェルを起動したまま測る。macOS の physical footprint は解放後もプロセスに計上されるページを含み、`heap --noContent PID` は生きている割り当てを確認できる。Linux は PSS を別に記録した。一時 HOME を使い、配列の件数・末尾の値・子の終了状態を確かめたうえで測る。[実測と再現方法](benchmarks.md#long-session-growth)

| Report item | Finding and decision / 確認結果と判断 |
|---|---|
| Claude A, Gemini B-3/B-7 | Repeated large reallocations left pages charged after free on Darwin, including for a standalone C program. Large suitably aligned Rust allocations use private anonymous mappings on macOS. Resizing can extend an adjacent free region, and dropping the value unmaps its pages. Linux keeps its existing allocator. / macOS は大きな配列・mapfile・コマンド置換を捨てても使用量が増えた。大きな領域だけ OS へ直接返し、小さい確保と Linux は従来方式を使う。 |
| Gemini A-1/B-8, Claude B | Reap children at statement boundaries and release completed job listings at nonmonitoring prompts. Retain numeric wait statuses within the existing 4,096-entry budget. Monitored jobs keep unreported names for the next notification. / ジョブ制御無効の対話でも終了済みの子を回収し、プロンプトでジョブの名前を片付ける。`wait "$!"` の終了値、動作中・停止中のジョブ、通知の表示を守る。 |
| A-2/A-7 | Changing LC_ALL and evaluating a bracket class leaked a Darwin locale base even without a regex cache. When CTYPE and COLLATE use the same name they share one construction. Matchers compare locale identities. A compiled regex keeps its required locale alive. Per cache, keep at most one expression over 512 bytes, and do not retain invalid expressions or sources over 4,096 bytes. / 文字クラス評価でロケール変更ごとの増加を再現した。macOS の基底ロケールを正しく解放し、正規表現はコンパイル時のロケールを保持する。件数上限のほか、大きな式と失敗結果の保持を制限した。[Darwin newlocale](https://github.com/apple-oss-distributions/Libc/blob/main/locale/xlocale.c#L319-L344) |
| A-3/A-8 | Removing an unused multibyte binding used to create permanent entries and intercept ordinary input. Keep removals which suppress a default or active prefix. Count kill-ring allocation capacity after changes, and preserve the newest yank even if a single selection exceeds 4 MiB. / 不要な削除済みキーを残さず、通常入力と有効なプレフィックスを PTY で照合した。kill ring は確保容量で古い要素を整理する。直前のコピーは大きくても貼り付けられる。 |
| A-4, Claude C | An interleaved plain history file has no writer IDs. Keep the byte range and content fingerprint of individual local events, spilling batches to a private, unlinked file. Verify bytes on incremental import so another writer's edit is imported. If storage is unavailable or RLIMIT_FSIZE is too small, keep outstanding records in RAM until import. Keep inode guards for failed or incomplete reads to protect unread data. / 共有する通常形式の履歴では誰が書いたかをファイルだけから判定できない。自分の書込み位置と内容を記録し、普段は小さなメモリと一時ファイルを使う。ファイルサイズ制限時はメモリを使う。読み損ねたファイルの上書き防止情報は保持する。 |
| A-5/A-9 | A retained small function could pin a large unrelated sibling or leading source. Slice and rebase retained locations, including nested bodies. Preserve the alias snapshot for genuinely deferred subscript parsing. Release cached alias masks on table mutation. / 小さな関数と同じ入力にある大きな文字列が関数に残った。関数が参照する位置を詰め直し、遅延解析で必要になる添字のエイリアスは保持する。 |
| A-6/B-11, Claude D | A miss for an old prefix no longer fills History.shared with a decoded journal. On a long directional search use a private immutable file snapshot and byte offsets. A concurrent truncate cannot change which command Enter executes. Short suffixes and in-memory imports use decoded rows to preserve order. Changes to local history can require a cancellable merged snapshot. / 古い候補がない場合の全文展開を除去した。大きな履歴で検索方向を変えるときは、不変の一時ファイルを位置で検索する。短い末尾・メモリ内の取込みは従来の順序を守る。検索中にトラップが履歴を編集すると、位置を合わせ直すために全体を読む場合がある。 |
| B-1…B-7, B-9 | Release unusually large unused capacity in variable/function tables, external environment copies, positional arguments, arrays, editor input, paste, history rows and common strings. Keep duplicate counts during peer imports while erasedups is active. / 大量の変数・関数・引数・配列、貼り付け、環境変数などが縮んだ時点で余分な領域を返す。小さいバッファは使い回す。erasedups 中の他セッションからの履歴取込みは既存の索引を更新する。 |
| B-10…B-12, C | Release large invalidated glob-order buffers, the executable exclusion cache on empty lookup or unset, expanded history word positions on history clear, and the directory stack on clear. The bounded PATH directory index and immutable services list still cache reusable results. Deep-call stacks and screen-output buffers still need isolated high-water measurements. Command hashes are observable through `hash -t` and `hash -l` until explicit reset. / glob 順序・EXECIGNORE・履歴の単語位置・ディレクトリスタックを対象の操作で解放する。補完の PATH 索引とサービス名は再利用する。深い呼び出しスタックと画面バッファには個別のピーク計測が残る。`hash` の一覧はユーザーから見えるので、自動削除しない。 |

OpenCode's local Qwen 3.6 35B reviewed only the scalar-shrink and 160-cycle capture figures. It correctly questioned equating a smaller malloc heap with memory returned to the OS, but described physical footprint as likely RSS and speculated about untouched pages. The driver reads separate Darwin rusage fields for RSS and physical footprint, checks the captured byte length, and times the real pipe read. Include the sampling API, allocation class and operation in future prompts. / Qwen にはスカラ縮小と 160 回反復の数値だけを渡した。ヒープ縮小だけで OS に返却したとは言えないという指摘は適切だったが、physical footprint を RSS と取り違え、未使用ページの可能性を挙げた。測定 API・対象サイズ・入力を実際に読み込んだかをプロンプトに含めると検証しやすい。[Measurement driver](../tools/bench_shell_memory.py)

A separate existing POSIX arithmetic compatibility difference was observed with `/opt/homebrew/bin/tonari` 0.2.2 and the baseline build. Define `pick(){ printf 0; }`, `alias pick='printf 1'`, `v=(7 9)`, and on its own line `f(){ x=$(printf 'v[$(pick)]'); }` in POSIX mode. After redefining the alias to print 0, `declare -i x; f` reports an invalid arithmetic token on Tonari. GNU Bash 5.3.20 assigns 7. An ordinary `z=$(pick)` parsed in a function before the alias change still yields 1 in both shells. This arithmetic issue predates the retention fix. During this investigation `command -v -a python3` also returned an invalid-option diagnostic under the login shell (`BASH_VERSION=5.2.0(1)-tonari`). GNU Bash rejects the same input. Use `type -a python3` to list all matches.

POSIX モードの上記の整数代入は配布版 Tonari 0.2.2 と変更前の実行ファイルで再現し、GNU Bash 5.3.20 は 7 を代入する。通常の関数内コマンド置換では両者とも定義時のエイリアスを使って 1 を返した。整数代入の差は別件として残す。ログインシェルでの `command -v -a python3` のオプションエラーも照合した。Tonari・Bash とも同じ結果で、全候補の列挙は `type -a python3` で行える。

The interactive job-retention review also exposed an existing POSIX-mode difference. With `set -o posix; (/bin/sleep .02; exit 23) & p=$!; wait -n "$p"; echo $?; wait "$p"; echo $?`, baseline Tonari and the revised shell print 23 twice. GNU Bash 5.3.20 prints 23 then 127. Repeating `wait -n "$p"` returns 127 on both. This is a separate status-consumption issue from collecting finished children. / POSIX モードで `wait -n "$p"` の後に通常の `wait "$p"` を行うと、変更前・変更後の Tonari はどちらも 23 をもう一度返す。Bash は 127。ジョブのメモリ回収と別の、既存の終了状態の消費差として記録する。

The final macOS shell suite timed out once in `test_nonfinal_wait_and_compound_negation` and passed on an unchanged rerun. In its three-stage pipeline the first process writes its PID and exits 23, the middle exits 7, and the last reads a FIFO. The parent waits on the first PID, writes to the FIFO, then waits on the last PID. The expected output is `23/0`. In 2,600 interleaved isolated repetitions per build with a 600 ms deadline, the baseline timed out twice and the candidate twelve times. Sampling found a shell blocked in `open` in both builds. At that checkpoint, the cause and the frequency difference were unresolved. The subsequent FIFO audit identifies the ordinary-path cause. [Later result](benchmarks.md#second-long-session) [Shell suite](../tests/shell.py)

3 段パイプの途中の PID を待ち、FIFO に書いてから最後の PID を待つ試験で、最初の全体試験が一度タイムアウトした。同じ配布用バイナリの再試験は完走した。各版を交互に 2,600 回、制限を 600 ms として試すと、変更前に 2 回、変更後に 12 回タイムアウトした。両版でシェルが `open` 内で待機する標本を採取した。当時は発生条件と頻度差が未解明だった。後続の監査で通常経路の原因を特定した。[修正と再試験](benchmarks.md#second-long-session)

During a documentation edit, Python reported invalid UTF-8 starting at byte `0xe4` in a quoted here-document containing Japanese. The active shell reported `BASH_VERSION=5.2.0(1)-tonari`, and the installed Tonari was 0.2.2. In isolated tests, a Python print statement with 80, 1,000, 4,093, 8,192 or 15,000 ASCII characters followed by Japanese survived the same kind of here-document byte-for-byte under both Tonari and GNU Bash. The origin of the original error is unknown. / 開発作業中、日本語を含む引用付きヒアドキュメントを Python に渡すと UTF-8 エラーが一度出た。実行中のシェルは Tonari と確認した。長さを変えた 5 例は Tonari・Bash ともバイト単位で一致し、原因は特定できなかった。

## 2026-12-04 · Qwen-assisted shell memory review / Qwen と調べた関数・配列のメモリ

A function's displayed spelling, the aliases in force when reading a deferred subscript, and its parsed executable body have different lifetimes. In POSIX mode, alternating alias and plain function definitions kept successive versions of the alias table alive. Grouping the same definitions hid the cost. A large trailing comment on the same line and the first `declare -f` on uncalled literal functions exposed two more owners. Compare live memory after the operation and after repeating it, and exercise a subscript that really needs its original alias. [Measurements and witnesses](benchmarks.md#qwen-function-memory)

POSIX モードで alias と関数を交互に定義すると、表示用の位置情報が古い alias 表を世代ごとに保持していた。同数の alias を先にまとめる対照で原因を切り分けた。関数と同じ行の大きなコメントと、一度も呼んでいない関数の `declare -f` でも、不要になった入力や構文木が残る。変更の確認には初回・再実行後のメモリを測り、定義時の alias を必要とする配列添字の動作も照合する。[実測と再現方法](benchmarks.md#qwen-function-memory)

OpenCode's local Qwen 3.6 35B identified key duplication after ordered iteration and pointed to the two growable arrays per `case` arm. It initially counted shell values as a second set of keys before enumeration. In a follow-up it conflated overwriting a colliding key with removing and reinserting it, and proposed observing internal indices from Bash. Give it the owner and the public operation, ask for a distinguishing control, then check its predictions with a real shell. Overwriting `k0` keeps the order `k642 k237 k0`. Removing it and putting it back yields `k0 k642 k237`. A Rust length assertion or a live memory counter can verify a storage choice that shell output cannot expose. [Experiments](benchmarks.md#qwen-function-memory)

ローカル Qwen 3.6 35B は、列挙時のキー複製と `case` の各分岐が持つ二つの可変長配列を正しく指摘した。一方、列挙前の値をキーの二重保持と数え、衝突するキーの上書きと削除・再挿入も混同した。所有者とユーザーが行う操作を明示して対照実験を頼み、期待値は実機で決める。上書きでは列挙順が変わらず、削除・再挿入では同じバケットの先頭に戻る。シェルから見えない内部配置は Rust 側かメモリ測定で確かめる。[試作の比較](benchmarks.md#qwen-function-memory)

Expanding a long prefix followed by a short suffix can leave nearly half the key buffer unused. Check the spare capacity after expansion and before inserting a new immutable associative key. Overwrites can update the existing value directly. Retaining the ordinary ordered string cache kept repeated key enumeration fast. Dense indexing, shared names and inline short keys each helped a different input. Time the first enumeration, overwrites and repeated expansion of `"${!m[@]}"` separately. [Native comparison](benchmarks.md#qwen-function-memory)

長い接頭辞に短い文字列を足して展開すると、格納されるキーの容量の半分近くが空くことがある。新規登録のときに余分な領域が大きいキーだけを詰め直し、上書きでは既存の値だけを変更する。通常の列挙用キャッシュを保つ判断には、短いキーでの `"${!m[@]}"` の反復、長いキーの更新、初回表示を別々に測った。[比較結果](benchmarks.md#qwen-function-memory)

## 2026-12-04 · Memory retained by a running shell / 常用時に残るメモリ

A second terminal can append indefinitely to the shared history journal. Bound the decoded suffix by the bytes added since the last refresh. When refreshing, find a complete row boundary even if the newest row alone is wider than the normal suffix. Keep the raw 4 MiB search window and the reverse scan of earlier disk blocks. A 256 KiB raw window reduced startup RSS but doubled first Ctrl-R latency for an old entry. A PTY with four appends, a fresh shell on the same journal, and a 16 KiB last row distinguishes retained history from allocator high-water marks. [Native measurements and commands](benchmarks.md#retained-shell-memory)

別端末から履歴が増えても、入力候補としてデコードしたまま保持するのは末尾の一部で足りる。最後の1行が幅広い場合も境界を確かめ、過去の行は生バイトのキャッシュとファイルの逆走査で検索する。検索用先読みを 256 KiB にすると古い履歴の初回 Ctrl-R が遅くなったため、4 MiB を維持した。消去直後の RSS にはアロケータが保持したページも含まれる。別端末からの追記、同じファイルでの再起動、長い最終行を分けて測る。[実機計測](benchmarks.md#retained-shell-memory)

Bulk completion registration can own one copy of the callback, words, prefix and suffix. Keep the options of each registered name separately and identify a newly installed definition when a loader returns 124. Ordinary scalar assignments are common in persisted function syntax trees, so only the array initializer needs a boxed payload. A child launch can share the same immutable, NUL-terminated export bytes for comparison and exec. Service names fit in one newline-delimited string with a maximum name length to reject impossible prefixes. Check a second lookup and the first lookup after mutation in addition to construction. [Completion behavior](compatibility.md#retained-history-completion) · [Measurements](benchmarks.md#retained-shell-memory)

複数名で登録した補完は語リストや接頭辞を共有できる。名前別のオプションと、ローダーの再登録を判定するための同一性は個別に扱う。読み込んだ関数ではスカラー代入が多いため、配列初期化だけを別領域に置いた。子プロセスの環境は比較と起動に同じバイト列を使い、サービス名補完は名前を連続して格納する。最大長を超える入力、接頭辞の再検索、エクスポート値の変更・解除も試験する。[比較結果](benchmarks.md#retained-shell-memory)

Packed `mapfile` rows support equal-width replacement and a variable-width last row without materializing the other strings. Test zero-byte rows, UTF-8 byte lengths, numeric updates with `set -a`, repeated tail concatenation, and shrink after a single very large row. Special variable writes must still refresh settings such as GLOBIGNORE and PATH. An equal-width write can copy the complete replacement bytes between two existing UTF-8 record boundaries, even when the number of characters changes. For repeated numeric writes, up to eight records totaling at most 128 content bytes are cheaper to update as individual strings. A length-changing interior edit uses the general representation. [Behavior witnesses](../tests/shell.py) · [Comparison](benchmarks.md#retained-shell-memory)

`mapfile` の中央行はバイト長が同じならその場で更新でき、末尾行は後続の位置を直す必要がない。空行・日本語・末尾への連続追記・大きな行を縮める場合を分けて測る。高速な数値更新でも GLOBIGNORE や PATH の設定変更は反映する。文字数が変わってもバイト長が同じなら、行の UTF-8 境界間だけを置き換えられる。数値を繰り返し更新する小配列は、8行以下かつ合計128 B以下なら通常の連続配列に移す方が速かった。途中の行のバイト長が変わる場合は従来どおり一般の配列へ移す。[再現試験と計測](benchmarks.md#retained-shell-memory)

Installed site files can dominate both RSS and source time. The first function in Homebrew's Zellij completion spans several 128 KiB read buffers. A wider speculative read on a named regular file lets the existing parser accept one complete unit. It must preserve the normal reader's observable footer and file position. Test a script that overwrites a later command, a footer appended after the initial stat, a rewound Darwin /dev/fd descriptor, an embedded here-document and the first returned completion. A giant function alone does not predict a slowdown. [Regressions](../tests/shell.py) · [Site and first-use measurements](benchmarks.md#retained-shell-memory)

実際の bash-completion は同じ本体でも、追加で読み込むファイルで挙動が大きく違う。この Mac では Zellij の補完関数が通常のバッファをまたぎ、読み進めるたびに途中までの構文解析を繰り返していた。大きな関数は通常のパーサーで一度に確認できる場合だけ先読みする。共有 FD の巻き戻し、先読み先にあるコマンドの書き換え、起動後の追記、最初に返る候補も検証する。[実測結果](benchmarks.md#retained-shell-memory)

## 2026-12-04 · Hard release size limits / 配布サイズの絶対上限

The release limit applies to the installed `libexec/tonari/bash` before compression. The v0.2.2 Linux amd64 executable occupies 2,752,888 bytes even though its Debian package occupies only 1,288,188 bytes. Check the staged file before archiving on every target. Run `python3 tests/compat/test_release_size.py` to verify that the exact limit passes and one extra byte fails. [Limits by target](../AGENTS.md#distribution-size--配布サイズ) · [v0.2.2 release measurements](https://github.com/sanohiro/tonari-shell/releases/tag/v0.2.2)

v0.2.2 の Linux amd64 版は、deb が 1,288,188 B、インストールされる実行ファイルが 2,752,888 B。圧縮率で判定が変わらないよう、全対象でパッケージに収める直前の実行ファイルを測る。上限ちょうどと 1 B 超過は上記の境界試験で確認できる。

## 2026-12-04 · Child ownership during CHLD / CHLD 実行中の子の所有者

Shell statement boundaries can reap jobs while a trap runs. Suppressing every reaped status during a CHLD action drops unrelated completions. Counting every passive reap can make a handler that runs `/bin/cat <(printf x)` invoke itself indefinitely. Track children that enter the background-job or process-substitution tables during the action, including stages retained after a partial launch. Only a successful wait status can generate a notification. The regression checks the number of callbacks and the status from a later explicit wait. When testing `jobs -l`, hold every pipeline stage whose state the assertion reads. An `&> log` redirect can let the last reader see EOF while the first command is still waiting. [Witnesses](compatibility.md#child-notifications-022) · [Native measurements](benchmarks.md#release-child-notifications)

トラップ中でも文の境界で子を回収する。すべての通知を抑えると独立した子の終了を落とし、すべてを数えるとトラップ自身が作ったプロセス置換で同じ処理を繰り返す。ジョブ・プロセス置換の登録時に所有者を区別し、後続の `wait` で得られる終了値も試験する。`jobs -l` はパイプの各段の状態を見るので、リダイレクトでパイプが外れる試験では下流の読み手も表示完了まで FIFO で待たせる。[検証方法](benchmarks.md#release-child-notifications)

A wait can collect children outside its operand set to avoid leaving zombies. Use the selected job, pipeline member or substitution when deciding which callbacks a handler consumes. A bare wait selects the active jobs and the last substitution if it is still `$!`. Older substitutions and disowned children can complete during that wait. The two wait regressions use a FIFO and check callback counts and the resulting status.

待機中には、対象外の子もゾンビを残さないために回収する。通知の扱いは、指定したジョブ・パイプラインの段・プロセス置換で決まる。引数なしの `wait` の対象はジョブと、最後の `$!` に該当するプロセス置換。古い置換や `disown` した子がその間に終了する場合も、FIFO で順序を固定して通知回数を確かめられる。

## 2026-12-04 · Sharing background completion notifications / バックグラウンド処理の完了通知

Editor filesystem probes, multi-directory Tab and the FIFO child-signal relay each have one waiter. Only the completion count and the wakeup need a shared implementation. Keep the editor result in its original type, publish it before signalling, and count directory workers that actually started. The keyboard must remain responsive while a provider is blocked, and a subsequent fork must wait for that same provider to finish. A child exiting just before FIFO open tests the separate need to wake the opening thread. The linked channel specializations disappeared on the M1. [Sizes, PTY and FIFO measurements](benchmarks.md#worker-distribution-size)

エディタのファイル照会、複数ディレクトリの Tab 補完、FIFO を開くスレッドへの子終了通知は、いずれも待ち手が一つ。完了件数と通知を共有し、照会結果は元の型のまま公開してから通知する。スレッドを一部しか作れなかった場合は、実際に起動した数だけ待つ。照会を故意に遅らせて打鍵と次の fork を別々に観測し、FIFO では open 直前に子を終了させて通知先を確かめた。[サイズと応答時間](benchmarks.md#worker-distribution-size)

For size investigations, give Qwen the current release map, the public operation and a question about what would disprove the proposal. In this round OpenCode's local Qwen 3.6 35B suggested measuring queue payload bytes, joining on the editing path and sending a byte through the FIFO. Payload bytes measure runtime storage. Joining on a key can stall editing, and writing to the FIFO changes shell-visible data. Codex used executable bytes, the next visible key and the child status as acceptance checks. On the preceding size branch, symbols named for the standard slice sorter already occupied only 5,764 bytes. Refresh the baseline before adding estimates for individual symbols. [Controlled builds](benchmarks.md#worker-distribution-size)

今回の OpenCode 上の Qwen 3.6 35B は、キュー内容のバイト数、編集時の join、FIFO に1バイト書く方法を提案した。キュー内容は実行時メモリの指標で、編集時の join は入力を遅らせ、FIFO への書き込みはコマンドに見えるデータを変える。サイズ調査を頼む際は、対象版のリンカマップと実際の操作を渡し、提案が誤りなら何を観測できるかを聞く。今回の採否には配布ファイル、次の打鍵が見えるまでの時間、子の終了状態を用いた。[比較記録](benchmarks.md#worker-distribution-size)

## 2026-12-03 · Size tuning after v0.2.1 / v0.2.1 以降のサイズ調整

Changing the compiled standard library also changes which instrumented functions match a saved Rust profile. Train each library configuration before accepting or rejecting a speed result. On M1, compact sorting lowered the linked sorting code, but a single 4,096-name locale expansion and the second Tab on a shuffled 10,000-word definition became slower. Merging runs already ordered by the real macOS comparator and ordering reused completion words by byte prefixes recovered those paths. The indexed lookup still compares entire words within prefix collisions and the explicit word-list order is observable on Enter. [Builds, controls and reproductions](benchmarks.md#v021-compact-distribution)

標準ライブラリの構成を変えると、保存した Rust のプロファイルで対応づけられる関数も変わる。採否を決める前に構成ごとに学習し直す。M1 では小型の整列で機械語が減った一方、4,096 件のロケール順展開と、順番を混ぜた 1 万語の補完定義を索引化する 2 回目の Tab が遅くなった。macOS の比較関数で既に整列している区間をマージし、再利用する補完語はバイト接頭辞で並べると、この遅延を取り戻せた。同じ接頭辞を持つ語は全文で比較し、明示した候補順と Enter で渡る引数も検証した。[実測と再現方法](benchmarks.md#v021-compact-distribution)

Reviewing the compact library also identified uses outside pathname expansion. Count UTF-8 leading bytes a machine word at a time for `${#value}`. Measure the first visible Tab and the first search that builds the persistent word index separately. A broad literal definition may repeat the same sixteen words thousands of times. Detect ascending and descending order while collecting candidates. Remove adjacent duplicates on the ordered path, sort distinct borrowed candidates on the mixed path and store one offset pair per distinct word. With 16,384 sorted entries and sixteen distinct names, the boxed index holds 256 B on a 64-bit host. For macOS collation, the length of the ordered runs determines whether merging is worthwhile; an absolute cap missed the many runs in the system manual directories. [Review and native comparisons](benchmarks.md#v021-compact-distribution)

小型の標準ライブラリに替えると、パス名展開以外にも影響が及ぶ。`${#value}` は UTF-8 の先頭バイトをマシンワード単位で数える。補完では、初めて候補が見える Tab と、永続索引を作る Tab を別々に測る。16 語を数千回繰り返す定義では、読み取りと同時に昇順・降順を判定する。整列済みなら隣接する重複を除き、順序が混在する場合は異なる語だけを整列する。64 ビット環境で 16,384 件に異なる語が 16 個あれば、索引は 256 バイトで済む。macOS のマニュアルディレクトリには整列済み区間が多数あり、その長さでマージの採否を決めると速度が戻った。[独立レビューと実測](benchmarks.md#v021-compact-distribution)

The persistent completion index is eligible only under default IFS. Calling the whitespace iterator directly bypasses the general prefix filter and iterator selection. The generic amd64 10,000-word sorted indexing median returned to the release value of 0.258 ms. Keep the live-IFS path for first-use completion. [Final native results](benchmarks.md#v021-compact-distribution)

永続補完索引は既定の `IFS` でのみ作る。この入口から専用の区切り処理を呼ぶことで、一般の接頭辞フィルターと区切り処理の切り替えを省いた。整列済み 1 万語の索引作成は amd64 で公開版相当と同じ中央値 0.258 ms。初回表示では現在の `IFS` を参照する。[最終実測](benchmarks.md#v021-compact-distribution)

Qwen 3.6 35B via OpenCode was asked first for size hypotheses, then shown symbol names and byte counts, and finally asked about the locale tables. It pointed to duplicated sort specializations. A map entry for a Rust comparator does not establish an indirect call; check the caller and generated code. Its suggestion to mark symbols `#[used]` would retain them. Variable-length offsets would change lookup cost. Direct list and text ranges removed indirection while preserving every bundled locale field. A separate build-only experiment prioritized the longest overlaps globally and saved just 928 B of text pool for additional generator complexity. [Measurements](benchmarks.md#v021-compact-distribution)

OpenCode の Qwen 3.6 35B にはまず仮説を頼み、その後に実際の関数名とバイト数、最後にロケール表の構造を渡した。整列コードの重複に目を向ける用途で役立った。比較関数のシンボル名だけで間接呼び出しとは判断できず、呼び出し元と生成コードの確認が要る。提案にあった `#[used]` はシンボルを保持し、可変長オフセットは検索コストを変える。文字列とリストの開始位置・長さを直接持たせる方式は、全ロケールの内容を保ったまま参照を減らせた。別案で重なりの長い順に文字列をつなぐと、生成処理を増やして縮んだ文字列領域は 928 B だった。[計測記録](benchmarks.md#v021-compact-distribution)

## 2026-12-03 · Testing published guarantees before release / 公開済みの仕様をリリース前に検証する

The older source review checks independent Tonari guarantees as well as direct GNU comparisons. It exposed three expectations that an audit against Bash alone had overwritten. Unquoted positional parameters in a default operand keep their initial fields. A complete here-document delimiter takes precedence over text that looks like a closing parenthesis and quote. An incomplete prompt date escape remains literal. The same run exposed element removal from the live group list being lost when subsequent lookups fetched the OS list again. Run `python3 tests/compat/source_review.py /path/to/bash /path/to/tonari --runs 0` and the group, prompt and here-document tests in `tests/shell.py`. The wait test gates the slow child on the fast child's CHLD trap so their order cannot invert under CI load. [Measured release controls](benchmarks.md#release-contract-controls)

GNU Bash との一致を確かめる試験だけでは、Tonari が公開済みの仕様を失うことがある。以前のソースレビューを通して、位置引数の分割、ヒアドキュメント終端、未完の日付書式を再確認した。グループ配列は最初の削除時に内容を保存し、以後の添字・件数・列挙に同じ値を使う。待機試験は短いスリープで順序を推測せず、先に終了した子の CHLD トラップから後続の子を解放する。[実測](benchmarks.md#release-contract-controls)

## 2026-12-03 · Reference versions for interrupted command substitutions / コマンド置換の割り込みと参照版

On Debian 12 (Bash 5.2.15) and Ubuntu 24.04 (5.2.21), a POSIX-mode substitution interrupted by its own SIGINT also terminates the caller. In ordinary mode an EXIT trap can see a partial assignment. Bash 5.3.20 and Tonari continue in the POSIX case and preserve the previous assignment in the ordinary case. Check the parent termination signal, stdout and stderr in `test_command_substitution_distinguishes_sigint_from_exit_130` and `test_capture_propagates_only_the_substitution_process_signal`. [Compatibility witnesses](compatibility.md#signal-lifetimes)

Debian 12 の Bash 5.2.15 と Ubuntu 24.04 の 5.2.21 では、POSIX モードのコマンド置換が自身への SIGINT で終了すると親も終了し、通常モードでは EXIT トラップから代入の途中結果が見える。Tonari は Bash 5.3.20 と同じく、前者では後続コマンドへ進み、後者では元の変数値を保つ。上記の2試験で親の終了理由、標準出力、標準エラーを照合できる。[互換表](compatibility.md#signal-lifetimes)

## 2026-12-03 · Backquotes with large alias tables / 多数のエイリアスとバッククォート

A backquote can expand an alias that adds a new shell input line. Determining whether that route is possible used to scan all alias values at each execution. A table now counts replacements containing newlines as definitions are inserted, overwritten or removed. Masked tables and merged POSIX subscript contexts use the same insert/remove operations. Verify the live definitions through `test_backquote_alias_mutations_at_execution`, which changes an alias through `BASH_ALIASES`, clears it in a subshell and calls the same function repeatedly. [Release timings](benchmarks.md#release-alias-timing)

エイリアスの展開に改行が含まれると、バッククォート内で次の行を新たな構文として読む必要がある。置換文字列を実行のたびに全件走査していたため、定義・上書き・削除の時点で改行を含む件数を更新するようにした。子シェルでの全削除、親での再定義、同じ関数の再実行を試験した。

<a id="launch-status-speed"></a>

## 2026-12-03 · Process ownership, exit status and repeated shell work / プロセスの所有・終了状態・反復コスト

For a background pipeline, record `pipefail` when execution starts. A caller can change the option while the job runs. Waiting for a known nonfinal PID must leave the aggregate available for the subsequent wait on `$!`. A blocked final reader makes this observable. With stage statuses 23, 7 and 0, the member yields 23 and the job yields 7 if launched with pipefail, or 0 if launched without it. [FIFO regression](../tests/shell.py) · [Bash comparison](compatibility.md#launch-status-speed)

バックグラウンドパイプの途中段を待った後にも、ジョブ全体の結果を回収できるようにする。最終段を FIFO で止めて途中段の PID を先に待ち、パイプ起動後に `pipefail` を切り替える試験で、待機対象と設定の採用時点を同時に検証できる。

Check three different observations when simplifying a launch. Read the actual parent PID in the external process, capture the shell's pipeline vector before the next command, and collect the exit reason from outside the shell. A redirected external command inside a substitution needs its substitution parent. Eight adjacent parentheses around one command can share one child while incrementing the logical subshell depth eight times. An intervening command can observe a distinct PID. Executing a text file without a shebang also carries the command hash and subshell depth across an interpreter image change. The regression checks cover the returned values, descriptor lifetime and state seen by the next command. [Launch and status contracts](compatibility.md#launch-status-speed)

起動を省くときは、外部コマンドから見える親 PID、次のコマンドで上書きされる前の `PIPESTATUS`、呼び出し元が受け取る終了理由をそれぞれ見る。括弧が直接8個連なる場合は1回の fork で深さ8を保持できた。一方、リダイレクト付きコマンド置換の親を省く案は外部プロセスから検出できた。数値 PID の `wait` は指定した段の終了を返す。後段を FIFO で待機させる試験なら、パイプ全体を誤って待つ実装も見つかる。[終了コード別の入力と結果](compatibility/suite-speed/exit-cases.tsv.gz)

The regular suites and the scaling probes answer different questions. Short `case` scripts cover the expansion rules. Sixteen changing or repeating pattern arms expose compilation cost above the shared cache capacity. Local per-arm reuse and a bounded shared cache cover both steady patterns and alternation. For `eval`, two less-than bytes are necessary for a here-document in the alias-free cache path. Reusing the single-less-than parse still opens the current file on every evaluation. A regular-file `read` refill tuned for short lines slowed alternating short and long records. [Timings, sizes and rejected prototypes](benchmarks.md#launch-status-speed)

短い `case` の正解を確認した後、分岐数・一致位置・パターン変更を別々に動かすと、12件のキャッシュを超えた際の再コンパイルが見えた。同じアームが二種類のパターンを交互に使う場合には共有キャッシュも効く。`eval` は1個の `<` を含む構文を再利用しても、毎回その時点のファイルを開く。`read` は均一な短い行では改善したが、16バイトと4 KiB が交互の入力で遅くなり、既存の読み取り量を維持した。[処理経路別の判断](compatibility/suite-speed/paths.tsv)

OpenCode with local Qwen 3.6 35B supplied four launch/status rounds and nine reviews grouped by source path. A function excerpt, a named operation, a growing input and one control produced testable ideas, including varying the wrapper around the same failing command. Its predictions for bare `wait`, which failing stage `pipefail` selects, and the identity represented by `$$` were wrong. A proposed directory-cache lifetime also missed external creates and renames. Codex derived expected values from the actual shell and child, edited the implementation and measured the result. Qwen's suggestions and independent source review each exposed different controls. No token-savings measurement was made.

Qwen には、関数の抜粋と試験名を渡し、「同じ入力で一条件だけ変える対照」と「この案が間違いだと分かる観測」を頼むと使いやすかった。引数なし `wait` は0、`pipefail` は右端の非ゼロ、実際の子 PID は `$$` では特定できない。これらは Qwen の予測と異なった。ファイルを作成・改名した直後の glob もキャッシュ案の対照になる。期待値・修正・計測・採否は Codex が担当した。トークン節約量は今回の測定対象外。[全件の調査記録](compatibility/suite-speed/)

Three more Qwen prompts covered the 147 published external benchmark cases. Its proposed extra PATH cache overlapped the existing command hash, and the proposed scalar append buffer already exists in `Variable::append_scalar` (`String::push_str`). Its proposed comparison of a sed pipeline and a here-string also changes the process topology. A shorter wall time in that comparison cannot identify an allocation cost. The original ShellSpec, fumiyas and luish cases let us check the operations each hypothesis describes. [Supplemental source and workload ledger](compatibility/suite-speed/external-workloads.tsv.gz)

既存ベンチ147項目も3回に分けて Qwen に渡した。PATH 検索結果と文字列追記用バッファはいずれも実装済みだった。sed のパイプをヒアストリングに変えると起動するプロセスも変わるため、時間差だけで文字列展開のコストとは言えない。改善案には「実装にすでにあるか」「同時に別の処理を変えていないか」の確認が要る。

<a id="invocation-dynamic-variables"></a>

## 2026-12-03 · Shell initialization and dynamic bindings / シェル起動と組み込み変数

The invocation parser, startup files and script reader each own a different part of shell initialization. Preserve an explicit stdin flag alongside a command string, apply named shell options in their startup phase, and install the original file operand as `$0` when the script opens. In a noninteractive shell inherited prompt variables disappear before BASH_ENV runs. Mask those two known environment names directly. Calling the general unset path forced a full copy and sort of environment names just to start a shell. Named startup shopt options now call the same setter as the builtin with a borrowed name. The speed and shipping-size tradeoffs are recorded in the [benchmark record](benchmarks.md#invocation-dynamic-variables).

An attribute declaration can store a sample for printing or exporting. Later reads still need the current frame, PID, directory, or clock. An inherited local retains the special assignment behavior, while ordinary indexed/associative conversion detaches it. Regression witnesses cover the element, joined array, length, environment seen by a child, and observations after returning from the function. Each local trace binding retains its caller's active output descriptor. A global replacement or unset releases the old descriptor, and an invalid assignment leaves the last valid tracer available. See the [compatibility witnesses](compatibility.md#invocation-dynamic-variables).

OpenCode with local Qwen 3.6 35B supplied four rounds of candidate inputs for these two areas. Separate prompts for argv and variable lifetime produced concrete controls. Follow-ups suggested comparing a new process to a parenthesized subshell, and varying a dash-leading shopt operand. Its predicted outcomes were frequently wrong. For example, a parenthesized subshell retains a function's local variable, and `-O -q` is an invalid shopt name. Its quoted/unquoted `echo` example hid word boundaries. Use `printf '<%s>' "$@"` with an empty argument and a spaced argument, a temporary directory with known entries for globbing, and a marker written by BASH_ENV to prove sourcing. Codex ran the probes, chose the expected behavior and made the changes. Qwen output alone did not establish any pass or failure.

起動前後で観測する値を分ける。明示した `-s` は `-c` と同時に指定しても `$-` に残る。ファイルを開く際には名前を元に戻し、BASH_ENV が変更した位置引数は引き継ぐ。PS1・PS2 を隠す処理では、すでに走査中の環境から該当名だけをマスクすると、大きな環境の全件コピーとソートを省ける。組み込み変数は `declare` 後の1回の値だけでなく、関数・サブシェル内の値、配列の要素・結合・要素数、子に渡した環境、関数復帰後の出力先を確認する。

Qwen の4巡では、一条件だけ変えた比較案が役立った。括弧内で親のローカル変数が消えるという予測は実機と異なり、引用の有無を `echo` だけで比べる案では引数の個数を区別できなかった。入力と期待値を別扱いにし、マニュアル、GNU ソース、実機の終了状態と副作用を根拠に採否を決めた。[回帰試験](../tests/shell.py)・[速度とサイズの実測](benchmarks.md#invocation-dynamic-variables)

On the final release, the macOS suite discovered 706 methods and skipped six. All 121 Rust tests passed. On an emulated Linux x86-64 musl build, the full suite retains the baseline failures listed in the benchmark record. The 15 new startup and variable regression methods are included in both runs. The final incremental review covered integer attributes at builtin and loop assignment entry points as well as ordinary scalar and indexed controls.

macOS では全706メソッドのうち環境により6件をスキップし、Rust 試験121件が成功した。Linux の機能試験には x86-64 エミュレーションを使い、今回追加した起動・変数の15メソッドも両環境で実行した。差分レビューでは `printf -v`、`read`、`for` の書き込みと、通常の整数・配列要素を対照に確認した。

<a id="signal-lifetimes"></a>

## 2026-12-03 · Signal ownership across waits / wait とシグナルの寿命

A terminal interrupt and an ordinary exit of 130 need separate tests. With job control off the foreground child and shell receive the same Ctrl-C. Reaping the child consumes the shell's interrupt even if the child handled it successfully. With command substitution, an interrupted standalone assignment retains the bytes already written, while cancellation during argv expansion prevents the utility and its redirections from running. The next prompt sees one pipeline status, 130. A batch of SIGCHLD callbacks holds the installed action until every collected child status has been accounted for. Callback status advances between invocations and the interrupted pipeline's status is restored afterwards.

ジョブ制御が無効な端末では、子が Ctrl-C を処理して正常終了した場合も親の割り込みをその場で消費する。さもないと次の `read` が取り消される。コマンド置換では、単独代入が既に受け取った出力、引数を展開していたコマンドの副作用、次のプロンプトの `PIPESTATUS` を別々に確かめる。CHLD を最初の通知で解除した場合も、既に回収した子の数だけ元の処理を呼び、最後にパイプラインの状態を戻す。

OpenCode/Qwen 3.6 35B supplied four rounds of candidate inputs. Its child-local trap, signal-vs-exit and single-child controls were usable after checking the destination. It twice identified `$$` as the subshell PID even after instructions specified `$BASHPID`. Its predictions for partial reads, EXIT ordering and the process's final wait status also needed correction. Check raw wait status, stdout, files and readiness on the native reference. One Bash command string and one explicit observable per variation were easier to validate than an unconstrained request for expected results.

Qwen を4巡利用した。親子を分けた対照例や単独の子への置き換えは使えたが、`$$` の値、割り込まれた読み取り、EXIT の順序と終了理由の予測には誤りがあった。実行済みの短い入力を一つ渡し、変える条件と確認する出力を指定する方が検証しやすい。期待値は GNU Bash のソース、実機の終了シグナル、ファイルの副作用で決める。[Compatibility / 互換性](compatibility.md#signal-lifetimes) · [Native measurements / 実測](benchmarks.md#signal-lifetimes)

The final release candidate passed the 691-method macOS shell suite (6 skipped), including all ten new methods. Under Linux x86-64 emulation using Debian with Bash 5.3.20, all ten new methods passed. The 29 full-suite failures (8 skipped) matched the starting revision by method and count. The pre-existing edited-read timeout reproduced with the reference build; isolating Tonari passed. The 85-case option/delivery matrix matched Bash on native macOS. Of the other 117 scripts, the only raw difference was whitespace around the printed subshell source in one diagnostic. Separate blocked-read and interrupted-wait checks verified preserved bytes and the later child status of 23.

<a id="arrays-clock-recursion"></a>

## 2026-12-03 · Array mutation, calendar boundaries and observable call frames / 配列・日時・呼び出しフレーム

For associative append, a later item in an ordinary assignment sees writes from earlier items. A declaration expands shell words before installing the initializer. Integer RHS evaluation can also write a sibling while a declaration is being applied. The witnesses read the sibling and the target after the command. For indexed arrays, check the number of arguments, empty elements, holes and an index variable after `[[ -v 'a[i++]' ]]`. A test of just the selected string misses a duplicated increment. A packed array made by `mapfile` also needs replacement, deleting its last row, deleting a missing row and appending after a middle deletion. Two differential runs covered 390 and 588 cases. Nested arithmetic-error recovery added 108 Bash comparisons across command strings, script files, sourced files and functions. Four GNU array scripts (5, 7, 8 and 15) were checked separately.

連想配列の通常の追記と宣言経由の初期化では、後続要素に先行の更新が見える時点が異なる。整数属性の右辺から書き換えた兄弟要素、飛び番と空文字の区別、範囲外のスライスで引数が何個渡ったかを検証した。名前参照を二段つなぎ、削除後に同じ名前へ再代入すると、属性や格納先が誤って残る問題も検出できる。算術エラーでは診断に加え、呼び出し元の同じ行と次の入力のどちらが実行されたかを確認した。

Compare time formatting at fixed instants on both sides of an offset change. Pacific/Apia skipped a calendar day, Australia/Lord_Howe repeats thirty minutes, and Asia/Kathmandu advanced fifteen minutes at the start of 1986. Python zoneinfo independently confirmed the date and offset at each instant. Darwin Bash can pair the old local calendar with a newer offset. The Linux `right/UTC` file has a distinct time scale and must display second 60 at its recorded leap. Formatting uses exported TZ and TZDIR, the effective calendar locale and, for case conversion, the character locale. The same tests exercise the history timestamp, prompt and printf consumers. A failing LC_TIME selection retains the last working value. Entering and returning from a temporary valid locale restores the caller's effective selection. *Updated 2026-12-11:* returning from a temporary binding now retries the restored `LC_TIME` as GNU Bash 5.3.20 does. When the restored value is invalid, the retry warns and keeps the locale the command used, so `LC_TIME=fr_FR.UTF-8; LC_TIME=unavailable_locale; LC_TIME=C true; printf '%(%B)T' 0` prints `January`. The earlier rule restored `janvier` and omitted the warning ([Round 2 record](#2026-12-11--round-2-review-of-the-overnight-fix-batch--夜間修正の第-2-回レビュー対応)). Each platform's format comparison covered 19,760 combinations in the C locale.

日付の期待値は固定した秒数・地域・オフセットを組にして確認した。時刻表記と時差が同じ瞬間を指すこと、夏・冬の切り替え、うるう秒、履歴・プロンプトの表示、一時的な TZDIR とロケールの復元まで調べた。GNU の装飾指定と Darwin で未対応の指定は区別した。和暦や代替数字には Linux の日本語ロケールの実測を使った。2026-12-11 更新: 一時代入から戻るときは GNU Bash 5.3.20 と同じく復元した `LC_TIME` を再試行し、無効なら警告してコマンド実行中のロケールを保つ（以前は呼び出し前のロケールへ黙って戻していた）。

The older nesting defect crossed function, eval and source entries. Commit `b55dcac` introduced guarded evaluator stacks. Finite calls at depths 8, 32, 64 and 128 returned through each entry with the expected status and state. The audit found a debugger defect on the return path. An argumentless source contributes its filename until the reader exits. An explicit source argument frame under extdebug remains visible during its RETURN trap. A nonempty source can establish the top-level invocation even if the first user read of BASH_ARGV follows a later `set --`. Observe the first bytes the reader accepts. File size alone misclassifies pipes and a descriptor positioned at EOF. General tail-call elimination would discard visible FUNCNAME, caller, dynamic locals or FUNCNEST state. We kept those frames and shared the positional snapshot where possible.

以前の再帰問題は関数・eval・source の混在で起きていた。今回は末尾呼び出しも含む216通りと、引数・shift・RETURN トラップを組み合わせた96通りを検証した。上限から復帰した後にもう一度呼び出すと、フレームの後始末も確認できる。BASH_ARGV の修正では、空ファイル、読み切った FD、内容のあるパイプを別々に検査した。末尾呼び出しのフレームはシェルから観測可能なため保持する。

<a id="brainbash"></a>

The supplied torture archive revealed two symptoms of one compatibility failure. With BASH_COMPAT=5.1, arithmetic may resolve an associative cell name in two stages. A quoted parameter spelling in the Brainfuck tape selected the wrong cell. The unmodified interpreter now prints A. Recheck the direct arithmetic command, arithmetic expansion, arithmetic for loop, stored expression, let, the expansion-once option and a skipped operand. The archive compares stderr, file contents and the PPM digest as well as stdout. Starting with an explicitly vacant destination matters for FD moves. Under Docker's x86 translation, both shells could inherit a read-only executable on FD 4. Duplicating that FD to a builtin that writes nothing succeeds.

ZIP の brainbash と短い例は、同じ添字処理の不具合だった。Qwen に委ねたのは試験案で、実装・期待値・採否は Codex が確認した。Qwen の飛び番、名前参照、時差境界、FD の対照例は調査に使えた。一方、固定日時の手計算や「引数を渡さない子関数でも親の $1 が見える」という予想は誤りだった。FD の読み取り位置も、Qwen が挙げた外部ツールなしで、移動前後に同じファイルから一行ずつ読むだけで検証できる。別の案件でも、期待値を決められる短い対照例を依頼し、期待値そのものは参照実装・独立した仕様・副作用から確定する。 [Behavior and intentional differences](compatibility.md#arrays-clock-recursion) · [Native measurements](benchmarks.md#arrays-clock-recursion)

The archive SHA-256 begins `4205fb93ff9a7cde`. Native macOS produced 24 matches and one scoped FD difference. The Linux x86-64 Docker run matched all 25 with GNU Bash 5.3.20 from the official musl image. Translation had already opened FD 4. Explicitly closing FD 4 first reproduced the same Bash difference on Linux. The Debian Bash 5.2.15 comparison matched its 24 applicable cases. All runs verified the rendered PPM digest `d91d1e07a3fe9fcfa56f3e526ed00f2ad08bf903ea38d67a2663081216ea4113`. Replay the unpacked archive with `python3 run.py --target /absolute/path/to/tonari --bash /absolute/path/to/bash --real`. The full macOS shell suite ran 681 tests with six skips, and 121 Rust tests passed. The Debian Linux suite had the same 34 failing subcases in 17 test methods as earlier runs, with eight skips. The Linux R3 driver stops on a reference assertion with Debian Bash 5.2 (time precision) or GNU Bash 5.3 built against musl (GNU libc format flags). Tonari's Linux startup and history checks in that driver passed independently.

ZIP を両 OS で再実行し、参照側の FD 4 の初期状態で差分件数が変わることを確認した。`exec 4>&-` を先頭に加えると Linux でも Bash の復元漏れが見える。デバッグ配列や互換算術の効果は修正後の公開入口で繰り返し検証した。Linux 全体試験に残った失敗は既存記録と照合し、名前と件数が一致した。

<a id="loop-allocation-audit"></a>

## 2026-12-03 · Repeated allocation in shell loops / ループ内の確保と解放

An early break in an implicit positional loop used to duplicate every argument before examining the first one. An argv snapshot can share the iterator storage across nested traversals. A live `shift` changes the session view and a different `set --` can replace it, while each active traversal still sees its original fields. A matching replacement can keep sharing. A prefix joined to `"$@"` has different first-field and empty-list rules and goes through full expansion. To check the distinction, run the positional snapshot regression with empty, spaced and replaced arguments, then compare the `for-64`, `for-128`, `for-256` and `for-mixed` workloads. [Measurements and commands](benchmarks.md#loop-allocation-audit)

位置引数を使う `for` では、最初の要素で抜ける場合にも全引数を複製していた。反復開始時の引数列を共有し、実行中の `shift` や `set --` と区別して保持する。空引数・空白入りの引数・入れ子での引数置換も検証した。通常の代入では文字列の格納領域を再利用し、自己代入でも `set -a` による子プロセスへの公開を反映する。[シェルの回帰試験](../tests/shell.py)

A formatted field can write straight into its destination. Keep the previous field boundary so a failing width reservation commits only completed fields. Character conversion for bulk `mapfile` can append into its packed UTF-8 storage. In Turkish and Azerbaijani locales, ASCII uppercase and lowercase take the byte path only when the relevant dotted or dotless letter cannot need locale-specific handling. For cached output builtins, read quoted arguments anew before each call. Check for a function override, disabled builtin or missing later operand before copying large values. [Regression witnesses and timings](benchmarks.md#loop-allocation-audit)

`printf` の引用と桁埋め、`mapfile` の大文字・小文字変換には、出力先へ直接書ける中間文字列があった。書き込み位置を記録すると、桁埋めの確保失敗時にも完成した部分だけを返せる。ロケールを変えた入力、通常とは異なる変数属性、途中で関数を定義する入力も通して、単純な入力だけでは見つからない後戻りを検出した。

Six tool-free OpenCode requests to local Qwen 3.6 35B supplied leads at successive revisions. Its suggestions about padded `%b`, shell quoting and per-record case conversion led to verifiable savings. It also described a stack `Cell` and an `itoa::Buffer` as heap allocations, and described moving an iterator as copying its elements. Its final two sample scripts printed nothing on either shell, although its answer predicted output. Add an explicit observation and compare stdout, stderr and status. A probe with increasing repetition counts distinguishes one allocation for a loop template from allocations on every invocation. [Reproducible driver](../tools/bench_loop_allocations.py)

Qwen には候補と反例を依頼し、Codex が確保を数えて実装・再試験した。Qwen が予想した出力も確認対象になる。`X=1; X=$X` のような代入だけの例では何も表示されないため、`printf '<%s>' "$X"` を追加して状態を観測した。ループを作り直す回数と、同じループ内の反復回数を別々に増やすと、初回だけの準備と各反復での確保を識別できる。 Linux の端末試験では、ファイル作成の直後に検査すると書き込みより先に空ファイルを読む現象も、変更前後の両方で再現した。

<a id="shell-input-qa"></a>

## 2026-12-03 · Who reads a shell word and when / 展開する時点とプロセス

A here-document has two lifetimes. The input reader collects the body even for an uncalled function or a skipped command. Execution expands an unquoted body only after earlier redirections succeed. A marker function that prints `M` on stderr and a value on stdout makes those events independently observable. Compare a direct external utility, a shell function, a pipeline and a capture using the same body. Read back the actual files for both orders of `2>&1`. A filename containing the shell depth exposed a bug that comparing stdout alone missed. [Replay driver](../tools/ci/shell-io-audit.py) · [Compatibility witnesses](compatibility.md#shell-input-qa)

ヒアドキュメントは、読んだ時点で本文を確保し、実行対象になった時点で展開する。未呼び出し関数、短絡、引用した終端語、先行する open の失敗で、本文をどこまで読み、何回展開したかを別々に確認する。パイプではコマンドの引数、代入、リダイレクト先、本文を別々に観測する。外部コマンドと関数で見える `BASH_SUBSHELL` が異なるため、出力先のファイル名も検査する。

For legacy backquotes, a later input line can see an alias or grammar option changed by an earlier line. A later syntax error keeps the earlier stdout. When an alias adds lines inside a prompt, the prompt escape positions must follow the surviving source bytes. For child completion, observing a process disappear and retrieving its exit status are separate checks. A handler can itself wait for the selected child. The interrupted outer wait still owns its result. [Regression tests](../tests/shell.py) · [Timings and sizes](benchmarks.md#shell-input-qa)

バッククォート内では、前の行で設定したエイリアスや `extglob` が次の行に効く。後の行の構文エラーでも先に書いた標準出力は残る。プロンプト中の複数行エイリアスでは、書き換え後も作業ディレクトリなどの展開位置を保つ。子プロセスは、回収時点、トラップ中の wait、外側の wait の PID と終了値をそれぞれ観測する。

Across 15 tool-disabled OpenCode requests, Qwen 3.6 35B proposed selected/skipped controls, separate stdout/stderr markers and repeated function calls with changed variables. Its predictions needed an executable oracle. One proposal labeled `$(...)` as a backquote, another put a here-document on one physical line, and a later response named “Quoted Heredoc” contained no redirect. Verify that a suggestion actually reaches the named feature before counting it. Codex wrote the changes and compared real output, status, files and child ownership. [Replay cases](../tools/ci/shell-io-audit.py)

Qwen には少数の対照例を依頼し、標準出力、標準エラー、作成ファイルと終了値を挙げてもらうと、試験の着想を得やすい。一方、「バッククォート」の案が `$(...)` だったり、「引用したヒアドキュメント」にリダイレクト自体がなかったりした。試験名だけで網羅済みにせず、Codex が対象構文を確かめ、Bash と Tonari の実測で期待値を決めた。

<a id="resource-operand-audit"></a>

## 2026-12-03 · Releasing shell state and checking conditional operands / シェル状態の解放と条件式の監査

A deletion in a shell can mean either “forget the local entry” or “keep an inherited or synthesized value hidden.” Tonari kept an empty binding even for an ordinary global that had never existed in the parent. Exporting and then deleting a shell-only function similarly kept a deletion record for each distinct name. Removing those entries at their owning tables bounds both workloads while preserving local shadowing and masking of inherited variables and function exports. Repeat with distinct names and with one reused name in the same live shell. The table-count regression is more direct than the process RSS alone. [Resource measurements and commands](benchmarks.md#resource-operand-audit)

A kernel child and its shell wait status have different lifetimes. Poll owned PIDs when Tonari is blocked on input, a foreground process or a capture. Save their statuses independently so that a later explicit wait still works. Completed script job rows are compacted in batches once the table reaches twice the 4,096-status limit. Running and stopped jobs and the last asynchronous PID survive compaction. A streamed script can share its pipe with another reader. A queued-byte count is only a hint, and a child can exit while input is still available. The read guard observes child transitions and restores the signal disposition and mask before executing shell code. The native checks covered both reader orders, inherited blocked signals, an explicit trap and status 7 on the subsequent wait. [Source and integration witnesses](../tests/shell.py)

削除後も親の環境値を隠す必要がある変数と、シェルだけで作って捨てられる名前を区別する。関数の export 解除にも同じ区別が必要になる。同名を繰り返す対照と異なる名前を増やす試験を同じプロセスで行い、RSS に加えて内部表の件数を確認した。子プロセスは入力待ちでも回収し、後の `wait` に必要な状態だけを保存する。共有パイプの残りバイトを別の読み手に取られる場合と、入力が残っている間に子が終了する場合の両方を試した。入力が終わった後は呼び出し元のシグナルマスクとトラップも確認した。[実測](benchmarks.md#resource-operand-audit)

For shell-language reviews, record the **number and bytes of the arguments**, the status seen by the next expression, and whether a later operand was evaluated. These distinguish an empty list from one empty field and an inherited status from a substitution's status even when printed output looks identical. The selected `:-` and `:+` operands, quoted arrays in a `case` pattern, and an index containing `$?` in an indirect arithmetic condition all exposed defects. GNU's default and POSIX modes also differ. Test both explicitly. [Behavior and retained differences](compatibility.md#resource-operand-audit)

OpenCode's local `llm-server/align-qwen36-35b` supplied hypotheses only, from selected source excerpts in separate tool-disabled sessions for lifetime, expansion, case, if, safeguards and simplification. It identified the function export table as worth checking, but the retained entries were deletion markers. It suggested testing quoted lists, sparse indices, later arms and empty bodies. Some proposed examples used `echo`, set positional arguments but read a different array, or described branches that were absent from the cited function. The reviewer and executable comparisons supplied the exact status and field-boundary defects. The broad 1,261-case pass surfaced the known single-evaluation difference. Focused tests supplied the new defects. An extra 2,040 comparisons changed positional arguments during the same word and checked both the vector passed to the command and the next value of "$@". A faster trial that kept a live reference lost an earlier empty argument when a later substitution ran `set --`. The revision snapshots the fields before that mutation. For cleanup, Qwen spotted duplicated scalar wrapping. Reusing the existing helper removed the duplicate. Its proposed alarm helper referred to an unverified second caller. Supply both sides of an ownership boundary, ask for a distinguishing input, and treat the answer as a candidate until the ordinary entry point agrees.

Qwen には該当ソースを渡し、観点と反証例を依頼した。関数の export 表や条件分岐の未実行経路への着目は役立った。一方、`echo` の表示だけでは引数の欠落を区別できず、例の変数名や関数の説明にも誤りがあった。Codex が引数の個数・バイト列、次に見える終了値、副作用を確かめた。同じ単語の後半で `set --` や `shift` を実行する2,040件では、展開結果と操作後の引数を別々に検証した。高速化の試作が空引数を落とすこともこの比較で見つけた。共通化は既存のスカラー変換関数と標準 FD の境界定数を再利用した。別の呼び出し元が実在しないヘルパー案は採用しなかった。[互換性の実例](compatibility.md#resource-operand-audit)

The defensive source pass traced temporary creation, here input, capture, history replacement, internal descriptors and startup environment imports. The tests checked independent private inodes, owner-only permissions at creation, close-on-exec, read-only here input, restored stdout, and equal-ID `-p` startup. An existing history file with mode `0640` retained that mode through Tonari's replacement. Bash 5.3.20 recreated it as `0600`. Unequal-ID startup was inspected in source; ACLs, extended attributes and interrupted replacement were outside the measured cases. No new vulnerability was confirmed on these paths.

防御面では、一時ファイル・here 入力・出力の捕捉・履歴の置換・内部 FD・起動時の環境インポートを追跡した。一時ファイルの権限、exec 時の FD 閉鎖、読み込み専用の入力、出力先の復元、通常ユーザーでの `-p` を確認した。指定済み履歴のモードは Tonari が保持し、Bash 5.3.20 は `0600` にした。実効 ID が異なる起動はソースで確認した。この範囲で新規脆弱性は確認されなかった。

<a id="qwen-size-20261203"></a>

## 2026-12-03 · Reducing Linux locale data with local Qwen / Qwen と調べた配布サイズ削減

Tonari's static Linux build includes translated weekday and month names. The build script can store the end of one string and the start of another at the same offset. It first removes strings contained in a longer entry, then joins overlapping strings at UTF-8 character boundaries. The shell still reads each value directly by offset and length. An independent comparison decoded all 16,081 entries across the 336 locales. The complete `printf` comparison also matched on 31,248 outputs. The macOS build uses the system time locale and produced an identical executable with the same PGO profile. [Release sizes, native timings and reproduction](benchmarks.md#qwen-size-20261203)

Two fresh, tool-free OpenCode sessions with `llm-server/align-qwen36-35b` received the option table and locale generator respectively. Qwen identified the per-option function pointers as a possible source of relocations. Two working alternatives saved only 496 and 512 bytes on macOS. Its separate prediction that doubling the locale length block halves the offset table was checkable with the existing data. Every string still requires an offset, and padding at length transitions raises the combined offset and length storage from 13,722 to 13,863 bytes. For a similar review, give Qwen the data layout and ask which section should shrink and how to disprove the prediction. Check its arithmetic against the real entries before prototyping.

Linux の曜日・月名などはビルド時に詰められる。ある文字列の末尾と別の文字列の先頭を共用して、実行時は従来どおり開始位置と長さだけで読めるようにした。336ロケールの全項目と、実際の `printf` 出力を照合した。Qwen の関数ポインタ表への着目は試作に役立った。一方、「ブロック幅を倍にするとオフセットが半減する」という見積もりは、実データで数えると埋め草が増え、表は141バイト大きくなる。次回も Qwen には縮むはずの箇所と反証方法を挙げてもらい、採否には配布ファイル全体と対象操作の実測を使う。[計測条件と採否](benchmarks.md#qwen-size-20261203)

## 2026-12-03 · Delegating test design to local Qwen / 他プロジェクトでの Qwen の使いどころ

Tonari's overnight QA database contains 163 executed Qwen cases and 113 seeded cases. A Qwen sequence exposed one reproducible command-lookup discrepancy. Verify the counts with `SELECT source, verdict, count(*) FROM cases GROUP BY source, verdict`. The generator supplied actions, while the runner checked the actual command, arguments or screen. [Overnight results](#supervised-qa) · [Earlier classification and source-reading trials](#delegation-check--任せられる仕事の検証)

We tried the same division of work on a synthetic two-unit reservation API. Three keys could reserve or cancel. Before requesting cases we prepared a reference and four faulty variants. The model saw only the contract. Eight fresh, tool-free OpenCode 2.4.3 sessions used `llm-server/align-qwen36-35b`, two per prompt. With six inputs of exactly five operations requested, only 3/6 and 0/6 met the format. Allowing a sixth operation in the saved answers made all twelve executable. Each batch exposed three of the four faults, with a different fault missed by each. One sequence reserved A and B, tried C while full, cancelled A and B, then retried C. It exposed a rejection that incorrectly survived a change in stock. Two later runs expressly requested a retry after a rejection and allowed one to six steps. Neither reply included the required transition. A runner can check that the *same key* was denied, capacity returned and the key was retried.

When asked to predict final stock and active keys on six fixed sequences, Qwen got 0/6 and 2/6 correct with abbreviated actions, and 3/6 twice with full operation names. For the control, two independent reference implementations agreed on all 7,776 five-step input traces. This small space fits exhaustive testing. For Tonari, where PTY replays take time, the model can propose short inputs for expensive runs. These results establish neither a general model accuracy nor a Codex token saving.

一晩の Tonari 試験276件のうち Qwen 由来は163件で、再現して修正できた探索の表示差が1件あった。別題材の在庫予約では、「5手ちょうど」を「6手まで」に緩めて再採点すると、Qwen が出した2組の操作列はそれぞれ仕込んだ不具合4種のうち3種を検出した。一方、最終在庫と予約者を当てる問題は、操作名を省略せず渡しても2回とも6問中3問だった。「満杯で断られた予約を空きが出てから再試行する」という明示的な依頼も2回とも達成できなかった。試したい操作列は任せられる。期待値と必須の操作順は実行側で確かめる。全列挙できる小さな状態空間には固定テストや全列挙を使う。

On the trial machine, replay the archived model replies and seeded controls without querying the model again.

```sh
cd "$HOME/Library/Application Support/TonariQA/experiments/2026-12-03-reservations"
python3 trial.py evaluate
python3 guided.py score
```

## 2026-12-03 · Merge check for command lookup / コマンド照会のマージ時検証

The native Yash comparison caught an absolute-to-relative output change in `command -v ./q` when Tonari was invoked as sh. GNU Bash 5.3.20 also produced a relative name. POSIX requires an absolute pathname in this case. Direct mode, pipeline and command-substitution witnesses now keep the Bash-mode spelling and the POSIX-mode spelling visible separately. [Compatibility and standard](compatibility.md) · [Regression](../tests/shell.py)

Bash と同じ出力でも、POSIX モードでの契約を壊す例がある。v0.2.0 との比較で見つかった `command -v ./q` は、マージ前に通常モードと `sh` 起動の両方で再現し、POSIX モードを修正した。

## 2026-12-03 · Darwin descriptor enumeration at script restart / スクリプト再起動時の Darwin の記述子列挙

On macOS 27.2.1, `proc_pidinfo(PROC_PIDLISTFDS)` on the current process returns zero bytes for a valid empty descriptor list and preserves the previous errno. An invalid PID also returns zero bytes and sets ESRCH. Clear errno before probing to distinguish the two outcomes. On the first PR candidate an unlinked Tonari with all standard streams closed returned 126 when starting an executable text file. With the corrected check, the child can open its own output and exit 7, as on Bash 5.3.20. [Regression test](../tests/shell.py)

Darwin の記述子一覧は、正常に0件でも呼び出し前の errno が残る。事前に errno をクリアし、失敗と取り違えないようにした。通常起動と `exec` で、標準入出力をすべて閉じて子を実行し、ファイルへの出力と終了値を確認する。[互換性の記録](compatibility.md)

An explicit inputrc descriptor can have zero reported size and still contain ordinary key definitions. The initial PR treated a pipe like a named startup file and rejected `bind -f <(producer)`. The revised reader accepts a FIFO behind an explicitly supplied descriptor path, including the descriptor held open by the shell, and consumes the bytes until EOF. The normal startup reader still bounds its read by the opened file's extent. [Compatibility witness](compatibility.md#ten-qwen-trials)

明示したパイプでは、ファイルサイズの報告値から入力の長さを決められない。通常ファイルと、利用者が `bind -f` に渡した記述子の読み方を分け、両方でキー割り当てを確認した。

<a id="ten-qwen-trials"></a>

## 2026-12-03 · Ten supervised Qwen trials / Qwen と行った10巡の調査

OpenCode ran ten separate, tool-free requests to local Qwen 3.6 35B. Each request included the relevant source and asked for a growing input, a counterexample and an observable outcome. Codex traced the callers, wrote the changes and compared release executables. The ten rounds also exercised startup, editing, completion, painting and a small script through their public entry points. [Measurements and commands](benchmarks.md#ten-qwen-trials)

| Round | What Qwen suggested and what the source or experiment established |
|---:|---|
| 1 | Skip inherited-environment work or the personal rc when Tonari is absent from PATH. Exported functions and the configured rc still apply when the executable is invoked by absolute path. A first-byte environment filter had no consistent timing advantage. |
| 2 | Inspect inputrc loading before the first prompt. Qwen correctly identified the default key table as compile-time data. The repeated work was resolving each action in `configure`. A small compile-time index serves inputrc and named `bind` operations. Mixed-case Readline names now also work. |
| 3 | Add an ASCII shortcut to `next` and an editing scratch buffer. Both already exist. A separate direct wrapped-cursor calculation failed the key-to-visible-response test on 16, 544 and 896 bytes. We discarded it. |
| 4 | Cache ordinary completion arguments. The history hint checks at most eight entries and `strip_prefix` borrows. A cache keyed only by the command line would miss changes to live history and the working directory. |
| 5 | Delay the recall copy and cache reverse-search positions. The recalled line becomes an editable draft immediately. Search already tracks its direction and current position. We measured both revisits and Ctrl-R with saved history. |
| 6 | Store an undo string length and skip queue eviction while typing. Rust strings store their byte length and eviction enforces the byte budget even when adjacent changes coalesce. We compared paste and undo in short and 1 MiB drafts. |
| 7 | Inspect grapheme fitting in picker rows. The visible cell budget already stops the scan, and caret-escaped controls really occupy two cells. Printable ASCII labels can be fitted and copied in runs when their cut points are safe grapheme boundaries. |
| 8 | Choose fork or posix_spawn by resident memory. The proposed page-fault explanation lacked evidence. Ordinary external commands, changed exports and a direct C control gave us a way to check the cost of launching the same process. |
| 9 | Remove the EINTR retry around descriptor duplication. A successful dup2 already makes one call. We retained retry handling and compared actual pipelines and stderr redirections with Bash and a native process control. |
| 10 | Vary the number of arms before a dynamic case pattern. The old evaluator could examine the prefix twice. Its comparison count grew linearly. Keeping the current arm and alternative avoids that extra pass. Independent review added all-static controls and exposed a regression in the first prototype. |

Qwen was most useful when it named a reachable call and an input we could scale. Separate the inventory of work already avoided from the proposed change in the prompt. Ask for the exact allocation or system call and a case in which removing it breaks observable behavior. A rising latency by itself cannot distinguish repeated work per arm from quadratic growth. Earlier sessions similarly identified discarded text-history allocations, the scan of long plain runs in escaped output, and repeated paint work. Their proposed shortcuts needed witnesses for history numbering, output bytes and graphemes across keystrokes. [Text history](benchmarks.md#qwen-startup-history) · [Builtin output](benchmarks.md#builtin-output-trial) · [Syntax colors](benchmarks.md#editor-color-paint)

The pipe/redirection prompt requested at most two hypotheses and 210 words. Qwen returned 100 numbered items, many just restating that a call was necessary. A proposed cap in the prompt did not bound the review cost. For unattended runs, count well-formed candidates before putting them in the review queue. The experiment did not measure Codex token savings.

各巡で対象ソース、入力を増やす方法、反例、端末から観測できる結果を Qwen に求めた。起動時の inputrc 読み込み、候補一覧の文字幅処理、動的な `case` パターンに至る経路は、有効な調査の入口になった。一方、①環境変数と rc の省略、③既存の ASCII 高速経路の再実装、④⑤履歴キャッシュと編集用コピーの削除、⑥文字列長の再保存、⑧メモリ量による fork への切り替え、⑨割り込み時の再試行削除は採用を見送った。⑦の制御文字は画面で実際に2セルを使う。⑩で同じ分岐を2度たどる処理は線形で、Qwen の「二次」という説明は実装と合わなかった。リダイレクトの巡では「最大2案・210語」の指示に100項目が返った。自動実行する場合は、レビュアーに渡す前に件数と形式を機械的に制限する。今回は Codex のトークン節約量を計測していない。

過去の試験も含め、Qwen への依頼は「この入力が通る関数、既に省けている処理、増える処理、仮説を否定できる入力を各1つ」と絞ると結果を検証しやすい。履歴の番号、エスケープ出力のバイト列、色付き文字の境界など、最適化で壊れうる期待値と受け入れ判定は Codex が別に用意する。[10巡の計測](benchmarks.md#ten-qwen-trials)

<a id="editor-color-paint"></a>

## 2026-12-03 · Terminal paint with local Qwen / 端末描画を Qwen と検証

OpenCode's local Qwen 3.6 35B traced repeated grapheme checks and redundant terminal color transitions in the editor. A focused follow-up also identified literal runs inside ordinary single quotes. Source inspection ruled out its prompt-only ASCII cache and unconditional span deduplication: a prompt can contain control bytes, a following draft can contain wide glyphs, and dropping a range could leave input unpainted. The accepted scanner jumps to the closing single quote. The renderer tracks color for the visible range and restores terminal defaults before neutral text. A shared boundary routine handles the CRLF exception and consults Unicode grapheme segmentation on mixed or non-ASCII edges. The independent review found that this same boundary also matters between two separate key events. Frozen baseline `c77344c`, first paint trial `5e41fb3`, reviewed runtime `26eae1c`. [Native PTY timings and distribution sizes](benchmarks.md#editor-color-paint) · [Wrap regression](compatibility.md#editor-color-paint)

Qwen に表示関数を渡すと、色境界ごとの Unicode 判定と、隣接する色の間に送る余分なリセットを指摘した。編集前からキャッシュする案は使わず、実際の文字列だけで境界を決め、同じ色が続く部分と単一引用符の中をまとめて処理した。独立レビューでは、Unicode の先行文字と次に入力した英字が一つの表示単位になるとき、行末で分断される問題も再現した。修正版では増分表示と Ctrl-L の再描画で同じ行に収まる。色とカーソル位置と Enter の引数を確認した。[測定条件・再現コマンド](benchmarks.md#editor-color-paint)

<a id="builtin-output-trial"></a>

## 2026-12-03 · What local Qwen found in shell output / 表示処理を Qwen と調べた結果

In a one-off OpenCode session, Qwen 3.6 35B first suggested buffering stdout and adding a newline on the bare `%s` fast path. The existing implementation already borrows that argument and preserves the absence of a newline. A second prompt supplied `printf::render`, `echo_into` and `escapes::decode` and asked it to distinguish allocation, copying and per-byte work. It correctly identified the temporary allocation and second copy of each `%b` operand and the byte loop over plain text. The resulting code keeps the common short stdout paths, reuses a bounded buffer for other stdout writes, and copies long spans during escape decoding. Both Bash and Tonari flush only completed lines from earlier operands before a warning in the current `%b`. The regression also checks byte counts and early termination. [Regression witnesses](../tests/shell.py) · [Timings and size](benchmarks.md#builtin-output-trial)

Qwen に最初に表示全般を尋ねると、改行しない `printf '%s'` に改行を足す案も出た。次に対象関数を渡し、どこで割り当て・コピー・1バイト走査をするかを分けて尋ねると、`%b` が文字列を二重に作るコストを特定できた。Codex は書式の幅や精度に応じて直接デコードし、残す出力バッファを最大 4 KiB に抑えた。警告と表示の順序、出力失敗後の次の表示、エスケープ密度による逆転を確認して採用した。独立レビュー対象のランタイムは `c77344c22d1f`。M1 の擬似端末で短い1行を表示する時間と、起動済みシェルでの繰り返し出力を別々に測った。[実測と再現手順](benchmarks.md#builtin-output-trial)

## 2026-12-03 · One-off startup trial with Qwen / Qwen と起動時間を調べた単発試験

OpenCode's local Qwen 3.6 35B received startup and history source excerpts in a tool-free session. It located a cost on the real path to the first prompt. When a user sets `HISTFILE` to a large plain text file, `start_interactive` loads it through `history_file` and `read_history_file`. The old reader allocated an entry for each nonempty command before trimming in batches, even with `HISTSIZE=500`. The default Tonari journal follows a different path. Qwen suggested reading only the tail. Output from the shell established two constraints on the discarded prefix: its commands contribute to event numbers, and a decoding error must preserve the valid preceding history and offset for the next `history -n`.

The accepted reader validates in file order. Within each complete block of ordinary text it counts the discarded commands and stores the ones that can survive the configured limit. Timestamped Bash history and the native journal retain their format-specific readers. Review rejected a prototype that held blocks of blank padding across the import. The regression also covers blank lines, CRLF, a timestamp-like command in the middle of plain text, incremental appends and invalid UTF-8. [Regression witness](../tests/shell.py) · [Timing, memory and sizes](benchmarks.md#qwen-startup-history)

Qwen's other suggestions did not hold up on the ordinary startup path. The opened history descriptor supplies the identity of the file actually read, which can differ from earlier pathname metadata. In the clean-launch follow-up, Qwen attributed profile parsing to nonexistent methods on `Environment`. Starting an interactive shell with `--noprofile --norc`, inherited `SHLVL=7` and a tiny exported function still produced `8 inherited` on both Tonari and GNU Bash 5.3.20. [Environment import](../src/startup.rs)

ツールを使わせずにソースを渡したところ、Qwen は独自指定のテキスト履歴を読む際、後で捨てるコマンドまで文字列にしている箇所を特定した。末尾だけを読む案では、履歴番号と不正な UTF-8 の手前までの読み込み結果が変わる。採用版は順に検証し、各ブロックで保持対象外になる行の割り当てを省く。通常起動について Qwen が指摘したプロファイル解析の呼び出しは実装に存在しなかった。起動時間と最初の履歴呼び出しを擬似端末で別々に検証した。[実測条件と結果](benchmarks.md#qwen-startup-history)

## 2026-12-03 · First 24 supervised batches / 継続 QA 24巡の結果

The overnight trial ended at 06:20 JST on December 3 after 46 completed batches and 276 cases. One reproducible difference had been fixed. No findings awaited review. The local LaunchAgent was unloaded and disabled for future logins. The SQLite records remain available for replay.

一晩の試験は12月3日06:20（日本時間）に終了した。46巡・276件のうち、再現差1件は修正済みで、未処理の指摘は0件。定期ジョブを停止し、次回ログイン時の自動起動も無効にした。試験記録は再現用に保存した。

The scheduler delivered its first coverage review to the owning Codex thread. Batches 1–24 offered Qwen 72 lookup slots and 72 picker slots. It filled 47 and 38 respectively. Of 129 returned proposals, 28 duplicated an existing case in the same test context and 16 failed the fixture rules. Three lookup batches returned one line each and left 15 slots empty in total. Seeded proposals filled the remaining 59 slots. The stored cases contain 143 passes, one previously fixed lookup difference (row 15) and zero unstable cases. All 144 matched the expected result when independently replayed on signed build `77f90228fa6a` and on the new candidate. The case dispositions preserve the digest of the build actually checked. Inspect the historical counts with `SELECT topic,source,verdict,count(*) FROM cases WHERE rowid BETWEEN 1 AND 144 GROUP BY topic,source,verdict`.

All action names occurred, but the original grammar could not move a selection back up. The lookup cases also missed running the fallback and restoring the local file in that order. The next prompt chooses a rarely seen sequence from the last 72 cases of that topic, describes the interaction in words and requests six numbered rows. The runner retains the model's line labels so a missing third row leaves the third slot to the seeded control. It now exercises Up and Down at both ends of the list and with zero matches. The PTY observer verifies the count, preview text, every visible choice and selection marker, the exact draft and caret on dismissal, and the arguments received on execution. Regression controls include an incorrect preview with the correct count and a visually truncated Japanese filename. [Model instructions and observer](../tools/ci/qwen-cases.py) · [Regression controls](../tests/compat/test_qwen_cases.py)

初回の自動呼び戻しで24巡・144件を確認した。Qwen は探索47/72枠、補完38/72枠を担当した。返答に含まれた129案中、重複が28件、不正な操作が16件で、ほかに返答から抜けた枠が15件あった。新しい不具合・不安定例はなく、以前直した表示差を含め144件を再実行した。次の巡回では、操作名の使用回数に加えて操作の並びを見て、選択を上に戻す操作やリスト端を検査する。行番号が抜けても後続案の確定・取消の割当は保つ。速度確認では相対パスの有効性を毎回保ちながら、ディレクトリ移動時の一時領域を再利用した。[実機計測とサイズ](benchmarks.md#qa24-relative)

After independent review of the runner (`353f8365`) and runtime change (`c5b4e090`) in an isolated snapshot, the local job switched to the verified signed binary `1e8974aaa994`. In its first two production batches (26–27), all twelve Qwen proposals ran and passed. Ten complete sequences were new relative to cases 1–144. One moved down, up and down before cancelling. The lookup batch still did not exercise `REMOVE RUN RESTORE` in that order. Compare `proposals.lines` with `cases.ops` to see what the model supplied and which final action the runner added. 新しい指示での最初の12案はすべて実行でき、最初の144件になかった並びは10件だった。探索には未試験の並びが残り、案の採用率と操作範囲は個別に追跡する。

<a id="supervised-qa"></a>

## 2026-12-02 · Supervised local-model trials / ローカルモデルの継続試験

Qwen supplies names of fixture operations. The runner supplies the commands and the final accept/cancel or lookup/execute steps. It rejects illegal transitions, records seeded replacements separately, and replays a difference twice in fresh sessions before queuing it for review. A cache restore has an explicit Tonari expectation. Other lookup observations use the reference shell for stdout, recorded action status, process status and presence of diagnostics. Picker checks use visible query, selection, cursor and captured argv. A two-row terminal hides the context heading and a 24-row terminal restores it. Suppressing the resize or keeping the pre-Backspace frame must fail the controls. Each SQLite observation identifies the candidate, reference, runner, PTY observer and environment. Finished cases survive interruption. [Batch runner](../tools/ci/qwen-cases.py) · [Negative controls](../tests/compat/test_qwen_cases.py)

During the overnight M1 trial a per-user LaunchAgent ran one batch of six lookup or picker cases every ten minutes and resolved the tested binary once per batch. It queued reproducible differences and unstable samples for Codex. Three consecutive batches without a valid model case triggered an early coverage review. The 24-batch review included remeasurement of one speed or size case. The job was unloaded and disabled when the trial ended. The local SQLite tables `batches`, `cases` and `deliveries` retain the history. The repository's batch runner is invoked explicitly.

The lookup trial confirmed the documented priority of a local executable that reappears ahead of a cached relative entry. A dotted PATH component can be a symlink to the current directory. A cached lookup must still check its identity and the current EXECIGNORE setting before substituting a local path. Multiple spellings can refer to the same directory. A worker uses a filtered copy of its entry and performs filesystem checks off the input thread. A later unattended Qwen sequence, `REMOVE RUN LOOK`, found a second difference. After execution had cached the relative winner, the query printed `bin/q` where GNU Bash 5.3.20 printed `./bin/q`. Tonari now preserves the query spelling and the raw `BASH_CMDS[q]` value separately. [Shell witnesses](../tests/shell.py) · [Compatibility results](compatibility.md#supervised-lookup)

A first optimization deferred validation of automatic relative hashes across directory changes. After a visit to a directory where the cached file was missing, a later file creation could revive that entry ahead of an earlier executable. Read-only command substitution could also change the parent's view. The trial was discarded. The accepted change skips the table walk for tables populated entirely by absolute or explicit bindings while preserving immediate invalidation of automatic relative paths. A separate picker test failed on both baseline and candidate because it expected the query in row zero. Both showed the documented completion context there. The updated test verifies the context, exact filter and selected entry. [Native timings, rejected trial and sizes](benchmarks.md#supervised-lookup)

この一晩の試験では10分ごとに Qwen と乱数の試験案を実行し、同じ差が3回出た場合と結果が揺れた場合を区別して保存した。Codex が修正を判断し、24バッチの確認時に未達の速度・サイズ項目も1件実測した。試験終了時に定期ジョブを停止し、次回ログイン時の自動起動も無効化した。端末試験は候補の画面だけでなく、端末サイズ変更後の新しい描画、Backspace 後の完全な文字列、確定後の引数を検証する。コマンド探索では、復元したローカル実行ファイルを優先する既存仕様を維持した。通常の定期試験が新たに見つけた `./bin/q` の表示差も修正した。相対キャッシュを遅延検証する高速案は、実行先が変わったため不採用とした。絶対パスと明示登録だけの表に対する `cd` の高速化を残した。

The first two live batches on signed build `77f90228fa6a` accepted all six Qwen lookup proposals and five of six picker proposals. The rejected picker sequence appended `SNOW` after `APPLE`, leaving no match for the assigned Enter. One seeded sequence filled that slot. All twelve executed cases passed. On the earlier build, the first picker batch discarded all six model proposals, each of which moved down too far or started from an empty filter with Backspace and then moved too far. Stating how many items remain after a filter makes the assignment clearer. This small sample measures whether a proposal can be executed. The stable finding in case 15 is separate evidence that a generated sequence can expose a real shell defect. Query `proposals`, `batches.stats` and `dispositions` to recover the original lines, counts and checked build.

修正版で最初に動かした2巡は、コマンド探索が Qwen の6案すべて、補完が6案中5案を採用し、乱数で補った1件を含む12件が合格した。不採用の案は `apple` の後に `雪` を入力し、候補ゼロで確定する手順だった。操作名・候補数・確定時の条件を具体的に伝え、元の提案と実行できた件数を分けて記録すると、指示の改善と障害発見の両方を追跡できる。

## 2026-12-02 · Local Qwen as a PTY test designer / ローカル Qwen による端末試験案

OpenCode 2.4.3 with `llm-server/align-qwen36-35b` generated six key sequences for the completion picker. The task required three acceptances and three cancellations. Four initial sequences asked to move down after a filter left one candidate, outside the requested operation set. The other two passed. After one round of runner feedback, all six sequences ran, but the batch still contained four acceptances and two cancellations. Check both the preconditions for each action and the requested mix across the batch in the runner. Six sequences from a separate state-aware random generator (seed 42) also passed. No shell defect was observed in this pilot.

Replay the four edited or accepted sequences by opening the filter on an empty argument with `pick`, a space and two Tabs. Use a completion function with `COMPREPLY=(apple berry '雪 山')` and `complete -o filenames -o nosort -F items pick` over files with those names. Filter by `apple` or `雪` and press Enter, at the original 24×80 size or after setting the terminal to 24×80 for apple or 8×32 for snow. For the cancellations, type `zzz`, erase three characters and press Esc, or type `applezzz`, erase three and press Ctrl-G. Append a separate `MARK` argument and execute. The picker should close and the capture function should receive the selected filename followed by the marker on acceptance, or just the marker on cancellation. All six revised cases and the random controls were replayed three times in fresh PTYs on the audited M1 release. [PTY screen observer](../tools/ci/whole-editor.py) · [Related completion tests](../tools/bench_completion_keys.py)

Qwen に渡したのは候補3件と操作規則。初回は2/6案が実行でき、検査結果を1回返すと6/6案を実行できた。修正版でも指定した確定3件・取消3件の配分は守られず、実際は4件・2件だった。候補ゼロから文字を消して戻る案や、空白を含む日本語ファイル名の確定を、画面と実際の引数で検証した。状態に応じて操作を選ぶ乱数版も6/6案が通ったため、この比較では不具合発見率の優劣は判断できない。

### Delegation check / 任せられる仕事の検証

The same local model answered each prompt in two fresh sessions. Both prompts in each task received identical actions, observations or pre-change Rust code. The brief version asked for a result. The guided version also specified coverage or decision criteria. The model saw neither the answer key nor the lookup patches or benchmark result. The twelve archived `opencode run --model llm-server/align-qwen36-35b --format json` sessions made zero tool calls. OpenCode reported 109,094 input and 2,943 output tokens across those twelve local-model calls.

| Task | Brief, runs 1 and 2 | Guided, runs 1 and 2 |
|---|---|---|
| Generate six shell command-lookup sequences per run | 6/6 legal in both runs. The first recovered the old lookup defect. The second exposed a restore-order difference in the current build. | 6/6 legal in the first run, including an old-defect witness. The second returned one overlength line, with no executable case. |
| Classify six records against a prewritten key | 3/6 and 3/6 correct in the final labels | 6/6 and 2/6 correct in the final labels |
| Identify the avoidable work for bulk `hash -p` | Both found the repeated directory check. The first proposed an early return and a single diagnostic for multiple names. | Both blamed `session.hashes.hit(name)` in the print branch, which this invocation never reaches. |

The classification records covered an illegal picker move, correct Unicode filename arguments, a reproducible arithmetic speedup, inconclusive startup timing, a bad batch quota and a confirmed lookup failure. All four replies added prose despite the six-label format. A separate performance prompt that included the real flag parser identified the binding branch but still gave no concrete plan to reuse the directory check. Both shell builds emit **two** diagnostics and return status 1 for `hash -p / a b`. Use the normal entry point to check every suggested change. [Source and handling of directory errors](../src/execute/hash.rs) · [Native performance control](benchmarks.md#qwen-hash-control)

Lookup sequences ran three times on each of Bash 5.3.20 and the native signed Tonari builds before and after the lookup audit. Each run started with a fresh directory, an empty command hash table, `PATH=.:bin` and executable files `./q` and `bin/q` printing LOCAL and BIN respectively. A model-proposed sequence ran `q`, moved `./q` aside, then ran `q` again. The old build returned 127 for the second command. Bash and the updated shell printed BIN. Two batches of six seeded random sequences (42 and 43) from the same action grammar had no differences.

A second model-proposed sequence restored the file before running `q` again. A shorter witness removes `./q` before the first invocation, runs `q`, restores `./q`, then runs `q` again. Bash printed BIN twice. Current Tonari printed BIN then LOCAL. Inserting `hash -r` before the last invocation made both print LOCAL. The observations establish a difference. The follow-up below confirms the existing Tonari guarantee for a reappearing executable in the earlier current directory. [Related lookup witnesses](compatibility.md#builtin-lookup-audit)

同じ問題を独立セッションで2回ずつ出した。操作列の生成では既知の障害を拾い、ファイル復元後に現行版と Bash で実行先が分かれる短い例も得られた。ログ分類は同じ指示で6/6から2/6へ揺れた。速度診断は `hash -p` が通らない表示分岐を選んだり、ディレクトリ指定時の診断数を変える案を出したりした。モデルには試したい操作やコストの仮説を出してもらい、合法性・件数・実際の引数・終了値・計測値は実行側で判定する。少数の課題での観測なので、一般的な成功率の推定には使えない。

In a separate PTY trial, the runner assigned the end keys for three acceptance slots and three cancellation slots. Qwen supplied only the preceding actions. Five of six proposals were executable and passed three replays each. The sixth tried a third Down in a three-item list. A seeded cancellation control filled that slot and passed three replays, giving the required mix with five model cases and one control. 確定と取消の配分を実行側で決めると、再依頼せずに指定の配分を満たせた。不正な1案を置き換えた乱数ケースは、モデルの成果とは別に数えた。

<a id="audit-pgo"></a>

## 2026-12-02 · Profile-guided optimization after the audit / 監査後の PGO の効果

The macOS arm64 and Linux x86-64 distributions already train on a shell workload and build at `opt-level=s`. On the M1 the training reduced time in an arithmetic loop and a function-call loop by about 30% in two interleaved comparisons, at a cost of 99,520 signed file bytes. Prompt timings with a user inputrc or an 8 MiB journal were close. This supports keeping PGO on the M1. In the translated Linux experiment, changing the source reduced the PGO file by 4,256 bytes even as its machine code grew by 594 bytes. Cross-built size alone does not establish Linux latency. [Build configuration](../tools/build-release.sh) · [Measurements and reproduction](benchmarks.md#audit-pgo)

macOS arm64 と Linux x86-64 の配布設定は既に PGO を使う。M1 ではサイズが約100 KB 増える一方、算術1万回と関数呼び出し4千回が2回の計測でいずれも約3割短縮した。Linux の前回の7,744バイト減は `opt-level=2`・PGO なしで測ったソース修正の効果。同じ修正を配布用の `s`・PGO ありで比較すると4,256バイト減だった。Linux の学習は M1 上で x86-64 のバイナリを変換実行しており、速度の判断には実機計測が必要になる。[条件・結果・再現コマンド](benchmarks.md#audit-pgo)

<a id="builtin-lookup-audit"></a>

## 2026-12-02 · Command lookup, builtin lists and startup / コマンド探索・組み込み一覧・起動環境の再監査

This pass starts with the reviewed working tree from the previous audit. On the M1 its signed executable was 2,064,992 bytes. Independent reviewers traced command lookup, the builtin registry and startup environment import before comparing against GNU Bash 5.3.20. The resulting production and test changes remain cumulative with the earlier v0.2.0 audit. The final signed macOS binary has SHA-256 `5cfbfc144b583a04986c47fee2cd091e9fa8b75b64bc96d46e37b1a83c7ed7b1`. [Measurements](benchmarks.md#builtin-lookup-audit) · [Compatibility cases](compatibility.md#builtin-lookup-audit)

- **Command lookup.** A cached command in the current directory can disappear while a later PATH entry still supplies it. A dotted spelling of the directory may be a symlink to the current directory. Compare directory device and inode when the old target is missing. The main shell, captured queries, and editor workers use the same cache decision. Only a lookup in the main shell increments its hit count. The file operations for an editor hint run on the worker. [Resolver](../src/execute/hash.rs) · [Regression cases](../tests/shell.py)
- **Listings.** The 61 builtin names can be stored in Bash's enumeration order. This eliminates repeated sorting in `enable`, a separate sorted copy in completion, and disagreement with `compgen -b`. Full listings buffer their output and report an error on a failed flush. Help text uses an index built at compile time. Exact names and ordinary prefixes need no pattern matching. [Registry](../src/execute/builtin.rs) · [Help and enable](../src/builtins/control.rs)
- **Startup.** Recognize the restricted Bash invocation name before loading startup files. Tonari rejects that unsupported mode. Normalize inherited IFS for both the interpreter and its children. With effective UID 0, replace an inherited trace prompt with the ordinary default while allowing a subsequent explicit assignment. Under `-p`, inherited option variables retain their export attribute and report the options actually enabled. Checks used literal markers with ordinary and root container users. [Startup code](../src/startup.rs) · [Tests](../tests/shell.py)
- **Locale data.** Linux musl reads localized calendar names from the bundled table. The 6,256 distinct strings occupy 43,790 UTF-8 bytes. Assigning IDs in blocks of eight equal-length strings reduces the offset and length tables from 18,768 to 13,722 bytes. Verification compared all 1,060 distinct lists, 8,302 string references and all 336 locales × 16 fields, including empty strings, absent entries, and codeset aliases. The numeric tables and the packed text itself were byte-identical. Darwin uses the system calendar formatter. [Generator](../crates/time-locales/build.rs) · [Reader](../crates/time-locales/src/lib.rs)

前回の修正版を基準に、コマンド探索、組み込みの一覧と補完、起動時に受け取る環境、ロケールデータの4経路を調べた。`PATH=.:bin` で記憶した手元の実行ファイルを移動した後も、次の候補を表示・実行できる。カレントディレクトリへのリンクでも成立し、コマンド置換の照会は親のヒット数を変えない。

組み込み61件の順序を定義元で揃え、一覧の出力をまとめた。`hash -p` は1回の呼び出しで指定された共通パスのディレクトリ判定を使い回す。起動時は IFS、PS4、SHELLOPTS、BASHOPTS について子から見える値も検証した。静的 musl 用の時刻文字列は長さが等しい8件で長さ情報を共有し、旧データと全件照合した。構文キーワード向けの help 文面はこの組み込み61件の対象外である。実行ファイル全体に現れる差と生成テーブル単体の削減量を別々に記録した。

<a id="gemini-020"></a>

## 2026-12-02 · Gemini audit of v0.2.0 / 外部監査47項目の照合

The report and the starting tree both identify `f4dac07`. Rebuilding the signed arm64 distribution on the M1 reproduced its 2,131,200 bytes. The tables keep the original numbering within each part of the report. Separate builds and workload timings determine which size proposals can be combined. [Measurements](benchmarks.md#gemini-020) · [Behavior witnesses and intentional differences](compatibility.md#gemini-020)

同じコミットの実装・呼び出し元・既存試験・配布ビルドを照合した。以下の B は障害、P は速度、S はサイズの各部にある原レポートの番号。「未計測」の行には今回の改善量を割り当てていない。

An interrupted speculative lookup can outlive the editor. Tonari now joins it before forking an interpreter or replacing the process environment. A blocked filesystem operation can delay this join. During script restart, session-owned environment settings and the native pattern locale must follow the new interpreter. Darwin's descriptor inventory remains usable after the soft FD limit is lowered. On Linux a missing descriptor inventory can still prevent in-process restart. Unequal effective credentials with `-p` are refused at startup.

The journal writer revalidates the locked inode against its path. Linux here-inputs can use a seekable, read-only memfd reader on a read-only root. The fc editor can reopen its private temporary file under a restrictive umask. Inputrc processing checks the opened file before reading its reported extent. In terminal reads, catchable termination and job suspension are handled at a boundary where the shell can restore the terminal. Cleanup on panic-abort remains an open limitation. These cases are exercised through the history, state and PTY tests referenced below.

| ID | 照合結果と判断 |
|---|---|
| B1 | 取消済みの探索スレッドがシェルの fork と重なる経路がある。4つの探索元で未終了のハンドルを保持し、通常の fork、ENOEXEC 用 fork、同一プロセス再起動の直前に終了を待つ。結果受信後もスレッド終了を確認する。リモート FS のシステムコール自体が戻らないと、その探索に続く fork は待つ。キーボードへの取消応答と fork 前の合流は `cancellation_yields_the_keyboard_and_joins_before_fork` で別々に検証する。デッドロックや破損が実機で発生したとの判定はしていない。 |
| B2 | 消去した実行イメージからの再起動で、親のトルコ語大文字化が子の英語設定に残る。継承スカラー・文字種・FUNCNEST の寿命をセッションに合わせ、パターンのスレッドロケールも再初期化する。Clock 自体は設定名で再選択する。子が `I` と `CET` を出すことを通常・パイプ・置換経路で検査する。 |
| B3 | 削除後のサブシェル末尾と明示的な exec の ENOEXEC にも再起動を適用する。実装上追加された fork だけを深さから除き、`exec -c` は空の環境を渡す。再入中の次の同一イメージ再入、動的ローダー設定の変更、編集中のプレビューには既存の制約がある。 |
| B4 | 想定された特権境界は成立しない。`startup::settle_credentials` は実 ID と実効 ID が異なる `-p` を拒否し、通常起動では環境を読む前に権限を落とす。等しい ID での `-p` と明示的な TMPDIR の組み合わせは Bash の fc とも一致した。 |
| B5 | `%z` の符号と数字が別々に全幅を消費していた。時差全体を一度だけ埋める。UTC、正負の時差、空白・ゼロ埋め、自然幅以下を通常の printf で検査する。 |
| B6 | 非対話 read の SIGINT・SIGTERM・SIGHUP と、停止・再開時の端末設定を修正。シグナルハンドラは通知し、通常の入力処理が端末を戻す。PTY で終了シグナル、ECHO/ICANON、入れ子のトラップ、編集再開を検査する。プロセスの強制終了や release の panic-abort による復元は未解決。レポートにエディタを panic させる入力はない。 |
| B7 | ジャーナル追記と通常履歴の書き換えで、flock 後のデバイス番号・inode の照合を共有する。古いハンドルで置き換え後の履歴へ書かないことを `appending_after_rotation_locks_the_published_history_file` で確認する。日常の `history -w` と Tonari 専用ジャーナルは通常別パスにある。 |
| B8 | Linux の大きい here-input は memfd から独立した読み取り専用 FD を渡し、使用できない環境では従来のファイル経路に戻る。書き込み可能な /tmp のない Linux で実行確認。永続 FD の PIPE_BUF 超を seek 可能にする動作は、複数の読み手で先読みした余りを戻すために維持した。 |
| B9 | Darwin では libSystem の `proc_pidinfo` で FD を列挙でき、空き FD を必要としない。Linux は /proc/self/fd と /dev/fd を試し、両方から完全な一覧を取得できなければ置換を中止する。引き下げた RLIMIT より大きい既存 FD がありうるため、ソフト上限での探索打ち切りは使えない。 |
| B10 | 一時ファイル作成を O_CLOEXEC 付き mkostemp に統一し、属性設定後のメタデータを返す。古いコードの2システムコール間で別スレッドが exec した実例は確認されていない。 |
| B11 | 繰り返す inode 置換への再試行を有限にした。ユーザーの HISTFILE シンボリックリンクには引き続き追従する。fc は使えない TMPDIR から /tmp に再試行し、厳しい umask の下でも所有者が編集できる。 |
| B12 | inputrc は非ブロッキングで開き、開いた FD の種類・サイズ・祖先の dev/ino を確認してから読む。空の /dev/null と通常ファイルへのリンクを使える。 |
| B13 | `bind -x` のコロン形式はコマンド内のバックスラッシュを保ち、空白区切りの `bind -X` 再入力は Readline エスケープを解釈する。登録、ダンプ、再登録を照合した。 |
| B14 | Rust の整数パースは従来から先頭の `+` を受理する。前後の空白を許す正の整数として対話 TMOUT を解釈する。2行3列の報告例では従来は幅79へのフォールバックが先に働いていた。実際の幅を使い、切り詰め記号しか収まらない場合はカーソル付近の本文を優先する。1セルしかない端末でも日本語・絵文字・タブ・制御文字を `?` で表示し、Enter で元のバイト列が渡ることを PTY で確認した。 |
| B15 | `mark-symlinked-directories` は専用の真偽設定で処理する。到達しない汎用設定名を削除した。 |

The process regression runs the same shebangless child after unlink through six public entry points, checking empty and space-containing arguments, the hash table, time zone, environment, status and subshell depth. History and descriptor tests inspect the object actually read or written. GNU Bash 5.3.20 and fish 4.8.0 supplied the script and editor controls on this Mac. [Process tests](../tests/review_whole_process.py) · [State and terminal tests](../tests/review_r3_state.py) · [Shell tests](../tests/shell.py)

To check the temporary-file case on a read-only root, set `exe` to the absolute path of the static Linux x86-64 executable. The command prints `100001`, including the terminating newline. 同じ読み取り専用コンテナで `exec {fd}<<<"$pad"` にも通し、最初の7バイトを組み込みの read、残りを別のプロセスが受け取ることを確認した。

```sh
docker run --platform linux/amd64 --rm --read-only -v "$exe:/tonari:ro" busybox:1.37 \
  /tonari -c 'TMPDIR=/missing; printf -v pad "%100000s" x; wc -c <<<"$pad"'
```

| ID | 速度・サイズ提案の処置 |
|---|---|
| P1, S6 | 通常の継承 LANG は Session の変更表には入らない。明示設定、unset、関数からの復帰、名前参照による値の変更は区別が必要。継承キャッシュの寿命は B2 で修正し、スカラー取得のインライン化抑止を単独計測した。 |
| P2, S2 | 通常の `%s` や単純な `-v` は元から Session を複製しない。取り捨て可能な `%n` を後でシェル状態を読む変換まで遅らせる。名前参照、整数添字、履歴設定、PATH の副作用を隔離する経路では専用状態が必要。過去に測った全件 fork 案も遅い。[先行試作](distribution-size.ja.md) |
| P3, S8 | 入力や締切がすでに到着している場合は探索スレッドを作らない。B1 の合流を追加した。起動中の探索の確認間隔は最大1 ms。常駐スレッドとコールバックの型消去による追加の節約は未計測。 |
| P4, S9 | 昇順入力を一括構築する BTreeMap に逐次 insert する案は遅く、棄却。配列の join は要素数から区切り文字の合計バイトだけを先に予約する。全要素長を先に走査する案も疎配列で遅くなった。 |
| P5, P10, S4 | ハッシュ表・無効な組み込み名・トレース関数・補完表などには異なる検索と一覧出力がある。BTree のリンク済み総量は各型の除去可能量を表さない。一括置換は未計測。 |
| P6 | 通常の wait_readable はスタック上の fd_set 1個を使い、高 FD のときだけ追加領域を取る。ppoll への変更には期限精度・原子的なマスク切替・不正 FD の診断を含む Linux 実測が必要。未計測。 |
| P7 | B8 で Linux の匿名ファイルを採用。macOS の名前付き FD の閾値は読み手間のオフセットを守る。Linux の経過時間に関する主張は未計測。 |
| P8, S13 | 別名の再帰防止集合を既存の foldhash へ。深い別名チェーンで高速化した。線形 Vec の試作は深い入力で遅くなった。 |
| P9 | 通常は `refresh_referenced_globignore` が参照未設定で即座に戻り、既定の `sync_ranges` は ASCII モードで戻る。名前参照の添字を通す変更は任意の変数から到達する。3つの設定名だけで判定する dirty フラグは採用しない。 |
| P11, S5 | 1、2バイトの既定キーは表引き。長い既定列の線形照合と、設定・アクション・シグナル表の圧縮は別の試作を要する。編集モード、既定キーの前方一致、ユーザー定義キーを含む速度は未計測。 |
| P12, S17 | itoa は既に利用している。所有する String を返す箇所には出力領域が必要で、変換器の差替えだけでは確保が消えない。個別候補の機械語・速度は未計測。 |
| P13 | compgen -e の候補を可視の export 属性付きシェル変数から作る。export した配列、外側スコープの変数、export -n、関数の環境エンコード名を照合し、通常の Tab から Enter の引数も確認。初回版から二重の探索・ソートを省いた。 |
| P14 | `Highlight::prepare` は同じテキストで即座に戻り、文字列と範囲のバッファも再利用する。探索結果が変わったときに保持するコマンドとパスは呼出しより長く生きる。毎回の無条件コピーという診断は該当しない。 |
| S1 | 3か所のインライン禁止を個別に測定し、`eval_builtin` のみ採用。3か所すべての試作では頻出の組み込み呼び出しが遅くなった。 |
| S3 | sort の総シンボル量から削減量は推算できない。macOS のロケール順、Linux のバイト順、補完の nosort は別契約。S9 の実測ではソートコード削減が実行時間を悪化させた。一般化は未採用。 |
| S7 | POSIX 照合要素名をコンパイル時に索引化し、辞書で解決できた項目の libc 用文字列確保を省いた。候補の完全一致を確認し、未知名には従来のネイティブ経路を使う。 |
| S10 | 数値ロケールの `KINDS` は既に u8 索引。区切り文字・グルーピングの参照は `PROFILES` にある。表現の変更には別名と C へのフォールバックの照合が必要で、サイズ差は未計測。 |
| S11 | パーサーの動的スコープは入れ子や早期復帰で元の設定を戻す。共通化で遅くなった先行試作があり、今回の RAII 版は未計測。[先行試作](distribution-size.ja.md) |
| S12 | help は初回に項目を索引化し、その後は繰り返し利用する。毎回の再解析・辞書展開の速度と実際の配布サイズは未計測。 |
| S14 | 同じ変数表の get/remove で借用キーを str に統一した。固定 PGO の大きい差には他の関数のインライン化も含まれ、再訓練した単独試作の機械語差は816バイト。 |
| S15, S16 | 大きな関数や Traps::list の具体化は調査候補。既にある cold 分離と実際の呼び出し型から除去量を特定する必要があり、今回の採用・実測なし。 |
| S18 | 配置境界と PGO 再訓練により、単独試作のファイル差は足し算できない。採用案だけのビルドと、障害修正をすべて含むビルドを別々に測る。 |

The release keeps bulk construction of sparse arrays, accelerates array joins and alias recursion checks, and shares the builtin dispatcher. Symbolic bracket lookup defers native string allocation. Export completion now queries shell variables, including exported arrays. Lazy count assignment preserves isolation for conversions that consult shell state. The original report's high-end size projections remain unverified. The benchmark record gives the measured complete executables.

Outside the 47 items, the `times` builtin on this Mac prints a decimal point with `LC_ALL= LC_NUMERIC=de_DE.UTF-8 LANG=C` in both v0.2.0 and the reviewed build. GNU Bash 5.3.20 prints a comma. The [subsequent same-day audit](compatibility.md#builtin-lookup-audit) fixed this difference. 元の47項目とは別に、ドイツ語の数値ロケールで `times` の小数点が Bash と異なる既存差を確認した。

## 2026-12-01 · Synchronizing a PTY after a bound command / キー割り当てコマンド後の端末試験

A `bind -x` callback can print its result before Tonari restores the editing prompt. Sending Ctrl-C at that point allowed the token-recall test to mistake the callback's prompt for the next one. In a Linux amd64 container on an Apple M1, the original test failed 21 of 25 runs on both the previous and release-candidate binaries. Wait for the prompt after the callback output, then cancel and wait for the fresh prompt before typing the next case. Repeat with `python3 tests/shell.py target/release/tonari -k token_recall_inside_unfinished_substitutions`.

`bind -x` の出力を読んだ時点では、Tonari がまだ編集用プロンプトに戻っていないことがある。そこで Ctrl-C を送ると、履歴の単語呼び出し試験がコールバックから戻る際のプロンプトを次の入力待ちと取り違えた。Apple M1 上の Linux amd64 コンテナでは、変更前とリリース候補の両方で25回中21回失敗した。試験では結果とプロンプトを順に確認してから Ctrl-C を送り、新しいプロンプトを待って次のキー列を送る。

## 2026-12-01 · Multiline arrows, clipboard state and startup / 複数行の上下移動・コピー・起動

Vertical arrows preserve a display column between logical lines of the same draft. A printable ASCII prefix needs only a byte count. Check its neighbor before using the same shortcut in the destination row, since a combining character can extend the preceding ASCII grapheme. The fallback still handles controls, Japanese and emoji. A PTY test inserts a visible marker after each motion, then submits and verifies the entire argument. [Timings and controls](benchmarks.md#draft-review)

複数行の上下移動では、前の行と同じ表示列を探す。印字可能な ASCII だけの区間はバイト数で列を求められる。移動先では直後に結合文字が続く場合も調べ、必要に応じて書記素の幅を計算する。長い行は実際に上下移動したあとに文字を挿入し、実行時の引数で位置を確認した。

A bracketed paste sets the mark at the start of the inserted text after the closing delimiter arrives. A yank sets the same mark. Emacs consecutive region copies accumulate, vi kills replace the current entry, and Meta-Y selects the kill-ring entry that the next Ctrl-Y will use, including at the next prompt. Verify with a paste after `save `, Meta-W bound to `copy-region-as-kill`, a space and Ctrl-Y. The command must receive the pasted argument twice. Counted vi put and undo have a separate GNU Readline witness. [PTY regressions](../tests/shell.py)

貼り付けや Ctrl-Y の直後にコピーすると、直前に挿入した部分が対象になる。Meta-Y で選んだ内容は次のプロンプトの Ctrl-Y でも使える。Emacs モードでは連続コピーを連結し、vi モードでは連続した切り取りで同じ項目を更新する。vi の回数付き貼り付けは、1バイトの文字と単語の両方で取り消しも確認した。

An inputrc trial skipped canonical path lookup for root files without includes. A second 51-sample series reversed the difference for XDG startup. Keep the existing reader and the bounded private-history prefetch. The latter also serves immediate Ctrl-R. [Startup comparison](benchmarks.md#draft-review)

包含のない inputrc でパスの正規化を省く案を2回測った。XDG rc を読む場合は改善が再現せず、採用を見送った。履歴の先読みは起動直後の Ctrl-R にも効くため維持した。

## 2026-12-01 · Typing, completion lists and history after the fish-inspired changes / 打鍵・補完一覧・履歴の再点検

PRs #67–#70 introduced type marks, correction hints, completion ranking and filtering, an editable first Tab page, token recall, inline completions and syntax colors. The previous key-to-paint audit observed a 1.1 ms Linux tail with color on and off. A native interleaved comparison against 4057ac9 isolated the speculative lookup worker. A lookup can deliver its answer while its thread is still exiting. Waiting for thread exit on the next key incurred a millisecond sleep. Release the slot upon delivery and poll keyboard readiness while an abandoned lookup finishes. In a separate workload with a 100 ms blocked stat, a subsequent key still appeared in around 1.3 ms on the M1. [Native timings and commands](benchmarks.md#interactive-review)

PR #67〜#70 の変更を遡った。Linux で連続打鍵に約 1.1 ms かかる現象は、補完用の探索が結果を返した直後にもスレッドの終了を待っていた経路で再現した。結果受領時に次の探索へ進めるようにし、中断した探索の終了待ちではキー到着を監視する。Mac ではファイルの属性取得を 100 ms 遅らせても、途中で打った文字は約 1.3 ms で表示された。[実機の測定結果と再現コマンド](benchmarks.md#interactive-review)

The first page of an ordered word list can stop once eight distinct display rows, a ninth choice and the final common prefix are known. A callback returning filenames can defer directory marks until a choice becomes visible or a slash-sensitive filter needs its spelling. Mixed action/callback results can have different ranking semantics. Settle those spellings before filtering. The picker folds each Unicode candidate once per query. Verify repeated filtering, erasing the query, explicitly ordered duplicates, marked and literal slashes, directory mutations and the argv after Enter. For a repeated plain-file ghost, reopen and stamp the directory, reuse a still-winning name, and check the current target kind of a symlink.

宣言順を指定した単語補完では、最初の8件と9件目の存在、共通部分が決まれば最初の Tab の走査を終えられる。ファイル名を返す補完関数では、画面に出る行や末尾のスラッシュが検索に関わる行で種別を確認する。複数の生成方法を混ぜた候補では、種別によってスラッシュの順位付けが違う。日本語の絞り込みは候補ごとに大小文字を一度変換する。同一ディレクトリでのファイル候補再表示はディレクトリの更新を確認し、シンボリックリンクの宛先は再検査する。

Repeated reverse search can resume from a previously matched record in an unchanged complete journal window. Direction changes must retain a selected occurrence even outside HISTSIZE. Alt-Up keeps the token spans of the current history row and copies a new distinct word when requested. History path checks must follow the current directory after completion callbacks and apply to leading whitespace. A quoted option still has its original argv semantics. For highlighting, retain balanced group ends across overlapping case subjects and align style changes at grapheme boundaries. The PTY tests exercise accepted arguments and cancellation as well as what was painted. [Regression suite](../tests/shell.py)

Ctrl-R は同じ履歴を再検索するときに直前の一致位置から再開できる。検索方向の反転では HISTSIZE の外側にある選択行も維持する。Alt-↑ は履歴行のトークン境界を保持し、次に選ぶ単語だけをコピーする。履歴候補のファイル検証には、Tab の補完関数が変更した作業ディレクトリ、コマンド先頭の空白、引用したオプションも影響する。構文色では入れ子の case の対象語が重なる範囲の走査結果を再利用し、色が変わる位置で書記素境界を確認する。[端末での回帰テスト](../tests/shell.py)

## 2026-12-01 · Timing a key, its color and the next idle result / 打鍵・色・候補の計測

On the Apple M1, an ordinary quoted letter and its expected color had the same median and p95 arrival time. The last letter of a command can appear before its validated command color. For a same-machine comparison prepare the draft by ordinary typing. Bash 5.3 Readline leaves a bracketed paste selected and the next key can repaint thousands of selection bytes. Reproduce with `python3 tools/bench_key_paint.py target/release/tonari --bash /path/to/bash --fish /path/to/fish --runs 51`. Each trial checks the submitted argv. [Samples, workloads and terminal limits](benchmarks.md#key-to-paint)

M1 では、引用符内の1文字が届くまでと正しい色が届くまでの中央値・p95 が一致した。一方、有効なコマンド名の最後の文字は先に見え、名前を確認したあとで色が変わる。貼り付けた直後は Bash が選択範囲を描き直すため、各シェルの通常の打鍵を比較するときは、準備する文字列も通常入力で送る。

The measured paths have different costs. `Keys::append_burst` groups queued characters. `Highlight::can_append` and `Screen::append` can draw an ASCII suffix directly. A non-ASCII edit in a colored draft can go through `Highlight::prepare`, which scans syntax and aligns the ranges to grapheme boundaries up to 8 KiB. In `editor::line`, history suggestions, inline completion and `Highlight::verify` have separate opportunities to repaint. Slow path validation uses a worker that yields to input. `Directory::first_page` scans matching filenames with bounded storage for the initial screen. The full picker retains choices and narrows the previous match set. Journal-backed search can read a bounded window, while the first Up navigation calls `Session::load_initial_history`. Verify both prompt and post-key timing with the 100k-entry workload in the benchmark record.

通常の ASCII 末尾入力は変更部分だけを描ける。色付きの長い日本語の行では、構文と書記素境界の再走査が測定に入る。候補2万件の最初の Tab は表示する名前を選ぶためにディレクトリを走査する。履歴10万件の試験では、Ctrl-R と最初の ↑ が別の読み込み経路を通る。打鍵、履歴の薄い候補、検索結果、カーソル移動を個別に測ると、このコストの違いを確認できる。


On Ubuntu x86-64, back-to-back quoted keystrokes had a roughly 1.1 ms p95 in both color modes; the isolated key p95 stayed below 0.1 ms. Preserve a separate consecutive-key witness, and compare both modes on the same binary before attributing a delay to highlighting. The worker checks input between timed waits; these samples alone do not establish which wait accounts for the tail.

Linux 実機では引用符内の連打の p95 が、構文色の有効・無効の両方で約1.1 ms だった。単発キーの p95 は0.1 ms 未満で、Mac の連打とも異なる。色を無効にしても残る遅延として記録し、原因の特定は別途必要となる。

An independent check on `6a2b9fa` also found an existing history-hint validity issue. In a private directory with a local file `zzwitness-file` and an empty subdirectory `elsewhere`, define `cb() { cd "$HOME/elsewhere"; COMPREPLY=(); }`, register `complete -F cb cat` and seed `history -s 'cat zzwitness-file'`. Type `cat zz`, wait for the dim suffix, press Tab, then Right. The hint from the previous directory can still be accepted. This is an open correctness issue in the history-validation cache after a programmable completion changes directory.

別件として、補完関数がディレクトリを移動した直後、移動前に確認したファイル名が履歴の薄い候補に残り、→ で確定できる場合を再現した。補完関数から戻った際の候補の再確認は未対応。

## 2026-11-30 · Syntax feedback and editable newlines / 入力行の色と改行

An SGR boundary inside a Unicode grapheme can change its displayed width. Keep the draft as literal UTF-8, align style ranges to grapheme boundaries, and draw the ghost separately. A shell callback can change cwd, functions or the interpretation of a comment while the draft stays byte-for-byte identical. Updating the syntax cache at that boundary lets a missing command become valid after a `bind -x` function definition. Bash's heredoc delimiter and body logic can skip a closed document without treating its contents as commands. Ordinary `read -e` consumes only the first delimited input, so Alt-Enter belongs in the command editor. Verify with `python3 tests/shell.py target/release/tonari -k test_syntax_ -k alt_enter` and `cargo test incremental_typing_and_rubout_match_a_fresh_paint`. [Native measurements](benchmarks.md#syntax-editing)

結合文字や絵文字の途中に色の制御列を置くと、端末が数える桁幅まで変わり得る。入力は元の UTF-8 のまま保持し、表示時だけ書記素の境界に色を付ける。履歴候補の薄い表示は独立して描画する。`bind -x` やトラップが関数・ディレクトリ・オプションを変えた場合は、同じ入力行でも色を調べ直す。ヒアドキュメントはシェル側の終端判定を使い、本文の後から再び構文を表示する。Alt-Enter はコマンドの編集中に改行を1回の操作として取り消せる。

On Ubuntu 24.04 the terminal stream for `demo a\:b` contains style changes around the escaped colon. When checking visible words, the PTY probe strips SGR and retains cursor motion. It separately checks the completion callback's arguments and the submitted command. Verify with `python3 tests/compat/source_review.py /path/to/bash target/release/tonari --runs 0 --case programmable-boundaries`.

Ubuntu 24.04 では `demo a\:b` のエスケープ部分に色の制御列が入る。端末試験は表示文字を照合するときだけ色指定を除き、カーソル移動は保持する。補完関数と実行したコマンドに渡った引数は別に比較する。

## 2026-11-30 · Package installation and editable completions / パッケージ配布と補完の確定

The Homebrew tarball and Debian packages stage the same layout as the user install: one executable at `libexec/tonari/bash` and a `bin/tonari` symlink. The Debian amd64 build uses generic x86-64 for machines without AVX2. The package CI compares the installed executable to its build input, runs shell arithmetic and exercises an older x86 CPU model. A Debian 13 arm64 fixture installed 0.1.0 and upgraded to 0.1.1 from a signed multi-version archive. Pages deploys the signed index for the latest publication using the artifact from its producing run attempt. [Release workflow](../.github/workflows/packages.yml) · [Maintainer instructions](publishing.md)

Homebrew と apt はソースから導入した場合と同じ配置で実行ファイルを1個だけ入れる。amd64 の Debian パッケージでは AVX2 を要求しない。署名済み apt リポジトリからの更新は Debian 13 arm64 のテスト用2版で確認した。CI ではインストール後のバイト列と動作を確かめ、公開済みの版を使って tap と apt の索引を作る。

The first Tab page stays visible during background jobs. Right respects the shell's argument boundaries, including a literal ideographic space in a filename; for a programmable completion that requests shell syntax via `-o noquote`, explicit Tab handles that syntax. Verify with `python3 tests/shell.py target/release/tonari -k first_tab_page_is_visible -k inline_noquote -k lookup_completes_each -k unicode_spaces`. [Symlink and quoted-input measurements](benchmarks.md#first-release-completion)

バックグラウンドジョブの通知待ちでも最初の Tab 候補を表示する。全角スペースを含むファイル名は1引数のまま扱う。`complete -o noquote` がシェル構文を挿入する場合は明示的な Tab で確定する。`command -v` と `command -V` では2個目以降の名前もコマンドとして補完する。

## 2026-11-30 · Selecting visible completions and recalling arguments / 表示済みの候補と履歴の引数

A Bash callback can return different candidates for the first Tab and the second. Down selects the first visible candidate from the existing result. If the native generator kept only the first page, additional names must retain the displayed variable prefix and the visible rows must keep their positions. On a macOS arm64 PTY, creating `d/file00` after the first Tab still let Enter select the previously visible `$LONG_DIRECTORY/file01`. Token recall uses the whole word at the cursor inside the current substitution and retains its shell spelling. Right accepts ordinary static and filename suggestions with their separator. For a variable suggestion the editor checks the directory value on acceptance; displaying the name alone requires no value lookup. Verify with `python3 tests/shell.py target/release/tonari -k test_down_ -k history_token_search -k token_recall_inside -k accepted_completion_uses -k inline_variable_and_registered`. [Native PTY measurements](benchmarks.md#completion-navigation)

同じ補完関数でも1回目と2回目の Tab で返す候補は変わりうる。最初の一覧で ↓ を押すと、実際に表示した候補が選ばれる。`$LONG_DIRECTORY/fi` を補ってから別のプロセスが先頭に並ぶファイルを作っても、表示した行と変数の綴りを保つ。Alt-↑ で引用符付きの引数を呼び戻し、Alt-↓ で元の語とカーソル位置に戻る操作を端末で確認した。→ で通常のファイルや単語を採用した後の引数境界は Tab と照合した。ディレクトリを指す変数の判定は採用時に行う。[fish との比較](compatibility/fish-interactive.ja.md) · [操作ガイド](guide.ja.md#editing)

Independent review verified the corrected path-page expansion, variable and fallback separators, and nested token selection. The final token check at `9b68247` places the caret inside an ANSI-C quoted word containing an escaped apostrophe and restores its complete spelling, including when an unfinished substitution follows it. The regression is part of `test_token_recall_inside_unfinished_substitutions`.

独立レビューの最終確認は `9b68247`。ANSI-C 引用の `$'a\'b tail'` の途中にカーソルを置いて履歴から呼び戻す場合も、語の右半分や後続の引数を二重に挿入しないことを確認した。

## 2026-11-30 · History and completion in fish and Tonari

Compare the key after the first Tab and the argument delivered after Enter. In clean macOS arm64 terminals, fish 4.9.3, fish 4.8.0 and Tonari `274d5c4` all inserted `sta` and displayed `stash` and `status` after `pick s<Tab>`. Typing `t` then Enter passed `stat` in all three. Down instead selected `stash` in fish and gave the key back to ordinary history navigation in Tonari. A second difference involved the separator after accepting an inline static word. After `pick statu`, Right, `X`, Enter passed two arguments in fish and one in Tonari. The comparison includes a shared fixture and separate checks for Ctrl-R, token recall, and reopened history. [Reference behavior and reproduction steps](compatibility/fish-interactive.ja.md)

履歴は「どんな文字列が一致するか」と「Enter で編集に戻るか、実行するか」を別々に確認した。履歴に `pick deployment-id-2048` がある場合、fish は `2048` と打って ↑ で呼び戻せる。Tonari は Ctrl-R で探せ、1語の逆検索で Enter を押すと実行する。リスト内の `cat` で完全一致を先に選ぶ挙動と、`blue red` で逆順の断片も見つける履歴検索は Tonari 側の特徴。再起動直後の Alt-. が保存済みの最後の引数を見つけないケースは、↑↓ を先に押す対照試験と Bash 5.3.20 でも切り分けた。[操作別の比較と検証条件](compatibility/fish-interactive.ja.md)

## 2026-11-30 · Keep typing after the first Tab / 最初の Tab のあとも入力行を編集する

With a Bash completion function returning `stash` and `status`, the first Tab after `pick s` produces `pick sta` and shows both names. Typing `t` and pressing Enter passes `stat`. Two consecutive Tabs send `COMP_TYPE=9` then `63` to the function. Searching the second page and accepting an item returns it to the draft. GNU Bash 5.3.20 also preserves the original quoted word when the function returns alternatives with no common prefix. Tonari now preserves it on both the idle and queued Tab paths. Verify with `python3 tests/shell.py target/release/tonari -k first_tab -k disjoint_callback -k picker_filters_selects`. [Native PTY timings](benchmarks.md#first-tab-page)

以前は共通部分が伸びないと、最初の Tab が効いたか見分けにくかった。通常の入力はコマンド行が受け取り、2回目の Tab から絞り込みが受け取る。絞り込みが0件のときは Enter で戻り方を表示する。4行×17列の端末、カーソルの後ろに引数がある行、`complete -o filenames` がディレクトリ名と存在しない `ghost/` を同時に返す場合を端末で確認した。入力行の末尾の `/` は完全一致で選ぶ行に影響するため、最初の一覧でも絞り込み一覧と同じ綴りを使う。

A separate check against the preceding revision found that a macro such as `bind '"\C-g": "\C-ix"'` can leave a callback's external terminal reader with `VMIN=0`. An external `read(0, 1)` can then observe EOF before a physical key arrives. Direct Tab and Bash 5.3.20 wait for that key. 独立した既存の差として、マクロ経由の Tab では、補完関数内の外部プログラムが次のキーを待つ前に EOF を受け取る場合がある。通常の Tab とマクロに割り当てた Tab で、次に押したキーが補完関数と入力行のどちらへ届くかを比較できる。

## 2026-11-30 · Typing a completion versus searching its list / 入力行の補完と一覧の検索

On macOS arm64 with fresh histories and default key bindings, fish 4.8.0 and Tonari `ad767a6` accepted a single exact search result with Enter and executed it only on the next Enter. The difference appeared with several matches. In fish, typing `pick cat` and pressing Tab produced `cat` and `catalog`. Opening the list at `pick ` and then searching for `cat` kept the initial order of matching rows, so Enter selected `acat`. Tonari's filter moved the exact `cat` ahead of `catalog` and the suffix matches. A comparison of the two shells needs to record where the query was typed. [fish completion ranking](https://github.com/fish-shell/fish-shell/blob/4.8.0/src/complete.rs#L518-L545) · [fish list filtering](https://github.com/fish-shell/fish-shell/blob/4.8.0/src/pager.rs#L1035-L1043) · [Tonari picker](../src/editor/picker.rs)

To reproduce, register the same words with `complete -f -c pick -a 'acat cat catalog item2 item10 tomcat'` in fish and `complete -W 'acat cat catalog item2 item10 tomcat' pick` in Tonari. After `pick `, press Tab and Ctrl-S in fish or Tab twice in Tonari. Try `cat`, `ctg`, `item2` and `absent` in fresh lists. For the execution witness, use a `pick` function that writes its arguments to a file and inspect the file after each Enter. The Tonari regression is `python3 tests/shell.py target/release/tonari -k picker_filters_selects_and_preserves_the_draft -k picker_exact_prefix_and_substring_order`.

同じ候補でも、fish は Tab を押す前の入力に対して一致度の高い候補を残し、開いた一覧の検索では元の順番を保つ。Tonari は一覧で検索するたびに、通常の候補を完全一致・前方一致・末尾一致・その他の部分一致の順に並べる。fish では一覧を表示した直後も文字入力でコマンド行を書き足せる。Tonari は一覧を開くとすぐに検索できる。検索を `item2` に絞ると両方とも最初の Enter で入力行に戻り、2回目で `item2` が引数として渡った。0件の `absent` で Enter を押すと、fish は検索語を入力行に取り込み、Tonari は一覧を開いたまま次の編集を待った。 [fish の Enter 処理](https://github.com/fish-shell/fish-shell/blob/4.8.0/src/reader/reader.rs#L4473-L4504)

## 2026-11-30 · Idle completion and everyday history / 入力中の補完と普段の履歴操作

Compare the whole edit on real terminals. With fresh, separate HOME directories on macOS arm64, fish 4.8.0 showed `ojects/` after `cd Pr` and switched to `ctures/` after Backspace and `i`. Tonari at `c71be44` only offered a history match or a post-failure correction. The redirect case previously recorded below is also fixed for both `cd > sing` and `cd >sing`. A separate comparison found that Right and Ctrl-R could recall an earlier session's command while Up on a fresh prompt could not. Navigation now imports the session's startup snapshot on demand. Prefix recall retains the draft and the original caret. A literal path check for a simple file-consuming command distinguishes an obsolete `cat file` from a perfectly good `echo file`.

Typing must leave shell state alone. Idle file and executable probes use owned inputs and yield when a key arrives. Static words and variable names can be read without invoking Bash callbacks or expanding variable values. Only an ordinary append along an already visible completion can reuse its remaining suffix. Test with a quoted path, a changed prefix, a notification and a signal between the bytes of Right. Independent PTY replays at `640ebf0` covered valid older history after deletion, startup recall plus undo, explicitly bound prefix Up followed by Alt-., and filename fallback after a programmable word break. Reproduce with `python3 tests/shell.py target/release/tonari -k inline_completion -k navigation`. [Everyday interaction cases](compatibility.md#interactive-completion) · [Native PTY measurements](benchmarks.md#inline-completion)

macOS arm64 の空の履歴で試すと、fish は Tab を押す前に `cd Pr` と `cd Pi` の両方で実在する移動先を表示した。Tonari は履歴だけではその操作を助けられなかった。下段に記録した `cd > sing` と `cd >sing` も、どちらも通常ファイルを補完するようになった。一方、新しい端末で ↑ だけが過去のコマンドを呼び出せない問題は、履歴を読み込むタイミングにあった。入力位置ごとの候補、実際に渡る引数、元の行とカーソルへの復帰を端末で検証する。例として、`cd` のリダイレクト先には通常ファイルも入り、入力中の変数名を調べるために `RANDOM` の値を消費してはいけない。補完関数の実行は Tab に任せる。

## 2026-11-30 · Choosing from the Tab list / Tab 一覧からの選択

On macOS, opening the command list and filtering with `cat` selected `AssetCacheLocatorUtil` on revision `d2e8270`. Enter inserted that name. The old search took the first eight substring matches in generator order, so an exact match could be on another page. Rank all eligible names before committing a selection. Keep ties stable so learned argument frequency and native path ordering remain useful. Check command position, `cd `, explicit paths, and programmable words separately. Directory metadata and shell quoting belong to the candidate's source. The visible insertion preview and Enter both use the same quoting function. Verify with `python3 tests/shell.py target/release/tonari -k picker`. [Native PTY measurements](benchmarks.md#picker-order)

macOS の修正前の実機では、空の行から Tab を2回押して `cat` と絞ると、Enter で実際に `AssetCacheLocatorUtil` が入力された。先頭ページの外にも完全一致があるため、表示件数で優先順位を打ち切れない。ファイルは同じ親ディレクトリを持つ場合が多く、末尾の名前で探す操作と横幅の狭い端末での表示を合わせて検証する。履歴由来の引数は同順位で利用頻度順を保つ。明示的な `-o nosort` は候補を絞った後も尊重する。

Two observations concern how the shell generates the candidate set before the picker opens. With a file `single-file`, `cd > sing<Tab>` still misses the file while `cd >sing<Tab>` finds it. GNU Bash 5.3.20 completes both spellings. A programmable `complete -o filenames -F` callback also checks each returned pathname for a directory mark before the first page opens. Both behaviors predate the picker change.

一覧を開く前の候補生成には別の課題がある。`single-file` がある場所で `cd > sing<Tab>` とすると通常ファイルが候補から漏れる。空白のない `cd >sing<Tab>` では候補になり、GNU Bash 5.3.20 はどちらでも補完する。また、`complete -o filenames -F` のコールバックは最初のページを表示する前に、返された各パスがディレクトリか調べる。

## 2026-11-30 · Interactive configuration / 対話用設定

Resolve the Tonari rc path after the ordinary login profile or Bash rc finishes. A profile can choose an XDG directory with a shell assignment. An explicit shell exit or interrupted foreground read in the earlier file must propagate before another file runs. Keeping the automatic load in the interactive startup path lets an `env bash` child inherit the parent's exported PATH without sourcing the rc again. Verify with `python3 tests/shell.py target/release/tonari -k interactive_tonari_rc`. [Prompt timings](benchmarks.md#tonari-interactive-rc)

ログインプロファイルや Bash の rc がシェル変数として設定した XDG の保存先も反映する。先に実行したファイルの終了や入力の中断を伝播させる。対話時だけ読み込むことで、`env bash` の子は親の PATH を引き継ぎ、設定ファイルのコマンドを繰り返さずに済む。

## 2026-11-30 · Completion display and command lookup failures / 補完一覧とコマンド名の訂正

A status of 127 alone cannot identify a typo. The foreground lookup records a definitive miss for the submitted literal command. A user handler owns that failure, including when it returns 127. The editor offers a one-shot correction after the next prompt is visible. A blocked stat on one swapped name must not make the user wait for a different command they have already started typing. A PTY fixture delays one such stat by 100 ms. The correction worker owns only candidate paths and its result expires. No filesystem scan or persistent index is needed. [Native PTY measurements and Pay Respects witness](benchmarks.md#completion-display-correction)

終了値 127 だけでは、コマンド名が存在しない場合と起動したプログラムが 127 を返した場合を区別できない。入力した単純コマンドの探索失敗だけを次のエディターに伝える。コマンド未検出ハンドラーを定義した場合は、その戻り値が 127 でも処理を引き継ぐ。プロンプト描画後の候補探索は、無関係な名前を列挙せず、隣接文字を入れ替えた名前だけを確認する。一つのファイル照会を 100 ms 遅らせ、利用者が続けて打った文字を表示できることを疑似端末で検証する。

The completion generator knows whether a spelling is an argument, a directory or a command name. A branch named like a local executable remains an opaque word. Both the picker and the static list apply marks and color only while painting. The picker checks executable permissions for each visible row at most once per list and keeps selection indices on the original strings. Test with an executable and an identically named `complete -W` word, with directory insertion marks disabled, and with a mid-line selection. [Regression tests](../tests/shell.py)

ファイル名・ディレクトリ・コマンド名・任意の引数の違いは候補を作った側で判別する。同名の実行ファイルがあってもブランチ名に `*` は付けない。絞り込み・選択・挿入には元の文字列を使い、印と色は表示時にだけ付ける。選択一覧では表示された行の実行権限を一度だけ確認する。

## Sharing alias and word expansion / エイリアスと単語展開のコード共有

A native arm64 link map and the disassembly of `Reader::compound` showed the alias token replacement loop at several parser positions. Keeping the empty-alias check at each entry and sharing the loop preserves the cheap miss. Sharing the word renderer and its copy-on-write clone reduced machine code, but cost 4–5% in two Linux expansion workloads. Keep the faster scalar renderer. When examining a self-prefixed assignment, check the shared parsed word before requesting a writable copy. For quoted array-star expansion, join stored values before the next operand can change IFS. Evaluate the separator only after finding the stored values, since even reading a separator can advance a nameref to RANDOM. For completions, Bash uses different orders for generating candidates and for printing `complete -p`. Check both orders, including repeated flags. [Native measurements](benchmarks.md#shared-expansion-and-input)

arm64 のリンクマップと `Reader::compound` の逆アセンブルで、同じエイリアス展開ループが複数箇所に生成されていた。各入口にはエイリアスが空のときの判定を残し、展開本体を共有した。単語の連結ループと複製処理を共有した試作は、Linux の展開2項目で4〜5%遅くなり、速かった実装を残した。代入では、共有中の単語を読み取り専用で調べ、実際に書き換える場合に複製する。引用済みの配列の `[*]` は、その位置の IFS で値を直接連結する。IFS が RANDOM への名前参照であれば、参照するだけで乱数列が進む。保存済みの配列かを判定してから区切り文字を読み、通常経路に戻るときの二重読みを防ぐ。補完アクションには候補を生成する順序と `complete -p` の表示順序がある。重複指定を含む入力で両方を検証する。

In overwrite mode a terminal can deliver one grapheme as several Unicode scalars in one write. Overwriting `A` in `ABCD` with 👩‍💻 or decomposed が must retain `BCD`. An early frame after the first scalar can hide a second replacement or make a completed IME commit take longer. Check the final buffer and caret as well as the first visible frame. [PTY regression](../tests/shell.py)

上書きモードでは、端末から一度に届いた複数の Unicode スカラー値が一つの書記素を表すことがある。`ABCD` の先頭に 👩‍💻 や分解形の「が」を入力しても、後ろの `BCD` は残る。最初の文字を早く表示できても、確定文字列の表示が遅れたり、後続の文字を余計に上書きしたりする場合がある。画面の最初の変化に加え、確定後のバッファとカーソルも検証する。

## Post-64 source audit / PR #64 後の全ソース監査

The ledger identifies each tracked path at `3bc070c`, the source or data that was examined, and the limits of the evidence. For the editor fixes, a PTY test submits the next command and checks its actual output. For job display, each PID now obtains its command label from the parsed stage, preserving a quoted pipe and an escaped final ampersand. For prefix arithmetic, subsequent RHS operands and shell functions see the same indexed value. Check its absence in an actual child environment, then check the caller's value and attributes after success or an expansion error. [File ledger](source-audit-64.tsv) · [Regression tests](../tests/shell.py)

台帳には基準コミットの追跡パスごとに、調べた実装・データと検証範囲を記した。編集の試験ではキー入力後に次のコマンドを実行して値を確認する。ジョブ表示では引用符内のパイプと末尾のアンパサンドを保存する。一時配列は後続の右辺・関数・外部プロセスでの見え方を確かめ、成功時と失敗時の親変数も検証する。


A compound array operand of an enabled declaration builtin is expanded and installed at its position among the arguments. A later argument can read the result before command-prefix RHS evaluation begins. For `a=1; declare -n r=a; a=5 declare -a b=($((r++)))`, the operand captures 1 and increments the caller to 2. For an external substitution with a new PATH, start with an empty command hash and then restore the caller's lookup state. A FIFO-controlled child keeps `jobs -l` observations independent of runner speed. [Regression cases](../tests/shell.py)

宣言組み込みの複合配列引数は、引数列のその位置で展開して設定する。後続の引数から配列を読み取れ、接頭代入の右辺はその後に評価する。別の PATH でコマンド置換を実行するときは外側の検索キャッシュを持ち込まず、戻った後の検索も検証する。ジョブ表示の試験では FIFO を使い、子の終了タイミングで結果が変わるのを防ぐ。

The release script asks Cargo for the effective target directory before locating and checking the executable. A first-time concurrent installation accepts a matching link published by the other installer. When a sample process emits half a ready marker or loses its terminal, its observer must bound the whole read, preserve the failed observation and reap its private process group. A cached default download is checked again on retry. [Release build](../tools/build-release.sh) · [Marker and process handling](../tools/bench_io.py) · [Helper regressions](../tests/compat/test_benchmark_helpers.py)

配布ビルドは Cargo が解決した出力先の実行ファイルを検査する。同時に初回インストールした場合は、相手が作ったリンク先が一致すれば完了できる。計測では準備マーカーの一部だけが届いても期限を越えて待たず、途中終了の結果を保持し、試験用の子プロセスを回収する。既定のダウンロードキャッシュも再試行時にチェックサムを検証する。

On an Apple M1, a stored command hash remained observable under a temporary PATH during external-command prefix expansion. External execution in that substitution had to search the temporary PATH. A function prefix activated the PATH handler earlier in GNU Bash 5.3.20. The shell tests seed the hash with an explicit path, use a different runnable file, and check the following lookup. Declaration tests independently check the original option word, redirection failure, function dispatch, array tails and readonly promotion. [Public regressions](../tests/shell.py)

一時 PATH に関しては、既存のハッシュ記録の照会と外部コマンドの実行先を個別に検証した。関数へ渡す PATH は、外部コマンドに渡す場合より早く GNU のハッシュをクリアする。宣言の試験では元のオプションの綴り、リダイレクト失敗後の関数実行、配列の後続要素と読み取り専用属性を確認した。

## Live mapfile destinations / mapfile の代入先

An inert final `mapfile` can read through its existing input descriptor. Keep command-local descriptors available for restoration when the operation can reenter the evaluator, including a callback installing an EXIT trap. Check one spare descriptor, a failing second redirect and a successful final pipeline stage separately. [Runtime regressions](../tests/review_r3_runtime.py)

最後の `mapfile` がシェルを再び呼び出さずに一括読み込みできる場合、元の入力 FD をそのまま使える。コールバックが終了トラップを登録する場合にはリダイレクトの復元先も必要になる。空き FD が1個の起動、2番目のリダイレクトでの失敗、正常に終わるパイプをそれぞれ確認する。

In a terminating GNU pipeline stage with named redirections, an EXIT action installed while expanding command arguments can still appear in `trap -p`. On normal completion or a fatal parameter-expansion error, only a fresh installation during redirection or command execution runs on exit. Reinstalling identical text counts. Check both the exit marker and the file reached through the allocated descriptor, on those two paths. A separate explicit `exit 33` inside the redirect operand can still run the earlier action in Tonari; GNU Bash 5.3.20 skips it. This difference was also present at `10f464f`. [Runtime witness](../tests/review_r3_runtime.py)

GNU モードで終了するパイプ段では、引数展開中に登録した EXIT トラップが `trap -p` に表示されても、正常終了時とパラメーター展開エラーによる終了時に動くのは、名前付き FD のリダイレクトやコマンド実行中に登録したものだけ。同じ条件で展開中に明示的に `exit 33` した場合は、Tonari で以前のトラップが動き、GNU Bash 5.3.20 では動かない。この差は修正前の `10f464f` でも見られた。同じ本文の再登録も区別する。正常終了とリダイレクト先の展開エラーの両方で、トラップの実行記録と FD が指すファイルの内容を確認する。

November 29, 2026. GNU Bash 5.3.20 looks up the original array operand again after a callback. With `declare -n r=a`, a callback that runs `declare -gn r=b` sends that record to `b`. Records written before the callback stay in `a`. For `DIRSTACK`, each writable index refers to an existing directory saved by `pushd`. Check both the variable and `dirs -p`, including after a bounded read and after unsetting the special binding. The bulk reader validates all records and retains only paths with existing slots. A partial input error still commits those paths. [State regressions](../tests/review_r3_state.py) · [Native measurements](benchmarks.md#mapfile-destinations)

2026年11月29日。コールバックが名前参照を書き換えた場合は、元の引数名から代入先を引き直す。すでに書いた要素は以前の配列に残る。`DIRSTACK` の変更は変数の表示と `dirs -p` の両方で確認する。一括読み込みでは、スタックに存在する位置の入力だけを保持する。範囲外の行も検証し、不正な UTF-8 で終了した場合は、それまでに読み込んだ有効な位置を更新する。

Input builtins commit changes to the visible binding. A bulk replacement or promotion to an indexed array must refresh settings derived from it. Clearing the old array before the first callback matters when the callback itself expands filenames. The test starts with an active `GLOBIGNORE` and observes the matches both inside the callback and after the next record. [State regressions](../tests/review_r3_state.py)

変数から決まるシェルの設定は、入力組み込みが配列を置き換えたときやスカラーを配列に変えたときにも更新する。コールバックの中でファイル名展開を行うと、以前のパターンがいつ消え、新しい添字0がいつ有効になったかを確認できる。

## Reducing generated code / 生成される機械語を減らす

When comparing Darwin pathnames, pass the active locale to each sort worker. A directory prefix shared by all matches can be expensive to collate repeatedly. Sorting suffixes gives an initial permutation. Checking adjacent **full** paths under the original locale comparator preserves argument order even in locales with contractions. Only an inversion requires a second sort. Compare the complete NUL-delimited output against Bash with bare filenames, single and multiple directories, and accented, Japanese and emoji names. [Release measurements](distribution-size.md)

macOS のファイル名ソートではワーカーにロケールを明示的に渡す。全候補が同じディレクトリにあれば、ディレクトリ名を除いていったん並べ、元のロケールで隣り合うフルパスの順序を検証できる。逆転がある場合だけ再ソートする。ディレクトリなし・単一・複数のパスで、アクセント文字、日本語、絵文字を含めた全引数を Bash と NUL 区切りで比較する。[配布版の実測](distribution-size.ja.md)

For associative array listings, cache the order of value slots along with Bash's key order. Replacing a value keeps that order valid. Remove holes and shrink the lookup table at geometric thresholds after deletions. Measure ordinary keyed reads, four-element remove/reinsert loops and large repeated listings separately. An alternative indexed table had comparable join times but used 12,000 more bytes in the paired native Linux builds. [Array comparison](https://github.com/sanohiro/tonari-shell/actions/runs/46260214642)

連想配列の一覧用に、Bash 順のキーと値の格納位置を対応づけておくと、値の更新後も並べ替えずに読める。大量削除後は空いた領域と検索表を段階的に縮める。通常のキー検索、4要素の削除・再挿入、大きい配列の結合を分けて測った。別の索引付きテーブルも結合は同程度だったが、同じ Linux 実機で配布ファイルが 12,000 バイト増えた。[連想配列の比較](https://github.com/sanohiro/tonari-shell/actions/runs/46260214642)

For a profile-guided build, keep the profile with the measurement. Replaying the saved counts holds the compiler input fixed when comparing binaries. Include shell operations outside the training script when choosing a profile. A Linux candidate improved function calls yet made global literal replacement take 7.05 ms, up from 5.88 ms. The ordinary source benchmark also exposed a slowdown in a smaller build that a short execution-only workload had missed. [Native size and speed trials](distribution-size.md#second-size-pass-against-9ffe929)

実行回数を使って最適化した配布ビルドでは、計測に使ったプロファイルも保存する。同じ入力で再ビルドでき、実装変更の影響を切り分けられる。採用前には学習スクリプトに含まれない操作も測る。Linux では関数が速くなった試作でも、文字列内の全置換は 5.88 → 7.05 ms になった。小さな実行ループだけで見えなかった構文解析の後退は、設定ファイルを繰り返し読み込む試験でわかった。[配布サイズと速度の比較](distribution-size.ja.md)

Sharing the scanner while retaining the parsed result removed duplicated code from compound input. The file reader still owns unread footer bytes through execution. A group that changes verbose mode and reads through a duplicate descriptor tests both the language boundary and the kernel offset. Map each candidate back to an ordinary distribution build and measure it alone. Alignment and LTO can change both the file delta and the cost of a hot loop. [Native trial results](distribution-size.md)

複合コマンドの入力走査を共有しても、解析済みの構文木と、グループ実行後に読む入力はそれぞれの読み手が保持する。末尾コメント、実行中の `set -v`、同じファイルを指す別 FD を組み合わせると、読み飛ばしと余分な再解析の両方を検出できる。リンクマップで見つけた重複は、候補ひとつだけを変えた配布ビルドで効果を検証する。[ネイティブでの試作結果](distribution-size.ja.md)

Check an explicitly selected history occurrence by accepting its command and by continuing to the next older match. Equal commands at different positions render identically. Changing the history file metadata, appending a matching command, deleting another row and evicting the oldest row exercise different state transitions. Include both memory-only and persisted rows. [Distribution audit](distribution-size.md)

履歴で手動選択した位置は、確定したコマンドと、続けて Ctrl-R を押したときの移動先で確かめる。同じコマンドが別の位置にあると表示だけでは判別できない。履歴ファイルへの書き出し、一致行の追記、別の行の削除、最古行の追い出しを区別し、メモリ上の履歴と保存済みの履歴の両方で調べる。[配布版での検証](distribution-size.ja.md)

An export through a nameref to an array element resolves the stored subscript before looking up the old value or evaluating an integer right-hand side. Reuse that selected element for the write. A readonly arithmetic lookup can lose the old value of `a[i++]`, even when the writer increments `i` exactly once. The regression checks both the value and the counter. [Timing and reproduction](benchmarks.md#export-through-an-array-element-nameref)

配列要素を指す名前参照に `export` で追記するときは、添字を一度評価して得た要素を読み書きで共有する。書き込みで `i++` が一度だけ実行されても、読み取り側が副作用を許さないと追記前の値を失う。回帰試験では要素の内容と添字の両方を確認する。[計測条件](benchmarks.md#export-through-an-array-element-nameref)

A captured `printf -v` can execute shell code when it expands an explicit associative key. A private session preserves variable, history and hash state. It cannot restore the working directory, umask, open descriptors or signal dispositions after a key invokes a shell function. Exercise all four with a normal command substitution and a nameref to the associative array. Force a real child for keys that can run shell commands. Stored nameref subscripts use the data-only evaluator. The capture test also compares parser diagnostics with an ordinary child for a key containing a here-document.

コマンド置換内の `printf -v` は、連想配列の添字に書いたシェルコードを実行できる。セッションを複製すれば変数・履歴・コマンド検索表は分離できるが、添字から呼んだ関数が変更した作業ディレクトリ、umask、FD、シグナル設定は呼び出し元プロセスにも残る。この場合は実際の子プロセスで処理する。名前参照に保存された添字は従来どおりデータとして評価する。ヒアドキュメントを含む添字は、通常の子プロセスと診断の回数も比較する。

## Recurring findings across audit rounds / 複数回の監査で残った原因

For a trapped signal in the completion picker, split the opening escape sequence as well as the paste payload and closing marker. The terminal can deliver the opener in fragments. Losing `ESC [` made the remaining `200~` searchable text. The PTY witness selects the filtered item and checks the resulting draft. [Interrupted picker input](../tests/shell.py)

補完候補の絞り込み中にシグナルが届く試験では、ペーストの開始記号も途中で区切る。`ESC [` を読み捨てると、続く `200~` が検索文字列に入った。候補を選んだ後のコマンド行まで確認すると判別できる。

Two blind reviews of the same historical code reached the same score but found different defects outside the answer key. A callback that creates a nameref under a destination's old name and one that retargets an existing nameref reach different writes. Replay both histories and inspect both arrays. Use the same principle for shell redirections by checking the output of a callback and the output of the EXIT trap it installs independently. [Review trial](review-evaluation.md#historical-comparison)

同じ修正前コードの抜き打ち試験では、旧版と更新版の得点は同じでも、採点外で見つけた不具合が異なった。コールバックが元の名前に参照を作る場合と、すでにある参照の向き先を変える場合では、戻ってから書き込む配列が異なる。両方の配列を調べる。リダイレクトも、コールバックの出力と、そこから登録した終了トラップの出力を別々に確かめる。[比較結果](review-evaluation.md#historical-comparison)

R1 JOB-01/JOB-02, R2 BOOT-01 and R3 EXEC-16/JOB-05 describe successive stages of the same limitation. Earlier guards stopped evaluation before the OS stack ran out. Reducing a Rust frame bought more calls, but every nested program still pinned all of its callers on the original thread stack. Follow the complete path from the input reader through the cached or parsed evaluator to the next reader. The shared program executor can now switch to a guarded mapping on the same thread. A small sourced file holds a buffer sized for its bytes during execution. Shell variables, process identity, signal state and Rust destructors follow ordinary function returns. The tests also verify the work performed after each nested call returns. [Nesting contract and measurements](../tests/review_nesting.py)

これまでのガードは異常終了を防いだが、関数のフレームを小さくしても、すべての呼び出しを元の OS スタックに積む構造は残っていた。今回、解析済みの関数・文字列の eval・ファイル入力が合流する実行器で、必要時だけ同じスレッドの別のスタック領域を使う。戻る途中の加算、ローカル変数、位置引数、子シェルの PID、外部コマンドの終了までを検査する。

R1 VAR-39/XREF-05, R2 BLT-35 and R3 VAR-10/11/38 reached one rule through different commands. A setting derived from a variable must reflect the active binding after declaration, element mutation, unset or scope restoration. The state tests exercise real filename expansion, POSIX mode and EOF handling through these entries. History had a comparable split between the shared journal and in-memory entries from a custom or imported history file. Exercise another key on the same prefix, a redraw, a direction change and an edit to the underlying history. [State witnesses](../tests/review_r3_state.py) · [History measurements](../tools/bench_history.py)

特殊変数は直接代入だけでなく、配列宣言、参照経由の削除、関数からの復帰でも有効値が変わる。変数の表示と実際のファイル展開を両方調べる。履歴は共有ジャーナルで速くても、取り込んだ履歴では一打ごとに同じ範囲を調べ直していた。新しい入力・再描画・履歴更新を個別に確認する。

## Third external review of input ownership and shell state / 第3回外部レビュー

The four ledgers account for the 383 Claude headings and 202 Gemini headings reviewed against ee9287c. Gemini's source files contain 141 bug and 61 performance IDs. Several IDs describe the same defect. On an Apple M1 the GNU Bash 5.3.20 feature inventory exercised 1,438 entries against both releases. It found two additional regressions. POSIX mode had retained quotes in a here-document backquote, and a first-command set listing assumed PIPESTATUS already existed. A pipeline's final stage masked the latter failure. The corrected release preserved every previous inventory verdict or improved it. Eleven newly discoverable Readline interfaces have separate PTY witnesses for the supported operations.

Claude の383項目と Gemini の202項目は、4分冊で元のIDから照合できる。件数には重複する原因や、GNU の挙動と一致した指摘も含む。M1 の GNU Bash 5.3.20 による1,438項目の追加比較で見つかった2件は、修正後に元の合格へ戻った。機能名が登録されたことと対話操作で正しく動くことは別々に検証した。

Buffer ownership matters beyond parsing. After alias rewriting, the lexer must retain the source interval occupied by each consumed here-document. The command that runs next may own unread stdin. The same ownership question occurs in a different place when a sourced file declares a local with the same name as a command prefix. Test the outside binding and child environment again after the function returns. For history on disk, exercise two live shells with distinct new entries, then reopen the history. A single shell exiting successfully cannot establish that the other shell's entry survived.

エイリアスで入力を書き換えた後も、読み取り済みヒアドキュメントの物理範囲を保つ。変数の試験では関数から戻った後の親と次に起動する子の両方を確認する。履歴では別セッションが追記した行も終了後に再読して確かめる。案件別の判定と、計測条件を再現できるテストを各分冊に記録した。[Variables, builtins and CI / 変数・組み込み・CI](review-r3-state.md) · [Parser and expansion / 構文と展開](review-r3-language.md) · [Process and job control / プロセスとジョブ](review-r3-runtime.md) · [Editor and history / 入力と履歴](review-r3-editor.md)

The whole-shell review documents the physical stdin boundary, the verified terminal-frame observer, and the cost of repeated UTF-8 scans. 標準入力の境界と端末表示の検証方法を全体監査に記録した。 [Whole-shell review / 全体監査](whole-shell-audit.md)

When plain history is imported into a shell with an active shared journal, preserve the journal position at import time. A memory-first search returns older commands ahead of newer peer or local entries. The PTY regression verifies the order one Ctrl-R at a time. [History audit](review-r3-editor.md#ctrl-r-after-importing-plain-history--通常ファイルを読み込んだ後の履歴検索)

通常ファイルから履歴を取り込んだ時点のジャーナル位置を保存する。メモリ上の履歴を先に検索すると、古い行が他端末や自端末の新しい入力より先に選ばれる。PTY 回帰試験は Ctrl-R の繰り返しで各行の順序を検証する。[履歴監査](review-r3-editor.md#ctrl-r-after-importing-plain-history--通常ファイルを読み込んだ後の履歴検索)

## Foreground signal notices at the prompt / フォアグラウンドのシグナル通知

In an interactive POSIX shell with monitor mode enabled and asynchronous notices disabled, GNU Bash 5.3.20 reports a foreground command's terminating signal immediately before the next prompt. Subsequent commands on the same input line can print first. Tonari retains each completed foreground job until a listing, an explicit wait or the next prompt consumes its status. A pre-prompt hook reports signals from its own commands while the hook runs. With asynchronous notifications enabled or POSIX mode disabled, the notice appears immediately. The PTY check uses a byte marker between the signal and prompt to verify each ordering.

対話 POSIX モードで `set +b` のときは、前景プロセスの終了通知を次のプロンプト直前に表示する。同じ行で後続のコマンドが出力した印より後に通知が来ることと、`set -b` または通常モードでは印より先になることを端末上で検証する。[Terminal rule 26](../tests/compat/posix_rules.py)

## Shebangless replacement and comparison fixtures / インタプリタを指定しないコマンドの置換と比較試験

An executable text file reached through a symbolic working directory must see the shell's exported logical PWD when it enters a fresh Tonari interpreter. We found that the replacement path prepared a correct exec environment, then lost its changes when running the interpreter in the same process. The ENOEXEC regression runs the file twice, first by PATH and finally by a relative pathname after unsetting OLDPWD.

リダイレクトを伴わない最終コマンドでは、インタプリタを同じプロセスで起動する場合にも、変更後の PWD と削除された OLDPWD を引き継ぐ。ジョブ一覧の比較試験は、外部の sleep を待つと Bash が終了済みジョブを先に通知する場合があるため、パイプ終端と子の終了を確認してから PID と終了値を検査する。getopts で明示引数のリストを切り替える比較試験は OPTIND をリセットする。リセットしない場合の結果は GNU Bash 5.3.20 でもビルドにより異なった。[公開インターフェイスの試験](../tests/shell.py)

## 2026-11-29 · Second external review / 第2回外部レビュー

The six review sections contain 429 distinct finding IDs. Comparing their headings with the seven subsystem ledgers found 429 unique entries in matching order and coverage. The sections cover parser/expansion (69), patterns/execution (73), jobs (43) and variables (33) in the shared third section, builtins/startup (75), editor/history (75) and cross-cutting/CI (61). Each entry identifies the implementation, a regression check, a measurement or a remaining limitation. Source inspection supplied the evidence for crash and excessive-nesting reports. [Review changes](https://github.com/sanohiro/tonari-shell/pull/58)

GNU Bash 5.3.20 and Tonari flushed completed lines before `printf` numeric warnings when stdout and stderr shared a descriptor. Unterminated text remained buffered. A final direct external command in a clean `-c` invocation saw `SHLVL=0`, while one followed by another command saw 1. In POSIX mode, `wait %missing` and a positive PID outside the shell’s children both returned 127 and diagnosed the appropriate operand. The native benchmark at `bd4370b` covered six workloads and two distribution binaries. Remaining limits include recursive matching for some nested extglobs, incomplete counts on certain vi editing actions, and diagnostic-prefix differences in job and history operations. [Regression checks](../tests/shell.py) · [Native timings and sizes](benchmarks.md#r2-hosted-2026-11-29)

六分冊の見出しと7台帳の行を機械照合し、429個のIDにそれぞれ1件の判定があることを確認した。内訳は構文・展開69、パターン・実行73、ジョブ43、変数33、組み込み・起動75、エディタ・履歴75、横断・CI 61。実装の確認、Bash との動作比較、計測結果、残存条件を記録した。クラッシュや過大な入れ子の指摘はソースで確認した。

GNU Bash 5.3.20 と照合した実行例では、stdout と stderr をまとめた `printf` の行境界、最終コマンドへ渡す `SHLVL`、POSIX モードの `wait` における不存在ジョブと未所有 PID の区別を確認した。任意の多重 extglob の計算量、一部 vi 操作の回数指定、ジョブ・履歴の診断接頭辞には差が残る。実機の6項目と配布物サイズは計測コミットを明記した表で確認できる。[回帰試験](../tests/shell.py) · [実機計測](benchmarks.md#r2-hosted-2026-11-29)

## 2026-11-29 — Whole compounds, redirect state and history files

An inner `if …; fi` on one physical line is a valid complete command inside an unfinished outer conditional. Validate that line once before reading the next line. In command substitution a standalone `case word in pattern)` header can be recognized from the last few tokens. A quoted here-document may contain many lines consisting solely of a closing reserved word. Bound repeated parser probes even when the apparent terminator begins a line. Keep the actual parser responsible for boundaries so commands on the same closing line execute together and a following physical line can observe changed aliases. [Lookahead tests](../src/input/lookahead.rs) · [Native scaling measurements](benchmarks.md#second-external-review-whole-input-scaling-2026-11-29)

For a standalone command with no executable name, an ordinary output redirection can update variables during operand expansion. A redirection replacing stdin changes the execution context of the entire list. Test both the created file and a later read of the parent variable. When comparing shells, give each a fresh working directory so that a file created by one cannot make the other pass. [Shell regression tests](../tests/shell.py) · [GNU Bash execution source](https://git.savannah.gnu.org/cgit/bash.git/tree/execute_cmd.c?h=bash-5.3)

外側の `if` の途中に、同じ行で閉じる内側の `if` が多数あると、毎行それまでの入力を再解析するだけで秒単位になった。各行が独立したコマンドとして成立するかを確認し、ヒアドキュメント本文などにある偽の終端での再解析回数も制限した。リダイレクトに関しては、生成されたファイルと実行後に親に残る変数の両方を検証する。Bash と Tonari の比較用ディレクトリも分離した。

## Shell state observed by listings and completions / 一覧表示・補完とシェル状態

Filter variable attributes before requesting values. A bulk declaration can inspect a seeded random variable, an alias table or debug frames without taking the action associated with an explicit parameter read. An explicit `declare -p RANDOM` advances the generator. For bulk output, `declare -prx` selects readonly or exported variables, while `-a` limits the type. `local -rp` prints the current local scope. A minus flag in a listing still selects its attribute after a plus flag clears it on assignment. An unassigned declaration belongs in `declare -p`; a name completion becomes available on assignment. The inherited process environment stays fixed for the lifetime of the interpreter. Index it lazily for bulk listings and continue overlaying local variables, export attributes and unsets. [Builtin witnesses](../tests/review_builtins.py)

一覧表示では属性で対象を絞ってから値を取得する。名前を指定した `declare -p RANDOM` は乱数を一つ読む。全変数の一覧表示は乱数列を進めない。`declare -prx` は readonly または export された変数を選び、`-a` は配列型に絞る。`local -rp` は現在のローカルスコープを表示する。未代入の宣言は `declare -p` で確認でき、名前補完は代入後に有効になる。継承した環境は一覧表示時に索引を作り、シェル内で上書き・解除した値を優先する。[組み込み試験](../tests/review_builtins.py)

A Tab replaces text up to the cursor while a completion callback receives the entire command. Inspecting the resulting draft and the executed arguments catches duplicated braces and quotes. Interactive completion can scan a repeated PATH directory once. `compgen -c` exposes the original order and multiplicity. With folded filenames, a first Tab can stop early once later matches cannot change the typed prefix. [Terminal witnesses](../tests/review_interactive.py)

補完が変更するのはカーソル位置までの入力で、コールバックに渡す行には後半も含まれる。補完前後のバッファと実行時の引数を調べると、閉じ引用符や閉じ括弧の重複を検出できる。また、通常の Tab では PATH の同じディレクトリを一度だけ調べればよいが、`compgen -c` の出力では同じ名前の出現順と件数もインターフェースに含まれる。大文字小文字を区別しない最初の Tab は、共通部分が入力済みの文字列に達した時点で走査を終了できる。[対話試験](../tests/review_interactive.py) · [実機計測](benchmarks.md#independent-review-follow-up)

## Independent review of existing shell behavior / 既存コードの独立レビュー

A reviewer independently identified an ownership-induced full-array copy and a wrong directory-stack operation on old releases. For command completion it found duplicate directory visits inside one Tab but missed repeated visits across ordinary Tabs. Record both dimensions before consulting prior results. The revised instructions recovered redundant listing writes on a hidden fourth snapshot. Outcomes, false leads and per-review cost are in the [trial record](review-evaluation.md).

修正前のソースだけを渡すと、配列の全コピーと `pushd -` の状態不整合を発見できた。一方、Tab 内の重複を見つけても Tab 間の無駄を見逃した。通常の入力で二度続けて実行し、呼び出しの内側と呼び出し間で繰り返す処理を個別に数える。[ネイティブ計測](benchmarks.md#independent-review-trial)

## Streamed shell input, history and execution state / 入力・履歴・実行状態

A function arriving through stdin can span thousands of lines. Re-parsing its full prefix at each physical newline can turn a linear read into seconds of work. Track lines that could end the open command and keep the real parser responsible for syntax and boundaries. A seekable stream can look ahead and restore its offset. A pipe is shared with commands such as `read`, so the shell needs a path that leaves the following input available. A here-document attached inside a substitution may finish on a later physical line; attach that extent to its original command, including when printing a function definition. [Native comparisons](benchmarks.md#review-2026-11-28)

Check file and process effects at shell boundaries. Assignment-only commands update the shell without temporarily exporting each earlier assignment. An ordinary redirection unwinds before an EXIT trap, while a function or sourced file can supply a distinct execution context. Interactive history is saved after the top-level EXIT trap. Buffered `mapfile` restores unread bytes on a regular file before invoking a callback that might share the descriptor. A change to a timing shortcut needs a public-entry witness for both the result and the state left behind. [Execution and scope](../tests/review_runtime.py) · [Builtins](../tests/review_builtins.py)

A function local derived from a temporary exported command prefix keeps its export provenance on the first unset. An ordinary local and an explicitly unexported binding need different restoration behavior. Check both the environment inside a child and the original variable after function return. 一時代入と同名のローカル変数では、関数内の再代入値が子に渡るか、関数を出た後に元の値が戻るかの両方を確認します。

For editing and history, check both the text buffer and its display across a pasted UTF-8 sequence, undo, and suspension for a caught signal. Edit cursor positions use Unicode grapheme boundaries. Test persisted history using concurrent sessions and a pre-existing file, including a final line without a newline. A successful write to a new file alone cannot detect loss of earlier entries. [PTY and history tests](../tests/review_interactive.py)

GNU Bash 5.3 では `test` の括弧内にある空文字列を誤って真とする場合があります。Tonari はそのグループの値を参照して偽を返します。

標準入力から複合コマンドを読むときは、全体を再解析する箇所と、子コマンドが共有する入力の位置を別々に検証します。通常ファイルでは未消費分を戻せますが、パイプでは読んだバイトを戻せません。履歴は既存ファイルへの保存、複数セッション、末尾の改行、終了トラップが変更した保存先まで確認します。日本語・絵文字の編集では、バイト列の正しさに加えて、打鍵からエコーまでの p95 を計測します。

## Scaling of input, shell patterns and mutable state / 入力・パターン・状態更新の計算量

A shell must finish the current parse unit before executing it, but a physical newline need not trigger another parse of everything buffered. Use the incomplete parser result to skip simple lines inside a known open construct. For buffered parenthesized input with inner closing parentheses, probe at geometrically increasing distances and verify the command boundary with the parser. For a streamed subshell, the lexer can identify a complete line of ordinary shell words, including a balanced expansion inside an assignment. Such a line cannot close the enclosing subshell. Keep history expansion, alias expansion, here-documents, syntax errors, EOF and shared stdin observable. A stack of open braces and direct commas identifies the leftmost valid choice even inside an unclosed outer brace.

For long parameter patterns composed of supported literals, character classes, stars and single-character repetitions, compute matching ends backwards. A row stores the best reachable end for each start of the remaining pattern. The same calculation handles greedy substitution, shortest or longest trim, and a match anchored at the end. UTF-8 advances at character boundaries. Case folding may change byte width. A required literal that is absent can reject the entire subject before allocating the row. Invalid escapes, unsupported patterns and short inputs use the ordinary matcher. For general extglobs, share reached boundaries between repeated alternatives. For a negative group, after the first start, only the excluded endpoints can still add matches. Propagate the resulting endpoints through the remaining pattern.

An element declaration can release its table's reference to the array **after** subscript evaluation, integer conversion and fallible attribute checks. At that point a subsequent write can reuse the allocation without hiding the old value during expansion. Limited mapfile reads update the active binding and still run callbacks against the live array. A literal array self-append can borrow the existing element once its subscript and attributes are known to be inert. A dynamic subscript, integer, nameref or trace still uses ordinary assignment.

History deduplication uses a hash count only while `erasedups` is active. A new fingerprint skips the scan. A hit always checks the complete command, so a hash collision cannot remove a different command. Counts track deletion and trimming and are rebuilt after a multiline import edits an existing entry. Removing a duplicate in the middle still moves part of the contiguous window. Measured PTY actions include pressing Enter on a command already in a 10,000-entry history and immediately recalling it with Up. [Native scaling measurements](benchmarks.md#shell-scaling)

複数行入力ではパーサーが返した「何が閉じていないか」を利用し、閉じる可能性のある行まで読み進める。括弧が内側にも現れる場合は、読み取った範囲が倍になる間隔でパーサーに境界を確認させる。パイプからの入力でも、サブシェル内の代入に現れる `$((…))` と外側の `)` を字句解析で識別し、子プロセスが読む標準入力を確保する。ヒアドキュメント、構文エラーの扱いも試験する。

長い文字列の置換・トリムでは、後ろから到達できる終端を求めて各開始位置で共有する。UTF-8 の文字境界と大小文字変換後のバイト幅を区別する。配列宣言では添字や属性の評価が終わってから格納領域を再利用する。履歴はハッシュが一致したときに元の文字列も比較し、削除・切り詰め・複数行の読み込み後も順序を維持する。

## Compound array writes, completion and foreground subshells / 配列追記・補完・前景サブシェル

A compound array assignment takes a working copy of the binding. If the binding and that copy are the only owners of the same array, release the binding's reference before updating the working copy. Repeated explicit-subscript appends then keep the existing allocation. Restore the result even when a later item fails. A saved local can own the global binding, and integer attributes can evaluate expressions that read the array during assignment. The same ownership check applies to `declare -a` and `declare -A`. Reapplying the existing array type must also avoid triggering copy-on-write.

The distributed bash-completion `_filedir` function passes its `compgen` options in a quoted array. Accepting that argument shape lets interactive completion use the same in-memory capture as a literal command. Compare the actual candidates and exercise both zero matches and commands that call user code. Capture a read-only query only after parsing its options. An expansion inside `-W`, a callback, a destination variable or a shadowing function requires child isolation. For a foreground group, only a small list of literal commands can dispense with the child. Output to a pipe may generate SIGPIPE, and a regular file under a file-size limit may generate SIGXFSZ. Keep those writes in a child. Regression tests close the reader of a pipe and exceed a regular file’s size limit. In both cases the parent survives and observes the child’s signal status. An EXIT trap, a directory change or an observable child status can likewise require the ordinary path.

Eligible standalone `read` and `mapfile` operations consume a here-document directly up to 65,536 bytes, including its final newline. Check descriptor availability first. A callback that reads the same descriptor, an explicit input FD or a larger document uses ordinary redirection. On macOS, both `cd -P` and `pwd -P` can request the kernel's physical path and verify that it still identifies the working directory. An unavailable or oversized result falls back to `getcwd`.

For long stored strings, borrow the subject for a static test or terminating case arm. The original value must survive a dynamic pattern or a subsequent pattern test after `;;&`. Check for embedded NUL after a successful glob match so a prefix mismatch can stop immediately. A dense run of single quotes favored counting expansion bytes and copying sequentially over a separate substring search at every quote. Long UTF-8 case conversions can reuse the locale and a small per-call character mapping cache. Test repeated characters and diverse text as well as Turkish casing and characters whose uppercase spelling has multiple code points. [Measured workloads and retained controls](benchmarks.md#round-eight-array-evaluation)

配列の一括追記では、代入先と作業用コピーだけが同じ配列を持つ場合、更新前に代入先の参照を解放して領域を再利用する。途中で添字エラーが出ても、それまでの書き込みを保存する。ローカル変数に隠れたグローバル配列と、評価中に自身を参照する整数配列も検証した。

bash-completion の `_filedir` が実際に使う、引用されたオプション配列を含む `compgen` を測る。候補を列挙するだけならメモリに受け取り、コールバックや変数更新を伴うときは子プロセスの隔離を保つ。前景サブシェルでも、パイプへの出力や書き込みサイズ制限によるシグナルが親に届くのを防ぐ。ヒアドキュメントの 64 KiB は末尾改行を含む。入力を共有するコールバックや明示的な FD 指定は実ディスクリプタで処理する。

長い文字列の比較は、静的な条件やそこで終わる case 節なら元の値を借用できる。動的なパターンや後続の節に進む場合は、評価開始時の文字列を保持する。引用符の密度や UTF-8 の文字種数で最適な処理が変わるため、同じ文字が繰り返すデータと多種類の文字を含むデータの両方を測った。

## Command substitution, directory scans and shared file offsets / コマンド置換・ディレクトリ走査・共有FD

A query in command substitution can use the builtin's ordinary output routine with a memory destination. A function override, an observable trap or a change to the parent's logical directory invalidates that shortcut. For a helper that evaluates positional arithmetic, inspect the actual argument too. An argument can itself be an arithmetic expression with a side effect. The differential tests cover a renamed working directory, overridden builtins, an unsuccessful lookup and an argument that modifies a variable in the child. A process substitution must still create a child whose PID and exit status are observable through `$!` and `wait`.

An ASCII prefix can reject directory entries during enumeration for case-insensitive filename expansion. Keep the full matcher for Unicode candidates and locale-sensitive folding. Linux can check executability without a separate type query for a regular file identified by the current directory read. A cached directory entry needs a live type check. On the Linux test filesystem, successive replacements sometimes had identical directory timestamps and size. A searchable directory that has replaced an executable must disappear from command candidates.

A buffered `read` on a regular file must restore the shared file offset **before** assigning the destination. Expanding an associative-array key in that assignment can consume another line from the same descriptor. The regression witness checks the stored value and the following unread line against GNU Bash. Timing history paging also requires varying both the metadata and the commands. A file with identical records exercises a different path from one where only the command repeats.

コマンド置換で組み込みの出力先をメモリに切り替えると、問い合わせごとの fork を省ける。関数による上書き、トラップ、論理ディレクトリの状態が親に影響する場合は子プロセスで実行する。位置引数を算術式で使う関数では、呼び出し側が渡した値にも副作用がありうる。プロセス置換では子の PID と終了値を呼び出し元が取得できるようにする。

大文字小文字を区別しないファイル名展開では、列挙中に ASCII の接頭辞を比較できる。Unicode とロケール固有の折り畳みは通常の照合に渡す。Linux の補完でファイル種別の再取得を省けるのは、その場で得た通常ファイルの情報に限る。実行ファイルを検索可能なディレクトリに置き換えても、ディレクトリの時刻とサイズが変わらない場合があるため、キャッシュからの候補は再確認する。

通常ファイルを先読みした `read` は、代入先を評価する前に FD の位置を戻す。連想配列のキーを決める処理が同じ FD から読む場合のデータ欠落を、GNU Bash との比較で検証した。履歴では、全行が同一、コマンドだけ同一、二つのコマンドが交互に出現する履歴を個別に測る。[Measurements and controls / 実測と対照実験](benchmarks.md#round-seven-paths)

## Reusing parsed shell operations and paging history / 展開・解析の再利用と履歴のページ送り

Measure a sourced file through two endpoints. A ready-shell-to-exit timer includes destruction of all the functions just defined. A second marker emitted immediately after `source` returns measures when an interactive caller can continue. Tonari lets the OS reclaim the function AST at process exit, after shell cleanup runs. Function removal and redefinition in a continuing session still release their old bodies. Storing uncalled commands in a second compact AST representation made little difference in an isolated M1 comparison (400 functions, 1.593 and 1.596 ms). The simpler representation suffices. [Measurements](benchmarks.md#round-six-runtime)

A separate trial reserved hash-table slots before registering a verified run of function definitions. In two interleaved M1 comparisons this saved 8 µs for 200 functions and 6–8 µs for 400. An isolated native Xeon comparison measured 0.352 → 0.348 ms for 200 functions and 1.430 → 1.473 ms for 400, through source return. Keep ordinary table growth. [Same-host Linux comparison](https://github.com/sanohiro/tonari-shell/actions/runs/46092818622)

A current-shell substitution can capture `echo` and `printf` in memory when expansion and the builtin cannot alter the scope. Tests include a function overriding `echo`, `printf -v`, `%n`, and modifying arithmetic. The arithmetic compiler handles eager expressions over ordinary decimal bindings. Short-circuiting, recursive variable evaluation and indexed operands keep their shell evaluation rules. Scalar character counts belong to the binding and are invalidated on mutation. When a literal brace product contains dynamic words, its expansion must still respect quoting, ordering and argument boundaries. Loops can reuse small, entirely literal brace products while brace expansion is enabled. Recheck builtin lookup and the option on each iteration. `set --` consumes its argv, so preserve its final operand for `$_`, including the `--` operand when the list is empty.

The history picker can skip runs of identical journal bytes and repeated command fields whose timestamps and directories differ. Validate the number of metadata fields before skipping a suffix. A command may itself contain a literal tab. Keep input checks at block boundaries and during scanning. For file command substitution, an initial size is a capacity hint. A regular file can grow between stat and read, and a stream can appear at the path before open. The file path still uses nonblocking open, verifies the opened object and reads through EOF. The native C control times the same ordinary-file operations on the same fixture.

関数を多数定義する `source` は、呼び出し元に制御が戻る時刻と、シェルが終了する時刻を別々に測る。終了時にはトラップなどの後処理を済ませてから、関数の構文木のメモリをOSに返す。セッション中の関数削除・再定義では従来どおり解放する。未実行のコマンドを別の構文木で保持する試作は、M1の400関数で差が小さく、採用を見送った。関数テーブルの容量を事前に確保する別の試作は、M1で6〜8 µs改善した一方、Xeonの400関数では1.430 msから1.473 msに延びたため採用を見送った。

現在のシェルで実行する `${ …; }` は、引数展開や組み込みの副作用を確かめてから出力をメモリに取る。短絡評価や変数内の算術式、配列添字は通常の評価処理に任せる。文字数は変数の値と一緒に保持し、代入・読み込み・スコープ切り替えを回帰試験する。ブレース展開では、引用や動的な展開が混ざる入力でも引数の順序と境界を保つ。ループ内でリテラルの展開結果を再利用するときも、関数による上書きと `set +B` を毎回確認する。`set -- a b` は引数を消費する前に末尾の `b` を `$_` 用に保存する。

履歴の重複判定では、同じバイト列が並ぶ場合と、コマンドだけ同じで時刻やディレクトリが違う場合を測る。後者ではコマンド中のタブを区切りと誤認しないよう、メタデータの列数も調べる。通常ファイルの `$(<file)` は、読み始めた後にファイルが伸びる場合に備えてEOFまで確認し、FIFOへの置き換わりにも対応する。小さなファイル500回の費用を同じ操作のCプログラムとも比較した。

## Compiling patterns, reading here strings and resolving physical paths / パターンの再利用・入力・物理パス

A pattern applied to an array can share its compiled representation across elements. For a static right operand of `[[ == ]]`, the cache also needs the active character and collation locale and the setting of `globasciiranges`. Compare the same function with a freshly expanded pattern after changing `LC_ALL` twice. Extended matching must accept both simple ASCII member lists and general bracket expressions. The former crashed in `GLOBIGNORE='tree/[ab]'` and in case-insensitive extended patterns. A member mask avoids allocation for simple lists. Turkish case folding uses the general representation because ASCII I can fold to a non-ASCII character.

An in-process command substitution can evaluate a helper that binds ordinary scalar locals, selects a branch using a fixed case pattern or a string test, and prints a result. Expand arguments in the caller and resolve builtin overrides in the callee. Use a child when traps, tracing, special variables or side effects can expose the difference. Time normal nvm initialization separately to include selection of an installed Node version.

Short `read` and `mapfile` here inputs can use the expanded bytes directly. With three standard descriptors open, `ulimit -n 4` leaves one free slot and the redirection must fail. With a limit of five it succeeds. Callbacks, other input descriptors and complex assignment targets use the installed redirection. For counted reads from a file, validate a whole UTF-8 character before finishing and leave the next byte available to another reader.

macOS physical `pwd` can ask the kernel for the path of the current directory using `ATTR_CMN_FULLPATH`. Validate the returned name against the current directory's device and inode and fall back to `getcwd` if lookup or validation fails. Probing an executable's access rights with the same attribute API was slower than the existing checks on M1. The appropriate query depends on the information the command needs. [Apple attribute API](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/getattrlist.2.html) · [Release measurements](benchmarks.md#expansion-command-review)

配列全体でパターンを再利用し、`[[ ]]` ではロケールや範囲照合の設定が変わればコンパイルし直す。単純な `[ab]` も、パスの除外・大文字小文字を無視する照合の両方で試す。コマンド置換の子を省けるのは、引数・ローカル変数・選んだ分岐の出力まで、副作用とシェル状態を確認できた場合に限る。nvm の初期化時間は実物で測る。

ヒアストリングのバイト列を直接読める場合でも、FD 上限に達したときの失敗は観測できる。短い入力ではパイプ作成を残し、書き込みと標準入力の差し替えを省く。macOS の物理パスはカーネルから取得し、デバイス番号・inode の一致を確認する。リネーム、元の名前の再利用、作業ディレクトリの削除を回帰試験に含めた。 [実測と再現方法](benchmarks.md#expansion-command-review)

## Read-only command substitutions and sourced functions / コマンド置換と関数定義の読み込み

Before eliminating a substitution child, validate both the shell expansion and the values it will read. Arithmetic can recursively interpret a variable's contents, so a name in a read-only expression must resolve to a stored decimal scalar. Subscripts, namerefs, assignments and process-sensitive variables need the normal child. Expand a helper's arguments with the caller's positional parameters, install the callee's arguments for its single builtin, then restore the caller even if expansion fails. A validated list handles an expansion error in place so a diagnostic already written by an earlier builtin appears once.

A descriptor obtained by duplicating an open file shares its file status flags with every other duplicate. An external program changing `O_NONBLOCK` on its redirected stdout demonstrates why caching a private `/dev/null` descriptor changes the next command. The fixed `printf '%s\n' "$*" 2>/dev/null` capture opens and checks the device for each invocation. This formatter only writes stdout, which the capture already owns.

For sourced files, share at most 8 KiB between adjacent multi-line definitions after the regular parser verifies each statement is an unconditional function declaration. A one-command wrapper retains its cheaper literal parser. This avoids reading across commands that change shell options or aliases.

ソースするファイルに関数定義が続く場合は、最大8 KiBをまとめて通常のパーサーで検証する。先頭からすべて独立した関数定義と確認した区間だけを使う。これで行番号や定義時の構文エラーを保ち、シェル設定を変えるコマンドをまたがずに、入力走査とパーサー初期化を減らせる。対話中、トラップ、トレース、エイリアス展開が有効な経路は従来の単位で読む。

コマンド置換では、算術式自体に代入がなくても、変数の中身が `i++` なら副作用がある。引数を呼び出し元の位置引数で展開し、関数本体を評価する間だけ差し替える。`/dev/null` のFDは複製先でのフラグ変更が元にも伝わるので、コマンドをまたいで再利用しない。実際の関数呼び出し、nvmの初期化、ソースの読み込みは個別に測る。[Measurements and reproduction / 実測と再現方法](benchmarks.md#capture-parser-review)

## Function names, alias expansion and ordered completion / 関数名・エイリアス展開・補完順

A shell with hundreds of registered functions looks up names for builtins as well as function calls. Hashing the names reduced dispatch time. The function table builds its sorted names on the first listing, reuses them across redefinitions and invalidates them on insertion or removal. Prefix completion uses a binary search in that list. The export table uses shell names for attribute queries and stores each encoded child-environment key with its current value or removal. Check `declare -F`, `set`, `export -fp` and completion after redefining or unsetting a function.

Timing alias hits separately from misses exposed a full table copy for every simple parameter reference. Keep the ordered alias table. Share it for ordinary and braced scalar expansions, and retain a masked table when lexing commands nested in a replacement. The slow path also handles aliases whose syntax continues into the original input. For associative arrays and completion, keep enumeration, ranking ties and first-occurrence ordering independent of the randomized lookup tables. Native timings cover both cold registration and repeated use. [Measurements and commands](benchmarks.md#function-table-review)

関数表は組み込みコマンドの探索にも使う。普段の探索をハッシュ化し、関数一覧は初回だけソートする。追加・削除で一覧を無効にし、同名の再定義では名前と順位を再利用する。エクスポート属性の照会には元の関数名を使い、子プロセスに渡す名前は登録時に生成する。

エイリアスでは名前が一致した場合と一致しない場合の時間を別々に測った。単純な変数展開でも全エイリアス定義をコピーしていたため、通常の参照では表を共有する。入れ子のコマンド置換と、後続の入力に続く不完全な置換は再帰展開を防ぐ。連想配列の列挙順、履歴候補の同点順位、補完候補の初出順はハッシュ表の格納順に依存させない。 [実測結果](benchmarks.md#function-table-review)

## Variable lookup, repeated commands and parsing / 変数探索・繰り返し実行・構文解析

Time session setup separately from the command under test. With 1,000 existing bindings the tree lookup dominated even a two-variable assignment. A randomized hash table keeps lookup time close to the small-session case. The table uses the pure Rust foldhash crate with no transitive dependencies. Listings retain their explicit sort. A prefix scan initially made variable-name completion slower. Caching the keys matching the last prefix lets subsequent queries narrow that set. Keys and visibility track insertion, removal and local scope restoration. Large local declarations also spend time in the per-scope save table. A hash table with a capacity hint removes repeated ordered inserts. Listing locals sorts the keys, and scopes containing special assignments still restore in lexical order.

For borrowed commands, reuse literal and quoted scalar operands and expand other words in order. A later operand may see a change made by an earlier expansion. Numeric array subscripts keep their evaluated index. Existing dense and sparse elements reuse their decimal string capacity. Repeated arithmetic commands cache lexical boundaries for static source. The evaluator still reads live variables, handles side effects in order and checks the active branch. The normal path handles dynamic source, tracing, negative or indirect subscripts, and changes of array shape. Function nesting still reads the live FUNCNEST value, which can be local or a nameref. Trap entry already returns immediately for an empty trap table. Prefix recognition now probes function overrides only for the command and builtin wrappers.

The shell lexer stores an assignment's prefix length. Its token and span buffers already reuse allocations up to 256 entries. A bounded newline sample sizes a fresh buffer for larger inputs. Source locations reuse the last newline index and search again when nested constructs move backwards. An additional ASCII scanner and whitespace coalescing prototype produced essentially unchanged function-source timings, so the release keeps the previous scan loop. The external environment cache still validates observable values, including exported functions and the dynamic BASHOPTS/SHELLOPTS values. A counter on variable-table mutation alone would miss these changes. [Native results and controls](benchmarks.md#deep-core-engine)

変数を0・200・1,000個用意してから同じ処理を計測した。ハッシュ表で変数探索をほぼ一定にできた。変数名補完は最初の試作で遅くなったため、前回の接頭辞に合ったキーを保持し、次の文字入力で候補を絞る。ローカル変数の復元や名前の追加・削除に合わせてキャッシュを破棄する。多数の local 宣言ではスコープ側の保存表にも時間がかかる。ここもハッシュ化し、local の一覧とオプションに影響する変数の復元順を試験した。子プロセスが受け取る環境も個別に検証した。

繰り返し実行では引数に必要な値だけをコピーし、配列算術では評価済みの数値添字を使い回す。算術のキャッシュは静的な式の字句に限り、変数の中身や短絡評価は毎回処理する。関数呼び出し時の FUNCNEST はローカル変数や名前参照も反映する。パーサーの行番号は前回の位置から進め、入れ子で戻る場合も正しい行を引く。ASCII 専用走査の試作では差を再現できなかった。nvmを読み込む実際の初期化も個別に測った。 [実機の条件と結果](benchmarks.md#deep-core-engine)

## November 28 · Reading the last line of a redirected compound / リダイレクト付き終端の先読み

The same token-boundary hint works for `:; } 2>log`, `:; fi 2>log`, `:; done >out` and `: ;; esac 2>&1`. After an unsuccessful inline probe, space further probes geometrically and retain the final candidate. When aliases are inactive and the buffered text has just one possible terminator, search for it in bulk and validate its physical line. A heredoc can contain hundreds of lines resembling a terminator. The parser still decides where a complete statement ends, so the next physical command sees the aliases and options set by that statement. A targeted CPU sample also showed work in the lexer's word reader and the parser's single-operand path. A plain assignment can reuse its token boundaries, reserve space for one assignment and keep the existing AST for runtime evaluation. For `hash`, copying the padded decimal count and path into a reusable row avoided per-entry formatting. Exported-function listings reuse the attributes already looked up during traversal. [Final measurements](benchmarks.md#compound-listings-release)

行の途中にある `}`、`fi`、`done`、`esac` を同じ規則で見つける。ヒアドキュメントなどで候補が続くときは、検証の間隔を広げ、最後の候補も確認する。連続する代入では、字句解析済みの名前と値を活用し、代入1件分の領域を確保すると、Linuxでも処理時間が縮まった。`hash` は各行の文字列整形を減らし、関数一覧では同じ属性の二重検索を省いた。 [実機の比較](benchmarks.md#compound-listings-release)

## November 28 · Reviewing the performance audit after PR #45 / PR #45 後の速度監査

The largest cost in a traced 1,000-line script came from reading the compound command. In `src/input/lookahead.rs`, the terminator hint looks at the beginning and end of a trimmed line. A last line such as `set +x; } 2>/dev/null` puts the brace in the middle. Missing it sends the unit to the incremental reader, which reparses its growing prefix. A prototype also recognized a closing token before a redirection and let the existing parser validate the candidate. A quoted terminator, a heredoc containing a terminator, changes of alias between commands and physical source positions matter here. The effect reproduces with tracing disabled and when sourcing a file.

Associative values can be expanded from the stored table in traversal order. The prototype cached an owned copy of each key after first enumeration. An overwrite reads the current value in the existing order, while adding or removing a key invalidates the order. Quoted `"${m[@]}"` can append complete arguments. For unquoted `${m[@]}`, the same values must still pass through field splitting and pathname expansion. The additional path cut 26.35 ms to 8.33 ms. The checks included empty values, glob characters, Japanese keys, namerefs, subshell mutations, and live `BASH_ALIASES` and `BASH_CMDS`. With 2,049 and 4,097 entries Bash 5.3 grew its hash table. The existing Tonari traversal order differed while the key/value pairs agreed. Under a UTF-8 locale the two also agreed on splitting with `IFS=雪`. Under `LC_ALL=C` Tonari still handles the separator as one Unicode character.

Full listings benefited from checked buffered output even with the existing per-definition formatting. A named operand that fails can interleave a diagnostic with successful output under `2>&1`. Preserve that order and propagate the final flush error. For `trap -p`, distinguish a disposition inherited from the process that launched the shell, an explicit user trap and the shell's automatic ignore of INT/QUIT in a background job. With job control off, `(trap -p INT QUIT) & wait` exposed the automatic ignores on main. A prototype used Tonari's record of which signals it changed. Explicit ignores and signals already ignored on entry remained visible. It agreed with GNU Bash across all four combinations of inherited INT/QUIT in ordinary and POSIX mode. Populate disposition information on demand and invalidate it on changes and fork.

Literal `PS4='+ '` already bypasses the word parser. Caching the syntax of an expandable prefix gave a small improvement for `${LINENO}`. The line number, exit status, parameter values and substitutions must still be evaluated on every trace. [M1 measurements and controls](benchmarks.md#post-45-performance-review)

長い複合コマンドを `:; } 2>/dev/null` と閉じると、先読みが終端を見落とし、行を読むたびに先頭から解析し直す。試作では候補の認識を広げ、引用やヒアドキュメントを含む実際の文の境界は既存パーサーで確定した。連想配列はキーの追加・削除で走査順のキャッシュを破棄し、値の上書きはそのまま反映できる。引用なしの展開はフィールド分割とパス名展開まで通す。一覧出力は最後の書き込み失敗と途中の診断順を確認する。`trap -p` は親から継承した無視とバックグラウンド実行用に設定した無視を区別する。固定の `PS4` はすでに構文解析を省いており、展開を含む場合は構文だけを再利用できる。 [試作の条件・結果](benchmarks.md#post-45-performance-review)

## November 28 · Preserving diagnostic order and measuring pathname matching / 診断の順序とファイル名照合

Keep complete lines visible before a builtin issues an operand diagnostic. Named `declare -p` and `shopt -p` flush the bulk writer on this path. Verbose `type` and `command -V` now deliver pending descriptions before reporting a missing name. Check `{ type printf __absent pwd; } 2>&1`. The missing-name diagnostic belongs between the two descriptions. Function listings, `hash -t` and `complete -p` use line-buffered output. A missing operand of `declare -f` affects the status without issuing a diagnostic. For plain ASCII bracket members in pathnames, test both the full directory expansion and a separate repeated scalar match. The first general matcher trial regressed on a native Xeon. A bitset and a direct check for a member followed by a star reduce work per entry. [Native results](benchmarks.md#listings-expansion-native)

組み込みの正常出力と診断は、`2>&1` でも引数の順に出す。`type` と `command -V` では未定義の名前を報告する前に蓄積した説明を書き出す。`declare -f` で存在しない関数を指定した場合は、診断を追加せず終了値に反映する。角括弧globは最初の試作がLinuxのXeonで旧版を下回った。ASCIIの候補をビット列にまとめ、直後に星印がある場合の照合を短縮した。CPU・OSでコードを分けず、ファイル名列挙とスカラー比較を別に計測した。 [実機計測](benchmarks.md#listings-expansion-native)

## November 27 · Buffered listings, brace products, local bindings and bracket globs / 組み込み一覧・ブレース展開・ローカル変数・glob

On `0bf6aa0`, a checked 8 KiB output buffer substantially reduced writes from `shopt -p` and `export -p`. Flush pending stdout before an operand diagnostic as well as at the end. With `x=ok; declare -p x missing x 2>&1`, both reference shells print a declaration on each side of the diagnostic. Flushing only at the end moved the diagnostic to the front. For indexed arrays, formatting several elements into a reusable chunk also reduced CPU time. The array elements in a saved variable are already reference-counted.

A two-range brace product with literal fragments can prepare inner spellings once and allocate each final word once. A fast path must preserve evaluation order, quoted fragments, pathname expansion and both expansion limits when falling back. Existing tests deliberately preserve a backslash produced by a mixed-case letter range. Local declarations can reuse the result of a failed binding lookup. When a fresh local has already been assigned a scope, only older scopes can hold an outer local of that name. A temporary scope created by a prefixed `eval` still requires name-dependent resolution. Ten and eighty locals per call gave different results against GNU Bash.

A directory expansion reuses a compiled pattern for hundreds of names. A scalar `[[ $v == file_0[56]*.txt ]]` can construct a matcher for one value each time. Restricting the simple ASCII bracket-list change to pathname expansion preserved scalar performance. The timing and write counts are from experimental M1 builds. [Native measurements and controls](benchmarks.md#remaining-audit-review)

一覧表示は末尾に加え、無効な引数の診断を出す直前にもバッファを書き出すと、`2>&1` の出力順と書き込み失敗時の終了値を保てる。数値添字の配列は整形した要素をまとめて書くとさらに速くなる。リテラルと二つの範囲から成るブレース展開では内側の表記を再利用できる。ローカル変数は既存の探索結果を再利用できるが、一時スコープの名前解決は変数ごとに決まる。単純な角括弧パターンのコンパイルは、同じパターンで多数のファイル名を照合する場合に効果があった。`[[ … ]]` まで同時に切り替えると遅くなった。 [計測条件と結果](benchmarks.md#remaining-audit-review)

## November 27 · Shipping the command cache and builtin writer / 補完キャッシュと書き込みエラー

Store command names from successful PATH directory reads in a bounded byte buffer with offsets grouped by first byte. A cold query can still stop early or echo queued input. Cache only complete listings and keep explicit candidate listings in their original order. Match permissions, symlink targets and `EXECIGNORE` against the live candidate. On this Mac a full sort per directory cost more on the first Tab than first-byte buckets. The history picker can skip cached ASCII-only blocks after it has found a record boundary when any required search fragment contains Unicode. [Native PTY results](benchmarks.md#priority-implementation)

初回Tabで列挙した名前をまとめて保持し、先頭バイトで候補を絞る。パス、ディレクトリの識別子、更新・変更時刻を照合する。途中で打ち切った列挙や読み取りエラーはキャッシュしない。組み込みの出力は書き込み時にOSのエラーを返し、出力が空の操作は成功する。`printf` と `umask` は完成したバイト列をまとめて書く。関数の定義元は `BASH_ARGV0` が変わったときに更新する。行番号の索引は入れ子の置換を含みうる複数行の入力で作る。PATHの候補用バッファは長い名前にも対応し、macOSで実行モードビットのないACL付きファイルを飛ばして次の候補を選ぶ。 [Behavior witnesses](compatibility.md#builtin-output-and-acl)

## November 27 · Completion, shared input and builtin output / 補完・共有入力・組み込みの出力

On `06a998a`, writing to a closed stdout could succeed silently in at least eight builtins. Run `printf '%s' hi >&-` and inspect both the status and stderr. The same failure occurred with `pwd`, `umask`, `hash`, listing a defined `alias`, `dirs`, `times` and `declare -p`. GNU Bash 5.3.20 returned 1 with a diagnostic in all eight cases. Tonari already reported an error for the short `printf '%s\n' hi` path. An empty alias listing and `printf -v v '%s' hi` correctly succeeded with stdout closed. A shared output writer must propagate errors on bytes actually written and preserve the success of operations that produce no output.

閉じた標準出力への書き込みで、少なくとも上記8種類が成功を返した。終了ステータスと標準エラーの両方を検証し、同じ組み込みでも表示、変数への代入、出力が空の場合を区別する。

FD の番号から残りの空き数を推定することはできない。上限16で4〜15を継承した子では、出力ファイルを開くとFD 3を取得できたが、標準出力を複製する空きはなかった。`pwd >data` は現行Tonariで終了1となり既存内容を保持し、GNU Bash 5.3.20では終了1でファイルが空になった。先に開くと `O_TRUNC` の副作用は戻せない。また、親子が共有する入力ファイルから子が `read` した直後、親は同じ読み取り位置から次の行を読める。子を組み込みの `kill -STOP $$` で停止し、親が1行読んでから再開すると、両シェルとも子は3行目を受け取った。外部コマンドの起動時だけ巻き戻す方式では、この読み順を保証できない。 [FD-limit regression](../tests/shell.py)

A PATH cache may reuse names while checking candidate permissions and symlink targets on every match. Include directory identity and change time when validating the listing. On this Mac, removing directory read permission left its mtime unchanged and prevented enumeration, while a known entry still resolved. Preserve early exit and input polling on the first scan. For history search, `Window::range` provides a slice of 16 KiB page flags. An all-ASCII span can skip a required non-ASCII term once the picker has advanced to a complete record boundary. Measure the filtered picker through the visible selected row and verify the accepted command. [PTY measurements and parser counts](benchmarks.md#priority-review-06a998a)

未キャッシュのコマンド起動では、候補が存在しなければ `metadata()?` で戻る。追加の `CString` と `access(X_OK)` が必要になるのは通常ファイルまで到達したとき。子に渡す環境も、シェル内での変更がなければ早期に戻る。macOS では実行を許す ACL を設定したモード0600のファイルに `access(X_OK)` が成功しても実行が拒否された。同名の実行可能ファイルを PATH の後方にも置くと、Tonari は先頭を選んで終了126、GNU Bash 5.3.20は後方を実行した。PATH 探索を変える際には、候補なし、実行不可、複数候補を分けて照合する。Linux の通常パイプは容量64 KiB以上128 KiB未満のときだけ拡張する。小さい転送と大きい転送の実機比較は既存の Xeon 記録にある。 [Native Linux pipe comparison](native-2026-11-24/README.md)

## November 27 · Reading history before the first prompt / 初回表示前の履歴読み込み

Keep the 4 MiB history snapshot and its Unicode page index. Read once per bounded chunk and classify completed pages while the bytes are warm. Older searches can use the same index to skip ASCII-only blocks in a partial snapshot. A 256 KiB tail improved startup but increased the time to the first visible search result. The uncached command launch now uses the shell's PATH resolver, which also fixes an inherited-PATH case where `set +h` allowed a program excluded by `EXECIGNORE` to run. [Measurements and reproduction](benchmarks.md#startup-journal-launch)

先読みの上限を 4 MiB に保つと、入力直後の日本語検索に索引を使える。読み込み回数を減らし、履歴全体が収まらない場合にも読み込み済みの索引を利用する。端末のペースト開始通知は、履歴を開く前に送る。Linux の `-i` 指定時は、オプション判定中の端末検査を省き、起動設定実行後に実際の入出力を検査する。 [計測と採否](benchmarks.md#startup-journal-launch)

Linux current-shell substitution can capture output in an unnamed regular file opened with `O_TMPFILE`. It remains seekable, honors descriptor restoration and uses the existing file fallback when the filesystem lacks support. Linux では名前の作成・削除を省ける。Mac では名前付き一時ファイルへの置換で実測が悪化したため、既存の `tmpfile` を使う。 [Capture benchmark](benchmarks.md#startup-journal-launch)

## November 27 · Startup, history and account lookup / 起動と履歴・アカウント照会

On Apple M1, deferring the pre-prompt journal read saved time with a large history but made an immediate reverse search slower. Measure the first visible match and the first typed character along with the prompt before changing prefetch. In a separate comparison, adding only `\u` cost about 1.08 ms on first display. Tonari already caches the effective username. Sharing a passwd lookup with the home and login-shell fallbacks can help when their UIDs match and the session needs multiple fields. The real and effective UIDs can differ. [Measurements and conditions](benchmarks.md#startup-review-0ec497f)

Apple M1 で履歴を描画後に先読みする試作を測ると、表示直後の Ctrl-R と先読み開始に重なったキー入力に待ち時間が移った。また、標準的なプロンプトで初回表示を重くしたのはユーザー名の展開だった。OS の実効ユーザー名はプロセス内で再利用できる。環境変数の `USER` や `LOGNAME` はアカウント名と異なる場合がある。 [計測条件と結果](benchmarks.md#startup-review-0ec497f)

Linux directory completion can start worker threads. The musl release registers the dlmalloc fork handlers once before its first global dlmalloc allocation, as required by version 0.2.14. Moving registration to the first fork after allocation would violate that requirement. Linux でもディレクトリ補完はスレッドを使う。現在のアロケータでは、最初のヒープ確保前に一度だけ fork ハンドラーを登録する。 [Completion workers](../src/complete.rs) · [Fork regression](../tests/allocator_fork.rs) · [dlmalloc 0.2.14](https://docs.rs/crate/dlmalloc/0.2.14/source/src/unix.rs)

## November 27 · Signals between terminal packets / 分割入力とシグナル

During `read -e`, a caught signal can arrive between UTF-8 continuation bytes, during a bound escape sequence, or before the end of a bracketed paste. Preserve what the current operation already consumed and retry it after running the handler. Match a partial end marker against its last five bytes at most. The PTY regression splits a four-byte scalar at every interior boundary and sends a signal at every boundary before the paste end marker completes. It also checks a split custom binding and a quoted character. The key-sequence wait shares the masked readiness check with read and mapfile. A 10-second key-sequence timer yields to a 0.4-second read deadline.

日本語入力やペーストが途中で分割されても、組み込みの `read -e` はハンドラーから戻った後に同じ入力を最後まで受け取る。Apple M1 で256個のキー割り当てを有効にし、31回の中央値を比較した。ASCII の一括入力は修正前1.602 ms、修正後1.596 ms、Bash 5.3.20 は5.188 ms。日本語と絵文字は順に1.551 ms、1.544 ms、4.959 ms。完了後に編集バッファ全体を照合している。 [Editing benchmark](../tools/bench_editing.py)

## November 27 · Interrupting shell input / 読み取り中の中断

At a terminal, an uncaught Ctrl-C in `read`, `read -e`, or `mapfile` discards the remaining commands on the line and sets status 130. A scalar retains its old value. A map retains completed records. An edited read interrupted by a caught signal instead restores the terminal for the handler, supplies the preceding command status and resumes at the editing cursor. A terminating signal runs EXIT cleanup with the preceding status before the process terminates by the original signal.

通常の `mapfile` と EXIT トラップだけを登録した場合は、一括読み込みを維持する。ユーザーのハンドラーが途中で同じ入力を読める場合は、各行の境界とファイル位置を維持する。Apple M1 のシェル起動後の2,000行パイプ・31回の中央値は、EXIT トラップ付きで Tonari 2.40 ms、Bash 5.3.20 は9.22 ms。ユーザー定義の USR1 トラップ付きでは13.85 ms と9.89 ms。Linux x86-64 でも後者は8.08 ms と4.79 ms（41回の中央値）だった。 [Linux native measurements](https://github.com/sanohiro/tonari-shell/actions/runs/45970563878)

## November 27 · Signals during pipe input / パイプ入力中のシグナル

A trap could discard bytes that `read -N` had already removed from a pipe. A 131,072-byte read returned only 125,138 bytes in one reproduction. Consume the buffered prefix before giving the trap access to the descriptor. The regression sends repeated signals during a 512 KiB transfer and compares every output byte.

`mapfile` with an active trap can check the current queued byte count before entering a signal-masked wait. The empty-pipe path still waits atomically, and timed reads keep their deadline. On an Apple M1, 4,096 short records took 21.05 ms before the change and 12.51 ms with the live check (Bash 5.3.20 took 9.00 ms, medians of 21 interleaved samples). A 2.93 ms batch-read trial also consumed valid input after a malformed record. Caching a previous byte count reached 8.78 ms, but a second reader can drain a shared pipe before the next read. The implementation checks the live descriptor.

パイプから既に取得した入力はトラップを実行する前に処理する。期限のある `read` は従来どおり残り時間を使う。コールバックによる追加の読み取り、行数の上限、不正な UTF-8 の直後に続く正常な行は、次の読み手が受け取ったバイト列まで検証した。実機で再計測するには `tools/bench_scripts.py` の `mapfile-trapped-pipe` を指定する。

## November 27 · Validating benchmark output / 測定用プログラムの出力

Clang's analyzer found a possible null log path in the configure clock. Reproduction showed that the child had already run when the helper discovered the unusable log. Validate the destination before spawning, make it close-on-exec and propagate logging errors. The Oils argv and environment controls also need to flush stdout before checking stream errors; a read-only output descriptor previously returned success in both programs. A failed Homebrew prefix query now exits the external suite during setup.

全ソースの再走査で、測定ツール側の失敗も独立に再現した。テストは子の実行、終了コード、ログ内容、出力バイト、書き出し失敗を確認する。 `python3 -m unittest discover -s tests/compat -p test_benchmark_helpers.py`. [Costs and commands / 計測](benchmarks.md#helper-output-audit)

The closing scan inventories 105 Rust files, 65 Python files including the helper regression, 12 shell sources and 5 C helpers. Reproduce the static checks with Clippy on all targets, Ruff (undefined names, control flow and loop-variable capture), ShellCheck, and `clang --analyze` on each C source. The reported Python closures are invoked during their own iteration. On Apple M1 the distribution signal configuration also passed all 69 Rust tests under AddressSanitizer, plus 54 shell/PTY cases in the selected array, pipeline, paste, descriptor and signal groups (one platform skip).

構文解析・展開・算術・配列・履歴・引用・FD の順序・子プロセス・トラップ・パイプ入力を実際の起動経路から比較した。Bash と異なる IFS と umask の判定には専用の期待値を置いた。 [Retained differences / 差異の根拠](compatibility.md#input-and-mode-witnesses--入力とモードの差分)

## November 27 · Interrupted input and closed descriptors / 信号と入力 FD

A caught signal runs its trap during a blocked read. Use the previous command's status for the trap, retain the partial line and the original deadline, and recheck the input descriptor afterwards. An asynchronous trap can read the same descriptor or replace it. mapfile also publishes complete records before such a trap. Check the descriptor on zero-length and timed reads before modifying any destination.

`USR1` を送ってトラップの出力を待ち、それから残りの入力を送る試験を追加した。通常の read、期限付き read、mapfile の全件・件数指定・コールバックを検証できる。FD 1200 の /dev/null も通常の FD と同じく読み取り可能な EOF として扱う。macOS は拡張 fd_set 用の pselect シンボルを使う。 [Measurements / 測定](benchmarks.md#read-descriptor-audit) · [Other audited differences / 仕様との差分](compatibility.md#input-and-mode-witnesses--入力とモードの差分)

## November 27 · Typed loop and option assignments / ループとオプション解析の変数属性

A for-loop over an integer variable evaluates each item in order. A nameref used as a for-loop counter retargets the reference; a select destination writes through it. getopts applies attributes both to its output name and to OPTARG. An arithmetic error stops the current command list before the next item. The loop may reuse the existing scalar buffer after checking its attributes.

通常の for、select、getopts の出力で整数属性の値と副作用を確認した。for の名前参照の付け替えと select の参照先への代入は別々に回帰試験で保護している。 [Measurements / 計測](benchmarks.md#typed-loop-audit)

## November 27 · Attributes on input destinations / 入力先の変数属性

`read -a` and `mapfile` assign integer elements in input order. An expression can read an earlier element or update another variable. An arithmetic error retains the successful prefix and interrupts evaluation of the command list. An unadorned `read` uses the attributes of REPLY. Test the ordinary, limited, origin and callback paths with `python3 tests/shell.py /path/to/tonari -k input` and `-k honors`.

整数配列では先に代入した要素が次の式から見える。通常配列と大文字・小文字変換だけの配列は、コールバックや件数制限がなければまとめて読み込める。 [Native measurements / 実測](benchmarks.md#input-attributes)

## November 27 · Reading large completion replies / 大量の補完候補を受け取る

A shell callback creates COMPREPLY and the editor restores its previous binding after reading the result. If the temporary binding owns a dense array, the interpreter can move its strings straight into the reply. Namerefs, sparse arrays and shared storage keep their ordinary lookup behavior. To preserve declaration order, record first occurrences using borrowed strings and compact the owned list once.

シェル関数が返す候補10,000件に重複313件を加え、Tab から共通部分が表示されるまでを測定した。全画面を再描画して編集中の行を照合し、密な配列・疎な配列の候補順と COMPREPLY の復元も回帰試験に追加した。 [Benchmark and full audit / 実測と監査全体](benchmarks.md#static-audit-final) · [Evaluation of the ten proposals / 候補10件の採否](compatibility/runtime-audit-v3.md#final-shortlist)

## November 27 · Reference slices and locale storage / 名前参照とロケール文字列

Resolve a nameref before selecting the stored array. For a negative offset, add one to the offset before adding the greatest occupied index. This stays within range even at INT64_MAX. Numeric fallback indices can be searched directly. At indices 9223372036854775806 and 9223372036854775807, a slice from -1 now returns the last element through both names. GNU Bash 5.3.20 drops that slice despite documenting offsets relative to the largest index plus one. The witness also exercises a prefixed assignment. [GNU Bash parameter expansion](https://www.gnu.org/software/bash/manual/bash.html#Shell-Parameter-Expansion)

日付文字列は長い順に共有テーブルへ収録し、ビルド時に開始位置と長さを決める。同じ長さでは元の ID 順にして再現性を保つ。6,256個すべての文字列、各ロケールの列・リスト、数値形式を旧テーブルと照合した。起動時の展開処理は不要。 [Ten proposals / 10項目の評価](compatibility/runtime-audit-v3.md#final-shortlist) · [Native benchmarks / 実測](benchmarks.md#shortlist-and-references)

## November 27 · Array ranges and key order / 配列の範囲とキー順序

The last pass also inventoried 365 formatting, vector, output and related macro calls across 105 Rust files. Of these, 168 occurred inside a loop or closure. It followed a formatting call from slice expansion back to the array storage. A three-element slice used to serialize every occupied numeric index, parse it, construct subscript strings, and look up the requested values. Dense arrays and mapfile records can address the requested interval directly. Sparse arrays seek to its first occupied index in their ordered map. Standalone quoted index fields can write the decimal keys directly into the argument list. Associative iteration computes the Bash bucket and insertion-order sort key once per entry.

配列の生成を計測区間の前に済ませ、全出力・終了状態を検証した。1,152パターンで従来版と同じ結果になり、うち1,146件は Bash 5.3.20 とも一致した。残る6件はいずれも長さ0の連想配列スライスで、Tonari は空の結果を返す。Bash のマニュアルは連想配列のスライスを未定義としている。添字付き配列、負のオフセット、空要素、名前参照、mapfile、PIPESTATUS の回帰試験は `test_slices_of_dense_sparse_and_mapfile_arrays` で実行できる。 [GNU Bash parameter expansion](https://www.gnu.org/software/bash/manual/bash.html#Shell-Parameter-Expansion) · [Measurements / 計測](benchmarks.md#array-static-audit)

## November 27 · Full-source performance review / 全ソースの速度調査

Scanned all 105 tracked Rust files, including the locale generator and allocator test. The syntax-tree walk associated candidate calls with their containing function and loop or closure. The first pass flagged 1,800 sites for allocation, copying, search and OS calls. The review also parsed all 64 Python drivers, syntax-checked 12 shell scripts/fixtures and five C helpers, and inspected the CI definitions, Dockerfile and compiler timing patch. Build and test work does not run in the installed shell. A separate ASCII mask compiler for bracket tokens changed an M1 median from 0.546 to 0.506 ms while p95 went from 0.633 to 0.680 ms. The shipped code reuses the existing range and locale rules.

| Production path | Finding and decision |
|---|---|
| Process execution and session state | Pack external arguments, index sparse environment names and reuse the decimal assignment buffer. Compare short and wide commands, masking of inherited variables and command-local overrides. |
| Expansion, parsing and evaluation | Bound endpoints for fixed-width patterns. Variable-width globs and extended groups still need their matcher. Literal case patterns are already compiled, and dynamic case words can expand differently on successive iterations. |
| Completion and editing | Match ordered literal lists without generating and sorting all candidates on a prefix-only Tab. Validate the live IFS, word boundaries and actual displayed edit. Explicit candidate lists keep first-occurrence order. |
| History | A deep page used to check each matching input line against all earlier hits. After 32 distinct hits the picker shares strings between the ordered results and a hash set. The first pages keep the linear check. Rewinding discards both the previous matches and their index. |
| Directory traversal and I/O | Default file completion uses directory entry types where available. Symlinks and unknown types need metadata. Sorting by file attributes already caches its keys. Child file actions and pipe ends have stage-specific ownership. |
| Startup, jobs, traps and remaining builtins | Preserve lazy initialization, individual child statuses and signal masks. Distinguish searches in bounded option tables and allocation in error/reporting paths from repeated work during normal command execution. |

宣言順を保つ補完では、通常の Tab は入力中の接頭辞に一致する単語だけを参照する。カスタム IFS と候補一覧の順序も検証した。履歴は先頭32件まで従来どおり順番に比較し、深い位置までたどったときだけ重複判定用の索引を作る。

各マージ後にもう一度走査し、変更前・変更後・Bash を同じ入力で比較した。マクロ展開後のコードや OS 内部のコストは構文木の件数から判断できないため、Clippy、リリースビルド、PTY、Bash 差分試験と実機計測を併用した。 [Completion and history / 補完と履歴](benchmarks.md#picker-static-audit) · [Pattern expansion / 変数展開](benchmarks.md#bounded-parameter-globs) · [Process environment / 環境変数](benchmarks.md#sparse-environment) · [Process arguments / 引数](benchmarks.md#packed-argv)

## November 27 · Fixed-width parameter patterns / 固定長パターンの変数展開

A star-free ASCII pattern made of literals, question marks, escapes and ordinary bracket expressions has one possible width on ASCII text. On UTF-8 input the same number bounds the scalar endpoints worth trying, including in a byte locale. Keep locale-aware bracket matching and use the general matcher for extended groups, collating symbols and equivalence classes. The trim and substitution paths share this width calculation.

疑問符や文字クラスをつないだパターンで、入力の末尾からすべての長さを試していた。ASCII では候補を一つに絞り、日本語・絵文字では UTF-8 境界を保持する。34種類の入力、53種類のパターン、8演算を2ロケール・3設定で旧版と照合した。Bash と共有する期待値は `test_fixed_width_parameter_patterns` に収録した。 入力中の末尾に未エスケープのバックスラッシュがあるパターンは従来の経路を使う。この境界は POSIX.1-2024 の 2.14.1 で未規定。今回の照合で見た既存の Bash との差はこの入力と、C ロケールでの非 ASCII 文字に限られた。 [POSIX shell patterns](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_14_01) · [Measurements / 計測](benchmarks.md#bounded-parameter-globs)

## November 27 · Private variables and process environments / 子プロセスに渡す変数

Comparing cached child environments used to visit every shell binding. Only exported variables and bindings masking inherited names can affect the variable delta. An index can narrow that scan when few of the bindings qualify. Read current values, option strings, exported functions and command-prefix assignments for each launch. Small and densely exported tables use direct iteration.

整数の更新は pure Rust の `itoa` で既存の文字列へ書き戻す。追加の推移依存はなく、配布バイナリの動的リンク先も増えなかった。8,192 個のシェル内変数を先に作成し、子プロセスが実際に受け取った値を検証してから時間を比較する。属性変更、ローカル変数の復元、継承値のマスク、`set -a` は `test_child_environment_with_many_private_variables` で確認する。 [Measurements / 計測](benchmarks.md#sparse-environment)

### November 29 · The executable path in the child environment / 子プロセスに渡す実行パス

An external program reads its selected invocation path from the environment variable `_`. For example, `PATH=:/usr/bin:/bin probe _` with a local `probe` symlink to `/usr/bin/printenv` prints `./probe`. The parent still reads the last argument through `$_`. Preserve the export cache across launches by reserving one pointer for the path. A script entered after ENOEXEC also needs that path in its fresh interpreter. Explicit `exec` uses its prepared environment, including any command prefix or `-c` request. [Shell regression](../tests/shell.py) · [M1 measurements](benchmarks.md#external-command-underscore)

外部コマンドの環境変数 `_` には、シェルが実際に選んだパスを渡す。PATH 検索で見つけたシンボリックリンク、パイプ、非同期起動、シバンのないスクリプトでも同じ規則を使う。親シェルの `$_` からは直前の最後の引数が読める。環境のポインタ配列を再利用し、起動パスの項目だけを差し替える。

## November 27 · Passing arguments to external programs / 外部コマンドの引数

External commands used to allocate a C string for every argument. Keep the program and an optional `exec -a` name separately and pack subsequent strings, including empty arguments, into one buffer. Construct pointers after the buffer is complete. Executable text files without shebangs re-enter Tonari with the same boundaries.

4,098引数を12回渡し、最後の出力をバイト単位で照合する。Linux 実機では改善し、M1 の経過時間は同水準だった。M1 の別計測では 4,096 引数の `/usr/bin/true` の親側サンプル1,030件中810件がカーネルの `__posix_spawn` 内にあった。 [Measurements / 計測](benchmarks.md#packed-argv)

## November 27 · Readline sequence starts and editing / 入力とキーバインド

The editor only asks whether a byte starts a custom binding while it collects a burst of committed text. Keep that answer with the copy-on-write binding table, using 32 bytes per configured keymap. Removed bindings still mask defaults. The full sequence lookup handles exact bindings and longer matches. Normal editing and completion previews share the rules for ordinary bytes and for overwriting UTF-8 text. The shell keeps the first unconsumed control key for the foreground reader. Run `python3 tools/bench_editing.py --binding-bursts target/release/tonari` from the repository root with a release build.

256個の独自キーを登録し、通常入力と日本語入力の末尾が表示された時刻を PTY で測る。測定後は `READLINE_LINE` で全バッファも照合する。長い入力の書き込みと画面出力の読み出しは並行させる。macOS の PTY では両側が同時に書き込み待ちになる場合がある。リリース版のビルド後、リポジトリのルートで `python3 tools/bench_editing.py --binding-bursts target/release/tonari` を実行する。 [Measurements / 計測](benchmarks.md#editor-binding-starts)

## November 27 · Forking a shell child / シェル子プロセスの初期状態

A child that continues interpreting shell code must reset inherited trap bookkeeping and forget which process substitutions its parent can wait on. `Session::fork_shell` does both before returning in the child. Pipe endpoints, process groups and terminal ownership are specific to the launch site. A successful signal query may fill only the OS-supported portion of the mask, so initialize the entire saved action before querying libc. シェルコードを実行する7か所の fork と、直後に新しいインタプリタを exec する経路には異なる準備が必要になる。名前付き記述子、coproc、捕捉するシグナル、バックグラウンドの wait は `tests/shell.py` と `tests/compat/source_review.py` で検証する。 [Measurements / 計測](benchmarks.md#shell-child-state)

## November 27 · Shell words and source grammar / 語と構文の境界

The lexer finishes one shell word before the surrounding grammar interprets operators or here-document boundaries. Numeric and named descriptor syntax shares one recognition point. Quoted regular expressions, shell patterns and scalar text each retain their own escaping rules when expanding into a caller-owned buffer. Run `cargo test --locked` and `tests/compat/source_review.py` to exercise those boundaries. 関数の先読みと構文解析は同じ関数ヘッダーを判定する。改行位置をスレッドローカルに再利用する案は、複合関数の差が小さく、内容が変化する eval に不利だったため採用しなかった。 [Measurements / 計測](benchmarks.md#word-grammar-readers)

## November 27 · History word boundaries and editor input / 履歴の語境界と入力

Readline groups an adjacent decimal descriptor and at most one `-` with `<&` or `>&`. In `2>&31-suffix`, the final history word is `suffix`. The history designator and Alt-dot now use the same boundary. `test_history_descriptor_word_boundaries` checks word indexes and `test_last_arg_lexical_boundaries` captures the editable buffer in a PTY. 行末への入力と検索語への追記では、デコードした文字列を直接バッファへ書く。通常入力では改行の後を子プロセスが読む場合があるため、端末からの先読み範囲は従来どおり制限する。 [Measurements / 計測](benchmarks.md#history-editor-input)

## November 27 · Declaration targets / 変数宣言と名前参照

The attribute flag, variable name and array contents used by `@A`, `@a`, `@K` and `@k` belong to the same resolved declaration. Looking up the flags through a nameref and then formatting the original binding printed a nameref declaration or lost all array entries. Ordinary arrays can be formatted by reference. Dynamic shell arrays need a current snapshot. 添字付きの要素に独立した宣言属性はなく、配列全体への参照とは結果が異なる。未束縛と循環参照についても引数の個数まで比較した。The differential witness is `nameref-transform`. [Measurements / 計測](benchmarks.md#declaration-transform)

## November 27 · Incremental script input / スクリプトの逐次読み込み

Streamed input and borrowed script text now own the same parse state. Empty input returns zero even when the caller supplied a previous failure status. A recoverable array syntax error updates both the command status and `PIPESTATUS`. File descriptors, history recording and tail execution follow each input source's rules. ファイルと文字列で、引用符、ヒアドキュメント、構文エラー後の状態更新を共通化した。子が標準入力の残りを読めるよう、先読みした FD の位置調整はファイル側で行う。[Measurements / 計測](benchmarks.md#script-read-state)

<a id="shared-shell-rules"></a>

## 2026-11-27 · Sharing shell rules / シェルの判定と責務の整理

Native completion needs decoded words. A Bash completion callback needs the same boundaries and the original quotes and backslashes in `COMP_WORDS`. Both now use the same quote transitions. The regression `completion_scanners_share_quoted_word_boundaries` checks both outputs for empty quotes, an escaped word break, and a pipe inside quotes. The lexer, brace expander, array parser and arithmetic reader also share the ASCII name continuation rule. The grammar at each call site still decides whether a digit can start an operand.

端末モードの復元、キー列の再生、ペーストの読み取りを `editor/input.rs` にまとめた。逆検索の保留中クエリと直近の一致は、検索セッションが所有する。子プロセスの終了・シグナル終了・停止・再開は同じ列挙型で解釈し、ジョブ制御には停止したシグナル番号を渡す。通常の待機は終了ステータスを返し、割り込み可能な待機は既存のシグナルマスクを使用する。端末サイズの取得と、数値・時刻用のロケール名の解釈も各1か所に集約した。全336ロケールに C と未知の名前を加え、素の名前とコードセット付きの計676通りで数値出力が旧版と一致することを確認した。[変更前後のネイティブ実測](benchmarks.md#shared-shell-rules)

<a id="runtime-audit-v3"></a>

## 2026-11-27 · Third runtime audit / 第3回監査

A bounded history can drop an expired entry immediately and move its remaining entries in batches. Check history numbers, timestamp pairs, deletion and file output across more than one compaction. Startup can read imported functions and Bash settings in one environment pass. Copy the few settings needed later, since an external script can reenter the interpreter with a changed environment. Terminal checks made after rc files and input ownership after Enter affect actual shell behavior. [Cases and implementation decisions](compatibility/runtime-audit-v3.md)

満杯の履歴では、追加・削除・保存を複数回の詰め直しにまたがって検証した。リダイレクトでは、未使用 FD の番号が上限未満でも、標準出力を退避するための空きが別にあるとは限らない。切り詰め前に退避用 FD を確保し、短いパスと改行は1回で書く。ロケール表の再配置は全336ロケール、16,081個の文字列を旧データと突き合わせた。端末入力は描画済みのカーソル位置がわかる場合に末尾へ追記できる。通常ファイル、端末の短い操作、CPUを1個に固定した場合も個別に記録した。[実行時間とバイナリサイズ](benchmarks.md#runtime-audit-v3)

<a id="runtime-audit-v2"></a>

## 2026-11-27 · Runtime audit and release diagnostics / 第2回監査と配布版の診断

The second review started from main at `2d81b68`. Across fork paths Tonari now isolates child trap and process-substitution state, and preserves private descriptors when user redirections end. The terminal editor checks for hangup while waiting for programmable completion. Its key tables and printable binding syntax now agree on Meta and control bytes. The review also found a second control-key serialization issue and recursive binary trees for flat conditional chains. Flat `[[ … && … || … ]]` expressions now evaluate and drop iteratively with the original short-circuit and error order. Grouped syntax retains a separate nesting and stack budget. [Decisions and witnesses](compatibility/runtime-audit-v2.md)

子プロセスの開始と終了、FD の退避と復元、対話端末の切断、関数・変数のスコープを通常のシェルの入口から検証した。連続した条件式は反復処理に変更し、短絡評価と展開の順序を保持する。グループの深さには別の上限を設け、既存の生成スクリプトにある 300 段の `if` も動作と所要時間を確認した。[監査記録](compatibility/runtime-audit-v2.md)

The pinned distribution build retains formatted Rust panic messages and omits source coordinates, derived Debug formatting and std backtraces. An isolated panic witness kept its message under 1A. Immediate abort removed it and had no consistent normal-execution advantage in the native comparisons. The earlier November 23 panic-location measurements describe the former profile. Shell diagnostics and script locations use their own formatter. [Build and timing results](benchmarks.md#runtime-audit-v2)

配布版は 1A を採用した。開発時には通常の Cargo ビルドでソース位置も追える。Linux のロケール表は重複レコードをまとめ、文字列のオフセットが 16 ビットに収まることを生成時に検査する。文字が複数のコードポイントに展開される地域名の大文字・小文字変換も維持した。フランス語の複合日時では参照データの古い時刻帯指定も修正し、ペア比較を CI の合否条件にした。追加の共有ライブラリはない。[配布ビルド](../tools/build-release.sh)

## 2026-11-27 · Reviewing the shell core against a moving baseline / シェル内部の再点検

The original review used `f22f1f6`. We checked its findings against `7cf373e`, 82 commits later. The latter already transfers named-FD variables with `Option::take`. We also found another manual parser-line restore in escaped backquotes and stale source locations in the external test probes. Both the PTY path probe and the configure wait probe build against the new module layout.

調査の起点から82コミット進んでいたため、各指摘を現行コードと照合しました。名前付き FD は対応済みでしたが、バッククォート解析にも行番号を手動で戻す処理が残っていました。計測器も移動後の関数を実際に捕捉できることを確認しています。

| Phase | What changed / 主な変更 | Evidence / 確認方法 |
|---|---|---|
| 0 | `complete -p` round-trips all actions. Real signals, nested deadlines, history-limit assignments and mapfile diagnostics each have a single decision point. 補完の再登録、入力期限の復元、履歴上限の再代入、コールバック後のエラー表示を修正。 | Rust unit tests and `tests/shell.py` |
| 1 | Builtins share cluster/value parsing. Nested parser state, signal masks, thread locales and spawn resources have scoped lifetimes. 組み込みごとの引数規則を保ち、共通の読み取りと復元処理を利用。 | `builtin-option-clusters`, `execignore`, `child-trap-wait` |
| 2 | One completion registry defines parsing, generation and printing. History readers share regular-file checks. Forked shell exit, variable assignment effects, builtin names and account lookups have common implementations. 補完の定義、履歴ファイルの読み取り、子プロセスの終了、変数の副作用を集約。 | `registry-roundtrip`, `history-event-words`, `stack-tilde` |
| 3 | Functions borrow parsed loop bodies. Nested input, parameter expansion and operator recognition share parser helpers. ファイルと文字列の入力は解析結果の判定を共用し、ループ本体の反復コピーを削除。 | `borrowed-control-flow`, `current-arithmetic-alias`, `subscript-command-delimiters` |
| 4 | Redirects, process launch, preparation, builtins, AST, job builtins and the interactive loop have separate modules. Editor rendering, history file operations and indirect parameter validation have smaller entry points. 通常の呼び出し経路で検証し、ソース移動後の計測器も修正。 | `tests/compat/source_review.py`, `tools/bench_edit_actions.py`, native external suites |

Several similar operations have observable differences. `echo -z` prints an operand. `printf %b`, ANSI-C shell quotes and Readline inputrc syntax have their own byte and control rules. ERE brackets accept a leading `^` for negation, and glob lists also accept `!`. Keep those grammars explicit. A foreground wait can transfer terminal ownership and a shell-level wait may be interrupted by a trap. They share signal and descriptor primitives while keeping their own interruption semantics. Within the editor, completion preview replays queued bytes and a history picker can continue scanning between keys. The input loop keeps ownership of the terminal and delegates editing and drawing to those components.

似ていても利用者に見える結果が違う箇所では、統合する範囲を絞りました。`echo` の未知のオプションは引数です。シェルのクォート、`printf %b`、inputrc はバックスラッシュの解釈が異なります。ERE と glob のブラケット否定、前景ジョブと `wait` の割り込み、補完と履歴ピッカーのキー処理にも個別の規則があります。編集状態は必要な処理にまとめ、端末の入力所有権と再描画の順序を保ちました。[Native timings and reproduction](benchmarks.md#shell-core-refactoring)

An incomplete plain single quote is a lexer result. Until an apostrophe arrives, reparsing every growing prefix of a quoted startup hook repeats work quadratically. In a regular file, validate each new slice for UTF-8 before deferring the parse. EOF, NUL, alias expansion and edited history text still follow the normal parser rules. For repeated `eval`, two parsed entries up to 16 KiB each cover larger generated functions and conditionals. The entries keep the calling line and syntax options in their keys. Tests change alias expansion after three calls to the same 5 KiB input.

閉じていない単一引用符では、次の行に引用符が現れるまで字句解析を繰り返す必要がない。日本語と絵文字を含む長い入力で、ファイルと `-c` の出力を検査した。終了時の構文エラー、NUL、UTF-8 違反も試験した。編集側では文字や単語の入れ替えで作業用文字列を再利用する。端末試験はキーから描画までを計時し、最後にバッファ全体を読み戻して結果を確かめる。

## 2026-11-27 · Job startup, source locations and history / ジョブ起動・行番号・履歴

On Darwin, assigning the process group after starting a managed external child leaves a race with an immediate stop signal. Set the group in the spawn attributes and let the job table retain that group. A useful regression sends STOP immediately, waits for the stopped status, resumes the child and waits for termination. A separate child stops itself to make the timing comparison reproducible. The default and ignored signal dispositions also need witnesses.

Mac では子の起動後にプロセスグループを設定すると、直後の停止を取りこぼすことがあった。停止状態と最終的な終了状態を別々に待って試験する。行番号を返す単純なコマンド置換は、呼び出し元の行を引き継いで余分なプロセスを省ける。トラップで子の実行を観察できる場合は通常どおり子で実行する。

A timestamped Bash history file can contain complete here-documents. Preserve blank lines inside the entry and read across buffer and UTF-8 boundaries. When measuring history replay, reset the input history for each iteration so the shells emit equivalent work. 履歴の比較では読み込んだ件数だけでなく、空行、再保存したバイト列、再実行後に残るエントリも調べる。[Behavioral evidence](compatibility/bash-source-review/gnu-cases.md) · [Native measurements](benchmarks.md)

A shell variable listing can change the program it inspects if it reads a fresh random number or initializes debugger arguments. Store the last observed dynamic value and format arrays with their indices. The list of inherited variable names can be shared across queries in a session; declarations and unset markers are applied on each query. In history-enabled scripts, a whole literal assignment can use the normal execution path after decoding its single shell word, saving tokenization. 変数一覧では、新しい乱数の生成とデバッガー引数の初期化を避ける。履歴を有効にしたスクリプトも、単独のリテラル代入は引用を解釈してから通常の代入処理へ渡せる。

## GNU regression witnesses and execution scope / GNU 回帰試験と実行スコープ

An explicit exit can run an EXIT trap before a function restores its locals, arguments and redirections. Check the destination file as well as the exit status. For input-only command substitutions, ordinary redirections and the substitution must agree on POSIX splitting and pathname expansion. A quoted stored pathname, or a stored scalar in noninteractive POSIX mode, can be read directly when the existing file and trap checks permit it.

関数内で終了する場合は、トラップが書くファイルと、その時点のローカル変数・位置パラメーターを一緒に試験する。コマンド置換によるファイル読み出しは、同じパスを通常のリダイレクトに渡した場合と照合した。プロセスを省けることは、実際に開くファイルが正しいと確かめた後に実機で計測した。[Cases / 個別判定](compatibility/bash-source-review/gnu-cases.md) · [Timings / 実測](compatibility/bash-source-review/native-case-review.tsv)

## 2026-11-26 · Following stdin, aliases and signals through execution / 入力・エイリアス・シグナルを実行まで追う

A buffered private fd for script input must follow permanent redirection of fd 0 when the script came from stdin. A named script retains its own reader. A signal handler can return from an interrupted function. Its implicit status comes from the interrupted command at that scope, while a function called inside the handler sees its own status. Test function and source nesting and an explicit status operand. Share registered trap text across invocations so a large handler does not require copying its source each time.

TTY の有無だけでは、ジョブ制御で子を別のプロセスグループに入れる必要があるか判断できない。TTY を切り離したセッションで子自身に PGID を調べさせると、オプション一覧を確認するだけでは検出できない退行を再現できた。履歴も、ファイルに書いた内容、端末の編集行、実際に実行したコマンドを別々に確かめる。同一の語で IFS が変わる場合は、引用した配列と位置引数を左から順に展開する。[Source review and measurements / 再現と実測](compatibility/bash-source-review/follow-up.md)

## 2026-11-26 · Bash source review / Bash ソースと実動作の照合

A basename or option in the inventory only establishes the entry point. For a sourced script, pass arguments, run a nested source and examine the caller's positional parameters. For a special array, update the underlying alias or command hash and then read the array in both directions. For Bash 5.3 substitutions, test the bytes written to stdout independently from the returned value, and check scopes, return status and side effects. A sourced or anonymous scope does not count as a named function call for FUNCNEST. [Source map and witnesses](compatibility/bash-source-review/README.md)

コマンド置換の高速化では、副作用を持つ一般のコマンドと、出力だけをメモリへ書ける組み込みを区別した。関数による上書き、リダイレクト、トラップ、変数に書き込む printf 形式があるときは通常の実行経路を通す。補完は最初の Tab で共通部分を返すまでの時間を測り、最後に確定した引数も検査する。FIGNORE の除外だけで全候補のコピーや整列が必要になることはない。[ネイティブ実測](benchmarks.md#gnu-source-review)

A completion callback has two distinct views of an option like --key=value. COMP_WORDS retains the equals sign as its own entry. Readline replaces only the value segment under the default settings. A customized delimiter list can make the entire option one word. The PTY fixture records the callback arguments and executes the completed command, so it detects an incorrect replacement even when the displayed suggestion looks right.

補完では候補の文字列だけを比べると挿入位置の誤りを見逃す。既定の区切り文字では --key= を残して値を置き換え、区切りから等号を外した場合はオプション全体を対象にする。引用符、エスケープ、連続した区切り、ホスト名接頭辞、未設定後の再代入も確認した。単純な引数の列なら通常の入力解析結果を再利用できる。[PTY regression and native timings](benchmarks.md#gnu-source-review)

The lexer recognizes a leading hash using the option in effect when it reads the command. Bash keeps comments active in sourced files even after an interactive session disables them. The eval cache therefore includes the parsing mode in its key. PTY coverage flips the setting around repeated calls to the same eval text and checks the arguments written by each call. When the hash is literal, scanning the following plain text in one span avoids decoding the tag one character at a time. [Workload and raw timings](compatibility/bash-source-review/timings.tsv)

対話中にコメントを無効にすると、行頭や単語先頭のハッシュ記号を通常の文字として渡せる。同じ端末から source したファイル内では引き続きコメントになる。切り替え前に何度も eval した文字列でも、そのときの設定に沿って引数が変わることを端末で確認した。700 個のハッシュタグを渡す試験では、受け取った引数の総数も検査している。[実装と試験の対応表](compatibility/bash-source-review/README.md)

For socket redirection, verify the receiver got the bytes from a builtin, an external command and an open descriptor. For capitalization, transforming just the first character is insufficient because the remaining characters must be lowercased. Reusing the owned ASCII buffer avoids building two temporary strings. サービス名の補完では、ファイルの識別子・変更時刻・サイズと入力した接頭辞がすべて一致するときだけ直前の結果を再利用する。OS のグループ一覧は端末のディレクトリサービスから変わり得るため、実行のたびに取得する。[Implementation and test commands](compatibility/bash-source-review/README.md)

## 2026-11-26 · Indirection, source lines and child status / 間接参照・行番号・子プロセス

A variable containing an indexed array reference must resolve its subscript once. With `$RANDOM` seeded to 1, reading `${!ref}` for `ref=a[RANDOM%2]` selected the correct element but used to advance the generator twice. The next random number was 19566. Resolve the numeric index using the read-only evaluator and carry its decimal result into the parameter operation. Both GNU Bash 5.2.37 and the release now produce odd followed by 10791. Exporting `RANDOM` takes one snapshot that successive child processes inherit. [Shell tests](../tests/shell.py) · [Native measurements](benchmarks.md#shell-scope-timings)

間接参照では、配列添字の妥当性検査と実際の参照で $RANDOM を二度読んでいました。選択される配列要素だけを検査しても発見できません。次の乱数も比較することで、副作用が一度だけ起きたことを確認できます。同じ理由で、条件のトレースには評価済みのオペランドを渡し、表示のためにコマンド置換をもう一度実行しないようにしました。

A compound command may fail while opening its second redirection, before its body runs. Keep the operator's source line, restore the descriptors and invoke ERR on that line. Earlier redirects retain their filesystem effects. Scatter/gather writes allow a forked child to emit a complete diagnostic, including the failed path and OS reason, without allocating or locking stdio. On a physical M1, 600 failing redirections with a real ERR handler fell from 8.65 to 6.32 ms in the interleaved tuning run. [Redirection path](../src/execute.rs) · [Workload](../tools/ci/spec-fix-timings.py)

複合コマンドに複数のリダイレクトがある場合も、失敗した演算子の行で ERR が発火します。先に作成済みのファイルは残り、標準入出力は復元されます。診断を一回の writev にまとめ、通常のファイルを開く経路には新たなシステムコールを加えていません。

An immediate false in the last pipeline stage can close its input before the producer writes. On the M1, the producer in 120 runs of the original Oils background/12 case returned 55 three times and SIGPIPE 117 times in Tonari. Delaying the writer gave 141/1 in both shells. Draining its output before returning false gave 55/1 in both. The regression test also fills the pipe with a writer, so closure has an observable result independent of scheduling. [Behavior witnesses](../tests/shell.py) · [External comparison](compatibility/external-shell/shared-failures.md#shell-behavior)

最後の段が直ちに終了するパイプでは、書き手の終了値はスケジューリングで変わります。書き手が先に完了するケースと、読み手がいなくなり SIGPIPE を受けるケースを直接検証します。子シェルで親ループへの continue が伝播した場合は子が失敗し、子の内部にあるループの continue はそのまま成功します。

Oils alias/40 received a passing grade because it checked only the final array values. Its alias should have produced index zero. The failing command had also produced zero, along with an unexpected diagnostic. Changing the alias to output 2 and checking indices and stderr exposed the difference. In Bash mode an indexed assignment can use aliases active when its subscript expands. POSIX mode preserves names resolved when it read the command. Keep the alias table available only to source-level parsing. The read-only evaluator for indirect array reference data remains separate. [Direct tests](../tests/shell.py) · [Release measurements](benchmarks.md#shipped-shell-timings)

Oils の元の試験は、正しく動いても別の理由で失敗しても添字が 0 になり、配列の値だけが一致しました。添字に 2 を使い、要素番号と標準エラーを確かめる回帰試験を加えています。通常モードと POSIX モードでエイリアスの定義時期を変え、関数定義後にモードを切り替えるケースも確認します。

A successful noninteractive POSIX `wait` can return a child signal status without writing a job notification to stderr. The original yash fixture sends two different signals to stopped-at-FIFO jobs. It checks stdout, status and an empty stderr. The Bash interface also has a job notice for some signals. Track the actual signal separately from an ordinary exit with the same numeric code. A POSIX function name is validated when its definition executes. The repeated-definition shortcut must check it too, since a script can define a function, switch modes and execute the same definition again. [POSIX cases and sources](compatibility/yash-posix-followup/README.md#signal-wait-and-names) · [Tests](../tests/shell.py)

非対話の POSIX モードでは、待ち合わせに成功した子のシグナル通知を標準エラーに書かず、終了状態は呼び出し元へ返します。POSIX モードの記号付き関数名は Bash 5.2 で拒否され、Bash 5.3 では規格が許す拡張として受理されます。Tonari は通常モードで受理し、POSIX モードでは 5.2 と同じ診断を返します。関数名の検証は、定義を読み飛ばした場合、定義が実行された場合、定義後に POSIX モードへ切り替えた場合を個別に確認します。

## 2026-11-26 · Formatting time without changing the process environment / 日時の書式とロケール

The Bash builtin `printf '%(format)T'`, history and the prompt can observe shell bindings for the time zone and display language. Resolve the exported `TZ` and the first nonempty value of `LC_ALL`, `LC_TIME`, and `LANG` at use. Reuse the last zone and locale until either binding changes. `tz-rs` reads TZif files and POSIX zone rules, including historical transitions. A numeric epoch needs no calendar lookup. Numeric log timestamps can write into one output buffer. Tests cross a daylight-saving transition, restore a temporary `TZ`, and compare the shell-start timestamp before and after a delay. [Date and shell tests](../tests/shell.py)

musl accepts named locales but supplies English time strings with its default installation. The Linux release builds its time vocabulary from the pinned `pure-rust-locales` crate. The build helper interns UTF-8 strings and arrays of string IDs, and the binary uses static offsets. It reads only the requested fields. Building the crate's pointer tables directly increased the static ARM64 executable by 512 KiB. The offset tables reduced the increase to 128 KiB in the same build. No locale archive or additional shared library is required. macOS uses the installed system time locale through `strftime_l`. Localized punctuation and composite date conventions can vary with the revision of the locale data. When updating the crate, refresh the sorted `crates/time-locales/names.txt` from the string keys of its `TryFrom<&str> for Locale` implementation. [Packing code](../crates/time-locales/build.rs) · [Measurements](benchmarks.md#calendar-and-expansion)

`TZ` と表示言語を初回に解決し、シェル変数が変わったときにキャッシュを更新します。環境を一時的に書き換えなくても、過去のタイムゾーンと夏時間を扱えます。Linux の静的版では pure Rust クレートの GNU 地域データをビルド時に集約します。日本語の元号、曜日・月名、地域の書式と代替数字を外部プロセスなしで出せます。macOS は OS の地域データを使います。テストでは、地域によって違う書式を個別に比較し、長い結果を切り捨てる Bash の挙動も独立した期待値で検証します。[互換性ガイド](compatibility.md#calendar-and-arguments)

The all-locale check formats 31 fields at three epochs for every bundled locale. Debian 13.7 with locales-all 2.41-12+deb13u5 and GNU Bash 5.2.37 supplied 313 matching UTF-8 references for the 336 entries. All bundled locales returned nonempty weekday, month, date and time fields. Of the 29,109 paired strings, 27,439 matched byte for byte. The 1,670 differences include 1,212 in %c or %Ec (the composite pattern can include a zone name), vocabulary revisions, and Unicode case conversions such as German JÄNNER versus JäNNER under the host Bash. The audit prints both values for every mismatch. It also exposed a formatter bug independent of the data revision. Afar uses %l in its clock format. Implementing the space-padded hour prevents musl from dropping the whole timestamp. [All-locale check](../tools/ci/time-locales.py) · [All 1,670 differing outputs](compatibility/external-shell/locale-date-differences.jsonl.gz)

Debian で比較可能だった 313 ロケール、29,109 個の文字列のうち、27,439 個が一致しました。残った 1,670 個には、地域データの版による綴り・時刻書式の違いと、非 ASCII 文字の大文字化の違いがあります。辞書を同梱する Linux 版と OS の地域データの更新時期は独立しています。検査時に両方の文字列を保存して確認できます。

A formatted history benchmark initially produced 4,000 lines from 2,000 entries. A timestamp marker in a Bash file had been entering Tonari's command list as a separate command. Import the marker with its command, preserve complete multiline entries and consume the timestamp when reading the next entry. When printing a history listing, capture the zone and locale once and write through a buffer. A new terminal session verifies the timestamp stored in the private journal. [Bash history specification](https://www.gnu.org/software/bash/manual/html_node/Bash-History-Facilities.html) · [Timing and fixture](benchmarks.md#calendar-and-expansion)

日時付き履歴は出力内容を確かめてから計測します。今のセッションで生成した履歴だけでは読み込みの誤りを見逃すので、別セッションや以前の形式のファイルから読み戻すテストも用意しました。

For other script paths, preserve word boundaries through parameter defaults and lexical expansion. Existence-only array operators can inspect array metadata, while an expansion that returns the array must preserve individual empty elements and array order. For completion, write a batch of candidate lines through a buffered writer before returning to the editor. This saves one write per match without caching stale directory contents. [End-to-end workloads](../tools/ci/spec-fix-timings.py)

配列では「値があるか」と「全要素を引数として渡す」を別々に計測します。後者では空要素の個数と位置まで検証します。補完結果はまとめて書き出すと、ディレクトリの変更を即座に反映しながら、多数の候補を安く返せます。

## 2026-11-26 · When both shells fail / 両方が失敗した場合の調べ方

In Oils `array-assoc/34`, an obsolete Bash annotation expects an empty map after arithmetic assigns a value to a backslash key. The unqualified assertion requires the key and value to survive. Expand an associative subscript once as shell data, preserve it through arithmetic parsing, then test assignment, read and compound update. Re-parsing the expanded key loses backslashes and can turn other ordinary key characters into syntax. [Regression tests](../tests/shell.py) · [Oils assertion](https://github.com/oils-for-unix/oils/blob/d114978ca467143f171a835cbcbe8ab6ccc009a7/spec/array-assoc.test.sh#L567)

古い Bash の不具合を期待値にした試験では、点数を上げると連想配列のキーが消えてしまう例がありました。採点と実際の値を個別に記録し、バックスラッシュ・角括弧・引用符・日本語・ドル記号を含むキーの値が代入と加算の後も残ることを確認します。[互換性の方針](compatibility.md#intentional-differences)

For cross-platform differences, replay the same case with the same Bash release and utility families, then vary a single dependency for attribution. Darwin bensch status markers, disabled history, GNU/BSD utility output, absolute utility paths and signal numbers all changed observable results. An inherited PATH on the physical Mac resolved literal `x` and `X` to XQuartz. Isolate the fixture's PATH and working tree. A logging stand-in confirms command lookup without starting a graphical application. [Native controls and case findings](compatibility/external-shell/shared-failures.md)

OS 間の差はシェルのコード以外からも生じます。Bash の版と外部ツールを揃えた比較に加え、履歴の有効化、同期用コマンド、外部コマンド名の解決を個別に再現しました。ファイルの内容や終了値も調べ、環境差で説明できないものは実装課題として残します。[ケース別の記録](compatibility/external-shell/shared-failures.tsv.gz)

## 2026-11-26 · Observing terminal input and shell expansion / 対話入力と展開の検証

bensch sets `HISTSIZE=0` in its Bash profile. Its matcher may find text in the editor's redisplay, and pexpect deliberately waits before sending each key. Time at the PTY master measures the first returned byte. For a claim about completed editing, submit the edited variable assignment and verify its expanded value. Repeating an unmodified movement in a bounded batch avoids intermediate writes. A custom binding, a partial escape sequence, and a Right at the end of a suggestion each need their own normal dispatch. [External measurements](benchmarks.md#external-shell-specs)

bensch の Bash プロファイルでは履歴サイズがゼロで、編集中の表示が期待文字列に一致することもあります。履歴は有効にした端末でも測り、行編集は確定後の変数値まで確認します。連続する左右移動はまとめて描画できます。独自割り当て・途中まで届いたエスケープシーケンス・行末での右矢印は通常のキー処理に戻し、子プロセスが読む入力も残します。[試験条件と測定結果](benchmarks.md#external-shell-specs)

Bash expands the right-hand side of an indexed assignment before evaluating the index. Evaluate the index in the live session once so that `a[i++]+=x` updates the selected element and increments `i` once. Retain numerical indices as integers through read and write. At the time, variable-name completion used a lower-bound lookup in the ordered variable map. It visited matching names and applied local shadowing and unset entries to inherited names. [Bash witnesses](../tests/shell.py)

配列代入は右辺を展開してから、現在のシェル状態で添字を一度だけ計算します。`a[i++]+=x` の値の取得と書き込みには同じ数値を使えます。当時の変数名の Tab 補完では、整列済み変数表を接頭辞の位置から走査し、無関係な変数のコピーとソートを省いていました。引用符と波括弧、unset 済みの名前、コマンド固有の補完を実際の端末で検証しました。[Bash との比較試験](../tests/shell.py)


When an Oils script prints an argument list or environment variable through its Python 2 helper, interpreter startup contributes to both shells' elapsed times. Keep the original helper for the compatibility result. A second run substituting one small native helper, with unchanged bytes and status checked for each shell, measures how much the fixture changes the timing. A PTY can likewise return visible bytes before the shell has executed the command. Repeat slow first-byte observations through a verified result and exit status. [Helper comparison](compatibility/external-shell/helpers.tsv.gz) · [Confirmed PTY response](../tools/ci/bensch-response.py)

Oils の引数表示や環境変数表示では、共通の Python 2 の起動がシェル間の時間差を覆います。上流の実測値を保存し、補助プログラムだけを置き換えた試験で両シェルの出力と終了状態を照合します。対話試験でも、最初に返ったバイトとコマンドの実行結果を見分けるため、同じ短い入力を結果が届くまで繰り返し測ります。[実測条件](benchmarks.md#external-shell-specs)

A foreground `read` needs a newline-delimited record when a PTY sends the payload before the editor leaves raw mode. In a Linux PTY, both Bash 5.2.37 and Tonari waited after a queued carriage return and completed after a queued newline. On a physical Mac both delimiters completed. The regression sends Enter for the edit and LF for the data in one write, so any byte consumed past the command boundary still breaks the test. Linux の入力先が切り替わる境界を試すときは、編集を確定する Enter と、次の読み手に渡す行末 LF を区別します。[Foreground-input witness](../tests/shell.py)


## 2026-11-26 · Interpreting shared POSIX failures / 両シェルが失敗した試験の扱い

When deciding whether a fix needs a mode check, run the same script through both entry points and identify the observable result each promises. The assignment and redirection examples in the compatibility guide exercise that decision on the same binary. モード分岐を追加する前に、同じ入力を通常起動と POSIX モードに渡し、どの出力・状態・副作用を守るために分けるのかを確認します。両方の仕様を満たす修正は共通の実行経路に入れます。[Mode selection and bug-fix policy / モード選択と不具合修正の方針](compatibility.md#shell-modes)

A Bash-passing gate catches compatibility regressions. For a shared failure, check the shell specification and read the upstream assertion and its preconditions. The simple-command fixture opened an output file and used it inside a prefix assignment on the same command. POSIX requires the redirect to run first for a regular command. Tests now exercise file and descriptor lifetimes across functions, external commands, pipelines, background jobs and failed opens. 同じ失敗を Bash 互換として見過ごすと、先に作るはずのファイルが読めず、失敗時にも代入側が別のファイルを書いてしまいます。通常の Bash モードと POSIX モードの両方を検証します。[Case review](compatibility/yash-posix-followup/README.md) · [Execution tests](../tests/shell.py)

On Darwin, a temporary directory can inherit a group outside the user's memberships. Verify the mode with stat after setting a set-group-ID test fixture. 実機で `wheel` と `staff` の親ディレクトリに同じ条件を作ると、前者だけ setgid ビットが消えました。シェルのファイル判定と試験データの準備を個別に検証できます。[Observed fixture results](compatibility/yash-posix-followup/remaining-verdicts.tsv)

## 2026-11-26 · Shared input, child status and foreground jobs / 共有入力と子プロセスの状態

A shell reading commands from a regular file on fd 0 shares its offset with children. A physical line assigning a literal or an existing ordinary scalar can use the buffered data through the next assignment. Before a command that could read fd 0, Tonari seeks back over unread bytes. The shortcut falls back on dynamic parameters, command substitution, special bindings, tracing, active traps and jobs. The regression script alternates assignments with a builtin read and an external cat and checks the exact remaining bytes. [Input implementation](../src/input.rs) · [Regression tests](../tests/shell.py) · [Native timings](compatibility/yash-posix-followup/README.md)

非対話のジョブ制御では、呼び出し元と共有するプロセスグループを記憶し、子ジョブが終了・停止したらそこに端末を返す。これで同じ端末から次に起動されるシェルも、停止した子を前面で再開できる。パイプラインの終了状態だけを返す組み込みは、ジョブ制御、シグナルトラップ、リダイレクトなどで子が観測可能になる場合に実際の子を作る。外部プログラムの起動コストは、同じ環境で C から同じプログラムを100回起動し、そのつど終了を待って比較する。[Job control](../src/jobs.rs) · [Native spawn control](../tools/bench_spawn.c)

Use separate Cargo target directories when a PR check builds two revisions with the same package name and version. With a shared target directory, Cargo completed the second build in 0.01 seconds and the check exercised the older executable twice. The full native comparison records executable hashes and the POSIX PR check now builds each checkout into its own directory. 同じソース名と版番号の新旧ビルドを比較するときは、成果物の混在を避けて双方の実行ファイルを確認する。[PR workflow](../.github/workflows/posix-shell.yml)

The prompt previously polled for completed jobs every 50 ms when `set -b` was active. Blocking SIGCHLD before checking the job table and atomically unblocking it during `pselect` removes that polling interval. The same call accepts keyboard input and the existing preview deadline. キー、子の状態変化、入力プレビューの期限を同時に待つため、入力中でも通知用タイマーの一周を待たずに表示を更新できます。 On native Linux x86-64 the median job notice took 50.28 ms before and 0.39 ms after. On macOS arm64 it took 52.36 and 2.00 ms respectively. [PTY measurements](compatibility/yash-posix-followup/notify.tsv)

Closing private input descriptors in the forked interpreter child avoids loading a second shell executable for plain text programs. The parent retains its reader and the child retains user-opened descriptors. `#!` のない実行ファイルでは、標準入力を読むための親シェル内部の記述子が子にも残り、毎回シェルバイナリを実行し直していました。新しいインタープリターに入る子だけが、自分が引き継いだ内部の記述子を閉じます。親が読んでいる位置と、ユーザーが開いた記述子は保たれます。最後に起動したスクリプトのパスを覚えて次の起動方法を変える試作も実測しましたが、M1 の30回起動では採用した実装に対する改善を再現できませんでした。[Regression](../tests/shell.py) · [Native comparison](compatibility/yash-posix-followup/executable-text.tsv)

On Darwin, the parent and child both assign the foreground process group after a fork. Occasionally the child received EPERM and exited before executing its subshell. In 19 of 150,000 C control forks the child still saw its old group at the first check. Tonari checks membership after EPERM and can retry creation of its own group. Successful calls still use one syscall. A unit test uses a session leader to exercise both matching and mismatching groups. 修正後は、実機で元のシグナル処理を15,000回反復し、子が毎回コマンドを実行することを確認しました。[Native POSIX result](compatibility/yash-posix-followup/README.md) · [Job setup](../src/jobs.rs)

Two macOS fixtures changed PATH before repeatedly invoking executable text files. The forked interpreter now carries the exported search path and working directory into the new script session. 子に渡す PATH、PWD、OLDPWD の変更と削除を反映し、親シェルの環境を維持します。[Working directory cases](compatibility/yash-posix-followup/working-directory-scripts.tsv) · [Native path comparison](compatibility/yash-posix-followup/script-search-path.tsv)

The set builtin groups its option listing into a single buffer and checks the final flush for errors. オプション一覧1,000組の出力を測定し、シェルスクリプトとして読み戻す負荷も別に計測しました。[Option reports](compatibility/yash-posix-followup/option-reports.tsv)

## 2026-11-25 · Running the same POSIX shell tests under two interpreters / 同じ sh 試験から分かったこと

Use a symlink called `sh` for both executables. The original invocation basename selects startup behavior even when `-c` sets a different `$0`. An interactive `sh` reads `ENV` and then enters POSIX mode. A noninteractive `sh` expands aliases from earlier complete commands and retains assignment prefixes on special builtins. Running the original upstream scripts exposed failures that small standalone language probes had missed. [Bash startup semantics](https://www.gnu.org/software/bash/manual/html_node/Bash-Startup-Files.html) · [Regression witnesses](../tests/shell.py) · [Case results](compatibility/yash-posix/README.md)

対話シェルがリダイレクトされた入力をまとめて消費すると、次の行を子の `read` が読めません。通常ファイルではまとめて読んで改行の直後までオフセットを戻し、シークできない共有入力では読み過ぎを防ぎます。端末のフォアグラウンドを子に譲った後で端末モードを書き換えると `SIGTTOU` が親シェルを停止させるため、両操作が終わるまでこのシグナルをブロックします。停止した子を `fg` で再開する元の上流試験で修正を確認しました。[ジョブ制御](../src/jobs.rs) · [端末入力](../src/main.rs)

Repeated alias expansion previously moved the remaining token queue and retained a full version of the compound source per substituted command. The parser now prepends only replacement tokens, appends rewritten source and token offsets to a prefix, shares the untouched suffix and saves each command's own text for diagnostics and `BASH_COMMAND`. If alias expansion changes byte offsets, lookahead falls back to physical line reads when it overshoots the first command. On the M1, a 3,000-alias group dropped from 92.554 to 8.517 ms. Bash took 14.122 ms. この差は起動1回だけの小さなテストには現れず、同じシェルで展開回数を増やして発見できました。[Per-workload measurements](benchmarks.md#yash-posix)

## 2026-11-25 · Here-documents in the real GNU Hello build / configure が外部コマンドに渡す入力

On an M1, the distributed GNU Hello 2.12.2 configure used 261 here-inputs. Tonari created a temporary file for 128 of them, including 514-byte compiler source fragments. Its cutoff was Darwin's 512-byte `PIPE_BUF`. This limit tells writers how large an atomic write is guaranteed. Bash 5.2.37 on this machine supplied up to 65,536 bytes through a pipe. Tonari now attempts a nonblocking write on a fresh pipe for eligible inputs up to 64 KiB. If the write is partial, both ends are private, so it can discard them and deliver the complete input through a file. Consumers see a blocking, read-only descriptor. On the same configure script, all 261 inputs completed without a temporary file. [Paired results and reproduction](benchmarks.md#configure-pairs) · [Pipe implementation](../src/execute/here_input.rs) · [Pipe capacity and atomicity](https://man7.org/linux/man-pages/man7/pipe.7.html) · [Apple write semantics](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/write.2.html)

M1 の実測で、以前の Tonari は 514 バイトの入力でもファイルを作成し、権限を設定し、読み取り用に開き直し、名前を削除していました。変更後は実際にパイプに収まった場合にこの一連の操作を省けます。関数やグループ内で複数のコマンドが入力を共有する場合は、先読みしたバイトを戻せるよう従来のファイル経路を維持します。直接の `read` は区切りが現れ得る位置までを4 KiBずつ読み、後続の読み手が使うバイトを残します。境界付近のデータ、エスケープ、後続の `cat` の出力を Bash と照合しています。[入出力の回帰テスト](../tests/shell.py)

Measure shell-to-child entry and child-to-shell return separately in a running shell. For a full build, time both shells with the same path to the interpreter, a clean build directory, alternating order, a real compiler and the same configuration checks. A separately timed copy records the real compiler and generated tests. Subtract the union of their intervals from the wall time of **that same run**. The remainder includes shell execution, other programs, redirection, instrumentation and scheduling. A slow uninstrumented sample alone cannot identify which interval grew. [Paired benchmark](../tools/ci/configure-pairs.py)

起動計測では子の `main` に入るまでと、子が終了を始めてから親が処理を再開するまでを分けます。ビルド全体では同じ一回の計測の中で、コンパイラ・生成した検査実行ファイルの占める区間と、その外側の差を出します。全体時間だけの過去のサンプルには、後からこの内訳を割り当てられません。[各回の記録](benchmarks.md#configure-pairs)

The process probe passed the executable as `"$1"`. This exposed a difference between capturing a literal executable and capturing the same pathname supplied by a script. On a physical M1, 96 captures of `/usr/bin/printf ok` took 160.50 ms via a quoted positional parameter and 107.25 ms via a literal in the previous build. Recognizing a single quoted absolute pathname reduced the positional case to 107.40 ms. A function of the same name must still run in its own shell scope, and the child exit status and captured bytes must reach the caller. The same rule applies to an ordinary stored scalar containing the pathname. [Capture implementation](../src/subshell.rs) · [Bash behavior tests](../tests/shell.py)

実行パスを引数やローカル変数で渡しても、展開結果が絶対パス1語になると分かる場合は、既存の外部コマンド置換の起動経路が使えます。関数が同名を上書きする場合、その関数が親の変数を書き換えないことをテストしました。フックや引数がサブシェル固有の状態を参照できる場合はその実行環境を保ちます。[実機と CI の比較](benchmarks.md#configure-pairs)

## 2026-11-25 · What the external benchmarks actually exercise / 外部ベンチで計測している処理

ShellSpec sets signal traps to control its workers. An otherwise ordinary captured pipeline therefore took a different path in the harness than in an untrapped shell. An eligible short `echo` or `printf` can now prefill a real pipe, close its writer and launch the external reader directly. The size bound is 512 bytes. The reader still sees a pipe and receives EOF for an empty write. Safe here-documents and here-strings can also feed a captured external command directly. Child-signal traps, inherited tracing and observable shell state retain the execution scope they require. On a physical M1, 120 captured `printf | cut` pipelines with parent traps took 137 ms, down from 213 ms. Repeated here-document and here-string timings were much closer. [Results by case](benchmarks.md#external-case-review) · [Signal and pipe witnesses](../tests/shell.py)

ShellSpec は計時のためにトラップを設定します。この条件でも、小さい組み込み出力を本物のパイプに書いて閉じ、読み手だけを起動できる場合があります。入力が空でも読み手から見える fd の種類と EOF は同じです。CHLD ハンドラや子に引き継ぐトレースなど、子の存在を観測できる条件もテストしました。ヒアドキュメント、ヒアストリング、パイプはそれぞれ別に計測しています。[項目別の実測](benchmarks.md#external-case-review)

An assignment such as `s=$s$x` can reuse the allocation behind an ordinary scalar if expanding the suffix cannot write to the target. A name reference to `a[i++]` reads and changes live shell state, so the evaluator must snapshot the leading value and evaluate that subscript in order. A 40,000-iteration concatenation with an eight-byte suffix took 22 ms versus 316 ms previously on M1. Reading the length of a stored dense, sparse, associative or mapfile-backed array can use its element count directly. A thousand-line mapfile and a repeated 5,000-element count exercise different proportions of parsing, file I/O and counting. [Per-case measurements and controls](benchmarks.md#external-case-review) · [Expansion witnesses](../tests/shell.py)

`s=$s$x` では、後半の展開が s を変更しない場合に領域を再利用できます。たとえば添字に `i++` を持つ名前参照は、値の取得時に i 自体を書き換えるため、展開順を保つ必要があります。配列の件数も、要素を列挙せず、保存形式が持つ件数を使えます。ファイルを読む時間と要素数を調べる時間の比率により、実際の短縮幅は変わります。[実測と対照実験](benchmarks.md#external-case-review)

A standalone unquoted scalar can expand to hundreds of thousands of ordinary arguments. Once expansion is resolved, Tonari checks the IFS and looks for pathname metacharacters in the entire string. For a long plain value with default IFS, it copies each nonempty slice directly into its argument slot. Carriage return, form feed and vertical tab remain data. Quotes, custom separators, pathname patterns and extended glob groups have separate Bash witnesses. [Large word-splitting workload](benchmarks.md#external-case-review) · [Regression tests](../tests/shell.py)

引用なしの変数を10万語に展開する場合、一語ずつグロブ用の状態を作るコストがありました。長い値が単独で展開され、既定 IFS を使い、ファイル名のパターンがなければ、元の文字列から各引数を直接作れます。改行・タブ・スペースだけを区切りとして扱い、CR や改ページ、垂直タブを含むデータも Bash と照合しました。[測定条件](benchmarks.md#external-case-review)

A shell loop that prints nothing can pass a benchmark while returning the wrong data. In the published named-tilde case, the old release repeatedly produced the literal `~root/bin`. An untimed copy now exposes the final value alongside Bash before the unchanged workload is timed. Each shell's own temporary HOME is used when checking `~/sub/dir`. Named-account expansion queries the system account interface with a stack buffer and grows it on ERANGE. This keeps the Linux release a static PIE and the macOS release linked only to libSystem. [Benchmark driver](../tools/bench_external.py) · [Case inventory](external-shell-review.csv)

何も表示しないループは、終了コードだけを見ると誤った結果でも速く見えます。旧版の `~root/bin` もこのケースでした。現在は計時外で最終値を Bash と照合します。`~/sub/dir` については、それぞれの試験用 HOME の下に展開されたかを確かめます。名前付きユーザーのホームは静的 musl または macOS のシステム API から取得します。[検証コード](../tools/bench_external.py)

A short substring of a large scalar exposed two costs. The evaluator copied the entire variable, then counted all UTF-8 characters to locate a positive offset. The new path borrows ordinary scalar storage after evaluating the offset and length, and finds only the requested boundaries. Negative offsets start at the end. A pending assignment, positional parameter, name reference, sparse array or computed shell variable must still read the correct live value. A physical M1 control with 1,800 three-character slices of a roughly 64 Ki-character scalar took 9.86 ms before borrowing and 6.65 ms after borrowing (Bash 326.06 ms). [Measurements and associated controls](benchmarks.md#external-case-review) · [Boundary and binding witnesses](../tests/shell.py)

大きなスカラーの冒頭を数文字取り出す処理で、全文のコピーと全文字数の計算を見つけました。オフセットと長さを評価してから対象を借用し、正の境界は先頭、負の境界は末尾から求めます。文字長の取得も保存値を借用します。関数の呼び出しと再定義では、呼び出し元の引数列をずらす処理と、同じ構文木・同じ出典の関数を登録し直す処理を除きました。後者は M1 の10万回で 18.95 → 15.28 ms でした。[項目別の実装・採否](external-shell-review.md)

A short here-string can take a different launch path depending on whether the parent already knows the executable path. Resolving an uncached external for just that substitution lets the child inherit a real input descriptor and avoids modifying the parent's visible hash table. On the physical M1, 100 captured calls to `cut -c2- <<<abc` took 252.53 → 173.23 ms (Bash 358.58 ms). Named accounts, command misses and filesystem tests cannot reuse results across arbitrary commands without accounting for changes outside the shell. [Command lookup witness](../tests/shell.py) · [Per-case release results](benchmarks.md#external-case-review)

コマンド置換では、親の hash 表にコマンドが登録済みかどうかで実際の起動経路が変わっていました。今回の探索結果は置換の中だけで使い、親から観測できる hash 表のヒット数や登録内容を維持します。PATH 上で先に見つかった実行ファイルを削除した場合も試験しました。[照合試験](../tests/shell.py)

The isolation check for multiple builtins in one substitution treated the letter n anywhere in a printf format containing a percent sign as a possible count assignment. This included the common newline escape following `%s`. Checking the actual conversion removes an unnecessary fork. On a physical M1, the source benchmark `printf-list-newline` dropped from 186.85 to 0.89 ms per 250 substitutions after startup. An actual `%ln` assignment remains visible to the next command inside the substitution and leaves the parent’s variable alone. [Reproduction and timings](benchmarks.md#external-case-review) · [Benchmark scripts](../tools/bench_scripts.py)

複数の組み込みの出力をまとめて取得する際、printf の書式に `%` と文字 `n` が別々に現れるだけで、変数を書き換える可能性ありとみなしていました。書式変換の位置を判定すると、改行を出すだけの `%s\n` で fork する必要がなくなります。実際にバイト数を書き込む書式と、書き込んだ変数を続くコマンドから読む場合も比較しています。[照合試験](../tests/shell.py)

LLVM source coverage and release timing answer different questions. The coverage driver records executed function definitions by original file and source position for each upstream input. A named function in a setup or checkpoint can be counted too, and a forked process using `_exit` does not flush its counters. Inspect the timed body before attributing a speedup. ShellSpec's readiness handshake uses two ordinary HUP signals; a stalled controller can prevent an entire suite from finishing. Running one original sample at a time in a fresh process group permits a bounded restart. [Coverage driver](../tools/ci/trace-external-paths.py) · [Timing driver](../tools/ci/time-shellspec.py)

実行経路の確認はソース位置を記録する診断ビルドで行い、速度は配布バイナリで別に測ります。セットアップや照合用コードもカウンタを通るので、個々の関数の実行回数は待ち時間を表しません。上流の ShellSpec は計時開始前に通常の HUP を2回待ちます。該当サンプルだけを独立したプロセスグループで再試行できるようにし、無応答の試行に所要時間を与えないようにしました。[項目ごとの記録](external-shell-review.csv)

## 2026-11-25 · Where GNU configure spends its time / configure の外部処理を実測する

When building a child's environment, Tonari must hide an inherited name if the script unsets it or removes its export attribute. A local variable that never existed in the process environment requires no such removal. The inherited environment stays fixed for the life of a shell session, so the binding can remember that membership after its first lookup. Each child still receives the export attributes, values, function definitions and temporary assignments in force at its launch. A regression runs real children before and after changes to inherited, local and exported variables. [Bash comparison](../tests/shell.py) · [Native release timings](benchmarks.md#configure-foreground)

親から継承した変数をスクリプトが `unset` や `export -n` した場合、次の子プロセスに渡す環境から取り除く必要があります。一方、スクリプト内で作ったローカル変数の大半は元の環境に存在しません。元の環境に同名の変数があったかを各変数で一度だけ調べるようにしました。関数内のローカル変数、復帰後の値、エクスポート属性を切り替えて子プロセスから確認できます。[回帰テストと実測](benchmarks.md#configure-foreground)

To budget elapsed time, time the release build on the distributed configure script, then use a separate instrumented shell to record the interval between launching each foreground child and receiving its exit status. Use a monotonic clock shared across processes and merge overlapping intervals before summing. An independent check times the compiler and generated programs from a small C launcher. GNU Hello's probes reuse the same source and executable paths, branch on previous results and perform observable filesystem changes. Reordering these commands in a general shell can change the configuration detected by the script. [Foreground wait measurement](../tools/ci/configure-waits.py) · [Independent compiler timer](../tools/ci/configure-clock.c)

配布版の `configure` を通常のリリースバイナリで測り、別の計測用ビルドで、起動した子の終了をシェルが待つ時間を記録しました。複数のシェルプロセスの記録は単調時計で重なりを除いて集計できます。GNU Hello は同じ `conftest.c` と実行ファイルを何度も作り直し、前の検査結果で次の処理を選びます。シェルがここを勝手に並列化すると、別の検査が作った実行ファイルを起動する可能性があります。[実測と再現条件](benchmarks.md#configure-foreground)

## 2026-11-25 · Reading long configure commands and redirecting logs / configure の複合コマンドとログ出力

An incomplete `case` in GNU `config.guess` made the reader parse 25.6 MB of growing prefixes for one 39 kB command. A quoted here-document can resemble another nested header. When lookahead overshoots, the reader now uses the first statement's parser position to locate its physical line and verifies that command on its own before executing it. A regular file can refill a short read window when a growing command crosses a buffer boundary. The Bash witness checks the next line's alias and `LINENO`. An external command can now copy an inherited log descriptor onto stdout or stderr in `posix_spawn`. The redirections still apply in order and keep private shell descriptors inaccessible. [Measurements](benchmarks.md#configure-latency) · [Compatibility tests](../tests/shell.py)

長い `case` を1行ずつ再解析していた箇所を直しました。ヒアドキュメント内の文字が入れ子の開始に見え、先読みしすぎた場合は、パーサーが返した位置から最初のコマンドの行末に戻って確認します。長いコマンドが読み込みバッファをまたぐ場合は必要な分を読み直します。ログ用にシェルが開いた fd 5 などへの出力も、外部コマンドの起動時に直接設定できます。実測ではコンパイラと生成されたテストの占める時間が大きく、スクリプトの解析やリダイレクトの改善が全体に寄与する範囲も測定できました。[測定条件と全体の結果](benchmarks.md#configure-latency)

## 2026-11-25 · What external shell workloads exposed / 外部ベンチで見つかった実装上の差

A repeated `shift` used to move every remaining positional argument. The session now consumes the front of an owning iterator and exposes its remaining slice to expansion, functions and sourced files. Repeated `a+=(word)` used to copy all existing slots. Contiguous elements now stay dense, sparse indices retain their order, and ordinary appends update the existing buffer. A standalone quoted `"${a[@]}"` can copy stored indexed values directly into argv. Empty strings, whitespace and literal wildcard characters each remain one argument. The real array script checks sorting, a sieve, a queue and string processing in the same execution. [Results](benchmarks.md#external-suites)

`shift` は残りの引数を移動せず、先頭を一つ進めます。配列の末尾追加も全要素をコピーせず、連続した添字の配列をそのまま伸ばします。単独の `"${a[@]}"` は、空文字・空白・ワイルドカードを含む各要素を一つの引数として渡せます。ソート・素数のふるい・キューをまとめて使うスクリプトでも出力を照合しました。[実測](benchmarks.md#external-suites)

When every PATH candidate is missing, an ordinary foreground command can return the lookup result immediately. The next invocation searches PATH again. Permission errors, redirections and active traps retain the execution path needed for their effects. The implementation measured here checked stack usage after 128 levels and capped functions at 256. The November 28 evaluation-stack update below supersedes those limits. This lets the Ackermann workload finish with the expected value. [Regression tests](../tests/shell.py)

コマンド検索では、PATH の全候補が存在しないと確認できた場合、その一回の結果を引き継ぎます。次の実行では再検索するので、直前に作られた実行ファイルを発見できます。権限エラー、リダイレクト、シグナルのトラップなどは従来の実行経路で処理します。当時は再帰関数が 128 段を越えるとスタックを確認し、上限を 256 段としていました。11 月 28 日の評価スタック更新でこの制限を変更しました。これで外部ベンチの Ackermann 関数も Bash と同じ結果を返しました。[回帰テスト](../tests/shell.py)

GNU Hello's generated configure script is 834,518 bytes. Ordinary noninteractive script files can now look ahead for a complete compound command in their input buffer. Execution still advances one parsed command at a time so that an earlier command can affect how the next one parses. Syntax-only mode streams short complete statements. When an incomplete compound grows beyond 2 KiB in a bounded in-memory script, one parse can finish the remaining source. An unsuccessful attempt uses incremental diagnostics. [Configure timings and release checks](benchmarks.md#external-suites)

GNU Hello の `configure` では構文チェック、ヘルプ表示、キャッシュなしの構成完了を個別に測りました。構文を確認する場合はまとめて解析でき、実行する場合は直前のコマンドによる設定変更を反映します。構成後には両シェルの `config.h` を比較し、実際にビルドしてテストを走らせます。[測定方法](benchmarks.md#external-suites)

## 2026-11-25 · Everyday shell integrations / 常用ツールを組み合わせた端末

For nvm, time a fresh terminal through the first successful `node --version` and the return of the prompt. Resolve `command -v node` after that measurement to verify that the chosen version came from the test installation. On M1 the unmodified startup script launched dozens of small utilities while selecting the default version. This workload exercises both the script evaluator and pipelines that launch external programs. [Measurements and reproduction](benchmarks.md#tool-hooks)

nvm は通常どおり起動時に読み込み、最初の `node --version` が正しい版を返して次の入力ができるまでを通して測ります。計測後に Node のパスも照合します。M1 では、デフォルトの版を選ぶ間に `awk` や `sed` などの外部コマンドを繰り返し起動しており、スクリプト評価とプロセス起動の両方が実際の待ち時間に含まれます。[実測と再現方法](benchmarks.md#tool-hooks)

Test the keystroke, edit its result and execute the edited line. The previous release could load fzf and run Ctrl-T, but its Ctrl-R widget could not enumerate history. Bash clamps a negative `fc` offset to the oldest entry. Its line editor leaves the cursor at the end of a replacement if the binding supplies a non-decimal position. fzf relies on both behaviors. Read the startup journal suffix on the first history builtin, stream `fc` output in blocks, and trim large history imports in batches. An incomplete journal entry remains available to the next incremental import. The terminal test covers both a running session and 100,000 saved entries. [Terminal benchmark](../tools/bench_tool_hooks.py)

fzf は Ctrl-T が使えていても、Ctrl-R の一覧が空になり、選択後の追加入力が行頭に入ることがありました。Bash と同じく大きな負の履歴番号を先頭に丸め、入力行を置き換えた後のカーソル位置を保持します。履歴は起動時にファイルの範囲を記録し、組み込みが参照した時点で `HISTSIZE` に収まる末尾を読みます。明示的な履歴読み込みでは上限をまとめて適用し、`erasedups` の時は各行の削除順を維持します。[実測と再現方法](benchmarks.md#tool-hooks)

direnv saves the user's interrupt handler on every prompt. A subshell can list the parent's handlers until it changes a trap. Literal `$(trap -p SIGINT)` can produce the same listing in memory. Command substitutions with simple `command` and `builtin` prefixes can also reuse direct capture. VS Code's prompt delimiters are nullary shell functions that print literals. Handle that case without a fork when function tracing and the effective builtin allow it. [Bash witnesses](../tests/shell.py)

Mac の Git 補完では、ブランチを一度 Tab 補完するたびに `git config`、ローカル参照の列挙、リモート参照の列挙、`git remote` が走りました。GitHub CLI では毎回 `gh __complete iss` が走ります。別の端末で作ったブランチや設定変更を次の Tab に反映するため、各コールバックは毎回実行します。VS Code 1.144.0 の独立した拡張機能テストウィンドウでは、シェルに `libexec/tonari/bash` を指定すると統合が自動で有効になり、拡張機能から出力と終了値 17 を取得できました。`bin/tonari` でもコマンドの実行は成功し、自動統合のイベントは発生しませんでした。[統合の計測結果](benchmarks.md#tool-hooks)

## 2026-11-25 · Large initialization scripts and repeated eval / 長い初期化と eval の反復

The previous 8 KiB lookahead worked for the Starship hook, but a 22 KiB function generated by an rcfile fell back to parsing every growing prefix. The in-memory reader can now inspect the rest of the input for the end of one command. Failed scans share a budget of one extra pass over the string. Common nested headers defer attempts at inner terminators. A literal `if` inside a here-document can fool that estimate, so the reader also tries the last deferred terminator. Only the ordinary parser can accept a complete command. Reading the next command after execution preserves alias changes, parser options and the effects of commands preceding a later syntax error. The streamed file reader shares the terminator checks.

For repeated `eval`, a session keeps two recent parses whose source is at most 4 KiB each. The key includes the source, starting line, end-of-input mode and `extglob`. Active alias definitions and text containing `<` use the ordinary parser to preserve alias replacement and read-time warnings. Execution still reads current variables, functions, traps and exit status. A single literal scalar assignment can construct the usual command directly, which also helps generated strings whose value changes on every iteration. [Native measurements and reproduction](benchmarks.md#eval-rc)

以前の 8 KiB の先読みでは、`.bashrc` が生成した 22 KiB の関数を `eval` に渡すと、1 行増えるごとに先頭から解析していました。文字列入力では 1 コマンドの末尾まで先読みし、内側の `fi` などでは再解析を保留します。ヒアドキュメントの中の `if` も考慮し、最後に保留した候補もパーサーで確かめます。次のコマンドは直前の実行結果を反映してから読み取るので、途中で定義するエイリアスや、後続行が構文エラーになる前に起きる副作用も維持します。

繰り返す短い `eval` は構文木を 2 件まで再利用し、変数展開や実行は毎回行います。毎回異なる単純代入は、通常の代入と同じ構文木を直接作ります。空の `eval` に付けた一時変数が外側に残る問題と、不正なオプションをコマンドとして実行してしまう問題も Bash と照合して直しました。[測定値と再現方法](benchmarks.md#eval-rc)

Git completion exposed two misleading brace patterns. Many functions put the opening brace on its own line, and their quoted awk and sed scripts also contain braces. The shell now recognizes the separate function opener and validates candidate shell headers. In-memory input passes the original slice to the parser. Sourced regular files smaller than 128 KiB share that path after a checked positional read. Interactive foreground builtins also skip terminal-mode capture. A child process still receives its job label and terminal state when it launches.

Ubuntu’s bash-completion 2.11-8 puts a backslash and newline between `=~` and its parenthesized regular expression. Removing that continuation before reading the operand preserves its regular-expression context. The package also queries `shopt -q cdable_vars`. With the option enabled, `cd` tries CDPATH and the directory argument before looking up the variable and prints the selected variable value. A sourced syntax error identifies the file and the starting line of the command. [Compatibility witnesses](../tests/shell.py)

Git 補完には、関数名の次の行にある開始波括弧と、引用した awk や sed の波括弧の両方があります。実際のファイルを測定して両者を区別しました。Ubuntu の bash-completion は正規表現の手前をバックスラッシュで改行し、`cdable_vars` の有無も調べます。前者は改行後までパターンの文脈を保ち、後者は実際のディレクトリと CDPATH を優先したうえで変数を引きます。端末状態の取得は子プロセスを起動する経路まで遅らせ、組み込みだけで終わる初期化でも無用なシステムコールを減らしました。[測定と版の比較](benchmarks.md#eval-rc)

## 2026-11-25 · Comparing both sides of a Starship prompt / Starship の待ち時間を両シェルで測る

Starship runs two nested evaluations at startup. Tonari's file reader could recognize a complete multiline function, but the string reader used by `eval` kept parsing each growing prefix. The string reader now tests a bounded lookahead and accepts it only when the parser returns a single complete command. Top-level aliases and options therefore take effect before reading the next command. A one-argument `eval` borrows that argument and retains the calling line number. The Bash witnesses include a quoted closing brace, a here-document with closing tokens, an alias declared in a previous compound command and a later syntax error. On the local Apple M1 the four real function registrations together took about 1 µs. Parsing fell from 1.379 to 0.290 ms, compared with 0.265 ms in Bash. [Implementation and witnesses](../tests/shell.py)

Starship の初期化では `eval` の中からさらに `eval` を実行します。Tonari にはファイル読み込みで関数全体を先読みする処理がありましたが、文字列を評価する際には、物理行が増えるたびに定義の先頭からパースしていました。関数を登録する瞬間と、登録までに関数本体を読み取る時間を別々に測ったことで、この差が分かりました。先読みを採用する条件はパーサーが複合コマンド 1 個の完結を確認できることで、後続のコマンドは、先行するエイリアス定義やオプション変更の実行後に解釈します。[実装と検証](../src/input.rs)

The upstream Bash hook gets the start time through a shell function whose body consists of an external command with literal arguments. A command substitution can launch that executable directly when both the call and its body are plain commands and function scope has no observable effect. The normal interpreter handles traps, argument expansion, assignments and redirections. Measuring the actual executable and then replaying the same init and prompt output with lightweight external processes keeps the cost of argument preparation, process creation, pipes, waiting and terminal output visible in both runs. The executable used for replay exists only in the benchmark's temporary directory. [Official Bash hook](https://github.com/starship/starship/blob/v1.27.0/src/init/starship.bash) · [Release results and phase timings](benchmarks.md#starship-phases)

Enter のたびに、公式フックは開始時刻・終了時刻・プロンプトの 3 回、外部プログラムを起動します。最初の呼び出しは引数のないシェル関数を経由するため、以前の Tonari では直接呼ぶ 2 回目よりも時間がかかりました。関数がリテラル引数の外部コマンド 1 個だけを実行し、スコープやトラップに影響しない場合は、パイプに直接出力する子を起動できます。起動から終了待ちまでの合計にはシェルの仕事も含まれます。同じ表示を返す軽い子に差し替えた対照を設けると、シェルが実際に何 ms 短縮したかを検証できます。[実測と再現手順](benchmarks.md#starship-phases)

The published macOS Starship executable links AppKit even when running its time command. On this M1, linking AppKit into a program that only prints the wall clock increased its median launch-to-output-and-exit time by 2.85 ms. Both shells pay for the dependencies of the executable they launch. Tonari's own release links only libSystem. [Matched executable comparison](benchmarks.md#starship-phases)

macOS 版では、時刻を返すだけの小さな C プログラムに AppKit をリンクすると、同じ処理が 2.90 ms から 5.74 ms になりました。公開版 Starship は時刻取得でも AppKit をロードする実行ファイルを起動します。シェル側の起動準備とは別に、起動対象のリンク構成にも実測できるコストがあります。[条件と数値](benchmarks.md#starship-phases)

## 2026-11-25 · Cost of filtering a rendered prompt / 描画後の改行抽出

The upstream Bash hook uses `${PS1//[!$'\n']}` to preserve just the newlines for integrations that position a right prompt. A single bracket expression normally consumes one character. During global deletion, use the compiled matcher on each UTF-8 character and retain the remainder in place. The previous longest-substring search repeatedly tested longer spans that the pattern could never match. Expressions with explicit collating symbols, equivalence classes or case folding follow the general matcher. Inside an isolated subshell a final function call can pass the opportunity to exec through its body. Keep function scope and check traps at each statement, so a wrapper around an external time command can release its intermediate shell process. [Upstream hook](https://github.com/starship/starship/blob/v1.27.0/src/init/starship.bash)

公式フックは、プロンプトを描いた後で改行だけを取り出します。右プロンプトを表示しない場合にもこの式が通ります。角括弧が1文字にしか一致しない場合に最長の部分文字列を探していたため、長いプロンプトほど Tonari の負担が増えていました。対象文字を1回ずつ判定して削除するように変更しました。また、コマンド置換の最後にシェル関数を呼び、その末尾で外部コマンドを実行する場合、条件がそろえばサブシェル自身をそのコマンドに置き換えます。終了状態、関数のローカル変数、トラップを確認し、公式フックが時刻取得に使う関数にも適用できました。[実測と再現方法](benchmarks.md#starship-filter)

## 2026-11-25 · Running Starship's Bash integration / Starship の Bash 初期化と再描画

Starship 1.27.0's Bash hook counts jobs with `$(jobs -p)` and captures an external renderer with `"${ARGS[@]}"`. When the visible job table is empty, its PID list is already known. A literal executable with quoted stored array arguments can write into the capture pipe directly. Use the subshell when a name reference, command location, exported shell options or other expansion can observe the child context. A ready-made ANSI prompt with only `\[` and `\]` width markers takes a literal rendering path. Once the editor has painted the prompt and has an unobstructed cursor at the end, typing extends the visible line. Mid-line edits and history suggestions can still request a redraw. [Upstream Bash hook](https://github.com/starship/starship/blob/v1.27.0/src/init/starship.bash)

公式の初期化を使った状態で、プロンプトの初回表示、1文字が見えるまで、Enter 後に次のプロンプトが見えるまでを別々に測りました。ジョブがなければ PID 一覧は空と確定します。通常の配列を引数として外部コマンドの出力を受け取る場合も、中間のシェルを省けます。サブシェルの深さを参照する名前参照や、子の設定が外部から見える場合は従来のサブシェルを使います。入力中は色と改行を含むプロンプトを再送せず、候補のない行末なら追加した文字だけを端末に送ります。Git 状態、終了コード、パイプ各段の結果は公式フックが毎回受け取ります。[実機の比較と再現方法](benchmarks.md#starship)

## 2026-11-24 · Undoing edits and recalling the last argument / 一手戻す操作と引数の再利用

Appending to a long line requires only the offset and length of the inserted text to undo it. Store removed bytes for deletes and overwrites. For completion and `bind -x`, discard the common prefix and suffix at UTF-8 character boundaries before recording the inverse edit. Consecutive typing extends one entry. Completions, suggestion acceptance and pastes start their own entries. The editor keeps at most 128 entries and a 4 MiB budget for removed text, allowing one larger deletion as the newest undoable edit. Submitting or abandoning the line drops the entire stack.

前のコマンドに数千個の引数があると、最後の一つのために全トークンを構築するコストが見えてきます。通常の単語列と単純な単一引用符付き末尾は元の文字列を直接切り出し、展開やリダイレクトを含む行はシェルの字句解析器で境界を調べます。履歴から挿入する段階では展開を実行しません。取り消しでは挿入範囲と消えた文字だけを記録します。上限は128手・削除データ4 MiBで、単独でそれを超える削除も直後の一手は取り消せます。編集を終えると破棄します。[Native measurements and reproduction](benchmarks.md#edit-actions)

## 2026-11-24 · Prefix recall and directory navigation / 前方一致履歴とディレクトリ移動

Keep the initial draft and cursor for one run of arrow presses. Remember the indices visited during a nonempty prefix search and where the scan exhausted the history. A change of direction can then pick the previous hit directly. Empty-prefix navigation uses the adjacent index. Editing the line discards the filter. The editor builds the cache only while browsing. After painting a recalled command, it waits up to 1 ms for another key before scanning for a longer suggestion. This lets a terminal on the same CPU display the recalled line promptly. Directory visits store resolved absolute paths and reuse the ordinary `cd` bookkeeping after `chdir`.

前方一致で見つけた行番号をキー操作中だけ覚えておくと、離れた2件の間を往復しても再走査は不要です。候補の表示後は最大1ミリ秒だけ次の入力を待ってから追加の候補を探すと、1 CPU でも端末が先に描画できます。ディレクトリの履歴には、実際に移動した論理絶対パスを保存します。戻る・進むときはそのパスを直接 OS に渡し、通常の `cd` と同じ処理で `PWD`・`OLDPWD` とコマンド検索のキャッシュを更新します。端末から届いたエスケープ列は、現在のキーの判別に必要なバイトだけを読みます。キー列が分割されたときは従来のタイムアウトで続きの到着を待ちます。[Optimization measurements and reproduction](benchmarks.md#navigation)

## 2026-11-24 · Partial suggestions and multi-fragment history / 履歴候補の部分採用と複数語検索

Keep a reference to the record that produced the visible suggestion. Alt-F can then copy a token from that exact command without a second history lookup. Plain arguments have a short path to the next blank. Quoted arguments and substitutions use the shell lexer's source spans without evaluating the command. A history pager can paint the query before I/O, show its first hit immediately, then fill the visible page. It tracks a file offset across pages, checks for pending input between reads, and reuses the validated journal window when available. [Editor implementation](../src/editor/picker.rs) · [Benchmark](benchmarks.md#history-fields)

100万件を先にすべて復号する試作では、入力自体がすぐ見えても候補の表示が遅れました。採用版はジャーナルを末尾から読み、検索語を含み得るブロックだけでコマンド欄とエスケープを照合します。PID やディレクトリ名の一致、未完の末尾行を候補から除きます。1ページ分がそろえば読み取りを止め、さらに古い候補への移動時に再開します。通常のブロックをまたぐ長い記録も端末テストで確認しています。[履歴の実装](../src/history/filter.rs) · [実機計測](benchmarks.md#history-fields)

## 2026-11-24 · Filtering completion candidates and ranking history / 補完候補の絞り込みと履歴の頻度

The second Tab builds a snapshot of candidate names. A filter edit scans only far enough to fill the visible page. Moving down resumes that search, and pasting a query uses the existing bracketed-paste reader. At 1,024 file matches the initial list switches to the same packed byte-prefix sort used by pathname expansion. Ties compare the full UTF-8 names. The editor escapes the chosen word using the same completion options as ordinary Tab. Cancellation restores the original buffer and cursor. PTY tests check the argument the command actually receives, including spaces, emoji, and shell metacharacters. [Picker and tests](../tests/shell.py) · [Release timings](benchmarks.md#completion-picker)

履歴は引数補完を要求された時点で末尾 256 KiB を読みます。同じディレクトリで成功した同一のコマンド行をまとめてから構文を一度解析し、引数の使用回数には該当する履歴行の数を加えます。パスの存在と種類は、その1回の補完中だけ再利用します。頻度が同じときは最近の候補が先です。ファイルの候補が1,024件以上ある場合、既存のファイル名展開用ソートを使って、最初の一覧表示も短縮しました。候補一覧を開いてからは、文字入力や上下移動で履歴やディレクトリを読み直したり、Bash の補完関数を再実行したりする必要がありません。[履歴の実装](../src/history/arguments.rs) · [実機での比較](benchmarks.md#completion-picker)

## 2026-11-24 · Required extensions in pathname expansion / ファイル名展開の必須拡張子

Tonari now extracts a trailing dot and ASCII alphanumeric extension once per pathname component when matching requires case-sensitive `fnmatch`. It rejects directory entries with a different suffix before the general match. Every surviving entry still follows the same matcher, dotfile rules and final sort. The simple `*.log` matcher already checks its suffix directly. Case folding and extended pattern groups use their own matchers. The native Linux measurements confirmed the earlier M1 experiment. [Implementation](../src/pattern.rs) · [Release measurements](benchmarks.md#required-glob-extension)

通常の `?` などを含むパターンでは、拡張子が違う名前を安価に除外できます。2万件のうち5%が一致する展開と一致なしの展開で効果を確認し、Mac と Linux に共通の実装を採用しました。Bash との自動比較には、日本語と絵文字、ドットファイル、大文字小文字、引用した `?`、拡張パターン、ディレクトリ名に適用した場合を含めました。NUL 区切りのファイル名がパイプと `mapfile` を通って空白・タブ・改行ごと復元されることも回帰テストに加えました。[Bash とのテスト](../tests/shell.py) · [試作時の履歴検索比較](benchmarks.md#ripgrep-16-trials)

## 2026-11-24 · What transfers from ripgrep 16 / ripgrep 16 の実装から

At review time ripgrep 16.0.0 was the latest release. Its one subsequent commit updated the Homebrew formula. The globset implementation extracts a required extension from some patterns and checks that before applying its general matcher. A Tonari prototype did the same for the case-sensitive native matcher with a literal ASCII extension. On a local M1 it improved a 5%-matching wildcard expansion in 20,000 files. The effect depended on how many names the cheap check rejected. A simple star plus extension already has a direct matcher. [Upstream comparison](https://github.com/BurntSushi/ripgrep/compare/669cb4c755db20b26c3af3d923c042ae224c7496...4a51093f78bfbef86d89275f4916fd6b6039fe9e) · [Glob strategy selection](https://github.com/BurntSushi/ripgrep/blob/16.0.0/crates/globset/src/glob.rs#L51-L70) · [Tonari measurements](benchmarks.md#ripgrep-16-trials)

ripgrep は正規表現で一致しそうな行と、一致が確定した行を区別します。Tonari の Ctrl-R では履歴に含まれる作業ディレクトリやエスケープ表現にも検索語が現れるため、生バイトのヒットだけでは選べません。通常のコマンド欄で文字列が一致し、エスケープもなければ再照合を省けます。ファイル名の試作でも拡張子は候補の除外にだけ使い、通過した名前は従来のパターンで照合しました。[候補行の確認](https://github.com/BurntSushi/ripgrep/blob/16.0.0/crates/searcher/src/searcher/core.rs#L475-L500) · [Tonari の履歴検索](../src/history.rs)

ripgrep selects a single worker for a single file or sorted output. Its default mmap policy considers mapping at most ten explicitly identified files. The source explains that concurrent truncation can cause SIGBUS. Tonari's shared history can be rewritten by another session. Its bounded, owned buffer can be searched safely across such changes, and the underlying file is rechecked on reuse. Tonari already shares large independent completion directories between up to four workers. The editor polls for queued keys during the scan. [ripgrep thread selection and mmap policy](https://github.com/BurntSushi/ripgrep/blob/16.0.0/crates/core/flags/hiargs.rs#L172-L189) · [Mapping conditions](https://github.com/BurntSushi/ripgrep/blob/16.0.0/crates/core/flags/hiargs.rs#L239-L267) · [History window](../src/history/window.rs) · [Completion](../src/complete.rs)

ripgrep 16 の `--in0=-` はパイプ経由で NUL 区切りのファイル名を受け取ります。公式 arm64 バイナリを使い、空白と改行を含む日本語・英字のパスが、外部コマンド同士のパイプと Tonari の `mapfile -d '' -t` の両方で、Bash と同じバイト列になることを確認しました。通常のパイプでデータを走査するのは両端のプログラムです。シェルが区切りを検索するのは、`mapfile` 自身が読み手になる場合です。[16.0.0 release](https://github.com/BurntSushi/ripgrep/releases/tag/16.0.0) · [NUL-delimited input](https://github.com/BurntSushi/ripgrep/blob/16.0.0/crates/core/flags/hiargs.rs#L1269-L1297)

## 2026-11-24 · File expansion, foreground launch and record I/O / ファイル展開・外部起動・行の読み込み

A directory scan already returns names and entry types, including the information needed for most glob matches. Changing the sort alone shortened the measured named-locale expansion on macOS. For large expansions Tonari samples 128 names in byte order. When most adjacent sample pairs also follow locale order, it orders all indices by a packed byte prefix and merges sorted runs using Rust's adaptive sort. With extensive disorder it sorts directly by Darwin's wide-character collation, using up to four workers for 32,768 or more entries. One CPU takes the serial path. Both algorithms compare the full names with the same byte tie-break. A 100,000-entry expansion uses four prefix bytes and a 32-bit index. Linux can use the same packed keys directly for its UTF-8 byte order. Directory contents are reread on each expansion. [Sorting implementation](../src/pattern/order.rs) · [Rust slice sorting](https://doc.rust-lang.org/std/primitive.slice.html#method.sort_by)

Mac のロケール順と UTF-8 順が違うディレクトリでも、一部の名前は同じ順に並びます。サンプルで順序が近ければ、軽い整数キーで並べてから既存の順序を利用できるソートを使います。大小文字や異なる文字種がランダムに混ざり、サンプルの順序が遠ければ、ロケール比較を直接並列化します。最終比較には従来と同じロケールと同順位時の規則を使います。4,200 件の混在名で出力全体を Bash と比較し、連番10万件でも全件の綴りと順序を照合しました。以前の APFS 計測では名前の列挙は `readdir` が速かったため、今回は列挙後の処理を変更しました。[実測](benchmarks.md#native-glob-launch-io) · [ディレクトリ列挙の比較](https://github.com/romkatv/gitstatus/blob/master/docs/listdir.md)

A job-controlled external executable can get its process group and default job signals during POSIX spawn. On Darwin an immediately foregrounded program starts suspended, the parent consumes the initial stop, transfers the terminal and sends SIGCONT. XNU's initial stop has no signal number. A 150-launch C probe on macOS 27 saw it in every trial. An ordinary job-control wait must only see the program's subsequent states. The shell retains the fork path when it must run child setup or when SIGCONT would remain pending. A PTY witness verifies the child's group and first terminal read. [Job control](../src/jobs.rs) · [XNU spawn implementation](https://github.com/apple-oss-distributions/xnu/blob/main/bsd/kern/kern_exec.c)

ジョブ制御付きの単独外部コマンドでは、OS にプロセスグループの作成とシグナル設定を任せられます。Mac は端末を先に渡してから実行を再開するため、起動直後に標準入力を読むプログラムも正しいグループで動きます。通常の非対話起動の残り時間は、同じ実行ファイルを C から直接起動する対照でも計測できます。[端末とプロセスの測定](benchmarks.md#native-glob-launch-io)

The ripgrep author points to byte-oriented buffered record iteration. The linked Rust forum discussion also describes reusing the record buffer, and the scc author measures filesystem traversal separately from content processing. Tonari's full-stream `mapfile` uses its existing memchr dependency to find delimiters in a reusable 64 KiB buffer. A record crossing a read boundary carries only its unfinished bytes forward. Limited reads and callbacks retain the existing file-offset behavior. [ripgrep 16.0.0 line buffer](https://github.com/BurntSushi/ripgrep/blob/16.0.0/crates/searcher/src/line_buffer.rs) · [Rust forum discussion](https://users.rust-lang.org/t/fast-i-o-in-rust/61714/9) · [scc author's measurements](https://boyter.org/posts/sloc-cloc-code/)

ripgrep の実装と元記事で紹介された手法は、シェルがデータ本体を読む `mapfile` で効果がありました。全件読み込みは64 KiB ごとに区切りを探し、ブロックからはみ出した行だけを一時バッファに残します。外部コマンド同士の通常のパイプではデータを両端のコマンドが直接やり取りします。[元の議論](https://www.reddit.com/r/rust/comments/sr02aj/what_makes_ripgrep_so_fast/) · [ripgrep 作者の解説](https://burntsushi.net/ripgrep/) · [バッファサイズ別の結果](benchmarks.md#native-glob-launch-io)

## 2026-11-24 · First reverse search and startup / 最初の履歴検索と起動

A ready prompt does not imply the same history state in both shells. Bash Readline already has the plain history in memory. Tonari's previous release opened its journal, decoded a recent window and searched older records when the first Ctrl-R arrived. In a fresh PTY, measure both key-to-result and launch-through-result, without giving either shell idle time. Include a failed first search, press Enter and check which command actually ran. An empty search pending ahead of a nonmatching first character previously recalled the last command. [Editor and history benchmarks](../tools/bench_editor_input.py) · [Native results](native-2026-11-24/history-parity.md)

Tonari now keeps up to 4 MiB of raw journal data. It checks for pending input between 256 KiB reads and validates file identity, size, mtime and ctime before using the bytes. A completed append under the journal lock can extend the window. The reverse search checks only candidate records and confirms the decoded command. A fully resident journal also tracks which 16 KiB pages contain non-ASCII bytes. A grouped paste or IME commit that fails as a whole can find the longest matching query prefix by binary search. A journal larger than the window remains searchable to the beginning. [Window](../src/history/window.rs) · [Search](../src/history.rs)

Bash は最初のプロンプトまでに履歴を読み込みます。以前の Tonari は読み込みの一部を最初の Ctrl-R で行っていたため、古い履歴を探すときにその待ち時間が現れました。共有履歴に追記された場合やファイルが置き換わった場合も扱いながら、最初の検索に使える生データを最大 4 MiB 保持するようにしました。起動時に移したコストも分かるよう、入力から表示までと、PTY 起動から表示までを同じ試行で測っています。日本語・ASCII・一致なしのほか、日本語が頻出して検索語の途中まで一致する履歴も検証しています。 [実測と再現条件](native-2026-11-24/history-parity.md)

An executable text file without a shebang reaches the shell only after the kernel reports ENOEXEC. For a plain foreground command in a noninteractive script, a forked child can enter the normal script interpreter with a fresh session. A changed environment, close-on-exec descriptors or shell job/trap state can require exec. Drop the descriptor used to identify the text file before examining the inherited descriptors. Keeping it open always selected exec in the first prototype. A final command may replace the interpreter itself. Timing a loop or appending a status marker hides that execution path. On the local M1, entering a fresh session in the clean process reduced a single final command from 5.121 to 2.298 ms (Bash 3.581 ms). For job-control timing, pair the original short sleeps with a child released by a pipe. This measures a real job listing and wait without making the scheduler's timer part of the requested work. [Script fallback](../src/execute/spawn.rs) · [Job-control benchmark](../tests/compat/job_latency.py)

シバンのない実行ファイルでは、条件が揃えば親を複製した子プロセス内で新しいシェル状態を作り、実行ファイルの再ロードを省けます。継承 FD・引数・SHLVL・終了値もテストしました。ジョブ制御は元の sleep を含む計測を残し、子を FIFO で解放する方法でも終了値・ジョブ一覧・disown を確認しています。 [検証結果](native-2026-11-24/history-parity.md)

When the parent is started with the basename `bash` and PATH contains only system directories, GNU Bash can set `$BASH` to the system shell. On macOS the reference parent was 5.2.37 and the child was 3.2.57. Retain the original invocation for historical comparisons. To measure a specific build starting itself, supply its absolute argv[0] and verify the child executable's identity and version before timing. The median for 16 self-invocations was 45.574 ms with Tonari and 117.142 ms with Bash 5.2.37 on the hosted M1. A local prototype caching Tonari's executable path changed the historical whole-command median from 43.426 to 43.894 ms over 101 samples. The release retains the existing lookup. [Pinned child comparison](https://github.com/sanohiro/tonari-shell/actions/runs/45341792891)

macOS の旧ベンチでは GNU Bash 5.2.37 の子として OS 付属の Bash 3.2.57 が起動していました。比較したいバイナリの絶対パスを親の argv[0] に渡し、子が同じ実行ファイルかつ同じ版であることを確認してから計測すると、実際に選択したシェルを再起動するコストを比較できます。 [元の条件と再測定](native-2026-11-24/history-parity.md)

## 2026-11-24 · Four releases against the same Bash commands / 同じコマンドによる4実装の比較

The previous audit measured 852 platform/feature observations over budget. Freeze their command, fixture, input and iteration count before optimizing. This gives 255 distinct inputs and 764 platform/workload pairs. Each of four implementations ran every pair against the same-host Bash, the previous production revision and three optimization levels. The driver rotates process order, checks the exit status, stdout and stderr of each iteration, then times the shell after startup. Re-run the full compatibility inventory separately to catch new misses. [Frozen inputs](../tests/compat/budget-2026-11-24.jsonl) · [Results and reproduction](native-2026-11-24/replay.md)

Literal redirection words and subshell or function bodies can be reused across loop iterations. File descriptors still have to be opened and closed in the order the script specifies. When an external command receives a small here-document or here-string, Tonari can fill a pipe before calling POSIX spawn. A single bounded write fits in an empty pipe. The child receives the read end. On a local M1, four such external-command batches fell from 25.5–35.9 ms to 17.8–24.6 ms. For executable text without a shebang, the ENOEXEC path can immediately spawn Tonari itself with the original arguments. [Execution](../src/execute.rs) · [Spawn actions](../src/execute/spawn.rs) · [Paired measurements](native-2026-11-24/replay-results.tar.gz)

前回目標を超えた852行は、入力・ファイル・反復数を固定すると255種類のコマンドにまとまります。今回は共通経路を変更した4つの実装とコンパイラ設定を各環境で試しました。たとえばループでは構文木の複製を減らし、小さいヒアドキュメントではパイプを準備して外部コマンドを直接起動します。OS 待ちによる例外は、同じ操作をする C 版と時間を照合できた行に限りました。独立させた変数展開が速い場合でも、利用者が実行するコマンド全体の結果を残しました。 [機能別の実測](native-2026-11-24/replay.md)

A 4 KiB initial history window found very recent matches quickly. A match 300 records back took 0.194/0.220 ms on native Linux x86-64 with 4 KiB and 0.144/0.178 ms with 16 KiB (p50/p95). Linux arm64 showed the same tradeoff. Keep the 16 KiB first window and the 240 KiB older-history scan on all three targets. Moving subshell redirections into the child and caching spawn attributes also gave mixed changes at about the scale of the sample variation. The release keeps the smaller shared implementation. 履歴の最初の読み取りを 4・16・32 KiB で変え、直近20・300・900件と10万件前の一致を比較しました。直近だけを速くすると300件前の検索が遅くなったため、CPU共通の16 KiBを維持しました。 [History trials](https://github.com/sanohiro/tonari-shell/actions/runs/45330644209) · [Spawn trials](https://github.com/sanohiro/tonari-shell/actions/runs/45329995676)

## 2026-11-24 · Repeated shell work, process ownership and history / 反復処理・子プロセス・履歴

A single `-c` timing includes the cost of reaching and leaving the interpreter. For each eligible inventory probe above the two-thirds target, the driver now tries 4, 16 or 128 iterations inside one ready shell. A preflight compares stdout, stderr and the status of **each** iteration with the original Bash observation. A probe that changes its own state and fails this check keeps its single-command timings and an explicit reason. A no-op loop of the same length measures the harness floor. For resource-heavy scripts, the native C controls read the same directories, launch the same utilities or connect the same pipe endpoints. The directory counting control omits sorting and argument storage. [Inventory driver](../tests/compat/bench.py) · [C controls](../tools/bench_spawn.c) · [Native measurements](benchmarks.md#shell-workloads)

A foreground pipeline can write a small, bounded `echo` or `printf` result to a fresh pipe in the parent before launching the consumer. The 512-byte limit fits the minimum POSIX pipe capacity. Launch the ordinary stage when redirections, expansion side effects, traps or job control require it. A background `(list) &` already has its own child. Executing the list in that child both removes a fork and makes its `BASHPID` agree with the parent's `$!`. [Execution](../src/execute.rs) · [PID, status and pipe tests](../tests/shell.py)

Large histories benefit from searching bytes before decoding records. The reverse search skips blocks without the encoded needle, finds each candidate's newline boundaries, decodes only the command field, and checks the requested prefix or substring. Metadata hits and repeated hits inside one record do not advance the history selection. The test spans multiple blocks and covers escaped characters and an empty query. Shell execution also benefits from bounded reuse. Linux's static allocator reuses up to 16 small blocks per size class on each thread. The interpreter can reuse literal builtin arguments in loops while checking the current function table and options. Plain scalar writes reuse their string capacity and check variable attributes on every write. [History search](../src/history.rs) · [Allocator tests](../tests/allocator_fork.rs) · [Bash comparisons](../tests/shell.py)

短い機能の実行時間にはシェルを終了するまでの固定費も含まれます。目標を超えた項目は、反復に適したものを起動済みシェルで4・16・128回実行し、毎回の出力・エラー・終了値が元の Bash の観測と一致することを先に確認します。変数の変更や入力の消費で同じ処理を繰り返せない項目には理由が残ります。外部コマンド、パイプ、ディレクトリ列挙には同じ処理を直接行う C 版を用意しました。C 版と同じ時間になるかは処理ごとに確かめます。

短い組み込み出力だけのパイプでは空のパイプに安全に書ける上限を設け、バックグラウンドの括弧では既に作った子プロセスを使います。履歴検索は一致の可能性がある行だけを復号します。ループ内で使い回すのは変化しない引数で、関数の再定義や変数の属性変更は次の実行に反映します。 [計測条件と結果](benchmarks.md#shell-workloads)

## 2026-11-24 · Reading and replacing function definitions / 関数再定義のコスト

On an Apple M1, sampling the previous release while it sourced a million one-command definitions put 1,066 of 1,293 samples under the file reader in the parser. The lexer grew strings for ordinary words, allocated token buffers per read and built a full command tree for every definition, including bodies replaced before their first call. A loop that repeatedly executed an already parsed definition also cloned its body. These are two different costs. The benchmark covers both, as well as a script that calls every new definition and checks all 2,000 outputs. [Benchmark and native measurements](benchmarks.md#function-redefinitions)

Tonari now shares an immutable function definition and its source location between the syntax tree, the function table and an active call. A running function can replace or unset itself and still finish with its original body and source name. For a single command containing only plain literal words, the parser validates the whole definition and retains the command's source range. The first call constructs the ordinary executable words once. Quoted wrapper arguments use the shell's existing quote parser. Aliases, redirects, compound commands and ambiguous syntax go through the full grammar at definition time. The lexer reuses small token buffers, copies runs of ordinary word bytes together and keeps a static spelling for reserved words until an argument actually needs an owned string. [Parser](../src/parser/wrapper.rs) · [Shell tests](../tests/shell.py)

手元の M1 で単純な関数定義を100万件読み込ませると、旧版ではファイル読み取り中の1,293サンプルのうち1,066件が構文解析でした。未使用のまま置き換えられる関数にも実行用の単語列を作っていました。ループ内では、解析済みの関数本体まで毎回コピーしていました。前者はリテラルだけの単純な本体を初回呼び出し時に一度だけ組み立て、後者は定義とソース位置を共有して削減しました。実行中に自身を再定義・削除するケース、定義時のエイリアス、呼び出し時の変数展開とリダイレクトを Bash と照合しています。

Interning reserved spellings reduced the median for 2,000 multiline definitions on both native Linux CPUs in the trial. Storing a pipeline's first stage inline with `smallvec` yielded a smaller Linux gain and added 16,544 bytes to the M1 trial executable. The release uses the common keyword optimization and retains the existing pipeline representation. 予約語の表現を共有する変更を採用しました。パイプラインの先頭要素をインライン化する試作は Linux での改善が小さく、M1 の実行ファイルが16,544バイト増えたため見送りました。 [Keyword trial](https://github.com/sanohiro/tonari-shell/actions/runs/45304913519) · [Pipeline trial](https://github.com/sanohiro/tonari-shell/actions/runs/45304924360)

## 2026-11-24 · Choosing platform specializations / OS・CPU ごとの実装を選ぶ基準

Use one algorithm and release optimization profile across supported CPUs when the same workload benefits. Test a proposed exception against its common implementation on native hardware, recording the native ISA, CPU model, available cores, binary size, fixture, median and tail latency. A translated binary can validate behavior. The earlier translated x86 directory benchmark ranked the implementations in the opposite order to native AMD. The Linux tests include CPU affinity restricted to one core. [Native experiments](benchmarks.md#native-ci)

対応する CPU で同じ処理が速ければ、実装と配布時の最適化設定を共有します。専用処理を残す判断には、同じデータを使ったネイティブ機での比較を添えます。CPU の機種・使えるコア数・サイズ・中央値・裾の遅延を記録します。変換実行は動作確認に使えます。[再計測の条件と結果](benchmarks.md#native-ci)

For an interruptible directory scan, the first read can determine how long a queued character waits. On the native Xeon, reading 2 KiB first and then 32 KiB reduced the 100,000-file common-prefix Tab and queued-key median from 0.174 to 0.070 ms. On Neoverse-N2 it fell from 0.246 to 0.093 ms. Changing the first read did little for the time to an unambiguous match that required the full directory. A key arriving 1 ms into the scan took 0.058 versus 0.046 ms on Intel, and 0.083 versus 0.060 ms on Arm. POSIX `readdir` gave a similarly fast first response, but traversing 12 whole branches took longer on both tested Linux architectures. [Directory reader](../src/pattern/directory.rs) · [First read A/B](https://github.com/sanohiro/tonari-shell/actions/runs/45289001999) · [Portable reader A/B](https://github.com/sanohiro/tonari-shell/actions/runs/45288830220)

Linux のディレクトリ走査は、最初の読み取りを 2 KiB、継続分を 32 KiB にしました。Intel と Arm の両方で、10万件あるディレクトリの共通接頭辞を補完して直後のキーを表示する時間が半分以下になりました。単一候補を確定するために全件を読む場合には大きな差はなく、開始 1 ms 後に届くキーは両機種で約 0.01〜0.02 ms 遅くなりました。通常のパイプとリダイレクトに使う POSIX spawn の経路からは OS 条件を取り除きました。

The portable directory reader, pipe capacity, allocator, LLVM outlining and profile-guided builds have native A/B records. A setting can trade one priority against another on the same CPU. On a local M1 the default LLVM outliner shortened the arithmetic script but extended the first-prompt median from 2.535 to 2.647 ms. Repeated insertion near the start of a 64 KiB line took 0.035 ms either way. 1バイトのパイプを32回実行した結果や、100万件の履歴検索の p95 も保存しました。OS の例外を評価するときは、関数や I/O 全体の平均だけでなく、最初の応答と入力中断を同じ実装間で比較します。[Native comparisons and underlying data](native-2026-11-24/README.md)

The same three-vCPU hosted M1 ranked parallel directory completion first in one job (7.214 versus 9.449 ms serial) and serial first in two others. The local eight-core M1 and native Linux with two, three or four CPUs benefited from workers for the same twelve-directory workload. Keep the worker decision tied to the size of the scan and the available CPU budget. [Worker counts and p95](native-2026-11-24/README.md#directory-workers-under-different-cpu-budgets--cpu-数と補完)

Mac CI で直列が速い回の結果は、同じ3 vCPU の再測定で逆転しました。2・3 CPU に制限した Linux と手元の M1 でも並列が有利でした。補完の並列化はディレクトリの規模と利用可能な CPU 数で決めます。

## 2026-11-24 · Visible text and independent directory scans / 表示範囲と並列走査

A stalled bracketed paste paints its available UTF-8 prefix after an idle interval of 8 ms. Sustained large pastes repaint at most once every 16 ms at 16 KiB checkpoints. Closing the paste inserts the full normalized payload once. The scanner preserves terminal input after the next Enter for foreground commands. A long edit keeps its full UTF-8 buffer and renders a bounded neighbourhood of the caret. Character width, control characters, hard newlines and the terminal dimensions set the display budget. An unchanged image needs only cursor positioning. If the entire buffer is killed, the editor exchanges its storage with the kill buffer. Refining a Ctrl-R search can reuse its newest hit when the longer query still matches it. A newer match would also have matched the earlier query. Repeated Ctrl-R, deletion and failed refinements retain their ordinary search paths. [Renderer](../src/editor/viewport.rs) · [Editing benchmark](../tools/bench_editing.py)

On arm64 and x86-64, independent branches of abbreviated path completion can use scoped workers. Four or more branches and a combined directory-size hint of at least 128 KiB can select up to four participants, counting the editor. Workers own directory I/O and candidate strings. The editor handles terminal input, joins the workers, then sorts and deduplicates their results. Thread creation failure leaves the remaining directories with the other participants. A one-CPU limit selects serial traversal. The x86-64 exception in `0f9ce86` came from a Rosetta measurement. On a native four-vCPU AMD runner the shared policy took 3.523 ms versus 8.687 ms for serial traversal. Both architectures use the same workload and CPU-count thresholds. Ordinary keys, single directory scans and shell startup run on the calling thread. [Completion implementation](../src/complete.rs) · [Native comparison](benchmarks.md#native-ci)

貼り付けの途中で受信が 8 ms 以上途切れた場合も、確定した UTF-8 部分を表示します。大きな貼り付けの途中は 16 KiB ごとに時刻を確認し、約 16 ms 以上経過したときだけ表示を更新します。長い行は UTF-8 の編集バッファ全体を保持し、端末へ送るのはカーソル周辺の表示だけです。行頭・行末へ飛ぶときも見えていない全行を走査する必要はありません。Ctrl-R の検索語を延ばしても直前の最新候補が一致する場合は、その候補を再利用します。階層を略したパスの補完では、arm64・x86-64 共通で大きな独立ディレクトリが複数ある場合だけ最大 4 者で走査します。11 月 24 日、Rosetta の計測を根拠に入れた x86-64 専用の直列化を撤回しました。AMD の4 vCPU でのネイティブ計測では、共通版で中央値が 8.687 ms から 3.523 ms に短縮しました。1 CPU では直列になり、通常のキー入力・単一ディレクトリの走査・シェル起動は呼び出し元のスレッドで処理します。

## 2026-11-24 · Typeahead during completion / 補完中の入力

In a 31-sample macOS arm64 trial scanning 10,001 filenames, polling for input every 256 entries gave a median 4.301 ms to the completed path and 0.115 ms to display a key arriving 1 ms into the scan. Checking the queued byte count with `FIONREAD` at the same interval gave 3.670 ms and 0.100 ms. The previous uninterrupted scan gave 3.800 ms and 2.521 ms. This preserved frequent opportunities to handle input without requesting a terminal read on an empty queue. [Scan and delayed-key benchmark](../tools/bench_completion.py)

macOS arm64 で 1 万件のファイルを走査するときは、256 件ごとに `FIONREAD` で端末の待機バイト数を調べます。同じ頻度の `poll` と比較した試作では、候補の表示までの中央値が 4.301 ms から 3.670 ms に短縮され、走査中に届いたキーも 0.100 ms で表示できました。

A foreground completion function may read from its terminal. With the editor’s `VMIN=0`, an ordinary child read can return zero before a person has time to type. Temporarily setting `VMIN=1` for an opaque callback preserves the behavior of a direct Bash witness. The editor retains input during native scans and explicitly terminal-independent callbacks. A foreground helper wait uses `pselect` with SIGCHLD, and command substitutions drain the output pipe while watching for edits. A gated PTY test releases a helper only after the Japanese input and the subsequent Backspace have appeared. It also covers a shell loop, the final arguments and the number of callback invocations. [PTY tests](../tests/shell.py) · [Measurements](benchmarks.md#completion-typeahead)

補完関数が端末から読む場合、エディタ用の `VMIN=0` を継承すると、人が入力する前に read が 0 を返し得ます。通常の Bash 補完を実行する間は `VMIN=1` に戻します。端末を使わないと明示した補完では、子の終了または入力を待ち、コマンド置換中もパイプを排出しながらキーを表示します。疑似端末の試験では、日本語の確定入力と Backspace の表示を確認してから補完を終了させ、実行順・最終引数・呼び出し回数も確認します。

An append to a long undecorated line can continue at its existing terminal cell position. This avoids sending the entire pasted line again. The editor retains its wrapping, wide-character and control-character rules. A history suggestion, a cursor edit within the line or a deletion at a wrap boundary can still require repainting. [Renderer](../src/editor.rs) · [Long-line benchmark](../tools/bench_completion.py)

長い行の末尾で候補を表示していないときは、既存の表示位置から続きを描けます。大きな貼り付けの直後でも、一文字の追加に必要な出力はその文字と必要な折り返しだけです。履歴候補の表示や行の途中の編集、折り返し位置での削除では表示範囲を再描画します。

<a id="literal-file-capture"></a>

## 2026-11-23 · Reading a file into a shell variable / ファイルのコマンド置換

For a literal `v=$(<file)`, Tonari already has the opened file's metadata. Use its size for a bounded initial allocation and read directly into the result until the kernel returns EOF. A spare byte lets an unchanged file reach EOF without reallocating its buffer. Reads retry after interruption and keep any prefix obtained before an I/O error. A single standalone assignment can take ownership of the resulting string. Multiple assignments, redirections and tracing can still observe assignment values and use the existing path. Trimming a large capture down to a few bytes releases the oversized allocation. [Implementation](../src/subshell.rs) · [Assignment handling](../src/execute.rs) · [Measurements](benchmarks.md#literal-file-capture)

空ファイルで以前は毎回 fork していました。サイズ 0 のときだけファイルシステムを確認し、APFS、HFS、ext4、XFS、Btrfs、F2FS、tmpfs、OverlayFS 上の通常ファイルを親で実際の EOF まで読みます。open 前には名前付きパイプを避け、open 後は実際に受け取った FD の種別を再確認します。仮想ファイルや未知のファイルシステムではサイズ 0 でも子で読み取ります。Linux では名前を親のプロセスで解決して `O_PATH` で保持するので、`/proc/self/stat` をシンボリックリンク経由で読んでも Bash と同じ PID が得られます。FIFO、末尾の改行、NUL、絵文字、見積もりより短い入力と長い入力を検証しました。[Bash との比較テスト](../tests/shell.py) · [サイズ別の計測](benchmarks.md#literal-file-capture)

<a id="pipeline-capacity-and-input"></a>

## 2026-11-23 · Pipeline capacity and input ownership / パイプ容量と入力の読み方

External redirection and pipeline benchmarks include child launch and waiting. Record the CPU of the host and the translator when comparing architectures. On the M1 Docker VM, a native arm64 parent observed Rosetta mapped into the running x86-64 Tonari process. Timing both builds from that same parent showed a difference even in a pipe handshake inside a ready shell. M1 上の変換実行では、シェル起動を除いた短い入出力にも時間差がありました。Intel・AMD 実機での速度は別途計測する必要があります。[External I/O and process controls](benchmarks.md#external-stream-controls) · [Apple's Linux VM documentation](https://developer.apple.com/documentation/virtualization/running-intel-binaries-in-linux-vms)

The Linux release connects external stages directly. A trace of `/bin/true | /bin/true` shows `pipe2(O_CLOEXEC)`. Increasing that pipe to 256 KiB helped a sustained transfer on native arm64. Results depended on the workload and CPU affinity. The first trial kept the kernel default pending comparison with an intermediate size. A later same-day sweep selected 128 KiB for ordinary Linux pipeline connections. With 8 CPUs available it delivered about 90% of the time saved by 256 KiB on the large two-stage transfer. The request is best-effort and preserves larger or quota-reduced defaults. Native x86-64 and WSL2 remain unmeasured. [Three-way comparison](benchmarks.md#balanced-linux-pipes) A shell cannot infer how many bytes a filter will emit from the size of its input. Linux also accounts pipe capacity per user and can reject an increase. [Release comparison](benchmarks.md#linux-pipe-capacity) · [Linux pipe capacity limits](https://man7.org/linux/man-pages/man7/pipe.7.html)

Linux では各段をつなぐパイプを作ったときだけ容量を確認します。現在の容量が 64 KiB 以上 128 KiB 未満なら 128 KiB への拡張を試みます。カーネルが拒否しても、そのパイプをそのまま使えます。短いパイプを32回繰り返す場合と大きな連続転送を別々に測って選びました。[比較結果](benchmarks.md#balanced-linux-pipes)

On macOS, leave ordinary pipe sizing to XNU. The public implementation uses the queued bytes and the incoming write size to choose a buffer, subject to kernel memory limits. On the tested M1, a downstream child saw a 64 KiB block size after a 16 KiB write and drain. Doing that work before launching every pipeline stage slowed down short pipelines, while the bulk results depended on the consumer. [Native arm64 measurements](benchmarks.md#macos-pipe-capacity) · [XNU buffer selection](https://github.com/apple-oss-distributions/xnu/blob/f6217f891ac0bb64f3d375211650a4c1ff8ca1ea/bsd/kern/sys_pipe.c#L948-L971)

macOS では通常の書き込みでパイプが自動的に広がります。子プロセスを起動する前にダミーデータを書いて回収する試作は、短いコマンドの繰り返しを遅くしました。空のパイプで見える `st_blksize` と、データが流れているときに実際に書き込める量は別々に測れます。[実測と採用判断](benchmarks.md#macos-pipe-capacity)

Align (`0984346c`) precomputes its launch arguments and descriptors. On macOS it uses `posix_spawn` file actions. Its `io_copy_window` lends an existing reader buffer to a synchronous writer. This applies where the runtime owns the transfer. In Tonari, unbounded `mapfile` without a callback or explicit origin already processes records in a borrowed buffer. A bounded `read` or `mapfile -n 1` on a pipe must leave the remaining bytes available to the next command. The Bash comparison covers these cases and a FIFO that opens only after the other pipeline stage starts. [Mapfile](../src/session/mapfile.rs) · [Pipe reader](../src/session/read.rs) · [Direct Bash witnesses](../tests/shell.py)

通常の `cmd <in >out` では子プロセスがファイルを直接読み書きします。入力のサイズ確認が役に立つのは、たとえば Tonari 自身がファイルを文字列として取り込む `v=$(<file)` です。Debian arm64 で5バイトの通常ファイルを追跡すると、パスの属性確認、open、同じ FD への `fstat` 2回、`lseek(SEEK_CUR)`、読み取りの順でした。開いたファイルの種別確認と Rust の `File::read_to_end` がサイズ取得を重ねています。この観測をもとに、確認済みのサイズを容量の目安として再利用し、実際の EOF まで読む実装を同日採用しました。[採用後の計測](benchmarks.md#literal-file-capture) · [ファイルのコマンド置換](../src/subshell.rs) · [パイプ容量の実測](benchmarks.md#linux-pipe-capacity)

```sh
printf 'abc\n\n' > data.txt
strace -f -yy -e trace=%stat,%fstat,openat,lseek,read ./tonari -c 'v=$(<data.txt); printf "%s" "$v"'
printf 'first\nsecond\n' | { IFS= read -r first; printf '<%s>' "$first"; cat; }
```

## 2026-11-23 · Time to the first prompt / 最初のプロンプトまでの時間

A large function in a sourced profile could outgrow the 8 KiB reader before the parser saw its closing brace. After that, each new line triggered another parse of the growing definition. For a regular sourced file, use its size to choose a read buffer between 8 and 128 KiB. Look ahead for the end of the current compound command, then execute it before parsing the next one with the current aliases and shell options. A possible closing brace inside an unfinished here-document still needs the delimiter. The PTY fixture sources Apple's Git completion script and a separate integration test completes and checks out a newly created branch. [Startup measurements](benchmarks.md#profile-startup) · [Parsing regression](../tests/shell.py) · [Git integration](../tests/compat/tool_hooks.py)

設定を読む前の端末判定を再利用し、シェルが保持する端末のファイル記述子を直接確保します。設定を読んだあとには、設定内のリダイレクトを反映するため、実際の端末を確認します。環境からシェルオプションを継承する場合は実 UID・GID と実効 UID・GID を照合します。Debian arm64 の設定なしの疑似端末で、最初のプロンプトを出すまでの `ioctl` は12回から10回、`fcntl` は5回から3回でした。大きな補完関数を持つ設定では、途中までの定義を繰り返し解析するコストのほうが目立ちました。[起動処理](../src/main.rs) · [設定ファイルの読み込み](../src/input.rs)

The read buffer is released when the source returns. After Git completion loaded and the first prompt appeared, median RSS over seven fresh sessions changed from 4,656 to 4,736 KiB on macOS arm64, and stayed at 2,780 KiB on Debian arm64. プロンプトが出た時点の常駐メモリも確認し、Mac では中央値で80 KiB増えました。

The Mach-O linker trial revisits the November 22 deployment-target experiment at the current release size. Forcing chained fixups while keeping the 11.0 minimum saved 1,104 bytes on the M1 trial binary. Its median launch-to-exit and exec-to-prompt times both increased. The distribution retains its existing fixup encoding. Apple describes the potential for page-in linking with chained fixups. [Paired timings](benchmarks.md#profile-startup) · [Apple on chained fixups](https://developer.apple.com/videos/play/wwdc2022/110362/?time=916)

同一ソースの macOS 版でアドレス解決方式だけを変え、`otool -l` で実行ファイルの形式を検査しました。各241回の比較では通常起動、プロンプト表示とも従来のリンク設定のほうが速く、配布設定を維持しました。

## 2026-11-23 · Escaped text in shared history / エスケープを含む履歴の検索

Typing `foo\ bar` exposed a full journal decode in both autosuggestions and Ctrl-R. The history writer doubles backslashes and represents a newline as `\n`, so the reader can encode the search term once and skip blocks that cannot contain it. Tabs and carriage returns can also occur literally in existing command fields. When the query contains either, the reader filters on the longest part between them. It checks the decoded command before counting a hit. A raw match can start halfway through an escape or occur in the working directory field. [Implementation](../src/history.rs) · [Latency and reproduction](benchmarks.md#escaped-history)

100万件の履歴で、スペースをバックスラッシュでエスケープしたコマンドの検索を計測しました。ブロック単位で候補を絞ったあと、コマンド欄を復元して一致を確かめます。回帰試験では、文字として入力した `\n` と実際の改行を区別し、同じ文字列が作業ディレクトリ欄や壊れた行にあっても、Ctrl-R を押した回数に応じて正しいコマンドを選びます。[端末での回帰試験](../tests/shell.py)

## 2026-11-23 · Matching filenames and GLOBIGNORE / ファイル名と除外条件の照合

Compile each pattern component once and reuse the active shell character locale while visiting entries. A pattern with literal edges and a single star can test the prefix and suffix directly. The matched gap must fit within one pathname component when a suffix follows. A trailing star in Bash's `GLOBIGNORE` can consume a slash. For the file `Sub/K.TXT`, `GLOBIGNORE='S*'` removes it from `Sub/*`, while `GLOBIGNORE='*.TXT'` keeps it. Apply the same rule when case folding is enabled. [Implementation](../src/pattern/extended.rs) · [Measurements](benchmarks.md#nocaseglob)

ディレクトリを列挙する前にパターンを準備し、各ファイルには照合だけを行います。`LC_CTYPE=C` で複雑なパターンを使う場合は、UTF-8 名をバイト単位で照合してから元の綴りを返します。大文字小文字の変換、角括弧の範囲、POSIX 文字クラス、先頭のドット、リテラル部分、複数ディレクトリ、除外条件を Bash と比較しました。macOS の同順位の名前については `strcoll("a🌱", "🌱a")` が 0 になる一例を確認し、Tonari の UTF-8 バイト順をテストに残しました。[動作例](compatibility.md#intentional-differences) · [回帰試験](../tests/shell.py)

## 2026-11-23 · What survives stripping / strip 後に残るもの

This section records the November 23 release. 配布版のパニック診断は11月27日に更新した。[Current decision / 現行設定](#runtime-audit-v2)

Cargo's release profile already strips symbols. Inspect the shipped ELF with `llvm-readelf -SW` and the Mach-O with `otool -l`. The Linux binary has no `.symtab` or `.debug_*` sections. The Mac binary has no `__DWARF` segment. To attribute machine code, produce a separate link map using the same compiler and release settings, with symbols retained in the inspection build. On x86-64, 95,770 of the previous 1,148,345 bytes of `.text` came from named input sections in musl's `libc.a`. The largest remaining contributions included Tonari's builtin implementations, parser and execution code. [Cargo strip](https://doc.rust-lang.org/cargo/reference/profiles.html#strip) · [Measured sizes](benchmarks.md#release-footprint)

旧 Linux x86-64 配布版の機械語のうち、静的リンクした musl に由来するのは約8.3%でした。strip 後にも、Rust のパニック時にアドレスから関数名や行番号を復元するための機械語が残ります。配布用の標準ライブラリでは `backtrace-trace-only` を指定してこの処理を外しました。発生場所を出すためのファイル名や行番号は、診断メッセージの一部として残ります。開発用の通常の Cargo ビルドでは従来どおりの標準ライブラリを使います。[配布ビルド設定](../tools/build-release.sh)

The distribution build retains panic locations and frame capture and omits in-process resolution of addresses to names and lines. To check the actual diagnostic, ignore SIGPIPE, close the reader on stdout before executing `--version` and set `RUST_BACKTRACE=full`. Both the previous and new macOS arm64 and Linux x86-64 releases printed the Rust source location and the broken-pipe error. Neither emitted stack frames on that path. Shell introspection such as `BASH_SOURCE` reports shell script locations independently. [Regression tests](../tests/shell.py)

Store the parsed function body, definition range and source filename in one reference-counted record. An active call holds its record even if a sourced script redefines and then removes the same name. The regression test checks the source reported by each call after these mutations.

関数の本体、定義範囲、定義元を1個のレコードにまとめると、定義時と呼び出し時の検索回数が減ります。呼び出し中はそのレコードを保持するので、同名の関数が別のファイルで再定義され、さらに削除されても、元の呼び出しの `BASH_SOURCE[0]` は正しいファイルを指します。環境に export する表は、親から渡された表現と削除状態を保存するため別途保持します。

For repeated definitions in sourced files, parse the current line before scanning buffered lines for a closing delimiter. Complete one-line definitions can execute immediately. An incomplete header can still use the buffered compound-command parser. Verify the cost with the `function-definitions` and `function-redefinitions` cases of `tools/bench_scripts.py --timing started`. Both cases source 2,000 definitions and check the value from the last definition. [Script benchmarks](../tools/bench_scripts.py)

source したファイルの1行が構文として完結していれば、次の閉じ括弧を探す先読みも省けます。複数行の構文だけが後続行の一括解析を使います。2,000個の異なる関数を定義する場合と、同名の関数を2,000回再定義する場合を個別に測りました。[実測値](benchmarks.md#release-footprint)

The arm64 distributions now use `opt-level=2`. Removing the symbolizer made the faster interpreter smaller than each reference Bash executable. The native-arm64 arithmetic workload justified the extra machine code, while typed-key and completion measurements were similar. On translated amd64, `opt-level=s` gave faster startup and history search. arm64 ではスクリプト処理の高速化を実測しました。x86-64 の配布設定ではサイズの差を確認できましたが、入力・起動の速度差は Rosetta 上の値で、ネイティブ性能の最適値は未確認です。[Profile comparison](benchmarks.md#release-footprint)

When comparing signed Mach-O binaries, stage each revision under a fresh inode. Overwriting an executed test copy in place produced SIGKILL on launch despite a successful `codesign --verify --strict`. Atomically replacing it with an identical fresh copy restored execution. macOS の計測用コピーを更新するときも、配布処理と同じ一時ファイル作成と rename を使うと、この問題を避けられます。[Staging script](../tools/stage.sh)

## 2026-11-23 · Login allocation and history search / ログイン時のメモリ確保と履歴検索

The static Linux runtime increased login latency in the first build. Tracing the shell process on Debian arm64 showed 101 `mmap` and 97 `munmap` calls for `--login -ic :`. Using the pure Rust `dlmalloc` crate for Rust allocations reduced this to five and one in the isolated allocator trial. The final distribution binary made five mappings and zero unmaps in a repeat on each distribution. With the previous release compiler and prebuilt standard library on arm64, this isolated change cost 10,648 bytes. Registration of the crate's fork handlers happens once, before the first allocation on its heap. The release routes blocks of 256 KiB or more to Rust’s System allocator backed by static musl. A resize crossing that boundary copies only the shared prefix and leaves the old allocation intact on failure. This released the 16 MiB variable's pages immediately on unset. A stress run forked 128 children that each allocated memory while four parent threads continuously allocated and freed it. The Linux executable still has zero shared library dependencies. Run `cargo test --locked --test allocator_fork` on a musl host. [Fork regression test](../tests/allocator_fork.rs) · [Allocator fork contract](https://docs.rs/dlmalloc/0.2.14/dlmalloc/fn.enable_alloc_after_fork.html) · [Measurements](benchmarks.md#release-latency)

Debian arm64 のログインで、親プロセスによるメモリのマップ・解除が以前の静的版では101回・97回ありました。メモリ管理だけを切り替えた試作では5回・1回、最終配布版の再検査では Debian・Ubuntu とも5回・0回でした。arm64 でコンパイラと事前ビルド済みの標準ライブラリをそろえた場合、この変更単体のサイズ増は 10,648 バイトでした。小さい割り当てを受けるヒープの初回使用前に fork ハンドラを登録します。256 KiB 以上は静的 musl に渡し、解放した大きなバッファを OS が回収できるようにしました。親の4スレッドがメモリを使い続ける間に128回 fork して、各子プロセスでも確保できることを確認しました。[計測記録](benchmarks.md#release-latency)

For old journal entries, reuse one byte-substring finder over the reverse scan. A block with no matching bytes needs no UTF-8 validation. Matching records still go through decoding, and a pending key can interrupt between reads. A regression test places a malformed record containing the search term between the reader and the valid match. [Byte search](https://docs.rs/memchr/latest/memchr/memmem/struct.Finder.html) · [PTY tests](../tests/shell.py)

古い履歴の検索では、各ブロックで同じバイト列検索器を使い回します。一致するバイト列がないブロックは読み飛ばし、一致の可能性がある行だけ UTF-8 と履歴形式を検証します。検索語を含む壊れた行が先に見つかっても、その前の正しい候補を返すことをテストしています。

Compiling the standard library with the application's LTO profile reduces the shipped size on all three targets. On x86-64-v3, enabling the standard library's smaller algorithms and frame pointers freed enough space to use `opt-level="s"` for the interpreter. The standard library is built with Cargo's `backtrace` feature. Cargo requires nightly for this distribution build, so we pin its date and retain a stable development build. [Cargo build-std](https://doc.rust-lang.org/cargo/reference/unstable.html#build-std) · [Profile comparisons](benchmarks.md#release-latency)

標準ライブラリまで同じ設定でビルドし、3ターゲットとも実行ファイルを縮小しました。x86-64-v3 では標準ライブラリにサイズ重視の実装を使い、フレームポインタを有効にすると、標準ライブラリの `backtrace` 機能をビルドしつつ、シェル本体により速い最適化設定を使えます。配布版用に nightly の日付を固定しています。[配布設定](../tools/build-release.sh)

A raw counted read without a timeout can consume up to the number of characters still requested in **bytes** from a pipe. Append a NUL-free ASCII span directly into the result. For other bytes, skip NULs and count UTF-8 leading bytes across input blocks. Finish the last character before returning the descriptor to its next reader. Tests exercise a regular file and a pipe, including NULs, emoji split across buffers and a zero-length read. [Integration test](../tests/shell.py) · [Byte-checked stream timings](benchmarks.md#release-latency)

タイムアウトを指定しない `read -r -N` では、残りの文字数と同じバイト数まではまとめて読めます。NUL を含まない ASCII は一括コピーし、それ以外はブロックをまたぐ UTF-8 の文字と NUL を区別します。実ファイルとパイプの両方で、後続のコマンドが読み取るバイトまで照合しています。

<a id="runtime-dependencies"></a>

## 2026-11-23 · Runtime dependencies and filename order / 実行時依存とファイル名の順序

Linux arm64 and x86-64-v3 now ship static musl. Rust compares the UTF-8 strings when ordering pathname matches. Adjusting the character locale can still change which names match a bracket expression. The ordered list is deterministic without loading distribution collation tables. macOS uses the locale support already in libSystem. For individual algorithms, use the Rust standard library first, then consider pure Rust crates. Native dependencies need a concrete reason, such as an OS facility or a measured advantage worth its installed cost. [Release checks and results](benchmarks.md#static-linux)

Linux の arm64 と x86-64-v3 は静的 musl に統一しました。ファイル名展開には Rust の文字列比較を使い、ロケールを変えても一致した名前を UTF-8 のバイト順で渡します。文字クラスによるマッチングには引き続き文字ロケールを使います。個別のアルゴリズムには標準ライブラリや pure Rust クレートを優先し、新しいネイティブ依存には必要な OS 機能やコストに見合う実測上の利点を求めます。[意図した互換差](compatibility.md#intentional-differences)

On the rustup aarch64 musl target, the default static entry point yields a fixed-address ELF. Selecting the bundled `rcrt1.o` allows static PIE. Rust 1.88 bundles musl 1.2.3. Its static startup cannot read packed relative relocations, even when the linker accepts the option. Inspect the linked musl archive's version and enable packing from 1.2.4 onward. Both arm64 and x86-64-v3 executed arithmetic with ordinary relocations on Rust 1.88 and packed relocations on Rust 1.96.1. [Rust 1.93 musl update](https://blog.rust-lang.org/2026/01/22/Rust-1.93.0/#update-bundled-musl-to-125) · [musl 1.2.4 release announcement](https://www.openwall.com/lists/musl/2023/05/02/1)

arm64 の rustup ターゲットでは同梱の `rcrt1.o` で静的 PIE を作れます。Rust 1.88 の musl は圧縮再配置を指定すると、リンクに成功しても起動時に失敗します。配布スクリプトは使用するアーカイブの版を調べ、対応版だけで圧縮します。Rust 1.88 と 1.96.1 の両方で、arm64・x86-64-v3 の ELF ヘッダーと起動後の算術演算を確認しました。

Tonari ships one executable per target. Direct dependencies include `unicode-width` for terminal cell widths, `memchr` for byte search, `libc` for native API declarations and, on Linux musl, `dlmalloc` for Rust allocations. The macOS release now uses `-dead_strip_dylibs`. This removes the unused `libiconv` load command and leaves only `libSystem`. The earlier speed experiment found little difference. We adopted the flag to keep the runtime dependency list small. Inspect Rust dependencies with `cargo tree --locked --edges normal` and direct shared libraries with `otool -L` on Mach-O or `readelf -d` on ELF. [Release measurements](benchmarks.md#macos-runtime-dependencies)

POSIX specifies the active locale’s collation for pathname expansion. Bash 5.3 documents the same default when `GLOBSORT` is unset or empty. A script can observe the result directly through positional parameters. The implementation may choose its sorting algorithm. [POSIX.1-2024 §2.14.3](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_14_03) · [GNU Bash variables](https://www.gnu.org/software/bash/manual/html_node/Bash-Variables.html#index-GLOBSORT)

In the earlier comparison the static musl build supplied byte collation. On Debian 13 and Ubuntu 26.04 arm64, Bash and both Tonari builds expanded the same eight `*.txt` names. With `LC_ALL=C.UTF-8` all three put `B.txt` first. With `LC_ALL=ja_JP.UTF-8` Bash and the glibc build put `😺.txt` first and the static musl build put `B.txt` first. This affects arguments by position and loops whose side effects depend on iteration order. Of the named checks in the November 23 Linux inventory, only the `LC_COLLATE` result differed between these builds. [glibc observations](compatibility-2026-11-23-response/matrix.md) · [musl observations](compatibility-2026-11-23-response/musl/matrix.md)

POSIX はファイル名展開に現在のロケールの照合順序を指定しています。Bash 5.3 で `GLOBSORT` が未設定または空のときも同じです。先行ビルドではこの照合順序も比較しました。Debian・Ubuntu の8ファイルの比較では、どの版でも同じ名前が展開されました。`ja_JP.UTF-8` で `set -- *.txt` を実行すると、Bash と glibc 版の `$1` は `😺.txt`、静的 musl 版は `B.txt` です。`C.UTF-8` では3者の全件の順序が一致しました。この照合順序だけを理由に、新たな共有ライブラリを追加する必要はありません。macOS 版では未使用の `libiconv` への直接リンクを外し、配布バイナリが直接参照する共有ライブラリは `libSystem` だけになりました。[配布設定](../tools/build-release.sh) · [サイズと起動時間](benchmarks.md#macos-runtime-dependencies)

## 2026-11-23 · Input latency, directory order and byte streams / 入力応答・照合順序・ストリーム

- A fresh session can answer a recent history query from the last 16 KiB of complete journal rows. For an older literal match, scan complete blocks backwards and check new input between blocks. An oversized row or an escaped query still has a decoded streaming path. A key queued behind Ctrl-R can cancel the search before the first full scan. The million-row PTY fixture measures a recent and an old match, cancellation, a 512-byte burst and a 16 KiB paste. [PTY benchmark](../tools/bench_history.py)
- 新しいセッションでは、履歴の末尾16 KiBの完全な行から最近の候補を出せます。古い候補は前方へブロックをたどり、各ブロックの間で入力を確認します。長い1行やエスケープが必要な検索には、行を復号する経路を使います。100万件の試験では最古側の一致、検索の取り消し、連続打鍵、貼り付けを個別に測ります。[履歴と補完の計測](benchmarks.md#interactive-response)
- Collect immediately available UTF-8 text before updating the edit buffer and asking for a history hint. A binding or control ends the edit. During reverse search, try the full query first. On failure the newest command matching the longest successful prefix preserves incremental search behavior. A bracketed paste contributes one literal query, including any control characters. The editor can consume the first key after the end marker, which might accept the command. All later terminal bytes must stay available to the next reader. [PTY regressions](../tests/shell.py) · [UTF-8 measurements](benchmarks.md#editor-bulk-input)
- IME の確定文字列はカーソルの位置にまとめて挿入し、履歴候補もその文字列で更新します。未完の UTF-8 が末尾にあれば、完成した部分を先に表示します。Tab・キー割り当て・vi の操作は順序を保ちます。貼り付け終了直後の Enter で起動した外部コマンドが、同じ端末から後続データを読めることまで確認しました。[履歴・補完・貼り付けの計測](benchmarks.md#editor-bulk-input)
- A filename or PATH completion examines directory-entry bytes before allocating a name. Executability and symlink targets are checked at use. The Darwin SDK exposes `readdir` for the 64-bit inode mode we build against. On the M1 APFS fixture a name-and-type scan with `getattrlistbulk` took 7.65 ms versus 3.82 ms with `readdir` for 10,000 names. On the Debian VM, 2,929 out of 2,999 consecutive creates left the same directory mtime, ctime and size as the preceding create. These timestamps cannot validate a persistent name list in this workload. The immutable large `complete -W` list is indexed on reuse. [Apple filesystem performance guide](https://developer.apple.com/library/archive/documentation/Performance/Conceptual/FileSystem/Articles/IteratingFiles.html) · [Completion benchmark](../tools/bench_completion.py) · [Apple’s dirent header](https://github.com/apple-oss-distributions/Libc/blob/main/include/dirent.h)
- ファイル補完はディレクトリエントリのバイト列を直接比較し、実行権限とリンク先はその場で確認します。APFS の1万件では名前と種類を一括取得する方が遅く、Debian では新規ファイルを作ってもディレクトリの時刻・サイズが続けて同じになる場合がありました。固定の `complete -W` は再利用時に索引を作れます。[比較条件](benchmarks.md#interactive-response)
- A worker sorting UTF-8 names needs the caller’s thread locale. Counting 4,096 matches missed a wrong order that a byte-for-byte comparison against Bash exposed. The corrected macOS path installs the active locale in the worker, joins it before returning to the interpreter and falls back to serial sorting when appropriate. A cached permutation is checked against the current enumeration and invalidated on a locale change. The test checks every name twice with a mutation between expansions. [Regression suite](../tests/shell.py)
- 並列ソートでは補助スレッドにも呼び出し元のロケールを設定します。件数だけを確認するベンチでは順序の誤りを見逃したため、4,241ファイルの出力全体を Bash と照合し、ファイル追加後とロケール切り替え後も検証します。macOS のワーカーはソートが終わると join します。[ファイル名展開の実測](benchmarks.md#interactive-response)
- A byte-counted lower bound is safe for `read -N` on a pipe. If at least N characters are still needed, consuming at most N bytes leaves subsequent commands’ input intact, including UTF-8 and skipped NUL bytes. A read with a delimiter can finish on its next byte. The stream benchmark checks all output bytes at each size, following the independent output check in Align’s process-capture benchmark. A Linux memfd trial for large here-documents failed to improve the 256 KiB and 4 MiB medians in the local VM. [Byte-stream benchmark](../tools/bench_streams.py) · [Linux memfd semantics](https://man7.org/linux/man-pages/man2/memfd_create.2.html)
- パイプの `read -N` では残りの文字数をバイト単位の読み取り上限にできます。UTF-8 や NUL を含んでも次の読み手のデータを残せます。区切り文字を探す場合は次の1バイトで完了する可能性があります。Align のプロセス出力計測を参考に、データサイズを変えて毎回全バイトを確認しました。Linux の大きなヒアドキュメントを memfd に置く案は、この VM の256 KiB・4 MiBの中央値を改善できませんでした。[入出力の実測](benchmarks.md#interactive-response)
- The instrumented macOS build trained on the interactive and interpreter tests improved the function workload but produced a 1,367,856-byte executable. A PGO size-first build took 16.92 ms for the same functions. Adjusting the amount of machine-code outlining and sharing the expansion lookup code allowed the staged build to fit below the reference Bash size. These measurements apply to the selected workload and LLVM version. [Rust PGO workflow](https://doc.rust-lang.org/rustc/profile-guided-optimization.html) · [Release profiles](../tools/build-release.sh)
- プロファイルを使う最適化では関数実行が速くなる設定と、実行ファイルが小さくなる設定を別々に確認しました。両方を満たすため、共通の機械語列をまとめる量を調整し、展開処理の重複も減らしました。再現用のビルド設定をスクリプトに収録しています。[配布プロファイル](../tools/build-release.sh)


- Linking the GCC unwind archive into the Linux arm64 glibc build leaves only libc in ELF's shared-library dependency list. In 301 interleaved Debian samples this saved 27 µs at startup for 31,616 more bytes. Fully static glibc took 2,169,008 bytes. The arm64 glibc and static musl recipes target different installed locale data and were timed independently. [Release options and measurements](benchmarks.md#interactive-response)
- Linux arm64 では起動のたびに共有ライブラリを1本開く処理を省けました。glibc を丸ごと静的にした場合は Bash のサイズを超えたため、アンワインド処理だけをリンクしました。macOS・Debian・Ubuntu では、日本語・絵文字・結合文字を含む4,241個の名前で、C → 関数ローカルの ja_JP.UTF-8 → C の3回すべてについて Bash と出力を照合しました。[全項目の検証](compatibility.md)


- A pipeline stage that consists of `( commands )` already has a child in which to run the explicit subshell. A second fork increased `BASH_SUBSHELL` to 2 where Bash reports 1. Checking the depth inside a further nested group, the EXIT trap and all pipeline statuses guards the execution change. The upstream IFS test exercises this path thousands of times and supplies a checked output line. [Regression test](../tests/shell.py) · [Timing results](benchmarks.md#interactive-response)
- パイプの右辺にある丸括弧は、パイプのために作った子プロセスで実行できます。余分な fork を省き、リダイレクト先にコマンド置換がある場合も同じ深さになることを確認しました。親のジョブ一覧は明示的なサブシェルから切り離します。[連続実行の計測](../tools/bench_scripts.py)


## 2026-11-23 · Case-insensitive matches and the minimum compiler / 大文字小文字の照合とビルド条件

With `nocasematch`, Bash compares literal characters ignoring case. A POSIX class such as `[[:upper:]]` tests the original character. Captured groups and `&` in a replacement keep the matched spelling. A cached regular expression must include the case flag in its key since `shopt` can change between calls. The integration suite runs the same expression with the option enabled and disabled. [Regression test](../tests/shell.py) · [572-case comparison](../tests/compat/nocasematch.bash) · [Throughput measurements](benchmarks.md#nocasematch)

照合用に文字列全体を小文字にすると、POSIX 文字クラスや置換時の日本語を含む位置が壊れます。元の入力の文字境界をたどり、比較するときだけ大文字・小文字を対応づけます。ワイルドカードが一つのときは接頭辞と接尾辞を直接照合します。空文字にも一致する拡張パターンでの全置換では、次の文字を残して一文字ぶん進みます。

The first Rust 1.88 check selected the newer `rustc` on PATH. An explicitly paired Cargo and rustc 1.88.0 diagnosed three match guards in the bracket parser. Moving their conditions into the match arms or the enclosing lexer loop kept the declared compiler minimum. All 49 unit tests then passed with 1.88.0. [Rust language release notes](https://blog.rust-lang.org/2026/04/16/Rust-1.95.0/)

最小対応版を検証するときは Cargo と rustc の両方を同じツールチェーンに固定します。rustup を使う場合は `rustup run 1.88.0 cargo test --locked` で再現できます。

## 2026-11-23 · Key bindings, inherited functions and arithmetic / キー操作・関数の継承・算術

- A shell command registered by `bind -x` must run with the terminal restored. An external picker reads from the terminal even when its stdout is captured. fzf 0.74.0 installs a hyphenated function and binds Ctrl-T in both Emacs and vi-insert maps. We loaded `fzf --bash` into a staged shell and selected `unique-cat 雪.txt` in each map. The surrounding command received one argument. The regression suite also changes `READLINE_LINE` and `READLINE_POINT` around multibyte text. [Editor tests](../tests/shell.py)
- 端末の raw モードをいったん戻してから外部ピッカーを実行し、戻った行とカーソル位置を再描画します。macOS で Ctrl-T を送る試験は、プロンプトとブラケットペーストの有効化を待つ必要がありました。通常の端末設定で先に送ると、カーネルが Ctrl-T を `SIGINFO` として消費します。エディターの `VMIN=0` と `pselect` により、1バイトごとの非ブロッキング切り替えも省けます。
- Bash passes exported functions in environment entries named `BASH_FUNC_name%%`. Tonari parses a single named function definition on startup and retains its body for re-export. The four-way parent/child test also redefines the function, removes its export and unsets it. Parsed source locations provide `caller`, `LINENO` and `BASH_COMMAND` with the original text or call site. [Function and trace tests](../tests/shell.py)
- 親子を Bash と Tonari の全組み合わせで起動し、再定義後の本文、エクスポート解除後の探索、空白と日本語を含む引数を比較しました。外部プロセスを起動するときはセッションの変更分を合成し、プロセス起動時から不変の環境文字列を再利用します。
- For scalar arithmetic a plain decimal can be read directly from the session. A leading zero, an array, a name reference or an expression stored in a variable needs Bash’s normal evaluation rules. The regression test covers octal, base-16 notation, recursion and shift assignments. The operator scanner uses at most three input bytes to distinguish operators. Use the running-shell arithmetic benchmark to measure the effect. [Benchmarks](benchmarks.md#session-controls)
- 反復ループで毎回文字列を複製して整数式として再解析していた箇所を短縮しました。例えば `017` は8進数の15で、`16#ff` は255です。通常の10進数だけを速い経路に通し、配列と名前参照は元の評価器で処理します。 [算術テスト](../tests/shell.py)
- A coprocess owns two pipe ends and a job PID. A user-duplicated descriptor can still drain output after waiting for the process and clearing its original descriptors. A nested subshell retains visible array values while its endpoints are closed. The integration test exercises both conditions with an explicit exit status of 7.
- `coproc` の終了で閉じるのはシェルが所有している記述子です。呼び出し元が `exec 7<&"$fd"` で複製した側からは、`wait` の後も残った出力を読み出せます。子の終了値、配列の解除、サブシェルでの記述子の扱いを Bash と照合しています。

- Redirection order also determines when a descriptor variable becomes visible. In `exec {out}>file 5>&$out`, opening the first target binds the variable before the second target is expanded. A function can use this binding in its body. Normal builtin redirections restore their original descriptors, and `varredir_close` closes a newly allocated named descriptor after the command. File opens and duplicates must see the caller’s actual descriptor table. Reserving a number by opening `/dev/null` first can make an otherwise invalid duplicate succeed. [Descriptor tests](../tests/shell.py)
- `{out}` の番号は実際のファイルを開いてから OS に割り当てさせます。空き番号を先に予約すると、その番号を読むはずのないリダイレクトが成功してしまいます。後続のリダイレクトで参照するケース、関数、パイプ、ヒアストリング、明示的な解放を Bash と比較しました。
- Parsing every physical line of an unfinished `if` or function repeatedly reparsed the same prefix in distro profiles. Tonari now tries a complete compound command from bytes already in the source file’s read buffer. It consumes those bytes only when the parser returns one command. The next command sees changes to aliases and parsing options. A regression test defines an alias inside an `if`, invokes it on the following line, and checks the line number in a later function.
- 先読み済みの範囲から複合コマンドを一つだけ解析できた場合に限って読み取り位置を進めます。標準入力を子プロセスと共有する経路や詳細表示中は元の読み方を使います。Linux 標準設定を含むログインでは、同じ設定を実行できたことを確認してから時間を比較しました。[ログインの実測値](benchmarks.md#session-controls)

- Apple’s Git completion script contains a zsh parameter expansion inside a zsh-only branch. GNU Bash accepts the function file and raises a bad-substitution error only if that word is expanded. The Git callback also puts a space at the end of a completed branch name and sets `nospace`. In a Bash callback without filename quoting, that space terminates the word. Treating it as a literal filename character makes `git switch` look for a different branch. The Git terminal test creates the branch from another process after startup, completes its name and checks the resulting checkout. [Integration test](../tests/compat/tool_hooks.py)
- Git の補完を読み込むだけでも、実行されない分岐の展開エラーを遅延させる必要がありました。補完関数が付けた区切りとファイル名内部の空白では、引用処理も異なります。同じ端末テストで、direnv のシェルフックがディレクトリに入った時点で変数を設定し、出る際に解除することも確認できます。
- Rosetta’s Linux process translation creates `$HOME/.cache/rosetta`. In a test that uses the same fresh directory for HOME and the glob fixture, both shells then report an additional dotfile. The translator also needs descriptors to start an executable. We booted a Debian x86-64 kernel in QEMU and ran the original tests, including the low-descriptor limits, as an unprivileged user. The glibc x86-64-v3 build passed all 116. Two earlier emulated runs hit the four-second readiness timeout for a background Python worker in the hangup test. The final run completed with the original deadline. [Build and sizes](benchmarks.md#session-controls)
- x86-64 では初期の最小イメージに `en_US.UTF-8` がなく、参照 Bash 自身が `雪` を3バイトと数えていました。ロケールを用意し、Linux カーネルごと起動した Debian ゲストで再検証しました。エミュレーターで得た経過時間は実機性能には使っていません。

## 2026-11-23 — Login profiles and completion / ログイン設定と補完

- Debian 13 and Ubuntu 26.04 source `~/.bashrc` from their skeleton `.profile` when `BASH_VERSION` is set. Both set `HISTCONTROL=ignoreboth` there. Ubuntu also defines `ll`. A skipped rc can look like a fast startup. The distribution test copies both files to a temporary home and checks the same history settings and alias lookup as the packaged Bash. A separate PTY test executes the binary with `argv[0]=-bash`, then sends Ctrl-D and checks `.bash_logout`. [Integration tests](../tests/shell.py)
- Debian 13 と Ubuntu 26.04 の標準 `.profile` は `BASH_VERSION` が設定されていると `.bashrc` を読みます。双方で `HISTCONTROL=ignoreboth`、Ubuntu では `ll` の定義まで比較しました。Ubuntu の色判定にある `>&/dev/null` は、無効な分岐に書かれていてもパーサーが受理する必要があります。両ストリームのファイルへの転送と数値の記述子複製をテストしています。[回帰テスト](../tests/shell.py)
- Tonari exposes `BASH_VERSION=5.2.0(1)-tonari` and a read-only six-element `BASH_VERSINFO` for script feature gates. `--version` reports the Tonari version. Debian bash-completion 2.16.0 uses arithmetic on those array elements, global name references and dynamic function scope. With the package's compatibility wrappers and `gh completion -s bash` from GitHub CLI 2.96.0, Tab after `gh iss` inserts `gh issue ` in a native macOS arm64 PTY. Calling the completion function outside the editor also invokes `compopt` outside an active completion on Bash.
- Bash 用スクリプトの版判定には上記の互換値を返し、製品のバージョンは `--version` で表示します。補完ライブラリが別関数で呼び出し元のローカル変数を `unset -v` すると、既定では外側の束縛が再び見えます。`localvar_unset` を有効にした場合も Bash と比較しました。コールバック単体と端末で Tab を押す試験では `compopt` の実行条件が異なります。[起動ファイルの仕様](https://www.gnu.org/software/bash/manual/html_node/Bash-Startup-Files.html)

- On the tested macOS host, `/etc/profile` sources `/etc/bashrc`, which can source `/etc/bashrc_Apple_Terminal`. An isolated `--login -ic` run with `TERM_PROGRAM=Apple_Terminal`, a test `TERM_SESSION_ID` and an explicit `exit` set `SHELL_SESSION_DID_INIT=1` and created the per-session state files on both shells. The Apple script can explicitly write `~/.bash_history` alongside Tonari's native XDG journal.
- テストした macOS の Apple Terminal 用設定でも、専用の一時ホームでセッション初期化と終了処理を実行し、両シェルで `.bash_sessions` 以下のファイルが作られることを確認しました。OS の設定が明示的に書き出す履歴は、Tonari 自身の履歴ファイルとは別に存在します。

## 2026-11-22 · Measuring startup / 起動時間の測り方

A first prompt, a fresh shell running `-c ':'`, and a shell running an external command answer three different questions. The prompt timer includes allocating a pseudo-terminal and reading the prompt. The current `-c` timer starts at `posix_spawn` and ends at `waitpid`. When we changed the launcher, we reran the previous binary alongside the new one, rotating launch order. Use the direct `/usr/bin/true` run to see how much even a small external executable costs on that machine. [Harness](../tools/bench.py) · [Results and timing boundaries](benchmarks.md)

最初のプロンプト表示、何もしない `-c ':'` の起動から終了まで、外部コマンドの実行完了までは、それぞれ別の時間を測っています。プロンプトの計測には疑似端末の作成と表示の読み取りも含みます。現在の `-c` の計測区間は `posix_spawn` から `waitpid` までです。起動方法を変えたときは、旧バイナリも新しい計測器で交互に起動して比較しました。同じマシンで小さな実行ファイルを起動するコストは、`/usr/bin/true` の直接起動で確認できます。

## 2026-11-22 · Choosing the Linux arm64 binary / Linux arm64 配布版の選定

We chose static musl for Linux arm64 to ship a single executable with fast startup. On Debian 13 arm64, the median for `-c ':'` was 0.170 ms with static musl and 0.303 ms with glibc. For 100 builtin file redirections the order reversed, at 0.664 ms and 0.473 ms respectively. Both builds ran the same source. The compiler distribution, libc, link mode and optimization flags differed, so this run measures the combined build choices. The data is from a warm cache on one Apple M1. [Measurements and build command](benchmarks.md)

Linux arm64 では、実行ファイル1本で配布でき、起動が速かった静的 musl 版を選びました。Debian 13 arm64 では `-c ':'` の中央値が静的版 0.170 ms、glibc 版 0.303 ms でした。一方、組み込みのリダイレクト100回は静的版 0.664 ms、glibc 版 0.473 ms でした。同じソースでもコンパイラの配布元、libc、リンク方式、最適化フラグが異なるため、この数値はビルド条件を合わせた結果です。計測環境は Apple M1 の1台で、キャッシュが温まった状態です。

## 2026-11-22 · Starting pipeline stages / パイプの各段を起動する順序

In `cat < feed > data | printf x > feed`, where `feed` is a FIFO, opening the read end can block until the writer starts. Performing that open in the parent would prevent it from launching the writer. Tonari performs blocking opens in the child and starts all stages before waiting. Within each stage it connects the pipe, then applies explicit redirections left to right. Consequently `cmd 2>&1 >data | cat` sends stderr to `cat`, while `cmd >data 2>&1 | cat` sends both streams to the file. Recheck with `test_blocking_fifo_opens_do_not_serialize_a_pipeline` and `test_file_and_descriptor_order`. [Regression tests](../tests/shell.py)

`feed` が名前付きパイプ（FIFO）の場合、`cat < feed > data | printf x > feed` の読み取り側は、書き手が現れるまで `open` で待ちます。ここで親シェルが待つと、後段の書き手を起動できません。Tonari はブロックし得るファイルを子で開き、全段を起動してから終了を待ちます。各段ではパイプを先に接続し、明示的なリダイレクトを左から適用します。`2>&1 >data` なら標準エラーはパイプに流れ、`>data 2>&1` なら標準出力と標準エラーが両方ともファイルに入ります。

The parser accepts UTF-8 command text. The pipe carries the child processes' bytes unchanged. In `test_pipelines`, `printf '\377\000' | cat` produces the bytes `ff 00`.

UTF-8 専用なのはコマンド入力です。子プロセス間を流れるデータはそのまま渡します。`test_pipelines` では `printf '\377\000' | cat` の出力が2バイトの `ff 00` になることを確認しています。

## 2026-11-22 · Redirections on silent builtins / 無出力の組み込みとリダイレクト

`true >data` can skip redirecting stdout, but opening the file has observable effects. It can truncate a file or wait for a FIFO peer. Allocation order also matters. With standard streams open and a descriptor limit of four, Bash 5 truncates `data` before saving stdout fails. With a limit of five it succeeds. Creating a private backup before opening the path could also make `true < /dev/fd/3` see the shell's own backup. These cases apply to a silent builtin with a single file redirection. Recheck with `test_silent_builtin_at_descriptor_limit`, `test_silent_builtin_file_redirections` and `test_silent_builtin_fifo_open`. [Executor](../src/execute.rs) · [Regression tests](../tests/shell.py)

`true >data` は標準出力の付け替えを省けますが、ファイルを開くと切り詰めが起き、FIFO なら相手を待ちます。記述子を確保する順番も互換性に影響します。標準入出力と標準エラーが開いていて記述子上限が4なら、Bash 5 は `data` を切り詰めてから標準出力の退避に失敗します。上限5なら成功します。また、先に退避すると `true < /dev/fd/3` からシェル内部の退避先が見えてしまう場合があります。この最適化を使えるのは、無出力の組み込みにファイルリダイレクトが一つだけある場合です。

## 2026-11-22 · One executable, two names / 実行ファイル1本と二つの起動名

We staged one regular file at `libexec/tonari/bash` and a relative symlink at `bin/tonari` pointing to `../libexec/tonari/bash`. Both paths ran `-c 'printf Tonari | cat'` on macOS, Debian 13 and Ubuntu 26.04, all on arm64. To repeat the check in a staged installation, run `test bin/tonari -ef libexec/tonari/bash` from the prefix and invoke both paths with that pipeline. Shell detection by third-party tools is a separate compatibility question that needs a test with the tool and version concerned. [Distribution decision](../README.md)

`libexec/tonari/bash` に実体を1本置き、`bin/tonari` から `../libexec/tonari/bash` への相対リンクを作って検証しました。arm64 の macOS、Debian 13、Ubuntu 26.04 で、どちらの名前からも `-c 'printf Tonari | cat'` が動きました。再確認するときは配置先のルートで `test bin/tonari -ef libexec/tonari/bash` を実行し、両方のパスで同じパイプラインを起動します。各ツールが Tonari を Bash と判定するかは、そのツールとバージョンで別途検証します。[配布方針](../README.ja.md)

## 2026-11-22 · Dropping an unused macOS library / macOS の未使用ライブラリを外した実験

On an M1 Mac, we built `2874dc8` twice with Rust 1.96.1, native CPU tuning and `panic=abort`, adding `-C link-arg=-Wl,-dead_strip_dylibs` to the second build. `otool -L` confirmed that this removed the libiconv dependency. Both executables were 354,032 bytes. Across three batches of 100 alternating `-c ':'` runs per binary, the flagged build had a lower median once and a higher median twice. We kept the existing linker flags. This is worth revisiting if the dynamic dependencies change.

M1 Mac 上で `2874dc8` を Rust 1.96.1、CPU ネイティブ最適化、`panic=abort` で2回ビルドし、片方にだけ `-C link-arg=-Wl,-dead_strip_dylibs` を加えました。`otool -L` では libiconv への依存が消えましたが、サイズは両方とも 354,032 バイトでした。`-c ':'` を各100回交互に起動する計測を3組行うと、フラグ付きの中央値が速かったのは1組、遅かったのは2組でした。このためフラグの追加は見送りました。動的ライブラリの依存が変わったときに再検討できます。

## 2026-11-22 · Allocations in builtin redirections / 組み込みリダイレクトのメモリ確保

In a static musl arm64 build of `8c0a050`, constructing a one-element vector of descriptor actions for each of 100 `: >/dev/null` commands caused 100 additional 4 KiB memory mappings and unmaps. Keeping the one action on the stack reduced the process totals from 125/124 to 25/24. In two 250-run alternating Debian 13 batches, the stack version took 0.429 and 0.412 ms median. The otherwise identical heap version took 0.734 and 0.689 ms. Compare with `strace -c -e mmap,munmap,fcntl` on a shell running that workload, and `python3 tools/bench.py … --case redirects --runs 250`. Real descriptor backups retain close-on-exec. The short-lived reservation used by a silent builtin closes before shell execution resumes. [Execution path](../src/execute.rs) · [Benchmark](benchmarks.md)

静的 musl の arm64 版で `: >/dev/null` を100回実行すると、記述子操作一つを入れるベクターのために 4 KiB のメモリマッピングと解除が各100回発生しました。要素一つのときだけスタック上に置くと、プロセス全体の mmap / munmap は 125 / 124 回から 25 / 24 回になりました。Debian 13 上で交互に各250回測った2組の中央値は、スタック版が 0.429、0.412 ms、ほかの条件をそろえたヒープ版が 0.734、0.689 ms です。記述子の実際の退避先には close-on-exec を付けています。

## 2026-11-22 · macOS deployment target / macOS のビルド対象

On the M1 Mac, targeting macOS 13 enabled Mach-O chained fixups and saved 400 bytes on `8c0a050`. Across three 150-launch batches at matched binary path lengths, median `-c ':'` was 2.29–2.37 ms with the existing release flags and 2.41–2.45 ms with macOS 13 and optimization level 3. We kept the release settings. To repeat, build the same revision at both settings with `RUSTFLAGS='-C target-cpu=native'`, setting `MACOSX_DEPLOYMENT_TARGET=13.0` for the second build, inspect `otool -l`, and rotate both binaries with the startup benchmark. [Benchmark harness](../tools/bench.py)

M1 Mac で macOS 13 向けにビルドすると、Mach-O の chained fixups が有効になり、実行ファイルが400バイト小さくなりました。同じ長さのファイルパスで各150回起動する計測を3組行うと、`-c ':'` の中央値は既存設定で 2.29〜2.37 ms、macOS 13・最適化レベル3では 2.41〜2.45 ms でした。この結果を受け、ビルド設定は維持しています。

## 2026-11-22 · Pattern matching on Darwin / Darwin のパターン照合

On macOS 27.2.1, the libc pathname glob and fnmatch interfaces disagreed on POSIX character classes. Tonari walks directory components and calls fnmatch for each, so `[[:alpha:]]ord.rs` selects `word.rs` in both pathname and case patterns. Quoted pieces stay literal when adjacent unquoted text supplies a wildcard. Run `cargo test --locked pattern::tests`. [Matcher](../src/pattern.rs)

macOS 27.2.1 では、libc の glob と fnmatch で POSIX 文字クラスの照合結果に差がありました。Tonari はディレクトリごとに fnmatch で判定し、パス名と case 文のどちらでも `[[:alpha:]]ord.rs` が `word.rs` に一致するようにしました。ワイルドカードと隣り合う引用部分はリテラルとして扱います。

## November 29 · Replaying a distribution profile / 配布ビルドのプロファイル再利用

Native profile-guided optimization uses a separate instrumented Tonari to collect branch counts. Two runs of the same workload on one Apple M1 changed the observed probe counts of the shell variable hash table. On revision `287920d` both releases occupied 2,080,720 bytes, but the code sections differed by 64 bytes in length. Reusing the first run’s merged profile with the pinned compiler reproduced its whole signed Mach-O in a fresh Cargo target directory. Save the profile with release evidence when comparing byte sizes or rebuilding an exact artifact. [Build and replay](guide.md#build)

Apple M1 上で同じ入力を実行しても、変数を調べるハッシュ表の初期値によって分岐回数が変わる。各ビルドで生成したプロファイルを対象別の SHA-256 名で保存する。配布物の再現時は、同じリビジョンとコンパイラで保存済みのプロファイルを指定する。別の Cargo ターゲットディレクトリでも署名を含めてバイト単位で一致した。[ビルドと再現手順](guide.ja.md#build)

## 2026-11-22 · Choosing Rust’s release optimization level / Rust リリースビルドの最適化

On the M1 macOS integration build, changing `opt-level` from `3` to `s` saved 82,416 executable bytes. Going to `z` saved another 81,136 bytes but increased elapsed time for 1,000 iterations of `for ((i=0;i<1000;i++)); do :; done` by 24%. Empty-shell timings alone missed this cost. The release profile used `s` after this trial. To repeat it at the same revision, run `cargo build --release --locked` for each level (`3`, `s`, `z`) with `CARGO_PROFILE_RELEASE_OPT_LEVEL` set to the level and `CARGO_TARGET_DIR` set to its corresponding `target/opt-3`, `target/opt-s` or `target/opt-z` directory. Compare the builds with `python3 tools/bench.py target/opt-s/release/tonari --case loop --compare-shell opt-3 target/opt-3/release/tonari --compare-shell opt-z target/opt-z/release/tonari`. [Build conditions and measurements](benchmarks.md#selecting-release-optimization-on-macos--macos-の最適化レベル)

M1 macOS の統合ビルドで最適化レベルを3から `s` にすると 82,416 バイト小さくなりました。`z` はさらに 81,136 バイト小さくなりますが、算術ループ1,000回が `s` より24%遅くなりました。この計測を受け、当時のリリース設定には `s` を採用しました。同じリビジョンで再現するには、`CARGO_PROFILE_RELEASE_OPT_LEVEL` に各レベルを、`CARGO_TARGET_DIR` に対応する出力先を指定して `cargo build --release --locked` でビルドし、上記のコマンドでループを比較します。

## 2026-11-22 · Sharing stdin with child processes / 子に標準入力を引き継ぐ

A shell reading its script from fd 0 shares the stream with commands in that script. For input containing `cat\nremaining\n`, the child must receive `remaining\n`. On a regular file Tonari seeks back over unread buffered bytes before execution. On a pipe the consumed bytes cannot be restored, so Tonari reads only the current command. A named script has a private reader and can use ordinary buffering. The differential test runs both seekable and nonseekable stdin. [Regression tests](../tests/shell.py)

標準入力がスクリプトのとき、同じストリームを子コマンドも読みます。`cat\nremaining\n` の後半は子の入力です。通常ファイルでは先読みした分を実行前にシークで戻せます。パイプでは戻せないため現在のコマンドまで読み、ファイル名を指定したスクリプトには通常のバッファリングを使います。結合テストでは両方の入力を Bash と照合します。

## 2026-11-22 · Here-documents and command substitution / ヒアドキュメントとコマンド置換

A synchronous writer can fill a pipe before its reader starts. Here-documents at most `PIPE_BUF` bytes fit in an empty pipe on the supported systems. Larger documents use an unlinked temporary file that the consumer receives read-only. Command substitution has the complementary dependency. The parent closes its copy of the writer and drains stdout before waiting for the child. Tests cover a 120,000-byte literal here-document and more than 250 KiB of captured output. [Regression tests](../tests/shell.py)

書き手が先にパイプを満たすと、読み手の起動まで進めません。空のパイプに収まる `PIPE_BUF` 以下のヒアドキュメントはそのまま渡し、大きいものは名前を削除した一時ファイルを読取専用で渡します。コマンド置換では親が自分の書き込み口を閉じ、出力を読み切ってから子を待ちます。120,000 バイトのヒアドキュメントと 250 KiB を超えるコマンド置換で検証しています。

## 2026-11-22 · Foreground pipelines and interactive history / フォアグラウンドパイプと対話履歴

An interactive pipeline needs one process group containing all stages. Both shell and child call `setpgid` to cover either scheduler order. When a foreground job stops, the shell saves the job’s terminal settings and takes the terminal back. A pseudo-terminal test suspends a real pipeline, resumes it in the background, foregrounds it, sends Ctrl-C, and checks status 130. A separate two-terminal test checks that a pasted command waits for Enter, a second session can find the first session’s entry, and an excluded command never reaches the journal. [Job control](../src/jobs.rs) · [Regression tests](../tests/shell.py)

対話パイプの全段には共通のプロセスグループが必要です。どちらが先にスケジュールされてもよいよう、親と子の両方で `setpgid` を呼びます。ジョブの停止時には端末設定を保存して制御をシェルに戻します。疑似端末でパイプを停止し、バックグラウンドで再開、再び前面に移して Ctrl-C で終了値 130 になることを確認します。別のテストでは端末を二つ開き、貼り付けの確定、履歴の共有、除外した入力が保存されないことを確認します。

## 2026-11-22 · Repeated PATH lookup / PATH 検索の繰り返し

Bash-compatible command hashing can save time when a persistent shell repeatedly starts an executable near the end of PATH. On macOS arm64, 40 calls with 16 empty directories before the executable took 94.143 ms with hashing disabled and 49.873 ms with hashing enabled. With one directory they took 49.503 and 50.392 ms. Assigning PATH clears the table, including assigning its existing value. A temporary PATH on a command must take precedence over a cached command. Verify the selected path with `hash -t name` and clear the table with `hash -r`. [Benchmark conditions](benchmarks.md#repeated-path-lookup--path-検索の繰り返し)

対話シェルなど同じプロセスから PATH の後方にある実行ファイルを繰り返し起動する場合、Bash 互換のコマンド検索キャッシュが効きます。macOS arm64 では、空のディレクトリ16個を先に並べたとき、40回の呼び出しが94.143 ms から49.873 ms に短縮されました。ディレクトリが一つの場合は49.503 ms と50.392 ms でした。同じ値でも PATH を代入するとキャッシュを破棄します。コマンドの前に一時的な PATH を指定した場合は、その PATH で検索します。`hash -t name` で記録されたパスを確認でき、`hash -r` で消去できます。[計測条件](benchmarks.md#repeated-path-lookup--path-検索の繰り返し)

## 2026-11-22 · Allocation size when reading nvm / nvm 読み込み時のメモリ確保

In the static musl release, sourcing nvm 0.40.5 with `--no-use` triggered 504 `mmap` and 500 `munmap` calls. An instrumented scratch build traced allocation requests alongside system calls. Initial four-element vector allocations frequently requested 128 bytes for command words, 160 for parts of a word, and 416 for statements. Reserving two slots for words and parts and one for a statement list reduced the counts to 309 and 305. The vectors still grow for larger inputs. Compare `strace -c -e mmap,munmap tonari --norc --noprofile -c '. "$1" --no-use' probe /path/to/nvm.sh` with an empty `NVM_DIR` and `python3 tools/bench.py … --case nvm --nvm-script …`. [Elapsed time and sizes](benchmarks.md#parser-allocation-experiment--パーサーのメモリ確保)

静的 musl 版で nvm 0.40.5 を `--no-use` で読み込むと、`mmap` が504回、`munmap` が500回発生しました。計測用ビルドでアロケータとシステムコールを突き合わせると、ベクターの初回確保でコマンドの単語に128バイト、単語の展開部分に160バイト、文リストに416バイトを要求していました。初回を単語・展開部分は2要素、文リストは1要素にすると、`mmap` / `munmap` は 309 / 305 回になりました。長い入力では必要に応じてベクターが拡張されます。

## 2026-11-22 · Threads and interactive latency / スレッドと入力の応答時間

Threads are an option for independent work such as reading a large history journal. In `76cc5f1` the first printable key triggered a synchronous journal refresh and prefix search. On the M1, 100,000 entries put the median first redraw above 20 ms. An experiment with background loading should also measure Enter and Tab, since either can run shell code. Command and process substitutions currently fork and continue interpreting Rust code in the child. POSIX restricts the operations available to that child if other threads are live at the fork. A worker scoped to editing could finish before any such fork, including one triggered by a completion function. [First-key measurements](benchmarks.md#first-key-history) · [Command substitutions](../src/subshell.rs) · [POSIX fork](https://man7.org/linux/man-pages/man3/fork.3p.html)

大きな履歴の読み込みなど、独立した仕事にはスレッドを使える。`76cc5f1` では最初の文字を受け取ってから、履歴を同期的に読み込み、入力に合う候補を探していた。M1 では10万件で再描画までの中央値が20 msを超えた。バックグラウンド化を試す際は、シェルコードが動き得る Enter や Tab で待たされる時間も測る。コマンド置換やプロセス置換では、fork した子が Rust の実行系を引き継ぐ。ほかのスレッドが動いている状態で fork すると子で安全に呼べる処理が制限されるため、編集に限定したワーカーなら、補完関数を含めてそうした fork の前に終了させる設計が考えられる。

The editor now draws the typed character first and checks for incoming keys between buffered journal reads. A pending key pauses the read at a complete record boundary. Ctrl-R can request the full journal immediately. Reading a fixed snapshot of the append-only file and publishing only newline-terminated records lets a user type while another session is appending. The PTY regression covers a writer holding the exclusive lock midway through a row. The updated M1 release reduced the median initial redraw with 100,000 rows to 0.036 ms. The corresponding Tab and Enter trials include the time for completion and command execution. [Measurements](benchmarks.md#first-key-history) · [Regression tests](../tests/shell.py)

エディターは入力した文字を先に描画し、履歴をバッファ単位で読む合間にキー入力を確認する。次のキーが来たら読み込みを中断し、直前に確定したレコードの境界から再開する。Ctrl-R はその場で全履歴を読み込める。追記型ファイルを開始時点の長さまで読み、改行で完結した行だけを採用するので、別端末が書き込みロックを持っている最中も入力できる。疑似端末テストでは実際に別の書き手を行の途中で止めて検証した。10万件の初回再描画は M1 で中央値 0.036 ms となり、Tab の補完と Enter による実行完了までの時間も確認した。

## 2026-11-22 · First Tab and typing during history lookup / 最初の Tab と履歴検索中の入力

The first Tab needs the longest common prefix and whether the match is unique. Tonari reads native filename and command candidates until both answers are settled. It can skip filesystem metadata for names that would leave those answers unchanged. The next Tab reads the directory again and sorts the list for display, so additions between keypresses are visible. Simple Bash registrations such as `complete -f` use the same lookup. Shell functions and external completion commands run when invoked and can still delay the following key. [PTY regression](../tests/shell.py) · [Timing and reproduction](benchmarks.md#completion-latency)

最初の Tab で必要なのは、全候補に共通する先頭の文字列と、候補が一つかどうかの二つ。ファイル名とコマンド名の補完は、その答えが確定したところで探索を終える。結果を変え得ない候補への属性照会も省く。次の Tab で一覧を表示するときはディレクトリを読み直すので、キー入力の間に作成したファイルも一覧に現れる。`complete -f` も同じ実装を使う。シェル関数や外部コマンドを呼び出す補完では、その実行中は次の打鍵が待つことがある。

The editor draws new text before scanning shared history for an older suggestion. It polls for input between blocks of 4,096 entries and reuses the previous match or miss as the prefix grows. A journal update invalidates that result. To test perceived latency, time the typed character and the eventual suggestion separately. For Tab, queue a printable character immediately after it, time its arrival at the PTY, and verify the final line includes the completion followed by that character. [Benchmark driver](../tools/bench_completion.py)

共有履歴をさかのぼるときは、まず入力文字を表示し、4,096 件ごとに次の打鍵が来ているか確認する。入力が前回の続きなら、一致した位置や候補がなかった結果を再利用する。履歴が追記されたときは改めて調べる。応答時間の計測では、文字が見える時点と候補が見える時点をそれぞれ記録する。Tab には直後にもう一文字を送り、疑似端末にその文字が返るまでを測り、補完後の位置に入ったことも確認する。

On November 22 the second Tab printed a static candidate list beneath the command line. The user could extend the prefix and press Tab again. The November 24 picker added live filtering and row selection. Full-list benchmarks need to drain terminal output and verify each candidate, since a first-Tab benchmark exercises only prefix insertion. Readline's confirmation and pager settings affect what Bash emits. [Second-Tab benchmark](benchmarks.md#completion-listing)

11月22日時点では、2回目の Tab で入力行の下に候補を一覧表示した。文字を足してもう一度 Tab を押すと、新しい接頭辞で補完できた。11月24日には、一覧を開いたまま絞り込み、候補を選ぶ操作が加わった。全件表示の計測では端末出力を読み切り、全候補が届いたかを確認する。Bash では、件数確認とページ送りの設定によって出力範囲が変わる。

## 2026-11-22 · Parameter trimming inside scripts / スクリプト内の接頭辞・接尾辞の除去

A file benchmark that included shell startup made a path-processing loop on the M1 look almost tied with Bash. Timing the same file after both interpreters were ready exposed a slower operation inside Tonari. Parameter trimming tried libc fnmatch at successive UTF-8 boundaries even for a fixed suffix such as `.log` or a delimiter such as `*/`. A fixed literal can be tested at the appropriate end once. With a single star at the outer edge, matching the literal at each candidate boundary preserves the order for the shortest and longest matches. Patterns with quoting, brackets, or other wildcards continue through the general matcher. The unit test checks all four removal operators against that matcher across repeated, overlapping and multibyte delimiters. Run `cargo test --locked trim_boundaries`. [Started-shell and whole-script results](benchmarks.md#script-execution)

M1 のファイル名加工ループは、シェル起動込みだと Bash とほぼ同じだった。起動後に同じファイルを読ませると、Tonari は固定の拡張子 `.log` や `*/` に対しても、文字境界ごとに libc の fnmatch を呼んでいた。固定文字列は端で一度だけ照合する。外側に星が一つある場合は、最短・最長に応じて文字境界を順にたどり、区切り文字列を直接比較する。テストでは繰り返し・重なり・日本語を含む値について、4種類の除去演算子の境界を従来の照合結果と比較した。

## 2026-11-22 · Command substitution and sequential launch / コマンド置換と連続起動

For a single builtin `printf` with literal or ordinary variable arguments, Tonari sends the formatter's bytes to a buffer in a private shell session. This preserves the scope of `%n` and `-v`. Function overrides, explicit redirections and process-dependent arguments such as `$BASHPID` take the ordinary subshell path. On macOS a simple external command can write directly into the capture pipe. The parent drains that pipe before waiting and still collects the child's actual exit status. The shell tests cover inherited stdin, separate stderr, output beyond the pipe capacity, trailing newlines and exit status 23. [Substitution tests](../tests/shell.py) · [Measurements](benchmarks.md#capture-and-spawn)

単独の組み込み `printf` で引数がリテラルや通常の変数なら、独立したシェル状態で書式処理し、結果をメモリに受け取れる。`%n` や `-v` の代入は親に漏れない。同名の関数、明示的なリダイレクト、`$BASHPID` などを含む式は従来のサブシェルで評価する。macOS の単純な外部コマンド置換では、実行先の標準出力を直接パイプにつなぐ。親は読み切ってから子の終了を待つ。入力の継承、標準エラー、パイプ容量を超える出力、末尾の改行、終了値 23 をテストした。

On Linux a resolved, unredirected foreground executable can use `posix_spawn` with its existing argument and environment vectors. Consecutive commands can reuse the encoded environment when the shell's exported changes match. Command-prefix assignments receive their own environment. A plain external command already used the OS spawn path before this change. The native C control performs exactly 16 launches and 16 waits on the same executable and checks all child statuses. On Linux, tracing the final binary showed 16 execs of `/usr/bin/true` for that loop and zero child launches for the builtin substitution loop. The exported-environment case checks the output of 16 real `printenv` processes. [Native control](../tools/bench_spawn.c) · [Script driver](../tools/bench_scripts.py)

Linux では、実行パスが確定したリダイレクトなしのフォアグラウンドコマンドに、用意した引数と環境を直接渡せる。export された変更が同じなら環境の再構築を省ける。コマンドの直前だけに付けた代入は個別に扱う。素の外部コマンドは旧版でも OS の高速起動経路を使っていた。C の対照では同じプログラムを起動するたびに終了を確認し、これを16回繰り返す。最終バイナリの Linux トレースでは外部コマンドのループで `/usr/bin/true` の exec が16回あり、組み込みコマンド置換のループでは子の起動は0回だった。環境変数を含む項目では、16個の `printenv` が実際に値を受け取ったことを出力で確認する。

## 2026-11-22 · UTF-8 paths and Bash patterns / UTF-8 のパスと Bash のパターン

In a UTF-8 locale Bash counts `😀`, `👍🏽`, `🇯🇵` and `👩‍💻` as 1, 2, 2 and 3 characters respectively. Length, slices, pathname `?`, parameter substitution and regex captures now have differential tests using those strings. Bash 5.2.37 and 5.3.9 return status 2 on an invalid regex and retain the preceding captures. Ubuntu's Bash 5.3.9 additionally prints a diagnostic. Tonari follows 5.2.37 for that diagnostic. Tonari retains the last successfully compiled POSIX extended regular expression per session. Pathname expansion can use the matching directory entry itself as evidence of existence. A literal suffix or trailing slash still requires a filesystem check. [Regression tests](../tests/shell.py) · [Timing results](benchmarks.md#capture-and-spawn)

UTF-8 ロケールの Bash では `😀`・`👍🏽`・`🇯🇵`・`👩‍💻` の文字数は順に 1・2・2・3 になる。長さ、部分文字列、ファイル名の `?`、パターン置換、正規表現のキャプチャを同じ入力で比較した。無効な正規表現では Bash 5.2.37 と 5.3.9 の両方が以前のキャプチャを保持して終了値 2 を返し、5.3.9 ではエラーも表示する。Tonari の診断は 5.2.37 に合わせた。同じ正規表現の反復ではコンパイル済みのものを一つ再利用する。グロブの最後の要素がディレクトリ列挙で見つかった場合は存在を再照会しない。後続の固定パスや末尾のスラッシュには引き続きファイルシステムの判定を使う。

<a id="align-string-work"></a>
## 2026-11-22 · Applying Align's launch and string experiments / Align の起動・文字列処理の実験を応用

Align commit `b99015ec` measured Linux launches while varying the parent's resident memory. Its native-process contract requires a private child stack and staging for features such as descriptor-backed executable images. Tonari can use the OS spawn interface for ordinary external commands. In a Linux arm64 trace, a plain two-external-command pipe already used two shared-VM launches. With `|&` the old build used one ordinary fork and one shared-VM launch. The updated build used two shared-VM launches. A simple external command substitution also switched from one ordinary fork to one shared-VM launch. Inspect `../align/docs/impl/49-native-process-contract.md` and `../align/crates/align_runtime/src/process_launch/darwin.rs` at `0984346c`. [Timing and reproduction](benchmarks.md#align-experiments)

Align の `b99015ec` は親の常駐メモリ量を変えて Linux の子プロセス起動を測った。Tonari の通常の外部起動には OS の spawn を使える。Linux arm64 でトレースすると、外部コマンド同士の通常の `|` は旧版から両段とも共有 VM を使っていた。`|&` では旧版の左段だけが通常の fork だったので、その段も spawn にした。単純な外部コマンド置換も同じ方法で起動する。パイプ先で起動エラーを受け取れるように、spawn が成功するまで元のパイプ端を保持する。ジョブ制御や FIFO のオープンを伴う経路は個別に扱う。

Testing with one 16 MiB unexported variable exposed a second cost. Builtin substitutions copied unrelated shell variables even when `printf` only formatted output. The formatter can borrow those variables and make a private copy on the first assignment through `%n` or `-v`. A compound substitution already owns its session after `fork`. It can write to that session directly. The regression suite checks variable and directory isolation, stderr routing, missing executables, pipefail, and the exit status of substitutions. [Executor and shell tests](../tests/shell.py)

16 MiB の未エクスポート変数を持たせると、出力するだけの `$(printf …)` でも無関係な変数をすべてコピーしていた。読み出しだけなら共有し、`%n` や `-v` が書き込むときに初めて変数を分離できる。複合コマンド置換は fork の時点でプロセスが分かれているため、子の中でセッションを複製する手間も省ける。テストでは変数・作業ディレクトリの分離、標準エラーの行き先、起動失敗、pipefail、置換の終了値を確認する。

Align's delimiter-search and field-splitting work (`f5633ac6`, `36008542` and `63b521f1`) separates finding delimiter positions from materializing the fields. Tonari's word expansion and `read` now visit the separator spans in the original string. For one Unicode scalar they use Rust's character search. For a trim such as `${path##*/}`, one search for the literal delimiter gives the cut position. Shell-specific quoting, IFS whitespace and non-whitespace separators, and the final variable of `read` keep their own rules. [Field expansion](../src/word.rs) · [Pattern trimming](../src/pattern.rs)

Align の区切り検索とフィールド分割を参考に、Tonari でも非引用の変数展開と `read` で元の文字列の区切り位置を走査するようにした。区切りが1文字なら Unicode 文字の検索を使う。`${path##*/}` のような展開は固定の区切りを直接検索できる。引用、IFS 空白と通常の区切りの違い、`read` の最後の変数に残りを渡す処理は、シェルの規則に従う。

One UTF-8 difference is reproducible with `IFS=' 木'; v='a 木b'; set -- $v`. In a UTF-8 locale, macOS GNU Bash 5.2.37 produced two extra empty fields, while Debian Bash 5.2.37 and Ubuntu Bash 5.3.9 left two UTF-8 continuation bytes at the start of the second field. Tonari consumes the whole separator and produces `a` and `b`. The regression test records that UTF-8 behavior explicitly.

`IFS=' 木'; v='a 木b'; set -- $v` では参照先の Bash 同士にも差がある。UTF-8 ロケールの macOS 版 Bash 5.2.37 は空の引数を二つ余分に返し、Debian 5.2.37 と Ubuntu 5.3.9 は第2引数の先頭に UTF-8 の継続バイトを二つ残した。Tonari は区切りを一文字として消費し、引数 `a` と `b` を返す。この UTF-8 の扱いを回帰テストに記録した。

## 2026-11-22 · Borrowing completion words and reusing case patterns / 補完候補の読み出しと case パターンの再利用

Align's `36008542` finds literal split fields in one traversal, and `076459f6` borrows text after classifying it. Tonari can apply both ideas to `complete -W`. A registered literal list keeps its original string. Tab reads slices using the current `IFS`. For the first Tab, the editor needs only the common prefix and whether the match is unique. It can stop once two distinct matches share exactly the typed prefix. A second Tab collects the matching words for display. A duplicate alone cannot establish ambiguity. `compgen -W` continues to emit duplicates in source order. Quoted words, substitutions and variable references go through shell expansion when completion runs. [Completion implementation](../src/completion_spec.rs) · [PTY measurements](benchmarks.md#completion-and-case)

Align の `36008542` は文字列を1回走査して分割し、`076459f6` は中身を判定してから元の文字列を参照する。Tonari の `complete -W` でも、固定リストは元の文字列を保持し、Tab を押したときの `IFS` で区切る。最初の Tab で必要なのは共通部分と候補が一意かどうかだけ。異なる2候補の共通部分が入力済みの文字列まで縮めば、残りを調べずに答えを返せる。同じ候補が2回出ても曖昧とは扱わない。2回目の Tab で初めて一覧を作る。`compgen -W` の出力順と重複は保持する。変数やコマンド置換、引用のあるリストは補完する時点で展開する。

Align's constant prefix/suffix experiments (`4d556508`, `../align/bench/string_predicates`) compare fixed predicates with a dynamic control. In Tonari, a shell pattern with a single unescaped `*` and two literal edges can use the same idea. Matching the suffix against the remainder after the prefix prevents `ab*ba` from matching `aba`. Directory traversal prepares the matcher once per component and checks the leading-dot rule separately. A parsed `case` shares its arms across loop iterations and function calls. It prepares static patterns once, including the native pattern string for character classes. Variable and command substitutions still run in order, only when execution reaches their arm. Regression tests compare overlapping edges, emoji, quoted wildcards and skipped substitutions with Bash, and compare the matcher against libc with and without `FNM_PERIOD`. [Shell tests](../tests/shell.py) · [Matcher tests](../src/pattern.rs)

Align の固定接頭辞・接尾辞の実験を参考に、前後が固定文字列で `*` が1個のパターンを直接判定する。先頭を照合した残りに対して末尾を調べるので、`ab*ba` は `aba` に一致しない。ファイル名展開ではディレクトリの各要素で判定方法を1回だけ選び、先頭がドットの名前には `dotglob` の設定を適用する。`case` はループや関数の呼び出しをまたいで分岐を共有し、文字クラスを含む固定パターンも一度だけ準備する。変数やコマンド置換は、それを含む分岐に到達した時点で順に展開する。引用したワイルドカードや絵文字、実行されない置換は Bash と比較し、先頭ドットの扱いは libc の結果とも照合した。

When the inherited collation is explicitly `C` or `POSIX`, pathname expansion can sort its existing UTF-8 strings in byte order. Converting every path into a C string and back added work on each expansion. Other locales retain libc collation. On macOS, `雪` sorted after `z` in `C` and before `A1` in `en_US.UTF-8` in both shells. The differential test varies `LC_ALL`, `LC_COLLATE` and `LANG` to exercise their precedence. [Regression tests](../tests/shell.py)

継承した照合順序が明示的に `C` または `POSIX` なら、ファイル名は UTF-8 の文字列のままバイト順でソートできる。各パスを C 文字列に変換して戻す処理を省いた。ほかのロケールでは libc の照合順序に従う。Mac で `雪` は両シェルとも `C` では `z` の後、`en_US.UTF-8` では `A1` の前に並んだ。回帰テストでは `LC_ALL`・`LC_COLLATE`・`LANG` の優先順位も検証している。

GNU ld 2.45.1 and LLD 22.1.3 produced 1,053,040-byte and 1,006,088-byte Linux arm64 executables from the same source with packed relative relocations. The build recipe now uses LLD. `readelf -Wl` showed 64 KiB load alignment, GNU RELRO, and no program interpreter. `readelf -d` showed RELR entries, PIE and no shared-library dependencies. Runtime tests used a 4 KiB-page Linux VM. [Build recipe](benchmarks.md#linux-arm64-static-pie)

同じソースを相対再配置圧縮付きでリンクすると、Linux arm64 版は GNU ld 2.45.1 で 1,053,040 バイト、LLD 22.1.3 で 1,006,088 バイトだった。配布用ビルド手順に LLD を採用した。ELF のロードセグメントは 64 KiB 整列で、GNU RELRO と PIE を保持し、外部の動的ローダーや共有ライブラリを要求しない。実行テストにはページサイズ 4 KiB の Linux VM を使った。

## 2026-11-22 · Timing external pipelines and case separately / 外部パイプラインと case の時間を切り分ける

With two external commands and job control off, Tonari lowers `|&` to the final `2>&1` redirection on the left stage. Both output streams use the same pipe writer. In an independent control a Python parent launched the system `printf` and `cat` directly with the same descriptors. Most of the Mac/Debian timing gap persisted, particularly in the interval after submitting both launches until both children had finished. A second test with a minimal native executable timestamps entry to `main`. The shell can influence how it launches a program, but these experiments do not attribute the gap to a particular part of the kernel or dynamic loader. [Executor](../src/execute.rs) · [Timings and conditions](benchmarks.md#pipe-process-timing)

外部コマンド2個、ジョブ制御なしの条件では、Tonari は `|&` を左段の最後の `2>&1` として扱い、標準出力と標準エラーを同じパイプにつなぐ。Python 親プロセスから OS の `printf` と `cat` を直接起動しても Mac と Debian の時間差は大きく、特に2個の起動要求から戻った後、両方の終了を確認するまでに差が出た。別の小さなネイティブ実行ファイルでは、子が `main` に入る時刻も切り分けた。カーネルと動的ローダーの内訳を特定するには、この計測とは別の観測が必要になる。

Debian's `case` benchmarks run entirely inside the interpreter. The fixed prefix/suffix path compares UTF-8 bytes; a bracket pattern uses libc `fnmatch` and builds a C string for the input. Comparing `src/u*.rs` and `src/[u]*.rs` keeps the input, matched set, branch position and body identical. Filename expansion additionally visits directory entries, materializes matching paths, sorts them and, in the `set --` fixture, replaces the positional parameters. Selectivity changed the ranking against Bash in the 512-file fixture. [Matcher](../src/pattern.rs) · [Matched controls](benchmarks.md#pipe-process-timing)

Debian の `case` 計測はシェル内で完結する。接頭辞と接尾辞が固定なら UTF-8 のバイト列を比較し、角括弧を含むパターンでは入力を C 文字列にして libc の `fnmatch` を呼ぶ。`src/u*.rs` と `src/[u]*.rs` を比較すると、入力・一致集合・分岐位置・実行内容を揃えられる。ファイル名展開にはさらにディレクトリ走査、一致したパスの生成とソートがあり、今回の `set --` では位置引数も入れ替える。512ファイルのうち全件を返す条件と1件を返す条件で Bash との順位が入れ替わった。

## 2026-11-22 · Launch work inside external Mac commands / Mac の外部コマンド内で生じる起動コスト

The earlier timestamp at C `main` covered both kernel and user-space startup. Direct traces of the two external tools now identify part of that time on the user-space side. For each utility, the median libSystem initializer time was about half of the median dyld launch interval. Apple's libSystem source initializes pthread, libc, malloc and libdispatch there. An independent Instruments trace of a minimal `true` clone in Apple Developer Forums reported 454 µs of libSystem initialization within an 893 µs executable launch. Apple's WWDC22 session explains the dependency loading, fixups, initializers, reuse of cached launch work and page-in linking. The measurements do not apportion the remaining Mac/Linux difference. [Our traces](benchmarks.md#macos-child-loader) · [Apple libSystem initialization](https://github.com/apple-oss-distributions/Libsystem/blob/main/init.c) · [Independent CLI trace](https://developer.apple.com/forums/thread/813195) · [WWDC22 session](https://developer.apple.com/videos/play/wwdc2022/110362/?time=916)

前回は C の `main` の先頭で時刻を取った。今回は OS 付属の `cat` と `printf` を直接トレースし、両方で dyld の起動区間の中央値のおよそ半分を libSystem の初期化が占めることを確認した。Apple が公開する初期化コードにはスレッド、C ライブラリ、メモリアロケータ、libdispatch の準備がある。Apple Developer Forums で公開された `true` 相当の CLI の測定でも、起動区間 893 µs のうち libSystem 初期化が 454 µs だった。WWDC22 の解説には依存ライブラリのマッピング、アドレス修正、初期化と、キャッシュやページ読み込み時の最適化が載っている。この固定費は各外部コマンドのプロセス内で生じる。

## 2026-11-22 · Matching directory entries before copying / ファイル名をコピーする前に照合

Literal punctuation in the first segment of a shell word cannot be inside an active bracket expression. Keeping its hyphen unescaped lets `item-000*.txt` use the prefix/suffix matcher. Ordinary pathname globs now borrow the directory entry until the next `readdir` call. They validate UTF-8 and allocate the output path for matches only. Character classes can pass the original NUL-terminated name to `fnmatch`. The `.` and `..` entries, hidden-file rules and invalid UTF-8 have regression coverage. On musl, the emitted backslash inside a simple bracket list such as `[a"-"z]` could also turn a quoted hyphen into a range. Moving that literal to the leading position gives the Bash result for such lists. [Implementation](../src/pattern.rs) · [Bash comparisons](../tests/shell.py) · [Timings](benchmarks.md#borrowed-glob-names)

単語の先頭の固定部分では文字クラスはまだ開いていない。ハイフンをそのまま保持すると、`item-000*.txt` は前方・後方の文字列比較で処理できる。通常のファイル名展開はディレクトリ内の名前をその場で照合し、一致したものだけ UTF-8 を確認してパスを作る。文字クラスの照合でも OS が返した NUL 終端名を直接使える。ドットで始まる名前、特殊なディレクトリエントリ、UTF-8 で表せない名前も回帰テストに含めた。Linux 配布版の musl では、単純な角括弧の列挙中に引用したハイフンを先頭に移すことで、範囲記号との誤認も防いだ。

## 2026-11-22 · Spawning external commands with ordered descriptor copies / 記述子の複製を伴う外部起動

An external program with a trailing `2>&1` used to fork the shell and set up its streams before exec, even in a noninteractive script with a known executable path. Tonari can pass those descriptor copies to `posix_spawn`. It connects the pipe ends first, then applies the command's copies from left to right. Only copies between distinct standard descriptors qualify. The shell can safely retry these in an ordinary child if spawn fails, so missing-command and permission diagnostics go to the requested stream. The ordinary child also handles file opens that can truncate a file or block on a FIFO, and foreground jobs that need terminal control. The regression test covers both redirect orders, the receiving end of a pipe, a closed source fd and failed launches. [Implementation](../src/execute/spawn.rs) · [Test](../tests/shell.py) · [Apple spawn manual](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man2/posix_spawn.2.html)

非対話スクリプトで外部コマンドの出力をまとめるとき、実行パスが確定していても、従来は Tonari 自身を fork してから `2>&1` を設定していた。標準記述子同士の複製は OS に起動と一緒に渡せる。パイプを接続してから指定順に複製し、起動に失敗したら通常の子プロセスで同じ接続を作って診断を出す。ファイルを切り詰めるリダイレクトや FIFO のオープン、端末制御を伴うジョブは従来の経路で処理する。この変更で Mac の単体コマンド・パイプ受信側の両方が短縮した。外部2本をつなぐ通常の `|&` は以前から spawn 経路を使い、その先には実行ファイルごとの dyld とライブラリ初期化の時間がある。 [計測条件と結果](benchmarks.md#external-descriptor-copies) · [Instruments の記録](benchmarks.md#macos-child-loader)

One smaller prototype used Rust's `Command::spawn` for standalone `2>&1`. On this Mac, an executable text file containing `printf plain; exit 17` with no shebang then ran successfully, while the previous Tonari route returned 126. The native spawn route preserved that error path at the time. GNU Bash ran the text and returned 17. At the November 29 revision (`3bc070c`), Tonari also printed `plain` and returned 17 with `./script 2>&1; exit $?`.

Rust の `Command::spawn` をそのまま使う小さい試作では、先頭にシバンがない実行可能なテキストまで起動方法が変わった。この Mac では内容が `printf plain; exit 17` のファイルを `./script 2>&1; exit $?` で試すと、試作と GNU Bash は17、旧版と採用した実装は126を返した。11月29日の版（`3bc070c`）では同じ入力で Tonari も `plain` を出力し、17を返した。

## 2026-11-22 · Faster pathname expansion / ファイル名展開の高速化

For `*/*.rs`, the next slash requires a directory. The directory entry already reports a type on APFS and many Linux filesystems. Skip known non-directories before matching or building a pathname. Symlinks and unknown types still go through normal lookup. Recursive traversal uses the same directory reader. On Linux it reads 32 KiB per `getdents64` call and visits names inside each returned batch. Align's file-descriptor scan uses the same record-length approach. On macOS, a names-only trial favored the existing `readdir` reader. In a warm 512-file directory, 50 scans took about 9.4 ms using `readdir` and about 28.5 ms using `getattrlistbulk` with `ATTR_CMN_NAME | ATTR_CMN_RETURNED_ATTRS` and a 32 KiB buffer. [Directory reader](../src/pattern/directory.rs) · [Linux directory entry ABI](https://man7.org/linux/man-pages/man2/getdents.2.html) · [Workloads and syscall counts](benchmarks.md#path-expansion-order)

複数階層のワイルドカードは、次のスラッシュを通れない通常ファイルをディレクトリエントリの型で早めに除外できる。シンボリックリンクと型が不明な項目は探索候補に残す。Linux 版は Align のファイル記述子走査と同様に、OS がまとめて返したレコードを長さに従って読み進める。Mac の APFS で名前だけを集める実験では、512件を50回読むのに `readdir` が約9.4 ms、`getattrlistbulk` が約28.5 ms だったため、Mac は既存の読み取り API を使う。

A pattern made entirely of literals and stars can match its fixed prefix and suffix first, then find each intervening literal in order in the remaining gap. Consuming each literal prevents overlapping matches. `?`, bracket expressions and escaped patterns still go through the locale-aware matcher. The native-matcher test covers adjacent stars, overlapping literals, leading dots, and UTF-8 characters. [Pattern matcher and differential tests](../src/pattern.rs)

固定文字列と複数の `*` からなるパターンは、先頭・末尾の固定部分を外してから、その間の文字列を順に探す。各部分の一致位置を消費してから次へ進めるので、同じ文字を二重に使わない。`?` や文字クラスの処理では従来のロケール対応の照合を使う。

Sorting the same 512 multilingual names repeatedly was expensive on the Mac. Computing a fresh `strxfrm` key per pathname took 47.3 ms for 30 expansions versus 47.2 ms with the previous comparison sort in a paired 18-sample trial. The retained optimization remembers the indices of just one sorted list. Every expansion reads the directory and matches the current pattern. Before reusing the indices it verifies the collation mode and every byte of every matched pathname in enumeration order, including name boundaries. A changed name, order or count triggers a new sort. For 32–2,048 paths with at most 64 KiB of name bytes including terminators, the retained tables use at most 80 KiB of payload on 64-bit targets. Other list sizes sort directly. The end-to-end test compares complete NUL-delimited Bash output across a same-length rename, creation and deletion in one shell. [Ordering code](../src/pattern/order.rs) · [Bash comparisons](../tests/shell.py) · [Apple collation API](https://developer.apple.com/library/archive/documentation/System/Conceptual/ManPages_iPhoneOS/man3/strxfrm.3.html)

Mac で多言語名512件を30回展開すると、各回で照合キーを計算する試作は47.3 ms、従来の比較ソートは47.2 ms だった。採用版は直前1組の並べ替え順を保持する。毎回ディレクトリを読み、今回一致したパスのバイト列・名前の区切り・取得順・照合方式がすべて合う場合に再利用する。32〜2,048件、終端込みで名前が64 KiB以内のリストが対象で、64ビット環境で保持する名前と順序表の合計は最大80 KiB。同じ長さのファイル名への改名、作成、削除を同一シェルで行い、全件の順序を Bash と比較した。

Apple's libc implementation of `strcoll_l` converts both multibyte operands and calls `wcscoll_l` for each comparison. On a Mac with a UTF-8 character locale, Tonari can convert each pathname once to NUL-terminated Darwin wide characters. It then compares those strings with libc's `wcscoll` and uses the original bytes to break ties. Names above the stored-order limit can also use this conversion for a single sort. The wide-character buffer lives only for that sort. Both the old Tonari and GNU Bash agreed with the new output on 128 names with accents, combining marks, ligatures, Japanese characters and emoji under English, French, Japanese and Swedish UTF-8 locales. The comparisons also covered mixed C and English locale categories. [Apple strcoll source](https://github.com/apple-oss-distributions/Libc/blob/main/string/FreeBSD/strcoll.c) · [Apple conversion routine](https://github.com/apple-oss-distributions/Libc/blob/main/locale/FreeBSD/collate.c)

Apple の libc は文字列を比較するたびに両方をワイド文字へ変換している。Mac の UTF-8 ロケールでは、Tonari が各パスを一度だけ変換し、同じ照合関数で並べ替えると初回にも効果がある。照合順位が等しい場合は元のバイト列を比べる。保持する件数の上限を超えた場合も、その回のソート中だけ変換領域を使える。英語・フランス語・日本語・スウェーデン語の UTF-8 と、C を混ぜたロケールで、128件すべての順序が旧版・GNU Bash と一致した。

## 2026-11-22 · Quoting in wildcard patterns / ワイルドカード内の引用

Bash treats a quoted character inside a bracket list as a literal member. On Linux with musl, the previous matcher admitted a backslash as well as an asterisk for `x["*"]*.txt`. On Darwin it missed files beginning with a literal open bracket when an unclosed `[` was followed by an active star. Tonari now parses lists that contain escapes and patterns that contain an unclosed bracket. With `nullglob`, a lone unclosed bracket in a pathname component is literal. The differential test creates filenames containing metacharacters, whitespace, a backslash and emoji. It compares the count and NUL-separated bytes of the arguments in 839 cases under both C and UTF-8 character settings. Run `REFERENCE_BASH=/path/to/bash python3 tests/shell.py target/release/tonari -k glob_escaping`. [Matcher](../src/pattern/bracket.rs) · [End-to-end tests](../tests/shell.py)

Linux の musl 版では、`x["*"]*.txt` が `x` の直後にバックスラッシュのある名前にも一致していた。Mac では、閉じていない `[` に続く `*` を展開すると、一致するはずの名前を取りこぼしていた。Tonari は引用を含む角括弧と閉じていない角括弧を自分で解釈する。`nullglob` を有効にしても、パスの一区間に閉じていない角括弧だけがある場合は元の文字列を引数に残す。回帰テストは記号・空白・改行・バックスラッシュ・絵文字を含む実ファイルを作り、C と UTF-8 の各文字ロケールで839通りを Bash と照合する。表示の見た目に左右されないよう、引数の個数と NUL で区切ったバイト列を比較する。

For a quoted operand in a POSIX collating or equivalence symbol, the references differ. In the C locale `case a in [[."a".]])` matches on Ubuntu Bash 5.3.9. The 2026-11-29 native M1 check also matched on Bash 5.3.20. Tonari now follows both 5.3 releases. Debian Bash 5.2.37 gives a different result.

POSIX の照合要素や等価クラスの中身を引用した場合は参照版同士で結果が異なる。C ロケールで `case a in [[."a".]])` は Ubuntu の Bash 5.3.9 で一致する。2026-11-29 の M1 実機でも Bash 5.3.20 は一致した。Tonari は両方の 5.3 に合わせた。Debian Bash 5.2.37 は異なる結果になる。

## 2026-11-22 · Signals and job exit status / シグナルとジョブの終了値

A foreground program keeps the terminal until it stops or exits. An explicit `wait "$!"` can return early with 128 plus the trapped signal number. The child remains waitable. Tonari records signals atomically and runs the action in shell context, where functions and local variables are available. For interruptible waits it checks child status with signals blocked and releases the mask atomically while sleeping. The PTY test stops a pipeline, resumes it in the background, brings it forward, and interrupts it. It checks the stopped and interrupted statuses and terminal ownership. The script tests also check every pipeline stage, `pipefail`, and cleanup on normal and signaled exit. Run `python3 tests/shell.py target/release/tonari`. [Tests](../tests/shell.py)

`wait` の中で登録済みのシグナルを受けると、その場で 128＋シグナル番号を返し、あとで元の子の終了値も回収できる。ハンドラ内ではシェルコードを実行せず、シグナル到着だけを記録する。実際の処理はコマンドの区切りで行うため、関数のローカル変数も参照できる。疑似端末ではパイプを Ctrl-Z で停止し、`bg`、`fg`、Ctrl-C と操作して前景プロセスグループと終了値を照合する。終了トラップでは通常の終了と TERM による終了を別々に検査する。

## 2026-11-22 — Reference-driven coverage and launch measurements / Bash を起点にした検証と起動計測

The implementation-led suite passed its 54 end-to-end tests on the reference shells. Enumerating the reference executables then exposed 20 missing builtins out of 61 on Ubuntu, along with observable differences in three other builtin probes. An interactive stop/bg/fg/interrupt cycle passes, while obtaining a job PID inside command substitution differs. The inventory exercises these paths separately. GNU golden comparisons also run against the distribution Bash before attributing a failure to Tonari. [Feature matrix and reproducer](compatibility.md)

従来の結合テスト54件が通っていても、Ubuntu の Bash が公開する組み込み61個のうち20個は Tonari に存在せず、さらに3個で直接の検証結果に差があった。実端末に相当する停止・再開・割り込みと、コマンド置換内でジョブの PID を取得する操作でも結果が分かれる。機能の判断には、Bash 側から列挙した名前、比較した具体例、正解を確認できたかどうかを併記する。

In a Debian arm64 VM on an Apple M1, a 40-sample diagnostic running `:` gave median times of 0.642 ms for the image's Bash and 1.514 ms for Tonari executed from a macOS bind mount. With both staged on the same guest tmpfs, Bash took 0.557 ms and Tonari 0.296 ms. The feature benchmark now stages both binaries before timing. The Linux fixture checks that its generated locales coexist with the distribution's C.UTF-8 locale. PTY probes drain redraw output while waiting for a capture file because macOS Readline can block in terminal output before executing the input. [Benchmark implementation](../tests/compat/bench.py) · [Terminal probes](../tests/compat/terminal.py)

Apple M1 上の Debian arm64 で `:` を40回測った。macOS 共有フォルダ経由の Tonari は中央値 1.514 ms、ゲスト内の Bash は 0.642 ms だった。同じゲストの tmpfs に両方を配置すると Tonari は 0.296 ms、Bash は 0.557 ms になった。計測器で配置をそろえ、Linux の試験環境では C.UTF-8 を含む必要なロケールが使えることも検査する。macOS の疑似端末では出力を読みながら完了を待つ。端末出力が滞ると、Readline が入力したコマンドをまだ実行できず、捕捉用ファイルの待機が誤ってタイムアウトすることがあった。

## 2026-11-23 · Subshell visibility, descriptors and bulk input / サブシェルと一括入力

- A command substitution and a foreground pipeline builtin can list the parent shell's jobs. The parent still owns the children and their wait statuses. An explicit parenthesized subshell starts with an empty job list. Tonari keeps a listing snapshot separate from the jobs the child can reap. The `wait -n` implementation blocks `SIGCHLD` before testing the selected children and releases the mask atomically while sleeping. The tests cover a selected PID, repeated waits, interrupted waits, and an unset `-p` destination.
- Tonari checks the entire list before capturing a sequence of simple output builtins in memory. A function override, redirection, arithmetic assignment or process-dependent argument can require a real subshell. In particular, a `printf -v` in one command can change the value consumed by the next. Differential tests exercise these effects and the final exit status. [Regression cases](../tests/shell.py)
- Brace alternatives duplicate the unevaluated word parts. For example, `{x,y}$((++n))` increments twice. Quoted punctuation and braces produced by expanding a variable stay literal. File globbing follows the choice of alternatives. A move such as `9>&8-` closes descriptor 8 even after an ordinary shell builtin returns. A noclobber open checks the opened object before allowing writes to an existing nonregular file.
- A limited `mapfile -n` on a pipe must leave the following record available to another `read`. A callback can also read or replace its input descriptor. The unrestricted reader can consume complete blocks, retain the last partial record across reads and store consecutive array elements in a vector. Deleting a middle element or assigning at a distant index preserves Bash's sparse keys. [Three-platform measurements](benchmarks.md#2026-11-23-runtime)
- 親のジョブを表示できる範囲と、終了状態を回収できる範囲は異なります。`$(jobs -p)` と前景パイプでは親のジョブを表示でき、明示した `(jobs -p)` では空になります。シグナルを待つ処理では、終了確認とスリープの間に通知を取り逃がさないようにしています。
- 純粋な出力だけのコマンド置換はメモリに直接書きます。関数で上書きした `echo` や、先の `printf -v` が後続の展開に影響する場合はサブシェルで実行します。波括弧の各候補には評価前の語を配るので、算術式の副作用と引用の有無も保持されます。
- `mapfile` の全件読み込みでは、行をまとめて読み、連続した添字の配列を直接作れます。`-n` やコールバックを指定した場合には後続の処理が同じファイル記述子を読めるため、先読みした分を考慮する必要があります。大量の行、区切り文字、パイプからの続きの読み取り、配列の途中削除を回帰テストに含めました。[回帰テスト](../tests/shell.py)
- Brace expansion can also extend a variable name. With `v=base`, `vx=X` and `vy=Y`, unquoted `$v{x,y}` yields `X Y`. Both `${v}{x,y}` and `"$v"{x,y}` yield `basex basey`. Only unquoted identifier characters can extend the name. The GNU braces driver exercises all three forms.
- Noninteractive monitor mode assigns a background job its own process group even when there is no controlling terminal. The regression test holds a child on a FIFO while checking its process group, then brings it to the foreground and waits for its real status. Directory-stack tests check `dirs -v`, rotation from both ends, a failed directory change and edits through `DIRSTACK`.
- 引用のない `$v{x,y}` は `vx` と `vy` の値に展開します。`${v}{x,y}` のように変数名の境界を明示した場合とは結果が異なります。非対話の `set -m` では制御端末がなくてもジョブ専用のプロセスグループを作ります。テストでは FIFO で子を生かしたままグループを確認し、前景に戻した後の終了値も照合します。
- A failed condition or update in an arithmetic `for` terminates the loop with status 1. A nonzero command in the body normally permits the next iteration. The regression covers a zero divisor, an invalid increment and semicolons inside a command substitution in the initializer. The GNU arithmetic-loop driver now returns to its golden-file comparison.
- The GNU jobs fixture uses both `kill -n9` and `kill -sHUP`. Failing to recognize an attached argument left real sleepers alive until their original deadlines. A focused test checks signal exit statuses 137 and 129, as well as bringing a job started before `set -m` into the foreground.
- Cache the validated logical working directory on its first use. A relative `chdir` can still succeed after an external rename invalidates the saved pathname. The regression compares `pwd -L`, `pwd -P` and `cd ..` in the same shell. A separate resource-limit probe confirmed that Bash can fail to save the target of a persistent descriptor move when every descriptor is occupied. Its temporary descriptor affects the observable exit status.
- `[[ == ]]` enables extended patterns independently of `shopt extglob`. In a `case` arm the option must already be enabled when the shell reads it. The tests exercise quoted alternatives, an empty alternative under repetition, negation and the special behavior of a plain star followed by a nullable group. The same option controls the expansion of filenames and matching within parameter operations.
- 算術 `for` の条件・更新式でエラーが出たら終了値1でループを抜けます。初期化式の `$(...)` 内にあるセミコロンは式の区切りに使いません。ジョブ試験では `kill -n9` と `kill -sHUP` の両方を使い、子の実際の終了値を確認しています。
- 論理作業ディレクトリの検証結果を初回に保存しました。別プロセスがディレクトリを改名したときは、カーネルが保持する現在位置を起点に相対移動できます。一方、記述子の移動では、保存用の空き記述子がないと Bash も失敗します。この違いは `ulimit -n` で再現できます。
- 拡張パターンは `[[ == ]]` では常に使えます。`case` のリテラルでは構文を読む時点での `extglob` が効き、変数から渡したパターンでは照合時の設定も効きます。正負のグループ、引用した縦棒、繰り返し内の空の選択肢、ドットファイルを Bash と比較しました。[比較テスト](../tests/shell.py) · [速度](benchmarks.md#2026-11-23-runtime)

In a repeated case arm such as `pkg-+([0-9]).@(c|rs)`, the syntax and literal alternatives can be compiled when the command is read. A single variable-width character run between unambiguous edges can be tested directly. Nested alternatives and overlapping endings keep the full matcher. The generated regression compares 400 patterns against ten inputs apiece. Both references agree on a special case where a plain star is followed by an extended group that accepts empty input. GNU's `run-extglob` also exercises `GLOBIGNORE` bracket classes containing colons, explicit matches of `.` and `..`, and malformed bracket expressions in a group. [Pattern tests](../tests/shell.py) · [Measurements](benchmarks.md#2026-11-23-runtime)

固定の `case` パターンはコマンドの読み取り時に解析し、各反復で再利用します。可変長部分が一つで、前後のリテラルで境界が決まるときは候補位置を列挙せずに照合できます。回帰試験では決定的に生成した400パターンを10入力ずつ Bash と比較します。GNU の試験では `GLOBIGNORE` の文字クラス内のコロン、`globskipdots` を無効にした場合の `.` と `..`、不正な括弧を含むグループを確認しました。ファイル記述子が満杯のときは、`exec 6>&-` が失敗を返しても記述子6は閉じられます。次の `exec 6>&7` の成否までテストします。


Before commit `2af2f21`, a path-filter difference reproduced with filenames containing only punctuation. With `extglob` enabled and files `++` and `x`, running `GLOBIGNORE='+([^[:alnum:]])'; printf '<%s>' ./*` gives `<./x>` in the Bash 5.2.37 control. That version of Tonari also listed `<./++>` because it matched the ignore list one pathname component at a time. The mixed case involves an extended group spanning the slash in `./`. The GNU golden matches above cover their own fixtures.

`GLOBIGNORE` に拡張パターンを指定し、句読記号だけのファイル名を `./*` で列挙する組み合わせでは、当時の版に差がありました。修正後の結果を次節に記録しました。

## 2026-11-23 · Variables, glob errors and job ownership / 変数・展開エラー・ジョブ制御

In Bash 5.2 and 5.3, a failed assignment to a read-only variable skips the rest of the current parsed input unit. The following complete command can inspect status 1. With a command prefix such as `x=bad y=ok /bin/sh -c 'echo "$y"'`, the command can still run with the valid binding. The `readonly` attribute belongs to the variable in its dynamic scope. An inner function can create a fresh local over an outer function’s read-only local. A read-only global prevents a local declaration of that name. The tests exercise all three script entry points, compound array initializers, arithmetic writes, `read`, `printf -v`, and function redefinition. [End-to-end witnesses](../tests/shell.py)

Bash の読み取り専用変数への単独代入が失敗すると、同じ行の後続コマンドを飛ばし、次の完全な入力単位で終了値 1 を参照できます。外部コマンドに付けた一時代入では、保護された値を維持し、有効な他の代入を渡して起動します。関数では外側のローカル変数とグローバル変数で同名の `local` を宣言できる条件が異なります。`-c`、ファイル、標準入力でこの差を比較しています。

A subscript can represent an integer expression or an associative key. Expanding the latter once preserves spaces, literal wildcard characters, brackets and UTF-8 text inside the key. The end-to-end test iterates the keys, looks each value up again, writes through `printf -v` and removes a key through `unset`. The declaration and lookup tests also cover integer and read-only associative arrays. The C library’s case mapping can differ between platforms. Both Linux Bash controls preserve lowercase sharp S when uppercasing. With the default ASCII range option, `[a-z]` excludes accented letters even when the host system’s UTF-8 `fnmatch` treats them as members. The pattern matcher handles these ranges explicitly. The UTF-8 test checks this along with a switch to the C locale inside the same script.

連想配列のキーは文字列として展開します。空白や絵文字、`]`、`*` を含むキーを列挙し、そのキーで再度同じ値を引けることを検証しました。英字の変換では `LC_ALL=C` と UTF-8 を同一スクリプト内で切り替え、アクセント付き文字と `ß` を Bash と比較しています。既定の `[a-z]` の範囲はシステムの `fnmatch` と結果が分かれる場合があるので、Tonari のパターン照合で範囲を判定します。

Two files, `++` and `x`, reproduce a difference between the Bash releases. With `extglob` enabled and `GLOBIGNORE='+([^[:alnum:]])'`, `./*` expands to `./x` on Debian 13 and also includes `./++` on Ubuntu 26.04. Tonari follows Bash 5.2 for this bracket-class path filter. Alternatives containing a literal slash, such as `@(sub/file|./keep)`, are tested against the entire pathname on both distributions.

`GLOBIGNORE` が句読点だけを除く設定では、`./++` を残すかどうかが Debian と Ubuntu の Bash で異なりました。この場合は Debian の Bash 5.2 に合わせ、両方の参照結果を回帰テストに残しました。

An `ERR` handler sees the failing status and is skipped in tested conditions. A `RETURN` handler sees the status just before an explicit `return N`, while the caller receives `N`. A PTY test starts three jobs and sends SIGHUP to the interactive shell. It observes receipt in the owned job, then signals the marked and removed jobs through a file so that each can confirm survival. This also checks that `disown -h` keeps a job visible to `jobs`. [Terminal and trap tests](../tests/shell.py)

`ERR` は条件判定中の失敗では発火しません。`return 6` の直前の終了値が 1 なら、`RETURN` ハンドラーで見る値は 1、呼び出し元に返る値は 6 です。端末テストでは SIGHUP を受けたジョブと生存したジョブを子プロセス自身に記録させ、`disown -h` 後も `jobs` から参照できることを確認します。

The four repeated workloads take 0.293–0.635 of Bash time at the median. ASCII-only case conversion can update the original buffer. Single-character locale mappings still apply to non-ASCII input. [Release timings and sizes](benchmarks.md#2026-11-23-compatibility)

修正した4処理の反復計測では、Tonari の中央値は Bash の0.293〜0.635倍でした。ASCII の大文字・小文字は既存バッファ内で変換し、UTF-8 の文字はロケールの1文字単位の規則で変換します。[実測値とサイズ](benchmarks.md#2026-11-23-compatibility)

## 2026-11-23 · UTF-8 contract in release checks / 意図した UTF-8 の差を検証する

The release audit runs both the UTF-8 IFS example and a C-locale slice on each reference and Tonari. With `v=雪🌸`, all three C-locale Bash controls return 7 for `${#v}` and a lone byte `9b` for `${v:1:1}`. Tonari returns 2 and the complete flower character. The end-to-end suite also feeds byte `ff` directly into command text at three entry points and sends every byte from `00` to `ff` unmodified through external commands, pipes and file redirection. These results distinguish a shell text guarantee from byte transport and can be checked independently of the reference's behavior. [Inputs, results and rationale](compatibility.md#intentional-differences)

UTF-8 の IFS と C ロケールでの切り出しを検証器に登録しました。参照先の Bash が将来 Tonari と同じ結果を返せば通常の互換動作として計測できます。Tonari の期待値を破れば、たとえ両者が同じ結果になっても仕様違反として検出します。別のテストでは `-c`・ファイル・標準入力に生の不正な UTF-8 を渡し、パイプとリダイレクトでは256通りのバイトがそのまま通ることを確認します。[比較例と採用理由](compatibility.md#intentional-differences)

## 2026-11-23 · Parity for short operations and OS waits / 短い処理と OS 待ちの許容範囲

The Ubuntu `wait -n` probe waits for a child running `sleep .02`. Its whole-run median is 25.80 ms in Tonari and 26.23 ms in Bash. The requested 20 ms sleep alone exceeds two-thirds of the Bash median, so parity is acceptable for this workload. Startup, interactive response and repeated shell work still have their own measurements. [Ubuntu timings and witnesses](compatibility-2026-11-23/Ubuntu.tsv) · [Performance target](benchmarks.md#performance-target)

Ubuntu の `wait -n` の検証は、子で `sleep .02` を実行します。起動込みの中央値は Tonari が25.80 ms、Bash が26.23 ms で、指定した20 ms の待機だけで Bash の所要時間の 2/3 を超えます。このケースは同等の速さとして許容します。ごく短い単発処理も同じ考え方です。起動や入力応答、反復で積み上がるコストはそれぞれ測定します。[Ubuntu の実測値とスクリプト](compatibility-2026-11-23/Ubuntu.tsv)


## November 28 · Evaluation stack and input boundaries / 評価スタックと入力境界

On macOS arm64 the pthread API reported 1 MiB of allocated main stack both before and after raising the soft limit to 8 MiB. Tonari intersects the soft limit with the thread's actual allocation. On Linux musl the main stack can grow. The runtime reads its mapping and the preceding mapping, and uses pthread bounds for worker threads. The parser and evaluator share the cached guard address. A compound command parsed at the prompt checks space again when a function later executes it. Inputs limited by `FUNCNEST=1` exercise the unwind across eval, source, traps and mapfile without exhausting any stack. The outer script reader can proceed to the next complete command, and `-c` ends its argument. [Stack measurements](benchmarks.md#evaluation-stack-interrupt) · [Regression tests](../tests/shell.py)

macOS arm64 では、開始時に 1 MiB だったスタックのソフト上限を 8 MiB に上げても、pthread が返す確保量は 1 MiB のままだった。Tonari は現在の上限と領域の両方に収まる位置で確認する。Linux の musl ビルドでは伸長可能なメインスタックと直前のマッピングを読み、ワーカースレッドでは pthread の境界を使う。プロンプトで解析した複合コマンドも、関数内で実行するときに残量を確認する。`FUNCNEST=1` で別の関数を呼ぶ試験により、eval、source、trap、mapfile をまたいで外側の入力単位に戻ることを確認した。スクリプトは次の完全なコマンドを読み、`-c` はそこで終了する。

## Stored subscripts, loop namerefs and parameter lengths / 保存済み添字・ループの名前参照・要素長

A nameref used as a `for` counter retargets the last reference in its chain for each word. An existing scalar destination must preserve its value. When the reference names an array element, arithmetic reads, compound assignments, indirect expansions and builtin destinations must also agree on its key. With `m[apple]=4` and a reference to `m[$key]`, reading 4 and doubling it leaves 8 at the same key. The read-only evaluator needs the array's type even when an associative lookup occurs inside an indexed subscript. A malformed numeric index must propagate its error to the arithmetic caller. The data evaluator accepts parameter references, default and alternate operands, and nested arithmetic. Only the original source expression may dispatch shell commands. [Regression cases](../tests/review_r2_language.py) · [Native timing](benchmarks.md#second-review-stored-subscripts)

GNU Bash 5.3.20 and Tonari retain combining accents, the emoji presentation selector, nonbreaking space and private-use characters in UTF-8 quoting. They octal-escape the UTF-8 encoding of the C1 NEXT LINE control. A stored indexed expression may use a parameter as its subscript, and source quotes around arithmetic slice operands are removed before evaluating their values. The tests run from the normal shell suite, including Tonari-only checks on a host with Bash 3.2. Debian Bash 5.2.37 reports length zero for the checked associative element nameref and terminates during a default assignment through that reference. The driver checks the former difference and omits the latter invocation in Bash 5.2. Tonari runs both cases on each host. Bash 5.2 reports status 1 for the length of an element of a declared but uninitialized associative array under nounset, while the tested 5.3 versions return 127 for `-c`. [Shell integration](../tests/shell.py)

名前参照を `for` の変数に指定すると、反復ごとに参照先を付け替える。算術式や組み込みコマンドから配列を扱う場合は、読み出しと書き込みで同じキーを使う。添字配列の添字に連想配列の参照を含む場合も、配列の型情報を保持する。添字の算術エラーは呼び出し元へ返す。保存された添字の展開は、変数参照・デフォルト値・算術式などのデータ評価で処理する。UTF-8 の結合文字や異体字セレクタは表示可能な形で引用し、制御文字はエスケープする。Bash 5.2 系で異なる結果が得られる入力も回帰試験で区別した。

An arithmetic read through `declare -n ref='a[i++]'` uses the caller’s arithmetic evaluator. With `a=(5 7)` and `i=0`, GNU Bash 5.3.20 and Tonari print `5 1` for `echo $((ref)) $i`. Target validation uses the read-only evaluator and still observes `set -u`. Stored subscripts also support ordinary case conversion, trimming, replacement, substring extraction and array lengths without running a shell command. The integration test checks these through a nameref and explicit `unset`. [Regression cases](../tests/review_r2_language.py)

算術式から名前参照を読むときは呼び出し元の評価器を引き継ぐため、添字の `i++` は一回だけ反映される。検証用の読み取り専用評価器も `set -u` の設定を引き継ぐ。保存した添字に含まれる文字列変換や配列の要素数は、シェルコマンドを起動せずに求める。

GNU Bash parses the trailing hyphen of a descriptor move before expanding its word. For `fd=3; exec 4>&$fd-` the source descriptor moves. For `path='3-'; printf x >&"$path"` the shell writes the file named `3-`. A subsequent redirection operand can also inspect a file or descriptor installed earlier in the same command. Tonari performs those expansions in order in the appropriate builtin, null-command or external scope. When a later open fails, it restores descriptors before running ERR traps. [Normal-entry regression tests](../tests/shell.py) · [Native timings](benchmarks.md#ordered-redirection-review)

GNU Bash はリダイレクト語の展開前に末尾のハイフンを識別する。`fd=3; exec 4>&$fd-` は fd を移し、`path='3-'; printf x >&"$path"` はファイル `3-` に書く。また、後ろのリダイレクトの語を展開するときには、同じコマンドの先行するファイル作成や fd 複製が見える。Tonari は組み込み・空コマンド・外部コマンドそれぞれのスコープでこの順序を保ち、失敗時には ERR トラップを呼ぶ前に fd を復元する。


## Startup status and input deadlines (2026-11-29)

On Darwin arm64, GNU Bash 5.3.20 retained the previous command status after an inaccessible startup file or an explicit startup-file return. A profile containing `false; return 7` made the first command in BASH_ENV see 1. File selection and command status therefore travel separately. Forced interactive commands and named scripts save explicit history files, including when an rcfile adds an entry and exits before the old file loads. A nonempty unread history file needs an append on that path. For `read -t 99999999999` the decimal duration is valid although Darwin rejects a single pselect that long. Bounded waits rebuild their descriptor sets and recheck elapsed monotonic time.

起動ファイルがディレクトリの場合は診断し、次のプロファイルには移らない。起動処理の `return` の数値と直前のコマンドの終了値を区別する。古い履歴を読み込む前に rcfile で終了した場合も既存の履歴を保存する。長時間の読み取り期限は単調時計で管理し、カーネルが受け付ける単位に分けて待つ。[Regression checks](../tests/shell.py)

On 2026-11-29, twenty static extglob arms demonstrated repeated compilation when a twelve-entry dynamic cache filled. A static case arm and a static conditional now retain their own compiled matcher and check the shell options and locale handle before reuse. The M1 last-arm workload took 9.559 ms, down from 24.318 ms. PATH lookup skips directories, retains permission errors for regular files, and reports a stale hash using the saved pathname. The shell tests cover these lookup outcomes, numeric trace descriptors, nested POSIX bracket members, and changing case options between calls. [Timing](benchmarks.md#static-case-arms-and-shell-assignments-2026-11-29) · [Regressions](../tests/shell.py)

2026-11-29、静的な拡張パターンが20個ある case で、12件の動的キャッシュからあふれた式の再コンパイルを確認した。case と条件式の構文ノードが照合器を保持し、再利用前にシェルの設定とロケールを確認する。最後のアームに一致する M1 実測は 24.318 ms から 9.559 ms に短縮した。PATH 上のディレクトリは実行候補から除外し、通常ファイルの権限エラーと古いハッシュのパスを区別する。回帰試験にはこの3例のほか、トレース先、角括弧内の範囲、関数呼出しの間に照合設定を変える例を含めた。

### R2 parser, expansion and arithmetic follow-up / パーサ・展開・算術の再検証

Physical here-document ranges follow their owning input through recursive scans. Relexing an alias also rebases the here-document extent used by function declaration output. Parser recovery now consumes the entire invalid outer compound before accepting a subsequent command. Arithmetic failures preserve the missing or readonly variable name through stored subscripts, and array slices clone only the requested portion of the associative array's ordered keys. The regression runner checks declaration round-trips, early EOF, continued indexed assignments, prompt escapes, long alias chains and dynamic loop operands. The four native workload measurements cover the parser and expansion changes. [Native results](benchmarks.md) · [Regression runner](../tests/review_r2_language.py)

ヒアドキュメントの範囲を元の入力とともに管理し、別名展開後に関数を再定義しても本文が欠けないようにしました。配列構文エラーからの復帰では外側の複合コマンドを最後まで読み捨てます。算術のエラーは変数名を保持し、連想配列のスライスは必要な要素だけを複製します。関数定義の往復、未終端入力、添字代入の行継続、プロンプト、別名の連鎖、ループ上限の変更を通常の経路から照合しました。[実機計測](benchmarks.md) · [回帰テスト](../tests/review_r2_language.py)

Bracketed pastes can contain several commands with different alias and history settings. The interactive reader now uses the regular compound-command lookahead to consume one parsed unit from the paste. It returns to physical-line processing when that unit contains a possible history-expansion marker. On the native arm64 terminal, five timed pastes of a function containing 48 and 192 three-line conditionals took median 0.38 ms and 1.12 ms. Bash 5.3.20 took 2.03 ms and 8.21 ms. Each run called the function and checked its final counter.

括弧付きペーストには、別々の別名・履歴設定で実行される複数のコマンドが含まれる。対話入力では通常の複合コマンドの先読みを再利用し、構文解析済みの単位を一つずつ消費する。履歴展開の可能性があれば物理行ごとの処理に戻す。arm64 実機の端末で、3 行の条件分岐を 48 個・192 個含む関数を貼り付けて実行し、最終カウンタを検証した。各 5 回の中央値は Tonari が 0.38 ms・1.12 ms、Bash 5.3.20 が 2.03 ms・8.21 ms だった。

## Numeric builtin operands / 組み込みの数値引数

GNU Bash 5.3.20 accepts signed decimal integers surrounded by ASCII whitespace, including a trailing newline, in `mapfile`, `caller`, signal operands, and `return`. GNU's `general.c` function `valid_number` checks the whole operand and rejects signed overflow. Tonari shares this parse before applying each operand's range. A trace descriptor allows leading ASCII whitespace only. Plain `wait PID` requires the first byte to be a digit, while `wait -n` also accepts a padded PID. The checks in `tests/review_builtins.py` exercise the public entry points against GNU Bash.

GNU Bash 5.3.20 の数値引数は前後の ASCII 空白を受け付ける。全角空白は数値にならず、符号付き整数の範囲外も失敗する。Tonari では整数を読んでから各組み込みの範囲を確認する。トレースの FD は末尾の空白を許さず、通常の `wait PID` は先頭が数字の引数を受け付ける。[比較試験](../tests/review_builtins.py)

On 2026-11-29, an isolated foreground handoff on a private PTY showed that an interactive shell initially in a background process group must wait for its controlling shell. Both Tonari and GNU Bash 5.3.20 stopped with SIGTTIN and resumed with monitor mode enabled. For `set -mb`, a child-state signal now wakes the job poll when the shell controls the disposition. Explicit handlers, inherited ignores and blocked signals retain synchronous polling. A foreground external command with deferred descriptor operands also updates the parent's command hash before those operands are evaluated, including when a redirect fails. A redirection-only command using a named descriptor or stdin returns the setup status, while the ordinary stdout-only form reports its last substitution status. [Job timing](benchmarks.md#job-notifications-and-trap-dispatch-2026-11-29) · [Regression tests](../tests/shell.py)

2026-11-29、専用PTYでバックグラウンドから起動した対話シェルが SIGTTIN で停止し、端末を取得してから監視モードで再開することを GNU Bash と照合した。`set -mb` の通常経路は子の状態変化時に回収し、SIGCHLD の既存処理やマスクを維持する場合は同期的に確認する。前景の外部コマンドはリダイレクトが失敗しても親のコマンドハッシュに残る。名前付きFDや標準入力を扱う単独リダイレクトの終了値と、出力のみで最後のコマンド置換の終了値を返す場合を回帰試験で区別した。

## Shell level at process replacement / プロセスを置き換えるときのシェルレベル

GNU Bash 5.3.20 keeps the current `SHLVL` for an explicit `exec` inside parentheses and for the last external command in an `if`, `case` or brace-group body. A final simple command in a command substitution can replace that substitution's shell. Its child then receives the decremented level, including when programmable completion runs a `-C` callback. A pipe or command redirection can change which rule applies. The regression checks the exported value with `printenv`, plus readonly bindings, the level limit, and a nameref. [Process environment tests](../tests/shell.py) · [Native timings](benchmarks.md#shell-level-during-command-substitution)

GNU Bash 5.3.20 は、丸括弧内の明示的な `exec` と、`if`、`case`、波括弧の本体末尾の外部コマンドで現在の `SHLVL` を保つ。一方、コマンド置換の末尾の単純コマンドがそのシェルを置き換える場合、子プロセスには 1 小さい値を渡す。補完の `-C` コールバックにも同じ規則を適用する。回帰試験では、パイプ、リダイレクト、読み取り専用変数、上限値、名前参照も確認する。

## Security audit of untrusted names and files / 信頼できない名前とファイルの監査

On 2026-12-18, a whole-tree audit at `eb600e1a` on an M1 Mac compared Tonari with GNU Bash 5.3.20. It checked the locked dependencies against the RustSec advisory database (no match), the `unsafe` blocks under an AddressSanitizer build (163 unit tests and `tests/shell.py`, no report), descriptors inherited by children, privileged startup, temporary files, quoting round trips and Tab completion of hostile filenames. It also ran malformed arithmetic, printf, expansion, pattern, parser and editor inputs. Six differences were fixed.

- **Prompt.** `\w`, `\W`, `\s`, `\u`, `\h` and `\H` wrote the control characters of a directory, program, user or host name to the terminal. Entering a directory named `a\e]0;T\a\rb` and showing `PS1='[\w]'` sent an OSC title sequence and a carriage return. They now print the caret form (`^[`, `^G`, `^M`), as Bash does. Tonari also shows C1 controls as `^?`, which Bash writes raw.
- **Diagnostics.** `command not found`, an `exec` failure and a failed `cd` printed the raw name. They now print a name that contains control or unprintable characters in its `$'...'` form, as Bash's `printable_filename` does. Bash leaves the `exec` failure path raw.
- **Function import.** `BASH_FUNC_a=b%%=() { ...; }` is the ordinary variable `BASH_FUNC_a`, but Tonari split the entry at `%%=` and defined a function named `a=b`. The key now ends at the first `=` and must end in `%%`. `export -f` and `set -a` no longer export a function whose name contains `=`.
- **History file mode.** Rewriting an existing `HISTFILE` kept its group and other permission bits. A 0644 file is now 0600 after `history -w`, as in Bash. Newly created history files were already 0600.
- **Time zone file.** An exported `TZ=/dev/zero` (or `TZDIR=/dev TZ=zero`) made `printf '%(%c)T'`, `\D{}` and `HISTTIMEFORMAT` read the device without bound, passing 1.6 GB in 0.4 s. Bash prints UTC. Tonari now reads a zone only from a regular file of at most 1 MiB, opened without blocking.
- **Nested arithmetic.** 10,500 nested `$((` ended `tonari -n` and an interactive shell with SIGSEGV, because `arithmetic_source` re-entered the lexer without the expansion stack check. It now reports `shell expansion nesting limit exceeded`. A depth of 10,000 still parses.

The benchmark jobs that download `nvm.sh` v0.40.5 now check its SHA-256 before running it, as `tools/ci/size-performance.sh` already did. Verify with `python3 tests/shell.py target/release/tonari ShellTests.test_untrusted_names_cannot_control_the_terminal_or_environment ShellTests.test_history_rewrite_drops_group_and_other_access ShellTests.test_hostile_time_zone_file_and_nested_arithmetic_fail_cleanly`. The release executable stayed at 3,207,168 bytes in the local default build.

A second pass on 2026-12-19 bounded five more cases. Verify them with `ShellTests.test_paste_containing_an_interrupt_byte_does_not_run_its_tail`, `ShellTests.test_history_writer_does_not_wait_for_a_held_lock` and `ShellTests.test_unbounded_inputs_are_rejected_or_stay_small`.

- **History lock.** The writers waited for `flock(LOCK_EX)` without a bound, so any process able to open the history file for reading could stall an interactive shell (4.06 s for a 4 s hold; Bash does not lock). A writer now retries a nonblocking lock for up to 2 s and then skips that write. While the lock stays held, later writes give up after 20 ms. `history -w` reports the failure with status 1 and leaves the file unchanged.
- **Paste containing an interrupt byte.** The terminal's `ISIG` handling flushes the tty queue at 0x03 or 0x1c, including a paste-start marker that the editor has not read. The rest of the paste then arrived as typed input, and `ESC[200~echo x^Ctouch f<CR>ESC[201~` ran `touch f` in Tonari and in Bash. After an interrupt, the editor now collects the input already in the queue and whatever follows within 10 ms of the last byte, up to 1 MiB. If it contains a paste-end marker with no start marker before it, everything through the marker is dropped. Input without a marker, such as a scripted Ctrl-C followed by a command, is kept, and so is a complete paste that follows the interrupt. A paste whose end marker arrives later than that window still runs its tail. Handling the interrupt characters in the editor with `ISIG` off would close that case and needs every foreground wait in the editor to be reviewed.
- **NUL bytes in a command substitution.** The whole output was stored before NUL bytes were removed: 957 MB for 1 GB of `/dev/zero`, where Bash used 6 MB. A capture now drops them after each further 1 MiB. The 400 MB witness stays under 64 MiB. Six 60 MB captures through `tr` took 25.3 s before and after.
- **Binary script.** A script file with no newline, such as `/dev/zero`, was read without a bound. Like Bash, Tonari now reports `cannot execute binary file` with status 126 when the first line has a NUL within the first 80 bytes. The same check applies to `source`, where Bash keeps reading.
- **Nested brace alternatives.** Each open alternative kept a copy of the word, so 5,000 nested `{a,` passed 1.5 GB. The expansion now fails with `brace expansion nested too deeply` once the copies held by open choices exceed 2^22 parts, which caps the process near 160 MB. The word as written is not counted, so one list of 600,000 alternatives still expands, and so do 1,400 nested levels. Bash expands 5,000 levels in 6 MB.
- **`printf` width.** A width of `INT_MAX` is out of range with either sign, as in Bash, so `printf -v v '%2147483647s'` no longer allocates 2 GB.

The release executable is 3,207,184 bytes, 16 more than before the audit. The Linux capture loop in `src/subshell.rs` was not compiled on this Mac, whose Rust toolchain could not list its installed targets.

Open observations, cause confirmed and behavior unchanged: an environment variable with invalid UTF-8 cannot be read by the shell but is passed to children. `unset` and assignment do control the inherited entry. Twenty thousand here-documents on one line take quadratic time.

2026-12-18、M1 Mac 上の `eb600e1a` を GNU Bash 5.3.20 と比べながら全体を監査した。依存クレートは RustSec の勧告に該当せず、AddressSanitizer ビルドでのユニットテスト 163 件と `tests/shell.py` でも検出はなかった。子プロセスへ継承される FD、特権起動、一時ファイル、引用の往復、悪意あるファイル名の Tab 補完に加え、算術・printf・展開・パターン・構文解析・エディタへの異常な入力も確認し、次の 6 点を修正した。

- **プロンプト**: `\w`・`\W`・`\s`・`\u`・`\h`・`\H` がディレクトリ名などの制御文字を端末へそのまま出していた。`a\e]0;T\a\rb` という名前のディレクトリに入って `PS1='[\w]'` を表示すると、タイトル変更の OSC と復帰文字が送られた。Bash と同じく `^[`・`^G`・`^M` の形で表示する。C1 制御文字は Bash と異なり `^?` にする。
- **診断メッセージ**: `command not found`、実行失敗、`cd` の失敗が名前をそのまま出していた。制御文字や表示できない文字を含む名前は、Bash の `printable_filename` と同じく `$'...'` 形式で出す。実行失敗の経路は Bash では生のまま。
- **関数の取り込み**: `BASH_FUNC_a=b%%=() { ...; }` は通常の変数 `BASH_FUNC_a` だが、Tonari は `%%=` で分割して関数 `a=b` を定義していた。キーは最初の `=` までとし、`%%` で終わるものだけを受け付ける。名前に `=` を含む関数は `export -f` と `set -a` でエクスポートしない。
- **履歴ファイルの権限**: 既存の `HISTFILE` を書き換えるとき、グループと他ユーザーの権限を残していた。0644 のファイルは `history -w` の後 Bash と同じ 0600 になる。新規作成は以前から 0600。
- **タイムゾーンファイル**: エクスポートした `TZ=/dev/zero`（または `TZDIR=/dev TZ=zero`）で `printf '%(%c)T'`、`\D{}`、`HISTTIMEFORMAT` がデバイスを際限なく読み、0.4 秒で 1.6 GB を超えた。Bash は UTC を表示する。1 MiB 以下の通常ファイルだけを、ブロックしない形で開いて読む。
- **算術展開の入れ子**: `$((` を 10,500 段重ねると、`tonari -n` と対話シェルが SIGSEGV で終了した。`arithmetic_source` が展開スタックの検査を通らずに字句解析へ再入していた。`shell expansion nesting limit exceeded` を返す。10,000 段は従来どおり解析できる。

`nvm.sh` v0.40.5 を取得するベンチマークは、実行前に SHA-256 を照合する。検証は上記の 3 つの回帰試験で行う。手元の既定ビルドの実行ファイルは 3,207,168 バイトのままだった。

2026-12-19 の 2 巡目で、さらに 5 件に上限を設けた。検証は上記の 3 つの回帰試験（ペースト、履歴ロック、際限のない入力）で行う。

- **履歴ロック**: 書き込みが `flock(LOCK_EX)` を無期限に待っていたため、履歴ファイルを読み取りで開けるプロセスが対話シェルを止められた（4 秒の保持で 4.06 秒。Bash はロックしない）。ブロックしないロックを最長 2 秒試し、取れなければその回の書き込みを見送る。ロックが保持され続けている間、以降の書き込みは 20 ms で諦める。`history -w` は終了値 1 で失敗を報告し、ファイルは変更しない。
- **割り込み文字を含むペースト**: 端末の `ISIG` 処理は 0x03 と 0x1c で入力キューを破棄し、エディタが読む前のペースト開始マーカーも消える。残りは打鍵として届き、`ESC[200~echo x^Ctouch f<CR>ESC[201~` は Tonari でも Bash でも `touch f` を実行した。割り込みの後、最後のバイトから 10 ms 以内に続く入力を 1 MiB まで集め、ペースト終了マーカーがあればそこまでを捨てる。マーカーのない入力（スクリプトが送る Ctrl-C とコマンドなど）はそのまま残す。終了マーカーがこの範囲より後に届くペーストは、従来どおり残りが実行される。`ISIG` を外してエディタが割り込み文字を処理すれば解消できるが、エディタ内の前景待ちをすべて見直す必要がある。
- **コマンド置換の NUL**: 出力を全部ためてから NUL を取り除いていた（`/dev/zero` 1 GB で 957 MB、Bash は 6 MB）。1 MiB 増えるごとに取り除く。400 MB の例は 64 MiB 未満に収まる。`tr` 経由の 60 MB を 6 回取り込む時間は前後とも 25.3 秒。
- **バイナリのスクリプト**: `/dev/zero` のように改行のないファイルを際限なく読んでいた。Bash と同じく、先頭行の 80 バイト以内に NUL があれば `cannot execute binary file`（終了値 126）とする。`source` にも適用する（Bash は読み続ける）。
- **ブレース選択の入れ子**: 開いた選択ごとに語の複製を持つため、`{a,` 5,000 段で 1.5 GB を超えた。開いた選択が保持する複製の部品が 2^22 個を超えたら `brace expansion nested too deeply` で失敗し、プロセスは 160 MB 前後で止まる。書かれた語そのものは数えないので、60 万個の選択肢を持つ 1 つのリストや 1,400 段の入れ子は展開できる。Bash は 5,000 段を 6 MB で展開する。
- **`printf` の幅**: 幅の `INT_MAX` は符号によらず Bash と同じく範囲外とし、`printf -v v '%2147483647s'` が 2 GB を確保しないようにした。

実行ファイルは 3,207,184 バイトで、監査前より 16 バイト大きい。`src/subshell.rs` の Linux 用の読み込みループは、この Mac の Rust ツールチェーンが導入済みターゲットを列挙できず、コンパイルを確認していない。

原因を確認したうえで挙動を変えていない点: 不正な UTF-8 を含む環境変数はシェルから読めないが、子プロセスには渡る。`unset` と代入は継承した値に反映される。1 行に 2 万個のヒアドキュメントがあると処理時間が個数の二乗で増える。

On 2026-12-19, two runs of `python3 tests/shell.py target/release/tonari -q` on the M1 Mac reported the same 13 failures in startup-file tests such as `test_bash_env` and `test_startup_prompts_argv0_and_script_handoff`, for GNU Bash 5.3.20 as well as Tonari 0.2.7. The driver had inherited a socket as standard input from the agent that launched it. With `-c` and a socket on standard input, both shells act as a remote shell: they read the interactive rc file and skip `BASH_ENV`. `subprocess.run([sys.executable, "tests/shell.py", shell, "ShellTests.test_bash_env"], stdin=socket.socketpair()[0])` reproduces it. `tests/shell.py` and `tests/review_builtins.py` now replace an inherited socket on standard input with `/dev/null` before starting a shell, and pass with a socket on standard input.

2026-12-19、M1 Mac で `python3 tests/shell.py target/release/tonari -q` が 2 回、`test_bash_env` や `test_startup_prompts_argv0_and_script_handoff` など起動ファイルの試験 13 件で失敗した。Tonari 0.2.7 だけでなく GNU Bash 5.3.20 でも同じ試験が失敗した。試験を起動したエージェントから、標準入力としてソケットを引き継いでいた。`-c` で標準入力がソケットのとき、両シェルはリモートシェルとして動作し、対話用の rc を読んで `BASH_ENV` を読まない。標準入力にソケットを渡して試験を起動すると再現する。`tests/shell.py` と `tests/review_builtins.py` は、標準入力がソケットなら `/dev/null` に付け替えてからシェルを起動するようにした。ソケットを渡した状態でも全件通る。

## 2026-12-19 · Launch time is symbol binding / 起動時間はシンボル束縛

On the M1 Mac (macOS SDK 27.3, dyld 4, local `cargo build --release` of the audited tree), `tonari -c :` retired 23.4 million instructions. A trial build that called `_exit(0)` on the first line of `main` retired 22.9 million, so parsing options, building the session and running `:` cost about 2% of a launch. A Rust program with an empty `main` retired 14.9 million and an empty C program 10.9 million.

The difference is dyld binding imported symbols. Tonari imported 211 symbols from libSystem, 144 more than the empty Rust program. A C program that only stores the addresses of 185 of them retired 20.7 million instructions against 10.9 million, and took 2.8 ms against 1.8 ms. That is about 52,000 instructions, or 5 µs, for each import. dyld 4 binds lazy pointers at launch too, and chained fixups cost the same. A 3 MB constant, 9,000 rebased pointers and the libiconv dependency did not change the count. `/bin/dash` starts in 1.2 ms because the OS ships a prebuilt loader for it: a re-signed copy of the same file with 275 imports took 2.6 ms and 30.6 million instructions, the same as Tonari.

`src/sys.rs` now supplies 13 calls from symbols that are already imported: the five signal-set operations (a 32-bit mask on Darwin), `sigprocmask` through `pthread_sigmask`, `raise` through `pthread_kill`, `getpgrp` through `getpgid(0)`, `time` through `clock_gettime`, and the four `tc*` calls through their `ioctl` requests. The interactive read uses the same `pselect$DARWIN_EXTSN` symbol as the trap wait. The import count went from 211 to 197 and `-c :` from 23.4 to 22.9 million instructions (seven runs each, ranges 23.39–23.62 and 22.88–23.07). The minimum of 4,000 launches moved from 2.5 to 2.4 ms. Other targets link statically and keep the libc definitions.

Measure with `/usr/bin/time -l target/release/tonari -c :` and count imports with `xcrun dyld_info -imports target/release/tonari | grep -c from`. Seventy further imports are used only by regex, sockets, user and group lookups, locales and similar cold paths. A program without them retired 3.5 million fewer instructions (16.8 against 20.3 million, minimum 1.9 against 2.2 ms). Removing them needs a first-use `dlsym` lookup, which is not implemented.

Every other portable and loop workload in `tools/bench_noninteractive.py` was already at or below half of Bash 5.3.20, and ahead of dash except where launch time dominates. The one case above two thirds was `var=$(cut -c3-5 <<< "$string")` at 0.68. A redirected external command in a command substitution takes 2.1 ms per iteration against 1.4 ms without the redirection, because Tonari forks a substitution shell as the command's parent, as Bash does (`$PPID` in the command names that shell). dash starts the command from the main shell.

M1 Mac（macOS SDK 27.3、dyld 4、監査後のツリーを `cargo build --release` した手元ビルド）で、`tonari -c :` は 2,340 万命令を実行した。`main` の先頭で `_exit(0)` する試験ビルドは 2,290 万命令で、オプション解析、セッション構築、`:` の実行は起動全体の約 2% だった。`main` が空の Rust プログラムは 1,490 万命令、空の C プログラムは 1,090 万命令。

差は dyld によるインポートシンボルの束縛である。Tonari は libSystem から 211 個を参照し、空の Rust プログラムより 144 個多い。そのうち 185 個のアドレスを保持するだけの C プログラムは 2,070 万命令・2.8 ms で、空のプログラムは 1,090 万命令・1.8 ms だった。1 個あたり約 52,000 命令、5 µs になる。dyld 4 は遅延束縛の対象も起動時に束縛し、chained fixups でも同じだった。3 MB の定数、9,000 個の再配置、libiconv への依存では命令数は変わらなかった。`/bin/dash` が 1.2 ms で起動するのは OS が事前構築したローダー情報を持つためで、同じファイルを再署名したコピー（インポート 275 個）は Tonari と同じ 2.6 ms・3,060 万命令だった。

`src/sys.rs` で、すでに参照している関数から 13 個の呼び出しを組み立てる。シグナル集合の 5 操作（Darwin では 32 ビットのマスク）、`sigprocmask`（`pthread_sigmask`）、`raise`（`pthread_kill`）、`getpgrp`（`getpgid(0)`）、`time`（`clock_gettime`）、`tc*` の 4 関数（対応する `ioctl`）である。対話入力の待機は、トラップ待機と同じ `pselect$DARWIN_EXTSN` を使う。インポートは 211 個から 197 個に、`-c :` は 2,340 万命令から 2,290 万命令になった（各 7 回、23.39–23.62 と 22.88–23.07）。4,000 回の起動の最小値は 2.5 ms から 2.4 ms。他のターゲットは静的リンクなので libc の定義をそのまま使う。

計測は `/usr/bin/time -l target/release/tonari -c :`、インポート数は `xcrun dyld_info -imports target/release/tonari | grep -c from`。正規表現、ソケット、ユーザー・グループの検索、ロケールなど、使用頻度の低い経路だけが使うインポートがさらに 70 個ある。これらを除いたプログラムは 350 万命令少なかった（1,680 万対 2,030 万、最小 1.9 ms 対 2.2 ms）。除くには初回使用時に `dlsym` で解決する仕組みが必要で、実装していない。

`tools/bench_noninteractive.py` の共通スクリプトとループの各ケースは、すでに Bash 5.3.20 の半分以下で、起動時間が支配的なケース以外は dash より速い。3 分の 2 を超えたのは `var=$(cut -c3-5 <<< "$string")` の 0.68 だけだった。コマンド置換の中のリダイレクト付き外部コマンドは 1 回 2.1 ms で、リダイレクトなしの 1.4 ms より遅い。Bash と同じく置換用のシェルを fork してコマンドの親にしているためである（コマンドから見た `$PPID` はそのシェル）。dash は元のシェルから直接起動する。

## 2026-12-19 · Differential bug hunt against Bash 5.3.20 / Bash 5.3.20 との差分によるバグ調査

About 60,000 generated cases were run in both shells, and the uncommitted audit changes above were reviewed again. Each item below was reproduced first and is covered by a test in `tests/shell.py`.

- **A signal sent to a new background shell was lost.** A forked child starts with the parent's handlers, which only record the signal. `Traps::after_fork` then cleared the record, so a `kill` that arrived in between did nothing. `trap 'rm -f x' EXIT; sleep 1 & p=$!; kill $p; wait $p; echo $?` printed 0 after one second in 10 of 10 runs, and the same script with `tail -f /dev/null` never returned. `Session::fork_shell` now blocks every signal across the fork until the dispositions are restored: 20 of 20 runs print 143. Bash 5.3.20 prints 143 in about nine runs of ten. `test_signal_sent_to_a_new_background_shell_is_not_lost`.
- **A redirected compound command replaced `PIPESTATUS`.** `{ false | true; } 2>/dev/null; echo "${PIPESTATUS[*]}"` printed `0` where Bash prints `1 0`. A redirected group, loop, `if` or `case` is one pipeline stage, and its status was stored as a one-element list. Only a simple command, subshell, `[[ ]]` or `(( ))` stage does that now. `test_redirected_compound_command_keeps_pipeline_statuses`.
- **`time` after a pipe.** `echo p | time cat` was a syntax error. Bash times only the start of a pipeline and runs the external `time` here. `test_time_after_a_pipe_is_an_ordinary_command`.
- **Indirection through a declared variable without a value.** `local l; echo "${!l-noref}"` failed with `invalid indirect expansion`; Bash prints `noref`. With `set -u` the plain `${!l}` is still an error and a form with an operator is not. `test_indirection_through_a_declared_variable_without_a_value`.
- **`${ cmd; }` inside a condition with `inherit_errexit`.** `set -e; shopt -s inherit_errexit; if x=${ false; echo cont; }; then …` went on to the `then` branch. As in `$(…)`, the body now starts outside the condition, and because it runs in the current shell the shell exits with status 1. `test_current_shell_substitution_leaves_the_condition_with_inherit_errexit`.
- **Joining a modified `@` list.** With an empty `IFS`, `z="${a[@]:0}"` joined without a separator, where Bash uses a space. With `IFS=:`, a `case` subject, a `[[ ]]` operand and a here-document body joined `"${@:1}"` with `:`, where Bash uses a space as for the plain `"$@"`. 2,875 combinations of expansion, context and `IFS` differed in 146 cases before and 50 after. The remaining 50 are the documented cases where Bash exposes a 0x01 byte, and `declare z=${a[*]:0}` with an empty `IFS`. `test_modified_list_joins_like_the_plain_list`.
- **Status after too many operands.** `shift 1 2`, `exit 1 2`, `return 1 2` and `break 1 2` drop the rest of the line. The next line then saw status 1; Bash reports 2. With `-c` both shells still exit with 1. `test_extra_operands_drop_the_line_with_a_usage_status`.

The second review found six regressions in the audit changes. All were corrected before any commit.

- **A paste after Ctrl-C was dropped.** The check looked only for an end marker, so `^C` followed at once by a complete bracketed paste lost the paste. A start marker before the end marker now keeps everything. The independent review below corrected the rest of this item.
- **Wide and moderately deep brace expansions were rejected**, and the message named a byte limit. See the corrected item above.
- **`printf` precision.** A precision of `INT_MAX` was rejected too. It only selects the whole argument, as in Bash. A `*` width of `-INT_MAX` now fails like the positive one instead of writing 2 GiB.
- **`PROMPT_DIRTRIM`** was applied after control characters were made visible, so a short directory containing ESC was trimmed. It is applied to the stored path first. A tab is left as it is, as in Bash. `test_prompt_directory_is_trimmed_before_control_characters_are_shown`.
- **History lines lost under contention.** With a 250 ms bound, a 66 MB `history -w` in one shell made 13 of 800 `history -a` calls in others fail, and an interactive journal line was skipped without a retry. The bound is 2 s for the first wait and 20 ms while the lock stays held.
- **Tests.** The peak-memory check read the high-water mark of all children of the test process, which an earlier large child satisfies. It now reads the child's own usage from `wait4`.

A scripted `echo x^Ctouch typed<CR>` written at once loses the command in 1 of 150 runs before these changes and 2 of 150 after: the editor reads the command before it sees the interrupt. The regression test retries that step.

Not changed: after `sleep 20`, Ctrl-Z and `kill %1; fg`, Tonari reports the job as stopped with status 1 and shows `Terminated` at the next prompt. Bash 5.3.20 returned 146 in seven of eight runs and 143 in one. `"$u$@"` with no arguments and an unset `u` gives one empty argument where Bash gives none. `source` of a file with a NUL on the first line fails with status 126 where Bash drops the NUL and runs it.

約 6 万件の生成ケースを両方のシェルで実行し、上の監査で入れた未コミットの変更も再度レビューした。以下はすべて先に再現し、`tests/shell.py` に試験を追加した。

- **起動直後のバックグラウンドシェルへのシグナルが消えた**: fork した子は親のハンドラ（シグナルを記録するだけ）を引き継ぐ。その後 `Traps::after_fork` が記録を消すため、その間に届いた `kill` は何も起こさなかった。`trap 'rm -f x' EXIT; sleep 1 & p=$!; kill $p; wait $p; echo $?` は 10 回中 10 回、1 秒後に 0 を表示し、`tail -f /dev/null` を使う同じスクリプトは戻らなかった。`Session::fork_shell` は fork の前から処分を戻し終えるまで全シグナルをブロックする。20 回中 20 回 143 になった。Bash 5.3.20 は 10 回に 9 回ほど 143 を表示する。
- **リダイレクト付きの複合コマンドが `PIPESTATUS` を上書きした**: `{ false | true; } 2>/dev/null; echo "${PIPESTATUS[*]}"` は `0` を表示した（Bash は `1 0`）。リダイレクト付きのグループ、ループ、`if`、`case` は 1 段のパイプラインとして保持され、その終了値が 1 要素のリストとして保存されていた。単純コマンド、サブシェル、`[[ ]]`、`(( ))` の段だけがそうする。
- **パイプの後ろの `time`**: `echo p | time cat` が構文エラーだった。Bash が計時するのはパイプラインの先頭だけで、ここでは外部コマンドの `time` を実行する。
- **値のない宣言済み変数を経由する間接展開**: `local l; echo "${!l-noref}"` が `invalid indirect expansion` で失敗した（Bash は `noref`）。`set -u` のもとでは、演算子のない `${!l}` は引き続きエラーで、演算子付きはエラーにしない。
- **`inherit_errexit` のもとで条件の中にある `${ cmd; }`**: `set -e; shopt -s inherit_errexit; if x=${ false; echo cont; }; then …` が `then` 節に進んだ。`$(…)` と同じく本体は条件の外として始まり、現在のシェルで実行されるのでシェルが終了値 1 で終わる。
- **演算子付きの `@` リストの連結**: `IFS` が空のとき `z="${a[@]:0}"` は区切りなしで連結した（Bash は空白）。`IFS=:` のとき、`case` の対象語、`[[ ]]` のオペランド、ヒアドキュメント本文は `"${@:1}"` を `:` で連結した（Bash は素の `"$@"` と同じく空白）。展開・文脈・`IFS` の 2,875 通りのうち差分は 146 件から 50 件になった。残る 50 件は、Bash が 0x01 のバイトを露出する文書化済みのケースと、空の `IFS` での `declare z=${a[*]:0}` である。
- **引数が多すぎるときの終了値**: `shift 1 2`、`exit 1 2`、`return 1 2`、`break 1 2` はその行の残りを捨てる。次の行から見た終了値が 1 だった（Bash は 2）。`-c` ではどちらのシェルも 1 で終了する。

2 回目のレビューで、監査の変更に 6 件の退行が見つかった。すべてコミット前に直した。

- **Ctrl-C の直後のペーストが捨てられた**: 終了マーカーしか見ていなかったため、`^C` の直後に完全なブラケットペーストが続くとペーストが消えた。終了マーカーの前に開始マーカーがあればすべて残す。この項目の残りは下の独立レビューで訂正した。
- **広い、または中程度に深いブレース展開が拒否された**: メッセージもバイト数の上限と表示していた。上の項目を訂正した。
- **`printf` の精度**: 精度の `INT_MAX` も拒否していた。Bash と同じく引数全体を選ぶだけである。`*` で渡した幅 `-INT_MAX` は 2 GiB を書き出していたが、正の値と同じく失敗する。
- **`PROMPT_DIRTRIM`**: 制御文字を可視化した後の文字列に適用していたため、ESC を含む短いディレクトリが省略された。保存されているパスに先に適用する。タブは Bash と同じくそのまま出す。
- **競合時に履歴の行が失われた**: 上限 250 ms では、あるシェルの 66 MB の `history -w` の間に他のシェルの `history -a` が 800 回中 13 回失敗し、対話ジャーナルの行は再試行なしで飛ばされた。上限は最初の待機が 2 秒、ロックが保持され続けている間は 20 ms とした。
- **試験**: メモリの最大値の確認は、試験プロセスの全子プロセスの最高値を読んでいたので、先に大きな子がいれば常に通った。`wait4` でその子自身の使用量を読む。

`echo x^Ctouch typed<CR>` を一度に書き込むと、今回の変更の前は 150 回中 1 回、後は 150 回中 2 回、コマンドが失われた。エディタが割り込みに気づく前にコマンドを読んでしまうためで、回帰試験はその手順を再試行する。

変更していないもの: `sleep 20`、Ctrl-Z、`kill %1; fg` のあと、Tonari はジョブを停止中と表示して終了値 1 を返し、次のプロンプトで `Terminated` を表示する。Bash 5.3.20 は 8 回中 7 回 146、1 回 143 を返した。引数がなく `u` が未設定のときの `"$u$@"` は空の引数 1 個になる（Bash は 0 個）。先頭行に NUL があるファイルの `source` は終了値 126 で失敗する（Bash は NUL を除いて実行する）。

## 2026-12-19 · Independent review of PR #116 / PR #116 の独立レビュー

Codex (`codex exec -s read-only`) reviewed 1759700d against main with `target/release/tonari` 0.2.7 and Bash 5.3.20 on macOS arm64. It reported six regressions and six incomplete fixes on the changed paths. Each was reproduced, fixed and added to `tests/shell.py`.

- **Input after Ctrl-C went to the editor.** Looking for the end of an interrupted paste read everything queued, so with `^Cread -t .15 v; echo "$?:$v"<CR>echo DATA<LF>` written at once, `read` timed out and the editor ran `echo DATA`. Bytes kept by that scan now go back to the terminal with `TIOCSTI`, and only bytes the kernel refuses, or that would raise a signal again, stay with the editor. The scan waits at most 10 ms in all, within any `read -t` deadline, since the writer can still be queuing the packet on another CPU. Where Linux refuses `TIOCSTI` (`dev.tty.legacy_tiocsti=0` without root) it takes only what is already queued. 19 of 20 runs read `echo DATA`; the other one is the race in which the editor reads the command before it sees the interrupt, which main shows in 2 of 40.
- **Paste markers out of order.** With the end of an interrupted paste followed by a complete paste, the start marker of the second won and the canceled tail ran in 6 of 6 trials. The first marker in arrival order now decides.
- **A trapped `INT` resumed editing with the tail of the paste.** The drop now runs before every trap dispatched while editing, unless the editor is already discarding a canceled paste, and it also scans keys the editor has read ahead; those stay with the editor so that their order is kept. 0 of 40 runs executed the tail, against 7 of 30 before. An ignored `INT` sets no flag the editor can see, so that case is unchanged. Bash runs the tail in both.
- **Signals in a new asynchronous child.** Holding signals only until `after_fork` let a `QUIT` sent to `(sleep .02; exit 7) &` under `trap : QUIT` kill it in 13 of 14 trials before `SIG_IGN` was installed. `Session::fork_shell_then` runs the caller's signal setup in the child while every signal is still blocked; the background, pipeline, coprocess, named-descriptor and process substitution launches use it. 15 of 15 now return 7.
- **One join rule for both conditional operands.** Only the left `[[ ]]` operand joined `"${@:1}"` with a space, so `[[ "${@:1}" == "${@:1}" ]]` was false with `IFS=:`. The pattern and regex operands join the same way, and so do lists inside a selected operand such as `${x:-${@:1}}`.
- **Status 2 after too many operands** also reached command substitutions, pipeline stages and `( )` under `-c`, where Bash keeps 1. A narrower rule then broke builtin pipeline stages inside a group and asynchronous builtins. Bash maps the status by how the builtin was started, so Tonari returns to status 1 everywhere, as on main, and the earlier item above is withdrawn.
- **`printf` with a rejected `*` width** continued with width 0, so `printf -v v 'A%*sB%n' -2147483648 X n` stored `AXB` and set `n`. It now stops the format as Bash does, and `%n`, which ignores a width, accepts `INT_MAX`.
- **History lock backoff** after a timeout on one file applied to every file. It is now kept per device and inode, for up to 16 files. The interactive journal already ignores every open and lock failure without a message, and is left that way.
- **Brace expansion bytes.** Each nested level also copies the text after it, so `{1..1}` 128 times before a 1 MiB word held 137 MiB. That copied text, including parameter names and range spellings, is now limited to 64 MiB beyond the word itself, and such an input fails with `brace expansion exceeds byte limit` at about 70 MiB. Bash expands it in 18 MiB.
- **Completion preview capture** read through EOF before dropping NUL bytes. It now drops them as it reads, like the other capture paths.
- **`${| set -e; false; }` in a condition.** Leaving the condition whenever errexit is enabled in the body broke the condition inherited by an enclosing `$(…)` and tested `eval` and `source`. The body leaves the condition only with `inherit_errexit` and `errexit`, as before, and this case stays different from Bash. A lone `printf` in `${ }` now ends the shell in that mode inside `||` too, like any other body.
- **`set -u` with indirection.** Reporting `!v: unbound variable` affected modifiers, process substitutions and coprocesses differently from Bash. Under `set -u` indirection now behaves as on main: an `invalid indirect expansion` error for a declared variable without a value, where Bash reports an unbound variable or applies the operator.
- **Unquoted lists in `[[ ]]`.** Bash splits an unquoted `${@#z}` by `IFS` and joins the fields with a space. Tonari joins the elements with a space, which differs only when an element contains an `IFS` character.

Linux CI then failed in the paste test. There the editor can read input that arrived after Ctrl-C before it handles the signal: a scripted `echo x^Ctouch typed; echo ready<CR>` lost the command in 3 of 3 attempts, and `^\` inside a paste ran its tail. The shell now records that the terminal flushed its input whenever SIGINT or SIGQUIT arrives, trapped or not, and the editor checks that record for each key it reads. A key read after the signal is handed to the interrupt handling with the rest of the input, which drops a paste remainder and returns other bytes to the terminal in order. The record is cleared when an edit starts. The test passed 5 of 5 times on macOS arm64 and on Linux arm64 (static musl in Docker). The capture memory check now compares 100 MB and 400 MB of NUL input, since the CI build peaked at 85 MB for 400 MB where local builds used 9 to 14 MB; glibc Bash leaves the `%Z` name of a bad `TZ` empty; a Linux stack parses 12,000 nested arithmetic expansions; and comparisons that need Bash 5.3 skip older Bash.

**Withdrawn: dropping the rest of an interrupted paste.** A fourth review of 178d78fe..bfcc920b, from source, found seven more regressions in that handling: a canceled key sequence or macro replayed into the next prompt, without bound for a self-repeating macro; a trap run inside a `bind -x` command canceled the next edit; and the editor's own queued bytes could be returned to the terminal for a nested `read -e`, or out of order. Each round fixed one route and broke another, because the editor queue mixes decoder retries, macro expansion and terminal input, and the interrupt reaches the editor at different times on macOS and Linux. The paste items in this audit and in the review above are withdrawn, and `test_paste_containing_an_interrupt_byte_does_not_run_its_tail` is removed. Tonari again runs the tail of a paste cut by Ctrl-C or Ctrl-\, as on main and in Bash 5.3.20. A later change should let the editor read the interrupt character itself, so that the paste markers and the interrupt arrive in order.

The signal test's `{ sleep 5; }` case could hold the captured output open for 5 s when the signal arrived after the group started `sleep`: 86 of 100 runs on main under load, and 1 of 100 in Bash. Its output is now redirected.

Reported separately, unchanged in this PR: history expansion of later lines in one paste, a pasted command after one that returned 130, `PS0` before the history entry, `!!:1` inside brackets, `QUIT` in substitutions and in async subshells after `trap - QUIT`, `PIPESTATUS` after a failed compound redirection, `%n` into a failing nameref, tilde and `$` next to brace alternatives, brace expansion toggled by an earlier `${| set +B; }`, parameter names across line continuations, and a coprocess descriptor used by a pipeline stage.

Codex（`codex exec -s read-only`）が main に対する 1759700d を、macOS arm64 上の `target/release/tonari` 0.2.7 と Bash 5.3.20 でレビューした。変更した経路について退行 6 件と修正漏れ 6 件の報告があり、すべて再現して直し、`tests/shell.py` に追加した。

- **Ctrl-C の後の入力がエディタに渡った**: 割り込まれたペーストの終わりを探す処理がキューのすべてを読んだため、`^Cread -t .15 v; echo "$?:$v"<CR>echo DATA<LF>` を一度に書き込むと `read` がタイムアウトし、エディタが `echo DATA` を実行した。走査で残すバイトは `TIOCSTI` で端末に戻す。カーネルが拒否したバイトと、再びシグナルを起こすバイトだけをエディタに残す。書き込み側が別の CPU でまだ残りを積んでいることがあるので、`read -t` の期限内で合計 10 ms まで待つ。Linux が `TIOCSTI` を拒否する設定（root 以外で `dev.tty.legacy_tiocsti=0`）では、すでにキューにある分だけを取る。20 回中 19 回 `echo DATA` を読んだ。残る 1 回は、エディタが割り込みに気づく前にコマンドを読む競合で、main でも 40 回中 2 回起きる。
- **ペーストのマーカーの順序**: 割り込まれたペーストの終わりの後に完全なペーストが続くと、2 つ目の開始マーカーが優先され、取り消したはずの残りが 6 回中 6 回実行された。届いた順で最初のマーカーが決める。
- **`INT` を trap していると、ペーストの残りを持ったまま編集を再開した**: 編集中に実行するすべての trap の前に取り除く（取り消したペーストを破棄中の場合を除く）。エディタが先読みしたキーも走査し、順序を保つためそれらはエディタに残す。残りが実行されたのは 30 回中 7 回から 40 回中 0 回になった。`INT` を無視している場合はエディタから見えるフラグが立たないので変わらない。Bash はどちらでも残りを実行する。
- **新しい非同期の子のシグナル**: `after_fork` までしかシグナルを保留しなかったため、`trap : QUIT` のもとで `(sleep .02; exit 7) &` に送った `QUIT` が、`SIG_IGN` を設定する前に 14 回中 13 回子を終了させた。`Session::fork_shell_then` は、全シグナルをブロックしたまま子で呼び出し側のシグナル設定を行う。バックグラウンド、パイプライン、コプロセス、名前付き記述子、プロセス置換の起動がこれを使う。15 回中 15 回 7 を返す。
- **条件式の両側で同じ連結規則**: `[[ ]]` の左のオペランドだけが `"${@:1}"` を空白で連結したため、`IFS=:` で `[[ "${@:1}" == "${@:1}" ]]` が偽になった。パターンと正規表現のオペランドも同じく連結し、`${x:-${@:1}}` のように選ばれたオペランドの中のリストも同様にする。
- **引数が多すぎるときの終了値 2** がコマンド置換、パイプラインの段、`-c` の `( )` にも及んでいた（Bash は 1）。範囲を絞った規則では、グループ内の組み込みのパイプラインの段と非同期の組み込みが崩れた。Bash は組み込みの起動のされ方で終了値を決めるので、Tonari は main と同じくすべて 1 に戻し、上の項目は取り下げる。
- **`*` で渡して拒否された `printf` の幅** が幅 0 として続行したため、`printf -v v 'A%*sB%n' -2147483648 X n` は `AXB` を格納して `n` を設定した。Bash と同じく書式をそこで止め、幅を無視する `%n` は `INT_MAX` を受け付ける。
- **履歴ロックの待ち時間の短縮** が、あるファイルでタイムアウトした後にすべてのファイルに適用されていた。デバイスと inode ごとに、16 ファイルまで記録する。対話ジャーナルはもともと開く・ロックするときの失敗をすべて表示なしで無視しており、そのままにした。
- **ブレース展開のバイト数**: 入れ子の各段は後ろのテキストもコピーするため、1 MiB の語の前に `{1..1}` を 128 個置くと 137 MiB を保持した。パラメータ名と範囲の表記を含め、コピーされるテキストを語自体に加えて 64 MiB までに制限し、この入力は約 70 MiB で `brace expansion exceeds byte limit` になる。Bash は 18 MiB で展開する。
- **補完プレビューの取り込み** は EOF まで読んでから NUL を除いていた。他の取り込み経路と同じく読みながら除く。
- **条件の中の `${| set -e; false; }`**: 本体で errexit が有効になれば常に条件の外とする変更は、外側の `$(…)` から引き継いだ条件や、条件の中の `eval`・`source` を壊した。以前と同じく `inherit_errexit` と `errexit` のときだけ条件の外とし、このケースは Bash と異なるままにした。そのモードでは `${ }` の中の `printf` だけの本体も、他の本体と同じく `||` の中でシェルを終了させる。
- **`set -u` での間接展開**: `!v: unbound variable` を表示する変更は、修飾子、プロセス置換、コプロセスで Bash と異なる結果になった。`set -u` のもとでは main と同じく、値のない宣言済み変数に `invalid indirect expansion` を表示する（Bash は未設定変数として扱うか演算子を適用する）。
- **`[[ ]]` の引用符なしのリスト**: Bash は引用符なしの `${@#z}` を `IFS` で分割してから空白で連結する。Tonari は要素を空白で連結するので、要素が `IFS` の文字を含む場合だけ異なる。

その後 Linux の CI でペーストの試験が失敗した。Linux では、エディタが Ctrl-C のシグナルを処理する前に、その後に届いた入力を読むことがある。`echo x^Ctouch typed; echo ready<CR>` を一度に書き込むとコマンドが 3 回中 3 回失われ、ペースト中の `^\` では残りが実行された。SIGINT か SIGQUIT が届くと、trap の有無によらず端末が入力を破棄したことを記録し、エディタはキーを読むたびにその記録を確認する。シグナルの後に読んだキーは残りの入力と一緒に割り込みの処理へ渡し、ペーストの残りは捨て、それ以外は順序どおり端末に戻す。記録は編集の開始時に消す。macOS arm64 と Linux arm64（Docker の静的 musl）で 5 回中 5 回通った。取り込みのメモリ試験は 100 MB と 400 MB の NUL 入力を比べる。CI のビルドは 400 MB で 85 MB に達したが、手元のビルドは 9〜14 MB だった。glibc の Bash は不正な `TZ` の `%Z` を空にする。Linux のスタックでは 12,000 段の算術展開を解析できる。Bash 5.3 が必要な比較は古い Bash では省く。

**取り下げ: 割り込まれたペーストの残りを捨てる処理**: 178d78fe..bfcc920b をソースから見た 4 回目のレビューで、この処理にさらに 7 件の退行が見つかった。取り消したキー列やマクロが次のプロンプトで再生され、自分を繰り返すマクロでは際限がなかった。`bind -x` のコマンド内で実行された trap が次の編集を取り消した。エディタのキューにあるバイトが入れ子の `read -e` のために端末へ戻されたり、順序が入れ替わったりした。エディタのキューにはデコーダの再試行、マクロ展開、端末からの入力が混在し、割り込みがエディタに届く時機も macOS と Linux で異なるため、毎回一つの経路を直すと別の経路が壊れた。この監査と上のレビューのペーストに関する項目は取り下げ、`test_paste_containing_an_interrupt_byte_does_not_run_its_tail` は削除した。Ctrl-C や Ctrl-\ で切れたペーストの残りは、main と Bash 5.3.20 と同じく再び実行される。今後の変更では、エディタが割り込み文字を自分で読み、ペーストのマーカーと割り込みが順序どおりに届くようにする。

シグナル試験の `{ sleep 5; }` は、グループが `sleep` を起動した後にシグナルが届くと、取り込み中の出力を 5 秒開いたままにすることがあった（負荷時に main で 100 回中 86 回、Bash で 100 回中 1 回）。その出力はリダイレクトした。

別件として報告し、この PR では変更していないもの: 1 回のペーストの後続行の履歴展開、130 を返したコマンドの後に貼り付けたコマンド、履歴登録前の `PS0`、角括弧の中の `!!:1`、置換の中や `trap - QUIT` 後の非同期サブシェルの `QUIT`、複合コマンドのリダイレクト失敗後の `PIPESTATUS`、失敗する名前参照への `%n`、ブレースの選択肢に隣接するチルダと `$`、先行する `${| set +B; }` によるブレース展開の切り替え、行継続をまたぐパラメータ名、パイプラインの段が使うコプロセスの記述子。

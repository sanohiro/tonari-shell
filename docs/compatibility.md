# Bash compatibility audit / Bash 互換性の検証

<a id="marked-resize"></a>
## 2027-01-02 · Terminal reflow / 端末の折り返し直し

Run `python3 tests/shell.py target/release/tonari -k resize`.
For the [54-cell draft](engineering-notes.md#marked-resize), Bash 5.3.20
on macOS arm64 sends the whole line without an explicit break at 50
columns. Tonari reserves the last cell and uses hard line breaks. For
`TERM_PROGRAM=bcon`, `TERM_PROGRAM=kitty` or `TERM=xterm-kitty`, the
primary editor emits OSC 133 A/B and closes the edit with C before
execution and D with the resulting status. The rendered prompt and
literal markers in PS0 or PROMPT_COMMAND take precedence. Indirect
markers from arbitrary hooks cannot be detected reliably.

The PTY replay models marked reflow and clipping at 80 → 50 → 30 → 50
→ 80 → 37 → 100, including an output sentinel, multiple prompt lines,
Japanese, multiline paste, a moved caret and the completion picker.
The tests also cover rapid changes and nested editors. No live Linux
bcon or kitty session was available. A terminal that reflows edited
rows despite the mark or lacks integration may still leave a prefix.

上記コマンドで確認する。macOS arm64 の Bash 5.3.20 は 50 桁でも
[54 セルの例](engineering-notes.md#marked-resize)を途中で改行せずに出力する。
Tonari は右端を空け、明示的に改行する。上記の bcon・kitty 設定では
主プロンプトに OSC 133 A/B、実行前に C、終了時に D と終了状態を出す。
展開済みプロンプトや PS0・PROMPT_COMMAND の直接記述を優先する。
関数などを介した任意の出力は確実には検出できない。

PTY の出力を上記の幅で再生し、印を認識する折り返し型と切り取り型で
直前の出力、複数行プロンプト、日本語、複数行貼り付け、途中のカーソル、
補完候補を確認する。連続変更と入れ子の入力も別途試す。Linux の bcon と
kitty の実機は未確認。印を無視して再分割する端末や連携のない端末では
入力の一部が残る場合がある。

## 2026-12-30 · Continued history text / 履歴展開内の継続行

In `tests/shell.py -k double_quote_continuation_inside_history`, `!!`
inserts a backslash, newline and opening parenthesis after a continued dollar.
GNU Bash 5.2.37 and 5.3.20 reported unexpected EOF in the `read` example.
Feeding the expanded text literally consumes `a=wrong` as data. Tonari
preserves this input boundary and the quoted here-document in the sibling
test. See the [original witness](engineering-notes.md#2026-12-30--continued-dollar-before-a-backtick--行継続したドル記号とバッククォート).

`!!` が行継続と開き括弧を挿入すると、上記の `read` の例で Bash 両版は
入力末尾のエラーを出した。展開した文字列を直接与えた結果に合わせ、
Tonari は `a=wrong` をデータとして渡す。引用したヒアドキュメントも同じ扱いにした。

## 2026-12-30 · UTF-8 field boundaries / UTF-8 の区切り

In C.UTF-8, `IFS=月; read -ra a <<< "有月a"; printf '<%s>' "${a[@]}"`
prints `<有><a>` in Tonari and GNU Bash 5.3.20. Bash 5.2.37 instead
puts the isolated bytes `e6` and `89` in two separate fields before `a`.
With `IFS=' 雪'; x='a 雪b'; printf '<%s>' $x`, the local Bash 5.2.37 and
5.3.20 both print `<a><><><b>`. Tonari prints `<a><b>`. Consume the
complete delimiter after IFS whitespace and keep other characters intact.
Run `tests/shell.py -k mixed_ifs_byte -k ifs_separators`.

上の `read` は Tonari と Bash 5.3.20 では `有` を保つ。Bash 5.2.37 では
不正なバイト列に分断される。また、空白に続く `雪` では両版の Bash が余分な
空フィールドを 2 つ作った。Tonari は区切り文字全体を消費し、他の文字を壊さない。

## 2026-12-30 · Correcting a hint / 履歴候補の入力訂正

With `save apple fruit` in saved history, `save a`, `!`, Backspace, `p`,
Right and Enter should pass `apple` and `fruit` even when the last three
keys arrive together. Tonari uses fish 4.0.2's Right acceptance convention.
GNU Bash 5.2 has no automatic inline suggestion and Right at end rings the bell.
See `tests/shell.py -k history_hint_acceptance_after`.

保存済みの `save apple fruit` を上記の手順で呼ぶ。最後の 3 キーをまとめて
送っても 2 引数を渡す。右矢印で候補を採用する操作は fish 4.0.2 に合わせた。
GNU Bash 5.2 は候補を自動表示せず、行末の右矢印でベルが鳴る。

## 2026-12-27 · Repeated reads on shared files / 共有したファイルの反復読み込み

```bash
printf 'a\nb\nc\nd\ne\n' >input
exec 7<input 8<&7
for i in 1 2 3 4; do
    IFS= read -ru7 v
    printf '<%s>' "$v"
    if [[ $i == 3 ]]; then printf 'a\nb\nc\nlonger\nnext\n' >input; fi
done
read -ru8 w; printf '[%s]' "$w"
exec 7<&- 8<&-
```

On Linux x86-64 WSL2, GNU Bash 5.2.37, 5.3.20 and Tonari print
`<a><b><c><longer>[next]` with status 0. Replacing the loop reader
with `mapfile -tn1 -u7 v` or `readarray -t -n 1 -u 7 v` gives the
same result. The changed line is longer than the predicted length.
The next read on the alias starts after its actual newline.
See `tests/shell.py -k record_predictions` and
[throughput](benchmarks.md#record-reads-1227).

Linux x86-64 WSL2 の GNU Bash 5.2.37、5.3.20 と Tonari は上記の
いずれのコマンドでも終了値0で `<a><b><c><longer>[next]` を出力。
予測より長い行に変わっても、複製した記述子の次の読み込みは
実際の改行の直後から始まる。上記テストと[性能記録](benchmarks.md#record-reads-1227)を参照。

<a id="read-ifs-locale-1227"></a>
### Temporary IFS during case conversion / 大文字変換中の一時的な IFS

```bash
exec 7<<<$'é\né\né\né'
IFS=; declare -n LC_ALL=IFS; IFS=C.UTF-8; declare -u v
for i in 1 2 3 4; do IFS= read -ru7 v; printf '%s' "$v"; done
```

With initial `LC_ALL=C` on Linux x86-64 WSL2, GNU Bash 5.2.37 and
5.3.20 print `éééé`. Tonari now does too, with either attached or
separate flags and with stdin. A case-converting assignment can
observe IFS through a locale nameref. Even on prepared iterations it
needs the temporary empty value. The outer IFS remains `C.UTF-8`.
See `tests/shell.py -k read_ifs_locale`.

Linux x86-64 WSL2 で初期値を `LC_ALL=C` にすると、GNU Bash 5.2.37、
5.3.20、修正後の Tonari とも `éééé` を出力する。大文字変換が
ロケールの名前参照を通して IFS を読む場合、ループの3回目以降も
一時的な空の値が必要になる。オプションを分けた場合も標準入力も
同じで、外側の IFS は `C.UTF-8` のまま。

## 2026-12-27 · Child descriptors during substitution / 置換中の子の記述子

```bash
ulimit -Sn 5
x=${ { read -ru3 v 3<<<ok; echo "$?/${#v}"; } & wait; }
echo "$x"
```

Linux x86-64 WSL2. GNU Bash 5.3.20 prints `1/0` with descriptor errors.
In `subst.c`, `function_substitute` keeps both the anonymous file and
saved stdout across execution. Only the parent needs those handles.
Tonari deliberately makes both slots available for the child's pipe,
so the group prints `0/2`, as it does outside the capture. Both shells
can route child output to an outer capture with `exec 9>&1` and
`printf child >&9`. See `tests/shell.py -k capture_child`.

Linux x86-64 WSL2 の GNU Bash 5.3.20 は記述子不足で `1/0` と出力。
`subst.c` の `function_substitute` は匿名ファイルと退避した標準出力を
実行中も保持する。両方とも親だけが使うため、Tonari は子のパイプに
2本を使えるようにし、置換の外と同じく `0/2` を返す。明示的に
複製した記述子9から外側の出力に書き込む操作は両者で成功する。

## 2026-12-27 · Temporary input and captured output / 一時入力と出力の取り込み

Linux x86-64 WSL2. GNU Bash 5.2.37 and 5.3.20 agree with Tonari
on status 1 followed by `alive` in the following example.

Linux x86-64 WSL2 で次の例の出力は GNU Bash 5.2.37、5.3.20 と
Tonari のいずれも `1/alive`。

```bash
ulimit -c 0
ulimit -f 1
printf -v x '%70000s' X
: <<< "$x"
echo "$?/alive"
```

GNU `redir.c` reports ENOSPC for a short write. Tonari reports
EFBIG for the file limit. With `ulimit -f 0` GNU can die from SIGXFSZ
on the first write. Tonari still returns 1. An internal redirection
must not kill the shell or deliver an unrelated trap. A 5,001-byte
input can still succeed on a pipe of at least that size. A file-backed
input opened with `exec 7<<< "$x"` retains mode 0400. As an ordinary
user, `printf changed >/dev/fd/7` fails and the next read gets all
70,000 characters. See `tests/shell.py -k here_input`.

GNU Bash 5.3.20 and Tonari both print `0/ok` for
`umask 777; x=${ printf ok >/dev/stdout; }; echo "$?/$x"`.
Tonari keeps internal output owner-only (0600). GNU's memfd showed
0666. Tonari honors explicit TMPDIR, including /tmp. An unset or
empty TMPDIR permits a fresh Linux memfd, with a disk fallback when
unavailable. GNU uses a memfd even with TMPDIR set on this host.

With `ulimit -f 0; trap '' XFSZ`, `x=${ :; printf a; }` gives status 1
and empty x in both shells. For `x=${ printf a; }`, GNU gives the same
failure. Tonari directly builds a string and returns 0 with x=a.
Only an actual file write consumes the file limit. Check
`tests/shell.py -k current_shell_capture`, including escaped descriptors.

GNU は短い書き込みを ENOSPC、Tonari はファイルの上限超過を EFBIG として
報告する。上限0で GNU は最初の書き込みで SIGXFSZ を受けて終了することが
ある。内部の準備だけでシェルを終了したりトラップを発火したりしないよう、
Tonari は終了値1を返す。5,001 B を収容できるパイプがあれば同じ長さの
入力は渡せる。ファイル経由の入力は0400とし、一般ユーザーで上記の
記述子7を開き直しても入力は失われない。

umask 777 の上記の例では Bash 5.3.20 と同じく `0/ok` になる。出力は
所有者だけが読み書きできる0600を維持する。GNU の memfd は0666だった。
Tonari は明示した TMPDIR を尊重し、未設定か空の場合に Linux の memfd を
試す。失敗時はファイルに戻す。GNU は同環境で TMPDIR 指定時も memfd を使う。

ファイル上限0で XFSZ を無視すると、複数コマンドの例では両シェルとも
終了値1で x は空。単独の printf も GNU では同じ結果だが、Tonari は
文字列を直接作るためファイルの上限を消費せず、終了値0で x は a となる。

## 2026-12-27 · Current-shell substitutions under a condition / 現在のシェルで実行するコマンド置換と条件判定

With `set -e; shopt -s inherit_errexit`, GNU Bash 5.3.20 and Tonari
on Linux x86-64 give the results below. Each reports one invalid
number. GNU's `subst.c` handles inherited errexit and `execute_cmd.c`
propagates the ignore-return flag. In Tonari, `current_substitution`
applies the same exit decision to direct output and the evaluator.
Check `tests/shell.py -k current_shell_substitution`, including the
last argument seen by a subsequent expansion in the same command.

上記の設定で GNU Bash 5.3.20 と Tonari の結果は下表のとおり。
各例で数値の診断は1回だけ出る。単一コマンドの直接出力でも複数の
コマンドの評価でも同じ終了条件を使う。上記の試験では同じコマンドの
後続の展開から見える `$_` も確認する。

| Input / 入力 | stdout | Status / 終了値 |
|---|---|---:|
| `x=${ printf %d bad; } \|\| echo alt; echo end` | empty / なし | 1 |
| `eval 'x=${ printf %d bad; }; echo "$?:$x"' \|\| echo alt` | `1:0` | 0 |
| `eval 'x=${ :; printf %d bad; }; echo "$?:$x"' \|\| echo alt` | `1:0` | 0 |
| `x=$(echo ${ printf %d bad; }) \|\| echo alt; echo "$?:$x"` | `0:0` | 0 |

<a id="capture-lookup-1227"></a>
### Lookup and expansion during capture / 置換中の検索と展開

Linux x86-64, GNU Bash 5.3.20. With job control off, run
`function %foo { echo hi; }; eval 'x=${ %foo; }; echo "$?:$x"' || echo alt`.
Both shells print `1:` and diagnose `fg: no job control`. GNU
`execute_cmd.c` gives the job specification priority over the function.
The same applies to `$(%foo)` and `$(command %missing)`.

With `v=ab; declare -n IFS=RANDOM; RANDOM=42`, run
`eval 'x=${ echo $v $((1/0)); }; echo "$?:$x:$RANDOM"' || echo alt`.
Both shells print `1::26794` and diagnose division by zero once. Avoid
any speculative expansion that would consume a second separator.

In a directory containing only `one`, run
`shopt -s nullglob; v='/dev/fd/1/o?e'; exec 1<.; x=${ echo $v; }; echo "$?:$x" >&2; echo $v >&2`.
Both give `0:` then `/dev/fd/1/one`. Pattern expansion must see the
capture file or pipe first and the caller's directory afterwards.
Run `tests/shell.py -k substitution_dispatches -k substitution_globs -k current_shell_substitution`.

ジョブ制御を無効にした上記の例では、関数よりジョブ指定を優先し、
両シェルとも `1:` と fg の診断を出す。IFS が RANDOM の名前参照なら
展開失敗時にも読み取りは1回で、次の乱数は26794となる。最後の例では
one だけがあるディレクトリを標準出力に開く。置換内でパス名展開が見る
出力先はファイルかパイプなので一致せず、置換後は元のディレクトリから
one が見つかる。上記の試験で通常の置換と条件付きの置換を確認できる。

<a id="environment-1227"></a>
## 2026-12-27 · Environment, history and launch / 環境と履歴、起動

Linux x86-64, GNU Bash 5.2.37 and 5.3.20. Pass HISTSIZE=0 in the
environment and run `set -o history; set +o history; history -c; mapfile -tn1 HISTSIZE </dev/null; history -s saved; history`.
No output is expected. Both GNU versions and Tonari preserve the
previous limit on missing and invalid input. Assigning an actual empty
record retains [Tonari's unlimited setting](#here-readers-1227).
Removing index zero or all indexed elements releases the limit.
An unrelated index cannot change it. With five saved rows and an
initial limit of two, increasing the limit to five must not restore
discarded rows. `test_input_array_limit_increase_keeps_only_startup_suffix`
uses a new PTY for each assignment and checks rows 4 and 5. This test
covers Bash command semantics. Editing keys remain unchanged, with
fish 4.0.2 as the editing reference.

For X inherited as `bad` followed by byte ff, both GNU versions and
Tonari hide it from `printenv X` after `export -n X` (status 1).
Re-exporting lets the child print the original bytes (status 0).
This covers child environments, including a temporary prefix and
local -I. Shell text remains UTF-8. Parameter expansion and declare -p
do not render invalid bytes and appending script text cannot recover
that prefix. See `test_export_attributes_preserve_inherited_non_utf8_bytes`.

環境に HISTSIZE=0 を指定した上記のコマンドでは両版の Bash と同様、出力なし。
入力がない場合と値が無効な場合は以前の上限を維持し、空行は[従来の仕様](#here-readers-1227)
どおり無制限にする。添字0または全要素を削除したときだけ上限を解除する。
保存済み5行から最初に2行だけ読み、上限を増やしても4行目と5行目だけが
残ることを新しい端末で確認した。キー操作は変更していない。編集の参照は
fish 4.0.2。

末尾がバイト ff の継承値は export -n 後の子には見えず、再度 export すると
元のバイト列をそのまま渡す。一時代入と local -I も対象。シェル内の文字列は
引き続き UTF-8 に限り、変数展開や declare -p で不正なバイトは表示しない。
文字列の追記でも元の不正なバイト列は復元しない。

For inherited HISTSIZE=0, a fresh uninitialized local removes the
limit for the function. A scalar `local -I HISTSIZE` keeps zero. An
ordinary indexed assignment, unset or declaration after an empty
mapfile rechecks the missing first element. An untouched pending
reader keeps the limit. Restoring a nameref must not run a subscript.
See `test_pending_history_limit_rechecked_by_ordinary_array_operations`
and `test_history_limit_restore_skips_nameref_subscripts`.

`local -a X` alone leaves the outer export visible to child processes.
Assigning an empty array or converting an inherited scalar into a local
array masks it. GNU 5.3.20 can show stale X in an unprefixed child, then
hide it with `P=1 printenv X`. Tonari masks initialized arrays consistently.
For `local -Ia HISTSIZE` and `local -IA HISTSIZE`, Tonari keeps the
inherited value at index zero while GNU can drop it on conversion.
Tonari honors the requested inheritance. See
`test_local_array_shadows_inherited_scalar_only_after_assignment`.

環境から受け取った HISTSIZE=0 は、新しく未初期化のローカル変数を
作った関数内では解除される。スカラーの local -I では0のままとなる。
mapfile の入力が空だった直後は上限を維持し、通常の添字代入、unset、
宣言で要素0の有無を再確認する。名前参照を復元する際は添字を実行しない。

上記の local -a X だけなら子には外側の値が見える。空配列の代入や
継承値の配列への変換後は隠す。GNU 5.3.20 では一時代入の有無で古い
値が見える場合があるが、Tonari では初期化済みの配列を常に隠す。
HISTSIZE に -I と配列属性を指定した場合、GNU が値を落とす場合も
Tonari は継承の指定を尊重し、要素0に値を残す。

<a id="here-readers-1227"></a>
## 2026-12-27 · read and mapfile input / read と mapfile の入力

Linux x86-64, GNU Bash 5.2.37 and 5.3.20. The following checks in
`tests/shell.py` now agree with both versions. GNU `builtins/read.def`
keeps ignore_delim set once -N appears and probes read access for a
zero count. `builtins/mapfile.def` validates each -u as it is parsed.

Linux x86-64 で GNU Bash 5.2.37、5.3.20 の両方と一致する例。
GNU の read は -N の指定を維持し、0文字でも読み取り可否を確認する。
mapfile は各 -u を受け取った時点で検証する。

| Input / 入力 | Result / 結果 |
|---|---|
| `read -N1 -n3 x <<<x` | Status 1, x contains x and LF / 終了値1、x と改行を格納 |
| `x=old; read -n0 -u3 x 3>/dev/null` | Status 1, x empty / 終了値1、x は空 |
| `x=old; read -N0 -u0 x <&-` | Status 1, x stays old / 終了値1、x は old のまま |
| `x=old; mapfile -tu7 -u0 x <<<fresh` with 7 closed / 7は閉鎖 | Status 1, x stays old / 終了値1、x は old のまま |
| `a=(l old r); mapfile -tn1 -s1 -O1 a <<<$'skip\nnew\nextra'` | `l new r` |
| `exec 3<<<outer; read -ru3 x 3<<<inner; read -ru3 y` | `x=inner`, `y=outer` |

In `test_mapfile_rechecks_target_after_signal_during_input`, send USR1
between lines one and two. GNU 5.3.20 with `trap 'readonly a' USR1` and
`mapfile -tn2 a` writes both records despite readonly, then reads three.
The old Tonari silently discarded two. Tonari now reports status 1,
keeps only one, and leaves two for the next read. If a trap changes
a nameref, the next record follows its new binding. If the array
becomes associative, preserve its keys and fail. This extends the
[callback guarantee](#mapfile-callback-types) to signal traps.

上記の試験では1行目と2行目の間に USR1 を送る。GNU 5.3.20 は
読み取り専用になった配列にも2行目を書き、次の read は3行目を読む。
旧 Tonari は2行目を捨てていた。現在は終了値1を返して1行目を保持し、
次の read で2行目を読める。名前参照の変更は次の行から反映し、
連想配列に変わった場合はキーを保護して失敗する。
[コールバックの仕様](#mapfile-callback-types)をトラップにも適用した。

`test_input_array_setting_effects_follow_element_zero` loads PATH,
HISTSIZE and HISTFILESIZE using mapfile, readarray and read -a. After
`hash cat; mapfile -tn1 PATH <<</missing; cat </dev/null`, GNU Bash 5.2.37
and 5.3.20 run the stale entry and return 0. Tonari clears the hash
and returns 127. Both GNU versions keep two history entries or file
lines after loading 1. Tonari applies the new limit immediately to
history and explicit plain history files, as for a scalar assignment.
Writing above index zero leaves PATH alone.

In `test_here_input_ifs_subscript_uses_previous_status`, following false,
`declare -n IFS='a[$?]'` already points into a two-element array of colon
and comma. GNU splits `a,b` with the first separator, leaving one field.
Tonari uses the preceding command's status, giving two fields on both
input paths. The arithmetic target in `test_here_input_implicit_integer_keeps_caller_stdin`
uses the previous status in both shells.

上記の PATH 変更後も両版の Bash は記憶した cat を実行して終了値0を返す。
Tonari は検索結果を破棄して127を返す。履歴上限に1を読み込む例では、
Bash は2件を残し、Tonari はスカラー代入と同様、履歴と明示した通常の
履歴ファイルに即時反映する。要素0以外への代入では PATH を変更しない。

With HISTSIZE set to 0, mapfile with no input or an invalid first value
keeps that limit. After `mapfile -tn1 HISTSIZE <<<''`, GNU still keeps
zero. Tonari applies the documented empty-string value (unlimited).
See `test_mapfile_pending_history_limit_waits_for_an_actual_record`.

HISTSIZE が0のとき、入力がない場合も最初の値が無効な場合も上限を維持する。
空行を読み込む上記の例では GNU は0を維持し、Tonari は空文字列の仕様に
従って無制限にする。

上記の IFS の添字は直前の false の終了値で決まる。Bash では区切りに
コロンを使い1フィールドになるが、Tonari はどちらの入力経路でも
添字1のコンマを使い2フィールドに分ける。整数変数への読み込みでは
両シェルとも直前の終了値を使う。

## 2026-12-27 · Redirect order and EOF / リダイレクトの順序と EOF

Run `test_temporary_pipe_redirect_child_releases_duplicate` in
`tests/shell.py`. The parent redirects fd 3 temporarily around a
background job, restores it, sends another line, and closes it.
GNU Bash 5.2.37 and 5.3.20 and the old Tonari print `timeout` before
`before` and `after`. Tonari now prints `done` before those two lines.
No public writer remains and the child never restores the parent's
descriptors. Keeping an inaccessible writer can deadlock the reader.

With `ulimit -n 5` and a subsequent `echo "$?"`, both GNU versions and
Tonari write foo to x with `echo foo >x 2>&1`. With `echo foo >x 2>y`
both files are created empty and status is 1. Tonari reports the failed
save with its pathname in one diagnostic. An inert final command can
still omit restoration, as in `test_final_mapfile_with_one_spare_fd`.
The single direct writer keeps the [existing protection](compatibility/runtime-audit-v3.md)
against truncation. At limit 4 with only 0–2 open, `echo foo >x; echo "$?"`
reports 1 in both shells. Tonari leaves x untouched. Bash creates or
truncates it before discovering it cannot save stdout.

上記のテストでは、親が記述子3を一時的に変更して子を起動し、復元後に
もう1行送って閉じる。両版の Bash と旧 Tonari は `timeout`、新 Tonari は
`done` の後に `before` と `after` を出す。子が復元することのない書き込み端を
残すと読み手が永久に待つため、破棄する。上限5で後続のコマンドがある場合、
標準エラーを複製する例は成功し、別ファイルへ向ける例は空ファイル2個を
作って終了値1になる。Tonari は退避できないパスを1回で報告する。
復元不要の最終コマンドでは従来通り退避を省くことがある。
単一ファイルに直接書く経路では既存内容の保護を優先する。上限4で
上記の echo が終了値1になるとき、Bash は x を作成または空にするが
Tonari は変更しない。

In `test_lastpipe_restores_input_after_nested_temporary_redirect`,
`echo piped | f <<<temp` runs `f(){ exec <<<inner; }` with lastpipe on.
Restoring fd 0 also restores whether it had been replaced. The next
read gets `outer` in both shells. Without the temporary input, Tonari
keeps the intentional permanent replacement (`inner`), GNU restores
`outer`. On Linux at limit 4, `echo abc 2>&- >>out` fails to save stdout.
Tonari closes the temporary file before diagnosing failure. GNU Bash
5.3.20 can write that diagnostic into out despite stderr being closed.
Tonari also refuses a temporary close of a live descriptor above a
lowered limit if an undo copy succeeded but dup2 could never restore
it. See `test_redirect_failed_move_preserves_above_limit_descriptor`.

上記の lastpipe の例では、標準入力を復元するときに恒久変更の有無も戻し、
次の read は両方で outer を得る。一時変更がない場合は従来の仕様通り
Tonari は inner、GNU は outer。上限4で標準エラーを閉じた上記の例では、
GNU 版で out に混入する診断を Tonari は書かない。上限を下げた後も
有効な記述子については、退避できても復元できない一時的な close を拒否する。

With job control off, a `lastpipe` consumer can install a child trap
while the pipeline is running. On Linux x86-64, Tonari and GNU Bash
5.3.20 printed `x/1` for the following command. Tonari at `22a4fb7`
printed `x/0`. Retain the child when the consumer can install a trap,
including through a function or an array subscript. See
`test_lastpipe_consumer_installs_child_trap` and
`test_lastpipe_read_subscript_installs_child_trap`.

```bash
shopt -s lastpipe
seen=0
printf x | { trap 'seen=1' CHLD; read -r -N 1 item; }
echo "$item/$seen"
```

ジョブ制御が無効なら `lastpipe` の末尾でトラップを追加できる。
上の例は以前 `x/0` だったが、現在は Bash と同じ `x/1` になる。
末尾の関数や `read` の配列添字からでもトラップを設定し得るため、
その場合は先行段の子プロセスを残す。

After `exec 20>&1; ulimit -Sn 15`, `exec -- 20>&-` succeeds in both
shells. With `exec 20>&- 3>&20`, the second redirect fails in both.
GNU 5.3.20 loses fd 20. Tonari preserves it for the caller because the
failed setup should be reversible. This requires the hard limit to
still permit fd 20. Check inheritance in a child after
raising the limit in `test_redirect_exec_failed_setup_restores_above_limit`.

上記の上限変更後も両者で exec による恒久的な close は成功する。
後続の複製が失敗した場合、GNU 5.3.20 は記述子20を失う。Tonari は
設定失敗時にハード上限が許す範囲で20を復元する。上限を元に戻した後の
子プロセスへの継承も上記のテストで確認する。

## 2026-12-27 · printf assignments / printf の代入

GNU Bash 5.2.37, 5.3.20 and Tonari print `foo:0:3` for
`x=old; x=new printf foo%n x; echo ":$?:$x"`. In a substitution,
`x=$(printf -v 'a[BASH_SUBSHELL-1]' %s 42); echo "$?/${a-unset}"`
prints `0/unset`. Tests under `-k captured_printf` also check that
switching BASH_XTRACEFD leaves the parent's descriptor open and locale
namerefs leave the parent's seeded RANDOM sequence intact.

With `declare -n r='a[-1]'; printf 'a%nb' r; echo ":$?"` both GNU versions
diagnose the invalid index but print `ab:0`. Tonari prints `ab:1`.
A failed count assignment must report failure just like a readonly
destination, even if the remaining text can be written. The same
rule applies to a nameref with no target.

GNU Bash の上記2版と Tonari では、一時代入と同名の %n の結果は
`foo:0:3`、子シェルの深さを使う例は `0/unset` になる。テストでは親の
トレース記述子と乱数列も確認する。負の添字の例は両版の Bash とも
エラーを表示して `ab:0` を出す。Tonari は読み取り専用の変数と同様、
後続の文字列を出力できても代入失敗を終了値に反映して `ab:1` とする。
参照先のない名前参照にも適用する。

<a id="runtime-audit-1222"></a>
## 2026-12-22 · Search previews and temporary descriptors / 検索表示と一時的な記述子

The local editing reference was fish 4.0.2.
With `echo older` then `echo newer`, Ctrl-R older Ctrl-E Ctrl-N Enter
prints `newer` in Bash 5.3.20 and Tonari. Ctrl-E also removes a failed
search prompt. Ctrl-R and Ctrl-S both search saved text in Tonari.
Ctrl-P XYZ Ctrl-P Ctrl-S XYZ Ctrl-E Enter prints `older` in Tonari and
`newerXYZ` in Bash with terminal flow control disabled. Tonari keeps
shared history separate from edits. Visiting a saved search result
leaves the temporary edit accessible to ordinary recall until acceptance.

In `test_temporary_pipe_redirect_survives_coproc_exit`, Bash 5.3.20
and the previous Tonari reported a bad descriptor and left the retired
pipe open. The redirected file belongs to the active function until
return. Tonari writes `hello` to it and leaves the retired end closed.
In C.UTF-8, `v=é; echo "${v/#??/X}"` prints `é` as in Bash 5.3.20.
The GNU build previously printed `X`.

編集操作の参照環境は fish 4.0.2。履歴に `echo older`、`echo newer` があるとき、Ctrl-R older Ctrl-E Ctrl-N
Enter は Bash 5.3.20 と Tonari で `newer` を出す。失敗した検索も Ctrl-E で
通常表示に戻る。Tonari の Ctrl-R と Ctrl-S は保存行を検索する。端末の
フロー制御を切った上記の Ctrl-S の例では Tonari は `older`、Bash は
`newerXYZ` を出す。共有履歴と一時編集を分けるためで、検索結果を見ても
行の確定までは通常の履歴移動で一時編集に戻れる。

上記コプロセスのテストでは Bash 5.3.20 と修正前の Tonari は記述子エラーを
出し、終了したパイプを開いたままにした。関数が戻るまでは出力先が有効なので、
Tonari はファイルに `hello` を書き、終了した端点を閉じたままにする。
上記の UTF-8 置換では GNU 版の出力が `X` から Bash と同じ `é` になった。

When saving a close redirect fails under `ulimit -Sn 3`, both shells
close the original descriptor. Bash 5.3.20 also loses the next pipe on
cleanup. In `test_temporary_pipe_redirect_failed_reservation_retires_owner`
Tonari preserves that independent pipe and reads `fresh` in either order.

`ulimit -Sn 3` で閉じる指定の退避に失敗すると両シェルとも対象を閉じる。
Bash 5.3.20 は後処理で次のパイプも失う。番号を再利用した別のパイプは
有効なので、上記テストでは Tonari はどちらの順序でも `fresh` を読み取る。

## 2026-12-22 · Canceling a paste / 貼り付けの取り消し

An ordinary exit status 130 in pasted commands still permits the next
line, as in Bash 5.3.20. A physical Ctrl-C or Ctrl-\ inside a bracketed
paste cancels the edit. Tonari waits for the closing marker so that
`touch ran` in the tail cannot run. If transmission has stopped, press
Ctrl-C again to return to the prompt. The next input then starts a new
command. Linux PTY tests cover both keys and split markers. macOS pending.

貼り付けたコマンドが通常終了で状態 130 を返した場合、Bash 5.3.20 と同様に
次の行も実行する。貼り付け中の Ctrl-C または Ctrl-\ は編集を取り消す。
後半の `touch ran` が実行されないよう終端まで待つ。送信が止まった場合に限り、
再度 Ctrl-C でプロンプトに戻り、以降を新しい入力として扱う。
Linux の端末で両キーと分割マーカーを検証した。macOS は未確認。

## 2026-12-22 · Audit after 1.0.0 / 1.0.0 後の監査

These cases now match Bash 5.3.20:

- `read -e -t` clears its variables on a timeout.
- `TERM` and `HUP` end the shell during `$(…)`, an earlier pipeline stage
  and `. <(…)` without waiting for the child.
- Ctrl-Z in a loop ends the loop with status 146 on macOS and 148 on
  Linux (128 + `SIGTSTP`). The stop signal still counts when the last pipeline stage has exited.
  Hooks, sourced files and traps do not print `[n] pid`.
- Jobs that are still stopped receive `TERM` and `CONT` at exit, after the
  `EXIT` trap. Partially running pipelines and jobs resumed by the trap are spared.
- `$name/` and `${name}/` complete with completion functions.
- Changes to a recalled history line survive moving to another line and
  back. Bash also keeps them in the list for later prompts. Tonari drops
  them when a line is accepted, because sessions share the history.
  Ctrl-R searches the saved text and shows it without the changes.

After Ctrl-Z stops `sleep 5`, enter `jobs` then `exit 23` at separate
prompts. Bash 5.3.20 and Tonari exit with 23 without another warning.
With `jobs -r`, Tonari still warns because the stopped job was hidden.
Bash can lose this warning. With `checkjobs`, unseen running jobs also
require a warning. Automatic logout never counts as a typed exit.

A history file line that cannot be
decoded is skipped with status 1, and later lines still load. A rejected
`declare a[1]=(x)` leaves the variable untouched. After Ctrl-Z in the
condition of `while`, that status replaces 0. The Readline
function `shell-expand-line` is still missing, which fzf's Alt-C needs
for directory names that require quotes.

次の動作を Bash 5.3.20 に合わせた。

- `read -e -t` は時間切れで変数を空にする。
- `$(…)`、パイプラインの前段、`. <(…)` の実行中に `TERM` や `HUP` を受けると、
  子を待たずに終了する。
- ループ中の Ctrl-Z は、macOS では状態 146、Linux では 148
  （128 + `SIGTSTP`）でループを終える。パイプライン末尾の終了後も停止シグナルで判定する。
  フック、読み込んだファイル、
  トラップでは `[n] pid` を表示しない。
- 終了時、`EXIT` トラップの後に、停止中のジョブへ `TERM` と `CONT` を送る。
  一部が実行中のパイプラインとトラップで再開したジョブは対象外とする。
- `$name/` と `${name}/` も補完関数で補完できる。
- 呼び出した履歴の行を変更し、別の行へ移って戻っても変更が残る。Bash は後の
  プロンプトの履歴にも変更を残すが、Tonari は履歴をセッション間で共有するため、
  行を確定した時点で変更を捨てる。Ctrl-R は保存済みの内容を検索し、変更前の
  行を表示する。

`sleep 5` を Ctrl-Z で停止し、別々に `jobs`、`exit 23` と入力すると
Bash 5.3.20 と Tonari は再警告せず状態 23 で終了する。`jobs -r` は停止した
ジョブを隠すため、Bash が警告を省く場合も Tonari は警告する。`checkjobs`
では未表示の実行中ジョブも対象とする。自動ログアウトは明示的な終了と区別する。

履歴ファイルの復号できない行は状態 1 で飛ばし、後の行は
読み込む。拒否した `declare a[1]=(x)` は変数を変えない。`while` の条件で Ctrl-Z を
押した後の状態は 0 ではなく、上と同じ値になる。Readline の `shell-expand-line` は未実装で、
引用符の必要なディレクトリ名に対する fzf の Alt-C で必要になる。

## 2026-12-22 · Script input (#128, #129) / スクリプト入力

Pipe `set -o history -H`, `echo hello`, then a nested loop in an `if`
with `echo 'a`, `!!`, `b'` on separate lines. Bash 5.3.20 and Tonari
print literal `!!`. See `test_history_in_fragment_uses_lexer_context`
for custom markers, POSIX mode and other branches. Long piped branches
now avoid repeated prefix parsing but still miss the
[timing target](benchmarks.md#input-128).

With the [compact example](engineering-notes.md#2026-12-22--existing-input-behavior--既存の入力処理),
Bash 5.2.37 executes `echo BODY` and exits 2. In a file or `-c`, Tonari
prints `<EOF)` then `echo BODY>` on the next line and exits 0, keeping
the text as data. On shared stdin, even redirected from a regular file,
`EOF)` closes immediately so a following `read` can consume its input.

上記の入れ子の引用内で Bash 5.3.20 と Tonari は `!!` をそのまま出力する。
独自の履歴文字、POSIX モード、他の分岐も上記テストで検証する。
長い分岐の再解析を減らしたが[速度目標](benchmarks.md#input-128)は未達。
開発ノートの例では Bash 5.2.37 は本文を実行し状態 2 で終了する。Tonari の
ファイルと `-c` は本文を保持し、2行を表示して状態 0 で終了する。標準入力を
共有する場合は通常ファイルからのリダイレクトでも `read` の行を先読みしないよう
`EOF)` で即座に閉じる。

## 2026-12-20 · Repeated reads and queued Enter / 反復読み取りと確定

GNU Bash 5.3.20 and Tonari both produce
`<a|1><b|2><c|3>[d 4]<e| 5><f|6><g|7>:partial|8` in
`test_raw_read_fields_recheck_offsets_and_ifs`. The live file offset, new
field separator and final partial record all matter. For Tonari's inline
completion (fish 4.0.2 reference), a queued Enter must follow explicit
acceptance. See `test_inline_completion_accept_before_queued_enter` and
[the timings and remaining differences](benchmarks.md#field-read-preview).

上記テストで Bash 5.3.20 と Tonari は同じ結果。別の読み取り後の位置、
区切り文字変更、末尾の不完全な行を保持する。fish 4.0.2 を参考にした
Tonari の薄い補完では、確定と同時に届いた Enter は確定後の行に適用する。

<a id="audit-117-disposition"></a>
## 2026-12-20 · Remaining cases from #117 / 残件の判定

Run `REFERENCE_BASH=/path/to/bash-5.3 python3 tests/shell.py target/release/tonari -k audit117 -k wait_next_explicit_saved_pid`.
Use Bash 5.3.20 for the new substitution syntax and operand status tests.
Bash 5.2.37 returns 1 on the script form of `shift 1 2` where 5.3 returns 2.

| Witness | GNU Bash 5.3.20 | Tonari and reason |
|---|---|---|
| `for i in 1; do (break 1 2); echo $?; done` | 0 | 1. Crossing the parent loop boundary is an error under [R3-EXEC-08](review-r3-runtime.md). Outside a loop both report 0. |
| Source a file containing `echo a\0b` with an actual NUL | prints `ab`, status 0 | 126. Apply the binary input check to sourced files before running any command. |
| `set -- a:b; IFS=:; [[ ${@#z} == "a:b" ]]` | 1 | 0. Conditional words preserve embedded separators. |
| `read x <<< "a b\ "` | `a b` | `a b `. Preserve an escaped space even when one variable receives several words. |
| `declare -n r=no; readonly no=1; printf xyz%n r` | prints `xyz`, diagnoses failure, returns 0 | Same output, status 1 because the write failed. |
| `echo "$(` then `echo "$LINENO"` then `)"` on three lines | 1 | 2. Report the physical line of the expansion. |
| `set -E; trap 'echo ERR' ERR; true \| (false)` | 3 calls | 2. Report the failing command in the child and its pipeline once in the parent. A second parent call would repeat trap side effects. |
| `(exit 3) & p=$!; wait "$p"; wait -n "$p"` on one line | 127, or 3 after job cleanup | 3 once. See `test_wait_next_explicit_saved_pid_is_delivered_once` for the saved PID lifetime. |
| Ctrl-Z during `sleep` then `kill %1; fg` | Stop or termination status depending on scheduling | Reap a disappearing process group instead of recording another stop. Linux PTY trials returned 143. |

`REFERENCE_BASH` には 5.3.20 を指定する。5.2.37 ではスクリプトの `shift 1 2` が 1、5.3 では 2 になる。
親のループへの制御移動は子の失敗、先頭行に NUL を含むファイルはバイナリとして扱う。
`[[ ]]` の要素内の区切り文字と `read` でエスケープされた末尾空白を保持し、`%n` の書き込み失敗を終了値にも反映する。
$LINENO` は実際の展開位置を返す。`ERR` は失敗した子と親のパイプラインで各 1 回とし、親で副作用を繰り返さない。
`wait -n` は改行や無関係な外部コマンドの有無に左右されず、保存済みの結果を 1 回だけ返す。
停止中のジョブが `fg` の直前に終了した場合は、停止状態を再登録せず終了結果を回収する。

<a id="issue-117"></a>
## 2026-12-20 · Issue 117 / 展開と終了状態

Compare GNU Bash 5.2.37 and 5.3.20 with the examples in
`tests/shell.py`. Run `python3 tests/shell.py target/release/tonari -k wide_padded -k declared_indirection -k pasted_exit -k interactive_parse_failure -k compound_redirect_failure`.

* `set -- {000..-1}` produces `000` and `-01`. Widths above 65,535 retain
  the sign and all zeros within the existing expansion budget.
* With `set -u; declare v`, `${!v-x}` yields `x`. Plain `${!v}` and
  `${!v#p}` report `!v: unbound variable` (127 under `-c`, 1 inside a
  process substitution or coprocess). An undeclared pointer remains invalid.
* An accepted multiline paste containing `/bin/sh -c 'exit 130'` followed
  by `echo $?` prints 130. A foreground SIGINT ending the command with 130 cancels pending lines
  even with an INT trap.
  At an interactive syntax error both `$?` and `PIPESTATUS` become 2.
* `false | true; { :; } <missing; echo "$? ${PIPESTATUS[*]}"` prints
  `1 1 0` in Bash because GNU execute_cmd.c returns before replacing the
  previous vector. Tonari reports `1 1` to describe the failed command.
  With `!`, Tonari reports `0 1`. An ambiguous redirect now follows the
  same rule and honors ERR and errexit unless the command is tested.

GNU Bash 5.2.37 と 5.3.20 で上記の入力を照合。ゼロ埋め幅が 65,535 を
超えても既存の上限内なら符号と桁数を保つ。`set -u` で宣言のみの変数を
間接参照したとき、既定値は使え、値が必要な場合は未設定を報告する。
通常の終了値 130 では確定済みの貼り付けを続行し、前景の SIGINT で 130 と
なった場合は INT トラップがあっても残りを破棄する。対話中の構文エラーでは両方の状態を 2 にする。
複合コマンドのリダイレクト失敗時は、Bash が直前の配列を残す一方、
Tonari は今回の失敗を示す 1 を記録し、否定は終了値だけに適用する。
曖昧な転送先でも同じ処理を通し、条件判定外では ERR と errexit を有効にする。

## 2026-12-18 · Substitution and patterns / コマンド置換と照合

GNU Bash 5.2.37 and the revised x86-64 release print `nested` and
`recovered` in separate runs of the following commands. The earlier
release exposed the outer PID and stopped with status 1 respectively.
With `shopt -s inherit_errexit` the second example should exit 1 silently.

```sh
export parent=$BASHPID
x=$(printf hi | /bin/sh -c 'test "$PPID" != "$parent" && echo nested')
echo "$x"

command_not_found_handle(){ false; echo recovered; }
set -e
x=$(tonari_missing_probe)
echo "$x"
```

Bash 5.2.37 と修正版は上の例を個別に実行すると順に `nested` と `recovered`。
旧版は外側の PID が見え、2例目は終了値 1 で止まっていた。
`inherit_errexit` が有効なら2例目は出力なしで終了値 1 が正しい。
See `test_capture_pipeline_parent_and_missing_hook` and
[the performance matrix](benchmarks.md#x64-audit).

## 2026-12-18 · x86-64 input and process witnesses / x64 の入出力とプロセス

On Pengwin WSL2, fish 4.0.2 with `--no-config` and a fresh HOME
executed `echo first` after `echo first`, `echo second`, Up, Up, Enter.
Tonari and Bash 5.2.37 also restored the older value in the checked
PTY workload. With a saved `v=saved`, then local `v=first` and `v=second`,
three Up keys in Tonari select second, first, saved. Three Down keys
restore the empty draft. Enter after `v=draft` sets exactly `draft`.
Use `tests/shell.py -k recall_across_session_boundary` with the executable
as the first argument. An explicit history-search-backward binding keeps
the cursor at the prefix, so the default-key fixture isolates INPUTRC.

In Bash and Tonari, `parent=$BASHPID; id=$(/bin/sh -c 'echo $PPID' <<<sample);
[[ $parent = "$id" ]]; echo $?` prints 1. Without the redirect it prints
0. Preserve that distinction even though ksh93 launches the redirected
utility directly. See `test_redirected_capture_parent_identity` and the
[measured exceptions to the performance targets](benchmarks.md#x64-dec18).

Pengwin WSL2 の fish 4.0.2（設定なし、空の HOME）で上記 2 行を実行後、
↑ ↑ Enter で最初の行を実行した。Tonari と Bash 5.2.37 の端末計測でも
古い方の値を確認。Tonari では自セッションの 2 行から保存履歴へ移動し、
↓ で空の下書きに戻った後も代入値が正しい。明示的な前方一致検索はカーソルを
接頭辞の末尾に残すため、標準キーのテストでは INPUTRC を分離する。
上の親 PID 比較は Bash と Tonari ともリダイレクトありで 1、なしで 0。
ksh93 が直接起動する場合もこの差を守る。[速度目標との差](benchmarks.md#x64-dec18)

<a id="external-results"></a>

## External tests and examples / 外部テストと実行例

The README highlights selected results from the [December 4, 2026 comparison](benchmarks.md#login-suite-memory).
The table gives the scope of each example and the results for the wider suite.
These tests check specific behavior. They do not confer POSIX certification.

README は [2026 年 12 月 4 日の比較](benchmarks.md#login-suite-memory)から一部の結果を紹介しています。
各行の中央が掲載例、右端が試験全体の結果です。POSIX の欄は `sh` として起動した際の動作試験で、認証を意味しません。

| Suite / 試験 | README examples / 掲載例 | Results for the tested cases / 試験対象全体の内訳 |
|---|---|---|
| [GNU Bash 5.3 regression tests / 回帰試験](compatibility/suite-speed/gnu-drivers.tsv) | Examples of exact matches / 一致した例 · `run-quote`, `run-extglob`, `run-procsub` | 85 groups on Linux x86-64. 26 exact matches, 48 differences, 11 inconclusive Bash controls / 85 組中 26 組一致、48 組に差分、参照 Bash の判定保留 11 組 |
| [yash POSIX](https://github.com/magicant/yash/tree/2.60/tests) | All cases with Tonari invoked as `sh` / `sh` 起動の全項目 | 11,034 passed, 30 failed, 14 skipped, 1 unexpected pass / 合格 11,034、不合格 30、スキップ 14、想定外の合格 1 |
| [Oils](compatibility/external-shell/README.md#what-ran--試験範囲) | `extglob-match`, 29/29 `PASS` | 2,770 Bash cases / Bash 比較 2,770 件 · 2,331 `PASS`, 116 `OK`, 90 `NI`, 78 `BUG`, 155 `FAIL` |
| [bensch](compatibility/external-shell/README.md#what-ran--試験範囲) | Interactive / 対話 `posix_core`, 119/119 `PASS` | Interactive / 対話 950/1,014 `PASS`. Builtins / 組み込み 831/875 `PASS` |

Count `tonari` in the [case results](native-2026-12-04-memory/upstream-memory.tsv.gz) and `amd64_verdict` in the [GNU results](native-2026-12-04-memory/gnu-memory.tsv.gz).
Each GNU group can include many scripts. Even a diagnostic wording change can affect the entire group.
The [unmodified brainbash interpreter](engineering-notes.md#brainbash) printed `A` in a separate December 3 test.

件数は[個別結果](native-2026-12-04-memory/upstream-memory.tsv.gz)の `tonari` 列と [GNU の結果](native-2026-12-04-memory/gnu-memory.tsv.gz)の `amd64_verdict` 列で確認できます。
GNU の各組には複数のスクリプトが含まれることがあり、診断文の違いだけでも組全体が不一致になります。
12 月 3 日には別途、[Bash 製の Brainfuck 処理系 brainbash](engineering-notes.md#brainbash) が無改変で `A` を出力することを確認しました。

<a id="pnut"></a>
## Pnut C compiler / Pnut C コンパイラ

[Upstream revision](https://github.com/udem-dlteam/pnut/tree/1193e7ece69d530383a8bac093b179887488858f)
· [Reproduction and timings / 再現手順と計測値](benchmarks.md#pnut-ci)

On 2026-12-18, macOS arm64, Tonari ran the shell compiler on its own C
source. All 254,279 generated bytes matched the native compiler's output.
The separate upstream `run-tests.sh sh` run uses the native compiler to
generate scripts, then executes them under Tonari.

2026-12-18、macOS arm64 でシェル版コンパイラに自身の C ソースを渡し、
ネイティブ版の出力と 254,279 バイトすべてが一致した。別途、公式試験では
ネイティブ版が生成したシェルスクリプトを Tonari で実行した。

| Outcome / 内訳 | Cases / 件数 |
|---|---:|
| Generated programs matched the golden files / 実行結果が一致 | 78 |
| Native compiler correctly rejected invalid input / コンパイラが正しく拒否 | 27 |
| Upstream disabled / 上流で無効 | 1 |
| Byte-oriented differences / バイト処理の差 | 2 |

The upstream summary includes the disabled macro test in its 106 passes.
The driver reports it separately. Both byte tests match their golden files
on GNU Bash 5.3.20. Tonari preserves UTF-8 shell text even in the C locale.

- `read-unicode.c` removes one character at a time with `${v#?}` but emits
  only its first byte with C-locale `printf`. For `v=💣`, Bash drops byte
  `f0` and retains three bytes. Tonari consumes the whole character.
- `read-all-chars.c` expects all 256 input bytes. Tonari's `read` reports
  `expected UTF-8 input` on invalid text. The generated program emits 19 bytes.
  See [the exact expected differences](../tools/bench_pnut.py).

上流の合格 106 件には無効なマクロ試験が 1 件含まれるため、分けて数える。
残る 2 件は GNU Bash 5.3.20 では期待値に一致する。Tonari は C ロケールでも
UTF-8 の文字境界を保つ。前者では絵文字を 1 文字ずつ除去するため先頭バイト
だけが出力され、後者では不正な UTF-8 の読み込みで診断が出る。いずれも出力と
診断を固定して照合し、時間切れや別の差は失敗とする。

<a id="directory-bindings"></a>
## 2026-12-18 · Directory variables, field splitting and repeated negation / ディレクトリ変数・単語分割・否定の反復

Compared with GNU Bash 5.3.20 on macOS arm64. Run the named tests in
`tests/shell.py` with `REFERENCE_BASH` set to the reference executable.

- `declare -i OLDPWD; v=$(cd child && pwd); echo "$?:$v"` now prints
  `1:` for an existing child directory and an absolute PWD. The assignment
  is arithmetic. An old PWD of `1+2` instead gives OLDPWD of 3.
  A nameref to `a[1/0]` aborts the substitution. A reference to `a[-1]`
  on an absent array reports failure but still updates PWD. Readonly
  variables do not undo chdir. Test `test_directory_assignments_propagate_arithmetic_failure`,
  `test_directory_binding_error_after_successful_chdir`,
  `test_directory_output_and_assignment_errors` and
  `test_directory_rotation_after_readonly_error`.
- `unset PWD; declare -n PWD="x[-1]"; cd child; echo "$?"` diagnoses
  the rejected assignment in both shells. Bash prints 0. Tonari prints
  1 so callers can detect the stale PWD. Arithmetic errors inside
  subscripts abort the command list even if the diagnostic also says
  readonly. For `readonly x=0` and an OLDPWD reference to `a[x++]`,
  Bash names `x` and Tonari names the outer destination `OLDPWD`.
  See `test_directory_arithmetic_readonly_is_fatal`.
- `unset PWD; OLDPWD=(old other); cd child` leaves index zero unset.
  Bash retains a null slot in its index list. Expanding all its values
  caused SIGSEGV in the reference shell on this machine. Tonari removes
  that slot and preserves index 1 and its value `other`. Check
  `test_missing_pwd_leaves_no_null_array_entry` on Tonari only.
- With `a=(' ' ':'); declare -n IFS='a[1]'; v='a:b c'`, explicit
  `"$IFS"` yields a colon. Unquoted `$v` gives `a:b` and `c`.
  Resolving a stored subscript during splitting could advance RANDOM.
  Quoted text fragments also require no implicit separator.
  See `test_split_ifs_does_not_evaluate_array_subscripts` and
  `test_quoted_fragments_do_not_draw_random_separator`.
- With `declare -n ref=IFS; g(){ unset IFS; : $((ref=3)); printf '<%s>' "$_" "$IFS"; x=132; printf '<%s>' $x; }; g`,
  Bash 5.3.20 prints `<3><3><132>`. Tonari prints `<><3><1><2>`.
  Splitting follows the live separator even when the write used a reference.
  See `test_arithmetic_write_through_ifs_reference`.
  名前参照経由で IFS を更新したときも、代入結果と後続の単語を新しい区切り文字で分割する。
- A separate limit remains for scalar references. With
  `sep=:; declare -n IFS=sep; x='a:b,c d'`, a function with
  `local sep=,` sees a comma in `"$IFS"` in both shells. Tonari also
  splits `$x` at the comma, while Bash still splits at the colon.
  Tonari uses the current scalar, including dynamic reads. Check
  `test_split_ifs_tracks_local_scalar`. With `x=abc; declare -n IFS=RANDOM;
  RANDOM=42; : $x $x; echo "$RANDOM"` the two reads give 1435 in Tonari
  and Bash prints 17772. With `a=(: :); declare -n IFS=a; v='a:b c'`,
  both read a colon from `"$IFS"`. Tonari uses element zero to split
  `$v` into `a` and `b c`. Bash leaves the value in one field.
- `[[ az == ??*!(a) ]]` succeeds in both shells. Wrapping the same
  pattern in `+(??*!(a)|a)` fails in Bash and succeeds in Tonari.
  One successful repetition is sufficient. Similarly `+(*!(a))`
  can match empty input once. See `test_repeated_nullable_negation_accepts_one_match`.

整数属性の OLDPWD に絶対パスを代入すると算術エラーになり、置換は失敗する。
範囲外の添字や読み取り専用の変数による代入失敗では、移動後の状態を保つ。
PWD が存在しない配列の末尾を指すと Bash は診断後も 0 を返す。Tonari は
更新失敗を検出できるよう 1 を返す。添字の計算自体が失敗したら入力を中断する。
上記の読み取り専用変数の診断では Bash が x、Tonari が OLDPWD を示す。
PWD が未設定で OLDPWD が配列の場合、Bash 5.3.20 では空の要素が添字一覧に
残り、全要素の展開で異常終了した。Tonari はその要素を除き、他の添字と値を保つ。

IFS が配列要素への名前参照なら、単語分割時に添字を評価しない。明示的な参照は
その値を読む。スカラーへの参照では、Bash が以前の区切りを使い続ける場合も
Tonari は現在の値を使う。配列全体への参照なら 0 番の値で分割する。
否定を含む上記の拡張パターンは単体で一致するため、
1 回以上の反復でも一致する動作を維持する。

## 2026-12-18 · Case words and job notifications / case 内の単語とジョブ通知

On macOS 27.2.1 arm64, Tonari bfed5cd and GNU Bash 5.3.20 differ on
the following inputs. Keep these results in Tonari. Run
`python3 tests/shell.py "$release" -k case_for_list -k stopped_job_label`.

* `case q in q) for w in esac; do echo "$w"; done ;; esac` prints
  `esac` from a file or stdin. Bash exits 2. Its `special_case_tokens`
  can recognize an outer case terminator after the inner `in`.
  Tonari's `for_clause` treats a word in the iteration list as data.
* `sleep 5 & s=$!; kill -STOP "$s"; sleep .1; jobs -l; jobs -s; kill -CONT "$s"; kill "$s"; wait`
  reports `Suspended (signal): 17` and `Stopped`. With job control off,
  Bash's `waitchld` omits WUNTRACED here, so Bash reports Running and
  omits the stopped job. With `set -m` on a terminal Bash also shows the
  signal description in the long listing. Preserve that detail and the
  actual stop even without job control. The short POSIX label is
  `Stopped(SIGSTOP)`. Signal descriptions depend on the OS and locale.
* `for i in {1..300}; do { :; } & done; for i in {1..300}; do /usr/bin/true; done; wait; jobs; echo end`
  prints only `end`. Bash can retain the last asynchronous job as Done
  before `end` after foreground work. Without the second loop both printed
  only `end`. Bare wait consumes completed jobs in Tonari, leaving stopped
  jobs available. This avoids reporting an already collected completion.

macOS 27.2.1 arm64 で上記の入力を比較し、次の挙動を維持する。

* ファイルでも標準入力でも、内側の for の列挙中にある esac は値として出力する。
  Bash は外側の case の終端と解釈し、構文エラーで終了する（状態2）。
* ジョブ制御なしの Bash では Running と表示し、停止一覧にも載らない。
  Tonari は実際の停止を反映し、詳細にはジョブ制御ありの Bash と同様に
  OS のシグナル説明を残す。短い表示は通常 Stopped、POSIX 時は Stopped(SIGSTOP)。
* 前景コマンドを挟むと Bash では最後の非同期ジョブの Done が残ることがある。
  Tonari では引数なしの wait で回収済みの完了を再通知せず、停止中のジョブを残す。
  前景ループを外すと両者とも end のみを出力した。

## 2026-12-18 · Declaration attributes and parsing / 宣言属性と構文解析

On macOS arm64, Bash 5.3.20 and Tonari 3c9115d both print `ab` for
`declare -n r=x; x=a; declare +n r+=b; r=changed; echo "$x"`.
Under `set -a`, the updated value from `declare +x x+=b` remains
visible to the next external command. A quoted `'@(a)'` stays literal
when an earlier substitution in the pattern enables extglob. In a case
arm, `esac` used as data does not end the arm. Check the direct Bash
witnesses in `test_append_declaration_attributes`,
`test_braced_substitution_parser_state` and `test_alias_join_complex_quotes`
in [tests/shell.py](../tests/shell.py).

上記の例は両シェルとも ab を出力する。自動エクスポート中に宣言で追記した値は
子プロセスに渡る。展開中に extglob を有効にしても引用した部分は文字列として扱い、
case の分岐内でデータとして使った esac は終端として扱わない。上記の試験では
引用された別名の後続コメントやヒアドキュメントを実行しないことも照合する。

## 2026-12-17 · Unicode replacement / Unicode 文字列の置換

The historical 572-line comparison at fc25e76 predates the empty-suffix
fix. On eb5a75a and d085068 the same [script](../tests/compat/nocasematch.bash)
matches GNU Bash 5.3.20 on 567 lines in en_US.UTF-8 on macOS. For all
five subjects, `@(|q)` can match an empty suffix. With `shopt -s extglob nocasematch; p='@(|q)'; s=A; echo "${s/%$p/[&]}"`,
Tonari prints `A[]` and Bash prints `A`. The suffix can start at the end,
so Tonari keeps the empty match. See
`test_extglob_star_followed_by_nullable_choice_or_plus_matches_empty_suffix`.

過去の572行一致は空の末尾の照合を修正する前の結果。今回の変更前後はともに
567行が GNU Bash と一致した。5件の違いはすべて上記の空の選択肢であり、
末尾で空文字列に一致した結果を置換する挙動を維持する。

With `nocasematch` and `patsub_replacement`, let p be 33 copies of k and
a be K followed by 32 copies of K. For `s=Kkkkkk:$a$p$p!`, GNU Bash
5.3.20 and Tonari on macOS arm64 in en_US.UTF-8 both produce
`Kkkkkk:<$a><$p><$p>!` (variables expanded) for `${s//$p/<&>}`.
The first six characters stay untouched. The Kelvin sign occupies three
bytes and matches a single ASCII k. See `test_unicode_literal_replacement`
in [the integration suite](../tests/shell.py).

同じ条件で先頭の6文字とコロンはそのまま残り、後続の3件だけが山括弧で囲まれる。
ケルビン記号 K は UTF-8 で3バイトだが、照合時は k と同じ1文字として扱う。
`&` は元の大文字・小文字や記号を保持する。上記テストで先頭1件の置換、逆方向の
照合、配列、拡張パターンも確認する。

## 2026-12-17 · Scalar slice evaluation / 部分文字列の式評価

With GNU Bash 5.3.20 and Tonari, `set -- abc; i=0; printf '<%s> %s\n' "${1:9:i++}" "$i"`
prints `<> 0`. Offset 3 instead prints `<> 1`. A missing second argument
skips both expressions. An explicit empty argument with offset 0 and
length -1 still reports an error. Check
`test_slice_counted_scalar_and_skipped_positional_bounds` and
`test_absent_slice_subject_and_long_positional` for those cases, UTF-8
cuts, lengths across shift and reading through a reference.

GNU Bash 5.3.20 と Tonari は上の例で `<> 0`、位置を 3 に変えると `<> 1` を
出力する。未設定の第2引数は両方の式を評価しない。明示した空引数では位置 0、
長さ -1 はエラーになる。上記のテストで UTF-8 境界、shift 前後の長さ、名前参照を
通した読み取りも確認する。

With Bash 5.3.20 and Tonari, `test_reused_literal_assignment_and_long_folded_matches`
checks adjacent replacements, deletion, identity, no match and a long
case-insensitive pattern. Each & preserves the matched spelling.
`test_printf_variable_concatenation_preserves_values_and_nul` checks
empty and multiple arguments, literal backslashes, an array target,
the first NUL and repeated multi-field formatting.

Bash 5.3.20 と Tonari で連続置換、削除、同一文字列への置換、不一致、
長い大小文字無視の検索を確認した。& は元の大文字小文字を保つ。
printf は空引数、複数引数、バックスラッシュ、配列への代入、最初の NUL、
複数項目の反復を確認した。

## 2026-12-17 · Exact directory in a long list / 大量候補の完全一致

In the C locale with aa/ and aa!01 through aa!40, type `pick ./aa`,
Tab, Ctrl-S and `a`. Moving 32 times and accepting passes just `./aa!33`.
Clearing the filter restores aa/ first. With directory marks disabled,
accepting that entry then typing X passes `./aaX`. See
`test_picker_filter_restores_exact_directory_sort_position`.
Ctrl-S ranking is specific to Tonari. The editing reference remains fish 4.9.3.

C ロケールで aa/ と aa!01〜aa!40 を用意し、`pick ./aa`、Tab、Ctrl-S、a の順に
入力する。32回移動して確定すると `./aa!33` だけが渡る。検索を消すと先頭は
aa/ に戻る。ディレクトリ記号を無効にして確定後に X を打つと `./aaX` が渡る。
Ctrl-S の順位付けは Tonari 固有で、編集操作の参照は fish 4.9.3。

`test_project_argument_starting_exactly_at_window_boundary` verifies that
Tonari's saved argument completion passes `<--model><amber>` to printf
when the matching row begins at the first byte of the 256 KiB window.

履歴の直近256 KiB の先頭から始まる行も引数補完に使い、printf が
`<--model><amber>` を出力することを確認する。

## 2026-12-17 · Chained fc and history filters / fc の連続実行と履歴フィルター

With `echo OLD` followed by `fc -e :; fc -s OLD=REPLAY`, GNU Bash 5.3.20
and Tonari print OLD, OLD, REPLAY and retain only the original and the
replacement. After `echo two`, `fc -sl tw=xx -1` executes `echo xxo`.
Substitution also wins for `fc -l -e - -1`. With ignorespace, a leading
space on fc still allows `echo !!` in the editor to expand. Bash records
the edit. Tonari deliberately excludes it, including `!!:p`, to preserve
the user's history exclusion. With saved `echo abc`, HISTIGNORE set to
`&*` suppresses `echo abcdef` and `*&` suppresses `echo prefix echo abc`.
The previous command's wildcard characters are literal.

同じ行で fc を続けると、上記の例では元の行と最後の置換結果だけが残る。
一覧と置換の指定が重なる場合も Bash と同様に置換を優先する。ignorespace で除外した
編集結果も履歴展開は行うが、除外を守るため Bash と異なり履歴に追加しない。
保存済みの直前の入力も HISTIGNORE の複合パターンで参照できる。前の入力に含まれる
ワイルドカードは文字として扱う。

<a id="edited-history-20261217"></a>
## 2026-12-17 · Edited history / 履歴の編集と再実行

GNU Bash 5.3.20 and Tonari. Enter `echo aa`, `echo bb`, `fc -e : 1 2`,
`fc -s`. The output is aa, bb, aa, bb, bb. Each echo has its own entry.
A multiline if in the editor remains one entry with cmdhist on. A callback
that runs `history 1` sees the preceding command, and a failed editor leaves
no fc invocation. Edited `echo A` followed by `echo !!` prints A then echo A.
The tests check a comment, error status 2 and the absence of the unread
suffix after a syntax error or exit. The shared journal preserves executed
duplicates even when erasedups removes them from the session list.

With cmdhist off and an initial `echo before`, submit three lines
`if true; then`, `history -d -1; history -s replacement`, `fi`.
Both list the original echo, the opener and replacement in order. Tonari
also journals them once each. Substituting `fc -s before=after echo`
for the history insertion leaves `echo after` last.
The previous exclusion rule remains in force for space-prefixed fc under
ignorespace. Editing keys are unchanged from the fish 4.9.3 comparison.

上記の4入力で aa、bb、aa、bb、bb を出力し、独立した各コマンドを別々に記録する。
cmdhist 有効時の複数行の if は1件。編集関数から直前の入力を参照でき、編集失敗時は
fc を残さない。履歴展開、コメント、構文エラーと未実行行も照合。erasedups で
セッション上の重複を除いても共有履歴には実行した分を記録する。
cmdhist 無効時の上記3行は最初の echo、if の開始行、置換後の行を1回ずつ保存する。
ignorespace の除外方針と fish 4.9.3 と比較した編集キーは変更していない。

**History resizing.** In an empty interactive session with ignorespace,
enter `echo one` through `echo four`, ` history`, `HISTSIZE=2`, ` history`.
GNU Bash 5.3.20 changes echo four from 4 to 3 and reuses 4 for HISTSIZE=2.
Tonari keeps 4 for echo four and gives HISTSIZE=2 number 5. Otherwise a user
deleting the printed event 4 would remove the wrong retained command.
See `test_history_resize_preserves_published_numbers`. Explicit deletion can
still renumber subsequent events. The same distinction applies during fc.

**保持上限の変更**　上記の手順で Bash は echo four を4番から3番に変え、
4番を HISTSIZE=2 に再利用する。直前に確認した4番を削除した際に別の行を
消さないよう、Tonari は保持上限の縮小では4番を維持する。明示的な削除による
後続番号の変更とは区別する。fc 内の上限変更も同様。

Two edge observations from isolated interactive runs. For a replay ending
in an unfinished if, both report status 2 and retain the input. Bash 5.3.20
adds a trailing separator to the normalized line while Tonari omits it.
For an edited `echo B` followed by `!!:p`, both record the expanded line
without executing it again. In the piped Bash run the remaining input was
not processed. Tonari continues reading the following commands.

編集した if が未完の場合、両者とも終了状態2で入力を残す。Bash の正規化で付く
末尾の区切りは Tonari では付かない。上記の表示専用の展開は再実行せずに記録する。
パイプ入力で Bash は後続入力を処理しなかったが、Tonari は次の入力を続けて読む。

<a id="history-replay-20261217"></a>
## 2026-12-17 · Excluded fc and current history ranges / 履歴対象外の fc と削除範囲

With HISTCONTROL=ignorespace, enter `echo before`, ` fc -s`, ` history`.
GNU Bash 5.3.20 and Tonari print before twice and list one command. Without
the leading space, `fc -s` produces a second history entry. For
` fc -s before=after` both print after. Bash replaces the previous command
with `echo after`. Tonari preserves `echo before`, since an excluded invocation
has no entry to replace. Similarly ` fc -e true` adds a replay in Bash only.
Tonari keeps excluded input out of both recall and the journal.

With cmdhist disabled, one saved `echo saved` and separate lines
`if true; then`, `history -d 2`, ` fi`, both shells retain the saved row,
the deletion command and the last line. A range of 2-3 leaves just the
last line alongside the saved row even with ignorespace. Deleting the last
row with -1 keeps both earlier lines. The shared Tonari journal appends
survivors without rewriting other sessions' records. Verified with
`test_history_ignored_fc_replay` and `test_history_delete_current_block`.
The editing reference remains fish 4.9.3. No key bindings changed.

ignorespace で先頭に空白を付けた fc -s は2回目の実行を行い、履歴は1件のまま。
空白がなければ2件になる。空白付きで置換すると Bash は直前の履歴まで書き換える。
Tonari は対象外の入力で過去の履歴を変更せず、編集による再実行も同様に除外する。
cmdhist 無効時は先頭・途中・末尾・範囲を削除しても残った行を一度だけ追記する。
空白で始まる継続行だけが残る場合も同じ。fish 4.9.3 と比較したキー操作は変更なし。

## 2026-12-17 · Startup duplicates / 起動直後の履歴重複

GNU Bash 5.3.20 and Tonari, six saved commands `echo 1` through `echo 6`,
HISTSIZE=4. With ignoredups, ignoreboth, ignoredups:erasedups or HISTIGNORE
set to `unused:&`, re-enter `echo 6`. With erasedups alone, enter `echo 5`.
The next `echo $HISTCMD` prints 7 with or without Up then Ctrl-C. The saved
arguments visible alongside that command are 4, 5, 6 or, for erasedups, 4, 6, 5.
With cmdhist disabled and erasedups, two consecutive `echo x` continuations
inside an if block both remain. See `test_startup_history_duplicate_rules_before_recall`
and `test_startup_history_duplicate_continuations`. Editing keys are unchanged
from the fish 4.9.3 comparison.

保存6件、保持上限4件で上記の重複設定を使い、末尾の再入力または erasedups で
直前の1件前を再入力する。↑と Ctrl-C の有無にかかわらず次は7番で、表示順も
Bash と一致する。cmdhist 無効時は if 内で繰り返す継続行を両方残す。
fish 4.9.3 と比較した編集キーの動作は変更していない。

## 2026-12-16 · Preview expansion and history import / 一覧展開と履歴の読込

`test_picker_expansion_keeps_preview_order_after_directory_changes` selects the second of 80 names.
Even when item-00 disappears and item-000 appears before Ctrl-S, the original preview stays first
and Enter passes only item-01. The editing reference remains fish 4.9.3. The [memory tests](benchmarks.md#idle-memory-20261216)
check the last saved command, history clearing and the argument after dismissing a list in both shells.

80件のプレビュー後、Ctrl-S の前に item-00 を消し item-000 を作っても、先頭の表示順を維持し
2番目の item-01 だけを渡す。編集の参照は fish 4.9.3。メモリ試験では両シェルの保存履歴末尾、
履歴消去、一覧を閉じた後の引数も確認する。

## 2026-12-16 · Selection redraw / 選択移動の描画

`test_picker_repaints_changed_cells_and_resets_on_page_and_resize` moves with Tab and Down,
pages to 38/64, resizes to 40×12 and uses Shift-Tab. Enter twice passes only `item-36`.
The picker keeps Tonari's row order and bindings. The editing reference remains fish 4.9.3.

Tab と下矢印で移動し、PageDown で38/64へ進む。40桁12行に縮めて Shift-Tab で戻り、Enter 2回で
`item-36` だけを渡す。候補の並びとキー操作は従来通り。編集の参照は fish 4.9.3。

## 2026-12-16 · Picker corrections / 絞り込みの訂正

With case ignored, `test_picker_filter_correction_and_prepend_recheck_rank` enters Ctrl-S after Tab,
types `BC12`, adds a stray `z`, then uses Backspace and Ctrl-A followed by `A`. Counts go from
3 to 0 to 3 to 2. Two Enters pass only `abc12`. The [Alt-Up benchmark](benchmarks.md#oss-filter-20261216)
checks the older matching word on Enter in a fresh session. These are Tonari bindings.
The editing reference remains fish 4.9.3.

大小を区別せず Tab、Ctrl-S、`BC12`、余分な `z`、Backspace、Ctrl-A、`A` と入力すると
候補は3→0→3→2件になり、Enter 2回で `abc12` だけを渡す。Alt＋↑ は新しいセッションで
古い履歴の一致語が Enter で渡ることも確認する。いずれも Tonari 固有の操作で、編集の参照は fish 4.9.3。

## 2026-12-16 · Repeated formats and slash filters / 反復書式とスラッシュ絞り込み

GNU Bash 5.3.20 and Tonari both print `002:  q:abc:%:0f:0005:6;007:x :def:%:10:0008:9;`
for `test_printf_repeated_fields_keep_dynamic_width_and_fallback`. Each repetition consumes a
new width. In Tonari's Ctrl-S filter, `test_picker_slash_filter_preserves_literal_and_hidden_directories`
uses 128 directories, `nosort`, `mark-directories off` and a literal `missing/`. Filtering on `/` and
typing X after insertion passes two arguments, `missing/` and `X`. Selecting `d127` and continuing
passes one argument, `d127X`. This tests Tonari's picker. The editing reference remains fish 4.9.3.

上記の反復書式で GNU Bash 5.3.20 と Tonari の出力は一致し、幅は反復ごとに読み直す。
Tonari 独自の Ctrl-S 試験ではディレクトリ印を隠し、候補順を保持する。文字通りの `missing/`
を選んで X を続けると2引数、実ディレクトリ `d127` を選んで続けると `d127X` の1引数になる。
編集の参照は fish 4.9.3。

## 2026-12-16 · Selection and listing checks / 選択と一覧の検証

On macOS arm64, `test_completion_paging_and_width_independent_accept` checks selection, page changes
and the argument received after Enter. The first visible entries stay in place when the picker expands.
Direct Ctrl-S opens the full filter. With paging enabled, large Alt-? listings reserve space for a possible
mark, so a column can move to the next row near a width boundary. Check executable marks, links,
page turns and queued input with `test_completion_large_listing_marks_and_paging`.
The editing reference remains fish 4.9.3. The second Tab and explicit Ctrl-S are Tonari interactions.

macOS arm64 で上記試験により選択・ページ移動・Enter 後の実引数を確認する。
展開時も先頭の表示を保ち、直接 Ctrl-S で全件を絞り込む。ページ送りありの大きな Alt-? 一覧では
印の幅を確保するため、幅の境界で列が次の行へ移る場合がある。実行印・リンク・ページ移動・
先行入力も検証する。編集の参照は fish 4.9.3。2回目の Tab と明示的な Ctrl-S は Tonari 独自の操作。

## 2026-12-16 · A lone apostrophe and nonprinting characters / 単独の引用符と非表示文字

GNU Bash 5.3.20 and Tonari now both emit `\'` for a lone apostrophe with `%#q` and `%#Q`. The output parses back to a single argument. Apple Bash 3.2 also differs from 5.3 on the exact spelling of `%q` for `~`, so the byte comparison uses Bash 5.3. Indexed array output follows the same locale-dependent printability check as scalar declarations. See `test_printf_q_ascii_bytes_and_tilde_positions`, `test_lone_quote_output_and_reparse` and `test_array_nonprinting_unicode_listing` in [shell.py](../tests/shell.py).

単独の引用符に対する `%#q` と `%#Q` は GNU Bash 5.3.20 と同じ `\'` を出力し、読み直しても1引数になる。Apple Bash 3.2 は `~` の `%q` 表記が5.3と異なるため、バイト単位の照合には5.3を使う。添字配列もスカラー変数と同じロケールの表示可否判定を使う。再現は上記3試験。

## 2026-12-16 · Selection and partial names / 候補選択と入力途中の名前

On macOS arm64, GNU Bash 5.3.20 with `skip-completed-text on` repeats the extension in `Bo│.txt` when completing `Book.txt`. Tonari follows fish 4.9.3 here to pass the existing filename. The setting off still permits duplication. After accepting `"$HOME"/`, Tab must use the actual home even if a literal local `$HOME/` exists. Bash can choose the local directory. See `test_completion_quoted_variable_and_extension` and `test_completion_paging_and_width_independent_accept`. The picker keeps generator order across each row so Tab advances in that order. Fish usually fills columns first.

macOS arm64 で `Bo│.txt` を補完すると、GNU Bash 5.3.20 は `skip-completed-text on` でも拡張子を重複させる。実在する名前を渡せるよう fish 4.9.3 と同じ `Book.txt` にする。設定を off にすると重複を許す。`"$HOME"/` を採用してからの Tab では、Bash が文字どおりのローカル名を選ぶ場合も本来のホームを使う。再現は上記の端末試験。fish は通常縦に並べる。Tonari は Tab が生成順に進むよう横に並べる。

## 2026-12-16 · Completion order and arguments / 補完順と引数

On macOS arm64, `test_completion_inline_locale_order` checks the en_US.UTF-8 preview and full picker under `場所/` with directory and dangling links. Selecting the filtered result passes `場所/zzb63`. Fish 4.9.3 (`complete -C 'echo src/complete/inl'`) returns `src/complete/inline.rs`. GNU Bash 5.3.20 and Tonari both pass `files/item-Z` after typing Z after an ambiguous Tab in the symlink test. Tonari's live picker and ranked journal are extensions. `test_history_literal_and_parsed_option_ties` mixes plain, quoted and pipeline records, then verifies that Enter passes `--model` and `green tea` as two arguments.

macOS arm64 で上記の試験はディレクトリへのリンクと切れたリンクを使い、先頭表示と展開後の順序、絞り込み後の実引数を確認する。fish 4.9.3 でも上記の入力に対応するパスを確認した。リンクの試験で候補が複数ある Tab の直後に Z を打つと GNU Bash 5.3.20 と Tonari はともに `files/item-Z` を渡す。絞り込みと履歴の順位付けは独自機能。単純行・引用・パイプラインが混じる履歴から選んでも `green tea` は一引数になる。

## 2026-12-15 · Completion and editing / 補完と編集

**Second Tab / 2回目の Tab** · With `COMPREPLY=(aa ab)`, GNU Bash 5.3.20 invokes the callback for `mode a` Tab Tab with `COMP_TYPE/COMP_KEY` of `9/9` then `63/9`. Tonari displays the matches immediately and selects from that list on the second Tab, calling only `9/9` so a stateful function cannot replace the displayed choices. Alt-? requests `63/63` in both. See [callback_keys](../tests/review_r3_editor.py).

Bash は Tab を2回押すと補完関数を再実行する。Tonari は初回に一覧を表示し、2回目はその中から選ぶ。呼び出すたびに結果が変わる関数でも表示した候補を選べる。明示的に Alt-? で一覧を求める場合は Bash と同じ値を渡す。

**Midline completion and history navigation / 行途中の補完と履歴移動** · GNU Bash 5.3.20 and Tonari leave the closing quote on the right intact in `save "/tm│/File Name"` Tab, so Enter passes /tmp/File Name as one argument. Both call the echo completion function for `echo>out zu` Tab. Tonari uses the literal directory for `\~/Pr` with native file and directory generators and their file fallback. Bash -d can leave this prefix unchanged. Tonari also quotes a space-containing HOME so the completed path stays one argument where Bash splits the expansion.

After Ctrl-R finds the middle of three saved commands, Up/Ctrl-P and Down/Ctrl-N resume at the adjacent older and newer rows in both shells. Moving past the newest entry restores Tonari's original draft **and its cursor**. With `echo ta│il`, Ctrl-R middle Ctrl-N Ctrl-N X gives taXil in Tonari and tailX in Bash. Keeping the cursor follows Tonari’s usual draft recall rule. Tests in `tests/shell.py` cover `quoted_absolute_middle`, `adjacent_redirect_command`, `native_home_roots`, `filtered_single_arrow` and `reverse_search_navigation`.

絶対パスの途中で Tab を押しても右側の引用が保たれ、空白を含む名前を1引数で渡せる。リダイレクトがコマンド名に密着していても登録した補完関数を呼ぶ。両方とも上記 Bash と同じ。Tonari では組み込みのパス補完とファイルへの代替補完でもエスケープしたチルダを文字どおりに扱い、空白を含む HOME は引数が分割されないように引用する。

Ctrl-R で見つけた位置から ↑・Ctrl-P で古い方へ、↓・Ctrl-N で新しい方へ移動する。最新より下に進んだとき、Bash では行末に戻る。Tonari は通常の履歴移動と揃え、元の下書きとカーソル位置を復元する。上記の例では X が元のカーソル位置に入る。

**Review checks / 再レビュー** · macOS arm64. With `HOME='/Example Home'` and a filenames callback returning literal `$HOME/Projects`, GNU Bash 5.3.20 and Tonari both pass one argument for `save $HOME/Pr` Tab Enter. Before a separate X they pass two. At `save $HOME/Pr│ojects X`, Bash repeats the tail as Projectsojects. Tonari keeps Projects with its default overlap setting. The check stops at argument separators and operators, even when the typed suffix would match inside the generated quotes. A callback offering only `~root/` owns that choice. Only the built-in username list adds `~/`. With bash-completion 2.18.0, escaped or single-quoted home prefixes given to nested compgen refer to literal paths. See `test_completion_home_callback_quoting`.

空白を含む HOME と上記の補完関数で、カーソルの後ろに別の引数 X があれば両シェルとも2引数を渡す。ファイル名の途中で Tab を押したとき、Bash では末尾が重複するが、Tonari の既定では同じ末尾を1回だけ残す。補完で追加した引用符の内側では文字として一致しても、元の行で引数を分ける空白や演算子は消さない。`~/` を追加するのは組み込みのユーザー一覧だけ。補完関数が `~root/` だけを返す場合はその候補を使う。補完関数内の compgen では、エスケープや単一引用で展開を止めたホーム参照を文字どおりのパスとして探す。

GNU Bash 5.3.20 with bash-completion 2.18.0 completes `cd ~/Pr` and `ls $HOME/Pr` to Projects/ in a fresh home with that directory. Tonari keeps the home syntax. In fish 4.9.3 and Tonari, with Alpha/ and Alps/, `cd A` Tab ↓ s continues in Alpha/. Tab Ctrl-S s narrows the list to Alps/. Enter inserts the selection. A second Enter executes. Right, Ctrl-F, End and Ctrl-E accept a fully visible hint at line end. Tonari keeps prefix recall on arrows, chronological Ctrl-P/N and shell argument boundaries for Alt-F. The picker uses multiple columns for short names on wide terminals.

Tonari hides dotfiles until the basename starts with a dot. Use `bind 'set match-hidden-files on'` to show them. `skip-completed-text` defaults to on for exact overlap at point. Off retains Bash's duplicate suffix in `Book│.txt`. Explicit `menu-complete` and `menu-complete-backward` cycle through matches and the original word. A failed Ctrl-R refinement leaves the displayed command for review even where Bash would execute the last partial match. [PTY tests](../tests/shell.py) cover these choices with `-k completion -k picker -k reverse_search -k large_journal_tail`.

引用とホームは GNU Bash 5.3.20 と bash-completion 2.18.0、選択後の追加入力と薄い候補の採用キーは fish 4.9.3 を参照。↑↓ の前方一致、Ctrl-P/N の時系列移動、Alt-F の引数単位は維持。Alpha/ と Alps/ がある場所で `cd A`、Tab、↓、s は Alpha/s、Tab、Ctrl-S、s なら Alps/ に絞り込む。選択中の Enter は挿入まで。広い端末では短い候補を複数列に並べる。隠し名は既定で先頭のドットを入力してから表示し、`match-hidden-files on` で常に含める。カーソル右側と同一の補完分は重複させず、`skip-completed-text off` で従来動作に戻る。逆検索失敗時に Bash が直前の部分一致を実行する例でも、Tonari では編集に戻し意図しない実行を防ぐ。

<a id="local-main-audit-review"></a>

## 2026-12-07 · Wait delivery and editor cancellation / wait の終了状態と入力の取り消し

In default mode, Tonari delivers a saved PID once through explicit `wait -n -p id "$p"`, even after an ordinary `wait "$p"`. A second explicit `wait -n` returns 127 and unsets `id`. An ordinary numeric wait still retrieves the saved status. GNU Bash 5.3.20 returns 127 for `(exit 8) & p=$!; wait "$p"; :; wait -n "$p"` on one noninteractive input line, but returns 8 if a foreground external command or a new top-level input line causes job-table cleanup. It can then report the same saved PID repeatedly. When another process is running it can also block on an unrequested child. Tonari keeps the original audit's single-delivery rule so an unrelated launch, physical newline or pipeline optimization cannot hide or duplicate a saved completion. POSIX mode consumes the status on the first numeric wait. POSIX mode keeps running after a special builtin fails in an `if` condition. With `shopt -s execfail`, a missing executable returns 127 and the next statement runs. [Regressions](../tests/shell.py)

In a fresh interactive session with empty history and both `q` and `qexample` in the working directory, extending a filename from `q` to `qe` displays the remaining suffix. Right and Enter submit `qexample`. With `histverify` on, paste a history expansion and a second line that writes a file, then press Ctrl-C at the verification prompt. The next typed command runs and the pasted file is absent. The GNU Bash comparison covers shell results. The passive suggestion and Right-to-accept checks use Tonari's editor. A separate pre-existing case remains when a displayed positive match is renamed externally while editing. Right can still accept the old filename. Tab rechecks and inserts the new one.

Tonari は通常モードで保存した PID の完了を、対象を明示した `wait -n` に 1 回返す。GNU Bash 5.3.20 は改行や別プロセスの実行によって同じ結果が 127 から 8 に変わり、同じ PID を繰り返し返す場合がある。Tonari は次の完了を待つループを確実に終了できるよう、元の監査修正の規則を維持した。POSIX モードでは最初の PID 指定の wait で消費する。対話試験では候補の表示、右矢印での確定、Enter が渡した引数を確認する。履歴確認中の Ctrl-C では、貼り付けの後続行によるファイル作成も起きない。既に表示された候補を別プロセスが改名した場合には、以前の版から右矢印で古い名前を採用する差が残る。

<a id="darwin-fifo-child-exit"></a>

## 2026-12-04 · Waiting for a member while the last stage reads a FIFO / 途中段の wait と FIFO

On macOS, start a background three-stage pipeline with pipefail off. The first stage publishes its PID and exits 23, the middle exits 7, and the last reads a named FIFO. Enable pipefail, wait for the first PID, write `release` to the FIFO, then wait for the last PID. The expected statuses are 23 and 0, and the final reader must receive `release`. A second regression transfers a message in both directions with another child exiting 7, including an unused USR1 trap and an EXIT action. GNU Bash 5.3.20 on this Mac can lose this rendezvous as well. [Shell witnesses](../tests/shell.py) · [Trials](benchmarks.md#second-long-session)

macOS の 3 段パイプでは、起動後に pipefail を切り替えても途中段とジョブ全体をそれぞれ待てる。読み手に実データが届くことも必要になる。別の子が終了する間に FIFO を読み書きする試験では、何も登録しない場合、受信しない USR1 のトラップ、EXIT 処理をそれぞれ確認した。

An explicit, nonempty `trap ... CHLD` can observe an unrelated child's exit **before** the FIFO peer connects. Its interruptible wait still has a Darwin race if the peer connects and leaves at that moment. With an external peer, this can lose the message or leave the writer waiting. Separately, a synchronous USR1 trap that is itself the only writer for the interrupted read can wait indefinitely in both shells. An explicit non-child exit trap and a terminating signal with EXIT cleanup must still interrupt before any peer arrives. [Measurements and rejected prototype](benchmarks.md#second-long-session)

`trap ... CHLD` を明示し、FIFO の接続より先に別の子の終了を処理する経路には未解決の競合がある。外部の相手が同時に接続してすぐ閉じると、データ消失または待ち続ける現象が残る。別の例として、中断された読み取りに対して同期実行中の USR1 トラップ自身が唯一の書き手になる場合も、両シェルが待ち続ける。


A minimal reader-side input for the remaining CHLD race is below. Run it under a timeout in a fresh directory with a named FIFO `gate`. Repeat in separate shells. The expected output is `0/msg/0/7`. The two waits verify the producer and unrelated child respectively.

```sh
trap : CHLD
(exit 7) & other=$!
(printf 'msg\n' >gate) & producer=$!
IFS= read -r payload <gate; read_status=$?
wait "$producer"; producer_status=$?
wait "$other"; printf '%s/%s/%s/%s\n' "$read_status" "$payload" "$producer_status" "$?"
```

## 2026-12-04 · Job waits, unbound keys and shared history / ジョブ・キー解除・共有履歴

With GNU Bash 5.3.20 and Tonari, start an interactive shell, run `set +m`, then `(exit 23) & p=$!; /bin/sleep .08`. At the next prompt, `jobs` prints no completed listing and `wait "$p"` returns 23. The suite checks a real terminal and piped `-i`. Under both line editors, after `bind -r zb`, typing `azb` in `read -e` returns all three characters. Removing a real prefix or default binding still suppresses that key. [Shell regression tests](../tests/shell.py)

GNU Bash 5.3.20 と Tonari で、ジョブ制御を無効にして子を終了させた。次のプロンプトでは一覧から消え、PID を指定した `wait` は 23 を返す。実端末とパイプ経由の `-i` の両方で確認した。未登録の `zb` を解除した後の通常入力も `azb` のまま返る。有効なプレフィックスや既定キーの解除は引き続き効く。[回帰試験](../tests/shell.py)

In regular plain history, `printf abcdef >a; history -r a; printf 'ghi\njkl\n' >>a; history -n a` imports `abcdefghi` and `jkl`. Tonari protects the partial input from overwrite until the completed rows have been read. An incremental import of a shared file skips verified local rows, includes peer edits, and ignores an mtime-only touch. The private Tonari journal also preserves which duplicate was selected across Ctrl-R, Ctrl-S, a concurrent truncate and a trap that changes local history. The terminal test presses Enter and checks the selected command's effect. [History and PTY witnesses](../tests/shell.py)

通常形式の履歴を改行の途中まで読んだ場合、追記後の `history -n` で完成した行を読み込む。読み終えた後は同じファイルにも保存できる。共有履歴では他セッションによる編集を反映し、`touch` だけで自分の行が増えることはない。Tonari 独自ジャーナルの検索は方向転換、元ファイルの切り詰め、トラップでの編集後も、表示から Enter で実行した結果まで確かめた。[試験](../tests/shell.py)

## 2026-12-04 · Printing function arguments / 関数定義の再表示

A nonbreaking space (U+00A0) at the end of an unquoted argument is part of that argument. Printing `f() { echo arg ; }` with `declare -f`, unsetting it and evaluating the printed definition must still emit `61 72 67 c2 a0 0a` in hex. GNU Bash 5.3.20 preserves those bytes. Earlier Tonari trimmed the Unicode space when rendering the command. The regression covers both a literal wrapper and a multi-command function. [Shell witness](../tests/shell.py)

関数の未引用引数の末尾にある U+00A0 は引数の一部。定義を表示して読み直した後も UTF-8 の `c2 a0` が残ることを、単一コマンドの関数と複数コマンドの関数の両方で確認する。

During a trap, `BASH_COMMAND` names the interrupted command. A POSIX subscript in the action uses the aliases read with the action. A DEBUG action that changes `pick` from `echo 1` to `echo 3` and then expands `"${a[$(pick)]}"` in the same read unit prints `one` on its first invocation and `three` on its second. With ERR, a piped or background `printf` in the action still sees `false` as the interrupted command while resolving the action's alias. GNU Bash 5.3's `trap.c` enters `parse_and_execute` from `_run_trap_internal`. Tonari's signal, DEBUG, ERR and RETURN paths were checked through nested execution and shell forks. [Bash and Tonari regression](../tests/shell.py)

トラップ中の `BASH_COMMAND` は割り込み元を指し、アクション内の配列添字はアクションを読んだ時点の alias を使う。次のアクション呼び出しでは更新後の alias が見える。パイプやバックグラウンドの子でも二つの情報が混ざらないことを確認した。

<a id="retained-history-completion"></a>

## 2026-12-04 · History, completion and array updates / 履歴・補完・配列更新

A visible autosuggestion read from the shared journal can outlive its underlying row if `bind -x` or a programmable Tab callback runs `history -c`. After that callback, Right and Enter must execute only the remaining edited line. The PTY test waits for the original suggestion and checks the resulting filesystem effect. A completion loader returning 124 drops its old COMPREPLY, recognizes a newly installed definition even if its fields compare equal, and can retry via an alias. The alias witness checks both resulting argv elements on Enter. [Integration witnesses](../tests/shell.py)

履歴消去前の薄い候補を、消去後の右矢印で確定できないことを確認した。補完関数の終了値124による再試行では、古い候補を捨てて再登録やエイリアスを反映し、Enter で実際に渡す引数まで確認する。

With `complete -W word a b; compopt -o nospace a; complete -p b`, GNU Bash 5.3.20 prints `-o nospace` for b as well. GNU installs the same completion-specification pointer for both names. Tonari applies the option to the name given to compopt, as described by the builtin help, and b retains its original trailing space. Removing a leaves b's words intact. An indexed arithmetic update of GLOBIGNORE continues to refresh Tonari's glob filter, including when its initial contents came from mapfile. [Separate completion options](../src/completion_spec.rs) · [Indexed update witness](../tests/shell.py)

同時登録した a、b のうち a だけに `compopt` を指定したとき、Bash 5.3.20 では b の空白も消える。Tonari は明示された名前に変更を限定しており、両者で語リストを共有しても b の後続空白は維持する。

On Darwin, a large named source can observe subsequent appends. Bash 5.3.20 takes a snapshot when sourcing that file. The regression writes one command after the original end and verifies that Tonari runs it exactly once with correct line numbers. A directly executed script that overwrites a later unread command runs the replacement in both shells. Sourcing a duplicate fd that a command rewinds can expose an unfinished input unit in Tonari. The same witness exits 2 with the original and revised Tonari and exits 0 with Bash. GNU Bash 5.2.15 also differs from 5.3.20 on the default completion loader's alias retry and rings the terminal bell. [Script and PTY regressions](../tests/shell.py)

大きな名前付きファイルを source した後の追記は Tonari が読み、Bash 5.3.20 は読み込み時点の内容を使う。直接実行したファイルの未読部分を書き換える試験では、両シェルとも新しいコマンドを実行する。macOS の共有 FD を途中で巻き戻す試験では Tonari は従来どおり構文エラーで終了し、Bash は元の内容で完了する。

<a id="child-notifications-022"></a>

## v0.2.2 · CHLD during passive collection / CHLD 処理中の子の回収

When the shell collects an independent background job or process substitution during another child's trap, that child keeps its own notification and saved wait status. In the gated regression, the first trap releases a child that exits 19, waits for it to disappear using builtins, then runs a foreground command. GNU Bash 5.3.20 and Tonari 0.2.1 print `1/19` in this ordering. Tonari 0.2.2 prints `2/19`. Both independent children have an observable completion by the time the script prints. An action that starts and collects its own children is excluded from this count. Explicitly reinstalling a trap opts subsequent events into the new action. [Reproduction in the shell tests](../tests/shell.py) · [Timing and burst counts](benchmarks.md#release-child-notifications)

別の子の `CHLD` トラップ実行中に、通常の状態確認でバックグラウンドジョブやプロセス置換を回収しても、その子の通知を届ける。FIFO で終了順を固定した入力では、Bash 5.3.20 と旧 Tonari は通知1回・終了値19、修正版は通知2回・終了値19になる。トラップ自身が起動して実行中に回収した子は、同じアクションを繰り返す理由にならない。

When a CHLD handler calls `wait "$q"`, it consumes the target's event and preserves a separate child's notification. The FIFO regression returns two callbacks, status 27 for the target and status 19 for its sibling across jobs, substitutions and a nonfinal pipeline member. A bare `wait` in the same handler selects all jobs and the last substitution if its PID is `$!`. An older substitution or disowned child that concludes during this wait still produces a separate callback.

トラップから PID を指定して待つ試験では、通知2回、対象の終了値27、別の子の終了値19を確認した。引数なしで待つ場合も、古いプロセス置換とジョブ管理から外した子は別々に通知される。通常ジョブは引数なしの待機対象に含まれる。

<a id="launch-status-speed"></a>

## 2026-12-03 · Process launch and exit status / プロセス起動と終了コード

| Witness | Observed behavior on the reviewed release |
|---|---|
| `(exit 19) & wait` and `(exit 19) & wait "$!"` | The first returns 0, the second 19. With multiple numeric operands the final requested PID determines the result. |
| `set -o pipefail; (exit 19) \| (exit 7) \| true` | The pipeline returns 7 and `PIPESTATUS` contains `19 7 0`. Negating a pipeline changes its aggregate result while preserving the stage results. |
| `true \| true; ! { :; } <missing` in an empty directory | The redirect fails with status 1, so Tonari reports 0 and a one-element vector containing 1. GNU Bash 5.3.20 reports 1 and retains the preceding `0 0`. Tonari applies negation to the command that actually failed. |
| `f(){ trap 'return 3' EXIT; exit 17; }; f` and `f(){ return 3; }; trap f EXIT; exit 17` | The first exits 3. The second exits 17 because the helper returns to the cleanup action. A fatal unset expansion in cleanup preserves the incoming exit status. |
| `trap 'echo "$?"' EXIT; false; kill -TERM "$BASHPID"` | Cleanup prints 0 from the successful signal send. The parent observes termination by SIGTERM. An external child terminated by SIGTERM gives its shell status 143. |
| Executable text with no shebang | The script sees its positional arguments, command hash and lexical subshell depth through a foreground launch, redirect, substitution, pipeline, background command and explicit `exec`. A zero-byte executable returns 0 without running `BASH_ENV`. GNU can print an exec-format diagnostic for an explicit `exec` of an empty file even though it returns 0. |
| `v=$(<file)` with a CHLD trap | A file-only capture reads the current contents and leaves the child count unchanged. A named descriptor such as `$({fd}<file)` creates a substitution and captures empty stdout. |

With job control off, launch `(echo "$BASHPID" >first; exit 19) | (exit 7) | { read -r go; exit 0; } <gate &` with `pipefail` enabled. Save `$!`, read the first PID from its file, wait for that PID, and finally wait for the saved job. In four macOS arm64 trials an independent writer held the last stage until the first wait had been observed or a 250 ms observation period had elapsed. Tonari returned 19 before the writer released the last stage and 7 for the job afterward. Bash 5.3.20 waited for the release and returned 7 then 0. Tonari preserves separate observations for the requested member and the complete job. Both shells use the launch-time setting when the caller directly waits for `$!`. [POSIX.1-2024 pipelines](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_09_02) · [Regression](../tests/shell.py)

3段の終了値が 19・7・0 の場合、Tonari は先頭段の PID を指定した `wait` で、最終段の入力を待たずに 19 を返す。続く `wait "$!"` では起動時の `pipefail` に従って 7 を返す。macOS の Bash 5.3.20 はこの順に待つと最終段まで待機し、7、0 の順に返した。途中段の完了後に後段へデータを渡すスクリプトが進行できるよう、Tonari はこの差を維持する。

The raw process result and stdout agreed in all 342 comparisons with GNU Bash 5.3.20 on each of macOS arm64 and Linux x86-64. A negative Python process return code denotes signal termination. Three tests also observed a GNU stderr notification about a successful final pipeline stage after an earlier stage received SIGTERM. Tonari retains both stage statuses and omits that completion notice. A second diagnostic difference concerns `lastpipe` with job control off. For the single input line below, Tonari prints `outside` followed by `cleanup` on stderr. GNU can insert its saved `Terminated` message between them when the EXIT trap runs. A completed synchronous last stage has no pending job notice in Tonari. A subsequent independent foreground command killed by a signal still produces its own diagnostic. [Exact inputs and results](compatibility/suite-speed/exit-cases.tsv.gz) · [Regression tests](../tests/shell.py)

```bash
shopt -s lastpipe; true | /bin/sh -c 'kill -TERM $$'; printf '%s/%s\n' "$?" "${PIPESTATUS[*]}"; echo outside >&2; trap 'echo cleanup >&2' EXIT; :
```

GNU の `execute_cmd.c`・`jobs.c`、Bash マニュアルの Pipelines・Exit Status・Bourne Shell Builtins と、実際に起動した親子の状態を照合した。引数なしの `wait`、数値 PID 指定、ジョブ指定、各段の `PIPESTATUS`、`EXIT` 内の `return`、シグナルとしての終了を別々に観測した。直前のパイプの状態が残る Bash の例では、Tonari は失敗したリダイレクト自身の結果を保持する。macOS・Linux 各342件で終了状態と標準出力は一致した。上記のシグナル通知の有無と出力時点は互換差として残る。[検証範囲](compatibility/suite-speed/)・[実機計測](benchmarks.md#launch-status-speed)

With a trapped SIGCHLD in POSIX mode, a child that exits 3 before `wait` starts can yield 3 immediately. If the signal arrives while `wait` is blocked, Darwin reports 148 and a second wait for the same PID yields 3. The handler runs once in both cases. GNU Bash 5.3's enumerated POSIX-mode rule describes uninterrupted waiting, while GNU `jobs.c::waitchld` interrupts an active POSIX wait. The implementation follows the POSIX rule for trapped signals received while waiting. The manual probe now collects the child's status in both schedules and asserts stdout `3:1`, status 0 and an empty stderr. Both schedules were separately exercised with a precompleted child and FIFO release. [POSIX.1-2024 Shell Command Language §2.12](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/V3_chap02.html#tag_19_12) · [Manual probe](../tests/compat/posix_rules.py)

POSIX モードの `wait` は、子が先に終了すれば直接 3、待機中にトラップ対象の SIGCHLD を受ければ macOS で 148 を返す。後者は同じ PID をもう一度待って 3 を回収できる。以前の試験は、両方とも正しくてもスケジューリングの違いを不一致と数えた。修正版は子の終了値とトラップ回数の両方を固定し、各シェル100回とも `3:1` を確認した。

<a id="invocation-dynamic-variables"></a>

## 2026-12-03 · Invocation flags, startup files and Bash variables / 起動引数・初期化ファイル・組み込み変数

- GNU Bash 5.3.20 and Tonari retain the `s` in `$-` for `-sc`, preserve an explicit empty argument or `--` as the command name, and treat a dash-leading shopt operand as a literal option name. Long options precede the short-option phase. Noninteractive BASH_ENV sees the initial name and no imported PS1/PS2. A file subsequently uses its original operand as `$0` and keeps positional arguments set during initialization. Command strings retain the new name. Witnesses include `test_invocation_argv_stdin_flag_and_option_terminator` and `test_startup_prompts_argv0_and_script_handoff`. [Invoking Bash](https://www.gnu.org/software/bash/manual/html_node/Invoking-Bash.html) · [Bash Startup Files](https://www.gnu.org/software/bash/manual/html_node/Bash-Startup-Files.html)
- With `-e`, an initialization file sees the flag in `$-` and an explicit `set -e` makes its next untested failure exit. If BASH_ENV explicitly runs `set +e`, both shells clear the flag. Bash 5.3.20 can still abort the main command on `false`. Tonari honors the visible setting. Likewise a shopt listing reports the actual state at the time Tonari prints it.
- Declaring, exporting or marking a live variable readonly keeps its getter. `export BASHPID` followed by a parenthesized command still observes a new PID. `declare BASH_SUBSHELL=12` yields 12 and the nested level 13. Exported frame arrays still support element, `[*]`, and length reads. Explicitly converting a special scalar to an array drops the scalar callback. An inherited local that is unset and redeclared as an indexed array uses ordinary array storage through assignment and function return. GNU 5.3.20 did not return normally for some explicit redeclarations in that last family. Tonari keeps a regression for its ordinary array result. `set` listings retain the last observed LINENO. GNU can resample an exported LINENO while creating a pipeline, so a builtin listing redirected to a file makes a better witness for an assigned sample. [Bash Variables](https://www.gnu.org/software/bash/manual/html_node/Bash-Variables.html)
- When the first command is `export PIPESTATUS`, GNU 5.3.20 can return an empty array after a two-stage pipeline. Tonari returns both statuses, e.g. `7 8`. The Bash manual also specifies that replacing a valid `BASH_XTRACEFD` closes the former descriptor. The tested GNU build kept it open on valid-to-valid replacement. Tonari releases the former global sink and retains a shadowed outer sink across a temporary binding. Direct invalid assignment preserves the active sink. Within one command prefix, a valid value keeps the intermediate descriptor open and an empty value closes it, with or without redirections, matching GNU `xtrace_set`/`xtrace_reset`. Redirect undo never reopens a sink that the prefix released. A persistent prefix (POSIX special builtin) releases the caller's sink after its redirections succeeded and were undone, so a failed redirection keeps it and the builtin's own body can still write to it. `exec` keeps its redirections and may replace the process, so it releases the sink once its redirections are in place and before the program runs. A failed `exec` redirection keeps the sink, `BASH_XTRACEFD=8 exec 7>&2` leaves the new fd 7 open, and a replacement program does not inherit the released sink. Only a descriptor that a redirection actually installed counts as replacing the sink: `7>&7` does not, while the implicit fd 2 of `>&word` does. When a launch fails under `execfail`, redirect undo reopens a replaced sink, which is then released. An empty value closes the sink while the prefix is assigned, so no later release can close a descriptor that reused its number. A later empty value does not cancel a release still owed for the caller's sink. GNU Bash 5.3.20 never closes a valid former sink. After `exec 7>&1 8>&2; BASH_XTRACEFD=7; f(){ exec 7>&-; exec 7>&1; }; BASH_XTRACEFD=8 f 4>&1; unset BASH_XTRACEFD; echo new >&7`, Tonari prints `new`: the function's replacement fd 7 belongs to the script, so the outer sink is reattached only to a descriptor that redirect undo itself restored. GNU Bash 5.3.20 closes fd 7 and reports a bad descriptor, with or without `4>&1`. Regressions check the actual files, continued writability, and restoration. The manual inventory used `[[ -v name ]]` and `declare -p name` for 110 Bourne/Bash variables with a clean noninteractive environment. The sole presence difference is `BASH_LOADABLES_PATH`. Tonari ships no loadable native builtin interface. [Bash Variables](https://www.gnu.org/software/bash/manual/html_node/Bash-Variables.html)

GNU `shell.c` の `parse_shell_options` と `run_shopt_alist`、`variables.c` の動的変数とローカル束縛、`arrayfunc.c` の配列変換を実機結果と照合した。起動試験138通りが一致し、変数状態86通りでは直前のパイプラインの全ステータスを保持する4通りだけに差が出た。引数境界・ファイル展開・子プロセス・変数変換を組み合わせた追加62通りも一致した。対象の参照版は GNU Bash 5.3.20。オプションの表示文言や未対応のネイティブ組み込み読み込みは別扱いとした。前置代入の `BASH_XTRACEFD` は、リダイレクトの有無にかかわらず有効値では途中の記述子を残し、空文字では閉じる。リダイレクトの復元は前置代入が手放したトレース先を開き直さず、呼び出し元のトレース先は復元処理が実際に戻した記述子にだけ再接続する。関数が閉じて開き直した fd 7 は `unset BASH_XTRACEFD` でも閉じない（GNU Bash 5.3.20 は閉じる）。POSIX 特殊組み込みの永続前置代入は、リダイレクトの成功と取り消しの後に呼び出し元のトレース先を解放する（失敗時は保持）。`exec` はリダイレクトを残しプロセスを置き換えうるため、リダイレクト成功後・プログラム実行前に解放する（リダイレクト失敗時は保持）。置き換えとみなすのは実際に設置した記述子だけで（`7>&7` は対象外、`>&word` の暗黙の fd 2 は対象）、`execfail` で起動に失敗した場合は復元で開き直した旧トレース先を解放する。空文字は代入時に閉じるため、後から同じ番号を再利用した記述子を閉じない。後続の空文字は、呼び出し元のトレース先の解放を取り消さない。

- **Calendar locale restoration.** A non-empty invalid `LC_ALL`, or `LC_TIME` while `LC_ALL` is unset or empty, warns `setlocale: …: cannot change locale`. Changing `LANG` or clearing `LC_ALL` sets the `LANG` base and retries `LC_TIME` silently. When a prefix or local scope ends, each restored variable is retried in turn, the last prefix assignment first, as GNU Bash 5.3.20 does. A restored invalid `LC_TIME` warns again and keeps the locale the command used: `LC_TIME=fr_FR.UTF-8; LC_TIME=bad_A; LC_TIME=C true; printf '%(%B)T' 0` warns twice and prints `January`. `LC_TIME=bad_A; LC_ALL=C LC_TIME=C true` warns once, and the reversed prefix warns twice. Every value is restored before the hooks run, so the `LC_TIME` hook reads the restored value while `LC_ALL` and `LANG` count as the command's values until their own hooks run. A 285-case sweep of prefix orders, functions, `eval`, locals and an inherited invalid `LC_TIME` matched Bash. GNU runs the hooks in the order of its temporary-variable hash table. With up to six ordinary prefix assignments this is the reverse of the assignment order, which Tonari reproduces. Larger prefixes, such as `LC_TIME=bad_A; LC_ALL=C LC_TIME=C a= b= c= d= e= f= g= true`, and a local that is unset and reinserted, such as `f(){ local LC_TIME=C LC_ALL=C; unset LC_TIME; }`, can change GNU's order and its warning count. Tonari keeps the declaration order. GNU の復元フックはハッシュ表の順で動くため、7 個以上の前置代入や unset したローカルでは警告回数が変わりうる。Tonari は宣言順を保つ。 復元時は前置代入の後ろから 1 変数ずつ再試行し、無効な `LC_TIME` を戻すと再び警告してコマンド実行中のロケールを保つ。
- **Private descriptors.** Script and redirection backups move to a high descriptor with `fcntl(F_DUPFD_CLOEXEC)`, trying the minimums `255, 128, 64, 32, 16, 11, 10, 3` in order and never scanning numbers one at a time. Under `ulimit -n 10`, `. /dev/null` reaches the eighth minimum and still succeeds. Fd 10 stays free, so `exec {fd}>/dev/null` in a sourced script yields `fd=10` as in Bash. 内部用の記述子は固定の下限列を順に試して高位へ移し、`ulimit -n 10` でも `. /dev/null` が成功する。[回帰試験](../tests/shell.py)・[実測](benchmarks.md#invocation-dynamic-variables)

## 2026-12-03 · Release regression controls / リリース前の回帰試験

A line such as `EOF) middle` in a command substitution is part of the here-document until a full delimiter is read. A quoted substitution that uses the compact ending `EOF)"` can use that ending at EOF when no later full delimiter exists. An incomplete prompt date escape, such as `\D{%H:%M`, remains literal. Removing a member from `GROUPS` preserves its absence on subsequent lookups and counts. [Existing POSIX witnesses](compatibility/bash-source-review/gnu-cases.md) · [Executable regression tests](../tests/shell.py)

コマンド置換のヒアドキュメントでは、正規の終端行より前の `EOF) middle` や `EOF)"` は本文に残す。引用された置換で正規の終端が最後までなければ、省略形の `EOF)"` で閉じられる。未完のプロンプト日付書式 `\D{%H:%M` は文字どおりに表示し、`GROUPS` の削除済み要素は再参照や件数取得でも復活させない。

<a id="signal-lifetimes"></a>

## 2026-12-03 · Signals, traps and the next command / シグナルと次のコマンド

- A redirected external utility and an optimized pipeline reader return their own status to the substitution. A real SIGINT terminating a command substitution propagates in Bash mode. `$(exit 130)` returns ordinary status 130. In POSIX mode Tonari and GNU Bash 5.3.20 continue after the child-only signal with status 130. Bash 5.2.15 and 5.2.21 terminate the parent with SIGINT. Outside POSIX mode an EXIT trap sees the old assignment value in Tonari and Bash 5.3.20, while those 5.2 releases expose the partial captured output. For foreground keyboard tests, check the line after the interruption and the next successful read.
- With job control, GNU Bash 5.3.20 and the old Tonari could execute the rest of a line when a pipeline stage had already died of SIGPIPE before Ctrl-C terminated a later stage. Tonari now cancels the command list and publishes `PIPESTATUS=(130)`. Without job control a terminal interrupt killing the final stage also cancels the list if an earlier stage handled the interrupt. An explicitly ignored or caught interrupt has its own behavior.
- When the first CHLD callback from a three-stage pipeline removes its trap, it still processes all three collected events. In another caught signal, two separate self-deliveries at shell command boundaries run twice. Standard signals coalesced before the OS invokes the handler cannot be counted individually.
- During WINCH handling Tonari defers one further resize until the callback returns. GNU can drop it. Reinstalling CHLD inside a callback schedules subsequent reaped children as soon as the current batch finishes. GNU can leave them unreported until an unrelated child exits. A background command with job control disabled consistently ignores INT through word expansion.
- A function's EXIT cleanup prints once and the process still terminates by the original TERM even when cleanup calls `exit 17`. VTALRM, XCPU and XFSZ now invoke cleanup. Synchronous hardware faults and uncatchable signals are outside this cleanup check.
- In Bash mode a multi-target `kill` succeeds when at least one target succeeds. In POSIX mode an invalid target yields failure. GNU Bash 5.3.20 also diagnoses a malformed PID in POSIX mode but can return success even when it is the only operand. Tonari reports failure for that case. Signal listings honor the option terminator and POSIX signal-name spelling.

端末で先行段が SIGPIPE、後続段が Ctrl-C で終了したときは、後続コマンドを実行せずプロンプトに戻る。SIGINT による終了と数値 130 の通常終了は区別する。POSIX モードのコマンド置換内だけで SIGINT が発生すると、Tonari と Bash 5.3.20 は終了値 130 で次のコマンドへ進み、Bash 5.2.15・5.2.21 は親も SIGINT で終了する。通常モードの中断された代入では、EXIT トラップに渡る値も異なる。Tonari と 5.3.20 では元の値、確認した 5.2 系では置換の途中出力になる。POSIX モードで不正な PID を渡した場合も失敗を返す。GNU の参照箇所は `jobs.c` の `run_sigchld_trap`、`sig.c` の `termsig_handler`、`subst.c` の `command_substitute`、`builtins/kill.def`。回帰試験は `tests/shell.py` の `test_terminal_sigpipe_does_not_hide_an_interrupted_pipeline_stage`、`test_chld_action_drains_the_reaped_pipeline` など。[Regression witnesses / 回帰試験](../tests/shell.py) · [Measurements / 実測](benchmarks.md#signal-lifetimes)

<a id="arrays-clock-recursion"></a>

## 2026-12-03 · Boundary cases in arrays, clocks and nested input / 配列・日時・入れ子入力の境界

| Witness | Tonari result and reference |
|---|---|
| A zero-length associative slice and a repeated key in a replacement initializer | Zero requested values produce zero elements. A second `+=` on the same key accumulates the first write. Bash 5.3.20 can return elements for zero length or use the pre-initializer value twice. These explain four and six reference differences in the 390- and 588-case array matrices. |
| `TZ=Pacific/Apia` at 1325239199 and 1325239200 | Tonari prints 2011-12-29 23:59:59 −1000 then 2011-12-31 00:00:00 +1400. Darwin Bash 5.3.20 uses +1400 on both lines. Calendar and offset in Tonari identify the same instant. |
| `TZ=CET-1CEST`, January and July 2024 | CET +0100 and CEST +0200 in printf, history and prompts. For a POSIX string with no explicit DST rules, Tonari uses the available posixrules transitions at their local wall times and modern US rules as the fallback. Custom TZDIR lookup is available on both targets. Darwin Bash uses the system zone directory. Explicit POSIX rules specify transition times without host-default ambiguity. |
| `TZ=UTC0`, signed epoch −3 with `%05s`, or offset with `%-8z` | Tonari gives `-0003` and six spaces followed by `+0`. GNU libc gives `000-3` for the epoch and can apply the requested offset width to both digits and sign. Tonari counts one field. |
| Turkish uppercase month and Japanese era year | On Linux, the calendar locale selects the name. The character locale controls Turkish dotted I. `%EY\|%_EY\|%-EY` at 1709424000 in ja_JP.UTF-8 gives 令和06年, 令和 6年 and 令和6年. |
| In a script invoked with `top end`, source a file using `X Y`, then replace positional arguments | Tonari preserves the caller's invocation in the outer debug frame. Bash can leave the temporary source arguments there when extdebug is off. A source toggling extdebug still balances the frame it pushed. A nested no-op source preserves an outer `set --`. |
| Arithmetic with `a[~]`, `a['~']`, `a["~"]` | Current Tonari expands the bare tilde and keeps both explicit quotes literal. Darwin Bash 5.3.20 also expands the double-quoted tilde in an authored arithmetic expression. Debian Bash 5.2.15 keeps the bare tilde literal on the same input. Associative keys named @ and * keep their stored numeric values even in the older compatibility mode. |
| Move FD 3 to a previously vacant FD 4 for a function, or perform the move with `exec` | The function can use 4. On return 3 is usable and 4 is closed. With `exec`, the move persists. Bash 5.3.20 loses 3 after the function when the destination was vacant. Its explicit dup-and-close spelling restores 3. Tonari restores the caller's descriptor table for both spellings. |
| Two here-documents redirect stdin to the same command | The rightmost supplies stdin. Expansion of the earlier unquoted document still writes the expected marker to disk. Both shells match. |

配列のゼロ長スライス、引用したチルダ、負の数のゼロ埋め、呼び出し元に戻る FD は、それぞれ要求された長さ・引用・符号・スコープを保つ。Bash の版や libc で変わる結果は個別に残した。ZIP の FD 差分は実ファイルにも現れ、GNU の移動先 FD の検査条件まで確認できた。 [Regression witnesses](../tests/shell.py) · [Investigation notes](engineering-notes.md#arrays-clock-recursion)

<a id="shell-input-qa"></a>

## 2026-12-03 · Here-documents, captures, eval and streams / ヒアドキュメント・置換・入出力

| Witness | Observed result |
|---|---|
| A skipped legacy backquote contains an incomplete `if` | The caller continues, the skipped word emits no diagnostic. A selected backquote running `printf A` on the preceding line captures `A` and reports status 2. |
| `cat <<END` inside a capture uses a function argument | The body receives the current positional argument. Quoted and skipped bodies leave the marker function uncalled. An earlier failed input open wins over a later unset parameter in the body. |
| A function is defined with an early `)` before its here-document body, then its alias changes from `printf A` to `printf B` | Two calls retain their own physical bodies, use the new alias on both calls and produce one read-time warning. Adjacent and nested substitutions keep their respective bodies. |
| `shopt -s lastpipe`, initially disabled `pipefail`, then `false &#124; set -o pipefail` | Pipeline status 0, `PIPESTATUS=(1 0)`. The following pipeline uses the newly enabled option. |
| `eval`, `builtin eval` and `command eval` with quoted empty fields, a local variable, a pipe or ordered FD duplication | Checked stdout, stderr, status and the contents of redirected files through command string, file and stdin. |
| Ordinary job finishes while a builtin opens a FIFO or waits for a selected child | The sibling can be reaped while the FIFO is still blocked. A `CHLD` action can release a different selected child. Normal-mode wait preserves its status. POSIX interruption leaves the PID destination unset. |

An ordinary body line beginning `END text)` remains data in Tonari. GNU Bash 5.3.20 can treat the later parenthesis as a closer and discard body text. Tonari accepts an immediate `END)` at the compact closer. For an early closing brace in `${ q; cat <<E; }`, GNU collects the following body, then diagnoses an unexpected semicolon on execution. Tonari executes the parsed command and retains that collected body. In the stderr witness `f() { printf O; printf E >&2; }; f 2>&-; printf B >&2`, Tonari emits only the subsequent `B` on stderr. GNU can flush the closed-FD diagnostic after `B`. With `set -v`, a file or stdin ending without LF is echoed verbatim by Tonari. Bash 5.3.20 adds LF. For a final unquoted here-document backslash, Tonari and Bash 5.3.20 preserve it through all three input routes. Debian Bash 5.2 emits different bytes depending on the route.

In default mode Tonari retains an explicitly selected process-substitution status for another PID wait, including when a nested handler retrieved it. POSIX mode consumes it on a successful retrieval and can deliver a previously collected, unreported substitution to an unfiltered wait. When an ordinary job wakes a default-mode wait and its handler waits for a second, slower substitution, the outer unfiltered wait selects the completed job. Bash 5.3.20 can additionally print its internal `run_pending_traps` warning. Bash 5.2 rejects a process-substitution PID passed to `wait -n`. An independent, pre-existing alias difference applies to ordinary commands too. With `alias s='printf "<%s>" '` and `alias token=Z`, `s 'token' token` prints `<token><token>` in Tonari and `<token><Z>` in Bash. This is tracked separately from multiline backquote parsing. [Regression tests](../tests/shell.py) · [QA and measurements](benchmarks.md#shell-input-qa)

Bash 5.3.20 と、本文の取り込み・展開、バッククォートの部分出力、パイプ開始時の設定、`eval` の引数と FD の順序を照合した。データ行の途中に現れた `)`、閉じた標準エラーに向けた古い診断、末尾改行のない入力の表示は上記の Tonari の挙動を維持する。通常モードではトラップの内外で同じ子の終了値を取得できる。POSIX モードでは取得した時点で消費し、未通知のまま回収済みの子は引数なしの `wait -n` に一度だけ返す。Bash 5.2 の EOF と `wait -n` の版差、および引用語を挟んだ後続エイリアスの既存差は個別に記録した。

<a id="resource-operand-audit"></a>

## 2026-12-03 · Parameter operands, case patterns and if conditions / 変数展開・case・if

* With no arguments and `v` unset, standalone `"$@"` contributes zero arguments and `"${v:-$@}"` contributes one empty argument. With `IFS=:` and arguments `a:b` and `c d`, unquoted `${v:-$@}` contributes three arguments, `a`, `b` and `c d`. GNU Bash 5.3.20 joins them into the single argument `a:b c d`. Quoting the inner `"$@"` keeps two fields. A modified array or positional slice can still undergo field splitting and pathname expansion.
* After `set -- ''`, a call with `"${v:-$@}"${ set --; }` supplies one empty argument to the function and leaves the caller with zero positional arguments. A later current-shell substitution can replace the list, but earlier plain, prefixed and nested expansions must retain the values from their own position in the word. Both default and POSIX mode on Bash 5.3.20 agree. [Regression](../tests/shell.py)
* With `set -- aa bb`, the `case` pattern `p"$@"s` matches `paa` under default IFS. With empty IFS on entry it matches `paa bbs`. The subject, quoted star, and a pattern's first field have distinct rules. An assignment in a later pattern field still executes. A separator changed inside a pattern is captured when its list expands, including for slices and selected alternatives.
* After `false`, a case subject `$(printf x; exit 6)` makes status 6 visible to the arm in default mode, and status 1 in POSIX mode on GNU Bash 5.3.20 and Tonari. A later pattern or conditional operand can also read that status. Given `a=(0 1); x='a[$?]'`, `if false; then :; elif ((x)); then echo yes; fi` prints `yes`. The numeric `[[ ]]` and `-v` paths also check the status at the point of expansion.
* Tonari preserves literal separators and input bytes at the following GNU edge cases. With `IFS=:; set -- one two`, `"${v:-$@:$@}"` contributes `one`, `two:one`, `two` with `v` unset. GNU emits four arguments and drops the quoted literal colon. Leaving the outer expansion unquoted produces four fields in Tonari (`one`, `two`, `one`, `two`). GNU joins the result into one field. With `IFS=; a=('a b' z)`, unquoted `${a[@]#q}` in Tonari preserves both fields, while Bash 5.3.20 introduces a byte 0x01 before the space and joins the fields. With empty IFS and arguments `''` and `bb`, a quoted list in a case pattern matches the real string ` bb` in Tonari. GNU exposes its internal quoted-null marker in the comparison. The regression asserts the actual bytes and cardinality. A selected `${a[i++]:=ok}` also keeps Tonari's existing single-evaluation guarantee for a writable subscript.
* At the earlier snapshot, two job-control limits were observable. The subsequent [shell input audit](#shell-input-qa) fixed both. A shell blocked inside the OS opening a FIFO before any writer connects can defer collecting another child until the open returns. An explicit `wait` can defer a user-defined `CHLD` callback that would release the child it is waiting for. GNU Bash 5.3.20 can make progress through the callback in that case. Direct input waits on an already-open FIFO, foreground waits and captures were checked separately.

変数展開は引数ゼロと空引数1個、リスト全体の引用とスライスを分けて確認した。`case` では対象文字列、候補の最初のフィールド、後続フィールドの副作用を区別する。`if` と `elif` では左辺の置換や直前の失敗が添字内の `$?` まで伝わることを確認した。引用した区切り文字や実データの空白に対して、Bash が内部の制御バイトを露出する結果は採用しない。子の回収については、書き手が来る前の FIFO の open と、明示的な wait 中の CHLD トラップによる進行に既存の差が残っていた。同日の[追試と修正](#shell-input-qa)で両方を解消した。[回帰試験](../tests/shell.py) · [資源と速度の計測](benchmarks.md#resource-operand-audit)

## 2026-12-03 · Explicit command paths in POSIX mode / POSIX モードでのパス照会

For an executable `./q`, Bash 5.3.20 prints `./q` from `command -v ./q`, including after `set -o posix`. In POSIX mode Tonari prints the absolute pathname required for an operand containing a slash. The Yash upstream fixture `command-p.tst:223` checks this through a pipeline. The release test exercises both shell modes, command substitution and verbose lookup. [POSIX command utility](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/command.html) · [Regression](../tests/shell.py)

通常モードでは Bash と同じく入力の `./q` を表示する。POSIX モードでは実行可能な `./q` を絶対パスで表示し、`command -V` も同じ場所を示す。パイプ、コマンド置換、`sh` 名での起動を含めて確認する。

## 2026-12-03 · Script restart with closed streams / 標準入出力を閉じたスクリプトの再起動

On macOS, an already running shell can still invoke an executable text file after its own image has been unlinked. The pre-merge candidate misread a zero-length Darwin descriptor list as an error when the script closed all three standard streams. The final test covers ordinary execution and explicit `exec`. The child writes a marker through its own redirection and returns 7 on both Tonari and GNU Bash 5.3.20. [Shell regression](../tests/shell.py)

macOS で実行中のシェルのファイルを削除した後、標準入出力と標準エラーをすべて閉じて子スクリプトを起動する例を確認した。Darwin の記述子一覧が空でも正常に続行できる。通常起動と `exec` の両方で、子が新しく開いたファイルの内容と終了値を検査する。

<a id="ten-qwen-trials"></a>

## 2026-12-03 · Readline action names and case status / キー操作名と case の終了値

GNU Bash 5.3.20 accepts ASCII case variations of Readline function names. With `"\C-]": BaCkWaRd-ChAr` in INPUTRC, typing `aX`, Ctrl-], then `Z` gives the command the argument `aZX`. Earlier Tonari left the binding unknown. The same action catalog supplies key binding, lookup and unbinding. Full listings retain their order and named queries retain the user's spelling.

An explicit `bind -f <(producer)`, `bind -f /dev/fd/7` or `bind -f /dev/stdin` can read a writer's pipe to EOF. The process-substitution writer can arrive after the reader. File-backed inputrc uses its recorded extent, and automatic configuration ignores pipes. In the same prefilled descriptor witness GNU Bash 5.3.20 on Darwin loaded the macro. Debian Bash 5.2.15 returned zero but omitted it. Tonari loads the supplied macro on both platforms. [Inputrc witnesses](../tests/shell.py)

`bind -f` に明示したプロセス置換や既存のパイプ記述子から、書き手が渡したキー定義を読み込める。起動時の自動読み込みでは、パイプから入力を待たない。

Replaying a quoted `bind -X` dump in Bash 5.2.15 and 5.2.37 delivers two backslashes to the fixture. Bash 5.3.20 and both Tonari releases deliver one, the original argument. The PTY test records the reference version explicitly. A separate existing difference remains for keymap names. Bash accepts `bind -m EmACs`. Tonari reports an unsupported keymap. The action-name fix covers the function on the right-hand side of a binding.

A matched empty case arm returns zero. In `case k in k) false ;;& k) ;; esac`, older Tonari returned one and Bash returned zero. If the second pattern misses, the result is one. After a forced empty arm, a following body can still read the status of the last command that actually executed. For dynamic alternatives, the subject is fixed on entry, and each reached pattern sees the current shell variables and matching options. [Direct shell and PTY witnesses](../tests/shell.py)

GNU Bash 5.3.20 と同じく、inputrc で大文字と小文字を混ぜた操作名を指定しても、起動直後からキー割り当てが効く。前の節で `false` を実行してから空の節に一致する `case` は 0 を返す。再照合が外れた場合は 1、空の節を通った次の本体から見る直前のコマンドの終了値は 1 のまま。動的パターンの副作用と、途中で変更される変数・照合オプションも確認した。[計測](benchmarks.md#ten-qwen-trials)

<a id="editor-color-paint"></a>

## 2026-12-03 · Wrapping a grapheme across keystrokes / 打鍵をまたぐ書記素の折り返し

With a 14-column terminal and an eight-column prompt, enter `s 'a`, then U+0600 ARABIC NUMBER SIGN and ASCII A in separate key events. Tonari reserves the last physical column. The pair forms one extended grapheme. Earlier Tonari wrapped between the two scalars until Ctrl-L. The revised editor moves both to the next row, and Left crosses them together. The PTY regression inserts X at that position, closes the quote and verifies the saved argument bytes. [PTY test](../tests/shell.py)

On a second 16-column PTY with a seven-column prompt and the command `save 'a`, Tonari, GNU Bash 5.3.20 and fish 4.8.0 submitted `a\u0600A` unchanged before any cursor edit. After Left and X, Tonari submitted `aX\u0600A` and both reference shells submitted `a\u0600XA` (Unicode escape notation). Tonari preserves its documented whole-grapheme editing. 日本語入力と同じく、別々の打鍵からできた書記素も一つとして折り返し、左移動でも分割しない。画面の色や改行位置が変わっても、未編集で実行すれば元の文字列が渡る。

<a id="supervised-lookup"></a>

## 2026-12-02 · Cached command location / キャッシュ済みコマンドの実行先

| Witness | Tonari | GNU Bash 5.3.20 |
|---|---|---|
| `PATH=.:bin`, remove local `q`, run `q`, then `command -v q; hash -t q` | The next PATH executable runs. Both queries print `./bin/q`. Raw `BASH_CMDS[q]` is `bin/q`. | Same |
| Restore `./q` after caching the relative winner | The next `q` runs LOCAL. The earlier cwd has priority. | Runs BIN until `hash -r` |
| Use `./here` as the earlier PATH entry, a symlink to cwd, followed by an absolute winner | Restoring `./q` runs LOCAL and reports `./q` while the alias still denotes cwd. | Same while the alias denotes cwd |
| Change cwd or retarget the symlink so it no longer denotes cwd | A local `q` outside the searched directories cannot replace the cached winner. A current EXECIGNORE exclusion is applied to the alias spelling. | Keeps checking `./q`. In the fixture it runs `other/q` after `cd other` even though `other/here` is absent, and runs the local file after the alias is excluded |

ローカル実行ファイルを優先する既存仕様を、カレントディレクトリを指す相対リンクでも検証した。リンクが別の場所を指すようになった場合や `EXECIGNORE` が変更された場合は、実行時の条件を反映する。[Regression witnesses](../tests/shell.py)

On 2026-12-07, the Linux amd64 batch check preserved immediate removal of stale automatic relative hashes. With `PATH=bin:$PWD/fallback; hash q; cd other`, where only the absolute fallback still contains `q`, Tonari removes the entry. `${BASH_CMDS[q]-unset}` expands to `unset` and the fallback runs. GNU Bash 5.2.37 retains `bin/q` and the invocation returns 127. An explicit `hash -p bin/q forced` keeps its spelling. An executable that reappears after the directory change must enter through the current PATH search. Both the surviving and alternating-directory relative-hash timings still exceed the Bash target. [Native measurements and witnesses](benchmarks.md#amd64-overnight-fixes)

2026-12-07 に Linux amd64 で再検証した。相対 PATH の自動登録が移動先で無効なら `cd` 直後に消し、次の PATH 候補を実行する。GNU Bash 5.2.37 は古い登録を残す。明示した登録は保持する。相対登録が多数残るケースは高速化後も Bash 比の目標未達である。[実測・回帰入力](benchmarks.md#amd64-overnight-fixes)

<a id="builtin-lookup-audit"></a>

## 2026-12-02 · Command lookup and inherited settings / コマンドの照会と初期値

| Input or operation | Verified result |
|---|---|
| `PATH=.:bin; hash q`, move `./q` while `bin/q` exists | `command -v q` prints `bin/q` and running `q` calls it. The same holds for `PATH=./here:bin` with `here` a link to the current directory. |
| `PATH=bin; command -v q; command -V q` | Normal mode prints `bin/q`, then `q is $PWD/bin/q` with the actual working directory. An explicit `./q` retains its spelling in normal mode. In POSIX mode, `command -v ./q` reports an absolute pathname, and `command -V` includes the same pathname. POSIX mode also requires an executable file for a successful query. |
| Unset PATH vs `PATH=''` | With PATH unset a single query for an executable in the current directory prints its absolute path, and `type -ap` has no entries. An empty PATH component searches `.`. |
| `hash -p /bin/echo q; type -t q; a=$(type -P q); command -v q; hash` | The main shell reports two hits. Capturing a query leaves the parent count unchanged. Direct path operands of `hash -p` are skipped. |
| `compgen -b b` and `enable -n bind; compgen -A enabled b` | The first returns `bg bind break builtin` on separate lines. The second returns `bg break builtin`. Selecting `bind` after Tab supplies that word on Enter. |
| Mixed `help -dms`; `help -s '@(echo\|printf)'` | Description has precedence over manual, then synopsis. Extended patterns require `shopt -s extglob`. Tonari supplies its own help prose. |
| `LC_NUMERIC=de_DE.UTF-8 times; LC_ALL=C times` | The time fields use comma, then period, matching GNU Bash 5.3.20 when the host locale is installed. This resolves the earlier standalone `times` finding. |
| Inherited empty IFS and exported option lists under `-p` | Internal and child IFS both contain space, tab and newline. The option values exported to a child agree with the shell's current options. |
| Restricted invocation name `rbash` or `-rbash` | Tonari exits with status 2 before reading shell code. GNU Bash provides restricted mode. |

On an empty table, `hash -p /bin/echo` without a name prints the empty-table message and succeeds in GNU Bash 5.2.37. GNU Bash 5.3.20 and Tonari return usage status 2. Both preserve the table on a missing argument to `hash -dr`.

When a new executable appears in a higher-priority `.` ahead of a previously hashed relative PATH entry, Tonari selects the new executable. GNU Bash 5.3.20 can retain the older relative entry. An explicit conflicting hash also does not override the standard PATH requested by Tonari's `command -pv`. These decisions keep lookup consistent with the intended search order and the command actually run. [Shell regression tests](../tests/shell.py)

Bash 5.3.20 と同じ入力で、標準出力・終了状態・実行されたファイル・親のハッシュ表を照合した。補完では選択、キャンセル、有効・無効の切り替え、Enter で渡る引数を確認した。`rbash` は未対応のため起動時に終了する。実効 UID 0 で継承した PS4 は既定の `+ ` に戻り、その後スクリプトが明示的に変更できる。

<a id="gemini-020"></a>

## 2026-12-02 · Formatting, editing and script restart / 時差表示・行編集・再起動

With `TZ=UTC`, `printf '[%(%010z)T]' 0` prints `[+000000000]` in Tonari. The ten columns include the sign. Plain and underscore width ten pad `+0000` on the left with five spaces. Homebrew Bash 5.3.20 on macOS 27.2.1 printed `[10z]` for the zero-padded form. The GNU/Linux Bash reference used by the existing `%08z` test pads both the sign and the digits, giving sixteen columns. Tonari consistently formats the entire field to the requested minimum width. [Time checks](../tests/shell.py) · [Linux reference check](../tests/review_r3_editor.py)

時差の幅には符号を含める。UTC の `%010z` の期待値は10桁。幅指定のない `%_z` は従来どおり、UTC で `+   0`、JST で `+ 900` になる。システムの strftime の拡張書式には Darwin と GNU/Linux で差があるため、正負の時差、空白とゼロの両方を検査する。

After unlink on Darwin, a shebangless child observes its own exported character locale and time zone. The same child under `exec -c` starts with the caller's exported marker and zone absent. The regression compares all six invocation forms against Bash 5.3.20. A shell already executing on an abandoned interpreter stack still requires an executable image for another restart. [Process comparisons](../tests/review_whole_process.py)

`fc` の編集ファイルは `umask 777` でも所有者だけが読み書きできる。GNU Bash 5.3.20 と旧 Tonari はこの条件でエディタからの書き込みに失敗した。非対話の `read -sn1` 中にジョブを停止した場合、Tonari は停止中に元の端末設定を返し、再開後に入力を続ける。Bash の同条件では停止中も非カノニカル設定が残った。端末を共有する親の入力に影響するため、この差を維持する。 [State and PTY checks](../tests/review_r3_state.py)

The stop/resume checks also deliver a signal while a completion callback is running. They cover a nested timed read, a callback that changes a trap, and a queued stop alongside another trapped signal. A one-cell edit window uses `?` for a wide grapheme or a two-cell control glyph. Enter still submits the underlying text. [Terminal regressions](../tests/review_r3_state.py) · [Viewport tests](../src/editor/viewport.rs)

`compgen -e` and Tab with `complete -A export` include assigned exported arrays and omit the environment encoding of exported functions. `bind -x` preserves backslashes in a colon-delimited command and accepts a quoted `bind -X` dump on replay. The PTY tests submit the completed name and invoke the restored binding. The comparison uses GNU Bash 5.3.20. Fish 4.8.0 supplies a key-to-visible-character timing control. [Shell tests](../tests/shell.py) · [Measurements](benchmarks.md#gemini-020)

## Interactive Tonari rc / 対話時の専用 rc

With `order=bash` in `~/.bashrc` and `order+=:tonari` in `~/.config/tonari/rc`, an interactive `-ic 'echo "$order"'` prints `bash:tonari` in Tonari and `bash` in GNU Bash 5.3.20. The extra startup file lets users scope settings such as their Bash lookup path to a Tonari session. A child script inherits the exported path and runs without another automatic rc load. [Startup regression](../tests/shell.py)

同じ設定で GNU Bash の出力は `bash`、Tonari は `bash:tonari`。Tonari の端末内に限って `PATH` などを変え、その設定を子に引き継ぐための拡張である。

<a id="mapfile-callback-types"></a>

## Mapfile callbacks and the directory stack / mapfile のコールバックとディレクトリスタック

With `declare -n r=a`, a `mapfile -t -c1 -C callback r` callback can run `declare -gn r=b`. The first record goes to `b[0]` and the cleared `a` stays empty. If the callback instead runs `unset a; declare -gA a=([key]=keep)` during `mapfile -t -c1 -C callback a <<< row`, Tonari returns 1, reports an indexed-array type error and preserves `a[key]=keep`. GNU Bash 5.3.20 returns 0 and replaces the keyed array with an indexed array containing `row`. Tonari applies the same destination type check on entry and after a callback to protect the newly declared data.

`cd /; pushd -n saved >/dev/null; mapfile -t -O1 DIRSTACK <<< row` updates the directory displayed by `dirs +1` to `row`. An immediate `set` in GNU Bash 5.3.20 still lists `saved` at index 1. Tonari lists the current stack entry `row`. In both shells index zero denotes the current directory and writes beyond existing stack entries have no effect. [Regression witnesses](../tests/review_r3_state.py)

名前参照はコールバックの後に再解決する。コールバックが代入先を連想配列として作り直した場合は、元のキーを保持してステータス 1 を返す。GNU Bash 5.3.20 はこの場合に添字配列へ変換する。`DIRSTACK` 書き込み直後の `set` は Tonari では `dirs` と同じ値を表示する。

An input array can itself control a shell setting. In a directory containing `apple` and `banana`, run `unset GLOBIGNORE; mapfile -t GLOBIGNORE <<< apple; echo *`. Tonari prints `banana`. GNU Bash 5.3.20 stores `apple` at index zero but prints `apple banana`. Clearing the array with `mapfile -t GLOBIGNORE </dev/null` makes Tonari drop its previous filter. The same binding rules apply to bounded input, `read -a` and the presence of the `POSIXLY_CORRECT` and `IGNOREEOF` arrays. Reading an array into `BASH_COMPAT` clears its scalar compatibility level. [State regressions](../tests/review_r3_state.py)

入力で `GLOBIGNORE` の添字0を書き換えた直後から、新しいパターンをファイル名展開に使う。一括・件数指定・`read -a` のいずれでも、空の配列になれば以前のフィルターを解除する。`-O` を明示して空入力を渡すと既存要素は残る。

## Nested evaluation and active shell settings / 入れ子実行と特殊変数

The operating system's stack limit governs the native stack. Tonari can allocate additional evaluator stacks on the same thread, in guarded 2 MiB segments up to 128 MiB of extra writable address space per active call chain. Physical memory is committed as pages are touched. The shell reports an evaluation error if it reaches this budget or cannot allocate a segment. Actual supported depth depends on the work in each frame. An explicit positive `FUNCNEST` still limits function nesting. Grammar, arithmetic and native regex work retain their own guards.

OS のスタック上限は元のスタックに適用される。深いシェル実行には、同じスレッド上で必要な分だけ保護ページ付きの領域を追加する。追加領域は最大 128 MiB で、確保できない場合は評価エラーを返す。`FUNCNEST` に指定した上限は引き続き有効。関数、eval、source の混在と、各呼び出しから戻った後の結果は回帰試験で検証する。[Nesting checks](../tests/review_nesting.py)

When `GLOBIGNORE` is a nameref, the next glob uses its current target text. An unchanged value preserves an explicit `dotglob` selection. With `pat=src; declare -n GLOBIGNORE=pat; pat=lib`, GNU Bash 5.3.20 continues filtering `src`. Tonari filters `lib`. Adding only the readonly or export attribute preserves the user's option selection. 名前参照の参照先を直接書き換えてもファイル展開に反映する。属性だけを変更したときは手動で選んだ `dotglob` を維持する。

When the last `GLOBIGNORE` element is removed through a nameref, Tonari stops filtering the matching filenames and restores the normal dotfile rule. GNU Bash 5.3.20 can report that the element is absent while still hiding the previously ignored file. 同じ変数を名前参照から更新しても、実際のファイル名展開には現在の有効値を反映する。[State tests](../tests/review_r3_state.py)

If redefining a readonly function triggers an ERR trap, Tonari reports the failing definition in `BASH_COMMAND` and its physical source line in `LINENO`. GNU Bash 5.3.20 can report the command from the preceding pipeline. ERR トラップで障害を起こした定義とその行を確認できるようにする。[Definition regression](../tests/shell.py)

## Source lines, temporary bindings and character matching / 行番号・一時代入・文字照合

Tonari reports the physical line of a command inside a dollar substitution. For a command string whose first line is `echo "$(`, second line is `echo $LINENO`, and third line is `)"`, Tonari prints 2. GNU Bash 5.3.20 prints 1. A temporary scalar assignment stays local to the command, including arithmetic writes through that temporary binding. After `x=0; x=5 k=$((x++)) env >/dev/null`, Tonari reads 0 from the outer `x` and GNU Bash 5.3.20 reads 6.

With an exported scalar `a=outer`, the command `a=4 v=$((a[2]=7)) w=${a[2]} f` gives the function `a[0]=4`, `a[2]=7` and `w=7`. An external command sees no `a` environment entry. Afterwards the parent still has the exported scalar `outer`. GNU Bash 5.3.20 writes index 2 into the parent, passes the scalar `a=4` to the command and leaves `w` empty. Using `declare -n r=a` and writing `r[2]=7` gives the command-local array in both shells. Ordinary arguments expand before these prefix operands. The current-shell substitution `${ command; }` accesses the caller, including writes that should survive the command.

一時代入の右辺で添字に書くと、そのコマンドだけで使う配列になる。後続の右辺と関数には要素 0 と新しい要素が見え、外部コマンドの環境では同名の親変数も隠れる。GNU Bash 5.3.20 は直接の添字代入で親を配列に変更するが、名前参照経由では一時配列を使う。Tonari はどちらの書き方でも親の値と属性を保つ。現在のシェルで実行する置換による明示的な書き込みは親に残る。[Regression cases](../tests/shell.py)

With positional arguments `a b` and outer `IFS=:`, the RHS in `IFS=, x="$*" /usr/bin/env` joins with a colon. With a shell function as the command, it joins with a comma. A direct `$IFS` read sees the staged comma in both cases. GNU Bash 5.3.20 can change separator state inside a single operand. For a function that prints `x`, `IFS=, x="$*${ :; }$*" f` gives `a,ba:b` in GNU and `a,ba,b` in Tonari. If a current-shell substitution explicitly sets the caller's IFS to `@`, later joins for a bare external command use `@`. Tonari still reads the command-local comma from `$IFS`. In GNU, a direct read immediately following the substitution can see `@` until the next operand, depending on whether the command is in a pipeline.

外側の `IFS=:` に対する `IFS=, x="$*"` は、外部コマンドの右辺ではコロン、関数ではカンマで引数を連結する。直接読む `$IFS` には一時値が見える。何も変更しない現在シェル置換を挟むと GNU 5.3.20 は関数呼び出しでも途中から外側の区切りに戻るが、Tonari は同じ区切りを保つ。置換が外側の IFS を明示的に書き換えた場合も、一時変数の値と、連結用の外側の区切りは別々に観察できる。[Prefix tests](../tests/shell.py)

Inside the command substitution in `IFS=:; IFS=, x=$(read -r a b <<< a,b:c; echo "$a|$b") /usr/bin/printenv x`, the here-string makes `read` split on the bound comma. Both Tonari and GNU Bash 5.3.20 print `a|b:c`. With identical input on inherited stdin or in a quoted here-document, both split on the enclosing colon and print `a,b|c`. If `:` precedes the here-string read inside the substitution, GNU uses the colon for that read and Tonari still uses the bound comma.

コマンド置換内の最初の `read` では、ヒアストリングを使うと一時変数のカンマ、継承した標準入力や引用したヒアドキュメントでは外側のコロンで分割する。ヒアストリングの `read` の直前で `:` を実行すると、GNU Bash 5.3.20 はコロンに戻る。Tonari はこの場合もカンマを使う。

In a command substitution, an initial read of a prefixed `_` or `PIPESTATUS` sees its staged value. A parameter-name expansion such as `${!TNR_T@}` includes a newly staged name inside a called function. A direct expansion in the substitution can read the value by name and lists it after an explicit assignment. With `TNR_TEMP=41 x=$(echo "$TNR_TEMP"; echo "$TNR_TEMP") /usr/bin/printenv x` in a clean environment, Tonari prints 41 on both lines. GNU Bash 5.3.20 prints 41 followed by an empty line. Tonari retains the command-local value throughout the substitution. Ordinary commands still update the last argument and pipeline status.

One name-enumeration gap predates the variable-storage change. Run `QA_global=outer; f(){ local QA_global; printf '<%s>\n' "${!QA_@}"; compgen -v QA_; }; f` in a clean shell. GNU Bash 5.3.20 prints `<QA_global>` and `QA_global`. Tonari at `3b0547b` and `9f6aa2f` prints `<>` and the final lookup exits 1. Both shells restore the outer value on return. この差は未代入ローカルが外側の変数を隠す間の名前列挙で再現する。[Scope witness](benchmarks.md#variable-name-memory)


コマンド置換の先頭で `_` と `PIPESTATUS` を読むと一時値が見える。新しい一時変数の名前は、呼び出した関数や明示的な代入後の名前一覧に現れる。GNU Bash 5.3.20 は置換内の最初の単純コマンドを実行した後に一時変数を失うことがある。Tonari は同じ置換の後続コマンドでも一時値を保持する。[Regression tests](../tests/shell.py)

A substituted command initially searches a temporary PATH even when the caller has a hash entry for the same name. Explicit `hash -t` can inspect the old entry. After the first simple command with a direct temporary PATH finishes, the substitution clears those entries and can use subsequent `hash -p` registrations. For example, `PATH=/bin x=$(:; hash -p /usr/bin/true demo; demo; echo $?) /usr/bin/printenv x` prints 0. A shell function called first holds the temporary PATH until it returns.

一時 PATH を伴うコマンド置換では、先頭コマンドの検索先と既存ハッシュの照会を区別する。直接指定した PATH は最初の単純コマンドが終了すると古いハッシュを消去し、その後の `hash -p` で登録した名前を実行できる。先頭が関数なら、関数が戻るまで一時 PATH が有効になる。[Lookup tests](../tests/shell.py)

When an operand makes the caller's variable readonly, a later `export` can add the export attribute to that binding. Its value and array elements survive. For `a=temp w=${| readonly a=locked; } declare -x a`, GNU Bash 5.3.20 diagnoses the readonly assignment and prints `temp` on a subsequent read. Tonari retains `locked` with the readonly and export attributes. This preserves the protection installed by the caller.

右辺の実行中に読み取り専用になった変数へ `declare -x` すると、Tonari は元の値と配列要素を保ったままエクスポート属性を付ける。GNU Bash 5.3.20 は診断を出した後で一時値を残すことがある。

Attribute promotion preserves the caller's other array elements. Tonari evaluates an integer conversion once, so `n=2; declare -ai a=(3 5); a='a[1]+=n++' declare -x a; echo "$a:${a[1]}:$n"` prints `7:7:3`. GNU Bash 5.3.20 evaluates again during promotion and prints `5:5:4`. The once-only evaluation preserves sibling writes and increments the counter once. When case attributes overlap, Tonari stores the effective conversion, with capitalize, uppercase and lowercase in descending precedence. GNU can display multiple flags. An existing function-local variable made readonly during expansion retains its protected value under `declare -x` in Tonari. A fresh local can still shadow the readonly variable in an enclosing scope.

整数配列の属性を引き継ぐ場合、Tonari は変換式を一度評価し、他の要素への書き込みも保存する。上の例でカウンターは 3 になる。GNU Bash 5.3.20 は再評価して 4 にする。大文字・小文字の属性が重複した場合、Tonari は有効な変換を一つ記録する。既存の関数ローカル変数が展開中に読み取り専用になった場合も、値と保護を維持したままエクスポート属性を付ける。[Promotion tests](../tests/shell.py)

A quoted declaration operand can defer its subscript arithmetic until the builtin runs. After `a=1; a=5 declare 'b[a++]=x'`, Tonari and GNU Bash 5.3.20 set `b[5]=x`. Tonari restores the caller's `a=1`; GNU leaves `a=6`. The same command-local arithmetic rule applies to temporary assignments introduced by `set -k`.

引用した宣言引数の添字は組み込みの実行時に評価される。上の例では両シェルとも添字5に書き、Tonari は一時変数を復元する。GNU は算術更新を呼び出し元に残す。

Within a C-locale regex, a native matcher can return the byte range of part of a UTF-8 scalar. Tonari represents captures as valid UTF-8 shell strings. Named-locale equivalence classes use the platform's matching tables. On Darwin with en_US.UTF-8, the class of a matches a, A, à and á. Linux release builds use musl, whose locale tables can differ from a glibc-linked Bash on the same system. Both implementations accept just a among those four characters under the C locale.

コマンド置換内の行番号には元の物理行を使います。一時代入の算術更新はそのコマンド内で有効です。正規表現のキャプチャも有効な UTF-8 文字列として扱い、等価クラスの照合は配布先のライブラリに従います。[Language audit and comparisons](review-r3-language.md)

## Array slices, temporary random seeds and lookup / 配列スライス・乱数・検索

An associative slice of length zero produces zero arguments. The relative enumeration order of unrelated keys may differ from GNU Bash after a hash table grows and for the live alias and command tables. Keys and values use the same traversal. A temporary assignment to RANDOM does not consume an extra draw from the surrounding seeded sequence. A failed write through a circular reference leaves the bindings intact; an indexed or compound write returns failure and allows the following command to observe the error.

連想配列の長さゼロの部分列からは引数を生成しない。配列順の一致は保証せず、キーと値の対応を維持する。RANDOM の一時代入で外側の乱数列を余計に進めない。循環する名前参照への配列書き込みでは変数を変更せず、後続のコマンドで失敗を確認できる。[Review cases / 検証結果](review-r3-state.md)

With RANDOM seeded at 37, a scalar trim, replacement, case conversion or slice observes the same initial value as a direct expansion. GNU Bash 5.3.20 returns the initial value but also consumes another draw before the next read. Tonari consumes one draw per expansion. Removing an option argument through a nameref to an array element also removes its index. GNU can leave the index visible after clearing the value.

乱数を使う展開は対象を一度読み取る。添字への名前参照を通じて getopts が OPTARG を解除した場合は、その要素と添字をともに取り除く。いずれも次の操作で観察できる差を回帰試験で確認する。[State checks](../tests/review_r3_state.py)

## Export through an array-element nameref / 配列要素を指す名前参照の export

With `a=(A B); i=0; declare -n r='a[i++]'; export r+=x`, Tonari and GNU Bash 5.3.20 store `Ax` in element zero, leave `B` in element one, increment `i` once and return 0. Tonari applies the export attribute to the containing array and writes no diagnostic. Bash prints “not a valid identifier” for the resolved element and leaves the array’s attributes unchanged. For a readonly array, both return 1 and preserve its values. Tonari rejects the write before incrementing the index. Bash increments it before reporting the readonly error. Stored subscripts use Tonari’s data-expression rules, including for associative keys. A command substitution in a stored subscript returns an error without running the command. The length `${#r}` follows the same rule: with `a=(abcd); declare -n r='a[${k:=0}]'`, `${#r}` reports `invalid indirect array subscript`, exits 1 and leaves `k` unset, and `'a[$(cmd)]'` does not run `cmd`. GNU Bash 5.3.20 prints `4` and assigns `k=0` or runs the command. In arithmetic, `outer=(9); declare -a inner; declare -n r='outer[${inner[-10]}]'; v=$((r+1))` stops with an error because the parameter expansion inside the stored subscript failed; Bash reports `inner: bad array subscript` and assigns `v=10`. The unbraced spelling `r='outer[inner[-10]]'` is an arithmetic operand: both shells diagnose `inner: bad array subscript`, read it as 0 and assign `v=10`. A range failure of the outer element, as in `r='outer[-5]'`, reads as unset in both shells. The direct length of an empty associative key depends on the map: `declare -A a; k=; echo "${#a[$k]}"` prints `0`, while `declare -A a=(); k=; echo "${#a[$k]}"` reports `[$k]: bad array subscript` and stops the command line with status 1 in both shells. A nameref to `a[$k]` behaves the same way. [Regression tests](../tests/shell.py)

格納された添字は長さ `${#r}` と算術でも同じ規則で評価し、`${k:=0}` やコマンド置換を実行せずにエラーにする。算術では添字内部のパラメータ展開（`${inner[-10]}`）が失敗すると式全体を止める。波括弧のない `inner[-10]` は算術の被演算子なので、両シェルとも診断を出して 0 として扱う。外側要素の範囲外は未設定として扱う。空キーの長さは、宣言だけの連想配列では `0`、`declare -A a=()` で初期化済みなら `[$k]: bad array subscript` で終了値 1（両シェル同じ、名前参照経由も同じ）。添字に `i++` を含む名前参照への `export r+=x` は、先に要素を一度だけ選び、その値に追記する。正常時、Tonari は配列本体にエクスポート属性を付けて終了値 0 を返す。GNU Bash 5.3.20 は要素名に対する診断を出し、配列の属性を変えずに 0 を返す。読み取り専用の配列への書き込みでは、Tonari は添字の副作用を起こす前に終了値 1 を返す。

In a parameter assignment such as `${r:=1}`, an invalid lookup *inside* a stored subscript skips the expansion. With `r='outer[inner[$k]]'`, an empty associative key produces a diagnostic, leaves `outer` untouched and allows the next command to run. GNU Bash 5.3.20 reports the invalid key and also writes `outer[0]=1`. Tonari requires a successfully evaluated index before creating an element. 添字の内部にある参照が失敗したときは外側の配列を更新せず、次のコマンドを実行する。[Regression test](../tests/shell.py)

## Local namerefs that name themselves / 自分を指すローカル名前参照

In GNU Bash 5.3.20, a function declaring `local -n r=r` succeeds with a warning. If its caller has a local `r` and a global `r` also exists, assigning through the reference changes the global while the caller still sees its local value. Tonari rejects the self-reference with status 1. A caller can detect the failed declaration before an assignment writes outside the enclosing scope. The regression uses global and local sentinels to check both outcomes in each shell. [Regression test](../tests/shell.py)

GNU Bash 5.3.20 では、同名の外側ローカル変数があっても、自己参照するローカル名前参照への代入はグローバル変数を変更する。Tonari は宣言時に終了値 1 を返し、呼び出し元がこの誤代入を防げるようにしている。

## Independent review follow-up

* `PWD` on startup must name the current directory. Tonari retains a valid absolute logical symlink spelling and supplies the corrected value to children when the inherited spelling is stale. A failed directory-stack rotation preserves the stack. In a removed cwd, `cd -P .` returns 0 and `cd -Pe .` returns 1. When no absolute name exists, Tonari leaves PWD unset until a successful change supplies one. GNU Bash 5.3.20 can retain a vanished path with an appended `/.`.
* In `declare -A a=([k]=old); a=([k]=one [k]+=two)`, Tonari appends to the immediately preceding assignment and stores `onetwo`. GNU Bash 5.3.20 appends to the replaced table and stores `oldtwo`. In a flat list such as `a=(key [literal]=text)`, both shells store the complete value `[literal]=text`. For direct flat-pair values, Tonari expands process substitutions and a tilde after an unquoted colon, as in Debian Bash 5.2.37 and GNU Bash 5.3.20. Ubuntu 24.04 Bash 5.2.21 retains the literal spelling in the checked examples. Quoting and declaration operands have separate witnesses. [Array tests](../tests/review_language.py)
* With case and separator folding enabled, Tonari preserves a typed hyphen if both hyphen and underscore spellings match. For `: case-` with files `case-word` and `case_file`, GNU Bash 5.3.20 shortens the draft to `: case`. Tonari also expands an unambiguous abbreviated parent directory. When completing a variable name immediately before its closing brace, Tonari preserves that brace. In a quoted word with `PROBEAA=correct`, Bash can insert a second brace and turn the result into `correct}`. [Terminal tests](../tests/review_interactive.py)

失敗したディレクトリ移動では元のスタックを保つ。削除済みの作業ディレクトリには実在しない絶対パスを割り当てない。連想配列の同一キーへの追記は記述順に評価する。補完は入力済みの区切りや閉じ括弧を保ち、ディレクトリの省略入力にも対応する。[ディレクトリ試験](../tests/shell.py)

## Startup, expansion and persistent history / 起動・展開・履歴の保存

Tonari supports both Debian's Bash 5.2 and Bash 5.3 startup files. With an unset HOME, the account database supplies the user's home. An explicitly empty HOME disables implicit per-user paths. An explicit rcfile still works. For filename completion, `~//name` stays under the home directory. With an empty HOME, `~/usr` expands to `/usr`. A noninteractive top-level command from SSH can read bashrc. Privileged startup suppresses environment-supplied functions and options. When real and effective IDs differ Tonari drops elevated IDs, or refuses startup if asked to retain them with `-p`. A normal login, sudo or su session with matching IDs can use `-p`. The shell retains the `mailwarn` and `noexpand_translation` option settings for rcfiles. Mail-spool polling and gettext catalogs are outside its supported integrations.

GNU Bash 5.3 diagnoses an empty directory name, reports an overflowing numeric printf conversion as a failure, and supports waiting for a saved process-substitution PID with `wait -n`. Some 5.2 versions give different results. Setting BASH_COMPAT does not revert every change between Bash releases. The public-entry tests check the relevant version's observable result. [Builtin tests](../tests/review_builtins.py) · [Job and scope tests](../tests/review_runtime.py)

One-argument groups in the `test` builtin evaluate the string inside the group. An empty string gives false. In a matrix of 3,472 short expressions, the remaining 31 differences with Bash 5.3.20 all involved its use of an argument from outside the current group. Tonari keeps the local group's value. [Conditional regression cases](../tests/review_builtins.py)

Tonari checks native stack space when evaluating nested commands, functions, sourced files and expansions. The available depth depends on the platform, current soft stack limit and the commands in each frame. Bash and Tonari use different amounts of stack for the same function. On macOS raising the soft limit inside an existing shell can use only the stack allocated at startup. An explicit `FUNCNEST` failure unwinds the active input unit, including nested eval, source, traps and mapfile callbacks. A file or stdin script can execute its next complete command. With `-c` the remainder of the string is discarded. [Native measurements](benchmarks.md#evaluation-stack-interrupt) · [Input tests](../tests/shell.py)

A bare job specification resumes the selected job in the foreground. Following the literal specification with an ampersand resumes it in the background. Process-control witnesses check the job and the status returned by its actual process. [Job-control tests](../tests/review_runtime.py)

Shell strings and argv are UTF-8. A Unicode `read -d` or `mapfile -d` delimiter consumes an entire scalar, including on a shared descriptor. Byte-oriented stdout remains available. A floating printf conversion uses binary64. Time formatting accepts up to 64 KiB of cumulative field padding in one format. Arithmetic evaluation distinguishes literal expression syntax from expanded data; subscripts and other mutations within a pipeline stage stay with that stage. Here-documents keep their source text when printed as part of a function. When an array initializer contains a syntax error, Tonari skips the rest of that initializer through its closing parenthesis, preserving the old array and resuming at the following command. GNU Bash sometimes resumes at the very next physical line inside the invalid array. [Language tests](../tests/review_language.py)

HOME 未設定時はアカウントのホームを参照し、空文字の場合は暗黙の個人設定ファイルを読みません。実 UID/GID と実効値が違う起動では権限を落とし、特権を保持する指定なら起動を拒否します。`wait -n` や数値の範囲外エラーなど、Bash 5.2 と 5.3 で違う結果は版ごとに照合しています。UTF-8 区切りの読み取り、関数定義内のヒアドキュメント、履歴保存前の EXIT トラップ、入力途中のシグナルを回帰試験に加えました。[対話・履歴試験](../tests/review_interactive.py)

Listings such as `command -v`, `jobs`, `help`, `kill -l`, `caller`, `dirs`, `pushd`, `popd`, `local`, `declare -F`, `compgen` and `complete -p` report failed output with a nonzero status. A readonly destination for `printf %n` and a directory supplied as `mapfile` input likewise return status 1. Ordinary diagnostics use a Tonari prefix; source-location formatting is available in the paths that support `gnu_errfmt`. Privileged mode clears CDPATH and GLOBIGNORE even when process IDs match. The CLI processes recognized long options before the first short-option cluster, as required by the Bash invocation grammar. Restricted-shell and gettext dump modes are outside its supported invocation forms. [Builtin checks](../tests/shell.py)

`read -t` accepts nonnegative decimal seconds through the signed 64-bit seconds range, with microsecond precision. Tonari rejects exponential notation and integer overflow. GNU Bash 5.3 can wrap a very large decimal argument into a smaller timeout. If local calendar conversion fails, `printf '%(%Y)T'` retries the Unix epoch in the requested timezone. Time formats exceeding the cumulative 64 KiB padding limit return an error.

一覧出力・読み取り・変数代入に失敗した組み込みは終了値で知らせる。`read -t` は巨大な整数を短い期限に折り返さず、範囲外として扱う。カレンダーに変換できない秒数は GNU Bash と同様にエポックで再計算する。

## Required glob suffixes and global array elements / glob の末尾とグローバル配列

<a id="numeric-filename-values"></a>

With `GLOBSORT=numeric`, Tonari orders `90000000000000000000` before `100000000000000000000`. With `-numeric`, the larger number comes first. GNU Bash 5.3.20 converts both names with `strtoimax` and treats them as equal on overflow. On the macOS comparison filesystem it returned the same relative order in both directions. Tonari compares all significant digits and uses filename collation for equal values such as `008` and `8`, as the Bash manual specifies. [GNU Bash variable reference](https://www.gnu.org/software/bash/manual/html_node/Bash-Variables.html#index-GLOBSORT) · [Forward and reverse sort checks](../tools/ci/whole-language.py)

`GLOBSORT=numeric` では、整数型に収まらない数字だけのファイル名も全桁の数値で並べる。数値が等しい場合はファイル名順で決まり、`-numeric` ではその順序も反転する。GNU Bash 5.3.20 は変換時に上限を超えた値を同じ値として扱う。

On GNU Bash 5.3.20, `s=aaa; [[ $s == !(z)*!(z)*y ]]` succeeds. The final literal `y` is required, so Tonari returns 1. Reaching the end of the subject at a nullable group still requires matching the remaining pattern. The same rule applies when the suffix requires one character, or when the negative group itself excludes empty input. Conversely, for `p='*@(a|)'; [[ b == $p ]]` and `p='*+(a|)'; [[ b == $p ]]`, `*` can consume `b` and leave empty input for the nullable `@(a|)` or `+(a|)` group, so Tonari returns 0 whereas GNU Bash 5.3.20 returns 1. Regression tests exercise conditional matching, replacement and trimming.

Inside a function with a local associative array `m`, GNU Bash 5.2.21 and 5.3.20 write `declare -g 'm[k]=new'` into the local array in the comparison fixture. Tonari writes the global binding selected by `-g`. The test inspects both the local value before return and the global value afterward. [Shell comparisons](../tests/shell.py)

否定 extglob が空文字列に到達しても、後ろのリテラルや `?` には対応する文字が必要になる。逆に `p='*@(a|)'; [[ b == $p ]]` や `*+(a|)` は `*` が `b` を消費した後ろの空文字列に空選択肢が一致するため、Tonari は 0 を返す（GNU Bash 5.3.20 は 1 を返す既知の不具合）。また、ローカルの同名配列がある関数内でも `declare -g` による要素代入はグローバル配列を更新する。どちらも Bash との差を許容する。[実測](benchmarks.md#shell-scaling)

## Waiting with an array destination / wait の配列出力先

With `i=0`, `wait -n -p 'a[i++]'` leaves the index and any existing array elements unchanged when it returns 127 for lack of a child. When a child finishes, Tonari and GNU Bash 5.3.20 store its PID and increment `i` once. If `a` is readonly, Tonari reports the failed write, returns 1 and leaves `i` unchanged. GNU Bash reports the readonly error, increments `i` and returns the child's status. For an indexed destination in the active call-stack arrays or `GROUPS`, Tonari likewise reports the failed write after reaping the child and leaves the subscript untouched. Bash silently preserves these arrays and returns the child’s status. Tonari also treats command-substitution syntax in a stored PID subscript as data. [Wait tests](../tests/shell.py)

`i=0` で `wait -n -p 'a[i++]'` を実行すると、待機できる子プロセスがない場合は 127 を返し、添字と配列の内容を保つ。子プロセスが終了すると、Tonari と GNU Bash 5.3.20 は PID を格納し、`i` を一度増やす。配列が読み取り専用なら、Tonari は代入エラーを報告して 1 を返し、`i` を保つ。GNU Bash はエラーを報告したうえで `i` を増やし、子プロセスの終了ステータスを返す。呼び出しスタックの配列または有効な `GROUPS` の要素を指定した場合も、Tonari は子プロセスの終了を回収してから代入エラーを報告し、添字を評価しない。Bash はこれらの配列を変更せず、子プロセスの終了ステータスを返す。Tonari は PID の出力先の添字に含まれるコマンド置換の構文をデータとして扱う。

With associative subscript expansion enabled, `wait -n -p 'a[~/job]'` stores the PID under the home directory in Tonari and GNU Bash 5.2.37/5.3.20. Ubuntu's Bash 5.2.21 keeps the literal tilde. Quoting the tilde or enabling `assoc_expand_once` preserves it. The 5.2 reference test checks the installed shell's subscript behavior independently through `printf -v`. [GNU Bash patch 5.2-024](https://ftp.gnu.org/gnu/bash/bash-5.2-patches/bash52-024)

連想配列の添字を展開するとき、`wait -n -p 'a[~/job]'` の格納先は Tonari と Bash 5.2.37・5.3.20 ではホーム以下のパスになり、Ubuntu の Bash 5.2.21 ではチルダが文字として残る。チルダを引用するか `assoc_expand_once` を有効にするとそのまま格納する。[GNU Bash の修正 5.2-024](https://ftp.gnu.org/gnu/bash/bash-5.2-patches/bash52-024)

## Failed compound array assignment / 配列の一括代入中のエラー

With `a=(old); a+=([1]=first [-99]=invalid)`, the second subscript lies outside the array. An EXIT trap sees `old first` and the shell emits a diagnostic. Tonari and GNU Bash 5.3 exit with status 1. Ubuntu's Bash 5.2.21 exits successfully despite the error. Tonari keeps the failure visible to callers and preserves the preceding successful write. [Regression test](../tests/shell.py)

配列への追記で後続の添字が範囲外になった場合、それまでに成功した代入は EXIT トラップからも見える。Tonari と GNU Bash 5.3 は終了値 1 を返す。Ubuntu の Bash 5.2.21 は診断を出しても終了値 0 を返す。

## File offsets during read and process substitution status / read のファイル位置とプロセス置換の終了値

When `read -r` assigns to an associative-array key that reads the next record from the same descriptor, GNU Bash and Tonari both consume the records in order. The regression test verifies the value, the key and the third record left for the caller. For an indexed array, a command substitution supplied inside a destination **string** is outside Tonari's arithmetic subscript support. An indexed nameref follows the same rule when read. A reference to `a[k]` with k=1 yields the element and its string length, and `a[@]` yields the element count. A command substitution written into the stored index produces an arithmetic error. [Read comparison](../tests/shell.py)

With file matches available and standard output closed, `compgen -f` diagnoses the failed write and returns 1 in Tonari. GNU Bash 5.3.20 returns 0 on the same fixture. Tonari keeps the output error visible. The completion comparison also checks candidate order at 511, 512, 1,000, 1,023, 1,024 and 1,025 names. 標準出力を閉じた状態で補完候補を出力すると、Tonariは書き込み失敗を診断し、終了値1を返す。

In a separate process-substitution test, the child writes a line and exits with status 7. After saving `$!` and consuming the line, `wait` reports 7 in Tonari and GNU Bash 5.2/5.3. The Apple Bash 3.2.57 bundled with macOS reports 127 for that PID. [Native comparison](benchmarks.md#round-seven-paths)

連想配列を代入先にする `read -r` では、添字の計算が同じFDから次の行を読んでも、値・キー・呼び出し元に残る行がGNU Bashと一致する。数値添字の代入先を文字列として受け取った場合、その文字列に埋め込まれたコマンド置換は対応範囲外。プロセス置換では実際に子を作り、読み取り後にも `wait` で子の終了値を取得できる。

## Physical working directory and case-insensitive classes / 物理パスと大小文字を無視する文字クラス

From an empty directory, run `mkdir a; cd a; mv ../a ../b; mkdir ../a; pwd -P`. The process remains in `b`, so Tonari prints a path ending in `/b`. Apple Bash 3.2.57 and GNU Bash 5.3.20 on macOS print `/a`, the path of a different directory. If the old name remains absent, all three print `/b`. Tonari also reports failure if the current directory itself has been removed. [Regression test](../tests/shell.py)

カレントディレクトリを改名し、元の名前に別のディレクトリを作っても、`pwd -P` はプロセスが実際にいる場所を表示する。Apple Bash と GNU Bash が古い名前を表示する場合も、この物理パスの保証を優先する。 [計測結果](benchmarks.md#expansion-command-review)

With `LC_ALL=tr_TR.UTF-8`, `shopt -s nocasematch; p='+([i])'; [[ I == $p ]]` returns 1 in Tonari and 0 in GNU Bash 5.3.20 on macOS. Tonari preserves the Turkish distinction between dotted i and dotless ı. トルコ語では大文字の I が小文字の ı に対応するため、このパターンは ASCII の I に一致しない。 [Unicode case mappings](https://www.unicode.org/Public/UCD/latest/ucd/SpecialCasing.txt)

## Background signal dispositions and buffered listings / バックグラウンド実行と一覧出力

With job control disabled and default INT/QUIT dispositions at shell entry, `(trap -p INT QUIT; trap '' USR2; trap -p INT QUIT USR2) & wait` prints only `trap -- '' SIGUSR2`. The shell sets INT/QUIT to ignored for the background job. GNU Bash 5.3.20 and Tonari distinguish those internal settings from explicit traps and dispositions inherited when the shell started. The test also supplies each combination of inherited INT/QUIT ignores and resets the traps, in both ordinary and POSIX mode.

If stdout is closed on the redirection of a `select` loop at EOF, Tonari reports failure to write its final newline and returns 1. GNU Bash 5.3.20 also returns 1 but omits the write diagnostic. Tonari reports failed output for shell builtins. `select` の EOF 改行も組み込みの出力として扱い、閉じた標準出力への書き込み失敗を診断する。[Regression test](../tests/shell.py)

With stdout closed, writing a nonempty `complete -p` or `declare -f` listing returns 1 and reports a write error in Tonari. GNU Bash 5.3.20 can return 0 in these two cases. An empty completion listing succeeds. Named listings still preserve the order of successful output and diagnostics under `2>&1`. [Regression tests](../tests/shell.py)

ジョブ制御が無効なとき、バックグラウンド用にシェル自身が無視した INT/QUIT は、ユーザーが設定したトラップとして表示しない。親から継承した無視と明示的な空トラップは表示する。閉じた標準出力に空でない一覧を書いた場合は書き込みエラーを返す。空の一覧は成功する。 [実機での速度比較](benchmarks.md#compound-listings-release)

<a id="builtin-output-and-acl"></a>

## Builtin output and executable lookup / 組み込みの書き込みとPATH探索

The closed-output regression also checks nonempty output from `umask -p`, `hash`, `dirs`, `times`, `export -p`, `type -t` and `shopt -p`. Tonari returns 1 and emits a diagnostic for the failed write. 標準出力を閉じたテストでは、各組み込みの出力する経路と、空出力で成功する経路を別々に確認する。[Regression cases](../tests/shell.py)

GNU Bash 5.3.20 and Tonari report an output error and return 1 for `printf '%s' hi >&-`, `pwd >&-`, and printing a defined alias or variable with stdout closed. Empty output and assignments such as `printf -v v '%s' hi >&-` succeed. On macOS, both shells skip an earlier mode-0600 regular file with an execute ACL when a later executable has the same name. Both `type -P` and actual execution select that later path. The regression also checks paths longer than the inline candidate buffer. In a separate function-source witness, Bash 5.3.20 and Tonari record the active script name for each definition when a script passed via `-c` changes `BASH_ARGV0`. Ubuntu 24.04 Bash 5.2 labels both definitions `environment`. [Executable witnesses](../tests/shell.py)

標準出力を閉じてある場合も、出力のない代入や空の一覧は成功する。実際の表示に失敗した場合は診断と終了ステータスを返す。macOSのPATH探索は、ACLだけで実行が許可されて見える通常ファイルについても、OSが実行に必要とするモードビットを確認する。

With stdout and stderr merged, `type printf __absent pwd` and `command -V printf __absent pwd` put the missing-name diagnostic between the two successful descriptions. `shopt -p`, `declare -p`, `hash -t` and `complete -p` preserve operand order as well. `declare -f f __absent f` prints the existing definition twice, silently skips the missing one and returns 1. The mixed-stream tests compare the position of the diagnostic independently of the shell's diagnostic prefix. [Executable witnesses](../tests/shell.py)

標準出力と標準エラーをまとめても、正常な項目と診断が引数の順に並ぶ。`declare -f` の存在しない関数は診断を出さず、終了値に反映する。

## Input and mode witnesses / 入力とモードの差分

* With IFS set to carriage return, a single named `read -r x` trims the leading and trailing separator and preserves the doubled interior separator. Bash 5.3.20 keeps the leading carriage return in this case. Tonari consistently applies IFS whitespace trimming to carriage return, vertical tab and form feed. With `IFS=' '` and input consisting of `a`, a space, a backslash and a space, Tonari preserves both the separator between the two fields and the quoted space in the last field. Bash 5.3.20 returns just `a`. [Bash word splitting](https://www.gnu.org/software/bash/manual/bash.html#Word-Splitting)
* Starting at `umask 022`, `umask u=rw,go=u` gives `0111`. Each copy observes the permissions set by the preceding clause. Bash 5.3.20 copies the initial bits and yields `0100`; macOS chmod on a file initially set to 0755 produces 0666, agreeing with Tonari. [POSIX chmod operands](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/chmod.html#tag_20_17_05)
* 改行以外の IFS 空白も両端から除き、バックスラッシュで保護した空白は保持する。umask の権限コピーは直前までの節の適用結果を参照する。この二点は実装と参照シェルを個別に検証した。回帰試験は `test_read_preserves_quoted_space_and_trims_ifs_whitespace` と `test_umask_permission_copies_see_preceding_clauses`。


For a chain of namerefs ending in an array, `"${r[@]@k}"` returns alternating keys and values, and `"${r[@]@A}"` names the target in its declaration. A reference to a single element has a value and no separate declaration. 配列全体への参照、要素への参照、未束縛の参照を Bash と比較する。再現試験は `tests/compat/source_review.py` の `nameref-transform`。

The third November 27 audit covers brace expansion limits, `printf -v`, symbolic `umask`, function loop control and the order of descriptor side effects. 第3回監査では、Bash との版別の差と、Tonari が意図的に設ける展開上限を記録した。[Findings and witnesses / 個別判断と再現試験](compatibility/runtime-audit-v3.md)

The second November 27 audit covers descriptor restoration, forked shell state, declarations, locale changes, history, completion, and terminal editing. Bash differences have individual witnesses. 第2回監査の判断と回帰試験を項目別に記録した。[Runtime audit](compatibility/runtime-audit-v2.md)

The November 27 review follows the GNU source into individual cases and records the current Debian and Ubuntu driver results, independent POSIX-mode witnesses and decisions for external failures. ジョブ制御、配列、トレース、履歴、ファイル名展開などの修正と、GNU との差を残した理由を記録した。[Case decisions and distribution evidence](compatibility/bash-source-review/gnu-cases.md#november-27-source-and-regression-review--11月27日のソース照合)

GNU distribution tests can combine diagnostics, formatting and several independent shell operations in one transcript. The case ledger records the input, the externally visible result and the reason for any intentional divergence. GNU の試験で見つかった差は、引数・終了値・ファイルへの副作用まで含めて個別に判定している。[GNU cases / GNU 回帰試験の個別判定](compatibility/bash-source-review/gnu-cases.md)

The November 26 inventory is the baseline for the November 27 follow-up. It retains the behavior, interface and coverage classifications at that revision. 11月26日時点の版別・OS別一覧は、翌日の修正前との比較に使える。[GNU Bash source review / ソース照合結果](compatibility/bash-source-review/README.md)

The follow-up covers keyword assignments, aliases, stdin replacement, history, debugger variables, signal handling and locale-sensitive numeric formatting. 両ディストリビューションの GNU ドライバーの差分、短い再現試験、仕様差の判断を保存した。[Follow-up / 追試結果](compatibility/bash-source-review/follow-up.md)

<a id="shell-modes"></a>

The [bensch and Oils comparison](compatibility/external-shell/README.md) records Bash and Tonari results for individual interactive, builtin and language cases. 対話操作・組み込み・言語仕様の外部試験について、ケースごとの Bash との差と再現方法を記録しています。

## Shell scopes and command execution / 変数のスコープとコマンド実行

Native Linux x86-64 and macOS arm64 also ran the full yash suite with each executable named `sh`. The case tables include successes, failures, skips and unexpected passes, and the decision for every remaining failed assertion. 両シェルが失敗した非対話の `wait` も修正し、POSIX モードで特殊組み込みと同名の関数を定義する試験は、規格が要求する入力条件に照らして判定しました。[POSIX results and rationale](compatibility/yash-posix-followup/README.md#signal-wait-and-names)

Function prefixes, locals created by prefixed eval, dynamic integers, case attributes and array transformations have direct Bash witnesses. Tests cover the output, the value visible to the caller and the value left for the next operation. Redirection tests also inspect the filesystem and the source line observed by ERR. The external comparison records every failing assertion and the reason for retaining a difference. [Case results and notes](compatibility/external-shell/shared-failures.md#shell-behavior) · [Native performance](benchmarks.md#shell-scope-timings)

関数・eval の一時代入、RANDOM・SRANDOM・SECONDS、配列展開、大文字・小文字属性、トレース、ERR、対話履歴を対象に、同じ入力を Bash と Tonari に渡します。算術添字を含む間接参照では参照元の文字列をデータとして扱い、変数、既定値、算術式を評価します。外部プログラムの起動をこの間接参照に埋め込む挙動はサポート対象外です。UTF-8 専用の文字境界と Linux のファイル名ソート順も引き続き仕様に含まれます。

The default Bash grammar accepts unquoted punctuation in function names. A function named % can be registered, queried with declare -F, and removed with unset. A name containing a comma and percent sign also survives export to a child shell. Tonari follows Bash 5.2 in requiring a portable identifier in POSIX mode. Bash 5.3 also accepts punctuation there as a permitted extension. Both references reject names of POSIX special builtins. The import parser receives the stored function body separately from its name. [Bash function grammar](https://www.gnu.org/software/bash/manual/html_node/Shell-Functions.html) · [Direct registration and child-process tests](../tests/shell.py)

通常モードの関数名に使える記号と、POSIX モードの識別子規則を個別に確認しました。関数が未定義のときだけ unset の終了値を比較しても、定義後に削除できない不具合は発見できません。登録、問い合わせ、削除に加え、子シェルへのエクスポートも検査します。

<a id="calendar-and-arguments"></a>

## Dates, expansions and builtin arguments / 日時・展開・組み込みコマンド

`printf '%(%F %T %Z %z)T\n' 0` formats an epoch second. With `TZ=America/New_York` exported it prints `1969-12-31 19:00:00 EST -0500`. A missing argument or `-1` uses the current time, and `-2` uses shell startup time. Repeated conversions and `printf -v` follow Bash argument consumption. Named UTF-8 time locales supply weekday/month names and the local date/time formats. Under the static Linux release, `LC_ALL=ja_JP.UTF-8 TZ=UTC0 printf '%(%EY)T\n' 1556668800` prints `令和元年`. The Linux executable includes the time fields of 336 GNU locales (including POSIX). macOS uses its installed locale definitions. The date formatter returns the complete result even for 128 or more bytes. In the long-format regression GNU Bash 5.2 returned an empty string. [Regression cases](../tests/shell.py) · [Implementation notes](engineering-notes.md)

`printf` の日時変換は `-v`、現在時刻、シェルの起動時刻、過去の夏時間に対応します。表示言語を切り替えた後も同じシェルで反映されます。Linux 静的版は日本語の元号と代替数字も扱います。地域データの版による表記差はあり、例えばフランス語の `%c` にタイムゾーン名を付けるかは GNU 地域データの版で変わります。長い日時文字列は最後まで返します。

With HISTSIZE=3 and saved commands `echo 0`, `echo 1`, `echo 2`, GNU Bash 5.3.20
and Tonari list `echo 1`, `echo 2` and the current command as events 2–4. Running
`history -d 2; history` instead removes `echo 1`, both directly and after Up then
Ctrl-C. Shrinking to one and raising to ten before first display leaves just the current
command. Tonari skips malformed startup journal rows and defers unfinished rows until
a complete newline. As of 2026-12-17, with five saved commands and HISTSIZE=3,
both shells show events 4–6 and HISTCMD=6 on the first command. Running
`history -d 4; history` first removes the fourth saved command. For the native journal,
`history -n` skips a complete invalid UTF-8 record, imports a subsequent valid record once
and returns 0 on both calls. A truncated deferred prefix fails absolute deletion. [PTY cases](../tests/shell.py)

HISTSIZE=3 で echo 0、echo 1、echo 2 を保存した場合、Bash 5.3.20 と Tonari は
echo 1、echo 2、現在の入力を2〜4番として表示する。最初に history -d 2 を実行すると、
↑ と Ctrl-C を先に押しても押さなくても echo 1 が消える。初回表示前に上限を1に縮めて
10に戻しても、残るのは現在のコマンドだけ。Tonari は起動時に不正な行を飛ばし、改行前の
未完の行を取り込まない。2026-12-17 更新。保存5件、上限3件で初回は両シェルとも4〜6番、
HISTCMD は6となり、最初に history -d 4 を実行すると保存した4件目を削除する。
共有履歴の history -n は不正な UTF-8 の完結行を読み飛ばし、後続の正常な行は2回実行しても
1回だけ取り込む。両方とも終了状態は0。未集計の古い履歴が切り詰められた場合、番号指定の
削除は失敗する。

A Bash history file can put a line such as #1699999000 before a command. With HISTTIMEFORMAT set, timestamp markers delimit multiline entries. The history builtin preserves the seconds on import, append and export. Incremental imports can finish a marker left at the previous end of file. The private journal records the epoch when timestamp persistence is enabled and continues reading the older journal format. Previously saved entries with no recoverable timestamp display two question marks when a timestamp is requested. File trimming keeps the timestamp and command together. [History regressions](../tests/shell.py) · [GNU Bash history file format](https://www.gnu.org/software/bash/manual/html_node/Bash-History-Facilities.html)

Bash 形式の履歴を読み書きするときは、日時行を後続のコマンドに関連付けます。HISTTIMEFORMAT を指定した状態なら複数行の履歴も 1 件として扱います。Tonari の既存の履歴ジャーナルは引き続き読めます。保存時刻が記録されていない古い履歴に対しては、日時表示の要求に「??」を返します。

The four yash shards at 3c9cdcb recorded 11,079 verdicts per shell on Ubuntu. Tonari received 11,058 ordinary passes, 14 skips, six failures and one unexpected pass. Bash had 9,311 ordinary passes. Every ordinary Bash pass was also an ordinary Tonari pass. [POSIX run and per-case logs](https://github.com/sanohiro/tonari-shell/actions/runs/45752859195)

同じ POSIX 試験で Bash だけが合格するケースは 0 件でした。Tonari のスキップ・失敗・予期しない成功も元の判定どおりに集計しています。

The suite now covers assignment-context tildes in default values, named home directories formed by brace expansion, and indexed-looking ordinary command arguments. Other witnesses exercise array default operands, `$[...]`, `read -t 0`, option tests, `set` output, and Bash completion fallback options. The scripts verify the resulting argument count, values, output and status. [External suite results](compatibility/external-shell/shared-failures.md) · [Timings](benchmarks.md#calendar-and-expansion)

変数の既定値でのチルダ、波括弧展開で組み立てたユーザー名、配列代入に似た通常引数の解釈を修正しました。配列の既定値や補完も、実際に呼び出し側へ渡る値と件数を比較しています。

## Bash by default, POSIX on request / 既定の Bash 互換動作と POSIX モード

Tonari uses one executable. Starting it as `tonari` or through its private `libexec/tonari/bash` path selects Bash-compatible behavior by default, so interactive users and tools that request Bash get the interface they expect. Starting the same executable under the name `sh` selects the `sh` startup rules and enables POSIX mode after startup. Use `tonari --posix` to enable the mode from the start, or `set -o posix` to enable it in a running shell.

普段の対話操作や Bash を指定するツールには、`tonari` または専用の `libexec/tonari/bash` を使います。既定は Bash 互換です。同じ実行ファイルを `sh` という名前で起動すると、`sh` 用の起動設定を読んでから POSIX モードに入ります。最初から明示するには `tonari --posix`、起動済みのシェルで切り替えるには `set -o posix` を使います。

The distinction matters even for a one-line script. POSIX mode keeps a variable assignment made before the special builtin `:` in the current shell. In Bash mode the assignment lasts only for that command. 特殊組み込み `:` の前に置いた変数代入が次のコマンドまで残るかどうかは、スクリプトから観測できる違いです。

```sh
tonari         -c 'unset v; v=one :; echo "${v-unset}"'  # unset
tonari --posix -c 'unset v; v=one :; echo "${v-unset}"'  # one
```

Share the implementation whenever both interfaces admit the same correct behavior. Fix a defect in that shared behavior for both modes, even when Bash exhibits the same defect. Keep a mode-specific rule only when a script can observe a difference that matters to Bash compatibility or POSIX semantics. Where POSIX leaves a choice, prefer the Bash behavior if it satisfies Tonari's documented guarantees. [Intentional differences](#intentional-differences)

両モードで同じ正しい結果を返せる処理は共通に実装します。そこに不具合があれば、Bash でも同じ問題が起きる場合を含めて両方で直します。モードで処理を分けるのは、Bash 用と POSIX 用のスクリプトが必要とする動作を一つに揃えると、結果が変わる場合です。POSIX が実装に選択を認めている箇所では、Tonari 自身の仕様を満たす範囲で Bash の動作を優先します。

## POSIX sh invocation / sh 名での起動

For example, in `v=$(cat file) 3>file true`, POSIX requires the redirect to truncate or create `file` before the assignment reads it. In ordinary Bash mode the assignment can read the previous contents. Tonari implements each order because it changes the data a script reads. 同じファイルをリダイレクト先と代入の読み取り元にしたとき、POSIX モードでは空になったファイルを読み、通常モードでは以前の内容を読めます。この違いを両モードの回帰テストで確認しています。[POSIX case review](compatibility/yash-posix-followup/README.md#posix-verdict-review) · [Regression tests](../tests/shell.py)

The follow-up compares the same named yash cases against GNU Bash on native Linux and macOS. It also exercises the distribution versions of Bash on Debian 13 and Ubuntu 26.04. Each pull request runs all 122 fixtures on Linux. A missing upstream case, or a Bash pass that Tonari fails or skips, fails the check. 各シェルの合格・不合格・スキップと、通常の Bash モードでの再監査結果を記録しています。[Current case results](compatibility/yash-posix-followup/README.md)

Both the release and GNU Bash are launched as `sh` for the upstream yash POSIX suite. The case tables preserve each shell's verdict and distinguish failures in one shell, common failures, skips and variable results. The ordinary Bash feature audit contains 1,411 entries. On the physical M1, six prior differences now match and no previously matching entry regressed. Sixty-two entries changed from an unavailable mode to an available mode with no independent probe.

`sh` としての起動・試験と通常の Bash モードを個別に確認しています。上流が指定した出力や終了状態が Bash と食い違う場合には、Tonari の結果も別に記録しています。今回の検証範囲、再現コマンド、残っている差異は項目別記録にあります。[POSIX case records](compatibility/yash-posix/README.md) · [Bash POSIX mode](https://www.gnu.org/software/bash/manual/html_node/Bash-POSIX-Mode.html)

## Quoted paths in command substitutions / コマンド置換で引用した実行パス

An executable path passed as a quoted positional parameter or scalar retains spaces, stdout and the exit status. A locally defined Bash function can take the name of a path, including `/bin/echo`. Calling that path runs the function in the substitution's scope. The `command` builtin can still select the executable. Bash 5.2 rejects an explicit `export -f` of such a function and skips importing it in a child shell. [Shell tests](../tests/shell.py)

引用した引数や変数で絶対パスを指定しても、同名の関数、サブシェル内の変数変更と終了ステータスを保持します。名前にスラッシュを含む関数をローカルに定義でき、子シェルが環境からその関数を取り込まないことも確認しました。[実測と条件](benchmarks.md#configure-pairs)

## Named home directories / 名前付きユーザーのホーム

Unquoted `~user` and `~user/path` resolve through the account database in command arguments and at the start of assignment values. A quoted login name or an unknown user stays literal. The named-user audit now matches Bash on Debian x86-64 and macOS arm64. [Bash witnesses](../tests/shell.py) · [Benchmarks](benchmarks.md#external-case-review)

コマンド引数や代入値の先頭にある `~root/bin` は、ユーザーのホームを調べて展開します。ログイン名の一部を引用した場合や、ユーザーが存在しない場合は元の文字列を保ちます。[実測と旧版との差](benchmarks.md#external-case-review)

## Last argument and undo / 末尾引数と取り消し

In the default Emacs keymap `Alt-.` and `Alt-_` invoke Readline’s `yank-last-arg`. `insert-last-argument` is an alias. Repeated presses replace the inserted token with the one from the preceding entry of the active session history. Quoting, escaped spaces, comments, redirections and here-document delimiters have direct PTY witnesses against Bash. Tonari preserves the complete arithmetic substitution in `cmd $((1 + 3))`. Bash 5.2.37 inserts only the final `)` for that example. Keeping the full expression preserves the shell word the user typed. Against the previous macOS audit, the three Readline function names moved from missing to available, both new PTY witnesses passed, and all other verdicts were unchanged.

`Ctrl-_` と `Ctrl-X Ctrl-U` は Emacs モードの `undo` です。vi コマンドモードでは `u` でも戻せます。入力が連続している間は一つにまとめ、カーソル操作や補完で区切ります。別の履歴行への移動・コマンドの実行・行の中断で、その行の取り消し記録を破棄します。編集操作は対話シェルと `read -e` の両方で検証しています。[PTY tests](../tests/shell.py) · [Native benchmarks](benchmarks.md#edit-actions)

## Session history and directory keys / 履歴とディレクトリの移動

↑/↓ bind to `history-search-backward` and `history-search-forward`. Ctrl-P/N retain chronological navigation. Tonari saves the original line and the byte boundary of the cursor, including when a UTF-8 suffix follows it. Bash 5.2 binds the arrows to chronological navigation by default. The PTY comparison explicitly binds Bash’s arrows to the prefix-search commands and checks the executed result. Against the previous macOS snapshot, six of 1,408 existing audit verdicts changed, all for the advertised default bindings in `bind -q`. The added PTY witness passes on both shells. Tonari also tests restoring the draft and caret, accepting typeahead, and overriding the defaults with `bind`.

Alt-←/→ revisit up to 128 logical directory paths per interactive session. The default Emacs keymap also recognizes Esc b/f for terminals that send those sequences. On a nonempty line, during `read -e`, and at a continuation prompt, the keys retain their editing functions. A successful visit sets `$?` to 0, updates `PWD` and `OLDPWD`, and runs the ordinary prompt hooks. A new directory change after going back starts a new branch. Entries whose paths have disappeared are skipped.

Tonari の既定の矢印キーは、入力中なら前方一致、空行なら時系列順です。Ctrl-P/N は常に時系列順です。Bash との互換性監査で変わる `bind -q` の表示は、履歴の4コマンドと `backward-word`・`forward-word` の既定キーです。キーは Bash と同じ `bind` で変更できます。ディレクトリ履歴はこのシェル内の直近128件までで、削除済みの移動先は飛ばします。通常のプロンプトが空のときだけ有効です。[PTY tests](../tests/shell.py) · [Native measurements](benchmarks.md#navigation)

## Editing history suggestions and selecting history / 履歴候補の編集と選択

At the end of the input line, `forward-word` (Alt-F in the default Emacs keymap) accepts the next token of the visible suggestion. Shell quotes, escapes, and substitutions retain their original spelling. Inside the draft the binding follows ordinary word motion. Ctrl-R keeps spaces literal. Enter executes a match and leaves a failed refinement editable. Tab opens the history list. In the list, Enter inserts, Esc or Ctrl-G cancels, and Ctrl-R or ↓ selects the next match. Queries match decoded command text, including both successful and failed commands. Recent local commands appear first, followed by the journal from newest to oldest. Duplicate commands appear once.

行末の薄い候補を Alt-F で1引数ずつ採用できます。Ctrl-R は空白を含めて検索し、一致時だけ Enter で実行します。Tab で開く `history>` の一覧では Enter で入力行に戻します。日本語の全角スペースでも検索語を区切れます。語順は自由で、大文字と小文字を区別します。Tab なら1語でも一覧に移れます。改行やタブを含む貼り付けは通常の逆検索でそのまま扱います。[端末でのテスト](../tests/shell.py) · [実機計測](benchmarks.md#history-fields)

## 2026-11-24 · History search and executable text / 履歴検索と実行ファイル

A failed initial Ctrl-R search preserves the draft on Enter. The interactive test verifies the command that actually runs. The shell tests now also cover sparse array indices with `mapfile -O` and a shebang-less child script's arguments, exported environment, identity and file descriptors. Of 7,558 inventory verdicts, 7,557 immediately matched the preceding release. In the remaining GNU trap test, the Ubuntu arm64 Bash control itself produced an extra CHLD line. Three reruns reproduced the known DEBUG-trap difference. The inventory includes known differences and unprobed interfaces. [Tests](../tests/shell.py) · [Timing and feature evidence](native-2026-11-24/history-parity.md)

最初の履歴検索が不一致のときに Enter で直前のコマンドを誤実行する問題を修正しました。Bash との比較では出力と終了値を検証し、互換性が一致しない既存の項目も監査結果に含めています。 [全環境の測定記録](native-2026-11-24/history-parity-results.tar.gz)

## 2026-11-24 · Release verification / 改善後の互換性検証

The final comparison covers 7,558 feature observations across five native environments. 0 compatibility verdicts changed. The repeated-command ledger also tracks 65 newly over-budget observations alongside the 852 from the previous audit. 対象の Bash と各反復の標準出力・標準エラー・終了ステータスを照合しました。 [Final results / 最終結果](native-2026-11-24/replay.md) · [Per-feature timings](native-2026-11-24/replay.tsv)

<a id="repeated-workloads"></a>

## 2026-11-24 · Repeated workload audit / 反復実行を含む互換性検証

The five native inventories contain 7,558 platform/feature rows. Compared with `5958ee7`, five previously different witnesses now match Bash, all for `set -o onecmd`. The other 7,553 verdicts were unchanged. The suite also tests that the PID returned by `$!` identifies the background subshell and that its status reaches `wait`. All timed batches reproduced the original command result on each checked iteration. On the M1, one reference Bash failure during the timed foreground pipeline witness prevented publication of its whole-process timing and the two rows sharing it, `fg` and `bg`. Those three original error fields remain in the matrix. An independent M1 job rebuilt the same reference Bash 5.2.37 and verified 41 interleaved samples per shell after two warmups. Foreground pipeline stop, background resume, foreground resume and interrupt measured **27.947/41.626 · 32.562/41.736 ms** (Tonari p50/p95 · Bash p50/p95). The integration suite has 153 tests. macOS skips the two Linux-specific cases. [Native CI](https://github.com/sanohiro/tonari-shell/actions/runs/45320000020) · [Foreground replay](https://github.com/sanohiro/tonari-shell/actions/runs/45323499266) · [All measurements](native-2026-11-24/workload-budget.tar.gz)

| Platform | Inventory rows | Triggered, repeatable rows | Median ≤ 2/3 of Bash | Median > 2/3 of Bash |
| --- | ---: | ---: | ---: | ---: |
| macOS arm64 | 1408 | 522 | 296 | 226 |
| Debian x86-64 | 1522 | 555 | 391 | 164 |
| Debian arm64 | 1522 | 561 | 459 | 102 |
| Ubuntu x86-64 | 1553 | 568 | 353 | 215 |
| Ubuntu arm64 | 1553 | 574 | 429 | 145 |

The repeated subset starts with single probes that exceeded the budget in either whole-process or already-started timing. The matrix retains the reason for skips, the iteration count, sample count, and both shells’ median and p95. Several names share witnesses. Existing gaps include 1,029 missing-interface rows and 889 rows with observed behavior differences across the five environments. The archive also lists threshold crossings against the earlier one-command measurements. [Benchmark record](benchmarks.md#shell-workloads) · [All measurements](native-2026-11-24/workload-budget.tar.gz)

5環境の 7,558 件で以前と互換性判定を比較しました。`set -o onecmd` は5環境で Bash と一致するようになりました。反復対象は該当する一行以上の計測で目標を超え、同じシェル内で元の観測を再現できるものです。macOS の前景パイプライン計測は最初の実行で参照 Bash が1回失敗し、同じ検証を共有する3行に記録されました。別の M1 ジョブで各シェル41回を再計測し、初回・再計測の両方を保存しました。未実装、動作差、反復対象外の理由、目標未達の時間を環境ごとに確認できます。 [All measurements](native-2026-11-24/workload-budget.tar.gz)

The function parser at `5958ee7` preserved all 7,558 published feature verdicts across Debian 13 and Ubuntu 26.04 on x86-64 and arm64, plus macOS arm64. The five inventories also ran the 146-test integration suite. macOS skipped its two Linux-specific checks. 関数再定義の高速化後に5環境で照合し、既存の互換判定7,558件がすべて一致しました。 [Per-platform results and timing changes](native-2026-11-24/function-audit.tar.gz) · [Native CI](https://github.com/sanohiro/tonari-shell/actions/runs/45306401686)

The function test suite covers redefining or unsetting a function while it is running, read-time alias expansion, invocation-time redirection, source line numbers and invalid function delimiters. The Ubuntu 24.04 GitHub runner's customized interactive login emitted two compound-command diagnostics with both the previous release and the parser candidate. Both produced the same login variables and `ll` alias, and both accepted the host's `/etc/profile` and `/etc/profile.d/*.sh` with `-n`. [Bash witnesses](../tests/shell.py) · [Comparison on the hosted runner](https://github.com/sanohiro/tonari-shell/actions/runs/45305645749)

関数の実行中に同名の定義を置き換える場合や、エイリアスを定義後に変更した場合も Bash と照合します。GitHub の Ubuntu 24.04 ホスト固有の対話ログインでは、旧版と候補版の両方で複合コマンドの診断が2件出ました。両者の標準出力・標準エラーとプロファイルの構文チェック結果は一致しています。

On 2026-11-25 we reproduced the two hosted Ubuntu login diagnostics with the distribution's bash-completion 2.11-8. Its `_parse_help` definition continues the line after `=~` before a grouped regular expression. The completion script also queries `cdable_vars`. Both native Ubuntu runner architectures now load the complete script and pass the distribution login witness. The macOS Bash 5.2.37 audit moved `cdable_vars` from missing to a behavior match using a real directory change. Its other 1,410 verdicts remained the same. [Native verification and timings](benchmarks.md#eval-rc)

2026-11-25 に Ubuntu の bash-completion 2.11-8 でログイン時の診断を再現し、正規表現の直前にある行継続と `cdable_vars` に対応しました。Ubuntu の x86-64・arm64 とも、配布版のログイン設定を読み込んで診断が出ないことと、補完関数の登録を確認しました。[Bash との照合](../tests/shell.py)

Two input rules differ between our Bash references. In a literal five-line `eval` starting at line 1, the two `$LINENO` expansions on lines 3 and 5 print 7 and 9 in Bash 5.2.37, and 3 and 5 in Bash 5.3.9. A file or standard input ending in the bytes `echo a` followed by a single backslash and no newline prints `a` in 5.2 and `a\` in 5.3. Both versions keep the backslash with `-c`, `eval` and `source`. Tonari follows 5.3 for both cases on all platforms. An actual backslash-newline pair remains a continuation.

複数行の引数を持つ `eval` の `$LINENO` は、呼び出し行を起点に数えます。改行なしのファイル・標準入力の末尾に単独で残ったバックスラッシュも文字として扱います。この2点は Debian 13 の Bash 5.2.37 と Ubuntu 26.04 の Bash 5.3.9 に差があり、Tonari は全プラットフォームで 5.3 の動作を採用しました。[入力ごとのテスト](../tests/shell.py)

The native CI matrix for the shell at `dfd9b77` covers 7,558 platform/feature rows across macOS arm64, Debian 13 x86-64 and arm64, and Ubuntu 26.04 x86-64 and arm64. The correctness status of every row is unchanged from the first native run at `e48a0e5`. The final measurements record the Bash and Tonari median and p95 for each matching probe. GNU Bash on Linux x86-64 prints the hexadecimal float 1.5 as `0xcp-3`. Tonari and arm64 Bash print `0x1.8p+0`. The two strings represent the same value. Both x86-64 format-letter differences remain visible in the inventory. [Native matrix](native-2026-11-24/matrix.md) · [Changed observations](native-2026-11-24/previous.tsv)

5環境の合計7,558行を再確認しました。既存の arm64 版の機能一覧と照合すると、ネイティブ x86-64 の Debian・Ubuntu では `printf %a` と `%A` の表記に差があります。全フィーチャーの互換判定と実測値を環境別に確認できます。[ネイティブ CI の機能別結果](native-2026-11-24/matrix.md)

Tonari remains a prototype for use from an existing shell. The inventory starts with the reference Bash installations and the GNU manual. The matrix gives the observed behavior and the elapsed time for each matching workload. [Current feature inventory](compatibility/current.tsv) · [Timing matrix](compatibility-2026-11-23-release/matrix.md) · [Debian evidence](compatibility-2026-11-23-release/Debian.tsv) · [Ubuntu evidence](compatibility-2026-11-23-release/Ubuntu.tsv) · [macOS evidence](compatibility-2026-11-23-release/macOS.tsv)

Tonari は現在、既存のシェルから起動して試せる段階です。参照先の Bash と GNU マニュアルを起点に項目を列挙しました。一覧には機能名ごとの判定と速度を載せ、環境別 TSV には実際のテスト内容と差が出た出力例を残しています。[現在の機能別一覧](compatibility/current.tsv) · [環境別の実測](compatibility-2026-11-23-release/matrix.md)

On November 24 the reference audit covered 1,408 macOS, 1,522 Debian and 1,553 Ubuntu rows. The updated interactive defaults and their direct Bash witnesses are listed below. The end-to-end suite passed on Debian and Ubuntu arm64, Debian x86-64 under QEMU, and macOS arm64 (142 passed, two platform skips). Debian arm64 also passed all 144 tests with a one-CPU quota and affinity. [PTY witnesses](../tests/shell.py)

Compared with `7fdf66e`, the inventory changed five names on macOS and Debian and three on Ubuntu. `copy-region-as-kill` and `overwrite-mode` report different default bindings on all three platforms. `beginning-of-line` and `end-of-line` also changed on macOS and Debian. Ubuntu already reported a difference. The `progcomp_alias` option now passes its interface check on all three. The PTY tests below exercise the actual edits and alias lookup. [Updated inventory](compatibility/current.tsv)

11 月 24 日の配布版で macOS・Debian・Ubuntu の計 4,483 行を再確認しました。前回から判定が変わったのは macOS と Debian で各 5 項目、Ubuntu で 3 項目です。変更は編集キーの既定割り当てと補完用のシェルオプションに限られます。

## Editing keys and long commands / 編集キーと長いコマンド

Tonari’s default Emacs keymap binds Insert to `overwrite-mode` and Alt-W to `copy-region-as-kill`. Home and End also accept the terminal sequences `CSI 1~`, `7~`, `4~` and `8~`, respectively. Bash’s default bindings differ, which is visible in `bind -q`. With the same bindings, Bash and Tonari both turn `ABCD` into `A東京D` when typing those two characters over `BC`. Bracketed paste at that position inserts text. The PTY tests also verify overwrite-mode Backspace and copying and yanking a marked region.

Insert は通常入力と上書きの切り替え、Alt-W は選択範囲のコピーに割り当てています。Bash と同じ割り当てにした比較では、上書き・Backspace・範囲コピーと貼り付けの結果が一致します。端末の貼り付けは上書きモード中でも挿入として扱います。長い編集行の `…` は表示範囲外のテキストを示し、コマンド本体・履歴・補完に渡す文字列はすべて保持します。

<a id="interactive-tab"></a>

The mark after a bracketed paste or a yank starts at the inserted text. With Alt-W bound to `copy-region-as-kill`, pasting `alpha` after `save `, copying, adding a space and pressing Ctrl-Y submits two `alpha` arguments in both shells. A counted vi put supports per-insertion undo. An oversized inner vi count cancels the pending operator in Tonari. In `save aa bb cc` at the first `a`, `d1000001w` keeps all three arguments. Debian GNU Bash 5.2 preserves `aa bb cc`. GNU Bash 5.3.20 submits `a bb cc`. Canceling a malformed count prevents deletion without a valid motion count. Tonari keeps marks on UTF-8 scalar boundaries when an edit changes the bytes underneath them. [Editing witnesses](../tests/shell.py)

貼り付け直後の Alt-W は、貼り付けた範囲をコピーする。vi の回数付き貼り付けは取り消しにも対応する。削除の途中で上限を超えた回数を入力すると、Tonari は保留中の削除を解除する。GNU Bash 5.3.20 の `d1000001w` は1文字を削除する。Tonari と Debian の GNU Bash 5.2 は元の引数を保つ。

## Editing a multiline draft and syntax feedback

In the command editor Alt-Enter inserts a literal newline at the cursor, as a single undoable edit. With GNU Bash 5.3.20 in Emacs mode, Ctrl-V Ctrl-J inserts the same newline. Type `echo one >first`, insert the newline, then type `echo two >second`. Both files appear on submission. Tonari can also move back to the previous physical line with ↑. An explicit inputrc binding for the key takes priority. The bindable action is `tonari-insert-newline`. In `read -e` the action leaves the data buffer alone.

Syntax colors are a command-editor extension. Script execution, captured output and the text submitted to the parser use the original bytes. Secondary prompts and large drafts retain plain rendering. The lexical display handles incomplete quotes, simple parameters, comments, pipes and redirects. When a nested case pattern or a complex heredoc delimiter would require a full shell parse, the uncertain portion remains plain. Reproduce with `python3 tests/shell.py target/release/tonari -k test_syntax_ -k alt_enter`. [Native PTY measurements](benchmarks.md#syntax-editing)

<a id="interactive-completion"></a>

## Interactive Tab and terminal ownership / 対話補完と端末入力

For `cd ~/` from a different directory, GNU Bash 5.2.37 with bash-completion and fish 4.0.2 (`complete -C 'cd ~/'`) included the home directories and omitted a regular file. Tonari keeps the typed `~/` and lets ↓ select from the first Tab page even if inputrc explicitly assigns the default `history-search-forward` action to that arrow. Enter accepts the selection into the draft. A second Enter runs `cd`. Queuing Down immediately after Tab also reuses scripted candidates. The first Enter must leave the line editable (`-k queued_tab_down`).

別のディレクトリで `cd ~/` を補完すると、bash-completion を読み込んだ Bash と fish はホーム配下のディレクトリを候補にした。Tonari は入力の `~/` を保ち、inputrc で ↓ に既定の履歴検索を明示した場合も、最初の Tab の候補一覧から ↓ で選べる。Enter で入力行に反映し、次の Enter で移動する。

Bash supplies the completion definitions, quoting and script behavior. Fish supplies a reference for the ordinary interactive sequence from typing a prefix through accepting, changing or dismissing it. The editor keeps the user's spelling and the cursor in place when displaying a suffix. On a native PTY with empty history, fish 4.8.0 and Tonari both show `Projects/` for `cd Pr`, `readme.txt` for `cat rea`, and `"$PATH"` for `echo "$PA`. GNU Bash 5.3.20 completes names on Tab and leaves an idle draft at its typed length.

| Everyday interaction | Tonari regression |
|---|---|
| Type, refine or erase a prefix before Tab, accept the displayed suffix, or submit the typed text | `-k inline_completion_without_history` |
| Complete a variable, a command after `command`, a regular file after a redirect, or a registered word with its declared fallback | `-k inline_completion_everyday_operands`, `-k separated_redirect` |
| Select the displayed first row with Down, including after `cd ~/<Tab>` with an explicit `history-search-forward` arrow binding. Press Enter to edit. Filter beyond the initial page with a variable in the path | `-k down_selects_displayed`, `-k down_keeps_visible`, `-k cd_home_tab_with_explicit` |
| Recall a matching history token at point, including inside a substitution, then reverse the search | `-k history_token_search`, `-k token_recall_inside` |
| Type the next argument immediately after accepting a file, static word or variable. Check the actual argv against Tab | `-k accepted_completion_uses`, `-k inline_variable_and_registered` |
| Press Tab for an installed callback, even when a local filename shares the prefix | `-k inline_completion_honors_callback_candidate_ownership` |
| Recall the prior session's last command on an empty line. Move the caret in a pasted multiline draft | `-k navigation_reopens` |
| Keep a literal `echo` argument. Skip a simple `cd` or `cat` suggestion whose target has disappeared | `-k inline_completion_skips_obsolete` |
| Search, select and cancel after editing the middle of a line | `-k navigation_prefix_restores`, `-k reverse_search` |

Bash の補完定義と引数の扱いを土台に、入力・候補表示・確定・取り消しの流れを fish と比較します。端末試験では候補の描画、カーソル位置、Enter で実際に渡した引数を確認します。通常の ↑↓ は入力済みの接頭辞で履歴を絞り、Ctrl-R では行の途中の語も検索できます。入力済みの大文字・小文字を置き換える操作は明示的な Tab 補完が扱います。

The first Tab inserts the common prefix and, when several names match, shows up to eight rows of four candidates below the draft. Typing continues at the command-line cursor. Tab again selects the first row. Typing accepts the preview and continues on the line. Ctrl-S switches to filter editing. Enter on an empty result keeps the filter open and shows the Backspace and Esc shortcuts. Type or paste to filter. Exact names come first, followed by prefix matches, suffix matches and finally interior matches. Paths also match by basename. With `completion-ignore-case` enabled, exact names of either case precede prefixes, with the typed spelling first within each group. Ties retain the generator's order. A completion that requests `-o nosort` retains its order throughout. ↑/↓ and Shift-Tab/Tab select a row. The preview shows the command that Enter will insert into the editor. Esc or Ctrl-G restores the draft and cursor. Alt-? prints all candidates, including a single match, and leaves the draft in place.

最初の Tab で共通部分を補い、入力行の下に最大8行4列の候補を表示します。そのまま入力するとコマンドの続きになり、続けて Tab を押すと先頭を選択し、次の文字はその続きに入ります。Ctrl-S で絞り込みに移ります。0件で Enter を押すと、絞り直す Backspace と入力行へ戻る Esc を案内します。入力や貼り付けで絞ると、完全一致、前方一致、末尾一致、それ以外の部分一致の順に並びます。パスは末尾の名前でも同じ順に探せます。大小文字を無視する設定では、完全一致と前方一致のそれぞれで入力と同じ綴りを優先します。同順位では元の順番を保ち、`complete -o nosort` の候補は絞り込み時も指定順です。↑↓・Shift-Tab・Tab で選ぶと、上段に挿入後のコマンドが表示されます。Enter で入力行に挿入し、Esc・Ctrl-G で元の行とカーソルに戻ります。Alt-? は候補が1件でも一覧だけを表示します。

With a large literal `complete -W` list, GNU Bash 5.2.37 and Tonari both pass a unique UTF-8 match as one argument on Tab/Enter. For example, `xpréfixe-faux` does not match `préfixe-`. With the same names, fish 4.0.2's `complete -C` likewise returned only names starting with the prefix. The Tonari PTY witness checks the first page, cancellation and the submitted argument with empty history and after loading saved history and changing directory. [Fixed-word measurements and replay](benchmarks.md#amd64-first-tab)

長い固定語リストでも、GNU Bash 5.2.37 と Tonari は Tab で確定した UTF-8 の候補を Enter で1引数として渡す。`préfixe-` に対して語中だけで一致する `xpréfixe-faux` は候補に入らず、fish 4.0.2 の `complete -C` でも同じだった。端末試験では履歴が空のときと、保存済み履歴を読み込んで作業ディレクトリを変えたときに、候補表示、取り消し、Enter の引数を確認した。

Tonari enables Bash’s `progcomp_alias` in interactive shells. With `alias g='real sub'`, the completion for `real` sees `COMP_LINE='real sub ma'` when the user types `g ma<Tab>`. The editor keeps `g` on screen. A definition for `g` wins. Use `shopt -u progcomp_alias` to disable alias lookup. Bash 5.2 produces the same callback arguments with the option enabled.

File and command completion can echo newly typed text and Backspace while scanning. The editor applies Tab first and then the queued edits. A Bash completion function can itself read stdin or launch an interactive selector. Tonari gives those callbacks their usual terminal input. To let the editor receive typeahead during a callback that never reads or manages the terminal, register it with `complete -o typeahead -F _pick demo`. For a shared Bash rc, use `complete -o typeahead -F _pick demo 2>/dev/null || complete -F _pick demo`. A slow helper still has to finish before the command line can be accepted. [PTY witnesses](../tests/shell.py)

対話時の `progcomp_alias` は `shopt -u progcomp_alias` で解除できます。エイリアス自身の補完定義があればそちらを優先します。ファイルやコマンドを探している間も文字入力と Backspace を先行表示し、確定時には Tab → 後続キーの順に反映します。外部の選択 UI や `read` を使う Bash 補完には端末を渡します。端末を使わない補完に限り、登録時の `-o typeahead` で待機中の入力表示を有効にできます。

The default argument completer tries exact paths, then abbreviated directory components, then recent arguments. After an option followed by an empty word, a value previously used for that option takes priority. History candidates come from complete, successful journal records in the last 256 KiB for the current directory or Git worktree. Among candidates at the highest matching context, one successful record counts as one use per argument. Counts sort descending, and ties follow most recent use. A path from another command must still exist. Explicit completion definitions keep their own results, including empty results, unless they request the default fallback. The abbreviated path search stops if a level would retain more than 128 directories. Shell expansions in saved commands are never evaluated.

引数の既定の補完は通常のパス、階層ごとの前方一致、最近の引数の順に探します。オプション直後の空欄ではそのオプションの過去の値を先に出します。対象は履歴末尾 256 KiB にある終了コード 0 の完全な行のうち、現在のディレクトリか同じ Git ワークツリーに属するものです。最もよく一致した文脈の候補を、引数が登場した成功行の数が多い順に並べ、同数なら最近のものを優先します。別コマンドから拾うパスは実在を確認します。保存したコマンド内の式は実行しません。

## Case-insensitive pathname expansion / 大小文字を区別しないファイル名展開

`shopt -s nocaseglob` applies to pattern components and to `GLOBIGNORE`. A literal component still uses the filesystem's lookup rules. With a file named `Sub/K.TXT`, `s*/k*.txt` returns its actual spelling. On a case-sensitive filesystem `s*/k.txt` has no match. `nocasematch` controls separate shell operations. [Integration test](../tests/shell.py) · [Timings](benchmarks.md#nocaseglob)

既定値と `shopt -u nocaseglob` はどちらも大小文字を区別します。`LC_CTYPE` が UTF-8 のとき `?` は1文字、`C` のときは1バイトに一致します。どちらも引数として渡すのはファイル名全体です。大文字・小文字を無視しても、`[[:upper:]]` は元の文字が大文字かどうかで判定します。

Compared with `ed056ca`, the full audits changed one verdict on each of macOS (1,408 rows), Debian (1,522) and Ubuntu (1,553). The `shopt nocaseglob` witness now returns `<UPPER>` for `upp*` on all three. Linux passed all 126 integration tests on Debian arm64, Ubuntu arm64 and the Debian x86-64 QEMU guest. macOS passed 125 with one Linux-only skip. [Current inventory](compatibility/current.tsv)

macOS では325パターンを、大小文字を区別する展開、区別しない展開、およびそれぞれの除外条件に使いました。UTF-8 と C の各文字ロケールで照合順序を C に固定すると、2,600件すべてで Bash 5.2.37 と同じ引数列になりました。名前付き照合順序で同順位になる例は下の意図的な差に記録しています。

## Distribution release checks / 配布バイナリの検証

The arm64 -O2 and x86-64-v3 -Os distribution binaries retained all 1,408 macOS, 1,522 Debian and 1,553 Ubuntu feature verdicts from `9a095b8`. The added regression compares `BASH_SOURCE` with GNU Bash as a running function is redefined and then removed by a nested call. All 125 integration tests passed on Debian and Ubuntu arm64 and in the Debian x86-64 QEMU guest. On macOS arm64, 124 passed and the Linux-only test was skipped. Debian and Ubuntu also passed account login and logout. [Release measurements and executable fingerprints](benchmarks.md#release-footprint)

速度とサイズを比較して選んだ配布版で互換性を再検査しました。関数の再定義・削除をまたぐ `BASH_SOURCE` も参照先の Bash と同じ値になり、既存の機能判定に変化はありませんでした。今回の速度測定は起動・関数などを対象にしています。下記の機能別タイミング行列は一つ前の配布版の記録です。

### Previous release with the new allocator / アロケータ変更時の配布版

The new macOS arm64, Debian arm64 and Ubuntu arm64 builds retained every named verdict from the preceding audit, across 1,408, 1,522 and 1,553 inventory rows respectively. This includes known differences, unverified options and intentional UTF-8 behavior. The macOS integration suite passed 123 tests with one distribution-specific skip. Debian and Ubuntu arm64 and the Debian x86-64 QEMU guest each passed all 124. Both arm64 distributions also passed account login and logout through the private `bash` entry point. During the first timed macOS pass the `PROMPT_DIRTRIM` terminal probe missed its expected output once. With the same binaries, a focused run of two warmups and nine measured samples per shell returned the expected trimmed prompt each time. [Release measurements](benchmarks.md#release-latency)

今回の配布版を前回の監査と照合し、macOS・Debian・Ubuntu の全項目で機能判定が維持されていることを確認しました。以前からある未実装や動作差も一覧に含みます。Linux の統合試験は3環境とも124件が成功し、macOS はディストリビューション固有の1件を除く123件が成功しました。[優先項目の実測](compatibility-2026-11-23-release/priority.tsv)

All matching witnesses have fresh whole-run measurements: 777 on Debian, 773 on Ubuntu and 757 on macOS. The harness also times already-running shells where a witness can use the readiness handshake. Each regular workload had two warmups and nine measured runs per shell. GNU drivers had three measured runs. Relative to the previous platform snapshots, 5 Debian, 8 Ubuntu and 28 macOS names crossed the two-thirds target upward for whole runs. The corresponding counts for already-running shells were 2, 1 and 28. Correctness outcomes and previously measured names were retained. [Feature timings](compatibility-2026-11-23-release/matrix.md) · [Threshold crossings by name](compatibility-2026-11-23-release/target-crossings.tsv) · [Executable fingerprints](compatibility-2026-11-23-release/environment.json)

参照結果に一致した項目はすべて配布バイナリで再計測しました。短い例を含む機能別データと、処理を繰り返す47件のスクリプトでは所要時間の内訳が異なります。上限を新たに超えた項目には Debian の `compgen -X` や Ubuntu の `exec` があり、操作名と計測区間を比較表に残しています。[機能別データ](compatibility-2026-11-23-release/matrix.md) · [スクリプトと対話入力](compatibility-2026-11-23-release/priority.tsv)

## Static Linux release / 静的 Linux 配布版

We compared the static arm64 executable with the Bash in Debian and Ubuntu, and reran the macOS inventory. The only change in the named verdicts from the preceding snapshot is Linux `LC_COLLATE`, now a tested intentional difference. Debian 13 and Ubuntu 26.04 arm64 passed all 124 integration tests and the account login/logout test. Debian x86-64-v3 passed the 124 tests under QEMU. macOS arm64 passed 123 with one Linux-only skip. [Observed changes](compatibility/changes.tsv) · [Linux feature timings](compatibility-2026-11-23-static/matrix.md)

Linux はロケールを変えたときも、ファイル名展開の引数を UTF-8 のバイト順で渡します。GNU の回帰グループも含め、直前の glibc 配布版から判定が変わったのは、両ディストリビューションの `LC_COLLATE` だけでした。[互換差の具体例](#intentional-differences) · [ビルド条件と速度](benchmarks.md#static-linux)

## Earlier interactive release / 対話処理更新時の記録

The binaries built from `8e9963e` matched 762 direct checks on Debian 13, 760 on Ubuntu 26.04 and 757 on macOS. Compared with the preceding snapshot, the Debian and Ubuntu builds now match the `LC_COLLATE` witness. All previously verified observations were retained. All 61 builtins match their primary witness. The GNU upstream regression groups matched completely in 16 of 83 cases on Debian and 14 of 86 on Ubuntu. A passing primary witness covers that invocation and its recorded output. [Current inventory](compatibility/current.tsv) · [Changes](compatibility/changes.tsv) · [GNU regression groups](compatibility/gnu.tsv)

今回の実行ファイルで統合テスト124件を再実行しました。Debian・Ubuntu の arm64 と QEMU の Debian x86-64-v3 は全件通過し、macOS は123件通過、Linux 専用の1件をスキップしました。Linux の一時アカウントで、実際のログイン、プロファイルと rc の読み込み、ログアウト、終了値も確認しました。名前付きロケールでのファイル順は OS の照合テーブルを使うビルドで検証しています。arm64 の静的 musl 版には別の機能別実測表があります。Readline の一部や Bash 5.3 の構文などの差は、一覧から個別の検証内容とともに確認できます。[全項目の判定と時間](compatibility-2026-11-23-response/matrix.md) · [静的 musl 版](compatibility-2026-11-23-response/musl/matrix.md) · [操作別の実測](benchmarks.md#interactive-response)

One timed Debian `run-procsub` attempt produced output that differed from the recorded reference when running GNU Bash itself. We repeated just this driver with the same two executable digests, two warm-ups and seven measured samples per shell. Every repeated sample matched the recorded output. That snapshot's portable integration suite used `TONARI_TEST_LIBC=musl` to check the documented byte-order contract. [Debian measurements](compatibility-2026-11-23-response/Debian.tsv) · [Static build measurements](compatibility-2026-11-23-response/musl/Debian.tsv)

Debian の `run-procsub` 初回計測では参照用 Bash 自身の出力が揺れたため、同じバイナリでこの項目を再計測しました。公開した7回分は両シェルとも記録済みの出力に一致しています。この時点の静的版の統合試験では `TONARI_TEST_LIBC=musl` を指定してバイト順を確認しました。[検証データ](compatibility-2026-11-23-response/matrix.md)

## Case-insensitive matching / 大文字小文字を区別しない照合

On `fc25e76` we compared `nocasematch` in `case`, `[[ == ]]`, `[[ =~ ]]`, parameter replacement and programmable completion filters. The 19 strings and 28 patterns exercise quoting, extended globs, UTF-8, negative classes and POSIX classes. Forty further combinations exercise zero-length replacement with four different anchors. All 572 stdout lines were identical on each of the three platforms. The strict test operator `[ ]`, ordinary filename expansion and prefix/suffix removal retain their case sensitivity. [Reproducible shell script](../tests/compat/nocasematch.bash) · [Shell integration tests](../tests/shell.py)

直接の動作照合は Debian 761件、Ubuntu 759件、macOS 757件が一致しました。Debian と Ubuntu の arm64、および QEMU の Debian x86-64-v3 は統合テスト117件を通過し、macOS は116件通過と Linux 専用の1件スキップでした。Linux の一時アカウントでは最終配布ファイルをログインシェルに登録し、ログアウト後の終了値まで確認しました。GNU の試験群の完全一致は Debian 16/83、Ubuntu 14/86 です。[現在の機能別判定](compatibility/current.tsv) · [GNU グループごとの出力差](compatibility/gnu.tsv) · [全項目の速度](compatibility-2026-11-23-nocasematch/matrix.md)

## Session controls and script execution / 対話操作とスクリプト

With a leading dash in `argv[0]`, Tonari reads the login profile for both a terminal session and a noninteractive `-c` invocation. In a temporary home with `QA_PROFILE=loaded` in `.bash_profile`, macOS Homebrew Bash 5.3.20 reported an unset variable for noninteractive `argv[0]=-bash`; both shells read the profile with explicit `--login`. GNU `shell.c` makes the name-only, noninteractive case depend on `NON_INTERACTIVE_LOGIN_SHELLS`. Both recognize the login flag in `shopt`, and `--noprofile` suppresses the file. See `test_login_flags_and_plain_command_startup` and `test_terminal_login_argv0_and_control_d`.

Tonariは起動名が `-bash` などで始まるログインシェルでは、非対話の `-c` でもログインプロファイルを読む。GNU Bashではこの組み合わせだけがビルド設定に依存し、Homebrew 5.3.20では読まなかった。端末からのログイン、明示的な `--login`、`--noprofile` の動作は両方で一致した。

The primary checks for all 61 builtins match on Debian, Ubuntu and macOS. The new checks exercise `bind` with a key assignment and a query, `caller` in nested functions, `enable` through command lookup, `help` through a synopsis and `suspend` through an actual stop and resume. Bash and Tonari also inherited exported functions in all four parent/child combinations. Further cases cover `DEBUG` and function tracing, history expansion, `select` with invalid input and EOF, `time` on pipelines, and bidirectional `coproc` communication followed by `wait`. [Integration suite](../tests/shell.py) · [Feature timings](compatibility-2026-11-23-shell/matrix.md)

ログイン時は `/etc/profile` を先に読み、続いて `~/.bash_profile`、`~/.bash_login`、`~/.profile` の順で最初に読める一つを実行します。引数 `--noprofile` でこれを省略できます。通常の非ログイン対話端末では Bash の rc を読み、非対話の `-c` では設定済みの `BASH_ENV` を読みます。実際の Debian・Ubuntu の標準設定と macOS のログイン設定を一時ホームで比較しました。61件は組み込みごとの代表テスト数です。Readline の個々の操作や Bash の各オプションは別の行で検証しています。[最新の機能別判定](compatibility/current.tsv) · [GNU 試験の差分](compatibility/gnu.tsv)

Compared with `1507031`, 84 more direct checks match on Debian, 83 on Ubuntu and 84 on macOS. All previously matching direct checks still pass. Both the 61 builtin and 22 reserved-word primary cases match on each platform. The 116-case integration suite passed on Debian and Ubuntu arm64, and on a Debian x86-64 QEMU guest. On macOS 115 passed and the Linux distribution-profile case was skipped. The GNU driver totals are 16 golden matches of 83 on Debian and 14 of 86 on Ubuntu. Both job-control drivers ran to completion and still show differences. [GNU observations with examples](compatibility/gnu.tsv)

名前付きリダイレクトの `exec {log}>file` と解放、`varredir_close` の動作、消えた実行ファイルを `checkhash` で再探索するケースも実行しました。Ubuntu の `shopt` は59項目中12件が動作まで一致し、8件はインターフェースを確認、2件は差があり、37件は未実装です。GNU のまとまった試験には出力差が残り、全機能互換は未達です。[機能別判定](compatibility/current.tsv)

In disposable Debian and Ubuntu accounts we registered Tonari’s private `bash` entry point as the login shell and entered using `su --pty --login`. The session saw the registered `SHELL`, `$0=-bash`, the user profile and the distro’s `HISTCONTROL=ignoreboth`. An explicit `exit 19` ran `.bash_logout` and returned status 19. [Disposable account test](../tests/compat/login_account.sh)

実ツールでは、macOS の Git でシェル起動後に別プロセスが作ったブランチを Tab 補完して切り替え、Debian の direnv 2.32.1 で移動時の環境変数の適用と解除を確認しました。fzf 0.74.0 はフィルターで選択を固定し、実際の Ctrl-T バインドから空白・日本語入りの一引数が渡ることを Emacs と vi の両モードで照合しました。[Git・direnv の端末テスト](../tests/compat/tool_hooks.py) · [fzf の端末テスト](../tests/compat/fzf_keys.py)

The same macOS release and reference also loaded nvm 0.40.3 and 0.40.5. For each version both shells switched from Node 24.1.0 to 18.13.0 and reported the expected version with `node --version`. We used a temporary home and nvm directory with links to the installed Node versions.

nvm の2バージョンとも一時ホームで読み込み、同じセッションで Node を2回切り替えて確認しました。ログインやツールの端末テストは次のように再実行できます。Git の例ではインストール済みの Bash 補完スクリプトのパスを指定します。

```sh
sh tests/compat/login_account.sh target/dist/linux-arm64/libexec/tonari/bash debian:13
sh tests/compat/login_account.sh target/dist/linux-arm64/libexec/tonari/bash ubuntu:26.04
python3 tests/compat/tool_hooks.py target/release/tonari --git-completion "$git_completion"
python3 tests/compat/tool_hooks.py target/release/tonari --direnv
python3 tests/compat/fzf_keys.py target/release/tonari --fzf fzf
```

## Earlier login checks on 2026-11-23 / ログインシェルの検証

The primary witnesses for `logout`, `history` and `fc` now match on Debian 13, Ubuntu 26.04 and native macOS arm64. Of Ubuntu's 61 builtins, 56 match their primary check. The remaining five absent interfaces are `bind`, `caller`, `enable`, `help` and `suspend`. Direct comparisons cover the distro login path, local variable restoration during completion, arithmetic array subscripts, and shell nesting. The history journal stays under the XDG state directory. The `history` and `fc` checks cover selected file operations, listing and replay. Interactive history event expansion and all Readline bindings still lack full compatibility. [Integration tests](../tests/shell.py) · [Login timings](benchmarks.md#login-profiles)

ログイン時の `/etc/profile` とユーザープロファイルの順序、通常の `-c` での `BASH_ENV`、Ctrl-D による終了処理を検証しました。Debian と Ubuntu は各103件の統合テストを通過し、macOS はディストリビューション固有の1件を除く102件を通過しました。macOS での初回の並列実行では、参照 Bash の Ctrl-C トラップと、前景パイプラインの再開後に Ctrl-C を送る二つのテストがタイムアウトしました。全体を再実行して通過した結果を記録しています。`history` と `fc` の代表ケースは一致し、`bind` など五つの組み込み、`DEBUG` トラップや関数のエクスポートには差が残ります。[互換性一覧](compatibility/current.tsv)

The current direct audit adds 43 matching names on each platform against `f3f5539`. Every previously matching direct check still passes. GNU golden matches remain 16 of 83 groups on Debian and 14 of 86 on Ubuntu. Both `run-jobs` drivers finished. [Current inventory](compatibility/current.tsv) · [GNU observations](compatibility/gnu.tsv)

直前の版と比べて、各環境で43項目の直接比較が新たに一致しました。GNU の回帰試験は両環境とも Tonari のタイムアウトが0件でした。GNU のグループごとの出力差や判定不能の件数は下の表に記載しています。

## Earlier checks on 2026-11-23 / 同日のログイン対応前の結果

The primary checks for 53 of Ubuntu's 61 Bash builtins match on stdout, stderr and exit status. The eight missing builtins are `bind`, `caller`, `enable`, `fc`, `help`, `history`, `logout` and `suspend`. Of the 59 Ubuntu `shopt` names, 11 match their behavior check, three accept the interface and 45 are missing. The `DEBUG` trap, exported shell functions and loading the full Debian bash-completion setup remain open compatibility issues. [Current feature inventory](compatibility/current.tsv)

In each of the three environments, 36 direct checks that failed or lacked an interface at commit `835304b` now match. All previously matching direct checks still pass. Changes include associative keys, read-only bindings, parameter case conversions, `ERR` and `RETURN` traps, and background job ownership. The integration suite exercises 94 cases on each platform, including a hangup on a controlling terminal. Against the November 22 snapshot, the cumulative gains are 162 direct checks on Debian, 161 on Ubuntu and 156 on macOS. The inventory covers 1,554 distinct names, including two explicit UTF-8 contracts. Some names exercise the same behavior. [Changed observations](compatibility/changes.tsv) · [Release measurements](benchmarks.md#2026-11-23-compatibility)

Ubuntu の Bash の組み込み61個のうち、53個の代表ケースで出力と終了値が一致しました。`history`、`fc`、`bind` など8個が未実装です。直前の版で差があった直接比較のうち、各環境で36項目が新たに一致し、以前通ったものはすべて通っています。94件の統合テストでは、空白や絵文字を含む連想配列のキー、読み取り専用変数への書き込み失敗後の再開位置、端末終了時に `disown -h` で保護されたジョブの生存も確認しました。`DEBUG`、関数のエクスポート、Debian の bash-completion 一式の読み込みには引き続き差があります。[機能別結果](compatibility/current.tsv) · [修正後の速度](benchmarks.md#2026-11-23-compatibility)

## GNU regression results on 2026-11-23 / 修正後の GNU 回帰試験

| Platform | Groups | Golden match | Different | Bash control inconclusive | Tonari timeout | Separate exported-function probe |
|---|---:|---:|---:|---:|---:|---:|
| Debian 13 | 83 | 16 | 63 | 3 | 0 | 1 |
| Ubuntu 26.04 | 86 | 14 | 64 | 7 | 0 | 1 |

Both distributions gained `run-nquote1`, which exercises quoted and unquoted control characters. All three extended-glob drivers match on Debian. Two match on Ubuntu, where `run-extglob` reports a difference in the width of `shopt` output. A separate path filter also distinguishes the references. With `extglob` enabled, `GLOBIGNORE='+([^[:alnum:]])'` excludes `./++` from `./*` on Bash 5.2 and retains it on Bash 5.3. Tonari follows 5.2 in this case. The job-control driver finishes on both distributions and still reports output differences. [GNU driver results and first differences](compatibility/gnu.tsv)

引用の有無と制御文字の扱いを調べる `run-nquote1` が両環境で新たに一致しました。ジョブ制御のグループは両環境で最後まで走りましたが、出力差が残っています。個別テストで確認した `GLOBIGNORE` の挙動は Debian と Ubuntu の Bash でも異なり、句読点だけのファイル `./++` を対象とする例では Debian の Bash 5.2 に合わせました。表の「判定不能」は配布版 Bash 自身の結果を正解ファイルと照合できなかったグループです。[GNU の実測結果](compatibility/gnu.tsv)

<a id="intentional-differences"></a>

## Intentional differences / Tonari が採用する動作

In an interactive PTY with a `sample` command and no failure handler, entering `sapmle -- "two words"` yields the original lookup error and status 127 in GNU Bash 5.3.20 and Tonari. Tonari additionally offers `sample -- "two words"` in the next empty editor buffer. Right accepts it for editing, and Enter alone dismisses it. This extension preserves the submitted arguments, history and script behavior. With GNU Readline’s `visible-stats on`, Bash marks executable filenames with `*`; Tonari enables display marks by default and also labels command-name candidates from functions and builtins. Registered literal words retain their original spelling. [PTY witnesses](../tests/shell.py) · [Timing](benchmarks.md#completion-display-correction)

対話入力の `sapmle -- "two words"` に対し、GNU Bash 5.3.20 と Tonari は元の診断と終了値 127 を返す。Tonari は次の空のプロンプトから → で実行可能な `sample` への訂正を取り込める。GNU Readline の `visible-stats on` で実行ファイルに付く `*` を Tonari の一覧では既定で表示し、関数や組み込みのコマンド名にも付ける。どちらの拡張でも実行には利用者の確定操作が必要。

Bash defines the expected syntax and tool-facing behavior for supported scripts. Tonari defines its UTF-8 text contract and can support inputs beyond Bash's capabilities. Record a concrete input, the reference outputs and the reason for a deliberate difference. Test extensions against Tonari's promised result. The matrix marks a verified intentional difference with ◎ and a violated Tonari contract with !. A new reference result is flagged for review. The release gate checks the Tonari result and keeps parity and speed counts specific to comparable behavior. [Shell tests](../tests/shell.py)

Bash 互換の基準は、対応するスクリプトとツールが期待する構文・動作です。Tonari の仕様を壊す Bash の不具合は再現せず、Bash が扱えない入力でも Tonari の仕様で正しく扱えるものはサポートします。意図した差には再現例と採用理由を残します。機能の未実装やバージョン間の仕様差は別途記録します。一覧の ◎ は Tonari の期待値を実測して確認した差、! は Tonari 自身の仕様違反です。参照先が未知の結果を返した場合も再確認できるように記録します。

Agreement with Bash is one observation. Check whether the arguments, data, status and side effects satisfy the intended behavior, including cases that both shells fail. A confirmed Bash defect or a clearly incorrect result warrants a Tonari fix even when that creates a visible difference. Record the smallest witness, its rationale and a regression test. 同じ誤動作を再現していた場合や、挙動が明らかにおかしい場合は Tonari を修正し、その結果生じる Bash との差を許容します。[Project rule](../AGENTS.md#intentional-differences-from-bash) · [Joint failure review](compatibility/external-shell/shared-failures.md)

| Input / 入力 | Reference Bash / 参照結果 | Tonari / 採用する動作 |
|---|---|---|
| `exec 8>&1 1>&-; v=${ printf "%s" ok; }; printf '<%s>' "$v" >&8` | GNU Bash 5.3.20 exits 1 when duplicating the capture file onto the closed stdout. | Prints `<ok>` on fd 8 and leaves fd 1 closed. The substitution establishes its own output and restores the caller’s descriptor state. 標準出力を閉じて起動しても置換結果を取得でき、終了後は閉じた状態に戻ります。 [Regression](../tests/shell.py) |
| `declare -A H; H[$'a\'b']=1; echo "${H[$'a\'b']}"` | GNU Bash 5.3.20 fails with status 1 (`bad substitution: no closing '}'`), mis-tracking the escaped quote inside `$'...'`. | Prints `1` (status 0). ANSI-C escapes inside associative subscripts stay balanced. 連想配列の添字内にある `$'...'` のエスケープ引用符を正しく解釈して値を返します。 [Regression](../tests/shell.py) |
| `echo() { echo "func-echo"; }; echo` | GNU Bash 5.3.20 on macOS arm64 crashes with `SIGSEGV` (signal 11) on unbounded function recursion. | Exits 1 with `shell evaluation stack budget exhausted` without crashing. 無限再帰関数でもセグメンテーション違反で異常終了せず、評価スタック上限で安全に停止します。 [Regression](../tests/shell.py) |
| `LC_ALL=tr_TR.UTF-8; var=i; echo "${var^}" "${var^^}"` (macOS) | GNU Bash 5.3.20 on macOS prints `I I` because macOS libc `towupper` omits the Turkish dotted-i mapping. | Prints `İ İ` via Unicode `SpecialCasing` Turkic rules, matching Tonari’s `tr_TR.UTF-8` `nocasematch` behavior. トルコ語ロケールの `i`→`İ` 変換を Unicode 仕様どおりに維持します。 [Regression](../tests/shell.py) |
| `LC_ALL=C; printf '%S\n' 'AAAA'; printf '%lS\n' 'AB'` (macOS) | GNU Bash 5.3.20 on macOS under single-byte locales (`LC_ALL=C`) passes a narrow `char *` to libc `%S`/`%lS` (`wchar_t *`), causing out-of-bounds wide-string reads and failing with status 1 (`Illegal byte sequence`). Under UTF-8 locales Bash selects a separate path and succeeds. | Prints `AAAA` and `AB` (status 0) safely from UTF-8 scalar strings in all locales without undefined behavior. 単一バイトの `LC_ALL=C` 下で狭文字列を `wchar_t *` として誤読する未定義動作を避け、どのロケールでも UTF-8 文字列として安全に整形します。 [Regression](../tests/shell.py) |
| `set -u; a=abc; echo "${a[0]}"; echo "${#a[0]}"` | GNU Bash 5.3.20 prints `abc` then aborts with `a[0]: unbound variable` on `${#a[0]}` for an ordinary scalar. | Prints `abc` and `3` consistently. 通常スカラの要素 0 の参照と長さ取得を整合させます。 [Regression](../tests/shell.py) |
| `trap "echo got-chld" CHLD; wait; echo "a=$(echo hi)"` | GNU Bash 5.3.20 leaks `this_shell_builtin == wait_builtin` from the preceding `wait` into the next command’s word expansion, prematurely firing `SIGCHLD` mid-expansion (`got-chld` before `a=hi`), whereas `true; echo "a=$(echo hi)"` and a second `echo "b=$(echo hi)"` print `a=hi` before `got-chld`. | Consistently dispatches the command-substitution `SIGCHLD` trap after `echo` finishes (`a=hi`, then `got-chld`), regardless of whether `wait` ran immediately beforehand. 直前の `wait` の内部状態を次コマンドの語展開へ漏らさず、通常のコマンド置換と同じ順序で `SIGCHLD` トラップを実行します。 [Regression](../tests/shell.py) |
| `(exit 7) & wait %1; echo "w1=$?"; wait %1; echo "w2=$?"; wait %1; echo "w3=$?"` | GNU Bash 5.3.20 leaves the finished job in the table after the first `wait %1` on the same list (printing `w1=7`, `w2=7`, `w3=127` and failing on the third `wait %1`), whereas separating the first and second `wait %1` by a newline prints `w1=7`, `w2=127`. | Removes the completed job consistently on the first `wait %1` (`w1=7`, `w2=127`, `w3=127`) regardless of `;` vs newline, while retaining PID status for repeated `wait "$pid"`. セミコロンと改行で結果が割れる Bash のジョブ削除遅延を再現せず、初回の `wait %1` で一貫して完了ジョブを回収します（PID 指定の `wait "$pid"` は引き続き再取得できます）。 [Regression](../tests/shell.py) |
| `declare -A a=([x]=first [x]+=second); echo "${a[x]}"` | GNU Bash 5.2.37 and the Homebrew 5.3.20 build print `second`. | `firstsecond`. Append to the existing element even when both assignments are in one initializer. 同じキーへの追記で先行する値を保持します。 |
| POSIX mode, `x=42; x=tmp unset x; echo "${x-unset}"` | Bash 5.2.37 prints `42`. Bash 5.3.20, dash and yash print `unset`. | `unset`. Preserve the effect of the special builtin on the active binding. 明示的に削除した変数を復活させません。 |
| Invoke as `sh` and run `test -t x` or `test -t ''` | Bash 5.2.37 returns 1. Bash 5.3.20 returns 2 with an integer diagnostic. | Status 1 and empty stderr. POSIX specifies false for an invalid file descriptor number. 無効な番号に対する偽という結果を維持します。 [POSIX test](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/test.html) |
| `umask 0124; umask a=,a=u && umask` | Bash 5.2.37 rejects the permission-copy operand. The Homebrew 5.3.20 build prints `0111`. | `0777`. The first clause clears every permission. The second copies the now-empty user permissions. 先行する節を適用した後の権限をコピーします。 [POSIX umask](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/umask.html) · [POSIX chmod](https://pubs.opengroup.org/onlinepubs/9799919799/utilities/chmod.html) |
| macOS `LC_ALL=en_US.UTF-8`, only `a🌱` and `🌱a`, expand `*` | Bash 5.2.37 yields `🌱a`, then `a🌱`. Darwin collates them equally. | `a🌱`, then `🌱a`. Equal collation weights fall back to unsigned UTF-8 byte order. |
| `IFS=' 木'; v='a 木b'; set -- $v` in UTF-8 | macOS 5.2.37 yields `a`, two empty arguments, then `b`. Debian 5.2.37 and Ubuntu 5.3.9 prefix `b` with bytes `9c a8`. | Two arguments, `a` and `b`. Consume the entire UTF-8 separator. 区切り文字を途中で分断しません。 |
| Linux, `touch z A é` in an empty directory, then `LC_ALL=en_US.UTF-8` and `printf '<%s>' *` | Debian and Ubuntu Bash print `<A><é><z>`. | `<A><z><é>`. Linux passes UTF-8 names in byte order in every locale. Scripts using the first match or iterating over all arguments observe this ordering. macOS retains locale collation. Linux の引数順は配布元の照合表に依存しません。 |
| `v=雪🌸` under `LC_ALL=C` | `${#v}` is 7 bytes. `${v:1:1}` yields byte `9b`. | Length 2 and substring `🌸`. Positions in shell text count Unicode scalar values across these locales. 文字単位の長さと切り出しを維持します。 |
| A `printf` command with raw byte `ff` inside single quotes, supplied through `-c`, a file or stdin in the C locale | The command runs and writes `ff`. | Reject the invalid command text with status 2 and a UTF-8 diagnostic. 不正な入力単位を実行しません。 |
| `cat <input.bin \| cat >output.bin` with all 256 byte values | The output file equals the input. | The output file equals the input. UTF-8 validation applies to shell text. パイプやリダイレクトでバイナリをそのまま転送できます。 |

Tonari ships a single native executable with built-in editing. `enable -n echo` and `enable echo` change builtin lookup in a running shell. Loading or unloading native GNU Bash builtin modules through `enable -f/-d` is outside Tonari’s design. `help` prints Tonari’s own descriptions and supports builtin synopses. `enable -f/-d` で GNU Bash の共有ライブラリを読み込む機能は対象外です。組み込みの切り替えと実装済みのキー設定はシェル単体で使えます。

The C locale byte result is expected Bash behavior. The UTF-8 `IFS` example exhibits different outcomes even among the reference builds. Tonari keeps valid text intact in both cases. [Encoding observations](engineering-notes.md)

`LC_ALL=C` でバイトを数えるのは Bash の仕様です。一方、UTF-8 の `IFS` の例では参照実装同士でも結果が分かれます。どちらも Tonari では文字の境界を守る理由があり、その期待値を回帰テストにしています。[開発知見](engineering-notes.md)

## How to read the evidence / 判定の読み方

- Debian 13 arm64 uses Bash 5.2.37. Ubuntu 26.04 arm64 uses Bash 5.3.9 with the GNU 5.3 release test files. macOS arm64 uses Bash 5.2.37 for additional native comparisons. The two Linux runs include the upstream regression groups. The macOS run covers the direct feature and terminal probes.
- Builtins, their short-option usage, reserved words, shell options, signal names, Readline commands and Readline variables come from the reference executable. Manual sections, documented variables, compatibility levels and numbered POSIX-mode rules come from the matching GNU sources. The other rows name concrete language operations, invocation forms, prompt escapes, and terminal workflows. [GNU Bash manual](https://www.gnu.org/software/bash/manual/bash.html) · [GNU Bash releases](https://ftp.gnu.org/gnu/bash/)
- A direct script match requires equal stdout bytes, stderr bytes and exit status after replacing the test directory and executable path with fixed labels. PTY tests check the displayed prompt, captured input/completion fields, terminal process group or returned status. Date and time prompts use the documented display format. Network redirection probes check received bytes over loopback.
- Each GNU driver runs once against the distribution shell and once against Tonari using the same executable pathname, fixtures, locale and controlling terminal. A golden match requires a successful driver, a nonempty sequence of successful direct golden-file comparisons, and no reported skips on either side. A failing, skipped or unobservable control remains inconclusive. The ordinary exported-function behavior has its own direct probe. The aggregate, profiling and exported-function drivers are outside the golden totals.
- A matching observation applies to the named case. A working `trap EXIT` can coexist with a failing `trap DEBUG`. Each named Readline command is queried independently. Some names share a command-list or key-lookup witness. A rejected `--posix` leaves the manual’s numbered POSIX rules blocked at entry. A counted name can share a witness with other names. The 132 manual sections form an index. These dependencies make a single percentage a poor measure of how much of Bash works. Unicode tests cover the project's UTF-8 contract. Combinations of features, external plugins, other CPUs and WSL2 require their own evidence.
- 直接の比較では標準出力、標準エラー、終了値を照合します。対話機能は疑似端末から実際にキーを送り、補完コールバックの値や前景プロセスグループも調べます。GNU の回帰テストは配布版 Bash 自身でも実行します。正解ファイルと照合できなかったグループには「判定不能」と明記しました。
- 組み込みやオプションの一致はその検証例が通ったという意味です。たとえば `trap EXIT` が通っても `trap DEBUG` には動作差があります。Readline の各キー操作で、割り当ての照会と実行時の編集動作を区別します。件数には別名や同じ操作を参照する項目も含まれ、全組み合わせを網羅するものではありません。

## What the timing measures / 速度の測り方

Each candidate measurement checks its result again. Changed observations have a visible error and no timing credit. Each shell uses a newly prepared directory and clean environment. In the default run the harness alternates shell order, discards two warmups and uses 15 samples per executable, or seven for GNU drivers. Median and nearest-rank p95 are stored in nanoseconds. Both binaries are staged on the same filesystem. [Feature benchmark](../tests/compat/bench.py)

- **Whole** measures launching the shell, running the case, consuming its output and waiting for termination. PTY and GNU rows time a complete checked dialogue or upstream driver, including its helpers. Fixture creation and copying the GNU tree happen outside the driver timer.
- **Started** measures canonical `-c` cases from a readiness handshake to exit. This includes waking the shell, running the case, reading its output and reaping it. Each sample must still produce the original bytes and status. A numeric ratio of 0.50 means Tonari took half the Bash time. The upper target uses the exact fraction 2/3 before rounding.
- Short one-shot measurements include fixed launcher and scheduler costs. Probes containing `sleep`, a PTY exchange, file creation or an external utility include that wall time. For per-operation throughput, the script suite repeats work in one shell and verifies the result. The editor suite measures keys to visible PTY output and checks the completed line or displayed candidates. [Script workloads](../tools/bench_scripts.py) · [Keyboard workloads](../tools/bench_completion.py)
- 所要時間は Tonari÷Bash です。毎回結果を照合し、起動込みと起動済みを分けます。後者にも同期・出力回収・終了待ちの時間が入ります。入力1文字の遅延は専用の端末ベンチ、展開やループは反復スクリプトでも確認します。外部プログラムや意図的な待ち時間を含む項目も実測値を残します。未実装・動作不一致の項目は互換動作の速度を算出できるまで一覧にその状態を表示します。

## Reproduce on Linux / Linux での再現

Build a Linux Tonari release for the machine running Docker. The image below supplies the distribution's Bash, locales, GNU files and its four test helpers. Set `linux_binary` to the absolute path of the Linux executable. Build each fixture once and run the two distributions sequentially. The container init process reaps children from background and disown tests throughout the timing run. Without it the cgroup can exhaust its PID allowance and even the reference shell can fail to fork. The benchmark record identifies the exact release binaries used for the published measurements. [Release build instructions](benchmarks.md)

```sh
linux_binary=/absolute/path/to/linux/tonari
run_lane() {
    label=$1 base=$2 version=$3 digest=$4
    fixture=$(mktemp -d)
    curl -fL "https://ftp.gnu.org/gnu/bash/bash-$version.tar.gz" -o "$fixture/bash-src.tar.gz" &&
    docker build -f tests/compat/Dockerfile --build-arg BASE="$base" \
        --build-arg GNU_SHA256="$digest" -t "tonari-audit-$label" "$fixture" &&
    docker run --rm --init --network none --pids-limit 128 --tmpfs /tmp:exec,mode=1777,size=384m \
        -v "$PWD:/repo:ro" -v "$linux_binary:/tonari:ro" "tonari-audit-$label" --correctness-only > "$label.audit.json"
}
run_lane debian debian:trixie-slim 5.2.37 9599b22ecd1d5787ad7d3b7bf0c59f312b3396d1e281175dd1f8a4014da621ff
run_lane ubuntu ubuntu:26.04 5.3 0d5cd86965f869a26cf64f4b71be7b96f90a3ba8b3d74e27e8e9d9d5550f31ba
```

On macOS use a native modern Bash and the unpacked GNU source tree matching its feature release.

```sh
python3 tests/compat/audit.py --bash "$reference_bash" --tonari target/release/tonari \
    --source "$gnu_source" > audit-mac.json
python3 tests/compat/bench.py --bash "$reference_bash" --tonari target/release/tonari \
    --audit audit-mac.json > mac.json
```

To time a verified build, mount its saved JSON into the same fixture and pass `--reuse-audit`. The benchmark compares the SHA-256 of both staged executables with the audit and checks each sample against its recorded result.

バックグラウンドジョブを繰り返し実行するため、コンテナは `--init` で起動して親を離れた子プロセスを回収します。修正中は上の `--correctness-only` で機能を再確認します。速度を計測する段階で同じ実行ファイルと結果ファイルを指定します。計測器がどちらかの実行ファイルの変更を検出すると、速度の集計を始める前に終了します。

```sh
label=debian
docker run --rm --init --network none --pids-limit 128 --tmpfs /tmp:exec,mode=1777,size=384m \
    -v "$PWD:/repo:ro" -v "$linux_binary:/tonari:ro" -v "$PWD/$label.audit.json:/checked.json:ro" \
    "tonari-audit-$label" --reuse-audit /checked.json > "$label.json"
```

## Check a release / リリース時の検証

```sh
python3 tests/compat/changes.py --baseline docs/compatibility --inventory current.tsv --gnu gnu.tsv \
    Debian=debian.audit.json Ubuntu=ubuntu.audit.json macOS=audit-mac.json > changes.tsv
python3 tests/compat/report.py --compare docs/compatibility-2026-11-23 \
    Debian=debian.json Ubuntu=ubuntu.json macOS=mac.json
python3 tests/compat/report.py --require-target --require-complete \
    Debian=debian.json Ubuntu=ubuntu.json macOS=mac.json
python3 tests/compat/report.py --output new-report \
    Debian=debian.json Ubuntu=ubuntu.json macOS=mac.json
python3 tools/bench_scripts.py target/release/tonari --bash "$reference_bash" --require-target
python3 tools/bench.py target/release/tonari --bash "$reference_bash" --require-target
python3 tools/bench_completion.py target/release/tonari --bash "$reference_bash" --listing --require-target
```

The comparison exits nonzero if a name disappears, a matching observation or timing is lost, or a previously qualifying median crosses 2/3. The optional `--require-target` check reports the strict 2/3 ratio for every matching feature. For short operations and common OS waits, apply the parity criterion to the reported times. [Performance target](benchmarks.md#performance-target) The completeness check also fails on missing or unverified behavior. Review disputed timings with more runs on the same hardware before updating a snapshot. The `--output` operation writes a new matrix and platform TSVs.

比較ゲートは、一覧から消えた項目、以前通った動作の不一致、計測の消失、以前達成していた上限の超過を終了コードで通知します。`--require-target` は 2/3 を超えた項目をすべて報告します。短い処理や共通の OS 待ちは、実測時間から同等かどうかを判断します。`--require-complete` は未確認・未実装・動作差をすべて検出します。更新時には結果を見比べ、境界付近では同じ機械で回数を増やして確認します。

### R2 parser and expansion boundaries / パーサと展開の境界

* A rejected arithmetic write returns failure. For an array of three elements, assigning 1 at index -4 leaves the array intact. Tonari returns 1 and Bash 5.3.20 returns 0. 3 個の要素に対する範囲外の負の添字への書き込みは失敗ステータスになります。
* In `set -- a b; IFS=; printf '<%s>' "$@${IFS:=:}"`, Tonari prints `<a><b:>`. Bash 5.3.20 prints `<a b:>`. Tonari preserves the individual quoted positional arguments while a subsequent expansion changes IFS. 後続の展開が IFS を変更しても、引用した位置引数の境界を維持します。
* Dollar-single-quoted surrogate and out-of-range Unicode escapes retain their spelling. For example, `$'\ud800'` passes the six ASCII characters to the command. Bash 5.3.20 emits bytes ED A0 80. Later commands execute in both shells. 有効な Unicode スカラー値でないエスケープは綴りを保って後続処理を続けます。
* After a syntax error inside an array initializer, Tonari discards through the end of the enclosing compound command. If the array is invalid on one line of an `if` and the following line says `echo early`, Tonari skips that command and resumes after `fi`. Bash 5.3.20 can run `echo early` outside the conditional and stop at `fi`. 配列初期化子のエラーでは、閉じていない複合コマンドの本体を実行しません。
* Pretty printing preserves top-level input boundaries and layout-sensitive constructs, including array initializers, case arms and here-documents. For simple conditions it joins `then` or `do` to the preceding line. シェルが読み込む単位とヒアドキュメントなどのレイアウトを優先する整形です。

Tonari bounds name-reference chains at 32 lookup steps. At the limit it reports a proven cycle separately from a depth limit on a finite chain. Both cases leave the referenced binding unchanged.

名前参照は最大 32 段で探索を打ち切る。循環を確認できた場合と、有限の長い参照で上限に達した場合で診断を分け、どちらも参照先を変更しない。

When an interactive `exec ./missing-program 2>"$other_pty"` fails, the shell still owns its original controlling terminal. Tonari keeps job control active, so `shopt -qo monitor` returns 0. GNU Bash 5.3.20 disables it in this case. The regression uses two private pseudo-terminals and also checks the foreground group after the shell exits. [Terminal ownership regression](../tests/shell.py)

対話中の `exec` が失敗し、そのコマンドの標準エラーを別の端末に向けていた場合でも、実際の制御端末は元のままである。Tonari はジョブ制御を維持する。GNU Bash 5.3.20 ではこの条件で無効になる。


## Commenting a pasted draft / 貼り付けた入力のコメント化

With the default comment prefix, Meta-# submits each physical line of a bracketed paste as a comment. Pasting two assignments on separate lines and pressing Meta-# leaves both variables unchanged. GNU Bash 5.3.20 with Readline comments the first line and executes the second assignment. Tonari applies the requested editing operation to the whole draft.

ブラケットペーストした複数行で Meta-# を押すと、各行をコメントとして確定する。代入を2行貼った試験では、GNU Bash 5.3.20 は2行目を実行した。Tonari では次のプロンプトでも元の変数値を読める。[PTY regression](../tests/shell.py)


A backslash followed by a physical newline inside double quotes continues a shell word. When both `foldgood` and a filename containing a newline after `fold` exist, completing `fold` plus that continuation and `go` selects `foldgood`. In the tested GNU Bash 5.3.20 session the filename helper retained the newline and selected the other file. Tonari keeps the original bytes when passing the input to a programmable completion callback. Vi replacement and case changes operate on whole grapheme clusters, including decomposed accents.

二重引用符内でバックスラッシュに続く実改行は行継続になる。通常のファイル名補完と `complete -f` ではシェルで実行したときの単語に合わせ、補完関数には元の入力を渡す。vi 編集では結合文字を含む1書記素を置換・大文字小文字変換の単位とする。[Completion](../src/complete.rs) · [Vi editing](../src/editor/vi.rs)


In the C locale, `select` accepts a leading vertical tab in a decimal selection and preserves the input in `REPLY`. A trailing carriage return is accepted by Tonari and GNU Bash 5.3.20. GNU Bash 5.2.21 treats that reply as an invalid selection. A full-width space or nonbreaking space makes the selection invalid on all three.

C ロケールの `select` は先頭の垂直タブを許し、元の入力を `REPLY` に保存する。末尾の CR は Tonari と GNU Bash 5.3.20 で有効、GNU Bash 5.2.21 では無効だった。全角空白とノーブレークスペースはどれも無効になる。[Selection tests](../tests/shell.py)

# Learning from ksh93 / ksh93 に学ぶ

2026-12-18 · [English](#english) · [日本語](#ja) · [Sources / 資料](#sources)

## English

David Korn's [1993 technical memo, Performance][memo] puts process creation first.
It also identifies buffered I/O, variable access and work moved into parsing.
The common question is **when does the shell really have to do this work again?**

Consider `v=$(a=first; a=last; printf '%s' "$a")`. The caller needs the output and
status. It must keep its own `a`. Tonari now handles this case with a private
table of borrowed values and a buffer. If an unsupported command follows, it
can discard the private results and start over in a child. This is safe only
before any externally visible effect. The [earlier measurements][results]
cover this design and its limits. No new timings were taken for this review.

### Where ksh93 goes further

1. **Continue at the operation that needs isolation.** [`sh_subshell`][sub]
   sets up a virtual environment. [`sh_assignok`][save] finds the owner of a
   binding and arranges to preserve state before changes. [`sh_subfork`][fork]
   can fork *during* evaluation. The parent jumps back to its restoration
   point and the child continues. This avoids replaying earlier commands.
   A plain map keyed by variable name would miss nested scopes and array
   members. See the [December 17 fix][nested] and [regression tests][tests].
2. **Defer the cost of saving the directory.** The [93u+ implementation][u]
   can reuse an enclosing saved directory or open one. [93v-][v] duplicates
   the directory descriptor on entry. With `openat` support, [current dev][cwd]
   and [the 1.0 branch][stable] share it until a directory change, with
   ownership managed by [`sh_pwdupdate`][update]. [The maintainer's comparison][pwd]
   explains why eager duplication helped one workload and hurt another.
   [`cd`][cd] still checks whether it can return safely and can force a fork.
   This technique changes process-wide cwd. Tonari's workers also use relative
   paths. A future experiment should pass a directory handle to operations that
   can use it and fall back before any observable change.
3. **Keep capture private until a real stream is needed.** A normal substitution
   starts with [`sftmp(PIPE_BUF)`][tmp]. [SFIO][sftmp] can turn the memory stream
   into a file. Child output may require a [pipe and an EOF wait][pipe].
   Spilling and waiting for descendants solve different problems. Check
   stdout aliases, closed descriptors and background writers before replacing
   a pipe. Tonari's [descriptor regression][regression] demonstrates why.
4. **Reuse individual arguments.** [`qscan`][parse] prepares fixed argv and
   [`sh_argbuild`][args] returns it directly when scanning is unnecessary.
   [Loop entry][loop] requests optimization on the first pass. For eligible
   single-field arguments, [`sh_macexpand`][expand] retains the expansion.
   [`nv_optimize`][invalidate] associates dependent slots with the variable.
   A write clears them. Loop cleanup detaches the hooks. This can keep a
   constant argument while its neighbor changes. See earlier fixes for [namerefs][refs]
   and [dynamic getters][getters].
5. **Separate syntax, lookup and value.** [Literal arithmetic][arith] can
   be prepared during parsing and [evaluated on a small stack][stack].
   The [eight-entry name cache][names] checks the dictionary, namespace and
   lookup flags. Finding the same binding does not imply an unchanged value.
   [`shcomp`][shcomp] serializes a parse tree. [Loading it][restore] still
   prepares arithmetic. None of these techniques requires a JIT.

### Follow-up in Tonari

2026-12-18 · [Further trials](benchmarks.md#korn-continuations).
[Virtual subshells][sub] informed captured directory queries and direct
file tests. [Argument reuse][expand] led to rebuilding joined arguments
in place. [Fixed-length regex repetition][fixed] suggested emitting
successive reachable ends directly even with a wildcard continuation.
[Tracked aliases][path] would miss a newly installed earlier command
if a captured query populated the parent's hash.

2026-12-18 · [Implementation and measurements](benchmarks.md#korn-arguments).
Tonari now prepares mixed arguments, rechecks live scalar values and
keeps unchanged long fields. It also matches equal-width literal runs
directly, including backwards for suffix removal. These changes require
no write hooks or persistent caches. Directory isolation remains open.

- **Mixed arguments first.** [`LoopProgram`][tonloop] begins preparing on
  visit three. [`PreparedCommand`][tonprep] already refreshes simple parameters.
  Consider `printf '%s/%s\n' "${root%/}" "$file"` with a stable root and
  changing file. Reuse only a proven single-field transformation. Test
  reassignment, local shadowing, a nameref changing target, DEBUG and empty
  values. First compare the cost of checking the input with recomputing it.
  Avoid a global hook on every variable write.
- **Classify effects before expanding virtual execution.** A binding, a
  captured byte sequence, an open file description and process cwd have
  different owners. For `(cd src && test -f main.rs)`, preserve CDPATH,
  logical paths, symlinks, permissions, diagnostic output and renamed
  parents. A string prefix alone cannot model cd. Keep a child when unsure.
- **Preserve input ownership.** [`read`][read] selects stream sharing based on
  redirection and uses record or reserve operations. [SFIO reads][sfrd]
  distinguish shared streams and public offsets. The earlier shared-offset
  witness in [our notes][results] rules out retaining unread bytes across
  arbitrary commands. Keep Tonari's per-command length prediction.
- **Inspect causes before comparing elapsed time again.** [Build defaults][opts]
  enable loop optimization and statistics. [`.sh.stats`][stats] distinguishes
  argument expansion attempts and hits, variable opens and hits, command
  substitutions, subshells, forks, spawns and PATH searches. Counters have
  different call sites. An expansion attempt may itself hit the cache.
  Check availability on each build and account for the observation command.
  Never infer a fork count from the number of parentheses.

<a id="ja"></a>
## 日本語

David Korn は[1993 年の技術メモの性能の章][memo]で、プロセス生成を減らすことを
筆頭に挙げている。入出力、変数参照、構文解析にも共通する問いがある。
**次に同じ場所を通るとき、本当にもう一度必要な処理は何か。**

例えば `v=$(a=first; a=last; printf '%s' "$a")` で呼び出し元が必要とするのは
出力と終了値で、親の `a` はそのまま残したい。Tonari は構文木から値を借りた
一時変数表と出力バッファで処理する。未対応の操作があれば、外に影響を与える前に
表と出力を捨てて子で最初からやり直す。[前回の計測][results]にはこの方式の限界も
残した。今回は文献とソースの調査に限定した。

### ksh93 の仕組み

1. **隔離が必要になった地点から子で続ける。** [`sh_subshell`][sub] が仮想環境を
   作り、[`sh_assignok`][save] が変数の所属先を探して変更前の状態を保存する。
   途中で [`sh_subfork`][fork] を呼ぶと、親は復元地点に戻り、子はその続きから
   実行する。先に実行したコマンドを繰り返さずに済む。変数名だけで保存すると、
   入れ子のスコープや配列要素を取り違える。[12 月 17 日の修正][nested]と
   [回帰試験][tests]にその難しさが表れている。
2. **作業ディレクトリの保存を必要なときまで遅らせる。** [93u+][u] は外側の保存済み
   記述子を再利用するか、新しく開く。[93v-][v] は入口で記述子を複製する。
   [現行 dev][cwd] と [1.0 保守版][stable] の `openat` 対応環境では、変更まで
   記述子を共有し、[`sh_pwdupdate`][update] で管理する。[変更記録][pwd]には
   一律の複製で別の処理が遅くなった経緯がある。[`cd`][cd] は元に戻れるか確認し、
   必要なら子を作る。Tonari では他スレッドも相対パスを扱うため、親の cwd を
   一時変更する方式には注意が要る。
3. **出力の保存と終了待ちを分ける。** 通常のコマンド置換は [`sftmp(PIPE_BUF)`][tmp]
   で始まり、[SFIO][sftmp] はメモリ上の出力を必要に応じてファイルに移せる。
   子の出力には[パイプと EOF 待ち][pipe]が必要な場合がある。バッファだけでは
   子孫の書き込み終了を判定できない。閉じた記述子や標準出力への別名も
   [Tonari の回帰試験][regression]で確認する。
4. **引数ごとに展開結果を再利用する。** 固定の引数列は [`qscan`][parse] で準備し、
   [`sh_argbuild`][args] から直接返す。変数を含む場合も、[ループの初回][loop]に
   [`sh_macexpand`][expand] が条件を満たす 1 フィールドの結果を保持する。
   [`nv_optimize`][invalidate] は変数に依存する展開結果を登録し、書き換え時に
   無効化する。ループを離れると登録を解除する。隣の引数が毎回変わっても、
   変わらない部分を再利用できる。[参照変数][refs]や[動的な取得処理][getters]では
   判定を誤った修正例がある。
5. **式と参照先と値を区別する。** [固定の算術式][arith]は解析時に準備し、
   [小さなスタック][stack]で評価できる。[変数探索の 8 枠][names]は辞書や名前空間、
   探索条件を確認する。同じ変数でも値は変わり得る。[`shcomp`][shcomp] が
   保存するのは構文木で、[読込時][restore]にも算術式の準備がある。JIT は不要。

### Tonari での追試

2026-12-18 · [追加の計測](benchmarks.md#korn-continuations)。
[仮想サブシェル][sub]を参考に置換内の pwd と直下のファイル判定を、
[引数の再利用][expand]を参考に変数を連結する引数の更新を改善した。
[固定長の反復][fixed]は後続にワイルドカードがあっても終端を順に列挙できる。
[コマンド位置の記憶][path]を置換から親に広げると、PATH の前方に追加した
実行ファイルを見落とすため見送った。

2026-12-18 · [採用した実装と計測結果](benchmarks.md#korn-arguments)。
固定・可変の混在する引数を準備し、変数の現在値を確認して長い同一引数を
再利用するようにした。固定長リテラルの反復も直接照合し、末尾削除では
逆向きにたどる。書き込みフックや永続キャッシュは不要。cd の隔離は今後の課題。

- **固定部分と可変部分の混在。** [`LoopProgram`][tonloop] は 3 回目から準備し、
  [`PreparedCommand`][tonprep] は単純な変数引数を更新できる。次は
  `printf '%s/%s\n' "${root%/}" "$file"` のように、変わらない引数に加工がある例。
  まず 1 フィールドと確定する範囲に限る。変数の再代入、ローカル変数による隠蔽、
  参照先の変更、DEBUG、空文字を確認する。全変数の書き込みに処理を足す前に、
  入力の確認が再計算より安いかを確かめる。
- **サブシェルの副作用。** 変数、出力、開いたファイル、作業ディレクトリは
  影響範囲が違う。`(cd src && test -f main.rs)` を扱うなら、ディレクトリ記述子を
  渡せる操作から検討する。CDPATH、論理パス、リンク、権限、診断、親の改名が
  あるため、単純なパス連結では足りない。保証できない場合は子を使う。
- **入力の所有者。** [`read`][read] はリダイレクトに応じて共有設定を選び、
  [SFIO][sfrd] は共有と外部から観察できる位置を区別する。前回の[共有位置の確認][results]
  を踏まえ、任意のコマンドを挟む場合は行長だけを予測する方針を保つ。
- **測定を再開する際は原因から確認する。** [標準のビルド設定][opts]にはループ最適化と
  統計がある。[`.sh.stats`][stats] は引数展開、変数探索、各キャッシュのヒット、
  コマンド置換、サブシェル、fork、spawn、PATH 探索を別々に数える。展開の試行には
  ヒットも含まれる。ビルドごとの有効性と観察用コマンドの影響を確認する。
  丸括弧の数から fork 数を推定しない。

<a id="sources"></a>
## Sources / 資料

### Source snapshots / 確認したソース

The latest published [release](https://github.com/ksh93/ksh/releases/tag/v1.0.10)
on the review date was 1.0.10. The two branch heads below are newer.
A source default does not establish the configuration of an installed binary.

調査時点の最新リリースは 1.0.10。下の保守・開発ブランチには未リリースの変更がある。
ソースの標準設定と配布バイナリの実際の設定は区別する。

| Source | Focus / 確認点 |
|---|---|
| [Apple](https://github.com/apple-oss-distributions/ksh/tree/7d9d7212ad7a573bf03b0e53ae32a8807a586ad3/ksh/src/cmd/ksh93) | [Virtual execution](https://github.com/apple-oss-distributions/ksh/blob/7d9d7212ad7a573bf03b0e53ae32a8807a586ad3/ksh/src/cmd/ksh93/sh/subshell.c#L179), [build settings](https://github.com/apple-oss-distributions/ksh/blob/7d9d7212ad7a573bf03b0e53ae32a8807a586ad3/ksh/src/cmd/ksh93/Makefile#L42-L50) / 仮想実行と設定 |
| [AT&T 93u+][u] → [93v-][v] | Saving cwd, descriptor duplication / 作業ディレクトリの保存と複製 |
| [93u+m 1.0.10](https://github.com/ksh93/ksh/blob/f0999ab76dd2e0d977298348ec5c4535a360710d/src/cmd/ksh93/sh/subshell.c#L464) | Earlier timed release / 前回計測した保守版 |
| [1.0 branch][stable] · ef487d3e | [Directory update](https://github.com/ksh93/ksh/commit/ad4b3372aaf82656d6702f828467c2e05823598f), [tracked aliases](https://github.com/ksh93/ksh/commit/1600412982d10c2ab2fb65dddfe67782ecaf83f8), [fixed-length repetition](https://github.com/ksh93/ksh/commit/35e49a59bdffabaab84c3b507fdcff1958eff947) / ディレクトリ管理、PATH、固定長反復 |
| [dev][design] · c7d05538 | [Change history][news], [loop control builtins](https://github.com/ksh93/ksh/commit/2e1e47d6600f9c893daf533e15f3d86b5f2ba83b), [regressions][tests] / 更新履歴、ループ制御の組み込み、回帰例 |

Two further leads from both maintained branches / 両ブランチに共通する調査候補

- [PATH lookup][path] tries a tracked result first and searches again on
  failure. Compare precedence after inserting an earlier executable, relative
  PATH entries after cd and Bash hash settings before adopting any rule.
  キャッシュ先の消失と、先に検索するディレクトリへの追加は異なる。Bash の
  ハッシュ設定、相対 PATH と cd を含めて扱う。
- [Fixed-length repetition][regex] exploits a unique end position per
  repetition count. [Tonari][tonpattern] tracks reachable positions in the
  general case and has a separate single-unit path. Investigate fixed
  multi-character literals, with variable-width alternatives, UTF-8 and
  empty matches as controls. The engines differ, so the upstream timing
  does not predict a Tonari gain. 反復回数ごとに終点が一意なら複数文字の
  固定列も検討できる。可変長の選択肢、UTF-8、空一致を対照にする。

### Reading guide / 文献案内

| Work | Why it matters / 読みどころ |
|---|---|
| David G. Korn, [Introduction to ksh-93][memo], AT&T technical memo 11267-931221-26, 1993 | The author's explanation of performance priorities / 作者自身による性能設計の優先順位 |
| David G. Korn, [ksh, An Extensible High Level Language](https://www.usenix.org/conference/usenix-1994-very-high-level-languages-symposium/ksh-extensible-high-level-language), USENIX VHLL 1994 · [full text](https://www.oilshell.org/archive/ksh-usenix.pdf) | Interpreter overhead, builtins and build scripts including mamold and mamexec / 解釈コストと実用スクリプト |
| David Korn, Charles Northrup, Jeffrey Korn, [The New KornShell](https://www.kornshell.com/doc/lj/index.html), Linux Journal 1996 | A script and its builtin variants, including side effects / 組み込み化の例と副作用 |
| David G. Korn, [Guidelines for writing ksh-93 built-in commands](https://github.com/att/ast/blob/cc1bca276ca82e6d9687af77531420a3a779a5a8/src/cmd/ksh93/builtins.mm), 2012 revision | Interrupts, memory lifetime and the cost of lost process isolation / 割り込み、メモリ解放、隔離の代償 |
| Jeffrey Korn, [Tksh](https://static.usenix.org/publications/library/proceedings/tcl96/full_papers/korn/index.html), USENIX Tcl/Tk 1996 | Uses ksh93 variable hooks to implement Tcl traces. Access can execute code / 変数の読み書き自体が処理を呼び出す実例 |
| David G. Korn and Kiem-Phong Vo, [SFIO](https://citeseerx.ist.psu.edu/document?doi=8014266693afda38a0a177a9b434fedce98eb7de&repid=rep1&type=pdf), Summer USENIX 1991 | Buffer reservations, shared offsets and stream disciplines / バッファの借用、共有位置、ストリームの拡張 |
| Fowler, Korn, North and Vo, [The AT&T AST OpenSource Software Collection](https://www.usenix.org/legacy/publications/library/proceedings/usenix2000/freenix/full_papers/fowler/fowler_html/index.html), USENIX 2000 | Reusable library design, dictionaries and I/O / 辞書や入出力を共通化した設計背景 |
| Fowler, Korn and Vo, [Extended Data Formatting Using Sfio](https://www.usenix.org/legacy/event/usenix2000/general/full_papers/fowler/fowler.pdf), USENIX 2000 | Formatting at the stream boundary / ストリームと書式処理の分担 |
| Greenberg and Blatt, [Executable Formal Semantics for the POSIX Shell](https://cs.pomona.edu/~michael/papers/popl2020_smoosh.pdf), POPL 2020 | Independent semantics comparison including ksh93. Useful for observable effects / ksh93 を含む独立した意味論の比較。性能の証拠には使わない |

The [author's bibliography](https://www.kornshell.com/doc/) lists the
1983 predecessor paper. Only the bibliographic entry was verified here.
This review follows the principal noninteractive execution paths. It is
not a line-by-line audit of every library or interactive feature.

1983 年の前身の論文は書誌のみ確認。今回は非対話実行の主要経路を追った。
ライブラリ全体や対話機能の全行を監査したものではない。

To revisit these revisions in a ksh93/ksh checkout / 上流での確認例

```sh
git show c7d05538:src/cmd/ksh93/sh/name.c | grep -n optimize
git diff v1.0.10 ef487d3e -- src/cmd/ksh93/sh/subshell.c
git log --oneline v1.0.10..c7d05538 -- src/cmd/ksh93/sh/args.c
git show 3d7b7e19
```

[results]: benchmarks.md#korn-mechanisms
[regression]: ../tests/shell.py#L342
[tonloop]: ../src/eval.rs#L1096
[tonprep]: ../src/execute/prepare.rs#L29
[tonpattern]: ../src/pattern/extended.rs#L273
[u]: https://github.com/att/ast/blob/cc1bca276ca82e6d9687af77531420a3a779a5a8/src/cmd/ksh93/sh/subshell.c#L541
[v]: https://github.com/att/ast/blob/2f2b1b8be315df029ce83c2ccc12a16fdcf73f29/src/cmd/ksh93/sh/subshell.c#L565
[stable]: https://github.com/ksh93/ksh/blob/ef487d3e2406de9462c64a1d99a4120e12d14a49/src/cmd/ksh93/sh/subshell.c#L1822
[design]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/DESIGN
[opts]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/SHOPT.sh#L27-L33
[memo]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh.memo#L3165-L3219
[sub]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/subshell.c#L1756
[save]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/subshell.c#L1159
[fork]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/subshell.c#L793
[cwd]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/subshell.c#L1822
[update]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/subshell.c#L1695
[cd]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/bltins/cd_pwd.c#L165
[tmp]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/subshell.c#L1907
[pipe]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/xec.c#L1518
[parse]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/parse.c#L1893
[args]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/args.c#L672
[loop]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/xec.c#L2019
[expand]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/macro.c#L218-L274
[invalidate]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/name.c#L2685-L2810
[arith]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/parse.c#L363
[stack]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/streval.c#L157
[names]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/name.c#L1593
[shcomp]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/shcomp.c
[restore]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/trestore.c#L103
[read]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/bltins/read.c#L351
[stats]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/data/variables.c#L111-L128
[tests]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/tests/subshell.sh
[sftmp]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/lib/libast/sfio/sftmp.c#L247
[sfrd]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/lib/libast/sfio/sfrd.c#L234
[news]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/NEWS
[regex]: https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/lib/libast/regex/regnexec.c#L701
[nested]: https://github.com/ksh93/ksh/commit/814585d2a3ee45ea4d75fc6362537d7aaf6c6024
[pwd]: https://github.com/ksh93/ksh/commit/3d7b7e19746744ad417e3a1e97c53d62e020b910
[refs]: https://github.com/ksh93/ksh/commit/73dea411d32bd8cc4bc0a9e79710a00817b05970
[getters]: https://github.com/ksh93/ksh/commit/12b9b6278c678b5c3f024b5213ad915febb66949
[path]: https://github.com/ksh93/ksh/commit/99771b01b4de37218a2d9a4c8a979535688e7bb0
[fixed]: https://github.com/ksh93/ksh/commit/e8cb05d6d1a58c66f17c2b3a9a12f4b1f9e9c97e

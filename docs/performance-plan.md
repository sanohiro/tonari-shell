# Performance experiments / 高速化の実験計画

2026-12-16 · [Engineering notes / 開発知見](engineering-notes.md) · [Measurements / 実測記録](benchmarks.md)

[初回の実測と判断](benchmarks.md#plan-trials-20261216)。全6段階、7案を試す順に並べた。
優先度・期待度・難度は仮説。4a と 4b は効果の出る操作が違うので別々に判定する。
各案の結果と見送り理由を末尾に追記し、再挑戦するときは前回から何が変わったかを残す。

[First results and decisions](benchmarks.md#plan-trials-20261216). The six stages below cover seven proposals in trial order.
Priority, expected benefit and difficulty are estimates. Evaluate 4a and 4b separately because they help
different operations. Append decisions below, including why a trial was dropped and what changed on a retry.

| 順 / Order | 実験 / Experiment | 優先度 / Priority | 期待度 / Benefit | 難度 / Difficulty | 状態 / Status |
|---|---|---|---|---|---|
| 1 | ピッカーの段階的な展開 / Incremental picker expansion | S | 高 / High | 中 / Medium | 通常 Tab で採用 / Forward Tab |
| 2 | `printf` 書式解析の再利用 / Reuse parsed formats | A | 中 / Medium | 低 / Low | 最大4箇所 / Up to four fields |
| 3 | 起動スクリプトの解析結果の再利用 / Reuse parsed startup scripts | S | 高 / High | 高 / High | 同一シェル内 / In process |
| 4a | 一覧のファイル属性取得を遅らせる / Defer listing metadata | A | 高 / High | 中 / Medium | 採用 / Kept |
| 4b | ファイル属性の一括取得 / Batch metadata reads | B | 中〜高 / Medium–high | 高 / High | macOS 限定 / macOS only |
| 5 | 繰り返し処理の特殊化 / Specialize repeated operations | A | 高 / High | 高 / High | 引数2つ / Parameter pairs |
| 6 | 実操作に合わせた PGO とサイズの再評価 / Retune PGO and recheck size | B | 中 / Medium | 低〜中 / Low–medium | 現状維持 / Stock training |

## 1. ピッカーの段階的な展開 / Incremental picker expansion

2回目の Tab で表示済みの候補をすぐ選べるようにする。範囲外への移動時に候補を追加し、
絞り込みでは一致候補を優先する。確定・取消で残りの仕事を止める。
[2万件のピッカー](benchmarks.md#completion-grid)で、先頭の選択印、末尾への移動、絞り込み、
Esc、Enter 後の実引数まで確かめる。Tab の間にファイルが増減しても表示済みの行と選択を保つ。

Let the second Tab select from the visible preview immediately. Fetch more on navigation, prioritize matches
when filtering and stop pending work on acceptance or cancellation. Extend [the picker test](../tools/bench_picker.py)
to measure the first selection mark, movement to the end, filtering and Esc. Check the final argv and stable
selection when the directory changes between Tabs. Preserve Linux byte order, macOS collation and `-o nosort`.

## 2. printf の書式 / Repeated printf formats

まず1回の呼び出しで同じ書式を複数の引数の組に適用する場合に絞る。
`printf '%s:%04d\n' a 1 b 2` を多数組に増やし、書式の固定部分だけを再利用する。
1組だけの速度、動的な幅・精度、`%b` の `\c`、`%n` の代入、エラー前の出力と終了値も確認する。

Start inside one invocation of [printf](../src/session/printf.rs). Parse the fixed parts once for many argument
groups and keep a single group as a control. Compare output, status and side effects with Bash, including
dynamic width and precision, early termination, assignments and partial output on error. Extend the
[loop workloads](../tools/bench_loop_allocations.py) and compare with the [allocation audit](benchmarks.md#loop-allocation-audit).

## 3. 起動スクリプト / Startup scripts

無改変の bash-completion を使い、読み込み・解析・実行の時間を分ける。解析の比率が大きければ、
zsh の `zcompile` を参考に解析結果だけを保存し、初期化は毎回実行する。ファイル内容、Tonari の版、alias、extglob などの
解析条件が変わったら通常の解析に戻す。[関数の再読込で初回 Tab が遅くなった実験](benchmarks.md#retained-substitutions)
を踏まえ、初回生成・再利用・無効化の各条件でプロンプトと初回 Tab を別々に測る。

Profile reading, parsing and execution of unmodified bash-completion. If parsing is substantial, prototype a
cache of parsed definitions and run initialization on every login. Fall back to parsing when source, shell version
or syntax context changes. Use [loaded login](../tools/bench_loaded_completion.py) to compare cold, warm and
invalidated caches. Check registrations, first prompt, first Tab, actual arguments and resident memory.

## 4. 一覧のファイル属性 / Listing metadata

**4a** — `page-completions on` の Alt-? で、種別記号の幅を見込んで列を決め、表示ページだけを分類する。
確認後から最初の画面まで、次ページ、`q` で終了するまでの属性取得回数を測る。先行入力と桁揃えを確認する。
[既存の全件表示](benchmarks.md#completion-grid)はページ送り無効なので、別に残す。

**4a** — With paging enabled, reserve space for marks, classify visible rows and stop on `q`. Measure confirmation
to first screen, page turns and metadata calls before cancellation. Check column alignment and queued input.
Keep the unpaged [full listing](../tools/bench_completion.py) as a separate control.

**4b** — macOS の `getattrlistbulk` は[単体計測後に保留](benchmarks.md#completion-speed-20261216)。
大きな同一親の一覧で現行の並列処理と比較する。件数推定、少数件、リンク先、種類不明、
実行権限、失敗時の従来処理を含め、全件の表示完了まで測る。可能ならネットワーク上でも試す。

**4b** — Revisit macOS bulk reads for large sibling listings. Compare end-to-end with parallel classification,
including the cost of choosing when to batch. Verify small directories, symlinks, unknown types, executable
marks and fallbacks. Try network storage when available. Keep the portable path for Linux.

## 5. 繰り返し処理の特殊化 / Repeated operations

```bash
name=tonari
for ((i=0; i<100000; i++)); do
    printf '%s:%04d\n' "$name" "$i"
done
```

同じループ内の変数参照、組み込みコマンドの解決、引数展開用バッファ、呼び出しをまたぐ書式の
再利用を一つずつ試す。関数再定義やローカル変数の隠蔽で前提が崩れたら通常経路に戻す。
同じ処理を繰り返す場合と、途中で定義を変更する場合の両方で速度・割り当て・結果を確認する。

Try one change at a time in a [running shell](../tools/bench_scripts.py). Reuse variable lookups, builtin
resolution, expansion buffers or parsed formats across calls while their assumptions hold. Exercise stable
loops and loops with redefinitions or shadowing. Verify fallback, output, allocations and elapsed time.

## 6. PGO と配布サイズ / Profile-guided optimization and distribution size

採用した変更を含む同一ソースで[学習用の処理](../tools/pgo-workload.sh)の配分を変える。
起動、入力、履歴、補完、スクリプト実行を学習外の入力でも測る。[前回の配布版の比較](benchmarks.md#shell-quoting-20261216)
と同様に、全体と機械語のバイト数を確認する。体感速度を落とす縮小案は見送る。

Retrain the same source with different workload weights after the accepted changes. Include held-out startup,
editing, history, completion and script cases. Compare whole-file and machine-code bytes under the
[distribution rules](../AGENTS.md). Keep the faster interactive build when shrinking it slows everyday use.

## 参考にする実装 / Implementations to study

| 参照先 / Project | 着眼点 / What to examine | 段階 / Stage |
|---|---|---|
| [zsh](https://zsh.sourceforge.io/Doc/Release/Shell-Builtin-Commands.html) | `zcompile`、関数の読み込み / Precompilation and function loading | 3 |
| fish | 対話操作、履歴、補完、非同期処理 / Editing, history, completion and asynchronous work | 1, 4a, 6 |
| dash | 小さなシェルの起動・実行コスト / Startup and execution overhead in a small shell | 3, 5 |
| [ksh93](ksh93.md) | 引数展開、変数、仮想サブシェル / Argument expansion, variables and virtual subshells | 5 |
| [SQLite](https://www.sqlite.org/optoverview.html#using_co_routines_to_defer_work_until_after_the_sorting) | 遅延評価、不要な処理の除外、メモリ管理 / Deferred work, pruning and memory use | 1, 4a |
| [CPython](https://peps.python.org/pep-0659/) | 適応的特殊化、参照結果の再利用 / Adaptive specialization and lookup caches | 2, 5 |
| Lua | 小さな処理系の構成、命令表現 / Compact interpreter and instruction representation | 5 |
| ripgrep | 文字列検索と割り当て削減 / String search and allocation reduction | 1, 2 |
| fzf | 大量候補の絞り込みと応答性 / Filtering and responsiveness on large inputs | 1 |
| Neovim | 差分描画と入力処理 / Incremental redraw and input handling | 1, 6 |
| [Qt](https://doc.qt.io/qt-6/qtwidgets-itemviews-fetchmore-example.html) | 表示範囲に応じた追加取得 / Fetching more rows on demand | 1 |
| [less](https://man7.org/linux/man-pages/man1/less.1.html) | ページ単位の表示と中断 / Paging and early exit | 4a |
| macOS | ファイル属性の一括取得 / Bulk filesystem metadata APIs | 4b |
| LLVM | PGO の学習内容とコードサイズ / Training workloads and code size | 6 |

## 試行記録 / Trial log

各試行で、日付・段階・比較したコミット・仮説・採用／見送り／保留・理由・再検討条件を追記する。
再現コマンド、環境、実機で交互に測った時間とばらつき、サイズは[実測記録](benchmarks.md)に置き、
ここから該当箇所にリンクする。互換性は Bash、日常操作は fish、独自機能は直前の Tonari と照合する。

Append the date, stage, revisions, hypothesis, decision, reason and conditions for a retry. Link to commands,
environment, interleaved native timings, variation and size in the benchmark record. Use Bash for compatibility,
fish for editing and the previous Tonari implementation for unique behavior. Record reusable findings in both
languages in the engineering notes.


### 2026-12-16 · e60e10b → bc71b22

[測定条件・試作・結果 / Methods, prototypes and results](benchmarks.md#plan-trials-20261216)

- 1 / 4a / 4b — 通常の Tab は先頭候補をすぐ選択できる。Ctrl-S は走査を次のキーへ送らないため従来通り。
  ページ表示は印の判定を遅らせ、macOS の現在地で多数の候補を全件表示するときは属性を一括取得する。
  Forward Tab can select visible rows directly. Keep direct filter entry eager. Defer marks with paging and
  batch metadata for dense listings in the current directory on macOS.
- 2 / 3 / 5 — 固定書式1箇所、同じプロセスで繰り返し読む解析単位、ループ内の引数2つを対象にした。
  複数書式の再利用、プロセス間の保存、より広い特殊化はまだ試す余地がある。
  Reuse one fixed format field, repeated source units in the same shell and both lookups in a parameter pair.
  Multi-field formats, persistent startup caches and broader specialization remain open.
- 6 — 学習を変えても全体サイズは減らず、操作によって速度が上下した。実際の対話操作も学習する案で再検討する。
  Keep stock PGO. Consider training on interactive operations if a repeatable gain can offset the extra code.

### 2026-12-16 · 1130bb7 → cc6a103 → 70864f3

[逆順の移動・書式・絞り込みの実測 / Traversal, format and filter results](benchmarks.md#reverse-fields-20261216)

- 1 / 4a — 画面外の候補を逆順に解決しても、ディレクトリと文字通りのスラッシュの印を一定時間で参照できる。
  `nosort` とディレクトリ印なしの各条件で、絞り込みに影響しない確認を省いた。
  Use separate bit sets for hidden directory marks and literal slashes. Skip irrelevant filename checks
  for explicit ordering or disabled directory marks.
- 2 — 解析を再利用する範囲を先頭4か所に広げ、1バイト区切りでの文字列探索を省いた。
  Reuse up to four fixed conversions within a call and skip the search across a single separator.

<a id="trial-credits"></a>
### 2026-12-16 · [Targeted source review / 10件の実装調査](benchmarks.md#oss-filter-20261216)

Each link pins the particular routine examined. The first round used fzf and ripgrep. The next used Neovim.
各リンクは確認した処理と版を示す。最初に fzf と ripgrep、続いて Neovim の手法を採用した。

| Source / 参照箇所 | Technique and decision | 手法と判断 |
|---|---|---|
| [fish](https://github.com/fish-shell/fish-shell/blob/329cd695e4316a32bf2679d0bde157d2a2d3a3a0/src/history/history.rs#L1046-L1051) | Decode history entries by offset. Tonari already skips raw journal misses. Measure cold searches before indexing. | 位置から履歴を復元。現状も不一致行の復元を省く。索引化は初回検索で比較する。 |
| [dash](https://github.com/herbertx/dash/blob/0a896bfccbefdd5e79ae8ef6061f7e17e20c03f4/src/exec.c#L429-L465) | Delay PATH rechecks after cd. Tonari skips absolute paths. Check hash visibility before delaying relative entries. | cd 後の再検査を遅延。絶対パスは既に除外。相対パスは hash の表示を要確認。 |
| [Neovim](https://github.com/neovim/neovim/blob/86f6103d35474337aa38a8a0468d5493dc3d645e/src/nvim/grid.c#L766-L817) | Compare grid text and attributes. Adopted [selective picker redraw](benchmarks.md#picker-redraw-20261216) on stable pages. | 文字と属性の変化した範囲を描画。同一ページの選択移動で採用。 |
| [CPython](https://github.com/python/cpython/blob/c710551691189c331c5e0f58b88195fcfb7f82ee/Python/specialize.c#L1378-L1428) | Guard global slots with dictionary versions. Tonari specializes loops. Further caching needs shadowing and scope guards. | 辞書の世代で参照先を検証。ループは特殊化済み。追加の再利用には同名定義やスコープの検証が必要。 |
| [SQLite](https://github.com/sqlite/sqlite/blob/002a9ab0b6f5e3c3fb9c49832db6d914e476540d/src/select.c#L1105-L1181) | Defer heavy columns through sorting. Tonari already holds row IDs and resolves visible marks. | ソート中の重い列の取得を遅延。候補番号と表示分の印で既に同じ考え方を利用。 |
| [Lua](https://github.com/lua/lua/blob/bd1578bdc53afd234e4ad8dd59bc0e99ea3ddc1f/ltable.c#L819-L835) | Only larger tables track free slots. Keep Rust maps until profiling shows a lookup cost. | 大きい表だけ空き位置を保持。探索コストが確認できるまでは Rust のマップを維持。 |
| [zsh](https://github.com/zsh-users/zsh/blob/9e406d540a75fd8da0aec701d914f397520a0c87/Src/parse.c#L3795-L3828) | Check compiled files and timestamps. Tonari reuses parses within a process. Persistent reuse needs alias and parser option validation. | コンパイル済みファイルと更新時刻を検証。解析結果は同一プロセスで再利用中。永続化には別名と解析オプションの検証も必要。 |
| [ksh93](https://github.com/ksh93/ksh/blob/40254f130ae75b02985785dc898015e7c4c9f7b5/src/cmd/ksh93/sh/arith.c#L648-L658) | Compile arithmetic expressions. Repeated::compiled already reuses the arithmetic program. | 算術式をコンパイル。Repeated::compiled で既に再利用。 |
| [fzf](https://github.com/junegunn/fzf/blob/afbcb9450b2d2e644930ea4180ae054557fec324/src/cache.go#L71-L97) | Reuse a prefix or suffix subset. Adopted for one picker with bounded storage and fresh ranking. | 前方・後方が一致する検索結果を再利用。ピッカー内で上限を設け、順位を再計算する形で採用。 |
| [ripgrep](https://github.com/BurntSushi/ripgrep/blob/3e85c6c148fdce38a99ceeb9d2780dc7b03b4a4f/crates/regex/src/literal.rs#L10-L29) | Test required literals first. Adopted for runs of ASCII digits before folding mixed names. | 必須文字列で事前に除外。大小変換の前に連続する ASCII 数字を調べる形で採用。 |

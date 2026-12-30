# 高速化の参考になる OSS 一覧 / Fast OSS implementations to explore

高速化したい処理から、次に読むソースを探すためのメモ。知名度を問わず、公開ベンチや実装解説、Tonari との比較で注目したものを集めた。
既に利用中のライブラリも含む。各実装の詳しい調査と [Tonari での実測](benchmarks.md) は、その処理に取り組むときに。

Find source code by operation. These leads come from public benchmarks, implementation notes and shell comparisons.
Some are already dependencies. Check the fit and measure the effect in Tonari when working on that operation.

## 端末・入力・描画 / Terminal and editing

| 処理 / Operation | 参考ソース / Source | 着眼点 / What to look for |
|---|---|---|
| [端末エスケープ列](../src/editor.rs) | [Ghostty](https://github.com/ghostty-org/ghostty/blob/v1.2.3/src/terminal/stream.zig#L88-L156) · [計測](https://mitchellh.com/writing/ghostty-devlog-006) | 通常テキストの一括処理と未完の制御列への復帰 / Text runs and partial sequences |
| [キー入力・貼り付け](../src/editor/input.rs) | [Ghostty](https://github.com/ghostty-org/ghostty/blob/v1.2.3/src/terminal/stream.zig) · [simdutf8](https://github.com/rusticstuff/simdutf8/blob/main/src/compat.rs) | 読み取り境界をまたぐ UTF-8 と ESC / Carry state across reads |
| [差分描画](../src/editor.rs) | [Ratatui](https://github.com/ratatui/ratatui/blob/main/ratatui-core/src/buffer/diff.rs) · [計測](https://github.com/ratatui/ratatui/pull/2278) | 変更セルの検出、幅と座標の再利用 / Changed cells and cursor tracking |
| [長い入力行の編集](../src/editor.rs) | [JumpRope](https://github.com/josephg/jumprope-rs/blob/master/src/gapbuffer.rs) · [計測](https://github.com/josephg/jumprope-rs#benchmarks) | カーソル付近の連続挿入・削除 / Local edits in a gap buffer |

## UTF-8・Unicode / Unicode text

| 処理 / Operation | 参考ソース / Source | 着眼点 / What to look for |
|---|---|---|
| [UTF-8 検証](../src/session/mapfile.rs) | [simdutf8](https://github.com/rusticstuff/simdutf8#benchmarks) · [simdutf](https://github.com/simdutf/simdutf) | 長文の一括検証とエラー位置の特定 / Bulk validation and error offsets |
| [文字数・部分文字列](../src/word/modifier.rs) | [bytecount](https://github.com/llogiq/bytecount/blob/master/src/lib.rs#L133) | UTF-8 の先頭バイトをまとめて数える / Count scalar starts in blocks |
| [書記素の境界](../src/editor/viewport.rs) | [fast-grapheme-segmenter](https://github.com/cometkim/fast-grapheme-segmenter/blob/main/src/lib.rs) · [計測](https://github.com/cometkim/fast-grapheme-segmenter#benchmarks) | 結合文字や絵文字の前方向の境界判定 / Forward grapheme scanning |
| [端末上の表示幅](../src/editor/picker.rs) | [go-uucode](https://github.com/rockorager/go-uucode/blob/main/grapheme_width.go) · [計測](https://github.com/rockorager/go-uucode#benchmarks) · [Rio VT](https://github.com/raphamorim/rio/blob/main/rio-vt/src/grapheme_lut.rs) | 書記素分割と幅計算の統合、表引き / Grapheme width in one pass |

<a id="resume-parsing"></a>
## 構文解析と再開 / Parsing and resuming input

| 処理 / Operation | 参考ソース / Source | 着眼点 / What to look for |
|---|---|---|
| [行番号の解決](../src/parser.rs) | [esbuild の行範囲の再利用](https://github.com/evanw/esbuild/blob/master/internal/logger/logger.go#L1163-L1190) · [Tonari の実測](benchmarks.md#parse-subst-lines) | 同じ行の `$(…)` ごとに末尾まで改行を探さず、確認済みの範囲を使う / Reuse known line bounds for repeated substitutions |
| [パイプ入力の続き](../src/input.rs) | [re2c の Rust 例](https://github.com/skvadrik/re2c/blob/4.2/examples/rust/state/push.re#L17-L69) · [生成した C の計測](https://re2c.org/benchmarks/benchmarks.html) | [複数行の `$(…)`](benchmarks.md#pr150-pipe-control) で未完の語・カーソル・状態を保存し、前の行を読み直さない / Resume a partial token across refills |
| [シェルの読み取り境界](../src/parser/lexer.rs) | [mvdan/sh の文単位の解析](https://github.com/mvdan/sh/blob/v3.13.0/syntax/parser.go#L274-L323) · [コマンド置換](https://github.com/mvdan/sh/blob/v3.13.0/syntax/parser.go#L1393-L1401) | 再開時の意味を照合する例。入れ子から戻った後、次の `read` の入力を残す / Check nesting and stdin ownership against a streaming shell parser |
| [構文確認だけの解析](../src/input.rs) | [unbash の語の遅延解析](https://github.com/webpro-nl/unbash/blob/6.0.6/src/word.ts#L27-L40) · [計測](https://github.com/webpro-nl/unbash/blob/6.0.6/README.md#benchmarks) | `BodyFragment::extend` で破棄する構文木の構築を減らし、エラー位置とヒアドキュメント情報を保つ / Defer unused word parts during completeness checks |
| [代入語の判定](../src/parser/lexer.rs) | [V8 の文字分類表](https://github.com/v8/v8/blob/13.8.258.31/src/parsing/scanner-inl.h#L254-L310) · [計測と解説](https://v8.dev/blog/scanner) | `scan_word` で通常の語を走査しながら変数名としての可否を記録し、`=` の手前の再走査を省く / Accumulate identifier flags while scanning the plain prefix |
| [途中編集の色付け](../src/editor/highlight.rs) | [Tree-sitter の部分木再利用](https://github.com/tree-sitter/tree-sitter/blob/v0.25.10/lib/src/parser.c#L759-L833) · [差分計測 Fig. 8](https://zyedidia.github.io/preprints/gpeg_sle21.pdf#page=11) | `can_edit` で前の色付けを再利用できる範囲を探す。引用やヒアドキュメントの状態も照合 / Reuse spans only when the scanner state agrees |

## 字句解析・文字列・パターン / Parsing and string matching

| 処理 / Operation | 参考ソース / Source | 着眼点 / What to look for |
|---|---|---|
| [字句解析](../src/parser/lexer.rs) | [Oxc](https://github.com/oxc-project/oxc/blob/main/crates/oxc_parser/src/lexer/mod.rs) · [計測](https://oxc.rs/docs/guide/benchmarks) | 先頭バイトによる処理の振り分け / Byte dispatch |
| [二重引用符内の走査](../src/parser/lexer.rs) | [simdjson](https://github.com/simdjson/simdjson/blob/master/src/generic/stage1/json_string_scanner.h) | 特殊文字の位置をまとめて検出 / Block masks for special bytes |
| [`$'…'` の解析](../src/parser/ansi.rs) | [yyjson](https://github.com/ibireme/yyjson/blob/0.12.0/src/yyjson.c#L4755) · [計測](https://ibireme.github.io/yyjson/) | 最初のエスケープまでコピーを遅らせる / Defer copying until the first escape |
| [`echo -e`・`printf %b`](../src/builtins/escapes.rs) | [sonic-rs](https://github.com/cloudwego/sonic-rs/blob/main/src/parser.rs) · [計測](https://github.com/cloudwego/sonic-rs#benchmark) | 連続エスケープと長い平文の切り替え / Dense escapes and literal runs |
| [IFS 分割](../src/word.rs) | [StringZilla](https://github.com/ashvardanian/StringZilla/tree/main/include/stringzilla/find) · [計測](https://ashvardanian.com/posts/splitting-strings-cpp/) | 複数の区切り文字の一括探索 / Byte-set search |
| [文字列検索・置換](../src/word/replace.rs) | [memchr](https://github.com/BurntSushi/memchr/blob/master/src/memmem/mod.rs) · [解説](https://github.com/BurntSushi/memchr#algorithms-used) | 検索パターンの前処理と再利用 / Reusable substring finders |
| [glob](../src/pattern.rs) | [ripgrep の globset](https://github.com/BurntSushi/ripgrep/blob/16.0.0/crates/globset/src/glob.rs#L51-L70) · [Tonari 実測](benchmarks.md#required-glob-extension) | 必須の接頭辞・拡張子で候補を絞る / Required literals |
| [正規表現](../src/test_expression.rs) | [Rust regex](https://github.com/rust-lang/regex/blob/master/regex-syntax/src/hir/literal.rs) · [解説](https://burntsushi.net/regex-internals/#literal-optimizations) | 本照合の前に不一致を判定 / Literal prefilters |

## データ構造・メモリ / Data structures and memory

| 処理 / Operation | 参考ソース / Source | 着眼点 / What to look for |
|---|---|---|
| [変数表](../src/session.rs) | [foldhash](https://github.com/orlp/foldhash#performance) · [hashbrown](https://github.com/rust-lang/hashbrown/blob/main/src/raw.rs) · [Swiss Tables](https://abseil.io/about/design/swisstables) | 短いキーのハッシュと候補スロットの一括比較 / Short keys and group probing |
| [連想配列](../src/session/assoc.rs) | [unordered_dense](https://github.com/martinus/unordered_dense/blob/main/doc/design.md) · [計測](https://github.com/martinus/unordered_dense/blob/main/doc/benchmarks.md) | 索引と値の分離、列挙と削除のコスト / Dense iteration and deletion |
| [添字配列](../src/session/array.rs) | [Luau](https://github.com/luau-lang/luau/blob/master/VM/src/ltable.cpp) · [Roaring](https://github.com/RoaringBitmap/roaring-rs/blob/main/roaring/src/bitmap/container.rs) · [論文](https://arxiv.org/abs/1402.6407) | 添字の密度に応じた格納方法 / Dense and sparse indices |
| [小さな割り当て](../src/allocator.rs) | [mimalloc](https://github.com/microsoft/mimalloc/blob/v2.2.4/src/alloc.c#L31) · [計測](https://github.com/microsoft/mimalloc/blob/main3/performance.md) | サイズ別の空き領域管理と局所性 / Free lists and locality |

## 履歴・補完・ファイル名 / History, completion and paths

| 処理 / Operation | 参考ソース / Source | 着眼点 / What to look for |
|---|---|---|
| [Ctrl-R の絞り込み](../src/history/filter.rs) | [nucleo](https://github.com/helix-editor/nucleo/blob/master/src/worker.rs) · [計測](https://github.com/helix-editor/nucleo#benchmarks) | 追加入力時の候補再利用と中断 / Incremental filtering and cancellation |
| [複数語の検索](../src/history/filter.rs) | [aho-corasick](https://github.com/BurntSushi/aho-corasick/blob/master/src/util/prefilter.rs) · [解説](https://github.com/BurntSushi/aho-corasick/blob/master/DESIGN.md#prefilters) | 出現頻度の低いバイトで候補を減らす / Rare-byte filtering |
| [PATH の前方一致](../src/complete/command_cache.rs) | [HAT-trie](https://github.com/Tessil/hat-trie/blob/master/include/tsl/htrie_hash.h) · [計測](https://github.com/Tessil/hat-trie#benchmark) | 候補が集中した枝だけ細分化 / Split crowded prefix buckets |
| [ファイル種別の判定](../src/complete/display.rs) | [bfs](https://github.com/tavianator/bfs/blob/main/src/bftw.c) · [計測](https://tavianator.com/2023/bfs_3.0.html) | リンク追跡の有無に応じた属性の再利用 / Reuse metadata by follow mode |
| [ファイル名の整列](../src/pattern/order.rs) | [TLX](https://github.com/tlx/tlx/blob/master/tlx/sort/strings/radix_sort.hpp) · [DuckDB](https://github.com/duckdb/duckdb/blob/v0.9.2/src/common/sort/radix_sort.cpp) · [解説](https://duckdb.org/2021/08/27/external-sorting) | 共通部分の長い文字列、同順位だけの再比較 / Radix sorting and prefix ties |

<a id="directory-walks"></a>
## ディレクトリ探索 / Directory traversal

[同じ97ディレクトリを何回開くか](benchmarks.md#glob-open-counts)で、再帰探索と複数パターンの重複を切り分ける。
[Directory open counts](benchmarks.md#glob-open-counts) separate recursive traversal from repeated patterns.
[探索中の照合 / Match during descent](benchmarks.md#glob-one-walk) · [複数拡張子 / Multiple extensions](benchmarks.md#glob-extensions)

| 処理 / Operation | 参考ソース / Source | 着眼点 / What to look for |
|---|---|---|
| [再帰 glob](../src/pattern.rs) | [Bun のファイル照合](https://github.com/oven-sh/bun/blob/bun-v1.4.0/src/glob/GlobWalker.rs#L1737-L1759) · [照合位置の集合](https://github.com/oven-sh/bun/blob/bun-v1.4.0/src/glob/GlobWalker.rs#L1803-L1866) · [計測](https://github.com/oven-sh/bun/pull/28496) | `**/*.rs` で子を列挙しながら名前も照合。`**/src/**/*.rs` では複数の照合位置を保持 / Match during descent and carry active pattern positions |
| [複数の glob](../src/pattern.rs) | [fast-glob の探索単位](https://github.com/mrmlnc/fast-glob/blob/3.3.3/src/managers/tasks.ts#L62-L89) · [計測方法](https://github.com/mrmlnc/fast-glob/blob/3.3.3/README.md#benchmarks) | `**/*.{rs,txt}` の同じ起点をまとめ、結果は展開順に分ける。副作用のある語をまたがない / Share a walk, preserve separate ordered result groups |
| [子に降りる前の絞り込み](../src/pattern.rs) | [fdir](https://github.com/thecodrr/fdir/blob/v6.5.0/src/api/walker.ts#L99-L139) · [Windows での計測](https://github.com/thecodrr/fdir/blob/v6.5.0/BENCHMARKS.md) | ディレクトリの除外判定とリンク解決の順序。子孫も一致しないと証明できる場合だけ枝を省く / Prune only when every descendant is excluded |
| [深い木と浅い木](../src/pattern.rs) | [jwalk](https://github.com/Byron/jwalk/blob/v0.8.1/src/lib.rs#L297-L320) · [計測](https://github.com/Byron/jwalk/blob/v0.8.1/benches/benchmarks.md) | 単一ディレクトリは直列。大きな木だけ探索と最終整列の費用を分けて測る / Compare serial and parallel walks separately from final sorting |
| [補完中の再列挙](../src/complete/inline.rs) | [Git のディレクトリキャッシュ](https://github.com/git/git/blob/v2.50.0/dir.c#L2473-L2559) · [計測](https://github.blog/engineering/architecture-optimization/measuring-git-performance-with-opentelemetry/#git-status-example) | 追加入力・削除で一覧を再利用。途中で中断した探索、更新、リンク先の変更を区別 / Distinguish partial scans, stale directories and changed symlink targets |

<a id="pipes-redirections"></a>
## パイプとリダイレクト / Pipes and redirections

短いパイプでは起動から最初の出力まで、大量転送では最後までの時間を測る。
外部コマンド同士は直接つながる。転送処理の候補は Tonari 自身がデータを扱う経路で試す。
Measure time to first output for short pipelines and total time for bulk transfers.
External stages already connect directly. Test copy optimizations where Tonari moves the bytes.

[既存の試験 / Existing workloads](../tools/bench_scripts.py) · `pipeline` · `builtin-merged-pipeline` · `merged-pipeline-redirect` · `redirect-stderr` · `heredoc-external-file`

[空のパイプに先に書ける上限 / Prefilling an empty pipe](benchmarks.md#pipeline-capacity-1230) · [配布版の総合比較 / Release comparison](benchmarks.md#parser-glob-pipe-release)

| 処理 / Operation | 参考ソース / Source | 着眼点 / What to look for |
|---|---|---|
| [組み込みから外部コマンドへ](../src/execute.rs) | [fish の起動順](https://github.com/fish-shell/fish-shell/blob/4.0.2/src/exec.rs#L1338-L1363) · [実行箇所](https://github.com/fish-shell/fish-shell/blob/4.0.2/src/exec.rs#L145-L207) · [背景](https://github.com/fish-shell/fish-shell/issues/1396) | `PlainOutput` の512 B を超えるときに読み手を先に起動できるか。早期終了と `PIPESTATUS` も確認 / Start the consumer first for larger builtin output |
| [FD の複製と閉鎖](../src/execute/spawn.rs) | [fish の Dup2List](https://github.com/fish-shell/fish-shell/blob/4.0.2/src/redirection.rs#L91-L136) | `dup_source` の判定結果を起動準備で再利用。`2>&1 >out` と `>out 2>&1`、途中の失敗を区別 / Reuse validated actions in order, including intermediate failures |
| [入れ子のリダイレクト](../src/execute/redirect.rs) | [dash の退避](https://github.com/herbertx/dash/blob/v0.5.12/src/redir.c#L138-L164) · [復元](https://github.com/herbertx/dash/blob/v0.5.12/src/redir.c#L382-L410) | 閉じた FD を覚え、重複する退避を省く。番号の再利用やトラップに注意 / Track known closes only while the descriptor state is valid |
| [コマンド置換内のリダイレクト](../src/execute.rs) | [ksh93 の sh_ntfork](https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/xec.c#L3531-L3555) · [シェル比較](benchmarks.md#queued-input) | 明示的なリダイレクト後に標準出力とその複製を捕捉。起動後の復元と EOF を確認 / Route stdout aliases into the capture pipe after explicit redirects |
| [ヒアドキュメント](../src/execute/here_input.rs) | [GNU Bash の容量確認](https://github.com/gnu-mirror-unofficial/bash/blob/9439ce094c9aa7557a9d53ac7b412a23aa66e36b/redir.c#L432-L451) | Linux の小容量パイプで、非ブロック書き込みを試す前に `F_GETPIPE_SZ` で収まらない入力を判定 / Compare a capacity check with a partial write followed by file fallback |
| [Linux のパイプ容量と転送単位](../src/execute.rs) | [pipes-speed-test の書き手](https://github.com/bitonic/pipes-speed-test/blob/4b72b4271f1a352f8422a5691eedf684db7aa72d/write.cpp#L42-L113) · [読み手](https://github.com/bitonic/pipes-speed-test/blob/4b72b4271f1a352f8422a5691eedf684db7aa72d/read.cpp#L13-L68) · [計測](https://mazzo.li/posts/fast-pipes.html) | [既存の容量選択](benchmarks.md#linux-pipe-capacity)に対して、転送量・読み書きの単位・CPU 配置を変える / Vary transfer size, chunk size and CPU placement independently |
| [ファイルからパイプへの転送](../src/subshell.rs) | [GNU cat の切り替え](https://github.com/coreutils/coreutils/blob/v9.11/src/cat.c#L885-L908) · [Rust の io::copy](https://github.com/rust-lang/rust/blob/1.96.0/library/std/src/sys/io/kernel_copy/linux.rs#L189-L263) | `capture_input` は既に `io::copy` を使う。小さな入力の準備費用と、途中で通常コピーに戻る条件を確認 / Check which kernel copy path actually runs and when it falls back |
| [同じデータの反復出力](../src/builtins.rs) | [GNU yes](https://github.com/coreutils/coreutils/blob/v9.11/src/yes.c#L94-L168) · [計測](https://github.com/coreutils/coreutils/blob/v9.11/NEWS#L103-L104) | 内容が不変のページを使う Linux の転送実験。書き換える出力バッファとは寿命が異なる / Throughput control for immutable pages, with different lifetime requirements from reusable buffers |

## シェル実行・変換・入出力 / Execution, conversion and I/O

| 処理 / Operation | 参考ソース / Source | 着眼点 / What to look for |
|---|---|---|
| [起動](../src/startup.rs) | [dash](https://github.com/herbertx/dash/blob/master/src/main.c) · [Tonari との比較](benchmarks.md#portable-rivals) | 短い `-c` で行う初期化の範囲 / Minimal command startup |
| [引数展開と反復実行](../src/execute/prepare.rs) | [ksh93](ksh93.md) · [Luau](https://luau.org/performance/) | 引数や名前解決の再利用、無効化の条件 / Cached arguments and lookup guards |
| [算術式](../src/arithmetic/plan.rs) | [ksh93](https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/streval.c#L157) | 解析済みの式を小さなスタックで評価 / Repeated evaluation on a small stack |
| [整数・浮動小数点の読み取り](../src/session/printf.rs) | [atoi_simd](https://github.com/RoDmitry/atoi_simd#benchmarks) · [fast_float](https://github.com/fastfloat/fast_float/blob/main/include/fast_float/parse_number.h) | 十進桁の一括変換と例外処理 / Decimal parsing and fallback |
| [整数の出力](../src/session/printf.rs) | [itoa](https://github.com/dtolnay/itoa) · [fmt](https://github.com/fmtlib/fmt/blob/11.2.0/include/fmt/format.h#L1179) · [計測](https://github.com/fmtlib/format-benchmark) | 一時文字列を作らず桁を書き出す / Direct digit writes |
| [行単位の入力](../src/session/mapfile.rs) | [ripgrep](https://github.com/BurntSushi/ripgrep/blob/14.1.1/crates/searcher/src/line_buffer.rs#L406) · [Tonari 実測](benchmarks.md#native-glob-launch-io) | 区切りの一括探索と行末の持ち越し / Buffered records |
| [コマンド置換](../src/subshell.rs) | [ksh93](https://github.com/ksh93/ksh/blob/c7d05538110c69ffa684cefb789ce611f7c6dee4/src/cmd/ksh93/sh/subshell.c#L1756) · [調査メモ](ksh93.md) | 状態の退避と子プロセス生成の遅延 / Virtual subshells |
| [外部コマンド起動](../src/execute/spawn.rs) | [libuv](https://github.com/libuv/libuv/blob/v1.51.0/src/unix/process.c#L860) · [事例](https://github.com/libuv/libuv/issues/3050) | OS や必要な操作に応じた `posix_spawn` の使い分け / Spawn and fallback paths |

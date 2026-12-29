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

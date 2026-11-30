# fish と Tonari の履歴・補完

2026-11-30、macOS arm64。fish は公式リリース 4.9.3 と、この Mac で使っている 4.8.0。Tonari は最初の Tab で候補を表示する版（`274d5c4`）。既定の Emacs キー割り当てを使い、端末試験は一時 HOME と空のユーザー設定で開始した。候補を受け取る `pick` 関数に実行時の引数を記録させ、薄く見える文字と入力済みの文字を区別した。以下の「一覧」は fish が pager と呼んでいる画面を指す。[fish の対話操作](https://fishshell.com/docs/4.9/interactive.html) · [Tonari の操作ガイド](../guide.ja.md#editing)

**同日、Tonari `9b68247` で3点を反映した。** 最初の Tab に続けて ↓ を押すと、表示済みの先頭候補を選べる。Alt-↑／Alt-↓ では、カーソル位置の語を含む履歴の単語をたどれる。通常の補完を → で採用すると、続けて次の引数を打てる。ディレクトリ・`nospace`・履歴由来の薄い候補にはそれぞれの規則がある。以下の表には比較時点の挙動を残した。[現在のキー操作](../guide.ja.md#editing) · [端末試験と計測](../benchmarks.md#completion-navigation)

## Tab を押す前に何が出るか

| 操作 | fish | Tonari |
|---|---|---|
| 入力中の薄い候補 | 履歴、補完定義、実在するパスから提案する。綴りまで合う履歴を優先し、大小文字だけ異なる履歴や補完も考慮する。複数行の履歴から、今の行に合う部分を拾える場合もある。 | 入力と同じ綴りで始まる履歴を優先する。行末では、履歴が空でもパス、PATH 上のコマンド、変数名、静的な Bash 補完定義などを使える。Bash の補完関数を呼ぶタイミングは明示的に Tab を押したとき。 |
| → で採用、Enter で実行 | → で見えている候補を取り込む。直接 Enter を押すと入力済みの行を実行する。通常の単語補完なら、→ が次の引数用の空白まで取り込むことがある。 | → と Enter の役割は同じ。静的な単語補完を → で取り込むと、その単語の末尾から入力を続ける。 |
| 一部分だけ採用 | 行末で Alt-F。macOS の試験では、履歴の `some-text/else tail` に対し `so` から Alt-F で `some`、Ctrl-→ で `some-text/else` になった。Ctrl-F、Ctrl-E は同じ場面で残り全体を取り込んだ。 | Alt-F は履歴なら次のシェル引数まで、この例なら `some-text/else`。ファイル等の薄い補完なら表示中の続き全体を採用する。通常の Ctrl-F と Ctrl-E は行末で候補を取り込まない。 |
| 候補を選ぶ手掛かり | 同程度の候補なら、すでに入力した引数の繰り返しを後回しにする。通常の数字入りファイル名は `item2` が `item10` より先。ディレクトリの先が一本道なら、`cd gro` から `growth/only/end/` まで一度に提案できる。 | 同じ静的候補で `opts dapper d` は再び `dapper` を提案した。通常のファイル名では `item10` が先。`cd gro` の例では `growth/` までを提案した。 |
| 古くなった履歴・候補を引っ込める操作 | 記録時にパスとして認識した引数や、現在使えるコマンドを確認する。通常の Backspace の直後は提案をいったん抑える。設定 `fish_autosuggestion_enabled` で常時オフにもできる。 | `cd`、`cat` などの単純なパス引数や直前のコマンド未検出を扱う。別の任意のコマンドで以前使ったファイル名は、移動先に存在しなくても残る場合がある。Backspace 後は新しい接頭辞で候補が出る。 |

たとえば候補 `status` が薄く出ている `pick statu` で、→、`X`、Enter と打つ。fish の関数には `status` と `X` の2引数、Tonari には `statusX` の1引数が渡った。ディレクトリの末尾や、空白を付けない指定がある候補は別に扱う。[fish の提案生成](https://github.com/fish-shell/fish-shell/blob/4.9.3/src/reader/reader.rs#L5319-L5510) · [fish の履歴検証](https://github.com/fish-shell/fish-shell/blob/4.9.3/src/highlight/highlight.rs#L352-L405) · [Tonari の入力中の補完](../../src/complete/inline.rs) · [Tonari の履歴検証](../../src/editor/history_hint.rs)

## Tab で候補を探す

| 操作 | fish | Tonari |
|---|---|---|
| 最初の Tab | 1件なら挿入。複数なら共通部分を補い、候補を表示。普通の文字を打てばコマンドの続きを編集できる。 | 同じ。複数なら入力行の下に最大8件を表示する。`stash / status` の例では、両方とも `pick s` → Tab → `t` → Enter で渡る引数は `stat`。 |
| 表示直後に ↓、またはもう一度 Tab | ↓ でその場にある候補の選択を始める。Tab は一覧を広げるか選択を進める。Ctrl-S で絞り込み、Shift-Tab なら初めから検索付きの一覧を開ける。矢印と PageUp／PageDown も使える。 | 最初の表示で ↓ を押すと、表示済みの先頭行を選択する（この比較の後、`9b68247` で対応）。続けて Tab を押すと候補を取り直して `filter>` に入る。ここで ↑↓ と Shift-Tab／Tab が行を選ぶ。先頭・末尾で止まり、PageUp／PageDown は割り当てられていない。 |
| コマンド行に打った文字に一致する候補 | 候補の種類に応じて前方一致、部分一致、文字順を保った飛び飛びの一致を使い、最も良い一致の段階を残す。完全一致と前方一致は同ランク。例えばファイル `DataSet` は `DSt` で補えた。`dst` のように大小文字も飛び飛びに変えると、この例では補えない。 | 通常のファイル名や静的な単語の Tab は前方一致が基本。`DataSet` を `DSt` からは補えない。`data` からなら `completion-ignore-case on` で補える。Bash の補完関数は独自の候補を返せる。 |
| 開いた一覧の中で検索 | 名前と説明文を検索し、当たった行の順番を維持する。たとえば `zoom` に「lens magnification」と説明が付けば `lens` でも見つかる。 | 候補の名前とパスの末尾を検索。標準の絞り込みは連続する文字列を対象に、完全一致 → 前方一致 → 末尾一致 → その他の部分一致の順。Bash の `complete -o nosort` は指定順を尊重する。 |
| Enter と取り消し | 選択中は Enter で候補を入力行に戻す。検索で0件なら Enter で検索語を入力行に取り込める。1件だけの補完を Tab した直後は Esc／Ctrl-G で補完前に戻せる。 | 選択中は Enter で入力行に戻す。0件で Enter を押すと絞り直し方を案内し、下書きを保つ。1件だけを Tab で挿入したあとは通常の Undo（Ctrl-_）で戻す。 |
| パスを短く打つ | パスの途中の階層も補完する。実在する `MapDirectory/LeafName` に対し、`MapD/Leaf` でも `Dire/Le` でも到達できた。 | 各階層を前方一致で補う。`MapD/Leaf` は同じ結果。`Dire/Le` は一致しない。 |

**「前方一致を優先してほしい」には、入力する場所が関わる。** `acat cat catalog tomcat` を登録して、fish のコマンド行に `pick cat` と打って Tab を押すと `cat` と `catalog` が残る。一方、`pick ` から一覧を開いて `cat` を検索すると、先頭は `acat`。同じ一覧内検索で Tonari の先頭は `cat`。これは最初に選んで Enter を押したときの実引数でも確認できる。[fish の一致度](https://github.com/fish-shell/fish-shell/blob/4.9.3/crates/wcstringutil/src/lib.rs#L216-L323) · [fish の候補ソート](https://github.com/fish-shell/fish-shell/blob/4.9.3/src/complete.rs#L584-L670) · [fish の一覧内検索](https://github.com/fish-shell/fish-shell/blob/4.9.3/src/pager.rs#L372-L403) · [Tonari の一覧と検索](../../src/editor/picker.rs)

**コマンド固有の情報の出どころも違う。** fish は Git のサブコマンドや make のターゲットのような補完定義を同梱し、必要になったコマンドの定義を `$fish_complete_path` から読み込む。説明、適用条件、別コマンドからの継承を定義でき、`fish_update_completions` でローカルの man ページから生成する方法もある。Tonari は Bash の `complete`、`compgen`、`COMPREPLY` と既存ツールの補完スクリプトを利用する。補完定義が引き受けない通常の引数では、同じディレクトリ・Git ワークツリーの成功履歴から、以前そのオプションに渡した値も提案できる。[fish の補完定義](https://fishshell.com/docs/4.9/completions.html) · [man ページからの生成](https://github.com/fish-shell/fish-shell/blob/4.9.3/doc_src/cmds/fish_update_completions.rst) · [Tonari の引数候補](../../src/history/arguments.rs)

## 過去のコマンドや引数を呼び戻す

| やりたいこと | fish | Tonari |
|---|---|---|
| コマンドの一部だけ思い出した | 一行の入力で ↑↓ は入力文字列を**含む**履歴をたどる。小文字だけの検索語は大小文字を区別せず、大文字を含むと区別する。空入力なら最近の履歴をたどり、同じ行を重ねて出さない。表示済みの履歴候補は ↑ で飛ばして次を探せる。 | ↑↓ は入力済みの**接頭辞**に合う履歴をたどる。途中の語なら Ctrl-R。既定の Ctrl-P／Ctrl-N は通常の履歴移動で、↑↓ の接頭辞検索とは使い分けられる。空入力での重複は履歴の保存設定にもよる。 |
| コマンドは違うが、ファイル名などの引数をもう一度使いたい | Alt-↑／Alt-↓ で、カーソル位置の語を含む過去のトークンを前後に探す。他の引数はそのまま。Alt-. も後ろ向きに探せる。 | Alt-. は過去のコマンドの**最後の引数**を順に呼び出す。途中にある引数を、その一部から横断して呼び出す既定キーはない。 |
| 履歴を一覧で探す | Ctrl-R ですぐ検索欄と一覧が開き、入力途中の行を検索語として引き継ぐ。Ctrl-R／Ctrl-S で次／前のページ。選択中の Enter は編集に戻り、もう一度 Enter で実行。 | Ctrl-R は Bash 風の逆検索で、検索語は空から始まる。1語でヒットした状態の Enter は即実行。Tab や矢印で明示的に一覧へ移るか、2つ目の検索語を入力すると `history>` が開き、そこでの Enter は編集に戻る。 |
| 語の間や順序を覚えていない | 履歴一覧はまずワイルドカードを扱う部分一致。ワイルドカードを入力せず通常の一致もなければ、同じ順序で文字が現れる行を探す。`Needle_Zulu red blue` を含む履歴に `ndlz` は当たるが、`blue red` は当たらない。 | 履歴一覧は大小文字を区別し、空白で分けた断片がすべてあれば順序は自由。同じ例では `blue red` が当たり、`ndlz` は当たらない。 |
| 不要な履歴をその場で消す | Shift-Delete で選択した履歴を削除できる。履歴に由来する行全体の薄い候補にも使える。 | 一覧に削除キーはない。`history -d` で現在の履歴リストを編集できるが、既定の共有ジャーナルの行はそこに残る。 |
| 別端末で実行した履歴を使う | 起動後に他セッションで増えた項目は `history merge` で取り込める。 | 既定の共有履歴では Ctrl-R から他セッションの新しい行を検索できる。通常の ↑ はそのセッションの履歴をたどるので、同じ時点で結果が異なり得る。 |
| 記録を避ける | 既定では先頭に空白を置いた行は直後の呼び戻し用に一時保持し、ディスクに残さない。`fish -P` は既存履歴も隠す。履歴名は `fish_history` で切り替えられる。 | 先頭空白の扱いは Bash の `HISTCONTROL=ignorespace` などで設定する。設定のない起動では保存される。`HISTFILE=/dev/null` で起動した試験ではセッション内で呼び戻せ、次のセッションには残らなかった。 |

たとえば一度 `pick build/config.toml MARKER` を実行する。次に `pick conf` と打って Alt-↑ を押すと、fish は `conf` の部分だけを `build/config.toml` に置き換える。Tonari の Alt-. で取れるのは末尾の `MARKER`。複数行の編集では、両者とも入力行の中を上下に移動できる場面があるので、一行の履歴検索と区別した。[fish の履歴操作](https://fishshell.com/docs/4.9/interactive.html#searchable-command-history) · [fish のトークン検索](https://github.com/fish-shell/fish-shell/blob/4.9.3/src/reader/history_search.rs#L163-L255) · [fish の履歴一覧の照合](https://github.com/fish-shell/fish-shell/blob/4.9.3/src/reader/reader.rs#L5861-L5934) · [Tonari の ↑↓](../../src/editor/recall.rs) · [Tonari の履歴一覧](../../src/history/filter.rs)

**再起動直後の Alt-. には実装上の差もある。** `echo blue` を保存して端末を開き直し、最初の入力で `printf '<%s>\n' ` に Alt-.、Enter と続けると、fish 4.8.0 と Bash 5.3.20 は `<blue>`、Tonari は `<>` になった。Tonari でも先に空行で ↑、↓ と押すと `<blue>` になる。最後の引数を読む経路が、保存履歴の初回読み込みを通っていない。[Tonari の初回読み込み](../../src/editor.rs#L1273) · [最後の引数を読む処理](../../src/editor.rs#L1572)

## 短縮語とディレクトリ履歴

- fish の `abbr -a gco 'git checkout'` は、対話中に `gco` の後で Space を押した時点で入力行が `git checkout ` に変わる。その場で編集でき、Enter でも展開する。Ctrl-Space なら展開せず空白を入れられる。Tonari の Bash エイリアスは、呼び出し名を保ったまま実行時に展開する。これは上のパスの階層省略と別の機能。[fish の abbr](https://fishshell.com/docs/4.9/cmds/abbr.html)
- 空の入力行で Alt-←／Alt-→ を押して、以前いたディレクトリを行き来する操作は両方にある。fish には履歴を表示する `dirh` と、移動先を選べる `cdh` もある。[fish のディレクトリ履歴](https://fishshell.com/docs/4.9/interactive.html#directory-history) · [Tonari の操作](../guide.ja.md#editing)

## 手元で再現する

fish では次のように一時的な関数と候補を用意できる。

```fish
function pick
    printf '<%s>\n' $argv
end
complete -f -c pick -a 'acat cat catalog item2 item10 stash status tomcat'
complete -f -c pick -a zoom -d 'lens magnification'
```

Tonari では同じ名前と候補を Bash の構文で登録する。

```bash
pick() { printf '<%s>\n' "$@"; }
complete -W 'acat cat catalog item2 item10 stash status tomcat zoom' pick
```

`pick s` → Tab → ↓ → Enter の各段階で、候補一覧がまだ開いているか、関数がすでに引数を表示したかを見れば、選択と実行を区別できる。続いて `pick statu` と打ち、右矢印、`X`、Enter の順に押すと、引数の境界を比べられる。履歴の試験は両シェルで同じ行を一度実行してから行う。Alt 系のキーは端末がシェルへ渡す設定に依存する。[fish のキー設定](https://fishshell.com/docs/4.9/cmds/bind.html)

# 補完と履歴の操作調査 2026-12-15

**一番注意したいのは、一覧を見ながら ↑ と ↓ のどちらを押すかで、次の Enter が実行にも挿入にもなること。** また bash-completion を読むと、何も選んでいないのに Tab だけで `~` の意味が変わる。どちらも実際の引数や移動先で確認した。以下は未修正の調査結果。

## 1. 一覧が出ているのに ↑ が履歴を呼ぶ

`Alpha/`、`Alps/`、`Apple.txt` を用意し、引数を表示する関数で `save Alps/ EXTRA` を一度実行する。次に `save A` と入力して Tab。3件のファイル候補と、薄い履歴の続きが同時に見える。

| その後のキー | Tonari | fish 4.9.3 |
|---|---|---|
| ↑ Enter | 履歴を呼び、**Alps/ と EXTRA の2引数で実行** | 末尾の Apple.txt を挿入、実行待ち |
| ↓ Enter | 先頭の Alpha/ を挿入、実行待ち | 同左 |
| Shift-Tab Enter | 一覧が閉じ、A だけで実行 | Apple.txt を挿入、実行待ち |
| → Enter | 薄い履歴を採用して実行 | 履歴を採用して実行 |

キーを押した瞬間に勝手に実行されるわけではない。↑ で一覧が消え、通常の編集に戻ったため、同じ Enter の意味が変わる。履歴が空なら ↑ は一覧を閉じるだけ。Bash の通常の ↑ は時系列の履歴移動で、最初の Tab にこの選択画面はない。

[編集ループ](../src/editor.rs#L1353) が一覧直後の ↓ だけを選択に振り替え、↑ は [履歴処理](../src/editor/recall.rs#L89) に渡す。[ガイド](guide.ja.md#editing) は ↓ を案内しているが、[README](../README.ja.md) の「↑↓ で選んだ候補」からは予測しづらい。**最初の一覧では、↑ と Shift-Tab で末尾から選べるようにする**ことを第一候補にしたい。通常の履歴移動は一覧を閉じた後に残せる。

## 2. 薄い候補と通常の移動キー

| 操作 | Tonari | fish |
|---|---|---|
| `save Boo` に薄く `k.txt`、→ Enter | 引数は Book.txt | 同左 |
| 同じ表示で Ctrl-F、Ctrl-E、End のいずれかを押して Enter | どれも Boo | どれも Book.txt |
| 履歴 `save one latest` から `save o`、Ctrl-F Enter | o だけ | one と latest |
| 同じ履歴で Alt-F Enter | one だけ | 同左 |
| `save Boo` で Alt-F | Book.txt と区切りの空白 | Book まで |
| `cd B`、Beta/ の下が Child/ だけ、履歴なしで → | Beta/ まで。次の薄い候補が Child/ | Beta/Child/ まで |
| 薄い表示のまま Enter | 入力済みの部分だけ実行 | 同左 |

行途中の Ctrl-F は1文字進む。問題は行末に限定される。Ctrl-F と → はどちらも [forward-char](../src/editor/bindings.rs#L38) だが、[右矢印以外の分岐](../src/editor.rs#L1720) が先に処理し、[候補採用](../src/editor.rs#L2030) に届かない。Bash 標準にはこの薄い表示がない。Ctrl-F を → と揃える根拠は強い。Ctrl-E と End は、行末へ移動したいだけの操作にもなるため別に判断したい。Alt-F の引数単位はガイドどおり。

## 3. パス補完は bash-completion の有無で変わる

同じディレクトリ、同じ入力で Tab を1回押した結果。両方に同じ Homebrew 版 2.18.0 を読み込んだ。Bash は GNU Bash 5.3.20。

| 入力 | Tonari 単体 | Tonari ＋ 定義 | Bash ＋ 定義 |
|---|---|---|---|
| `cd ~` | そのまま、Enter でホーム | **`cd \~` となり Enter で失敗** | そのまま、ホームへ |
| `ls ~` | ホームを一覧 | `ls \~` で失敗 | ホームを一覧 |
| `cd ~ro` | — | `cd \~root` | `cd ~root/`。移動権限は別 |
| `cd ~/Pr` | `~/Projects/` | 同左 | 同左 |
| `ls ~/Pr` | `~/Projects/` | 変化なし | `~/Projects/` |
| `cd $HOME/Pr` | `$HOME/Projects/` | 変化なし | `$HOME/Projects/` |
| `cd "M` | `"My Folder"/` | 変化なし。Enter で継続行 | `"My Folder"/` |
| `cd My\ F` | `My\ Folder/` | 変化なし。Enter で My F を探す | `My\ Folder/` |
| `ls "Boo`、`ls My\ Fi` | 補完成功 | ともに変化なし | Book.txt、My File に補完 |
| `ls 'Boo`、`ls ./Boo` | 補完成功 | 補完成功 | 補完成功 |

`cat ~/Pr` と `ls $HOME/Pr` も定義ありで Bash だけが補えた。チルダに Tab を押してから `/P` と続けても、先頭に残ったバックスラッシュでホーム展開が止まる。先に `~/` まで書くことで回避できたのは cd。ls には通用しない。

- [候補の引用処理](../src/complete.rs#L1725) は候補にスラッシュが含まれるときだけ先頭のチルダを保つ。ユーザー名候補の共通部分が `~` だとエスケープする。実在する同名ファイルとホーム展開の区別が必要。
- 引用と空白については、独立レビューでも補完関数内の `compgen -f` で再現した。[compgen](../src/completion_spec.rs#L1151) から [候補生成](../src/completion_spec.rs#L746) へ文脈なしで渡ると引用解除を通らない。通常のコマンド行で compgen だけを試しても差を見落とす。変数・チルダ付きの不一致がすべて同じ原因かは未確認。
- 定義を読むと `cd B` や `cd ..` の薄い表示自体が消える場合もある。[補完関数の扱い](../src/completion_spec.rs#L1396) では、入力中に任意の関数を実行せず、通常候補へのフォールバック指定がなければ推測を控える。これは意図した制限。Tab でも正しい候補が出ない問題とは分けて考えたい。

## 4. ドット、スラッシュ、連続 Tab

- **`cd ..` Tab Tab と `cd ../` Tab は同じ行に見えても状態が違う。** 親に複数候補がある場合、前者は1回目で `../`、2回目で先頭を選択済み。Enter は子の挿入。後者は一覧のみで Enter は親へ移動。fish は両方とも一覧のみ。Tonari は [直前のキーが補完か](../src/editor.rs#L1639) を使い、[2回目の処理](../src/editor.rs#L1893) で補完対象の階層が変わったかを区別しない。単一候補なら `cd B` Tab Tab は Beta/Child/ まで進み、fish と一致する。
- **`cd ./` の薄い先頭と一覧の先頭が違う。** .hidden/ があると、単体の → は Alpha/、Tab ↓ Enter は .hidden/。fish はどちらも Alpha/。[薄い表示](../src/complete/inline.rs#L475) は明示的なドットを要求する。Tab は Readline の隠しファイル設定に従い、`bind 'set match-hidden-files off'` で一覧の先頭も Alpha/ になった。Bash 互換の設定と表示順の整合性は別の判断になる。
- `cd .` は単体では → で `./`、Tab では `./`、`../`、`.hidden/`。定義ありでは隠しディレクトリが1件なら Bash も Tonari も `.hidden/` に直行した。`cd ..` Tab、`cd ../S` Tab、`cd ./B` Tab はそれぞれ `../`、`../Sibling/`、`./Beta/` で正常。
- Beta/ へのリンク Link で `cd L` Tab は単体の Tonari と Bash では Link、定義ありと fish では Link/。単体でも Link まで打って Tab ならスラッシュが付いた。日本語の `cd 日` から `日本語/` も正常。

## 5. 選択中、キャンセル、履歴

| 場面 | Tonari の実測 | fish との関係 |
|---|---|---|
| `cd A` Tab | 共通部分 Alp と一覧。文字は入力行へ。Enter で Alp を実行して失敗 | 共通部分と一覧は同じ |
| そこから ↓ または Tab | 先頭を選び filter 欄へ | fish も先頭を選ぶ |
| 選択中に X、空白、Backspace | 絞り込み文字を編集。0件で Enter を押しても実行しない | fish は候補を入力行へ取り込んで追記・削除 |
| 選択中の ← → | 選択が動かない | fish は横の候補へ |
| Tab または ↓ を繰り返す | 末尾で止まる。Shift-Tab と ↑ は先頭で止まる | fish の2候補では Tab で先頭に循環 |
| 選択中に Esc | 共通部分 Alp へ。Ctrl-_ で元の A に戻る | fish も Esc で Alp に戻る |
| 選択中に Ctrl-C | 行全体を破棄して新しいプロンプト | Tonari で確認 |
| 選択中に Enter | 挿入のみ。もう一度 Enter で実行。挿入直後の Ctrl-_ は Alp に戻る | 挿入と実行の分離は同じ |

絞り込みは [明記された独自機能](compatibility.md)。特に ↓ の直後、選んだディレクトリの続きを打つつもりで X を押すと、候補が消える。↓ を通常の選択、2回目の Tab を絞り込みとする案なら、既存の絞り込みを残せる。

通常の ↑↓ も3者で異なる。履歴を古い順に `save one older`、`save two`、`save one latest`、`echo last` とした。

- 空行から ↑↑↓↓ は3者とも最新、1件前、最新、空行。`save o` から ↑ は Tonari が最新の前方一致、Bash が echo last、fish が薄く見えている最新候補を飛ばして save one older。行頭以外の `one` から ↑ では fish だけが save one latest を検索できた。
- Tonari の Ctrl-P/N は時系列。↑ で呼んだ行を編集すると ↓ で元の下書きに戻らず編集内容が残る。未編集なら行途中のカーソル位置も戻る。保存済み履歴を読んだ新規セッションでも確認。別ディレクトリで存在しない `cat Book.txt` は薄く出なくても ↑ では呼べた。
- 空行から Ctrl-R、one、Enter は Tonari と Bash が即実行、fish は編集行へ挿入。Tonari でも検索中に Tab を挟めば選択・挿入で止まり、Ctrl-G は検索前の下書きへ戻る。こちらもガイド記載の差。

## 6. 行途中とコマンド固有の補完

`save Book.txt` の Book と .txt の間で Tab、Enter を押すと **Tonari と Bash の両方で Book.txt.txt が渡った**。fish は Book.txt のまま。[置換範囲](../src/complete.rs#L1490) はカーソル右の引用符やスラッシュを考慮するが、同じ拡張子は残る。別引数の `save Boo X` で Boo 直後の Tab は Book.txt と X を保った。

Git と gh の配布定義を明示的に読み込むと、Tonari は `git sta` で stage / stash / status、`git che` で checkout / cherry / cherry-pick を表示。`git --ver`、`gh iss`、`gh pr che` の共通部分は Bash と同じ --version、issue、pr check になった。今回の環境では bash-completion 本体だけで `git che` は両者とも補えなかった。

独立レビューの指摘を次の関数で再確認した。補完関数の引数と Enter 後の引数を別々に記録した。

```bash
save() { printf 'ARG<%s>\n' "$@"; }
cmd() { save "$@" >args; }
ns:cmd() { cmd "$@"; }
_cb() { printf '%s|%s|%s\n' "$1" "$2" "$3" >ctx; COMPREPLY=(winner); }
complete -F _cb cmd ns:cmd
```

| Tab 直前 | Tonari | Bash |
|---|---|---|
| `ns:cmd x` | 関数の $1 が ns | ns:cmd |
| `cmd a"b` | $2 が `a"b`、実引数 winner | $2 が b、実引数 awinner |
| `cmd a@abc` | $2 が abc、実引数 a@winner | $2 が @abc、実引数 awinner |
| `cmd 2>&1 x`、`cmd &>file x` | 補完関数を呼ばず x | 同左。両者とも `2>file` なら winner |

[コマンド名の取り出し](../src/completion_spec.rs#L996) と [現在語の分割](../src/complete.rs#L348) が調査箇所。リダイレクト後も同じコマンドの引数なので、両者一致でも要検討。

## 検証条件と限界

macOS arm64、Tonari 0.2.4 `f97aab45e5937cade8ee0a83786213a67c95fa8c` の `target/release/tonari`、Homebrew Bash 5.3.20、fish 4.9.3。別の一時 HOME、空の INPUTRC、標準 Emacs、xterm-256color の疑似端末でキーを送り、表示、カーソル、引数、pwd を照合。インストール済み `/opt/homebrew/bin/tonari` 0.2.4 はビルドしたファイルとバイト列が異なる。そちらでも `save Boo` の Ctrl-F、`cd A` Tab ↑、定義ありの `cd ~`、`ls ~/Pr`、`cd "M` の Tab を再現。ユーザーの実際の rc、端末アプリ独自の割り当て、vi モード、Linux、GNU 側の内部原因は未確認。初回の一括試験で大文字・小文字だけ違うログ名が衝突したため別名で再取得し、一部の Bash 端末の終了待ちが止まった試行は中断し、比較に使う操作は別試行で確認した。

再現には空の一時 HOME で次を用意する。作業場所を Work にして、定義ありの試行だけ `source /opt/homebrew/opt/bash-completion@2/share/bash-completion/bash_completion` を実行する。Git は `/Library/Developer/CommandLineTools/usr/share/git-core/git-completion.bash`、gh は `/opt/homebrew/etc/bash_completion.d/gh` を使用した。

```bash
mkdir -p ~/Projects ~/Sibling ~/Work/{Alpha,Alps,Beta/Child,.hidden,'My Folder',日本語}
cd ~/Work
touch Apple.txt Book.txt 'My File' .secret test.txt test.txt.bak
ln -s Beta Link
save() { printf 'ARG<%s>\n' "$@"; }
```

既存の対話レビューと関連109件が成功。最初の Python 3.9 では短い端末の試験が termios.tcsetwinsize 未提供で止まり、3.13 で再実行した。[キー応答の実測](benchmarks.md#completion-keys-20261215) は静的候補などに限定。今回の操作差は待ってからキーを送っても再現する。

```sh
python3 tests/review_interactive.py target/release/tonari /opt/homebrew/bin/bash
REFERENCE_BASH=/opt/homebrew/bin/bash /opt/homebrew/bin/python3.13 tests/shell.py target/release/tonari -k completion -k first_tab -k picker -k queued_tab -k cd_home_tab -k tab_explicit_dot -k history -k suggestion
```

# Tonari 利用ガイド

[English](guide.md)

## Tonari 専用の設定

`TONARI_COMMAND_CORRECTION=0` などの対話用設定は `~/.config/tonari/rc` に書けます。Tonari はログインプロファイルまたは `~/.bashrc` のあとにこのファイルを読みます。`XDG_CONFIG_HOME` が絶対パスなら `$XDG_CONFIG_HOME/tonari/rc` を使い、空や相対パスならホームディレクトリの既定の場所を使います。

非対話のスクリプトや `-c` コマンドには、親で export した設定が引き継がれます。rc の自動読み込みは通常の対話起動が対象です。`--norc`、`--rcfile`・`--init-file` によるファイル指定、`sh`・POSIX・特権モードでは省略します。

<a id="editing"></a>

## 入力と履歴

補完と履歴の一覧では、UTF-8 環境で選択行に `»` を表示します。それ以外の環境や `TERM=dumb` では `>` を使います。文字が欠けたり列がずれたりする場合は、Tonari の rc に `TONARI_ASCII_MARKER=1` と書くと `>` に固定できます。

カラー端末で `echo 'a | b' | cat` と入力すると、引用符の中の文字列とパイプが別の色で見えます。変数、リダイレクト、コメントも色分けします。手を止めると、先頭に直接書いたコマンドが見つかるかを確認し、単語を区切った後で見つからない名前を赤で表示します。`cd`、`pushd`、`cat`、`ls`、`less` に続く単純なパスが存在すれば下線が付きます。構文の色だけを切るには Tonari の rc に `TONARI_SYNTAX_HIGHLIGHT=0` と書きます。空でない `NO_COLOR` で補完の色もまとめて切れます。8 KiB を超える入力は、大きな貼り付けでもすぐに編集できるよう単色で表示します。

| キー | 操作 |
|---|---|
| → / Ctrl-F / Ctrl-E / End / Alt-F | 行末で画面に収まっている候補を取り込みます。Alt-F は引用符を含む次の引数までです。行の途中で Alt-F を押すと次の単語に移動します。 |
| ↑ / ↓ | カーソルより左の文字列を接頭辞にして、起動時に保存されていた履歴と、この端末で実行した履歴をたどります。空行では時系列順です。最新の一致からさらに ↓ を押すと元の入力とカーソル位置に戻ります。 |
| Ctrl-R | 共有履歴を検索します。空白も検索文字です。一致したら Enter で実行し、失敗時は編集に戻ります。Tab で語順を問わない一覧を開き、Enter で選んだ行を挿入します。 |
| Tab / Alt-? | パスやコマンド固有の候補の共通部分を補い、入力行の下に候補を表示します。もう一度 Tab・↓・Ctrl-N で先頭、Shift-Tab・↑・Ctrl-P で末尾を選び、そのまま続きを打てます。Ctrl-S で絞り込み、再度 Ctrl-S で結果を残して入力行に戻ります。Esc・Ctrl-G で選択を取り消します。選択中の Enter で入力行に取り込み、次の Enter で実行します。Alt-? で候補を列にそろえて表示します。パスはディレクトリごとに前方一致で省略できます。たとえば `s/b/c/ker` で `src/backend/cuda/kernel.cu` を補完できます。 |
| Alt-↑ / Alt-↓ | カーソル位置の語を含む履歴の単語をたどります。たとえば以前使った引数が `build/config.toml` なら、別のコマンドで `conf` と打って Alt-↑ で呼び戻せます。小文字の検索語は大文字にも一致し、大文字を含む検索語は綴りどおりに探します。Alt-↓ で元の語とカーソル位置に戻れます。 |
| Alt-. | 直前のコマンドの末尾引数を引用符ごと挿入します。続けて押すと一つ古いコマンドの引数に替わります。 たとえば `less 'research notes.txt'` の後、`rg ERROR ` と入力して Alt-. を押すと、そのファイル名を再利用できます。 |
| Alt-Enter | カーソル位置に改行を挿入します。↑/↓ でほかの行を編集でき、Ctrl-_ で改行を取り消せます。Enter で入力全体を送信します。 |
| Ctrl-_ / Ctrl-X Ctrl-U | 標準の Emacs キーマップで編集を一手戻します。履歴候補や補完の採用、複数行の貼り付けは一回で戻せます。 |
| Ctrl-Space, Alt-W, Ctrl-Y | 範囲の始点を置き、選択範囲をコピーして貼り付けます。Insert で上書きモードを切り替えます。ブラケットペースト対応端末では複数行を貼り付けた後も Enter まで編集できます。 |
| Alt-← / Alt-→ | 空のプロンプトで、このシェルで訪れたディレクトリを前後に移動します。 |

行末では、まず入力と一致する履歴を探します。初めて入力するコマンドにも、今あるディレクトリやファイル、PATH 上のコマンド、変数名、Bash の `complete -W` で登録した単語の続きを薄く表示します。`Projects/` と `Pictures/` がある場所なら、`cd Pr` を `cd Pi` に直すと候補も切り替わります。→ で通常のファイル名や登録済みの単語を取り込むと、次の引数を続けて打てます。ディレクトリや `complete -o nospace` の候補では同じ引数を続けられます。Enter は入力・確定済みの行を実行します。Bash 用の補完関数は Tab で呼び出します。

単純な `cd` や `cat` の履歴候補では、対象が今の場所にあるかを確認します。削除済みの対象を含む行も履歴検索で呼び戻せます。複数行の入力では、↑↓ で入力中の前後の行に移動できます。Ctrl-P・Ctrl-N は時系列順の履歴移動です。

Tab の一覧は最大8行4列です。同じ親ディレクトリは表示上省略することがありますが、選ぶとパス全体が入ります。複数の候補から選択中は1列でも矢印キーで候補を移動し、PageUp・PageDown でページを送れます。絞り込みを編集中の左右キーは検索文字列内を移動します。Tab で候補がなければ端末のベルを鳴らします。

Alt-? は100件以上で表示するか確認します。`bind 'set completion-query-items 50'` なら50件から確認し、0なら確認を省きます。`bind 'set page-completions on'` でページごとに止まり、スペースで続行、q で終了します。

一覧ではディレクトリに `/`、実行ファイル・組み込みコマンド・関数・エイリアスに `*` が付きます。組み込みの `.` と `:` は印を省きます。通常のファイルや Git のブランチなどの候補は元の名前で表示します。表示用の `*` と色は入力行に入りません。ディレクトリ選択時の末尾の `/` は従来どおり `mark-directories` の設定に従います。カラー端末の既定色は macOS の `ls -G`、Linux の GNU `ls --color` に合わせています。配色を変えている場合は `LS_COLORS` の `di`・`ex`・`fi`、または BSD の `LSCOLORS` のディレクトリ色・実行色を使います。`NO_COLOR=1` や `bind 'set colored-stats off'` で色を、`bind 'set visible-stats off'` で追加の印を消せます。

対話中に `gti log -- "a b"` のような単純なコマンドを入力して名前が見つからず、隣り合う2文字の入れ替えで `git` だけが見つかると、次のプロンプトに訂正後の行が薄く表示されます。→ で編集行に取り込み、Enter で実行します。候補が見えているだけなら Enter は空行です。文字入力や履歴操作で候補を消せます。`TONARI_COMMAND_CORRECTION=0` で無効にできます。

`command_not_found_handle` を定義しているときは、その関数が処理します。Pay Respects の標準設定でも同様です。Tonari の候補と Pay Respects の手動コマンド `f` を併用する場合は、`~/.bashrc` で `eval "$(pay-respects bash --alias --nocnf)"` を使えます。標準設定から切り替えるときは既存の初期化行を置き換えて、新しいシェルを開きます。[Pay Respects の設定](https://github.com/iffse/pay-respects#how-to-pay-respects)

既定では、`$XDG_STATE_HOME/tonari` または `~/.local/state/tonari` に保存した履歴をセッション間で共有します。`HISTFILE` に別のファイル名を指定すると、独立したプレーンテキストの履歴を使います。

### Starship

インストール済みの Starship をプロンプトに使うには、対話用の `~/.bashrc` に次の行を追加します。

```bash
eval "$(starship init bash)"
```

Starship 1.27.0 では、`eval "$(starship init bash --print-full-init)"` と書くと同じ Bash 用の設定を読み込みつつ、初期化時の Starship 起動が1回減ります。[Starship の実測値](benchmarks.md#starship-filter)

## パイプラインの終了状態と `wait`

`pipefail` は既定でオフです。パイプラインの終了状態には最終段の値を使います。`set -o pipefail` を指定すると、失敗した段のうち右端の終了値を返し、全段が成功すれば 0 を返します。どちらの規則を使うかはパイプラインの起動時に決まります。

```bash
set -o pipefail
(exit 19) | (exit 7) | true &
job=$!
set +o pipefail
wait "$job"
printf '%s\n' "$?"   # 7
```

バックグラウンドのパイプライン全体の結果を受け取るには、起動直後の `$!` を保存して `wait "$job"` で待ちます。引数なしの `wait` はすべてのバックグラウンドジョブの完了を待ち、正常に待ち終えると 0 を返します。

途中段の PID を指定すると、Tonari はその段の終了時点でその終了値を返します。上の例で先頭段の PID を先に待てば 19、その後に `wait "$job"` を実行すれば 7 です。[Bash との比較と検証](compatibility.md#launch-status-speed)

<a id="build"></a>

## ビルドとテスト

配布用ビルドでは Rust のツールチェーンの版を固定し、標準ライブラリも Tonari と一緒に最適化します。対象の OS・CPU 上で次を実行してください。Linux ではバイナリ検査用に binutils も必要です。スクリプトは Linux では musl を静的リンクした PIE であること、macOS では arm64 実行ファイルのリンク先を確認します。

```sh
case "$(uname -s)" in
  Darwin) target=aarch64-apple-darwin ;;
  Linux) target="$(uname -m)-unknown-linux-musl" ;;
esac
rustup toolchain install nightly-2026-11-20 --profile minimal --component rust-src --target "$target"
case "$target" in
  aarch64-apple-darwin|x86_64-unknown-linux-musl)
    rustup component add --toolchain nightly-2026-11-20 llvm-tools-preview ;;
esac
binary=$(tools/build-release.sh)
"$binary" --noprofile --norc
```

macOS arm64 と Linux x86-64 の配布ビルドでは、計測用にビルドした Tonari で短いシェルスクリプトを実行し、その実行回数を使って配布版をコンパイルします。使用したプロファイルのパスは標準エラーに表示され、`$CARGO_TARGET_DIR/release-profiles/<target>/`（既定は `target` 以下）に SHA-256 を名前として保存されます。サイズ比較 CI の成果物にも同じファイルが含まれます。ハッシュ表の初期値は起動ごとに変わるため、同じバイナリを再現するときはリビジョン、ツールチェーン、フラグをそろえ、保存したプロファイルを指定します。

```sh
TONARI_PGO_PROFILE=/path/to/saved.profdata tools/build-release.sh --offline
```

ビルドスクリプトは `CARGO_TARGET_DIR` が未設定のとき、Python 3 で Cargo が解決した出力先を取得します。オフラインでは、手元に用意したツールチェーンと Cargo の依存キャッシュを使います。`tools/build-release.sh --host-toolchain` はインストール済みのコンパイラと標準ライブラリでビルドします。

開発時は `cargo build --locked` でビルドし、`cargo test --locked` で単体テストを実行できます。シェル・端末の回帰試験では GNU Bash 5.2 または 5.3 を比較対象にします。先にリリース版の実行ファイルをビルドしてください。[ソースからのビルド手順](../README.ja.md#インストールして試す)

macOS 標準の Bash は 3.2 です。Homebrew で新しい Bash をインストールしている場合は、次のように `REFERENCE_BASH` で選べます。

```sh
REFERENCE_BASH="$(brew --prefix bash)/bin/bash" python3 tests/shell.py target/release/tonari
```

Linux で `/bin/bash` が対象の版であれば、`python3 tests/shell.py target/release/tonari` で実行できます。[互換性検証](compatibility.md)

# Tonari 利用ガイド

[English](guide.md) · [インストール](../README.ja.md#インストールして試す) · [編集キー](#editing) · [補完](#completion) · [ログインシェル](#login) · [スクリプト](#scripts) · [ビルド](#build)

<a id="startup"></a>

## 起動ファイル

| 起動方法 | 読み込み順 |
|---|---|
| 対話・非ログイン | `~/.bashrc` |
| ログイン | `/etc/profile` → `~/.bash_profile`、`~/.bash_login`、`~/.profile` のうち最初に読めるもの |

ログイン時にも `~/.bashrc` を使う場合は、ログインプロファイルに追加します。

```bash
if [ -n "${BASH_VERSION-}" ] && [ -r "$HOME/.bashrc" ]; then
    . "$HOME/.bashrc"
fi
```

<a id="settings"></a>

### Tonari 専用の設定

- 通常の対話起動時は、上記の後に `~/.config/tonari/rc` を読み込みます。
- `XDG_CONFIG_HOME` が絶対パスなら `$XDG_CONFIG_HOME/tonari/rc` を使います。
- 読み込みを省く条件は `--norc`、`--rcfile`、`--init-file`、sh・POSIX・特権モード、非対話実行です。

| 設定 | 効果 |
|---|---|
| `TONARI_ASCII_MARKER=1` | 選択行の印を `»` から `>` に変更。非 UTF-8 環境や `TERM=dumb` では既定 |
| `TONARI_SYNTAX_HIGHLIGHT=0` | 構文の色分けを無効化 |
| `TONARI_COMMAND_CORRECTION=0` | コマンド名の訂正候補を無効化 |
| `NO_COLOR=1` | 構文と補完の色を無効化 |

存在しないコマンドは赤、`cd`・`pushd`・`cat`・`ls`・`less` の引数にある既存の単純なパスは下線で表示します。8 KiB を超える入力は単色です。

<a id="editing"></a>

## 入力と履歴

既定は Bash と同じ Emacs モードです。

- カーソル移動は Ctrl-A / Ctrl-E（行頭・行末）、Ctrl-B / Ctrl-F（左・右に1文字）。
- 切り取りは Ctrl-U / Ctrl-K / Ctrl-W、貼り付けは Ctrl-Y。取り消しは Ctrl-_ または Ctrl-X Ctrl-U。

### 入力候補と履歴検索

| キー | 操作 |
|---|---|
| → / Ctrl-F / Ctrl-E / End | 行末で薄い候補を取り込む |
| Alt-F | 行末では次の引数だけ引用符ごと取り込む。行の途中では次の単語へ移動 |
| ↑ / ↓ | カーソルより左の文字列で始まる履歴をたどる。複数行ではまず行間を移動 |
| Ctrl-P / Ctrl-N | 時系列順に履歴をたどる |
| Ctrl-R | 空白を含めて共有履歴を検索。Enter で一致した行を**実行** |
| Ctrl-R → Tab | 語順を問わず検索。Enter で選択行を**挿入**、Ctrl-G で元の入力に戻る |
| Alt-↑ / Alt-↓ | 入力中の語を含む履歴の単語をたどる。`conf` → `build/config.toml` |
| Alt-. | 直前のコマンドの末尾引数を引用符ごと挿入。繰り返すとさらに前の引数へ |
| Alt-Enter | 改行を挿入。Enter で入力全体を送信 |
| Ctrl-Space → Alt-W → Ctrl-Y | 範囲の始点を設定 → コピー → 貼り付け |
| Insert | 上書きモードを切り替える |
| Alt-← / Alt-→ | 空の入力行で、このセッションのディレクトリ履歴を移動 |

- 共有履歴は `$XDG_STATE_HOME/tonari` または `~/.local/state/tonari` に保存。別の `HISTFILE` を指定すると独立したテキスト履歴に切り替わります。
- Alt-↑ の検索語に大文字を含めると、大文字と小文字を区別します。Alt-↓ で元の語に戻れます。
- ブラケットペースト対応端末では、複数行を貼り付けても Enter まで編集できます。

### 入力候補とコマンドの訂正

- `Projects/` があれば、履歴が空でも `cd Pr` に続く `ojects/` が薄く表示されます。→ で取り込むと `cd Projects/` になります。
- 行末の候補は履歴を優先。ほかにファイル、ディレクトリ、`PATH` 上のコマンド、変数、`complete -W` の単語を表示します。補完関数は Tab で呼び出します。
- **Enter は確定済みの部分だけを実行**します。ディレクトリや `complete -o nospace` の候補を取り込むと、同じ引数を続けて入力できます。
- `cd`・`cat` の対象が存在しない場合、その行は入力候補から外れます。履歴検索では引き続き探せます。
- `gti log` のように隣り合う2文字を入れ替えて候補が1つに決まると、次のプロンプトに訂正案が出ます。→ で取り込むか、文字入力や履歴操作で消します。

<a id="completion"></a>

### Tab 補完

| キー | 操作 |
|---|---|
| Tab | 共通部分を補い、候補を最大8行4列で表示。一致なしならベル |
| もう一度 Tab / ↓ / Ctrl-N | 先頭から選択 |
| Shift-Tab / ↑ / Ctrl-P | 末尾から選択 |
| 矢印 / PageUp / PageDown | 候補間を移動 / ページ移動 |
| Ctrl-S | 絞り込み。← → で検索語内を移動。再度 Ctrl-S で結果を残して入力行へ |
| Enter | 選択を確定。次の Enter で実行 |
| Esc / Ctrl-G | 選択を取り消す |
| Alt-? | 全候補を列にそろえて表示 |

- 選択中に文字を打つと、その候補に続けて入力できます。
- パスは各階層で省略できます（`s/b/c/ker` → `src/backend/cuda/kernel.cu`）。一覧で省略した親ディレクトリも選択時に入ります。
- `/` はディレクトリ、`*` は実行ファイル・組み込み・関数・エイリアス（`.` と `:` を除く）。`*` は表示専用で、`/` の挿入は `mark-directories` に従います。
- 配色は macOS の `ls -G`、Linux の `ls --color` に準拠。`LS_COLORS`（`di`・`ex`・`fi`）と BSD の `LSCOLORS`（ディレクトリ・実行ファイル）に対応します。

| 設定例 | 効果 |
|---|---|
| `bind 'set completion-query-items 50'` | Alt-? で50件から確認。既定は100、0で確認なし |
| `bind 'set page-completions on'` | ページごとに停止。Space で続行、q で終了 |
| `bind 'set colored-stats off'` | 補完の色を無効化 |
| `bind 'set visible-stats off'` | 補完の種別記号を非表示 |

<a id="starship"></a>

### ツール連携

`~/.bashrc` で Bash 用の設定を使えます。[検証結果](benchmarks.md#tool-hooks)

- **nvm** — `nvm.sh` を読み込んで `nvm use` を実行。
- **GitHub CLI** — Bash 用補完を読み込むと `gh iss` + Tab で `gh issue` に補完。
- **[Pay Respects](https://github.com/iffse/pay-respects#how-to-pay-respects)** — `command_not_found_handle` が Tonari の訂正より優先。手動の `f` だけ併用するなら初期化行を `eval "$(pay-respects bash --alias --nocnf)"` に置き換えて再起動。
- **Starship** — `~/.bashrc` に `eval "$(starship init bash)"` を追加。
  - [Starship 1.27.0](benchmarks.md#starship-filter) では `eval "$(starship init bash --print-full-init)"` で起動を1回削減。

<a id="login"></a>

## ログインシェルにする

1. `echo "$SHELL"` で元のパスを控えます。
2. インストール方法に合う行を実行します。末尾の `bash` はツール連携用の名前です。システムの `/bin/bash` は変わりません。

| インストール方法 | 実行するコマンド |
|---|---|
| Homebrew | `login_shell="$(brew --prefix tonari)/libexec/tonari/bash"` |
| APT / RPM | `login_shell=/usr/libexec/tonari/bash` |
| `sudo ./tools/stage.sh target/release/tonari /usr/local` | `login_shell=/usr/local/libexec/tonari/bash` |

3. 同じ端末でバージョンとパスを確認します。

```sh
"$login_shell" --version && printf '%s\n' "$login_shell"
```

4. `tonari` のバージョンが表示されたら、パスを登録してログインシェルを切り替えます。

```sh
grep -Fxq "$login_shell" /etc/shells || printf '%s\n' "$login_shell" | sudo tee -a /etc/shells
grep -Fx "$login_shell" /etc/shells && chsh -s "$login_shell"
```

5. ログインし直し、`echo "$SHELL"` で登録したパスを確認します。

- 元に戻すには `chsh -s` に元のパスを指定し、再ログインします。
- 子シェルの `$SHELL` は親の値を継承します。`echo "$BASH_VERSION"` の末尾が `-tonari` なら Tonari です。

<a id="scripts"></a>

## スクリプトの実行

- 1回だけなら `tonari ./build.sh`。先頭行のオプションは `tonari -e ./build.sh` のように明示します。
- ソースからビルドした直後は `./target/release/tonari ./build.sh`。
- 常に Tonari を使うスクリプトは先頭行を `#!/usr/bin/env tonari` にします。

### `#!/usr/bin/env bash` で Tonari を使う

この設定は、**同じ `PATH` で `bash` を探すすべてのプログラム**に影響します。`#!/bin/bash` のように絶対パスを指定したスクリプトは引き続きシステムの Bash で動きます。

ソースビルドの場合のみ、先に専用の `bash` をインストールします。

```sh
./tools/stage.sh target/release/tonari "$HOME/.local"
```

[Tonari の rc](#settings) に該当する1行を追加します。

| インストール先 | 設定 |
|---|---|
| Homebrew（標準） | `export PATH="/opt/homebrew/opt/tonari/libexec/tonari:$PATH"` |
| APT / RPM | `export PATH="/usr/libexec/tonari:$PATH"` |
| `~/.local` | `export PATH="$HOME/.local/libexec/tonari:$HOME/.local/bin:$PATH"` |
| `/usr/local` | `export PATH="/usr/local/libexec/tonari:$PATH"` |

- Homebrew のインストール先が異なる場合は `brew --prefix tonari` の出力に合わせます。
- Tonari を起動し直し、`command -v bash` の末尾が `/libexec/tonari/bash` なら設定完了です。
- CI の1ジョブだけなら `PATH="$HOME/.local/libexec/tonari:$PATH" ./build.sh`。

## パイプラインの終了状態と `wait`

`pipefail` は**パイプライン起動時**の設定が有効です。

- オフ（既定）なら最終段の終了値。
- オンなら失敗した右端の段の終了値。全段成功なら 0。

```bash
set -o pipefail
(exit 19) | (exit 7) | true &
job=$!
set +o pipefail
wait "$job"
printf '%s\n' "$?"   # 7
```

- `wait "$job"` はパイプライン全体の結果（上の例では 7）。
- 途中段の PID を渡すと、その段の終了時にその終了値を返します（先頭段なら 19）。
- 引数なしの `wait` は全ジョブを待ち、正常終了時は 0。[Bash との比較](compatibility.md#launch-status-speed)

<a id="build"></a>

## ビルドとテスト

- 開発用は `cargo build --locked` と `cargo test --locked`。
- 配布用は対象の OS・CPU 上で標準ライブラリも最適化。Linux では binutils で静的 musl PIE、macOS では arm64 版のリンク先を検査します。
- x86-64 の既定は配布スクリプトが x86-64-v3、Debian・RPM 版が汎用 x86-64。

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

<details>
<summary>配布ビルドのオプションと PGO</summary>

- `--host-toolchain` はインストール済みのコンパイラと標準ライブラリを使用。
- `--offline` は手元のツールチェーンと Cargo キャッシュを使用。
- `CARGO_TARGET_DIR` が未設定なら Python 3 で Cargo の出力先を取得。
- macOS arm64・Linux x86-64 では PGO を使用。プロファイルは `$CARGO_TARGET_DIR/release-profiles/<target>/`（既定は `target` 以下）とサイズ比較 CI の成果物に保存。

再現時はリビジョン、ツールチェーン、フラグをそろえ、保存済みのプロファイルを指定します。

```sh
TONARI_PGO_PROFILE=/path/to/saved.profdata tools/build-release.sh --offline
```

</details>

### 回帰試験

`cargo build --release --locked` の後、GNU Bash 5.2 または 5.3 と比較します。macOS では Homebrew 版を優先し、`REFERENCE_BASH` で参照先を指定できます。

```sh
python3 tests/shell.py target/release/tonari
```

[互換性の検証](compatibility.md)

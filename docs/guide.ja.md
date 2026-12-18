# Tonari 利用ガイド

[English](guide.md) · [インストール](install.ja.md) · [補完](#completion) · [履歴](#editing) · [Bash 設定](#startup) · [ログインシェル](#login) · [スクリプト](#scripts) · [env bash](#env-bash) · [ビルド](#build)

<a id="completion"></a>

## 入力候補と Tab 補完

- `Projects/` がある場所で `cd Pr` と打つと、履歴が空でも `ojects/` が薄く表示されます。
- 行末で → または Ctrl-F / Ctrl-E / End を押すと候補全体を、Alt-F で次の引数だけを取り込めます。**Enter は入力済みの部分だけを実行します。**
- `cat s/b/c/ker` + Tab で `cat src/backend/cuda/kernel.cu` のように途中のディレクトリも補えます。

| キー | 候補が複数あるとき |
|---|---|
| Tab | 共通部分を補い、入力行の下に候補を表示 |
| もう一度 Tab / ↓ / Ctrl-N | 先頭から選択 |
| Shift-Tab / ↑ / Ctrl-P | 末尾から選択 |
| 矢印 / PageUp / PageDown | 候補間を移動 / ページ移動 |
| Ctrl-S | 候補を絞り込む。再度押すと結果を残して入力行へ |
| Enter | 選択を確定。もう一度 Enter で実行 |
| Esc / Ctrl-G | 選択を取り消す |
| Alt-? | 全候補を列にそろえて表示 |

選択中にそのまま続きを打てます。薄い候補は履歴を優先し、補完関数は Tab で呼び出します。

<details>
<summary>候補の色・記号と一覧の設定</summary>

- `/` はディレクトリ、`*` は実行ファイル・組み込み・関数・エイリアス（`.` と `:` を除く）。`*` は表示専用で、`/` の挿入は `mark-directories` に従います。
- 配色は macOS の `ls -G`、Linux の `ls --color` に準拠。`LS_COLORS`（`di`・`ex`・`fi`）と BSD の `LSCOLORS`（ディレクトリ・実行ファイル）に対応します。

| 設定例 | 効果 |
|---|---|
| `bind 'set completion-query-items 50'` | Alt-? で50件から確認。既定は100、0で確認なし |
| `bind 'set page-completions on'` | ページごとに停止。Space で続行、q で終了 |
| `bind 'set colored-stats off'` | 補完の色を無効化 |
| `bind 'set visible-stats off'` | 補完の種別記号を非表示 |

</details>

<a id="editing"></a>

## 履歴と入力

既定のキー操作は Bash の Emacs モードを基本にしています。履歴は端末間で共有します。

| キー | 操作 |
|---|---|
| Ctrl-R → Tab → `ssh 15432` | 両方の語を順不同で検索。Enter で**挿入**、Ctrl-G で元の入力に戻る |
| Ctrl-R | 空白を含めてそのまま検索。Enter で**実行** |
| ↑ / ↓ | カーソルより左の文字列で始まる履歴をたどる |
| Ctrl-P / Ctrl-N | 時系列順に履歴をたどる |
| Alt-↑ / Alt-↓ | `conf` → `build/config.toml` のように履歴から単語を補う |
| Alt-. | 直前のコマンドの末尾引数を引用符ごと挿入。繰り返すとさらに前へ |
| Alt-← / Alt-→ | 空の入力行で、このセッションで訪れたディレクトリを移動 |
| Alt-Enter | 改行を挿入。複数行をまとめて編集 |

- 履歴の保存先は `$XDG_STATE_HOME/tonari` または `~/.local/state/tonari`。別の `HISTFILE` を指定すると独立したテキスト履歴に切り替わります。
- `gti log` のような打ち間違いには、次のプロンプトで `git log` と訂正案が出ることがあります。→ で取り込みます。

<a id="startup"></a>

## Bash の設定を引き継ぐ

- 通常の対話起動では `~/.bashrc` を読み込みます。
- ログイン時は `/etc/profile` の後、`~/.bash_profile`、`~/.bash_login`、`~/.profile` のうち最初に読めるファイルを使います。

<details>
<summary>ログイン時も ~/.bashrc を読み込む</summary>

ログインプロファイルに次の行を追加します。

```bash
if [ -n "${BASH_VERSION-}" ] && [ -r "$HOME/.bashrc" ]; then
    . "$HOME/.bashrc"
fi
```

</details>

<a id="starship"></a>

### ツール連携

`~/.bashrc` では各ツールの Bash 用設定を使えます。[検証結果](benchmarks.md#tool-hooks)

- **nvm** — `nvm.sh` を読み込むと `nvm use` が使えます。
- **bash-completion** — いつもの初期化スクリプトを読み込みます。GitHub CLI の Bash 用補完を読み込むと、`gh iss` + Tab で `gh issue` に補完できます。
- **Starship** — `eval "$(starship init bash)"` を追加します。
- **[Pay Respects](https://github.com/iffse/pay-respects#how-to-pay-respects)** — 手動の `f` と Tonari の訂正候補を併用するには `eval "$(pay-respects bash --alias --nocnf)"` を使います。

<a id="settings"></a>

### Tonari だけに適用する設定

通常の対話起動では、Bash の設定の後に `~/.config/tonari/rc` を読み込みます。`XDG_CONFIG_HOME` が絶対パスなら `$XDG_CONFIG_HOME/tonari/rc` を使います。

| 設定 | 効果 |
|---|---|
| `TONARI_ASCII_MARKER=1` | 選択行の印を `»` から `>` に変更。非 UTF-8 環境や `TERM=dumb` では既定 |
| `TONARI_SYNTAX_HIGHLIGHT=0` | 構文の色分けを無効化 |
| `TONARI_COMMAND_CORRECTION=0` | コマンド名の訂正候補を無効化 |
| `NO_COLOR=1` | 構文と補完の色を無効化 |

読み込みを省く条件は `--norc`、`--rcfile`、`--init-file`、sh・POSIX・特権モード、非対話実行です。

<a id="login"></a>

## ログインシェルにする

> [!NOTE]
> ログインシェルに `…/libexec/tonari/bash` を登録すると、Tonari は `bash` という名前で起動します。実行ファイル名でシェルを判別するツールは、Tonari を Bash として認識し、Bash 用の連携機能をそのまま使えます。

パッケージの `bin/tonari` は `libexec/tonari/bash` へのシンボリックリンクです。どちらも Tonari を起動し、システムの `/bin/bash` はそのまま残ります。

- **ログインシェル** — 再ログイン後に `echo "${SHELL##*/}"` で `bash` と表示されます。`tonari` を直接起動した場合、`$SHELL` は親シェルから引き継ぎます。
- **スクリプト** — Bash のバージョン判定に使う `BASH_VERSION` と `BASH_VERSINFO` に対応しています。`echo "$BASH_VERSION"` の末尾が `-tonari` なら、実行中のシェルは Tonari です。

`echo "$SHELL"` で元のパスを控え、該当する 1 行を実行します。

| インストール方法 | 実行するコマンド |
|---|---|
| Homebrew | `login_shell="$(brew --prefix tonari)/libexec/tonari/bash"` |
| APT / RPM | `login_shell=/usr/libexec/tonari/bash` |
| ソースから | `sudo ./tools/stage.sh target/release/tonari /usr/local && login_shell=/usr/local/libexec/tonari/bash` |

同じ端末でバージョンとパスを確認します。

```sh
"$login_shell" --version && printf '%s\n' "$login_shell"
```

`tonari` のバージョンが表示されたら、パスを登録してログインシェルを切り替えます。

```sh
grep -Fxq "$login_shell" /etc/shells || printf '%s\n' "$login_shell" | sudo tee -a /etc/shells
grep -Fx "$login_shell" /etc/shells && chsh -s "$login_shell"
```

ログインし直し、`echo "$SHELL"` で登録したパスを確認します。元に戻すには `chsh -s` に元のパスを指定し、再ログインします。

<a id="scripts"></a>

## スクリプトの実行

- 1回だけなら `tonari ./build.sh`。先頭行のオプションは `tonari -e ./build.sh` のように明示します。
- ソースからビルドした直後は `./target/release/tonari ./build.sh`。
- 常に Tonari を使うスクリプトは先頭行を `#!/usr/bin/env tonari` にします。

[Bash との違い](compatibility.md#intentional-differences) · [パイプラインと `wait`](compatibility.md#launch-status-speed)

<a id="env-bash"></a>

## `#!/usr/bin/env bash` で Tonari を使う

スクリプトの先頭行を変えずに、`PATH` で Tonari の `bash` を優先できます。[ログインシェル](#login)を変更しただけでは、この設定は有効になりません。

> [!WARNING]
> 常時有効にするのは、Tonari を普段のログインシェルとして使い、手元のスクリプトの動作を確認してからがおすすめです。
> **同じ `PATH` で `bash` を探すすべてのプログラム**に影響します。`#!/bin/bash` は引き続きシステムの Bash を使います。

ソースから手動で導入する場合のみ、先に次を実行します。`$HOME/.local` はインストール先に合わせてください。

```sh
./tools/stage.sh target/release/tonari "$HOME/.local"
```

**1 回だけ試す** — 下表のインストール方法に合わせて、コマンド単位で `PATH` を指定します（APT / RPM の例）。

`PATH="/usr/libexec/tonari:$PATH" ./build.sh`

**常時有効にする** — [Tonari の rc](#settings) に該当する1行を追加します。

| インストール方法 | 設定 |
|---|---|
| Homebrew | `export PATH="/opt/homebrew/opt/tonari/libexec/tonari:$PATH"` |
| APT / RPM | `export PATH="/usr/libexec/tonari:$PATH"` |
| 手動インストール | `export PATH="$HOME/.local/libexec/tonari:$PATH"` |

- Homebrew のインストール先が異なる場合は `brew --prefix tonari` の出力に合わせます。
- Tonari を起動し直し、`command -v bash` の末尾が `/libexec/tonari/bash` なら設定完了です。
- 元に戻すには追加した行を削除し、ログインし直します。

<a id="build"></a>

## ビルドとテスト

開発用は `cargo build --locked` と `cargo test --locked`。

<details>
<summary>配布版のビルドと PGO</summary>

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

- `--host-toolchain` はインストール済みのコンパイラと標準ライブラリを使用。
- `--offline` は手元のツールチェーンと Cargo キャッシュを使用。
- `CARGO_TARGET_DIR` が未設定なら Python 3 で Cargo の出力先を取得。
- macOS arm64・Linux x86-64 では PGO を使用。プロファイルは `$CARGO_TARGET_DIR/release-profiles/<target>/`（既定は `target` 以下）とサイズ比較 CI の成果物に保存。

再現時はリビジョン、ツールチェーン、フラグをそろえ、保存済みのプロファイルを指定します。

```sh
TONARI_PGO_PROFILE=/path/to/saved.profdata tools/build-release.sh --offline
```

</details>

<details>
<summary>GNU Bash との比較テスト</summary>

`cargo build --release --locked` の後、GNU Bash 5.2 または 5.3 と比較します。macOS では Homebrew 版を優先し、`REFERENCE_BASH` で参照先を指定できます。

```sh
python3 tests/shell.py target/release/tonari
```

[互換性の検証](compatibility.md)

</details>

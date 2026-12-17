# Tonari

[English](README.md)

Tonari は macOS と Linux 向けの高速な Bash 互換ログインシェルです。Bash のスクリプトや設定ファイルを引き継ぎながら、fish のような入力候補、履歴検索、Tab 補完を標準で使えます。Bash や zsh の代わりに、普段のログインシェルとして使えるよう設計しました。

Bash 構文は Rust 製のインタープリターで実行します。今のシェルから気軽に試せて、使い慣れた `~/.bashrc` を引き継げます。必要なときはいつでも `/bin/bash` でシステムの Bash を起動できます。

## プロンプトで試す

| 操作 | できること |
|---|---|
| `Projects/` のある場所で `cd Pr` と入力する | 履歴が空でも続きの `ojects/` が薄く出ます。行末で →・Ctrl-F・Ctrl-E・End のいずれかを押すと取り込みます。そのまま Enter を押すと、入力済みの `cd Pr` を実行します。 |
| `git sw` と入力する | 履歴候補が出たら → で候補全体、Alt-F で次の引数だけを取り込めます。↑↓ では、保存済みの `git sw` から始まるコマンドをたどれます。 |
| Tab を押す | 候補が複数あると入力行の下に表示され、そのままコマンドの続きを打てます。もう一度 Tab または ↓ で先頭、↑ で末尾から選べます。そのまま打つと選んだ候補の続きになります。絞り込むときは Ctrl-S、選択の挿入は Enter です。 |
| Ctrl-R、Tab の順に押して `ssh 15432` と入力する | どのセッションで実行したかにかかわらず、両方の語を含むコマンドを探せます。語順は自由です。選んだコマンドを編集でき、Ctrl-G で書きかけの行に戻れます。 |

どれも標準設定で使えます。Git や GitHub CLI などの Bash 用補完定義を読み込むと、その候補も Tab で選べます。[編集キーとプロンプトの設定](docs/guide.ja.md#editing)

## インストールして試す

Apple Silicon の Mac では Homebrew からインストールできます。

```sh
brew tap sanohiro/tonari
brew trust --formula sanohiro/tonari/tonari
brew install sanohiro/tonari/tonari
```

Debian 12 以降・Ubuntu 22.04 以降の amd64／arm64 では、署名鍵を含む Tonari の apt ソースを一度登録します。

```sh
curl -fsSLo tonari.sources https://sanohiro.github.io/tonari-shell/tonari.sources &&
  sudo install -m 0644 tonari.sources /etc/apt/sources.list.d/tonari.sources &&
  sudo apt update && sudo apt install tonari
```

Fedora・openSUSE（x86_64／aarch64）では [RPM を含む最初のリリース](https://github.com/sanohiro/tonari-shell/releases)から利用できます。鍵の確認が表示されたら、APT と共通の署名鍵 `Tonari APT Archive` の指紋が `881B 45BE 3366 95A0 13FD D0EB 2359 1936 B993 9E18` と一致することを確認してください。

**Fedora**

```sh
curl -fsSLo tonari.repo "https://sanohiro.github.io/tonari-shell/rpm/$(uname -m)/tonari.repo" &&
  sudo install -m 0644 tonari.repo /etc/yum.repos.d/tonari.repo &&
  sudo dnf install tonari
```

**openSUSE Leap 16.0 / Tumbleweed**

```sh
curl -fsSLo tonari.repo "https://sanohiro.github.io/tonari-shell/rpm/$(uname -m)/tonari.repo" &&
  sudo install -m 0644 tonari.repo /etc/zypp/repos.d/tonari.repo &&
  sudo zypper refresh tonari &&
  sudo zypper install tonari
```

インストール後は `tonari` と打って起動し、`exit` で元のシェルに戻れます。更新は`brew upgrade`、`apt upgrade`、`dnf upgrade`、`zypper update tonari` で受け取れます。

ソースからビルドするには、安定版の Rust とネイティブリンカーを用意して次を実行します。

```sh
git clone https://github.com/sanohiro/tonari-shell.git
cd tonari-shell
cargo build --release --locked
./target/release/tonari
```

Debian・RPM パッケージの x86-64 版は汎用 x86-64、手元で作る最適化版は既定で x86-64-v3 を対象にします。[配布用ビルドの手順](docs/guide.ja.md#build)

## ログインシェルにする

元に戻せるよう、まず `echo "$SHELL"` で現在のログインシェルのパスを控えます。次に、インストール方法に合う行を1つ実行し、以降の手順も同じ端末で進めます。

| インストール方法 | 実行するコマンド |
|---|---|
| Homebrew | `login_shell="$(brew --prefix tonari)/libexec/tonari/bash"` |
| APT / RPM | `login_shell=/usr/libexec/tonari/bash` |
| `sudo ./tools/stage.sh target/release/tonari /usr/local` | `login_shell=/usr/local/libexec/tonari/bash` |

Tonari のバージョンと、登録する絶対パスを確認します。

```sh
"$login_shell" --version && printf '%s\n' "$login_shell"
```

`tonari` のバージョンが表示されたら、その絶対パスを **`/etc/shells` に1行追記**します。Apple Silicon の標準の Homebrew なら `/opt/homebrew/opt/tonari/libexec/tonari/bash`、APT・RPM なら `/usr/libexec/tonari/bash` です。次のコマンドは同じ行がすでにあれば追記を省きます。

```sh
grep -Fxq "$login_shell" /etc/shells || printf '%s\n' "$login_shell" | sudo tee -a /etc/shells
```

登録した行を確認し、自分のユーザーでログインシェルを切り替えます。

```sh
grep -Fx "$login_shell" /etc/shells && chsh -s "$login_shell"
```

ログインし直し、`echo "$SHELL"` が登録したパスを表示すれば完了です。`$SHELL` の末尾で判定するツールには `bash` と見えます。スクリプトは `BASH_VERSION` も参照できます。いつもの Bash 設定から `nvm.sh` を読み込めば `nvm use` が使えます。GitHub CLI の Bash 用補完を読み込むと、`gh iss` で Tab を押して `gh issue` を補完できます。別のシェルで `tonari` と打って起動した場合、`$SHELL` は親の設定を引き継ぎます。ログインシェルを元に戻すには、元のパスを `chsh -s` に指定してログインし直してください。[ツール連携の検証結果](docs/benchmarks.md#tool-hooks)

### Bash の設定を引き継ぐ

ログインシェル以外で対話起動すると `~/.bashrc` を読みます。ログイン時は `/etc/profile` を読んだ後、`~/.bash_profile`、`~/.bash_login`、`~/.profile` の順に最初に読めるファイルを一つ読みます。エイリアスや補完、nvm の設定を `~/.bashrc` にまとめているなら、Bash と同じようにログインプロファイルから読み込めます。

```bash
if [ -n "${BASH_VERSION-}" ] && [ -r "$HOME/.bashrc" ]; then
    . "$HOME/.bashrc"
fi
```

## 自分のユーザーで `#!/usr/bin/env bash` に Tonari を使う

`#!/usr/bin/env bash` は、そのスクリプトが受け取った `PATH` から最初に見つかる `bash` を起動します。ソースからビルドした場合は、次のコマンドでホームディレクトリにインストールできます。Homebrew・APT・RPM 版には専用の `bash` が同梱されています。

```sh
./tools/stage.sh target/release/tonari "$HOME/.local"
```

**Tonari の端末でだけこの設定を使う場合**は、`~/.config/tonari/rc` に次の例を追記し、インストール方法に合う `export` 行を1つだけ選んで先頭の `# ` を外します。ファイルがなければ作成してください。`XDG_CONFIG_HOME` が絶対パスなら、保存先は `$XDG_CONFIG_HOME/tonari/rc` です。Tonari は対話起動時に通常の Bash 用設定を読んだあと、このファイルを1回読みます。

```sh
# Homebrew（Apple Silicon の標準インストール先）
# export PATH="/opt/homebrew/opt/tonari/libexec/tonari:$PATH"

# APT / RPM
# export PATH="/usr/libexec/tonari:$PATH"

# ソースから $HOME/.local にインストールした場合
# export PATH="$HOME/.local/libexec/tonari:$HOME/.local/bin:$PATH"

# ソースから /usr/local にインストールした場合
# export PATH="/usr/local/libexec/tonari:$PATH"
```

Homebrew のインストール先を変えている場合は、`brew --prefix tonari` を一度実行し、例の `/opt/homebrew/opt/tonari` を表示されたパスに置き換えます。

`tonari`（ホームにインストールした場合は `~/.local/bin/tonari`）を起動して `command -v bash` を実行し、末尾が `/libexec/tonari/bash` なら設定完了です。その端末から起動する `#!/usr/bin/env bash` や `bash` はこの `PATH` を引き継ぎます。別に開いた zsh や Bash の端末では、それぞれの設定が使われます。`#!/bin/bash` は絶対パスでシステムの Bash を指定します。

自分の zsh や Bash のログインセッションにも適用するなら、選んだ `export` 行を zsh の `~/.zprofile`、または Bash が読むログインプロファイルに書けます。

ホームディレクトリにインストールした Tonari を CI のビルド1回だけで使う場合は、ジョブに `PATH="$HOME/.local/libexec/tonari:$PATH" ./build.sh` と書けます。

## スクリプトを直接実行する

既存のスクリプトを1回だけ Tonari で動かすには、先頭行を編集せずに次を実行します。ソースからビルドした直後なら `./target/release/tonari ./build.sh` でも試せます。

```sh
tonari ./build.sh
```

先頭行に `-e` などのオプションがあれば、`tonari -e ./build.sh` のように渡します。自分のスクリプトを `./build.sh` で毎回 Tonari から起動したい場合は、`tonari` を `PATH` に置き、先頭行を次のように書きます。

```sh
#!/usr/bin/env tonari
```

`chmod +x ./build.sh` で実行権限を付けたら、`./build.sh` で起動できます。CI に採用するときは、同じ入力で終了ステータスと成果物が一致することを確かめ、ジョブ全体の所要時間を比べてください。

## 速度と互換性

| 操作（所要時間の中央値） | Tonari | GNU Bash |
|---|---:|---:|
| 最初の対話プロンプトを表示、Apple M1 | 4.02 ms | 8.58 ms |
| 出力を `/dev/null` に向けて外部コマンドを48回起動、Linux x86-64 | 14.0 ms | 22.4 ms |
| `pwd` の結果を通常ファイルに1,000回書き込み、Linux x86-64 | 68.7 ms | 65.0 ms |

M1 では GNU Bash 5.3.20 と各61回比較し、Linux の2項目は同じネイティブランナーで測定しました。この計測当時の CI ビルドは macOS arm64 で 1.78 MB、Linux x86-64 で 2.47 MB でした。その後の計測は[配布サイズの記録](docs/distribution-size.ja.md)にあります。[測定条件と結果](docs/benchmarks.md#runtime-audit-v2) · [M1 での起動計測](https://github.com/sanohiro/tonari-shell/pull/18)

Debian・Ubuntu・macOS 上で GNU Bash と比較しています。シェル構文の文字コードは UTF-8 です。パイプやリダイレクトにはバイナリデータも流せます。スクリプトや対話操作で Bash と挙動が違う箇所は、入力例と一緒に公開しています。[Bash 互換性の検証](docs/compatibility.md) · [意図して違いを残した挙動](docs/compatibility.md#intentional-differences)

## ライセンス

Tonari 独自のコードとドキュメントには [MIT License](LICENSE) を適用します。依存ライブラリや外部由来のテスト資料には、それぞれのライセンスが適用されます。

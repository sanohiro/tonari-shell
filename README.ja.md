# Tonari

[English](README.md)

Tonari は Rust で書かれた高速な Bash 互換シェルです。macOS と Linux で動作します。

Bash スクリプトや `~/.bashrc` をそのまま使えます。fish 風の入力候補、履歴検索、Tab 補完は標準機能です。

## インストールして試す

インストール後は `tonari` で起動し、`exit` で元のシェルに戻れます。ログインシェルの変更は不要です。

<details>
<summary><strong>macOS · Apple Silicon (Homebrew)</strong></summary>

```sh
brew tap sanohiro/tonari
brew trust --formula sanohiro/tonari/tonari
brew install sanohiro/tonari/tonari
```

更新は `brew upgrade tonari`。

</details>

<details>
<summary><strong>Debian 12+ / Ubuntu 22.04+（WSL2 を含む）· amd64, arm64</strong></summary>

```sh
curl -fsSLo tonari.sources https://sanohiro.github.io/tonari-shell/tonari.sources &&
  sudo install -m 0644 tonari.sources /etc/apt/sources.list.d/tonari.sources &&
  sudo apt update && sudo apt install tonari
```

更新は `sudo apt update && sudo apt install --only-upgrade tonari`。

</details>

<details>
<summary><strong>Fedora / openSUSE · x86_64, aarch64 (RPM)</strong></summary>

[RPM を含む最初のリリース](https://github.com/sanohiro/tonari-shell/releases)から利用できます。鍵の確認を求められたら、APT と共通の署名鍵（`Tonari APT Archive`）の指紋を照合してください。

`881B 45BE 3366 95A0 13FD D0EB 2359 1936 B993 9E18`

**Fedora**

```sh
curl -fsSLo tonari.repo "https://sanohiro.github.io/tonari-shell/rpm/$(uname -m)/tonari.repo" &&
  sudo install -m 0644 tonari.repo /etc/yum.repos.d/tonari.repo &&
  sudo dnf install tonari
```

更新は `sudo dnf upgrade tonari`。

**openSUSE Leap 16.0 / Tumbleweed**

```sh
curl -fsSLo tonari.repo "https://sanohiro.github.io/tonari-shell/rpm/$(uname -m)/tonari.repo" &&
  sudo install -m 0644 tonari.repo /etc/zypp/repos.d/tonari.repo &&
  sudo zypper refresh tonari &&
  sudo zypper install tonari
```

更新は `sudo zypper update tonari`。

</details>

<details>
<summary><strong>ソースからビルド</strong></summary>

安定版の Rust とネイティブリンカーが必要です。

```sh
git clone https://github.com/sanohiro/tonari-shell.git
cd tonari-shell
cargo build --release --locked
./target/release/tonari
```

[配布用ビルドとテスト](docs/guide.ja.md#build)

</details>

## 補完と履歴を試す

カーソル移動や行編集には Bash 標準の Emacs キーバインドが使えます。

| 操作 | 動作 |
|---|---|
| `Projects/` のある場所で `cd Pr` | 履歴が空でも `ojects/` が薄く表示されます。→ で取り込みます。 |
| `git sw` | 履歴候補が出たら、→ で全体を、Alt-F で次の引数だけを取り込めます。 |
| Tab | 共通部分を補い、候補が複数あれば入力行の下に一覧を表示します。 |
| もう一度 Tab / ↓ / ↑ | Tab・↓ で先頭、↑ で末尾から選択。そのまま続きを入力できます。 |
| Ctrl-S / Esc | Ctrl-S で候補を絞り込み、Esc で選択を取り消します。 |
| Ctrl-R → Tab → `ssh 15432` | 端末をまたいで両方の語を含む履歴を検索。語順は自由です。 |

- **薄い候補の表示中**に Enter を押すと、入力済みの部分だけを実行します。
- **一覧で候補を選択中**は、Enter で挿入し、もう一度 Enter で実行します。

GitHub CLI の Bash 用補完を読み込めば、`gh iss` + Tab で `gh issue` に補完できます。

[Tab 補完](docs/guide.ja.md#completion) · [編集キーと履歴検索](docs/guide.ja.md#editing)

## Bash スクリプトを試す

- そのまま実行するなら `tonari ./build.sh`
- 先頭行に `-e` がある場合は `tonari -e ./build.sh`

## Tonari を設定する

- [Bash の設定を引き継ぐ](docs/guide.ja.md#startup)
- [ログインシェルにする・元に戻す](docs/guide.ja.md#login)
- [Tonari で実行するスクリプトを選ぶ](docs/guide.ja.md#scripts)

## 速度と互換性

| 操作（所要時間の中央値） | Tonari | GNU Bash |
|---|---:|---:|
| 最初の対話プロンプトを表示、Apple M1 | 4.02 ms | 8.58 ms |
| 出力を `/dev/null` に向けて外部コマンドを48回起動、Linux x86-64 | 14.0 ms | 22.4 ms |
| `pwd` の結果を通常ファイルに1,000回書き込み、Linux x86-64 | 68.7 ms | 65.0 ms |

[M1 の起動計測](https://github.com/sanohiro/tonari-shell/pull/18) · [Linux の測定条件と結果](docs/benchmarks.md#runtime-audit-v2) · [配布サイズ](docs/distribution-size.ja.md)

スクリプトの文字コードは UTF-8 です。パイプやリダイレクトにはバイナリデータも流せます。[互換性ガイド](docs/compatibility.md)では [Bash と挙動が異なる箇所](docs/compatibility.md#intentional-differences)を実例で紹介しています。

## ライセンス

Tonari 独自のコードとドキュメントには [MIT License](LICENSE) を適用します。依存ライブラリや外部由来のテスト資料には、それぞれのライセンスが適用されます。

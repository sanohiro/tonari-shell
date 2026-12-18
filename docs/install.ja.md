# Tonari のインストール

[English](install.md) · [補完を試す](guide.ja.md#completion) · [ログインシェルにする](guide.ja.md#login)

パッケージをインストールしたら `tonari` で起動し、`exit` で元のシェルに戻れます。

<a id="macos"></a>

## macOS · Apple Silicon (Homebrew)

```sh
brew tap sanohiro/tonari
brew trust --formula sanohiro/tonari/tonari
brew install sanohiro/tonari/tonari
```

更新は `brew upgrade tonari`。

<a id="apt"></a>

## Debian 12+ / Ubuntu 22.04+（WSL2 を含む）· amd64, arm64

```sh
curl -fsSLo tonari.sources https://sanohiro.github.io/tonari-shell/tonari.sources &&
  sudo install -m 0644 tonari.sources /etc/apt/sources.list.d/tonari.sources &&
  sudo apt update && sudo apt install tonari
```

更新は `sudo apt update && sudo apt install --only-upgrade tonari`。

<a id="rpm"></a>

## Fedora / openSUSE · x86_64, aarch64 (RPM)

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

<a id="source"></a>

## ソースからビルド

安定版の Rust とネイティブリンカーが必要です。

```sh
git clone https://github.com/sanohiro/tonari-shell.git
cd tonari-shell
cargo build --release --locked
./target/release/tonari
```

[配布用ビルドとテスト](guide.ja.md#build)

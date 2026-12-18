# Install Tonari

[Japanese](install.ja.md) · [Try completion](guide.md#completion) · [Use Tonari as your login shell](guide.md#login)

After installing a package, run `tonari` to try it and `exit` to return to your shell.

<a id="macos"></a>

## macOS · Apple Silicon (Homebrew)

```sh
brew tap sanohiro/tonari
brew trust --formula sanohiro/tonari/tonari
brew install sanohiro/tonari/tonari
```

Update with `brew upgrade tonari`.

<a id="apt"></a>

## Debian 12+ / Ubuntu 22.04+ (including WSL2) · amd64, arm64

```sh
curl -fsSLo tonari.sources https://sanohiro.github.io/tonari-shell/tonari.sources &&
  sudo install -m 0644 tonari.sources /etc/apt/sources.list.d/tonari.sources &&
  sudo apt update && sudo apt install tonari
```

Update with `sudo apt update && sudo apt install --only-upgrade tonari`.

<a id="rpm"></a>

## Fedora / openSUSE · x86_64, aarch64 (RPM)

Available from the [first release with RPM packages](https://github.com/sanohiro/tonari-shell/releases). When prompted, check the fingerprint of the shared signing key (`Tonari APT Archive`).

`881B 45BE 3366 95A0 13FD D0EB 2359 1936 B993 9E18`

**Fedora**

```sh
curl -fsSLo tonari.repo "https://sanohiro.github.io/tonari-shell/rpm/$(uname -m)/tonari.repo" &&
  sudo install -m 0644 tonari.repo /etc/yum.repos.d/tonari.repo &&
  sudo dnf install tonari
```

Update with `sudo dnf upgrade tonari`.

**openSUSE Leap 16.0 / Tumbleweed**

```sh
curl -fsSLo tonari.repo "https://sanohiro.github.io/tonari-shell/rpm/$(uname -m)/tonari.repo" &&
  sudo install -m 0644 tonari.repo /etc/zypp/repos.d/tonari.repo &&
  sudo zypper refresh tonari &&
  sudo zypper install tonari
```

Update with `sudo zypper update tonari`.

<a id="source"></a>

## Build from source

Use stable Rust and a native linker.

```sh
git clone https://github.com/sanohiro/tonari-shell.git
cd tonari-shell
cargo build --release --locked
./target/release/tonari
```

[Distribution builds and tests](guide.md#build)

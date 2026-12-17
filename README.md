# Tonari

[日本語](README.ja.md)

Tonari is a fast, Bash-compatible shell written in Rust for macOS and Linux.

Keep your Bash scripts and `~/.bashrc`. Tonari comes with fish-style autosuggestions, history search and Tab completion.

## Install and try it

Run `tonari` after installation and `exit` to return to your shell. Your login shell stays the same.

<details>
<summary><strong>macOS · Apple Silicon (Homebrew)</strong></summary>

```sh
brew tap sanohiro/tonari
brew trust --formula sanohiro/tonari/tonari
brew install sanohiro/tonari/tonari
```

Update with `brew upgrade tonari`.

</details>

<details>
<summary><strong>Debian 12+ / Ubuntu 22.04+ (including WSL2) · amd64, arm64</strong></summary>

```sh
curl -fsSLo tonari.sources https://sanohiro.github.io/tonari-shell/tonari.sources &&
  sudo install -m 0644 tonari.sources /etc/apt/sources.list.d/tonari.sources &&
  sudo apt update && sudo apt install tonari
```

Update with `sudo apt update && sudo apt install --only-upgrade tonari`.

</details>

<details>
<summary><strong>Fedora / openSUSE · x86_64, aarch64 (RPM)</strong></summary>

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

</details>

<details>
<summary><strong>Build from source</strong></summary>

Use stable Rust and a native linker.

```sh
git clone https://github.com/sanohiro/tonari-shell.git
cd tonari-shell
cargo build --release --locked
./target/release/tonari
```

[Distribution builds and tests](docs/guide.md#build)

</details>

## Try completion and history

The default key bindings follow Bash’s Emacs mode for cursor movement and line editing.

| Try this | What happens |
|---|---|
| Type `cd Pr` where `Projects/` exists | Tonari suggests `ojects/` even with empty history. Press → to accept. |
| Type `git sw` | Press → for the whole history suggestion or Alt-F for just the next argument. |
| Press Tab | Complete the common prefix and list multiple matches below the command. |
| Tab again / ↓ / ↑ | Tab or ↓ selects the first match, ↑ the last. Keep typing to continue the command. |
| Press Ctrl-S or Esc | Ctrl-S filters matches. Esc cancels the selection. |
| Press Ctrl-R, then Tab and type `ssh 15432` | Search across sessions for both terms in either order. |

- **Dim suggestion** — Enter runs only the text already on the command line.
- **Selected completion** — Enter inserts the match. Press Enter again to run the command.

Tonari supports Bash completion definitions for Git and GitHub CLI. With GitHub CLI completion loaded, `gh iss` + Tab completes `gh issue`.

[Tab completion](docs/guide.md#completion) · [Editing and history](docs/guide.md#editing)

## Try a Bash script

- Run a script unchanged with `tonari ./build.sh`.
- Pass options from its first line explicitly, e.g. `tonari -e ./build.sh`.

## Set up Tonari

- [Use your Bash startup files](docs/guide.md#startup)
- [Make Tonari your login shell or switch back](docs/guide.md#login)
- [Choose which scripts run with Tonari](docs/guide.md#scripts)

## Performance and compatibility

| Task (median elapsed time) | Tonari | GNU Bash |
|---|---:|---:|
| First interactive prompt, Apple M1 | 4.02 ms | 8.58 ms |
| Launch 48 external commands with output to `/dev/null`, Linux x86-64 | 14.0 ms | 22.4 ms |
| Write `pwd` to a regular file 1,000 times, Linux x86-64 | 68.7 ms | 65.0 ms |

[M1 startup results](https://github.com/sanohiro/tonari-shell/pull/18) · [Linux benchmarks](docs/benchmarks.md#runtime-audit-v2) · [Binary sizes](docs/distribution-size.md)

Tonari reads UTF-8 shell code. Pipes and redirections carry arbitrary bytes. See the [compatibility guide](docs/compatibility.md) for examples of [differences from Bash](docs/compatibility.md#intentional-differences).

## License

Tonari’s original code and documentation are available under the [MIT License](LICENSE). Third-party dependencies and upstream test material retain their respective licenses.

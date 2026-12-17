# Tonari

[日本語](README.ja.md)

Tonari is a fast, Bash-compatible login shell for macOS and Linux. It runs your Bash scripts and startup files, with fish-style autosuggestions, searchable history, and tab completion built in. It is designed to be your everyday shell in place of Bash or zsh.

Tonari runs Bash syntax in its own Rust interpreter. You can try it from your current shell, keep your existing `~/.bashrc`, and call the system Bash at `/bin/bash` whenever you want.

## At the prompt

| Try this | What happens |
|---|---|
| Type `cd Pr` with a `Projects/` directory nearby | Even in a fresh history, Tonari shows `ojects/` in dim text. At the end of the line, →, Ctrl-F, Ctrl-E or End accepts it. Enter executes only what you have typed or accepted. |
| Type `git sw` | When a history suggestion appears, press → to accept it or Alt-F to take just the next argument. ↑ and ↓ browse saved commands that start with `git sw`. |
| Press Tab | See the matches below the command and keep typing. Press Tab again or ↓ to preview the first choice. ↑ starts at the last one. Keep typing on the command line or press Ctrl-S to filter the list. |
| Press Ctrl-R, Tab and type `ssh 15432` | Find commands across sessions containing both fragments, in either order. Select a command to edit, or press Ctrl-G to return to your draft. |

These features work with the default settings. Tab also uses existing Bash completion definitions from tools such as Git and GitHub CLI. [Editing shortcuts and prompt setup](docs/guide.md#editing)

## Install and try it

On Apple Silicon Macs, install from the Tonari Homebrew tap.

```sh
brew tap sanohiro/tonari
brew trust --formula sanohiro/tonari/tonari
brew install sanohiro/tonari/tonari
```

On Debian 12+, Ubuntu 22.04+ and their amd64 or arm64 WSL2 installations, add the Tonari APT source once. The source file includes its archive signing key.

```sh
curl -fsSLo tonari.sources https://sanohiro.github.io/tonari-shell/tonari.sources &&
  sudo install -m 0644 tonari.sources /etc/apt/sources.list.d/tonari.sources &&
  sudo apt update && sudo apt install tonari
```

Fedora and openSUSE (x86_64 and aarch64) are supported starting with the [first release containing RPMs](https://github.com/sanohiro/tonari-shell/releases). When prompted, verify the shared signing key `Tonari APT Archive` against fingerprint `881B 45BE 3366 95A0 13FD D0EB 2359 1936 B993 9E18`.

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

Run `tonari` to try it and `exit` to return to your shell. Future releases arrive through `brew upgrade`, `apt upgrade`, `dnf upgrade` or `zypper update tonari`.

To build from source, use a stable Rust toolchain and a native linker.

```sh
git clone https://github.com/sanohiro/tonari-shell.git
cd tonari-shell
cargo build --release --locked
./target/release/tonari
```

The x86-64 Debian and RPM packages target baseline x86-64. The optimized x86-64 distribution build defaults to x86-64-v3. [Distribution build instructions](docs/guide.md#build)

## Use Tonari as your login shell

Run `echo "$SHELL"` and note your current login shell path so you can switch back. Then run the command for your installation and use the same terminal for the remaining steps.

| Installation | Command to run |
|---|---|
| Homebrew | `login_shell="$(brew --prefix tonari)/libexec/tonari/bash"` |
| APT / RPM | `login_shell=/usr/libexec/tonari/bash` |
| `sudo ./tools/stage.sh target/release/tonari /usr/local` | `login_shell=/usr/local/libexec/tonari/bash` |

Check the Tonari version and the absolute path you will register.

```sh
"$login_shell" --version && printf '%s\n' "$login_shell"
```

Once you see the `tonari` version, **append that absolute path to `/etc/shells` on its own line**. A default Apple Silicon Homebrew install uses `/opt/homebrew/opt/tonari/libexec/tonari/bash`. An APT or RPM install uses `/usr/libexec/tonari/bash`. This command skips the append if the line already exists.

```sh
grep -Fxq "$login_shell" /etc/shells || printf '%s\n' "$login_shell" | sudo tee -a /etc/shells
```

Confirm the entry and switch your own account to that shell.

```sh
grep -Fx "$login_shell" /etc/shells && chsh -s "$login_shell"
```

Log out and back in, then run `echo "$SHELL"` to confirm it shows the registered path. Tools that check the basename of `$SHELL` now see `bash`, and scripts can use `BASH_VERSION` to select their Bash integration. You can load `nvm.sh` in your usual Bash rc and run `nvm use`. With GitHub CLI’s Bash completion loaded, Tab after `gh iss` completes `gh issue`. Starting `tonari` inside another shell inherits that session’s `$SHELL`. To switch your login shell back, pass its original path to `chsh -s` and log in again. [Tested tool integrations](docs/benchmarks.md#tool-hooks)

### Your Bash configuration

An interactive non-login shell reads `~/.bashrc`. A login shell reads `/etc/profile`, then the first readable file among `~/.bash_profile`, `~/.bash_login`, and `~/.profile`, in that order. If you keep aliases, completions, or nvm in `~/.bashrc`, you can source it from your login profile.

```bash
if [ -n "${BASH_VERSION-}" ] && [ -r "$HOME/.bashrc" ]; then
    . "$HOME/.bashrc"
fi
```

## Use Tonari for `#!/usr/bin/env bash` in your account

`#!/usr/bin/env bash` runs the first `bash` on the script’s inherited `PATH`. For a source build, stage Tonari in your home directory. Homebrew, APT and RPM installations already include the private `bash` executable.

```sh
./tools/stage.sh target/release/tonari "$HOME/.local"
```

**To apply this setting only in Tonari terminals**, append the example below to `~/.config/tonari/rc`, creating the file if needed. Remove the leading `# ` from the one `export` line that matches your installation. If `XDG_CONFIG_HOME` is an absolute path, use `$XDG_CONFIG_HOME/tonari/rc`. Interactive Tonari sources this file once after the usual Bash startup files.

```sh
# Homebrew (default Apple Silicon prefix)
# export PATH="/opt/homebrew/opt/tonari/libexec/tonari:$PATH"

# APT / RPM
# export PATH="/usr/libexec/tonari:$PATH"

# Source install under $HOME/.local
# export PATH="$HOME/.local/libexec/tonari:$HOME/.local/bin:$PATH"

# Source install under /usr/local
# export PATH="/usr/local/libexec/tonari:$PATH"
```

If you use a custom Homebrew prefix, run `brew --prefix tonari` once and replace `/opt/homebrew/opt/tonari` in the example with the printed path.

Start `tonari` (or `~/.local/bin/tonari` for the source install) and run `command -v bash`. The path should end in `/libexec/tonari/bash`. Scripts using `#!/usr/bin/env bash` and programs invoking `bash` by name inherit this `PATH` when launched from that terminal. Independently opened zsh or Bash terminals use their own settings. A script with `#!/bin/bash` selects the system Bash by absolute path.

To apply the same setting to your zsh or Bash login sessions, put the selected `export` line in `~/.zprofile` for zsh or the login profile Bash reads.

For a single CI build with the home-directory install, use `PATH="$HOME/.local/libexec/tonari:$PATH" ./build.sh` in the job.

## Run a script directly

To run an existing script once with Tonari, pass its path on the command line. From a source build, you can also use `./target/release/tonari ./build.sh`.

```sh
tonari ./build.sh
```

If the shebang includes an option such as `-e`, pass it explicitly with `tonari -e ./build.sh`. To run your own script with Tonari every time you invoke `./build.sh`, put `tonari` on `PATH` and use this first line.

```sh
#!/usr/bin/env tonari
```

Make the script executable with `chmod +x ./build.sh`, then run `./build.sh`. Before adopting it in CI, compare exit statuses and build artifacts on the same inputs, then measure the elapsed time for the whole job.

## Performance and compatibility

| Task (median elapsed time) | Tonari | GNU Bash |
|---|---:|---:|
| First interactive prompt, Apple M1 | 4.02 ms | 8.58 ms |
| Launch 48 external commands with output to `/dev/null`, Linux x86-64 | 14.0 ms | 22.4 ms |
| Write `pwd` to a regular file 1,000 times, Linux x86-64 | 68.7 ms | 65.0 ms |

The M1 comparison used 61 starts per shell and GNU Bash 5.3.20. Both Linux tests used the same native runner. That historical CI build measured 1.78 MB on macOS arm64 and 2.47 MB on Linux x86-64. See the [distribution-size record](docs/distribution-size.md) for later builds. [Measurements and conditions](docs/benchmarks.md#runtime-audit-v2) · [M1 startup results](https://github.com/sanohiro/tonari-shell/pull/18)

Tonari is tested against GNU Bash on Debian, Ubuntu, and macOS. It accepts UTF-8 shell text and passes arbitrary bytes through pipes and redirections. The compatibility guide records differences in scripting and interactive behavior. [Bash compatibility](docs/compatibility.md) · [Intentional differences](docs/compatibility.md#intentional-differences)

## License

Tonari’s original code and documentation are available under the [MIT License](LICENSE). Third-party dependencies and upstream test material retain their respective licenses.

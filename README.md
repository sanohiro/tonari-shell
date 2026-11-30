# Tonari

[日本語](README.ja.md)

Tonari is a fast, Bash-compatible login shell for macOS and Linux. It runs your Bash scripts and startup files, with fish-style autosuggestions, searchable history, and tab completion built in. It is designed to be your everyday shell in place of Bash or zsh.

Tonari runs Bash syntax in its own Rust interpreter. You can try it from your current shell, keep your existing `~/.bashrc`, and call the system Bash at `/bin/bash` whenever you want.

## At the prompt

| Try this | What happens |
|---|---|
| Type `cd Pr` with a `Projects/` directory nearby | Even in a fresh history, Tonari shows `ojects/` in dim text. → accepts it. Enter executes only what you have typed or accepted. |
| Type `git sw` | When a history suggestion appears, press → to accept it or Alt-F to take just the next argument. ↑ and ↓ browse saved commands that start with `git sw`. |
| Press Tab twice | When several completions match, the second Tab opens a list. Type to filter, with exact names and prefixes first. Use ↑ or ↓ to preview the command and Enter to insert your choice. |
| Press Ctrl-R and type `ssh 15432` | Find commands across sessions containing both fragments, in either order. Select a command to edit, or press Ctrl-G to return to your draft. |

These features work with the default settings. Tab also uses existing Bash completion definitions from tools such as Git and GitHub CLI. [Editing shortcuts and prompt setup](docs/guide.md#editing)

## Install and try it

Build from source with a current stable Rust toolchain and a native linker. Packages for **Homebrew** on macOS, **APT** on Debian/Ubuntu, and installation from crates.io with `cargo install` are planned.

```sh
git clone https://github.com/sanohiro/tonari-shell.git
cd tonari-shell
cargo build --release --locked
./target/release/tonari
```

Type `exit` to return to your previous shell. Tonari targets Apple Silicon Macs and Linux on x86-64 and arm64. WSL2 is an intended target. The optimized Linux distribution build is a single static executable and targets x86-64-v3 on x86-64. [Distribution build instructions](docs/guide.md#build)

## Use Tonari as your login shell

From the checkout above, install the binary under a stable prefix.

```sh
sudo ./tools/stage.sh target/release/tonari /usr/local
```

This installs one executable at `/usr/local/libexec/tonari/bash` and a `/usr/local/bin/tonari` symlink to it. As an administrator, add `/usr/local/libexec/tonari/bash` on its own line in `/etc/shells`. Then run the following command as your own user.

```sh
/usr/local/libexec/tonari/bash --noprofile --norc -c : && chsh -s /usr/local/libexec/tonari/bash
```

Log out and back in. Tools that check the basename of `$SHELL` now see `bash`, and scripts can use `BASH_VERSION` to select their Bash integration. You can load `nvm.sh` in your usual Bash rc and run `nvm use`. With GitHub CLI’s Bash completion loaded, Tab after `gh iss` completes `gh issue`. Starting `tonari` inside another shell inherits that session’s `$SHELL`. To switch your login shell back, pass its original path to `chsh -s` and log in again. [Tested tool integrations](docs/benchmarks.md#tool-hooks)

### Your Bash configuration

An interactive non-login shell reads `~/.bashrc`. A login shell reads `/etc/profile`, then the first readable file among `~/.bash_profile`, `~/.bash_login`, and `~/.profile`, in that order. If you keep aliases, completions, or nvm in `~/.bashrc`, you can source it from your login profile.

```bash
if [ -n "${BASH_VERSION-}" ] && [ -r "$HOME/.bashrc" ]; then
    . "$HOME/.bashrc"
fi
```

## Use Tonari for `#!/usr/bin/env bash` in your account

`#!/usr/bin/env bash` runs the first `bash` on the script’s inherited `PATH`. To select Tonari for your account with your current login shell, first install it under your home directory.

```sh
./tools/stage.sh target/release/tonari "$HOME/.local"
```

**To apply this setting only in Tonari terminals**, create `~/.config/tonari/rc` and add the line below. If `XDG_CONFIG_HOME` is an absolute path, use `$XDG_CONFIG_HOME/tonari/rc`. Interactive Tonari sources this file once as a shell script after the usual Bash startup files.

```sh
export PATH="$HOME/.local/libexec/tonari:$HOME/.local/bin:$PATH"
```

Start `~/.local/bin/tonari` and run `command -v bash`. The path should end in `/libexec/tonari/bash`. Scripts using `#!/usr/bin/env bash` and programs invoking `bash` by name inherit this `PATH` when launched from that terminal. Independently opened zsh or Bash terminals use their own settings. A script with `#!/bin/bash` selects the system Bash by absolute path.

To apply the same setting to your zsh or Bash login sessions, put the line in `~/.zprofile` for zsh or the login profile Bash reads. For an installation under `/usr/local`, use `export PATH="/usr/local/libexec/tonari:$PATH"`.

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

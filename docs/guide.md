# Using Tonari

[Japanese](guide.ja.md) · [Install](install.md) · [Completion](#completion) · [History](#editing) · [Bash setup](#startup) · [Login shell](#login) · [Scripts](#scripts) · [env bash](#env-bash) · [Build](#build)

<a id="completion"></a>

## Suggestions and Tab completion

- Type `cd Pr` where `Projects/` exists. Tonari suggests `ojects/` in dim text, even with empty history.
- At the end of the line, press →, Ctrl-F, Ctrl-E or End to accept the whole suggestion, or Alt-F for just the next argument. **Enter runs only the text you’ve accepted.**
- Type `cat s/b/c/ker` and press Tab to complete a path like `cat src/backend/cuda/kernel.cu` in one step.

| Key | When several completions match |
|---|---|
| Tab | Complete the common prefix and list matches below the command |
| Tab again / ↓ / Ctrl-N | Select the first match |
| Shift-Tab / ↑ / Ctrl-P | Select the last match |
| Arrows / PageUp / PageDown | Move by candidate or page |
| Ctrl-S | Filter matches. Press again to keep the results and edit the command |
| Enter | Accept the selection. Press Enter again to run |
| Esc / Ctrl-G | Cancel the selection |
| Alt-? | List all matches in columns |

Keep typing to continue after a selection. Inline suggestions favor history. Tab invokes completion functions.

<details>
<summary>Colors, markers and list settings</summary>

- `/` marks directories. `*` marks executables, builtins, functions and aliases except `.` and `:`. The star is display-only. Slash insertion follows `mark-directories`.
- Colors follow macOS `ls -G` or GNU `ls --color`. Tonari reads `LS_COLORS` (`di`, `ex`, `fi`) and BSD `LSCOLORS` (directories and executables).

| Example | Effect |
|---|---|
| `bind 'set completion-query-items 50'` | Confirm Alt-? at 50 matches. Default 100, 0 skips confirmation |
| `bind 'set page-completions on'` | Pause per page. Space continues, q quits |
| `bind 'set colored-stats off'` | Disable completion colors |
| `bind 'set visible-stats off'` | Hide completion marks |

</details>

<a id="editing"></a>

## History and editing

The default bindings follow Bash’s Emacs mode. Sessions share history.

| Key | Action |
|---|---|
| Ctrl-R, then Tab, then `ssh 15432` | Find both terms in either order. Enter **inserts** the selection. Ctrl-G restores the draft |
| Ctrl-R | Search literally, including spaces. Enter **runs** the match |
| ↑ / ↓ | Browse history by the prefix before the cursor |
| Ctrl-P / Ctrl-N | Browse history chronologically |
| Alt-↑ / Alt-↓ | Complete a word from history, e.g. `conf` → `build/config.toml` |
| Alt-. | Insert the last argument with its quoting. Repeat for older arguments |
| Alt-← / Alt-→ | At an empty prompt, revisit directories from this session |
| Alt-Enter | Insert a newline to edit a multiline command |

- History lives in `$XDG_STATE_HOME/tonari` or `~/.local/state/tonari`. Set a different `HISTFILE` for separate plain-text history.
- After a typo like `gti log`, the next prompt may suggest `git log`. Press → to accept.

<a id="startup"></a>

## Use your Bash settings

- Interactive non-login sessions read `~/.bashrc`.
- Login sessions read `/etc/profile`, then the first readable file among `~/.bash_profile`, `~/.bash_login` and `~/.profile`.

<details>
<summary>Load ~/.bashrc at login</summary>

Add these lines to your login profile.

```bash
if [ -n "${BASH_VERSION-}" ] && [ -r "$HOME/.bashrc" ]; then
    . "$HOME/.bashrc"
fi
```

</details>

<a id="starship"></a>

### Tool integrations

Use each tool’s Bash setup in `~/.bashrc`. [Test results](benchmarks.md#tool-hooks)

- **nvm** — Source `nvm.sh` to use `nvm use`.
- **bash-completion** — Load your usual initialization script. With GitHub CLI’s Bash completions loaded, `gh iss` + Tab completes `gh issue`.
- **Starship** — Add `eval "$(starship init bash)"`.
- **[Pay Respects](https://github.com/iffse/pay-respects#how-to-pay-respects)** — Use `eval "$(pay-respects bash --alias --nocnf)"` to keep both the manual `f` command and Tonari’s corrections.

<a id="settings"></a>

### Tonari-only settings

Interactive sessions read `~/.config/tonari/rc` after the Bash startup files. An absolute `XDG_CONFIG_HOME` selects `$XDG_CONFIG_HOME/tonari/rc` instead.

| Setting | Effect |
|---|---|
| `TONARI_ASCII_MARKER=1` | Use `>` instead of `»`. Default outside UTF-8 or with `TERM=dumb` |
| `TONARI_SYNTAX_HIGHLIGHT=0` | Disable syntax highlighting |
| `TONARI_COMMAND_CORRECTION=0` | Disable command corrections |
| `NO_COLOR=1` | Disable syntax and completion colors |

Tonari skips this file with `--norc`, `--rcfile`, `--init-file`, in sh, POSIX or privileged mode, and in noninteractive sessions.

<a id="login"></a>

## Use Tonari as your login shell

> [!NOTE]
> When you register `…/libexec/tonari/bash` as your login shell, Tonari starts under the name `bash`. Tools that identify the shell by its executable name recognize Tonari as Bash and can use their existing Bash integration.

The package installs `bin/tonari` as a symbolic link to `libexec/tonari/bash`. Both paths start Tonari. Your system’s `/bin/bash` stays in place.

- **Login shell** — After you log in again, `echo "${SHELL##*/}"` prints `bash`. When you start `tonari` directly, it inherits `$SHELL` from the parent shell.
- **Scripts** — Tonari sets `BASH_VERSION` and `BASH_VERSINFO` for Bash version checks. If `echo "$BASH_VERSION"` ends in `-tonari`, you’re running Tonari.

Save the original path shown by `echo "$SHELL"`, then choose one command below.

| Installation | Command to run |
|---|---|
| Homebrew | `login_shell="$(brew --prefix tonari)/libexec/tonari/bash"` |
| APT / RPM | `login_shell=/usr/libexec/tonari/bash` |
| Source build | `sudo ./tools/stage.sh target/release/tonari /usr/local && login_shell=/usr/local/libexec/tonari/bash` |

Verify the version and path in the same terminal.

```sh
"$login_shell" --version && printf '%s\n' "$login_shell"
```

If the version starts with `tonari`, register the path and change your login shell.

```sh
grep -Fxq "$login_shell" /etc/shells || printf '%s\n' "$login_shell" | sudo tee -a /etc/shells
grep -Fx "$login_shell" /etc/shells && chsh -s "$login_shell"
```

Log in again and verify the path with `echo "$SHELL"`. To switch back, pass the original path to `chsh -s` and log in again.

<a id="scripts"></a>

## Run scripts with Tonari

- Run once with `tonari ./build.sh`. Pass shebang options explicitly, e.g. `tonari -e ./build.sh`.
- From a source build, use `./target/release/tonari ./build.sh`.
- For a permanent switch, use `#!/usr/bin/env tonari` as the first line.

[Differences from Bash](compatibility.md#intentional-differences) · [Pipelines and `wait`](compatibility.md#launch-status-speed)

<a id="env-bash"></a>

## Use Tonari for `#!/usr/bin/env bash`

Put Tonari’s `bash` first on `PATH` to run existing scripts without editing their first line. Changing your [login shell](#login) alone leaves this setting off.

> [!WARNING]
> We recommend making this persistent only after you use Tonari as your everyday login shell and test your scripts.
> This affects **every program that looks up `bash` on the same `PATH`**. Scripts starting with `#!/bin/bash` still use the system Bash.

For a manual build only, stage the executable first. Replace `$HOME/.local` with your installation path throughout.

```sh
./tools/stage.sh target/release/tonari "$HOME/.local"
```

**Try it once** — Set `PATH` for one command using the directory from the table below. This example uses APT or RPM.

`PATH="/usr/libexec/tonari:$PATH" ./build.sh`

**Make it persistent** — Add one line to the [Tonari rc file](#settings).

| Installation | Setting |
|---|---|
| Homebrew | `export PATH="/opt/homebrew/opt/tonari/libexec/tonari:$PATH"` |
| APT / RPM | `export PATH="/usr/libexec/tonari:$PATH"` |
| Manual install | `export PATH="$HOME/.local/libexec/tonari:$PATH"` |

- For a custom Homebrew prefix, use the path from `brew --prefix tonari`.
- Restart Tonari and check that `command -v bash` ends in `/libexec/tonari/bash`.
- To undo the change, remove the line and log in again.

<a id="build"></a>

## Build and test

For development, run `cargo build --locked` and `cargo test --locked`.

<details>
<summary>Release builds and PGO</summary>

- Build releases on the target OS and CPU. The script optimizes the standard library, verifies static musl PIE with binutils on Linux and checks arm64 linkage on macOS.
- The script defaults to x86-64-v3 on x86-64. Debian and RPM packages use baseline x86-64.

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

- `--host-toolchain` uses the installed compiler and standard library.
- `--offline` uses local toolchain components and cached crates.
- If `CARGO_TARGET_DIR` is unset, Python 3 reads Cargo’s target directory.
- On macOS arm64 and Linux x86-64, find PGO profiles under `$CARGO_TARGET_DIR/release-profiles/<target>/` (default root `target`) and in size comparison CI artifacts.

Training counts vary with random hash seeds. For repeatable builds, reuse the original revision, toolchain, flags and saved profile.

```sh
TONARI_PGO_PROFILE=/path/to/saved.profdata tools/build-release.sh --offline
```

</details>

<details>
<summary>Regression tests against GNU Bash</summary>

Run `cargo build --release --locked` first. Compare against GNU Bash 5.2 or 5.3. On macOS the suite prefers Homebrew Bash. Set `REFERENCE_BASH` to override the default.

```sh
python3 tests/shell.py target/release/tonari
```

[Compatibility tests](compatibility.md)

</details>

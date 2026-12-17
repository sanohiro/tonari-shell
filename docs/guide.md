# Using Tonari

[日本語](guide.ja.md) · [Install](../README.md#install-and-try-it) · [Editing](#editing) · [Completion](#completion) · [Login shell](#login) · [Scripts](#scripts) · [Build](#build)

<a id="startup"></a>

## Startup files

| Session | Files in load order |
|---|---|
| Interactive, non-login | `~/.bashrc` |
| Login | `/etc/profile`, then the first readable file in `~/.bash_profile`, `~/.bash_login`, `~/.profile` |

To load `~/.bashrc` at login, add this to your login profile.

```bash
if [ -n "${BASH_VERSION-}" ] && [ -r "$HOME/.bashrc" ]; then
    . "$HOME/.bashrc"
fi
```

<a id="settings"></a>

### Tonari settings

- Interactive sessions read `~/.config/tonari/rc` after the Bash startup files.
- An absolute `XDG_CONFIG_HOME` selects `$XDG_CONFIG_HOME/tonari/rc` instead.
- Tonari skips this file with `--norc`, `--rcfile`, `--init-file`, in sh, POSIX or privileged mode, and in noninteractive sessions.

| Setting | Effect |
|---|---|
| `TONARI_ASCII_MARKER=1` | Use `>` instead of `»`. Default outside UTF-8 or with `TERM=dumb` |
| `TONARI_SYNTAX_HIGHLIGHT=0` | Disable syntax highlighting |
| `TONARI_COMMAND_CORRECTION=0` | Disable command corrections |
| `NO_COLOR=1` | Disable syntax and completion colors |

Unknown commands appear in red. Existing simple paths after `cd`, `pushd`, `cat`, `ls` and `less` are underlined. Input over 8 KiB stays monochrome.

<a id="editing"></a>

## Editing and history

The default bindings follow Bash’s Emacs mode.

- Move to the start or end with Ctrl-A / Ctrl-E, or by character with Ctrl-B / Ctrl-F.
- Cut with Ctrl-U / Ctrl-K / Ctrl-W, paste with Ctrl-Y and undo with Ctrl-_ or Ctrl-X Ctrl-U.

### Suggestions and history search

| Key | Action |
|---|---|
| → / Ctrl-F / Ctrl-E / End | Accept the visible suggestion at the end of the line |
| Alt-F | At line end, accept one argument with its quoting. Elsewhere, move forward one word |
| ↑ / ↓ | Browse history by the prefix before the cursor. In multiline input, move between lines first |
| Ctrl-P / Ctrl-N | Browse history chronologically |
| Ctrl-R | Search shared history literally, including spaces. Enter **runs** a match |
| Ctrl-R then Tab | Match terms in any order. Enter **inserts** the selection. Ctrl-G restores the draft |
| Alt-↑ / Alt-↓ | Browse matching history words, e.g. `conf` → `build/config.toml` |
| Alt-. | Insert the last argument with its quoting. Repeat for older arguments |
| Alt-Enter | Insert a newline. Enter submits the entire draft |
| Ctrl-Space → Alt-W → Ctrl-Y | Set mark, copy region, paste |
| Insert | Toggle overwrite mode |
| Alt-← / Alt-→ | At an empty prompt, navigate directories visited in this session |

- Sessions share history in `$XDG_STATE_HOME/tonari` or `~/.local/state/tonari`. Set a different `HISTFILE` for a separate plain-text history.
- Alt-↑ is case-sensitive only if the query contains uppercase letters. Alt-↓ restores the original word.
- Bracketed paste keeps multiline input editable until Enter.

### Inline suggestions and command corrections

- With a `Projects/` directory, type `cd Pr` even with empty history. Press → to accept the dim `ojects/` and get `cd Projects/`.
- History takes priority over paths, commands on `PATH`, variables and `complete -W` words. Press Tab to invoke completion functions.
- **Enter runs only the accepted text.** Directory and `complete -o nospace` suggestions let you continue the same argument.
- Simple `cd` and `cat` hints skip missing paths. History search still finds them.
- If swapping two adjacent letters gives one correction, e.g. `gti log` → `git log`, the next prompt suggests it. Press → to accept, or type or browse history to dismiss.

<a id="completion"></a>

### Tab completion

| Key | Action |
|---|---|
| Tab | Complete the common prefix and show up to 8 rows × 4 columns. No match rings the bell |
| Tab again / ↓ / Ctrl-N | Start at the first match |
| Shift-Tab / ↑ / Ctrl-P | Start at the last match |
| Arrows / PageUp / PageDown | Move by candidate or page |
| Ctrl-S | Filter matches. ← and → move within the filter. Press Ctrl-S again to keep the results and edit the command |
| Enter | Accept the selection. Press Enter again to run |
| Esc / Ctrl-G | Cancel the selection |
| Alt-? | List all matches in columns |

- Keep typing to continue the command after the selected match.
- Abbreviate each path component, e.g. `s/b/c/ker` → `src/backend/cuda/kernel.cu`. A hidden common directory prefix is included on insertion.
- `/` marks directories. `*` marks executables, builtins, functions and aliases except `.` and `:`. The star is display-only. Slash insertion follows `mark-directories`.
- Colors follow macOS `ls -G` or GNU `ls --color`. Tonari reads `LS_COLORS` (`di`, `ex`, `fi`) and BSD `LSCOLORS` (directories and executables).

| Example | Effect |
|---|---|
| `bind 'set completion-query-items 50'` | Confirm Alt-? at 50 matches. Default 100, 0 skips confirmation |
| `bind 'set page-completions on'` | Pause per page. Space continues, q quits |
| `bind 'set colored-stats off'` | Disable completion colors |
| `bind 'set visible-stats off'` | Hide completion marks |

<a id="starship"></a>

### Tool integrations

Use the Bash integrations in `~/.bashrc`. [Test results](benchmarks.md#tool-hooks)

- **nvm** — Source `nvm.sh` to use `nvm use`.
- **GitHub CLI** — With Bash completion loaded, `gh iss` + Tab completes `gh issue`.
- **[Pay Respects](https://github.com/iffse/pay-respects#how-to-pay-respects)** — `command_not_found_handle` takes precedence over Tonari corrections. For just the manual `f` command, replace the initialization line with `eval "$(pay-respects bash --alias --nocnf)"` and restart.
- **Starship** — Add `eval "$(starship init bash)"` to `~/.bashrc`.
  - [Starship 1.27.0](benchmarks.md#starship-filter) can skip one process launch with `eval "$(starship init bash --print-full-init)"`.

<a id="login"></a>

## Use Tonari as your login shell

1. Save the original path shown by `echo "$SHELL"`.
2. Choose one command below. The private name `bash` enables Bash integration in other tools. The system `/bin/bash` stays in place.

| Installation | Command to run |
|---|---|
| Homebrew | `login_shell="$(brew --prefix tonari)/libexec/tonari/bash"` |
| APT / RPM | `login_shell=/usr/libexec/tonari/bash` |
| `sudo ./tools/stage.sh target/release/tonari /usr/local` | `login_shell=/usr/local/libexec/tonari/bash` |

3. Verify the version and path in the same terminal.

```sh
"$login_shell" --version && printf '%s\n' "$login_shell"
```

4. If the version starts with `tonari`, register the path and change your login shell.

```sh
grep -Fxq "$login_shell" /etc/shells || printf '%s\n' "$login_shell" | sudo tee -a /etc/shells
grep -Fx "$login_shell" /etc/shells && chsh -s "$login_shell"
```

5. Log in again and verify the path with `echo "$SHELL"`.

- To switch back, pass the original path to `chsh -s` and log in again.
- Child shells inherit `$SHELL`. Check `echo "$BASH_VERSION"` for the `-tonari` suffix to identify a running Tonari session.

<a id="scripts"></a>

## Run scripts with Tonari

- Run once with `tonari ./build.sh`. Pass shebang options explicitly, e.g. `tonari -e ./build.sh`.
- From a source build, use `./target/release/tonari ./build.sh`.
- For a permanent switch, use `#!/usr/bin/env tonari` as the first line.

### Use Tonari for `#!/usr/bin/env bash`

This affects **every command that looks up `bash` on this PATH**, including scripts launched by other programs. A script starting with `#!/bin/bash` still uses the system Bash.

Only source builds need this staging step.

```sh
./tools/stage.sh target/release/tonari "$HOME/.local"
```

Add one line to the [Tonari rc file](#settings).

| Installation | Setting |
|---|---|
| Homebrew (default) | `export PATH="/opt/homebrew/opt/tonari/libexec/tonari:$PATH"` |
| APT / RPM | `export PATH="/usr/libexec/tonari:$PATH"` |
| `~/.local` | `export PATH="$HOME/.local/libexec/tonari:$HOME/.local/bin:$PATH"` |
| `/usr/local` | `export PATH="/usr/local/libexec/tonari:$PATH"` |

- For a custom Homebrew prefix, use the path from `brew --prefix tonari`.
- Restart Tonari and check that `command -v bash` ends in `/libexec/tonari/bash`.
- For one CI job, use `PATH="$HOME/.local/libexec/tonari:$PATH" ./build.sh`.

## Pipeline exit status and `wait`

The `pipefail` setting is captured **when the pipeline starts**.

- Off (default) returns the last stage’s status.
- On returns the rightmost failing status, or 0 if all stages succeed.

```bash
set -o pipefail
(exit 19) | (exit 7) | true &
job=$!
set +o pipefail
wait "$job"
printf '%s\n' "$?"   # 7
```

- `wait "$job"` returns the pipeline status (7 above).
- Waiting for a nonfinal PID returns that stage’s status as soon as it exits (19 for the first stage).
- Bare `wait` waits for all background jobs and normally returns 0. [Bash comparison](compatibility.md#launch-status-speed)

<a id="build"></a>

## Build and test

- For development, run `cargo build --locked` and `cargo test --locked`.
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

<details>
<summary>Release options and PGO</summary>

- `--host-toolchain` uses the installed compiler and standard library.
- `--offline` uses local toolchain components and cached crates.
- If `CARGO_TARGET_DIR` is unset, Python 3 reads Cargo’s target directory.
- On macOS arm64 and Linux x86-64, find PGO profiles under `$CARGO_TARGET_DIR/release-profiles/<target>/` (default root `target`) and in size comparison CI artifacts.

Training counts vary with random hash seeds. For repeatable builds, reuse the original revision, toolchain, flags and saved profile.

```sh
TONARI_PGO_PROFILE=/path/to/saved.profdata tools/build-release.sh --offline
```

</details>

### Regression tests

Run `cargo build --release --locked` first. Compare against GNU Bash 5.2 or 5.3. On macOS the suite prefers Homebrew Bash. Set `REFERENCE_BASH` to override the default.

```sh
python3 tests/shell.py target/release/tonari
```

[Compatibility tests](compatibility.md)

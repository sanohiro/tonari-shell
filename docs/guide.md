# Using Tonari

[日本語](guide.ja.md)

## Tonari settings

Put interactive settings such as `TONARI_COMMAND_CORRECTION=0` in `~/.config/tonari/rc`. Tonari sources it after the login profile or `~/.bashrc`. An absolute `XDG_CONFIG_HOME` selects `$XDG_CONFIG_HOME/tonari/rc`. An empty or relative value selects the default under your home directory.

Noninteractive scripts and `-c` commands inherit exported settings from their parent. The automatic rc load applies to ordinary interactive startup. `--norc`, an explicit `--rcfile` or `--init-file`, and the `sh`, POSIX and privileged modes skip it.

<a id="editing"></a>

## Editing and history

In UTF-8 locales the completion and history lists mark the selected row with `»`. Other locales and `TERM=dumb` use `>`. If the glyph is missing or the columns shift, set `TONARI_ASCII_MARKER=1` in your Tonari rc to use `>`.

On a color terminal, try typing `echo 'a | b' | cat`. The quoted string and the pipe have different colors. Variables, redirects and comments also have their own colors. While the draft is idle, Tonari checks the first literal command and underlines an existing simple operand of `cd`, `pushd`, `cat`, `ls` or `less`. An unknown command turns red only after a word boundary. To turn off syntax colors alone, put `TONARI_SYNTAX_HIGHLIGHT=0` in your Tonari rc. A nonempty `NO_COLOR` disables syntax and completion colors together. Drafts larger than 8 KiB use plain text to keep large pastes responsive.

| Keys | Action |
|---|---|
| → / Ctrl-F / Ctrl-E / End / Alt-F | At the end of the line, accept a fully visible suggestion. Alt-F takes the next shell argument, including quoting. Inside the line, Alt-F moves forward a word. |
| ↑ / ↓ | Recall commands with the prefix before the cursor, including history saved when this shell opened. On an empty line, browse chronologically. Moving past the newest match restores the draft and cursor. |
| Ctrl-R | Search shared history. Spaces are literal. Enter executes a match and leaves a failed search editable. Tab opens the list for matching fragments in any order. Enter in the list inserts the command. |
| Tab / Alt-? | Tab completes the common prefix and shows the first matching paths or programmable completions. Tab again, ↓ or Ctrl-N selects the first candidate. Shift-Tab, ↑ or Ctrl-P starts at the end. Continue typing on the line or press Ctrl-S to edit the filter. Press Ctrl-S again to resume typing with the filtered list. Esc or Ctrl-G cancels selection. Enter accepts the selected candidate into the draft. The next Enter runs it. Alt-? lists matches in columns. Try abbreviated directories such as `s/b/c/ker` for `src/backend/cuda/kernel.cu`. |
| Alt-↑ / Alt-↓ | Search history for a word containing the token at the cursor. After using `build/config.toml` in one command, type `conf` in another and press Alt-↑ to reuse it. Lowercase queries also match uppercase letters. A query containing uppercase letters matches case-sensitively. Alt-↓ can restore the original word and cursor. |
| Alt-. | Insert the preceding command’s last argument with its quoting. Press again for an older argument. After `less 'research notes.txt'`, type `rg ERROR ` and press Alt-. to reuse the filename. |
| Alt-Enter | Insert a newline at the cursor and keep editing. Use ↑/↓ to edit the other lines, Ctrl-_ to undo the newline, and Enter to submit the draft. |
| Ctrl-_ / Ctrl-X Ctrl-U | Undo one edit in the default Emacs keymap. An accepted suggestion, completion, or bracketed paste is one edit. |
| Ctrl-Space, Alt-W, Ctrl-Y | Set a mark, copy the region, then paste it. Insert toggles overwrite mode. Bracketed paste leaves multiline input editable until Enter. |
| Alt-← / Alt-→ | At an empty prompt, move back or forward through directories visited in this shell. |

At the end of a line, Tonari first looks for a matching command in history. When typing a new command, the dim suffix can come from the current directory, an executable on PATH, a shell name such as `$PATH`, or a literal word list registered with Bash’s `complete -W`. Try `cd Pr` in a directory containing `Projects/`, then change `Pr` to `Pi` to see `Pictures/` if it exists. After accepting an ordinary file or registered word with Right, start typing the next argument. A directory or a `complete -o nospace` candidate lets you continue the same argument. Enter submits the edited line, including only the suggestions you have accepted. Programmable completion functions run when you press Tab.

A simple `cd` or `cat` history hint can become obsolete when its operand disappears. Tonari checks the operand in the current directory before offering that line. You can still retrieve it with history search. In a multiline draft, ↑ and ↓ move between lines before reaching history. Ctrl-P and Ctrl-N browse commands chronologically.

Tab shows up to eight rows and four columns. The list omits a repeated directory prefix where possible. Selection still inserts the full path. With multiple results, the arrow keys move between candidates even in a single column. PageUp and PageDown move a page. While editing the filter, Left and Right move the filter cursor. A Tab without matches rings the terminal bell.

Alt-? asks before listing 100 or more matches. Use `bind 'set completion-query-items 50'` to change the threshold or 0 to skip confirmation. Use `bind 'set page-completions on'` for page breaks. Space continues and q stops.

Completion lists mark directories with `/` and executables, shell builtins, functions and aliases with `*`. The builtins `.` and `:` keep their plain names. Regular files and opaque values such as Git branch names keep their original spelling. The displayed `*` and colors never enter the edited line. Directory insertion continues to honor `mark-directories`. On color terminals the defaults follow macOS `ls -G` and GNU `ls --color` on Linux. The list honors the `di`, `ex` and `fi` fields of `LS_COLORS`, or the directory and executable colors of BSD `LSCOLORS`. Use `NO_COLOR=1` or `bind 'set colored-stats off'` to disable color. Use `bind 'set visible-stats off'` to disable extra marks.

When a simple command such as `gti log -- "a b"` fails lookup and swapping adjacent letters identifies only `git`, the next blank prompt shows the corrected line in dim text. Press Right to edit it, then Enter to run it. Enter alone submits an empty line. Typing or recalling history dismisses the offer. Set `TONARI_COMMAND_CORRECTION=0` to disable it.

An installed `command_not_found_handle` takes precedence, including the default Pay Respects handler. To use Tonari’s hint alongside the manual Pay Respects `f` command, put `eval "$(pay-respects bash --alias --nocnf)"` in `~/.bashrc`. When switching from the default integration, replace its initialization line and open a fresh shell. [Pay Respects configuration](https://github.com/iffse/pay-respects#how-to-pay-respects)

With the default history setting, Tonari shares its journal across sessions under `$XDG_STATE_HOME/tonari` or `~/.local/state/tonari`. An explicit alternative `HISTFILE` selects a separate plain history file.

### Starship

To use an installed Starship prompt, add the following line to your interactive `~/.bashrc`.

```bash
eval "$(starship init bash)"
```

With Starship 1.27.0, `eval "$(starship init bash --print-full-init)"` loads the same Bash hook with one fewer Starship launch. [Starship measurements](benchmarks.md#starship-filter)

## Pipeline exit status and `wait`

By default, `pipefail` is off and a pipeline returns the status of its final stage. With `set -o pipefail`, it returns the status of the rightmost stage that failed, or 0 if every stage succeeded. The setting in effect when the pipeline starts determines which rule applies.

```bash
set -o pipefail
(exit 19) | (exit 7) | true &
job=$!
set +o pipefail
wait "$job"
printf '%s\n' "$?"   # 7
```

To collect a background pipeline's result, save `$!` immediately after launch and use `wait "$job"`. A bare `wait` waits for all background jobs and returns 0 when the wait completes normally.

If you pass the PID of a nonfinal stage, Tonari returns that stage's own status as soon as it finishes. In this example, waiting for the first stage's PID yields 19, and a subsequent `wait "$job"` yields 7. [Bash comparison and regression evidence](compatibility.md#launch-status-speed)

<a id="build"></a>

## Build and test

For a distribution build, install the pinned toolchain and build on the target OS and architecture. The build optimizes the Rust standard library along with Tonari. On Linux, install binutils for the binary checks. The script verifies the static musl PIE on Linux and the arm64 executable’s linkage on macOS.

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

On macOS arm64 and Linux x86-64, the distribution build runs a small shell workload in an instrumented Tonari build, then uses its execution counts to compile the release. The build prints the merged profile path to stderr and saves the profile by SHA-256 under `$CARGO_TARGET_DIR/release-profiles/<target>/` (default `target`). The release-size CI artifacts include these profiles. To rebuild with the same compiler input, use the original revision, pinned toolchain, flags and saved profile. Two live training runs can produce different counts as the shell's hash tables choose new random seeds.

```sh
TONARI_PGO_PROFILE=/path/to/saved.profdata tools/build-release.sh --offline
```

The build script uses Python 3 to read Cargo’s configured target directory when `CARGO_TARGET_DIR` is unset. The offline command uses locally installed toolchain components and cached Cargo dependencies. `tools/build-release.sh --host-toolchain` uses the installed compiler and prebuilt standard library.

For development, use `cargo build --locked` and `cargo test --locked`. The shell and terminal regression suite compares against GNU Bash 5.2 or 5.3. Build the release executable first. [Source build instructions](../README.md#install-and-try-it)

On macOS the system ships Bash 3.2. If you installed a newer Bash through Homebrew, select it with `REFERENCE_BASH`.

```sh
REFERENCE_BASH="$(brew --prefix bash)/bin/bash" python3 tests/shell.py target/release/tonari
```

On Linux, if `/bin/bash` is a supported reference version, run `python3 tests/shell.py target/release/tonari`. [Regression guide](compatibility.md)

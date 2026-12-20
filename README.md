# Tonari

[Japanese](README.ja.md) · [Install](#install-and-try-it) · [User guide](docs/guide.md)

**Keep your Bash setup. Get fast startup and fish-style completion out of the box.**

Tonari is a fast, lightweight Bash-compatible shell written in Rust. Use it as your everyday login shell on macOS and Linux.

I wanted a faster prompt than I got with zsh on my Mac. I built Tonari for the simplicity of Bash and fish-style completion without extra configuration.

![Starship in Tonari with an inline suggestion for ls src/ and the completion menu after two Tabs](docs/media/tonari.png)

<details>
<summary>Watch a clean login, path completion and history search (18s)</summary>

![Accept a directory, expand s/e/high to src/editor/highlight.rs and recall a Git command](docs/media/vanilla.gif)

</details>

<details>
<summary>Watch Starship with a Powerline prompt (12s)</summary>

![Filter 47 matches down to two, select session.rs and run the command](docs/media/starship.gif)

</details>

## Speed and memory · 1.0.0

- **Everyday use** — Across four startup and Tab completion tasks, Tonari ran **1.5–7.2× as fast as Bash on Linux** and **2.5–21.9× on macOS**.
- **Scripts** — Tonari beat Bash in all 125 cases in our Linux suite, with a **median speedup of 6.8×**. It also beat ksh93 and dash in most comparable cases.
- **Memory** — Tonari had **lower median memory use (RSS) than Bash** in all 29 Linux memory tests.

[![Median times for five shells. Tonari summed 10,000 integers in 3.070 ms and processed a 1,000-line log in 1.531 ms.](docs/media/speed.png)](docs/benchmarks.md#preview-five)

<details>
<summary>Compare loops, log processing, function calls and startup (20s)</summary>

![Animated comparison of Tonari, Bash, zsh, ksh93 and dash](docs/media/speed.gif)

</details>

<details>
<summary>See times for each task on Linux and macOS</summary>

The tables show medians with login profiles disabled and no pauses between keystrokes. The path completion test used a directory with 1,000 files. The demos slow down the keystrokes so you can follow along.

#### Linux (x86-64, WSL2)

| Time to see the result | Tonari | Bash 5.2.37 |
|---|---:|---:|
| Start a login shell and see the first prompt | **0.500 ms** | 1.100 ms |
| Start, complete a path and run `echo` | **1.182 ms** | 1.798 ms |
| Complete the common prefix of 10,000 filenames | **2.735 ms** | 4.723 ms |
| Complete the common prefix of 10,000 commands on PATH | **17.592 ms** | 126.055 ms |

#### macOS (Apple M1)

| Time to see the result | Tonari | Bash 5.3.20 |
|---|---:|---:|
| Start a login shell and see the first prompt | **3.223 ms** | 7.994 ms |
| Start, complete a path and run `echo` | **3.860 ms** | 79.008 ms |
| Complete the common prefix of 10,000 filenames | **4.229 ms** | 92.465 ms |
| Complete the common prefix of 10,000 commands on PATH | **89.078 ms** | 221.047 ms |

With 100,000 history entries loaded, typing `q` brought up the oldest entry as an inline suggestion in **0.221 ms on Linux** and **0.316 ms on macOS**.

</details>

<details>
<summary>Compare five shells on scripts and public benchmarks (Linux)</summary>

In our suite, Tonari was faster than Bash in 125 of 125 cases, ksh93 in 123 of 124, dash in 14 of 15 and zsh in 15 of 15. The chart above uses separate [hyperfine](https://github.com/sharkdp/hyperfine) measurements.

Across the three public suites, Tonari ran **1.1–3.3× as fast as Bash**. Each cell shows the median speed ratio for cases shared by all five shells. A ratio of 1.00× means roughly equal performance.

| Suite | Cases | vs Bash | vs zsh | vs ksh93 | vs dash |
|---|---:|---:|---:|---:|---:|
| ShellBench | 47 | 3.28× | 3.17× | 1.34× | 1.19× |
| Koala | 12 | 1.12× | 1.97× | 1.02× | 1.00× |
| UnixBench | 4 | 1.23× | 1.82× | 1.15× | 1.00× |

</details>

<details>
<summary>Compare memory use with Bash (Linux x86-64, WSL2)</summary>

| Median RSS at the prompt (KiB) | Tonari | Bash 5.2.37 |
|---|---:|---:|
| 50,000 saved commands at startup | 3,948 | 9,508 |
| After running `history 3` in that shell | 8,024 | 9,508 |
| Empty history at startup | 2,840 | 3,680 |
| After opening and closing a list of 20,000 completions three times | 4,564 | 4,852 |

We measured four interactive tasks and 25 scripts after their first run. Bash used less memory in some tests when shared pages were counted proportionally (PSS). [Method and full results](docs/benchmarks.md#preview-memory)

</details>

<details>
<summary>Earlier macOS measurements (Apple M1)</summary>

In a separate Apple M1 comparison, Tonari used less memory than Bash after the first run in [22 of 25 workloads](docs/benchmarks.md#scalar-memory-20261216).

| [Idle shell footprint](docs/benchmarks.md#idle-memory-20261216) (median on Apple M1, macOS) | Tonari | GNU Bash 5.3.20 |
|---|---:|---:|
| Empty history | 1,184 KiB | 2,736 KiB |
| 50,000 saved commands | 2,400 KiB | 7,024 KiB |
| After opening and closing a list of 20,000 completions three times | 2,528 KiB | 4,240 KiB |

</details>

Pre-release measurements, versions and reproduction steps for [Linux](docs/benchmarks.md#preview-five) and [macOS](docs/benchmarks.md#preview-macos)

## Built-in fish-style completion and history search

- **Suggestions as you type** — Type `cd Pr` where `Projects/` exists. Even with empty history, Tonari shows `ojects/` in dim text. Press → to accept the suggestion or Alt-F for just the next argument.
- **Short paths** — Type `cat s/b/c/ker` and press Tab to complete a path like `cat src/backend/cuda/kernel.cu` in one step.
- **Filter completions** — Press Tab to list matches, Tab again to select, [Ctrl-S to filter or Esc to cancel](docs/guide.md#completion).
- **Search across sessions** — Press Ctrl-R, then Tab and type `ssh 15432` to find both terms in either order.

## A login shell for your Bash setup

[Make Tonari your login shell](docs/guide.md#login) and keep `/bin/bash` in place. After you log in again, `$SHELL` ends in `/libexec/tonari/bash`, so tools that check the filename see Bash. Scripts can also check `$BASH_VERSION`.

**Many tools work with your existing Bash setup.** For example, [nvm, bash-completion and Starship](docs/guide.md#starship) work without Tonari-specific changes.

### macOS with Homebrew

A `~/.bashrc` check for Homebrew Bash by path is false in Tonari. Look for one:

```sh
grep -n 'bin/bash' ~/.bashrc
```

If you find a line like the first one below, check the version instead. Tonari reports Bash 5.2, and the macOS system Bash 3.2 still skips the block.

```diff
-if [[ $BASH -ef /opt/homebrew/bin/bash ]]; then
+if (( BASH_VERSINFO[0] >= 5 )); then
```

To keep the path check, copy the commands in the block to [`~/.config/tonari/rc`](docs/guide.md#settings).

## Install and try it

[macOS](docs/install.md#macos) · [Debian / Ubuntu / WSL2](docs/install.md#apt) · [Fedora / openSUSE](docs/install.md#rpm) · [Build from source](docs/install.md#source)

- Run `tonari` to start with your `~/.bashrc` and `exit` to return to your shell. Your login shell stays the same.
- [Try a script](docs/guide.md#scripts) with `tonari ./build.sh`.

## Bash and POSIX sh compatibility

Tonari implements Bash syntax and behavior from scratch in Rust. [CI](.github/workflows/posix-shell.yml) compares Tonari with GNU Bash 5.2.21 (Ubuntu 24.04) and 5.3.20, and tests POSIX behavior in `sh` mode.

| Selected tests and examples | Scope | Result |
|---|---|---|
| GNU Bash 5.3 regression tests | `run-quote`, `run-extglob`, `run-procsub` and others | 26 groups matched expected output |
| yash | POSIX shell (`sh`) | 11,034 of 11,079 passed (99.6%) |
| Oils | Extended patterns (`extglob-match`) | All 29 passed |
| bensch | Interactive shell (`posix_core`) | All 119 passed |
| [Pnut](docs/compatibility.md#pnut) | Shell-based C compiler | Rebuilt itself byte for byte |
| brainbash | Brainfuck interpreter written in Bash | Ran unmodified and printed `A` |

[Full test results](docs/compatibility.md#external-results) · [Differences from Bash](docs/compatibility.md#intentional-differences)

## Acknowledgments

Thank you to the people behind [GNU Bash](https://www.gnu.org/software/bash/), [fish](https://fishshell.com/) and [ksh93](https://github.com/ksh93/ksh). Bash guides how Tonari runs scripts, fish inspired its interactive completion, and ksh93 showed us how to [run subshells without always starting a new process](docs/ksh93.md).

We also learned from [fzf](https://github.com/junegunn/fzf) for filtering, [Neovim](https://neovim.io/) for redrawing the picker, and [ripgrep](https://github.com/BurntSushi/ripgrep) and [Align](https://github.com/sanohiro/align) for searching and splitting text.

## License

[MIT](LICENSE)

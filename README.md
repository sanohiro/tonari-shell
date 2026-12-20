# Tonari

[Japanese](README.ja.md) · [Install](#install-and-try-it) · [User guide](docs/guide.md)

**Keep your Bash setup. Get fast startup and fish-style completion out of the box.**

Tonari is a fast, lightweight Bash-compatible shell written in Rust. Use it as your everyday login shell on macOS and Linux.

I wanted a faster prompt than I got with zsh on my Mac. I built Tonari for the simplicity of Bash and fish-style completion without extra configuration.

![Starship in Tonari shows an inline suggestion for ls src/ and the selection after two Tabs](docs/media/tonari.png)

<details>
<summary>Watch login, completion and history (17s)</summary>

![Accept a directory, expand a short path and search saved commands](docs/media/vanilla.gif)

</details>

<details>
<summary>Filter completions with Starship (12s)</summary>

![Filter 47 source entries to two matches and select the directory](docs/media/starship.gif)

</details>

<details>
<summary>Compare startup, log processing and UnixBench shell scripts (20s)</summary>

![First prompt, launch and exit, a log report and eight UnixBench workers](docs/media/speed.gif)

</details>

Keystrokes are paced for readability. The timings come from separate runs.

## 1.0.0 preview

On Linux x86-64 (WSL2), Tonari beat zsh 5.9 in **all 68 comparable ShellBench tests**. Throughput reached at least twice that of zsh in **36 of 68** tests on Linux and **46 of 67** on Apple M1.

| Wins vs zsh 5.9 / comparable cases | Linux x86-64 (WSL2) | macOS (M1) |
|---|---:|---:|
| [ShellBench](https://github.com/shellspec/shellbench) | **68 / 68** | **65 / 67** |
| [Koala](https://github.com/kbensh/koala/tree/268b8de57d4e335e7e0f6fa8b2c73991e68c0c29/oneliners/scripts) | **12 / 12** | **8 / 12** |

We counted a win only when Tonari delivered at least 1.05× the throughput in both execution orders. The remaining cases were close or changed winners when we reversed the order. [All results, close calls, exclusions and commands](docs/benchmarks.md#public-preview)

### Interactive use

We ran the Linux x86-64 distribution build (musl) and Bash without profiles on WSL2. Each time is the median over 60 sessions, measured until the pseudo-terminal received the result.

| Action | Tonari | Bash |
|---|---:|---:|
| Start a login shell and see the first prompt | 0.580 ms | 1.141 ms |
| Display the first character | 0.084 ms | 0.098 ms |
| Press Tab to complete one filename among 1,000 | 0.403 ms | 0.345 ms |
| Press Enter to see the output of `echo` | 0.411 ms | 0.132 ms |
| Press ↑ to recall the previous command | 0.087 ms | 0.078 ms |

### Running scripts

Median time from launch to exit for eight parallel UnixBench shell script workers on WSL2.

| Tonari | dash | ksh93 | Bash | zsh |
|---:|---:|---:|---:|---:|
| **9.603 ms** | 9.770 ms | 10.719 ms | 11.292 ms | 17.594 ms |

<details>
<summary>Compare a log report timed with hyperfine and the UnixBench scripts</summary>

[![Log report in 1.576 ms for ksh93 and 2.077 ms for Tonari. Eight workers in 9.603 ms for Tonari and 9.770 ms for dash.](docs/media/speed.png)](docs/benchmarks.md#readme-preview)

</details>

[Measurements, versions and commands](docs/benchmarks.md#readme-preview) · [More benchmarks](#speed)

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

## Speed

With both shells already running on Apple M1, Tonari had a lower median first-run time than Bash in [all 25 workloads tested](docs/benchmarks.md#idle-memory-20261216).

| Task (median on Apple M1, macOS) | Tonari | GNU Bash 5.3.20 |
|---|---:|---:|
| [Login to first prompt with bash-completion](docs/benchmarks.md#scalar-memory-20261216) | 32.8 ms | 57.7 ms |
| [Tab to eighth visible name in a directory with 4,000 symlinks](docs/benchmarks.md#completion-grid) | 2.68 ms | 38.11 ms |
| [Launch with nvm and run `node --version`](docs/benchmarks.md#expansion-command-review) | 204 ms | 259 ms |

## Memory

In a separate Apple M1 comparison, Tonari used less memory than Bash after the first run in [22 of 25 workloads](docs/benchmarks.md#scalar-memory-20261216).

| [Idle shell footprint](docs/benchmarks.md#idle-memory-20261216) (median on Apple M1, macOS) | Tonari | GNU Bash 5.3.20 |
|---|---:|---:|
| Empty history | 1,184 KiB | 2,736 KiB |
| 50,000 saved commands | 2,400 KiB | 7,024 KiB |
| After opening and closing a list of 20,000 completions three times | 2,528 KiB | 4,240 KiB |

## Acknowledgments

Thank you to the people behind [GNU Bash](https://www.gnu.org/software/bash/), [fish](https://fishshell.com/) and [ksh93](https://github.com/ksh93/ksh). Bash guides how Tonari runs scripts, fish inspired its interactive completion, and ksh93 showed us how to [run subshells without always starting a new process](docs/ksh93.md).

We also learned from [fzf](https://github.com/junegunn/fzf) for filtering, [Neovim](https://neovim.io/) for redrawing the picker, and [ripgrep](https://github.com/BurntSushi/ripgrep) and [Align](https://github.com/sanohiro/align) for searching and splitting text.

## License

[MIT](LICENSE)

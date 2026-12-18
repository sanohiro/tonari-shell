# Tonari

[日本語](README.ja.md) · [User guide](docs/guide.md)

**Keep your Bash setup. Get fish-style completion out of the box.** Tonari is a fast, lightweight Bash-compatible shell written in Rust for macOS and Linux.

I wanted a faster prompt than I got with zsh on my Mac. I built Tonari for the simplicity of Bash and fish-style completion without extra configuration.

## Install and try it

[macOS](docs/install.md#macos) · [Debian / Ubuntu / WSL2](docs/install.md#apt) · [Fedora / openSUSE](docs/install.md#rpm) · [Build from source](docs/install.md#source)

- Run `tonari` to start with your `~/.bashrc` and `exit` to return to your shell. Your login shell stays the same.
- [Try a script](docs/guide.md#scripts) with `tonari ./build.sh`.

## Completion and history

- Type `cd Pr` where `Projects/` exists. Tonari suggests the rest even with empty history. Press → to accept a suggestion or Alt-F for just the next argument.
- Type `cat s/b/c/ker` and press Tab to complete several directories at once, e.g. `cat src/backend/cuda/kernel.cu`.
- Multiple matches? Press Tab again to select, [Ctrl-S to filter or Esc to cancel](docs/guide.md#completion).
- Press Ctrl-R, then Tab and type `ssh 15432` to search across sessions for both terms in either order.

## Bash and POSIX sh compatibility

You can [make Tonari your login shell](docs/guide.md#login) and keep `/bin/bash` in place. Use the [Bash setup](docs/guide.md#starship) for nvm, bash-completion and Starship.

Tonari implements Bash syntax and behavior from scratch in Rust. [CI](.github/workflows/posix-shell.yml) compares Tonari with GNU Bash 5.2.21 (Ubuntu 24.04) and 5.3.20, and tests POSIX behavior in `sh` mode.

| Selected tests and examples | Scope | Result |
|---|---|---|
| GNU Bash 5.3 regression tests | `run-quote`, `run-extglob`, `run-procsub` and others | 26 groups matched expected output |
| yash | POSIX shell (`sh`) | 11,034 of 11,079 passed (99.6%) |
| Oils | Extended patterns (`extglob-match`) | All 29 passed |
| bensch | Interactive shell (`posix_core`) | All 119 passed |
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

---

Tonari’s original code and docs use the [MIT License](LICENSE). Dependencies and upstream tests retain their own licenses.

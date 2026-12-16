"""Time startup, two submitted commands and a numbered listing in private PTYs."""

import argparse
import os
import statistics
import tempfile
import time
from pathlib import Path

from bench_history import PROMPT, read_until, terminal


def sample(shell, home, commands, expected):
    stamps = [time.perf_counter_ns()]
    with terminal(shell, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        stamps.append(time.perf_counter_ns())
        for command in commands:
            os.write(fd, command.encode() + b"\r")
            read_until(fd, b"\x1b[?2004h")
            stamps.append(time.perf_counter_ns())
        listing = "history 3 >out; echo DON''E"
        os.write(fd, listing.encode() + b"\r")
        read_until(fd, b"DONE\r\n")
        stamps.append(time.perf_counter_ns())
        rows = (home / "out").read_text().splitlines()
        wanted = [f"{i:5}  {line}" for i, line in enumerate([*commands, listing], expected)]
        if rows != wanted:
            raise ValueError((shell, rows, wanted))
    return [(b - a) / 1e6 for a, b in zip(stamps, stamps[1:])]


def measure(args, home, lines, rule, commands, expected):
    journal = home / ".local/state/tonari/history"
    journal.parent.mkdir(parents=True, exist_ok=True)
    journal.write_text("".join(f"1\t15\t0\t/\t{s}\n" for s in lines))
    (home / ".bash_history").write_text("".join(s + "\n" for s in lines))
    limit = len(lines) + 10
    (home / "rc").write_text(f"PS1='tonari$ '; HISTSIZE={limit}; HISTFILESIZE={limit}; "
                             f"HISTCONTROL='{rule}'\n")
    size = journal.stat().st_size
    samples = {shell: [] for shell in args.shells}
    order = args.shells
    for i in range(args.runs + 2):
        for shell in order:
            os.truncate(journal, size)
            times = sample(shell, home, commands, expected)
            if i >= 2:
                samples[shell].append(times)
        order = order[1:] + order[:1]
    for shell, data in samples.items():
        print(len(lines), rule or "default", commands[0], Path(shell).name,
              *(round(statistics.median(col), 3) for col in zip(*data)), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shells", nargs="+", type=lambda s: str(Path(s).resolve()))
    parser.add_argument("--count", type=int, default=50000)
    parser.add_argument("--runs", type=int, default=11)
    parser.add_argument("--dense", action="store_true")
    args = parser.parse_args()
    n = args.count
    if n < 2 or args.runs < 1 or (args.dense and n % 2):
        parser.error("need positive runs and count >= 2 (even for --dense)")
    print("rows rule command shell startup_ms first_ms next_ms listing_ms")
    with tempfile.TemporaryDirectory() as directory:
        home = Path(directory)
        if args.dense:
            for dense in (False, True):
                lines = [":" if dense and i % 2 else f": {i}" for i in range(n)]
                measure(args, home, lines, "erasedups", [lines[-1], ": other"],
                        n // 2 + 1 if dense else n)
        else:
            lines = [f"echo {i}" for i in range(n)]
            for rule in ("", "ignoredups", "erasedups", "ignoredups:erasedups"):
                measure(args, home, lines, rule, [lines[-1], "echo other"], n if rule else n + 1)


if __name__ == "__main__":
    main()

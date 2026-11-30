"""Measure a visible edit inside a quoted word and an editable newline on a real PTY."""
import argparse
from collections import defaultdict
import fcntl
import os
from pathlib import Path
import select
import statistics
import struct
import tempfile
import termios
import time

from bench_history import PROMPT, terminal
from bench_io import read_until


def sample(shell, home, bash, newline):
    result = home / "result"
    result.unlink(missing_ok=True)
    with terminal(shell, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        # Fit the entire sample on the terminal, so the only newline is the edit.
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 1000, 0, 0))
        prefix = b"save " + b"plain " * 120
        line = prefix + (b"done" if newline else b"'quoted")
        os.write(fd, b"\x1b[200~" + line + b"\x1b[201~")
        read_until(fd, b"done" if newline else b"quoted")
        # Drain late suggestion/resize paints before timing this keystroke.
        while select.select([fd], [], [], .01)[0]:
            os.read(fd, 65536)
        start = time.perf_counter_ns()
        if newline:
            os.write(fd, b"\x16\n" if bash else b"\x1b\r")
            read_until(fd, b"\n")
        else:
            os.write(fd, b"Z")
            read_until(fd, b"Z")
        elapsed = (time.perf_counter_ns() - start) / 1e6
        if result.exists():
            raise ValueError("edit submitted the unfinished line")
        os.write(fd, b"save second\r" if newline else b"'\r")
        read_until(fd, b"\x1b[?2004h")
        expected = b"done\nsecond\n" if newline else b"quotedZ\n"
        # Multiple physical lines can publish an editor-mode marker between them.
        if result.read_bytes() != expected:
            raise ValueError(f"{shell}: {result.read_bytes()!r} != {expected!r}")
        return elapsed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", type=Path, nargs="+")
    parser.add_argument("--bash", type=Path)
    parser.add_argument("--runs", type=int, default=31)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("use a positive number of trials")
    shells = [p.resolve() for p in args.shell]
    bash = args.bash.resolve() if args.bash else None
    if bash:
        shells.append(bash)
    with tempfile.TemporaryDirectory() as temp:
        home = Path(temp)
        (home / "rc").write_text("PS1='tonari$ '; HISTFILE=/dev/null\n"
                                 "save() { printf '%s\\n' \"${!#}\" >> result; }\n")
        for newline in (False, True):
            samples = defaultdict(list)
            for n in range(3 + args.runs):
                for shell in shells[n % len(shells):] + shells[:n % len(shells)]:
                    value = sample(shell, home, shell == bash, newline)
                    if n >= 3:
                        samples[shell].append(value)
            for shell, values in samples.items():
                p95 = sorted(values)[(len(values) * 95 - 1) // 100]
                print(f"{'Newline' if newline else 'Quoted edit'} {shell} "
                      f"{statistics.median(values):.3f} / {p95:.3f} ms", flush=True)


if __name__ == "__main__":
    main()

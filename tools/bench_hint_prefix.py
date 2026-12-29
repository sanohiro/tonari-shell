"""Time a visible history hint, a repeat and Backspace after a failed extension."""

import argparse
from contextlib import ExitStack
import fcntl
import os
from pathlib import Path
from statistics import median
import struct
import tempfile
import termios
import time

from bench_history import PROMPT, read_until, terminal


def fixture(home, count, prefix):
    (home / "rc").write_text(
        f'PS1="tonari$ "\nHISTFILE="$HOME/history"\nHISTSIZE={count + 2}\n'
        'save() { printf "%s\\n" "$@" >result; }\n'
    )
    with (home / "history").open("wb") as history:
        for c in (b"q", b"w"):
            history.write(prefix + c + b" " + c + b"-winner\n")
        for i in range(count):
            history.write(prefix + b"x " + str(i).encode() + b"\n")


def sample(fd, prefix, c):
    def step(keys, end):
        start = time.monotonic_ns()
        os.write(fd, keys)
        read_until(fd, end)
        return (time.monotonic_ns() - start) / 1e6

    paste = b"\x1b[200~" + prefix + c + b"\x1b[201~"
    hint = c + b"-winner"
    first = step(paste, hint)
    step(b"\x03", PROMPT)
    same = step(paste, hint)
    step(b"!", b"!")
    # Allow the failed search to complete before the next input.
    time.sleep(.01)
    back = step(b"\x7f", hint)
    return first, same, back


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("shells", type=Path, nargs="+")
    cli.add_argument("--entries", nargs="+", type=int, default=[8192, 16384, 32768])
    cli.add_argument("--runs", type=int, default=21)
    args = cli.parse_args()
    if args.runs < 1:
        cli.error("expected a positive sample count")
    prefix = b"save " + b"a" * 235
    for count in args.entries:
        with ExitStack() as stack:
            jobs = []
            for path in args.shells:
                home = Path(stack.enter_context(tempfile.TemporaryDirectory()))
                fixture(home, count, prefix)
                fd = stack.enter_context(terminal(path.resolve(), home, "/usr/bin:/bin",
                                                  home / "rc", prompt=PROMPT))
                fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 32, 768, 0, 0))
                jobs.append((path, home, fd, []))
            for i in range(args.runs + 2):
                k = i % len(jobs)
                c = b"q" if i % 2 else b"w"
                for _, home, fd, times in jobs[k:] + jobs[:k]:
                    elapsed = sample(fd, prefix, c)
                    if i >= 2:
                        times.append(elapsed)
                    if i == args.runs + 1:
                        os.write(fd, b"\x1b[C\r")
                        read_until(fd, b"\x1b[?2004h")
                        expected = prefix[5:] + c + b"\n" + c + b"-winner\n"
                        if (home / "result").read_bytes() != expected:
                            raise ValueError("wrong accepted arguments")
                    else:
                        os.write(fd, b"\x03")
                        read_until(fd, PROMPT)
            for path, _, _, times in jobs:
                print(count, path, *(f"{median(s):.3f} [{min(s):.3f},{max(s):.3f}]"
                                     for s in zip(*times)), flush=True)


if __name__ == "__main__":
    main()

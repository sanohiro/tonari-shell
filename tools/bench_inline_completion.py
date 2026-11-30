"""Measure idle completion from a keystroke to the visible suffix, and verify Right."""
import argparse
import math
import os
from pathlib import Path
import statistics
import tempfile
import time

from bench_history import PROMPT, read_until, terminal


def sample(shell, home, prefix, expected):
    with terminal(shell, home, home / "bin", prompt=PROMPT) as fd:
        points = []
        for packet, shown in [(prefix, expected[len(prefix):]),
                              (expected[len(prefix):len(prefix) + 1], expected[len(prefix) + 1:])]:
            start = time.perf_counter_ns()
            os.write(fd, packet)
            read_until(fd, b"\x1b[2m" + shown + b"\x1b[0m")
            points.append((time.perf_counter_ns() - start) / 1e6)
        os.write(fd, b"\x1b[C\x01printf '%s|' \x05 >chosen\r")
        read_until(fd, b"\x1b[?2004h")
        if (home / "chosen").read_bytes() != b"|".join(expected.split()) + b"|":
            raise ValueError(f"incorrect insertion for {prefix!r}")
        return points


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", nargs="+", type=Path)
    parser.add_argument("--runs", type=int, default=21)
    parser.add_argument("--files", type=int, default=20000)
    args = parser.parse_args()
    shells = [p.resolve() for p in args.shell]
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        (home / "Pictures").mkdir()
        (home / "Projects").mkdir()
        (home / "bin").mkdir()
        (home / "bin" / "qraft-alpha").touch(mode=0o755)
        (home / "files").mkdir()
        for i in range(args.files):
            (home / "files" / f"item-{i:05d}").touch()
        for prefix, expected in [(b"cd Pr", b"cd Projects/"),
                                 (b"qra", b"qraft-alpha"),
                                 (b"cat files/it", b"cat files/item-00000")]:
            samples = {s: [] for s in shells}
            for i in range(args.runs + 3):
                for s in shells[i % len(shells):] + shells[:i % len(shells)]:
                    # Avoid learning the outgoing prompt's verification command.
                    journal = home / ".local/state/tonari/history"
                    journal.unlink(missing_ok=True)
                    point = sample(s, home, prefix, expected)
                    if i >= 3:
                        samples[s].append(point)
            for s in shells:
                values = []
                for series in zip(*samples[s]):
                    ordered = sorted(series)
                    values.append(f"{statistics.median(ordered):.3f}/{ordered[math.ceil(.95*len(ordered))-1]:.3f}")
                print(prefix.decode(), s.name, *values, sep=" | ", flush=True)


if __name__ == "__main__":
    main()

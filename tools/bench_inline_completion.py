"""Measure idle completion from a keystroke to the visible suffix, and verify Right."""
import argparse
import math
import os
from pathlib import Path
import statistics
import shlex
import tempfile
import time

from bench_history import PROMPT, read_until, terminal


def sample(shell, home, prefix, expected, rc=None):
    with terminal(shell, home, home / "bin", rc, prompt=PROMPT) as fd:
        points = []
        for packet, shown in [(prefix, expected[len(prefix):]),
                              (expected[len(prefix):len(prefix) + 1], expected[len(prefix) + 1:])]:
            start = time.perf_counter_ns()
            os.write(fd, packet)
            read_until(fd, b"\x1b[2m" + shown + b"\x1b[0m")
            points.append((time.perf_counter_ns() - start) / 1e6)
        (home / "chosen").unlink(missing_ok=True)
        os.write(fd, b"\x1b[C\x01printf '%s|' \x05 >chosen\r")
        read_until(fd, b"\x1b[?2004h")
        if (home / "chosen").read_bytes() != b"|".join(expected.split()) + b"|":
            raise ValueError(f"incorrect insertion for {prefix!r}")
        return points


def slow_sample(shell, home, library, collated):
    rc = home / "delayrc"
    rc.write_text(("export LC_ALL=ja_JP.UTF-8\n" if collated else "") +
                  f"export DYLD_INSERT_LIBRARIES={shlex.quote(str(library))}\n"
                  f"exec {shlex.quote(str(shell))} --norc -i\n")
    with terminal(shell, home, home / "bin", rc, prompt=PROMPT) as fd:
        if collated:
            os.write(fd, b"echo sampl")
            read_until(fd, b"\x1b[2me-long\x1b[0m")
            os.write(fd, b"e")
        else:
            os.write(fd, b"cd sa")
        read_until(fd, b"<slow-stat>")
        start = time.perf_counter_ns()
        os.write(fd, b"x")
        read_until(fd, b"x")
        elapsed = (time.perf_counter_ns() - start) / 1e6
        time.sleep(.12)
        (home / "chosen").unlink(missing_ok=True)
        os.write(fd, b"\x1b[C\x01printf '%s|' \x05 >chosen\r")
        read_until(fd, b"\x1b[?2004h")
        if (home / "chosen").read_bytes() != (b"echo|samplex|" if collated else b"cd|sax|"):
            raise ValueError("accepted an expired hint")
        return elapsed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", nargs="+", type=Path)
    parser.add_argument("--runs", type=int, default=21)
    parser.add_argument("--files", type=int, default=20000)
    parser.add_argument("--saved", action="store_true", help="seed a missing and a usable history operand")
    parser.add_argument("--slow-stat", action="store_true", help="interrupt a delayed directory stat on macOS")
    parser.add_argument("--slow-lstat", action="store_true", help="interrupt a delayed collated hint recheck on macOS")
    args = parser.parse_args()
    shells = [p.resolve() for p in args.shell]
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        if args.slow_stat or args.slow_lstat:
            from bench_completion_display import delay_library
            library = delay_library(home, link=args.slow_lstat)
            (home / "sample").unlink()
            if args.slow_lstat:
                (home / "sample-long").touch()
            else:
                (home / "Projects").mkdir()
                (home / "sample").symlink_to(home / "Projects", target_is_directory=True)
            delays = {s: [] for s in shells}
            for i in range(args.runs + 3):
                for shell in shells[i % len(shells):] + shells[:i % len(shells)]:
                    elapsed = slow_sample(shell, home, library, args.slow_lstat)
                    if i >= 3:
                        delays[shell].append(elapsed)
            probe = "lstat" if args.slow_lstat else "stat"
            for shell, points in delays.items():
                print(shell.name, f"key during 100 ms {probe}", statistics.median(points),
                      sorted(points)[math.ceil(.95 * len(points)) - 1])
            return
        (home / "Pictures").mkdir()
        (home / "Projects").mkdir()
        (home / "bin").mkdir()
        (home / "bin" / "qraft-alpha").touch(mode=0o755)
        (home / "files").mkdir()
        for i in range(args.files):
            (home / "files" / f"item-{i:05d}").touch()
        rc = None
        cases = [(b"cd Pr", b"cd Projects/"), (b"qra", b"qraft-alpha"),
                 (b"cat files/it", b"cat files/item-00000")]
        if args.saved:
            (home / "files/target-only").touch()
            rc = home / "rc"
            rc.write_text("history -s 'cat files/target-only'; history -s 'cat files/target-gone'\n")
            cases = [(b"cat files/ta", b"cat files/target-only")]
        for prefix, expected in cases:
            samples = {s: [] for s in shells}
            for i in range(args.runs + 3):
                for s in shells[i % len(shells):] + shells[:i % len(shells)]:
                    # Avoid learning the outgoing prompt's verification command.
                    journal = home / ".local/state/tonari/history"
                    journal.unlink(missing_ok=True)
                    point = sample(s, home, prefix, expected, rc)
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

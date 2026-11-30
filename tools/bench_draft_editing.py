"""Measure physical arrows, literal newlines and counted vi put through the visible edit and verify argv."""
import argparse
import math
import os
from pathlib import Path
import select
import statistics
import tempfile
import time

from bench_editing import PASTE, END_PASTE
from bench_editor_input import visible
from bench_io import read_until
from bench_key_paint import BASH_RC, session


def sample(shell, bash, home, operation, size):
    first = b"a" * size
    second = b"b" * (size + 5) + b"Z"
    with session(shell, "Bash" if bash else "Tonari", home) as fd:
        if operation == "put":
            tail = b"t" * size + b"Z"
            visible(fd, PASTE + b"save x " + tail + END_PASTE, marker=b"Z")
            os.write(fd, b"\x1b")
            time.sleep(.06)
            os.write(fd, b"0wyl0w")
            while select.select([fd], [], [], .005)[0]:
                os.read(fd, 65536)
            start = time.perf_counter_ns()
            os.write(fd, b"2048Pi@")
            read_until(fd, b"@")
            elapsed = (time.perf_counter_ns() - start) / 1e6
            os.write(fd, b"\r")
            read_until(fd, b"\x1e")
            if (home / "result").read_bytes() != b"2\0" + b"x" * 2047 + b"@xx\0" + tail + b"\0":
                raise AssertionError(f"{shell}: counted put did not preserve both arguments")
            return elapsed
        draft = b"save '" + first
        if operation == "newlines":
            draft += b"Z"
            keys = (b"\x16\n" if bash else b"\x1b\r") * 32
            expected = first + b"Z" + b"\n" * 32 + b"@"
        else:
            draft += b"\n" + second
            if operation == "up":
                keys = b"\x1b[A"
                expected = first + b"@\n" + second
            else:
                keys = b"\x1b[B"
                expected = first + b"P\n" + second + b"@"
        visible(fd, PASTE + draft + END_PASTE, marker=b"Z")
        # End Readline's paste selection before inserting a quoted newline.
        os.write(fd, b"\x05")
        if operation == "down":
            os.write(fd, b"\x1b[AP")
            read_until(fd, b"P")
        while select.select([fd], [], [], .005)[0]:
            os.read(fd, 65536)
        start = time.perf_counter_ns()
        os.write(fd, keys + b"@")
        read_until(fd, b"@")
        elapsed = (time.perf_counter_ns() - start) / 1e6
        os.write(fd, b"\x05'\r")
        read_until(fd, b"\x1e")
        actual = (home / "result").read_bytes()
        if actual != b"1\0" + expected + b"\0":
            raise AssertionError(f"{shell} {operation} {size}: submitted argv differs")
        return elapsed


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("shells", nargs="+", type=Path)
    cli.add_argument("--bash", type=Path, help="GNU Readline quoted-insert control for literal newlines")
    cli.add_argument("--counted-put", action="store_true", help="compare shells with working counted vi put")
    cli.add_argument("--runs", type=int, default=9)
    args = cli.parse_args()
    if args.runs < 1:
        cli.error("runs must be positive")
    with tempfile.TemporaryDirectory() as temp:
        home = Path(temp)
        rc = BASH_RC
        if args.counted_put:
            rc += "set -o vi\nbind 'set keyseq-timeout 20'\n"
        (home / "rc").write_text(rc)
        rows = [64, 4096, 32768, 65536, 131072]
        workloads = [("put", [64, 16384, 65536])] if args.counted_put else [
            ("up", rows), ("down", rows), ("newlines", [64, 4096, 65536])]
        for op, sizes in workloads:
            shells = args.shells + ([args.bash] if op in ("newlines", "put") and args.bash else [])
            for size in sizes:
                values = {shell: [] for shell in shells}
                for i in range(args.runs + 2):
                    k = i % len(shells)
                    for shell in shells[k:] + shells[:k]:
                        elapsed = sample(shell.resolve(), shell == args.bash, home, op, size)
                        if i >= 2:
                            values[shell].append(elapsed)
                cells = [f"{s.name} {statistics.median(v):.3f}/{sorted(v)[math.ceil(.95*len(v))-1]:.3f}"
                         for s, v in values.items()]
                print(op, size, *cells, sep=" | ", flush=True)


if __name__ == "__main__":
    main()

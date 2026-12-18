"""Interleaved scaling checks for command substitution and variable patterns."""
import csv
import os
import statistics
import subprocess
import sys
import time

from bench_noninteractive import LOOPS


def cases():
    for n in (15, 30, 60):
        for case in ("cut", "cutpipe"):
            yield case, n, LOOPS[case].replace("i<30", f"i<{n}"), [], b"rin\n"
    for n in (2048, 4096, 8192):
        yield "case", n, ('s=x; p=$1; for ((i=0;i<2000;i++)); do case $s in $p) '
                          'exit 1;; esac; done; printf %s "$i"'), ["b" + "a"*n + "*"], b"2000"
    for n in (4096, 8192, 16384):
        for mode in ("/", "//"):
            yield "replace" + mode, n, ('s=$1; p=$2; r=${s' + mode + '$p/X}; printf %s "$r"'), [
                "a"*n, "?" + "a"*(n//2-2) + "b"], b"a"*n


def main(before, after, ksh):
    shells = dict(before=before, tonari=after, ksh93=ksh, bash="/usr/bin/bash")
    env = dict(PATH=os.environ["PATH"], HOME="/tmp", LC_ALL="en_US.UTF-8")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["case", "size", "shell", "median_ms", "min_ms", "max_ms"])
    for name, size, source, args, expected in cases():
        samples = {s: [] for s in shells}
        for i in range(-1, 8):
            order = list(shells)
            offset = i % len(order)
            for shell in order[offset:] + order[:offset]:
                start = time.perf_counter_ns()
                result = subprocess.run([shells[shell], "-c", source, "sh", *args],
                                        capture_output=True, env=env, timeout=15, check=True)
                elapsed = (time.perf_counter_ns() - start) / 1e6
                if result.stdout != expected or result.stderr:
                    sys.exit(f"{name} {size} {shell} failed: {result.stderr[:120]!r}")
                if i >= 0:
                    samples[shell].append(elapsed)
        for shell, times in samples.items():
            writer.writerow([name, size, shell, *(f"{f(times):.4f}" for f in
                                                 (statistics.median, min, max))])
        sys.stdout.flush()


if __name__ == "__main__":
    main(*sys.argv[1:])

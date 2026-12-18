"""Replay from the checkout root with PYTHONPATH=tools. Emit checked wall times."""
import argparse
import csv
import os
import statistics
import subprocess
import sys
import tempfile
import time

import bench_noninteractive as bench


def workloads(home):
    for suite, cases in (
        ("portable", bench.portable()),
        ("korn", bench.korn()),
        ("reuse", bench.reuse()),
        ("continuations", bench.continuations()),
        ("default", [*bench.CASES.items(), *bench.records(home)]),
        ("development", bench.DEVELOPMENT.items()),
        ("loops", bench.LOOPS.items()),
    ):
        for name, source in cases:
            yield suite, name, source


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("before")
    parser.add_argument("tonari")
    parser.add_argument("ksh93")
    parser.add_argument("--runs", type=int, default=9)
    parser.add_argument("--case", action="append", help="suite/name")
    args = parser.parse_args()
    paths = dict(before=args.before, tonari=args.tonari, ksh93=args.ksh93,
                 bash="/usr/bin/bash", dash="/usr/bin/dash", zsh="/usr/bin/zsh")
    stats = (statistics.median, min, max)
    out = csv.writer(sys.stdout, lineterminator="\n")
    out.writerow(["suite", "case", "runs", *(
        f"{shell}_{stat.__name__}_ms" for shell in paths for stat in stats)])
    with tempfile.TemporaryDirectory() as home:
        for suite, name, source in workloads(home):
            if args.case and f"{suite}/{name}" not in args.case:
                continue
            # Match Linux byte-order globbing on the sole path-list comparison.
            env = dict(PATH=os.environ["PATH"], HOME=home,
                       LC_ALL="C" if name == "manifest" else "en_US.UTF-8")
            shells = list(paths) if suite == "portable" else list(paths)[:4]
            if name == "call":  # ksh93 has no local builtin.
                shells.remove("ksh93")
            samples = {s: [] for s in paths}
            expected = None
            for n in range(-2, args.runs):
                offset = n % len(shells)
                for shell in shells[offset:] + shells[:offset]:
                    start = time.perf_counter_ns()
                    p = subprocess.run([paths[shell], "-c", source], env=env,
                                       capture_output=True, timeout=10)
                    elapsed = (time.perf_counter_ns() - start) / 1e6
                    if expected is None:
                        expected = p.stdout
                    if p.returncode or p.stderr or p.stdout != expected:
                        sys.exit(f"{suite}/{name} {shell} {p.returncode} {p.stderr[:160]!r} {p.stdout[:80]!r}")
                    if n >= 0:
                        samples[shell].append(elapsed)
            out.writerow([suite, name, args.runs, *(
                f"{stat(values):.4f}" if values else ""
                for values in samples.values() for stat in stats)])
            sys.stdout.flush()


if __name__ == "__main__":
    main()

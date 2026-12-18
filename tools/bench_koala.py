"""Time unmodified Koala oneliners on two files from a Tonari checkout."""
import argparse
import csv
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

from bench_io import sample_process


SCRIPTS = ("sort", "sort-sort", "wf", "top-n", "diff", "set-diff")
INPUTS = ("README.md", "docs/benchmarks.md")


def measure(shell, script, directory, env):
    start = time.perf_counter_ns()
    with sample_process([shell, script, "input"], cwd=directory, env=env,
                        stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                        stderr=subprocess.PIPE) as proc:
        out, err = proc.communicate(timeout=30)
        ms = (time.perf_counter_ns() - start) / 1e6
        if proc.returncode or err or not out:
            raise ValueError(f"{shell} {script.name} exit={proc.returncode} stderr={err[:256]!r}")
    return out, ms


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("scripts", type=Path, help="Koala oneliners/scripts directory")
    parser.add_argument("tonari", type=Path)
    parser.add_argument("zsh", type=Path)
    parser.add_argument("bash", type=Path, help="reference for stdout")
    parser.add_argument("--revision", default="HEAD", help="Git revision for the two inputs")
    parser.add_argument("--pairs", type=int, default=10)
    args = parser.parse_args()
    if args.pairs < 1:
        parser.error("--pairs must be positive")
    shells = [args.tonari.absolute(), args.zsh.absolute()]
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["script", "input", "first", "tonari_ms", "zsh_ms", "speedup"])
    for file in INPUTS:
        data = subprocess.check_output(["git", "show", f"{args.revision}:{file}"])
        for name in SCRIPTS:
            script = (args.scripts / f"{name}.sh").resolve()
            with tempfile.TemporaryDirectory() as tmp:
                (Path(tmp) / "input").write_bytes(data)
                env = dict(HOME=tmp, TMPDIR=tmp, PATH="/usr/bin:/bin", LC_ALL="C")
                expected, _ = measure(args.bash.absolute(), script, tmp, env)
                samples = [[[], []], [[], []]]
                for n in range(-2, args.pairs * 2):
                    first = n % 2
                    for index in (first, 1 - first):
                        out, ms = measure(shells[index], script, tmp, env)
                        if out != expected:
                            raise ValueError(f"{shells[index]} output mismatch for {name} on {file}")
                        if n >= 0:
                            samples[first][index].append(ms)
                for first, runs in enumerate(samples):
                    a, b = map(statistics.median, runs)
                    writer.writerow([name, file, ("tonari", "zsh")[first],
                                     f"{a:.4f}", f"{b:.4f}", f"{b/a:.5f}"])
                sys.stdout.flush()


if __name__ == "__main__":
    main()

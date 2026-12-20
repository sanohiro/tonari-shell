"""Compare Koala and UnixBench. Use PYTHONPATH=tools and an outer timeout."""
import argparse
import csv
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

from bench_koala import INPUTS, SCRIPTS
from bench_workloads import cases


def workloads(koala, unix, work):
    for name, args, extra in cases(unix, work, "unixbench"):
        yield name, "", args, dict(extra, LC_ALL="en_US.UTF-8")
    for file in INPUTS:
        data = subprocess.check_output(["git", "show", f"1e1dbcf:{file}"])
        (work / "input").write_bytes(data)
        for name in SCRIPTS:
            yield name, file, [koala / f"{name}.sh", "input"], dict(LC_ALL="C")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for arg in ("koala_scripts", "unixbench", "tonari", "ksh93"):
        parser.add_argument(arg, type=Path)
    args = parser.parse_args()
    shells = dict(tonari=args.tonari.absolute(), bash="/bin/bash", zsh="/bin/zsh",
                  ksh93=args.ksh93.absolute(), dash="/bin/dash")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["script", "input", "shell", "median_ms", *range(1, 16)])
    with tempfile.TemporaryDirectory() as tmp:
        jobs = workloads(args.koala_scripts.resolve(), args.unixbench.resolve(), Path(tmp))
        for name, file, argv, extra in jobs:
            env = dict(HOME=tmp, TMPDIR=tmp, PATH="/usr/bin:/bin", **extra)
            times = {s: [] for s in shells}
            order = list(shells)
            for i in range(-5, 15):
                j = i % len(order)
                outputs = {}
                for s in order[j:] + order[:j]:
                    shell = str(shells[s])
                    settings = env if file else dict(env, TARGET=shell)
                    start = time.perf_counter_ns()
                    p = subprocess.run([shell, *argv], cwd=tmp, env=settings,
                                       stdin=subprocess.DEVNULL, capture_output=True, start_new_session=True)
                    elapsed = (time.perf_counter_ns() - start) / 1e6
                    if p.returncode or p.stderr or bool(file) != bool(p.stdout):
                        raise ValueError((s, name, p.returncode, p.stderr[:200]))
                    outputs[s] = p.stdout
                    if i >= 0:
                        times[s].append(elapsed)
                if any(out != outputs["bash"] for out in outputs.values()):
                    raise ValueError(f"Output mismatch on {name} using {file}")
            for s, values in times.items():
                writer.writerow([name, file, s, f"{statistics.median(values):.4f}",
                                 *(f"{t:.4f}" for t in values)])
            sys.stdout.flush()


if __name__ == "__main__":
    main()

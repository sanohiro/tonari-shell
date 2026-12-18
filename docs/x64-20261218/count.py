"""Collect Linux syscall counts, including descendants. Run with PYTHONPATH=tools."""
import argparse
import csv
import os
from pathlib import Path
import subprocess
import sys
import tempfile

import bench
from run import workloads


def cases(home):
    yield from workloads(home)
    for name, (_, source) in bench.COMMANDS.items():
        yield "core", name, source


def checked(cmd, env):
    p = subprocess.run(cmd, env=env, capture_output=True, timeout=90, check=True)
    if p.stderr:
        sys.exit(f"{cmd[0]}: {p.stderr[:150]!r}")
    return p.stdout


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("tonari")
    cli.add_argument("--strace", default="strace")
    cli.add_argument("--libdir", help="private library directory for strace only")
    args = cli.parse_args()
    rows = []
    with tempfile.TemporaryDirectory() as home:
        log = Path(home) / "counts"
        for suite, key, source in cases(home):
            env = dict(PATH=os.environ["PATH"], HOME=home,
                       LC_ALL="C" if key == "manifest" else "en_US.UTF-8")
            expected = checked(["/usr/bin/bash", "-c", source], env)
            cmd = [args.strace, "-f", "-qq", "-c", "--summary-columns=name,calls", "-o", log]
            if args.libdir:
                env["LD_LIBRARY_PATH"] = args.libdir
                cmd += ["-E", "LD_LIBRARY_PATH"]
            if checked([*cmd, args.tonari, "-c", source], env) != expected:
                sys.exit(f"mismatch on {suite}/{key}")
            counts = {s: int(n) for s, n in (line.split() for line in log.read_text().splitlines())
                      if n.isdecimal()}
            if "total" not in counts:
                sys.exit("missing syscall summary")
            rows.append((suite, key, counts))
    names = sorted(set().union(*(c for _, _, c in rows)))
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["suite", "case", *names])
    for suite, key, counts in rows:
        writer.writerow([suite, key, *(counts.get(n, 0) for n in names)])


if __name__ == "__main__":
    main()

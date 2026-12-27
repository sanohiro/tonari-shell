"""Repeated one-record input, with two distinct traversals in the same shell."""

import os
from pathlib import Path
from resource import RUSAGE_CHILDREN, getrusage
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter


def script(kind, count):
    command = {
        "read -u": "while IFS= read -ru7 v; do last=$v; done",
        "mapfile": f"for ((i=0; i<{count}; ++i)); do mapfile -tn1 -u7 v; last=$v; done",
        "stdin": "while IFS= read -r v; do last=$v; done <input",
    }[kind]
    return f"""for pass in 1 2; do
    last=
    exec 7<input || exit 1
    start=$EPOCHREALTIME
    {command}
    end=$EPOCHREALTIME
    printf '%s %s %s\\n' "$start" "$end" "$last"
    exec 7<&-
done"""


def child_time():
    usage = getrusage(RUSAGE_CHILDREN)
    return usage.ru_utime + usage.ru_stime


def compare(shells, directory, kind, count, width):
    code = script(kind, count)
    data = [f"{i:0{width-1}d}" for i in range(count)]
    Path(directory, "input").write_text("".join(v + "\n" for v in data))
    times = {s: [] for s in shells}
    for i in range(8):
        k = i % len(shells)
        for sh in shells[k:] + shells[:k]:
            cpu = child_time()
            start = perf_counter()
            p = subprocess.run([sh, "-c", code], cwd=directory, env=dict(PATH=os.defpath, LC_ALL="C"),
                               capture_output=True, timeout=15, check=True)
            elapsed = (perf_counter() - start) * 1000
            cpu = (child_time() - cpu) * 1000
            rows = [row.split() for row in p.stdout.decode().splitlines()]
            assert len(rows) == 2 and not p.stderr and all(r[2:] == [data[-1]] for r in rows), p
            if i:
                times[sh].append([*(1000 * (float(r[1]) - float(r[0])) for r in rows), elapsed, cpu])
    print(f"{kind}, {count} x {width} B")
    for sh, runs in times.items():
        first, second, total, cpu = zip(*runs)
        print(f"  {sh} {median(first):.2f} [{min(first):.2f},{max(first):.2f}]"
              f" / {median(second):.2f} / {median(total):.2f} ms incl startup"
              f" / {median(cpu):.2f} ms CPU", flush=True)


if __name__ == "__main__":
    if not sys.argv[1:]:
        sys.exit("usage: python3 tools/bench_record_reads.py OLD NEW BASH")
    shells = [str(Path(s).absolute()) if os.sep in s else s for s in sys.argv[1:]]
    with TemporaryDirectory() as d:
        for case in ("read -u", "mapfile", "stdin"):
            for n, size in ((1024, 8), (2048, 8), (4096, 8), (512, 256), (64, 8192)):
                compare(shells, d, case, n, size)

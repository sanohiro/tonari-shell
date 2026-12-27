"""Measure full current-shell captures with verified output and state."""

import os
from statistics import median
import subprocess
import sys
from time import perf_counter


def compare(shells, width, count, tmpdir):
    code = f"""for ((i=0; i<{count}; ++i)); do
    x=${{ n=$i; printf 'A%{width}sB' x; }}
done
printf '%s.%s.%s.%s.%s\\n' "$?" "$n" "${{#x}}" "${{x:0:1}}" "${{x: -2}}"
"""
    expected = f"0.{count-1}.{width+2}.A.xB\n".encode()
    times = {s: [] for s in shells}
    env = dict(PATH=os.defpath, LC_ALL="C")
    if tmpdir:
        env["TMPDIR"] = tmpdir
    for i in range(8):
        k = i % len(shells)
        for path in shells[k:] + shells[:k]:
            start = perf_counter()
            p = subprocess.run([path, "-c", code], env=env, capture_output=True,
                               timeout=15, check=True)
            elapsed = (perf_counter() - start) * 1e3
            assert (p.stdout, p.stderr) == (expected, b""), p
            if i:
                times[path].append(elapsed)
    print(f"width={width} count={count} TMPDIR={tmpdir or 'default'}")
    for shell, runs in times.items():
        print(f"  {shell} {median(runs):.2f} [{min(runs):.2f}, {max(runs):.2f}] ms", flush=True)


if __name__ == "__main__":
    if not sys.argv[1:]:
        sys.exit("usage: python3 tools/bench_compound_output.py OLD NEW BASH53")
    for n in (150, 300, 600):
        compare(sys.argv[1:], 1, n, None)
    for size in (65536, 131072, 262144):
        compare(sys.argv[1:], size, 12, None)
    compare(sys.argv[1:], 1, 600, os.getcwd())

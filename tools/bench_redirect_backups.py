"""Compare native shells on reserved and ordinary descriptor ranges."""

import os
from statistics import median
import subprocess
import sys
from time import perf_counter


def script(n, repeats, reserved):
    live = range(300, 300 + n)
    opened = " ".join(f"{fd}>&1" for fd in live)
    changed = " ".join(f"{fd}>&2" for fd in live)
    if reserved:
        changed += " " + " ".join(f"{fd}>&-" for fd in range(reserved, reserved + n))
    return f"""exec {opened} || exit 1
for ((i=0; i<{repeats}; i++)); do : {changed} || exit 2; done
echo first >&300; echo last >&{299+n}"""


def compare(shells, label, source):
    results = {shell: [] for shell in shells}
    for i in range(8):
        start = i % len(shells)
        for shell in shells[start:] + shells[:start]:
            before = perf_counter()
            proc = subprocess.run([shell, "-c", source], env=dict(PATH=os.defpath, LC_ALL="C"),
                                  capture_output=True, check=True, timeout=10)
            elapsed = (perf_counter() - before) * 1000
            assert (proc.stdout, proc.stderr) == (b"first\nlast\n", b""), proc
            if i:
                results[shell].append(elapsed)
    print(label)
    for shell, times in results.items():
        print(f"  {shell} {median(times):.2f} [{min(times):.2f}, {max(times):.2f}] ms", flush=True)


if __name__ == "__main__":
    if not sys.argv[1:]:
        sys.exit("usage: python3 tools/bench_redirect_backups.py OLD NEW BASH")
    for size in (32, 64, 128):
        for count, gap in ((8, 10), (8, 11), (8, 0), (2, 10)):
            compare(sys.argv[1:], f"{size} x {count}, reserved={gap}", script(size, count, gap))

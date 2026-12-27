"""Time simple current-shell substitutions through a real tested eval."""

from statistics import median
import os
import subprocess
import sys
from time import perf_counter


def bench(shells, body, n, tested):
    guard = " || exit 88" if tested else ""
    code = f"""eval 'for ((i=0;i<{n};i++)); do x=${{ {body}; }}; done; echo "$? $x"'{guard}"""
    samples = {s: [] for s in shells}
    for i in range(8):
        j = i % len(shells)
        for shell in shells[j:] + shells[:j]:
            before = perf_counter()
            result = subprocess.run([shell, "-c", code], capture_output=True, timeout=10,
                                    env=dict(PATH=os.defpath, LC_ALL="C"), check=True)
            elapsed = (perf_counter() - before) * 1000
            assert (result.stdout, result.stderr) == (b"0 ok\n", b""), result
            if i:
                samples[shell].append(elapsed)
    print(body, n, "tested" if tested else "plain")
    for shell, times in samples.items():
        print(f"  {shell} {median(times):.2f} [{min(times):.2f}, {max(times):.2f}] ms")


if __name__ == "__main__":
    if not sys.argv[1:]:
        sys.exit("usage: python3 tools/bench_tested_capture.py OLD NEW BASH53")
    for statement in ("printf %s ok", "echo ok"):
        for count in (150, 300, 600):
            bench(sys.argv[1:], statement, count, True)
        bench(sys.argv[1:], statement, 600, False)
    bench(sys.argv[1:], ":; printf %s ok", 600, True)

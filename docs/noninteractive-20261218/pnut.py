"""Run from a prepared Pnut checkout. Pass count, case names, absolute shell paths."""

from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time


def workloads():
    a, b = 0, 1
    fib = []
    for i in range(20):
        fib.append(f"fib({i}) = {a}\n")
        a, b = b, a + b
    line = Path("benchmarks/long-lines/long-line-1000.txt")
    compiler = Path("build/pnut-sh.sh")
    loop = "i=0; while ((i<20000)); do %s; done; echo \"$i\""
    rows = loop % ": $((row$((i+=1)) = i))" + '; echo "$row1 $row20000"'
    return {
        "startup": (["-c", ":"], b""),
        "colon": (["-c", loop % ": $((i+=1))"], b"20000\n"),
        "post": (["-c", loop % "v=$((i++))"], b"20000\n"),
        "nested": (["-c", loop % "v=$(( (i+=1)-1 ))"], b"20000\n"),
        "rows": (["-c", rows], b"20000\n1 20000\n"),
        "cc": ([compiler, "examples/fib.c"], Path("build/fib.sh").read_bytes()),
        "fib": (["build/fib.sh"], "".join(fib).encode()),
        "cat": (["build/cat.sh", line], line.read_bytes()),
        "boot": ([compiler, "-Dtarget_sh", "-DNICE_UX", "pnut.c"], compiler.read_bytes()),
        **{str(n): ([f"build/m{n}.sh"], b"") for n in (10000, 80000, 320000)},
    }


def measure(count, names, shells):
    cases = workloads()
    with tempfile.TemporaryDirectory() as home:
        env = dict(HOME=home, PATH="/usr/bin:/bin", LC_ALL="C")
        for key in names:
            args, expected = cases[key]
            results = {s: [] for s in shells}
            warmups = int(key != "boot")
            for i in range(count + warmups):
                offset = i % len(shells)
                for shell in shells[offset:] + shells[:offset]:
                    start = time.perf_counter()
                    result = subprocess.run(
                        [shell, *args], env=env, capture_output=True, timeout=120
                    )
                    elapsed = (time.perf_counter() - start) * 1000
                    if result.returncode or result.stderr or result.stdout != expected:
                        raise RuntimeError(
                            (key, shell, result.returncode, result.stderr[:256],
                             len(result.stdout), len(expected))
                        )
                    if i >= warmups:
                        results[shell].append(elapsed)
            for shell, times in results.items():
                stats = (statistics.median(times), min(times), max(times))
                print(key, shell, *(round(v, 2) for v in stats), flush=True)


if __name__ == "__main__":
    measure(int(sys.argv[1]), sys.argv[2].split(","), sys.argv[3:])

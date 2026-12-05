"""Measure stored command substitutions while loading, calling and removing one function."""
import argparse
import csv
from pathlib import Path
import re
import select
import subprocess
import sys
import tempfile
import time


SHAPES = ("distinct", "distinct-long", "repeated", "wrapper", "mixed-first", "mixed-last")
STEPS = ("ready", "loaded", "first", "repeat", "cleared")
DRIVER = r"""printf 'ready\n'
IFS= read -r _; source "$1" || exit 1; printf 'loaded\n'
IFS= read -r _; f && [[ $v == "$2" ]] || exit 2; printf 'first\n'
IFS= read -r _; f && [[ $v == "$2" ]] || exit 3; printf 'repeat\n'
IFS= read -r _; unset -f f; unset v; printf 'cleared\n'
IFS= read -r _
"""


def fixture(shape, count):
    extra = " extra" * 12 if shape == "distinct-long" else ""
    distinct = shape.startswith("distinct")
    values = [f"{i if distinct else 7} tail{extra}" for i in range(count)]
    if shape.startswith("mixed-"):
        # Change just the marker's position while retaining the same counts.
        marker = 0 if shape == "mixed-first" else 7
        values = [f"seed{i} tail" for i in range(8)] + [
            f"u{i:04d} tail" if i % 8 == marker else "same tail" for i in range(count)]
    if shape == "wrapper":
        calls = " ".join(f'"$(echo {value})"' for value in values)
        return f"f() {{ : {calls}; }}\n", ""
    calls = "\n".join(f"v=$(echo {value})" for value in values)
    return f"f() {{\n{calls}\n}}\n", values[-1]


def live_heap(pid):
    report = subprocess.check_output(["/usr/bin/heap", "--noContent", str(pid)], timeout=15)
    count = re.search(rb"All zones:\s*[\d,]+ nodes \(([\d,]+) bytes\)", report)
    return int(count[1].replace(b",", b""))


def sample(shell, source, expected, inspect_heap):
    env = dict(HOME=str(source.parent), PATH="/usr/bin:/bin", LC_ALL="C", HISTFILE="/dev/null")
    with subprocess.Popen([shell, "--noprofile", "--norc", "-c", DRIVER, "sh", source, expected],
                          cwd=source.parent, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        try:
            for phase in STEPS:
                start = time.perf_counter_ns()
                if phase != "ready":
                    proc.stdin.write(b"x\n")
                    proc.stdin.flush()
                if not select.select([proc.stdout], [], [], 30)[0] or proc.stdout.readline().strip() != phase.encode():
                    raise RuntimeError(f"{shell} failed at {phase}, status {proc.poll()}")
                ms = (time.perf_counter_ns() - start) / 1e6
                heap = live_heap(proc.pid) if inspect_heap and phase != "ready" else ""
                yield phase, round(ms, 5), heap
            output, error = proc.communicate(b"x\n", timeout=10)
            if proc.returncode or output or error:
                raise RuntimeError((shell, proc.returncode, output, error))
        finally:
            if proc.poll() is None:
                proc.kill()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", nargs="+", type=Path)
    parser.add_argument("--shape", choices=SHAPES, action="append", help="restrict the generated definitions")
    parser.add_argument("--count", type=int, default=2048)
    parser.add_argument("--runs", type=int, default=15)
    parser.add_argument("--heap", action="store_true", help="measure Darwin live allocations")
    args = parser.parse_args()
    if min(args.count, args.runs) < 1 or args.heap and sys.platform != "darwin":
        parser.error("runs and count must be positive and --heap requires Darwin")
    shells = [p.resolve() for p in args.shell]
    out = csv.writer(sys.stdout)
    out.writerow(("shape", "run", "shell", "phase", "ms", "heap_B"))
    with tempfile.TemporaryDirectory() as tmp:
        source = Path(tmp) / "definitions"
        for shape in args.shape or SHAPES:
            script, expected = fixture(shape, args.count)
            source.write_text(script)
            if shape == "wrapper":
                # The timed ':' discards its operands. Verify every argument in a
                # separate process so checking the output adds no dispatch cost.
                check = r'''function : {
                    [[ $# == "$count" ]] || return 1
                    for arg do [[ $arg == '7 tail' ]] || return 2; done
                }
                count=$2; . "$1" && f
                '''
                for shell in shells:
                    subprocess.run([shell, "--noprofile", "--norc", "-c", check,
                                    "sh", source, str(args.count)], check=True, timeout=30,
                                   env=dict(HOME=tmp, PATH="/usr/bin:/bin", LC_ALL="C"))
            for run in range(args.runs):
                start = run % len(shells)
                for shell in shells[start:] + shells[:start]:
                    for point in sample(shell, source, expected, args.heap):
                        out.writerow((shape, run, shell, *point))
                    sys.stdout.flush()


if __name__ == "__main__":
    main()

"""Measure retained definitions and the time to call them in a running shell."""
import argparse
import csv
from pathlib import Path
import subprocess
import sys
import tempfile
import time

from bench_io import expect_line
from bench_substitution_storage import live_heap


SHAPES = ("plain", "indexed", "mixed", "multiline", "argv", "function", "branch")
DRIVER = ('echo start; read -r gate; . ./defs || exit 1; echo loaded; read -r gate; '
          'for ((j=0;j<512;j++)); do f15 "z $j"; done; echo "$x"')


def definitions(shape, width):
    functions = []
    for group in range(16):
        words = [f"v{group}_{i}" for i in range(width - 1)] + ['"$1"']
        if shape == "function":
            body = "; ".join(f"x={word}" for word in words)
        elif shape == "argv":
            body = ": " + " ".join(words) + "; x=$_"
        elif shape == "branch":
            arms = " ".join(f"{word}) x={word};;" for word in words[:-1])
            body = 'case $1 in ' + arms + ' *) x="$1";; esac'
        else:
            if shape == "indexed":
                words = [f"[{i}]={word}" for i, word in enumerate(words)]
            elif shape == "mixed":
                words[width // 2] = "[123]=" + words[width // 2]
            end = "\n)" if shape == "multiline" else ")"
            body = "a=(" + " ".join(words) + end + "; x=${a[-1]}"
        functions.append(f"f{group}() {{ {body}; }}\n")
    return "".join(functions)


def sample(shell, root, inspect_heap):
    env = dict(HOME=str(root), PATH="/usr/bin:/bin", LC_ALL="C")
    args = [shell, "--norc", "--noprofile", "-c", DRIVER]
    with subprocess.Popen(args, cwd=root, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        def advance(marker):
            start = time.monotonic_ns()
            proc.stdin.write(b"\n")
            proc.stdin.flush()
            expect_line(proc.stdout, marker, timeout=30)
            return round((time.monotonic_ns() - start) / 1e6, 5)

        try:
            expect_line(proc.stdout, b"start\n")
            load = advance(b"loaded\n")
            heap = live_heap(proc.pid) if inspect_heap else ""
            calls = advance(b"z 511\n")
            output, error = proc.communicate(timeout=10)
            if (output, error, proc.returncode) != (b"", b"", 0):
                raise RuntimeError((shell, proc.returncode, output, error))
            return load, calls, heap
        finally:
            if proc.poll() is None:
                proc.kill()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", nargs="+", type=Path)
    parser.add_argument("--runs", type=int, default=15)
    parser.add_argument("--shape", choices=SHAPES, action="append")
    parser.add_argument("--width", type=int, action="append", help="override the generated statement or word counts")
    parser.add_argument("--heap", action="store_true", help="measure Darwin live allocations")
    args = parser.parse_args()
    if min([args.runs, *(args.width or [])]) < 1 or args.heap and sys.platform != "darwin":
        parser.error("runs and widths must be positive and --heap requires Darwin")
    shells = [path.resolve() for path in args.shell]
    writer = csv.writer(sys.stdout)
    writer.writerow(("case", "n", "run", "shell", "load_ms", "calls_ms", "heap_B"))
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for shape in args.shape or SHAPES:
            widths = {"function": (48, 49, 97), "multiline": (1, 33, 65)}.get(shape, (32, 64, 128))
            for width in args.width or widths:
                (root / "defs").write_text(definitions(shape, width))
                for run in range(args.runs):
                    first = run % len(shells)
                    for shell in shells[first:] + shells[:first]:
                        writer.writerow((shape, width, run, shell, *sample(shell, root, args.heap)))
                    sys.stdout.flush()


if __name__ == "__main__":
    main()

"""Compare noninteractive shell launches with identical inputs and results."""
import argparse
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

CASES = {
    "startup": ":",
    "pwd": "pwd",
    "git": "git rev-parse --short HEAD",
    "search": 'rg -n "fn main" src/main.rs',
    "pipe": 'rg -n "fn main" src/main.rs | wc -l',
    "glob": 'set -- src/*.rs; echo "$#"',
    "capture": 'x=$(pwd); echo "$x"',
    "launch": 'for i in {1..20}; do /usr/bin/true || exit 1; done',
    "math": 's=0; for ((i=0;i<10000;i++)); do ((s+=i)); done; echo "$s"',
    "call": 'f() { local v=$1; out=$v; }; for i in {1..3000}; do f "$i"; done; echo "$out"',
    "format": 'for i in {1..3000}; do printf "%s:%04d\\n" item "$i"; done',
    "trim": 'x=src/editor/picker.rs; for i in {1..5000}; do y=${x##*/}; done; echo "$y"',
    "test": 'x=src/editor/picker.rs; for i in {1..5000}; do [[ $x == *.rs ]] || exit 1; done',
    "replace": r'x=src/editor/picker.rs; for i in {1..5000}; do y=${x//\//.}; done; echo "$y"',
}


def records(home):
    for name, command, body in [
        ("short", "read -r k v", "ab "),
        ("tail", "read -r k v", "ab " * 2048),
        ("escaped", "read k v", "a\\ b " * 1024),
        ("colon", "IFS=: read -r a b c d e f g k v", "ab:" * 2048),
    ]:
        path = Path(home) / name
        path.write_text("".join(f"{i}:key {body}end{i}\n" for i in range(200)))
        yield name, (f'for i in {{1..200}}; do {command} || exit 1; done < "$HOME/{name}"; '
                     'printf "<%s><%s>" "$k" "$v"')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=12)
    parser.add_argument("shells", nargs="+")
    args = parser.parse_args()
    shells = args.shells
    if args.runs < 1 or len(set(shells)) != len(shells):
        parser.error("provide a positive run count and distinct shell paths")
    print("case", *shells, "(median and range in ms)")
    with tempfile.TemporaryDirectory() as home:
        env = dict(PATH=os.environ["PATH"], HOME=home, LC_ALL="en_US.UTF-8")
        for name, source in [*CASES.items(), *records(home)]:
            samples = {shell: [] for shell in shells}
            expected = None
            for n in range(-2, args.runs):
                offset = n % len(shells)
                for shell in shells[offset:] + shells[:offset]:
                    start = time.perf_counter_ns()
                    run = subprocess.run([shell, "-c", source], env=env, capture_output=True, timeout=10)
                    ms = (time.perf_counter_ns() - start) / 1e6
                    if expected is None:
                        expected = run.stdout
                    if run.returncode or run.stderr or run.stdout != expected:
                        sys.exit(f"{name} {shell} {run.returncode} {run.stderr!r} {run.stdout[:80]!r}")
                    if n >= 0:
                        samples[shell].append(ms)
            print(name, *(f"{statistics.median(s):.3f}({min(s):.2f}-{max(s):.2f})"
                          for s in samples.values()), flush=True)


if __name__ == "__main__":
    main()

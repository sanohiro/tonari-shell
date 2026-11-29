"""Check evaluator nesting through public shell entries and time verified workloads."""
import argparse
import statistics
import sys
import subprocess
import tempfile
import time
from pathlib import Path


EVAL = """n=$1; back=0
step='if (( --n > 0 )); then eval "$step" || return; fi; ((++back))'
eval "$step"; printf '%s %s\\n' "$back" "$n" """
FUNCTION = """total=0; k=outer
f(){ local k=$1; if (( k>1 )); then f "$((k-1))" || return; fi; ((total+=k)); }
f "$1"; printf '%s %s\\n' "$total" "$k" """
SOURCE = """n=$1; back=0; . ./source.inc; printf '%s %s\\n' "$back" "$n" """
MIXED = """origin=$BASHPID; total=0; k=outer
f(){ local k=$1; if ((k>1)); then eval '. ./mixed.inc' || return; else
  [[ $BASHPID = "$origin" ]] || return 6
  ( [[ $BASHPID != "$origin" ]] && printf 'child\\n' ) || return 7
  /usr/bin/true || return 8
  ulimit -S -s "$(ulimit -S -s)" || return 9
fi; ((total+=k)); }
f "$1"; printf '%s %s %s %s\\n' "$?" "$total" "$k" "$1" """
REPEATED = """total=0; for ((i=0;i<$1;++i)); do . ./short.inc; done; echo "$total" """
LOCAL = """f(){ local k=$1; :; }; for ((i=0;i<$1;++i)); do f "$i"; done; echo "$i" """


def run(shell, directory, script, n, expected):
    start = time.perf_counter_ns()
    proc = subprocess.run(
        [shell, "--noprofile", "--norc", "-c", script, "shell", str(n)],
        cwd=directory, env={"HOME": str(directory), "PATH": "/usr/bin:/bin", "LC_ALL": "C"},
        capture_output=True, timeout=20,
    )
    elapsed = (time.perf_counter_ns() - start) / 1e6
    if (proc.returncode, proc.stdout, proc.stderr) != (0, expected.encode(), b""):
        raise ValueError(f"{shell} N={n}: {proc.returncode} {proc.stdout!r} {proc.stderr!r}; expected {expected!r}")
    return elapsed


def expectation(script, n):
    if script in (EVAL, SOURCE):
        return f"{n} 0\n"
    if script == FUNCTION:
        return f"{n*(n+1)//2} outer\n"
    if script == MIXED:
        return f"child\n0 {n*(n+1)//2} outer {n}\n"
    return f"{n}\n"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", type=Path)
    parser.add_argument("bash", type=Path)
    parser.add_argument("--before", type=Path)
    parser.add_argument("--runs", type=int, default=9)
    args = parser.parse_args()
    shells = [p.resolve() for p in (args.shell, args.bash)]
    if args.runs < 1:
        parser.error("--runs must be positive")
    with tempfile.TemporaryDirectory() as scratch:
        directory = Path(scratch)
        (directory / "source.inc").write_text(
            'if (( --n > 0 )); then . ./source.inc || return; fi; ((++back))\n')
        (directory / "mixed.inc").write_text('f "$((k-1))" || return\n')
        (directory / "short.inc").write_text('((++total))\n')
        changing = """printf 'echo first\\n' > ./change.inc
. ./change.inc; . ./change.inc
printf 'echo other\\n' > ./change.inc
. ./change.inc; . ./change.inc
shopt -s expand_aliases
alias announce='echo alpha'
printf 'announce\\n' > ./change.inc
. ./change.inc; . ./change.inc
alias announce='echo omega'
. ./change.inc
"""
        (directory / "fd.inc").write_text("echo one\necho two\n")
        fd_source = """exec 7<fd.inc; IFS= read -ru7 first; . /dev/fd/7
rc=$?; IFS= read -ru7 next; printf '%s %s %s\\n' "$rc" "$?" "$next" """
        # Darwin duplicates the open description. Linux opens the procfs target.
        fd_expected = "two\n0 1 \n" if sys.platform == "darwin" else "one\ntwo\n0 0 echo two\n"
        for shell in shells:
            run(shell, directory, fd_source, 0, fd_expected)
            run(shell, directory, changing, 0, "first\nfirst\nother\nother\nalpha\nalpha\nomega\n")
            for script in (EVAL, FUNCTION, SOURCE, MIXED):
                run(shell, directory, script, 32, expectation(script, 32))
        for script, n in [(EVAL, 3000), (FUNCTION, 5000), (SOURCE, 512), (MIXED, 256)]:
            run(shells[0], directory, script, n, expectation(script, n))
        print("Verified nested eval, function, source and mixed calls, including work after return.")
        if not args.before:
            return
        shells.insert(0, args.before.resolve())
        print("Process start to verified result, median ms (previous / candidate / Bash)")
        jobs = [
            ("startup", ":", [0]), ("eval", EVAL, [32, 64, 128]),
            ("function", FUNCTION, [32, 64, 128]), ("source", SOURCE, [32, 64, 128]),
            ("mixed", MIXED, [16, 32, 64]), ("shallow source", REPEATED, [1000]),
            ("shallow local", LOCAL, [2000]),
        ]
        repeated = {}
        for name, script in (("eval", EVAL), ("function", FUNCTION), ("source", SOURCE)):
            loop = 'for ((trial=0;trial<32;++trial)); do\n' + script + '\ndone'
            repeated[loop] = script
            jobs.append((name + " x32", loop, [64]))
        for name, script, sizes in jobs:
            for n in sizes:
                samples = [[] for _ in shells]
                expected = "" if script == ":" else expectation(repeated.get(script, script), n)
                if script in repeated:
                    expected *= 32
                for r in range(1 + args.runs):
                    for offset in range(len(shells)):
                        index = (r + offset) % len(shells)
                        value = run(shells[index], directory, script, n, expected)
                        if r:
                            samples[index].append(value)
                print(name, n, *(f"{statistics.median(s):.3f}" for s in samples), sep="\t", flush=True)


if __name__ == "__main__":
    main()

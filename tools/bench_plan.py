"""Interleave performance-plan trials and verify the observable result."""
import argparse
import os
from pathlib import Path
import statistics
import tempfile
import time

from bench_history import PROMPT, read_until, terminal
from bench_scripts import sample


def scripts(home):
    (home / "defs").write_text("f() {\n  local x=" + "x" * 512 + "\n  echo ok\n}\n")
    yield "source", "for ((i=0;i<2000;i++)); do . ./defs; done; f", b"ok\n"
    yield "fields", ("set -- " + "a 1 " * 256 +
                     '; for ((i=0;i<500;i++)); do printf -v s "%s:%04d," "$@"; done; echo "${#s}"'), b"1792\n"
    yield "single", ('for ((i=0;i<30000;i++)); do printf -v s "%s:%04d" a 1; done; echo "$s"'), b"a:0001\n"
    yield "fallback", ("printf -v a '%1000000s' x; b=b; for ((i=0;i<1500;i++)); do "
                       'if [[ $i == 4 ]]; then unset b; fi; : "$a" "$b"; done; echo ok'), b"ok\n"
    yield "parameters", ('a=one; b=two; for ((i=0;i<50000;i++)); do '
                         'printf -v s "%s:%s" "$a" "$b"; done; echo "$s"'), b"one:two\n"


def page(binary, home):
    with terminal(binary, home, home, home / "rc", prompt=PROMPT) as fd:
        os.write(fd, b": item-")
        read_until(fd, b": item-")
        start = time.perf_counter_ns()
        os.write(fd, b"\x1b?")
        output = read_until(fd, b"--More--")
        elapsed = (time.perf_counter_ns() - start) / 1e6
        if b"item-00000*" not in output:
            raise ValueError(output[:250])
        os.write(fd, b"qZ")
        read_until(fd, b"item-Z")
        return elapsed


def compare(name, shells, runs, measure):
    points = {s: [] for s in shells}
    for _ in range(runs):
        for shell in shells:
            points[shell].append(measure(shell))
        shells = shells[1:] + shells[:1]
    for shell, values in points.items():
        print(name, shell.name, "median/min/max ms",
              *(round(f(values), 3) for f in (statistics.median, min, max)), flush=True)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("shell", nargs="+", type=Path)
    p.add_argument("--runs", type=int, default=11)
    p.add_argument("--page", action="store_true", help="Tonari only")
    args = p.parse_args()
    shells = [s.resolve() for s in args.shell]
    with tempfile.TemporaryDirectory() as temp:
        home = Path(temp)
        if args.page:
            (home / "rc").write_text("PS1='tonari$ '\nbind 'set completion-query-items 0'\n"
                                     "bind 'set page-completions on'\n")
            for i in range(10000):
                (home / f"item-{i:05}").touch(mode=0o755)
            compare("page", shells, args.runs, lambda s: page(s, home))
            return
        env = dict(HOME=temp, PATH="/usr/bin:/bin", LC_ALL="C")
        for name, script, expected in scripts(home):
            path = home / name
            path.write_text(script + "\n")
            compare(name, shells, args.runs, lambda s: sample(s, path, expected, env, True, sourced=True))


if __name__ == "__main__":
    main()

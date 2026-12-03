"""Measure display at an interactive prompt and verify bytes produced by looped output builtins."""
import argparse
import math
import os
from pathlib import Path
import random
import shlex
import statistics
import tempfile
import time

from bench import first_prompt
from bench_history import read_until
from bench_scripts import sample


def terminal(shell, env):
    def display(fd):
        start = time.perf_counter_ns()
        os.write(fd, b"printf '[%s] %s\\n' info ready\r")
        read_until(fd, b"[info] ready\r\n")
        return (time.perf_counter_ns() - start) / 1e6
    return first_prompt([str(shell), "--noprofile", "--norc", "-i"], env,
                        b"output$ ", after_prompt=display)[2]


def workloads():
    printf_b = r'printf "%b%s\n" "$v" "$i"'
    yield "short-echo", 'echo "$v" "$i"', "ready", "ready ", 2000
    yield "short-printf", r'printf "%s\n" "$i"', "", "", 2000
    yield "status-line", r'printf "[%s] %s\n" "$v" "$i"', "info", "[info] ", 2000
    yield "short-echo-e", 'echo -e "$v" "$i"', "ready", "ready ", 2000
    yield "short-printf-b", printf_b, "id=", "id=", 2000
    yield "color-status", printf_b, r"\033[32mOK\033[0m ", "\x1b[32mOK\x1b[0m ", 2000
    yield "list-of-strings", r'printf "%s\n" "$v" "$v" "$v" "$i"', "name", "name\n" * 3, 2000
    for size in (1024, 2048, 4096):
        for density, operand in (("plain", "x" * size), ("sparse", "x" * (size - 2) + r"\t")):
            result = operand.replace(r"\t", "\t")
            yield f"printf-b-{density}-{size}", printf_b, operand, result, 600
            yield f"echo-e-{density}-{size}", 'echo -e "$v" "$i"', operand, result + " ", 600
    for name, unit in (("consecutive", r"\t"), ("alternating", r"x\t"),
                       ("gap-4", r"xxxx\t"), ("gap-8", r"xxxxxxxx\t")):
        operand = unit * (1024 // len(unit))
        yield f"printf-b-{name}", printf_b, operand, operand.replace(r"\t", "\t"), 600


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("shells", type=Path, nargs="+")
    cli.add_argument("--runs", type=int, default=21)
    cli.add_argument("--only", action="append", help="workload name prefix")
    args = cli.parse_args()
    rng = random.Random(425)
    shells = [p.resolve() for p in args.shells]
    if args.runs < 1 or len(set(shells)) != len(shells):
        cli.error("use distinct executables and at least one measured run")
    with tempfile.TemporaryDirectory() as tmp:
        env = dict(PATH=os.defpath, HOME=tmp, PWD=tmp, LC_ALL="C", TERM="xterm",
                   INPUTRC="/dev/null", HISTFILE="/dev/null", PS1="output$ ")

        def measure(name, run):
            samples = {shell: [] for shell in shells}
            for i in range(args.runs + 2):
                order = shells[:]
                rng.shuffle(order)
                for shell in order:
                    elapsed = run(shell)
                    if i >= 2:
                        samples[shell].append(elapsed)
            row = [name]
            for values in samples.values():
                p95 = sorted(values)[math.ceil(.95 * len(values)) - 1]
                row.append(f"{statistics.median(values):.3f}/{p95:.3f}")
            print(" | ".join(row), flush=True)

        def selected(name):
            return not args.only or any(name.startswith(x) for x in args.only)

        print("case (median/p95 ms) | " + " | ".join(str(p) for p in shells), flush=True)
        if selected("pty-status-line"):
            measure("pty-status-line", lambda s: terminal(s, env))
        for name, cmd, operand, prefix, count in workloads():
            if not selected(name):
                continue
            script = Path(tmp) / "display.sh"
            script.write_text(f"for ((i=0; i<{count}; ++i)); do {cmd}; done\n")
            expected = "".join(f"{prefix}{i}\n" for i in range(count)).encode()
            setup = f"v={shlex.quote(operand)}; "
            measure(name, lambda s: sample(s, script, expected, env, True, setup))


if __name__ == "__main__":
    main()

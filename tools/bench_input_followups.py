"""Compare verified stdin workloads, optionally counting simulated instructions."""
import argparse
import re
import statistics
import subprocess
import time

from bench_io import expect_line, sample_process


def fragments(args):
    """Keep stdin a pipe and compare the same payload before and after startup."""
    for n in (64, 128, 256):
        for name, unit in (
            ("array", "aNN=(\n'x y' z\n)\n"),
            ("subshell", "(\n: NN\n)\n"),
            ("function", "fNN() {\n: NN\n}\n"),
            ("substitution", "x=$(\n: NN)\n"),
            ("quoted-substitution", 'x="$(\n: NN)"\n'),
            ("argument-substitution", 'printf "%s" "$(\n: NN)"\n'),
            ("local-substitution", "local v=$(\n: NN)\n"),
            ("inline-substitution", "x=$(echo NN\n)\n"),
            ("inline-quoted", 'printf "%s" "$(echo NN\n:)"\n'),
            ("literal-opener", "x='$(foo)'$(\n: NN)\n"),
            ("closed-substitution", "x=$(echo NN)\n"),
            ("single-line", "aNN=('x y' z)\n"),
            ("nested", "if false; then\n:\nfi\n"),
        ):
            body = "".join(unit.replace("NN", f"{i:04d}") for i in range(n))
            if name == "nested":
                body = "(\n" + body + ")\n"
            source = f"if false; then\n{body}fi\necho END\n".encode()
            for started in (False, True):
                samples = {shell: [] for shell in args.shell}
                for i in range(args.runs + 1):
                    offset = i % len(args.shell)
                    for shell in args.shell[offset:] + args.shell[:offset]:
                        start = time.monotonic_ns()
                        with sample_process([shell, "--noprofile", "--norc"], stdin=subprocess.PIPE,
                                            stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                            env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"}) as proc:
                            if started:
                                proc.stdin.write(b"echo READY\n")
                                proc.stdin.flush()
                                expect_line(proc.stdout, b"READY\n")
                                start = time.monotonic_ns()
                            out, err = proc.communicate(source, timeout=15)
                            elapsed = (time.monotonic_ns() - start) / 1e6
                            if (proc.returncode, out, err) != (0, b"END\n", b""):
                                raise ValueError((shell, name, proc.returncode, out, err))
                        if i:
                            samples[shell].append(elapsed)
                print(name, n, "started" if started else "whole",
                      *(f"{statistics.median(v):.3f} [{min(v):.3f}, {max(v):.3f}]"
                        for v in samples.values()), flush=True)


def workloads(n):
    yield "elif", ("x=z; if false; then :\n" + "".join(
        f"elif [ $x = {i} ]\nthen\n echo {i}\n" for i in range(n)
    ) + "else echo end; fi\n"), "end\n"
    yield "case", ("case z in\n" + "".join(
        f"{i}) case a in\na) echo bad;;\nesac;;\n" for i in range(n)
    ) + "z) echo end;;\nesac\n"), "end\n"
    yield "param", "x=${u:-\n" + "$((1+2))\n" * n + "}\necho ${#x}\n", f"{2*n+1}\n"
    yield "history", ("set -o history -H\necho x\nif true; then\nfor i in 1; do\necho 'a\n"
                      + "!!\n" * n + "b'\ndone\nfi\n"), "x\na\n" + "!!\n" * n + "b\n"


def controls(n):
    for name, unit in {
        "small": ":\n", "large": "x=1\n" * 400,
        "if": "if :; then\n :\nfi\n" * 130,
        "for": "for i in 1; do\n :\ndone\n" * 130,
        "case": "case x in\n x) :;;\nesac\n" * 130,
        "doc": ": <<E\nfi\nE\n" * 130,
        "quote": "echo 'if fi'\n", "history": "echo 'a\n!!\nb'\n",
    }.items():
        prefix = "set -o history -H\necho hi\n" if name == "history" else ""
        yield name, (prefix + "if false; then\n" + unit + ("elif false\nthen\n" + unit) * (n-1)
                     + "else echo end; fi\n"), ("hi\n" if prefix else "") + "end\n"


def compare(args):
    cmd = ["valgrind", "--tool=cachegrind", "--cachegrind-out-file=/dev/null"] if args.count else []
    for n in (range(1, 7) if args.count else (200, 400, 800)):
        for name, script, expected in (controls if args.count else workloads)(n):
            samples = {shell: [] for shell in args.shell}
            for i in range(1 if args.count else 3):
                for shell in args.shell[i:] + args.shell[:i]:
                    data = script.encode()
                    start = time.monotonic()
                    run = subprocess.run([*cmd, shell], input=data, capture_output=True, timeout=45)
                    elapsed = (time.monotonic() - start) * 1000
                    if run.returncode or run.stdout != expected.encode() or (not cmd and run.stderr):
                        continue
                    if cmd:
                        match = re.search(rb"I refs:\s*([0-9,]+)", run.stderr)
                        elapsed = int(match[1].replace(b",", b""))
                    samples[shell].append(elapsed)
            print(name, n, *(round(statistics.median(values), 2)
                             if len(values) == (1 if cmd else 3) else "FAILED"
                             for values in samples.values()), flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--count", action="store_true", help="compare Cachegrind I refs for short controls")
    mode.add_argument("--fragments", action="store_true", help="time compound bodies read from a pipe")
    parser.add_argument("--runs", type=int, default=9, help="measured rounds for --fragments")
    parser.add_argument("shell", nargs="+", help="shell executables in output column order")
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("--runs must be positive")
    if args.fragments:
        fragments(args)
    else:
        compare(args)

"""Compare verified stdin workloads, optionally counting simulated instructions."""
import argparse
import re
import statistics
import subprocess
import time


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
    parser.add_argument("--count", action="store_true", help="compare Cachegrind I refs for short controls")
    parser.add_argument("shell", nargs="+", help="shell executables in output column order")
    compare(parser.parse_args())

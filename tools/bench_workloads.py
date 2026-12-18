"""Rotate shells over local shbench, Oils and UnixBench checkouts or focused controls."""
import argparse
import os
from pathlib import Path
import shutil
import signal
import statistics
import subprocess
import tempfile
import time


def cases(root, work, suite):
    if suite == "oils":
        for line in (root / "benchmarks/osh-parser-files.txt").read_text().splitlines():
            if line and not line.startswith("#"):
                yield Path(line).name, ["-n", root / line], {}
    elif suite == "shbench":
        # Use identical inputs without the upstream controller's per-shell scaling.
        for name in ("braces", "charsplit", "extglob", "fibonacci", "gsub", "numfor",
                     "numloop", "parens", "plus-equals", "printf", "sieve", "utf8split"):
            yield name, [root / "bench" / (name + ".ksh")], {}
    elif suite == "unixbench":
        files = root / "UnixBench"
        shutil.copy(files / "testdir/sort.src", work)
        source = (files / "pgms/multi.sh").read_text()
        command = '/bin/sh "$UB_BINDIR/tst.sh"'
        if source.count(command) != 1:
            raise ValueError("unexpected multi.sh worker command")
        driver = work / "multi.sh"
        driver.write_text(source.replace(command, '"$TARGET" "$UB_BINDIR/tst.sh"'))
        for n in (1, 2, 4, 8):
            yield f"multi{n}", [driver, str(n)], {"UB_BINDIR": str(files / "pgms")}
    else:
        yield "recursive-sum", ["-c", r"""sumdown() {
    typeset -i n=$1
    if (( n < 1 )); then printf '%s\n' 0
    else
        typeset -i v
        v=$(sumdown $((n-1)))
        printf '%s\n' "$((v+n))"
    fi
}
for ((i=0;i<10;i++)); do x=$(sumdown 20); [[ $x == 210 ]] || exit 1; done"""], {}
        yield "printf-helper", ["-c", r"""label(){ printf '%s\n' stable; }
i=0; while ((++i<5000)); do a=${ label input; }; done; [[ $a == stable ]]"""], {}
        for name, char in (("japanese", "雪"), ("emoji", "😀"), ("ascii", "a")):
            for n in (128, 512):
                code = f"x={char*n}; p={'?'*(n//8-1)}z; " + (
                    'for i in 1 2 3 4; do a=${x//$p/X}; [[ $a == "$x" ]] || exit 2; done')
                yield f"{name}{n}", ["-c", code], {}


def sample(shell, argv, work, env, timeout):
    start = time.perf_counter_ns()
    with subprocess.Popen([shell, *argv], cwd=work, env=env, start_new_session=True,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        try:
            out, err = proc.communicate(timeout=timeout)
        except subprocess.TimeoutExpired:
            os.killpg(proc.pid, signal.SIGKILL)
            proc.communicate()
            raise
    elapsed = (time.perf_counter_ns() - start) / 1e6
    if proc.returncode or out or err:
        raise ValueError(f"status {proc.returncode}, stdout {out[:80]!r}, stderr {err[:120]!r}")
    return elapsed


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("suite", choices=["shbench", "oils", "unixbench", "controls"])
    p.add_argument("shells", nargs="+", type=Path)
    p.add_argument("--source", type=Path, help="local upstream checkout")
    p.add_argument("--case", action="append")
    p.add_argument("--runs", type=int, default=5)
    p.add_argument("--timeout", type=float, default=30)
    p.add_argument("--penalty", type=int, default=0, help="shbench penalty variable")
    args = p.parse_args()
    if args.suite != "controls" and not args.source:
        p.error("--source is required for upstream cases")
    if args.runs < 1 or args.timeout <= 0 or args.penalty < 0:
        p.error("invalid measurement settings")
    shells = [s.absolute() for s in args.shells]
    failed = False
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        jobs = {name: (argv, extra) for name, argv, extra in
                cases(args.source and args.source.resolve(), work, args.suite)}
        print("case\tshell\tmedian_ms\tsamples_ms")
        for name in args.case or jobs:
            if name not in jobs:
                p.error(f"unknown case {name}")
            argv, extra = jobs[name]
            env = dict(extra, HOME=tmp, PATH="/usr/bin:/bin", LC_ALL="en_US.UTF-8")
            if args.penalty:
                env["penalty"] = str(args.penalty)
            results = {s: [] for s in shells}
            for i in range(args.runs + 1):
                offset = i % len(shells)
                for shell in shells[offset:] + shells[:offset]:
                    if shell not in results:
                        continue
                    try:
                        ms = sample(shell, argv, work, dict(env, TARGET=str(shell)), args.timeout)
                    except (subprocess.TimeoutExpired, ValueError, OSError) as error:
                        print(f"{name}\t{shell}\tERROR\t{str(error)[:220]}", flush=True)
                        del results[shell]
                        failed = True
                    else:
                        if i:
                            results[shell].append(ms)
            for shell, times in results.items():
                print(f"{name}\t{shell}\t{statistics.median(times):.3f}\t" +
                      ",".join(f"{t:.3f}" for t in times), flush=True)
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())

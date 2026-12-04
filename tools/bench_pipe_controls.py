"""Measure external pipe endpoints, checking byte counts and early-close statuses."""
import argparse
import math
import os
from pathlib import Path
import re
import signal
import sys
import statistics
import subprocess
import tempfile
import time


SHORT_PIPES = ("32 short pipes", "for ((i=0;i<32;i++)); do /usr/bin/printf x | /bin/cat || exit; done", b"x"*32, None)


def fifo_cases():
    repeat = "for ((i=0;i<160;i++)); do "
    peer = 'exec 8<>gate; /bin/sleep 20 & p=$!; '
    close = '; done; kill "$p"; wait "$p" 2>/dev/null; echo OK'
    writer = 'echo hi >gate; read -ru 8 x; [[ $x == hi ]] || exit 2'
    reader = 'echo hi >&8; read -r x <gate; [[ $x == hi ]] || exit 2'
    actions = {
        "connected writer": peer + repeat + writer + close,
        "connected reader": peer + repeat + reader + close,
        "new peer": 'for ((i=0;i<80;i++)); do (echo hi >gate) & p=$!; read -r x <gate; '
                    'wait "$p" && [[ $x == hi ]] || exit 2; done; echo OK',
    }
    cases = [("regular file", repeat + 'echo hi >plain; read -r x <plain; [[ $x == hi ]] || exit 2; done; echo OK',
              b"OK", None), SHORT_PIPES]
    for name, action in (("writer", writer), ("reader", reader)):
        cases.append((f"{name}, no child", 'exec 8<>gate; ' + repeat + action + '; done; echo OK', b"OK", None))
    for label, script in actions.items():
        for mode, setup in (("plain", ""), ("idle USR1", "trap : USR1; "), ("EXIT", "trap : EXIT; ")):
            cases.append((f"{label}, {mode}", setup + script, b"OK", None))
    return cases


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shells", nargs="+", type=Path)
    parser.add_argument("--runs", type=int, default=31)
    parser.add_argument("--fifo", action="store_true", help="time named FIFO redirections and a regular-file control")
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("runs must be positive")
    shells = [p.resolve() for p in args.shells]
    cases = [
        SHORT_PIPES,
        ("early close", "/usr/bin/yes | /usr/bin/head -n 1; printf '%s:%s' \"$?\" \"${PIPESTATUS[*]}\"", b"y\n141:141 0", None),
    ]
    for size in (64, 262144, 4194304, 268435456):
        block = min(size, 65536)
        producer = f"/bin/dd if=/dev/zero bs={block} count={size//block} 2>/dev/null"
        cases.append((f"{size} bytes dd", f"{producer} | /bin/dd of=/dev/null bs={block}", b"", size))
        cases.append((f"{size} bytes wc", f"{producer} | /usr/bin/wc -c", str(size).encode(), None))
    with tempfile.TemporaryDirectory() as home:
        if args.fifo:
            os.mkfifo(Path(home) / "gate")
            cases = fifo_cases()
        env = dict(PATH="/usr/bin:/bin", LC_ALL="C", HOME=home)
        for label, script, expected, count in cases:
            times = {s: [] for s in shells}
            for turn in range(args.runs + 3):
                offset = turn % len(shells)
                for shell in shells[offset:] + shells[:offset]:
                    start = time.monotonic_ns()
                    with subprocess.Popen([shell, "--noprofile", "--norc", "-o", "pipefail", "-c", script],
                                          cwd=home, env=env, stdin=subprocess.DEVNULL, stdout=subprocess.PIPE,
                                          stderr=subprocess.PIPE, start_new_session=args.fifo) as proc:
                        try:
                            stdout, stderr = proc.communicate(timeout=3 if args.fifo else 30)
                        except subprocess.TimeoutExpired:
                            if not args.fifo:
                                proc.kill()
                                proc.communicate()
                                raise
                            try:
                                os.killpg(proc.pid, signal.SIGKILL)
                            except ProcessLookupError:
                                pass
                            proc.communicate()
                            print(f"{label}, {shell}, round {turn - 2}: timeout", file=sys.stderr, flush=True)
                            continue
                    elapsed = (time.monotonic_ns() - start) / 1e6
                    counted = re.findall(rb"^(\d+) bytes\b.*(?:copied|transferred)", stderr, re.M)
                    stderr_ok = not stderr if count is None else counted == [str(count).encode()]
                    if proc.returncode or stdout.strip() != expected or not stderr_ok:
                        if not args.fifo:
                            raise ValueError((shell, label, stdout, stderr))
                        print(f"{label}, {shell}, round {turn - 2}: status {proc.returncode}, "
                              f"stdout={stdout!r}, stderr={stderr!r}", file=sys.stderr, flush=True)
                        continue
                    if turn >= 3:
                        times[shell].append(elapsed)
            for shell, values in times.items():
                if not values:
                    raise ValueError(f"{label}, {shell}: no verified result")
                print(label, shell.name, f"{statistics.median(values):.3f}", f"{sorted(values)[math.ceil(.95*len(values))-1]:.3f}",
                      sep=" | ", flush=True)


if __name__ == "__main__":
    main()

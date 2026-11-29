"""Time marked completion rows, a confirmed correction, and typeahead after a miss."""
import argparse
from collections import defaultdict
import math
import os
from pathlib import Path
import statistics
import tempfile
import time

from bench_history import PROMPT, read_until, terminal


def measure(shell, home, mode):
    def start(keys):
        t = time.perf_counter_ns()
        os.write(fd, keys)
        return t

    def elapsed(t, marker, initial=b""):
        data = read_until(fd, marker, initial)
        return (time.perf_counter_ns() - t) / 1e6, data

    times = {}
    with terminal(shell, home, home, home / "rc", prompt=PROMPT) as fd:
        os.write(fd, b'sapmle -- "two words"')
        read_until(fd, b'two words"')
        t = start(b"\r")
        diagnostic = read_until(fd, b"command not found")
        times["miss to prompt"], prompt = elapsed(t, PROMPT, diagnostic[diagnostic.index(b"command not found"):])
        if mode == "candidate":
            times["miss to hint"], _ = elapsed(t, b'\x1b[2msample -- "two words"\x1b[0m', prompt)
            os.write(fd, b"\x1b[C\r")
            read_until(fd, b"<two words>\r\n")
        os.write(fd, b"sapmle")
        read_until(fd, b"sapmle")
        t = start(b"\r@")
        diag = read_until(fd, b"command not found")
        times["miss to queued key"], _ = elapsed(t, b"@", diag[diag.index(b"command not found"):])
    with terminal(shell, home, home, home / "rc", prompt=PROMPT) as fd:
        os.write(fd, b": files/probe-")
        read_until(fd, b"probe-")
        os.write(fd, b"\t")
        read_until(fd, b"\a" if mode == "bash" else PROMPT + b": files/probe-")
        if mode != "bash":
            t = start(b"\t")
            marker = b"files/probe-00007"
            times["picker first page"], out = elapsed(t, marker)
            if mode == "candidate" and b"files/probe-00000*" not in out:
                raise ValueError(out)
        else:
            # GNU Readline's possible-completions displays the entire list.
            t = start(b"\x1b?")
            times["static full list"], out = elapsed(t, b"probe-04095")
            if b"probe-00000*" not in out:
                raise ValueError("Bash visible-stats witness missing")
    return times


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("candidates", type=Path, nargs="+")
    p.add_argument("--base", type=Path)
    p.add_argument("--bash", type=Path)
    p.add_argument("--runs", type=int, default=31)
    args = p.parse_args()
    binaries = [(str(s.resolve()), mode) for mode, group in
                [("base", [args.base]), ("candidate", args.candidates), ("bash", [args.bash])]
                for s in group if s]
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        (home / "rc").write_text('sample(){ printf "<%s>\\n" "$@"; }; HISTFILE=/dev/null; NO_COLOR=1\n'
                                 'bind "set completion-query-items 0"; bind "set page-completions off"\n'
                                 'bind "set visible-stats on"\n')
        folder = home / "files"
        folder.mkdir()
        for i in range(4096):
            f = folder / f"probe-{i:05d}"
            f.touch()
            if i % 4 == 0:
                f.chmod(0o755)
        samples = defaultdict(list)
        for i in range(args.runs + 3):
            offset = i % len(binaries)
            for shell, mode in binaries[offset:] + binaries[:offset]:
                for case, ms in measure(shell, home, mode).items():
                    if i >= 3:
                        samples[shell, case].append(ms)
        for (shell, case), values in samples.items():
            print(f"{shell}  {case:20}  {statistics.median(values):.3f}  "
                  f"{sorted(values)[math.ceil(len(values) * .95) - 1]:.3f}")


if __name__ == "__main__":
    main()

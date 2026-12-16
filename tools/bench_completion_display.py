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
            os.write(fd, b"\x07")
            read_until(fd, PROMPT + b": files/probe-")
        t = start(b"\x1b?")
        times["static full list"], out = elapsed(t, b"probe-04095")
        if mode != "base" and b"probe-00000*" not in out:
            raise ValueError("visible-stats witness missing")
    return times


def slow_probe(shell, home, library):
    # Re-exec only this PTY shell with the delay fixture. The marker confirms
    # that the key arrived during stat, independently of scheduling.
    import shlex
    rc = home / "delayrc"
    rc.write_text(f"export DYLD_INSERT_LIBRARIES={shlex.quote(str(library))}\n"
                  f"exec {shlex.quote(shell)} --norc -i\n")
    with terminal(shell, home, home, rc, prompt=PROMPT) as fd:
        os.write(fd, b"sapmle\r")
        read_until(fd, b"<slow-stat>")
        start = time.perf_counter_ns()
        os.write(fd, b"@")
        read_until(fd, b"@")
        ms = (time.perf_counter_ns() - start) / 1e6
        time.sleep(.125)
        os.write(fd, b"\x0c")
        data = read_until(fd, PROMPT + b"@")
        if b"\x1b[2msample" in data:
            raise ValueError("expired suggestion")
        return ms


def delay_library(home, *, link=False):
    import subprocess
    source = home / "slow.c"
    library = home / "slow.dylib"
    source.write_text(r'''
#include <sys/stat.h>
#include <string.h>
#include <unistd.h>
static int slow_stat(const char *path, struct stat *out) {
    const char *name = strrchr(path, '/');
    if (name && !strcmp(name + 1, "sample")) {
        write(2, "<slow-stat>", 11);
        usleep(100000);
    }
    return PROBE(path, out);
}
__attribute__((used, section("__DATA,__interpose")))
static const struct { void *new_function, *old_function; } hook = {slow_stat, PROBE};
''')
    probe = "lstat" if link else "stat"
    subprocess.run(["cc", "-dynamiclib", f"-DPROBE={probe}", str(source), "-o", str(library)], check=True)
    (home / "sample").touch(mode=0o755)
    return library


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("candidates", type=Path, nargs="+")
    p.add_argument("--base", type=Path)
    p.add_argument("--bash", type=Path)
    p.add_argument("--runs", type=int, default=31)
    p.add_argument("--delay-stat", action="store_true", help="inject one 100 ms candidate stat on macOS")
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
                results = measure(shell, home, mode)
                for case, ms in results.items():
                    if i >= 3:
                        samples[shell, case].append(ms)
        if args.delay_stat:
            # The injected delay and quiet interval can change the scheduling
            # of the next shell. Keep them out of the ordinary latency series.
            library = delay_library(home)
            candidates = [shell for shell, mode in binaries if mode == "candidate"]
            for i in range(args.runs + 3):
                offset = i % len(candidates)
                for shell in candidates[offset:] + candidates[:offset]:
                    ms = slow_probe(shell, home, library)
                    if i >= 3:
                        samples[shell, "key during slow stat"].append(ms)
        for (shell, case), values in samples.items():
            print(f"{shell}  {case:20}  {statistics.median(values):.3f}  "
                  f"{sorted(values)[math.ceil(len(values) * .95) - 1]:.3f}")


if __name__ == "__main__":
    main()

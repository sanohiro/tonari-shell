"""Measure live shell RSS after loading functions or completion definitions, and across journal appends."""
import argparse
import math
import os
import select
import statistics
import subprocess
import tempfile
import time
from collections import defaultdict
from pathlib import Path

from bench_history import NEW_PROMPT, terminal
from bench_io import read_until


def rss(pid):
    return int(subprocess.check_output(["ps", "-o", "rss=", "-p", str(pid)]))


def journal(shell, home):
    path = home / ".local/state/tonari/history"
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"")
    rc = home / "rc"
    rc.write_text("HISTSIZE=0; HISTFILESIZE=200000\n")
    row = b"1\t2\t0\t/tmp\t: " + b"x" * 227 + b"\n"

    def append(step, count):
        with path.open("ab") as writer:
            writer.write(row * count)
            writer.write(f"1\t2\t0\t/tmp\t: probe-{step} VISIBLE-{step}\n".encode())

    def probe(pid, fd, step):
        os.write(fd, f": probe-{step} ".encode())
        read_until(fd, f"VISIBLE-{step}".encode())
        os.write(fd, b"\x03")
        read_until(fd, NEW_PROMPT)
        return rss(pid)

    def editor():
        return terminal(shell, home, "/usr/bin:/bin", rc, with_pid=True)

    append(0, 20000)
    with editor() as (pid, fd):
        heard = [probe(pid, fd, 0)]
        for step, count in enumerate((8000, 8000, 16000), 1):
            append(step, count)
            heard.append(probe(pid, fd, step))
        with editor() as (other, tty):
            heard.append(probe(other, tty, 3))
    # A last row wider than the decoded suffix must leave the previous rows searchable.
    with path.open("wb") as output:
        output.write(row * 60000)
        output.write(b"1\t2\t0\t/tmp\t: probe-4 VISIBLE-4\n")
        output.write(b"1\t2\t0\t/tmp\t: " + b"z" * 16384 + b"\n")
    with editor() as (pid, fd):
        heard.append(probe(pid, fd, 4))
        os.write(fd, b"history -c\r")
        read_until(fd, NEW_PROMPT)
        # The prompt bytes can arrive before the idle cache preparation finishes.
        os.write(fd, b"\x0c")
        read_until(fd, b"\x1b[2J\x1b[H")
        heard.append(rss(pid))
    return heard


def sourced(shell, home, script, verify, compat_dir):
    env = dict(HOME=str(home), PATH="/usr/bin:/bin", LC_ALL="C",
               BASH_COMPLETION_COMPAT_DIR=str(compat_dir), BASH_COMPLETION_USER_FILE="/dev/null")
    command = 'printf "ready\\n"; read -r _; . "$1" && printf "loaded\\n" && read -r _ && ' + verify
    args = [shell, "--noprofile", "--norc", "-c", command, "shell", script]
    with subprocess.Popen(args, cwd=home, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as p:
        try:
            def marker(expected):
                if not select.select([p.stdout], [], [], 60)[0] or p.stdout.readline() != expected:
                    raise RuntimeError(f"{script}: missing {expected!r}")
            marker(b"ready\n")
            before = rss(p.pid)
            start = time.perf_counter_ns()
            p.stdin.write(b"\n")
            p.stdin.flush()
            marker(b"loaded\n")
            elapsed = (time.perf_counter_ns() - start) / 1e6
            loaded = rss(p.pid)
            output, error = p.communicate(b"\n", timeout=15)
            if (p.returncode, output, error) != (0, b"", b""):
                raise RuntimeError((p.returncode, output, error))
            return loaded, loaded - before, elapsed
        finally:
            if p.poll() is None:
                p.kill()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", type=Path, nargs="+")
    parser.add_argument("--history", action="store_true", help="measure the Tonari journal in a PTY")
    parser.add_argument("--bash-completion", type=Path, help="also source the installed completion script")
    parser.add_argument("--compat-dir", type=Path, help="include site completion scripts from this directory")
    parser.add_argument("--runs", type=int, default=11)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("use at least one run")
    shells = [s.resolve() for s in args.shell]
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        (home / "empty").mkdir()
        prefixes = home / "prefixes"
        prefixes.write_text("".join(
            f"f{i}() {{ " + " ".join(f"k{j}=v{i}" for j in range(16)) + " :; }\n"
            for i in range(1024)))
        specs = home / "specs"
        specs.write_text(f"complete -P '{'x' * 4096}' -F callback t{{1..2048}}\n")
        cases = {"prefixes": (prefixes, "f1023 && [[ ! -v k15 ]]"),
                 "bulk specs": (specs, "complete -p t1 t2048 >/dev/null")}
        indexed = home / "array-calls"
        indexed.write_text('a(){ q=(' + ' '.join(f'k{i}' for i in range(127)) +
                           ' "$1"); }; for ((i=0;i<256;i++)); do a "$i"; done\n')
        cases["array calls"] = (indexed, '[[ ${#q[@]} == 128 && ${q[-1]} == 255 ]]')
        if args.bash_completion:
            cases["bash-completion"] = (args.bash_completion.resolve(),
                                        "declare -F _comp_command >/dev/null && complete -p talk >/dev/null")
        if args.history:
            cases = {"journal": None}
        for case, workload in cases.items():
            samples = defaultdict(list)
            for i in range(args.runs):
                start = i % len(shells)
                for shell in shells[start:] + shells[:start]:
                    sample = journal(shell, home) if workload is None else sourced(shell, home, *workload, args.compat_dir.resolve() if args.compat_dir else home / "empty")
                    samples[shell].append(sample)
            for shell, samples_for_shell in samples.items():
                cols = list(zip(*samples_for_shell))
                if workload is None:
                    print(case, shell, "RSS KiB (4 appends, fresh, wide last row, clear):", *(statistics.median(c) for c in cols))
                else:
                    elapsed = sorted(cols[2])
                    print(case, shell, "loaded/growth KiB, source median/p95 ms:",
                          statistics.median(cols[0]), statistics.median(cols[1]),
                          round(statistics.median(elapsed), 3), round(elapsed[math.ceil(.95 * len(elapsed)) - 1], 3))


if __name__ == "__main__":
    main()

"""Benchmark terminal actions and a checked log report for the release preview."""
import argparse
import csv
import json
import os
from pathlib import Path
import shlex
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

from bench import PROMPT, first_prompt
from bench_io import read_until

REPORT = """errors=0
total=0
while read -r method route code bytes; do
    case "$code" in
        5??) errors=$((errors + 1)); total=$((total + bytes)) ;;
    esac
done < access.log
printf '%s %s\\n' "$errors" "$total"
"""


def interact(fd):
    def send(keys, marker, wait_prompt=False):
        start = time.perf_counter_ns()
        os.write(fd, keys)
        data = read_until(fd, marker, timeout=2)
        elapsed = (time.perf_counter_ns() - start) / 1e6
        if wait_prompt:
            read_until(fd, PROMPT, data[data.index(marker) + len(marker):], timeout=2)
        return elapsed

    key = send(b"e", b"e")
    send(b"cho files/report-", b"report-")
    tab = send(b"\t", b"final.csv ")
    enter = send(b"\r", b"files/report-final.csv\r\n", wait_prompt=True)
    recall = send(b"\x1b[A", b"report-final.csv")
    send(b"\r", b"files/report-final.csv\r\n")
    return key, tab, enter, recall


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shells", nargs=5, metavar="PATH", help="Tonari Bash ksh93 zsh dash")
    args = parser.parse_args()
    shells = dict(zip(("Tonari", "Bash", "ksh93", "zsh", "dash"),
                      map(os.path.abspath, args.shells), strict=True))
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["case", "shell", "median_ms", "p95_ms"])

    def report(case, name, values):
        writer.writerow([case, name, f"{statistics.median(values):.3f}",
                         f"{sorted(values)[(len(values) * 95 - 1) // 100]:.3f}"])

    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        env = dict(HOME=tmp, LC_ALL="C", PATH="/usr/bin:/bin")
        folder = home / "files"
        folder.mkdir()
        for i in range(999):
            (folder / f"report{i}").touch()
        (folder / "report-final.csv").touch()
        session = dict(env, TERM="xterm-256color", PS1=PROMPT.decode(),
                       INPUTRC="/dev/null", HISTFILE="/dev/null")
        samples = {"Tonari": [], "Bash": []}
        previous = Path.cwd()
        try:
            os.chdir(home)
            for i in range(-6, 60):
                for name in (list(samples) if i % 2 else reversed(samples)):
                    argv = [shells[name], "--noprofile", "--norc", "-il"]
                    _, prompt, actions = first_prompt(argv, session, after_prompt=interact)
                    if i >= 0:
                        samples[name].append((prompt, *actions))
        finally:
            os.chdir(previous)
        for name, rows in samples.items():
            for case, times in zip(("login", "key", "tab", "echo", "up"), zip(*rows), strict=True):
                report(case, name, times)
        (home / "access.log").write_text("".join(
            f"GET /item/{i} {503 if i % 10 == 0 else 200} {i}\n" for i in range(1000)))
        (home / "report.sh").write_text(REPORT)
        commands = []
        for name, shell in shells.items():
            argv = [shell, *(["-f"] if name == "zsh" else []), "report.sh"]
            result = subprocess.run(argv, cwd=home, env=env, capture_output=True, check=True)
            if result.stdout != b"100 49500\n" or result.stderr:
                raise ValueError(result)
            commands.extend(["-n", name, shlex.join(argv)])
        subprocess.run([shutil.which("hyperfine") or "hyperfine", "-N", "--warmup", "3", "--runs", "30",
                        "--export-json", "report.json", *commands], cwd=home,
                       env=env, stdout=sys.stderr, check=True)
        for row in json.loads((home / "report.json").read_text())["results"]:
            report("log", row["command"], [t * 1000 for t in row["times"]])


if __name__ == "__main__":
    main()

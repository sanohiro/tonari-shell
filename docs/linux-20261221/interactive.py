"""Repeat the release preview and a history editing cycle. Use PYTHONPATH=tools."""
import os
from pathlib import Path
import statistics
import sys
import tempfile
import time

from bench import PROMPT, first_prompt
from bench_io import read_until
from bench_preview import interact


def warm(fd):
    def send(keys, marker):
        start = time.perf_counter_ns()
        os.write(fd, keys)
        data = read_until(fd, marker, timeout=2)
        elapsed = (time.perf_counter_ns() - start) / 1000
        return elapsed, data.split(marker, 1)[1]

    rows = []
    for i in range(125):
        arg = b"warm%03d" % i
        key, _ = send(b"e", b"e")
        # Only command output can contain the marker followed by CRLF.
        edit, rest = send(b"\x15echo " + arg + b"''\r", arg + b"\r\n")
        read_until(fd, PROMPT, rest)
        up, _ = send(b"\x1b[A", arg)
        _, rest = send(b"\r", arg + b"\r\n")
        read_until(fd, PROMPT, rest)
        if i >= 5:
            rows.append((key, edit, up))
    return rows


def report(shell, rows):
    print(shell, *(round(statistics.median(v), 1) for v in zip(*rows, strict=True)), flush=True)


def run(shells, home):
    env = dict(HOME=home, LC_ALL="C", PATH="/usr/bin:/bin", TERM="xterm-256color",
               PS1=PROMPT.decode(), INPUTRC="/dev/null", HISTFILE="/dev/null")

    def launch(shell, callback):
        return first_prompt([shell, "--noprofile", "--norc", "-il"], env, after_prompt=callback)

    os.chdir(home)
    folder = Path("files")
    folder.mkdir()
    for i in range(999):
        (folder / f"report{i}").touch()
    (folder / "report-final.csv").touch()
    print("fresh PTY (us) | prompt key Tab Enter Up paired-Tab+Enter")
    for _ in range(3):
        rows = {shell: [] for shell in shells}
        for i in range(-6, 120):
            j = i % len(shells)
            for shell in shells[j:] + shells[:j]:
                _, prompt, (key, tab, enter, up) = launch(shell, interact)
                if i >= 0:
                    rows[shell].append(tuple(1000 * t for t in (prompt, key, tab, enter, up, tab + enter)))
        for shell, values in rows.items():
            report(shell, values)
    print("running shell (us) | key Ctrl-U+echo+Enter Up")
    for i in range(3):
        j = i % len(shells)
        for shell in shells[j:] + shells[:j]:
            report(shell, launch(shell, warm)[2])


if __name__ == "__main__":
    if len(sys.argv) < 2:
        raise SystemExit("Supply one or more shell paths")
    with tempfile.TemporaryDirectory() as directory:
        run([os.path.abspath(s) for s in sys.argv[1:]], directory)

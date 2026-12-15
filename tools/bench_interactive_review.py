"""Interleave native releases on recent picker, history and highlight changes."""
import argparse
from collections import defaultdict
import os
from pathlib import Path
import statistics
import tempfile
import time

from bench_history import PROMPT, read_until, terminal

READY = b"\x1b[?2004h"
RC = """PS1='tonari$ '
LC_ALL=C.UTF-8
TONARI_ASCII_MARKER=1
HISTSIZE=20000
save() { printf '%s\\0' "$#" "$@" >selected; }
"""


def key(fd, packet, marker):
    start = time.perf_counter_ns()
    os.write(fd, packet)
    read_until(fd, marker)
    return (time.perf_counter_ns() - start) / 1e6


def sample(shell, case, n, home):
    journal = home / ".local/state/tonari/history"
    journal.parent.mkdir(exist_ok=True, parents=True)
    rc = RC.replace("C.UTF-8", "en_US.UTF-8") if os.uname().sysname == "Darwin" else RC
    rows = []
    query = ""
    if case in ("callback Down", "callback Tab", "nosort Tab"):
        names = [f"{'ab'[i%2]}{i:06d}" for i in reversed(range(n))]
        if case == "nosort Tab":
            rc += f"complete -o nosort -W '{' '.join(names)}' save\n"
        else:
            rc += f"pool=({' '.join(names)}); g() {{ COMPREPLY=(\"${{pool[@]}}\"); }}; complete -o filenames -F g save\n"
    elif case == "filter undo":
        rc += "complete -W 'alpha beta' save\n"
    elif case == "file ordering":
        directory = home / f"order-{n}"
        if not directory.exists():
            directory.mkdir()
            for i in range(n):
                (directory / f"item-{i:05d}").touch()
    elif case.startswith("filter"):
        word, query = ("東京旅行の資料", "京都") if case == "filter Japanese" else ("資料" * 28, "資料" * 14 + "葉")
        names = [f"q{i:06d}{word}" for i in range(n)] + ["entry-" + query]
        rc += f"bind 'set completion-ignore-case on'\ncomplete -W '{' '.join(names)}' save\n"
    elif case == "file ghost repeat":
        directory = home / f"files-{n}"
        if not directory.exists():
            directory.mkdir()
            for i in range(n):
                (directory / f"other-{i}").touch()
            (directory / "item-final").touch()
    elif case == "Ctrl-R":
        rows = [f"v=tag{i:05d}" for i in range(10000)]
    elif case == "Alt-Up":
        rows = [": " + " ".join(f"word{i:05d}" for i in range(n))]
    else:
        rc += "bind 'set disable-completion on'\n"
    if case != "nested case":
        rc += "NO_COLOR=1\nbind 'set visible-stats off'\n"
    (home / "rc").write_text(rc)
    journal.write_text("".join(f"1\t1\t0\t/tmp\t{line}\n" for line in rows))
    result = home / "selected"
    result.unlink(missing_ok=True)
    with terminal(shell, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        if case == "nested case":
            draft = b": " + b"$(case " * n + b"x"
            key(fd, b"\x1b[200~" + draft + b"\x1b[201~", b"x")
            elapsed = key(fd, b"@", b"@")
            key(fd, b"\x03", READY)
            key(fd, b"save intact\r", READY)
            want = b"intact"
        elif case == "filter undo":
            key(fd, b"save \t\x13", b"filter> ")
            key(fd, b"\x1b[200~" + b"x" * n + b"\x1b[201~", b"x" * 16)
            elapsed = key(fd, b"y\x7f" * 32 + b"\x15bet", b"filter> bet")
            key(fd, b"\r\r", READY)
            want = b"beta"
        elif case == "file ordering":
            draft = f"save order-{n}/it".encode()
            elapsed = key(fd, draft, b"\x1b[2mem-00000\x1b[0m")
            key(fd, b"\x1b[C\r", READY)
            want = draft[5:] + b"em-00000"
        elif case == "file ghost repeat":
            draft = f"save files-{n}/it".encode()
            marker = b"\x1b[2mem-final\x1b[0m"
            key(fd, draft, marker)
            key(fd, b"\x15", PROMPT)
            elapsed = key(fd, draft, marker)
            key(fd, b"\x1b[C\r", READY)
            want = f"files-{n}/item-final".encode()
        elif case == "Ctrl-R":
            key(fd, b"\x12tag", b"v=tag09999")
            start = time.perf_counter_ns()
            for i in range(1, n + 1):
                key(fd, b"\x12", f"v=tag{9999-i:05d}".encode())
            elapsed = (time.perf_counter_ns() - start) / 1e6
            key(fd, b"\r", READY)
            key(fd, b'save "$v"\r', READY)
            want = f"tag{9999-n:05d}".encode()
        elif case == "Alt-Up":
            key(fd, b"\x1b[A", b"word")
            key(fd, b"\x1b[B", PROMPT)
            key(fd, b"save ", b"save ")
            want = f"word{n-1:05d}".encode()
            elapsed = key(fd, b"\x1b[1;3A", want)
            key(fd, b"\x1b[1;3A", f"word{n-2:05d}".encode())
            key(fd, b"\x1b[1;3B", want)
            key(fd, b"\r", READY)
        else:
            key(fd, b"save ", b"save ")
            first = key(fd, b"\t", b"Tab select")
            opened = key(fd, b"\x1b[B" if case == "callback Down" else b"\t", b"^S filter")
            want = ("entry-" + query).encode() if query else b"a000000"
            key(fd, b"\x13", b"filter> ")
            filtered = key(fd, query.encode() if query else want, b"> " + want)
            elapsed = filtered if query else first if case == "nosort Tab" else opened
            key(fd, b"\r\r", READY)
        if result.read_bytes() != b"1\0" + want + b"\0":
            raise AssertionError((case, n, shell, result.read_bytes(), want))
    return elapsed


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("previous", type=Path)
    parser.add_argument("current", type=Path)
    parser.add_argument("--runs", type=int, default=9)
    parser.add_argument("--focus", action="store_true", help="run filter undo and filename order")
    args = parser.parse_args()
    shells = [("previous", args.previous.resolve()), ("current", args.current.resolve())]
    with tempfile.TemporaryDirectory() as tmp:
        cases = ("filter undo", "file ordering") if args.focus else ("callback Down", "callback Tab", "nosort Tab", "filter Japanese",
                     "filter overlap", "file ghost repeat", "Alt-Up", "Ctrl-R", "nested case")
        for case in cases:
            sizes = (256, 512, 1024) if case in ("Ctrl-R", "nested case") else (32, 1024, 4096)
            if case == "filter undo":
                sizes = (1024, 8192, 32768)
            for n in sizes:
                values = defaultdict(list)
                for i in range(args.runs + 1):
                    for label, shell in (shells if i % 2 else reversed(shells)):
                        value = sample(shell, case, n, Path(tmp))
                        if i:
                            values[label].append(value)
                print(case, n, *(f"{label} {statistics.median(values[label]):.3f}/{max(values[label]):.3f}"
                                 for label, _ in shells), sep=" | ", flush=True)


if __name__ == "__main__":
    main()

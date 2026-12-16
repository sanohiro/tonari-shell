"""Measure a real Tab picker from keystroke to visible result and verify the selected argument."""
import argparse
from collections import defaultdict
import math
import os
from pathlib import Path
import shlex
import statistics
import tempfile
import time

from bench_history import PROMPT, read_until, terminal


def timed(fd, keys, marker):
    start = time.perf_counter_ns()
    os.write(fd, keys)
    read_until(fd, marker)
    return (time.perf_counter_ns() - start) / 1e6


def accept_first(shell, home):
    result = home / "selection"
    result.unlink(missing_ok=True)
    with terminal(shell, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        os.write(fd, b"save files/item-\t")
        read_until(fd, b"Tab select")
        opened = timed(fd, b"\t", b"> item-00000")
        accepted = timed(fd, b"\r\r", b"\x1b[?2004h")
        if result.read_bytes() != b"files/item-00000-report":
            raise ValueError("Incorrect first selection")
        return {"Second Tab": opened, "Accept and execute": accepted}


def filter_edits(shell, home, filename, suffix):
    result = home / "selection"
    result.unlink(missing_ok=True)
    query = filename + b"-" + suffix
    expected = b"files/item-" + query
    timings = {}
    with terminal(shell, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        os.write(fd, b"save files/item-\t")
        read_until(fd, b"Tab select")
        os.write(fd, b"\x13")
        read_until(fd, b"filter> ")
        marker = b"[1/1] filter> " + query
        timings["First match"] = timed(fd, query, marker)
        timed(fd, b"Z", b"(no matches)")
        timings["Correct typo"] = timed(fd, b"\x7f", marker)
        timings["Prepend"] = timed(fd, b"\x01-", b"[1/1] filter> -" + query)
        os.write(fd, b"\r\r")
        read_until(fd, b"\x1b[?2004h")
        if result.read_bytes() != expected:
            raise ValueError(f"Incorrect edited selection from {shell}")
    return timings


def sample(shell, home, kind, filename, matched):
    result = home / "selection"
    result.unlink(missing_ok=True)
    timings = {}
    with terminal(shell, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        if kind == "files":
            line = b"save files/item-"
            os.write(fd, line)
            read_until(fd, PROMPT + line, initial=PROMPT)
            os.write(fd, b"\t")
            page = read_until(fd, b"Tab select")
            parent = b"files/" if b"files/item-00000" in page else b""
            selected = b"> " + parent + matched.split(b"/")[-1]
            timings["Open file choices"] = timed(fd, b"\x13", b"> " + parent + b"item-00000")
            timings["Filter, many matches"] = timed(fd, b"item", b"> " + parent + b"item-00000")
            timings["Filter, late match"] = timed(fd, b"-" + filename, selected)
            timings["Extend a single match"] = timed(fd, b"-report", selected)
            timed(fd, b"Z", b"(no matches)")
            timings["Extend a miss"] = timed(fd, b"Q", b"(no matches)")
            os.write(fd, b"\x7f\x7f")
            read_until(fd, selected)
            expected = matched
        else:
            line = b"save --model "
            os.write(fd, line)
            # The editor may append a history hint after the first echo.
            # Wait for that settled frame before timing the next key.
            ready = PROMPT + line + b"\x1b[2mamber"
            read_until(fd, ready, initial=PROMPT)
            timings[kind + ", first Tab"] = timed(fd, b"\t", b"Tab select")
            timings[kind + ", open choices"] = timed(fd, b"\t", b"  amber")
            expected = b"violet"
        os.write(fd, b"\r\r")
        read_until(fd, b"\x1b[?2004h")
        if result.read_bytes() != expected:
            raise ValueError(f"{shell}: incorrect {kind} selection")

    return timings


def first_page(shell, home, bash):
    (home / "selection").unlink(missing_ok=True)
    line = b"save files/item-"
    with terminal(shell, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        os.write(fd, line)
        read_until(fd, line, initial=PROMPT)
        times = {"First Tab to eighth visible filename":
                 timed(fd, b"\t", b"item-00007-report")}
        if not bash:
            times["Type on the command line"] = timed(fd, b"Z", b"Z")
        else:
            os.write(fd, b"Z")
        os.write(fd, b"\r")
        read_until(fd, b"\x1b[?2004h")
        if (home / "selection").read_bytes() != b"files/item-Z":
            raise ValueError("Typing after the first Tab changed the argument")
        return times


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", nargs="+", type=Path)
    parser.add_argument("--runs", type=int, default=31)
    parser.add_argument("--files", type=int, default=20000)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--filter-edits", choices=["report", "報告"], help="time corrections in a folded search")
    mode.add_argument("--accept-first", action="store_true", help="second Tab through acceptance")
    mode.add_argument("--first-page", action="store_true", help="measure the first Tab and continued typing")
    parser.add_argument("--symlinks", action="store_true", help="create symlinks to a regular file for each match")
    parser.add_argument("--bash", type=Path, help="Readline show-all-if-ambiguous control for --first-page")
    parser.add_argument("--locale", help="set LC_ALL for filename collation")
    args = parser.parse_args()
    if not 2 <= args.files <= 99999 or args.runs < 1:
        parser.error("use 2..99999 files and a positive number of trials")
    if args.first_page and args.files < 8:
        parser.error("--first-page requires at least eight files")
    shells = [p.resolve() for p in args.shell]
    with tempfile.TemporaryDirectory() as temp:
        home = Path(temp)
        directory = home / "files"
        directory.mkdir()
        target = home / "target"
        target.touch()
        suffix = args.filter_edits or "report"
        for i in range(args.files):
            entry = directory / f"item-{i:05}-{suffix}"
            if args.symlinks:
                entry.symlink_to(target)
            else:
                entry.touch()
        (home / "rc").write_text(f"PS1='{PROMPT.decode()}'\n"
                                 'save() { if [[ $1 == --model ]]; then shift; fi; printf %s "$1" > selection; }\n')
        if args.locale:
            with (home / "rc").open("a") as rc:
                rc.write(f"export TONARI_ASCII_MARKER=1 LC_ALL={shlex.quote(args.locale)}\n")
        journal = home / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        # Rebuild between trials because accepting the measured command appends a record.
        values = ["violet", "amber", "violet", "green"] * 500 + ["amber"]
        rows = [f"1\t1\t0\t{home}\tsave --model {value}" for value in values]
        journals = {
            "files": "",
            "Repeated history": "".join(row + "\n" for row in rows),
            "Distinct history": "".join(f"{row} --tag={i}\n" for i, row in enumerate(rows)),
        }
        filename = f"{args.files - 1:05}".encode()
        matched = b"files/item-" + filename + b"-report"
        if args.filter_edits:
            journals = {"Filter edits": ""}
            with (home / "rc").open("a") as rc:
                rc.write("bind 'set completion-ignore-case on'\n")
        if args.accept_first:
            journals = {"First choice": ""}
        if args.first_page:
            (directory / "item-zz").touch()
            journals = {"First page": ""}
            if args.bash:
                shells.append(args.bash.resolve())
            with (home / "rc").open("a") as rc:
                rc.write('bind "set show-all-if-ambiguous on"; bind "set page-completions off"; '
                         'bind "set completion-query-items 0"\n')
        for kind, contents in journals.items():
            times = defaultdict(lambda: defaultdict(list))
            for i in range(args.runs + 3):
                rotated = shells[i % len(shells):] + shells[:i % len(shells)]
                for shell in rotated:
                    journal.write_text(contents)
                    if args.first_page:
                        observed = first_page(shell, home, args.bash and shell == args.bash.resolve())
                    elif args.filter_edits:
                        observed = filter_edits(shell, home, filename, suffix.encode())
                    elif args.accept_first:
                        observed = accept_first(shell, home)
                    else:
                        observed = sample(shell, home, kind, filename, matched)
                    if i >= 3:
                        for key, value in observed.items():
                            times[key][shell].append(value)
            for metric, by_shell in times.items():
                values = []
                for shell in shells:
                    if shell not in by_shell:
                        continue
                    points = sorted(by_shell[shell])
                    values.append(f"{statistics.median(points):.3f}/{points[math.ceil(.95*len(points))-1]:.3f}")
                print(metric, *values, sep=" | ", flush=True)


if __name__ == "__main__":
    main()

"""Measure first-page selection, token recall and acceptance of a static completion on a PTY."""
import argparse
import os
import statistics
import tempfile
from collections import defaultdict
from pathlib import Path

from bench_history import PROMPT, terminal
from bench_io import read_until
from bench_picker import timed


def sample(shell, home, case, bash, hashes):
    times = {}
    result = home / "selection"
    result.unlink(missing_ok=True)
    with terminal(shell, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        if case == "Search navigation":
            os.write(fd, b"\x12Z")
            read_until(fd, b"MIDDLE")
            times[case] = timed(fd, b"\x10", b"OLDER")
            os.write(fd, b"\r")
            expected = b"OLDER|"
        elif case == "Down":
            os.write(fd, b"save files/choice\t")
            read_until(fd, b"Tab select")
            times[case] = timed(fd, b"\x1b[B", b"> files/choice0")
            os.write(fd, b"\r\r")
            expected = b"files/choice0|"
        elif case == "Alt-Up":
            os.write(fd, b"save config")
            read_until(fd, b"save config")
            times[case] = timed(fd, b"\x1b[1;3A", b"save build/config.toml")
            os.write(fd, b"\r")
            expected = b"build/config.toml|"
        elif case in ("Literal hashes", "Quoted hashes"):
            argument = b"a#" * hashes if case == "Literal hashes" else b"(" + b" #" * hashes
            word = argument if case == "Literal hashes" else b"'" + argument + b"'"
            line = b"save " + word + b" x"
            times[case] = timed(fd, b"\x1b[200~" + line + b"\x1b[201~",
                                b"\x1b[2mUNIQUEWITNESS\x1b[0m")
            os.write(fd, b"\x1b[C\r")
            expected = argument + b"|xUNIQUEWITNESS|"
        else:
            if bash:
                os.write(fd, b"pick zebra")
                read_until(fd, b"pick zebra")
                times["Tab"] = timed(fd, b"\t", b"blue ")
            else:
                times[case] = timed(fd, b"pick zebra", b"\x1b[2mblue\x1b[0m")
                times["Right"] = timed(fd, b"\x1b[C", b"pick zebrablue ")
            os.write(fd, b"X\r")
            expected = b"zebrablue|X|"
        read_until(fd, b"\x1b[?2004h")
        if result.read_bytes() != expected:
            raise ValueError(f"{case}: expected {expected!r}, read {result.read_bytes()!r}")
        return times


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", type=Path, nargs="+")
    parser.add_argument("--bash", type=Path)
    parser.add_argument("--runs", type=int, default=31)
    parser.add_argument("--hashes", type=int, help="measure an idle hint after pasting this many literal hashes")
    parser.add_argument("--search-navigation", action="store_true", help="measure Ctrl-P after Ctrl-R")
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("use a positive number of trials")
    shells = [p.resolve() for p in args.shell]
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        files = home / "files"
        files.mkdir()
        for i in range(8000):
            (files / f"other-{i}").touch()
        for i in range(8):
            (files / f"choice{i}").touch()
        words = " ".join(f"other-{i}" for i in range(8000))
        (home / "rc").write_text(
            "PS1='tonari$ '; HISTFILE=$HOME/replay; HISTSIZE=20000\n"
            "save() { printf '%s|' \"$@\" >selection; }; pick() { save \"$@\"; }\n"
            f"complete -W '{words} zebrablue' pick\n")
        history = "echo build/config.toml MARKER\n" + "".join(
            f"echo other-{i} 'field {i}'\n" for i in range(8000))
        (home / "xUNIQUEWITNESS").touch()
        cases = ("Literal hashes", "Quoted hashes") if args.hashes else ("Down", "Alt-Up", "Ghost")
        if args.search_navigation:
            cases = ("Search navigation",)
            history = "save OLDER\nsave ZMIDDLE\n" + history
        for case in cases:
            candidates = shells + ([args.bash.resolve()] if case in ("Ghost", "Search navigation") and args.bash else [])
            samples = defaultdict(list)
            for run in range(3 + args.runs):
                for shell in candidates[run % len(candidates):] + candidates[:run % len(candidates)]:
                    (home / "replay").write_text(history if case in ("Alt-Up", "Search navigation") else "")
                    times = sample(shell, home, case, args.bash and shell == args.bash.resolve(), args.hashes)
                    if run >= 3:
                        for action, elapsed in times.items():
                            samples[action, shell].append(elapsed)
            for (action, shell), values in samples.items():
                p95 = sorted(values)[(len(values) * 95 - 1) // 100]
                print(f"{action} {shell} {statistics.median(values):.3f} / {p95:.3f} ms", flush=True)


if __name__ == "__main__":
    main()

"""Time repeated argument completion and broad filter edits on private PTYs."""
import argparse
import os
from pathlib import Path
import tempfile

from bench_history import PROMPT, read_until, terminal
from bench_history_fields import measure
from bench_picker import timed
from bench_shell_memory import memory


def arguments(shell, home, journal, contents):
    (home / "selected").unlink(missing_ok=True)
    journal.write_bytes(contents)
    with terminal(shell, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        times = {}
        for label in ("first", "repeat", "rotation"):
            os.write(fd, b"save --model ")
            read_until(fd, b"\x1b[2mamber")
            if label == "rotation":
                new = home / "new"
                new.write_bytes(contents.replace(b"amber", b"green"))
                new.replace(journal)
            color = b"green" if label == "rotation" else b"amber"
            times[label + " Tab"] = timed(fd, b"\t", PROMPT + b"save --model " + color + b" ")
            if label != "rotation":
                os.write(fd, b"\x15")
                read_until(fd, b"\r\x1b[J" + PROMPT)
        os.write(fd, b"\r")
        read_until(fd, b"\x1b[?2004h")
        assert (home / "selected").read_bytes() == b"<--model><green>"
        return times


def broad(shell, home, journal, n):
    (home / "selected").unlink(missing_ok=True)
    journal.write_bytes(b"")
    with terminal(shell, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT, with_pid=True) as (pid, fd):
        os.write(fd, b"save files/item-\t\x13")
        read_until(fd, b"filter> ")
        before = memory(pid)
        values = {"all suffix": timed(fd, b"report", f"[1/{n}] filter> report".encode())}
        after = memory(pid)
        k = 2 if after[2] is not None else 1
        values["filter delta KiB"] = after[k] - before[k]
        last = f"{n-1:05}-".encode()
        values["narrow"] = timed(fd, b"\x01" + last, b"[1/1] filter> " + last + b"report")
        os.write(fd, b"\r\r")
        read_until(fd, b"\x1b[?2004h")
        assert (home / "selected").read_bytes() == b"<files/item-" + last + b"report>"
        return values


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", type=Path, nargs="+")
    parser.add_argument("--runs", type=int, default=21)
    parser.add_argument("--files", type=int, default=20000)
    parser.add_argument("--mixed", action="store_true",
                        help="measure quoted history at three densities instead")
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("at least one run is required")
    if not 32 <= args.files <= 99999:
        parser.error("choose 32 to 99999 files")
    shells = [s.resolve() for s in args.shell]
    with tempfile.TemporaryDirectory() as tmp:
        home = Path(tmp)
        journal = home / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        (home / "rc").write_text("PS1='tonari$ '\nsave(){ printf \"<%s>\" \"$@\" >selected; }\n")
        last = f"1\t1\t0\t{home}\tsave --model amber\n".encode()
        padding = b"1\t1\t0\t/\t: padding\n"
        if args.mixed:
            for n in (4, 32, 256):
                print("quote every", n)
                batch = b"1\t1\t0\t/\t: 'text'\n" + padding * (n - 1)
                contents = batch * (16000 // n) + last
                measure(shells, args.runs, lambda sh: arguments(sh, home, journal, contents))
            return
        contents = padding * 16000 + last
        measure(shells, args.runs, lambda sh: arguments(sh, home, journal, contents))
        files = home / "files"
        files.mkdir()
        for i in range(args.files):
            (files / f"item-{i:05}-report").touch()
        measure(shells, args.runs, lambda sh: broad(sh, home, journal, args.files))


if __name__ == "__main__":
    main()

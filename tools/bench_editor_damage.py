"""Compare PTY frame bytes, latency and live memory on the same editor inputs."""
import argparse
import os
import tempfile
import time
from pathlib import Path

from bench_history import PROMPT, terminal, read_until
from bench_history_fields import measure
from bench_shell_memory import memory


def sample(shell, home, journal, mode, bash):
    result = home / "selected"
    result.unlink(missing_ok=True)
    with terminal(shell, home, "/bin", home / "rc", prompt=PROMPT, with_pid=True) as (pid, fd):
        def step(keys, marker):
            os.write(fd, keys)
            return read_until(fd, marker)

        extra = {}
        if mode in ("middle", "wide"):
            left, right = (40, 3) if mode == "middle" else (3, 40)
            suffix = b"y" * (right - 3) + b"end"
            step(b" save " + b"x" * left + suffix, b"end")
            column = len(PROMPT) + 6 + left
            step(b"\x02" * right, b"\x08" * right if bash else f"\r\x1b[{column}C".encode())
            start = time.perf_counter_ns()
            size = 0
            for i in range(12):
                data = step(b"z", b"z")
                if not bash and not data.endswith(b"\x1b[@z"):
                    finish = (f"\x1b[{right}D" if data.startswith(b"\x1b[J")
                              else f"\r\x1b[{column+i+1}C").encode()
                    data = read_until(fd, finish, initial=data)
                size += len(data)
            expected = b"x" * left + b"z" * 12 + suffix
        else:
            step(b"\x12", b"(reverse-i-search)")
            step(b"pick token", b"':  save pick token-000")
            if mode == "memory":
                # Invalidate the window between search and opening the list.
                with journal.open("ab") as f:
                    f.write(b"1\t1\t0\t/\t: changed\n")
            before = memory(pid)
            start = time.perf_counter_ns()
            data = step(b"\t", b"token-007\x1b[8A\r\x1b[19C")
            size = len(data)
            expected = b"pick"
            if mode == "memory":
                extra["uncached open ms"] = (time.perf_counter_ns() - start) / 1e6
                live = memory(pid)
                start = time.perf_counter_ns()
                for i in range(1, 25):
                    data = step(b"\x1b[B", b"A\r\x1b[19C")
                    assert f">  save pick token-{i:03}".encode() in data
                extra["uncached 24 Down ms"] = (time.perf_counter_ns() - start) / 1e6
            if mode == "move":
                start = time.perf_counter_ns()
                size = 0
                prev = 0
                for i in list(range(1, 8)) + list(range(6, -1, -1)):
                    data = step(b"\x1b[B" if i > prev else b"\x1b[A", b"A\r\x1b[19C")
                    assert f">  save pick token-{i:03}".encode() in data
                    size += len(data)
                    prev = i
            if mode == "refine":
                start = time.perf_counter_ns()
                size = len(step(b"-0", b"token-007\x1b[8A\r\x1b[21C"))
        elapsed = (time.perf_counter_ns() - start) / 1e6
        if mode == "memory":
            step(b"\x07", PROMPT)
            after = memory(pid)
            k = 2 if live[2] is not None else 1
            return {**extra, "open delta KiB": live[k] - before[k], "cancel delta KiB": after[k] - before[k]}
        if mode in ("middle", "wide"):
            # Verify the inserted bytes before the inverse operation can mask an error.
            frame = step(b"\x0c", expected)
            # Drain cursor restoration even when the PTY splits the redraw.
            if bash:
                restore = b"\x08" * right if right == 3 else b"\r" + b"\x1b[C" * (column + 12)
            else:
                restore = f"\r\x1b[{column+12}C".encode()
            read_until(fd, restore, initial=frame)
            start = time.perf_counter_ns()
            erased = 0
            for i in reversed(range(12)):
                data = step(b"\x7f", b"\x1b[")
                finish = b"\x1b[1P" if bash else b"\x1b[P" if data.startswith(b"\x08") else f"\r\x1b[{column+i}C".encode()
                erased += len(read_until(fd, finish, initial=data))
            extra[mode + " erase ms"] = (time.perf_counter_ns() - start) / 1e6
            extra[mode + " erase bytes"] = erased
            expected = b"x" * left + suffix
        else:
            step(b"\r", PROMPT + b" save pick token-000")
        step(b"\r", b"\x1b[?2004h")
        assert result.read_bytes() == expected
        return {**extra, mode + " ms": elapsed, mode + " bytes": size}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", nargs="+", type=Path)
    parser.add_argument("--runs", type=int, default=31)
    parser.add_argument("--entries", type=int, default=100000)
    parser.add_argument("--bash", type=Path, help="GNU Bash reference for middle insertion")
    args = parser.parse_args()
    bash = args.bash.resolve() if args.bash else None
    if args.entries < 32:
        parser.error("at least 32 entries required")
    shells = [s.resolve() for s in args.shell]
    with tempfile.TemporaryDirectory() as d:
        home = Path(d)
        (home / "rc").write_text("PS1='tonari$ '\nTONARI_SYNTAX_HIGHLIGHT=0\nHISTCONTROL=ignorespace\n"
                                 'save() { printf %s "$1" >selected; }\n')
        journal = home / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        for mode in ("middle", "wide", "open", "move", "refine", "memory"):
            with journal.open("w") as f:
                for i in reversed(range(args.entries)):
                    f.write(f"1\t9\t0\t/\t save pick token-{i:03}\n")
            group = shells + [bash] if bash and mode in ("middle", "wide") else shells
            measure(group, args.runs, lambda sh: sample(sh, home, journal, mode, sh == bash))


if __name__ == "__main__":
    main()

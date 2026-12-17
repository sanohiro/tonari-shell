"""Interleave performance-plan trials and verify the observable result."""
import argparse
import os
from pathlib import Path
import statistics
import tempfile
import time

from bench_history import PROMPT, read_until, terminal
from bench_scripts import sample


def scripts(home):
    (home / "defs").write_text("f() {\n  local x=" + "x" * 512 + "\n  echo ok\n}\n")
    yield "source", "for ((i=0;i<2000;i++)); do . ./defs; done; f", b"ok\n"
    yield "fields", ("set -- " + "a 1 " * 256 +
                     '; for ((i=0;i<500;i++)); do printf -v s "%s:%04d," "$@"; done; echo "${#s}"'), b"1792\n"
    for n in (2, 4, 8):
        fmt = "%04d," * n
        yield f"fixed-{n}", ("set -- " + "1 " * 512 +
                             f'; for ((i=0;i<500;i++)); do printf -v s "{fmt}" "$@"; done; echo "$s"'), (
                                 b"0001," * 512 + b"\n")
    yield "single", ('for ((i=0;i<30000;i++)); do printf -v s "%s:%04d" a 1; done; echo "$s"'), b"a:0001\n"
    yield "fallback", ("printf -v a '%131072s' x; b=b; for ((i=0;i<128;i++)); do "
                       'if [[ $i == 4 ]]; then unset b; fi; : "$a" "$b"; done; echo ok'), b"ok\n"
    yield "parameters", ('a=one; b=two; for ((i=0;i<50000;i++)); do '
                         'printf -v s "%s:%s" "$a" "$b"; done; echo "$s"'), b"one:two\n"


def recall(binary, home, size, suffix):
    journal = home / ".local/state/tonari/history"
    journal.parent.mkdir(parents=True, exist_ok=True)
    query = "a" * (size // 2) + "b"
    miss = "a" * size + suffix
    journal.write_text(f"1\t1\t0\t{home}\tother {query}WIN\n1\t1\t0\t{home}\tother {miss}\n")
    (home / "rc").write_text("PS1='tonari$ '\n" 'take(){ printf %s "$1" >result; }\n')
    (home / "result").unlink(missing_ok=True)
    with terminal(binary, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        os.write(fd, b"\x1b[200~take " + query.encode() + b"\x1b[201~")
        read_until(fd, b"ab")
        start = time.perf_counter_ns()
        os.write(fd, b"\x1b[1;3A")
        read_until(fd, b"bWIN")
        elapsed = (time.perf_counter_ns() - start) / 1e6
        os.write(fd, b"\r")
        read_until(fd, b"\x1b[?2004h")
        if (home / "result").read_text() != query + "WIN":
            raise ValueError("incorrect history word")
        return elapsed


def page(binary, home):
    with terminal(binary, home, home, home / "rc", prompt=PROMPT) as fd:
        os.write(fd, b": item-")
        read_until(fd, b": item-")
        start = time.perf_counter_ns()
        os.write(fd, b"\x1b?")
        output = read_until(fd, b"--More--")
        elapsed = (time.perf_counter_ns() - start) / 1e6
        if b"item-00000*" not in output:
            raise ValueError(output[:250])
        os.write(fd, b"qZ")
        read_until(fd, b"item-Z")
        return elapsed


def move_selection(binary, home, steps, suffix=0):
    (home / "selection").unlink(missing_ok=True)
    with terminal(binary, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        os.write(fd, b"\x14\t\t" if suffix else b"save item-\t\t")
        # Wait through the final cursor restore so a split read cannot
        # charge part of the previous frame to this movement.
        end = b"\x1b[20A\r\x1b[20C" if suffix else b"\x1b[9A\r\x1b[21C"
        read_until(fd, end, initial=read_until(fd, b"[1/64]"))
        size = 0
        start = time.perf_counter_ns()
        for i in range(steps):
            rank = i % 14
            rank = 2 + rank if rank < 7 else 14 - rank
            os.write(fd, b"\t" if i % 14 < 7 else b"\x1b[Z")
            frame = read_until(fd, f"[{rank}/64]".encode())
            size += len(read_until(fd, end, initial=frame))
        elapsed = (time.perf_counter_ns() - start) / 1e6
        os.write(fd, b"\r\r")
        read_until(fd, b"\x1b[?2004h")
        expected = f"<item-{rank - 1:02}>"
        if suffix:
            expected += "<" + "x" * (suffix - 1) + ">"
        if (home / "selection").read_text() != expected:
            raise ValueError("incorrect selection after moving")
        return elapsed, size


def traverse(binary, home, count, reverse):
    (home / "selection").unlink(missing_ok=True)
    with terminal(binary, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        os.write(fd, b"save d\t")
        read_until(fd, b"Tab select")
        os.write(fd, b"\x1b[Z" if reverse else b"\t")
        start, step, key = (count, -32, b"\x1b[5~") if reverse else (1, 32, b"\x1b[6~")
        read_until(fd, f"[{start}/{count}]".encode())
        begin = time.perf_counter_ns()
        for index in range(start + step, 0 if reverse else count, step):
            os.write(fd, key)
            read_until(fd, f"[{index}/{count}]".encode())
        elapsed = (time.perf_counter_ns() - begin) / 1e6
        os.write(fd, b"\rX\r")
        read_until(fd, b"\x1b[?2004h")
        if (home / "selection").read_text() != f"d{index - 1:05}X":
            raise ValueError("incorrect directory selection")
        return elapsed


def slash_filter(binary, home, nosort):
    (home / "selection").unlink(missing_ok=True)
    with terminal(binary, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        os.write(fd, b"save d\t")
        read_until(fd, b"Tab select")
        os.write(fd, b"\x13")
        read_until(fd, b"filter> ")
        start = time.perf_counter_ns()
        os.write(fd, b"/")
        read_until(fd, b"filter> /" if nosort else b"(no matches)")
        elapsed = (time.perf_counter_ns() - start) / 1e6
        if not nosort:
            os.write(fd, b"\x7f")
            read_until(fd, b"] filter> ")
        os.write(fd, b"\rX\r")
        read_until(fd, b"\x1b[?2004h")
        expected = "d00000/X" if nosort else "d00000X"
        if (home / "selection").read_text() != expected:
            raise ValueError("incorrect filtered selection")
        return elapsed


def compare(name, shells, runs, measure):
    points = {s: [] for s in shells}
    for _ in range(runs):
        for shell in shells:
            points[shell].append(measure(shell))
        shells = shells[1:] + shells[:1]
    for shell, values in points.items():
        print(name, shell.name, "median/min/max ms",
              *(round(f(values), 3) for f in (statistics.median, min, max)), flush=True)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("shell", nargs="+", type=Path)
    p.add_argument("--runs", type=int, default=11)
    mode = p.add_mutually_exclusive_group()
    mode.add_argument("--move", action="store_true", help="Tab and Shift-Tab on one page")
    mode.add_argument("--recall", action="store_true", help="Alt-Up across long similar history words")
    mode.add_argument("--page", action="store_true", help="Tonari only")
    mode.add_argument("--traverse", type=int, help="Tonari only, directory count divisible by 32")
    p.add_argument("--suffix", type=int, choices=(0, 1024, 2048, 4096), default=0,
                   help="bytes after the cursor for --move")
    args = p.parse_args()
    shells = [s.resolve() for s in args.shell]
    with tempfile.TemporaryDirectory() as temp:
        home = Path(temp)
        if args.move:
            choices = " ".join(f"item-{i:02}" for i in range(64))
            (home / "rc").write_text("PS1='tonari$ '\n" 'save() { printf "<%s>" "$@" >selection; }\n'
                                     f"complete -W '{choices}' save\n")
            if args.suffix:
                with (home / "rc").open("a") as rc:
                    rc.write("seed(){ READLINE_LINE='save item- " + "x" * (args.suffix - 1) +
                             "'; READLINE_POINT=10; }\nbind -x '\"\\C-t\":seed'\n")
            for steps in (14, 28, 56):
                sizes = {s: [] for s in shells}

                def sample_move(shell):
                    ms, size = move_selection(shell, home, steps, args.suffix)
                    sizes[shell].append(size)
                    return ms

                compare(f"move {steps}", shells, args.runs, sample_move)
                for shell, amounts in sizes.items():
                    print(shell.name, "median bytes per move", round(statistics.median(amounts) / steps, 1))
            return
        if args.recall:
            for size in (4096, 8192, 16384):
                for suffix in ("x", "é"):
                    compare(f"recall {size} {suffix}", shells, args.runs,
                            lambda s: recall(s, home, size, suffix))
            return
        if args.traverse is not None:
            count = args.traverse
            if not 64 <= count <= 99968 or count % 32:
                p.error("use a multiple of 32 between 64 and 99968")
            for i in range(count):
                (home / f"d{i:05}").mkdir()
            setup = ("PS1='tonari$ '\n" 'save() { printf %s "$1" >selection; }\n')
            (home / "rc").write_text(setup + '_dirs() { COMPREPLY=(d*/); }\n'
                                     'complete -o nosort -o filenames -F _dirs save\n')
            compare("nosort slash", shells, args.runs, lambda s: slash_filter(s, home, True))
            (home / "rc").write_text(setup + "bind 'set mark-directories off'\n"
                                     '_dirs() { COMPREPLY=(d*); }\ncomplete -o filenames -F _dirs save\n')
            compare("unmarked slash", shells, args.runs, lambda s: slash_filter(s, home, False))
            for reverse in (True, False):
                compare("reverse" if reverse else "forward", shells, args.runs,
                        lambda s: traverse(s, home, count, reverse))
            return
        if args.page:
            (home / "rc").write_text("PS1='tonari$ '\nbind 'set completion-query-items 0'\n"
                                     "bind 'set page-completions on'\n")
            for i in range(10000):
                (home / f"item-{i:05}").touch(mode=0o755)
            compare("page", shells, args.runs, lambda s: page(s, home))
            return
        env = dict(HOME=temp, PATH="/usr/bin:/bin", LC_ALL="C")
        for name, script, expected in scripts(home):
            path = home / name
            path.write_text(script + "\n")
            compare(name, shells, args.runs, lambda s: sample(s, path, expected, env, True, sourced=True))


if __name__ == "__main__":
    main()

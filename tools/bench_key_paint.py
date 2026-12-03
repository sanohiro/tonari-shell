"""Time real key input to a printed glyph and its syntax color on private PTYs."""
import argparse
from collections import defaultdict
from contextlib import contextmanager
import fcntl
import math
import os
from pathlib import Path
import pty
import re
import select
import signal
import statistics
import struct
import tempfile
import termios
import time

from bench_editor_input import visible
from bench_io import read_until

PROMPT = b"READY> "
BASH_RC = """PS1='READY> '
HISTFILE=/dev/null
Q=value
base_a() { :; }
base_j() { save command "$@"; }
save() { printf '%s\\0' "$#" "$@" >result; printf '\\036'; }
"""
FISH_RC = """function fish_prompt; printf 'READY> '; end
function fish_right_prompt; end
set -g fish_greeting
set -g Q value
set -g fish_color_command green
set -g fish_color_error red
set -g fish_color_quote yellow
set -g fish_color_operator cyan
function base_a; end
function base_j; save command $argv; end
function save; printf '%s\\0' (count $argv) $argv >result; printf '\\036'; end
"""


def chunk(fd, deadline):
    left = deadline - time.monotonic()
    if left <= 0 or not select.select([fd], [], [], left)[0]:
        raise TimeoutError("waiting for terminal output")
    data = os.read(fd, 65536)
    if not data:
        raise EOFError("terminal closed")
    return data


@contextmanager
def session(shell, variant, home):
    pid, fd = pty.fork()
    if pid == 0:
        try:
            os.chdir(home)
            fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 120, 0, 0))
            if variant == "fish":
                args = ["--no-config", "--private", "-i", "-C", FISH_RC]
            else:
                args = ["--noprofile", "--rcfile", str(home / "rc"), "-i"]
            env = dict(HOME=str(home), TERM="xterm-256color", PATH="/usr/bin:/bin",
                       INPUTRC="/dev/null", LC_ALL="en_US.UTF-8" if os.uname().sysname == "Darwin" else "C.UTF-8")
            if variant == "Tonari-off":
                env["TONARI_SYNTAX_HIGHLIGHT"] = "0"
            os.execve(shell, [shell, *args], env)
        finally:
            os._exit(125)
    try:
        # Answer fish's device-attributes and cursor queries before measuring.
        deadline = time.monotonic() + 5
        seen = b""
        while PROMPT not in seen:
            data = chunk(fd, deadline)
            previous = len(seen)
            seen += data
            for query, reply in [(b"\x1b[6n", b"\x1b[1;1R"), (b"\x1b[0c", b"\x1b[?1;2c")]:
                if query in seen[max(0, previous - len(query) + 1):]:
                    os.write(fd, reply)
        while termios.tcgetattr(fd)[3] & termios.ICANON:
            if time.monotonic() >= deadline:
                raise TimeoutError("editor did not enter character-at-a-time input mode")
            time.sleep(.001)
        yield fd
    finally:
        os.kill(pid, signal.SIGKILL)
        os.close(fd)
        os.waitpid(pid, 0)


# A title, device-control string or CSI parameter isn't a printed glyph.
# Match unterminated control strings too: the next read may finish the string.
CONTROL_STRING = re.compile(rb"\x1b(?:\]|P).*?(?:\x07|\x1b\\|\Z)", re.S)
CSI = re.compile(rb"\x1b\[[0-?]*[ -/]*[@-~]")


def paint(fd, key, color):
    # These printable sentinels occur in neither the prefix nor terminal controls.
    # A repaint may echo a glyph before applying its final lexical color.
    styled = re.compile(rb"\x1b\[(?:0;)?" + color + rb"m[^\x1b\r\n]*" + re.escape(key)) if color else None
    output = bytearray()
    first = None
    deadline = time.monotonic() + 3
    start = time.perf_counter_ns()
    os.write(fd, key)
    while True:
        try:
            data = chunk(fd, deadline)
        except TimeoutError as exc:
            raise TimeoutError(f"key {key!r}, color {color!r}, tail {bytes(output[-180:])!r}") from exc
        elapsed = (time.perf_counter_ns() - start) / 1e6
        output.extend(data)
        if key not in output:
            continue
        printable = CONTROL_STRING.sub(b"", output)
        if first is None and key in CSI.sub(b"", printable):
            first = elapsed
        if first is not None and (styled is None or styled.search(printable)):
            return first, elapsed


def sample(shell, variant, home, prefix, keys, color, close, expected, redraw=False):
    result = home / "result"
    result.unlink(missing_ok=True)
    with session(shell, variant, home) as fd:
        # Ordinary typing leaves no active paste selection in Bash Readline.
        # The final "_" or "$" is unique in the prepared input. Drain output
        # while writing long UTF-8 drafts so neither end can block on the PTY.
        visible(fd, prefix, marker=prefix[-1:])
        settle_limit = time.monotonic() + 3
        while select.select([fd], [], [], .015)[0]:
            if time.monotonic() >= settle_limit:
                raise TimeoutError("prepared input continued redrawing")
            os.read(fd, 65536)
        has_color = color and variant in ("Tonari", "Previous", "fish")
        if redraw:
            start = time.perf_counter_ns()
            os.write(fd, b"\x0c")
            frame = read_until(fd, b"@")
            points = [((time.perf_counter_ns() - start) / 1e6, frame.index(b"@") + 1)]
        else:
            points = [paint(fd, char.encode(), color if has_color else None) for char in keys]
        os.write(fd, close + b"\r")
        read_until(fd, b"\x1e")
        actual = result.read_bytes()
        wanted = b"1\0" + expected + b"\0"
        if actual != wanted:
            mismatch = next((i for i, (a, b) in enumerate(zip(actual, wanted)) if a != b), min(len(actual), len(wanted)))
            raise AssertionError(f"{variant} submitted {len(actual)} bytes, expected {len(wanted)}, first difference at {mismatch}")
        return points


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tonari", type=Path)
    parser.add_argument("--previous", type=Path, help="previous highlighting-enabled release")
    parser.add_argument("--fish", type=Path)
    parser.add_argument("--bash", type=Path)
    parser.add_argument("--redraw", action="store_true", help="time Ctrl-L and count PTY bytes through the final glyph")
    parser.add_argument("--case", action="append", help="measure cases whose names contain this text")
    parser.add_argument("--runs", type=int, default=51)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error("expected positive runs")
    variants = [("Tonari", args.tonari.resolve()), ("Tonari-off", args.tonari.resolve())]
    if args.previous:
        variants.append(("Previous", args.previous.resolve()))
    if args.fish:
        variants.append(("fish", args.fish.resolve()))
    if args.bash:
        variants.append(("Bash", args.bash.resolve()))
    cases = [
        ("plain ASCII", b"save base_", "j", None, b"", b"base_j"),
        ("quoted ASCII", b"save 'base_", "j", b"33", b"'", b"base_j"),
        ("command becomes valid", b"base_", "j", b"32", b"", b"command"),
        ("variable start", b'save "$', "Q", b"36", b'"', b"value"),
        ("Japanese commit", b"save 'base_", "猫", b"33", b"'", "base_猫".encode()),
        ("consecutive quoted keys", b"save 'base_", "jkwz", b"33", b"'", b"base_jkwz"),
    ]
    for count in (256, 512, 1024):
        prefix = "日本".encode() * count + b"base_"
        cases.append((f"{len(prefix)}B Japanese prefix", b"save '" + prefix, "猫", b"33", b"'", prefix + "猫".encode()))
    for count in (128, 512, 2048):
        prefix = b"$Q," * count + b"base_"
        cases.append((f"{count} colored variables", b'save "' + prefix, "猫", b"33", b'"',
                      b"value," * count + "base_猫".encode()))
    if args.redraw:
        cases = []
        for count in (1, 8, 128):
            text = b"branch=$Q/path=$Q " * count
            cases.append((f"redraw {count} status fields", b'save "' + text + b"@", "", None,
                          b'"', text.replace(b"$Q", b"value") + b"@"))
    if args.case:
        cases = [case for case in cases if any(part in case[0] for part in args.case)]
        if not cases:
            parser.error("no matching paint case")
    with tempfile.TemporaryDirectory() as directory:
        home = Path(directory)
        (home / "rc").write_text(BASH_RC)
        columns = ("Ctrl-L to last glyph p50/p95/max ms | bytes to last glyph p50/p95/max"
                   if args.redraw else "first glyph p50/p95/max ms | styled glyph p50/p95/max ms")
        print("case | shell | samples | " + columns, flush=True)
        for name, prefix, keys, color, close, expected in cases:
            samples = defaultdict(list)
            for i in range(args.runs + 3):
                turn = i % len(variants)
                for variant, shell in variants[turn:] + variants[:turn]:
                    points = sample(shell, variant, home, prefix, keys, color, close, expected, args.redraw)
                    if i >= 3:
                        samples[variant].extend(points)
            for variant, points in samples.items():
                metrics = []
                for axis in zip(*points):
                    ordered = sorted(axis)
                    metrics.append(f"{statistics.median(ordered):.3f}/{ordered[math.ceil(.95*len(ordered))-1]:.3f}/{max(ordered):.3f}")
                if not args.redraw and (not color or variant not in ("Tonari", "Previous", "fish")):
                    metrics[1] = "—"
                print(name, variant, len(points), *metrics, sep=" | ", flush=True)


if __name__ == "__main__":
    main()

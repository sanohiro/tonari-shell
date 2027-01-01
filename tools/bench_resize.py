"""Interleave key echo and resize-to-visible PTY measurements on release builds."""
import fcntl
import os
import select
import statistics
import struct
import sys
import tempfile
import termios
import time
from pathlib import Path

from bench_history import PROMPT, terminal, read_until


def sample(shell, home):
    def resize(width):
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 24, width, 0, 0))

    def settle():
        size = 0
        while select.select([fd], [], [], 0.002)[0]:
            size += len(os.read(fd, 4096))
        return size

    with terminal(shell, home, "/bin", home / "rc", prompt=PROMPT) as fd:
        resize(80)
        settle()
        os.write(fd, b"echo ")
        read_until(fd, b"echo ")
        settle()
        keys = b"0123456789 abcdefghij ABCDEFGHIJ klmnopqrst"
        size = 0
        start = time.perf_counter_ns()
        for key in keys:
            char = bytes([key])
            os.write(fd, char)
            size += len(read_until(fd, char))
        typing = (time.perf_counter_ns() - start) / 1000 / len(keys)
        size += settle()
        waits, sizes = [], []
        for width in (50, 30, 50, 80, 37, 100) * 3:
            start = time.perf_counter_ns()
            resize(width)
            frame = read_until(fd, b"rst")
            waits.append((time.perf_counter_ns() - start) / 1000)
            sizes.append(len(frame) + settle())
        return typing, size, statistics.median(waits), sum(sizes) / 3


if __name__ == "__main__":
    shells = [Path(arg).resolve() for arg in sys.argv[1:]]
    results = {shell: [] for shell in shells}
    with tempfile.TemporaryDirectory() as directory:
        home = Path(directory)
        (home / "rc").write_text("TERM_PROGRAM=bcon; HISTFILE=/dev/null; TONARI_SYNTAX_HIGHLIGHT=0\n")
        for _ in range(48):
            for shell in shells:
                results[shell].append(sample(shell, home))
            shells.append(shells.pop(0))
    print("median [min,max]: us/key, typing bytes, us/resize, bytes/6 resizes")
    for shell, rows in results.items():
        print(shell, *(f"{statistics.median(v):.2f} [{min(v):.2f},{max(v):.2f}]" for v in zip(*rows)))

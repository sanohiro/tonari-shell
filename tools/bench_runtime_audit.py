"""Compare Linux prefix recall and anchored replacement on local release binaries."""

import fcntl
import os
from pathlib import Path
import pty
import select
import statistics
import struct
import subprocess
import sys
import tempfile
import termios
import time


def until(fd, marker):
    data = bytearray()
    while select.select([fd], [], [], 10)[0]:
        start = max(0, len(data) - len(marker))
        chunk = os.read(fd, 65536)
        if not chunk:
            break
        data.extend(chunk)
        if data.find(marker, start) >= 0:
            return
    raise RuntimeError((marker, data[-100:]))


def rss(pid):
    status = Path(f"/proc/{pid}/status").read_text()
    return int(status.split("VmRSS:")[1].split()[0])


def recall(shell, home, count):
    pid, fd = pty.fork()
    if not pid:
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        os.chdir(home)
        os.execve(shell, [shell, "--norc", "-i"],
                  dict(HISTSIZE="5000", INPUTRC="/dev/null", HOME=home, TERM="xterm",
                       HISTFILE="/dev/null", PS1="P> ", PATH="/bin:/usr/bin"))
    try:
        until(fd, b"P> ")
        os.write(fd, b"history -r hist; echo rea''dy\r")
        until(fd, b"ready\r\n")
        os.write(fd, b"v=h\x1b[A")
        until(fd, f"h{count - 1:05d}".encode())
        before = rss(pid)
        keys = b"\x1b[A" * (count - 1) + b"\x01"
        start = time.monotonic_ns()
        if os.write(fd, keys) != len(keys):
            raise RuntimeError("short PTY write")
        until(fd, b"h00000")
        elapsed = (time.monotonic_ns() - start) / 1e6
        growth = rss(pid) - before
        os.write(fd, b"\recho ok=$v\r")
        until(fd, b"ok=h00000")
        os.write(fd, b"exit\r")
        _, status = os.waitpid(pid, 0)
        pid = None
        if status:
            raise RuntimeError(f"unexpected exit status {status}")
        return elapsed, growth
    finally:
        os.close(fd)
        if pid is not None:
            os.waitpid(pid, 0)


def replace(shell, shape, n):
    if shape == "miss":
        source = "s=a" + "日" * n + "x; p='" + "?" * (n - 1) + "a'; "
        source += "for i in {1..4}; do y=${s/%$p/Y}; done; echo ${#y}"
        expected = f"{n + 2}\n"
    else:
        char = "日" if shape == "hit" else "a"
        source = "s=" + char + "x" + char * (n * 8) + "; "
        source += "for i in {1..400}; do y=${s/#?x/Y}; done; echo ${#y} ${y:0:2}"
        expected = f"{n * 8 + 1} Y{char}\n"
    start = time.monotonic_ns()
    result = subprocess.run([shell, "-c", source], capture_output=True, timeout=10, check=True)
    elapsed = (time.monotonic_ns() - start) / 1e6
    assert (result.stdout, result.stderr) == (expected.encode(), b""), result
    return elapsed, 0


def measure(shells, label, operation, *args):
    samples = {shell: [] for shell in shells}
    for run in range(7):
        offset = run % len(shells)
        for shell in shells[offset:] + shells[:offset]:
            samples[shell].append(operation(shell, *args))
    for shell, values in samples.items():
        times, growth = zip(*values)
        print(label, shell, *(round(t, 3) for t in
              (min(times), statistics.median(times), max(times))), statistics.median(growth),
              flush=True)


if __name__ == "__main__":
    if len(sys.argv) < 4:
        sys.exit("usage: bench_runtime_audit.py OLD NEW [MORE_TONARI ...] BASH")
    binaries = [os.path.abspath(name) for name in sys.argv[1:]]
    print("case binary min_ms median_ms max_ms recall_delta_KiB")
    # Bash's default Up binding does not perform prefix recall.
    with tempfile.TemporaryDirectory() as directory:
        for size in (500, 1000, 2000):
            with open(Path(directory) / "hist", "w") as history:
                history.writelines(f"v=h{i:05d}" + "a" * 1000 + "\n" for i in range(size))
            measure(binaries[:-1], f"recall-{size}", recall, directory, size)
    for size in (512, 1024, 2048):
        for case in ("miss", "hit", "plain"):
            measure(binaries, f"{case}-{size}", replace, case, size)

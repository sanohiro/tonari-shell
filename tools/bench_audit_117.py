"""Compare local release builds and GNU Bash on the issue 117 regression inputs."""

import os
import pty
import select
import signal
import statistics
import subprocess
import sys
import tempfile
import time

ENV = dict(PATH="/usr/bin:/bin", LC_ALL="C", f="/dev/null")
CASES = {
    "padded": ('set -- {-005000..004999}; echo "$# $1 ${10000}"', b"10000 -005000 0004999\n"),
    "wide": ("set -- {" + "0" * 65536 + '..1}; echo "$# ${#1} ${#2}"', b"2 65536 65536\n"),
    "indirect": ('set -u; declare v; for ((i=0;i<1000;i++)); do : "${!v-x}"; done; echo "${!v-x}"', b"x\n"),
    "redirect": ('for ((i=0;i<1000;i++)); do { :; } <"$f"; done; echo "$?"', b"0\n"),
}


FOLLOW_UP = {
    "help": ("for ((i=0;i<4000;i++)); do help -s while; done",
             b"while: while COMMANDS; do COMMANDS-2; done\n" * 4000),
    "declare": ('for ((i=0;i<2000;i++)); do declare l={a,b}; done; echo "$l"', b"b\n"),
    "brace": ("a=ok; for ((i=0;i<2000;i++)); do : {x,$}a; done; echo {x,$}a", b"xa ok\n"),
    "condition": ('for ((i=0;i<2000;i++)); do x=${| REPLY=ok; } || exit; done; echo "$x"', b"ok\n"),
    "startup": (":", b""),
}


def receive(fd, marker):
    data = bytearray()
    deadline = time.monotonic() + 3
    while marker not in data:
        left = deadline - time.monotonic()
        if left <= 0 or not select.select([fd], [], [], left)[0]:
            raise TimeoutError(marker, data[-200:])
        chunk = os.read(fd, 4096)
        if not chunk:
            raise EOFError(marker)
        data.extend(chunk)


def pasted_status(shell, history):
    with tempfile.TemporaryDirectory() as home:
        pid, fd = pty.fork()
        if pid == 0:
            try:
                env = dict(ENV, HOME=home, HISTFILE="/dev/null", PS1="T> ", TERM="xterm-256color")
                os.execve(shell, [shell, "--noprofile", "--norc", "-i"], env)
            finally:
                os._exit(125)
        try:
            receive(fd, b"T> ")
            body = b"echo one\necho CODE''=!$" if history else b"/bin/sh -c 'exit 130'\necho CODE''=$?"
            os.write(fd, b"\x1b[200~" + body + b"\x1b[201~")
            receive(fd, b"CODE")
            start = time.monotonic_ns()
            os.write(fd, b"\r")
            receive(fd, b"CODE=one\r\n" if history else b"CODE=130\r\n")
            return time.monotonic_ns() - start
        finally:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)
            os.close(fd)


def measure(shell, case):
    if case in ("paste", "history"):
        return pasted_status(shell, case == "history")
    code, expected = (FOLLOW_UP if case in FOLLOW_UP else CASES)[case]
    start = time.monotonic_ns()
    result = subprocess.run([shell, "-c", code], env=ENV, capture_output=True, check=True)
    elapsed = time.monotonic_ns() - start
    if result.stdout != expected or result.stderr:
        raise ValueError(result)
    return elapsed


def main(shells):
    follow_up = shells[:1] == ["--follow-up"]
    if follow_up:
        shells = shells[1:]
    if not shells:
        raise SystemExit("Pass executable paths for the candidates and reference Bash")
    cases = [*FOLLOW_UP, "history"] if follow_up else [*CASES, "paste"]
    for case in cases:
        samples = {shell: [] for shell in shells}
        for i in range(-3, 21):
            offset = i % len(shells)
            for shell in shells[offset:] + shells[:offset]:
                elapsed = measure(shell, case)
                if i >= 0:
                    samples[shell].append(elapsed / 1e6)
        for shell, values in samples.items():
            print(case, shell, f"{statistics.median(values):.3f} ms ({min(values):.3f}–{max(values):.3f})")


if __name__ == "__main__":
    main(sys.argv[1:])

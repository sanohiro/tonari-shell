"""Measure two consecutive interactive replays and check visible and saved history."""

import argparse
import os
import statistics
import tempfile
import time
from pathlib import Path

from bench_history import NEW_PROMPT, PROMPT, read_until, terminal


def fixture(case):
    config = "PS1='tonari$ '; PS2='cont> '; HISTCONTROL=ignorespace; HISTSIZE=20000; HISTFILESIZE=20000\n"
    if case == "range":
        return config, b"fc -e : 1 2\r", ["echo a", "echo b"]
    config += "shopt -u cmdhist\n"
    if case == "replace":
        return (config, b"if true; then\rhistory -d -1; history -s replacement\rfi\r",
                ["if true; then", "replacement"])
    lines = ["{"] + [f": {i}" for i in range(case - 2)] + ["}"]
    config += "ed(){ printf '%s\\n' '" + "\n".join(lines) + "' > \"$1\"; }\n"
    return config, b"fc -e ed\r", lines


def sample(shell, home, command, expected, bash):
    journal = home / ".local/state/tonari/history"
    journal.unlink(missing_ok=True)
    marker = b"\x1b[?2004h" + PROMPT if bash else NEW_PROMPT
    with terminal(shell, home, "/usr/bin:/bin", home / "rc", prompt=PROMPT) as fd:
        def send(keys):
            os.write(fd, keys)
            read_until(fd, marker)

        send(b"echo a\r")
        send(b"echo b\r")
        start = time.perf_counter_ns()
        send(command)
        middle = time.perf_counter_ns()
        send(command)
        end = time.perf_counter_ns()
        os.write(fd, b" history >out; echo DON''E\r")
        read_until(fd, b"DONE\r\n")
        want = ["echo a", "echo b"] + expected * 2
        if (home / "out").read_text().splitlines() != [f"{i:5}  {s}" for i, s in enumerate(want, 1)]:
            raise ValueError(f"{shell} unexpected history for {command!r}")
        if not bash and [s.split("\t")[-1] for s in journal.read_text().splitlines()] != want:
            raise ValueError(f"{shell} unexpected journal for {command!r}")
        return (middle - start) / 1e6, (end - middle) / 1e6


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shells", type=Path, nargs="+")
    parser.add_argument("--bash", type=Path)
    args = parser.parse_args()
    shells = [s.resolve() for s in args.shells]
    bash = args.bash.resolve() if args.bash else None
    if bash:
        shells.append(bash)
    print("case shell first_ms[min median max] repeat_ms[min median max]")
    for case in ("range", "replace", 128, 512, 1024, 2048):
        config, command, expected = fixture(case)
        with tempfile.TemporaryDirectory() as directory:
            home = Path(directory)
            (home / "rc").write_text(config)
            samples = {s: [] for s in shells}
            runs = 11 if isinstance(case, str) else 5
            for i in range(runs + 2):
                for shell in shells:
                    result = sample(shell, home, command, expected, shell == bash)
                    if i >= 2:
                        samples[shell].append(result)
                shells = shells[1:] + shells[:1]
            for shell, values in samples.items():
                print(case, shell.name, [[round(f(col), 3) for f in (min, statistics.median, max)]
                                         for col in zip(*values)], flush=True)


if __name__ == "__main__":
    main()

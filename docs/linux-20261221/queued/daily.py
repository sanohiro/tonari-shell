"""Time a complete terminal interaction. Run with PYTHONPATH=tools."""
import os
from pathlib import Path
import statistics
import sys
import tempfile
import time

from bench import PROMPT, first_prompt
from bench_io import read_until


def daily(fd):

    def send(keys, marker):
        start = time.perf_counter_ns()
        os.write(fd, keys)
        data = read_until(fd, marker, timeout=3)
        return ((time.perf_counter_ns() - start) / 1000, data.split(marker, 1)[1])
    start = time.perf_counter_ns()
    key, _ = send(b'e', b'e')
    send(b'cho files/report-', b'report-')
    tabstart = time.perf_counter_ns()
    tab, _ = send(b'\t', b'final.csv ')
    enter, rest = send(b'\r', b'files/report-final.csv\r\n')
    stop = time.perf_counter_ns()
    read_until(fd, PROMPT, rest)
    upstart = time.perf_counter_ns()
    up, _ = send(b'\x1b[A', b'report-final.csv')
    send(b'\r', b'files/report-final.csv\r\n')
    return (key, tab, enter, up, (stop - tabstart) / 1000, (stop - start) / 1000, (time.perf_counter_ns() - upstart) / 1000)


with tempfile.TemporaryDirectory() as tmp:
    os.chdir(tmp)
    folder = Path('files')
    folder.mkdir()
    for i in range(999):
        (folder / f'report{i}').touch()
    (folder / 'report-final.csv').touch()
    env = dict(HOME=tmp, LC_ALL='C', PATH='/usr/bin:/bin', TERM='xterm-256color', PS1=PROMPT.decode(), INPUTRC='/dev/null', HISTFILE='/dev/null')
    shells = sys.argv[1:]
    times = {s: [] for s in shells}
    for i in range(-12, 360):
        j = i % len(shells)
        for s in shells[j:] + shells[:j]:
            _, p, actions = first_prompt([s, '--noprofile', '--norc', '-il'], env, after_prompt=daily)
            if i >= 0:
                times[s].append((p * 1000, *actions, p * 1000 + actions[5]))
    print('prompt key tab enter up pair input-output repeat startup-output (us)')
    for s, rows in times.items():
        print(s)
        # Rank 342 is the nearest-rank p95 of the 360 measurements.
        for q in (0.5, 0.95):
            print(q, *[round(statistics.median(v) if q == 0.5 else sorted(v)[341], 1) for v in zip(*rows)])

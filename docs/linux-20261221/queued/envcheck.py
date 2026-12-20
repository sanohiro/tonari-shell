"""Check exported values and time a sequence of prefixed launches."""
import statistics
import subprocess
import sys
import tempfile
import time


def measure(names, launches, value, home):
    exports = ' '.join(f'v{i}=hi' for i in range(names))
    source = (f'export {exports}; /bin/true; v1={value}; /bin/true; '
              + 'X=y /bin/true; ' * launches + 'X=y /usr/bin/printenv v1 X')
    env = dict(HOME=home, PATH='/usr/bin:/bin', LC_ALL='C')
    shells = sys.argv[1:]
    samples = {s: [] for s in shells}
    for i in range(-2, 11):
        j = i % len(shells)
        for shell in shells[j:] + shells[:j]:
            start = time.perf_counter_ns()
            p = subprocess.run([shell, '-c', source], capture_output=True, env=env)
            ms = (time.perf_counter_ns() - start) / 1e6
            if p.returncode or p.stderr or p.stdout != f'{value}\ny\n'.encode():
                raise ValueError((shell, p.returncode, p.stderr, p.stdout))
            if i >= 0:
                samples[shell].append(ms)
    for shell, times in samples.items():
        print(names, launches, value, shell, *(round(f(times), 3) for f in
              (min, statistics.median, max)), flush=True)


with tempfile.TemporaryDirectory() as home:
    for names in (500, 1000, 2000):
        measure(names, 80, 'hi', home)
    measure(2000, 40, 'hi', home)
    measure(2000, 80, 'ho', home)

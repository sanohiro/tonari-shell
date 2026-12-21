"""Replay fixed and dynamic question-pattern tests with the given executable paths."""
import statistics
import subprocess
import sys
import tempfile
import time


def run(shell, source, expected, home, locale):
    start = time.perf_counter_ns()
    p = subprocess.run([shell, "-c", source], capture_output=True, timeout=30,
                       env={"LC_ALL": locale, "PATH": "/usr/bin:/bin", "HOME": home})
    ms = (time.perf_counter_ns() - start) / 1e6
    if p.returncode or p.stderr or p.stdout != expected:
        raise ValueError((shell, p.returncode, p.stderr, p.stdout))
    return ms


def rotate(shells, home, name, source, expected, locale="C"):
    times = {s: [] for s in shells}
    for i in range(-2, 15):
        j = i % len(shells)
        for sh in shells[j:] + shells[:j]:
            ms = run(sh, source, expected, home, locale)
            if i >= 0:
                times[sh].append(ms)
    print(name, *(round(statistics.median(v), 3) for v in times.values()))


if __name__ == "__main__":
    shells = sys.argv[1:]
    with tempfile.TemporaryDirectory() as home:
        rotate(shells, home, "codes",
               'x=503; n=0; for ((i=0;i<30000;i++)); do case "$x" in 4??) exit 1;; 5??) ((++n));; esac; done; echo "$n"',
               b"30000\n")
        rotate(shells, home, "miss",
               'x=5030; for ((i=0;i<30000;i++)); do case "$x" in 5??) exit 1;; esac; done; echo "$i"',
               b"30000\n")
        for kind in ("fixed", "dynamic"):
            arms = " ".join(("?" + str(i) if kind == "fixed" else "$p") + ") exit 1;;"
                            for i in range(64))
            source = ("p='?q'; printf -v x '%32768s' ' '; for ((i=0;i<80;i++)); do "
                      'case "$x" in ' + arms + ' esac; done; echo "$i"')
            rotate(shells, home, kind, source, b"80\n", "C.UTF-8")

"""Rotate local release binaries and GNU Bash through printf -c workloads."""

import os
from statistics import median
import subprocess
import sys
from time import perf_counter


def measure(label, script, args=(), expected=b""):
    shells = sys.argv[1:]
    samples = {shell: [] for shell in shells}
    peaks = {shell: [] for shell in shells}
    for i in range(8):
        start = i % len(shells)
        for shell in shells[start:] + shells[:start]:
            before = perf_counter()
            proc = subprocess.run(
                [shell, "-c", script, "sh", *args],
                env={"PATH": "/usr/bin:/bin", "LC_ALL": "C.UTF-8", "HOME": "/tmp"},
                stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, check=True, timeout=10,
            )
            elapsed = (perf_counter() - before) * 1000
            if expected is not None:
                assert proc.stdout == expected, (label, shell, proc.stdout[:100])
            if i:
                samples[shell].append(elapsed)
                if expected is None:
                    peaks[shell].append(int(proc.stdout.split()[1]))
    print(label)
    for shell, times in samples.items():
        rss = f", {median(peaks[shell])} KiB" if peaks[shell] else ""
        print(f"  {shell} {median(times):.2f} [{min(times):.2f}, {max(times):.2f}] ms{rss}", flush=True)


if __name__ == "__main__":
    if not sys.argv[1:]:
        sys.exit("usage: python3 tools/bench_printf_state.py OLD NEW BASH")
    if os.path.exists("/proc/self/status"):
        for n in (256, 512, 1024):
            measure(f"warnings {n}",
                    r"""printf '%32768s\n%d' "$@" >/dev/null
test $? = 1 || exit 1
grep VmHWM /proc/$$/status; :""",
                    [s for i in range(n) for s in ("x", f"bad{i}")], None)
    for n in (2048, 4096, 8192):
        measure(f"time {n}", 'printf "$1"', ["%(" * n], b"%(" * n)
    for fmt in ("%s", "%s\\n", "%s%n"):
        measure(fmt, f"""for ((i=0;i<100;i++)); do printf '{fmt}' "$@"; done >/dev/null""",
                [s for i in range(2048) for s in (str(i), "n")])
    for call in ('-v DEST %s "$i"', "abc%n%q dest z"):
        measure(call, f"""printf -v bulk '%4194304s' x; DEST=old; dest=old
for ((i=0;i<64;i++)); do x=$(printf {call}) || exit 1; done
echo "$x:$dest:$DEST" """, expected=(b"" if call.startswith("-v") else b"abcz") + b":old:old\n")

"""Time reads within a running shell. Verify each value and the restored fd."""

import os
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter


CASES = {
    "read -u3": 'IFS= read -ru3 x 3<<<"$a"',
    "mapfile -n1": 'mapfile -tn1 x <<<"$a"',
    "read + self-dup": 'IFS= read -r x <<<"$a" 2>&2',
    "continuation": r"""IFS= read x <<<"$prefix$a" """,
    "stdin": 'IFS= read -r x <<<"$a"',
}


def workload(command, size, repeats):
    return rf"""printf -v pad '%*s' {size-2} ''
one=a$pad; two=b$pad
prefix=$'\\\n'
exec 3<<<saved
start=$EPOCHREALTIME
for ((i=0; i<{repeats}; i++)); do
    for a in "$one" "$two" "$two" "$one"; do
        {command} || exit 2
        [[ $x == "$a" ]] || exit 3
    done
done
end=$EPOCHREALTIME
read -ru3 old && [[ $old == saved ]] || exit 4
printf '%s %s\n' "$start" "$end"
"""


def measure(shells, command, size, repeats):
    script = workload(command, size, repeats)
    samples = {s: [] for s in shells}
    for i in range(6):
        j = i % len(shells)
        for shell in shells[j:] + shells[:j]:
            before = perf_counter()
            proc = subprocess.run([shell, "-c", script], capture_output=True, check=True,
                                  timeout=10, env=dict(PATH=os.defpath, LC_ALL="C"))
            elapsed = (perf_counter() - before) * 1000
            assert not proc.stderr, proc
            start, end = map(float, proc.stdout.split())
            if i:
                samples[shell].append(((end - start) * 1e6 / (4 * repeats), elapsed))
    for shell, data in samples.items():
        times, elapsed = zip(*data)
        print(f"  {shell} {median(times):.2f} [{min(times):.2f}, {max(times):.2f}] us"
              f"  {median(elapsed):.2f} ms incl startup", flush=True)


def compare_files(shells):
    """Include process launch and a callback with an EXIT trap installed."""
    with TemporaryDirectory() as tmp:
        path = os.path.join(tmp, "input")
        for n in (1024, 2048, 4096):
            with open(path, "w", encoding="ascii") as stream:
                for i in range(n):
                    stream.write(f"{i:0127d}\n")
            source = """trap : EXIT
for pass in 1 2; do
    mapfile -tc1000 -C : arr < "$1" || exit 2
    echo "${#arr[@]}:${arr[-1]}"
done"""
            expected = f"{n}:{n-1:0127d}\n".encode() * 2
            times = {shell: [] for shell in shells}
            for i in range(8):
                j = i % len(shells)
                for shell in shells[j:] + shells[:j]:
                    before = perf_counter()
                    proc = subprocess.run([shell, "-c", source, "_", path], capture_output=True,
                                          env=dict(PATH=os.defpath, LC_ALL="C"), timeout=10, check=True)
                    elapsed = (perf_counter() - before) * 1000
                    assert (proc.stdout, proc.stderr) == (expected, b""), proc
                    if i:
                        times[shell].append(elapsed)
            print(f"mapfile + EXIT: {n} lines x 2")
            for shell, data in times.items():
                print(f"  {shell} {median(data):.2f} [{min(data):.2f}, {max(data):.2f}] ms")


if __name__ == "__main__":
    for label, command in CASES.items():
        cases = [(1024, 2), (2048, 2), (4096, 1), (4096, 2), (4096, 4)]
        if label == "read -u3":
            cases.append((65536, 1))
        for size, repeat in cases:
            print(f"{label}: {size} bytes x {4 * repeat}")
            measure(sys.argv[1:], command, size, repeat)
    compare_files(sys.argv[1:])

"""Compare inherited history limits and prefixed external command launches."""

import os
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
from time import perf_counter


def cases():
    for n in (0, 256, 512, 1024):
        for mode in ("vary", "same", "warm") if n in (0, 1024) else ("vary",):
            setup = "export " + " ".join(f"K{i}=x" for i in range(n)) if n else ":"
            if mode == "warm":
                setup += "; /bin/true"
            value = "fixed" if mode == "same" else "$i"
            count = 24
            check = f"K{n-1}" if n else "PATH"
            cmd = f"""{setup}
start=$EPOCHREALTIME
for ((i=0;i<{count};i++)); do X={value} /bin/true || exit 1; done
end=$EPOCHREALTIME
echo "$start $end"
X={value} /usr/bin/printenv X {check} || exit 2
[[ ! -v X ]]"""
            expected = ["fixed" if mode == "same" else str(count), "x" if n else os.defpath]
            yield f"{mode} exports={n}", count, cmd, {}, expected
    for size in (262144, 1048576, 4194304):
        code = f"""printf -v BIG '%*s' {size} ''; export BIG
start=$EPOCHREALTIME
for ((i=0;i<24;i++)); do BIG=x /bin/true || exit 4; done
echo "$start $EPOCHREALTIME"
BIG=x /usr/bin/printenv BIG"""
        yield f"masked bytes={size}", 24, code, {}, ["x"]
    for n in (0, 1024, 4096):
        count = 500
        cmd = f"""set -o history; set +o history; history -c
start=$EPOCHREALTIME
for ((i=0;i<{count};i++)); do history -s item-$i || exit 3; done
end=$EPOCHREALTIME
echo "$start $end"
history"""
        yield f"history zeros={n}", count, cmd, {"HISTSIZE": "0"*n+"2"}, [
            str(count - 1), f"item-{count-2}", str(count), f"item-{count-1}"]


def run(shells, home):
    for label, count, code, settings, expected in cases():
        results = {sh: [] for sh in shells}
        for i in range(6):
            j = i % len(shells)
            for sh in shells[j:] + shells[:j]:
                start = perf_counter()
                proc = subprocess.run([sh, "-c", code], capture_output=True, timeout=15,
                                      env=dict(HOME=home, PATH=os.defpath, LC_ALL="C",
                                               HISTFILE="/dev/null", **settings), check=True)
                wall = (perf_counter() - start)*1000
                a, b, *values = proc.stdout.decode().split()
                assert not proc.stderr and values == expected, (sh, label, values[:10], proc.stderr[:80])
                if i:
                    results[sh].append(((float(b)-float(a))*1e6/count, wall))
        print(label)
        for sh, data in results.items():
            times, walls = zip(*data)
            print(f"  {sh} {median(times):.2f} [{min(times):.2f}, {max(times):.2f}] us"
                  f"  {median(walls):.2f} ms incl startup", flush=True)


if __name__ == "__main__":
    with TemporaryDirectory() as tmp:
        run(sys.argv[1:], tmp)

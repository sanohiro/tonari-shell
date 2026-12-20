"""Run the README's comparison on Linux. Pass six executable paths."""
import csv
import os
import statistics
import subprocess
import sys
import tempfile
import time

from bench import first_prompt

SHELLS = ("Tonari", "dash", "Bash", "ksh93", "zsh", "fish")
LOOP = 'i=0; while [ "$i" -lt 10000 ]; do i=$((i+1)); done; echo "$i"'


def main():
    paths = dict(zip(SHELLS, map(os.path.abspath, sys.argv[1:]), strict=True))
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["case", "shell", "median_ms", "p95_ms"])
    with tempfile.TemporaryDirectory() as home:
        env = dict(HOME=home, PATH="/usr/bin:/bin", LANG="C")
        prompt_env = dict(env, TERM="xterm-256color", PS1="tonari$ ")
        samples = {name: [] for name in ("Tonari", "Bash")}
        for i in range(-6, 60):
            for name in (list(samples) if i % 2 else reversed(samples)):
                argv = [paths[name], "--noprofile", "--norc", "-il"]
                _, elapsed = first_prompt(argv, prompt_env)
                if i >= 0:
                    samples[name].append(elapsed)
        for name, values in samples.items():
            writer.writerow(["login", name, f"{statistics.median(values):.3f}",
                             f"{sorted(values)[56]:.3f}"])
        for case, code, expected in [("startup", "true", b""), ("loop", LOOP, b"10000\n")]:
            names = [s for s in paths if case == "startup" or s != "fish"]
            times = {s: [] for s in names}
            for i in range(-6, 60):
                offset = i % len(names)
                for name in names[offset:] + names[:offset]:
                    flags = {"fish": ["-N"], "zsh": ["-f"]}.get(name, [])
                    start = time.perf_counter_ns()
                    run = subprocess.run([paths[name], *flags, "-c", code], cwd=home, env=env,
                                         capture_output=True, check=True)
                    elapsed = (time.perf_counter_ns() - start) / 1e6
                    if run.stdout != expected or run.stderr:
                        raise ValueError(run)
                    if i >= 0:
                        times[name].append(elapsed)
            for name, samples in times.items():
                writer.writerow([case, name, f"{statistics.median(samples):.3f}",
                                 f"{sorted(samples)[56]:.3f}"])


if __name__ == "__main__":
    main()

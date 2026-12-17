"""Compare generated case files. Pass base, candidate and reference Bash paths."""

from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time


def main(shells):
    with tempfile.TemporaryDirectory() as directory:
        path = Path(directory, "case.sh")
        for count in (750, 1500, 3000, 6000):
            arms = "".join(f'k{i})\ny=$(echo {i})\necho "$y" >/dev/null\n;;\n'
                           for i in range(count))
            for key in (0, count - 1):
                path.write_text(f'x=k{key}\ncase $x in\n{arms}esac\necho "$y"\n')
                samples = [[] for _ in shells]
                for run in range(11):
                    for j in range(len(shells)):
                        i = (run + j) % len(shells)
                        start = time.perf_counter()
                        result = subprocess.run([shells[i], "--norc", "--noprofile", path],
                                                capture_output=True, timeout=15, check=True,
                                                env={"LC_ALL": "C", "PATH": "/usr/bin:/bin"})
                        ms = 1000 * (time.perf_counter() - start)
                        if result.stdout != f"{key}\n".encode() or result.stderr:
                            raise RuntimeError(result)
                        if run >= 2:
                            samples[i].append(ms)
                print(count, key, path.stat().st_size,
                      *(f"{statistics.median(v):.2f}/{max(v):.2f}" for v in samples), flush=True)


if __name__ == "__main__":
    main(sys.argv[1:])

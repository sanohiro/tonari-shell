"""Compare the pinned ShellBench samples in both shell orders after a Bash check."""
import argparse
import csv
import os
from pathlib import Path
import runpy
import subprocess
import sys
import tempfile


CI = Path(__file__).resolve().parent / "ci"
samples = runpy.run_path(str(CI / "check-shellspec.py"))["samples"]
controller = runpy.run_path(str(CI / "time-shellspec.py"))


def witness(shell, script, env):
    run = subprocess.run([shell, "-c", script], cwd=env["HOME"], env=env,
                         capture_output=True, timeout=10)
    return run.returncode, run.stdout, run.stderr


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path, help="ShellBench checkout")
    for name in ("tonari", "zsh", "bash"):
        parser.add_argument(name, type=Path)
    args = parser.parse_args()
    source = args.source.resolve()
    shells = (args.tonari.absolute(), args.zsh.absolute(), args.bash.absolute())
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory)
        for name, shell in zip(("tonari", "zsh"), shells):
            (root / name).symlink_to(shell)
        env = dict(HOME=directory, LC_ALL="C", PATH=directory + os.pathsep + os.environ["PATH"])
        eligible = set()
        unavailable = {"null.sh: blank", "output.sh: print", "stringop2.sh: substr 2 expr"}
        for name, script in samples(source / "sample"):
            # zsh lacks declare -F. Change only the post-loop observation.
            script = script.replace("declare -F foo", "typeset -f foo")
            a, b, ref = (witness(sh, script, env) for sh in shells)
            if not ref[0] and not ref[2] and a == b == ref:
                eligible.add(name)
            elif name not in unavailable or not ref[0] or a[:2] != ref[:2] or not a[2]:
                raise ValueError(f"{name}: Tonari {a!r}, zsh {b!r}, Bash {ref!r}")
            else:
                print(f"Excluded {name}: {a!r}, {b!r}, {ref!r}", file=sys.stderr)

        if not eligible:
            raise ValueError("no comparable samples")
        results = {}
        for order in ("tonari,zsh", "zsh,tonari"):
            for path, name in controller["cases"](source, root):
                rows = results.setdefault(name, [])
                if name in eligible:
                    line = controller["measure"](source, path, name, order, env)
                    print(order, line, file=sys.stderr, flush=True)
                    values = [int(n.replace(",", "")) for n in line.rsplit(None, 2)[1:]]
                    rows.extend(values if order.startswith("tonari") else reversed(values))

        writer = csv.writer(sys.stdout, lineterminator="\n")
        writer.writerow(["case", "tonari_first_ops_s", "zsh_second_ops_s", "tonari_second_ops_s",
                         "zsh_first_ops_s", "ratio_1", "ratio_2", "classification"])
        for name, row in results.items():
            if not row:
                writer.writerow([name, *[""] * 6, "excluded"])
                continue
            t1, z2, t2, z1 = row
            ratios = t1 / z2, t2 / z1
            if min(ratios) >= 2:
                outcome = "2x"
            elif min(ratios) >= 1.05:
                outcome = "win"
            elif max(ratios) <= 1 / 1.05:
                outcome = "loss"
            else:
                outcome = "close/mixed"
            writer.writerow([name, *row, *(round(r, 5) for r in ratios), outcome])


if __name__ == "__main__":
    main()

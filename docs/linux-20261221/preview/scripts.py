"""Run with PYTHONPATH=tools and hyperfine on PATH."""
import argparse
import json
from pathlib import Path
import shlex
import shutil
from statistics import median
import subprocess
import tempfile

from bench_preview import REPORT


CASES = [
    ("launch", "", ""),
    ("log", REPORT, "100 49500\n"),
    ("sum", 'i=0; n=0; while [ "$i" -lt 10000 ]; do n=$((n+i)); i=$((i+1)); done; echo "$n"',
     "49995000\n"),
    ("function", 'inc() { x=$((x+1)); }; x=0; while [ "$x" -lt 1000 ]; do inc; done; echo "$x"',
     "1000\n"),
    ("cut", 'i=0; while [ "$i" -lt 30 ]; do cut -d: -f2 data; i=$((i+1)); done', "bar\n" * 30),
]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tonari", type=Path)
    parser.add_argument("ksh93", type=Path)
    args = parser.parse_args()
    shells = {"Tonari": [str(args.tonari.absolute())], "Bash": ["/bin/bash"],
              "ksh93": [str(args.ksh93.absolute())], "zsh": ["/bin/zsh", "-f"], "dash": ["/bin/dash"]}
    tool = shutil.which("hyperfine")
    if not tool:
        parser.error("Install hyperfine first")
    with tempfile.TemporaryDirectory() as tmp:
        work = Path(tmp)
        env = dict(HOME=tmp, LC_ALL="C", PATH="/usr/bin:/bin")
        (work / "access.log").write_text("".join(
            f"GET /item/{i} {503 if i % 10 == 0 else 200} {i}\n" for i in range(1000)))
        (work / "data").write_text("foo:bar\n")
        for label, script, expected in CASES:
            if script:
                (work / "test.sh").write_text(script + "\n")
            commands = []
            for name, base in shells.items():
                cmd = base + (["test.sh"] if script else ["-c", ":"])
                run = subprocess.run(cmd, cwd=tmp, capture_output=True, env=env, check=True)
                if run.stdout != expected.encode() or run.stderr:
                    raise ValueError((name, label, run.stdout, run.stderr))
                commands.extend(["-n", name, shlex.join(cmd)])
            output = work / (label + ".json")
            subprocess.run([tool, "-N", "--warmup", "5", "--runs", "31" if script else "101",
                            "--export-json", output, *commands], cwd=tmp, env=env,
                           stdout=subprocess.DEVNULL, check=True)
            results = json.loads(output.read_text())["results"]
            print(label, [(r["command"], round(median(r["times"]) * 1000, 3)) for r in results],
                  flush=True)


if __name__ == "__main__":
    main()

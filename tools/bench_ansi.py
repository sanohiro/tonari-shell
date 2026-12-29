"""Compare parsing of dollar quotes and repeated @E expansion in a running shell."""

import argparse
import os
from pathlib import Path
from statistics import median
import tempfile

from bench_scripts import sample


def cases():
    for name, raw, decoded in (
        ("short", r"\033[32mok\033[0m", "\033[32mok\033[0m"),
        ("plain", "x" * 4096, "x" * 4096),
        ("sparse", "x" * 4096 + r"\t", "x" * 4096 + "\t"),
        ("dense", r"\t" * 2048, "\t" * 2048),
        ("mixed", r"a\t" * 1024, "a\t" * 1024),
    ):
        count = 4096 if name == "short" else 256
        check = 'printf "%s" "$v"'
        yield "quoted-" + name, f"v=$'{raw}'\n" * count + check, decoded
        yield "expand-" + name, (
            f"s='{raw}'\nfor ((i=0;i<{count};i++)); do v=${{s@E}}; done\n" + check
        ), decoded


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shells", nargs="+", type=Path)
    parser.add_argument("--runs", type=int, default=9)
    parser.add_argument("--whole", action="store_true")
    args = parser.parse_args()
    shells = [path.resolve() for path in args.shells]
    with tempfile.TemporaryDirectory() as home:
        env = dict(PATH=os.defpath, LC_ALL="C", HOME=home)
        for name, source, expected in cases():
            script = Path(home) / name
            script.write_text(source + "\n")
            times = {p: [] for p in shells}
            for i in range(args.runs + 2):
                k = i % len(shells)
                for p in shells[k:] + shells[:k]:
                    ms = sample(p, script, expected.encode(), env, started=not args.whole)
                    if i >= 2:
                        times[p].append(ms)
            print(name, *(f"{median(t):.3f} [{min(t):.3f},{max(t):.3f}]"
                          for t in times.values()), flush=True)


if __name__ == "__main__":
    main()

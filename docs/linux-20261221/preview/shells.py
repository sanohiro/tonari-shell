"""Run a shard of ShellBench with all five shells. Use PYTHONPATH=tools."""
import argparse
import csv
import os
from pathlib import Path
import sys
import tempfile

from bench_shellbench import controller, samples, witness


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("tonari", type=Path)
    parser.add_argument("ksh93", type=Path)
    parser.add_argument("shard", type=int, choices=range(5))
    parser.add_argument("--resume", type=Path, help="Skip rows already in this shard's CSV")
    args = parser.parse_args()
    completed = set()
    if args.resume:
        with args.resume.open() as prior:
            completed = {(r["case"], r["order"]) for r in csv.DictReader(prior)}
    source = args.source.resolve()
    shells = dict(tonari=args.tonari.absolute(), bash="/bin/bash", zsh="/bin/zsh",
                  ksh93=args.ksh93.absolute(), dash="/bin/dash")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    writer.writerow(["case", "order", *shells])
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        for name, path in shells.items():
            (root / name).symlink_to(path)
        env = dict(HOME=tmp, LC_ALL="C", PATH=f"{tmp}:/usr/bin:/bin")
        scripts = dict(samples(source / "sample"))
        for i, (path, name) in enumerate(controller["cases"](source, root)):
            if i % 5 != args.shard or (name, "excluded") in completed:
                continue
            # The check runs outside timing. Test for foo with POSIX command -v.
            script = scripts[name].replace("declare -F foo", "command -v foo")
            results = {s: witness(p, script, env) for s, p in shells.items()}
            code, out, err = results["bash"]
            if code or err or any(r != (code, out, err) for r in results.values()):
                print(name, "incompatible", [s for s, r in results.items()
                      if r != results["bash"] or r[0] or r[2]], file=sys.stderr)
                writer.writerow([name, "excluded", *([""] * len(shells))])
                continue
            for direction, order in (("forward", list(shells)), ("reverse", list(reversed(shells)))):
                if (name, direction) in completed:
                    continue
                line = controller["measure"](source, path, name, ",".join(order), env)
                values = line[len(name):].split()
                counts = dict(zip(order, (int(x.replace(",", "")) for x in values), strict=True))
                writer.writerow([name, direction, *(counts[s] for s in shells)])
                sys.stdout.flush()


if __name__ == "__main__":
    main()

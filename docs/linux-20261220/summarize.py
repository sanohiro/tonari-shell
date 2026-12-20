"""Recompute the per-case margins in the Linux comparison from archived medians."""
import argparse
import csv
import statistics
from collections import defaultdict
from pathlib import Path


parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("--build", choices=["e5b9486", "76e4cb4"], default="76e4cb4")
build = parser.parse_args().build
root = Path(__file__).parent
if build == "76e4cb4":
    root /= build


def rows(name):
    path = root / name
    with path.open(newline="") as stream:
        yield from csv.DictReader(stream, delimiter="\t" if name.endswith(".tsv") else ",")


def report(suite, competitor, ratios):
    ratios = list(ratios)
    counts = [sum(x >= threshold for x in ratios) for threshold in (1.05, 1.5, 2)]
    print(suite, competitor, len(ratios), *counts, f"{statistics.median(ratios):.3f}", sep="\t")


print("suite\tcompetitor\tn\t1.05x\t1.5x\t2x\tmedian")
report("ShellBench", "zsh", (min(float(r["ratio_1"]), float(r["ratio_2"]))
                             for r in rows("sb.csv") if r["classification"] != "excluded"))
orders = defaultdict(dict)
for row in rows("koala.csv"):
    orders[row["script"], row["input"]][row["first"]] = float(row["speedup"])
assert all(set(pair) == {"zsh", "tonari"} for pair in orders.values())
report("Koala", "zsh", (min(pair.values()) for pair in orders.values()))

for suite, files in [("shbench", ["sh.tsv", "fib.tsv"]), ("Oils", ["oils.tsv"]),
                     ("UnixBench", ["unix.tsv"])]:
    times = defaultdict(dict)
    for file in files:
        for row in rows(file):
            if row["median_ms"] != "ERROR":
                times[row["case"]][row["shell"]] = float(row["median_ms"])
    competitors = sorted({name for case in times.values() for name in case} - {"tonari"})
    for name in competitors:
        report(suite, name, (case[name] / case["tonari"] for case in times.values() if name in case))
    report(suite, "fastest peer", (min(v for k, v in case.items() if k != "tonari") / case["tonari"]
                                   for case in times.values()))

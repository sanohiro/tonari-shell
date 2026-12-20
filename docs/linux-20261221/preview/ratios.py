"""Report the median Tonari speed ratio and the number of comparable cases."""
import csv
from pathlib import Path
from statistics import median

ROOT = Path(__file__).parent
PEERS = ("bash", "zsh", "ksh93", "dash")


def report(suite, ratios):
    if not ratios:
        raise ValueError(f"Missing cases for {suite}")
    for peer in PEERS:
        values = [case[peer] for case in ratios]
        print(suite, peer, f"{median(values):.3f}x", len(values),
              "at least 1.05x", sum(v >= 1.05 for v in values))


def shellbench():
    cases = {}
    for shard in range(5):
        with (ROOT / f"s{shard}.csv").open() as f:
            for row in csv.DictReader(f):
                case = cases.setdefault(row["case"], {})
                if row["order"] in case:
                    raise ValueError(f"Duplicate row for {row['case']}")
                case[row["order"]] = row
    if len(cases) != 70:
        raise ValueError("Expected 70 ShellBench samples")
    ratios = []
    for name, orders in cases.items():
        if orders.keys() == {"excluded"}:
            continue
        if orders.keys() != {"forward", "reverse"}:
            raise ValueError(f"Incomplete orders for {name}")
        ratios.append({p: min(int(r["tonari"]) / int(r[p]) for r in orders.values())
                       for p in PEERS})
    report("ShellBench", ratios)


def pipelines():
    cases = {}
    with (ROOT / "pipes.csv").open() as f:
        for row in csv.DictReader(f):
            times = list(map(float, list(row.values())[4:]))
            case = cases.setdefault((row["script"], row["input"]), {})
            if median(times) != float(row["median_ms"]) or row["shell"] in case:
                raise ValueError(row)
            case[row["shell"]] = median(times)
    for suite, count in (("Koala", 12), ("UnixBench", 4)):
        ratios = [{p: case[p] / case["tonari"] for p in PEERS}
                  for (_, file), case in cases.items() if bool(file) == (suite == "Koala")]
        if len(ratios) != count:
            raise ValueError(f"Incomplete {suite} comparison")
        report(suite, ratios)


if __name__ == "__main__":
    pipelines()
    shellbench()

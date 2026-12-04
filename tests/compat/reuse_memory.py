"""Repeat executable feature witnesses in one Linux shell and verify each result."""
import argparse
import json
import os
from pathlib import Path
import select
import shlex
import subprocess
import tempfile

from audit import Audit, Outcome
from bench import as_workload
from bench_io import stop_group
from bench_shell_memory import memory


def replay(audit, work, shell_index, cycles, control):
    path = audit.shells[shell_index]
    if control.timeout:
        return {"result": "control-timeout"}
    # Recreate the fixture after the control (which may have modified files).
    audit.call(shell_index, ["--noprofile", "--norc", "-c", ":"], fixture=work["fixture"])
    cwd = audit.root / "work"
    with tempfile.TemporaryDirectory(dir=audit.root) as scratch:
        private = Path(scratch)
        (private / "body").write_text(work["argv"][-1])
        (private / "input").write_text(work["stdin"])
        env = dict(PATH="/usr/bin:/bin", HOME=str(cwd), TMPDIR=str(cwd), SHELL=str(path),
                   LC_ALL="C", TERM="dumb", INPUTRC="/dev/null")
        files = [shlex.quote(str(private / n)) for n in ("body", "input", "out", "err")]
        # Feed a new unit only after sampling. Explicit source/exec/exit and
        # FD/option changes can prevent reuse. Retain that outcome in the ledger.
        body, stdin, out, err = files
        script = (f". {body} <{stdin} >{out} 2>{err}\n"
                  "builtin printf '%s\\n' \"$?\"\n").encode()
        with subprocess.Popen(["bash", "--noprofile", "--norc"], executable=path, env=env,
                              cwd=cwd, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, start_new_session=True) as child:
            samples = {}
            try:
                for cycle in range(1, cycles + 1):
                    child.stdin.write(script)
                    child.stdin.flush()
                    if not select.select([child.stdout], [], [], 2)[0]:
                        return dict(result="no-barrier", cycle=cycle, samples=samples)
                    line = os.read(child.stdout.fileno(), 256)
                    if not line.strip().isdigit():
                        return dict(result="exit-or-changed-stdout", cycle=cycle, samples=samples)
                    def normalized(name):
                        return (private / name).read_bytes().replace(os.fsencode(cwd), b"$WORK").replace(os.fsencode(path), b"$SHELL")
                    actual = Outcome(int(line), normalized("out"), normalized("err"))
                    if actual.digest() != control.digest():
                        return dict(result="changed-observation", cycle=cycle, samples=samples)
                    if cycle & (cycle - 1) == 0 or cycle == cycles:
                        try:
                            rss, pss, _, _ = memory(child.pid)
                            fds = len(list(Path(f"/proc/{child.pid}/fd").iterdir()))
                        except (FileNotFoundError, ProcessLookupError, StopIteration):
                            return dict(result="exited-at-barrier", cycle=cycle, samples=samples)
                        samples[cycle] = [rss, pss, fds]
                return dict(result="replayed", samples=samples)
            except (BrokenPipeError, FileNotFoundError):
                return dict(result="exited-or-modified-fixture", cycle=cycle, samples=samples)
            finally:
                stop_group(child)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("inventory", "bash", "tonari"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--cycles", type=int, default=8)
    parser.add_argument("--only", action="append", default=[], help="replay just this group/name (repeatable)")
    opts = parser.parse_args()
    if not Path("/.dockerenv").exists() or os.getuid() == 0 or opts.cycles < 2:
        parser.error("use a disposable non-root Linux container and at least two cycles")
    rows = json.loads(opts.inventory.read_bytes())["rows"]
    cache = {}
    with tempfile.TemporaryDirectory() as folder:
        audit = Audit(opts.bash.resolve(), opts.tonari.resolve(), Path(folder))
        for group, items in rows.items():
            for name in items:
                if opts.only and f"{group}/{name}" not in opts.only:
                    continue
                work = as_workload(rows, group, name)
                row = dict(group=group, name=name, status=items[name]["status"])
                if work and work.get("argv", [])[:-1] == ["--noprofile", "--norc", "-c"]:
                    key = json.dumps(work, sort_keys=True)
                    if key not in cache:
                        pair = []
                        for i in (0, 1):
                            control = audit.call(i, work["argv"], work["stdin"], work["fixture"])
                            result = replay(audit, work, i, opts.cycles, control)
                            result["control_digest"] = control.digest()
                            result["matches_inventory"] = control.digest() == work["expected"]
                            pair.append(result)
                        cache[key] = pair
                    row["bash"], row["tonari"] = cache[key]
                    row["fresh_pair_matches"] = row["bash"]["control_digest"] == row["tonari"]["control_digest"]
                print(json.dumps(row), flush=True)


if __name__ == "__main__":
    main()

"""Run pinned yash POSIX fixtures using their original controller and verdicts."""
import argparse
from collections import Counter
import csv
import gzip
import json
import os
from pathlib import Path
import re
import shutil
import signal
import resource
import subprocess
import sys
import time

REVISION = "1cdb509a617894ed96a12c33b43bcd7adb6f1ff5"
VERDICT = re.compile(r"^%%% (START|OK\[[A-Z_]+\]|ERROR\[[A-Z_]+\]|SKIPPED): (.+)$")

# This pinned fixture expects the pre-Issue-8 return status. Preserve the
# upstream verdict and independently verify its actual exit, stdout and stderr.
RETURN_IN_TRAP = "return-p.tst:148: default exit status in function in trap"


def issue8_return_matches(report):
    block = report.read_text(errors="replace").partition("%%% START: " + RETURN_IN_TRAP + "\n")[2]
    block = block.partition("%%% ")[0]
    result = [line for line in block.splitlines() if line and not
              line.startswith(("@clock ", "@peak ", "--- ", "+++ ", "@@ "))]
    return result == [
        "% exit status: expected=0 actual=0",
        "% standard output diff:", "-trapped 19", "+trapped 0", "% standard error diff:",
    ]


# Add a monotonic clock to the *controller*. A wrapper around TESTEE changes
# PPID, job groups and signal delivery. Neither shell under test is instrumented.
CLOCK = r"""
    if (argc == 2 && (wcscmp(ARGV(1), L"__test_begin") == 0 ||
                      wcscmp(ARGV(1), L"__test_end") == 0)) {
        struct timespec now;
        if (clock_gettime(CLOCK_MONOTONIC, &now) != 0)
            return 1;
        return dprintf(1, "@clock %c %ld %lld\n",
                       wcscmp(ARGV(1), L"__test_begin") == 0 ? 'B' : 'E',
                       (long)getpid(), (long long)now.tv_sec * 1000000000 + now.tv_nsec) < 0;
    }
"""


def replace(path, original, new):
    source = path.read_text()
    if source.count(original) != 1:
        raise ValueError(f"unexpected upstream source in {path}")
    path.write_text(source.replace(original, new))


def prepare(root, memory=False):
    if subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=root, text=True).strip() != REVISION:
        raise ValueError("unexpected yash revision")
    path = root / "exec.c"
    replace(path, "#include <sys/times.h>", "#include <sys/times.h>\n#include <time.h>")
    signature = "int times_builtin(int argc __attribute__((unused)), void **argv)\n{"
    clock = CLOCK
    if memory:
        # Measure inside the existing controller. A wrapper would change PPID
        # and foreground signal delivery. Reset the maximum for every test.
        jobs = root / "job.c"
        replace(jobs, "#include <sys/wait.h>", "#include <sys/wait.h>\n#include <sys/resource.h>\nlong test_peak_rss;")
        replace(jobs, "pid = waitpid(-1, &status, waitpidoption);",
                "{ struct rusage usage; pid = wait4(-1, &status, waitpidoption, &usage);\n"
                "if (pid > 0 && (WIFEXITED(status) || WIFSIGNALED(status)) && usage.ru_maxrss > test_peak_rss) "
                "test_peak_rss = usage.ru_maxrss; }")
        clock = clock.replace("struct timespec now;", """
        extern long test_peak_rss;
        if (wcscmp(ARGV(1), L"__test_begin") == 0)
            test_peak_rss = 0;
        else
            dprintf(1, "@peak %ld\\n", test_peak_rss);
        struct timespec now;""")
    replace(path, signature, signature + clock)
    subprocess.run(["/bin/sh", "./configure", "--disable-nls"], cwd=root, check=True)
    subprocess.run(["make", "-j3", "yash"], cwd=root, check=True)
    subprocess.run(["make", "-C", "tests", "tester"], cwd=root, check=True)
    controller = root / "tests" / "run-timed.sh"
    shutil.copyfile(root / "tests" / "run-test.sh", controller)
    replace(controller, '    in_file="$test_lineno.in"', '    if [ -e ../.resume-case ]; then\n'
            '        if [ -e "../.resume-$test_lineno" ]; then rm ../.resume-case "../.resume-$test_lineno"; fi\n'
            '        return 0\n    fi\n    in_file="$test_lineno.in"')
    replace(controller, '    exec_testee "$@" <"$in_file"', '    if [ -n "${TONARI_TRACE_DIR-}" ]; then '
            'export TONARI_CASE_TRACE="$TONARI_TRACE_DIR/$test_lineno"; fi\n    exec_testee "$@" <"$in_file"')
    replace(controller, '    chmod u+r "$in_file"', '    chmod u+r "$in_file"\n'
            '    if ! "$remove_work_dir"; then (umask 077; for arg do printf \'%s\\0\' "$arg"; done >"../.yash-argv/$test_lineno"); fi')
    replace(controller, "    log_stdout START\n    set +e",
            "    log_stdout START\n    set +e\n    times __test_begin")
    replace(controller, '    actual_exit_status="$?"\n', '    actual_exit_status="$?"\n    times __test_end\n')


def fixtures(root):
    makefile = (root / "tests" / "Makefile").read_text()
    def names(variable):
        return re.search(r"^" + variable + r" = (.+)$", makefile, re.M)[1].split()
    return sorted([*names("POSIX_SIGNAL_TEST_SOURCES"),
                   *[v for v in names("POSIX_TEST_SOURCES") if v.endswith(".tst")]])


def children_of(root, parents):
    children = [p for p, pp in parents.items() if pp == root]
    return children + [desc for child in children for desc in children_of(child, parents)]


def terminate_children(owner, process):
    try:
        listing = subprocess.check_output(["ps", "-A", "-o", "pid=", "-o", "ppid="], text=True)
        parents = {pid: ppid for pid, ppid in (map(int, line.split()) for line in listing.splitlines())}
    except FileNotFoundError:
        # Minimal Linux installations can run the suite without procps.
        parents = {}
        for stat in Path("/proc").glob("[0-9]*/stat"):
            try:
                fields = stat.read_bytes().rsplit(b")", 1)[1].split()
                parents[int(stat.parent.name)] = int(fields[1])
            except (FileNotFoundError, ProcessLookupError):
                continue
    if owner != process.pid and owner not in children_of(process.pid, parents):
        raise RuntimeError("timed case controller is outside its fixture")
    for pid in reversed(children_of(owner, parents)):
        try:
            os.kill(pid, signal.SIGKILL)
        except ProcessLookupError:
            pass


def attempt(tests, subject, fixture, environment, timeout, keep):
    report = tests / Path(fixture).with_suffix(".trs")
    report.unlink(missing_ok=True)
    command = ["./resetsig", "../yash", "./run-timed.sh", *(("-r",) if keep else ()), str(subject), fixture]
    if "%REQUIRETTY%" in (tests / fixture).read_text():
        command[:0] = ["./ptwrap"]
    timed_out = set()
    stalled = False
    started = time.monotonic()
    with subprocess.Popen(command, cwd=tests, env=environment, start_new_session=True,
                          stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                          stderr=subprocess.DEVNULL) as process:
        last_activity, size = started, -1
        while process.poll() is None:
            try:
                process.wait(timeout=.25)
            except subprocess.TimeoutExpired:
                pass
            current = report.stat().st_size if report.exists() else 0
            if current != size:
                last_activity, size = time.monotonic(), current
            if time.monotonic() - last_activity < timeout:
                continue
            lines = report.read_text(errors="replace").splitlines() if current else []
            clocks = [s.split() for s in lines if s.startswith("@clock ")]
            if clocks and clocks[-1][1] == "B":
                key = next(s.split(": ", 1)[1] for s in reversed(lines) if s.startswith("%%% START: "))
                if key not in timed_out:
                    timed_out.add(key)
                    terminate_children(int(clocks[-1][2]), process)
                    last_activity = time.monotonic()
                    continue
            terminate_children(process.pid, process)
            if process.poll() is None:
                process.kill()
            stalled = True
            break
        controller_status = process.wait()
    if not report.is_file():
        raise RuntimeError(f"{fixture}: no upstream report")
    rows, begin, elapsed, active = {}, None, None, None
    for line in report.read_text(errors="replace").splitlines():
        if match := VERDICT.match(line):
            status, key = match.groups()
            if status == "START":
                if active is not None:
                    rows[active] = ("CONTROLLER_EXIT", None)
                active, begin, elapsed = key, None, None
            else:
                if key in rows or (status != "SKIPPED" and (active != key or elapsed is None)):
                    raise ValueError(f"unexpected verdict for {key}")
                rows[key] = ("TIMEOUT" if key in timed_out else status, elapsed)
                active, begin, elapsed = None, None, None
        elif line.startswith("@clock "):
            _, kind, pid, ns = line.split()
            if kind == "B":
                begin = (pid, int(ns))
            elif begin and begin[0] == pid:
                elapsed = int(ns) - begin[1]
    if stalled or active is not None or controller_status != 0:
        # A subordinate can flush the verdict after another process has sent
        # SIGHUP to the fixture controller. Resume after that named case too.
        last = active or next(reversed(rows), None)
        if last is None:
            raise RuntimeError(f"{fixture}: controller exited before its first case")
        rows[last] = ("CONTROLLER_EXIT", None)
        return rows, report, last
    return rows, report, None


def measure(tests, subject, fixture, environment, timeout, keep):
    # A faulty job group can signal the upstream controller itself. Preserve
    # its evidence and resume after that case in a fresh upstream fixture.
    rows, parts = {}, []
    started = time.monotonic()
    while True:
        part, report, active = attempt(tests, subject, fixture, environment, timeout, keep)
        parts.append(report.read_bytes())
        if not active or active in rows:
            rows.update(part)
            break
        rows.update(part)
        line = active.split(":", 2)[1]
        if not line.isdecimal():
            raise ValueError(f"invalid testcase line in {active!r}")
        (tests / ".resume-case").touch()
        (tests / (".resume-" + line)).touch()
    for marker in tests.glob(".resume-*"):
        marker.unlink()
    if len(parts) > 1:
        report.write_bytes(b"\n".join(parts))
    return rows, time.monotonic() - started, report


def read_peaks(report, cases):
    peaks = dict.fromkeys(cases)
    active = None
    for line in report.read_text(errors="replace").splitlines():
        if match := VERDICT.match(line):
            active = match[2] if match[1] == "START" else None
        elif active is not None and line.startswith("@peak "):
            value = int(line.split()[1])
            peaks[active] = (value // 1024 if sys.platform == "darwin" else value) if value else None
    return peaks


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("root", type=Path, help="disposable checkout of yash 2.60")
    parser.add_argument("output", type=Path)
    parser.add_argument("--tonari", type=Path, required=True)
    parser.add_argument("--bash", type=Path, required=True)
    parser.add_argument("--previous", type=Path)
    parser.add_argument("--trace-shell", type=Path, help="separate diagnostic binary for untimed replay")
    parser.add_argument("--prepare", action="store_true")
    parser.add_argument("--memory", action="store_true", help="prepare the controller to emit per-case native wait4 ru_maxrss in .trs reports")
    parser.add_argument("--require-bash-passes", action="store_true", help="fail when any Bash pass is missing in Tonari")
    parser.add_argument("--inventory", type=Path, help="published case table for validating each shell's coverage")
    parser.add_argument("--skip-bash-without-passes", action="store_true",
                        help="do not run Bash on fixtures where the inventory records no Bash pass")
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument("--shard", default="0/1")
    parser.add_argument("--fixture", action="append", default=[])
    parser.add_argument("--timeout", type=int, default=8)
    args = parser.parse_args()
    root, out = args.root.resolve(), args.output.resolve()
    out.mkdir(parents=True, exist_ok=True)
    (out / "paths.jsonl").unlink(missing_ok=True)
    if args.prepare:
        prepare(root, args.memory)
    if args.memory and b"@peak " not in (root / "yash").read_bytes():
        parser.error("use --prepare --memory on a fresh checkout to build the memory controller")
    shard, count = map(int, args.shard.split("/"))
    if not 0 <= shard < count or args.runs < 1:
        parser.error("invalid shard or run count")
    sources = fixtures(root)
    expected = {}
    bash_passes = set()
    if args.skip_bash_without_passes and not args.inventory:
        parser.error("--skip-bash-without-passes needs --inventory")
    if args.inventory:
        with gzip.open(args.inventory, "rt", newline="") as stream:
            for record in csv.DictReader(stream, delimiter="\t"):
                fixture, line, _ = record["upstream case"].split(":", 2)
                expected.setdefault(fixture, set()).add(line)
                # A repeated measurement joins differing verdicts with "|".
                if args.skip_bash_without_passes and "OK[PASSED]" in record["bash"].split("|"):
                    bash_passes.add(fixture)
        if set(expected) != set(sources):
            raise ValueError("fixture files differ from the pinned case inventory")
    if set(args.fixture) - set(sources):
        parser.error("unknown fixture")
    sources = [s for i, s in enumerate(sources) if i % count == shard and (not args.fixture or s in args.fixture)]
    if not sources:
        parser.error("empty fixture selection")
    (out / "fixtures.json").write_text(json.dumps(sources) + "\n")
    shells = {"tonari": args.tonari.resolve(), "bash": args.bash.resolve()}
    if args.previous:
        shells["previous"] = args.previous.resolve()
    tests = root / "tests"
    subject = root / "subject"
    env = dict(PATH="/usr/bin:/bin:/usr/sbin:/sbin", HOME=str(root), TMPDIR=str(root), LC_ALL="C")
    resource.setrlimit(resource.RLIMIT_CORE, (0, resource.getrlimit(resource.RLIMIT_CORE)[1]))
    if os.environ.get("LOGNAME"):
        env["LOGNAME"] = os.environ["LOGNAME"]
    rows = {}
    issue8_returns = []
    with gzip.open(out / "inputs.jsonl.gz", "wt") as inputs, (out / "samples.jsonl").open("w") as records:
        for number, fixture in enumerate(sources):
            for trial in range(args.runs):
                labels = list(shells)
                # Without a Bash pass the fixture cannot require one of Tonari.
                # Job-control fixtures there wait out the timeout for each case.
                if args.skip_bash_without_passes and fixture not in bash_passes:
                    labels.remove("bash")
                offset = (trial + number) % len(labels)
                for label in labels[offset:] + labels[:offset]:
                    subject.unlink(missing_ok=True)
                    subject.symlink_to(shells[label])
                    keep = label == ("bash" if "bash" in labels else "tonari") and trial == 0
                    before = set(tests.glob("tmp.*")) if keep else set()
                    argv_dir = tests / ".yash-argv"
                    if keep:
                        argv_dir.mkdir(exist_ok=True)
                    obs, wall, report = measure(tests, subject, fixture, env, args.timeout, keep)
                    if label == "tonari" and RETURN_IN_TRAP in obs:
                        issue8_returns.append(obs[RETURN_IN_TRAP][0] == "ERROR[FAILED]" and issue8_return_matches(report))
                    if args.inventory:
                        actual = {key.split(":", 2)[1] for key in obs}
                        if actual != expected[fixture]:
                            raise ValueError(f"{fixture}/{label}: case inventory differs at "
                                             f"{sorted(actual ^ expected[fixture])}")
                    if keep:
                        for directory in set(tests.glob("tmp.*")) - before:
                            for key in obs:
                                line = key.split(":", 2)[1]
                                path = directory / (line + ".in")
                                if path.is_file():
                                    flags = argv_dir / line
                                    arguments = flags.read_bytes().split(b"\x00")[:-1] if flags.exists() else []
                                    inputs.write(json.dumps(dict(case=key, source=os.fsdecode(path.read_bytes()),
                                                                 argv=[os.fsdecode(v) for v in arguments])) + "\n")
                            subprocess.run(["chmod", "-R", "u+rwX", directory], check=True)
                            shutil.rmtree(directory)
                        shutil.rmtree(argv_dir)
                    sample = dict(fixture=fixture, shell=label, trial=trial, wall=wall, cases=obs)
                    if args.memory:
                        sample["peak_kib"] = read_peaks(report, obs)
                    records.write(json.dumps(sample) + "\n")
                    records.flush()
                    if trial == 0:
                        dest = out / label
                        dest.mkdir(exist_ok=True)
                        shutil.copyfile(report, dest / report.name)
                    for key, value in obs.items():
                        rows.setdefault(key, {}).setdefault(label, []).append(value)
            if args.trace_shell:
                directory = out / ("paths-" + fixture)
                directory.mkdir(exist_ok=True)
                # Some fixtures set a restrictive umask before starting the
                # shell. Precreate the diagnostic sinks outside its work tree.
                for key in rows:
                    source, line = key.split(":", 2)[:2]
                    if source == fixture and line.isdecimal():
                        (directory / line).touch(mode=0o600)
                subject.unlink()
                subject.symlink_to(args.trace_shell.resolve())
                trace, _, _ = measure(tests, subject, fixture, dict(env, TONARI_TRACE_DIR=str(directory)),
                                      args.timeout, False)
                with (out / "paths.jsonl").open("a") as path_report:
                    for key, (verdict, _) in trace.items():
                        path = directory / key.split(":", 2)[1]
                        if path.is_file():
                            path.chmod(0o600)
                            ids = sorted(set(path.read_bytes()))
                        else:
                            ids = []
                        path_report.write(json.dumps(dict(case=key, status=verdict, sites=ids)) + "\n")
                shutil.rmtree(directory)
            print(f"{fixture} {len(obs)} cases", flush=True)
    for label in shells:
        dest = out / label
        dest.mkdir(exist_ok=True)
        logs = sorted(dest.glob("*.trs"))
        with (dest / "summary.log").open("wb") as handle:
            subprocess.run(["/bin/sh", tests / "summarize.sh", *logs], cwd=tests, stdout=handle, check=True)
        for log in logs:
            with log.open("rb") as inp, gzip.open(str(log) + ".gz", "wb") as output:
                shutil.copyfileobj(inp, output)
            log.unlink()
    scores = Counter()
    for key, series in rows.items():
        def passed(label):
            return len(series.get(label, [])) == args.runs and all(v[0] == "OK[PASSED]" for v in series[label])
        if key == RETURN_IN_TRAP:
            if len(issue8_returns) == args.runs and all(issue8_returns):
                scores["verified POSIX.1-2024 return"] += 1
            else:
                scores["incorrect POSIX.1-2024 return"] += 1
                print("incorrect nested return status", key)
            continue
        if passed("bash") and passed("tonari"):
            scores["comparable"] += 1
        if any(v[0] == "OK[PASSED]" for v in series.get("bash", [])) and not passed("tonari"):
            scores["Bash-only or unstable Tonari"] += 1
            if args.require_bash_passes:
                print("missing Bash pass", key)
        if args.previous and passed("previous") and not passed("tonari"):
            scores["new differences"] += 1
            print("review new difference", key)
    print(dict(scores), flush=True)
    # Preserve all measurements before returning the comparison gate.
    return int(bool(scores["incorrect POSIX.1-2024 return"] or scores["new differences"] or (args.require_bash_passes and scores["Bash-only or unstable Tonari"]) or any(
        v[0] in {"CONTROLLER_EXIT","INCOMPLETE"} and label == "tonari" for series in rows.values() for label, events in series.items() for v in events)))


if __name__ == "__main__":
    sys_exit = main()
    raise SystemExit(sys_exit)

#!/usr/bin/env python3
"""Time the workloads changed by the 2026-12 audit sweep.

usage: bench_audit_sweep.py BEFORE AFTER [BASH] [--runs N] [--only NAME ...]

Every shell runs the same input in an interleaved order. Each row prints the
median wall time in milliseconds (and the peak RSS in MiB where it matters)
and checks that BEFORE, AFTER and BASH produce the same output. Interactive
rows drive a pseudo-terminal from the first key to the visible response.
Child shells use PATH=/usr/bin:/bin so no stray word can start a GUI program.
"""
import argparse
import os
import pty
import select
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from bench_io import read_until  # noqa: E402

SAFE_PATH = "/usr/bin:/bin"


def generated(kind, n):
    if kind == "continuation":
        return 'y=1\nprintf "%s" \\\n' + "".join(f'  "w {i}" $y \\\n' for i in range(n)) + "  end\necho\n"
    if kind == "test":
        return "[[ -n a \\\n" + "".join(f'  && "w{i}" == "w{i}" \\\n' for i in range(n)) + " ]] && echo ok\n"
    if kind == "array":
        return "a=(\n" + "".join(f'  "v {i}" $x\n' for i in range(n)) + ')\necho "${#a[@]}"\n'
    if kind == "subshell":
        return "(\n" + "".join(f'  : "v {i}" $y\n' for i in range(n)) + ")\necho done\n"
    raise ValueError(kind)


def batch(tmp):
    """Return name -> (argv suffix, stdin bytes or None, measure rss)."""
    lines = os.path.join(tmp, "lines")
    with open(lines, "w") as f:
        f.write("".join(f"{i}\n" for i in range(400000)))
    jobs = lambda body: (  # noqa: E731
        "for ((j=0;j<1000;j++)); do sleep 600 & done\n"
        f"for ((i=0;i<200;i++)); do {body}; done\n"
        "kill $(jobs -p) 2>/dev/null; wait 2>/dev/null; echo ok\n")
    rows = {
        "jobs1000-external": (["-c", jobs("/usr/bin/true")], None, False),
        "jobs1000-substitution": (["-c", jobs("x=$(/usr/bin/true)")], None, False),
        "jobs1000-wait": (["-c", jobs("true & wait $!")], None, False),
        "read-pipe-trap": (["-c", f'cat {lines} | {{ trap : USR1; n=0; while read -r l; do n=$((n+1)); done; echo $n; }}'], None, False),
        "read-procsub": (["-c", f'n=0; while read -r l; do n=$((n+1)); done < <(cat {lines}); echo $n'], None, False),
        "prefix-assignment": (["-c", "for ((i=0;i<400000;i++)); do X=1 :; done; echo ok"], None, False),
        "printf-wide-fields": (["-c", 'printf "%10000000s\\n" a b c d e f g h | wc -c'], None, True),
        "extglob-groups-8000": (["-O", "extglob", "-c", 'printf -v s "%*s" 8000 ""; s=${s// /a}; [[ $s == @(a*)@(a*) ]]; echo $?'], None, True),
        "nonascii-fixed-trim": (["-c", 'printf -v s "%*s" 80000 ""; s=${s//  /あい}; r=${s%%?い}; echo ${#r}'], None, False),
    }
    for kind in ("continuation", "test"):
        rows[f"parse-{kind}-2000-c"] = (["-c", generated(kind, 2000)], None, False)
    for kind in ("array", "subshell"):
        rows[f"parse-{kind}-2000-pipe"] = ([], generated(kind, 2000).encode(), False)
    return rows


def run_batch(shell, args, stdin, env):
    start = time.perf_counter()
    proc = subprocess.Popen([shell, *args], stdin=subprocess.PIPE if stdin is not None else subprocess.DEVNULL,
                            stdout=subprocess.PIPE, stderr=subprocess.PIPE, env=env)
    out, _ = proc.communicate(stdin, timeout=600)
    elapsed = (time.perf_counter() - start) * 1000
    return elapsed, out, proc.returncode


def peak_rss_mib(shell, args, stdin, env):
    code = ("import resource,subprocess,sys;"
            "p=subprocess.run(sys.argv[1:],input=None,capture_output=True);"
            "print(resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss)")
    raw = subprocess.run([sys.executable, "-c", code, shell, *args], capture_output=True, text=True,
                         env=env, input=None, timeout=600).stdout.strip()
    kib = int(raw) // (1024 if sys.platform == "darwin" else 1)
    return kib / 1024


def pty_rows(tmp):
    """Create a 20,000-command PATH directory and a 200,000-line history."""
    big = os.path.join(tmp, "bigbin")
    os.makedirs(big, exist_ok=True)
    for i in range(20000):
        path = os.path.join(big, f"cmd{i:07d}")
        open(path, "w").close()
        os.chmod(path, 0o755)
    for name in ("zqunique",):
        path = os.path.join(big, name)
        open(path, "w").close()
        os.chmod(path, 0o755)
    history = os.path.join(tmp, "history")
    with open(history, "w") as f:
        f.write("".join(f"echo command number {i} with some args --flag=value{i % 97}\n" for i in range(200000)))
    return big, history


def pty_session(shell, env, cwd, rc):
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(cwd)
        os.execve(shell, [shell, "--noprofile", "--rcfile", rc, "-i"], env)
    read_until(fd, b"P> ", timeout=20)
    return pid, fd


def close_session(pid, fd):
    try:
        os.write(fd, b"\x15exit\r")
    except OSError:
        pass
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        done, _ = os.waitpid(pid, os.WNOHANG)
        if done:
            break
        if select.select([fd], [], [], 0.05)[0]:
            try:
                os.read(fd, 65536)
            except OSError:
                break
    else:
        os.kill(pid, 9)
        os.waitpid(pid, 0)
    os.close(fd)


def interactive(shell, tmp, big, history, runs):
    """Median ms from Tab to the completed unique command among 20,000 names."""
    rc = os.path.join(tmp, "rc")
    with open(rc, "w") as f:
        f.write(f"PS1='P> '\nHISTFILE={history}\nHISTSIZE=1000000\nHISTFILESIZE=1000000\n")
    env = {"HOME": tmp, "TERM": "xterm-256color", "PATH": big, "INPUTRC": "/dev/null", "LC_ALL": "en_US.UTF-8"}
    results = {}
    pid, fd = pty_session(shell, env, tmp, rc)
    try:
        tab = []
        for _ in range(runs + 2):
            os.write(fd, b"zq")
            read_until(fd, b"zq")
            start = time.perf_counter()
            os.write(fd, b"\t")
            read_until(fd, b"unique")
            tab.append((time.perf_counter() - start) * 1000)
            os.write(fd, b"\x15")
            time.sleep(0.05)
            while select.select([fd], [], [], 0.05)[0]:
                os.read(fd, 65536)
        results["tab-unique-command-20000"] = statistics.median(tab[2:])
    finally:
        close_session(pid, fd)
    return results


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("before")
    parser.add_argument("after")
    parser.add_argument("bash", nargs="?")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--only", nargs="*")
    parser.add_argument("--no-interactive", action="store_true")
    options = parser.parse_args()
    shells = [("before", options.before), ("after", options.after)] + ([("bash", options.bash)] if options.bash else [])
    shells = [(label, os.path.abspath(shell)) for label, shell in shells]
    tmp = tempfile.mkdtemp(prefix="tonari-audit-bench-")
    env = {"PATH": SAFE_PATH, "HOME": tmp, "LC_ALL": "en_US.UTF-8"}
    try:
        rows = batch(tmp)
        header = "| workload | " + " | ".join(f"{name} ms" for name, _ in shells) + " | outputs |"
        print(header)
        print("|" + "---|" * (len(shells) + 2))
        for name, (args, stdin, rss) in rows.items():
            if options.only and name not in options.only:
                continue
            times = {label: [] for label, _ in shells}
            outputs = {}
            for i in range(options.runs):
                order = shells if i % 2 == 0 else list(reversed(shells))
                for label, shell in order:
                    elapsed, out, code = run_batch(shell, args, stdin, env)
                    times[label].append(elapsed)
                    outputs[label] = (code, out)
            same = len({v for v in outputs.values()}) == 1
            cells = [f"{statistics.median(times[label]):.1f}" for label, _ in shells]
            if rss:
                cells = [f"{cell} ({peak_rss_mib(shell, args, stdin, env):.0f} MiB)"
                         for cell, (_, shell) in zip(cells, shells)]
            print(f"| {name} | " + " | ".join(cells) + f" | {'same' if same else 'DIFFERENT'} |", flush=True)
        if not options.no_interactive and (not options.only or "tab-unique-command-20000" in options.only):
            big, history = pty_rows(tmp)
            measured = {label: interactive(shell, tmp, big, history, options.runs) for label, shell in shells}
            for key in measured[shells[0][0]]:
                print(f"| {key} | " + " | ".join(f"{measured[label][key]:.3f}" for label, _ in shells) + " | — |")
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()

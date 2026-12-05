"""Measure a login shell with the installed Zellij completion still registered."""
import argparse
import csv
import os
from pathlib import Path
import pty
import re
import shlex
import signal
import subprocess
import sys
import tempfile
import time

from bench_io import read_until
from bench_shell_memory import memory


PROMPT = b"loaded$ "


def sample(shell, identity, home, inspect_heap, repeats):
    start = time.perf_counter_ns()
    pid, fd = pty.fork()
    if not pid:
        try:
            os.chdir(home)
            os.execve(shell, ["-bash"], dict(HOME=str(home), PATH="/usr/bin:/bin",
                      TERM="xterm-256color", INPUTRC="/dev/null", LC_ALL="C"))
        finally:
            os._exit(125)

    def point(phase, start):
        elapsed = (time.perf_counter_ns() - start) / 1e6
        rss, pss, footprint, _ = memory(pid)
        heap = ""
        if inspect_heap:
            report = subprocess.check_output(["/usr/bin/heap", "--noContent", str(pid)], timeout=15)
            count = re.search(rb"All zones:\s*[\d,]+ nodes \(([\d,]+) bytes\)", report)
            heap = int(count[1].replace(b",", b""))
        return phase, round(elapsed, 4), rss, pss, footprint, heap

    try:
        boot = read_until(fd, PROMPT, timeout=60)
        if f"login={identity}/-bash\r\n".encode() not in boot:
            raise ValueError(f"unexpected login identity or profile: {boot[-200:]!r}")
        points = [point("login", start)]
        for turn in range(repeats + 2):
            phase = "first" if turn == 0 else "repeat" if turn <= repeats else "changed"
            prefix, expected = (b"wat", b"watch") if phase == "changed" else (b"att", b"attach")
            typed = b"zellij " + prefix
            os.write(fd, typed)
            read_until(fd, typed)
            start = time.perf_counter_ns()
            os.write(fd, b"\t")
            read_until(fd, expected[len(prefix):] + b" ")
            if turn in (0, repeats, repeats + 1):
                points.append(point(phase, start))
            os.write(fd, b"\r")
            argv = b"<argv>1:" + expected + b"</argv>\r\n"
            executed = read_until(fd, argv)
            read_until(fd, PROMPT, initial=executed.split(argv, 1)[1])
        os.write(fd, b"""printf 'registry%s=%d/%d\\n' OK "$(declare -F | wc -l)" "$(complete -p | wc -l)"\r""")
        marker = b"registryOK="
        seen = read_until(fd, marker)
        result = read_until(fd, PROMPT, initial=seen.split(marker, 1)[1])
        counts = re.match(rb"(\d+)/(\d+)\r\n", result)
        if not counts or 0 in map(int, counts.groups()):
            raise ValueError(f"missing registry counts: {result!r}")
        return points, counts[1].decode(), counts[2].decode()
    finally:
        os.kill(pid, signal.SIGKILL)
        os.close(fd)
        os.waitpid(pid, 0)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("shell", type=Path, nargs="+")
    p.add_argument("--bash-completion", type=Path, required=True)
    p.add_argument("--compat-dir", type=Path, required=True)
    p.add_argument("--runs", type=int, default=21)
    p.add_argument("--repeats", type=int, default=1, help="repeat attach in the same login before changing prefix")
    p.add_argument("--heap", action="store_true", help="sample live Darwin allocations at each stop")
    p.add_argument("--reload-zellij-on-first-tab", action="store_true",
                   help="replace only the loaded Zellij callback with a one-use source wrapper")
    args = p.parse_args()
    if min(args.runs, args.repeats) < 1 or (args.heap and sys.platform != "darwin"):
        p.error("runs and repeats must be positive and --heap requires Darwin")
    if not (args.compat_dir / "zellij").is_file():
        p.error("the site directory must contain the installed zellij completion")
    shells = [path.resolve() for path in args.shell]
    identities = {}
    for path in shells:
        version = subprocess.check_output([path, "--version"]).splitlines()[0]
        if version.startswith(b"tonari "):
            identities[path] = "tonari"
        elif version.startswith(b"GNU bash,"):
            identities[path] = "bash"
        else:
            p.error(f"unrecognized executable {path}: {version!r}")
    callback = ""
    if args.reload_zellij_on_first_tab:
        installed = shlex.quote(str((args.compat_dir / "zellij").resolve()))
        callback = f'_zellij() {{ unset -f _zellij; . {installed} && _zellij "$@"; }}'
    profile = f"""PS1='loaded$ '; HISTSIZE=0; HISTFILE=/dev/null; set +o history
BASH_COMPLETION_COMPAT_DIR={shlex.quote(str(args.compat_dir.resolve()))}
BASH_COMPLETION_USER_FILE=/dev/null
. {shlex.quote(str(args.bash_completion.resolve()))} || exit 81
shopt -q login_shell && declare -F _zellij >/dev/null && complete -p zellij >/dev/null || exit 82
{callback}
PATH="$HOME/bin:$PATH"
case $BASH_VERSION in *-tonari) id=tonari;; *) id=bash;; esac
printf 'login=%s/%s\\n' "$id" "$0"
"""
    out = csv.writer(sys.stdout)
    out.writerow(("run", "shell", "phase", "ms", "rss_KiB", "pss_KiB", "footprint_KiB", "heap_B",
                  "functions", "specs"))
    for run in range(args.runs):
        offset = run % len(shells)
        for shell in shells[offset:] + shells[:offset]:
            with tempfile.TemporaryDirectory() as tmp:
                home = Path(tmp)
                (home / ".bash_profile").write_text(profile)
                (home / "bin").mkdir()
                command = home / "bin/zellij"
                command.write_text("#!/bin/sh\nprintf '<argv>%s:%s</argv>\\n' \"$#\" \"$1\"\n")
                command.chmod(0o755)
                points, functions, specs = sample(shell, identities[shell], home, args.heap, args.repeats)
                for point in points:
                    out.writerow((run, shell, *point, functions, specs))
                sys.stdout.flush()


if __name__ == "__main__":
    main()

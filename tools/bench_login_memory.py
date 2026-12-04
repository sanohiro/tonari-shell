"""Exercise a real argv[0]-login PTY and sample the same PID at its prompt."""
import argparse
import os
from pathlib import Path
import pty
import re
import select
import shlex
import signal
import subprocess
import sys
import tempfile
import time

from bench_io import read_until
from bench_shell_memory import memory


PROMPT = b"login-qa$ "


def checkpoint(pid, cycle, root):
    rss, pss, footprint, _ = memory(pid)
    allocated = None
    if sys.platform == "darwin":
        data = subprocess.check_output(["/usr/bin/heap", "--noContent", str(pid)], timeout=15)
        allocated = int(re.search(rb"All zones:\s*[\d,]+ nodes \(([\d,]+) bytes\)", data)[1].replace(b",", b""))
        files = subprocess.check_output(["/usr/sbin/lsof", "-nP", "-a", "-p", str(pid), "-Ff"])
        fds = sum(bool(re.match(rb"^f\d+$", f)) for f in files.splitlines())
    else:
        fds = len(list(Path(f"/proc/{pid}/fd").iterdir()))
    journal = root / ".local/state/tonari/history"
    print(cycle, pid, allocated, rss, pss, footprint, fds,
          journal.stat().st_size if journal.exists() else 0, sep="\t", flush=True)


def login(shell, name, root, cycles, prefill=False, operation="mixed", no_history=False, completion=None,
          argv0=None):
    # A leading dash in argv[0] is what login(1) passes. Startup must source
    # the private profile, and the shell must also recognize shopt login_shell.
    profile = "PS1='login-qa$ '; QA_PROFILE=loaded; HISTSIZE=64; HISTFILESIZE=64\n"
    if completion:
        profile += "BASH_COMPLETION_USER_FILE=/dev/null\n. " + shlex.quote(str(completion)) + "\n"
    (root / ".bash_profile").write_text(profile + ("set +o history\n" if no_history else ""))
    (root / ".bash_logout").write_text("printf '%s' logged-out >\"$HOME/logout\"\n")
    (root / "surface-unique").touch()
    if prefill:
        journal = root / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        with journal.open("wb") as shared, (root / ".bash_history").open("wb") as plain:
            for i in range(50000):
                entry = f": saved-{i:05d}-".encode() + b"x" * 80 + b"\n"
                shared.write(b"1\t1\t0\t/tmp\t" + entry)
                plain.write(entry)
    argv0 = argv0 or "-" + name
    pid, fd = pty.fork()
    if not pid:
        try:
            os.chdir(root)
            os.execve(shell, [argv0], dict(HOME=str(root), PATH="/usr/bin:/bin",
                      TERM="xterm-256color", INPUTRC="/dev/null", LC_ALL="C"))
        finally:
            os._exit(125)
    try:
        read_until(fd, PROMPT)

        def command(keys, expected, job_notices=False):
            os.write(fd, keys + b"\r")
            # Both editors disable bracketed paste before executing the line.
            # Ignore editor echoes, which can themselves contain the result.
            executed = read_until(fd, b"\x1b[?2004l").split(b"\x1b[?2004l", 1)[1]
            screen = read_until(fd, PROMPT, initial=executed)
            output, enabled, _ = screen.partition(b"\x1b[?2004h")
            lines = bytes(output).removeprefix(b"\r").split(b"\r\n")
            if job_notices:
                notice = rb"\[\d+\](?: \d+|[+ -]\s+Exit 7\s+\(\s*exit 7\s*\))"
                lines = [line for line in lines if not re.fullmatch(notice, line)]
            if not enabled or lines != [expected, b""]:
                raise ValueError(f"expected {expected!r} before the next prompt, got {screen!r}")

        command(b'shopt -q login_shell && case $BASH_VERSION in *-tonari) id=tonari;; *) id=bash;; esac; '
                b'printf "%s/%s/%s/%s\\n" "$QA_PROFILE" "$$" "$0" "$id"',
                f"loaded/{pid}/{argv0}/{name}".encode())
        if completion:
            command(b"declare -F _comp_command >/dev/null && complete -p talk >/dev/null && echo definitions-loaded",
                    b"definitions-loaded")
        actions = {
            "complete": (b"printf '%s\\n' surface-uni\t", b"surface-unique"),
            "recall": (b"\x1b[A", b"surface-unique"),
            "edit": (b"printf '%s\\n' oXk\x1b[D\x7f\x1b[C", b"ok"),
            "paste": (b"\x1b[200~printf '%s\\n' paste | /bin/cat\x1b[201~", b"paste"),
            "wait": (b"(exit 7) & q=$!; wait \"$q\"; printf 'wait=%s\\n' \"$?\"", b"wait=7", True),
        }
        if operation == "recall":
            command(*actions["complete"])
        if operation == "history-time":
            actions[operation] = (b"history -s surface-event; TZ=UTC0 HISTTIMEFORMAT='[%Y]' history 1 >hist; "
                                  b"[[ $(<hist) == *'['[0-9][0-9][0-9][0-9]']surface-event' ]] && echo dated", b"dated")
        checkpoint(pid, 0, root)
        for cycle in range(1, cycles + 1):
            # Completion, accepted history, cursor/delete, bracketed paste and
            # a child pipeline all have a distinct observable result.
            for action in (actions.values() if operation == "mixed" else (actions[operation],)):
                command(*action)
            if cycle & (cycle - 1) == 0 or cycle == cycles:
                checkpoint(pid, cycle, root)
        os.write(fd, b"exit 0\r")
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            if select.select([fd], [], [], .03)[0]:
                try:
                    os.read(fd, 65536)
                except OSError:
                    pass  # Darwin and Linux report PTY hangup differently.
            done, status = os.waitpid(pid, os.WNOHANG)
            if done:
                pid = 0
                if os.waitstatus_to_exitcode(status) or (root / "logout").read_text() != "logged-out":
                    raise RuntimeError("login shell did not complete logout")
                break
            time.sleep(.01)
        else:
            raise TimeoutError("logout")
    finally:
        try:
            if pid:
                try:
                    foreground = os.tcgetpgrp(fd)
                    if foreground > 0 and foreground not in (pid, os.getpgrp()):
                        os.killpg(foreground, signal.SIGKILL)
                except OSError:
                    pass  # Foreground process may have already exited.
                try:
                    os.kill(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
        finally:
            os.close(fd)
            if pid:
                os.waitpid(pid, 0)


if __name__ == "__main__":
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("shell", type=Path)
    cli.add_argument("--name", choices=["tonari", "bash"], required=True)
    cli.add_argument("--argv0", choices=["-tonari", "-bash"], help="login invocation name, independent of the verified shell implementation")
    cli.add_argument("--cycles", type=int, default=256)
    cli.add_argument("--prefill", action="store_true", help="start with 50,000 saved commands in both history formats")
    cli.add_argument("--operation", choices="mixed complete recall edit paste wait history-time".split(), default="mixed")
    cli.add_argument("--no-history", action="store_true", help="disable shell history in the private login profile")
    cli.add_argument("--bash-completion", type=Path, help="source the installed bash_completion in the private login profile")
    args = cli.parse_args()
    if args.cycles < 1:
        cli.error("--cycles must be positive")
    print("cycle\tpid\tallocated_B\trss_KiB\tpss_KiB\tfootprint_KiB\tfds\tjournal_B")
    with tempfile.TemporaryDirectory() as tmp:
        login(args.shell.resolve(), args.name, Path(tmp), args.cycles, args.prefill, args.operation,
              args.no_history, args.bash_completion.resolve() if args.bash_completion else None, args.argv0)

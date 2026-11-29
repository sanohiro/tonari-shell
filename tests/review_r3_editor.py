"""Round-three startup, completion, word editing and history checks in private homes."""
import argparse
import os
import shlex
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

from review_interactive import PROMPT, read_until, terminal


def environment(home, **values):
    return dict(HOME=str(home), PATH="/usr/bin:/bin", INPUTRC="/dev/null", TERM="dumb",
                PS1="!prompt! ", LC_ALL="en_US.UTF-8", **values)


def shell_run(shell, home, script, interactive=False, **settings):
    args = ["--noprofile", "--norc", "-i"] if interactive else ["--noprofile", "--norc"]
    return subprocess.run([shell, *args], input=script, cwd=home, env=environment(home, **settings),
                          text=True, capture_output=True, timeout=8, check=True)


def history_checks(shell, home):
    plain = home / "history-file"
    seed = [f": saved-{i}" for i in range(550)]
    plain.write_text("\n".join(seed) + "\n")
    shell_run(shell, home, "history -s added\nexit\n", True,
              HISTFILE=str(plain), HISTSIZE="", HISTFILESIZE="")
    assert plain.read_text().splitlines() == [*seed, "added", "exit"]
    for assignment, count in [("HISTSIZE=invalid", 2), ("HISTSIZE=' 4 '", 4),
                              ("unset HISTSIZE", 11), ("HISTSIZE=", 11)]:
        script = (f'set -o history\nprintf "default=%s\\n" "$HISTSIZE"\nHISTSIZE=2\n{assignment}\n'
                  + "history -s sample\n" * 8 + "history | wc -l\n")
        output = shell_run(shell, home, script).stdout.split()
        assert output == ["default=500", str(count)], (assignment, output)
    plain.write_text("first\n")
    # An explicit readiness read puts the peer's real append between import and exit.
    with subprocess.Popen([shell, "--noprofile", "--norc", "-i"], cwd=home,
                          env=environment(home, HISTFILE=str(plain), HISTFILESIZE="100",
                                          HISTSIZE="10"),
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                          stderr=subprocess.PIPE, text=True) as first:
        first.stdin.write("printf 'ready\\n'\n")
        first.stdin.flush()
        assert first.stdout.readline() == "ready\n"
        shell_run(shell, home, "history -s peer\nexit\n", True, HISTFILE=str(plain),
                  HISTFILESIZE="100", HISTSIZE="10")
        first.communicate("history -s last\nexit\n", timeout=8)
        assert first.returncode == 0
    assert plain.read_text().splitlines() == ["first", "peer", "exit", "printf 'ready\\n'",
                                               "last", "exit"]
    plain.write_text("one\ntwo\n")
    shell_run(shell, home, "history -c\nhistory -s after\nexit\n", True,
              HISTFILE=str(plain), HISTSIZE="10", HISTFILESIZE=" 10 ")
    assert plain.read_text().splitlines() == ["one", "two", "after", "exit"]
    shell_run(shell, home, "HISTSIZE=2\nhistory -s x\nhistory -s y\nhistory -s z\nexit\n", True,
              HISTFILE=str(plain), HISTSIZE="2", HISTFILESIZE="100")
    assert plain.read_text().splitlines() == ["z", "exit"]


def editor_checks(shell, home, tonari):
    rc = home / "rc"
    locale = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
    rc.write_text(f"export LC_ALL={locale}\n" + r"""PS1='tonari$ '
unset HISTFILE
TEST_DIRECTORY=雪道x
shopt -s dirspell
scalar=leaf
bind 'set completion-ignore-case on'
PATH=$HOME:/usr/bin:/bin
empty_func() { COMPREPLY=(); }
complete -o default -F empty_func onlyfiles
complete -W 'Zebra' words
callback() { printf '%s|%s|%s' "$?" "$2" "${COMP_WORDS[COMP_CWORD]}" > "$HOME/callback"; COMPREPLY=(alpha); }
complete -F callback abc
complete -o nospace -W alpha tight
snapshot() { printf '\n<draft>%s|%s</draft>\n' "$READLINE_LINE" "$READLINE_POINT"; READLINE_LINE=; READLINE_POINT=0; }
bind -x '"\C-t":snapshot'
""")
    (home / "sub dir").mkdir(exist_ok=True)
    (home / "leaf").mkdir(exist_ok=True)
    (home / "leaf" / "paper").touch()
    (home / "linkleaf").symlink_to("leaf")
    (home / "QwErExec").touch(mode=0o755)
    (home / "雪道").mkdir(exist_ok=True)
    (home / "雪道" / "paper").touch()
    with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
        def draft(keys):
            os.write(fd, keys + b"\x14")
            out = read_until(fd, b"</draft>")
            result, tail = out.split(b"<draft>")[-1].split(b"</draft>", 1)
            read_until(fd, PROMPT, initial=tail)
            return result.decode()

        for key, expected in [(b"\x1b[99~", "a9~b|4"), (b"\x1bOZ", "ab|2")]:
            assert draft(b"a" + key + b"b") == expected
        assert draft(b"one two  \x1bt") == "two   one|9"
        assert draft(b"one two\x01\x1bt") == "one two|0"
        # Delete a word containing a full-width space, bounded by an ASCII blank.
        result = draft("x y　z".encode() + b"\x17")
        assert result == "x |2", result
        for line, expected in [('tight "al', 'tight "alpha"'), ('echo "sub d', 'echo "sub dir"/'),
                               ('abc "al', 'abc "alpha" '), ('echo ~/leaf/pa', 'echo ~/leaf/paper '),
                               ('cat <$scalar/pa', 'cat <$scalar/paper '),
                               ('echo linkl', 'echo linkleaf'), ('echo linkleaf', 'echo linkleaf/'),
                               ('qwerex', 'QwErExec '), ('words zeb', 'words zeb'),
                               ('onlyfiles $TEST_UNI', 'onlyfiles $TEST_UNI'),
                               ('echo "$scalar/pa', 'echo "$scalar/paper" ')]:
            result = draft(line.encode() + b"\t")
            assert result.rsplit("|", 1)[0] == expected, (line, result)
        assert (home / "callback").read_text() == '0|al|"al'
        os.write(fd, b"false\r")
        read_until(fd, PROMPT)
        assert draft(b'abc "al\t').startswith('abc "alpha" ')
        assert (home / "callback").read_text() == '1|al|"al'
        # Point can lie between a base/combining mark after a normal insertion.
        result = draft("́".encode() + b"\x01" + "a ́".encode() + b"\x17")
        assert result.rsplit("|", 1)[0] == "a ́", result
        if tonari:
            # The corrected directory and the variable spelling have different byte lengths.
            result = draft("echo $TEST_DIRECTORY/'pa".encode() + b"\t")
            assert result.split("|")[0] == "echo '雪道/paper' ", result


def vi_checks(shell, home):
    rc = home / "vi-rc"
    rc.write_text(r"""PS1='tonari$ '
set -o vi
unset HISTFILE
history -s 'echo apple'
history -s ': echo middle'
history -s 'echo banana'
snap() { printf '\n<vi>%s|%s</vi>\n' "$READLINE_LINE" "$READLINE_POINT"; }
bind -m vi-command -x '"\C-t":snap'
""")
    for keys, expected in [(b"/apple\r", b"echo apple|0"), (b"k", b"echo banana|0"),
                           (b"kk?banana\r", b"echo banana|0"),
                           (b"/^echo\rn", b"echo apple|0"),
                           (b"kkk?echo\rn", b"echo apple|0")]:
        with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
            os.write(fd, b"\x1b" + keys + b"\x14")
            out = read_until(fd, b"</vi>")
            assert out.split(b"<vi>")[-1].split(b"</vi>")[0] == expected, (keys, out)


def forward_search_checks(shell, home):
    rc = home / "forward-rc"
    rc.write_text(r"""PS1='tonari$ '
unset HISTFILE
history -s 'echo old apple'
history -s 'echo middle pear'
history -s 'echo new apple'
bind '"\C-xf":forward-search-history'
snap() { printf '\n<found>%s|%s</found>\n' "$READLINE_LINE" "$READLINE_POINT"; }
bind -x '"\C-t":snap'
""")
    previous = b"\x10" * 3
    forward = b"\x18f"
    for keys, expected in [
        (previous + forward + b"pear", b"echo middle pear|16"),
        (previous + forward + b"apple", b"echo new apple|14"),
        (previous + forward + b"apple" + forward, b"echo new apple|14"),
        (b"\x12apple\x12" + forward, b"echo old apple|14"),
        (forward + b"pear", b"|0"),
    ]:
        with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
            os.write(fd, keys + b"\x05\x14")
            out = read_until(fd, b"</found>")
            assert out.split(b"<found>")[-1].split(b"</found>")[0] == expected, (keys, out)


def journal_search_check(shell, home):
    (home / "plain-rows").write_text("echo local-needle\n")
    rc = home / "search-rc"
    rc.write_text("PS1='tonari$ '\n")
    with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
        for line in (b"echo persisted", b"history -r plain-rows"):
            os.write(fd, line + b"\n")
            read_until(fd, PROMPT)
        os.write(fd, b"\x12local-needle\x05\r")
        out = read_until(fd, b"local-needle\r\n")
        read_until(fd, PROMPT, initial=out.split(b"local-needle\r\n", 1)[1])
        os.write(fd, b"history -s 'echo removed-sample'\n")
        read_until(fd, PROMPT)
        os.write(fd, b"history -d -2\n")
        read_until(fd, PROMPT)
        os.write(fd, b"history -w edited-list\n")
        read_until(fd, PROMPT)
        assert "echo removed-sample" not in (home / "edited-list").read_text().splitlines()
        os.write(fd, b"\x12removed-sample\x07")
        os.write(fd, b"echo kept\n")
        read_until(fd, b"kept\r\n")


def timed_operation(shell, home, case):
    if case == "history-insert":
        setup = "HISTSIZE=1000"
        operation = "for ((i=0;i<1000;i++)); do history -s entry-$i; done; history | wc -l"
    elif case == "history-time":
        setup = "HISTSIZE=1000; HISTTIMEFORMAT='%Y-%m-%d %T '; TZ=UTC; export TZ; history -r stamp"
        operation = "for ((i=0;i<16;i++)); do history > printed; done; wc -l < printed"
    elif case == "completion-export":
        setup = "export QQQ_FIRST=1 QQQ_SECOND=2"
        operation = "for ((i=0;i<500;i++)); do compgen -e QQQ_; done | wc -l"
    else:
        raise ValueError(case)
    with subprocess.Popen([shell, "--noprofile", "--norc", "-c",
                           setup + "; echo ready; read -r x; " + operation], cwd=home,
                          env=environment(home, TZ="UTC0"),
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
        assert proc.stdout.readline() == b"ready\n"
        start = time.perf_counter_ns()
        output, errors = proc.communicate(b"go\n", timeout=10)
        elapsed = (time.perf_counter_ns() - start) / 1e6
        assert proc.returncode == 0 and output.strip() == b"1000" and not errors, (output, errors)
        if case == "history-time":
            rows = (home / "printed").read_text().splitlines()
            assert rows[-1].endswith("2023-11-14 22:13:20 entry-999"), rows[-1]
        return elapsed


def timings(shells, home, samples):
    (home / "stamp").write_text("".join(f"#1700000000\nentry-{i}\n" for i in range(1000)))
    for case in ("history-insert", "history-time", "completion-export"):
        durations = {shell: [] for shell in shells}
        for i in range(samples + 3):
            start = i % len(shells)
            for shell in shells[start:] + shells[:start]:
                elapsed = timed_operation(shell, home, case)
                if i >= 3:
                    durations[shell].append(elapsed)
        for shell, values in durations.items():
            values.sort()
            print(f"{case} {shell} median {statistics.median(values):.3f} ms "
                  f"p95 {values[(95 * samples - 1) // 100]:.3f} ms")


def editor_timings(tonari, previous, home, samples):
    rc = home / "bench-rc"
    names = " ".join(f"rows/sel-item{i:03}" for i in range(256))
    rc.write_text("PS1='tonari$ '\nunset HISTFILE\n"
                  "history -s 'echo hint-one'\nhistory -s 'echo another'\n"
                  + f"complete -o filenames -W '{names}' many\n")
    (home / "rows").mkdir()
    for case in ("local-hint", "completion-slash"):
        results = {shell: [] for shell in (previous, tonari)}
        sizes = {shell: [] for shell in results}
        for i in range(samples + 3):
            for shell in list(results)[::1 if i % 2 == 0 else -1]:
                with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
                    if case == "completion-slash":
                        os.write(fd, b"many rows/sel-")
                        read_until(fd, b"many rows/sel-")
                        keys, marker = b"\t", b"rows/sel-item"
                    else:
                        keys, marker = b"echo h", b"\x1b[2mint-one\x1b[0m"
                    start = time.perf_counter_ns()
                    os.write(fd, keys)
                    output = read_until(fd, marker)
                    elapsed = (time.perf_counter_ns() - start) / 1e6
                    if i >= 3:
                        results[shell].append(elapsed)
                        sizes[shell].append(len(output))
        for shell, values in results.items():
            values.sort()
            print(f"{case} {shell} median {statistics.median(values):.3f} ms "
                  f"p95 {values[(95 * samples - 1) // 100]:.3f} ms "
                  f"median frame bytes {statistics.median(sizes[shell]):g}")


def startup_checks(shell, home):
    (home / "env").write_text("echo from-startup\n")
    result = shell_run(shell, home, "echo body\n", BASH_ENV="~/env")
    assert result.stdout == "from-startup\nbody\n"
    script = """history -s 'echo  a'
history -p '^a^b^:p !!' '!!:x'
history -s two
history -d1
history -p '!!'
compgen -W 'a{1,2} b{3..4} "c{5,6}"'
"""
    result = shell_run(shell, home, script)
    assert result.stdout.splitlines() == ["echo  b echo  a", "'echo' '' 'a'", "two",
                                          "a1", "a2", "b3", "b4", "c{5,6}"], result
    result = shell_run(shell, home, "TZ=UTC; export TZ; printf '%(%s)T\n' 999999999999999999")
    assert result.stdout.strip() == "0", result
    quoted = '"`echo ' + "'!!'" + '`"'
    script = "history -s previous\nhistory -p " + shlex.quote(quoted)
    assert shell_run(shell, home, script).stdout.strip() == quoted
    if not Path("/usr/share/bashdb/bashdb-main.inc").exists():
        probe = shell_run(shell, home, "shopt -p extdebug; echo flags=$-",
                          BASHOPTS="extdebug")
        assert "shopt -u extdebug" in probe.stdout and "cannot start debugger" in probe.stderr, probe
    result = shell_run(shell, home, "TIMEFORMAT='%6R'; time :")
    assert len(result.stderr.strip().rsplit(".", 1)[-1]) == 6, result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tonari", type=Path)
    parser.add_argument("bash", type=Path)
    parser.add_argument("--timing", type=int, default=0)
    parser.add_argument("--previous", type=Path)
    args = parser.parse_args()
    for shell in [args.bash, args.tonari]:
        with tempfile.TemporaryDirectory() as temp:
            home = Path(temp)
            startup_checks(shell.resolve(), home)
            history_checks(shell.resolve(), home)
            editor_checks(shell.resolve(), home, shell == args.tonari)
            vi_checks(shell.resolve(), home)
            forward_search_checks(shell.resolve(), home)
            journal_search_check(shell.resolve(), home)
            print(f"startup/history/editor {shell}: passed")
    if args.timing:
        with tempfile.TemporaryDirectory() as temp:
            timings([s.resolve() for s in [args.bash, args.tonari, args.previous] if s],
                    Path(temp), args.timing)
            if args.previous:
                editor_timings(args.tonari.resolve(), args.previous.resolve(), Path(temp), args.timing)


if __name__ == "__main__":
    main()

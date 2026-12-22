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


def history_operands(shell, home):
    for source, status, message in [
        ("history -s x; history -p 'text !-0'", 1, "text !-0: history expansion failed"),
        ("history -a -w", 1, "cannot use more than one of -anrw"),
        ("history -s x; history -a missing/history", 1, "missing/history: cannot create:"),
        ("history -s x; history -w missing/history", 1, None),
        ("history -s -p one; history -d1 -w", 0, None),
    ]:
        result = subprocess.run([shell, "--norc", "--noprofile", "-c", source], cwd=home,
                                env=environment(home), capture_output=True, text=True, timeout=8)
        assert result.returncode == status, (source, result)
        assert (message in result.stderr if message else not result.stderr), (source, result)
    source = "history -s 'cmd one two three'; history -p '!cmd-2'"
    assert shell_run(shell, home, source).stdout == "cmd one two\n"
    entries = home / "timed-multiline"
    rows = ["#1000000000\nfirst\ncontinued\n", "#1000000001\nsecond\ncontinued\n",
            "#1000000002\nthird\ncontinued\n"]
    for limit, first in [(1, 2), (2, 2), (3, 1), (4, 1), (5, 0)]:
        entries.write_text("".join(rows))
        shell_run(shell, home, f"HISTFILE=timed-multiline; HISTTIMEFORMAT='%s '; HISTFILESIZE={limit}")
        assert entries.read_text() == "".join(rows[first:]), (limit, entries.read_text())

def persisted_replay(shell, home):
    rc = home / "replay-rc"
    rc.write_text("PS1='tonari$ '\n")
    with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
        os.write(fd, b": persisted-initial\r")
        read_until(fd, PROMPT)
        os.write(fd, b"fc -s initial=replayed ': persisted'\r")
        read_until(fd, b": persisted-replayed\r\n")
        os.write(fd, b"printf 'replay-%s\\n' done\r")
        read_until(fd, b"replay-done\r\n")
    rows = (home / ".local/state/tonari/history").read_text().splitlines()
    assert sum(row.endswith("\t: persisted-replayed") for row in rows) == 1, rows


def editor_checks(shell, home, tonari):
    rc = home / "rc"
    locale = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
    rc.write_text(f"export LC_ALL={locale}\n" + r"""PS1='tonari$ '
unset HISTFILE
TEST_DIRECTORY=雪道x
HOSTFILE=$HOME/hostnames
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
    (home / 'odd"file').write_text("literal-quote-content\n")
    (home / "hostnames").write_text("127.0.0.1 xhostname\n")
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
                               ('echo $scala', 'echo $scalar/'), ('echo "$scala', 'echo "$scalar"/'),
                               ("echo '$scala", "echo '$scalar'/"),
                               ('echo "a b"$scala', 'echo "a b"$scala'),
                               ('echo aa$scala', 'echo aa$scala'), ('echo ${#scala', 'echo ${#scala'),
                               ('echo linkl', 'echo linkleaf'), ('echo linkleaf', 'echo linkleaf/'),
                               ('qwerex', 'QwErExec '), ('words zeb', 'words zeb'),
                               ('echo @xho', 'echo @xhostname '), (r'echo \@xho', r'echo \@xho'),
                               ('echo "@xho', 'echo "@xhostname" '),
                               ('echo "$(cat "hostna', 'echo "$(cat "hostna'),
                               ('echo "$(cat hostna', 'echo "$(cat hostnames'),
                               ('echo `cat "hostna', 'echo `cat "hostnames" '),
                               ('onlyfiles $TEST_UNI', 'onlyfiles $TEST_UNI'),
                               ('echo "$scalar/pa', 'echo "$scalar/paper" ')]:
            result = draft(line.encode() + b"\t")
            assert result.rsplit("|", 1)[0] == expected, (line, result)
        for line, steps, expected in [
            ('echo "sub d rest', 5, 'echo "sub dir"/ rest|15'),
            ('echo "sub d"', 1, 'echo "sub dir"/|15'),
            ('echo "sub d"/leaf', 6, 'echo "sub dir"/leaf|14'),
        ]:
            result = draft(line.encode() + b"\x02"*steps + b"\t")
            assert result == expected, (line, result)
        escaped = r'echo "$(cat odd\"f'
        expected = escaped + 'ile' if tonari else 'echo "$(cat odd"file'
        assert draft(escaped.encode() + b"\t").rsplit("|", 1)[0] == expected
        if tonari:
            os.write(fd, escaped.encode() + b'\t)"\r')
            read_until(fd, b"literal-quote-content\r\n")
        assert (home / "callback").read_text() == '0|al|"al'
        os.write(fd, b"false\r")
        # The redrawn line has a prompt too. Keys sent before the next one meet
        # a cooked terminal, where Ctrl-T asks macOS for its status line.
        line = read_until(fd, b"\n")
        read_until(fd, PROMPT, initial=line.split(b"\n", 1)[1])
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
    locale = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
    rc.write_text(f"export LC_ALL={locale}\n" + r"""PS1='tonari$ '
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
                           (b"kkk?echo\rn", b"echo apple|0"), (b"3k2j", b"echo banana|0"),
                           (b"2G", b": echo middle|0"), (b"100G", b"|0")]:
        with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
            os.write(fd, b"\x1b" + keys + b"\x14")
            out = read_until(fd, b"</vi>")
            assert out.split(b"<vi>")[-1].split(b"</vi>")[0] == expected, (keys, out)


def vi_motion_checks(shell, home):
    rc = home / "vi-rc"
    line = "ab 雪b Z"
    for keys, expected, point in [
        ("0fb", line, 1), ("0fb;", line, 4), ("0fb;,", line, 1),
        ("0tb", line, 0), ("0tb;", line, 0), ("Fb", line, 4),
        ("Tb", line, 5), ("0f雪", line, 3), ("0dfb", " 雪b Z", 0),
        ("0dtb", "b 雪b Z", 0), ("dFb", "ab 雪Z", 4),
        ("02rX", "XX 雪b Z", 1), ("03~", "AB 雪b Z", 3),
        ("0dx", line, 0), ("0dD", line, 0), ("0cwnew\x1bu", line, 2),
    ]:
        with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
            os.write(fd, line.encode() + b"\x1b" + keys.encode() + b"\x14")
            out = read_until(fd, b"</vi>")
            result = out.split(b"<vi>")[-1].split(b"</vi>")[0]
            assert result == f"{expected}|{point}".encode(), (keys, result)


    for original, keys, expected in [("xßA", b"0l~", "xßA|2"),
                                     ("xﬃz", b"0l~", "xﬃz|2"),
                                     ("áb", "0f́".encode(), "áb|1")]:
        with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
            os.write(fd, original.encode() + b"\x1b" + keys + b"\x14")
            out = read_until(fd, b"</vi>")
            assert out.split(b"<vi>")[-1].split(b"</vi>")[0].decode() == expected, out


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


    rc.write_text(rc.read_text().replace("history -s 'echo old apple'", """history -s ': aa-dup'
history -s ': aa-middle'
history -s ': aa-dup'
history -s ': aa-last'
history -s 'echo old apple'"""))
    with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
        os.write(fd, b"\x12aa" + b"\x12" * 3 + forward * 2 + b"\x05\x14")
        out = read_until(fd, b"</found>")
        assert b"<found>: aa-middle|11</found>" in out, out


def callback_keys(shell, home, tonari):
    rc = home / "key-rc"
    rc.write_text(r"""PS1='tonari$ '
f(){ compopt > "$HOME/active-options"; printf '<mode=%s/%s>'  "$COMP_TYPE" "$COMP_KEY" >&2; COMPREPLY=(aa ab); }
complete -F f mode
""")
    for keys, expected in [(b"\t", b"9/9"), (b"\t\t", b"63/9"), (b"\x1b?", b"63/63")]:
        with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
            os.write(fd, b"mode a" + keys)
            if tonari and keys == b"\t\t":
                # Select from the visible list without rerunning a stateful callback.
                out = read_until(fd, b"Enter insert")
                assert out.count(b"<mode=") == 1 and b"<mode=9/9>" in out, out
            else:
                read_until(fd, b"<mode=" + expected + b">")
            assert (home / "active-options").read_text().endswith(" mode\n")
    for target, flag, draft in [("Default", "D", b"missing-command a"),
                                ("Empty", "E", b""), ("Initial", "I", b"qwertyprefix")]:
        with rc.open("a") as startup:
            startup.write(f"complete -F f -{flag}\n")
        with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
            os.write(fd, draft + b"\t")
            read_until(fd, b"<mode=9/9>")
            assert (home / "active-options").read_text().endswith(f" -{flag}\n"), target


def nested_completion(shell, home):
    rc = home / "nested-rc"
    rc.write_text(r"""PS1='tonari$ '
inner() {
    if compopt > "$HOME/inner-options"; then COMPREPLY=(alpha); else COMPREPLY=(beta); fi
    compopt -o nospace
}
outer() {
    compgen -F inner a > "$HOME/nested-words" 2>/dev/null
    compopt > "$HOME/outer-options"
    read -r choice < "$HOME/nested-words"
    COMPREPLY=("$choice")
}
captured() { COMPREPLY=($(compgen -F inner a 2>/dev/null)); }
complete -F outer nested
complete -F captured captured
snap() { printf '\n<nested>%s</nested>\n' "$READLINE_LINE"; }
bind -x '"\C-t":snap'
""")
    for line, expected in [(b"nested a", b"nested alpha"), (b"captured ", b"captured alpha ")]:
        with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
            os.write(fd, line + b"\t\x14")
            result = read_until(fd, b"</nested>").split(b"<nested>")[-1].split(b"</nested>")[0]
            assert result == expected, (line, result)
            target = line.split()[0].decode()
            before = (home / "inner-options").read_text()
            assert before.endswith(f" {target}\n") and "+o nospace" in before, before
            if target == "nested":
                after = (home / "outer-options").read_text()
                assert after.endswith(" nested\n") and "-o nospace" in after, after
    source = ("probe() { compopt >/dev/null 2>&1; echo status=$?; }; "
              "compgen -F probe a 2>/dev/null; :")
    standalone = shell_run(shell, home, source)
    assert standalone.stdout == "status=1\n", standalone


def journal_search_check(shell, home, shared=False):
    (home / "order-rows").write_text("echo local-needle\n: order-import-one\n: order-import-two\n")
    rc = home / "search-rc"
    rc.write_text(r"""PS1='tonari$ '
PROMPT_COMMAND="printf '<ready>\\n'"
snapshot() { printf '\n<recall>%s</recall>\n' "$READLINE_LINE"; READLINE_LINE=; READLINE_POINT=0; }
bind -x '"\C-t":snapshot'
""")
    with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
        def ready(tty, initial=b""):
            output = read_until(tty, b"<ready>\r\n", initial=initial)
            read_until(tty, PROMPT, initial=output.split(b"<ready>\r\n", 1)[1])

        def enter(tty, command):
            os.write(tty, command + b"\r")
            ready(tty)

        enter(fd, b": order-first")
        enter(fd, b"history -r order-rows")
        if shared:
            with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as peer:
                enter(peer, b": order-peer")
        enter(fd, b": order-last")
        expected = [b": order-last"]
        if shared:
            expected.append(b": order-peer")
        expected.extend([b": order-import-two", b": order-import-one", b"history -r order-rows", b": order-first"])
        for skip, value in enumerate(expected):
            os.write(fd, b"\x12order-" + b"\x12" * skip + b"\x05\x14")
            output = read_until(fd, b"</recall>")
            capture, tail = output.split(b"<recall>")[-1].split(b"</recall>", 1)
            assert capture == value, (skip, capture, value)
            read_until(fd, PROMPT, initial=tail)
            os.write(fd, b"\x03")
            ready(fd)
        os.write(fd, b"\x12local-needle\x05\r")
        out = read_until(fd, b"local-needle\r\n")
        ready(fd, initial=out.split(b"local-needle\r\n", 1)[1])
        enter(fd, b"history -s 'echo removed-sample'")
        enter(fd, b"history -d -2")
        enter(fd, b"history -w edited-list")
        assert "echo removed-sample" not in (home / "edited-list").read_text().splitlines()
        os.write(fd, b"\x12removed-sample\x07")
        os.write(fd, b"echo kept\n")
        read_until(fd, b"kept\r\n")


def journal_order_timing(shell, home):
    (home / "rows").write_text(": imported-other\n")
    rc = home / "rc"
    rc.write_text(r"""PS1='tonari$ '
snapshot() { printf '\n<recall>%s</recall>\n' "$READLINE_LINE"; }
bind -x '"\C-t":snapshot'
""")
    with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
        os.write(fd, b": oldest-match\r")
        read_until(fd, PROMPT)
        for i in range(128):
            os.write(fd, f": journal-{i}\r".encode())
            read_until(fd, PROMPT)
            os.write(fd, b"history -r rows\r")
            read_until(fd, PROMPT)
        start = time.perf_counter_ns()
        os.write(fd, b"\x12oldest-match\x05\x14")
        read_until(fd, b"<recall>: oldest-match</recall>")
        return (time.perf_counter_ns() - start) / 1e6


def forward_search_timings(shells, home, samples):
    rows = home / "forward-rows"
    rc = home / "forward-timing-rc"
    locale = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
    rc.write_text(f"export LC_ALL={locale}\n" + r"""PS1='tonari$ '
unset HISTFILE
HISTSIZE=20000
history -r forward-rows
bind '"\C-xf":forward-search-history'
""")
    for count in (1000, 2000, 4000):
        rows.write_text(": origin-event\n" + ": regular-event\n" * count + ": wanted-finish\n")
        for shell in shells:
            values = []
            for i in range(samples + 1):
                with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
                    os.write(fd, b"\x1b<")
                    read_until(fd, b"origin-event")
                    start = time.perf_counter_ns()
                    os.write(fd, b"\x18fwanted")
                    read_until(fd, b"-finish")
                    if i:
                        values.append((time.perf_counter_ns() - start) / 1e6)
            print(f"forward search {count} {shell} median {statistics.median(values):.3f} ms")


def repeated_forward_timing(shells, home):
    rows = home / "forward-rows"
    rc = home / "forward-timing-rc"
    for count in (64, 128, 256):
        rows.write_text(": origin-event\n" + "".join(
            ": ordinary\n" * 24 + f": hit {chr(0x4e00+i)}\n" for i in range(count)))
        for shell in shells:
            times = []
            for _ in range(5):
                with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
                    os.write(fd, b"\x1b<")
                    read_until(fd, b"origin-event")
                    total = 0
                    for i in range(count):
                        start = time.perf_counter_ns()
                        os.write(fd, b"\x18fhit" if i == 0 else b"\x18f")
                        read_until(fd, chr(0x4e00+i).encode())
                        total += time.perf_counter_ns() - start
                    times.append(total / 1e6)
            print(f"forward {count} matches {shell} median {statistics.median(times):.3f} ms")


def timed_operation(shell, home, case):
    if case == "journal-search-order":
        with tempfile.TemporaryDirectory(dir=home) as scratch:
            return journal_order_timing(shell, Path(scratch))
    if case == "directory-variable":
        rc = home / "variable-rc"
        rc.write_text("PS1='tonari$ '\nR3_TIMED_DIRECTORY=$HOME\n")
        with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT) as fd:
            os.write(fd, b": $R3_TIMED_DI")
            read_until(fd, b"R3_TIMED_DI")
            start = time.perf_counter_ns()
            os.write(fd, b"\t")
            read_until(fd, b"RECTORY/")
            return (time.perf_counter_ns() - start) / 1e6
    if case == "fc-replay":
        setup = "history -s 'echo result'"
        operation = "for ((i=0;i<1000;i++)); do fc -s 1; done 2>/dev/null | wc -l"
    elif case == "history-insert":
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
    for case in ("history-insert", "history-time", "completion-export", "fc-replay", "directory-variable", "journal-search-order"):
        # The pre-fix snapshot inserted a space for a directory-valued variable.
        participants = shells[:2] if case == "directory-variable" else shells
        durations = {shell: [] for shell in participants}
        for i in range(samples + 3):
            start = i % len(participants)
            for shell in participants[start:] + participants[:start]:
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


def startup_checks(shell, home, tonari):
    (home / "env").write_text("echo from-startup\n")
    result = shell_run(shell, home, "echo body\n", BASH_ENV="~/env")
    assert result.stdout == "from-startup\nbody\n"
    (home / ".bashrc").write_text("echo ssh-startup\n")
    ssh_baseline = None
    for flags, extra in [([], {}), (["--posix"], {}), ([], {"POSIXLY_CORRECT": "1"})]:
        env = environment(home, SSH_CLIENT="127.0.0.1 23 45", SHLVL="0", **extra)
        result = subprocess.run([shell, *flags, "-c", "echo body"], cwd=home, env=env,
                                stdin=subprocess.DEVNULL, text=True, capture_output=True,
                                timeout=8, check=True)
        if ssh_baseline is None:
            ssh_baseline = result.stdout
            assert ssh_baseline in ("body\n", "ssh-startup\nbody\n"), result
            if tonari:
                assert ssh_baseline == "ssh-startup\nbody\n", result
        assert result.stdout == ssh_baseline, (flags, result)
    for flags, extra, test in [
        (["+o", "posix"], {"POSIXLY_CORRECT": "1"}, "shopt -qo posix"),
        (["+O", "nullglob"], {"BASHOPTS": "nullglob"}, "shopt -q nullglob"),
    ]:
        result = subprocess.run([shell, *flags, "-c", test], cwd=home,
                                env=environment(home, **extra), capture_output=True, timeout=8)
        assert result.returncode == 0, (flags, result)
    for flag, name in [("D", "_DefaultCmD_"), ("E", "_EmptycmD_"), ("I", "_InitialWorD_")]:
        script = f'compopt +{flag}; echo $?; complete -{flag} -W hello; compopt +{flag}'
        result = shell_run(shell, home, script)
        assert result.stdout.splitlines()[0] == "1" and result.stdout.endswith(f" -{flag}\n"), result
        assert f"{name}: no completion specification" in result.stderr, result
    for setup, status in [("", 0), ("complete -r;", 0),
                          ("complete -W one foo; complete -r foo;", 1),
                          ("complete -W one foo; complete -r;", 1)]:
        result = shell_run(shell, home, setup + 'complete -r absent; echo $?')
        assert result.stdout == f"{status}\n", (setup, result)
        assert ("absent: no completion specification" in result.stderr) == bool(status), result
    result = shell_run(shell, home, "HOSTFILE=; compgen -A hostname local; echo status=$?")
    assert result.stdout == "status=1\n", result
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
    script = ("history -s 'echo x'; history -s 'echo middle'; history -s 'echo last'; "
              "fc -ln 999999; fc -s x=y y=z 1 3; fc -s 1 ignored=word")
    result = shell_run(shell, home, script)
    assert result.stdout.splitlines() == ["\t echo x", "\t echo middle", "\t echo last", "z", "x"], result
    result = shell_run(shell, home, "TZ=UTC; export TZ; printf '%(%s)T\n' 999999999999999999")
    assert result.stdout.strip() == "0", result
    quoted = '"`echo ' + "'!!'" + '`"'
    script = "history -s previous\nhistory -p " + shlex.quote(quoted)
    assert shell_run(shell, home, script).stdout.strip() == quoted
    if not Path("/usr/share/bashdb/bashdb-main.inc").exists():
        probe = shell_run(shell, home, "shopt -p extdebug; echo flags=$-",
                          BASHOPTS="extdebug")
        assert "shopt -u extdebug" in probe.stdout and "cannot start debugger" in probe.stderr, probe
    if sys.platform.startswith("linux"):
        utc = ("export TZ=JST-9 LC_ALL=C; "
               "printf '%(%03%s|%10%13|%05s|%08z|%_8z|%:z)T\n' -3; "
               "printf '%(%05Y|%_8Y)T' -62198755200")
        zone = "+0000900|   +0900" if tonari else "0000000+00000900|       +     900"
        assert shell_run(shell, home, utc).stdout == (
            f"00%s|         %13|{'-0003' if tonari else '000-3'}|{zone}|%:z\n"
            "-0001|      -1")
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
            startup_checks(shell.resolve(), home, shell == args.tonari)
            history_checks(shell.resolve(), home)
            history_operands(shell.resolve(), home)
            if shell == args.tonari:
                persisted_replay(shell.resolve(), home)
            editor_checks(shell.resolve(), home, shell == args.tonari)
            callback_keys(shell.resolve(), home, shell == args.tonari)
            nested_completion(shell.resolve(), home)
            vi_checks(shell.resolve(), home)
            vi_motion_checks(shell.resolve(), home)
            forward_search_checks(shell.resolve(), home)
            journal_search_check(shell.resolve(), home, shell == args.tonari)
            print(f"startup/history/editor {shell}: passed")
    if args.timing:
        with tempfile.TemporaryDirectory() as temp:
            searchable = [args.tonari.resolve(), args.bash.resolve()]
            forward_search_timings(searchable, Path(temp), args.timing)
            repeated_forward_timing(searchable, Path(temp))
            timings([s.resolve() for s in [args.bash, args.tonari, args.previous] if s],
                    Path(temp), args.timing)
            if args.previous:
                editor_timings(args.tonari.resolve(), args.previous.resolve(), Path(temp), args.timing)


if __name__ == "__main__":
    main()

"""Exercise variable scopes, builtin output and terminal reads in an isolated shell."""
import argparse
import os
from pathlib import Path
import pty
import select
import signal
import statistics
import subprocess
import tempfile
import termios
import time


CASES = {
    "dynamic-subject": """
        RANDOM=37; a=$RANDOM
        for op in trim case slice replace quote; do
            RANDOM=37
            case $op in
                trim) x=${RANDOM#q};;
                case) x=${RANDOM^^};;
                slice) x=${RANDOM:0};;
                replace) x=${RANDOM/q/r};;
                quote) x=${RANDOM@Q};;
            esac
            [[ $op == quote ]] && a="'$a'"
            [[ $x == "$a" ]]; echo "$op:$?"
        done""",
    "prefix-source": 'v=outer; f(){ v=prefix . ./local.sh; echo "$v"; }; f; declare -p v',
    "prefix-unset": 'v=outer; f(){ local v=inner; v=prefix unset v; echo "$v"; }; f; declare -p v',
    "local-exported-array": 'export X=outer; f(){ local X=(a b); printenv X; echo "$?"; }; f; echo "$X"',
    "mapfile-import": 'mapfile -t -O 1 IMPORTED < rows; declare -p IMPORTED',
    "mapfile-limit-import": 'mapfile -t -O 1 -n 1 IMPORTED < rows; declare -p IMPORTED',
    "mapfile-callback": 'cb(){ unset dest; declare -gn dest=other; }; mapfile -t -c 1 -C cb dest < rows; declare -p dest other',
    "mapfile-retarget": """
        for cmd in mapfile readarray; do
            a=(old); b=(keep keep keep); declare -n r=a
            cb(){ declare -gn r=b; }
            if [[ $cmd == mapfile ]]; then quantum=1; else quantum=2; fi
            $cmd -t -c "$quantum" -C cb r < rows; echo "$?"
            declare -p r a b
            unset -n r
        done""",
    "mapfile-retarget-readonly": """
        a=(old); readonly -a b=(keep); declare -n r=a
        cb(){ declare -gn r=b; }
        { mapfile -t -c1 -C cb r; echo "$?"; read -r next; echo "$next"; } < rows
        declare -p r a b""",
    "mapfile-dirstack": """
        fixture=$PWD/rows
        for mode in plain origin bounded callback; do (
            cd /; pushd -n /saved >/dev/null
            case $mode in plain) opts=();; origin) opts=(-O 1);;
                bounded) opts=(-O 1 -n 2);; callback) opts=(-O 1 -c1 -C inspect);; esac
            inspect(){ dirs +1; }
            declare -au DIRSTACK
            mapfile -t "${opts[@]}" DIRSTACK < "$fixture"; echo "$?"
            dirs -p; declare -p DIRSTACK
        ); done""",
    "mapfile-dirstack-bindings": """
        fixture=$PWD/rows
        for mode in readonly ordinary; do (
            cd /; pushd -n /saved >/dev/null
            if [[ $mode == readonly ]]; then readonly -a DIRSTACK; else unset DIRSTACK; fi
            declare -n r=DIRSTACK
            { mapfile -t -O 1 r; echo "$?"; read -r next; echo "$?:$next"; } < "$fixture"
            dirs -p; declare -p DIRSTACK
        ); done""",
    "readonly": 'readonly v=OK; declare -u v 2>/dev/null; echo "$?"; declare -p v',
    "function-attributes": 'f(){ :; }; g(){ :; }; declare -fxr f; declare -Fx; declare -Fr; declare -pF f g',
    "local-arrays": 'f(){ local x=old; local -a x; local y=old; local -A y; declare -p x y; };f',
    "export-tombstone": 'unset v; export -n v; declare -p v 2>/dev/null; echo "$?"',
    "global-posix": 'f(){ declare -g POSIXLY_CORRECT=1; }; f; shopt -po posix',
    "posix-array-prefix": 'set -o posix; declare -a a; a=value :; declare -p a',
    "read-invalid-name": 'exec 3< rows; read -u3 a 1invalid 2>/dev/null; echo "$?:$a"; read -u3 b; echo "$b"',
    "read-array-name-order": """
        for args in '-ra 1bad' '-ra 1bad -t0' '-ra good 1bad'; do
            { read $args; echo "status:$?"; read -r next; echo "next:$next"; } < rows
        done""",
    "read-fd": 'exec 3< rows; read -u " 3 " a; echo "$?:$a"',
    "printf-escape": r"""printf '\%s|%s\n' one two""",
    "printf-precision": r"""printf '%.2147483648s|%.2147483648c\n' one x""",
    "localized-error": r"""LC_NUMERIC=de_DE.UTF-8 printf "first\nvalue=%'.1f\n" invalid 2>/dev/null; echo "rc:$?" """,
    "c-locale-listing": 'declare -A m=([é]=é); declare -a a=(é); v=é; LC_ALL=C declare -p m a v',
    "getopts-element": 'declare -n OPTARG="a[1]"; a=(x y z); getopts a name -a; echo "${a[0]}:${a[1]-missing}:${a[2]}:$OPTARG"; declare -p OPTARG',
    "getopts-reference": 'declare -n OPTARG=dest; getopts a:b opt -a word -b; getopts a:b opt -a word -b; declare -p OPTARG dest',
    "attributed-append": 'declare -ai a=(2); a+=(a[0]+1); a+=(a[1]*3); declare -p a',
    "local-array-type": 'declare -A m=([k]=v); f(){ local -a m=(a b); declare -p m; }; f; declare -p m',
    "unset-array-state": 'declare u[-1]=x 2>/dev/null; declare -a v; declare v[-1]=x 2>/dev/null; declare -p u v',
    "nameref-index": 'declare -n v; v[0]=word; echo unexpected',
    "prefix-targets": 'x=p printf -v x result; declare -p x; unset x; x=p getopts a x -a; declare -p x',
    "live-declare-key": 'declare BASH_ALIASES[aa]=word; alias aa; declare BASH_CMDS[mycmd]=/bin/echo; hash -t mycmd',
    "nonfatal-declaration": 'readonly b=1; f(){ local b=(x); echo "in:$?"; };f; echo "out:$?"',
    "invalid-conversion": 'a=(1); declare -A a=(); echo unexpected',
    "prefix-posix": 'POSIXLY_CORRECT=1 :; shopt -po posix; echo "$POSIXLY_CORRECT"',
    "invalid-export-arithmetic": 'declare -i i; export i=1+; echo unexpected',
    "invalid-printf-arithmetic": 'declare -i i; printf -v i %s 1+; echo unexpected',
    "extra-exit-args": 'exit 7 0; echo unexpected',
    "extra-return-args": 'f(){ return 7 0; echo unexpected; }; f; echo after',
    "builtin-help": 'let --help >/dev/null; echo "$?:${help-unset}"; cd --help >/dev/null; echo "$?"; echo --help',
    "subshell-counter": 'BASH_SUBSHELL=5; (echo "$BASH_SUBSHELL"); echo "$BASH_SUBSHELL"; unset BASH_SUBSHELL; BASH_SUBSHELL=9; (echo "$BASH_SUBSHELL")',
    "clock-assignment": 'BASHPID=4242; [[ $BASHPID == $$ ]]; echo "$?"; unset BASHPID; BASHPID=word; echo "$BASHPID"',
    "option-restore": 'BASH_COMPAT=4.2; g(){ unset BASH_COMPAT; }; f(){ local BASH_COMPAT=4.3; g; shopt -p compat42 compat43; }; f',
    "glob-binding": """
        cd patterns
        declare -a GLOBIGNORE=('*.o')
        show(){ echo *; }
        show
        f(){ local GLOBIGNORE='*.c'; declare -ga GLOBIGNORE=('*.h'); show; }
        f; show
        declare -n filter=GLOBIGNORE
        filter=('*.c'); show
        unset 'GLOBIGNORE[0]'; show
        GLOBIGNORE=('*.o'); GLOBIGNORE=(''); show
        GLOBIGNORE=(); show
        unset GLOBIGNORE
        declare -A GLOBIGNORE=([0]='*.o'); show
        GLOBIGNORE[0]='*.h'; show
        unset 'GLOBIGNORE[0]'; show
        unset GLOBIGNORE
        pattern='*.o'; declare -n GLOBIGNORE=pattern
        scoped(){ local pattern='*.c'; local GLOBIGNORE='*.h'; show; }
        scoped; show""",
    "option-binding": """
        declare -a IGNOREEOF=([2]=3)
        f(){ local IGNOREEOF; shopt -po ignoreeof; }
        shopt -po ignoreeof; f; shopt -po ignoreeof
        declare -a POSIXLY_CORRECT=()
        shopt -po posix; unset POSIXLY_CORRECT; shopt -po posix
        BASH_COMPAT=42; declare -a BASH_COMPAT; shopt -p compat42""",
    "setting-attributes": """
        for mode in '' posix; do (
            if [[ $mode = posix ]]; then set -o posix; fi
            for command in 'readonly' 'export' 'readonly -a' 'export -a' 'declare' 'declare -r'; do (
                GLOBIGNORE=foo; shopt -u dotglob; $command GLOBIGNORE; shopt -p dotglob
            ); (
                unset GLOBIGNORE; shopt -s dotglob; $command GLOBIGNORE; shopt -p dotglob
            ); done
        ); done
        (set -o posix; shopt -u expand_aliases; readonly POSIXLY_CORRECT; shopt -p expand_aliases)
        (ignoreeof=4; unset IGNOREEOF; readonly ignoreeof; shopt -po ignoreeof)
        (hash ls; readonly PATH; hash -t ls)
        (declare -a POSIXLY_CORRECT=([2]=x); set -o posix; declare -p POSIXLY_CORRECT
         set +o posix; echo "${POSIXLY_CORRECT[2]-absent}")""",
    "unset-glob-nameref": """
        cd patterns
        a=('*.o'); declare -n middle='a[0]'; declare -n GLOBIGNORE=middle
        unset GLOBIGNORE; echo "${a[0]-absent}"; echo *
        unset -n GLOBIGNORE; shopt -s dotglob; echo *""",
    "array-path-element": 'hash ls; PATH[0]=/usr/bin; hash -t ls 2>/dev/null; echo $?; command -v ls; echo $?',
    "help-wrappers": 'builtin --help >/dev/null; echo $?; command --help >/dev/null; echo $?; builtin let --help >/dev/null; echo "$?:${help-u}"',
    "initial-pipeline": 'declare -p PIPESTATUS 2>/dev/null; echo $?; declare -p PIPESTATUS',
    "function-scope": 'v=${ echo "[${FUNCNAME[*]}] ${#FUNCNAME[@]}"; declare -p FUNCNAME; }; echo "$v"',
    "protected-arithmetic": '(( GROUPS[0]=5, x=1 )); echo "$? x=${x-u}"',
    "self-reference-loop": 'declare -n r=x; for r in r; do echo body; done; declare -p r',
    "printf-borrow": 'declare -i n; printf -v n %s "3+4"; x=outside; u=$(printf -v "x[0]" %s inner); echo "$n:$x:$u"',
    "array-path": 'hash ls; PATH=(/usr/bin); hash -t ls 2>/dev/null; echo $?; command -v env; echo $?',
    "bind-shell-escapes": r'''bind -x '"\C-t": "a\\b\"c"' 2>/dev/null
        bind -X 2>/dev/null
        saved=$(bind -X 2>/dev/null); bind -r '\C-t' 2>/dev/null
        bind -x "$saved" 2>/dev/null; bind -X 2>/dev/null''',
    "bind-translated-shell-command": r'''bind -x '"\C-t" "before\dafter"' 2>/dev/null; bind -X 2>/dev/null
        bind -x '"\C-t" "before\x00after"' 2>/dev/null; bind -X 2>/dev/null''',
    "fc-temp-fallback": """TMPDIR=$PWD/missing-directory
        edit(){ echo 'echo edited' > "$1"; }
        history -s 'echo seed'; fc -e edit; echo $?""",
    "shared-named-here": """printf -v pad '%8192s' x
        exec {fd}<<<"$pad"; IFS= read -ru "$fd" -N 5 head
        tail=$(cat <&"$fd" | wc -c); echo "${#head}:$((tail))"; exec {fd}<&-""",
    "regular-inputrc": r'''printf '%s\n' '"\C-xj": "XY"' > regular.inputrc
        ln -sf regular.inputrc linked.inputrc
        bind -f ./linked.inputrc 2>/dev/null; bind -f /dev/null 2>/dev/null
        bind -s 2>/dev/null | grep XY''',
    "argv0-unset": 'unset BASH_ARGV0; BASH_ARGV0=word; echo "$0:$BASH_ARGV0"',
}


def bounded_input(shell, env, cwd, flag):
    delim = " -d :" if flag == "-d" else " " + flag + " 1"
    pid, master = pty.fork()
    if pid == 0:
        os.chdir(cwd)
        os.execve(shell, [str(shell), "--norc", "-c",
                  f'read -p READY{delim} v; printf "<%s>" "$v"'], env)
    reaped = False
    try:
        output = bytearray()
        deadline = time.monotonic() + 4
        def receive(marker):
            while marker not in output:
                if not select.select([master], [], [], max(0, deadline - time.monotonic()))[0]:
                    raise TimeoutError((shell, flag, bytes(output)))
                data = os.read(master, 4096)
                if not data:
                    raise EOFError((shell, flag, bytes(output)))
                output.extend(data)
        old = termios.tcgetattr(master)
        receive(b"READY")
        # GNU Bash may print its prompt before changing ICANON.
        while termios.tcgetattr(master)[3] & termios.ICANON:
            if time.monotonic() >= deadline:
                raise TimeoutError((shell, flag, "canonical mode"))
            time.sleep(.001)
        os.write(master, b"a:" if flag == "-d" else b"a")
        receive(b"<a>")
        _, status = os.waitpid(pid, 0)
        reaped = True
        assert os.waitstatus_to_exitcode(status) == 0
        restored = termios.tcgetattr(master)
        # Darwin sets PENDIN when canonical mode is restored.
        mask = ~getattr(termios, "PENDIN", 0)
        assert (old[3] & mask, old[6]) == (restored[3] & mask, restored[6]), (shell, flag)
    finally:
        if not reaped:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)
        os.close(master)


def terminal_signals(shell, env, cwd):
    def until(check):
        deadline = time.monotonic() + 4
        while time.monotonic() < deadline:
            value = check()
            if value:
                return value
            time.sleep(.005)
        raise TimeoutError((shell, read, sig))

    for read, answer in (("read -sn1 v", b"X"), ("read -ep READY v", b"X\n")):
        for sig in (signal.SIGTERM, signal.SIGINT, signal.SIGHUP, signal.SIGTSTP):
            master, slave = pty.openpty()
            def flags():
                modes = termios.tcgetattr(slave)
                return modes[3] & ~getattr(termios, "PENDIN", 0), modes[6]
            original = flags()
            # A distinct non-orphaned process group receives normal job-control stops.
            proc = subprocess.Popen([shell, "--norc", "-c", read + '; echo "result=$v"'],
                                    stdin=slave, stdout=slave, stderr=slave, cwd=cwd,
                                    env=dict(env, INPUTRC="/dev/null", TERM="xterm"),
                                    process_group=0)
            try:
                until(lambda: not flags()[0] & termios.ECHO)
                proc.send_signal(sig)
                if sig == signal.SIGTSTP:
                    status = until(lambda: os.waitpid(proc.pid, os.WUNTRACED | os.WNOHANG)[1])
                    assert os.WIFSTOPPED(status) and os.WSTOPSIG(status) == sig
                    assert flags() == original, (read, sig)
                    proc.send_signal(signal.SIGCONT)
                    until(lambda: not flags()[0] & termios.ECHO)
                    os.write(master, answer)
                    assert proc.wait(timeout=4) == 0
                else:
                    assert proc.wait(timeout=4) == -sig, (read, sig, proc.returncode)
                assert flags() == original, (read, sig)
                output = bytearray()
                while select.select([master], [], [], 0)[0]:
                    output.extend(os.read(master, 4096))
                if read.startswith("read -e"):
                    assert output.count(b"\x1b[?2004h") == output.count(b"\x1b[?2004l")
                if sig == signal.SIGTSTP:
                    assert b"result=X" in output, output
            finally:
                if proc.poll() is None:
                    proc.kill()
                    proc.wait(timeout=4)
                os.close(slave)
                os.close(master)


def nested_terminal_read(shell, env, cwd):
    master, slave = pty.openpty()
    original = termios.tcgetattr(slave)[3]
    source = """trap 'read -n1 -p NESTED value; echo "<$value>"' TERM
        trap '' HUP; read -sn1 -p OUTER value; echo "[$value]" """
    proc = subprocess.Popen([shell, "--norc", "-c", source], stdin=slave, stdout=slave,
                            stderr=slave, cwd=cwd, env=env, process_group=0)
    def receive(marker):
        output = bytearray()
        deadline = time.monotonic() + 4
        while marker not in output:
            if not select.select([master], [], [], max(0, deadline - time.monotonic()))[0]:
                raise TimeoutError((marker, output))
            output.extend(os.read(master, 4096))
    try:
        receive(b"OUTER")
        proc.send_signal(signal.SIGHUP)
        proc.send_signal(signal.SIGTERM)
        receive(b"NESTED")
        assert termios.tcgetattr(slave)[3] & termios.ECHO
        os.write(master, b"A")
        receive(b"<A>")
        deadline = time.monotonic() + 4
        while termios.tcgetattr(slave)[3] & termios.ECHO:
            assert time.monotonic() < deadline
            time.sleep(.005)
        os.write(master, b"B")
        receive(b"[B]")
        assert proc.wait(timeout=4) == 0
        assert (termios.tcgetattr(slave)[3] ^ original) & (termios.ECHO | termios.ICANON) == 0
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait(timeout=4)
        os.close(slave)
        os.close(master)


def terminal_completion_traps(shell, env, cwd):
    for sig, setup, callback in (
        (signal.SIGTERM, "trap : TERM", "trap - TERM"),
        (signal.SIGTERM, ":", "trap : TERM; trap - TERM"),
        (signal.SIGTSTP, "trap : USR1", 'kill -TSTP "$$"; :'),
        (signal.SIGTSTP, "trap : USR1", """kill -TSTP "$$"; trap '' TSTP"""),
        (signal.SIGTSTP, "trap : USR1", 'kill -TSTP "$$"; read -t .05 nested'),
    ):
        master, slave = pty.openpty()
        original = termios.tcgetattr(slave)[3]
        source = (setup + "; complete_it(){ " + callback
                  + "; echo CALLBACK >&2; COMPREPLY=(yes); }; complete -F complete_it cmd; "
                    "read -E -p READY v; echo accepted")
        proc = subprocess.Popen([shell, "--norc", "-c", source], stdin=slave, stdout=slave,
                                stderr=slave, cwd=cwd, env=dict(env, TERM="xterm", INPUTRC="/dev/null"),
                                process_group=0)
        def receive(marker):
            output = bytearray()
            deadline = time.monotonic() + 4
            while marker not in output:
                if not select.select([master], [], [], max(0, deadline - time.monotonic()))[0]:
                    raise TimeoutError((marker, output))
                output.extend(os.read(master, 4096))
        try:
            receive(b"READY")
            os.write(master, b"cmd a\t")
            if sig == signal.SIGTERM:
                receive(b"CALLBACK")
                proc.send_signal(sig)
                assert proc.wait(timeout=4) == -sig
            else:
                deadline = time.monotonic() + 4
                while not (status := os.waitpid(proc.pid, os.WUNTRACED | os.WNOHANG)[1]):
                    assert time.monotonic() < deadline
                    time.sleep(.005)
                assert os.WIFSTOPPED(status) and os.WSTOPSIG(status) == sig
            assert (termios.tcgetattr(slave)[3] ^ original) & (termios.ECHO | termios.ICANON) == 0
            if sig == signal.SIGTSTP:
                proc.send_signal(signal.SIGCONT)
                receive(b"CALLBACK")
                os.write(master, b"\n")
                assert proc.wait(timeout=4) == 0
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=4)
            os.close(slave)
            os.close(master)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("shell", type=Path)
    parser.add_argument("bash", type=Path)
    parser.add_argument("--before", type=Path)
    parser.add_argument("--runs", type=int, default=5)
    args = parser.parse_args()
    current, bash = (p.resolve() for p in (args.shell, args.bash))
    with tempfile.TemporaryDirectory() as folder:
        root = Path(folder)
        (root / "local.sh").write_text("local v=inside\n")
        (root / "rows").write_text("one two\nnext\n")
        patterns = root / "patterns"
        patterns.mkdir()
        for name in (".config", "main.c", "main.h", "main.o"):
            (patterns / name).touch()
        env = dict(HOME=folder, TMPDIR=folder, HISTFILE="/dev/null", PATH="/usr/bin:/bin",
                   TERM="dumb", LC_CTYPE="C", LC_COLLATE="C", LC_MESSAGES="C", LANG="C", IMPORTED="base")
        def execute(shell, source):
            return subprocess.run([shell, "--noprofile", "--norc", "-c", source, "shell"],
                                  env=env, cwd=root, capture_output=True, timeout=10)
        for name, source in CASES.items():
            reference, result = (execute(s, source) for s in (bash, current))
            if name == "printf-precision":
                # An unrepresentable precision makes libc printf platform-specific.
                # The precision exceeds the length of each finite operand.
                assert (result.returncode, result.stdout) == (0, b"one|x\n")
                continue
            if name == "localized-error" and b"," not in reference.stdout:
                # A hosted Linux image may omit this locale from its libc archive.
                assert result.returncode == 0 and result.stdout == b"first\nvalue=0,0\nrc:1\n", result
                continue
            assert (result.returncode, result.stdout) == (reference.returncode, reference.stdout), (
                name, reference.stdout, result.stdout, result.stderr)
        terminal_signals(current, env, root)
        nested_terminal_read(current, env, root)
        terminal_completion_traps(current, env, root)
        # The editor reopens its private file even when umask masks owner permissions.
        result = execute(current, "umask 777; " + CASES["fc-temp-fallback"])
        assert (result.returncode, result.stdout) == (0, b"edited\n0\n"), result
        # A callback may install a keyed array. Preserve the newly declared keys.
        assoc = execute(current, """cb(){ unset a; declare -gA a=([key]=keep); }
            { mapfile -t -c1 -C cb a; echo "$?"; read -r next; echo "$next"; } < rows
            echo "${a[key]}:${#a[@]}" """)
        assert (assoc.returncode, assoc.stdout) == (0, b"1\nnext\nkeep:1\n"), assoc
        assert b"not an indexed array" in assoc.stderr, assoc
        # set and dirs should report the same saved directory immediately after mapfile.
        for call in ("mapfile -O1 -t DIRSTACK", "mapfile -O1 -tc1 -C retarget ref"):
            stack = execute(current, f"""cd /; pushd -n saved >/dev/null; declare -n ref=ordinary
                retarget() {{ declare -gn ref=DIRSTACK; }}
                {call} <<< row; set | grep '^DIRSTACK='; dirs +1""")
            assert (stack.returncode, stack.stdout) == (0, b'DIRSTACK=([0]="/" [1]="row")\nrow\n'), stack
        (root / "bad-rows").write_bytes(b"updated\nunused\n\xff\n")
        prefix = execute(current, """pushd -n saved >/dev/null
            mapfile -O1 -t DIRSTACK < bad-rows; echo "$?"; dirs +1""")
        assert (prefix.returncode, prefix.stdout) == (0, b"1\nupdated\n"), prefix
        assert b"expected UTF-8 input" in prefix.stderr, prefix
        for command in ("mapfile -t", "mapfile -tn1", "mapfile -t -O0",
                        "mapfile -t -O0 -n1", "read -ra"):
            filtered = execute(current, f"""cd patterns; GLOBIGNORE=('*.o')
                {command} GLOBIGNORE <<< '*.h'; echo *
                {command} GLOBIGNORE </dev/null; echo *""")
            after_empty = b".config main.c main.o" if "-O0" in command else b"main.c main.h main.o"
            assert (filtered.returncode, filtered.stdout.splitlines()) == (
                0, [b".config main.c main.o", after_empty]), (command, filtered)
        for options in ("", "-n1", "-O1", "-O1 -n1"):
            settings = execute(current, f"""set +o posix; unset IGNOREEOF; BASH_COMPAT=4.2
                mapfile {options} POSIXLY_CORRECT </dev/null; shopt -po posix
                mapfile {options} IGNOREEOF </dev/null; shopt -po ignoreeof
                mapfile {options} BASH_COMPAT </dev/null; shopt -p compat42""")
            assert settings.stdout.splitlines() == [
                b"set -o posix", b"set -o ignoreeof", b"shopt -u compat42",
            ], (options, settings)
        callback_glob = execute(current, """cd patterns; GLOBIGNORE=('*.o'); seen(){ echo *; }
            mapfile -t -c1 -C seen GLOBIGNORE <<< $'*.h\\nunused'; echo *""")
        assert callback_glob.stdout.splitlines() == [
            b"main.c main.h main.o", b".config main.c main.o", b".config main.c main.o",
        ], callback_glob
        # Removing the filter through a reference must also expose the file.
        # GNU Bash 5.3.20 leaves the old pattern active after clearing index zero.
        indirect = execute(current, """cd patterns; GLOBIGNORE=('*.o')
            declare -n filter=GLOBIGNORE; unset 'filter[0]'
            echo "${GLOBIGNORE[0]-absent}"; echo *""")
        assert (indirect.returncode, indirect.stdout) == (0, b"absent\nmain.c main.h main.o\n"), indirect
        live_filter = execute(current, """cd patterns
            patterns=('*.o' '*.h'); i=0
            declare -n selected='patterns[i]'; declare -n GLOBIGNORE=selected
            echo *; shopt -u dotglob; echo *
            i=1; echo *; patterns[1]='*.c'; echo *
            declare -n selected='patterns[0]'; echo *
            unset patterns; echo *; shopt -p dotglob
            unset -n GLOBIGNORE; shopt -s dotglob; echo *""")
        assert (live_filter.returncode, live_filter.stdout.splitlines()) == (0, [
            b".config main.c main.h", b"main.c main.h", b".config main.c main.o",
            b".config main.h main.o", b".config main.c main.h", b"main.c main.h main.o",
            b"shopt -u dotglob", b".config main.c main.h main.o",
        ]), live_filter
        for index in ("b[]", "b[-1]", "b[@]"):
            setup = f"a=(foo bar); i='{index}'; declare -n GLOBIGNORE='a[i]'; "
            direct = execute(current, setup + "echo done")
            extra = execute(current, setup + ":; :; printf %s * >/dev/null; echo done")
            assert direct.stderr.count(b"bad array subscript") == 1, (index, direct)
            assert (extra.returncode, extra.stdout, extra.stderr) == (0, b"done\n", direct.stderr), (index, extra)
        # Invalid arithmetic names still yield the ordinary index-zero fallback.
        # Polling suppresses the warning but must install the computed filter.
        fallback = execute(current, """cd patterns
            a=(main.c main.o); i=1; declare -n GLOBIGNORE='a[i]'
            i='b[]'; echo "$GLOBIGNORE"; echo *; :; echo *""")
        assert fallback.returncode == 0 and fallback.stdout == (
            b"main.c\n.config main.h main.o\n.config main.h main.o\n"
        ), fallback
        assert fallback.stderr.count(b"bad array subscript") == 1, fallback
        for target in ("RANDOM", "a[RANDOM%2]", "a[i%2]", "a[r%2]", "nested"):
            sample = ("RANDOM=42; a=(foo bar); i=RANDOM; declare -n r=i; "
                      f"declare -n nested='a[r%2]'; declare -n GLOBIGNORE='{target}'; ")
            for shell in (current, bash):
                direct = execute(shell, sample + 'echo "$RANDOM $RANDOM"')
                extra = execute(shell, sample + 'x=plain; :; :; printf %s * >/dev/null; echo "$RANDOM $RANDOM"')
                assert direct.returncode == extra.returncode == 0, (target, direct, extra)
                assert extra.stdout == direct.stdout and direct.stdout.split()[0].isdigit(), (target, direct, extra)
        for shell in (current, bash):
            for fd in (0, 7):
                probe = execute(shell, f"read -u{fd} bad-name {fd}<&-")
                assert probe.returncode == 1 and b"invalid file descriptor" in probe.stderr, probe
            probe = execute(shell, "read -t 0 bad-name 0<&-")
            assert (probe.returncode, probe.stderr) == (1, b""), probe
        for mode, failed in (("set +o posix", 1), ("set -o posix", 2)):
            cd = execute(current, f"""{mode}; old=$PWD; cd -Pe missing; echo "$?"
                unset OLDPWD; cd -Pe -; echo "$?"; cd -Pe ''; echo "$?"
                cd -Pe .; echo "$?"; [[ $PWD == "$old" ]]""")
            assert (cd.returncode, cd.stdout) == (0, f"{failed}\n{failed}\n{failed}\n0\n".encode()), cd
        # A later pipeline stage can succeed even if the listing aborted.
        for shell in (current, bash):
            listing = execute(shell, """set > before; echo "first:$?"
                false; set > after; echo "next:$?"
                grep -c '^PIPESTATUS=' before
                grep '^PIPESTATUS=' after""")
            assert listing.returncode == 0 and listing.stderr == b"", listing
            assert listing.stdout == b'first:0\nnext:0\n0\nPIPESTATUS=([0]="1")\n', listing
        # Each Tonari expansion consumes one value. GNU 5.3.20 returns the
        # same subject but advances its generator once more after expansion.
        sequence = execute(current, 'RANDOM=37; a=$RANDOM; b=$RANDOM; RANDOM=37; '
                           'x=${RANDOM#q}; y=$RANDOM; [[ $a == "$x" && $b == "$y" ]]')
        assert sequence.returncode == 0, sequence
        for shell in (current, bash):
            for flag in ("-n", "-N", "-d"):
                bounded_input(shell, env, root, flag)
        print(f"{len(CASES)} state cases, terminal signal restoration and PTY reads passed")
        if args.before:
            shells = (args.before.resolve(), current, bash)
            def measure(label, n, source, expected, previous=None):
                times = {shell: [] for shell in shells}
                for run in range(args.runs + 1):
                    for shell in shells[run % 3:] + shells[:run % 3]:
                        start = time.perf_counter_ns()
                        result = execute(shell, source)
                        elapsed = (time.perf_counter_ns() - start) / 1e6
                        valid = (expected, previous) if shell == shells[0] else (expected,)
                        assert result.returncode == 0 and result.stdout in valid, (label, shell, result)
                        if run:
                            times[shell].append(elapsed)
                print(label, n, *(f"{statistics.median(times[s]):.3f}" for s in shells), flush=True)

            for n in (1000, 2000, 4000):
                measure("mapfile-upper-origin", n,
                        f'declare -au a; for ((i=0;i<{n};i++)); do mapfile -t -O "$i" a <<< row; done; '
                        'echo "${#a[@]}:${a[0]}:${a[-1]}"', f"{n}:ROW:ROW\n".encode())
            measure("mapfile-callback-nameref", 500,
                    'cb(){ declare -gn r=b; }; for ((i=0;i<500;i++)); do '
                    'declare -n r=a; mapfile -t -c1 -C cb r < rows; done; '
                    'echo "${#a[@]}:${b[*]}"', b"0:one two next\n", b"2:\n")
            n = 32000
            (root / "many-rows").write_text("word\n" * n)
            for count in (1, 100):
                load = "mapfile -O1 -t DIRSTACK < many-rows"
                if count > 1:
                    load = f"for ((i=0;i<{count};i++)); do {load}; done"
                measure("mapfile-dirstack-origin", n * count,
                        f'pushd -n saved >/dev/null; {load}; '
                        'echo "$?:${DIRSTACK[1]}:${#DIRSTACK[@]}"; dirs +1',
                        b"0:word:2\nword\n", b"0:saved:2\nsaved\n")
            measure("mapfile-dirstack-bounded", 1000,
                    'pushd -n saved >/dev/null; for ((i=0;i<1000;i++)); do '
                    'mapfile -n1 -O1 -t DIRSTACK < rows; done; '
                    'echo "$?:${DIRSTACK[1]}:${#DIRSTACK[@]}"; dirs +1',
                    b"0:one two:2\none two\n")
            measure("mapfile-final-ordinary", 1, 'mapfile -t a < rows', b"")
            measure("mapfile-replace-filter", 1000,
                    'cd patterns; GLOBIGNORE=main.c; for ((i=0;i<1000;i++)); do '
                    'mapfile -t GLOBIGNORE <<< main.o; mapfile -t GLOBIGNORE <<< main.c; done; echo *',
                    b".config main.h main.o\n")
            for flag, body in (("-ai", 'a+=($i)'), ("-al", 'a+=(AbC)'), ("-Ai", 'a+=([k$i]=$i)')):
                for n in (500, 1000, 2000):
                    source = f'declare {flag} a; for ((i=0;i<{n};i++)); do {body}; done; echo "${{#a[@]}}"'
                    measure(flag, n, source, f"{n}\n".encode())
            for n in (200, 400, 800):
                # Measure creation separately from repeatedly updating one name.
                measure("printf-create", n,
                        f'for ((i=0;i<{n};i++)); do printf -v "v$i" %s "$i"; done; echo "$v{n-1}"',
                        f"{n-1}\n".encode())
                measure("printf-captured-index", n,
                        f'for ((i=0;i<{n};i++)); do printf -v "v$i" %s "$i"; done; '
                        'a=outer; for ((j=0;j<100;j++)); do x=$(printf -v "a[0]" %s inner); done; '
                        'echo "$a:$x"', b"outer:\n")
            for name in ("filter", "GLOBIGNORE"):
                measure(f"local-{name}", 2000,
                        f"{name}='*.o'; f(){{ local {name}='*.h'; }}; "
                        f'for ((i=0;i<2000;i++)); do f; done; echo "${name}"',
                        b"*.o\n")


if __name__ == "__main__":
    main()

"""Sample an idle shell after releasing state, then repeat in the same process."""
import argparse
import re
import select
import subprocess
import sys
import tempfile
from pathlib import Path

from bench_shell_memory import memory


def cases(root):
    (root / "args").write_text("word\n" * 16384)
    (root / "action").write_text(":\n" * 4096 + "seen=yes\n")
    (root / "single").write_text(":;" * 4096 + "seen=yes")
    (root / "fallback").write_text(":;" * 4096 + "\nseen=yes")
    (root / "event").write_text("echo" + " x" * 32768 + "\n")
    (root / "large").write_text("x" * 524288 + "\n")
    (root / "patterns").write_text(":".join(f"zzprefix{i}" for i in range(4000)) + "\n")
    args = 'mapfile -t rows <args && set -- "${rows[@]}" && unset rows'
    event = 'IFS= read -r row <event && history -s "$row" && unset row'
    select_word = """history -p '!!:$' >out && read -r x <out && [[ $x == x ]]"""
    fired = 'body=$(<action) && trap "$body" USR1 && unset body seen && kill -USR1 $$ && [[ $seen == yes ]]'
    ignore = 'type -P sh >out && read -r path <out && [[ $path == */sh ]]'
    return {
        "shift": (args, 'shift 16383 && [[ $#/$1 == 1/word ]]'),
        "shift-loop": (args, 'for v do shift 16383; break; done; [[ $#/$1 == 1/word ]]'),
        "shift-single": (args, 'while (( $# > 1 )); do shift; done; [[ $1 == word ]]'),
        "trap-remove": (fired, 'trap - USR1 && trap -p USR1 >out && [[ ! -s out ]]'),
        "trap-replace": (fired, 'trap "seen=next" USR1 && kill -USR1 $$ && [[ $seen == next ]]'),
        "trap-single": (fired.replace("<action", "<single") + ' && kill -USR1 $$',
                        'trap - USR1 && trap -p USR1 >out && [[ ! -s out ]]'),
        "trap-fallback": (fired.replace("<action", "<fallback") + ' && kill -USR1 $$',
                          'trap - USR1 && trap -p USR1 >out && [[ ! -s out ]]'),
        "event-delete": (event + ' && ' + select_word, 'history -d -1 && history >out && [[ ! -s out ]]'),
        "event-evict": ('HISTSIZE=10; ' + event + ' && ' + select_word,
                        'HISTSIZE=0; history >out && [[ ! -s out ]]'),
        "event-current": ('HISTSIZE=0; IFS= read -r row <event',
                          """history -p "$row !#:$" >out && unset row && history >rows && [[ ! -s rows && -s out ]]"""),
        "duplicates": ('HISTSIZE=20000; HISTCONTROL=erasedups; history -c; '
                       'for ((i=0;i<16384;i++)); do history -s "h$i"; done',
                       'HISTSIZE=1; history >out && read -r i h <out && [[ $h == h16383 ]]'),
        "search": ('HISTSIZE=10; history -c; IFS= read -r q <large && history -s "echo $q" && '
                   'history -p "!?$q?" >/dev/null && unset q',
                   """history -c && history -s 'echo y' && history -p '!?y?:%' >out && read -r y <out && [[ $y == y ]] && history -c"""),
        "directories": ('for ((i=0;i<2800;i++)); do pushd -n . || exit 3; done >/dev/null',
                        'for ((i=0;i<2800;i++)); do popd -n || exit 3; done >/dev/null; (( ${#DIRSTACK[@]} == 1 ))'),
        "scalar": ('IFS= read -r x <large', '(( x=2 )) && [[ $x == 2 ]]'),
        "dense": ('a=(x y); IFS= read -r "a[1]" <large', '(( a[1]=2 )) && [[ ${a[1]} == 2 ]]'),
        "sparse": ('a[2000000]=x; IFS= read -r "a[2000000]" <large',
                   '(( a[2000000]=2 )) && [[ ${a[2000000]} == 2 ]]'),
        "prefix-env": ("printf -v v '%098304d' 0",
                       """A=$v B=$v C=$v /bin/sh -c 'test "${#A}/${#B}/${#C}" = 98304/98304/98304' && unset v && [[ -z ${A+x} ]]"""),
        "ignore-local": ('IFS= read -r pat <patterns; f(){ local EXECIGNORE=$pat; ' + ignore + '; }',
                         'f && unset pat && [[ -z ${EXECIGNORE+x} ]]'),
        "ignore-indirect": ('declare -n EXECIGNORE=pat; IFS= read -r pat <patterns && ' + ignore,
                            'pat=tiny; [[ $EXECIGNORE == tiny ]]'),
        "export-many": ('f(){ local i; for ((i=0;i<16384;i++)); do local -x "v$i=x"; done; '
                        """/bin/sh -c 'test "$v0/$v16383" = x/x'; }""",
                        'f && [[ -z ${v16383+x} ]]'),
        "regex-history": ('HISTSIZE=1; history -s unique; IFS= read -r v <large; '
                          '[[ $v =~ ^(x+)$ && ${#BASH_REMATCH[1]} == 524288 ]]',
                          'unset v; history -c; [[ y =~ ^(y)$ && ${BASH_REMATCH[1]} == y ]]'),
        "registries": ("for ((i=0;i<4096;i++)); do alias a$i=:; hash -p /bin/sh h$i; complete -W 'a b' c$i || exit 3; done",
                       'unalias -a && hash -r && complete -r && complete -p >out && [[ ! -s out ]]'),
    }


def sample(shell, root, name, steps, repeats):
    marker = 'printf "READY\\n"; IFS= read -r barrier || exit 2'
    blocks = [marker]
    for _ in range(repeats):
        for action in steps:
            blocks.extend([action + ' || exit 3', marker])
    script = root / "witness"
    script.write_text("\n".join([*blocks, "exit 0"]))
    env = dict(PATH="/usr/bin:/bin", HOME=str(root), LC_ALL="C", HISTFILE="/dev/null")
    with tempfile.TemporaryFile() as errors, subprocess.Popen(
        [shell, "--noprofile", "--norc", script], cwd=root, env=env,
        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=errors,
    ) as child:
        try:
            for index in range(1 + repeats * len(steps)):
                if not select.select([child.stdout], [], [], 90)[0] or child.stdout.readline() != b"READY\n":
                    errors.seek(0)
                    raise RuntimeError((shell, name, index, errors.read().decode()))
                rss, pss, footprint, _ = memory(child.pid)
                allocated = None
                if sys.platform == "darwin":
                    report = subprocess.check_output(["/usr/bin/heap", "--noContent", str(child.pid)], timeout=15)
                    allocated = int(re.search(rb"All zones:\s*[\d,]+ nodes \(([\d,]+) bytes\)", report)[1].replace(b",", b""))
                print(shell, name, index, allocated, rss, pss, footprint, sep="\t", flush=True)
                child.stdin.write(b"\n")
                child.stdin.flush()
            child.communicate(timeout=5)
            errors.seek(0)
            error = errors.read()
            if child.returncode or error:
                raise RuntimeError((shell, name, child.returncode, error))
        finally:
            if child.poll() is None:
                child.kill()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", type=Path, nargs="+")
    parser.add_argument("--case", action="append")
    parser.add_argument("--repeats", type=int, default=2)
    args = parser.parse_args()
    if args.repeats < 1:
        parser.error("--repeats must be positive")
    print("shell\tcase\tcheckpoint\tallocated_B\trss_KiB\tpss_KiB\tfootprint_KiB")
    for shell in args.shell:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            workloads = cases(root)
            for name in args.case or workloads:
                sample(shell.resolve(), root, name, workloads[name], args.repeats)


if __name__ == "__main__":
    main()

"""Sample an idle shell after releasing state, then repeat in the same process."""
import argparse
import re
import select
import statistics
import time
import subprocess
import sys
import tempfile
from pathlib import Path

from bench_shell_memory import memory


def cases(root):
    (root / "args").write_text("word\n" * 16384)
    (root / "replace-action").write_text("trap 'next=yes' USR1\n" + ":\n" * 4096)
    (root / "action").write_text(":\n" * 4096 + "seen=yes\n")
    (root / "single").write_text(":;" * 4096 + "seen=yes")
    (root / "fallback").write_text(":;" * 4096 + "\nseen=yes")
    (root / "event").write_text("echo" + " x" * 32768 + "\n")
    (root / "large").write_text("x" * 524288 + "\n")
    (root / "patterns").write_text(":".join(f"zzprefix{i}" for i in range(4000)) + "\n")
    (root / "library").write_text('library_check(){ case "$1" in one) answer=ok;; *) return 3;; esac; }\n')
    args = 'mapfile -t rows <args && set -- "${rows[@]}" && unset rows'
    event = 'IFS= read -r row <event && history -s "$row" && unset row'
    select_word = """history -p '!!:$' >out && read -r x <out && [[ $x == x ]]"""
    fired = 'body=$(<action) && trap "$body" USR1 && unset body seen && kill -USR1 $$ && [[ $seen == yes ]]'
    ignore = 'type -P sh >out && read -r path <out && [[ $path == */sh ]]'
    return {
        "literal-arity": ('IFS= read -r big <large; for i in 1 2 3; do set -- "$big"; set -- x y; done',
                          'unset big; [[ $#/$1/$2 == 2/x/y ]]'),
        "visible-narrow": ('for ((i=0;i<4096;i++)); do printf -v "surface$i" x; done; compgen -v surface >out',
                           'compgen -v surface4095 >out && [[ $(<out) == surface4095 ]]'),
        "visible-miss": ('for ((i=0;i<40;i++)); do printf -v "surface$i" x; done',
                         'compgen -v "$(<large)" >out; [[ $? == 1 && ! -s out ]]'),
        "locale-restore": ('unset LC_ALL; { LC_COLLATE="$(<large)"; [[ a < b ]]; } 2>/dev/null',
                           'unset LC_COLLATE; [[ -z ${LC_COLLATE+x} ]]'),
        "source-eval": ('. ./library && library_check one && eval \'case $answer in ok) :;; *) false;; esac\'',
                        'unset -f library_check && unset answer && ! declare -F library_check'),
        "heredoc-pipe": ('IFS= read -r big <large; n=$(/usr/bin/wc -c <<EOF\n$big\nEOF\n); (( n == 524289 ))',
                         'unset n big; x=`printf ok | /bin/cat`; [[ $x == ok ]]'),
        "array-scope": ('f(){ local -A table; local -a input; mapfile -t input <args; '
                        'table[key]=${input[-1]}; unset "input[0]"; [[ ${#input[@]}/${table[key]} == 16383/word ]]; }; f',
                        'unset -f f && [[ -z ${table+x}${input+x} ]]'),
        "parameter-case": ('LC_ALL=en_US.UTF-8; v=あいあい; w=${v//あ/X}; case $w in XいXい) answer=${v:1:2};; *) false;; esac',
                           '[[ $answer == いあ ]] && unset v w answer'),
        "child-status": ('(exit 7) & p=$!; wait "$p"; [[ $? == 7 ]]',
                         'unset p; set -o pipefail; false | true; [[ $?/${PIPESTATUS[*]} == "1/1 0" ]] && set +o pipefail'),
        "dynamic-fd": ('exec {fd}>output && printf ok >&"$fd" && exec {fd}>&-',
                       '[[ $(<output) == ok && ! -e /dev/fd/$fd ]]'),
        "date-format": ('TZ=UTC0 printf -v stamp "%(%Y-%m-%d)T" 0 && [[ $stamp == 1970-01-01 ]]',
                        'unset stamp; TZ=UTC0 printf -v stamp "%(%H:%M)T" 0 && [[ $stamp == 00:00 ]] && unset stamp'),
        "return-action": ('seen=; f(){ trap "seen=done" RETURN; :; }; f && [[ $seen == done ]]',
                          'trap - RETURN && unset -f f && unset seen'),
        "shift": (args, 'shift 16383 && [[ $#/$1 == 1/word ]]'),
        "shift-loop": (args, 'for v do shift 16383; break; done; [[ $#/$1 == 1/word ]]'),
        "shift-single": (args, 'while (( $# > 1 )); do shift; done; [[ $1 == word ]]'),
        "trap-remove": (fired, 'trap - USR1 && trap -p USR1 >out && [[ ! -s out ]]'),
        "trap-replace": (fired, 'trap "seen=next" USR1 && kill -USR1 $$ && [[ $seen == next ]]'),
        "trap-self": ('body=$(<replace-action); trap "$body" USR1; unset body next; kill -USR1 $$',
                      'kill -USR1 $$ && [[ $next == yes ]] && trap - USR1'),
        "function-shift": ('set -- caller; mapfile -t rows <args; f(){ for arg do shift 16383; break; done; [[ $#/$1 == 1/word ]]; }',
                           'f "${rows[@]}" && unset rows && [[ $#/$1 == 1/caller ]]'),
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
        "ignore-local-array": ('IFS= read -r pat <patterns; rules=("$pat:*/missing" "none"); '
                               'f(){ local -n EXECIGNORE="rules[index]"; index=0; ' + ignore + '; }',
                               'f && unset pat rules && [[ -z ${EXECIGNORE+x} ]] && ' + ignore),
        "event-equal": (event + ' && ' + select_word + ' && IFS= read -r row <event && history -s "$row" && unset row',
                        """history -d -1 && history -p '!!:$' >out && read -r x <out && [[ $x == x ]] && history -d -1 && history >out && [[ ! -s out ]]"""),
        "fd-cycle": ('f(){ : >&3; }; exec 3>fd-out; f', 'exec 3>&-; ! { : >&3; } 2>/dev/null'),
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


def sample(shell, root, name, steps, repeats, resident=False):
    marker = 'printf "READY\\n"; IFS= read -r barrier || exit 2'
    if resident:
        checkpoints = [0]
        checkpoints.extend(i for i in range(1, repeats + 1) if i & (i - 1) == 0 or i == repeats)
        blocks = [marker, f"for ((sweep_cycle=1;sweep_cycle<={repeats};sweep_cycle++)); do",
                  *(step + " || exit 3" for step in steps),
                  f"if (( (sweep_cycle & (sweep_cycle-1)) == 0 || sweep_cycle == {repeats} )); then",
                  marker, "fi", "done"]
    else:
        checkpoints = range(1 + repeats * len(steps))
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
            for index in checkpoints:
                if not select.select([child.stdout], [], [], 90)[0] or child.stdout.readline() != b"READY\n":
                    errors.seek(0)
                    raise RuntimeError((shell, name, index, errors.read().decode()))
                rss, pss, footprint, _ = memory(child.pid)
                allocated = None
                if sys.platform == "darwin" and not resident:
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


def timings():
    return {
        'literal-arity': 'for ((j=0;j<12000;j++)); do set -- a; set -- x y; done; [[ $#/$1/$2 == 2/x/y ]]',
        'visible-hot': 'for ((i=0;i<1024;i++)); do printf -v "surface$i" x; done; for ((j=0;j<1000;j++)); do compgen -v surface999; done >/dev/null',
        'locale-hot': 'for ((j=0;j<12000;j++)); do [[ a < b ]] || exit 3; done',
        'long-locale': 'IFS= read -r LC_ALL <long-locale 2>/dev/null; for ((j=0;j<5000;j++)); do [[ a < b ]] || exit 3; done',
        'long-prefix': 'for ((i=0;i<10000;i++)); do printf -v "v$i" x; done; IFS= read -r query <long-prefix; '
                       'for ((j=0;j<500;j++)); do compgen -v "$query" >/dev/null && exit 3; done; :',
        'shift-small': 'for ((j=0;j<2000;j++)); do set -- a b c d; shift; [[ $1 == b ]] || exit 3; done',
        'arithmetic': 'a=(0 1); x=0; for ((i=0;i<40000;i++)); do (( x=i, a[1]=i )); done; [[ $x/${a[1]} == 39999/39999 ]]',
        'directories': 'for ((j=0;j<1000;j++)); do pushd -n . && popd -n; done >/dev/null',
        'event-hot': 'IFS= read -r row <event; history -s "$row"; for ((j=0;j<150;j++)); do history -p "!!:$" >out; done; read -r x <out; [[ $x == x ]]',
        'event-delete-other': """IFS= read -r row <event; history -s "$row"; for ((j=0;j<100;j++)); do history -s filler; history -d -1; history -p '!echo:$' >out; done; read -r x <out; [[ $x == x ]]""",
        'trap-hot': """seen=0; trap $': one\n((seen++))' USR1; for ((j=0;j<1500;j++)); do kill -USR1 $$; done; (( seen == 1500 ))""",
        'trap-lines': """seen=0; trap $': one\nseen=yes' USR1; for ((j=0;j<1500;j++)); do kill -USR1 $$; done; [[ $seen == yes ]]""",
        'trap-alternate': """a=0; b=0; trap '((a++))' USR1; trap '((b++))' USR2; for ((j=0;j<800;j++)); do kill -USR1 $$; kill -USR2 $$; done; (( a==800 && b==800 ))""",
        'event-delete-equal': """IFS= read -r row <event; history -s "$row"; for ((j=0;j<100;j++)); do history -s "$row"; history -d -1; history -p '!echo:$' >out; done; read -r x <out; [[ $x == x ]]""",
        'ignore-prefix-glob': 'IFS= read -r pat <wildcards; for ((j=0;j<100;j++)); do EXECIGNORE=$pat type -P sh || exit 3; done >/dev/null',
        'ignore-inherited': 'for ((j=0;j<100;j++)); do type -P sh || exit 3; done >/dev/null',
        'lookup': 'for ((j=0;j<1500;j++)); do type -P sh; done >/dev/null',
        'ignore-set': 'IFS= read -r EXECIGNORE <patterns; for ((j=0;j<100;j++)); do EXECIGNORE=$EXECIGNORE; type -P sh || exit 3; done >/dev/null',
        'ignore-ref': 'IFS= read -r pat <patterns; declare -n EXECIGNORE=pat; for ((j=0;j<100;j++)); do type -P sh || exit 3; done >/dev/null',
        'spawn': 'for ((j=0;j<36;j++)); do /usr/bin/true || exit 3; done',
        'spawn-export': """printf -v v '%080000d' 0; export A=$v B=$v C=$v D=$v; for ((j=0;j<36;j++)); do /usr/bin/true || exit 3; done""",
        'spawn-prefix': """printf -v v '%080000d' 0; for ((j=0;j<36;j++)); do A=$v B=$v C=$v D=$v /usr/bin/true || exit 3; done""",
    }


def time_operations(shells, root, names, runs):
    (root / "event").write_text("echo" + " x" * 10000 + "\n")
    (root / "patterns").write_text(":".join(f"zzignore{i}" for i in range(500)) + "\n")
    env = dict(PATH="/usr/bin:/bin", HOME=str(root), HISTFILE="/dev/null", LC_ALL="C")
    wildcards = ":".join(f"/*/unused{i}" for i in range(500))
    (root / "wildcards").write_text(wildcards + "\n")
    (root / "long-locale").write_text("z" * 4097 + "\n")
    (root / "long-prefix").write_text("N" * 65537 + "\n")
    jobs = timings()
    print("case\tshell\tmedian_ms\tmin_ms\tmax_ms")
    for name in names or jobs:
        active_env = dict(env, EXECIGNORE=wildcards) if name == "ignore-inherited" else env
        data = {shell: [] for shell in shells}
        for run in range(runs + 1):
            first = run % len(shells)
            for shell in shells[first:] + shells[:first]:
                start = time.perf_counter_ns()
                result = subprocess.run([shell, "--noprofile", "--norc", "-c", jobs[name]],
                                        cwd=root, env=active_env, capture_output=True, timeout=90)
                elapsed = (time.perf_counter_ns() - start) / 1e6
                if result.returncode or result.stderr:
                    raise RuntimeError((shell, name, result.returncode, result.stderr))
                if run:
                    data[shell].append(elapsed)
        for shell, samples in data.items():
            print(name, shell, *(round(n, 3) for n in
                  (statistics.median(samples), min(samples), max(samples))), sep="\t", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", type=Path, nargs="+")
    parser.add_argument("--case", action="append")
    parser.add_argument("--repeats", type=int, default=2)
    parser.add_argument("--resident", action="store_true", help="sample resident memory after 1, 2, 4, … cycles without attaching a heap inspector")
    parser.add_argument("--timings", type=int, metavar="RUNS", help="time checked workloads, rotating the shells after warmup")
    args = parser.parse_args()
    if args.repeats < 1:
        parser.error("--repeats must be positive")
    if args.timings is not None:
        if args.timings < 1:
            parser.error("--timings must be positive")
        with tempfile.TemporaryDirectory() as tmp:
            time_operations([s.resolve() for s in args.shell], Path(tmp), args.case, args.timings)
        return
    print("shell\tcase\tcheckpoint\tallocated_B\trss_KiB\tpss_KiB\tfootprint_KiB")
    for shell in args.shell:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            workloads = cases(root)
            for name in args.case or workloads:
                sample(shell.resolve(), root, name, workloads[name], args.repeats, args.resident)


if __name__ == "__main__":
    main()

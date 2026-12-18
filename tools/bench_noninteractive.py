"""Compare noninteractive shell launches with identical inputs and results."""
import argparse
import os
from pathlib import Path
import statistics
import subprocess
import sys
import tempfile
import time

CASES = {
    "startup": ":",
    "pwd": "pwd",
    "git": "git rev-parse --short HEAD",
    "search": 'rg -n "fn main" src/main.rs',
    "pipe": 'rg -n "fn main" src/main.rs | wc -l',
    "glob": 'set -- src/*.rs; echo "$#"',
    "capture": 'x=$(pwd); echo "$x"',
    "launch": 'for i in {1..20}; do /usr/bin/true || exit 1; done',
    "math": 's=0; for ((i=0;i<10000;i++)); do ((s+=i)); done; echo "$s"',
    "call": 'f() { local v=$1; out=$v; }; for i in {1..3000}; do f "$i"; done; echo "$out"',
    "format": 'for i in {1..3000}; do printf "%s:%04d\\n" item "$i"; done',
    "trim": 'x=src/editor/picker.rs; for i in {1..5000}; do y=${x##*/}; done; echo "$y"',
    "test": 'x=src/editor/picker.rs; for i in {1..5000}; do [[ $x == *.rs ]] || exit 1; done',
    "replace": r'x=src/editor/picker.rs; for i in {1..5000}; do y=${x//\//.}; done; echo "$y"',
}


LOOPS = {
    "guards": 'set -e; trap \':\' TERM HUP; for ((i=0;i<100;i++)); do (true); done; echo "$i"',
    "testenv": 'set -e; mode=prod; for ((i=0;i<100;i++)); do (mode=test; :); done; echo "$mode"',
    "format": 'trap \'exit 1\' TERM; for ((i=0;i<30000;i++)); do printf "%s:%04d\\n" item "$i"; done',
    "check": 'trap \':\' USR1; n=0; for ((i=0;i<30000;i++)); do [ "$i" -lt 15000 ] && ((++n)); done; echo "$n"',
    "args": 'trap \':\' TERM; for ((i=0;i<30000;i++)); do set -- key value; done; echo "$#:$2"',
    "plain": 'for ((i=0;i<30000;i++)); do printf "%s:%04d\\n" item "$i"; done',
    "decimal": 'n=0; for ((i=0;i<60000;i++)); do n=$((n+1)); done; echo "$n"',
    "integer": 'typeset -i n=0; for ((i=0;i<60000;i++)); do n=$((n+1)); done; echo "$n"',
    "length": 'typeset -i n=0; v=src/execute/prepare.rs; for ((i=0;i<60000;i++)); do n=${#v}; done; echo "$n"',
    "counter": 'typeset -i n=0; for ((i=0;i<60000;i++)); do ((n++)); done; echo "$n"',
    "catalog": 'trap \'exit 1\' TERM; while IFS= read -r line; do printf "%s\\n" "$line"; done < src/session.rs',
    "prefix": 'n=0; for ((i=0;i<60000;i++)); do ((++n)); done; echo $n',
    "sum": 'typeset -i n=0; for ((i=0;i<60000;i++)); do n=$((n+i)); done; echo $n',
    "dollar": 'n=0; for ((i=0;i<60000;i++)); do n=$(($n+1)); done; echo $n',
    "trapcount": 'trap : HUP TERM PIPE; n=0; while n=$(($n+1)) && [ $n -lt 30000 ]; do :; done; echo $n',
    "empty": 'for ((i=0;i<60000;i++)); do :; done; echo $i',
    "cut": 'string=string; for ((i=0;i<30;i++)); do var=$(cut -c3-5 <<< "$string"); done; echo "$var"',
    "cutpipe": 'string=string; for ((i=0;i<30;i++)); do var=$(echo "$string" | cut -c3-5); done; echo "$var"',
}


# Real repository inputs. Keep HEAD and the working tree fixed during a run.
DEVELOPMENT = {
    'repo': 'root=$(git rev-parse --show-toplevel) && cd "$root" && git diff --name-only HEAD~1 HEAD',
    'check': 'for t in git cargo rustc make python3 curl tar gzip cc sed awk rg; do command -v "$t" >/dev/null || exit; done',
    'exports': "rg -n '^pub ' src | cut -d: -f1 | sort -u | wc -l",
    'manifest': 'for f in src/*.rs src/*/*.rs; do [[ -s "$f" ]] && printf "%s\\n" "${f%.rs}"; done',
    'list': 'git ls-files | while IFS= read -r f; do case "$f" in *.rs) echo "${f##*/}";; esac; done',
    'lock': '''while IFS= read -r line; do case "$line" in "name = "*) echo "${line#*= }";; esac; done < Cargo.lock''',
    'stats': '''n=0; while IFS= read -r line; do case "$line" in '## '*) ((++n));; esac; done < docs/benchmarks.md; echo "$n"''',
    'functions': '''while IFS= read -r line; do case "$line" in 'fn '*) line=${line#fn }; echo "${line%%'('*}";; esac; done < src/session.rs''',
}


def portable():
    """Common syntax for dash, ksh93, zsh, Bash and Tonari."""
    for key in ("startup", "pwd", "git", "pipe", "glob", "capture"):
        yield key, CASES[key]
    for key in ("lock", "list", "functions"):
        yield key, DEVELOPMENT[key]
    for key, body, count in [
        ("math", "n=$((n+i))", 10000),
        ("function", 'f "$i"', 10000),
        ("trim", 'v=${x##*/}', 10000),
        ("printf", r'printf "%04d:%s\n" "$i" "$x"', 10000),
        ("subshell", "(true)", 30),
        ("external", "/usr/bin/true", 15),
    ]:
        yield key, ('f() { v=$1; }; n=0; i=0; x=src/editor/picker.rs; v=; '
                    f'while [ "$i" -lt {count} ]; do {body} || exit 1; '
                    'i=$((i+1)); done; echo "$n:$i:$v"')


def korn():
    """Shared Bash and ksh93 syntax, including child isolation controls."""
    for key, setup, body, result, count in [
        ('typed', 'typeset -i n=0', '((n+=i))', 'echo $n', 30000),
        ('assign', 'x=src/session/read.rs', 'y=$x; z=$y', 'echo $z', 20000),
        ('indexed', 'a=(one two three four)', 'v=${a[i%4]}', 'echo $v', 10000),
        ('assoc', 'typeset -A a; a[key]=word', 'v=${a[key]}', 'echo $v', 10000),
        ('replace', 'x=src/session/read.rs', 'v=${x//s/S}', 'echo $v', 10000),
        ('case', 'x=src/session/read.rs', 'case $x in *.py) exit 1;; *.rs) v=ok;; esac', 'echo $v', 10000),
        ('test', 'x=src/session/read.rs', '[[ $x == *.rs ]] || exit 1', 'echo $x', 10000),
        ('substr', 'x=src/session/read.rs', 'v=${x:4:7}', 'echo $v', 10000),
        ('fmt', 'x=read', 'printf "%s:%d\\n" "$x" "$i"', 'echo $i', 10000),
        ('subst', 'x=read', 'v=$(printf "%s:%d" "$x" "$i")', 'echo $v', 60),
        ('fnsubst', 'f() { printf "%s" "${1##*/}"; }', 'v=$(f src/session/read.rs)', 'echo $v', 60),
        ('subdir', 'start=$PWD', '(cd src && test -f main.rs) || exit 1', 'test "$start" = "$PWD" && echo ok', 60),
        ('readfile', 'v=', 'v=$(<Cargo.lock)', 'echo "${#v}"', 100),
        ('look', 'v=', 'v=$(command -v git)', 'echo "$v"', 60),
        ('probe', 'v=', '[[ -f Cargo.lock && -r Cargo.lock ]] || exit 1', 'echo "$i"', 1000),
        ('write', 'v=', 'echo "$i" > /dev/null', 'echo "$i"', 1500),
        ('sub_pwd', 'x=src/main.rs; v=', 'v=$(pwd) || exit 1', 'echo "$v"', 80),
        ('sub_directory', 'x=src/main.rs; v=', 'v=$(cd src && pwd) || exit 1', 'echo "$v"', 80),
        ('sub_dircheck', 'x=src/main.rs; v=', '(cd src && test -f main.rs) || exit 1', 'echo "$v"', 80),
        ('sub_test', 'x=src/main.rs; v=', '(test -f Cargo.lock) || exit 1', 'echo "$v"', 80),
        ('sub_guard', 'x=src/main.rs; v=', '(test -d src && test -r src/main.rs) || exit 1', 'echo "$v"', 80),
        ('sub_var', 'x=src/main.rs; v=', '(v=ok; test -n "$v") || exit 1', 'echo "$v"', 80),
        ('sub_opt', 'x=src/main.rs; v=', 'v=$(printf "%s" "${x##*/}") || exit 1', 'echo "$v"', 80),
        ('sub_or', 'x=src/main.rs; v=', 'v=$(test -d src && echo yes || echo no) || exit 1', 'echo "$v"', 80),
        ('sub_group', 'x=src/main.rs; v=', '(true && true) || exit 1', 'echo "$v"', 80),
        ('sub_home', 'x=src/main.rs; v=', 'v=$(echo "$HOME") || exit 1', 'echo "$v"', 80),
        ('sub_local', 'x=src/main.rs; v=', 'v=$(a=value; b=other; a=last; printf "%s" "$a" "$b") || exit 1', 'echo "$v"', 80),
        ('sub_fallback', 'x=src/main.rs; v=', 'v=$(a=value; echo "$a"; pwd) || exit 1', 'echo "$v"', 80),
    ]:
        yield key, f"{setup}; for ((i=0;i<{count};i++)); do {body}; done; {result}"


def reuse():
    """Compare mixed argv and fixed-width repetition with Bash and ksh93."""
    for name, args in [
        ('plain', '"$root" "$i"'),
        ('root', '"${root%/}" "$i"'),
        ('basename', '"${file##*/}" "$i"'),
        ('slice', '"${file:4:7}" "$i"'),
        ('default', '"${mode:-auto}" "$i"'),
        ('mix', '"${root%/}" "${file##*/}" "${mode:-auto}" "$i"'),
        ('vary', '"${file%.*}" "$i"'),
        ('control', '"$i" "$root" "$file" end'),
    ]:
        init = 'root="/work/source tree/"; file=src/session/read.rs; mode=; '
        change = 'file="dir/file-$i.rs"; ' if name == 'vary' else ''
        yield name, (init + 'for ((i=0;i<6000;i++)); do ' + change
                     + 'printf "%s:%s\\n" ' + args + '; done')
    for n in (64, 2048, 8192):
        yield f'tail{n}', ('v=' + 'x' * n
                           + '; for ((i=0;i<1500;i++)); do : "$i" $v end; done; echo "$i"')
    for n in (128, 256, 512):
        yield f'suffix{n}', ('if command -v shopt >/dev/null; then shopt -s extglob; fi; a='
                             + 'a' * n + 'baa; for i in 1 2; do v=${a%%+(aa)}; echo ${#v}; done')
    for key, pattern in [('run', '+(ab|cd)'), ('unit', '+([abcd])'),
                         ('variable', '+(ab|c)'), ('suffixrun', '+(ab|cd)ab')]:
        yield key, ('a=' + 'ab' * 64 + '; for ((i=0;i<80;i++)); do [[ $a == '
                    + pattern + ' ]] || exit 1; done; echo "$i"')
    yield 'real', ('for ((i=0;i<100;i++)); do for file in src/session/*.rs; '
                   'do printf "%s\\n" "${file##*/}"; done; done')


def continuations():
    """Exercise work after an initial command, argument or pattern match."""
    for key, source in korn():
        if key in ("fmt", "sub_pwd", "sub_directory", "sub_dircheck", "sub_or", "sub_fallback"):
            yield key, source
    for key, body in [
        ("paths", r'printf "%s\n" "$dir/$i.log"'),
        ("tags", r'printf "%s\n" "[$i] $dir/$file"'),
        ("filetest", 'test -f "$dir/$file" || exit 1'),
        ("joined", ': "$dir/$i" "$file:$i"'),
        ("plain", ': "$dir" "$file" "$i"'),
        ("wide", ': "$dir/$i" "$file" "$dir" "$file" "$dir" "$i" "$file" "$dir" "$i"'),
        ("split", ': "$dir/$i" $text'),
    ]:
        yield key, ('dir=src; file=main.rs; text="a b"; for ((i=0;i<10000;i++)); do '
                    + body + '; done; echo "$i"')
    yield "args8", ('x=z' + 'a' * 32 + '; y=X; for ((i=0;i<500;i++)); do : "$y"'
                    + ' "${x##*z}"' * 8 + '; done; echo "$i"')
    for key, value, pattern, count in [
        ("fixed", "ab" * 256, "+(ab)*", 100),
        ("alts", "abcd" * 128 + "9", "+(ab|cd)[0-9]", 100),
        ("class", "1" * 512 + "Z", "+([0-9])?", 100),
        ("any", "a" * 128, "+(?*z|a)", 3),
        ("overlap", "a" * 12 + "b", "+(aa|a)b*", 4),
    ]:
        yield key, (f'v={value}; for ((i=0;i<{count};i++)); do '
                    f'[[ $v == {pattern} ]] || exit 1; done; echo "$i"')


def records(home):
    for name, command, body in [
        ("short", "read -r k v", "ab "),
        ("tail", "read -r k v", "ab " * 2048),
        ("escaped", "read k v", "a\\ b " * 1024),
        ("colon", "IFS=: read -r a b c d e f g k v", "ab:" * 2048),
    ]:
        path = Path(home) / name
        path.write_text("".join(f"{i}:key {body}end{i}\n" for i in range(200)))
        yield name, (f'for i in {{1..200}}; do {command} || exit 1; done < "$HOME/{name}"; '
                     'printf "<%s><%s>" "$k" "$v"')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=12)
    parser.add_argument("shells", nargs="+")
    group = parser.add_mutually_exclusive_group()
    group.add_argument("--portable", action="store_true",
                       help="compare common scripts across POSIX-style shells")
    group.add_argument("--reuse", action="store_true",
                       help="exercise argument reuse and repeated literal patterns")
    group.add_argument("--continuations", action="store_true",
                       help="compare captured lists, joined arguments and pattern continuations")
    group.add_argument("--korn", action="store_true",
                       help="compare ksh93, Bash and Tonari on repeated shell operations")
    group.add_argument("--loops", action="store_true",
                       help="exercise counters, signal traps and repeated substitutions")
    group.add_argument("--development", action="store_true",
                        help="use this checkout for Git, build and source inspection commands")
    args = parser.parse_args()
    shells = args.shells
    if args.runs < 1 or len(set(shells)) != len(shells):
        parser.error("provide a positive run count and distinct shell paths")
    print("case", *shells, "(median and range in ms)")
    with tempfile.TemporaryDirectory() as home:
        env = dict(PATH=os.environ["PATH"], HOME=home, LC_ALL="en_US.UTF-8")
        if args.development:
            cases = DEVELOPMENT.items()
        elif args.portable:
            cases = portable()
        elif args.reuse:
            cases = reuse()
        elif args.continuations:
            cases = continuations()
        elif args.korn:
            cases = korn()
        elif args.loops:
            cases = LOOPS.items()
        else:
            cases = [*CASES.items(), *records(home)]
        for name, source in cases:
            samples = {shell: [] for shell in shells}
            expected = None
            for n in range(-2, args.runs):
                offset = n % len(shells)
                for shell in shells[offset:] + shells[:offset]:
                    start = time.perf_counter_ns()
                    run = subprocess.run([shell, "-c", source], env=env, capture_output=True, timeout=10)
                    ms = (time.perf_counter_ns() - start) / 1e6
                    if expected is None:
                        expected = run.stdout
                    if run.returncode or run.stderr or run.stdout != expected:
                        sys.exit(f"{name} {shell} {run.returncode} {run.stderr!r} {run.stdout[:80]!r}")
                    if n >= 0:
                        samples[shell].append(ms)
            print(name, *(f"{statistics.median(s):.3f}({min(s):.2f}-{max(s):.2f})"
                          for s in samples.values()), flush=True)


if __name__ == "__main__":
    main()

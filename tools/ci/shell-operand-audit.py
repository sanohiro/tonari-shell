"""Replay the parameter expansion, case and if review against a reference Bash."""

import argparse
import itertools
import shlex
import subprocess
import sys
import tempfile
from pathlib import Path


ARGV = r'''argv() { printf '%s\0' "$#"; for arg; do printf '%s\0' "$arg"; done; }
'''


def expansions():
    setups = {
        "unset": "unset a", "null": "a=''", "scalar": "a='one two'", "empty array": "a=()",
        "sparse": "a=([2]='' [5]='A B' [9]='日🙂')", "associative": "declare -A a=([k]='Z Z')",
        "positional": 'set -- "" "a b" 日🙂',
    }
    operators = ("", "-fallback", ":-fallback", "+yes", ":+yes", ":0:2", ":1:2",
                 ": -1", "/a/A", "#?", "%?", "@Q")
    for kind, setup in setups.items():
        names = ("@", "*") if kind == "positional" else ("a", "a[0]", "a[2]", "a[@]", "a[*]")
        for name, op, quoted in itertools.product(names, operators, (False, True)):
            expr = "${" + name + op + "}"
            operand = f'"pre{expr}post"' if quoted else expr
            yield f"{kind} {operand}", f"{setup}; argv {operand}"
    yield "reference", 'declare -n r=a; a=([3]="X Y"); argv "${r[@]}" "${!r}" "${r[3]}"'
    yield "assign once", 'i=0; a=([2]=yes); argv "${a[i++]:=ok}" "$i" "${a[0]}"'
    yield "lazy", 'unset x y; argv "${x:-${y:=chosen}}" "$y"; argv "${y:-${x:=unused}}" "${x-absent}"'
    yield "missing index", 'set -u; a=([1]=hi); argv "${#a[4]}"'
    yield "empty length", 'set -u; declare -a a=(); argv "${#a[@]}"'
    yield "ifs", 'IFS=:; set -- "" "a:b" c; argv "p$@s" "$*" $*'
    yield "unicode", 'x=あ🙂b; argv "${#x}" "${x:1:1}" "${x%?}"'
    yield "indirect", 'x=outer; k=x; argv "${!k}" "${!k:1:2}"'


def cases():
    for value, pattern, end, form in itertools.product(
        ("a", "A", "*", "日", ""), ("a", "?", "*", "[ab]", "", "$literal"),
        (";;", ";&", ";;&"), ("stored", "expanded", "quoted"),
    ):
        subject = '"${w:-}"' if form == "expanded" else '"$w"'
        arm = '"$p"' if form == "quoted" else "$p"
        yield repr((value, pattern, end, form)), (
            f"w={shlex.quote(value)}; p={shlex.quote(pattern)}; literal=a; "
            f"case {subject} in {arm}) echo one; w=changed; false {end} "
            'a|日) echo two; : ;;& *) echo tail; false ;; esac; echo rc=$? w="$w"'
        )
    yield "live option", 'x=a; case "$x" in a) x=b; shopt -s nocasematch ;;& A) echo yes ;; b) echo no ;; esac; echo "$x:$?"'
    yield "lazy", 'unset seen; case yes in yes|"${seen:=unwanted}") : ;& "${seen:=no}") echo body ;; esac; echo "${seen-unset}"'
    yield "empty", 'false; case x in x) ;;& y) : ;; esac; echo $?'
    yield "status", 'false; case x in x) false ;;& "$?") echo no ;; x) echo "$?" ;; esac'
    yield "positional", 'set -- a b; IFS=:; case "$@" in "a b") echo space ;; "a:b") echo colon ;; esac'
    yield "extglob", 'shopt -s extglob; p="@(ab|cd)"; case cd in $p) echo yes ;; esac'


def conditions():
    expressions = ("true", "false", "! true", "false && echo BAD", "false || true", "true && false",
                   "[[ $x == a* ]]", '[[ $x == "a*" ]]', "[[ $x =~ (a)(b) ]]", '[ "$x" = ab ]',
                   "((i++))", "f", "g", "false | true", "true | false", "v=$(false)", "( false )")
    branches = ('if %s; then echo "T:$?"; else echo "F:$?"; fi',
                'if ! { %s; }; then echo N; else echo Y; fi',
                'if false; then echo BAD; elif %s; then :; else false; fi')
    for expr, opts, branch in itertools.product(
        expressions, (":", "set -e", "set -o pipefail", "set -e -o pipefail"), branches,
    ):
        yield repr((expr, opts, branch)), (
            opts + "; x=ab; i=0; f() { false; echo f; }; g() { return 3; }; " +
            branch % expr + '; argv "$?" "$i" "${BASH_REMATCH[1]-}"'
        )
    yield "no arm", 'if false; then false; fi; echo "$?"'
    yield "return", 'f() { if return 8; then echo bad; fi; echo bad; }; f; echo "$?"'
    yield "loop", 'for x in 1 2; do if [[ $x = 1 ]]; then continue; else break; fi; echo bad; done; echo end'
    yield "skipped", 'unset x; if :; then :; elif [[ ${x:=bad} ]]; then :; fi; echo "${x-none}"'
    yield "test", 'if [ "!" = "!" ]; then echo yes; fi'


def observe(binary, script, cwd, locale):
    run = subprocess.run([binary, "--noprofile", "--norc", "-c", ARGV + script, "shell"],
                         cwd=cwd, env={"HOME": cwd, "LC_ALL": locale, "PATH": "/bin:/usr/bin"},
                         capture_output=True, timeout=5)
    return run.returncode, run.stdout, bool(run.stderr)


def main():
    groups = {"expansion": expansions, "case": cases, "if": conditions}
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("tonari", type=Path)
    cli.add_argument("--bash", type=Path, required=True, help="GNU Bash reference (tested with 5.3.20)")
    cli.add_argument("--only", choices=groups, action="append")
    cli.add_argument("--locale", default="en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8")
    args = cli.parse_args()
    tonari, bash = args.tonari.resolve(), args.bash.resolve()
    failures = 0
    with tempfile.TemporaryDirectory() as cwd:
        for group in args.only or groups:
            count = 0
            for name, script in groups[group]():
                count += 1
                reference = observe(bash, script, cwd, args.locale)
                actual = observe(tonari, script, cwd, args.locale)
                expected = reference
                if group == "expansion" and name == "assign once":
                    # Tonari evaluates the selected writable subscript once.
                    expected = (0, b"\0".join((b"3", b"ok", b"1", b"ok", b"")), False)
                if actual != expected:
                    print(f"{group} {name}\n{script}\nBash {reference!r}\nTonari {actual!r}", file=sys.stderr)
                    failures += 1
            print(f"{group} {count}", flush=True)
    return bool(failures)


if __name__ == "__main__":
    sys.exit(main())

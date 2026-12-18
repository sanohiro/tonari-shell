"""Bounded third-round language comparison. Pass release Tonari and GNU Bash."""

import argparse
import os
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("tonari", type=Path)
parser.add_argument("bash", type=Path)
parser.add_argument("--bench", action="store_true")
parser.add_argument("--baseline", type=Path)
args = parser.parse_args()
shells = [str(p.resolve()) for p in (args.tonari, args.bash)]
if args.baseline:
    shells.append(str(args.baseline.resolve()))
labels = dict(zip(shells, ("candidate", "bash", "baseline")))


def run(shell, source, mode="string", options=()):
    argv = [shell, "--noprofile", "--norc", *options]
    if mode == "string":
        return subprocess.run(
            [*argv, "-c", source], capture_output=True, check=False, **context
        )
    if mode == "pipe":
        return subprocess.run(
            argv, input=source, capture_output=True, check=False, **context
        )
    path = Path(workdir, "input.sh")
    path.write_text(source)
    if mode == "file":
        return subprocess.run(
            [*argv, str(path)], capture_output=True, check=False, **context
        )
    if mode == "source":
        return subprocess.run(
            [*argv, "-c", '. "$1"', "review", str(path)],
            capture_output=True,
            check=False,
            **context,
        )
    with path.open() as fd:
        return subprocess.run(
            argv, stdin=fd, capture_output=True, check=False, **context
        )


cases = {
    "POSIX alias opens case": (
        "set -o posix\nshopt -s expand_aliases\nalias Choose='case blue in'\necho \"$(Choose blue) echo matched;; esac)\"\n",
        "matched\n",
    ),
    "default alias substitution boundary": (
        'shopt -s expand_aliases\nalias Choose=\'case blue in\'\nv="$(Choose blue) : ;; esac)"; echo "$?/$v"\n',
        "2/ : ;; esac)\n",
    ),
    "history failure inside group": (
        "set -o history\nset -H\n{\necho before\necho !unknownReviewEvent\necho after\n}\n",
        "before\nafter\n",
    ),
    "final component trailing escape": (
        "cd backslash-files; for p in '?\\' '[x]\\' '[[:alpha:]]\\' '?*\\'; do printf '<%s>' $p; echo; done\n",
        "<a\\><x\\>\n<x\\>\n<a\\><x\\>\n<?*\\>\n",
    ),
    "size sort dangling symlink": (
        "cd sorted-files; GLOBSORT=size; printf '%s\\n' *\n",
        "dangling\ntiny\nlarge\n",
    ),
    "collating trim and equivalence": (
        's=ab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1éab1é; p=\'*[[.a.]]\'; q=\'*[[=a=]]\'; a="${s##$p}"; b="${s##$q}"; echo "$a/$b"\n',
        "b1é/b1é\n",
    ),
    "conditional regex quoted segments": (
        'v=a; [[ abcd =~ $v"b"c"d" ]] && echo ok; [[ b =~ [a"bc"] ]] && echo list\n',
        "ok\nlist\n",
    ),
    "ERE collating and equivalence punctuation": (
        (
            "for p in '[a[.-.]z]' '[[.].]]' '[[.^.]]' '[[.[.]]' '[[=]=]]' '[[=[=]]'; do "
            "for s in '-' m ']' '^' '['; do [[ $s =~ $p ]]; printf '%s' \"$?\"; done; echo; done\n"
        ),
        "01111\n11011\n11101\n11110\n11011\n11110\n",
    ),
    "required extglob tail": (
        'shopt -s extglob\ns=abababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababababab; p=\'*(ab)+(c)\'; x="${s%%$p}"; echo "${#x}"\n',
        "360\n",
    ),
    "failure of default element assignment": (
        'declare -A A; k=; : "${A[$k]:=v}"; echo same\necho later\n',
        "later\n",
    ),
    "failure of default nameref assignment": (
        "a=(one two); declare -n r='a[-9]'; : \"${r:=value}\"; echo same\necho later\n",
        "later\n",
    ),
    "colon splits after arithmetic assignment to IFS": (
        r"""f(){ unset IFS; : $((IFS=2)); printf '<%s>\n' "$_"; }
f; f
""",
        "<>\n<>\n",
    ),
    "computed arithmetic names, side effects and field splitting": (
        r"""set -u
put() { : $((slot$((i+=1))=$1)); echo "$i:$((slot$i))"; }
i=0
put 7
put 010
put '3+5'
f() { echo $(( $1 = $((i+=1)) + $i )); }
f a
f b
echo "$a $b $i"
for x in 17 18; do echo $(( $x + $((i+=1)) + $((i+=1)) )); done
echo "$i"
IFS=2
printf '<%s>\n' $((123)) "$((123))"
IFS=-
printf '<%s>\n' $((-12))
for x in 2 3; do printf '[%s]\n' $((IFS=x,1234)); done
""",
        "1:7\n2:8\n3:8\n8\n10\n8 10 5\n30\n35\n9\n<1>\n<3>\n<123>\n<>\n<12>\n[1]\n[34]\n[12]\n[4]\n",
    ),
    "empty arithmetic element read": (
        'declare -A m; a=(one); echo "$((m[] + a[]))"; echo later\n',
        "0\nlater\n",
    ),
    "folded literal substitution": (
        'shopt -s nocasematch; s=xyABaB; printf \'%s\\n\' "${s//Ab/_}" "${s/%aB/_}" "${s/#Ab/_}"\n',
        "xy__\nxyAB_\nxyABaB\n",
    ),
    "all-element nameref lengths": (
        (
            "a=hello; declare -n r='a[@]'; declare -n p='PIPESTATUS[@]'; true | false; "
            'echo "${#r} ${#p}"\n'
        ),
        "1 2\n",
    ),
    "temporary array modifiers": (
        (
            "a=(old old2); declare -n r='a[@]'; "
            "a=new b=${#r} c=${#a[@]} d=${a[@]^^} e=${a[@]:0:1} env | sort | sed -n '/^[bcde]=/p'\n"
        ),
        "b=1\nc=1\nd=NEW\ne=n\n",
    ),
    "scalar array join and temporary nameref target": (
        (
            'declare -a a=([2]=red [5]="" [9]=green); IFS=,; declare -n r=a; '
            'v="${r[@]}"; printf "<%s>\\n" "$v"; '
            'a=temporary x="${r[@]}/${#r[@]}/${!r[@]}/${r[*]}/${r[@]^^}" '
            'env | sed -n "/^x=/p"\n'
        ),
        "<red  green>\nx=temporary/1/0/temporary/TEMPORARY\n",
    ),
    "temporary array attributes": (
        (
            'a=(old old2); a=new v="${a[@]@a}" w="${a[@]@Q}" '
            "u=\"${a[1]-ABS}\" env | sort | sed -n '/^[uvw]=/p'\n"
        ),
        "u=ABS\nv=x\nw='new'\n",
    ),
    "nested prompt 1": (
        'cd /; p=\'$(echo \\\\\\\\)\'; printf "<%s>\\n" "${p@P}"\n',
        "<\\>\n",
    ),
    "nested prompt 2": (
        'cd /; p=\'$(echo C\\\\\\\\ \\w)\'; printf "<%s>\\n" "${p@P}"\n',
        "<C\\ />\n",
    ),
    "nested prompt 3": (
        'cd /; p=\'`echo \\\\\\\\ \\w`\'; printf "<%s>\\n" "${p@P}"\n',
        "< />\n",
    ),
    "nested prompt 4": (
        'cd /; p=\'$(echo \\\\$HOME)\'; printf "<%s>\\n" "${p@P}"\n',
        "<$HOME>\n",
    ),
    "modified array scalar join": (
        """IFS=,; a=(a b); x="${a[@]/a/z}"; y=${a[@]/a/z}; z=${a[@]#a}; w=${a[@]:-d}; printf '<%s>\\n' "$x" "$y" "$z" "$w"
""",
        "<z,b>\n<z b>\n<,b>\n<a b>\n",
    ),
    "modified array join timing": (
        'IFS=:; a=(x y); echo "${a[*]/x/X}$((IFS=1))"\n',
        "X:y1\n",
    ),
    "subshell error through pipeline": (
        '(: "${u?ordinary  message}") 2>&1 | grep -Fq "ordinary  message"; echo $?\n',
        "0\n",
    ),
    "indirect range default": (
        'r="a[-9]"; a=(one); printf "<%s>\\n" "${!r:-f}"\n',
        "<f>\n",
    ),
    "source subscript with escaped key": (
        """declare -A a=([x]=one ['q v']=two); unset -v a[q\\ v]; echo "${!a[@]}"
""",
        "x\n",
    ),
    "inactive indexed operands": (
        'unset a z; echo "[${a[@]:z=5}] ${z-none}"; a=(ok); echo "[${a[3]//x/${z:=unused}}] ${z-none}"; i=0; echo "${a[i++]^^} $i"\n',
        "[] none\n[] none\nOK 1\n",
    ),
    "relative builtin targets": (
        "a=(x); printf -v 'a[-5]' z; echo $?; read 'a[-5]' <<< q; echo $?\n",
        "1\n1\n",
    ),
    "builtin target evaluated once": (
        "i=0; printf -v 'a[i++]' p; read 'a[i++]' <<< q; echo \"$i ${a[*]}\"\n",
        "2 p q\n",
    ),
    "literal quoted trim": (
        's="a*b"; p="a*"; echo "${s#"$p"}"; s="b+a*"; echo "${s%"$p"}"\n',
        "b\nb+\n",
    ),
    "conditional newline after binary test": (
        "[[ x == x\n&& -n y\n]] && echo ok\n",
        "ok\n",
    ),
    "live aliases in substitutions": (
        """shopt -s expand_aliases
alias q='echo one'; echo "$(q)"
f(){ printf '<%s>\\n' "$(q)" "`q`" "${ q; }"; }
alias q='echo two'
f
""",
        "one\n<two>\n<two>\n<two>\n",
    ),
    "closed here document substitution": (
        'v=$(cat <<TEXT\nbody data\nTEXT)\necho "$v"\n',
        "body data\n",
    ),
    "quoted arithmetic key": (
        """declare -A m=([")"]=4); echo $((m[")"]+1))
""",
        "5\n",
    ),
    "whitespace separators across elements": (
        'IFS=" :"; set -- "a " ":b"; printf "<%s>\\n" $@\n',
        "<a>\n<b>\n",
    ),
    "all-element nameref modifiers": (
        """a=(one two); declare -n r='a[@]'; IFS=,; printf '<%s>\\n' "${r^^}"
""",
        "<ONE,TWO>\n",
    ),
    "nameref name modifiers": (
        'v=blue; declare -n ref=v; echo "${!ref:-f} ${!ref#x} ${!ref^^}"\n',
        "v v V\n",
    ),
    "continued parameter operator": ('v=AAA; echo "${v/\\\n/A/b}"\n', "bbb\n"),
    "indirect final argument": ('set -- blue teal; echo "${!#:-fallback}"\n', "teal\n"),
    "word class": (
        "for c in a _ 7 -; do [[ $c == [[:word:]] ]]; echo $?; done\n",
        "0\n0\n0\n1\n",
    ),
    "case pattern parentheses": (
        'p="@(a(1)|b)"; for s in "a(1)" b a1; do [[ $s == $p ]]; echo $?; done\n',
        "0\n0\n1\n",
    ),
    "ungrouped invalid pattern spelling": (
        'p="@(@([a))"; [[ $p == $p ]]; echo $?\n',
        "0\n",
    ),
    "prefixed scalar read": (
        "a=(old); declare -n r=a; a=new b=$r c=${a[0]} env | sort | sed -n '/^[bc]=/p'\n",
        "b=new\nc=new\n",
    ),
    "original alias line numbers": (
        "shopt -s expand_aliases\nalias both=$':\\n:'\n{ both\nprintf '%s\\n' \"$LINENO\"\n}\n",
        "4\n",
    ),
    "stored status": (
        'a=(zero one); declare -n n=\'a[$?]\'; false; printf "%s\\n" "$n"\n',
        "one\n",
    ),
    "unset status": (
        "a=(zero one); false; unset 'a[$?]'; printf '%s\\n' \"${a[@]}\"\n",
        "zero\n",
    ),
    "initialized missing elements": (
        "set -u; a=(1); b=(); declare -A d=([z]=3); echo $((a[5]+b[3]+d[k]))\n",
        "0\n",
    ),
    "nameref range": (
        'a=(1); declare -n r=\'a[-5]\'; printf "<%s>\\n" "$r"; echo next\n',
        "<>\nnext\n",
    ),
    "inactive operands": (
        'unset v mark; printf "<%s>\\n" "${v/xx/${mark:=used}}"; echo "${mark-unset}"\n',
        "<>\nunset\n",
    ),
    "array slice": (
        'v=abcdef; i=2; echo "${v:i:2}"; v=あいろ; echo "${v:1:1}"\n',
        "cd\nい\n",
    ),
    "case in function body": (
        "f(){\ncase x in\na) echo no ;;\nx)\nprintf ok\\\\n\n;;\nesac\n}\nf\n",
        "ok\n",
    ),
    "nested inline groups": (
        "f(){\nif :; then\nif :; then\nx=$HOME\nfi\nfi\n}\nf\nprintf ok\n",
        "ok",
    ),
    "alias closes a group": (
        'shopt -s expand_aliases\nalias finish="}"\n{\nvalue=42\nfinish\nprintf "%s\\n" "$value"\n',
        "42\n",
    ),
    "shared stdin": (
        'f(){\nif :; then\n: "$HOME"\nfi\n}\nf\nread -r value\nfrom input\nprintf "%s\\n" "$value"\n',
        "from input\n",
    ),
    "extglob nesting": (
        'p="a*(a*(a*(a)))"; [[ aaaaaaaaaaaaa == $p ]] && echo yes\n',
        "yes\n",
    ),
    "braced command group": ('x=${ function f { echo ok; }; f; }; echo "$x"\n', "ok\n"),
    "braced nested closers": ('x=${ { echo ok; } }; echo "$x"\n', "ok\n"),
    "word loop braces": ('for k in one two; { echo "$k"; }\n', "one\ntwo\n"),
    "octal subscript error": (
        'a=(x); printf "%s\\n" "${a[08]}"; echo should-skip\necho next\n',
        "next\n",
    ),
    "UTF-8 adjacent expansions": ("x=好; printf '%s\\n' あ${x}は\n", "あ好は\n"),
    "continued regex operand": (
        "[[ abc == abc &&\n abc != def ]] && echo yes\n",
        "yes\n",
    ),
    "heredoc after ordinary alias": (
        "shopt -s expand_aliases\nalias a=: \n{ a\nf(){ cat <<'TEXT'\nbody data\nTEXT\n}\n}\nf\n",
        "body data\n",
    ),
}


def input_workloads():
    case = "case match in\n" + "".join(f"x{i}) : ;;\n" for i in range(600))
    block = 'if :; then\nv="${HOME}/' + "x" * 130 + '"\nfi\n'
    script = (
        "shopt -s expand_aliases\nalias unused=:\nf(){\n"
        + block * 900
        + "echo ok\n}\nf\n"
    )
    assert len(script.encode()) > 128 * 1024
    return {
        "case pipe": (case + "match) echo ok ;;\nesac\n", "pipe"),
        "large source": (script, "source"),
    }


def proposal_workloads():
    for scale in (1, 2, 4):
        n = 2000 * scale
        yield (
            "indexed conditional",
            n,
            (
                f"a=(1 2 3 4 5 6 7 8 9 10); s=0; for ((i=0;i<{n};i++)); "
                'do ((s += (i&1) ? a[i%10] : 1)); done; echo "$s"'
            ),
            str(n // 2 * 7),
            (),
        )
        yield (
            "indexed arithmetic update",
            n,
            (
                f"a=(1 2 3 4); for ((i=0;i<{n};i++)); do ((a[i%4]++)); done; "
                'echo "${a[*]}"'
            ),
            " ".join(str(k + n // 4) for k in (1, 2, 3, 4)),
            (),
        )
        n = 8 * scale
        choices = "{a," * n + "b" + "}" * n
        yield (
            "nested brace choices",
            n,
            (
                "f(){ set -- " + choices + "; n=$#; }; "
                'for ((i=0;i<200;i++)); do f; done; echo "$n"'
            ),
            str(n + 1),
            (),
        )
        n = 128 * scale
        yield (
            "syntax-only if blocks",
            n,
            ("f(){\n" + 'if :; then v="${HOME}/item"; fi\n' * n + "}\nf\n"),
            None,
            ("-n",),
        )
        n = 1000 * scale
        yield (
            "static regex captures",
            n,
            (
                f"v=ab1; for ((i=0;i<{n};i++)); do [[ $v =~ ^(ab)([0-9])$ ]] || exit 1; "
                'done; echo "${BASH_REMATCH[1]}/${BASH_REMATCH[2]}"'
            ),
            "ab/1",
            (),
        )
        n = 24 * scale
        patterns = "".join(f"[[ $v =~ ^(tag{k}|abc)$ ]] || exit 1\n" for k in range(n))
        yield (
            "regex working set",
            n,
            (
                "v=abc; f(){\n" + patterns + f"}}\nfor ((i=0;i<{1920 // n};i++)); "
                'do f; done; echo "${BASH_REMATCH[1]}"'
            ),
            "abc",
            (),
        )
        n = 256 * scale
        yield (
            "400 quoted array joins",
            n,
            (
                "a=({1.." + str(n) + "}); IFS=,; "
                'for ((i=0;i<400;i++)); do v="${a[@]}"; done; echo "${v%% *}/${v##* }"'
            ),
            f"1/{n}",
            (),
        )


def benchmark_proposals():
    settings = {**context, "env": {**context["env"], "LC_ALL": "C"}}
    for label, n, source, expected, flags in proposal_workloads():
        elapsed = {s: [] for s in shells}
        path = Path(workdir, "proposal.sh")
        path.write_text(source + "\n")
        for i in range(6):
            for shell in shells[i % len(shells) :] + shells[: i % len(shells)]:
                start = time.perf_counter()
                result = subprocess.run(
                    [shell, "--noprofile", "--norc", *flags, str(path)],
                    capture_output=True,
                    check=False,
                    **settings,
                )
                if i:
                    elapsed[shell].append((time.perf_counter() - start) * 1000)
                output = "" if expected is None else expected + "\n"
                assert (result.returncode, result.stdout) == (0, output), (
                    label,
                    shell,
                    result,
                )
        print(
            label,
            n,
            {labels[s]: round(statistics.median(t), 2) for s, t in elapsed.items()},
        )


def benchmark():
    workloads = {
        **input_workloads(),
        "nested if pipe": (
            "if :; then\n"
            + 'if :; then\nv="${HOME}/item"\nfi\n' * 350
            + "echo ok\nfi\n",
            "pipe",
        ),
        "nested extglob": (
            'p="a*(a*(a*(a*(a))))"; s='
            + "a" * 30
            + "; for ((i=0;i<12;i++)); do [[ $s == $p ]] || exit 1; done; echo ok\n",
            "string",
        ),
        "variable slices": (
            "s="
            + "a" * 48000
            + "; for ((i=0;i<48000;i+=4)); do v=${s:i:1}; done; [[ $v == a ]] && echo ok\n",
            "string",
        ),
    }
    workloads["conditional pipe"] = (
        "[[ -n x "
        + "\\\n".join([""] + [f"&& -n y{i} " for i in range(360)])
        + "\\\n ]] && echo ok\n",
        "pipe",
    )
    defs = "".join(f"alias item{i}=: \n" for i in range(180))
    workloads["alternating nested aliases"] = (
        "shopt -s expand_aliases\n"
        + defs
        + "alias left=': $(false)' right=': $(true)'\nf(){\n"
        + "left; right\n" * 180
        + "}\necho ok\n",
        "source",
    )
    for name, (source, mode) in workloads.items():
        elapsed = {s: [] for s in shells}
        for repetition in range(3):
            for s in (
                shells[repetition % len(shells) :] + shells[: repetition % len(shells)]
            ):
                t = time.perf_counter()
                result = run(s, source, mode)
                elapsed[s].append((time.perf_counter() - t) * 1000)
                assert (result.stdout, result.returncode) == ("ok\n", 0), (
                    name,
                    s,
                    result,
                )
        print(
            name,
            {
                labels[s]: round(statistics.median(times), 2)
                for s, times in elapsed.items()
            },
        )


with tempfile.TemporaryDirectory() as workdir:
    context = {
        "cwd": workdir,
        "env": {
            "HOME": workdir,
            "PATH": os.defpath,
            "LC_ALL": "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8",
        },
        "text": True,
        "timeout": 20,
    }
    backslashes = Path(workdir, "backslash-files")
    backslashes.mkdir()
    (backslashes / "a\\").mkdir()
    (backslashes / "x\\").touch()
    sort_files = Path(workdir, "sorted-files")
    sort_files.mkdir()
    (sort_files / "tiny").write_bytes(b"x")
    (sort_files / "large").write_bytes(b"x" * 100)
    (sort_files / "dangling").symlink_to("ordinary-absent-file")
    failures = []
    for name, (source, expected) in cases.items():
        modes = (
            ("pipe", "redirect")
            if name == "shared stdin"
            else (
                ("pipe", "file")
                if name == "octal subscript error"
                else ("pipe", "string", "file")
            )
        )
        for mode in modes:
            for s in shells[:2]:
                result = run(s, source, mode)
                if result.stdout != expected or result.returncode:
                    failures.append(
                        (
                            name,
                            mode,
                            Path(s).name,
                            result.stdout,
                            result.returncode,
                            result.stderr[:240],
                        )
                    )
    for source, diagnostic, omitted in (
        ("readonly r=1; (( r=2 ))", "r: readonly variable", "((: r:"),
        ("set -u; (( r ))", "r: unbound variable", "((: r:"),
        (
            "readonly s=5; declare -n n=s; let n=8",
            "s: readonly variable",
            "n: readonly",
        ),
        ('r=1/0; echo "$((r))"', "1/0: division", ""),
    ):
        for shell in shells[:2]:
            result = run(shell, source)
            if (
                result.returncode == 0
                or diagnostic not in result.stderr
                or (omitted and omitted in result.stderr)
            ):
                failures.append(("arithmetic diagnostic", shell, source, result))
    # POSIX backquote processing removes the escape on a double quote
    # in an expanding here-document. Default mode passes it to the inner shell.
    document = "cat <<TEXT\n" + r"""`printf '%s' \"ok\"`""" + "\nTEXT\n"
    for flags, expected in (((), '"ok"\n'), (("--posix",), "ok\n")):
        for shell in shells[:2]:
            result = run(shell, document, mode="pipe", options=flags)
            if (result.stdout, result.returncode) != (expected, 0):
                failures.append(("here-document backquote", flags, shell, result))
    # An alias rendering check uses only inert text, without executing the definition.
    declaration = "shopt -s expand_aliases\nalias a=: \n{ : long-padding-for-function-offset\na\nf(){ cat <<'TEXT'\nbody data\nTEXT\n}\n}\ndeclare -f f\n"
    for s in shells[:2]:
        result = run(s, declaration)
        if result.stdout.count("body data") != 1 or result.returncode:
            failures.append(("function body extent", s, result.stdout, result.stderr))
    for s in shells[:2]:
        source = "if true &\nthen\necho ok\nfi\n"
        formatted = run(s, source, mode="file", options=("--pretty-print",))
        if run(s, formatted.stdout).stdout != "ok\n":
            failures.append(("background pretty-print", s, formatted.stdout))
    compact = "f() { if true; then echo ok; fi; }\n"
    for shell in shells[:2]:
        formatted = run(shell, compact, mode="file", options=("--pretty-print",))
        if run(shell, formatted.stdout + "\nf\n").stdout != "ok\n":
            failures.append(("compact brace pretty-print", shell, formatted.stdout))
        if shell == shells[0] and formatted.stdout != compact:
            failures.append(("compact brace layout", shell, formatted.stdout))
    for name, (source, mode) in input_workloads().items():
        for shell in shells[:2]:
            result = run(shell, source, mode)
            if (result.stdout, result.returncode) != ("ok\n", 0):
                failures.append((name, shell, result.stdout, result.stderr[:240]))
    for expr in ("(( a[1+]++ ))", "[[ a[1+] -eq 1 ]]", "let 'a[1+]++'"):
        source = f"declare -a a; {expr}; echo same\necho later\n"
        for mode in ("string", "pipe", "file"):
            expected = ("", 1) if mode == "string" else ("later\n", 0)
            for shell in shells[:2]:
                result = run(shell, source, mode)
                if (
                    result.stdout,
                    result.returncode,
                ) != expected or "1+" not in result.stderr:
                    failures.append(
                        (
                            expr,
                            mode,
                            shell,
                            result.stdout,
                            result.returncode,
                            result.stderr,
                        )
                    )
    for shell in shells[:2]:
        result = run(shell, "[[ a\n]] && echo wrong\n")
        if result.returncode != 2 or result.stdout:
            failures.append(("bare conditional word before newline", shell, result))
    # Compare inline and preceding locale assignment against the same libc.
    # The Linux release links musl; its en_US range and equivalence tables
    # can differ from the system's GNU Bash linked against glibc.
    checks = {}
    for shell in shells[:2]:
        setup = "unset LC_ALL; LC_COLLATE=C; shopt -u globasciiranges; v=b; "
        inline = run(
            shell, setup + 'printf "%s %s" "${LC_ALL=en_US.UTF-8}" "${v/[A-C]/X}"'
        )
        separate = run(
            shell, setup + 'LC_ALL=en_US.UTF-8; printf "%s %s" "$LC_ALL" "${v/[A-C]/X}"'
        )
        if inline.stdout != separate.stdout or inline.returncode or separate.returncode:
            failures.append(("live range locale", shell, inline, separate))
        equivalence = (
            'p="[[=a=]]"; for c in a A à á b; do [[ $c == $p ]]; echo $?; done'
        )
        c = run(shell, "LC_ALL=C; " + equivalence)
        native = run(shell, "LC_ALL=en_US.UTF-8; " + equivalence)
        if c.stdout.splitlines() != [
            "0",
            "1",
            "1",
            "1",
            "1",
        ] or native.stdout.splitlines()[::4] != ["0", "1"]:
            failures.append(("equivalence class", shell, c, native))
        checks[shell] = (inline.stdout, native.stdout)
    if sys.platform == "darwin" and checks[shells[0]] != checks[shells[1]]:
        failures.append(("Darwin collation comparison", checks))
    for item in failures:
        print(item)
    if failures:
        raise SystemExit(f"{len(failures)} failures")
    print(f"{len(cases) + 17} language checks passed")
    if args.bench:
        benchmark()
        benchmark_proposals()

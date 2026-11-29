#!/usr/bin/env python3
"""Bounded third-round language comparison. Pass release Tonari and GNU Bash."""
import argparse
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser(description=__doc__)
parser.add_argument("tonari", type=Path)
parser.add_argument("bash", type=Path)
parser.add_argument("--bench", action="store_true")
parser.add_argument("--baseline", type=Path)
args = parser.parse_args()
shells = [str(p.resolve()) for p in (args.tonari, args.bash)]
if args.baseline:
    shells.append(str(args.baseline.resolve()))


def run(shell, source, mode="string", options=()):
    argv = [shell, "--noprofile", "--norc", *options]
    if mode == "string":
        return subprocess.run([*argv, "-c", source], capture_output=True, **context)
    if mode == "pipe":
        return subprocess.run(argv, input=source, capture_output=True, **context)
    path = Path(workdir, "input.sh")
    path.write_text(source)
    if mode == "file":
        return subprocess.run([*argv, str(path)], capture_output=True, **context)
    if mode == "source":
        return subprocess.run([*argv, "-c", '. "$1"', "review", str(path)], capture_output=True, **context)
    with path.open() as fd:
        return subprocess.run(argv, stdin=fd, capture_output=True, **context)


cases = {
    "live aliases in substitutions": ("""shopt -s expand_aliases
alias q='echo one'; echo "$(q)"
f(){ printf '<%s>\\n' "$(q)" "`q`" "${ q; }"; }
alias q='echo two'
f
""", "one\n<two>\n<two>\n<two>\n"),
    "closed here document substitution": ('v=$(cat <<TEXT\nbody data\nTEXT)\necho "$v"\n', "body data\n"),
    "quoted arithmetic key": ("""declare -A m=([")"]=4); echo $((m[")"]+1))
""", "5\n"),
    "whitespace separators across elements": ('IFS=" :"; set -- "a " ":b"; printf "<%s>\\n" $@\n', "<a>\n<b>\n"),
    "all-element nameref modifiers": ("""a=(one two); declare -n r='a[@]'; IFS=,; printf '<%s>\\n' "${r^^}"
""", "<ONE,TWO>\n"),
    "nameref name modifiers": ('v=blue; declare -n ref=v; echo "${!ref:-f} ${!ref#x} ${!ref^^}"\n', "v v V\n"),
    "continued parameter operator": ('v=AAA; echo "${v/\\\n/A/b}"\n', "bbb\n"),
    "indirect final argument": ('set -- blue teal; echo "${!#:-fallback}"\n', "teal\n"),
    "word class": ('for c in a _ 7 -; do [[ $c == [[:word:]] ]]; echo $?; done\n', "0\n0\n0\n1\n"),
    "case pattern parentheses": ('p="@(a(1)|b)"; for s in "a(1)" b a1; do [[ $s == $p ]]; echo $?; done\n', "0\n0\n1\n"),
    "ungrouped invalid pattern spelling": ('p="@(@([a))"; [[ $p == $p ]]; echo $?\n', "0\n"),
    "prefixed scalar read": ('a=(old); declare -n r=a; a=new b=$r c=${a[0]} env | sort | sed -n \'/^[bc]=/p\'\n', "b=new\nc=new\n"),
    "original alias line numbers": ("shopt -s expand_aliases\nalias both=$':\\n:'\n{ both\nprintf '%s\\n' \"$LINENO\"\n}\n", "4\n"),
    "stored status": ('a=(zero one); declare -n n=\'a[$?]\'; false; printf "%s\\n" "$n"\n', "one\n"),
    "unset status": ("a=(zero one); false; unset 'a[$?]'; printf '%s\\n' \"${a[@]}\"\n", "zero\n"),
    "initialized missing elements": ("set -u; a=(1); b=(); declare -A d=([z]=3); echo $((a[5]+b[3]+d[k]))\n", "0\n"),
    "nameref range": ('a=(1); declare -n r=\'a[-5]\'; printf "<%s>\\n" "$r"; echo next\n', "<>\nnext\n"),
    "inactive operands": ('unset v mark; printf "<%s>\\n" "${v/xx/${mark:=used}}"; echo "${mark-unset}"\n', "<>\nunset\n"),
    "array slice": ('v=abcdef; i=2; echo "${v:i:2}"; v=あいろ; echo "${v:1:1}"\n', "cd\nい\n"),
    "case in function body": ("f(){\ncase x in\na) echo no ;;\nx)\nprintf ok\\\\n\n;;\nesac\n}\nf\n", "ok\n"),
    "nested inline groups": ('f(){\nif :; then\nif :; then\nx=$HOME\nfi\nfi\n}\nf\nprintf ok\n', "ok"),
    "alias closes a group": ('shopt -s expand_aliases\nalias finish="}"\n{\nvalue=42\nfinish\nprintf "%s\\n" "$value"\n', "42\n"),
    "shared stdin": ('f(){\nif :; then\n: "$HOME"\nfi\n}\nf\nread -r value\nfrom input\nprintf "%s\\n" "$value"\n', "from input\n"),
    "extglob nesting": ('p="a*(a*(a*(a)))"; [[ aaaaaaaaaaaaa == $p ]] && echo yes\n', "yes\n"),
    "braced command group": ('x=${ function f { echo ok; }; f; }; echo "$x"\n', "ok\n"),
    "braced nested closers": ('x=${ { echo ok; } }; echo "$x"\n', "ok\n"),
    "word loop braces": ('for k in one two; { echo "$k"; }\n', "one\ntwo\n"),
    "octal subscript error": ('a=(x); printf "%s\\n" "${a[08]}"; echo should-skip\necho next\n', "next\n"),
    "UTF-8 adjacent expansions": ("x=好; printf '%s\\n' あ${x}は\n", "あ好は\n"),
    "continued regex operand": ('[[ abc == abc &&\n abc != def ]] && echo yes\n', "yes\n"),
    "heredoc after ordinary alias": ("shopt -s expand_aliases\nalias a=: \n{ a\nf(){ cat <<'TEXT'\nbody data\nTEXT\n}\n}\nf\n", "body data\n"),
}


def benchmark():
    workloads = {
        "case pipe": ("case match in\n" + "".join(f"x{i}) : ;;\n" for i in range(600)) + "match) echo ok ;;\nesac\n", "pipe"),
        "nested if pipe": ("if :; then\n" + 'if :; then\nv="${HOME}/item"\nfi\n' * 350 + "echo ok\nfi\n", "pipe"),
        "large source": ("shopt -s expand_aliases\nalias unused=: \nf(){\n" + 'if :; then\nv="${HOME}/' + "x" * 130 + '"\nfi\n' , "source"),
        "nested extglob": ('p="a*(a*(a*(a*(a))))"; s=' + 'a'*30 + '; for ((i=0;i<12;i++)); do [[ $s == $p ]] || exit 1; done; echo ok\n', "string"),
        "variable slices": ('s=' + 'a'*48000 + '; for ((i=0;i<48000;i+=4)); do v=${s:i:1}; done; [[ $v == a ]] && echo ok\n', "string"),
    }
    value, mode = workloads["large source"]
    head, block = value.split('f(){\n', 1)
    workloads["large source"] = (head + 'f(){\n' + block*900 + 'echo ok\n}\nf\n', mode)
    for name, (source, mode) in workloads.items():
        elapsed = {s: [] for s in shells}
        for repetition in range(3):
            for s in shells[repetition % len(shells):] + shells[:repetition % len(shells)]:
                t = time.perf_counter()
                result = run(s, source, mode)
                elapsed[s].append((time.perf_counter()-t)*1000)
                assert (result.stdout, result.returncode) == ("ok\n", 0), (name, s, result)
        print(name, {Path(s).name: round(statistics.median(times), 2) for s, times in elapsed.items()})


with tempfile.TemporaryDirectory() as workdir:
    context = dict(cwd=workdir, env={"HOME":workdir, "PATH": os.defpath, "LC_ALL":"en_US.UTF-8"}, text=True, timeout=20)
    failures = []
    for name,(source,expected) in cases.items():
        modes = ("pipe","redirect") if name == "shared stdin" else (("pipe","file") if name == "octal subscript error" else ("pipe","string","file"))
        for mode in modes:
            for s in shells[:2]:
                result = run(s,source,mode)
                if result.stdout != expected or result.returncode:
                    failures.append((name, mode, Path(s).name, result.stdout, result.returncode,result.stderr[:240]))
    # An alias rendering check uses only inert text, without executing the definition.
    declaration = "shopt -s expand_aliases\nalias a=: \n{ : long-padding-for-function-offset\na\nf(){ cat <<'TEXT'\nbody data\nTEXT\n}\n}\ndeclare -f f\n"
    for s in shells[:2]:
        result=run(s,declaration)
        if result.stdout.count("body data") != 1 or result.returncode:
            failures.append(("function body extent",s,result.stdout,result.stderr))
    for s in shells[:2]:
        source = 'if true &\nthen\necho ok\nfi\n'
        formatted=run(s,source,mode="file",options=('--pretty-print',))
        if run(s,formatted.stdout).stdout != "ok\n":
            failures.append(("background pretty-print",s,formatted.stdout))
    for item in failures: print(item)
    if failures: raise SystemExit(f"{len(failures)} failures")
    print(f"{len(cases)+2} language checks passed")
    if args.bench: benchmark()

#!/usr/bin/env python3
"""Compare shell input and output through -c, a file, and streamed stdin."""
import argparse
import collections
import concurrent.futures
from pathlib import Path
import re
import subprocess
import tempfile


def cases():
    setup = 'v=雪; set -- "" "a b"; mark() { printf M >&2; printf 結果; }\n'
    for spelling, marker in (("END", "END"), ("'END'", "END"), ('E"N"D', "END"),
                             (r"\END", "END"), ("-END", "\tEND")):
        for word in ("$v", "`mark`", r"\`mark\`", "$(mark)", "${v:+`mark`}", "${unsetvar:+`mark`}",
                     "printf literal", "$1/$2"):
            for gate in ("cat", "false && cat", "true || cat", "f() { cat"):
                script = setup + f"{gate} <<{spelling}\n{word}\n{marker}\n"
                if gate.startswith("f()"):
                    script += "}\nprintf before; f; f\n"
                yield "here", script + "printf done\n"

    for mode in ("", "set -o posix\n"):
        for args in (":", "set --", 'set -- "" "a b"'):
            for operand in ('"$@"', '"${v:-$@}"', '"${v:+$@}"', '"${v:-`printf B`}"'):
                yield "operand", (mode + args + '\nunset v\nf() { printf "<%s>:" "$#"; printf "[%s]" "$@"; }\n'
                                  + f"f {operand}; v=set; f {operand}")
        for body in (r'printf "a b\n\n"', "printf A; false", 'v=z; printf %s "$v"', r'printf "%s" \`printf X\`'):
            for form in ('x=CAPTURE; printf "<%s>:%s/%s" "$x" "$?" "$v"', 'printf "<%s>" CAPTURE',
                         'printf "<%s>" "CAPTURE"', 'v=z; printf "%s" "${v:-CAPTURE}"'):
                yield "backquote", mode + setup + form.replace("CAPTURE", f"`{body}`")

    programs = ["'printf' '\"[%s]\"' '\"$v\"'", """'printf "<%s>"' '' '"$v"'""",
                "'false'", "''", "'printf A; false'"]
    for prefix in ("", "builtin ", "command "):
        for program in programs:
            for form in ('EVAL; printf ":%s" "$?"', '{ EVAL; printf ":%s" "$?"; } 2>err',
                         'EVAL | cat; printf ":%s" "${PIPESTATUS[*]}"'):
                yield "eval", setup + form.replace("EVAL", f"{prefix}eval {program}")

    for pipe in ("", " | cat", " |& cat"):
        for redirect in (">out 2>err", "2>&1 >out", ">out 2>&1", "2>&-", "2>err <missing",
                         "<missing 2>err", "3>&1 1>&2 2>&3 3>&-", "2>>err"):
            yield "redirect", (setup + "f() { printf O; printf E >&2; }; "
                               + f'f {redirect}{pipe}; printf "A:%s" "$?"; printf B >&2')
    for lastpipe in ("-s", "-u"):
        for pipefail in ("-o", "+o"):
            for pipeline in (r'printf "x\n" | read -r v', "false | true", "false | set +o pipefail",
                             "false | set -o pipefail", "printf X | cat | cat", "true | false | false"):
                yield "pipe", (setup + f"shopt {lastpipe} lastpipe; set {pipefail} pipefail; {pipeline}; "
                               + 'printf "/%s/%s/%s" "$?" "${PIPESTATUS[*]}" "$v"')
    for spelling, marker in (("<(printf $'ok')", "<(printf 'ok')"), ('$(printf $"ok")', '$(printf "ok")'),
                             ('"$(printf "x y")"', '$(printf x y)')):
        yield "marker", setup + f"cat << {spelling}\n$v\n{marker}\nprintf ok"
    for suffix in (')"', ')\\\n"', ')"; printf ok'):
        yield "compact", setup + f'x="$(cat <<E\nbody\nE{suffix}\nprintf "[%s]" "$x"'
    for mode in ("", "set -o posix; "):
        for command in ("cat", "f", "command cat"):
            for pipeline in ("STAGE | cat", "printf z | STAGE"):
                yield "stage", (setup + "f() { cat; }; " + mode + pipeline.replace("STAGE", f"x=pref {command} <<E")
                                + '\n${BASH_SUBSHELL:-}|\\$\nE\n')
    yield "input-only", """printf ABC > 'x<<y'; v=`< 'x<<y'`; printf '[%s]:%s' "$v" "$?" """
    yield "input-only", 'printf ABC > log; v=`<log\n`; printf "[%s]:%s" "$v" "$?"'
    yield "syntax", """shopt -s expand_aliases\nalias q=$'printf A\\nif'\nv=`q`; printf '<%s>:%s' "$v" "$?" """
    yield "prompt", """x=OK; p='start${x:-`if`}end'; printf '<%s>' "${p@P}" """
    yield "history", 'set -o history\nhistory -c\nv=`printf PRE\nhistory 1`\nprintf "<%s>\\n" "$v"'
    yield "verbose", 'set -v\nv=`printf A\nprintf B`\nprintf "<%s>\\n" "$v"\n'

    for caller in ("eval", "builtin eval", "command eval"):
        for branch in ('if [[ -n "$1" ]]; then printf Y; else printf N; fi',
                       'case $1 in "") printf N;; 雪*) printf Y;; esac'):
            for io in (">out 2>err", "2>err | cat", "2>&1 >out"):
                yield "eval-streams", (f"f() {{ {caller} '{branch}; printf E >&2; printf %s `printf Z`' {io}; }}\n"
                                       + 'f ""; f 雪; printf Q; printf R >&2')
    for term in ("ENDx", " END", "EN", "雪"):
        yield "near-marker", ("cat <<'END' >out | cat\n" + term + "\n`printf Z`\nEND\nprintf Q")
    for spelling in ("$(cat)", "`cat`"):
        yield "pipe-capture", 'printf 雪 | printf "[%s]" "' + spelling + '"; printf done'

    for mode in ("", "set -o posix; "):
        for assign in ("", 'v="$BASH_SUBSHELL" '):
            for cmd in ("/bin/cat", "f", "command /bin/cat", "read -r line"):
                for redirect, body in (('<<<"$BASH_SUBSHELL"', ""),
                                       ('>"o$BASH_SUBSHELL" <<<"$BASH_SUBSHELL"', ""),
                                       ("<<E", "$BASH_SUBSHELL\nE\n"),
                                       ('<<"E" >"o$BASH_SUBSHELL"', "v\nE\n"),
                                       ('<<E >"o$BASH_SUBSHELL"', "$BASH_SUBSHELL\nE\n"),
                                       ('>"o$BASH_SUBSHELL" <<E', "$BASH_SUBSHELL\nE\n")):
                    stage = assign + cmd + " " + redirect
                    for pipeline in (stage + " | cat", "printf X | " + stage):
                        yield "stage-redirect", ('f() { printf "%s/" "$v"; cat; }; ' + mode + pipeline
                                                 + "\n" + body + 'printf "/%s" "$?"')


def diagnostics(topic, data):
    if topic in ("compact", "syntax"):
        return bool(data), data.count(b"warning:")
    # These two failures have shell-specific command names and locations.
    return re.sub(rb"(?m)(?:/[^:\n]*?/bash|script|tonari): (?:line [0-9]+: )?(missing: No such file or directory|2: Bad file descriptor)$",
                  rb"\1", data)


def observe(shell, topic, script, route):
    with tempfile.TemporaryDirectory() as directory:
        cwd = Path(directory)
        argv = [shell, "--noprofile", "--norc"]
        if route == "file":
            (cwd / "script").write_text(script)
            argv.append("script")
        else:
            argv.extend(["-s"] if route == "stdin" else ["-c", script])
        result = subprocess.run(argv, input=script.encode() if route == "stdin" else b"",
                                capture_output=True, cwd=cwd, timeout=5,
                                env={"LC_ALL": "C", "PATH": "/usr/bin:/bin", "HOME": directory})
        files = {p.name: diagnostics(topic, p.read_bytes()) for p in cwd.iterdir() if p.name in ("out", "err", "log", "x<<y", "o0", "o1", "o2")}
        return result.returncode, result.stdout, diagnostics(topic, result.stderr), files


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("tonari", type=Path)
    parser.add_argument("--bash", type=Path, required=True)
    parser.add_argument("--route", choices=("command", "file", "stdin"), action="append")
    options = parser.parse_args()
    shells = [options.bash.resolve(), options.tonari.resolve()]
    routes = options.route or ["command", "file", "stdin"]
    trials = [(topic, source, route) for topic, source in cases() for route in routes]

    def compare(trial):
        topic, script, route = trial
        before, after = (observe(shell, topic, script, route) for shell in shells)
        if (topic == "redirect" and "f 2>&-;" in script
                and before == (0, b"OA:1", b"B2: Bad file descriptor\n", {})):
            # The diagnostic is emitted while fd 2 is closed. GNU stdio
            # can flush the old failure after fd 2 is restored.
            before = (0, b"OA:1", b"B", {})
        return before, after

    totals = collections.Counter()
    differences = 0
    with concurrent.futures.ThreadPoolExecutor(max_workers=4) as pool:
        for (topic, script, route), (bash, tonari) in zip(trials, pool.map(compare, trials)):
            totals[topic] += 1
            if bash != tonari:
                differences += 1
                print(f"{topic} ({route})\n{script}\nBash {bash!r}\nTonari {tonari!r}", flush=True)
    print(f"{sum(totals.values())} cases, {differences} differences. {dict(totals)}")
    return int(differences != 0)


if __name__ == "__main__":
    raise SystemExit(main())

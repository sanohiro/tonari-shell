"""Run from the repository root with PYTHONPATH=tools. Pass absolute shell paths."""
import os
import statistics
import subprocess
import sys
import tempfile
import time

from bench_noninteractive import korn, reuse


def inputs(suite):
    if suite == "index":
        for name, source in korn():
            if name in ("indexed", "assoc"):
                yield name, source
        for name, body in [
            ("offset", 'v=${a[i + 1]}'), ("stride", 'v=${a[i*step]}'),
            ("ring", 'a[i%4]=$i'), ("copy", 'a[i+1]=${a[i]}'), ("plain", 'a[i]=$i'),
            ("fixed", 'a[1]=$i'), ("sparse", 'a[90000]=$i'), ("fallback", 'v=${a[(i+1)%4]}'),
        ]:
            yield name, ('a=(one two three four); step=2; v=; for ((n=0;n<3000;n++)); '
                         'do for ((i=0;i<3;i++)); do ' + body
                         + ';done;done;echo "$v:${a[1]}:${a[3]}:${a[90000]}"')
    elif suite == "args":
        for name, arg in [
            ("idx", '"${a[i%4]}"'), ("plain", '"${a[1]}"'), ("assoc", '"${m[$k]}"'),
            ("state", '"${a[j++%4]}"'), ("base", '"$k"'), ("mix", '"${a[i%4]}" "${m[$k]}" "$k"'),
        ]:
            yield name, ('a=(aa "b b" "*" "");declare -A m; m[key]="text *"; k=key; j=0; '
                         'for ((i=0;i<5000;i++));do printf "<%s>" ' + arg + ';done; echo "$j"')
    elif suite == "groups":
        for name in ("variable", "run"):
            yield name, dict(reuse())[name]
        for name, unit, choices in [
            ("mixed", "abc", "ab|c"), ("pfx", "ab", "a|ab"), ("sfx", "ab", "b|ab"),
            ("utf", "日本a", "日本|a"), ("token", "foo,", "foo|,|bar|baz"), ("same", "aaaa", "aa|a"),
        ]:
            for kind, body in [("test", f"[[ $a == +({choices}) ]] || exit 1"),
                               ("trim", "v=${a%%+(" + choices + ")}")]:
                yield name + kind, ('shopt -s extglob; v=; a=' + unit * 24
                                    + '; for ((i=0;i<100;i++));do ' + body + ';done;echo "$i:$v"')
    elif suite in ("suffix", "small"):
        for n in ([128, 256, 512] if suite == "small" else [512, 1024, 2048, 4096]):
            for key, expr in [
                ("replace", "/%+(aa|bb)/X"), ("overlap", "%%+(a|ba)"), ("sub", "/%+(a|ba)/X"),
                ("inner", "//+(aa|bb)d/X"), ("simple", "%%+(aa|bb)"),
            ]:
                yield key + str(n), ('shopt -s extglob; v=' + 'a' * n + 'caa; y=${v' + expr
                                     + '};echo "${#y}:${y: -3}"')
    elif suite == "early":
        for n in [32768, 65536, 131072]:
            for key, op in [("short", "#"), ("long", "##"), ("prefix", "/#"), ("first", "/"), ("all", "//")]:
                yield key + str(n), (f"shopt -s extglob; printf -v x '%0{n}d' 0; v=ab$x; for i in {{1..6}};do y="
                                     + '${v' + op + '+(ab|c)' + ('/X' if '/' in op else '') + '};done; echo ${#y}')
    elif suite == "lastarg":
        for n in [4096, 8192, 16384, 65536]:
            for key, op in [("array", ': "${b[0]}"'), ("scalar", ': "$v"'), ("bare", ': $v'),
                            ("alternating", ': "${b[i%2]}"'), ("first", ': "${b[0]}" end')]:
                yield key + str(n), (f"printf -v v '%0{n}d' 0; " + 'b=("$v" "${v}b"); '
                                     + 'for ((i=0;i<2000;i++)); do ' + op + ';done; echo "${#_}"')
    elif suite == "large":
        for n in [32, 129, 4096, 16384, 32768, 65536]:
            count = 5000 if n <= 4096 else 2000
            for key, body in [("set", 'a[0]=${b[i%2]}'), ("same", 'a[0]=${b[0]}'), ("arg", ': "${b[0]}"')]:
                yield key + str(n), (f'printf -v v "%{n}s" a; a=(x); b=("$v" "${{v}}b"); for ((i=0;i<{count};i++)); do '
                                     + body + '; done; echo "${#a[0]}"')
        yield from ((k, v) for k, v in reuse() if k.startswith("tail"))
    else:
        raise ValueError(suite)


if __name__ == "__main__":
    suite, *shells = sys.argv[1:]
    warm, runs = (2, 12) if suite in ("index", "args", "groups") else (1, 7 if suite in ("large", "lastarg") else 5)
    with tempfile.TemporaryDirectory() as home:
        env = dict(PATH=os.environ["PATH"], HOME=home, LC_ALL="en_US.UTF-8")
        for name, source in inputs(suite):
            samples = {s: [] for s in shells}
            expected = None
            for n in range(-warm, runs):
                k = n % len(shells)
                for shell in shells[k:] + shells[:k]:
                    with subprocess.Popen(
                        [shell, "-c", "echo ready; read -r gate || exit 1; " + source],
                        env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                    ) as proc:
                        assert proc.stdout.readline() == b"ready\n"
                        start = time.perf_counter_ns()
                        out, err = proc.communicate(b"go\n", timeout=10)
                        ms = (time.perf_counter_ns() - start) / 1e6
                        if expected is None:
                            expected = out
                        assert out == expected and not err and not proc.returncode, (name, shell, err)
                        if n >= 0:
                            samples[shell].append(ms)
            print(name, *(f"{statistics.median(s):.3f}({min(s):.2f}-{max(s):.2f})"
                          for s in samples.values()), flush=True)

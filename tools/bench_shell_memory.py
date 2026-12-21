"""Compare live shell memory, peak and operation time at verified script checkpoints."""
import argparse
import csv
import ctypes
import os
import runpy
import select
import statistics
import subprocess
import sys
import tempfile
import time
from collections import defaultdict
from pathlib import Path

from bench_history import PROMPT, terminal
from bench_io import read_until


def memory(pid):
    """Sample live RSS, Linux PSS, macOS footprint and the platform peak in KiB."""
    if sys.platform == "darwin":
        # Darwin sys/resource.h, rusage_info_v4. The UUID occupies the first two words.
        fields = (ctypes.c_uint64 * 37)()
        if LIBPROC.proc_pid_rusage(pid, 4, ctypes.byref(fields)):
            raise OSError(ctypes.get_errno(), "proc_pid_rusage")
        return fields[8] // 1024, None, fields[9] // 1024, fields[30] // 1024
    proc = Path(f"/proc/{pid}")
    def kib(path, label):
        return next(int(s.split()[1]) for s in path.splitlines() if s.startswith(label))
    rollup = (proc / "smaps_rollup").read_text()
    return kib(rollup, "Rss:"), kib(rollup, "Pss:"), None, kib((proc / "status").read_text(), "VmHWM:")


LIBPROC = ctypes.CDLL("/usr/lib/libproc.dylib", use_errno=True) if sys.platform == "darwin" else None


def workloads(root, completion, compat_dir):
    (root / "lines").write_text("abcdefghij\n" * 50000)
    (root / "functions").write_text("".join(
        f'f{i}() {{ a=v{i} b=w{i} :; }}\n' for i in range(2000)))
    path = root / "files"
    path.mkdir()
    for i in range(4096):
        (path / f"item{i:04}").touch()
    # Each command sets answer; the driver checks it after the cold and warm call.
    cases = {
        "idle": ("", "answer=ok", "ok"),
        "loop-if-case": ("", 'n=0; for ((i=0;i<4000;i++)); do if ((i%2)); then case $i in *1) ((n++));; esac; fi; done; answer=$n', "400"),
        "printf": ("", 'for ((i=0;i<2000;i++)); do printf "%06d\\n" "$i"; done > output; read -r answer < output', "000000"),
        "dense-array": ("", 'a=(); for ((i=0;i<50000;i++)); do a+=("v$i"); done; answer=${#a[@]}/${a[49999]}', "50000/v49999"),
        "sparse-array": ("", 'a=(); for ((i=0;i<10000;i++)); do a[i*100]="v$i"; done; answer=${#a[@]}/${a[999900]}', "10000/v9999"),
        "assoc-index": ("declare -A a", 'a=(); for ((i=0;i<50000;i++)); do a[k$i]="v$i"; done; answer=${#a[@]}/${a[k49999]}', "50000/v49999"),
        "assoc-list": ('declare -A a; for ((i=0;i<50000;i++)); do a[k$i]="v$i"; done', 'n=0; for k in "${!a[@]}"; do ((n++)); done; answer=$n', "50000"),
        "scalar-vars": ("", 'for ((i=0;i<10000;i++)); do printf -v "var$i" %s "$i"; done; answer=$var9999', "9999"),
        "mapfile": ("", 'mapfile -t a < lines; answer=${#a[@]}/${a[49999]}', "50000/abcdefghij"),
        "mapfile-edit": ('mapfile -t a < lines', 'a[15000]=0123456789; a[-1]=末; answer=${#a[@]}/${a[15000]}/${a[-1]}', "50000/0123456789/末"),
        "glob": ("", 'set -- files/item*; answer=$#/$1', "4096/files/item0000"),
        "expand": ('v=abxcd', 'for ((i=0;i<5000;i++)); do s=${v//x/-}; done; answer=$s', "ab-cd"),
        "eval": ('code=\'((n+=2)); : "$n"\'', 'n=0; for ((i=0;i<1000;i++)); do eval "$code"; done; answer=$n', "2000"),
        "functions": ("", 'source functions && f1999 && answer=ok', "ok"),
        "pipeline": ("set -o pipefail", 'printf "ok\\n" | /bin/cat > output && read -r answer < output', "ok"),
        "substitution": ("", 'answer=$(printf "%s" captured)', "captured"),
        "heredoc": ('x=content', 'read -r answer <<EOF\n$x\nEOF', "content"),
        "path-cache": ("", 'hash sh && path=$(hash -t sh) && answer=${path##*/}', "sh"),
        "service-lookup": ("", 'compgen -A service -- ssh > services; while read -r name; do if [[ $name == ssh ]]; then answer=$name; break; fi; done < services', "ssh"),
        "service-repeat": ("", 'for ((i=0;i<200;i++)); do compgen -A service -- ssh > services || return 1; done; answer=ok', "ok"),
        "large-export": (
            'printf -v v "%65536s" ""; for ((i=0;i<8;i++)); do export "MEM$i=$v"; done; unset v',
            """/bin/sh -c 'test "${#MEM0}:${#MEM7}:${TAG-}" = 65536:65536:' &&
            TAG=one /bin/sh -c 'test "${#MEM0}:${#MEM7}:$TAG" = 65536:65536:one' && answer=ok""", "ok"),
        "env-mutation": (
            "export V=outer",
            """V=outer; /bin/sh -c 'test "$V" = outer' &&
            V=prefix /bin/sh -c 'test "$V" = prefix' || return 1
            V=next; /bin/sh -c 'test "$V" = next' || return 1
            unset V; /bin/sh -c 'test -z "${V+x}"' && export V=outer && answer=ok""", "ok"),
        "child-env": ('export DATA; printf -v DATA "%65536s" ""; export -n STAMP', '/usr/bin/env > envout && STAMP=x /usr/bin/env > envout && while IFS= read -r row; do case $row in STAMP=x) answer=ok;; esac; done < envout', "ok"),
        "history-import": ("set -o history; HISTSIZE=50000", 'history -c; history -r lines; h=$(fc -ln -1); case "$h" in *abcdefghij) answer=ok;; *) return 1;; esac', "ok"),
    }
    if completion:
        cases["bash-completion"] = (
            'BASH_COMPLETION_COMPAT_DIR=$2; BASH_COMPLETION_USER_FILE=/dev/null',
            '. "$1" && declare -F _comp_command >/dev/null && complete -p talk >/dev/null && answer=ok', "ok")
        if (compat_dir / "zellij").is_file():
            cases["zellij-completion"] = (
                'BASH_COMPLETION_COMPAT_DIR=$2; BASH_COMPLETION_USER_FILE=/dev/null; . "$1" || exit 93',
                'COMP_WORDS=(zellij att); COMP_CWORD=1; _zellij zellij att zellij && answer=${COMPREPLY[*]}',
                "attach")
    return cases


WRAPPER_ARGS = " ".join(f"arg{j}" for j in range(20))


def cache_workloads(root):
    """Fixtures for key presentation and function metadata ownership."""
    aliases = [f"alias a{i}=true\n" for i in range(400)]
    funcs = [f"af{i}() {{ :; }}\n" for i in range(400)]
    (root / "alternating").write_text("".join(a + f for a, f in zip(aliases, funcs)))
    (root / "grouped").write_text("".join(aliases + funcs))
    (root / "wrappers").write_text("".join(
        f"wf{i}() {{ : {WRAPPER_ARGS}; }}\n"
        for i in range(2048)))
    (root / "cases").write_text("".join(
        f"cf{i}() {{ case $1 in\n" + "".join(
            f"k{j}|alt{j}) result={j};;\n" for j in range(16)) + "esac; }\n"
        for i in range(200)))
    comment = "#" + "x" * 131072 + "\n"
    for separate in (False, True):
        (root / ("separate" if separate else "adjacent")).write_text("".join(
            f"pf{i}() {{ result={i}; }}"+ ("\n" if separate else " ") + comment
            for i in range(32)))
    cases = {}
    for file in ("alternating", "grouped"):
        cases["alias-" + file] = ("set -o posix", f". ./{file} && af399 && alias a399 >/dev/null && answer=ok", "ok")
    for file in ("adjacent", "separate"):
        cases["comment-" + file] = ("", f". ./{file} && pf31 && answer=$result", "31")
    for file, body in (("pipelines", ": | :"), ("loops", "for v in word; do :; done")):
        (root / file).write_text("".join(
            f"{alias}af{i}() {{ {body}; }}\n" for i, alias in enumerate(aliases)))
        cases["alias-" + file] = ("set -o posix", f". ./{file} && af399 && answer=ok", "ok")
    (root / "padded").write_text("".join(
        f"pf{i}() {{ :; }}" + " " * 131072 + "\n" for i in range(32)))
    cases["whitespace-wrappers"] = ("", ". ./padded && pf31 && answer=ok", "ok")
    cases["stored-cases"] = ("", ". ./cases && cf199 alt15 && answer=$result", "15")
    cases["case-calls"] = (". ./cases", "for ((i=0;i<10000;i++)); do cf199 alt15; done; answer=$result", "15")
    cases["print-wrappers"] = (". ./wrappers", "declare -f > printed && wf2047 && answer=ok", "ok")
    for size, prefix in (("short", "k"), ("long", "k" * 256)):
        setup = (f"p={prefix}; declare -A a; "
                 'for ((i=0;i<8192;i++)); do a[$p$i]="v$i"; done')
        cases["keys-" + size] = (setup, 'declare -p a > /dev/null && answer=${#a[@]}/${a[${p}8191]}', "8192/v8191")
        cases["update-" + size] = (setup, 'for ((i=0;i<8192;i++)); do a[$p$i]="x$i"; done; answer=${a[${p}8191]}', "x8191")
    setup = ('for ((i=0;i<2048;i++)); do printf -v "qa${i}_' + "x" * 1024
             + '" %s v; done; export qa_visible=ok; turn=0')
    queries = ('for ((turn=0;turn<80;turn++)); do compgen -e qa > matches || return 1; done; '
               '{ IFS= read -r answer && ! IFS= read -r extra; } < matches')
    cases["export-prefix"] = (setup, queries, "qa_visible")
    cases["export-after-variables"] = (setup, 'compgen -v qa > /dev/null || return 1; ' + queries, "qa_visible")
    return cases


def verify_cache_output(shell, root, name, setup):
    # Check large redirected results in a separate shell, outside all timing
    # and memory samples. Empty or incomplete listings must fail the benchmark.
    env = dict(PATH="/usr/bin:/bin", HOME=str(root), LC_ALL="C", HISTFILE="/dev/null")
    if name == "print-wrappers":
        script = ". ./wrappers && declare -f"
        expected = "".join(
            f"{fn} () \n{{ \n    : {WRAPPER_ARGS}\n}}\n"
            for fn in sorted(f"wf{i}" for i in range(2048)))
    elif name in ("keys-short", "keys-long"):
        script = setup + """
declare -p a > printed-array && unset a && . ./printed-array || exit 1
[[ ${#a[@]} == 8192 ]] || exit 1
for ((i=0;i<8192;i++)); do [[ ${a[$p$i]} == "v$i" ]] || exit 1; done
"""
        expected = ""
    else:
        return
    proc = subprocess.run([shell, "--noprofile", "--norc", "-c", script], cwd=root,
                          env=env, text=True, capture_output=True, timeout=30)
    if proc.returncode or proc.stderr or proc.stdout != expected:
        raise ValueError(f"{shell}: incorrect output for {name} (status {proc.returncode}, {proc.stderr[:300]})")


def growth_workloads(root):
    row = "x" * 29
    (root / "large-lines").write_text((row + "\n") * 300000)
    return {
        "scalar-release": (
            "export keep=outer",
            'for ((i=0;i<10000;i++)); do printf -v "var$i" %s "$i"; done; '
            'last=$var9999; for ((i=0;i<10000;i++)); do unset "var$i"; done; '
            'answer=$last/$keep/${var0-unset}/${var9999-unset}', "9999/outer/unset/unset"),
        "capture-release": ("", 'v=$(/bin/cat large-lines) && answer=${#v}; unset v', "8999999"),
        "mapfile-release": ("", 'mapfile -t a < large-lines && answer=${#a[@]}/${a[-1]}; unset a', "300000/" + row),
        "array-release": ("", 'a=(); for ((i=0;i<150000;i++)); do a+=("$i"); done; answer=${#a[@]}/${a[-1]}; unset a', "150000/149999"),
    }


def sample(shell, root, case, completion, compat_dir, count=2):
    setup, body, expected = case
    script = ('work(){\n' + body + '\n}\n' + setup +
              '\nprintf "READY\\n"; while IFS= read -r phase; do answer=MISSING; '
              'work "$1" "$2" || exit 93; printf "RESULT|%s\\n" "$answer"; done')
    if completion and body.startswith('. "$1"'):
        # Packaged init files use top-level declare; source them in the outer shell.
        script = setup + '\nprintf "READY\\n"; while IFS= read -r phase; do ' + body + ' || exit 93; printf "RESULT|%s\\n" "$answer"; done'
    args = [shell, "--norc", "--noprofile", "-c", script, "bench", completion or "", compat_dir]
    env = dict(PATH="/usr/bin:/bin", HOME=str(root), LC_ALL="C", HISTFILE="/dev/null")
    with subprocess.Popen(args, cwd=root, env=env, stdin=subprocess.PIPE,
                          stdout=subprocess.PIPE, stderr=subprocess.PIPE) as p:
        try:
            def read(expected):
                if not select.select([p.stdout], [], [], 50)[0]:
                    raise TimeoutError((shell, expected))
                value = p.stdout.readline().decode().rstrip("\n")
                if value != expected:
                    raise ValueError((shell, expected, value))
            read("READY")
            rows = [(*memory(p.pid), 0.)]
            for _ in range(count):
                t = time.perf_counter_ns()
                p.stdin.write(b"go\n")
                p.stdin.flush()
                read("RESULT|" + expected)
                elapsed = (time.perf_counter_ns() - t) / 1e6
                rows.append((*memory(p.pid), elapsed))
            out, err = p.communicate(timeout=10)
            if (p.returncode, out, err) != (0, b"", b""):
                raise ValueError((p.returncode, out, err))
            return rows
        finally:
            if p.poll() is None:
                p.kill()


def interactive(shell, root, saved):
    hist = root / "history"
    hist.write_text("".join(f": previous-{i}\n" for i in range(saved)) +
                    ("printf correct > recalled # NEEDLE\n" if saved else ""))
    rc = root / "rc"
    rc.write_text('PS1="tonari$ "; TONARI_SYNTAX_HIGHLIGHT=0; HISTSIZE=60000; '
                  'HISTFILE=$HOME/history; history -c; history -r "$HISTFILE"\n'
                  'pick(){ printf "<%s>" "$@" > argv; }; complete -W candidate pick\n')
    for output in ("argv", "recalled"):
        (root / output).unlink(missing_ok=True)
    with terminal(shell, root, "/usr/bin:/bin", rc, prompt=PROMPT, with_pid=True) as (pid, fd):
        rows = [(*memory(pid), 0.)]
        if saved:
            start = time.perf_counter_ns()
            os.write(fd, b"\x12NEEDLE")
            read_until(fd, b"printf correct > recalled")
            elapsed = (time.perf_counter_ns() - start) / 1e6
            rows.append((*memory(pid), elapsed))
            os.write(fd, b"\x05\r")
            read_until(fd, b"\x1b[?2004h")
            if (root / "recalled").read_bytes() != b"correct":
                raise ValueError("unexpected recalled command")
        start = time.perf_counter_ns()
        os.write(fd, b"pick ca\t")
        read_until(fd, b"ndidate ")
        elapsed = (time.perf_counter_ns() - start) / 1e6
        rows.append((*memory(pid), elapsed))
        os.write(fd, b"X\r")
        read_until(fd, b"\x1b[?2004h")
        if (root / "argv").read_bytes() != b"<candidate><X>":
            raise ValueError("unexpected completed arguments")
        return rows


def saved_history(shell, home):
    """Observe native startup history separately from an explicit history -r."""
    journal = home / ".local/state/tonari/history"
    journal.parent.mkdir(parents=True)
    with journal.open("wb") as shared, (home / ".bash_history").open("wb") as plain:
        for i in range(50000):
            line = f": saved-{i:05d}\n".encode()
            shared.write(b"1\t1\t0\t/tmp\t" + line)
            plain.write(line)
    rc = home / "rc"
    rc.write_text("PS1='tonari$ '; HISTSIZE=60000; HISTFILESIZE=60000\n")
    with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT, with_pid=True) as (pid, fd):
        time.sleep(.1)
        yield "ready", *memory(pid), 0.
        expected = {
            "first": b"49999  : saved-49998\n50000  : saved-49999\n50001  history 3 >result\n",
            "repeat": b"50000  : saved-49999\n50001  history 3 >result\n50002  history 3 >result\n",
            "clear": b"",
        }
        for phase in expected:
            (home / "result").unlink(missing_ok=True)
            start = time.perf_counter_ns()
            os.write(fd, b"history -c; history >result\r" if phase == "clear" else b"history 3 >result\r")
            read_until(fd, PROMPT, initial=read_until(fd, b"\x1b[?2004h"))
            ms = (time.perf_counter_ns() - start) / 1e6
            output = (home / "result").read_bytes()
            if output != expected[phase]:
                raise ValueError(f"incorrect saved history during {phase}")
            yield phase, *memory(pid), ms


def picker_memory(shell, home, directory):
    # Bash pages the listing on Tab. Tonari can also expand the preview
    # and filter all names. Both dismiss it before typing the last byte.
    (home / "files").symlink_to(directory, target_is_directory=True)
    rc = home / "rc"
    rc.write_text("""PS1='tonari$ '
save(){ printf %s "$1" >result; }
bind 'set show-all-if-ambiguous on'
bind 'set page-completions on'
bind 'set completion-query-items 0'
""")
    with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT, with_pid=True) as (pid, fd):
        os.write(fd, b'echo "$BASH_VERSION"\r')
        # The submitted frame may contain the old prompt before echo runs.
        # Wait for the next editor session before inspecting the version.
        banner = read_until(fd, b"\x1b[?2004h")
        read_until(fd, PROMPT, initial=banner.split(b"\x1b[?2004h", 1)[1])
        is_tonari = b"-tonari\r\n" in banner
        yield "ready", *memory(pid), 0.

        def step(keys, marker):
            start = time.perf_counter_ns()
            os.write(fd, keys)
            read_until(fd, marker)
            ms = (time.perf_counter_ns() - start) / 1e6
            return (*memory(pid), ms)

        for turn in range(1, 4):
            (home / "result").unlink(missing_ok=True)
            yield f"tab-{turn}", *step(b"save files/item-\t", b"Tab select" if is_tonari else b"--More--")
            if is_tonari:
                yield f"open-{turn}", *step(b"\x13", b"filter> ")
                yield f"filter-{turn}", *step(b"item-0", b"filter> item-0")
            yield f"close-{turn}", *step((b"\x07" if is_tonari else b"q") + b"Z\r", b"\x1b[?2004h")
            if (home / "result").read_bytes() != b"files/item-Z":
                raise ValueError("wrong argument after closing completion")
        time.sleep(.1)
        yield "idle", *memory(pid), 0.


def journal_turns(shell, home):
    """Measure Tonari's persisted journal through two visible Ctrl-S results."""
    version = subprocess.check_output([shell, "--norc", "-c", 'printf %s "$BASH_VERSION"'],
                                      env={"PATH": "/usr/bin:/bin", "HOME": str(home)})
    if not version.endswith(b"-tonari"):
        raise ValueError(f"{shell} does not read Tonari's shared journal")
    journal = home / ".local/state/tonari/history"
    journal.parent.mkdir(parents=True)
    record = b"1\t4\t0\t/tmp\t"
    padding = (record + b": filler " + b"x" * 119 + b"\n") * 1000
    with journal.open("wb") as file:
        file.write(record + b": NEEDLE-OLDEST\n")
        for _ in range(200):
            file.write(padding)
        file.write(record + b": NEEDLE-NEWEST\n")
    rc = home / "rc"
    rc.write_text("TONARI_SYNTAX_HIGHLIGHT=0; stty -ixon\n")
    with terminal(shell, home, "/usr/bin:/bin", rc, prompt=PROMPT, with_pid=True) as (pid, fd):
        yield ("ready", *memory(pid), 0.)
        for i in range(1, 13):
            os.write(fd, b"\x12NEEDLE")
            read_until(fd, b"NEEDLE': : NEEDLE-NEWEST")
            os.write(fd, b"\x12")
            read_until(fd, b"NEEDLE': : NEEDLE-OLDEST")
            start = time.perf_counter_ns()
            os.write(fd, b"\x13")
            read_until(fd, b"(i-search) `NEEDLE': : NEEDLE-OLDEST")
            os.write(fd, b"\x13")
            read_until(fd, b"NEEDLE': : NEEDLE-NEWEST")
            elapsed = (time.perf_counter_ns() - start) / 1e6
            yield (f"selected-{i}", *memory(pid), elapsed)
            os.write(fd, b"\x07")
            read_until(fd, PROMPT)
            yield (f"released-{i}", *memory(pid), 0.)


def builtin_probes(shells, root, runs, names, writer):
    catalog = runpy.run_path(str(Path(__file__).resolve().parents[1] / "tests/compat/cases.py"))["BUILTINS"]
    env = dict(HOME=str(root), PATH="/usr/bin:/bin", LC_ALL="C", HISTFILE="/dev/null")
    for name in names:
        data = defaultdict(list)
        reference = None
        # fd 3 carries the checkpoint; stdout can contain arbitrary bytes.
        script = ('exec 3>&1 > output;\n' + catalog[name] +
                  '\nrc=$?; builtin printf "%s\\n" "$rc" >&3; IFS= read -r _; exit 0')
        for i in range(runs):
            for shell in shells[i % len(shells):] + shells[:i % len(shells)]:
                with tempfile.TemporaryDirectory(dir=root) as tmp, subprocess.Popen(
                    [shell, "--noprofile", "--norc", "-c", script], cwd=tmp, env=env,
                    stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                ) as p:
                    try:
                        if not select.select([p.stdout], [], [], 10)[0]:
                            raise TimeoutError(name)
                        status = int(p.stdout.readline())
                        data[shell].append(memory(p.pid))
                        out, err = p.communicate(b"\n", timeout=10)
                        result = status, (Path(tmp) / "output").read_bytes(), err
                        if out or p.returncode or (reference is not None and reference != result):
                            raise ValueError((name, shell, result, reference, out, p.returncode))
                        reference = result
                    finally:
                        if p.poll() is None:
                            p.kill()
        for shell, samples in data.items():
            cols = zip(*samples)
            writer.writerow((name, shell, "complete",
                             *(statistics.median(c) if c[0] is not None else "" for c in cols), "", ""))
        sys.stdout.flush()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("shell", type=Path, nargs="+")
    parser.add_argument("--runs", type=int, default=7)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--probes", action="store_true", help="compare existing named builtin probes in fresh shells")
    mode.add_argument("--caches", action="store_true", help="measure associative keys and stored functions")
    mode.add_argument("--journal-turns", action="store_true", help="repeat Ctrl-R/Ctrl-S on a 28 MB Tonari journal")
    mode.add_argument("--growth", action="store_true", help="measure allocate/use/release cycles in the same shell")
    mode.add_argument("--saved-history", action="store_true", help="compare native history at startup and after history -c")
    mode.add_argument("--picker", type=int, help="measure opening and dismissing a file list three times")
    mode.add_argument("--pty", action="store_true", help="measure the editor with empty and imported history")
    parser.add_argument("--cycles", type=int, default=8, help="cycles per shell with --growth (default 8)")
    parser.add_argument("--only", action="append", default=[])
    parser.add_argument("--bash-completion", type=Path)
    parser.add_argument("--compat-dir", type=Path)
    args = parser.parse_args()
    if args.cycles < 1 or (args.cycles != 8 and not args.growth):
        parser.error("--cycles needs a positive count and --growth")
    if args.runs < 1:
        parser.error("runs must be positive")
    shells = [p.resolve() for p in args.shell]
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        (root / "empty").mkdir()
        compat = args.compat_dir.resolve() if args.compat_dir else root / "empty"
        completion = args.bash_completion.resolve() if args.bash_completion else None
        writer = csv.writer(sys.stdout, lineterminator="\n")
        writer.writerow(("case", "shell", "phase", "rss_KiB", "pss_KiB", "footprint_KiB", "peak_KiB", "ms", "p95_ms"))
        if args.probes:
            names = (". : [ alias break builtin command compgen complete compopt continue declare echo enable "
                     "eval export false getopts hash let local mapfile printf read readarray readonly return "
                     "set shift shopt source test true type unset").split()
            if missing := set(args.only) - set(names):
                parser.error(f"unknown builtin probes: {sorted(missing)}")
            builtin_probes(shells, root, args.runs, args.only or names, writer)
            return
        if args.picker is not None:
            if args.picker < 512:
                parser.error("--picker requires at least 512 files for paging")
            directory = root / "names"
            directory.mkdir()
            for i in range(args.picker):
                (directory / f"item-{i:05}-report").touch()
            (directory / "item-zz").touch()
            cases = {f"picker-{args.picker}": directory}
        elif args.saved_history:
            cases = {"saved-history": None}
        elif args.journal_turns:
            cases = {"journal-direction": None}
        elif args.pty:
            cases = {"empty-editor": 0, "saved-editor": 50000}
        elif args.caches:
            cases = cache_workloads(root)
        elif args.growth:
            cases = growth_workloads(root)
        else:
            cases = workloads(root, completion, compat)
        missing = set(args.only) - cases.keys()
        if missing:
            parser.error(f"unknown cases: {sorted(missing)}")
        for name in args.only or cases:
            if args.caches:
                for shell in shells:
                    verify_cache_output(shell, root, name, cases[name][0])
            results = defaultdict(list)
            phases_by_shell = {}
            for i in range(args.runs):
                index = i % len(shells)
                for shell in shells[index:] + shells[:index]:
                    if args.journal_turns or args.picker or args.saved_history:
                        with tempfile.TemporaryDirectory(dir=root) as home:
                            if args.picker:
                                samples = list(picker_memory(shell, Path(home), directory))
                            else:
                                measure = saved_history if args.saved_history else journal_turns
                                samples = list(measure(shell, Path(home)))
                            phases_by_shell[shell] = [row[0] for row in samples]
                            rows = [row[1:] for row in samples]
                    elif args.pty:
                        with tempfile.TemporaryDirectory(dir=root) as home:
                            rows = interactive(shell, Path(home), cases[name])
                    else:
                        rows = sample(shell, root, cases[name], completion, compat, args.cycles if args.growth else 2)
                    results[shell].append(rows)
            for shell, runs in results.items():
                phases = ("ready", "search", "tab") if name == "saved-editor" else (
                    ("ready", "tab") if args.pty else ("ready", "first", "repeat"))
                if shell in phases_by_shell:
                    phases = phases_by_shell[shell]
                elif args.growth:
                    phases = ("ready", *(f"cycle-{i}" for i in range(1, args.cycles + 1)))
                for phase, measurements in zip(phases, zip(*runs)):
                    cols = list(zip(*measurements))
                    values = [round(statistics.median(c), 3) if c[0] is not None else "" for c in cols]
                    p95 = sorted(cols[-1])[(95 * len(runs) - 1) // 100]
                    writer.writerow((name, shell, phase, *values, round(p95, 3)))
            sys.stdout.flush()


if __name__ == "__main__":
    main()

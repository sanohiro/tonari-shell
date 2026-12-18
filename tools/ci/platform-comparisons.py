"""Compare the platform-specific optimizations against the portable implementation."""
from pathlib import Path
import hashlib
import math
import os
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

ROOT = Path.cwd()
TEMP = Path(os.environ["RUNNER_TEMP"])
OUT = ROOT / "results"
BIN = TEMP / "bin"
MAC = sys.platform == "darwin"
REF = Path("/opt/homebrew/bin/bash" if MAC else "/bin/bash")
if MAC and not REF.exists():
    subprocess.run(["brew", "install", "bash"], check=True)
TREE = TEMP / "platform-trial"
# The original implementations and their recorded alternatives all exist at this revision.
subprocess.run(["git", "worktree", "add", "-q", "--detach", TREE, "3999b0e"], check=True)
sys.path.insert(0, str(ROOT / "tools"))
from bench_scripts import sample

NVM_SHA256 = "cd6f374433a22ec01919a834cf59d03e0ba07c226bed460a50ef5eecc38c39ef"


# These archived experiments explicitly compare manual PGO against ordinary O2.
historical_build_script = subprocess.check_output(["git", "show", "9ffe929:tools/build-release.sh"])
def replace(file, old, new):
    p = TREE / file
    text = p.read_text()
    if text.count(old) != 1:
        raise ValueError(f"{file}: expected one match for {old!r}")
    p.write_text(text.replace(old, new))


def build(label, change=lambda: None, **flags):
    subprocess.run(["git", "restore", "."], cwd=TREE, check=True)
    (TREE / "tools/build-release.sh").write_bytes(historical_build_script)
    change()
    # The historical manifest has its own release level. Hold it at the O2 control.
    env = dict(os.environ, CARGO_TARGET_DIR=str(TEMP / "build"), CARGO_PROFILE_RELEASE_OPT_LEVEL="2")
    env.update(flags)
    path = subprocess.check_output(["sh", "tools/build-release.sh"], cwd=TREE, text=True, env=env).strip()
    result = BIN / label
    shutil.copy2(TREE / path, result)
    with (OUT / "variants.txt").open("a") as f:
        print(label, result.stat().st_size, subprocess.check_output(["shasum", "-a", "256", result], text=True).split()[0], file=f)
    return result


def run(label, driver, *args, affinity=False):
    cmd = [sys.executable, str(ROOT / "tools" / driver), *map(str, args)]
    if affinity:
        allowed = sorted(os.sched_getaffinity(0))[:int(affinity)]
        cmd = ["taskset", "-c", ",".join(map(str, allowed)), *cmd]
    print("::group::" + label, flush=True)
    with (OUT / (label + ".txt")).open("w") as f:
        subprocess.run(cmd, check=True, stdout=f)
    print((OUT / (label + ".txt")).read_text(), flush=True)
    print("::endgroup::", flush=True)


def large_globs(shells):
    with tempfile.TemporaryDirectory() as tmp, (OUT / "100k-globs.txt").open("w") as out:
        home = Path(tmp)
        folder = home / "large"
        folder.mkdir()
        for i in range(100000):
            (folder / f"{('a','B','雪','🌱')[i%4]}-{i:06}.txt").touch()
        env = dict(HOME=tmp, PATH="/usr/bin:/bin", LC_ALL="en_US.UTF-8" if MAC else "C.UTF-8")
        for name, source, count in [
            ("plain", "set -- large/*.txt", 100000),
            ("ignore", 'GLOBIGNORE="large/B-*.txt"; set -- large/*.txt', 75000),
            ("nocase", "shopt -s nocaseglob; set -- large/*.TXT", 100000),
        ]:
            script = home / "script"
            script.write_text(source + '; echo "$#"\n')
            times = {b: [] for b in shells}
            for i in range(23):
                offset = i % len(shells)
                for b in shells[offset:] + shells[:offset]:
                    ms = sample(b, script, f"{count}\n".encode(), env, True)
                    if i >= 2:
                        times[b].append(ms)
            for b, values in times.items():
                print(name, b.name, statistics.median(values), sorted(values)[math.ceil(.95*len(values))-1], file=out)


def directory():
    base = build("default")
    if MAC:
        def standard():
            replace("src/pattern/order.rs", "if sort_utf8(paths, _path_bytes, indices)", "if false && sort_utf8(paths, _path_bytes, indices)")
        other = build("strcoll", standard)
    else:
        def standard():
            p = "src/pattern/directory.rs"
            replace(p, '#[cfg(not(target_os = "linux"))]', "")
            replace(p, '#[cfg(target_os = "linux")]', "#[cfg(any())]")
        other = build("readdir", standard)
    if not MAC:
        run("all-branches", "bench_completion.py", base, other, "--branches", "--runs", 41)
        run("one-branch-cpu", "bench_completion.py", base, other, "--branches", "--runs", 41, affinity=True)
        run("scan-typeahead", "bench_completion.py", base, other, "--scan-key", "--files", 100000, "--runs", 31)
    large_globs([base, other, REF])
    run("globs", "bench_scripts.py", base, "--previous", other, "--bash", REF, "--runs", 31,
        "--case", "glob-sparse", "--case", "glob-all", "--case", "glob-subdirs", "--case", "glob-recursive",
        "--case", "glob-utf8-large-repeat", "--case", "glob-ignore-large", "--case", "glob-nocase-large")
    run("directory-completion", "bench_completion.py", base, other, "--files", 100000, "--runs", 31)


def earlier_controls():
    def old_source():
        subprocess.run(["git", "restore", "--source=benchmark-data/parser-119e729", "--worktree", "--",
                        "src", "Cargo.toml", "Cargo.lock"], cwd=TREE, check=True)

    def reserved():
        old_source()
        replace("src/parser.rs", "let mut statements = Vec::new();", "let mut statements = Vec::with_capacity(1);")
        replace("src/parser.rs", "words: Vec::new(),", "words: Vec::with_capacity(2),")
        replace("src/word.rs", "#[derive(Default)]\npub struct WordBuilder", "pub struct WordBuilder")
        replace("src/word.rs", "impl WordBuilder {", """impl Default for WordBuilder {
    fn default() -> Self {
        Self { parts: Vec::with_capacity(2), text: String::new(), literal: false }
    }
}

impl WordBuilder {""")
    base = build("parser-original", old_source)
    trial = build("parser-reserved", reserved)
    nvm = TEMP / "nvm.sh"
    subprocess.run(["curl", "--retry", "3", "-fsSL", "https://raw.githubusercontent.com/nvm-sh/nvm/v0.40.5/nvm.sh",
                    "-o", nvm], check=True)
    # Tags can move. Pin the script that the benchmark is about to execute.
    if hashlib.sha256(nvm.read_bytes()).hexdigest() != NVM_SHA256:
        sys.exit("nvm.sh does not match the pinned v0.40.5 checksum")
    run("parser", "bench.py", base, "--compare-tonari", "Reserved", trial, "--bash", REF, "--nvm-script", nvm,
        "--case", "nvm", "--case", "startup", "--case", "loop", "--runs", 250)
    current = BIN / "current"
    with tempfile.TemporaryDirectory() as tmp, (OUT / "path-search.txt").open("w") as out:
        folders = [Path(tmp) / str(i) for i in range(17)]
        for folder in folders:
            folder.mkdir()
        (folders[-1] / "helper").symlink_to("/usr/bin/true")
        for n in (1, 17):
            env = dict(PATH=os.pathsep.join(map(str, folders[-n:])), LC_ALL="C", HOME=tmp)
            group = [(b, cache) for b in (current, REF) for cache in ("-h", "+h")]
            times = {c: [] for c in group}
            for turn in range(26):
                offset = turn % len(group)
                for b, cache in group[offset:] + group[:offset]:
                    command = f"set {cache}; " + "helper || exit 1; " * 40 + ":"
                    start = time.monotonic_ns()
                    subprocess.run([b, "--noprofile", "--norc", "-c", command], env=env, cwd=tmp,
                                   stdin=subprocess.DEVNULL, check=True, timeout=30)
                    if turn >= 2:
                        times[b, cache].append((time.monotonic_ns()-start)/1e6)
            for (b, cache), values in times.items():
                print(n, b.name, cache, len(values), statistics.median(values),
                      sorted(values)[math.ceil(.95*len(values))-1], file=out)


def workers():
    base = build("shared")
    serial = build("serial", lambda: replace("src/complete.rs", "let workers = if large {", "let workers = if false && large {"))
    run("branches", "bench_completion.py", base, serial, "--branches", "--runs", 51)
    if not MAC:
        run("branches-one", "bench_completion.py", base, serial, "--branches", "--runs", 51, affinity=True)


def worker_counts():
    base = build("shared")
    serial = build("serial", lambda: replace("src/complete.rs", "let workers = if large {", "let workers = if false && large {"))
    def with_limit(n):
        return build("max-" + str(n), lambda: replace("src/complete.rs", ".min(4)\n            .min(branches.len())",
                                                     f".min({n})\n            .min(branches.len())"))
    shells = [base, serial, with_limit(2), with_limit(3)]
    run("all", "bench_completion.py", *shells, "--branches", "--runs", 51)
    if not MAC:
        for n in (1, 2, 3):
            run("cpus-" + str(n), "bench_completion.py", *shells, "--branches", "--runs", 51, affinity=n)


def initial_batch():
    base = build("default")
    def small_first():
        p = "src/pattern/directory.rs"
        replace(p, "    const RECLEN:", "    let mut request = 2048;\n    const RECLEN:")
        replace(p, "                bytes.len(),", "                request,")
        replace(p, "        let mut batch =", "        request = bytes.len();\n        let mut batch =")
    trial = build("small-first", small_first)
    run("files", "bench_completion.py", base, trial, "--files", 100000, "--runs", 41)
    run("typeahead", "bench_completion.py", base, trial, "--scan-key", "--files", 100000, "--runs", 41)
    run("branches", "bench_completion.py", base, trial, "--branches", "--runs", 41)
    run("globs", "bench_scripts.py", base, "--previous", trial, "--bash", REF, "--runs", 31,
        "--case", "glob-subdirs", "--case", "glob-all", "--case", "glob-recursive")
    large_globs([base, trial, REF])


def pipes():
    base = build("default")
    if MAC:
        def prime():
            start = "    let (read, write) = io::pipe()?;"
            replace("src/execute.rs", start, start + """
    {
        use std::io::{Read, Write};
        let fd = write.as_raw_fd();
        let mut on = 1;
        let mut off = 0;
        if unsafe { libc::ioctl(fd, libc::FIONBIO, &mut on) } == 0 {
            let mut bytes = [0u8; 16 * 1024];
            let n = (&write).write(&bytes);
            if unsafe { libc::ioctl(fd, libc::FIONBIO, &mut off) } == -1 {
                return Err(io::Error::last_os_error());
            }
            if let Ok(n) = n { (&read).read_exact(&mut bytes[..n])?; }
        }
    }""")
        shells = [base, build("primed", prime), REF]
    else:
        def capacity(n):
            return lambda: replace("src/execute.rs", "const TARGET: libc::c_int = 128 * 1024;",
                                   f"const TARGET: libc::c_int = {n} * 1024;")
        shells = [build("kernel-default", capacity(0)), base, build("256KiB", capacity(256)), REF]
        with (OUT / "pipe-capacity.txt").open("w") as f:
            for b in shells:
                n = subprocess.check_output([b, "-c", """/bin/true | /usr/bin/python3 -c 'import fcntl; print(fcntl.fcntl(0,fcntl.F_GETPIPE_SZ))'"""], text=True)
                print(b.name, n.strip(), file=f)
    for single in ([False] if MAC else [False, True]):
        suffix = "-one" if single else ""
        run("endpoints" + suffix, "bench_pipe_controls.py", *shells, "--runs", 31, affinity=single)
        run("pipe" + suffix, "bench_streams.py", *shells, "--case", "pipe", "--sizes", 64, 262144, 4194304,
            16777216, 268435456, "--runs", 21, affinity=single)
        for b in (s for s in shells[:-1] if s != base):
            run("tiny-" + b.name + suffix, "bench_scripts.py", base, "--previous", b, "--bash", REF,
                "--timing", "both", "--case", "pipeline", "--case", "merged-pipeline", "--runs", 21, affinity=single)
    run("capture-64MiB", "bench_file_capture.py", base, REF, "--case", 67108864, 1, "--runs", 9)


def heap():
    base = build("default")
    def alternate():
        if MAC:
            replace("Cargo.toml", """[target.'cfg(all(target_os = "linux", target_env = "musl"))'.dependencies]\n""", "")
            replace("src/main.rs", '#[cfg(all(target_os = "linux", target_env = "musl"))]\nmod allocator;', "mod allocator;")
        else:
            replace("src/main.rs", '#[cfg(all(target_os = "linux", target_env = "musl"))]\nmod allocator;', "")
    other = build("hybrid" if MAC else "system", alternate)
    run("history", "bench_history.py", base, other, "--entries", 1000000, "--escaped", "--runs", 21)
    run("files", "bench_completion.py", base, other, "--files", 100000, "--runs", 21)
    run("script", "bench_scripts.py", base, "--previous", other, "--bash", REF, "--runs", 15)
    if not MAC:
        run("resident", "bench_heap.py", base, other, REF, "--runs", 11)


def codegen():
    base = build("default")
    if MAC:
        other = build("default-outliner", lambda: replace("tools/build-release.sh",
                      " -C llvm-args=--enable-machine-outliner=always -C llvm-args=--outliner-benefit-threshold=384", ""))
    else:
        other = build("frame-pointers", lambda: replace("tools/build-release.sh", 'export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }$tuning"',
                      'export RUSTFLAGS="-Cforce-frame-pointers=yes ${RUSTFLAGS:+$RUSTFLAGS }$tuning"'))
    compare_codegen(base, other)


def outliner():
    base = build("default")
    options = "-Cllvm-args=--enable-machine-outliner=always -Cllvm-args=--outliner-benefit-threshold=384"
    compare_codegen(base, build("outliner", RUSTFLAGS=options))


def compare_codegen(base, other):
    run("dispatch", "bench.py", base, "--compare-tonari", "Variant", other, "--bash", REF, "--runs", 101)
    run("scripts", "bench_scripts.py", base, "--previous", other, "--bash", REF, "--runs", 21)
    run("editing", "bench_editing.py", base, other, REF, "--size", 65536, "--runs", 15)
    run("search", "bench_history.py", base, other, "--entries", 1000000, "--escaped", "--runs", 21)


def linking():
    base = build("default")
    if MAC:
        # Apple's linker controls folding through deduplication.
        def no_fold():
            replace("tools/build-release.sh", "-Wl,-dead_strip_dylibs", "-Wl,-dead_strip_dylibs,-no_deduplicate")
        alternatives = [build("no-fold", no_fold)]
    else:
        def no_fold():
            replace("tools/build-release.sh", "-C link-arg=--icf=all", "-C link-arg=--icf=none")
        def no_pack():
            replace("tools/build-release.sh", 'if supports_relr "$crt/libc.a"; then', "if false; then")
        alternatives = [build("no-fold", no_fold), build("no-relr", no_pack)]
    for other in alternatives:
        run("startup-" + other.name, "bench.py", base, "--compare-tonari", "Variant", other, "--bash", REF, "--runs", 101)
        run("startedscripts-" + other.name, "bench_scripts.py", base, "--previous", other, "--bash", REF,
            "--case", "arithmetic", "--case", "functions", "--case", "substitutions", "--timing", "started", "--runs", 21)


def pgo():
    toolchain = next(s.split("=")[1] for s in (ROOT / "tools/build-release.sh").read_text().splitlines()
                     if s.strip().startswith("toolchain="))
    subprocess.run(["rustup", "component", "add", "--toolchain", toolchain, "llvm-tools-preview"], check=True)
    sysroot = Path(subprocess.check_output(["rustc", "+" + toolchain, "--print", "sysroot"], text=True).strip())
    merge, = sysroot.glob("lib/rustlib/*/bin/llvm-profdata")
    base = build("default")
    profiles = TEMP / "training-data"
    profiles.mkdir()
    instrument = "-Cprofile-generate=" + str(profiles)
    if not MAC:
        # The bundled profiling runtime calls compiler builtins such as __popcountdi2.
        # The standalone musl linker does not add the native compiler's builtins implicitly.
        runtime = subprocess.check_output(["cc", "-print-libgcc-file-name"], text=True).strip()
        instrument += " -Clink-arg=" + runtime
    trained = build("instrumented", RUSTFLAGS=instrument)
    # Training covers the interactive and scripting paths used in the original experiment.
    run("training-history", "bench_history.py", trained, "--entries", 100000, "--bursts", "--runs", 1)
    run("training-scripts", "bench_scripts.py", trained, "--bash", REF, "--timing", "started", "--runs", 1,
        "--case", "arithmetic", "--case", "functions", "--case", "strings", "--case", "glob-utf8-large",
        "--case", "pipeline", "--case", "substitutions")
    merged = TEMP / "training.profdata"
    subprocess.run([merge, "merge", "-o", merged, profiles], check=True)
    other = build("pgo", RUSTFLAGS="-Cprofile-use=" + str(merged))
    run("dispatch", "bench.py", base, "--compare-tonari", "PGO", other, "--bash", REF, "--runs", 101)
    run("scripts", "bench_scripts.py", base, "--previous", other, "--bash", REF, "--timing", "started", "--runs", 15)
    run("editing", "bench_editing.py", base, other, "--size", 65536, "--runs", 15)
    run("history", "bench_history.py", base, other, "--entries", 1000000, "--escaped", "--runs", 21)
    run("files", "bench_completion.py", base, other, "--files", 100000, "--runs", 21)


{"directory": directory, "pipes": pipes, "heap": heap, "codegen": codegen, "linking": linking, "pgo": pgo, "initial-batch": initial_batch, "workers": workers, "outliner": outliner, "earlier-controls": earlier_controls, "worker-counts": worker_counts}[os.environ["EXPERIMENT"]]()

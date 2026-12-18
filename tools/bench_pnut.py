"""Check Pnut's sh backend and time verified noninteractive workloads."""

import argparse
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time


REVISION = "1193e7ece69d530383a8bac093b179887488858f"
REPOSITORY = "https://github.com/udem-dlteam/pnut.git"
SIZES = (10000, 80000, 320000)
# The upstream driver counts its disabled case as passed. Keep it separate.
DISABLED = "tests/_bug/self-reference-macro-with-macro-args.c"
BYTE_CASES = {
    "tests/_all/input-output/read-unicode.c": (
        "printf? 💣\naccents: ".encode() + b"\xc3" * 4 + b"\nsome emoji: \xf0\n", b"",
    ),
    "tests/_sh/input-output/read-all-chars.c": (
        bytes(range(1, 11)) + bytes(range(1, 10)), b"tonari: read: expected UTF-8 input\n",
    ),
}


def prepare(repository, smoke):
    # run-tests.sh deletes generated files under tests. Always use a fresh tree.
    def run(*cmd, **kwargs):
        subprocess.run(cmd, check=True, timeout=180, **kwargs)

    run("git", "init", "-q")
    run("git", "fetch", "-q", "--depth=1", repository, REVISION)
    run("git", "checkout", "-q", "--detach", REVISION)
    # The package runner exports a Rust target triple. Pnut's Makefile
    # uses TARGET for its own host identifiers, even for the sh backend.
    build_env = os.environ.copy()
    build_env.pop("TARGET", None)
    run("make", "pnut-sh.sh", env=build_env)
    with open("build/fib.sh", "wb") as output:
        run("build/pnut-sh", "examples/fib.c", stdout=output)
    if not smoke:
        run("cc", "-Dtarget_sh", "pnut.c", "-o", "build/memcc")
    with open("build/cat.sh", "wb") as output:
        run("build/pnut-sh" if smoke else "build/memcc", "benchmarks/long-lines/cat.c", stdout=output)
    if not smoke:
        for size in SIZES:
            source = f"build/m{size}.c"
            with open(source, "wb") as output:
                run("cc", "-E", "-P", f"-DARR_SIZE={size}",
                    "benchmarks/memory-size-slowdown/memory-size-slowdown.c", stdout=output)
            with open(f"build/m{size}.sh", "wb") as output:
                run("build/memcc", source, stdout=output)


def upstream(shell):
    # Use a short relative path because the upstream driver splits its executor.
    Path("tonari").symlink_to(shell)
    files = [p for folder in ("_all", "_sh", "_bug")
             for p in Path("tests", folder).rglob("*.c")]
    if len(files) != 108 or not all(p.with_suffix(".golden").is_file() for p in files):
        raise RuntimeError("incomplete Pnut test inventory")
    result = subprocess.run(
        ["/bin/sh", "run-tests.sh", "sh", "--shell", "./tonari", "--no-create-golden-file"],
        env=dict(PATH=os.environ["PATH"], HOME=str(Path.cwd()), LC_ALL="C"),
        stdout=subprocess.PIPE, timeout=900,
    )
    check_upstream(result, files)


def check_upstream(result, files):
    # The diff can contain arbitrary binary bytes. Check every named outcome,
    # including the exact output of each known difference.
    lines = set(result.stdout.split(b"\n"))
    passed = rejected = 0
    for path in sorted(files):
        name = str(path)
        prefix = (name + ": ").encode()
        if name == DISABLED:
            status = "⚠️  Test disabled (Expected to fail)"
        elif name in BYTE_CASES:
            status = "❌ Test failed (output mismatch)"
            actual = tuple(path.with_suffix(ext).read_bytes() for ext in (".output", ".err"))
            if actual != BYTE_CASES[name]:
                raise RuntimeError(f"changed Pnut byte result for {name}: {actual!r}")
        elif b"// expect_comp_failure" in path.read_bytes():
            status = "✅ Test passed (compilation failed as expected)"
            rejected += 1
        else:
            status = "✅ Test passed"
            passed += 1
        if prefix + status.encode() not in lines:
            detail = next((s for s in lines if s.startswith(prefix)), b"missing")
            raise RuntimeError(f"{name}: unexpected Pnut result {detail!r}")
        if status == "✅ Test passed" and path.with_suffix(".err").read_bytes():
            raise RuntimeError(f"{name}: unexpected stderr")
    if (result.returncode, passed, rejected) != (2, 78, 27):
        raise RuntimeError((result.returncode, passed, rejected))
    print(f"Pnut sh: {passed} executions, {rejected} expected compiler rejections,"
          f" disabled {DISABLED}, known byte differences {', '.join(BYTE_CASES)}", flush=True)


def workloads():
    a, b = 0, 1
    fib = []
    for i in range(20):
        fib.append(f"fib({i}) = {a}\n")
        a, b = b, a + b
    line = Path("benchmarks/long-lines/long-line-1000.txt")
    compiler = Path("build/pnut-sh.sh")
    return {
        "cc": ([compiler, "examples/fib.c"], Path("build/fib.sh").read_bytes()),
        "fib": (["build/fib.sh"], "".join(fib).encode()),
        "cat": (["build/cat.sh", line], line.read_bytes()),
        "boot": ([compiler, "-Dtarget_sh", "-DNICE_UX", "pnut.c"], compiler.read_bytes()),
        **{str(n): ([f"build/m{n}.sh"], b"") for n in SIZES},
    }


def verify_memory(shell, size, env):
    # The generated program writes silently. In a separate untimed execution
    # inspect its allocation, first and last stores before the shell exits.
    probe = (
        f"""trap 'echo "$_1" "$_2" "$_{size+1}" "$__ALLOC"' 0; """
        f". ./build/m{size}.sh"
    )
    run_checked(shell, ["-c", probe], f"{size} 0 0 {size+2}\n".encode(), env)


def run_checked(shell, args, expected, env):
    start = time.perf_counter()
    result = subprocess.run(
        [shell, *args], env=env, stdin=subprocess.DEVNULL, capture_output=True, timeout=300
    )
    elapsed = (time.perf_counter() - start) * 1000
    if result.returncode or result.stderr or result.stdout != expected:
        raise RuntimeError(
            (shell, args, result.returncode, result.stderr[:256],
             len(result.stdout), len(expected))
        )
    return elapsed


def measure(count, names, shells, warm=True):
    cases = workloads()
    with tempfile.TemporaryDirectory() as home:
        env = dict(HOME=home, PATH="/usr/bin:/bin", LC_ALL="C")
        for key in names:
            args, expected = cases[key]
            results = {s: [] for s in shells}
            if key.isdigit():
                for shell in shells:
                    verify_memory(shell, int(key), env)
            warmups = int(warm and key != "boot" and not key.isdigit())
            for i in range(count + warmups):
                offset = i % len(shells)
                for shell in shells[offset:] + shells[:offset]:
                    elapsed = run_checked(shell, args, expected, env)
                    if i >= warmups:
                        results[shell].append(elapsed)
            for shell, times in results.items():
                stats = (statistics.median(times), min(times), max(times))
                print(key, shell, *(round(v, 2) for v in stats), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("smoke", "full", "bench"))
    parser.add_argument("tonari", type=Path)
    parser.add_argument("references", nargs="*", type=Path)
    parser.add_argument("--previous", type=Path, help="also compare bootstrap time")
    parser.add_argument("--repository", default=REPOSITORY, help="optional local git mirror")
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--boots", type=int, default=2)
    args = parser.parse_args()
    if min(args.runs, args.boots) < 1:
        parser.error("counts must be positive")
    if args.mode == "smoke" and args.previous:
        parser.error("smoke does not bootstrap")
    targets = [args.tonari] + ([args.previous] if args.previous else [])
    shells = [s.absolute() for s in targets + args.references]
    if len(set(shells)) != len(shells) or not all(os.access(s, os.X_OK) and s.is_file() for s in shells):
        parser.error("pass distinct executable paths")
    repository = args.repository
    if Path(repository).is_dir():
        repository = str(Path(repository).resolve())
    print(f"Pnut {REVISION} / {args.mode} / median min max (ms)", flush=True)
    for shell in shells:
        print(shell, shell.stat().st_size, "bytes", flush=True)
    with tempfile.TemporaryDirectory() as work:
        original = Path.cwd()
        try:
            os.chdir(work)
            prepare(repository, args.mode == "smoke")
            cases = ["cc", "fib", "cat"]
            if args.mode == "smoke":
                measure(1, cases, shells, warm=False)
                return
            measure(args.runs, cases + list(map(str, SIZES)), shells)
            measure(args.boots, ["boot"], shells[:len(targets)])
            if args.mode == "full":
                upstream(shells[0])
        finally:
            os.chdir(original)


if __name__ == "__main__":
    main()

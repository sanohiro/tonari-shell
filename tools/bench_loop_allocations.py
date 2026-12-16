"""Compare loop allocation counts on Darwin or running-shell latency on native hosts."""
import argparse
from pathlib import Path
import shlex
import statistics
import subprocess
import sys
import tempfile

from bench_scripts import sample


def workloads(directory):
    names = [f"file{i:05}" for i in range(256)]
    for n in (64, 128, 256):
        yield f"for-{n}", (
            "set -- " + " ".join(names[:n]) +
            '; for ((j=0;j<150;j++)); do for p; do break; done; done; echo "$p:$#"'
        ), f"file00000:{n}\n"
    for name, word in (("for-all", '"$@"'), ("for-mixed", '"x$@"')):
        yield name, ("set -- " + " ".join(names) + "; for ((j=0;j<40;j++)); do for p in "
                     + word + '; do :; done; done; echo "$p:$#"'), "file00255:256\n"
    yield "for-same", ('set -- a b c; for ((i=0;i<3000;i++)); do for p; do '
                       '[[ $p == c ]] && set -- a b c; done; done; echo "$p:$#"'), "c:3\n"
    for name, fmt, arg, result in (
        ("quote", "[%q]", "a b", r"[a\ b]"),
        ("padded-b", "[%12.6b]", r"abc\nEFG", "[      abc\nEF]"),
        ("quote-ansi", "[%q]", "a\nb", r"[$'a\nb']"),
        ("quote-single", "[%#q]", "can't go", r"['can'\''t go']"),
        ("plain", "[%s]", "plain", "[plain]"),
    ):
        command = "printf " + shlex.quote(fmt) + " "
        yield name, ("{ for ((i=0;i<2000;i++)); do " + command + " ".join([shlex.quote(arg)] * 12)
                     + "; done; } >/dev/null; " + command + shlex.quote(arg)), result
    for name, value, quoted in (
        ("quote-path", "pkg/module-10/" * 128, "pkg/module-10/" * 128),
        ("quote-spaces", "pkg/a b/" * 224, "pkg/a\\ b/" * 224),
        ("quote-dense", "!*" * 896, "\\!\\*" * 896),
    ):
        yield name, ("src=" + shlex.quote(value) +
                     '; for ((i=0;i<2000;i++)); do printf -v dst %q "$src"; done; '
                     'printf %s "$dst"'), quoted
    for name, value, result in (("target", "42", "00000042"), ("target-live", '"$i"', "00011999")):
        yield name, ('for ((i=0;i<12000;i++)); do printf -v out %08d ' + value
                     + '; done; echo "$out"'), result + "\n"
    yield "copy", 'src=ordinary; dst=X; for ((i=0;i<12000;i++)); do dst=$src; done; echo "$dst"', "ordinary\n"
    yield "copy-large", ('printf -v src "%2048s" x; dst=X; for ((i=0;i<4000;i++)); do dst=$src; '
                         'done; echo "${#dst}"'), "2048\n"
    yield "copy-self", ('printf -v src "%32768s" x; for ((i=0;i<6000;i++)); do src=$src; '
                        'done; echo "${#src}"'), "32768\n"
    yield "copy-changing", ('set -- short "two words" z; dst=X; for ((i=0;i<3000;i++)); do '
                            'for src; do dst=$src; done; done; echo "$dst"'), "z\n"
    yield "copy-positional", ('set -- "two words"; dst=X; for ((i=0;i<12000;i++)); do '
                              'dst=$1; done; echo "$dst"'), "two words\n"
    (directory / "rows").write_text("".join(f"Alpha{n:05}\n" for n in range(256)))
    for flag, result in (("u", "ALPHA"), ("l", "alpha"), ("", "Alpha")):
        yield "map-" + (flag or "plain"), (
            f"declare -a{flag} data; for ((i=0;i<120;i++)); do mapfile -t data < rows; done; "
            'echo "${data[255]}"'
        ), result + "00255\n"


def allocation_probe(directory):
    if sys.platform != "darwin":
        raise SystemExit("--count requires Darwin dyld interposition")
    lib = directory / "count.dylib"
    source = Path(__file__).with_name("ci") / "count-heap.c"
    subprocess.run(["cc", "-O2", "-dynamiclib", source, "-o", lib], check=True)
    return str(lib)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", nargs="+", type=Path)
    parser.add_argument("--bash", type=Path, required=True, help="GNU Bash 5.3+ for the expected output")
    parser.add_argument("--count", action="store_true", help="report malloc+calloc, realloc and nonnull free")
    parser.add_argument("--samples", type=int, default=11, help="timed samples per binary after warmup")
    parser.add_argument("--only", nargs="+", help="workload names")
    args = parser.parse_args()
    if args.samples < 1:
        parser.error("--samples must be positive")
    bins = [path.resolve() for path in args.binary]
    with tempfile.TemporaryDirectory() as tmp:
        cwd = Path(tmp)
        env = {"HOME": tmp, "PATH": "/usr/bin:/bin", "LC_ALL": "C"}
        probe = allocation_probe(cwd) if args.count else None
        for name, script, result in workloads(cwd):
            if args.only and name not in args.only:
                continue
            path = cwd / name
            path.write_text(script + "\n")
            expected = result.encode()
            ref = subprocess.run([args.bash.resolve(), path], cwd=cwd, env=env,
                                 capture_output=True, check=True, timeout=15)
            if (ref.stdout, ref.stderr) != (expected, b""):
                raise RuntimeError(f"{name} reference output: {ref.stdout!r}, {ref.stderr!r}")
            if probe:
                row = []
                for binary in bins:
                    proc = subprocess.run([binary, path], cwd=cwd, env=dict(env, DYLD_INSERT_LIBRARIES=probe),
                                          capture_output=True, check=True, timeout=15)
                    label, *counts = proc.stderr.split()
                    if label != b"heap" or len(counts) != 3 or proc.stdout != expected:
                        raise RuntimeError(f"{binary} {name}: {proc.stdout!r}, {proc.stderr!r}")
                    row.append("/".join(str(int(count)) for count in counts))
            else:
                times = {binary: [] for binary in bins}
                for i in range(args.samples + 1):
                    offset = i % len(bins)
                    for binary in bins[offset:] + bins[:offset]:
                        ms = sample(binary, path, expected, env, True)
                        if i:
                            times[binary].append(ms)
                row = [f"{statistics.median(t):.3f} [{min(t):.3f}, {max(t):.3f}]" for t in times.values()]
            print(name, *row, sep="\t", flush=True)


if __name__ == "__main__":
    main()

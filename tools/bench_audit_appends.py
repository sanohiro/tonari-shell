# Usage: python3 tools/bench_audit_appends.py NEW_TONARI BASE_TONARI BASH
# Alternates the three shells; prints median ms of 7 runs after 2 warmups.
import statistics, subprocess, sys, time
new, base, bash = sys.argv[1:4]
cases = {
 "declare-append": 'x=; for i in {1..20000}; do declare x+=abcdefgh; done; echo ${#x}',
 "export-append": 'x=; for i in {1..20000}; do export x+=abcdefgh; done; echo ${#x}',
 "assoc-append": 'declare -A A=([k]=); for i in {1..20000}; do A+=([k]+=abcdefgh); done; echo ${#A[k]}',
 "indexed-append": 'a=(x); for i in {1..20000}; do a+=([0]+=abcdefgh); done; echo ${#a[0]}',
 "alias-quoted-ops": 'shopt -s expand_aliases; alias q="echo \\"#<<\\" >/dev/null"; eval "f(){ $(printf "q;%.0s" {1..3000}) }"; echo ok',
 "folded-long-needle": 'shopt -s nocasematch; n=$(printf "é%.0s" {1..39})x; printf -v t "É%.0s" {1..5000}; t+=x$t; for i in {1..5}; do a=${t/*"$n"/_}; b=${t/%"$n"*/_}; done; echo ${#a} ${#b}',
 "jobs-many-sleepers": 'for i in {1..300}; do sleep 5 & done; for i in {1..200}; do /usr/bin/true & /usr/bin/true & /usr/bin/true; done; kill $(jobs -p) 2>/dev/null; wait; echo ok',
}
env = {"LC_ALL": "en_US.UTF-8", "PATH": "/usr/bin:/bin", "HOME": "/tmp"}
for name, src in cases.items():
    times = {s: [] for s in (base, new, bash)}
    out = None
    for i in range(2 + 7):
        order = [base, new, bash] if i % 2 else [bash, new, base]
        for s in order:
            t0 = time.perf_counter()
            p = subprocess.run([s, "--norc", "--noprofile", "-c", src] if "tonari" in s else [s, "-c", src], env=env, capture_output=True)
            ms = (time.perf_counter() - t0) * 1e3
            assert p.returncode == 0 and not p.stderr, (s, name, p)
            out = out or p.stdout
            assert p.stdout == out, (s, name, p.stdout, out)
            if i >= 2: times[s].append(ms)
    print(f"| {name} | " + " | ".join(f"{statistics.median(v):.1f}" for v in times.values()) + " |", flush=True)

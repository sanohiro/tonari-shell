"""Measure multiline history folding and assignment prefixes in a ready shell."""
import argparse
import math
import os
import select
import subprocess
import sys
import tempfile
import time
from pathlib import Path
from statistics import median

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from bench_io import sample_process


def workloads():
    for n in (2048, 4096, 8192):
        body = '{\n' + '\n' * n + 'v=ok\n}\n'
        yield 'history disabled', n, body + 'echo "$v"\n', b'ok\n', b'ok\n'
        # A leading space keeps both observations out of the listing. Bash
        # combines blank lines into one space; Tonari preserves their count.
        source = 'HISTCONTROL=ignorespace\nset -o history\n' + body + ' history 1\n echo "$v"\n'
        tonari = b'    1  {' + b' ' * (n + 1) + b'v=ok; }\nok\n'
        yield 'history folded', n, source, tonari, b'    1  { v=ok; }\nok\n'

    for n in (64, 128, 256):
        for case, rhs in (('computed prefixes', '$((1+1))'), ('literal prefixes', '2')):
            assignments = ' '.join(f'x{i}={rhs}' for i in range(n))
            source = (f'f() {{ ((total+=x{n-1})); }}; total=0\n'
                      f'for ((i=0;i<10;i++)); do {assignments} f; done\n'
                      f'printf "%s|%s\\n" "$total" "${{x{n-1}-absent}}"\n')
            yield case, n, source, b'20|absent\n', b'20|absent\n'

        for case, rhs, total, after in (
                ('unset arithmetic operand', '$((counter+1))', 10, 'absent'),
                ('parent arithmetic increment', '$((counter++))', 55 * n - 10, str(10 * n))):
            assignments = ' '.join(f'x{i}={rhs}' for i in range(n))
            source = (f'unset counter; total=0; f() {{ ((total+=x{n-1})); }}\n'
                      f'for ((i=0;i<10;i++)); do {assignments} f; done\n'
                      f'echo "$total|${{counter-absent}}|${{x{n-1}-absent}}"\n')
            expected = f'{total}|{after}|absent\n'.encode()
            yield case, n, source, expected, expected

    n = 2000
    for name, command, seen in (
        ('function control', 'f', 'outer'),
        ('literal prefix', 'a=4 f', '4'),
        ('scalar prefix read', 'a=$i v=$a f', str(n - 1)),
    ):
        source = ('a=outer; v=1; total=0; f() { ((total+=v)); seen=$a; }\n'
                  f'for ((i=0;i<{n};i++)); do {command}; done\n'
                  'printf "%s|%s|%s|%s\\n" "$total" "$seen" "$a" "$v"\n')
        total = n * (n - 1) // 2 if name == 'scalar prefix read' else n
        expected = f'{total}|{seen}|outer|1\n'.encode()
        yield name, n, source, expected, expected

    source = ('a=(old tail); declare -n r=a; total=0\n'
              'f() { ((total+=v)); seen="$a:${a[2]-none}:$w"; }\n'
              f'for ((i=0;i<{n};i++)); do a=4 v=$((r[2]=7)) w=${{a[2]-none}} f; done\n'
              'printf "%s|%s|%s|%s\\n" "$total" "$seen" "${a[*]}" "${a[2]-none}"\n')
    expected = f'{n * 7}|4:7:7|old tail|none\n'.encode()
    yield 'typed array prefix', n, source, expected, expected


def sample(shell, script, env):
    with sample_process([shell, '--noprofile', '--norc', script], cwd=script.parent, env=env,
                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
        if not select.select([child.stdout], [], [], 5)[0] or child.stdout.read(1) != b'.':
            raise RuntimeError(f'{shell} failed to reach the ready marker')
        start = time.perf_counter_ns()
        output, errors = child.communicate(b'\n', timeout=15)
        ms = (time.perf_counter_ns() - start) / 1e6
    if child.returncode or errors:
        raise RuntimeError((shell, child.returncode, errors))
    return ms, output


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('shells', metavar='BINARY', nargs=3, type=lambda p: Path(p).resolve(),
                        help='baseline Tonari, candidate Tonari and GNU Bash')
    parser.add_argument('--runs', type=int, default=11)
    args = parser.parse_args()
    if args.runs < 1:
        parser.error('runs must be positive')
    names = ('baseline', 'candidate', 'bash')
    print('case\tN\tshell\tresult\tmedian_ms\tp95_ms\tsamples_ms', flush=True)
    with tempfile.TemporaryDirectory() as directory:
        script = Path(directory) / 'input.sh'
        env = {'HOME': directory, 'HISTFILE': os.devnull, 'PATH': '/usr/bin:/bin', 'LC_ALL': 'C'}
        for case, n, source, tonari, bash in workloads():
            script.write_text('printf .; IFS= read -r gate || exit 1\n' + source)
            times = {name: [] for name in names}
            mismatches = {}
            for trial in range(args.runs + 1):
                for j in range(3):
                    i = (trial + j) % 3
                    name = names[i]
                    ms, result = sample(args.shells[i], script, env)
                    expected = bash if name == 'bash' else tonari
                    if result != expected:
                        old_array_write = f'{n * 7}|4:none:none|old tail 7|7\n'.encode()
                        if case != 'typed array prefix' or name == 'candidate' or result != old_array_write:
                            raise ValueError((case, name, result, expected))
                        # Some older releases write into the caller's array.
                        # Report the actual state and withhold the timing ratio.
                        mismatches[name] = repr(result)
                    elif trial:
                        times[name].append(ms)
            for name, values in times.items():
                if name in mismatches:
                    print(case, n, name, mismatches[name], '', '', '', sep='\t', flush=True)
                else:
                    p95 = sorted(values)[math.ceil(.95 * len(values)) - 1]
                    print(case, n, name, 'ok', f'{median(values):.3f}', f'{p95:.3f}',
                          ','.join(f'{v:.3f}' for v in values), sep='\t', flush=True)


if __name__ == '__main__':
    main()

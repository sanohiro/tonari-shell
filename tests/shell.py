"""End-to-end tests for Tonari's -c and terminal entry points."""

import array
import contextlib
import errno
import fcntl
import functools
import os
import pty
import resource
import random
import re
import select
import shlex
import shutil
import signal
import stat
import struct
import subprocess
import sys
import tempfile
import termios
import threading
import time
import unittest
from pathlib import Path


TONARI = Path(sys.argv.pop(1)).resolve()

# With -c and a socket on standard input, Bash and Tonari act as a remote shell:
# they read the interactive rc file and skip BASH_ENV. Children inherit this
# descriptor, so a driver started by an agent or over rsh must not pass it on.
if stat.S_ISSOCK(os.fstat(0).st_mode):
    os.dup2(os.open(os.devnull, os.O_RDONLY), 0)


def reference_bash():
    if custom := os.environ.get("REFERENCE_BASH"):
        return Path(custom)
    if sys.platform == "darwin":
        for path in ("/opt/homebrew/bin/bash", "/usr/local/bin/bash"):
            if os.access(path, os.X_OK):
                return Path(path)
    return Path("/bin/bash")


BASH = reference_bash()
PROMPT = b"tonari$ "


@functools.cache
def bash_version():
    result = subprocess.check_output(
        [BASH, "--noprofile", "--norc", "-c", 'echo "${BASH_VERSINFO[0]}.${BASH_VERSINFO[1]}"'],
        env={"PATH": "/usr/bin:/bin", "LC_ALL": "C"},
    )
    return tuple(map(int, result.split(b".")))


if bash_version() < (5, 0):
    sys.exit(f"{BASH} is too old. Set REFERENCE_BASH to GNU Bash 5 or newer.")


class ShellTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.cwd = Path(directory.name)
        self.env = {"HOME": directory.name, "PATH": "/usr/bin:/bin", "LC_ALL": "C",
                    # Legacy terminal transcripts assert literal draft bytes across redraws.
                    "TONARI_SYNTAX_HIGHLIGHT": "0"}

    def command(self, shell, source, *args):
        return subprocess.run(
            [shell, "-c", source, *args], cwd=self.cwd, env=self.env,
            capture_output=True, timeout=5,
        )

    def test_audit_compatibility_fixes(self):
        # Each case once failed in Tonari and matched in GNU Bash 5.2/5.3.
        cases = [
            # A coprocess fd named by an external command's redirection.
            ("""coproc { cat; }; /bin/echo x >&"${COPROC[1]}"; read -r l <&"${COPROC[0]}"
echo "got $l"; kill "$COPROC_PID" """, b"got x\n"),
            ("""declare -n a=b; declare -n b=a; unset a 2>/dev/null; echo $?
declare -p b; declare -p a 2>/dev/null || echo gone""", b'0\ndeclare -n b="a"\ngone\n'),
            ("cd //usr && pwd && cd ///usr && pwd && cd // && pwd", b"//usr\n/usr\n//\n"),
            ("""shopt -s extglob; compgen -W 'ab ac b' -X '!(a*)'; compgen -W 'ab ac b' -X '!a*'""",
             b"ab\nac\nab\nac\n"),
            ("""set -o history; history -s a; history -s b; history -s c; history -d 0-1; \
history | while read -r _ line; do echo "$line"; done; history -d 2-1; echo $?""",
             b"b\nc\n1\n"),
            ("""exec 2>&1; trap 'echo usr' USR1; TIMEFORMAT=t; time kill -USR1 $$""", b"usr\nt\n"),
            ("""P='\\W'; PWD=/usr/; echo "[${P@P}]"; PWD=//; echo "[${P@P}]"; PWD=/usr/lib; echo "[${P@P}]" """,
             b"[]\n[//]\n[lib]\n"),
            ("""set -o history; history -s a; history -s +1x; history -s c
fc -l 1 +2 2>/dev/null; echo $?""", b"1\n"),
            # The digits after `>&` are its target, not the next redirection's fd.
            ("""command -v ls 2>&1>/dev/null && echo found; echo a 2>&1<<<x; echo b >&2>/dev/null; echo c""",
             b"found\na\nc\n"),
            (""">/dev/null if 2>/dev/null; echo "st=$?" """, b"st=127\n"),
            # An unset element of a declared variable takes the operator.
            ("""n=(a) e=(); declare -A m; s=abc
echo "[${!n[3]}][${!n[3]-d}][${!m[k]:-z}][${!s[2]+x}][${!e[@]-d}][${!e[0]-d}]" """,
             b"[][d][z][][d][d]\n"),
            ("""v=ab; echo ${v^^@(a)} ${v^^!(x)}""", b"Ab AB\n"),
            # Only position 0 maps to the first entry. A numeric endpoint
            # outside the list is rejected and keeps every entry.
            ("""set -o history; HISTSIZE=3; for i in 1 2 3 4 5; do history -s a$i; done; \
history -d 1-4 2>/dev/null; echo $?; history -d 0-3; echo $?; \
history | while read -r n l; do echo "$n $l"; done""", b"1\n0\n3 a4\n4 a5\n"),
            # Diagnostics name the `!reference`; an unset element cannot be assigned.
            ("""declare -a a; x=y
for e in '${!a[1]?boom}' '${!a[1]=v}' '${!x?boom}'; do m=$(eval ": $e" 2>&1); echo "${m#*: !}"; done""",
             b"a[1]: boom\na[1]: invalid indirect expansion\nx: boom\n"),
            # Lines deferred without reparsing must still assemble the same command.
            ("""printf '<%s>' \\
  "a b" '$c' "$HOME" \\
  "${HOME}x" && echo
a=(
 "x y" 'z' "$HOME"
); echo "${#a[@]}" """,
             ("<a b><$c><%s><%sx>\n3\n" % (self.env["HOME"], self.env["HOME"])).encode()),
        ]
        for shell in self.shells_for((5, 2)):
            for source, stdout in cases:
                with self.subTest(shell=shell, source=source):
                    self.assertEqual(self.command(shell, source).stdout, stdout)

    def test_compound_declaration_rejects_array_member(self):
        for shell in self.shells_for((5, 3)):
            for source, stdout, message in (
                ("a=(p q r); declare a[1]=(x y); echo no\necho $?; declare -p a",
                 b'1\ndeclare -a a=([0]="p" [1]="q" [2]="r")\n', b"cannot assign list to array member"),
                ("f() { local a=(1 2); local a[1]=(x y); echo no; }; f\necho $?",
                 b"1\n", b"cannot assign list to array member"),
                ("declare -A h=([k]=1); declare h[k]=(x y); echo no\necho $?; echo ${h[k]}",
                 b"1\n1\n", b"cannot assign list to array member"),
            ):
                with self.subTest(shell=shell, source=source):
                    path = self.cwd / "declare.sh"
                    path.write_text(source)
                    r = subprocess.run([shell, path], env=self.env, capture_output=True, timeout=5)
                    self.assertEqual((r.returncode, r.stdout), (0, stdout), r.stderr)
                    self.assertIn(message, r.stderr)
        # Bash keeps the elements too, but turns the reference into an array.
        r = subprocess.run([TONARI], input=b"a=(p q r); declare -n r='a[2]'; declare r=(m n)\n"
                           b"echo ${a[*]}\n", env=self.env, capture_output=True, timeout=5)
        self.assertEqual(r.stdout, b"p q r\n")

    def test_history_written_to_pipes(self):
        # Darwin rejects flock on a pipe.
        for shell in self.shells_for((5, 2)):
            with self.subTest(shell=shell):
                r = self.command(shell, """HISTFILE=$PWD/none; history -s one; history -w /dev/stdout | cat; echo "${PIPESTATUS[0]}"
mkfifo p; cat p & history -w p; echo "$?" >status; wait; cat status""")
                self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"one\n0\none\n0\n", b""))
                (self.cwd / "p").unlink()

    def test_undecodable_history_line_is_not_a_blank_line_of_a_command(self):
        (self.cwd / "h").write_bytes(b"#1700000000\necho first\n\xff\n\necho second\n#1700000001\necho third\n")
        proc = self.command(TONARI, "HISTTIMEFORMAT='%s '; history -c; history -r h; echo $?; history")
        self.assertEqual(proc.stdout, b"1\n    1  1700000000 echo first\n\necho second\n    2  1700000001 echo third\n")

    def test_undecodable_history_line_keeps_later_commands(self):
        path = self.cwd / "saved"
        for lines in (3, 20000):  # The second size takes the bounded reader.
            tail = b"".join(b"command %d\n" % i for i in range(lines))
            data = b"ok1\nb\xe9d\n" + tail
            path.write_bytes(data)
            r = self.command(TONARI, """HISTFILE=$PWD/none
history -r saved 2>err; echo "$?"; history 1
echo appended >>saved; history -n saved 2>/dev/null; history 1
history -w saved; echo "$?" """)
            self.assertEqual(re.sub(rb"(?m)^ *\d+  ", b"", r.stdout).split(b"\n"),
                             [b"1", b"command %d" % (lines - 1), b"appended", b"1", b""], r)
            self.assertIn(b"valid UTF-8", (self.cwd / "err").read_bytes())
            self.assertEqual(path.read_bytes(), data + b"appended\n")

    def test_absent_position_skips_operand(self):
        cases = [
            ('f() { echo "[${1/#/--prefix=}][${2/%/.txt}][${10/x/y}]"; }; f', b"[][][]\n"),
            ("f() { i=0; : \"${1#$(echo ran >&2)}${1/x/$((i++))}${1^$((i++))}${1:i++}\"; echo $i; }; f", b"0\n"),
            ('f() { echo "[${1/#/p}][${2/#/q}][${10/#/r}]"; }; f "" b 3 4 5 6 7 8 9 z', b"[p][qb][rz]\n"),
            ('set -u; f() { echo "${1:-d}${2-e}"; }; f', b"de\n"),
        ]
        for shell in self.shells_for((5, 3)):
            for source, stdout in cases:
                with self.subTest(shell=shell, source=source):
                    r = self.command(shell, source)
                    self.assertEqual((r.returncode, r.stdout, r.stderr), (0, stdout, b""))

    def test_function_keyword_with_subshell_body(self):
        source = "function h ( echo 3; x=1 ); h; echo $x\nfunction g ( (echo 4) ) ; g\nfunction e () ( echo 5 ); e; function k() { echo 6; }; k"
        self.compare(source, 0, b"3\n\n4\n5\n6\n", minimum=5)
        for shell in self.shells_for():
            r = subprocess.run([shell], input=b"function h (\n echo 3\n)\nh\n", env=self.env, capture_output=True, timeout=5)
            self.assertEqual((r.returncode, r.stdout), (0, b"3\n"), r)

    def test_here_document_closed_with_text_after_parenthesis(self):
        for shell in self.shells_for((5, 3)):
            for source, stdout in (
                ('x=$(cat <<EOF\nhi\nEOF); echo "[$x]"', b"[hi]\n"),
                ('x="$(cat <<EOF\nhi\nEOF)"; echo "[$x]"', b"[hi]\n"),
                ('echo a$(cat <<EOF\nhi\nEOF) b', b"ahi b\n"),
                ('x=$(cat <<EOF\nhi\nEOF )\necho "[$x]"', b"[hi]\n"),
                ('x=$(cat <<\'EOF\'\n$hi\nEOF); echo "[$x]"', b"[$hi]\n"),
            ):
                with self.subTest(shell=shell, source=source):
                    r = self.command(shell, source)
                    self.assertEqual((r.returncode, r.stdout), (0, stdout), r)
                    self.assertIn(b"EOF", r.stderr)
        # A later full delimiter keeps the line in the body.
        r = self.command(TONARI, 'x=$(cat <<EOF\nEOF) middle\nEOF\n); echo "[$x]"')
        self.assertEqual((r.returncode, r.stdout), (0, b"[EOF) middle]\n"), r)
        # On standard input the rest may be data for read. Never run it.
        for close in ("E); read v", "E ); read v", 'E)"\n"; read v'):
            r = subprocess.run([TONARI], input=f"x=$( : <<E\n{close}\necho data\n".encode(),
                               env=self.env, capture_output=True, timeout=5)
            self.assertEqual((r.returncode, r.stdout), (2, b""), r)

    def test_error_in_current_shell_substitution_ends_its_body(self):
        for body in (": $((1/0))", "readonly r=1; r=2", "u=; : ${!u}", "a=(1 2); a[-9]=1"):
            for form, stdout in (
                ('y=${ echo a; @; echo b; }; echo "$? <$y>"', b"1 <a>\n"),
                ('y=${| REPLY=q; @; echo b; }; echo "$? <$y>"', b"1 <q>\n"),
                ("f(){ y=${ @; }; echo in $?; }; f; echo out $?", b"in 1\nout 0\n"),
                ('if y=${ echo a; @; }; then echo t; else echo e; fi; echo "$y"', b"e\na\n"),
                ("(y=${ @; }; echo no); echo $?", b"1\n"),
                ("set -e; trap 'echo exit $?' EXIT; y=${ @; }; echo no", b"exit 1\n"),
            ):
                source = form.replace("@", body)
                (self.cwd / "body.sh").write_text(source + "\n")
                for shell in self.shells_for((5, 3)):
                    for args in (["body.sh"], ["-c", source]):
                        with self.subTest(shell=shell, source=source, args=args[0]):
                            r = subprocess.run([shell, *args], cwd=self.cwd, env=self.env, capture_output=True, timeout=5)
                            self.assertEqual((r.returncode, r.stdout), (1 if "set -e" in form else 0, stdout), r.stderr)

    def test_compgen_matches_quoted_words(self):
        source = r"""ff(){ :; }; alias lla=ls
for w in "'ma" '"ma' 'm\a' ma "'mas'"; do echo $(compgen -W "main master" -- "$w") $?; done
compgen -A function -- '"f'; compgen -A alias -- "'ll"; compgen -A setopt -- '"erre'
compgen -A signal -- "'SIGHU"; compgen -A user -- '"roo'; echo $?; compgen -A command -- "'tru"; echo $?
for w in '"ab' 'a\b' ab; do for x in '&*' '!&*' '&'; do echo "$w $x:" $(compgen -W "ab ac abc" -X "$x" -- "$w"); done; done """
        expected = (b"main master 0\n" * 4 + b"master 0\nff\nlla\nerrexit\nSIGHUP\n1\n1\n"
                    b'"ab &*: ab abc\n"ab !&*:\n"ab &: ab abc\na\\b &*: ab abc\na\\b !&*:\na\\b &: ab abc\n'
                    b"ab &*:\nab !&*: ab abc\nab &: abc\n")
        for shell in self.shells_for((5, 3)):
            with self.subTest(shell=shell):
                r = self.command(shell, source)
                self.assertEqual((r.returncode, r.stdout), (0, expected), r.stderr)

    def test_completion_word_list_with_open_quote(self):
        for shell in self.shells_for((5, 3)):
            for words, prefix, stdout in (
                ("alpha it's beta", "al", b"alpha\n"), ("alpha it's beta", "", b"alpha\nits beta\n"),
                ("a $'b c", "", b"a\n$b c\n"), ('a$"b c', "", b"a$b c\n"), ("$'a\\nb", "", b"$a\\nb\n"),
                ('a "b c', "", b"a\nb c\n"), ("a b\\", "", b"a\nb\n"),
                ('a "b c\\', "", b"a\nb c\n"), ("a 'b\\", "", b"a\nb\\\n"),
            ):
                with self.subTest(shell=shell, words=words):
                    r = self.command(shell, 'compgen -W "$1" -- "$2"', "sh", words, prefix)
                    self.assertEqual((r.returncode, r.stdout, r.stderr), (0, stdout, b""))

    def test_exact_heredoc_delimiter_precedes_compact_fallback(self):
        path = self.cwd / "body"
        for delim, prefix in (("E", ""), ("'E'", ""), ("-E", "\t")):
            source = f'x=$(cat <<{delim}\n{prefix}E)\ntouch unexpected\nE\n)\nprintf "<%s>" "$x"\n'
            path.write_text(source)
            for args in (["-c", source], [path]):
                with self.subTest(delim=delim, mode=args[0]):
                    p = subprocess.run([TONARI, *args], cwd=self.cwd, env=self.env, capture_output=True)
                    self.assertFalse((self.cwd / "unexpected").exists())
                    self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"<E)\ntouch unexpected>", b""))

    def test_compact_heredoc_preserves_next_input_unit(self):
        script = 'x=$(cat <<E\na\nE)\nshopt -s expand_aliases\nalias foo="echo ok"\nfoo\n'
        path = self.cwd / "script"
        path.write_text(script)
        for args in (["-c", script], [path]):
            p = subprocess.run([TONARI, *args], cwd=self.cwd, env=self.env, capture_output=True)
            self.assertEqual((p.returncode, p.stdout), (0, b"ok\n"), p.stderr)
        for nested, expected in (
            ("if :; then\n" + script.replace("shopt", "fi\nshopt"), b"ok\n"),
            (script.replace("<<E", "<<'E)'").replace("E)\n", "E)\n)\n")
             + "cat <<'E)'\nb\nE)\n", b"ok\nb\n"),
        ):
            path.write_text(nested)
            for args in (["-c", nested], [path]):
                p = subprocess.run([TONARI, *args], cwd=self.cwd, env=self.env, capture_output=True)
                self.assertEqual((p.returncode, p.stdout), (0, expected), p.stderr)
        path.write_text('x=$(cat <<E\nE)\ntouch unexpected\nE\n)\necho "$x"\n')
        p = subprocess.run([TONARI, "-v", path], cwd=self.cwd, env=self.env, capture_output=True)
        self.assertFalse((self.cwd / "unexpected").exists())
        self.assertEqual((p.returncode, p.stdout), (0, b"E)\ntouch unexpected\n"), p.stderr)
        for start, end in (("if :; then", "fi"), ("case a in\na)", ";;\nesac")):
            script = f'{start}\nx=$(cat <<E\na\nE)\nread v\n{end}\necho BAD\necho "$v:$x"\n'
            path.write_text(script)
            for pipe in (True, False):
                with path.open("rb") as f:
                    mode = {"input": script.encode()} if pipe else {"stdin": f}
                    p = subprocess.run([TONARI], env=self.env, capture_output=True, timeout=5, **mode)
                    self.assertEqual((p.returncode, p.stdout), (0, b"echo BAD:a\n"), p.stderr)

    def test_history_in_fragment_uses_lexer_context(self):
        for sh in self.shells_for(5):
            for opening, closing in (("if :; then\nfor i in 1; do", "done\nfi"),
                                     ("case x in\nx)", ";;\nesac"),
                                     ("if false; then :\nelif :; then", "fi")):
                for body in ("echo 'a\n!!\nb'", "cat <<'E'\na\n!!\nb\nE"):
                    for setup, marker in (("", "!!"), ("set -o posix\n", "!!"), ("histchars='@^#'\n", "@@")):
                        source = (setup + "set -o history -H\necho hello\n" + opening + "\n"
                                  + body.replace("!!", marker) + "\n" + closing + "\necho end\n")
                        with self.subTest(sh=sh, source=source):
                            p = subprocess.run([sh], input=source.encode(), cwd=self.cwd, env=self.env,
                                               capture_output=True, timeout=5)
                            self.assertEqual((p.returncode, p.stdout, p.stderr),
                                             (0, f"hello\na\n{marker}\nb\nend\n".encode(), b""))

    def test_long_pipe_branches_and_parameter_operands(self):
        for sh in self.shells_for(5):
            # Bash 5.2 runs out of parser stack near 2,500 elif arms.
            n = 4000 if sh == TONARI else 800
            for source, expected in (
                ("x=z; if false; then :\n" + "".join(f"elif [ $x = {i} ]\nthen\n echo {i}\n" for i in range(n))
                 + "else echo end; fi\n", b"end\n"),
                ("case z in\n" + "".join(f"{i}) case a in\na) echo bad;;\nesac;;\n" for i in range(n))
                 + "z) echo end;;\nesac\n", b"end\n"),
                ("case z in\n" + "".join(f"{i}) case a in a) echo bad;; esac;;\n" for i in range(n))
                 + "z) echo end;;\nesac\n", b"end\n"),
                ("unset u; x=${u:-\n" + "$((1+2))\n" * n + "}\necho ${#x}\n", f"{2*n+1}\n".encode()),
            ):
                with self.subTest(sh=sh, head=source[:20]):
                    p = subprocess.run([sh], input=source.encode(), env=self.env, capture_output=True, timeout=5)
                    self.assertEqual((p.returncode, p.stdout, p.stderr), (0, expected, b""))

    def test_piped_compound_commands_are_read_once(self):
        # A pipe is parsed line by line. Rereading the whole command for every
        # command in parentheses or escaped quote took minutes at these sizes.
        n = 12000
        cases = (
            *((opening + "\n" + f"if [ $x = a ]; then\n echo b\nfi\n" * n + "echo end\n" + closing + "\n", b"end\n")
              for opening, closing in (("(", ")"), ("y=$(", ")\necho $y"), ("cat <(", ")"), ("f() (", ")\nf"))),
            ('y="' + "".join(f'"\\"{i}\\" $x ${{x}}\n'[1:] for i in range(n)) + '"\necho ${#y}\n', None),
        )
        for source, stdout in cases:
            r = subprocess.run([TONARI], input=b"x=z\n" + source.encode(), env=self.env,
                               capture_output=True, timeout=5)
            self.assertEqual((r.returncode, r.stderr), (0, b""))
            if stdout is None:
                stdout = b"%d\n" % sum(len(f'"{i}" z z\n') for i in range(n))
            self.assertEqual(r.stdout, stdout)

    def test_piped_syntax_errors_do_not_wait_for_more_input(self):
        for source in (b"if true; then :\nelse :\nelif true\n", b"if true; then\nelif true; then\n",
                       b"if false; then :\nelif true; then :\nelse :\nelif true; then\n",
                       b"if false; then :\nelif true; then\nelif true; then\n",
                       b"case x in\na) case y in\n b) :;;\n esac\n fi\n", b'echo "a\n\\\0x\n'):
            for shell in self.shells_for() if b"\0" not in source else (TONARI,):
                with self.subTest(shell=shell, source=source):
                    p = subprocess.Popen([shell], env=self.env, stdin=subprocess.PIPE,
                                         stdout=subprocess.PIPE, stderr=subprocess.PIPE)
                    try:
                        p.stdin.write(source)
                        p.stdin.flush()
                        self.assertEqual(p.wait(timeout=5), 2)
                    finally:
                        p.kill()
                        p.communicate()

    def test_piped_groups_end_at_a_compact_here_document(self):
        filler = "".join(f'v{i}="filler text {i}"\n' for i in range(80)) + "if :; then :; fi\n"
        for opening, body, stdout in (
            ("x=$(", "cat <<E\nbody\nE)\necho $x\n", b"body\nl=DATA\n"),
            ("cat <(", "cat <<E\nbody\nE)\n", b"body\nl=DATA\n"),
            ("x=$(", "cat <<-E\nbody\n\tE)\necho $x\n", b"body\nl=DATA\n"),
            ("x=$(", "cat <<EF\nbody\nE\\\nF)\necho $x\n", b"body\nl=DATA\n"),
            ("(", "cat <<E\nbody\nE\n)\n", b"body\nl=DATA\n"),
            ("(", "case a in\na) echo q;;\nesac )\n", b"q\nl=DATA\n"),
        ):
            source = f"{opening}\n{filler}{body}read l\nDATA\necho l=$l\n".encode()
            for shell in self.shells_for(5):
                with self.subTest(shell=shell, opening=opening, body=body):
                    r = subprocess.run([shell], input=source, env=self.env, capture_output=True, timeout=5)
                    self.assertEqual((r.returncode, r.stdout), (0, stdout), r.stderr)

    def test_piped_elif_and_esac_boundaries(self):
        for source, code, stdout in (
            ("if false; then :\nelif true; then echo a\nfi\necho $LINENO\n", 0, b"a\n4\n"),
            ("if false; then :\nelif true; then\n if false; then :\n elif true\n then echo b; fi\nfi; echo c\n", 0, b"b\nc\n"),
            ("if true; then :\nelse :\nelif true; then echo a\nfi\necho no\n", 2, b""),
            # The arm starts with a here-document, or its case ends on the way.
            ("if false; then :\nelif true\nthen cat <<E\nfi\nE\n echo a\nfi\necho b\n}; f\n", 2, b"fi\na\nb\n"),
            ("if false; then :\nelif true\nthen case b in\n b) echo b;;\n esac\nfi\necho c\nfi\n", 2, b"b\nc\n"),
            ("case b in\nb)\n case c in\n  c) echo c\n esac\n echo d;;\nesac\nread v\nline\necho $v\n", 0, b"c\nd\nline\n"),
        ):
            for shell in self.shells_for():
                with self.subTest(shell=shell, source=source):
                    r = subprocess.run([shell], input=source.encode(), env=self.env, capture_output=True, timeout=5)
                    self.assertEqual((r.returncode, r.stdout), (code, stdout), r.stderr)

    def test_paths_under_a_variable_complete_with_a_specification(self):
        (self.cwd / "top/deep one").mkdir(parents=True)
        self.env["XX"] = str(self.cwd / "top")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"none() { :; }; complete -o default -F none show; complete -o dirnames -F none go; "
                     b"show() { printf '<%s>' \"$@\"; echo DON''E; }; go() { show \"$@\"; }\r")
        self.read_until(fd, b"\x1b[?2004h")
        for line in (b"show $XX/d\t", b"go $XX/d\t", b"show \"$XX/d\t", b"go ${XX}/d\t"):
            with self.subTest(line=line):
                os.write(fd, line)
                self.read_until(fd, b"deep")
                os.write(fd, b"\r")
                shown = self.read_until(fd, b"DONE\r\n")
                self.assertIn(b"<" + self.env["XX"].encode() + b"/deep one/>", shown)

    def test_directory_key_erases_prompt_rows_kept_by_a_resize(self):
        fd = self.terminal_session(editing=True)
        size = lambda columns: fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 24, columns, 0, 0))
        size(10)
        os.write(fd, b"PS1=$'abcdefghijklmnopqr\\nP> '; cd /\r")
        self.read_until(fd, b"qr\r\r\nP> ")
        size(40)
        self.read_until(fd, b"P> ")
        os.write(fd, b"\x1b[1;3D")
        self.assertIn(b"\x1b[2A", self.read_until(fd, b"abcdefghijklmnopqr"))

    def test_compgen_reads_quotes_in_its_word(self):
        words = "a\\\\b ab a\\\"b 'a b'"
        for shell in self.shells_for((5, 3)):
            for word, stdout in (
                ('"a\\b', b"ab\n"), ("'a\\b'", b"ab\n"), ('"a b"', b"a b\n"),
                ('a"\\b', b"a\\b\n"), ('a\\"', b'a"b\n'),
            ):
                with self.subTest(shell=shell, word=word):
                    r = self.command(shell, 'compgen -W "$1" -- "$2"', "sh", words, word)
                    self.assertEqual((r.returncode, r.stdout), (0, stdout), r.stderr)

    def test_compgen_matches_the_whole_of_a_long_word(self):
        name = "a" * 300
        setup = f"{name}-x() {{ :; }}; {name}-y() {{ :; }}; v{name}=1; "
        for command, stdout in (
            (f"-A function -- {name}", f"{name}-x\n{name}-y\n"),
            (f"-A function -- {name}-x", f"{name}-x\n"),
            (f"-A function -- {name}-z", ""),
            (f"-v -- v{name}", f"v{name}\n"),
            (f"-v -- v{name}b", ""),
            (f"-W '{name}-x {name}-y b' -- {name}-y", f"{name}-y\n"),
            (f"-W '{name}-x {name}-y b' -- \"{name}'-y'\"", f"{name}-y\n"),
            (f"-W '{name}-x {name}-y b' -- \"'{name}'-x\"", f"{name}-x\n"),
            (f"-W 'あ{name}-x あ{name}-y' -- あ{name}-x", f"あ{name}-x\n"),
        ):
            self.compare(f"{setup}compgen {command}", 0 if stdout else 1, stdout.encode())

    def test_exit_only_terminates_fully_stopped_jobs(self):
        # Ignore the orphaned group's HUP so that TERM is observable on its own.
        for shell in self.shells_for(5):
            for mode in ("partial", "continued", "stopped"):
                with self.subTest(shell=shell, mode=mode):
                    fd = self.terminal_session(shell=shell)
                    partial = mode == "partial"
                    first = "sh -c 'trap \"\" HUP; kill -STOP $$' | " if partial else ""
                    stop = "" if partial else "kill -STOP $$; "
                    command = (first + """sh -c 'trap "" HUP; trap "echo terminated; exit" TERM; """
                               + stop + "sleep .6; echo survived' &")
                    os.write(fd, command.encode() + b"\r")
                    self.read_until(fd, PROMPT)
                    time.sleep(.15)
                    resume = b"trap 'kill -CONT %1' EXIT; " if mode == "continued" else b""
                    os.write(fd, b"jobs -l; " + resume + b"exit; exit\r")
                    shown = self.read_until(fd, None)
                    expected = b"terminated" if mode == "stopped" else b"survived"
                    self.assertIn(b"\n" + expected + b"\r\n", shown)

    def test_loop_uses_stopped_pipeline_member_signal(self):
        status = str(128 + signal.SIGTSTP).encode()
        for shell in self.shells_for(5):
            for ctrl_z in (True, False):
                with self.subTest(shell=shell, ctrl_z=ctrl_z):
                    fd = self.terminal_session(shell=shell)
                    pipeline = (b"sleep 4 | true" if ctrl_z else
                                b"sh -c 'kill -STOP $$' | sh -c 'exit " + status + b"'")
                    os.write(fd, b"for i in 1; do " + pipeline + b"; echo inner; done; echo rc=$?\r")
                    if ctrl_z:
                        time.sleep(.3)
                        os.write(fd, b"\x1a")
                    shown = self.read_until(fd, PROMPT)
                    os.write(fd, b"kill -9 %1\r")
                    self.read_until(fd, PROMPT)
                    self.assertEqual(b"\ninner\r\n" in shown, not ctrl_z, shown)
                    self.assertIn(b"\nrc=" + (status if ctrl_z else b"0") + b"\r\n", shown)

    def test_exit_trap_can_resume_a_stopped_job(self):
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                pid, fd = self.terminal_session(shell=shell, with_pid=True)
                os.write(fd, b"/bin/sleep .3\r")
                time.sleep(.15)
                os.write(fd, b"\x1a")
                self.read_until(fd, b"topped")
                os.write(fd, b"trap 'fg; echo status=$?' EXIT; exit; exit\r")
                self.read_until(fd, b"status=0\r\n")
                self.read_until(fd, None)
                os.waitpid(pid, 0)

    def test_jobs_does_not_acknowledge_a_later_background_job(self):
        fd = self.terminal_session()
        os.write(fd, b"shopt -s checkjobs\rjobs\r/bin/sleep 5 &\r")
        self.read_until(fd, b"/bin/sleep 5 &\r\n")
        os.write(fd, b"exit\r")
        self.read_until(fd, b"There are running jobs")
        # A listing without the running job does not show it either.
        os.write(fd, b"jobs -s; echo $((20 + 3))\r")
        self.read_until(fd, b"23\r\n")
        os.write(fd, b"jobs -s\rexit\r")
        self.read_until(fd, b"There are running jobs")
        os.write(fd, b"PROMPT_COMMAND='jobs >/dev/null'; echo $((30 + 1))\r")
        self.read_until(fd, b"31\r\n")
        os.write(fd, b"jobs -s\rexit\r")
        self.read_until(fd, b"There are running jobs")
        os.write(fd, b"kill -9 %1; echo $((40 + 2))\r")
        self.read_until(fd, b"42\r\n")

    def test_exit_after_visible_jobs(self):
        for shell in self.shells_for(5):
            for listing in (b"jobs", b"jobs -l", b"jobs -s %1", b"jobs;", b"jobs # note"):
                with self.subTest(shell=shell, listing=listing):
                    pid, fd = self.terminal_session(shell=shell, with_pid=True)
                    os.write(fd, b"sleep 5\r")
                    time.sleep(.2)
                    os.write(fd, b"\x1a")
                    self.read_until(fd, PROMPT)
                    os.write(fd, listing + b"\r")
                    self.assertIn(b"Stopped", self.read_until(fd, PROMPT))
                    os.write(fd, b"exit 23\r")
                    self.assertNotIn(b"There are stopped jobs", self.read_until(fd, None))
                    self.assertEqual(os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]), 23)

    def test_jobs_listing_requires_the_prompt_terminal(self):
        master, slave = os.openpty()
        self.addCleanup(os.close, master)
        self.addCleanup(os.close, slave)
        fd = self.terminal_session()
        os.write(fd, b"shopt -s checkjobs; sleep 5 &\r")
        self.read_until(fd, PROMPT)
        os.write(fd, b"jobs >" + os.ttyname(slave).encode() + b"\rexit\r")
        self.read_until(fd, b"There are running jobs")
        os.write(fd, b"kill -9 %1\r")
        self.read_until(fd, PROMPT)

    def test_jobs_listing_does_not_authorize_auto_logout(self):
        fd = self.terminal_session()
        os.write(fd, b"TMOUT=1; shopt -s checkjobs; sleep 5 &\r")
        self.read_until(fd, PROMPT)
        os.write(fd, b"jobs\r")
        self.read_until(fd, b"There are running jobs")
        os.write(fd, b"kill -9 %1\r")
        self.read_until(fd, PROMPT)

    def test_jobs_listing_must_show_stopped_jobs(self):
        fd = self.terminal_session()
        os.write(fd, b"/bin/sleep 5\r")
        time.sleep(.15)
        os.write(fd, b"\x1a")
        self.read_until(fd, b"topped")
        os.write(fd, b"jobs %99; echo t=$?\r")
        self.read_until(fd, b"t=1\r\n")
        for command in (b"jobs %99", b"jobs -r", b"jobs -p", b"jobs >/dev/null",
                        b"jobs; :", b"eval jobs", b"jobs -n", b"jobs %1 %99",
                        b"trap 'jobs' USR1; kill -USR1 $$", b"PROMPT_COMMAND=jobs"):
            os.write(fd, command + b"\rexit\r")
            self.read_until(fd, b"There are stopped jobs")
            os.write(fd, b"echo $((20 + 3))\r")
            self.read_until(fd, b"23\r\n")
        os.write(fd, b"kill -9 %1; echo $((40 + 2))\r")
        self.read_until(fd, b"42\r\n")

    def test_vi_search_reads_the_changed_text_of_a_recalled_line(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"set -o vi; history -c; history -s ': first'; history -s ': ORIGINAL'; echo re''ady\r")
        output = self.read_until(fd, b"ready\r\n")
        if PROMPT not in output.partition(b"ready\r\n")[2]:
            self.read_until(fd, PROMPT)
        # The search for the old text fails and leaves the empty draft.
        for keys in (b"\x1b", b"k0Cecho OT''HER\x1b", b"j", b"/ORIGINAL\r"):
            os.write(fd, keys)
            time.sleep(.1)
        os.write(fd, b"\recho do''ne\r")
        self.assertNotIn(b"OTHER\r\n", self.read_until(fd, b"done\r\n"))

    def test_completion_does_not_advance_random(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"f() { COMPREPLY=(abc); }; complete -F f echo; RANDOM=42; a=$RANDOM; RANDOM=42; echo re''ady\r")
        output = self.read_until(fd, b"ready\r\n")
        if PROMPT not in output.partition(b"ready\r\n")[2]:
            self.read_until(fd, PROMPT)
        os.write(fd, b"echo $RANDOM/xx\t")
        self.read_until(fd, b"abc")
        os.write(fd, b"\x15[[ $RANDOM == $a ]] && echo sa''me\r")
        self.read_until(fd, b"same\r\n")

    def test_changes_to_a_recalled_line_survive_moving_to_another_row(self):
        for keys, expected in (
            (b"\x10E\x10\x0e", b"twoE"),
            (b"\x10E\x10F\x0e\x0e\x10\x10", b"oneF"),
            (b"draft\x10E\x0e", b"draft"),
            (b"\x10E\x0e\x1b[A", b"twoE"),
            (b"\x10E\x0e\x1b[A\x1b[A\x1b[B", b"twoE"),
            (b": t\x10E\x0e\x1b[A\x10\x0e", b"twoE"),
            (b": t\x10E\x0e\x1b[A", b"twoE"),
            (b"\x10E\x10\x0e\x7f\x10\x0e", b"two"),
        ):
            with self.subTest(keys=keys):
                fd = self.terminal_session(editing=True)
                os.write(fd, b"history -c; history -s ': one'; history -s ': two'; echo re''ady\r")
                output = self.read_until(fd, b"ready\r\n")
                if PROMPT not in output.partition(b"ready\r\n")[2]:
                    self.read_until(fd, PROMPT)
                # The line reaches the output through a variable.
                os.write(fd, keys + b"\x01got='\x05'; echo \"<${got##* }>\"\r")
                self.read_until(fd, b"<" + expected + b">")

    def test_prompt_line_may_fill_the_last_column(self):
        fd = self.terminal_session(editing=True)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 40, 0, 0))
        os.write(fd, b"PS1=$(printf %040d)'\\nEND '\r")
        self.read_until(fd, b"0" * 40 + b"\r\r\nEND ")

    def test_termination_does_not_wait_for_a_capture_or_pipeline(self):
        for body in ("x=$(sleep 5)", "echo ran $(sleep 5)", "sleep 5 | cat", 'eval "$(sleep 5)"',
                     ". <(sleep 5)", "sleep 5 & x=$(sleep 5)", "x=$(head -c 3000000 /dev/zero | tr '\\0' a; sleep 5)"):
            for sig in (signal.SIGTERM, signal.SIGHUP):
                for shell in self.shells_for():
                    with self.subTest(shell=shell, body=body, signal=sig):
                        # The children keep the pipe open. Read only the first line.
                        p = subprocess.Popen([shell, "-c", f"trap 'echo cleanup' EXIT; echo go; {body}; echo no"],
                                             env=self.env, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
                                             start_new_session=True)
                        try:
                            self.assertEqual(p.stdout.readline(), b"go\n")
                            time.sleep(.1)
                            p.send_signal(sig)
                            self.assertEqual(p.wait(timeout=3), -sig)
                            self.assertEqual(p.stdout.readline(), b"cleanup\n")
                        finally:
                            os.killpg(p.pid, signal.SIGKILL)
                            p.communicate()

    def test_suspended_job_ends_the_loops_around_it(self):
        for source, expected in (
            (b"for i in 1 2; do for j in 1 2; do /bin/sleep 5; echo in; done; echo out; done; echo t=$?", b"t=146"),
            (b"f() { /bin/sleep 5; echo f; }; for i in 1; do f; echo n$i; done; echo t=$?", b"f\r\nn1\r\nt=0"),
        ):
            for shell in self.shells_for(5):
                with self.subTest(shell=shell, source=source):
                    fd = self.terminal_session(shell=shell)
                    os.write(fd, source + b"\r")
                    time.sleep(.4)
                    os.write(fd, b"\x1a")
                    shown = self.read_until(fd, b"t=1" if b"146" in expected else b"t=0")
                    self.assertNotIn(b"\nin\r", shown)
                    self.assertNotIn(b"\nout\r", shown)
                    os.write(fd, b"kill -9 %1; echo $((40 + 2))\r")
                    self.read_until(fd, b"42\r\n")

    def test_hooks_and_sourced_files_do_not_announce_jobs(self):
        (self.cwd / "job").write_text("/usr/bin/true & wait\n")
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(shell=shell)
                os.write(fd, b"PROMPT_COMMAND='/usr/bin/true & disown'\r. ./job; trap '/usr/bin/true & wait' USR1; "
                             b"kill -USR1 $$; echo $((40 + 2))\r")
                self.assertNotRegex(self.read_until(fd, b"42\r\n"), rb"\[\d+\] \d+")

    def test_glob_sort_survives_an_inconsistent_locale_order(self):
        for a in "亜ア漢éz한":
            for b in "一b한ö字ナ":
                (self.cwd / (a + b)).touch()
        installed = subprocess.run(["locale", "-a"], capture_output=True, text=True).stdout.split()
        for name in ("ja_JP.eucJP", "ko_KR.eucKR", "zh_CN.GBK", "zh_TW.Big5"):
            if name in installed:
                with self.subTest(locale=name):
                    result = subprocess.run(
                        [TONARI, "--norc", "-c", "set -- *; echo $#"],
                        env=self.env | {"LC_ALL": name}, cwd=self.cwd, capture_output=True, timeout=10,
                    )
                    self.assertEqual((result.returncode, result.stdout), (0, b"36\n"), result.stderr)

    def test_jobs_listing_does_not_cover_a_job_stopped_later(self):
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(shell=shell)
                os.write(fd, b"jobs; /bin/sleep 9\r")
                time.sleep(.4)
                os.write(fd, b"\x1a")
                self.read_until(fd, b"Stopped")
                os.write(fd, b"exit\r")
                self.read_until(fd, b"There are stopped jobs.")
                os.write(fd, b"kill -9 %1; echo $((40 + 2))\r")
                self.read_until(fd, b"42\r\n")

    def test_untrusted_names_cannot_control_the_terminal_or_environment(self):
        # A directory or command name is data. GNU Bash 5.3 shows the same forms.
        source = r"""HOME=$PWD d=$'a\e]0;T\a\rb'; mkdir "$d"; cd "$d"; p='[\w|\W]'; echo "${p@P}"
$'x\e[1m\ay' 2>&1; cd $'n\e[1m' 2>&1; /nonexistent/$'a\rb' 2>&1; plain-missing 2>&1"""
        proc = self.command(TONARI, source)
        self.assertEqual(proc.stdout, b"""[~/a^[]0;T^G^Mb|a^[]0;T^G^Mb]
tonari: $'x\\E[1m\\ay': command not found
tonari: cd: $'n\\E[1m': No such file or directory
tonari: $'/nonexistent/a\\rb': No such file or directory
tonari: plain-missing: command not found
""")
        # The environment key ends at the first `=`.
        self.env["BASH_FUNC_a"] = "b%%=() { echo injected; }"
        self.env["BASH_FUNC_ok%%"] = "() { echo fine; }"
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                proc = self.command(shell, """declare -F; ok; eval 'function a=b { :; }'
export -f a=b 2>/dev/null; echo $?""")
                self.assertEqual(proc.stdout, b"declare -fx ok\nfine\n1\n")

    def test_hostile_time_zone_file_and_nested_arithmetic_fail_cleanly(self):
        # TZ once read an endless device into memory. GNU Bash prints UTC.
        for zone in ("/dev/zero", ":/dev/zero"):
            self.env["TZ"] = zone
            for shell in (BASH, TONARI):
                with self.subTest(shell=shell, zone=zone):
                    proc = self.command(shell, "printf '%(%Y %H %Z)T\\n' 0")
                    # GNU Bash on glibc leaves the zone name empty.
                    expected = (b"1970 00 UTC\n",) if shell == TONARI or sys.platform == "darwin" else \
                        (b"1970 00 UTC\n", b"1970 00 \n")
                    self.assertIn(proc.stdout, expected)
        self.env["TZ"] = "Asia/Tokyo"
        self.assertEqual(self.command(TONARI, "printf '%(%H %Z)T\\n' 0").stdout, b"09 JST\n")
        # 10,500 nested arithmetic expansions once overflowed the native stack.
        depth = 12000
        (self.cwd / "deep.sh").write_text("echo " + "$((" * depth + "1" + "))" * depth + "\n")
        proc = subprocess.run([TONARI, "-n", "deep.sh"], cwd=self.cwd, env=self.env,
                              capture_output=True, timeout=60)
        # A larger native stack, as on Linux, can parse it all.
        self.assertIn(proc.returncode, (0, 2), proc.stderr[-200:])
        if proc.returncode:
            self.assertIn(b"nesting limit exceeded", proc.stderr)

    def test_history_writer_does_not_wait_for_a_held_lock(self):
        # Any reader of the file can hold the advisory lock.
        path = self.cwd / "h"
        path.write_text("old\n")
        with path.open() as holder:
            fcntl.flock(holder, fcntl.LOCK_EX)
            started = time.monotonic()
            # The first writer allows for a long rewrite. Later ones give up at once.
            proc = self.command(TONARI, "set -o history; HISTFILE=$PWD/h; history -s a; history -w; echo $?; "
                                "for i in 1 2 3 4 5 6 7 8; do history -w; done 2>/dev/null; echo $?")
            self.assertLess(time.monotonic() - started, 4)
            self.assertEqual(proc.stdout, b"1\n1\n")
        self.assertEqual(path.read_text(), "old\n")
        proc = self.command(TONARI, "set -o history; HISTFILE=$PWD/h; history -s a; history -w; echo $?")
        self.assertEqual((proc.stdout, path.read_text()), (b"0\n", "a\n"))
        # After that timeout, another file still gets the full wait.
        other = self.cwd / "other"
        other.write_text("old\n")
        with path.open() as holder, other.open() as busy:
            fcntl.flock(holder, fcntl.LOCK_EX)
            def release():
                deadline = time.monotonic() + 10
                while not (self.cwd / "go").exists():
                    if time.monotonic() > deadline:
                        return
                    time.sleep(0.005)
                fcntl.flock(busy, fcntl.LOCK_EX)
                time.sleep(0.15)
                fcntl.flock(busy, fcntl.LOCK_UN)
            thread = threading.Thread(target=release, daemon=True)
            thread.start()
            started = time.monotonic()
            proc = self.command(TONARI, "set -o history; history -s a; history -w h; echo $?; : >go; sleep .05; "
                                "history -w other; echo $?; history -w h; echo $?; history -w h; echo $?")
            elapsed = time.monotonic() - started
            thread.join(10)
        self.assertLess(elapsed, 3.5)
        # The first file keeps its short wait after the second one is used.
        self.assertEqual((proc.stdout, other.read_text()), (b"1\n0\n1\n1\n", "a\n"))

    def test_unbounded_inputs_are_rejected_or_stay_small(self):
        def peak(source):
            # Linux wait4 can include the forked parent's RSS before exec.
            out = self.cwd / "peak.out"
            with out.open("wb") as stdout:
                proc = subprocess.Popen([TONARI, "-c", source], cwd=self.cwd, env=self.env,
                                        stdin=subprocess.DEVNULL, stdout=stdout, stderr=subprocess.DEVNULL)
                _, _, usage = os.wait4(proc.pid, 0)
                proc.returncode = 0
            return out.read_bytes(), usage.ru_maxrss
        # NUL bytes are dropped while a large capture arrives. GNU Bash stays small too.
        proc = self.command(TONARI, """x=$(head -c 200000000 /dev/zero; echo tail); echo "${#x} $x"
y=$(printf 'a\\0b'; head -c 3000000 /dev/zero | tr '\\0' q; printf '\\0c'); echo "${#y} ${y:0:3} ${y: -2}"
z=$(printf 'a\\0b'); echo "$z" """)
        self.assertEqual(proc.stdout, b"4 tail\n3000003 abq qc\nab\n")
        self.assertEqual(proc.stderr.count(b"ignored null byte"), 3)
        limit = 64 * 1024 * (1024 if sys.platform == "darwin" else 1)
        # Compare two sizes: the baseline differs between builds and runners.
        _, baseline = peak(":")
        stdout, small = peak("x=$(head -c 100000000 /dev/zero); echo ${#x}")
        self.assertEqual(stdout, b"0\n")
        stdout, grown = peak("x=$(head -c 400000000 /dev/zero); echo ${#x}")
        self.assertEqual(stdout, b"0\n")
        if sys.platform == "linux" and os.environ.get("GITHUB_ACTIONS"):
            parent = next(row for row in Path("/proc/self/status").read_text().splitlines()
                          if row.startswith("VmRSS:"))
            print(f"RSS KiB, parent {parent}, wait4 no-op {baseline}, 100 MB {small}, 400 MB {grown}")
        self.assertLess(grown - min(baseline, small), limit // 2, (baseline, small, grown))
        # A NUL on the first line marks a binary file, as in GNU Bash.
        (self.cwd / "nul.sh").write_bytes(b"echo \0no\n")
        for args in (["/dev/zero"], ["nul.sh"]):
            for shell in (BASH, TONARI):
                with self.subTest(shell=shell, args=args):
                    proc = subprocess.run([shell, *args], cwd=self.cwd, env=self.env,
                                          capture_output=True, timeout=10)
                    self.assertEqual((proc.returncode, proc.stdout), (126, b""))
                    self.assertIn(b"cannot execute binary file", proc.stderr)
        self.assertEqual(self.command(TONARI, ". /dev/zero; echo $?").stdout, b"126\n")
        # Nested alternatives once held a copy of the word per level.
        depth = 5000
        (self.cwd / "brace.sh").write_text("echo " + "{a," * depth + "b" + "}" * depth + "\n")
        proc = subprocess.run([TONARI, "brace.sh"], cwd=self.cwd, env=self.env, capture_output=True, timeout=30)
        self.assertEqual(proc.returncode, 1, proc.stderr[-200:])
        self.assertIn(b"brace expansion nested too deeply", proc.stderr)
        # One wide list and a moderately deep one are within the word limit.
        (self.cwd / "wide.sh").write_text("echo {" + ",".join(f"a/{i}" for i in range(600000)) + "} | wc -w\n"
                                          "echo " + "{" * 900 + "a,b" + ",c}" * 900 + "/{1..3} | wc -c\n")
        proc = subprocess.run([TONARI, "wide.sh"], cwd=self.cwd, env=self.env, capture_output=True, timeout=30)
        self.assertEqual(proc.stdout.split(), [b"600000", b"10824"], proc.stderr[-200:])
        self.assertEqual(self.command(TONARI, "echo " + "{a," * 200 + "b" + "}" * 200 + " | wc -w").stdout.strip(),
                         b"201")
        # Each level also copied the text after it.
        (self.cwd / "text.sh").write_text("set -- " + "{1..1}" * 128 + "b" * 1048576 + '; echo "$#"\n')
        with (self.cwd / "text.out").open("wb") as stdout:
            proc = subprocess.Popen([TONARI, "text.sh"], cwd=self.cwd, env=self.env, stdin=subprocess.DEVNULL,
                                    stdout=stdout, stderr=subprocess.PIPE)
            with proc.stderr:
                stderr = proc.stderr.read()
            _, _, usage = os.wait4(proc.pid, 0)
            proc.returncode = 0
        self.assertIn(b"brace expansion exceeds byte limit", stderr)
        self.assertLess(usage.ru_maxrss, 2 * limit)
        # INT_MAX is out of range for a width in GNU Bash as well, on macOS. On
        # glibc, Bash can build the 2 GiB field.
        compare = bash_version() >= (5, 3) and sys.platform == "darwin"
        for shell in (BASH, TONARI) if compare else (TONARI,):
            with self.subTest(shell=shell):
                proc = self.command(shell, """printf -v v '%2147483647s' 1; echo "$? ${#v}"
printf -v w '%*s' 2147483647 1; echo "$?"; printf '%5s|%-*s|%.2s\\n' a 3 b cde""")
                self.assertEqual(proc.stdout, b"1 0\n1\n    a|b  |cd\n")
                # A precision of that size selects the whole argument.
                proc = self.command(shell, "printf '%.*s|%.2147483647s|%.2147483647q|' 2147483647 abc def ghi; echo $?; "
                                    "printf -v v '%*s' -2147483647 1; echo $?")
                self.assertEqual(proc.stdout, b"abc|def|ghi|0\n1\n")
                # A rejected width ends the format. %n ignores the width.
                proc = self.command(shell, """printf -v v 'A%*sB%n' -2147483648 X n; echo "$?/$v/${n-unset}"
printf 'A%*nB' 2147483647 n; echo /$?/$n""")
                self.assertEqual(proc.stdout, b"1/A/unset\nAB/0/1\n")

    def test_signal_sent_to_a_new_background_shell_is_not_lost(self):
        # The child once cleared a signal that its inherited handler had recorded.
        source = """trap 'rm -f x' EXIT
for i in 1 2 3 4 5 6 7 8 9 10 11 12; do sleep 5 & p=$!; kill $p; wait $p; printf '%s ' $?; done
{ sleep 5; } >/dev/null 2>&1 & p=$!; kill -HUP $p; wait $p; echo $?"""
        # GNU Bash 5.3 loses the signal about once in ten runs of the first line.
        # A signal can also reach the group after it started sleep, as in Bash.
        # That sleep must not hold the captured output open.
        started = time.monotonic()
        proc = self.command(TONARI, source)
        self.assertEqual(proc.stdout, b"143 " * 12 + b"129\n", proc.stderr)
        self.assertLess(time.monotonic() - started, 4)
        # An asynchronous child ignores SIGQUIT from the moment it exists.
        proc = self.command(TONARI, """ulimit -c 0; trap : QUIT
for i in 1 2 3 4 5 6 7 8; do (sleep .02; exit 7) & p=$!; kill -QUIT $p; wait $p; printf '%s ' $?; done
cat <(sleep .02; echo sub) & p=$!; kill -QUIT $p; wait $p; echo $?""")
        self.assertEqual(proc.stdout, b"7 " * 8 + b"sub\n0\n", proc.stderr)

    def test_redirected_compound_command_keeps_pipeline_statuses(self):
        source = """{ false | true; } 2>/dev/null; echo "${PIPESTATUS[*]}"
while read l; do false | true; done <<< x; echo "${PIPESTATUS[*]}"
if (exit 2) | (exit 3); then :; fi </dev/null; echo "${PIPESTATUS[*]}"
for i in 1; do false | true; done 2>/dev/null; echo "${PIPESTATUS[*]}"
case x in x) (exit 2)|(exit 3);; esac 2>/dev/null; echo "${PIPESTATUS[*]}"
(exit 4)|(exit 5); for i in; do :; done 2>/dev/null; echo "${PIPESTATUS[*]}"
(exit 4)|(exit 5); { false; } 2>/dev/null; echo "${PIPESTATUS[*]}"
(exit 4)|(exit 5); (exit 7) 2>/dev/null; echo "${PIPESTATUS[*]}"
(exit 4)|(exit 5); [[ a == b ]] 2>/dev/null; echo "${PIPESTATUS[*]}"
(exit 4)|(exit 5); { (exit 9); } 2>/dev/null | cat; echo "${PIPESTATUS[*]}"
"""
        expected = b"1 0\n1\n2 3\n1 0\n2 3\n4 5\n1\n7\n1\n9 0\n"
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                self.assertEqual(self.command(shell, source).stdout, expected)

    def test_audit117_discard_routes(self):
        for cmd in ("shift 1 2", "exit 1 2", "return 1 2", "history 1 2",
                    "for i in 1; do break 1 2; done"):
            for form, script_status in (("@", 2), ("(@)", 2), ("v=$(@)", 1),
                                        ("v=$( (@) )", 1), ("eval '@'; echo bad", 2),
                                        ("set -e; @; echo bad", 2),
                                        ("@ & wait $!", 2 if cmd.startswith("for ") else 1),
                                        ("{ @; } & wait $!", 2),
                                        ("@ | cat; exit ${PIPESTATUS[0]}", 2 if cmd.startswith("for ") else 1),
                                        ("{ @; } | cat; exit ${PIPESTATUS[0]}", 2)):
                source = form.replace("@", cmd)
                (self.cwd / "args.sh").write_text(source + "\n")
                for sh in self.shells_for((5, 3)):
                    with self.subTest(shell=sh, source=source):
                        p = subprocess.run([sh, "args.sh"], cwd=self.cwd, env=self.env,
                                           capture_output=True, timeout=5)
                        self.assertEqual(p.returncode, script_status)
                        self.assertEqual(self.command(sh, source).returncode, 1)

    def test_audit117_nested_readers(self):
        for sh in self.shells_for((5, 3)):
            for cmd in ("shift 1 2", "history 1 2"):
                (self.cwd / "nested").write_text(f"v=$( ( {cmd} ) )\n")
                source = (f"eval 'v=$( ( {cmd} ) )'; echo $?\n"
                          ". ./nested; echo $?\n"
                          f"v=$(eval '{cmd}'); echo $?\n"
                          f"v=$( ( {cmd} ) ); echo $?\n")
                p = subprocess.run([sh], cwd=self.cwd, env=self.env,
                                   input=source.encode(), capture_output=True, timeout=5)
                self.assertEqual(p.stdout, b"2\n2\n1\n1\n")
                self.assertEqual(self.command(sh, source).stdout, b"1\n" * 4)

    def test_audit117_conditions(self):
        (self.cwd / "body").write_text("x=${| false; echo continued; }\n")
        for sh in self.shells_for((5, 3)):
            for src, code, out in [
                ("if x=${| set -e; false; }; then :; fi; echo after", 1, b""),
                ("trap 'exit 7' ERR; x=${| false; } || echo fallback", 7, b""),
                ('v=$(x=${| set -e; false; echo ok; }) || :; echo "$v"', 0, b"ok\n"),
                ("set -e; shopt -s inherit_errexit; eval 'x=${| false; echo continued; }' || :", 0, b"continued\n"),
                ("set -e; shopt -s inherit_errexit; . ./body || :", 0, b"continued\n"),
                ("trap 'exit 7' ERR; . ./body || :; false", 7, b"continued\n"),
                ("echo ${| set +B; } {a,b}; echo {a,b}", 0, b"a b\n{a,b}\n"),
            ]:
                with self.subTest(shell=sh, source=src):
                    p = self.command(sh, src)
                    self.assertEqual((p.returncode, p.stdout), (code, out))

    def test_audit117_expansions_and_builtins(self):
        for sh in self.shells_for((5, 3)):
            for src, out in [
                ('unset u; set -- "$u$@"; echo $#; set -- "$u""$@"; echo $#', b"0\n1\n"),
                ('u="x y"; set -- a b; printf "<%s>" "$u$@"', b"<x ya><b>"),
                ("HOME=/t; echo {,x}~/q; a=ok; echo {x,$}a {x,\\$}a", b"/t/q x~/q\nxa ok xa $a\n"),
                ("va=ok; echo {$\\\nv,x}a {a}a,b}1 {a}a,b", b"ok xa a}a1 b1 {a}a,b\n"),
                ('declare l={a,b}; echo "$l"; declare -fx "a=b"; echo $?', b"b\n1\n"),
                ("shift bad 2; echo $?; (break 1 2); echo $?", b"2\n0\n"),
                ("compgen x; echo $?; v=$(compgen -- x); echo $?; compgen -W a x; echo $?", b"0\n0\n1\n"),
                ("mkdir d; cd d; rmdir ../d; cd ..; echo $?", b"0\n"),
                ("ulimit -c 0; v=$(kill -QUIT $BASHPID; echo bad); echo \"$?/$v\"", b"131/\n"),
                ("ulimit -c 0; (trap - QUIT; kill -QUIT $BASHPID; echo ok) & wait $!", b"ok\n"),
            ]:
                if sh == BASH and sys.platform == "darwin" and src.startswith("HOME="):
                    continue  # Homebrew's shared readline expands ~ from the inherited HOME.
                with self.subTest(shell=sh, source=src):
                    p = self.command(sh, src)
                    self.assertEqual(p.stdout, out)
                    if "declare -fx" in src:
                        self.assertIn(b"cannot use", p.stderr)
            for topic in ("if", "for", "while", "[[", "(("):
                p = self.command(sh, "help -s '" + topic + "'")
                self.assertTrue(p.stdout.startswith(topic.encode()), p)
            p = self.command(sh, "sleep .05 && true & jobs; wait")
            self.assertIn(b"sleep .05 && true", p.stdout)
            for name in ("read line", "/bin/cat"):
                p = self.command(sh, 'coproc C { echo ok; read ack; }; pid=$C_PID; fd=${C[0]}; '
                                 + name + ' <&$fd | cat; echo "${PIPESTATUS[*]}"; '
                                 'read -r v <&$fd; echo "$v"; echo stop >&"${C[1]}"; wait "$pid"')
                self.assertEqual(p.stdout, b"1 0\nok\n")

    def test_audit117_intentional_differences(self):
        (self.cwd / "nul").write_bytes(b"echo a\0b\n")
        for src, bash, tonari in [
            ('set --; x=; set -- "$x$@"; echo $#', b"0\n", b"1\n"),
            ("for i in 1; do (break 1 2); echo $?; done", b"0\n", b"1\n"),
            (". ./nul; echo $?", b"ab\n0\n", b"126\n"),
            ('set -- "a:b"; IFS=:; [[ ${@#z} == "a:b" ]]; echo $?', b"1\n", b"0\n"),
            ('read x <<< "a b\\ "; echo "<$x>"', b"<a b>\n", b"<a b >\n"),
            ('declare -n r=no; readonly no=1; printf xyz%n r; echo "$?"', b"xyz0\n", b"xyz1\n"),
            ('echo "$(\necho "$LINENO"\n)"', b"1\n", b"2\n"),
            ('set -E; trap "echo ERR" ERR; true | (false)', b"ERR\n" * 3, b"ERR\n" * 2),
        ]:
            with self.subTest(src=src):
                self.assertEqual(self.command(TONARI, src).stdout, tonari)
                if bash_version()[:2] == (5, 3):
                    self.assertEqual(self.command(BASH, src).stdout, bash)

    def test_audit117_terminated_stopped_job(self):
        fd = self.terminal_session()
        os.write(fd, b"/bin/sh -c 'echo job\"\"READY; exec sleep 5'\n")
        self.read_until(fd, b"jobREADY\r\n")
        os.write(fd, b"\x1a")
        self.read_until(fd, PROMPT)
        os.write(fd, b"kill %1; fg; echo job''STATUS=$?\n")
        data = self.read_until(fd, PROMPT)
        self.assertIn(b"jobSTATUS=143\r\n", data)

    def test_audit117_review(self):
        (self.cwd / "toggle").write_text("x=${| set +e; }\n")
        for sh in self.shells_for((5, 3)):
            for src, out in [
                ("set -e; shopt -s inherit_errexit; eval 'x=${| set +e; }' || :; false; echo ok", b"ok\n"),
                ("set -e; shopt -s inherit_errexit; . ./toggle || :; false; echo ok", b"ok\n"),
                ("history bad 2; echo $?", b"2\n"),
                ("function a=b { :; }; declare -F 'a=b'; echo $?", b"a=b\n0\n"),
                ("set -o posix; ulimit -c 0; (trap - QUIT; kill -QUIT $BASHPID; echo bad) & "
                 "wait $!; echo $?", b"131\n"),
                ("ulimit -c 0; (trap - QUIT; /bin/sh -c 'kill -QUIT $$; echo bad'; echo $?) & wait $!",
                 b"131\n"),
                ("set -- one; echo {x,$}1", b"x1 one\n"),
            ]:
                with self.subTest(shell=sh, source=src):
                    p = self.command(sh, src)
                    self.assertEqual((p.stdout, p.returncode), (out, 0))
            p = self.command(sh, "declare -fx '1=2'")
            self.assertNotIn(b"cannot use", p.stderr)

    def test_audit117_terminal(self):
        for sh in (BASH, TONARI):
            with self.subTest(shell=sh):
                fd = self.terminal_session(editing=True, shell=sh)
                os.write(fd, b"fg -x; a=$?; bg -x; echo options''=$a/$?\r")
                self.read_until(fd, b"options=2/2\r\n")
                os.write(fd, b"echo hello\r")
                self.read_until(fd, b"hello\r\n")
                os.write(fd, b'echo "[!!:1]"\r')
                self.read_until(fd, b"[hello]\r\n")
                os.write(fd, b"\x1b[200~echo one\necho got''=!$\x1b[201~\r")
                self.read_until(fd, b"got=one\r\n")
                os.write(fd, b"PS0='$(history 1 > ps0)'\r")
                self.read_until(fd, PROMPT)
                os.write(fd, b"echo cmd''SEEN\r")
                self.read_until(fd, b"cmdSEEN\r\n")
                self.assertIn("cmd''SEEN", (self.cwd / "ps0").read_text())

    def test_extra_operands_drop_the_rest_of_the_line(self):
        # GNU Bash 5.3 then reports status 2 in a script but 1 in a command
        # substitution or a builtin pipeline stage.
        (self.cwd / "many.sh").write_text("""shift 1 2; echo no
f() { return 1 2; echo in; }; f; echo no
for i in 1; do break 1 2; done; echo no
echo end
""")
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                proc = subprocess.run([shell, "many.sh"], cwd=self.cwd, env=self.env, capture_output=True,
                                      stdin=subprocess.DEVNULL, timeout=10)
                self.assertEqual(proc.stdout, b"end\n")
                self.assertEqual(self.command(shell, "shift 1 2; echo no").returncode, 1)

    def test_time_after_a_pipe_is_an_ordinary_command(self):
        (self.cwd / "time").write_text("#!/bin/sh\necho timed \"$@\"\n[ \"$1\" = -p ] && shift\nexec \"$@\"\n")
        (self.cwd / "time").chmod(0o755)
        source = """PATH=$PWD:$PATH
echo p | time cat; echo "st=$?"
echo q |& time -p cat
if echo r | time cat; then echo ok; fi
x=$(echo t |
  time cat); echo "$x"
"""
        expected = b"timed cat\np\nst=0\ntimed -p cat\nq\ntimed cat\nr\nok\ntimed cat\nt\n"
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                proc = self.command(shell, source)
                self.assertEqual((proc.stdout, proc.stderr), (expected, b""))

    def test_wide_padded_numeric_braces(self):
        for shell in (BASH, TONARI):
            for width in (65535, 65536, 65537):
                with self.subTest(shell=shell, width=width):
                    zero = "0" * width
                    r = self.command(shell, "printf '%s\\n' {" + zero + "..-1}")
                    self.assertEqual((r.returncode, r.stdout, r.stderr),
                                     (0, (zero + "\n-" + zero[2:] + "1\n").encode(), b""))
            r = self.command(shell, "echo {-002..2} {009..007} x{-02..1}y")
            self.assertEqual(r.stdout, b"-002 -001 0000 0001 0002 009 008 007 x-02y x-01y x000y x001y\n")

    def test_declared_indirection_with_nounset(self):
        for shell in (BASH, TONARI):
            for setup, ref in (("declare v", "v"), ("v[2]=x", "v[1]"),
                               ("declare -a v", "v[@]"), ("declare v", "v[*]")):
                with self.subTest(shell=shell, ref=ref):
                    prefix = 'set -u; ' + setup + '; echo "'
                    r = self.command(shell, prefix + '${!' + ref + '-ok}:${!' + ref + ':+no}"')
                    self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"ok:\n", b""))
                    for op in ("#p", "@A", ":1", "/p/q", "^^", ""):
                        if not op and ref in ("v[@]", "v[*]"):
                            continue  # A plain list of keys is valid.
                        r = self.command(shell, prefix + '${!' + ref + op + '}"')
                        self.assertEqual((r.returncode, r.stdout), (127, b""))
                        self.assertIn(("!" + ref + ": unbound variable").encode(), r.stderr)
            for child in ('(echo "${!v}")', 'x=$(echo "${!v}")',
                          'cat <(echo "${!v}"); wait $!', 'coproc { echo "${!v}"; }; wait $!'):
                with self.subTest(shell=shell, child=child):
                    r = self.command(shell, 'set -u; declare v; ' + child + '; echo $?')
                    self.assertEqual((r.returncode, r.stdout), (0, b'1\n'))
                    self.assertIn(b"!v: unbound variable", r.stderr)
            r = self.command(shell, 'set -u; unset v; echo "${!v-x}"')
            self.assertIn(b"invalid indirect expansion", r.stderr)
            r = self.command(shell, 'set -u; v=(""); echo "${!v[@]-x}"')
            self.assertNotEqual(r.returncode, 0)

    def test_compound_redirect_failure_records_status(self):
        for shell in (BASH, TONARI):
            for cmd, want in (("{ :; }", "4 5"), ("[[ x ]]", "4 5"), ("((1))", "4 5"),
                              ("if true; then :; fi", "4 5"), ("( : )", "1"), (":", "1")):
                for redir in ("<missing", '<"$file"', '< $many'):
                    with self.subTest(shell=shell, cmd=cmd, redir=redir):
                        r = self.command(shell, 'file=missing; many="a b"; (exit 4)|(exit 5); '
                                         + cmd + ' ' + redir + '; echo "$? ${PIPESTATUS[*]}"')
                        # Bash retains the earlier vector when no body ran.
                        expected = "1" if shell == TONARI else want
                        self.assertEqual(r.stdout, ("1 " + expected + "\n").encode())
            r = self.command(shell, """set -e; unset z
trap 'echo "ERR $? ${PIPESTATUS[*]}"' ERR
false | true
{ echo body; } >$z
echo after""")
            expected = b"ERR 1 1\n" if shell == TONARI else b"ERR 1 1 0\n"
            self.assertEqual((r.returncode, r.stdout), (1, expected))
        r = self.command(TONARI, 'false | true; ! { :; } <missing; echo "$? ${PIPESTATUS[*]}"')
        self.assertEqual(r.stdout, b"0 1\n")

    def test_interrupted_paste_never_submits_its_tail(self):
        for key in (b"\x03", b"\x1c"):
            for split in (False, True):
                for trap in (False, True):
                    with self.subTest(key=key, split=split, trap=trap):
                        fd = self.terminal_session(editing=True)
                        if trap:
                            os.write(fd, b"trap 'echo signal\"\"SEEN' INT QUIT\r")
                            self.read_until(fd, b"\x1b[?2004h")
                        opener = b"\x1b[200~echo prefix"
                        if split:
                            os.write(fd, opener)
                            self.read_until(fd, b"prefix")
                            opener = b""
                        os.write(fd, opener + key + b"touch ran\r\x1b[20")
                        self.read_until(fd, b"Paste canceled")
                        time.sleep(.05)
                        os.write(fd, b"1~")
                        if trap:
                            self.read_until(fd, b"signalSEEN\r\n")
                        os.write(fd, b"echo new''LINE\r")
                        self.read_until(fd, b"newLINE\r\n")
                        self.assertFalse((self.cwd / "ran").exists())

    def test_interrupted_paste_allows_second_cancel(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"\x1b[200~echo prefix\x03touch ran\r")
        self.read_until(fd, b"Paste canceled")
        os.write(fd, b"\x03")
        self.read_until(fd, PROMPT)
        os.write(fd, b"echo new''LINE\r")
        self.read_until(fd, b"newLINE\r\n")
        self.assertFalse((self.cwd / "ran").exists())

    def test_paste_signal_at_decoder_boundaries(self):
        for split in (1, 2, 3, 4, 5):
            with self.subTest(split=split):
                fd = self.terminal_session(editing=True)
                marker = b"\x1b[200~"
                os.write(fd, marker[:split] + b"\x03")
                if split == 3:
                    time.sleep(.1)
                os.write(fd, marker[split:] + b"touch ran\r\x1b[201~")
                self.read_until(fd, b"Paste canceled")
                os.write(fd, b"echo ok''NEXT\r")
                self.read_until(fd, b"okNEXT\r\n")
                self.assertFalse((self.cwd / "ran").exists())
        for key in (b"\x03", b"\x1c"):
            with self.subTest(key=key):
                fd = self.terminal_session(editing=True)
                os.write(fd, b"trap 'echo signal\"\"SEEN' INT QUIT\r")
                self.read_until(fd, b"\x1b[?2004h")
                os.write(fd, b"\x1b[200~\x03" + key + b"echo ok''NEXT\r")
                self.read_until(fd, b"okNEXT\r\n")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"\x1b[200~echo HI\x1b[201~\x03\recho ok''NEXT\r")
        self.assertNotIn(b"\nHI\r\n", self.read_until(fd, b"okNEXT\r\n"))

    def test_paste_interrupt_inside_terminator_delivers_one_trap(self):
        for key, expected in ((b"\x03", b"intSEEN"), (b"\x1c", b"quitSEEN")):
            fd = self.terminal_session(editing=True)
            os.write(fd, b"trap 'echo int\"\"SEEN' INT; trap 'echo quit\"\"SEEN' QUIT\r")
            self.read_until(fd, b"\x1b[?2004h")
            os.write(fd, b"\x1b[200~echo bad\x1b[2" + key + b"01~echo ok''NEXT\r")
            output = self.read_until(fd, b"okNEXT\r\n")
            self.assertEqual(output.count(b"SEEN\r\n"), 1, output)
            self.assertIn(expected, output)

    def test_paste_cancel_before_trap_read(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"trap 'read v; echo caught=$v' INT\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"\x1b[200~abc\x03touch ran\r\x1b[201~DATA\n")
        self.read_until(fd, b"caught=DATA\r\n")
        self.assertFalse((self.cwd / "ran").exists())

    def test_paste_interrupt_during_edited_read(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"v=old; read -e -p 'typed'INPUT v; echo still''RUNNING\r")
        self.read_until(fd, b"typedINPUT")
        os.write(fd, b"\x1b[200~abc\x03touch ran\r\x1b[201~")
        self.assertNotIn(b"stillRUNNING", self.read_until(fd, PROMPT))
        os.write(fd, b'echo "status=$? value=$v"\r')
        self.read_until(fd, b"status=130 value=old\r\n")
        self.assertFalse((self.cwd / "ran").exists())

    def test_canceled_paste_then_terminal_reader(self):
        for command in (b"read -e v", b"read v", b"v=$(head -n1)"):
            with self.subTest(command=command):
                fd = self.terminal_session(editing=True)
                os.write(fd, b"\x1b[200~a\x03touch ran\r\x1b[201~")
                self.read_until(fd, b"Paste canceled")
                os.write(fd, command + b"; echo got=$v\rDATA\n")
                self.read_until(fd, b"got=DATA\r\n")
                self.assertFalse((self.cwd / "ran").exists())

    def test_pasted_exit_130_and_interrupt(self):
        for shell in (BASH, TONARI):
            fd = self.terminal_session(editing=True, shell=shell)
            os.write(fd, b"\x1b[200~/bin/sh -c 'exit 130'\necho paste''STATUS=$?\x1b[201~\r")
            self.read_until(fd, b"pasteSTATUS=130\r\n")
        for setup, pipe in ((b"", b""), (b"trap : INT; ", b""), (b"trap : INT; ", b" | cat")):
            with self.subTest(setup=setup, pipe=pipe):
                fd = self.terminal_session(editing=True)
                job = b"/bin/sh -c 'echo job\"\"READY; exec sleep 5'"
                os.write(fd, b"\x1b[200~" + setup + job + pipe + b"\necho bad > ran\x1b[201~\r")
                self.read_until(fd, b"jobREADY\r\n")
                os.write(fd, b"\x03")
                self.read_until(fd, PROMPT)
                os.write(fd, b"echo next''STATUS=$?\r")
                self.read_until(fd, b"nextSTATUS=130\r\n")
                self.assertFalse((self.cwd / "ran").exists())
                # A trapped interrupt must not cancel the next independent paste.
                os.write(fd, b"\x1b[200~/bin/sh -c 'exit 130'\necho fresh''STATUS=$?\x1b[201~\r")
                self.read_until(fd, b"freshSTATUS=130\r\n")

    def test_interactive_parse_failure_updates_pipeline(self):
        for shell in (BASH, TONARI):
            fd = self.terminal_session(shell=shell)
            os.write(fd, b'true | false\nif true; then\n)\necho "syntax=$? ${PIPESTATUS[*]}"\n')
            self.read_until(fd, b"syntax=2 2\r\n")

    def test_indirection_through_a_declared_variable_without_a_value(self):
        source = """f() { local l; echo "[${!l-noref}][${!l:+set}][${!l}]"; }; f
declare -x b; echo "[${!b-noref}]"
c[2]=x; echo "[${!c:-noref}][${!c[1]-none}]"
(unset nx; echo "[${!nx-noref}]") 2>/dev/null; echo "unset=$?"
"""
        expected = b"[noref][][]\n[noref]\n[noref][none]\nunset=1\n"
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                self.assertEqual(self.command(shell, source).stdout, expected)

    def test_current_shell_substitution_leaves_the_condition_with_inherit_errexit(self):
        source = "if x=${ false; echo cont; }; then echo \"then [$x]\"; fi; echo end"
        for shell in (BASH, TONARI) if bash_version() >= (5, 3) else (TONARI,):
            with self.subTest(shell=shell):
                proc = self.command(shell, "set -e; shopt -s inherit_errexit\n" + source)
                self.assertEqual((proc.stdout, proc.returncode), (b"", 1))
                for prefix in ("set -e\n", "shopt -s inherit_errexit\n"):
                    proc = self.command(shell, prefix + source)
                    self.assertEqual((proc.stdout, proc.returncode), (b"then [cont]\nend\n", 0))
                # So does a body that is a lone printf, inside || as well.
                body = "set -e; shopt -s inherit_errexit; x=${ printf %d x; } || echo or; echo end"
                self.assertEqual(self.command(shell, body).stdout, b"")

    def test_modified_list_joins_like_the_plain_list(self):
        source = """a=(x1 y2); set -- x1 y2
IFS=; z="${a[@]:0}"; echo "[$z]"; z="${a[@]#x}"; echo "[$z]"; z="${a[*]:0}"; echo "[$z]"
IFS=:; z="${a[@]:0}"; echo "[$z]"
case "${@:1}" in *' '*) echo space;; *:*) echo colon;; esac
case "${a[*]#x}" in *' '*) echo space;; *:*) echo colon;; esac
[[ "${a[@]#x}" == '1 y2' ]] && echo space || echo other
[[ ${a[@]#x} == '1 y2' ]] && echo space || echo other
cat <<E
${a[@]#x} ${@:1}
E
[[ "${@:1}" == "${@:1}" && 'x1 y2' == "${@:1}" && 'x1 y2' =~ "${@:1}" ]] && echo both
[[ "${u:-${@:1}}" == 'x1 y2' ]] && echo nested
"""
        expected = b"[x1 y2]\n[1 y2]\n[x1y2]\n[x1:y2]\nspace\ncolon\nspace\nspace\n1 y2 x1 y2\nboth\nnested\n"
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                self.assertEqual(self.command(shell, source).stdout, expected)

    def test_prompt_directory_is_trimmed_before_control_characters_are_shown(self):
        source = """HOME=$PWD; mkdir -p $'a\\eb/c/d' $'t\\tb/x' long/er/path/here; p='\\w|\\W'
for d in $'a\\eb/c/d' $'t\\tb/x' long/er/path/here; do
    cd "$HOME/$d"; for t in 0 2; do PROMPT_DIRTRIM=$t; echo "${p@P}" | od -An -c | tr -s ' \\n' ' '; echo; done
done"""
        results = [self.command(shell, source).stdout for shell in (BASH, TONARI)]
        self.assertEqual(results[0], results[1])
        self.assertIn(b"~ / a ^ [ b / c / d | d", results[1])
        self.assertIn(b"~ / . . . / p a t h / h e r e", results[1])

    def test_history_rewrite_drops_group_and_other_access(self):
        (self.cwd / "h").write_text("old\n")
        (self.cwd / "h").chmod(0o644)
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                (self.cwd / "h").chmod(0o644)
                self.command(shell, "umask 0; set -o history; HISTFILE=$PWD/h; history -s a; history -w")
                self.assertEqual((self.cwd / "h").stat().st_mode & 0o777, 0o600)

    def test_writer_racing_a_constant_pipeline_stage(self):
        # The writer can finish before the reader exits, or receive SIGPIPE.
        for shell in (BASH, TONARI):
            source = """set -o pipefail
for stage in true false 'exit 7'; do
    (echo a) | $stage
    printf '%s/%s/%s\\n' "$?" "${PIPESTATUS[@]}"
done"""
            proc = self.command(shell, source)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            rows = proc.stdout.splitlines()
            self.assertEqual(len(rows), 3)
            for row, last in zip(rows, (0, 1, 7)):
                status, writer, reader = map(int, row.split(b'/'))
                self.assertIn(writer, (0, 141))
                self.assertEqual((status, reader), (last or writer, last))

    def test_unresolved_namerefs_and_indirect_assignment(self):
        # An inherited variable leaves a tombstone after unset.
        for shell in self.shells_for((5, 2)):
            for setup, name in (("unset HOME", "HOME"), ("declare -n ref=absent", "ref"),
                                ("declare -n ref", "ref"), ("declare -n ref=end; declare -n end", "ref")):
                p = self.command(shell, setup + '; echo "${!' + name + '[1]-missing}"')
                self.assertNotEqual(p.returncode, 0)
                self.assertEqual(p.stdout, b"")
                self.assertIn(b"invalid indirect expansion", p.stderr)
            p = self.command(shell, """a=(x)
( echo "${!a[2]:=$(echo operand >&2; echo y)}" )
echo "$?" """)
            self.assertEqual((p.returncode, p.stdout), (0, b"1\n"))
            self.assertTrue(p.stderr.startswith(b"operand\n"), p.stderr)
            self.assertIn(b"invalid indirect expansion", p.stderr)

        finite = "; ".join(f"declare -n r{i}=r{i+1}" for i in range(40))
        for setup, operand, variable in [(finite, "r0", "r0"),
                                         ("declare -n ref='arr[1]'", "ref[0]", "ref")]:
            p = self.command(TONARI, f"{setup}; unset '{operand}'; echo $?; declare -p {variable}")
            self.assertEqual(p.returncode, 0, p.stderr)
            self.assertTrue(p.stdout.startswith(b"1\ndeclare -n "), p.stdout)

    def test_descriptor_name_after_duplicate_operator(self):
        for shell in self.shells_for((5, 2)):
            for operator in (">&", "<&"):
                p = self.command(shell, f"echo before {operator}{{fd}}>out")
                self.assertEqual(p.returncode, 2, (shell, p))
                self.assertFalse((self.cwd / "out").exists())

    def test_reserved_word_after_and_or_in_an_open_line_is_reported_at_once(self):
        for shell in (BASH, TONARI):
            for opener, line in ((b"(", b"echo x && done"), (b"(", b'echo "x" && && echo y'), (b"echo a \\", b"&& done")):
                with self.subTest(shell=shell, line=line):
                    fd = self.terminal_session(shell=shell)
                    os.write(fd, opener + b"\r")
                    os.write(fd, line + b"\r")
                    # A deferred error would read this line as part of the open command.
                    os.write(fd, b"echo after''ok\r")
                    self.read_until(fd, b"afterok\r\n")

    def test_array_assignment_traces_its_own_source_in_traps(self):
        source = """PS4='+ '; trap 'a=(d e)' EXIT; set -x; echo before"""
        for shell in (BASH, TONARI):
            result = self.command(shell, source)
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, b"before\n", b"+ echo before\n+ a=(d e)\n"))

    def test_background_array_assignment_keeps_simple_command_semantics(self):
        for shell in self.shells_for(5):
            source = """n=0
trap '[[ $BASH_COMMAND == a=* ]] && n=$((n+1))' DEBUG
a=(one) & wait "$!"
printf '%s\\n' "$n"
set -u
a=("$missing") & wait "$!"
echo "$?" """
            result = self.command(shell, source)
            self.assertEqual((result.stdout, result.returncode), (b"1\n127\n", 0), result.stderr)

    def test_interrupt_keeps_captured_array_value(self):
        for shell in self.shells_for(5):
            for operator, expected in ((b"=", b"<130:captured>"), (b"+=", b"<130:old captured>")):
                with self.subTest(shell=shell, operator=operator):
                    fd = self.terminal_session(shell=shell)
                    os.write(fd, b"a=(old); a" + operator +
                             b"""("$(printf captured; /bin/sh -c 'printf mark%s ready >&2; exec /bin/sleep 10')")\n""")
                    self.read_until(fd, b"markready")
                    os.write(fd, b"\x03")
                    self.read_until(fd, PROMPT)
                    os.write(fd, b"""printf '<%s:%s>\\n' "$?" "${a[*]}"\n""")
                    self.assertIn(expected, self.read_until(fd, PROMPT))

    def test_stored_array_words_and_case_terminators(self):
        source = r'''
k=6
fill() { target=(first "$1" [$k]="$1" paired end); }
fill 'a b'
printf 'indexed'; printf '<%s>' "${!target[@]}" "${target[@]}"; echo
unset target
declare -A target
fill 'a b'
printf 'pairs<%s><%s><%s>/<%s>\n' "${target[first]}" "${target['[6]=a b']}" "${target[end]+present}" "${#target[@]}"
endings() {
    case $1 in start) v="$2";& never) a[2]=$v;;& start) v=$(printf yes; exit 7);; esac
    printf '<%s>/<%s>/<%s>\n' "$?" "${a[2]}" "$v"
}
endings start 'x y'; endings start ''
single() { one=("$@"); printf '<%s>' "${#one[@]}" "${one[@]}"; echo; }
single; single '' 'a b'
'''
        self.compare(source, 0, b"""indexed<0><1><6><7><8><first><a b><a b><paired><end>
pairs<a b><paired><present>/<3>
<7>/<x y>/<yes>
<7>/<>/<yes>
<0>
<2><><a b>
""", minimum=(5, 1))

    def test_stored_parameter_words_keep_quoting_and_read_current_values(self):
        source = r'''
f() {
    local IFS=:
    local -a one=("$v") many=($v)
    if [[ $1 == yes ]]; then
        printf '<%s>' "$v" $v "${one[@]}" "${many[@]}" "$v!" "=$v"
    elif [[ -n $v ]]; then
        printf 'other=<%s>' "$v"
    fi
    echo
}
v=a:b; f yes
v=c; f no
v=; f yes
'''
        for shell in self.shells_for(4):
            result = self.command(shell, source)
            self.assertEqual((result.stdout, result.stderr, result.returncode),
                             (b"<a:b><a><b><a:b><a><b><a:b!><=a:b>\nother=<c>\n<><><!><=>\n", b"", 0))

    def test_script_image_inherits_hash_and_depth(self):
        script = self.cwd / "plain"
        script.write_text('bound "$BASH_SUBSHELL/$1"; exit 29\n')
        script.chmod(0o755)
        for sh in self.shells_for(5):
            for source, depth in [
                ("./plain arg", 0), ("./plain arg </dev/null", 0),
                ("(./plain arg 2>&1)", 1), ('v=$(./plain arg); r=$?; echo "$v"; exit "$r"', 1),
                ('./plain arg >out & wait "$!"; r=$?; cat out; exit "$r"', 1),
                ('coproc C { read -r line; }; p=$C_PID; ./plain arg; r=$?; '
                 'echo done >&"${C[1]}"; wait "$p"; exit "$r"', 0),
                ("exec -c ./plain arg", 0),
            ]:
                with self.subTest(sh=sh, source=source):
                    p = self.command(sh, "hash -p /bin/echo bound; hash -p /bin/echo ''; " + source)
                    self.assertEqual((p.returncode, p.stdout, p.stderr), (29, f"{depth}/arg\n".encode(), b""))

    def test_empty_executable_skips_startup_hook(self):
        (self.cwd / "hook").write_text("exit 23\n")
        for sh in self.shells_for(5):
            for data, expected in [(b"", 0), (b"\n", 23)]:
                path = self.cwd / "plain"
                path.write_bytes(data)
                path.chmod(0o755)
                for source in ["./plain", "./plain 2>&1", 'v=$(./plain)', "exec ./plain"]:
                    with self.subTest(sh=sh, data=data, source=source):
                        p = self.command(sh, "export BASH_ENV=$PWD/hook; " + source)
                        self.assertEqual((p.returncode, p.stdout), (expected, b""))
                        if sh != BASH or source != "exec ./plain" or data:
                            self.assertEqual(p.stderr, b"")

    def test_exec_search_and_failure_status(self):
        (self.cwd / "bin").mkdir()
        (self.cwd / "bin" / "p").write_text("unexecutable")
        p = self.cwd / "p"
        p.write_text("echo from-local\n")
        p.chmod(0o755)
        for sh in self.shells_for(5):
            for source, status in [("PATH=bin; exec p", 126), ("PATH=bin; p", 126),
                                   ("exec bin", 126), ("exec .", 126), ("exec ./p/no", 126),
                                   ("exec ./gone", 127), ("exec gone", 127)]:
                with self.subTest(sh=sh, source=source):
                    result = self.command(sh, source)
                    self.assertEqual((result.returncode, result.stdout), (status, b""))
                    self.assertTrue(result.stderr)
            result = self.command(sh, "PATH=bin:.; exec p")
            self.assertEqual((result.returncode, result.stdout), (0, b"from-local\n"))

    def test_repeated_decimal_assignments_and_steps(self):
        self.compare("""declare -i n=1; v=abc
for i in 1 2 3; do n=$((n+2)); n+=${#v}; done
echo "$n"; declare +i n; n+=$((4)); echo "$n"
for n in 0 -1 010 '1+2' 9223372036854775807; do
    ((++n)); echo "$?:$n"; ((n--)); echo "$?:$n"
done""", 0, b"16\n164\n0:1\n0:0\n1:0\n1:-1\n0:9\n0:8\n0:4\n0:3\n"
              b"0:-9223372036854775808\n0:9223372036854775807\n")
        self.compare("""for x in 2 -4 010 '2+3' '2*3'; do
    n=$(($x+1)); echo "$n:$(( $x * 2 )):$(($x*2))"
done
for ((i=010;i<12;i++)); do echo "$i"; done
for ((i=3;i>0;--i)); do echo "$i"; done""",
                     0, b"3:4:4\n-3:-8:-8\n9:16:16\n6:8:8\n7:12:12\n8\n9\n10\n11\n3\n2\n1\n")

    def test_decimal_steps_observe_live_pipeline_status(self):
        self.compare("""unset PIPESTATUS; PIPESTATUS=7; n=0
for i in 1 2 3 4; do
    false | true; n=$(($PIPESTATUS+1)); echo "$n"
    false; ((--PIPESTATUS)); echo $?
    false; : $(($PIPESTATUS+1)); echo "$_"
done""", 0, b"2\n1\n2\n" * 4)

    def test_prepared_read_keeps_signal_and_temporary_ifs(self):
        (self.cwd / "rows").write_text("1:a\n2:b\n3:c\n4:d\n5:e")
        self.compare(r"""
IFS=,
trap 'IFS=+' USR1
while IFS=: read -r k v; do
    if [[ $k == 3 ]]; then kill -USR1 "$$"; fi
    echo "$k$IFS$v"
done < rows
echo "$k$IFS$v"
""", 0, b"1,a\n2,b\n3+c\n4+d\n5+e\n")

    def test_capture_predicates_see_the_pipe(self):
        (self.cwd / "alias").symlink_to("/dev/fd/1")
        self.compare(r"""
echo "$(test -f alias && echo file || echo other)" > out
cat out
cd /dev
exec 3>&1 1>&-
v=$([ -e fd/1 ] && echo yes || echo no)
echo "$v" >&3
""", 0, b"other\nyes\n")

    def test_capture_direct_entries(self):
        (self.cwd / "data").write_bytes(b"x")
        (self.cwd / "symlink").symlink_to("data")
        self.compare(r"""
echo "$(test -d . && [ -f data ] && test -s data && echo ok)"
echo "$(test -L symlink && test -f symlink && echo linked)"
echo "$(test -e missing && echo bad || echo absent)"
""", 0, b"ok\nlinked\nabsent\n")

    def test_isolated_pwd_list(self):
        self.compare(r"""
a=outer
dir=$(pwd -P)
out=$(a=inner; echo "$a"; pwd -P && pwd -L)
test "$out" = "inner
$dir
$PWD" && echo "$a"
out=$(pwd; echo "$BASH_SUBSHELL")
test "$out" = "$PWD
1" && echo once
pwd() { echo custom; }
echo "$(echo first; pwd)"
""", 0, b"outer\nonce\nfirst\ncustom\n")

    def test_joined_loop_fields(self):
        self.compare(r"""
dir='a *'; file=old
for i in 1 2 3 4 5 6; do
    printf '<%s>' "$dir/$i" "$i" "$i" "$i" "$i" "$i" "$i" "$i" "$file" end
    case $i in
        3) unset file ;;
        4) file='?' ;;
        5) file=(new other) ;;
    esac
done""", 0, b"".join(f"<a */{i}>".encode() + f"<{i}>".encode() * 7 + f"<{v}><end>".encode()
                     for i, v in enumerate(("old", "old", "old", "", "?", "new"), 1)))

    def test_repetition_distinguishes_ambiguous_edges(self):
        self.compare(r"""
shopt -s extglob
v=abcabc
echo "${v#+(ab|c)}:${v##+(ab|c)}:${v%+(ab|c)}:${v%%+(ab|c)}"
v=ab
echo "${v#+(a|ab)}:${v##+(a|ab)}:${v%+(b|ab)}:${v%%+(b|ab)}"
[[ ab == +(a|ab) && ab == +(b|ab) ]] && echo overlap
[[ a == +(ab|c) ]] || echo partial
[[ abcdab == +(ab|c)*+(ab|c) ]] && echo gap
[[ ab == +(ab|c)*+(ab|c) ]] || echo short
[[ 日本a日本 == +(日本|a) ]] && echo wide
[[ '' == +(|x) ]] && echo nullable
""", 0, b"cabc::abcab:\nb::a:\noverlap\npartial\ngap\nshort\nwide\nnullable\n", minimum=5)

    def test_long_repeated_literal_trims_and_replacements(self):
        self.compare(r"""
shopt -s extglob
printf -v x '%0300d' 0
v=${x}c00
echo "${v/%+(00|11)/<&>}" "${v%%+(0|10)}" "${v/%+(0|10)/X}"
echo "${v/%*(11|22)/X}" "${v//+(00|11)c/Y}"
v=${x}あ日本あ
echo "${v/%+(日本|あ)/Z}" "${v%%+(本|日本|あ)}"
""", 0, b"0" * 300 + b"c<00> " + b"0" * 300 + b"c " + b"0" * 300 + b"cX\n"
         + b"0" * 300 + b"c00X Y00\n" + b"0" * 300 + b"Z " + b"0" * 300 + b"\n",
                     minimum=(5, 3))

    def test_long_prepared_last_argument_is_refreshed(self):
        self.compare(r"""
printf -v v '%08192d' 0
a=("${v}A" "${v}B" '' 'a *')
for ((i=0;i<4;i++)); do
    : unused "${a[i]}"
    printf '%s:%s\n' "${#_}" "${_: -1}"
done
for ((i=0;i<2;i++)); do
    : "$v"
    echo "${#_}"
    v=small
done
""", 0, b"8193:A\n8193:B\n0:\n3:*\n8192\n5\n", minimum=5)

    def test_long_indexed_array_values_keep_independent_storage(self):
        self.compare(r"""
printf -v x '%04096d' 0
b=("$x" "${x}b")
a=(one two)
for ((i=0;i<4;i++)); do a[i%2]=${b[i%2]}; done
a[90000]=${a[1]}
a[1]=new
echo "${#a[0]}:${a[1]}:${#a[90000]}:${a[90000]: -1}"
""", 0, b"4096:new:4097:b\n", minimum=5)

    def test_extglob_star_has_room_for_both_edges(self):
        self.compare(r"""
for v in ab abcd abZZcd cdab a abcdx; do
    [[ $v == +(ab|cd)*+(ab|cd) ]] && echo "both:$v"
    [[ $v == +(ab|cd)*ab ]] && echo "end:$v"
    [[ $v == ab*+(cd) ]] && echo "tail:$v"
done
[[ '' == *(ab)**(cd) ]] && echo empty
[[ 3 == +([0-9])*+([0-9]) ]] || echo short
[[ 3xx5 == +([0-9])*+([0-9]) ]] && echo digits
""", 0, b"both:abcd\ntail:abcd\nboth:abZZcd\ntail:abZZcd\nboth:cdab\nend:cdab\n"
              b"empty\nshort\ndigits\n", minimum=5)

    def test_repetition_before_wildcards(self):
        self.compare(r"""
for v in abcd3 ab3 cd4 abcd 3; do
    [[ $v == +(ab|cd)[0-9] ]] && echo "+$v"
    [[ $v == *(ab|cd)? ]] && echo "*$v"
done
for v in a aaa aaaz xaaz z azzz; do
    [[ $v == +(??*z|a) ]] && echo "$v"
done
shopt -s extglob
v=abcdabcdabcdab9tail
echo "${v#+(ab|cd)[0-9]}"
""", 0, b"+abcd3\n*abcd3\n+ab3\n*ab3\n+cd4\n*cd4\n*3\na\naaa\naaaz\nxaaz\nazzz\ntail\n", minimum=5)

    def test_isolated_builtin_lists(self):
        self.compare(r"""
v=outer
(v=ok; test -n "$v" && [ -d . ]) && echo "$v"
out=$(v=one; b=two; v=three; printf '%s/' "$v" "$b"; false && echo bad || echo ok)
echo "$out:$v:${b-unset}"
(test -f missing && echo bad || exit 7)
echo "$?"
echo "$(false && echo skipped || true && echo yes)"
echo "$(test -d . && echo present || echo missing)"
echo "$(v=child; echo "$v"; echo "$BASH_SUBSHELL"):$v"
test() { echo override; }
(test -f missing)
""", 0, b"outer\nthree/two/ok:outer:unset\n7\nyes\npresent\nchild\n1:outer\noverride\n")
        self.compare("set -e; (test -f missing; echo bad); echo bad", 1, b"")
        self.compare("set -e; (false && echo bad; true); echo ok", 0, b"ok\n")

    def test_status_subshell_observes_errexit_and_traps(self):
        self.compare("set -e; trap ':' TERM; v=old; (v=new; true); echo \"$v\"; "
                     "(false; true); echo bad", 1, b"old\n")
        self.compare("set -e; trap ':' TERM; if (false; true); then echo ok; fi; "
                     "(false) || echo $?", 0, b"ok\n1\n")
        for shell in self.shells_for(5):
            for script, expected in [
                ("n=0; trap '((++n))' CHLD; (true); echo \"$n\"", b"1\n"),
                ("set -ET; trap 'echo caught:$?:$BASH_SUBSHELL' ERR; (false); echo after",
                 b"caught:1:1\ncaught:1:0\nafter\n"),
            ]:
                result = self.command(shell, script)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_loop_argument_transformations(self):
        self.compare(r"""
root='dir name/'
mode=
for i in 1 2 3 4 5; do
    file="dir/x$i"
    printf '<%s|%s|%s|%s>' "${root%/}" "${file##*/}" "${file:4:1}" "${mode:-auto}"
    if (( i == 3 )); then root=/; mode='*'; fi
    if (( i == 4 )); then unset root mode; fi
done""", 0, b"<dir name|x1|x|auto><dir name|x2|x|auto><dir name|x3|x|auto>"
              b"<|x4|x|*><|x5|x|auto>")
        self.compare(r"""
a=first/; b=second/; declare -n ref=a
for i in 1 2 3 4 5; do
    printf '<%s>' "${ref%/}"
    if ((i==3)); then declare -n ref=b; fi
    if ((i==4)); then printf() { echo "fn:$1:$2"; }; fi
done""", 0, b"<first><first><first><second>fn:<%s>:second\n", minimum=5)
        self.compare(r"""
printf -v v '%0300d' 1
for i in 1 2 3 4 5; do
    : "$i" $v end
    echo "$_"
    if ((i==3)); then v="$v x"; fi
    if ((i==4)); then v=''; fi
done""", 0, b"end\n" * 5)

    def test_loop_quoted_trim_does_not_consult_indirect_ifs(self):
        self.compare(r"""
a=(: :)
declare -n IFS='a[RANDOM%2]'
v=ok
RANDOM=12
expected=$RANDOM
RANDOM=12
for i in 1 2 3 4; do printf '%s' "${v%k}"; done
[[ $RANDOM == "$expected" ]] && echo ok
""", 0, b"oooook\n", minimum=5)

    def test_lookup_repeated_path_entries_and_new_executable(self):
        (self.cwd / "first").mkdir()
        (self.cwd / "second").mkdir()
        (self.cwd / "second/tool").touch(mode=0o755)
        self.compare("""
/bin/rm -f first/tool
PATH=first:first:second:second
command -v tool
type -ap tool
: >first/tool
/bin/chmod +x first/tool
command -v tool
""", 0, b"second/tool\nsecond/tool\nsecond/tool\nfirst/tool\n")

    def test_loop_long_argument_rechecks_field_splitting(self):
        self.compare(r"""
printf -v v '%0300d' 1
v=$v:x
for i in 1 2 3 4 5 6; do
    printf '<%s>' $v end
    if ((i == 3)); then IFS=:; fi
    if ((i == 4)); then unset IFS; fi
    if ((i == 5)); then v="${v%:x} y"; fi
done
""", 0, (b"<" + b"0" * 299 + b"1:x><end>") * 3
        + b"<" + b"0" * 299 + b"1><x><end>"
        + b"<" + b"0" * 299 + b"1:x><end>"
        + b"<" + b"0" * 299 + b"1><y><end>")

    def test_extglob_fixed_literal_runs(self):
        self.compare(r"""
shopt -s extglob
for v in '' ab cdabcd abcda; do
    [[ $v == +(ab|cd) ]] && echo "+$v"
    [[ $v == *(ab|cd)ab ]] && echo "tail:$v"
    echo "${v%+(ab|cd)}:${v%%+(ab|cd)}:${v%%*(ab|cd)}"
done
v=xx雪花雪
echo "${v%+(雪|花)}:${v%%+(雪|花)}"
[[ ababc == +(a|ab)c ]] && echo overlap
touch .aa abab cdab other
echo +(.aa|abc) +(ab|cd)
""", 0, ("::\n+ab\ntail:ab\n::\n+cdabcd\ncdab::\nabcda:abcda:abcda\n"
         "xx雪花:xx\noverlap\n.aa abab cdab\n").encode(), minimum=5)

    def test_signal_changes_prepared_loop_arguments(self):
        for action in ["kill -USR1 \"$$\"", "trap 'x=new' DEBUG"]:
            self.compare("""trap 'x=new' USR1; x=old
for i in 1 2 3 4 5; do
    printf '<%s>' "$x"
    if ((i==3)); then """ + action + """; fi
done""", 0, b"<old><old><old><new><new>")
        self.compare(r"""trap : TERM
for i in 1 2 3 4 5; do
    echo "$i"
    if ((i==3)); then echo(){ printf 'f%s\n' "$1"; }; fi
done""", 0, b"1\n2\n3\nf4\nf5\n")

    def test_background_parentheses_and_replaced_pid(self):
        for sh in self.shells_for(5):
            for depth, intervenes, command in [
                (1, False, '(printf "%s %s" "$BASHPID" "$BASH_SUBSHELL" >out)'),
                (3, False, '( ( (printf "%s %s" "$BASHPID" "$BASH_SUBSHELL" >out) ) )'),
                (2, True, '(:; (printf "%s %s" "$BASHPID" "$BASH_SUBSHELL" >out))'),
            ]:
                p = self.command(sh, command + ' & pid=$!; wait "$pid"; read id depth <out; '
                                 '[[ $pid = "$id" ]]; echo "$?/$depth"')
                self.assertEqual((p.returncode, p.stdout), (0, f"{int(intervenes)}/{depth}\n".encode()))
            for src in ["trap '' CHLD; X=1 /bin/sh -c 'echo $$' >out", "(/bin/sh -c 'echo $$') >out"]:
                p = self.command(sh, src + ' & pid=$!; wait "$pid"; read id <out; [[ $pid = "$id" ]]')
                self.assertEqual((p.returncode, p.stderr), (0, b""))

    def test_temporary_pipe_redirect_waits_for_eof(self):
        for sh in self.shells_for(5):
            for close in ('exec {r}>&-', 'eval "exec $r>&-"'):
                with self.subTest(sh=sh, close=close):
                    source = ('f(){ ' + close + '; }; g(){ r=${1##*/}; eval "f $r>out"; }; '
                              'g >(cat); wait "$!"; echo done')
                    result = self.command(sh, source)
                    self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"done\n", b""))

    def test_temporary_pipe_redirect_survives_coproc_exit(self):
        # Bash 5.3 closes the redirected file, then restores a stale pipe.
        for end in ('r', 'w'):
            for extra in ('', '{temp}>scratch '):
                with self.subTest(end=end, extra=extra):
                    source = ('f(){ echo done >&$dup; wait "$p"; echo hello >&$dest; }; '
                              'coproc C { read line; }; w=${C[1]}; r=${C[0]}; p=$C_PID; '
                              'exec {dup}>&$w; dest=$' + end + '; eval "f ' + extra + '$dest>out"; '
                              'test -e /dev/fd/$dest && echo leaked; cat out')
                    result = self.command(TONARI, source)
                    self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"hello\n", b""))

    def test_temporary_pipe_redirect_failed_reservation_retires_owner(self):
        # Bash 5.3 also closes the new process substitution when X exits.
        for command in (":", "exec"):
            with self.subTest(command=command):
                source = ('coproc X { read a; }; n=${X[0]}; w=${X[1]}; limit=$(ulimit -Sn); '
                          'ulimit -Sn 3; eval "' + command + ' $n<&-"; rc=$?; ulimit -Sn "$limit"; '
                          'f(){ echo go >&$w; wait "$X_PID"; cat "$1"; }; '
                          '((rc != 0)) && f <(echo fresh)')
                result = self.command(TONARI, source)
                self.assertEqual((result.returncode, result.stdout), (0, b"fresh\n"))
                self.assertTrue(result.stderr)

        # Also cover the inverse lifetime, with the substitution leaving scope first.
        source = ('limit=$(ulimit -Sn); f(){ n=${1##*/}; ulimit -Sn 3; eval ": $n<&-"; '
                  'ulimit -Sn "$limit"; coproc X { echo fresh; read a; }; }; f <(echo old); '
                  'read -r y <&"${X[0]}"; echo "$?:$y"; echo go >&"${X[1]}"; wait')
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout), (0, b"0:fresh\n"))

    def test_temporary_pipe_redirect_reused_by_another_coprocess(self):
        source = ('coproc P { cat; }; w=${P[1]}; r=${P[0]}; '
                  '{ exec {r}<&-; coproc Q { cat; }; } {r}<&-; '
                  'eval "exec $r>/dev/null"; q=${Q[1]}; exec {q}>&-; wait "$Q_PID"; '
                  'echo test >&$r; echo $?; exec {w}>&-; wait')
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"0\n", b""))

    @unittest.skipUnless(sys.platform == "linux", "uses /proc/self/fd")
    def test_temporary_pipe_redirect_restores_close_on_exec(self):
        for sh in self.shells_for(5):
            source = ('coproc P { cat; }; w=${P[1]}; : {w}>&-; '
                      '/usr/bin/test -e /proc/self/fd/$w && echo inherited; exec {w}>&-; wait')
            result = self.command(sh, source)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"", b""))

    def test_redirect_reservation_reuses_open_slot(self):
        for redirects in (">out 4>&-", ">out 4>&1", "4>&- >out", ">out 4>&-" + " 6>&-" * 16):
            self.compare(f'ulimit -n 5; echo ok {redirects}; echo "$?"', 0, b"0\n")
            self.assertEqual((self.cwd / "out").read_bytes(), b"ok\n")

    def test_redirect_save_error_keeps_closed_stderr(self):
        for cmd in ("echo abc", "{ echo abc; }"):
            (self.cwd / "out").write_bytes(b"old")
            result = self.command(TONARI, f'ulimit -n 4; {cmd} 2>&- >>out; echo "$?"')
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"1\n", b""))
            self.assertEqual((self.cwd / "out").read_bytes(), b"old")

    def test_redirect_failed_move_preserves_above_limit_descriptor(self):
        for move in ("3>&7-", "3>&7 7>&-", "3>&$n 7>&-"):
            source = f"""n=7; exec 7>&1; limit=$(ulimit -Sn); ulimit -Sn 5
: {move} 2>&1; echo "$?"; ulimit -Sn "$limit"; echo kept >&7"""
            result = self.command(TONARI, source)
            self.assertEqual((result.returncode, result.stdout), (0, b"1\nkept\n"), result.stderr)
            self.assertTrue(result.stderr)
        self.compare("""exec 7>&1; limit=$(ulimit -Sn); ulimit -Sn 5
exec 7>&-; echo "$?"; ulimit -Sn "$limit"; [[ ! -e /dev/fd/7 ]]""", 0, b"0\n")

    def test_redirect_exec_closes_above_limit(self):
        setup = 'n=7; exec 7>&1; limit=$(ulimit -Sn); ulimit -Sn 5; '
        for cmd in ("exec -- 7>&-", "exec -c 7>&-", "exec -- {n}>&-", "exec 7>&- 7>&-"):
            self.compare(setup + cmd + '; echo "$?"; ulimit -Sn "$limit"; [[ ! -e /dev/fd/7 ]]',
                         0, b"0\n")
        self.compare('exec 8>&1; ' + setup + 'exec 7>&- 8>&-; echo "$?"; '
                     'ulimit -Sn "$limit"; [[ ! -e /dev/fd/7 && ! -e /dev/fd/8 ]]', 0, b"0\n")
        self.compare(setup + 'exec /bin/echo done 7>&-; echo fallback', 0, b"done\n")

    def test_redirect_exec_failed_setup_restores_above_limit(self):
        for later in ("3>&20", "3</dev/fd/20", "3</dev/fd//20", "{x}>&20", "3<missing"):
            source = f"""exec 20>&1; limit=$(ulimit -Sn); ulimit -Sn 15
exec 20>&- {later}; echo "$?"; ulimit -Sn; ulimit -Sn "$limit"
/bin/sh -c 'test -e /dev/fd/20 && echo kept'"""
            result = self.command(TONARI, source)
            self.assertEqual((result.returncode, result.stdout), (0, b"1\n15\nkept\n"), result.stderr)
            self.assertTrue(result.stderr)

    def test_redirect_exec_above_limit_close_visible_during_expansion(self):
        setup = 'exec 20>&1; ulimit -Sn 15; exec 20>&- '
        self.compare(setup + '20>&20; echo "$?"; [[ ! -e /dev/fd/20 ]]', 0, b"0\n")
        source = setup + '3>"$(echo leaked >&20; echo /dev/null)"; echo "$?"'
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout), (0, b"0\n"))
        self.assertIn(b"Bad file descriptor", result.stderr)
        reopen = setup + '20>"${ ulimit -Sn 100; echo /dev/null; }"'
        self.compare(reopen + '; echo "$?"; [[ -e /dev/fd/20 ]]', 0, b"0\n", minimum=(5, 3))
        result = self.command(TONARI, reopen + ' 3<missing; echo "$?"; echo retained >&20')
        self.assertEqual((result.returncode, result.stdout), (0, b"1\nretained\n"), result.stderr)
        self.assertTrue(result.stderr)

    def test_temporary_pipe_redirect_child_releases_duplicate(self):
        # A child waiting for EOF must not hold a private copy of fd 3.
        # The parent still needs fd 3 after the temporary redirect returns.
        source = """exec 9<>gate
exec 3> >(cat >result; echo done >&9); p=$!
echo before >&3
{ { if read -t 1 x <&9; then echo "$x"; else echo timeout; fi; } & q=$!; } REDIRECT
echo after >&3; exec 3>&-
wait "$p"; wait "$q"; cat result"""
        os.mkfifo(self.cwd / "gate")
        for redirect in ("3>&-", "3>other", "3>&1", "3>&- 4>&-"):
            with self.subTest(redirect=redirect):
                result = self.command(TONARI, source.replace("REDIRECT", redirect))
                self.assertEqual((result.returncode, result.stdout, result.stderr),
                                 (0, b"done\nbefore\nafter\n", b""))

    def test_temporary_pipe_redirect_child_releases_backup(self):
        # The background shell waits for us. A copy of the hidden writer
        # in that child would prevent cat from signaling EOF until timeout.
        source = ('coproc P { cat; echo done; }; w=${P[1]}; r=${P[0]}; '
                  '{ { while [[ ! -e stop ]]; do sleep .02; done; } & } {w}>&-; '
                  'exec {w}>&-; read -t 1 -u "$r" x; echo "$?:$x"; : >stop; wait')
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"0:done\n", b""))

    def test_anchored_question_replacements(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        for sh in self.shells_for(5):
            s = 'v=é; printf "<%s>" "${v/#??/X}" "${v/%??/X}" "${v//??/X}" "${v##??}"; '
            s += 'v=日x🌱; printf "<%s>" "${v/#?x/Y}" "${v/%x?/Z}" "${v/%?x/N}"'
            result = self.command(sh, s)
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, "<é><é><é><é><Y🌱><日Z><日x🌱>".encode(), b""))
            result = self.command(sh, 'v=éa; echo "${v/#??[a]/X}" "${v/%??[a]/X}"; '
                                      'case é in ??*) echo wrong;; *) echo ok;; esac; '
                                      'case 日 in [!é][!é][!é]) echo wrong;; *) echo ok;; esac')
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, "éa éa\nok\nok\n".encode(), b""))
            # A final unpaired backslash is literal after a question mark.
            source = ('v=$1; shift; for p; do [[ $v == $p ]]; echo "$?"; '
                      'case "$v" in $p) echo matched;; *) echo no;; esac; '
                      'printf "<%s>\\n" "${v##$p}" "${v%%$p}"; done')
            result = self.command(sh, source, "shell", "é\\", "?\\", "??\\", "??\\\\")
            expected = "0\nmatched\n<>\n<>\n" + "1\nno\n<é\\>\n<é\\>\n" * 2
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, expected.encode(), b""))
        v = "a" + "日" * 8192 + "x"
        result = self.command(TONARI, 'p=$2; echo "${1/%$p/Y}"', 'shell', v, '?' * 8191 + 'a')
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, (v + "\n").encode(), b""))

    def test_history_prefix_duplicate_rows(self):
        self.env["INPUTRC"] = "/dev/null"
        fd = self.terminal_session(editing=True)
        os.write(fd, "history -s v=東京A; history -s v=東京B; history -s v=東京A; echo rea''dy\r".encode())
        self.read_until(fd, b"ready\r\n")
        os.write(fd, "v=東京\x1b[A\x1b[A\x1b[A\r".encode())
        os.write(fd, b'printf "<%s>\\n" "$v"\r')
        self.read_until(fd, "<東京B>\r\n".encode())

    def test_substitutions_inherit_live_coprocess_endpoints(self):
        for sh in self.shells_for(5):
            for route in ['v=$(f); echo "$v"', '/bin/cat <(f)']:
                p = self.command(sh, 'coproc C { echo ready; read -r done; }; pid=$C_PID; '
                                 'f(){ read -r line <&"${C[0]}"; echo "${C_PID:+live}:$line"; }; '
                                 + route + '; echo stop >&"${C[1]}"; wait "$pid"')
                self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"live:ready\n", b""))

    def test_file_only_capture_and_child_notification(self):
        (self.cwd / "sample").write_text("text\n")
        for sh in self.shells_for(5):
            for expr, expected in [("$(<sample)", b"text/0/0"), ("$(0<sample)", b"text/0/0"),
                                   ("$(<missing)", b"/1/0"), ("$({fd}<sample)", b"/0/1"),
                                   ("$(printf text)", b"text/0/1")]:
                p = self.command(sh, "count=0; trap '((count++))' CHLD; value=" + expr +
                                 '; printf "%s/%s/%s" "$value" "$?" "$count"')
                self.assertEqual((p.returncode, p.stdout), (0, expected))

    def test_lastpipe_restores_input_after_nested_temporary_redirect(self):
        source = """shopt -s lastpipe; exec <<<outer
f() { exec <<<inner; }
n=1; echo piped | STAGE
read a; echo "$a" """
        for stage in ("f <<<temp", "{ f; } <<<temp", "f <&-", "f <<<temp 2>&$n"):
            self.compare(source.replace("STAGE", stage), 0, b"outer\n")
        # Without a temporary input redirect, Tonari keeps the permanent
        # replacement. Bash restores the pre-pipeline input in both cases.
        for shell, expected in ((TONARI, b"inner\n"), (BASH, b"outer\n")):
            result = self.command(shell, source.replace("STAGE", "f 2>/dev/null"))
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_lastpipe_terminal_signal_status_and_notification(self):
        for sh in self.shells_for(5):
            source = """shopt -s lastpipe; true | { /bin/sh -c 'kill -TERM $$'; }; echo "$?/${PIPESTATUS[*]}" """
            p = self.command(sh, source)
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"143/0 143\n", b""))
            p = self.command(sh, source + "; /bin/sh -c 'kill -TERM $$'; echo done")
            self.assertTrue(p.stderr)
        # One input unit keeps a new command-line boundary from printing the
        # saved Bash job notice before the EXIT trap is installed.
        source = ("shopt -s lastpipe; true | /bin/sh -c 'kill -TERM $$'; "
                  """printf '%s/%s\\n' "$?" "${PIPESTATUS[*]}"; echo outside >&2; """
                  "trap 'echo cleanup >&2' EXIT; :")
        p = self.command(TONARI, source)
        self.assertEqual((p.returncode, p.stdout, p.stderr),
                         (0, b"143/0 143\n", b"outside\ncleanup\n"))
        p = self.command(TONARI, """set -o pipefail; /bin/sh -c 'kill -TERM $$' | :
printf '%s/%s\\n' "$?" "${PIPESTATUS[*]}" """)
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"143/143 0\n", b""))

    def test_substitution_signal_notification_and_status(self):
        for sh in self.shells_for(5):
            p = self.command(sh, """v=$(set +o posix; /bin/sh -c 'kill -TERM $$' <<<x); echo "$?" """)
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"143\n", b""))
            p = self.command(sh, """v=$( ( /bin/sh -c 'kill -TERM $$'; echo "$?" ) ); echo "$v" """)
            self.assertEqual((p.returncode, p.stdout), (0, b"143\n"))
            self.assertTrue(p.stderr)
        p = self.command(TONARI, 'set -o posix; (exit 23) | (exit 39) & last=$!; '
                         'jobs -p >pid; read first <pid; wait "$first"; wait "$first" "$last"; echo "$?"')
        self.assertEqual((p.returncode, p.stdout), (0, b"39\n"))
        self.assertIn(b"is not a child of this shell", p.stderr)

    def test_repeated_eval_and_live_case_patterns(self):
        source = """f(){ case "$s" in "$p") echo literal;; $p) echo pattern;; *) echo miss;; esac; }
s=ab; p='[a]b'; f; p='[A]b'; f; shopt -s nocasematch; f
p='a*'; f; s='a*'; f
for x in first second; do echo "$x" >file; eval 'read -r v <file; echo "$v"'; done"""
        for sh in self.shells_for(5):
            p = self.command(sh, source)
            self.assertEqual((p.returncode, p.stdout, p.stderr),
                             (0, b"pattern\nmiss\npattern\npattern\nliteral\nfirst\nsecond\n", b""))
            p = self.command(sh, "for i in 1 2 3; do eval ': <<END'; done; echo done")
            self.assertEqual((p.returncode, p.stdout, p.stderr.count(b"warning:")), (0, b"done\n", 3))

    def test_capture_pipeline_parent_and_missing_hook(self):
        for sh in self.shells_for(5):
            for source, status, output in [
                ("""export parent=$BASHPID; x=$(printf hi | /bin/sh -c 'test "$PPID" != "$parent" && echo nested'); echo "$x" """, 0, b"nested\n"),
                *[(option + "command_not_found_handle(){ false; echo recovered; }; "
                   "set -e; x=$(" + prefix + "tonari_missing_probe); echo \"$x\"",
                   code, result)
                  for option, code, result in [("", 0, b"recovered\n"), ("shopt -s inherit_errexit; ", 1, b"")]
                  for prefix in ["", "command ", "printf hi | "]]]:
                p = self.command(sh, source)
                self.assertEqual((p.returncode, p.stdout, p.stderr), (status, output, b""), source)

    def test_pattern_edges_and_repeated_path(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        for sh in self.shells_for((5, 2)):
            source = r"""s=xabyyabz
p='?ab?'; echo "${s/$p/<&>}" "${s//$p/X}"
s=xab; echo "${s//$p/X}"
s=aaaaaa; p='?aa'; echo "${s//$p/X}"
s=猫ab犬; p='?ab?'; echo "${s//$p/X}"
for v in 猫12犬 x1y 1y xy x12yy; do
    if [[ $v == ?+([0-9])? ]]; then echo "yes $v"; else echo "no $v"; fi
done
for p in 'B*' 'b*' '?*'; do case bear in $p) echo "$p";; esac; done
shopt -s nocasematch; p='B*'; case bear in $p) echo fold;; esac"""
            p = self.command(sh, source)
            self.assertEqual((p.returncode, p.stdout, p.stderr),
                             (0, ("<xaby>yabz XX\nxab\nXX\nX\nyes 猫12犬\nyes x1y\n"
                                  "no 1y\nno xy\nno x12yy\nb*\n?*\nfold\n").encode(), b""))
            p = self.command(sh, """set +h; mkdir -p first second
/bin/rm -f first/show
echo 'echo second' >second/show; chmod +x second/show
PATH=first:first:second
show
echo 'echo first' >first/show; /bin/chmod +x first/show
show""")
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"second\nfirst\n", b""))

    def test_redirected_capture_parent_identity(self):
        (self.cwd / "input").write_text("sample")
        for sh in self.shells_for(5):
            for suffix, same in [("", 0), (" <input", 1), (' <"$PWD/input"', 1),
                                 (" <<<sample", 1), (" 2>/dev/null", 1)]:
                p = self.command(sh, "parent=$BASHPID; id=$(/bin/sh -c 'echo $PPID'" + suffix +
                                 '); [[ $parent = "$id" ]]; echo "$?"')
                self.assertEqual((p.returncode, p.stdout, p.stderr), (0, f"{same}\n".encode(), b""))

    def test_revalidated_exports_and_prefixed_commands(self):
        # BSD printenv reads one operand.
        self.compare("""
export V=one
printenv V
V=one
printenv V
X=a printenv V; X=a printenv X
V=two
X=a printenv V; X=a printenv X
printenv V
X=b printenv V; X=b printenv X
echo "$(printenv V <<<data)"
""", 0, b"one\none\none\na\ntwo\na\ntwo\ntwo\nb\ntwo\n", minimum=4)

    def test_here_capture_context(self):
        for redirect in ["<<<hi", "<<EOF\nhi\nEOF\n"]:
            self.compare('echo "${ set -n; }$(cat ' + redirect + ')"', 0, b"\n", minimum=(5, 3))
        self.compare('export LINENO\na=$(\n printenv LINENO <<<hi)\necho "$?:$a"', 0, b"0:3\n", minimum=5)
        for redirect in ['<<< "$value"', '<<EOF\n$value\nEOF\n']:
            source = ("value='a  b'; parent=$BASHPID; "
                      """result=$(/bin/sh -c 'read -r x; echo "$PPID:$x"; exit 7' """ + redirect +
                      '); status=$?; [[ ${result%%:*} = "$parent" ]]; echo "$?:$status:${result#*:}"')
            self.compare(source, 0, b"1:7:a  b\n", minimum=5)

    def test_large_here_capture(self):
        for redirect in ['<<< "$v"', '<<EOF\n$v$v\nEOF\n']:
            source = ('printf -v v "%65536s" ""; n=$(wc -c ' + redirect + '); echo "$((n))"')
            self.compare(source, 0, b"65537\n" if redirect.startswith("<<<") else b"131073\n", minimum=5)

    def test_nonfinal_wait_and_compound_negation(self):
        os.mkfifo(self.cwd / "gate")
        for initial, final, stages, expected in [
            ("+o", "-o", "(read x <gate; exit 39)", b"23/39\n"),
            ("+o", "-o", "(exit 7) | (read x <gate; exit 0)", b"23/0\n"),
            ("-o", "+o", "(exit 7) | (read x <gate; exit 0)", b"23/7\n"),
        ]:
            (self.cwd / "member").write_text("")
            source = (f'set {initial} pipefail; (echo "$BASHPID" >member; exit 23) | {stages} & last=$!; '
                      f'set {final} pipefail; '
                      'while ! read -r first <member 2>/dev/null || [[ -z $first ]]; do :; done; '
                      'wait "$first"; a=$?; echo release >gate; wait "$last"; echo "$a/$?"')
            p = self.command(TONARI, source)
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, expected, b""))
        multi = ('(exit 23) | (exit 39) & last=$!; jobs -p >pid; read first <pid; '
                 'wait "$first" "$last"; echo "$?"')
        for shell in self.shells_for(5):
            p = self.command(shell, multi)
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"39\n", b""))
        p = self.command(TONARI, 'true | true; ! { :; } <missing; echo "$?/${PIPESTATUS[*]}"')
        self.assertEqual((p.returncode, p.stdout), (0, b"0/1\n"))

    def test_fifo_transfers_with_another_child_exiting(self):
        os.mkfifo(self.cwd / "gate")
        # The peer must see the data or a genuine end-of-file. A lost
        # connection can also leave the shell waiting for a second peer.
        for source in [
            '(printf "message\\n" >gate) & peer=$!; read -r x <gate; a=$?; wait "$peer"; b=$?',
            '(read -r x <gate && printf "%s" "$x" >received) & peer=$!; '
            'printf "message\\n" >gate; a=$?; wait "$peer"; b=$?; x=$(<received)',
        ]:
            script = ('for ((i=0;i<32;i++)); do (exit 7) & other=$!; ' + source +
                      '; wait "$other"; [[ $? == 7 && $a == 0 && $b == 0 && $x == message ]] || exit 1; done')
            for setup in ("", "trap : USR1; ", "trap : EXIT; "):
                with self.subTest(source=source, setup=setup):
                    proc = self.command(TONARI, setup + script)
                    self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"", b""))

    def test_fifo_read_in_a_trap_keeps_a_previously_queued_signal(self):
        for name in ("front", "child", "gate"):
            os.mkfifo(self.cwd / name)
        script = """trap 'echo handling; read -r v <gate; echo "read:$?:$v"' USR1
trap 'echo second' USR2
(read x <child; exit 7) & p=$!
/bin/sh -c 'echo ready; read x <front'
wait "$p"; echo "job:$?" """
        with open(self.cwd / "front", "r+b", buffering=0) as front, \
             open(self.cwd / "child", "r+b", buffering=0) as child, \
             subprocess.Popen([TONARI, "-c", script], cwd=self.cwd, env=self.env,
                              stdout=subprocess.PIPE, stderr=subprocess.PIPE, start_new_session=True) as proc:
            try:
                self.assertTrue(select.select([proc.stdout], [], [], 5)[0])
                self.assertEqual(proc.stdout.readline(), b"ready\n")
                os.kill(proc.pid, signal.SIGUSR1)
                os.kill(proc.pid, signal.SIGUSR2)
                front.write(b"go\n")
                self.assertTrue(select.select([proc.stdout], [], [], 5)[0])
                self.assertEqual(proc.stdout.readline(), b"handling\n")
                # USR2 was already held for the next callback when USR1 began.
                self.assertFalse(select.select([proc.stdout], [], [], .1)[0])
                with open(self.cwd / "gate", "r+b", buffering=0) as gate:
                    gate.write(b"msg\n")
                    child.write(b"go\n")
                    self.assertEqual(proc.communicate(timeout=5), (b"read:0:msg\nsecond\njob:7\n", b""))
                self.assertEqual(proc.returncode, 0)
            finally:
                if proc.poll() is None:
                    os.killpg(proc.pid, signal.SIGKILL)

    def test_exit_cleanup_status_sources(self):
        for sh in self.shells_for(5):
            for source, expected in [
                ("f(){ trap 'return 3' EXIT; exit 17; }; f", 3),
                ("f(){ return 3; }; trap f EXIT; exit 17", 17),
                ("""set -u; trap 'echo "$missing"; echo late' EXIT; exit 17""", 17),
                ("set -e; trap 'false; echo late' EXIT; exit 17", 1),
            ]:
                p = self.command(sh, source)
                self.assertEqual((p.returncode, p.stdout), (expected, b""))
            p = self.command(sh, """trap 'echo "$?"' EXIT; false; kill -TERM "$BASHPID" """)
            self.assertEqual((p.returncode, p.stdout), (-signal.SIGTERM, b"0\n"))

    def test_launch_wait_and_pipeline_status_vectors(self):
        for sh in self.shells_for(5):
            for source, expected in [
                ("(exit 19) & wait", "0/0"), ('(exit 19) & wait "$!"', "19/19"),
                ("(exit 19) | (exit 7) | true", "0/19 7 0"),
                ("set -o pipefail; (exit 19) | (exit 7) | true", "7/19 7 0"),
                ("set -o pipefail; ! (exit 19) | true", "0/19 0"),
                ("/bin/sh -c 'kill -TERM $$'", f"{128 + signal.SIGTERM}/{128 + signal.SIGTERM}"),
                ("a=$(exit 19) b=$(exit 7)", "7/7"), ('true "$(exit 19)"', "0/0"),
            ]:
                with self.subTest(sh=sh, source=source):
                    p = self.command(sh, source + '; printf "%s/%s" "$?" "${PIPESTATUS[*]}"')
                    self.assertEqual((p.returncode, p.stdout), (0, expected.encode()))

    def test_invocation_argv_stdin_flag_and_option_terminator(self):
        src = 'case $- in *s*) printf "s ";; esac; printf "[%s]" "$0" "$@"'
        for sh in self.shells_for(5):
            for options, code, data, expected in [
                (["-sc", src, "--", "", "a b"], 0, b"", b"s [--][][a b]"),
                (["+s", "--", "x", ""], 0, b'printf "[%s]" "$@"', b"[x][]"),
                (["-c", "+", src, "zero"], 0, b"", b"[zero]"),
                (["-O", "-q", "-c", "echo bad"], 2, b"", b""),
                (["--help", "--rcfile"], 2, b"", b""),
            ]:
                with self.subTest(sh=sh, options=options):
                    p = subprocess.run([sh, *options], input=data, env=self.env, cwd=self.cwd,
                                       capture_output=True, timeout=5)
                    self.assertEqual((p.returncode, p.stdout), (code, expected))
            p = subprocess.run([sh, "-oo"], input=b"", env=self.env, cwd=self.cwd,
                               capture_output=True, timeout=5)
            self.assertEqual((p.returncode, p.stdout.count(b"allexport")), (0, 2))

    def test_invocation_option_order_with_inherited_posix(self):
        query = 'shopt -q inherit_errexit; a=$?; shopt -q interactive_comments; echo "$a/$?"'
        for sh in self.shells_for(5):
            for args, extra, value in [
                (["--posix", "+o", "interactive-comments"], {}, b"0/0\n"),
                (["-o", "posix", "+O", "inherit_errexit"], {"SHELLOPTS": "posix"}, b"1/0\n"),
                (["+O", "inherit_errexit", "-o", "posix"], {"POSIXLY_CORRECT": "1"}, b"0/0\n"),
            ]:
                with self.subTest(sh=sh, args=args, env=extra):
                    p = subprocess.run([sh, *args, "-c", query], env={**self.env, **extra},
                                       cwd=self.cwd, capture_output=True, timeout=5)
                    self.assertEqual((p.returncode, p.stdout, p.stderr), (0, value, b""))

    def test_startup_prompts_argv0_and_script_handoff(self):
        startup = self.cwd / "envfile"
        startup.write_text('printf "env=<%s>/%s/%s\\n" "$0" "${PS1-unset}" "${PS2-unset}"\n'
                           'BASH_ARGV0=renamed; set -- edited\n')
        body = 'printf "main=<%s>/%s/%s\\n" "$0" "$BASH_ARGV0" "$1"'
        (self.cwd / "script").write_text(body)
        env = dict(self.env, BASH_ENV=str(startup), BASH_ARGV0="inherited", PS1="prompt", PS2="more")
        for sh in self.shells_for(5):
            for args, before, after in [
                (["-c", body], "inherited", "renamed"),
                (["-c", body, "explicit", "arg"], "explicit", "renamed"),
                (["./script", "arg"], "./script", "./script"),
            ]:
                p = subprocess.run([sh, *args], cwd=self.cwd, env=env, capture_output=True, timeout=5)
                expected = f"env=<{before}>/unset/unset\nmain=<{after}>/{after}/edited\n".encode()
                self.assertEqual((p.returncode, p.stdout, p.stderr), (0, expected, b""))

    def test_startup_errexit_visibility_and_explicit_reenable(self):
        path = self.cwd / "envfile"
        for startup, code, expected in [
            ('case $- in *e*) echo enabled;; esac; false; echo sourced', 1, b"enabled\nsourced\nmain\n"),
            ("set -e; false; echo bad", 1, b""),
            ("set +e; set -e; false; echo bad", 1, b""),
            ("set +e", 0, b"main\nsurvived\n"),
        ]:
            path.write_text(startup)
            shells = (TONARI,) if startup == "set +e" else self.shells_for(5)
            for sh in shells:
                p = subprocess.run([sh, "-e", "-c", "echo main; false; echo survived"],
                                   env=dict(self.env, BASH_ENV=str(path)), cwd=self.cwd,
                                   capture_output=True, timeout=5)
                self.assertEqual((p.returncode, p.stdout, p.stderr), (code, expected, b""))

    def test_declared_dynamic_scalar_child_and_export(self):
        self.compare("""export BASHPID BASH_SUBSHELL
p=$BASHPID; ( [[ $p != "$BASHPID" ]] && echo pid; echo "$BASH_SUBSHELL"; (echo "$BASH_SUBSHELL") )
declare BASH_SUBSHELL=12
echo "$BASH_SUBSHELL"; (echo "$BASH_SUBSHELL"); printenv BASH_SUBSHELL
export LINENO
printenv LINENO""", 0, b"pid\n1\n2\n12\n13\n12\n6\n", minimum=5)

    def test_dynamic_scalar_to_array_detaches_callbacks(self):
        self.compare("""declare -a BASH_ARGV0; BASH_ARGV0[2]=two
echo "${BASH_ARGV0[2]}:${!BASH_ARGV0[*]}"
BASH_SUBSHELL=7; export BASH_SUBSHELL; BASH_SUBSHELL[2]=9; (echo "${BASH_SUBSHELL[*]}")
declare -A EPOCHSECONDS; EPOCHSECONDS[k]=ok; echo "${EPOCHSECONDS[k]}" """,
                     0, b"two:0 2\n7 9\nok\n", minimum=5)

    def test_inherited_local_preserves_builtin_setter(self):
        src = """f(){ local -I BASH_ARGV0=new; unset BASH_ARGV0; echo "${BASH_ARGV0-unset}"; BASH_ARGV0=again; }
f; echo "$0/$BASH_ARGV0"
g(){ local -I COMP_WORDBREAKS=word; local -I RANDOM; RANDOM=123; echo "$RANDOM/$RANDOM"; }
g; echo "$COMP_WORDBREAKS"
h(){ local COMP_WORDBREAKS=private; }; h; echo "$COMP_WORDBREAKS" """
        for sh in (self.shells_for(5) if bash_version() >= (5, 2) else (TONARI,)):
            p = self.command(sh, src, "MAIN")
            self.assertEqual((p.returncode, p.stdout, p.stderr),
                             (0, b"unset\nagain/again\n2850/18229\nword\nword\n", b""))

    def test_exported_stack_arrays_join_and_count_current_frame(self):
        self.compare("""export FUNCNAME BASH_LINENO
f(){ echo "${FUNCNAME[*]}:${#FUNCNAME[@]}"; echo "${BASH_LINENO[*]}"; }
g(){ f; }
g""", 0, b"f g:2\n3 4\n", minimum=5)

    def test_lineno_assignment_observed_in_word_and_bulk_listing(self):
        self.compare("""echo "$((LINENO=80))/$LINENO"
set >listing; sed -n '/^LINENO=/p' listing
((LINENO=40, saved=LINENO)); echo "$saved/$LINENO" """, 0, b"80/80\nLINENO=80\n3/3\n", minimum=5)

    def test_declared_pipestatus_observes_next_pipeline(self):
        for declaration in ["export", "declare", "readonly"]:
            p = self.command(TONARI, declaration + ' PIPESTATUS; (exit 7) | (exit 8); echo "${PIPESTATUS[*]}"')
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"7 8\n", b""))

    def test_trace_descriptor_replacement_invalid_assignment_and_unset(self):
        p = self.command(TONARI, """exec 9>first 8>second
BASH_XTRACEFD=9; BASH_XTRACEFD=8; BASH_XTRACEFD=99999
set -x; : marker; set +x
{ : >&9; } 2>/dev/null; echo "$?"
unset BASH_XTRACEFD; { : >&8; } 2>/dev/null; echo "$?" """)
        self.assertEqual((p.returncode, p.stdout), (0, b"1\n1\n"))
        self.assertIn(b"invalid", p.stderr)
        self.assertNotIn(b"marker", p.stderr)
        self.assertEqual((self.cwd / "first").read_bytes(), b"")
        self.assertIn(b": marker", (self.cwd / "second").read_bytes())

    def test_trace_scope_keeps_outer_sink_and_releases_local_sink(self):
        for binding in ["f(){ local BASH_XTRACEFD=9; }; f", "BASH_XTRACEFD=9 :",
                        "f(){ :; }; BASH_XTRACEFD=9 f"]:
            p = self.command(TONARI, "exec 8>outer 9>inner; BASH_XTRACEFD=8; " + binding +
                             '; set -x; : outer-marker; set +x; { : >&9; } 2>/dev/null; echo "$?"')
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"1\n", b""))
            self.assertIn(b": outer-marker", (self.cwd / "outer").read_bytes())
            self.assertEqual((self.cwd / "inner").read_bytes(), b"")

    def test_dynamic_setters_use_raw_rhs_and_array_conversion_uses_attributes(self):
        self.compare("""declare -u BASH_ARGV0=hello; echo "$0"; BASH_ARGV0=hello; echo "$0"
declare -i BASH_SUBSHELL=2+3; echo "$BASH_SUBSHELL"; BASH_SUBSHELL=2+3; echo "$BASH_SUBSHELL"
BASHPID[2]=two; BASHPID[4]=three; echo "${BASHPID[2]}/${BASHPID[4]}" """,
                     0, b"hello\nhello\n0\n0\n0/0\n", minimum=5)

    def test_builtin_and_loop_writes_use_dynamic_setter(self):
        self.compare("""declare -i BASH_ARGV0; printf -v BASH_ARGV0 %s 2+3; echo "$0"
read BASH_ARGV0 <<< 4+5; echo "$0"; for BASH_ARGV0 in 6+7; do :; done; echo "$0"
declare -i BASH_SUBSHELL; printf -v BASH_SUBSHELL %s 2+3; echo "$BASH_SUBSHELL" """,
                     0, b"2+3\n4+5\n6+7\n0\n", minimum=5)
        if bash_version() >= (5, 2):
            self.compare('f(){ local -I DIRSTACK; unset DIRSTACK; DIRSTACK=xx; DIRSTACK=yy; '
                         'printf -v DIRSTACK %s zz; echo "<$DIRSTACK>"; }; f', 0, b"<>\n")
        else:
            p = self.command(TONARI, 'f(){ local -I DIRSTACK; unset DIRSTACK; DIRSTACK=x; DIRSTACK=y; echo "<$DIRSTACK>"; }; f')
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"<>\n", b""))

    def test_array_conversion_after_unsetting_inherited_local(self):
        for convert, initial in [("BASH_ARGV0[1]=one", b"MAIN one"),
                                 ("declare -a BASH_ARGV0; BASH_ARGV0[1]=one", b"one")]:
            p = self.command(TONARI, "f(){ local -I BASH_ARGV0; unset BASH_ARGV0; " + convert +
                             '; echo "${BASH_ARGV0[*]}"; BASH_ARGV0=2; echo "$0:${BASH_ARGV0[*]}"; }; f', "MAIN")
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, initial + b"\nMAIN:2 one\n", b""))

    def test_compat_arithmetic_associative_key_passes(self):
        script = r"""declare -A a; ptr=0; k='$ptr'; BASH_COMPAT=5.1
(( ++a['$ptr'] )); (( ++a[$k] )); printf '%s:%s\n' "${a[0]}" "${a['$ptr']-}"
(( 1 || ++a['$missing'] )); echo "short=$?"
BASH_COMPAT=5.2; (( ++a['$ptr'] )); printf '%s:%s\n' "${a[0]}" "${a['$ptr']}"
shopt -s assoc_expand_once; let '++a[$ptr]'; printf '%s/%s\n' "${a[0]}" "${a['$ptr']}" """
        self.compare(script, 0, b"2:\nshort=0\n2:1\n2/2\n", minimum=5)

    def test_compat_nested_arithmetic_key_and_skipped_operand(self):
        self.compare(r"""BASH_COMPAT=5.1; shopt -u assoc_expand_once; declare -A a; a[word]=1; i=(33 44)
printf '%s/%s/%s\n' "$((a['word']))" "$((i[a['word']]))" "$((i[a[word]]))"
(( 1 || ++a['$missing'] )); echo "$?"
(( 0 ? a['$missing'] : 8 )); echo "$?" """, 0, b"1/44/44\n0\n0\n", minimum=5)

    def test_nested_legacy_once_key_uses_same_cell_as_direct_read(self):
        result = self.command(TONARI, r"""BASH_COMPAT=5.1; shopt -s assoc_expand_once; declare -A a
a[word]=1; a["'word'"]=2; i=(33 44 55)
echo "$((a['word']))/$((i[a['word']]))/$((i[a[word]]))" """)
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"2/55/44\n", b""))

    def test_legacy_arithmetic_authored_parameter_error_precedes_short_circuit(self):
        script = """BASH_COMPAT=5.1; declare -A a; echo $(( 1 || a['${missing?missing}'] ))"""
        for shell in self.shells_for(5):
            proc = self.command(shell, script)
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(proc.stdout, b"")
            self.assertIn(b"missing", proc.stderr)

    def test_arithmetic_tilde_key_through_public_entries(self):
        script = r"""declare -A a; k='~'; a[$k]=3; a[$HOME]=6; zero=0
printf '%s/%s/%s/%s\n' "$((a[~]))" "$((a[~]+$zero))" "$((a['~']))" "$((a[$k]))"
let 'a[~]+=1'; echo "${a[$HOME]}" """
        for shell in self.shells_for(5):
            result = self.command(shell, script)
            expected = b"3/3/3/3\n6\n" if shell == BASH and self.bash_before_53() else b"6/6/3/3\n7\n"
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_temporary_fd_move_restores_vacant_and_open_destinations(self):
        (self.cwd / "in").write_text("one\ntwo\n")
        result = self.command(TONARI, r"""exec 4>&-; exec 3>out
f(){ echo moved >&4; return 7; }; f 4>&3-; echo status=$?
echo restored >&3; { echo unexpected >&4; } 2>/dev/null; echo four=$?
exec 4>previous; f 4>&3-; echo prior >&4
exec 3<in; g(){ read -r row <&4; echo "$row"; }; g 4<&3-; read -r row <&3; echo "$row"
exec 5<&3-; { : <&3; } 2>/dev/null; echo three=$?
""")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, b"status=7\nfour=1\none\ntwo\nthree=1\n", b""))
        self.assertEqual((self.cwd / "out").read_bytes(), b"moved\nrestored\nmoved\n")
        self.assertEqual((self.cwd / "previous").read_bytes(), b"prior\n")

    def test_array_audit_append_sees_completed_entries(self):
        self.compare(r"""declare -A a=([x]=old)
a+=([x]=new [y]=${a[x]} [${a[x]}]=ok)
declare -A a+=([x]=next [z]=${a[x]})
echo "${a[x]} ${a[y]} ${a[new]} ${a[z]}"
declare -Ai n=([x]=2 [z]=7)
declare -A n+=([x]=3 [y]='n[x]' [w]='n[z]=5')
declare 'n[x]=n[y]=9'
echo "${n[x]} ${n[y]} ${n[z]} ${n[w]}"
declare -ai i=(1 2); declare 'i[0]=i[1]=7'; echo "${i[*]}" """,
                     0, b"next new ok new\n9 9 5 5\n7 7\n", minimum=5)

    def test_array_audit_unset_attributes_and_nameref(self):
        src = r"""declare -i s=3; unset 's[0]'; s=3+4
unset 's[@]' 2>/dev/null; echo "$?:$s"
declare -a a; unset 'a[@]'; declare -p a
declare -n r=a; declare 'r[1]=new' 2>/dev/null
echo "${a[1]-absent}/${r[1]}"
declare -A m; m+=(); declare -p m
declare -A n; k=; { n+=("$k" 7); } 2>/dev/null; declare -p n"""
        self.compare(src, 0, b"1:3+4\ndeclare -a a\nabsent/new\ndeclare -A m=()\ndeclare -A n=()\n", minimum=5)

    def test_array_audit_existence_and_slice_order(self):
        self.compare(r"""a=(); declare -n r=a; [[ -v 'r[@]' ]]; echo $?
a=(abcdef ghijkl); i=0; [[ -v 'r[i++]' ]]; echo "$?:$i"
test -v 'a[i++]'; echo "$?:$i"
set -u; i=0; printf '%s:%d\n' "${a[i++]:i:1}" "$i"
j=1; set -- "${a[@]:9:j++}"; echo "$#:$j"
s=abc; set -- "${s[@]:4:j++}"; echo "$#:$j"
printf '%s:%s\n' "${s[@]:s=1:1}" "$s"
declare -A m=([item]=yes); key=item; ref='m[$key]'; [[ -v "$ref" ]]; echo $?
printf '%s\n' "${m[@]: -2:1}" """, 0, b"1\n0:1\n0:2\nb:1\n0:1\n0:1\nb:1\n0\nyes\n", minimum=5)

    def test_array_audit_packed_rows_tail_and_middle(self):
        self.compare(r"""mapfile -t a <<< $'one\n\n雪'
unset 'a[800]' 'a[-1]'; a+=('four'); a[0]=zero; unset 'a[1]'; a+=(end)
printf '<%s>' "${!a[@]}"; echo; printf '<%s>' "${a[@]}"; echo""",
                     0, b"<0><2><3>\n<zero><four><end>\n", minimum=4)

    def test_loop_positional_snapshot_survives_replacement_and_shift(self):
        self.compare(r"""set -- 'a b' '' z
for p; do
    printf '<%s>' "$p"
    if [[ $p == 'a b' ]]; then
        shift
        for q in "$@"; do printf '[%s]' "$q"; set -- x y; done
    fi
done
printf '/%s:%s:%s\n' "$#" "$1" "$2"
for p in "$@"; do set --; break; done
printf '/%s:%s\n' "$p" "$#" """, 0, b"<a b>[][z]<><z>/2:x:y\n/x:0\n")

    def test_printf_variable_concatenation_preserves_values_and_nul(self):
        self.compare(r"""v=old
printf -v v %s; echo "<$v>"
printf -v v %s 'a b' '' '%s' 雪 '\\'; echo "<$v>"
printf -v 'a[2]' %s one two; echo "${a[2]}"
printf -v v 'ab\0cd%s' after; echo "<$v>"
printf -v v '%s:%s' a b c d; echo "$v"
""", 0, "<>\n<a b%s雪\\\\>\nonetwo\n<ab>\na:bc:d\n".encode(), minimum=4)

    def test_printf_bare_decimal_fields(self):
        self.compare('printf "%d:%i:%u|%04d:%s;" 010 0x10 -1 2 x -3 +4 7 0 y',
                     0, b"8:16:18446744073709551615|0002:x;-3:4:7|0000:y;")
        self.compare('printf "%d:%i:%u;" -9223372036854775808 9223372036854775807 18446744073709551615 1',
                     0, b"-9223372036854775808:9223372036854775807:18446744073709551615;1:0:0;")
        self.compare('printf -v v "%d%n:%i:%u" 0x20 n 65 -2; echo "$n:$v"',
                     0, b"2:32:65:18446744073709551614\n", minimum=4)

    def test_printf_repeated_fields_keep_dynamic_width_and_fallback(self):
        self.compare('printf "%03d:%*s:%s:%%:%02x:%04d:%d;" 2 3 q abc 15 5 6 7 -2 x def 16 8 9',
                     0, b"002:  q:abc:%:0f:0005:6;007:x :def:%:10:0008:9;")

    def test_loop_printf_refreshes_argv_before_builtin_and_fallback(self):
        self.compare(r"""v='a b'
for i in 1 2 3 4 5 6; do
    printf -v out '<%s>%n<%s>' "$v" v "$v"
    echo "$out:$v"
    case $i in 3) unset v;; 4) v=again;; 5) printf(){ out=override; };; esac
done""", 0, b"<a b><a b>:5\n<5><5>:3\n<3><3>:3\n<><>:2\n<again><again>:7\noverride:7\n")

    @unittest.skipUnless(sys.platform.startswith("linux"), "requires a Linux data-segment limit")
    def test_printf_failed_field_keeps_only_completed_fields(self):
        for field in ("b", "q", "Q"):
            src = ('while read -r key kib unit; do [[ $key == VmData: ]] && break; '
                   'done </proc/self/status; [[ $key == VmData: ]] || exit 77; '
                   'ulimit -d "$((kib + 32768))" || exit 77; '
                   f"printf -v v 'prefix%100000000{field}' axy; echo \"$?:$v\"")
            run = self.command(TONARI, src)
            if run.returncode == 77:
                self.skipTest("data-segment limit unavailable")
            self.assertEqual((run.returncode, run.stdout), (0, b"1:prefix\n"))
            self.assertIn(b"field too large", run.stderr)

    def test_loop_self_assignment_exports_the_existing_value(self):
        self.compare(r"""x=ordinary; printf -v long '%32768s' x; set -a
for i in 1 2 3 4; do x=$x; long=$long; done
/bin/sh -c 'echo "$x:${#long}"' """, 0, b"ordinary:32768\n")

    def test_loop_scalar_copy_attributes_and_positional_changes(self):
        self.compare(r"""set -- 'one two' ''
src=warm; dst=x; declare -n ref=src
for i in 1 2 3 4; do
    dst=$ref; dst=$dst; first=$1
    printf '[%s,%s,%s]\n' "$dst" "${#dst}" "$first"
    case $i in 1) src=ab; shift;; 2) declare -u dst; set -- next;; 3) ref=end;; esac
done
set -a; out=before; out=$ref; /bin/sh -c 'echo "$out"' """,
                     0, b"[warm,4,one two]\n[ab,2,]\n[AB,2,next]\n[END,3,next]\nend\n", minimum=4)

    def test_post64_staged_read_only_scalars(self):
        source = r'''q=6; n=outer; declare -n link=n
f() { printf '%s|%s|%s|%s|%s|%s|%s\n' "$v" "$w" "$x" "$y" "$z" "$q" "${n[2]}"; }
n=4 v=$((n+q*2)) w="pre$n-$((v-1))" a=$((link[2]=7)) x=$((q+v)) y=$((link+1)) z="p${link[2]}" f
printf '%s|%s|%s\n' "$n" "$q" "${v-unset}"
n=4 expr='q++' v=$((expr)) w=$((n+1)) x=$((q=8)) y=$((q+n)) z=$n f
printf '%s|%s|%s\n' "$n" "$q" "${v-unset}"'''
        expected = (b'16|pre4-15|22|5|p7|6|7\nouter|6|unset\n'
                    b'6|5|8|12|4|8|\nouter|8|unset\n')
        for shell in self.shells_for(5):
            run = self.command(shell, source)
            self.assertEqual((run.returncode, run.stdout, run.stderr), (0, expected, b''))

    def test_post64_synthesized_prefix_values(self):
        cases = [
            (''': previous; _=temp a=$_ b="${_}x/${_[0]}/${_[*]}/${#_}/${_:1:2}" /bin/sh -c 'echo "$a|$b"' ''',
             b'temp|tempx/temp/temp/4/em\n'),
            ('''declare -n r=PIPESTATUS; false | true
PIPESTATUS=42 x=$PIPESTATUS y="${PIPESTATUS}x/$r/${r[0]}/${r[*]}/${!PIPESTATUS[*]}/${#r[@]}" /bin/sh -c 'echo "$x|$y"' ''',
             b'42|42x/42/42/42/0/1\n'),
            ('''declare -n r=PIPESTATUS; false
PIPESTATUS=4 v=$((r[2]=7)) x="$PIPESTATUS/${r[2]}/${r[*]}/${#r[@]}" /usr/bin/printenv x''',
             b'4/7/4 7/2\n'),
        ]
        for shell in (TONARI, BASH):
            if shell == BASH and bash_version() < (5, 3):
                continue
            for source, expected in cases:
                with self.subTest(shell=shell, source=source):
                    run = self.command(shell, source)
                    self.assertEqual((run.returncode, run.stdout, run.stderr), (0, expected, b''))

    def test_post64_prefix_name_enumeration(self):
        source = '''unset TNR_F1; declare TNR_F2; TNR_F3=outer
TNR_F1=new TNR_F2=also TNR_F3=shadow u=${!TNR_F@} v="${!TNR_F*}" /bin/sh -c 'echo "$u|$v"'
f(){ echo "$x|${!TNR_F*}"; }
TNR_F1=temp a=${ TNR_F2=new; unset TNR_F3; } x="${!TNR_F*}" f
TNR_F1=temp x=$(f(){ printf %s "${!TNR_F*}"; }; f) /usr/bin/printenv x
echo "${!TNR_F*}"'''
        for shell in (TONARI, BASH):
            if shell == BASH and bash_version() < (5, 3):
                continue
            run = self.command(shell, source)
            self.assertEqual((run.returncode, run.stdout, run.stderr), (0,
                b'TNR_F3|TNR_F3\nTNR_F2|TNR_F1 TNR_F2\nTNR_F1 TNR_F2\nTNR_F2\n', b''))

    def test_post64_nested_prefix_values_and_names(self):
        script = """declare -n r=PIPESTATUS; false
PIPESTATUS=42 x="$PIPESTATUS/$(echo "$r/${r[0]}/${r[*]}")" /usr/bin/printenv x
: previous; _=stage x="$(echo "$_")/$(true; echo "$_")" /usr/bin/printenv x
unset TNR_F1; declare TNR_F2; TNR_F3=old
f(){ echo "${!TNR_F*}"; }; consume(){ /bin/cat "$stream"; }
TNR_F1=new TNR_F2=temp a=$(echo "${!TNR_F*}") b=$(f) c=$(TNR_F1=real; echo "${!TNR_F*}") /bin/sh -c 'echo "$a/$b/$c"'
TNR_F1=new stream=<(echo "${!TNR_F*}:$TNR_F1") consume
echo "${!TNR_F*}" """
        for shell in self.shells_for(5):
            run = self.command(shell, script)
            self.assertEqual((run.returncode, run.stdout, run.stderr), (0,
                b'42/42/42/42\nstage/true\nTNR_F3/TNR_F1 TNR_F2 TNR_F3/TNR_F1 TNR_F3\n'
                b'TNR_F3:new\nTNR_F3\n', b''))
        # Tonari keeps an ordinary prefix throughout the private substitution.
        source = 'TNR_TEMP=41 x=$(echo "$TNR_TEMP"; echo "$TNR_TEMP") /usr/bin/printenv x'
        run = self.command(TONARI, source)
        self.assertEqual((run.returncode, run.stdout, run.stderr), (0, b'41\n41\n', b''))

    def test_post64_path_as_ifs_target(self):
        setup = ('PATH=/bin; unset IFS; declare -n middle=PATH IFS=middle; set -- a b; '
                 'f(){ echo "$v|$h"; }; hash -p /usr/bin/true staged; ')
        for shell in (TONARI, BASH):
            if shell == BASH and bash_version() < (5, 3):
                continue
            external = """/bin/sh -c 'echo "$v|$h"'"""
            for command, entry in [('f', 'cleared'), (external, '/usr/bin/true'),
                                   ('command ' + external, 'cleared')]:
                source = (setup + 'PATH=. v="$*/$IFS" h=$(hash -t staged 2>/dev/null || echo cleared) '
                          + command + '; echo "$*/$IFS"')
                run = self.command(shell, source)
                with self.subTest(shell=shell, command=command):
                    expected = f'a/b/.|{entry}\na/b//bin\n'.encode()
                    self.assertEqual((run.returncode, run.stdout, run.stderr), (0, expected, b''))

    def test_post64_redirected_function_ifs_write(self):
        setup = 'IFS=:; set -- L R; '
        # GNU discards ordinary prefix bindings after the first child command.
        # Explicit global declarations survive on both shells.
        for body in ('declare -g IFS=,', 'local IFS=@; declare -g IFS=,',
                     'declare -g IFS=@; declare -g IFS=,', 'declare -g IFS=,; return 7',
                     'declare -gx IFS=,; IFS[2]=sibling', 'IFS[2]=sibling; declare -gx IFS=,'):
            source = (setup + 'f(){ ' + body + '; }; '
                      'IFS=, v=$(f <<< row; echo "$?:$IFS:$*") /usr/bin/printenv v; echo "$IFS/$*"')
            for shell in self.shells_for(5):
                with self.subTest(shell=shell, body=body):
                    run = self.command(shell, source)
                    status = 7 if 'return 7' in body else 0
                    self.assertEqual((run.returncode, run.stdout, run.stderr),
                                     (0, f'{status}:,:L,R\n:/L:R\n'.encode(), b''))
        for prefix, body, status, join in [
                ('IFS=,', 'IFS=,', 0, ','),
                ('IFS=,', 'declare -n r=IFS; r=,', 0, ','),
                ('IFS=,', 'IFS=@; IFS=,; return 4', 4, ','),
                ('IFS=,', 'local IFS=,; return 3', 3, ':'),
                ('IFS=,', 'IFS=, :; export IFS', 0, ':'),
                ('IFS=,', 'declare -gx IFS', 0, ':'),
                ('IFS=,', 'local IFS=@; declare -gx IFS', 0, ':'),
                ('IFS=,', 'export IFS=,', 0, ','),
                ('IFS=,', 'readonly IFS', 0, ':'),
                ('IFS=,', 'readonly IFS=,', 0, ','),
                ('IFS=,', 'readonly IFS; declare -gx IFS=, 2>/dev/null', 1, ':'),
                ('IFS=,', 'IFS[2]=sibling', 0, ':'),
                ('IFS=,', 'g(){ local IFS=,; return 6; }; g', 6, ':'),
                ('IFS=,', 'local -r IFS=@; declare IFS=, 2>/dev/null', 1, ':'),
                ('sep=,', 'sep=,', 0, ','),
                ('sep=,', 'declare -gx IFS', 0, ':'),
                ('sep=,', 'declare -gx IFS=,; sep[2]=sibling', 0, ','),
                ('sep=,', 'local sep=@; sep=,', 0, ':')]:
            alias = 'unset IFS; sep=:; declare -n IFS=sep; ' if prefix == 'sep=,' else ''
            source = (setup + alias + 'f(){ ' + body + '; }; ' + prefix
                      + ' v=$(f <<< row; echo "$?:$IFS:$*") /usr/bin/printenv v; echo "$IFS/$*"')
            with self.subTest(prefix=prefix, body=body):
                run = self.command(TONARI, source)
                self.assertEqual((run.returncode, run.stdout, run.stderr),
                                 (0, f'{status}:,:L{join}R\n:/L:R\n'.encode(), b''))

        for write, result in [('a[2]=sibling', ',:L:R'), ('a[0]=@', '@:L@R')]:
            source = ("a=(: x); unset IFS; declare -n IFS='a[0]'; set -- L R; "
                      + 'f(){ ' + write + '; }; a=, v=$(f <<< row; echo "$IFS:$*") /usr/bin/printenv v')
            run = self.command(TONARI, source)
            self.assertEqual((run.returncode, run.stdout, run.stderr), (0, (result + '\n').encode(), b''))

    def test_post64_function_read_redirect_scope(self):
        (self.cwd / 'record').write_text('a,b:c\n')
        setup = 'IFS=:; set -- L R; g(){ local IFS=@; echo "$*"; return 7; }; '
        body = 'echo "$*"; read -r a b; echo "$a/$b"; g "$@"; '
        for shell in (TONARI, BASH):
            if shell == BASH and bash_version() < (5, 3):
                continue
            for call, definition, sep, fields in [
                    ('', '', ':', 'a,b/c'),
                    ('<<< a,b:c', '', ',', 'a/b:c'),
                    ("<<'END'\na,b:c\nEND\n", '', ':', 'a,b/c'),
                    ('4>&1', '', ':', 'a,b/c'),
                    ('{newfd}<record', '', ',', 'a/b:c'),
                    ('', '<<< a,b:c', ',', 'a/b:c')]:
                check_return = 'echo "$?/$*"' if sep == ',' else 'echo "$?"'
                source = (setup + 'f(){ ' + body + check_return + '; return 3; } ' + definition + '; '
                          'IFS=, v=$(f "$@" ' + call + '\necho "$?/$*") /usr/bin/printenv v; echo "$*"')
                run = subprocess.run([shell, '-c', source], cwd=self.cwd, env=self.env,
                                     input=b'a,b:c\n', capture_output=True, timeout=5)
                with self.subTest(shell=shell, call=call, definition=definition):
                    restored = '7/L,R' if sep == ',' else '7'
                    expected = f'L{sep}R\n{fields}\nL@R\n{restored}\n3/L:R\nL:R\n'.encode()
                    self.assertEqual((run.returncode, run.stdout, run.stderr), (0, expected, b''))
            for definition, call, value in [('', '<<< "$*"', 'L:R'), ('<<< "$*"', '', 'L,R')]:
                source = (setup + 'f(){ read -r record; echo "$record/$*"; } ' + definition
                          + '; IFS=, v=$(f "$@" ' + call + ') /usr/bin/printenv v')
                run = self.command(shell, source)
                self.assertEqual((run.returncode, run.stdout, run.stderr),
                                 (0, f'{value}/L,R\n'.encode(), b''))
        source = (setup + 'f(){ IFS=@; }; '
                  'IFS=, v=$(f <<< row; echo "$IFS/$*") /usr/bin/printenv v; echo "$*"')
        run = self.command(TONARI, source)
        self.assertEqual((run.returncode, run.stdout, run.stderr), (0, b'@/L@R\nL:R\n', b''))

    def test_loop_read_timeout_reference_sees_temporary_ifs(self):
        self.compare(r"""
IFS=0.04
declare -n TMOUT=IFS
while IFS= read -r line; do printf '<%s>' "$line"; done < <(
    printf '1\n2\n3\n'; sleep 0.2; printf '4\n'
)
echo done
""", 0, b"<1><2><3><4>done\n", minimum=5)

    def test_loop_read_follows_shared_offsets_and_changed_lengths(self):
        # The third iteration can see the old sizes of both following rows.
        self.compare(r"""
printf 'a\nb\nc\nx\nlonger\nlast\n' > rows
while IFS= read -r line; do
    printf '<%s>' "$line"
    if [[ $line == c ]]; then
        printf 'updated\nz\n' | dd of=rows bs=1 seek=6 conv=notrunc 2>/dev/null
    fi
done < rows""", 0, b"<a><b><c><updated><z><ast>")

        (self.cwd / "rows").write_bytes(b"a\nb\nc\nx\nlonger\nlast\npartial")
        self.compare(r"""
while IFS= read -r line; do
    printf '<%s>' "$line"
    if [[ $line == c ]]; then
        (IFS= read -r child; printf '[%s]' "$child")
    fi
done < rows
printf ':%s' "$line"
""", 0, b"<a><b><c>[x]<longer><last>:partial")

    def test_raw_read_fields_recheck_attributes(self):
        self.compare(r"""
while read -r key value; do
    printf '[%s,%s]' "$key" "$value"
    case $key in
        a) unset value; declare -i value ;;
        b) unset value; declare -n value=result ;;
        c) unset -n value; declare -u value ;;
    esac
done <<'END'
a 2+3
b 3+4
c snow
d hello
END
echo ":$result"
""", 0, b"[a,2+3][b,7][c,snow][d,HELLO]:snow\n", minimum=5)

    def test_question_pattern_width(self):
        self.compare(r"""
p='?b'
printf -v long '%32768s' ' '
for x in a ab abc "$long" ".b" "abc雪"; do
    case "$x" in ?b) printf F;; *) printf -;; esac
    case "$x" in $p) printf D;; *) printf -;; esac
done
""", 0, b"--FD----FD--", minimum=4)

    def test_fixed_question_case(self):
        self.compare(r"""
for key in 500 503 50 5AA 5000 5/a '5?*' '5a ' 400; do
    case "$key" in 5??) printf '<%s>' "$key";; esac
done
echo
""", 0, b"<500><503><5AA><5/a><5?*><5a >\n")

    def test_raw_read_fields_recheck_offsets_and_ifs(self):
        (self.cwd / "rows").write_bytes(
            b"a 1\nb 2\nc 3\nd 4\ne: 5\nf:6\ng:7\npartial:8")
        self.compare(r"""
while read -r k v; do
    printf '<%s|%s>' "$k" "$v"
    if [[ $k == c ]]; then
        read -r child
        printf '[%s]' "$child"
        IFS=:
    fi
done < rows
printf ':%s|%s' "$k" "$v"
""", 0, b"<a|1><b|2><c|3>[d 4]<e| 5><f|6><g|7>:partial|8")

    def test_loop_read_switches_to_pipe_and_rechecks_target(self):
        (self.cwd / "rows").write_bytes(b"a\nb\nc\nx\nlonger\n")
        self.compare(r"""
while IFS= read -r line; do
    printf '<%s>' "$line"
    if [[ $line == c ]]; then
        exec 0< <(printf '  value  \\z\n5+3\n')
    elif [[ $line == *value* ]]; then
        unset line; declare -i line
    fi
done < rows""", 0, b"<a><b><c><  value  \\z><8>")

    def test_read_loop_restores_ifs_after_each_record_and_partial_eof(self):
        (self.cwd / "record").write_bytes(b"abc:def:g\na:b\n1:2\n3:4\npartial:line")
        self.compare(r"""
IFS=,
run() {
    while IFS=: read -r k v; do
        printf '<%s><%s><%s>\n' "$k" "$v" "$IFS"
    done
    printf 'end:<%s><%s><%s>\n' "$k" "$v" "$IFS"
}
run < record
unset IFS
IFS=: read -r k v < record
printf 'unset:<%s><%s><%s>\n' "${IFS-unset}" "$k" "$v"
""", 0, b"<abc><def:g><,>\n<a><b><,>\n<1><2><,>\n<3><4><,>\n"
         b"end:<partial><line><,>\nunset:<unset><abc><def:g>\n")

    def test_post64_prefix_ifs_in_redirected_read_and_local_scope(self):
        (self.cwd / 'record').write_text('a,b:c\n')
        setup = 'IFS=:; set -- L R; fd=1; '
        for shell in (TONARI, BASH):
            if shell == BASH and bash_version() < (5, 3):
                continue
            for command, fields in [
                    ('read -r a b', 'a,b/c'),
                    ('read -r a b 4>&1', 'a,b/c'),
                    ('read -r a b 4>&"$fd"', 'a/b:c'),
                    ('read -r a b <<< a,b:c', 'a/b:c'),
                    ('read -r a b < record', 'a/b:c'),
                    ('read -r -u 4 a b 4<record', 'a/b:c'),
                    ('read -r a b 2>/dev/null', 'a/b:c'),
                    ('read -r a b {newfd}<record', 'a/b:c'),
                    ('read -r a b <<EOF\na,b:c\nEOF\n', 'a/b:c'),
                    ("read -r a b <<'EOF'\na,b:c\nEOF\n", 'a,b/c'),
                    ('IFS=@ read -r a b <<< a@b:c', 'a/b:c')]:
                source = (setup + 'IFS=, x="$*|$(' + command + '\necho "$a/$b")|$*" '
                          '/usr/bin/printenv x; echo "$IFS/$*"')
                run = subprocess.run([shell, '-c', source], cwd=self.cwd, env=self.env,
                                     input=b'a,b:c\n', capture_output=True, timeout=5)
                with self.subTest(shell=shell, command=command):
                    self.assertEqual((run.returncode, run.stdout, run.stderr), (0,
                        f'L:R|{fields}|L:R\n:/L:R\n'.encode(), b''))
            source = (setup + 'inner(){ local IFS=@; echo "$*"; return 1; }; '
                      'IFS=, x=$(inner "$@"; echo "$?/$*") /usr/bin/printenv x; echo "$IFS/$*"')
            run = self.command(shell, source)
            self.assertEqual((run.returncode, run.stdout, run.stderr),
                             (0, b'L@R\n1/L:R\n:/L:R\n', b''))
        source = setup + 'IFS=, x=$(:; read -r a b <<< a,b:c; echo "$a/$b") /usr/bin/printenv x'
        run = self.command(TONARI, source)
        self.assertEqual((run.returncode, run.stdout, run.stderr), (0, b'a/b:c\n', b''))

    def test_post64_prefix_ifs_for_explicit_reads_and_implicit_joins(self):
        setup = 'IFS=:; set -- ax bx; a=(ax bx); f(){ echo "x=$x"; }; '
        rhs = 'x="$IFS|$*|"${a[*]}"|${*%x}|${*:-none}"'
        for command, sep in [('/usr/bin/env', ':'), ('env | cat', ':'),
                             ('f', ','), ('command env', ','),
                             ("builtin eval 'echo x=\"$x\"'", ',')]:
            source = setup + 'IFS=, ' + rhs + ' ' + command + '; echo "next=$IFS/$*"'
            expected = f'x=,|ax{sep}bx|ax{sep}bx|a{sep}b|ax{sep}bx'.encode()
            for shell in (TONARI, BASH):
                # Bash 3.2 also applies a temporary IFS before external commands.
                if shell == BASH and bash_version() < (5, 3):
                    continue
                with self.subTest(shell=shell, command=command):
                    run = self.command(shell, source)
                    selected = [line for line in run.stdout.splitlines()
                                if line.startswith((b'x=', b'next='))]
                    self.assertEqual((run.returncode, selected, run.stderr),
                                     (0, [expected, b'next=:/ax:bx'], b''))
        for shell in (TONARI, BASH):
            if shell == BASH and bash_version() < (5, 3):
                continue
            source = (setup + 'IFS=, x=$(p=1 q=${ IFS=@; } :; printf %s "$IFS|$*") '
                      '/usr/bin/env; echo "next=$IFS/$*"')
            run = self.command(shell, source)
            self.assertEqual((run.returncode, run.stderr), (0, b''))
            self.assertIn(b'x=@|ax@bx', run.stdout.splitlines())
            self.assertEqual(run.stdout.splitlines()[-1], b'next=:/ax:bx')
            for command, before, after in [('/usr/bin/env', ':', '@'), ('f | cat', ',', ':')]:
                source = (setup + 'f(){ echo "x=$x"; echo "y=$y"; }; declare -n r=IFS; r=, '
                          'x="$IFS"$*"${a[*]}"${ IFS=@; }${*:-none} '
                          'y="$IFS|$*" ' + command + '; echo "next=$IFS/$*"')
                result = self.command(shell, source)
                selected = [line for line in result.stdout.splitlines()
                            if line.startswith((b'x=', b'y=', b'next='))]
                with self.subTest(shell=shell, command=command, current_substitution=True):
                    joined = f'ax{before}bx'.encode()
                    self.assertEqual((result.returncode, sorted(selected), result.stderr),
                                     (0, sorted([b'x=,' + joined * 2 + b'ax@bx', b'y=,|ax@bx',
                                                 f'next={after}/ax{after}bx'.encode()]), b''))

    def test_post64_parent_scalars_in_prefix_words(self):
        source = r'''f() { echo "$a|$b|$c|$d|$counter"; }
x0=9 a="x$counter" b=$((counter+1)) c=$((counter++)) d="$counter-$((counter+2))" f
echo "$counter|${x0-unset}"'''
        cases = [
            (':', {}, 'x|1|0|1-3|1', '1|unset'),
            ('unset counter', {'counter': '19'}, 'x|1|0|1-3|1', '1|unset'),
            ('declare counter', {}, 'x|1|0|1-3|1', '1|unset'),
            ('counter=; set -u', {}, 'x|1|0|1-3|1', '1|unset'),
            (':', {'counter': '12'}, 'x12|13|12|13-15|13', '13|unset'),
            ('x0=3', {'counter': 'x0+0'}, 'xx0+0|10|9|10-12|10', '10|3'),
            ('counter=([0]=5 [2]=9)', {}, 'x5|6|5|6-8|6', '6|unset'),
        ]
        for shell in self.shells_for(5):
            for setup, inherited, inside, after in cases:
                with self.subTest(shell=shell, setup=setup, inherited=inherited):
                    run = subprocess.run([shell, '-c', setup + '; ' + source], cwd=self.cwd,
                                         env=self.env | inherited, capture_output=True, timeout=5)
                    self.assertEqual((run.returncode, run.stdout.splitlines(), run.stderr),
                                     (0, [inside.encode(), after.encode()], b''))
            for setup, rhs in [('unset counter', '$counter'), ('declare counter', '$((counter+1))')]:
                script = setup + "; set -u; trap ':; echo after=${x0-unset}' EXIT; x0=9 value=" + rhs + ' :'
                run = self.command(shell, script)
                self.assertNotEqual(run.returncode, 0)
                self.assertEqual(run.stdout, b'after=unset\n')
                self.assertIn(b'counter: unbound variable', run.stderr)
            script = r'''unset counter; set -u; trap 'echo "$counter|${x0-unset}"' EXIT
x0=9 a=$((1 || counter)) b=$((counter=7, counter++, 1/0)) :'''
            run = self.command(shell, script)
            self.assertNotEqual(run.returncode, 0)
            self.assertEqual(run.stdout, b'8|unset\n')
            self.assertIn(b'division by 0', run.stderr)

    def test_post64_staged_scalar_reference_reads(self):
        source = r'''a=outer; b=outside; declare -n r=a rr=r sub='a[2]'
real=([0]=11 [2]=40); declare -n actual=real
f() { printf '%s|%s|%s|%s|%s|%s|%s\n' "$v" "$w" "$x" "$y" "$z" "$a" "${a[2]}"; }
a=4 b=8 h=$((r[2]=7)) v="p$rr/$r" w=$((rr+a)) x=$((sub+r)) y="o$actual/$((actual+1))" z=$((rr ? 6 : 1)) f
a=5 b=8 h=$((r[2]=7)) t=${ declare -gn r=b; :; } v=$((r+2)) w="p$rr-$((r+1))" x=$((a+1)) y=$((sub+1)) z=$actual f
printf '%s|%s|%s|%s\n' "$a" "$b" "$r" "${a[2]}"'''
        expected = (b'p4/4|8|11|o11/12|6|4|7\n10|p8-9|6|8|11|5|7\n'
                    b'outer|outside|outside|\n')
        for shell in (TONARI, BASH) if bash_version() >= (5, 3) else (TONARI,):
            with self.subTest(shell=shell):
                run = self.command(shell, source)
                self.assertEqual((run.returncode, run.stdout, run.stderr), (0, expected, b''))
                sparse = r'''set -u; a=([2]=7); declare -n r=a
trap 'echo after=${v-unset},${a[2]}' EXIT
v=4 w="p$r" :'''
                run = self.command(shell, sparse)
                self.assertEqual((run.returncode, run.stdout), (127, b'after=unset,7\n'))
                self.assertIn(b'r: unbound variable', run.stderr)

    def test_post64_staged_arithmetic_array(self):
        fn = r'''
f() {
  printf '%s:%s:%s:%s:%s\n' "$a" "${a[2]}" "$v" "$w" "$z"
  /usr/bin/env | /usr/bin/grep '^a=' || echo masked
}
'''
        for seed, outer in [('export a=old', 'declare -x a="old"'),
                            ('a=(old tail)', 'declare -a a=([0]="old" [1]="tail")'),
                            ('declare -A a=([foo]=outer)', 'declare -A a=([foo]="outer" )'),
                            ('declare -i a=5', 'declare -i a="5"'),
                            ('unset a', 'absent')]:
            for expr in ('a[2]=7', 'r[2]=7'):
                with self.subTest(seed=seed, expr=expr):
                    source = fn + seed + '; declare -n r=a; a=4 v=$((' + expr + ')) w=${a[2]} ' + (
                        'z=$(printf %s "${r[2]}") f; declare -p a 2>/dev/null || echo absent')
                    result = self.command(TONARI, source)
                    self.assertEqual((result.returncode, result.stdout, result.stderr),
                                     (0, ('4:7:7:7:7\nmasked\n' + outer + '\n').encode(), b''))
                    if expr == 'r[2]=7' and bash_version() >= (5, 3):
                        ref = self.command(BASH, source)
                        self.assertEqual((ref.returncode, ref.stdout, ref.stderr),
                                         (result.returncode, result.stdout, result.stderr))

        for lhs, result, bad_sub in [('a', b'5:4:5', False), ('r', b'5:4:5', False),
                                     ('a[0]', b'5:4:5', False), ('r[-1]', b'1:0:1', True)]:
            source = 'a=2; declare -n r=a; f(){ echo "$a:$v:$w"; }; a=4 v=$(('+lhs+'++)) w=$a f; echo "$a"'
            run = self.command(TONARI, source)
            self.assertEqual((run.returncode, run.stdout), (0, result + b'\n2\n'))
            self.assertEqual(bool(run.stderr), bad_sub, run.stderr)
        for target in ('a[2]', 'r[2]'):
            source = """export a=old; declare -n r=a
trap 'declare -p a; echo "unrelated=$q"' EXIT
a=4 v=$((q=6,TARGET=7,1/0)) /usr/bin/env""".replace("TARGET", target)
            run = self.command(TONARI, source)
            self.assertNotEqual(run.returncode, 0)
            self.assertEqual(run.stdout, b'declare -x a="old"\nunrelated=6\n')
            self.assertIn(b'division by 0', run.stderr)

            source = """export a=old; declare -n r=a
f() { echo "$1|$a|${a[2]}|$v"; return 7; }
a=4 v=$((TARGET=7)) f "$a"; echo "$?"; declare -p a""".replace("TARGET", target)
            run = self.command(TONARI, source)
            self.assertEqual((run.returncode, run.stdout, run.stderr),
                             (0, b'old|4|7|7\n7\ndeclare -x a="old"\n', b''))
        for expr in ('a[2]=7', 'r[2]=7', 'r++'):
            source = ('declare -n r=a; a=4 v=$((' + expr + ')) /usr/bin/env; '
                      'printf "after=%s\\n" "$a"')
            run = subprocess.run([TONARI, '-c', source], cwd=self.cwd,
                                 env=self.env | {'a': 'inherited'}, capture_output=True, timeout=5)
            env_rows = [row for row in run.stdout.splitlines() if row.startswith(b'a=')]
            self.assertEqual(env_rows, [b'a=5'] if expr == 'r++' else [])
            self.assertEqual(run.stdout.splitlines()[-1], b'after=inherited')
            self.assertEqual((run.returncode, run.stderr), (0, b''))
        source = """export a=old; declare -n r=a
f() { printf '%s|%s|%s|%s|%s\\n' "$a" "${a[2]}" "${a[3]}" "$w" "$z"; }
a=4 v=$((r[2]=7)) w=(${a[2]} $((a[3]=8))) z=${ echo "$a"; a=current; } f
declare -p a"""
        run = self.command(TONARI, source)
        self.assertEqual((run.returncode, run.stdout, run.stderr),
                         (0, b'4|7|8|(7 8)|old\ndeclare -x a="current"\n', b''))

    def test_post64_prefix_survives_caller_becoming_readonly(self):
        source = """a=old; declare -n r=a
f() { declare -p a; }
a=4 v=$((r[2]=7)) final=${ readonly a=locked; } f
declare -p a"""
        for shell in ([TONARI, BASH] if bash_version() >= (5, 3) else [TONARI]):
            run = self.command(shell, source)
            self.assertEqual((run.returncode, run.stdout, run.stderr),
                             (0, b'declare -ax a=([0]="4" [2]="7")\ndeclare -r a="locked"\n', b''))

    def test_post64_prefix_integer_append(self):
        for expr in ('a[2]=7', 'r[2]=7'):
            source = ("a=outer; declare -n r=a; declare -i n=0; "
                      'f(){ echo "$n:${a[2]}:$w"; }; '
                      "a=4 v=$((" + expr + ")) n+='r[2]++' w=${a[2]} f; declare -p a")
            run = self.command(TONARI, source)
            self.assertEqual((run.returncode, run.stdout, run.stderr),
                             (0, b'7:8:8\ndeclare -- a="outer"\n', b''))

    def test_post64_path_cache_for_substitutions(self):
        # Seed the hash before entering a substitution with a different PATH.
        source = """PATH=/bin; cat </dev/null
PATH=/missing-post64-dir v=$(cat </dev/null 2>/dev/null; echo $?) /usr/bin/printenv v
command -v cat
PATH=/missing-post64-dir stream=<(cat </dev/null 2>/dev/null; echo $?) read_result
command -v cat"""
        source = 'read_result(){ /bin/cat "$stream"; }; ' + source
        for shell in self.shells_for(5):
            run = self.command(shell, source)
            self.assertEqual((run.returncode, run.stdout, run.stderr),
                             (0, b'127\n/bin/cat\n127\n/bin/cat\n', b''))

    def test_post64_hash_inspection_under_temporary_path(self):
        cat = self.cwd / 'cat'
        cat.write_text('#!/bin/sh\necho private\n')
        cat.chmod(0o755)
        script = """PATH=/bin; hash -p /bin/false cat
PATH=$PATH h=$(hash -t cat) /usr/bin/printenv h
hash -p /bin/false cat
PATH=$PWD h=$(hash -t cat) v=$(command -v cat) run=$(cat) /bin/sh -c 'echo "$h/$v/$run"'
hash -p /bin/false cat
consume(){ /bin/cat "$stream"; }
PATH=$PWD stream=<(hash -t cat) /bin/sh -c '/bin/cat "$stream"'
hash -p /bin/false cat
PATH=$PWD stream=<(hash -t cat 2>/dev/null || echo cleared) consume
command -v cat"""
        for shell in self.shells_for(5):
            run = self.command(shell, script)
            self.assertEqual((run.returncode, run.stdout, run.stderr),
                (0, b'/bin/false\n/bin/false//bin/false/private\n/bin/false\ncleared\n/bin/cat\n', b''))

    def test_post64_hash_after_first_substitution_command(self):
        for setup, key, later in [
                ('PATH=/bin', 'PATH', 'cleared'),
                ('dirs=/bin; unset PATH; declare -n PATH=dirs', 'dirs', '/usr/bin/false')]:
            source = setup + '; hash -p /usr/bin/false old; '
            source += key + """=/missing v=$(hash -t old; hash -t old 2>/dev/null || echo cleared;
hash -p /usr/bin/true demo; demo; echo "$?/$PATH") /usr/bin/printenv v
"""
            for shell in self.shells_for(5):
                run = self.command(shell, source)
                self.assertEqual((run.returncode, run.stdout, run.stderr),
                    (0, f'/usr/bin/false\n{later}\n0//bin\n'.encode(), b''))
        script = """PATH=/bin; consume(){ /bin/cat "$stream"; }
PATH=/missing stream=<(:; hash -p /usr/bin/true demo; demo; echo "$?/$PATH") consume
PATH=/missing v=$(echo "$PATH"; echo "$PATH") /usr/bin/printenv v
PATH=/missing v=$(PATH=/usr/bin; echo "$PATH") /usr/bin/printenv v
PATH=/missing v=$(unset PATH; echo "${PATH-absent}") /usr/bin/printenv v
echo "$PATH" """
        for shell in self.shells_for(5):
            run = self.command(shell, script)
            self.assertEqual((run.returncode, run.stdout, run.stderr), (0,
                b'0//bin\n/missing\n/bin\n/usr/bin\n/bin\n/bin\n', b''))

    def test_post64_temporary_path_at_real_simple_command(self):
        cases = [
            ('time :', '/bin'), (': &', '/bin'), ('! : &', '/bin'),
            ('((1)) | ((1))', '/usr/bin'), (': | ((1))', '/bin'),
            ('((1)) | :', '/bin'), ('time ((1))', '/usr/bin'),
            ('time ((1)) | :', '/bin'), ('( : ) &', '/usr/bin'),
        ]
        for shell in self.shells_for(5):
            for first, expected in cases:
                source = ('TIMEFORMAT=; PATH=/bin; PATH=/usr/bin x=$(' + first +
                          '\necho "$PATH"; hash -p /usr/bin/true demo; demo; echo $?) /usr/bin/printenv x')
                with self.subTest(shell=shell, first=first):
                    run = self.command(shell, source)
                    self.assertEqual((run.returncode, run.stdout, run.stderr),
                                     (0, (expected + '\n0\n').encode(), b''))
            for first in ('time :', ': &'):
                source = ('TIMEFORMAT=; PATH=/bin x=$(' + first +
                          '\nhash -p /usr/bin/true demo; hash -t demo; echo $?) /usr/bin/printenv x')
                run = self.command(shell, source)
                self.assertEqual((run.returncode, run.stdout, run.stderr), (0, b'/usr/bin/true\n0\n', b''))
            source = 'PATH=/bin; PATH=/usr/bin x=$(: | echo "$PATH") /usr/bin/printenv x'
            run = self.command(shell, source)
            self.assertEqual((run.returncode, run.stdout, run.stderr), (0, b'/bin\n', b''))

    def test_post64_declaration_attribute_promotion(self):
        for shell in ([TONARI, BASH] if bash_version() >= (5, 3) else [TONARI]):
            for command in ("export", "readonly", "export -a", "readonly -a", "declare -x"):
                script = ('a=tmp ' + command + ' a=(one two) b=("$a"); '
                          'echo "$?:$a:${a[1]}:$b"; /usr/bin/printenv a; echo "$?"')
                result = self.command(shell, script)
                self.assertEqual((result.returncode, result.stdout, result.stderr),
                                 (0, b"0:tmp:two:one\n1\n", b""))
            script = """f(){ local -A m=([outer]=ok)
m=tmp export -A m=([key]=one [next]=two)
echo "${m[0]}:${m[next]}:${m[key]}:${m[outer]-absent}"; }
m=outside; f; echo "$m"
declare -ai a=(5 7); a='4+5' export a; declare -p a"""
            result = self.command(shell, script)
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, b'tmp:two:one:absent\noutside\ndeclare -aix a=([0]="9" [1]="7")\n', b''))
            for command, status in [('export a', 0), ('readonly a', 0), ('export a=other', 1)]:
                script = 'a=temp w=${| readonly a=locked; } ' + command + '; echo $?; declare -p a'
                result = self.command(shell, script)
                self.assertEqual((result.returncode, result.stdout),
                                 (0, f'{status}\ndeclare -rx a="locked"\n'.encode()))
                self.assertIn(b'readonly variable', result.stderr)
            for command, flags in [('export', 'x'), ('readonly', 'r')]:
                result = self.command(shell, command + ' -aA x; echo $?; declare -p x; '
                                      + command + ' -Aa m=(one two); echo "$?:${m[one]}"')
                self.assertEqual((result.returncode, result.stdout, result.stderr),
                                 (0, f'0\ndeclare -{flags} x\n0:two\n'.encode(), b''))

    def test_post64_failed_integer_array_promotion(self):
        for command in ('export a', 'readonly a', 'declare -x a'):
            script = "declare -ia a=(3 5); trap 'declare -p a' EXIT; a='1/0' " + command
            run = self.command(TONARI, script)
            self.assertEqual((run.returncode, run.stdout), (1, b'declare -ai a=([0]="3" [1]="5")\n'))
            self.assertIn(b'division by 0', run.stderr)

    def test_post64_attribute_array_listing_filters(self):
        setup = """declare -arx post64_index=(I)
declare -Arx post64_assoc=([key]=M)
post64_fn(){ :; }; export -f post64_fn; readonly -f post64_fn
"""
        for shell in self.shells_for(5):
            for command in ('export', 'readonly'):
                for flags in ('-aA', '-Aa -p --', '-A -a', '-faA', '-Af'):
                    with self.subTest(shell=shell, command=command, flags=flags):
                        result = self.command(shell, setup + command + ' ' + flags)
                        self.assertEqual((result.returncode, result.stdout, result.stderr),
                                         (0, b'', b''))
                for flags, wanted, excluded in [('-a', b'post64_index=', b'post64_assoc='),
                                                ('-A', b'post64_assoc=', b'post64_index=')]:
                    result = self.command(shell, setup + command + ' ' + flags)
                    self.assertEqual((result.returncode, result.stderr), (0, b''))
                    self.assertIn(wanted, result.stdout)
                    self.assertNotIn(excluded, result.stdout)

    def test_post64_declaration_option_line_continuations(self):
        join = "\\\n"
        for shell in self.shells_for(5):
            for option, expected in [
                ('-' + join + '-', b'0:i++'), ('--' + join, b'0:i++'),
                ('-' + join, b'0:i++'), ('+' + join, b'0:i++'),
                ('-' + join + 'i', b'1:0'), ('-"-"', b'1:0'),
                (r'-\-', b'1:0'), ('"-"-', b'0:i++'),
                ('-' + join + '"-"', b'1:0'), ('"$end"', b'0:i++'),
            ]:
                with self.subTest(shell=shell, option=option):
                    # Bash 5.2 still scans past a lone sign for initializer options.
                    if shell == BASH and bash_version() < (5, 3) and option in ('-' + join, '+' + join):
                        expected = b'1:0'
                    source = ('i=0; end=--; declare ' + option
                              + ' -i a=(\'i++\') 2>/dev/null; echo "$i:$a"')
                    result = self.command(shell, source)
                    self.assertEqual((result.returncode, result.stdout, result.stderr),
                                     (0, expected + b'\n', b''))

    def test_post64_array_promotion_converts_and_keeps_sibling_writes(self):
        cases = [
            ("declare -ai a=(3 5); a='a[1]=8' declare -x a", b'8:8:'),
            ("a=(3 5); a='a[7]=8' declare -ix a", b'8:5:8'),
            ("a=(3 5); a=1+2 declare -aix a", b'1+2::'),
            ("a=(3 5); a=Word declare -ucx a", b'Word:5:'),
            ("a=(3 5); a=1+2 declare -i +x a", b'3:5:'),
            ("declare -ai a=(3 5); a='a[1]+=8' export a", b'8:8:'),
            ("declare -ai a=(3 5); a='a[1]+=8' readonly a", b'8:8:'),
            ("declare -A a=([1]=keep); a=1+2 declare -ix a", b'3:keep:'),
            ("a=(old tail); a=1+2 declare -iux a; a[7]=2+3", b'3:tail:5'),
            ("a=(old tail); a=Word declare -ux a; a[7]=next", b'WORD:tail:NEXT'),
            ("declare -al a=(old Tail); a=Word declare -ux a; a[7]=nExt", b'WORD:tail:NEXT'),
            ("declare -au a=(old Tail); a=Word declare -lx a; a[7]=nExt", b'WORD:TAIL:NEXT'),
            ("declare -ai a=(3 5); a=1+2 declare +i -x a; a[7]=3+4", b'3:5:7'),
        ]
        for shell in ([TONARI, BASH] if bash_version() >= (5, 3) else [TONARI]):
            for setup, expected in cases:
                with self.subTest(shell=shell, setup=setup):
                    run = self.command(shell, setup + '; echo "$a:${a[1]}:${a[7]}"')
                    self.assertEqual((run.returncode, run.stdout, run.stderr), (0, expected + b'\n', b''))
        # Tonari evaluates the expression once against the caller for declare.
        source = "n=2; declare -ai a=(3 5); a='a[1]+=n++' declare -x a; echo \"$a:${a[1]}:$n\""
        run = self.command(TONARI, source)
        self.assertEqual((run.returncode, run.stdout, run.stderr), (0, b'7:7:3\n', b''))

    def test_post64_readonly_local_promotion(self):
        source = """a=outer
f(){ local a=old; a=temp w=${| readonly a=locked; } declare -x a; echo $?; declare -p a; }
f; declare -p a"""
        run = self.command(TONARI, source)
        self.assertEqual((run.returncode, run.stdout),
                         (0, b'0\ndeclare -rx a="locked"\ndeclare -- a="outer"\n'))
        self.assertIn(b'readonly variable', run.stderr)

        # A fresh local still shadows the caller until the function returns.
        source = """a=outer
f(){ a=temp w=${| readonly a=locked; } declare -x a; declare -p a; }
f; declare -p a"""
        for shell in ([TONARI, BASH] if bash_version() >= (5, 3) else [TONARI]):
            run = self.command(shell, source)
            self.assertEqual((run.returncode, run.stdout, run.stderr),
                             (0, b'declare -x a="temp"\ndeclare -r a="locked"\n', b''))

        # An arithmetic failure must restore the caller's original element type
        # and private binding even if an earlier expression wrote a sibling.
        script = """a=(plain tail); trap 'declare -p a; /usr/bin/printenv a || echo private' EXIT
a='a[1]=8,1/0' declare -ix a"""
        run = self.command(TONARI, script)
        self.assertEqual((run.returncode, run.stdout), (1, b'declare -a a=([0]="plain" [1]="tail")\nprivate\n'))
        self.assertIn(b'division by 0', run.stderr)

    def test_post64_declaration_source_options_and_recovery(self):
        for shell in ([TONARI, BASH] if bash_version() >= (5, 3) else [TONARI]):
            for word, expected in [('-i', b'1:0'), ('"-i"', b'0:i++'), ('"$opt"', b'0:i++')]:
                script = 'i=0; opt=-i; declare ' + word + " a=('i++') </dev/null/notafile; " + 'echo "$i:$a"'
                result = self.command(shell, script)
                self.assertEqual((result.returncode, result.stdout), (0, expected + b'\n'))
                self.assertTrue(result.stderr)
            result = self.command(shell, 'opt=-A; declare "$opt" -A a=(key value); echo "$?:${a[key]}"')
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"0:value\n", b""))
            for setup, toggle, expected in [
                ('enable -n declare;', 'enable declare', b'<a=(one two)><t=><b=(three four)>|:\n'),
                ('', 'enable -n declare', b'<a><t=><b>|one:three\n'),
            ]:
                script = ('declare(){ printf "<%s>" "$@"; }; ' + setup + ' declare a=(one two) '
                          't=${| ' + toggle + '; } b=(three four); echo "|$a:$b"')
                result = self.command(shell, script)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b''))
            script = """f(){ local -A a; local -a a=(x) </dev/null/notafile; echo "survived:$?"
declare(){ echo "called:$2"; }; declare -a a=(x); }; f"""
            result = self.command(shell, script)
            self.assertEqual((result.returncode, result.stdout), (0, b'survived:1\ncalled:a\n'))
            self.assertTrue(result.stderr)

    def test_post64_declaration_operand_order(self):
        cases = [
            ('a=1; declare -n r=a; a=5 declare -a b=($((r++))); echo "$b:$a"',
             b"1:2\n"),
            ("""a=1; a=5 declare -a b=([$((a++))]="$a"); echo "${!b[*]}:${b[*]}:$a" """,
             b"1:2:2\n"),
            ("""i=0; p=$((i++)) declare -a b=([i++]=$((i++)) [i++]=$((i++))) c=($((i++)))
echo "${!b[*]}:${b[*]}:$c:$i" """, b"2 3:0 1:4:6\n"),
            ("""i=0; p=$((i++)) declare a=$((i++)) b=($((i++))) c=$((i++)) d=("$b")
echo "$a:$b:$c:$d:$i" """, b"0:1:2:1:4\n"),
            ("""a=old; a=temporary declare -a a=(new) b=("$a"); echo "$a:$b"
declare -A m=([saved]=old); m=tmp declare -A n=([v]="${m[saved]}" [w]="$m")
echo "${n[v]}:${n[w]}" """, b"new:new\nold:\n"),
            ("""a=global; f(){ local a=(local) b=("$a"); declare -ga a=(updated) c=("$a")
echo "$b:$c:$a"; }; f; echo "$a:$c" """, b"local:local:local\nupdated:local\n"),
            ("""declare(){ echo "$2:$a"; }; declare -a a=(enabled)
enable -n declare; declare -a a=(disabled); echo "$a" """,
             b"a:enabled\na=(disabled):enabled\nenabled\n"),
            ("""set -k; i=0; p=$((i++)) declare -a b=($((i++))) >/dev/null
echo "$?:$i:${b-unset}" """, b"0:2:unset\n"),
        ]
        shells = (TONARI, BASH) if bash_version() >= (5, 3) else (TONARI,)
        for shell in shells:
            for script, expected in cases:
                with self.subTest(shell=shell, script=script):
                    proc = self.command(shell, script)
                    self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                                     (0, expected, b""))
            for command, expected in [
                ('p=$((i++)) declare a=($((1/0)))', b"1:absent\n"),
                ('p=$((1/0)) declare a=($((i++)))', b"2:1\n"),
                ('declare a=(saved) b=$((1/0))', b"1:saved\n"),
            ]:
                with self.subTest(shell=shell, command=command):
                    proc = self.command(shell, "i=1; trap 'echo \"$i:${a-absent}\"' EXIT; " + command)
                    self.assertEqual((proc.returncode, proc.stdout), (1, expected))
                    self.assertIn(b"division by 0", proc.stderr)

    def test_post64_history_limit_during_prefix_expansion(self):
        source = """set -o history; history -s keep-this-entry
HISTSIZE=2 v=$((HISTSIZE=0)) /usr/bin/env >/dev/null
history | /usr/bin/grep keep-this-entry"""
        run = self.command(TONARI, source)
        self.assertEqual((run.returncode, run.stderr), (0, b''))
        self.assertIn(b'keep-this-entry', run.stdout)

    def test_post64_select_preserves_reply(self):
        source = r'''select v in first second; do printf '<%s>|%s\n' "$v" "$REPLY"; done; echo "next:$?"'''
        data = ' +1\n\v2\n2\r\n　1\n1\u00a0\n0\n'
        for shell in self.shells_for(5):
            # GNU 5.2 accepts a leading vertical tab but rejects a trailing CR.
            cr = '' if shell == BASH and bash_version() < (5, 3) else 'second'
            expected = (f'<first>| +1\n<second>|\v2\n<{cr}>|2\r\n<>|　1\n'
                        '<>|1\u00a0\n<>|0\n\nnext:1\n').encode()
            out = subprocess.run([shell, '-c', source], input=data.encode(), env=self.env,
                                 cwd=self.cwd, capture_output=True, timeout=5)
            self.assertEqual((out.returncode, out.stdout), (0, expected))

    def test_post64_job_process_labels(self):
        import re
        os.mkfifo(self.cwd / 'gate')
        os.mkfifo(self.cwd / 'cat-gate')
        command = "/bin/sh -c 'read x <gate'"
        cases = [
            (" 'left | literal'|cat", [" 'left | literal'", "cat &"]),
            (r" one\&", [r" one\& &"]),
            ("|&cat", [" 2>&1", "cat &"]),
            (" 2> err|&cat", [" 2> err 2>&1", "cat &"]),
            (" 2>&1|&cat", [" 2>&1 2>&1", "cat &"]),
            (" 2>&1|cat", [" 2>&1", "cat &"]),
            (" &> log|cat", [" &> log", "cat &"]),
            ("|cat|&cat", ["", "cat 2>&1", "cat &"]),
        ]
        for shell in self.shells_for(5):
            for suffix, stages in cases:
                with self.subTest(shell=shell, suffix=suffix):
                    setup = release_cat = ""
                    if suffix == " &> log|cat":
                        # This redirect disconnects the pipe. Keep the second
                        # member alive until jobs has printed both labels.
                        setup = "cat() { IFS= read -r token <cat-gate; command cat; }; "
                        release_cat = "echo go >cat-gate; "
                    script = (setup + command + suffix + ' & p=$!; jobs -l; ' + release_cat
                              + 'echo go >gate; wait "$p"; echo wait:$?')
                    result = self.command(shell, script)
                    lines = result.stdout.decode().splitlines()
                    self.assertEqual((result.returncode, result.stderr), (0, b''))
                    self.assertEqual(len(lines), len(stages) + 1, lines)
                    self.assertRegex(lines[0], r'Running\s+' + re.escape(command + stages[0]) + '$')
                    for line, name in zip(lines[1:-1], stages[1:]):
                        self.assertRegex(line, r'\d+\s+\| ' + re.escape(name) + '$')
                    self.assertEqual(lines[-1], 'wait:0')

    def test_post64_path_reference_and_return_diagnostics(self):
        for directory in ('one', 'two'):
            (self.cwd / directory).mkdir()
            (self.cwd / directory / 'cat').symlink_to('/bin/cat')
        for shell in self.shells_for(5):
            source = r'''unset PATH; declare -n PATH=PTH
type -P cat; cat </dev/null; echo "first:$?"
hash -r; PTH=two; type -P cat; cat </dev/null; echo "second:$?"
return wrong; echo "return:$?"'''
            run = subprocess.run([shell, '-c', source], cwd=self.cwd, env=self.env | {'PTH': 'one'},
                                 capture_output=True, timeout=5)
            self.assertEqual((run.returncode, run.stdout), (0, b'one/cat\nfirst:0\ntwo/cat\nsecond:0\nreturn:2\n'))
            self.assertIn(b'numeric argument required', run.stderr)
            self.assertIn(b"from a function or sourced script", run.stderr)

    def test_post64_completion_actions(self):
        source = r'''alias dot=:
compgen -k -A keyword do
compgen -ka do
compgen -ak do
compgen -W 'dot dot' do'''
        for shell in self.shells_for(5):
            result = self.command(shell, source)
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, b'do\ndone\ndot\ndo\ndone\ndot\ndo\ndone\ndot\ndot\n', b''))

    def test_post64_editor_following_operation(self):
        # Meta-# accepts the whole edited draft as a history comment.
        fd = self.terminal_session(editing=True)
        os.write(fd, b'v=initial; echo rea\'\'dy\r')
        self.edited_prompt_after(fd, b'ready\r\n')
        os.write(fd, b'\x1b[200~v=first\nv=second\x1b[201~\x1b#')
        os.write(fd, b'printf "<%s>\\n" "$v"\r')
        self.edited_prompt_after(fd, b'<initial>\r\n')
        # Count replacement clusters and leave the cursor on the last replacement.
        os.write(fd, b'set -o vi; echo rea\'\'dy\r')
        self.read_until(fd, b'ready\r\n')
        os.write(fd, 'v=éb́c'.encode() + b'\x1b0ll2rXlrY\r')
        os.write(fd, b'printf "<%s>\\n" "$v"\r')
        self.read_until(fd, b'<XXY>\r\n')

    def test_post64_vi_replace_after_combining_find(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"set -o vi; echo rea''dy\r")
        self.read_until(fd, b'ready\r\n')
        os.write(fd, 'v=lȩ́x'.encode() + b'\x1b0f' + '́'.encode() + b'rZ\r')
        os.write(fd, b'printf "<%s>\\n" "$v"\r')
        self.read_until(fd, b'<lZx>\r\n')

    def test_post64_complete_literal_backslash(self):
        (self.cwd / r'qa\beta').touch()
        (self.cwd / 'qabeet').touch()
        for shell in self.shells_for(5):
            for mode in (b'', b'complete -f show; '):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"show(){ printf '<%s>\\n' \"$1\"; }; " + mode + b"echo rea''dy\r")
                self.read_until(fd, b'ready\r\n')
                os.write(fd, rb'show "qa\b' + b'\t\r')
                self.read_until(fd, rb'<qa\beta>' + b'\r\n')

    def test_whole_audit_function_import_modes(self):
        functions = {"BASH_FUNC_good%%": "() { echo ok; }", "BASH_FUNC_a-b%%": "() { echo dash; }"}
        source = 'type -t good; type -t a-b; shopt -qo posix; echo "mode=$? env=${POSIXLY_CORRECT-unset}"'
        cases = [
            ([], {}, False, b"function\nfunction\nmode=1 env=unset\n", False),
            (["--posix"], {}, False, b"function\nmode=0 env=y\n", True),
            ([], {"POSIXLY_CORRECT": ""}, False, b"function\nmode=0 env=\n", True),
            ([], {"POSIX_PEDANTIC": ""}, False, b"function\nmode=0 env=y\n", True),
            (["+o", "posix"], {"POSIXLY_CORRECT": "user"}, False, b"function\nfunction\nmode=0 env=user\n", False),
            ([], {"SHELLOPTS": "posix"}, False, b"function\nfunction\nmode=0 env=y\n", False),
            ([], {}, True, b"function\nfunction\nmode=0 env=y\n", False),
            (["-p"], {}, False, b"mode=1 env=unset\n", False),
            (["--posix", "-n"], {}, False, b"", False),
        ]
        for shell in self.shells_for(5):
            for flags, options, as_sh, expected, rejected in cases:
                for entries in (functions | options, options | functions):
                    with self.subTest(shell=shell, flags=flags, keys=list(entries), as_sh=as_sh):
                        result = subprocess.run(["sh" if as_sh else shell, *flags, "-c", source],
                                                executable=shell, env=self.env | entries, cwd=self.cwd,
                                                capture_output=True, timeout=5)
                        self.assertEqual((result.returncode, result.stdout), (0, expected))
                        if rejected:
                            self.assertIn(b"error importing function definition for `a-b'", result.stderr)
                        else:
                            self.assertEqual(result.stderr, b"")

    def test_whole_audit_exec_hands_the_terminal_back(self):
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                controller, master = pty.fork()
                if controller == 0:
                    try:
                        original = os.getpgrp()
                        check_parent = 'import os; p=os.getppid(); print(int(os.getpgid(p)==p))'
                        cases = [
                            ('exec "$1" -c "import os; print(os.getpgrp())"',
                             f"{original}\n".encode()),
                            ('exec ./missing-program; "$1" -c "$2"; :', b"1\n"),
                        ]
                        for source, expected in cases:
                            result = subprocess.run(
                                [shell, "--norc", "-ic", source, "sh", sys.executable, check_parent],
                                cwd=self.cwd, env=self.env, stdin=subprocess.DEVNULL,
                                capture_output=True, timeout=4)
                            if (result.returncode, result.stdout, os.tcgetpgrp(0)) != (
                                    0, expected, original):
                                os._exit(1)
                        if shell == TONARI:
                            other_master, other_slave = pty.openpty()
                            try:
                                result = subprocess.run(
                                    [shell, "--norc", "-ic",
                                     'exec ./missing-program 2>"$1"; shopt -qo monitor; echo "$?"',
                                     "sh", os.ttyname(other_slave)],
                                    cwd=self.cwd, env=self.env, stdin=subprocess.DEVNULL,
                                    capture_output=True, timeout=4)
                                if (result.returncode, result.stdout, os.tcgetpgrp(0)) != (
                                        0, b"0\n", original):
                                    os._exit(3)
                            finally:
                                os.close(other_master)
                                os.close(other_slave)
                        os._exit(0)
                    except BaseException:
                        os._exit(2)
                try:
                    _, status = os.waitpid(controller, 0)
                    self.assertEqual(os.waitstatus_to_exitcode(status), 0)
                finally:
                    os.close(master)

    def test_whole_audit_job_control_without_controlling_terminal(self):
        command = 'case $- in *m*) echo on;; *) echo off;; esac; set -m; shopt -qo monitor'
        for shell in self.shells_for(5):
            for opts in (["-ic"], ["+m", "-ic"], ["-mi", "-c"], ["-c"]):
                with self.subTest(shell=shell, opts=opts):
                    p = subprocess.run([shell, "--noprofile", "--norc", *opts, command],
                                       start_new_session=True, stdin=subprocess.DEVNULL,
                                       env=self.env, cwd=self.cwd, capture_output=True, timeout=5)
                    self.assertEqual((p.returncode, p.stdout), (0, b"off\n"))
                    self.assertEqual(b"no job control in this shell" in p.stderr, opts != ["-c"])

    def test_split_esac_preserves_shared_input(self):
        script = b'case x in\n*) read v; echo "$v";;\nes\\\nac\n: data\necho after\n'
        path = self.cwd / "input.sh"
        path.write_bytes(script)
        for shell in (TONARI, BASH):
            for pipe in (False, True):
                with self.subTest(shell=shell, pipe=pipe), path.open("rb") as source:
                    result = subprocess.run([shell], cwd=self.cwd, env=self.env, timeout=5,
                                            capture_output=True, input=script if pipe else None,
                                            stdin=None if pipe else source)
                    self.assertEqual((result.returncode, result.stdout, result.stderr),
                                     (0, b": data\nafter\n", b""))
            result = subprocess.run([shell, "-t", path], cwd=self.cwd, env=self.env,
                                    input=b"one\n", capture_output=True, timeout=5)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"one\n", b""))

    def test_current_capture_posix_lookup(self):
        script = r'''function eval { printf "%s" shadow; }
function /bin/echo { echo wrong; }
unset a
x=${ eval "a=set"; }
printf "<%s><%s>\n" "$x" "${a-unset}"
set -o posix
x=${ eval "a=set"; }
y=${ /bin/echo right; }
printf "<%s><%s><%s>\n" "$x" "$a" "$y"'''
        for shell in ((TONARI,) if self.bash_before_53() else (TONARI, BASH)):
            with self.subTest(shell=shell):
                result = self.command(shell, script)
                self.assertEqual((result.returncode, result.stdout, result.stderr),
                                 (0, b"<shadow><unset>\n<><set><right>\n", b""))

    def test_whole_audit_shared_stdin_command_boundary(self):
        for shell in self.shells_for(5):
            for padding in (8, 800, 3600):
                for consume, expected, suffix in [
                    ("IFS= read -r line", b"ok\\data/next\n", 'ok\\data\nprintf "%s/next\\n" "$line"\n'),
                    ("/bin/cat", b"external data\n", "external data\n"),
                ]:
                    source = self.cwd / "input.sh"
                    source.write_text("if true; then\n" + "if true; then :; fi\n" * padding
                                      + consume + "\nfi\n" + suffix)
                    with self.subTest(shell=shell, padding=padding, consume=consume), source.open("rb") as script:
                        result = subprocess.run([shell], stdin=script, env=self.env, cwd=self.cwd,
                                                capture_output=True, timeout=5)
                        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_whole_audit_shared_stdin_trailing_comment_is_data(self):
        for shell in self.shells_for(5):
            for padding in (0, 12000):
                for extra in ("", "; echo closing-line"):
                    command = ("if :; then\n: 'first\nif marker\n" + "x" * padding
                               + "end'\nIFS= read -r data\nprintf '<%s>\\n' \"$data\"\nfi" + extra
                               + "\n# payload fi\necho tail\n")
                    source = self.cwd / "script"
                    source.write_text(command)
                    with self.subTest(shell=shell, padding=padding, extra=extra), source.open("rb") as script:
                        p = subprocess.run([shell], stdin=script, env=self.env, cwd=self.cwd,
                                           capture_output=True, timeout=5)
                        expected = b"<# payload fi>\n" + (b"closing-line\n" if extra else b"") + b"tail\n"
                        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, expected, b""))

    def test_second_review_job_traps_and_exec(self):
        source = """f(){ trap 'echo ERR' ERR; false; }; f; echo first:$?; false; echo last:$?
trap - ERR; trap : USR1 CONT CHLD; trap '' KILL STOP; trap"""
        signals = sorted((signal.SIGUSR1, signal.SIGCONT, signal.SIGCHLD, signal.SIGKILL, signal.SIGSTOP))
        listed = b"".join(f"trap -- '{'' if sig in (signal.SIGKILL, signal.SIGSTOP) else ':'}' {sig.name}\n".encode()
                          for sig in signals)
        for shell in self.shells_for(5):
            result = self.command(shell, source)
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, b"ERR\nfirst:1\nERR\nlast:1\n" + listed, b""))
            result = self.command(shell, """trap '' USR1; echo $$; /bin/sh -c 'echo $$'""")
            first, final = result.stdout.splitlines()
            self.assertEqual(first, final)
            result = self.command(shell, """set -x; select k in q; do break; done </dev/null; :""")
            self.assertEqual(result.stderr.count(b"+ select k in q\n"), 1)
            result = self.command(shell, """trap '' CHLD; (exit 7) & p=$!
"$1" -c 'import signal; print(signal.getsignal(signal.SIGCHLD) == signal.SIG_IGN)'
wait "$p"; echo parent:$?""", "sh", sys.executable)
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, b"True\nparent:7\n", b""))

    def test_second_review_background_shell_foreground_handoff(self):
        for shell in self.shells_for(5):
            # A separate session owns this PTY. Its controller only addresses
            # the child shell it forks and reaps here.
            controller, master = pty.fork()
            if controller == 0:
                child = os.fork()
                if child == 0:
                    os.setpgid(0, 0)
                    source = "case $- in *m*) echo monitor-on;; esac"
                    os.execve(shell, [shell, "--noprofile", "--norc", "-i", "-c", source], self.env)
                try:
                    for _ in range(200):
                        got, status = os.waitpid(child, os.WUNTRACED | os.WNOHANG)
                        if got:
                            break
                        time.sleep(.01)
                    if not got or not os.WIFSTOPPED(status) or os.WSTOPSIG(status) != signal.SIGTTIN:
                        if got and not os.WIFSTOPPED(status):
                            os._exit(2)
                        raise RuntimeError("shell did not stop for the controlling terminal")
                    os.tcsetpgrp(0, child)
                    os.kill(child, signal.SIGCONT)
                    for _ in range(200):
                        got, status = os.waitpid(child, os.WNOHANG)
                        if got:
                            os._exit(os.waitstatus_to_exitcode(status))
                        time.sleep(.01)
                finally:
                    try:
                        os.kill(child, signal.SIGKILL)
                        os.waitpid(child, 0)
                    except (ProcessLookupError, ChildProcessError):
                        pass
                    os._exit(3)
            try:
                output = self.read_until(master, b"monitor-on")
                self.assertIn(b"monitor-on", output)
            finally:
                _, status = os.waitpid(controller, 0)
                os.close(master)
            self.assertEqual(os.waitstatus_to_exitcode(status), 0)

    def test_finite_nameref_chain_has_a_depth_diagnostic(self):
        finite = "; ".join(f"declare -n ref{i}=ref{i+1}" for i in range(40))
        cases = [(finite, "ref0", b"name reference depth limit exceeded"),
                 ("declare -n first=second second=first", "first", b"circular name reference")]
        for setup, name, diagnostic in cases:
            with self.subTest(name=name):
                p = self.command(TONARI, setup + '; echo "<$' + name + '>"; echo done')
                self.assertEqual((p.returncode, p.stdout), (0, b"<>\ndone\n"))
                self.assertIn(diagnostic, p.stderr)

    def test_local_nameref_self_reference_preserves_other_scopes(self):
        source = """r=global
inner(){ local -n r=r || return; r=changed; }
outer(){ local r=outer; inner; echo "$?/$r"; }
outer; echo "$r" """
        r = self.command(TONARI, source)
        self.assertEqual((r.returncode, r.stdout), (0, b"1/outer\nglobal\n"))
        self.assertIn(b"nameref variable self references not allowed", r.stderr)
        if bash_version() >= (5, 2):
            r = self.command(BASH, source)
            self.assertEqual((r.returncode, r.stdout), (0, b"0/outer\nchanged\n"))
            self.assertIn(b"circular name reference", r.stderr)

    def test_second_review_job_statuses_and_notices(self):
        # A stopped job stays in both shells' job tables until it is resumed.
        for shell in self.shells_for(5):
            result = self.command(shell, """set -m
(exit 3) | /bin/sh -c 'read -r line; kill -STOP $$; exit 5' & p=$!
wait "$p"; jobs -l; bg %+ >/dev/null; wait "$p"; echo finished:$?""")
            rows = result.stdout.splitlines()
            self.assertEqual((result.returncode, len(rows)), (0, 3), (shell, result))
            self.assertRegex(rows[0], rb"^\[1\]\+ +\d+ Exit 3 +")
            self.assertRegex(rows[1], rb"^ +\d+ (Stopped|Suspended).*\| ")
            self.assertEqual(rows[2], b"finished:5")
            for wait in ("wait", "wait -n"):
                result = self.command(shell, "/bin/sh -c 'kill -HUP $$' & " + wait + "; echo after >&2")
                self.assertEqual(result.returncode, 0)
                self.assertEqual(len(result.stderr.splitlines()), 2, result.stderr)
                self.assertIn(b"Hangup", result.stderr.splitlines()[0])
                self.assertEqual(result.stderr.splitlines()[1], b"after")
            result = self.command(shell, "/bin/sh -c 'kill -TERM $$'; echo after >&2")
            self.assertEqual(result.stderr.splitlines()[-1], b"after")
            self.assertIn(b"Terminated", result.stderr.splitlines()[0])
            result = self.command(shell, "set -o posix; wait 2147483647; kill -0 2147483647")
            self.assertEqual(result.returncode, 1)
            self.assertIn(b"pid 2147483647 is not a child", result.stderr)
            self.assertIn(b"No such process", result.stderr)
            self.assertNotIn(b"os error", result.stderr)

        # Bash may already have reported and removed a completed job. Tonari
        # retains the completed pipeline for this first explicit listing.
        result = self.command(TONARI, """set -m
(exit 3) | (read -r line; exit 5) & p=$!
while kill -0 "$p" 2>/dev/null; do :; done
jobs -l; wait""")
        rows = result.stdout.splitlines()
        self.assertEqual((result.returncode, len(rows)), (0, 2), result)
        self.assertRegex(rows[0], rb"^\[1\]\+ +\d+ Exit 3 +")
        self.assertRegex(rows[1], rb"^ +\d+ Exit 5 +\| ")

    def test_second_review_pipe_cleanup_and_select_eof(self):
        result = self.command(TONARI, "select item in a; do break; done </dev/null >&-")
        self.assertEqual(result.returncode, 1)
        self.assertIn(b"select: write error", result.stderr)
        for shell in self.shells_for(5):
            for producer, status in ((":; echo payload", 0), ("false; echo payload", 1),
                                     ("f(){ false; echo payload; }; f", 1)):
                reader, writer = os.pipe()
                os.close(reader)
                with os.fdopen(writer, "wb") as output:
                    result = subprocess.run([shell, "-c", "trap 'printf \"cleanup:%s\\n\" \"$?\" >&2' EXIT; "
                                             + producer + "; echo extra >&2"], cwd=self.cwd,
                                            env=self.env, stdout=output, stderr=subprocess.PIPE, timeout=5)
                self.assertEqual(result.returncode, -signal.SIGPIPE)
                self.assertIn(f"cleanup:{status}\n".encode(), result.stderr)
                self.assertNotIn(b"write error", result.stderr)
                self.assertNotIn(b"extra", result.stderr)

    def test_second_review_stored_subscripts_and_quoting(self):
        from review_r2_language import verify

        env = dict(self.env, LC_ALL="en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8")
        programs = {"tonari": TONARI}
        version = subprocess.check_output([BASH, "-c", 'printf "%s.%s.%s" "${BASH_VERSINFO[@]:0:3}"'],
                                          text=True, env=env)
        if int(version.split(".")[0]) >= 5:
            programs["bash"] = BASH
        verify(programs, env, version)

    def test_second_review_option_and_variable_state(self):
        cases = [
            ("a=(one two); more=yes; unset 'a[-5]' more; echo \"$?/${a[*]}/${more-unset}\"",
             b"1/one two/unset\n"),
            ("s=ok; unset 's[-1]'; echo \"$?/$s\"; unset 's[0]'; echo \"$?/${s-unset}\"",
             b"1/ok\n0/unset\n"),
            ("export -n missing; declare -p missing 2>/dev/null; echo $?; "
             "export -n PATH; command -v cat >/dev/null; echo \"$?/${PATH+present}\"",
             b"1\n0/present\n"),
            ("set -eo pipefail -Z; printf '%s/' \"$?\"; shopt -qo pipefail; echo \"$?\"; "
             "set -u -o nonoption; echo \"$?/${absent-fallback}\"; shopt -qo nounset; echo $?",
             b"2/1\n2/fallback\n0\n"),
        ]
        for source, expected in cases:
            for shell in (TONARI, BASH):
                result = self.command(shell, source)
                self.assertEqual((result.returncode, result.stdout), (0, expected), result.stderr)

    def test_second_review_integer_whitespace(self):
        source = r"""set -- word
for whitespace in $'\v' $'\r' $'\f' $'\n'; do
  test "${whitespace}7${whitespace}" -eq 7 && test -v "${whitespace}1${whitespace}" || exit 9
  read -n "2$whitespace" v <<<abcd; printf '<%s>' "$v"
done
test '7 ' -eq 7 2>/dev/null; echo "/$?"
"""
        shells = (TONARI, BASH) if bash_version() >= (5, 3) else (TONARI,)
        for shell in shells:
            result = self.command(shell, source)
            self.assertEqual((result.returncode, result.stdout), (0, b"<ab>" * 4 + b"/2\n"), result.stderr)

    def test_null_redirect_status_uses_the_redirect_environment(self):
        source = """set -e
{fd}>"$(printf /dev/null; exit 5)"
v=$(exit 8) <"$(printf /dev/null; exit 5)"
echo "reached:${fd-unset}:${v+x}"
set +e
>"$(printf /dev/null; exit 5)"; echo output:$?
v=$(exit 8) 3>/dev/null; echo saved:$?
fd=1; 2>&"$fd" 3>"$(printf /dev/null; exit 6)"; echo ordered:$?
{fd}<missing-file; echo failed:$?"""
        for shell in self.shells_for(5):
            result = self.command(shell, source)
            self.assertEqual((result.returncode, result.stdout),
                             (0, b"reached:unset:x\noutput:5\nsaved:8\nordered:6\nfailed:1\n"), result.stderr)

    def test_deferred_descriptor_external_updates_parent_hash(self):
        source = """hash -r; fd=1; uname >/dev/null 2>&$fd; hash -t uname
hash -r; fd=no; uname >/dev/null 2>&$fd; hash -t uname
hash -p /bin/false uname; fd=1; command -p uname >/dev/null 2>&$fd; hash -t uname
PATH=/usr/bin:/bin uname >/dev/null 2>&$fd; hash -t uname 2>/dev/null; echo prefix:$?
uname(){ :; }; uname >/dev/null 2>&$fd; hash -t uname 2>/dev/null; echo function:$?"""
        result = self.command(TONARI, source)
        expected = self.command(BASH, source)
        if bash_version() >= (5, 3):
            self.assertEqual((result.returncode, result.stdout), (expected.returncode, expected.stdout))
        rows = result.stdout.splitlines()
        self.assertEqual(rows[:2], [b"/usr/bin/uname"] * 2)
        self.assertTrue(rows[2].endswith(b"/uname"))
        self.assertEqual(rows[3:], [b"prefix:1", b"function:1"])
        self.assertIn(b"ambiguous redirect", result.stderr)

    def test_second_review_redirection_expansion_context(self):
        script = """x=1; >"out$((x++))"; printf '%s/' "$x"; test -f out1 || exit 1
>file <"out$((x=1))"; printf '%s/' "$x"
>file 3<"out$((x=1))"; echo "$x"
"""
        for shell in (BASH, TONARI):
            result = self.command(shell, script)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"2/2/1\n", b""))

    def test_second_review_source_skips_unreadable_path(self):
        for name in ("first", "second"):
            (self.cwd / name).mkdir()
            (self.cwd / name / "library").write_text(f"marker={name}\n")
        bad = self.cwd / "first" / "library"
        bad.chmod(0)
        if os.access(bad, os.R_OK):
            self.skipTest("current user can read mode 000")
        for shell in (BASH, TONARI):
            result = self.command(shell, 'PATH=first:second; . library && echo "$marker"')
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"second\n", b""))

    def test_second_review_case_patterns_and_read_boundaries(self):
        script = """shopt -s expand_aliases
alias D=do
alias B='{ echo function;'
for n in 1 2; D echo "$n"; done
for ((n=3; n<4; n++)); D echo "$n"; done
f() B }; f
v=$(case x in a|x) printf x;; esac; case y in
y) printf y;; esac; echo case z in word)
echo "$v"
"""
        for shell in (BASH, TONARI):
            r = self.command(shell, script)
            self.assertEqual((r.returncode, r.stdout, r.stderr),
                             (0, b"1\n2\n3\nfunction\nxycase z in word\n", b""))

    def test_second_review_associative_edit_order(self):
        script = """declare -A a
for ((i=0;i<300;i++)); do a["prefix $i"]=v; done
printf '%s\n' "${!a[@]}"
for k in 'prefix 10' 'prefix 90' 新 🔎; do
    unset 'a[$k]'; a["$k"]=x; printf '%s\n' "${!a[@]}"
done
for ((i=0;i<200;i++)); do unset 'a[prefix '$i']'; done
printf '%s\n' "${!a[@]}" """
        ref = self.command(BASH, script)
        actual = self.command(TONARI, script)
        self.assertEqual((ref.returncode, ref.stderr), (0, b""))
        self.assertEqual((actual.returncode, actual.stdout, actual.stderr), (0, ref.stdout, b""))

    def test_associative_values_after_repeated_reads_and_slot_reuse(self):
        # These three keys share a Bash bucket. Re-adding a removed key makes it
        # newest in that bucket, while overwriting a value keeps its position.
        source = r'''declare -A a=([key-0]=one [key-2130]=two [key-6655]=three)
emit() { local IFS='|'; printf '%s/%s/%s\n' "${a[*]}" "${!a[*]}" "${a[*]:1:2}"; }
emit; emit
a[key-2130]+='雪'; emit
unset 'a[key-2130]'; a[key-2130]=new; emit
for ((i=0; i<180; i++)); do a[x$i]=$i; done
for ((i=0; i<180; i++)); do unset "a[x$i]"; done
( unset 'a[key-0]'; a[key-0]=sub; emit )
emit'''
        original = "three|two|one/key-6655|key-2130|key-0/three|two\n"
        updated = "new|three|one/key-2130|key-6655|key-0/new|three\n"
        expected = (original * 2 + "three|two雪|one/key-6655|key-2130|key-0/three|two雪\n"
                    + updated + "sub|new|three/key-0|key-2130|key-6655/sub|new\n" + updated)
        self.compare(source, 0, expected.encode(), minimum=4)

    def test_associative_key_and_value_order_after_mixed_length_edits(self):
        self.compare(r"""declare -A m
a=ééééééé; b=${a}雪
m[k0]=one; m[k237]=two; m[k642]=three
emit() { local IFS='|'; printf '%s/%s\n' "${!m[*]}" "${m[*]}"; }
emit
m[k0]=ONE; emit
unset 'm[k0]'; m[k0]=again; emit
m["$a"]=short; m["$b"]=long
for ((i=0;i<400;i++)); do m[tmp$i]=$i; done
for ((i=0;i<400;i++)); do unset "m[tmp$i]"; done
keys=("${!m[@]}"); vals=("${m[@]}")
for i in "${!keys[@]}"; do [[ ${m[${keys[i]}]} == "${vals[i]}" ]] || exit 1; done
printf '%s/%s/%s\n' "${#keys[@]}" "${m[$a]}" "${m[$b]}"
( unset 'm[$a]'; m["$b"]=child; [[ ${#m[@]} == 4 && ${m[$b]} == child ]] ) || exit 1
printf '%s/%s\n' "${m[$a]}" "${m[$b]}" """, 0,
                     b"k642|k237|k0/three|two|one\nk642|k237|k0/three|two|ONE\n"
                     b"k0|k642|k237/again|three|two\n5/short/long\nshort/long\n", minimum=4)

    def test_second_review_posix_function_prefix(self):
        for shell in (BASH, TONARI):
            for builtin, expected in [('eval :', 'g'), ('. /dev/null', 'g'), (':', 'p')]:
                script = "set -o posix; x=g; f(){ x=p " + builtin + '; echo "$x"; }; x=pre f; echo "$x"'
                r = self.command(shell, script)
                self.assertEqual((r.returncode, r.stdout, r.stderr), (0, f"p\n{expected}\n".encode(), b""))

    def test_second_review_path_and_implicit_indices(self):
        for shell in (BASH, TONARI):
            for setting, message in [('unset PATH', b'No such file or directory'), ('PATH=', b'command not found')]:
                r = self.command(shell, setting + '; no_such_tonari_test_command')
                self.assertEqual((r.returncode, r.stdout), (127, b''))
                # GNU 5.2 treats an empty PATH like unset for this diagnostic.
                if shell == BASH and bash_version() < (5, 3):
                    message = b'No such file or directory'
                self.assertIn(message, r.stderr)
            r = self.command(shell, '[[ ${BASH_VERSINFO[-1]} == "${BASH_VERSINFO[5]}" && -n ${BASH_VERSINFO[-1]} ]]')
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b'', b''))

    def test_printf_overflowing_literal_quote_fields(self):
        source = r"""printf 'head\n[%.9223372036854775825Q]/[%s]\n' 'a b' next
echo "status:$?"
printf -v out '[%9223372036854775825q][%.9223372036854775825b]' 'a b' text
echo "status:$?/$out" """
        for shell in (TONARI, BASH) if bash_version() >= (5, 3) else (TONARI,):
            result = self.command(shell, source)
            self.assertEqual((result.returncode, result.stdout),
                             (0, b"head\n[a\\ b]/[next]\nstatus:1\nstatus:1/[a\\ b][]\n"), result.stderr)
            self.assertEqual(result.stderr.count(b"9223372036854775825"), 3, result.stderr)

    def test_second_review_printf_merged_output(self):
        cases = [
            (r"%d\n", b"ERR\n5\n6\nERR\n1\n"),
            ("%d,", b"ERR\nERR\n5,6,1,"),
            (r"%d\n%d,", b"ERR\n5\nERR\n6,1\n0,"),
        ]
        import re
        for shell in (BASH, TONARI):
            for fmt, expected in cases:
                r = self.command(shell, 'printf "$1" "5x" 6 "1e3" 2>&1', 'shell', fmt)
                output = re.sub(rb"[^\n]*?printf: [^\n]+: invalid number", b"ERR", r.stdout)
                self.assertEqual((r.returncode, output, r.stderr), (1, expected, b""))

    def test_printf_b_commits_each_operand_after_its_warnings(self):
        source = r"""printf 'head\nkept%b%n|%b\n' 'aa\nbb\x' n 'cc\ndd\x' 2>&1
echo "/$n/"
printf '<%8.3b>after' 'a\tb\cdead'; echo /
echo -e one 'ab\tcd\cz' nope"""
        for shell in (BASH, TONARI):
            run = self.command(shell, source)
            # Both shells identify printf but use different diagnostic prefixes.
            lines = [line.split(b"printf: ", 1)[-1] for line in run.stdout.split(b"\n")]
            self.assertEqual((run.returncode, lines, run.stderr), (0, [
                b"head", br"missing hex digit for \x", b"keptaa",
                br"missing hex digit for \x", br"bb\x|cc", br"dd\x",
                b"/16/", b"<     a\tb/", b"one ab\tcd",
            ], b""))

    def test_echo_and_printf_after_stdout_reopens(self):
        source = r"""exec 3>&1 1>&-
printf 'lost=%b\n' 'alpha\tbeta' 2>/dev/null; a=$?
echo -e left right 2>/dev/null; b=$?
exec 1>&3 3>&-
echo reopened "$a" "$b"
printf '[%s] %s\n' ok again"""
        for shell in (BASH, TONARI):
            run = self.command(shell, source)
            self.assertEqual((run.returncode, run.stdout, run.stderr),
                             (0, b"reopened 1 1\n[ok] again\n", b""))

    def test_second_review_shell_level_at_exec(self):
        cases = [
            ("/usr/bin/printenv SHLVL", b"0"),
            ("/usr/bin/printenv SHLVL; :", b"1"),
            ("SHLVL=3; exec /usr/bin/printenv SHLVL", b"2"),
            ("SHLVL=3; SHLVL=9 /usr/bin/printenv SHLVL", b"2"),
            ("/usr/bin/printenv SHLVL >/dev/stdout", b"1"),
            ("(SHLVL=4; exec /usr/bin/printenv SHLVL)", b"4"),
            ("(echo $(exec /usr/bin/printenv SHLVL))", b"1"),
            ("(exec /usr/bin/printenv SHLVL) | cat", b"1"),
            ("{ exec /usr/bin/printenv SHLVL; } & wait", b"0"),
            ("{ /usr/bin/printenv SHLVL; }", b"1"),
            ("if :; then /usr/bin/printenv SHLVL; fi", b"1"),
            ("case x in x) /usr/bin/printenv SHLVL;; esac", b"1"),
            ("true && /usr/bin/printenv SHLVL", b"0"),
            ("echo $(/usr/bin/printenv SHLVL)", b"0"),
            ("echo $(SHLVL=9 /usr/bin/printenv SHLVL)", b"8"),
            ("echo $(echo ok | /usr/bin/printenv SHLVL)", b"1"),
            ("f(){ /usr/bin/printenv SHLVL; }; echo $(f)", b"0"),
            ("level(){ /usr/bin/printenv SHLVL; }; compgen -C level 2>/dev/null", b"0"),
            ("SHLVL='3 '; exec /usr/bin/printenv SHLVL", b"0"),
            ("unset SHLVL; level=4; declare -n SHLVL=level; exec /usr/bin/printenv level", b"3"),
        ]
        for shell in self.shells_for(5):
            for command, level in cases:
                r = self.command(shell, command)
                self.assertEqual((r.returncode, r.stdout.strip(), r.stderr), (0, level, b""), (shell, command))
            for command, level, error in [
                ("readonly SHLVL; exec /usr/bin/printenv SHLVL", b"1", b"SHLVL: readonly variable"),
                ("SHLVL=1001; exec /usr/bin/printenv SHLVL", b"1", b"shell level (1000) too high"),
            ]:
                r = self.command(shell, command)
                self.assertEqual((r.returncode, r.stdout.strip()), (0, level))
                self.assertIn(error, r.stderr)
            r = self.command(shell, "unset SHLVL; export levels=4; declare -n SHLVL='levels[0]'; "
                                    "exec /usr/bin/printenv levels 'levels[0]'")
            self.assertEqual((r.returncode, r.stdout, r.stderr), (1, b"", b""))
            r = self.command(shell, 'exec -c /usr/bin/printenv SHLVL')
            self.assertEqual((r.returncode, r.stdout, r.stderr), (1, b"", b""))

    def test_second_review_dynamic_stack_and_exported_locals(self):
        for shell in (BASH, TONARI):
            script = """pushd / >/dev/null
DIRSTACK=(ignored kept); printf '<%s>' "${DIRSTACK[@]}"
DIRSTACK+=(extra); dirs +1
declare -a DIRSTACK=([1]=replaced); dirs +1
unset DIRSTACK; DIRSTACK=(ordinary value); printf '<%s>' "${DIRSTACK[@]}"; dirs +1
export marker=outer; f(){ local marker; /usr/bin/printenv marker; marker=; /usr/bin/printenv marker; }
f; echo "$marker"
compgen -A arrayvar BASH_ARG"""
            r = self.command(shell, script)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0,
                b"</><kept>kept\nreplaced\n<ordinary><value>replaced\nouter\n\nouter\nBASH_ARGC\nBASH_ARGV\n", b""))
            for decl in ("declare -i n=1/0", "f(){ local -i n=1/0; }; f", "declare a[1/0]=x"):
                r = self.command(shell, decl + "; printf unexpected")
                self.assertEqual((r.returncode, r.stdout, bool(r.stderr)), (1, b"", True))
            r = self.command(shell, 'declare a[-1]=v; echo $?; declare -p a')
            self.assertEqual((r.returncode, r.stdout, bool(r.stderr)), (0, b"1\ndeclare -a a=()\n", True))

    def test_second_review_pattern_options_by_context(self):
        for name in ("a1", "b1", ".c1"):
            (self.cwd / name).touch()
        for shell in (BASH, TONARI):
            script = """shopt -s extglob nocasematch
x=abcabc; printf '<%s>' "${x^^@(a|b)}" "${x^^!(a)}"
GLOBIGNORE=a1; compgen -G '*1' | sort; printf '<%s>' *1
HISTIGNORE='@(echo a|echo b)'; history -s 'echo a'; history -s 'echo A'; history -s 'echo c'
history | sed -E 's/^ *[0-9]+ +//'"""
            r = self.command(shell, script)
            # Bash 5.2 completion does not inherit dotglob from GLOBIGNORE.
            dot = b".c1\n" if shell == TONARI or bash_version() >= (5, 3) else b""
            self.assertEqual((r.returncode, r.stdout, r.stderr),
                             (0, b"<ABcABc><aBCaBC>" + dot + b"a1\nb1\n<.c1><b1>echo A\necho c\n", b""))

    def test_second_review_parameter_pattern_locale(self):
        self.env["LC_ALL"] = "C"
        utf8 = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        script = r"""LC_ALL="$1"; v=éa; printf '<%s>' "${v#?}" "${v#[[:alpha:]]}" "${v//[[:alpha:]]/X}" "${v^^[[:alpha:]]}"
LC_ALL=C; printf '<%s>' "${v#[[:alpha:]]}"
v='xa\'; p='[a]\'; printf '<%s>' "${v/%$p/Z}" "${v//$p/Z}" """
        for shell in (BASH, TONARI):
            r = self.command(shell, script, "shell", utf8)
            self.assertEqual((r.returncode, r.stdout, r.stderr),
                             (0, "<a><a><XX><ÉA><éa><xZ><xa\\>".encode(), b""))

    def test_second_review_seekable_stdin_last_argument(self):
        script = self.cwd / "script"
        script.write_bytes(b"echo old\n:\nprintf '<%s>' \"$_\"\ntrue\nprintf '<%s>' \"$_\"\nx=1\nx=2\nprintf '<%s>' \"$_\"\n")
        for shell in (BASH, TONARI):
            with script.open("rb") as fd:
                result = subprocess.run([shell], cwd=self.cwd, env=self.env, stdin=fd,
                                        capture_output=True, timeout=5)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"old\n<:><true><>", b""))

    def test_second_review_inherited_closed_standard_descriptors(self):
        for fd in range(3):
            source = f"exec 9>&{fd}"
            for shell in (TONARI, BASH):
                with self.subTest(fd=fd, shell=shell):
                    r = subprocess.run([shell, "-c", source], env=self.env, cwd=self.cwd,
                                       capture_output=True, preexec_fn=lambda: os.close(fd), timeout=5)
                    self.assertNotEqual(r.returncode, 0)
                    control = self.command(shell, f"exec {fd}<>/dev/null; {source}")
                    self.assertEqual(control.returncode, 0, control.stderr)
        path = self.cwd / "large-group"
        path.write_text("{\n#" + "x" * 32768 + "\n: 4<&0; echo status=$?\n}\n")
        for shell in (BASH, TONARI):
            r = subprocess.run([shell, path], env=self.env, cwd=self.cwd, capture_output=True,
                               preexec_fn=lambda: os.close(0), timeout=5)
            self.assertEqual((r.returncode, r.stdout), (0, b"status=1\n"), r.stderr)

    def test_second_review_builtin_operands(self):
        for script, output in [
            ("f(){ :; }; unset -fn f; type -t f; echo $?", b"1\n"),
            ("set -- base; set -o '' -Z >/dev/null; echo \"$?/$1\"; "
             "set -o - -Z >/dev/null; echo \"$?/$1\"", b"2/base\n2/base\n"),
            ("cat <<$\"EOF\"\nline\nEOF\nprintf done\n", b"line\ndone"),
        ]:
            for shell in (TONARI, BASH):
                r = self.command(shell, script)
                self.assertEqual((r.returncode, r.stdout), (0, output), (shell, script, r.stderr))
        utf8 = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        for shell in ((TONARI, BASH) if bash_version() >= (5, 3) else (TONARI,)):
            # Reset OPTIND when switching explicit option lists in the differential check.
            # Without a reset, results vary between GNU Bash builds.
            r = self.command(shell, 'getopts abc o -abc; getopts abc o -abc; OPTIND=1; getopts xyz o -x; echo "$?/$o/$OPTIND"')
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"0/x/2\n", b""))
            r = self.command(shell, """LC_ALL="$1"; printf '%.1Q/' é; printf '%d/' ''; echo $?
printf '%d/'; echo $?""", "shell", utf8)
            self.assertEqual((r.returncode, r.stdout), (0, b"$'\\303'/0/1\n0/0\n"), r.stderr)

        r = self.command(TONARI, 'getopts abc o -abc; getopts abc o -abc; getopts xyz o -x; echo "$?/$o/$OPTIND"')
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"0/x/2\n", b""))

    def test_scaling_multiline_readers_leave_following_input(self):
        source = ("a=(\n" + "entry\n" * 300 +
                  ")\nx=$(\n:\necho one\n); y=\"first\nsecond\"\n" +
                  "(\n" + "x=$((1))\n" * 300 + "echo \"$x\"\n)\n" +
                  "a0=ab\\\ncd\n" +
                  "read -r v\nfrom-stdin\necho \"${#a[@]}/$x/$a0/$v\"\n")
        for shell in (BASH, TONARI):
            proc = subprocess.run([shell], input=source.encode(), capture_output=True,
                                  cwd=self.cwd, env=self.env, timeout=5)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                             (0, b"1\n300/one/abcd/from-stdin\n", b""))

    def test_scaling_array_updates_keep_declaration_and_callback_scope(self):
        script = r"""declare -A m=([k]=old); a=(two 2 three)
f() { local -A m=([k]=inner); declare -g 'm[k]=new'; echo "${m[k]}"; }
f; declare 'a[a[1]]=third'; declare 'a[0]+=!'; echo "${a[*]}/${m[k]}"
cb() { if [[ $1 == 3 ]]; then a[0]=changed; fi; }
mapfile -O3 -t -c1 -C cb a <<<$'next\nlast'
echo "${a[*]}"
declare -ia n=([0]=2); n[0]="${n[0]}3"; echo "${n[0]}"
declare -A h=([k]=x); for i in 1 2 3; do h[k]="${h[k]}y"; done; echo "${h[k]}"
"""
        for shell in self.shells_for(5):
            proc = self.command(shell, script)
            # Bash redirects this element assignment into the local despite -g.
            scopes = b"new\ntwo! 2 third/old" if shell == BASH else b"inner\ntwo! 2 third/new"
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                             (0, scopes + b"\nchanged 2 third next last\n23\nxyyy\n", b""))

    def test_scaling_unicode_spans_and_required_suffix(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        script = r"""shopt -s extglob; s=; for ((i=0;i<130;i++)); do s+=雪桜; done
for p in '+(雪|桜)z' '*[[:digit:]]' '雪*1' '*ァ' '+(雪)桜'; do
v=${s}1z; printf '<%s>\n' "${v//$p/R}" "${v/%$p/R}" "${v##$p}" "${v%%$p}"
done
shopt -s nocasematch; s=${s}K; echo "${s//*k/ok}"
"""
        ref = self.command(BASH, script)
        result = self.command(TONARI, script)
        self.assertEqual((ref.returncode, ref.stderr), (0, b""))
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, ref.stdout, b""))
        mismatch = self.command(TONARI, "s=aaa; [[ $s == !(z)*!(z)*[y] ]]")
        self.assertEqual(mismatch.returncode, 1)

    def test_scaling_incomplete_escape_in_pattern(self):
        script = r"""p='*\'; printf -v s '%0300d' 0; s=${s//0/\\}
for option in -u -s; do
    shopt "$option" nocasematch
    v=${s//$p/X}; x=${s##$p}; [[ $s == $p ]]; echo "$? ${#v} ${#x}"
done
p='*\\'; v=${s//$p/X}; x=${s##$p}; echo "$v ${#x}" """
        self.compare(script, 0, b"1 300 300\n1 300 300\nX 0\n")

    def test_scaling_erasedups_tracks_trim_delete_and_import(self):
        (self.cwd / "history-data").write_text("aa\nbb\naa\n")
        script = r"""HISTSIZE=6; HISTCONTROL=erasedups
history -s one; history -s two; history -s one; history -r history-data
history -s zz; history -d 2; history -s aa
history | sed -E 's/^ *[0-9]+ +//'
history -c; history -s one; history -s one; history | sed -E 's/^ *[0-9]+ +//'"""
        ref = self.command(BASH, script)
        proc = self.command(TONARI, script)
        self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (ref.returncode, ref.stdout, ref.stderr))
        self.assertIn(b"aa\n", proc.stdout)

    def test_scaling_pattern_edges_and_braces(self):
        script = r"""shopt -s extglob
printf -v pad '%0300d' 0; s="a${pad}b1z"
for p in '*z' '[a-z]*z' '*[0-9]' '[0-9]*' '+(a|b)z' '+([0-9])b' '*(a|b)z'; do
printf '<%s>\n' "${s#$p}" "${s##$p}" "${s%$p}" "${s%%$p}" "${s//$p/X}" "${s/%$p/X}"
done
shopt -s nocasematch; echo "${s//*Z/ok}"
printf '%s\n' {outer,{one,two}} {unclosed{inner,a} {x{1..2},y}
"""
        ref = self.command(BASH, script)
        proc = self.command(TONARI, script)
        self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (ref.returncode, ref.stdout, ref.stderr))

    def test_array_evaluation_append_keeps_scope_and_partial_writes(self):
        self.compare("""declare -A m=([old]=one); m+=([new]=two [old]+=!)
a=(2 4); a+=([a[0]]=six [-1]+=!); declare -n ref=a; ref+=([4]=eight)
f() { local -A m=([inner]=x); m+=([new]=y); echo "${m[inner]}${m[new]}"; }
f; printf '%s/%s/%s/%s/%s\\n' "${m[old]}" "${m[new]}" "${a[0]}" "${a[2]}" "${a[4]}"
declare -ia nums=(2); nums+=([1]='nums[0]+3'); echo "${nums[*]}"
""", 0, b"xy\none!/two/2/six!/eight\n2 5\n", minimum=5)

    def test_array_evaluation_declare_global_append_with_local_shadow(self):
        self.compare("""declare -A m=([outer]=old)
f() { local -A m=([inner]=here); declare -gA m+=([new]=yes); echo "${m[inner]}/${m[new]-absent}"; }
f; echo "${m[outer]}/${m[new]}"
""", 0, b"here/absent\nold/yes\n", minimum=5)

    def test_array_evaluation_partial_append_before_error(self):
        script = """a=(old); trap 'echo "${a[*]}"' EXIT
a+=([1]=first [-99]=invalid)"""
        for shell in self.shells_for(minimum=5):
            with self.subTest(shell=shell):
                proc = self.command(shell, script)
                expected_status = 0 if shell == BASH and self.bash_before_53() else 1
                self.assertEqual(proc.returncode, expected_status)
                self.assertEqual(proc.stdout, b"old first\n")
                self.assertTrue(proc.stderr.strip())

    def test_array_evaluation_completion_observes_child_state(self):
        self.compare("""v=parent; wl='${v:=wrong}'; unset side
out=$(compgen -W '${side:=child} literal' -- ch); echo "$out/${side-unset}"
cur=ab; words='ab abc space'; COMPREPLY=( $(compgen -W "$words" -- "$cur") ); echo "${COMPREPLY[*]}"
out=$(compgen -W x -- unavailable); echo "$?:$out"
compgen() { v=local; echo from-function; }; out=$(compgen -W a); echo "$v/$out"
""", 0, b"child/unset\nab abc\n1:\nparent/from-function\n", minimum=5)

    def test_array_evaluation_group_isolation(self):
        self.compare("""x=parent; ( x=child; :; exit 17 ); printf '%s/%s\\n' "$?" "$x"
( false; exit ); echo "$?"
echo() { printf '[%s]' "$1"; }; ( echo child ); printf '\\n'
unset -f echo; ( printf '%s\\n' hi ) >file; cat file
( printf -v x %s changed ); printf '%s\\n' "$x"
( printf '%s' "$BASH_SUBSHELL" ); echo
""", 0, b"17/parent\n1\n[child]\nhi\nparent\n1\n", minimum=5)

    def test_array_evaluation_output_signal_stays_in_child(self):
        reader, writer = os.pipe()
        os.close(reader)
        self.addCleanup(os.close, writer)
        for shell in (BASH, TONARI):
            with (self.cwd / "output").open("wb") as file:
                for fd, setup, payload, sig in (
                    (writer, "", "hi", signal.SIGPIPE),
                    (file, "ulimit -f 1; ", "a" * 8192, signal.SIGXFSZ),
                ):
                    with self.subTest(shell=shell, signal=sig):
                        script = setup + f"( echo {payload} ); echo survived_$? >&2"
                        proc = subprocess.run([shell, "-c", script], stdout=fd, stderr=subprocess.PIPE,
                                              cwd=self.cwd, env=self.env, timeout=5)
                        self.assertEqual(proc.returncode, 0)
                        self.assertEqual(proc.stderr.splitlines()[-1], f"survived_{128 + sig}".encode())

    def test_array_evaluation_medium_here_input(self):
        self.compare("""printf -v s '%16384s' ''; s+=end
cb() { IFS= read -r extra; echo "$1/${#2}/$extra"; }
mapfile -t -c 1 -C cb a <<EOF
$s
second
EOF
mapfile -t -n1 a <<<"$s"; echo "${#a[0]}"
readarray -t -u 3 a 3<<<other <<<"$s"; echo "${a[0]}"
""", 0, b"0/16387/second\n16387\nother\n", minimum=4)

    def test_quoted_star_reads_dynamic_separator_once_on_fallback(self):
        self.compare("""a=hello
alias left=v right=v
RANDOM=1234; first=$RANDOM; next=$RANDOM
unset IFS; declare -n IFS=RANDOM
RANDOM=1234; value="L${a[*]}R"; unset -n IFS; after=$RANDOM
[[ $value == LhelloR && $after == "$next" ]] && echo scalar
declare -n IFS=RANDOM
RANDOM=1234; value="L${BASH_ALIASES[*]}R"; unset -n IFS; after=$RANDOM
[[ $value == Lv[0-9]vR && $after == "$next" ]] && echo aliases
IFS=,; printf '%s\\n' "L${BASH_ALIASES[*]}R"
""", 0, b"scalar\naliases\nLv,vR\n", minimum=5)

    def test_array_evaluation_case_snapshot_and_quotes(self):
        self.env["LC_ALL"] = "C.UTF-8"
        self.compare(r"""s=abc; case $s in a*) s=zzz ;;& abc) echo old;; esac
s=abc; case $s in z|${x:=abc}) echo "$x";; esac
s="a'b"; eval "v=${s@Q}"; echo "$v"; eval "${s@A}"; echo "$s"
s='line\nend'; printf '%s\n' "${s@E}"
s=éΑİ; echo "${s^^}/${s,,}"
""", 0, "old\nabc\na'b\na'b\nline\nend\nÉΑİ/éαi\n".encode(), minimum=5)

    def test_shell_paths_capture_queries(self):
        self.compare("""mkdir -p real; ln -s real link; cd link
a=$(pwd); b=$(pwd -P); echo "${a##*/} ${b##*/}"
x=$(command -v printf); echo "$x $?"
x=$(type -t no-such-r7-name); echo "<$x> $?"
f() { :; }; x=$(type -t f); echo "$x"
type() { echo override; }; x=$(type -t ls); echo "$x"
command() { echo override2; }; x=$(command -v printf); echo "$x"
pwd() { echo override3; }; x=$(pwd); echo "$x"
""", 0, b"link real\nprintf 0\n<> 1\nfunction\noverride\noverride2\noverride3\n")

    def test_shell_paths_helper_isolation(self):
        self.compare("""set -- outside; a=original; n=100; count=0
f() { local a=$1; if [ "$a" = "x y" ]; then echo "$a"; else echo no; fi; }
x=$(f 'x y'); printf '<%s,%s,%s>\\n' "$x" "$a" "$1"
g() { local n=$(($1 + 1)); echo "$n"; }; x=$(g 12); echo "$x $n"
x=$(g 'count++'); echo "$x $count"
h() { if [[ $1 == foo* ]]; then echo yes; else echo no; fi; }
echo "$(h foobar) $(h no)"
""", 0, b"<x y,original,outside>\n13 100\n1 0\nyes no\n")

    def test_shell_paths_expansions(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        self.compare("""printf -v pad '%1100s' ''; s=雪${pad}🐟${pad}桜
echo "${s:1101:1} ${s: -1102:1} ${s:1101:-1101}"
a=(x '' z); IFS=雪; echo "${a[*]}"; unset 'a[1]'; echo "${a[*]}"; printf '%s ' "${!a[@]}"; echo
s=ababa; echo "${s//ab/\\&} ${s#a*b} ${s%*ba}"
s=abcd; unset v; echo "${s/${v:=ab}/X} $v"
shopt -s nocasematch; for v in a7X aX; do case $v in A*[0-9]*x) echo yes;; *) echo no;; esac; done
v=old; case "$v" in old) v=new; echo 1;;& old) echo 2;; esac
""", 0, "🐟 🐟 🐟\nx雪雪z\nx雪z\n0 2 \n&&a aba aba\nXcd ab\nyes\nno\n1\n2\n".encode(), minimum=5)

    def test_shell_paths_completions_and_wait(self):
        (self.cwd / "bin").mkdir()
        self.compare("""PATH=$PWD/bin:/usr/bin:/bin
rm -f bin/r7cmd; touch bin/r7cmd; chmod +x bin/r7cmd
compgen -c r7cmd
chmod -x bin/r7cmd; compgen -c r7cmd; echo $?
rm bin/r7cmd; mkdir bin/r7cmd; compgen -c r7cmd; echo $?
rmdir bin/r7cmd; ln -s /bin/ls bin/r7cmd; compgen -c r7cmd
exec 3< <(echo ready; exit 7); p=$!; read -ru3 v; wait "$p"; echo "$?:$v"
""", 0, b"r7cmd\n1\n1\nr7cmd\n7:ready\n", minimum=5)

    def test_shell_paths_folded_glob_and_prompt(self):
        self.compare(r"""mkdir -p inner; cd inner
touch a A.TXT .A.txt aZZtxt
shopt -s nocaseglob
printf '<%s>' a*.txt; echo
shopt -s dotglob; printf '<%s>' *.TXT; echo
p='\w'; HOME=$PWD; echo "${p@P}"
HOME=/; PROMPT_DIRTRIM=1; [[ ${p@P} == */inner ]] && echo path
""", 0, b"<A.TXT>\n<.A.txt><A.TXT>\n~\npath\n", minimum=5)

    def test_shell_paths_read_restores_offset_before_assignment(self):
        (self.cwd / "records").write_text("first\nkey\nlast\n")
        self.compare("""shopt -u assoc_expand_once; declare -A a; exec 3<records
IFS= read -ru3 'a[$(IFS= read -ru3 v; printf %s "$v")]'
IFS= read -ru3 tail; printf '%s/%s' "${a[key]}" "$tail"
""", 0, b"first/last", minimum=5)

    def test_shell_paths_fields_and_formats(self):
        self.compare("""printf 'a:b::c:d:e:f:g:h:i:j:\\nsecond\\n' >records
{ IFS=: read -r a b c d e f g h; read -r next; } <records
echo "$a|$c|$h|$next"
printf '<%+08d><%08x><%08X><%08o><%08.3d>\\n' -3 31 31 8 9
v=x; declare -p v; f() { local v=L; declare -p v; }; f; declare -p v
""", 0, b"a||g:h:i:j:|second\n<-0000003><0000001f><0000001F><00000010><     009>\ndeclare -- v=\"x\"\ndeclare -- v=\"L\"\ndeclare -- v=\"x\"\n", minimum=5)

    def test_runtime_review_cached_lengths_and_references(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        self.compare('''s=abc; out=${#s}; echo "$out"
s=雪; out=${#s}; echo "$out"
f() { local s="🐟🐟"; echo "${#s}"; }; f; echo "${#s}"
printf -v s %s xy; echo "${#s}"; IFS= read -r s <<<z; echo "${#s}"
target=first; declare -n ref=target chain=ref; copy=$chain; chain=second
echo "$copy $target"; a=(first); declare -n indexed='a[0]'; indexed=next; echo "$indexed"
''', 0, b"3\n1\n2\n1\n2\n1\nfirst second\nnext\n", minimum=5)

    def test_runtime_review_braces_and_loop_snapshot(self):
        self.compare('''printf '<%s> ' pre_{x,{a,b}_{1..2},z}_end; echo
v=X; printf '<%s> ' {a,}${v} {,b} "q"{x,y}; echo
a=(one two); for x in "${a[@]}"; do echo "$x"; a=(changed); done
''', 0, b"<pre_x_end> <pre_a_1_end> <pre_a_2_end> <pre_b_1_end> <pre_b_2_end> <pre_z_end> \n<aX> <X> <b> <qx> <qy> \none\ntwo\n")

    def test_runtime_review_loop_rechecks_braces_and_positional_arguments(self):
        self.compare('''set -- starting; echo "$_"
for i in 1 2 3 4 5 6; do
    case "$i" in 4) set +B;; 5) set -B;; esac
    set -- pre{a,b}_{1..2}; printf '<%s/%s/%s> ' "$#" "$1" "$_"; shift
done
echo; set --; echo "$_"
''', 0, b"starting\n" + b"<4/prea_1/preb_2> " * 3
             + b"<1/pre{a,b}_{1..2}/pre{a,b}_{1..2}> " + b"<4/prea_1/preb_2> " * 2 + b"\n--\n")

    def test_runtime_review_patterns_recheck_options_and_path_boundaries(self):
        self.compare('''mkdir -p sub/nest
touch sub/a1.txt sub/a2.txt sub/A3.txt sub/nest/a1.txt
GLOBIGNORE='sub/a[13]*.txt'
printf '<%s> ' sub/*.txt sub/nest/*.txt; echo
shopt -s nocaseglob; printf '<%s> ' sub/*.txt sub/nest/*.txt; echo
shopt -u nocaseglob; printf '<%s> ' sub/*.txt; echo
for ((i=0;i<72;i++)); do p="^(ok|$i)$"; [[ ok =~ $p ]] || exit 1; done
p='('; [[ ok =~ $p ]] 2>/dev/null; echo "$?"
''', 0, b"<sub/A3.txt> <sub/a2.txt> <sub/nest/a1.txt> \n<sub/a2.txt> <sub/nest/a1.txt> \n<sub/A3.txt> <sub/a2.txt> \n2\n", minimum=5)

    def test_runtime_review_arithmetic_fallback(self):
        self.compare('''x=0; v=2; for i in 1 2 3; do ((x += (v*3+7)^(i>>1))); done; echo "$x"
v='++calls'; calls=0; for i in 1 2; do n=$((v+1)); echo "$n $calls"; done
a=0; v=$((0 && ++a)); v=$((1 ? 5 : ++a)); echo "$a $v"
echo $((2**3**2))
''', 0, b"37\n2 1\n3 2\n0 5\n512\n")

    def test_runtime_review_current_capture_effects(self):
        source = '''i=2; set -- "one two"; x=${ echo "v_$i" "$1"; }; echo "$x"
x=${ echo "$((++i))"; }; echo "$x $i"
x=${ printf -v changed %s yes; }; echo "<$x> $changed"
x=${ printf 'abc%n' count; }; echo "$x $count"
echo() { printf '[%s]' "$*"; }; x=${ echo hi; }; printf '%s' "$x"'''
        expected = b"v_2 one two\n3 3\n<> yes\nabc 3\n[hi]"
        for shell in ((TONARI,) if self.bash_before_53() else (TONARI, BASH)):
            with self.subTest(shell=shell):
                result = self.command(shell, source)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_readonly_helper_uses_callee_arguments_and_restores_locals(self):
        self.compare(r'''set -- outside
v=parent; p=parent
normalize() { local v="$1"; case "$v" in v*) echo "$v";; *) echo "v$v";; esac; }
strip() { local p="$1"; if [ -n "$p" ]; then printf '%s\n' "${p#/}"; else echo empty; fi; }
printf '<%s>\n' "$(normalize 'a b')" "$(normalize v)" "$(strip /ok)" "$(strip '')"
echo "$1 $v $p"
function [ { return 1; }
echo "$(strip /ok)"
unset -f '['
shopt -s nocasematch
echo "$(normalize Vyes)"
observe() { local v="$1"; case "$v" in *) echo "$BASH_SUBSHELL";; esac; }
echo "$(observe ok)"
''', 0, b"<va b>\n<v>\n<ok>\n<empty>\noutside parent parent\nempty\nVyes\n1\n")

    def test_compiled_parameter_patterns_and_conditional_options(self):
        self.compare(r'''shopt -s extglob
a=(foofoo-ffoo foo fo '雪fo')
printf '<%s>\n' "${a[@]//+(f|fo|foo)/X}"
printf '<%s>\n' "${a[@]##+(foo|fo)}"
match() { [[ $1 == @(foo|bar)_+([0-9]) ]]; }
match foo_71; echo "$?"; match FOO_7; echo "$?"
shopt -s nocasematch; match FOO_7; echo "$?"
s=''; set -- "${s:+words}" "${s:-a b}"; printf '<%s>\n' "$@"
''', 0, b"<X-X>\n<X>\n<X>\n<\xe9\x9b\xaaX>\n<-ffoo>\n<>\n<>\n<\xe9\x9b\xaafo>\n0\n1\n0\n<>\n<a b>\n", minimum=4)

    def test_utf8_scalar_length_at_block_boundaries(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        self.compare("""for w in 1022 1023 1024 1025 8192; do
printf -v s '%*s' "$w" x; s+=🐟雪; echo "${#s}"
done""", 0, b"1024\n1025\n1026\n1027\n8194\n")

    def test_query_prefers_executable_and_completion_rechecks_permissions(self):
        first = self.cwd / "first"
        second = self.cwd / "second"
        for directory in (first, second):
            directory.mkdir()
            (directory / "probe").touch()
        (second / "probe").chmod(0o700)
        self.env["PATH"] = f"{first}:{second}:/bin:/usr/bin"
        script = '''command -v probe; type -t probe; compgen -c pr | /usr/bin/grep -x probe | /usr/bin/head -1
/bin/chmod 600 "$1/probe"
command -v probe; type -t probe
type -aP probe >/dev/null; echo all=$?
compgen -c pr | /usr/bin/grep -x probe; echo completion=$?
/bin/chmod 700 "$1/probe"
command -v probe'''
        expected = f"{second}/probe\nfile\nprobe\n{first}/probe\nfile\nall=1\ncompletion=1\n{second}/probe\n".encode()
        for shell in self.shells_for():
            (second / "probe").chmod(0o700)
            proc = self.command(shell, script, "bench", str(second))
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, expected, b""))

    def test_keyword_operands_beyond_bitset_and_quoted_spelling(self):
        filler = " ".join(["x"] * 70)
        self.compare("f() { printf '<%s:%s:%s>\\n' \"$one\" \"$two\" \"$#\"; }\n"
                     "set -k\nf one=1 " + filler + " two=2 'quoted=yes'\n"
                     "set +k\nf one=1 two=2", 0, b"<1:2:71>\n<::2>\n")

    def test_memory_here_inputs_preserve_fd_observers(self):
        self.compare(r'''IFS=: read -ra a <<< 'a:b'
printf '<%s>\n' "${a[@]}"
read -rd : x <<< 'ab:cd'; echo "$?:$x"
read -rN 4 x <<< 'a b:c'; echo "$?:$x"
read -rn 8 x <<< 'ab'; echo "$?:$x"
exec 3<<<outer
read -ru3 x <<< inner; echo "$x"
cb() { IFS= read -r x; echo "callback:$x"; }
mapfile -C cb -c 1 a <<'END'
one
two
END
echo "first=${a[0]}"
''', 0, b"<a>\n<b>\n0:ab\n0:a b:\n0:ab\nouter\ncallback:two\nfirst=one\n\n", minimum=4)

    def test_here_input_uses_selected_descriptor_and_restores_it(self):
        self.compare(r"""exec 3<<<$'outer\nnext'
read -ru3 x 3<<<first; echo "$?:$x"
read -ru3 x <<<ignored; echo "$?:$x"
mapfile -tu3 a 3<<'EOF'
inner
more
EOF
echo "$?:${a[*]}"
readarray -tu3 a <<<ignored; echo "$?:${a[*]}"
read -r x <<<'a\b' 2>&2; printf '%s:%s\n' "$?" "$x"
""", 0, b"0:first\n0:outer\n0:inner more\n0:next\n0:a\\b\n")

    def test_here_input_continuation_through_long_record(self):
        self.compare(r"""printf -v tail '%08192d' 7
data=$'head\\\n'"$tail"$'end\nextra'
IFS= read x <<<"$data" && [[ $x == "head${tail}end" ]] || exit 1
unset x
IFS= read -u3 x 3<<<"$data" && [[ $x == "head${tail}end" ]]
""", 0)

    def test_mapfile_checks_every_input_descriptor(self):
        for name, options in (("mapfile", "-tu9 -u0"), ("readarray", "-tu0 -u 9 -u3 -c1 -C echo")):
            source = f"""a=(before keep); exec 3<<<more
{name} {options} a <<<ignored; echo "$?:${{a[*]}}"
read -ru3 rest; echo "$?:$rest" """
            for shell in self.shells_for():
                with self.subTest(shell=shell, name=name):
                    result = self.command(shell, source)
                    self.assertEqual((result.returncode, result.stdout), (0, b"1:before keep\n0:more\n"))
                    self.assertIn(f"{name}: 9: invalid file descriptor".encode(), result.stderr)
        self.compare("""mapfile -tu0 -u0 a <<<first; echo "$?:${a[*]}"
readarray -tu3 -u0 a 3<<<ignored <<<second; echo "$?:${a[*]}" """, 0, b"0:first\n0:second\n")

    def test_final_mapfile_callback_reads_redirected_fd_and_installs_exit_trap(self):
        # fd 3 becomes valid only on redirection. The trap must see restored stdout.
        source = r"""cb() {
    read -ru3 extra; echo "$1/$2/$?/$extra"
    trap 'echo "exit:$?:${a[*]}"' EXIT
}
mapfile -tu3 -c1 -C cb a 3<<<$'foo\nbar\nbaz\nqux' >out"""
        for shell in self.shells_for():
            with self.subTest(shell=shell):
                (self.cwd / "out").unlink(missing_ok=True)
                result = self.command(shell, source)
                self.assertEqual((result.returncode, result.stdout, result.stderr),
                                 (0, b"exit:0:foo baz\n", b""))
                self.assertEqual((self.cwd / "out").read_bytes(), b"0/foo/0/bar\n1/baz/0/qux\n")

    def test_bounded_mapfile_here_input_and_shared_offset(self):
        self.compare(r"""a=(left old right)
mapfile -tn1 -s1 -O1 a <<<$'skip\nnew\nunused'
echo "$?:${!a[*]}:${a[*]}"
exec 3<<<$'skip\nnewer\nkeep\nlast' 4<&3
readarray -tn1 -s1 -O1 -u3 a
echo "$?:${!a[*]}:${a[*]}"
read -ru4 line; echo "$?:$line"
read -ru3 line; echo "$?:$line"
""", 0, b"0:0 1 2:left new right\n0:0 1 2:left newer right\n0:keep\n0:last\n")

    def test_simple_lists_in_path_filters_and_folded_extglob(self):
        self.env["LC_ALL"] = "C"
        self.compare("""mkdir -p tree; touch tree/a tree/b tree/c
GLOBIGNORE='tree/[ab]'; printf '%s\n' tree/*
shopt -s nocasematch
[[ Abba == +([ab]) ]]; echo "$?"
[[ cab == +([ab]) ]]; echo "$?"
rm -r tree""", 0, b"tree/c\n0\n1\n")

    def test_folded_class_distinguishes_turkish_dotted_i(self):
        self.env["LC_ALL"] = "tr_TR.UTF-8"
        proc = self.command(TONARI, """shopt -s nocasematch; p='+([i])'
for ch in I i; do [[ $ch == $p ]]; echo "$?"; done""")
        self.assertEqual((proc.stdout, proc.returncode), (b"1\n0\n", 0))

    def test_static_conditional_rechecks_locale_after_first_use(self):
        locales = subprocess.check_output(["locale", "-a"], text=True).splitlines()
        utf8 = next((name for name in locales if name.lower().replace("-", "") in
                     ("en_us.utf8", "c.utf8")), None)
        if utf8 is None:
            self.skipTest("requires an installed UTF-8 locale")
        script = """f() { [[ $1 == +([a-ú]) ]]; }
pattern='+([a-ú])'
for LC_ALL in C "$1" C "$1"; do
    f é; cached=$?
    [[ é == $pattern ]]; direct=$?
    [[ $cached == "$direct" ]] || exit 1
done"""
        for shell in self.shells_for():
            tested = self.command(shell, script, "bench", utf8)
            self.assertEqual((tested.stdout, tested.stderr, tested.returncode), (b"", b"", 0))

    def test_short_here_input_reports_descriptor_exhaustion(self):
        for name in ("read -r x", "mapfile -t x"):
            for limit, expected in [(4, b"1:\n"), (5, b"0:ok\n")]:
                source = f'ulimit -n {limit}; {name} <<<ok; echo "$?:$x"'
                with self.subTest(builtin=name, limit=limit):
                    tested = self.command(TONARI, source)
                    self.assertEqual((tested.returncode, tested.stdout), (0, expected))
                    self.assertEqual(bool(tested.stderr), limit == 4)

    def test_counted_read_rewinds_to_next_utf8_character(self):
        (self.cwd / "words").write_text("雪a\n🐟b\nxyz", encoding="utf-8")
        proc = self.command(TONARI, """exec 3<words
IFS= read -ru3 -n1 x; echo "$?:$x"
IFS= read -ru3 -n4 x; echo "$?:$x"
IFS= read -ru3 -n1 x; echo "$?:$x"
IFS= read -ru3 x; echo "$?:$x"
IFS= read -ru3 -n8 x; echo "$?:$x" """)
        self.assertEqual((proc.returncode, proc.stdout.decode(), proc.stderr),
                         (0, "0:雪\n0:a\n0:🐟\n0:b\n1:xyz\n", b""))

    def test_closed_builtin_stdout_reports_only_attempted_writes(self):
        shells = (TONARI,) if self.bash_before_53() else (BASH, TONARI)
        for shell in shells:
            for command in ("printf %s hi", "printf '%05d' 7", "pwd", "umask -p",
                            "hash", "alias a=text; alias", "dirs", "times", "x=1; declare -p x",
                            "export -p", "type -t pwd", "shopt -p", "f(){ :; }; declare -f f",
                            "hash -p /bin/ls mark; hash -t mark", "complete -W yes mark; complete -p mark"):
                with self.subTest(shell=shell, command=command):
                    proc = self.command(shell, command + " >&-; exit $?")
                    self.assertEqual((proc.returncode, proc.stdout), (1, b""))
                    self.assertEqual(len(proc.stderr.splitlines()), 1, proc.stderr)
            for command in ("alias", "printf %s ''", "printf -v value %s hi", "umask 022",
                            "shopt -q promptvars", "complete -W yes mark"):
                proc = self.command(shell, command + " >&-; exit $?")
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"", b""))

    def test_simple_and_nested_alias_parameters(self):
        self.compare("""shopt -s expand_aliases
alias show='printf %s "${v}"'
alias nested='printf "<%s>" "$(show)"'
for v in 'two words' '*'; do eval nested; done
set -o posix
v=changed; eval nested
alias show='printf %s again'; eval nested
""", 0, b"<two words><*><changed><again>")

    def test_function_name_order_tracks_live_definitions(self):
        self.compare("""fn_z() { :; }; fn_a() { :; }; fn_b() { :; }
compgen -A function fn_
unset -f fn_b; fn_m() { :; }; fn_a() { echo updated; }
compgen -A function fn_; fn_a
export -f fn_m fn_a
export -fp | sed -n '/^declare -fx fn_/p'
declare -F | sed -n '/ fn_/p'
set | sed -n '/^fn_[amz] ()/s/ .*//p'
""", 0, b"fn_a\nfn_b\nfn_z\nfn_a\nfn_m\nfn_z\nupdated\n"
        b"declare -fx fn_a\ndeclare -fx fn_m\n"
        b"declare -fx fn_a\ndeclare -fx fn_m\ndeclare -f fn_z\nfn_a\nfn_m\nfn_z\n",
                     minimum=4)

    def test_large_variable_table_visibility_and_environment(self):
        self.compare("""for ((i=0;i<1000;i++)); do printf -v "p_$i" %s "$i"; done
q_z=last; q_a=first; q_m=middle; unset q_m; echo "${!q_*}"
q_b=added; unset q_z; echo "${!q_*}"
g() { local q_c=local; echo "${!q_*}"; }; g; echo "${!q_c*}"
export ANSWER=outer
f() { local ANSWER=inner; /bin/sh -c 'echo "$ANSWER"'; }
f; /bin/sh -c 'echo "$ANSWER"'; unset ANSWER; /bin/sh -c 'echo "${ANSWER-missing}"'
""", 0, b"q_a q_z\nq_a q_b\nq_a q_b q_c\n\ninner\nouter\nmissing\n")

    def test_scalar_exports_after_variable_table_growth(self):
        env = dict(self.env, QA_PARENT="original")
        source = r'''
show() { /bin/sh -c 'echo "${QA_PARENT-none}/${QA_NEW-none}"'; }
for ((i=0;i<1000;i++)); do printf -v "p_$i" %s "$i"; done
QA_NEW=private; QA_PARENT=updated; show
export -n QA_PARENT; show
set -a; QA_NEW=public; set +a; show
f() { local QA_NEW=inner; show; }
f; show
unset QA_NEW; show
'''
        for shell in self.shells_for(4):
            run = subprocess.run([shell, "-c", source], cwd=self.cwd, env=env,
                                 capture_output=True, timeout=5)
            self.assertEqual((run.returncode, run.stdout, run.stderr),
                             (0, b"updated/none\nnone/none\nnone/public\nnone/inner\nnone/public\nnone/none\n", b""))

    def test_repeated_scalar_assignments_keep_attributes(self):
        self.compare("""a=ab; b=; declare -u upper=old; declare -i n=0
f() { for k in one two; do b="$a"; upper=$a; n=$1; done; }
f 2+3; echo "$b $upper $n"
declare -n ref=a; ref=$b; a+=$a; echo "$ref"
set -a; b=$a; /bin/sh -c 'echo "$b"'
""", 0, b"ab AB 5\nabab\nabab\n", minimum=5)

    def test_repeated_function_arguments_and_plain_locals(self):
        self.compare("""show() { printf '<%s>' "$@"; echo; }
f() { local a=first a+=x empty=; show "$a" "$1" "$empty" "${late:=two words}" "$late"; }
f 'one two'; unset late; f '*'
n=outside; f2() { local n=inner; export check=$n; /bin/sh -c 'echo "$check"'; }
f2; echo "$n"
""", 0, b"<firstx><one two><><two words><two words>\n<firstx><*><><two words><two words>\ninner\noutside\n")

    def test_local_listing_and_special_scope_restore(self):
        self.compare("""f() { local z=1 a=2 m=3; local -p; }
f
PATH=/usr/bin:/bin; GLOBIGNORE='*.bak'; BASH_COMPAT=4.4
g() { local PATH=/bin GLOBIGNORE='*.tmp' BASH_COMPAT=5.1;
      printf '%s %s %s\\n' "$PATH" "$GLOBIGNORE" "$BASH_COMPAT"; }
g; printf '%s %s %s\\n' "$PATH" "$GLOBIGNORE" "$BASH_COMPAT"
""", 0, b'declare -- a="2"\ndeclare -- m="3"\ndeclare -- z="1"\n/bin *.tmp 5.1\n/usr/bin:/bin *.bak 4.4\n', minimum=5)

    def test_repeated_arithmetic_reads_live_elements(self):
        self.compare("""a=(2 6); i=0
f() { ((a[i]+=1)); ((v+=(i*3+7)^(i>>1))); }
v=0; f; i=1; f; a[1]='3+4'; f; i=-1; f
echo "${a[@]} / $v"
( i=0; f; echo "${a[0]}" ); echo "${a[0]}"
declare -A a2=([other]=3); name=other
g() { ((a2[$name]+=2)); }; g; g; echo "${a2[other]}"
""", 0, b"3 9 / 22\n4\n3\n7\n", minimum=4)

    def test_inline_compound_terminators(self):
        for header, end in (("{ :", "; }"), ("if :; then", "; fi"),
                            ("for item in x; do", "; done"), ("case x in x)", " ;; esac")):
            close = end.split()[-1]
            body = ("shopt -s expand_aliases\n" + header + "\n: <<'END'\n"
                    + (f":; {close} >false-close\n" * 64) + "END\n"
                    + "alias after='printf alias'\n" + "v=ok\n" * 250
                    + "printf '%s' \"$v\"" + end + " 2>&1 >result\n"
                    + "after; cat result; test ! -e false-close\n")
            (self.cwd / "unit.sh").write_text(body)
            for shell in self.shells_for():
                for command in (body, ". ./unit.sh"):
                    with self.subTest(close=close, shell=shell, sourced=command != body):
                        p = self.command(shell, command)
                        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"aliasok", b""))

    def test_associative_field_cache(self):
        (self.cwd / "hit-one").touch()
        source = r"""declare -A m=(['space key']='a b' [p]='hit-*' [blank]='' [雪]='冬')
declare -n ref=m
dump() { printf 'k<%s>\n' "${!m[@]}"; printf 'v<%s>\n' "${ref[@]}"; }
dump; m['space key']=updated; dump
unset 'm[blank]'; m[new]='x:y'; IFS=:; dump
printf 'field<%s>\n' ${ref[@]}; (m[new]=sub; dump); dump
alias one=live; printf 'live<%s>\n' "${BASH_ALIASES[@]}"; unalias one
alias two=changed; printf 'live<%s>\n' "${BASH_ALIASES[@]}"
"""
        p = self.command(TONARI, source)
        self.assertEqual((p.returncode, p.stderr), (0, b""))
        for line in (b"v<a b>", b"v<>", b"v<updated>", b"field<hit-one>", b"field<x>",
                     b"field<y>", b"v<sub>", b"live<live>", b"live<changed>"):
            self.assertIn(line, p.stdout.splitlines())
        if BASH in self.shells_for(minimum=5):
            ref = self.command(BASH, source)
            self.assertEqual((ref.returncode, ref.stdout, ref.stderr), (0, p.stdout, b""))

    def test_background_trap_listing(self):
        # Bash 5.3 prints dispositions ignored on entry. Earlier versions differ.
        for shell in ((TONARI,) if self.bash_before_53() else (TONARI, BASH)):
            for mask in range(4):
                signals = (("INT", signal.SIGINT), ("QUIT", signal.SIGQUIT))
                def setup():
                    for i, (_, sig) in enumerate(signals):
                        signal.signal(sig, signal.SIG_IGN if mask & (1 << i) else signal.SIG_DFL)
                for posix in (False, True):
                    opts = ["--posix"] if posix else []
                    prefix = "" if posix else "SIG"
                    def listing(explicit):
                        lines = []
                        for i, (name, _) in enumerate(signals):
                            ignored = mask & (1 << i) or explicit
                            if ignored or posix:
                                action = "''" if ignored else "-"
                                lines.append(f"trap -- {action} {prefix}{name}\n")
                        return "".join(lines)
                    code = ("trap -p >/dev/null; (trap -p INT QUIT; trap '' INT QUIT; "
                            "trap -p INT QUIT; trap - INT QUIT; trap -p INT QUIT) & wait")
                    p = subprocess.run([shell, *opts, "-c", code], env=self.env, cwd=self.cwd,
                                       preexec_fn=setup, capture_output=True, timeout=5)
                    with self.subTest(shell=shell, mask=mask, posix=posix):
                        self.assertEqual((p.returncode, p.stdout, p.stderr),
                                         (0, (listing(False) + listing(True) + listing(False)).encode(), b""))

    def test_bulk_listing_format(self):
        self.compare("hash -p /bin/echo mark; mark >/dev/null; hash", 0,
                     b"hits\tcommand\n   1\t/bin/echo\n")
        self.compare("for ((i=0;i<11;++i)); do pushd -n /tmp >/dev/null; done; dirs -v +10",
                     0, b"10  /tmp\n")
        self.compare("f(){ :; }; g(){ :; }; export -f f; readonly -f f; declare -ft f; export -fp",
                     0, b"f () \n{ \n    :\n}\ndeclare -frtx f\n", minimum=5)

    def test_bulk_listing_errors(self):
        commands = ("complete -F _f one; complete -p", "f(){ :; }; declare -f",
                    "f(){ :; }; export -f f; export -fp", "dirs -v",
                    "hash -p /bin/ls mark; hash", "trap : USR2; trap -p")
        for code in commands:
            with self.subTest(code=code):
                p = self.command(TONARI, code + " >&-")
                self.assertEqual((p.returncode, p.stdout), (1, b""))
                self.assertEqual(len(p.stderr.splitlines()), 1, p.stderr)
        self.compare("complete -p >&-; echo $?", 0, b"0\n")

    def test_listing_diagnostic_order(self):
        cases = [
            ("shopt -p nullglob __absent dotglob", b"shopt -u nullglob", b"shopt -u dotglob", 1),
            ("x=ok; declare -p x __absent x", b'declare -- x="ok"', b'declare -- x="ok"', 1),
            ("hash -p /bin/ls mark; hash -t mark __absent mark", b"mark\t/bin/ls", b"mark\t/bin/ls", 1),
            ("complete -W yes mark; complete -p mark __absent mark", b"complete -W 'yes' mark",
             b"complete -W 'yes' mark", 1),
            ("alias mark=yes; alias mark __absent mark", b"alias mark='yes'", b"alias mark='yes'", 1),
            ("type printf __absent pwd", b"printf is a shell builtin", b"pwd is a shell builtin", 1),
            ("command -V printf __absent pwd", b"printf is a shell builtin", b"pwd is a shell builtin", 0),
        ]
        for shell in (BASH, TONARI):
            for script, first, last, status in cases:
                with self.subTest(shell=shell, command=script):
                    proc = self.command(shell, "{ " + script + "; } 2>&1")
                    lines = proc.stdout.splitlines()
                    self.assertEqual((len(lines), proc.stderr), (3, b""))
                    self.assertEqual((lines[0], lines[2]), (first, last))
                    self.assertIn(b"__absent", lines[1])
                    if shell == BASH and script.startswith("type ") and self.command(BASH, 'echo "${BASH_VERSINFO[0]}"').stdout.strip() == b"3":
                        status = 0
                    self.assertEqual(proc.returncode, status)
            # declare -f skips a missing function silently but returns failure.
            proc = self.command(shell, "f(){ :; }; declare -f f __absent f 2>&1")
            self.assertEqual((proc.returncode, proc.stdout.count(b"f ()"), proc.stderr), (1, 2, b""))
            self.assertNotIn(b"__absent", proc.stdout)

    def test_literal_brace_products(self):
        source = r"""IFS=_; printf '<%s>\n' head p_{-02..02..2}_{c..a..2} {9..11}{0..1} end
n=0; printf '[%s]' {1..2}$((++n)){1..2}; echo "/$n" """
        self.compare(source, 0,
                     b"<head>\n<p_-02_c>\n<p_-02_a>\n<p_000_c>\n<p_000_a>\n<p_002_c>\n<p_002_a>\n"
                     b"<90>\n<91>\n<100>\n<101>\n<110>\n<111>\n<end>\n[111][122][231][242]/4\n", minimum=4)

        suffix = "_.-" * 1024
        script = 'set -- keep p{9..11}{-01..01}' + suffix + '; printf "%s\\0" "$@"'
        expected = ["keep"] + [
            f"p{left}{right}{suffix}" for left in range(9, 12) for right in ("-01", "000", "001")
        ]
        self.compare(script, 0, b"".join(w.encode() + b"\0" for w in expected), minimum=4)

    def test_indexed_listing_round_trip(self):
        source = r"""a=(); a[7]=''; a[9]=$'q"\n雪'; printf -v pad '%06000d' 0; a[2000]="$pad"
line=$(declare -p a); unset a; eval "$line"
printf '%s/%s/%s/%s' "${!a[*]}" "${a[7]}" "${a[9]}" "${#a[2000]}" """
        self.compare(source, 0, '7 9 2000//q"\n雪/6000'.encode())

    @unittest.skipUnless(sys.platform == "darwin", "Darwin file ACLs")
    def test_path_lookup_skips_acl_only_executable(self):
        first = self.cwd / "first"
        second = self.cwd / "second"
        for directory in (first, second):
            directory.mkdir()
            cmd = directory / "acl-command"
            cmd.write_text("#!/bin/sh\nprintf 'ran\\n'\n")
            cmd.chmod(0o700)
        cmd = first / "acl-command"
        cmd.chmod(0o600)
        import pwd
        subprocess.run(["chmod", "+a", pwd.getpwuid(os.getuid()).pw_name + " allow execute", cmd], check=True)
        self.assertTrue(os.access(cmd, os.X_OK))
        self.env["PATH"] = f"{first}:{second}"
        self.compare("set +h; type -P acl-command; acl-command", 0,
                     os.fsencode(second / "acl-command") + b"\nran\n")

    def test_command_cache_observes_permissions_and_new_names(self):
        directory = self.cwd / "bin"
        directory.mkdir()
        self.env["PATH"] = str(directory)
        cmd = directory / "probe-alpha"
        cmd.touch(mode=0o700)
        fd = self.terminal_session(editing=True)

        def complete(prefix, expected):
            os.write(fd, prefix + b"\t@")
            self.read_until(fd, b"@")
            os.write(fd, b"\x0c")
            self.read_until(fd, PROMPT + expected + b"@")
            os.write(fd, b"\x03")
            self.read_until(fd, PROMPT)

        complete(b"probe-al", b"probe-alpha ")
        cmd.chmod(0o600)
        complete(b"probe-al", b"probe-al")
        cmd.chmod(0o700)
        target = self.cwd / "target"
        (directory / "probe-link").symlink_to(target)
        complete(b"probe-li", b"probe-li")
        target.touch(mode=0o700)
        complete(b"probe-li", b"probe-link ")
        target.unlink()
        complete(b"probe-li", b"probe-li")
        if os.geteuid() != 0:
            directory.chmod(0o100)
            try:
                complete(b"probe-al", b"probe-al")
            finally:
                directory.chmod(0o700)
        cmd.rename(directory / "probe-beta")
        complete(b"probe-al", b"probe-al")
        complete(b"probe-be", b"probe-beta ")

    def test_command_completion_through_path_aliases(self):
        for shell in self.shells_for(5):
            with self.subTest(shell=shell), tempfile.TemporaryDirectory() as root:
                work = Path(root)
                for dirname, filename in (("first", "zzcmd-a"), ("other", "zzcmd-b")):
                    directory = work / dirname
                    directory.mkdir()
                    (directory / filename).touch(mode=0o700)
                # Same number and length of names, same mtime, different inodes.
                mtime = (work / "first").stat().st_mtime_ns
                os.utime(work / "other", ns=(mtime, mtime))
                (work / "alias").symlink_to("first")
                script = """PATH=first:other:alias:first
compgen -c zzcmd-
compgen -c zzcmd-
EXECIGNORE='first/*'
compgen -c zzcmd-
/bin/rm alias && /bin/ln -s other alias
compgen -c zzcmd-
/bin/mv other/zzcmd-b other/zzcmd-c
compgen -c zzcmd-
/bin/chmod 600 other/zzcmd-c
compgen -c zzcmd- || echo none
"""
                p = subprocess.run([shell, "-c", script], cwd=work, env=self.env,
                                   capture_output=True, timeout=5)
                self.assertEqual((p.returncode, p.stderr, p.stdout.splitlines()), (0, b"",
                    [b"zzcmd-a", b"zzcmd-b", b"zzcmd-a", b"zzcmd-a"] * 2
                    + [b"zzcmd-b", b"zzcmd-a", b"zzcmd-b", b"zzcmd-b",
                       b"zzcmd-c", b"zzcmd-c", b"none"]))
                if os.geteuid() != 0:
                    parent = work / "restricted"
                    parent.mkdir()
                    (parent / "link").symlink_to("../first")
                    try:
                        access = """PATH=first:restricted/link
compgen -c zzcmd-
/bin/chmod 600 restricted
compgen -c zzcmd-
"""
                        p = subprocess.run([shell, "-c", access], cwd=work, env=self.env,
                                           capture_output=True, timeout=5)
                        self.assertEqual((p.returncode, p.stderr, p.stdout),
                                         (0, b"", b"zzcmd-a\n" * 3))
                    finally:
                        parent.chmod(0o700)

    def test_function_source_after_changing_arg0(self):
        source = "shopt -s extdebug\na() { :; }\nBASH_ARGV0=changed\nb() { :; }\ndeclare -F a b"
        for shell in self.shells_for(minimum=5):
            with self.subTest(shell=shell):
                expected = (b"a 2 environment\nb 4 environment\n"
                            if shell == BASH and self.bash_before_53()
                            else b"a 2 initial\nb 4 changed\n")
                result = self.command(shell, source, "initial")
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_path_lookup_reuses_overflow_storage(self):
        directory = Path(*(["x" * 150] * 4))
        (self.cwd / directory).mkdir(parents=True)
        command = self.cwd / directory / "pick"
        command.write_text("#!/bin/sh\necho found\n")
        command.chmod(0o700)
        self.env["PATH"] = f"{directory}/missing:absent:{directory}"
        self.compare("set +h; type -P pick; pick", 0, os.fsencode(directory / "pick") + b"\nfound\n")

    def test_declaration_failures_leave_scope_and_attributes_intact(self):
        source = """x=outer
f() { local a=ok; X=2 eval 'local -p a'; local -n x=123 2>/dev/null; x=changed; }
f; echo "$x"; readonly r=text; declare -a r 2>/dev/null; echo "$? $r"
declare -n ref; { ref+=(one); } 2>/dev/null; declare -p ref"""
        for shell in self.shells_for(minimum=5):
            result = self.command(shell, source)
            # Bash 5.2 allows declare -a to change a readonly scalar's type.
            readonly_status = b"0" if shell == BASH and self.bash_before_53() else b"1"
            expected = b'declare -- a="ok"\nchanged\n' + readonly_status + b' text\ndeclare -a ref=([0]="one")\n'
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_posix_prefix_on_redirected_special_builtin(self):
        self.compare("""set -o posix; declare -i x=1
x=1+2 : >/dev/null; declare -p x""", 0, b'declare -ix x="3"\n', minimum=5)

    def test_read_count_utf8_leaves_next_record(self):
        for option in ("-n", "-N"):
            result = subprocess.run([TONARI, "-c",
                f'read -r {option} 1 x; a=$?; read -r y; printf "%s|%s" "$a" "$y"'],
                env=self.env, input=b"\xffnext\n", capture_output=True, timeout=3)
            self.assertEqual((result.returncode, result.stdout), (0, b"1|next"))

    def test_fc_latest_explicit_index_and_history_suffix(self):
        result = self.command(TONARI, """history -s first; history -s 'second tail'
fc -ln 2 2; history -p '!$-suffix'""")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, b"\t second tail\ntail-suffix\n", b""))

    def test_printf_attached_and_repeated_variable_options(self):
        self.compare("""printf -vx '%s' one; printf -v x -vy -- '%s' two
printf '<%s><%s>' "$x" "$y"; printf -- '-v%s' ok""", 0, b"<one><two>-vok", minimum=5)

    def test_conditional_umask_uses_initial_permissions(self):
        script = """for initial in 077 777; do umask "$initial"; umask a+X && umask; done
umask 777; umask u+x,g+X && umask; umask a+st && umask"""
        result = self.command(TONARI, script)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, b"0066\n0777\n0677\n0677\n", b""))
        if not self.bash_before_53():
            self.compare(script, 0, result.stdout)

    def test_function_loop_control_follows_compat_level(self):
        for command in ("break", "continue"):
            code = f'f() {{ {command}; }}; for i in 1 2; do f; echo "$?:$i"; done'
            self.compare("set -o posix; " + code, 0, b"0:1\n0:2\n", minimum=5)
            self.compare("BASH_COMPAT=4.3; " + code, 0, b"", minimum=5)

    def test_repeated_arithmetic_reads_live_variable_bound(self):
        self.compare("""n=6; for ((i=0;i<n;i+=2)); do echo "$i"; ((n--)); done
n=4; declare -n bound=n; for ((i=4;i>=bound;i-=3)); do echo "$i"; done
for ((i=0;i<10;i+=010)); do echo "$i"; done""", 0, b"0\n2\n4\n0\n8\n", minimum=5)

    def test_history_trim_keeps_numbers_and_timestamp_pairs(self):
        source = """HISTSIZE=300; for ((i=0;i<1900;i++)); do history -s "row $i"; done
history -d 1602; history -w saved; history 1; head -n 2 saved; tail -n 1 saved"""
        self.compare(source, 0, b" 1899  row 1899\nrow 1600\nrow 1602\nrow 1899\n", minimum=5)

    def test_excessive_braces_fail_before_command_runs(self):
        for word in ("{1..5000000000}", "a{5000000000..1}", "{1..5000000000..2}x",
                     "{1..65536}{a,b}{1..9}", "{a,b}" * 21):
            result = self.command(TONARI, "touch sentinel " + word)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(b"brace expansion exceeds word limit", result.stderr)
            self.assertFalse((self.cwd / "sentinel").exists())

        padded = "{" + "0" * 2047 + "1..32769}"
        result = self.command(TONARI, "touch sentinel " + padded)
        self.assertEqual(result.returncode, 1)
        self.assertIn(b"brace expansion exceeds byte limit", result.stderr)
        self.assertFalse((self.cwd / "sentinel").exists())

    def test_printf_count_writes_through_a_command_prefix(self):
        source = r"""x=old; y=outer
x=new y=temp printf 'foo%n' x; echo ":$?:$x:$y"
x=new builtin printf 'x%n' x; echo ":$?:$x"
x=new command printf -v text 'abc%n%d%n' x 12 x; echo "$?:$x:$text"
a=(left right); a=temp printf 'XY%n' a; echo ":${a[*]}"
declare -n r=x
x=temp printf 'abc%n' r; echo ":$x"
v=$(x=temp printf 'ok%n' x; echo ":$x"); echo "$v:$x" """
        self.compare(source, 0, b"foo:0:3:outer\nx:0:1\n0:5:abc12\nXY:2 right\nabc:5\nok:2:5\n")

    def test_printf_count_keeps_prefix_visible_to_later_references(self):
        self.compare("""x=old; declare -n r=x
x=t printf 'a%nb%n' x r; echo ":$?:$x"
x=t builtin printf -v r 'ab%nc' x; echo ":$?:$x"
x=t command printf 'a%nb%n' x x; echo ":$?:$x" """,
                     0, b"ab:0:1\n:0:2\nab:0:2\n")

    def test_printf_count_prefix_keeps_outer_effects(self):
        self.compare("""x=1; x=3 printf -v 'a[x++]' 'a%n' x; echo "$x:${!a[*]}"
a=(left right); declare -n n='a[1]'
a=t printf 'a%nb%n' a n; echo ":$?:${a[*]}"
declare -n r=x; x=t printf -v 'r[i++]' 'ab%nc' x; echo "$x:$i"
x=3 printf -v 'r[x++]' 'ab%nc' x; echo "$x"
declare -n trace=BASH_XTRACEFD
BASH_XTRACEFD=1 printf 'x%ny%n' BASH_XTRACEFD trace; echo "alive:$?:$BASH_XTRACEFD" """,
                     0, b"2:1\nab:0:1 2\n2:1\n3\nxyalive:0:1\n")

    def test_printf_count_rejects_unassignable_references(self):
        for decl in ("declare -n r='a[-1]'", "declare -n r"):
            source = decl + r"""
printf 'a%nb' r; echo ":$?"
printf -v text 'c%nd' r; echo "$text:$?"
v=$(printf 'e%nf' r); echo "$v:$?" """
            for shell, status in ((TONARI, 1), (BASH, 0)):
                run = self.command(shell, source)
                self.assertEqual(run.stdout, f"ab:{status}\ncd:{status}\nef:{status}\n".encode())
                self.assertTrue(run.stderr)

    def test_printf_failed_warning_flush_stops_later_counts(self):
        for shell in (BASH, TONARI):
            run = self.command(shell, r"""printf '%d\n%n' a n b m c p >&-
echo "$?/$n/${m-unset}/${p-unset}" """)
            self.assertEqual(run.stdout, b"1/2/unset/unset\n", run.stderr)
            self.assertEqual(run.stderr.count(b"write error"), 1, run.stderr)

    def test_printf_repeated_warning_flush_preserves_tail(self):
        run = self.command(TONARI, r"""printf '%1024d\nZ%n' $(printf 'bad n %.0s' {1..160})
echo ":$?/$n" """)
        self.assertEqual(run.stdout, (b"0".rjust(1024) + b"\nZ") * 160 + b":1/1026\n")
        self.assertEqual(run.stderr.count(b"invalid number"), 160)

    def test_readonly_printf_count_signals_failure(self):
        result = self.command(TONARI, """readonly n=9; printf '%n' n 2>/dev/null; echo "$? $n" """)
        self.assertEqual((result.returncode, result.stdout), (0, b"1 9\n"))

    def test_clock_flags_use_shell_timezone_and_prompt_octets_form_utf8(self):
        source = r"""export TZ=Asia/Tokyo; printf '%(%-s|%z|%-z|%-Z)T\n' 0
p='\360\237\230\200'; echo "${p@P}" """
        self.compare(source, 0, "0|+0900|+900|JST\n😀\n".encode(), minimum=5)

    def test_export_completion_uses_visible_exported_variables(self):
        source = """export QQQ_SCALAR=x QQQ_EMPTY QQQ_OUTER=outer
declare -ax QQQ_ARRAY=([3]=three) QQQ_ZERO=() QQQ_DECLARED
QQQ_FUNC(){ :; }; export -f QQQ_FUNC
f(){ local QQQ_OUTER=inner; export -n QQQ_OUTER; compgen -e QQQ_; }; f
unset QQQ_ARRAY; export -n QQQ_SCALAR; compgen -e QQQ_
compgen -e BASH_FUNC_QQQ; :"""
        self.compare(source, 0, b"QQQ_ARRAY\nQQQ_OUTER\nQQQ_SCALAR\nQQQ_ZERO\nQQQ_OUTER\nQQQ_ZERO\n", minimum=5)

    def test_export_completion_cache_follows_changes_to_existing_bindings(self):
        source = r'''for ((i=0;i<64;i++)); do printf -v "qa_$i" %s "$i"; done
qa_src=src; qa_copy=old; qa_literal=old
compgen -e qa_ || :
set -a
qa_copy=$qa_src
compgen -e qa_
qa_literal=changed
compgen -e qa_
set +a
export -n qa_copy
compgen -e qa_
unset qa_literal
compgen -e qa_ || :
compgen -v qa_ | wc -l | tr -d ' '
'''
        self.compare(source, 0, b"qa_copy\nqa_copy\nqa_literal\nqa_literal\n66\n", minimum=4)

    def test_imported_dynamic_names_complete_as_exports_on_first_command(self):
        self.env.update(FUNCNAME="inherited", PIPESTATUS="1")
        for name in ("FUNCNAME", "PIPESTATUS"):
            self.compare(f"compgen -e {name}", 0, f"{name}\n".encode(), minimum=5)

    def test_export_completion_tab_submits_array_variable_name(self):
        for shell in self.shells_for(5):
            fd = self.terminal_session(editing=True, shell=shell)
            os.write(fd, b"save(){ printf '%s' \"$1\" >selection; }; "
                         b"declare -ax QQQ_ARRAY=(v); complete -A export save; echo ready''OK\r")
            self.read_until(fd, b"readyOK\r\n")
            os.write(fd, b"save QQQ_AR\t")
            self.read_until(fd, b"RAY")
            os.write(fd, b"\r")
            self.read_until(fd, PROMPT)
            self.assertEqual((self.cwd / "selection").read_bytes(), b"QQQ_ARRAY")
            (self.cwd / "selection").unlink()

    def test_numeric_timezone_width_includes_the_sign(self):
        for zone, digits, sign in [("UTC", "0000", "+"), ("JST-9", "0900", "+"),
                                   ("EST5", "0500", "-")]:
            source = f"export TZ={zone}; printf '[%(%10z|%010z|%_10z|%-z|%3z|%_z)T]' 0"
            offset = sign + digits
            expected = f"[{offset:>10}|{sign}{digits:0>9}|{offset:>10}|{sign}{int(digits)}|{offset}|{sign}{int(digits):4d}]"
            result = self.command(TONARI, source)
            self.assertEqual((result.stdout.decode(), result.stderr, result.returncode), (expected, b"", 0))

    def test_flat_conditional_chains_keep_short_circuit_order(self):
        prefix = " && ".join(["1"] * 24)
        empty = " || ".join(["''"] * 24)
        self.compare(f"n=0; [[ {prefix} && '' && $((n++)) || {empty} || yes || $((n++)) ]]; echo $?:$n",
                     0, b"0:0\n")

    def test_regex_cache_tracks_shell_ctype(self):
        utf8 = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        source = f"""for LC_ALL in {utf8} C {utf8}; do
  [[ é =~ ^.$ ]]; echo $?; done"""
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"0\n1\n0\n", b""))

    def test_read_rejects_closed_descriptors_without_assigning(self):
        for fd in (9, 1200):
            for flags in ("-t 0", "-t 0.05", "-n 0", "-N 0", "-t 1 -a a"):
                src = f'v=old; a=(keep); read -u {fd} {flags} v; echo "$?:$v:${{a[*]}}"'
                for sh in self.shells_for(minimum=5):
                    result = self.command(sh, src)
                    self.assertEqual((result.returncode, result.stdout), (0, b"1:old:keep\n"))
                    self.assertTrue(result.stderr)

    def test_read_later_count_preserves_exact_mode(self):
        self.compare(r"""IFS=: read -N1 -n3 x y <<< $'a:\nb'; printf '%s:<%s>:<%s>\n' "$?" "$x" "$y"
exec 3<<<'a:bcd' 4<&3
IFS=: read -ru3 -N1 -n3 x y; printf '%s:<%s>:<%s>\n' "$?" "$x" "$y"
read -ru4 rest; echo "$?:$rest"
""", 0, b"0:<a:\n>:<>\n0:<a:b>:<>\n0:cd\n")

    def test_zero_count_read_checks_access_and_assigns_empty_record(self):
        # A closed explicit -u fails during option parsing, before assignment.
        source = """exec 3>/dev/null 4<<<saved
for count in -n0 -N0; do
    x=old; read "$count" -u3 x; echo "write:$?:<${x-unset}>"
    x=old; read "$count" x <&-; echo "closed:$?:<${x-unset}>"
    x=old; read "$count" -u0 x <&-; echo "explicit:$?:<${x-unset}>"
    x=old; read "$count" -u4 x; echo "open:$?:<${x-unset}>"
done
read -ru4 x; echo "$?:$x" """
        expected = b"write:1:<>\nclosed:1:<>\nexplicit:1:<old>\nopen:0:<>\n" * 2 + b"0:saved\n"
        for shell in self.shells_for():
            with self.subTest(shell=shell):
                result = self.command(shell, source)
                self.assertEqual((result.returncode, result.stdout), (0, expected))
                errors = result.stderr.splitlines()
                self.assertEqual(len(errors), 2)
                for error in errors:
                    self.assertIn(b"read: 0: invalid file descriptor", error)

    def test_high_numbered_input_descriptor_observes_eof(self):
        soft, hard = resource.getrlimit(resource.RLIMIT_NOFILE)
        if hard != resource.RLIM_INFINITY and hard <= 1200:
            self.skipTest("requires 1201 descriptors")
        with open(os.devnull, "rb") as source:
            try:
                if soft != resource.RLIM_INFINITY and soft <= 1200:
                    resource.setrlimit(resource.RLIMIT_NOFILE, (1201, hard))
                high = fcntl.fcntl(source, fcntl.F_DUPFD, 1200)
            finally:
                resource.setrlimit(resource.RLIMIT_NOFILE, (soft, hard))
            try:
                result = subprocess.run([TONARI, "-c",
                    f'v=keep; read -u {high} -t 0 v; echo "$?:$v"; read -u {high} -t 1 v; echo "$?:$v"'],
                    pass_fds=(high,), capture_output=True, timeout=3)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"0:keep\n1:\n", b""))
            finally:
                os.close(high)

    def wait_for_input_consumed(self, fd):
        pending = array.array("i", [0])
        limit = time.monotonic() + 3
        while time.monotonic() < limit:
            fcntl.ioctl(fd, termios.FIONREAD, pending, True)
            if not pending[0]:
                return
            time.sleep(0.005)
        self.fail("reader did not consume the queued input")

    def test_function_limit_unwinds_nested_inputs(self):
        (self.cwd / "included").write_text("leaf; echo source-tail\necho another-line\n")
        for shell in self.shells_for(5):
            for nested in ("eval leaf", "source ./included", "mapfile -tc1 -C leaf a <<<'item'",
                           "trap 'leaf; echo trap-tail' USR1; kill -USR1 $$"):
                script = ("FUNCNEST=1; leaf(){ :; }; parent(){ " + nested +
                          "; echo inner-tail; }; parent; echo outer-tail\necho next:$?\n")
                for mode in ("-c", "file", "stdin"):
                    with self.subTest(shell=shell, command=nested, mode=mode):
                        path = self.cwd / "main"
                        path.write_text(script)
                        args = ["-c", script] if mode == "-c" else [path] if mode == "file" else []
                        result = subprocess.run([shell, *args], cwd=self.cwd, env=self.env,
                                                input=script.encode() if mode == "stdin" else b"",
                                                capture_output=True, timeout=3)
                        expected = (1, b"") if mode == "-c" else (0, b"next:1\n")
                        if shell == BASH and bash_version() < (5, 3):
                            prefix = b"another-line\n" if nested.startswith("source ") else b""
                            expected = (0, prefix + b"inner-tail\nouter-tail\nnext:0\n")
                        self.assertEqual((result.returncode, result.stdout), expected)
                        self.assertEqual(result.stderr.count(b"nesting"), 1)

    def test_terminal_interrupt_unwinds_loops_and_foreground_jobs(self):
        child = """/bin/sh -c 'echo run""READY; exec sleep 2'"""
        # Emit READY from inside the finite loop or the foreground child.
        cases = (
            ("for ((i=0;i<20000;i++)); do ((i)) || echo run''READY; :; done", False),
            (child, False),
            ("for i in one; do " + child + "; echo loop''TAIL; done", False),
            ("trap 'echo caught' INT; " + child, True),
        )
        for shell in self.shells_for(5):
            for command, continues in cases:
                with self.subTest(shell=shell, command=command):
                    fd = self.terminal_session(shell=shell)
                    os.write(fd, (command + "; echo line''TAIL\n").encode())
                    self.read_until(fd, b"runREADY\r\n")
                    os.write(fd, b"\x03")
                    reply = self.read_until(fd, PROMPT)
                    self.assertEqual(b"lineTAIL" in reply, continues)
                    self.assertNotIn(b"loopTAIL", reply)
                    os.write(fd, b"echo code=$?\n")
                    self.assertIn(b"code=" + (b"0" if continues else b"130") + b"\r\n",
                                  self.read_until(fd, PROMPT))
                    os.write(fd, b"/bin/sh -c 'exit 130'; echo normal=$?\n")
                    self.assertIn(b"normal=130\r\n", self.read_until(fd, PROMPT))

    def test_foreground_restop_keeps_job_order_and_listing_format(self):
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(shell=shell)
                os.write(fd, b"""/bin/sh -c 'kill -STOP $$; kill -STOP $$; exit 0' & p=$!; wait %1
""")
                self.read_until(fd, PROMPT)
                os.write(fd, b"sleep .8 & q=$!; fg %1; jobs > job-list\n")
                reply = self.read_until(fd, PROMPT)
                rows = (self.cwd / "job-list").read_bytes().splitlines()
                self.assertEqual([row[:3] for row in rows], [b"[1]", b"[2]"])
                self.assertIn(rows[0] + b"\r\n", reply)
                self.assertIn(b"Stopped", rows[0])
                os.write(fd, b'kill -CONT %1; wait "$p"; wait "$q"\n')
                self.read_until(fd, PROMPT)

    def test_interactive_wait_interrupt_with_inherited_hangup_ignore(self):
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(shell=shell, ignored=(signal.SIGHUP,))
                os.write(fd, b"sleep 1 & p=$!; echo wait''READY; wait; echo wait''TAIL\n")
                self.read_until(fd, b"waitREADY\r\n")
                os.write(fd, b"\x03")
                self.assertNotIn(b"waitTAIL", self.read_until(fd, PROMPT))
                os.write(fd, b'echo code=$?; wait "$p"\n')
                self.assertIn(b"code=130\r\n", self.read_until(fd, PROMPT))

    def test_terminal_interrupt_discards_input_command_list(self):
        cases = (("read -ru3 a", b"partial", b"old"),
                 ("mapfile -tu3 a", b"saved\npart", b"saved"),
                 ("mapfile -tu3 -n5 a", b"saved\npart", b"saved"))
        for shell in self.shells_for(5):
            for command, data, expected in cases:
                r, w = os.pipe()
                with self.subTest(shell=shell, command=command), os.fdopen(r, "rb") as reader, os.fdopen(w, "wb", buffering=0) as writer:
                    os.set_inheritable(r, True)
                    fd = self.terminal_session(shell=shell)
                    os.write(fd, f"a=old; exec 3<&{r}; echo input''READY; {command}; echo still''RUNNING\n".encode())
                    self.read_until(fd, b"inputREADY\r\n")
                    writer.write(data)
                    self.wait_for_input_consumed(reader.fileno())
                    os.write(fd, b"\x03")
                    reply = self.read_until(fd, PROMPT)
                    self.assertNotIn(b"stillRUNNING", reply)
                    self.assertNotIn(b"Interrupted system call", reply)
                    os.write(fd, b'echo "status=$? value=${a[*]}"\n')
                    self.assertIn(b"status=130 value=" + expected + b"\r\n", self.read_until(fd, PROMPT))

    def test_edited_read_resumes_after_a_caught_signal(self):
        for shell in self.shells_for(5):
            pid, fd = self.terminal_session(editing=True, shell=shell, with_pid=True)
            for sig in (signal.SIGUSR1, signal.SIGINT):
                with self.subTest(shell=shell, sig=sig):
                    command = f"""trap 'echo caught=$?' {sig.name[3:]}; false; read -e -p 'reading'INPUT value; echo "status=$? value=$value"\n"""
                    os.write(fd, command.encode())
                    self.read_until(fd, b"readingINPUT")
                    os.write(fd, b"hel")
                    self.read_until(fd, b"hel")
                    os.kill(pid, sig)
                    self.read_until(fd, b"caught=1\r\n")
                    os.write(fd, b"lo\n")
                    self.assertIn(b"status=0 value=hello\r\n", self.read_until(fd, PROMPT))

    def test_edited_read_resumes_split_terminal_packets(self):
        text = "日本🌱".encode()
        end = b"\x1b[201~"
        flower = "🌸".encode()
        cases = [(b"\x1b[200~" + text + end[:i], end[i:], "日本🌱") for i in range(len(end))]
        cases.extend((flower[:i], flower[i:], "🌸") for i in range(1, len(flower)))
        cases.extend([(b"\x1b[8", b"q", "bound"), (b"\x16", b"Q", "Q")])
        pid, fd = self.terminal_session(editing=True, with_pid=True)
        os.write(fd, b"""tty >ttyname; bind 'set keyseq-timeout 5000'; bind '"\\e[8q":"bound"'; echo tty''READY\n""")
        self.read_until(fd, b"ttyREADY\r\n")
        with open((self.cwd / "ttyname").read_text().strip(), "rb", buffering=0) as terminal:
            for prefix, suffix, expected in cases:
                with self.subTest(expected=expected):
                    os.write(fd, b"""trap 'echo caught=$?' USR1; false; read -e -p 'receiving'PACKET result; printf 'got=<%s>\\n' "$result"\n""")
                    self.read_until(fd, b"receivingPACKET")
                    os.write(fd, prefix)
                    self.wait_for_input_consumed(terminal.fileno())
                    os.kill(pid, signal.SIGUSR1)
                    self.read_until(fd, b"caught=1\r\n")
                    os.write(fd, suffix + b"\n")
                    self.read_until(fd, ("got=<" + expected + ">\r\n").encode())

    def test_partial_binding_observes_edited_read_timeout(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"""bind 'set keyseq-timeout 10000'; bind '"\\e[8q":"bound"'; read -e -t 0.4 -p 'timed'INPUT v; echo timedout=$?\n""")
        self.read_until(fd, b"timedINPUT")
        os.write(fd, b"\x1b[8")
        self.read_until(fd, b"timedout=142\r\n")

    def test_interrupting_edited_read_preserves_its_destination(self):
        for shell in self.shells_for(5):
            fd = self.terminal_session(shell=shell)
            os.write(fd, b"a=old; read -e -p 'typed'INPUT a; echo still''RUNNING\n")
            self.read_until(fd, b"typedINPUT")
            os.write(fd, b"part\x03")
            self.assertNotIn(b"stillRUNNING", self.read_until(fd, PROMPT))
            os.write(fd, b'echo "status=$? value=$a"\n')
            self.assertIn(b"status=130 value=old\r\n", self.read_until(fd, PROMPT))

    def test_mapfile_termination_runs_exit_trap_with_completed_records(self):
        for shell in self.shells_for(5):
            for opts in ("", "-n5"):
                code = f"""trap 'echo "exit=$?:${{a[*]}}"' EXIT; echo ready; :
mapfile -t {opts} a; echo continued"""
                r, w = os.pipe()
                with os.fdopen(r, "rb") as reader, os.fdopen(w, "wb", buffering=0) as writer, subprocess.Popen(
                    [shell, "-c", code], env=self.env, stdin=reader, stdout=subprocess.PIPE, stderr=subprocess.PIPE
                ) as child:
                    try:
                        self.assertEqual(child.stdout.readline(), b"ready\n")
                        writer.write(b"saved\npartial")
                        self.wait_for_input_consumed(reader.fileno())
                        child.terminate()
                        child.wait(timeout=3)
                        out, err = child.communicate()
                        self.assertEqual((child.returncode, out, err), (-signal.SIGTERM, b"exit=0:saved\n", b""))
                    finally:
                        if child.poll() is None:
                            child.kill()

    def test_mapfile_rechecks_target_after_signal_during_input(self):
        # A trap runs between records. Recheck the name before consuming
        # another byte, including when no callback is configured.
        cases = [
            ("mapfile", "readonly a", b"1:one::two\n", b"readonly"),
            ("readarray", "declare -gn dest=b", b"0:one:two:three\n", b""),
            ("mapfile", "unset a; declare -A a=([0]=keep [1]=orig)",
             b"1:keep:orig:two\n", b"not an indexed array"),
        ]
        for cmd, handler, expected, diagnostic in cases:
            source = f"""a=(); b=(); declare -n dest=a
trap '{handler}; echo caught' USR1; echo ready
{cmd} -tn2 dest; rc=$?; read -r next
echo "$rc:${{a[0]}}:${{dest[1]}}:$next" """
            r, w = os.pipe()
            with os.fdopen(r, "rb") as reader, os.fdopen(w, "wb", buffering=0) as writer, subprocess.Popen(
                [TONARI, "-c", source], env=self.env, stdin=reader, stdout=subprocess.PIPE, stderr=subprocess.PIPE
            ) as child:
                try:
                    self.assertEqual(child.stdout.readline(), b"ready\n")
                    writer.write(b"one\n")
                    self.wait_for_input_consumed(reader.fileno())
                    child.send_signal(signal.SIGUSR1)
                    self.assertTrue(select.select([child.stdout], [], [], 2)[0])
                    self.assertEqual(child.stdout.readline(), b"caught\n")
                    writer.write(b"two\nthree\n")
                    writer.close()
                    out, err = child.communicate(timeout=3)
                    self.assertEqual((child.returncode, out), (0, expected), err)
                    if diagnostic:
                        self.assertIn(diagnostic, err)
                    else:
                        self.assertEqual(err, b"")
                finally:
                    if child.poll() is None:
                        child.kill()

    def test_read_dispatches_a_trap_before_resuming_partial_input(self):
        cases = [
            ("read -r value", b"hel", b"1", b"hello"),
            ("read -r -t 4 value", b"hel", b"1", b"hello"),
            ("mapfile -t value", b"one\nhel", b"1", b"one hello"),
            ("mapfile -tn2 value", b"one\nhel", b"1", b"one hello"),
            ("mapfile -t -C : -c 1 value", b"one\nhel", b"0", b"one hello"),
        ]
        for sh in self.shells_for(minimum=5):
            for command, prefix, last, result in cases:
                source = f"""trap 'echo caught:$?' USR1; echo ready; false
{command}; printf '%s:%s\\n' "$?" "${{value[*]}}" """
                read_fd, write_fd = os.pipe()
                with os.fdopen(read_fd, "rb") as observe, os.fdopen(write_fd, "wb", buffering=0) as writer, subprocess.Popen(
                    [sh, "-c", source], env=self.env, stdin=observe, stdout=subprocess.PIPE, stderr=subprocess.PIPE
                ) as child:
                    try:
                        self.assertEqual(child.stdout.readline(), b"ready\n")
                        writer.write(prefix)
                        self.wait_for_input_consumed(observe.fileno())
                        child.send_signal(signal.SIGUSR1)
                        self.assertTrue(select.select([child.stdout], [], [], 2)[0])
                        self.assertEqual(child.stdout.readline(), b"caught:" + last + b"\n")
                        writer.write(b"lo\n")
                        writer.close()
                        out, err = child.communicate(timeout=3)
                        self.assertEqual((child.returncode, out, err), (0, b"0:" + result + b"\n", b""))
                    finally:
                        if child.poll() is None:
                            child.kill()

    def test_read_honors_integer_destinations_in_input_order(self):
        self.compare("""declare -i REPLY; read <<< '3+4'; echo "$REPLY"
declare -ia a=(99); declare -n ref=a; i=0
read -ra ref <<< '2 a[0]+3 i+=4 010 -7'
printf '<%s>' "${a[@]}" "$i" """, 0, b"7\n<2><5><4><8><-7><4>", minimum=5)

    def test_mapfile_honors_array_attributes_in_each_input_mode(self):
        self.compare("""for mode in bulk origin limit callback; do
    declare -au a=(before); declare -ia n=(99); declare -n ref=n
    case $mode in bulk) opts=();; origin) opts=(-O 1);; limit) opts=(-n 2);; callback) opts=(-C : -c 1);; esac
    mapfile -t "${opts[@]}" a <<< $'ab\\nCd'
    mapfile -t "${opts[@]}" ref <<< $'2\\nn[0]+3'
    printf '<%s>' "${a[@]}" "${n[@]}"; echo
    unset -n ref; unset a n
done""", 0, b"<AB><CD><2><5>\n<BEFORE><AB><CD><99><2><102>\n<AB><CD><2><5>\n<AB><CD><2><5>\n", minimum=5)

    def test_integer_input_error_preserves_assigned_prefix(self):
        for setup, command in [
            ("declare -ai a=(9)", "read -a a <<< '2 1/0 7'"),
            ("declare -ai a=(9)", "mapfile -t a <<< $'2\\n1/0\\n7'"),
            ("declare -ai a=(2)", "read 'a[0]' <<< '1/0'"),
        ]:
            for shell in self.shells_for(minimum=5):
                result = self.command(shell, setup + "; trap 'echo \"${a[*]}\"' EXIT; " + command + "; echo skipped")
                self.assertEqual((result.returncode, result.stdout), (1, b"2\n"))
                self.assertTrue(result.stderr)

    def test_invalid_utf8_mapfile_keeps_completed_records(self):
        for opts in ("", "-n 8", "-O 0", "-C : -c 1"):
            src = f"mapfile -t {opts} a; echo \"$?:${{a[*]}}\""
            result = subprocess.run([TONARI, "-c", src], env=self.env,
                                    input=b"ok\n\xff\n", capture_output=True, timeout=3)
            self.assertEqual((result.returncode, result.stdout), (0, b"1:ok\n"))
            self.assertTrue(result.stderr)

    def test_exact_pipe_read_keeps_buffered_bytes_across_traps(self):
        payload = b"abcdefgh" * 65536
        source = """hits=0; trap '((++hits))' USR1; echo ready
IFS= read -N "$1" value; status=$?
printf '%d %d\\n' "$status" "$hits"; printf '%s' "$value" """
        with subprocess.Popen([TONARI, "-c", source, "test", str(len(payload))], env=self.env,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
            self.assertEqual(child.stdout.readline(), b"ready\n")
            done = threading.Event()

            def signal_reader():
                while not done.is_set() and child.poll() is None:
                    child.send_signal(signal.SIGUSR1)
                    done.wait(0.001)

            sender = threading.Thread(target=signal_reader)
            sender.start()
            try:
                out, err = child.communicate(input=payload, timeout=10)
            finally:
                done.set()
                sender.join()
                if child.poll() is None:
                    child.kill()
            status, data = out.split(b"\n", 1)
            read_status, hits = map(int, status.split())
            self.assertGreater(hits, 0)
            self.assertEqual((child.returncode, read_status, err), (0, 0, b""))
            self.assertEqual(data, payload)

    def test_mapfile_leaves_pipe_suffix_for_other_readers(self):
        source = """exec 3<&0; trap : USR1
callback() { IFS= read -ru3 line; printf 'callback=<%s>\\n' "$line"; }
mapfile -tu3 -s1 -n2 -C callback -c2 a
printf '%s:<%s>:<%s>\\n' "$?" "${a[0]}" "${a[1]}"
cat <&3"""
        for sh in self.shells_for(minimum=5):
            result = subprocess.run([sh, "-c", source], env=self.env, capture_output=True,
                                    input="omit\n雪\n🌸\nconsumed\nleft\n".encode(), timeout=3)
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, "callback=<consumed>\n0:<雪>:<🌸>\nleft\n".encode(), b""))
        for opts in ("", "-n4", "-C : -c2"):
            src = f'trap : USR1; mapfile -t {opts} a; echo "$?:${{a[*]}}"; cat'
            result = subprocess.run([TONARI, "-c", src], env=self.env, capture_output=True,
                                    input=b"ok\nA\xff\nkeep\nlast\n", timeout=3)
            self.assertEqual((result.returncode, result.stdout), (0, b"1:ok\nkeep\nlast\n"))
            self.assertTrue(result.stderr)

    def test_for_select_and_getopts_use_declared_integer_destinations(self):
        self.compare("""declare -i x; for x in 2+3 010 x+1; do echo "$x"; done
select x in 3+4; do echo "$x"; break; done 2>/dev/null <<< 1
a=12; declare -i opt OPTARG; getopts a: opt -a2+3; echo "$?:$opt:$OPTARG"
declare -n ref=x; for ref in a; do echo "$ref"; done
select ref in 2+4; do echo "$a"; break; done 2>/dev/null <<< 1""",
                     0, b"5\n8\n9\n7\n0:12:5\n12\n2+4\n", minimum=5)

    def test_arithmetic_error_in_loop_or_getopts_stops_the_command_list(self):
        for code in [
            "for x in 2 1/0; do :; done",
            "select x in 1/0; do break; done <<< 1",
            "OPTIND=1; getopts a: y -a1/0",
        ]:
            for shell in self.shells_for(minimum=5):
                result = self.command(shell, "declare -i x OPTARG; " + code + "; echo skipped")
                self.assertEqual((result.returncode, result.stdout), (1, b""))
                self.assertTrue(result.stderr)

    def test_pipeline_private_read_and_shared_consumers(self):
        rows = [f"dir/{i}.rs" for i in range(1200)]
        (self.cwd / "rows").write_text("\n".join(rows) + "\npartial")
        self.compare(r'''
cat rows | while IFS= read -r f; do case "$f" in *.rs) echo "${f##*/}";; esac; done
''', 0, "".join(f"{i}.rs\n" for i in range(len(rows))).encode())
        self.compare(r'''
echo() { read -r second; printf '%s/%s\n' "$1" "$second"; }
printf '%s\n' a b c d e f g h | while IFS= read -r f; do echo "$f"; done
printf '%s\n' a b c d e f | { while IFS= read -r f; do
  printf '%s\n' "$f"; [[ $f = d ]] && break
done; cat; }
''', 0, b"a/b\nc/d\ne/f\ng/h\na\nb\nc\nd\ne\nf\n")

    def test_read_escape_crosses_block_and_keeps_remainder(self):
        (self.cwd / "rows").write_bytes(b"a" * 4095 + b"\\ b c\\ d e f\\\ng\n1::2:3:\nlast\n")
        self.compare(r'''
{ read a b; printf '<%s><%s>\n' "${a:4095}" "$b"
  IFS=: read -r x y; printf '<%s><%s>\n' "$x" "$y"
  cat; } <rows
''', 0, b"< b><c d e fg>\n<1><:2:3:>\nlast\n")

    def test_capture_ignored_sigchld_uses_valid_path_entry(self):
        (self.cwd / "loop").symlink_to("loop")
        for shell in self.shells_for(5):
            for body in ("cat", "command cat", "echo hi | cat"):
                source = ("trap '' CHLD; PATH=loop:/bin:/usr/bin; x=$(" + body +
                          "); echo \"$?:$x\"; if hash -t cat 2>/dev/null; then exit 1; fi")
                p = subprocess.run([shell, "-c", source], cwd=self.cwd, env=self.env,
                                   input=b"orig\n", capture_output=True, timeout=5)
                expected = b"0:hi\n" if "|" in body else b"0:orig\n"
                self.assertEqual((p.returncode, p.stdout, p.stderr), (0, expected, b""), (shell, body))

    def test_recall_import_keeps_row_for_argument_and_expansion(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        bindings = self.cwd / "inputrc"
        bindings.write_text('"\\C-xm": magic-space\n')
        self.env["INPUTRC"] = str(bindings)
        for keys, result in [(b"\x1b[A\x1b.", b"localsaved"),
                             (b"\x10 !!\x1b^\x10", b"saved"),
                             (b"\x10 !!\x18m\x10", b"saved")]:
            with self.subTest(keys=keys):
                journal.write_text("1\t1\t0\t/\techo saved\n")
                fd = self.terminal_session(editing=True)
                os.write(fd, b"echo local\r")
                self.read_until(fd, b"\x1b[?2004h")
                os.write(fd, keys + b"\r")
                output = self.read_until(fd, b"\x1b[?2004h")
                self.assertIn(b"\x1b[?2004l" + result + b"\r\n", output)
                os.write(fd, b"exit\r")
                self.read_until(fd, None)

    def test_recall_across_session_boundary_preserves_draft(self):
        self.env["INPUTRC"] = "/dev/null"
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        journal.write_text("1\t1\t0\t/\tv=saved\n")
        fd = self.terminal_session(editing=True)
        for line in [b"v=first", b"v=second"]:
            os.write(fd, line + b"\r")
            self.read_until(fd, b"\x1b[?2004h")
        for key, value in [(b"\x1b[A", b"second"), (b"\x1b[A", b"first"), (b"\x1b[A", b"saved"),
                           (b"\x1b[B", b"first"), (b"\x1b[B", b"second")]:
            os.write(fd, key)
            self.read_until(fd, value)
        os.write(fd, b"\x1b[Bv=draft\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"printf '<%s>\\n' \"$v\"\r")
        self.read_until(fd, b"<draft>\r\n")

    def test_read_named_remainder(self):
        self.compare(r"""
read -r first middle tail <<< $'  a\\b\t c  d \te  '
printf '<%s><%s><%s>\n' "$first" "$middle" "$tail"
read -r first middle tail <<< ' only '
printf '<%s><%s><%s>\n' "$first" "$middle" "$tail"
IFS= read first middle <<< ' a b '
printf '<%s><%s>\n' "$first" "$middle"
IFS=: read a b c d e f g h i <<< '1:2:3:4:5:6:7:8:a\q\:b:c::'
printf '<%s><%s>\n' "$h" "$i"
IFS=: read -r -a all <<< '1:2:3:4:5:6:7:8:9:10:11'
printf '<%s><%s>\n' "${#all[@]}" "${all[10]}"
""", 0, b"<a\\b><c><d \te>\n<only><><>\n< a b ><>\n<8><aq:b:c::>\n<11><11>\n")

    def test_read_preserves_quoted_space_and_trims_ifs_whitespace(self):
        for ws in ("\r", "\v", "\f"):
            code = 'IFS="$1"; read -r x <<< "$1' + 'a$1$1' + 'b$1"; printf "%s" "$x"'
            got = self.command(TONARI, code, "test", ws)
            self.assertEqual((got.returncode, got.stdout, got.stderr), (0, ("a" + ws * 2 + "b").encode(), b""))
        got = self.command(TONARI, r"""IFS=' '; read x <<< 'a \ '; printf '<%s>' "$x" """)
        self.assertEqual((got.returncode, got.stdout, got.stderr), (0, b"<a  >", b""))

        record = self.cwd / "record"
        for space in (b" ", b"\t"):
            record.write_bytes(b" a  b\\" + space + b"  \n")
            for opts, expected in [
                ("x", b"<a  b" + space + b"><>"),
                ("x y", b"<a><b" + space + b">"),
                ("-r x", b"<a  b\\><>"),
                ("-r x y", b"<a><b\\>"),
            ]:
                with self.subTest(space=space, opts=opts):
                    got = self.command(TONARI, f'unset y; read {opts} <record && printf "<%s><%s>" "$x" "$y"')
                    self.assertEqual((got.returncode, got.stdout, got.stderr), (0, expected, b""))

    def test_umask_permission_copies_see_preceding_clauses(self):
        got = self.command(TONARI, "umask 022; umask u=rw,go=u; umask; umask 077; umask g=u,o+g; umask")
        self.assertEqual((got.returncode, got.stdout, got.stderr), (0, b"0111\n0000\n", b""))

    def test_mapfile_here_callback_observes_remaining_stdin(self):
        self.compare("""hook() { read -r more; echo "$1:$2:$more"; }
mapfile -t -c 1 -C hook r <<'END'
one
two
three
four
END
printf '%s ' "${r[@]}"; echo""", 0, b"0:one:two\n1:three:four\none three \n", minimum=5)

    def test_posix_field_splitting_uses_ifs_after_word_expansion(self):
        source = """set -o posix
set -f -- a 'b c' d
unset IFS
printf '<%s>' ${*}${IFS=}${*}${IFS:=-}"${*}"
"""
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, b"<a><b c><da><b c><d><a-b c-d>", b""))

    def test_selected_parameter_operand_keeps_quoted_empty_and_ifs_fields(self):
        source = r'''show() { printf '%s' "$#"; for x; do printf '<%s>' "$x"; done; echo; }
set --; a=(); unset v
show "$@"; show "${v:-$@}"; show "${v:-${a[@]}}"
v=yes; show "${v:+$@}"; unset v
set -- 'a:b' 'c d'; a=("$@"); IFS=:
show ${v:-$@}; show ${v:-${a[@]}}; show ${v:-"$@"}; show p${v:-$@}s
IFS=; set -- '' ''; show x${v:-$*}y; show x$*y
set -- '' x; show ${v:-p$*}
IFS=': '; set -- 'a:b' 'a b'; show ${v:-${@:1:2}}'''
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                plain, affixed = ((b"3<a><b><c d>", b"3<pa><b><c ds>") if shell == TONARI else
                                  (b"1<a:b c d>", b"1<pa:b c ds>"))
                expected = (b"0\n1<>\n1<>\n1<>\n" + plain + b"\n1<a:b c d>\n2<a:b><c d>\n" +
                            affixed + b"\n1<xy>\n2<x><y>\n2<p><x>\n4<a><b><a><b>\n")
                result = self.command(shell, source)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_positional_lists_precede_current_shell_argument_changes(self):
        source = r'''show() { printf '%s' "$#"; for x; do printf '<%s>' "$x"; done; echo; }
unset v u
set -- ''; show "${v:-$@}"${ set --; }; show "$@"
set -- a b; show "${v:-${u:-$@}}"${ set -- x y; }; show "$@"
set -- a b; show "${v:-p$@s}"${ set --; }
set -- a b; show "$@"${ set --; }; show "$@"'''
        expected = b"1<>\n0\n2<a><b>\n2<x><y>\n2<pa><bs>\n2<a><b>\n0\n"
        for shell in ([BASH, TONARI] if bash_version() >= (5, 3) else [TONARI]):
            for options in ("", "set -o posix\n"):
                p = self.command(shell, options + source)
                self.assertEqual((p.returncode, p.stdout, p.stderr), (0, expected, b""))

    def test_case_pattern_uses_first_field_after_resolving_the_whole_word(self):
        self.compare(r'''set -- 'a*' bb; a=("$@"); unset later
case 'a*' in "$@"${later:=ok}) echo "pos:$later";; esac
case 'pa*' in p"${a[@]}"s) echo array;; esac
case 'abc' in "$@") echo bad;; *) echo literal;; esac
case 'a* bb' in "$*") echo star;; esac
set -- '' bb; case '' in "$@") echo empty;; esac
set --; case xy in x"$@"y) echo zero;; esac
IFS=; set -- aa bb; case "paa bbs" in p"$@"s) echo joined;; esac
IFS=; case ':aa:bb' in "${IFS:=:}""$@") echo before;; esac
IFS=; case 'aa bb:' in "$@""${IFS:=:}") echo after;; esac
IFS=; set -- xaa xbb; case ':aa:bb' in ${IFS:=:}"${@#x}") echo trim;; esac
IFS=; set -- aa bb; unset v; case ':aa:bb' in ${IFS:=:}"${v:-$@}") echo nested;; esac
IFS=; case ':aa:bb' in ${IFS:=:}${v:-"$@"}) echo inner;; esac''',
                     0, b"pos:ok\narray\nliteral\nstar\nempty\nzero\njoined\nbefore\nafter\ntrim\nnested\ninner\n", minimum=5)

    def test_status_from_case_and_conditional_substitutions(self):
        source = r'''false
case $(printf x; exit 6) in x) printf 'subject:%s\n' "$?";; esac
false; case x in $(printf z; exit 7)|$(printf '%s' "$?" > seen; printf x; exit 6))
    printf 'body:%s\n' "$?";; esac; printf 'pattern:%s\n' "$(cat seen)"
false; if [[ $(printf 7; exit 7) = "$?" ]]; then echo yes; else echo no; fi
false; [[ $(printf ok; exit 7) && $? -eq 7 ]]; echo "and:$?"
false; [[ $(printf 7; exit 7) =~ $([ "$?" = 7 ] && echo 7 || echo X) ]]; echo "regex:$?"'''
        self.compare(source, 0, b"subject:6\nbody:6\npattern:7\nyes\nand:0\nregex:0\n", minimum=5)
        expected = b"subject:1\nbody:1\npattern:1\nno\nand:1\nregex:1\n"
        # Bash 5.3 preserves incoming $? during POSIX-mode word expansion.
        for shell in ([BASH, TONARI] if bash_version() >= (5, 3) else [TONARI]):
            p = self.command(shell, "set -o posix\n" + source)
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, expected, b""))

    def test_if_indirect_arithmetic_observes_condition_status(self):
        self.compare(r'''a=(0 1); x='a[$?]'
f() { if false; then :; elif (( x )); then echo arithmetic; fi
      if false; then :; elif [[ x -eq 1 ]]; then echo numeric; fi
      if true; then (( x )); echo "reset:$?"; fi; }
f; f''', 0, b"arithmetic\nnumeric\nreset:1\narithmetic\nnumeric\nreset:1\n")

        source = r'''a=(); a[7]=1; x='a[$?]'; (exit 3)
(( $(printf 0; exit 7) + x )); echo "arith:$?"
(exit 7); [[ -v 'a[$?]' ]]; echo "set:$?"
(exit 3); [[ $(printf ok; exit 7) && -v 'a[$?]' ]]; echo "and:$?"'''
        self.compare(source, 0, b"arith:0\nset:0\nand:0\n", minimum=5)
        if bash_version() >= (5, 3):
            self.compare("set -o posix\n" + source, 0, b"arith:1\nset:0\nand:1\n", minimum=5)

    def test_default_assignment_evaluates_the_selected_element_once(self):
        source = """i=0; declare -ia a; declare -A m
key(){ printf x >>hits; printf id; }
printf '<%s>' "${a[i++]:=2+3}" "$i" "${a[0]}" "${m[$(key)]:=one}" "${m[id]}"; cat hits"""
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, b"<5><1><5><one><one>x", b""))

    def test_alternative_separators_and_empty_members_keep_literal_bytes(self):
        source = r'''show() { printf '%s' "$#"; for x; do printf '<%s>' "$x"; done; echo; }
IFS=:; set -- one two; unset v; show "${v:-$@:$@}"; show ${v:-$@:$@}
IFS=; a=('a b' z); show ${a[@]#q}
set -- '' bb; case ' bb' in "$@") echo matched;; esac'''
        p = self.command(TONARI, source)
        self.assertEqual((p.returncode, p.stderr, p.stdout),
                         (0, b"", b"3<one><two:one><two>\n4<one><two><one><two>\n2<a b><z>\nmatched\n"))

    def test_nested_subscript_error_preserves_parameter_assignment_flow(self):
        for declaration, expr, error in (
            ("declare -A inner; k=", "inner[$k]", b"bad array subscript"),
            ("declare -a inner", "${inner[-10]}", b"array subscript out of range"),
        ):
            with self.subTest(expr=expr):
                source = "declare -a outer; " + declaration + "; declare -n r='outer[" + expr + "]'; "
                source += 'echo "${r:=1}"; echo "next/${#outer[@]}"'
                p = self.command(TONARI, source)
                self.assertEqual((p.returncode, p.stdout), (0, b"next/0\n"))
                self.assertIn(error, p.stderr)
                self.assertNotIn(b"outer", p.stderr)
                if bash_version() >= (5, 3):
                    ref = self.command(BASH, source)
                    self.assertEqual((ref.returncode, ref.stdout), (0, b"1\nnext/1\n"))
                    self.assertIn(b"bad array subscript", ref.stderr)

    def shells_for(self, minimum=0):
        if isinstance(minimum, int):
            minimum = (minimum, 0)
        if minimum != (0, 0) and bash_version() < minimum:
            return (TONARI,)
        return (BASH, TONARI)

    def bash_before_53(self):
        return bash_version() < (5, 3)

    def compare(self, source, code, stdout=b"", minimum=0):
        for shell in self.shells_for(minimum):
            with self.subTest(shell=shell, source=source):
                proc = self.command(shell, source)
                self.assertEqual(proc.returncode, code, proc.stderr)
                self.assertEqual(proc.stdout, stdout)
                if code == 0 and "missing-tonari" not in source:
                    self.assertEqual(proc.stderr, b"")

    def test_nested_temporary_variable_scopes(self):
        self.compare("""v=outer
unlocal() { unset -v v; }
f() {
    local v
    echo "$v"
    v=second eval 'local v=third; unlocal; echo "$v"; unlocal; echo "$v"'
}
v=first f
echo "$v" """, 0, b"first\nfirst\nouter\nouter\n", minimum=5)

    def test_dynamic_integers_and_ordinary_shadow(self):
        self.compare("""RANDOM=1; echo "$RANDOM $RANDOM"
SECONDS=12; ((SECONDS >= 12 && SECONDS < 15)) || exit 1
((SRANDOM >= 0 && SRANDOM <= 4294967295)) || exit 1
f() { local RANDOM=abc; echo "$RANDOM"; }
f; unset SECONDS; SECONDS=9; declare -p SECONDS""", 0,
                     b'16807 10791\nabc\ndeclare -- SECONDS="9"\n', minimum=5)

    def test_compound_redirect_failure_and_tested_context(self):
        self.compare("""set -e
{ :; } <missing-tonari || echo handled
{ :; } <missing-tonari
echo bad""", 1, b"handled\n")

    def test_export_snapshots_dynamic_integers(self):
        self.compare('RANDOM=1; export RANDOM; printenv RANDOM; printenv RANDOM; echo "$RANDOM"',
                     0, b"16807\n16807\n10791\n", minimum=5)

    def test_unrelated_local_survives_prefixed_eval(self):
        self.compare("""f() {
    IFS= eval 'local v=keep'
    printf '<%s>' "$v"
}
f; echo "<${v-unset}>" """, 0, b"<keep><unset>\n")

    def test_indirect_readonly_subscript_forms(self):
        self.compare("""a=(zero one); b=1
for ref in 'a[$b]' 'a[${c:-1}]' 'a[$((3-2))]'; do echo "${!ref}"; done""",
                     0, b"one\none\none\n", minimum=5)

    def test_indirect_subscript_reads_dynamic_operand_once(self):
        self.compare('a=(even odd); RANDOM=1; ref="a[RANDOM%2]"; echo "${!ref} $RANDOM"',
                     0, b"odd 10791\n", minimum=5)

    def test_compound_redirect_reports_failing_operator_line(self):
        proc = self.command(TONARI, """trap 'echo line=$LINENO' ERR
{ true
  true
} >first \\
  <missing-tonari
echo end""")
        self.assertEqual((proc.returncode, proc.stdout), (0, b"line=5\nend\n"), proc.stderr)
        self.assertTrue((self.cwd / "first").exists())

    def test_generated_ascii_range_keeps_each_character(self):
        expected = b"".join(b"<"+bytes([n])+b">" for n in range(ord("Z"), ord("a")+1))
        proc = self.command(TONARI, "printf '%s' '<'{Z..a}'>'")
        self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, expected, b""))

    def test_subshell_loop_control_reports_failure(self):
        proc = self.command(TONARI, """for i in 1; do
    (continue; echo unreachable)
    echo child=$?
    (for j in 1; do continue; done; echo inner)
done""")
        self.assertEqual((proc.returncode, proc.stdout), (0, b"child=1\ninner\n"))
        self.assertIn(b"subshell", proc.stderr)

    def test_loop_control_usage_error_recovers_at_input_boundary(self):
        script = "for x in a b; do\n echo $x\n continue 1 2\ndone\necho next\n"
        path = self.cwd / "commands"
        path.write_text(script)
        for shell in self.shells_for(5):
            command = self.command(shell, script)
            self.assertEqual((command.returncode, command.stdout), (1, b"a\n"))
            for args, data in (([str(path)], b""), ([], script.encode())):
                run = subprocess.run([shell, *args], input=data, cwd=self.cwd, env=self.env,
                                     capture_output=True, timeout=5)
                self.assertEqual((run.returncode, run.stdout), (0, b"a\nnext\n"), run.stderr)

    def test_trace_expands_conditional_operands_once(self):
        script = """exec 4>trace; BASH_XTRACEFD=4; set -x
dir=/; if [[ -d $dir ]]; then (( a = 42 )); fi
[[ $(echo once >>calls; echo yes) = yes ]] || exit 1
set +x; cat calls; echo "$a" """
        for shell in self.shells_for(5):
            (self.cwd / "calls").write_text("")
            proc = self.command(shell, script)
            self.assertEqual((proc.returncode, proc.stdout), (0, b"once\n42\n"), proc.stderr)
            trace = (self.cwd / "trace").read_bytes()
            self.assertIn(b"+ [[ -d / ]]\n", trace)
            self.assertIn(b" a = 42 ", trace)

    def test_printed_functions_keep_nonbreaking_spaces_in_arguments(self):
        self.compare("""lit() { echo arg\u00a0; }
parsed() { echo one; echo arg\u00a0; }
for f in lit parsed; do
    body=$(declare -f "$f") && unset -f "$f" && eval "$body" && "$f" || exit 1
done""", 0, "arg\u00a0\none\narg\u00a0\n".encode())

    def test_trap_subscripts_use_the_aliases_read_with_the_action(self):
        before = """set -o posix
shopt -s expand_aliases
pick(){ echo 4; }; alias pick='echo 1'
a=(zero one two three four)
"""
        self.compare(before + r"""f(){ : | :; }
set -T
trap 'if [[ $BASH_COMMAND == : ]]; then alias pick="echo 3"; printf "%s\n" "${a[$(pick)]}"; fi' DEBUG
f""", 0, b"one\nthree\n", minimum=5)
        for kind, option, body, action in (
                ("ERR", "-E", "false | false; :", '[[ $BASH_COMMAND == false ]] && echo "${a[$(pick)]}"'),
                ("RETURN", "-T", ": | :", 'echo "${a[$(pick)]}"')):
            script = f"f() {{ {body}; }}\nalias pick='echo 2'\nset {option}\ntrap '{action}' {kind}\nf"
            self.compare(before + script, 0, b"two\n", minimum=5)

        for action in (
                'printf "%s/%s\\n" "$BASH_COMMAND" "${a[$(pick)]}" | cat',
                'printf "%s/%s\\n" "$BASH_COMMAND" "${a[$(pick)]}" > result & wait; cat result'):
            script = f"f() {{ false; :; }}\nalias pick='echo 2'\nset -E\ntrap '{action}' ERR\nf"
            self.compare(before + script, 0, b"false/two\n", minimum=5)

    def test_alias_in_a_source_array_subscript(self):
        for posix in (False, True):
            for late in (False, True):
                options = ("set -o posix\n" if posix else "") + "shopt -s expand_aliases\n"
                alias = "alias pick='echo 2'\n"
                source = options + "pick() { echo 3; }\n" + ("" if late else alias)
                source += """f() {
    a[$(pick)]=simple
    b=([$(pick)]=compound)
    declare -A m
    m[$(pick)]=key
    echo "${!a[@]} ${!b[@]} ${!m[@]}"
}
""" + (alias if late else "") + "f"
                index = "3" if posix and late else "2"
                self.compare(source, 0, (" ".join([index] * 3) + "\n").encode(), minimum=5)

    def test_alias_in_subscript_after_posix_mode_switch(self):
        self.compare("""set -o posix
shopt -s expand_aliases
alias picked='echo 2'
f() { a[$(picked)]=A; a[$(later)]=B; }
set +o posix
shopt -s expand_aliases
alias picked='echo 4' later='echo 3'
f; echo "${!a[@]}" """, 0, b"2 3\n", minimum=5)

    def test_posix_file_capture_keeps_the_subscript_alias(self):
        (self.cwd / "one").write_text("first")
        (self.cwd / "two").write_text("second")
        self.compare("""set -o posix
shopt -s expand_aliases
files=(unused one two)
pick(){ echo 2; }; alias pick='echo 1'
f(){ printf '%s\\n' "$( < "${files[$(pick)]}" )"; }
alias pick='echo 2'
f""", 0, b"first\n", minimum=5)

    def test_function_parentheses_from_trailing_space_alias(self):
        self.compare(r"""shopt -s expand_aliases
alias g='g( ' q=')'
g q
{ echo G; }
\g""", 0, b"G\n")

    def test_incomplete_arithmetic_at_end_of_heredoc(self):
        self.compare("echo $((cat <<EOF\n+(\nEOF\n))", 2)

    def test_negated_bracket_pattern_with_closing_bracket_member(self):
        proc = self.command(TONARI, """pat='[^]]'; s='ab^]cd^'
printf '%s' "${s//$pat/z}" """)
        self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"zzz]zzz", b""))

    def test_pipeline_status_with_open_and_closed_reader(self):
        self.compare("""{ echo hi; exit 55; } | { cat >/dev/null; false; }
echo "${PIPESTATUS[*]}"
{ while printf '%04096d\\n' 1; do :; done; } | false
echo "${PIPESTATUS[*]}" """, 0, b"55 1\n141 1\n")

    def test_unquoted_punctuation_in_function_names(self):
        self.compare("""%() { :; }; declare -F '%'; unset '%'; declare -F '%'; echo gone=$?
a,b%() { echo comma; }; 'a,b%'
f?() { echo question; }; 'f?'
""", 0, b"%\ngone=1\ncomma\nquestion\n", minimum=5)
        for shell in self.shells_for(5):
            run = self.command(shell, "a,b%() { echo child; }; export -f 'a,b%'; \"$1\" -c 'a,b%'",
                               "parent", str(shell))
            self.assertEqual((run.returncode, run.stdout, run.stderr), (0, b"child\n", b""))

    def test_posix_function_name_validation_at_definition(self):
        for shell in self.shells_for(5):
            for name in ("a,b%", "eval"):
                with self.subTest(shell=shell, name=name):
                    definition = name + "() { echo replaced; }"
                    for prefix in ("", "register() { " + definition + "; }; register; "):
                        proc = self.command(shell, prefix + "set -o posix; " +
                                            ("register" if prefix else definition) + "; echo after")
                        if name == "a,b%" and shell == BASH and not self.bash_before_53():
                            # Bash 5.3 accepts punctuation as a POSIX extension.
                            self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                                             (0, b"after\n", b""))
                        else:
                            self.assertEqual((proc.returncode, proc.stdout), (2, b""))
                            self.assertTrue(proc.stderr)
                    skipped = self.command(shell, "set -o posix; if false; then " + definition +
                                           "; fi; echo ok")
                    self.assertEqual((skipped.returncode, skipped.stdout, skipped.stderr),
                                     (0, b"ok\n", b""))

    def test_case_attributes_on_arrays_and_export(self):
        self.compare("""declare -u s=one; s+=two; export s+=three; echo "$s"
declare -la a=(AA Bb); a[1]+=CC; echo "${a[@]}"
declare -uA m=([x]=Hi); m[x]+=bye; echo "${m[x]}"
declare +u s; s=Mixed; echo "$s" """, 0,
                     b"ONETWOTHREE\naa bbcc\nHIBYE\nMixed\n", minimum=5)

    def test_prompt_names_job_number_and_terminal_fallback(self):
        self.compare(r"""p='\l'; echo "${p@P}"
p='\j'; sleep 2 & echo "${p@P}" | cat; kill $!; wait $! 2>/dev/null || :
echo "${p@P}" """, 0, b"tty\n1\n0\n", minimum=5)

    def test_nonwhite_ifs_empty_parameter_boundaries(self):
        self.compare("""set -- '' aa '' ''; IFS=x
printf '<%s>' $@; echo; printf '<%s>' pre$*post; echo""", 0,
                     b"<> <aa> <>".replace(b" ", b"") + b"\n<pre><aa><><post>\n")

    def test_explicit_interactive_history_file(self):
        self.env["HISTFILE"] = str(self.cwd / "entries")
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                path = self.cwd / "entries"
                path.write_text("older\n")
                out = subprocess.run([shell, "--noprofile", "--norc", "-i"], cwd=self.cwd,
                    env=self.env, input=b"echo current\nhistory\n", capture_output=True, timeout=5)
                self.assertEqual(out.returncode, 0, out.stderr)
                self.assertIn(b"older", out.stdout)
                self.assertEqual(path.read_text(), "older\necho current\nhistory\n")

    def test_timestamped_history_import_append_and_write(self):
        (self.cwd / "entries").write_bytes(b"#100\nfirst\nsecond\n#120\nthird\n")
        self.compare(r"""HISTTIMEFORMAT='%s '; history -c; history -r entries
history; history -w copy; cat copy
""", 0, b"    1  100 first\nsecond\n    2  120 third\n#100\nfirst\nsecond\n#120\nthird\n",
                     minimum=5)
        out = self.command(TONARI, r"""HISTTIMEFORMAT='%s '; history -r entries
printf '#130\n' >>entries; history -n entries
printf 'next\n' >>entries; history -n entries; history -n entries; history 1
HISTFILE=entries; HISTFILESIZE=2; cat entries""")
        self.assertEqual((out.returncode, out.stdout, out.stderr), (0,
            b"    3  130 next\n#120\nthird\n#130\nnext\n", b""))

    def test_history_limit_preserves_markers_at_block_boundaries(self):
        prefix = b"#100\nfirst\nline\n"
        for tail_size in (16382, 16383, 16384, 16385, 32768):
            with self.subTest(tail_size=tail_size):
                last = b"#200\n" + b"x" * tail_size + b"\nlast\n#300\n"
                (self.cwd / "entries").write_bytes(prefix + last)
                result = self.command(TONARI, "HISTFILE=entries; HISTFILESIZE=1")
                self.assertEqual((result.returncode, result.stderr), (0, b""))
                self.assertEqual((self.cwd / "entries").read_bytes(), last)

    def test_large_plain_history_retains_numbering_and_incremental_offset(self):
        path = self.cwd / "entries"
        data = b"echo a_long_command\n\n\r\n" * 8192 + "#123\n雪\r\nlast\n".encode()
        read = "HISTSIZE=3; history -s pre; history -r entries; echo status=$?; history"
        expected = " 8194  #123\n 8195  雪\n 8196  last\n".encode()
        for shell in self.shells_for(5):
            path.write_bytes(data)
            result = self.command(shell, read + "; printf 'extra\\n' >>entries; history -n entries; history -n entries; history")
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, b"status=0\n" + expected + " 8195  雪\n 8196  last\n 8197  extra\n".encode(), b""))
        path.write_bytes(data + b"\xff\nlater\n")
        result = self.command(TONARI, read)
        self.assertEqual((result.returncode, result.stdout), (0, b"status=1\n" +
                         " 8195  雪\n 8196  last\n 8197  later\n".encode()))
        self.assertIn(b"UTF-8", result.stderr)

    def test_history_journal_retains_times_and_reads_older_rows(self):
        self.env.update(HISTFILE=str(self.cwd / ".bash_history"), HISTTIMEFORMAT="%s ",
                        XDG_STATE_HOME=str(self.cwd / "state"))
        journal = self.cwd / "state/tonari/history"
        journal.parent.mkdir(parents=True)
        journal.write_text("1\t42\t0\t/tmp\tlegacy\n2\t123\t43\t0\t/tmp\tremembered\n")
        result = self.command(TONARI, "history -r; history")
        self.assertEqual((result.returncode, result.stderr, result.stdout),
                         (0, b"", b"    1  ??legacy\n    2  123 remembered\n"))
        fd = self.terminal_session()
        os.write(fd, b"echo record-epoch >marker\r")
        self.read_until(fd, PROMPT)
        entry = [s for s in journal.read_text().splitlines() if s.endswith("echo record-epoch >marker")]
        self.assertEqual(len(entry), 1)
        fields = entry[0].split("\t")
        self.assertEqual(fields[0], "2")
        self.assertLess(abs(int(fields[1]) - time.time()), 30)
        result = self.command(TONARI, "history -r; history 1")
        self.assertIn((fields[1] + " echo record-epoch >marker\n").encode(), result.stdout)

    def test_clock_invalid_locale_retains_last_working_locale(self):
        if not any("fr_fr.utf8" == s.lower().replace("-", "") for s in
                   subprocess.check_output(["locale", "-a"], text=True).splitlines()):
            self.skipTest("requires an installed French UTF-8 locale")
        self.env.pop("LC_ALL")
        self.env["LANG"] = "C"
        self.compare(r"""f(){ echo "$ans"; }; LANG=C
LC_TIME=fr_FR.UTF-8 ans=$(printf '%(%B)T' 0) f; printf '%(%B)T' 0""",
                     0, b"janvier\nJanuary", minimum=5)
        self.compare(r"""LC_TIME=fr_FR.UTF-8 ans=$(TZ=UTC0 printf '%(%B)T' 0) env | grep '^ans='""",
                     0, b"ans=January\n", minimum=5)
        # Restoring the invalid LC_TIME retries it with a warning. As in GNU
        # Bash 5.3.20, the failure keeps the locale that the command used.
        for shell in self.shells_for((5, 3)):
            result = self.command(shell, r"""unset LC_ALL; export TZ=UTC0 LC_TIME=fr_FR.UTF-8
LC_TIME=unavailable_locale; printf '%(%B)T\n' 0
LC_TIME=C printf '%(%B)T\n' 0
printf '%(%B)T\n' 0""")
            self.assertEqual((result.returncode, result.stdout), (0, b"janvier\nJanuary\nJanuary\n"), shell)
            self.assertEqual(result.stderr.count(b"unavailable_locale"), 2, (shell, result))

    def test_source_captures_top_level_debug_arguments(self):
        for content, args, expected in ((":", "", b"2|end top"), (":", " X Y", b"2|end top"),
                                        ("", " X Y", b"1|changed")):
            (self.cwd / "src").write_text(content)
            (self.cwd / "main").write_text('. ./src' + args + '\nset -- changed\nprintf "%s|%s" "${BASH_ARGC[*]}" "${BASH_ARGV[*]}"\n')
            result = subprocess.run([TONARI, "main", "top", "end"], cwd=self.cwd,
                                    env=self.env, capture_output=True)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_streamed_source_observes_bytes_at_current_offset(self):
        (self.cwd / "main").write_text('. <(echo :)\nset -- changed\necho "${BASH_ARGV[*]}"\n')
        for shell in self.shells_for(5):
            result = subprocess.run([shell, "main", "top", "end"], cwd=self.cwd, env=self.env,
                                    capture_output=True, timeout=5)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"end top\n", b""))
        if sys.platform == "darwin":
            (self.cwd / "consumed").write_text(":\n")
            (self.cwd / "main").write_text('exec 7<consumed; read -r row <&7; . /dev/fd/7\n'
                                          'set -- changed; echo "${BASH_ARGV[*]}"\n')
            for shell in self.shells_for(5):
                result = subprocess.run([shell, "main", "top", "end"], cwd=self.cwd,
                                        env=self.env, capture_output=True, timeout=5)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"changed\n", b""))

    def test_recursive_source_debug_arguments_and_return(self):
        (self.cwd / "inner").write_text('printf "inner=%s|%s\\n" "${BASH_ARGC[*]}" "${BASH_ARGV[*]}"\n')
        (self.cwd / "outer").write_text("eval '. ./inner a b'\n. ./inner\n")
        (self.cwd / "main").write_text(
            'shopt -s extdebug\nf(){ . ./outer one; echo "back=$*:${BASH_ARGV[*]}"; }\n'
            'f x y; echo "end=$*:${BASH_ARGV[*]}"\n')
        expected = (b"inner=2 1 2 1|b a one y x top\ninner=1 1 2 1|./inner one y x top\n"
                    b"back=x y:y x top\nend=top:top\n")
        for shell in self.shells_for(5):
            result = subprocess.run([shell, "main", "top"], cwd=self.cwd, env=self.env, capture_output=True)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_clock_crosses_skipped_date_and_half_hour_fold(self):
        for zone, stamp, expected in (
            ("Pacific/Apia", 1325239200, b"2011-12-29 23:59:59 -1000\n2011-12-31 00:00:00 +1400\n"),
            ("Australia/Lord_Howe", 1712415600, b"2024-04-07 01:59:59 +1100\n2024-04-07 01:30:00 +1030\n"),
            ("Asia/Kathmandu", 504901800, b"1985-12-31 23:59:59 +0530\n1986-01-01 00:15:00 +0545\n"),
        ):
            with self.subTest(zone=zone):
                self.env["TZ"] = zone
                for shell in self.shells_for(5):
                    result = self.command(shell, r"""printf '%(%F %T %z)T\n' "$@" """,
                                          "_", str(stamp - 1), str(stamp))
                    if shell == BASH and sys.platform == "darwin":
                        # Darwin can report a modern offset for a historical instant.
                        self.assertEqual([row[:19] for row in result.stdout.splitlines()],
                                         [row[:19] for row in expected.splitlines()])
                    else:
                        self.assertEqual(result.stdout, expected)
                    self.assertEqual((result.returncode, result.stderr), (0, b""))

    def test_unclosed_prompt_date_escape_remains_literal(self):
        source = r"""p='\D{literal %% end'; printf '%s' "${p@P}" """
        for shell in self.shells_for(5):
            expected = br"\D{literal %% end" if shell == TONARI else b"literal % end"
            with self.subTest(shell=shell):
                p = self.command(shell, source)
                self.assertEqual((p.returncode, p.stdout, p.stderr), (0, expected, b""))

    def test_unset_group_indices_keep_the_materialized_snapshot(self):
        for declaration in ("", "declare -a GROUPS; "):
            source = declaration + """n=${#GROUPS[@]}; unset 'GROUPS[0]'; GROUPS[0]=ignored
printf '%s %s\n' "${GROUPS[0]-unset}" "$((n - ${#GROUPS[@]}))"
unset 'GROUPS[@]'; printf '%s %s\n' "${GROUPS[0]-unset}" "${#GROUPS[@]}"
unset GROUPS; GROUPS=(user); echo "${GROUPS[*]}" """
            self.compare(source, 0, b"unset 1\nunset 0\nuser\n", minimum=5)

    def test_clock_prefix_history_and_prompt(self):
        (self.cwd / "rows").write_text("#1704067200\nwinter\n#1719792000\nsummer\n")
        self.env["TZ"] = "CET-1CEST"
        self.compare(r"""export HISTTIMEFORMAT='%F %Z %z '
history -r rows; history
TZ=ABCDEFGH8 printf '%(%Z %z)T\n' 0
p='\D{literal %% end}'; printf '%s\n' "${p@P}"
TZ=UTC0 printf '%(%Z)T\n' 0
printf '%(%Z)T\n' 1719792000""",
                     0, b"    1  2024-01-01 CET +0100 winter\n    2  2024-07-01 CEST +0200 summer\n"
                        b"ABCDEFGH -0800\nliteral % end\nUTC\nCEST\n", minimum=5)

    def test_clock_uses_exported_zone_directory_and_restores_it(self):
        for sub, zone in (("east", "Asia/Tokyo"), ("west", "Pacific/Honolulu")):
            folder = self.cwd / sub
            folder.mkdir()
            (folder / "LocalTest").write_bytes((Path("/usr/share/zoneinfo") / zone).read_bytes())
        script = r"""export TZ=LocalTest TZDIR=$PWD/east
printf '%(%F %T %z)T\n' 0
TZDIR=$PWD/west printf '%(%F %T %z)T\n' 0
printf '%(%F %T %z)T\n' 0"""
        result = self.command(TONARI, script)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, b"1970-01-01 09:00:00 +0900\n1969-12-31 14:00:00 -1000\n"
                             b"1970-01-01 09:00:00 +0900\n", b""))

    def test_clock_explicit_leap_table(self):
        if not Path("/usr/share/zoneinfo/right/UTC").exists():
            self.skipTest("requires leap-aware UTC tzfile")
        self.compare(r"""TZ=right/UTC printf '%(%F %T %s)T\n' 1483228825 1483228826 1483228827""",
                     0, b"2016-12-31 23:59:59 1483228825\n2016-12-31 23:59:60 1483228826\n"
                        b"2017-01-01 00:00:00 1483228827\n", minimum=5)

    @unittest.skipUnless(sys.platform.startswith("linux"), "GNU alternate time fields")
    def test_clock_alternate_fields_and_signed_epoch(self):
        self.compare(r"""TZ=UTC0 printf '%(%OC|%Oj|%Og|%OG|%OT|%Ep|%Eu|%O%%E%)T' 0""",
                     0, b"19|001|70|1970|00:00:00|AM|4|%%", minimum=5)
        result = self.command(TONARI, r"""TZ=UTC0 printf '[%(%-8z|%05s)T]' -3""")
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"[      +0|-0003]", b""))

    def test_array_nested_error_consumes_current_outer_command(self):
        (self.cwd / "bad").write_text("test -v 'a[1/0]'; echo wrong\necho wrong-inner\n")
        for command in (". ./bad", '''eval "test -v 'a[1/0]'"; echo wrong-eval'''):
            (self.cwd / "outer").write_text("a=(one)\n" + command + "; echo wrong-outer\necho next\n")
            for shell in self.shells_for(5):
                result = subprocess.run([shell, "outer"], env=self.env, cwd=self.cwd, capture_output=True)
                self.assertEqual((result.returncode, result.stdout), (0, b"next\n"))
                self.assertTrue(result.stderr)

    def test_printf_time_locale_zone_and_arguments(self):
        self.compare(r"""export TZ=UTC0
printf '[%*.*(%Y-%m-%d)T] %()T %((%Y))T\n' 7 4 0 0 0
printf -v t '%(%F %T %Z %z %s %%s)T;' 0 86400
echo "$t"
TZ=America/New_York printf '%(%F %T %Z %z)T\n' 0 1593604800
printf '%(%Z %z)T\n' 0
""", 0, b"[   1970] 00:00:00 (1970)\n1970-01-01 00:00:00 UTC +0000 0 %s;"
        b"1970-01-02 00:00:00 UTC +0000 86400 %s;\n1969-12-31 19:00:00 EST -0500\n"
        b"2020-07-01 08:00:00 EDT -0400\nUTC +0000\n", minimum=5)

    def test_printf_time_unexported_unset_and_clock(self):
        self.compare(r"""unset TZ
printf -v local '%(%F %T %z)T' 0
TZ=HST10
printf -v t '%(%F %T %z)T' 0
[[ $t == "$local" ]] || exit 1
export TZ
printf '%(%F %T %z)T\n' 0
unset TZ
printf -v t '%(%F %T %z)T' 0
[[ $t == "$local" ]] || exit 2
printf -v start '%(%s)T' -2
sleep 1
printf -v now '%(%s)T'
printf -v explicit '%(%s)T' -1
printf -v again '%(%s)T' -2
(( start == again && now > start && explicit >= now ))
""", 0, b"1969-12-31 14:00:00 -1000\n", minimum=5)

    def test_printf_regional_dates_and_locale_changes(self):
        available = subprocess.check_output(["locale", "-a"], text=True).lower().replace("-", "")
        locales = [name for name in ("de_DE", "ja_JP", "fr_FR", "pl_PL", "fa_IR")
                   if (name.lower() + ".utf8") in available.splitlines()]
        if not locales or len(self.shells_for(5)) < 2:
            self.skipTest("a named UTF-8 locale and GNU Bash 5 are required")
        script = r"""export TZ=UTC0
unset LC_ALL
for lang; do
  LC_TIME=$lang.UTF-8
  printf '%(%A|%B)T|%(%x)T|%(%X)T|%(%r)T|%(%%A|%Z|%z|%s)T\n' 0 0 0 0 0
  case $lang in de_DE|ja_JP) printf '%(%c)T\n' 0;; esac
  LC_ALL=C printf '%(%A|%B)T\n' 0
done
"""
        baseline = self.command(BASH, script, "_", *locales)
        self.assertEqual((baseline.returncode, baseline.stderr), (0, b""))
        if "de_DE" in locales:
            self.assertIn(b"Donnerstag|Januar|", baseline.stdout)
        if "ja_JP" in locales:
            self.assertIn("木曜日|1月|".encode(), baseline.stdout)
        result = self.command(TONARI, script, "_", *locales)
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, baseline.stdout, b""))
        if sys.platform.startswith("linux") and "ja_JP" in locales:
            self.env["LC_ALL"] = "de_DE.UTF-8" if "de_DE" in locales else "C"
            if "de_DE" in locales:
                self.compare("TZ=UTC0 printf '%(%^B|%10B|%#A)T' 0",
                             0, b"JANUAR|    Januar|DONNERSTAG", minimum=5)
            self.env["LC_ALL"] = "ja_JP.UTF-8"
            self.compare("export TZ=UTC0; printf '%(%EC|%Ey|%EY|%Od)T\\n' 0 1556668800 1700000000",
                         0, "昭和|45|昭和45年|一\n令和|01|令和元年|一\n令和|05|令和05年|十四\n".encode(),
                         minimum=5)

            self.compare("TZ=UTC0 printf '%(%OC|%Oj|%Og|%OG|%EY|%_EY|%-EY)T' 1709424000",
                         0, "二十|六十三|二十四|2024|令和06年|令和 6年|令和6年".encode(), minimum=5)

    @unittest.skipUnless(sys.platform.startswith("linux"), "GNU strftime flag semantics")
    def test_printf_time_flags_and_unknown_directives(self):
        self.compare("export TZ=UTC0; printf '%(%^B|%#A|%#p|%#Z|%10B|%05a|%-d|%_d|%0e|%10d|%k|%l|%OY|%Q|%%)T' 0",
                     0, b"JANUARY|THURSDAY|am|utc|   January|00Thu|1| 1|01|0000000001| 0|12|%OY|%Q|%", minimum=5)

    def test_printf_long_time_format(self):
        fmt = "%(" + "%Y" * 1000 + ")T"
        p = self.command(TONARI, 'TZ=UTC0 printf "$1" 0', '_', fmt)
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"1970" * 1000, b""))

    def test_assignment_tildes_and_brace_login_names(self):
        import pwd
        root = os.fsencode(pwd.getpwnam("root").pw_dir)
        self.env["HOME"] = "/home/test"
        self.compare(r"""
v=${u-~:${u-~:~}}
printf '%s\n' "$v" ${u-~:~} "${u-~:~}"
v=${u-a\:~:~}; echo "$v"
printf '%s\n' ~{ro,"ro"}ot {~root,~}/a ~{root,}/x
""", 0, b"/home/test:/home/test:/home/test\n/home/test:~\n~:~\na:~:/home/test\n"
        + root + b"\n~root\n" + root + b"/a\n/home/test/a\n" + root + b"/x\n/home/test/x\n")

    def test_array_assignment_and_argv_contexts(self):
        self.compare(r"""i=3
set -f
a=([1 + 2]=abc [i + 1]=def)
printf '<%s>\n' a[1 + 2]=xxx b[$i]=y "${a[@]}"
{ a[1 + 2]=x true; } 2>/dev/null
echo "$?:${a[3]}"
v=word
a=(hi "$v" [2]="$v" ~ *.txt {a,b}) env | grep '^a='
""", 0, b"<a[1>\n<+>\n<2]=xxx>\n<b[3]=y>\n<abc>\n<def>\n0:abc\n"
        b"a=(hi word [2]=word ~ *.txt {a,b})\n")

    def test_legacy_arithmetic_and_set_options(self):
        self.compare(r"""i=2; a[3]=7
echo "$[a[i+1] * $i]"
set -- old
set +
echo "$#:$*"
set -x -v - x + y
case $- in *x*|*v*) exit 1;; esac
echo "$#:$*"
set -a
f() { local TONARI_LOCAL=value; env | grep '^TONARI_LOCAL='; }
f
declare TONARI_GLOBAL=value
env | grep '^TONARI_GLOBAL='
""", 0, b"14\n1:old\n3:x + y\nTONARI_LOCAL=value\nTONARI_GLOBAL=value\n")

    def test_read_timeouts_on_files_and_invalid_options(self):
        self.compare(r"""read -t 0 </dev/null; echo $?
read -t 0.5 </dev/null; echo $?
for args in '-t -1' '-n x' '-N -1' '-u -3' '-u x' '-k'; do
    read $args </dev/null 2>/dev/null; echo $?
done
""", 0, b"0\n1\n1\n1\n1\n1\n1\n2\n", minimum=5)

    def test_read_uses_tmout_and_preserves_partial_input(self):
        path = self.cwd / "record"
        path.write_bytes(b"x" * 8192 + b"\n")
        self.compare(r"""
TMOUT=.000001 read -r record <record; echo "$?/${#record}"
read -r -t .000001 record <record; echo "$?/${#record}"
for TMOUT in 0 invalid -1; do
    value=before; read value <<<ready; echo "$?/$value"
done
TMOUT=.01 read -r -u 7 value 7<&- 2>/dev/null; echo "$?"
value=old; TMOUT=.01 read -r value </dev/null; echo "$?/$value"
{ sleep .08; echo later; } | { TMOUT=.001 read -t 2 value; echo "$?/$value"; }
""", 0, b"0/8192\n0/8192\n0/ready\n0/ready\n0/ready\n1\n1/\n0/later\n", minimum=5)

        for shell in self.shells_for(5):
            read_fd, write_fd = os.pipe()
            with os.fdopen(read_fd, "rb") as source, os.fdopen(write_fd, "wb", 0) as writer:
                writer.write(b"ready\npartial")
                result = subprocess.run(
                    [shell, "-c", 'read -r line; echo "$?/$line"; '
                     'read -r line; echo "$?/$line"; '
                     'read -r -t 0 line; echo "$?/$line"'],
                    stdin=source, capture_output=True, cwd=self.cwd,
                    env=self.env | {"TMOUT": ".05"}, timeout=3,
                )
                self.assertEqual((result.returncode, result.stdout, result.stderr),
                                 (0, f"0/ready\n{128 + signal.SIGALRM}/partial\n1/partial\n".encode(), b""))

    def test_set_prints_reusable_scalars_and_arrays(self):
        self.compare(r"""__plain=yes
__words='a b'
__new=$'a\nb'
__empty=''
__array=([3]=abc [9]='two words')
set | grep '^__' >vars
cat vars
unset __plain __words __new __empty __array
. ./vars
[[ $__plain == yes && $__words == 'a b' && $__new == $'a\nb' && -v __empty && ${__array[9]} == 'two words' ]]
""", 0, b'__array=([3]="abc" [9]="two words")\n__empty=\n__new=$\'a\\nb\'\n'
        b"__plain=yes\n__words='a b'\n", minimum=5)

    def test_shell_option_queries_echo_and_subscripts(self):
        self.compare(r"""test -o nounset; echo $?
set -u; [[ -o nounset ]]; echo $?
[ -z -a -a ]; echo $?
shopt -s xpg_echo
echo 'a\tb'
v=$(echo 'x\ty'); printf '<%s>\n' "$v"
set -o posix; echo -E 'a\tb'
""", 0, b"1\n0\n0\na\tb\n<x\ty>\n-E a\tb\n", minimum=5)
        self.compare(r"""a=(old)
{ a[]=oops; } 2>/dev/null
echo "$?:${a[0]}"
readonly 'b[2]=bad' 2>/dev/null; echo "$?:${#b[@]}"
""", 0, b"1:old\n1:0\n", minimum=5)

    def test_runtime_home_drives_tilde(self):
        p = self.command(TONARI, 'HOME=/changed; v=${u-~:~}; printf "%s" "$v"')
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"/changed:/changed", b""))

    def test_array_parameter_defaults_preserve_fields(self):
        self.compare(r"""show() { printf '%s' "$#"; for x; do printf '<%s>' "$x"; done; echo; }
a=()
show "${a[@]-empty}" "${a[*]:-empty}"
show "${a[@]+ignored}"
a=('' '' 'two words')
show "${a[@]:-other}" "${a[@]:+present}"
ref='a[@]'; show "${!ref:-other}"
IFS=; a=('' '')
show "${a[@]:-other}" "${a[*]:-other}"
IFS=:
a=('' y); show ${a[@]:-other}
declare -A indirect=([k]=v)
v=blue; show "${!indirect[@]#b}" "${!indirect[@]:-other}"
""", 0, b"2<empty><empty>\n0\n4<><><two words><present>\n3<><><two words>\n"
        b"3<><><other>\n2<><y>\n2<lue><blue>\n", minimum=5)

    def test_compgen_protects_shell_arrays_and_their_references(self):
        script = """check() {
  local name status
  for name in FUNCNAME BASH_SOURCE BASH_LINENO BASH_ARGC BASH_ARGV GROUPS; do
    local -n target=$name
    before=("${target[@]}")
    compgen -V "$name" -W direct; status=$?
    [[ $status == 1 && ${target[*]} == "${before[*]}" ]] || return 2
    compgen -V target -W indirect; status=$?
    [[ $status == 1 && ${target[*]} == "${before[*]}" ]] || return 3
  done
  unset FUNCNAME GROUPS
  compgen -V FUNCNAME -W restored && compgen -V GROUPS -W ordinary || return 4
  printf '%s/%s\\n' "${FUNCNAME[0]}" "${GROUPS[0]}"
}
check one two
"""
        for shell in (TONARI,) if self.bash_before_53() else (BASH, TONARI):
            with self.subTest(shell=shell):
                result = self.command(shell, script)
                self.assertEqual((result.returncode, result.stdout, result.stderr),
                                 (0, b"restored/ordinary\n", b""))

    def test_compgen_fallback_keywords_and_filters(self):
        (self.cwd / "sp-dir").mkdir()
        (self.cwd / "spam.py").touch()
        self.compare(r"""complete -F missing 2>/dev/null; echo $?
compgen -A command whil
compgen -k | grep '^time$'
compgen -o default sp | sort
compgen -o plusdirs -W 'space' sp | sort
compgen -o dirnames sp
""", 0, b"2\nwhile\ntime\nsp-dir\nspam.py\nsp-dir\nspace\nsp-dir\n", minimum=5)
        source = r"""shopt -s extglob; compgen -f -X "!*.@(py)" -- sp"""
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                p = subprocess.run([shell, "--norc", "-ic", source], cwd=self.cwd,
                                   env=self.env, capture_output=True, timeout=5)
                self.assertEqual((p.returncode, p.stdout), (0, b"spam.py\n"), p.stderr)

    def test_pipeline_last_argument_and_parent_scope(self):
        self.compare(""": before
f() { echo "inside:$_"; : changed; }
f arg final
echo "after:$_"
: old
printf x | cat >/dev/null
echo "pipe:$_"
shopt -s lastpipe
printf 'joined\\n' | read -r value
echo "$value:${PIPESTATUS[*]}"
f() { printf x | return 23; echo unreachable; }
f
echo $?
""", 0, b"inside:before\nafter:final\npipe:old\njoined:0 0\n23\n", minimum=5)

    def test_array_initialization_and_attributes(self):
        self.compare("""i=1
a=([100+i++]=$((i++)) [200+i++]=$((i++)))
echo "${!a[*]}:${a[*]}:$i"
a=([0]=3 [a[0]]=7 [a[3]]=new [7]+=er)
echo "${!a[*]}:${a[*]}"
declare -ai attr=([7]=123 [9]=321)
printf '<%s>' "${attr[@]@a}"
prefB=2 prefA=1; printf '<%s>' "${!pref@}"
""", 0, b"103 204:1 2:5\n0 3 7:3 7 newer\n<ai><ai><prefA><prefB>", minimum=5)
        # An element append uses the value already assigned to the same key.
        # Some Bash 5.2 builds lose this value in an associative initializer.
        proc = self.command(TONARI, 'declare -A a=([x]=first [x]+=second); echo "${a[x]}"')
        self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"firstsecond\n", b""))
        self.compare("""a=(x y); i=0; unset -v 'a[i++]'; echo "$i:${a[*]}"
declare v; unset -v 'v[2]' 2>/dev/null; echo "$?"
history -Z 2>/dev/null; echo "$?"
""", 0, b"1:y\n1\n2\n", minimum=5)

    def test_vi_operator_edits_submitted_argument(self):
        for shell in self.shells_for():
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"set -o vi; s(){ printf '<%s>' \"$@\" >vi-result; echo edit''OK; }; echo rea''dy\r")
                self.read_until(fd, b"ready\r\n")
                os.write(fd, b"s hello world")
                self.read_until(fd, b"world")
                os.write(fd, b"\x1b")
                time.sleep(0.65)
                os.write(fd, b"0wcwgoodbye\r")
                self.read_until(fd, b"editOK\r\n")
                self.assertEqual((self.cwd / "vi-result").read_bytes(), b"<goodbye><world>")

    def test_right_leaves_reverse_search_with_an_editable_match(self):
        for shell in self.shells_for():
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"echo editme >match; echo rea''dy\r")
                data = self.read_until(fd, b"ready\r\n")
                if PROMPT not in data.partition(b"ready\r\n")[2]:
                    self.read_until(fd, PROMPT)
                os.write(fd, b"\x12editme")
                self.read_until(fd, b">match")
                os.write(fd, b"\x1b[C\x05; echo changed >> match; echo done''OK\r")
                self.read_until(fd, b"doneOK\r\n")
                self.assertEqual((self.cwd / "match").read_text(), "editme\nchanged\n")
                (self.cwd / "match").unlink()

    def test_arithmetic_keeps_associative_keys_as_data(self):
        self.compare(r"""declare -A A
for key in '\' 'a]b' "x'y" '雪' '$anything'; do
  (( A["$key"] = 42 ))
  (( A["$key"] += 1 ))
  printf '<%s:%s>\n' "$key" "${A[$key]}"
done
i=0; ((0 && A["$((++i))"])); echo "$i"
(( A["$((i++))"] = $((i++)) )); echo "${A[1]}:$i"
""", 0, "<\\:43>\n<a]b:43>\n<x'y:43>\n<雪:43>\n<$anything:43>\n1\n2:3\n".encode(), minimum=5)

    def test_signal_listing_continues_past_invalid_operands(self):
        self.compare("kill -l HUP BAD INT 9999 129 2>/dev/null; echo $?", 0, b"1\n2\nHUP\n1\n")

    def test_regex_tilde_and_unquoted_operators(self):
        # Start both shells with this HOME. Some Bash builds cache tilde's
        # original value even after the HOME variable changes.
        self.env["HOME"] = str(self.cwd / "^a$")
        self.compare("""[[ $HOME =~ ~ ]]; echo "$?"
[[ "$HOME/a" =~ ~/[ab] ]]; echo "$?"
[[ '~' =~ "~" ]]; echo "$?"
[[ '&' =~ (&) ]]; echo "$?"
""", 0, b"0\n0\n0\n0\n")
        p = self.command(TONARI, 'HOME=/changed; printf "%s" ~; [[ "$HOME" =~ ~ ]]')
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"/changed", b""))
        for shell in self.shells_for():
            for operator in ("&", "<>"):
                proc = self.command(shell, "[[ x =~ " + operator + " ]]; echo unexpected")
                self.assertEqual((proc.returncode, proc.stdout), (2, b""))

    def test_unset_removes_a_posix_special_builtin_assignment(self):
        p = self.command(TONARI, """set -o posix
f() { x=42; x=tmp unset x; echo "${x-unset}"; }
f
x=42; x=tmp eval 'unset x'; echo "${x-unset}"
x=42; x=tmp :; echo "$x"
""")
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"unset\nunset\ntmp\n", b""))

    def test_umask_applies_symbolic_clauses_in_order(self):
        proc = self.command(TONARI, "umask 0124; umask a=,a=u && umask")
        self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"0777\n", b""))

    def test_quoted_array_declarations(self):
        self.compare("""false
declare -a 'arr=($? "two words")'
declare -A 'map=([a]=b [c]=d)'
printf '<%s>' "${arr[@]}" "${map[a]}" "${map[c]}"
declare 'arr[0]=(literal)'
echo "${arr[0]}"
""", 0, b"<1><two words><b><d>(literal)\n", minimum=5)

    def test_history_limits_and_incremental_import_after_copy(self):
        self.compare("""printf '%s\\n' one two three > first; cp first second; echo four >>second
history -c; HISTFILE=first history -r; HISTFILE=second history -n
history | awk '{print $NF}'
HISTSIZE=2; history | awk '{print $NF}'
HISTFILE=second; HISTFILESIZE=2; cat second
""", 0, b"one\ntwo\nthree\nfour\nthree\nfour\nthree\nfour\n", minimum=5)
        # Replacing a history file with unrelated content must keep its first line.
        proc = self.command(TONARI, "printf 'one\\n' >a; printf 'six\\nnext\\n' >b; "
                                    "history -r a; history -n b; history | awk '{print $NF}'")
        self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"one\nsix\nnext\n", b""))

    def test_completion_actions_survive_print_and_reload(self):
        actions = ("alias arrayvar binding builtin command directory disabled enabled export "
                   "file function group helptopic hostname job keyword running service setopt "
                   "shopt signal stopped user variable")
        source = """complete $(printf -- '-A %s ' """ + actions + """) probe
line=$(complete -p probe); complete -r probe; eval "$line"; complete -p probe"""
        reference = self.command(BASH, source)
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, reference.stdout, b""))
        self.assertIn(b"-A binding", result.stdout)

    def test_mapfile_overwrites_keep_utf8_and_adjacent_empty_records(self):
        self.compare("""mapfile -t r < <(printf '%s\\n' é ab '' '')
r[0]=xy; printf -v 'r[1]' %s ü; r[-1]=終わり
printf '<%s>' "${r[@]}"; echo
r[-1]=''; r[1]=x; r[2]=more; unset 'r[0]'; r+=(fresh)
printf '<%s>' "${!r[@]}"; echo; printf '<%s>' "${r[@]}"; echo
""", 0, "<xy><ü><><終わり>\n<1><2><3><4>\n<x><more><><fresh>\n".encode(), minimum=4)

    def test_appends_and_arithmetic_at_the_end_of_packed_records(self):
        self.compare("""mapfile -t r < <(printf '%s\\n' '' 9 '')
for ((i=0;i<800;i++)); do r[2]+=x; done
((r[1]++)); r[2]=99; ((r[2]++))
printf '<%s>' "${r[@]}"
""", 0, b"<><10><100>", minimum=4)

    def test_packed_arithmetic_write_refreshes_globignore(self):
        (self.cwd / "10").touch()
        (self.cwd / "11").touch()
        source = "mapfile -t GLOBIGNORE <<< 10; printf '[%s]' 1*; ((GLOBIGNORE[0]++)); printf '<%s>' 1*"
        p = self.command(TONARI, source)
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"[11]<10>", b""))

    def test_mapfile_callback_readonly_names_invoked_builtin(self):
        for name in ("mapfile", "readarray"):
            result = self.command(TONARI, "lock(){ readonly -a ary; }; "
                                  + name + " -tc1 -C lock ary <<<one")
            self.assertEqual((result.returncode, result.stderr),
                             (1, f"tonari: {name}: ary: readonly variable\n".encode()))

    def test_idle_noninteractive_input_reaps_children_and_keeps_wait_status(self):
        gate = self.cwd / "release-child"
        os.mkfifo(gate)
        for launch in ("(read -r line <release-child; exit 7) &",
                       ": <(read -r line <release-child; exit 7)"):
            for reader in ("script", "read", "mapfile"):
                with self.subTest(launch=launch, reader=reader):
                    setup = launch + '\np=$!; echo "$p"\n'
                    finish = 'wait "$p"; echo "status:$?"\n'
                    command = {"read": 'read -r x; echo "$x"\n',
                               "mapfile": 'mapfile -t x; echo "${x[*]}"\n'}.get(reader, "")
                    args = ["-s"] if reader == "script" else ["-c", setup + command + finish]
                    with open(gate, "r+b", buffering=0) as release, subprocess.Popen(
                        [TONARI, "--noprofile", "--norc", *args], cwd=self.cwd, env=self.env,
                        stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                    ) as parent:
                        try:
                            if reader == "script":
                                parent.stdin.write(setup.encode())
                                parent.stdin.flush()
                            self.assertTrue(select.select([parent.stdout], [], [], 5)[0])
                            pid = int(parent.stdout.readline())
                            if reader == "script":
                                parent.stdin.write(b"echo ")
                                parent.stdin.flush()
                            release.write(b"go\n")
                            deadline = time.monotonic() + 3
                            while time.monotonic() < deadline:
                                try:
                                    os.kill(pid, 0)
                                except ProcessLookupError:
                                    break
                                time.sleep(.01)
                            else:
                                self.fail("completed child still has a process table entry")
                            data = b"value\n" + (finish.encode() if reader == "script" else b"")
                            self.assertEqual(parent.communicate(data, timeout=5), (b"value\nstatus:7\n", b""))
                            self.assertEqual(parent.returncode, 0)
                        finally:
                            if parent.poll() is None:
                                parent.kill()
                                parent.communicate()

    def test_blocked_fifo_open_collects_other_children(self):
        for name in ("gate", "release"):
            os.mkfifo(self.cwd / name)
        redirects = ["<gate", ">gate"]
        path_fd = None
        if sys.platform.startswith("linux"):
            # Opening this descriptor path still needs a real FIFO peer.
            path_fd = os.open(self.cwd / "gate", os.O_PATH)
            self.addCleanup(os.close, path_fd)
            redirects.append(f"</dev/fd/{path_fd}")
        for redirect in redirects:
            with self.subTest(redirect=redirect), open(self.cwd / "release", "r+b", buffering=0) as gate:
                script = '(read line <release; exit 7) & p=$!; echo "$p"; : ' + redirect + '; wait "$p"; echo "$?"'
                with subprocess.Popen([TONARI, "-c", script], cwd=self.cwd, env=self.env, stdout=subprocess.PIPE,
                                      stderr=subprocess.PIPE, start_new_session=True,
                                      pass_fds=() if path_fd is None else (path_fd,)) as proc:
                    try:
                        self.assertTrue(select.select([proc.stdout], [], [], 5)[0])
                        pid = int(proc.stdout.readline())
                        gate.write(b"go\n")
                        deadline = time.monotonic() + 3
                        while time.monotonic() < deadline:
                            try:
                                os.kill(pid, 0)
                            except ProcessLookupError:
                                break
                            time.sleep(.01)
                        else:
                            self.fail("child remained in the process table before the FIFO peer connected")
                        peer = os.open(self.cwd / "gate", os.O_RDWR | os.O_NONBLOCK)
                        try:
                            self.assertEqual(proc.communicate(timeout=5), (b"7\n", b""))
                        finally:
                            os.close(peer)
                    finally:
                        if proc.poll() is None:
                            os.killpg(proc.pid, signal.SIGKILL)

    def test_debug_wait_preserves_child_status(self):
        self.compare("trap ':' DEBUG; (exit 37) & wait $!; echo $?", 0, b"37\n")

    def test_reassign_history_limits(self):
        self.compare("""HISTSIZE=10; HISTFILESIZE=10; HISTFILE=hist
printf '%s\\n' one two three >hist; history -r hist
HISTSIZE=1; history | awk '{ print $NF }'
HISTFILESIZE=1; cat hist""", 0, b"three\nthree\n", minimum=5)

    def test_invoked_as_sh(self):
        sh = self.cwd / "sh"
        env = self.env | {"BASH_ENV": str(self.cwd / "bashenv"), "ENV": str(self.cwd / "env")}
        (self.cwd / "bashenv").write_text("echo bashenv\n")
        (self.cwd / "env").write_text('shopt -oq posix; echo "env:$?"\n')
        # Bash 3.2 on macOS exits on a failing "command ." in sh mode.
        for binary in self.shells_for(minimum=5):
            sh.unlink(missing_ok=True)
            sh.symlink_to(binary)
            def run(args, script=None):
                return subprocess.run([str(sh), *args], cwd=self.cwd, env=env, input=script,
                                      capture_output=True, timeout=5)
            with self.subTest(shell=binary):
                proc = run(["-c", "alias x='echo yes'\nx\nv=one :; z=two command :; echo \"$0/$v/${z-_}\"", "custom"])
                self.assertEqual((proc.returncode, proc.stdout), (0, b"yes\ncustom/one/_\n"))
                proc = run(["-i", "+m"], b"fi\necho good\nread -r line\nchild data\necho \"$line\"\n")
                self.assertEqual((proc.returncode, proc.stdout), (0, b"env:1\ngood\nchild data\n"))
                proc = run(["-c", "command . ./missing; echo ok; : <./missing; echo bad"])
                self.assertNotEqual(proc.returncode, 0)
                self.assertEqual(proc.stdout, b"ok\n")
                proc = run(["-c", "3</dev/null >&3"])
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"", b""))
                if binary == TONARI:
                    proc = run(["-c", 'unset v\n<<EOF\n${v=inner}\nEOF\necho "${v-unset}"'])
                    self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"unset\n", b""))
                self.assertNotEqual(run(["-c", "echo >&-"]).returncode, 0)
                self.assertEqual(run(["-c", "kill -s PIPE $$; echo bad"]).returncode, -signal.SIGPIPE)
                proc = run(["-c", "trap '' PIPE; \"$0\" -c 'kill -s PIPE $$; echo ok'"])
                self.assertEqual((proc.returncode, proc.stdout), (0, b"ok\n"))

                proc = run(["-c", "alias blank=; alias e=echo\n{ e first | blank\ncat; }\nf() { return -- 17; }; f; e $?; cd -P -e .; exit -- 56"])
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (56, b"first\n17\n", b""))
                proc = run(["-c", "alias e='echo '; alias a=aa; alias aa=inner\n"
                            "{\ne a world\ne test\n}\nalias both='e one\ne two'\nboth\n"])
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                                 (0, b"inner world\ntest\none\ntwo\n", b""))
                proc = run(["-i", "+m", "-c", "shopt -oq posix"])
                self.assertEqual((proc.returncode, proc.stdout), (0, b"env:1\n"))
                proc = subprocess.run([str(sh), "-i", "+m", "-c",
                                       "trap - USR1; kill -s USR1 $$; echo bad"], env=env,
                                      preexec_fn=lambda: signal.signal(signal.SIGUSR1, signal.SIG_IGN),
                                      stdin=subprocess.DEVNULL, capture_output=True, timeout=5)
                self.assertEqual((proc.returncode, proc.stdout), (-signal.SIGUSR1, b"env:1\n"))

    def test_posix_redirections_precede_prefix_assignments(self):
        sh = self.cwd / "sh"
        sh.symlink_to(TONARI)
        script = r"""show() { printf '<%s>:%s\n' "$v" "$1"; }
v=outer
printf 'input\n' >source
v=$(cat <&5) 5<source show "$(test -e created || echo early)" >created
cat created
v=$(cat <&5) 5<source /usr/bin/env | grep '^v='
v=$(cat <&5) 5<source show bg >background & wait
cat background
v=$(printf z >&4) 4>once true
cat once; echo
v=$(echo wrong >side-effect) true <absent
echo "failed:$?"
test ! -e side-effect || exit 31
test ! -e readonly-file || exit 32
(readonly x; x=bad true >readonly-file)
test -e readonly-file || exit 33
echo "restored:$v"
"""
        p = self.command(sh, script)
        self.assertEqual((p.returncode, p.stdout), (0, b"<input>:early\nv=input\n<input>:bg\nz\nfailed:1\nrestored:outer\n"), p.stderr)
        self.assertIn(b"absent", p.stderr)
        self.assertIn(b"readonly", p.stderr)
        self.assertNotIn(b"invalid file descriptor", p.stderr)
        p = self.command(sh, 'unset red; x=ok /usr/bin/true >"${red:=external}"; '
                             'echo "${red-unset}"; x=ok true >"${red:=builtin}"; echo "$red"')
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"unset\nbuiltin\n", b""))
        p = self.command(sh, 'unset red; x=ok true >"${red:?missing}"; echo unreachable')
        self.assertNotEqual(p.returncode, 0)
        self.assertEqual(p.stdout, b"")
        self.assertIn(b"missing", p.stderr)
        # Bash mode reads the right-hand side before truncating an existing file.
        for shell in (BASH, TONARI):
            p = self.command(shell, "printf old >same; take() { echo \"$v\"; }; v=$(cat same) 3>same take")
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"old\n", b""))

    def test_posix_test_tty_operands(self):
        sh = self.cwd / "sh"
        master, slave = pty.openpty()
        try:
            for shell in (BASH, TONARI):
                sh.unlink(missing_ok=True)
                sh.symlink_to(shell)
                script = """for value in '' x -10; do test -t "$value"; echo $?; done
test -t 0 0<&-; echo $?; test -t 0 </dev/null; echo $?; test -t 0; echo $?
test -t 5 5<&-; echo $?; test -t 5 5</dev/null; echo $?; test -t 5 5<&0; echo $?"""
                p = subprocess.run([sh, "-c", script], stdin=slave, cwd=self.cwd,
                                   env=self.env, capture_output=True, timeout=5)
                if shell == BASH and not self.bash_before_53() and p.stdout.startswith(b"2\n2\n"):
                    # Bash 5.3 diagnoses empty and nonnumeric operands. POSIX
                    # specifies false for an invalid file descriptor number.
                    self.assertEqual((p.returncode, p.stdout), (0, b"2\n2\n1\n1\n1\n0\n1\n1\n0\n"))
                    self.assertEqual(p.stderr.count(b"integer expected"), 2)
                    continue
                self.assertEqual((p.returncode, p.stdout, p.stderr),
                                 (0, b"1\n1\n1\n1\n1\n0\n1\n1\n0\n", b""))
        finally:
            os.close(slave)
            os.close(master)

    def test_seekable_input_assignment_and_child_offsets(self):
        script = self.cwd / "input"
        script.write_text("i=one\nx=old\nx=$i\nread -r line\npayload for read\n"
                          "i=two\nx=$i\nprintf '<%s><%s>\\n' \"$x\" \"$line\"\n"
                          "i=three\nx=$i\ncat\nremaining | bytes\n")
        for binary in (BASH, TONARI):
            sh = self.cwd / "sh"
            sh.unlink(missing_ok=True)
            sh.symlink_to(binary)
            with script.open("rb") as stdin:
                proc = subprocess.run([sh], stdin=stdin, cwd=self.cwd, env=self.env,
                                      capture_output=True, timeout=5)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                             (0, b"<two><payload for read>\nremaining | bytes\n", b""))

    def test_continuations_and_literal_command_cache(self):
        # Physical newlines work in parameter names and operators. Escaped
        # backslashes and quoted here-document bodies retain their bytes.
        script = "name=works\nprintf '<%s>\\n' \"$na\\\nme\" \"${na\\\nme:\\\n+yes}\" " \
                 "\"$name\\\\\nend\"\ncat <<'EOF'\nstring\\\ncontinued\nEOF\n"
        self.compare(script, 0, b"<works>\n<yes>\n<works\\\nend>\nstring\\\ncontinued\n")
        self.compare("foobar=value\nfoo=wrong\nprintf '%s' $foo\\\nbar\n", 0, b"value")
        script_file = self.cwd / "external"
        script_file.write_text("printf '%s/%s\\n' \"$setting\" \"$1\"\n")
        script_file.chmod(0o755)
        self.compare("export setting; for setting in one two; do " +
                     shlex.quote(str(script_file)) + " 'a b'; done",
                     0, b"one/a b\ntwo/a b\n")
        self.compare("set -n; while :; do echo wrong; done; echo wrong", 0)

    def test_posix_declarations_and_error_exit(self):
        for binary in self.shells_for(5):
            sh = self.cwd / "sh"
            sh.unlink(missing_ok=True)
            sh.symlink_to(binary)
            result = self.command(sh, "set -- 'one two'; command command export val=$1; "
                                  "printf '[%s]\\n' \"$val\"; readonly val; export val=other; echo wrong")
            self.assertEqual(result.stdout, b"[one two]\n")
            self.assertNotEqual(result.returncode, 0)
            self.assertTrue(result.stderr)

    def test_notification_wait_honors_prompt_timeout(self):
        for editing in (False, True):
            with self.subTest(editing=editing):
                pid, fd = self.terminal_session(editing=editing, with_pid=True)
                os.write(fd, b"set -b; TMOUT=' +1 '; sleep 2 &\n")
                self.read_until(fd, b"timed out waiting for input")
                self.read_until(fd, None)
                os.waitpid(pid, 0)

    def test_async_notifications_preserve_partial_input_and_wait_status(self):
        fd = self.terminal_session(editing=True, blocked=(signal.SIGCHLD,))
        os.write(fd, b"set -b; (sleep 0.3; exit 7) &\n")
        self.read_until(fd, PROMPT)
        os.write(fd, b"wait $!; echo status=")
        self.read_until(fd, b"Exit 7")
        os.write(fd, b"$?\n")
        self.assertIn(b"status=7", self.read_until(fd, b"status=7"))

    def test_repeated_function_definition_and_positional_frame(self):
        self.compare('set -- outer; f() { shift; printf "%s/%s/%s\\n" "$#" "$1" "${!#}"; }; '
                     'f first "two words" {1..1024}; echo "$#:$1"; '
                     'for a in 1 2; do g(){ echo inner; }; [ "$a" = 1 ] && set -a; done; '
                     'set +a; g; env | grep -q "BASH_FUNC_g%%="; echo "$?"',
                     0, b"1025/two words/1024\n1:outer\ninner\n0\n", minimum=5)

    def test_utf8_substring_endpoints(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        self.compare('v=猫😀abc; printf "<%s>\\n" "${v:1:2}" "${v: -2}" "${v:1:-1}" '
                     '"${v:5:0}" "${v:8:-20}" "${v: -9:2}" "${v:0:200}"',
                     0, "<😀a>\n<bc>\n<😀ab>\n<>\n<>\n<>\n<猫😀abc>\n".encode())
        self.compare('v=abc; printf "%s" "${v:2:-2}"', 1)

    def test_slice_counted_scalar_and_skipped_positional_bounds(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        self.compare(r"""set -- abc; i=0
printf '<%s> %s\n' "${1:9:i++}" "$i" "${2:i++:i++}" "$i" "${1:3:i++}" "$i" "${1:9:1/0}" "$i"
s=雪猫🚀a; for ((j=0;j<9;j++)); do s+=$s; done
x=
for spec in 2043 -2043 1024 -1024; do
    x=${s:spec:4}; echo "$x/${s:spec:4}"
done
declare -n ref=s; x=${ref:2043:-1}; echo "$x"
s+=東; x=${ref:2048:1}; echo "$x"
""", 0, ("<> 0\n<> 0\n<> 1\n<> 1\na雪猫🚀/a雪猫🚀\n猫🚀a雪/猫🚀a雪\n"
         "雪猫🚀a/雪猫🚀a\n雪猫🚀a/雪猫🚀a\na雪猫🚀\n東\n").encode(), minimum=5)

    def test_absent_slice_subject_and_long_positional(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        self.compare(r"""set --; declare -n r=missing
printf '<%s>\n' "${2:0:-1}" "${r:0:-1}" "${!:0:-1}"
printf -v s '%065536d' 0
set -- 雪"$s" 2 3 4 5 6 7 8 9 🚀"$s"
n=; n=${#1}; printf '%s/%s/%s/%s\n' "$n" "${1:0:2}" "${#10}" "${10:0:2}"
shift; echo "${#1}/${1:0:1}"
""", 0, "<>\n<>\n<>\n65537/雪0/65537/🚀0\n1/2\n".encode(), minimum=5)
        self.compare('set -- ""; echo "${1:0:-1}"', 1)

    def test_array_slice_at_greatest_representable_index(self):
        # GNU Bash 5.3 wraps the exclusive endpoint of this valid sparse array.
        source = ('a=([9223372036854775806]=before [9223372036854775807]=last); '
                  'declare -n ref=a; printf "<%s>\\n" "${a[@]: -1:1}" "${ref[@]: -2:2}"; '
                  'v=1 selected="${ref[*]: -1:1}"; printf "<%s>\\n" "$selected"')
        proc = self.command(TONARI, source)
        self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"<last>\n<before>\n<last>\n<last>\n", b""))

    def test_slices_of_dense_sparse_and_mapfile_arrays(self):
        self.compare(r"""show() { printf '[%d]' "$#"; printf '<%s>' "$@"; echo; }
a=(one "" "雪 🌸" four)
show "${a[@]:1:2}"
show "${a[@]: -1}"
show "${a[@]: -9:2}"
show "${a[@]:2:0}"
show "${a[@]:4:999999999999}"
a=([2]=low [7]="" [20]="雪 🌸" [90]=high)
show "${a[@]:3:2}"
show "${a[@]: -71:2}"
show "${a[@]: -100:5}"
declare -n ref=a
show "${ref[@]:7:2}"
mapfile -t lines < <(printf 'zero\n\n雪 🌸\nend\n')
show "${lines[@]:1:2}"
show "${lines[@]: -2:1}"
false | true
show "${PIPESTATUS[@]:0:2}"
declare -A assoc=([only]="kept value")
show "${assoc[@]:1:1}"
show "${a[*]:7:2}"
""", 0, """[2]<><雪 🌸>
[1]<four>
[0]<>
[0]<>
[0]<>
[2]<><雪 🌸>
[2]<雪 🌸><high>
[0]<>
[2]<><雪 🌸>
[2]<><雪 🌸>
[1]<雪 🌸>
[2]<1><0>
[1]<kept value>
[1]< 雪 🌸>
""".encode(), minimum=5)

    def test_length_and_slice_follow_live_bindings(self):
        self.compare('s=outside; f(){ local s=inside; v=$s n=${#v} sub=${v:1:3}; '
                     'echo "$n/$sub"; declare -n ref=s; echo "${#ref}/${ref:1:3}"; }; '
                     'f; a=(zero one); echo "${#a}/${a:1:2}/${#s}"; '
                     'set -- abcdef; echo "${#1}/${1:2:2}"', 0,
                     b"6/nsi\n6/nsi\n4/er/7\n6/cd\n", minimum=5)

    def test_arithmetic_fast_paths_keep_numeric_rules(self):
        self.compare('a[8]=octal; a[10]=decimal; v=010; '
                     'echo "${a[010]}:${a[10]}:$((v++)):$v"; '
                     'declare -n ref=v; let ref++; echo "$v"; '
                     'v=9223372036854775807; ((v++)); echo "$v"', 0,
                     b"octal:decimal:8:9\n10\n-9223372036854775808\n", minimum=5)

    def test_readonly_repeated_definition(self):
        self.compare('for i in 1 2; do g(){ :; }; rc=$?; readonly -f g; done; exit "$rc"', 1)

    def test_captured_printf_appends_and_counts_from_each_format(self):
        self.compare(r"""v=$(printf x; printf '%s' 'a b' '' c; printf '%s\n' q r; printf '%s%n:%d' hi n 4; printf '!'); printf '<%s>\n' "$v" """,
                     0, b"<xa bcq\nr\nhi:4!>\n")

    def test_printf_lists_with_count_conversions_and_literal_n(self):
        self.compare(r"""n=outer; v=$(printf '%s\n' one two; printf 'name:%02d' 7); echo "$v:$n"
v=$(printf 'xy%ln' n; printf 'seen:%s\n' "$n"); echo "$v:$n"
v=$(printf '%%n:%s\n' ok; printf end); echo "$v:$n" """,
                     0, b"one\ntwo\nname:07:outer\nxyseen:2:outer\n%n:ok\nend:outer\n")

    def test_capture_search_preserves_parent_hash_and_path_order(self):
        self.compare('mkdir -p a b; for d in b a; do printf "echo %s\\n" "$d" >"$d/tool"; '
                     'chmod +x "$d/tool"; done; PATH=a:b:/usr/bin:/bin; '
                     'echo "$(tool)"; hash -t tool 2>/dev/null; echo "$?"; '
                     'rm a/tool; echo "$(tool)"; hash -p b/tool tool; echo "$(tool)"',
                     0, b"a\n1\nb\nb\n", minimum=4)

    def test_capture_quoted_executable_preserves_path_status_and_function_scope(self):
        (self.cwd / "my shell").symlink_to("/bin/sh")
        self.compare(r"""tool="$PWD/my shell"; set -- "$tool"
a=$("$1" -c 'printf "%s\n" "$1"; exit 19' sh 'two words'); echo "$?:$a"
b=$("$tool" -c 'printf scalar; exit 7'); echo "$?:$b"
function /bin/echo { marker=inner; printf override; }
marker=outer; tool=/bin/echo; b=$("$tool" ignored); echo "$b:$marker"
export -f /bin/echo 2>/dev/null; echo "export:$?"
command /bin/echo real
set -- /usr/bin/printf; tool=/usr/bin/printf
x=$("$1" '%s' "$BASH_SUBSHELL"); echo "$x"
y=$("$tool" '%s' "$(printf nested)"); echo "$y" """,
                     0, b"19:two words\n7:scalar\noverride:outer\nexport:1\nreal\n1\nnested\n")
        for shell in self.shells_for(minimum=4):
            proc = subprocess.run([shell, "-c",
                                   'set -a; /bin/echo() { printf override; }; '
                                   '"$1" -c "/bin/echo child"', "sh", shell],
                                  env=self.env, cwd=self.cwd, capture_output=True, timeout=8)
            self.assertEqual((proc.returncode, proc.stdout), (0, b"child\n"))
            self.assertIn(b"error importing function definition", proc.stderr)

    def test_large_script_read_ahead_preserves_execution_boundaries(self):
        script = self.cwd / "large.sh"
        prefix = "# a comment\n" * 12000 + "if true; then\n  echo before\nfi\n"
        for shell in self.shells_for():
            script.write_text(prefix + "echo after\n")
            check = subprocess.run([shell, "-n", script], env=self.env, capture_output=True)
            self.assertEqual((check.returncode, check.stdout, check.stderr), (0, b"", b""))
            script.write_text(prefix + "if true; then\n")
            check = subprocess.run([shell, "-n", script], env=self.env, capture_output=True)
            self.assertEqual((check.returncode, check.stdout), (2, b""))
            run = subprocess.run([shell, script], env=self.env, capture_output=True)
            self.assertEqual((run.returncode, run.stdout), (2, b"before\n"))

    def test_syntax_check_releases_only_complete_and_or_lists(self):
        script = self.cwd / "syntax.sh"
        prefix = "message='start\n" + "quoted value\n" * 800 + "'\n"
        chains = "false || true && echo side_effect &\nwait\n" * 20
        for suffix, status in [("", 0), ("true &&\n", 2), ("if true; then\n", 2)]:
            script.write_text(prefix + chains + suffix)
            for shell in self.shells_for():
                run = subprocess.run([shell, "-n", script], env=self.env, capture_output=True)
                self.assertEqual((run.returncode, run.stdout), (status, b""))
                self.assertEqual(bool(run.stderr), bool(status))

    def test_alias_closer_keeps_following_physical_lines(self):
        path = self.cwd / "commands"
        for header, close in (("if true; then", "fi"), ("for i in once; do", "done")):
            source = (f"shopt -s expand_aliases\nalias close={close} skip=''\n{header}\n"
                      f"alias skip='echo CHANGED'\nclose\nskip # {close}\necho end\n")
            path.write_text(source)
            for shell in self.shells_for():
                for args, data in ((["-c", source], None), (["-c", '. "$1"', "sh", path], None),
                                   ([], source.encode())):
                    with self.subTest(header=header, shell=shell, args=args[:1]):
                        run = subprocess.run([shell, *args], env=self.env, cwd=self.cwd,
                                             input=data, capture_output=True, timeout=5)
                        self.assertEqual((run.returncode, run.stdout, run.stderr),
                                         (0, b"CHANGED\nend\n", b""))

    def test_sourced_function_cache_rechecks_text_and_runs_initializers(self):
        script = self.cwd / "defs"
        template = '((++calls))\nf() {\n  local pad=' + 'x' * 512 + '\n  echo VALUE:$calls\n}\n'
        (self.cwd / "replacement").write_text(template.replace("VALUE", "new"))
        for shell in self.shells_for():
            script.write_text(template.replace("VALUE", "old"))
            run = self.command(shell, 'for i in 1 2 3; do . ./defs; f; done; '
                               'cat replacement > defs; . ./defs; f')
            self.assertEqual((run.returncode, run.stdout, run.stderr),
                             (0, b"old:1\nold:2\nold:3\nnew:4\n", b""))

    def test_loop_parameter_refresh_after_fallback(self):
        for shell in self.shells_for():
            run = self.command(shell, 'b=B; for a in 1 2 3 4 5; do '
                               'if [[ $a = 4 ]]; then unset b; elif [[ $a = 5 ]]; then b=C; fi; '
                               'printf "%s:%s\\n" "$a" "$b"; done')
            self.assertEqual((run.returncode, run.stdout, run.stderr),
                             (0, b"1:B\n2:B\n3:B\n4:\n5:C\n", b""))

    def test_large_sourced_group_keeps_next_alias_read(self):
        path = self.cwd / "commands"
        path.write_text("{\n#" + "p" * (32 * 1024) + "\nalias skip='echo CHANGED'\n}\nskip\n")
        for shell in self.shells_for():
            run = self.command(shell, "shopt -s expand_aliases\nalias skip=''\n" + '. "$1"', "sh", path)
            self.assertEqual((run.returncode, run.stdout, run.stderr), (0, b"CHANGED\n", b""))

    def test_large_sourced_function_preserves_read_boundaries(self):
        path = self.cwd / "definitions"
        source = ("large() {\n: <<'END'\n}\nEND\n" + "# padded\n" * 16000
                  + 'echo "$LINENO:$1"\n}\nlarge inside\n'
                  + 'echo "$LINENO:outside"\n'
                  + """printf '%s\\n' 'echo appended' >>"$1"\n""")
        for shell in self.shells_for():
            path.write_text(source)
            p = self.command(shell, '. "$1"', "sh", path)
            # Tonari follows a growing large named source, like its normal file reader.
            appended = b"appended\n" if shell == TONARI else b""
            self.assertEqual((p.returncode, p.stdout, p.stderr),
                             (0, b"16005:inside\n16008:outside\n" + appended, b""))

    def test_large_function_keeps_later_script_writes_visible(self):
        path = self.cwd / "commands"
        prefix = ('f(){\n#' + 'x' * 35000 + '\na="' + 'x' * 40000 + '\n'
                  + 'x' * 84000 + '"\n}\n'
                  + '''"$1" -c 'import os,sys; os.pwrite(os.open(sys.argv[1],os.O_WRONLY),b"echo NEW\\n",220000)' "$0"\n''')
        for shell in self.shells_for():
            for growing in (False, True):
                head = ('cat "$0.tail" >> "$0"\n' if growing else '') + prefix
                footer = '#' + 'x' * (220000 - len(head) - 2) + '\necho OLD\n#' + 'x' * 86000
                path.write_text(head if growing else head + footer)
                path.with_suffix(".tail").write_text(footer)
                p = subprocess.run([shell, path, sys.executable], env=self.env, capture_output=True)
                self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"NEW\n", b""))

    def test_large_group_reads_footer_with_current_options(self):
        path = self.cwd / "commands"
        for pad in (34 * 1024, 132 * 1024):
            source = "{\n#" + "x" * pad + "\nset -v\nfalse\n}\n# footer\n\n"
            path.write_text(source)
            for shell in self.shells_for():
                entries = [[path], ["-c", '. "$1"', "sh", path]]
                if pad < 128 * 1024:
                    entries.append(["-c", source])
                for args in entries:
                    with self.subTest(shell=shell, pad=pad, mode=args[0]):
                        run = subprocess.run([shell, *args], env=self.env, capture_output=True)
                        self.assertEqual((run.returncode, run.stdout, run.stderr),
                                         (1, b"", b"# footer\n\n"))

    def test_large_file_group_continues_at_the_next_physical_line(self):
        path = self.cwd / "commands"
        source = ("{\n#" + "x" * (132 * 1024)
                  + '\nprintf "%s\\n" \'echo line-"$LINENO"\' >>"$0"\n'
                  + "set -v\nfalse\n}\n# footer\n\n")
        for shell in self.shells_for():
            path.write_text(source)
            run = subprocess.run([shell, path], env=self.env, capture_output=True)
            self.assertEqual((run.returncode, run.stdout, run.stderr),
                             (0, b"line-9\n", b'# footer\n\necho line-"$LINENO"\n'))

    @unittest.skipUnless(sys.platform == "darwin", "Darwin /dev/fd shares the file offset")
    def test_large_sourced_group_preserves_shared_fd_read_ahead(self):
        path = self.cwd / "commands"
        path.write_text("{\n#" + "x" * (132 * 1024)
                        + '\nIFS= read -r line <&9; echo "<$line>"\n}\n# footer\n')
        for shell in self.shells_for():
            run = self.command(shell, 'exec 9<"$1"; . /dev/fd/9', "sh", path)
            self.assertEqual((run.returncode, run.stdout, run.stderr), (0, b"<>\n", b""))

    @unittest.skipUnless(sys.platform == "darwin", "Darwin /dev/fd shares the file offset")
    def test_rewound_sourced_fd_before_large_function(self):
        path = self.cwd / "commands"
        (self.cwd / "shared").symlink_to("/dev/fd/9")
        path.write_text('if [[ -z $once ]]; then once=1; "$2" -c '
                        "'import os; os.lseek(9, 0, 0)'; fi\n"
                        + 'f(){\n:\n#' + 'p' * 164000 + '\n}\nf\n')
        for shell in self.shells_for():
            p = self.command(shell, 'exec 9<"$1"; . ./shared', "sh", path, sys.executable)
            # The rewind makes an incomplete definition in Tonari's streaming reader.
            self.assertEqual(p.returncode, 2 if shell == TONARI else 0)
            self.assertEqual(p.stdout, b"")

    @unittest.skipUnless(sys.platform == "darwin", "Darwin /dev/fd shares the file offset")
    def test_sourced_group_does_not_replay_after_shared_fd_rewind(self):
        path = self.cwd / "commands"
        position = "\"$2\" -c 'import os; print(os.lseek(9, 0, os.SEEK_CUR))'"
        invoke = 'exec 9<"$1"; . /dev/fd/9; ' + position
        for footer in ("", "# footer\n", "# unterminated footer"):
            for append in (False, True):
                for shell in self.shells_for():
                    source = ("{\n#" + "x" * (132 * 1024) + "\necho group-$n\n"
                              + 'if [[ -z $n ]]; then n=1; "$2" -c \'import os; os.lseek(9, 0, 0)\'; '
                              + ('printf \'\\necho appended\\n\' >>"$1"; ' if append else "")
                              + "fi\n}\n" + footer)
                    path.write_text(source)
                    with self.subTest(shell=shell, footer=footer, append=append):
                        result = self.command(shell, invoke, "sh", path, sys.executable)
                        # Tonari follows appends to a named script. Bash sources its snapshot.
                        follows_append = append and shell == TONARI
                        expected = (b"group-\n" + (b"appended\n" if follows_append else b"")
                                    + str(path.stat().st_size if follows_append else 0).encode() + b"\n")
                        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_case_file_crosses_read_window(self):
        path = self.cwd / "arms.sh"
        arms = "".join(f'k{i})\ny=$(echo {i})\necho "$y" >/dev/null\n;;\n'
                       for i in range(3000))
        self.assertGreater(len(arms), 128 * 1024)
        for key in (0, 2999, 3000):
            path.write_text(f'x=k{key}\ncase $x in\n{arms}esac\necho "$y/$LINENO"\n')
            for shell in self.shells_for():
                for args in ([path], ["-c", '. "$1"', "sh", path]):
                    with self.subTest(key=key, shell=shell, mode=args[0]):
                        r = subprocess.run([shell, *args], env=self.env, capture_output=True, timeout=10)
                        self.assertEqual((r.returncode, r.stdout, r.stderr),
                                         (0, f"{key if key < 3000 else ''}/12004\n".encode(), b""))

    def test_case_for_list_accepts_esac_as_data(self):
        script = 'case q in\n  q) for w in esac; do echo "$w"; done ;;\nesac\n'
        path = self.cwd / "word.sh"
        path.write_text(script)
        for args in ([path], []):
            r = subprocess.run([TONARI, *args], input=script.encode(), env=self.env,
                               capture_output=True, timeout=5)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"esac\n", b""))

    def test_stopped_job_label_and_bare_wait(self):
        for setup, label in (("", b"Stopped"), ("set -o posix; ", b"Stopped(SIGSTOP)")):
            r = self.command(TONARI, setup + """sleep 3 & p=$!
for ((i=0;i<100;i++)); do
    # Darwin can drop a SIGSTOP that arrives while the child is in exec.
    kill -STOP "$p"
    jobs -s >stopped
    [[ -s stopped ]] && break
    sleep .01
done
jobs -l
jobs -s
kill -CONT "$p"; kill "$p"; wait""")
            self.assertEqual((r.returncode, r.stderr), (0, b""))
            long, short = r.stdout.splitlines()
            self.assertIn(b"sleep 3", long)
            self.assertNotIn(b"Running", long)
            if sys.platform == "darwin":
                self.assertIn(signal.strsignal(signal.SIGSTOP).encode(), long)
            self.assertEqual(short.split()[1], label)
        r = self.command(TONARI, """
for i in {1..8}; do { :; } & done
for i in {1..8}; do /usr/bin/true; done
wait; jobs; echo end""")
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"end\n", b""))

    def test_case_lookahead_preserves_alias_and_line_number(self):
        script = self.cwd / "case.sh"
        source = ("shopt -s expand_aliases\ncase x in\nx) : <<'BODY'\n"
                  "case text in\ncase text in\nBODY\nalias report=echo ;;\nesac\n"
                  "report line-$LINENO\ncase z in\nz) report end ;;\nesac\n")
        for prefix in ("", "#" + "x" * (128 * 1024 - 70) + "\n"):
            script.write_text(prefix + source)
            for shell in self.shells_for():
                run = subprocess.run([shell, script], env=self.env, capture_output=True)
                line = 10 if prefix else 9
                self.assertEqual((run.returncode, run.stdout, run.stderr),
                                 (0, f"line-{line}\nend\n".encode(), b""))

    def test_large_standalone_unquoted_field_boundaries(self):
        pad = "木🌱" * 96
        for shell in self.shells_for():
            def fields(code, value):
                p = self.command(shell, code + '; printf "<%s>" "$@"', "sh", value)
                self.assertEqual((p.returncode, p.stderr), (0, b""))
                return p.stdout.decode()

            v = pad + "  \t\nleft\rside\vstill\fhere  right "
            self.assertEqual(fields("v=$1; set -- $v", v),
                             "<" + pad + "><left\rside\vstill\fhere><right>")
            self.assertEqual(fields('v=$1; set -- "$v"', v), "<" + v + ">")
            self.assertEqual(fields('v=$1; set -- before $v after', ' \t\n' * 100),
                             "<before><after>")
            self.assertEqual(fields('v=$1; set -- "pre"$v"post"', pad + " middle end"),
                             "<pre" + pad + "><middle><endpost>")
            self.assertEqual(fields("IFS=:; v=$1; set -- $v", pad + ":x y::z"),
                             "<" + pad + "><x y><><z>")
            (self.cwd / "match.txt").touch()
            self.assertEqual(fields('v=$1; set -- $v', pad + " ?.txt *.txt"),
                             "<" + pad + "><?.txt><match.txt>")
            self.assertEqual(fields('shopt -s extglob; v=$1; set -- $v', pad + " @(match).txt"),
                             "<" + pad + "><match.txt>")

    def test_named_tilde_in_arguments_and_assignments(self):
        import pwd
        home = os.fsencode(pwd.getpwnam("root").pw_dir)
        self.compare("""path=~root/bin
printf '<%s>' ~root "$path" '~root/bin' ~ro"ot" ~tonari_missing_user_0432/bin""",
                     0, b"<" + home + b"><" + home + b"/bin><~root/bin><~root><~tonari_missing_user_0432/bin>")

    def test_nested_output_with_redefined_builtins(self):
        self.compare("""v=$(echo $(echo $(echo deep))); printf '[%s]' "$v"
echo() { builtin echo "fn:$1"; }; v=$(echo $(echo value)); printf '[%s]' "$v"
unset -f echo; f() { echo -en 'abc'; }; v=$(f); printf '[%s]' "$v"
v=$(echo $(echo "$BASH_SUBSHELL")); printf '[%s]' "$v" """,
                     0, b"[deep][fn:fn:value][abc][2]")

    def test_self_prefixed_assignments_preserve_the_old_value(self):
        self.compare("""s=abc; x=XYZ; s=$s$x; s="${s}:$s"; printf '<%s>' "$s"
i=0; a=(A B); declare -n next='a[i++]'; i=$i$next; printf '<%s>' "$i"
unset s; s=$s'!'; printf '<%s>' "$s"
declare -i n=3; n=$n+1; printf '<%s>' "$n"
a=(a b); a=$a/$a; printf '<%s>' "${a[@]}"
v='*.rs'; [[ $v == '*.rs' ]] && printf literal; [[ xxx.rs == *.rs ]] && printf glob
shopt -s nocasematch; [[ xyz == XYZ ]] && printf folded""",
                     0, b"<abcXYZ:abcXYZ><0A><!><4><a/a><b>literalglobfolded", minimum=5)

    def test_append_and_array_count_through_references(self):
        self.compare("""v=ab; v+=cd; f() { local v=local; v+=x; printf '<%s>' "$v"; }; f
declare -n ref=v; ref+=ef; printf '<%s>' "$v"
a=([2]="" [75]=tail); declare -n r=a; declare -A m=([one]=x [two]="")
printf '<%s>' "${#a[@]}" "${#r[@]}" "${#m[*]}"; unset 'a[75]'; printf '<%s>' "${#r[@]}" """,
                     0, b"<localx><abcdef><2><2><2><1>", minimum=5)

    def test_export_updates_the_selected_nameref_element_once(self):
        cases = (
            ("a=(A B); i=0; declare -n r='a[i++]'; export r+=x",
             'echo "$?/$i/${a[*]}"', b"0/1/Ax B\n"),
            ("i=4; declare -n q='a[i++]'; declare -n r=q; export r+=x",
             'echo "$?/$i/${!a[*]}/${a[*]}"', b"0/5/4/x\n"),
            ("declare -ai a=(4 7); i=0; declare -n r='a[i++]'; export r+='i++'",
             'echo "$?/$i/${a[*]}"', b"0/2/5 7\n"),
            ("a=(a b); declare -n r='a[-1]'; export r+=z", 'echo "$?/${a[*]}"', b"0/a bz\n"),
            ("declare -A a=([label]=old); declare -n r='a[label]'; export r+=x",
             'echo "$?/${a[label]}"', b"0/oldx\n"),
            ("declare -A a=(); k='space key'; declare -n r='a[$k]'; export r=x; export r+=y",
             'echo "$?/${a[$k]}/${#a[@]}"', b"0/xy/1\n"),
            ("declare -A a=([0]=A [1]=B); i=0; declare -n r='a[$((i++))]'; export r+=x",
             'echo "$?/$i/${a[0]}/${a[1]}"', b"0/1/Ax/B\n"),
        )
        for shell in self.shells_for(5):
            for setup, check, expected in cases:
                with self.subTest(shell=shell, setup=setup):
                    p = self.command(shell, setup + "; " + check)
                    self.assertEqual((p.returncode, p.stdout), (0, expected))
                    if shell == TONARI:
                        self.assertEqual(p.stderr, b"")
                    elif bash_version() >= (5, 3):
                        self.assertIn(b"not a valid identifier", p.stderr)

        # The stored key still needs its first expansion with array_expand_once.
        for mode in ("-s", "-u"):
            p = self.command(TONARI, "shopt " + mode + " array_expand_once; "
                             "declare -A a=([label]=old); k=label; declare -n r='a[$k]'; "
                             'export r+=x; printf "%s/%s/%s" "$?" "${a[label]}" "${#a[@]}"')
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"0/oldx/1", b""))

    def test_export_nameref_element_errors_and_attributes(self):
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                p = self.command(shell, "a=(a); declare -n r='a[0]'; export r+=x; "
                                 's=$?; declare -p a; exit "$s"')
                self.assertEqual(p.returncode, 0)
                self.assertIn(b'"ax"', p.stdout)
                if shell == TONARI:
                    self.assertIn(b"declare -ax a=", p.stdout)
                    self.assertEqual(p.stderr, b"")
                elif bash_version() >= (5, 3):
                    self.assertIn(b"declare -a a=", p.stdout)
                    self.assertIn(b"not a valid identifier", p.stderr)
                p = self.command(shell, "a=(A B); readonly -a a; i=0; declare -n r='a[i++]'; "
                                 'export r+=x tail=ok; s=$?; echo "$i/${a[*]}/$tail"; exit "$s"')
                self.assertEqual(p.returncode, 1)
                self.assertIn(b"readonly variable", p.stderr)
                if shell == TONARI:
                    self.assertEqual(p.stdout, b"0/A B/ok\n")
                elif bash_version() >= (5, 3):
                    self.assertEqual(p.stdout, b"1/A B/ok\n")
                p = self.command(shell, "declare -ai a=(7); declare -n r='a[0]'; "
                                 "export r+='1/0'; echo after")
                self.assertEqual((p.returncode, p.stdout), (1, b""))
                self.assertIn(b"division by 0", p.stderr)

        for expr in ("@", "*"):
            for shell in self.shells_for(5):
                with self.subTest(shell=shell, expr=expr):
                    p = self.command(shell, "declare -A a=([k]=old); declare -n r='a[" + expr + "]'; "
                                     'export r+=x; s=$?; echo "${a[k]}/${#a[@]}"; exit "$s"')
                    self.assertEqual((p.returncode, p.stdout), (1, b"old/1\n"))
                    self.assertIn(b"bad array subscript", p.stderr)

        for decl in ("-a", "-A"):
            with self.subTest(decl=decl):
                script = ("declare " + decl + " a; declare -n r='a[$(printf marker > marker)]'; "
                          'export r+=x tail=ok; s=$?; echo "${#a[@]}/$tail"; exit "$s"')
                p = self.command(TONARI, script)
                self.assertEqual((p.returncode, p.stdout), (1, b"0/ok\n"))
                self.assertIn(b"invalid indirect array subscript", p.stderr)
                self.assertFalse((self.cwd / "marker").exists())

    def test_export_visibility_after_repeated_child_launches(self):
        self.env["FROM_PARENT"] = "parent"
        self.compare("""probe() { /bin/sh -c 'echo "${FROM_PARENT-missing}/${NEW_NAME-missing}"'; }
probe
export -n FROM_PARENT
NEW_NAME=local
probe; probe
export FROM_PARENT=outer NEW_NAME=new
inside() { local FROM_PARENT=inner; export -n NEW_NAME; probe; }
inside
probe
export NEW_NAME
unset FROM_PARENT
probe""", 0, b"parent/missing\nmissing/missing\nmissing/missing\ninner/missing\nouter/missing\nmissing/new\n")

    def test_external_can_duplicate_inherited_log_descriptor(self):
        self.compare("""exec 5>log
/bin/sh -c 'echo err >&2; echo out' >&5 2>&1
/bin/sh -c 'echo visible; echo logged >&2' 2>&5
/bin/cat log
exec 5>&-
{ /bin/echo wrong >&5; } 2>/dev/null || echo closed""",
                     0, b"visible\nerr\nout\nlogged\nclosed\n")

    def test_missing_command_is_rechecked_and_redirects_take_effect(self):
        self.compare("""PATH=.:/usr/bin:/bin
{ later; echo missing=$?; } 2>err
echo 'echo found' >later; chmod +x later; later
chmod -x later; hash -r; { later; echo denied=$?; } 2>err
{ another >made; echo redirected=$?; } 2>err
[ -e made ] && echo created; rm -f later made""",
                     0, b"missing=127\nfound\ndenied=126\nredirected=127\ncreated\n")

    def test_missing_command_null_redirects_and_path_search_edge_cases(self):
        self.compare("""mkdir -p d1 d2 d3 d4/asdir
printf '#!/bin/sh\\necho ok-exec\\n' > d3/cmd_after_nonexec
chmod +x d3/cmd_after_nonexec
printf 'not exec\\n' > d1/cmd_after_nonexec
printf 'only nonexec\\n' > d1/only_nonexec
printf '#!/nonexistent/interp\\n' > d2/bad_interp
chmod +x d2/bad_interp
PATH="$PWD/no1:$PWD/no2:$PWD/d4:$PWD/d1:$PWD/d2:$PWD/d3:/usr/bin:/bin"
no_such_cmd 2>/dev/null; echo "null2=$?"
no_such_cmd >/dev/null 2>&1; echo "null12=$?"
err=$(no_such_cmd >/dev/null 2>&1 >/dev/null; echo $?)
no_such_cmd >/dev/null 2>errfile; echo "null1=$? haserr=$(test -s errfile && echo yes || echo no)"
x=$(no_such_cmd 2>/dev/null); echo "sub=$?:$x"
asdir 2>/dev/null; echo "dir=$?"
x=$(cmd_after_nonexec); echo "after=$?:$x"
only_nonexec 2>/dev/null; echo "nonexec=$?"
x=$(only_nonexec 2>/dev/null); echo "subnonexec=$?"
trap 'echo err:$?' ERR
no_such_cmd 2>/dev/null; echo "trapped=$?"
trap - ERR""",
                     0,
                     b"null2=127\nnull12=127\nnull1=127 haserr=yes\nsub=127:\ndir=127\n"
                     b"after=0:ok-exec\nnonexec=126\nsubnonexec=126\n"
                     b"err:127\ntrapped=127\n")
        # Bash 5.3 changed missing-interpreter exit status from 127 to 126.
        self.compare("""mkdir -p d2
printf '#!/nonexistent/interp\n' > d2/bad_interp
chmod +x d2/bad_interp
PATH="$PWD/d2:/usr/bin:/bin"
bad_interp 2>/dev/null; echo "interp=$?"
x=$(bad_interp 2>/dev/null); echo "subinterp=$?" """,
                     0,
                     b"interp=126\nsubinterp=126\n",
                     minimum=(5, 3))
        self.compare("""command_not_found_handle() { echo "hook:$1"; return 42; }
no_such_cmd 2>/dev/null; echo "hooked=$?" """,
                     0,
                     b"hook:no_such_cmd\nhooked=42\n",
                     minimum=4)

    def test_missing_command_pipe_stderr_preserves_sigpipe_and_long_diagnostics(self):
        # Open-pipe stderr and trap fallback both report 127 without consuming unrelated CWD files,
        # while a real PATH executable with a missing shebang interpreter still reports 126.
        data = self.cwd / "data.txt"
        data.write_text("#!/no/such/interp\n" + "x" * 300 + "\nline2\n", encoding="utf-8")
        (self.cwd / "probe_cmd").symlink_to("/dev/fd/3")
        bin_dir = self.cwd / "bin"
        bin_dir.mkdir()
        bad_script = bin_dir / "bad_shebang"
        bad_script.write_text("#!/no-such-interpreter-9999\necho never\n", encoding="utf-8")
        bad_script.chmod(0o755)
        for shell in self.shells_for(4):
            proc = self.command(
                shell,
                """exec 3<data.txt
probe_cmd
rc1=$?
IFS= read -r first <&3
trap ':' USR1
no_such_pipe_cmd
rc2=$?
printf '%d:%s:%d\\n' "$rc1" "$first" "$rc2" """,
            )
            self.assertEqual(
                (proc.returncode, proc.stdout),
                (0, b"127:#!/no/such/interp:127\n"),
                shell,
            )
            self.assertIn(b"probe_cmd: command not found", proc.stderr, shell)
            self.assertIn(b"no_such_pipe_cmd: command not found", proc.stderr, shell)
        # Bash 5.3+ exits 126 on a missing shebang interpreter; verify direct PATH execution too.
        for shell in self.shells_for((5, 3)):
            proc = subprocess.run(
                [shell, "--noprofile", "--norc", "-c", "bad_shebang"],
                cwd=self.cwd,
                env={**self.env, "PATH": f"{bin_dir}:/usr/bin:/bin"},
                stdin=subprocess.DEVNULL,
                capture_output=True,
                timeout=5,
            )
            self.assertEqual(proc.returncode, 126, shell)
            self.assertIn(b"bad interpreter", proc.stderr, shell)
        # Broken-pipe stderr: default & caught PIPE trap yield 141; ignored PIPE yields 127.
        for shell in self.shells_for(4):
            for script, expected in [
                ('no_such_pipe_cmd; echo "after=$?"', b"after=141\n"),
                ('trap "echo trapped" PIPE; no_such_pipe_cmd; echo "after=$?"', b"after=141\n"),
                ('trap "" PIPE; no_such_pipe_cmd; echo "after=$?"', b"after=127\n"),
            ]:
                r_fd, w_fd = os.pipe()
                os.close(r_fd)
                try:
                    proc = subprocess.run(
                        [shell, "--noprofile", "--norc", "-c", script],
                        cwd=self.cwd,
                        env=self.env,
                        stdin=subprocess.DEVNULL,
                        stdout=subprocess.PIPE,
                        stderr=w_fd,
                        timeout=5,
                    )
                finally:
                    os.close(w_fd)
                self.assertEqual((proc.returncode, proc.stdout), (0, expected), (shell, script))

    def test_complete_overwrite_and_target_order_matches_bash(self):
        self.compare("""complete -D -W "def1"
complete -I -W "init1"
complete -E -W "emp1"
complete -W "one two" cmd_b cmd_a
complete -o filenames -S / -W "three" cmd_a cmd_b cmd_c
complete -W "solo" cmd_solo
compopt -o nospace cmd_solo
complete -p | LC_ALL=C sort
complete -r cmd_b
complete -p cmd_a cmd_c cmd_solo
complete -p cmd_b 2>/dev/null; echo "removed=$?"
complete -r -E
complete -p -D -I
complete -p -I""",
                     0,
                     b"complete -W 'def1' -D\n"
                     b"complete -W 'emp1' -E\n"
                     b"complete -W 'init1' -I\n"
                     b"complete -o filenames -W 'three' -S '/' cmd_a\n"
                     b"complete -o filenames -W 'three' -S '/' cmd_b\n"
                     b"complete -o filenames -W 'three' -S '/' cmd_c\n"
                     b"complete -o nospace -W 'solo' cmd_solo\n"
                     b"complete -o filenames -W 'three' -S '/' cmd_a\n"
                     b"complete -o filenames -W 'three' -S '/' cmd_c\n"
                     b"complete -o nospace -W 'solo' cmd_solo\n"
                     b"removed=1\n"
                     b"complete -W 'def1' -D\n"
                     b"complete -W 'init1' -I\n",
                     minimum=5)

    def test_literal_prefix_builtin_respects_attributes_and_restores(self):
        self.compare("""printf '  a b  \\n  c d  \\n' > raw.txt
printf 'x1,y1\\nx2,y2\\n' > csv.txt
orig_ifs=$IFS
out=""
while IFS= read -r line; do out="${out}[$line]"; done < raw.txt
[[ $IFS == "$orig_ifs" ]] && echo "ifs-restored:$out"
out=""
while IFS=, read -r a b; do out="${out}($a/$b)"; done < csv.txt
[[ $IFS == "$orig_ifs" ]] && echo "csv-restored:$out"
for k in 1 2 3 4; do
  if [ "$k" -eq 4 ]; then
    read() { printf 'fn:%s\\n' "$IFS"; }
  fi
  IFS=: read -r v <<< "p:q"
done
echo "after-fn:$v"
unset -f read
ro=init
{
  for k in 1 2 3 4; do
    if [ "$k" -eq 4 ]; then readonly ro; fi
    ro=changed printf 'ro:ok\\n'
  done
} 2>ro.err
echo "after-ro:$ro err=$(test -s ro.err && echo yes || echo no)" """,
                     0,
                     b"ifs-restored:[  a b  ][  c d  ]\n"
                     b"csv-restored:(x1/y1)(x2/y2)\n"
                     b"fn::\n"
                     b"after-fn:p:q\n"
                     b"ro:ok\n"
                     b"ro:ok\n"
                     b"ro:ok\n"
                     b"ro:ok\n"
                     b"after-ro:init err=yes\n",
                     minimum=5)

    def test_literal_quoted_bracket_and_test_follow_live_bindings(self):
        self.compare("""i=0; s=0
while [ "$i" -lt 4 ]; do s=$((s+i)); i=$((i+1)); done
echo "sum=$s"
a=hi; b=hi
for k in 1 2 3; do
  if [ "$k" -eq 2 ]; then unset a; fi
  if [ "$k" -eq 3 ]; then target=hi; declare -n a=target; fi
  test "$a" = "$b" && echo "eq:$k" || echo "ne:$k"
done
unset -n a; a=1
for k in 1 2; do
  if [ "$k" -eq 2 ]; then test() { echo "fn-test:$*"; return 0; }; fi
  test "$a" = 1 && echo "ok:$k"
done
unset -f test
(set -u; a=1; for k in 1 2; do [ "$k" -eq 2 ] && unset a; [ "$a" = 1 ]; done) 2>/dev/null
echo "nounset=$?" """,
                     0,
                     b"sum=6\n"
                     b"eq:1\n"
                     b"ne:2\n"
                     b"eq:3\n"
                     b"ok:1\n"
                     b"fn-test:1 = 1\n"
                     b"ok:2\n"
                     b"nounset=1\n",
                     minimum=5)

    def test_unquoted_single_field_fast_path_respects_ifs_glob_and_empty(self):
        self.compare("""touch f1.txt f2.txt
x=hello
for k in 1 2 3 4 5; do
  case $k in
    2) x="" ;;
    3) x="a  b" ;;
    4) x="f*.txt" ;;
    5) IFS=:; x="p:q" ;;
  esac
  printf '<%s>' $x; echo ""
done
IFS=$' \\t\\n'
i=0
while [ $i -lt 3 ]; do
  echo "n=$i"
  i=$((i+1))
done""",
                     0,
                     b"<hello>\n"
                     b"<>\n"
                     b"<a><b>\n"
                     b"<f1.txt><f2.txt>\n"
                     b"<p><q>\n"
                     b"n=0\nn=1\nn=2\n",
                     minimum=5)

    def test_extglob_direct_group_matches_dotfile_and_nested_alternatives(self):
        self.compare("""shopt -s extglob
for s in "" a ab abc axxxb axxxc .a .hidden b cd cxxd; do
  r1=0; [[ $s == @(a|ab|abc|a*b) ]] && r1=1
  r2=0; [[ $s == ?(a|@(b|c*d)) ]] && r2=1
  r3=0; [[ $s == @(|.a) ]] && r3=1
  echo "$s:$r1:$r2:$r3"
done
touch .dot1 file1
echo glob: @(*|x)""",
                     0,
                     b":0:1:1\na:1:1:0\nab:1:0:0\nabc:1:0:0\naxxxb:1:0:0\naxxxc:0:0:0\n"
                     b".a:0:0:1\n.hidden:0:0:0\nb:0:1:0\ncd:0:1:0\ncxxd:0:1:0\n"
                     b"glob: file1\n",
                     minimum=5)

    def test_repeated_array_operands_read_the_current_binding(self):
        self.compare(r"""
a=("a b" '*' '' 日本)
step=1
for ((i=0;i<4;i++)); do
    v=${a[i%4]}
    printf '<%s>' "$v" "${a[i*step]}"
    a[i + 1]=${a[i]}
done
echo
for ((i=0;i<3;i++)); do
    printf '<%s>' "${a[i+1]}"
    if ((i==0)); then unset a; declare -A a; a[i+1]=literal; fi
    if ((i==1)); then unset a; a=([3]=sparse); fi
done
echo
""", 0, b"<a b>" * 8 + b"\n<a b><literal><sparse>\n", minimum=5)

    def test_repeated_array_operands_fall_back_without_replay(self):
        self.compare(r"""
a=(zero one two three four five six seven eight)
i=0; k=010; j=1
for ((n=0;n<3;n++)); do
    printf '<%s>' "${a[i++]}" "${a[k-n]}" "${a[j-2]}"
done
echo "$i"
i=0
for ((n=0;n<3;n++)); do a[i++]=${a[n+1]}; done
echo "$i:${a[0]}:${a[1]}:${a[2]}"
declare -A m=([a]='a b' [b]='*')
for key in a b c; do printf '<%s>' "${m[$key]}"; done
""", 0, b"<zero><eight><eight><one><seven><eight><two><six><eight>3\n"
         b"3:one:two:three\n<a b><*><>", minimum=5)

    def test_indexed_array_fast_assign_handles_octal_negative_assoc_and_aliasing(self):
        self.compare("""a=()
for ((i=0;i<4;i++)); do a[$i]=v$i; done
i=010; a[$i]=octal
i=-1; a[$i]=last
ref=2; i=ref; a[i]=indirect
k=1; a[$k]=$a
echo "a:${a[0]}:${a[1]}:${a[2]}:${a[3]}:${a[8]}"
declare -A m=()
for ((i=0;i<3;i++)); do m[$i]=m$i; done
echo "m:${m[0]}:${m[1]}:${m[2]}"
a=(one two); readonly a
(i=0; a[$i]=fail) 2>/dev/null; echo "ro=$? val=${a[0]}" """,
                     0,
                     b"a:v0:v0:indirect:v3:last\n"
                     b"m:m0:m1:m2\n"
                     b"ro=1 val=one\n",
                     minimum=5)

    def test_trap_signal_number_lookup_and_ignored_reset(self):
        self.compare("""trap '' hup sigint 15
trap -p HUP INT TERM
trap - HUP SIGINT 15
trap -p HUP INT TERM
trap '' SIGEXIT 2>/dev/null; echo "sigexit=$?" """,
                     0,
                     b"trap -- '' SIGHUP\n"
                     b"trap -- '' SIGINT\n"
                     b"trap -- '' SIGTERM\n"
                     b"sigexit=1\n",
                     minimum=5)

    def test_assoc_and_indexed_fast_read_write_edge_cases(self):
        self.compare("""declare -A A B
k=7
A["k$k"]="short"
A["long"]="x$(printf '0123456789%.0s' {1..15})"
B["k$k"]="${A[k$k]}"
B['k$k']="literal_sq"
B["long"]="${A[long]}"
r=""
r="${A[k$k]}"
r2=""
r2="${A[missing]}"
arr=(zero one two)
i=2
ri=""
ri="${arr[$i]}"
idx=(sub0 sub1)
A["p$idx"]="arr_sub"
declare -l lower=""
lower="${A[k$k]}"
lower="UPPER"
A[up]="HELLO"
lower="${A[up]}"
echo "b1=${B[k7]} bsq=${B['k$k']} blen=${#B[long]} r=$r r2=<$r2> ri=$ri p=${A[psub0]} low=$lower"
(set -u; r="${A[missing]}") 2>/dev/null; echo "nounset_assoc=$?"
(set -u; r="${arr[99]}") 2>/dev/null; echo "nounset_idx=$?"
readonly A
(A[k7]=fail) 2>/dev/null; echo "ro=$? keep=${A[k7]}" """,
                     0,
                     b"b1=short bsq=literal_sq blen=151 r=short r2=<> ri=two p=arr_sub low=hello\n"
                     b"nounset_assoc=1\n"
                     b"nounset_idx=1\n"
                     b"ro=1 keep=short\n",
                     minimum=5)

    def test_array_join_fast_assign_respects_ifs_at_star_empty_and_self(self):
        self.compare("""arr=(one two three)
s="init"; t="init"
s="${arr[*]}"; t="${arr[@]}"
echo "def:s=<$s> t=<$t>"
IFS=:
s="${arr[*]}"; t="${arr[@]}"
u=${arr[*]}; v=${arr[@]}
echo "colon:s=<$s> t=<$t> u=<$u> v=<$v>"
IFS=""
s="${arr[*]}"; t="${arr[@]}"
echo "emptyifs:s=<$s> t=<$t>"
IFS=", "
s="${arr[*]}"
echo "multi:s=<$s>"
IFS=:
empty=()
s="nonempty"; s="${empty[*]}"
echo "emptyarr:s=<$s>"
self=(a b)
self="${self[*]}"
echo "self=<${self[0]}:${#self[@]}>"
nums=(2 3); IFS=+
declare -i num=0
num="${nums[*]}"
echo "int=$num"
readonly ro=fixed
(ro="${arr[*]}") 2>/dev/null; echo "ro=$? val=$ro" """,
                     0,
                     b"def:s=<one two three> t=<one two three>\n"
                     b"colon:s=<one:two:three> t=<one two three> u=<one:two:three> v=<one two three>\n"
                     b"emptyifs:s=<onetwothree> t=<one two three>\n"
                     b"multi:s=<one,two,three>\n"
                     b"emptyarr:s=<>\n"
                     b"self=<a:b:2>\n"
                     b"int=5\n"
                     b"ro=1 val=fixed\n",
                     minimum=5)
        self.env["LC_ALL"] = "en_US.UTF-8"
        self.compare('arr=(one two three); IFS="・"; s="x"; s="${arr[*]}"; printf "<%s>\\n" "$s"',
                     0, "one・two・three\n".replace("one", "<one").replace("\n", ">\n").encode(),
                     minimum=5)

    def test_eval_plain_assignment_fast_path_respects_guards_and_quotes(self):
        self.compare("""v_1=init
eval "v_1=hello_world"
u="$_"
eval "v_1='a b'"
q="$v_1"
eval "v_1="
e="$v_1"
eval "fresh=brand_new"
eval "v_1=~"
if [ "$v_1" = ~ ] && [ "$v_1" != "~" ]; then t=expanded; else t="raw:$v_1"; fi
declare -u upper=init
eval "upper=abc"
declare -i num=1
eval "num=2+3"
eval "v_1=multi; echo side"
echo "u=$u q=<$q> e=<$e> fresh=$fresh tilde=$t upper=$upper num=$num v1=$v_1"
readonly rvar=keep
(eval "rvar=bad") 2>/dev/null; echo "ro=$? rvar=$rvar"
traced=$( (set -x; v_1=a; eval "v_1=traced") 2>&1 )
case "$traced" in *v_1=traced*) echo "xtrace=ok" ;; *) echo "xtrace=miss:$traced" ;; esac
dbg=0
trap 'dbg=$((dbg+1))' DEBUG
eval "v_1=after_dbg"
trap - DEBUG
echo "dbg=$((dbg >= 2)) v1=$v_1" """,
                     0,
                     b"side\n"
                     b"u=v_1=hello_world q=<a b> e=<> fresh=brand_new tilde=expanded upper=ABC num=5 v1=multi\n"
                     b"ro=1 rvar=keep\n"
                     b"xtrace=ok\n"
                     b"dbg=1 v1=after_dbg\n",
                     minimum=5)

    def test_trim_fast_assign_handles_wildcard_literal_quoted_self_and_fallback(self):
        self.compare("""P="alpha_beta_gamma_beta_delta"
S="dir/sub/dir/file.tar.gz"
r=""
r="${P#*beta_}"; a="$r"
r="${P##*beta_}"; b="$r"
r="${S%.*}"; c="$r"
r="${S%%.*}"; d="$r"
r="${P#alpha_}"; e="$r"
r="${P%_delta}"; f="$r"
Q="*foo_bar*"
r="${Q#"*foo"}"; g="$r"
r="${Q%"bar*"}"; h="$r"
r="${P#*}"; i="$r"
r="${P##*}"; j="$r"
r="${P%*}"; k="$r"
r="${P%%*}"; l="$r"
M="xxa?byy"
r="${M#*"a?b"}"; m="$r"
r="${P#a*gamma_}"; n="$r"
r="${P#?lpha_}"; o="$r"
long="$(printf 'a/%.0s' {1..70})end"
r="$long"; r="${r#*/}"; r="${r%%/*}"; p="$r"
echo "a=$a|b=$b|c=$c|d=$d|e=$e|f=$f|g=$g|h=$h|i=$i|j=$j|k=$k|l=$l|m=$m|n=$n|o=$o|p=$p"
unset U
r="old"; r="${U#*x}"; echo "unset=<$r>"
(set -u; r="${U#*x}") 2>/dev/null; echo "nounset=$?" """,
                     0,
                     b"a=gamma_beta_delta|b=delta|c=dir/sub/dir/file.tar|d=dir/sub/dir/file|"
                     b"e=beta_gamma_beta_delta|f=alpha_beta_gamma_beta|g=_bar*|h=*foo_|"
                     b"i=alpha_beta_gamma_beta_delta|j=|k=alpha_beta_gamma_beta_delta|l=|"
                     b"m=yy|n=beta_delta|o=beta_gamma_beta_delta|p=a\n"
                     b"unset=<>\n"
                     b"nounset=1\n",
                     minimum=5)

    def test_devnull_redirect_cache_respects_ulimit_fd_protection_and_errors(self):
        self.compare("""S="hello world"
for ((i=0;i<5;i++)); do
  printf '%s\\n' "$S" >/dev/null
  echo "$S" >/dev/null
  echo "$S" >>/dev/null
  : >/dev/null
  unset _never_set 2>/dev/null
  kill -0 $$ 2>/dev/null
done
set -C
echo noclobber >/dev/null
echo "nc=$?"
set +C
printf '%d\\n' notnum >/dev/null 2>p5_err
rc=$?
[ -s p5_err ] && echo "p_err=yes:$rc" || echo "p_err=no:$rc"
rm -f p5_err
readonly ro_u=1
unset ro_u 2>/dev/null; echo "ro_unset=$?"
(ulimit -n 16; for fd in {3..15}; do eval "exec $fd>/dev/null" || exit 9; done; echo "ulimit_ok")
""",
                     0,
                     b"nc=0\n"
                     b"p_err=yes:1\n"
                     b"ro_unset=1\n"
                     b"ulimit_ok\n",
                     minimum=5)

    def test_parameter_alternative_slice_case_and_replace_fast_paths(self):
        self.compare("""S="present"; U=""; unset low_unset
r=""
r="${S:-$(echo BOOM)}"; a="$r"
r="${U:-fallback}"; b="$r"
r="${U-fallback}"; c="$r"
r="${low_unset:-from_unset}"; d="$r"
r="${S:+alt}"; e="$r"
r="${U:+$(echo BOOM)}"; f="$r"
r="${U+empty_present}"; g="$r"
echo "alt:$a|$b|<$c>|$d|$e|<$f>|$g"
T="abcdefghijklmnopqrstuvwxyz"
off=4; len=10
r="${T:4:10}"; s1="$r"
r="${T:20}"; s2="$r"
r="${T:$off:$len}"; s3="$r"
r="${T: -3}"; s4="$r"
r="${T:99:5}"; s5="$r"
echo "slice:$s1|$s2|$s3|$s4|<$s5>"
C="Hello_World"
r="${C,,}"; c1="$r"
r="${C^^}"; c2="$r"
r="${C,}"; c3="$r"
r="${C^}"; c4="$r"
r="${C~~}"; c5="$r"
r="${C~}"; c6="$r"
C2="MiXeD"; C2="${C2,,}"; c7="$C2"
r="${C,,[HW]}"; c8="$r"
echo "case:$c1|$c2|$c3|$c4|$c5|$c6|$c7|$c8"
P="alpha_beta_gamma_beta_delta"
r="${P//beta/BETA}"; p1="$r"
r="${P/beta/BETA}"; p2="$r"
r="${P/#alpha/ALPHA}"; p3="$r"
r="${P/%delta/DELTA}"; p4="$r"
r="${P/beta/[&]}"; p5="$r"
r="pre:"; r+="${P/beta/B}"; p6="$r"
P2="$P"; P2="${P2//beta/X}"; p7="$P2"
echo "rep:$p1|$p2|$p3|$p4|$p5|$p6|$p7"
""",
                     0,
                     b"alt:present|fallback|<>|from_unset|alt|<>|empty_present\n"
                     b"slice:efghijklmn|uvwxyz|efghijklmn|xyz|<>\n"
                     b"case:hello_world|HELLO_WORLD|hello_World|Hello_World|hELLO_wORLD|hello_World|mixed|hello_world\n"
                     b"rep:alpha_BETA_gamma_BETA_delta|alpha_BETA_gamma_beta_delta|"
                     b"ALPHA_beta_gamma_beta_delta|alpha_beta_gamma_beta_DELTA|"
                     b"alpha_[beta]_gamma_beta_delta|pre:alpha_B_gamma_beta_delta|"
                     b"alpha_X_gamma_X_delta\n",
                     minimum=5)

    def test_colon_arithmetic_and_single_array_append_fast_paths(self):
        self.compare("""i=0
: $((i+=1))
u="$_"
: $((i+=4))
echo "i=$i u=$u"
(: $((1/0))) 2>/dev/null; echo "div0=$?"
arr=()
x="hello world"
long="$(printf '0123456789%.0s' {1..15})"
arr+=("$x")
arr+=("lit")
arr+=("$long")
sp="a b"
arr+=($sp)
touch g1.m g2.m
arr+=(*.m)
declare -l low=(); low+=("ABC")
declare -i ints=(); ints+=("2+3")
echo "n=${#arr[@]} a0=<${arr[0]}> a1=<${arr[1]}> a2len=${#arr[2]} a3=<${arr[3]}> a4=<${arr[4]}> a5=<${arr[5]}> a6=<${arr[6]}> low=${low[0]} int=${ints[0]}"
readonly roa=(keep)
(roa+=("bad")) 2>/dev/null; echo "ro=$? len=${#roa[@]}"
""",
                     0,
                     b"i=5 u=1\n"
                     b"div0=1\n"
                     b"n=7 a0=<hello world> a1=<lit> a2len=150 a3=<a> a4=<b> a5=<g1.m> a6=<g2.m> low=abc int=5\n"
                     b"ro=1 len=1\n",
                     minimum=5)

    def test_eval_new_append_and_indexed_fast_paths(self):
        self.compare("""eval "nv_1=hello"
eval "va_1+=abc"
eval "va_1+=def"
arr=(a b c)
eval "arr[1]=B"
eval "arr[4]=E"
eval "arr[-1]=LAST"
declare -i num=2
eval "num+=3"
set -a
eval "exported_new=yes"
set +a
exp=$(sh -c 'printf "%s" "$exported_new"')
echo "nv=$nv_1 va=$va_1 arr=${arr[0]}:${arr[1]}:${arr[4]} num=$num exp=$exp"
readonly ro=keep
(eval "ro+=x") 2>/dev/null; echo "ro=$? val=$ro"
""",
                     0,
                     b"nv=hello va=abcdef arr=a:B:LAST num=5 exp=yes\n"
                     b"ro=1 val=keep\n",
                     minimum=5)

    def test_overnight_review_regressions(self):
        # D1: char_count invalidation after array join
        # D2/D11: eval special setters (RANDOM, GROUPS) & synthesized append (PS4+=, OPTERR+=)
        # D3/D5/D6/D7: /dev/null redirect descriptor visibility, read-only stdout, EMFILE at 64, pending dup
        # D4: nocasematch on literal replace
        # D8: GLOBIGNORE refresh on assoc element update
        # D9: field splitting for unquoted : $((...))
        # D10: PIPESTATUS live lookup in :- / :+
        # D16: non-ASCII whitespace rejected in fast slice bounds
        # D17: leading LF/VT accepted in trap numeric signal
        self.compare("""s=long; n=${#s}; a=(x y); s="${a[*]}"; echo "join_len=${#s}"
eval 'RANDOM=7'; r1=$RANDOM; r2=$RANDOM; echo "rand_diff=$((r1 != r2))"
g=$GROUPS; eval 'GROUPS=99'; [[ $GROUPS == "$g" ]]; echo "groups_kept=$?"
eval 'PS4+=foo'; echo "ps4=<$PS4>"
eval 'OPTERR+=2'; echo "opterr=<$OPTERR>"
(: >/dev/null 2>&12) 2>/dev/null; echo "baddup=$?"
(echo hello 1</dev/null) 2>/dev/null; echo "ro_stdout=$?"
echo ok >/dev/null; [[ -c /dev/fd/10 ]]; echo "fd10_exposed=$?"
(ulimit -Sn 64; for fd in {3..62}; do eval "exec $fd>/dev/null" || exit 9; done; : >/dev/null; e1=$?; echo hi >/dev/null; e2=$?; unset _no_such 2>/dev/null; e3=$?; echo "emfile=$e1:$e2:$e3") 2>/dev/null
shopt -s nocasematch; s=ABC; r=x; r=${s/b/x}; echo "ncm=$r"; shopt -u nocasematch
mkdir -p gi_dir && (cd gi_dir && touch one two && declare -A GLOBIGNORE && word=one && GLOBIGNORE[0]=$word && echo gi *)
f(){ IFS=2; : $((123)); echo "colon_u=$_"; : "$((123))"; echo "colon_q=$_"; }; f
r=x; PIPESTATUS=xyz; false; r=${PIPESTATUS:-fallback}; echo "ps=$r"
(x=abcdef; n=$'\\u00a02'; r=old; r=${x:$n:1}) 2>/dev/null; echo "nbsp_slice=$?"
trap : $'\\n15'; echo "lf_trap=$?"
trap - 15
""",
                     0,
                     b"join_len=3\n"
                     b"rand_diff=1\n"
                     b"groups_kept=0\n"
                     b"ps4=<+ foo>\n"
                     b"opterr=<12>\n"
                     b"baddup=1\n"
                     b"ro_stdout=1\n"
                     b"fd10_exposed=1\n"
                     b"emfile=1:1:1\n"
                     b"ncm=AxC\n"
                     b"gi two\n"
                     b"colon_u=3\n"
                     b"colon_q=123\n"
                     b"ps=1\n"
                     b"nbsp_slice=1\n"
                     b"lf_trap=0\n",
                     minimum=5)
        # R2-1..R2-5: UTF-8 slice safety, unset BASH_XTRACEFD 2>/dev/null, kill EXIT trap 2>/dev/null, missing-cmd EMFILE
        self.compare("""(BASH_XTRACEFD=2; unset BASH_XTRACEFD 2>/dev/null; echo after >&2; echo "xtrace_rc=$?") 2>&1
(: >/dev/null; ulimit -Sn 3; round2_absent_cmd 2>/dev/null; echo "absent_emfile=$?") 2>/dev/null
""",
                     0,
                     b"after\nxtrace_rc=0\nabsent_emfile=1\n",
                     minimum=5)
        self.env["LC_ALL"] = "en_US.UTF-8"
        self.compare("""s='é'; r=old; r=${s:0:1}; echo "utf8_slice=$r" """,
                     0,
                     "utf8_slice=é\n".encode(),
                     minimum=5)
        for shell in self.shells_for(minimum=5):
            p = self.command(shell, """trap 'kill -l bad 2>&1' EXIT; f(){ kill -TERM "$$" 2>/dev/null; }; f""")
            self.assertEqual(p.returncode, -signal.SIGTERM)
            self.assertIn(b"invalid signal specification", p.stdout)
        # D12: collation invalidation after case conversion and replace into LC_COLLATE (Darwin locale collation; musl strcoll_l is ASCII)
        if sys.platform == "darwin":
            self.compare("""unset LC_ALL
shopt -u globasciiranges
LC_COLLATE=C
[[ B == [a-z] ]]; a=$?
c=En_US.UTF-8; LC_COLLATE=${c,}
[[ B == [a-z] ]]; b=$?
s=en_US.UTF-8; LC_COLLATE=${s//en_US.UTF-8/C}
[[ B == [a-z] ]]; d=$?
echo "collate=$a:$b:$d" """,
                         0,
                         b"collate=1:0:1\n",
                         minimum=5)

    def test_indexed_assignment_uses_the_live_subscript_once(self):
        self.compare("""x=1; y=2; a=(one two)
a[$x$y]=twelve
i=0; a[i++]+=!
a[-1]+=!
a[07]=seven
idx=(0 3); a[${idx[1]}]=three
printf '%s ' "$i" "${a[@]}"; printf '%s' "${a[12]}"
""", 0, b"1 one! two three seven twelve! twelve!", minimum=4)

    def test_empty_fc_and_top_level_return(self):
        self.compare('fc -lnr; echo "list=$?"; fc -s 2>/dev/null; echo "repeat=$?"; '
                     'return 0 2>/dev/null; echo "return=$?"',
                     0, b"list=0\nrepeat=1\nreturn=2\n", minimum=5)
        self.compare('return 1 2 2>/dev/null', 1, minimum=5)

    def test_scalar_copy_refreshes_child_env_and_collation(self):
        self.compare("""export x=old; y=new
/usr/bin/printenv x
x=$y
/usr/bin/printenv x
echo "$x"
unset x
x=init
set -a
x=$y
/usr/bin/printenv x
set +a""",
                     0,
                     b"old\nnew\nnew\nnew\n",
                     minimum=4)
        if sys.platform == "darwin":
            self.compare("""unset LC_ALL
shopt -u globasciiranges
LC_COLLATE=C
v=en_US.UTF-8
[[ B == [a-z] ]]; a=$?
LC_COLLATE=$v
[[ B == [a-z] ]]; b=$?
echo "$a:$b" """,
                         0,
                         b"1:0\n",
                         minimum=(4, 3))

    def test_complete_pr_lookup_nonregular_empty_command_and_histcmd_attr(self):
        self.compare("""complete -a one
complete -pr
echo "rc1=$?"
complete -p one
complete -rp one
echo "rc2=$?"
complete -p one""",
                     0,
                     b"complete -a one\n"
                     b"rc1=0\n"
                     b"complete -a one\n"
                     b"complete -a one\n"
                     b"rc2=0\n"
                     b"complete -a one\n",
                     minimum=4)
        self.compare("""PATH=/dev command -v null; echo "cv=$?"
PATH=/dev type -P null; echo "tp=$?"
PATH=/dev type -a null 2>/dev/null; echo "ta=$?"
mkdir -p sub_dir
PATH="$PWD" command -v sub_dir; echo "dir=$?"
(set -o posix; PATH=/dev command -v null; echo "px=$?")
rm -rf first second
mkdir -p first second
mkfifo -m 0600 first/tool
mkfifo -m 0700 second/tool
PATH="first:second" type -P tool; echo "fP=$?"
PATH="first:second" command -v tool; echo "fv=$?"
(set -o posix; out=$(PATH="first:second" command -v tool); rc=$?; echo "${out#"$PWD/"}"; echo "fp=$rc")
PATH="first:second" type -a tool | wc -l | tr -d ' '
rm -f first/tool second/tool
mkfifo -m 0700 first/tool
printf '#!/bin/sh\\n' >second/tool && chmod 0700 second/tool
PATH="first:second" type -P tool; echo "rP=$?"
PATH="first:second" type -a tool | wc -l | tr -d ' '""",
                     0,
                     b"/dev/null\ncv=0\n/dev/null\ntp=0\nta=1\ndir=1\npx=1\n"
                     b"second/tool\nfP=0\nsecond/tool\nfv=0\nsecond/tool\nfp=0\n1\n"
                     b"first/tool\nrP=0\n2\n",
                     minimum=4)
        self.compare("""(unset PATH; "") 2>&1 | grep -o "No such file or directory"
(PATH=/usr/bin; "") 2>&1 | grep -o "command not found"
HISTCMD=99
printf '<%s:%s>\\n' "$HISTCMD" "${HISTCMD@a}" """,
                     0,
                     b"No such file or directory\ncommand not found\n<0:i>\n",
                     minimum=5)

    def test_extglob_star_followed_by_nullable_choice_or_plus_matches_empty_suffix(self):
        # Suffix replacement also admits an empty alternative after the subject.
        p = self.command(TONARI, """shopt -s extglob nocasematch
p='@(|q)'; s=A; echo "${s/%$p/[&]}" """)
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"A[]\n", b""))
        # Intentional improvement over GNU Bash 5.3.20, which fails on *@(a|) and *+(a|) matching "b".
        p = self.command(TONARI, """shopt -s extglob
p='*@(a|)'; [[ b == $p ]]; a=$?
q='*+(a|)'; [[ b == $q ]]; b=$?
r='*@(a|c)'; [[ b == $r ]]; c=$?
s='*+(a|c)'; [[ b == $s ]]; d=$?
t='@(a|ab|abc)'; [[ ab == $t ]]; e=$?
u='@(w000|w001|w002)'; case w002 in $u) f=0;; *) f=1;; esac
echo "$a:$b:$c:$d:$e:$f" """)
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"0:0:1:1:0:0\n", b""))
        self.compare("""shopt -s extglob
p='*@(*b|)a'
s="a$(printf '%04000d' 0)"
r=${s#$p}
tail="$(printf 'é%.0s' {1..40})"
u="x${tail}a${tail}"
ru=${u#$p}
lu=${u##$p}
[[ $ru == "$tail" && $lu == "$tail" ]] && utf8=ok || utf8=bad
echo "${#r}:${r:0:4}:${utf8}" """,
                     0,
                     b"4000:0000:ok\n",
                     minimum=4)
        # Longest-prefix and nested transparent groups on 4,000 bytes stall in Bash 5.3; verify Tonari directly.
        p = self.command(TONARI, """shopt -s extglob
p='*@(*b|)a'
q='*@(@(*b)|)a'
r='*+(@(*b)|)a'
s="a$(printf '%04000d' 0)"
miss="$(printf '%04000d' 0)"
l1=${s##$p}; l2=${s##$q}; l3=${s##$r}
m1=${miss#$q}; m2=${miss##$q}
aa="$(printf 'a%.0s' {1..2000})"
rep='+(*b|a)'; a1=${aa##$rep}
opt="x$(printf '?(a)%.0s' {1..500})"; xa="x${aa}"; x1=${xa#$opt}
optb="x$(printf '?(a)%.0s' {1..200})bc"
s_hit="x$(printf 'a%.0s' {1..64})bcZ"; s_miss="x$(printf 'a%.0s' {1..64})bZ"
h1=${s_hit#$optb}; m3=${s_miss#$optb}
echo "${#l1}:${#l2}:${#l3}:${#m1}:${#m2}:${#a1}:${#x1}:${h1}:${#m3}" """)
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"4000:4000:4000:4000:4000:0:2000:Z:67\n", b""))

    def test_arithmetic_error_discards_current_input_but_nounset_exits(self):
        for shell in self.shells_for(5):
            for script, status, output in [
                (b"echo $((42x)); echo wrong\necho recovered\n", 0, b"recovered\n"),
                (b"set -u\necho $((absent + 1))\necho wrong\n", 1, b""),
                (b"echo $((02#0110))\n", 1, b""),
            ]:
                with self.subTest(shell=shell, script=script):
                    p = subprocess.run([shell], input=script, capture_output=True, env=self.env, cwd=self.cwd)
                    self.assertEqual((p.returncode, p.stdout), (status, output))
                    self.assertTrue(p.stderr)

    def test_arithmetic_expansion_with_errexit(self):
        setup = "set -e\ntrap 'echo err:$?' ERR\nden=0\n"
        for shell in self.shells_for(5):
            for flags, status, output in [
                ([], 0, b"next:1\n"), (["-i"], 0, b"next:1\n"),
                (["--posix"], 127, b""), (["--posix", "-i"], 0, b"next:1\n"),
            ]:
                for word in ("$((1/0))", "$((1/$den))"):
                    with self.subTest(shell=shell, flags=flags, word=word):
                        script = setup + f'echo "{word}"; echo same\necho next:$?'
                        proc = subprocess.run([shell, "--noprofile", "--norc", *flags, "-c", script],
                                              cwd=self.cwd, env=self.env, stdin=subprocess.DEVNULL,
                                              capture_output=True, timeout=5)
                        self.assertEqual((proc.returncode, proc.stdout), (status, output))
                        self.assertIn(b"division by 0", proc.stderr)
            for command in ('readonly x=1; echo "$((x++))"', 'declare -i x; x=1/0'):
                with self.subTest(shell=shell, command=command):
                    proc = self.command(shell, setup + command + "\necho continued")
                    self.assertEqual((proc.returncode, proc.stdout), (1, b""))

    def test_fatal_arithmetic_in_exit_trap_preserves_pending_status(self):
        for shell in self.shells_for(5):
            for last, wanted in (("true", 0), ("false", 1), ("exit 4", 4)):
                script = "trap 'echo $((1/0)); echo wrong; exit 8' EXIT\n" + last
                proc = subprocess.run([shell, "--posix", "-c", script], cwd=self.cwd,
                                      env=self.env, capture_output=True, timeout=5)
                self.assertEqual((proc.returncode, proc.stdout), (wanted, b""))
                self.assertIn(b"division by 0", proc.stderr)
            proc = self.command(shell, "set -o posix; trap 'exit 8' EXIT; exit 4")
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (8, b"", b""))

    def test_compound_append_after_shift_and_sparse_index(self):
        self.compare('set -- a b "c d"; shift; f() { shift; a+=( "$@" ); }; '
                     'a=(start); f skip "$@"; unset "a[1]"; a+=(end); '
                     'a+=([1]=rest); printf "<%s>" "${a[@]}"; echo "/$#/$1"',
                     0, b"<start><rest><c d><end>/2/b\n")

    def test_quoted_whole_array_preserves_fields_after_mutation(self):
        self.compare('a=("" "a b" "*" "雪"); f() { printf "<%s>" "$@"; echo; }; '
                     'f "${a[@]}"; unset "a[1]"; f "${a[@]}"; '
                     '''mapfile -t a <<< $'x y\\n*'; f "${a[@]}"; '''
                     'a=(); set -- "${a[@]}"; echo "$#"',
                     0, "<><a b><*><雪>\n<><*><雪>\n<x y><*>\n0\n".encode(), minimum=4)

    def test_literal_assignment_tracks_attributes_and_integer_syntax(self):
        self.compare(r"""
n=one
n+=02
printf '%s ' "$n"
unset n
declare -i n=07
n+=010
n+=16#f
n+=-3
n+=2
printf '%s ' "$n"
declare -n ref=n
ref+=2
printf '%s ' "$n"
declare -a a=(start end)
a+=8
printf '%s %s ' "${a[0]}" "${a[1]}"
set -a
n=9
sh -c 'printf "%s" "$n"'
""", 0, b"one02 29 31 start8 end 9", minimum=4)

    def test_case_looks_up_folding_locale_only_when_matching_a_literal(self):
        script = r'''unset LC_ALL
shopt -s nocasematch
names=(C C)
declare -n LC_CTYPE='names[RANDOM%2]'
RANDOM=1; first=$RANDOM
subject=$first
RANDOM=1
case $subject in esac
case $subject in *) : ;; esac
case $subject in $RANDOM) echo match ;; *) echo miss ;; esac'''
        self.compare(script, 0, b"match\n", minimum=5)

    def test_case_retest_observes_pattern_and_nocasematch_changes(self):
        script = r'''match() {
    case $1 in
        (hello) printf first; pattern=HELLO; shopt -s nocasematch ;;&
        (other|$pattern) printf second ;&
        (never) printf third; shopt -u nocasematch ;;&
        (HELLO) printf wrong ;;
        (hello) printf fourth ;;
    esac
}
match hello'''
        self.compare(script, 0, b"firstsecondthirdfourth", minimum=5)

    def test_nocasematch_across_shell_contexts(self):
        self.env["LC_ALL"] = "en_US.UTF-8"
        script = r"""shopt -s extglob
f() {
  case "$1" in
    "Ab*" ) printf 'literal ' ;;
    @(GiT|SVN)-[A-F] ) printf 'group ' ;;
    $pat ) printf 'variable ' ;;
    * ) printf 'no ' ;;
  esac
}
pat='abc*'
shopt -s nocasematch
f 'aB*'; f 'git-f'; f 'ABCz'
v='aB雪Ab'; printf '<%s> <%s> <%s> ' "${v//ab/[&]}" "${v/#AB/X}" "${v/%aB/X}"
[[ 'ab' == [[:upper:]]* ]] || printf 'lower '
[[ 'Ab' == [[:upper:]]* ]] && printf 'upper '
[[ 'aB' =~ ^(A)(b)$ ]] && printf '%s,%s ' "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}"
printf '<%s> ' "${v#A}"
compgen -W 'git Git tag' -X 'G*' | tr '\n' ' '
shopt -u nocasematch
f 'git-f'; [[ 'aB' =~ ^(A)(b)$ ]] || printf 'strict'
"""
        self.compare(script, 0, "literal group variable <[aB]雪[Ab]> <X雪Ab> <aB雪X> "
                     "lower upper a,B <aB雪Ab> tag no strict".encode(), minimum=5)
        self.compare(r"""shopt -s extglob nocasematch
v=aB; p='?(q)'; printf '<%s>' "${v//$p/x}" "${v/%$p/x}"
v=a; p='!(A|B)'; printf '<%s>' "${v//$p/x}" "${v/%$p/x}"
v=''; printf '<%s>' "${v//$p/x}" "${v/%$p/x}" """,
                     0, b"<xaxB><aBx><xa><a><><x>", minimum=5)
        self.compare('shopt -s nocasematch; touch FILE; printf "%s " fi*; '
                     '[[ "É😃" == é? ]] && [[ "Σ" == σ ]] && [ A != a ] && printf yes',
                     0, b"fi* yes", minimum=5)

    def test_redirect_expansion_observes_each_previous_open(self):
        for shell in self.shells_for(5):
            for command in ("printf hi", "/usr/bin/printf hi", "v=assigned", ":", ""):
                for suffix in ("", " | /bin/cat"):
                    with self.subTest(shell=shell, command=command, suffix=suffix):
                        for name in ("first", "after", "before"):
                            (self.cwd / name).unlink(missing_ok=True)
                        line = command + ' >first >"$(test -f first && printf after || printf before)"' + suffix
                        result = self.command(shell, line + '; echo "end:$?"')
                        self.assertEqual((result.returncode, result.stdout, result.stderr),
                                         (0, b"end:0\n", b""))
                        self.assertEqual((self.cwd / "first").read_bytes(), b"")
                        self.assertFalse((self.cwd / "before").exists())
                        data = b"hi" if "printf" in command else b""
                        self.assertEqual((self.cwd / "after").read_bytes(), data)
            script = """unset copied; >first >"${copied:=after}"; echo "$copied"
unset copied; >first <first >"${copied:=after}"; echo "${copied-unset}"
unset copied; /usr/bin/true >first >"${copied:=after}"; echo "${copied-unset}"
x=$(exit 3) >first >"$(printf after; exit 2)"; echo "$?"
exec 4>four; printf 'ok' 3>&4 >"$(printf 'on-fd' >&3; printf after)"; cat four
"""
            result = self.command(shell, script)
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, b"after\nunset\nunset\n2\non-fd", b""))

            for setup, command, expected in (
                    ("set -o posix", ":", (1, b"")),
                    ("set -e", "{ :; }", (1, b"")),
                    ("trap 'echo ERR' ERR", "{ :; }", (0, b"ERR\nnext\n"))):
                script = setup + "; " + command + ' >absent/file >"$(echo later)"; echo next'
                result = self.command(shell, script)
                self.assertEqual((result.returncode, result.stdout), expected)
                self.assertTrue(result.stderr)
                self.assertFalse((self.cwd / "later").exists())

    def test_descriptor_move_uses_the_shell_spelling(self):
        script = """name='メモ-'; printf o >&"$name"
name='3-'; printf a >&"$name"; printf b >&'3-'
exec 6>six; fd=6; exec 4>&$fd-; printf m >&4; exec 4>&-
test -e /dev/fd/6; echo $?
exec 6<six; fd=6; exec 5<&"$fd"-; read -r -n1 -u5 got; echo "$got"
test -e /dev/fd/6; echo $?; exec 5<&-
fd='5-'; : 4<&"$fd" 2>/dev/null; echo $?
cat メモ- 3- six
"""
        for shell in self.shells_for(5):
            result = self.command(shell, script)
            self.assertEqual((result.returncode, result.stdout), (0, b"1\nm\n1\n1\nobm"))
            self.assertTrue(result.stderr)

    def test_named_descriptors_and_ordered_expansion(self):
        self.compare('exec {out}>file 5>&$out; printf "雪" >&5; exec {out}>&-; '
                     'test -e /dev/fd/$out; printf "%d\\n" "$?"; cat file; '
                     'f(){ read -r -u "$input" value; printf "<%s>" "$value"; }; '
                     'f {input}<<<"🌸 x"; exec {input}<&-; '
                     '/usr/bin/true {child}>file; echo "${child-unset}"', 0,
                     "1\n雪<🌸 x>unset\n".encode(), minimum=4)
        self.compare('shopt -s varredir_close; : {tmp}>out; test -e /dev/fd/$tmp; echo "$?"; '
                     'exec {keep}>out; test -e /dev/fd/$keep; echo "$?"; exec {keep}>&-', 0,
                     b"1\n0\n", minimum=5)

        for shell in self.shells_for(minimum=5):
            for name, expected in (("true", (127, b"")), ("/usr/bin/true", (0, b"after\n"))):
                result = self.command(shell, name + ' {out}>"${missing:?unset}"; echo after')
                self.assertEqual((result.returncode, result.stdout), expected)
                self.assertIn(b"unset", result.stderr)

    def test_invalid_expansion_in_unselected_shell_branch(self):
        self.compare('if false; then echo ${(M)${(k)parameters[@]}:#git_*}; fi; echo ready',
                     0, b"ready\n")
        for shell in self.shells_for():
            result = self.command(shell, 'echo ${(M)name}; echo unreachable')
            self.assertNotEqual(result.returncode, 0)
            self.assertEqual(result.stdout, b"")
            self.assertIn(b"bad substitution", result.stderr)

    def test_buffered_profile_preserves_parse_boundaries(self):
        self.env["BASH_ENV"] = str(self.cwd / "startup")
        (self.cwd / "startup").write_text(
            "shopt -s expand_aliases\nif true; then\n  if true; then alias greet='echo ok'; fi\nfi\n"
            'greet\nf(){\n echo "$LINENO"\n}\nf\n')
        self.compare(":", 0, b"ok\n7\n")

    def test_repeated_substitution_keeps_its_invocation_and_source_line(self):
        body = ('f() {\n#' + 'x' * 4500 + '\n'
                + '  printf "<%s>\\n" "$(emit "$LINENO" "$v")"\n' * 3 + '}\n')
        (self.cwd / "repeated").write_text(body)
        self.compare("""shopt -s expand_aliases
emit() { printf '%s:%s' "$1" "$2"; }
. ./repeated
v='二 語'; f
alias emit='printf changed-%s-%s'
v=''; f
unalias emit
v='*'; f""", 0, ("<3:二 語>\n<4:二 語>\n<5:二 語>\n"
                         "<changed-3->\n<changed-4->\n<changed-5->\n"
                         "<3:*>\n<4:*>\n<5:*>\n").encode(), minimum=5)

    def test_repeated_builtin_substitution_keeps_physical_lines(self):
        source = ("f() {\n#" + "x" * 4500 + "\n"
                  + '  echo "$(echo "$LINENO")"\n' * 4 + "}\nf\nf\n")
        (self.cwd / "lines").write_text(source)
        self.compare(". ./lines", 0, b"3\n4\n5\n6\n" * 2)

    def test_shared_substitutions_read_current_directory_matches(self):
        source = ("f() {\n#" + "x" * 4500 + "\n"
                  + '  echo "$(printf %s, $pattern)"\n' * 4 + "}\n")
        (self.cwd / "globs").write_text(source)
        self.compare('. ./globs; cd "$(mktemp -d ./glob-run.XXXXXX)" || exit 1; '
                     "pattern='*.item'; >a.item; f; "
                     "rm a.item; >b.item; >c.item; f", 0, b"a.item,\n" * 4 + b"b.item,c.item,\n" * 4)

    def test_large_startup_function_preserves_alias_and_heredoc_boundaries(self):
        profile = self.cwd / "startup"
        self.env["BASH_ENV"] = str(profile)
        body = ("shopt -s expand_aliases\ninstall_alias() {\n"
                ": <<'END'\n}\nfi\nEND\n" + "  : padding-in-function-body\n" * 600
                + "  alias greet='echo ready'\n}\ninstall_alias\ngreet\n")
        profile.write_text(body + 'echo "$LINENO"\nreturn 0\n)\n')
        self.compare("echo running", 0, f"ready\n{len(body.splitlines()) + 1}\nrunning\n".encode())

    def test_select_menu_reply_and_eof(self):
        source = """PS3='> '; set -- first '雪 x'; select item; do
printf '<%s:%s>\\n' "$item" "$REPLY"; done"""
        for shell in self.shells_for():
            p = subprocess.run([shell, "-c", source], cwd=self.cwd, env=self.env,
                               input=b"\n 02 \ninvalid\n", capture_output=True, timeout=2)
            menu = "1) first\n2) 雪 x\n> ".encode()
            self.assertEqual((p.returncode, p.stdout, p.stderr),
                             (1, "<雪 x: 02 >\n<:invalid>\n\n".encode(), menu + menu + b"> > "))

    def test_timed_pipelines_and_coprocess_descriptors(self):
        self.compare('TIMEFORMAT="timed %%"; { time false | true; time ! true; } 2>clock; '
                     'echo "$?"; cat clock', 0, b"1\ntimed %\ntimed %\n")
        self.compare('coproc WORK { read -r x; printf "<%s>\\n" "$x"; exit 7; }; '
                     'p=$WORK_PID; exec 7<&"${WORK[0]}"; '
                     '( [[ -e /dev/fd/${WORK[0]} ]]; echo "inherited=$?" ); '
                     'printf "雪 x\\n" >&"${WORK[1]}"; wait "$p"; echo "$?"; '
                     'cat <&7; exec 7<&-; echo "${WORK[0]-gone}"', 0,
                     "inherited=1\n7\n<雪 x>\ngone\n".encode(), minimum=4)

    def test_arithmetic_scalars_keep_bash_number_syntax(self):
        self.compare('a=017; b=16#ff; c="a + b"; n=-31; array=(12); declare -n ref=n; '
                     'printf "%s\\n" "$((a))" "$((b))" "$((c))" "$((ref))" "$((array))"; '
                     'x=8; ((x <<= 2)); ((x >>= 1)); ((x ^= 3)); echo "$x"', 0,
                     b"15\n255\n270\n-31\n12\n19\n", minimum=4)

    def test_function_exports_across_shells(self):
        source = r'''
f(){ printf '%s\n' "a:$1"; }
export -f f
"$1" -c 'f "雪 x"'
f(){ printf '%s\n' "b:$1"; }
"$1" -c 'f "🌸 y"'
export -fn f
"$1" -c 'type -t f || echo absent'
export -f f; unset -f f
"$1" -c 'type -t f || echo gone'
'''
        for parent in self.shells_for(4):
            for child in self.shells_for(4):
                result = self.command(parent, source, "shell", str(child))
                self.assertEqual((result.returncode, result.stdout, result.stderr),
                                 (0, "a:雪 x\nb:🌸 y\nabsent\ngone\n".encode(), b""), (parent, child))

    def test_unset_keeps_inherited_variables_and_functions_hidden(self):
        env = dict(self.env, QA_INHERITED="start")
        env["BASH_FUNC_qa_inherited_fn%%"] = "() { echo inherited; }"
        source = r'''
qa_inherited_fn
unset QA_INHERITED
export -nf qa_inherited_fn
"$1" -c 'echo "${QA_INHERITED-absent}"; type -t qa_inherited_fn || echo hidden'
qa_inherited_fn
export -f qa_inherited_fn
unset -f qa_inherited_fn
"$1" -c 'type -t qa_inherited_fn || echo gone'
'''
        for shell in self.shells_for(4):
            run = subprocess.run([shell, "-c", source, "_", shell], cwd=self.cwd,
                                 env=env, capture_output=True, timeout=5)
            self.assertEqual((run.returncode, run.stdout, run.stderr),
                             (0, b"inherited\nabsent\nhidden\ninherited\ngone\n", b""))

    def test_active_function_keeps_its_source_across_redefinition(self):
        (self.cwd / "first").write_text(
            'f() { source ./second; f; printf "original %s\\n" "${BASH_SOURCE[0]}"; }\n')
        (self.cwd / "second").write_text(
            '\nf() { printf "new %s\\n" "${BASH_SOURCE[0]}"; unset -f f; }\n')
        self.compare('source ./first; f; type -t f || echo gone', 0,
                     b"new ./second\noriginal ./first\ngone\n")

    def test_function_wrapper_redefinition_preserves_read_time_context(self):
        # Alias expansion happens when a function is defined. Redirections and
        # positional arguments are evaluated at the call, even after a replacement.
        source = r"""shopt -s expand_aliases
alias action='printf "old:%s\n"'
f() { action "$@"; }
alias action='printf "new:%s\n"'
f '雪 x'
f() { action "$@"; }
unalias action
f 'two words'
f() { printf '%s\n' "$@"; } >"$out"
out=redirected
f a b
cat "$out"
function f {
  printf '%s:%s\n' "$LINENO" "$1"
}
f done
"""
        self.compare(source, 0, "old:雪 x\nnew:two words\na\nb\n14:done\n".encode(), minimum=4)
        for malformed in ("function f{ echo x; }", "f(){ echo x\n ; }"):
            self.compare(malformed, 2)

    def test_reserved_words_as_function_arguments_patterns_and_operands(self):
        source = r"""f() {
  local -a data=(if then else fi)
  printf '%s|' "${data[@]}"
  for x in for do done; do printf '%s|' "$x"; done
  [[ if = if ]] && printf 'ok|'
  case then in then) printf '%s\n' "$(case x in x) echo done;; esac)";; esac
}
f"""
        self.compare(source, 0, b"if|then|else|fi|for|do|done|ok|done\n", minimum=4)

    def test_caller_lines_and_debug_inheritance(self):
        script = self.cwd / "calls.sh"
        script.write_text('inner(){\n  caller; caller 0; caller 1; echo "${BASH_LINENO[*]}:$LINENO"\n}\n'
                          'outer(){\n  inner\n}\nouter\n')
        expected = f"5 {script}\n5 outer {script}\n7 main {script}\n5 7 0:2\n".encode()
        for shell in self.shells_for(4):
            result = subprocess.run([shell, script], env=self.env, capture_output=True, timeout=2)
            self.assertEqual((result.stdout, result.stderr, result.returncode), (expected, b"", 0))
        self.compare('f(){ : inner; }; trap \'echo "$BASH_COMMAND:$?"\' DEBUG; '
                     'false; f; set -T; f; trap - DEBUG', 0,
                     b'false:0\nf:1\nset -T:0\nf:0\nf:0\n: inner:0\ntrap - DEBUG:0\n', minimum=4)

    def test_startup_normalized_environment(self):
        for shell in self.shells_for(4):
            for mode in ["-c", "-pc"]:
                env = self.env | {"IFS": "", "PS4": "marker ", "SHELLOPTS": "", "BASHOPTS": ""}
                script = r"""[[ $IFS == $' \t\n' ]] || exit 1
printenv IFS > child
[[ "$(printenv SHELLOPTS)" == "$SHELLOPTS" && -n $SHELLOPTS ]] || exit 2
[[ "$(printenv BASHOPTS)" == "$BASHOPTS" && -n $BASHOPTS ]] || exit 3
printf '<%s>|' "$PS4"; PS4='new '; printf '<%s>' "$PS4"
"""
                r = subprocess.run([shell, mode, script], cwd=self.cwd, env=env, capture_output=True)
                prompt = b"+ " if os.geteuid() == 0 else b"marker "
                self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"<" + prompt + b">|<new >", b""))
                self.assertEqual((self.cwd / "child").read_bytes(), b" \t\n\n")
        for name in ("rbash", "-rbash"):
            r = subprocess.run([name, "--noprofile", "--norc", "-c", ":"], executable=TONARI,
                               cwd=self.cwd, env=self.env, capture_output=True)
            self.assertEqual((r.returncode, r.stdout), (2, b""))
            self.assertIn(b"restricted", r.stderr)

    def test_builtin_topic_order_and_modes(self):
        source = r"""compgen -b b
enable -n bind
compgen -A enabled b
compgen -A disabled b
[[ "$(help -ds echo)" == "$(help -d echo)" && "$(help -md echo)" == "$(help -d echo)" ]] || exit 1
[[ "$(help -ms echo)" == "$(help -m echo)" ]] || exit 2
shopt -u extglob; help -s '@(echo|printf)' >/dev/null 2>&1; echo $?
shopt -s extglob; help -s '@(echo|printf)' > topics
while IFS= read -r row; do case "$row" in echo:*|printf:*) echo "${row%%:*}";; esac; done <topics
"""
        self.compare(source, 0, b"bg\nbind\nbreak\nbuiltin\nbg\nbreak\nbuiltin\nbind\n1\necho\nprintf\n", minimum=4)

    def test_times_command_local_decimal(self):
        for shell in self.shells_for(5):
            r = self.command(shell, "unset LC_ALL; LC_NUMERIC=de_DE.UTF-8 times; LC_ALL=C times")
            if shell == BASH and (b"cannot change locale" in r.stderr or b"," not in r.stdout):
                continue  # GNU needs the system locale installed.
            rows = r.stdout.splitlines()
            self.assertEqual((r.returncode, len(rows)), (0, 4))
            for row, sep in zip(rows, (b",", b",", rb"\.", rb"\.")):
                self.assertRegex(row, rb"^\d+m\d+" + sep + rb"\d{3}s \d+m\d+" + sep + rb"\d{3}s$")

    def test_command_path_reports_and_hash_lifetime(self):
        directory = self.cwd / "bin"
        directory.mkdir()
        (self.cwd / "here").symlink_to(".", target_is_directory=True)
        for path in (self.cwd / "q", directory / "q"):
            path.write_text("#!/bin/sh\necho found\n")
            path.chmod(0o700)
        (directory / "plain").touch()
        (self.cwd / "plain").touch()
        source = r"""PATH=bin
command -v q; command -V q; command -v ./q
command -v plain; set -o posix; type -P q; command -v plain; echo $?
set +o posix
unset PATH; command -v q; command -v plain; echo $?; type -ap q; echo $?
hash q; hash -l
PATH=.//bin; command -V q
PATH=./here:bin; hash q; /bin/mv ./q ./saved
command -v q; q; /bin/mv ./saved ./q
PATH=.:bin; hash q; /bin/mv ./q ./saved
command -v q; q; /bin/mv ./saved ./q
"""
        here = os.fsencode(os.path.realpath(self.cwd))
        self.compare(source, 0, b"bin/q\nq is " + here + b"/bin/q\n./q\nbin/plain\n" +
                     here + b"/bin/q\n1\n" + here + b"/q\n1\n1\nbuiltin hash -p q q\nq is " + here +
                     b"//bin/q\nbin/q\nfound\nbin/q\nfound\n", minimum=5)

    def test_posix_command_reports_absolute_explicit_path(self):
        exe = self.cwd / "q"
        exe.touch(mode=0o700)
        here = os.fsencode(self.cwd.resolve())
        path = here + b"/q"
        source = 'command -v ./q; command -V ./q; echo "$(command -v ./q)"; command -v ./q | cat'
        expected = path + b"\n./q is " + path + b"\n" + path + b"\n" + path + b"\n"
        sh = self.cwd / "sh"
        sh.symlink_to(TONARI)
        for shell, preamble in ((sh, ""), (TONARI, "set -o posix; ")):
            result = self.command(shell, preamble + source)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))
        for shell in self.shells_for():
            result = self.command(shell, source)
            normal = b"./q\n./q is ./q\n./q\n./q\n"
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, normal, b""))

    def test_cached_relative_and_absolute_path_after_restore(self):
        (self.cwd / "bin").mkdir()
        (self.cwd / "here").symlink_to(".", target_is_directory=True)
        for path, marker in (("bin/q", "BIN"), ("q", "LOCAL")):
            exe = self.cwd / path
            exe.write_text(f"#!/bin/sh\necho {marker}\n")
            exe.chmod(0o700)
        # Tonari gives an earlier cwd entry precedence over a cached pathname.
        # GNU Bash retains a relative winner but checks cwd for an absolute one.
        source = r"""
for directory in bin ./bin "$PWD/bin"; do
    for first in . ./here; do
        PATH="$first:$directory"
        /bin/mv q saved
        q
        /bin/mv saved q
        q
        command -v q
        hash -r
        q
    done
done
"""
        relative = b"BIN\nBIN\n./bin/q\nLOCAL\n"
        absolute = b"BIN\nLOCAL\n./q\nLOCAL\n"
        for shell in self.shells_for(5):
            expected = relative * 4 + absolute * 2 if shell == BASH else absolute * 6
            with self.subTest(shell=shell):
                result = self.command(shell, source)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_cached_relative_winner_reporting(self):
        (self.cwd / "bin").mkdir()
        exe = self.cwd / "bin/q"
        exe.write_text("#!/bin/sh\necho BIN\n")
        exe.chmod(0o700)
        self.compare("PATH=.:bin; q; command -v q; hash -t q; echo \"${BASH_CMDS[q]}\"",
                     0, b"BIN\n./bin/q\n./bin/q\nbin/q\n", minimum=5)

    def test_hash_cwd_alias_retarget_and_execignore(self):
        for name in ("bin", "other", "other/bin"):
            (self.cwd / name).mkdir()
        for name in ("bin/q", "q", "other/q"):
            file = self.cwd / name
            file.write_text(f"#!/bin/sh\necho {name}\n")
            file.chmod(0o700)
        (self.cwd / "here").symlink_to(".", target_is_directory=True)
        source = r"""
/bin/mv q saved
PATH=./here:$PWD/bin
hash q
/bin/mv saved q
q
cd other
q
cd ..
/bin/rm here; /bin/ln -s bin here
q
/bin/rm here; /bin/ln -s . here
EXECIGNORE='./here/*'
hash -r
q; q
unset EXECIGNORE
/bin/mv q saved
hash q
EXECIGNORE='./here/*'
/bin/mv saved q
q; command -v q
hash -r
/bin/mv q saved
hash q
/bin/mv saved q
unset EXECIGNORE
q
"""
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, b"q\nbin/q\nbin/q\nbin/q\nbin/q\nbin/q\n" + os.fsencode((self.cwd / "bin/q").resolve()) + b"\nq\n", b""))

    def test_automatic_relative_hash_across_directories(self):
        for directory in ("bin", "other", "fallback"):
            (self.cwd / directory).mkdir()
        for directory in ("bin", "fallback"):
            path = self.cwd / directory / "q"
            path.write_text(f"#!/bin/sh\necho {directory}\n")
            path.chmod(0o700)
        source = r"""
PATH=bin:$PWD/fallback
hash q
cd other
echo "raw=${BASH_CMDS[q]-unset}"
q
cd ..
hash -r
hash -p bin/q forced
cd other
hash -t forced
cd ..
forced
"""
        # Tonari searches the remaining PATH if an automatic relative hash went
        # stale on cd. Explicit hash -p bindings retain their original spelling.
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, b"raw=unset\nfallback\nbin/q\nbin\n", b""))

    def test_cd_rechecks_mixed_relative_hashes_in_shared_directory(self):
        for directory in ("bin", "bin/sub", "other", "other/bin", "other/bin/sub"):
            (self.cwd / directory).mkdir()
        for i in range(20):
            (self.cwd / "bin" / f"q{i}").symlink_to("/bin/echo")
        for i in range(16):
            (self.cwd / "other/bin" / f"q{i}").symlink_to("/bin/echo")
        (self.cwd / "bin/zz").symlink_to("/bin/echo")
        (self.cwd / "bin/sub/z").symlink_to("/bin/echo")
        (self.cwd / "other/bin/sub/z").symlink_to("/bin/echo")
        (self.cwd / "other/bin/q16").touch(mode=0o600)
        (self.cwd / "other/bin/q17").mkdir()
        (self.cwd / "other/bin/q18").symlink_to("missing")
        source = r"""
PATH=bin:bin//sub
hash q{0..19} z zz || exit 1
hash -p bin/q19 forced
cd other || exit 2
/bin/ln -s /bin/echo bin/q19
for n in q0 q15 q16 q17 q18 q19 forced; do printf '<%s>' "${BASH_CMDS[$n]-}"; done
z subdir
printf 'after-subdir=%s\n' "${BASH_CMDS[zz]-unset}"
hash -t q0 forced
"""
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, b"<bin/q0><bin/q15><><><><><bin/q19>subdir\nafter-subdir=unset\nq0\t./bin/q0\nforced\t./bin/q19\n", b""))

    @unittest.skipUnless(sys.platform.startswith("linux"), "uses Linux procfs")
    def test_cd_cannot_resolve_hashes_through_its_own_temporary_fd(self):
        for directory in ("bin", "other", "other/bin", "other/fallback"):
            (self.cwd / directory).mkdir()
        (self.cwd / "other/bin/leaf").symlink_to("/bin/false")
        for fd in range(3, 35):
            name = f"q{fd}"
            (self.cwd / "bin" / name).symlink_to("/bin/true")
            (self.cwd / "other/bin" / name).symlink_to(f"/proc/self/fd/{fd}/leaf")
            (self.cwd / "other/fallback" / name).symlink_to("/bin/true")
        script = r"""
PATH=bin:fallback
hash q{3..34} && cd other || exit 1
for name in q{3..34}; do
    [[ -z ${BASH_CMDS[$name]} ]] && "$name" || exit 2
done
"""
        result = self.command(TONARI, script)
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"", b""))

    def test_cd_drops_stale_relative_hash_before_a_later_file_appears(self):
        for name in ("bin", "other", "other/bin", "other/early"):
            (self.cwd / name).mkdir()
        (self.cwd / "bin/q").symlink_to("/bin/echo")
        source = r"""
PATH=early:bin
hash q
cd other
printf '#!/bin/sh\necho late\n' >bin/q
printf '#!/bin/sh\necho early\n' >early/q
/bin/chmod +x bin/q early/q
q
cd ..
printf '<%s>\n' "${BASH_CMDS[q]-unset}"
"""
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, b"early\n<unset>\n", b""))

    def test_command_hash_query_hits_and_operands(self):
        source = r"""hash -p /bin/echo q
type -t q; a=$(type -P q); command -v q; hash
hash -p /bin/echo a/path; hash -t a/path 2>/dev/null; echo $?
hash -dp /bin/echo other; hash -t other
hash -dr 2>/dev/null; echo $?
hash -r; hash -p /bin/echo q; set -o posix; hash; hash -r; hash
"""
        self.compare(source, 0, b"file\n/bin/echo\nhits\tcommand\n   2\t/bin/echo\n1\n/bin/echo\n1\n"
                     b"hits\tcommand\n   0\t/bin/echo\n",
                     minimum=5)

        for shell in self.shells_for(5):
            result = self.command(shell, "hash -p /bin/echo")
            expected = 0 if shell == BASH and self.bash_before_53() else 2
            self.assertEqual(result.returncode, expected)

    def test_builtin_control_and_suspension(self):
        self.compare('enable -n echo; type -t echo; builtin echo no 2>/dev/null; printf "%d\\n" "$?"; '
                     'enable echo; type -t echo; help -s printf', 0,
                     b'file\n1\nbuiltin\nprintf: printf [-v var] format [arguments]\n', minimum=4)
        for shell in self.shells_for(4):
            self.check_suspension(shell)

    def check_suspension(self, shell):
        # A separate session lets both implementations suspend their entire group safely.
        with subprocess.Popen([shell, "-c", "suspend -f; printf resumed"], start_new_session=True,
                              cwd=self.cwd, env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
            try:
                deadline = time.monotonic() + 3
                while time.monotonic() < deadline:
                    pid, status = os.waitpid(proc.pid, os.WUNTRACED | os.WNOHANG)
                    if pid:
                        self.assertTrue(os.WIFSTOPPED(status), (shell, status))
                        break
                    time.sleep(.005)
                else:
                    self.fail(f"{shell} did not stop")
                os.kill(proc.pid, signal.SIGCONT)
                self.assertEqual(proc.communicate(timeout=2), (b"resumed", b""))
                self.assertEqual(proc.returncode, 0)
            finally:
                if proc.poll() is None:
                    proc.kill()

    def test_bind_shell_command_round_trips_into_a_live_key(self):
        self.env["INPUTRC"] = "/dev/null"
        for shell in self.shells_for(5):
            fd = self.terminal_session(editing=True, shell=shell)
            capture = self.cwd / "bound-argv"
            capture.unlink(missing_ok=True)
            definition = br'''bind -x '"\C-xk": "printf %s a\\b >bound-argv"'; saved=$(bind -X); bind -r '\C-xk'; bind -x "$saved"; echo bind''ready'''
            os.write(fd, definition + b"\r")
            self.assertIn(b"bindready", self.read_until(fd, b"bindready"))
            os.write(fd, b"echo still''editing\x18k\r")
            self.assertIn(b"stillediting", self.read_until(fd, b"stillediting"))
            # Bash 5.2 doubles the backslash when replaying its own bind -X dump.
            expected = br"a\\b" if shell == BASH and bash_version() == (5, 2) else br"a\b"
            self.assertEqual(capture.read_bytes(), expected, shell)

    def test_bind_reads_a_supplied_pipe(self):
        macro = r"""'"zx": "WORKS"'"""
        for setup, path in (("", "<(printf '%s\\n' " + macro + ")"),
                            ("exec 7< <(printf '%s\\n' " + macro + "); ", "/dev/fd/7")):
            with self.subTest(path=path):
                source = setup + "bind -f " + path + " 2>/dev/null && bind -s 2>/dev/null"
                result = self.command(TONARI, source)
                self.assertEqual((result.returncode, result.stderr), (0, b""))
                self.assertIn(b'"zx": "WORKS"', result.stdout.splitlines())

        for path in ("/dev/stdin", "/dev/fd/0"):
            with self.subTest(path=path):
                result = subprocess.run([TONARI, "-c", f"bind -f {path} 2>/dev/null && bind -s 2>/dev/null"],
                                        cwd=self.cwd, env=self.env, input=b'"zx": "WORKS"\n',
                                        capture_output=True, timeout=5)
                self.assertEqual((result.returncode, result.stderr), (0, b""))
                self.assertIn(b'"zx": "WORKS"', result.stdout.splitlines())

    def test_inputrc_mixed_case_action_on_first_key(self):
        path = self.cwd / "inputrc"
        path.write_text('"\\C-]": BaCkWaRd-ChAr\n')
        self.env["INPUTRC"] = str(path)
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"printf '<%s>\\n' aX\x1dZ\r")
                self.assertIn(b"<aZX>\r\n", self.read_until(fd, b"<aZX>\r\n"))

    def test_editor_inputrc_macro_and_shell_binding(self):
        self.env.update(LC_ALL="en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8",
                        INPUTRC=str(self.cwd / "inputrc"))
        (self.cwd / "inputrc").write_text('$if Bash\n"\\C-xm": "ZZ"\n$endif\n')
        for shell in self.shells_for(5):
            capture = self.cwd / "capture"
            result = self.cwd / "result"
            capture.unlink(missing_ok=True)
            result.unlink(missing_ok=True)
            fd = self.terminal_session(editing=True, shell=shell)
            os.write(fd, b"""f(){ printf '%s\\n' "$READLINE_LINE" "$READLINE_POINT" "$READLINE_MARK" >capture; READLINE_LINE='echo ready >result'; READLINE_POINT=4; }; bind -x '"\\C-xr":f'\r""")
            os.write(fd, '猫🌸'.encode() + b'\x18m\x02\x18r\r')
            deadline = time.monotonic()+3
            while not result.exists() and time.monotonic()<deadline:
                if select.select([fd], [], [], .025)[0]:
                    os.read(fd, 8192)
            self.assertTrue(result.exists(), (shell, capture.read_bytes() if capture.exists() else None))
            self.assertEqual(result.read_text(), "ready\n")
            self.assertEqual(capture.read_text().splitlines(), ["猫🌸ZZ", "3", "0"])

    def test_child_environment_with_many_private_variables(self):
        code = """for ((i=0;i<256;i++)); do printf -v "private_$i" %d "$i"; done
export shared=first
/usr/bin/printenv shared
private_7=changed; shared=second; /usr/bin/printenv shared
/usr/bin/printenv private_7 || echo private
set -a; private_7+=promoted; set +a; /usr/bin/printenv private_7
f() { local shared=local; /usr/bin/printenv shared; }; f
/usr/bin/printenv shared
export -n LC_ALL; /usr/bin/printenv LC_ALL || echo masked
export -n shared; /usr/bin/printenv shared || echo hidden
private_8=prefix /usr/bin/printenv private_8
/usr/bin/printenv private_8 || echo restored
unset private_7; /usr/bin/printenv private_7 || echo unset
"""
        self.compare(code, 0, b"first\nsecond\nprivate\nchangedpromoted\nlocal\nsecond\n"
                              b"masked\nhidden\nprefix\nrestored\nunset\n")

    def test_literal_replacement_with_adjacent_and_separated_matches(self):
        needle = "雪猫"
        subjects = ["", "absent", needle, needle * 15, (needle * 17 + "x") * 2,
                    "head" + needle * 8 + "gap" + needle + "tail",
                    needle + "gap" + needle * 7]
        source = r'''for s do
            printf '%s\n' "${s//雪猫/花abc}" "${s//雪猫/}" "${s//雪猫/雪猫}" "${s/雪猫/A}" \
                "${s/#雪猫/P}" "${s/%雪猫/S}"
        done'''
        expected = []
        for text in subjects:
            expected.extend((text.replace(needle, "花abc"), text.replace(needle, ""),
                             text, text.replace(needle, "A", 1),
                             "P" + text[len(needle):] if text.startswith(needle) else text,
                             text[:-len(needle)] + "S" if text.endswith(needle) else text))
        for shell in self.shells_for():
            result = self.command(shell, source, "probe", *subjects)
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, ("\n".join(expected) + "\n").encode(), b""))

    def test_reused_literal_assignment_and_long_folded_matches(self):
        self.compare(r"""d=; s=abababababababab_abababab
d=${s//ab/X}; echo "$d"
d=${s//ab/}; echo "$d"
d=${s//ab/ab}; echo "$d"
s=gap; d=${s//ab/X}; echo "$d"
p=ab; r='&'; d=${s//$p/$r}; echo "$d"
shopt -s nocasematch patsub_replacement
p=abcdefghijklmnopqrstuvwxyz123456789
s=${p^^}:${p}
d=${s//$p/<&>}; echo "$d"
d=${s/$p/!}; echo "$d"
d=${p//$s/no}; echo "$d"
""", 0, (b"XXXXXXXX_XXXX\n_\nabababababababab_abababab\ngap\ngap\n"
         b"<ABCDEFGHIJKLMNOPQRSTUVWXYZ123456789>:<abcdefghijklmnopqrstuvwxyz123456789>\n"
         b"!:abcdefghijklmnopqrstuvwxyz123456789\nabcdefghijklmnopqrstuvwxyz123456789\n"), minimum=(5, 2))

        # Cross the direct-probe limit with overlapping starts. A consumed
        # match must not be emitted twice when the search changes strategy.
        self.compare(r"""shopt -s nocasematch
printf -v p '%033d' 0
printf -v s '%0100d' 0
d=${s//$p/X}; echo "$d"
s=0000X$p; d=${s/$p/Y}; echo "$d"
""", 0, b"XXX0\n0000XY\n", minimum=5)

    def test_unicode_literal_replacement(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        # The Kelvin sign and k compare equal but occupy different byte widths.
        p = "k" * 33
        a = "K" + "K" * 32
        self.compare(f"""shopt -s nocasematch patsub_replacement
p={p}; a={a}; s=Kkkkkk:$a$p$p!
echo "${{s//$p/<&>}}"
echo "${{s/$p/X}}"
echo "${{s//$a/Y}}"
s=$a$p$p$p; echo "${{s//$p/Z}}"
p=雪雪雪雪雪雪雪雪雪雪雪z; s=雪
for ((i=0;i<8;i++)); do s+=$s; done
d=${{s//$p/X}}; echo "${{#d}}"
s+=Z; d=${{s//$p/X}}; echo "${{#d}}/${{d: -1}}"
""", 0, (f"Kkkkkk:<{a}><{p}><{p}>!\nKkkkkk:X{p}{p}!\n"
         "Kkkkkk:YYY!\nZZZZ\n256\n246/X\n").encode(), minimum=(5, 2))

        self.compare("""shopt -s nocasematch extglob
a=(雪雪雪雪雪 雪雪雪雪雪)
p=雪; for ((i=0;i<10;i++)); do p+=$p; done
d=("${a[@]//$p/X}"); echo "${#d[@]}/${d[*]}"
p=雪雪雪雪雪雪雪雪雪雪雪Z
s=${p}雪雪雪雪雪雪雪雪雪雪雪雪雪雪雪雪z
echo "${s//$p/X}"
p='@(雪|z)'; echo "${a[0]//$p/X}"
p='[z]'; s=Zz; echo "${s//$p/X}"
""", 0, "2/雪雪雪雪雪 雪雪雪雪雪\nX雪雪雪雪雪X\nXXXXX\nXX\n".encode(), minimum=5)

    def test_fixed_width_parameter_patterns(self):
        code = r"""s=ab-12:cd-34
p='??-??'; printf '%s\n' "${s/$p/X}" "${s//$p/(&)}" "${s/#$p/H}" "${s/%$p/T}"
p='[a-z][a-z]-[[:digit:]][[:digit:]]'; printf '%s\n' "${s##$p}" "${s%%$p}"
s='a?b?'; p='?\?'; printf '%s\n' "${s//$p/X}"
"""
        self.compare(code, 0, b"X:cd-34\n(ab-12):(cd-34)\nH:cd-34\nab-12:T\n:cd-34\nab-12:\nXX\n", minimum=5)
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        self.compare("""s='雪😀-ab:xy-12'; p='??-??'
printf '%s\\n' "${s//$p/X}" "${s##$p}" "${s%%$p}"
""", 0, "X:X\n:xy-12\n雪😀-ab:\n".encode(), minimum=5)

    def test_fixed_width_replacement_keeps_multibyte_boundaries(self):
        self.env["LC_ALL"] = "C"
        self.compare(r"""s='雪abc'; p='???'
echo "${s/$p/X}" "${s//$p/X}" "${s/#$p/X}" "${s/%$p/X}"
""", 0, "Xabc XX Xabc 雪X\n".encode(), minimum=5)
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        self.compare(r"""s='雪aé😀bé'; p='??é'
printf '%s\n' "${s/$p/X}" "${s//$p/X}" "${s/#$p/X}" "${s/%$p/X}"
p='[雪😀]?é'; printf '%s\n' "${s//$p/Y}"
""", 0, "X😀bé\nXX\nX😀bé\n雪aéX\nYY\n".encode(), minimum=5)

    def test_uncached_launch_honors_execignore_on_inherited_path(self):
        first, second = self.cwd / "first", self.cwd / "second"
        first.mkdir()
        second.mkdir()
        for directory, value in ((first, "first"), (second, "second")):
            program = directory / "pick"
            program.write_text(f'#!/bin/sh\nprintf "%s" {value}\n')
            program.chmod(0o755)
        self.env["PATH"] = f"{first}:{second}:/usr/bin:/bin"
        self.env["PICK_ROOT"] = str(self.cwd)
        self.compare('''set +h; EXECIGNORE="$PICK_ROOT/first/*"
pick; echo ":$?"
pick |& cat; echo ":${PIPESTATUS[*]}"
EXECIGNORE="$PICK_ROOT/*"; pick |& cat >/dev/null; echo "${PIPESTATUS[*]}"''',
                     0, b"second:0\nsecond:0 0\n127 0\n", minimum=5)

    def test_executable_text_without_shebang(self):
        script = self.cwd / "plain"
        script.write_text('args=("two words" "$1"); printf "<%s><%s>\\n" "$0" "${args[*]}"; exit 7\n')
        script.chmod(0o700)
        code = 'PATH=.:$PATH; plain "x y" | cat; echo "${PIPESTATUS[*]}"; ./plain z'
        self.compare(code, 7, b"<./plain><two words x y>\n7 0\n<./plain><two words z>\n")
        self.compare('value=$(./plain z); echo "$?:$value"', 0, b"7:<./plain><two words z>\n")

        script.write_text('printf "<%s>\\n" "$#" "$@"\n')
        for launch in ('./plain', 'exec -a renamed ./plain'):
            self.compare(launch + ' "" "a b" 日本語 ""', 0, "<4>\n<>\n<a b>\n<日本語>\n<>\n".encode())

        directory = self.cwd / "commands"
        directory.mkdir()
        helper = directory / "helper"
        helper.write_text("echo found\n")
        helper.chmod(0o700)
        script.write_text('if command -v helper >/dev/null; then helper; else echo default; fi\n')
        self.compare('PATH=commands:/bin; ./plain; export -n PATH; ./plain; echo "$PATH"', 0,
                     b"found\ndefault\ncommands:/bin\n")

        (self.cwd / "linked").symlink_to(directory, target_is_directory=True)
        helper.write_text('printf "<%s><%s>\\n" "${PWD##*/}" "${OLDPWD##*/}"\n')
        self.compare("export OLDPWD; cd linked; PATH=.:$PATH; helper; unset OLDPWD; ./helper",
                     0, f"<linked><{self.cwd.name}>\n<linked><>\n".encode())

    @unittest.skipUnless(sys.platform == "darwin", "Darwin loses the interpreter path after unlink")
    def test_unlinked_interpreter_can_run_with_all_descriptors_closed(self):
        child = self.cwd / "child"
        child.write_text("echo ran >marker\nexit 7\n")
        child.chmod(0o700)
        image = self.cwd / "interpreter"
        marker = self.cwd / "marker"
        for shell in self.shells_for():
            for launch in ("./child 0<&- 1>&- 2>&-; exit $?", "exec ./child 0<&- 1>&- 2>&-"):
                with self.subTest(shell=shell, launch=launch):
                    shutil.copy2(shell, image)
                    marker.unlink(missing_ok=True)
                    result = self.command(image, "/bin/rm ./interpreter; " + launch)
                    self.assertEqual((result.returncode, result.stdout, result.stderr), (7, b"", b""))
                    self.assertEqual(marker.read_bytes(), b"ran\n")

    def test_executable_text_with_shared_input_and_inherited_descriptor(self):
        outer = self.cwd / "outer"
        outer.write_text("""for fd in /dev/fd/*; do
    if [ "$fd" != /dev/fd/0 ] && [ "$fd" -ef /dev/stdin ]; then echo "extra input: $fd"; fi
done
IFS= read -r line || exit 2
./inner "$line"
""")
        inner = self.cwd / "inner"
        inner.write_text('printf "<%s>\\n" "$1" >&9; exit 7\n')
        for file in (outer, inner):
            file.chmod(0o700)
        script = self.cwd / "input"
        script.write_text("exec 9>record\n./outer\nfirst line\necho $?\n"
                          "./outer\nsecond line\necho $?\nexec 9>&-\ncat record\n")
        for shell in self.shells_for():
            with self.subTest(shell=shell), script.open("rb") as stdin:
                result = subprocess.run([shell], cwd=self.cwd, env=self.env, stdin=stdin,
                                        capture_output=True, timeout=5)
                self.assertEqual((result.returncode, result.stdout, result.stderr),
                                 (0, b"7\n7\n<first line>\n<second line>\n", b""))

    def test_history_expansion_in_script_and_at_prompt(self):
        source = """set -o history
set -H
history -s 'echo "two words" tail'
printf '<%s>\\n' !!:^ !$
"""
        for shell in self.shells_for(4):
            proc = self.command(shell, source)
            self.assertEqual((proc.returncode, proc.stdout), (0, b"<two words>\n<tail>\n"), proc.stderr)
            self.assertIn(b'"two words" tail', proc.stderr)
            fd = self.terminal_session(shell=shell)
            os.write(fd, b"echo 'original text' >first\n")
            self.read_until(fd, PROMPT)
            os.write(fd, b"!!:s/first/second/\n")
            self.read_until(fd, PROMPT)
            self.assertEqual((self.cwd / "second").read_bytes(), b"original text\n")
            (self.cwd / "second").unlink()
            os.write(fd, b"!!:p\n")
            self.read_until(fd, PROMPT)
            self.assertFalse((self.cwd / "second").exists())

    def test_debug_for_headers_and_trace_fd(self):
        self.compare("trap 'echo \"$BASH_COMMAND\"' DEBUG; for x in a b; do :; done; "
                     "case x in x) :;; esac; for ((i=0; i<1; i++)); do :; done; trap - DEBUG",
                     0, b"for x in a b\n:\nfor x in a b\n:\ncase x in \n:\n"
                     b"((i=0))\n((i<1))\n:\n((i++))\n((i<1))\ntrap - DEBUG\n", minimum=4)
        self.compare("exec 7>trace; BASH_XTRACEFD=7; PS4='TRACE '; set -ax; v='two words'; "
                     "echo \"$v\"; set +x; /bin/sh -c 'test \"$v\" = \"two words\"' && cat trace", 0,
                     b"two words\nTRACE v='two words'\nTRACE echo 'two words'\nTRACE set +x\n", minimum=4)

    def test_readonly_scopes_attributes_and_write_paths(self):
        self.compare("""exec 2>/dev/null
readonly g=outer
f(){ local g=inner; echo "$?:$g"; local -ar a=(one 'two words'); nested; declare -p a; }
nested(){ local a=inner; echo "$?:$a"; }
f
export g; export g=changed; echo "$?:$g"; declare -p g
unset g; echo "$?:$g"; read g <<<new; echo "$?:$g"; printf -v g new; echo "$?:$g"
readonly -a data=(one two); mapfile -t data <<<new; echo "$?:${data[*]}"
readonly -f f; unset -f f; echo $?; f(){ :; }; echo $?; declare -pF f
""", 0, b'1:outer\n0:inner\ndeclare -ar a=([0]="one" [1]="two words")\n'
             b'1:outer\ndeclare -rx g="outer"\n1:outer\n1:outer\n1:outer\n1:one two\n1\n1\ndeclare -fr f\n', minimum=5)

    def test_readonly_recovery_in_command_file_and_stdin(self):
        script = """exec 2>/dev/null
readonly x=1; x=2; echo wrong
echo after:$?:$x; ((x++)); echo arithmetic:$?
echo "$((x++))"; echo wrong
echo expanded:$?; x=2 y=ok /bin/sh -c 'echo prefix:$y'
f(){ x=9; echo wrong; }; f; echo wrong
echo function:$?; eval 'x=8; echo wrong'; echo eval:$?
readonly a=(one two); readonly a+=(bad); echo wrong
declare -p a; (x=3); echo subshell:$?
"""
        expected = b'after:1:1\narithmetic:1\nexpanded:1\nprefix:ok\nfunction:1\neval:1\ndeclare -ar a=([0]="one" [1]="two")\nsubshell:1\n'
        (self.cwd / "script").write_text(script)
        for shell in self.shells_for(5):
            for args, stdin in [(["-c", script], None), (["script"], None), ([], script.encode())]:
                with self.subTest(shell=shell, args=args[:1]):
                    result = subprocess.run([shell, *args], cwd=self.cwd, env=self.env,
                                            input=stdin, capture_output=True, timeout=5)
                    self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_err_trap_inheritance_and_tested_commands(self):
        self.compare("""trap 'echo err:$?' ERR
false || :; ! true; if false; then :; fi; { false && :; }; echo group:$?
f(){ false; }; f; echo outer:$?
set -E; f; echo inherited:$?
v=$(false; echo done); printf '<%s>\n' "$v"; (false); echo sub:$?
trap - ERR; false; echo last:$?
""", 0, b'group:1\nerr:1\nouter:1\nerr:1\nerr:1\ninherited:1\n<err:1\ndone>\nerr:1\nerr:1\nsub:1\nlast:1\n', minimum=5)
        self.compare("set -e; { false && :; }; echo survived", 0, b"survived\n")
        self.compare("set -e; trap 'echo err:$?' ERR; false; echo wrong", 1, b"err:1\n")
        self.compare("set -e; shopt -s inherit_errexit; v=$(false; echo wrong); echo wrong", 1, minimum=5)

    def test_readonly_function_definition_failure(self):
        setup = """locked() { echo original; }
readonly -f locked
trap 'echo "err:$?:${PIPESTATUS[*]}"' ERR
false | true
"""
        failure = "locked() { echo changed; }"
        cases = [
            (failure + "\necho status:$?; locked", 0, b"err:1:1 0\nstatus:1\noriginal\n"),
            ("set -e\n" + failure + "\necho continued", 1, b"err:1:0\n"),
            ("trap - ERR; set -e\n" + failure + "\necho continued", 1, b""),
            ("set -e\n" + failure + " || echo tested:$?; locked", 0, b"tested:1\noriginal\n"),
        ]
        for shell in self.shells_for(5):
            for body, status, output in cases:
                with self.subTest(shell=shell, body=body):
                    result = self.command(shell, setup + body)
                    self.assertEqual((result.returncode, result.stdout), (status, output))
                    self.assertEqual(result.stderr.count(b"locked: readonly function"), 1)
        # The failed definition is the command executing when ERR fires. GNU
        # 5.3.20 retains the preceding pipeline's last command in BASH_COMMAND.
        location = self.command(TONARI, "locked(){ :; }; readonly -f locked\n"
                                "trap 'echo \"$BASH_COMMAND:$LINENO\"' ERR\nfalse | true\n" + failure)
        self.assertEqual((location.returncode, location.stdout), (1, (failure + ":4\n").encode()))

    def test_interactive_posix_function_definition_discards_current_input(self):
        for shell in self.shells_for(5):
            for options in ("", "set -e\n"):
                for command in ('register() { eval() { :; }; echo inner; }; register',
                                'if eval() { :; }; then echo wrong; fi'):
                    with self.subTest(shell=shell, options=options, command=command):
                        script = "trap 'echo wrong' ERR\n" + options + command + "; echo same\necho next:$?"
                        proc = subprocess.run([shell, "--noprofile", "--norc", "--posix", "-ic", script],
                                              cwd=self.cwd, env=self.env, stdin=subprocess.DEVNULL,
                                              capture_output=True, timeout=5)
                        self.assertEqual((proc.returncode, proc.stdout), (0, b"next:1\n"))
                        self.assertIn(b"special builtin", proc.stderr)

    def test_interactive_posix_definition_child_status(self):
        source = """f(){ eval(){ :; }; echo wrong; }
true | eval(){ :; }; echo "direct:${PIPESTATUS[*]}"
true | { f; echo wrong; }; echo "group:${PIPESTATUS[*]}"
true | f; echo "function:${PIPESTATUS[*]}"
eval(){ :; } & wait "$!"; echo "background:$?"
f; echo wrong
echo "reader:$?"
"""
        for shell in self.shells_for(5):
            for flags, stdin, normalized in [(["-ic", source], None, 1), (["-i"], source.encode(), 2)]:
                with self.subTest(shell=shell, flags=flags[:1]):
                    proc = subprocess.run([shell, "--noprofile", "--norc", "--posix", *flags],
                                          cwd=self.cwd, env=self.env, input=stdin, capture_output=True, timeout=5)
                    self.assertEqual((proc.returncode, proc.stdout), (0, (
                        f"direct:0 2\ngroup:0 2\nfunction:0 {normalized}\nbackground:2\nreader:{normalized}\n"
                    ).encode()))

    def test_return_trap_function_and_source_boundary(self):
        (self.cwd / "ret.sh").write_text("false; return 6\n")
        self.compare("""trap 'echo leaving:$?' RETURN
f(){ false; return 7; }; f; echo untraced:$?
. ./ret.sh; echo sourced:$?
set -T; f; echo traced:$?
g(){ :; }; g; trap - RETURN; g; echo done
""", 0, b"untraced:7\nleaving:1\nsourced:6\nleaving:1\ntraced:7\nleaving:0\ndone\n", minimum=5)

    def test_readonly_shell_variables_and_exported_options(self):
        self.compare("""exec 2>/dev/null
[[ $EUID == "$(id -u)" && $UID == "$(id -ru)" && $PPID -gt 0 ]] && echo ids
parent=$PPID; (test "$parent" = "$PPID" && echo inherited)
unset PPID; echo readonly:$?; declare -p UID | cut -d= -f1
export SHELLOPTS BASHOPTS; set -o pipefail; shopt -s nullglob
"$BASH" -c '[[ :$SHELLOPTS: == *:pipefail:* && :$BASHOPTS: == *:nullglob:* ]] && echo child; printf "<%s>" missing-*.absent'
shopt -u nullglob; set +o pipefail
"$BASH" -c '[[ :$SHELLOPTS: != *:pipefail:* && :$BASHOPTS: != *:nullglob:* ]] && echo reset'
""", 0, b"ids\ninherited\nreadonly:1\ndeclare -ir UID\nchild\n<>reset\n", minimum=5)

    def test_failglob_and_full_path_globignore(self):
        script = """exec 2>/dev/null
shopt -s nullglob failglob; echo no-match-*; echo wrong
echo recovered:$?; /bin/echo no >missing-*.file; echo redirected:$?
shopt -u failglob nullglob; shopt -s extglob
mkdir sub; touch '++' ';' keep sub/file
GLOBIGNORE='+([^[:alnum:]])'; printf '<%s>' ./*; echo
GLOBIGNORE='@(sub/file|./keep)'; printf '<%s>' ./* sub/*; echo
"""
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                version = self.command(BASH, 'echo "${BASH_VERSINFO[0]}.${BASH_VERSINFO[1]}"')
                newer = tuple(map(int, version.stdout.strip().split(b"."))) >= (5, 3)
                prefix = b"<./++><./;>" if shell != BASH or newer else b""
                expected = b"recovered:1\nredirected:1\n" + prefix + b"<./keep><./sub>\n<./++><./;><./sub><sub/*>\n"
                result = self.command(shell, script)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_associative_keys_scope_and_expansion(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        self.compare(r"""declare -A a=([foo]=one ["x ] 雪🌸"]="two words" ["*"]=literal)
k='x ] 雪🌸'; a["$k"]+='!'
printf '<%s>/<%s>/%s\n' "${a[$k]}" "${a["*"]}" "${#a[@]}"
for k in "${!a[@]}"; do printf '[%s]=%s\n' "$k" "${a[$k]}"; done | LC_ALL=C sort
f(){ local -A a=(red first blue second spare); printf '%s:%s:%s\n' "${a[red]}" "${a[blue]}" "${#a[@]}"; }; f
k='x ] 雪🌸'; printf -v 'a[$k]' '%s' updated; [[ -v 'a[$k]' ]] && echo "${a[$k]}"
unset 'a[$k]'; echo "${#a[@]}"; readonly -A a; (a[foo]=no) 2>/dev/null; echo "$?:${a[foo]}"
declare -Ai count=([ok]=1+2); count[ok]+=4; declare count[ok]+=2; declare -p count
""", 0, ("<two words!>/<literal>/3\n[*]=literal\n[foo]=one\n"
             "[x ] 雪🌸]=two words!\nfirst:second:3\nupdated\n2\n1:one\n"
             'declare -Ai count=([ok]="9" )\n').encode(), minimum=5)

    def test_parameter_transformations_preserve_fields(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        self.compare(r"""v="héLLo🌸"; printf '<%s>\n' "${v^^}" "${v,,}" "${v^}" "${v,,[L]}"
unset v; printf '<%s>' "${v@Q}"; v=''; printf '<%s>' "${v@Q}"; echo
a=('one two' "can't" $'a\nb'); printf '[%s]\n' "${a[@]@Q}"
v='one\ntwo'; printf '<%s>\n' "${v@E}"
v=aBc; echo "${v@U} ${v@u} ${v@L}"
v=résumé; echo "${v^^[a-z]}"
v=éßa; LC_ALL=C; echo "${v^^}"; LC_ALL=C.UTF-8; echo "${v^^}"
""", 0, ("<HÉLLO🌸>\n<héllo🌸>\n<HéLLo🌸>\n<héllo🌸>\n<><''>\n"
             "['one two']\n['can'\\''t']\n[$'a\\nb']\n<one\ntwo>\nABC ABc abc\nRéSUMé\néßA\nÉßA\n").encode(), minimum=5)

    def test_arguments_and_lists(self):
        self.compare(r"""printf '<%s>\n' '' "こん"'にちは' a\ b""", 0,
                     "<>\n<こんにちは>\n<a b>\n".encode())
        self.compare("false; # comment\nexit", 1)
        self.compare("exit 253; printf unreachable", 253)
        self.compare("exit -1", 255)
        # Bash 5.x returns 2 here. The legacy macOS system Bash returns 255.
        version = self.command(BASH, 'printf %s "${BASH_VERSINFO[0]}"')
        if int(version.stdout) >= 5:
            self.compare("exit invalid", 2)
        else:
            self.assertEqual(self.command(TONARI, "exit invalid").returncode, 2)

    def test_shell_word_escapes_preserve_argv(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        source = r"""set -- '' a\ b 'a\b' 'don'\''t' "\$v" "\`" "\\x" "\q" \" $'\'\\' \
'雪'🌱 a\
b "c\
d" $'x\ty\nz' $'\303\251\xC3\xA9' $'a\0discard'b
/bin/sh -c 'printf "%s\0" "$#" "$@"' sh "$@" """
        words = ["", "a b", "a\\b", "don't", "$v", "`", "\\x", "\\q", '"', "'\\",
                 "雪🌱", "ab", "cd", "x\ty\nz", "éé", "ab"]
        expected = b"\0".join(w.encode() for w in [str(len(words)), *words]) + b"\0"
        self.compare(source, 0, expected)
        if int(self.command(BASH, 'echo "${BASH_VERSINFO[0]}"').stdout) >= 5:
            self.compare(r"""printf '%s\0' $'\u96EA\U0001F331'""", 0, "雪🌱\0".encode())

    @unittest.skipUnless(bash_version() >= (5, 3), "exact Bash 5.3 quoting")
    def test_printf_q_ascii_bytes_and_tilde_positions(self):
        words = [chr(c) for c in range(1, 128)] + [
            "a" * 1024, "!*" * 512, "a#b", "x=~", "x:~", "a~", "雪\n", "é"]
        for locale in ("C", "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"):
            self.env["LC_ALL"] = locale
            cmd = r"""printf '%q\0' "$@" """
            actual = self.command(TONARI, cmd, "sh", *words)
            expected = self.command(BASH, cmd, "sh", *words)
            self.assertEqual((actual.returncode, actual.stdout, actual.stderr),
                             (0, expected.stdout, b""), locale)

    @unittest.skipUnless(bash_version() >= (5, 3), "Bash 5.3 alternate quoting")
    def test_lone_quote_output_and_reparse(self):
        self.compare(r"""x="'"
printf '%#q|%#Q|%#.1Q|%s\n' "$x" "$x" "${x}x" "${x@Q}"
printf -v y '%#q' "$x"
eval "set -- $y"
printf '<%s:%s>\n' "$#" "$1"
alias a="$x"
alias a
trap "$x" USR1
trap -p USR1
trap - USR1
complete -W "$x" cmd
complete -p cmd""", 0, b"\\'|\\'|\\'|\\'\n<1:'>\nalias a=\\'\ntrap -- \\' SIGUSR1\ncomplete -W \\' cmd\n")

    def test_array_nonprinting_unicode_listing(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        for code in (0x85, 0xad, 0x200b):
            text = chr(code)
            expected = ("$'" + "".join(f"\\{b:03o}" for b in text.encode()) + "'").encode()
            for length in (0, 4092, 4096):
                arg = text + 'x'*length
                proc = self.command(TONARI, r"""a=("$1"); declare -p a; printf '%s\n' "${a[@]@A}" """, 'sh', arg)
                # The platform locale decides which format characters are printable.
                scalar = self.command(TONARI, 'v=$1; declare -p v', 'sh', arg)
                token = scalar.stdout.rstrip(b"\n").split(b"=", 1)[1]
                if code == 0x85 or sys.platform == "darwin":
                    self.assertEqual(token, expected[:-1] + b'x'*length + b"'")
                self.assertEqual((proc.returncode, proc.stderr, proc.stdout.count(token)), (0, b"", 2))

    def test_printf_q_round_trip(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        words = ["", "a b", "\t\n", "\\", "'", '"', "`", "$x", "$(echo oops)", "a; b", "*?[", "雪🌱"]
        source = r"""for w do printf -v encoded '%q' "$w"; eval "set -- $encoded"
printf '%s\0' "$#" "$@"; done"""
        expected = b"".join(b"1\0" + word.encode() + b"\0" for word in words)
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                p = self.command(shell, source, "sh", *words)
                self.assertEqual((p.returncode, p.stdout, p.stderr), (0, expected, b""))

    def test_pipelines(self):
        self.compare("printf abc | cat | cat", 0, b"abc")
        self.compare(r"printf '\377\000' | cat", 0, b"\xff\x00")
        self.compare("yes | head -n 1", 0, b"y\n")
        self.compare('set -o pipefail; yes | head -n 1; printf "%s:%s" "$?" "${PIPESTATUS[*]}"',
                     0, b"y\n141:141 0")
        self.compare("exit 42 | cat; printf ok", 0, b"ok")
        self.compare("missing-tonari-command | cat", 0)
        self.compare("printf abc | missing-tonari-command", 127)
        self.compare("printf abc | exit 42", 42)
        self.compare("''", 127)
        tool = self.cwd / "not-executable"
        tool.write_text("plain file")
        self.compare("./not-executable", 126)
        self.compare("cat < absent", 1)

    @unittest.skipUnless(sys.platform.startswith("linux") and hasattr(fcntl, "F_GETPIPE_SZ"),
                         "Linux pipe capacity")
    def test_pipeline_capacity_respects_kernel_limits(self):
        reader, writer = os.pipe()
        try:
            default = fcntl.fcntl(reader, fcntl.F_GETPIPE_SZ)
            expected = default
            if 65536 <= default < 131072:
                try:
                    expected = fcntl.fcntl(reader, fcntl.F_SETPIPE_SZ, 131072)
                except OSError:
                    pass  # The kernel can deny an increase for this user.
        finally:
            os.close(reader)
            os.close(writer)
        command = (f"/bin/true | {shlex.quote(sys.executable)} -c "
                   "'import fcntl; print(fcntl.fcntl(0, fcntl.F_GETPIPE_SZ))'")
        for shell, size in ((BASH, default), (TONARI, expected)):
            with self.subTest(shell=shell):
                p = self.command(shell, command)
                self.assertEqual((p.returncode, p.stdout, p.stderr), (0, f"{size}\n".encode(), b""))

    def test_parenthesized_pipeline_stage_is_one_subshell(self):
        self.compare(r"""parent=$BASHPID
printf 'data\n' | ( read -r line; [[ $BASHPID != "$parent" ]] || exit 40
  printf '%s:%s ' "$BASH_SUBSHELL" "$line"; (printf 'nested=%s ' "$BASH_SUBSHELL")
  trap 'printf exit' EXIT; exit 7 )
printf ':%s\n' "${PIPESTATUS[*]}"
printf x | ( printf 'redirect=%s' "$BASH_SUBSHELL" ) >"$(printf dest)"
cat dest; (printf ' standalone=%s' "$BASH_SUBSHELL"); echo
v=$(printf 'z\n' | ( read -r x; printf '%s:%s' "$BASH_SUBSHELL" "$x" )); echo "$v"
""", 0, b"1:data nested=2 exit:0 7\nredirect=1 standalone=1\n2:z\n", minimum=4)

    def test_merged_external_pipeline(self):
        # 2>&1 | also exercises the lowering of |& on older reference shells.
        for join in ["2>&1 |", "|&"]:
            shells = [BASH, TONARI]
            if join == "|&" and int(self.command(BASH, 'echo "${BASH_VERSINFO[0]}"').stdout) < 4:
                shells = [TONARI]
            for shell in shells:
                with self.subTest(shell=shell, join=join):
                    source = ("""set -o pipefail; printf input | /bin/sh -c """
                              """'cat; printf err >&2; exit 23' """ + join + " /bin/cat")
                    proc = self.command(shell, source)
                    self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (23, b"inputerr", b""))
                    proc = self.command(shell, "set -o pipefail; ./missing-tonari-exe " + join + " /bin/cat")
                    self.assertEqual((proc.returncode, proc.stderr), (127, b""))
                    self.assertIn(b"missing-tonari-exe", proc.stdout)

    def test_external_standard_descriptor_copies(self):
        cmd = """VALUE=tag /bin/sh -c 'printf "$VALUE"; printf err >&2; exit 23' """
        denied = self.cwd / "no-exec"
        denied.write_text("exit 0")
        for shell in [BASH, TONARI]:
            for redirects, stdout, stderr in [("2>&1 1>&2", b"tagerr", b""),
                                              ("1>&2 2>&1", b"", b"tagerr")]:
                with self.subTest(shell=shell, redirects=redirects):
                    proc = self.command(shell, cmd + redirects + '; exit $?')
                    self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (23, stdout, stderr))
            with self.subTest(shell=shell):
                proc = self.command(shell, """printf x | /bin/sh -c 'cat; printf e >&2; exit 23' 2>&1; exit $?""")
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (23, b"xe", b""))
                proc = self.command(shell, "exec 1>&-; /usr/bin/true 2>&1; exit $?")
                self.assertEqual((proc.returncode, proc.stdout), (1, b""))
                self.assertTrue(proc.stderr)
                for name, status in [("./no-exec", 126), ("./no-file", 127)]:
                    proc = self.command(shell, name + " 2>&1; exit $?")
                    self.assertEqual((proc.returncode, proc.stderr), (status, b""))
                    self.assertIn(name.encode(), proc.stdout)

    def test_ifs_separators_and_escaped_read_fields(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        self.compare('IFS=" :"; v=" :α::β: "; set -- $v; printf "<%s>" "$@"; '
                     'IFS=😀; v="左😀😀右😀"; set -- $v; printf "<%s>" "$@"; '
                     'read -r a b <<< "😀左😀😀右😀"; printf "<%s>" "$a" "$b"; '
                     r'IFS=: read a b <<< "a\:b:c:d:"; printf "<%s>" "$a" "$b"; '
                     'IFS=; v=" a:b "; set -- $v; printf "<%s>" "$@"',
                     0, "<><α><><β><左><><右><><左😀😀右😀><a:b><c:d:>< a:b >".encode())
        # Reference builds disagree on whitespace followed by a multibyte IFS
        # delimiter. Keep each UTF-8 scalar intact when consuming the delimiter.
        proc = self.command(TONARI, 'IFS=" 木"; v="a 木b"; set -- $v; printf "<%s>" "$@"')
        self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"<a><b>", b""))

    def test_count_pipeline(self):
        for name in ["alpha", "beta", "count"]:
            (self.cwd / name).touch()
        for shell in [BASH, TONARI]:
            with self.subTest(shell=shell):
                (self.cwd / "count").write_text("previous contents")
                proc = self.command(shell, "ls -1 | wc -l > count")
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"", b""))
                self.assertEqual(int((self.cwd / "count").read_text()), 3)

    def test_boolean_builtins(self):
        for name, code in [("true", 0), ("false", 1)]:
            tool = self.cwd / name
            tool.write_text("#!/bin/sh\nexit 23\n")
            tool.chmod(0o755)
            self.env["PATH"] = f"{self.cwd}:/usr/bin:/bin"
            self.compare(name, code)
            self.compare(f"{name} --help ignored", code)
            self.compare(f"./{name}", 23)
        self.compare("true | false", 1)
        self.compare("false | true", 0)
        self.compare("false; exit", 1)

    def test_file_and_descriptor_order(self):
        fixture = "/bin/sh -c 'printf out; printf err >&2'"
        for shell in [BASH, TONARI]:
            with self.subTest(shell=shell):
                proc = self.command(shell, fixture + " 2>&1 > data | cat")
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"err", b""))
                self.assertEqual((self.cwd / "data").read_bytes(), b"out")
                proc = self.command(shell, fixture + " > data 2>&1 | cat")
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"", b""))
                self.assertEqual((self.cwd / "data").read_bytes(), b"outerr")
                proc = self.command(shell, ": > first > data; printf a >> data; cat < data")
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"a", b""))
                self.assertEqual((self.cwd / "first").read_bytes(), b"")
                self.assertEqual(self.command(shell, ": >&-; printf restored").stdout, b"restored")

                proc = self.command(shell, "true > first < absent; printf restored")
                self.assertEqual((proc.returncode, proc.stdout), (0, b"restored"))
                self.assertTrue(proc.stderr)
                self.assertEqual((self.cwd / "first").read_bytes(), b"")
                proc = self.command(shell, "false > first > data")
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (1, b"", b""))
                self.assertEqual((self.cwd / "data").read_bytes(), b"")

    def test_external_command_sets_child_underscore_to_its_selected_path(self):
        probe = self.cwd / "probe"
        probe.symlink_to("/usr/bin/printenv")
        script = self.cwd / "plain"
        script.write_text('printf "%s\\n" "$_"\n')
        script.chmod(0o755)
        source = r"""PATH=:/usr/bin:/bin
/usr/bin/printenv _
_=prefix probe _
printf 'parent=%s\n' "$_"
probe _ | /bin/cat
PATH=/absent-tonari-directory:.:/usr/bin probe _
printf 'sub=%s\n' "$(./probe _)"
./plain
probe _ > captured & wait "$!"
/bin/cat captured"""
        expected = b"/usr/bin/printenv\n./probe\nparent=_\n./probe\n./probe\nsub=./probe\n./plain\n./probe\n"
        for inherited in ({}, {"_": "parent-shell"}):
            with self.subTest(inherited=inherited):
                self.env.update(inherited)
                self.compare(source, 0, expected)
                self.compare("exec /usr/bin/printenv _", 0 if inherited else 1,
                             b"parent-shell\n" if inherited else b"")
                self.compare("_=prefix exec /usr/bin/printenv _", 0, b"prefix\n")
                self.compare("exec -c /usr/bin/env", 0)
                self.compare("/usr/bin/env -i /usr/bin/printenv _", 1)

    def test_external_null_redirect_with_pipeline_and_script_fallback(self):
        script = self.cwd / "show"
        script.write_text("echo stdout; echo stderr >&2\n")
        script.chmod(0o755)
        self.compare("""./show 2>/dev/null | /bin/cat
/bin/cat </dev/null | /bin/cat
./show >/dev/null 2>&1
./missing 2>/dev/null; echo $?
/bin/echo hidden >/dev/null | /bin/cat
/bin/echo done""", 0, b"stdout\n127\ndone\n")

    def test_blocking_fifo_opens_do_not_serialize_a_pipeline(self):
        os.mkfifo(self.cwd / "feed")
        self.compare("cat < feed > data | printf x > feed; cat data", 0, b"x")

    def test_silent_builtin_file_redirections(self):
        file = self.cwd / "data"
        for shell in [BASH, TONARI]:
            with self.subTest(shell=shell):
                file.write_bytes(b"keep")
                proc = self.command(shell, "false >> data")
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (1, b"", b""))
                self.assertEqual(file.read_bytes(), b"keep")
                proc = self.command(shell, "true 2>data; printf kept")
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"kept", b""))
                self.assertEqual(file.read_bytes(), b"")
        # A backup temporarily allocated by the shell must not become a valid input.
        self.compare("true < /dev/fd/3", 1)

    def test_silent_builtin_fifo_open(self):
        fifo = self.cwd / "feed"
        os.mkfifo(fifo)
        with subprocess.Popen([sys.executable, "-c",
                               "import os, sys; os.close(os.open(sys.argv[1], os.O_WRONLY))",
                               str(fifo)]) as writer:
            try:
                proc = self.command(TONARI, "true < feed; printf ready")
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"ready", b""))
                self.assertEqual(writer.wait(timeout=5), 0)
            finally:
                writer.kill()

    def test_silent_builtin_at_descriptor_limit(self):
        # With one spare fd, Bash 5 opens and truncates the file before its
        # attempt to save stdout fails. A second spare fd allows the redirection.
        for limit, status in [(4, 1), (5, 0)]:
            with self.subTest(limit=limit):
                file = self.cwd / "data"
                file.write_bytes(b"old")
                proc = subprocess.run(
                    [TONARI, "-c", "true >data; exit"], cwd=self.cwd, env=self.env,
                    preexec_fn=lambda: resource.setrlimit(resource.RLIMIT_NOFILE, (limit, limit)),
                    capture_output=True, timeout=5,
                )
                self.assertEqual(proc.returncode, status, proc.stderr)
                self.assertEqual(file.read_bytes(), b"")
                # The direct pwd writer reserves stdout before opening the file.
                # One free fd must fail without destroying the previous contents.
                file.write_bytes(b"keep")
                proc = subprocess.run(
                    [TONARI, "-c", 'pwd >data; r=$?; exit "$r"'], cwd=self.cwd, env=self.env,
                    preexec_fn=lambda: resource.setrlimit(resource.RLIMIT_NOFILE, (limit, limit)),
                    capture_output=True, timeout=5,
                )
                self.assertEqual(proc.returncode, status, proc.stderr)
                expected = b"keep" if status else os.fsencode(self.cwd.resolve()) + b"\n"
                self.assertEqual(file.read_bytes(), expected)

    def test_parse_errors_precede_execution(self):
        for source in ["touch side-effect; printf '", "touch side-effect | | cat",
                       "touch side-effect; echo ${", "if ; then touch side-effect; fi"]:
            proc = self.command(TONARI, source)
            self.assertEqual(proc.returncode, 2)
            self.assertTrue(proc.stderr)
            self.assertFalse((self.cwd / "side-effect").exists())

    def test_conditionals_and_last_status(self):
        self.compare("false && exit 23 || true && printf ok", 0, b"ok")
        self.compare("true || false && printf ok", 0, b"ok")
        self.compare("false ||\n# continued\nprintf '%s' \"$?\"", 0, b"1")
        self.compare("false && printf x > side-effect; exit", 1)
        self.assertFalse((self.cwd / "side-effect").exists())

    def test_variables_and_argument_boundaries(self):
        self.compare("a='a  b'; empty=''; printf '<%s>' $a \"$a\" $empty \"$empty\"", 0,
                     b"<a><b><a  b><>")
        self.compare("a=foo; unset a; printf '%s,%s' \"${a:-default}\" \"${a+set}\"", 0,
                     b"default,")
        self.compare("x=old; x=new /bin/sh -c 'printf %s \"$x\"'; printf ':%s' \"$x\"", 0,
                     b"new:old")
        self.compare("v=private; /bin/sh -c 'printf %s \"${v-unset}\"'; export v; "
                     "/bin/sh -c 'printf :%s \"$v\"'; unset v; "
                     "/bin/sh -c 'printf :%s \"${v-unset}\"'", 0, b"unset:private:unset")
        self.compare("s='a b'; export V=$s; /bin/sh -c 'printf %s \"$V\"'", 0, b"a b")
        self.compare("x=parent; x=child | cat; printf %s \"$x\"", 0, b"parent")
        for shell in [BASH, TONARI]:
            proc = self.command(shell, 'printf "<%s>" "$0" "$#" "$@"', "job", "a b", "", "雪")
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                             (0, "<job><3><a b><><雪>".encode(), b""))

    def test_directory_and_child_environment(self):
        physical = self.cwd.resolve()
        (self.cwd / "real").mkdir()
        (self.cwd / "link").symlink_to("real", target_is_directory=True)
        self.compare("cd link && pwd -L && pwd -P && cd .. && pwd", 0,
                     f"{physical}/link\n{physical}/real\n{physical}\n".encode())
        self.compare("cd real | cat; pwd", 0, f"{physical}\n".encode())
        self.compare("cd real && /bin/sh -c 'printf %s \"$PWD\"'", 0,
                     f"{physical}/real".encode())

    def test_startup_exports_the_validated_working_directory(self):
        real = self.cwd.resolve() / "real"
        real.mkdir()
        link = real.with_name("logical")
        link.symlink_to(real)
        witness = 'exec /usr/bin/printenv PWD'
        for inherited, expected in ((None, real), ("", real), (".", real),
                                    (real.parent, real), (real / "missing", real),
                                    (real, real), (link, link)):
            env = dict(self.env)
            if inherited is not None:
                env["PWD"] = str(inherited)
            shells = (TONARI,) if inherited == "." and self.bash_before_53() else self.shells_for()
            for shell in shells:
                for source, output in (
                    (witness, [expected]),
                    (r'printf "%s\n" "$PWD"; pwd -L; /usr/bin/printenv PWD | cat; '
                     r'printf "%s\n" "$(/usr/bin/printenv PWD)"', [expected] * 4),
                ):
                    with self.subTest(shell=shell, inherited=inherited, source=source):
                        proc = subprocess.run([shell, "-c", source], cwd=real, env=env,
                                              capture_output=True, timeout=5)
                        self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                                         (0, b"".join(os.fsencode(v) + b"\n" for v in output), b""))

        # File, stdin, and executable text without a shebang all reach fresh shell setup.
        script = real / "script"
        script.write_text(witness + "\n")
        script.chmod(0o700)
        env = dict(self.env, PWD=str(real / "missing"))
        for shell in self.shells_for():
            for args, data in (([str(script)], b""), (["-s"], witness.encode()),
                               (["-c", "./script"], b"")):
                proc = subprocess.run([shell, *args], input=data, cwd=real, env=env,
                                      capture_output=True, timeout=5)
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                                 (0, os.fsencode(real) + b"\n", b""))
            proc = subprocess.run([shell, "-c", witness], cwd="/", env=env,
                                  capture_output=True, timeout=5)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"/\n", b""))

    def test_startup_pwd_and_logical_cache_after_rename(self):
        real = self.cwd.resolve() / "real"
        link = real.with_name("link")
        link.symlink_to(real)
        for shell in self.shells_for():
            real.mkdir()
            env = dict(self.env, PWD=str(link))
            proc = subprocess.run([shell, "-c", 'mv ../real ../renamed; pwd -L; '
                                   'set -o posix; pwd -L; echo "$PWD"; /usr/bin/printenv PWD'],
                                  cwd=real, env=env, capture_output=True, timeout=5)
            renamed = real.with_name("renamed")
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                             (0, f"{link}\n{renamed}\n{link}\n{link}\n".encode(), b""))
            renamed.rmdir()

        real.mkdir()
        for shell in self.shells_for(5):
            for inherited in (f"{link}/.", f"{link}/../link", "."):
                for flags in ([], ["--posix"]):
                    env = dict(self.env, PWD=inherited)
                    proc = subprocess.run([shell, *flags, "-c",
                                           'pwd; echo "$PWD"; /usr/bin/printenv PWD'],
                                          cwd=real, env=env, capture_output=True, timeout=5)
                    logical = real if inherited == "." else link
                    variable = logical if flags or inherited == "." else inherited
                    with self.subTest(shell=shell, inherited=inherited, flags=flags):
                        self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                                         (0, f"{logical}\n{variable}\n{variable}\n".encode(), b""))

    def test_pwd_export_edits_after_startup_repair(self):
        self.env["PWD"] = str(self.cwd / "missing")
        self.compare(r"""PWD=user; /usr/bin/printenv PWD
PWD=prefix /usr/bin/printenv PWD
export -n PWD; /usr/bin/printenv PWD || echo private
cd /; echo "$PWD"; /usr/bin/printenv PWD || echo private
export PWD; /usr/bin/printenv PWD
unset PWD; /usr/bin/printenv PWD || echo absent
PWD=local; /usr/bin/printenv PWD || echo private; echo "$PWD" """,
                     0, b"user\nprefix\nprivate\n/\nprivate\n/\nabsent\nprivate\nlocal\n")

    def test_script_source_eval_and_stdin(self):
        lib = self.cwd / "lib"
        lib.write_text('export G="from $1"\nreturn 7\nprintf unreachable\n')
        script = self.cwd / "main"
        script.write_text('. ./lib inner\nprintf "%s:%s:%s" "$?" "$G" "$1"\n')
        for shell in [BASH, TONARI]:
            cmd = [shell, str(script), "outer"]
            proc = subprocess.run(cmd, cwd=self.cwd, env=self.env, capture_output=True, timeout=5)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"7:from inner:outer", b""))
            proc = subprocess.run([shell, "-s", "--", "hello world"], input=b'printf "%s" "$1"\ncat\nrest\n',
                                  cwd=self.cwd, env=self.env, capture_output=True, timeout=5)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"hello worldrest\n", b""))
            stream = self.cwd / "stream"
            stream.write_text("cat\nremaining file bytes\n")
            with stream.open() as src:
                proc = subprocess.run([shell], stdin=src, cwd=self.cwd, env=self.env,
                                      capture_output=True, timeout=5)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"remaining file bytes\n", b""))
        self.compare("eval 'v=hello'; printf %s \"$v\"", 0, b"hello")
        self.compare("exit 12\nprintf 'unterminated", 12)
        self.compare("printf first\nprintf 'unterminated", 2, b"first")
        proc = subprocess.run([TONARI, "-n", "-c", "touch unexpected"], cwd=self.cwd,
                              env=self.env, capture_output=True, timeout=5)
        self.assertEqual(proc.returncode, 0)
        self.assertFalse((self.cwd / "unexpected").exists())

    def test_eval_multiline_compounds_execute_in_order(self):
        # Closing words inside quotes and here-documents must stay in the body.
        hook = """# setup
shopt -s expand_aliases
if true; then
    alias say='printf %s'
fi
show() {
    say 'inside
}
quote'
    cat <<'END'
}
fi
雪
END
}
show
"""
        self.compare("eval " + shlex.quote(hook), 0, "inside\n}\nquote}\nfi\n雪\n".encode())
        for ending in ("", "\n"):
            self.compare("eval " + shlex.quote("if true; then\n  false; fi" + ending), 1)
        self.compare("eval " + shlex.quote("f() {\n echo seen\n}\nf\nif )"), 2, b"seen\n")
        source = "eval " + shlex.quote("# comment\n{\n echo $LINENO\n}\necho $LINENO")
        for shell in self.shells_for():
            # Bash 5.2 counts newlines in the quoted argument twice. Tonari
            # and Bash 5.3 start at the line containing the eval invocation.
            expected = b"7\n9\n" if shell == BASH and self.bash_before_53() else b"3\n5\n"
            p = self.command(shell, source)
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, expected, b""))

    def test_multiline_single_quote_keeps_input_boundaries(self):
        text = "雪\n" + "fi\n" * 700 + "😀"
        code = "v='" + text + "'\nprintf '%s' \"$v\"\n"
        expected = text.encode()
        self.compare(code, 0, expected)
        for shell in self.shells_for():
            with self.subTest(shell=shell):
                proc = subprocess.run([shell], input=code.encode(), capture_output=True,
                                      cwd=self.cwd, env=self.env, timeout=5)
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, expected, b""))
        for suffix in (b"\xff\n", b"\x00\n", b""):
            proc = subprocess.run([TONARI], input=b"printf first\nv='open\nsecond\n" + suffix,
                                  capture_output=True, cwd=self.cwd, env=self.env, timeout=5)
            self.assertEqual((proc.returncode, proc.stdout), (2, b"first"))
            self.assertTrue(proc.stderr)

    def test_eval_large_profile_preserves_command_boundaries(self):
        # Read the text as an rcfile generator would. The actual function close
        # is beyond 8 KiB, with plausible terminators inside its body.
        common = "# settings\n" + "  : ${padding}\n" * 620
        hook = ("shopt -s expand_aliases\nsetup() {\n" + common
                + "  cat <<'END'\n}\nEND\n  alias configured='printf ready'\n}\n"
                + "setup\nconfigured\nprintf ':%s' \"$LINENO\"")
        (self.cwd / "config").write_text(hook)
        self.compare('eval "$(<config)"', 0, f"}}\nready:{len(hook.splitlines())}".encode())
        (self.cwd / "config").write_text(hook + "\nif )")
        self.compare('eval "$(<config)"', 2, f"}}\nready:{len(hook.splitlines())}".encode())

    def test_eval_repeated_code_keeps_runtime_state(self):
        self.compare(r"""set -- 'two words'
for n in 1 2 3 4; do false; eval 'printf "<%s|%s|%s>" "$?" "$n" "$1"'; done
for n in 1 2 3; do eval "i=$n"; done
declare -i j; eval 'j=07'; readonly keep=yes; eval 'keep=no' 2>/dev/null
printf ':%s:%s:%s:%s' "$i" "$j" "$?" "$keep"
f() { eval 'return 19'; echo missed; }; f; printf ':%s' "$?"
for n in a b; do eval 'break'; echo missed; done
eval -- 'printf' '%s' '":雪"'
""", 0, ("".join(f"<1|{i}|two words>" for i in range(1, 5)) + ":3:7:1:yes:19:雪").encode())
        self.compare("eval 'exit 17'; echo missed", 17)

    def test_eval_nested_boundaries_are_validated_by_the_parser(self):
        source = ("shopt -s expand_aliases\nif true; then\n"
                  + "if true; then\n :\n  fi\n" * 300
                  + "cat <<'END'\nif true; then\nEND\n"
                  + "alias loaded='echo ok'\n  fi\nloaded\n")
        (self.cwd / "config").write_text(source)
        self.compare('eval "$(<config)"', 0, b"if true; then\nok\n")

    def test_sourced_and_generated_functions_with_separate_braces(self):
        source = ("setup ()\n{\n" + " : padding\n" * 500
                  + """ printf '%s\\n' 'script /pattern/{' '}'\n}\nsetup\nreturn 23\n""")
        (self.cwd / "config").write_text(source)
        self.compare('. ./config; echo "$?"', 0, b"script /pattern/{\n}\n23\n")
        self.compare('f() { eval "$(<config)"; echo skipped; }; f; echo "$?"',
                     0, b"script /pattern/{\n}\n23\n")
        (self.cwd / "config").write_text("echo before\nif )\n")
        self.compare(". ./config", 2, b"before\n")
        for shell in self.shells_for(5):
            self.assertIn(b"./config: line 2:", self.command(shell, ". ./config").stderr)
        (self.cwd / "config").write_text("echo before\nif true; then\n\nfi\n")
        for shell in self.shells_for(5):
            invalid = self.command(shell, ". ./config")
            self.assertEqual((invalid.returncode, invalid.stdout), (2, b"before\n"))
            self.assertIn(b"./config: line 4:", invalid.stderr)
            self.assertIn(b"fi", invalid.stderr)

    def test_eval_rechecks_parser_options_aliases_and_lines(self):
        self.compare(r"""run() { eval "$code"; }
code='echo "$n"'
for n in one two three; do run; done
code='case b in @(a|b)) echo match;; esac'
shopt -s extglob; run; run; run
shopt -u extglob; run 2>/dev/null; echo "off:$?"
shopt -s expand_aliases
code='say'; alias say='echo first'; run; run; run
alias say='echo second'; run
unalias say
say() { echo function; }; run
for n in one two three; do eval 'echo "$LINENO"'; done
eval 'echo "$LINENO"'
""", 0, b"one\ntwo\nthree\nmatch\nmatch\nmatch\noff:2\nfirst\nfirst\nfirst\nsecond\nfunction\n12\n12\n12\n13\n")
        for shell in self.shells_for():
            probe = self.command(shell, """for i in 1 2 3; do eval ': <<END'; done""")
            self.assertEqual(probe.returncode, 0)
            self.assertEqual(probe.stderr.count(b"warning:"), 3, probe.stderr)

    def test_eval_options_and_temporary_bindings(self):
        self.compare(r"""value=outer
value=inner eval; printf '%s:%s ' "$?" "$value"
value=inner eval --; printf '%s:%s ' "$?" "$value"
value=inner eval -z 2>/dev/null; printf '%s:%s ' "$?" "$value"
eval -- -z 2>/dev/null; printf '%s ' "$?"
eval --help >/dev/null; echo "$?"
""", 0, b"0:outer 0:outer 2:outer 127 2\n")

    def test_eval_patterns_after_a_continued_line(self):
        test = r"""[[ x17 =~ \
            ^(x|y)([0-9]+)$ ]] && echo "${BASH_REMATCH[2]}"
[[ xyz == \
           @(xyz|no) ]] && echo glob"""
        self.compare("code=" + shlex.quote(test) + '\nfor i in 1 2 3; do eval "$code"; done',
                     0, b"17\nglob\n" * 3, minimum=5)
        for ending in (chr(92), chr(92) + "\n"):
            for prefix in ("echo a", "echo a "):
                source = prefix + ending
                literal = (prefix[5:] + chr(92) + "\n").encode() if ending == chr(92) else b"a\n"
                self.compare("eval " + shlex.quote(source), 0, literal)
                path = self.cwd / "tail"
                path.write_text(source)
                self.compare(". ./tail", 0, literal)
                for shell in self.shells_for():
                    expected = b"a\n" if shell == BASH and self.bash_before_53() else literal
                    for argv, data in (([shell, path], None), ([shell], source.encode())):
                        p = subprocess.run(argv, input=data, capture_output=True, env=self.env, cwd=self.cwd)
                        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, expected, b""))

    def test_eval_reads_complete_compounds_with_quoted_terminators(self):
        bodies = ["printf '%s\\n' 'fi\ndone\nesac\n}'", "cat <<'END'\nfi\ndone\nesac\n}\nEND"]
        wrappers = [("if true; then", "fi"), ("for i in 1; do", "done"),
                    ("case ok in\nok)", ";;\nesac"), ("{", "}"),
                    ("run ()\n{", "}\nrun"), ("if true; then\nwhile :; do", "break\ndone\nfi")]
        commands = ["eval " + shlex.quote(f"{header}\n{body}\n{end}\necho next")
                    for header, end in wrappers for body in bodies]
        self.compare("\n".join(commands), 0, b"fi\ndone\nesac\n}\nnext\n" * len(commands))

    def test_cdable_vars_uses_a_variable_after_directory_search(self):
        self.compare(r"""mkdir -p search/mark real both
DEST='real'; mark=real; both=real
shopt -q cdable_vars; echo "off:$?"
cd DEST 2>/dev/null; echo "missing:$?"
shopt -s cdable_vars; CDPATH=search
cd mark >result; echo "path:${PWD##*/}"; cd "$HOME"
cd both; echo "direct:${PWD##*/}"; cd "$HOME"
cd DEST; echo "var:${PWD##*/}"; cd "$HOME"
cd -P DEST; echo "physical:${PWD##*/}"; cd "$HOME"
shopt -u cdable_vars; cd DEST 2>/dev/null; echo "off:$?"
""", 0, b"off:1\nmissing:1\npath:mark\ndirect:both\nreal\nvar:real\nreal\nphysical:real\noff:1\n")

    def test_bash_env(self):
        startup = self.cwd / "startup"
        startup.write_text('export MARK=from_bash_env\n')
        self.env["BASH_ENV"] = str(startup)
        self.compare("printf %s \"$MARK\"", 0, b"from_bash_env")
        # Bash reads BASH_ENV even with profile and interactive rc disabled.
        for shell in [BASH, TONARI]:
            p = subprocess.run([shell, "--noprofile", "--norc", "-c", 'printf %s "$MARK"'],
                               cwd=self.cwd, env=self.env, capture_output=True, timeout=5)
            self.assertEqual((p.returncode, p.stdout), (0, b"from_bash_env"))
            p = subprocess.run([shell, "-p", "-c", 'printf %s "${MARK-unset}"'],
                               cwd=self.cwd, env=self.env, capture_output=True, timeout=5)
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"unset", b""))

    def test_compounds_and_functions(self):
        cases = [
            ("if false; then echo X; elif true; then echo yes; else echo X; fi", b"yes\n"),
            ("if false; then false; fi; printf %s \"$?\"", b"0"),
            ("for v in 'a b' c; do echo \"<$v>\"; done", b"<a b>\n<c>\n"),
            ("v=y; while [ -n \"$v\" ]; do echo loop; unset v; done", b"loop\n"),
            ("for a in 1 2; do for b in 3 4; do echo \"$a$b\"; break 2; done; done", b"13\n"),
            ("f() { local x=inner; for i; do printf '<%s>' \"$i\"; done; return 7; }; "
             "x=outer; f a 'b c'; printf ':%s:%s' \"$?\" \"$x\"", b"<a><b c>:7:outer"),
            ("f() { cd /; x=changed; }; x=outer; f | cat; printf %s \"$x\"", b"outer"),
        ]
        for source, expected in cases:
            self.compare(source, 0, expected)

    def test_substitution_and_shell_options(self):
        self.compare("x=outer; v=$(x=inner; printf '%s\\n\\n' \"$x\"); echo \"$x:$v\"", 0, b"outer:inner\n")
        self.compare("x=$(false); printf %s \"$?\"", 0, b"1")
        self.compare("n=no; echo \"${n:-$(touch unexpected)}\"", 0, b"no\n")
        self.assertFalse((self.cwd / "unexpected").exists())
        for shell in [BASH, TONARI]:
            # Use an assignment so the captured value can exceed the kernel's argv limit.
            proc = self.command(shell, "v=$(yes x | head -c 262144); echo ok")
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"ok\n", b""))
            proc = subprocess.run([shell, "-eu", "-o", "pipefail", "-c",
                                   "false && echo skipped; false | true; echo unreachable"],
                                  cwd=self.cwd, env=self.env, capture_output=True, timeout=5)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (1, b"", b""))
            proc = self.command(shell, "set -u; printf '%s' \"$MISSING\"; echo unreachable")
            self.assertNotEqual(proc.returncode, 0)
            self.assertEqual(proc.stdout, b"")
            self.assertTrue(proc.stderr)
        self.compare('set -- a "b c"; shift; echo "$#:$1"', 0, b"1:b c\n")
        self.compare("set -e; f() { false; echo recovered; }; if f; then echo yes; fi",
                     0, b"recovered\nyes\n")

    def test_arithmetic_patterns_and_globs(self):
        (self.cwd / "a.x").touch()
        (self.cwd / "b.x").touch()
        (self.cwd / ".hidden.x").touch()
        self.compare('p="*.x"; printf "<%s>" $p "$p" missing*.x; set -f; '
                     'for i in *.x; do printf "<%s>" "$i"; done',
                     0, b"<a.x><b.x><*.x><missing*.x><*.x>")
        self.compare('v=abc12; if [[ $v == a* && $v =~ ^(ab|c).*([0-9]+)$ ]]; '
                     'then case $v in abc*) printf match;; esac; fi; '
                     'for ((i=0; i<3; i++)); do printf :%s "$((2*i))"; done',
                     0, b"match:0:2:4")
        self.compare('v=no; [[ $v == "n*" ]] || printf literal; '
                     '[[ ok == ok || $(touch unexpected) == yes ]]', 0, b"literal")
        self.assertFalse((self.cwd / "unexpected").exists())

    def test_utf8_command_input_and_binary_streams(self):
        invalid = b"printf '<%s>' '\xff'\n"
        (self.cwd / "invalid.sh").write_bytes(invalid)
        for argv, stdin in ((["-c", invalid], b""), (["invalid.sh"], b""), ([], invalid)):
            with self.subTest(argv=argv):
                result = subprocess.run([TONARI, "--noprofile", "--norc", *argv],
                                        input=stdin, cwd=self.cwd, env=self.env,
                                        capture_output=True, timeout=5)
                self.assertEqual((result.returncode, result.stdout), (2, b""))
                self.assertIn(b"UTF-8", result.stderr)
        payload = bytes(range(256))
        (self.cwd / "input.bin").write_bytes(payload)
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                result = self.command(shell, "cat <input.bin | cat >output.bin")
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"", b""))
                self.assertEqual((self.cwd / "output.bin").read_bytes(), payload)
                (self.cwd / "output.bin").unlink()

    def test_utf8_length_and_slicing_in_the_c_locale(self):
        self.env["LC_ALL"] = "C"
        source = 'v=雪🌸; printf "%s/<%s>" "${#v}" "${v:1:1}"'
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, "2/<🌸>".encode(), b""))

    def test_utf8_expansions_and_regex_captures(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        for val, count in [("😀", 1), ("👍🏽", 2), ("🇯🇵", 2), ("👩‍💻", 3)]:
            (self.cwd / (val + ".txt")).touch()
            self.compare(f'v={val}; key=v; re="^(.)(.*)$"; [[ $v =~ $re ]] || exit 1; '
                         'printf "<%s>" "${#v}" "${!key}" "${v:1}" "${v//?/_}" '
                         '"${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}"',
                         0, f"<{count}><{val}><{val[1:]}><{'_' * count}><{val[0]}><{val[1:]}>".encode())
        self.compare('set -- ?.txt; printf "<%s>" "$#" "$1"; set -- ???.txt; printf "<%s>" "$#" "$1"',
                     0, "<1><😀.txt><1><👩‍💻.txt>".encode())
        indirect = ('k=real; unset real; printf "<%s>" "${!k:=🌱}" "$real"; '
                    'real=""; printf "<%s>" "${!k-default}" "${!k:-default}"')
        expected = "<🌱><🌱><><default>".encode()
        if int(self.command(BASH, 'echo "${BASH_VERSINFO[0]}"').stdout) >= 5:
            self.compare(indirect, 0, expected)
        else:
            # Bash 3.2 assigns to the reference itself for this operator.
            proc = self.command(TONARI, indirect)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, expected, b""))
        self.compare('set -- v 👩‍💻; v=👍🏽; printf "<%s>" "${!1}" "${!#}"',
                     0, "<👍🏽><👩‍💻>".encode())
        # Both reference releases preserve captures and return 2. Bash 5.3
        # also prints a diagnostic for the invalid expression.
        source = '[[ abc =~ (a) ]]; r="("; [[ abc =~ $r ]]; echo "$?:${BASH_REMATCH[1]}"'
        for shell in [BASH, TONARI]:
            proc = self.command(shell, source)
            self.assertEqual((proc.returncode, proc.stdout), (0, b"2:a\n"))
            if shell == TONARI or not self.bash_before_53():
                self.assertIn(b"regular expression", proc.stderr)
            else:
                self.assertEqual(proc.stderr, b"")

    def test_single_star_literal_edges(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        for name in ["aba", "ababa", "ab🌱ba", ".log", "雪🌱.log", "a*b"]:
            (self.cwd / name).touch()
        self.compare('for v in aba ababa ab🌱ba; do [[ $v == ab*ba ]]; echo "$?"; done; '
                     'case 雪🌱.log in 雪*.log) echo yes ;; esac; '
                     r'[[ "a*b" == a\*b ]] || exit 1; set -- ab*ba; echo "$#"; '
                     'set -- *.log; echo "$#:$1"; shopt -s dotglob; set -- *.log; echo "$#"',
                     0, "1\n0\n0\nyes\n2\n1:雪🌱.log\n2\n".encode())

    def test_case_patterns_are_expanded_only_when_reached(self):
        self.compare("""classify() {
            case "$1" in
                'a*b') echo literal ;;
                'a*'*) echo mixed ;;
                "$pattern") echo exact ;;
                $pattern) echo glob ;;
                "$(echo visited >&2; echo unreachable)") exit 9 ;;
            esac
        }
        classify 'a*b'; classify 'a*tail'
        pattern='*.rs'; classify '*.rs'; classify main.rs
        pattern='*.py'; classify main.py""", 0, b"literal\nmixed\nexact\nglob\nglob\n")

    def test_glob_reads_literal_prefixes_and_quoted_class_members(self):
        for name in ["item-000雪.txt", "item-999.txt", "item^.txt", "a", "-", "m", "z", ".hidden"]:
            (self.cwd / name).touch()
        self.compare("printf '<%s>' item-000*.txt item'^'*.txt; "
                     """printf '<%s>' [a"-"z]; shopt -s dotglob; printf '<%s>' .h*""",
                     0, "<item-000雪.txt><item^.txt><-><a><z><.hidden>".encode())
        # Tonari's UTF-8 pathname policy also applies to borrowed directory entries.
        try:
            with open(os.fsencode(self.cwd) + b"/item-000\xff.txt", "wb"):
                pass
        except OSError as error:
            if error.errno != errno.EILSEQ:
                raise
        result = self.command(TONARI, "shopt -s dotglob; printf '<%s>' item-000*.txt .*")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, "<item-000雪.txt><.hidden>".encode(), b""))

    def test_glob_escaping_matches_bash_argv(self):
        symbols = ["*", "?", "[", "]", "!", "-", "^", ":", "=", ".", "\\", "a", "b", "z",
                   " ", "\t", "\n", "雪", "😀", "$", "'", '"', "*?", "[]", "\\*", "\\?", "x\\", "[a]", "a-b"]
        for value in symbols:
            for name in [value, f"x{value}y.txt", f"xx{value}zz.txt", f"{value}at.ext"]:
                if name != ".":
                    (self.cwd / name).touch()
        for name in ["x*y", "xxy", "x\\y", "x\\*y", "a\\b", "ab", "x]yz", "x[yz", "x-*", "x\\-q"]:
            (self.cwd / name).touch()

        cases = []
        for value in symbols:
            double = '"' + "".join("\\" + c if c in '\\"$`' else c for c in value) + '"'
            escaped = "".join("\\" + c if c != "\n" else "'\n'" for c in value)
            for word in [shlex.quote(value), double, escaped, '"$s"', '$s']:
                for left, right in [("", ""), ("x*", "*txt"), ("x", "*"), ("", "*.ext"), ("x[", "]*.txt")]:
                    cases.append((value, left + word + right))
        for value in [r"\*", r"\?", r"\[", r"\\", r"x\*y", r"x\*y*", r"*\\*", r"x\\*", r"x\?",
                      r"x\[", r"x\y", r"x\*", r"\a", r"\\*", r"\**", r"\\\*", r"\\a", r"x\\y", r"x\$\[\]*"]:
            for word in ['$s', '"$s"', '$s*', '"$s"*', 'x*"$s"*', '"$s""?"*']:
                cases.append((value, word))

        # Batch subprocesses and include the argument count so empty argv and
        # one empty argument remain distinguishable. NUL cannot occur in a filename.
        self.env.pop("LC_ALL")
        self.env["LC_COLLATE"] = "C"
        for ctype in ["C", "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"]:
            self.env["LC_CTYPE"] = ctype
            for offset in range(0, len(cases), 60):
                batch = cases[offset:offset + 60]
                source = "\n".join(f"s={shlex.quote(v)}; set -- {word}; " +
                                   r"""printf '%s\0' "$#" "$@" '<end>' """ for v, word in batch)
                records = []
                for shell in (BASH, TONARI):
                    proc = self.command(shell, source)
                    self.assertEqual((proc.returncode, proc.stderr), (0, b""))
                    rows = proc.stdout.split(b"\0<end>\0")
                    self.assertEqual(rows.pop(), b"")
                    self.assertEqual(len(rows), len(batch))
                    records.append(rows)
                for case, expected, actual in zip(batch, *records):
                    self.assertEqual(actual, expected, (ctype, case))

    def test_review_static_case_and_conditional_patterns(self):
        utf8 = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        source = r"""shopt -s extglob
for v in 'b]' ':]' 'a]' 'l]' a b; do [[ $v == [a-[:alpha:]] ]]; printf %s $?; done
[[ b == [[=a=]-c] ]]; echo "/$?"
[[ y == @(x[|y) ]]; echo "$?"
v='aaa\'; for p in 'a\' '?\' '??\' '[a]\'; do printf '<%s>' "${v/%$p/R}"; done; echo
f() { case "$1" in @(foo|bar)) echo y;; *) echo n;; esac; }
f FOO; shopt -s nocasematch; f FOO; shopt -u nocasematch; f FOO
unset LC_ALL; LC_COLLATE=$locale; LC_CTYPE=C; shopt -u globasciiranges
touch éb; [[ éb == ??[a-c] ]]; echo "$?"; echo ??[a-c]
"""
        self.env["locale"] = utf8
        expected = b"100011/1\n1\n<aaR><aaa\\><aaa\\><aaR>\nn\ny\nn\n"
        expected += "0\néb\n".encode()
        for shell in (TONARI, BASH):
            if shell == BASH and bash_version() < (5, 2):
                continue
            p = self.command(shell, source)
            self.assertEqual((p.returncode, p.stdout, p.stderr), (0, expected, b""))

    def test_review_command_lookup_and_redirect_diagnostics(self):
        source = """hash -p /bin/echo cached-name; type -P cached-name; echo "$?"
hash -p /no/such/program stale; stale; echo "$?"
mkdir -p path/directory; touch path/locked; PATH=$PWD/path
directory; echo "$?"; locked; echo "$?"; ./path/directory; echo "$?"
echo x >& ""; echo x 3>&99999999999; echo x >&out-
readonly v=5; exec {v}>file"""
        for shell in (TONARI, BASH):
            if shell == BASH and bash_version() < (5, 3):
                continue
            p = self.command(shell, source)
            self.assertEqual((p.returncode, p.stdout), (1, b"/bin/echo\n0\n127\n127\n126\n126\n"))
            for text in [b"/no/such/program: No such file", b"directory: command not found",
                         b"/path/locked: Permission denied", b"./path/directory: Is a directory",
                         b'"": Bad file descriptor', b"3: Bad file descriptor",
                         b"out: ambiguous redirect", b"v: readonly variable", b"v: cannot assign fd"]:
                self.assertIn(text, p.stderr)
            self.assertNotIn(b"(os error", p.stderr)

    def test_review_trace_and_control_operands(self):
        for shell in (TONARI, BASH):
            if shell == BASH and bash_version() < (5, 3):
                continue
            p = self.command(shell, "BASH_XTRACEFD='1 '; set -x; : one; BASH_XTRACEFD=-5; : two")
            self.assertEqual((p.returncode, p.stdout), (0, b""))
            for text in [b"1 : invalid value", b"-5: invalid value", b"+ : one", b"+ : two"]:
                self.assertIn(text, p.stderr)
            p = self.command(shell, 'exit invalid; echo $?; for i in 1; do continue invalid; done')
            self.assertEqual((p.returncode, p.stdout), (2, b"2\n"))
            self.assertIn(b"exit: invalid: numeric argument required", p.stderr)
            self.assertIn(b"continue: invalid: numeric argument required", p.stderr)
            p = self.command(shell, 'p="("; [[ a =~ $p ]]; echo $?; set -u; [[ a == "$missing" ]]')
            self.assertEqual((p.returncode, p.stdout), (127, b"2\n"))
            self.assertIn(b"invalid regular expression `(':", p.stderr)
            self.assertIn(b"missing: unbound variable", p.stderr)
            self.assertNotIn(b"[[: missing:", p.stderr)

    def test_quoted_lists_in_case_conditionals_and_parameter_expansion(self):
        values = ["*", "?", "[", "]", "!", "^", "-", "\\", "a", "m", "z", "2", "a]", "=]", ":]", "[]"]
        sets = [
            (r'["*"]', {"*"}), (r'[!"?"]', {v for v in values if len(v) == 1 and v != "?"}),
            (r'["[]"]', {"[", "]"}), (r'["!^"]', {"!", "^"}), (r'[a"-"z]', {"a", "-", "z"}),
            (r'[\\]', {"\\"}), (r'[[:digit:]\]]', {"2", "]"}),
            (r'[[":"digit:]]', {":]", "[]"}), (r'[[="a"=]]', {"a]", "=]", "[]"}),
            (r'[[."a".]]', set()),
        ]
        version = self.command(BASH, 'printf "%s.%s" "${BASH_VERSINFO[0]}" "${BASH_VERSINFO[1]}"').stdout
        for pattern, selected in sets:
            source = ('for v in ' + " ".join(map(shlex.quote, values)) + '; do '
                      f'case "$v" in {pattern}) printf 1;; *) printf 0;; esac; '
                      f'if [[ $v == {pattern} ]]; then printf 1; else printf 0; fi; done')
            for shell in (BASH, TONARI):
                # Tonari and Bash 5.3 dequote the collating or equivalence operand.
                members = selected
                if (shell == TONARI or tuple(map(int, version.split(b"."))) >= (5, 3)) and pattern in (r'[[="a"=]]', r'[[."a".]]'):
                    members = {"a"}
                proc = self.command(shell, source)
                expected = b"".join(b"11" if v in members else b"00" for v in values)
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, expected, b""), (shell, pattern))
        self.compare(r"""p='[\*\]]'; v='*a]'; printf '%s\0' "${v#$p}" "${v%$p}" "${v//$p/X}" """,
                     0, b"a]\0*a\0XaX\0")

    def test_nullglob_with_unclosed_and_escaped_brackets(self):
        for name in ["x[a", "x[]b", ".dot"]:
            (self.cwd / name).touch()
        self.compare(r"""shopt -s nullglob
set -- missing[ missing[x missing\[ missing[] x[* x[]* ["."]dot
printf '%s\0' "$#" "$@" """, 0,
                     b"6\0missing[\0missing[x\0missing[\0x[]b\0x[a\0x[]b\0")

        # Modern Bash recognizes a bracket pair only within one path component.
        script = r"""shopt -s nullglob; set -- missing[x/y]; printf '%s\0' "$#" "$@" """
        p = self.command(TONARI, script)
        self.assertEqual((p.returncode, p.stderr, p.stdout), (0, b"", b"1\0missing[x/y]\0"))
        if int(self.command(BASH, 'echo "${BASH_VERSINFO[0]}"').stdout) >= 5:
            self.compare(script, 0, p.stdout)

    def test_glob_collation_uses_the_selected_locale(self):
        for name in ["A1", "a9", "B2", "b8", "z", "éé", "雪"]:
            (self.cwd / name).touch()
        utf8 = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        source = 'printf "<%s>" *'
        for all_, collate, lang in [("C", utf8, utf8), ("", "POSIX", utf8),
                                    ("", "", "C"), (utf8, "C", "C")]:
            with self.subTest(all_=all_, collate=collate, lang=lang):
                self.env.update(LC_ALL=all_, LC_COLLATE=collate, LANG=lang)
                expected = self.command(BASH, source).stdout
                self.compare(source, 0, expected)

    def test_large_glob_required_extension(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        for i in range(256):
            mark = ("a", "雪", "🐟")[i % 3]
            suffix = ("log", "LOG", "txt", "v1")[i % 4]
            (self.cwd / f"entry-{i:03}-{mark}.{suffix}").touch()
        for name in (".hidden.log", "x?.log", "xa.t.xt", "xb.日本語", "xq.lo[g"):
            (self.cwd / name).touch()
        (self.cwd / "d1.box").mkdir()
        (self.cwd / "d1.box" / "f雪.txt").touch()
        source = r"""
show() { printf '%s\0' "$#" "$@"; }
shopt -s nullglob
show entry-???-?.log
show entry-???-?.zip
show entry-???-?.*
show *?.v1
show x\?.log x?.t.xt x?.日本語 x?.lo[g
show entry-[[:digit:]]??-?.log d?.box/f?.txt
shopt -s dotglob
show *?.log
shopt -s nocaseglob
show entry-???-?.LOG
shopt -u nocaseglob
shopt -s extglob
show @(entry-???-?.log|x?.t.xt)
"""
        reference = self.command(BASH, source)
        self.assertEqual((reference.returncode, reference.stderr), (0, b""))
        self.assertTrue(reference.stdout.startswith(b"64\0entry-000-a.log\0"))
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, reference.stdout, b""))

    def test_large_glob_preserves_locale_order(self):
        # Several byte-ordered runs change places in a named locale.
        parts = ["A", "a", "é", "Z", "z", "あ", "雪", "B"]
        for i in range(4200):
            (self.cwd / f"{parts[i % len(parts)]}-{i:05}.txt").touch()
        source = r'printf "%s\0" *.txt'
        for locale in (["en_US.UTF-8", "sv_SE.UTF-8"] if sys.platform == "darwin" else ["C"]):
            self.env["LC_ALL"] = locale
            expected = self.command(BASH, source)
            self.assertEqual(expected.returncode, 0)
            self.assertEqual(expected.stdout.count(b"\0"), 4200)
            self.compare(source, 0, expected.stdout)

    def test_large_glob_with_unrelated_collation_and_byte_order(self):
        rng = random.Random(42)
        directory = self.cwd / "旅行-é"
        directory.mkdir()
        (self.cwd / "x").symlink_to(directory, target_is_directory=True)
        for i in range(4200):
            stem = "".join(rng.choices("AaBbZzÊéÉöäÅßØôn.-0129ΣσЖЯあキ漢字🚀", k=12))
            (directory / f"p{stem}-{i}.txt").touch()
        for locale in (["ja_JP.UTF-8", "en_US.UTF-8"] if sys.platform == "darwin" else ["C"]):
            self.env["LC_ALL"] = locale
            for prefix, count in [("", 4200), ("x/", 4200), ("旅行-é/", 4200), ("*/", 8400)]:
                with self.subTest(locale=locale, prefix=prefix):
                    source = ("" if prefix else "cd x && ") + r'printf "%s\0" ' + prefix + "*.txt"
                    expected = self.command(BASH, source)
                    self.assertEqual((expected.returncode, expected.stderr), (0, b""))
                    self.assertEqual(expected.stdout.count(b"\0"), count)
                    self.compare(source, 0, expected.stdout)

    @unittest.skipUnless(sys.platform == "darwin", "Darwin locale collation")
    def test_ascii_glob_collation_matches_strcoll(self):
        # ASCII names take a weight table. Contractions such as Czech "ch",
        # Danish "aa" and Hungarian "cs" must keep the C library order.
        rng = random.Random(7)
        # A few non-ASCII names check comparisons between the two paths.
        names = {"chata", "cesta", "hrad", "Chata", "aarhus", "Aa", "ab", "zz", "csak", "cz",
                 "a-b", "a_b", "ab.", "AB", "a b", "#x", "~y", "10", "9", "a.txt", "A.txt",
                 "é1", "zé", "ač", "あ", "Å", "cha-é", "ab\u0301",
                 # Arabic, Ukrainian and Chinese elements whose pairs compose.
                 "zu064B", "za", "zuA676", "zv", "z\\uFDD0A", "z\\uFDD0", "dz", "dzs"}
        while len(names) < 4200:
            names.add("".join(rng.choices("aAbBcChHsSzZ09-_. #~", k=rng.randint(1, 9))))
        directory = self.cwd / "ascii"
        directory.mkdir()
        # On case-insensitive filesystems the first spelling wins.
        for name in sorted(names):
            (directory / name).touch()
        source = r'cd ascii && printf "%s\0" * && printf "%s\0" [ach]*'
        for locale in ["ja_JP.UTF-8", "en_US.UTF-8", "cs_CZ.UTF-8", "da_DK.UTF-8", "hu_HU.UTF-8",
                       "ar_AE.UTF-8", "uk_UA.UTF-8", "zh_CN.UTF-8", "fr_CA.UTF-8"]:
            with self.subTest(locale=locale):
                self.env["LC_ALL"] = locale
                expected = self.command(BASH, source)
                self.assertEqual((expected.returncode, expected.stderr), (0, b""))
                self.compare(source, 0, expected.stdout)
        # PATH_LOCALE may select data the table cannot read; keep libc order.
        self.env.update(LC_ALL="ar_AE.UTF-8", PATH_LOCALE="/usr/share/locale")
        expected = self.command(BASH, source)
        self.compare(source, 0, expected.stdout)

    def test_numeric_glob_sorts_large_decimal_filenames(self):
        names = ["10", "8", "008", "90000000000000000000", "100000000000000000000",
                 "+7", "90000000000000000000z"]
        siblings = [f"{i:02}x" for i in range(40)]
        for name in names + siblings:
            (self.cwd / name).touch()
        # Equal numeric keys retain the filename collation order. A non-digit
        # anywhere in a filename makes it an ordinary string.
        ascending = [names[i] for i in (2, 1, 0, 3, 4)] + sorted(names[5:] + siblings)
        script = ('for GLOBSORT in numeric -numeric; do printf "%s\\n" *; done; '
                  ': > 7; GLOBSORT=numeric; a=(*); echo "${a[0]}/${a[1]}"')
        result = self.command(TONARI, script)
        self.assertEqual((result.returncode, result.stdout.decode().splitlines(), result.stderr),
                         (0, ascending + ascending[::-1] + ["7/008"], b""))

    def test_glob_sort_order_after_directory_changes(self):
        for i in range(96):
            (self.cwd / f"{['A', 'é', '雪', '🌱'][i % 4]}-{i:03}.txt").touch()
        (self.cwd / "a b\nc.txt").touch()
        commands = r"""printf '%s\0' *.txt; printf '%s\0' *.txt
mv A-000.txt Z-000.txt
printf '%s\0' *.txt
mv Z-000.txt A-000.txt
: > another.txt
printf '%s\0' *.txt
rm another.txt
printf '%s\0' *.txt"""
        for locale in ["C", "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"]:
            self.env["LC_ALL"] = locale
            expected = self.command(BASH, commands)
            actual = self.command(TONARI, commands)
            self.assertEqual((expected.returncode, expected.stderr), (0, b""))
            self.assertEqual((actual.stdout, actual.stderr, actual.returncode), (expected.stdout, b"", 0))

        if sys.platform == "darwin":
            # Darwin collates these names equally. The tie-break compares unsigned bytes.
            sub = self.cwd / "ties"
            sub.mkdir()
            for name in ("🌱a", "a🌱"):
                (sub / name).touch()
            self.env["LC_ALL"] = "en_US.UTF-8"
            result = self.command(TONARI, "cd ties && printf '<%s>' *")
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, "<a🌱><🌱a>".encode(), b""))

    def test_nocaseglob_path_components_and_ignore(self):
        (self.cwd / "Sub").mkdir()
        (self.cwd / "bytes").mkdir()
        for name in ("A.ONE", "b.TWO", ".Hidden.ONE", "Ä.TXT", "雪.ONE", "🌱.ONE",
                     "Sub/K.TXT", "Sub/L*.TXT", "Sub/z.txt", "bytes/a🌱"):
            (self.cwd / name).touch()
        self.env.pop("LC_ALL")
        self.env.update(LC_COLLATE="C", LC_CTYPE="en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8")
        script = r"""shopt -s extglob nocaseglob
printf '<%s>\n' a.one *.one .h*.one ä.* s*/k*.txt s*/l\**.txt s*/[k-l].txt
printf '<%s>\n' @([a-b]|no).@(one|two) [[:upper:]].one [[:lower:]].one
printf '<%s>\n' s*/K.TXT s*/k.txt
GLOBIGNORE='s*/k.txt:*.txt'
printf '<%s>\n' s*/*.txt
GLOBIGNORE='s*'
set -- s*/*.txt; printf '<%s>\n' "$@"
unset GLOBIGNORE
shopt -u nocaseglob
shopt -s nocasematch
printf '<%s>\n' *.one
shopt -s nocaseglob
printf '<%s>\n' ?.one
LC_ALL=C
printf '<%s>\n' ä.* ?.one ???.one ????.one
shopt -u nocaseglob
shopt -s nullglob
set -- bytes/@(a|xy)*[!a]; printf '<%s>\n' "$#"
GLOBIGNORE='bytes/*[!a]'; set -- bytes/*; printf '<%s>\n' "$#"
"""
        literal = "Sub/k.txt" if (self.cwd / "Sub/k.txt").exists() else "s*/k.txt"
        names = ("a.one", "A.ONE", "雪.ONE", "🌱.ONE", ".Hidden.ONE", "Ä.TXT", "Sub/K.TXT",
                 "Sub/L*.TXT", "Sub/K.TXT", "A.ONE", "b.TWO", "A.ONE", "[[:lower:]].one",
                 "Sub/K.TXT", literal, "Sub/L*.TXT", "Sub/z.txt", "s*/*.txt", "*.one",
                 "A.ONE", "雪.ONE", "🌱.ONE", "ä.*", "A.ONE", "雪.ONE", "🌱.ONE", "1", "0")
        self.compare(script, 0, "".join(f"<{name}>\n" for name in names).encode(), minimum=5)

    def test_glob_multiple_directory_batches_and_symlink_types(self):
        group = self.cwd / "group"
        group.mkdir()
        stem = "x" * 165
        for i in range(260):
            (group / f"{stem}-{i:03}.txt").touch()
        (group / "sub").mkdir()
        (group / "sub" / "file.rs").touch()
        (group / "alias").symlink_to("sub")
        (group / "broken").symlink_to("gone")
        os.mkfifo(group / "fifo")
        self.compare('set -- group/*x*2*.txt; printf "%s\n" "$#"; '
                     'printf "<%s>" group/*/*.rs group/*/', 0,
                     b"98\n<group/alias/file.rs><group/sub/file.rs><group/alias/><group/sub/>")

    def test_glob_options_and_recursive_symlinks(self):
        for path in ["a/top.txt", "a/.hidden/inner.txt", "a/sub/leaf.txt", ".root.txt", "name.txt"]:
            dest = self.cwd / path
            dest.parent.mkdir(parents=True, exist_ok=True)
            dest.touch()
        (self.cwd / "alias").symlink_to("a")
        (self.cwd / "a/sub/back").symlink_to("..")
        self.compare('shopt -s nullglob; set -- missing*.txt "missing*.txt"; echo "$#:$1"; '
                     'shopt -s dotglob; printf "<%s>" *.txt; set -f; printf "<%s>" *.txt',
                     0, b"1:missing*.txt\n<.root.txt><name.txt><*.txt>")
        script = ('shopt -s globstar; printf "<%s>" **/**/leaf.txt alias/**/*.txt; '
                  'shopt -s dotglob; printf "<%s>" **/inner.txt; '
                  'shopt -u globstar; printf "<%s>" **/top.txt')
        expected = b"<a/sub/leaf.txt><alias/sub/back/top.txt><alias/sub/leaf.txt><alias/top.txt><a/.hidden/inner.txt><a/top.txt><alias/top.txt>"
        if self.command(BASH, 'shopt -s globstar').returncode == 0:
            self.compare(script, 0, expected)
        else:
            actual = self.command(TONARI, script)
            self.assertEqual((actual.returncode, actual.stdout, actual.stderr), (0, expected, b""))

    def test_substitution_printf_isolation(self):
        self.compare("""v=parent; old=$PWD
x=$(v=child; cd /; printf '%s' "$v"; exit 23); status=$?
[[ $old == "$PWD" ]] && printf '%s/%s/%s' "$x" "$v" "$status" """,
                     0, b"child/parent/23")
        self.compare(r'''n=parent; x=$(printf 'a%n%b\n' n 'b\n'); s=$?
printf '<%s>' "$x" "$n" "$s"
y=$(printf -v n inner); printf '<%s>' "$y" "$n"
printf() { echo overridden; }; z=$(printf '%s' hi); echo "$z"''',
                     0, b"<ab><parent><0><><parent>overridden\n")
        if self.command(BASH, '[[ -n $BASHPID ]]').returncode == 0:
            self.compare('x=$(printf "%s" "$BASHPID"); [[ -n $BASHPID ]] && [[ $x != "$BASHPID" ]]', 0)

    def test_captured_printf_preserves_trace_descriptor(self):
        for cmd in ('printf -v BASH_XTRACEFD %s 2', 'builtin printf -vref 2',
                    'command printf -- xx%n BASH_XTRACEFD', 'printf "$fmt" "$name"',
                    'printf -v output xx%n ref'):
            source = f"""exec 9>&1; BASH_XTRACEFD=9; declare -n ref=BASH_XTRACEFD
fmt=xx%n; name=BASH_XTRACEFD
x=$({cmd}); echo "alive:$?:$BASH_XTRACEFD" >&9"""
            self.compare(source, 0, b"alive:0:9\n")
        self.compare("""exec 9>&1
x=$(printf '%s%n' 123456789 BASH_XTRACEFD 12 BASH_XTRACEFD)
echo "alive:$x" >&9""", 0, b"alive:12345678912\n")
        self.compare("""exec 9>&1
x=$(printf -v BASH_XTRACEFD '000000002%n' BASH_XTRACEFD)
echo alive >&9""", 0, b"alive\n")

    def test_captured_printf_integer_target_keeps_trace_fd(self):
        self.compare("""exec 9>&1; BASH_XTRACEFD=9
x=$(printf -v RANDOM %s 'BASH_XTRACEFD=2'); echo alive >&9""", 0, b"alive\n")

    def test_captured_printf_expands_nested_warning_once(self):
        for args in (r"""-v IFS %s "$(echo -e '\0')" """, r"""'%s%n' "$(echo -e '\0')" IFS"""):
            for shell in (TONARI, BASH):
                run = self.command(shell, f'v=$(printf {args})')
                self.assertEqual((run.returncode, run.stdout), (0, b""))
                self.assertEqual(run.stderr.count(b"null byte"), 1, run.stderr)

    def test_captured_printf_uses_child_subscript_and_locale_state(self):
        self.compare("""x=$(printf -v 'a[BASH_SUBSHELL-1]' %s 42); echo "$?/${a-unset}" """,
                     0, b"0/unset\n")
        for name, call in (("LC_CTYPE", "printf %q é"), ("LC_NUMERIC", "printf %f 0")):
            for suffix in ("", "; :"):
                source = f"""unset LC_ALL; LANG=C.UTF-8; declare -n {name}='tmp[RANDOM]'
RANDOM=137; before=$RANDOM; RANDOM=137; x=$({call}{suffix}); [[ $before == "$RANDOM" ]]"""
                self.compare(source, 0, b"")

    def test_printf_nested_invalid_time_formats(self):
        for fmt, expected in (("%(" * 256 + "%(abc)T", "%(" * 256 + "abc"),
                              ("%(" * 256 + ")x" * 256 + "%(abc)T", "%(" * 256 + ")x" * 256 + "abc"),
                              ("%(" * 256 + "%(a(b)c)T%(tail)T", "%(" * 256 + "a(b)ctail")):
            for shell in (TONARI, BASH):
                run = self.command(shell, 'printf "$1" 0', 'shell', fmt)
                self.assertEqual((run.returncode, run.stdout), (0, expected.encode()))
                self.assertEqual(run.stderr.count(b"invalid time format"), 256)

    def test_captured_printf_associative_target_process_state(self):
        (self.cwd / "sub").mkdir()
        (self.cwd / "mark").touch()
        shells = (TONARI, BASH) if bash_version() >= (5, 3) else (TONARI,)
        source = """declare -A map; declare -n ref=map; umask 027
trap 'echo caught' USR1
change() { cd sub; umask 077; exec 9>fd; trap '' USR1; printf slot; }
target='ref[${ change; }]'
result=$(builtin printf -v ignored "-v$target" %s text)
printf '<%s:%s:%s>\\n' "$?" "$result" "${#map[@]}"
if test -f mark; then echo parent; fi
if test -f sub/fd; then echo file-created; fi
if { : >&9; } 2>/dev/null; then echo open; else echo closed; fi
umask; kill -USR1 "$$"; echo done"""
        expected = b"<0::0>\nparent\nfile-created\nclosed\n0027\ncaught\ndone\n"
        for shell in shells:
            with self.subTest(shell=shell):
                result = self.command(shell, source)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

        # A whole nameref target takes the stored-data path. An explicit
        # element through a nameref to the array takes the shell-syntax path.
        result = self.command(TONARI, """declare -A map
declare -n ref='map[${ cd sub; printf slot; }]'
result=$(printf -v ref %s text); printf '%s/' "$?"; test -f mark; echo "$?" """)
        self.assertEqual((result.returncode, result.stdout), (0, b"1/0\n"))
        self.assertIn(b"invalid indirect array subscript", result.stderr)

    def test_captured_printf_target_reports_parser_warnings_once_per_parse(self):
        source = """declare -A map; target='map[$(cat <<EOF)
body
EOF
]'; """
        # The harmless prefix forces the outer substitution to use a child.
        direct = self.command(TONARI, source + 'x=$(:; printf -v "$target" %s x); echo "$?:$x"')
        capture = self.command(TONARI, source + 'x=$(printf -v "$target" %s x); echo "$?:$x"')
        self.assertEqual((direct.returncode, direct.stdout), (0, b"0:\n"))
        self.assertIn(b"unterminated here-document", direct.stderr)
        self.assertEqual((capture.returncode, capture.stdout, capture.stderr),
                         (direct.returncode, direct.stdout, direct.stderr))

    def test_captured_printf_preserves_assignment_state(self):
        source = """hash -p /bin/echo unique
x=$(printf 'abc%n' PATH); echo "$?/$x"; hash -t unique
i=0; declare -ia a=(3 5); declare -n ref='a[i++]'
x=$(printf 'abc%n%s' ref data); echo "$?/$x/$i/${a[*]}"
x=$(printf -v 'a[i++]' %s 'i+=7'); echo "$?/$x/$i/${a[*]}"
declare -A map; x=$(printf -v 'map[$((i++))]' %s text); echo "$?/$x/$i/${#map[@]}"
set -o history; history -s first; history -s second; x=$(printf 'a%n' HISTSIZE); echo "$?/$x"; history"""
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                result = self.command(shell, source)
                expected = (b"0/abc\n/bin/echo\n0/abcdata/0/3 5\n0//0/3 5\n"
                            b"0//0/0\n0/a\n    1  first\n    2  second\n")
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_captured_printf_late_count_is_visible_to_a_subsequent_conversion(self):
        source = """unset LC_ALL; ctype=C; declare -n LC_ALL=ctype
before=$(printf '%q' é)
capture=$(printf 'A%n%q' ctype é)
child=$(:; printf 'A%n%q' ctype é)
[[ $capture == "$child" && $capture != A"$before" && $ctype == C ]]"""
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stderr), (0, b""))

    def test_inherited_trap_listing_and_restore(self):
        self.compare("""trap 'echo caught' USR1
save=$(trap -p USR1); printf '<%s>\\n' "$save"
( :; trap -p USR1; trap '' TERM; trap -p USR1 TERM )
trap - USR1; eval "$save"; trap -p USR1""", 0,
                     b"<trap -- 'echo caught' SIGUSR1>\ntrap -- 'echo caught' SIGUSR1\n"
                     b"trap -- '' SIGTERM\ntrap -- 'echo caught' SIGUSR1\n", minimum=5)

    def test_external_capture_and_environment(self):
        self.compare(r"""printf() { echo hidden; }; command() { echo shadow; }
echo "$(builtin printf '%s' real):$(command printf '%s' other)"
unset -f command
v=$(command /bin/sh -c 'echo out; echo silent >&2; exit 17' 2>/dev/null)
echo "$v:$?"
f() { builtin printf '\033x'; }; v=$(f); builtin printf '%s' "$v"
f() { builtin printf 'changed'; }; echo "$(f)"
""", 0, b"real:shadow\nout:17\n\x1bxchanged\n")
        self.env["INHERITED"] = "old"
        self.compare("""export V=outer; unset INHERITED
/bin/sh -c 'echo "$V:${INHERITED-absent}"'
V=temp /bin/sh -c 'echo "$V"'
f() { local V=inside; /bin/sh -c 'echo "$V"'; }; f
export V=changed; /bin/sh -c 'echo "$V"'
unset V; /bin/sh -c 'echo "${V-unset}"'""", 0, b"outer:absent\ntemp\ninside\nchanged\nunset\n")
        source = """x=$(/bin/sh -c 'cat; printf err >&2; exit 23'); s=$?
printf '%s:%s' "$s" "$x" """
        data = b"output" * 22000
        for shell in [BASH, TONARI]:
            with self.subTest(shell=shell):
                proc = subprocess.run([shell, "-c", source], input=data + b"\n\n",
                                      cwd=self.cwd, env=self.env, capture_output=True, timeout=5)
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"23:" + data, b"err"))

    def test_here_document_warnings_follow_the_selected_read(self):
        pair = ': "$(: <<A)" "$(: <<B)"\nfirst\nA\nsecond\nB\n'
        early = b"unterminated here-document"
        wanted = b"wanted"
        shells = (TONARI, BASH) if bash_version() >= (5, 2) else (TONARI,)
        cases = [
            ("function", "f(){\n" + pair + "}\nf\necho read\n", 0, [early, early]),
            ("one-line function", 'f(){ : "$(: <<A)"; }\nx\nA\nf\necho read\n', 0, [early]),
            ("syntax error", "if :; then\n" + pair + ")\nfi\n", 2, [early, early]),
            ("incomplete compound", "if :; then\n" + pair + ": <<END\n", 2, [early, early, wanted]),
            ("missing body", "x=$(: <<END)\n", 0, [early, wanted]),
            ("missing closer", "x=$(: <<END\nbody\n", 2, [wanted]),
            ("nested delimiter", "if :; then\n" + pair + "x=$(: <<END\nbody\nEND)\nfi\necho read\n",
             0, [early, early, wanted]),
        ]
        for label, source, status, warnings in cases:
            script = self.cwd / "script"
            script.write_text(source)
            for shell in shells:
                for mode in ("command", "file", "pipe", "syntax"):
                    with self.subTest(case=label, shell=shell, mode=mode):
                        args = {"command": ["-c", source], "file": [script],
                                "pipe": ["-s"], "syntax": ["-n", script]}[mode]
                        result = subprocess.run([shell, *args], cwd=self.cwd, env=self.env,
                                                input=source.encode() if mode == "pipe" else b"",
                                                capture_output=True, timeout=5)
                        output = b"read\n" if mode != "syntax" and source.endswith("echo read\n") else b""
                        self.assertEqual((result.returncode, result.stdout), (status, output), result.stderr)
                        lines = result.stderr.splitlines()
                        self.assertEqual(sum(b"warning:" in line for line in lines), len(warnings), lines)
                        for line, expected in zip(lines, warnings):
                            self.assertIn(expected, line)
                            if expected == wanted:
                                self.assertIn(b"END", line)
                        if status:
                            self.assertGreater(len(lines), len(warnings))
                        else:
                            self.assertEqual(len(lines), len(warnings))

        # A fresh eval gets a fresh read even when both reuse the same source.
        for shell in shells:
            result = self.command(shell, f"code={shlex.quote(pair)}\neval \"$code\"\neval \"$code\"\n")
            self.assertEqual((result.returncode, result.stdout, result.stderr.count(early)), (0, b"", 4))

    def test_substitution_collects_its_document_before_the_enclosing_command(self):
        # Both orders find a delimiter for each redirection. The two reads
        # distinguish which command received each physical body.
        source = """take() { IFS= read -r line; printf '%s' "$line"; }
join() { IFS= read -r line; printf '<%s><%s>\\n' "$line" "$1"; }
B() { :; }
tail() { :; }
join <<A "$(take <<B)"
first
B
second
A
tail
B
"""
        for shell in ((TONARI, BASH) if bash_version() >= (5, 2) else (TONARI,)):
            result = self.command(shell, source)
            self.assertEqual((result.returncode, result.stdout), (0, b"<second><first>\n"), result.stderr)
            self.assertEqual(result.stderr.count(b"warning:"), 1, result.stderr)

    def test_joined_alias_replaces_warnings_from_its_source_suffix(self):
        pair = ' "$(: <<A)" "$(: <<B)"\nfirst\nA\nsecond\nB\n'
        source = ("shopt -s expand_aliases\nalias plain=':'; alias sink=': >'; alias hide=': #'\n"
                  + "{ plain" + pair + "sink /dev/null" + pair + "sink /dev/null" + pair
                  + 'hide "$(: <<:)"\n:\n:\nsink /dev/null "$(sink /dev/null' + pair + ')"\n}\necho read\n')
        for shell in ((TONARI, BASH) if bash_version() >= (5, 2) else (TONARI,)):
            result = self.command(shell, source)
            self.assertEqual((result.returncode, result.stdout), (0, b"read\n"), result.stderr)
            self.assertEqual(result.stderr.count(b"warning:"), 8, result.stderr)

        for name, expected in (("hide", 0), ("sink /dev/null", 1)):
            source = ("shopt -s expand_aliases\nalias sink=': >'; alias hide=': #'\n"
                      + name + r" `echo \x <<END`" + "\necho read\n")
            for shell in ((TONARI, BASH) if bash_version() >= (5, 2) else (TONARI,)):
                result = self.command(shell, source)
                self.assertEqual((result.returncode, result.stdout), (0, b"read\n"), result.stderr)
                self.assertEqual(result.stderr.count(b"warning:"), expected, result.stderr)

    def test_printed_function_closes_unterminated_heredoc(self):
        # declare -f は入力末尾で終わった本文に終端語を補い、読み直しで後続行を吸い込まない。
        for definition, body in (("f() { cat <<EOF; echo done; }", b"done\n"),
                                 ("f() { cat <<EOF; }\nline", b"line\n"),
                                 ("f() { cat <<A; cat <<'B C'; }\na\nA\n$b", b"a\n$b\n")):
            self.compare(self.reread_function(definition), 0, b"after\ncall\n" + body)
        # 空の終端語は空行で閉じ、後続の定義を吸い込まない（$() は末尾の空行を落とすのでファイル経由）。
        self.compare("""eval $'f() { cat <<\\'\\'; }\\nabc' 2>/dev/null; g() { echo g; }
declare -f f g > def; unset -f f g; . ./def; f; g""", 0, b"abc\ng\n")
        # 行継続で終わる本文は補った終端語と連結しない（GNU Bash は読み直しで構文エラー）。
        # 改行のない末尾のバックスラッシュは本文のデータなので残す（改行なしの本文は書けないので改行は付く）。
        for definition, body in (("f() { cat <<EOF; }\nx\\", b"x\\\n"),
                                 ("f() { cat <<EOF; }\nx\\\n", b"x\n"),
                                 ("f() { cat <<'EOF'; }\nx\\", b"x\\\n")):
            with self.subTest(definition=definition):
                p = self.command(TONARI, self.reread_function(definition))
                self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"after\ncall\n" + body, b""))

    @staticmethod
    def reread_function(definition):
        return f"""eval {shlex.quote(definition)} 2>/dev/null
def=$(declare -f f)
eval "$def"$'\\necho after'
echo call; f"""

    def test_heredoc_closer_prefix_is_body_data(self):
        for delimiter, line in (("<<E", "E) middle"), ("<<'E'", 'E)"'), ("<<-E", "\tE) middle")):
            for quote in ("", '"'):
                body = "first\n" + line + "\nlast"
                source = f'x={quote}$(cat {delimiter}\n{body}\nE\n){quote}\nprintf "%s" "$x"'
                expected = body.replace("\t", "").encode()
                path = self.cwd / "here-script"
                path.write_text(source)
                for argv, data in ((["-c", source], b""), ([path], b""), (["-s"], source.encode())):
                    with self.subTest(delimiter=delimiter, line=line, quote=quote, mode=argv[0]):
                        p = subprocess.run([TONARI, *argv], cwd=self.cwd, env=self.env,
                                           input=data, capture_output=True, timeout=5)
                        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, expected, b""))

    def test_heredoc_marker_spelling_and_resume(self):
        cases = [
            ("-'\tEND'", "\tEND", b"$v"),
            ('"$(printf "x y")"', "$(printf x y)", b"$v"),
            ('P\'Q\'$(printf "x y")', "PQ$(printf x y)", b"$v"),
            ("<(printf END)", "<(printf END)", b"value"),
            ("$[1 + 2]", "$[1 + 2]", b"value"),
            ("`printf $'ok'`", "`printf $'ok'`", b"value"),
            ("<(printf $'ok')", "<(printf 'ok')", b"value"),
            ("""$(printf "${x:-$'ok'}")""", '$(printf "${x:-ok}")', b"value"),
            ("@(A|B)", "@(A|B)", b"value"),
            ("$(printf A\\\nB)", "$(printf AB)", b"value"),
        ]
        for header, marker, value in cases:
            operator = "<<" if header.startswith("-") else "<< "
            script = f"shopt -s extglob\nv=value\ncat {operator}{header}\n$v\n{marker}\nprintf after"
            self.compare(script, 0, value + b"\nafter", minimum=5)

        scripts = [
            ('x="$(cat <<EOF\nbody\nEOF)"\nprintf "<%s>" "$x"', b"<body>"),
            ("cat <<EOF\nlast\\", b"last\\"),
        ]
        for shell in self.shells_for(5):
            for source, expected in scripts:
                path = self.cwd / "here-script"
                path.write_text(source)
                for argv, data in ((["-c", source], b""), ([path], b""), (["-s"], source.encode())):
                    with self.subTest(shell=shell, source=source, mode=argv[0]):
                        result = subprocess.run([shell, *argv], cwd=self.cwd, env=self.env,
                                                input=data, capture_output=True, timeout=5)
                        output = expected
                        if shell == BASH and bash_version() == (5, 2) and source.endswith("\\"):
                            output = b"last\\\xff\n" if argv[0] == "-c" else b"last"
                        self.assertEqual((result.returncode, result.stdout), (0, output), result.stderr)
                        self.assertIn(b"warning:", result.stderr)
        # A body line with a delimiter prefix and ordinary text is still data.
        result = self.command(TONARI, 'x=$(cat <<END\nEND text)\nEND\n)\nprintf "<%s>" "$x"')
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"<END text)>", b""))

    def test_heredoc_expansion_runs_only_when_the_redirect_is_reached(self):
        script = """mark() { printf M >&2; printf word; }
f() { cat <<END
`mark`
END
}
false && cat <<END
`mark`
END
cat <<'END'
`mark`
END
cat <<FIRST <<SECOND
`mark`
FIRST
`mark`
SECOND
printf after
"""
        for shell in (BASH, TONARI):
            result = self.command(shell, script)
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, b"`mark`\nword\nafter", b"MM"))

    def test_heredoc_capture_order_and_pipeline_depth(self):
        self.compare('set -- apple; v=$(cat <<END\n$1\\$\nEND\n); printf "<%s>" "$v"',
                     0, b"<apple$>")
        script = 'set -u\n: <missing-tonari <<END\n$absent\nEND\nprintf "after:%s" "$?"'
        for shell in (BASH, TONARI):
            result = self.command(shell, script)
            self.assertEqual((result.returncode, result.stdout), (0, b"after:1"), result.stderr)
            self.assertIn(b"missing-tonari", result.stderr)
            self.assertNotIn(b"unbound", result.stderr)
        for body in ("$BASH_SUBSHELL", "${BASH_SUBSHELL:-}", "$BASH_SUBSHELL\\$"):
            suffix = b"$" if body.endswith("\\$") else b""
            script = f"f() {{ cat; }}; f <<E | cat\n{body}\nE\ncat <<E | cat\n{body}\nE\n"
            self.compare(script, 0, b"1" + suffix + b"\n0" + suffix + b"\n", minimum=5)

    def test_pipeline_redirects_and_assignment_observe_their_own_depth(self):
        for mode in ("", "set -o posix; "):
            self.compare(mode + 'v="$BASH_SUBSHELL" /bin/cat <<<"$BASH_SUBSHELL" | cat', 0, b"0\n", minimum=5)
            self.compare('f() { printf "%s/" "$v"; cat; }; ' + mode
                         + 'v="$BASH_SUBSHELL" f <<<"$BASH_SUBSHELL" | cat', 0, b"0/1\n", minimum=5)
            self.compare(mode + 'v=stage printf "%s/" "$BASH_SUBSHELL" 2>/dev/null | cat', 0, b"0/", minimum=5)

    def test_backquotes_read_the_selected_body_at_execution(self):
        self.compare('false && x=`if`; printf "after:%s" "$?"', 0, b"after:1")
        self.compare('v=set; printf "%s" "${v:-`if`}"', 0, b"set")
        self.compare('f() { x=`if`; }; printf ok', 0, b"ok")
        for shell in (BASH, TONARI):
            script = 'v=`printf A\nif`; printf "<%s>:%s" "$v" "$?"'
            result = self.command(shell, script)
            self.assertEqual((result.returncode, result.stdout), (0, b"<A>:2"), result.stderr)
            self.assertTrue(result.stderr)
        self.compare("shopt -s expand_aliases\nv=`alias q='printf yes'\nq`\nprintf %s \"$v\"",
                     0, b"yes")
        self.compare("v=`shopt -s extglob\ncase xx in +(x)) printf ok;; esac`\nprintf %s \"$v\"",
                     0, b"ok", minimum=5)
        for mode in ("", "set -o posix\n"):
            self.compare(mode + "shopt -s expand_aliases\nalias q='printf OLD%s'\n"
                         + 'f() { printf "<%s>" "`q \'<<\'`"; }\n'
                         + "alias q='printf NEW%s'\nf", 0, b"<NEW<<>", minimum=5)
        self.compare('printf "<%s>" "`\\\nprintf %s $LINENO`"\n'
                     'printf "<%s>" "` \\\nprintf %s $LINENO`"', 0, b"<1><3>", minimum=5)

    def test_backquote_alias_mutations_at_execution(self):
        self.compare(r"""shopt -s expand_aliases
alias hit='printf A'
f() { printf '<%s>\n' "`hit`"; }
f
BASH_ALIASES[hit]=$'shopt -s extglob\ncase x in +(x)) printf M;; esac'
f
(unalias -a; alias hit='printf S'; f)
f
alias hit='printf B'
f
unalias hit
alias hit='printf C'
f
""", 0, b"<A>\n<M>\n<S>\n<M>\n<B>\n<C>\n", minimum=5)

    def test_backquote_read_units_and_prompt_literals(self):
        for command, expected in (("printf A\\nprintf \"", b"<A>:2"),
                                  ("shopt -s extglob\\ncase x in +(x)) printf OK;; esac", b"<OK>:0")):
            script = ("shopt -s expand_aliases\nalias q=$'" + command
                      + "'\nv=`q`; printf '<%s>:%s' \"$v\" \"$?\"")
            for shell in self.shells_for(5):
                result = self.command(shell, script)
                self.assertEqual((result.returncode, result.stdout), (0, expected), result.stderr)
                self.assertEqual(bool(result.stderr), expected.endswith(b"2"))
        self.compare("printf ABC > 'x<<y'; v=`< 'x<<y'`; printf '<%s>' \"$v\"\n"
                     "v=`< 'x<<y'\n`; printf '<%s>' \"$v\"", 0, b"<ABC><ABC>", minimum=5)
        self.compare('cd /tmp; x=OK; p=\'start${x:-`if \\W`}end\'; printf "<%s>" "${p@P}"',
                     0, b"<startOKend>", minimum=5)
        for shell in self.shells_for(5):
            result = self.command(shell, "set -v\nv=`printf A\nprintf B`\nprintf '<%s>' \"$v\"")
            self.assertEqual((result.returncode, result.stdout), (0, b"<AB>"), result.stderr)
            self.assertEqual(result.stderr.count(b"printf A"), 1, result.stderr)

    def test_backquote_alias_chain_and_prompt_suffix(self):
        prefix = "shopt -s expand_aliases\nalias q=$'shopt -s extglob\\ncase x in +(x)) printf OK;; esac'\n"
        self.compare(prefix + "alias s=q\nv=`s`; printf '%s:%s' \"$v\" \"$?\"", 0, b"OK:0", minimum=5)
        self.compare(prefix + "alias s='q '\nv=`s`; printf '%s:%s' \"$v\" \"$?\"", 0, b"OK:0", minimum=5)
        self.compare("shopt -s expand_aliases\nalias q=$'printf A\\nprintf %s'; alias s='q '; alias token=Z\n"
                     "v=`s token`; printf '%s:%s' \"$v\" \"$?\"", 0, b"AZ:0", minimum=5)
        self.compare(prefix + "alias s=:\nv=`s; q`; printf '%s:%s' \"$v\" \"$?\"", 0, b"OK:0", minimum=5)
        self.compare("cd /tmp; shopt -s expand_aliases\nalias q=$'printf A\\nprintf %s'\n"
                     "p='`q \\W`'; printf '[%s]' \"${p@P}\"",
                     0, b"[Atmp]", minimum=5)

    def test_outer_heredoc_restores_input_for_later_aliases(self):
        for template in ('$(q; cat <<E)', '$(printf %s "$(q; cat <<E)")', '${ q; cat <<E; }'):
            source = ("shopt -s expand_aliases\nalias q='printf A'\nf(){ x=" + template
                      + "\nbody\nE\nprintf '[%s]' \"$x\"; }\nalias q='printf B'\nf; f; printf after")
            shells = (TONARI, BASH) if bash_version() >= (5, 2) and template.startswith("$(") else (TONARI,)
            for shell in shells:
                with self.subTest(template=template, shell=shell):
                    result = self.command(shell, source)
                    self.assertEqual((result.returncode, result.stdout, result.stderr.count(b"warning:")),
                                     (0, b"[Bbody][Bbody]after", 1), result.stderr)

    def test_lastpipe_uses_pipefail_at_pipeline_entry(self):
        self.compare('shopt -s lastpipe; set +o pipefail\n'
                     'false | set -o pipefail; printf "%s/<%s>\\n" "$?" "${PIPESTATUS[*]}"\n'
                     'false | set +o pipefail; printf "%s/<%s>\\n" "$?" "${PIPESTATUS[*]}"',
                     0, b"0/<1 0>\n1/<1 0>\n", minimum=5)

    def test_explicit_wait_runs_chld_before_publishing_result(self):
        for wait in ('wait "$s"', 'wait -n -p got "$s"'):
            with self.subTest(wait=wait):
                for fifo in ("slow", "fast"):
                    os.mkfifo(self.cwd / fifo)
                fds = [os.open(self.cwd / name, os.O_RDWR | os.O_NONBLOCK) for name in ("slow", "fast")]
                script = """calls=0; trap 'if ((++calls == 1)); then printf "release\\n" >slow; fi' CHLD
(read -r x <slow; exit 19) & s=$!
(read -r x <fast; exit 7) & f=$!
echo ready
""" + wait + '; printf "slow:%s/" "$?"; wait "$f"; printf "fast:%s" "$?"'
                try:
                    with subprocess.Popen([TONARI, "-c", script], stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                                          cwd=self.cwd, env=self.env, start_new_session=True) as proc:
                        try:
                            self.assertTrue(select.select([proc.stdout], [], [], 5)[0])
                            self.assertEqual(proc.stdout.readline(), b"ready\n")
                            os.write(fds[1], b"go\n")
                            out, err = proc.communicate(timeout=5)
                            self.assertEqual((proc.returncode, out, err), (0, b"slow:19/fast:7", b""))
                        finally:
                            if proc.poll() is None:
                                os.killpg(proc.pid, signal.SIGKILL)
                finally:
                    for fd in fds:
                        os.close(fd)
                    for name in ("slow", "fast"):
                        (self.cwd / name).unlink()
        self.compare(': <(/bin/sh -c "sleep .06; exit 7"); p=$!; trap : CHLD; '
                     'wait "$p"; printf %s "$?"', 0, b"7", minimum=5)

    def test_process_substitution_wait_visible_to_inner_and_outer_wait(self):
        def run_gated(shell, source):
            with subprocess.Popen([shell, "-c", source], cwd=self.cwd, env=self.env,
                                  stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as child:
                try:
                    self.assertTrue(select.select([child.stdout], [], [], 5)[0])
                    self.assertEqual(child.stdout.readline(), b"ready\n")
                    # Both children are gated, so this sleep state is the outer wait.
                    deadline = time.monotonic() + 5
                    while time.monotonic() < deadline:
                        if sys.platform.startswith("linux"):
                            stat = Path(f"/proc/{child.pid}/stat").read_bytes()
                            state = stat.rsplit(b")", 1)[1].split()[0]
                        else:
                            state = subprocess.check_output(["ps", "-o", "state=", "-p", str(child.pid)])
                        if state.lstrip().startswith(b"S"):
                            break
                        time.sleep(.002)
                    else:
                        self.fail("shell did not enter wait")
                    out, err = child.communicate(b"go\n", timeout=5)
                finally:
                    if child.poll() is None:
                        child.kill()
                return child.returncode, out, err

        gate = self.cwd / "release"
        for wait in ('wait "$p"', 'wait -n -p got "$p"'):
            with self.subTest(wait=wait):
                shells = (TONARI, BASH) if bash_version() >= (5, 3) or wait == 'wait "$p"' and bash_version() >= (5, 0) else (TONARI,)
                source = ("exec 3<&0\n"
                          ": <(IFS= read -r line <&3; exit 7); p=$!\n"
                          "trap 'wait \"$p\"; printf T%s \"$?\"' CHLD\n"
                          "printf 'ready\\n'\n"
                          + wait + "; printf W%s \"$?\"")
                for shell in shells:
                    self.assertEqual(run_gated(shell, source), (0, b"T7W7", b""))
                source = ("exec 3<&0\n"
                          "(IFS= read -r line <&3; exit 7) & f=$!\n"
                          ": <(IFS= read -r line <release; exit 42); p=$!\n"
                          "calls=0\n"
                          "trap 'if ((++calls == 1)); then printf \"go\\n\" >release; fi' CHLD\n"
                          "printf 'ready\\n'\n"
                          + wait + "; printf %s \"$?\"")
                for shell in shells:
                    gate.unlink(missing_ok=True)
                    os.mkfifo(gate)
                    with os.fdopen(os.open(gate, os.O_RDWR), "rb"):
                        self.assertEqual(run_gated(shell, source), (0, b"42", b""))

        # The slow process can exit only after the fast job triggers CHLD.
        source = """exec 3<&0
(IFS= read -r line <&3; exit 3) & fast=$!
: <(IFS= read -r line <release; exit 42); slow=$!
trap 'printf "go\\n" >release; wait "$slow"; printf T%s "$?"' CHLD
printf 'ready\\n'
wait -n -p got; r=$?; [[ $got = "$fast" ]]; printf 'W%s/isfast%s' "$r" "$?" """
        for shell in ((TONARI, BASH) if bash_version() >= (5, 1) else (TONARI,)):
            gate.unlink(missing_ok=True)
            os.mkfifo(gate)
            with self.subTest(shell=shell), os.fdopen(os.open(gate, os.O_RDWR), "rb"):
                # Bash 5.2 can drop an already finished job from wait -n.
                rc, out, err = run_gated(shell, source)
                self.assertEqual((rc, out), (0, b"T42W3/isfast0"), err)
                if shell == BASH and err:
                    self.assertRegex(err, rb"^[^\n]+warning: run_pending_traps: bad value in trap_list\[\d+\]: 0x[0-9a-f]+\n$")
                else:
                    self.assertEqual(err, b"")

    def test_selected_process_substitution_status_lifetime(self):
        for mode in ("", "set -o posix; "):
            for first in ('wait "$p"', 'wait -n -p got "$p"'):
                with self.subTest(mode=mode, first=first):
                    script = (mode + ': <(sleep .04; exit 7); p=$!; ' + first
                              + '; printf "%s/" "$?"; wait "$p" 2>/dev/null; printf "%s/" "$?"; '
                              + 'wait -n -p got "$p" 2>/dev/null; printf "%s" "$?"')
                    for shell in ((TONARI, BASH) if bash_version() >= (5, 3) else (TONARI,)):
                        result = self.command(shell, script)
                        self.assertEqual((result.returncode, result.stdout, result.stderr),
                                         (0, b"7/127/127" if mode else b"7/7/7", b""))

        for wait in ('wait "$p"', 'wait -n -p got "$p"'):
            source = ("set -o posix; : <(sleep .06; exit 7); p=$!; "
                      "trap 'wait \"$p\"; printf T%s \"$?\"' CHLD; "
                      + wait + '; printf W%s "$?"; wait "$p" 2>/dev/null; printf R%s "$?"')
            for shell in ((TONARI, BASH) if bash_version() >= (5, 3) else (TONARI,)):
                result = self.command(shell, source)
                expected = f"T7W{128 + signal.SIGCHLD}R127".encode()
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

        script = ('set -o posix; : <(sleep .03; exit 7); p=$!; sleep .12; '
                  'wait -n -p got; r=$?; [[ $got == "$p" ]]; printf "%s/%s/" "$r" "$?"; '
                  'wait -n -p got; printf "%s" "$?"')
        for shell in ((TONARI, BASH) if bash_version() >= (5, 3) else (TONARI,)):
            result = self.command(shell, script)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"7/0/127", b""))

    def test_heredoc_and_file_substitution(self):
        self.compare("v='two words'; cat <<EOF\n$v $(printf three)\nEOF\n"
                     "cat <<-'END'\n\t$v and `false`\n\tEND\n"
                     'cat <<< "$v" | cat', 0, b"two words three\n$v and `false`\ntwo words\n")
        self.compare("cat <<ONE <<'TWO'\nfirst\nONE\nsecond\nTWO\n", 0, b"second\n")
        self.compare('p="space name"; printf "data\\n\\n" > "$p"; x=$(<"$p"); '
                     'printf "<%s>:%s" "$x" "$?"', 0, b"<data>:0")
        for shell in [TONARI, BASH]:
            proc = self.command(shell, "x=$(<absent); printf '<%s>:%s' \"$x\" \"$?\"")
            self.assertEqual((proc.returncode, proc.stdout), (0, b"<>:1"))
            self.assertTrue(proc.stderr)
            document = b"xx\n" * 40000
            proc = subprocess.run([shell], input=b"cat <<'EOF'\n" + document + b"EOF\n",
                                  capture_output=True, cwd=self.cwd, env=self.env, timeout=8)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, document, b""))

    def test_medium_here_inputs_preserve_every_byte_and_record_boundary(self):
        for size in (511, 512, 4095, 4096, 8193, 65535, 65536, 65537):
            data = b"0" * size + b"\n"
            script = f"printf -v text '%0*d' {size} 0\n"
            self.compare(script + 'cat <<EOF > out\n$text\nEOF\ncat out', 0, data)
            self.compare(script + 'v=$(cat <<<"$text"); printf "%s" "$v"', 0, data[:-1])
        # The known delimiter is beyond the 4 KiB read buffer. Escapes and a
        # later reader sharing the group input must still see the correct bytes.
        self.compare('printf -v a "%10000s" x; IFS= read -r -d : v <<< "$a:tail"; '
                     '[[ $v == "$a" ]] && echo ok', 0, b"ok\n")
        self.compare(r"""printf -v a '%6000s' x; v="$a"'\:t:tail'
{ IFS= read -d : x; [[ $x == "$a:t" ]] && cat; } <<<"$v" """, 0, b"tail\n")

    def test_counted_read_preserves_pipe_input_for_the_next_reader(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        text = "a" * 8191 + "雪🍵" + "b" * 917
        tail = b"\nrest\x00tail"
        for value, raw in [(text, text.encode()), ("🍵雪", b"\x00" + "🍵".encode() + b"\x00" + "雪".encode()),
                           ("", b"")]:
            (self.cwd / "data").write_bytes(raw + tail)
            group = f'{{ IFS= read -r -N {len(value)} value; printf "%s|%s" "$?" "$value"; /bin/cat; }}'
            for code in (f"/bin/cat data | {group}", f"{group} <data"):
                self.compare(code, 0, b"0|" + value.encode() + tail)

    def test_literal_file_capture_and_compound_redirect(self):
        (self.cwd / "data").write_bytes("雪\n🍵\n\n".encode())
        self.compare('v=$(<data); printf "<%s>:%s" "$v" "$?"', 0, "<雪\n🍵>:0".encode())
        self.compare('v=$({ printf group; } < data); printf "%s:%s" "$v" "$?"', 0, b"group:0")
        (self.cwd / "empty").touch()
        self.compare('v=$(<empty); echo "[$v]:$?"', 0, b"[]:0\n")
        (self.cwd / "nul").write_bytes(b"abc\0def\n\n")
        for shell in (BASH, TONARI):
            result = self.command(shell, 'v=$(<nul); printf "<%s>:%s" "$v" "$?"')
            self.assertEqual((result.returncode, result.stdout), (0, b"<abcdef>:0"))

    def test_literal_file_capture_reads_to_eof(self):
        # Preserve multibyte text after a long ASCII prefix and trim trailing newlines.
        value = b'x' * (8 * 1024 * 1024 - 1) + "🍵\nlast".encode()
        (self.cwd / "input").write_bytes(value + b"\n\n")
        os.mkfifo(self.cwd / "feed")
        # The large write cannot finish until the reader has opened the FIFO and drained data.
        for capture in ('v=$(<input)', '/bin/cat input >feed & writer=$!; v=$(<feed) && wait "$writer"'):
            for shell in (BASH, TONARI):
                with self.subTest(shell=shell, capture=capture):
                    result = subprocess.run([shell, "-c", capture + ' && printf %s "$v" >out'],
                                            cwd=self.cwd, env=self.env, capture_output=True, timeout=30)
                    self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"", b""))
                    self.assertEqual((self.cwd / "out").read_bytes(), value)
                    (self.cwd / "out").unlink()
        # Tonari also handles the writer exiting immediately while the reader opens the FIFO.
        result = self.command(TONARI, 'printf "from fifo\\n" >feed & v=$(<feed); rc=$?; wait; printf "%s:%s" "$v" "$rc"')
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"from fifo:0", b""))
        if sys.platform.startswith("linux"):
            self.compare('v=$(</proc/sys/kernel/ostype); printf "%s:%s" "$v" "$?"', 0, b"Linux:0")
            (self.cwd / "self-stat").symlink_to("/proc/self/stat")
            self.compare('v=$(<self-stat); test "${v%% *}" = "$$"', 0)

    def test_shell_read_printf_and_lookup(self):
        self.compare("IFS=: read -r a b <<< 'x:y:z'; printf -v out '<%s><%s>' \"$a\" \"$b\"; "
                     "printf '%s\\n%b' \"$out\" 'a\\0101'",
                     0, b"<x><y:z>\naA")
        self.compare("printf x | echo \"$(cat)\"", 0, b"x\n")
        self.compare("f() { echo fn; }; type -t f; command -v f; "
                     "type -t printf; builtin printf '%s' ok",
                     0, b"function\nf\nbuiltin\nok")

    def test_alias_and_nested_function_status(self):
        self.compare("""shopt -s expand_aliases
alias say='printf "%s"'
function outer { local x=inner; inner() { say "$x:$1"; return 17; }; inner "$1"; }
unalias say
set -- before; x=outer; outer "two words"; printf ':%s:%s:%s' "$?" "$1" "$x" """,
                     0, b"inner:two words:17:before:outer")
        self.compare("shopt -s expand_aliases\nalias a='b'; alias b='printf ok'\na", 0, b"ok")

    def test_kill_option_boundaries_and_partial_delivery(self):
        self.compare("""trap 'echo wrong' USR1; trap 'echo delivered' USR2
kill -s USR1 -sUSR2 -- "$BASHPID"; echo "send=$?"
kill -0 bad "$BASHPID" 2>/dev/null; echo "partial=$?"
kill -0 "$BASHPID" %nosuchjob 2>/dev/null; echo "partial=$?"
kill -0 bad 2>/dev/null; echo "none=$?"
kill -l -- TERM; kill -L -s HUP INT
set -o posix; kill -l SIGTERM 2>/dev/null; echo "prefix=$?" """,
                     0, b"delivered\nsend=0\npartial=0\npartial=0\nnone=1\n15\n2\nprefix=1\n", minimum=5)
        # In POSIX mode an invalid target is a failure even if another PID exists.
        p = self.command(TONARI, 'set -o posix; kill -0 "$BASHPID" bad')
        self.assertEqual((p.returncode, p.stdout), (1, b""))
        self.assertIn(b"bad", p.stderr)

    def test_exit_cleanup_keeps_the_terminating_signal_in_a_function(self):
        for shell in self.shells_for(5):
            for sig in (signal.SIGTERM, signal.SIGVTALRM, signal.SIGXCPU, signal.SIGXFSZ):
                with self.subTest(shell=shell, sig=sig):
                    script = """trap 'echo "cleanup:$v"; exit 17' EXIT
f(){ local v=local; kill -s "$1" "$BASHPID"; echo bad; }; f "$1"; echo bad"""
                    p = self.command(shell, script, "sh", sig.name[3:])
                    self.assertEqual((p.returncode, p.stdout, p.stderr), (-sig, b"cleanup:local\n", b""))
        self.compare("trap 'exit 17' EXIT; f(){ exit 3; }; f", 17)

    def test_chld_keeps_passively_reaped_siblings(self):
        os.mkfifo(self.cwd / 'gate')
        for launch in ('(IFS= read -r x <gate; exit 19) &', ': <(IFS= read -r x <gate; exit 19);'):
            with self.subTest(launch=launch):
                # The sibling becomes waitable only after the first callback
                # starts. Its saved status must outlive passive collection.
                source = launch + r''' p=$!
n=0
trap 'if (( ++n == 1 )); then printf "go\n" >gate; while kill -0 "$p" 2>/dev/null; do :; done; /usr/bin/true; fi' CHLD
/usr/bin/true
wait "$p"; printf '%s/%s\n' "$n" "$?"'''
                result = self.command(TONARI, source)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"2/19\n", b""))

    def test_chld_wait_collects_unrelated_siblings(self):
        os.mkfifo(self.cwd / "gate")
        os.mkfifo(self.cwd / "member")
        targets = (("({body}) & q=$!;", ""), (": <({body}); q=$!;", ""),
                   ('(echo "$BASHPID" >member; {body}) | /bin/cat & last=$!; read -r q <member;',
                    'wait "$last";'))
        for sibling in ("(read -r x <gate; exit 19) &", ": <(read -r x <gate; exit 19);"):
            for target, finish in targets:
                with self.subTest(sibling=sibling, target=target):
                    # The handler's child cannot exit until the shell reaps
                    # the independent sibling while waiting for this child.
                    body = '/bin/sleep .03; echo go >gate; while kill -0 "$p" 2>/dev/null; do :; done; exit 27'
                    source = (sibling + ' p=$!; n=0; h(){ if ((++n == 1)); then '
                              + target.format(body=body) + ' wait "$q"; own=$?; ' + finish + ' fi; }; '
                              + 'trap h CHLD; /usr/bin/true; wait "$p"; echo "$n/$own/$?"')
                    result = self.command(TONARI, source)
                    self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"2/27/19\n", b""))

    def test_chld_bare_wait_selects_jobs_and_last_substitution(self):
        os.mkfifo(self.cwd / "gate")
        for sibling, check, expected in ((": <(read -r x <gate; exit 19); p=$!;", "wait", b"2/0/19"),
                                  ("(read -r x <gate; exit 19) & p=$!; disown;", "kill -0", b"2/0/1"),
                                  ("(read -r x <gate; exit 19) & p=$!;", "wait", b"1/0/19")):
            for target in ("({body}) &", ": <({body});"):
                with self.subTest(sibling=sibling, target=target):
                    body = '/bin/sleep .03; echo go >gate; while kill -0 "$p" 2>/dev/null; do :; done; exit 27'
                    source = (sibling + ' n=0; h(){ if ((++n == 1)); then ' + target.format(body=body)
                              + ' wait; own=$?; fi; }; trap h CHLD; /usr/bin/true; '
                              + check + ' "$p" 2>/dev/null; printf "%s/%s/%s" "$n" "$own" "$?"')
                    result = self.command(TONARI, source)
                    self.assertEqual((result.returncode, result.stdout, result.stderr), (0, expected, b""))

    def test_chld_ignores_children_started_by_its_own_action(self):
        for action in ("/bin/cat <(printf x) >/dev/null",
                       "(exit 0) & p=$!; while kill -0 \"$p\" 2>/dev/null; do :; done; wait \"$p\""):
            with self.subTest(action=action):
                source = "n=0; h(){ if ((++n < 4)); then " + action + "; fi; }; trap h CHLD; /usr/bin/true; echo $n"
                self.compare(source, 0, b"1\n", minimum=5)

    def test_chld_action_drains_the_reaped_pipeline(self):
        self.compare("""trap 'echo "$?:${PIPESTATUS[*]}"; trap - CHLD; false' CHLD
(exit 8) | (exit 3) | (exit 7)
echo "after:$?:${PIPESTATUS[*]}"; (exit 9); echo next:$?""", 0,
                     b"7:8 3 7\n1:1\n1:1\nafter:7:8 3 7\nnext:9\n", minimum=5)

    def test_separate_same_signal_deliveries_inside_a_trap(self):
        self.compare("""n=0
trap '((++n)); echo "enter:$n"; if ((n==1)); then kill -USR1 "$BASHPID"; kill -USR1 "$BASHPID"; fi; echo "leave:$n"' USR1
kill -USR1 "$BASHPID"; echo "after:$n" """, 0,
                     b"enter:1\nenter:2\nleave:2\nenter:3\nleave:3\nleave:3\nafter:3\n", minimum=5)

    def test_command_substitution_distinguishes_sigint_from_exit_130(self):
        self.compare('printf "[%s]" "$(printf p; exit 130)"; echo tail', 0, b"[p]tail\n")
        for form in ('$(printf p; kill -INT "$BASHPID")', '`printf p; kill -INT "$BASHPID"`'):
            for shell in self.shells_for(5):
                with self.subTest(shell=shell, form=form):
                    p = self.command(shell, f'printf "[%s]" "{form}"; echo tail')
                    self.assertEqual((p.returncode, p.stdout, p.stderr), (-signal.SIGINT, b"", b""))
            self.compare(f"""trap 'echo trap:$?' INT; v={form}; echo "after:$?:$v" """,
                         0, b"trap:130\nafter:130:p\n", minimum=5)
        for shell in self.shells_for(5):
            with self.subTest(shell=shell, mode="posix"):
                result = self.command(shell, 'set -o posix; v=$(kill -INT "$BASHPID"); echo "after:$?"')
                expected = (-signal.SIGINT, b"") if shell == BASH and self.bash_before_53() else (0, b"after:130\n")
                self.assertEqual((result.returncode, result.stdout, result.stderr), (*expected, b""))

    def test_capture_propagates_only_the_substitution_process_signal(self):
        command = "/bin/sh -c 'kill -INT $$'"
        for body in [command + " </dev/null", ":; " + command + " 2>/dev/null",
                     "echo row | " + command, "/usr/bin/true | " + command]:
            self.compare(f'x=$({body}); echo "next:$?"', 0, b"next:130\n", minimum=5)
        for sh in self.shells_for(5):
            assigned = b"part" if sh == BASH and self.bash_before_53() else b"orig"
            for script, value in [('x=$(printf part; kill -INT "$BASHPID")', assigned),
                                  ('printf invoked "$(kill -INT "$BASHPID")"', b"orig")]:
                with self.subTest(shell=sh, script=script):
                    p = self.command(sh, """x=orig; trap 'echo "$?:$x"' EXIT; """ + script)
                    self.assertEqual((p.returncode, p.stdout, p.stderr), (-signal.SIGINT, b"130:" + value + b"\n", b""))

    def test_reinstalled_chld_and_deferred_terminal_resize(self):
        p = self.command(TONARI, """h(){ echo first; trap 'echo new' CHLD; /usr/bin/true; }
trap h CHLD; /usr/bin/true; echo end""")
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"first\nnew\nend\n", b""))
        p = self.command(TONARI, """n=0; h(){ ((++n)); if ((n==1)); then
kill -WINCH "$BASHPID"; echo "inside:$n"; fi; }
trap h WINCH; kill -WINCH "$BASHPID"; echo "after:$n" """)
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"inside:1\nafter:2\n", b""))

    def test_abandoned_assignment_skips_following_substitutions(self):
        for sh in self.shells_for(5):
            fd = self.terminal_session(shell=sh)
            cases = [
                ('x=$(printf a; kill -INT "$BASHPID") y=$(echo bad >marker)', b"a"),
                ('x=$(printf a; kill -INT "$BASHPID")$(echo bad >marker)', b"orig"),
                ('x=$(printf a; kill -INT "$BASHPID") y=<(echo bad >marker)', b"a"),
                ('x=$(printf a; kill -INT "$BASHPID") y=>(echo bad >marker)', b"a"),
            ]
            if sh == TONARI or bash_version() >= (5, 3):
                for capture in ('${ echo bad >marker; }', '${| echo bad >marker; REPLY=b; }'):
                    cases.append(('x=$(printf a; kill -INT "$BASHPID") y=' + capture, b"a"))
            for command, value in cases:
                with self.subTest(shell=sh, command=command):
                    os.write(fd, ('x=orig; y=orig; ' + command + '; echo bad >tail\n').encode())
                    self.read_until(fd, PROMPT)
                    os.write(fd, b'echo "next:$?:$x:$y"\n')
                    self.assertIn(b"next:130:" + value + b":orig\r\n", self.read_until(fd, PROMPT))
                    self.assertFalse((self.cwd / "marker").exists())
                    self.assertFalse((self.cwd / "tail").exists())

    def test_terminal_interrupt_while_expanding_a_command_or_waiting_without_monitor(self):
        child = "/bin/sh -c 'echo run\"\"READY >&2; exec sleep 3'"
        for shell in self.shells_for(5):
            fd = self.terminal_session(shell=shell)
            for command, value in (
                ("v=old; printf 'badOUTPUT' \"$(printf prefix; " + child + ")\" >side", b"old"),
                ("v=old; v=$(printf prefix; " + child + ")", b"prefix"),
                ("set +m; " + child, b"prefix"),
            ):
                with self.subTest(shell=shell, command=command):
                    os.write(fd, (command + "; printf 'badTAIL' >tail\n").encode())
                    self.read_until(fd, b"runREADY\r\n")
                    os.write(fd, b"\x03")
                    self.read_until(fd, PROMPT)
                    os.write(fd, b'echo "next:$?:${PIPESTATUS[*]}:$v"\n')
                    self.assertIn(b"next:130:130:" + value + b"\r\n", self.read_until(fd, PROMPT))
                    self.assertFalse((self.cwd / "side").exists())
                    self.assertFalse((self.cwd / "tail").exists())
            os.write(fd, b"""set +m; /bin/sh -c 'trap "exit 0" INT; echo run""READY; sleep 3'; echo read''READY; read v; echo "value=$v"\n""")
            self.read_until(fd, b"runREADY\r\n")
            os.write(fd, b"\x03")
            self.read_until(fd, b"readREADY\r\n")
            os.write(fd, b"next input\n")
            self.assertIn(b"value=next input\r\n", self.read_until(fd, PROMPT))

    def test_terminal_sigpipe_does_not_hide_an_interrupted_pipeline_stage(self):
        # The last stage announces readiness after EOF from the first stage.
        # Explicit SIG_DFL also models a terminal launched by a process ignoring PIPE.
        first = """python3 -c 'import os,signal; signal.signal(13,signal.SIG_DFL); os.kill(os.getpid(),13)'"""
        fd = self.terminal_session()
        os.write(fd, (first + " | { cat; echo run''READY >&2; exec sleep 3; }; echo bad''TAIL\n").encode())
        self.read_until(fd, b"runREADY\r\n")
        os.write(fd, b"\x03")
        self.assertNotIn(b"badTAIL", self.read_until(fd, PROMPT))
        os.write(fd, b'echo "next:$?:${PIPESTATUS[*]}"\n')
        self.assertIn(b"next:130:130\r\n", self.read_until(fd, PROMPT))

    def test_exit_and_signal_traps(self):
        self.compare("""trap 'printf "exit:%s" "$?"' EXIT; /bin/sh -c 'exit 17'""", 17, b"exit:17")
        self.compare("trap 'exit 42' EXIT; exit 17", 42)
        self.compare("trap 'false; exit' EXIT; exit 17", 17)
        for shell in (BASH, TONARI):
            proc = self.command(shell, "trap 'printf cleanup' EXIT; kill -TERM $$; echo unreachable")
            self.assertEqual((proc.returncode, proc.stdout), (-signal.SIGTERM, b"cleanup"))
        self.compare("""trap 'printf "outer:%s" "$?"' EXIT
(trap 'printf "inner:%s/" "$?"' EXIT; exit 7); exit 2""", 2, b"inner:7/outer:2")
        self.compare("""f() { printf 'trap:%s:%s/' "$?" "$x"; seen=yes; }
trap f USR1; trap '' USR2; kill -USR2 "$$"
g() { local x=local; kill -USR1 "$$"; }; g
trap - USR1; printf '%s' "$seen" """, 0, b"trap:0:local/yes")
        self.compare("""trap '' PIPE; /bin/sh -c 'kill -PIPE $$; printf ok'; trap - PIPE""", 0, b"ok")
        self.compare("""trap 'printf done' EXIT; exec /bin/sh -c 'printf replaced; exit 9'""", 9, b"replaced")
        for shell in (BASH, TONARI):
            proc = self.command(shell, "trap : USR1; trap - USR1; kill -USR1 $$; echo unreachable")
            self.assertEqual((proc.returncode, proc.stdout), (-signal.SIGUSR1, b""))

    def test_interrupted_wait_keeps_child_status(self):
        source = """trap 'printf "trap:%s/" "$?"' USR1
p=$$; (sleep 0.05; kill -USR1 "$p"; sleep 0.05; exit 23) & child=$!
wait "$child"; printf "wait:%s/" "$?"
wait "$child"; printf "done:%s" "$?" """
        code = 128 + signal.SIGUSR1
        self.compare(source, 0, f"trap:{code}/wait:{code}/done:23".encode())

    def test_pipeline_and_background_status(self):
        self.compare("""set -o pipefail
/bin/sh -c 'exit 7' | /bin/sh -c 'exit 19' | true; printf '<%s>' "$?" "${PIPESTATUS[@]}"
! false | true; printf '<%s>' "$?" "${PIPESTATUS[@]}"
/bin/sh -c 'exit 4' | true & p=$!; printf '<%s>' "$?"; wait "$p"; printf '<%s>' "$?" """,
                     0, b"<19><7><19><0><0><1><0><0><4>")
        # Bash 5.x carries the enclosing pipe into this background command.
        source = 'printf foo | { cat & wait; printf ok; }'
        self.assertEqual(self.command(TONARI, source).stdout, b"foook")
        if int(self.command(BASH, 'echo "${BASH_VERSINFO[0]}"').stdout) >= 5:
            self.compare(source, 0, b"foook")
        self.compare('sleep 3 & p=$!; kill -TERM %1; wait "$p" 2>/dev/null; printf %s "$?"', 0, b"143")
        self.compare('(exit 23) & p=$!; sleep 0.02; jobs >/dev/null; wait "$p"; printf %s "$?"',
                     0, b"23")
        # Bash 3.2 consumes the saved status on a second wait by PID.
        if int(self.command(BASH, 'echo "${BASH_VERSINFO[0]}"').stdout) >= 5:
            self.compare('(exit 23) & p=$!; wait "$p"; wait "$p"; printf %s "$?"', 0, b"23")
        for shell in (BASH, TONARI):
            proc = self.command(shell, """/bin/sh -c 'kill -TERM $$'; printf %s "$?" """)
            self.assertEqual((proc.returncode, proc.stdout), (0, b"143"))

    def test_braces_keep_quoting_order_and_side_effects(self):
        self.compare(r"""printf '[%s]\n' pre{a,{b,c}}{1,2} {,} end '{x,y}' z\{a,b\}
printf '<%s>\n' {03..-1..2} {d..a..2} {1.."3"} {word}
i=0; printf '(%s)' {x,y}$((++i)); echo ":$i"
x='{a,b}'; printf '%s/' "$x" $x
set +B; echo {q,r}; set -o braceexpand; echo {q,r}""", 0,
                     b"[prea1]\n[prea2]\n[preb1]\n[preb2]\n[prec1]\n[prec2]\n[end]\n"
                     b"[{x,y}]\n[z{a,b}]\n<03>\n<01>\n<-1>\n<d>\n<b>\n<{1..3}>\n<{word}>\n"
                     b"(x1)(y2):2\n{a,b}/{a,b}/{q,r}\nq r\n", minimum=4)
        self.compare("""touch a.rs b.rs c.txt; printf '[%s]' {a*,*.txt}; echo
a=pre{x,y}; echo "$a"; arr=(foo{1,2} {04..06}); printf '%s/' "${arr[@]}" """,
                     0, b"[a.rs][c.txt]\npre{x,y}\nfoo1/foo2/04/05/06/", minimum=4)

    def test_braces_can_extend_an_unquoted_parameter_name(self):
        self.compare(r"""v=base; vx=X; vy=Y; vxz=XZ; v1=one; v2=two
printf '<%s>' $v{x,y} "${v}"{x,y} ${v}{x,y} $v{x,'y'} $v{1..2}; echo
printf '[%s]' {$v,q}x $v{x,y}z; echo
set +B; echo $v{x,y}""", 0, b"<X><Y><basex><basey><basex><basey><X><basey><one><two>\n"
                     b"[X][qx][XZ]\nbase{x,y}\n")

    def test_matched_empty_case_arm_and_last_command_status(self):
        self.compare("""v=key
case "$v" in key) false ;;& key) ;; esac; echo "$?"
case "$v" in key) false ;& never) ;; esac; echo "$?"
case "$v" in key) false ;;& never) ;; esac; echo "$?"
case "$v" in key) false ;& never) ;& other) echo "$?";; esac
n=0; p='x*'
case "$v" in a|b|$p|"$((++n))"|key|"$((++n))") echo "$n";; esac""",
                     0, b"0\n0\n1\n1\n1\n", minimum=4)

    def test_case_fallthrough_and_retest(self):
        version = self.command(BASH, 'echo "${BASH_VERSINFO[0]}"')
        if int(version.stdout) < 4:
            self.skipTest("case fallthrough requires Bash 4")
        self.compare("""case x in
x) printf first ;& "$(echo bad >&2)") printf ':next'; false ;;&
y) printf wrong ;; x) printf ':retest:%s' "$?";; esac
case z in z) false ;;& a) :;; esac; printf '/%s' "$?" """,
                     0, b"first:next:retest:1/1")

    def test_clobber_readwrite_and_descriptor_moves(self):
        script = """echo first >file; set -C
echo lost 2>/dev/null >file; echo "blocked:$?"; cat file
echo allowed >|file; cat file; : >/dev/null; echo "device:$?"
exec 3<>file; IFS= read -ru3 line; echo "read:$line"; printf 'more' >&3; exec 3>&-
exec 6<file; exec 7<&6-; read -ru7 line; printf 'moved:%s' "$line"
exec 8>|output; printf out 9>&8- >&9; { printf ok >&8; } 2>/dev/null; echo "/$?"; cat output"""
        for shell in self.shells_for():
            result = self.command(shell, script)
            ending = b"/0\noutok" if shell == TONARI else b"/1\nout"
            self.assertEqual((result.returncode, result.stdout, result.stderr),
                             (0, b"blocked:1\nfirst\nallowed\ndevice:0\nread:allowed\nmoved:allowed" + ending, b""))

    def test_arithmetic_for_quotes_nested_separators_and_errors(self):
        self.compare("""for ((i=0; "i < 3"; i++)); do printf %s "$i"; done; echo
for ((i=$(printf 'a;' >/dev/null; echo 2); i>0; i--)); do printf %s "$i"; done; echo
{ for ((i=1; i < 4; 7++)); do echo "body:$i"; done; } 2>/dev/null; echo "step:$?"
{ for ((i=1; 4/0; i++)); do echo unexpected; done; } 2>/dev/null; echo "test:$?" """,
                     0, b"012\n21\nbody:1\nstep:1\ntest:1\n", minimum=5)

    def test_attached_kill_signal_and_monitor_switch(self):
        self.compare("""sleep 1 & p=$!; set -m; fg %1 2>/dev/null; echo "fg:$?"
kill -n9 "$p"; wait "$p" 2>/dev/null; echo "killed:$?"
set +m; sleep 1 & p=$!; kill -sHUP "$p"; wait "$p" 2>/dev/null; echo "hup:$?" """,
                     0, b"fg:1\nkilled:137\nhup:129\n", minimum=5)

    def test_monitor_mode_in_scripts(self):
        self.compare("""rm -f gate ack; mkfifo gate ack; set -m
reader() { IFS= read -r line <gate; }; reader & p=$!
g=$(python3 -c 'import os,sys; print(os.getpgid(int(sys.argv[1])))' "$p"); test "$g" = "$p" && echo group
(sleep .12; echo go >gate; IFS= read -r line <ack) & sender=$!
fg %1 >/dev/null; echo "fg:$?"; set +m; echo done >ack; wait "$sender"
shopt -qo monitor; echo "disabled:$?" """,
                     0, b"group\nfg:0\ndisabled:1\n", minimum=5)

    def test_logical_directory_after_external_rename(self):
        self.compare("""mkdir -p outer; cd outer; pwd -L >/dev/null; mv ../outer ../renamed
a=$(pwd -L); b=$(pwd -P); echo "${a##*/}/${b##*/}"; cd .. && mv renamed outer""",
                     0, b"outer/renamed\n")

    def test_physical_pwd_rechecks_replaced_and_unlinked_directory(self):
        proc = self.command(TONARI, """mkdir old; cd old; mv ../old ../new; mkdir ../old
actual=$(pwd -P); echo "${actual##*/}"; rmdir ../new
pwd -P >/dev/null 2>&1 && exit 1
echo unlinked""")
        self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"new\nunlinked\n", b""))

    def test_extended_patterns_in_conditionals_files_and_parameters(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        for name in ("lib.rs", "lib.c", "lib.txt", ".hidden"):
            (self.cwd / name).touch()
        source = r"""shopt -u extglob
[[ 123 == +([[:digit:]]) ]] && echo digits
shopt -s extglob
for s in '' a aa ab b abb x; do case "$s" in +(a|b)) printf '<%s>' "$s";; esac; done; echo
printf '%s\n' lib.@(rs|c) @(.hidden|lib.txt)
s=abc123xyz; echo "${s##+(a|b|c)}" "${s//+([[:digit:]])/_}"
for s in a 'b|c' xyxx b 🍃; do [[ $s == @(a|"b|c"|+(x|y)|🍃) ]]; echo "$s:$?"; done
for s in '' a aa aab x; do [[ $s == !(a|aa)a ]]; echo "<$s:$?>"; done
p='!(lib.c)'; printf '<%s>' $p; echo; shopt -u extglob; printf '<%s>\n' $p"""
        self.compare(source, 0, ("digits\n<a><aa><ab><b><abb>\nlib.c\nlib.rs\n.hidden\nlib.txt\n"
                                 "123xyz abc_xyz\na:0\nb|c:0\nxyxx:0\nb:1\n🍃:0\n"
                                 "<:1>\n<a:0>\n<aa:1>\n<aab:1>\n<x:1>\n"
                                 "<lib.rs><lib.txt>\n<!(lib.c)>\n").encode(), minimum=5)

    def test_globignore_and_explicit_dot_entries(self):
        for name in ("one.tmp", "two", ".hidden", "a:b", "++"):
            (self.cwd / name).touch()
        (self.cwd / "dir").mkdir()
        (self.cwd / "dir" / "one.tmp").touch()
        self.compare(r"""shopt -u globskipdots
printf '[%s]' .*; echo
GLOBIGNORE='*.tmp:a\:b'; printf '[%s]' *; echo; printf '[%s]' dir/*; echo
GLOBIGNORE=; shopt -p dotglob; unset GLOBIGNORE; shopt -p dotglob
shopt -s extglob
GLOBIGNORE='+([^[:alnum:]])'; printf '[%s]' *; echo
shopt -u dotglob; list() { local GLOBIGNORE=two; printf '[%s]' *; echo; }; list; echo "$GLOBIGNORE"
printf '[%s]' !([*)* +(a|b[)*; echo
case '*(a|b[)' in *(a|b[)) echo literal;; esac""", 0,
                     b"[.][..][.hidden]\n[++][.hidden][dir][two]\n[dir/one.tmp]\n"
                     b"shopt -s dotglob\nshopt -u dotglob\n[.hidden][a:b][dir][one.tmp][two]\n"
                     b"[++][.hidden][a:b][dir][one.tmp]\n+([^[:alnum:]])\n"
                     b"[!([*)*][+(a|b[)*]\nliteral\n", minimum=5)

    def test_plain_star_followed_by_nullable_extended_group(self):
        script = r"""for p in '*!(a)' '*!(*)b' '*@(a|)' '?*@([ab]|*)'; do
for v in '' a b x aa; do [[ $v == $p ]] && printf 1 || printf 0; done; echo; done"""
        for shell in self.shells_for(5):
            # Bash accepts an empty subject despite the required trailing b,
            # and conversely rejects empty suffixes for nullable @/+ groups after *.
            expected = (
                b"10111\n10000\n01001\n00001\n"
                if shell == BASH
                else b"10111\n00000\n11111\n01111\n"
            )
            proc = self.command(shell, script)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                             (0, expected, b""))

    def test_generated_extended_patterns_against_bash(self):
        if BASH not in self.shells_for(5):
            self.skipTest("uses the Bash 5.x pattern matcher")
        rng = random.Random(42)
        def pattern(depth):
            def atom():
                if depth and rng.random() < .33:
                    return rng.choice("@!?+*") + "(" + "|".join(
                        pattern(depth - 1) for _ in range(rng.randint(1, 3))) + ")"
                return rng.choice(("a", "b", "?", "*", "[ab]", "[[:digit:]]"))
            return "".join(atom() for _ in range(rng.randrange(4)))
        patterns = ["x" + pattern(2) for _ in range(150)] + [pattern(2) for _ in range(250)]
        script = ("for p in " + shlex.join(patterns) + "; do "
                  "for v in '' a b aa ab abc abb 12 xa x1; do [[ $v == $p ]] && printf 1 || printf 0; done; echo; done")
        ref, proc = (self.command(shell, script) for shell in (BASH, TONARI))
        self.assertEqual((proc.returncode, proc.stderr, ref.returncode, ref.stderr), (0, b"", 0, b""))
        self.assertEqual(len(proc.stdout.splitlines()), len(patterns))
        # Bash 5.3 rejects empty suffixes for nullable @/+ groups preceded by *.
        nullable_after_star = {
            "?*@([ab]|*)": b"0111111111",
            "b*@(*|?@(ba?|))": b"0010000000",
            "*+(?[[:digit:]]||@(b)[[:digit:]])": b"1111111111",
        }
        for p, expected, actual in zip(patterns, ref.stdout.splitlines(), proc.stdout.splitlines(), strict=True):
            # None can accept empty: b and ? require input, and the middle
            # negation in the second pattern explicitly excludes empty.
            if p in ("*!(*)b", "*!(|@(|b)[ab][[:digit:]])*", "*!(b[ab])?"):
                expected = b"0" + expected[1:]
            elif p in nullable_after_star:
                expected = nullable_after_star[p]
            self.assertEqual(actual, expected, p)

    def test_extglob_at_parse_time_and_invocation(self):
        for shell in (BASH, TONARI):
            proc = subprocess.run([shell, "-O", "extglob", "-c", "case b in @(a|b)) echo yes;; esac"],
                                  cwd=self.cwd, env=self.env, capture_output=True, timeout=5)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"yes\n", b""))
            self.assertEqual(self.command(shell, 'shopt -s extglob; case b in @(b)) :;; esac').returncode, 2)
            self.assertEqual(self.command(shell, 'shopt -s extglob\n( case b in @(a|b)) :;; esac )').returncode, 0)

    def test_directory_binding_error_after_successful_chdir(self):
        (self.cwd / "child").mkdir()
        for shell in self.shells_for((5, 3)):
            for setup in ('unset OLDPWD; declare -n OLDPWD="a[-1]"',
                          'unset OLDPWD; declare -n OLDPWD',
                          'unset OLDPWD; declare -A a; declare -n OLDPWD=\'a[$empty]\''):
                for cmd in ('cd child', 'pushd child', 'pushd -n child >/dev/null; popd',
                            'pushd -n child >/dev/null; pushd +1'):
                    p = self.command(shell, setup + '; ' + cmd + '; echo "$?:${PWD##*/}"')
                    self.assertEqual((p.returncode, p.stdout), (0, b"1:child\n"), (shell, setup, cmd, p.stderr))
                    self.assertTrue(p.stderr)
            p = self.command(shell, 'set -o posix; readonly OLDPWD; cd -Pe child; echo "$?"')
            self.assertEqual((p.returncode, p.stdout), (0, b"1\n"))
            self.assertIn(b"readonly", p.stderr)
        p = self.command(TONARI, 'unset PWD; declare -n PWD="x[-1]"; cd child; echo "$?"')
        self.assertEqual((p.returncode, p.stdout), (0, b"1\n"))
        self.assertTrue(p.stderr)

    def test_directory_arithmetic_readonly_is_fatal(self):
        (self.cwd / "child").mkdir()
        for shell in self.shells_for((5, 3)):
            for setup in ('unset OLDPWD; declare -n OLDPWD="a[x++]"',
                          """unset OLDPWD; declare -A a; declare -n OLDPWD='a[$((x++))]'""",
                          'declare -i OLDPWD; PWD="x++"'):
                p = self.command(shell, "readonly x=0; " + setup + "; cd child; echo survived")
                self.assertEqual((p.returncode, p.stdout), (1, b""), (shell, setup, p.stderr))
                self.assertIn(b"readonly", p.stderr)

    def test_directory_output_and_assignment_errors(self):
        (self.cwd / "child").mkdir()
        for shell in self.shells_for((5, 3)):
            p = self.command(shell, 'declare -i PWD; OLDPWD=child; cd - >&-; echo survived')
            self.assertEqual((p.returncode, p.stdout), (1, b""))
            self.assertIn(b"write error", p.stderr)
            self.assertIn(b"arithmetic", p.stderr)
            p = self.command(shell, 'declare -i PWD; CDPATH=.:; cd child; echo survived')
            self.assertEqual((p.returncode, p.stdout), (1, str(self.cwd.resolve() / "child").encode() + b"\n"))
            self.assertIn(b"arithmetic", p.stderr)

    def test_missing_pwd_leaves_no_null_array_entry(self):
        # Bash 5.3.20 can crash while expanding the resulting array.
        (self.cwd / "child").mkdir()
        p = self.command(TONARI, r"""
unset PWD
OLDPWD=(old other)
cd child
echo "${#OLDPWD[@]}:${!OLDPWD[@]}"
printf '<%s>' "${OLDPWD[@]}"
""")
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"1:1\n<other>", b""))

    def test_directory_assignments_propagate_arithmetic_failure(self):
        (self.cwd / "child").mkdir()
        for shell in self.shells_for(5):
            for setup in ("declare -i OLDPWD", "declare -i PWD",
                          'unset OLDPWD; declare -n OLDPWD="a[1/0]"'):
                with self.subTest(shell=shell, setup=setup):
                    p = self.command(shell, setup + '; v=$(cd child && pwd); echo "$?:$v"')
                    self.assertEqual((p.returncode, p.stdout), (0, b"1:\n"))
                    self.assertTrue(p.stderr)
                    for cmd in ("cd child", "pushd child", "pushd -n child >/dev/null; popd"):
                        p = self.command(shell, setup + "; " + cmd + "; echo bad\necho later")
                        self.assertEqual((p.returncode, p.stdout), (1, b""), (cmd, p.stderr))
                        self.assertTrue(p.stderr)
        self.compare('declare -i OLDPWD; PWD=1+2; cd child; echo "$OLDPWD"', 0, b"3\n", minimum=5)

    def test_missing_pwd_preserves_oldpwd_binding(self):
        (self.cwd / "child").mkdir()
        self.compare(r"""
unset PWD OLDPWD
declare -n OLDPWD=dest
dest=x
cd child
echo "${dest-unset}"
cd ..
echo "${dest##*/}"
""", 0, b"unset\nchild\n", minimum=5)
        self.compare('unset PWD; OLDPWD=(old other); cd child; echo "${OLDPWD-unset}:${OLDPWD[1]}"',
                     0, b"unset:other\n", minimum=5)
        self.compare('unset PWD; cd child; cd ..; /usr/bin/printenv OLDPWD',
                     0, str(self.cwd.resolve() / "child").encode() + b"\n", minimum=5)

    def test_directory_rotation_after_readonly_error(self):
        (self.cwd / "child").mkdir()
        for shell in self.shells_for(5):
            for cmd in ("pushd", "pushd +1"):
                p = self.command(shell, 'old=$PWD; pushd -n child >/dev/null; readonly OLDPWD PWD; '
                                 + cmd + '; echo "$?"; [[ $(dirs -l) == "$old/child $old" ]] && echo ok')
                self.assertEqual((p.returncode, p.stdout), (0, b"1\nok\n"), (shell, cmd, p.stderr))
                self.assertIn(b"OLDPWD: readonly", p.stderr)
                self.assertIn(b"PWD: readonly", p.stderr)

    def test_split_ifs_does_not_evaluate_array_subscripts(self):
        self.compare(r"""
printf -v v '%0300d' 1
v=$v:x
a=(' ' ':' ' ')
declare -n IFS='a[RANDOM%3]'
RANDOM=12
for i in 1 2 3 4 5 6; do printf '<%.1s>' $v end; done
echo " $RANDOM"
""", 0, b"<0><e>" * 6 + b" 5079\n", minimum=(5, 3))
        self.compare(r"""
a=(' ' ':')
declare -n IFS='a[1]'
v='a:b c'
printf '<%s>' "$IFS" $v
""", 0, b"<:><a:b><c>", minimum=5)

    def test_repeated_arithmetic_fields_and_effects(self):
        expressions = (
            "$x+1", "$1 + $x", "a$((i+=1)) = $x", "$1+$((i+=1))+$i", "($x)*2",
            "$((i+=1)) + $((i+=1))", "i++", "++i", "i+=1, x+1", "x?i++:42",
            "x && (i+=1)", "x*2+5", "(i+=1)-1", "v[$x%3]+1", "${2-3} + 2",
            "$(printf 13) + $x", "x + $((i+=1))", "ref + 2", "x + 2#101", "x + 010",
        )
        script = ["set -u; i=0; v=(5 6 7); declare -n ref=x"]
        for expr in expressions:
            for quote in ('', '"'):
                # Reuse the same parsed word with different bindings and split rules.
                arg = f"{quote}$(({expr})){quote}"
                script.append(f"""f(){{ printf '[%s]' {arg}; printf ' %s\\n' "$i"; }}
for IFS in '' ' ' '2' '-' '31' '0' '2:4' 'あ' '1 2'; do
    for x in 3 010 10 42; do f 3 8; done
done""")
        source = "\n".join(script)
        reference = self.command(BASH, source)
        actual = self.command(TONARI, source)
        for result in (reference, actual):
            self.assertEqual((result.returncode, result.stderr), (0, b""))
            self.assertEqual(len(result.stdout.splitlines()), 1440)
        self.assertEqual(actual.stdout.splitlines(), reference.stdout.splitlines())

    def test_question_mark_trim_advances_one_character(self):
        # Pnut consumes its input by repeating this expansion. A C-locale
        # byte match can land inside a character and leave the input intact.
        source = r"""v=雪abc💣
printf '<%s>' "${v#?}" "${v##?}" "${v%?}" "${v%%?}" "${v#\?}"
v=éôèà
for i in 1 2 3 4; do v=${v#?}; done
printf '<%s>' "$v"
"""
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stderr), (0, b""))
        self.assertEqual(result.stdout, "<abc💣><abc💣><雪abc><雪abc><雪abc💣><>".encode())
        self.compare('v=abc; echo "${v#?}:${v%?}"', 0, b"bc:ab\n")

    def test_arithmetic_write_through_ifs_reference(self):
        p = self.command(TONARI, r"""declare -n ref=IFS
g(){ unset IFS; : $((ref=3)); printf '<%s>' "$_" "$IFS"; x=132; printf '<%s>' $x; }
g; g""")
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"<><3><1><2>" * 2, b""))

    def test_split_ifs_tracks_local_scalar(self):
        p = self.command(TONARI, """sep=:; declare -n IFS=sep; x='a:b,c d'
f(){ local sep=,; printf '<%s>' "$IFS" $x; }; f""")
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"<,><a:b><c d>", b""))
        p = self.command(TONARI, 'x=abc; declare -n IFS=RANDOM; RANDOM=42; : $x $x; echo "$RANDOM"')
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"1435\n", b""))
        p = self.command(TONARI, """a=(: :); declare -n IFS=a; v='a:b c'; printf '<%s>' "$IFS" $v""")
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"<:><a><b c>", b""))

    def test_capture_keeps_indirect_ifs_reads_in_child(self):
        self.compare(r"""
x=abc; RANDOM=42; first=$RANDOM
declare -n IFS=RANDOM
RANDOM=42
a=$(true && echo $x)
b=$(false || printf %s $x)
c=$(true && : $((7)))
d=$(echo $x)
[[ $RANDOM == "$first" ]] && echo ok
""", 0, b"ok\n", minimum=5)

    def test_quoted_fragments_do_not_draw_random_separator(self):
        self.compare(r"""
x='a *'
RANDOM=42; first=$RANDOM
declare -n IFS=RANDOM
RANDOM=42
printf '<%s>' "$x$x" "$x-$x"
[[ $RANDOM == "$first" ]] && echo ok
""", 0, b"<a *a *><a *-a *>ok\n", minimum=5)

    def test_repeated_nullable_negation_accepts_one_match(self):
        p = self.command(TONARI, '''[[ az == ??*!(a) ]] && [[ az == +(??*!(a)|a) ]] &&
[[ "" == +(*!(a)) ]] && [[ z != +(??*!(a)|a) ]] && echo ok''')
        self.assertEqual((p.returncode, p.stdout, p.stderr), (0, b"ok\n", b""))

    def test_directory_stack_rotation_and_no_cd(self):
        self.compare("""HOME=$PWD; mkdir -p a b; pushd a; pushd ../b; dirs -v
pushd +1; popd -0; popd; dirs -c; pushd -n c; echo "${DIRSTACK[1]}:${#DIRSTACK[@]}"
DIRSTACK[1]=changed; dirs +1; pushd no-such-path 2>/dev/null; echo "$?"; dirs
popd -n; dirs -p""", 0, b"~/a ~\n~/b ~/a ~\n 0  ~/b\n 1  ~/a\n 2  ~\n~/a ~ ~/b\n~/a ~\n~\n~ c\nc:2\nchanged\n1\n~ changed\n~\n~\n")

    def test_directory_stack_tildes_use_saved_entries_and_pwd(self):
        self.compare(r"""pushd -n 'saved path' >/dev/null
unset DIRSTACK; DIRSTACK=(fake 'fake path')
PWD=user; printf '<%s>\n' ~0 ~+1/file ~-0 ~-1 ~+2 ~--1 ~+99999999999999999999999
printf '<%s>\n' "${DIRSTACK[@]}"
unset PWD; printf '<%s>\n' ~0 ~1 ~-1
PWD=prefix v=~0; echo "$v"
dirs -c; printf '<%s>\n' ~-0 ~1 """, 0,
                     b"<user>\n<saved path/file>\n<saved path>\n<user>\n<~+2>\n"
                     b"<~--1>\n<~+99999999999999999999999>\n<fake>\n<fake path>\n"
                     b"<~0>\n<saved path>\n<~-1>\nprefix\n<prefix>\n<~1>\n")

    def test_directory_rotation_no_cd_and_failure_preserve_state(self):
        script = r"""HOME=$PWD; OLDPWD=original
pushd -n a >/dev/null; pushd -n b >/dev/null; pushd -n c >/dev/null
pushd -n +0; pushd -n -3; echo "$OLDPWD"; dirs
pushd -n +2; dirs; pushd -n -0; dirs
pushd +0 >/dev/null; [[ $OLDPWD = "$PWD" ]] && echo refreshed"""
        self.compare(script, 0, b"original\n~ c b a\n~ a ~ c\n~ ~ a ~\nrefreshed\n")
        # A nonexistent destination leaves both the cwd and every saved entry recoverable.
        proc = self.command(TONARI, "HOME=$PWD; pushd -n missing >/dev/null; "
                            "pushd -n other >/dev/null; pushd +2 2>/dev/null; echo $?; dirs")
        self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"1\n~ other missing\n", b""))

    def test_stack_physical_mode_and_failed_cd_status_output(self):
        (self.cwd / "real" / "child").mkdir(parents=True)
        (self.cwd / "link").symlink_to("real/child")
        self.compare(r"""start=$PWD; set -P; pushd link/.. >/dev/null || exit 9
[[ $PWD = "$start/real" && $OLDPWD = "$start" ]] || exit 8; popd >/dev/null
pushd -n link/.. >/dev/null; popd >/dev/null; [[ $PWD = "$start/real" ]] || exit 7
cd "$start"; shopt -s cdable_vars; destination=real; cd destination >&- 2>/dev/null
echo "$?"; [[ $PWD = "$start/real" && $OLDPWD = "$start" && $(pwd -P) = "$PWD" ]] && echo entered""",
                     0, b"1\nentered\n", minimum=5)

    def test_second_review_startup_status_and_script_search(self):
        first = self.cwd / "first"
        second = self.cwd / "second"
        first.mkdir()
        second.mkdir()
        (first / "sample").mkdir()
        (second / "sample").write_text('echo selected\n')
        self.env["PATH"] = f"{first}:{second}:/usr/bin:/bin"
        self.env["BASH_ENV"] = str(self.cwd / "startup")
        (self.cwd / "startup").write_text("false; return 7\n")
        (self.cwd / "fallback").mkdir()
        for shell in (BASH, TONARI):
            proc = subprocess.run([shell, "sample"], cwd=self.cwd, env=self.env,
                                  capture_output=True, timeout=5)
            self.assertEqual((proc.returncode, proc.stdout), (0, b"selected\n"), proc.stderr)
            self.assertEqual(self.command(shell, 'echo "$?"').stdout, b"1\n")
            env = dict(self.env, BASH_ENV=str(self.cwd / "fallback"))
            proc = subprocess.run([shell, "-c", 'echo "$?"'], env=env, cwd=self.cwd,
                                  capture_output=True, timeout=5)
            self.assertEqual((proc.returncode, proc.stdout), (0, b"0\n"))
            self.assertIn(b"directory", proc.stderr.lower())

    def test_second_review_forced_interactive_history(self):
        hist = self.cwd / "entries"
        self.env["HISTFILE"] = str(hist)
        (self.cwd / "script").write_text("echo current\nhistory -s added\n")
        (self.cwd / "rc").write_text("history -s startup\nexit 3\n")
        for shell in ((BASH, TONARI) if bash_version() >= (5, 0) else (TONARI,)):
            for args, status, expected in [
                (["--norc", "-ic", "history -s added"], 0, "old\nadded\n"),
                (["--norc", "-i", "script"], 0, "old\necho current\nadded\n"),
                (["--rcfile", "rc", "-ic", ":"], 3, "old\nstartup\n"),
                (["--norc", "-i", "+o", "history", "script"], 0, "old\n"),
            ]:
                hist.write_text("old\n")
                proc = subprocess.run([shell, *args], cwd=self.cwd, env=self.env,
                                      input=b"", capture_output=True, timeout=5)
                self.assertEqual((proc.returncode, hist.read_text()), (status, expected), (shell, args, proc.stderr))

    def test_second_review_read_directory_and_format_operands(self):
        for shell in ((BASH, TONARI) if bash_version() >= (5, 0) else (TONARI,)):
            proc = self.command(shell, 'printf "data\\n" | { read -t 99999999999 v; echo "$?/$v"; }; '
                                'read -t 1e0 v <<<text; echo "$?"; '
                                'mkdir gone; cd gone; rmdir ../gone; cd .; echo "$?"')
            self.assertEqual((proc.returncode, proc.stdout), (0, b"0/data\n1\n0\n"), proc.stderr)
            self.assertIn(b"invalid timeout", proc.stderr)
            self.assertIn(b"retrieving current directory", proc.stderr)
        proc = self.command(TONARI, 'printf "%2147483648d|" 1; echo "$?"; '
                            'TZ=UTC0 printf "[%(%Y)T]/[%(%Y)T]" 9223372036854775807 0')
        self.assertEqual((proc.returncode, proc.stdout), (0, b"1\n[1970]/[1970]"), proc.stderr)

    def test_second_review_option_listing_and_directory_operands(self):
        controls = (BASH, TONARI) if bash_version() >= (5, 3) else (TONARI,)
        for shell in controls:
            for switch, expected in [("-o", b"braceexpand    \ton\n"), ("+o", b"set -o braceexpand\n")]:
                out = subprocess.run([shell, switch], cwd=self.cwd, env=self.env,
                                     input=b"echo body\n", capture_output=True, timeout=5)
                self.assertEqual(out.returncode, 0, out.stderr)
                self.assertIn(expected, out.stdout)
                self.assertTrue(out.stdout.endswith(b"body\n"))
            result = subprocess.run([shell, "+O", "nullglob", "-c", "shopt -p nullglob"],
                                    cwd=self.cwd, env=dict(self.env, BASHOPTS="nullglob"),
                                    capture_output=True, timeout=5)
            self.assertEqual((result.returncode, result.stdout), (0, b"shopt -s nullglob\n"))
            result = self.command(shell, "shopt extglob; shopt -o vi; dirs +999999999999999999999; "
                                  "echo $?; umask 7777; umask; umask u=r; umask")
            mask = b"7777" if sys.platform == "darwin" else b"0777"
            self.assertEqual(result.stdout, b"extglob             \toff\nvi                  \toff\n2\n"
                             + mask + b"\n0377\n")
            self.assertIn(b"invalid number", result.stderr)
            result = self.command(shell, """declare -A a=([a~]=1); declare -p a
unset a; declare -A a=([é]=2); declare -p a""")
            self.assertEqual(result.stdout, b'declare -A a=([a~]="1" )\n'
                             + b"declare -A a=([$'\\303\\251']=\"2\" )\n")

    def test_physical_cd_without_a_directory_name(self):
        for flags, status in (("-P", 0), ("-Pe", 1)):
            for mode in ("", "set -o posix; "):
                proc = self.command(TONARI, mode + 'mkdir gone; cd gone; rmdir ../gone; '
                                    + f'cd {flags} . 2>/dev/null; ' +
                                    'echo "$?/${PWD-absent}/${OLDPWD##*/}"; '
                                    '/usr/bin/printenv PWD || echo absent; '
                                    'cd "$HOME" && [[ $(/usr/bin/printenv PWD) = "$PWD" ]] && echo recovered')
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                                 (0, f"{status}/absent/gone\nabsent\nrecovered\n".encode(), b""))

    def test_local_inheritance_copies_attributes_and_sparse_indices(self):
        self.compare("""declare -i count=9; array=([2]=two [7]=seven)
f() { local -I count; local -I array; count+=2; unset 'array[2]'; echo "$count:${!array[*]}"; }
f; echo "$count:${!array[*]}"
shopt -s localvar_inherit; g() { local array; array[0]=zero; echo "${!array[*]}"; }
g; echo "${!array[*]}" """, 0, b"11:7\n9:2 7\n0 2 7\n2 7\n", minimum=5)

    def test_integer_declarations_and_local_scope(self):
        self.compare("""base=5; declare -i n='base*2'; n+=3; declare -p n
export n+=2; n='n*2'; echo "$n"
f() { local -i n=7; let n++; echo "$n"; }; f; echo "$n"
printf -v n '%s' 'base+4'; echo "$n"; read -r n <<< '9+1'; echo "$n"
declare +i n; n+=a; echo "$n"; declare -ai a=('3+1' '5*2'); a[0]+=2; declare -p a""",
                     0, b'declare -i n="13"\n30\n8\n30\n9\n10\n10a\ndeclare -ai a=([0]="6" [1]="10")\n', minimum=4)

    def test_mapfile_and_readarray(self):
        version = self.command(BASH, 'echo "${BASH_VERSINFO[0]}.${BASH_VERSINFO[1]}"')
        if tuple(map(int, version.stdout.split(b"."))) < (4, 4):
            self.skipTest("mapfile -d requires Bash 4.4")
        self.compare("""arr=(old keep)
cb() { printf 'cb:%s:<%s>:%s/' "$1" "$2" "${#arr[@]}"; }
readarray -ts1 -O1 -n2 -C cb -c2 arr < <(printf 'skip\nfirst\na b\nunused')
printf '[%s]' "${arr[@]}"; echo
printf 'aa\\0x y\\0tail' > records; exec 3<records
mapfile -u3 -d '' -n2; printf '<%s>' "${MAPFILE[@]}"
mapfile -u 3 -t; printf '<%s>' "${MAPFILE[@]}" """,
                     0, b"cb:2:<a b>:2/[old][first][a b]\n<aa><x y><tail>")
        self.compare("""exec 3< <(printf 'first\nsecond\nlast'); mapfile -u3 -tn1 a
IFS= read -ru3 line; echo "${a[0]}:$line"; mapfile -tu3 a; echo "${a[0]}"
printf 'a\\0b\nc\n' > input; mapfile -t a <input; printf '[%s]' "${a[@]}" """,
                     0, b"first:second\nlast\n[a][c]")
        self.compare(r"""mapfile -d '' -t names < <(printf '%s\0' '日 報' $'line\nbreak' $'tab\t🐟' | cat)
printf '%s\0' "${names[@]}" """, 0, "日 報\0line\nbreak\0tab\t🐟\0".encode())

    def test_background_subshell_pid_and_stage_depth(self):
        self.compare("""(printf '%s:%s\\n' "$BASH_SUBSHELL" "$BASHPID" >result; exit 13) &
p=$!; wait "$p"; code=$?
IFS=: read -r depth pid <result
printf '%s:%s:%s/' "$code" "$depth" "$((p==pid))"
printf '%s' "$BASH_SUBSHELL" | cat; echo
( (printf '%s' "$BASH_SUBSHELL") ) & wait
""", 0, b"13:1:1/0\n2", minimum=4)

    def test_loop_rechecks_literal_builtin_resolution(self):
        self.compare("""for i in 1 2 3 4 5 6; do
    case $i in
        3) function echo { printf fn; };;
        4) unset -f echo;;
        5) set -x;;
        6) set +x;;
    esac
    echo -n X
done 2>trace
grep -q 'echo -n X' trace && printf '/traced/'
for i in 1 2 3 4; do false; echo -n "$?"; done
""", 0, b"XXfnXXX/traced/1111")

    def test_small_here_inputs_preserve_read_boundaries(self):
        self.compare(r"""IFS= read -d : x <<< 'one\:two:three'; printf '<%s>' "$x"
IFS= read -r -d : x <<< 'one\:two:three'; printf '<%s>' "$x"
IFS= read -r -n 1 x <<< 'abc'; printf '<%s>' "$x"
exec 7<<<'outside'; IFS= read -r -u 7 x <<< 'inside'; printf '<%s>' "$x"
for i in 1 2 3 4; do cat <<<'雪'; done""", 0, "<one:two><one\\><a><outside>雪\n雪\n雪\n雪\n".encode())

    def test_repeated_redirects_follow_shell_state(self):
        self.compare("""rm -f out
for i in 1 2 3 4 5; do
    case $i in 4) set -C;; 5) set +C;; esac
    { printf data >out; } 2>/dev/null
    printf %s "$?"
    exec 7<out; exec 6<&7-; IFS= read -r line <&6; exec 6<&-
    printf '<%s>' "$line"
done""", 0, b"0<data>0<data>0<data>1<data>0<data>")

    def test_positional_storage_and_live_loop_operands(self):
        self.compare("""set -- before 'two words'
f(){ set -- "$2" "$1" ""; printf '<%s>' "$@"; }; f a b; printf '<%s>' "$@"
for ((i=0; i<16#12; ++i)); do
    case $i in 0) i=010;; 9) i='target+1'; target=14;; 16) i=17;; esac
    printf ':%s' "$i"
done
echo ":$i"
declare -a v=([0]=1); for ((;v<4;v++)); do :; done; echo "${v[*]}"
declare -n ref=v; for ((;ref<6;ref++)); do :; done; echo "${v[*]}"; set --; echo "$#"
""", 0, b"<b><a><><before><two words>:010:target+1:17:18\n4\n6\n0\n", minimum=5)

    def test_output_only_pipeline_and_redirect_fallbacks(self):
        self.compare("""set -o pipefail; printf '%s\\n' a b |& cat; echo "${PIPESTATUS[*]}"
printf '%02000d' 0 | wc -c | tr -d ' '; printf -v name set | cat; echo "${name-unset}"
echo -ne 'a\\0b' | wc -c | tr -d ' '
printf '%s%%' one >f; printf '<%s>' two >>f; cat f
printf '%n' n >f; echo ":$n"; echo end
""", 0, b"a\nb\n0 0\n2000\nunset\n3\none%<two>:0\nend\n")

    def test_redirected_printf_after_literal_backslash(self):
        self.compare(r"""printf 'ab\%n' n >f; cat f; echo ":$n"
exec 3>f; n=9; printf 'ab\%n' n >&3; exec 3>&-; cat f; echo ":$n"
printf 'ab\%%n' >f; cat f; echo ":$n"
""", 0, b"ab\\:3\nab\\:3\nab\\%n:3\n")

    def test_onecmd_string_and_script_boundaries(self):
        source = "set -t; printf one\nprintf two\n"
        self.compare(source, 0, b"onetwo")
        script = self.cwd / "onecmd"
        script.write_text(source)
        self.compare(". ./onecmd; printf three", 0, b"onetwothree")
        for binary in (BASH, TONARI):
            proc = subprocess.run([binary, script], cwd=self.cwd, env=self.env, capture_output=True)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"one", b""))

    def test_raw_read_preserves_shared_offsets(self):
        (self.cwd / "input").write_bytes(b"x" * 8192 + b"\0" + "雪".encode() + b"|tail\nlast")
        self.env["LC_ALL"] = "en_US.UTF-8"
        self.compare("""exec 3<input
IFS= read -r -u3 -d '|' a; printf '%s/' "${#a}"
IFS= read -ru3 a; printf '%s/' "$a"; IFS= read -ru3 a; printf '%s:%s' "$?" "$a" """,
                     0, b"8193/tail/1:last")

    def test_mapfile_chunk_boundaries_and_sparse_edits(self):
        self.env["LC_ALL"] = "en_US.UTF-8"
        if not self.command(BASH, 'type -t mapfile').stdout:
            shells = (TONARI,)
        else:
            shells = (BASH, TONARI)
        script = """mapfile -t v <chunked; printf '%s/' "${#v[@]}" "${#v[0]}" "${#v[1]}" "${v[2]}" "${v[3]}"
v[1]=changed; unset 'v[0]'; v[20]=tail; printf '[%s]' "${!v[@]}" "${v[-1]}" """
        for block in (8192, 65536):
            # Place a delimiter at the end of one block and split 雪 across the next boundary.
            (self.cwd / "chunked").write_bytes(
                b"a" * (block - 1) + b"\n" + b"b" * (block - 1) + "雪\n".encode()
                + b"\nlast\0discarded")
            expected = f"4/{block - 1}/{block}//last/[1][2][3][20][tail]".encode()
            for shell in shells:
                with self.subTest(shell=shell, block=block):
                    proc = self.command(shell, script)
                    self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, expected, b""))

    def test_close_with_no_spare_file_descriptor(self):
        self.compare("""(ulimit -n 16; for fd in {3..15}; do eval "exec $fd>/dev/null" || exit 9; done
exec 6>&-; echo "close:$?"; exec 6>&7; echo "dup:$?"; exec 6>&7-; echo "move:$?") 2>/dev/null""",
                     0, b"close:1\ndup:0\nmove:1\n", minimum=5)

    def test_resource_limits_and_child_inheritance(self):
        src = """ulimit -Sn64; ulimit -Sn; ulimit -Sn 48 -n
python3 -c 'import resource; print(resource.getrlimit(resource.RLIMIT_NOFILE)[0])'
(ulimit -Sn 24; ulimit -n); ulimit -n
ulimit -Sn invalid 2>/dev/null; echo "invalid:$?"
ulimit -p 1 2>/dev/null; echo "pipe:$?" """
        self.compare(src, 0, b"64\nopen files                          (-n) 48\n48\n24\n48\ninvalid:1\npipe:1\n", minimum=5)
        # Resource values depend on the host and the Python test runner's limits.
        for mode in ("-a", "-Ha", "-Sn -Hn", "-p", "-v"):
            cmd = f"ulimit {mode}"
            ref = self.command(BASH, cmd)
            proc = self.command(TONARI, cmd)
            if BASH in self.shells_for(5):
                self.assertEqual((proc.returncode, proc.stdout, proc.stderr),
                                 (ref.returncode, ref.stdout, ref.stderr), mode)

    def test_times_includes_reaped_children(self):
        src = """python3 -c 'import time; start=time.process_time()
while time.process_time() - start < 0.035: pass'
times --"""
        for shell in (BASH, TONARI):
            proc = self.command(shell, src)
            self.assertEqual((proc.returncode, proc.stderr), (0, b""))
            rows = proc.stdout.splitlines()
            self.assertEqual(len(rows), 2)
            for row in rows:
                self.assertRegex(row, rb"^\d+m\d+\.\d{3}s \d+m\d+\.\d{3}s$")
            self.assertNotEqual(rows[1], b"0m0.000s 0m0.000s")
            self.assertEqual(self.command(shell, "times -z").returncode, 2)

    def test_umask_and_job_filters(self):
        self.compare("""umask 022; (umask 077; umask); umask -p
umask u=rwx,g=r,o=; umask -pS; : > formed; ls -l formed | cut -c 1-10""",
                     0, b"0077\numask 0022\numask -S u=rwx,g=r,o=\n-rw-r-----\n")
        self.compare("""sleep 0.12 & p=$!; jobs -s; jobs -r %1 >listing; awk '{$1=$1; print}' listing
test "$(jobs -p %1)" = "$p" && echo selected
jobs -l | grep -q "$p" && echo long; jobs -n; wait "$p" """,
                     0, b"[1]+ Running sleep 0.12 &\nselected\nlong\n")

    def test_executable_text_starts_with_fresh_shell_state(self):
        child = self.cwd / "plain script"
        child.write_text("""printf '%s/%s/%s/%s/%s\n' "$0" "$1" "$#" "${hidden-unset}" "${passed-unset}"
read -r word <&8; echo "$word"; echo message >&9
echo "$SHLVL"; exit 17
""")
        child.chmod(0o755)
        (self.cwd / "input").write_text("record\n")
        body = """hidden=local; exec 8<input 9>out
"./plain script" "a b"; echo "$?"; cat out"""
        self.compare(body, 0, b"./plain script/a b/1/unset/unset\nrecord\n2\n17\nmessage\n")
        self.compare("export passed=text; " + body, 0,
                     b"./plain script/a b/1/unset/text\nrecord\n2\n17\nmessage\n")
        self.compare("export -n SHLVL; " + body, 0,
                     b"./plain script/a b/1/unset/unset\nrecord\n1\n17\nmessage\n")

    def test_nested_executable_text_at_end_of_command(self):
        chain = self.cwd / "chain"
        chain.write_text("""if (( $1 )); then ./chain "$(($1 - 1))"; else
printf '%s/%s/%s' "$0" "${private-unset}" "$2"; exit 19; fi
""")
        chain.chmod(0o755)
        self.compare('private=parent; ./chain 40', 19, b"./chain/unset/")
        self.compare('private=parent; ./chain 0 "two words"', 19, b"./chain/unset/two words")

    def test_mapfile_origin_keeps_surrounding_and_sparse_indices(self):
        self.compare("""a=([0]=keep [2]=previous [4]=tail [81]=sparse)
mapfile -tO 2 a <<<'one
two'
printf '<%s>' "${!a[@]}" "${a[@]}"
mapfile -tO 400 empty </dev/null; declare -p empty""",
                     0, b'<0><2><3><4><81><keep><one><two><tail><sparse>declare -a empty=()\n', minimum=4)

    def test_isolated_directory_queries(self):
        (self.cwd / "child").mkdir()
        (self.cwd / "child/file").write_text("content")
        (self.cwd / "alias").symlink_to("child")
        (self.cwd / "child/link").symlink_to("file")
        self.compare(r"""start=$PWD
OLDPWD=before
p=$(cd child && pwd)
printf '%s' "${p#"$start"/}"
(cd child && test -f file) && printf ':file'
(cd child && [ -d file ]) || printf ':regular'
(cd child && [ -s link ]) && printf ':link'
(cd child && [ -L link ]) && printf ':symlink'
(cd child && test -e missing) || printf ':missing'
p=$(cd alias && pwd)
printf ':%s' "${p#"$start"/}"
test "$PWD" = "$start" && test -f child/file && printf ':%s' "$OLDPWD"
""", 0, b"child:file:regular:link:symlink:missing:alias:before")
        self.compare(r"""start=$PWD
CDPATH=.
p=$(cd child && pwd)
[[ $p == "$start/child"$'\n'"$start/child" ]] && printf path
unset CDPATH
pwd() { printf custom; }
printf ':%s' "$(cd child && pwd)"
test() { echo override; }
(cd child && test -f file)
""", 0, b"path:customoverride\n")
        self.compare(r"""readonly PWD
if (cd child && test -f file) 2>/dev/null; then exit 1; fi
printf '%s' "$(cd child 2>/dev/null && pwd)"
""", 0, b"")

        child = self.cwd / "child"
        child.chmod(0o444)
        try:
            if not os.access(child, os.X_OK):
                for shell in (BASH, TONARI):
                    for command in ("pwd", "test -f file"):
                        proc = self.command(shell, 'v=$(cd child && ' + command + '); exit $?')
                        self.assertNotEqual(proc.returncode, 0)
                        self.assertEqual(proc.stdout, b"")
                        self.assertIn(b"child", proc.stderr)
        finally:
            child.chmod(0o755)

    def test_integer_output_frames_and_fallback(self):
        self.compare(r"""declare -i n=8
v=outside
sumdown() {
    typeset -i n=$1
    if (( n < 1 )); then printf '%s\n' 0
    else
        typeset -i v
        v=$(sumdown $((n-1)))
        printf '%s\n' "$((v+n))"
    fi
}
x=$(sumdown $n)
printf '%s' "$?:$x:$n:$v"
""", 0, b"0:36:8:outside")
        self.compare(r"""f() { local -i n=$1; echo "$n"; }
x=3
printf '<%s>' "$(f 'x++')" "$x" "$(f 010)"
echo() { printf 'called %s' "$1"; }
printf '<%s>' "$(f 12)"
""", 0, b"<3><3><8><called 12>")
        self.compare(r"""f() { local -i n=$1; echo $n; }
IFS=2
printf '<%s>' "$(f 123)"
unset IFS
g() { local -i n=$1; if (( n++ )); then echo $n; fi; }
printf '<%s>' "$(g 7)"
""", 0, b"<1 3><8>")

    def test_syntax_check_requires_complete_commands(self):
        script = self.cwd / "batches.sh"
        pad = ": long-argument-for-check\n" * 8000
        for body in ("if :; then\n" + pad + "\nfi\n",
                     "cat <<END\n" + pad + "\n)\nEND\n",
                     "echo '" + pad + "\n)'\n"):
            for tail in ("", ")\n"):
                script.write_text(pad + "\n" + body + tail)
                for shell in (BASH, TONARI):
                    proc = subprocess.run([shell, "-n", script], env=self.env,
                                          capture_output=True, timeout=10)
                    self.assertEqual(proc.returncode, 2 if tail else 0, proc.stderr)
                    self.assertEqual(proc.stdout, b"")
                    self.assertEqual(bool(proc.stderr), bool(tail))

    def test_syntax_reader_refills_inside_compounds(self):
        script = self.cwd / "refill.sh"
        dense = ":\n" * 35000
        arm = "case x in\nx) cat <<END\n)\nfi\nEND\n;;\nesac\n"
        body = ("f()\n{\nif true; then\n" + arm * 4400 +
                "else\n" + dense + "fi\n}\n")
        for tail in ("", "if true; then\nfi\n", "false &&\n", "case x in\nx) : ;;\n"):
            script.write_text(dense + body + tail)
            for shell in (BASH, TONARI):
                with self.subTest(shell=shell, tail=tail):
                    proc = subprocess.run([shell, "-n", script], env=self.env,
                                          capture_output=True, timeout=15)
                    self.assertEqual(proc.returncode, 2 if tail else 0, proc.stderr)
                    self.assertEqual(proc.stdout, b"")
                    self.assertEqual(bool(proc.stderr), bool(tail))

    def test_nested_fragment_crosses_reader_buffer(self):
        script = self.cwd / "nested.sh"
        arm = "if :; then\n: <<HERE\nif\nfi\nHERE\nfi\n"
        source = ("if :; then\nif :; then\n#" + "x" * 5000 + "\n" + arm * 4100 +
                  'echo "$LINENO"\nfi\nfi\necho end\n')
        for tail in ("", ")\n"):
            script.write_text(source + tail)
            for flags in ([], ["-n"]):
                for shell in (BASH, TONARI):
                    with self.subTest(shell=shell, flags=flags, tail=tail):
                        proc = subprocess.run([shell, *flags, script], env=self.env,
                                              cwd=self.cwd, capture_output=True, timeout=15)
                        self.assertEqual(proc.returncode, 2 if tail else 0, proc.stderr)
                        self.assertEqual(proc.stdout, b"" if flags else b"24604\nend\n")
                        self.assertEqual(bool(proc.stderr), bool(tail))

    def test_current_output_function_dispatch_and_last_argument(self):
        self.compare(r"""f(){ echo first; }
printf '<%s:%s>\n' "${ f; }" "$_"
f(){ printf '%s\n' one two; }
printf '<%s:%s>\n' "${ f more; }" "$_"
f(){ echo "$1"; }
echo "${ f dynamic; }"
f(){ echo saved >out; }
v=${ f; }
echo "<$v>$(cat out)"
f(){ echo overridden; }
echo(){ printf 'func:%s\n' "$1"; }
printf '%s\n' "${ f; }"
""", 0, b"<first:f>\n<one\ntwo:more>\ndynamic\n<>saved\nfunc:overridden\n", minimum=(5, 3))

    def test_current_shell_capture_with_closed_stdout_and_restrictive_umask(self):
        source = r"""umask 777
value=${ printf '<'; : 10>&-; printf '%131072s' x; printf '>\n\n'; return 7; }
printf '%s:%s:%s:%s\n' "$?" "${#value}" "${value:0:1}" "${value: -2}" >&8"""
        participants = (TONARI,) if self.bash_before_53() else (BASH, TONARI)
        for shell in participants:
            with self.subTest(shell=shell):
                result = self.command(shell, "exec 8>&1\n" + source)
                self.assertEqual((result.returncode, result.stdout, result.stderr),
                                 (0, b"7:131074:<:x>\n", b""))
        # Tonari also restores a previously closed stdout after capturing.
        result = self.command(TONARI, "exec 8>&1 1>&-\n" + source + "\n[[ ! -e /dev/fd/1 ]]")
        self.assertEqual((result.returncode, result.stdout, result.stderr),
                         (0, b"7:131074:<:x>\n", b""))

    def test_command_substitution_capture_boundaries(self):
        self.compare("""x=outside; v=$(printf 'a'; echo -ne 'b\\nc'; printf ':'); echo "$v"
v=$(printf '%s' "$x"; false); echo "$?:$v"
v=$(printf -v x changed; echo "$x"); echo "$x:$v"
echo() { printf 'function:%s' "$1"; }; v=$(echo shadow); printf '%s' "$v" """,
                     0, b"ab\nc:\n1:outside\noutside:changed\nfunction:shadow")
        self.compare("""n=8; v=$(printf 'xy%n' n; printf '%s' "$n"); echo "$v:$n"
v=$(false; printf '%s' "$?"); echo "$v" """, 0, b"xy2:8\n1\n")

    def test_capturing_job_list_and_external_array_arguments(self):
        self.compare(r"""v=$(jobs -p); printf 'empty:%s:<%s>\n' "$?" "$v"
a=([2]="a b" [4]='' [9]='*.rs')
v=$(/usr/bin/printf '<%s>' "${a[@]}"); echo "$v"
declare -n ref=a; v=$(/usr/bin/printf '[%s]' "${ref[@]}"); echo "$v"
jobs() { printf '%s' "shadow:$1"; }; v=$(jobs -p); echo "$v" """,
                     0, b"empty:0:<>\n<a b><><*.rs>\n[a b][][*.rs]\nshadow:-p\n", minimum=5)

    def test_whole_audit_sourced_functions_with_parse_time_aliases(self):
        defs = self.cwd / "alias-definitions"
        defs.write_text("""alias ll='ls -l'
alias renamed=physical
alias show='echo from-alias'
alias start='if true; then'
alias finish=fi
alias quiet=:
renamed()
{
    start
        show "$1"
    finish
    quiet
} >out
physical "two words"
cat out
alias say='echo first'
configured()
{
    false || {
        value='x
}
y'
    }
    say "$value"
}
alias say='echo second'
configured
say last
""")
        self.compare("shopt -s expand_aliases; . ./alias-definitions", 0,
                     b"from-alias two words\nfirst x\n}\ny\nsecond last\n")

    def test_whole_audit_sourced_function_closing_boundaries(self):
        defs = self.cwd / "definitions"
        defs.write_text("""first()
{
    cat <<'END'
}
END
    sample='inside
}
quote'
    printf '<%s>\\n' "$sample"
} >body-output
second()
{
    false || {
        sample=done
    }
    echo "$sample"
} &&
    second
alias print_line='echo expanded'
third()
{
    print_line
}
""")
        self.compare("shopt -s expand_aliases; . ./definitions; first; cat body-output; third",
                     0, b"done\n}\n<inside\n}\nquote>\nexpanded\n")

    def test_source_consecutive_function_boundaries(self):
        def definitions(names, body):
            return "".join(f"{name}() {{\n{body}\n}}\n" for name in names)

        names = ["first", "second", "third", "fourth", "fifth"]
        script = self.cwd / "defs"
        # Syntax errors later in the file must preserve earlier definitions.
        script.write_text(definitions(names, ":\n :") + "broken() { if; }\n")
        for shell in self.shells_for(5):
            p = self.command(shell, ". ./defs; declare -F fifth >/dev/null && echo registered")
            self.assertEqual(p.stdout, b"registered\n")
            self.assertTrue(p.stderr)

        script.write_text(definitions(names, ':\necho "$FUNCNAME:$LINENO"') +
                          "alias marker='echo expanded'\n" + definitions(["after"], "marker"))
        self.compare("shopt -s expand_aliases; . ./defs; first; fifth; after", 0,
                     b"first:3\nfifth:19\nexpanded\n", minimum=5)
        # Header-shaped text in a here-document is part of a single body.
        script.write_text("doc() {\ncat <<'END'\n}\n" +
                          definitions(names, "fake") + "END\n}\n" + definitions(names, "echo ok"))
        self.compare(". ./defs; fifth; doc | head -1", 0, b"ok\n}\n")

    def test_capture_readonly_expansions_and_helper_arguments(self):
        self.compare(r"""set -- 'a b' '' c
emit() { builtin printf '<%s>' "$@"; }
first() { echo "[$1:$#]"; }
path=a/b/c; val=日a; i=4
printf '%s\n' "$(emit "$@" "${path##*/}" "${missing:-ok}" "$((i+1))")"
printf '%s\n' "$(first)" "$(first "$@")" "$(emit "${val//a/b}" "${path:2:1}")"
echo "$#:$1:$i" """, 0, "<a b><><c><c><ok><5>\n[:0]\n[a b:3]\n<日b><b>\n3:a b:4\n".encode(),
                     minimum=4)

    def test_capture_keeps_arithmetic_writes_and_function_frames_in_child(self):
        self.compare(r"""set -- outer
i=3; expr='i++'; declare -n ref=i
frame() { printf '%s' "$FUNCNAME:$1"; }
inc() { echo "$((ref++))"; }
alt() { echo "${missing:=child}"; }
idx() { echo "$((a[i++]))"; }; a[3]=seven
printf '%s\n' "$(frame inner)" "$(inc)" "$(echo "$((expr))")" "$(alt)" "$(idx)"
printf '%s\n' "$i:${missing-unset}:$1"
""", 0, b"frame:inner\n3\n3\nchild\n0\n3:unset:outer\n", minimum=5)

    def test_capture_reports_prior_diagnostic_once_on_expansion_error(self):
        for shell in self.shells_for(5):
            for setup, word in [("", '"$((1/0))"'), ("shopt -s failglob; z='absent*';", "$z")]:
                with self.subTest(shell=shell, word=word):
                    proc = self.command(shell, setup + ' v=$(printf "%d" invalid; echo '
                                        + word + '; echo unreachable); echo "$?:$v"')
                    self.assertEqual(proc.returncode, 0)
                    self.assertEqual(proc.stdout, b"1:0\n")
                    self.assertEqual(sum(b"printf:" in line for line in proc.stderr.splitlines()), 1)

    def test_capture_with_child_trap(self):
        self.compare("""n=0; trap '((n++))' CHLD; set -- ok
v=$(echo "$1"); echo "$v:$n" """, 0, b"ok:1\n", minimum=5)

    def test_captured_string_formatter_with_stderr_redirect(self):
        self.compare(r"""set -- 'a b' ''; IFS=:
printf() { echo shadow; }
f() { command printf '%s\n' "$*" 2>/dev/null; }
g() { builtin printf '%d' invalid 2>/dev/null; }
v=$(f "$@" end); echo "$?:<$v>"
v=$(g); echo "$?:<$v>"
set -C; v=$(f again); echo "$?:<$v>"
exec 2>&-; v=$(f last); echo "$?:<$v>"
""", 0, b"0:<a b::end>\n1:<0>\n0:<again>\n0:<last>\n")

    def test_null_redirects_have_independent_open_file_descriptions(self):
        mutate = shlex.quote("import fcntl, os; fcntl.fcntl(1, fcntl.F_SETFL, os.O_NONBLOCK)")
        verify = shlex.quote("import fcntl, os, sys; flags=fcntl.fcntl(1, fcntl.F_GETFL); "
                             "sys.exit(bool(flags & (os.O_NONBLOCK | os.O_APPEND)))")
        python = shlex.quote(sys.executable)
        self.compare(f"{python} -c {mutate} >>/dev/null && {python} -c {verify} >/dev/null && echo ok",
                     0, b"ok\n")
        self.compare(f"{python} -c {mutate} >/dev/null && {python} -c {verify} >/dev/null && echo ok",
                     0, b"ok\n")

    def test_parent_traps_during_direct_captures(self):
        self.compare("""trap 'echo exit' EXIT; trap 'echo signal' USR1
v=$(echo hello | /bin/cat); echo "$v"
v=$(/bin/cat <<< "$v"); echo "$v"
f() { echo inner; }; v=$(f); echo "$v"
export parent=$$; v=$(echo value | /bin/sh -c 'kill -USR1 "$parent"; cat'); echo "$v" """,
                     0, b"hello\nhello\ninner\nsignal\nvalue\nexit\n")

    def test_captured_pipeline_and_here_input(self):
        self.compare("""v='two words'
a=$(printf '%s' "$v" | /bin/cat); echo "$a:$?"
a=$(echo -n | /bin/sh -c 'test -p /dev/stdin && echo pipe'); echo "$a"
a=$(/bin/cat <<< "$v"); echo "$a"
a=$(/bin/cat <<EOF
$v
EOF
); echo "$a"
v=before
a=$(/bin/cat <<< "${other:=inside}"); echo "$a/${other-unset}"
a=$(/bin/cat <<< "$BASH_SUBSHELL"); echo "$a"
set -o pipefail
a=$(echo one | /bin/sh -c 'cat >/dev/null; exit 7'); echo "$?"
echo() { builtin echo override; }
a=$(echo original | /bin/cat); builtin echo "$a" """,
                     0, b"two words:0\npipe\ntwo words\ntwo words\ninside/unset\n1\n7\noverride\n")

    def test_external_capture_observes_subshell_state(self):
        self.compare(r"""args=(value); declare -n depth=BASH_SUBSHELL; set -e
v=$(/usr/bin/printf '<%s>' "$depth" "${args[@]}"); echo "$v"
v=$(/usr/bin/printf '%s' "$BASH_COMMAND" "${args[@]}"); case "$v" in /usr/bin/printf*) echo command;; esac
export SHELLOPTS; args=(SHELLOPTS); v=$(/usr/bin/printenv "${args[@]}")
case ":$v:" in *:errexit:*) echo leaked;; *) echo cleared;; esac""",
                     0, b"<1><value>\ncommand\ncleared\n", minimum=5)

    def test_newline_filter_and_bracket_substitutions(self):
        self.env["LC_ALL"] = "en_US.UTF-8"
        self.compare(r"""v=$'🌸abc\na-71a\n雪'; printf '<%s>\n' "${v//[!$'\n']}"
v='a-71Bc]'; printf '<%s>\n' "${v//[a-c]}" "${v//[[:digit:]]}" "${v//[]-]}"
v=aba; printf '<%s>\n' "${v//[a]b}" "${v/#[a]}" "${v//[a]/x}" """,
                     0, b"<\n\n>\n<-71B]>\n<a-Bc]>\n<a71Bc>\n<a>\n<ba>\n<xbx>\n")

    def test_external_at_end_of_captured_function(self):
        self.compare(r"""f() { /bin/sh -c 'echo "$PPID"'; }
p=$(f); test "$p" = "$$" && echo direct
f() { local -x name="$1"; /bin/sh -c 'printf %s "$name"; exit 19'; }
name=outer; v=$(f 'two words'); echo "$?:$v:$name"
f() { /bin/echo before; echo after; }; v=$(f); echo "$v"
f() { trap 'echo leaving' RETURN; /bin/echo body; :; }; v=$(f); echo "$v" """,
                     0, b"direct\n19:two words:outer\nbefore\nafter\nbody\nleaving\n", minimum=5)

    def test_literal_external_wrapper_capture_and_fallback(self):
        self.compare(r"""f() { /bin/sh -c 'printf wrapped; exit 23'; }
v=$(f); printf '<%s:%s>' "$?" "$v"
v=$(f >/dev/null); printf '<%s:%s>' "$?" "$v"
f() { /usr/bin/printf '%s:%s' "$#" "$BASH_SUBSHELL"; }; v=$(f a b); printf '<%s>' "$v"
f() { /usr/bin/printf before; }; v=$(f); printf '<%s>' "$v"
f() { /usr/bin/printf after; }; v=$(f); printf '<%s>' "$v"
f() { /usr/bin/printenv SHELLOPTS; }; set -e; export SHELLOPTS; v=$(f)
case ":$v:" in *:errexit:*) echo leaked;; *) echo cleared;; esac""",
                     0, b"<23:wrapped><23:><2:1><before><after>cleared\n", minimum=5)

    def test_prompt_width_markers_and_literal_backslashes(self):
        self.compare(r"""p='日\[x\]\[y\]本'; printf '<%s>\n' "${p@P}"
p='\\[literal]$((3+4))'; printf '<%s>\n' "${p@P}" """,
                     0, "<日xy本>\n<\\[literal]7>\n".encode(), minimum=5)

    def test_styled_prompt_echo_and_midline_edit(self):
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, br"PS1='top\n\[\e[32m\]ready> \[\e[0m\]'" + b"\r")
                end = b"ready> \x1b[0m"
                self.read_until(fd, end)
                os.write(fd, b"echo ZX")
                echoed = self.read_until(fd, b"X")
                self.assertNotIn(end, echoed)
                os.write(fd, b"\x02Y\r")
                self.read_until(fd, b"ZYX\r\n")

    def test_parent_job_visibility_without_job_ownership(self):
        self.compare("""sleep 0.15 & p=$!
f() { jobs -p; }
test "$(jobs -p)" = "$p" && echo direct
test "$(true; f)" = "$p" && echo nested
test "$(jobs -p | cat)" = "$p" && echo pipe
(jobs -p); wait "$p"; echo "$?" """, 0, b"direct\nnested\npipe\n0\n")

    def test_posix_wait_reports_status_without_job_notice(self):
        sh = self.cwd / "sh"
        sh.symlink_to(TONARI)
        script = """/bin/sh -c 'kill -HUP $$' & p=$!
wait "$p"; code=$?; kill -l "$code"; exit "$code" """
        for argv, notice in (([TONARI], True), ([TONARI, "--posix"], False), ([sh], False)):
            with self.subTest(argv=argv):
                proc = subprocess.run([*argv, "-c", script], cwd=self.cwd, env=self.env,
                                      capture_output=True, timeout=5)
                self.assertEqual((proc.returncode, proc.stdout), (129, b"HUP\n"))
                if notice:
                    self.assertIn(b"Hangup", proc.stderr)
                else:
                    self.assertEqual(proc.stderr, b"")
        proc = self.command(sh, "wait 99999999")
        self.assertEqual(proc.returncode, 127)
        proc = self.command(sh, "wait %missing")
        self.assertEqual(proc.returncode, 127)
        self.assertIn(b"%missing: no such job", proc.stderr)

    def test_wait_evaluates_the_pid_subscript_when_a_child_finishes(self):
        script = """i=0; a=(old keep); plain=old
wait -n -p 'a[i++]'; printf '%s/%s/%s\\n' "$?" "$i" "${a[*]}"
wait -n -p 'a[0]'; printf '%s/%s\\n' "$?" "${a[*]}"
wait -n -p plain; printf '%s/%s\\n' "$?" "${plain-unset}"
declare -n dest=a
(sleep .03; exit 9) & p=$!
wait -n -p 'dest[i++]' "$p"; status=$?
[[ ${a[0]} == "$p" ]] && printf '%s/%s/%s\\n' "$status" "$i" "${a[1]}"
"""
        for shell in (TONARI,) if bash_version() < (5, 1) else (BASH, TONARI):
            with self.subTest(shell=shell):
                result = self.command(shell, script)
                self.assertEqual((result.returncode, result.stdout, result.stderr),
                                 (0, b"127/0/old keep\n127/old keep\n127/unset\n9/1/keep\n", b""))

    def test_wait_associative_pid_key_expands_an_unquoted_tilde(self):
        source = r"""shopt -u assoc_expand_once
HOME=/example; key='two words'; raw='~/from-data'
home=$HOME; account=~root
if [[ $1 == bash52 ]]; then
    # Ubuntu's 5.2.21 preserves the tilde; Debian's 5.2.37 expands it.
    # Check wait against an independent assignment on the reference shell.
    declare -A reference
    printf -v 'reference[~/job]' %s control
    case ${!reference[@]} in
        '~/job') home='~'; account='~root' ;;
        /example/job) ;;
        *) exit 1 ;;
    esac
fi
probe() {
    local -A result
    sleep .02 & local child=$!
    wait -n -p "$1" "$child" || return 1
    [[ ${!result[@]} == "$2" && ${result[@]} == "$child" ]]
}
probe 'result[~/job]' "$home/job" &&
probe 'result[~/"$key"]' "$home/two words" &&
probe 'result["~"/$key]' '~/two words' &&
probe 'result[\~/$key]' '~/two words' &&
probe 'result[$raw]' '~/from-data' &&
probe 'result[$HOME/job]' /example/job &&
probe 'result[~root/job]' "$account/job" &&
probe 'result[~no-such-tonari-login/job]' '~no-such-tonari-login/job' || exit 1
shopt -s assoc_expand_once
probe 'result[~/job]' '~/job'
"""
        for shell in ((TONARI, BASH) if bash_version() >= (5, 2) else (TONARI,)):
            with self.subTest(shell=shell):
                reference_mode = "bash52" if shell == BASH and bash_version() == (5, 2) else "default"
                result = self.command(shell, source, "shell", reference_mode)
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"", b""))

    def test_wait_reports_an_unwritable_shell_array_after_reaping(self):
        source = """probe() {
    local -n dest=$1
    local i=0 old=${dest[0]-}
    (sleep .02; exit 7) & local child=$!
    wait -n -p 'dest[i++]' "$child"; local status=$?
    wait -n -p 'dest[i++]'; local empty=$?
    [[ ${dest[0]-} == "$old" ]] || return 1
    echo "$status/$empty/$i"
}
for name in FUNCNAME BASH_SOURCE BASH_LINENO BASH_ARGC BASH_ARGV GROUPS; do
    probe "$name" || exit 1
done
unset GROUPS; declare -a GROUPS=()
sleep .02 & p=$!; wait -n -p 'GROUPS[0]' "$p"; [[ ${GROUPS[0]} == "$p" ]]
"""
        for shell in ((TONARI, BASH) if bash_version() >= (5, 2) else (TONARI,)):
            with self.subTest(shell=shell):
                result = self.command(shell, source)
                expected = b"1/127/0\n" if shell == TONARI else b"7/127/1\n"
                self.assertEqual((result.returncode, result.stdout), (0, expected * 6), result.stderr)
                self.assertEqual(result.stderr.count(b"variable may not be assigned a value"),
                                 6 if shell == TONARI else 0)

    def test_wait_readonly_pid_array_reports_the_failed_write(self):
        script = """i=0; readonly -a a=(keep)
wait -n -p 'a[i++]'; echo "$?:$i:${a[0]}"
(sleep .03; exit 9) & p=$!
wait -n -p 'a[i++]' "$p"; echo "$?:$i:${a[0]}"
"""
        result = self.command(TONARI, script)
        self.assertEqual((result.returncode, result.stdout), (0, b"127:0:keep\n1:0:keep\n"))
        self.assertIn(b"readonly variable", result.stderr)

    def test_wait_pid_subscript_treats_stored_command_syntax_as_data(self):
        script = """shopt -u array_expand_once
for kind in a A; do
  unset result; declare -$kind result
  (sleep .02) & p=$!
  wait -n -p 'result[$(echo invoked >marker)]' "$p"; echo "$?"
  [[ ! -e marker ]] || exit 2
done
"""
        result = self.command(TONARI, script)
        self.assertEqual((result.returncode, result.stdout), (0, b"1\n1\n"))
        self.assertEqual(result.stderr.count(b"invalid indirect array subscript"), 2)

    def test_wait_next_selected_ids_and_signals(self):
        version = self.command(BASH, 'echo "${BASH_VERSINFO[0]}.${BASH_VERSINFO[1]}"')
        if tuple(map(int, version.stdout.split(b"."))) < (5, 1):
            self.skipTest("wait -p requires Bash 5.1")
        self.compare("""sleep 0.18 & slow=$!
(sleep 0.04; exit 13) & fast=$!
wait -np id "$fast"; rc=$?; test "$fast" = "$id" && echo "first:$rc"
wait "$fast"; echo "again:$?"
wait -n -p id "$slow"; rc=$?; test "$slow" = "$id" && echo "last:$rc"
wait -np id; echo "empty:$?:${id-unset}" """,
                     0, b"first:13\nagain:13\nlast:0\nempty:127:unset\n")
        gate = self.cwd / "release-wait-child"
        os.mkfifo(gate)
        source = """trap 'seen=yes' USR1
read -r line <release-wait-child & slow=$!; result=old; echo ready
wait -np result "$slow"; rc=$?
test "$seen" = yes && test "$rc" -gt 128 && echo "interrupted:${result-unset}"
wait "$slow"; echo "$?" """
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell), gate.open("r+b", buffering=0) as release:
                with subprocess.Popen([shell, "-c", source], cwd=self.cwd, env=self.env,
                                      stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
                    try:
                        self.assertTrue(select.select([proc.stdout], [], [], 5)[0])
                        self.assertEqual(proc.stdout.readline(), b"ready\n")
                        # Keep the selected child blocked until wait has actually returned.
                        # A signal arriving between echo and wait may run its trap early.
                        deadline = time.monotonic() + 5
                        while time.monotonic() < deadline and proc.poll() is None:
                            proc.send_signal(signal.SIGUSR1)
                            if select.select([proc.stdout], [], [], 0.05)[0]:
                                break
                    finally:
                        release.write(b"go\n")
                    out, err = proc.communicate(timeout=5)
                    self.assertEqual((proc.returncode, out, err), (0, b"interrupted:unset\n0\n", b""))


    def test_getopts_clusters_scope_and_reset(self):
        self.compare("""set -- -abvalue -c -- tail; OPTIND=1
while getopts ':ab:c' op; do echo "$op:${OPTARG--}:$OPTIND"; done
echo "$op:${OPTARG--}:$OPTIND"
f() { local OPTIND=1; getopts xy o -xy; echo "$o:$OPTIND"; }
OPTIND=1; getopts xy o -xy; f; getopts xy o -xy; echo "$o:$OPTIND"
OPTIND=1; getopts ':b:' op -b; echo "$op:$OPTARG"
OPTIND=1; getopts ':a' op -z; echo "$op:$OPTARG" """,
                     0, b"a:-:1\nb:value:2\nc:-:3\n?:-:4\nx:1\ny:2\n::b\n?:z\n", minimum=5)

    def test_let_and_completion_definition(self):
        self.compare("""let 'x=2' 'x*=3'; echo "$?:$x"; let 'x-=6'; echo "$?:$x" """,
                     0, b"0:6\n1:0\n")
        self.compare("""complete -v -d -A directory -W one -P pre -o nospace name
complete -p name""", 0, b"complete -o nospace -d -v -W 'one' -P 'pre' name\n")

    def test_async_and_wait(self):
        self.compare("/bin/sh -c 'exit 17' & p=$!; wait \"$p\"; printf %s \"$?\"", 0, b"17")
        self.compare("false && touch unexpected & wait; printf ok", 0, b"ok")
        self.assertFalse((self.cwd / "unexpected").exists())
        self.compare("x=parent; (x=child; cd /; printf %s \"$x\"); printf :%s \"$x\"",
                     0, b"child:parent")
        self.compare("true | /bin/sh -c 'exit 9' & wait $!; printf %s \"$?\"", 0, b"9")

    def test_indexed_arrays_patterns_and_scope(self):
        self.compare('a=(one "two words" ""); a[5]=five; a+=("six"); '
                     'f() { local -a a=(inner); printf "<%s>" "${a[@]}"; }; '
                     'f; printf "|%s" "${!a[@]}"; printf "<%s>" "${a[@]}"',
                     0, b"<inner>|0|1|2|5|6<one><two words><><five><six>")
        self.compare('[[ "file42" =~ ^(file)([0-9]+)(x)?$ ]]; '
                     'printf "<%s>" "${BASH_REMATCH[@]}"', 0, b"<file42><file><42><>")
        self.compare('x=/a/b/x.txt; printf "<%s>" "${x##*/}" "${x%.*}" "${x#*/}" "${x%%/*}"',
                     0, b"<x.txt></a/b/x><a/b/x.txt><>")
        self.compare('n=2; printf "<%s>" "$((n++))" "$n" "$((++n))"', 0, b"<2><3><4>")

    def test_aliases_are_applied_when_commands_are_read(self):
        self.compare("alias ll='ls -alF'; type -t ll; shopt -s expand_aliases; "
                     "type -t ll; command -v ll; command -V ll", 0,
                     b"alias\nalias ll='ls -alF'\nll is aliased to `ls -alF'\n")
        self.compare("shopt -s expand_aliases\nalias a='printf yes | cat'\n"
                     "say() { a; }; unalias a; say; echo .", 0, b"yes.\n")
        self.compare("shopt -s expand_aliases\nalias headword='echo '; alias arg=expanded\n"
                     "headword arg; headword 'arg'", 0, b"expanded\narg\n")
        self.compare("shopt -s expand_aliases\nalias f='printf nested'\necho \"$(f)\"",
                     0, b"nested\n")

    def test_bash_combined_output_redirection_in_profiles(self):
        self.compare('f() { echo out; echo err >&2; }; if false; then true >&/dev/null; fi; '
                     'p="log file"; f >&"$p"; cat "$p"; f 1>&file; cat file; '
                     'f >log 2>&1; cat log', 0, b"out\nerr\n" * 3)
        self.compare('if false; then : 7>&not-a-number; fi; printf ok', 0, b"ok")

    def test_numbered_descriptors_and_exec(self):
        self.compare("exec 3>file; echo first >&3; f() { echo second >&3; }; f >unused; "
                     "exec 3>&-; cat file; test ! -s unused", 0, b"first\nsecond\n")
        self.compare('v=ok; export v; p=$$; export p; exec /bin/sh -c '
                     """'test "$p" = "$$" && printf %s "$v"'""", 0, b"ok")
        path = self.cwd / "redirect-script"
        path.write_text("exec 10>out\n" + "#padding\n" * 1800 + "printf end >&10\n")
        for shell in (TONARI, BASH):
            proc = subprocess.run([shell, path], cwd=self.cwd, env=self.env,
                                  capture_output=True, timeout=5)
            self.assertEqual((proc.returncode, proc.stderr), (0, b""))
            self.assertEqual((self.cwd / "out").read_text(), "end")

    def test_profile_source_names_and_environment_path(self):
        (self.cwd / "env file").write_text("export LOADED=env\n")
        self.env["BASH_ENV"] = "$HOME/env file"
        self.compare('printf %s "$LOADED"', 0, b"env")
        (self.cwd / "fn").write_text('f() { printf "<%s>" "${BASH_SOURCE[0]}" "${FUNCNAME[0]}"; }\n')
        self.compare('. ./fn; f', 0, b"<./fn><f>")
        self.env["SHELL"] = "/some/other/shell"
        self.compare('printf %s "$SHELL"', 0, b"/some/other/shell")

    def test_login_profile_precedence_and_logout(self):
        # The user's selected profile may source .bashrc itself.
        (self.cwd / ".bashrc").write_text("echo rc >> starts\n")
        (self.cwd / ".bash_logout").write_text("echo logout-$? >> ends\nfalse\n")
        for name in (".bash_profile", ".bash_login", ".profile"):
            (self.cwd / name).write_text(f'echo {name} >> starts\n'
                                         'if [ -n "$BASH_VERSION" ]; then . "$HOME/.bashrc"; fi\n')
        ends = self.cwd / "ends"
        starts = self.cwd / "starts"
        cmd = 'shopt -q login_shell || exit 8; trap \'echo trap-$? >> ends\' EXIT; false; logout 23'
        for name in (".bash_profile", ".bash_login", ".profile"):
            for shell in (BASH, TONARI):
                proc = subprocess.run([shell, "--login", "-c", cmd], cwd=self.cwd,
                                      env=self.env, capture_output=True, timeout=5)
                self.assertEqual(proc.returncode, 23, proc.stderr)
                self.assertEqual(starts.read_text().splitlines(), [name, "rc"])
                self.assertEqual(ends.read_text().splitlines(), ["logout-1", "trap-23"])
                starts.unlink()
                ends.unlink()
            (self.cwd / name).unlink()
        for shell in (BASH, TONARI):
            proc = self.command(shell, 'logout 2>/dev/null; echo $?')
            self.assertEqual((proc.stdout, proc.returncode), (b"1\n", 0))
            self.assertFalse(ends.exists())

    def test_interactive_tonari_rc(self):
        config = self.cwd / ".config/tonari/rc"
        config.parent.mkdir(parents=True)
        config.write_text('order+=:tonari\nexport PATH="$HOME/bin:$PATH"\n')
        bindir = self.cwd / "bin"
        bindir.mkdir()
        (bindir / "bash").symlink_to(TONARI)
        child = self.cwd / "child"
        child.write_text('#!/usr/bin/env bash\nprintf "%s/%s" "${BASH_VERSION##*-}" "${order-unset}"\n')
        child.chmod(0o755)
        (self.cwd / ".bashrc").write_text("order+=:bashrc\n")
        (self.cwd / ".bash_profile").write_text('order=login\n. "$HOME/.bashrc"\n')
        (self.cwd / "custom").write_text("order=custom\n")
        query = 'printf "%s" "$order"'

        def run(shell, *args, **overrides):
            proc = subprocess.run([shell, *args], cwd=self.cwd, env=self.env | overrides,
                                  stdin=subprocess.DEVNULL, capture_output=True, timeout=5)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            return proc.stdout

        self.assertEqual(run(TONARI, "-ic", query + '; printf "|"; ./child'), b":bashrc:tonari|tonari/unset")
        self.assertEqual(run(TONARI, "--login", "-ic", query), b"login:bashrc:tonari")
        self.assertEqual(run(BASH, "-ic", query), b":bashrc")
        self.assertEqual(run(BASH, "--login", "-ic", query), b"login:bashrc")
        for args, expected in ((["-c"], b""), (["--login", "-c"], b"login:bashrc"),
                               (["--norc", "-ic"], b""), (["--login", "--norc", "-ic"], b"login:bashrc"),
                               (["--rcfile", "custom", "-ic"], b"custom"), (["--posix", "-ic"], b"")):
            with self.subTest(args=args):
                self.assertEqual(run(TONARI, *args, query), expected)
        self.assertEqual(run(TONARI, child), b"tonari/unset")
        self.assertEqual(run(TONARI, "-c", query, SSH_CLIENT="test", SHLVL="0"), b":bashrc")
        sh = self.cwd / "sh"
        sh.symlink_to(TONARI)
        self.assertEqual(run(sh, "-ic", query), b"")

        xdg = self.cwd / "custom config"
        (xdg / "tonari").mkdir(parents=True)
        (xdg / "tonari/rc").write_text('order+=:xdg\n')
        for value in ("", "relative", str(xdg), str(self.cwd / "missing")):
            expected = {str(xdg): b":bashrc:xdg", str(self.cwd / "missing"): b":bashrc"}
            self.assertEqual(run(TONARI, "-ic", query, XDG_CONFIG_HOME=value),
                             expected.get(value, b":bashrc:tonari"))
        (self.cwd / ".bashrc").write_text('XDG_CONFIG_HOME="$HOME/custom config"\n')
        self.assertEqual(run(TONARI, "-ic", query), b":xdg")
        (self.cwd / ".bashrc").write_text("exit 31\n")
        proc = subprocess.run([TONARI, "-ic", query], cwd=self.cwd, env=self.env,
                              capture_output=True, timeout=5)
        self.assertEqual((proc.returncode, proc.stdout), (31, b""))

    def test_distribution_login_profile(self):
        skel = Path("/etc/skel")
        if not Path("/etc/debian_version").exists() or not all(
                (skel / name).is_file() for name in (".bashrc", ".profile")):
            self.skipTest("Debian or Ubuntu distribution profiles required")
        for name in (".bashrc", ".profile"):
            (self.cwd / name).write_bytes((skel / name).read_bytes())
        profiles = []
        for shell in (BASH, TONARI):
            proc = subprocess.run([shell, "--login", "-ic",
                                   'echo "$SHLVL/$HISTCONTROL/$HISTSIZE"; type -t ll; :'],
                                  cwd=self.cwd, env=dict(self.env, TERM="dumb"),
                                  capture_output=True, timeout=5)
            self.assertEqual(proc.returncode, 0, proc.stderr)
            if shell == TONARI:
                self.assertIn(proc.stderr, (b"", b"tonari: no job control in this shell\n"))
            profiles.append(proc.stdout)
        self.assertEqual(profiles[0], profiles[1])
        self.assertIn(b"ignoreboth", profiles[0])

    def test_login_flags_and_plain_command_startup(self):
        (self.cwd / ".bash_profile").write_text("profile=on\n")
        (self.cwd / ".bashrc").write_text("rc=on\n")
        envfile = self.cwd / "envfile"
        envfile.write_text("envfile=on\n")
        env = dict(self.env, BASH_ENV=str(envfile))
        cmd = 'printf "%s/%s/%s:" "${profile-off}" "${rc-off}" "${envfile-off}"; shopt -q login_shell'
        for args, expected, code in ((["-c"], b"off/off/on:", 1),
                                     (["--login", "-c"], b"on/off/on:", 0),
                                     (["--noprofile", "--login", "-c"], b"off/off/on:", 0),
                                     (["-ic"], b"off/on/off:", 1)):
            for shell in (BASH, TONARI):
                with self.subTest(args=args, shell=shell):
                    p = subprocess.run([shell, *args, cmd], cwd=self.cwd, env=env,
                                       capture_output=True, timeout=5)
                    self.assertEqual((p.stdout, p.returncode), (expected, code), p.stderr)

        # A noninteractive launcher can supply a login name without -l.
        # GNU's profile setting for this form is a build-time option.
        for flags, expected in (([], b"on/off/on:"), (["--noprofile"], b"off/off/on:")):
            p = subprocess.run(["-bash", *flags, "-c", cmd], executable=TONARI,
                               cwd=self.cwd, env=env, capture_output=True, timeout=5)
            self.assertEqual((p.stdout, p.stderr, p.returncode), (expected, b"", 0))

    def test_terminal_login_argv0_and_control_d(self):
        (self.cwd / ".bash_profile").write_text(
            'shopt -q login_shell && echo "$0 $SHLVL" >> login-seen\nPS1="tonari$ "\n')
        (self.cwd / ".bash_logout").write_text("echo end >> logged-out\n")
        for shell in (BASH, TONARI):
            fd = self.terminal_session(shell=shell, login=True)
            os.write(fd, b"\x04")
            ready, _, _ = select.select([fd], [], [], 5)
            self.assertTrue(ready, "shell did not finish")
            while select.select([fd], [], [], 5)[0]:
                try:
                    if not os.read(fd, 4096):
                        break
                except OSError as error:
                    if error.errno != errno.EIO:
                        raise
                    break
            else:
                self.fail("login shell did not close its terminal")
        self.assertEqual((self.cwd / "login-seen").read_text().splitlines(), ["-bash 1"] * 2)
        self.assertEqual((self.cwd / "logged-out").read_text().splitlines(), ["end"] * 2)

    def test_interactive_history_defaults_follow_input_mode(self):
        source = 'printf "<%s/%s>" "$HISTSIZE" "$HISTFILESIZE"'
        for shell in (BASH, TONARI):
            for override, expected in [({}, b"500/500"), ({"HISTSIZE": "37"}, b"37/37"),
                                       ({"HISTSIZE": "37", "HISTFILESIZE": "8"}, b"37/8")]:
                env = dict(self.env, **override)
                proc = subprocess.run([shell, "--norc", "-is"], env=env, cwd=self.cwd,
                                      input=(source + "\n").encode(), capture_output=True, timeout=5)
                self.assertEqual((proc.stdout, proc.returncode), (b"<" + expected + b">", 0))
            proc = subprocess.run([shell, "--norc", "-ic", source], env=self.env, cwd=self.cwd,
                                  capture_output=True, timeout=5)
            self.assertEqual((proc.stdout, proc.returncode), (b"</>", 0))

    def test_secondary_prompt_eof_saves_history_and_runs_logout(self):
        (self.cwd / ".bash_profile").write_text(
            'PS1="tonari$ "; PS2="MORE> "; HISTFILE=$PWD/saved-history\n')
        (self.cwd / ".bash_logout").write_text("echo end >> logged-out\n")
        # Apple Bash 3.2 returns to input at this secondary-prompt EOF.
        for shell in ((BASH, TONARI) if bash_version() >= (5, 0) else (TONARI,)):
            fd = self.terminal_session(shell=shell, login=True)
            os.write(fd, b"if true; then\r")
            self.read_until(fd, b"MORE> ")
            os.write(fd, b"\x04")
            while select.select([fd], [], [], 5)[0]:
                try:
                    if not os.read(fd, 4096):
                        break
                except OSError as error:
                    if error.errno != errno.EIO:
                        raise
                    break
            else:
                self.fail("login shell did not close its terminal after PS2 EOF")
            self.assertEqual((self.cwd / "logged-out").read_text(), "end\n")
            self.assertIn("if true; then", (self.cwd / "saved-history").read_text().splitlines())
            (self.cwd / "logged-out").unlink()
            (self.cwd / "saved-history").unlink()

    def test_profile_version_gate_and_nested_shell_level(self):
        self.compare('test -n "$BASH_VERSION" && (( BASH_VERSINFO[0] >= 3 )) && '
                     'test "${#BASH_VERSINFO[@]}" = 6 && '
                     'test "${BASH_VERSINFO[5]}" = "$MACHTYPE" && printf available',
                     0, b"available")
        self.env["SHLVL"] = "4"
        self.compare('printf "%s " "$SHLVL"; "$BASH" --noprofile -c \'printf %s "$SHLVL"\'; :',
                     0, b"5 6")

    def test_completion_helper_scope_and_indexed_arithmetic(self):
        self.compare('g() { unset -v x; x=written; }; f() { local x=inside; g; echo "$x"; }; '
                     'x=outside; f; echo "$x"; x=outside; shopt -s localvar_unset; f; echo "$x"',
                     0, b"written\nwritten\nwritten\noutside\n", minimum=5)
        self.compare('eval -- "a=(4 8)"; i=0; ((a[i++] += 3)); ((0 && a[i++])); '
                     'echo "${a[*]}/$i/$((a[i-1]))"', 0, b"7 8/1/7\n")
        for shell in (BASH, TONARI):
            p = self.command(shell, "set -v\necho seen\nset +v\necho quiet")
            self.assertEqual((p.returncode, p.stdout, p.stderr),
                             (0, b"seen\nquiet\n", b"echo seen\nset +v\n"))
        self.compare('compgen -A shopt histapp; compgen -A setopt verb; '
                     'shopt -uq hostcomplete; shopt -q hostcomplete; echo $?',
                     0, b"histappend\nverbose\n1\n")


    def test_completion_name_references(self):
        self.compare('''v=old
        f() { local -n dest=$1; dest+=!; printf '<%s:%s>' "${!dest}" "$dest"; }
        f v; declare -gn ref=v; declare ref=new; g() { local ref=inner; echo "$ref/$v"; }; g
        echo "$ref/$v"; declare -n list=items; list=(first second); list[4]=last
        declare -n slot='items[1]'; printf -v slot %s changed; unset -n slot
        [[ -R list ]] && printf '<%s>' "${list[@]}" "${!list[@]}"
        unset ref; printf '|%s' "${v-gone}"''', 0,
                     b"<v:old!>inner/new\nnew/new\n<first><changed><last><0><1><4>|gone", minimum=5)

    def test_history_fc_and_explicit_file_roundtrip(self):
        self.compare("history -s first; history -s last; fc -lnr -2147483648; "
                     "history -d -2147483648 2>/dev/null; echo $?", 0,
                     b"\t last\n\t first\n1\n")
        self.compare('history -c; history -s echo first; history -s echo second; '
                     'history -p "!!:$"; fc -ln -2 -1; fc -s second=changed -1 2>/dev/null; '
                     'history -w hist; history -c; history -r hist; '
                     'history 1 | sed "s/^ *[0-9]* *//"', 0,
                     b"second\n\t echo first\n\t echo second\nchanged\necho changed\n")

    def terminal_session(self, editing=False, shell=TONARI, login=False, blocked=(), with_pid=False, ignored=()):
        pid, fd = pty.fork()
        if pid == 0:
            try:
                # A driver itself launched as an asynchronous shell command can
                # inherit SIG_IGN. Model a terminal emulator starting a new shell.
                signal.signal(signal.SIGINT, signal.SIG_DFL)
                signal.signal(signal.SIGQUIT, signal.SIG_DFL)
                for sig in ignored:
                    signal.signal(sig, signal.SIG_IGN)
                if blocked:
                    signal.pthread_sigmask(signal.SIG_BLOCK, blocked)
                os.chdir(self.cwd)
                env = dict(self.env, PS1=PROMPT.decode(), TERM="xterm-256color" if editing else "dumb")
                options = [] if editing else ["--noediting"]
                argv = ["-bash", *options] if login else [str(shell), "--norc", *options]
                os.execve(shell, argv, env)
            finally:
                os._exit(125)
        def close():
            try:
                finished = os.waitpid(pid, os.WNOHANG)[0] == pid
            except ChildProcessError:
                finished = True
            if finished:
                os.close(fd)
                return
            try:
                foreground = os.tcgetpgrp(fd)
                if foreground > 0 and foreground != pid and foreground != os.getpgrp():
                    os.killpg(foreground, signal.SIGKILL)
            except OSError:
                pass
            try:
                os.killpg(pid, signal.SIGKILL)
            except ProcessLookupError:
                pass
            os.close(fd)
            try:
                os.waitpid(pid, 0)
            except ChildProcessError:
                pass
        self.addCleanup(close)
        self.read_until(fd, PROMPT)
        return (pid, fd) if with_pid else fd

    def test_variable_tab_uses_live_names_and_preserves_quoting(self):
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"TNR_UNIQUE_VALUE=expanded; TNR_UNIQUE_HIDDEN=old; unset TNR_UNIQUE_HIDDEN; echo ready''OK\r")
                self.read_until(fd, b"readyOK\r\n")
                for word, expected in [(b"$TNR_UNI", b"expanded"), (b'"${TNR_UNI', b"expanded"),
                                       (b"'$TNR_UNI", b"$TNR_UNIQUE_VALUE"),
                                       (b"\\$TNR_UNI", b"$TNR_UNI")]:
                    os.write(fd, b"printf '<%s>\\n' " + word + b"\t\r")
                    self.read_until(fd, b"<" + expected + b">\r\n")
                os.write(fd, b"complete -W WRONG printf; echo spec''OK\r")
                self.read_until(fd, b"specOK\r\n")
                os.write(fd, b"printf '<%s>\\n' $TNR_UNI\t\r")
                self.read_until(fd, b"<>\r\n")

    def test_private_history_spill_respects_shell_file_limit(self):
        # Both real files fit. The bookkeeping file would exceed the limit.
        source = """ulimit -f 1; sig=0; trap '((sig++))' XFSZ
        echo a >a; echo b >b
        for ((i=0;i<265;i++)); do
            if ((i%2)); then f=a; else f=b; fi
            history -s x; history -a "$f" || exit 1
        done
        echo "signals=$sig"
        """
        for shell in self.shells_for(5):
            result = self.command(shell, source)
            self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"signals=0\n", b""))
            self.assertEqual([(self.cwd / f).stat().st_size for f in ("a", "b")], [266, 268])

    def test_history_excluded_editor_expands_without_recording(self):
        journal = self.cwd / ".local/state/tonari/history"
        for content, output in [("echo !!", "echo old\n"), ("!!:p", "")]:
            with self.subTest(content=content):
                journal.unlink(missing_ok=True)
                script = (f" ed(){{ printf '{content}\\n' > \"$1\"; }}\n"
                          "echo old\n fc -e ed\n history\n exit\n")
                result = subprocess.run([TONARI, "--noprofile", "--norc", "-i"], input=script,
                                        cwd=self.cwd, env=dict(self.env, HISTCONTROL="ignorespace"),
                                        capture_output=True, text=True, timeout=5, check=True)
                self.assertEqual(result.stdout, "old\n" + output + "    1  echo old\n")
                self.assertEqual([s.split("\t")[-1] for s in journal.read_text().splitlines()], ["echo old"])

    def test_history_ignore_previous_in_pattern(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        for shell in self.shells_for(5):
            for pattern, previous, command, ignored in [
                    ("&*", "echo abc", "echo abcdef", True),
                    ("*&", "echo abc", "echo prefix echo abc", True),
                    ("&*", ": 'ab*'", ": 'abc'", False),
                    (r"\&*", "echo abc", "echo abcdef", False)]:
                with self.subTest(shell=shell, pattern=pattern, previous=previous):
                    (self.cwd / ".bash_history").write_text(previous + "\n")
                    journal.write_text("1\t9\t0\t/\t" + previous + "\n")
                    result = subprocess.run([shell, "--noprofile", "--norc", "-i"],
                                            input=command + "\n history >out\n exit\n", cwd=self.cwd,
                                            env=dict(self.env, HISTCONTROL="ignorespace", HISTIGNORE=pattern),
                                            capture_output=True, text=True, timeout=5, check=True)
                    expected = [previous] if ignored else [previous, command]
                    self.assertEqual((self.cwd / "out").read_text().splitlines(),
                                     [f"{i:5}  {s}" for i, s in enumerate(expected, 1)])
                    if shell == TONARI:
                        self.assertEqual([s.split("\t")[-1] for s in journal.read_text().splitlines()],
                                         expected)

    def test_history_replay_boundaries(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        cases = [
            ("echo OLD\nfc -e :; fc -s OLD=REPLAY", ["OLD", "OLD", "REPLAY"], ["echo OLD", "echo REPLAY"]),
            ("echo OLD\nfc -e :; history -s NEW", ["OLD", "OLD"], ["echo OLD", "NEW"]),
            ("echo two\nfc -sl tw=xx -1", ["two", "xxo"], ["echo two", "echo xxo"]),
            ("echo two\nfc -l -e - -1", ["two", "two"], ["echo two", "echo two"]),
            ("echo aa\necho bb\nfc -e : 1 2\nfc -s", ["aa", "bb", "aa", "bb", "bb"],
             ["echo aa", "echo bb", "echo aa", "echo bb", "echo bb"]),
            ("echo OLD\nfc -e false\n echo $?", ["OLD", "1"], ["echo OLD"]),
            (r""" ed(){ history 1; history -s 'echo ADDED'; printf 'echo A\n' > "$1"; }
echo OLD
fc -e ed
fc -s""", ["OLD", "    1  echo OLD", "A", "A"],
             ["echo OLD", "echo ADDED", "echo A", "echo A"]),
            (r""" ed(){ printf 'history 2\nif true; then\necho A\nfi\necho B\n' > "$1"; }
echo OLD
fc -e ed""", ["OLD", "    1  echo OLD", "    2  history 2", "A", "B"],
             ["echo OLD", "history 2", "if true; then echo A; fi", "echo B"]),
        ]
        for shell in self.shells_for(5):
            for script, output, expected in cases:
                with self.subTest(shell=shell, script=script):
                    (self.cwd / ".bash_history").unlink(missing_ok=True)
                    journal.unlink(missing_ok=True)
                    result = subprocess.run([shell, "--noprofile", "--norc", "-i"],
                                            input=script + "\n history\n exit\n", cwd=self.cwd,
                                            env=dict(self.env, HISTCONTROL="ignorespace"),
                                            capture_output=True, text=True, timeout=5, check=True)
                    self.assertEqual(result.stdout.splitlines(), output +
                                     [f"{i:5}  {s}" for i, s in enumerate(expected, 1)])
                    if shell == TONARI:
                        self.assertEqual([s.split("\t")[-1] for s in journal.read_text().splitlines()],
                                         expected)

    def test_history_replacement_after_deletion(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        for shell in self.shells_for(5):
            for op, last in [("fc -s before=after echo", "echo after"), ("history -s replacement", "replacement")]:
                with self.subTest(shell=shell, op=op):
                    (self.cwd / ".bash_history").unlink(missing_ok=True)
                    journal.unlink(missing_ok=True)
                    script = f"echo before\nif true; then\nhistory -d -1; {op}\nfi\n history\n exit\n"
                    result = subprocess.run([shell, "--noprofile", "--norc", "+O", "cmdhist", "-i"],
                                            input=script, cwd=self.cwd, env=dict(self.env, HISTCONTROL="ignorespace"),
                                            capture_output=True, text=True, timeout=5, check=True)
                    expected = ["echo before", "if true; then", last]
                    self.assertEqual(result.stdout.splitlines()[-3:],
                                     [f"{i:5}  {s}" for i, s in enumerate(expected, 1)])
                    if shell == TONARI:
                        self.assertEqual([s.split("\t")[-1] for s in journal.read_text().splitlines()],
                                         expected)

    def test_history_replay_erasedups_and_exit(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                journal.unlink(missing_ok=True)
                (self.cwd / ".bash_history").unlink(missing_ok=True)
                script = r""" ed(){ printf 'echo A\necho A\nhistory 3\nexit 9\necho unseen\n' > "$1"; }
echo OLD
fc -e ed
"""
                result = subprocess.run([shell, "--noprofile", "--norc", "+O", "cmdhist", "-i"],
                                        input=script, cwd=self.cwd, capture_output=True, text=True, timeout=5,
                                        env=dict(self.env, HISTCONTROL="ignorespace:erasedups"))
                self.assertEqual(result.returncode, 9)
                self.assertEqual(result.stdout.splitlines(),
                                 ["OLD", "A", "A", "    1  echo OLD", "    2  echo A", "    3  history 3"])
                if shell == TONARI:
                    self.assertEqual([s.split("\t")[-1] for s in journal.read_text().splitlines()],
                                     ["echo OLD", "echo A", "echo A", "history 3", "exit 9"])

    def test_history_large_replay_journal(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        journal.write_bytes(b"1\t9\t0\t/\techo OLD\nunfinished")
        block = ["{"] + [f": row-{i:04}-雪" for i in range(1800)] + ["}"]
        script = " ed(){ printf '%s\\n' '" + "\n".join(block) + "' > \"$1\"; }\nfc -e ed\necho LAST\n exit\n"
        result = subprocess.run([TONARI, "--noprofile", "--norc", "+O", "cmdhist", "-i"],
                                input=script, cwd=self.cwd, capture_output=True, text=True, timeout=10,
                                env=dict(self.env, HISTCONTROL="ignorespace", HISTSIZE="5000",
                                         HISTFILESIZE="5000", HISTTIMEFORMAT="%s"))
        self.assertEqual(result.stdout, "LAST\n")
        self.assertEqual(result.returncode, 0)
        rows = journal.read_text().splitlines()
        self.assertGreater(journal.stat().st_size, 65536)
        self.assertEqual([s.split("\t")[-1] for s in rows], ["echo OLD", *block, "echo LAST"])
        self.assertTrue(all(s.startswith("2\t") for s in rows[1:]))

    def test_history_replacement_keeps_submission_metadata(self):
        journal = self.cwd / ".local/state/tonari/history"
        for op in ("history -s newer", "fc -s echo"):
            with self.subTest(op=op):
                journal.unlink(missing_ok=True)
                script = f"echo OLD\nif true; then\ncd /; false; {op}\nfi\n exit\n"
                subprocess.run([TONARI, "--noprofile", "--norc", "+O", "cmdhist", "-i"],
                               input=script, cwd=self.cwd, env=dict(self.env, HISTCONTROL="ignorespace"),
                               capture_output=True, text=True, timeout=5, check=True)
                rows = [s.split("\t") for s in journal.read_text().splitlines()]
                self.assertEqual([r[-1] for r in rows], ["echo OLD", "if true; then", f"cd /; false; {op}",
                                                        "newer" if op.startswith("history") else "echo OLD"])
                for row in rows:
                    self.assertEqual(row[2], "0")
                    self.assertEqual(Path(row[3]).resolve(), self.cwd.resolve())

    def test_history_replay_consumed_input(self):
        journal = self.cwd / ".local/state/tonari/history"
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                journal.unlink(missing_ok=True)
                (self.cwd / ".bash_history").unlink(missing_ok=True)
                script = r""" ed(){ printf '# comment\necho A\necho !!\n)\necho unseen\n' > "$1"; }
echo OLD
fc -e ed
 echo status=$?
 history
 exit
"""
                result = subprocess.run([shell, "--noprofile", "--norc", "-i"], input=script, cwd=self.cwd,
                                        env=dict(self.env, HISTCONTROL="ignorespace"),
                                        capture_output=True, text=True, timeout=5, check=True)
                expected = ["echo OLD", "# comment", "echo A", "echo echo A", ")"]
                self.assertEqual(result.stdout.splitlines(), ["OLD", "A", "echo A", "status=2"] +
                                 [f"{i:5}  {s}" for i, s in enumerate(expected, 1)])
                if shell == TONARI:
                    self.assertEqual([s.split("\t")[-1] for s in journal.read_text().splitlines()], expected)

    def test_history_resize_preserves_published_numbers(self):
        # A previously printed number must still select the same retained command.
        result = subprocess.run([TONARI, "--noprofile", "--norc", "-i"],
                                input="echo one\necho two\necho three\necho four\n history 1\n"
                                      "HISTSIZE=2\n history\n history -d 4\n history\n exit\n",
                                cwd=self.cwd, env=dict(self.env, HISTCONTROL="ignorespace"),
                                capture_output=True, text=True, timeout=5, check=True)
        self.assertEqual(result.stdout.splitlines()[-4:],
                         ["    4  echo four", "    4  echo four", "    5  HISTSIZE=2", "    4  HISTSIZE=2"])

    def test_history_replacement_inside_replay(self):
        journal = self.cwd / ".local/state/tonari/history"
        for tail in (r"cd /\nfalse", "set +o history", r"HISTSIZE=2\necho last"):
            with self.subTest(tail=tail):
                journal.unlink(missing_ok=True)
                script = (" ed(){ printf 'if true; then\\nhistory -s newer\\nfi\\n"
                          + tail + "\\n' > \"$1\"; }\necho OLD\nfc -e ed\n exit\n")
                subprocess.run([TONARI, "--noprofile", "--norc", "+O", "cmdhist", "-i"], input=script,
                               cwd=self.cwd, env=dict(self.env, HISTCONTROL="ignorespace"),
                               capture_output=True, text=True, timeout=5)
                rows = [s.split("\t") for s in journal.read_text().splitlines()]
                self.assertEqual([r[-1] for r in rows[:4]],
                                 ["echo OLD", "if true; then", "history -s newer", "newer"])
                self.assertTrue(all(r[2] == "0" for r in rows[:4]))
                if tail.startswith("cd"):
                    self.assertEqual(rows[-2][2], "0")
                    self.assertEqual(Path(rows[-2][3]).resolve(), self.cwd.resolve())
                    self.assertEqual(rows[-1][2:], ["1", "/", "false"])

    def test_history_ignored_fc_replay(self):
        self.env.update(HISTCONTROL="ignorespace", HISTSIZE="100", HISTFILESIZE="100")
        journal = self.cwd / ".local/state/tonari/history"
        for shell in self.shells_for(5):
            for invocation in (" fc -s", " fc -s before=after", "fc -s"):
                with self.subTest(shell=shell, invocation=invocation):
                    journal.unlink(missing_ok=True)
                    (self.cwd / ".bash_history").unlink(missing_ok=True)
                    fd = self.terminal_session(editing=True, shell=shell)
                    os.write(fd, b"echo before\r")
                    self.read_until(fd, b"before\r\n" + (b"\x1b[?2004h" if shell == TONARI else b""))
                    os.write(fd, invocation.encode() + b"\r")
                    result = b"after" if "=" in invocation else b"before"
                    self.read_until(fd, b"\r\n" + result + b"\r\n")
                    os.write(fd, b" history >out; echo DON''E\r")
                    self.read_until(fd, b"DONE\r\n")
                    expected = ["echo before"]
                    if not invocation.startswith(" "):
                        expected.append("echo before")
                    elif "=" in invocation and shell != TONARI:
                        # Bash overwrites an unrelated entry for an excluded invocation.
                        expected = ["echo after"]
                    self.assertEqual((self.cwd / "out").read_text().splitlines(),
                                     [f"{i:5}  {s}" for i, s in enumerate(expected, 1)])
                    if shell == TONARI:
                        self.assertEqual([s.split("\t")[-1] for s in journal.read_text().splitlines()],
                                         expected)

    def test_history_delete_current_block(self):
        self.env.update(HISTCONTROL="ignorespace")
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        for shell in self.shells_for(5):
            for arg, removed in [("2", [2]), ("-2", [3]), ("-1", [4]),
                                 ("2-3", [2, 3]), ("2-4", [2, 3, 4]), ("1", [1])]:
                with self.subTest(shell=shell, arg=arg):
                    (self.cwd / ".bash_history").write_text("echo saved\n")
                    journal.write_text("1\t9\t0\t/\techo saved\n")
                    block = ["if true; then", f"history -d {arg}", " fi"]
                    result = subprocess.run([shell, "--noprofile", "--norc", "+O", "cmdhist", "-i"],
                                            input="\n".join(block + ["history", "exit", ""]),
                                            cwd=self.cwd, env=self.env, capture_output=True,
                                            text=True, timeout=5, check=True)
                    expected = [s for i, s in enumerate(["echo saved"] + block, 1) if i not in removed]
                    self.assertEqual(result.stdout.splitlines(),
                                     [f"{i:5}  {s}" for i, s in enumerate(expected + ["history"], 1)])
                    if shell == TONARI:
                        # The shared journal is append-only even when an older row is deleted.
                        saved = ["echo saved"] + [s for i, s in enumerate(block, 2) if i not in removed]
                        self.assertEqual([s.split("\t")[-1] for s in journal.read_text().splitlines()],
                                         saved + ["history", "exit"])

    def test_startup_history_duplicate_continuations(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        rc = self.cwd / "rc"
        block = ["if true; then", "echo x", "echo x", "fi"]
        for shell in self.shells_for(5):
            for rule, previous, added in [("erasedups", "echo x", block),
                                          ("erasedups", block[0], block[1:]),
                                          ("ignoredups", block[0], [])]:
                with self.subTest(shell=shell, rule=rule, previous=previous):
                    saved = ["echo before", previous]
                    (self.cwd / ".bash_history").write_text("".join(s + "\n" for s in saved))
                    journal.write_text("".join("1\t9\t0\t/\t" + s + "\n" for s in saved))
                    rc.write_text(f"shopt -u cmdhist; HISTCONTROL={rule}; HISTSIZE=99; HISTFILESIZE=200\n")
                    result = subprocess.run([shell, "--noprofile", "--rcfile", str(rc), "-i"],
                                            input="\n".join(block + ["history", "exit", ""]),
                                            cwd=self.cwd, env=self.env, capture_output=True,
                                            text=True, timeout=5, check=True)
                    expected = saved + added + ["history"]
                    self.assertEqual(result.stdout.splitlines(), ["x", "x"] +
                                     [f"{i:5}  {s}" for i, s in enumerate(expected, 1)])
                    if shell == TONARI:
                        self.assertEqual(journal.read_text().count("\techo before\n"), 1)
                        self.assertEqual(journal.read_text().count("\techo x\n"), expected.count("echo x"))

    def test_startup_history_duplicate_rotation_after_match(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        journal.write_text("1\t9\t0\t/\techo earlier\n1\t9\t0\t/\techo dup\n")
        self.env.update(HISTCONTROL="ignoreboth", HISTSIZE="100", HISTFILESIZE="100")
        fd = self.terminal_session(editing=True)
        for i, command in enumerate([b"echo dup", b"echo dup", b"echo other", b"echo other"]):
            os.write(fd, command + b"\r")
            self.read_until(fd, b"\x1b[?2004h")
            if i == 0:
                journal.rename(self.cwd / "old")
        os.write(fd, b" history >out; echo DON''E\r")
        self.read_until(fd, b"DONE\r\n")
        self.assertEqual((self.cwd / "out").read_text().splitlines(),
                         ["    1  echo earlier", "    2  echo dup", "    3  echo other"])
        self.assertEqual([s.split("\t")[-1] for s in journal.read_text().splitlines()], ["echo other"])

    def test_startup_history_duplicate_compaction(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        self.env.update(HISTCONTROL="erasedups", HISTSIZE="5000", HISTFILESIZE="5000")
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                rows = [s for i in range(2000) for s in (f": {i}", ":")]
                (self.cwd / ".bash_history").write_text("".join(s + "\n" for s in rows))
                journal.write_text("".join("1\t9\t0\t/\t" + s + "\n" for s in rows))
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b":\r: 0\rhistory >out; echo DON''E\r")
                self.read_edit_prompt(fd, b"DONE\r\n")
                expected = rows[2::2] + [":", ": 0", "history >out; echo DON''E"]
                self.assertEqual((self.cwd / "out").read_text().splitlines(),
                                 [f"{i:5}  {s}" for i, s in enumerate(expected, 1)])

    def test_startup_history_duplicate_rules_before_recall(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        self.env.update(HISTSIZE="4", HISTFILESIZE="100")
        rows = [f"echo {i}\n" for i in range(1, 7)]
        saved = "".join("1\t15\t0\t/\t" + row for row in rows)
        for shell in self.shells_for(5):
            for rule in ("ignoredups", "ignoreboth", "erasedups", "ignoredups:erasedups", "&"):
                for recall in (False, True):
                    with self.subTest(shell=shell, rule=rule, recall=recall):
                        self.env.update(HISTCONTROL="" if rule == "&" else rule,
                                        HISTIGNORE="unused:&" if rule == "&" else "")
                        (self.cwd / ".bash_history").write_text("".join(rows))
                        journal.write_text(saved)
                        fd = self.terminal_session(editing=True, shell=shell)
                        if recall:
                            os.write(fd, b"\x1b[A")
                            self.read_until(fd, b"echo 6")
                            os.write(fd, b"\x03")
                            self.read_until(fd, PROMPT)
                        erase = rule == "erasedups"
                        os.write(fd, b"echo 5\r" if erase else b"echo 6\r")
                        self.read_until(fd, b"5\r\n" if erase else b"6\r\n")
                        cmd = "echo $HISTCMD >num; history >out; echo DON''E"
                        os.write(fd, cmd.encode() + b"\r")
                        self.read_edit_prompt(fd, b"DONE\r\n")
                        self.assertEqual((self.cwd / "num").read_text(), "7\n")
                        expected = [4, 6, 5] if erase else [4, 5, 6]
                        self.assertEqual((self.cwd / "out").read_text().splitlines(),
                                         [f"{n:5}  echo {v}" for n, v in enumerate(expected, 4)]
                                         + [f"    7  {cmd}"])
                        if shell == TONARI:
                            self.assertEqual(journal.read_text().count("\techo 6\n"), 1)

    def test_startup_history_duplicate_uses_last_valid_snapshot_record(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        self.env.update(HISTCONTROL="ignoredups", HISTSIZE="10", HISTFILESIZE="100")
        for command, suffix in [(b"echo hi", b"bad\n1\t9\t0\t/\tbad\\q\n"),
                                (b"echo hi", b"1\t9\t0\t/\tpartial"),
                                (b"echo hi", b""), (b"echo a\\ b", b""),
                                (b": " + b"x" * 5000, b"")]:
            with self.subTest(length=len(command), suffix=suffix):
                saved = (b"2\t42\t9\t0\t/\t" + command.replace(b"\\", b"\\\\") + b"\r\n")
                journal.write_bytes(saved + suffix)
                fd = self.terminal_session(editing=True)
                if not suffix:
                    with journal.open("ab") as stream:
                        stream.write(b"1\t9\t0\t/\techo peer\n")
                # Read the echo meanwhile: a full terminal would block both sides.
                writer = threading.Thread(target=os.write, args=(fd, command + b"\r"))
                writer.start()
                self.read_until(fd, b"\x1b[?2004h")
                writer.join()
                os.write(fd, b"history >out; echo DON''E\r")
                self.read_edit_prompt(fd, b"DONE\r\n")
                self.assertEqual((self.cwd / "out").read_bytes().splitlines(),
                                 [b"    1  " + command, b"    2  history >out; echo DON''E"])

    def test_startup_event_numbers_beyond_retained_window(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        self.env.update(HISTSIZE="3", HISTFILESIZE="500")
        for shell in self.shells_for(5):
            for recall in (False, True):
                for op in ("history", "history -d 4; history", "echo $HISTCMD"):
                    with self.subTest(shell=shell, recall=recall, op=op):
                        rows = [f"echo {i}\n" for i in range(5)]
                        (self.cwd / ".bash_history").write_text("".join(rows))
                        journal.write_text("".join("1\t15\t0\t/\t" + row for row in rows))
                        fd = self.terminal_session(editing=True, shell=shell)
                        if recall:
                            os.write(fd, b"\x1b[A")
                            self.read_until(fd, b"echo 4")
                            os.write(fd, b"\x03")
                            self.read_until(fd, PROMPT)
                        cmd = op + " >result; echo DON''E"
                        os.write(fd, cmd.encode() + b"\r")
                        self.read_edit_prompt(fd, b"DONE\r\n")
                        expected = {"history": f"    4  echo 3\n    5  echo 4\n    6  {cmd}\n",
                                    "history -d 4; history": f"    4  echo 4\n    5  {cmd}\n",
                                    "echo $HISTCMD": "6\n"}
                        self.assertEqual((self.cwd / "result").read_text(), expected[op])

    def test_history_event_count_excludes_invalid_records_and_survives_rotation(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        self.env.update(HISTSIZE="3", HISTFILESIZE="5000")
        journal.write_bytes(b"1\t15\t0\t/\techo ok\r\n" * 4000
                            + b"invalid\n1\t15\t0\t/\tbad\\q\n\xff\n"
                            + b"1\t15\t0\t/\t" + b"x" * 70000 + b"\n"
                            + b"1\t15\t0\t/\techo last\r\n" * 5)
        fd = self.terminal_session(editing=True)
        os.write(fd, b"echo $HISTCMD >number; mv .local/state/tonari/history prev; "
                     b"history >out; echo $HISTCMD >>number; echo DON''E\r")
        self.read_until(fd, b"DONE\r\n")
        self.assertEqual((self.cwd / "number").read_bytes(), b"4007\n4007\n")
        self.assertTrue((self.cwd / "out").read_bytes().startswith(b" 4007  echo "))

    def test_history_cold_prefix_stays_with_recalled_file(self):
        self.env["INPUTRC"] = "/dev/null"
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        self.env.update(HISTSIZE="3", HISTFILESIZE="5000")
        for change in ("rotate", "truncate", "rewrite"):
            with self.subTest(change=change):
                journal.write_bytes(b"".join(b"1\t15\t0\t/\techo %d\n" % i for i in range(2500)))
                fd = self.terminal_session(editing=True)
                os.write(fd, b"\x1b[A")
                self.read_until(fd, b"echo 2499")
                if change == "truncate":
                    journal.write_bytes(b"")
                elif change == "rewrite":
                    journal.write_bytes(b"1\t15\t0\t/\t" + b"x" * 70000 + b"\n")
                else:
                    journal.replace(self.cwd / "prev")
                os.write(fd, b"\x15history -d 3; echo $? >status; history -s marker; echo DON''E\r")
                self.read_until(fd, b"DONE\r\n")
                self.assertNotEqual((self.cwd / "status").read_text(), "0\n")
                if change == "rotate":
                    os.write(fd, b"history >out; echo DON''E\r")
                    self.read_until(fd, b"DONE\r\n")
                    self.assertTrue((self.cwd / "out").read_bytes().startswith(b" 2500  echo 2499\n"))

    def test_history_zero_capacity_does_not_count_saved_events(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        self.env.update(HISTSIZE="0", HISTFILESIZE="500")
        for shell in self.shells_for(5):
            (self.cwd / ".bash_history").write_text("echo prev\n")
            journal.write_bytes(b"1\t15\t0\t/\techo prev\n")
            fd = self.terminal_session(editing=True, shell=shell)
            os.write(fd, b"echo $HISTCMD >number; history >>number; echo $HISTCMD >>number; echo DON''E\r")
            self.read_until(fd, b"DONE\r\n")
            self.assertEqual((self.cwd / "number").read_bytes(), b"0\n0\n")

    def test_history_incremental_import_skips_invalid_journal_bytes(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        journal.write_bytes(b"1\t15\t0\t/\techo start\n")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"history >start; echo DON''E\r")
        self.read_until(fd, b"DONE\r\n")
        with journal.open("ab") as stream:
            stream.write(b"1\t15\t0\t/\t" + b"x" * 9000 + b"\xff\n2\t42\t15\t0\t/\techo peer\r\n")
        os.write(fd, b"history -n; echo $? >code; history -n; echo $? >>code; history >out; echo DON''E\r")
        self.read_until(fd, b"DONE\r\n")
        self.assertEqual((self.cwd / "code").read_bytes(), b"0\n0\n")
        self.assertTrue((self.cwd / "out").read_bytes().endswith(b"    4  echo peer\n"))
        self.assertEqual((self.cwd / "out").read_bytes().count(b"echo peer"), 1)

    def test_startup_history_numbering_after_recall(self):
        self.env.update(HISTSIZE="3", HISTFILESIZE="500")
        for shell in self.shells_for(5):
            for recall in (False, True):
                for delete in (False, True):
                    with self.subTest(shell=shell, recall=recall, delete=delete):
                        rows = [f"echo {i}\n" for i in range(3)]
                        # The previous session can still be saving its history.
                        home = self.cwd / f"{shell.name}-{recall}-{delete}"
                        journal = home / ".local/state/tonari/history"
                        journal.parent.mkdir(parents=True)
                        self.env["HOME"] = str(home)
                        (home / ".bash_history").write_text("".join(rows))
                        journal.write_text("".join("1\t15\t0\t/\t" + row for row in rows))
                        fd = self.terminal_session(editing=True, shell=shell)
                        if recall:
                            os.write(fd, b"\x1b[A")
                            self.read_until(fd, b"echo 2")
                            os.write(fd, b"\x03")
                            self.read_until(fd, PROMPT)
                        cmd = (b"history -d 2; " if delete else b"") + b"history >result; echo DON''E"
                        os.write(fd, cmd + b"\r")
                        self.read_until(fd, b"DONE\r\n")
                        expected = (b"    2  echo 2\n    3  " if delete else
                                    b"    2  echo 1\n    3  echo 2\n    4  ")
                        self.assertEqual((self.cwd / "result").read_bytes(), expected + cmd + b"\n")

    def test_startup_history_limit_changes_do_not_restore_evicted_rows(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        self.env.update(HISTSIZE="3", HISTFILESIZE="500")
        for shell in self.shells_for(5):
            for change in ("HISTSIZE=1; HISTSIZE=10", "unset HISTSIZE", "HISTSIZE=10"):
                with self.subTest(shell=shell, change=change):
                    rows = [f"echo {i}\n" for i in range(3)]
                    (self.cwd / ".bash_history").write_text("".join(rows))
                    journal.write_text("".join("1\t15\t0\t/\t" + row for row in rows))
                    fd = self.terminal_session(editing=True, shell=shell)
                    cmd = change + "; history >result; echo DON''E"
                    os.write(fd, cmd.encode() + b"\r")
                    self.read_until(fd, b"DONE\r\n")
                    lines = (self.cwd / "result").read_text().splitlines()
                    expected = [] if change.startswith("HISTSIZE=1;") else ["echo 1", "echo 2"]
                    self.assertEqual([row.split(None, 1)[1] for row in lines], expected + [cmd])

    def test_startup_history_ignores_bad_rows(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        rows = b"".join(b"1\t15\t0\t/\techo %d\n" % i for i in range(3))
        self.env.update(HISTSIZE="3", HISTFILESIZE="500")
        journal.write_bytes(rows + b"bad\n" * 600 + b"1\t15\t0\t/\tbad\\q\n\xff\n")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"history >result\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_bytes(),
                         b"    2  echo 1\n    3  echo 2\n    4  history >result\n")

    def test_startup_history_repaired_tail_before_first_import(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        rows = b"".join(b"1\t15\t0\t/\techo %d\n" % i for i in range(3))
        self.env.update(HISTSIZE="10", HISTFILESIZE="500")
        journal.write_bytes(rows + b"1\t15\t0\t/\t" + b"x" * 32768)
        fd = self.terminal_session(editing=True)
        for cmd in (b":", b"history -n", b"history -n", b"history >result"):
            os.write(fd, cmd + b"\r")
            self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_bytes(),
                         b"    1  echo 0\n    2  echo 1\n    3  echo 2\n    4  :\n"
                         b"    5  history -n\n    6  history -n\n    7  history >result\n")

    def test_history_import_checks_owner_bytes_and_partial_peer_rows(self):
        cases = [
            (r"""history -s anchor; history -w log; echo peer >> log; history -s mine; history -a log
                 touch -t 202401010000 log; history -n log""", ["anchor", "mine", "peer"]),
            (r"""echo old >a; echo old >b; history -s loc; history -a a; history -s aux; history -a b
                 printf 'one\ntwo\n' >a; history -n a""", ["loc", "aux", "one", "two"]),
            (r"""echo old >a; history -s aa; history -s bb; history -a a
                 printf cc | dd of=a bs=1 seek=7 conv=notrunc 2>/dev/null; history -n a""",
             ["aa", "bb", "old", "cc"]),
            (r"""echo old >a; history -s aa; history -a a; history -s bb; history -a a
                 printf cc | dd of=a bs=1 seek=7 conv=notrunc 2>/dev/null
                 HISTFILE="$PWD/a"; HISTFILESIZE=1; history -n a""", ["aa", "bb", "cc"]),
            (r"""printf abcdef >a; history -r a; printf 'ghi\njkl\n' >>a; history -n a; history -n a; history -w a || exit 9""",
             ["abcdefghi", "jkl"]),
            (r"""printf 'old\n\343' >a; history -r a || exit 7
                 printf '\201\202\n' >>a; history -n a || exit 8; history -w a || exit 9""",
             ["old", "あ"]),
        ]
        for script, expected in cases:
            with self.subTest(expected=expected):
                p = self.command(TONARI, script + "; history -w result")
                self.assertEqual((p.returncode, p.stderr), (0, b""))
                self.assertEqual((self.cwd / "result").read_text().splitlines(), expected)

    def test_directional_search_preserves_the_selected_journal_occurrence(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        pad = b"1\t1\t0\t/\t: padding\n" * 16000
        rows = b"".join(b"1\t1\t0\t/\tv=needle" + c + b"\n" for c in (b"A", b"B", b"C", b"D", b"E"))
        self.env["HISTSIZE"] = "40"
        inputrc = self.cwd / "inputrc"
        inputrc.write_text('"\\C-xf": forward-search-history\n')
        self.env["INPUTRC"] = str(inputrc)
        for suffix, handler, truncate in [(b"", "history -d -1", False), (pad, "history -d -1", False),
                                          (pad, "history -s filler", False),
                                          (pad, "", True)]:
            with self.subTest(large_tail=bool(suffix), handler=handler):
                self.env["HISTSIZE"] = "40000" if suffix and handler == "history -d -1" else "40"
                journal.write_bytes(pad + rows + suffix)
                (self.cwd / "setup").write_text(f"trap '{handler or ':'}; echo CHANGED' USR1\n")
                pid, fd = self.terminal_session(editing=True, with_pid=True)
                os.write(fd, b". ./setup; echo BE''GIN\r")
                self.read_until(fd, b"BEGIN\r\n\x1b[?2004h")
                for keys, hit in [(b"\x12needle", b"E"), (b"\x12\x12\x12", b"B"), (b"\x18f", b"B"),
                                  (b"\x18f", b"C"), (b"\x18f", b"D")]:
                    os.write(fd, keys)
                    self.read_until(fd, b"needle': v=needle" + hit)
                if truncate:
                    journal.write_bytes(b"")
                else:
                    os.kill(pid, signal.SIGUSR1)
                    self.read_until(fd, b"CHANGED\r\n")
                os.write(fd, b"\x18f")
                self.read_until(fd, b"needle': v=needleE")
                os.write(fd, b"\r")
                self.read_until(fd, b"\x1b[?2004h")
                os.write(fd, b'printf %s "$v" >chosen\r')
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "chosen").read_bytes(), b"needleE")

    def test_quiet_prompt_reaps_jobs_and_preserves_wait_status(self):
        for shell in self.shells_for(5):
            commands = [b"set +m", b"(exit 23) & last=$!; /bin/sleep .08",
                        b"jobs > listing; wait \"$last\"; echo code-$?"]
            with self.subTest(shell=shell, mode="tty"):
                fd = self.terminal_session(shell=shell)
                for line in commands[:-1]:
                    os.write(fd, line + b"\n")
                    self.read_until(fd, PROMPT)
                os.write(fd, commands[-1] + b"\n")
                self.read_until(fd, b"code-23\r\n")
                self.assertEqual((self.cwd / "listing").read_bytes(), b"")
            with self.subTest(shell=shell, mode="pipe"):
                p = subprocess.run([shell, "--noprofile", "--norc", "-i"],
                                   cwd=self.cwd, env=self.env, input=b"\n".join(commands) + b"\nexit\n",
                                   capture_output=True, timeout=5)
                self.assertEqual(p.stdout, b"code-23\n")
                self.assertEqual((self.cwd / "listing").read_bytes(), b"")

    def test_unbind_custom_sequence_preserves_ordinary_input_and_prefixes(self):
        for shell in self.shells_for(5):
            fd = self.terminal_session(editing=True, shell=shell)
            for setup, typed, expected in [
                ("bind -r zb", b"azb", b"azb"),
                ("""bind '"zb": beginning-of-line'; bind -u beginning-of-line""", b"azb", b"azb"),
                ("""bind '"zbc": beginning-of-line'; bind -r zb""", b"azbX", b"aX"),
                (":", b"azbcX", b"Xa"),
                (r"bind -r '\C-a'", b"az\x01b", b"azb"),
            ]:
                with self.subTest(shell=shell, setup=setup, typed=typed):
                    os.write(fd, setup.encode() + b"; read -er -p 'read''OK ' reply; printf '<%s>\\n' \"$reply\"\r")
                    self.read_until(fd, b"readOK ")
                    os.write(fd, typed + b"\r")
                    self.read_until(fd, b"<" + expected + b">\r\n")

    def test_history_import_with_many_interleaved_writer_ranges(self):
        script = """history -s anchor; history -w log
        for ((i=0;i<800;i++)); do
            echo peer-$i >> log; history -s mine-$i; history -a log || exit 11
        done
        (history -n log; history -w child) || exit 12
        history -n log; history -w parent
        """
        p = self.command(TONARI, script)
        self.assertEqual((p.returncode, p.stderr), (0, b""))
        for name in ("child", "parent"):
            self.assertEqual((self.cwd / name).read_text().splitlines()[-500:],
                             [f"peer-{i}" for i in range(300, 800)])

    def test_resize_during_edit_affects_the_command_being_entered(self):
        import struct
        import termios
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"printf ")
                self.read_until(fd, b"printf ")
                fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 41, 103, 0, 0))
                os.write(fd, b"'size<%sx%s>\\n' \"$LINES\" \"$COLUMNS\"\r")
                self.read_until(fd, b"size<41x103>\r\n")

    def test_replaced_draft_keeps_bindings_and_foreground_input(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"echo discarded")
        self.read_until(fd, b"discarded")
        os.write(fd, b"\x15read -r v\rpayload\nprintf '<%s>\\n' \"$v\"\r")
        self.read_until(fd, b"<payload>\r\n")
        os.write(fd, b"""bind '"!":beginning-of-line'; echo bound''OK\r""")
        self.read_until(fd, b"boundOK\r\n")
        os.write(fd, b"echo bad\x15v=changed!#\r")
        os.write(fd, b"printf 'verified:%s\\n' \"$v\"\r")
        self.read_until(fd, b"verified:payload\r\n")

    def test_motion_burst_stops_before_custom_binding_and_child_input(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"""bind '"\\C-f":beginning-of-line'; echo configured''OK\r""")
        self.read_until(fd, b"configuredOK\r\n")
        os.write(fd, b"v=abc\x02\x06#\r")
        os.write(fd, b"printf '<%s>\\n' \"${v-unset}\"\r")
        self.read_until(fd, b"<unset>\r\n")
        # The command is accepted by the editor. Its foreground reader takes a
        # newline-delimited record already queued while the terminal is raw.
        os.write(fd, b"read -r v\x02\x1b[C\rchild payload\nprintf '<%s>\\n' \"$v\"\r")
        self.read_until(fd, b"<child payload>\r\n")

    def test_silent_terminal_read_restores_echo(self):
        for shell in self.shells_for(4):
            with self.subTest(shell=shell):
                fd = self.terminal_session(shell=shell)
                os.write(fd, b"read -rs -p 'Value? ' x; echo length=${#x}\n")
                # Wait for the real prompt after the echoed command line.
                self.read_until(fd, b"\r\nValue? ")
                os.write(fd, b"example\n")
                output = self.read_until(fd, PROMPT)
                self.assertIn(b"length=7", output)
                self.assertNotIn(b"example", output)
                os.write(fd, b"echo restored\n")
                self.assertIn(b"echo restored", self.read_until(fd, PROMPT))

    def test_disown_and_hangup_on_a_controlling_terminal(self):
        helper = self.cwd / "worker.py"
        helper.write_text("""import pathlib, signal, sys, time
name = sys.argv[1]
def hung_up(*_):
    pathlib.Path(name + '.hup').touch()
    sys.exit(0)
signal.signal(signal.SIGHUP, hung_up)
pathlib.Path(name + '.ready').touch()
for _ in range(500):
    if pathlib.Path(name + '.release').exists():
        pathlib.Path(name + '.alive').touch()
        break
    time.sleep(.01)
""")
        def await_files(paths):
            end = time.monotonic() + 4
            while time.monotonic() < end and not all(path.exists() for path in paths):
                time.sleep(.01)
            self.assertTrue(all(path.exists() for path in paths), paths)

        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(shell=shell)
                pid = os.tcgetpgrp(fd)
                names = [f"{pid}-{kind}" for kind in ("owned", "marked", "removed")]
                for name in names:
                    os.write(fd, f"{shlex.quote(sys.executable)} worker.py {name} &\n".encode())
                    self.read_until(fd, PROMPT)
                await_files([self.cwd / (name + ".ready") for name in names])
                os.write(fd, b"disown -h %2; disown %3; jobs -p >listed\n")
                self.read_until(fd, PROMPT)
                self.assertEqual(len((self.cwd / "listed").read_bytes().splitlines()), 2)
                os.kill(pid, signal.SIGHUP)
                await_files([self.cwd / (names[0] + ".hup")])
                for name in names[1:]:
                    (self.cwd / (name + ".release")).touch()
                await_files([self.cwd / (name + ".alive") for name in names[1:]])
                deadline = time.monotonic() + 4
                while time.monotonic() < deadline:
                    reaped, status = os.waitpid(pid, os.WNOHANG)
                    if reaped:
                        self.assertEqual(os.waitstatus_to_exitcode(status), -signal.SIGHUP)
                        break
                    time.sleep(.01)
                else:
                    self.fail("interactive shell did not exit after SIGHUP")

    def test_disown_job_id_pid_and_running_filter(self):
        self.compare("""exec 2>/dev/null
sleep .1 & p=$!; disown "$p"; jobs -p; wait "$p"; echo pid:$?
sleep .1 & sleep .1 & disown -r; jobs -p; echo all:$?
sleep .1 & p=$!; disown -h; test "$(jobs -p)" = "$p"; echo kept:$?; wait
disown %404; echo missing:$?
""", 0, b"pid:0\nall:0\nkept:0\nmissing:1\n", minimum=5)

    def test_interactive_alias_and_interrupt_trap(self):
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                legacy = shell == BASH and int(self.command(BASH, 'echo "${BASH_VERSINFO[0]}"').stdout) < 4
                self.check_interactive_alias_and_interrupt_trap(shell, legacy)

    def check_interactive_alias_and_interrupt_trap(self, shell, legacy=False):
        fd = self.terminal_session(shell=shell)
        os.write(fd, b"alias marker='printf A%sZ lias'\n")
        self.read_until(fd, PROMPT)
        os.write(fd, b"marker\n")
        self.assertIn(b"AliasZ", self.read_until(fd, PROMPT))
        os.write(fd, b"trap 'printf TRAP=%s! \"$?\"' INT; false\n")
        self.read_until(fd, PROMPT)
        os.write(fd, b"\x03")
        self.read_until(fd, b"TRAP=129!" if legacy else b"TRAP=1!")

    def test_foreground_executable_receives_terminal_before_read(self):
        helper = self.cwd / "first-read"
        helper.write_text(f"#!{sys.executable}\n" + """import os
assert os.tcgetpgrp(0) == os.getpgrp() == os.getpid()
print("reader-ready", flush=True)
print("read=" + input(), flush=True)
""")
        helper.chmod(0o755)
        for shell in (TONARI, BASH):
            with self.subTest(shell=shell):
                fd = self.terminal_session(shell=shell)
                os.write(fd, b"./first-read\n")
                self.read_until(fd, b"reader-ready\r\n")
                os.write(fd, b"hello\n")
                self.assertIn(b"read=hello\r\n", self.read_until(fd, PROMPT))

    def test_single_foreground_job_stops_and_resumes(self):
        helper = self.cwd / "stop-once"
        helper.write_text(f"#!{sys.executable}\n" + """import os, signal
os.kill(os.getpid(), signal.SIGSTOP)
assert os.tcgetpgrp(0) == os.getpgrp()
print("resumed-once")
raise SystemExit(23)
""")
        helper.chmod(0o755)
        for shell in (TONARI, BASH):
            with self.subTest(shell=shell):
                fd = self.terminal_session(shell=shell)
                os.write(fd, b"./stop-once marker\n")
                self.read_until(fd, PROMPT)
                os.write(fd, b"jobs\n")
                jobs = self.read_until(fd, PROMPT)
                self.assertIn(b"Stopped", jobs)
                self.assertIn(b"./stop-once marker", jobs)
                os.write(fd, b"fg\n")
                self.assertIn(b"resumed-once\r\n", self.read_until(fd, PROMPT))
                os.write(fd, b"echo status=$?\n")
                self.assertIn(b"status=23\r\n", self.read_until(fd, PROMPT))

    @unittest.skipUnless(sys.platform == "darwin", "Darwin suspended-spawn signal mask")
    def test_foreground_does_not_inject_blocked_sigcont(self):
        helper = self.cwd / "pending"
        helper.write_text(f"#!{sys.executable}\n" + """import signal
assert signal.SIGCONT in signal.pthread_sigmask(signal.SIG_BLOCK, [])
print("pending=" + str(signal.SIGCONT in signal.sigpending()))
""")
        helper.chmod(0o755)
        for shell in (TONARI, BASH):
            with self.subTest(shell=shell):
                fd = self.terminal_session(shell=shell, blocked=[signal.SIGCONT])
                os.write(fd, b"./pending\n")
                self.assertIn(b"pending=False\r\n", self.read_until(fd, PROMPT))

    def test_stop_and_resume_foreground_pipeline(self):
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                self.check_foreground_pipeline(self.terminal_session(shell=shell))

    def check_foreground_pipeline(self, fd):
        shell_group = os.tcgetpgrp(fd)
        os.write(fd, b"/bin/sh -c 'printf R%sY EAD; exec sleep 20' | cat\n")
        self.read_until(fd, b"READY")
        os.write(fd, b"\x1a")
        self.read_until(fd, b"Stopped")
        os.write(fd, b"printf 'STOP=%s\\n' $?; jobs; printf 'R3-%s\\n' STOPPED\n")
        stopped = self.read_until(fd, b"R3-STOPPED\r\n")
        self.assertIn(f"STOP={128 + signal.SIGTSTP}\r\n".encode(), stopped)
        self.assertIn(b"Stopped", stopped)
        os.write(fd, b"bg; jobs; printf 'R3-%s\\n' RUNNING\n")
        self.assertIn(b"Running", self.read_until(fd, b"R3-RUNNING\r\n"))
        os.write(fd, b"fg\n")
        end = time.monotonic() + 3
        while os.tcgetpgrp(fd) == shell_group and time.monotonic() < end:
            time.sleep(0.005)
        self.assertNotEqual(os.tcgetpgrp(fd), shell_group)
        os.write(fd, b"\x03")
        end = time.monotonic() + 3
        while os.tcgetpgrp(fd) != shell_group and time.monotonic() < end:
            time.sleep(0.005)
        self.assertEqual(os.tcgetpgrp(fd), shell_group)
        # A SIGCHLD prompt redraw can precede the status output on both shells.
        os.write(fd, b"printf 'STATUS=%s\\n' $?; printf 'R3-%s\\n' INTERRUPTED\n")
        self.assertIn(b"STATUS=130\r\n", self.read_until(fd, b"R3-INTERRUPTED\r\n"))

    def test_completion_command_callbacks(self):
        source = r"""marker=parent
callback() {
    marker=child
    printf '%s\n' "$2"
}
compgen -C callback -- '$(touch should-not-exist)' 2>/dev/null
printf '%s\n' "$marker"
"""
        self.compare(source, 0, b"$(touch should-not-exist)\nparent\n")
        self.assertFalse((self.cwd / "should-not-exist").exists())

        terminal = self.terminal_session(editing=True)
        os.write(terminal, b'reply() { COMPREPLY=("$2-$COMP_CWORD-${COMP_WORDS[0]}"); }; complete -F reply echo\r')
        self.read_until(terminal, b"\x1b[?2004h")
        os.write(terminal, b"echo target\t> completion-result\r")
        self.read_until(terminal, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "completion-result").read_text(), "target-1-echo\n")

    def test_quoted_directory_completion_keeps_plain_component_open(self):
        for name in ("realdir", "space dir", "a'b", "d$var"):
            (self.cwd / name).mkdir()
        (self.cwd / "linkdir").symlink_to("realdir")
        (self.cwd / "ff file").touch()
        cases = [
            (b"record 'rea\ttwo words'", b"realdir/two words"),
            (b'record "rea\ttwo words"', b"realdir/two words"),
            (b"record 'linkdir\ttwo words'", b"linkdir/two words"),
            (b"record 'lin\t/two words'", b"linkdir/two words"),
            (b"record 'rea/'" + b"\x02" * 2 + b"\t\x05", b"realdir/"),
            (b"record 'sp\tend", b"space dir/end"),
            (b"record 'a\tend", b"a'b/end"),
            (b"record 'd\tend", b"d$var/end"),
            (b"record 'ff\t", b"ff file"),
        ]
        for shell in self.shells_for(5):
            fd = self.terminal_session(editing=True, shell=shell)
            def run(line, expected):
                os.write(fd, line + b"\r")
                self.read_until(fd, b"ARG<" + expected + b">\r\n")
            os.write(fd, b"""record(){ printf 'ARG<%s>\\n' "$@"; }; echo sta''rted\r""")
            self.read_until(fd, b"started\r\n")
            for keys, expected in cases:
                with self.subTest(shell=shell, keys=keys):
                    run(keys, expected)
            if shell == TONARI:
                # GNU Bash 5.3.20 adds a second slash before the closing quote.
                for quote in (b"'", b'"'):
                    keys = b"record " + quote + b"rea" + quote + b"/tail" + b"\x02" * 6 + b"\t\x05"
                    run(keys, b"realdir/tail")
                # Keep a literal dollar in a double-quoted filename.
                run(b'record "d\tend', b"d$var/end")
            os.write(fd, b"""complete -d -o nospace record; bind 'set mark-directories off'; echo rea''dy\r""")
            self.read_until(fd, b"ready\r\n")
            run(b"record 'rea\t/two words'", b"realdir/two words")

            os.write(fd, b"""dirs(){ COMPREPLY=(realdir); }; complete -o filenames -F dirs record; echo re''set\r""")
            self.read_until(fd, b"reset\r\n")
            run(b"record 'rea\t/two words'", b"realdir/two words")

    def test_registered_word_ending_in_slash_preserves_argument_boundaries(self):
        (self.cwd / "realdir").mkdir()
        (self.cwd / "regular").touch()
        for shell in self.shells_for(5):
            fd = self.terminal_session(editing=True, shell=shell)
            setup = rb"""rec(){ printf 'ARGS[%s|%s|%s]\n' "$#" "$1" "$2"; }
words(){ COMPREPLY=( $(compgen -W 'missing/ regular/ realdir/' -- "$2") ); }
"""
            os.write(fd, setup + b"echo init''ialized\r")
            self.read_until(fd, b"initialized\r\n\x1b[?2004h")
            for generator in (b"-W 'missing/ regular/ realdir/'", b"-F words"):
                for files in (False, True):
                    opts = b"-o filenames " if files else b""
                    os.write(fd, b"complete " + opts + generator + b" rec; echo rea''dy\r")
                    self.read_until(fd, b"ready\r\n\x1b[?2004h")
                    for word, prefix in [(b"missing", b"mis"), (b"regular", b"reg"), (b"realdir", b"rea")]:
                        for quote in (b"", b"'"):
                            with self.subTest(shell=shell, generator=generator, files=files, word=word, quote=quote):
                                directory = files and word == b"realdir"
                                suffix = b"tail" + (quote if directory else b"")
                                os.write(fd, b"rec " + quote + prefix + b"\t" + suffix + b"\r")
                                expected = b"1|" + word + b"/tail|" if directory else b"2|" + word + b"/|tail"
                                self.read_until(fd, b"ARGS[" + expected + b"]\r\n\x1b[?2004h")

                    if shell == TONARI:
                        os.write(fd, b"rec 're\t\x13")
                        self.read_until(fd, b"  regular/")
                        os.write(fd, b"regular\rtail\r")
                        self.read_until(fd, b"ARGS[2|regular/|tail]\r\n\x1b[?2004h")

    @staticmethod
    def grid_rows(frame):
        # Treat the absolute horizontal cursor moves between cells as separators.
        return re.sub(rb"\x1b\[\d+C", b"\n", frame.replace(b"\r", b""))

    def test_completion_paging_and_width_independent_accept(self):
        for i in range(1, 66):
            (self.cwd / f"aa{i:02}").mkdir()
        self.env["NO_COLOR"] = "1"
        for width in (18, 80, 96, 97):
            fd = self.terminal_session(editing=True)
            os.write(fd, b'save(){ printf %s "$1" > chosen; }\r')
            self.read_until(fd, b"\x1b[?2004h")
            termios.tcsetwinsize(fd, (24, width))
            os.write(fd, b"save aa\t")
            page = self.read_until(fd, b"Tab select")
            if width > 18:
                self.assertIn(b"aa32/", page)
                self.assertNotIn(b"aa33/", page)
            os.write(fd, b"\x1b[B\x1b[C")
            self.read_until(fd, b"> aa02/")
            os.write(fd, b"\x1b[6~")
            self.read_until(fd, b"> aa10/" if width == 18 else b"> aa34/")
            os.write(fd, b"\x1b[5~\rX\r")
            self.read_until(fd, b"\x1b[?2004h")
            self.assertEqual((self.cwd / "chosen").read_text(), "aa02/X")

    def test_completion_quoted_variable_and_extension(self):
        (self.cwd / "Project One").mkdir()
        (self.cwd / "$HOME/Project One").mkdir(parents=True)
        (self.cwd / "Book.txt").touch()
        fd = self.terminal_session(editing=True)
        def enter(line):
            os.write(fd, line + b"\r")
            self.read_until(fd, b"\x1b[?2004h")
        enter(b'save(){ printf "<%s>" "$@" > chosen; }')
        for line in (b'save "$HOM\tPr\t', b'save "${HOME}"/Pr\t'):
            enter(line)
            self.assertEqual((self.cwd / "chosen").read_text(), f"<{self.cwd}/Project One/>")
        enter(b"save Bo.txt X" + b"\x02"*6 + b"\t")
        self.assertEqual((self.cwd / "chosen").read_text(), "<Book.txt><X>")
        enter(b"bind 'set skip-completed-text off'")
        enter(b"save Bo.txt" + b"\x02"*4 + b"\t")
        self.assertEqual((self.cwd / "chosen").read_text(), "<Book.txt.txt>")

    def test_completion_large_listing_marks_and_paging(self):
        for i in range(2100):
            path = self.cwd / f"entry{i:04}"
            path.touch()
            path.chmod(0o755 if i % 2 else 0o644)
        (self.cwd / "entrylink").symlink_to("entry0001")
        (self.cwd / "entrymissing").symlink_to("absent")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"bind 'set completion-query-items 0'; bind 'set page-completions off'\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b": entry\x1b?")
        listing = self.read_until(fd, b"entrymissing")
        self.assertEqual(re.findall(rb"entry\d{4}[*]?", listing),
                         [f"entry{i:04}".encode() + (b"*" if i % 2 else b"") for i in range(2100)])
        self.assertIn(b"entrylink*", listing)
        os.write(fd, b"\x15bind 'set page-completions on'\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b": entry\x1b?")
        page = self.read_until(fd, b"--More--")
        self.assertIn(b"entry0001*", page)
        self.assertNotIn(b"entry2099", page)
        os.write(fd, b" ")
        self.read_until(fd, b"--More--")
        os.write(fd, b"qZ")
        self.read_until(fd, b"entryZ")

    def test_picker_slash_filter_preserves_literal_and_hidden_directories(self):
        for i in range(128):
            (self.cwd / f"d{i:03}").mkdir()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"""save(){ printf '<%s>' "$@" >picked; }; """
                 b"""rows(){ COMPREPLY=(d* missing/); }; complete -o filenames -o nosort -F rows save; """
                 b"""bind 'set mark-directories off'\r""")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"save \t\x13/")
        self.read_until(fd, b"[1/1] filter> /")
        os.write(fd, b"\rX\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "picked").read_text(), "<missing/><X>")
        os.write(fd, b"save \t\x13d127")
        self.read_until(fd, b"[1/1] filter> d127")
        os.write(fd, b"\rX\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "picked").read_text(), "<d127X>")

    def test_completion_wrapped_pager_paste(self):
        fd = self.terminal_session(editing=True)
        words = b" ".join(bytes([c])*26 for c in b"abcd")
        os.write(fd, b"save(){ echo ran > ran; }; complete -W '" + words +
                 b"' save; bind 'set page-completions on'\r")
        self.read_until(fd, b"\x1b[?2004h")
        termios.tcsetwinsize(fd, (5, 20))
        os.write(fd, b"save \x1b?")
        page = self.read_until(fd, b"--More--")
        self.assertIn(b"b"*26, page)
        self.assertNotIn(b"c"*26, page)
        os.write(fd, b"\x1b[200~hi\nhello\x1b[201~")
        self.read_until(fd, b"hello")
        self.assertFalse((self.cwd / "ran").exists())
        os.write(fd, b"\x03")

    def test_completion_path_source_and_quoted_leaf(self):
        (self.cwd / "my dir").mkdir()
        (self.cwd / "my dir/xFile").touch()
        (self.cwd / "~root").mkdir()
        (self.cwd / "~root/xLiteral").touch()
        fd = self.terminal_session(editing=True)
        def enter(line):
            os.write(fd, line + b"\r")
            self.read_until(fd, b"\x1b[?2004h")
        enter(b"""D='my dir'; save(){ printf '<%s>' "$@" > chosen; }""")
        for line, expected in [(b"""save "$D"/'x""", "my dir/xFile"),
                               (b'save ~/"my', f"{self.cwd}/my dir/"),
                               (b'save \\~root/x', "~root/xLiteral")]:
            enter(line + b"\t")
            self.assertEqual((self.cwd / "chosen").read_text(), f"<{expected}>")

        (self.cwd / "src").mkdir()
        enter(b"""pick(){ COMPREPLY=('~/src'); }; complete -o filenames -F pick save""")
        enter(b"save \t")
        self.assertEqual((self.cwd / "chosen").read_text(), f"<{self.cwd}/src/>")
        enter(b"complete -r save")
        (self.cwd / "~").mkdir()
        enter(b"save \t\x13~/\rxLiteral")
        self.assertEqual((self.cwd / "chosen").read_text(), "<~/xLiteral>")

    def test_completion_short_last_row(self):
        self.env["NO_COLOR"] = "1"
        for i in range(1, 6):
            (self.cwd / f"aa{i:02}").mkdir()
        fd = self.terminal_session(editing=True)
        termios.tcsetwinsize(fd, (24, 97))
        os.write(fd, b"echo aa\t\t\x1b[C\x1b[B")
        self.read_until(fd, b"> aa03/")
        os.write(fd, b"\x07\x15echo aa\t\t\x1b[B\x1b[D")
        self.read_until(fd, b"> aa04/")

    def test_completion_list_confirmation(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"complete -W 'alpha beta gamma' save; bind 'set completion-query-items 3'\r")
        self.read_until(fd, b"\x1b[?2004h")
        for key in [b"n", b"y"]:
            os.write(fd, b"\x15save \x1b?")
            self.read_until(fd, b"Display all 3 possibilities?")
            os.write(fd, key)
            output = self.read_until(fd, PROMPT + b"save ")
            self.assertEqual(b"alpha  beta  gamma" in output, key == b"y")

    def test_native_completion_insertion_listing_and_typeahead(self):
        self.env["PATH"] = f"{self.cwd}:{self.cwd}"
        (self.cwd / "safe path").mkdir()
        (self.cwd / "x-link").symlink_to("safe path")
        (self.cwd / "item-as").touch()
        (self.cwd / "item-at").touch()
        (self.cwd / ".item-hidden").touch()
        (self.cwd / "tool-allowed").symlink_to("/bin/sh")
        (self.cwd / "tool-denied").touch()
        fd = self.terminal_session(editing=True)

        def send(keys, marker):
            os.write(fd, keys)
            return self.read_until(fd, marker)

        clear = b"\x15"
        send(b": it\tX", PROMPT + b": item-aX")
        send(clear + b": it\t", PROMPT + b": item-a")
        (self.cwd / "item-au").touch()
        send(b"\x1b?", b"item-as  item-at  item-au")
        send(clear + b": x-l\tmore", PROMPT + b": x-linkmore")
        send(clear + b": x-link\tmore", PROMPT + b": x-link/more")
        send(clear + b"tool-\targ", PROMPT + b"tool-allowed arg")
        send(clear + b"complete -d -o nospace -o default demo\r", b"\x1b[?2004h")
        send(b"demo safe\tmore", PROMPT + b"demo safe\\ path/more")
        send(clear + b"demo item-at\targ", PROMPT + b"demo item-atarg")
        send(clear + b"complete -W 'start stop start' demo\r", b"\x1b[?2004h")
        send(b"demo s\t", PROMPT + b"demo st")
        listing = send(b"\t", b"  stop")
        self.assertIn(b"> start\n  stop", self.grid_rows(listing))

    def test_transposed_command_suggestion(self):
        self.env["PATH"] = str(self.cwd)
        target = self.cwd / "sample"
        target.write_text("#!/bin/sh\nprintf '<%s>\\n' \"$@\" >>ran\n")
        target.chmod(0o755)
        fd = self.terminal_session(editing=True)
        typo = b'  sapmle  -- "a b"'
        fixed = b'  sample  -- "a b"'
        for action in (b"\r", b"X\x7f\x1b[C\r", b"\x1b[C\x1f\r"):
            os.write(fd, typo + b"\r")
            self.read_until(fd, b"\x1b[2m" + fixed + b"\x1b[0m")
            os.write(fd, action)
            self.read_until(fd, b"\x1b[?2004h")
            self.assertFalse((self.cwd / "ran").exists())
        os.write(fd, b"set +h\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, typo + b"\r")
        self.read_until(fd, b"\x1b[2m" + fixed)
        os.write(fd, b"\x1b[C")
        self.read_until(fd, PROMPT + fixed)
        self.assertFalse((self.cwd / "ran").exists())
        os.write(fd, b"\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "ran").read_bytes(), b"<-->\n<a b>\n")

    def test_command_suggestion_eligibility(self):
        self.env["PATH"] = str(self.cwd)
        fd = self.terminal_session(editing=True)
        def run(line):
            os.write(fd, line + b"\r")
            return self.read_until(fd, b"\x1b[?2004h")
        run(b"abc(){ echo corrected >>ran; }; acb(){ return 127; }")
        def accept_after_probe():
            # The initial prompt precedes the bounded correction lookup. Give
            # it time to finish before pressing Right, including in negative cases.
            time.sleep(.06)
            run(b"\x1b[C")
        run(b"bac")
        accept_after_probe()
        self.assertEqual((self.cwd / "ran").read_bytes(), b"corrected\n")
        (self.cwd / "ran").unlink()
        for line in (b"acb", b"bac | :", b"X=1 bac", b"bac >redirect", b"bac $(echo arg)", b"./bac",
                     b"alias typo=bac; typo", b"! bac", b"command bac"):
            run(line)
            accept_after_probe()
            self.assertFalse((self.cwd / "ran").exists(), line)
        run(b"bca(){ echo ambiguous >>ran; }")
        run(b"bac")
        accept_after_probe()
        self.assertFalse((self.cwd / "ran").exists())
        run(b"unset -f bca; TONARI_COMMAND_CORRECTION=0")
        run(b"bac")
        accept_after_probe()
        self.assertFalse((self.cwd / "ran").exists())
        run(b"unset TONARI_COMMAND_CORRECTION; command_not_found_handle(){ echo handled >>hook; return 127; }")
        run(b"bac")
        accept_after_probe()
        self.assertEqual((self.cwd / "hook").read_bytes(), b"handled\n")
        self.assertFalse((self.cwd / "ran").exists())

    def test_command_correction_with_job_notice_and_trap(self):
        self.env["PATH"] = str(self.cwd)
        pid, fd = self.terminal_session(editing=True, with_pid=True)
        os.write(fd, b"bind 'set keyseq-timeout 4000'; set -bm; sample(){ echo yes >>ran; }; trap 'unset -f sample; echo changed' USR1\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"/bin/sleep 0.30 &\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"sapmle\r")
        self.read_until(fd, b"\x1b[2msample\x1b[0m")
        out = self.read_until(fd, b"Done")
        if b"\x1b[2msample" not in out.split(b"Done", 1)[1]:
            self.read_until(fd, b"\x1b[2msample")
        # A trap may run while the editor waits for the final byte of Right.
        os.write(fd, b"\x1b[")
        time.sleep(.02)
        os.kill(pid, signal.SIGUSR1)
        data = self.read_until(fd, b"changed\r\n")
        if PROMPT not in data.split(b"changed\r\n", 1)[1]:
            self.read_until(fd, PROMPT)
        os.write(fd, b"C\r")
        out = self.read_until(fd, b"\x1b[?2004h")
        self.assertNotIn(b"sample: command not found", out)
        self.assertFalse((self.cwd / "ran").exists())

    def test_completion_display_sources_and_monochrome(self):
        for folder in ("ech", "p-dir"):
            (self.cwd / folder).mkdir()
        (self.cwd / "p-file").touch()
        exe = self.cwd / "p-run"
        exe.touch()
        exe.chmod(0o755)
        fd = self.terminal_session(editing=True)
        def listing(line, end):
            os.write(fd, line + b"\x1b?")
            return self.read_until(fd, end)
        def configure(line):
            os.write(fd, b"\x15" + line + b"\r")
            self.read_until(fd, b"\x1b[?2004h")
        configure(b"NO_COLOR=1; complete -o nosort -c cmds; complete -G 'p-*' glob")
        listing(b"ech", b"ech/  echo*")
        configure(b":")
        data = listing(b"glob p-", b"p-run*")
        self.assertIn(b"p-dir/  p-file  p-run*", data)
        configure(b":")
        os.write(fd, b"cmds ./p-\x1b?")
        data = self.read_until(fd, b"./p-dir/")
        if b"./p-run*" not in data:
            data += self.read_until(fd, b"./p-run*")
        self.assertIn(b"./p-dir/", data)
        self.assertIn(b"./p-run*", data)
        configure(b"unset NO_COLOR; TERM=ansi-mono; LS_COLORS=di=35:ex=36")
        data = listing(b": p-", b"p-dir/  p-file  p-run*")
        self.assertNotIn(b"\x1b[35m", data)
        configure(b"TERM=screen.xterm-r6")
        listing(b": p-", b"p-dir/  p-file  p-run*")
        configure(b"TERM=vte")
        data = listing(b": p-", b"p-run*\x1b[0m")
        self.assertIn(b"\x1b[35mp-dir/", data)
        configure(b"unset LS_COLORS LSCOLORS")
        data = listing(b": p-", b"p-run*\x1b[0m")
        directory, executable = (b"34", b"32") if sys.platform == "darwin" else (b"01;34", b"01;32")
        self.assertIn(b"\x1b[" + directory + b"mp-dir/", data)
        self.assertIn(b"\x1b[" + executable + b"mp-run*", data)

    def test_completion_display_for_learned_paths(self):
        folder = self.cwd / "project"
        folder.mkdir()
        exe = folder / "learn-tool"
        exe.touch()
        exe.chmod(0o755)
        (folder / "learn-data").mkdir()
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        journal.write_text(f"1\t1\t0\t{self.cwd}\t: project/learn-data\n"
                           f"1\t1\t0\t{self.cwd}\t: project/learn-tool\n")
        self.env["LS_COLORS"] = "di=35:ex=36"
        fd = self.terminal_session(editing=True)
        os.write(fd, b": learn-\x1b?")
        output = self.read_until(fd, b"\x1b[35mproject/learn-data/")
        if b"\x1b[36mproject/learn-tool*" not in output:
            self.read_until(fd, b"\x1b[36mproject/learn-tool*")

    def test_completion_display_marks_colors_and_raw_choice(self):
        (self.cwd / "mark-dir").mkdir()
        (self.cwd / "mark-file").touch()
        exe = self.cwd / "mark-run"
        exe.touch()
        exe.chmod(0o755)
        self.env.update(PATH=str(self.cwd), LS_COLORS="di=35:ex=36")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"printf '<%s>' mark-\t\x13")
        data = self.read_until(fd, b"mark-run*\x1b[0m")
        self.assertIn(b"\x1b[35mmark-dir/\x1b[0m", data)
        self.assertIn(b"  mark-file\n", self.grid_rows(data))
        self.assertIn(b"\x1b[36mmark-run*", data)
        os.write(fd, b"run\r>chosen\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_text(), "<mark-run>")
        os.write(fd, b"NO_COLOR=1; bind 'set mark-directories off'\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b": mark-\x1b?")
        data = self.read_until(fd, b"mark-dir/  mark-file  mark-run*")
        self.assertNotIn(b"\x1b[35m", data)
        # A repeated slash after an expanded parent still names that parent's file.
        os.write(fd, b"\x15D=$PWD\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b": $D//mark-r\x1b?")
        self.read_until(fd, b"$D//mark-run*")
        # Large listings classify their files on worker threads in row order.
        many = self.cwd / "many"
        many.mkdir()
        expected = []
        for i in range(900):
            path = many / f"m{i:03}"
            if i % 50 == 7:
                path.mkdir()
                expected.append(f"many/m{i:03}/")
            elif i * i % 7 < 3:
                path.touch()
                path.chmod(0o755)
                expected.append(f"many/m{i:03}*")
            else:
                path.touch()
                expected.append(f"many/m{i:03}")
        os.write(fd, b"\x15: many/m\x1b?")
        self.read_until(fd, b"Display all 900 possibilities?")
        os.write(fd, b"y")
        data = self.read_until(fd, expected[-1][5:].encode())
        self.assertEqual(re.findall(rb"m\d{3}[/*]?", data), [x[5:].encode() for x in expected])
        os.write(fd, b"\x15complete -o nosort -W 'mark-run mark-dir mark-data/' demo\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"demo mark-\x1b?")
        self.read_until(fd, b"mark-run  mark-dir  mark-data/")
        # A callback may spell the home directory as $HOME; its file keeps the mark.
        os.write(fd, b"\x15HOME=$PWD; pick() { COMPREPLY=('$HOME/mark-file' '$HOME/mark-run'); }; "
                     b"complete -o filenames -F pick show\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"show $HOME/mark-\x1b?")
        self.read_until(fd, b"$HOME/mark-file  $HOME/mark-run*")
        # Tab inserts \$HOME literally unless the typed word starts with $HOME/.
        os.write(fd, b"\x15show m\x1b?")
        self.read_until(fd, b"$HOME/mark-file  $HOME/mark-run\r\r\n")
        # The shell joins "$HOME//x" under HOME, not at the root.
        os.write(fd, b"\x15pick() { COMPREPLY=('$HOME//mark-file' '$HOME//mark-run'); }\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"show $HOME//mark-\x1b?")
        self.read_until(fd, b"$HOME//mark-file  $HOME//mark-run*")
        # A literal "$HOME//many" names no directory here, so Tab adds no slash.
        # With -o noquote the word is inserted unchanged and names HOME's file.
        os.write(fd, b"\x15bind 'set mark-directories on'; pick() { COMPREPLY=('$HOME//many'); }; "
                     b"save() { printf '<%s>' \"$@\" > result; }; complete -o filenames -F pick save\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"save b\t")
        self.read_until(fd, b"HOME//many")
        os.write(fd, b"\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_text(), "<$HOME//many>")
        # A quote the user opened stays in the inserted word: single quotes keep
        # $HOME literal and either quote keeps ~ literal, even with -o noquote.
        # A closed quote is respelled unquoted, and a quote opened mid-word
        # still encloses the inserted choice. "~user/x" names that user's home.
        import pwd
        user = pwd.getpwuid(os.getuid())
        for options, reply, typed, expected in [
            ("-o noquote", "$HOME/many", "'$HOME/ma", "<$HOME/many>"),
            ("-o noquote", "~/many", '"~/ma', "<~/many>"),
            ("", "~/many", '"$HOME/ma', "<~/many>"),
            ("-o noquote", "$HOME/many", "'$HOME'/ma", "/many/"),
            ("", "~/many", "~/ma", "/many/"),
            ("", "$HOME/many", "$HOME/'ma|' next", "/many/><next"),
            ("", "~+/.", "~+/", "/./"),
            ("-o noquote", "$HOME/many", "x'ma", "<$HOME/many>"),
            ("", "~/many", '$HOME/"ma', "<~/many>"),
            ("", f"~{user.pw_name}/.", f"~{user.pw_name}/", f"<{user.pw_dir}/./>"),
        ]:
            with self.subTest(options=options, typed=typed):
                os.write(fd, f"\x15complete -r save; pick() {{ COMPREPLY=('{reply}'); }}; "
                             f"complete -o filenames {options} -F pick save\r".encode())
                self.read_until(fd, b"\x1b[?2004h")
                # "|" marks the cursor; the rest of the line follows it.
                before, _, after = typed.partition("|")
                os.write(fd, f"save {before}{after}".encode() + b"\x1b[D" * len(after) + b"\t")
                self.read_until(fd, reply.rsplit("/", 1)[1].encode())
                os.write(fd, b"\r")
                self.read_until(fd, b"\x1b[?2004h")
                result = (self.cwd / "result").read_text()
                if not expected.startswith("<"):
                    # Expanded under HOME or PWD, both this session's directory.
                    self.assertTrue(result.startswith("</") and result.endswith(expected + ">"), result)
                    base = result[1:-len(expected) - 1]
                    self.assertEqual(os.path.realpath(base), os.path.realpath(self.cwd))
                else:
                    self.assertEqual(result, expected)
        os.write(fd, b"\x15bind 'set mark-directories off'\r")
        self.read_until(fd, b"\x1b[?2004h")
        tilde_dir = self.cwd / "tl"
        (tilde_dir / "~").mkdir(parents=True)
        (tilde_dir / "other").mkdir()
        # A callback's bare "~" beside a literal "./~" directory gains a slash
        # and continues as a path, as on Bash.
        os.write(fd, b"cd tl; bind 'set mark-directories on'; complete -r save; pick() { COMPREPLY=('~'); }; "
                     b"complete -o filenames -o noquote -F pick save\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"save b\t")
        self.read_until(fd, b"~/")
        os.write(fd, b"child\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertTrue((self.cwd / "tl" / "result").read_text().endswith("/child>"))
        os.write(fd, b"cd ..; bind 'set mark-directories off'\r")
        self.read_until(fd, b"\x1b[?2004h")
        # A filesystem directory named "~" stays literal when picked.
        for spec in (b"complete -r save", b"complete -f save", b"complete -o plusdirs -W xyz save"):
            with self.subTest(spec=spec):
                os.write(fd, b"cd tl; " + spec + b"\r")
                self.read_until(fd, b"\x1b[?2004h")
                os.write(fd, b"save \t")
                self.read_until(fd, b"other")
                os.write(fd, b"\t")
                self.read_until(fd, b"Enter insert")
                os.write(fd, b"\x13~\r")
                self.read_until(fd, b"\x1b[J")
                os.write(fd, b"\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((tilde_dir / "result").read_text(), "<~>")
                os.write(fd, b"cd ..\r")
                self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"bind 'set mark-directories on'\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick() { COMPREPLY=('$HOME/mark-file' '$HOME/mark-run'); }; "
                     b"complete -o filenames -o noquote -F pick show\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"show \\$HOME/mark-\x1b?")
        self.read_until(fd, b"$HOME/mark-file  $HOME/mark-run*")
        # Typeahead is drawn while a large listing checks its files, before the rows.
        slow = self.cwd / "slow"
        slow.mkdir()
        # Enough files that a runner with few cores is still classifying when
        # the key arrives.
        for i in range(20000):
            path = slow / f"s{i:05}"
            path.touch()
            path.chmod(0o755)
        os.write(fd, b"\x15bind 'set completion-query-items 0'\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b": slow/s\x1b?")
        time.sleep(0.002)
        os.write(fd, b"@")
        data = self.read_until(fd, b"s19999*")
        # The replayed key redraws the whole draft below the listing. The redraw
        # may arrive in the same read as the last row.
        rest = data[data.index(b"s19999*") + len(b"s19999*"):]
        self.read_until(fd, b": slow/s@", initial=rest)
        # Linux checks permissions too quickly for the key to arrive in time.
        if sys.platform == "darwin":
            self.assertIn(b"@", data[:data.index(b"s00000*")], data[:400])
        os.write(fd, b"\x01echo \x05\r")
        self.read_until(fd, b"slow/s@\r\n")

    def test_down_keeps_visible_variable_paths_when_directory_changes(self):
        directory = self.cwd / "d"
        directory.mkdir()
        for i in range(1, 13):
            (directory / f"file{i:02}").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"LONG_DIRECTORY=d; pick(){ printf '%s' \"$1\" >selected; }\r")
        self.read_until(fd, b"\x1b[?2004h")
        for word, query, expected in [(b"$LONG_DIRECTORY/fi", b"", b"d/file01"),
                                      (b'"$LONG_DIRECTORY/fi', b"12", b"d/file12")]:
            os.write(fd, b"pick " + word + b"\t")
            self.read_until(fd, b"Tab select")
            (directory / "file00").touch()
            os.write(fd, b"\x13")
            self.read_until(fd, b"filter>")
            os.write(fd, query + b"\r\r")
            self.read_until(fd, b"\x1b[?2004h")
            self.assertEqual((self.cwd / "selected").read_bytes(), expected)

    def test_token_recall_inside_unfinished_substitutions(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b'''peek(){ printf %s "$READLINE_LINE" >snapshot; echo saved''OK; }; bind -x '"\\C-]":peek'; history -s 'echo build/config.toml END'; echo rea''dy\r''')
        self.read_edit_prompt(fd, b"ready\r\n")
        for line, point in [(b"echo $(echo conf)", 16), (b"echo $(echo conf", 16),
                            (b"echo conf $(pwd", 9)]:
            os.write(fd, line + b"\x1b[D" * (len(line) - point) + b"\x1b[1;3A\x1d")
            self.read_edit_prompt(fd, b"savedOK\r\n")
            self.assertEqual((self.cwd / "snapshot").read_bytes(), line.replace(b"conf", b"build/config.toml"))
            os.write(fd, b"\x03")
            self.read_edit_prompt(fd, b"\x1b[?2004h")

        token = br"$'a\'b tail'"
        os.write(fd, b"history -s " + shlex.quote("echo " + token.decode() + "Z").encode() + b"; echo rea''dy\r")
        self.read_edit_prompt(fd, b"ready\r\n")
        for tail in (b"", b" $(pwd"):
            line = b"pick " + token + tail
            point = line.index(b"b tail") + 1
            os.write(fd, line + b"\x1b[D" * (len(line) - point) + b"\x1b[1;3A\x1d")
            self.read_edit_prompt(fd, b"savedOK\r\n")
            self.assertEqual((self.cwd / "snapshot").read_bytes(), b"pick " + token + b"Z" + tail)
            os.write(fd, b"\x03")
            self.read_edit_prompt(fd, b"\x1b[?2004h")

    def test_inline_variable_and_registered_fallback_match_tab_boundaries(self):
        (self.cwd / "d").mkdir()
        (self.cwd / "file-one").touch()
        self.env["HISTFILE"] = "/dev/null"
        for key in (b"\t", b"\x1b[C"):
            fd = self.terminal_session(editing=True)
            os.write(fd, b'''pick(){ printf '%s|' "$@" >result; }; ZEBRA_SPECIAL=OK; MY_DIRECTORY=d; complete -o bashdefault -o nospace -W nomatch ordinary; ordinary(){ pick "$@"; }; complete -o default -o nospace -W nomatch tight; tight(){ pick "$@"; }\r''')
            self.read_until(fd, b"\x1b[?2004h")
            for word, ghost, expected in [(b"pick $ZEBRA_SPEC", b"IAL", b"OK|X|"),
                                          (b'pick "${ZEBRA_SPEC', b'IAL}"', b"OK|X|"),
                                          (b"pick $MY_DIREC", b"TORY/", b"d/X|"),
                                          (b'pick "$MY_DIREC', b'TORY"/', b"d/X|"),
                                          (b"ordinary file-o", b"ne", b"file-one|X|"),
                                          (b"tight file-o", b"ne", b"file-oneX|")]:
                os.write(fd, word)
                self.read_until(fd, b"\x1b[2m" + ghost + b"\x1b[0m")
                os.write(fd, key + b"X\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "result").read_bytes(), expected)

    def test_down_selects_displayed_candidate_then_enter_returns_to_edit(self):
        fd = self.terminal_session(editing=True)
        def send(packet, marker):
            os.write(fd, packet)
            return self.read_until(fd, marker)
        send(b"pick(){ printf '%s|' \"$@\" >result; }; choices(){ echo \"$COMP_TYPE:$COMP_KEY\" >>calls; "
             b"if [[ $COMP_TYPE == 9 ]]; then COMPREPLY=(stash status); else COMPREPLY=(other unexpected); fi; }; "
             b"complete -F choices pick\r", b"\x1b[?2004h")
        send(b"pick s\t", b"Tab select")
        send(b"\x1b[B", b"> stash")
        send(b"\x1b[B", b"> status")
        send(b"\r", PROMPT + b"pick status")
        self.assertFalse((self.cwd / "result").exists())
        send(b" X\r", b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_bytes(), b"status|X|")
        self.assertEqual((self.cwd / "calls").read_text(), "9:9\n")
        for i in range(16):
            (self.cwd / f"item-{i:02}").touch()
        send(b"complete -r pick\r", b"\x1b[?2004h")
        send(b"pick item-\t", b"Tab select")
        send(b"\x1315", b"> item-15")
        send(b"\r\r", b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_bytes(), b"item-15|")

    def test_queued_tab_down_reuses_scripted_candidates(self):
        inputrc = self.cwd / ".inputrc"
        inputrc.write_text('"\\e[B": history-search-forward\n"\\eOB": history-search-forward\n')
        self.env.update(INPUTRC=str(inputrc), NO_COLOR="1")
        fd = self.terminal_session(editing=True)
        (self.cwd / "far").touch()
        (self.cwd / "foo").touch()
        for arrow, reply in [(b"\x1b[B", b"COMPREPLY=(far foo)"),
                             (b"\x1bOB", b"compopt -o default"),
                             (b"\x1b[B", b"compopt -o bashdefault")]:
            os.write(fd, b"pick(){ printf '%s|' \"$@\" >result; }; "
                         b"choices(){ COMPREPLY=(); [[ -f calls ]] || " + reply +
                         b"; echo called >>calls; }; complete -F choices pick\r")
            self.read_until(fd, b"\x1b[?2004h")
            os.write(fd, b"pick f\t" + arrow + b"\r")
            self.read_until(fd, PROMPT + b"pick far")
            self.assertFalse((self.cwd / "result").exists())
            self.assertEqual((self.cwd / "calls").read_text(), "called\n")
            os.write(fd, b" X\r")
            self.read_until(fd, b"\x1b[?2004h")
            self.assertEqual((self.cwd / "result").read_bytes(), b"far|X|")
            (self.cwd / "calls").unlink()
            (self.cwd / "result").unlink()

    def test_cd_home_tab_with_explicit_prefix_history_arrows(self):
        (self.cwd / "Documents").mkdir()
        (self.cwd / "elsewhere").mkdir()
        (self.cwd / "Paper.txt").touch()
        inputrc = self.cwd / ".inputrc"
        inputrc.write_text('set match-hidden-files off\n'
                           '"\\e[B": history-search-forward\n"\\eOB": history-search-forward\n')
        self.env.update(INPUTRC=str(inputrc), NO_COLOR="1")
        fd = self.terminal_session(editing=True)
        for arrow in [b"\x1b[B", b"\x1bOB"]:
            os.write(fd, b'cd "$HOME/elsewhere"\r')
            self.read_until(fd, b"\x1b[?2004h")
            os.write(fd, b"cd ~/\t")
            page = self.read_until(fd, b"Tab select")
            self.assertIn(b"~/Documents/", page)
            self.assertNotIn(b"Paper.txt", page)
            os.write(fd, arrow)
            self.read_until(fd, b"> ~/Documents/")
            os.write(fd, b"\r\r")
            os.write(fd, b'printf "<%s>\\n" "$PWD"\r')
            self.read_until(fd, b"<" + os.fsencode(self.cwd / "Documents") + b">\r\n")
        # A user can still give Down a different action, including on the first page.
        os.write(fd, b"""bind '"\\e[B": beginning-of-line'\r""")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"cd ~/\t")
        self.read_until(fd, b"Tab select")
        os.write(fd, b"\x1b[Bprintf '<%s>' \r")
        self.read_until(fd, b"<cd><" + os.fsencode(self.cwd) + b"/>")

    def test_history_token_search_reuses_arguments_and_restores_point(self):
        fd = self.terminal_session(editing=True)
        def enter(packet):
            os.write(fd, packet + b"\r")
            self.read_until(fd, b"\x1b[?2004h")
        enter(b"pick(){ printf '%s|' \"$@\" >result; }")
        enter(b"history -s \"echo 'Build Config.toml' TAIL\"; history -s 'echo local/config.ini TAIL'")
        up, down = b"\x1b[1;3A", b"\x1b[1;3B"
        enter(b"pick conf after" + b"\x1b[D" * 7 + up + up)
        self.assertEqual((self.cwd / "result").read_bytes(), b"Build Config.toml|after|")
        enter(b"pick conf after" + b"\x1b[D" * 7 + up + down + b"X")
        self.assertEqual((self.cwd / "result").read_bytes(), b"conXf|after|")
        enter(b"pick CONF" + up)
        self.assertEqual((self.cwd / "result").read_bytes(), b"CONF|")
        # The new session has only the persisted history. Quotes and separators survive.
        fd = self.terminal_session(editing=True)
        enter(b"printf '%s' Build" + up + b" >fresh")
        self.assertEqual((self.cwd / "fresh").read_bytes(), b"Build Config.toml")

    def test_accepted_completion_uses_argument_separator(self):
        (self.cwd / "unique file").touch()
        (self.cwd / "folder").mkdir()
        (self.cwd / "symlink").symlink_to("folder")
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                def enter(packet):
                    os.write(fd, packet + b"\r")
                    self.read_until(fd, b"\x1b[?2004h")
                enter(b"pick(){ printf '%s|' \"$@\" >result; }; alias ppick=pick; "
                      b"complete -W 'status' word; complete -o nospace -W status tight; "
                      b"complete -W 'unique/' trail; word(){ pick \"$@\"; }; tight(){ pick \"$@\"; }; trail(){ pick \"$@\"; }")
                for prefix, ghost, expected in [
                        (b"word statu", b"s", b"status|X|"),
                        (b"tight statu", b"s", b"statusX|"),
                        (b"trail uniq", b"ue/", b"unique/|X|"),
                        (b'pick "uniq', b'ue file"', b"unique file|X|"),
                        (b"pick fold", b"er/", b"folder/X|"),
                        (b"pick syml", b"ink", b"symlinkX|"),
                        (b"ppic", b"k", b"X|")]:
                    os.write(fd, prefix)
                    if shell == TONARI:
                        self.read_until(fd, b"\x1b[2m" + ghost + b"\x1b[0m")
                    enter((b"\x1b[C" if shell == TONARI else b"\t") + b"X")
                    self.assertEqual((self.cwd / "result").read_bytes(), expected)

    def test_first_tab_shows_choices_and_keeps_typing_on_the_command_line(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b'pick() { printf "<%s>" "$@" > chosen; }; '
                     b'words() { echo "$COMP_TYPE" >> calls; COMPREPLY=(stash status); }; '
                     b'complete -F words pick\r')
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick s\t")
        frame = self.read_until(fd, b"Tab select")
        self.assertIn(PROMPT + b"pick sta", frame)
        self.assertIn(b"stash\nstatus", self.grid_rows(frame))
        self.assertNotIn(b"filter>", frame)
        os.write(fd, b"t\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_bytes(), b"<stat>")
        self.assertEqual((self.cwd / "calls").read_text().splitlines(), ["9"])
        os.write(fd, b"pick sta\t")
        self.read_until(fd, b"Tab select")
        os.write(fd, b"\x13")
        self.read_until(fd, b"filter> ")
        os.write(fd, b"tus\r\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_bytes(), b"<status>")
        self.assertEqual((self.cwd / "calls").read_text().splitlines(), ["9", "9"])

    def test_first_tab_page_prefers_exact_directory_after_punctuation(self):
        self.env["NO_COLOR"] = "1"
        (self.cwd / "alpha").mkdir()
        for n in range(16):
            (self.cwd / f"alpha!{n:02d}").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b'pick() { printf %s "$1" > chosen; }\r')
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick al\t")
        frame = self.read_until(fd, b"Tab select").replace(b"\r", b"")
        frame = self.grid_rows(frame)
        self.assertIn(b"\nalpha/\nalpha!00\n", frame)
        self.assertIn(b"\nalpha!15\nTab select", frame)
        self.assertIn(b"alpha!07", frame)
        os.write(fd, b"\x13!15\r\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_bytes(), b"alpha!15")

    def test_picker_filter_restores_exact_directory_sort_position(self):
        self.env.update(NO_COLOR="1", LC_ALL="C")
        (self.cwd / "aa").mkdir()
        for n in range(1, 41):
            (self.cwd / f"aa!{n:02d}").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b'pick(){ printf "<%s>" "$@" >chosen; }\r')
        self.read_until(fd, b"\x1b[?2004h")
        for query in (b"a", b"."):
            os.write(fd, b"pick ./aa\t")
            self.read_until(fd, b"Tab select")
            os.write(fd, b"\x13" + query)
            self.read_until(fd, b"[1/41] filter> " + query)
            os.write(fd, b"\t" * 32 + b"\r\r")
            self.read_until(fd, b"\x1b[?2004h")
            self.assertEqual((self.cwd / "chosen").read_bytes(), b"<./aa!33>")
            (self.cwd / "chosen").unlink()

        # Open the deferred page first to cache the promoted directory mark.
        os.write(fd, b"pick ./aa\t")
        self.read_until(fd, b"Tab select")
        os.write(fd, b"\t")
        self.read_until(fd, b"[1/41] ")
        os.write(fd, b"\x13!33")
        frame = self.read_until(fd, b"[1/1] filter> !33")
        self.assertIn(b"> aa!33", frame)
        self.assertNotIn(b"> aa!33/", frame)
        os.write(fd, b"\r\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_bytes(), b"<./aa!33>")
        (self.cwd / "chosen").unlink()

        # Revert to exact-first order after filtering. A hidden directory
        # mark must suppress the space even after its index has changed.
        for marked in (True, False):
            if not marked:
                os.write(fd, b"bind 'set mark-directories off'\r")
                self.read_until(fd, b"\x1b[?2004h")
            os.write(fd, b"pick ./aa\t")
            self.read_until(fd, b"Tab select")
            os.write(fd, b"\x13!")
            self.read_until(fd, b"[1/40] filter> !")
            os.write(fd, b"\x7f")
            self.read_until(fd, b"[1/41] filter> ")
            os.write(fd, b"\rX\r")
            self.read_until(fd, b"\x1b[?2004h")
            expected = b"<./aa/X>" if marked else b"<./aaX>"
            self.assertEqual((self.cwd / "chosen").read_bytes(), expected)
            (self.cwd / "chosen").unlink()

    def test_first_tab_in_short_terminal_and_filter_guidance(self):
        self.env["NO_COLOR"] = "1"
        fd = self.terminal_session(editing=True)
        os.write(fd, b"complete -W 'start stop' pick\r")
        self.read_until(fd, b"\x1b[?2004h")
        termios.tcsetwinsize(fd, (4, 17))
        os.write(fd, b"pick " + b"q" * 36 + b" s\t")
        self.read_until(fd, b"\nstart")
        os.write(fd, b"\x13ZZ")
        self.read_until(fd, b"(no matches)")
        os.write(fd, b"\r")
        self.read_until(fd, b"Esc to return")
        os.write(fd, b"\x07")

    def test_first_tab_colors_callback_paths_and_empty_macro_dismisses_page(self):
        self.env["LS_COLORS"] = "di=35:fi=36"
        (self.cwd / "real").mkdir()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"""words() { COMPREPLY=(ghost/ real); }; complete -o filenames -F words pick; """
                     rb"""bind '"\C-t":""'""" + b"\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick x\t")
        frame = self.read_until(fd, b"Tab select")
        self.assertIn(b"\x1b[36mghost/\x1b[0m", frame)
        self.assertIn(b"\x1b[35mreal/\x1b[0m", frame)
        os.write(fd, b"\x14\t")
        self.read_until(fd, b"Tab select")

    def test_first_tab_and_picker_agree_on_callback_directory_spelling(self):
        self.env["NO_COLOR"] = "1"
        (self.cwd / "real").mkdir()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"""words() { COMPREPLY=(alpha ghost/ real); }; complete -o filenames -F words pick; """
                     b"""bind 'set completion-ignore-case on'; bind 'set visible-stats off'\r""")
        self.read_until(fd, b"\x1b[?2004h")
        for typed, first in [(b"real/", b"real/"), (b"GHOST/", b"ghost/")]:
            os.write(fd, b"pick " + typed + b"\t")
            page = self.read_until(fd, b"Tab select").replace(b"\r", b"")
            self.assertIn(b"\n" + first + b"\nalpha\n", self.grid_rows(page))
            os.write(fd, b"\t")
            self.read_until(fd, b"> " + first)
            os.write(fd, b"\x07\x15")

    def test_disjoint_callback_choices_preserve_the_typed_word(self):
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b'pick() { printf "<%s>" "$@" > chosen; }; '
                             b'words() { COMPREPLY=(alpha beta); }; complete -F words pick\r')
                self.read_until(fd, b"\x1b[?2004h")
                os.write(fd, b'pick "a z" tail' + b"\x02" * 6 + b"\tX\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "chosen").read_bytes(), b"<a zX><tail>")

    def test_picker_filters_selects_and_preserves_the_draft(self):
        for name in ["pick-apple", "pick-red apple🐟", "pick-red pear🐟", "pick-dollar$(bad)"]:
            (self.cwd / name).touch()
        fd = self.terminal_session(editing=True)
        def send(keys, marker):
            os.write(fd, keys)
            return self.read_until(fd, marker)
        send(b"printf '%s' pick-\t\x13", b"> pick-apple")
        send(b"ZZZ", b"(no matches)")
        send(b"\r", b"Backspace to edit, Esc to return")
        send(b"\x7f\x7f\x7f" + "🐟".encode(), "> pick-red apple🐟".encode())
        send(b"\x1b[B", "> pick-red pear🐟".encode())
        send(b"\r", "pick-red\\ pear🐟 ".encode())
        self.assertFalse((self.cwd / "chosen").exists())
        send(b">chosen\r", b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_text(), "pick-red pear🐟")
        send(b"v=original; : pick-\t\x13", b"> pick-apple")
        send(b"\x1b[200~red pear\x1b[201~", "> pick-red pear🐟".encode())
        send(b"\x07", b"v=original; : pick-")
        send(b"apple; printf %s \"$v\" > restored\r", b"\x1b[?2004h")
        self.assertEqual((self.cwd / "restored").read_text(), "original")
        send(b"printf '%s' pick-\t\x13", b"> pick-apple")
        send(b"dollar\r", b"pick-dollar\\$\\(bad\\) ")
        send(b">literal\r", b"\x1b[?2004h")
        self.assertEqual((self.cwd / "literal").read_text(), "pick-dollar$(bad)")

    def test_picker_one_rank_becomes_mixed_and_recovers(self):
        self.env["NO_COLOR"] = "1"
        fd = self.terminal_session(editing=True)
        def send(keys, marker):
            os.write(fd, keys)
            return self.read_until(fd, marker)
        send(b"""pick(){ printf '<%s>' "$@" >chosen; }; """
             b"""complete -W 'aaab aab caab other' pick\r""", b"\x1b[?2004h")
        send(b"pick \t\x13", b"filter> ")
        first = send(b"b", b"[1/3] filter> b")
        self.assertIn(b"> aaab", first)
        mixed = send(b"\x01aa", b"[1/3] filter> aab")
        self.assertIn(b"> aab", mixed)
        send(b"X", b"(no matches)")
        send(b"\x7f", b"[1/3] filter> aab")
        send(b"\x1b[B\r\r", b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_bytes(), b"<aaab>")

    def test_project_argument_starting_exactly_at_window_boundary(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        line = b"printf '<%s>' --model am"
        row = f"1\t1\t0\t{self.cwd}\t".encode() + line + b"ber\n"
        pad = b"1\t1\t1\t/\t: "
        journal.write_bytes(b"1\t1\t0\t/\t: older\n" + row + pad +
                            b"x" * (256 * 1024 - len(row) - len(pad) - 1) + b"\n")
        fd = self.terminal_session(editing=True)
        os.write(fd, line + b"\t >chosen\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_bytes(), b"<--model><amber>")

    def test_project_argument_refreshes_after_rotation(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        def replace(value):
            temp = journal.with_suffix(".new")
            temp.write_text("1\t1\t0\t/\t: padding\n" * 16000 +
                            f"1\t1\t0\t{self.cwd}\tsave --model {value}\n")
            temp.replace(journal)
        replace("amber")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"save --model ")
        self.read_until(fd, b"\x1b[2mamber")
        os.write(fd, b"\t")
        self.read_until(fd, PROMPT + b"save --model amber ")
        os.write(fd, b"\x15save --model ")
        self.read_until(fd, b"\x1b[2mamber")
        replace("green")
        os.write(fd, b"\t")
        self.read_until(fd, PROMPT + b"save --model green ")
        os.write(fd, b"\x15save --other ")
        self.read_until(fd, b"save --other ")
        with journal.open("a") as out:
            out.write(f"1\t1\t0\t{self.cwd}\tsave --other purple\n")
        os.write(fd, b"\t")
        self.read_until(fd, PROMPT + b"save --other purple ")

    def test_picker_filter_correction_and_prepend_recheck_rank(self):
        self.env["NO_COLOR"] = "1"
        fd = self.terminal_session(editing=True)
        def send(keys, marker):
            os.write(fd, keys)
            return self.read_until(fd, marker)
        send(b"""pick(){ printf '<%s>' "$@" >chosen; }; bind 'set completion-ignore-case on'; """
             b"""complete -W 'abc12 bc12 xabc12 unrelated' pick\r""", b"\x1b[?2004h")
        send(b"pick \t\x13", b"filter> ")
        send(b"BC12", b"[1/3] filter> BC12")
        send(b"z", b"(no matches)")
        send(b"\x7f", b"[1/3] filter> BC12")
        send(b"\x01A", b"[1/2] filter> ABC12")
        send(b"\r\r", b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_text(), "<abc12>")

    def test_picker_exact_prefix_and_substring_order(self):
        self.env["NO_COLOR"] = "1"
        bindir = self.cwd / "bin"
        bindir.mkdir()
        for name in ["AssetCacheLocatorUtil", "cat", "catalog", "bzcat", "zcat",
                     *(f"a{i}-cat" for i in range(10))]:
            path = bindir / name
            path.touch(mode=0o755)
        self.env["PATH"] = str(bindir)
        fd = self.terminal_session(editing=True)
        os.write(fd, b"\t\x13")
        self.read_until(fd, b"filter> ")
        os.write(fd, b"cat")
        page = self.read_until(fd, b"  a5-cat*").replace(b"\r", b"")
        self.assertIn(b"> cat*\n  catalog*\n  a0-cat*\n  a1-cat*", self.grid_rows(page))
        self.assertIn(b"cat ", page)
        os.write(fd, b"\r")
        self.read_until(fd, PROMPT + b"cat ")
        os.write(fd, b"\x15complete -o nosort -W 'tomcat catalog cat' pick\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick \t\x13cat\r")
        self.read_until(fd, PROMPT + b"pick tomcat ")

    def test_picker_shows_and_inserts_the_distinguishing_filename(self):
        parent = "a-shared-directory-with-a-long-parent-name"
        root = self.cwd / parent
        root.mkdir()
        for name in ["a-cat", "cat", "catalog"]:
            (root / name).touch()
        fd = self.terminal_session(editing=True)
        import struct
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 8, 28, 0, 0))
        line = b"printf %s " + parent.encode() + b"/"
        os.write(fd, line + b"\t\x13")
        self.read_until(fd, b"  catalog")
        os.write(fd, b"cat")
        frame = self.grid_rows(self.read_until(fd, b"  a-cat"))
        self.assertIn(b"/cat ", frame)
        self.assertIn(b"> cat\n  catalog\n  a-cat", frame)
        os.write(fd, b"\r>chosen\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_text(), parent + "/cat")

    def test_picker_clips_both_ends_of_long_names(self):
        fd = self.terminal_session(editing=True)
        import struct
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 8, 21, 0, 0))
        os.write(fd, b"complete -W 'alpha-this-is-the-common-end beta-this-is-the-common-end' pick\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick \t\t")
        frame = self.read_until(fd, b"  beta")
        self.assertIn(PROMPT + b"pick alpha", frame)
        self.assertIn(b"> alpha", frame)
        self.assertIn(b"-end", frame)
        os.write(fd, b"\x1b[B")
        frame = self.read_until(fd, b"> beta")
        self.assertIn(PROMPT + b"pick beta", frame)

    def test_picker_clips_ascii_next_to_grapheme_joiners(self):
        import struct
        self.env.update(NO_COLOR="1", LC_ALL="en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8")
        name = "12345678\u0301ABCDEFGHIJKLMN\u0600abcdefghi"
        fd = self.terminal_session(editing=True)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 8, 21, 0, 0))
        setup = f"pick() {{ printf %s \"$1\" >chosen; echo clip''done; }}; complete -o nosort -W '{name} zz' pick"
        os.write(fd, setup.encode() + b"\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick \t\t")
        frame = self.read_until(fd, b"\n zz").replace(b"\r", b"")
        self.assertIn("\n»12345678\u0301A…bcdefghi\n".encode(), frame)
        os.write(fd, b"\r\r")
        self.read_until(fd, b"clipdone")
        self.assertEqual((self.cwd / "chosen").read_text(), name)

    def test_picker_selected_directory_variable_continues_the_path(self):
        self.env["NO_COLOR"] = "1"
        self.env["PICKVAR_DIR"] = self.cwd.as_posix()
        self.env["PICKVAR_FILE"] = "missing"
        fd = self.terminal_session(editing=True)
        os.write(fd, b': "${PICKVAR_\t\x13')
        self.read_until(fd, b'PICKVAR_FILE}"')
        os.write(fd, b"DIR")
        self.read_until(fd, b'> PICKVAR_DIR}"/')
        os.write(fd, b"\rchild\x01printf %s \x05 >draft\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "draft").read_text(), ":" + str(self.cwd / "child"))

    def test_picker_filters_sibling_paths_and_ranks_directory_names(self):
        self.env.update(NO_COLOR="1", LC_ALL="C")
        parent = self.cwd / "group"
        parent.mkdir()
        (parent / "item").mkdir()
        for name in ["item-more", "item-report", "ix-report"]:
            (parent / name).touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b'pick(){ printf "<%s>" "$@" >chosen; }\r')
        self.read_until(fd, b"\x1b[?2004h")
        for query, count, choice in [
            (b"item", 3, b"item/"),
            (b"report", 2, b"item-report"),
            (b"roup", 4, b"item-more"),
            (b"up/ix", 1, b"ix-report"),
            (b"ITEM", 3, b"item/"),
        ]:
            if query == b"ITEM":
                os.write(fd, b"bind 'set completion-ignore-case on'\r")
                self.read_until(fd, b"\x1b[?2004h")
            os.write(fd, b"pick group/i\t\x13")
            self.read_until(fd, b"filter> ")
            os.write(fd, query)
            self.read_until(fd, f"[1/{count}] filter> ".encode() + query)
            os.write(fd, b"\r\r")
            self.read_until(fd, b"\x1b[?2004h")
            self.assertEqual((self.cwd / "chosen").read_bytes(), b"<group/" + choice + b">")
            (self.cwd / "chosen").unlink()

    def test_picker_ranks_names_without_generated_punctuation(self):
        self.env.update(NO_COLOR="1", PICK_Cat="one", PICK_cat_more="two")
        (self.cwd / "cat").mkdir()
        (self.cwd / "cat-dog").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b": cat\t\t")
        self.read_until(fd, b"> cat/")
        os.write(fd, b"\x07\x15bind 'set completion-ignore-case on'\r")
        self.read_until(fd, b"\x1b[?2004h")
        for tail in [b"", b" tail"]:
            os.write(fd, b": ${PICK_" + tail + b"\x02" * len(tail) + b"\t\x13")
            self.read_until(fd, b"filter> ")
            os.write(fd, b"PICK_cat")
            frame = self.read_until(fd, b"  PICK_cat_more}").replace(b"\r", b"")
            self.assertIn(b"> PICK_Cat}", frame)
            os.write(fd, b"\x07\x05\x15")
            self.read_until(fd, PROMPT)

    def test_viewing_variable_completions_preserves_random(self):
        self.env["NO_COLOR"] = "1"
        fd = self.terminal_session(editing=True)
        os.write(fd, b"RANDOM_A=more; declare -n RANDOM_REF='items[RANDOM]'; "
                     b"RANDOM=42; expected=$RANDOM; RANDOM=42\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b": $RAND\t\t")
        self.read_until(fd, b"  RANDOM_REF")
        os.write(fd, b"\x07\x15: $RAND\x1b?")
        self.read_until(fd, b"RANDOM_A  RANDOM_REF")
        os.write(fd, b'\x15[[ $RANDOM == "$expected" ]] && echo yes >same\r')
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "same").read_bytes(), b"yes\n")

    def test_command_tab_preserves_case_and_callable_names(self):
        (self.cwd / "zzcollision").mkdir()
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"bind 'set completion-ignore-case on'; Zfooalpha(){ :; }; "
                             b"zfoobeta(){ :; }; zzcollision(){ echo called >collision; }\r")
                self.read_until(fd, b"\x1b[?2004h")
                os.write(fd, b"zfoo\t\x01printf %s \x05 >folded\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "folded").read_bytes(), b"zfoo")
                os.write(fd, b"zzcollision\t\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "collision").read_bytes(), b"called\n")
                (self.cwd / "collision").unlink()

    def test_tab_explicit_dot_directory_entries(self):
        (self.cwd / ".dot-test").touch()
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"printf %s ./..\t >parent\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "parent").read_bytes(), b"./../")
                os.write(fd, b"printf %s ./.\t >dot\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "dot").read_bytes(), b"./.")

    def test_possible_completions_lists_a_single_match_without_editing(self):
        (self.cwd / "lonely-match").touch()
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b": lonely-\x1b?")
                self.read_until(fd, b"lonely-match")
                os.write(fd, b"\x01printf %s \x05 >draft\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "draft").read_bytes(), b":lonely-")

    def test_large_file_completion_keeps_names_and_byte_order(self):
        folder = self.cwd / "files"
        folder.mkdir()
        names = [f"long-prefix-{i % 11:02d}-雪🐟-{i:04d}" for i in range(1150)]
        names.extend(["long-prefix", "long-prefix-", "long-prefix-0"])
        for name in reversed(names):
            (folder / name).touch()
        expected = sorted(("files/" + n).encode() for n in names)
        for shell in (BASH, TONARI):
            with self.subTest(shell=shell):
                proc = self.command(shell, "compgen -f -- files/")
                self.assertEqual(proc.returncode, 0, proc.stderr)
                actual = proc.stdout.splitlines()
                self.assertEqual(actual if shell == TONARI else sorted(actual), expected)

    def test_completion_selection_and_filter_keep_the_draft(self):
        for name in ("Alpha", "Alps", "Beta/child-one", "Beta/child-two"):
            (self.cwd / name).mkdir(parents=True)
        for name in ("Book.txt", "Books.txt", "qa!zz", "qc%zz"):
            (self.cwd / name).touch()
        fd = self.terminal_session(editing=True)
        def enter(data):
            os.write(fd, data + b"\r")
            self.read_until(fd, b"\x1b[?2004h")
        enter(b"""save(){ printf '<%s>' "$@" > result; }""")
        for keys, expected in [
            (b"A\t\x1b[Bs", "Alpha/s"),
            (b"A\t\x0e/", "Alpha/"),
            (b"A\t\x10\r", "Alps/"),
            (b"A\t\x1b[Z\r", "Alps/"),
            (b"A\t\t\x1b[Z\r", "Alps/"),
            (b"A\t\t\x1b[200~X\x1b[201~", "Alpha/X"),
            (b"A\t\x13zzz\x13X\x07", "Alp"),
            (b"A\t\x13zzz\x15s\r", "Alps/"),
            (b"A\t\x13zzz\x17s\x13X", "Alps/X"),
            (b"A\t\x13sZ\x1f\x15s\r", "Alps/"),
            (b"A\t\x13l\t\x01\r", "Alps/"),
            (b"A\t\x10\x13l\r", "Alps/"),
            (b"Be\t\t\x07", "Beta/child-"),
            (b"Book.txt" + b"\x02" * 4 + b"\t\t\r", "Book.txt"),
            (b'"qa\t', "qa!zz"),
        ]:
            with self.subTest(keys=keys):
                enter(b"save " + keys)
                self.assertEqual((self.cwd / "result").read_text(), "<" + expected + ">")
        enter(b"histchars='%^#'")
        enter(b'save "qc\t')
        self.assertEqual((self.cwd / "result").read_text(), "<qc%zz>")

    def test_completion_replay_and_menu_bindings(self):
        (self.cwd / "Book.txt").touch()
        (self.cwd / "Book.txt2").touch()
        fd = self.terminal_session(editing=True)
        def enter(line):
            os.write(fd, line + b"\r")
            self.read_until(fd, b"\x1b[?2004h")
        enter(b"""save(){ printf '<%s>' "$@" > result; }""")
        enter(b"save Book.txt" + b"\x02"*4 + b"\t\t\r")
        self.assertEqual((self.cwd / "result").read_text(), "<Book.txt>")
        enter(b"complete -W 'alpha beta' save")
        for key in (b"\x06", b"\x05"):
            enter(b"save alpha extra")
            os.write(fd,b"save \t\t")
            self.read_until(fd,b"^S filter")
            enter(key + (b"\r" if key == b"\x06" else b""))
            self.assertEqual((self.cwd / "result").read_text(), "<beta>" if key == b"\x06" else "<alpha>")
        enter(br"""bind 'TAB: menu-complete'; bind '"\e[Z":menu-complete-backward'""")
        for keys, value in ((b"\t", "alpha"),(b"\t\t","beta"),(b"\x1b[Z","beta"),(b"\t\t\x1b[Z","alpha")):
            enter(b"save " + keys)
            self.assertEqual((self.cwd / "result").read_text(), "<"+value+">")

    def test_picker_focus_chords_and_arrow_identity(self):
        import struct
        fd = self.terminal_session(editing=True)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 20, 80, 0, 0))
        def enter(line):
            os.write(fd, line + b"\r")
            self.read_until(fd, b"\x1b[?2004h")
        enter(b"""save(){ printf '<%s>' "$@" > result; }; complete -W 'alpha beta' save""")
        enter(br"""bind '"\C-f": unix-line-discard'; bind '"\C-t": tonari-filter-completions'; bind '"\ex": tonari-filter-completions'""")
        for key in (b"\x1b[C", b"\x1bOC"):
            enter(b"save \t\t" + key + b"\r")
            self.assertEqual((self.cwd / "result").read_text(), "<beta>")
        for key in (b"\x13", b"\x14", b"\x1bx"):
            (self.cwd / "result").unlink()
            os.write(fd, b"save \t\t" + key)
            self.read_until(fd, b"filter> ")
            os.write(fd, b"\x1b\r\x1bf\x1b\x7fbet")
            self.read_until(fd, b"filter> bet")
            self.assertFalse((self.cwd / "result").exists())
            enter(key + b"X")
            self.assertEqual((self.cwd / "result").read_text(), "<beta><X>")
        enter(br"""bind '"\C-s": beginning-of-line'""")
        enter(b"save \t\t\x13#")
        self.assertEqual((self.cwd / "result").read_text(), "<beta><X>")

    def test_completion_home_callback_quoting(self):
        (self.cwd / "Example Home/Projects").mkdir(parents=True)
        fd = self.terminal_session(editing=True)
        def enter(line):
            os.write(fd, line + b"\r")
            self.read_until(fd, b"\x1b[?2004h")
        enter(b"""HOME='Example Home'; save(){ printf '<%s>' "$@" > result; }""")
        for setup in [b":", b"""cb(){ COMPREPLY=('$HOME/Projects'); }; complete -o filenames -F cb save"""]:
            enter(setup)
            for line in (b"save $HOME/Pr", b'save "$HOME/Pr'):
                enter(line + b"\t")
                self.assertEqual((self.cwd / "result").read_text(), "<Example Home/Projects/>")
            enter(b"save $HOME/Pr X\x02\x02\t")
            self.assertEqual((self.cwd / "result").read_text(), "<Example Home/Projects/><X>")
            enter(b"save $HOME/Projects/ X" + b"\x02" * 10 + b"\t")
            self.assertEqual((self.cwd / "result").read_text(), "<Example Home/Projects/><X>")
        enter(b"""cb(){ COMPREPLY=('$HOME/Projects' '$HOME/Private'); }""")
        enter(b"save $HOME/Pr\t\x07")
        self.assertEqual((self.cwd / "result").read_text(), "<Example Home/Pr>")
        enter(b"save $HOME/Pr X\x02\x02\t\t\r")
        self.assertEqual((self.cwd / "result").read_text(), "<Example Home/Private><X>")
        enter(b"save $HOME/Private X" + b"\x02" * 7 + b"\t\t\r")
        self.assertEqual((self.cwd / "result").read_text(), "<Example Home/Private><X>")
        enter(b"""cb(){ COMPREPLY=('$HOME/Foo bar'); }""")
        enter(b"save $HOME/Foo barista" + b"\x02" * 8 + b"\t")
        self.assertEqual((self.cwd / "result").read_text(), "<Example Home/Foo bar><barista>")
        enter(b"""cb(){ COMPREPLY=('$HOME/Foo;'); }""")
        enter(b"save $HOME/Foo; echo ok > done" + b"\x02" * len(b"; echo ok > done") + b"\t")
        self.assertEqual((self.cwd / "result").read_text(), "<Example Home/Foo;>")
        self.assertEqual((self.cwd / "done").read_text(), "ok\n")
        enter(b"""cb(){ COMPREPLY=('~root/'); }""")
        enter(b"save ~\t")
        import pwd
        self.assertEqual((self.cwd / "result").read_text(), "<" + pwd.getpwnam("root").pw_dir.rstrip("/") + "/>")
        enter(b"""cb(){ compgen -V COMPREPLY -d -- "$2"; }""")
        for line, tail, expected in [(br"\~/Pr", b"", "~/Pr"), (b"'~/Pr", b"'", "~/Pr"),
                                     (b"'$HOME/Pr", b"'", "$HOME/Pr")]:
            enter(b"save " + line + b"\t" + tail)
            self.assertEqual((self.cwd / "result").read_text(), "<" + expected + ">")
        (self.cwd / "~/Private").mkdir(parents=True)
        enter(br"save \~/Pr" + b"\t")
        self.assertEqual((self.cwd / "result").read_text(), "<~/Private/>")

    def test_completion_queued_hint_acceptance(self):
        self.env["LC_ALL"] = "en_US.UTF-8"
        for i, key in enumerate((b"\x1b[C", b"\x06", b"\x05", b"\x1b[F", b"\x1bf", b"\x1b[1;5C")):
            with self.subTest(key=key):
                (self.cwd / f"{i}sample-long").touch()
                fd = self.terminal_session(editing=True)
                os.write(fd, f"echo {i}sampl".encode())
                self.read_until(fd, b"\x1b[2me-long\x1b[0m")
                os.write(fd, b"e" + key + b"\r")
                self.read_until(fd, f"\x1b[?2004l{i}sample-long\r".encode())

    def test_completion_inline_link_target_changes(self):
        files = self.cwd / "files"
        files.mkdir()
        (files / "abc").symlink_to("../target")
        (files / "abc-file").touch()
        target = self.cwd / "target"
        for settings in (b"", b"FIGNORE=.tmp\r"):
            for edit in (b"b", b"\x15echo files/ab"):
                with self.subTest(settings=settings, edit=edit):
                    target.mkdir()
                    fd = self.terminal_session(editing=True)
                    if settings:
                        os.write(fd, settings)
                        self.read_until(fd, b"\x1b[?2004h")
                    os.write(fd, b"echo files/a")
                    self.read_until(fd, b"\x1b[2mbc-file\x1b[0m")
                    target.rmdir()
                    target.touch()
                    try:
                        os.write(fd, edit)
                        self.read_until(fd, b"\x1b[2mc\x1b[0m")
                    finally:
                        target.unlink()

    def test_completion_inline_directory_order_and_mutation(self):
        (self.cwd / "abc").mkdir()
        (self.cwd / "abc-file").touch()
        (self.cwd / "abzz").touch()
        for settings in (b"", b"FIGNORE=.tmp\r"):
            fd = self.terminal_session(editing=True)
            if settings:
                os.write(fd, settings)
                self.read_until(fd, b"\x1b[?2004h")
            os.write(fd, b"echo ab")
            self.read_until(fd, b"\x1b[2mc-file\x1b[0m")
            os.write(fd, b"c")
            self.read_until(fd, b"abc\x1b[2m/\x1b[0m")
            os.write(fd, b"\x15echo ab\t")
            shown = self.read_until(fd, b"Tab select")
            self.assertLess(shown.index(b"abc-file"), shown.index(b"abc/"))

        (self.cwd / "newxyz").touch()
        for locale in ("C", "en_US.UTF-8"):
            with self.subTest(locale=locale):
                self.env["LC_ALL"] = locale
                # The previous session can still be saving its history.
                self.env["XDG_STATE_HOME"] = str(self.cwd / ("state-" + locale))
                old = self.cwd / "newde"
                old.touch()
                fd = self.terminal_session(editing=True)
                os.write(fd, b"echo ne")
                self.read_until(fd, b"\x1b[2mwde\x1b[0m")
                old.unlink()
                os.write(fd, b"w")
                self.read_until(fd, b"\x1b[2mxyz\x1b[0m")
                os.write(fd, b"\x1b[C\r")
                self.read_until(fd, b"\x1b[?2004lnewxyz\r")

    @unittest.skipUnless(sys.platform == "darwin", "macOS filename collation")
    def test_completion_inline_locale_order(self):
        self.env["LC_ALL"] = "en_US.UTF-8"
        fd = self.terminal_session(editing=True)
        for name in ("zzz", "zzé"):
            (self.cwd / name).touch()
        os.write(fd, b"echo zz")
        self.read_until(fd, "\x1b[2mé\x1b[0m".encode())
        os.write(fd, b"\t")
        page = self.read_until(fd, b"Tab select")
        self.assertLess(page.index("zzé".encode()), page.index(b"zzz"))

        # ASCII names take the weight table; byte order would pick "-d".
        # Czech "ch" is one collating element after "d" and keeps strcoll.
        for directory, names, locale, hint in [
            ("ascii", ("zz-d", "zza", "zzB", "zz_c"), "en_US.UTF-8", b"_c"),
            ("czech", ("zzch", "zzi", "zzd"), "cs_CZ.UTF-8", b"d"),
        ]:
            with self.subTest(locale=locale):
                (self.cwd / directory).mkdir()
                for name in names:
                    (self.cwd / directory / name).touch()
                self.env["LC_ALL"] = locale
                fd = self.terminal_session(editing=True)
                os.write(fd, f"echo {directory}/zz".encode())
                self.read_until(fd, b"\x1b[2m" + hint + b"\x1b[0m")

        # The preview keeps the first eight rows in locale order, not byte order.
        page = self.cwd / "page"
        page.mkdir()
        for name in ("zzB", "zz_c", "zz-d", "zza", "zzE", "zzf", "zzH", "zz~i", "zzJ",
                     "zz#k", "zzl", "zzch", "zzd"):
            (page / name).touch()
        (page / "zz.g").mkdir()
        head = ["zz_c", "zz-d", "zz.g/", "zz#k", "zz~i", "zza", "zzB"]
        for locale, eighth, ninth in [("en_US.UTF-8", "zzch", "zzd"), ("cs_CZ.UTF-8", "zzd", "zzE")]:
            with self.subTest(locale=locale, page=True):
                self.env["LC_ALL"] = locale
                fd = self.terminal_session(editing=True)
                os.write(fd, b"echo page/zz\t")
                shown = self.read_until(fd, b"Tab select").decode()
                rows = [shown.index(name) for name in head + [eighth]]
                self.assertEqual(rows, sorted(rows), shown)
                self.assertGreater(shown.index(ninth), shown.index(eighth))

        # Review witnesses. Arabic "u064B" is one element whose pairs all compose,
        # a Shift_JIS character set makes strcoll see the trailing "あ", and a
        # Hungarian exact file can sort after eight longer names. The picker lists
        # an exact name first; it must keep its real spelling.
        cases = [
            ("ar", ["zu064B"] + [f"za{i}" for i in range(8)], {"LC_ALL": "ar_AE.UTF-8"},
             "z", "zu064B", None),
            ("sj", ["zz_cあ"] + [f"zz-d{i}" for i in range(8)],
             {"LC_CTYPE": "ja_JP.SJIS", "LC_COLLATE": "en_US.UTF-8"}, "zz", "zz-d0", "zz_c"),
            ("hu", ["dz"] + [f"dzあ{i}" for i in range(8)], {"LC_ALL": "hu_HU.UTF-8"},
             "dz", "dz", "dz/"),
        ]
        for directory, names, env, typed, first, absent in cases:
            with self.subTest(witness=directory):
                (self.cwd / directory).mkdir()
                for name in names:
                    (self.cwd / directory / name).touch()
                self.env.pop("LC_ALL", None)
                self.env.update(env)
                fd = self.terminal_session(editing=True)
                os.write(fd, f"echo {directory}/{typed}\t".encode())
                shown = self.read_until(fd, b"Tab select")
                rows = self.grid_rows(shown.split(b"\n", 1)[1]).splitlines()
                self.assertEqual(rows[0], first.encode(), shown)
                if absent == "dz/":
                    self.assertNotIn(absent.encode(), shown)
                elif absent:
                    self.assertIn(absent.encode(), shown)

        # The hint names Tab's first row. Shift_JIS cannot convert the parent "あ/";
        # where strcoll then compares the whole spelling by bytes (recent macOS),
        # "zB" comes first. Either way the hint and Tab agree.
        (self.cwd / "あ").mkdir()
        for name in ("za", "zB"):
            (self.cwd / "あ" / name).touch()
        self.env.pop("LC_ALL", None)
        self.env.update(LC_CTYPE="ja_JP.SJIS", LC_COLLATE="en_US.UTF-8")
        fd = self.terminal_session(editing=True)

        def hint(line):
            os.write(fd, b"\x15" + line.encode())
            data = self.read_until(fd, b"\x1b[0m")
            return data[data.rindex(b"\x1b[2m") + 4:data.rindex(b"\x1b[0m")]

        first = hint("echo あ/z")
        self.assertIn(first, (b"a", b"B"))
        os.write(fd, b"\t")
        shown = self.read_until(fd, b"Tab select")
        other = b"a" if first == b"B" else b"B"
        self.assertLess(shown.index(b"z" + first), shown.index(b"z" + other))
        os.write(fd, b"\x1b")
        self.read_until(fd, "echo あ/z".encode())

        # A cached winner for the parent "い/" (a symlink to ".") does not
        # carry over to the same directory spelled without it.
        for name in ("za", "zB"):
            (self.cwd / name).touch()
        (self.cwd / "い").symlink_to(".")
        self.assertEqual(hint("echo い/z"), first)
        self.assertEqual(hint("echo z"), b"a")

        # A case-insensitive volume finds "ColorS" as "Colors"; the cached
        # hint must still name ColorSync.
        for name in ("ColorSync", "Colors"):
            (self.cwd / "cs" / name).mkdir(parents=True)
        for locale in ("C", "en_US.UTF-8"):
            with self.subTest(case_locale=locale):
                self.env.update(LC_CTYPE=locale, LC_COLLATE=locale)
                fd = self.terminal_session(editing=True)
                os.write(fd, b"echo cs/Color")
                self.read_until(fd, b"\x1b[0m")
                os.write(fd, b"\x15echo cs/ColorS")
                self.read_until(fd, b"\x1b[2mync/\x1b[0m")

        # A cached hint for a shorter leaf still yields to the exact name.
        self.env.pop("LC_CTYPE")
        self.env.pop("LC_COLLATE")
        self.env["LC_ALL"] = "en_US.UTF-8"
        for name in ("fa_IR", "fa_IR.UTF-8"):
            (self.cwd / "cache" / name).mkdir(parents=True)
        fd = self.terminal_session(editing=True)
        os.write(fd, b"echo cache/fa_I")
        self.read_until(fd, b"\x1b[0m")
        os.write(fd, b"R")
        self.read_until(fd, b"R\x1b[2m/\x1b[0m")

        # A symlink may need its slash to sort correctly. Check the first
        # page and the expanded picker under a non-ASCII parent.
        parent = self.cwd / "場所"
        parent.mkdir()
        (parent / "target").mkdir()
        (parent / "zz.g").symlink_to("target")
        for name in ["zz-d", "zz_c", "zza"] + [f"zzb{i:02}" for i in range(64)]:
            (parent / name).symlink_to("missing")
        fd = self.terminal_session(editing=True)
        os.write(fd, "echo 場所/zz\t".encode())
        shown = self.read_until(fd, b"Tab select")
        self.assertLess(shown.index(b"zz_c"), shown.index(b"zz-d"))
        self.assertLess(shown.index(b"zz.g/"), shown.index(b"zza"))
        os.write(fd, b"\x13")
        full = self.read_until(fd, b"filter>")
        self.assertLess(full.index(b"zz_c"), full.index(b"zz-d"))
        self.assertLess(full.index(b"zz.g/"), full.index(b"zza"))
        os.write(fd, b"b63\r\r")
        self.read_until(fd, "\x1b[?2004l場所/zzb63\r".encode())

    def test_completion_quoted_absolute_middle(self):
        (self.cwd / "one dir").mkdir()
        (self.cwd / "only").mkdir()
        for shell in self.shells_for(5):
            fd = self.terminal_session(editing=True, shell=shell)
            os.write(fd, b"""save(){ printf 'ARG<%s>\\n' "$@"; }; echo ready''OK\r""")
            self.read_until(fd, b"readyOK\r\n")
            for quote in (b'"', b"'"):
                tail = b"/File Name" + quote
                for stem, expected in ((b"onl", b"only"), (b"one", b"one dir")):
                    if shell != TONARI and stem == b"one":
                        continue
                    parent = os.fsencode(self.cwd) + b"/"
                    os.write(fd, b"save " + quote + parent + stem + tail + b"\x02" * len(tail) + b"\t\r")
                    self.read_until(fd, b"ARG<" + parent + expected + b"/File Name>\r\n")

            if shell == TONARI:
                for tail in (b' rest"', br' rest\"quoted"'):
                    os.write(fd, b'save "one' + tail + b"\x02" * len(tail) + b"\t\r")
                    expected = b'one dir/' + tail[:-1].replace(br'\"', b'"')
                    self.read_until(fd, b"ARG<" + expected + b">\r\n")

    def test_completion_native_home_roots(self):
        for directory in ("~/Private", "Example Home/Projects", "$HOME/Present"):
            (self.cwd / directory).mkdir(parents=True)
        for i in range(12):
            (self.cwd / "Example Home" / f"item-{i:02}").mkdir()
        fd = self.terminal_session(editing=True)
        def enter(line):
            os.write(fd, line + b"\r")
            self.read_until(fd, b"\x1b[?2004h")
        enter(b"""HOME='Example Home'; save(){ printf '<%s>' "$@" > result; }""")
        for action in (b"-d", b"-f", b"-W 'x y' -o default"):
            enter(b"complete " + action + b" save")
            for line, value in ((br"\~/Pr", "~/Private/"), (b"$HOME/Pr", "Example Home/Projects/"),
                                (br"\$HOME/Pr", "$HOME/Present/"), (b'"$HOME/Pr', "Example Home/Projects/")):
                enter(b"save " + line + b"\t")
                self.assertEqual((self.cwd / "result").read_text(), "<" + value + ">")
            os.write(fd, b"save $HOME/item-\t")
            self.read_until(fd, b"Tab select")
            enter(b"\x1311\r")
            self.assertEqual((self.cwd / "result").read_text(), "<Example Home/item-11/>")

    def test_resize_leaves_upper_prompt_lines_in_place(self):
        import struct

        def resize(columns):
            fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 24, columns, 0, 0))

        fd = self.terminal_session(editing=True)
        resize(80)
        os.write(fd, b"PS1='" + b"U" * 76 + b"\\n% '\r")
        self.read_until(fd, b"U\r\r\n% ")
        os.write(fd, b"echo hi")
        self.read_until(fd, b"echo hi")
        for columns in (70, 60, 90):
            resize(columns)
            # A repeated upper line would stay behind once the terminal rewraps it.
            self.assertNotIn(b"UU", self.read_until(fd, b"% echo hi"))
        os.write(fd, b"\x0c")
        self.read_until(fd, b"U" * 76 + b"\r\r\n% echo hi")
        resize(50)
        self.assertNotIn(b"UU", self.read_until(fd, b"% echo hi"))
        os.write(fd, b"\r")
        self.assertIn(b"U" * 49, self.read_until(fd, b"U\r\r\n% "))
        # A color that spans the lines still applies to the last one.
        os.write(fd, b"PS1='\\[\\e[31m\\]UP\\nLOW\\[\\e[0m\\] '\r")
        self.read_until(fd, b"LOW\x1b[0m ")
        resize(40)
        shown = self.read_until(fd, b"LOW\x1b[0m ")
        self.assertIn(b"\x1b[31mLOW", shown)
        self.assertNotIn(b"UP", shown)

    def test_control_characters_in_completion_columns(self):
        for name in ("p\1\2\3\4", *(f"pab{i}" for i in range(9)), "q" + "\1" * 14, "qabc", "qdef"):
            (self.cwd / name).touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"ls p\x1b?")
        # Two cells per control character, then two separating spaces.
        self.read_until(fd, b"p^A^B^C^D  pab0       pab1")
        os.write(fd, b"\x15ls q\t")
        self.read_until(fd, b"q" + b"^A" * 14)

    def test_completion_filtered_single_arrow(self):
        import struct
        for width in (80, 110):
            fd = self.terminal_session(editing=True)
            fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 20, width, 0, 0))
            os.write(fd, b"""save(){ printf '<%s>' "$@" > result; }; complete -W 'alpha beta gamma' save\r""")
            self.read_until(fd, b"\x1b[?2004h")
            for key in (b"\x02", b"\x1b[D", b"\x1bOD"):
                os.write(fd, b"save \t\t\x13bet\x13" + key + b"Z\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "result").read_text(), "<betaZ>")

    def test_reverse_search_navigation_resumes_matched_row(self):
        saved = self.cwd / "saved"
        self.env.update(HISTFILE=str(saved), HISTSIZE="100")
        for shell in self.shells_for(5):
            for key, expected in ((b"\x10", b"oldest"), (b"\x1b[A", b"oldest"),
                                  (b"\x05\x0e", b"newest"), (b"\x01\x10", b"oldest"),
                                  (b"\x0e", b"newest"), (b"\x1b[B", b"newest")):
                with self.subTest(shell=shell, key=key):
                    saved.write_text("echo oldest >result\necho middle >result\necho newest >result\n")
                    (self.cwd / "result").unlink(missing_ok=True)
                    fd = self.terminal_session(editing=True, shell=shell)
                    os.write(fd, b"\x12middle" + key + b"\r")
                    self.read_until(fd, b"\x1b[?2004h")
                    self.assertEqual((self.cwd / "result").read_bytes(), expected + b"\n")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"history -c; history -s 'echo oldest >result'; history -s 'echo middle >result'; "
                     b"history -s 'echo newer >result'; history -s 'echo middle >result'\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"\x12middle\x12\x10\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_bytes(), b"oldest\n")

    def test_leaving_search_preview_preserves_recalled_edits(self):
        for edit, expected in ((b"", b"newerX"), (b"Y", b"newerY")):
            fd = self.terminal_session(editing=True)
            os.write(fd, b"history -c; history -s 'echo older'; history -s 'echo newer'\r")
            self.read_until(fd, b"\x1b[?2004h")
            os.write(fd, b"\x10X\x0e\x12newer\x05" + edit + b"\x10\x10\x0e\r")
            self.read_until(fd, expected + b"\r\n")

    def test_motion_after_search_redraws_normal_prompt(self):
        for query in (b"older", b"ZZZ"):
            fd = self.terminal_session(editing=True)
            os.write(fd, b"history -s 'echo older'\r")
            self.read_until(fd, b"\x1b[?2004h")
            os.write(fd, b"echo draft\x12" + query)
            self.read_until(fd, query)
            os.write(fd, b"\x05")
            self.read_until(fd, PROMPT)
            os.write(fd, b"a\r")
            self.read_until(fd, b"oldera\r\n" if query == b"older" else b"drafta\r\n")

    def test_reverse_search_navigation_restores_draft_cursor(self):
        saved = self.cwd / "saved"
        self.env.update(HISTFILE=str(saved), HISTSIZE="100")
        for shell in self.shells_for(5):
            saved.write_text("echo middle\necho newest\n")
            fd = self.terminal_session(editing=True, shell=shell)
            # Like ordinary recall, Tonari restores the draft's insertion point.
            # GNU Bash 5.3 moves it to the end of the restored command.
            (self.cwd / "result").unlink(missing_ok=True)
            os.write(fd, b"echo tail\x02\x02\x12middle\x0e\x0eX\x05 >result\r")
            self.read_until(fd, b"\x1b[?2004h")
            expected = b"taXil\n" if shell == TONARI else b"tailX\n"
            self.assertEqual((self.cwd / "result").read_bytes(), expected)

    def test_completion_adjacent_redirect_command(self):
        (self.cwd / "zulu").mkdir()
        for shell in self.shells_for(5):
            fd = self.terminal_session(editing=True, shell=shell)
            os.write(fd, b"cb(){ COMPREPLY=(zuper); }; complete -F cb echo; echo ready''OK\r")
            self.read_until(fd, b"readyOK\r\n")
            for line in (b"echo>out zu", b"echo >out zu", b"echo>>out zu"):
                (self.cwd / "out").unlink(missing_ok=True)
                os.write(fd, line + b"\t; echo done''OK\r")
                self.read_until(fd, b"doneOK\r\n")
                self.assertEqual((self.cwd / "out").read_text(), "zuper\n")

    def test_completion_grid_and_directory_reset(self):
        import struct
        for name in ("Alpha", "Alps", "Amber", "Ample", "Apple"):
            (self.cwd / name).mkdir()
        fd = self.terminal_session(editing=True)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 12, 120, 0, 0))
        os.write(fd, b"""save(){ printf '<%s>' "$@" > result; }\r""")
        self.read_until(fd, b"\x1b[?2004h")
        for key, expected in ((b"\x1b[B", "Apple/"), (b"\x1b[C", "Alps/"), (b"\x1b[D", "Ample/")):
            os.write(fd, b"save A\t\t")
            self.read_until(fd, b"Enter insert")
            os.write(fd, key + b"\r\r")
            self.read_until(fd, b"\x1b[?2004h")
            self.assertEqual((self.cwd / "result").read_text(), "<" + expected + ">")

    def test_syntax_colors_keep_multiple_literal_paths(self):
        self.env.pop("TONARI_SYNTAX_HIGHLIGHT", None)
        for name in ("My File", "Other File"):
            (self.cwd / name).touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, br'cat "My File" Other\ File -n ')
        frame = self.read_until(fd, b"\x1b[0;4mOther\\ File")
        self.assertIn(b'\x1b[0;4m"My File"\x1b[39;24m ', frame)

    def test_picker_marker_follows_terminal_encoding(self):
        for locale, force, mark in (
            ("C", "0", "> "), ("ja_JP.UTF-8", "0", "»"), ("C.UTF8", "0", "»"),
            ("ja_JP.SJIS", "0", "> "), ("ja_JP.UTF-8", "1", "> "),
        ):
            with self.subTest(locale=locale, force=force):
                self.env.update(LC_ALL=locale, LANG="en_US.UTF-8", NO_COLOR="1", TONARI_ASCII_MARKER=force)
                fd = self.terminal_session(editing=True)
                os.write(fd, b"complete -W 'alpha beta' pick; history -s 'echo marker-test'\r")
                self.read_until(fd, b"\x1b[?2004h")
                os.write(fd, b"pick \t\t")
                pad = " " * len(mark)
                frame = self.read_until(fd, ("\x1b[10C" + pad + "beta").encode())
                self.assertIn(("\n" + mark + "alpha").encode(), frame)
                os.write(fd, b"\x1b[B")
                frame = self.read_until(fd, ("\x1b[10C" + mark + "beta").encode())
                self.assertIn(("\n" + pad + "alpha").encode(), frame)
                os.write(fd, b"\x07\x15\x12marker-test\t")
                self.read_until(fd, ("\n"+mark+"echo marker-test").encode())

    def test_picker_expansion_keeps_preview_order_after_directory_changes(self):
        for i in range(80):
            (self.cwd / f"item-{i:02}").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b'pick(){ printf %s "$1" >chosen; }\r')
        self.read_until(fd, b"\x1b[?2004h")
        for changed in (False, True):
            os.write(fd, b"pick item-\t")
            self.read_until(fd, b"Tab select")
            if changed:
                (self.cwd / "item-00").unlink()
                (self.cwd / "item-000").touch()
            os.write(fd, b"\x13")
            self.read_until(fd, b"[1/81] filter> " if changed else b"[1/80] filter> ")
            os.write(fd, b"\t\r\r")
            self.read_until(fd, b"\x1b[?2004h")
            self.assertEqual((self.cwd / "chosen").read_text(), "item-01")
            (self.cwd / "chosen").unlink()

    def test_picker_repaints_changed_cells_and_resets_on_page_and_resize(self):
        import struct
        self.env["TONARI_ASCII_MARKER"] = "1"
        self.env.pop("NO_COLOR", None)
        fd = self.terminal_session(editing=True)

        def send(keys, marker):
            os.write(fd, keys)
            return self.read_until(fd, marker)

        choices = b" ".join(b"item-%02d" % i for i in range(64))
        send(b"pick(){ printf %s \"$1\" >chosen; }; complete -W '" + choices + b"' pick\r",
             b"\x1b[?2004h")
        send(b"pick item-\t\t", b"[1/64]")
        frame = send(b"\t", b"[2/64]")
        self.assertIn(b"  item-00", frame)
        self.assertIn(b"item-01", frame)
        self.assertNotIn(b"item-31", frame)
        self.assertNotIn(b"\x1b[J", frame)
        frame = send(b"\x1b[B", b"[6/64]")
        self.assertIn(b"  item-01", frame)
        self.assertNotIn(b"item-31", frame)
        frame = send(b"\x1b[6~", b"[38/64]")
        self.assertIn(b"item-63", frame)
        self.assertIn(b"\x1b[J", frame)
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 12, 40, 0, 0))
        self.assertIn(b"item-24", self.read_until(fd, b"[38/64]"))
        send(b"\x1b[Z", b"[37/64]")
        send(b"\r\r", b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_text(), "item-36")

    def test_picker_resize_keeps_filter_cursor_and_choice(self):
        import struct
        fd = self.terminal_session(editing=True)
        os.write(fd, b"""save(){ printf '<%s>' "$@" > result; }; complete -W 'alpha beta' save\r""")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"save \t\t\t\x13a\x01")
        self.read_until(fd,b"filter> a\r\x1b[14C")
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 11, 66, 0, 0))
        self.read_until(fd,b"filter> a\r\x1b[14C")
        os.write(fd,b"t\r\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_text(), "<beta>")

    def test_completion_accept_only_visible_hint(self):
        import struct
        (self.cwd / "Book.txt").touch()
        for motion in (b"\x06", b"\x05", b"\x1b[F", b"\x1b[C"):
            with self.subTest(motion=motion):
                fd = self.terminal_session(editing=True)
                os.write(fd, b"""save(){ printf '<%s>' "$@" > result; }\r""")
                self.read_until(fd, b"\x1b[?2004h")
                os.write(fd, b"save Boo")
                self.read_until(fd, b"\x1b[2mk.txt")
                os.write(fd, motion + b"\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "result").read_text(), "<Book.txt>")
                os.write(fd, b"save data" + b"X"*160 + b" SECRET\r")
                self.read_until(fd, b"\x1b[?2004h")
                fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 4, 24, 0, 0))
                os.write(fd, b"save dat")
                self.read_until(fd, "…".encode())
                os.write(fd, motion + b"\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "result").read_text(), "<dat>")

    def test_picker_pages_and_restores_midline_cursor(self):
        for i in range(24):
            (self.cwd / f"paper-{i:02d}").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"printf '%s' paper- >chosen" + b"\x02" * 8 + b"\t\x13")
        self.read_until(fd, b"> paper-00")
        os.write(fd, b"paper-1" + b"\t" * 8)
        self.read_until(fd, b"> paper-18")
        os.write(fd, b"\x1b[Z")
        self.read_until(fd, b"> paper-17")
        # Split the down arrow between reads and send an unbound CSI sequence.
        os.write(fd, b"\x1b[")
        time.sleep(0.02)
        os.write(fd, b"B\x1b[3~\r")
        self.read_until(fd, b"paper-13 >chosen")
        self.assertFalse((self.cwd / "chosen").exists())
        os.write(fd, b"X\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_text(), "paper-13X")
        os.write(fd, b"printf '%s' paper- >cancelled" + b"\x02" * 11 + b"\t\x13")
        self.read_until(fd, b"> paper-00")
        os.write(fd, b"19")
        self.read_until(fd, b"> paper-19")
        # Escape alone restores the draft; a later key goes at its original cursor.
        os.write(fd, b"\x1b")
        self.read_until(fd, b"paper- >cancelled")
        os.write(fd, b"end\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "cancelled").read_text(), "paper-end")

    def test_picker_respects_programmable_completion_and_interrupt(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b'pick() { printf %s "$1" >arg; }; words() { echo call >>calls; '
                     b'COMPREPLY=(alpha beta); }; complete -o nospace -F words pick\r')
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick \t\x13")
        self.read_until(fd, b"> alpha")
        calls = (self.cwd / "calls").read_bytes()
        os.write(fd, b"be")
        self.read_until(fd, b"> beta")
        os.write(fd, b"\r-more\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "arg").read_text(), "beta-more")
        self.assertEqual((self.cwd / "calls").read_bytes(), calls)
        os.write(fd, b"echo executed >discarded; pick \t\t")
        self.read_until(fd, b"> alpha")
        os.write(fd, b"\x03")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"echo ready >resumed\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertFalse((self.cwd / "discarded").exists())
        self.assertEqual((self.cwd / "resumed").read_text(), "ready\n")

    def test_picker_ranks_history_within_the_same_context(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        rows = [(0, "tool --model cedar")] * 4 + [(0, "tool --model birch")] * 2
        rows += [(0, "tool --model alder --model alder --model alder"), (0, "tool --model birch-2"), (1, "tool --model failed")]
        journal.write_text("".join(f"1\t1\t{code}\t{self.cwd}\t{cmd}\n" for code, cmd in rows))
        fd = self.terminal_session(editing=True)
        os.write(fd, b"tool --model \t\x13")
        out = self.read_until(fd, b"  alder").replace(b"\r", b"")
        self.assertIn(b"> cedar\n  birch\n  birch-2\n  alder", self.grid_rows(out))
        os.write(fd, b"bir\x1b[B\r")
        self.read_until(fd, PROMPT + b"tool --model birch-2 ")
        os.write(fd, b"\x15complete -o nosort -W 'zeta zeta alpha amber alpha' tool\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"tool \t\t")
        out = self.read_until(fd, b"  amber").replace(b"\r", b"")
        self.assertIn(b"> zeta\n  alpha\n  amber", self.grid_rows(out))

    def test_history_argument_preserves_directory_requirements(self):
        (self.cwd / "foo").mkdir()
        (self.cwd / "foo/abc").touch()
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        for args in ("foo/abc foo/abc/", "foo/abc/ foo/abc", "foo/abc/. foo/abc"):
            with self.subTest(args=args):
                journal.write_text(f"1\t1\t0\t{self.cwd}\tprintf {args}\n")
                fd = self.terminal_session(editing=True)
                os.write(fd, b"echo ab\t")
                self.read_until(fd, PROMPT + b"echo foo/abc ")
                os.write(fd, b"\r")
                self.read_until(fd, b"\x1b[?2004lfoo/abc\r")

    def test_history_literal_and_parsed_option_ties(self):
        (self.cwd / ".git").mkdir()
        (self.cwd / "other").mkdir()
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        rows = [
            ("other", "to'ol' --mo'del' blue"),
            ("other", "tool --model relative/other"),
            (".", "echo ok | tool --model 'green tea'"),
            (".", "tool --model bad; if"),
            (".", "tool --model red --tag=1"),
        ]
        journal.write_text("".join(f"1\t1\t0\t{self.cwd / d}\t{cmd}\n" for d, cmd in rows))
        fd = self.terminal_session(editing=True)
        os.write(fd, b"tool() { printf '<%s>' \"$@\" > selected; }\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"tool --model \t\x13")
        frame = self.read_until(fd, b"filter>").replace(b"\r", b"")
        self.assertIn(b"> red\n  green tea\n  blue", self.grid_rows(frame))
        self.assertNotIn(b"bad", frame)
        self.assertNotIn(b"relative/other", frame)
        os.write(fd, b"green\r\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "selected").read_text(), "<--model><green tea>")

    def test_completion_keeps_terminal_input_with_its_owner(self):
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"""pick() { /bin/sh -c 'printf "owner-%s>" ready >&2; IFS= read -r answer; printf %s "$answer" > owned'; COMPREPLY=(match); }; complete -F pick demo\r""")
                self.read_until(fd, b"\x1b[?2004h")
                os.write(fd, b"demo ma\t")
                self.read_until(fd, b"owner-ready>")
                os.write(fd, b"reply\n")
                self.read_until(fd, b"tch ")
                self.assertEqual((self.cwd / "owned").read_bytes(), b"reply")

    def test_completion_echoes_edits_before_a_helper_finishes(self):
        fd = self.terminal_session(editing=True)
        for mode in ("foreground", "capture", "shell loop"):
            with self.subTest(mode=mode):
                # The helper cannot exit until the test has observed both the IME
                # commit and a separate Backspace. No wall-clock threshold.
                gate = self.cwd / "release"
                gate.unlink(missing_ok=True)
                wait = """/bin/sh -c 'printf "waiting-%s>" ready >&2; while [ ! -f release ]; do /bin/sleep 0.01; done'"""
                if mode == "capture":
                    wait = f"ignored=$({wait})"
                elif mode == "shell loop":
                    wait = """printf 'waiting-%s>' ready >&2; while [[ ! -e release ]]; do :; done"""
                cmd = f'calls=0; pick() {{ ((calls++)); {wait}; COMPREPLY=(match); }}; demo() {{ printf "%s|%s|%s" "$1" "$2" "$calls" > completed; }}; complete -o typeahead -F pick demo'
                os.write(fd, cmd.encode() + b"\r")
                self.read_until(fd, b"\x1b[?2004h")
                os.write(fd, b"demo ma\t")
                self.read_until(fd, b"waiting-ready>")
                os.write(fd, "日本🌱".encode())
                self.read_until(fd, PROMPT + "demo ma日本🌱".encode())
                os.write(fd, b"\x7f!")
                self.read_until(fd, PROMPT + "demo ma日本!".encode())
                gate.touch()
                os.write(fd, b"\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "completed").read_text(), "match|日本!|1")

    def test_abbreviated_paths_and_project_arguments(self):
        kernel = self.cwd / "src/backend/cuda/kernel file🌱"
        kernel.parent.mkdir(parents=True)
        kernel.touch()
        (self.cwd / ".git").mkdir()
        (self.cwd / "build/4070ti-release").mkdir(parents=True)
        (self.cwd / "other").mkdir()
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        journal.write_text(f"1\t1\t0\t{self.cwd}\tcmake --build build/4070ti-release\n"
                           f"1\t2\t0\t{self.cwd}/other\trun --model mistral-large\n"
                           f"1\t3\t1\t{self.cwd}\trun --model mistral-failed\n"
                           f"1\t4\t0\t{self.cwd.parent}\trun --model mistral-unrelated\n"
                           f"1\t5\t0\t{self.cwd}\trun --model $(touch EVALUATED)\n")
        fd = self.terminal_session(editing=True)
        def edit(line, expected):
            os.write(fd, b"\x15" + line + b"\t")
            self.read_until(fd, PROMPT + expected)
        edit(b": s/b/c/ker", ": src/backend/cuda/kernel\\ file🌱 ".encode())
        edit(b"cd s/b/cu", b"cd src/backend/cuda/")
        (self.cwd / "src/build/core").mkdir(parents=True)
        (self.cwd / "src/build/core/kernel-b").touch()
        os.write(fd, b"\x15: s/b/c/ker\t\t")
        self.read_until(fd, b"src/build/core/kernel-b")
        edit(b": ~/s/build/co/ke", b": ~/src/build/core/kernel-b ")
        (self.cwd / "src/build/.hidden").mkdir()
        (self.cwd / "src/build/.hidden/private").touch()
        edit(b": s/build/.h/pr", b": src/build/.hidden/private ")
        (self.cwd / "src/link").symlink_to("backend")
        edit(b": s/l/c/ker", ": src/link/cuda/kernel\\ file🌱 ".encode())
        edit(b"ctest --test-dir 4070", b"ctest --test-dir build/4070ti-release/")
        edit(b"run --model ", b"run --model mistral-large ")
        (self.cwd / "mistral-local").touch()
        edit(b"run --model mist", b"run --model mistral-local ")
        os.write(fd, b"\x15complete -W unrelated run\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"run --model mist\t@")
        self.read_until(fd, PROMPT + b"run --model mist@")
        self.assertFalse((self.cwd / "EVALUATED").exists())

    def test_alias_completion_context_and_reverse_search_caret(self):
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"""shopt -s progcomp_alias; alias g='real sub'; cb(){ printf '%s|%s|%s|%s|%s' "$1" "$3" "$COMP_LINE" "$COMP_CWORD" "$COMP_POINT" > ctx; COMPREPLY=(match); }; complete -F cb real\r""")
                self.read_until(fd, b"\x1b[?2004h")
                os.write(fd, b"g ma\t")
                self.read_until(fd, b"tch ")
                self.assertEqual((self.cwd / "ctx").read_text(), "real|sub|real sub ma|2|11")
                os.write(fd, b"\x15v=AC\x02\x12missing\x07B\x05; printf %s \"$v\" > caret\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "caret").read_text(), "ABC")

        fd = self.terminal_session(editing=True)
        os.write(fd, b"alias g=real; complete -W original real\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"g or\t")
        self.read_until(fd, PROMPT + b"g original ")
        os.write(fd, b"\x15complete -W override g\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"g ov\t")
        self.read_until(fd, PROMPT + b"g override ")
        os.write(fd, b"\x15complete -r g; shopt -u progcomp_alias\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"g or\t@")
        self.read_until(fd, PROMPT + b"g or@")

    def test_completion_loader_retry_can_follow_an_alias(self):
        # GNU 5.2.15 rings the bell on this alias after the default loader returns 124.
        for shell in ((TONARI,) if self.bash_before_53() else (BASH, TONARI)):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"shopt -s progcomp_alias; alias g=real; "
                         b"real(){ printf '<%s>' \"$@\" > argv; }; "
                         b"load(){ COMPREPLY=(fooBAD); return 124; }; "
                         b"cb(){ COMPREPLY=(foobar); }; complete -D -F load; "
                         b"complete -F cb real; echo rea''dy\r")
                ready = self.read_until(fd, b"ready\r\n")
                self.read_until(fd, PROMPT, initial=ready.split(b"ready\r\n", 1)[1])
                os.write(fd, b"g fo\t")
                self.read_until(fd, b"bar ")
                os.write(fd, b"@\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "argv").read_bytes(), b"<foobar><@>")
                (self.cwd / "argv").unlink()

    def test_long_line_appends_without_reprinting_the_paste(self):
        fd = self.terminal_session(editing=True)
        payload = b"x" * 4080
        os.write(fd, b"\x1b[200~v=" + payload + b"Z\x1b[201~")
        self.read_until(fd, b"Z")
        os.write(fd, "日本🌱!".encode())
        display = self.read_until(fd, b"!")
        self.assertLess(len(display), 64)
        os.write(fd, b"\x7f@")
        self.read_until(fd, b"@")
        os.write(fd, b"\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b'printf %s "$v" > value\r')
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "value").read_bytes(), payload + "Z日本🌱@".encode())

    def test_canceling_paste_preserves_split_end_marker_and_next_command(self):
        end = b"\x1b[201~"
        for split in range(len(end)):
            with self.subTest(split=split):
                pid, fd = self.terminal_session(editing=True, with_pid=True)
                os.write(fd, b"\x1b[200~draft=discarded" + end[:split])
                self.read_until(fd, b"draft=discarded")
                os.kill(pid, signal.SIGINT)
                self.read_until(fd, b"if the paste has stopped.")
                os.write(fd, end[split:] + b"printf 'next=%s/%s\\n' \"$?\" \"${draft-unset}\"\r")
                self.read_until(fd, b"next=130/unset\r\n")

    def test_timed_edited_read_discards_remaining_paste(self):
        end = b"\x1b[201~"
        for split in (0, 3, 5):
            with self.subTest(split=split):
                fd = self.terminal_session(editing=True)
                os.write(fd, b"value=before; read -e -t .35 -p 'timed'PASTE value; printf 'read=%s/%s\\n' \"$?\" \"$value\"\r")
                self.read_until(fd, b"timedPASTE")
                os.write(fd, b"\x1b[200~partial" + end[:split])
                # The next shell command must retain the read's status and value.
                self.read_until(fd, b"read=142/\r\n")
                tail = b"value=discarded\r" if split == 0 else b""
                os.write(fd, tail + end[split:] + b"printf 'next=%s\\n' \"$value\"\r")
                self.read_until(fd, b"next=\r\n")

    def test_edited_read_timeout_clears_variables(self):
        for shell in self.shells_for((5, 3)):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"v=old w=old a=(1 2)\r")
                self.read_until(fd, PROMPT)
                os.write(fd, b"read -e -t .2 v w; echo \"x$?/$v/$w\"; read -e -t .2 -a a; echo \"y$?/${a[*]}\"\r")
                self.read_until(fd, b"x142//\r\n")
                self.read_until(fd, b"y142/\r\n")

    def test_second_edited_read_keeps_discarding_after_timeout(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"read -e -t .35 -p first'READ' a; read -e -t .35 -p second'READ' b; echo statuses=$?/${a-unset}/${b-unset}\r")
        self.read_until(fd, b"firstREAD")
        os.write(fd, b"\x1b[200~partial")
        self.read_until(fd, b"if the paste has stopped.")
        os.write(fd, b"discarded=1\r\x1b[20")
        self.read_until(fd, b"statuses=142//\r\n")
        os.write(fd, b"1~echo next=${discarded-unset}\r")
        self.read_until(fd, b"next=unset\r\n")

    def check_picker_paste_after_trap(self, prefix, suffix):
        pid, fd = self.terminal_session(editing=True, with_pid=True)
        (self.cwd / "pick-apple").touch()
        (self.cwd / "pick-pear").touch()
        os.write(fd, b"tty > ttyname; bind 'set keyseq-timeout 5000'; trap 'echo caught''SIGNAL' USR1; echo tty''READY\r")
        ready = self.read_until(fd, b"ttyREADY\r\n")
        # Wait until the next editor has disabled IXON before sending Ctrl-S.
        self.read_until(fd, b"\x1b[?2004h", initial=ready)
        with open((self.cwd / "ttyname").read_text().strip(), "rb", buffering=0) as terminal:
            os.write(fd, b": pick-\t\x13")
            self.read_until(fd, b"> pick-apple")
            # Observe the prefix on the slave before letting the picker drain it.
            # A new master write can initially report zero bytes on the slave.
            os.kill(pid, signal.SIGSTOP)
            self.assertTrue(os.WIFSTOPPED(os.waitpid(pid, os.WUNTRACED)[1]))
            os.write(fd, prefix)
            self.assertTrue(select.select([terminal], [], [], 3)[0])
            os.kill(pid, signal.SIGCONT)
            self.wait_for_input_consumed(terminal.fileno())
            os.kill(pid, signal.SIGUSR1)
            self.read_until(fd, b"caughtSIGNAL\r\n")
            os.write(fd, suffix)
            self.read_until(fd, b"> pick-pear")
            os.write(fd, b"\r")
            self.read_until(fd, PROMPT + b": pick-pear ")

    def test_picker_resumes_pasted_filter_after_a_trap(self):
        self.check_picker_paste_after_trap(b"\x1b[200~pear\x1b[20", b"1~")

    def test_picker_resumes_interrupted_paste_opener(self):
        paste = b"\x1b[200~pear\x1b[201~"
        for split in (2, 5):
            with self.subTest(split=split):
                self.check_picker_paste_after_trap(paste[:split], paste[split:])

    def test_stalled_paste_is_visible_before_the_closing_marker(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"v='!'\x02\x02\x1b[200~" + "日本".encode() + b"\xf0\x9f")
        partial = self.read_until(fd, PROMPT + "v='日本!'".encode())
        self.assertNotIn("�".encode(), partial)
        os.write(fd, b"\x8c\xb1\x1b[201~\x05; printf %s \"$v\" > result\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_text(), "日本🌱!")

    def test_large_multiline_viewport_and_cursor_edits(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"""save(){ printf %s "$READLINE_LINE" > snapshot; printf 'saved<%s>' yes >&2; }; bind -x '"\\C-x!":save'\r""")
        self.read_until(fd, b"\x1b[?2004h")
        # Write in pieces as a real terminal would. The editor only paints the
        # visible neighbourhood even when there are thousands of hard breaks.
        text = "BEGIN " + ("日本🌱 xyz\n" * 3000) + "last Ω"
        packet = b"\x1b[200~" + text.encode() + b"\x1b[201~"
        # A terminal emulator drains redraws while delivering a paste. If both
        # ends fill their output queue, a write-only test driver deadlocks.
        drawn = bytearray()
        deadline = time.monotonic() + 10
        os.set_blocking(fd, False)
        try:
            while packet:
                remaining = deadline - time.monotonic()
                self.assertGreater(remaining, 0, "paste delivery stalled")
                readable, writable, _ = select.select([fd], [fd], [], remaining)
                if readable:
                    drawn.extend(os.read(fd, 65536))
                if writable:
                    packet = packet[os.write(fd, packet[:2048]):]
        finally:
            os.set_blocking(fd, True)
        drawn = self.read_until(fd, "Ω".encode(), initial=bytes(drawn))
        self.assertLess(max(map(len, drawn.split(b"\x1b[J"))), 4096)
        os.write(fd, b"\x01")
        # Home finishes its redraw by positioning the caret after the ASCII
        # prompt. A PTY read may end anywhere within the preceding viewport.
        head = self.read_until(fd, b"\r\x1b[%dC" % len(PROMPT))
        self.assertIn(b"BEGIN ", head)
        self.assertLess(len(head), 4096)
        os.write(fd, b"\x06")
        moved = self.read_until(fd, b"\x1b[1C")
        self.assertLess(len(moved), 32)
        os.write(fd, b"\x1b[3~" + "雪".encode() + b"\x05\x7f@\x18!")
        self.read_until(fd, b"saved<yes>")
        self.assertEqual((self.cwd / "snapshot").read_text(), "B雪" + text[2:-1] + "@")

    def test_overwrite_copy_and_yank_against_readline(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"""bind '"\\e[2~": overwrite-mode'; bind '"\\ew": copy-region-as-kill'\r""")
                self.read_until(fd, b"\x1b[?2004h")
                for edit, expected in [
                    ("東京".encode(), "A東京D"), (b"X\x7f", "A CD"),
                    (b"\x1b[200~xy\x1b[201~", "AxyBCD"),
                ]:
                    os.write(fd, b"v='ABCD'" + b"\x02" * 4 + b"\x1b[2~" + edit
                             + b'\x05; printf %s "$v" > result\r')
                    self.read_until(fd, b"\x1b[?2004h")
                    self.assertEqual((self.cwd / "result").read_text(), expected)
                os.write(fd, b"v='abc'" + b"\x02\0\x02\x02\x1bw\x19\x05; printf %s \"$v\" > result\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "result").read_text(), "abcbc")

    def read_edit_prompt(self, fd, marker):
        output = self.read_until(fd, marker)
        self.read_until(fd, PROMPT, initial=output.partition(marker)[2])

    def test_paste_yank_region_and_ring_selection(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        copy = b"\x1bw"
        yank = b"\x19"
        seed = b"save alpha\x17\x01\x05beta\x17\x01\x05"
        for shell in self.shells_for(5):
            fd = self.terminal_session(editing=True, shell=shell)
            os.write(fd, b"""save(){ printf '<%s>' "$@" > result; echo edit''OK; }; bind '"\\ew": copy-region-as-kill'; echo rea''dy\r""")
            self.read_edit_prompt(fd, b"ready\r\n")
            for keys, expected in [
                (b"save " + b"\x1b[200~" + "日本".encode() + b"\x1b[201~" + copy + b"\x05 " + yank, "<日本><日本>"),
                (b"save alpha\x17" + yank + copy + b"\x05 " + yank, "<alpha><alpha>"),
                (b"save abc" + b"\x02"*3 + b"\0\x05" + copy*2 + b"\x05 " + yank, "<abc><abcabc>"),
                (seed + yank + b"\x1by " + yank, "<alpha><alpha>"),
                (b"save " + yank, "<alpha>"),
                (b"save abc\x17" + yank*2 + b"\x1f\x1fXYZ" + copy + b" " + yank, "<XYZ><XYZ>"),
            ]:
                with self.subTest(shell=shell, keys=keys):
                    os.write(fd, keys + b"\r")
                    self.read_edit_prompt(fd, b"editOK\r\n")
                    self.assertEqual((self.cwd / "result").read_text(), expected)
            os.write(fd, b"""cap(){ printf '%s' "$READLINE_MARK" >mark; READLINE_LINE=': set''tled'; READLINE_POINT=9; READLINE_MARK=9; }; bind -x '"\\C-x!":cap'; echo rea''dy\r""")
            self.read_edit_prompt(fd, b"ready\r\n")
            os.write(fd, b"""bind '"\\em": set-mark'; echo rea''dy\r""")
            self.read_edit_prompt(fd, b"ready\r\n")
            os.write(fd, "foo 雪a".encode() + b"\x1bm\x01" + "本".encode() + b"\x18!")
            self.read_until(fd, b": settled")
            self.assertEqual((self.cwd / "mark").read_text(), "6")
            os.write(fd, b"\x05\x15")
            for typed in ((b"WXYZ",), (b"W", b"X", b"Y", b"Z")):
                os.write(fd, "save A雪b".encode() + b"\x02\x1bm\x01" + b"\x06"*5)
                for packet in typed:
                    os.write(fd, packet)
                    self.read_until(fd, packet[-1:])
                os.write(fd, b"\x18\x18@\r")
                self.read_edit_prompt(fd, b"editOK\r\n")
                self.assertEqual((self.cwd / "result").read_text(), "<WXYZ@A雪b>")
            for edit, expected in [(b"\x1b[200~\x1b[201~", "6"), (b"\x0b", "6"), (b"\x17", "5")]:
                os.write(fd, "save 雪".encode() + edit + b"\x18!")
                self.read_until(fd, b": settled")
                self.assertEqual((self.cwd / "mark").read_text(), expected)
                os.write(fd, b"\x15")

    def test_counted_vi_put_and_undo(self):
        for shell in self.shells_for(5):
            fd = self.terminal_session(editing=True, shell=shell)
            os.write(fd, b"""set -o vi; bind 'set keyseq-timeout 20'; save(){ printf '<%s>' "$@" >result; echo edit''OK; }; echo rea''dy\r""")
            self.read_edit_prompt(fd, b"ready\r\n")
            for word, op, expected in [
                (b"alpha", b"2p", b"<alphaalphaalpha>"), (b"alpha", b"2P", b"<alphalphaalphaa>"),
                (b"alpha", b"2pu", b"<alphaalpha>"), (b"A", b"2pu", b"<A>"),
                (b"A", b"p2pu", b"<A>"), (b"A", b"2ppu", b"<A>"),
                (b"xx", b"3p2u", b"<xxxx>"), (b"A", b"21p2u", b"<A>"),
                (b"A", b"1000001p", b"<AA>"), (b"A", b"999999999p", b"<"+b"A"*100+b">"),
            ]:
                with self.subTest(shell=shell, word=word, op=op):
                    os.write(fd, b"save " + word + b"\x1b")
                    time.sleep(.06)
                    os.write(fd, b"0wy$$" + op + b"\r")
                    self.read_edit_prompt(fd, b"editOK\r\n")
                    self.assertEqual((self.cwd / "result").read_bytes(), expected)

            for initial in (b"\x1b[200~hello\x1b[201~", b"\x19"):
                os.write(fd, b"save A\x1b")
                time.sleep(.06)
                os.write(fd, b"0wy$$\r")
                self.read_edit_prompt(fd, b"editOK\r\n")
                os.write(fd, b"save " + initial + b"\x1b")
                time.sleep(.06)
                os.write(fd, b"pu\r")
                self.read_edit_prompt(fd, b"editOK\r\n")
                self.assertEqual((self.cwd / "result").read_bytes(), b"<A>" if initial == b"\x19" else b"<hello>")

            for keys, expected in [(b"xx", b"<b>"), (b"dwdw", b"<de>")]:
                fresh = self.terminal_session(editing=True, shell=shell)
                os.write(fresh, b"""set -o vi; bind 'set keyseq-timeout 20'; save(){ printf '<%s>' "$@" >result; echo edit''OK; }; echo rea''dy\r""")
                self.read_edit_prompt(fresh, b"ready\r\n")
                os.write(fresh, b"save abc de ghi\x1b")
                time.sleep(.06)
                os.write(fresh, b"0w" + keys + b"\r")
                self.read_edit_prompt(fresh, b"editOK\r\n")
                os.write(fresh, b"set -o emacs; echo mod''eOK\r")
                self.read_edit_prompt(fresh, b"modeOK\r\n")
                os.write(fresh, b"save \x19\x1by\r")
                self.read_edit_prompt(fresh, b"editOK\r\n")
                self.assertEqual((self.cwd / "result").read_bytes(), expected)
            for motion in (b"l", b"w"):
                os.write(fd, b"save aa bb cc\x1b")
                time.sleep(.06)
                os.write(fd, b"0wd1000001" + motion + b"\r")
                self.read_edit_prompt(fd, b"editOK\r\n")
                expected = (b"<a><bb><cc>" if shell == BASH and bash_version() >= (5, 3) and motion == b"w"
                            else b"<aa><bb><cc>")
                self.assertEqual((self.cwd / "result").read_bytes(), expected)

    def test_editor_paste_suggestions_completion_and_shared_history(self):
        self.env["HISTCONTROL"] = "ignoreboth"
        fd = self.terminal_session(editing=True)
        other = self.terminal_session(editing=True)
        editing = b"\x1b[?2004h"

        def enter(terminal, text):
            os.write(terminal, text + b"\r")
            return self.read_until(terminal, editing)

        # Paste is one edit, including its final newline. A separate Enter runs it.
        os.write(fd, b"\x1b[200~printf 'A\\n' >> pasted\nprintf 'B\\n' >> pasted\n\x1b[201~")
        self.read_until(fd, b"pasted")
        self.assertFalse((self.cwd / "pasted").exists())
        enter(fd, b"")
        self.assertEqual((self.cwd / "pasted").read_bytes(), b"A\nB\n")
        (self.cwd / "a path").write_text("worked\n")
        self.assertIn(b"worked\r\n", enter(fd, b"cat a\\ p\t"))
        enter(fd, b"complete -W 'alpha beta' printf")
        self.assertIn(b"alpha", enter(fd, b"printf alp\t"))
        enter(fd, b"echo violet >> recalled")
        enter(fd, b"echo viol\x1b[C")
        enter(other, b"\x12violet")
        self.assertEqual((self.cwd / "recalled").read_text().splitlines(), ["violet"] * 3)
        enter(other, b" echo omit-secret > /dev/null")
        enter(other, b"HISTIGNORE='*ignore-this-command*'; echo ignore-this-command > /dev/null")
        journal = self.cwd / ".local/state/tonari/history"
        self.assertNotIn("ignore-this-command", journal.read_text())
        self.assertNotIn("omit-secret", journal.read_text())
        self.assertFalse((self.cwd / ".bash_history").exists())
        # Remove a complete UTF-8 character and insert a replacement at the caret.
        enter(fd, 'echo 猫雪'.encode() + b'\x1b[D\x7f' + '犬'.encode() + b'\x1b[F > unicode')
        self.assertEqual((self.cwd / "unicode").read_text(), "犬雪\n")

    def test_recall_colors_builtin_in_first_frame(self):
        self.env.pop("TONARI_SYNTAX_HIGHLIGHT", None)
        self.env["HISTFILE"] = "/dev/null"
        fd = self.terminal_session(editing=True)
        os.write(fd, b"echo recalled >saved\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "saved").read_bytes(), b"recalled\n")
        (self.cwd / "saved").unlink()
        os.write(fd, b"\x1b[A")
        frame = self.read_until(fd, b"recalled")
        self.assertIn(b"\x1b[0;32mecho\x1b[39;24m ", frame.split(b"recalled", 1)[0])
        os.write(fd, b"\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "saved").read_bytes(), b"recalled\n")

    def test_syntax_colors_are_display_only_and_idle_lookups(self):
        self.env.pop("TONARI_SYNTAX_HIGHLIGHT", None)
        self.env["HISTFILE"] = "/dev/null"
        (self.cwd / "文書").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"cat " + "文書".encode())
        self.read_until(fd, b"\x1b[0;4m" + "文書".encode())
        os.write(fd, b"\x03")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"zz_absent_xyz ")
        self.read_until(fd, b"\x1b[0;31mzz_absent_xyz")
        os.write(fd, b"\x03")
        self.read_until(fd, b"\x1b[?2004h")
        # Incremental writes may split a single color span. Request a full
        # frame explicitly instead of relying on idle command verification.
        os.write(fd, b"""printf '%s' 'a | b' | cat >result # end\x0c""")
        frame = self.read_until(fd, b"\x1b[0;90m# end")
        self.assertIn(b"\x1b[0;33m'a | b'", frame)
        self.assertIn(b"\x1b[0;35m|", frame)
        self.assertIn(b"\x1b[0;35m>", frame)
        self.assertFalse((self.cwd / "result").exists())
        os.write(fd, b"\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_bytes(), b"a | b")

    def test_colored_append_wraps_the_whole_grapheme(self):
        import struct
        self.env.pop("TONARI_SYNTAX_HIGHLIGHT", None)
        self.env["HISTFILE"] = "/dev/null"
        fd = self.terminal_session(editing=True)
        os.write(fd, b's() { printf %s "$1" >saved; }\r')
        self.read_until(fd, b"\x1b[?2004h")
        fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 14, 0, 0))
        os.write(fd, b"s 'a")
        self.read_until(fd, b"'a")
        prepend = "\u0600".encode()
        os.write(fd, prepend)
        self.read_until(fd, prepend)
        os.write(fd, b"A")
        frame = self.read_until(fd, b"A")
        self.assertIn(b"\r\n" + prepend + b"A", frame)
        os.write(fd, b"\x0c")
        self.assertIn(b"\r\n" + prepend + b"A", self.read_until(fd, b"A"))
        # Left crosses the whole cluster. Insert before it, then submit the draft.
        os.write(fd, b"\x02X\x05'\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "saved").read_bytes(), b"aX" + prepend + b"A")

    def test_alt_enter_edits_multiline_as_one_draft(self):
        for shell in self.shells_for(5):
            fd = self.terminal_session(editing=True, shell=shell)
            newline = b"\x1b\r" if shell == TONARI else b"\x16\n"  # Bash quoted-insert
            os.write(fd, b"echo one >first" + newline + b"echo two >second")
            self.read_until(fd, b"second")
            self.assertFalse((self.cwd / "first").exists())
            if shell == TONARI:
                os.write(fd, b"\x1b[A")
                os.write(fd, b"X")
            os.write(fd, b"\r")
            self.read_until(fd, b"\x1b[?2004h")
            first = self.cwd / ("firstX" if shell == TONARI else "first")
            self.assertEqual(first.read_text(), "one\n")
            self.assertEqual((self.cwd / "second").read_text(), "two\n")
            first.unlink()
            (self.cwd / "second").unlink()

    def test_alt_enter_undo_and_inputrc_override(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"printf %s a\x1b[13;3u\x1fb >result\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_bytes(), b"ab")
        os.write(fd, b"""bind '"\\e\\C-m": "X"'\r""")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"printf %s a\x1b\rb >result\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_bytes(), b"aXb")

    def test_picker_callback_marks_and_rank_survive_widening(self):
        self.env["NO_COLOR"] = "1"
        (self.cwd / "zzzcat").mkdir()
        fd = self.terminal_session(editing=True)
        setup = (b"pick(){ printf '%s|' \"$@\" >chosen; }; "
                 b"gen(){ COMPREPLY=(aacatmid b01 b02 b03 b04 b05 b06 b07 b08 b09 zzzcat); }; "
                 b"complete -d -F gen pick; bind 'set visible-stats off'\r")
        os.write(fd, setup)
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick X\t\x13")
        self.read_until(fd, b"filter> ")
        for packet in (b"cat", b"Z\x7f"):
            os.write(fd, packet)
            self.read_until(fd, b"> aacatmid")
        os.write(fd, b"\r\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_bytes(), b"aacatmid|")
        os.write(fd, b"gen(){ COMPREPLY=(zzzcat zzzcat/); }; complete -o filenames -F gen pick\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick \t")
        self.read_until(fd, b"zzzcat/")
        os.write(fd, b"child\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_bytes(), b"zzzcat/child|")

    def test_journal_search_reverses_beyond_histsize(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        rows = ["v=zebraOLD", "v=zebraMID", "v=zebraNEW"] + [": padding"] * 20
        journal.write_text("".join(f"1\t1\t0\t/tmp\t{r}\n" for r in rows))
        self.env["HISTSIZE"] = "7"
        inputrc = self.cwd / "inputrc"
        inputrc.write_text('"\\C-xf": forward-search-history\n')
        self.env["INPUTRC"] = str(inputrc)
        fd = self.terminal_session(editing=True)
        for key, marker in [(b"\x12zebra", b"v=zebraNEW"), (b"\x12", b"v=zebraMID"),
                            (b"\x18f", b"v=zebraMID"), (b"\x18f", b"v=zebraNEW"),
                            (b"\x12", b"v=zebraNEW"), (b"\x12", b"v=zebraMID")]:
            os.write(fd, key)
            self.read_until(fd, marker)
        os.write(fd, b'\r')
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b'printf %s "$v" >chosen\r')
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_bytes(), b"zebraMID")

    def test_history_quoted_option_remains_eligible(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        journal.write_text("1\t1\t0\t/tmp\tls '-l'\n")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"ls ")
        self.read_until(fd, b"\x1b[2m'-l'")
        os.write(fd, b"\x1b[C\x01printf '%s|' \x05 >chosen\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_bytes(), b"ls|-l|")

    def test_file_ghost_rechecks_directory_and_symlink_target(self):
        self.env["HISTFILE"] = "/dev/null"
        folder = self.cwd / "folder"
        folder.mkdir()
        target = self.cwd / "target"
        target.mkdir()
        (folder / "item-b").symlink_to(target)
        inputrc = self.cwd / "inputrc"
        inputrc.write_text("set mark-symlinked-directories on\n")
        self.env["INPUTRC"] = str(inputrc)
        fd = self.terminal_session(editing=True)
        for i, suffix in enumerate((b"b/", b"b", b"a")):
            if i == 1:
                target.rmdir()
                target.touch()
            elif i == 2:
                (folder / "item-a").touch()
            os.write(fd, b"echo folder/item-")
            self.read_until(fd, b"\x1b[2m" + suffix + b"\x1b[0m")
            if i < 2:
                os.write(fd, b"\x15")
                self.read_until(fd, PROMPT)
        os.write(fd, b"\x1b[C >chosen\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_text(), "folder/item-a\n")

    def test_history_checks_indented_and_older_operands_after_tab(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        rows = [" cat zz-valid", " cat zz-stale"] + [": unrelated"] * 2000
        journal.write_text("".join(f"1\t1\t0\t/tmp\t{r}\n" for r in rows))
        (self.cwd / "zz-valid").write_text("first")
        (self.cwd / "other").mkdir()
        (self.cwd / "other/zz-stale").write_text("second")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"cb(){ cd other; COMPREPLY=(); }; complete -F cb cat\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b" cat zz")
        self.read_until(fd, b"\x1b[2m-valid")
        os.write(fd, b"\t")
        self.read_until(fd, b"\x1b[2m-stale")
        os.write(fd, b"\x1b[C >chosen\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "other/chosen").read_bytes(), b"second")

    def test_syntax_mutation_and_history_hint_repaint(self):
        self.env.pop("TONARI_SYNTAX_HIGHLIGHT", None)
        fd = self.terminal_session(editing=True)
        os.write(fd, b"""bind -x '"\\C-g":freshword(){ :; }'; history -s 'echo VERYLONG'\r""")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"echo ")
        both = b"\x1b[0;32mecho\x1b[39;24m \x1b[2mVERYLONG"
        self.read_until(fd, both)
        os.write(fd, b"\x03")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"freshword ")
        self.read_until(fd, b"\x1b[0;31mfreshword")
        os.write(fd, b"\x07")
        self.read_until(fd, b"\x1b[0;32mfreshword")

    def test_syntax_multiline_quotes_heredoc_and_comment_boundaries(self):
        self.env.pop("TONARI_SYNTAX_HIGHLIGHT", None)
        fd = self.terminal_session(editing=True)
        for source, colored in [
            (b"""echo "$(printf %s case x in "$HOME")" """, b"\x1b[0;36m$HOME"),
            (b"""echo "$(printf %s case "$HOME")" """, b"\x1b[0;36m$HOME"),
            (b"""cat <<'OUT' "$(cat <<'IN'\nOUT\nIN\n)"\n$body\nOUT\nprintf '%s' "$HOME" """, b"\x1b[0;36m$HOME"),
            (b"(true)#comment", b"\x1b[0;90m#comment"),
            (b": \\\n#comment", b"\x1b[0;90m#comment"),
            (b"echo $((4 << 1))\nprintf '%s' \"$HOME\"", b"\x1b[0;36m$HOME"),
            (b"cat <<-'TAG'\n\t$body\n\tTAG\nprintf '%s' \"${HOME}\"", b"\x1b[0;36m${HOME}"),
        ]:
            os.write(fd, b"\x1b[200~" + source + b"\x1b[201~")
            image = self.read_until(fd, colored)
            self.assertNotIn(b"\x1b[0;36m$body", image)
            os.write(fd, b"\x03")
            self.read_until(fd, b"\x1b[?2004h")

    def test_alt_enter_read_data_and_vi_insertion(self):
        self.env.pop("TONARI_SYNTAX_HIGHLIGHT", None)
        fd = self.terminal_session(editing=True)
        os.write(fd, b"IFS= read -erp 'data> ' answer; printf %s \"$answer\" >answer\r")
        self.read_until(fd, b"\x1b[Jdata> ")
        os.write(fd, b"one\x1b\rtwo\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "answer").read_bytes(), b"onetwo")
        os.write(fd, b"set -o vi\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"echo one >a\x1b[27;3;13~echo two >b")
        self.read_until(fd, b"two")
        self.assertFalse((self.cwd / "a").exists())
        os.write(fd, b"\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual(((self.cwd / "a").read_text(), (self.cwd / "b").read_text()), ("one\n", "two\n"))

    def test_first_tab_page_is_visible_before_a_job_notification(self):
        fd = self.terminal_session(editing=True)
        os.mkfifo(self.cwd / "finish-job")
        os.write(fd, b"set -bm; complete -W 'stash status' pick; cat finish-job >/dev/null &\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick s\t")
        frame = self.read_until(fd, b"Tab select")
        self.assertNotIn(b"Done", frame)
        with (self.cwd / "finish-job").open("wb") as wake:
            wake.write(b"done")
        frame = self.read_until(fd, b"Tab select")
        self.assertIn(b"Done", frame)
        os.write(fd, b"\x1b[B")
        self.read_until(fd, b"> stash")

    def test_inline_noquote_requires_tab_for_shell_syntax(self):
        (self.cwd / "hello world").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b'''HISTIGNORE='*'; pick(){ printf '<%s>' "$@" >out; }\r''')
        self.read_until(fd, b"\x1b[?2004h")
        for source in [b"-f", b"-d -o default"]:
            os.write(fd, b"complete -o noquote " + source + b" pick\r")
            self.read_until(fd, b"\x1b[?2004h")
            os.write(fd, b"pick hel")
            self.read_until(fd, b"pick hel")
            time.sleep(.1)
            os.write(fd, b"\x1b[C\r")
            self.read_until(fd, b"\x1b[?2004h")
            self.assertEqual((self.cwd / "out").read_bytes(), b"<hel>")
            os.write(fd, b"pick hel\tX\r")
            self.read_until(fd, b"\x1b[?2004h")
            self.assertEqual((self.cwd / "out").read_bytes(), b"<hello><world><X>")
        (self.cwd / "event@nosuchname").touch()
        os.write(fd, b"histchars='@^#'; set -H; complete -o noquote -f pick\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick eve")
        self.read_until(fd, b"pick eve")
        time.sleep(.1)
        os.write(fd, b"\x1b[C\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "out").read_bytes(), b"<eve>")

    def test_command_lookup_completes_each_name_operand(self):
        bindir = self.cwd / "bin"
        bindir.mkdir()
        exe = bindir / "zztool"
        exe.touch(mode=0o755)
        (self.cwd / "zzwrongfile").touch()
        self.env["PATH"] = str(bindir)
        fd = self.terminal_session(editing=True)
        for option in [b"-v echo", b"-V -- echo"]:
            os.write(fd, b"command " + option + b" zz")
            self.read_until(fd, b"\x1b[2mtool\x1b[0m")
            os.write(fd, b"\t >out\r")
            self.read_until(fd, b"\x1b[?2004h")
            self.assertIn(str(exe), (self.cwd / "out").read_text())

    def test_completion_keeps_unicode_spaces_in_the_filename(self):
        names = ["今日　天気", "天井"]
        for name in names:
            (self.cwd / name).touch()
        self.env["HISTFILE"] = "/dev/null"
        for shell in self.shells_for(5):
            for select_key in ([b"\t", b"\x1b[C"] if shell == TONARI else [b"\t"]):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, "printf %s 今日　天".encode())
                if select_key != b"\t":
                    self.read_until(fd, b"\x1b[2m" + "気".encode())
                os.write(fd, select_key + b" >actual\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "actual").read_text(), names[0])

    def test_inline_completion_without_history(self):
        for name in ["Pictures", "Projects", "Photo Archive"]:
            (self.cwd / name).mkdir()
        (self.cwd / "Printfile").touch()
        fd = self.terminal_session(editing=True)
        def send(packet, marker):
            os.write(fd, packet)
            return self.read_until(fd, marker)
        def hint(packet, suffix):
            return send(packet, b"\x1b[2m" + suffix + b"\x1b[0m")
        hint(b"cd Pr", b"ojects/")
        hint(b"\x7fi", b"ctures/")
        send(b"\x1b[C\r", b"\x1b[?2004h")
        send(b"pwd > ../chosen\r", b"\x1b[?2004h")
        self.assertEqual(Path((self.cwd / "chosen").read_text().strip()).resolve(),
                         (self.cwd / "Pictures").resolve())
        send(b"cd ..\r", b"\x1b[?2004h")
        hint(b"printf %s Pri", b"ntfile")
        send(b" >bare\r", b"\x1b[?2004h")
        self.assertEqual((self.cwd / "bare").read_bytes(), b"Pri")
        hint(b"printf %s ./Pho", b"to\\ Archive/")
        send(b"\x1bf >path\r", b"\x1b[?2004h")
        self.assertEqual((self.cwd / "path").read_bytes(), b"./Photo Archive/")

    def test_inline_completion_commands_and_literal_arguments(self):
        bindir = self.cwd / "bin"
        bindir.mkdir()
        self.env["PATH"] = str(bindir)
        (bindir / "qraft-aaa").touch()
        for name in ["qraft-beta", "qraft-alpha"]:
            (bindir / name).touch(mode=0o755)
        (self.cwd / "proof $(bad) 'quoted'").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"qraf")
        self.read_until(fd, b"\x1b[2mt-alpha\x1b[0m")
        os.write(fd, b'\x15probe(){ printf %s "$1" >result; }; '
                     b"cb(){ echo called >callback; COMPREPLY=(choice); }; complete -o default -F cb probe\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"probe proo")
        self.read_until(fd, b"probe proo")
        time.sleep(.08)
        os.write(fd, b"\x1b[C\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_text(), "proo")
        self.assertFalse((self.cwd / "callback").exists())
        os.write(fd,b"complete -r probe\r")
        self.read_until(fd,b"\x1b[?2004h")
        os.write(fd,b"probe proo")
        self.read_until(fd, b"\x1b[2mf")
        os.write(fd, b"\x1b[C\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_text(), "proof $(bad) 'quoted'")
        self.assertFalse((self.cwd / "callback").exists())

    def test_inline_completion_honors_callback_candidate_ownership(self):
        (self.cwd / "status.txt").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"pick(){ printf %s \"$1\" >result; }; "
                     b"choices(){ echo ran >>calls; COMPREPLY=(status); }; complete -F choices pick\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick sta")
        self.read_until(fd, b"pick sta")
        time.sleep(.1)
        os.write(fd, b"\x1b[C\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_text(), "sta")
        self.assertFalse((self.cwd / "calls").exists())
        os.write(fd, b"pick sta\t\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_text(), "status")
        self.assertEqual((self.cwd / "calls").read_text(), "ran\n")

    def test_inline_completion_yields_to_history_and_read_input(self):
        (self.cwd / "Projects").mkdir()
        fd = self.terminal_session(editing=True)
        (self.cwd / "Private").mkdir()
        os.write(fd, b"history -s 'cd Private'; history -s 'proof-private'\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"cd Pr")
        self.read_until(fd, b"\x1b[2mivate\x1b[0m")
        os.write(fd, b'\x15read -e -i proof -p INPUT: answer; printf %s "$answer" >result\r')
        self.read_until(fd, b"INPUT:proof")
        os.write(fd, b"\x1b[C\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_bytes(), b"proof")

    def test_inline_completion_uses_static_words_and_preserves_history_markers(self):
        self.env["INPUTRC"] = "/dev/null"
        fd = self.terminal_session(editing=True)
        os.write(fd, b"complete -o nosort -W '--violet --viridian' pick; "
                     b"histchars='@^#'; set -H\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"pick --vi")
        self.read_until(fd, b"\x1b[2molet\x1b[0m")
        for prefix in [b"mark", b'"mark']:
            (self.cwd / "mark@noevent").touch()
            os.write(fd, b"\x15printf %s " + prefix)
            self.read_until(fd, b"noevent")
            os.write(fd, b"\x1b[C >value\r")
            self.read_until(fd, b"\x1b[?2004h")
            self.assertEqual((self.cwd / "value").read_bytes(), b"mark@noevent")
            (self.cwd / "value").unlink()

    def test_inline_completion_accept_before_queued_enter(self):
        (self.cwd / "zebrazz").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"echo z")
        self.read_until(fd, b"\x1b[2mebrazz\x1b[0m")
        os.write(fd, b"e\x1b[C\r")
        self.read_until(fd, b"zebrazz\r\n")

    def test_inline_completion_notification_and_split_accept(self):
        (self.cwd / "thing_old").touch()
        pid, fd = self.terminal_session(editing=True, with_pid=True)
        os.write(fd, b"bind 'set keyseq-timeout 4000'; set -bm; "
                     b"trap '/bin/mv thing_old thing_new; echo changed' USR1; /bin/sleep 0.4 &\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"printf %s thing")
        self.read_until(fd, b"\x1b[2m_old\x1b[0m")
        frame = self.read_until(fd, b"Done").split(b"Done", 1)[1]
        if b"\x1b[2m_old" not in frame:
            self.read_until(fd, b"\x1b[2m_old")
        os.write(fd, b"\x1b[")
        time.sleep(0.025)
        os.kill(pid, signal.SIGUSR1)
        self.read_until(fd, PROMPT + b"printf %s thing")
        os.write(fd, b"C >result\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_bytes(), b"thing")

    def test_inline_completion_never_reads_dynamic_locale(self):
        (self.cwd / "unseen-file").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"unset LC_ALL; declare -n LC_CTYPE=RANDOM; RANDOM=42; "
                     b"expected=$RANDOM; RANDOM=42\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b": unseen")
        # The preceding read may already include the prompt on an incremental redraw.
        self.read_until(fd, b": unseen")
        # Give the idle lookup time to inspect the prefix before the next key.
        time.sleep(0.12)
        os.write(fd, b'\x15[[ $RANDOM == "$expected" ]] && echo yes >same\r')
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "same").read_bytes(), b"yes\n")

    def test_inline_completion_everyday_operands(self):
        (self.cwd / "readme.txt").touch()
        bin_dir = self.cwd / "bin"
        bin_dir.mkdir()
        (bin_dir / "qraft-alpha").touch(mode=0o755)
        self.env.update(PATH=str(bin_dir), TNR_VALUE="expected")
        fd = self.terminal_session(editing=True)
        def check(prefix, suffix, tail, expected):
            os.write(fd, prefix)
            self.read_until(fd, b"\x1b[2m" + suffix + b"\x1b[0m")
            os.write(fd, b"\x1b[C" + tail + b"\r")
            self.read_until(fd, b"\x1b[?2004h")
            result = self.cwd / "result"
            self.assertEqual(result.read_text(), expected)
            result.unlink()
        check(b'printf %s "${TNR_V', b'ALUE}"', b" >result", "expected")
        os.write(fd, b"complete -o default -W 'blue bronze' pick; "
                     b"pick(){ printf %s \"$1\" >result; }; alias qQ:qq='echo yes >result'\r")
        self.read_until(fd, b"\x1b[?2004h")
        check(b"pick rea", b"dme.txt", b"", "readme.txt")
        check(b"qQ", b":qq", b"", "yes\n")
        for prefix in [b"cd > rea", b"cd >rea"]:
            os.write(fd, prefix)
            self.read_until(fd, b"\x1b[2mdme.txt\x1b[0m")
            os.write(fd, b"\x15")
        for key, option in [(b"\x1b[C", b""), (b"\t", b"-- ")]:
            os.write(fd, b"command " + option + b"qraf")
            self.read_until(fd, b"\x1b[2mt-alpha\x1b[0m")
            os.write(fd, key + b"\x01printf '%s|' \x05 >result\r")
            self.read_until(fd, b"\x1b[?2004h")
            self.assertEqual((self.cwd / "result").read_bytes(), b"command|" + (b"--|" if option else b"") + b"qraft-alpha|")
            (self.cwd / "result").unlink()

    def test_separated_redirect_tab_owns_the_filename(self):
        (self.cwd / "record-out").touch()
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"printf checked > rec\t; echo done''OK\r")
                self.read_until(fd, b"doneOK\r\n")
                self.assertEqual((self.cwd / "record-out").read_bytes(), b"checked")
                (self.cwd / "record-out").write_bytes(b"")

    def test_inline_completion_wordbreaks_aliases_and_shell_context(self):
        fd = self.terminal_session(editing=True)
        (self.cwd / "thingold").touch()
        os.write(fd, b"complete -d -o default pick; complete -W 'blue bronze' color; "
                     b"shopt -s progcomp_alias; alias q=color\r")
        self.read_until(fd, b"\x1b[?2004h")
        for prefix, suffix in [(b"pick thing", b"old"), (b"pick --flag=thi", b"ngold"), (b"q --flag=blu", b"e"),
                               (b"printf hi >& thi", b"ngold"), (b"printf hi >&thi", b"ngold")]:
            os.write(fd, prefix)
            self.read_until(fd, b"\x1b[2m" + suffix + b"\x1b[0m")
            os.write(fd, b"\x15")

    def test_inline_completion_prefers_older_usable_history(self):
        (self.cwd / "item-good").touch()
        (self.cwd / "item-aaa").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"history -s 'cat item-good'; history -s 'cat item-old'\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"cat item-")
        self.read_until(fd, b"\x1b[2mgood\x1b[0m")
        os.write(fd, b"\x1b[C\x01printf '%s|' \x05 >result\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_bytes(), b"cat|item-good|")

    def test_navigation_reopens_history_and_moves_in_a_multiline_draft(self):
        self.env["INPUTRC"] = "/dev/null"
        first = self.terminal_session(editing=True)
        os.write(first, b"echo persisted >>called\r")
        self.read_until(first, b"\x1b[?2004h")
        second = self.terminal_session(editing=True)
        os.write(second, b"\x1b[A\r")
        self.read_until(second, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "called").read_text(), "persisted\npersisted\n")
        os.write(second, b"\x1b[200~a=foo\nb=bar\x1b[201~\x1b[AX\x1b[BY\r")
        self.read_until(second, b"\x1b[?2004h")
        os.write(second, b'printf "%s|%s" "$a" "$b" >vars\r')
        self.read_until(second, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "vars").read_text(), "fooX|barY")

    def test_inline_completion_skips_obsolete_history_operands(self):
        (self.cwd / "vault-good").mkdir()
        (self.cwd / "item-good").write_text("found")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"history -s 'cd vault-gone'; history -s 'cat item-gone'; "
                     b"history -s 'echo words-gone'\r")
        self.read_until(fd, b"\x1b[?2004h")
        for prefix, suffix in [(b"cd vault", b"-good/"), (b"cat item", b"-good"),
                               (b"echo words", b"-gone")]:
            os.write(fd, prefix)
            self.read_until(fd, b"\x1b[2m" + suffix + b"\x1b[0m")
            os.write(fd, b"\x15")
        os.write(fd, b"qzx-missing-utility important\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"qzx-missing\x1b[C\x01printf '%s|' \x05 >result\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_bytes(), b"qzx-missing|")

    def test_glob_uses_current_shell_locale_and_invalidates_sort_order(self):
        files = self.cwd / "names"
        files.mkdir()
        for i in range(512):
            (files / f"{['a', 'Z', 'Å', 'é', '雪', '🌱'][i % 6]}{i:03}").touch()
        code = r'''LC_ALL=C
printf '%s\0' names/*; printf 'END\0'
f() { local LC_ALL=en_US.UTF-8; printf '%s\0' names/*; }
f; printf 'END\0'; printf '%s\0' names/*'''
        ref = self.command(BASH, code)
        self.assertEqual(ref.returncode, 0, ref.stderr)
        a, b, c = ref.stdout.split(b"END\0")
        self.assertEqual(a, c)
        result = self.command(TONARI, code)
        self.assertEqual((result.returncode, result.stderr), (0, b""))
        if sys.platform.startswith("linux"):
            byte_order = b"".join(name + b"\0" for name in sorted(
                os.fsencode(p.relative_to(self.cwd)) for p in files.iterdir()))
            self.assertEqual(result.stdout, b"END\0".join([byte_order] * 3))
        else:
            self.assertNotEqual(a, b)
            self.assertEqual(result.stdout, ref.stdout)

    def test_large_globs_match_reference_order_after_directory_changes(self):
        directory = self.cwd / "files"
        directory.mkdir()
        names = [f"{['Z', 'å', '雪', 'é', 'a', '🌱'][i % 6]}-{i:05}.txt" for i in range(4241)]
        random.Random(971).shuffle(names)
        for name in names:
            (directory / name).touch()
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        source = r'printf "%s\0" files/*.txt; : > files/new.txt; printf "%s\0" files/*.txt'
        reference = self.command(BASH, source)
        self.assertEqual(reference.returncode, 0, reference.stderr)
        self.assertEqual(reference.stdout.count(b"\0"), len(names) * 2 + 1)
        (directory / "new.txt").unlink()
        result = self.command(TONARI, source)
        self.assertEqual((result.returncode, result.stderr), (0, b""))
        self.assertEqual(result.stdout, reference.stdout)

    def test_large_journal_tail_and_deferred_search(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        row = b"1\t1\t0\t/tmp\t"
        oldest = b"echo oldest > found-old"
        newest = b"echo newest > found-new"
        journal.write_bytes(row + oldest + b"\n" + row + b"echo oldest\xff > wrong\n"
                            + (row + "echo padding 雪\n".encode()) * 8000
                            + row + newest + b"\n" + row + b"unfinished")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"echo new")
        self.read_until(fd, b"\x1b[2mest > found-new")
        os.write(fd, b"\x1b[C\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "found-new").read_bytes(), b"newest\n")
        # Fall back across the tail boundary, retaining the last successful
        # search when a subsequent refinement in the same packet fails.
        os.write(fd, b"\x12oldestX\r")
        self.read_until(fd, PROMPT + oldest)
        self.assertFalse((self.cwd / "found-old").exists())
        os.write(fd, b"\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "found-old").read_bytes(), b"oldest\n")
        # A replacement file has a different inode and its prefix may be UTF-8.
        replacement = journal.with_suffix(".new")
        replacement.write_bytes((row + b"padding\n") * 8000 + row + "echo 雪 > latest\n".encode())
        replacement.replace(journal)
        os.write(fd, "echo 雪".encode())
        self.read_until(fd, b"\x1b[2m > latest")
        os.write(fd, b"\x1b[C\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "latest").read_text(), "雪\n")

    def test_escaped_journal_search_and_suggestions(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        row = b"1\t1\t0\t/tmp\t"
        target = rb"\n" + "雪".encode()
        stored = b"\\" + target
        journal.write_bytes(
            row + b"echo first " + stored + b"\n"
            + row + b"echo second " + stored + b"\n"
            # Backslash followed by a newline has the same raw suffix.
            + row + b"echo wrong " + b"\\" + stored + b"\n"
            + row + b"invalid\\q " + stored + b"\n"
            + b"1\t1\t0\t/" + stored + b"\techo wrong directory\n"
            + row + rb"multi\nline-END" + b"\n"
            + row + b"literal\ttab-END\n" + row + rb"escaped\ttab-END" + b"\n"
            + row + b"literal\rcr-END\n" + row + rb"escaped\rcr-END" + b"\n"
            + (row + b"padding\n") * 9000)
        fd = self.terminal_session(editing=True)
        os.write(fd, b"\x12" + target)
        self.read_until(fd, b"': echo second " + target)
        os.write(fd, b"\x12")
        self.read_until(fd, b"': echo first " + target)
        for keys in (b"multi\x16\nline", b"literal\x16\ttab", b"escaped\x16\ttab",
                     b"literal\x16\rcr", b"escaped\x16\rcr"):
            with self.subTest(keys=keys):
                fd = self.terminal_session(editing=True)
                os.write(fd, keys)
                self.read_until(fd, b"\x1b[2m-END\x1b[0m")
        # One record exceeds a reverse-scan block. The streaming fallback
        # must still select the same older escaped command.
        with journal.open("ab") as output:
            output.write(row + b"x" * (160 * 1024) + b"\n" + (row + b"pad\n") * 2000)
        fd = self.terminal_session(editing=True)
        os.write(fd, b"\x12" + target)
        self.read_until(fd, b"': echo second " + target)

    def edited_prompt_after(self, fd, output):
        data = self.read_until(fd, output)
        if b"\x1b[?2004h" not in data.partition(output)[2]:
            self.read_until(fd, b"\x1b[?2004h")

    def test_last_arg_repeats_and_preserves_quoting(self):
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                self.check_last_arg(shell)

    def check_last_arg(self, shell):
        fd = self.terminal_session(editing=True, shell=shell)
        seed = ["cmd escaped\\ space", "cmd '東京 の🌱.txt'", "cmd $(printf nested)"]
        setup = "show(){ printf '<%s>\\n' \"$@\"; }; " + "; ".join(
            "history -s " + shlex.quote(line) for line in seed)
        os.write(fd, (setup + "; echo rea''dy\r").encode())
        self.edited_prompt_after(fd, b"ready\r\n")
        os.write(fd, b"show zz\x02\x02\x1b.\x1b.zz\r")
        self.edited_prompt_after(fd, "<東京 の🌱.txtzzzz>\r\n".encode())
        os.write(fd, b"history -s 'cmd escaped\\ space'; echo rea''dy\r")
        self.edited_prompt_after(fd, b"ready\r\n")
        os.write(fd, b"show \x1b_\r")
        self.edited_prompt_after(fd, b"<escaped space>\r\n")
        os.write(fd, b"history -s 'cmd $(printf nested)'; echo rea''dy\r")
        self.edited_prompt_after(fd, b"ready\r\n")
        os.write(fd, b"show \x1b.\r")
        self.edited_prompt_after(fd, b"<nested>\r\n")

    def test_undo_paste_delete_and_last_arg_against_bash(self):
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                self.check_undo_line(shell)

    def check_undo_line(self, shell):
        fd = self.terminal_session(editing=True, shell=shell)
        os.write(fd, b"show(){ printf '<%s>\\n' \"$1\"; }; history -s 'cmd alpha'; echo rea''dy\r")
        self.edited_prompt_after(fd, b"ready\r\n")
        os.write(fd, b"show \x1b.\x1fplain\r")
        self.edited_prompt_after(fd, b"<plain>\r\n")
        os.write(fd, b"show AB\x02\x1b[200~" + "日本🌱\nline".encode() + b"\x1b[201~\x1fX\r")
        self.edited_prompt_after(fd, b"<AXB>\r\n")
        os.write(fd, b"show final\x7f\x18\x15\r")
        self.edited_prompt_after(fd, b"<final>\r\n")

    def test_undo_suggestion_and_completion(self):
        (self.cwd / "only-file").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"show(){ printf '<%s>\\n' \"$1\"; }; history -s 'show historical'; echo rea''dy\r")
        self.edited_prompt_after(fd, b"ready\r\n")
        for accept in (b"\x1b[C", b"\x1bf"):
            os.write(fd, b"show hist")
            self.read_until(fd, b"\x1b[2morical")
            os.write(fd, accept + b"\x1fX\r")
            self.edited_prompt_after(fd, b"<histX>\r\n")
            os.write(fd, b"history -s 'show historical'; echo rea''dy\r")
            self.edited_prompt_after(fd, b"ready\r\n")
        os.write(fd, b"show ./only-\t\x1fX\r")
        self.edited_prompt_after(fd, b"<./only-X>\r\n")

    def test_undo_key_binding_and_line_scope(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"""bind '"\\C-]":undo'; bind '"\\C-o":insert-last-argument'; history -s 'cmd bound'; echo rea''dy\r""")
        self.edited_prompt_after(fd, b"ready\r\n")
        os.write(fd, b"v=\x0f\x1dOK\r")
        os.write(fd, b'\x1fprintf "<%s>\\n" "$v"\r')
        self.edited_prompt_after(fd, b"<OK>\r\n")
        os.write(fd, b"read -e -i seed -p 'VALUE> ' v; printf '<%s>\\n' \"$v\"\r")
        self.read_until(fd, b"VALUE> seed")
        os.write(fd, b"abc\x1f\r")
        self.edited_prompt_after(fd, b"<seed>\r\n")

    def test_history_descriptor_word_boundaries(self):
        self.compare("""history -s 'cmd 2>&31-suffix <&-tail >&3-- >& 1'
history -p '!!:1' '!!:2' '!!:3' '!!:4' '!!:5' '!!:6' '!!:7' '!!:8'""",
                     0, b"2>&31-\nsuffix\n<&-\ntail\n>&3-\n-\n>&\n1\n", minimum=5)

    def test_last_arg_lexical_boundaries(self):
        cases = [("cmd foo # trailing note", "foo"), ("cmd 2>&1", "2>&1"),
                 ("cmd 2>&31-suffix", "suffix"), ("cmd <&-tail", "tail"),
                 ("cmd >&3--", "-"), ("cmd >& 1", "1"),
                 ("cmd file\\ ", "file\\ "), ("cmd foo　bar", "foo　bar"),
                 ("cat <<EOF\nhello there\nEOF", "EOF"),
                 ("cmd $(touch YANK_EXECUTED)", "$(touch YANK_EXECUTED)")]
        capture = """rec(){ printf '%s' "$READLINE_LINE" >captured; echo saved''OK; }; bind -x '"\\C-]":rec'; """
        for shell in self.shells_for(5):
            for line, want in cases + ([("cmd $((1 + 3))", "$((1 + 3))")] if shell == TONARI else []):
                with self.subTest(shell=shell, line=line):
                    fd = self.terminal_session(editing=True, shell=shell)
                    # Keep multiline fixture data in one terminal submission.
                    quoted = "$'" + line.replace("\\", "\\\\").replace("'", "\\'").replace("\n", "\\n") + "'"
                    os.write(fd, (capture + "history -s " + quoted + "; echo rea''dy\r").encode())
                    self.edited_prompt_after(fd, b"ready\r\n")
                    os.write(fd, b"\x1b.\x1d")
                    self.read_until(fd, b"savedOK\r\n")
                    self.assertEqual((self.cwd / "captured").read_text(), want)
                    self.assertFalse((self.cwd / "YANK_EXECUTED").exists())

    def test_undo_overwrite_cut_picker_and_cursor(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"show(){ printf '<%s>\\n' \"$1\"; }; echo rea''dy\r")
        self.edited_prompt_after(fd, b"ready\r\n")
        os.write(fd, "show 猫🌱".encode() + b"\x02\x1b[2~" + "海".encode() + b"\x1f\x1b[2~X\r")
        self.edited_prompt_after(fd, "<猫X🌱>\r\n".encode())
        os.write(fd, b"show firstmore\x02\x02\x02\x02\x0b\x1fZ\r")
        self.edited_prompt_after(fd, b"<firstZmore>\r\n")
        for name in ("pick-one", "pick-two"):
            (self.cwd / name).touch()
        os.write(fd, b"show ./pick-\t\x13")
        self.read_until(fd, b"pick-two")
        os.write(fd, b"two\r")
        self.read_until(fd, b"show ./pick-two")
        os.write(fd, b"\x1fX\r")
        self.read_until(fd, b"<./pick-X>\r\n")

    def test_navigation_prefix_arrows_and_bash_bindings(self):
        for shell in self.shells_for():
            with self.subTest(shell=shell):
                self.check_prefix_history(shell, shell == BASH)

    def check_prefix_history(self, shell, reference):
        fd = self.terminal_session(editing=True, shell=shell)
        setup = (b"""bind '"\\e[A":history-search-backward'; bind '"\\e[B":history-search-forward'; """
                 if reference else b"")
        os.write(fd, setup + b"history -s v=pickFIRST; history -s v=other; history -s v=pickLAST; echo rea''dy\r")
        self.read_until(fd, b"ready\r\n")
        os.write(fd, b"v=pick\x1b[A\x1b[A\x1b[B\r")
        os.write(fd, b'printf "<%s>\\n" "$v"\r')
        self.read_until(fd, b"<pickLAST>\r\n")
        os.write(fd, b"v=pick\x1b[A\x1b[A\x1b[A\r")
        os.write(fd, b'printf "<%s>\\n" "$v"\r')
        self.read_until(fd, b"<pickFIRST>\r\n")

    def test_vi_counted_prefix_navigation(self):
        for shell in self.shells_for():
            for motion, expected in [(b"K", b"C"), (b"2K", b"B"), (b"10K", b"A"), (b"3K2J", b"C")]:
                with self.subTest(shell=shell, motion=motion):
                    fd = self.terminal_session(editing=True, shell=shell)
                    os.write(fd, b"""set -o vi; bind -m vi-command '"K":history-search-backward'; """
                                 b"""bind -m vi-command '"J":history-search-forward'; """
                                 b"history -s v=prefixA; history -s v=prefixB; history -s v=prefixC; "
                                 b"history -s v=other; history -s v=prefixC; echo rea''dy\r")
                    self.read_until(fd, b"ready\r\n")
                    os.write(fd, b"v=prefixX\x1b" + motion + b"\r")
                    os.write(fd, b"""echo '<value>'"$v"'</value>'\r""")
                    self.read_until(fd, b"<value>prefix" + expected + b"</value>\r\n")

    def test_navigation_prefix_restores_draft_and_cursor(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, "history -s v=東京古; history -s v=東京新; history -s v=other; echo rea''dy\r".encode())
        self.read_until(fd, b"ready\r\n")
        os.write(fd, "v=東京🌱".encode() + b"\x02\x1b[A\x1b[A\x1b[B\x1b[Bz\r")
        os.write(fd, b'printf "<%s>\\n" "$v"\r')
        self.read_until(fd, "<東京z🌱>\r\n".encode())
        # A changed recalled line starts a new prefix; a failed lookup keeps the draft.
        os.write(fd, "v=東京".encode() + b"\x1b[A\x05x\x1b[A\r")
        os.write(fd, b'printf "<%s>\\n" "$v"\r')
        self.read_until(fd, "<東京z🌱x>\r\n".encode())
        # Rebinding the arrow to chronological navigation takes precedence.
        os.write(fd, b"""bind '"\\e[A":previous-history'; history -s v=chronological; echo rea''dy\r""")
        self.read_until(fd, b"ready\r\n")
        os.write(fd, b"v=unrelated\x1b[A\r")
        os.write(fd, b'printf "<%s>\\n" "$v"\r')
        self.read_until(fd, b"<chronological>\r\n")

    def test_navigation_vi_and_split_escape_sequences(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"set -o vi; history -s v=VIold; history -s v=unrelated; echo rea''dy\r")
        self.read_until(fd, b"ready\r\n")
        os.write(fd, b"v=VI\x1b[")
        time.sleep(.01)
        os.write(fd, b"A\r")
        os.write(fd, b'printf "<%s>\\n" "$v"\r')
        self.read_until(fd, b"<VIold>\r\n")
        # A suffix on a custom binding must get a chance to resolve after the arrow.
        os.write(fd, b"""set -o emacs; bind '"\\e[Af":"v=longer"'; echo key''map\r""")
        self.read_until(fd, b"keymap\r\n")
        os.write(fd, b"\x1b[Af\r")
        os.write(fd, b'printf "<%s>\\n" "$v"\r')
        self.read_until(fd, b"<longer>\r\n")

    def test_navigation_keeps_recalled_command_intact(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"history -s 'echo navfirst second third'; history -s 'echo navfirst'; "
                     b"history -s 'echo unrelated'; echo rea''dy\r")
        self.read_until(fd, b"ready\r\n")
        os.write(fd, b"echo nav\x1b[A")
        self.read_until(fd, b"echo navfirst")
        os.write(fd, b"\x1bf\r")
        self.read_until(fd, b"navfirst\r\n")

    def test_navigation_directory_history(self):
        first = "東京 $(touch BAD)"
        for name in (first, "two", "three", "four"):
            (self.cwd / name).mkdir()
        (self.cwd / "logical").symlink_to(self.cwd / "two", target_is_directory=True)
        left, right = b"\x1b[1;3D", b"\x1b[1;3C"
        fd = self.terminal_session(editing=True)
        os.write(fd, ("cd '" + first + "'; pushd ../logical >/dev/null; cd ../three; "
                      "PROMPT_COMMAND='printf \"%s\\n\" \"$PWD\" >> \"$HOME/hooks\"'; PS1='[\\W]> '\r").encode())
        self.read_until(fd, b"[three]> ")
        os.write(fd, left)
        self.read_until(fd, b"[logical]> ")
        os.write(fd, b"\x1bb")
        self.read_until(fd, ("[" + first + "]> ").encode())
        os.write(fd, right)
        self.read_until(fd, b"[logical]> ")
        os.write(fd, b'printf "%s\\n%s" "$PWD" "$OLDPWD" > "$HOME/state"\r')
        self.read_until(fd, b"\x1b[?2004h")
        pwd, old = (self.cwd / "state").read_text().splitlines()
        self.assertEqual((Path(pwd).name, Path(old).name), ("logical", first))
        # Failed cd and a subshell cd preserve the forward branch.
        os.write(fd, b"cd does-not-exist 2>/dev/null; (cd ../four)\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, right)
        self.read_until(fd, b"[three]> ")
        # Skip a deleted visit and discard the old forward branch after a new cd.
        (self.cwd / "logical").unlink()
        os.write(fd, left)
        self.read_until(fd, ("[" + first + "]> ").encode())
        os.write(fd, b"cd ../four\r")
        self.read_until(fd, b"[four]> ")
        os.write(fd, right + b'printf "<%s>\\n" "${PWD##*/}"\r')
        self.read_until(fd, b"<four>\r\n")
        self.assertFalse(list(self.cwd.rglob("BAD")))
        hooks = [Path(s).name for s in (self.cwd / "hooks").read_text().splitlines()]
        self.assertEqual(hooks[:8], ["three", "logical", first, "logical", "logical", "logical", "three", first])

    def test_navigation_directory_keys_inside_input(self):
        (self.cwd / "child").mkdir()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"cd child; PS2='MORE> '; PS1='[\\W]> '\r")
        self.read_until(fd, b"[child]> ")
        left, right = b"\x1b[1;3D", b"\x1b[1;3C"
        os.write(fd, b"printf aa >word" + left + b"my" + right + b"\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "child/myword").read_bytes(), b"aa")
        os.write(fd, b"read -ep 'VALUE> ' val; printf '<%s %s>\\n' \"$val\" \"${PWD##*/}\"\r")
        self.read_until(fd, b"VALUE> ")
        os.write(fd, left + b"sample\r")
        self.read_until(fd, b"<sample child>\r\n")
        os.write(fd, b"if true; then\r")
        self.read_until(fd, b"MORE> ")
        os.write(fd, left + b'printf "<%s>\\n" "${PWD##*/}"; fi\r')
        self.read_until(fd, b"<child>\r\n")

    def test_history_word_accept_and_bash_word_motion(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        lines = ["take '東京 の🌱' second", r"take path\ with\ spaces later",
                 "take $(printf 'x y') suffix", "take alpha|cat", "take 'two words' unfinished\""]
        journal.write_text("".join("1\t1\t0\t/tmp\t" + line.replace("\\", "\\\\") + "\n"
                                   for line in lines))
        fd = self.terminal_session(editing=True)
        os.write(fd, b'take(){ printf "%s" "$1" > result; };\r')
        self.read_until(fd, b"\x1b[?2004h")
        for prefix, rest, selected, value in [
            ("take '東", "京 の🌱'", "take '東京 の🌱'", "東京 の🌱"),
            ("take pa", r"th\ with\ spaces", r"take path\ with\ spaces", "path with spaces"),
            ("take $", "(printf 'x y')", "take $(printf 'x y')", "x"),
            ("take al", "pha|cat", "take alpha", "alpha"),
            ("take 'tw", "o words'", "take 'two words'", "two words"),
        ]:
            os.write(fd, prefix.encode())
            self.read_until(fd, b"\x1b[2m" + rest.encode())
            os.write(fd, b"\x1bf")
            self.read_until(fd, PROMPT + selected.encode() + b"\x1b[2m")
            os.write(fd, b"\r")
            self.read_until(fd, b"\x1b[?2004h")
            self.assertEqual((self.cwd / "result").read_text(), value)
        for shell in self.shells_for():
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"printf AA >motion; echo wit''nessOK\x01\x1bf\x1bfB\r")
                self.read_until(fd, b"witnessOK\r\n")
                self.assertEqual((self.cwd / "motion").read_bytes(), b"AAB")
                (self.cwd / "motion").unlink()

    def test_runtime_review_history_keeps_longer_command_with_tab(self):
        self.env["INPUTRC"] = "/dev/null"
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        journal.write_bytes(b"1\t1\t0\t/old\tprintf reached >flag;\t: pick token\n"
                            b"2\t123\t2\t0\t/new\t: pick token\n" * 2)
        fd = self.terminal_session(editing=True)
        os.write(fd, b"\x12pick token\t")
        self.read_until(fd, b"> : pick token")
        os.write(fd, b"\x1b[B")
        self.read_until(fd, b"> printf reached")
        os.write(fd, b"\r\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "flag").read_bytes(), b"reached")

    def test_replay_middle_insert_repaints_changed_prefix(self):
        self.env["TONARI_SYNTAX_HIGHLIGHT"] = "0"
        fd = self.terminal_session(editing=True)
        os.write(fd, b"""bind '"\\C-t":"\\t\\C-hAZ\\C-hB"'\r""")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"zzzzfoo\x02\x02\x02\x14")
        self.read_until(fd, PROMPT + b"zzzABfoo")
        os.write(fd, b"\x01printf %s \x05 >replayed\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "replayed").read_bytes(), b"zzzABfoo")

    def test_middle_insert_redraw_and_argv(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        for shell in self.shells_for():
            with self.subTest(shell=shell):
                self.env["TONARI_SYNTAX_HIGHLIGHT"] = "0"
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"printf %s startend")
                self.read_until(fd, b"startend")
                os.write(fd, b"\x02" * 3 + b"XY")
                if shell == TONARI:
                    self.read_until(fd, b"XYend\x1b[3D")
                os.write(fd, "桜".encode() + b"\x05 >middle; echo wit''nessOK\r")
                self.read_until(fd, b"witnessOK\r\n")
                self.assertEqual((self.cwd / "middle").read_text(), "startXY桜end")
                (self.cwd / "middle").unlink()

    def test_middle_shift_cells_and_argv(self):
        for shell in self.shells_for():
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"printf %s startend")
                self.read_until(fd, b"startend")
                os.write(fd, b"\x02" * 3 + b"X")
                if shell == TONARI:
                    self.read_until(fd, b"\x1b[@X")
                os.write(fd, b"\x7f")
                if shell == TONARI:
                    self.read_until(fd, b"\x08\x1b[P")
                os.write(fd, b"\x04")
                if shell == TONARI:
                    self.read_until(fd, b"\x1b[P")
                os.write(fd, b"Y\x05 >shifted; echo wit''nessOK\r")
                self.read_until(fd, b"witnessOK\r\n")
                self.assertEqual((self.cwd / "shifted").read_bytes(), b"startYnd")
                (self.cwd / "shifted").unlink()

    def test_middle_quoted_suffix_repaints_color(self):
        self.env.pop("TONARI_SYNTAX_HIGHLIGHT")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"printf %s 'startend'")
        self.read_until(fd, b"startend")
        os.write(fd, b"\x02" * 4 + b"X")
        frame = self.read_until(fd, b"\x1b[0;33mXend'")
        self.assertNotIn(b"\x1b[@", frame)
        os.write(fd, b"\x7f\x05 >quoted; echo wit''nessOK\r")
        self.read_until(fd, b"witnessOK\r\n")
        self.assertEqual((self.cwd / "quoted").read_bytes(), b"startend")

    def test_history_resume_uncached_prefix_across_long_record(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        row = b"1\t9\t0\t/tmp\t"
        journal.write_bytes(row + b"printf %s pick-older >chosen\n"
                            + row + b": " + b"x" * 150000 + b"\n"
                            + b"".join(row + f": pick-{i}\n".encode() for i in range(8)))
        fd = self.terminal_session(editing=True)
        os.write(fd, b"\x12pick-")
        self.read_until(fd, b"': : pick-7")
        with journal.open("ab") as output:
            output.write(row + b": changed\n")
        os.write(fd, b"\t")
        self.read_until(fd, b"pick-0")
        os.write(fd, b"\x1b[B" * 8)
        self.read_until(fd, b"> printf %s pick-older")
        os.write(fd, b"\r\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "chosen").read_bytes(), b"pick-older")

    def test_history_page_refine_then_broaden(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        journal.write_text("".join(
            f"1\t4\t0\t/tmp\tprintf %s pick-{n:02} >selected\n"
            for n in reversed(range(18))))
        fd = self.terminal_session(editing=True)
        os.write(fd, b"\x12pick-\t")
        self.read_until(fd, b"pick-07 >selected")
        os.write(fd, b"\x1b[B")
        frame = self.read_until(fd, b"> printf %s pick-01 >selected")
        self.assertNotIn(b"pick-07", frame)
        os.write(fd, b"1")
        self.read_until(fd, b"pick-17 >selected")
        os.write(fd, b"9")
        self.read_until(fd, b"(no matches)")
        os.write(fd, b"\x7f\x7f")
        self.read_until(fd, b"pick-07 >selected")
        os.write(fd, b"\x1b[B" * 8)
        self.read_until(fd, b"> printf %s pick-08 >selected")
        os.write(fd, b"\x1b[A\r\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "selected").read_text(), "pick-07")

    def test_history_fragment_picker_select_cancel_and_paste(self):
        self.env["INPUTRC"] = "/dev/null"
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        def row(c):
            return "1\t4\t0\t/tmp\t" + c.replace("\\", "\\\\") + "\n"
        lines = [f"printf %s '東京🌱 {n:02d}' > port15432" for n in range(13)]
        journal.write_text("".join(map(row, lines + [lines[-1], "printf unrelated-15432"]))
                           + "1\t4\t0\t/東京🌱/15432\tprintf metadata\n"
                           + "1\t4\t0\t/tmp\tunfinished 東京🌱 15432")
        fd = self.terminal_session(editing=True)
        os.write(fd, b"\x12\x1b[200~15432 " + "東京🌱".encode() + b"\x1b[201~\t")
        self.read_until(fd, ("> " + lines[-1]).encode())
        os.write(fd, b"\x1b[B" * 8 + b"\r")
        self.read_until(fd, PROMPT + lines[4].encode())
        self.assertFalse((self.cwd / "port15432").exists())
        os.write(fd, b"\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "port15432").read_text(), "東京🌱 04")
        os.write(fd, b"v=AC\x02\x12not found\t\r")
        self.read_until(fd, b"(no matches)")
        os.write(fd, b'\x07B\x05; printf %s "$v" > restored\r')
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "restored").read_text(), "ABC")
        os.write(fd, b"\x12port15432\t")
        self.read_until(fd, b"history> port15432")
        os.write(fd, b"\x1b")
        self.read_until(fd, PROMPT)

    def test_history_fragment_crosses_blocks_and_ignores_unfinished_rows(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        row = b"1\t2\t0\t/tmp\t"
        target = "printf '%s' '東京🌱 42' > selected".encode()
        journal.write_bytes(row + target + b"\n" + row + b"x" * 700000 + b"\n"
                            + row + b"invalid\\q " + target + b"\n"
                            + row + b"invalid-utf8-\xff " + target + b"\n"
                            + row + b"unfinished " + target)
        fd = self.terminal_session(editing=True)
        os.write(fd, b"\x12" + "42　東京🌱".encode() + b"\t")
        self.read_until(fd, b"> " + target)
        os.write(fd, b"\r\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "selected").read_text(), "東京🌱 42")

    def test_history_fragment_local_without_journal(self):
        self.env["INPUTRC"] = "/dev/null"
        self.env["HISTFILE"] = "/dev/null"
        fd = self.terminal_session(editing=True)
        line = b"printf abc >session-only"
        os.write(fd, line + b"\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"\x12session-only abc\t")
        self.read_until(fd, b"> " + line)
        os.write(fd, b"\x07")
        self.read_until(fd, PROMPT)
        self.assertFalse((self.cwd / ".local/state/tonari/history").exists())

    def test_reverse_search_refreshes_after_a_history_changing_trap(self):
        for handler, expected in [
            (b"history -s ': abcd-appended'", b": abcd-appended"),
            (b"history -c; history -s ': abcd-replaced'", b": abcd-replaced"),
            (b"history -c", b"savedDraft"),
        ]:
            with self.subTest(handler=handler):
                pid, fd = self.terminal_session(editing=True, with_pid=True)
                os.write(fd, b"""snap(){ printf 'DRAFT<%s>\\n' "$READLINE_LINE"; }; """
                         + b"""bind -x '"\\C-t":snap'; unset HISTFILE; change_history(){ """
                         + handler + b"; }; trap change_history USR1; history -c; "
                         + b"history -s ': abcd-original'; echo rea''dy\r")
                self.read_until(fd, b"ready\r\n\x1b[?2004h")
                os.write(fd, b"savedDraft\x12ab")
                self.read_until(fd, b"ab': : abcd-original")
                os.kill(pid, signal.SIGUSR1)
                # The selected line must settle even before the next key arrives.
                self.read_until(fd, b"ab': " + expected)
                os.write(fd, b"c\x05\x14")
                self.read_until(fd, b"DRAFT<" + expected + b">\r\n")

    def test_history_trap_rechecks_typed_prefixes_and_atomic_paste(self):
        cases = [
            (b"history -s ': unrelated'", b"ab", b"Z", b": ab-original"),
            (b"history -c; history -s ': ab-replaced'", b"ab", b"Z", b": ab-replaced"),
            (b"history -s ': abZ-new'", b"ab", b"Z", b": abZ-new"),
            (b"history -c", b"ab", b"Z", b"QQ"),
            (b"history -s ': ab-only'", b"", b"\x1b[200~abZ\x1b[201~", b"QQ"),
            (b"history -s ': abZ-only'; history -s ': ab-newer'", b"ab",
             b"\x1b[200~ZX\x1b[201~", b": ab-newer"),
        ]
        for handler, typed, tail, expected in cases:
            with self.subTest(handler=handler, typed=typed, tail=tail):
                pid, fd = self.terminal_session(editing=True, with_pid=True)
                os.write(fd, b"""snap(){ printf 'DRAFT<%s>\\n' "$READLINE_LINE"; }; """
                         + b"""bind -x '"\\C-t":snap'; unset HISTFILE; change_history(){ """
                         + handler + b"; echo chan''ged; }; trap change_history USR1; history -c; "
                         + b"history -s ': ab-original'; echo rea''dy\r")
                self.read_until(fd, b"ready\r\n\x1b[?2004h")
                os.write(fd, b"QQ\x12" + typed)
                if typed:
                    self.read_until(fd, b"ab': : ab-original")
                os.write(fd, tail)
                query = typed + tail.removeprefix(b"\x1b[200~").removesuffix(b"\x1b[201~")
                self.read_until(fd, query + b"': " + (b": ab-original" if typed else b"QQ"))
                os.kill(pid, signal.SIGUSR1)
                self.read_until(fd, b"changed\r\n\x1b[?2004h")
                os.write(fd, b"\x05\x14")
                self.read_until(fd, b"DRAFT<" + expected + b">\r\n")

    def test_writing_history_keeps_the_selected_search_result(self):
        pid, fd = self.terminal_session(editing=True, with_pid=True)
        os.write(fd, b"""snap(){ printf 'DRAFT<%s>\\n' "$READLINE_LINE"; }; """
                 + b"""bind -x '"\\C-t":snap'; unset HISTFILE; """
                 + b"trap 'history -w written; echo han''dled' USR1; history -c; "
                 + b"history -s ': abc-first'; history -s ': abc-second'; echo rea''dy\r")
        self.read_until(fd, b"ready\r\n\x1b[?2004h")
        os.write(fd, b"\x12abc")
        self.read_until(fd, b"abc': : abc-second")
        os.write(fd, b"\x12")
        self.read_until(fd, b"abc': : abc-first")
        os.kill(pid, signal.SIGUSR1)
        self.read_until(fd, b"handled\r\n\x1b[?2004h")
        os.write(fd, b"\x05\x14")
        self.read_until(fd, b"DRAFT<: abc-first>\r\n")

    def test_history_trap_preserves_an_explicit_reverse_search_occurrence(self):
        for handler, next_key, expected in [
            (b"history -s ': unrelated'", b"", b": abc-first"),
            (b"history -s ': abc-new'", b"", b": abc-first"),
            (b"history -s ': abc-new'", b"\x12", b": abc-oldest"),
            (b"history -d 1", b"", b": abc-first"),
            (b"history -d 3", b"", b": abc-first"),
            (b"history -d 3", b"\x12", b": abc-oldest"),
            (b"history -d 2", b"", b": abc-second"),
            (b"HISTSIZE=3; history -s ': abc-new'", b"", b": abc-first"),
            (b"HISTSIZE=2; history -s ': abc-new'", b"", b": abc-new"),
        ]:
            with self.subTest(handler=handler, next_key=next_key):
                pid, fd = self.terminal_session(editing=True, with_pid=True)
                os.write(fd, b"""snap(){ printf 'DRAFT<%s>\\n' "$READLINE_LINE"; }; """
                         + b"""bind -x '"\\C-t":snap'; unset HISTFILE; change_history(){ """
                         + handler + b"; echo chan''ged; }; trap change_history USR1; history -c; "
                         + b"history -s ': abc-oldest'; history -s ': abc-first'; "
                         + b"history -s ': abc-second'; echo rea''dy\r")
                self.read_until(fd, b"ready\r\n\x1b[?2004h")
                os.write(fd, b"\x12abc")
                self.read_until(fd, b"abc': : abc-second")
                os.write(fd, b"\x12")
                self.read_until(fd, b"abc': : abc-first")
                os.kill(pid, signal.SIGUSR1)
                self.read_until(fd, b"changed\r\n\x1b[?2004h")
                os.write(fd, next_key + b"\x05\x14")
                self.read_until(fd, b"DRAFT<" + expected + b">\r\n")

    def test_repeating_an_explicit_duplicate_after_a_history_change(self):
        for handler in (b"history -s ': unrelated'", b"history -s ': abc-identical'", b"history -d 1"):
            with self.subTest(handler=handler):
                pid, fd = self.terminal_session(editing=True, with_pid=True)
                os.write(fd, b"""snap(){ printf 'DRAFT<%s>\\n' "$READLINE_LINE"; }; """
                         + b"""bind -x '"\\C-t":snap'; unset HISTFILE; change_history(){ """
                         + handler + b"; echo chan''ged; }; trap change_history USR1; history -c; "
                         + b"history -s ': disposable'; history -s ': abc-oldest'; "
                         + b"history -s ': abc-identical'; history -s ': abc-middle'; "
                         + b"history -s ': abc-identical'; history -s ': abc-second'; echo rea''dy\r")
                self.read_until(fd, b"ready\r\n\x1b[?2004h")
                os.write(fd, b"\x12abc")
                self.read_until(fd, b"abc': : abc-second")
                for expected in (b"identical", b"middle", b"identical"):
                    os.write(fd, b"\x12")
                    self.read_until(fd, b"abc': : abc-" + expected)
                os.kill(pid, signal.SIGUSR1)
                self.read_until(fd, b"changed\r\n\x1b[?2004h")
                os.write(fd, b"\x12\x05\x14")
                self.read_until(fd, b"DRAFT<: abc-oldest>\r\n")

    def test_forward_search_keeps_a_selected_row_moved_before_its_origin(self):
        pid, fd = self.terminal_session(editing=True, with_pid=True)
        os.write(fd, b"""snap(){ printf 'DRAFT<%s>\\n' "$READLINE_LINE"; }; bind -x '"\\C-t":snap'; """
                 + b"""bind '"\\C-g":forward-search-history'; unset HISTFILE; """
                 + b"""trap 'history -d 1-2; echo done' USR1; history -c; """
                 + b"history -s ': abc-A'; history -s ': abc-B'; "
                 + b"history -s ': abc-C'; history -s ': abc-D'; echo rea''dy\r")
        self.read_until(fd, b"ready\r\n\x1b[?2004h")
        os.write(fd, b"\x12abc")
        self.read_until(fd, b"abc': : abc-D")
        os.write(fd, b"\x12\x12")
        self.read_until(fd, b"abc': : abc-B")
        os.write(fd, b"\x07\x07")
        self.read_until(fd, b"abc': : abc-C")
        os.kill(pid, signal.SIGUSR1)
        self.read_until(fd, b"done\r\n\x1b[?2004h")
        os.write(fd, b"\x07\x05\x14")
        self.read_until(fd, b"DRAFT<: abc-D>\r\n")

    def test_explicit_journal_search_survives_loading_and_appending_history(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        # Loading the local window leaves these older matches searchable only in the journal.
        journal.write_text("".join(f"1\t1\t0\t/tmp\t: abc-{row}\n" for row in ("oldest", "first", "second"))
                           + "1\t1\t0\t/tmp\t: padding\n" * 20)
        self.env["HISTSIZE"] = "7"
        (self.cwd / "setup").write_text("""snap(){ printf 'DRAFT<%s>\\n' "$READLINE_LINE"; }
bind -x '"\\C-t":snap'
change_history(){ history -s ': abc-new'; echo changed; }
trap change_history USR1
""")
        pid, fd = self.terminal_session(editing=True, with_pid=True)
        os.write(fd, b". ./setup; echo rea''dy\r")
        self.read_until(fd, b"ready\r\n\x1b[?2004h")
        os.write(fd, b"\x12abc")
        self.read_until(fd, b"abc': : abc-second")
        os.write(fd, b"\x12")
        self.read_until(fd, b"abc': : abc-first")
        os.kill(pid, signal.SIGUSR1)
        self.read_until(fd, b"changed\r\n\x1b[?2004h")
        os.write(fd, b"\x12\x05\x14")
        self.read_until(fd, b"DRAFT<: abc-oldest>\r\n")

    def test_unsuccessful_reverse_search_keeps_the_original_draft(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"v=previous\r")
                self.read_until(fd, b"\x1b[?2004h")
                os.write(fd, b"v=draft\x12" + "☃absent".encode() + b"\r")
                if shell == TONARI:
                    self.read_until(fd, PROMPT + b"v=draft")
                    os.write(fd, b"\r")
                self.read_until(fd, b"\x1b[?2004h")
                os.write(fd, b'echo "$v" >miss-result\r')
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "miss-result").read_text(), "draft\n")

    def test_reverse_search_accepts_same_escaped_command_as_bash(self):
        commands = [rb"printf '%s\n' selected=first-foo\ bar",
                    rb"printf '%s\n' selected=second-foo\ bar"]
        commands += [b": padding"] * 8000
        (self.cwd / ".bash_history").write_bytes(b"\n".join(commands) + b"\n")
        self.env["HISTSIZE"] = str(len(commands))
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        journal.write_bytes(b"".join(b"1\t1\t0\t/tmp\t" + cmd.replace(b"\\", b"\\\\") + b"\n"
                                     for cmd in commands))
        for shell in self.shells_for():
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                os.write(fd, b"\x12foo\\ bar\r")
                self.read_until(fd, b"selected=second-foo bar\r\n")

    def test_utf8_burst_at_cursor_and_split_character(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"v='!'" + b"\x02\x02")
        self.read_until(fd, b"\x1b[11C")
        word = "東京🌱e\u0301" * 20
        # Leave the next scalar deliberately incomplete. The valid prefix must
        # be visible before we write the rest.
        os.write(fd, word.encode() + b"END\xf0\x9f")
        emitted = self.read_until(fd, b"END!'")
        self.assertLess(emitted.count(b"\x1b[J"), 10)
        os.write(fd, b"\x98\xba\x05; printf %s \"$v\" > result\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "result").read_text(), word + "END😺!")

    def test_overwrite_keeps_suffix_after_committed_grapheme(self):
        (self.cwd / ".inputrc").write_text('"\\e[2~": overwrite-mode\n')
        for cluster in ("👩‍💻", "か\u3099"):
            with self.subTest(cluster=cluster):
                fd = self.terminal_session(editing=True)
                os.write(fd, b"v=ABCD" + b"\x02" * 4 + b"\x1b[2~")
                self.read_until(fd, b"\x1b[10C")
                os.write(fd, cluster.encode() + b'\x05; printf %s "$v" > result\r')
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "result").read_text(), cluster + "BCD")

    def test_bulk_history_completion_and_foreground_input(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                def enter(source):
                    os.write(fd, source.encode() + b"\r")
                    self.read_until(fd, b"\x1b[?2004h")
                enter("f() { printf %s \"$1$2\" > result; }; pick() { echo x >> calls; COMPREPLY=(\"$2完了\"); }; complete -F pick f")
                os.write(fd, "f 日本語".encode() + b"\t" + "🌱".encode() + b"\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "result").read_text(), "日本語完了🌱")
                self.assertEqual((self.cwd / "calls").read_text(), "x\n")
                (self.cwd / "calls").unlink()
                enter("printf %s 候補 > selected")
                enter("printf %s 候 > selected")
                os.write(fd, b"\x12" + "候補無🌱".encode() + b"\r")
                if shell == TONARI:
                    self.read_until(fd, PROMPT + "printf %s 候補 > selected".encode())
                    self.assertEqual((self.cwd / "selected").read_text(), "候")
                    os.write(fd, b"\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "selected").read_text(), "候補")
                (self.cwd / "external").unlink(missing_ok=True)
                enter("printf %s 別 > selected")
                os.write(fd, b"\x12\x1b[200~" + "候補".encode() + b"\x1b[201~\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "selected").read_text(), "候補")
                packet = b"\x1b[200~" + "v=日本; /bin/sh -c 'IFS= read -r x; printf %s \"$x\" > external'".encode()
                os.write(fd, packet + b"\x1b[201~\r" + "子の入力🌱\n".encode())
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "external").read_text(), "子の入力🌱")

    def test_utf8_burst_respects_custom_keys_and_paste_bypasses_them(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        (self.cwd / "inputrc").write_text('"@@": "置換"\n')
        self.env["INPUTRC"] = str(self.cwd / "inputrc")
        for shell in self.shells_for(5):
            with self.subTest(shell=shell):
                fd = self.terminal_session(editing=True, shell=shell)
                path = self.cwd / "result"
                path.unlink(missing_ok=True)
                packet = "v='前@@後".encode() + b"\x1b[200~" + "@@\t雪".encode() + b"\x1b[201~"
                os.write(fd, packet + b"'\x05; printf %s \"$v\" > result\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual(path.read_text(), "前置換後@@\t雪")

    def test_accepts_full_utf8_history_suggestion_and_recalls_line(self):
        fd = self.terminal_session(editing=True)
        command = "printf '%s' '一括" + "日本🌱" * 21 + "終' > recalled"
        os.write(fd, command.encode() + b"\r")
        self.read_until(fd, b"\x1b[?2004h")
        expected = ("一括" + "日本🌱" * 21 + "終").encode()
        for keys in (b"\x1b[A", "printf '%s' '一括".encode() + b"\x1b[C"):
            with self.subTest(keys=keys):
                (self.cwd / "recalled").unlink()
                os.write(fd, keys + b"\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "recalled").read_bytes(), expected)

    def test_search_paste_is_literal(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"\x12\x1b[200~" + "雪\t🌱".encode() + b"\r\ntouch should-not-exist\r\x1b[A\x1b[201~")
        display = self.read_until(fd, b"should-not-exist^J^[[A': ")
        self.assertIn("雪^I🌱^Jtouch".encode(), display)
        os.write(fd, b"\x07")
        self.read_until(fd, PROMPT)
        self.assertFalse((self.cwd / "should-not-exist").exists())

    def test_paste_boundary_and_input_for_foreground_read(self):
        fd = self.terminal_session(editing=True)
        os.write(fd, b"\x1b[200~v=" + b"x" * 512 + b"\x1b[20")
        os.write(fd, b"1~; IFS= read -r reply; echo \"$reply:${#v}\" > pasted-result\rpayload\n")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "pasted-result").read_text(), "payload:512\n")

        # Exercise every end-marker offset within the seven-byte read. The first
        # key after it accepts the command. The external reader owns the next byte.
        for padding in range(7):
            with self.subTest(padding=padding):
                child = b"/bin/sh -c 'IFS= read -r v; printf %s \"$v\" > child'"
                value = f"payload-{padding}".encode()
                os.write(fd, b"\x1b[200~" + b" " * padding + child + b"\x1b[201~\r" + value + b"\n")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertEqual((self.cwd / "child").read_bytes(), value)

    def test_history_clear_discards_the_displayed_shared_suggestion(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        self.env.update(HISTSIZE="0", HISTFILESIZE="200000")
        for setup, keys in [
            (b"""bind -x '"\\C-x\\C-z":history -c; : > fired'""", b"\x18\x1a"),
            (b"reset_cb(){ history -c; : > fired; COMPREPLY=(); }; complete -F reset_cb :", b"\t"),
        ]:
            with self.subTest(keys=keys):
                journal.write_bytes(b"1\t1\t0\t/tmp\t: token-clear > observed-effect\n")
                fd = self.terminal_session(editing=True)
                os.write(fd, setup + b"; echo rea''dy\r")
                self.read_until(fd, b"ready\r\n")
                os.write(fd, b": token-cl")
                self.read_until(fd, b"ear > observed-effect")
                os.write(fd, keys + b"\x1b[C\r")
                self.read_until(fd, b"\x1b[?2004h")
                self.assertTrue((self.cwd / "fired").exists())
                self.assertFalse((self.cwd / "observed-effect").exists())
                (self.cwd / "fired").unlink()

    def test_editor_reads_complete_history_rows_while_a_writer_appends(self):
        journal = self.cwd / ".local/state/tonari/history"
        journal.parent.mkdir(parents=True)
        row = b"1\t1\t0\t/tmp\t"
        journal.write_bytes((row + b"printf padding\n") * 700
                            + row + b"echo shared > restored\n")
        fd = self.terminal_session(editing=True)
        with journal.open("ab", buffering=0) as writer:
            fcntl.flock(writer, fcntl.LOCK_EX)
            writer.write(row + b"echo shell > partial")
            os.write(fd, b"echo sh")
            # The newest complete row supplies the suffix while the next row is in flight.
            self.read_until(fd, b"\x1b[2mared > restored")
            writer.write(b"\n")
        os.write(fd, b"\x1b[C\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "restored").read_text(), "shared\n")
        # A fresh prompt picks up the completed append, after the suffix has been displayed.
        os.write(fd, b"echo she")
        self.read_until(fd, b"\x1b[2mll > partial")
        os.write(fd, b"\x1b[C\r")
        self.read_until(fd, b"\x1b[?2004h")
        self.assertEqual((self.cwd / "partial").read_text(), "shell\n")

    def test_foreground_status_trace_redirect_and_tested_special_builtins(self):
        self.compare("""shopt -s lastpipe; set -o pipefail
sleep .15 & sleep .15 & sleep .15 &
(exit 37) | { /bin/sleep .02; :; }
echo "$?/${PIPESTATUS[*]}"; wait""", 0, b"37/37 0\n", minimum=(4, 2))
        self.compare("""exec 9>first; BASH_XTRACEFD=9; set -x; exec 9>second
echo after; set +x; unset BASH_XTRACEFD
{ : >&9; } 2>/dev/null; echo "$?"; grep -c 'echo after' second""",
                     0, b"after\n1\n1\n", minimum=5)
        self.compare("""set -o posix; shopt -s execfail
exec ./missing 2>/dev/null; echo "$?"
if eval -Z 2>/dev/null; then :; fi; echo keep
if set +o invalid 2>/dev/null; then :; fi; echo keep""", 0, b"127\nkeep\nkeep\n", minimum=5)
        self.compare('[[ [[ =~ (a|b) ]]; echo $?; [[ [[ == @("[[") ]]; echo $?',
                     0, b"1\n0\n", minimum=5)
        self.compare(r"""false && printf %s "${s:a[$'\'foo']:2}"; echo ok""",
                     0, b"ok\n", minimum=5)

    def test_trace_fd_explicit_close_before_reuse_in_one_command(self):
        for redirects in ("9>&- 9>second", "10>&9- 9>second", "{x}>&- 9>second"):
            source = f"""exec 9>first; x=9; BASH_XTRACEFD=9; exec {redirects}
unset BASH_XTRACEFD; {{ printf kept >&9; }} 2>/dev/null; cat second"""
            self.compare(source, 0, b"kept", minimum=5)

    def test_brace_substitution_with_prefixed_case_commands(self):
        arm = 'case "}" in a) :;; }) echo yes;; esac'
        for prefix in ("time", "! time", "time -p --"):
            self.compare('exec 2>/dev/null; TIMEFORMAT=; v=${ ' + prefix + ' ' + arm + '; }; echo "$v"',
                         0, b"yes\n", minimum=(5, 3))
        coproc_arm = arm.replace("echo yes", "echo yes; read -r ack")
        self.compare('v=${ coproc worker ' + coproc_arm + '; p=$worker_PID; read -r x <&"${worker[0]}"; '
                     'echo ok >&"${worker[1]}"; wait "$p"; echo "$x"; }; echo "$v"',
                     0, b"yes\n", minimum=(5, 3))

    def test_wait_next_explicit_saved_pid_is_delivered_once(self):
        first = '(exit 8) & p=$!; wait "$p"'
        following = 'wait -n -p id "$p"; echo "$?/${id:+set}"'
        for middle in ("; /usr/bin/true; ", '; wait "$p"; ', "; jobs; ", "\n"):
            self.compare(first + middle + following, 0, b"8/set\n", minimum=(5, 3))
        self.compare('set -o posix; ' + first + '; /usr/bin/true; { ' + following + '; } 2>/dev/null',
                     0, b"127/\n", minimum=(5, 3))
        # Observation of a saved event is independent of job-table cleanup.
        for middle in (":", "true | true", "( : )", "x=$(printf ok)",
                       "shopt -s lastpipe; /usr/bin/true | :"):
            source = first + '; ' + middle + '; ' + following + '; ' + following
            proc = self.command(TONARI, source)
            self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (0, b"8/set\n127/\n", b""))
        os.mkfifo(self.cwd / "other-child")
        source = ('(exit 8) & p=$!; (read -r msg <other-child; exit 9) & q=$!; wait "$p"; '
                  + following + '; echo release >other-child; wait "$q"')
        proc = self.command(TONARI, source)
        self.assertEqual((proc.returncode, proc.stdout, proc.stderr), (9, b"8/set\n", b""))
        if bash_version() >= (5, 3):
            # Bash temporarily hides the same PID until its internal job cleanup.
            proc = self.command(BASH, first + '; :; ' + following)
            self.assertEqual((proc.returncode, proc.stdout), (0, b"127/\n"))

    def test_heredoc_parameter_names_and_pattern_quotes(self):
        self.compare("""x1=not; x=notOK; cat <<EOF
${x#${$'x1'%'t'}}
${x/${$'x1'}/ok}
${u:-${q:-$'literal'}}
EOF""", 0, b"tOK\nokOK\n$'literal'\n", minimum=(5, 2))
        for expansion in ("${$'x1'}", "${u:-${$'x1'}}"):
            self.compare("x1=not; cat <<EOF\n" + expansion + "\nEOF", 1, b"", minimum=(5, 2))

        for expansion in ("${x#${$'x1'}}", "${x//${x$'1'}/ok}", "${x/not/${$'x1'}}",
                          "${x^${$'x1'}}"):
            self.compare("shopt -u extquote; x1=not; x=notOK; cat <<EOF\n" + expansion + "\nEOF",
                         1, b"", minimum=(5, 2))
        # Ordinary words are parsed before the commands in their input unit run.
        word = """x1=not; x=notOK; echo "${x#${$'x1'}}" """
        self.compare("shopt -u extquote; " + word, 0, b"OK\n", minimum=(5, 2))
        self.compare("shopt -u extquote\n" + word, 1, b"", minimum=(5, 2))

    def test_collation_through_nameref_and_history_ignore_list(self):
        direct = 'unset LC_ALL; shopt -u globasciiranges; LC_COLLATE=C; [[ B == [a-z] ]]; echo $?; LC_COLLATE=en_US.UTF-8; [[ B == [a-z] ]]; echo $?'
        indirect = direct.replace('LC_COLLATE=C', 'chosen=C; declare -n LC_COLLATE=chosen').replace(
            'LC_COLLATE=en_US.UTF-8', 'chosen=en_US.UTF-8')
        self.assertEqual(self.command(TONARI, direct).stdout, self.command(TONARI, indirect).stdout)
        for shell in self.shells_for((5, 2)):
            proc = subprocess.run(
                [shell, "--norc", "-i"], cwd=self.cwd, env=self.env,
                input=b"HISTFILE=/dev/null\nHISTIGNORE='[open:echo keep'\necho keep\nhistory\nexit\n",
                capture_output=True, timeout=5)
            self.assertRegex(proc.stdout, rb"(?m)^\s*\d+\s+echo keep$")

    def test_cancel_histverify_discards_pending_paste_and_rechecks_prefix(self):
        (self.cwd / "q").touch()
        (self.cwd / "qexample").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, b"printf '<%s>\\n' q")
        self.read_until(fd, b"' q")
        # Let the editor complete the lookup whose best result has no suffix.
        time.sleep(0.15)
        os.write(fd, b"e")
        self.read_until(fd, b"xample")
        os.write(fd, b"\x1b[C\r")
        # A tty can echo the next command before editing resumes. A cancel
        # frame also contains the old prompt before ^C. Only accept a prompt
        # after the event, including when both arrive in the same read.
        def next_prompt(event):
            data = self.read_until(fd, event)
            self.read_until(fd, PROMPT, initial=data.partition(event)[2])

        next_prompt(b"<qexample>\r\n")
        os.write(fd, b"shopt -s histverify\recho first\r")
        next_prompt(b"first\r\n")
        os.write(fd, b"\x1b[200~!!\necho wrong >cancelled\n\x1b[201~\r")
        self.read_until(fd, PROMPT + b"echo first")
        os.write(fd, b"\x03")
        next_prompt(b"echo first^C")
        os.write(fd, b"echo cancel-''verified\r")
        self.read_until(fd, b"cancel-verified\r\n")
        self.assertFalse((self.cwd / "cancelled").exists())

    def test_trace_fd_ownership_and_coprocess_isolation(self):
        self.compare("""mkfifo "gate$$"
coproc { read -r junk; read -r junk <"gate$$"; }; first=$COPROC_PID
BASH_XTRACEFD=${COPROC[1]}; unset BASH_XTRACEFD
{ coproc c2 { echo alive; read -r junk; }; } 2>/dev/null
second=$c2_PID; echo open >"gate$$"; wait "$first"
read -u "${c2[0]}" x; echo "read=$? x=$x"; echo done >&"${c2[1]}"; wait "$second" """,
                     0, b"read=0 x=alive\n", minimum=5)
        self.compare("""exec 9>/dev/null; BASH_XTRACEFD=9; exec 9>&-; exec 9>/dev/null; unset BASH_XTRACEFD
{ : >&9; } 2>/dev/null; echo "fd9_open=$?" """, 0, b"fd9_open=0\n", minimum=5)
        self.compare("""exec 7>/dev/null 8>/dev/null 9>/dev/null; BASH_XTRACEFD=8
f() { BASH_XTRACEFD=9 local BASH_XTRACEFD=7; }; f
unset BASH_XTRACEFD
{ : >&8; } 2>/dev/null; echo "fd8_closed=$?" """, 0, b"fd8_closed=1\n", minimum=5)

    def test_parser_brace_case_ansi_subscripts_slices_and_heredoc(self):
        self.compare('x=${ case "}" in a) echo 1;; }) echo matched;; esac; }; echo "x=$x"',
                     0, b"x=matched\n", minimum=(5, 3))
        self.compare(r"""declare -A a; a[$'\']']=42; printf '<%s>=<%s>\n' "${!a[@]}" "${a[@]}" """,
                     0, b"<']>=<42>\n", minimum=5)
        self.compare(r"""declare -A a; a["'))"]=42; echo $(( a[$'\'))'] ))""",
                     0, b"42\n", minimum=5)
        self.compare(r"""declare -A a; a["';"]=1; for (( i=a[$'\';']; i<2; i++ )); do echo "$i"; done""",
                     0, b"1\n", minimum=5)
        self.compare(r"""declare -A a; a["]}"]=1; s=abcdef; echo "${s:a[']}']:2}" """,
                     0, b"bc\n", minimum=5)
        self.compare('[[ =~ == "=~" ]]; echo "a=$?"; [[ == == "==" ]]; echo "b=$?"',
                     0, b"a=0\nb=0\n", minimum=5)
        for bad in ['set -- abc; echo "${0[0]}"', 'set -- abc; echo "${@[0]}"',
                    'set -- abc; echo "${#0[0]}"']:
            self.compare(bad, 1, b"", minimum=5)
        self.compare("cat <<EOF\n${x:-$'hello\\nworld'}\nEOF\n",
                     0, b"$'hello\\nworld'\n", minimum=5)
        self.compare('declare -a a=(10 20); k=\'"1"\'; echo $(( a[$k] ))', 1, b"", minimum=5)
        self.compare('declare -a a=(10 20); echo $(( a["1"] )); e=\'a["1"]\'; echo $(( e ))',
                     0, b"20\n20\n", minimum=5)
        self.compare('shopt -s extglob; printf -v s "%400s" ""; s=${s// /a}; x=${s//*[b]@(a)/X}; echo "${#x}"',
                     0, b"400\n", minimum=5)

    def test_posix_special_builtins_source_shift_exec_and_wait_n(self):
        for script, code in [
            ('set -o posix; set -Z 2>/dev/null; echo AFTER', 2),
            ('set -o posix; set +o nonexistent 2>/dev/null; echo AFTER', 2),
            ('set -o posix; shift -z 2>/dev/null; echo AFTER', 2),
            ('set -o posix; shift 1 2 2>/dev/null; echo AFTER', 1),
            ('set -o posix; return 1 2>/dev/null; echo AFTER', 2),
            ('set -o posix; times -z 2>/dev/null; echo AFTER', 2),
            ('set -o posix; exec -z 2>/dev/null; echo AFTER', 2),
            ('set -o posix; eval -z 2>/dev/null; echo AFTER', 2),
            ('set -o posix; exit abc 2>/dev/null; echo AFTER', 2),
            ('set -o posix; source /nonexistent_xyz 2>/dev/null; echo AFTER', 1),
            ('set -o posix; source 2>/dev/null; echo AFTER', 2),
            ('set -o posix; source /dev/null </nonexistent_xyz 2>/dev/null; echo AFTER', 1),
            ('set -o posix; source() { echo fn; }; source /dev/null', 2),
            ('shift 1 2 2>/dev/null; echo AFTER', 1),
            ('trap "echo EXIT" EXIT; exec /tmp 2>/dev/null', 126),
        ]:
            minimum = (5, 3) if "shift -z" in script else (5, 0)
            self.compare(script, code, b"", minimum=minimum)
        self.compare('set -o posix; x=orig; x=tmp source /dev/null; echo "x=$x"',
                     0, b"x=tmp\n", minimum=5)
        self.compare('set -o posix; eval false; echo "after:$?"', 0, b"after:1\n", minimum=5)
        self.compare('set -o posix; shift 5 2>/dev/null; echo "after:$?"', 0, b"after:1\n", minimum=5)
        self.compare('builtin -z 2>/dev/null; echo "rc=$?"', 0, b"rc=2\n", minimum=5)
        self.compare("""(exit 5) & p1=$!; (sleep 0.05; exit 9) & p2=$!
wait "$p1"
wait -n -p dp "$p1" "$p2"
echo "rc=$? dp=$((dp==p1))"
wait "$p2" """, 9, b"rc=5 dp=1\n", minimum=(5, 3))

    def test_histignore_compgen_filter_and_bind_tab_whitespace(self):
        self.compare(
            'shopt -s extglob; f() { COMPREPLY=("a*b" "axb" "a+(x)y" "axxy"); }; '
            'compgen -F f -X "!&*" "a*" 2>/dev/null; echo ---; compgen -F f -X "!&*" "a+(x)" 2>/dev/null',
            0, b"a*b\n---\na+(x)y\n", minimum=5)
        self.compare('bind "set\tcompletion-ignore-case on" 2>/dev/null; bind -v 2>/dev/null | grep completion-ignore-case',
                     0, b"set completion-ignore-case on\n", minimum=5)
        proc = subprocess.run(
            [TONARI, "--norc", "--noprofile", "-i"],
            input=b'HISTFILE=/dev/null\nHISTIGNORE="[[:space:]]*:ls"\n   spaced_cmd\nnormal_cmd\nhistory\n',
            cwd=self.cwd, env=self.env, capture_output=True, timeout=5,
        )
        self.assertEqual(proc.returncode, 0)
        self.assertNotIn(b"spaced_cmd", proc.stdout)
        self.assertIn(b"normal_cmd", proc.stdout)

    def test_vi_search_backspace_undo_eof_choice_quoting_and_histverify_paste(self):
        # 1. vi search Backspace, undo preservation, and vi-eof-maybe
        fd = self.terminal_session(editing=True)
        os.write(fd, b"set -o vi\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"echo target_word\r")
        out = self.read_until(fd, b"\x1b[?2004h")
        self.assertIn(b"target_word\r\n", out)
        os.write(fd, b"abc\x1b/targx\x7fet\ru\r")
        out = self.read_until(fd, b"\x1b[?2004h")
        self.assertIn(b"target_word\r\n", out)
        self.assertNotIn(b"command not found", out)
        os.write(fd, b"echo from_eof\x04")
        out = self.read_until(fd, b"\x1b[?2004h")
        self.assertIn(b"from_eof\r\n", out)
        os.write(fd, b"\x04")
        self.read_until(fd, None)

        # 2. ChoiceQuoting::spell UTF-8 char-boundary safety under ignore-case
        sub = self.cwd / "kelvin"
        sub.mkdir()
        (sub / "$k1").touch()
        (sub / "$\u212a").touch()
        fd = self.terminal_session(editing=True)
        os.write(fd, f"LC_ALL=en_US.UTF-8; shopt -u complete_fullquote; bind 'set completion-ignore-case on'; FOO={sub}\r".encode())
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"""printf '<%s>\\n' "$FOO/$k\t\t\x1b[B\r\r""")
        out = self.read_until(fd, f"<{sub}/$k1>\r\n".encode())
        self.assertNotIn(b"panicked", out)
        os.write(fd, b"exit\r")
        self.read_until(fd, None)

        # 3. histverify with multiline bracketed paste executes lines in order
        fd = self.terminal_session(editing=True)
        os.write(fd, b"shopt -s histverify\r")
        self.read_until(fd, b"\x1b[?2004h")
        os.write(fd, b"echo FIRST_LINE\r")
        out = self.read_until(fd, b"\x1b[?2004h")
        self.assertIn(b"FIRST_LINE\r\n", out)
        os.write(fd, b"\x1b[200~!!\necho SECOND_LINE\n\x1b[201~\r")
        self.read_until(fd, b"echo FIRST_LINE")
        os.write(fd, b"\r")
        out = self.read_until(fd, b"SECOND_LINE\r\n")
        self.assertIn(b"FIRST_LINE\r\n", out)
        self.assertLess(out.index(b"FIRST_LINE\r\n"), out.index(b"SECOND_LINE\r\n"))
        os.write(fd, b"exit\r")
        self.read_until(fd, None)

    def test_overnight_compat_fixes_match_bash(self):
        # These match GNU Bash 5.3.20; earlier releases differ in several cases.
        # 1. Unquoted assignment words cannot start `name()` without `function`.
        for invalid in ("foo=bar() { echo yes; }", "a+=b() { :; }", "a[0]=b() { :; }"):
            for shell in self.shells_for((5, 3)):
                r = self.command(shell, invalid)
                self.assertEqual(r.returncode, 2, (shell, invalid, r))
                self.assertTrue(r.stderr, (shell, invalid, r))
        self.compare(
            'function foo=bar { echo kw; }; "foo=bar"; '
            'function bar=baz() { echo kwp; }; "bar=baz"; '
            "1=2() { echo num; }; 1=2; "
            "[0]=b() { echo brk; }; [0]=b",
            0, b"kw\nkwp\nnum\nbrk\n", minimum=(5, 3),
        )

        # 2. `coproc` expands dynamic/quoted names, validates identifiers, propagates name status,
        #    accepts `time` as name, and rejects assignment words, reserved words, and function/coproc bodies.
        self.compare(
            'i=1; coproc CP_$i { echo hi; sleep .1; }; read -u ${CP_1[0]} x; echo "$x"; wait; '
            'coproc "cp$i" { echo lo; sleep .1; }; read -u ${cp1[0]} y; echo "$y"; wait; '
            'coproc if true; then echo kw; sleep .1; fi; read -u ${COPROC[0]} z; echo "$z"; wait; '
            'coproc time { sleep .1; exit 14; }; wait "$time_PID"; echo "t=$?"; '
            'coproc [[ { ]]; wait "$!"; echo "b=$?"; '
            'true; coproc $(printf N; exit 17) { r=$?; sleep .1; exit "$r"; }; wait "$N_PID"; echo "s1=$?"; '
            'false; coproc $(printf N) { r=$?; sleep .1; exit "$r"; }; wait "$N_PID"; echo "s2=$?"',
            0, b"hi\nlo\nkw\nt=14\nb=0\ns1=17\ns2=0\n", minimum=(5, 3),
        )
        for bad_name in ('i="a b"; coproc $i { echo hi; }; echo rc=$?',
                         'coproc "1bad" { :; }; echo rc=$?',
                         'i=""; coproc "$i" { echo hi; }; echo rc=$?'):
            for shell in self.shells_for((5, 3)):
                r = self.command(shell, bad_name)
                self.assertEqual((r.returncode, r.stdout), (0, b"rc=1\n"), (shell, bad_name, r))
                self.assertTrue(r.stderr, (shell, bad_name, r))
        for reserved in ("coproc if { echo hi; }", "coproc then { echo hi; }", "coproc do { echo hi; }",
                         'coproc x=${side:=set} { :; }; echo "after:$side"',
                         "coproc function f { :; }", "coproc coproc { :; }"):
            for shell in self.shells_for((5, 3)):
                r = self.command(shell, reserved)
                self.assertEqual((r.returncode, r.stdout), (2, b""), (shell, reserved, r))

        # 3. Negative subscripts on non-array scalars fail on read/length, keep scalar-to-array on assign,
        #    and `${#a[i++]}` evaluates its subscript once (never when unset).
        for cmd, expected_out in (
            ('a=hello; echo "v=${a[-1]}" rc=$?', b"v= rc=0\n"),
            ('a=hello; echo "v=${a[-1]:-def}" rc=$?', b"v=def rc=0\n"),
            ('a=""; echo "v=${a[-1]}" rc=$?', b"v= rc=0\n"),
            ('a=hello; echo $(( a[-1] + 1 )) rc=$?', b"1 rc=0\n"),
            ('echo "v=${PATH[-1]}" rc=$?', b"v= rc=0\n"),
        ):
            for shell in self.shells_for((5, 3)):
                r = self.command(shell, cmd)
                self.assertEqual((r.returncode, r.stdout), (0, expected_out), (shell, cmd, r))
                self.assertTrue(r.stderr, (shell, cmd, r))
        for cmd in (
            'a=hello; echo "len=${#a[-1]}" rc=$?',
            'a=hello; echo "len=${#a[1-2]}" rc=$?',
            'a=(); echo "len=${#a[-1]}" rc=$?',
            'echo "len=${#PATH[-1]}" rc=$?',
            'a=abc; declare -n r="a[-1]"; echo "${#r}"; echo next',
            'declare -A a=(); k=; echo "${#a[$k]}"; echo next',
            'declare -A a=([x]=v); k=; echo "${#a[$k]}"; echo next',
        ):
            # Earlier GNU releases accept some of these and continue.
            for shell in self.shells_for((5, 3)):
                r = self.command(shell, cmd)
                self.assertEqual((r.returncode, r.stdout), (1, b""), (shell, cmd, r))
                self.assertTrue(r.stderr, (shell, cmd, r))
        for shell in self.shells_for((5, 3)):
            r = self.command(shell, 'a=23; declare -n r="a[-1]"; echo "$((r++))"; echo "$a"')
            self.assertEqual((r.returncode, r.stdout), (0, b"0\n1\n"), (shell, r))
            self.assertTrue(r.stderr, (shell, r))
            r = self.command(shell, 'a=x; set -u; echo "${#a[-1]}"')
            self.assertEqual((r.returncode, r.stdout), (127, b""), (shell, r))
            self.assertTrue(r.stderr, (shell, r))
        self.compare(
            'echo "ps=${#PIPESTATUS[-1]}"; '
            'i=0; printf "bs=%s/%s\\n" "${#BASH_SOURCE[i++]}" "$i"; '
            'declare -A u; j=0; printf "ua=%s/%s\\n" "${#u[$((j++))]}" "$j"; '
            'a=(v); declare -n nr="a[0]"; k=0; printf "nr=%s/%s\\n" "${#nr[k++]}" "$k"',
            0, b"ps=0\nbs=0/1\nua=0/0\nnr=0/0\n", minimum=(5, 3),
        )
        self.compare(
            'unset a; echo "u=${#a[-1]}"; declare -a a; echo "d=${#a[-1]}"; '
            'a=hello; a[-1]=x; echo "assign=$a"; '
            'b=hello; echo "arith=$(( b[-1] = 42 )) b=$b"; '
            'c=(hello world); i=0; echo "pos=${#c[i++]} i=$i"; '
            'j=-1; echo "neg=${#c[j--]} j=$j"; '
            'unset d; k=0; echo "un=${#d[k++]} k=$k"',
            0, b"u=0\nd=0\nassign=x\narith=42 b=42\npos=5 i=1\nneg=5 j=-2\nun=0 k=0\n",
            minimum=(5, 3),
        )

        # 4. Associative array empty subscript warns and acts unset for parameter modifiers (0 for `#`),
        #    allowing LHS assignment to report the fatal bad-subscript error.
        for cmd, expected_rc, expected_out, expect_err in (
            ('declare -A seen; p=""; echo "v=${seen[$p]}" rc=$?', 0, b"v= rc=0\n", True),
            ('declare -A seen; p=""; echo "v=${seen[$p]:-0}" rc=$?', 0, b"v=0 rc=0\n", True),
            ('declare -A seen; p=""; echo "v=${seen[$p]:+yes}" rc=$?', 0, b"v= rc=0\n", True),
            ('declare -A seen; p=""; echo "len=${#seen[$p]}" rc=$?', 0, b"len=0 rc=0\n", False),
            ('declare -A seen; p=""; seen[$p]=$(( ${seen[$p]:-0} + 1 )); echo "after=$?"', 1, b"", True),
            ('set -u; declare -A seen; p=""; echo "v=${seen[$p]}" rc=$?', 127, b"", True),
        ):
            for shell in self.shells_for((5, 3)):
                r = self.command(shell, cmd)
                self.assertEqual((r.returncode, r.stdout), (expected_rc, expected_out), (shell, cmd, r))
                self.assertEqual(bool(r.stderr), expect_err, (shell, cmd, r))

        # 5. Script-file private descriptors stay high so `exec {fd}` starts at 10.
        script = self.cwd / "script_fd.sh"
        script.write_text('exec {fd}>/dev/null; echo "fd=$fd"\n')
        for shell in self.shells_for((5, 3)):
            r = subprocess.run([shell, str(script)], cwd=self.cwd, env=self.env, capture_output=True)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"fd=10\n", b""), (shell, r))

        # 6. `history -r` and `history -n` reject non-regular files such as `/dev/null` and FIFOs.
        self.compare(
            'HISTFILE=/dev/null; history -r; echo "r=$?"; history -n; echo "n=$?"',
            0, b"r=1\nn=1\n", minimum=(5, 3),
        )
        self.compare(
            'f=hist_fifo; mkfifo "$f"; (echo hi > "$f") & HISTFILE="$f"; history -r; echo "fifo=$?"; wait; rm -f "$f"',
            0, b"fifo=1\n", minimum=(5, 3),
        )

        # 7. Prefix `BASH_XTRACEFD` validates before redirections are installed and restores before undo.
        for cmd, expected_rc, expected_out, expect_err in (
            ('BASH_XTRACEFD=4 exec 4>&2; echo rc=$?', 0, b"rc=0\n", True),
            ('exec 4>&2; BASH_XTRACEFD=4 exec 4>&-; echo rc=$?', 0, b"rc=0\n", False),
            ('BASH_XTRACEFD=4 true 4>&2; echo rc=$?', 0, b"rc=0\n", True),
            ('exec 4>&2; BASH_XTRACEFD=4 true 4>&-; echo still >&4; echo rc=$?', 0, b"rc=0\n", True),
            ('BASH_XTRACEFD=10 exec {fd}>/dev/null; echo "fd=$fd"', 0, b"fd=10\n", True),
        ):
            for shell in self.shells_for((5, 3)):
                r = self.command(shell, cmd)
                self.assertEqual((r.returncode, r.stdout), (expected_rc, expected_out), (shell, cmd, r))
                self.assertEqual(bool(r.stderr), expect_err, (shell, cmd, r))
        # Verify `exec 4>&2; BASH_XTRACEFD=4 true 4>&-` specifically kept fd 4 open and emitted no BASH_XTRACEFD warning,
        # plus trace rollback/intermediate/POSIX persistence edge cases from review.
        for shell in self.shells_for((5, 3)):
            r = self.command(shell, 'exec 4>&2; BASH_XTRACEFD=4 true 4>&-; echo still >&4; echo rc=$?')
            self.assertEqual(r.stderr, b"still\n", (shell, r))
            r = self.command(shell, 'exec 7>&1 8>&1; BASH_XTRACEFD=7; BASH_XTRACEFD=8 true 7>&- 1>&99; set -x; : traced')
            self.assertIn(b"+ : traced\n", r.stdout, (shell, r))
            r = self.command(shell, 'exec 3>&1 4>&2; BASH_XTRACEFD=3; BASH_XTRACEFD=4 : 3>&-; set -x; : TRACE')
            self.assertIn(b"+ : TRACE\n", r.stdout, (shell, r))
            r = self.command(shell, 'exec 7>&1 8>&1; BASH_XTRACEFD=7; BASH_XTRACEFD=8 true {x}>&1 8>&- 1>&99; echo keep >&8')
            self.assertEqual((r.returncode, r.stdout), (0, b"keep\n"), (shell, r))
            r = self.command(shell, 'exec 8>&1 9>&1; BASH_XTRACEFD=8 BASH_XTRACEFD=9 echo ok 1>&8; echo after >&8')
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"ok\nafter\n", b""), (shell, r))
            r = self.command(shell, 'exec 7>&1; BASH_XTRACEFD=7; set -o posix; BASH_XTRACEFD= : >/dev/null; echo keep >&7')
            self.assertEqual((r.returncode, r.stdout), (1, b""), (shell, r))
            self.assertTrue(r.stderr, (shell, r))

        # 8. `LC_TIME` only emits a setlocale warning on direct non-empty `LC_TIME` / `LC_ALL` assignment,
        #    and restores LANG/LC_ALL/LC_TIME fallbacks cleanly across scopes.
        for cmd, expect_err in (
            ('export LC_TIME=invalid_locale; export LANG=; export LC_ALL=', False),
            ('export LC_TIME=invalid_locale; unset LC_ALL', False),
            ('export LC_ALL=; export LANG=invalid_locale', False),
            ('export LC_ALL=; export LC_TIME=invalid_locale', True),
            ('export LC_ALL=invalid_locale', True),
        ):
            for shell in self.shells_for((5, 3)):
                r = self.command(shell, cmd)
                self.assertEqual((r.returncode, r.stdout), (0, b""), (shell, cmd, r))
                self.assertEqual(bool(r.stderr), expect_err, (shell, cmd, r))
        locale_env = dict(self.env, LANG="C", TZ="UTC0")
        locale_env.pop("LC_ALL", None)
        for shell in self.shells_for((5, 3)):
            r = subprocess.run([shell, "-c", "LC_TIME=bad_A; LC_TIME=C true"],
                               cwd=self.cwd, env=locale_env, capture_output=True)
            self.assertEqual(r.stderr.count(b"bad_A"), 2, (shell, r))
        # `locale -a` spells these `de_DE.UTF-8` on macOS. Month names were
        # verified there; Linux reference and musl tables are not checked.
        installed_locales = {s.lower().replace("-", "") for s in
                             subprocess.check_output(["locale", "-a"], text=True).splitlines()}
        required_locales = {"de_de.utf8", "fr_fr.utf8", "ja_jp.utf8"}
        if sys.platform == "darwin":
            self.assertLessEqual(required_locales, installed_locales)
        if sys.platform == "darwin" and required_locales <= installed_locales:
            for cmd, expected_out in (
                ("LANG=de_DE.UTF-8; LC_TIME=fr_FR.UTF-8; LC_TIME=bad_A; LANG=C true; printf '%(%B)T\\n' 0", b"Januar\n"),
                ("LANG=C; LC_TIME=fr_FR.UTF-8; LC_TIME=bad_locale; f(){ LANG=ja_JP.UTF-8; }; LC_ALL=C f; printf '%s %(%B)T\\n' \"$LANG\" 0", "ja_JP.UTF-8 1月\n".encode("utf-8")),
            ):
                for shell in self.shells_for((5, 3)):
                    r = subprocess.run([shell, "-c", cmd], cwd=self.cwd, env=locale_env, capture_output=True)
                    self.assertEqual((r.returncode, r.stdout), (0, expected_out), (shell, cmd, r))

    def test_round2_trace_fd_subscript_coproc_and_locale_restoration(self):
        # Prefix BASH_XTRACEFD transitions are the same with and without
        # redirections: a valid value keeps the intermediate descriptor open,
        # an empty one closes it, and redirect undo cannot reopen a released sink.
        for source, code, stdout in (
            ('exec 7>&1; BASH_XTRACEFD=7; set -o posix; BASH_XTRACEFD= : 7>&-; echo stale >&7', 1, b""),
            ('exec 7>&1; BASH_XTRACEFD=7; set -o posix; BASH_XTRACEFD= : 7>/dev/null; echo stale >&7', 1, b""),
            ('exec 8>&1; BASH_XTRACEFD=8 BASH_XTRACEFD= true >/dev/null; echo leaked >&8', 1, b""),
            ('exec 8>&1; BASH_XTRACEFD=8 BASH_XTRACEFD= true 8>&2; echo leaked >&8', 1, b""),
            ('exec 8>&1 9>&1; BASH_XTRACEFD=8 BASH_XTRACEFD=9 true; echo kept >&8', 0, b"kept\n"),
            ('exec 8>&1 9>&1; BASH_XTRACEFD=8 BASH_XTRACEFD=9 true >/dev/null; echo kept >&8', 0, b"kept\n"),
            ('f(){ :; }; exec 8>&1 9>&1; BASH_XTRACEFD=8 BASH_XTRACEFD=9 f; echo kept >&8', 0, b"kept\n"),
        ):
            for shell in self.shells_for((5, 3)):
                r = self.command(shell, source)
                self.assertEqual((r.returncode, r.stdout), (code, stdout), (shell, source, r))
        # A persistent prefix closes the caller's sink on an empty value, so a
        # later value cannot reselect it. A failed redirection keeps the sink.
        for suffix in ("", " 7>&-", " {x}>&1"):
            for shell in self.shells_for((5, 3)):
                source = ('exec 7>&1; BASH_XTRACEFD=7; set -o posix; '
                          f'BASH_XTRACEFD= BASH_XTRACEFD=7 :{suffix}; echo stale >&7')
                r = self.command(shell, source)
                self.assertEqual((r.returncode, r.stdout), (1, b""), (shell, source, r))
        for word in (":", "eval :", "exec", "exec {x}>&1"):
            for shell in self.shells_for((5, 3)):
                source = ('exec 7>&1 8>&2; BASH_XTRACEFD=7; set -o posix; '
                          f'trap "echo keep >&7" EXIT; BASH_XTRACEFD=8 {word} >&99')
                r = self.command(shell, source)
                self.assertEqual((r.returncode, r.stdout), (1, b"keep\n"), (shell, source, r))
        # `exec` keeps its redirections, so it releases the caller's sink first
        # and never closes the descriptor it just installed at that number.
        for source, out in (("BASH_XTRACEFD=8 exec 7>&2; echo ok >&7", b""),
                            ("BASH_XTRACEFD=8 exec {x}>&1 7>&1; echo ok >&7", b"ok\n")):
            for shell in self.shells_for((5, 3)):
                r = self.command(shell, "exec 7>&1 8>&2; BASH_XTRACEFD=7; set -o posix; " + source)
                self.assertEqual((r.returncode, r.stdout), (0, out), (shell, source, r))
        r = self.command(TONARI, "exec 7>&1 8>&2; BASH_XTRACEFD=7; set -o posix; "
                         "BASH_XTRACEFD=8 exec /bin/sh -c 'echo stale >&7' 4>&1")
        self.assertEqual(r.stdout, b"", r)
        # Only descriptors a redirection actually installed count as replacing
        # the sink: a named fd may reuse a number the empty value closed, and
        # `>&word` also installs fd 2.
        for source in ("exec 10>&1; BASH_XTRACEFD=10; set -o posix; "
                       "BASH_XTRACEFD= exec {x}>&2; echo ok >&$x >/dev/null",
                       "exec 10>&1; BASH_XTRACEFD=10; set -o posix; "
                       "BASH_XTRACEFD= : {x}>&2; echo ok >&$x >/dev/null",
                       "exec 8>&1; BASH_XTRACEFD=2; set -o posix; "
                       "BASH_XTRACEFD=8 exec {x}>&1 >&/dev/null; : >&2",
                       # A body that reopened the sink's number cancels the release.
                       "exec 7>&1 8>&2; BASH_XTRACEFD=7; set -o posix; "
                       "BASH_XTRACEFD=8 eval 'exec 7>&-; exec 7>&2' 4>&1; echo new >&7",
                       "exec 7>&1 8>&2; BASH_XTRACEFD=7; set -o posix; "
                       "BASH_XTRACEFD=8 BASH_XTRACEFD= eval 'exec 7>&-; exec 7>&2' {x}>&1; echo new >&7",
                       # An empty value closed fd 10 first, so the reused
                       # number belongs to the script after a failed launch.
                       "exec 10>&1 8>&2; BASH_XTRACEFD=10; set -o posix; shopt -s execfail; "
                       "BASH_XTRACEFD= BASH_XTRACEFD=8 exec / {x}>&1 10>&2; echo new >&$x >/dev/null"):
            for shell in self.shells_for((5, 3)):
                r = self.command(shell, source)
                self.assertEqual(r.returncode, 0, (shell, source, r))
        # A self-duplication installs nothing, `exec --help` still releases,
        # and a failed program launch releases the sink its undo reopened.
        for source in ("BASH_XTRACEFD=8 exec /bin/sh -c 'echo stale >&7' 7>&7",
                       "BASH_XTRACEFD=8 exec /bin/sh -c 'echo stale >&7' {x}>&1 7>&7",
                       "shopt -s execfail; BASH_XTRACEFD=8 exec / 7>&2; echo stale >&7",
                       "shopt -s execfail; BASH_XTRACEFD=8 exec / {x}>&1 7>&2; echo stale >&7",
                       "if BASH_XTRACEFD=8 exec --help {x}>&1 >/dev/null; then :; fi; echo stale >&7",
                       # The release owed for fd 7 survives a later empty value.
                       "BASH_XTRACEFD=8 BASH_XTRACEFD= exec /bin/sh -c 'echo stale >&7' 4>&1",
                       "BASH_XTRACEFD=8 BASH_XTRACEFD= : {x}>&1; echo stale >&7"):
            r = self.command(TONARI, "exec 7>&1 8>&2; BASH_XTRACEFD=7; set -o posix; " + source)
            self.assertNotIn(b"stale", r.stdout, (source, r))
        # Redirect undo reattaches the caller's sink only to a descriptor it
        # restored. The function's replacement fd 7 stays owned by the caller.
        # GNU Bash 5.3.20 closes fd 7 on unset in both forms.
        for redirect in ("", " 4>&1"):
            r = self.command(TONARI, 'exec 7>&1 8>&2; BASH_XTRACEFD=7; f(){ exec 7>&-; exec 7>&1; }; '
                                     f'BASH_XTRACEFD=8 f{redirect}; unset BASH_XTRACEFD; echo new >&7')
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"new\n", b""), (redirect, r))

        # A length query uses the stored-subscript rules of "$r": no assignment
        # or command substitution runs inside the subscript.
        for target in ('a[${k:=0}]', 'a[$(echo run >&2; echo 0)]'):
            r = self.command(TONARI, f"a=(abcd); declare -n r='{target}'; "
                                     'printf "%s/%s\\n" "${#r}" "${k-unset}"')
            self.assertEqual((r.returncode, r.stdout), (1, b""), (target, r))
            self.assertIn(b"invalid indirect array subscript", r.stderr, (target, r))
            self.assertNotIn(b"run", r.stderr.replace(b"$(echo run", b""), (target, r))
        self.compare('a=(x yy); i=1; declare -n r="a[i++]"; echo "${#r} i=$i"', 0, b"2 i=2\n", minimum=(5, 3))
        self.compare('i=0; declare -n r="a[i++]"; echo "${#r} i=$i"', 0, b"0 i=0\n", minimum=(5, 3))
        self.compare('declare -n b=a; a=(x yyy); declare -n r="b[0+1]"; echo "${#r}"', 0, b"3\n", minimum=(5, 3))
        self.compare('declare -A a; k=; declare -n r="a[\\$k]"; echo "${#r}"', 0, b"0\n", minimum=(5, 3))
        for init in ("()", "([x]=v)"):
            for shell in self.shells_for((5, 3)):
                r = self.command(shell, f'declare -A a={init}; k=; declare -n r="a[\\$k]"; echo "${{#r}}"; echo after')
                self.assertEqual((r.returncode, r.stdout), (1, b""), (shell, init, r))
                self.assertIn(b"bad array subscript", r.stderr, (shell, init, r))
        # Only the outer element of an arithmetic nameref read is optional.
        r = self.command(TONARI, "outer=(9); declare -a inner; declare -n r='outer[${inner[-10]}]'; "
                                 'v=$((r+1)); echo "v=$v"')
        self.assertEqual((r.returncode, r.stdout), (1, b""), r)
        for shell in self.shells_for((5, 3)):
            r = self.command(shell, 'outer=(9); declare -n r="outer[-5]"; v=$((r+1)); echo "v=$v"')
            self.assertEqual((r.returncode, r.stdout), (0, b"v=1\n"), (shell, r))
            self.assertIn(b"outer: bad array subscript", r.stderr, (shell, r))

        # Element lengths consult live tables and rebound special arrays.
        self.compare('alias k=hello; echo "${#BASH_ALIASES[k]}"', 0, b"5\n", minimum=(5, 3))
        self.compare('hash -p /usr/bin/true tt; echo "${#BASH_CMDS[tt]}"', 0, b"13\n", minimum=(5, 3))
        self.compare('unset FUNCNAME; FUNCNAME=(abcd); echo "${#FUNCNAME[0]}"', 0, b"4\n", minimum=(5, 3))
        self.compare('unset GROUPS; i=0; echo "${#GROUPS[i++]}" "i=$i"', 0, b"0 i=0\n", minimum=(5, 3))

        # An unquoted `]]` cannot name a coprocess.
        for shell in self.shells_for((5, 3)):
            for source in ("coproc ]] { :; }; echo after", "coproc ]] [[ 1 ]]; echo after",
                           "]] x; echo after"):
                r = self.command(shell, source)
                self.assertEqual((r.returncode, r.stdout), (2, b""), (shell, source, r))
            r = self.command(shell, "]](){ :; }; echo after")
            self.assertEqual((r.returncode, r.stdout), (2, b""), (shell, r))
            r = self.command(shell, 'echo ]]; x=1 ]]; "]]"; echo after')
            self.assertEqual(r.stdout, b"]]\nafter\n", (shell, r))

        # Each restored locale variable retries in GNU order. A restored LC_TIME
        # warns, and its failure keeps the locale in effect during the command.
        locale_env = dict(self.env, LANG="C", TZ="UTC0")
        locale_env.pop("LC_ALL", None)
        for prefix, warnings in (("LANG=C LC_TIME=C", 2), ("LC_ALL=C LC_TIME=C", 1),
                                 ("LC_TIME=C LC_ALL=C", 2), ("LANG=C LC_ALL=C LC_TIME=C", 1)):
            for shell in self.shells_for((5, 3)):
                r = subprocess.run([shell, "-c", f"f(){{ :; }}; LC_TIME=bad_A; {prefix} true; {prefix} f"],
                                   cwd=self.cwd, env=locale_env, capture_output=True)
                self.assertEqual(r.stderr.count(b"bad_A"), 1 + 2 * (warnings - 1), (shell, prefix, r))
        # Hooks that see an invalid value still warn when the final selection
        # equals the previous one; an unset binding runs no hook; a non-empty
        # LC_ALL is read alone.
        for source, warnings, out in (
                ("LC_ALL=C; LC_TIME=bad_A; LC_ALL= LC_TIME=C true", 1, b""),
                ("LC_TIME=bad_A; f(){ local LC_TIME=fr_FR.UTF-8; unset LC_ALL; }; LC_ALL=C f; "
                 "printf '%(%B)T' 0", 2, b"janvier" if sys.platform == "darwin" else None),
                ('LC_ALL=C; declare -n LC_TIME=RANDOM; RANDOM=1; LC_ALL=C; echo "$RANDOM"', 0, b"16807\n"),
                ('LC_ALL=C; declare -n LC_TIME=RANDOM; RANDOM=1; LC_ALL=C true; echo "$RANDOM"', 0, b"16807\n"),
                ('LC_TIME=C; declare -n LANG=RANDOM; RANDOM=1; LC_TIME=C; echo "$RANDOM"', 0, b"16807\n"),
                ('LC_TIME=C; declare -n LANG=RANDOM; RANDOM=1; LC_TIME=C true; echo "$RANDOM"', 0, b"16807\n"),
                # A hook reads its own variable first; LC_TIME is read again
                # for the selection and the warning. Restoration hooks reuse
                # the LANG copy an earlier hook read.
                ('RANDOM=1; declare -n LC_TIME=RANDOM; echo "$RANDOM"', 0, b"13983\n"),
                ('LC_ALL=C; RANDOM=1; declare -n LC_TIME=RANDOM; echo "$RANDOM"', 0, b"10791\n"),
                ('LC_TIME=C; RANDOM=1; declare -n LANG=RANDOM; echo "$RANDOM"', 0, b"10791\n"),
                ('declare -n LANG=RANDOM; f(){ local LC_ALL= LANG=fr_FR.UTF-8; RANDOM=1; }; f; '
                 'echo "$RANDOM"', 0, b"10791\n"),
                # A reference to an array element reads as unset to the hooks.
                ('LC_ALL=C; a=(C); RANDOM=1; declare -n LC_TIME="a[RANDOM%1]"; echo "$RANDOM"', 0, b"16807\n"),
                ('LC_ALL=C; a=(C); RANDOM=1; declare -n LANG="a[RANDOM%1]"; echo "$RANDOM"', 0, b"16807\n"),
                ('a=(C); LC_ALL=C; f(){ local -n LC_TIME="a[RANDOM%1]"; RANDOM=1; }; f; echo "$RANDOM"',
                 0, b"16807\n")):
            for shell in self.shells_for((5, 3)):
                r = subprocess.run([shell, "-c", source], cwd=self.cwd, env=locale_env, capture_output=True)
                self.assertEqual(r.stderr.count(b"bad_A"), warnings, (shell, source, r))
                if out is not None:
                    self.assertEqual(r.stdout, out, (shell, source, r))
        # Every value is restored before the hooks run, and local scopes keep
        # declaration order: a later LC_TIME hook still sees the saved LC_ALL.
        for source, warnings in (("f(){ local LC_ALL=C LC_TIME=C; }; f", 1),
                                 ("f(){ local LC_TIME=C LC_ALL=C; }; f", 2)):
            for shell in self.shells_for((5, 3)):
                r = subprocess.run([shell, "-c", f"LC_TIME=bad_A; {source}"],
                                   cwd=self.cwd, env=locale_env, capture_output=True)
                self.assertEqual(r.stderr.count(b"bad_A"), warnings, (shell, source, r))
        if sys.platform == "darwin":
            for cmd, expected_out in (
                ("LC_TIME=fr_FR.UTF-8; LC_TIME=bad_A; LC_TIME=C true; printf '%(%B)T\\n' 0", b"January\n"),
                ("LC_TIME=fr_FR.UTF-8; LC_TIME=bad_A; LC_TIME=de_DE.UTF-8 true; printf '%(%B)T\\n' 0", b"Januar\n"),
                ("LC_TIME=fr_FR.UTF-8; LC_TIME=bad_A; f(){ local LC_TIME=de_DE.UTF-8; }; f; printf '%(%B)T\\n' 0",
                 b"Januar\n"),
            ):
                for shell in self.shells_for((5, 3)):
                    r = subprocess.run([shell, "-c", cmd], cwd=self.cwd, env=locale_env, capture_output=True)
                    self.assertEqual((r.returncode, r.stdout, r.stderr.count(b"bad_A")),
                                     (0, expected_out, 2), (shell, cmd, r))
            # Clearing LC_ALL sees the restored LC_TIME, so the LANG base stays.
            for shell in self.shells_for((5, 3)):
                cmd = "LANG=de_DE.UTF-8; LC_TIME=bad_A; LC_TIME=C LC_ALL=C true; printf '%(%B)T\\n' 0"
                r = subprocess.run([shell, "-c", cmd], cwd=self.cwd, env=locale_env, capture_output=True)
                self.assertEqual((r.stdout, r.stderr.count(b"bad_A")), (b"Januar\n", 2), (shell, r))
            # An inherited invalid LC_TIME was never in effect, so restoring it
            # retries with a warning and keeps the temporary locale.
            inherited = dict(locale_env, LC_TIME="bad_A")
            for cmd in ("LC_TIME=fr_FR.UTF-8 true; printf '%(%B)T\\n' 0",
                        "LC_TIME=fr_FR.UTF-8 X=$? true; printf '%(%B)T\\n' 0",
                        "f(){ local LC_TIME=fr_FR.UTF-8; }; f; printf '%(%B)T\\n' 0"):
                for shell in self.shells_for((5, 3)):
                    r = subprocess.run([shell, "-c", cmd], cwd=self.cwd, env=inherited, capture_output=True)
                    self.assertEqual((r.returncode, r.stdout, r.stderr.count(b"bad_A")),
                                     (0, b"janvier\n", 1), (shell, cmd, r))

    def test_intentional_differences_where_bash_53_is_wrong(self):
        # 1. ANSI-C quoting inside associative subscript (GNU Bash 5.3.20 fails with bad substitution).
        r = self.command(TONARI, r"""declare -A H; H[$'a\'b']=1; echo "${H[$'a\'b']}" """)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"1\n", b""))

        # 2. Unbounded function recursion (GNU Bash 5.3.20 crashes with SIGSEGV on macOS arm64).
        r = self.command(TONARI, 'echo() { echo "func-echo"; }; echo')
        self.assertEqual(r.returncode, 1)
        self.assertEqual(r.stdout, b"")
        self.assertIn(b"stack budget", r.stderr)

        # 3. Turkic locale ASCII case conversion (GNU Bash 5.3.20 on macOS prints `I I`).
        env = dict(self.env, LC_ALL="tr_TR.UTF-8")
        r = subprocess.run([TONARI, "-c", 'var=i; echo "${var^}" "${var^^}"'],
                           cwd=self.cwd, env=env, capture_output=True)
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, "İ İ\n".encode("utf-8"), b""))

        # 4. `printf '%S'` / `'%lS'` wide-string formatting (GNU Bash 5.3.20 on macOS hits EILSEQ UB).
        r = self.command(TONARI, "printf '%S\\n' 'AAAA'; printf '%lS\\n' 'AB'")
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"AAAA\nAB\n", b""))

        # 5. `wait` does not leak internal builtin state into the next command's `$(...)` SIGCHLD timing.
        r = self.command(TONARI, 'trap "echo got-chld" CHLD; wait; echo "a=$(echo hi)"')
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"a=hi\ngot-chld\n", b""))

        # 6. `wait %1` removes the completed job consistently on `;` and newline (GNU Bash 5.3.20
        #    keeps it once on `;` and fails on the 3rd wait, but removes it on newline).
        for sep in ("; ", "\n"):
            r = self.command(
                TONARI,
                f'(exit 7) & wait %1; echo "w1=$?"{sep}wait %1 2>/dev/null; echo "w2=$?"{sep}wait %1 2>/dev/null; echo "w3=$?"',
            )
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"w1=7\nw2=127\nw3=127\n", b""), sep)

        # 7. `set -u` scalar `${#a[0]}` matches `${a[0]}` (GNU Bash 5.3.20 aborts with unbound variable).
        r = self.command(TONARI, 'set -u; a=abc; echo "${a[0]}"; echo "${#a[0]}"')
        self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"abc\n3\n", b""))

    def test_terminal(self):
        # Precreate count so ls has the same input regardless of stage launch order.
        for name in ["one", "two", "count"]:
            (self.cwd / name).touch()
        pid, fd = pty.fork()
        if pid == 0:
            try:
                os.chdir(self.cwd)
                os.execve(TONARI, [str(TONARI), "--norc"], self.env)
            finally:
                os._exit(125)
        try:
            self.read_until(fd, PROMPT)
            os.write(fd, b"ls -1 | wc -l > count\n")
            self.read_until(fd, PROMPT)
            self.assertEqual((self.cwd / "count").read_text().strip(), "3")
            os.write(fd, b"printf 'A\\n' |\n")
            self.read_until(fd, b"> ")
            os.write(fd, b"cat\n")
            self.assertIn(b"A\r\n", self.read_until(fd, PROMPT))
            # Wait for the foreground process to start before sending a real Ctrl-C.
            os.write(fd, b"/bin/sh -c 'printf R%sY EAD; exec sleep 20' | cat\n")
            self.read_until(fd, b"READY")
            os.write(fd, b"\x03")
            self.read_until(fd, PROMPT)
            os.write(fd, b"exit\n")
            self.read_until(fd, None)
            _, status = os.waitpid(pid, 0)
            pid = None
            self.assertEqual(os.waitstatus_to_exitcode(status), 130)
        finally:
            if pid is not None:
                try:
                    os.killpg(pid, signal.SIGKILL)
                except ProcessLookupError:
                    pass
                os.waitpid(pid, 0)
            os.close(fd)

    def test_noninteractive_unset_histsize(self):
        # Non-interactive shells with HISTSIZE unset keep unlimited history
        # until set -o history initializes HISTSIZE=500 or a numeric limit is set.
        self.compare(
            'for ((i=1;i<=600;i++)); do history -s "entry-$i"; done; history | wc -l | tr -d " "',
            0, b"600\n",
        )
        self.compare(
            'for ((i=1;i<=600;i++)); do history -s entry "$i"; done; '
            'printf "%s:%s\\n" "$(history | wc -l | tr -d " ")" "$(history 1 | sed -E \'s/^ *[0-9]+ +//\')"',
            0, b"600:entry 600\n",
        )
        (self.cwd / "hist600").write_text("".join(f"line-{i}\n" for i in range(1, 601)))
        self.compare(
            'history -r hist600; history | wc -l | tr -d " "',
            0, b"600\n",
        )
        for cmd, expected, minimum in (
            ('HISTSIZE=abc; for ((i=1;i<=600;i++)); do history -s "e-$i"; done; history | wc -l | tr -d " "', b"600\n", (3, 2)),
            ('HISTSIZE=10; HISTSIZE=abc; for ((i=1;i<=600;i++)); do history -s "e-$i"; done; history | wc -l | tr -d " "', b"10\n", (3, 2)),
            ('HISTSIZE=; for ((i=1;i<=600;i++)); do history -s "e-$i"; done; history | wc -l | tr -d " "', b"600\n", (3, 2)),
            ('HISTSIZE=-1; for ((i=1;i<=600;i++)); do history -s "e-$i"; done; history | wc -l | tr -d " "', b"600\n", (4, 3)),
            ('HISTSIZE=0; for ((i=1;i<=600;i++)); do history -s "e-$i"; done; history | wc -l | tr -d " "', b"0\n", (3, 2)),
            ('HISTSIZE=10 true; for ((i=1;i<=610;i++)); do history -s "e-$i"; done; history | wc -l | tr -d " "', b"610\n", (3, 2)),
            ('set -o history; printf "HS=%s\\n" "${HISTSIZE-unset}"; for ((i=1;i<=600;i++)); do history -s "e-$i"; done; history | wc -l | tr -d " "', b"HS=500\n500\n", (3, 2)),
            ('HISTSIZE=abc; set -o history; printf "HS=%s\\n" "${HISTSIZE-unset}"; for ((i=1;i<=600;i++)); do history -s "e-$i"; done; history | wc -l | tr -d " "', b"HS=abc\n600\n", (3, 2)),
            ('for ((i=0;i<300;i++)); do history -s "a$i"; HISTCONTROL=erasedups history -s "b$i"; done; HISTCONTROL=erasedups history -s "a0"; history | wc -l | tr -d " "', b"600\n", (5, 0)),
        ):
            self.compare(cmd, 0, expected, minimum=minimum)
        # Startup `-o history` initializes HISTSIZE=500 with the allexport state active at `-o history`,
        # even if `+o history` or `-i` is also given, and `SHELLOPTS=history` covers `-i -c`.
        for shell in self.shells_for((3, 2)):
            for args, stdin_bytes, extra_env, expected in (
                (
                    ["--noprofile", "--norc", "-o", "history", "-c",
                     'printf "HS=%s\\n" "${HISTSIZE-unset}"; for ((i=1;i<=505;i++)); do history -s "e-$i"; done; history | wc -l | tr -d " "'],
                    b"", {}, b"HS=500\n500\n",
                ),
                (
                    ["--noprofile", "--norc", "-o", "history", "-c",
                     'history -r hist600; history | wc -l | tr -d " "'],
                    b"", {}, b"500\n",
                ),
                (
                    ["--noprofile", "--norc", "-o", "history"],
                    b'printf "HS=%s\\n" "${HISTSIZE-unset}"\nhistory -r hist600\nhistory | wc -l | tr -d " "\n',
                    {}, b"HS=500\n500\n",
                ),
                (
                    ["--noprofile", "--norc", "-o", "history", "+o", "history", "-c",
                     'printf "HS=%s\\n" "${HISTSIZE-unset}"; for ((i=1;i<=505;i++)); do history -s "e-$i"; done; history | wc -l | tr -d " "'],
                    b"", {}, b"HS=500\n500\n",
                ),
                (
                    ["--noprofile", "--norc", "-o", "history", "+o", "history"],
                    b'printf "HS=%s\\n" "${HISTSIZE-unset}"\nfor ((i=1;i<=505;i++)); do history -s "e-$i"; done\nhistory | wc -l | tr -d " "\n',
                    {}, b"HS=500\n500\n",
                ),
                (
                    ["--noprofile", "--norc", "-i", "-o", "history", "-c",
                     'printf "HS=%s\\n" "${HISTSIZE-unset}"; for ((i=1;i<=505;i++)); do history -s "e-$i"; done; history | wc -l | tr -d " "'],
                    b"", {}, b"HS=500\n500\n",
                ),
                (
                    ["--noprofile", "--norc", "-i", "-c",
                     'printf "HS=%s\\n" "${HISTSIZE-unset}"; for ((i=1;i<=505;i++)); do history -s "e-$i"; done; history | wc -l | tr -d " "'],
                    b"", {"SHELLOPTS": "history"}, b"HS=500\n500\n",
                ),
                (
                    ["--noprofile", "--norc", "-o", "history", "-a", "-c",
                     '/usr/bin/printenv HISTSIZE || echo NOENV'],
                    b"", {}, b"NOENV\n",
                ),
                (
                    ["--noprofile", "--norc", "-a", "-o", "history", "+a", "-c",
                     '/usr/bin/printenv HISTSIZE || echo NOENV'],
                    b"", {}, b"500\n",
                ),
            ):
                env = dict(self.env, **extra_env)
                r = subprocess.run([shell, *args], cwd=self.cwd, env=env, input=stdin_bytes, capture_output=True)
                self.assertEqual((r.returncode, r.stdout), (0, expected), (shell, args, extra_env, r))

    def test_alias_join_complex_quotes(self):
        self.compare('shopt -s expand_aliases\nalias q="echo \\$\'a\\\'b\' #"\nq arg; echo hidden',
                     0, b"a'b\n", minimum=5)
        self.compare('shopt -s expand_aliases\nalias q="echo \\$\'a\\\'b\' <<EOF"\nq\necho hidden\nEOF\necho after',
                     0, b"a'b\nafter\n", minimum=5)

    def test_append_declaration_attributes(self):
        self.compare('declare -n r=x; x=a; declare +n r+=b; r=changed; echo "$x"',
                     0, b"ab\n", minimum=(5, 2))
        self.compare('x=a; set -a; declare +x x+=b; /bin/sh -c \'echo "$x"\'',
                     0, b"ab\n", minimum=(5, 2))
        self.compare('set -a; f(){ local x=a; local +x x+=b; /bin/sh -c \'echo "$x"\'; }; f',
                     0, b"ab\n", minimum=(5, 2))

    def test_braced_substitution_parser_state(self):
        self.compare('echo "${ case x in x) echo esac;; }) echo y;; esac; }"',
                     0, b'esac\n', minimum=(5, 3))
        for arm in ("[[ x && esac ]] && echo yes", "a=(esac abc); echo yes"):
            self.compare('echo "${ case x in x) ' + arm + ';; }) echo y;; esac; }"',
                         0, b"yes\n", minimum=(5, 3))
        self.compare('x=a; echo "${x/${ shopt -s extglob; }\'@(a)\'/X}"',
                     0, b'a\n', minimum=(5, 3))
        self.compare('x=abc; echo "${x#${ shopt -s extglob; }\'@(a)\'}"',
                     0, b'abc\n', minimum=(5, 3))

    def test_overlapping_long_span_rows(self):
        self.env["LC_ALL"] = "en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8"
        self.compare("""shopt -s nocasematch
printf -v p '%033d' 0
printf -v s '%0300d' 0
d=${s/%$p*/X}; echo "${#d}/${d: -1}"
p=kkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkkk
s=K; for ((i=0;i<8;i++)); do s+=$s; done
d=${s/*$p/X}; echo "$d"
d=${s/%$p*/X}; echo "${#d}/${d: -1}"
""", 0, b"1/X\nX\n1/X\n", minimum=(5, 2))

    def test_audit_fixes_2026_12_17(self):
        # 1. lastpipe must not clobber SIGINT traps installed in the final stage.
        for script, expected_rc, expected_out in (
            (
                'shopt -s lastpipe; echo | { trap "echo trapped" INT; }; trap -p INT; kill -INT $$; echo survived',
                0,
                b"trap -- 'echo trapped' SIGINT\ntrapped\nsurvived\n",
            ),
            (
                'shopt -s lastpipe; echo | { trap "" INT; }; kill -INT $$; echo survived',
                0,
                b"survived\n",
            ),
            (
                'shopt -s lastpipe; echo | { trap "echo exited" EXIT; }; kill -INT $$; echo after',
                -signal.SIGINT,
                b"exited\n",
            ),
            (
                'shopt -s lastpipe; echo | { trap "echo trapped" INT; trap - INT; }; trap -p INT; kill -INT $$; echo survived',
                -signal.SIGINT,
                b"",
            ),
        ):
            r = subprocess.run([TONARI, "--noprofile", "--norc", "-c", script], cwd=self.cwd, env=self.env, capture_output=True)
            self.assertEqual((r.returncode, r.stdout), (expected_rc, expected_out), (script, r))

        # 2. dollar_word line continuation keeps heredoc tracking and non-reset LINENO.
        r = subprocess.run([TONARI, "-c", 'echo "${x\\\n:-$(cat <<EOF)}"\nhi\nEOF\n'], cwd=self.cwd, env=self.env, capture_output=True)
        self.assertEqual((r.returncode, r.stdout), (0, b"hi\n"), r)
        r = subprocess.run([TONARI, "-c", '{\n:\n:\necho ${x\\\n:-$(echo $LINENO)}\n}\n'], cwd=self.cwd, env=self.env, capture_output=True)
        self.assertEqual((r.returncode, r.stdout), (0, b"5\n"), r)
        r = subprocess.run([TONARI, "-c", 'f() {\n:\necho "${\\\n echo $LINENO; }"\n}\nf\n'], cwd=self.cwd, env=self.env, capture_output=True)
        self.assertEqual((r.returncode, r.stdout), (0, b"4\n"), r)

        # 3. Array subscript scanning handles backquotes inside double quotes.
        for script in (
            'declare -A a; a["`echo "]"`"]=ok; echo "${a["]"]}"',
            r'''declare -A a; a["`echo \"]\"`"]=ok; echo "${a["]"]}"''',
            'declare -A a; a["]"]=ok; echo "${a["`echo "]"`"]}"',
        ):
            r = subprocess.run([TONARI, "-c", script], cwd=self.cwd, env=self.env, capture_output=True)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, b"ok\n", b""), (script, r))

        # 4. Quoted declaration/eval/let builtins reject compound array assignments.
        for script in (
            "'declare' a=(1 2)",
            r"\declare a=(1 2)",
            "'eval' a=(1 2)",
            "'let' a=(1+2)",
        ):
            r = subprocess.run([TONARI, "-c", script], cwd=self.cwd, env=self.env, capture_output=True)
            self.assertEqual(r.returncode, 2, (script, r))
        r = subprocess.run([TONARI, "-c", "declare -A a; 'declare' a[\"x y\"]=1; echo \"${a[\"x y\"]}\""], cwd=self.cwd, env=self.env, capture_output=True)
        self.assertEqual((r.returncode, r.stdout), (0, b"1\n"), r)

        # 5 & 6. Case modification escapes quoted extglob operators and enables extglob in data subscripts.
        for script, expected in (
            ('k=a; p="@(a)"; echo "${k^\'@(a)\'}" "${k^"$p"}" "${k^@(a)}"', b"a a A\n"),
            ('declare -A a=([Ab]=ok [ab]=no); k=ab; declare -n r=\'a[${k^@(a)}]\'; echo "$r" "${#r}"', b"ok 2\n"),
        ):
            r = subprocess.run([TONARI, "-c", script], cwd=self.cwd, env=self.env, capture_output=True)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, expected, b""), (script, r))

        # 7. Mid-statement LC_ALL updates refresh bracket range collation.
        # musl uses byte ordering in both locales. Use a standalone match
        # as the platform control, with a direct assertion on Darwin.
        match = 'shopt -u globasciiranges; [[ B == [a-c] ]] && echo Y || echo N'
        collated = self.command(TONARI, "LC_ALL=en_US.UTF-8; " + match).stdout
        self.assertIn(collated, (b"Y\n", b"N\n"))
        if sys.platform == "darwin":
            self.assertEqual(collated, b"Y\n")
        for script, expected in (
            ('LC_ALL=C; shopt -u globasciiranges; [[ -z "${ LC_ALL=en_US.UTF-8; }" && B == [a-c] ]] && echo Y || echo N', collated),
            ('LC_ALL=en_US.UTF-8; shopt -u globasciiranges; case "${ LC_ALL=C; }B" in [a-c]) echo Y;; *) echo N;; esac', b"N\n"),
            ('LC_ALL=C; shopt -u globasciiranges; case B in ${ LC_ALL=en_US.UTF-8; }[a-c]) echo Y;; *) echo N;; esac', collated),
        ):
            r = subprocess.run([TONARI, "-c", script], cwd=self.cwd, env=self.env, capture_output=True)
            self.assertEqual((r.returncode, r.stdout, r.stderr), (0, expected, b""), (script, r))

    def read_until(self, fd, marker, *, initial=b""):
        deadline = time.monotonic() + 5
        data = initial
        while marker is None or marker not in data:
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([fd], [], [], remaining)[0]:
                self.fail(f"terminal timeout waiting for {marker!r}: {data!r}")
            try:
                chunk = os.read(fd, 4096)
            except OSError as error:
                if error.errno != errno.EIO:
                    raise
                chunk = b""
            if not chunk:
                self.assertIsNone(marker, data)
                break
            data += chunk
        return data


if __name__ == "__main__":
    unittest.main()

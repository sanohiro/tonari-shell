"""Bounded runtime contract checks. Pass a Tonari or GNU Bash 5.3 executable."""
import argparse
import errno
import os
from pathlib import Path
import select
import signal
import shutil
import statistics
import subprocess
import sys
import tempfile
import time
import unittest


parser = argparse.ArgumentParser()
parser.add_argument("shell", type=Path)
parser.add_argument("--bench", action="store_true")
parser.add_argument("--compare", nargs="*", type=Path, default=[])
options, remainder = parser.parse_known_args()
SHELL = options.shell.resolve()


class Runtime(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.cwd = Path(self.temp.name)
        self.env = {"HOME": self.temp.name, "PATH": "/usr/bin:/bin", "LC_ALL": "C"}

    def run_shell(self, source, *args, posix=False):
        proc = subprocess.run(
            [SHELL, "--noprofile", "--norc", *(["--posix"] if posix else []),
             "-c", source, "shell", *args],
            cwd=self.cwd, env=self.env, capture_output=True, timeout=5,
        )
        return proc.returncode, proc.stdout, proc.stderr

    def test_redirected_failure(self):
        for command in ["((0))", "[[ a = b ]]", "(false)"]:
            with self.subTest(command=command):
                code, out, _ = self.run_shell("set -e; trap 'echo ERR' ERR; " + command + " >out; echo continued")
                redirected = (self.cwd / "out").read_bytes()
                self.assertEqual((code, out, redirected), (1, b"ERR\n", b"") if command == "(false)" else (1, b"", b"ERR\n"))

    def test_redirection_scope(self):
        code, out, err = self.run_shell('x=0; (echo inside) >"f$((x+=1))"; echo "$x"; cat f1; '
                                        '/usr/bin/true >"${ cd /; printf /dev/null; }"; /bin/pwd -P')
        self.assertEqual((code, out.decode().splitlines(), err), (0, ["0", "inside", str(self.cwd.resolve())], b""))

    def test_word_lifetime(self):
        value = "ok"
        for _ in range(12):
            value = "${missing:-" + value + "}"
        self.assertEqual(self.run_shell("f(){ echo " + value + "; }; g(){ f; unset -f f; }; g"), (0, b"ok\n", b""))

    def test_here_flags(self):
        (self.cwd / "flags.py").write_text("import fcntl, os\nprint(bool(fcntl.fcntl(0, fcntl.F_GETFL) & os.O_NONBLOCK))\n")
        source = '"$1" flags.py <<\'END\'\n' + "x" * 65537 + "\nEND\n"
        self.assertEqual(self.run_shell(source, sys.executable), (0, b"False\n", b""))

    def test_hash_and_loop_options(self):
        code, out, _ = self.run_shell(
            "hash ls; PATH=/bin /usr/bin/true; hash -t ls; hash -r ls; hash -t ls; "
            "for i in a; do break --; echo continued; done; declare -i x=2; x+=3 eval 'echo \"$x\"'; echo $x"
        )
        self.assertEqual((code, out), (0, (shutil.which("ls", path=self.env["PATH"]) + "\n5\n2\n").encode()))

    def test_missing_hook_and_flags(self):
        code, out, _ = self.run_shell(
            'case "$(case $- in *c*) echo c;; esac)" in c) echo substitution;; esac; '
            '(case $- in *c*) echo subshell;; esac); unset PATH; '
            'command_not_found_handle(){ echo wrong; }; round3_missing; echo $?'
        )
        self.assertEqual((code, out), (0, b"substitution\nsubshell\n127\n"))

    def test_hash_current_directory(self):
        tools = self.cwd / "tools"
        tools.mkdir()
        (self.cwd / "inner").mkdir()
        (tools / "pick").symlink_to("/bin/echo")
        proc = self.run_shell(
            'PATH=.:$PWD/tools:/bin; pick distant; /bin/ln -s /bin/pwd pick; '
            'hash -t pick; pick; cd inner; hash -t pick'
        )
        self.assertEqual(proc, (0, f"distant\n./pick\n{self.cwd.resolve()}\n{tools.resolve()}/pick\n".encode(), b""))

    def test_explicit_relative_hash(self):
        (self.cwd / "bin").mkdir()
        (self.cwd / "elsewhere").mkdir()
        (self.cwd / "bin" / "echo").symlink_to("/bin/echo")
        result = self.run_shell('hash -p bin/echo testing; cd elsewhere; hash -t testing; cd ..; testing retained')
        self.assertEqual(result, (0, b"bin/echo\nretained\n", b""))

    def test_posix_default_hash_dynamic_redirect(self):
        result = self.run_shell('PATH=/missing; file=/dev/null; X=ok command -p uname >"$file"; echo run=$?; hash -t uname', posix=True)
        self.assertEqual(result[0], 0, result)
        self.assertEqual(result[2], b"")
        self.assertEqual(result[1].splitlines()[0], b"run=0")
        self.assertTrue(result[1].splitlines()[1].endswith(b"/uname"))

    def test_exit_action_redirections(self):
        sh = self.cwd / "sh"
        sh.symlink_to(SHELL)
        reference = subprocess.check_output([SHELL, "--version"], cwd=self.cwd, env=self.env).startswith(b"GNU bash")
        for mode, argv in [("normal", [SHELL]), ("--posix", [SHELL, "--posix"]), ("sh", [sh])]:
            stage_file = mode == "normal" or reference
            callback = "cb(){ echo row; trap 'echo closed' EXIT; }; "
            for reader, suffix, stage in [("mapfile", "", False), ("readarray", " | cat", True)]:
                with self.subTest(mode=mode, reader=reader, suffix=suffix):
                    result = subprocess.run([*argv, "-c", callback + reader + " -tc1 -C cb dst >out <<<one" + suffix],
                                            cwd=self.cwd, env=self.env, capture_output=True, timeout=4)
                    in_file = stage and stage_file
                    self.assertEqual((result.returncode, result.stdout, result.stderr),
                                     (0, b"" if in_file else b"closed\n", b""))
                    self.assertEqual((self.cwd / "out").read_bytes(), b"row\nclosed\n" if in_file else b"row\n")
            named_callback = """shopt -s varredir_close
cb(){ echo row; trap 'echo closed; { echo open >&"$side"; } 2>/dev/null || :' EXIT; }
"""
            reader = "mapfile -tc1 -C cb dst >out {side}>side"
            for source, retained, prior_stdout in [
                (f"printf one | {reader}", stage_file, b""),
                (f"{reader} <<<one & wait $!", stage_file, b""),
                (f"{reader} <<<one", False, b""),
                (f"printf one | {{ {reader}; echo next; }}", False, b"next\n"),
                (f"({reader} <<<one) | cat", False, b""),
                ("(mapfile -tc1 -C cb dst <<<one) >out {side}>side | cat", True, b""),
            ]:
                with self.subTest(mode=mode, source=source):
                    result = subprocess.run([*argv, "-c", named_callback + source], cwd=self.cwd,
                                            env=self.env, capture_output=True, timeout=4)
                    self.assertEqual((result.returncode, result.stderr), (0, b""))
                    self.assertEqual(result.stdout, prior_stdout + (b"" if retained else b"closed\n"))
                    self.assertEqual((self.cwd / "out").read_bytes(), b"row\nclosed\n" if retained else b"row\n")
                    self.assertEqual((self.cwd / "side").read_bytes(), b"open\n" if retained else b"")
            for source, in_file in [
                ("trap 'echo closed' EXIT >out & wait $!", stage_file),
                ("target=out; trap 'echo closed' EXIT >\"$target\" | cat", stage_file),
                ("f(){ trap 'echo closed' EXIT; }; f >out & wait $!", stage_file),
                ("f(){ trap 'echo closed' EXIT; }; f >out | cat", stage_file),
                ("{ trap 'echo closed' EXIT; } >out & wait $!", stage_file),
                ("(trap 'echo closed' EXIT) >out & wait $!", True),
                ("(trap 'echo closed' EXIT) >out | cat", True),
                ("(trap 'echo closed' EXIT >out) | cat", False),
            ]:
                with self.subTest(mode=mode, source=source):
                    result = subprocess.run([*argv, "-c", source], cwd=self.cwd, env=self.env,
                                            capture_output=True, timeout=4)
                    self.assertEqual((result.returncode, result.stderr), (0, b""))
                    self.assertEqual(result.stdout, b"" if in_file else b"closed\n")
                    self.assertEqual((self.cwd / "out").read_bytes(), b"closed\n" if in_file else b"")

    def test_final_mapfile_with_one_spare_fd(self):
        result = subprocess.run([SHELL, "--noprofile", "--norc", "-c", "ulimit -n 4; mapfile -t a 1>&2"],
                                input=b"one\n", cwd=self.cwd, env=self.env, capture_output=True, timeout=4)
        self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"", b""))
        gnu = subprocess.check_output([SHELL, "--version"]).startswith(b"GNU bash")
        for reader in ("mapfile -t", "readarray -n1 -t"):
            (self.cwd / "out").write_bytes(b"previous\n")
            result = subprocess.run([SHELL, "--noprofile", "--norc", "-c", f"ulimit -n 4; {reader} a >out"],
                                    input=b"one\n", cwd=self.cwd, env=self.env, capture_output=True, timeout=4)
            self.assertEqual((self.cwd / "out").read_bytes(), b"", reader)
            # GNU opens the file before attempting to save stdout. Tonari's
            # inert final command can complete the read with this one spare fd.
            if not gnu:
                self.assertEqual((result.returncode, result.stdout, result.stderr), (0, b"", b""), reader)

    def test_subshell_diagnostic_routing(self):
        one = self.run_shell('(: "${absent?one  two}")', posix=True)
        piped = self.run_shell('(: "${absent?one  two}") 2>&1 | cat', posix=True)
        self.assertEqual(one[:2], (1, b""))
        self.assertIn(b"one  two", one[2])
        self.assertEqual((piped[0], piped[2]), (0, b""))
        self.assertIn(b"one  two", piped[1])

    def test_missing_hook_exit(self):
        src = "command_not_found_handle(){ trap 'echo closed' EXIT; echo missing; return 17; }; r3_absent; echo $?"
        self.assertEqual(self.run_shell(src), (0, b"missing\n17\n", b""))

    def test_stage_partial_redirect_failure(self):
        reference = subprocess.check_output([SHELL, "--version"], env=self.env).startswith(b"GNU bash")
        setup = """shopt -s varredir_close
check(){ echo ran >events; { echo ordinary >&8; } 2>/dev/null || :; { echo named >&"$side"; } 2>/dev/null || :; }
"""
        redirects = "8>ordinary {side}>named"
        failed = '>"${ trap check EXIT; echo missing/file; }"'
        events = self.cwd / "events"
        for posix in (False, True):
            # In POSIX mode Tonari restores the command's descriptors before EXIT.
            for source, ran, status, stdout in [
                (f": | : {redirects} {failed}", posix and not reference, 1, b""),
                (f': | : "${{ trap check EXIT; }}" {redirects} >missing/file', posix and not reference, 1, b""),
                (f"true {redirects} {failed}; echo next", True, 0, b"next\n"),
            ]:
                with self.subTest(posix=posix, source=source):
                    events.unlink(missing_ok=True)
                    code, out, err = self.run_shell(setup + source, posix=posix)
                    self.assertEqual((code, out), (status, stdout))
                    self.assertIn(b"missing/file", err)
                    self.assertEqual(events.exists(), ran)
                    self.assertEqual((self.cwd / "ordinary").read_bytes(), b"")
                    self.assertEqual((self.cwd / "named").read_bytes(), b"")

            for operand, status in [("exit 33", 33), ('echo "${unset_name?failure}"', 127)]:
                with self.subTest(posix=posix, operand=operand):
                    events.unlink(missing_ok=True)
                    source = f""": | : {redirects} >"${{ trap 'echo ran >events' EXIT; {operand}; }}" """
                    self.assertEqual(self.run_shell(source, posix=posix)[0], status)
                    self.assertEqual(events.read_bytes(), b"ran\n")

    def test_last_named_fd_in_terminating_stage(self):
        source = """ulimit -n 11; f(){ echo done >&"$side"; }
: | f "${ trap : EXIT; }" >out {side}>side"""
        self.assertEqual(self.run_shell(source), (0, b"", b""))
        self.assertEqual((self.cwd / "side").read_bytes(), b"done\n")

    def test_stage_exit_trap_installation(self):
        for operand, code in [('echo "${missing?stop}"', 127), ("echo out", 0)]:
            for install, expected in [("", b""), ("trap earlier EXIT;", b"earlier\n"),
                                      ("trap later EXIT;", b"later\n")]:
                with self.subTest(operand=operand, install=install):
                    events = self.cwd / "events"
                    events.write_bytes(b"")
                    source = """shopt -s varredir_close
earlier(){ echo earlier >>events; echo earlier >&"$side"; }
later(){ echo later >>events; echo later >&"$side"; }
: | : "${ trap earlier EXIT; }" {side}>side >"${ """ + install + " " + operand + '; }"'
                    self.assertEqual(self.run_shell(source)[0], code)
                    self.assertEqual(events.read_bytes(), expected)
                    self.assertEqual((self.cwd / "side").read_bytes(), expected)

    def test_compound_redirect_failure(self):
        proc = self.run_shell('false | true; ! { echo hidden; } >absent/out; echo "$?/${PIPESTATUS[*]}"')
        reference = subprocess.check_output([SHELL, "--version"], cwd=self.cwd, env=self.env).startswith(b"GNU bash")
        self.assertEqual(proc[:2], (0, b"1/1 0\n" if reference else b"0/1\n"))
        self.assertIn(b"absent/out", proc[2])

    def test_pipeline_compound_redirect_err_context(self):
        reference = subprocess.check_output([SHELL, "--version"], cwd=self.cwd, env=self.env).startswith(b"GNU bash")
        parent = b"parent\n"
        explicit = parent * (2 if reference else 1)
        setup = """set -E
owner=$BASHPID
target=missing/out
trap 'if test "$BASHPID" = "$owner"; then echo parent; else echo child; fi >>events' ERR
"""
        for posix in (False, True):
            for command, status, events in [
                ('{ :; } >opened >missing/out | cat', 0, b""),
                (': | { :; } >opened >"$target"', 1, parent),
                (': | { :; } >opened 2>stage-error >"$target"', 1, parent),
                (': | (:) >opened >"$target"', 1, explicit),
                ('(:) >opened >"$target" | cat', 0, b""),
                ('{ :; } >opened >"$target"', 1, parent),
                ('if : | { :; } >opened >"$target"; then :; fi', 0, b""),
                (': | (:) >opened >"$target" || :', 0, b""),
                ('set -o pipefail; { :; } >opened >"$target" | cat', 1, parent),
                ('set -o pipefail; false | (:) >opened', 1, explicit),
                ('{ { :; } >opened >"$target"; :; } | cat', 0, b"child\n"),
                ('{ :; } >opened >"$target" & wait "$!"', 1, parent),
            ]:
                with self.subTest(posix=posix, command=command):
                    path = self.cwd / "events"
                    path.unlink(missing_ok=True)
                    opened = self.cwd / "opened"
                    opened.unlink(missing_ok=True)
                    result = self.run_shell(setup + command + '; echo "$?"', posix=posix)
                    self.assertEqual(result[:2], (0, f"{status}\n".encode()))
                    if "2>stage-error" in command:
                        self.assertEqual(result[2], b"")
                        self.assertIn(b"missing/out", (self.cwd / "stage-error").read_bytes())
                    elif "missing/out" in command or '"$target"' in command:
                        self.assertIn(b"missing/out", result[2])
                    self.assertEqual(opened.read_bytes(), b"")
                    self.assertEqual(path.read_bytes() if path.exists() else b"", events)

    def test_timing_order(self):
        proc = self.run_shell("TIMEFORMAT=T%0R; trap 'echo ERR >&2' ERR; time false; f(){ time return 4; }; f")
        self.assertEqual(proc, (4, b"", b"ERR\nT0\nERR\n"))

    def test_descriptor_and_wait_errors(self):
        proc = self.run_shell('exec {a[-9]}>/dev/null')
        self.assertEqual(proc[:2], (1, b""))
        self.assertIn(b"a[-9]: bad array subscript", proc[2])
        self.assertIn(b"a[-9]: cannot assign fd to variable", proc[2])
        proc = self.run_shell('wait -n word; wait -p; readonly result=1; wait -p result')
        for match in [b"job specification requires leading", b"not a pid", b"option requires an argument", b"cannot unset: readonly variable"]:
            self.assertIn(match, proc[2])

    def test_exec_shell_paths(self):
        self.assertEqual(self.run_shell("hash -p /bin/echo greeting; exec greeting hello"), (0, b"hello\n", b""))
        code, out, err = self.run_shell("exec .//bin/echo from-root")
        self.assertEqual((code, out), (127, b""))
        self.assertIn(b"bin/echo", err)
        (self.cwd / "bin").mkdir()
        (self.cwd / "bin" / "echo").symlink_to("/bin/echo")
        self.assertEqual(self.run_shell("exec .//bin/echo local"), (0, b"local\n", b""))

    def test_environment_cache_inputs(self):
        source = """export R3X=a; f(){ local -x R3X=b; R3Y=s /usr/bin/env | grep '^R3X='; }; f;
R3Y=s /usr/bin/env | grep '^R3X='; R3X=c; echo "$(R3Y=s /usr/bin/env | grep '^R3X=')"
"""
        self.assertEqual(self.run_shell(source), (0, b"R3X=b\nR3X=a\nR3X=c\n", b""))

    def test_capture_descriptor_lifetime(self):
        # A persistent descriptor can outlive the capture which created it.
        source = 'x=${ exec 8>&1; printf one; }; y=${ printf two; }; echo later >&8; echo "$x/$y"'
        self.assertEqual(self.run_shell(source), (0, b"one/two\n", b""))

    def test_redirect_operand_labels(self):
        source = 'fd=9; echo hidden >&$fd; f="two names"; : >$f; exec {w}>&foo'
        code, out, err = self.run_shell(source)
        self.assertEqual((code, out), (1, b""))
        self.assertIn(b"$fd: Bad file descriptor", err)
        self.assertIn(b"$f: ambiguous redirect", err)
        self.assertIn(b"w: ambiguous redirect", err)

    def test_async_function_definition_redirect(self):
        self.env["SHLVL"] = "3"
        for target in ["file", '"$target"']:
            source = 'target=file; f(){ :; printenv SHLVL; } >' + target + '; f & wait; cat file; f; cat file'
            self.assertEqual(self.run_shell(source), (0, b"3\n4\n", b""))

    def test_completed_stopped_job_markers(self):
        helper = self.cwd / "pause.py"
        helper.write_text("import os, signal\nprint('ready', flush=True)\nos.kill(os.getpid(), signal.SIGSTOP)\n")
        (self.cwd / "sibling.py").write_text(
            "import os, time\n"
            "for _ in range(100):\n"
            "    if os.path.exists('release'): break\n"
            "    time.sleep(.015)\n"
        )
        poll = 'for ((i=0;i<100;i++)); do kill -0 "$child" 2>/dev/null || break; sleep .015; done; '
        for sibling_first, marker in [(True, b"[2] "), (False, b"[2]+")]:
            with self.subTest(sibling_first=sibling_first):
                (self.cwd / "release").unlink(missing_ok=True)
                sibling = ': >release; child=$q; ' + poll
                stopper = 'kill -CONT "$p"; child=$p; ' + poll
                source = ('set -m; "$1" pause.py & p=$!; "$1" sibling.py & q=$!; '
                          'wait %1 2>/dev/null; jobs >initial; ')
                source += sibling + stopper if sibling_first else stopper + sibling
                code, out, err = self.run_shell(source + 'jobs; wait', sys.executable)
                self.assertEqual((code, err), (0, b""))
                rows = [line[:4] for line in out.splitlines() if line.startswith(b"[")]
                self.assertEqual(rows, [b"[1] ", marker])

    def test_pending_and_nested_signals(self):
        (self.cwd / "signals.py").write_text(
            "import os, signal\n"
            "for sig in sorted((signal.SIGUSR1, signal.SIGUSR2), reverse=True):\n"
            "    os.kill(os.getppid(), sig)\n"
        )
        source = """trap 'echo u1-start; echo u1-end' USR1
trap 'echo u2-start; echo u2-end' USR2
"$1" signals.py; echo done"""
        names = [name for _, name in sorted([(signal.SIGUSR1, "u1"), (signal.SIGUSR2, "u2")])]
        expected = "".join(f"{name}-start\n{name}-end\n" for name in names) + "done\n"
        self.assertEqual(self.run_shell(source, sys.executable), (0, expected.encode(), b""))
        source = """trap 'echo start; kill -USR2 $$; echo resumed' USR1
trap 'echo nested' USR2
kill -USR1 $$; echo done"""
        self.assertEqual(self.run_shell(source), (0, b"start\nnested\nresumed\ndone\n", b""))

    def test_multiline_trap_state(self):
        source = "trap 'echo started\necho $LINENO\necho finished' USR1; kill -USR1 $$; kill -USR1 $$"
        code, out, err = self.run_shell(source)
        self.assertEqual((code, err), (0, b""))
        self.assertEqual(out.splitlines()[::3], [b"started", b"started"])
        self.assertEqual(out.splitlines()[2::3], [b"finished", b"finished"])
        source = "f(){ shopt -s expand_aliases; alias note='echo alias'; }; trap 'f\nnote' USR1; kill -USR1 $$"
        self.assertEqual(self.run_shell(source), (0, b"alias\n", b""))

    def test_enoexec_after_local_image_removal(self):
        # Remove only the disposable copy created for this test. The running
        # interpreter and its input script are otherwise ordinary user files.
        image = self.cwd / "local-shell"
        shutil.copyfile(SHELL, image)
        image.chmod(0o755)
        script = self.cwd / "plain"
        script.write_text('echo "script:$BASH_SUBSHELL"; hash -t marker 2>/dev/null; :\n')
        script.chmod(0o755)
        action = 'hash -p /bin/echo marker; trap : USR1; echo ready; read go; ./plain; (./plain)'
        with subprocess.Popen([image, "--noprofile", "--norc", "-c", action], cwd=self.cwd, env=self.env,
                              stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
            self.assertTrue(select.select([proc.stdout], [], [], 3)[0])
            self.assertEqual(proc.stdout.readline(), b"ready\n")
            image.unlink()
            out, err = proc.communicate(b"go\n", timeout=4)
            if sys.platform == "darwin" or "bash" in SHELL.name:
                self.assertEqual((proc.returncode, out, err), (0, b"script:0\n/bin/echo\nscript:1\n/bin/echo\n", b""))
            else:
                # Linux can execute the old image directly via /proc/self/exe.
                self.assertEqual((proc.returncode, err), (0, b""))
                self.assertEqual(out.count(b"script:"), 2)

    def test_blocking_redirect_trap(self):
        gate = self.cwd / "gate"
        os.mkfifo(gate)
        for mode in ["resume", "exit"]:
            action = "echo handled" if mode == "resume" else "echo handled; exit 9"
            source = f"trap '{action}' USR1; echo ready; read -r value <gate; echo read=$value"
            with subprocess.Popen([SHELL, "--noprofile", "--norc", "-c", source], cwd=self.cwd,
                                  env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as proc:
                try:
                    self.assertTrue(select.select([proc.stdout], [], [], 3)[0])
                    self.assertEqual(proc.stdout.readline(), b"ready\n")
                    time.sleep(.06)
                    proc.send_signal(signal.SIGUSR1)
                    self.assertTrue(select.select([proc.stdout], [], [], 2)[0])
                    self.assertEqual(proc.stdout.readline(), b"handled\n")
                    if mode == "resume":
                        deadline = time.monotonic() + 2
                        while True:
                            try:
                                writer = os.open(gate, os.O_WRONLY | os.O_NONBLOCK)
                                break
                            except OSError as error:
                                if error.errno != errno.ENXIO or time.monotonic() >= deadline:
                                    raise
                                time.sleep(.01)
                        with os.fdopen(writer, "wb") as stream:
                            stream.write(b"value\n")
                    out, err = proc.communicate(timeout=2)
                    self.assertEqual((proc.returncode, out, err), (0, b"read=value\n", b"") if mode == "resume" else (9, b"", b""))
                finally:
                    if proc.poll() is None:
                        proc.kill()
                        proc.wait(timeout=2)

    def test_wait_once(self):
        # The child outlives registration. An ordinary wait may still retrieve its code.
        code, out, _ = self.run_shell('(sleep 0.05; exit 17) & p=$!; wait -n "$p"; echo $?; '
                                       'wait -n "$p"; echo $?; wait "$p"; echo $?')
        expected = b"17\n17\n17\n" if "bash" in SHELL.name else b"17\n127\n17\n"
        self.assertEqual((code, out), (0, expected))

    def test_substitution_wait_event_and_status(self):
        source = 'exec 8< <(sleep .06; exit 7); p=$!; wait -n -p got "$p"; echo "$?:$((p==got))"; wait "$p"; echo $?'
        self.assertEqual(self.run_shell(source)[:2], (0, b"7:1\n7\n"))

    def test_timing_and_signal_names(self):
        code, out, err = self.run_shell('kill -l DEBUG ERR RETURN; trap -p SIGEXIT; TIMEFORMAT=%6R; time :')
        self.assertEqual(code, 0)
        sigs = 32 if sys.platform == "darwin" else 65
        self.assertEqual(out.decode().splitlines(), list(map(str, range(sigs, sigs + 3))))
        self.assertIn(b"invalid signal", err)
        self.assertRegex(err, rb"\d+\.\d{6}\n$")

    def test_nested_substitution_endpoint(self):
        self.assertEqual(self.run_shell('f(){ cat <(cat "$1"); }; f <(echo ok)'), (0, b"ok\n", b""))

    def test_cooperative_interrupt(self):
        helper = self.cwd / "child.py"
        helper.write_text(
            "import os, signal, sys, time\n"
            "signal.signal(signal.SIGINT, (lambda *args: sys.exit(0)) if sys.argv[1] == 'catch' else signal.SIG_DFL)\n"
            "print(os.getpid(), flush=True)\n"
            "time.sleep(0.8)\n"
        )
        # Signal only the two positive PIDs belonging to this test. The child
        # finishes on its own even if the interpreter exits before waiting.
        for mode, posix in [("catch", False), ("default", False), ("catch", True)]:
            with self.subTest(mode=mode, posix=posix):
                argv = [SHELL, "--noprofile", "--norc", *(["--posix"] if posix else []), "-c",
                        '"$1" child.py "$2"; echo after:$?', "shell", sys.executable, mode]
                with subprocess.Popen(argv, cwd=self.cwd, env=self.env, stdout=subprocess.PIPE, stderr=subprocess.PIPE) as p:
                    self.assertTrue(select.select([p.stdout], [], [], 3)[0])
                    child = int(p.stdout.readline())
                    self.assertGreater(child, 1)
                    p.send_signal(signal.SIGINT)
                    os.kill(child, signal.SIGINT)
                    out, _ = p.communicate(timeout=3)
                if mode == "catch" and (not posix or "bash" in SHELL.name):
                    self.assertEqual((p.returncode, out), (0, b"after:0\n"))
                else:
                    self.assertIn(p.returncode, (-signal.SIGINT, 128 + signal.SIGINT))
                    self.assertEqual(out, b"")

    def test_quit_mode(self):
        # A helper inspects the shell after SIGQUIT and records its own normal
        # completion. The shell under test is the helper's immediate parent.
        (self.cwd / "quit.py").write_text("import os, signal\nos.kill(os.getppid(), signal.SIGQUIT)\n")
        for posix in [True, False]:
            code, out, _ = self.run_shell('ulimit -c 0; "$1" quit.py; echo after', sys.executable, posix=posix)
            if posix and "bash" not in SHELL.name:
                self.assertIn(code, (-signal.SIGQUIT, 128 + signal.SIGQUIT))
            else:
                self.assertEqual((code, out), (0, b"after\n"))


if __name__ == "__main__":
    if options.bench:
        test = Runtime()
        test.setUp()
        try:
            shells = [SHELL, *(shell.resolve() for shell in options.compare)]
            cases = {
                "word": 'f(){ : "${x:-${y:-${z:-value}}}"; }; for ((i=0;i<4000;i++)); do f; done',
                "jobs": 'coproc C { read -r line; }; for ((i=0;i<6000;i++)); do :; done; echo done >&"${C[1]}"; wait',
                "redirect": 'for ((i=0;i<1500;i++)); do printf -v v$i %d "$i"; done; for ((i=0;i<20;i++)); do /usr/bin/true >"f$((x+=1))"; done; test "${x-}" = ""',
                "environment": 'for ((i=0;i<120;i++)); do export r3v$i=$i; done; for ((i=0;i<20;i++)); do R3=ok /usr/bin/true; done',
                "multiline trap": "trap ':\n:\n:\n:\n:' DEBUG; for ((i=0;i<600;i++)); do :; done",
                "EXIT": 'trap : EXIT; for ((i=0;i<20;i++)); do (:); done',
            }
            for name, source in cases.items():
                samples = {shell: [] for shell in shells}
                for index in range(10):
                    start_index = index % len(shells)
                    for shell in shells[start_index:] + shells[:start_index]:
                        SHELL = shell
                        start = time.perf_counter()
                        code, _, err = test.run_shell(source)
                        elapsed = 1000 * (time.perf_counter() - start)
                        if code or err:
                            raise RuntimeError((shell, code, err))
                        if index:
                            samples[shell].append(elapsed)
                for shell in shells:
                    print(f"{name} {shell} {statistics.median(samples[shell]):.3f} ms")
        finally:
            test.doCleanups()
    else:
        unittest.main(argv=[sys.argv[0], *remainder])

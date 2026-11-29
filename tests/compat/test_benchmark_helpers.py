"""Exercise native audit helpers through the same executables used by CI."""
import os
from pathlib import Path
import subprocess
import tempfile
import unittest


ROOT = Path(__file__).resolve().parents[2]


class BenchmarkHelpers(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        temporary = tempfile.TemporaryDirectory()
        cls.addClassCleanup(temporary.cleanup)
        cls.work = Path(temporary.name)
        for name in ("configure-clock", "oils-argv", "oils-printenv"):
            subprocess.run(["cc", "-O2", ROOT / "tools" / "ci" / (name + ".c"),
                            "-o", cls.work / name], check=True)

    def test_clock_validates_the_log_before_running_the_child(self):
        clock = self.work / "configure-clock"
        log = self.work / "measurements"
        marker = self.work / "child-ran"
        command = [clock, "/bin/sh", "-c", 'echo ok > "$1"; exit 7', "sh", marker]
        for value in (None, "", str(log)):
            env = {} if value is None else {"CONFIGURE_CLOCK_LOG": value}
            self.assertEqual(subprocess.run(command, env=env).returncode, 125)
            self.assertFalse(marker.exists())
        log.touch()
        self.assertEqual(subprocess.run(command, env={"CONFIGURE_CLOCK_LOG": str(log)}).returncode, 7)
        self.assertEqual(marker.read_bytes(), b"ok\n")
        name, start, end, user, system = log.read_text().split()
        self.assertEqual(name, "/bin/sh")
        self.assertLessEqual(int(start), int(end))
        self.assertGreaterEqual(min(int(user), int(system)), 0)

    def test_clock_roundtrip_requires_only_its_output_descriptor(self):
        clock = self.work / "configure-clock"
        command = ["/bin/sh", "-c", 'exec 7>&1; exec "$1" --roundtrip', "sh", clock]
        result = subprocess.run(command, env={}, capture_output=True, check=True)
        entered, leaving = map(int, result.stdout.split())
        self.assertLessEqual(entered, leaving)
        self.assertEqual(result.stderr, b"")

    def test_oils_helpers_report_buffered_output_errors(self):
        with open(os.devnull, "rb") as unwritable:
            for name, args, expected in [
                ("oils-argv", ["a b", "c"], b"['a b', 'c']\n"),
                ("oils-printenv", ["VAR", "UNSET"], b"abc\nNone\n"),
            ]:
                command = [self.work / name, *args]
                env = {"VAR": "abc"}
                self.assertEqual(subprocess.check_output(command, env=env), expected)
                self.assertNotEqual(subprocess.run(command, stdout=unwritable, env=env).returncode, 0)


class BenchmarkProtocols(unittest.TestCase):
    def test_post64_bad_marker_stops_descendants(self):
        import runpy
        import time

        sample = runpy.run_path(str(ROOT / 'tools/ci/post64.py'))['sample']
        with tempfile.TemporaryDirectory() as directory:
            script = Path(directory) / 'bad-marker.sh'
            marker = script.with_name('leaked')
            script.write_text('(sleep .5; echo leaked > leaked) & printf X; wait\n')
            with self.assertRaisesRegex(RuntimeError, 'ready marker'):
                sample('/bin/bash', script, {'PATH': '/bin:/usr/bin', 'HOME': directory})
            time.sleep(.6)
            self.assertFalse(marker.exists())

    def test_partial_ready_line_times_out_and_releases_descendant(self):
        import fcntl
        import shlex
        import sys
        from audit import Audit

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            lock = root / "held"
            lock.touch()
            # Keep stdout open in a separate process after the partial marker.
            keeper = root / "keeper.py"
            keeper.write_text("import fcntl, sys, time\n"
                              "with open(sys.argv[1], 'r+b') as f:\n"
                              "    fcntl.flock(f, fcntl.LOCK_EX)\n"
                              "    print('partial', end='', flush=True)\n"
                              "    time.sleep(6)\n")
            command = shlex.join([sys.executable, str(keeper), str(lock)]) + " & wait"
            audit = Audit(Path("/bin/bash"), Path("/bin/bash"), root)
            result = audit.call(0, ["-c", ":"], timing="started", before_ready=command)
            self.assertTrue(result.timeout)
            self.assertLess(result.ns, 5_500_000_000)
            with lock.open("rb") as handle:
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
            next_result = audit.call(0, ["-c", "printf next"], timing="started")
            self.assertEqual((next_result.code, next_result.out, next_result.timeout), (0, b"next", False))

    def test_dialogue_fields_and_witness_routing(self):
        from types import SimpleNamespace
        from unittest.mock import Mock, patch
        from audit import Audit
        import bench
        from terminal import dialogue_field

        self.assertEqual(dialogue_field(b"x\0y\0z\0", "completion", 1, "COMP_WORDS"), b"y\0z\0")
        self.assertEqual(dialogue_field(b"x\0", "READLINE", 1, "READLINE_POINT"), b"no field")
        self.assertEqual(dialogue_field(b"x\0\0", "READLINE", 1, "READLINE_POINT"), b"")
        self.assertEqual(dialogue_field(b"no initial prompt", "COLUMNS", 1, "LINES"), b"no initial prompt")
        self.assertEqual(dialogue_field(b"97,33", "COLUMNS", 1, "LINES"), b"33")
        with tempfile.TemporaryDirectory() as directory:
            audit = Audit(Path("/bin/bash"), Path("/bin/sh"), Path(directory))
            cli = SimpleNamespace(reference_major=3)
            with patch.object(bench, "dialogue", return_value=b"97,33"):
                self.assertTrue(bench.sample(audit, dict(dialogue="COLUMNS", item="LINES",
                                                         field=1, expected=b"33".hex()),
                                              0, "whole", cli, None)[0])
            for index, shell in enumerate(audit.shells):
                for name, method, extra in (
                        ("repeat last argument", "check_last_arg", ()),
                        ("undo line edits", "check_undo_line", ()),
                        ("prefix history arrows", "check_prefix_history", (index == 0,)),
                        ("interactive alias and signal", "check_interactive_alias_and_interrupt_trap", (index == 0,))):
                    test = Mock()
                    self.assertTrue(bench.sample(audit, {"pty_test": name}, index, "whole", cli, lambda: test)[0])
                    getattr(test, method).assert_called_once_with(shell, *extra)
                    test.doCleanups.assert_called_once()

    def test_pipe_marker_handles_split_lines_and_bounded_partial_output(self):
        import sys
        import time

        # tools/bench.py and tests/compat/bench.py have different entry points.
        sys.path.append(str(ROOT / "tools"))
        self.addCleanup(sys.path.pop)
        from bench_io import expect_line, sample_process

        with sample_process(["/bin/sh", "-c", 'printf re; sleep .05; printf "ady\\n"'],
                            stdout=subprocess.PIPE) as child:
            expect_line(child.stdout, b"ready\n", timeout=2)
            self.assertEqual(child.wait(timeout=2), 0)
        with self.assertRaises(EOFError):
            with sample_process(["/bin/sh", "-c", "exit 12"], stdout=subprocess.PIPE) as child:
                expect_line(child.stdout, b"ready\n")
        start = time.monotonic()
        with self.assertRaises(TimeoutError):
            with sample_process(["/bin/sh", "-c", 'printf partial; sleep 6 & wait'],
                                stdout=subprocess.PIPE) as child:
                expect_line(child.stdout, b"ready\n", timeout=.1)
        self.assertLess(time.monotonic() - start, 4)

    def test_c_control_labels_match_supported_script_timing(self):
        import sys

        with tempfile.TemporaryDirectory() as directory:
            control = Path(directory) / "control"
            subprocess.run(["cc", "-O2", ROOT / "tools/bench_spawn.c", "-o", control], check=True)
            for mode in ("syntax", "sourced", "started"):
                result = subprocess.run([sys.executable, ROOT / "tools/bench_scripts.py", "/bin/bash",
                                         "--case", "r7-control-source", "--runs", "1", "--spawn-control",
                                         control, "--timing", mode], capture_output=True, timeout=30, check=True)
                self.assertEqual(b"Direct C" in result.stdout, mode == "started", result.stdout)

    def test_concurrent_staging_and_following_update(self):
        import shutil

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            executable = root / "shell"
            executable.write_text("#!/bin/sh\necho installed\n")
            executable.chmod(0o755)
            bin_dir = root / "helpers"
            bin_dir.mkdir()
            sync_ln = bin_dir / "ln"
            sync_ln.write_text("#!/bin/sh\n"
                               'touch "$GATE/$PARTICIPANT"\n'
                               'for n in 1 2 3 4 5 6 7 8 9 10; do\n'
                               '    if test -e "$GATE/one" && test -e "$GATE/two"; then break; fi\n'
                               '    sleep .05\n'
                               "done\n" + 'exec "$REAL_LN" "$@"\n')
            sync_ln.chmod(0o755)
            env = dict(os.environ, GATE=directory, REAL_LN=shutil.which("ln"),
                       PATH=f"{bin_dir}:{os.environ['PATH']}")
            command = [ROOT / "tools/stage.sh", executable, root / "prefix"]
            with subprocess.Popen(command, env=dict(env, PARTICIPANT="one")) as first:
                second = subprocess.run(command, env=dict(env, PARTICIPANT="two"), timeout=5)
                self.assertEqual((first.wait(timeout=5), second.returncode), (0, 0))
            self.assertEqual(subprocess.check_output([root / "prefix/bin/tonari"]), b"installed\n")
            self.assertEqual(subprocess.run(command).returncode, 0)

    def test_read_n_detects_a_reader_that_consumed_no_bytes(self):
        import sys

        with tempfile.TemporaryDirectory() as directory:
            shell = Path(directory) / "wrong-read"
            shell.write_text("#!/bin/sh\n"
                             "sed 's/IFS= read -r -N [0-9][0-9]* v/v=/' script >wrong-script\n"
                             "exec /bin/sh wrong-script\n")
            shell.chmod(0o755)
            result = subprocess.run([sys.executable, ROOT / "tools/bench_streams.py", shell,
                                     "--runs", "1", "--case", "read -N", "--sizes", "5"],
                                    capture_output=True, timeout=5)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn(b"incorrect output", result.stderr)

    def test_configured_release_target_directory(self):
        import platform
        import shutil

        if not shutil.which("cargo") or not shutil.which("rustc"):
            self.skipTest("requires a Rust toolchain")
        machine = platform.machine()
        if platform.system() == "Linux" and machine in ("x86_64", "aarch64"):
            target = f"{machine}-unknown-linux-musl"
            libdir = subprocess.check_output(["rustc", "--print", "target-libdir", "--target", target],
                                             text=True).strip()
            if not Path(libdir).is_dir():
                self.skipTest(f"requires the {target} Rust target")
        elif (platform.system(), machine) != ("Darwin", "arm64"):
            self.skipTest("requires a supported native shipping host")
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "tools").mkdir()
            (root / "src").mkdir()
            script = root / "tools/build-release.sh"
            shutil.copy(ROOT / "tools/build-release.sh", script)
            (root / "src/main.rs").write_text('fn main() { println!("configured"); }\n')
            (root / "Cargo.toml").write_text('[package]\nname="tonari"\nversion="0.1.0"\nedition="2021"\n')
            env = {k: v for k, v in os.environ.items() if k not in ("CARGO_TARGET_DIR", "CARGO_BUILD_TARGET_DIR")}
            env["CARGO_NET_OFFLINE"] = "true"
            subprocess.run(["cargo", "generate-lockfile", "--offline"], cwd=root, env=env, check=True)
            target_dir = root / "target with spaces"
            for options in (["--config", f'build.target-dir="{target_dir}"'], ["--target-dir", target_dir]):
                result = subprocess.run([script, "--host-toolchain", *options], cwd=root, env=env,
                                        capture_output=True, text=True, timeout=40)
                self.assertEqual(result.returncode, 0, result.stderr)
                binary = (root / result.stdout.strip()).resolve()
                self.assertIn(target_dir.resolve(), binary.parents)
                self.assertEqual(subprocess.check_output([binary]), b"configured\n")

    def test_partial_nvm_download_is_retried(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            fake_curl = root / "curl"
            fake_curl.write_text('#!/bin/sh\nfor file; do :; done\n'
                                 'echo attempt >> "$ATTEMPTS"\nprintf partial > "$file"\nexit 18\n')
            fake_curl.chmod(0o755)
            env = dict(os.environ, BENCH_PYTHON="/usr/bin/true", ATTEMPTS=str(root / "fetches"),
                       PATH=f"{root}:{os.environ['PATH']}")
            env.pop("BENCH_NVM_SCRIPT", None)
            out = root / "results"
            cmd = ["/bin/bash", ROOT / "tools/ci/size-performance.sh",
                   "/bin/bash", "/bin/bash", "/bin/bash", out]
            for attempt in (1, 2):
                result = subprocess.run(cmd, cwd=root, env=env, capture_output=True, timeout=8)
                self.assertEqual(result.returncode, 18, result.stderr)
                self.assertEqual(len((root / "fetches").read_text().splitlines()), attempt)
                self.assertFalse((out / "nvm.sh").exists())
                self.assertEqual(list(out.glob(".nvm.*")), [])

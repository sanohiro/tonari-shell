"""Pin the Pnut result policy without downloading or building a compiler."""

import subprocess
import sys
import unittest
from pathlib import Path
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
import bench_pnut as pnut


class PnutTests(unittest.TestCase):
    def setUp(self):
        self.files = [Path(name) for name in (*pnut.BYTE_CASES, pnut.DISABLED)]
        lines = [f"{name}: ❌ Test failed (output mismatch)" for name in pnut.BYTE_CASES]
        lines.append(f"{pnut.DISABLED}: ⚠️  Test disabled (Expected to fail)")
        for index in range(105):
            path = Path(f"tests/{index}.c")
            self.files.append(path)
            suffix = " (compilation failed as expected)" if index < 27 else ""
            lines.append(f"{path}: ✅ Test passed{suffix}")
        self.result = subprocess.CompletedProcess([], 2, "\n".join(lines).encode())
        self.data = {
            Path(name).with_suffix(ext): value
            for name, pair in pnut.BYTE_CASES.items()
            for ext, value in zip((".output", ".err"), pair)
        }

        for index, path in enumerate(self.files[3:]):
            self.data[path] = b"// expect_comp_failure" if index < 27 else b""
            self.data[path.with_suffix(".err")] = b""

    def check(self):
        with patch.object(Path, "read_bytes", lambda path: self.data[path]):
            pnut.check_upstream(self.result, self.files)

    def test_exact_inventory(self):
        self.check()
        self.result.returncode = 0
        with self.assertRaises(RuntimeError):
            self.check()

    def test_reject_new_failure_and_timeout(self):
        for before in (b"Test passed", b"Test failed (output mismatch)"):
            with patch.object(self.result, "stdout", self.result.stdout.replace(before, b"timeout", 1)):
                with self.assertRaises(RuntimeError):
                    self.check()

    def test_reject_diagnostic_on_success(self):
        self.data[self.files[-1].with_suffix(".err")] = b"unexpected diagnostic"
        with self.assertRaises(RuntimeError):
            self.check()

    def test_reject_changed_bytes(self):
        self.data[next(iter(self.data))] = b""
        with self.assertRaises(RuntimeError):
            self.check()

    def test_timing_requires_correct_output_status_and_diagnostics(self):
        for args in (["-c", "echo wrong"], ["-c", "exit 1"], ["-c", "echo bad >&2"]):
            with self.assertRaises(RuntimeError):
                pnut.run_checked("/bin/sh", args, b"", {})


if __name__ == "__main__":
    unittest.main()

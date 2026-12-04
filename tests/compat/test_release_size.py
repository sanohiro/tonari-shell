"""Coverage for package limits and native PR size advisories."""

from pathlib import Path
import runpy
import subprocess
import sys
import tempfile
import unittest

SCRIPT = Path(__file__).resolve().parents[2] / "tools/ci/release-size.py"
release_size = runpy.run_path(str(SCRIPT))


class ReleaseSizeTests(unittest.TestCase):
    def test_package_limits_inclusive(self):
        with tempfile.TemporaryDirectory() as directory:
            binary = Path(directory) / "bash"
            for system, limit in (("Darwin", 2_500_000), ("Linux", 3_000_000)):
                for size in (limit - 1, limit, limit + 1):
                    with self.subTest(system=system, size=size):
                        with binary.open("wb") as output:
                            output.truncate(size)
                        result = subprocess.run([sys.executable, SCRIPT, "check", system, binary],
                                                capture_output=True, text=True)
                        self.assertEqual(result.returncode, int(size > limit), result.stderr)
                        if size > limit:
                            self.assertIn(f"{limit:,}-byte release limit", result.stderr)
                            self.assertIn(f"{size:,} bytes", result.stderr)

    def test_cap_boundaries(self):
        # Input sizes are offsets from the actual cap. A small improvement
        # still needs an overage advisory until the executable is within budget.
        cases = [
            (-1, 0, None), (1, 0, None), (0, 1, "crosses"),
            (12, 13, "remains above"), (12, 11, "remains above"),
            (12, 12, "remains above"),
        ]
        for target, limits in release_size["SIZE_TARGETS"].items():
            cap = limits["cap"]
            for old, new, reason in cases:
                with self.subTest(target=target, old=old, new=new):
                    report, warning = release_size["pr_size_report"](
                        (target, cap + old, 120), (target, cap + new, 117), "base", "merge")
                    self.assertIn(f"| {cap + old:,} | {cap + new:,} | {new - old:+,d} |", report)
                    self.assertIn("| 120 | 117 | -3 |", report)
                    hard = release_size["RELEASE_LIMITS"][limits["system"]]
                    self.assertIn(f"Headroom to {hard:,}-byte release limit", report)
                    self.assertIn(f"(negative = over) | {-old} | {-new} |", report)
                    self.assertIn(f"{limits['goal']:,}-byte goal", report)
                    if reason is None:
                        self.assertIsNone(warning)
                    else:
                        self.assertIn(reason, warning)
                        self.assertIn(f"by {new:,} bytes", warning)


if __name__ == "__main__":
    unittest.main()

"""Coverage for advisory size boundaries on both native release targets."""

from pathlib import Path
import runpy
import unittest

release_size = runpy.run_path(str(Path(__file__).resolve().parents[2] / "tools/ci/release-size.py"))


class ReleaseSizeTests(unittest.TestCase):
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
                    self.assertIn(f"maintenance cap | {max(0, old)} | {max(0, new)} |", report)
                    self.assertIn(f"{limits['goal']:,}-byte goal", report)
                    if reason is None:
                        self.assertIsNone(warning)
                    else:
                        self.assertIn(reason, warning)
                        self.assertIn(f"by {new:,} bytes", warning)


if __name__ == "__main__":
    unittest.main()

"""Record per-test peaks of reaped children, including pre-exec launcher RSS on Linux."""
import argparse
import csv
import os
from pathlib import Path
import runpy
import sys
import unittest


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("shell", type=Path)
    cli.add_argument("output", type=Path)
    args = cli.parse_args()
    runner_pid = os.getpid()
    peaks = []
    with args.output.open("w") as output:
        log = csv.writer(output, delimiter="\t")
        log.writerow(["test", "result", "reaped_children", "max_child_rss_KiB"])

        def observed_wait(pid, options):
            child, status, usage = os.wait4(pid, options)
            if child > 0 and (os.WIFEXITED(status) or os.WIFSIGNALED(status)) and os.getpid() == runner_pid:
                peaks.append(usage.ru_maxrss // (1024 if sys.platform == "darwin" else 1))
            return child, status

        class Result(unittest.TextTestResult):
            def startTest(self, test):
                peaks.clear()
                self.counts = (len(self.skipped), len(self.failures), len(self.errors))
                super().startTest(test)

            def stopTest(self, test):
                status = "pass"
                records = (("skip", self.skipped), ("failure", self.failures), ("error", self.errors))
                for (label, results), before in zip(records, self.counts):
                    if len(results) > before:
                        status = label
                log.writerow([test.id(), status, len(peaks), max(peaks, default=None)])
                output.flush()
                super().stopTest(test)

        # Install before importing shell.py/subprocess so both normal and PTY
        # children use the same wait. Results include helpers and reference Bash.
        original_wait = os.waitpid
        original_result = unittest.TextTestRunner.resultclass
        try:
            os.waitpid = observed_wait
            unittest.TextTestRunner.resultclass = Result
            suite = Path(__file__).resolve().parents[1] / "tests/shell.py"
            sys.path.insert(0, str(suite.parent))
            sys.argv = [str(suite), str(args.shell.resolve()), "-q"]
            runpy.run_path(str(suite), run_name="__main__")
        finally:
            os.waitpid = original_wait
            unittest.TextTestRunner.resultclass = original_result


if __name__ == "__main__":
    main()

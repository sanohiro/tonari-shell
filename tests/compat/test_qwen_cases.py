"""Negative controls for the local QA oracle. PTY controls use TONARI_QA_BINARY and pyte."""
import contextlib
from collections import Counter
import io
import json
import os
from pathlib import Path
import runpy
import shutil
import sqlite3
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

CI = Path(__file__).resolve().parents[2] / "tools/ci"
qa = runpy.run_path(str(CI / "qwen-cases.py"))


class QaOracleTests(unittest.TestCase):
    def test_picker_rejects_stale_count_order_and_duplicate_selection(self):
        lines = ["ED> pick berry", " apple    »berry     雪 山", "[2/3] filter>", ""]
        display = SimpleNamespace(lines=lines, screen=SimpleNamespace(lines=24, cursor=SimpleNamespace(y=2)),
                                  adjacent=lambda text: text == "[2/3] filter> ")

        def matches():
            return qa["picker_frame"](display, "", qa["WORDS"], 1)

        self.assertTrue(matches())
        for row, wrong in ((0, "ED> pick apple"), (1, "»apple    »berry     雪 山"),
                           (1, " 雪 山    »berry     apple"), (1, " apple    »berry extra"),
                           (1, " apple    »berry"), (2, "[1/3] filter>"), (3, " extra")):
            with self.subTest(row=row, wrong=wrong):
                display.lines = lines.copy()
                display.lines[row] = wrong
                self.assertFalse(matches())

        display.screen.lines = 2
        display.screen.cursor.y = 1
        display.lines = [lines[0], lines[2]]
        self.assertTrue(matches())
        display.screen.cursor.y = 0
        self.assertFalse(matches())

    @unittest.skipUnless(os.getenv("TONARI_QA_BINARY"), "needs a Tonari release and pyte")
    def test_config_failure_completes_batch_with_seeded_lookup_cases(self):
        with tempfile.TemporaryDirectory() as state:
            args = ["qwen-cases", "--candidate", os.environ["TONARI_QA_BINARY"], "--bash", shutil.which("bash"),
                    "--opencode", shutil.which("false"), "--state", state]
            with patch.object(sys, "argv", args), contextlib.redirect_stdout(io.StringIO()) as output:
                qa["main"]()
            counts = json.loads(output.getvalue())["counts"]
            self.assertEqual(counts["qwen missing"], 6)
            self.assertEqual(counts["seeded pass"], 6)

    def test_model_override_is_rejected_before_request(self):
        provider = {"settings": {"baseURL": qa["GATEWAY"]}}
        for override in ({"settings": {"baseURL": "http://127.0.0.1:1/v1"}},
                         {"modelID": "old-model"}):
            inline = {"models": {qa["MODEL_ID"]: override}}
            sources = [{"info": {"providers": {"alignllm": p}}} for p in (provider, inline)]
            with self.subTest(override=override), patch("subprocess.run") as run:
                run.side_effect = [SimpleNamespace(stdout=json.dumps(sources[:1])),
                                   SimpleNamespace(stdout=json.dumps(sources))]
                with self.assertRaisesRegex(RuntimeError, "LLM gateway"):
                    qa["query"]("opencode", "lookup", [], 1)
                self.assertEqual([call.args[0][1:] for call in run.call_args_list],
                                 [["debug", "config"], ["debug", "config", "--standalone"]])

    def test_proposal_numbering(self):
        stats = Counter()
        slots = qa["proposal_slots"](["4. MISS", "2. DOWN", "2. UP", "9. WIDE", "explanation"], stats)
        self.assertEqual(slots, {1: "", 3: "MISS"})
        self.assertEqual(stats, {"qwen missing": 4, "qwen repeated label": 1, "qwen malformed label": 2})
        self.assertEqual(qa["proposal_slots"](["- APPLE", "* SNOW"], Counter()), {0: "APPLE", 1: "SNOW"})

    @unittest.skipUnless(os.getenv("TONARI_QA_BINARY"), "needs a Tonari release and pyte")
    def test_numbered_proposal_hole_preserves_pty_endings(self):
        lines = ["1. APPLE", "2. SNOW", "4. MISS", "5. DOWN UP", "6. NARROW"]
        with tempfile.TemporaryDirectory() as state, contextlib.closing(
            sqlite3.connect(Path(state, "qa.sqlite3"))
        ) as db:
            db.execute("CREATE TABLE batches (id INTEGER PRIMARY KEY, time INTEGER, context TEXT, topic TEXT, stats TEXT)")
            db.execute("INSERT INTO batches VALUES (1,0,'fixture','lookup','{}')")
            db.commit()
            args = ["qwen-cases", "--candidate", os.environ["TONARI_QA_BINARY"], "--bash", sys.executable,
                    "--opencode", sys.executable, "--state", state]
            with patch.object(sys, "argv", args), patch.dict(qa["main"].__globals__, query=lambda *args: lines):
                with contextlib.redirect_stdout(io.StringIO()):
                    qa["main"]()
            self.assertEqual(json.loads(db.execute("SELECT lines FROM proposals WHERE batch=2").fetchone()[0]), lines)
            stats = json.loads(db.execute("SELECT stats FROM batches WHERE id=2").fetchone()[0])
            self.assertEqual((stats["qwen missing"], stats["qwen pass"], stats["seeded pass"]), (1, 5, 1))
            ops = {row[0] for row in db.execute("SELECT ops FROM cases WHERE source='qwen' AND verdict='pass'")}
            self.assertEqual(ops, {"APPLE ENTER", "SNOW ENTER", "MISS ESC", "DOWN UP CANCEL", "NARROW ESC"})

    @unittest.skipUnless(os.getenv("TONARI_QA_BINARY"), "needs a Tonari release and pyte")
    def test_incomplete_accepted_filename_is_rejected(self):
        observer = runpy.run_path(str(CI / "whole-editor.py"))
        @contextlib.contextmanager
        def truncate(*args):
            with observer["terminal"](*args) as display:
                observe = display.observe
                def checked(packet, ready, *rest):
                    if packet == b"\r":
                        with patch.object(display, "caret_text", return_value=("ED> pick 雪 ", "")):
                            return observe(packet, ready, 0.25)
                    return observe(packet, ready, *rest)
                display.observe = checked
                yield display
        with self.assertRaises(TimeoutError):
            qa["picker"](os.environ["TONARI_QA_BINARY"], ["SNOW", "ENTER"], dict(observer, terminal=truncate))

    @unittest.skipUnless(os.getenv("TONARI_QA_BINARY"), "needs a Tonari release and pyte")
    def test_picker_arrow_boundaries_and_return(self):
        shell = os.environ["TONARI_QA_BINARY"]
        observer = runpy.run_path(str(CI / "whole-editor.py"))
        for steps in (["UP", "DOWN", "DOWN", "DOWN", "UP", "ENTER"],
                      ["NARROW", "DOWN", "UP", "WIDE", "ENTER"],
                      ["MISS", "UP", "DOWN", "BS", "BS", "BS", "ENTER"]):
            with self.subTest(steps=steps):
                self.assertIsNone(qa["picker"](shell, steps, observer))

    def test_relative_restore_does_not_adopt_bash_result(self):
        for op, bash, expected in (("RUN", "BIN\nran:0\n", "LOCAL\nran:0\n"),
                                   ("LOOK", "./bin/q\nlooked:0\n", "./q\nlooked:0\n")):
            with self.subTest(op=op):
                seq = ["REMOVE", "CACHE", "RESTORE", op]
                prefix = "step=0\n" * 3
                self.assertEqual(qa["lookup_expected"](seq, [0, prefix + bash + "step=0\n", False]),
                                 [0, prefix + expected + "step=0\n", False])

    def test_explicit_hash_still_uses_reference(self):
        seq = ["REMOVE", "EXPLICIT", "RESTORE", "RUN"]
        reference = [0, "step=0\n" * 3 + "BIN\nran:0\nstep=0\n", False]
        self.assertEqual(qa["lookup_expected"](seq, reference), reference)

    @unittest.skipUnless(os.getenv("TONARI_QA_BINARY"), "needs a Tonari release and pyte")
    def test_pty_checks_backspace_and_a_fresh_resize_frame(self):
        shell = os.environ["TONARI_QA_BINARY"]
        observer = runpy.run_path(str(CI / "whole-editor.py"))
        self.assertIsNone(qa["picker"](shell, ["NARROW", "WIDE", "MISS", "BS", "ESC"], observer))

        @contextlib.contextmanager
        def inspect_backspace(*args):
            with observer["terminal"](*args) as display:
                observe = display.observe
                def checked(packet, ready, *rest):
                    if packet == b"\x7f":
                        self.assertFalse(ready(), "the pre-Backspace frame must fail")
                    return observe(packet, ready, *rest)
                display.observe = checked
                yield display

        self.assertIsNone(qa["picker"](shell, ["MISS", "BS", "CANCEL"],
                                       dict(observer, terminal=inspect_backspace)))
        ioctl = qa["fcntl"].ioctl
        def ignore_resize(fd, request, dimensions):
            if request == qa["termios"].TIOCSWINSZ and dimensions == qa["struct"].pack("HHHH", 2, 48, 0, 0):
                return dimensions
            return ioctl(fd, request, dimensions)

        with patch.object(qa["fcntl"], "ioctl", ignore_resize), self.assertRaises(TimeoutError):
            qa["picker"](shell, ["NARROW", "WIDE", "ESC"], observer)


if __name__ == "__main__":
    unittest.main()

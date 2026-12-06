"""Tests for check_hint_sync.py. Run: python3 -m unittest discover -s scripts -p 'test_*.py'"""
import hashlib
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).parent))
import check_hint_sync as c  # noqa: E402

SCRIPT = Path(__file__).parent / "check_hint_sync.py"
TABLE = b'{"names": ["made up"]}\n'
CASES = b'{"cases": []}\n'


def sha(b):
    return hashlib.sha256(b).hexdigest()


def build(root, stream_table=TABLE, stream_cases=CASES, stream_table_pin=None, stream_cases_pin=None,
          lab_table_pin=None, lab_cases_pin=None, lab_table=TABLE, lab_cases=CASES,
          hints_rs=True, lab_files=True, lab_pins=True):
    root = Path(root)
    s, lab = root / "stream", root / "lab"
    (s / "crates/core/data").mkdir(parents=True)
    (s / "crates/core/src").mkdir(parents=True)
    (lab / "configs/hints").mkdir(parents=True)
    (lab / "tests").mkdir(parents=True)
    (s / "crates/core/data/s4.json").write_bytes(stream_table)
    (s / "crates/core/data/s4.cases.json").write_bytes(stream_cases)
    if hints_rs:
        (s / "crates/core/src/hints.rs").write_text(
            "pub const HINT_TABLE_SHA256: &str =\n"
            f'    "{stream_table_pin or sha(lab_table)}";\n'
            "pub const HINT_CASES_SHA256: &str =\n"
            f'    "{stream_cases_pin or sha(lab_cases)}";\n'
        )
    if lab_files:
        (lab / "configs/hints/s4.json").write_bytes(lab_table)
        (lab / "configs/hints/s4.cases.json").write_bytes(lab_cases)
    if lab_pins:
        (lab / "tests/test_hint_table.py").write_text(
            f'HINT_TABLE_SHA256 = "{lab_table_pin or sha(lab_table)}"\n'
            f'HINT_CASES_SHA256 = "{lab_cases_pin or sha(lab_cases)}"\n'
        )
    return s, lab


def cli(s, lab):
    return subprocess.run([sys.executable, str(SCRIPT), "--stream", str(s), "--lab", str(lab)],
                          capture_output=True, text=True).returncode


class Check(unittest.TestCase):
    def run_case(self, **kw):
        with tempfile.TemporaryDirectory() as d:
            s, lab = build(d, **kw)
            try:
                problems = c.check(s, lab)
            except c.Missing:
                problems = None
            return problems, cli(s, lab)

    def test_all_equal(self):
        problems, code = self.run_case()
        self.assertEqual(problems, [])
        self.assertEqual(code, 0)

    def test_table_bytes_differ(self):
        other = b'{"names": ["made up!"]}\n'
        problems, code = self.run_case(stream_table=other)
        self.assertEqual(len(problems), 1)
        self.assertIn("s4.json", problems[0])
        self.assertIn(sha(other), problems[0])
        self.assertIn(sha(TABLE), problems[0])
        self.assertEqual(code, 1)

    def test_table_constant_differs(self):
        problems, _ = self.run_case(stream_table_pin="0" * 64)
        self.assertEqual(len(problems), 1)
        self.assertIn("hints.rs", problems[0])
        self.assertIn("HINT_TABLE_SHA256", problems[0])

    def test_cases_constant_differs(self):
        problems, _ = self.run_case(stream_cases_pin="0" * 64)
        self.assertEqual(len(problems), 1)
        self.assertIn("hints.rs", problems[0])
        self.assertIn("HINT_CASES_SHA256", problems[0])

    def test_cases_bytes_differ(self):
        problems, _ = self.run_case(stream_cases=b'{"cases": [1]}\n')
        self.assertEqual(len(problems), 1)
        self.assertIn("s4.cases.json", problems[0])

    def test_lab_disagrees_with_itself(self):
        problems, code = self.run_case(lab_table_pin="1" * 64)
        self.assertEqual(len(problems), 1)
        self.assertIn("test_hint_table.py", problems[0])
        self.assertIn("lab", problems[0])
        self.assertEqual(code, 1)

    def test_line_ending_is_a_difference(self):
        problems, _ = self.run_case(stream_table=TABLE.replace(b"\n", b"\r\n"))
        self.assertEqual(len(problems), 1)
        self.assertIn("s4.json", problems[0])

    def test_two_problems_at_once(self):
        problems, _ = self.run_case(stream_table=b"x", stream_cases_pin="0" * 64)
        self.assertEqual(len(problems), 2)

    def test_missing_lab_file_is_exit_2(self):
        _, code = self.run_case(lab_files=False)
        self.assertEqual(code, 2)

    def test_missing_constant_is_exit_2(self):
        _, code = self.run_case(hints_rs=False)
        self.assertEqual(code, 2)

    def test_missing_lab_pin_is_exit_2(self):
        _, code = self.run_case(lab_pins=False)
        self.assertEqual(code, 2)


class Relevant(unittest.TestCase):
    def test_relevant(self):
        for p in ["crates/core/data/s4.json", "crates/core/data/s4.cases.json", "crates/core/src/hints.rs",
                  "scripts/check_hint_sync.py", ".github/workflows/hint-sync.yml"]:
            self.assertTrue(c.relevant([p]), p)

    def test_not_relevant(self):
        self.assertFalse(c.relevant(["src/app.rs", "docs/decisions.md"]))
        self.assertFalse(c.relevant([]))


if __name__ == "__main__":
    unittest.main()

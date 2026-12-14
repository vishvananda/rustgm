"""Student grades use the candidate's own executable; maintainer snapshots remain exact."""
import contextlib
import io
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import assignment_checks
import course
import native_execution as native


class NativeGrading(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.tests = self.root / "pa43/tests"
        self.tests.mkdir(parents=True)
        (self.root / "export.json").write_text("{}")
        self.case = {"path": "tests/x.rs", "exit_status": 0, "native": {"kind": "execute", "outcome": "pass"}}
        self.manifest = {"mode": "--emit-lowir", "cases": [self.case]}
        (self.tests / "x.rs").write_text("fn main() {}")
        (self.tests / "x.rs.ref").write_text("reference layout\n")
        (self.tests / "x.rs.ref.stderr").write_text("")
        (self.tests / "x.rs.ref.exit_status").write_text("0\n")
        self.app = [str(Path(sys.executable).resolve()), "-c", "print('different layout')"]

    def grade(self, **kwargs):
        (self.tests / "manifest.json").write_text(json.dumps(self.manifest))
        with contextlib.redirect_stdout(io.StringIO()), patch.object(course, "load_tools", return_value={}):
            return course.run_stage(self.root, "pa43", self.app, **kwargs)

    def test_student_execution_replaces_only_successful_lowir_stdout(self):
        with patch.object(course, "grade_program") as execute:
            self.assertTrue(self.grade())
            self.assertEqual(execute.call_args.args[3], b"different layout\n")
            self.assertFalse(execute.call_args.args[5].exists())
            execute.reset_mock()
            for code in ["import sys; print('diagnostic',file=sys.stderr); print('program')",
                         "import sys; sys.exit(1)"]:
                self.app[-1] = code
                self.assertFalse(self.grade())
            execute.assert_not_called()
            self.app[-1] = "print('different layout')"
            (self.root / "export.json").unlink()
            self.assertFalse(self.grade())
            execute.assert_not_called()
            self.assertTrue(self.grade(student=True))
            execute.assert_called_once()

    def test_exact_lowir_cannot_conceal_failed_execution(self):
        self.app[-1] = "print('reference layout')"
        with patch.object(course, "grade_program", side_effect=ValueError("runtime stdout differs")):
            self.assertFalse(self.grade(compact=True, evidence_root=Path("obj/results")))
        report = next((self.root / "obj/results/pa43").glob("*/results.json"))
        row = json.loads(report.read_text())["cases"][0]
        self.assertEqual(row["comparison"], "native")
        self.assertEqual(row["errors"], ["runtime stdout differs"])
        self.assertEqual((report.parent / "tests/x.rs.stdout").read_bytes(), b"reference layout\n")

    def test_export_requires_evidence_of_execution(self):
        with patch.object(course, "grade_program"):
            self.assertTrue(self.grade())
        report = json.loads(next((self.root / "obj/tests/pa43").glob("*/results.json")).read_text())
        def verify():
            assignment_checks.verify_results(self.root, "pa43", "text", report, Path(report["app"]),
                                             report["app_sha256"], ["tests/x.rs"])
        verify()
        report["cases"][0]["comparison"] = "text"
        with self.assertRaisesRegex(ValueError, "native execution evidence"):
            verify()

    def test_text_contracts_and_native_kinds(self):
        for stage in ("pa11", "pa12", "pa17", "pa18"):
            self.assertFalse(native.runtime_case(stage, "--emit-lowir", self.case))
        for kind in ("codegen", "object"):
            self.assertFalse(native.runtime_case("pa43", "--emit-lowir", self.case | {"native": {"kind": kind}}))
        self.assertFalse(native.runtime_case("pa43", "--emit-types", self.case))
        self.assertFalse(native.runtime_case("pa43", "--emit-lowir", self.case | {"exit_status": 1}))
        self.assertTrue(native.runtime_case("pa20", "--emit-lowir", self.case | {"native": {"outcome": "panic"}}))
        with patch.object(course, "grade_program") as execute:
            self.assertTrue(self.grade(bless=True))
            execute.assert_not_called()
        self.assertEqual((self.tests / "x.rs.ref").read_bytes(), b"different layout\n")

    def test_bad_program_and_wrong_output_fail(self):
        with self.assertRaisesRegex(ValueError, "no LowIR"):
            native.grade_program(self.root, "pa43", self.case, b" ", None, self.root, {}, {})
        for status, stdout, stderr in [(0, b"unexpected", b""), (1, b"", b""), (0, b"", b"oops")]:
            with self.assertRaises(ValueError):
                native.execution(subprocess.CompletedProcess([], status, stdout, stderr), "pass", "cppgm-linked")
        with self.assertRaisesRegex(ValueError, "byte 2"):
            native.execution(subprocess.CompletedProcess([], 0, b"12", b""), "pass", "cppgm-linked", b"123")

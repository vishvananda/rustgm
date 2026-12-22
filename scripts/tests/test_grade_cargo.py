from pathlib import Path
import sys
import tempfile
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import grade_cargo  # noqa: E402

HUMAN = """error[E0308]: mismatched types
 --> modules/broken.rs:2:22
  |
2 |     let text: &str = 7;
  |                      ^

error: aborting due to 1 previous error

For more information about this error, try `rustc --explain E0308`.
"""


class Suite(unittest.TestCase):
    def test_every_input_is_declared_and_every_family_has_a_case(self):
        suite, outcomes = grade_cargo.load()
        rows = grade_cargo.expected_rows(outcomes)
        self.assertEqual(len(rows), len(set(rows)))
        for family in suite["families"]:
            self.assertTrue(any(row.startswith(f"{family}/") for row in rows), family)

    def test_registry_packages_come_from_the_lock(self):
        with tempfile.TemporaryDirectory() as folder:
            lock = Path(folder) / "Cargo.lock"
            lock.write_text('version = 4\n\n[[package]]\nname = "app"\nversion = "0.1.0"\n\n'
                            '[[package]]\nname = "itoa"\nversion = "1.0.18"\n'
                            'source = "registry+https://github.com/rust-lang/crates.io-index"\n'
                            'checksum = "abc"\n')
            self.assertEqual(grade_cargo.locked_packages(lock), [("itoa", "1.0.18", "abc")])


class Diagnostics(unittest.TestCase):
    def test_human_text_names_the_primary_file_and_code(self):
        self.assertEqual(grade_cargo.human_diagnostics(HUMAN),
                         [{"level": "error", "code": "E0308", "file": "modules/broken.rs",
                           "position": "modules/broken.rs:2:22"}])
        self.assertTrue(grade_cargo.summary_closes(HUMAN, "human"))

    def test_short_text(self):
        text = "a.rs:2:5: error[E0425]: cannot find\nerror: aborting due to 1 previous error\n"
        self.assertEqual(grade_cargo.short_diagnostics(text),
                         [{"level": "error", "code": "E0425", "file": "a.rs"}])

    def test_json_needs_every_key_and_skips_summaries_and_lint_names(self):
        span = ('{"file_name":"a.rs","byte_start":0,"byte_end":1,"line_start":1,"line_end":1,'
                '"column_start":1,"column_end":2,"is_primary":true,"text":[]}')
        warning = ('{"$message_type":"diagnostic","message":"m","code":{"code":"overflowing_literals",'
                   f'"explanation":null}},"level":"warning","spans":[{span}],"children":[],"rendered":"r"}}')
        summary = ('{"$message_type":"diagnostic","message":"1 warning emitted","code":null,'
                   '"level":"warning","spans":[],"children":[],"rendered":"r"}')
        self.assertEqual(grade_cargo.json_diagnostics(f"{warning}\n{summary}\n"),
                         [{"level": "warning", "code": None, "file": "a.rs"}])
        with self.assertRaises(ValueError):
            grade_cargo.json_diagnostics('{"$message_type":"diagnostic","message":"m"}\n')
        with self.assertRaises(ValueError):
            grade_cargo.json_diagnostics("error: not json\n")


class CargoMessages(unittest.TestCase):
    def test_package_names_from_both_id_forms(self):
        self.assertEqual(grade_cargo.package_name("path+file:///w/leaf#0.3.1"), "leaf")
        self.assertEqual(grade_cargo.package_name("path+file:///w/x#leaf@0.3.1"), "leaf")
        self.assertEqual(grade_cargo.package_name(
            "registry+https://github.com/rust-lang/crates.io-index#serde@1.0.229"), "serde")

    def test_rebuilt_units_and_error_spans(self):
        messages = [
            {"reason": "compiler-artifact", "package_id": "path+file:///w/a#0.1.0", "fresh": True},
            {"reason": "compiler-artifact", "package_id": "path+file:///w/b#0.1.0", "fresh": False},
            {"reason": "compiler-message", "package_id": "path+file:///w/b#0.1.0",
             "message": {"level": "error", "message": "x",
                         "spans": [{"file_name": "b/src/lib.rs", "is_primary": True}]}},
            {"reason": "compiler-message", "package_id": "path+file:///w/b#0.1.0",
             "message": {"level": "error", "message": "aborting due to 1 previous error", "spans": []}},
        ]
        self.assertEqual(grade_cargo.rebuilt(messages), ["b"])
        self.assertEqual(grade_cargo.error_spans(messages), [["b", "b/src/lib.rs"]])

    def test_program_output_ignores_thread_ids_and_the_backtrace_note(self):
        class Result:
            returncode = 101
            stdout = b""
            stderr = (b"thread 'main' (12345) panicked at a.rs:1:1:\nboom\n"
                      + grade_cargo.BACKTRACE_NOTE.encode())
        self.assertEqual(grade_cargo.program_output(Result()),
                         [101, "", "thread 'main' panicked at a.rs:1:1:\nboom\n"])


class TestPrograms(unittest.TestCase):
    OUTPUT = (b"running 3 tests\ntest a ... ok\ntest b ... FAILED\ntest c ... ignored\n\n"
              b"test result: FAILED. 1 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; "
              b"finished in 0.03s\n\nrunning 0 tests\n\ntest result: ok. 0 passed; 0 failed; "
              b"0 ignored; 0 measured; 0 filtered out; finished in 12.00s\n")

    def test_timings_are_dropped_and_counts_read_in_order(self):
        text = grade_cargo.normalized_output(self.OUTPUT)
        self.assertNotIn("0.03s", text)
        self.assertEqual(text.count("finished in T"), 2)
        self.assertEqual(grade_cargo.test_results(text), [[1, 1, 1], [0, 0, 0]])
        grade_cargo.check_results([[1, 1, 1], [0, 0, 0]], text)
        grade_cargo.check_results(None, text)
        with self.assertRaises(ValueError):
            grade_cargo.check_results([[1, 1, 1]], text)

    def test_cargo_test_output_must_match(self):
        errors = []
        expected = {"tests": "test result: ok. 1 passed; 0 failed; 0 ignored;"}
        grade_cargo.check_tests({"results": [[1, 0, 0]]}, expected, dict(expected), errors)
        self.assertEqual(errors, [])
        grade_cargo.check_tests({}, expected, {"tests": "other"}, errors)
        self.assertEqual(len(errors), 1)
        grade_cargo.check_tests({}, {}, {}, errors)
        self.assertEqual(len(errors), 1)

    def test_a_direct_case_runs_its_run_or_its_runs(self):
        self.assertEqual(grade_cargo.runs({"run": {"program": "a", "status": 0}}),
                         [{"program": "a", "status": 0}])
        self.assertEqual(grade_cargo.runs({"runs": [{"program": "b", "status": 1}]}),
                         [{"program": "b", "status": 1}])
        self.assertEqual(grade_cargo.runs({}), [])


if __name__ == "__main__":
    unittest.main()

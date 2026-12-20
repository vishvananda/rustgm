"""Release acceptance compares test counts separately for each Cargo executable."""
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import cargo_acceptance as cargo  # noqa: E402


def make_run(first, second, extra="0123456789abcdef"):
    run = cargo.Run(["cargo", "test"])
    for name, count in (("a", first), ("b", second)):
        cargo.read_line(run, f"     Running unittests src/lib.rs (/target/deps/{name}-{extra})")
        if count is not None:
            cargo.read_line(run, f"test result: ok. {count} passed; 0 failed; 0 ignored;")
    return cargo.summarize_run(run)


def failing_harness(name="model::descriptor"):
    run = cargo.Run(["cargo", "test"], status=101)
    for line in ("     Running unittests src/lib.rs (/target/deps/model-0123456789abcdef)",
                 "failures:", "    " + name,
                 "test result: FAILED. 35 passed; 1 failed; 0 ignored;"):
        cargo.read_line(run, line)
    return run


class AcceptanceTests(unittest.TestCase):
    def test_missing_tests_fail_even_when_cargo_succeeds(self):
        oracle = make_run(2, 0)
        for candidate in (make_run(0, 0), make_run(0, 2), make_run(2, None)):
            self.assertFalse(cargo.passed({"changed_project": False,
                                          "runs": {"test": candidate, "oracle": oracle}}))

    def test_compare_ignores_target_hash_and_order(self):
        candidate = make_run(2, 0, "1111111111111111")
        candidate["tests"].reverse()
        self.assertTrue(cargo.same_tests(candidate, make_run(2, 0)))

    def test_oracle_failure_is_not_a_matching_result(self):
        oracle = make_run(2, 0)
        oracle["status"] = 101
        self.assertFalse(cargo.same_tests(make_run(2, 0), oracle))

    def test_compare_replays_complete_failure_without_passing_it(self):
        runs = [cargo.Run(["cargo", "build"]), failing_harness(), failing_harness()]
        with tempfile.TemporaryDirectory() as folder, patch.object(cargo, "OUTPUT", Path(folder)), \
                patch.object(cargo, "run_cargo", side_effect=runs) as runner, \
                patch.object(cargo, "git_state", return_value=None), patch("builtins.print"):
            summary = cargo.accept("app", Path(folder), Path("rustgm"), 2, 10, compare_rustc=True)
        self.assertEqual(runner.call_count, 3)
        self.assertEqual(runner.call_args.args[2]["RUSTC"], str(cargo.PINNED / "rustc"))
        self.assertEqual(runner.call_args.args[1], runner.call_args_list[1].args[1])
        self.assertTrue(cargo.same_failures(summary["runs"]["test"], summary["runs"]["oracle"]))
        self.assertFalse(cargo.passed(summary))

    def test_shared_failure_requires_names_and_complete_results(self):
        reference = cargo.summarize_run(failing_harness())
        self.assertFalse(cargo.same_failures(cargo.summarize_run(failing_harness("other")), reference))
        for change in ("missing", "crash", "timeout", "compile"):
            run = failing_harness()
            if change == "missing":
                run.tests[0].failing.clear()
            elif change == "crash":
                cargo.read_line(run, "     Running tests/next.rs (/target/deps/next)")
            elif change == "timeout":
                run.status = 124
            else:
                cargo.failed_unit(run, "broken", "lib")
            self.assertFalse(cargo.completed_failure(cargo.summarize_run(run)))

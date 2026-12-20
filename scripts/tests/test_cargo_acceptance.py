"""Release acceptance compares test counts separately for each Cargo executable."""
from pathlib import Path
import sys
import unittest

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import cargo_acceptance as cargo  # noqa: E402


def make_run(first, second, extra="0123456789abcdef"):
    run = cargo.Run(["cargo", "test"])
    for name, count in (("a", first), ("b", second)):
        cargo.read_line(run, f"     Running unittests src/lib.rs (/target/deps/{name}-{extra})")
        if count is not None:
            cargo.read_line(run, f"test result: ok. {count} passed; 0 failed; 0 ignored;")
    return cargo.summarize("app", ".", {"test": run}, False)["runs"]["test"]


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

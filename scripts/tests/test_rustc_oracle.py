import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

SCRIPTS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(SCRIPTS))
import rustc_oracle  # noqa: E402


class RecordedVerdicts(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory()
        self.root = Path(self.temporary.name)
        tests = self.root / "pa9/tests"
        tests.mkdir(parents=True)
        (tests / "case.rs").write_text("fn main() {}\n")
        (tests / "module.rs").write_text("pub fn f() {}\n")
        self.case = {"path": "tests/case.rs", "exit_status": 0, "auxiliary": ["tests/module.rs"],
                     "rustc": {"kind": "program", "status": 0}}
        patches = [mock.patch.object(rustc_oracle, "_identity", {"value": "pinned"}),
                   mock.patch.dict(os.environ, {"RUSTGM_RUSTC_ORACLE": ""})]
        for patch in patches:
            patch.start()
            self.addCleanup(patch.stop)
        self.addCleanup(self.temporary.cleanup)

    def key(self, case=None, checker="native", mode="--emit-lowir"):
        return rustc_oracle.key(self.root, checker, "pa9", mode, case or self.case)

    def test_every_declared_byte_and_field_changes_the_key(self):
        original = self.key()
        self.assertEqual(original, self.key())
        self.assertNotEqual(original, self.key(checker="syntax"))
        self.assertNotEqual(original, self.key(mode="--emit-ast"))
        self.assertNotEqual(original, self.key(self.case | {"rustc": {"kind": "program", "status": 1}}))
        (self.root / "pa9/tests/module.rs").write_text("pub fn g() {}\n")
        changed_auxiliary = self.key()
        self.assertNotEqual(original, changed_auxiliary)
        (self.root / "pa9/tests/case.rs").write_text("fn main() { }\n")
        pinned = self.key()
        self.assertNotEqual(changed_auxiliary, pinned)
        with mock.patch.object(rustc_oracle, "_identity", {"value": "another rustc"}):
            self.assertNotEqual(pinned, self.key())

    def test_a_recorded_verdict_is_reused_until_a_fresh_run_is_asked_for(self):
        record = self.key()
        self.assertIsNone(rustc_oracle.lookup(self.root, record))
        rustc_oracle.store(self.root, record, {"status": 0})
        self.assertEqual(rustc_oracle.lookup(self.root, record), {"status": 0})
        with mock.patch.dict(os.environ, {"RUSTGM_RUSTC_ORACLE": "fresh"}):
            self.assertIsNone(rustc_oracle.lookup(self.root, record))
        stored = self.root / rustc_oracle.CACHE / record[:2] / f"{record}.json"
        self.assertEqual(json.loads(stored.read_text()), {"status": 0})
        self.assertEqual([path.name for path in stored.parent.iterdir()], [stored.name])
        stored.write_text("{")
        self.assertIsNone(rustc_oracle.lookup(self.root, record))


if __name__ == "__main__":
    unittest.main()

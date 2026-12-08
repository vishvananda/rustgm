"""The student export selects consecutive assignments directly without renumbering."""
import ast
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from export_assignments import (HOSTED_FILES, PUBLIC_FILES, STUDENT_FILES, follow_on_runtime_files,
                                selection, self_hosting_files, student_stage)

SCRIPTS = Path(__file__).resolve().parents[1]


def imported_scripts(*names):
    """The repository scripts that `names` import, transitively."""
    seen, pending = set(), list(names)
    while pending:
        name = pending.pop()
        path = SCRIPTS / f"{name}.py"
        if name in seen or not path.is_file():
            continue
        seen.add(name)
        for node in ast.walk(ast.parse(path.read_text())):
            if isinstance(node, ast.Import):
                pending += [alias.name.split(".")[0] for alias in node.names]
            elif isinstance(node, ast.ImportFrom) and node.module and not node.level:
                pending.append(node.module.split(".")[0])
    return {f"scripts/{name}.py" for name in seen}


class ExportAssignments(unittest.TestCase):
    def test_self_hosting_and_follow_on_use_unified_consecutive_paths(self):
        stages = [{"number": n, "path": f"pa{n}"} for n in range(1, 46)]
        assignments = {"stages": stages}
        track = selection(assignments, None)
        self.assertEqual(track, stages[:37])
        self.assertEqual(track, selection(assignments, "pa37"))
        self.assertEqual(selection(assignments, "pa38")[-1], stages[37])
        full = [student_stage(stage) for stage in selection(assignments, "pa45")]
        self.assertEqual(full, stages)

    def test_student_stage_drops_maintainer_release_evidence_only(self):
        stage = {
            "number": 30, "path": "pa30",
            "contract": {"kind": "finite", "carried_by": "pa45"},
            "release_evidence": ["docs/pa30-c-abi-release.md"],
        }
        exported = student_stage(stage)
        self.assertNotIn("release_evidence", exported)
        self.assertEqual(exported["contract"]["carried_by"], "pa45")
        self.assertIn("release_evidence", stage)

    def test_workload_scripts_and_self_hosting_files_are_public(self):
        for name in (
            "scripts/setup_rust_src.py",
            "scripts/grade_consumers.py",
            "scripts/grade_pa34_driver.py",
            "scripts/pa37_self_host.py",
            "scripts/original_core_manifest.json",
        ):
            self.assertIn(name, PUBLIC_FILES)
        self.assertIn("assignment-consumers.mk", STUDENT_FILES)
        self.assertIn("assignment-host-tools.mk", STUDENT_FILES)
        self.assertEqual(
            self_hosting_files("pa37"),
            {"pa37/README.md", "pa37/Makefile", "pa37/tests/suite.json"},
        )

    def test_every_workload_grader_and_its_imports_are_public(self):
        graders = ("grade_consumers", "grade_pa34_driver", "pa37_self_host", "grade_host_tools")
        self.assertEqual(imported_scripts(*graders) - PUBLIC_FILES, set())

    def test_hosted_configuration_inputs_are_exported(self):
        root = SCRIPTS.parent
        self.assertEqual(len(HOSTED_FILES), 3)
        for name in HOSTED_FILES:
            self.assertTrue((root / name).is_file(), name)
        self.assertIn("scripts/hosted_configuration.py", PUBLIC_FILES)

    def test_follow_on_graders_export_the_sources_named_by_their_manifests(self):
        self.assertEqual(follow_on_runtime_files("HEAD", ["pa37"]), set())
        unwind = follow_on_runtime_files("HEAD", ["pa40"])
        self.assertIn("pa40/tests/spec/native-unwind/stdlib-unwind.json", unwind)
        for source in ("unwinding.rs", "caught_panic.rs", "macro-consumer.rs"):
            self.assertIn(f"pa40/tests/spec/native-unwind/workloads/{source}", unwind)
        editions = follow_on_runtime_files("HEAD", ["pa41"])
        self.assertIn("pa41/tests/hosted-editions.json", editions)
        for source in ("app.rs", "legacy.rs", "modern.rs", "observers.rs"):
            self.assertIn(f"pa41/tests/spec/edition-tokens/hosted/{source}", editions)
        for path in unwind | editions:
            self.assertTrue((SCRIPTS.parent / path).is_file(), path)


if __name__ == "__main__":
    unittest.main()

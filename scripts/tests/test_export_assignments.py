"""The student export selects consecutive assignments directly without renumbering."""
import ast
import json
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from assignment_checks import cargo_regressions
from export_assignments import (HOSTED_FILES, PUBLIC_FILES, STUDENT_FILES, follow_on_runtime_files,
                                selection, self_hosting_files, student_stage)

SCRIPTS = Path(__file__).resolve().parents[1]


def imported_scripts(*names, eager=False):
    """The repository scripts that `names` import, transitively."""
    seen, pending = set(), list(names)
    while pending:
        name = pending.pop()
        path = SCRIPTS / f"{name}.py"
        if name in seen or not path.is_file():
            continue
        seen.add(name)
        tree = ast.parse(path.read_text())
        for node in (tree.body if eager else ast.walk(tree)):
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

    def test_cargo_regressions_export_each_earlier_manifest_and_its_source(self):
        root = SCRIPTS.parent
        inventory = json.loads((root / "pa46/hosted/regressions.json").read_text())

        def read(_commit, path):
            return json.loads((root / path).read_text())

        with patch("export_assignments.git_json", side_effect=read):
            runtime = follow_on_runtime_files("HEAD", ["pa46"])
        self.assertEqual(imported_scripts("check_hosted_fixture", eager=True) - PUBLIC_FILES - runtime, set())
        self.assertIn("pa26/tests/hosted-forwarded-try-wrong.json", runtime)
        self.assertIn("pa27/tests/hosted-raw-slice-length.json", runtime)
        for path in cargo_regressions(inventory):
            self.assertIn(path, runtime)
            self.assertIn(str(Path(path).parent / read("HEAD", path)["source"]), runtime)

    def test_cargo_regressions_require_distinct_fixture_paths(self):
        plan = "pa26/tests/hosted-parser-closure.json"
        for paths in ([], [plan, plan], ["../" + plan], ["pa26/tests/hosted-../bad.json"]):
            with self.subTest(paths=paths), self.assertRaises(ValueError):
                cargo_regressions({"schema": 1, "fixtures": paths})

    def test_pa43_export_packs_each_hosted_case_with_its_source_and_runner(self):
        root = SCRIPTS.parent
        runtime = follow_on_runtime_files("HEAD", ["pa43"])
        # The hosted runner imports the course module for path validation.
        # It never enters the module's lazy maintainer-only unit validators.
        self.assertEqual(imported_scripts("check_pa43_hosted", eager=True) - PUBLIC_FILES - runtime, set())
        tests = root / "pa43/tests"
        checked_strategies = set()
        for manifest in tests.glob("hosted-*.json"):
            row = json.loads(manifest.read_text())
            checked_strategies.add(row["panic_strategy"])
            self.assertIn(manifest.relative_to(root).as_posix(), runtime)
            self.assertIn((tests / row["source"]).relative_to(root).as_posix(), runtime)
        self.assertEqual(checked_strategies, {"abort", "unwind"})
        self.assertIn("pa43/tests/units/async.json", runtime)
        transport = tests / "spec/source-generated-transport"
        manifest = transport / "outcomes.json"
        self.assertIn(manifest.relative_to(root).as_posix(), runtime)
        for name in json.loads(manifest.read_text())["sha256"]:
            self.assertIn((transport / name).relative_to(root).as_posix(), runtime)

    def test_pa44_runtime_is_cutoff_gated_and_packs_each_hashed_input(self):
        root = SCRIPTS.parent
        runtime = follow_on_runtime_files("HEAD", ["pa44"])
        self.assertFalse(any(path.startswith("pa44/") for path in follow_on_runtime_files("HEAD", ["pa43"])))
        tests = root / "pa44/tests"
        for manifest in tests.glob("hosted-*.json"):
            source = json.loads(manifest.read_text())["source"]
            self.assertIn(manifest.relative_to(root).as_posix(), runtime)
            self.assertIn((tests / source).relative_to(root).as_posix(), runtime)
        self.assertIn("scripts/check_hosted_fixture.py", runtime)
        self.assertEqual(
            imported_scripts("check_pa44_source_transport", eager=True) - PUBLIC_FILES - runtime,
            set(),
        )
        for prefix in ("source-enum-role-transport", "source-async-drop-transport"):
            self.assertIn(f"pa31/tests/spec/{prefix}/provider.rs", runtime)
        self.assertNotIn("scripts/check_pa44_source_transport.py",
                         follow_on_runtime_files("HEAD", ["pa43"]))
        transport = tests / "spec/source-borrowed-transport"
        manifest = transport / "outcomes.json"
        self.assertIn(manifest.relative_to(root).as_posix(), runtime)
        for name in json.loads(manifest.read_text())["sha256"]:
            self.assertIn((transport / name).relative_to(root).as_posix(), runtime)

    def test_pa42_export_packs_the_pinned_census_and_hosted_controls(self):
        root = SCRIPTS.parent
        runtime = follow_on_runtime_files("HEAD", ["pa42"])
        self.assertEqual(imported_scripts("check_hosted_fixture", eager=True) - PUBLIC_FILES - runtime, set())
        tests = root / "pa42/tests"
        for manifest in [tests / "target-intrinsic-census.json", *tests.glob("hosted-*.json")]:
            source = json.loads(manifest.read_text())["source"]
            self.assertIn(manifest.relative_to(root).as_posix(), runtime)
            self.assertIn((tests / source).relative_to(root).as_posix(), runtime)
        for name in ("scripts/check_export_census.py", "pa42/tests/target-capabilities.json",
                     "pa42/tests/units/target-closure.json"):
            self.assertIn(name, runtime)

    def test_pa45_runtime_is_cutoff_gated_and_packs_hosted_and_suite_files(self):
        root = SCRIPTS.parent
        runtime = follow_on_runtime_files("HEAD", ["pa45"])
        self.assertFalse(any(path.startswith("pa45/") for path in follow_on_runtime_files("HEAD", ["pa44"])))
        tests = root / "pa45/tests"
        strategies = set()
        for manifest in tests.glob("hosted-*.json"):
            row = json.loads(manifest.read_text())
            strategies.add(row["panic_strategy"])
            self.assertIn(manifest.relative_to(root).as_posix(), runtime)
            self.assertIn((tests / row["source"]).relative_to(root).as_posix(), runtime)
        self.assertEqual(strategies, {"abort", "unwind"})
        for name in ("scripts/check_hosted_fixture.py", "pa45/configuration.json",
                     "pa45/tests/suite.json", "pa45/tests/units/frontend-acceptance.json"):
            self.assertIn(name, runtime)


if __name__ == "__main__":
    unittest.main()

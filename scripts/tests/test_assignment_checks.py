"""Grade identities and evidence retention in the student export."""
import argparse
import json
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import assignment_checks as checks
import verify_assignment as verify


class AssignmentChecks(unittest.TestCase):
    def test_host_rows_and_derived_cases(self):
        for stage, count in (("pa36", 8), ("pa38", 48), ("pa39", 27)):
            ids = checks.expected(verify.ROOT, stage, "host-tools")
            self.assertEqual(len(ids), count)
            self.assertEqual(len(set(ids)), count)
            if stage == "pa36":
                self.assertIn("scripts/pa34-driver-replay", ids)
                self.assertIn("programs/generated", ids)
            if stage == "pa38":
                self.assertFalse(any(name.startswith("scripts/") for name in ids))
                self.assertNotIn("programs/generated", ids)
                for case in ("identity/host-keys", "scaling/echo",
                             "programs/reexported-host"):
                    self.assertIn(case, ids)
            families = json.loads((verify.ROOT / stage / "tests/suite.json").read_text())["families"]
            rows = [dict(zip(("family", "name"), name.split("/", 1)), passed=True) for name in ids]
            report = dict(stage=stage, scope="full", passed=True, app_sha256="sha", app="app",
                          families=sorted(families), rows=rows)

            def validate(value):
                checks.verify_results(verify.ROOT, stage, "host-tools", value, Path("app"), "sha", ids)

            validate(report)
            for change in (dict(scope="filtered"), dict(app_sha256="other"), dict(stage="pa40"),
                           dict(rows=rows[:-1]), dict(rows=[*rows[:-1], rows[0]]),
                           dict(families=families[1:]), dict(passed=False)):
                with self.subTest(change=list(change)), self.assertRaises(ValueError):
                    validate({**report, **change})

    def test_gates_and_progress_are_distinct(self):
        for stage, required in (("pa43", ["text", "hosted"]),
                                ("pa44", ["text", "hosted", "source-transport"]),
                                ("pa46", ["text", "hosted", "self-hosting"])):
            entry = next(s for s in json.loads((verify.ROOT / "assignments.json").read_bytes())["stages"]
                         if s["path"] == stage)
            spec = checks.contract(verify.ROOT, entry, 10)
            args = argparse.Namespace(stage=stage, case=[], family=[], gate=None, mode="progress")
            self.assertEqual(verify.select(spec, args), ["text"])
            args.mode = "ordinary"
            self.assertEqual(verify.select(spec, args), [g for g in required if g != "self-hosting"])
            args.mode = "full"
            self.assertEqual(verify.select(spec, args), required)
            args.gate = "text"
            with self.assertRaises(ValueError):
                verify.select(spec, args)

    def test_runtime_coverage_is_complete_and_unique(self):
        ids = ["base", "wide", "rejected"]
        records = [{"executed": ["base"], "compile_only": {"wide": ["avx512f"]}, "rejected": ["rejected"]}]
        checks.verify_coverage(records, ids)
        for changes in (dict(executed=[]), dict(failed=["base"]), dict(executed=["base", "base"])):
            with self.subTest(changes=changes), self.assertRaises(ValueError):
                checks.verify_coverage([{**records[0], **changes}], ids)

    def test_exported_ladder_must_include_every_ordinary_check_once(self):
        entries = json.loads((verify.ROOT / "assignments.json").read_text())["stages"]
        entries = [entry for entry in entries if entry["status"] != "planned"]
        stages = checks.verification(verify.ROOT, entries, {entry["path"]: 1 for entry in entries})["stages"]
        ladder = stages["pa46"]["gates"]["self-hosting"]["ladder_checks"]
        self.assertEqual(len(set(ladder)), sum(len(s["ordinary"]) for s in stages.values()))
        self.assertNotIn("self-hosting:pa46", ladder)
        self.assertIn("hosted:pa43-async", ladder)
        self.assertIn("hosted:pa42-fixtures", ladder)
        self.assertEqual([n for n, s in stages.items() if "self-hosting" in s["full"]], ["pa46"])
        self.assertEqual(len(ladder), 55)
        self.assertTrue({"cargo:pa45", "consumers:pa35", "consumers:pa37",
                         "host-tools:pa36", "host-tools:pa38"} <= set(ladder))
        self.assertTrue({f"text:pa{i}" for i in range(1, 25)} <= set(ladder))

    def test_retention_keeps_latest_success_failure_pins_and_unowned_files(self):
        with TemporaryDirectory() as tmp:
            base = Path(tmp)
            for index, passed in enumerate([True, False, None, True, False, True]):
                work = base / f"run-{index}"
                work.mkdir()
                (work / ".verification-run").write_text(str(work))
                if passed is not None:
                    (work / "verification.json").write_text(json.dumps({"passed": passed}))
            (base / "run-0/.keep-artifacts").touch()
            (base / "run-6").mkdir()
            (base / "run-7").symlink_to(base / "run-6", target_is_directory=True)
            verify.retire_runs(base, work)
            self.assertEqual({p.name for p in base.iterdir()}, {"run-0", "run-4", "run-5", "run-6", "run-7"})

    def test_heavy_scratch_removed_only_from_successful_owned_grade(self):
        with TemporaryDirectory() as tmp:
            base = Path(tmp)
            for number, passed in enumerate([True, False]):
                folder = base / "pa32" / str(number)
                (folder / "consumers").mkdir(parents=True)
                (folder / "consumers/case.o").write_bytes(b"scratch")
                (folder / "results.json").write_text(json.dumps(dict(stage="pa32", passed=passed)))
            (base / "pa46").mkdir()
            (base / "pa46/seed").touch()
            (base / "pa32/0/link").symlink_to(base / "pa46", target_is_directory=True)
            checks.retire_passed_work(base, "pa32")
            self.assertEqual([p.name for p in (base / "pa32/0").iterdir()], ["results.json"])
            self.assertTrue((base / "pa32/1/consumers/case.o").is_file())
            self.assertTrue((base / "pa46/seed").exists())

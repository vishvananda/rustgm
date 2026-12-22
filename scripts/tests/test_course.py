import contextlib
import io
import json
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from course import compare, execute, load_cases, run_stage, run_case


class HarnessTests(unittest.TestCase):
    def test_source_provider_uses_one_identity_for_each_inspection_mode(self):
        with tempfile.TemporaryDirectory() as name:
            case = {"path": "tests/x.rs", "exit_status": 0, "source_provider": True,
                    "rustc": {"kind": "library", "status": 0},
                    "library": {"crate_name": "actual", "disambiguator": "provider_1"}}
            root, tests = self.fixture_root(name, [case])
            (tests / "x.rs").write_text("source input")
            app = [sys.executable, "-c", "import json,sys; print(json.dumps(sys.argv[1:]))"]
            for mode in ("--emit-lowir", "--emit-constants"):
                manifest = {"mode": mode, "cases": [case]}
                (tests / "manifest.json").write_text(json.dumps(manifest))
                load_cases(root, "pa1")
                _, actual = run_case(root, "pa1", mode, case, app, 2)
                self.assertEqual(json.loads(actual[0]), [mode, "--edition=2024", "--source-core",
                    "actual@provider_1", *(["--crate-type=lib"] if mode == "--emit-lowir" else []),
                    "--crate-name", "actual",
                    "--crate-disambiguator", "provider_1"])
            for changes in ({"source_provider": "yes"}, {"source_provider": 1},
                            {"library": None}, {"library": {}},
                            {"args": ["--crate-name", "counterfeit"]},
                            {"rustc": {"kind": "program", "status": 0}},
                            {"source_profile": "invalid-profile"}):
                manifest["cases"] = [case | changes]
                (tests / "manifest.json").write_text(json.dumps(manifest))
                with self.subTest(changes=changes), self.assertRaises(ValueError):
                    load_cases(root, "pa1")
            profiled = case | {"source_profile": "module-bodies-v13"}
            (tests / "manifest.json").write_text(json.dumps({"mode": "--emit-lowir", "cases": [profiled]}))
            load_cases(root, "pa1")
            _, actual = run_case(root, "pa1", "--emit-lowir", profiled, app, 2)
            argv = json.loads(actual[0])
            self.assertIn("--source-profile", argv)
            self.assertIn("module-bodies-v13", argv)
            self.assertIn("--metadata-output", argv)
            prog = {"path": "tests/x.rs", "exit_status": 0, "source_program": True,
                    "rustc": {"kind": "program", "status": 0},
                    "library": {"crate_name": "actual", "disambiguator": "prog_1"}}
            (tests / "manifest.json").write_text(json.dumps({"mode": "--emit-lowir", "cases": [prog]}))
            load_cases(root, "pa1")
            _, actual = run_case(root, "pa1", "--emit-lowir", prog, app, 2)
            self.assertEqual(json.loads(actual[0]), ["--emit-lowir", "--edition=2024", "--source-core",
                "actual@prog_1", "--crate-name", "actual", "--crate-disambiguator", "prog_1"])
            for bad in (prog | {"source_program": "yes"}, prog | {"source_provider": True},
                        prog | {"rustc": {"kind": "library", "status": 0}},
                        prog | {"library": None}):
                (tests / "manifest.json").write_text(json.dumps({"mode": "--emit-lowir", "cases": [bad]}))
                with self.subTest(bad=bad), self.assertRaises(ValueError):
                    load_cases(root, "pa1")

    def test_library_contract_preserves_source_and_separates_identity_arguments(self):
        with tempfile.TemporaryDirectory() as name:
            case = {"path": "tests/x.rs", "exit_status": 0,
                    "rustc": {"kind": "library", "status": 0},
                    "library": {"crate_name": "chosen", "disambiguator": "batch_1"},
                    "args": ["--cfg", 'feature="two words"']}
            root, tests = self.fixture_root(name, [case])
            source = b"pub fn answer()->u8{42}\r\n"
            (tests / "x.rs").write_bytes(source)
            manifest = {"mode": "--emit-lowir", "cases": [case]}
            (tests / "manifest.json").write_text(json.dumps(manifest))
            load_cases(root, "pa1")
            app = [sys.executable, "-c", "import json,sys; print(json.dumps([sys.argv[1:],list(sys.stdin.buffer.read())]))"]
            _, actual = run_case(root, "pa1", "--emit-lowir", case, app, 2)
            arguments, data = json.loads(actual[0])
            self.assertEqual(bytes(data), source)
            self.assertEqual(arguments, ["--emit-lowir", "--edition=2024", *case["args"],
                                         "--crate-type=lib", "--crate-name", "chosen",
                                         "--crate-disambiguator", "batch_1"])
            for changes in ({"library": None}, {"library": {}},
                            {"library": {"crate_name": "_", "disambiguator": "x"}},
                            {"library": {"crate_name": "ok", "disambiguator": "a-b"}},
                            {"library": {"crate_name": "a" * 65, "disambiguator": "x"}},
                            {"args": ["--crate-name", "competing"]},
                            {"rustc": {"kind": "program", "status": 0}}):
                manifest["cases"] = [case | changes]
                (tests / "manifest.json").write_text(json.dumps(manifest))
                with self.subTest(changes=changes), self.assertRaises(ValueError):
                    load_cases(root, "pa1")
            self.assertEqual((tests / "x.rs").read_bytes(), source)

    def test_scoped_evidence_preserves_comparison_bytes_and_failure_receipts(self):
        with tempfile.TemporaryDirectory() as name:
            root, tests = self.fixture_root(name, [{"path": "tests/x.rs", "exit_status": 0}])
            (tests / "x.rs").write_text("input")
            app = [sys.executable, "-c", "print('gold')"]
            evidence = Path("obj/current/course")
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertTrue(run_stage(root, "pa1", app, bless=True))
                self.assertTrue(run_stage(root, "pa1", app))
                self.assertTrue(run_stage(root, "pa1", app, evidence_root=evidence))
                self.assertFalse(run_stage(root, "pa1", [sys.executable, "-c", "print('changed')"],
                                           evidence_root=root / evidence))
                self.assertFalse(run_stage(root, "pa1", [sys.executable, "-c", "print('changed')"]))
            runs = sorted((root / evidence / "pa1").iterdir())
            self.assertEqual(len(runs), 2)
            self.assertEqual((runs[0] / "tests/x.rs.stdout").read_bytes(), b"gold\n")
            self.assertEqual((runs[1] / "tests/x.rs.stdout").read_bytes(), b"changed\n")
            self.assertEqual((tests / "x.rs.ref").read_bytes(), b"gold\n")
            self.assertFalse(json.loads((runs[1] / "results.json").read_text())["cases"][0]["passed"])
            blessed, passed, failed = sorted((root / "obj/tests/pa1").iterdir())
            self.assertEqual((blessed / "tests/x.rs.stdout").read_bytes(), b"gold\n")
            self.assertEqual({path.name for path in passed.iterdir()}, {"results.json"})
            self.assertTrue(json.loads((passed / "results.json").read_text())["cases"][0]["passed"])
            self.assertEqual((failed / "tests/x.rs.stdout").read_bytes(), b"changed\n")

    def test_evidence_roots_reject_escapes_caches_and_symlinks(self):
        with tempfile.TemporaryDirectory() as name:
            root, tests = self.fixture_root(name, [{"path": "tests/x.rs", "exit_status": 0}])
            (tests / "x.rs").write_text("input")
            (root / "obj").mkdir()
            (root / "obj/link").symlink_to(tests, target_is_directory=True)
            for evidence in ["pa1/tests", "obj/../pa1/tests", "obj/rust", "obj/link/run"]:
                with self.subTest(evidence=evidence), self.assertRaises(ValueError):
                    run_stage(root, "pa1", [sys.executable, "-c", "print('gold')"], evidence_root=evidence)
            self.assertFalse((tests / "x.rs.ref").exists())

    def test_supplemental_mode_must_be_declared_and_is_passed_exactly(self):
        with tempfile.TemporaryDirectory() as name:
            case = {"path": "tests/x.rs", "exit_status": 0, "mode": "--emit-layouts"}
            root, tests = self.fixture_root(name, [case])
            (tests / "x.rs").write_text("input")
            with self.assertRaises(ValueError):
                load_cases(root, "pa1")
            manifest = {"mode": "--emit-lowir", "additional_modes": ["--emit-layouts"], "cases": [case]}
            (tests / "manifest.json").write_text(json.dumps(manifest))
            load_cases(root, "pa1")
            app = [sys.executable, "-c", "import json,sys; print(json.dumps(sys.argv[1:]))"]
            _, actual = run_case(root, "pa1", "--emit-lowir", case, app, 2)
            self.assertEqual(json.loads(actual[0]), ["--emit-layouts", "--edition=2024"])
            for modes in (["--emit-lowir"], ["-o"], [1], [["--emit-layouts"]], "--emit-layouts"):
                manifest["additional_modes"] = modes
                (tests / "manifest.json").write_text(json.dumps(manifest))
                with self.assertRaises(ValueError):
                    load_cases(root, "pa1")

    def test_lowir_options_are_scoped_and_explicit(self):
        with tempfile.TemporaryDirectory() as name:
            case = {"path": "tests/x.rs", "exit_status": 0, "object_view": True, "overflow_checks": False}
            root, tests = self.fixture_root(name, [case])
            (tests / "x.rs").write_text("input")
            manifest = {"mode": "--emit-lowir", "cases": [case]}
            path = tests / "manifest.json"
            path.write_text(json.dumps(manifest))
            load_cases(root, "pa1")
            app = [sys.executable, "-c", "import json,sys; print(json.dumps(sys.argv[1:]))"]
            _, actual = run_case(root, "pa1", "--emit-lowir", case, app, 2)
            self.assertEqual(json.loads(actual[0]), ["--emit-lowir", "--edition=2024",
                                                    "--overflow-checks=no", "--object-view"])
            for invalid in ({"overflow_checks": 0}, {"overflow_checks": "no"}, {"object_view": "yes"}):
                path.write_text(json.dumps(dict(manifest, cases=[dict(case, **invalid)])))
                with self.assertRaises(ValueError):
                    load_cases(root, "pa1")
            path.write_text(json.dumps(dict(manifest, mode="--emit-constants")))
            with self.assertRaises(ValueError):
                load_cases(root, "pa1")

    def test_cfg_arguments_are_preserved_without_shell_interpretation(self):
        with tempfile.TemporaryDirectory() as name:
            args = ["--cfg", 'feature="a b"', "--cfg", "custom"]
            case = {"path": "tests/x.rs", "exit_status": 0, "args": args}
            root, tests = self.fixture_root(name, [case])
            (tests / "x.rs").write_text("input")
            load_cases(root, "pa1")
            app = [sys.executable, "-c", "import json,sys; print(json.dumps(sys.argv[1:]))"]
            _, actual = run_case(root, "pa1", "--emit-tokens", case, app, 2)
            self.assertEqual(json.loads(actual[0]), ["--emit-tokens", "--edition=2024", *args])
            for invalid in (["--emit-literals"], ["--cfg"], ["-o", "x"], "--cfg x", ["--cfg", 1]):
                case["args"] = invalid
                (tests / "manifest.json").write_text(json.dumps({"mode": "--emit-tokens", "cases": [case]}))
                with self.assertRaises(ValueError):
                    load_cases(root, "pa1")

    def test_case_edition_is_validated_and_passed_to_the_compiler(self):
        with tempfile.TemporaryDirectory() as name:
            for edition in ("2015", "2018", "2021", "2024"):
                case = {"path": "tests/x.rs", "exit_status": 0, "edition": edition}
                root, tests = self.fixture_root(name + f"-{edition}", [case])
                (tests / "x.rs").write_text("input")
                load_cases(root, "pa1")
                app = [sys.executable, "-c", "import json,sys; print(json.dumps(sys.argv[1:]))"]
                _, actual = run_case(root, "pa1", "--emit-tokens", case, app, 2)
                self.assertEqual(json.loads(actual[0]), ["--emit-tokens", f"--edition={edition}"])
            for bad in ("2020", 2021, "", None):
                case = {"path": "tests/x.rs", "exit_status": 0, "edition": bad}
                root, tests = self.fixture_root(name + f"-bad-{bad}", [case])
                (tests / "x.rs").write_text("input")
                with self.subTest(bad=bad), self.assertRaises(ValueError):
                    load_cases(root, "pa1")

    def test_environment_is_explicit_and_null_removes_an_inherited_value(self):
        with tempfile.TemporaryDirectory() as name:
            case = {"path": "tests/x.rs", "exit_status": 0,
                    "environment": {"RUSTGM_HARNESS_TEST": "a b\né", "PATH": None}}
            root, tests = self.fixture_root(name, [case])
            (tests / "x.rs").write_text("input")
            load_cases(root, "pa1")
            app = [sys.executable, "-c", "import json,os; print(json.dumps([os.getenv('RUSTGM_HARNESS_TEST'),os.getenv('PATH')]))"]
            _, actual = run_case(root, "pa1", "--emit-tokens", case, app, 2)
            self.assertEqual(json.loads(actual[0]), ["a b\né", None])
            for invalid in ({"": "x"}, {"a=b": "x"}, {"x": 1}, {"x": "a\0b"}, []):
                case["environment"] = invalid
                (tests / "manifest.json").write_text(json.dumps({"mode": "--emit-tokens", "cases": [case]}))
                with self.assertRaises(ValueError):
                    load_cases(root, "pa1")

    def test_module_inputs_are_explicit_discovered_and_hashed(self):
        with tempfile.TemporaryDirectory() as name:
            case = {"path": "tests/package/lib.rs", "exit_status": 0, "input": "file",
                    "auxiliary": ["tests/package/child.rs"]}
            root, tests = self.fixture_root(name, [case])
            (tests / "package").mkdir()
            (tests / "package/lib.rs").write_text("mod child;")
            (tests / "package/child.rs").write_text("pub fn f(){}")
            load_cases(root, "pa1")
            app = [sys.executable, "-c", "import pathlib,sys; p=pathlib.Path(sys.argv[-1]); print(p.name, p.with_name('child.rs').read_text())"]
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertTrue(run_stage(root, "pa1", app, bless=True))
                self.assertTrue(run_stage(root, "pa1", app))
            receipt = json.loads((root / "pa1/reference.json").read_text())
            self.assertEqual(set(receipt["auxiliary"]), {"tests/package/child.rs"})
            for changes in ({"input": "stdin"}, {"input": "unknown"},
                            {"path": str(tests / "package/lib.rs")},
                            {"path": "tests/package/../package/lib.rs"},
                            {"auxiliary": []}, {"auxiliary": ["tests/package/lib.rs"]},
                            {"auxiliary": ["../../outside.rs"]}):
                invalid = {**case, **changes}
                (tests / "manifest.json").write_text(json.dumps({"mode": "--emit-tokens", "cases": [invalid]}))
                with self.assertRaises(ValueError):
                    load_cases(root, "pa1")

    def test_file_input_names_are_stable_when_checkout_is_relocated(self):
        outputs = []
        for _ in range(2):
            with tempfile.TemporaryDirectory() as name:
                case = {"path": "tests/input.rs", "exit_status": 0, "input": "file",
                        "args": ["--crate-name", "chosen"]}
                root, tests = self.fixture_root(name, [case])
                (tests / "input.rs").write_text("input")
                load_cases(root, "pa1")
                app = [sys.executable, "-c", "import pathlib,sys; print(sys.argv[-1]); print(pathlib.Path(sys.argv[-1]).read_text()); print(sys.argv[-3:-1])"]
                _, actual = run_case(root, "pa1", "--emit-expanded-crate", case, app, 2)
                outputs.append(actual)
        self.assertEqual(outputs[0], outputs[1])
        self.assertEqual(outputs[0], (b"pa1/tests/input.rs\ninput\n['--crate-name', 'chosen']\n", b"", b"0\n"))

    def test_signals_stub_and_other_exits_are_failures(self):
        for code in (2, 86, 101, -9):
            command = "import os,signal; os.kill(os.getpid(),signal.SIGKILL)" if code < 0 else f"raise SystemExit({code})"
            with self.subTest(code=code), self.assertRaises(ValueError):
                execute([sys.executable, "-c", command], b"", 2)

    def test_timeout_is_never_rejection(self):
        with self.assertRaises(ValueError):
            execute([sys.executable, "-c", "import time; time.sleep(5)"], b"", .03)

    def test_text_stderr_and_status_are_all_exact(self):
        with tempfile.TemporaryDirectory() as name:
            fixture = Path(name) / "x.rs"
            actual = (b"out\n", b"err\n", b"1\n")
            for suffix, value in zip((".ref", ".ref.stderr", ".ref.exit_status"), actual):
                Path(str(fixture) + suffix).write_bytes(value)
            self.assertEqual(compare(fixture, actual), [])
            for position in range(3):
                changed = list(actual)
                changed[position] += b" "
                self.assertTrue(compare(fixture, changed))

    def test_pattern_work_bound_keeps_structure_and_diagnostics_exact(self):
        with tempfile.TemporaryDirectory() as name:
            fixture = Path(name) / "x.rs"
            reference = (b"selected-patterns 1\nmatch 0 exhaustive=true work=9\n"
                         b"arm 0 useful=false\neof roots=1 coverage-work=9 chains=0\n")
            faster = reference.replace(b"work=9", b"work=5")
            stderr = b"warning[unreachable_patterns]: file 0: 3: unreachable pattern\n"
            status = b"0\n"
            for suffix, value in zip((".ref", ".ref.stderr", ".ref.exit_status"), (reference, stderr, status)):
                Path(str(fixture) + suffix).write_bytes(value)
            self.assertEqual(compare(fixture, (faster, stderr, status), pattern_output=True), [])
            more_work = reference.replace(b"work=9", b"work=10")
            self.assertEqual(compare(fixture, (more_work, stderr, status), pattern_output=True,
                                     max_coverage_work=10), [])
            for stdout, err, code in (
                (reference.replace(b"work=9", b"work=10"), stderr, status),
                (faster.replace(b"coverage-work=5", b"coverage-work=9"), stderr, status),
                (faster.replace(b"work=5", b"work=05"), stderr, status),
                (faster.replace(b"useful=false", b"useful=true"), stderr, status),
                (faster, b"", status),
                (faster, stderr, b"1\n"),
            ):
                with self.subTest(stdout=stdout, stderr=err, status=code):
                    self.assertTrue(compare(fixture, (stdout, err, code), pattern_output=True))

    def fixture_root(self, name, cases):
        root = Path(name)
        tests = root / "pa1/tests"
        tests.mkdir(parents=True)
        (tests / "manifest.json").write_text(json.dumps({"mode": "--emit-tokens", "cases": cases}))
        (root / "dev").mkdir()
        return root, tests

    def test_empty_and_planned_suites_fail(self):
        with tempfile.TemporaryDirectory() as name:
            root, _ = self.fixture_root(name, [])
            with self.assertRaises(ValueError):
                load_cases(root, "pa1")
            with self.assertRaises(ValueError):
                load_cases(root, "pa2")

    def test_orphan_fixture_fails_discovery(self):
        with tempfile.TemporaryDirectory() as name:
            case = {"path": "tests/x.rs", "exit_status": 0}
            root, tests = self.fixture_root(name, [case])
            (tests / "x.rs").write_text("x")
            (tests / "orphan.rs").write_text("y")
            with self.assertRaises(ValueError):
                load_cases(root, "pa1")

    def test_duplicate_cases_fail(self):
        with tempfile.TemporaryDirectory() as name:
            case = {"path": "tests/x.rs", "exit_status": 0}
            root, _ = self.fixture_root(name, [case, case])
            with self.assertRaises(ValueError):
                load_cases(root, "pa1")

    def test_failed_bless_leaves_references_unchanged(self):
        with tempfile.TemporaryDirectory() as name:
            cases = [{"path": "tests/x.rs", "exit_status": 0}, {"path": "tests/y.rs", "exit_status": 1}]
            root, tests = self.fixture_root(name, cases)
            for case in cases:
                p = root / "pa1" / case["path"]
                p.write_text("input")
                Path(str(p) + ".ref").write_bytes(b"original")
            app = [sys.executable, "-c", "print('new'); raise SystemExit(0)"]
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertFalse(run_stage(root, "pa1", app, bless=True))
            self.assertEqual((tests / "x.rs.ref").read_bytes(), b"original")
            self.assertEqual((tests / "y.rs.ref").read_bytes(), b"original")

    def test_missing_oracles_fail(self):
        with tempfile.TemporaryDirectory() as name:
            self.assertEqual(len(compare(Path(name) / "x.rs", (b"", b"", b"0\n"))), 3)

    def test_bless_then_test_and_changed_output_fail(self):
        with tempfile.TemporaryDirectory() as name:
            root, tests = self.fixture_root(name, [{"path": "tests/x.rs", "exit_status": 0}])
            (tests / "x.rs").write_text("input")
            app = [sys.executable, "-c", "print('gold')"]
            with contextlib.redirect_stdout(io.StringIO()):
                self.assertTrue(run_stage(root, "pa1", app, bless=True))
                self.assertTrue(run_stage(root, "pa1", app))
                self.assertFalse(run_stage(root, "pa1", [sys.executable, "-c", "print('changed')"]))


if __name__ == "__main__":
    unittest.main()

"""Host-tool rules that need no compiler: probe admission, identity and oracles."""
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import grade_host_tools
import host_tools
import script_probe

TARGET = "x86_64-unknown-linux-gnu"


def proc_macro2_probe(out_dir, probe="src/probe/proc_macro_span.rs"):
    """The arguments proc-macro2 1.0.107's build script passes its probe."""
    return ["--cfg=procmacro2_build_probe", "--edition=2021", "--crate-name=proc_macro2",
            "--crate-type=lib", "--cap-lints=allow", "--emit=dep-info,metadata",
            "--out-dir", str(out_dir / "probe"), probe, "--target", TARGET]


class ScriptProbe(unittest.TestCase):
    def setUp(self):
        scratch = tempfile.TemporaryDirectory()
        self.addCleanup(scratch.cleanup)
        root = Path(scratch.name).resolve()
        self.package, self.out_dir = root / "package", root / "out"
        (self.package / "src/probe").mkdir(parents=True)
        (self.package / "src/probe/proc_macro_span.rs").write_text("")
        (root / "outside.rs").write_text("")
        self.out_dir.mkdir()
        patch = mock.patch.dict(os.environ, {"TARGET": TARGET})
        patch.start()
        self.addCleanup(patch.stop)

    def test_accepts_proc_macro2_metadata_probe(self):
        source = script_probe.probe(proc_macro2_probe(self.out_dir), self.package, self.out_dir)
        self.assertEqual(source, self.package / "src/probe/proc_macro_span.rs")

    def test_rejects_other_requests(self):
        arguments = proc_macro2_probe(self.out_dir)
        cases = {
            "an unlisted option": [*arguments, "-Copt-level=3"],
            "a full build": [a for a in arguments if not a.startswith("--emit=")],
            "a file outside the package": proc_macro2_probe(self.out_dir, "../outside.rs"),
            "an output outside OUT_DIR": [*arguments[:6], "--out-dir", str(self.package),
                                          *arguments[8:]],
            "another target": [*arguments[:-1], "aarch64-unknown-linux-gnu"],
            "two files": [*arguments, "src/probe/proc_macro_span.rs"],
        }
        for label, request in cases.items():
            with self.subTest(label), self.assertRaises(ValueError):
                script_probe.probe(request, self.package, self.out_dir)


class Identity(unittest.TestCase):
    def test_backend_pin_and_optimization_change_the_host_key(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            lock = root / "backend.lock.json"
            compiler = root / "rustgm"
            compiler.write_bytes(b"compiler")
            lock.write_bytes(b"first backend pin")
            with mock.patch.object(host_tools, "ROOT", root), \
                    mock.patch.object(host_tools, "library", return_value=(root, "library")):
                first = host_tools.identity({}, {}, compiler)
                self.assertEqual(first, host_tools.identity({}, {}, compiler))
                self.assertNotEqual(first, host_tools.identity({}, {}, compiler, optimization=0))
                lock.write_bytes(b"second backend pin")
                self.assertNotEqual(first, host_tools.identity({}, {}, compiler))

    def test_macro_hosts_with_different_panic_strategies_have_distinct_keys(self):
        with tempfile.TemporaryDirectory() as scratch:
            root = Path(scratch)
            compiler = root / "rustgm"
            compiler.write_bytes(b"compiler")
            (root / "backend.lock.json").write_bytes(b"backend pin")
            with mock.patch.object(host_tools, "ROOT", root), \
                    mock.patch.object(host_tools, "library", return_value=(root, "library")), \
                    mock.patch.object(host_tools.whole, "unwind_objcopy", return_value=compiler):
                first = host_tools.identity({"panic_strategy": "abort"}, {}, compiler)
                second = host_tools.identity({"panic_strategy": "unwind"}, {}, compiler)
                self.assertNotEqual(first, second)

    def test_inputs_digest_follows_content_and_place(self):
        with tempfile.TemporaryDirectory() as scratch:
            source = Path(scratch) / "src"
            source.mkdir()
            (source / "lib.rs").write_text("pub fn f() {}\n")
            first = host_tools.inputs_digest({"m": source})
            self.assertEqual(first, host_tools.inputs_digest({"m": source}))
            self.assertNotEqual(first, host_tools.inputs_digest({"n": source}))
            (source / "lib.rs").write_text("pub fn g() {}\n")
            self.assertNotEqual(first, host_tools.inputs_digest({"m": source}))

    def test_symlinked_input_is_refused(self):
        with tempfile.TemporaryDirectory() as scratch:
            source = Path(scratch) / "src"
            source.mkdir()
            (source / "lib.rs").symlink_to(Path(scratch) / "elsewhere.rs")
            with self.assertRaises(ValueError):
                host_tools.inputs_digest({"m": source})


STAGES = ("pa36", "pa38", "pa39")


class Suite(unittest.TestCase):
    def stages(self):
        """Select each host-tools stage in turn, restoring the default after."""
        default = grade_host_tools.NAME
        self.addCleanup(grade_host_tools.select, default)
        for stage in STAGES:
            with self.subTest(stage=stage):
                grade_host_tools.select(stage)
                yield stage

    def test_committed_suite_declares_every_fixture_and_matches_its_oracles(self):
        for _ in self.stages():
            outcomes = grade_host_tools.load()
            receipt = grade_host_tools.oracles()
            self.assertEqual(receipt["schema"], 1)
            successes = {case["name"] for case in outcomes["expansions"]
                         if case["status"] == 0}
            recorded = {Path(name).stem for name in receipt["files"] if "/expansion/" in name}
            self.assertEqual(successes, recorded)
            for case in outcomes["expansions"]:
                if case["status"]:
                    with self.subTest(case=case["name"]):
                        self.assertTrue(case["stderr_contains"])
                        self.assertIn("rustc_status", case)

    def test_crates_compile_with_their_package_environment(self):
        with tempfile.TemporaryDirectory() as scratch:
            package = Path(scratch) / "demo-crate-2.3.4-rc.1"
            package.mkdir()
            (package / "Cargo.toml").write_text(
                '[package]\nname = "demo-crate"\nversion = "2.3.4-rc.1"\n'
                'authors = ["A", "B"]\ndescription = "demo"\n')
            original = grade_host_tools.crate_environment(
                {"crate": package.name}, package, "demo_crate")
            fixture = grade_host_tools.crate_environment(
                {"package": "tests/fixture"}, package, "fixture")
        self.assertEqual({key: original[key] for key in (
            "CARGO_PKG_NAME", "CARGO_PKG_VERSION", "CARGO_PKG_VERSION_PATCH",
            "CARGO_PKG_VERSION_PRE", "CARGO_PKG_AUTHORS", "CARGO_PKG_DESCRIPTION",
            "CARGO_CRATE_NAME")}, {
            "CARGO_PKG_NAME": "demo-crate", "CARGO_PKG_VERSION": "2.3.4-rc.1",
            "CARGO_PKG_VERSION_PATCH": "4", "CARGO_PKG_VERSION_PRE": "rc.1",
            "CARGO_PKG_AUTHORS": "A:B", "CARGO_PKG_DESCRIPTION": "demo",
            "CARGO_CRATE_NAME": "demo_crate"})
        self.assertEqual((fixture["CARGO_PKG_NAME"], fixture["CARGO_PKG_VERSION_MAJOR"],
                          fixture["CARGO_PKG_VERSION_PRE"], fixture["CARGO_CRATE_NAME"]),
                         ("demo-crate-2.3.4-rc.1", "0", "", "fixture"))

    def test_first_difference_names_the_line(self):
        self.assertEqual(grade_host_tools.first_difference("a\nb\n", "a\nc\n"),
                         "line 2: 'b' != 'c'")
        self.assertEqual(grade_host_tools.first_difference("a\n", "a\nb\n"),
                         "1 lines != 2 lines")

    def test_pre_unwind_stages_request_abort_even_with_pa40_installed(self):
        for stage in self.stages():
            outcomes = grade_host_tools.load()
            if stage == "pa36":
                self.assertFalse(outcomes["macros"])
                self.assertTrue(outcomes["scripts"])
                continue
            macro = next(item for item in outcomes["macros"] if "package" in item)
            with tempfile.TemporaryDirectory() as scratch, \
                    mock.patch.object(grade_host_tools.proc_macro_host, "build_graph") as build:
                grader = grade_host_tools.Grader(sys.executable, outcomes, {}, Path(scratch), jobs=1)
                grader.host(macro)
                self.assertEqual(build.call_args.kwargs["panic_strategy"], "abort")

    def test_a_macro_crate_that_uses_macros_gets_their_hosts_first(self):
        """PA39's herald uses probe through relay: probe's host is built first
        and handed to herald's graph session for relay."""
        self.addCleanup(grade_host_tools.select, grade_host_tools.NAME)
        grade_host_tools.select("pa39")
        outcomes = grade_host_tools.load()
        fixtures = [macro for macro in outcomes["macros"] if "package" in macro]
        self.assertEqual([macro["name"] for macro in fixtures], ["probe", "herald"])
        calls = []

        def build_graph(graph, inputs, compiler, timeout, arguments=(), *, panic_strategy):
            self.assertEqual(panic_strategy, "abort")
            name = graph["crate"]
            calls.append((name, [guest["name"] for guest in graph["guests"]], list(arguments)))
            return {"identity": name, "cached": False,
                    "interface": {"path": f"/hosts/{name}.interface", "sha256": name},
                    "executable": {"path": f"/hosts/{name}", "sha256": name}}

        with tempfile.TemporaryDirectory() as scratch:
            grader = grade_host_tools.Grader(sys.executable, {**outcomes, "macros": fixtures},
                                             {}, Path(scratch), jobs=2)
            with mock.patch.object(grade_host_tools.proc_macro_host, "build_graph", build_graph):
                grader.run_hosts()
        self.assertEqual(calls, [
            ("probe", ["probe"], []),
            ("herald", ["relay", "herald"], [
                "--source-guest-proc-macro-extern", "relay=probe=/hosts/probe.interface",
                "--source-guest-proc-macro-host", "relay=probe=/hosts/probe"])])
        self.assertTrue(all(row["passed"] for row in grader.rows))

    def test_suite_manifest_names_its_files(self):
        for stage in self.stages():
            suite = json.loads((grade_host_tools.STAGE / "tests/suite.json").read_text())
            self.assertEqual((suite["kind"], suite["stage"]), ("host-tools", stage))
            for key in ("outcomes", "oracles", "hosted_configuration"):
                self.assertTrue((grade_host_tools.STAGE / suite[key]).is_file(), key)


if __name__ == "__main__":
    unittest.main()

"""The cached stages and ladder must prove the same inputs as a fresh grade."""
import json
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import build_self_hosting as whole
from host_process import digest
import link_self_hosting as linker
import self_host as driver
import self_host_cache as cache
import self_host_ladder as ladder


class FrozenStage(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.work = Path(temp.name)
        self.seed = self.work / "stage0"
        self.seed.write_bytes(b"seed")
        self.tools = {"cppgm": "backend", "linker": "cc", "backend_lock": "lock"}
        self.graph = {"format": whole.FORMAT, "configuration": {
            "core": {"path": "core/lib.rs", "disambiguator": "test_core", "cfg": []},
            "guests": [{"name": "app", "edition": "2024", "path": "src/main.rs"}]},
            "source_sha256": "0" * 64, "stage0_sha256": digest(self.seed),
            "tools": self.tools, "bootstrap": {"artifact": "lowir", "optimization": 3}}
        self.start(whole, "tool_pins", return_value=self.tools)
        self.compile = self.start(whole, "build", side_effect=self.build)
        self.link = self.start(linker, "link", side_effect=self.build_link)
        self.target = self.work / "stage1/target"
        self.native = self.work / "stage1/native"

    def start(self, obj, method, **kwargs):
        patcher = patch.object(obj, method, **kwargs)
        self.addCleanup(patcher.stop)
        return patcher.start()

    def build(self, graph, sources, compiler, sha, folder, timeout):
        folder.mkdir()
        args, roots = whole.source_arguments(self.graph["configuration"])
        cmd = whole.command_line(compiler, args, roots[0], folder, self.graph)
        for name in ("compile.stdout", "compile.stderr"):
            (folder / name).touch()
        outputs = {}
        for name, path in whole.output_files(self.graph).items():
            (folder / path).write_bytes(b"object" if name != "native_links" else b'{"schema":1,"libraries":[]}')
            outputs[name] = whole.artifact(folder / path)
        cache.publish(folder / "receipt.json", {
            "format": whole.FORMAT, "graph": self.graph, "state": "complete", "profile": "strict",
            "bringup_records": 0, "outputs": outputs, "rustgm": whole.artifact(compiler),
            "environment": whole.COMPILER_ENVIRONMENT,
            "implementation_sha256": cache.file_hashes(cache.SCRIPTS, [*whole.SUPPORT, "build_self_hosting.py"]),
            "command": {"status": 0, "timed_out": False, "signal": None, "argv": cmd, "cwd": str(sources)}})

    def build_link(self, source, _, folder, cc, sha, *, timeout, optimization):
        folder.mkdir()
        path = source / "receipt.json"
        obj = folder / "unit-1.o"
        obj.write_bytes(b"object")
        binary = folder / "rustgm"
        binary.write_bytes(b"compiler")
        binary.chmod(0o755)
        commands = [("link", [str(cc), str(obj), "-lm", "-o", str(folder / "rustgm.incomplete")])]
        if self.graph["bootstrap"]["artifact"] == "lowir":
            commands.insert(0, ("unit-1-object", ["/cppgm", f"-O{optimization}", "-c",
                                                  str(source / "program.lowir"), "-o", str(obj)]))
        cache.publish(folder / "receipt.json", {
            "state": "complete", "target_receipt": str(path), "target_sha256": digest(path),
            "units": [{"unit": 1, "crate": "app", "artifacts": json.loads(path.read_bytes())["outputs"]}],
            "objects": [{"unit": 1, "path": str(obj), "sha256": digest(obj)}],
            "implementation_sha256": cache.file_hashes(cache.SCRIPTS, [
                *linker.SUPPORT, "build_self_hosting.py", "stage1_run.py", "link_self_hosting.py"]),
            "libraries": [], "tools": {"cppgm": {"sha256": "backend", "path": "/cppgm"}, "linker": {"path": str(cc), "sha256": sha},
                      "backend_lock_sha256": "lock", "object_optimization": optimization},
            "linked_compiler": whole.artifact(binary),
            "commands": [dict(name=name, argv=argv, cwd=str(folder), status=0, signal=None, timed_out=False)
                         for name, argv in commands]})

    def stage(self, number=1, force=False):
        cache.publish(self.work / "graph.json", self.graph)
        compiler = self.seed if number == 1 else self.native / "rustgm"
        return cache.stage(self.work, number, compiler, digest(compiler), Path("/cc"),
                           whole.fingerprint(self.graph), 60, force=force)[1]["reused"]

    def test_two_generations_recheck_hashes_and_keep_valid_stage_one(self):
        for mode in ("lowir", "object"):
            self.graph["bootstrap"]["artifact"] = mode
            self.assertFalse(self.stage()["frontend"])
            self.assertFalse(self.stage(2)["link"])
            self.assertTrue(self.stage()["link"])
            self.assertTrue(self.stage(2)["frontend"])
            driver.do_compare(self.work)
            driver.do_negative_controls(self.work)
            (self.work / "stage2/native/unit-1.o").write_bytes(b"broken")
            self.assertEqual(self.stage(2), {"frontend": True, "link": False})
            self.assertTrue(self.stage()["link"])
            (self.target / whole.output_files(self.graph)[mode]).write_bytes(b"broken")
            self.assertFalse(self.stage()["frontend"])
            (self.native / "rustgm").write_bytes(b"badbytes")
            self.assertFalse(self.stage()["link"])
            (self.target / "compile.stderr").write_text("bringup-blocker\tunit\tx\n")
            self.assertFalse(self.stage()["frontend"])
            self.assertFalse(self.stage(force=True)["frontend"])

    def test_reject_changed_link_command_even_with_updated_digest(self):
        self.stage()
        link = self.native / "receipt.json"
        receipt = json.loads(link.read_bytes())
        receipt["commands"][0]["argv"][1] = "-O0"
        cache.publish(link, receipt)
        mark = self.native.parent / "linked.json"
        cache.publish(mark, {**json.loads(mark.read_bytes()), "receipt_sha256": digest(link)})
        self.assertEqual(self.stage(), {"frontend": True, "link": False})

    def test_receipt_interruption_and_changed_inputs(self):
        self.stage()
        (self.native / "receipt.json").write_text("{")
        self.assertEqual(self.stage(), {"frontend": True, "link": False})
        (self.work / "stage1/compiled.json").unlink()
        self.assertFalse(self.stage()["frontend"])
        self.graph["source_sha256"] = "2" * 64
        self.assertFalse(self.stage()["frontend"])
        self.graph["bootstrap"]["optimization"] = 1
        self.assertFalse(self.stage()["frontend"])
        self.seed.write_bytes(b"changed")
        self.graph["stage0_sha256"] = digest(self.seed)
        self.assertFalse(self.stage()["frontend"])

    @patch.object(cache, "tools", return_value={"rustc": "one"})
    def test_cargo_toolchain_script_and_backend_identity(self, tools):
        def key():
            return cache.build_identity(self.work, self.graph, self.seed, Path("/cc"))
        original = key()
        (self.work / "notes.md").write_text("new notes")
        self.assertEqual(key(), original)
        for name in ("Cargo.lock", "Cargo.toml", "build.rs", "rust-toolchain.toml", "backend.lock.json"):
            before = key()
            (self.work / name).write_text("change")
            self.assertNotEqual(key(), before)
        before = key()
        tools.return_value = {"rustc": "two"}
        self.assertNotEqual(key(), before)


class Ladder(unittest.TestCase):
    def test_clean_full_ladder_installs_later_dependencies_before_pa32(self):
        setup = driver.setup_rust_src
        plan = [(label, []) for label in ("consumers:pa32", "consumers:pa37",
                                           "host-tools:pa38", "host-tools:pa39")]
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            work = root / "work"
            app = root / "rustgm"
            app.write_bytes(b"stage1")
            required = set(setup.PA37_ALL_CRATES) | set(setup.PA39_CRATES)

            def install(root, *, crates, cache_dir=None):
                for name, version, checksum in crates:
                    folder = root / "obj/vendor-crates" / f"{name}-{version}"
                    folder.mkdir(parents=True, exist_ok=True)
                    (folder / ".rustgm-verified-sha256").write_text(checksum)

            def grade(root, work, app, checks, receipt, **kwargs):
                self.assertEqual(checks, plan)
                self.assertEqual(len(list((root / "obj/vendor-crates").iterdir())), len(required))
                def key():
                    return ladder.evidence_key(root, ["grade"], "identity", "pa32", "consumers")

                first = key()
                install(root, crates=required)
                self.assertEqual(first, key())
                vendor = next((root / "obj/vendor-crates").iterdir())
                (vendor / "lib.rs").write_text("pub fn changed() {}")
                self.assertNotEqual(first, key())

            with (patch.object(driver, "full_ladder_plan", return_value=plan),
                  patch.object(setup, "ensure_rust_library") as library,
                  patch.object(setup, "ensure_vendor_crates", side_effect=install) as vendor,
                  patch.object(ladder, "run", side_effect=grade) as run):
                driver.prepare_ladder_sources(root, [("text:pa1", [])])
                library.assert_not_called()
                vendor.assert_not_called()
                driver.do_full_ladder(root, work, app=app, graded=True)
                library.assert_called_once_with(root)
                run.assert_called_once()

    def test_ladder_environment_only_keys_settings_sent_to_graders(self):
        root = Path("/course")
        with patch.dict("os.environ", {"PATH": "/bin", "LANG": "C"}, clear=True):
            initial = ladder.environment(root)
            with patch.dict("os.environ", {"CALLER_RUN_ID": "2", "RUSTGM_RESOURCE_LEASE": "3",
                                           "CARGO_TARGET_DIR": "obj/student", "MAKELEVEL": "1",
                                           "RUSTGM_COVERAGE_FILE": "a", "RUSTGM_TEST_APP": "b"}):
                self.assertEqual(ladder.environment(root), initial)
            for setting in ("PATH", "LANG", "LD_LIBRARY_PATH", "RUSTGM_RUST_SRC", "RUSTFLAGS"):
                with patch.dict("os.environ", {setting: "changed"}):
                    self.assertNotEqual(ladder.environment(root), initial)

    @patch.object(cache, "tools", return_value={})
    def test_full_evidence_required_even_when_summary_claims_success(self, tools):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            work = root / "obj"
            app = root / "stage1"
            app.write_bytes(b"candidate")
            path = root / "pa1/tests"
            path.mkdir(parents=True)
            cache.publish(path / "manifest.json", {"cases": [{"path": "x"}]})
            receipt = work / "ladder.json"
            plan = [("text:pa1", ["course", "--evidence-root", "out"])]

            def grade(command, **kwargs):
                report = Path(command[2]) / "pa1/1/results.json"
                cache.publish(report, {"stage": "pa1", "scope": "full", "app": str(app),
                                       "app_sha256": digest(app), "passed": True, "bless": False,
                                       "command": [str(app)], "cases": [{"path": "x", "passed": True}]})
                return subprocess.CompletedProcess(command, 0, b"ok", b"")

            def run(force=False):
                return ladder.run(root, work, app, plan, receipt, graded=True, force=force)["checks"][0]
            with patch.object(subprocess, "run", side_effect=grade) as proc:
                self.assertFalse(run()["reused"])
                self.assertTrue(run()["reused"])
                (root / "notes.md").touch()
                self.assertTrue(run()["reused"])
                (path / "x.ref").write_text("oracle edit")
                self.assertFalse(run()["reused"])
                app.write_bytes(b"new")
                self.assertFalse(run()["reused"])
                evidence = Path(run()["evidence"]["results"])
                evidence.unlink()
                self.assertFalse(run()["reused"])
                data = json.loads(receipt.read_bytes())
                cache.publish(receipt, {**data, "scope": "progress"})
                self.assertFalse(run()["reused"])
                cache.publish(receipt, {**data, "checks": []})
                self.assertFalse(run()["reused"])
                self.assertFalse(run(force=True)["reused"])
                proc.side_effect = KeyboardInterrupt
                with self.assertRaises(KeyboardInterrupt):
                    run(force=True)
                self.assertFalse(receipt.exists())

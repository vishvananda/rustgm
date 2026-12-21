"""Verify PA37 self-hosting student discovery, tree copying, and negative controls."""
from contextlib import redirect_stderr
from io import StringIO
import json
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import build_self_hosting as whole
import pa37_self_host


class Pa37SelfHost(unittest.TestCase):
    def test_graded_gate_rejects_o0_before_building(self):
        with (patch.object(sys, 'argv', ['pa37_self_host.py', '--optimization', '0', 'test']),
              redirect_stderr(StringIO()) as errors):
            with self.assertRaises(SystemExit) as status:
                pa37_self_host.main()
        self.assertEqual(status.exception.code, 2)
        self.assertIn('requires -O3 for both self-hosted stages', errors.getvalue())

    def test_copy_tree_regular_skips_symlinks_and_scratch_dirs(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            src, dst = root / "src", root / "dst"
            (src / "sub").mkdir(parents=True)
            (src / "Cargo.toml").write_text('[package]\nname = "example"\n')
            (src / "src/target").mkdir(parents=True)
            (src / "src/target/mod.rs").write_text("pub mod features;\n")
            (src / "src/target/features.rs").write_text("pub const AVX: bool = true;\n")
            (src / "build-cache").mkdir()
            (src / "build-cache/out").write_text("scratch")
            (src / ".git").mkdir()
            (src / "target").mkdir()
            (src / "sub/a.rs").write_text("fn main() {}\n")
            (src / ".git/HEAD").write_text("ref\n")
            (src / "target/out").write_text("bin\n")
            (src / ".rustgm-verified-sha256").write_text("deadbeef\n")
            (src / "link.rs").symlink_to(src / "sub/a.rs")
            pa37_self_host.copy_tree_regular(src, dst, cargo_target=src / "build-cache")
            self.assertFalse((dst / "build-cache").exists())
            self.assertEqual((dst / "src/target/mod.rs").read_text(), "pub mod features;\n")
            self.assertEqual((dst / "src/target/features.rs").read_text(), "pub const AVX: bool = true;\n")
            self.assertTrue((dst / "sub/a.rs").is_file())
            self.assertFalse((dst / ".git").exists())
            self.assertFalse((dst / "target").exists())
            self.assertFalse((dst / ".rustgm-verified-sha256").exists())
            self.assertFalse((dst / "link.rs").exists())

    def test_discover_student_configuration_from_cargo_manifest(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "student"
            sources = Path(directory) / "sources"
            (root / "src").mkdir(parents=True)
            (root / "Cargo.toml").write_text(
                '[package]\nname = "rustgm-student"\nversion = "0.1.0"\nedition = "2024"\n\n'
                '[lib]\nname = "rustgm"\npath = "src/lib.rs"\n\n'
                '[[bin]]\nname = "rustgm"\npath = "src/main.rs"\n'
            )
            (root / "Cargo.lock").write_text(
                'version = 4\n\n[[package]]\nname = "rustgm-student"\nversion = "0.1.0"\n'
            )
            (root / "src/target").mkdir()
            (root / "src/lib.rs").write_text("mod target; pub use target::answer;\n")
            module = root / "src/target/mod.rs"
            module.write_text("pub fn answer() -> u32 { 42 }\n")
            (root / "src/main.rs").write_text("fn main() { let _ = rustgm::answer(); }\n")
            self.assertFalse(pa37_self_host.is_maintainer_repo(root))
            config = pa37_self_host.discover_student_configuration(root, sources)
            guest_names = [g["name"] for g in config["guests"]]
            self.assertEqual(guest_names[-2:], ["rustgm", "app"])
            self.assertTrue((sources / "src/main.rs").is_file())
            self.assertEqual((sources / "src/target/mod.rs").read_bytes(), module.read_bytes())
            previous = whole.fingerprint(whole.inventory(sources.resolve()))
            module.write_text("pub fn answer() -> u32 { 43 }\n")
            changed = root.parent / "changed"
            pa37_self_host.discover_student_configuration(root, changed)
            self.assertNotEqual(whole.fingerprint(whole.inventory(changed.resolve())), previous)
            # Validated by build_self_hosting's strict configuration checker.
            whole.source_arguments(config)
            (root / "pa37").mkdir()
            (root / "pa37/student-configuration.json").write_text(json.dumps(config))
            custom = Path(directory) / "custom"
            self.assertEqual(pa37_self_host.discover_student_configuration(root, custom), config)
            self.assertTrue((custom / "src/main.rs").is_file())

    def test_existing_cargo_seed_is_refreshed_before_the_freeze(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            existing = work / "rustgm"
            existing.write_bytes(b"old")
            with (patch.dict("os.environ", {}, clear=True),
                  patch.object(pa37_self_host, "default_linker", return_value=Path("/cc")),
                  patch.object(pa37_self_host, "default_stage0", return_value=existing),
                  patch.object(pa37_self_host, "build_stage0", return_value=existing) as cargo,
                  patch.object(pa37_self_host, "do_stage1") as first,
                  patch.object(sys, "argv", ["driver", "--work", directory, "--artifact", "lowir", "stage1"])):
                self.assertEqual(pa37_self_host.main(), 0)
                cargo.assert_called_once_with(pa37_self_host.ROOT)
                self.assertEqual(first.call_args.args[2], existing)
                self.assertEqual(first.call_args.kwargs["artifact"], "lowir")

    def test_negative_controls_reject_perturbed_binary_and_bringup_stderr(self):
        with tempfile.TemporaryDirectory() as directory:
            work = Path(directory)
            config = {
                "core": {"path": "core/lib.rs", "disambiguator": "core_test", "cfg": []},
                "guests": [{"name": "app", "edition": "2024", "path": "app/main.rs"}],
            }
            arguments, roots = whole.source_arguments(config)
            graph = {
                "format": whole.FORMAT,
                "configuration": config,
                "source_sha256": "0" * 64,
                "stage0_sha256": "1" * 64,
            }
            for stage in ("stage1", "stage2"):
                tdir = work / stage / "target"
                ndir = work / stage / "native"
                tdir.mkdir(parents=True)
                ndir.mkdir(parents=True)
                lowir = tdir / "program.lowir"
                links = tdir / "program.native-links.json"
                exe = ndir / "rustgm"
                lowir.write_bytes(b"lowir-module-v1\n")
                links.write_text('{"schema": 1, "libraries": []}\n')
                exe.write_bytes(b"\x7fELFstage-binary")
                (tdir / "compile.stdout").write_bytes(b"")
                (tdir / "compile.stderr").write_bytes(b"")
                compiler_path = str(work / "stage1/native/rustgm") if stage == "stage2" else str(work / "stage0")
                compiler_sha = pa37_self_host.digest(work / "stage1/native/rustgm") if stage == "stage2" else "1" * 64
                receipt = {
                    "format": whole.FORMAT,
                    "state": "complete",
                    "profile": "strict",
                    "bringup_records": 0,
                    "graph": graph,
                    "implementation_sha256": {},
                    "rustgm": {"path": compiler_path, "bytes": 1, "sha256": compiler_sha},
                    "environment": whole.COMPILER_ENVIRONMENT,
                    "command": {
                        "argv": whole.command_line(compiler_path, arguments, roots[0], tdir),
                        "status": 0,
                        "timed_out": False,
                        "signal": None,
                    },
                    "outputs": {
                        "lowir": {"path": str(lowir), "bytes": lowir.stat().st_size,
                                  "sha256": pa37_self_host.digest(lowir)},
                        "native_links": {"path": str(links), "bytes": links.stat().st_size,
                                         "sha256": pa37_self_host.digest(links)},
                    },
                }
                (tdir / "receipt.json").write_text(json.dumps(receipt, indent=2) + "\n")
            result = pa37_self_host.do_negative_controls(work)
            self.assertTrue(result["perturbed_stage2_rejected"])
            self.assertTrue(result["bringup_record_rejected"])

    def test_parse_bridge_directives_and_full_ladder_plan(self):
        stdout = (
            "cargo::rustc-link-search=native=/opt/cppgm/lib\n"
            "cargo::rustc-link-lib=static=urc_c_api\n"
            "cargo::rustc-link-lib=dylib=dl\n"
            "cargo::rustc-env=RUSTGM_BRIDGE_RELEASE=v0.15.4\n"
        )
        search, libs, envs = pa37_self_host.parse_bridge_directives(stdout)
        self.assertEqual(search, ["/opt/cppgm/lib"])
        self.assertEqual(libs, [{"kind": "static", "name": "urc_c_api"}, {"kind": "dylib", "name": "dl"}])
        self.assertEqual(envs, {"RUSTGM_BRIDGE_RELEASE": "v0.15.4"})
        with self.assertRaises(ValueError):
            pa37_self_host.parse_bridge_directives("cargo::error=missing abi\n")

        checks = pa37_self_host.full_ladder_plan(pa37_self_host.ROOT, Path("/tmp/stage1"), Path("/tmp/work"))
        labels = [label for label, _ in checks]
        self.assertIn("text:pa1", labels)
        self.assertIn("text:pa44", labels)
        self.assertIn("consumers:pa32", labels)
        self.assertIn("consumers:pa35", labels)
        self.assertIn("consumers:pa36", labels)
        self.assertIn("driver:pa34", labels)
        self.assertIn("host-graph:archive", labels)
        self.assertIn("host-tools:pa38", labels)
        self.assertIn("host-tools:pa39", labels)
        self.assertIn("native:pa11", labels)
        self.assertIn("hosted:pa40-unwind", labels)
        self.assertIn("hosted:pa41-editions", labels)
        self.assertIn("hosted:pa42-target-intrinsics", labels)
        self.assertIn("--run-supported", dict(checks)["hosted:pa42-fixtures"])
        self.assertFalse(any("pa37_self_host.py" in str(arg) for _, cmd in checks for arg in cmd))
        self.assertIn("hosted:pa43-async", labels)
        self.assertIn("hosted:pa44-source-transport", labels)
        self.assertIn("cargo:pa46", labels)
        self.assertTrue(dict(checks)["cargo:pa46"][1].endswith("scripts/grade_cargo.py"))

    def test_ladder_installs_the_cargo_graph_before_grading(self):
        import setup_rust_src
        with (patch.object(setup_rust_src, "ensure_rust_library") as library,
              patch.object(setup_rust_src, "ensure_vendor_crates") as vendor):
            pa37_self_host.prepare_ladder_sources(pa37_self_host.ROOT, [("cargo:pa46", [])])
        library.assert_called_once()
        names = {name for name, _, _ in vendor.call_args.kwargs["crates"]}
        self.assertTrue({"serde", "serde_json", "syn"} <= names)

    def test_proc_macro_host_abort_guests_derived_from_recorded_graph(self):
        import proc_macro_host
        guests = proc_macro_host.abort_library_guests()
        self.assertEqual([g["name"] for g in guests], ["rustc_literal_escaper", "proc_macro"])
        self.assertIn('feature="rustc-dep-of-std"', guests[0]["cfg"])
        self.assertIn('feature="rustc-dep-of-std"', guests[1]["cfg"])


if __name__ == "__main__":
    unittest.main()

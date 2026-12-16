"""Verify consumer suite loading, guest graph assembly, and execution oracle checks."""
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import grade_consumers


class GradeConsumers(unittest.TestCase):
    def test_committed_consumer_suites_validate_hashes_and_inventory(self):
        expected_counts = {"pa32": 18, "pa33": 13, "pa35": 12, "pa36": 14}
        for stage, expected in expected_counts.items():
            with self.subTest(stage=stage):
                suite, outcomes, _ = grade_consumers.load_suite(grade_consumers.ROOT, stage)
                self.assertEqual(suite["stage"], stage)
                self.assertEqual(len(outcomes["cases"]), expected)

    def test_compile_rejections_require_the_expected_diagnostic_and_normal_failure(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            diagnostic = "no global memory allocator found"

            def check(status, message):
                program = "import sys; print(sys.argv[1], file=sys.stderr); sys.exit(int(sys.argv[2]))"
                return grade_consumers.run_compiler(
                    [sys.executable, "-c", program, message, str(status)], cwd=root, env={},
                    stdout_path=root / "out", stderr_path=root / "err", rejection=diagnostic,
                )

            check(1, diagnostic)
            for status, message in [(0, diagnostic), (86, diagnostic), (1, "unrelated type error")]:
                with self.subTest(status=status, message=message), self.assertRaises(ValueError):
                    check(status, message)

    def test_whole_graph_guests_include_expected_crates_by_strategy(self):
        lib = Path("/sysroot/library")
        vendor = Path("/vendor")
        cfgs, alloc_guests, _, _ = grade_consumers.whole_graph_guests("whole-graph-alloc", lib, vendor)
        self.assertEqual(cfgs, [])
        self.assertEqual(alloc_guests[-1], f"alloc@2024={lib}/alloc/src/lib.rs")
        self.assertFalse(any(arg.startswith("std@") for arg in alloc_guests))

        # F1: std's recorded script output is std's alone, not a global cfg.
        cfgs, std_guests, std_cfgs, env = grade_consumers.whole_graph_guests("whole-graph-std", lib, vendor)
        self.assertEqual(cfgs, [])
        self.assertNotIn("STD_ENV_ARCH", env)
        self.assertIn("std=backtrace_in_libstd", std_cfgs)
        self.assertIn("std=STD_ENV_ARCH=x86_64", std_cfgs)
        self.assertIn('hashbrown=feature="rustc-internal-api"', std_cfgs)
        self.assertTrue(any(arg.startswith("std@2024=") for arg in std_guests))

        _, uni_guests, uni_cfgs, _ = grade_consumers.whole_graph_guests("whole-graph-unicode", lib, vendor)
        self.assertTrue(any(arg.startswith("unicode_normalization@2018=") for arg in uni_guests))
        self.assertIn('tinyvec=feature="alloc"', uni_cfgs)

        _, core_guests, core_cfgs, _ = grade_consumers.whole_graph_guests(
            "whole-graph-core-crates", lib, vendor,
            script_outputs={"serde_core": {"cfgs": [], "env": {"OUT_DIR": "/out/serde_core"}}},
        )
        self.assertFalse(any(arg.startswith("alloc@") for arg in core_guests))
        self.assertFalse(any(arg.startswith("std@") for arg in core_guests))
        self.assertIn(f"itoa@2021={vendor}/itoa-1.0.18/src/lib.rs", core_guests)
        self.assertIn(f"serde_core@2021={vendor}/serde_core-1.0.228/src/lib.rs", core_guests)
        self.assertIn("serde_core=OUT_DIR=/out/serde_core", core_cfgs)

        _, alloc_c_guests, alloc_c_cfgs, _ = grade_consumers.whole_graph_guests(
            "whole-graph-alloc-crates", lib, vendor,
            script_outputs={
                "serde_core": {"cfgs": [], "env": {"OUT_DIR": "/out/serde_core"}},
                "serde_json": {"cfgs": ['fast_arithmetic="64"'], "env": {}},
                "zmij": {"cfgs": [], "env": {}},
            },
        )
        self.assertTrue(any(arg.startswith("alloc@2024=") for arg in alloc_c_guests))
        self.assertFalse(any(arg.startswith("std@") for arg in alloc_c_guests))
        self.assertIn(f"serde_json@2021={vendor}/serde_json-1.0.151/src/lib.rs", alloc_c_guests)
        self.assertIn('serde_json=feature="alloc"', alloc_c_cfgs)
        self.assertIn('serde_json=fast_arithmetic="64"', alloc_c_cfgs)

    def test_verify_execution_checks_stdout_status_and_stderr(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            (root / "expected.out").write_text("ok\n")
            script = root / "prog.sh"
            script.write_text("#!/bin/sh\nprintf 'ok\\n'\n")
            script.chmod(0o755)
            case = {
                "name": "demo", "stdout": "expected.out", "status": 0,
                "args": [], "stdin": "", "env": {}, "stderr": "",
            }
            runs = grade_consumers.verify_execution(script, case, {"folder": root, "work": root}, repeats=2)
            self.assertEqual(len(runs), 2)

            (root / "expected.out").write_text("different\n")
            with self.assertRaisesRegex(ValueError, "stdout differs"):
                grade_consumers.verify_execution(script, case, {"folder": root, "work": root}, repeats=1)

            (root / "expected.out").write_text("ok\n")
            case["status"] = 1
            with self.assertRaisesRegex(ValueError, "exit 0, expected 1"):
                grade_consumers.verify_execution(script, case, {"folder": root, "work": root}, repeats=1)


if __name__ == "__main__":
    unittest.main()

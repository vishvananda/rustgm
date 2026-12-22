"""A hosted batch reserves room for original std and its own selector."""
import json
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock, call, patch

from check_hosted_fixture import SOURCE_GUEST_LIMIT, check_rejection, oracle, qualify_batch


class HostedBatch(TestCase):
    def setUp(self):
        workspace = TemporaryDirectory()
        self.addCleanup(workspace.cleanup)
        self.root = Path(workspace.name)

    def make_fixtures(self, count):
        paths = [self.root / f"fixture-{i}.json" for i in range(count)]
        for path in paths:
            path.touch()
        return paths

    @patch("check_hosted_fixture.host_tools.build")
    def test_rejections_share_library_but_keep_separate_diagnostics(self, build):
        def reject(name, *args, cache, prepare, **kwargs):
            folder = cache / name
            sources, target = folder / "sources", folder / "target"
            sources.mkdir(parents=True)
            target.mkdir()
            prepare(sources, folder, name)
            (target / "program.lowir").touch()
            (target / "receipt.json").write_text(json.dumps(
                {"command": {"status": 1, "timed_out": False}}))
            (target / "compile.stderr").write_text(name)
            raise ValueError("compilation failed")

        build.side_effect = reject
        cache = self.root / "cache"
        for name in ("first", "second", "different"):
            expected = "first" if name == "different" else name
            plan = {"panic_strategy": "abort", "compile_error": {"rustgm": expected}}
            args = (name, plan, Path("main.rs"), Mock(), [], cache)
            folder = cache / name
            if name == expected:
                check_rejection(*args)
            else:
                with self.assertRaisesRegex(ValueError, "compilation failed"):
                    check_rejection(*args)
            self.assertEqual((folder / "sources").exists(), name != expected)
            self.assertEqual((folder / "target/program.lowir").exists(), name != expected)
            self.assertEqual((folder / "target/compile.stderr").read_text(), name)

    @staticmethod
    def fixture(path):
        return path.name, {"panic_strategy": "abort"}, path

    @patch("check_hosted_fixture.qualify_graph")
    @patch("check_hosted_fixture.host_tools.session", return_value={"guests": [None] * 5})
    @patch("check_hosted_fixture.fixture", side_effect=fixture)
    def test_keeps_ordinary_batch_path_at_capacity(self, fixture_loader, session, execute):
        capacity = SOURCE_GUEST_LIMIT - 6
        files = self.make_fixtures(capacity)
        expected = [self.fixture(file.resolve()) for file in files]
        qualify_batch("app", files, Path("out"))
        session.assert_called_once_with((), panic_strategy="abort")
        execute.assert_called_once_with("app", expected, Path("out"), "abort",
                                        cpu_policy="strict")
        self.assertEqual(fixture_loader.call_count, capacity)

    @patch("check_hosted_fixture.qualify_graph")
    @patch("check_hosted_fixture.host_tools.session", return_value={"guests": [None] * 5})
    @patch("check_hosted_fixture.fixture", side_effect=fixture)
    def test_all_cases_and_cpu_policy_reach_a_bounded_graph(self, fixture_loader, session, execute):
        capacity = SOURCE_GUEST_LIMIT - 6
        files = self.make_fixtures(capacity * 2 + 1)
        expected = [self.fixture(file.resolve()) for file in files]
        qualify_batch("app", files, Path("out"), cpu_policy="avx512")
        session.assert_called_once_with((), panic_strategy="abort")
        self.assertEqual(fixture_loader.call_count, len(files))
        self.assertEqual(execute.call_args_list, [
            call("app", expected[:capacity], Path("out/part-01"), "abort", cpu_policy="avx512"),
            call("app", expected[capacity:2 * capacity], Path("out/part-02"), "abort",
                 cpu_policy="avx512"),
            call("app", expected[2 * capacity:], Path("out/part-03"), "abort",
                 cpu_policy="avx512"),
        ])


class HostedOracle(TestCase):
    @patch("check_hosted_fixture.compare")
    def test_only_the_named_oracle_uses_its_independent_rust_release(self, compare):
        check = Mock(folder=Path("out"))
        plan = {"edition": "2024", "target": "x86_64-unknown-linux-gnu",
                "panic_strategy": "abort"}
        source = Path("code.rs")
        oracle(check, plan, source)
        oracle(check, {**plan, "rustc_oracle_toolchain": "1.100.0"}, source)
        calls = check.run.call_args_list
        self.assertEqual(calls[0].args[1][0], "rustc")
        self.assertEqual(calls[1].args[1][:4], ["rustup", "run", "1.100.0", "rustc"])
        self.assertEqual(calls[0].args[1][1:], calls[1].args[1][4:])
        self.assertEqual(compare.call_count, 2)


class HostedCapabilities(TestCase):
    def exercise(self, root, supported, policy, *, failing=False):
        import check_hosted_fixture as hosted
        cases = []
        for name, flags in (("base", []), ("wide", ["avx512f", "gfni"]), ("gfni", ["gfni"])):
            source = root / f"{name}.rs"
            source.write_text("fn main() {}")
            cases.append((name, {"edition": "2024", "required_cpu_features": flags}, source))
        with (patch.object(hosted, "cpu_features", return_value=set(supported)),
              patch.object(hosted, "oracle") as oracle_call,
              patch.object(hosted, "compare") as compare,
              patch.object(hosted.host_tools, "build", return_value={"executable": {"path": "app"}}) as build):
            if failing:
                compare.side_effect = ValueError("wrong output")
            hosted.qualify_graph(root / "app", cases, root / "output", "abort", cpu_policy=policy)
            self.assertEqual([g["name"] for g in build.call_args.args[1]], ["fixture_0", "fixture_1", "fixture_2", "app"])
            self.assertEqual(oracle_call.call_count, 3)
            return ([entry.kwargs["execute"] for entry in oracle_call.call_args_list],
                    [entry.args[-1] for entry in compare.call_args_list])

    def test_portable_execution_depends_on_all_features(self):
        import json
        for flags, runs in (([], [True, False, False]), (["gfni"], [True, False, True]),
                            (["gfni", "avx512f"], [True, True, True])):
            with self.subTest(flags=flags), TemporaryDirectory() as folder:
                root = Path(folder)
                oracle_runs, native = self.exercise(root, flags, "supported")
                self.assertEqual(oracle_runs, runs)
                self.assertEqual(native, [(str(i),) for i, run in enumerate(runs) if run])
                evidence = json.loads((root / "output/coverage.json").read_text())
                self.assertEqual(len(evidence["executed"]), sum(runs))
                self.assertEqual(len(evidence["compile_only"]), 3 - sum(runs))

    def test_strict_modes_and_supported_failures_still_fail(self):
        for policy in ("strict", "avx512"):
            with TemporaryDirectory() as folder, self.assertRaisesRegex(ValueError, "gfni"):
                self.exercise(Path(folder), [], policy)
        with TemporaryDirectory() as folder, self.assertRaisesRegex(ValueError, "wrong output"):
            self.exercise(Path(folder), [], "supported", failing=True)

    def test_flags_use_common_capabilities_and_reject_typos(self):
        import check_hosted_fixture as hosted
        with patch.object(Path, "read_text", return_value="flags : sse2 gfni\nflags : sse2 avx2\n"):
            self.assertEqual(hosted.cpu_features(), {"sse2"})
        with patch.object(Path, "read_text", side_effect=FileNotFoundError):
            self.assertFalse(hosted.cpu_features())
        self.assertEqual(hosted.required_features({"required_cpu_features": ["avx512fp16"]}), {"avx512_fp16"})
        with self.assertRaisesRegex(ValueError, "unknown required"):
            hosted.required_features({"required_cpu_features": ["avx521"]})

    @patch("check_hosted_fixture.compare")
    def test_unsupported_oracle_is_still_compiled(self, compare):
        check = Mock(folder=Path("out"))
        oracle(check, {"edition": "2024", "target": "x86_64-unknown-linux-gnu", "panic_strategy": "abort"},
               Path("code.rs"), execute=False)
        check.run.assert_called_once()
        compare.assert_not_called()


class InstalledFixtures(TestCase):
    def test_pa46_uses_one_sysroot_for_success_and_expected_error(self):
        import check_hosted_fixture as hosted

        with TemporaryDirectory() as folder:
            root = Path(folder)
            compiler = root / "bin/rustgm"
            compiler.parent.mkdir()
            compiler.touch()
            ok, bad = (hosted.ROOT / "pa41/tests" / f"hosted-edition-safety-{case}.json"
                       for case in ("legacy", "modern"))
            with (patch("grade_cargo.toolchain", return_value=compiler) as install,
                  patch.object(hosted.Check, "run") as run,
                  patch.object(hosted, "coverage") as coverage):
                run.return_value = Mock(stdout=b"", stderr=b"")
                hosted.qualify_installed(compiler, [ok, bad], root / "evidence", cpu_policy="strict")
            install.assert_called_once_with(compiler)
            self.assertEqual([row.args[0] for row in run.call_args_list],
                             ["rustc", "rustc-run", "rustgm", "rustgm-run", "rustc", "rustgm"])
            for index, edition in [(2, "2021"), (5, "2024")]:
                self.assertEqual(run.call_args_list[index].args[1][0], compiler)
                self.assertIn(f"--edition={edition}", run.call_args_list[index].args[1])
            self.assertEqual(run.call_args_list[5].kwargs["expected"], 1)
            self.assertEqual(run.call_args_list[5].kwargs["codes"],
                             (json.loads(bad.read_text())["compile_error"]["rustgm"],))
            self.assertEqual(coverage.call_args_list[0].args[0]["executed"],
                             ["pa41-hosted-edition-safety-legacy"])
            self.assertEqual(coverage.call_args_list[1].args[0]["rejected"],
                             ["pa41-hosted-edition-safety-modern"])


class HostedLowIR(TestCase):
    PROGRAM = """\
function @entry() -> void {
  block ^b0:
    call void @helper()
    return void
}
function @helper() -> void {
  block ^b0:
    call void @entry()
    return void
}
function @other() -> void {
  block ^b0:
    unreachable
}
"""

    def test_scope_and_recursion(self):
        from check_hosted_fixture import check_lowir
        check_lowir(self.PROGRAM, ["* has unreachable", "@entry has ^function @entry",
                                  "@entry lacks call void @entry", "@entry reaches call void @entry",
                                  "@entry avoids unreachable"])
        for row in ["@entry has unreachable", "@helper avoids call void", "@other reaches call void",
                    "@missing lacks unreachable", "@missing avoids call void"]:
            with self.subTest(row=row), self.assertRaises(ValueError):
                check_lowir(self.PROGRAM, [row])

    def test_reified_function(self):
        from check_hosted_fixture import check_lowir
        indirect = self.PROGRAM.replace("call void @helper()", "%t0 = addr @other")
        check_lowir(indirect, ["@entry reaches unreachable", "@entry avoids call void"])
        with self.assertRaises(ValueError):
            check_lowir(indirect, ["@entry avoids unreachable"])

    def test_bad_checks(self):
        from check_hosted_fixture import lowir_checks
        for rows in [[], [4], ["* reaches x"], ["bad"], ["@entry has ["]]:
            with self.subTest(rows=rows), self.assertRaises(ValueError):
                lowir_checks(rows)

    def test_optimized_overflow_flag(self):
        from check_hosted_fixture import compile_options
        plan = {"edition": "2024", "target": "x86_64-unknown-linux-gnu",
                "panic_strategy": "abort", "installed_o3_overflow_checks": False}
        self.assertIn("-Coverflow-checks=yes", compile_options(plan))
        self.assertIn("-Coverflow-checks=no", compile_options(plan, optimized=True))

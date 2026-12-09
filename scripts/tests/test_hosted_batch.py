"""A hosted batch reserves room for original std and its own selector."""
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest import TestCase
from unittest.mock import Mock, call, patch

from check_hosted_fixture import SOURCE_GUEST_LIMIT, oracle, qualify_batch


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
                                        allow_missing_avx512=False)
        self.assertEqual(fixture_loader.call_count, capacity)

    @patch("check_hosted_fixture.qualify_graph")
    @patch("check_hosted_fixture.host_tools.session", return_value={"guests": [None] * 5})
    @patch("check_hosted_fixture.fixture", side_effect=fixture)
    def test_all_cases_and_cpu_policy_reach_a_bounded_graph(self, fixture_loader, session, execute):
        capacity = SOURCE_GUEST_LIMIT - 6
        files = self.make_fixtures(capacity * 2 + 1)
        expected = [self.fixture(file.resolve()) for file in files]
        qualify_batch("app", files, Path("out"), allow_missing_avx512=True)
        session.assert_called_once_with((), panic_strategy="abort")
        self.assertEqual(fixture_loader.call_count, len(files))
        self.assertEqual(execute.call_args_list, [
            call("app", expected[:capacity], Path("out/part-01"), "abort", allow_missing_avx512=True),
            call("app", expected[capacity:2 * capacity], Path("out/part-02"), "abort",
                 allow_missing_avx512=True),
            call("app", expected[2 * capacity:], Path("out/part-03"), "abort",
                 allow_missing_avx512=True),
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

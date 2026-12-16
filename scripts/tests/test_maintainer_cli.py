"""A compiler switch must select a new executable and reuse only the harness."""
import os
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import maintainer_cli as cli


class PrebuiltCompilerTests(unittest.TestCase):
    def test_exact_regular_and_ignored_selection(self):
        listing = "suite::a: test\nsuite::native: test\nother::a: test\n"
        ignored = "suite::native: test\n"
        for native, expected in [(True, "suite::native"), (False, "suite::a")]:
            self.assertEqual(cli.selected("group", [("suite", None)], listing, ignored,
                                          native, explicit=True), [expected])
        for selectors in [[("suite", "native")], [("suite", "a"), ("suite", "native")],
                          [("suite", "unknown")], [("suite", None), ("suite", "a")]]:
            with self.subTest(selectors=selectors), self.assertRaises(ValueError):
                cli.selected("group", selectors, listing, ignored, False, explicit=True)

    def test_cache_is_independent_of_app_and_checks_both_inputs_and_binary(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            tree = root / "dev/tests/suites/example"
            tree.mkdir(parents=True)
            source = tree / "mod.rs"
            source.write_text("#[test] fn example() {}")
            builds = []
            apps = []
            app = root / "compiler"
            app.write_text("first")
            app.chmod(0o755)
            args = SimpleNamespace(app=app, suites=[], ignored=False)

            def invoke(command, *, cwd, env, **kwargs):
                self.assertNotIn("CARGO_BIN_EXE_rustgm", env)
                if command[0] == "rustc":
                    builds.append(command)
                    self.assertIn("--test", command)
                    out = Path(command[command.index("-o") + 1])
                    out.write_text("test harness")
                    out.chmod(0o755)
                else:
                    apps.append(env["RUSTGM_TEST_APP"])
                    self.assertIn("example::example", command)
                return SimpleNamespace(returncode=0)

            def output(command, **kwargs):
                if command[0] == "rustc":
                    return b"pinned compiler"
                return "" if "--ignored" in command else "example::example: test\n"

            def run():
                self.assertEqual(cli.run({"example": "suite_example"}, args, root=root), 0)

            with patch.dict(os.environ, CARGO_BIN_EXE_rustgm="unrelated"), \
                    patch.object(cli.subprocess, "run", side_effect=invoke), \
                    patch.object(cli.subprocess, "check_output", side_effect=output):
                run()
                args.app = root / "other"
                args.app.write_text("second")
                args.app.chmod(0o755)
                run()
                self.assertEqual(apps, [str(app.resolve()), str(args.app.resolve())])
                self.assertEqual(len(builds), 1)
                (root / "obj/rust/maintainer-cli/suite_example").write_text("damaged")
                run()
                source.write_text("#[test] fn updated() {}")
                run()
                self.assertEqual(len(builds), 3)

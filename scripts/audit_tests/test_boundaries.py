"""Production fixture access stays forbidden while test inputs remain usable."""
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from rust_audit import inspect_file


class AuditBoundaries(unittest.TestCase):
    def inspect(self, relative, source):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            path = root / relative
            path.parent.mkdir(parents=True)
            path.write_text(source)
            return inspect_file(path, root, {})[0]

    def test_fixture_paths_are_allowed_only_in_integration_tests(self):
        source = 'fn source() -> &\'static str { "../pa10/tests/spec/example.rs" }'
        for relative in ("dev/src/body/example.rs", "dev/bin/example.rs"):
            with self.subTest(path=relative):
                self.assertIn("compiler contains a fixture/reference dependency",
                              self.inspect(relative, source))
        self.assertEqual(self.inspect("dev/tests/example.rs", source), [])

    def test_body_dependencies_remain_directed(self):
        for dependency in ("resolve", "lex", "sema", "types"):
            with self.subTest(dependency=dependency):
                self.assertEqual(self.inspect("dev/src/body/example.rs",
                                              f"use crate::{dependency}::Example;"), [])
        for owner, dependency in (("body", "native"), ("body", "lower"), ("lowir", "body")):
            with self.subTest(owner=owner, dependency=dependency):
                findings = self.inspect(f"dev/src/{owner}/example.rs",
                                        f"use crate::{dependency}::Example;")
                self.assertTrue(any("forbidden phase dependency" in finding for finding in findings))

    def test_sol_modules_follow_the_same_phase_rules(self):
        self.assertEqual(self.inspect("dev/src/syntax/items.rs",
                                      "use crate::{source::Span, lexer::Kind, attribute::Input};"), [])
        for path, source in (
            ("dev/src/lexer.rs", "use crate::parser::Parser;"),
            ("dev/src/parser/expression.rs", "use crate::{lexer::Token, names::{types::Checker}};"),
            ("dev/src/names/types/ir/loans.rs", "use crate::backend::Open;"),
            ("dev/src/names/types.rs", "use crate::names::types::ir::lowir::Program;"),
            ("dev/src/names/types.rs", "use crate::{names::{types::{ir::lowir::*}}};"),
            ("dev/src/names/types.rs", "use crate::names::types::ir as Cfg;"),
            ("dev/src/names/types.rs", "fn f() { crate::names::types::ir::lower(); }"),
            ("dev/src/names/types/ir/lowir/model.rs", "use crate::names::types::Checker;"),
        ):
            with self.subTest(path=path):
                self.assertTrue(any("forbidden phase dependency" in finding
                                    for finding in self.inspect(path, source)))

    def test_visibility_scope_is_distinct_from_a_dependency(self):
        model = "dev/src/names/types/ir/lowir/model.rs"
        scope = "pub(in crate::names::types)"
        self.assertEqual(self.inspect(model, f"struct Entry {{ {scope} slot: u32 }}"), [])
        for source in (
            f"struct Entry {{ {scope} slot: crate::names::types::Checker }}",
            f"{scope} use crate::names::types::Checker;",
            f"{scope} fn check() {{ crate::names::types::check(); }}",
        ):
            with self.subTest(source=source):
                self.assertEqual(self.inspect(model, source),
                                 ["line 1: forbidden phase dependency lowir -> sema"])

    def test_macro_tokens_do_not_give_the_frontend_driver_access(self):
        for path in ('dev/src/names/expansion.rs', 'dev/src/syntax/configuration.rs'):
            with self.subTest(path=path):
                self.assertEqual(self.inspect(path, 'use crate::procedural::Kind;'), [])
                self.assertTrue(any('forbidden phase dependency' in error
                                    for error in self.inspect(path, 'use crate::driver::procedural::Hosts;')))
        self.assertTrue(any('forbidden phase dependency' in error
                            for error in self.inspect('dev/src/procedural.rs', 'use crate::names::Graph;')))

    def test_env_inequality_in_a_macro_is_not_a_process_read(self):
        path = "dev/src/names/types/store.rs"
        comparison = "fn f() { let _ = matches!(value, Some(env) if env != UNIT); }"
        self.assertEqual(self.inspect(path, comparison), [])
        for expression in ('env!("MODE")', 'option_env ! {"MODE"}', 'std::env::var("MODE")'):
            with self.subTest(expression=expression):
                findings = self.inspect(path, f"fn f() {{ let _ = {expression}; }}")
                self.assertTrue(any("environment" in finding for finding in findings))

    def test_defining_proof_pipeline_preserves_phase_direction(self):
        for owner, dependencies in (("pipeline", ("sema", "body", "borrow")),
                                    ("lower", ("pipeline",))):
            for dependency in dependencies:
                with self.subTest(owner=owner, dependency=dependency):
                    self.assertEqual(self.inspect(f"dev/src/{owner}/example.rs",
                                                  f"use crate::{dependency}::Example;"), [])
        for owner, dependency in (("sema", "pipeline"), ("body", "pipeline"),
                                  ("borrow", "pipeline"), ("pipeline", "lower"),
                                  ("pipeline", "native")):
            with self.subTest(owner=owner, dependency=dependency):
                findings = self.inspect(f"dev/src/{owner}/example.rs",
                                        f"use crate::{dependency}::Example;")
                self.assertTrue(any("forbidden phase dependency" in finding for finding in findings))

    def test_pipeline_cannot_read_process_environment(self):
        findings = self.inspect("dev/src/pipeline/mod.rs",
                                'fn read() { let _ = std::env::var("RUSTGM_MODE"); }')
        self.assertTrue(any("environment" in finding for finding in findings))

    def test_ffi_is_accepted_only_in_the_bridge_boundary_file(self):
        boundary = "dev/backend-bridge/src/ffi.rs"
        declared = 'unsafe extern "C" {\n    fn cppgm_lowir_abi_version() -> u32;\n}\n'
        called = ("fn version() -> u32 {\n    // SAFETY: the function takes no argument.\n"
                  "    unsafe { cppgm_lowir_abi_version() }\n}\n")
        self.assertEqual(self.inspect(boundary, declared + called), [])
        exported = 'pub unsafe extern "C" fn version() -> u32 {\n    0\n}\n'
        for relative in ("dev/backend-bridge/src/lib.rs", "dev/backend-bridge/bin/inprocess.rs",
                         "dev/src/lowir/writer.rs", "dev/bin/emission.rs"):
            for source in (declared, called, exported):
                with self.subTest(path=relative, source=source):
                    self.assertTrue(any("unsafe/FFI implementation is prohibited" in finding
                                        for finding in self.inspect(relative, source)))

    def test_bridge_boundary_justifies_each_unsafe_block_and_has_no_unsafe_items(self):
        boundary = "dev/backend-bridge/src/ffi.rs"
        bare = "fn version() -> u32 {\n    // The library is linked.\n    unsafe { version_of() }\n}\n"
        self.assertTrue(any("lacks a // SAFETY: justification" in finding
                            for finding in self.inspect(boundary, bare)))
        for source in ("unsafe fn read() {}\n", "unsafe impl Send for Module {}\n",
                       "unsafe trait Raw {}\n", 'pub unsafe extern "C" fn read() {}\n'):
            with self.subTest(source=source):
                self.assertTrue(any("unsafe/FFI implementation is prohibited" in finding
                                    for finding in self.inspect(boundary, source)))

    def test_layout_assertions_in_compiler_source_are_test_only(self):
        item = "struct Node(u8);\n"
        pins = ("const _: [(); 1] = [(); size_of::<Node>()];\n",
                "#[cfg(target_pointer_width = \"64\")]\nconst _: () = assert!(size_of::<Node>() == 1);\n",
                "const _: () = {\n    assert!(align_of::<Node>() == 1);\n};\n")
        for pin in pins:
            with self.subTest(pin=pin):
                self.assertTrue(any("layout assertion outside #[cfg(test)]" in finding
                                    for finding in self.inspect("dev/src/body/example.rs", item + pin)))
                self.assertEqual(self.inspect("dev/src/body/example.rs",
                                              item + "#[cfg(test)]\n" + pin), [])
                self.assertEqual(self.inspect("dev/tests/invariants/example.rs", item + pin), [])
        nested = "#[cfg(test)]\nmod tests {\n    " + item + "    " + pins[0] + "}\n"
        self.assertEqual(self.inspect("dev/src/body/example.rs", nested), [])
        # A named constant computing a size, and a capacity check, are not layout pins.
        for source in ("const WORDS: usize = size_of::<u64>() / size_of::<u32>();\n",
                       "const LIST: [u8; 2] = [1, 2];\nconst _: [(); 4 - LIST.len()] = [(); 2];\n"):
            with self.subTest(source=source):
                self.assertEqual(self.inspect("dev/src/body/example.rs", source), [])

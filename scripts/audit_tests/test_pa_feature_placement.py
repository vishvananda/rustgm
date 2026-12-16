"""Placement evidence is scoped to a case's actual mode, inputs and ownership."""

from hashlib import sha256
import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from audit_pa_feature_placement import audit, fixture_inventory, source_markers
from course import SIDECARS
from reference_batches import case_digest


class Placement(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.files = set()
        self.stages = []

    def write(self, name, text):
        path = self.root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
        self.files.add(path.relative_to(self.root))

    def suite(self, number, mode, cases):
        pa = f"pa{number}"
        self.stages.append({"path": pa, "number": number, "status": "implemented", "mode": mode})
        entries = [{"path": f"tests/{name}.rs", "exit_status": 0, **extra}
                   for name, extra in cases.items()]
        self.write(f"{pa}/tests/manifest.json", json.dumps({"mode": mode, "cases": entries}))

    def report(self, units=None):
        pas = {stage["path"] for stage in self.stages}
        return audit(self.root, self.stages, units or {}, [], self.files, pas)

    def oracles(self, primary, values):
        for suffix, value in zip(SIDECARS, values, strict=True):
            self.write(f"{primary}{suffix}", value)

    def test_consumer_strategy_and_compiler_result_own_the_case(self):
        self.stages.append({"path": "pa32", "number": 32, "status": "implemented",
                            "mode": "--emit-lowir", "suite_kind": "consumers"})
        groups = []
        for label, strategy, result in [
            ("abort", "standalone-core", {"status": "abort", "stdout": "tests/empty",
                                          "stdout_sha256": sha256(b"").hexdigest()}),
            ("missing", "whole-graph-alloc", {"compile_rejection": "no allocator"}),
        ]:
            folder = f"tests/{label}"
            path = f"{folder}/{label}.rs"
            source = "fn main() {}"
            self.write(f"pa32/{path}", source)
            case = dict(result, name=label, path=path, features=["panic handler", "allocator"],
                        source_sha256=sha256(source.encode()).hexdigest())
            self.write(f"pa32/{folder}/cases.json", json.dumps({"cases": [case]}))
            groups.append({"strategy": strategy, "outcomes": f"{folder}/cases.json",
                           "programs_dir": folder})
        self.write("pa32/tests/empty", "")
        suite = {"schema": 1, "stage": "pa32", "kind": "consumers", "groups": groups}
        self.write("pa32/tests/suite.json", json.dumps(suite))
        report = self.report()
        abort, missing = report["cases"]
        self.assertEqual((abort["status"], abort["exit_status"]), ("ok", 0))
        self.assertEqual((missing["status"], missing["exit_status"]), ("early", 1))
        self.assertEqual(missing["evidence_floor"], "pa33")
        self.assertEqual(report["outside_course_manifests"], [])
        groups[1]["strategy"] = "unknown"
        self.write("pa32/tests/suite.json", json.dumps(suite))
        with self.assertRaisesRegex(ValueError, "unknown consumer strategy"):
            self.report()

    def test_source_markers_require_actual_syntax(self):
        markers = source_markers(b'''
// union Comment { field: u32 }
const TEXT: &str = r#"async fn literal() { make().await }"#;
macro_rules! make { () => { union Template { field: u32 } }; }
fn ordinary() { let f = |x| x; }
async fn later() {}
''')
        self.assertEqual({rule.feature: line for rule, line in markers.items()}, {
            "macro matching and expansion": 4, "closure lowering": 5, "async lowering": 6,
        })

    def test_await_field_uses_the_input_edition(self):
        self.suite(20, "--emit-lowir", {"field": {"edition": "2015"}, "future": {}})
        for name in ("field", "future"):
            self.write(f"pa20/tests/{name}.rs", "fn f(){let _=value.await;}")
        cases = {Path(row["path"]).stem: row for row in self.report()["cases"]}
        self.assertEqual(cases["field"]["status"], "ok")
        self.assertEqual(cases["future"]["early_evidence"][0]["feature"], "async lowering")

    def test_checked_demands_follow_mode_outcome_and_companions(self):
        self.suite(11, "--emit-lowir", {
            "early": {"auxiliary": ["tests/parts.rs"]}, "negative": {"exit_status": 1},
            "ordinary": {}, "syntax": {"mode": "--emit-crate-ast"},
        })
        self.suite(5, "--emit-crate-ast", {})
        early = """trait Build { type Item; }
impl Build for S { type Item=u8; fn get()->u8 { Self::Item::MAX } }
static READ:u8=read(2);
fn main(){let _:Option<u8>=None; let _=const {1}; match xs.len(){ _=>() }}
"""
        for name in ("early", "negative", "syntax"):
            self.write(f"pa11/tests/{name}.rs", early)
        self.write("pa11/tests/parts.rs", "const fn read(x:u8)->u8{x}")
        self.write("pa11/tests/ordinary.rs", """
enum Option<T>{Some(T),None}
struct S;
impl S {fn len(&self)->usize{0}}
fn format()->fmt::Result{loop{}}
impl Build for S {type Item=S; fn get()->u8 {Self::Item::MAX}}
const fn read(x:u8)->u8{x}
fn main(){let x:Option<u8>=Option::None; let _=S.len(); let _=read(2);}
""")
        cases = {Path(row["path"]).stem: row for row in self.report()["cases"]}
        self.assertEqual({item["feature"] for item in cases["early"]["early_evidence"]}, {
            "match expressions", "associated type declarations", "inline const evaluation",
            "constant initializer call", "slice length", "prelude Option", "primitive associated constants",
        })
        for name in ("negative", "ordinary", "syntax"):
            self.assertEqual(cases[name]["status"], "ok")

    def test_overloaded_indexing_needs_review_only_for_typed_impls(self):
        implementation = """struct W([u8; 2]);
impl core::ops::Index<usize> for W {
    type Output = u8;
    fn index(&self, i: usize) -> &u8 { &self.0[i] }
}
fn read(w: W) -> u8 { w[1] }
"""
        self.suite(7, "--emit-expanded", {"syntax": {}})
        self.write("pa7/tests/syntax.rs", implementation)
        self.suite(20, "--emit-lowir", {
            "selected": {}, "negative": {"exit_status": 1}, "array": {}, "local": {},
            "tokens": {}, "consumer": {"input": "file", "auxiliary": ["tests/provider.rs"]},
        })
        self.write("pa20/tests/selected.rs", implementation)
        self.write("pa20/tests/negative.rs", implementation.replace("w[1]", "w[true]"))
        self.write("pa20/tests/array.rs", "fn read(a:[u8;2])->u8 {a[1]}")
        self.write("pa20/tests/local.rs", """
            trait Index {} impl Index for u8 {}
            trait DomainIndex {} impl DomainIndex for u8 {}
        """)
        self.write("pa20/tests/tokens.rs", "macro_rules! unused { () => {" + implementation + "} }")
        self.write("pa20/tests/consumer.rs", "mod provider;")
        self.write("pa20/tests/provider.rs", implementation + """
            impl ::std::ops::IndexMut<usize> for W {
                fn index_mut(&mut self, i: usize) -> &mut u8 { &mut self.0[i] }
            }
        """)
        cases = {Path(row["path"]).stem: row for row in self.report()["cases"]}
        for name in ("selected", "negative", "consumer"):
            self.assertEqual(cases[name]["status"], "review")
            item, = cases[name]["early_evidence"]
            self.assertEqual((item["owner"], item["feature"]), (26, "overloaded indexing"))
        self.assertEqual(cases["consumer"]["early_evidence"][0]["path"], "pa20/tests/provider.rs")
        for name in ("syntax", "array", "local", "tokens"):
            self.assertEqual(cases[name]["status"], "ok")

    def test_c_evidence_requires_the_named_operation_in_successful_lowir(self):
        self.suite(16, "--emit-lowir", {
            "trace": {}, "unused": {}, "lookalike": {}, "negative": {"exit_status": 1},
        })
        text = ('unsafe extern "C" { fn record(); }\n'
                '#[unsafe(no_mangle)] pub extern "C" fn answer() {unsafe{record();}}')
        ir = 'function @answer() -> void {\n    call void @record()\n}\ndeclare function @record() -> void\n'
        for name in ("trace", "unused", "lookalike", "negative"):
            self.write(f"pa16/tests/{name}.rs", text if name != "lookalike" else
                       'fn answer(){} // extern "C" fn answer()\nfn record(){}')
            self.write(f"pa16/tests/{name}.rs.ref", ir if name != "unused" else
                       'declare function @record() -> void\n')
        cases = {Path(row["path"]).stem: row for row in self.report()["cases"]}
        self.assertEqual(cases["trace"]["status"], "early")
        self.assertEqual({item["feature"] for item in cases["trace"]["early_evidence"]},
                         {"C call", "C export"})
        for name in ("negative", "unused", "lookalike"):
            self.assertEqual(cases[name]["status"], "ok")

    def test_unsafe_access_is_distinct_from_a_raw_pointer_cast(self):
        self.suite(22, "--emit-lowir", {"cast": {}, "load": {}, "global": {}})
        self.write("pa22/tests/cast.rs", "fn f(p:&u8)->*const u8{p as *const u8}")
        self.write("pa22/tests/load.rs", "fn f(p:*const u8)->u8{unsafe{*p}}")
        self.write("pa22/tests/global.rs", "static mut COUNT:u8=0;fn f(){unsafe{COUNT=2;}}")
        cases = {Path(row["path"]).stem: row for row in self.report()["cases"]}
        self.assertEqual(cases["cast"]["status"], "ok")
        for name in ("load", "global"):
            self.assertEqual(cases[name]["early_evidence"][0]["owner"], 27)

    def test_mode_companion_and_outcome_control_source_findings(self):
        self.suite(5, "--emit-crate-ast", {"syntax": {"features": ["pa5.items"]}})
        self.suite(11, "--emit-lowir", {
            "client": {"input": "file", "auxiliary": ["tests/provider.rs"]},
            "rejected": {"exit_status": 1},
            "atomic": {},
        })
        self.suite(28, "--emit-lowir", {})
        self.write("pa5/tests/syntax.rs", "union U { field: u32 }")
        self.write("pa11/tests/client.rs", "mod provider; fn main() {}")
        self.write("pa11/tests/provider.rs", "union U { field: u32 }")
        self.write("pa11/tests/rejected.rs", "union U { field: u32 }")
        self.write("pa11/tests/rejected.rs.ref", "    %t0 = atomic_load u32 %p0, 0\n")
        self.write("pa11/tests/atomic.rs", "fn main() {}")
        self.write("pa11/tests/atomic.rs.ref", "    %t0 = atomic_load u32 %p0, 0\n")
        self.write("pa28/tests/spec/pending.rs", "async fn later() {}")
        report = self.report()
        cases = {Path(row["path"]).stem: row for row in report["cases"]}
        self.assertEqual(cases["syntax"]["status"], "ok")
        self.assertEqual(cases["rejected"]["status"], "review")
        self.assertEqual(cases["rejected"]["exit_status"], 1)
        self.assertEqual([item["feature"] for item in cases["rejected"]["early_evidence"]],
                         ["union semantics"])
        self.assertEqual(cases["client"]["status"], "review")
        self.assertEqual(cases["client"]["early_evidence"][0]["path"], "pa11/tests/provider.rs")
        self.assertEqual(cases["atomic"]["status"], "early")
        self.assertEqual(cases["atomic"]["early_evidence"][0]["line"], 1)
        self.assertEqual(report["outside_course_manifests"], ["pa28/tests/spec/pending.rs"])
        self.assertEqual(report["outside_course_manifest_review"][0]["feature"], "async lowering")

    def test_opaque_and_callable_types_flag_later_owners_without_flagging_pointers(self):
        self.suite(5, "--emit-crate-ast", {"syntax": {}})
        self.suite(20, "--emit-trait-semantics", {
            "integration": {"mode": "--emit-lowir", "features": ["pa20.projections"]},
            "pointer": {},
            "opaque": {},
            "rejected": {"exit_status": 1},
        })
        self.suite(11, "--emit-lowir", {})
        self.suite(24, "--emit-lowir", {"later": {}})
        integration = ("fn apply<F: core::ops::FnMut(u8) -> u8>(_: F, x: impl Copy) -> impl Copy { x }\n")
        opaque = "fn pass(value: impl Copy) -> impl Copy { value }\n"
        for pa, case in [(5, "syntax"), (20, "integration"), (20, "rejected"), (24, "later")]:
            self.write(f"pa{pa}/tests/{case}.rs", integration)
        self.write("pa20/tests/opaque.rs", opaque)
        self.write("pa20/tests/pointer.rs", """
// FnOnce() and impl Copy are mentioned here, but they are not part of the type.
type Pointer = for<'a> fn(&'a u8) -> &'a u8;
fn call(f: Pointer, x: &u8) -> &u8 { f(x) }
""")

        cases = {Path(row["path"]).stem: row for row in self.report()["cases"]}
        self.assertEqual(cases["integration"]["status"], "review")
        self.assertEqual([(item["owner"], item["feature"], item["line"])
                          for item in cases["integration"]["early_evidence"]], [
            (21, "impl Trait", 1), (24, "callable trait bounds", 1),
        ])
        self.assertEqual(cases["opaque"]["status"], "review")
        self.assertEqual([item["owner"] for item in cases["opaque"]["early_evidence"]], [21])
        self.assertEqual(cases["rejected"]["status"], "review")
        self.assertEqual(cases["rejected"]["early_evidence"][1]["feature"], "callable trait bounds")
        self.assertEqual(cases["rejected"]["exit_status"], 1)
        for case in ("syntax", "pointer", "later"):
            self.assertEqual(cases[case]["status"], "ok", case)

    def test_declared_units_admit_reordered_prerequisites(self):
        self.suite(11, "--emit-lowir", {})
        self.suite(25, "--emit-lowir", {
            "approved": {"features": ["pa30.foreign"], "work_units": ["const-machine"]},
            "early": {"features": ["pa30.foreign"]},
        })
        self.suite(30, "--emit-lowir", {})
        for name in ("approved", "early"):
            self.write(f"pa25/tests/{name}.rs", "fn main() {}")
        units = {
            "const-machine": {"id": "const-machine", "owner": "pa25", "depends_on": ["foreign"]},
            "foreign": {"id": "foreign", "owner": "pa30", "depends_on": []},
        }
        self.assertEqual([row["status"] for row in self.report(units)["cases"]], ["ok", "early"])

    def test_review_decisions_require_current_source_and_contract(self):
        self.suite(11, "--emit-lowir", {"early": {}})
        source = "pa11/tests/early.rs"
        draft = "pa11/tests/spec/draft.rs"
        contract = "pa11/tests/spec/contract.json"
        text = "union U { value: u32 }"
        self.write(source, text)
        self.write(draft, text)
        self.write(contract, "{}\n")
        self.write("docs/assignment-placement-reviews.json", json.dumps({"schema": 1, "reviews": [
            {"case": source, "case_sha256": case_digest({"path": "tests/early.rs", "exit_status": 0},
                                                        "--emit-lowir"),
             "path": source, "feature": "union semantics", "reason": "Structural eligibility only.",
             "input_sha256": sha256(text.encode()).hexdigest()},
            {"contract": contract, "contract_sha256": sha256(b"{}\n").hexdigest(),
             "path": draft, "feature": "union semantics", "reason": "Declaration-only draft.",
             "input_sha256": sha256(text.encode()).hexdigest()},
        ]}))
        reviewed = self.report()
        self.assertEqual(reviewed["cases"][0]["status"], "reviewed")
        self.assertEqual(reviewed["cases"][0]["reviewed_evidence"][0]["reason"],
                         "Structural eligibility only.")
        self.assertEqual(len(reviewed["outside_course_manifest_reviewed"]), 1)
        self.write("pa11/tests/early.rs.ref", "    atomic_store u32 %p0, %p1, 0\n")
        self.assertEqual(self.report()["cases"][0]["status"], "early")
        self.files.remove(Path("pa11/tests/early.rs.ref"))
        self.write(source, text + "\n")
        self.write(contract, '{"changed": true}\n')
        reopened = self.report()
        self.assertEqual(reopened["cases"][0]["status"], "review")
        self.assertEqual(len(reopened["outside_course_manifest_review"]), 1)

    def test_equal_stdin_cases_require_the_same_mode_settings_and_oracles(self):
        self.suite(11, "--emit-lowir", {"first": {"features": ["pa11.lowir"]}})
        self.suite(12, "--emit-lowir", {
            "same": {"features": ["pa11.lowir"]},
            "different-oracle": {},
            "different-args": {"args": ["--cfg", "test"]},
            "file-input": {"input": "file"},
        })
        for name in ("pa11/tests/first", "pa12/tests/same", "pa12/tests/different-oracle",
                     "pa12/tests/different-args", "pa12/tests/file-input"):
            self.write(f"{name}.rs", "fn main() {}")
            stderr = "diagnostic difference" if name.endswith("oracle") else ""
            self.oracles(f"{name}.rs", ("program\n", stderr, "0\n"))
        report = self.report()
        self.assertEqual(report["duplicate_contracts"], [{
            "mode": "--emit-lowir", "paths": ["pa11/tests/first.rs", "pa12/tests/same.rs"],
        }])
        cases = {Path(row["path"]).stem: row for row in report["cases"]}
        self.assertEqual(cases["same"]["suggested_pa"], "pa11")

    def test_empty_black_box_barrier_is_distinct_from_inline_assembly(self):
        self.suite(31, "--emit-lowir", {"barrier": {}, "asm": {}})
        self.write("pa31/tests/barrier.rs", "fn main() {}")
        self.write("pa31/tests/barrier.rs.ref",
                   "assembly @asm0 intel readwrite 1 0 0 1 {\n  operand ptr 0 -1 1 0 0 {\n  }\n}\n")
        self.write("pa31/tests/asm.rs", "fn main() {}")
        self.write("pa31/tests/asm.rs.ref",
                   "assembly @asm0 intel readwrite 0 0 0 0 {\n  text \"nop\"\n}\n")
        cases = {Path(row["path"]).stem: row for row in self.report()["cases"]}
        self.assertEqual(cases["barrier"]["status"], "ok")
        self.assertEqual(cases["asm"]["status"], "early")
        self.assertEqual(cases["asm"]["early_evidence"][0]["feature"], "inline assembly")

    def test_git_inventory_includes_new_sources_and_excludes_ignored_scratch(self):
        subprocess.run(["git", "init", "-q", str(self.root)], check=True)
        self.write(".gitignore", "*.scratch\n")
        self.write("pa1/tests/committed.rs", "")
        subprocess.run(["git", "add", "pa1/tests/committed.rs"], cwd=self.root, check=True)
        self.write("pa1/tests/new.rs", "")
        self.write("pa1/tests/ignored.scratch", "")
        self.write("dev/tests/internal.rs", "")
        self.assertEqual(fixture_inventory(self.root), {
            Path("pa1/tests/committed.rs"), Path("pa1/tests/new.rs"),
        })


if __name__ == "__main__":
    unittest.main()

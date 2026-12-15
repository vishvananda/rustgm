# PA25 const-callables component release

This releases the **const-callables** work unit, closing generic, associated,
inline, projected, open, lifetime, and canonical constant initializers,
constant-pattern readiness, closure pointers, and const-callable contexts
(requirements 25.3, 25.4, 25.5, 25.6, 25.9, and 28.6).

## Released contract

The canonical manifest is [const-callables.json](../pa25/tests/units/const-callables.json):
288 declared outcomes (186 accept, 102 reject), 228 `--emit-lowir` and 60
`--emit-constants` cases across 23 fixture families under Rust 1.98.0, edition
2024, x86-64 Linux with checked overflow and aborting panics.

| Family (`tests/spec/`) | Cases |
| --- | --- |
| `associated-callers` | 9 |
| `associated-execution` | 17 |
| `call-argument-context` | 2 |
| `caller-input-premises` | 12 |
| `canonical-initializer-results` | 6 |
| `closure-pointers` | 7 |
| `const-casts` | 2 |
| `constant-pattern-readiness` | 25 |
| `enum-dependency-readiness` | 27 |
| `initializer-owners` | 1 |
| `inline` | 45 |
| `inline-output` | 3 |
| `inline-owner-context` | 2 |
| `inline-query-context` | 14 |
| `inline-specialized` | 31 |
| `inline-written` | 12 |
| `lifetime-initializer-execution` | 7 |
| `lifetime-initializer-open` | 7 |
| `lifetime-initializer-results` | 9 |
| `migrated` | 4 |
| `open-type-initializer-context` | 13 |
| `projected-initializer-patterns` | 22 |
| `rigid-pattern-context` | 11 |

## Frontier notes

- [The selected scalar pattern](../pa25/tests/spec/projected-initializer-patterns/selected-scalar.rs)
  uses `match *x` so pinned rustc can check the program independently. Native
  execution checks that the projected constant matches 7 and rejects 8.
  The constants listing exposed compiler-specific argument IDs and could
  stay unchanged when the constant's value changed. [PA13](pa13-validation.md)
  covers implicit dereferencing separately ([Rust issue #44849](https://github.com/rust-lang/rust/issues/44849)).
- Six runtime-local capture rejections in `const { ... }` blocks match Rust
  E0435 and are recorded under `accepted` in
  [unit_tables.json](../scripts/unit_tables.json).
- Two `rigid-pattern-context` draft rows (`callee-independent.rs`,
  `unused-const.rs`) marked `required-positive-frontier` in
  [rigid-pattern-outcomes.json](../pa25/tests/rigid-pattern-outcomes.json) are
  excluded from the declared manifest by `unit_release.py declare` and remain
  recorded in the unit's publication receipt.

## Original qualification

Candidate: release CLI `obj/rust/release/rustgm` built from `0059fa9ad`
(SHA-256 `752749d84ab8baf689c129cc0538fad447fdfb929768cfea2b36c05c3630c68a`),
with pinned CPPGM v0.13.5 ([backend.lock.json](../backend.lock.json)).
Qualified on 2026-12-10:

| Check | Result |
| --- | --- |
| `assignment_metadata.py --unit const-callables` | 285 cases valid |
| `check_syntax.py pa25 --unit const-callables` | 285 independent rustc checks (1 documented PA13 Reference/rustc discrepancy) |
| `course.py pa25 --unit const-callables --bless` | 285/285 declared outcomes, references written |
| `check_layout.py --unit const-callables` | complete oracle provenance |
| `course.py pa25 --unit const-callables` | 285/285 against committed text |
| `check_native.py pa25 --unit const-callables` | 224 independent checks; 92 executable comparisons, 26 codegen-only, 33 object comparisons |

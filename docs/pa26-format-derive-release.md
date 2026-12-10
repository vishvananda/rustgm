# PA26 format-derive component release

This releases the **format-derive** work unit, closing built-in derives
(including higher-ranked `for<'a>` trait bounds on inline generic parameters
and `where` clauses), formatting, and panic hooks (requirements 26.8 and 26.9).

## Released contract

The canonical manifest is [format-derive.json](../pa26/tests/units/format-derive.json):
8 declared outcomes (4 accept, 4 reject), all `--emit-lowir` under Rust 1.98.0,
edition 2024, x86-64 Linux with checked overflow and aborting panics, covering
`Copy`, `Clone`, `PartialEq`, `Eq`, `PartialOrd`, `Ord`, `Hash`, `Default`, and
`Debug` derive expansion and negative controls.

In addition, [hosted-higher-ranked-derive.json](../pa26/tests/hosted-higher-ranked-derive.json)
exercises built-in derives with higher-ranked `for<'a>` inline and `where`-clause
bounds over unmodified original `std`, alongside PA26's full hosted formatting
and panic-hook fixture suite (`pa26/tests/hosted-*.json`).

## Compiler changes

- Extended constrained derive bound emission in
  `dev/src/expand/builtin/derive_output/` (`constrained_impls.rs`,
  `parametric_paths.rs`, and `derive_output.rs`) to preserve higher-ranked
  `for<'a>` binders on type-parameter bounds and `where` predicates while
  retaining the derived trait constraints.

## Qualification

Candidate: release CLI `obj/rust/release/rustgm` built from `fa8f78b43`
(SHA-256 `b5a342fe9a82711c40d82ee34c0dfe972e3a28b385d8e6b08079708044da4501`),
with pinned CPPGM v0.13.5 ([backend.lock.json](../backend.lock.json)).
Qualified on 2026-12-10:

| Check | Result |
| --- | --- |
| `assignment_metadata.py --unit format-derive` | 8 cases valid |
| `check_syntax.py pa26 --unit format-derive` | 8 independent rustc checks agree |
| `course.py pa26 --unit format-derive --bless` | 8/8 declared outcomes, references written |
| `check_layout.py --unit format-derive` | complete oracle provenance |
| `course.py pa26 --unit format-derive` | 8/8 against committed text |
| `check_native.py pa26 --unit format-derive` | 8 independent checks; 4 executable comparisons |
| `dev` unit tests `constrained_derives` | PASS |
| `check_hosted_fixture.py --assignment pa26` | PASS over original `std` |

# PA29 generic-transport component release

This releases the **generic-transport** work unit, closing proof-aware cross-crate
generic, callable, language-role, constant, method, and macro body transport
(requirements 26.7, 26.10, 28.5, 29.3, 29.4, 29.6, and 30.6).

## Released contract

The canonical manifest is [generic-transport.json](../pa29/tests/units/generic-transport.json):
204 declared outcomes (136 accept, 68 reject) across 40 crate-graph fixture
families, all `--emit-lowir` under Rust 1.98.0, edition 2024, x86-64 Linux with
checked overflow and aborting panics. Full oracle regeneration consolidates all
prior partial reference batches under
`pa29/units/generic-transport/reference-batches/` into the full unit receipt
[reference.json](../pa29/units/generic-transport/reference.json).

## Additions after release

- [projected-inherent-parameters](../pa29/tests/spec/projected-inherent-parameters/README.md)
  adds two executable clients and two rejections. An imported inherent impl
  declares parameters that only an associated equality of its bound fixes,
  as `rand_core` 0.10's `BlockRng` does.
- [anonymous-reexports](../pa29/tests/spec/anonymous-reexports/README.md)
  adds three executable clients and three rejections. A client's glob of a
  provider module brings its public `pub use Trait as _` re-exports into
  scope, as time-macros' `use num_conv::prelude::*` needs.
- [fundamental-absence](../pa29/tests/spec/fundamental-absence/README.md)
  adds two executable clients and two rejections. A client relies on the
  absence of an imported `#[fundamental]` trait's implementation for a foreign
  type, as itertools 0.14 relies on `DedupEq: !FnMut`.

## Original qualification

Candidate: release CLI `obj/rust/release/rustgm` built from `fa8f78b43`
(SHA-256 `b5a342fe9a82711c40d82ee34c0dfe972e3a28b385d8e6b08079708044da4501`),
with pinned CPPGM v0.13.5 ([backend.lock.json](../backend.lock.json)).
Qualified on 2026-12-10:

| Check | Result |
| --- | --- |
| `assignment_metadata.py --unit generic-transport` | 190 cases valid |
| `check_syntax.py pa29 --unit generic-transport` | 190 independent rustc checks agree |
| `course.py pa29 --unit generic-transport --bless` | 190/190 declared outcomes, references written |
| `check_layout.py --unit generic-transport` | complete oracle provenance |
| `course.py pa29 --unit generic-transport` | 190/190 against committed text |
| `check_native.py pa29 --unit generic-transport` | 190 independent checks; 122 executable comparisons, 7 object comparisons |

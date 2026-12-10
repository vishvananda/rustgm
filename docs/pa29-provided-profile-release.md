# PA29 provided-profile component release

This releases the **provided-profile** work unit, closing source-attribute and
provided-profile policy enforcement across crate metadata boundaries
(requirement 29.5).

## Released contract

The canonical manifest is [provided-profile.json](../pa29/tests/units/provided-profile.json):
9 declared outcomes (3 accept, 6 reject), all `--emit-lowir` under Rust 1.98.0,
edition 2024, x86-64 Linux with checked overflow and aborting panics.

## Qualification

Candidate: release CLI `obj/rust/release/rustgm` built from `fa8f78b43`
(SHA-256 `b5a342fe9a82711c40d82ee34c0dfe972e3a28b385d8e6b08079708044da4501`),
with pinned CPPGM v0.13.5 ([backend.lock.json](../backend.lock.json)).
Qualified on 2026-12-10:

| Check | Result |
| --- | --- |
| `assignment_metadata.py --unit provided-profile` | 9 cases valid |
| `check_syntax.py pa29 --unit provided-profile` | 9 independent rustc checks agree |
| `course.py pa29 --unit provided-profile --bless` | 9/9 declared outcomes, references written |
| `check_layout.py --unit provided-profile` | complete oracle provenance |
| `course.py pa29 --unit provided-profile` | 9/9 against committed text |
| `check_native.py pa29 --unit provided-profile` | 9 independent checks; 3 executable comparisons |

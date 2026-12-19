# PA29 value-metadata component release

This releases the **value-metadata** work unit, closing value, borrowed-interface,
closed-record, array-storage, storage-metadata, and foreign-value crate metadata
transport (requirements 29.2 and 30.5).

## Released contract

The canonical manifest is [value-metadata.json](../pa29/tests/units/value-metadata.json):
47 declared outcomes (25 accept, 22 reject), all `--emit-lowir` under Rust 1.98.0,
edition 2024, x86-64 Linux with checked overflow and aborting panics.

| Family (`tests/spec/`) | Cases |
| --- | --- |
| `array-storage` | 12 |
| `borrowed-interfaces` | 7 |
| `closed-records` | 15 |
| `foreign-value-metadata` | 5 |
| `object-references` | 2 |
| `storage-metadata` | 6 |

## Additions after release

- [object-references](../pa29/tests/spec/object-references/README.md)
  adds one executable client and one rejection. Imported constants hold
  `&'static dyn Trait` references, as cantrip-api's `Part` constants do; the
  client emits the virtual tables of the values it copies.

## Qualification

Candidate: release CLI `obj/rust/release/rustgm` built from `fa8f78b43`
(SHA-256 `b5a342fe9a82711c40d82ee34c0dfe972e3a28b385d8e6b08079708044da4501`),
with pinned CPPGM v0.13.5 ([backend.lock.json](../backend.lock.json)).
Qualified on 2026-12-10:

| Check | Result |
| --- | --- |
| `assignment_metadata.py --unit value-metadata` | 45 cases valid |
| `check_syntax.py pa29 --unit value-metadata` | 45 independent rustc checks agree |
| `course.py pa29 --unit value-metadata --bless` | 45/45 declared outcomes, references written |
| `check_layout.py --unit value-metadata` | complete oracle provenance |
| `course.py pa29 --unit value-metadata` | 45/45 against committed text |
| `check_native.py pa29 --unit value-metadata` | 45 independent checks; 21 executable comparisons, 3 object comparisons |
| `check_storage_metadata.py --native` | PASS (16 storage metadata cases) |
| `check_aggregate_metadata.py --native` | PASS (15 aggregate metadata cases) |

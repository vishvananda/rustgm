# PA25 const-memory component release

This releases the **const-memory** work unit, closing symbolic constant storage,
literal backing, sequence and rest views, and DST tail metadata under PA25's
contract (requirements 25.7, 25.8, 27.4, 27.5, 28.1, and 28.5).

## Released contract

The canonical manifest is [const-memory.json](../pa25/tests/units/const-memory.json):
86 declared outcomes (67 accept, 19 reject), all `--emit-lowir` under Rust 1.98.0,
edition 2024, x86-64 Linux with checked overflow and aborting panics.

| Family | Cases | Accept | Reject |
| --- | --- | --- | --- |
| `tests/spec/literal-backing` | 10 | 8 | 2 |
| `tests/spec/sequences` | 12 | 9 | 3 |
| `tests/spec/rest-views` | 30 | 20 | 10 |
| `tests/rest-view-native` | 10 | 10 | 0 |
| `tests/spec/dst-tail-metadata` | 18 | 14 | 4 |
| `tests/dst-tail-native` | 6 | 6 | 0 |

## Deferred list

No candidate is deferred: all 86 candidates pass pinned `rustc`, the candidate
compiler, and the native lane. The two rejected `&str` `const fn` pattern cases
(`text-match.rs` and `text-empty.rs`) match Rust 1.98 E0658 and are recorded
under `accepted` in [unit_tables.json](../scripts/unit_tables.json).

## Qualification

Candidate: release CLI `obj/rust/release/rustgm` built from `fa8f78b43`
(SHA-256 `752749d84ab8baf689c129cc0538fad447fdfb929768cfea2b36c05c3630c68a`),
with pinned CPPGM v0.13.5 ([backend.lock.json](../backend.lock.json)).
Qualified on 2026-12-10:

| Check | Result |
| --- | --- |
| `assignment_metadata.py --unit const-memory` | 86 cases valid |
| `check_syntax.py pa25 --unit const-memory` | 86 independent rustc checks agree |
| `course.py pa25 --unit const-memory --bless` | 86/86 declared outcomes, references written |
| `check_layout.py --unit const-memory` | complete oracle provenance |
| `course.py pa25 --unit const-memory` | 86/86 against committed text |
| `check_native.py pa25 --unit const-memory` | 86 independent checks; 33 executable comparisons, 34 codegen-only comparisons |
| `check_hosted_fixture.py --assignment pa27 / pa28` | PASS over original `std` |

# PA34 host-graph-closure component release

This releases the **host-graph-closure** work unit, closing multi-crate edition
and feature-graph closure, dependency isolation, `--cap-lints` propagation, and
RustGM-compiled host build-script and host-library graphs (criterion F2).

## Released contract

The canonical manifest is [host-graph-closure.json](../pa34/tests/units/host-graph-closure.json):
6 declared outcomes (4 accept, 2 reject) across 4 multi-crate fixture families
under Rust 1.98.0 on x86-64 Linux with checked overflow and aborting panics:

| Family (`tests/host-graph-closure/`) | Cases | Accept | Reject | Executed |
| --- | --- | --- | --- | --- |
| `diamond-features` | 1 | 1 | 0 | 1 |
| `renamed-transitive` | 2 | 1 | 1 | 1 |
| `feature-isolation` | 2 | 1 | 1 | 1 |
| `cap-lints-dep` | 1 | 1 | 0 | 1 |

In addition, [grade_pa34_driver.py](../scripts/grade_pa34_driver.py) and
[host_graph.py](../scripts/host_graph.py) (`check_host_graph.py --app`) now
compile build scripts and transitive host helper libraries with RustGM through
[host_tools.py](../scripts/host_tools.py) with zero `rustc` invocations in the
candidate build path, matching independent Cargo outputs byte-for-byte across
both archive and local workspace graphs.

## Qualification

Candidate: release CLI `obj/rust/release/rustgm` built from `fa8f78b43`
(SHA-256 `b5a342fe9a82711c40d82ee34c0dfe972e3a28b385d8e6b08079708044da4501`),
with pinned CPPGM v0.13.5 ([backend.lock.json](../backend.lock.json)).
Qualified on 2026-12-10:

| Check | Result |
| --- | --- |
| `assignment_metadata.py --unit host-graph-closure` | 6 cases valid |
| `check_syntax.py pa34 --unit host-graph-closure` | 6 independent rustc checks agree |
| `course.py pa34 --unit host-graph-closure --bless` | 6/6 declared outcomes, references written |
| `check_layout.py --unit host-graph-closure` | complete oracle provenance |
| `course.py pa34 --unit host-graph-closure` | 6/6 against committed text |
| `check_native.py pa34 --unit host-graph-closure` | 6 independent checks; 4 executable comparisons |
| `grade_pa34_driver.py --app` | PASS (RustGM-compiled host `build.rs` + generated source + mixed 2021/2024 + replay) |
| `check_host_graph.py --app` (archive + `--local`) | PASS (RustGM host tools, 5 runs each; matches independent Cargo) |

# PA45 `frontend-acceptance` release

## Scope

Releases the `frontend-acceptance` unit and completes the whole-handout PA45
assignment contract, closing the final work unit (`42/42` units released,
`46/46` audited PA25–PA30 requirement families `implemented_component`, zero
remaining carried/deferred items across PA25–PA35).

## Released contract

- Whole-stage manifest: [`pa45/tests/manifest.json`](../pa45/tests/manifest.json)
- Unit manifest: [`pa45/tests/units/frontend-acceptance.json`](../pa45/tests/units/frontend-acceptance.json)
- Companion inventory: [`pa45/tests/companion-inventory.json`](../pa45/tests/companion-inventory.json)
- Text & native corpus (10 declared outcomes: 7 executable positives, 3 negative controls, all `--emit-lowir`, Rust 1.98.0, x86-64 Linux):
  - `const-memory-and-callables.rs`: symbolic constant storage, slices, and const callables
  - `derives-operators-iteration.rs`: built-in derives, operators, and iteration
  - `unsafe-unions-and-raw-slices.rs`: unsafe unions, raw pointers, and raw slices
  - `c-abi-and-foreign-interop.rs` + `c_helper.c`: `extern "C"` aggregate ABI and foreign interop
  - `crate-graph-roundtrip/consumer_2024.rs` (+ `middle_2021.rs`, `provider_2018.rs`): multi-edition crate-graph metadata round-trip
  - `macros-hygiene-and-ownership.rs`: macro hygiene combined with ownership and drop order
  - `scaling-bounded-graph.rs`: bounded compile-time/memory scaling control
  - `reject-borrow-across-macro.rs`, `reject-const-overflow.rs`, `reject-edition-2024-unsafe-extern.rs`: cross-feature negative controls
- Hosted original-`std` cross-feature fixtures (`scripts/check_hosted_fixture.py --assignment pa45`):
  - [`pa45/tests/hosted-cross-feature-acceptance.json`](../pa45/tests/hosted-cross-feature-acceptance.json) (`panic=abort`): combines editions, macros, derives, formatting, const evaluation, ownership, collections, and async over unmodified `std`
  - [`pa45/tests/hosted-unwind-async-acceptance.json`](../pa45/tests/hosted-unwind-async-acceptance.json) (`panic=unwind`): exercises `std::panic::catch_unwind`, drop order across unwind boundaries, and async execution over unmodified `std`
- Full self-hosting gate: [`docs/pa45-complete-self-hosting-release.md`](pa45-complete-self-hosting-release.md)

## Independent qualification

- All 10 `frontend-acceptance` text cases independently checked against pinned
  `rustc 1.98.0` (`check_syntax.py`), blessed (`course.py`), layout-verified
  (`check_layout.py`), and executed natively against `rustc` (`check_native.py`:
  10/10 independent checks, 7/7 executable comparisons pass).
- Both hosted `std` fixtures (`panic=abort` and `panic=unwind`) compiled over
  unmodified original `std` and matched pinned `rustc` native output (2/2 pass,
  CI run `48522284759`).
- Full F1–F4 self-hosting gate passed (79/79 Stage-1 checks, byte-identical
  Stage 1 == Stage 2 `-O3`, F3 `dev/backend-bridge`, zero bring-up records,
  CI run `48544817857`).

# PA45 `complete-self-hosting` release

## Scope

Releases the `complete-self-hosting` unit of PA45, closing criteria F1–F4 of
[`docs/full-self-hosting-plan.md`](full-self-hosting-plan.md) under CPPGM's
rule: RustGM compiles every Rust crate in a graded build (target crates, the
unmodified sysroot from pinned Rust 1.98.0 sources, host build scripts, and
procedural-macro crates with their dependencies). The pinned `rustc` supplies
only the stage-0 seed, test oracles, and recorded hosted configuration.

## Criteria verified

- **F1 — Real configuration:** Stage 1, Stage 2, host tools, and `dev/backend-bridge`
  use the recorded sysroot graph and build-script outputs with the declared
  `panic = "abort"` profile (`dev/backend-bridge/Cargo.toml`,
  `scripts/proc_macro_host.py::abort_library_guests()`,
  `pa45/configuration.json`).
- **F2 — All host Rust code uses RustGM:** `scripts/grade_pa34_driver.py`,
  `scripts/host_graph.py --app`, `scripts/grade_consumers.py`, and
  `scripts/grade_host_tools.py` compile build scripts and procedural-macro
  hosts exclusively with RustGM (`scripts/host_tools.py`, zero `rustc`
  compilation in graded builds).
- **F3 — Build every RustGM package:** Stage 1 compiles and executes
  `dev/backend-bridge/build.rs`, builds `rustgm-bridge-handshake` and
  `rustgm-inprocess` at CPPGM `-O3` linked against pinned `libcppgm_lowir.a`,
  verifies the bridge handshake and `--no-text-fallback` native object
  emission, and passes PA1–PA24 (`24/24`) through the self-built in-process
  compiler.
- **F4 — Qualify the complete toolchain:** Stage 1 runs every active text,
  consumer, build-driver, host-graph, host-tool, native, and hosted suite
  across PA1–PA44 (`79/79` checks pass), builds the full PA35 (`core-crates`,
  `alloc-crates`, `unicode-crates`), PA36, and PA39 graphs, and compiles
  Stage 2 at CPPGM `-O3` byte-identically to Stage 1 with zero bring-up
  records and passing negative controls.

## Independent qualification (CI run `48544817857`)

- Candidate commit: `1f3c95707` (`work/pa45`)
- Pinned toolchain & backend: Rust `1.98.0`, CPPGM `v0.13.5` ([`backend.lock.json`](../backend.lock.json))
- Stage-0 seed (`obj/rust/release/rustgm`): SHA-256 `d8203b951d080b2b8692c88d79150c4f323dac85ad4b957ed3d1d40f4c548205`
- Stage-1 frontend (strict whole-graph session): `234.4s`, peak `7207.3 MiB`, `bringup_records=0`
- Stage-2 frontend (built by Stage 1, strict whole-graph session): `619.1s`, peak `10117.1 MiB`, `bringup_records=0`
- **Stage-1 == Stage-2 `-O3` native object:** `214,738,768 bytes`, SHA-256 `128e5ec0206153d8dfa6fe64a7502f258cabf8efb9920f66caa7b4b1c3977a2f` (**byte-identical**)
- **Stage-1 == Stage-2 `-O3` linked `rustgm`:** `182,353,216 bytes`, SHA-256 `199c57e97a6963ff18555486da06eb2aa394f78c9be3eb6dcf8717dd5d30bba6` (**byte-identical**)
- **F3 `dev/backend-bridge` built by Stage 1 `-O3`:**
  - `rustgm-bridge-handshake`: `10,927,416 bytes`, SHA-256 `63d56604902008c8` (verified)
  - `rustgm-inprocess`: `190,232,464 bytes`, SHA-256 `6bc0a2fd49767b7efbdbc09c2c87ba254f2a07b6c1b51f7e0d3780dd701854d0`, linked with `libcppgm_lowir.a` (`cd6c0450875cadec882db921e381d19191afb1c864fc6d5a8c7de855262feaa4`); `--no-text-fallback` object emission and PA1–PA24 (`24/24`) PASS
- **F4 full active ladder on Stage 1:** **79/79 checks PASS** (37 active text suites PA1–PA44, 4 consumer suites PA32/PA33/3-group PA35/PA36, PA34 build driver, PA34 archive & local RustGM host graphs, PA38 & PA39 host tools, 22 native suites PA11–PA44, 7 hosted suites PA40–PA44)
- **Negative controls:** perturbed Stage-2 executable rejected; nonzero bring-up record rejected
- Total elapsed time: `5521.5s` (`pa45/tests/suite.json`)

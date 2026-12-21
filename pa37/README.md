# RustGM Programming Assignment 37 — Reproducible self-hosting

Build your completed RustGM compiler with RustGM, verify it on the PA1–PA24
oracle ladder, then rebuild RustGM using that self-hosted compiler and verify
that stage 1 and stage 2 match byte for byte.

Use the Rust 1.98.0 Linux x86-64 panic-abort profile with the original `core`,
`alloc`, and `std` sources and your compiler's real locked dependencies. This
completes the initial course track. Procedural macros, unwinding, remaining
edition/target closure, async, and final frontend acceptance follow in
PA38–PA45.

## Completion criterion

From the repository root (after `make setup-backend` and `make setup-rust-src`):

```sh
make inception
```

or equivalently:

```sh
make -C pa37 test
```

The build performs three generations:

| Stage | Built by | Output |
| --- | --- | --- |
| 0 (seed) | Pinned Rust 1.98.0 toolchain (`cargo build --release --locked`) | `obj/student/release/rustgm` (maintainer: `obj/rust/release/rustgm`) |
| 1 (self) | Stage 0 compiling the frozen whole-source graph through CPPGM | `obj/pa37/stage1/native/rustgm` |
| 2 (inception) | Stage 1 compiling the exact same frozen graph and linker pins | `obj/pa37/stage2/native/rustgm` |

Each self-hosted stage is one strict whole-graph build with **zero bring-up
records**, zero unproven obligations, zero waivers, and no trapping stubs.
Both self-hosted builds must use **CPPGM `-O3`**. Stage 1 and stage 2 must
produce byte-identical native objects and linked `rustgm` executables. The
Rust-built stage 0 seed is not one of the comparison targets. PA37 does not
require validation of a separate LowIR text file or a match between LowIR
dumps. Backend validation still applies to the module being compiled.

### Backend transport

Use the pinned CPPGM LowIR library directly. This is the default student
path. On the same whole-graph command used for `--emit-lowir`, support
`--emit-object --object-opt-level=3` and write a Linux x86-64 relocatable ELF
object to `-o`. Keep supporting `--native-links-output` for the host link plan.
Pass the requested level to the library's compile call. See the exported
`examples/lowir-library/return42.c` example and run `make backend-example`.

If your driver still serializes LowIR, run `make -C pa37 test PA37_ARTIFACT=lowir`.
The harness then passes that file to pinned CPPGM for object generation at
`-O3`. Both transports have the same native gate. The reference compiler
uses the object path by default.
The earlier text-oracle ladder still checks the explicit LowIR views it owns.

A passing run also verifies negative controls (a perturbed stage 2 output and
a nonzero bring-up record both fail) and prints `MATCH rustgm`.

## Work through the ladder

Modeled on CPPGM's PA35 self-hosting ladder, you can build stage 1 once and
advance through the oracle suites incrementally:

```sh
make -C pa37 stage0
make -C pa37 stage1
make -C pa37 test-through-pa4
make -C pa37 test-through-pa11
make -C pa37 test-through-pa24
make -C pa37 stage2
make -C pa37 compare
make -C pa37 negative-controls
```

You can run any single assignment against stage 1 with `make -C pa37 test-pa12`,
or extend the ladder all the way through PA30 with `make -C pa37 test-through-pa30`.

When unrelated ladder cases all fail at startup, first check whether the
linked compiler can process an empty input. Exercise optional callbacks with
a symbol present and absent. If only floating-point cases disagree, compare
argument bits across a call using both a literal and a typed temporary.
A different optimization level can help isolate a failure. Qualify the fix
at the required level with the full comparison and negative controls.

## Repeat a full check

`make inception` and `make -C pa37 test` share the same work directory.
Both refresh the Cargo seed and freeze the current sources and dependencies.
Each generation can reuse a verified compile or link, including a good stage 1
after a later failure. A changed compiler, graph, tool, build setting or
artifact invalidates the affected work. Keep the same artifact setting
when retrying.

For a failed case, save the first diagnostic, exact command, graph, compiler
hash and optimization level. Replay the same input with the seed and the
saved stage 1 binary. If they disagree, try one saved LowIR artifact at
`-O0` and `-O3` to distinguish a lowering difference from an optimization
effect. Use the original full command for qualification.

The driver checks the complete PA1–PA24 grade for the exact stage 1 compiler,
harness, fixtures, references and environment before reusing a suite.
Single assignments and shorter ladders are progress checks. The final
comparison and both negative controls run every time. To ignore saved work,
use `make inception PA37_ARGS=--force-rebuild`. Add `PA37_ARTIFACT=lowir`
when using the text transport.

## Configuration and reproducibility

- In a student repository, `scripts/pa37_self_host.py` automatically discovers
  your crate graph from `Cargo.toml` and `Cargo.lock` (resolving your locked
  dependencies plus `src/lib.rs` if present and `src/main.rs` as `app`). If you
  need custom crate settings, supply `pa37/student-configuration.json`.

  The frozen inventory includes source modules such as `src/target/mod.rs`.
  Cargo's build directory is excluded. If a module disappears during
  self-hosting, compare the frozen paths with the original sources before
  changing the module name.
- Freeze the source inventory, configuration, compiler and linker identities,
  backend lock, selected transport and optimization level before both
  stages. Keep timestamps, machine paths and unordered traversal out of
  the graded native artifacts.
- Use `PA37_OPT_LEVEL=0`, `1` or `2` with the standalone stage commands for
  diagnosis. `test` and `inception` require `3`, the default.
- Pass `PA37_WORK=../obj/pa37-experiment` to keep experimental builds separate.

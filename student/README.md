# RustGM programming assignments

The assignment directories contain the handouts, fixture manifests and expected
output. Start with [PA1](pa1/README.md) and implement the compiler in `src/`.
Use Rust, Cargo, Python 3 and GNU Make. The pinned Rust toolchain is declared in
`rust-toolchain.toml`. The course target is Linux x86-64.

The starter code and original course materials are licensed under [Apache-2.0](LICENSE).
See [NOTICE](NOTICE) for third-party terms and attribution.

```sh
make
make -C pa1 test
```

Each assignment's `test` target builds your compiler and compares its output
and exit status with the expected results. The initial compiler reports an
unimplemented mode. Look in each assignment's `tests/manifest.json` for the
case list and input options. Each fixture's `.ref`, `.ref.stderr`, and
`.ref.exit_status` files give the expected output, diagnostics, and status.
Test reports are written to `obj/tests/`. Set
`RUSTGM_TEST_APP=/absolute/path/to/rustgm` to test an existing executable.

For a published assignment export on Linux x86-64, install and run the pinned
reference compiler with:

```sh
make setup-reference
make -C pa1 test RUSTGM_TEST_APP="$(pwd)/obj/reference/rustgm"
```

`reference.lock.json` ties the executable to the exported source revision and
CPPGM backend lock. The installer verifies the archive and executable hashes.

## Course order

1. Work through PA1–PA30 in order. PA29 establishes separate compilation,
   including the shared metadata for generic bodies used by fresh clients.
2. Complete PA31's source bindings and runtime integration (`make -C pa31 test`).
   Before running PA32–PA45, install the pinned Rust 1.98.0 library sources
   and locked PA35 crates once with `make setup-rust-src` (or set
   `RUSTGM_RUST_SRC` to an existing pinned checkout).
3. In PA32 (`make -C pa32 test`), build standalone `core` and run all 18
   independently compiled `no_std` consumers.
4. Build `alloc` in PA33 (`make -C pa33 test`), complete editions and crate
   builds in PA34 (`make -C pa34 test`), run all 12 upstream crate consumers
   (`itoa`, `serde_core`, `memchr`, `zmij`, `serde_json`, `unicode-ident`,
   `tinyvec`, `unicode-normalization`) in PA35 (`make -C pa35 test`), and build
   `std` in PA36 (`make -C pa36 test`).
5. Complete the **initial self-hosting milestone (PA37)** with `make inception`
   (or `make -C pa37 test`). Stage 1 runs the PA1–PA24 suites
   (`make -C pa37 test-through-pa24`) and stage 2 must reproduce stage 1 byte
   for byte (`MATCH rustgm`).
6. Complete the **follow-on and full self-hosting track (PA38–PA45)**:
   host build scripts and procedural macros (`pa38`, `pa39`), stack unwinding
   (`pa40`), edition closure (`pa41`), target features, SIMD and inline
   assembly (`pa42`), async state machines and async ownership/drop (`pa43`,
   `pa44`), and final frontend acceptance plus complete self-hosting over the
   entire PA1–PA45 course ladder (`make -C pa45 test` and
   `make -C pa45 test-self-hosting`). From PA38 on, your compiler builds the
   build scripts and procedural-macro crates as well as every target crate.

Every exported assignment folder (PA1–PA45) has a `README.md`, a grading suite
manifest, and a runnable `make -C paN test` target.

## CPPGM backend

**Use CPPGM's in-process LowIR library for native code generation.** Lower
into a typed program, build the module through the library API and send its
ELF object to the host linker. You do not need to write a temporary LowIR file
or launch a parser for each native build. Keep `--emit-lowir` for the
assignments that grade [the text view](shared/lowir.md) and for debugging.

```sh
make setup-backend
make backend-example
```

[Start with the C example](examples/lowir-library/return42.c). It creates a
module through the public interface, validates it in memory, compiles it and
writes an ELF object. The library takes LowIR, not Rust source. Your compiler
still owns Rust parsing, semantics and lowering. The example needs Linux
x86-64 and C/C++ build tools.

Use `python3 scripts/backend.py obj/program.lowir -o obj/program` to try a text
example or use the compatibility path. [PA37](pa37/README.md) accepts that
path, but grades matching native objects and executables, so a library-based
build does not need to emit LowIR text at all.

`scripts/setup_backend.py --bundle PATH` installs from a downloaded bundle.
Either installation path verifies the bundle and the individual tool, library
and header hashes. The lock records the CPPGM release and library ABI.

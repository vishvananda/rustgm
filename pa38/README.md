# RustGM Programming Assignment 38 — Host tools and procedural macros

Compile the build-time tools of a crate graph with your own compiler and run
them. [PA34](../pa34/README.md) ran build scripts compiled by the pinned host
toolchain; from this assignment on, the pinned rustc is only a reference
oracle and the source of recorded configuration. Build every host tool against
the [standard-library profile](../pa36/README.md) that your compiler builds
from the original sources.

## Build scripts

Plan the standard library's own graph as the pinned Cargo does. Use its
selected features. Use its build-script outputs, recorded from the pinned
toolchain as hosted configuration, instead of hand-written cfg values.

Compile every other build script with your compiler, link it and run it
under PA34's contract:

- the package root as its working directory
- its declared environment
- ordered directives
- a dedicated output directory

Record its compiler-version probes as configuration inputs.

Compile each library and macro crate with the environment Cargo gives that
compile: its package's `CARGO_PKG_*` values and `CARGO_MANIFEST_DIR` from the
original manifest, `CARGO_CRATE_NAME`, and its script's `rustc-env` values and
`OUT_DIR`. A fixture package has no manifest; it declares its folder's name and
version 0.0.0. Its script runs with the same package values.

## Procedural macros

Compile the original `proc_macro` library from the pinned sources. Compile a
procedural-macro crate and its dependencies into one host executable:

- Generate the entry table that rustc's proc-macro harness generates, in
  source order. Like rustc, collect the entries after expansion: an entry
  that a `macro_rules!` expansion at the crate root defines is one, in the
  expansion's place.
- Link the bridge's server half that your compiler supplies.
- Record an interface: each entry's name, kind, derive helpers and
  definition location, and the identity of the executable.

When a target crate invokes a function-like macro:

1. Identify the macro's defining crate and exported entry. An
   [extern crate with `#[macro_use(describe)]`](tests/expansion/macro-use.rs)
   makes the named entry available in nested modules, even when the
   crate has a local alias. A library can also
   [re-export the entire macro crate](tests/libraries/facade/src/lib.rs).
   Its [client](tests/native/reexported-host.rs) can reach those entries
   through the library's public alias or through a `$crate` path in
   the library's declarative macro. Both paths invoke the defining host.
2. Run the macro in its host process.
3. Transfer typed token streams that keep each token's delimiter, spelling,
   span and hygiene.
4. Preserve the input's source origins and associate generated tokens with
   their expansion.
5. Feed the returned tokens into the ordinary expansion pipeline.

Isolate host macro execution from frontend state. Convert each of these
into a diagnostic at the invocation location:

- a host that fails to start
- a panic, abort or timeout
- output that does not parse

Use the abort profile for build scripts and macro hosts in PA38 and
[PA39](../pa39/README.md). The host's panic hook can report a string
payload before termination. A non-string payload still identifies a
panic. A direct abort has no panic payload. Distinguish all three in
the [isolation macro](tests/macros/isolation/src/lib.rs). A macro that
catches its own panic and continues requires [PA40](../pa40/README.md).

Preserve the selected host, target and dependency identities in the build
graph.

## Tool surface

Use the crate-build interface to build host tools and pass the selected
interface to the target compilation. Use the crate expansion view
(`--emit-expanded-crate`) to inspect the invocation and its output, and the
LowIR pipeline to build and run target programs. The pinned Rust Reference
describes [procedural macros](../doc/rust-reference/src/procedural-macros.md).

## Check your implementation

- **Build scripts:** compare your script's directives and generated files with
  those of the reference build.
- **Macros:** test token and span round trips with a small macro crate, then
  with a macro crate over the original `proc-macro2` and `quote`. Check:
  - nested and delimiter-free groups
  - punctuation spacing
  - retained source locations
  - hygiene
  - failure diagnostics
- **Native runs:** build and run target programs that use the generated syntax.

### Check token origins

Run the [span case](tests/expansion/spans.rs) with overflow checks enabled
in your compiler. The first token comes directly from source and can have
no parent expansion. Check its span and edition before following any parent
link. Now trace the [nested invocation](tests/expansion/crate-root.rs)
and the forwarded expressions in the [native client](tests/native/introspection.rs).
The spelling of a token alone cannot tell you which expansion supplied it.

From a student checkout, run these cases and their prerequisites with
your prebuilt compiler.

```sh
make -C pa38 test-selected RUSTGM_TEST_APP=/absolute/path/to/rustgm \
    PA38_ARGS='--family expansions --family programs --case spans --case crate-root --case introspection'
```

## Grading

Run `make test` here, or `make test-host-tools` at the root. The suite is
[outcomes.json](tests/outcomes.json), declared before any reference existed;
[tests/README.md](tests/README.md) describes its families. The pinned rustc's
results are recorded under `tests/oracles/`, with their hashes in
`tests/oracles.json`. The grader builds every host tool with your compiler and
caches it by identity under `obj/host-tools`.

- **Scripts:** each build script's status, directives, generated files and
  compiler probes equal those of the rustc-built script. PA34's driver then
  replays its suite with the script your compiler built.
- **Macros:** each macro crate builds into a host, over original crates that
  the scripts your compiler built have configured.
- **Expansions:** each case's `OUT` constant, read from the crate expansion
  view, equals what the rustc-built program prints. Each failure case fails
  with status 1 and names its cause.
- **Programs:** native programs print what the rustc-built programs print.
- **Identity and scaling:** a host's key follows its compiler, plan and
  sources, and a macro's cost grows linearly with its input.

The interface records attribute and derive entries, and PA38 grades
function-like expansion. [PA39](../pa39/README.md) applies attribute and
derive entries on top of this host boundary.

# RustGM Programming Assignment 38 — Procedural macro hosts

Use the [PA36 build scripts](../pa36/README.md) to configure macro
dependencies. Build each host with your compiler, using the original
[PA35 standard library](../pa35/README.md) and the abort profile. The
grader prepares the proc-macro2 and quote scripts even when you run
this assignment alone. PA36 owns their results.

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

Run `make -C pa38 test` at the root for all 48 checks. The suite is
[outcomes.json](tests/outcomes.json), declared before any reference existed;
[tests/README.md](tests/README.md) describes its families. The pinned rustc's
results are recorded under `tests/oracles/`, with their hashes in
`tests/oracles.json`. The grader builds every host tool with your compiler and
caches it by identity under `obj/host-tools`.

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

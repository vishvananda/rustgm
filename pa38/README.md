# RustGM Programming Assignment 38 — Host tools and procedural macros

The graded suite for this assignment is pending.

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

## Procedural macros

Compile the original `proc_macro` library from the pinned sources. Compile a
procedural-macro crate and its dependencies into one host executable:

- Generate the entry table that rustc's proc-macro harness generates, in
  source order.
- Link the bridge's server half that your compiler supplies.
- Record an interface: each entry's name, kind, derive helpers and
  definition location, and the identity of the executable.

When a target crate invokes a function-like macro:

1. Identify the macro's defining crate and exported entry.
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

[PA39](../pa39/README.md) adds derive and attribute expansion on top of this
host boundary.

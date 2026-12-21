# RustGM Programming Assignment 39 — Derive and attribute macros

Extend the [PA38 host interface](../pa38/README.md) to expand procedural
derives and attribute macros. Use ordinary typed expansion and name
resolution for their output.

Keep PA38's abort profile when building the host and its dependencies,
including a dependency that invokes another macro. Check that the panic
strategy is part of the host's cache key before reusing a build in PA40.

## Required implementation

Apply attribute macros in source order, replacing the attributed item
with the selected macro's output. Register permitted derive helper
attributes and append the items emitted by derives. Preserve nested
expansion order, source provenance, delimiter-none groups, and punctuation
jointness across host token conversions.

- **Attribute macros.** An attribute macro receives its arguments and the item
  with every other outer attribute still on it. Its output replaces the item
  in the same item list and expands next, so a later attribute reaches the
  output only if the macro returns it. Each entry is an outer attribute on an
  item: an inner attribute, a statement or an expression is an error.
  Check definition requirements on the items that survive replacement.
  For example, an attribute can consume an `extern` block containing
  `type Handle<T>;`. Reject that generic foreign type if the macro
  returns the block unchanged.
- **Derives.** A procedural derive keeps its item and appends each member's
  output after it, in list order. The derive sees the item configured: a field
  or variant whose `cfg` fails is gone with its comma, and nested `cfg_attr`s
  are expanded. An attribute macro sees nested attributes as written.
- An [extern crate marked with `#[macro_use]`](tests/expansion/macro-use.rs)
  makes procedural derives and attribute macros available in child
  modules. A list such as `#[macro_use(Describe)]` selects only the named
  entries. The derive still brings its helper attributes with it.
- **Helpers.** A derive's helper attributes are inert inside the item it
  derives from. On any other item, a helper name is an unresolved attribute.
  A derive entry used as an attribute is unresolved as well.
- **Re-exports.** A library may re-export a macro crate's entries, as serde
  re-exports serde_derive's `Serialize` and `Deserialize`. Its metadata names
  the host that serves each re-exported entry. A crate that depends on the
  library reaches the entry by path, import, renamed import or glob import,
  without naming the macro crate, and a derive brings its helpers with it.
- **Macro crates that use macros.** A macro crate may itself use macros
  through its libraries, as educe derives with enum-ordinalize's re-exported
  `Ordinalize`. Build those hosts first; they expand the macro crate's own
  graph session before its host is built.
- **Tokens.** An item's tokens keep their source locations. A fragment that
  `macro_rules!` substituted reaches the host as an invisible group.
  Punctuation keeps its spacing, and an expansion's own tokens come back
  exactly as it produced them.

Build the original `serde_derive` host crate and its locked dependencies
with your compiler, as [PA38](../pa38/README.md) builds macro hosts.
Compile a target application that uses its real `Serialize` and
`Deserialize` expansions. Use the host/target separation from
[PA34](../pa34/README.md) and the runtime environment from
[PA36](../pa36/README.md).

A course crate has no library `derive` expansion: its derive lists name only
`Copy`, `Clone`, `PartialEq` and `Eq`. A procedural derive therefore needs a
crate compiled over the std graph, where the original `derive` runs it. The
crate expansion view still shows a course crate's procedural output.

## Tool surface

Use the expansion inspection mode (`--emit-expanded-crate`) for token and item
replacement checks. Use the crate build and LowIR pipeline to build, link, and
run the complete application.

## Check your implementation

Exercise helper attribute lookup, order-sensitive replacements, nested
derives, joint punctuation, and groups without delimiters. Run native
serialization and deserialization round trips with the original macro
output and the selected Serde dependency graph.

## Grading

Run `make test` here, or `make test-pa39` at the root. The suite is
[outcomes.json](tests/outcomes.json), declared before any reference existed;
[tests/README.md](tests/README.md) describes its families. The pinned rustc's
results are recorded under `tests/oracles/`, with their hashes in
`tests/oracles.json`. The grader builds every host tool with your compiler and
caches it by identity under `obj/host-tools`.

- **Scripts:** the build scripts of proc-macro2, quote, serde_core and serde
  report the same status, directives and compiler probes as their rustc-built
  scripts.
- **Macros:** the `probe` and `herald` fixture crates and original
  serde_derive build into hosts. serde_derive's graph of syn, quote, proc-macro2 and unicode-ident is
  compiled by your compiler.
- **Expansions:** each success defines constants, read from the crate
  expansion view, that equal what the rustc-built program prints. Each failure
  exits 1 and names its cause.
- **Programs:** native programs print what the rustc-built programs print,
  including serde's round trips through real derived implementations and
  entries that a library re-exports. The Serde program also checks an
  internally tagged enum with `deny_unknown_fields`. Its empty record
  variant accepts an empty payload and rejects a field belonging to the
  other variant.

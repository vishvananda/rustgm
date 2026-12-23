# RustGM Programming Assignment 34 — Editions and crate builds

Run the grading suite with `make -C pa34 test` (76 edition and mixed-crate
cases covering Rust 2018/2021/2024 semantics and host-graph closure, plus the
host `build.rs` generated-source, `rustc-cfg`/`rustc-env`, mixed-edition, and
replay check in `pa34/tests/build-driver/`).

Implement reproducible crate builds for the course's Rust 1.98.0 graph.
Extend [PA32](../pa32/README.md)'s build preparation to dependency graphs.
Start with small library and client graphs using [PA29](../pa29/README.md)'s
artifact and dependency identities.

## Build graph

- Resolve the selected manifests, lockfile, dependency renames, features,
  and target configuration. Carry each crate's edition through parsing,
  expansion, and metadata.
- Support the selected 2021 and 2024 crates. The original standard-library
  graph also uses a 2015 `rustc-demangle` and a 2018 `cfg-if` package.
  Support the edition behavior they require. The follow-on track covers
  the remaining edition rules.
- Preserve the edition of a method identifier from its source or macro
  origin. Edition-sensitive dispatch for arrays and boxed slices uses
  that identifier and the adjusted receiver. Apply
  `rust_2021_incompatible_or_patterns` to pre-2021 macro definitions whose
  inferred `pat` fragment can be followed by `|`. An explicit `pat_param`
  preserves the single-alternative behavior across editions.
- In Rust 2021, the `impl Trait` result of a free function or an
  inherent method captures every type parameter but only the
  lifetimes that its bounds name or elide. An elided lifetime in
  the bounds, such as `Item = &u8` after `&self` or a
  path like `Wrapper` that omits its lifetime, is the output elision
  lifetime and is captured. A function pointer or `Fn(..)` in the bounds
  owns the lifetimes elided inside it. A lifetime that only the hidden
  type uses is rejected.
- A trait method and its implementation capture every in-scope
  lifetime by default in both editions. A [view](tests/grading/opaque-editions/trait-hidden-2021.rs)
  can borrow the receiver even when its result bounds omit that lifetime.
  The view must still expire before the receiver goes out of scope.
- Build host tools and target crates as separate graph units. Use an
  explicitly pinned host toolchain for build-time tools. Compile every
  target Rust dependency with RustGM. From PA36 on,
  RustGM compiles the build-time tools too, and the pinned toolchain
  remains only a reference oracle.
- Run build scripts in their selected host and target contexts. Retain
  generated files, configuration flags, environment values, link
  directives, and dependency link metadata as explicit inputs to consumers.
  Reuse a host script build when its build inputs match. Run it separately
  for distinct contexts that affect its output.
- Retain per-crate compiler options, lint levels, crate types, panic
  settings, target features, and artifact dependencies. Keep orchestration
  outside the typed frontend phases.

Expand the same macro in two guests with different environment values.
Give each guest its own `--source-guest-cfg NAME` scope. Compare omitting a
variable with passing `--source-guest-env NAME=VARIABLE=` and then supplying
a nonempty value. Check that changing one guest leaves the other unchanged.
For a program that fails during startup, inspect which native libraries
survived configuration, including the static CRT condition, before tracing
its application code.

## Tool surface

Accept explicit `--edition=2021` and `--edition=2024` on the compiler,
keeping earlier input and output options. The last edition option selects
the edition for the entire invocation. Preserve explicit configuration
and runtime-check settings when selecting an edition. The original
`--source-core` metadata export without a `--source-profile` still requires a
2024 provider. Ordinary libraries and whole-source graphs can mix editions.
The driver builds
the selected graph and passes upstream metadata and generated inputs to
each target unit.

## Check your implementation

Use a small renamed-dependency graph, a package that generates source,
and mixed editions to test the driver before building the upstream
packages in [PA37](../pa37/README.md).
Freeze package bytes and versions, compilers, features, configuration,
generated files, and artifact identities. Replay the selected graph
offline after acquiring its sources. Check that the replay builds the
same target units and that their linked consumers run.

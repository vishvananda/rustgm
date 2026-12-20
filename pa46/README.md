# RustGM Programming Assignment 46 — Cargo builds

Build real Cargo workspaces with your compiler. Cargo plans the build and
runs build scripts. Your compiler compiles every crate, including build
scripts and procedural-macro crates. The host links, as in
[PA37](../pa37/README.md). No rustc compiles anything in a graded build.

Cargo calls your compiler directly, as it would call rustc:

```sh
RUSTC=path/to/rustgm cargo build --offline --locked
rustgm --edition 2024 main.rs && ./main
```

Your compiler answers Cargo's `-vV` and `--print` queries itself. It then
turns each unit into sessions over the hosted std graph of
[PA38](../pa38/README.md):

- **Library.** Write something at each output Cargo expects: `.rlib`,
  `.rmeta` and dep-info. A recipe that your later units read is enough. Also
  check a local library: compile it over std and the libraries it depends on,
  and fail its unit on an error.
- **C-compatible shared library.** Link a `cdylib` as a native shared
  object and expose its `no_mangle` and `export_name` symbols. When Cargo
  asks for both `cdylib` and `rlib`, emit the Rust recipe alongside the
  shared object in the same session.
- **Procedural macro.** Build a host, as in [PA38](../pa38/README.md) and
  [PA39](../pa39/README.md), and leave what your users need at the `.so`
  path.
- **Program or build script.** Compile the program's whole crate graph in one
  session and link it with its build scripts' link directives.
- **Probe.** A compile that a build script runs to test the compiler, from a
  file or standard input. It succeeds exactly when the crate compiles.

Cargo caches for you: it rebuilds a unit only when its inputs, as your
dep-info reports them, or its dependencies change.

Separate compilation against std metadata is not part of this assignment,
so every final unit compiles its whole graph.

## Required implementation

Make your compiler a replacement for rustc 1.98 on
`x86_64-unknown-linux-gnu`. Given no course mode (`--emit-MODE` or
`--count-MODE`), it must accept the command lines that Cargo, build scripts
and people give rustc. Course modes stay your own extensions. `-vV` and
`--version` print rustc's format for the language version you implement,
because Cargo and build scripts parse them.

- **Command line.** Accept rustc's stable command line, including `@file`
  arguments. The [option census](tests/README.md#option-census) puts every
  option, `--print` kind, `--emit` kind, `-C` setting and environment
  variable in one of three classes:
  - the same behaviour as rustc, the default
  - a documented difference, only for behaviour that comes from LLVM, such
    as `--emit=llvm-ir`
  - rejected with an error naming the option

  Coverage may start partial. This assignment requires what Cargo sends for
  its units and profile keys and what a person types, such as
  `rustgm main.rs`, `-o` and `--extern`. Reject each later entry by name
  until you implement it. Never ignore an option silently. Reject `-Z`, as stable rustc does, and any
  target but `x86_64-unknown-linux-gnu`.
- **Diagnostics.** Write rustc's human format, `error[E0308]: …` with
  `--> path:line:column`, and with `--error-format=json` write rustc's
  message objects. The wording is yours, but the primary span must name the
  file that rustc's names.
- **Outputs.** Leave every file the requested emit kinds name, using Cargo's
  names. A library built with `--emit=dep-info,metadata,link` leaves
  `lib<crate><extra>.rlib`, `lib<crate><extra>.rmeta` and `<crate><extra>.d`.
  A program leaves `<crate><extra>`. A procedural macro or `cdylib` leaves
  `lib<crate><extra>.so`. Report each `.rmeta` and `.rlib` with a JSON
  artifact message on standard error when Cargo asks for `--json=artifacts`.
- **Sysroot.** Keep the std sources and the hosted configuration in a
  sysroot laid out as rustc's, `lib/rustlib` beside your compiler's `bin`.
  `--sysroot` overrides it, and `--print sysroot` names it.
- **Queries.** Compute every answer. `--print cfg` must list exactly the
  cfgs your compiler evaluates as true, because Cargo picks
  target-specific dependencies from it.
- **Tests.** `--test` builds the crate as a test program, as rustc's
  harness does: `cfg(test)` is on, and a generated `main` passes every
  `#[test]` function to the sysroot's `test` crate, sorted by name, with
  its `#[ignore]` and `#[should_panic]` settings and its source span. Each
  test executable must accept libtest's options and print libtest's
  output. `cargo test --lib --bins --tests` must report rustc's results.
  `-C panic=abort` with `--test` is an error, as on stable rustc.
- **Build-script environment.** A unit's environment, `OUT_DIR` and its build
  script's `rustc-env` variables included, belongs to that crate. When a
  later session compiles the crate again, it must see the same values.

Extend the source-graph options of [PA34](../pa34/README.md):

- **Crate keys.** `--source-guest NAME@EDITION=PATH` names a guest by its
  key. `--source-guest-crate-name KEY=NAME` gives it a different crate name.
  One graph can then hold:
  - two versions of one crate
  - a library and the program of one package
  - a crate named like one of std's own dependencies (`cfg_if`, `libc`,
    `hashbrown`)

  A renamed guest's identity uses its key as the disambiguator, so symbols
  stay distinct.
- **Extern lists.** `--source-guest-extern KEY` gives the guest its own list
  in place of every earlier crate. `--source-guest-extern KEY=ALIAS=TARGET`
  adds the earlier guest `TARGET` under `ALIAS`, as Cargo's
  `--extern ALIAS=...` does for a renamed dependency. Such a guest still
  reaches `core`, `alloc`, `std`, `proc_macro` and `test` by name. A target
  that is not an earlier guest is a usage error.
- **Dependency files.** `--source-guest-dep-info KEY=PATH` writes rustc's
  Makefile dep-info for that guest. It lists every file the guest's
  expansion read: module files, `#[path]` targets, `include!`,
  `include_str!` and `include_bytes!`. It adds one `# env-dep:NAME=VALUE`
  line per variable read by `env!` or `option_env!`, or `# env-dep:NAME`
  when the variable was absent. Cargo uses this file to decide what to
  rebuild.
- **Stable channel.** `--source-guest-stable KEY` compiles the guest as
  stable rustc would. Any `#![feature]` is error E0554, even for a feature
  your compiler implements. Build scripts such as anyhow's and proc-macro2's
  depend on this: they probe for nightly features and must see the probe
  fail. The sysroot's own guests keep their features.

## Grading

Run `make test-pa46`. The grader, `scripts/grade_cargo.py`, runs every case
twice: first with the pinned rustc 1.98.0 and its Cargo, then with your
compiler as rustc, and compares the results. The pinned toolchain's results
are saved, so it only runs again after its inputs change. See
[`tests/README.md`](tests/README.md) for the details. The families are:

- **Options.** rustc's command line: queries, `--emit` naming, `-o`,
  `--out-dir`, `--extern`, `@file`, and options rejected by name.
- **Direct.** Command lines a person types, and the programs they build,
  including `--test` harnesses run with libtest's options.
- **Diagnostics.** The human, short and JSON formats, with rustc's files and
  error codes.
- **Workspaces.** Offline workspaces under `tests/workspaces/`, built by the
  pinned Cargo with `RUSTC` set to your compiler. They must produce the same
  units, and programs with the same output. `cargo test` must report
  rustc's test results.
- **Rebuilds.** A second build does nothing. Touching one file rebuilds
  exactly the units that depend on it.
- **Failures.** A type error in a dependency fails that crate's unit, and
  a failing test fails `cargo test`. In both cases Cargo exits with status
  101.
- **Real graphs.** A vendored crates.io graph (serde, serde_derive, syn and
  serde_json) with build scripts and derive macros.

## Reproduce a crate regression

Run `make -C pa46 test-regressions` from the repository root to check
[small examples from the Cargo builds](hosted/regressions.json) against
the original standard library. Each entry names a test in the assignment
that introduces the feature. These examples are separate from the graded
Cargo workspaces. The runner compares each program with pinned Rust,
including the expected failures.

To work on one case, build your compiler and run the following command
with its path and the manifest you want to check.

```sh
python3 scripts/storage.py run --prune-under obj/hosted-fixtures -- \
    python3 scripts/check_hosted_fixture.py --app obj/student/release/rustgm \
    --manifest pa26/tests/hosted-forwarded-try.json
```

## Check your implementation

Start with a two-crate workspace and a renamed dependency. Then add a build
script that writes code to `OUT_DIR` and sets a `rustc-cfg` and a
`rustc-env`. Then add a local crate named `hashbrown`, and a derive macro.
Try a [derive entry generated by an item macro](tests/workspaces/mixed/derive_macros/src/lib.rs).
Expand the macro crate's root to discover the entry before compiling its host.
Run `cargo build` twice and check that the second build does nothing.
Compare your dep-info with rustc's, file by file.

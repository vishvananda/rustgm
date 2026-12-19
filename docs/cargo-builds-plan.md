# Cargo builds plan

Status: proposed 2026-12-18. It adds PA46, *Cargo builds*, after PA45.

## Goal

`rustgm` can be used anywhere the pinned rustc 1.98.0 is used on
`x86_64-unknown-linux-gnu`, as CPPGM's driver can replace the host C++
compiler. Cargo, build scripts and people call either one with the same
command line:

- `RUSTC=…/rustgm cargo build`, `check`, `run` and `test` work on real
  workspaces, offline and locked.
- A build script that runs `$RUSTC` to probe the compiler gets the answer
  rustc would give.
- `rustgm main.rs`, and any other stable command line, behaves as rustc
  does:
  - the same exit status
  - the same files under the same names
  - the same `--print` output
  - programs that behave the same

Cargo still only plans. It invokes the compiler once per unit, runs the build
scripts RustGM compiled and hands their directives to dependents. RustGM
compiles every crate, including build scripts and procedural-macro crates.
The host links, as in PA37. This keeps the adopted rule from the
[full self-hosting plan](full-self-hosting-plan.md): no rustc compiles
anything in a graded build.

Out of scope:
- rustdoc and clippy-driver, the separate tools behind `cargo doc`,
  doc tests and `cargo clippy`
- other targets
- `-Z` options, which rustc also rejects on the stable channel

## Parity contract

Each stable rustc 1.98 option, `--print` kind, `--emit` kind and `-C` setting
falls in one of three classes. The handout's option census lists every one.

1. **Same behaviour.** This is the default class.
2. **Documented difference.** This class covers only behaviour that comes
   from LLVM:
   - `--emit=llvm-ir` and `llvm-bc` compile the crate and fail exactly when
     rustc would, but write RustGM's own IR. autocfg probes with them and
     reads only the exit status.
   - `-C` settings that only tune LLVM (`llvm-args`, `passes`,
     `codegen-units`, `embed-bitcode`, `lto`) are accepted and have no
     effect.

   An option that changes meaning does not belong here. For example,
   `-C target-feature` and `-C target-cpu` change `cfg(target_feature)`.
3. **Rejected.** An option RustGM cannot honour yet fails with an error
   naming it. It is never ignored silently. Coverage starts partial: the
   first contract covers what Cargo and build scripts send, plus a person's
   `rustgm main.rs`, `-o` and `--extern`. Everything else starts here, and
   this class shrinks with each contract.

Diagnostics use rustc's formats:
- human output: `error[E0308]: …` with `--> path:line:column`
- `--error-format=json`: rustc's message objects, with level, code, spans and
  `rendered`

The wording is RustGM's. The grader checks:
- the exit status
- that the JSON is well formed
- that the primary span names the file rustc names

Lint options (`-A`, `-W`, `-D`, `-F`, `--cap-lints`) are accepted. RustGM
reports the lints it implements, and `-D warnings` turns those into errors.

## Stages

**Stage A, the driver (PA46).** Everything a caller observes, with
whole-graph compilation inside. Library outputs are recipes that only RustGM
reads. Rustc likewise reads only its own version's libraries, so one build
cannot mix the two compilers.

**Stage B, separate compilation (a later assignment).** Stage B starts by
running the alloc and std export census, which the adopted direction requires
before any metadata-transport work. It then makes `.rlib` hold RustGM
metadata and a native object, and makes final units link objects instead of
compiling the whole graph again. It adds `staticlib` and `dylib`, which
stage A rejects. Relink, don't rebuild, builds on stage B.

## Why a new assignment

PA45 is released at a finite contract, and PA38/PA39 grade fixed graphs. Cargo
support needs everything they need, plus a rustc-compatible driver, a
per-crate extern prelude in source graphs and deferred linking of library
units. Folding that into a released assignment would reopen it, so PA46
carries it instead.

## What probing real projects found

`scripts/cargo_probe.py` records the pinned `cargo check` of a workspace and
replays each target as a whole-graph session. On ironspark, vizier, cantrip
and oracle-grammar (about 350 units in all), it found:

- compiler gaps, each fixed in its owning assignment with a student fixture
  (re-exported procedural macros, reborrow loops, projection-bound impl
  parameters, edition-2021 opaque captures, coherence over `Box`, and others)
- graph gaps that only Cargo-shaped builds expose:
  - std's private dependencies (`cfg_if`, `libc`, `hashbrown`) collide with
    crates.io crates of the same name
  - Cargo renames dependencies (`common = { package = "crypto-common" }`)
  - one graph can hold two crates with one name: two versions, or a bin and
    the lib it uses

The second group is now supported by `--source-guest-crate-name KEY=NAME`
and `--source-guest-extern KEY[=ALIAS=TARGET]`. With an extern list, a guest
reaches only the sysroot crates (`core`, `alloc`, `std`, `proc_macro`,
`test`) and its own externs, as rustc does.

## Design of stage A

Cargo calls `rustgm` directly. The same binary keeps its course interface,
with no second target and no second parser:
- **Course modes.** These are rustgm's own extensions, as `-Z` is rustc's.
  They are spelled `--emit-MODE` and `--count-MODE`, which never collide with
  rustc's `--emit=KINDS`.
- **Shared options.** `--edition`, `--cfg`, `--extern NAME=PATH`,
  `--crate-name`, `--crate-type`, `-o`, the lint levels and `--cap-lints`
  already mean what they mean to rustc.
- **No course mode.** rustgm behaves as rustc. Today it fails with "expected
  a compiler mode", so no course contract depends on this case.
- **Queries.** The compiler computes its answers; none are replayed text.
  - `-vV` prints rustc's format for the language version rustgm implements:
    `rustc 1.98.0 (…)`, `host:` and `release:`, without the `LLVM version`
    line. Cargo and build scripts such as rustversion and autocfg parse it.
  - `--print cfg` lists the target table that `cfg` evaluation itself
    uses. Cargo resolves `[target.'cfg(…)'.dependencies]` from this list, so
    recorded text could pick dependencies that the compiler then
    configures differently.
  - `file-names` follows the output-naming rules. `sysroot` and
    `target-libdir` name the sysroot that the driver found.

Acting as rustc is compiler work, so it belongs to the student's compiler and
not to a course script. rustgm compiles itself, so self-hosting covers the
driver, and urustc can ship it as its standalone driver.

- **Sysroot.** A setup step, `make toolchain`, writes rustc's layout under
  `obj/toolchain`:
  - `bin/rustgm`, a hard link to the compiler, so the driver finds its sysroot
    from its own location, as rustc does. `--sysroot` overrides this.
  - `lib/rustlib/src/rust/`, the assembled library sources: the std graph,
    `proc_macro`, `panic_unwind`, their vendored crates and the
    `compiler_builtins` stand-in.
  - `lib/rustlib/rustgm/hosted-abort.args` and `hosted-unwind.args`, the
    hosted configuration as `@file` arguments. These are the driver's own
    `--source-core`, `--source-guest`, `--source-guest-cfg` and
    `--source-guest-env` options with absolute paths, so the existing
    parser and validation read them.
  - `lib/rustlib/rustgm/proc-macro-server/`, the server half of the bridge.
- **Recipes.** A library's `.rlib` and `.rmeta` hold a recipe, a versioned
  line format that only the driver reads (`dev/bin/driver/rustc/recipe.rs`):
  - the crate's name, edition, root, release channel, debug assertions and
    `cfg`s
  - its environment: the variables its session read, as rustc's dep-info
    records them (Cargo's variables, `OUT_DIR` and its build script's
    `rustc-env` variables). A dependent's session reads only these.
  - its `--extern` aliases with the paths of its dependencies' recipes
  - its `-L` and `-l` link directives
  - for a procedural-macro crate, the interface and host it built

  A session reads the closure of its recipes, dependencies first, and
  turns each into the driver's own source-graph options.
- **Caching.** Cargo is the cache. It builds each macro host and build script
  once and reuses it until its inputs change, so the driver keeps no identity
  cache of its own.
- **Programs.** One session compiles the closure and the program to a
  backend object: in process when the backend bridge loads, otherwise
  through the CPPGM executable `make toolchain` recorded. The host `cc`
  links it with the closure's native libraries and the unwind personality.
- **Procedural macros.** A macro unit writes the PA38 interface and links
  its PA39 host, a session over the unwinding std graph, the closure, the
  server half of the bridge and the generated harness. Dependents load it
  through the recipe at the `.so` name.

| Invocation | RustGM's answer |
| --- | --- |
| `-vV`, `--version`, `--print` kinds | Answers the compiler computes: version constants, its own cfg table adjusted for `--cfg` and `-C` settings, output names and the sysroot found |
| lib/rlib, `--emit=dep-info,metadata,link` | A check session over std, the crate's recipe closure and the crate. It writes a *recipe* at the `.rlib` and `.rmeta` names and exact dep-info: the files and `env-dep`s the session read |
| proc-macro | A PA38/PA39 host from the recipe closure, left at the `.so` name |
| bin, build-script bin, `rustgm main.rs` | One source-graph session over the recipe closure, ordered by dependency. Each crate is keyed apart from std's graph and gets exactly its own externs, environment and macro hosts. The host links the result with the `-l`/`-L` options and the recipes' native libraries |
| A build script's probe (`--emit=metadata`, `llvm-ir`, source `-`) | A check session; it succeeds exactly when rustc's would. Stable-channel rules apply: `#![feature]` is E0554 |
| `--test` | Harness generation over the crate (`#[test]` expansion and a generated `main`), then a program unit |
| cdylib | Link a native shared object from the whole graph. A simultaneous rlib gets the recipe from the same session |
| staticlib, dylib | Rejected until stage B |

## Student contract and fixtures

- `pa46/tests/options/`: the option census. Each case runs the pinned rustc
  and the student's compiler with the same command line in fresh directories.
  It compares the exit status, the names of the files left, `--print` output
  and the behaviour of the programs built.
- `pa46/tests/direct/`: command lines a person writes:
  - `rustgm main.rs`
  - `-o` and `--out-dir`
  - a library and `--extern`
  - `@file` arguments
  - `--test`
  - JSON and human diagnostics
- `pa46/tests/workspaces/`: small offline workspaces covering:
  - features, `cfg`s and renamed dependencies
  - two crates of one name
  - a crate named like a std dependency
  - a build script that writes `OUT_DIR` code and `cfg`s
  - a procedural macro re-exported by a library
  - native link directives
  - `cargo test`
  - a vendored real graph (serde, serde_json, syn) from `third_party`
- The oracle runs each workspace's Cargo command with the pinned rustc and
  records each program's output. The grader runs the same command with
  `RUSTC` set to the student's compiler and compares.
- The recipe format is the student's own: only the student's compiler reads it.

## Relation to relink, don't rebuild

`cargo urc` and early cutoff (`~/rustgm-analysis/relink.md`) need each crate
compiled separately to metadata and an object over std. That is stage B,
so it is not part of PA46. The driver keeps the pieces it
needs:

- unit identity from Cargo's `-C metadata`, which private edits do not change
- exact dep-info with `env-dep` lines
- a recipe that can grow into the versioned build manifest

With separate compilation, the driver can reuse an object when a
dependency's interface digest is unchanged, even when Cargo reruns the unit.

## Steps

1. Compiler prerequisites, done on `real-crate-fixes`:
   - guest keys, crate names and scoped externs
   - dep-info from a source-graph session (`--source-guest-dep-info`)
   - the stable release channel per guest (`--source-guest-stable`), where
     `#![feature]` is E0554
2. An interim reference, done and retired: a script drove the Cargo
   protocol end to end over the course scripts until the driver matched it
   on the five-crate workspace.
3. The option census, done: every stable option, `--print` kind, `--emit`
   kind, `-C` setting and environment variable of rustc 1.98, classified in
   `pa46/tests/README.md`, with what PA46 requires and what waits.
4. The RustGM sysroot, done: `make toolchain` writes the library sources,
   the hosted `@file` configuration and the proc-macro server under
   `obj/toolchain`.
5. rustc's interface in `dev/bin/driver/rustc`, for invocations without a
   course mode. Done:
   - command-line parsing, `@file` expansion and the census's rejections
   - computed queries and output naming
   - library recipes, exact dep-info and artifact notifications
   - in-process check sessions for libraries and probes

   `cargo check` of a library workspace passes and rechecks as fresh.
   `--cap-lints warn` and `#![crate_name]` are done. Diagnostics follow
   rustc's human, short and JSON formats, with the summary and `--explain`
   note, `--color` and the `--json` rendering flags. Each primary span
   names the file the crate opened, as rustc names it. Codes are given only
   where RustGM's diagnostic names one (E0554), and lint names only for the
   lints the driver reports.
6. Programs and build scripts, done: a whole-graph session, the backend
   object, and a `cc` link with the native-link plan and the unwind
   personality. `-o`, `--out-dir`, `-C extra-filename`, `-C panic`,
   `-C opt-level`, `-C linker`, `-C link-arg(s)`, debug assertions and
   overflow checks behave as rustc's; a build script links and runs. Each
   crate's arithmetic follows its own `-C overflow-checks`, the sysroot's
   wraps as rustc's dist build does, and a generic body keeps its crate's
   setting where it is instantiated, except that
   `#[rustc_inherit_overflow_checks]` functions and closures follow the
   instantiating crate. PA46's `options/` family needs cases for
   `-C overflow-checks` and `-O`. Two documented differences remain, both
   in the census:
   - A session's whole graph becomes one object at the final unit's
     opt-level, where rustc builds each dependency at its own profile's
     level, so a profile's per-package opt-level has no effect.
   - The hosted std is built without std's `backtrace` feature, which would
     add addr2line, gimli, object, miniz_oxide and adler2 to every hosted
     session. A panicking program's standard error omits rustc's
     `RUST_BACKTRACE` note, and `RUST_BACKTRACE=1` prints no backtrace.
7. Procedural-macro units, done: the interface and the host build in
   process, left at the `.so` name with `-C prefer-dynamic` accepted. The
   five-crate workspace (a build script writing `OUT_DIR` code, a renamed
   dependency, a local `hashbrown` and a derive macro) builds and runs with
   rustc's output, and rebuilds nothing the second time.
8. `--test`, done. `--test` turns on `cfg(test)` and makes the crate a
   program whose generated `main` calls `test::test_main_static` with one
   descriptor per `#[test]` function, sorted by name as rustc's are. A
   descriptor carries the test's path, `#[ignore]` with or without a
   reason, `#[should_panic]` with or without `expected`, the source span and
   the test type; a test returning `Result` goes through
   `assert_test_result`. Tests in nested modules are re-exported towards the
   root, where the generated items name them. The hosted test configuration
   (`pa46/hosted/test.json`, recorded by `scripts/hosted_configuration.py
   record-test`) adds `test`, `getopts` and `rustc-std-workspace-std` to the
   unwind graph from their original sources, and `make toolchain` writes it
   as `hosted-unwind-test.args`. Getopts needed three compiler fixes: the
   `Join` selection (`Vec<String>::join(&String)`), a closure in a generic
   function whose projected result a field read needs (libtest's
   `catch_unwind` wrapper), and a fold accumulator that receives a reborrow
   of a captured slice (getopts' `each_split_within`). `-C panic=abort
   --test` is refused, as rustc refuses it without `-Zpanic_abort_tests`. A
   2015-edition crate's harness is rejected as not supported yet.
   `scripts/check_rustc_interface.py` runs the harness with libtest's options
   beside rustc's, and with `--cargo` compares `cargo test --lib --bins
   --tests`. Doc tests need rustdoc, which is outside this interface.
9. The PA46 suite, done as a draft: `make test-pa46` runs
   `scripts/grade_cargo.py`. Its families are:
   - options, direct and diagnostics cases, including `--test` harnesses
     run with libtest's options
   - offline workspaces, with rebuild and failure cases, and `cargo test`
     with a passing and a failing integration test
   - a vendored serde and serde_json graph

   The pinned toolchain's results are recorded under
   `obj/oracle-cache/pa46`. `make test-rustc-interface` remains as the
   maintainer probe that preceded the suite. PA45's full ladder runs the
   suite against the stage 1 compiler (`cargo:pa46`).
10. Acceptance: ironsmith, ironspark, vizier, cantrip and oracle-grammar build
    and pass their tests under Cargo once their compiler gaps are closed.
    `scripts/cargo_acceptance.py NAME=PATH...` runs `cargo build
    --keep-going` and `cargo test --lib --bins --tests --no-fail-fast` with
    `RUSTC` naming RustGM and Cargo's target folder under
    `obj/cargo-acceptance/`. Its report names each failed unit as Cargo does,
    with its first error, and each test executable with its counts and
    failing tests, then a table of the projects side by side. `--frozen`
    leaves the projects unchanged, and a Git checkout's status is compared
    before and after. These are measurements, not fixtures, because the
    projects are outside the repository. `scripts/cargo_probe.py` stays the
    fast replay of one crate graph.

Stage B, in a later assignment, starts with the alloc and std export census.

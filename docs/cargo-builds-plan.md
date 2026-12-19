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
compiling the whole graph again. It adds `staticlib` and `cdylib`, which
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
- **Version.** `-vV` prints rustc's format for the language version rustgm
  implements, `rustc 1.98.0 (…)` and `host:`. Cargo and build scripts such
  as rustversion and autocfg parse it.

Acting as rustc is compiler work, so it belongs to the student's compiler and
not to a course script. rustgm compiles itself, so self-hosting covers the
driver, and urustc can ship it as its standalone driver.

- **Sysroot.** A setup step materializes a RustGM sysroot, which holds:
  - the assembled std sources
  - the hosted configuration: guests, cfgs and environment
  - the query answers recorded from the pinned toolchain
  - the proc-macro server sources

  The driver finds the sysroot as rustc does: by `--sysroot`, or beside the
  executable.
- **Caching.** Cargo is the cache. It builds each macro host and build script
  once and reuses it until its inputs change, so the driver keeps no identity
  cache of its own.
- **Interim reference.** `scripts/cargo_rustc.py` prototyped the Cargo
  protocol over the existing course scripts. It built a five-crate workspace
  with output identical to rustc's: a build script, a renamed dependency, a
  local `hashbrown` and a derive macro. `rustgm` must match it on that
  workspace, and then the script is deleted.

| Invocation | RustGM's answer |
| --- | --- |
| `-vV`, `--version`, `--print` kinds | Answers recorded from the pinned toolchain, with `cfg` adjusted for `-C panic`, `--cfg`, target features and `--sysroot` |
| lib/rlib, `--emit=dep-info,metadata,link` | A check session over std, the crate's recipe closure and the crate. It writes a *recipe* at the `.rlib` and `.rmeta` names and exact dep-info: the files and `env-dep`s the session read |
| proc-macro | A PA38/PA39 host from the recipe closure, left at the `.so` name |
| bin, build-script bin, `rustgm main.rs` | One source-graph session over the recipe closure, ordered by dependency. Each crate is keyed apart from std's graph and gets exactly its own externs, environment and macro hosts. The host links the result with the `-l`/`-L` options and the recipes' native libraries |
| A build script's probe (`--emit=metadata`, `llvm-ir`, source `-`) | A check session; it succeeds exactly when rustc's would. Stable-channel rules apply: `#![feature]` is E0554 |
| `--test` | PA31's harness generation over the crate, then a program unit |
| staticlib, cdylib, dylib | Rejected until stage B |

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
2. The interim reference `scripts/cargo_rustc.py`, done: the Cargo protocol
   end to end over the course scripts.
3. The option census, done: every stable option, `--print` kind, `--emit`
   kind, `-C` setting and environment variable of rustc 1.98, classified in
   `pa46/tests/README.md`, with what PA46 requires and what waits.
4. The RustGM sysroot: a setup step that materializes the std sources,
   hosted configuration, query answers and proc-macro server.
5. rustc's interface in `dev/bin/driver`, for invocations without a course
   mode:
   - command-line parsing and queries
   - output naming
   - rustc's diagnostic formats
   - library recipes
   - in-process check sessions for libraries and probes
6. Programs and build scripts: a whole-graph session, the backend object, and
   a `cc` link with the native-link plan and the unwind personality.
7. Procedural-macro units: the interface session and the host build,
   in-process.
8. `--test` through PA31's harness generation.
9. The PA46 suite: option, direct and workspace cases, outcomes, oracle and
   grader. Registration as a planned assignment is done.
10. Acceptance: ironsmith, ironspark, vizier, cantrip and oracle-grammar build
    and pass their tests under Cargo once their compiler gaps are closed.
    These are measurements, not fixtures, because the projects are outside
    the repository.

Stage B, in a later assignment, starts with the alloc and std export census.

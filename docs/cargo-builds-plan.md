# Cargo builds plan

Status: proposed 2026-12-18. It adds PA46, *Cargo builds*, after PA45.

## Goal

`cargo build --offline --locked` builds a real workspace with RustGM as its
compiler: `RUSTC=…/rustgm-rustc cargo build`. Cargo still only plans. It
invokes the compiler once per unit, runs the build scripts RustGM compiled and
hands their directives to dependents. RustGM compiles every crate, including
build scripts and procedural-macro crates. The host links, as in PA37. This
keeps the adopted rule from the [full self-hosting plan](full-self-hosting-plan.md):
no rustc compiles anything in a graded build.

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

## Design

Separate compilation against std metadata is not available yet. Host tools
remain whole-graph sessions until the export census sizes it. So library
units are recorded and checked, and final units compile the whole graph.

Cargo calls RustGM directly. The driver is a second binary target,
`rustgm-rustc`, in `dev/bin/` beside `rustgm` and sharing its driver code. It
accepts the rustc command lines Cargo and build scripts write, and it runs
sessions in-process. Acting as rustc is compiler work, so it belongs to the
student's compiler and not to a course script. The driver is Rust that RustGM
compiles itself, so self-hosting covers it, and urustc can ship it as its
standalone driver.

- **Sysroot.** A setup step materializes a RustGM sysroot: the assembled std
  sources, the hosted configuration (guests, cfgs, environment), the query
  answers recorded from the pinned toolchain and the proc-macro server
  sources. The driver finds it as rustc finds its sysroot: by `--sysroot`, or
  beside the executable.
- **Caching.** Cargo is the cache. It builds each macro host and build script
  once and reuses it until its inputs change, so the driver keeps no identity
  cache of its own.
- **Interim reference.** `scripts/cargo_rustc.py` prototyped this protocol
  over the existing course scripts. It built a five-crate workspace (build
  script, renamed dependency, a local `hashbrown`, a derive macro) with output
  identical to rustc's. `rustgm-rustc` must match it on that workspace, and
  then the script is deleted.

| Unit Cargo asks for | RustGM's answer |
| --- | --- |
| `-vV`, `--print cfg/sysroot/file-names/crate-name/split-debuginfo` | Answers recorded from the pinned toolchain as hosted configuration |
| lib/rlib, `--emit=dep-info,metadata,link` | A check session over std, the crate's recipe closure and the crate. It writes a *recipe* at Cargo's `.rlib` and `.rmeta` paths (source root, edition, cfgs, captured environment, externs, native libraries and macro externs) and exact dep-info: the files and `env-dep`s the session read |
| proc-macro | A PA38/PA39 host from the recipe closure; the `.so` path holds a recipe naming the interface and the host executable |
| bin, build-script bin, cdylib, staticlib | One source-graph session over the recipe closure, ordered by dependency. Each crate is keyed apart from std's graph and gets exactly its own externs, environment and macro hosts. The result is linked by the host with the `-l`/`-L` and recipe native libraries |
| A build script's probe compile (`CARGO_CFG_*` set, or source `-`) | A check session over std; it succeeds exactly when the crate compiles. Stable-channel rules apply: `#![feature]` is E0554 |
| `--test` | Deferred to PA31's harness generation; out of scope for PA46's first contract |

Diagnostics go to stderr in RustGM's format; Cargo prints lines that aren't
JSON verbatim. Artifact notifications are optional, because Cargo waits for
the process to exit without them.

## Student contract and fixtures

- `pa46/tests/workspaces/`: small offline workspaces covering features,
  `cfg`s and renamed dependencies, two crates of one name, a crate named like
  a std dependency, a build script writing `OUT_DIR` code and `cfg`s, a
  procedural macro re-exported by a library, native link directives, and a
  vendored real graph (serde, serde_json, syn) from `third_party`.
- The oracle runs the same `cargo build` with the pinned rustc and records each
  binary's output. The grader builds with `RUSTC` set to the student driver
  and compares exit status and stdout.
- The handout states the rustc options Cargo 1.98 sends, the outputs each
  unit kind must leave and the sysroot layout. The recipe format is the
  student's own: only the student's driver reads it.

## Relation to relink, don't rebuild

`cargo urc` and early cutoff (`~/rustgm-analysis/relink.md`) need each crate
compiled separately to metadata and an object over std. That waits for the
std export census, so it is not part of PA46. The driver keeps the pieces it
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
2. The interim reference `scripts/cargo_rustc.py` (done): the protocol
   end to end over the course scripts.
3. The RustGM sysroot: a setup step that materializes the std sources,
   hosted configuration, query answers and proc-macro server.
4. `rustgm-rustc` in `dev/bin/`: rustc argument parsing, queries, recipes and
   in-process check sessions for libraries and probes.
5. Programs and build scripts: a whole-graph session, the backend object, and
   a `cc` link with the native-link plan and the unwind personality.
6. Procedural-macro units: the interface session and host build in-process.
7. PA46 suite: workspaces, outcomes, oracle and grader. Registration as a
   planned assignment is done.
6. Acceptance: ironspark, vizier, cantrip and oracle-grammar build under
   `cargo build` once their compiler gaps are closed. These are measurements,
   not fixtures, because the projects are outside the repository.

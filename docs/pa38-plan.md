# PA38 host tools and procedural macros: plan

Adopted 2026-12-03 by the user, with the decisions below. It follows the rule
in the [full self-hosting plan](full-self-hosting-plan.md): RustGM compiles
every Rust crate in a graded build and never reimplements the library. It
replaces the earlier draft, in which the pinned rustc built the macro crates
and a `RUSTC_BOOTSTRAP` loader. It is implemented; [What was built](#what-was-built)
records where the result differs from the design below, and the
[release record](pa38-host-tools-release.md) its qualification.

PA38 (units `host-tools` and `proc-host`, owner `pa38`):

- **Build scripts:** RustGM compiles and runs them.
- **Function-like procedural macros:** RustGM compiles the original
  `proc_macro` library, the macro crate and the bridge's server half into one
  host executable per macro crate. The target compilation runs that
  executable as a separate process and feeds the returned tokens into
  ordinary expansion.
- **Derive and attribute application** stays in PA39.

## The short version

1. **Host tools are ordinary RustGM executables.** A build script or macro host
   is one whole-graph session over the std graph, as PA36 consumers and PA37
   are. It is linked through CPPGM and `cc`, and cached by the identity key the
   host graph already computes (`scripts/host_graph.py:96-99`). The std graph
   uses the real configuration (criterion F1 of the full plan).
2. **The bridge is the original one.** rustc's harness gives each proc-macro
   crate a table of `proc_macro::bridge::client::Client` built with
   `Client::expand1`/`expand2`
   (`compiler/rustc_builtin_macros/src/proc_macro_harness.rs:256-360`). RustGM
   generates the same table. The executable's entry point passes it to a small
   RustGM-owned server crate, which plays the role
   `rustc_expand/src/proc_macro_server.rs` plays inside rustc: it implements
   `proc_macro::bridge::server::Server`.
   - RustGM cannot load code into its own process, so this server half runs
     beside the macro.
   - It is compiler code, not a reimplementation of `proc_macro`.
   - It needs no unsafe code, no `dlopen` and no `RUSTC_BOOTSTRAP`.
3. **RustGM knows the entries because it compiled the crate.** The same compile
   writes a small interface artifact for the target compilation. In 1.98 the
   table itself carries no names (rustc keeps them in its private metadata), so
   this artifact is the only source of names.
4. **Output re-enters the macro_rules path.** Returned trees become a `Stream`
   with per-token `Origin`s. They are parsed once by
   `fragment::parse_expansion_with_inputs` for the invocation's context, then
   configured and installed as macro_rules output is
   (`dev/src/resolve/expansion.rs:1569-1659`).
5. **PA38 uses the crate expansion view.** `--emit-expanded` is a single-file
   macro_rules view with no externs or recursion
   (`dev/src/expand/macros/session.rs:1-2,75-80`). PA38 cases use
   `--emit-expanded-crate` and `--emit-lowir`.

## What exists

| Area | State |
| --- | --- |
| Tokens | Flat `Token{kind, start, end}` over a source or image string; literal spelling and suffix kept per kind (`lex/token.rs:45-54`); `RawIdentifier` keeps `r#` |
| Punctuation | Compound operators are single tokens (`lex/punctuation.rs:30-77`). Jointness is derived from the next byte or set by `Origin.joint` (`expand/stream.rs:48-49`, `expand/stringify.rs:13-21`) |
| Groups | `Delimiter` has Parenthesis, Bracket and Brace only (`syntax/token_tree.rs:19-24`). A captured nonterminal is one `Kind::Interpolated(ExpansionId)` handle whose original tokens are in `Registry::tokens` (`expand/registry.rs:101-110`) |
| Spans | Byte range in a `FileId`; expansion text is appended to the caller's image. `Origin{generated, original, context, introduction, joint, kind}` maps each generated range to source, hygiene and expansion (`expand/stream.rs:20-51`) |
| Hygiene | `Marks::apply` with `Transparency{Transparent, SemiOpaque, Opaque}` (`expand/marks.rs:35-114`), which correspond to call-site, mixed-site and def-site |
| Doc comments | Macro input already desugars them to `#[doc = r"…"]` (`expand/macros/prepare.rs:29-36,131-162`), as rustc presents them |
| Macro bodies | `Body::{Declarative, Builtin, Scoped}` (`resolve/expansion.rs:82-90`). Non-builtin attribute calls fail with "non-bang invocation has no bang fragment grammar" (`:784-786`) |
| Lexing a string | `Lexer::new(text)` and `Forest::parse` work on any string; `derive_output` already lexes template text into a `Stream` (`expand/builtin/derive_output.rs:296-321`) |
| Proc-macro traces | `crate_type = "proc-macro"` is validated only (`resolve/artifact_attributes.rs:135`); the `proc_macro` cfg is compiler-controlled (`expand/config.rs:211`) |
| Host graph | `host_graph.py` builds host units with the pinned rustc and records `Artifact(path, sha256, key)`; the key covers package, target, profile, features, compiler SHA-256 and dependencies (`scripts/host_graph.py:96-128`). Proc-macro units are rejected (`scripts/host_inputs.py:133-137`) and the target planner records a gap (`scripts/target_units.py:226-228`) |
| CLI | Dependency artifacts are refused outside `--emit-lowir` (`dev/bin/crates.rs:282-287`); only `core` can be a separately compiled provider, so host tools are whole-graph sessions |
| `proc_macro` source | About 5,000 lines. Depends on std and `rustc-literal-escaper` 0.0.8. Uses `staged_api`, `decl_macro`, `negative_impls`, `panic_can_unwind`, `restricted_std`, `rustc_attrs`, `extend_one`, `mem_conjure_zst` and `f16`; `bridge/selfless_reify.rs` builds `extern "C"` wrappers from zero-sized closures |

## Design

### Build scripts (`host-tools`)

- **Compile and run.** `host_graph.py` compiles each non-sysroot build script
  with RustGM, as one whole-graph session over the std graph, and links it.
  It then runs the script under PA34's existing contract: package root as the
  working directory, declared environment, ordered directives and the output
  directory.
- **Version probes.** A script's compiler-version probes still query the
  pinned rustc. proc-macro2's `compile_probe` is an example
  (`proc-macro2-1.0.107/build.rs:76-120`). These probes are hosted
  configuration, recorded as inputs, as PA34 already requires.
- **The sysroot's own scripts** (std's `build.rs` and libc's) are not run.
  Their outputs are recorded from the pinned toolchain as hosted configuration
  (criterion F1).
- **Oracle.** rustc compiles each script only as a test oracle. A script whose
  directives differ between the two builds is a failure.

### Macro host executable (`proc-host`)

`rustgm --crate-type proc-macro` on a macro crate:

1. Compiles the crate in the host configuration (`proc_macro` cfg, selected
   features) inside one whole-graph session over:
   - the std graph
   - `rustc-literal-escaper` and `proc_macro`
   - the crate's dependencies and the RustGM server crate
2. Collects the `#[proc_macro]`, `#[proc_macro_attribute]` and
   `#[proc_macro_derive(Trait, attributes(..))]` functions in source order,
   after expansion, and generates the `Client` table as rustc's harness does.
3. Generates an entry point that calls the server crate's `serve` with the
   table.
4. Writes the interface artifact:
   - crate name and edition
   - ordered entries with kind, name, derive trait, helpers and definition
     location
   - the executable's path and SHA-256
   - the identity key

Production code may not panic, so `serve` returns its errors from `main`.

### Server half

The server crate lives outside the frontend and is compiled only by RustGM, as
part of each macro host. It enables `proc_macro_internals`, as rustc's own
server does. It is linted by the audit. Clippy reads it with `RUSTC_BOOTSTRAP`
set for that check only, and it is never built by rustc.

- **Local:** token streams as trees, symbol interning, the `ts_*` construction
  and destructuring calls, `span_save_span` and
  `span_recover_proc_macro_span`. `ts_expand_expr` returns `Err(())`; it is an
  unstable API.
- **Asked of the RustGM process:**
  - `ts_from_str` and `literal_from_str`
  - `ts_to_string`, so printing stays RustGM's stringify printer
  - non-ASCII ident validation (ASCII identifiers are validated by the client,
    `bridge/symbol.rs:34-53`)
  - every span query
  - diagnostics
  - environment and path tracking
- **Panics in the abort profile:**
  - `serve` installs its panic hook before running any entry.
  - `serve` runs every entry with `force_show_panics` set. The client's hook
    then always calls the previous hook (`bridge/client.rs:225-243`). Without
    it the client hook hides the panic: an ordinary `panic!` reports
    `can_unwind()` even under `panic = "abort"`, and the process aborts
    silently.
  - The hook sends the message as a frame; the process then aborts, and RustGM
    reports the message at the invocation.
  - After PA40 the host builds with unwind and receives `PanicMessage`
    normally.

### Protocol and process

- **Channel.** The RustGM process creates a Unix-domain socket in its scratch
  directory and starts the host with its path. Safe std code works on both
  sides. The host's stdout and stderr go to RustGM's stderr, so a macro's
  `println!` cannot corrupt a frame or the `--emit-expanded-crate` output.
- **Frames.** Frames are length-prefixed. An expansion request carries:
  - the entry index and kind
  - the input stream, and the attribute stream for PA39
  - `ExpnGlobals{def_site, call_site, mixed_site}` as span handles
  - limits

  The host may answer with callback requests before it sends the result. The
  result is the output stream or a panic message, plus diagnostics and the
  tracked environment and paths.
- **Tree model.** It is the bridge's own:
  - `Group{delimiter incl. None, DelimSpan}`
  - `Punct{ch, joint}`
  - `Ident{sym, is_raw}`
  - `Literal{kind, symbol, suffix}`

  A span is a `u32` handle into RustGM's per-compilation span table. RustGM's
  codec is a pure module in `dev/src/expand`; the server crate writes its own,
  and the two check each other.
- **Process lifetime and failures:**
  - One host process per macro crate per compilation, started on that crate's
    first invocation and kept to the end. Macro statics then persist across
    invocations, as inside rustc.
  - It starts with a cleared environment plus the target unit's declared build
    environment, and the package root as working directory.
  - A timeout, signal, abort or protocol violation is diagnosed at the
    invocation, and later invocations get a new process.
  - Wall time, output tokens and callbacks have coarse limits.
  - Crates without procedural invocations start nothing.

### Target compilation

- **Interface.** `--extern alias=INTERFACE` accepts the interface artifact in
  `--emit-expanded-crate` and `--emit-lowir`. A new magic distinguishes it
  from crate metadata. The compilation checks the executable's SHA-256 before
  starting it.
- **Names.** Entries are bound in the macro namespace like imported macros.
- **Dispatch.** Bang entries get `Body::Procedural`. Attribute and derive
  entries resolve by name and are diagnosed as PA39 work when applied.

### Token and span transport

- **RustGM to bridge:**
  - Group pairs become `Group`s.
  - A compound punctuation token splits into `Punct`s, joint on all but the
    last; the last takes the derived spacing.
  - A lifetime becomes a joint `'` plus an `Ident`.
  - Literals become kind, symbol and suffix, taken from the spelling.
  - Doc comments come through the existing desugaring.
  - An interpolated capture becomes `Group(None)` around its original tokens.
  - Each token gets a span handle for its location and syntax context.
- **Bridge to RustGM:** print the trees to an image, lex it once (joint
  `Punct`s glue by longest match), and attach one `Origin` per token.
  - Input tokens keep their location and context.
  - New tokens take the span they were given: call-site Transparent,
    mixed-site SemiOpaque, def-site Opaque
    (`compiler/rustc_expand/src/proc_macro_server.rs:435-437`,
    `compiler/rustc_span/src/lib.rs:1269-1283`).
  - All three carry the procedural expansion's mark, so every generated token
    has the macro crate's edition (`rustc_span/src/hygiene.rs:912-914`).
  - Call-site and mixed-site use the invocation's location. Def-site uses the
    entry's definition location, from the interface.
  - `introduction` is the procedural expansion.
  - A `Group(None)` whose contents equal a capture returns as that capture's
    `Interpolated` handle. Any other `Group(None)` parses as one invisible
    group, which needs a new parser input form.
- **Span callbacks:**
  - `line`, `column`, `file`, `local_file`, `source_text` and `byte_range` read
    the existing origin and position lookups.
  - `start`, `end`, `join`, `subspan` and `resolved_at` add table rows.
  - `parent` and `source` follow `Invocation.parent` and `original`.

### Failure classes

Each is a diagnostic at the invocation location with exit status 1:

| Class | Examples |
| --- | --- |
| Load | Missing or changed executable, interface and executable disagree, the host fails its handshake |
| Resolution | Unknown entry, wrong kind (for example a derive used as a bang), before any host work |
| Execution | Panic with a string or other payload, abort, signal, timeout, protocol violation |
| Output | Tokens that do not parse in the invocation's context, `compile_error!` output, errors from `from_str` |

### Tool surface

- `--crate-type proc-macro` builds the macro host's LowIR and writes the
  interface.
- `--extern alias=INTERFACE` accepts procedural interfaces.
- `--emit-expanded-crate` prints procedural invocations with the crate, entry
  and kind beside the existing invocation and origin rows.
- `assignments.json` changes PA38's title, its mode (to
  `--emit-expanded-crate`, with `--emit-lowir` native cases) and its families
  (adding build scripts).

## Tests

Outcomes are declared before any text oracle is generated. Every input goes in
`pa38/tests/manifest.json`.

| Family | Cases | Independent oracle |
| --- | --- | --- |
| Build scripts | PA34's driver script; proc-macro2 1.0.107's script with its version probes; generated files and `rustc-cfg`/`rustc-env` directives; a failing script | Directives and outputs equal those of the rustc-built script; native programs equal |
| Host/target split | Dependency-free macro crate; course macro crate on original proc-macro2 1.0.107, quote 1.0.47 and unicode-ident 1.0.26; `use` and path-qualified calls; renamed alias; two macro crates; a feature that changes the entry list; a changed macro crate changes the target key | pinned rustc build and run of the same graph |
| Token transport | An introspection macro emits a string literal describing its input: tree kinds, delimiters, spacing, literal kind/symbol/suffix, raw idents, lifetimes, doc attributes, captures from macro_rules forwarding (None groups), `to_string()`, and span `line`/`column`/`file`/`source_text`. An echo macro round-trips every literal form, compound punctuation and nested groups unchanged | native output of the RustGM-built program equals the rustc-built one byte for byte |
| Hygiene | call-site, mixed-site and def-site locals and items seen or not seen by user code | native output; declared failures match rustc's exit status |
| Isolation | A static counter across invocations; abort; an infinite loop under the timeout; a macro that prints to stdout or stderr while `--emit-expanded-crate` output stays exact; a macro that reads an undeclared environment variable | declared outcomes; native output for the counter |
| Expansion failures | Every row of the failure table, including a panic message carried through the abort-profile hook | declared outcomes and rustc's exit status; diagnostics as text oracles |
| Scaling | Echo of 1K, 8K and 64K tokens | time and callback bounds grow linearly (coarse bounds, not exact counts) |

- **Text cases** use crate-graph providers with a new `"kind": "proc-macro"`.
  The candidate path builds the host with RustGM; the oracle path builds the
  same crate with rustc.
- **Native cases** are a PA38 consumers suite on the PA36 std profile that
  admits procedural interface externs.
- **Host executables** are built once per suite run and cached by identity.

## Phases

Phases 2 and 3 may run in parallel after phase 1. Each phase ends at a
checkpoint commit with focused evidence.

| Phase | Work | Exit | Checks |
| --- | --- | --- | --- |
| 0 Census | Under `obj/` only: RustGM compiles the std graph plus `rustc-literal-escaper`, `proc_macro` and a hand-written three-entry table and server stub; time one whole-graph host build | A list of blockers in `proc_macro` (`selfless_reify`, `restricted_std`, `f16`, …) and the cost of one host executable | None committed; the results set phase 3's scope |
| 1 Contract | `spec.md` section: host tools, interface artifact, protocol, span and hygiene mapping, failure classes, limits. PA38 handout and `assignments.json` changes; PA34 handout pointer; declared outcomes for every planned case | Reviewed contract; outcomes recorded before oracles | metadata, formatting and architecture gates |
| 2 Build scripts | F1 configuration for the std graph; `host_graph.py` builds scripts with RustGM; build-script cases | Scripts compiled by RustGM produce the rustc-built scripts' directives; the PA34 driver suite passes with RustGM-built scripts | `make test-upstream`; harness suites for the changed scripts |
| 3 Library and harness | Blockers from phase 0; `--crate-type proc-macro` table and entry generation; the server crate; the interface artifact | A RustGM-built host answers the handshake and runs an echo entry over the socket | `make fastcheck` with the PA38 selection |
| 4 Frontend | `dev/src/expand/procedural/` (interface model, codec, span table, conversion); `Body::Procedural` and dispatch; `dev/bin` process client and flags; output re-entry; failure diagnostics; host/target planner edge in `target_units.py` | Token transport, hygiene, isolation and failure text cases pass; PA7, PA8 and PA31 expansion suites unchanged | `make fastcheck`; one instruction count on the frozen core graph to show the ordinary path is unchanged |
| 5 Native and originals | Consumers suite; introspection and hygiene programs; the proc-macro2/quote macro crate; scaling cases | Native outputs equal pinned rustc; scaling bounds hold | `make test-upstream` and the consumers suite |
| 6 Release | Complete manifest; `docs/pa38-host-tools-release.md` with candidate SHA and qualification table; `assignments.json` status and evidence; unit fields; Makefile active list and report line; ROADMAP row; student export; placement audit | PA38 implemented | `make integration-check`; all active independent suites; full debug tests; handout release checks |

## What was built

- **A dedicated suite.** PA38 is a `host-tools` workload suite
  ([outcomes.json](../pa38/tests/outcomes.json),
  `scripts/grade_host_tools.py`), not crate-graph providers in a text
  manifest or a consumers suite. Expansion cases read the `OUT` constant from
  the crate expansion view and compare it with what the rustc-built program
  prints, so a transport case needs no text oracle. Native programs, scripts,
  identity and scaling are families of the same suite.
- **Host tools.** `scripts/host_tools.py` builds every host tool as one strict
  session and caches it under `obj/host-tools` by identity. Each tool's
  source tree hard-links one shared copy of the library. A macro host is two
  sessions (`scripts/proc_macro_host.py`): an interface session, then the
  host session over the same graph.
- **Tool surface.** The options are `--proc-macro-crate`,
  `--proc-macro-interface-output`, `--proc-macro-harness-output`,
  `--proc-macro-identity`, `--proc-macro-extern`, `--proc-macro-host` and
  `--proc-macro-timeout` (spec.md, "Host tools and procedural macros"), not
  `--crate-type proc-macro` and `--extern`. All three span kinds use the
  invocation's location.
- **F1 everywhere.** Each sysroot crate's features and recorded script output
  are scoped to that crate (`--source-guest-cfg`, `--source-guest-env`). The
  PA32, PA33, PA35 and PA36 consumer suites and PA37's graph use the same
  configuration, so no hand-written sysroot cfg remains.
- **Build-script probes.** A script's `RUSTC` is `scripts/script_probe.py`. It
  answers version queries and metadata-only compile probes of package files
  from the pinned rustc, and records each answer as an input.
- **Not moved.** `host_graph.py` keeps the pinned rustc: it records the
  sysroot's own scripts (F1) and qualifies PA34's host-graph executor. Moving
  every Cargo-planned graph onto RustGM-built tools is F2, PA45's gate.

Gaps found in earlier assignments, each fixed with fixtures in its owner:

| Gap | Owner |
| --- | --- |
| A glob import through an `extern crate self` alias imported nothing | PA6 |
| The three [phase 0](#phase-0-findings) blockers | PA30, PA31 |
| A `macro_rules!` forwarded through an `item` fragment, as quote defines `quote!`, had two attribute owners and failed with "source macro attribute owner changed" | PA31 (`forwarded-macro-attributes`) |

## Phase 0 findings

RustGM compiled one host graph: the std graph, `rustc-literal-escaper`, the
original `proc_macro`, a stub server, three macro entries and the table rustc's
harness generates. The linked program ran every entry through the real bridge,
including `selfless_reify`'s wrappers. Its output, and its abort-profile panic
path, equal the rustc-built program's.

| Blocker | Cause | Owner |
| --- | --- | --- |
| `#![allow(rustc::internal)]` | The capped lint check did not accept rustc's own lint tool `rustc` | PA31 |
| `type_name::<F>()` in `mem::conjure_zst`'s assertion message | The type-name printer refuses fn items, closures, fn pointers and objects (`pa31/tests/spec/type-names/refused.rs`) | PA31 |
| `extern "C" fn(BridgeConfig)` | The C aggregate classifier rejected the zero-sized `PhantomData` field of the bridge's `Closure`; SysV classification ignores zero-sized fields | PA30 |

No other blocker, waived fence or unproven body remained. Each fix lands in
its owning assignment with fixtures, as the
[full self-hosting plan](full-self-hosting-plan.md#gaps-in-earlier-assignments)
requires.

Cost: the host graph compiles in about 41 s, against 40 s for the std graph
with a small program alone. The std graph dominates, so caching each host by
identity matters more than the macro crate's own size.

## Placement with PA39

PA38 owns:

- build scripts and bang procedural macros
- the host executable, the interface artifact and the server crate
- transport of every tree form, including None groups and jointness in bang
  output
- span queries and failure handling

PA39 owns:

- attribute replacement order and derive appending
- helper attributes
- serde_derive's graph, compiled by RustGM
- the same token families retested in derive and attribute output

The placement review records this split.

## Risks

- **Compiling `proc_macro`.** Phase 0 compiled and ran it; three gaps in
  earlier assignments remain (see [Phase 0 findings](#phase-0-findings)).
- **Cost of a host build.** Each host is a whole-graph session over std until
  separate compilation exists. Phase 0 measures one, and the suite builds each
  host once per run. The acceleration plan's C1 is the lever.
- **Abort-profile panics.** The message travels through the hook, which
  requires `force_show_panics`. A macro that relies on `catch_unwind` behaves
  differently until PA40.
- **Jointness fidelity.** For parsed source, rustc reports Joint only before
  another `Punct`, or for `'` before an identifier
  (`library/proc_macro/src/lib.rs:1060-1080`). RustGM's derived spacing must
  match that; the introspection oracle checks it.
- **Invisible groups need a new parser input form.** Today a capture is one
  opaque token, and arbitrary None groups have no representation.

## Decisions needed

| # | Decision | Recommendation | Why |
| --- | --- | --- | --- |
| 1 | Student export of the server crate | Ship it as course infrastructure source that the student's compiler compiles; students write the frontend side | It is the plumbing that rustc keeps inside `rustc_expand`, tied to the unstable bridge API. The course work is transport, spans and re-entry |
| 2 | Original crates in PA38 | Yes: proc-macro2 1.0.107, quote 1.0.47 and unicode-ident 1.0.26 under a course macro crate, from the same lock as PA39's serde_derive graph | The unit exit says "genuine host macros". They exercise a real build script and the stable span API |
| 3 | PA38 mode | `--emit-expanded-crate`, plus `--emit-lowir` cases | `--emit-expanded` has no externs or recursion |

The earlier decisions on an unsafe loader and on `RUSTC_BOOTSTRAP` builds no
longer arise.

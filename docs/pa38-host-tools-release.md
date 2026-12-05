# PA38 host tools and procedural macros release

This releases the **host-tools** and **proc-host** work units and completes
PA38.

## Released contract

The grading manifest is [suite.json](../pa38/tests/suite.json) (`suite_kind:
"host-tools"`), driven by [grade_host_tools.py](../scripts/grade_host_tools.py).
[outcomes.json](../pa38/tests/outcomes.json) declared every case before
[host_tools_oracle.py](../scripts/host_tools_oracle.py) recorded the pinned
rustc's results. The candidate compiles every host tool itself: each is one
strict whole-graph session over the std graph in F1's configuration, linked
through pinned CPPGM and the host linker, and cached by identity.

- **Scripts (6):** PA34's driver script, the build scripts of original
  proc-macro2 1.0.107 and quote 1.0.47, a fixture script with generated
  files, cfg, env and warning directives, and two failing scripts. Each one's
  status, directives, generated files and compiler probes equal the
  rustc-built script's. PA34's driver suite then replays with the
  RustGM-built script.
- **Macros (4):** hosts for `introspect`, `isolation`, `hygiene` and `course`,
  which is built over original proc-macro2, quote and unicode-ident 1.0.26,
  configured by the RustGM-built scripts.
- **Expansions (33):** token transport, isolation and expansion failures in
  the crate expansion view. Each of the 18 successes defines an `OUT` equal
  to what the rustc-built program prints. Each of the 15 failures exits 1 and
  names its cause; the oracle checks its rustc status.
- **Programs (6):** native programs, including one per macro crate and a
  consumer of the fixture script's generated code, print what the rustc-built
  programs print. A procedural derive is refused, not dropped.
- **Identity and scaling:** a host's key follows its compiler, plan and
  sources only; echo of 1K, 8K and 64K tokens grows linearly.

The same F1 configuration now drives the PA32, PA33, PA35 and PA36 consumer
suites and PA37's self-hosting graph: each sysroot crate's features and
recorded build-script output are scoped to that crate, and no hand-written
sysroot cfg remains.

## Qualification

Candidate: release CLI `obj/rust/release/rustgm`, built from `dev/` tree
`2cdc4eb7763d`, SHA-256
`a5654fd175e460d8b7f0c9c36cd16340d5d65bb4876991cd08f430b2dda16c41`, with pinned
CPPGM v0.12.0 ([backend.lock.json](../backend.lock.json)). Qualified on
2026-12-04:

| Check | Result |
| --- | --- |
| PA38 suite (`--jobs 2`), every host rebuilt by the candidate | 52/52 PASS in 325.3s |
| Scripts | 6/6 and PA34's driver replay with the RustGM-built script |
| Macro hosts | 4/4 |
| Expansions | 33/33: 18 outputs equal rustc's, 15 declared failures |
| Native programs | 6/6 equal the rustc-built programs |
| Identity and scaling | PASS; echo cost grows 2.04× per 8× more tokens |
| PA37 under F1 | stage 1 passes PA1–PA24; stage 2 linked compiler byte-identical (`4f561541…3a95`); zero bring-up records; both negative controls PASS; 2103.5s |
| PA32, PA33, PA35, PA36 under F1 | 18/18 + 2 lints, 12/12, 4/4, 14/14, each reproducible |
| `make integration-check` | 50/50 parts: private unit binary, harness suites, Clippy and the active text suites |
| Independent suites | `check_native.py` for released units and PA11–PA34; `check_syntax.py` for released units and PA3–PA34; `check_literals.py`: 54/54 PASS |
| `make -C pa38 test` and `make test-upstream` | 52/52; 140 pinned upstream fixtures verified |

## Gaps fixed in earlier assignments

Each fix landed in its owner with fixtures, and that assignment's suite passed
again:

| Gap | Owner |
| --- | --- |
| A glob import through an `extern crate self` alias imported nothing | PA6 |
| SysV classification rejected the zero-sized field of the bridge's closure | PA30 |
| Capped dependencies could not name rustc's own lint tools | PA31 |
| `type_name` refused callables | PA31 |
| A `macro_rules!` forwarded through an `item` fragment, as quote defines `quote!`, had two attribute owners | PA31 |

## Carried

- Derive and attribute application, helper attributes and serde_derive's
  graph are PA39's.
- `host_graph.py` still records the sysroot's own scripts with the pinned
  toolchain (F1) and qualifies PA34's host-graph executor with it. Running
  every Cargo-planned graph's tools through RustGM is F2, PA45's gate.
- [PA40](pa40-unwind.md) added unwind-profile hosts. The original bridge returns
  the panic message after unwinding. The abort profile reports through the hook.

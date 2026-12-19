# PA39 derive and attribute macros release

This releases the **proc-derive** work unit and completes PA39.

## Released contract

The grading manifest is [suite.json](../pa39/tests/suite.json) (`suite_kind:
"host-tools"`), driven by [grade_host_tools.py](../scripts/grade_host_tools.py)
with `--stage pa39`. [outcomes.json](../pa39/tests/outcomes.json) declared
every case before [host_tools_oracle.py](../scripts/host_tools_oracle.py)
recorded the pinned rustc's results. As in PA38, the candidate compiles every
host tool itself, each one a strict whole-graph session over the std graph,
cached by identity.

- **Scripts (4):** the build scripts of original proc-macro2 1.0.107, quote
  1.0.47, serde_core 1.0.229 and serde 1.0.229. Each one's status, directives
  and compiler probes equal the rustc-built script's.
- **Macros (3):** the `probe` fixture host, with a derive, its helper and four
  attribute macros, and original serde_derive 1.0.229. serde_derive is built
  over original syn 3.0.7, quote, proc-macro2 and unicode-ident 1.0.26, all
  compiled by the candidate. The `herald` fixture host (added 2026-12-19)
  uses `probe`'s entries through `relay` in its own crate, so its graph
  session expands with `probe`'s host.
- **Expansions (10):** attribute order, arguments, configuration,
  delimiter-none groups and `herald`'s output in the crate expansion view.
  Each of the 5 successes
  defines constants equal to what the rustc-built program prints. Each of the
  5 failures exits 1 and names its cause, and the oracle checks its rustc
  status.
- **Programs (3):** native programs print what the rustc-built programs print.
  These cover derive output, nested expansion and helper scope, plus serde's
  round trips through the real `Serialize` and `Deserialize` derives.

## Qualification

Candidate: release CLI `obj/rust/release/rustgm`, built from `dev/` tree
`ad61333fb1f8`, SHA-256
`b7fd6078599f1bb88f8d5ea7c4cd65b96064852214d9c3ab0f48749aeba8634a`, with pinned
CPPGM v0.12.0 ([backend.lock.json](../backend.lock.json)). Qualified on
2026-12-05:

| Check | Result |
| --- | --- |
| PA39 suite, every host rebuilt by the candidate | 18/18 PASS in 181.1s: 4 scripts, 2 macro hosts, 9 expansions, 3 native programs |
| PA38 suite | 49/49 PASS in 303.8s |
| PA32, PA33, PA35, PA36 consumers | 18/18 + 2 lints, 12/12, 4/4, 14/14 |
| PA37 (`make inception`) | stage 1 passes PA1–PA24; stage 2 frontend outputs and linked compiler byte-identical (`139ff7c0…aa3e`); zero bring-up records; both negative controls PASS; 2112.6s |
| `make integration-check` | 50/50 parts: the build, three gates, the private unit binary (3268 passed), 13 harness suite groups and the PA1–PA31 and PA34 course text |
| Independent suites | `check_native.py` for PA11–PA34: 7824 checks, 3973 executable comparisons; `check_syntax.py` for PA3–PA34: 11476 checks; `check_literals.py`: 69 value/bit comparisons and 58 expression outcomes; `check_layouts.py`: 12 cases; `check_rustc.py`: 22 checks |
| `make test-upstream` | 140 pinned upstream fixtures and 126 Reference files verified |

PA38's suite has 49 cases, not the 52 of its release. Its three
placeholders that expected derive and attribute macros to be refused
(`attribute`, `derive` and `derive-pending`) are gone, because PA39
implements those macros.

## Gaps fixed in earlier assignments

Compiling the original serde graph and its consumers exposed these gaps. Each
fix landed in its owner with fixtures, and that assignment's suite passed
again:

| Gap | Owner |
| --- | --- |
| A match's arm list refused inner attributes such as `#![cfg_attr(...)]` | PA5 |
| A qualified path could not begin the operand of `return`, `break` or a range end | PA5 |
| Emptiness made a match arm unreachable when the input was not itself directly empty, unlike rustc's lint | PA13 |
| A `&'a self` method reached through a shorter autoref fixed `'a` to the caller's lifetime | PA19 |
| A receiver taken by value or shared reference fixed the impl's lifetimes instead of subtyping into a fresh instance; under `&mut self` Self stays exactly the receiver's referent | PA19 |
| An associated equality whose subject held inference variables waited instead of inferring through the sole matching header | PA20 |
| Two pending applications of one associated item to identical inputs were not one type, and a region-mapped copy of a projection lacked its own normal form | PA20 |
| An impl header whose trait argument projects through an impl lifetime did not apply to its own trait reference | PA20 |
| A virtual call took the method item's binder-level signature instead of its opened one | PA23 |
| A vtable's concrete type was not normalized under its erased lifetimes before its drop glue | PA23 |
| A trait object lacked the bounds of its principal's supertrait bindings, in a shape reduced from syn's `punctuated::Iter` | PA23 |
| A selected impl's quantified condition was attached flat to a body projection's proof | PA24 |
| A generic wrapped trait object, as syn's `Box::new(NoDrop::new(value))`, could not be boxed or its unsized tail dropped | PA31 |
| `UnsafeCell` was covariant in what it stores | PA31 |
| A trait-object equation resumed through a user `Deref` lost the object's binder | PA31 |
| A callee's layout of a type borrowing from its caller named the caller's lifetimes | PA31 |
| Const evaluation compared a body's call record with the callee's item signature by identity, so an instance naming a caller lifetime failed, as `const N: usize = WORDS.len()` over `&[&str]` does. PA37's stage-1 graph failed this way | PA32 |
| The demand budget's 2 GiB byte cap, counted in the running compiler's own layouts, left no room for a RustGM-built stage 1, which pays about 1.6 times rustc's layouts on RustGM's own graph | PA37 |
| Host libraries and macro crates lacked Cargo's package environment | PA38 |
| `#[deprecated = "note"]` was refused | PA41 |

PA31's transport client also loses an `unreachable_patterns` warning that
rustc never reported.

## Carried

- A course crate derives only `Copy`, `Clone`, `PartialEq` and `Eq`. Other
  derives need the original library `derive` over the std graph.
- An integer element still open under projected iterator adapters: calling
  `next` on a course `Copied<Flatten<..>>` chain fails with "associated type
  projection requires normalization", and passing the chain to an
  `Iter<Item = u8>` bound fails with "incompatible types", where rustc infers
  the element. RustGM had both gaps before PA39's changes, and neither the
  serde graph nor the consumer suites reach them. The new PA20
  `projected-subject` case fixes its element before either use. PA20 fixed
  both after this release; its `member-inference` fixtures cover them.
- Pinned CPPGM v0.12.0 at `-O1`, which links PA37's stages, miscompiles an
  `f32` constant passed to a function that stores it to a 4-byte slot and
  reloads it as an integer. The reload reads the low 32 bits of the
  constant's `f64` encoding, so `1.0_f32.to_bits()` is 0. The same store and
  reload within one function, a run-time value and the `f64` pair are
  correct, and `-O0` is correct throughout. A stage-1 compiler therefore
  emits 0.0 for the `1.0` of its `powi::<f32>` shim, and PA36's `float-math`
  prints differently when stage 1 compiles it. PA37's own checks do not reach
  it. The defect is the backend's. CPPGM v0.13.1 fixes it and was pinned
  after this release.
- `host_graph.py` still records the sysroot's own scripts with the pinned
  toolchain (F1). Running every Cargo-planned graph's tools through RustGM is
  F2, PA45's gate.

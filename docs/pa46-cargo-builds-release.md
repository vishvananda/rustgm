# PA46 Cargo builds

PA46 releases the [Cargo builds](../pa46/README.md) work unit for
`x86_64-unknown-linux-gnu`. Set `RUSTC` to the installed RustGM compiler.
Cargo chooses the units and invokes RustGM for each one. RustGM compiles
the original Rust libraries, build scripts, procedural macros, test harnesses
and application crates. The host supplies the linker and C runtime.

## What the grader checks

Run `make test-pa46 PA46_ARGS=--fresh-oracle`. The [grading manifest](../pa46/tests/suite.json)
selects the [Cargo grader](../scripts/grade_cargo.py). It first checks the
pinned Rust 1.98.0 toolchain against the [declared outcomes](../pa46/tests/outcomes.json).
It then compares each result with RustGM in a separate directory.

| Family | Cases | What to look for |
| --- | ---: | --- |
| Options | 66 | Cargo probes, target configuration, output names, argument files, standard input and option diagnostics |
| Direct | 42 | Compiled libraries and sysroots, cross-crate inlining, native exports, panic and overflow settings, test harnesses, and ordinary programs |
| Diagnostics | 13 | Human, short and JSON output with the primary file and applicable error code |
| Workspaces | 5 | Offline builds, renamed dependencies, features, generated sources, C linkage, procedural macros and tests |
| Real graphs | 1 | Original vendored serde and serde_json dependencies with five build scripts and a derived deserializer |
| Rebuilds | 2 | A clean second build and selective rebuilding after a source edit |
| Failures | 3 | The failing Cargo unit or test, its diagnostic or test report, and exit status 101 |

The 132 cases exercise separate compilation. An installed sysroot provides
checked metadata and native objects for unwind and abort builds. Macro
hosts reuse the compiler's installed bridge server. The
[mixed workspace](../pa46/tests/workspaces/mixed/Cargo.toml) checks the
macro and caller profiles with library and server sources absent. Libraries
preserve crate identity, defining editions and templates. Each Cargo unit
uses its own optimization level. The final link reuses native objects and
links common providers once. The [diamond](../pa46/tests/README.md#families),
stale metadata and mismatched archive cases check this boundary. The
[inline reader](../pa46/tests/direct/compiled/reader.rs) checks that the
client can eliminate an unreachable foreign call while the provider
still supplies a method address for a function pointer and a vtable. The
[accessor example](../pa46/tests/direct/compiled/accessor.rs) also checks
small methods without inline hints, a derived `Clone` and function
pointers re-exported in constants and statics. The
[integration workspace](../pa46/tests/workspaces/tested/calc/Cargo.toml)
also checks a development dependency on the package itself. Repeating one
provider under one alias is valid. Naming two providers under that alias
must give an error when the program uses the name.

The [option census](../pa46/tests/README.md#option-census) lists the
supported options and differences. Twelve option cases require a diagnostic
naming an unsupported option. The hosted standard library omits the
`backtrace` feature. The grader accounts for the missing panic note.
Stable Rust rejects `--test -C panic=abort`. Cargo acceptance covers
library, binary and integration tests. Documentation tests require rustdoc.

## Reproducing real crate failures

Run `make -C pa46 test-regressions` to compare the
[hosted examples](../pa46/hosted/regressions.json) with pinned Rust.
Each example lives in the assignment that owns its language features.
The separate Cargo suite checks interactions that depend on the driver or
on how libraries are packaged.

The 848 hosted examples include a [PA26 pair](../pa26/tests/spec/hosted-box-slot-valid/main.rs)
that replaces one of two boxes while the first box's contents are borrowed.
Replacing the second box is legal. [Replacing the first](../pa26/tests/spec/hosted-box-slot-reject/main.rs)
would invalidate a later read. Other examples check [permission to call
function traits explicitly](../pa31/tests/spec/hosted-call-trait-valid/main.rs)
and [a lending async closure](../pa44/tests/spec/hosted-lending-capture-input/main.rs)
whose first poll needs both a capture and an argument.

## Qualification

The Cargo suite requires all 132 outcomes to match fresh Rust 1.98.0
results. Run it again with the packaged reference from a clean student
export. With the installed standard library, 527 hosted examples must
run successfully and 321 must be rejected as declared.

Use the [pinned backend](../backend.lock.json) and a release build for
both suites. The Cargo suite regenerates its independent results with the
pinned toolchain when passed `--fresh-oracle`. The hosted suite checks each
expected success or rejection before comparing diagnostics or running a
program. See [the export guide](student-export.md) for the packaged
reference binary and the student repository.

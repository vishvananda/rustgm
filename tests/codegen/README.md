# Native compiler performance checks

Use `make perf-codegen` to compare a prebuilt RustGM with the pinned rustc.
It builds one small Rust library and six clients. It needs Linux x86-64,
hardware instruction counters, the pinned Rust toolchain, GCC and GNU
`size`. Inputs, linker arguments, raw measurements and the summary stay
in `obj/codegen-bench/<run>/`. This is a maintainer tool. When the shared
controller is configured, the command queues for an exclusive measurement slot.

## Iterating

The default candidate is `obj/toolchain/bin/rustgm`. To prepare it from a
release build once, run `make toolchain TOOLCHAIN_ARGS='--compiler obj/rust/release/rustgm'`.
Keep the old installation intact when comparing two RustGM versions.

```sh
make perf-codegen
make perf-codegen CODEGEN_ARGS='--case scan --case control --run-only'
make perf-codegen CODEGEN_ARGS='--baseline obj/old/bin/rustgm --candidate obj/new/bin/rustgm'
make perf-codegen CODEGEN_ARGS='--level 0 --case lookup'
make perf-codegen CODEGEN_ARGS='--level 0 --case minimal --also-metadata'
make perf-codegen CODEGEN_ARGS='--case minimal --case active'
make perf-codegen CODEGEN_ARGS='--case lowering-vectors --case lowering-tree --case control'
make perf-codegen CODEGEN_ARGS='--case table --rows 1024'
make perf-codegen CODEGEN_ARGS='--case active --run-only --assembly'
make perf-codegen CODEGEN_ARGS='--case journal --case journal-call --run-only --assembly'
```

For a change confined to the compiler, pass `--candidate PATH --sysroot DIR`
to use a compatible installation without rebuilding its libraries. The
matching option for the baseline is `--baseline-sysroot DIR`. A fixed sysroot
is useful for isolating a client-side change. Rebuild the libraries when
the change affects their code, metadata or ABI, and use matching release
builds for comparisons of compiler cost.

For a quick check of generated code after fastcheck rebuilds the CLI,
use a compatible fixed sysroot and omit compile comparisons.

```sh
make perf-codegen CODEGEN_ARGS='--baseline obj/toolchain/bin/rustgm --candidate obj/rust/dev-fast/rustgm --sysroot obj/toolchain --run-only --case scan'
```

## What the cases measure

| Case | Code exercised |
|---|---|
| `minimal` | Import a record and print one field to expose fixed compiler and linking costs |
| `control` | A scalar recurrence with no calls or memory barriers inside the loop |
| `scan` | A separately compiled byte reader returning `Result<Option<u8>, Box<usize>>` |
| `empty`, `rows` | Cloning and consuming vectors of empty or four-word rows |
| `tree` | Cloning, walking and dropping a B-tree of records with strings, vectors and optional keys |
| `lookup` | Indexing through unannotated accessors from another crate |
| `active` | Calling through two queue accessors and reading two fields of each selected entry |
| `snapshot` | Derived clone of large copyable entries, nested queues and a field with a manual clone |
| `hash` | Hashing the fields of the same entries without copying the position |
| `undo` | Saving a boxed record, matching the change and restoring the original value |
| `journal`, `journal-call` | Copying a record before a generic update, saving it on change and rolling back, with the observation barrier in the caller or a separate function |
| `table` | Lowering imported defaults into distinct static initializers with sparse nonempty overrides |

The [lowering program](lowering.rs) from v1opus uses one executable for
seven workloads. The runner checks both the case name and the hexadecimal
checksum against the pinned rustc run.

| Case | Work |
| --- | --- |
| `lowering-lookup`, `lowering-insert` | Hash table probes and growth |
| `lowering-contains`, `lowering-words` | Searching formatted lines and scanning identifiers |
| `lowering-tree` | Following indices and evaluating nodes in an arena |
| `lowering-vectors` | Growing and transforming vectors |
| `lowering-library` | Ordered maps, boxed strings and formatting |

Choose cases by the compiler path under investigation. The `minimal`,
`table`, `journal` and `journal-call` cases each have their own executable.
The remaining cases in the first table share `bench`. Selecting one of those
shortens execution and retains the same compiler input. Compare `table` at 64
and 1,024 rows to see how much compiler work, static data, symbol space and
relocation space each row adds. Its short execution checks the table contents.

For a change to cross-crate inlining, run `lookup` and `active` together.
The first isolates the accessor while the second includes a queue traversal.
A win in one can disappear in the other. Pair `snapshot` with `hash` to
distinguish bulk copies from field access. Compare `empty` with `rows`
to separate empty-vector handling from allocation and copying. Keep
`control` in a focused run to catch unrelated changes in scalar code.

Use both journal cases after changes to inlining, cleanup edges or stack
slot sharing. Each compiles the same source and checks the restored state.
`journal-call` adds a non-inlined wrapper around `black_box`. Both observe
the updated record before restoring it. If only `journal` slows down,
inspect the caller for new full-record copies after inlining. The simpler
`undo` case boxes the old value immediately and can miss these copies.

Use `--assembly` to inspect the exact linked programs after timing. This
requires GNU `objdump`. For example, the `active` command above writes
`base-bench.asm.gz` and `candidate-bench.asm.gz` beside `summary.json`.
Open the listings with `zless`. Check for surviving calls, checks and copies
inside the hot loop. The compiler may fold a helper into the caller.

## Reading a result

The first two columns compare **millions of retired user instructions**. The runner
measures two identical baseline samples, then base, candidate, candidate
and base. The change uses just those last four samples. A/A is the
relative difference of the two controls. Pair spread is the larger relative
difference within either measured pair. Repeat differences close to either
spread before attributing them to the compiler. The last two columns give
the paired mean elapsed times in milliseconds. They can vary with load.
In particular, one repeated string instruction can copy many bytes. Use
the elapsed times to check how a change in copy instructions affects speed.

Compilation includes child processes. With `--also-metadata`, the `.meta`
rows measure separate `--emit=metadata` commands with the same dependencies.
These commands skip the executable link. RustGM can still instantiate and
lower bodies, so the difference between these rows and the native rows
does not isolate the optimizer. The library row has no executable
link. Client rows include linking with the same C driver and pinned
`rust-lld`, one linker thread and section collection. Both compilers use
edition 2024, one codegen unit, unwinding, the same optimization level (default 3), and
disabled debug assertions and overflow checks. File, machine code and
dynamic relocation sizes are in bytes. The JSON includes the complete
section table, counters, wall times and peak resident sizes.
`--run-only` builds each input once, then measures repeated executions.
When comparing two RustGM builds, the runner separately builds and runs
the pinned rustc oracle. A failed command, unexpected diagnostic, changed
input, nondeterministic build or different checksum fails the comparison.

Use the individual rows to identify regressions. There is no combined
score. The mix of operations, procedural macros, project graph, and
contention between compilation jobs differ across applications. Check
promising changes on the affected real workload at a milestone.

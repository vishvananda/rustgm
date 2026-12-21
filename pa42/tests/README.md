# PA42 fixture ownership

The [timestamp intrinsic](spec/hosted-timestamp-pair/main.rs)
produces a 64-bit counter and a separate 32-bit auxiliary value.
Preserve both outputs when the wrapper is called through a function
pointer. Each register writes its own field before the pair is passed
back to the caller.

The [whole suite](manifest.json) combines the [released components](../MAINTAINER.md#released-components)
with the target-closure cases. The components retain their own manifests and generated references.

Required families: asm constraints; target features; unsupported capability rejection.

Follow the [owning brief](../README.md) and
[library bootstrap plan](../../docs/library-bootstrap-roadmap.md).
Declare independent outcomes before creating text references. Register every
input in a nonempty `manifest.json` when the stage is ready for activation;
no undiscovered fixtures or empty-suite success. Preserve upstream checksums,
configuration/build provenance and linked native output evidence. Record each
component's inputs in its manifest under `units/`.

The authored SIMD native copy inputs in `spec/source-simd/` include the complete
provider `native-family-corrected.rs`, its byte-identical provider prefix plus
explicit entry in `native-family-probe.rs`, the unchanged C observer, and
`observer-bridge.c`/`observer-entry.c`. They are checkpoint inputs, not an active
grading suite. Their predeclared output, independent Rust observation, exact
entry adaptation and remaining library-mode rejection are recorded in
[source-simd-layout-checkpoint.md](../../docs/source-simd-layout-checkpoint.md).

The [target-closure manifest](units/target-closure.json) checks
elementwise SIMD add, subtract, multiply, comparisons and shuffles. The fixture retains
the original [core declarations](upstream/rust/simd_intrinsics.rs#L67) and
[stdarch SSE bodies](upstream/rust/sse.rs#L30). The C observer checks wrapping
integer lanes, floating-point results, constant values and 256-bit storage
passed by address. The shuffle uses the original stdarch macro and
`_mm_unpackhi_ps` body. Native observers check NaN payloads, signed zero and
lane order. A constant call checks the same shuffle inside evaluation.
The original [SSE2 extraction body](upstream/rust/sse2.rs#L2567) and
[lane macros](upstream/rust/core_arch_macros.rs#L182) check immediate
extraction and insertion. A C caller checks exact floating-point bit patterns
and all four positions of dynamic integer extraction and insertion. A constant
call replaces a named lane and reads the resulting word using a dynamic index.
The original [stdarch minimum and maximum helpers](upstream/rust/stdarch_simd.rs#L5)
exercise `simd_select` with masks produced by signed comparisons. The C
observer checks the selected bits of NaNs, signed zero and infinity with
32-bit and byte masks. Constant evaluation also selects integer lanes.
The packed-mask cases check a signed native mask, a two-byte mask over ten
lanes, and constant selection with an integer mask and a byte array. The
observer checks that the high padding bits leave the selected lanes unchanged.
The original [SSE XOR function](upstream/rust/sse.rs#L319) checks native
floating-point bit patterns, including a NaN payload and signed zero. The
observer also reads a constant integer XOR and checks `simd_reduce_any` and
`simd_reduce_all` on byte and word masks. The fixture evaluates both mask
reductions in constants.
The same ten-lane mask packs to a native `u16`, a constant `u32`, and a
constant byte array. The C observer checks lane order and zero padding in
all three results. SIMD negation covers signed wraparound, signed zero,
infinity, subnormals and NaN sign and payload. Constant calls check the
signed minimum and exact double-precision result bits.
Floating splats preserve NaN payloads and signed zero across all lanes.
Floating absolute value clears only the sign bit. Both operations also
run in constant evaluation.

`spec/asm-transport/` holds B2 slice A's module-body packet: a provider
whose first 69 lines are `spec/asm-native/native.rs` before `#[repr(simd)]`,
byte for byte, two accepted clients and two opponents.
`asm-transport-outcomes.json` lists every input with its sha256 and froze
their outcomes, the generated export controls and the forged rows before any
run. The comment fence's amendments, declared at 2026-11-09T08:12:41Z, are
recorded beside them. They are checkpoint inputs, not an active grading
suite. The evidence is in
[asm-transport.md](../../docs/parallel/asm-transport.md).

`spec/simd-transport/` holds B2 slice S's module-body packet: a provider
whose first 73 lines are `spec/asm-native/native.rs` through `__m128`'s
Clone and Copy impls, byte for byte, one accepted client and one opponent.
`simd-transport-outcomes.json` lists every input with its sha256 and froze
their outcomes, the generated export controls and the forged rows before any
run. Its one client amendment is recorded beside the outcome it changes.
They are checkpoint inputs, not an active grading suite. The evidence is in
[simd-header-rows.md](../../docs/parallel/simd-header-rows.md).

`spec/target-feature-transport/` holds B2 slice F's module-body packet: a
provider whose first 73 lines are `spec/asm-native/native.rs` through
`__m128`'s Clone and Copy impls, byte for byte, seven ordinary clients, and
the stream witness's provider and client. `target-feature-transport-outcomes.json`
lists every input with its sha256 and froze their outcomes, the generated
export controls, the local twins and the forged rows before any run. Its
six amendments are recorded beside the outcomes they change; the second
withdrew the declared inherent method and its client, the fifth rebuilt
the stream witness's client with a scalar C surface, and the sixth, from
pa29's associated-unsafe item, returns `inherent.rs` as the client of the
now-exported `export_controls.inherent`. They are checkpoint
inputs, not an active grading suite. The evidence is in
[target-feature-rows.md](../../docs/parallel/target-feature-rows.md).

`spec/source-integer-assembly/outcomes.json` declares the v14 flags extension:
original pinned x86-64 flags functions, 64-bit register inputs and output
snapshots, AT&T templates and `nomem`. Fresh native clients check inout, lateout,
aliased output ordering and output through a reference; v13 and unsafe controls
retain their declared refusals. Run `scripts/check_source_artifact_clients.py`
with `--case source-integer-assembly`.
The separate flags observer executes the original `pushfq` and `popfq`
templates with the pinned CPPGM encoder and checks the actual instructions.

`spec/source-fixed-registers/outcomes.json` declares v14 CPUID transport and
native execution: 32-bit general outputs, exact fixed GPR aliases and the `r`
view. The original active body tail is byte-preserved; independent C queries
check all fields, a 64-bit RBX canary, signed inlateout and an ordinary control.
Run `check_source_artifact_clients.py --case source-fixed-registers`.

The fixed-register fixture also retains the original `_mm_stream_si32` and its
32-bit `e` register view. Five native integer inouts check zero extension after a 32-bit register write.
The original `movnti` runtime checks all four writes, their adjacent sentinels,
and the emitted instruction.
The same native client checks discarded writes in a fixed register and in a
general register carrying a pointer. Both original input values survive. The
v14 artifact preserves the write effect, and the v13 producer rejects both
fixtures.
Untyped output-only writes also take part in register allocation and overlap
checks. The v14 client checks fixed GPR and generic writes and an explicit
input sharing a register with a late discarded write.
The alias controls check fixed byte and word updates, an XMM operand sharing
its register number with a GPR, a fixed XMM discard, and a generic XMM scalar.
The view controls check the `reg_abcd` high byte, general register word and
low-byte writes, and explicit XMM, YMM and ZMM template views. The AVX-512
client qualifies through object generation.
The label controls check two taken exits, ordinary fallthrough, a
`noreturn` invocation that exits through its labels, and a typed output
available on both a label and the fallthrough path.
The comment control runs both C-style comment forms through the v14 client
and checks the resulting arithmetic against pinned Rust.
The v14 client also executes a raw template with literal braces and exits
through a `noreturn` system call after flushing the observer's output.
A const-generic operand crosses the same artifact and becomes the observed
native immediate in the fresh client.
The C observer also compares a transported `sym` function address with the
provider symbol and checks a load through a transported immutable-static `sym`.
The ABI-clobber templates overwrite a caller register under each of the SysV64
and Win64 contracts, produce a checked explicit output, and return the original
live value through the artifact client.

`spec/source-unwinding-assembly/outcomes.json` declares a generic provider
with an assembly call that may unwind. Its fresh v14 client executes normal
and exceptional exits with CPPGM. A C++ observer sees the memory write on
both paths, the output on normal return, and the original exception payload
on the exceptional path. The client also calls an imported `extern "C-unwind"`
function pointer on both paths. A separate consumer rejects its assignment to
an `extern "C"` pointer. Pinned Rust checks the same provider and consumers.
Run `check_source_artifact_clients.py --case source-unwinding-assembly`.

`spec/source-protected-assembly/outcomes.json` adds a live Rust destructor
to the generic assembly body. The C++ observer sees one cleanup on normal
return and one during unwind. It also checks the memory write, unchanged
exceptional output and original payload. Pinned Rust uses the same guarded
function with the original standard library.
Run `check_source_artifact_clients.py --case source-protected-assembly`.

`spec/source-memory-assembly/outcomes.json` declares pure and readonly source
assembly, full 128-bit output snapshots, aliased stores and memory dependencies.
Run `check_source_artifact_clients.py --case source-memory-assembly` to check
the original SSE4.1 `movntdqa` instruction and its 128-bit runtime result.

`spec/source-wide-registers/outcomes.json` declares actual 128/256/512-bit
payloads independently of YMM/ZMM views. Original AVX stores and narrow YMM
controls execute on AVX2. The original 256-bit `vmovntdqa` load also executes
on AVX2. The 512-bit store and load qualify through object generation on this
host, including the ZMM form of `vmovntdqa`.
The same suite checks the original `_mm_mask_load_ss` through a fresh client
and an AVX-512F object. Its `u8` mask retains its source type and uses a
16-bit backend transfer.

`spec/source-byte-registers/outcomes.json` covers the eight original x86
bit-test functions. A fresh client observes the carry bit through a one-byte
output, with signed offsets across words. The observer checks both read-only
and modifying forms and the surrounding guard bytes. Run
`check_source_artifact_clients.py --case source-byte-registers`.

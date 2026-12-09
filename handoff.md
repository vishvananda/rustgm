# RustGM handoff · 2026-12-09

## Where things stand

PA42's SIMD ABI, target-feature and core assembly components landed on
`origin/main` in `cf62dbabd`. The previous
handoff, with the November lane history, is
`git show 899260d90:handoff.md`.

- **PA1–PA39 are implemented.** PA1–PA13 and PA15–PA20 are recorded as
  `implemented-draft`; every other assignment through PA39 is `implemented`.
  PA25–PA30 were closed at finite contracts, and PA45 carries what they
  deferred.
- **Self-hosting (PA37).** RustGM builds itself from original core, alloc, std
  and its registry dependencies as one strict whole-graph session per stage.
  Stage 1 passes PA1–PA24, and the two self-hosted stages match byte for byte at `-O3`.
- **Host tools (PA38).** RustGM compiles and runs build scripts, and it builds
  procedural-macro hosts over the original `proc_macro`. Each host is one
  whole-graph session over the std graph, cached by identity.
- **Derive and attribute macros (PA39).** RustGM compiles the original
  serde_derive graph: syn, quote, proc-macro2 and unicode-ident. It applies
  derive and attribute macros, and native serde round trips match rustc. The
  release record is [docs/pa39-derive-macros-release.md](docs/pa39-derive-macros-release.md).
  After the release, PA20 fixed the two inference gaps that record carried:
  an integer element still open under `Copied`/`Flatten` adapters is now
  inferred through `Copied`'s premise
  (`pa20/tests/spec/projections/member-inference/`).
- **Panic and unwinding (PA40).** The unwind profile compiles original
  `panic_unwind` and binds Rust's personality in the native object. Cleanup
  follows the checked exceptional paths for scopes, calls and compiler guards.
  Procedural-macro hosts use the recorded unwind graph. The
  [PA40 contract](docs/pa40-unwind.md) links the fixtures and hosted configuration.
- **Editions and attributes (PA41).** The grade suite covers legacy syntax,
  retained attributes, scoped lints and custom diagnostics. A hosted graph
  compiles guests from all four editions over original std and checks array
  dispatch, macro origins, capture and destruction behavior. See the
  [PA41 handout](pa41/README.md).
- **PA42 and PA43 are implemented.** [PA42](pa42/README.md) includes 76
  course cases and grades target instructions, inline assembly and ABI
  boundaries. [PA43](pa43/README.md) includes 22 course cases and grades
  generated async, iterator and coroutine execution. The five earlier
  prerequisite units shipped with them in PA26, PA27, PA28, PA30 and PA31.
- **PA44 is implemented.** [PA44](pa44/README.md) covers borrowed and pinned
  suspension state, cancellation, async closures and source `AsyncDrop`.
  The [release contract](docs/pa44-async-ownership-release.md) names the native
  controls and separate source transport. The configured
  [student export](https://github.com/vishvananda/rustgm-assignments)
  targets PA44.
- **PA45 remains planned.** It owns complete self-hosting and the remaining
  frontend acceptance work under the
  [full self-hosting plan](docs/full-self-hosting-plan.md).
- **Backend.** CPPGM v0.13.5 is pinned in `backend.lock.json`. It supports
  wide SysV vector arguments and results, inline assembly that unwinds,
  and explicit x87, MMX and tile clobbers. The pin moves only when the user asks.

## Remaining work through PA45

The plan's order applies: the F-gates first, then PA40–PA44 as demanded,
then PA45. Each line says where the work stands and the next step.

### PA45's self-hosting gate (unit `complete-self-hosting`, missing)

| Gate | State | Next |
| --- | --- | --- |
| F1 real configuration | Done for the PA32–PA36 consumers, PA37 and the PA38/PA39 host graphs (3d4fee78c). The seed and both stages use the declared `panic = "abort"` profile | `scripts/host_graph.py` still records the sysroot's own build-script outputs with the pinned toolchain. That is allowed as recorded configuration, but confirm that no hand-written sysroot cfg remains (`pa37/configuration.json`) |
| F2 host tools | PA38 and PA39 compile every build script and macro crate in their own suites with RustGM | PA34's host-graph executor is still qualified with the pinned toolchain (`docs/pa38-host-tools-release.md`, Carried). Run every Cargo-planned graph's tools through RustGM so that no rustc compiles anything after stage 0 |
| F3 every RustGM package | Not started | Stage 1 builds `dev/backend-bridge`: its build script, the C FFI and the pinned CPPGM library through `cc`. The self-built in-process compiler must pass PA1–PA24. All five backend profiles pass on v0.13.4 |
| F4 complete toolchain | PA37's ladder stops at PA24. On v0.13.1 the stage-1 compiler also passes PA36's 14 consumers, `float-math` included | Run every active suite through the PA37 stage 1: text, consumers, build-driver, host tools, native and self-hosting. Stage 1 must also build the PA35 and PA39 graphs. The default `make inception` ladder then becomes every active suite |

### Separate compilation (decision 4)

The declaration export census now runs on the pinned alloc and std graphs
through `scripts/check_export_census.py --hosted`. The alloc graph checked
133,157 declarations and found three language-role refusals. The std graph
checked 169,408 declarations and found 50 refusals, including 29 static storage
rows, and a deprecation preflight failure. The assembly census applies the
v14 admission checks to checked templates. Its PA42 control admits all 35
instructions, including the unwinding template. Version thirteen still
refuses that template. Ordinary body and
instance transport still need a census. Each host tool and stage uses one
whole-graph session. Consumer instance names
(`{providerSymbol}.i{index}`, `dev/src/lower/linkage.rs`) can collide with a
provider's own instances, and no test checks that.

### PA42 Target features and assembly

PA42's published contract is in the [maintainer handout](pa42/MAINTAINER.md).

The PA27 raw-validity work now checks which bytes a shared borrow can write
through the original `UnsafeCell` declaration. The PA28 hosted control also
executes the original counted copy, byte fill and pointer offset intrinsics
in constant evaluation. [PA27 controls](pa27/tests/hosted-interior-writes.json)
and [PA28 transfer control](pa28/tests/hosted-interior-transfers.json).

Runtime null-pointer argument diagnostics now follow the actual pointer and
slice declaration identities, immutable aliases and casts. The
[PA27 compile-only matrix](pa27/tests/runtime-null-arguments.json) checks
the source call families, zero-sized pointee exceptions and lint policy.
The remaining finite raw-validity cases are in the released PA27 unit.

The [hosted indexed-memory controls](pa42/tests/hosted-indexed-memory.json)
cover all 48 pinned stdarch AVX-512 masked gather and scatter declarations.
The original wrappers preserve signed offsets, all four address scales,
masked lanes, exact floating payloads and untouched memory. The native run
matches pinned Rust and object inspection confirms the XMM, YMM and ZMM forms.

The masked compression, expansion, and integer narrowing fixtures exercise
original stdarch through native AVX-512 at 128, 256, and 512 bits. They verify
passthrough bits, saturation, narrow-result padding, and the exact memory
footprint of masked stores. The PA28 accessor fixture additionally covers
scalar and slice storage for the selected atomic integers, Boolean, and
pointer types. The raw-pointer capture correction belongs to PA27's released
`unsafe-places` component.
[Compaction](https://github.com/vishvananda/rustgm/blob/pa42-target-closure/pa42/tests/hosted-masked-compaction.json),
[narrowing](https://github.com/vishvananda/rustgm/blob/pa42-target-closure/pa42/tests/hosted-masked-narrowing.json),
[atomic accessors](https://github.com/vishvananda/rustgm/blob/pa42-target-closure/pa28/tests/hosted-atomic-accessors.json).
The branch also transports private weak data and callback storage through a
provider-owned allocation. A fresh consumer observes both defined and absent
native symbols. [PA30 weak static fixture](https://github.com/vishvananda/rustgm/blob/pa42-target-closure/pa30/tests/spec/source-weak-static-storage/outcomes.json)

- `simd-abi` is released for Linux x86-64 with [19 course cases](pa42/tests/units/simd-abi.json).
  The native observer checks three 128-bit lane families through C, with a
  separate Rust-indirect call for four single-precision lanes.
  The original std graph also evaluates the archived ordinary, packed,
  explicitly aligned and generic scalar SIMD layout queries. The executable
  agrees with pinned Rust on all 12 size and alignment observations.
- `target-features` is released for Linux x86-64, with [40 course cases](pa42/tests/units/target-features.json).
  Its manifest checks declaration and call rules and includes a native SSE2
  call matched against pinned Rust.
- `assembly` is released with [eight course cases](pa42/tests/units/assembly.json).
  It passes the original `_mm_stream_ps` native prerequisite. Its C
  observer checks all 128 bits and both sentinels, and the object contains
  `movntps`. On CPPGM v0.13.1 the v14 artifact cases also execute the original
  flags, SSE2 and SSE4.1 stream, and AVX2 stream templates against pinned Rust.
  The AVX-512 cases qualify through object generation on this host.
  Discarded inouts preserve their register writes in local code and v14 source
  artifacts. A fresh native client checks fixed and general registers and the
  original input values that survive both writes.
  Output-only GPR writes retain their destination and alias timing through
  v14, including a late discard that shares its register with an explicit
  input. The fresh client observes the original value after the writes.
  The same client checks byte and word GPR aliases, fixed XMM operands and
  discards, and a scalar in a generic XMM register. The reader tracks GPR
  and vector aliases independently.
  The artifact retains `reg_abcd` and general register views. The native
  observer checks the high byte and the word and low-byte writes. Explicit
  vector views also qualify through the AVX2 runtime client and AVX-512 object inspection.
  Label operands preserve the actual control edges in a fresh client. The
  native observer checks both label targets, ordinary fallthrough, `noreturn`
  dispatch, and an output read on a label path.
  The same client executes a template containing C-style block and line
  comments. The v13 exporter retains its original comment diagnostics.
  Fresh v14 clients also preserve raw template text and terminate through a
  `noreturn` system call. The reader checks the effect's terminating CFG edge.
  Const operands retain their closed inline constant or integer literal. The
  native client checks an immediate evaluated from its const-generic argument.
  The same client checks a function address against an independent C symbol
  reference and reads the value of an immutable static through `sym`.
  Local raw templates, output-only register clobbers and nonreturning assembly
  also pass the native control in `pa42/tests/spec/asm-native/control.json`.
  Local `const` operands use the existing const evaluator, and `sym` operands
  preserve function and static relocations. The native control in
  `pa42/tests/spec/asm-native/operand-control.json` checks both dialects.
  Local ABI clobbers add late register writes for the selected calling
  convention. The C-call control checks a symbol relocation, an explicit
  output, and a caller value that must survive the call.
  Fresh v14 clients preserve SysV64 and Win64 clobber selections. The C observer
  sees the original live inputs after each template overwrites its register.
  The local register control covers default and explicit general-register
  views, including the high byte, and scalar operands in the SSE bank.
  Local `label` operands branch into checked Rust blocks. The native control
  exercises fallthrough, jumps with `noreturn`, and an initialized output on
  a jump edge under `asm_goto_with_outputs`.
  `may_unwind` requires the `asm_unwind` feature and excludes label operands.
  The checked body keeps its exceptional edge. A linked C++ observer
  checks that the normal path writes the output and that the exceptional
  path runs cleanup once, skips the output write and resumes the original exception.
  Local naked functions select the backend's assembly-defined entry form.
  The native C observer checks direct and ordinary Rust calls, a constant
  operand, and a symbol tail jump.
  Module-scope assembly emits checked constants and function and static
  references. The native control calls assembly-defined symbols from C and
  reaches a private Rust function through the module assembly's `sym` operand.
  Fixed vector and mask registers preserve physical aliases. The native
  control checks SSE and AVX scalar values and the exact bits of a floating
  input bound to a general register. AVX-512 bindings pass object inspection.
  Source artifacts retain allocated and fixed mask registers, typed outputs
  and discarded writes, including the clobber-only `k0`. The consumer checks
  mask widths against the defining function's declared target features.
  Generic `zmm_reg` operands can use all 32 vector registers. The three
  original AVX-512 FP16 masked load and store bodies pass object inspection.
  Native tied operands preserve pointer and integer bits across same-width
  destinations, including when the shared register is an XMM register.
  A fresh v14 client also checks raw pointer outputs, same-width tied
  conversions and the exact f32 and f64 bits in allocated and fixed GPRs.
  Experimental 128-bit integer operands use the full vector storage path.
  Typed controls distinguish explicit x87, MMX and tile clobbers from
  unsupported native register constraints. Scalar half and quad float operands
  pass through XMM registers and SysV object boundaries.
  Assembly argument selection honors `cfg` and `cfg_attr` before expanding
  templates and assigning operands. Native controls cover inline, naked, and
  module-scope assembly.
  The original Linux x86-64 compiler-builtins stack probe uses a naked
  `extern "custom"` entry. A C observer checks short and multi-page requests,
  and the object retains the authored frame rules. Rust calls to custom-ABI
  types are rejected. The native assembler reads line and block comments.
  A v14 artifact carries the normal and cleanup edges of generic assembly.
  A separate C++ observer catches the original exception from a fresh Rust
  client, checks the memory effect and verifies that only normal return
  writes the output. The guarded variant preserves lexical cleanup and
  interrupted-result storage. The observer checks that the Rust destructor
  runs once on each path.
- `target-closure` is released. Its checks cover original stdarch
  packed float add, subtract, multiply and shuffle bodies, wrapping integer
  arithmetic, constant evaluation and a 256-bit result passed by address.
  It checks all six lane comparisons, NaN and signed-zero behavior, signed
  and unsigned integer ordering, and constant masks. The shuffle observer
  checks native float bits and constant lane order. Lane extraction and
  insertion preserve untouched lanes and floating-point payloads in native
  calls. The constant case replaces a named lane and reads it by dynamic
  index. SIMD mask selection preserves floating-point bits with both
  same-width and byte masks. The original stdarch integer minimum and
  maximum helpers run natively, and the minimum and byte-mask selection
  also run in constant evaluation. Packed selection preserves low-bit-first
  lane order across integer and byte-array masks in both modes. The original
  `_mm_xor_ps` preserves lane bit patterns. Integer bitwise operations and
  the `any` and `all` mask reductions also run in constant evaluation. Mask
  packing produces the same ten lane bits in a native integer, a widened
  constant integer, and a constant byte array. Signed SIMD negation wraps
  at the lane width. Float negation preserves every bit except the sign.
  Both operations run in native code and constant evaluation. Floating-point
  splat and absolute value preserve NaN payloads and subnormal bits in both modes.
  Ordered sum and product use the supplied seed and lane order. Bitwise
  reductions and signed and unsigned minima and maxima return the lane type.
  The native and constant checks cover integer wraparound, an order-sensitive
  floating sum and a seeded product. Unordered sums and products execute with
  runtime-only declarations.
  Numeric lane casts preserve signed extension and truncation. The same
  manifest checks saturating float casts for NaN and infinities, valid
  unchecked conversions, and rejection of out-of-range unchecked CTFE.
  Native and constant SIMD gather and scatter skip masked-off null pointers.
  Scatter preserves lane order when pointers overlap.
  Contiguous masked loads and stores cover all three declared alignment modes.
  Constant evaluation checks base alignment even when every lane is masked off.
  The typed selector now covers all 75 names in the pinned core SIMD
  declarations. Native floating math uses f32 and f64 lanes, and pointer
  operations use thin pointers.
  Saturating integer addition and subtraction cover signed and unsigned lanes.
  Vector shifts use signed or unsigned right shift as appropriate and reject
  out-of-range constant counts.
  Funnel shifts preserve the selected half at zero and combine both operands
  for nonzero shifts.
  Integer division and remainder preserve signed and unsigned lane semantics.
  Floating remainder reuses the scalar implementation, including signed zero.
  Large arithmetic, comparisons, bitwise operations and splats use counted
  native lane loops. The C observer checks wrapping addition and negation
  followed by XOR with a splatted value across all 256 lanes. Large masks
  pack bytes and drive both kinds of lane selection with counted loops.
  A 257-lane probe checks the final partial byte against optimized pinned Rust.
  Funnel shifts and scalar floating math use the same counted path for large
  vectors. The C observer checks all 256 square roots and every shift count.
  Counted numeric casts preserve integer truncation and floating saturation.
  The C observer checks all 256 lanes, including NaN and overflow.
  Large reductions preserve their seed, lane order and mask sign bits.
  SIMD bit counts and permutations run per lane in native code and CTFE.
  Rounding, fused multiply-add, roots and transcendental functions use the
  scalar libm boundary in native code. Constant rounding and fused
  multiply-add preserve lane precision.
  Numeric minima and maxima select the numeric lane when paired with a NaN.
  Carryless multiplication combines the low product bits with XOR.
  Pointer lanes support signed and unsigned wrapping offsets, pointer casts
  and address round trips. Constant casts and offsets preserve provenance.
  Large pointer and masked-memory vectors use counted loops. The native
  observer checks inactive null pointers, ordered overlapping scatter and
  both contiguous masked transfers across 256 lanes.
  Saturating signed and unsigned lane addition and subtraction share the
  scalar overflow rules in native and constant execution.
  The released PA30 `ffi-closure` checks `repr(C)` union and tagged enum
  classification in both call directions. The C++ observer checks 256-bit
  arguments and results, including a nested lone vector, a tagged wrapper and
  a mixed signature that passes wide values on the stack through an indirect
  call. A variadic observer checks the unnamed double and stack-passed vector
  along with a named wide argument. The 512-bit ABI is checked in the emitted
  object. Fresh v14 consumers call a private C variadic import directly and
  through a function pointer. Their observer reads the promoted integer and
  double. The PA28
  `intrinsic-closure` also checks zero-sized, aggregate and wide-pointer
  volatile effects. The [hosted stdarch fixture](pa42/tests/hosted-stdarch.json)
  exercises SSE and AVX2 through original std. All 16 masked AVX2 gather
  forms check signed offsets and inactive lanes. The floating-point cases
  preserve NaN payloads and signed zero, and the two-index dword forms clear
  their upper lanes.
  The [packed shift fixture](pa42/tests/hosted-packed-shifts.json) executes
  all eight SSE2 and all eight AVX2 uniform register-count shifts. It checks
  that the count uses the low 64 bits of the XMM operand and that oversized
  counts zero logical results and sign-fill arithmetic results.
  The [packed shuffle fixture](pa42/tests/hosted-packed-shuffles.json) checks
  SSSE3 and AVX2 byte shuffles, AVX2 whole-vector permutations, and AVX
  variable permutations within 128-bit halves over original std. It covers
  zeroing masks, ignored index bits, and exact floating-point payloads.
  The [unaligned load fixture](pa42/tests/hosted-avx-unaligned-load.json)
  checks all loaded bytes and the `vlddqu` instruction across a cache line.
  The [AVX2 integer fixture](pa42/tests/hosted-avx2-integers.json) checks
  packed multiply-add, rounded multiply, sums of absolute differences, and
  sign through the original library. Disassembly confirms all seven YMM
  instructions.
  The [sliding SAD fixture](pa42/tests/hosted-sliding-sad.json) exercises the
  remaining direct LLVM declaration in the pinned stdarch `avx2.rs` and
  its SSE4.1 counterpart. It checks both independent window selectors, the
  ignored immediate bits, and the maximum sum.
  The [floating comparison fixture](pa42/tests/hosted-float-comparisons.json)
  runs eight original SSE, SSE2 and AVX forms. The executable matches pinned
  Rust for NaNs, signed zero and untouched scalar upper lanes. Disassembly
  checks legacy XMM and VEX XMM/YMM operands, including a predicate above seven.
  The [SSE integer fixture](pa42/tests/hosted-sse-integers.json) checks seven
  original SSE2 and SSSE3 arithmetic calls with XMM instructions. The byte
  shuffle fixture confirms the XMM and YMM encodings. The backend handshake
  compares objects from text and the in-process bridge for these LowIR
  operations.
  The [SSE4.1 and AVX fixture](pa42/tests/hosted-sse41.json) checks rounding,
  dot products, scalar insertion, minimum-word position and packed tests on
  original std. The AVX round and dot cases exercise both halves, and the
  packed test includes a case where the halves satisfy different flags.
  The [scalar floating-point fixture](pa42/tests/spec/asm-native/wide-scalar-float-native.json)
  checks `f16` through SysV SSE and `f128` through SSE/SSEUP. The C observer
  checks the exact XMM payloads, signed zero and a NaN through direct and
  indirect calls.
  The [reciprocal fixture](pa42/tests/hosted-reciprocal.json) runs six original
  SSE and AVX approximations and checks their scalar upper lanes and packed
  special values.
  The [hosted PA28 fixture](pa28/tests/hosted-atomics.json)
  checks Boolean, integer and pointer atomics and both fences through the same
  library. It also checks accepted and declined `AtomicU32::try_update`,
  `update`, exclusive access, raw-pointer access and ownership extraction.
  A second thread changes the value during `try_update` and the fixture
  checks that the closure retries with the new value.

### PA43 Async lowering and PA44 Async ownership

PA43 transports authored iterators and static
coroutines through v16 metadata. Fresh ordinary clients rebuild the frames
from the checked original bodies and dispatch through opaque return types.
The iterator preserves its capture and stays exhausted. The coroutine
preserves its capture and observes each supplied resume input before its
distinct completion value. The [PA26 owned-iteration fixture](pa26/tests/hosted-owned-iteration.json)
covers array and Vec destruction, inclusive range exhaustion, and mutable
source dereference through Box. Owned async blocks now retain the enclosing
type and const parameters. The hosted fixture polls two layouts, including
a future returned through `impl Future` and a block awaited from a generic
async function. [Hosted async fixture](pa43/tests/hosted-async.json)

Owned generic iterators and static coroutines also retain their enclosing
type and const parameters. The hosted cases compare both forms against pinned
Rust with original std. A separate v16 provider retains the lexical generic
owner and its `Copy` premises so fresh clients can rebuild the selected frames.
[Hosted cases](pa43/tests/hosted-generic-resumables.json) and
[separate-crate cases](pa43/tests/spec/source-generated-transport/outcomes.json).

The [nested owned capture fixture](pa43/tests/hosted-nested-resumables.json)
executes an inner future and its parent across distinct suspensions, and a
nested iterator and parent to exhaustion. Parents reuse the child's sealed
field capture plan. Generator children seal before parent destruction
classification, while stack-only temporaries and matching execute in source
order. Relocated calls keep their original lifetime constraints and actual
selected source targets. Fresh v16 clients also execute nested generic
iterators with distinct type and const arguments.

The [released PA43 async component](pa43/tests/units/async.json) checks
async functions returning a scalar through the authenticated `Future::poll`
signature. Scalar parameters are stored during construction and transferred
to their authored bindings after the first poll marks the frame running.
A C observer polls different captures and drops a separate unpolled future.
It reads integer, Boolean and floating-point results,
including both words of a `u128`. The generated poll evaluates checked
integer conversions and floating-point addition in the authored order.
The type checker retains the selected `IntoFuture` and `Future::poll` calls
and their `Poll` variants for `.await`. A custom conversion produces a
`u16` output, and the controls reject an await outside an async body and
an incompatible return type. The deferred CFG records the selected
`IntoFuture` call and the typed suspension operation. The deferred poll call
uses ordinary dispatch when the future body is instantiated. After template
ownership and loan verification, a backward CFG walk records the converted
future and storage used after each reachable await. The fixture checks that the saved
local survives and the await result is produced on resume. Physical frame
layout reserves slots for the converted future and saved values in closed,
cleanup-free frames. A native observer constructs and drops such a future
before its first poll and checks that conversion stays deferred. In a
straight-line cleanup-free future, generated native polling runs each
conversion once and keeps each child in the same frame slot across pending
polls. A two-await case starts the second child in the poll that completes the
first and returns a scalar local saved across both suspensions. The observer
also drops a cleanup-free future after its first pending poll. Generated polls
select separate source panic hooks for completed and poisoned states. The
native observer repolls a completed future and checks the abort path. It checks
both arms of a branch that selects the child before an await. It also checks a
branch that uses a restored condition after the child becomes ready.
A two-await case restores a Boolean after the first await, branches, and
passes the selected value to the second child. A separate future checks
suspension on either arm of a branch. It restores an arm-local scalar on one
path and a shared capture on both paths before the original continuation joins.
A native poll also moves a cleanup-free, non-`Copy` aggregate through its frame
and returns both saved fields with the child result. This also works for an
owned argument captured during construction. A separate program reads a field
before suspension, then reads and updates fields of the restored owned value
after resumption. An enum match moves the selected payload into an arm-local
binding and saves it across that arm's suspension. The observer exercises
both variants. A loop suspends twice at the same await site and destructures
a saved array after the second child completes. Another observer updates a
saved array at a runtime index after resumption and checks the bounds abort.
A native observer passes a raw pointer by value, changes the pointed byte
while the future is pending and verifies the resumed load and store.
A guarded match keeps its selected read-only binding views through the
guard, then runs the accepted, rejected and fallback arms through a later
await. A primitive binary operation saves its evaluated left operand in an
owned scalar slot when its right operand contains an await. The observer
changes the pointed byte while one conditional arm is pending and checks
the resumed expression against the original byte. It also runs the other
arm to completion on the first poll. A direct call saves evaluated primitive
arguments through later arguments' awaits. The observer changes the pointed
byte between polls and checks the two reads and both child results in argument
order. The [hosted call-argument fixture](pa43/tests/hosted-async-arguments.json)
checks the same order over original std and includes an immediately ready
control. Other expression contexts still need saved operands.
The wide-state hosted fixture passes 256 distinct await sites and reaches
completion after 256 pending polls. The frame uses a wider state field when
the authored site count requires it.
The [hosted fixture](pa43/tests/hosted-async.json)
compiles original std and checks both fields and the result after two pending polls.
It also checks both branches of an async body that returns an aggregate on its
first poll and calls a manual `Coroutine` implementation through the original
trait, observing its yielded and completed values. Two concrete generic
no-await futures preserve their distinct captured values and const arguments
through construction, polling and cleanup. Two const specializations of a
suspending body share a parameter-free physical frame and return distinct
values after their child becomes ready.
Two type specializations preserve different-width Copy captures across
suspension. The frame layout uses each specialization's actual field types.
The hosted fixture repeats both specializations against the original standard library.
An authored async function can await a separate generated future whose frame
needs no destruction. The native observer checks an immediate child and a
child that remains pending across two outer polls before returning its value.
The hosted fixture checks both child poll sequences through the original standard library.
Two capture-free blocks also have separate native future bodies. The first
defers its effects until polling, returns pending twice, and then returns its
scalar output. The separate `async move` block returns on its first poll.
An owned scalar `async move` block captures a `u8` and a `u32` at
construction. Its native observer changes the enclosing binding before
polling, sees the `u32` used on entry, and checks the original `u8` after two
pending polls. The [hosted fixture](pa43/tests/hosted-async.json) checks two
different-width captures after both have survived suspension in original std.
For cleanup-free frames, generated polls preserve the authored unwind edge
from `IntoFuture` and the selected child poll. The native observer catches
exceptions during conversion and after resumption. A [fresh v16 client](pa43/tests/spec/source-generated-transport/outcomes.json)
can reconstruct and poll imported async functions, including two distinct
`async move` blocks nested in a separately compiled function. The consumer
proves each body and computes its suspension frame. A generic `async move`
block returned through `impl Future` also carries its enclosing `Copy` bound
and const argument into the consumer. The fixture covers closed generated
iterators and static coroutines. The `source-runtime` prerequisite is
released. Broader captured-storage requirements belong to PA44.
The syntax cases retain `yield`, static coroutine closures, and both `gen`
block forms.
Capture-free `gen` blocks have a distinct authored CFG with typed yields and
unit resume values. The suspension liveness pass records the locals and
temporaries used after each reachable yield. Construction stays deferred in
the enclosing CFG. The type checker binds the original `Iterator::Item` and
`FusedIterator` contracts. `Iterator::next` keeps the actual mutable receiver
and `Option<Item>` signature when dispatch selects a generated block.
The authored body has its own region and loan proof. A cleanup-free generator
with scalar live storage gets a physical frame after that proof. The
[native construction case](pa43/tests/spec/generator-construction/native.rs)
initializes the dormant frame and observes zero calls to the body's effect.
The [native resume case](pa43/tests/spec/generator-resume/native.rs) checks both
method and UFCS calls to `Iterator::next`, a scalar restored after a yield, and
fused exhaustion. It also exercises both branch arms, a shared continuation,
stack-only bindings, and repeated suspension at the same site in a loop.
An owned `gen move` block snapshots two scalar captures on construction and
checks them after the enclosing variables change and the block yields.
The [hosted coroutine case](pa43/tests/hosted-generated-coroutine.json)
executes a compiler-generated static closure through the original std
`Coroutine::resume`. It retains the initial parameter across two suspension
sites, admits a different input on each resume, and returns a distinct type
through `CoroutineState::Complete`. Borrowed captures, general capture types,
cleanup-bearing generator paths, and context-dependent generator item types
remain open. PA44 owns pinning, cancellation with live destructors, and
`AsyncDrop`.

The [generator storage fixture](pa43/tests/hosted-generator-storage.json)
checks a nested field saved and written across yields. The hosted
[async block](pa43/tests/hosted-async-field-captures.json),
[generator](pa43/tests/hosted-generator-field-captures.json), and
[coroutine](pa43/tests/hosted-coroutine-field-captures.json) cases capture
individual fields by value and move a disjoint non-`Copy` sibling afterward.
The coroutine case also separates captured fields from the initial and
subsequent resume inputs through the original `Coroutine` trait.

### PA45 Frontend acceptance (unit `frontend-acceptance`, missing)

Beyond the F-gates, PA45 owes:

- **Six units and 23 requirement rows are still carried from PA25–PA30.**
  The units are `const-memory`, `const-callables`, `format-derive`,
  `generic-transport`, `value-metadata` and `provided-profile`. In
  [the requirement ledger](docs/assignment-requirements.json), the rows
  are 25.3–25.9, 26.7–26.10, 27.4–27.5, 28.1, 28.5–28.6,
  29.2–29.6 and 30.5–30.6.
- **Other open units:**
  - PA34 `host-graph-closure` (partial): Cargo workspace and feature-resolver
    edge cases beyond the finite contract.
  - PA35 `core-crates` (missing): original itoa and no-default-features
    serde_core.
  - PA35 `alloc-crates` (missing): serde_json over alloc.
- **The final requirements:** the complete feature census, debug locations,
  deterministic outputs and scaling.
- **The course derive gap:** a course crate derives only `Copy`, `Clone`,
  `PartialEq` and `Eq`. Other derives need the original library `derive`
  over the std graph (PA39 carried item).

## Speed

- **Test time.** The user asked for a CPPGM-like suite of a few minutes. The
  first pass on 2026-12-04 did three things:
  - removed the core-dump pipe (1.2 s per abort);
  - recorded rustc verdicts for the independent suites (1245 s → 127 s);
  - sized whole-graph jobs by memory (consumers 632 s → 246 s).

  What is left is mostly compiler and build time:
  - a touch rebuild of the 620K-line crate takes 30 s;
  - the private Clippy harness takes 66–270 s per edit;
  - a std-graph session takes 22–30 s, and its profile is flat;
  - PA37 takes 35–38 minutes;
  - the harness spawns rustc about 13K times a pass.

  Measure before proposing.
- **Compiler time.** The [acceleration plan](docs/acceleration-plan.md) lists
  the levers. Its state table predates PA37. Two levers matter most for
  whole-graph builds:
  - C1: type and prove only the demanded bodies of dependency crates.
  - C2: prove borrows and regions once per template.

  The November handoff found instances proved again per instance; check
  `dev/src/lower/instances/proof.rs` before starting C2.

## Procedures

- **One wrapped job at a time.** Every build, test or probe runs through
  `python3 scripts/storage.py run [--no-prune] [--max-output-gib N] -- …` or a
  Makefile target. `make fastcheck` and `make observe` wrap themselves.
  `--max-output-gib` is capped at 50. About 128 GiB is free.
- **Edits.** Run `make fastcheck FAST_ARGS='--max-output-gib 32 SUITE …
  --lib-case path --pa paN'`. `--pa` runs that assignment's course text
  with the dev-fast CLI.
- **Before `main` moves.** `make integration-check
  INTEGRATION_ARGS='--max-output-gib 36'` must pass every part (50) on the
  final tree, then `git merge --ff-only` from `/home/vishvananda/rustgm`.
- **Release qualification**, against `obj/rust/release/rustgm` built by
  `make all`:
  - `scripts/grade_host_tools.py [--stage pa39] --app REL --jobs 2`
  - `scripts/grade_consumers.py pa32|pa33|pa35|pa36 --app REL`
  - `scripts/check_native.py`, `check_syntax.py`, `check_literals.py`,
    `check_layouts.py pa12` and `check_rustc.py`
  - `scripts/upstream.py --verify`
  - `make -C pa37 test RUSTGM_STAGE0=REL` (about 35–38 minutes)

  `obj/p39-msg/qualify.sh` and `release-qualify.sh` run that sequence with
  one summary line per check.
- **Standing rules beyond `AGENTS.md`:**
  - Commits carry no trailers.
  - `rm` takes only literal, inspected paths.
  - The backend pin moves only on request.
  - Never hand-edit or bless references; rustc confirms a declared outcome
    first.
  - A gap found in an earlier assignment is fixed in its owner, never waived.

## Other worktrees

None of these was touched in the PA38–PA39 work. Three branches hold commits
that are not on `main`. Whether later work superseded them is unchecked:
inspect them before reusing or deleting anything, and ask before deleting.

| Worktree | Branch | Not on `main` |
| --- | --- | --- |
| `/mnt/vizier/rustgm-scratch/rustgm-backend-work` | `lane/selfhost-declaration-checkpoint-20261122` | 2 commits (str comparison trait calls, contextual callable receivers) plus 11 uncommitted lowering files |
| `/mnt/vizier/rustgm-scratch/rustgm-pa26-work` | `lane/selfhost-index-runtime-20261122` | 2 commits (pointer offsets and distances in strict builds) plus 11 uncommitted lowering files |
| `/mnt/vizier/rustgm-scratch/rustgm-core-alias-work` | `lane/core-iterator-reductions-20261124` | 22 commits, the last on 2026-11-25 |

The remaining worktrees (`rustgm-async-work`, `rustgm-pa29-work` and
`/mnt/vizier/rustgm-pa13-errata.2rwkNX/reference`) are clean and contained in
`main`.

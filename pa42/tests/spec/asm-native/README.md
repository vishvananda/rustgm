# Native inline assembly: the initial profile

Pinned revision: `88d9e12ae178fab0fb5cc050a94da85685d449ea`. `native.rs`
keeps two excerpts of the pinned stdarch sources byte for byte:

- `library/stdarch/crates/core_arch/src/x86/macros.rs` lines 102–107, the
  64-bit `vps!` macro
- `library/stdarch/crates/core_arch/src/x86/sse.rs` lines 2064–2077, the
  complete `_mm_stream_ps` declaration and body

Their hashes are in `contract.json`. Upstream licenses and attribution remain
those of the source repository. The lang-item prelude is the authored prefix of
`../source-simd/native-family-probe.rs`. The `core::arch::asm` declaration has
the form of `../asm-frontend/stream-ps.rs`.

Everything else is authored. Pinned core implements `Copy` and `Clone` for
`[T; N]` in `library/core/src/array/mod.rs`, and `__m128`'s `Copy` needs
them, so `native.rs` declares two impls of the same form.

The outcomes in `opponents.tsv`, `expected.stdout`, `stream-template.lowir`
and `contract.json` were declared before any observation. The one exception
is the stream body's publication error, which `contract.json` lists under
`observations_after_run`.

## Native consumer

`native.rs` is one source for both compilers. RustGM lowers it through the
real CLI as an executable. Its `main` calls `rg_observe` in `observer.c`, and
the pinned object backend links the two. Pinned Rust compiles the same source
as a library object, and `entry.c` supplies the C `main` that calls
`rg_observe`. The shared `observed_program` harness cannot be used: pinned
Rust needs a `start` lang item to build a `no_core` `fn main` executable, and
RustGM supports none.

The backend's `--native-object` path compiles with `cppgm++ -c` and links
with `cc`. This slice does not exercise standalone `lowir2native`; the
assembly handshake in `make test-backend` covers that path.

Both executables run the same observer:

- C passes `__m128` values by value to the exported Rust functions, so the
  Rust/C vector ABI is checked against both compilers.
- Each destination is 16 aligned bytes between two 16-byte sentinels. C
  checks the alignment, issues `_mm_sfence`, prints all 128 bits and stops if
  a sentinel changed.
- The lanes are a quiet NaN payload, -0, the least denormal, +inf, all ones, a
  negative signaling NaN, 1 and the least normal. Rust also builds one vector
  from bit-exact `f32` returns.
- `rg_reassigned` reassigns its `__m128` local after the asm, and
  `rg_operand_order` assigns it inside a later operand's expression. Both
  stores must keep the value the operand had when it was evaluated.
- `rg_stream_default` has no options, so its template may use the stack and
  red zone and clobbers the status flags.
- `tagged::<u8>` and `tagged::<u32>` are two instances of one generic body,
  and the `#[inline]` original is called from four sites. Each emitted body
  gets its own template: six in all.

Both objects must contain `movntps` with a memory destination and an xmm
source. The RustGM object must contain exactly six.

## Fences and controls

Each `opponents/*.rs` input is a form outside the initial profile that pinned
Rust accepts. `opponents.tsv` declares rustc's metadata status and RustGM's
lowering text for each one. Three inputs are positive controls instead:

- `joined.rs`: two template strings and `{{`/`}}` escapes
- `quoted.rs`: a quoted `.ascii` string holding `//` and `/*`, which is not a
  comment
- `transport.rs`: an `#[inline]` pointer-only asm body, appended to
  `native.rs`'s prelude (everything before `#[repr(simd)]`). The prelude
  alone publishes in version 13. With the body, it still lowers. Its
  module-body packet failed with "source rvalue requires a complete wider
  transport row" until B2's asm-transport slice
  (`docs/parallel/asm-transport.md`). It now exports the body's assembly
  value and its columns.

The real stream body's packet (`native.rs` before its authored observers)
was observed after the first run, not predicted. It stops earlier, at "source
macro/semantic-name provenance metadata is not implemented", because `vps!`
and `concat!` expand in it. The test pinned that observed text until B2's
macro-context slice (`docs/parallel/macro-contexts.md`) admitted those marks.
It then pinned the declared next stop, "source const parameters are outside
the initial source profile", until B2's const-parameter slice
(`docs/parallel/const-parameters.md`) admitted const formals. It then pinned
the declared stop after that, "source nominal representation requires its
wider complete contract", until B2's SIMD slice
(`docs/parallel/simd-header-rows.md`) carried `__m128`'s `repr(simd)` header.
It then pinned the declared stop after that, "source named/foreign/target-feature
function metadata requires its wider profile", from `_mm_stream_ps`'s
`#[target_feature]`, until B2's target-feature slice
(`docs/parallel/target-feature-rows.md`) carried its declared `sse` as
header bit 3. The packet now exports, with `_mm_stream_ps`'s inline hint,
its one feature and its one template `movntps [{p}],{a}`. The cross-crate
witness in `../target-feature-transport` first stopped at its client's
`extern "C"` signatures over the imported `__m128`. After F's amendment 5
its client exports one scalar C function, lowers exactly this template and
exits 42 natively with the imported `movntps`. `contract.json` keeps the B1
observation as recorded.

Amendment (B2 A's comment fence, `docs/parallel/asm-transport.md`): the
pinned backend's assembler reads only `#` comments. `block-comment.rs` and
`line-comment.rs` therefore fail with "inline assembly comments other than #
are outside the initial assembly profile", which is checked after the
modifiers. `joined.rs` held a `/* */` template, so it now uses `# {{ {p} }}`.
`quoted.rs` lowers and exports with its bytes intact. It does not run
natively, because the pinned backend rejects its `.ascii` directive with
"assembly line 2: expected assembly integer".

`stream-template.lowir` is the declared template for the original function.
The [assembly checkpoint](../../../../docs/source-asm-vector-join.md) records the
qualification. PA42 stays planned; this is not a graded suite.

## Local raw templates and nonreturning effects

`control.json` declares a local native program with an output-only RAX
clobber, a literal brace in a raw template, and a Linux exit syscall.
`scripts/check_pa42_asm_control.py` checks the LowIR register write and
unreachable terminator, inspects the object, and compares the exit status
against the same source built with pinned Rust.

## Local constant and symbol operands

`operand-control.json` records a signed constant returned by a const call,
a const parameter substituted at its call site, an Intel-syntax load from a
static, and an AT&T-syntax reference to a C function. The C observer compares
the returned function address with the address resolved by the C linker.
Run `scripts/check_pa42_asm_control.py --case operand-control` with the compiler
and pinned Rust driver. The checks cover the integer immediate and both
relocations. The backend emits a GOT load for the external function address
in the relocatable object, with the original `leaq` retained in LowIR.

## Local ABI clobbers

`abi-control.json` declares a native call to a C function through a
`sym` operand. `clobber_abi("C")` marks caller-saved registers as late
writes. The input shares RDI with an implicit write, and the explicit RAX
output supplies the return value. The C observer checks the result with a
Rust input live across the call. The control checks the PLT relocation and
representative implicit writes, including vector and mask registers.

## Wide C vectors and assembly unwinding

`backend-gaps.json` qualifies a backend pin that supports `sse256`, `sse512`
and assembly unwinding. It checks the LowIR boundary classes and the emitted
YMM and ZMM transfers. A C struct containing one wide vector keeps its vector
register class. Adding an integer field sends the whole struct through memory.
The C++ observer runs the AVX round trips on capable hosts. A scalar floating
argument and nine 256-bit arguments share eight SysV vector registers, so the
last two vectors travel through aligned stack slots. The observer verifies
every returned lane through an indirect call from Rust back into C++. A
separate variadic call delivers its named wide argument, an unnamed double
and a stack-passed unnamed wide argument. The observer also throws through a Rust assembly call with an adjusted stack and checks the
original exception, one Rust destructor call per invocation, the assembly
memory write, and the register output on normal return. Run the PA42 assembly
checker with `--case backend-gaps`. Pass `--inprocess` with the bridge executable
to compare its object with the serialized LowIR path.

## Local register views

`register-control.json` declares a 16-bit tied input, an explicit
`r8w` operand, low- and high-byte updates and a 16-bit input displayed
through its default 64-bit view. It also checks a scalar `f32` tied input
in the SSE bank. The C observer checks the register results and the object
checks the selected aliases and the scalar SSE instruction.

`vector-alias-control.json` additionally binds scalar inputs and outputs
to `xmm3` and `ymm5` and observes exact floating-point bits in a general
register. It inspects the object code for an upper vector register and a
pair of fixed mask registers. A separate `zmm_reg` result reserves the 16
lower aliases and checks that allocation can use the upper registers.
The observer calls only the SSE and AVX functions.
`vector-alias-errors.json` checks conflicting upper vector
aliases and the clobber-only rule for `k0` against pinned Rust.

`fp16-control.json` uses three byte-exact stdarch functions and their
selected x86 template macros. Both objects must contain the masked and
zero-masked `vmovsh` loads and the `vmovdqu16` store. The fixture qualifies
instruction selection through object inspection.

`tied-control.json` checks same-width tied operands whose Rust types differ.
The C observer compares the address bits of pointer-to-word and
word-to-pointer operations, checks an XMM-carried pointer, and observes a
signed 32-bit result from an unsigned input. The compiler checks Copy and the
output place at their respective Rust types.

`wide-scalar-control.json` qualifies an experimental `u128` operand in
an XMM register. A C observer checks both halves after `pshufd` swaps them.
`wide-scalar-errors.json` checks the experimental register gate and the LowIR
operands for `f16` and `f128`. The `wide-scalar-float-native.json` case checks
the two precisions in XMM registers and across direct and indirect C calls.
An independent observer reads the exact payloads, including a half-precision
NaN and the sign bit of zero.

`clobber-class-control.json` checks explicit x87, MMX and tile outputs with
discarded values. They serialize as clobbers and compile through the pinned
backend. The mixed control keeps a named ordinary output after three explicit
clobbers. A generic clobber-only class and conflicting aliases are Rust
validity errors.

## Local assembly labels

`label-control.json` declares two jump destinations and ordinary fallthrough,
two destinations with `noreturn`, and a late output read inside a label
block. The last case uses `asm_goto_with_outputs`. LowIR retains a label
argument per destination and a single exit-tag result. The Rust control
flow consumes that result to enter each checked block, where ordinary
initialization and return rules apply.

## Unwind restrictions

`unwind-control.json` checks the feature gate and the incompatibility
between `may_unwind` and label operands. The valid source retains an
exceptional successor for scope cleanup. LowIR lowering records permission
to unwind in the inline assembly template.

## Naked function entries

`naked-control.json` selects the naked functions from the module fixture.
One entry uses a constant in a SysV argument calculation and returns from
its assembly body. A second entry tail-jumps to a Rust function named by
`sym`. The C observer calls both raw entries and a Rust wrapper. The
in-process driver uses its existing CPPGM text fallback for
assembly-defined entries.

## Module-scope assembly

`module-control.json` adds three assembly-defined symbols to the naked
function fixture. The C observer calls a function built with a constant
displacement, a function that jumps to a private Rust function reached
through `sym`, and a function that loads a mutable Rust static through
`sym`. The object check verifies the constant displacement and RIP-relative load.
The in-process driver uses the CPPGM text fallback for module invocations.

## Configured assembly arguments

The inline control applies `cfg` to an assembly option and operand and
uses `cfg_attr` to remove a template. The naked function selects its Linux
return template. The module-scope control removes a template macro written
for another architecture before resolving that macro. Each observer retains
its declared result.

## Original compiler-builtins stack probe

`custom-stack-control.json` uses the full original `probestack.rs` with the
Linux x86-64 `unmangled-names` configuration. A module assembly wrapper
passes the requested size in RAX to the actual custom-ABI symbol. A C
observer checks that the callee preserves the sizes of a short and a
multi-page request. Object inspection checks the probe instructions and
its authored call frame information. `custom-abi-errors.json` checks the
feature gate, the naked definition requirement, and rejection of a Rust
call through a custom-ABI pointer.

The native controls also qualify GAS line and block comments. The legacy
source artifact profiles keep their original comment grammar.

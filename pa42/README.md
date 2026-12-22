# RustGM Programming Assignment 42 — Target features and assembly

The [graded suite](tests/manifest.json) contains 78 course cases. Run
`make -C pa42 test` from the repository root.

Implement the typed target-feature, vector layout, and assembly rules
for the course's Linux x86-64 target. Use the pinned CPPGM backend and
its verified capabilities. Complete the core prerequisite below before
[PA32](../pa32/README.md). The broader work can follow the bootstrap.

## Required core prerequisite

Use [PA31](../pa31/README.md)'s source binding and feature rules to
identify the assembly builtin. Reuse [PA27](../pa27/README.md)'s unsafe
place checks and [PA28](../pa28/README.md)'s typed memory and intrinsic
effects. The original `_mm_stream_ps` exercises the first end-to-end path.
Preserve its generated template, pointer register, real 128-bit vector
operand, `nostack`, and `preserves_flags` options.

1. Retain the parsed template, operands, modifiers, and source spans
   through expansion. Check register and operand types, option
   combinations, initialized inputs, writable outputs, unsafe permission,
   and actual target features.
2. Preserve left-to-right operand evaluation and left-to-right output
   writes after the assembly effect. Retain memory, flags, clobbers, and
   divergence in the typed CFG. Const and symbol operands keep their
   constant and relocation identities.
3. Implement the required SIMD storage, ABI, and lane checks for the
   actual substituted type. Keep the vector operand in its selected
   register class and enforce call compatibility.
4. Emit the required non-temporal store through the backend. Link the
   original function and check every input bit, the target storage,
   surrounding sentinels, and the emitted instruction. A source body
   exported to a consumer retains the checked operand and target facts.

When two functions meet at a function pointer, check the features
available in the body that forms it. A safe function requiring AVX
can join an ordinary safe function as a safe pointer [inside an AVX2
body](tests/spec/target-features/join-enabled.rs). Calling the inferred
pointer [without those features](tests/spec/target-features/join-disabled.rs)
requires an unsafe context.

## Broader target closure

Complete the target configurations, operand and modifier forms, explicit
register aliases, ABI clobbers, labels, symbols, global and naked assembly,
and unwind restrictions required by the selected profile. Check active
features and target-specific declarations against real target facts.
Architecture-specific feature requests and backend capability queries
do not change the configured target.

For [128-bit vector operations](tests/spec/hosted-vector-operations/main.rs),
keep vector arguments and results in vector registers where the Rust
calling convention permits. Broadcast a lane with word operations and
an unpack. Resolve constant shuffle indices during lowering, combine
adjacent lanes into runs, and keep masks in packed form through
comparisons and bitwise operations. Check results on both constant and
runtime inputs. For a [target intrinsic](tests/spec/hosted-sse41/main.rs),
use the instruction's register class and respect each assembly operand's
storage flags. A 128-bit vector returned directly still uses XMM0.

## Tool surface

Compile through the typed LowIR pipeline and link against the pinned
backend. Report an unavailable backend operation separately from an invalid
Rust assembly invocation.

The selected LLVM declaration inventory is an analysis-only report. Run
`scripts/check_export_census.py --target-intrinsics --hosted std` with the
prebuilt compiler and an output directory. A recognized entry has a typed
operation selector. It does not by itself prove that a call was reached or
qualified for execution.

## Check your implementation

In the [SIMD arithmetic tests](tests/spec/simd-arithmetic/arithmetic.rs),
check unequal lanes for both `simd_minimum_number_nsz` and
`simd_maximum_number_nsz`. If the operands are `-0.0` and `+0.0`, either
sign is valid for these two intrinsics. Compare the numeric result on
that tie. Keep bitwise checks for instructions that specify which operand
wins, such as x86 `MINPS`.

Check the [unavailable RTM intrinsic](tests/hosted-unavailable-rtm.json)
at compile time. The pinned rustc accepts the source. The course compiler
must diagnose the unsupported intrinsic before linking. This case does
not require a CPU with transactional memory.

Run `make -C pa42 test-text`, `test-targets` and `test-hosted` separately
to isolate the text, target profile and hosted checks. The full `test`
target requires all three.

Your compiler must accept or reject every fixture as specified, even when
your CPU lacks an instruction. The hosted check compiles and links every
positive fixture with RustGM and the pinned Rust oracle. It runs each pair
when all required CPU flags are available. For example, an AVX2-only machine
can check AVX-512 code generation. A second machine with the required flags
also checks its behavior. Each hosted batch records the cases it ran and
the missing flags for every compile-only result in `coverage.json`. A failed
build or a mismatch on a supported case fails the check.

The [timestamp intrinsic](tests/spec/hosted-timestamp-pair/main.rs)
produces a 64-bit counter and a separate 32-bit auxiliary value.
Preserve both outputs when the wrapper is called through a function
pointer. Each register writes its own field before the pair is passed
back to the caller.

The [AVX-512 intersection cases](tests/spec/hosted-avx512-intersection/main.rs)
produce two masks. Check the pair of 8-bit masks and the pair of 16-bit
masks. If the pair travels in a single return register, write the masks
at their field offsets and pack the result. Only an indirect return adds
an output pointer before the vector arguments. Compile all six forms even
when the host CPU cannot execute them.

A [packed multiply-add](tests/spec/hosted-avx-packed-fma/main.rs)
uses three explicit YMM registers. Read the old destination before the
write. Compute the product with the second operand and add the third
operand in each of the eight lanes.

In the [wide SIMD memory operations](tests/spec/simd-arithmetic/arithmetic.rs),
temporaries of the same layout can share a stack slot when their live
ranges are disjoint. Keep all vector lanes, masked memory effects and
control flow unchanged. A reference into a slot keeps the slot live.

Exercise side effects, aliased outputs, uninitialized inputs, divergence,
feature restrictions, constants, symbols, and ordinary code without
assembly. Observe executable results and instruction selection. Use an
independently compiled caller when checking the C ABI.

The [target-closure suite](tests/units/target-closure.json) includes
independent C observers for explicit register aliases, tied operands of
different types, C ABI clobbers, global and naked assembly, and special clobber
classes. It also checks SIMD arithmetic and rejects invalid operands.

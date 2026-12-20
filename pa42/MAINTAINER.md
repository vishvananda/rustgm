# PA42 maintainer notes

## Released components

| Component | Course manifest | Cases | Release record |
| --- | --- | --- | --- |
| `simd-abi` | [simd-abi.json](tests/units/simd-abi.json) | 19 | [SIMD layout and C128 copy ABI](../docs/pa42-simd-abi-release.md) |
| `target-features` | [target-features.json](tests/units/target-features.json) | 40 | [Declaration and call checks](../docs/pa42-target-features-release.md) |
| `assembly` | [assembly.json](tests/units/assembly.json) | 8 | [Native and source-artifact checks](../docs/pa42-assembly-release.md) |

Run `python3 scripts/course.py pa42 --unit UNIT --app BIN` with
the compiler binary. The independent metadata and executable checks use the
same component selection in `scripts/check_syntax.py` and
`scripts/check_native.py`.

The [hosted quoted assembly fixture](tests/hosted-quoted-assembly.json)
uses a numeric forward label to jump over data and an instruction-relative
address to read it back. The original assembler string contains both comment
delimiters, and the native program observes each byte, including the NUL.

The [hosted wide division fixture](tests/hosted-wide-division.json) divides
RDX:RAX with operands named `"dx"`/`"ax"`, `"edx"`/`"eax"` and
`"rdx"`/`"rax"`, using `inout` and `inlateout` and a template from a macro, as
num-bigint's x86-64 `div_wide` does. Every quotient and remainder matches
128-bit arithmetic. The [overlap control](tests/hosted-wide-division-overlap.json)
rejects `"dx"` and `"rdx"` as separate operands of one register.

The [hosted stdarch fixture](tests/hosted-stdarch.json) compiles original std
and checks native SSE addition and shuffle, AVX2 addition and shifts, and all
16 masked AVX2 gather forms. The gather cases check signed offsets, inactive
lanes, floating-point payload bits, and upper-lane clearing in the two-index
forms.

The [hosted packed shifts fixture](tests/hosted-packed-shifts.json) runs
16 SSE2 and AVX2 uniform shifts from original stdarch. It checks left,
logical right, and arithmetic right shifts, including counts at the lane
width and counts with bit 32 set. The upper half of the count register
does not affect the result.

The [hosted packed shuffles fixture](tests/hosted-packed-shuffles.json) checks
SSSE3 and AVX2 byte shuffles, four AVX floating-point permutations within
128-bit halves, and the AVX2 whole-vector permutations. The byte tests check
selection within each 128-bit half and zeroing from the mask sign bit. The
floating-point cases verify ignored control bits, bit 1 selection for double
lanes, signed zero, and exact NaN payloads. Disassembly checks the byte shuffle
instructions with XMM and YMM operands.

The [hosted AVX2 integer fixture](tests/hosted-avx2-integers.json) checks
multiply-add, rounded multiply, sums of absolute differences, and packed sign.
It covers wrapping and saturating results, ties in rounding, and zero sign
masks. Object disassembly checks the seven instructions with YMM operands.

The [hosted SSE integer fixture](tests/hosted-sse-integers.json) checks the
original SSE2 and SSSE3 forms of these operations. Disassembly checks all
seven XMM instructions. The backend handshake checks the corresponding
LowIR operations through both the text and in-process object paths.

The [hosted floating comparison fixture](tests/hosted-float-comparisons.json)
exercises eight original SSE, SSE2, and AVX comparisons. It checks ordered
and unordered predicates, including AVX predicates above seven, and checks
that scalar compares preserve the original upper lanes and their exact bits.

The [hosted scalar status fixture](tests/hosted-scalar-status.json) checks
all 24 original SSE and SSE2 COMI and UCOMI declarations. It observes
ordered and unordered predicates, equality of signed zeros, ignored
upper lanes, and the invalid-operation flag for quiet and signaling NaNs.

The [hosted floating extrema fixture](tests/hosted-float-extrema.json) runs
12 original SSE, SSE2, and AVX minima and maxima. It checks second-operand
selection for NaNs and equal signed zero, plus exact upper-lane preservation
in the scalar forms. Disassembly checks eight XMM and four YMM instructions.

The [hosted SSE4.1 and AVX fixture](tests/hosted-sse41.json) checks rounding,
dot products, scalar insertion, minimum-word position and packed tests
through original std. The AVX round and dot operations use the checked SSE4.1
instruction on each 128-bit half. Packed tests combine both halves before
reporting the result. Disassembly records the XMM instructions and immediates.

The [hosted reciprocal fixture](tests/hosted-reciprocal.json) runs six original
SSE and AVX reciprocal and reciprocal-square-root operations. It checks the
approximation bounds, signed zero and infinities, and upper lanes preserved by
the scalar forms. The two halves of the AVX operands use different inputs.

The [hosted x86 control fixture](tests/hosted-x86-control.json) checks original
stdarch's MXCSR load and store, three x86 memory fences, and a cache line
flush on a readable byte. The test changes the rounding-control bits, reads
them back, and restores the saved register. It also checks the non-temporal
masked SSE2 store to an unaligned address, including the high-bit mask,
inactive bytes, and surrounding sentinels. Disassembly checks `ldmxcsr`,
`stmxcsr`, `lfence`, `sfence`, `mfence`, `clflush`, and `maskmovdqu`.

The [hosted prefetch fixture](tests/hosted-prefetch.json) runs all eight
original SSE prefetch strategies. The emitted instructions retain all four
localities on the baseline CPU. A separate object inspection checks
`prefetchw` when the defining caller enables `prfchw`.

The [packed multiply-add fixture](tests/hosted-avx-packed-fma.json)
checks all eight lanes of a tied YMM operand. Route the packed instruction
through the assembly template encoder. Scalar floating-point operations
keep their own argument checks.

The [hosted AVX register fixture](tests/hosted-avx-zero.json) runs both
original stdarch zero hints with live 256-bit operands. It checks all eight
lanes against pinned Rust. Disassembly confirms `vzeroall` and `vzeroupper`
in their respective shims.

The [hosted AVX floating tests](tests/hosted-avx-floating-tests.json) exercise
all eight direct stdarch declarations. They check carry and zero polarity,
sign bits across both halves, and payloads with no sign bits set. The object
contains `vtestps` and `vtestpd` with XMM and YMM operands.

The [hosted AVX unaligned load fixture](tests/hosted-avx-unaligned-load.json)
checks every byte of two unaligned reads, including one that crosses a cache
line. Disassembly checks the `vlddqu` load through the typed pointer operand.

The [hosted SSE3 and SSE4.2 fixture](tests/hosted-sse3-sse42.json)
checks a 16-byte `lddqu` spanning a cache line and all four SSE4.2 CRC32C
input widths. The 64-bit form ignores the high half of the initial
remainder and zero-extends the result.

The [hosted BMI fixture](tests/hosted-bmi.json) checks the original 32-bit
and 64-bit bit-field extraction, high-bit zeroing, masked deposit and
masked extraction. It exercises control truncation, out-of-range fields,
and masks spanning the low and high register bits.

The [hosted carry fixture](tests/hosted-carry.json) checks original stdarch's
32-bit and 64-bit carry and borrow operations, including the ADX wrappers.
It observes the written result and returned flag separately, and checks a
nonzero input flag whose low bit is clear.

The [hosted AES and carryless multiplication fixture](tests/hosted-crypto.json)
checks every result bit of all six original AES operations. It also exercises
all four carryless multiplication selectors and the ignored immediate bits.

The [hosted SHA fixture](tests/hosted-sha.json) exercises all seven direct
SHA-1 and SHA-256 declarations in original stdarch. It checks every output
word, all four SHA1 round selectors, and the SHA256 round input in XMM0.

The [hosted GFNI fixture](tests/hosted-gfni.json) checks the 128- and 256-bit
byte multiplication and affine forms. The [wide fixture](tests/hosted-gfni-wide.json)
checks the three 512-bit forms. Independently specified outputs cover every
byte, distinct matrices per eight-byte group, inverse zero and nonzero control
bytes. The affine calls retain the constant value of stdarch's immutable
control-byte binding through lowering.

The [hosted packed string fixture](tests/hosted-packed-strings.json) checks
all 14 SSE4.2 declarations with implicit or explicit lengths. It observes
all five selected flags, both index directions, byte and word masks,
and the handling of negative and saturating explicit lengths.

The [hosted packed conversions](tests/hosted-packed-conversions.json) exercise
all eight direct SSE2 and AVX conversions from packed floating-point values
to signed doublewords. They cover rounding, truncation, invalid values, the
unused SSE2 double-precision result lanes, and changes to MXCSR.

The [hosted scalar conversions](tests/hosted-scalar-conversions.json) check
the eight SSE and SSE2 signed integer conversions at both result widths.
They also check that double-to-single narrowing preserves the three upper
lanes and follows MXCSR rounding and exception status.

The [hosted sliding SAD fixture](tests/hosted-sliding-sad.json) checks the
SSE4.1 and AVX2 sliding sums of absolute byte differences. The AVX2 cases
give the two 128-bit halves different window selectors and check that the
top two immediate bits are ignored. Together the hosted fixtures cover all
35 direct LLVM declarations in the pinned stdarch `avx2.rs`.

Run these fixtures on an AVX2 host with `scripts/check_hosted_fixture.py`
and the corresponding manifest.

The [indexed-memory fixture](tests/hosted-indexed-memory.json) checks all
48 masked AVX-512 gather and scatter declarations in the pinned stdarch.
It covers dword and qword indices, integer and floating-point payloads,
all three encoding widths, and the four legal address scales. Disabled
lanes carry out-of-range indices, gathering preserves passthrough bits,
and every untouched destination element retains its sentinel. The 128-bit
qword-index/dword-data forms also check the inactive upper lanes. The
batch checker can emit the program without executing AVX-512 using
`--allow-missing-avx512`, so the encodings can still be inspected with
`objdump -d -M intel`.

The [EVEX integer fixture](tests/hosted-avx512-integer-lanes.json) checks the
original uniform shifts with an XMM count, lane-conflict bitmaps, whole-vector
and 128-bit-group permutations, byte multishifts, signed products, both
absolute-difference sums and the high and low 52-bit fused multiply-add forms.

The [floating-cast fixture](tests/hosted-avx512-float-casts.json) checks
the active and merged lanes, the unused lanes of narrow results, and
directed scalar rounding. The [scalar GPR fixture](tests/hosted-avx512-gpr-conversions.json)
checks signed and unsigned 32- and 64-bit transfers and the preserved upper
vector lanes. The [F16C control](tests/hosted-f16c-narrowing.json) exercises
directed rounding without AVX-512.

The [floating fixup fixture](tests/hosted-avx512-fixup.json) checks packed
and scalar merge and zero masking, including signed zero, preserved scalar
upper lanes and exception-control encodings. It also checks the narrowed
quadword-to-single forms. The [narrow half fixture](tests/hosted-avx512-narrow-integer-fp16.json)
checks integer signedness, inactive lanes and clearing of the unused result
lanes in all six direct forms.

The [packed BF16 fixture](tests/hosted-avx512-bfloat.json) checks the original
conversions and dot products at 128, 256 and 512 bits. It observes operand
order, the merge mask and cleared upper words of the narrow conversion.

The [integer bit shuffle fixture](tests/hosted-avx512-bit-shuffle.json)
checks selection within each quadword, including ignored high index bits.
The [intersection fixture](tests/hosted-avx512-intersection.json) observes
both generated masks at each width. One input repeats a value, and another
requires both high mask bytes.

The [scalar predicate fixture](tests/hosted-avx512-scalar-predicates.json)
checks the single-, double-, and half-precision compares with and without
suppression of exceptions. It observes signed zero, quiet and signaling
NaNs, the MXCSR invalid flag, and that upper lanes do not participate.
The [packed half predicate fixture](tests/hosted-avx512-half-predicates.json)
also checks lane masks, including the highest lane at each vector width.

The whole assignment combines the target-closure and released course components. Native assembly checkpoints and exact
upstream consumers are listed in [the fixture notes](tests/README.md).

### Hosted target capability boundary

The x86-64 Linux source graph can declare operations that the pinned LowIR
backend cannot emit. The [target capability profile](tests/target-capabilities.json)
names those declarations individually. They cover AMX tile operations, AVX
NE CONVERT, Key Locker, MOVRS, RTM, SHA512, SM3, SM4, SSE4a bitfields and TBM
immediate extract. The census checks the exact set and flags both new gaps
and stale exclusions. Recognition in the census is not execution coverage.

An unused declaration does not prevent the original std graph from building.
If its actual call is reached, lowering must report an unavailable operation,
not diagnose invalid Rust or substitute another call.
The [RTM fixture](tests/hosted-unavailable-rtm.json) tests that distinction
through the original `_xtest` wrapper without executing RTM.
The [optimized cache flush fixture](tests/hosted-cache-flush-opt.json)
checks `clflushopt` against pinned Rust, including the source-level store
fence and the bytes in the two flushed lines.

The [scalar floating-point assembly fixture](tests/spec/asm-native/wide-scalar-float-native.json)
checks `f16` and `f128` payloads through XMM operands and the SysV argument and
return registers. The C observer checks the bits at each direct and indirect
call and on return. The compiler can choose any LowIR representation that
preserves those values and the required register operations.

The [clobber cases](tests/spec/asm-native/clobber-class-control.json) cover
explicit discarded x87, MMX, and AMX tile registers. The [native control](tests/spec/asm-native/clobber-class-native.json)
checks live inputs, every SysV clobber in those banks, and the x87 and MMX instructions.
The [source-artifact case](tests/spec/source-clobber-registers/outcomes.json)
checks that a fresh consumer specializes the generic provider with the same
register effects. The native control uses a `nop` with a tile clobber, so it
can run on a machine without AMX enabled.

# RustGM Programming Assignment 30 — Foreign interfaces

Use [PA27](../pa27/README.md)'s unsafe checking and
[PA29](../pa29/README.md)'s declaration identities to call C code and make
Rust declarations available to it. Use Rust 1.98.0, edition 2024, on
Linux x86-64 with checked arithmetic and aborting panics.

[The PA30 manifest](tests/manifest.json) covers the local C ABI, foreign
imports, exact linkage, exported storage, callbacks, and calls with
variadic arguments. PA46 carries the broader foreign representation and
cross-crate metadata contracts.

## Callable signatures and safety

Retain a function's ABI, safety, and variadic status as separate typed facts.
An explicit `extern` without an ABI string selects C. Foreign items inherit
their block's ABI and default safety, with the explicit safety permitted by
their declaration. Check calls and function-pointer coercions with the selected
ABI, signature, safety, and lifetime constraints. A C method or pointer does
not gain const-call permission from its spelling.

On Linux x86-64, [`extern "system"`](tests/spec/named-sysv/system.rs)
uses the same register and stack convention as C. Keep the two ABIs
distinct in trait selection and [pointer coercions](tests/spec/named-sysv/system-as-c.rs).
Preserve the spelling and unwind permission in library metadata.
PA45 also checks metadata for `win64` and `efiapi`. Those signatures
use Microsoft x64, which the native backend does not implement.

For variadic C calls, apply normal coercions to fixed parameters and check
extra arguments independently. Require the applicable C promotions at the
source boundary. For example, pass an `f64` in place of an `f32` variadic
argument. Preserve left-to-right evaluation, borrow and move obligations,
and the argument classification for direct and indirect calls.

## Symbols and storage

For [a standalone executable](tests/spec/bindings/program.rs), give
compiler-private functions, instances and data internal binding. Include
private mutable statics. Preserve the entry point, declarations and exact
export names for functions and data. A library can have downstream Rust
callers. Keep its exported definitions available to them.

The `object_view` manifest option asks for `--emit-lowir --object-view`.
Show the bindings used by `--emit-object` before native optimization.
Plain `--emit-lowir` keeps its ordinary course view.

Use typed symbol identities for foreign imports and Rust definitions. Apply
`link_name`, `unsafe(no_mangle)`, and `unsafe(export_name)` to select exact
linker names. A name can come from a macro: a forwarded literal or expression,
or a macro call such as `concat!`, is expanded before linkage reads it, and it
must produce one string literal. Compatible declarations can refer to the same
symbol. Reject
incompatible signatures, conflicting bodies, and function/global kind
collisions. An exported definition remains a lowering root even when
ordinary Rust calls do not reach it.

Retain a foreign static's type, mutability, and access safety. An imported
object is a declaration of external storage. Exported storage keeps its
initializer and the callbacks or other symbols it reaches. Forming an
address and loading a foreign value keep their distinct checks.

For an [optional C callback](tests/spec/hosted-weak-callback/main.rs),
an `extern_weak` static contains the symbol's address when present and
null when absent. Give the declaration weak binding. The relocation cell
can be private. Load its address value once, check for null and call the
function through that value. If the optimizer folds the load, use the
symbol's address directly. A second load through that address would read
the function's machine code. Check both cases with and without optimization.

## Aggregate calls

For supported nonempty `repr(C)` records, classify arguments and results
using the Linux x86-64 C calling convention. Use the checked layout to
classify fields and fixed arrays, including nested fields, by their actual
eightbyte positions. Preserve INTEGER, SSE, and memory classes as
applicable. Keep the classification for imported calls, exports, and
callbacks. Check source types, initialization, Copy and Move behavior,
and lifetime constraints before using any ABI transfer.

An aggregate can occupy a stack slot even when just one scalar
fills the entire record. Keep every slot named as an argument or
result of the C call available to the backend. A temporary that holds
the same number does not itself provide the required address. In
[the by-value example](tests/spec/hosted-aggregate-slots/main.rs),
`bump` returns a one-word record and `update` takes a larger record
and a pair. Changing the first result must leave the original input
and the second result intact.

The same example calls `advance` between two Rust functions using
`extern "C"`. Classify the tuple, array and slice by their checked
layouts on the pinned target. Use two INTEGER words for the slice,
one INTEGER word for the tuple and one SSE word for the array. Pass
the 24-byte result in memory. Preserve both words of the slice when
returning it alongside a float. This exercise makes no portable C
layout guarantee for Rust types.

The [compact-aggregate program](tests/spec/hosted-compact-aggregates/main.rs)
calls Rust functions directly and through pointers. In a whole graph,
use compatible register representations for small Rust aggregates,
including a single floating field and a union of scalar bits. Transport
unaligned bytes and padding safely. The same program calls a C function
that takes and returns a mixed record. Apply the C classification at
both ends of that call.

In [the compact return example](tests/spec/hosted-compact-relay/main.rs),
one Rust function returns a small value for the next Rust function to
consume. A three-byte array fits in four bytes, and a nine-byte result
fits in sixteen. Forward the register value when the complete object
has traveled unchanged through private copies. Its spare bytes lie
outside the Rust object. Preserve a separate snapshot across mutation,
and respect the exact size of an object behind a pointer.

In [the compact read example](tests/spec/hosted-compact-reads/main.rs),
a three-byte array and a twelve-byte record each return in a wider
register. When a read supplies only the return value, assemble it
directly from the source bytes. Keep every load inside the object,
including the last element of a slice. Avoid copying into a wider
stack temporary. Capture the value when the return expression runs,
before a destructor can change the source.

## Build and run a C interoperation example

The [Rust fixture](tests/spec/aggregate-abi/interop.rs) calls a
[C provider](tests/spec/aggregate-abi/interop.c) and participates in a
callback through the C ABI. Build your compiler and install the pinned
backend with `make` and `make setup-backend`, then run these commands from
the student repository root.

```sh
compiler=obj/student/release/rustgm
src=pa30/tests/spec/aggregate-abi
out=obj/pa30-example
mkdir -p "$out"

"$compiler" --emit-lowir -o "$out/interop.lowir" "$src/interop.rs"
cc -std=c11 -O0 -c "$src/interop.c" -o "$out/provider.o"
python3 scripts/backend.py "$out/interop.lowir" --native-object "$out/provider.o" \
    -o "$out/interop"
"$out/interop"
```

The program checks its results and exits 0. Only LowIR and the host object
enter the backend link.

Use a C observer to check behavior across the boundary. Compare the
[ordinary shared calls](../pa16/tests/spec/shared-call-reborrow/native-returned.rs)
with their [exported version](tests/spec/shared-call-reborrow/native-returned.rs).
Each callback records its slot and value. The manifest gives the complete
expected trace. A correct final return value can hide a duplicated callback
or a call made in the wrong order.

## Run the tests

Run the PA30 test target from the repository root.

```sh
make -C pa30 test
```

The student grader checks executable LowIR by running it. In native checks,
`native.providers` supplies C definitions to a Rust program and
`native.driver` names the C program that calls a Rust library.

For variadic calls, compare [explicit promotions](tests/spec/variadics/explicit-promotions.rs)
with an [indirect call](tests/spec/variadics/indirect.rs). Check the values
read by C through `va_arg`. After PA31, repeat with a generic source body
that calls a private C import and a fresh consumer that instantiates it.

When transporting weak addresses, keep the provider's storage identity.
Test each callback with and without a linked definition. Check the linked
data address and callback result, then check for a null data pointer and
an empty `Option` for the missing callback.

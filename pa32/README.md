# RustGM Programming Assignment 32 — Pinned core bootstrap

Run `make setup-rust-src` once from the repository root, then run the grading
suite with `make -C pa32 test`. It builds standalone `core` twice to verify
byte-identical reproducibility, checks panic-abort FFI unwind diagnostics, and
compiles, links through CPPGM, and executes all 18 independent `no_std`
consumers (`pa32/tests/core-consumer-outcomes.json`).

Build the complete upstream `core` crate for Rust 1.98.0 on Linux x86-64
with aborting panics. Use the original sources at
`88d9e12ae178fab0fb5cc050a94da85685d449ea`.

Check [the client attributes](tests/spec/client-attributes/cases.json)
against the same standalone core. A reference to `str` can be a parameter.
A bare `str` parameter is unsized. Expand the same recursive macro with the
client limit set to 32 and 8. Only the larger limit permits this invocation.

## Before starting core

Complete the following parts of the bootstrap path.

- [PA31](../pa31/README.md)'s source bindings and runtime integration.
- [PA29's declaration and generic-body metadata](../pa29/README.md#generic-and-provided-bodies).
  Use the same metadata model and import path for the original library. Extend
  it with the source bindings and policies from PA31 and the target and
  assembly facts required below.
- The core prerequisites for layout, target features, and assembly below.

Before a full build, try both [lint requests](tests/spec/ffi-unwind-lint/cases.json)
from the repository root. Set `compiler` to your executable.

```sh
source_file=pa32/tests/spec/ffi-unwind-lint/abort.rs
"$compiler" --emit-types --edition=2024 --source-core lint_case@lintcase \
  --crate-name lint_case --crate-disambiguator lintcase "$source_file"
"$compiler" --emit-types --edition=2024 --cfg lint_expected \
  --source-core lint_case@lintcase --crate-name lint_case \
  --crate-disambiguator lintcase "$source_file"
```

The first request succeeds. The second exits 1 with
`this lint expectation is unfulfilled`. The full suite checks this separately
from reproducibility and execution of all 18 consumers.

In the [integer consumer](tests/spec/core-consumers/integers.rs), infer
the width of a field from its enclosing type's bound before looking up
`count_ones` in core. Check the array pattern against the iterator item
type in the loop that uses the result.

The sorting consumer checks all pairs of a fieldless enum whose signed
discriminants differ from declaration order. Derived ordering follows the
discriminants. For variants that have fields, equality also compares their
contents. Smaller source providers may lack the discriminant intrinsic.

The [memory consumer](tests/spec/core-consumers/cells-mem.rs)
first uses a generic tuple behind a raw pointer. A later associated
constant requests the tuple's size and alignment. Resolve the fields
for each element type before answering the layout query.

The constants consumer reinterprets a single-element array as its element
in a constant expression. For `Option<Entry>` the pointer used to select the
variant occupies only the first word. Check both variants and preserve the
separate integer field when reading a present entry.

Follow the test attribute through the original core prelude. The option
consumer uses a qualified path and the traits consumer imports an alias.
In an ordinary build, both remove the annotated function before its body
is checked. Resolve the identity through the provider's exported macros.

The traits consumer looks up methods on tuples, `Option` values and literals
whose integer types are not yet inferred. Prove core's `Clone`, `Copy` and
`Destruct` requirements from the elements, and treat each requirement on a
numeric literal as holding for every numeric type.

The iterators consumer implements `IntoIterator` for `Pin<&mut Values<T>>`
beside core's `impl<I: Iterator> IntoIterator for I`. `Pin` and `&mut` are
fundamental, so the type is local, and only this crate could make it an
`Iterator`. The coherence check may therefore conclude that the blanket
implementation does not apply.

When a consumer exposes a layout problem, compare a default PA12 enum with
a representation-qualified control. Check the tag and payload offsets in
the layout view, emitted loads and imported metadata before applying a more
compact layout. A special representation for one enum can break ordinary
enums if applied globally.

A [nested optional pair](tests/spec/hosted-nested-niches/main.rs)
can reuse invalid tag values in the first stored tuple element. A
nonempty array can carry the same information through its first element.
For a larger enum, check whether the other variants fit beside the tag
when fields are grouped by alignment. Preserve each field's identity
when moving it and check all variants at runtime. Match the pinned
target's sizes in this example. Only the `repr(C)` control requires a
particular field order.

Check [nested optional values](tests/spec/hosted-record-niches/main.rs)
through a constant, a function call and a match. If a payload field
supplies the tag, use its actual position and width. An impossible
variant needs no separate tag value. An empty slice is distinct from
a missing slice. The example leaves ordinary Rust field order open.

Exercise the [compact layout program](tests/spec/hosted-compact-layouts/main.rs)
against pinned Rust. Keep a possibly unsized tail last. For a default
enum, a variant with no possible value and no storage or alignment
requirement can be omitted. When just one variant remains, its payload
requires no discriminator. For other enums, compare the available
invalid values in the fields and allow alternate payloads to fit on
either side of the chosen field.

In [a shared enum payload](tests/spec/hosted-shared-payload/main.rs),
one variant can store a boolean where another stores a byte of a pair.
Copy all eight bits of that byte. Apply boolean conversion only when
the active variant reads a boolean. Check both an even and an odd byte
at `-O0` and `-O3`. The pair reads must return 202 and 55.

In [a pair of a word and a boolean](tests/spec/hosted-offset-niches/main.rs)
the tag can lie away from byte zero. Carry its offset through a nested
option, constant storage, matching, discriminant reads and cleanup.
`UnsafeCell` hides the invalid values of its contents. A mutation through
a shared reference must never be able to change the surrounding variant.

Start with a client that imports core and calls one method. Grow the number
of unused methods in a small provider, then vary the number of calls on a
fixed receiver. Compare the bodies actually loaded and the work per call.
For the same metadata inputs, compare ordinary import with
`--metadata-self-check`. If only a library build fails, inspect which
additional declarations and bodies that metadata profile has to publish.

## Prepare the core build

Use the crate's Rust 2024 edition and Linux x86-64 panic-abort configuration.
Capture its selected configuration flags, environment values, and generated
files and pass them to the target compiler. Preserve the crate identity,
feature selection, and explicit lint settings in the build request.
[PA34](../pa34/README.md) extends this preparation to mixed-edition graphs,
build scripts, and renamed dependencies.

## Required target support for core

Compile the active stdarch and portable SIMD source as part of the crate.
Implement its `repr(simd)` layout, selected ABI and real target-feature
requirements.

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

Keep the broader target features and assembly forms for PA42.

## Diagnostics used by core

Complete [PA31's source attributes and diagnostics](../pa31/README.md#source-declarations)
before building the standalone library. Apply the crate's selected edition
and honor the active scoped lint levels and expect attributes. Check
`ffi_unwind_calls` for the panic-abort profile. A function defined in the
crate stops a foreign unwind at its boundary. The follow-on unwinding
assignment extends this check to callers that can propagate an unwind.

Use the checked operand and result types to detect explicit casts between raw
pointers and integers. Honor the crate's `deny(implicit_provenance_casts)` and
the local `allow` and `expect` attributes on the pointer APIs. Complete each
expectation using an actual cast in its scope. Use [PA28's const transmute
check](../pa28/README.md#memory-operations) for the corresponding expectations
on pointer-to-integer transmutes.

## Build the library

Use the pinned sources and submodules without edits. Retain the target
configuration, generated inputs, and host tool identities so the build can
be repeated. Enable the actual internal features used by the pinned
configuration, including const traits, specialization, compiler builtins,
and layout rules.

Compile the selected stdarch and portable SIMD modules as part of the crate.
They need their actual type and target rules, including `repr(simd)` and
target-specific configuration such as `target_has_atomic_load_store`.
Resolve selected calls against the real source definitions.

## Tool surface

Build every target Rust unit with RustGM and pass LowIR to CPPGM for native
code generation. Produce complete `core` metadata and linkable objects, and
build `compiler_builtins` against `core` so linked `no_std` executables have
their runtime math and memory helpers. The sysroot identities and artifacts
must be reproducible. Load imported `core` metadata lazily on demand and trust
producer-proved templates so separate consumers pay only for the items they
actually instantiate. Share completed dependency and proof work across the
graph.

## Check your implementation

Compile separate consumers against the resulting `core` metadata and objects
together with `compiler_builtins`. Exercise real `Option` and `Result` methods,
slices, iteration, formatting, conversions, constant operations, pointer and
layout APIs, and trait selection. Run a broad set of consumers together to
group missing metadata or lowering paths by root cause rather than fixing one
consumer at a time. Check rejected bindings and invalid type or ownership uses
as well. Link and run the executable consumers. A successful build includes
the full crate and independently compiled consumers.

Constant evaluation reaches `core`'s generic functions with the caller's
types. In `const N: usize = WORDS.len()` over a `&[&str]`, the instances of
`len`, `ptr::metadata` and `ptr_metadata` name a lifetime of the constant. A
call's record holds that lifetime in the caller, one binder above the callee's
item signature, so compare the record with the opened item signature
(`tests/spec/core-consumers/consts-statics.rs`).

A generic body can copy an array or tuple whose element is a derived `Copy`
struct of its own parameter, such as `*masks` for `masks: &[Mask<V>; 2]`
under `V: Copy`. The element's `Copy` holds only under the body's bounds, so
prove each element of the compound there as well
(`tests/spec/core-consumers/traits-generics.rs`).

A call's expected result type can decide its arguments' types. In
`Erased::from_raw(NonNull::from(polygon))` with an expected
`Erased<dyn Shape>`, `Erased` has no `CoerceUnsized` impl and cannot widen
after the call. Apply the expected result first, so the argument unsizes
from `NonNull<Polygon>` to `NonNull<dyn Shape>`. A `Box::new` result can
widen and keeps its argument sized (`tests/spec/core-consumers/cells-mem.rs`).

The expected type also guides a call whose result already has a shape. In
`from_ref(child)` with an expected `&[Node]`, relate the formal result
`&[T]` to the expectation on trial, without committing it, to find
`T = Node`. Check the argument against the input `&Node`, so a
`&Holder<Node>` derefs before the call. The trial relates only the two
types: an unsized `T = [u32]` still gives the sized input `&[u32]`, and the
callee's own bounds, an implicit `Sized` included, are checked at the call
as usual. When the trial fails, as for `&Holder<T>` expected as `&Node`, keep
the formal inputs and coerce the result afterwards
(`tests/spec/core-consumers/slices.rs`).

Method lookup passes over an applicable library method whose feature the
client has not enabled. Core's inherent `Layout::padding_needed_for` is
unstable, so `layout.padding_needed_for(16)` continues with the remaining
candidates and receiver steps and selects the stable trait method in scope. A
type-relative path such as `Layout::padding_needed_for(&layout, 32)` chooses
the same way. Report the unstable method only when no other method applies
(`tests/spec/core-consumers/cells-mem.rs`). Trait methods follow the same
rule: a stable extension method named like core's unstable
`Iterator::intersperse` wins wherever it applies, through a bound, by path or
at a later autoref step (`tests/spec/core-consumers/iterators.rs`).

A literal's integer or float type can still be an inference variable when
its method is looked up. The variable has no inherent methods, so only
in-scope trait methods apply, even where every integer type has an inherent
method of that name. With a trait implemented for `i8` and `i32`,
`(1 << shift).abs()` calls the trait's `abs` and its impls decide the type.
Without an applicable trait the call is an error: `let x = 2; x.pow(2)`, or
`48.is_ascii_digit()` although only `u8` has that method
(`tests/spec/core-consumers/integers.rs`).

A borrowed argument can supply a callable type parameter. In
`largest_by(&points, &weight)` with `key: &impl Fn(&T) -> K`, the referent
of `&weight` is the parameter itself: the item type of `weight`. Under the
bound's binder over `&T`, only that item's signature gives `K = (i32, i32)`,
so take it at the call, as for an unborrowed `weight`. Later uses need that
type: formatting the result, or iterating `keys_of(&points, &weight)` with
`.into_iter().max()`. A stored closure borrowed the same way works alike, as
does a generic item such as `&first`, whose own type argument comes from the
bound. The call still proves the complete bound
(`tests/spec/core-consumers/traits-generics.rs`).

An earlier operand can fix a closure operand's input types. In itertools'
`min_set_impl(self, key, |_, _, kx, ky| kx.cmp(ky))`, the caller passes its
own `key: F` for the callee's `F: FnMut(&I::Item) -> K`. Normalizing that
output through the caller's premise gives the callee's `K` before the closure
is checked, as rustc selects pending obligations before closure arguments, so
`kx: &K` finds `Ord::cmp` through the caller's `K: Ord`
(`tests/spec/core-consumers/traits-generics.rs`).

A callback can also be a method item. In `decide_with(rules, R::choose)`,
the first operand fixes `R`. Check the method's projected parameter and
return types against the higher-ranked bound with that substitution.
When forwarding a callback that returns `Result<Batch<A, Q>, E>`, use
its output to infer `A` before checking a later callback that consumes it
(`tests/spec/core-consumers/traits-generics.rs`).

Build `alloc` in [PA33](../pa33/README.md) once `core` and its consumers
pass. With the [PA34](../pa34/README.md) driver, you can also run the
core-only upstream checks in [PA37](../pa37/README.md).

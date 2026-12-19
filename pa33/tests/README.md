# PA33 fixture ownership

Active consumer grading suite (`suite_kind: "consumers"`, `alloc-artifact`
released). [suite.json](suite.json) is run by
`scripts/grade_consumers.py pa33` (or `make -C pa33 test`): it compiles and
executes all 14 `no_std` + `alloc` consumers in `spec/alloc-consumers/` against
unmodified pinned Rust 1.98.0 `core` and `alloc` in strict zero-bringup mode,
comparing each binary (3 repeats) against the pinned `rustc 1.98.0` `.stdout`
oracles declared in `alloc-consumer-outcomes.json`, and checks byte-identical
recompilation of `vec`. A separate compile rejection in
`spec/allocator-required/cases.json` checks that the allocator requirement
survives from the library to the program. Its oracle is the pinned compiler's
object emission diagnostic. `spec/unstable-methods/cases.json` rejects
method calls whose only applicable candidate is unstable: an inherent
`String` method reached through the dereference to `str`, and core's
`Iterator::intersperse` on a concrete iterator and through a bound. The
`string` consumer runs the accepted inherent form, where a stable trait
method on `str` applies instead, and PA32's `iterators` consumer runs the
accepted trait forms. See
[pa33-alloc-bootstrap-release.md](../../docs/pa33-alloc-bootstrap-release.md).

The `trait-argument-lifetimes` consumer passes a `'static` reference as the
trait input of `From` and later stores a shorter borrow in the same local:
`Cow::from("")` as in document-features 0.2.12 `get_balanced`,
`Option::from(&ZERO)`, a local `From` impl whose type argument is left to
inference, and a fully qualified call. An argument is a subtype of its trait
input, so the `'static` operand only bounds the impl's lifetime from below.
`spec/trait-argument-regions/cases.json` keeps the remaining bounds: a later
borrow of a local still cannot be returned (`local-escape`), a use that needs
`'static` still rejects the shorter borrow (`static-demand`), and an impl for
`&'static str` still rejects a local (`static-impl-local`). The pinned
compiler's object emission rejects each with E0515, E0521 and E0597. The
reductions had exploratory runs in scratch; the outcomes and standard output
were declared when these bytes were written and confirmed by the pinned
compiler before any RustGM run of them.

The `caller-lifetime-collect` consumer collects through
`map(Into::into)` from functions with a named lifetime, as time-macros 0.2.27
converts its borrowed format items. Each mapped function is a trait method at
the caller's lifetime. alloc's in-place `from_iter` chooses between reusing
the source buffer and making a fresh allocation in an inline constant. The
consumer covers both choices and prints whether each kept the source buffer.
`spec/caller-lifetime-collect/cases.json` keeps the lifetime checks of the
same collect: a result that needs `'static` items still rejects the caller's
lifetime (`static-collect`), and collected borrows still cannot outlive their
source (`dropped-source`). The pinned compiler's object emission rejects the
first with "lifetime may not live long enough" and the second with E0597.
The outcomes and standard output were declared before any run and
confirmed by the pinned compiler.

Regenerate or compare the independent `rustc` stdout oracles with
`scripts/consumer_oracle.py m2` (see the
[runtime tracker](../../docs/self-hosting-runtime.md)).

`spec/vec-collect-inference/` adds four complete source-profile regressions owned
by `vec-collect-compile-outcomes.json`: inferred and explicitly typed mapped Vec
collection, a wrong collection item, and a floating non-Step range. The original
Vec consumer harness prefix is preserved and attributed. This separate compile
outcome manifest leaves PA33 planned; it does not create a graded suite or a
maintainer integration root.

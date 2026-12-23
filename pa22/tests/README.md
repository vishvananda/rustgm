# PA22 fixture ownership

Every source is registered in `manifest.json`. The 439 cases contain 304
acceptances and 135 diagnosed rejections, independently checked with Rust 1.98.0
object generation. LowIR text is the course oracle; rustc has no LowIR writer.

| Family | Cases | Responsibility |
| --- | ---: | --- |
| sizedness | 81 | Completed storage tails, scoped requirements, readiness and coherence |
| coercions | 47 | Contextual reference conversions, mutability and lifetime proofs |
| projections | 16 | Normalized tail fields and multiple changed marker arguments |
| pointers | 45 | Raw coercions, reborrows, comparisons and metadata forwarding |
| addresses | 28 | Raw place permissions, immediate conflicts and alignment |
| casts | 130 | Reference unsizing, metadata-preserving/discarding and integer address casts |
| constants | 58 | Persistent backing, selected lengths, promotion and CTFE restrictions |
| integration | 34 | Representation, reified DST bodies, UTF-8 lengths, bounds and destruction |

[The thin pointer case](hosted-thin-data.json) checks the data address of
three views of different lengths, including one empty view, and a mutable
pointer cast through a different slice type. Inspect both functions for
unused loads of the length. [The comparison case](spec/casts/pointer-casts/pointer-casts-execute-with-explicit-metadata/metadata-count.rs)
still needs both words when it compares wide pointers.

The `casts/scoped-sizedness` cases check a method's local `Sized` bound
for direct pointees and struct tails. A sibling without that bound must
still reject casts that could require unknown metadata.

The 170 native executions have 165 clean successes and five declared panics.
Another 134 positive controls compile and link without asserting runtime behavior.
Several reify a function explicitly to force emission when safe source cannot
construct an unsized tuple or fixed packed tail argument. An empty `main` never
counts as exercising the declaration under test.

The [slice array](spec/integration/slice-array/) cases exercise shorter
borrows in a pair and in a singleton after an explicit array-to-slice
cast. Two controls require longer storage and reject the replacement.
In [slice-bound-pattern](spec/integration/slice-bound-pattern.rs) each
input can be reborrowed as a wide reference before array construction.

The [borrowed struct casts](spec/casts/borrowed-structs/) keep the
same storage type while shortening a lifetime. They check inferred
and explicit targets, invariant mutable borrows and escaping references.

The reference-unsizing cast cluster adds 18 execution positives and ten
rejections. It covers generic and constant operands, empty/ZST arrays, non-Copy
elements, grouped operands, evaluation count, reborrows and element/lifetime/
mutability obligations. It observes metadata with patterns and indexing, so it
does not depend on PA26 library methods.

The nominal-reference cast cluster adds 24 executions and 12 rejections. It
checks real prefix/tail reads and writes, nested wrappers, generic/alias/projected
arguments, single evaluation, empty/ZST/non-Copy tails, covariance, reborrows and
packed-field alignment. Width8/32/128 and unrelated-type controls retain actual
semantic work bounds. Object-tail counterparts belong to PA23.

The pointer-pattern cluster adds three execution positives and six rejections.
Integer-address and null constants match by address, also through `Self::` and
inside enum and struct constants. A repeated equal constant stays reachable under
`deny(unreachable_patterns)`, while a constant after a wildcard does not, and
address constants alone leave a match non-exhaustive. An allocation address and
a slice pointer cannot be patterns, and const evaluation cannot test one.

`maintainer_origin` identifies original RustGM test tables where applicable;
these are course-authored cases, not upstream copies. The integration programs
are independently declared controls. No fabricated pointer is dereferenced.
All expected outcomes precede oracle generation. Generated sidecars and the
reference receipt must be regenerated through the course runner, never edited.

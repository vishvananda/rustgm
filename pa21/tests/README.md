# PA21 fixture ownership

The manifest registers 1,127 cases with committed stdout, stderr and status
sidecars, including the independently checked ordinary result-supertrait regression.
There are 365 semantic inspections and 762 LowIR checks.
The 442 accepted LowIR programs declare native execution (438 pass, four destructor panics).
Source outcomes use the pinned rustc mode declared by each independent case.
Fixtures preserve the source controls in the named `maintainer_origin` field.

The [written aggregate types](spec/binders/nominal-uses/) check a
higher-ranked bound even when inference supplies the argument later
or the program never reads a field of the aggregate.

The seven families cover these topics.

- `binders`: both higher-ranked bound spellings, alpha-renaming, independent and
  correlated slots, nested callable scopes, outer captures, arbitrary local
  lifetimes, universal versus ordinary assumptions, inference retries and leaks.
  The [projected views](spec/binders/projected-views/) infer an item
  type from a borrowed field inside a higher-ranked trait argument.
  Compare shared and mutable views, an explicit type argument, a missing
  impl and a view that borrows for a lifetime outside the binder.
  The `method-arguments` programs compare a trait's projected input with the
  tuple an implementation writes under the method binder. They vary lifetime
  spelling and reject a static substitution and a mismatched element type.
  The `method-lookup` pair checks which receiver wins when a competing blanket
  implementation needs a quantified bound on the receiver.
- `contracts`: quantified function/nominal requirements, supertraits, implementation
  conditions, associated result bounds/equalities, unused declarations, header
  suspension and concrete instance premise validation.
  The `projected-supertrait-inputs` cases call an inherited method with
  a borrowed associated item directly, through a qualified path and
  through another generic function. A missing equality and the wrong
  input type both reject.
  The `projected-supertrait-results` cases chain calls on a type
  parameter and on associated types, including a nested projection.
  Check the result equality as well as the borrowed argument type.
  The `projected-static-methods` cases call an inherited associated
  function on a projected type. Its borrowed inputs must have the
  declared result at every lifetime.
  The `quantified-projection-lifetimes` cases check a projection
  directly and inside a record used in a higher-ranked supertrait.
  Both qualified and method syntax must respect the input bound.
  The short controls remove it.
- `families`: lifetime/type/const GAT inputs, complete mixed arguments, required
  where clauses and their intersections, result bounds, conformance, repeated
  normalization, cycles, distinct family applications and caller isolation.
- `opaque`: argument-position anonymous parameters, return identity, one hidden
  type, trait-method opaque results, published versus revealed bounds, edition-2024
  capture, precise `use<...>` lists, nested capture and forbidden positions.
  The [nested pairs](spec/opaque/nested-pairs/) hide a sequence of slice
  inputs and compare the advertised item lifetime with the original
  input, a distinct short borrow and a static guarantee.
  The `receiver-inputs` cases infer producer arguments through direct and
  chained method calls. Explicitly incompatible
  arguments and methods visible only on the hidden type are rejected.
  The [adapter inputs](spec/opaque/adapter-inputs/) use a result
  bound to infer the argument of a generic constructor. A second group
  checks the public bound of an opaque type with a captured lifetime.
  The [default arguments](spec/opaque/default-self/) use the result
  as a direct operand and inside a tuple. They check a default method,
  an associated result, a generic body and an explicit argument. A wrong
  implementation and a different opaque result must both be rejected.
  The `borrowed-*` cases use separate input lifetimes. They test
  concrete dispatch with a tuple operand, a generic borrow and a
  default method. Distinct producers and distinct input types must
  stay distinct.
  The [item borrow cases](spec/opaque/item-borrows/) pass an opaque
  source of references to a reader that copies its item. Inputs include
  integers, a floating-point value and two independent borrows.
  The controls use a non-`Copy` element, require a mutable reference,
  change the result type or read from an expired source.
  The [numeric results](spec/opaque/numeric-results/) check integer
  and floating-point literals returned from opaque functions. Include
  trait arguments and lifetimes, check the selected implementation's
  prerequisites and test fallback when several widths remain possible.
  The [method equalities](spec/opaque/method-equalities/) check
  `impl Feed<Item = Self::Part>` when the implementation selects
  itself or its type parameter as `Part`. Requiring `bool` instead fails.
  The [anonymous equalities](spec/opaque/anonymous-equalities/) compare an
  associated type fixed by an anonymous argument with a named parameter.
  Two nested equalities are valid. Missing member bounds and a nested
  positional `impl Trait` are rejected.
  The [projected inputs](spec/opaque/projected-inputs/) infer a parser's
  input and error arguments at a method call. The result must agree
  with the chosen stream's associated type and lifetime.
  The `forwarded-inputs` cases infer a producer's argument from the declared
  result of a second opaque function. The producer's own requirements and
  the declared result both have to hold.
- `variance`: shared versus mutable references, callable direction, mixed field
  positions, nested nominal cycles, family projections and hidden types.
- `dropck`: owned projected/opaque storage, retained input debts, copy versus
  possible destruction, unused generic declarations, live borrows, initialization
  and conditional drop order.
  [Temporary receivers](spec/dropck/temporary-receivers/) cover
  an opaque result dropped at the end of a statement or a block.
  Keeping it longer needs a suitable lifetime bound or a named receiver.
- `integration`: full source-to-native programs combining the preceding features
  with earlier macros, method dispatch, constants, fields and borrowing.

Each family needs positive and negative controls, semantic inspection where
applicable, and complete LowIR proof/execution. Include explicit stage-boundary
exceptions only with independently justified manifest reasons. Every accepted
LowIR program needs a declared native outcome or an explicit justified
compilation-only classification. Do not count unsupported-feature rejection as
proof of a negative language rule.

Keep Fn/closure construction, trait objects, unsized execution, async and library
hooks out of the initial quantified/family/opaque controls. Their owning stages
must supply those capabilities explicitly. Preserve pinned upstream attribution
and bytes for imports. Every primary input is registered. The former PA18 opaque-return boundary moved
here byte-for-byte with an accepted oracle; plain reference wildcard controls
belong to PA16. No upstream input was modified or imported for this release.

Maintainer invariants must test proof scope ownership, cache environment identity,
completed versus pending failures, bounded work and structural sharing separately
from language outcomes. Never serialize work counters into text oracles.

The `contracts/polymorphic-outputs/accepted/semantics/result-supertrait-equality.rs`
regression requires an associated output's genuine equality to reach its inherited
supertrait argument. Both pinned editions accept the exact new source. The prior
qualified compiler rejects its ordinary call, independently of source Try hooks.
The case declares semantic success. Its selected official reference is generated
and reviewed; all 758 text cases pass with the integrated solver correction.
The pinned two-edition metadata observations add no native execution claim.

The `spec/assoc-bounds/certified-premises/` controls (Lane A census batch 17)
test a declared bound on a generic associated type,
`P: Pattern<Searcher<'a>: ReverseSearcher<'a>>`, proving a supertrait
condition whose subject is the same rigid projection at another lifetime.
rustc relates the projection's inputs invariantly, which leaves a region
equality to prove. Their 19 rustc 1.98.0 outcomes were declared before the
oracle ran, and all agree. rustc rejects five: a missing bound, a different
associated item, another lifetime, a one-way outlives and a required
higher-ranked bound. `raw-environment-premise` is accepted by rustc and
stays stricter than rustc by name. The 13 accepted controls declare native
execution. The
private invariant `certified_bound_premises_match_declared_outcomes` checks
each control's first error.

The `spec/assoc-bounds/elaborated-premises/` controls (Lane A census batch 18)
test a supertrait condition that only an elaborated premise proves: a bound
`P: Pattern<Searcher<'a>: DoubleEndedSearcher<'a>>` elaborates to
`Searcher<'a>: ReverseSearcher<'a>`, which the `Walk` impl needs. An
elaborated premise inherits a certified declared bound's certificate when
both have the same subject and binder shape and its trait arguments carry no
projection. Their nine rustc 1.98.0 outcomes were declared before the oracle
ran, and all agree. rustc rejects two: a missing bound (E0277) and another
lifetime (E0803). `elaborated-projection-argument` is accepted by rustc and
stays stricter than rustc by name, because its elaborated premise
`Keyed<'a, P::Key>` carries a projection. The six accepted controls declare
native execution. The private invariant
`elaborated_premises_match_declared_outcomes` checks each control's first
error.

The `spec/assoc-bounds/projection-conditions/` controls (Lane A census batch
19) test a member's signature whose `Self::Item` normalizes through an impl
with a condition on a rigid GAT projection,
`P: Pattern<Searcher<'a>: ReverseSearcher<'a>>`. A member's conformance
contract carries its owner's certified premises when the trait method adds
no clause of its own; a method type parameter's implicit `Sized` is its
parameter kind, not a clause. Their 13 rustc 1.98.0 outcomes were declared
before the oracle ran, and all agree. rustc rejects three: a missing bound
(E0277), another lifetime (E0478 and E0803) and a mismatched item type
(E0053). `cond-method-bound` is accepted by rustc and stays stricter than
rustc by name, because its trait method's own `Q: Copy` bound is a clause of
the contract. The nine accepted controls declare native execution. The
private invariant `projection_conditions_match_declared_outcomes` checks
each control's first error.

`spec/families/projected-storage/` stores a family application,
`U::Storage<T>`, in a nominal field and names the nominal behind `&'a` with a
projected size argument, in an impl's associated type and in a generic
associated type definition. The size outlives `'a` through a `'static`
supertrait, so the field's application outlives `'a` from its inputs.
`contract-input` adds a definition where clause on that application, which the
declared `Self: 'b` implies the same way. Each rejection drops the supertrait,
as rustc 1.98.0 does with E0309 or E0276. Both accepted programs declare native
execution and both modes. `family-field-outlives` names the same nominal behind
`&'a` in an associated constant's initializer, whose header implies `T: 'a`;
`family-field-unrelated` drops `T` from the header and rejects with E0309.

The [borrowed result cases](spec/families/borrowed-results/) call a
method or read a field before choosing between two numeric types. A
later use fixes the header type. The negative cases give inconsistent
types, omit a required implementation or require a static borrow of
a local directory.

`spec/families/receiver-bounds/` defines an associated type as
`<U::ArrayType<T> as IntoIter>::IntoIter`. The family's declared bound proves
the outer receiver's parent application, which supplies the outer member's bound
and its item `T`. `family-receiver-item-mismatch` declares `u8` for every `T`
and rejects as rustc 1.98.0 does with E0271. Both programs use both modes; the
accepted one declares native execution.
`family-receiver-alias-bound` adds a blanket `impl<I: Iter> IntoIter for I`
whose header also matches the family application. The family's own `IntoIter`
bound wins, so `<U::ArrayType<T> as IntoIter>::IntoIter` stays rigid in a body
annotation; a family bounded only by `Iter` still takes `Self` from the blanket
impl. `family-receiver-alias-mismatch` expects the blanket result where the
family's bound applies and rejects as rustc 1.98.0 does with E0308. Both use
both modes; the accepted one declares native execution.
`family-receiver-methods` calls by-value and by-reference methods on a family
application through its declared bound, then calls a `&mut self` method twice
on the local `counter` that a second family's `Source` bound supplies.
`family-receiver-method-unbounded` calls a method of a trait that the family
does not declare, which only a concrete impl implements, and rejects as rustc
1.98.0 does with E0599. Both use both modes; the accepted one declares native
execution.
`lowir/family-receiver-zip` zips `<U::ArrayType<T> as IntoIter>::IntoIter`,
whose parent only the family's declared bound proves, with an adapter whose
element is still open; that bound's item gives the zipped item `T` before the
inherent call fixes the element, and the program executes.
`lowir/family-receiver-zip-mismatch` promises a different element and rejects
as rustc 1.98.0 does with E0308.

`spec/binders/universal-inherent/` freezes nine independently checked PA21
generic-semantic outcomes for closed universal inherent calls: static-only bounds
reject, universal implementations and actual caller universal premises accept.

`spec/binders/scoped-lookup/` adds seven independently checked outcomes for
quantified method applicability, trait fallback and the function-pointer Split
shape. All are checked through types, generic semantics and complete LowIR.

`spec/binders/probe-failure-work/contract.json` registers actual failed alias-work
accounting and the existing independently checked trait-fallback reductions.

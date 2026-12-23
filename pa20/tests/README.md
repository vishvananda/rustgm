# PA20 fixture ownership

The [open pair](spec/projections/open-field/equality.rs) constrains the
first field by a later read. Its declared equality determines the second.

The [projection-only calls](spec/projections/member-inference/semantics/)
ask which type supplies an associated item. An argument or expected
result can identify the source type. Knowing just the item's type
can leave the source ambiguous.

[Collection inputs](spec/projections/collection-inputs/) exercise two
directions of associated type inference. A collector preserves the
producer's slice element type across another write. A constant array
supplies a reference whose use can be shorter than the original borrow.
The controls change an element or use a reference after its owner drops.

The [linked inputs](spec/projections/linked-input/) exercise two
projections on a type inferred from a constructor argument. The two
rejections change the item or a bound on the second output.

The [method input cases](spec/projections/method-inputs/) pass
a consumer through an indexed source with a shared or mutable
borrow. The two rejection cases change the input required by
the bridge or the type accepted by the consumer.

The [projected header cases](spec/projections/header-results/) use
an equality to determine which `Sink` supplies the state value.
One case changes the promised result without changing that equality.

The [input views](spec/projections/view-inputs/) forward a borrowed view
through a generic function and an inherent method. Both must select
the associated element of the borrowed representation. A change from
`i64` to `u64` in the called method must fail.

The [aliased views](spec/projections/aliased-views/) use a method on
a producer's output. Calls use the returned value directly or first store
it in a local. Controls change the result type, require a longer borrow,
omit the producer's output equality or supply a wrong dimension.

The [member input cases](spec/projections/member-inputs/) use an
equality on `Elem` to call a method on a pending row. The result
must have the original storage type and preserve both fields and the
dimension. Controls omit the bound or its output and change an argument
or the expected return type.

The [constructor calls](spec/projections/constructor-prefix/) use
`Self` with a default type argument supplied by a projection. The
receiving impl can spell that argument explicitly. Wrong arguments,
incompatible dimensions and missing bounds each prevent a call.

The [method outputs](spec/projections/method-outputs/) infer the element
type of a replacement view from a return type or a variant constructor.
They also check calls with no result constraint, ambiguous impls and
conditions that the inferred argument fails to meet.

The [method bounds](spec/projections/method-premises/) test whether
a method can pass a field to a generic function or call a trait
method on it. The only bound names the receiver's associated item.
Other items, including a fixed concrete type, cannot prove that
the generic field supports the same operation.

The [borrowed headers](spec/projections/borrowed-header/) put the
borrow on either side of a trait application. They exercise explicit
and elided lifetimes, a supertrait and a tuple result. Controls check
that the borrow cannot escape, change type or prove an unrelated
lifetime requirement.

The [overlap tests](spec/projections/overlap-projections/) distinguish
shared from mutable references inside generic impl headers. A projected
default argument can depend on that same reference. A blanket impl or
a second impl for the same reference still conflicts.

The [nested pairs](spec/projections/nested-pairs/) exercise repeated
selection and projection on a left-associated sequence. Inputs share
a borrowed slice. The copying adapter infers the referent through a
projection. A different item on the right must fail.

The [receiver defaults](spec/projections/default-receivers/) use a
projection as a type argument in the impl header. A bound supplies its
value. Check the implicit, explicit and aliased forms for shared,
mutable and owned receivers. The controls require the expected
receiver, result type, lifetime and mutability.

The [impl value paths](spec/constants/impl-value-paths/) distinguish
inherent constants from trait methods with the same name. They test
both an annotated variable and a returned value, generic owners and
explicit trait qualification. Three controls reject a wrong result type,
generic arguments on a constant and use of the constant as a function.

The manifest registers 2,054 exact text-oracle cases. The semantic lane has
547 accepted and 104 rejected cases. The LowIR lane has 854 accepted and
549 rejected programs. Three semantic-positive fixtures retain a lifetime
obligation that LowIR and rustc reject. In `selection/tuple-receiver/`,
the escaping result would require the second input to outlive the first.
In `selection/projected-input/`, a projected argument can use a shorter
borrow with either a temporary or a named receiver. A receiver whose
implementation fixes the input to `'static` rejects a short borrow.

The `selection/recursive-walk/` cases use 32 nested wrappers with four
possible base implementations. The generic function needs a bound on the
innermost wrapper even though its caller supplies a concrete type.

The `selection/reference-members/` cases pass a projected method parameter
into a generic constructor. The selected slice preserves the receiver's
lifetime and referent type.

The `selection/shared-referents/` cases infer the common lifetime of two
nested shared borrows. They check an owned comparison, a borrowed result,
an escaping return and an invariant mutable receiver.

Fixture families:

- `constants/forwarded-slices` carries a projected item's lifetime
  bound into a constant initializer. An input slice with a shorter
  borrow or an incompatible element type fails.
- `constants/projected-slices` checks a static slice whose element
  is the item of an associated input. Compare guarantees on the
  enclosing trait, its input and the item itself. A missing bound and
  an override with the wrong element type both fail.
- `constants/omitted-owner-arguments` covers type and const inference from
  the expected array type of an associated constant, including an omitted
  owner argument that cannot be inferred from the result.
- [Projected trait arguments](spec/coherence/projected-arguments/) use a
  projection in a blanket implementation. A second implementation can
  fix the receiver, supply a conflicting value or leave the input open.
- `coherence/member-conditions` compares a known associated member against a
  blanket impl condition. An equal member and two open headers both keep
  the conflict.
- `impl-lifetimes`: an omitted lifetime in an associated output cannot introduce
  an impl input binder; this rejection accompanies PA19's qualified input cases.
- `projections`: qualified/shorthand paths, complete type/lifetime/const inputs,
  aliases, nominal fields, callable signatures, nested results and repeated uses.
  Include method-local trait Self bounds versus trait-impl Self lookup, reordered
  projected where-subjects, duplicate versus distinct trait applications, captured
  callable lifetimes, alias proof isolation and generic-default rejection.
  `array-header-arguments` uses a projected input in an implementation
  header to infer an array element directly or through a type alias.
  An explicit mismatched element, unsatisfied bound and unsupported
  length each reject.
  `borrow-arguments` covers coercion of a double borrow to a projected
  input with inferred and explicit type arguments, plus a mismatched
  element whose equality to the associated item cannot be proved.
  `self-defaults` leaves a trait argument to a default naming `Self`'s other
  trait member at impl references, bounds, where clauses, qualified prefixes,
  shorthand and a nested default, with missing-implementation and object
  opponents and two header-phase (`Source: Fill`) controls. `written-self`
  keeps a written `Self` in an associated type's bound as the trait's own.
  `nested-receivers` checks the associated input to a method on
  a nested field, including aliases. A missing bound and an argument
  of the wrong type both fail.
  `structured-results` forwards a known operand whose tuple or nominal
  output fixes another type parameter. A stronger bound on that parameter
  rejects.
  `forwarded-items` checks a receiver inferred through a premise
  before its member fixes a nested integer or float. A conflicting
  explicit element type fails, including inside an array. The reversed
  order fixes a numeric literal or a generic enum variant in the receiver.
  `tuple-inference` fixes a tuple element through a function's associated
  equality or a later method's receiver bound. An ambiguous choice between
  two tuple impls and a failed element bound both reject.
  `blanket-normalization` normalizes `<T as KeySizeUser>::KeySize` on a
  parameter through the only applicable blanket impl, in parameter and result
  types below references and fields, with a projected member, crypto-common's
  recursive member and a non-overlapping specific impl. A written or inherited
  `T: KeySizeUser` premise keeps it rigid (E0308); an unprovable condition or
  missing premise (E0277), a different member and another subject's key
  (E0308) reject.
  `forwarded-inputs` normalizes an associated type through a shared
  slice implementation and a generic wrapper. An implementation for
  static slices alone cannot satisfy the generic lifetime, and an
  argument of the wrong integer type is rejected.
  `method-equalities` checks a method that repeats the trait's
  equality on an input type. The selected result also determines the
  return type. An implementation that changes the equality fails.
  `record-literals` names a struct through an associated type from a
  supertrait or an equality bound. It checks generic fields, borrowed
  fields, an incompatible value and a result with no known layout.
  `shared-self` calls a trait method on two references with a common
  inferred lifetime. Returning a value succeeds, while returning the
  borrowed local as a static reference fails.
  `structural-normalization` checks signature projections on arrays,
  tuples and references. The executable cases read a slice after
  normalizing either the parameter or the result. An incompatible
  member and a rigid reference premise both reject.
  `nominal-normalization` normalizes `<Wrapper<T> as BlockSizeUser>::BlockSize`
  below slices and references in parameter and result types, through the
  wrapper's impl, a concrete member and a blanket impl, including digest's
  forwarding `update_blocks(&mut self, blocks: &[Block<Self>])`. A different
  member or a `Wrapper<T>: BlockSizeUser` premise (E0308) and an unprovable
  impl condition (E0277) reject.
- `contracts`: result bounds, equalities, inherited promises, valid/invalid impl
  conformance, unused declarations and obligations retained after normalization.
  `proved-results` fixes an impl parameter named only by an equality's result
  when the proved normal form is a rigid projection, in headers and bodies, with
  bound, mismatch, second-result and never-infer-the-input opponents.
  `associated-type-declarations/projected-receiver-*` defines an associated
  type as `<U::ArrayType as IntoIter>::IntoIter`, whose receiver is itself a
  projection, directly, through two receivers and as a nominal argument. The
  receiver's declared bound proves its parent application, which supplies the
  outer member's bound and item. Item-mismatch, unbounded-member and
  unproven-receiver opponents reject as rustc does (E0271, E0277).
  `local-receiver-contract` binds `source.into_iter()` to an unannotated local
  and calls `next` on it in every mode; the member's declared `Iter` bound
  supplies the method and its item equality the result.
  `local-receiver-unbounded` drops that bound and rejects as rustc does (E0599).
  `lowir/zipped-receiver-item` zips that rigid receiver with an adapter whose
  element is still open; the member's bound, a premise about the rigid
  projection, cannot claim the nominal adapter, so the zipped item's shape and
  its nested `<<I as IntoIter>::IntoIter as Iter>::Item` normal form reach the
  inherent call that fixes the element. `lowir/zipped-receiver-mismatch`
  promises a different element and rejects as rustc does (E0308).
  `member-requirements` repeats a trait method's clause on `Self::Len` in an
  implementation, whose `Self::Len` is its selected type, with and without a
  `Self: Mapped<T, U>` bound that repeats the implementation's header, in
  generic-array 0.14's `inverted_zip` shape (`Len = Self::Len` and `Mapped`'s
  own clause on `Self::Len`). Without the bound, `written-selected` writes
  the selected `N` in place of `Self::Len` and is accepted. Under the bound,
  `self-bound-selected` writes `N` and is rejected, and so is an added clause
  the trait does not promise. Both reject as rustc does (E0276).
  The `omitted-self-*` cases keep the bound only on the trait method.
  They check both spellings with an associated input type and check the
  selected type without that input. In `unshadowed-input` the trait method
  drops the bound too, so writing the selected type succeeds.
- `constants`: required/default/overridden values, inherent values, generic
  instantiation, selected identity, type errors, invalid values and dependency cycles;
  selected patterns/ranges, structural equality, coverage, unused owner parameters,
  parameter-dependent values and per-caller lifetime/bound obligations; enum
  discriminants, their enclosing-generic capture restrictions and separate
  declaration-time const-argument dependencies, nested arguments and default/
  override declaration-order permutations; selected initializer readiness without
  false cycles through overridden defaults, and invalid unused initializer bodies.
  `constant/lowir/implied-*` names `&'a` over a parameter in an initializer,
  proved by a bound's `'static` supertrait or a member's declared `'static`
  bound; each rejection drops that bound, as rustc does with E0309.
  `omitted-owner-arguments/lowir` names `Oid::MAX` for a defaulted owner in a
  field's const argument, a repeat length and an expression: the one inherent
  impl with the member fixes the omitted const or type argument, even a
  non-default instance. Two applicable impls (E0034), a generic impl (E0284),
  a type path or alias that applies the default (E0599, E0107) and an inferred
  length that does not fit (E0308) reject as rustc does.
- `selection`: caller assumptions, partial inference, result/argument context,
  unrelated opaque alternatives, ambiguous methods and distinct caller scopes.
  `inferred-parents/lowir` includes 26 qualified-path controls for retained parent
  premises, type/const holes, ordered and Self defaults, nested callable scopes,
  ambiguity and erased unresolved inputs; all 19 accepted programs execute.
- `coherence`: local/foreign identity within the supported profile, covered
  parameters, overlapping and disjoint headers, conditional impls and unused impls.
- `recursion`: successful shared subgoals, inductive cycles, failure-cache isolation,
  retry after inference and query-budget diagnostics.
- `integration`: selected native behavior, fields/layout, borrowing, lifetime
  debts, destruction and constants used by initializers or executable expressions.

Each family includes both semantic inspection and complete LowIR proof cases where
applicable. Declare source acceptance, any later-proof rejection and native
outcomes independently; do not infer them from a generated text reference.
Pair each positive capability with nearby negative controls. Preserve imported
source attribution and source hashes. Do not require PA21 GATs, opaque types or
higher-ranked trait bounds implicitly in a PA20 fixture.

Put required regressions here, in the earliest assignment owning all their
features. Register every input in `manifest.json`; no undiscovered fixtures.

All sources are original RustGM controls; `maintainer_origin` records promoted
tests. Positive programs have separate semantic and LowIR identities so each
mode has its own exact text oracle. The native suite executes 821 programs
and checks code generation for 27 cases with unused bodies. Three unused-fault fixtures explicitly allow
`unconditional_panic`, preserving their original maintainer wrapper policy while
keeping other default lints enabled. Two originally identically named selection
controls have distinct paths and preserve both source programs. A case
appears in every family named by its manifest features.

| Family | Semantic | LowIR | Native executions |
| --- | ---: | ---: | ---: |
| associated-bound-constraints | 17 | 39 | 24 |
| associated-types | 25 | 3 | 1 |
| coherence | 18 | 24 | 10 |
| constants | 170 | 338 | 202 |
| contracts | 144 | 195 | 108 |
| default-requirements | 16 | 10 | 5 |
| discard-domains | 4 | 0 | 0 |
| generic-call-inference | 0 | 11 | 7 |
| impl-lifetimes | 0 | 1 | 0 |
| integration | 41 | 57 | 39 |
| late-method-properties | 0 | 4 | 0 |
| projections | 116 | 449 | 259 |
| recursion | 27 | 44 | 25 |
| selection | 112 | 251 | 164 |

The maintainer invariants additionally exercise solver budgets, completed proof
reuse, failure-cache isolation, suspended-query ownership and linear work/storage
bounds. These internal algorithm checks supplement the public language contract;
work counters never appear in text oracles.

The `spec/reference-tail-inference/` packet freezes independently declared inferred
reference/closure input contracts and their lifetime opponents. See its manifest
and README; qualification is recorded with the implementation checkpoint.

The [inferred-input repair](../../docs/pa24-inferred-inputs.md) records the new packet contracts, declared outcomes, focused/native evidence and remaining qualification.

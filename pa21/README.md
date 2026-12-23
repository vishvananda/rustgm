# RustGM Programming Assignment 21 — Advanced generic relationships

Build on [PA20](../pa20/README.md) to check higher-ranked bounds, generic
associated types, opaque types, and generic destruction. Use Rust 1.98.0,
edition 2024, on Linux x86-64 with aborting panics, checked arithmetic,
and disabled debug assertions.

## Required implementation

PA20 supplies associated items, complete trait applications, ordinary predicates,
normalization and retained proof continuations. PA21 adds quantified relationships,
associated type families and opaque types while preserving those proofs.

### Higher-ranked trait bounds

Check the parameter list of every `for<...>` before using the bound.
As in [PA15](../pa15/README.md), a lifetime introduced here cannot itself
have a bound. Compare the [trait](tests/spec/binders/trait-lifetime-reject.rs)
and [where-clause](tests/spec/binders/where-lifetime-reject.rs) forms.

Support trait-position binders (`T: for<'a> A<'a>`) and where-clause binders
(`for<'a> &'a T: A`). Respect their different lexical scopes. Resolve named
lifetimes once and retain canonical binder identities and complete subjects,
trait arguments and associated equalities. Equivalent binder renaming must not
change meaning; distinct slots and enclosing captures must not collapse.

Prove a universal obligation under fresh scoped universal lifetimes. A valid
implementation for only `'static`, or for one particular caller lifetime, does
not establish a bound for every lifetime. Using a universal caller assumption
instantiates it for the requested application; it does not grant the caller a
new universal assumption or equate unrelated lifetimes. Preserve correlations
across multiple bound lifetimes, associated results and nested callable binders.

Check the bounds of nested types even in an unused
[where clause](tests/spec/binders/nested/predicate.rs) or impl header.
For `Option<Window<T>>` where `Window` requires `T: for<'a> Read<'a>`,
compare a [universal impl](tests/spec/binders/nested/impl-all.rs) with
[one for `'static`](tests/spec/binders/nested/impl-static.rs). Reject
[a binder used only in an associated equality's result](tests/spec/binders/nested/missing-input.rs).
Its lifetime must also appear in the trait's inputs.

A quantified equality determines a callee parameter the same way when its
result does not name the binder's lifetimes: `F: for<'a> Apply<&'a T, Out = X>`
infers `X` from the normal form of `<F as Apply<&'a T>>::Out` for a fresh `'a`,
and the call still proves the clause for every lifetime. A caller premise whose
result names the bound lifetime, as `Out = &'a u8`, supplies no single `X` and
rejects (`tests/spec/binders/equality-arguments/`). A result borrowing
[an outer lifetime](tests/spec/binders/equality-arguments/outer-result.rs)
can determine `X`, since every choice of the inner lifetime gives the
same result. A clause that settles an
open input, as `F: for<'a> Apply<&'a Pair>` does for `f.apply(&value)`, gives
the input a fresh lifetime for each bound one, never `'static`, and the
borrowed argument then coerces to it.

During method lookup, a blanket implementation can have open arguments
and still require a trait that its receiver cannot satisfy. For example,
a shared method requiring `F: for<'a> Accept<&'a A>` cannot hide a mutable
method on a generic `F` with no such implementation or caller bound. When
the bound holds, keep the shared method in the usual lookup order
(`tests/spec/binders/method-lookup/`).

A [supertrait](tests/spec/contracts/projected-supertrait-inputs/) can
supply `for<'a> Accept<&'a Self::Input>`. When an inherited equality
fixes `Input = Self`, a receiver of type `T` accepts `&T` at each
borrow lifetime. This also applies when `T` is itself an associated
type. Keep the lifetime bound by the same clause when substituting
the input type.

For a [method chain](tests/spec/contracts/projected-supertrait-results/),
a bound such as `for<'a> Read<&'a Self::Input, Result = Self>` also
fixes the first call's result. Use the same input equality when
matching this result, even if the receiver is a nested associated
type. Without the result equality, the second call needs separate
evidence that the first result supports it.

In [a default method](tests/spec/contracts/projected-static-methods/),
the call `Self::Base::read()` can rely on bounds inherited through
`Base`. If `Base: Entry` and `Entry: Reader`, the associated type
meets `Reader`'s requirements, including equalities that hold for
every input lifetime. Check the same requirements at the selected
implementation of `Entry`.

Coherence reads a quantified premise the same way. A type satisfies
`F: for<'a> Callable<(&'a T,)>` only if it satisfies every instance, and
lifetimes never separate impl headers, so a type with no possible
`Callable<(&'static T,)>` implementation refutes the premise and that blanket
header stays disjoint from the type's own impl. An instance that another crate
could still implement, as `Callable<&'a Local>` for a downstream `Local`, does
not refute it (`tests/spec/binders/quantified-coherence/`).

A type formed inside a binder owes no outlives requirement to the binder's own
lifetimes. In `for<'a> &'a R: Reader<Item = <&'a L as Reader>::Item>`, the
projection's input `&'a L` does not require `L: 'a`; each application that
instantiates the clause forms its own inputs. A lifetime from outside the
binder keeps its requirement, so `<&'b L as Reader>::Item` there still needs
`L: 'b` (`tests/spec/binders/projection-formation/`).

The same rule covers a [generic view](tests/spec/binders/projected-views/)
such as `View<&'a mut T>` in a higher-ranked bound. If an associated
type of the view supplies a default type argument, selecting its impl
can rely on the borrow being valid for each use of `'a`. Check every
other requirement of the impl, including bounds on `T`.

When comparing a method with its trait declaration, keep the implementation's
quantified premises available under the method's own lifetime binders. For
example, if a tuple decodes each argument through `T: Decode<'a>`, the bound
`T: for<'x> Decode<'x>` lets the method spell out the tuple of decoded values.
The method's `'a` remains independent of the receiver borrow and cannot be
replaced with `'static`
([method arguments](tests/spec/binders/method-arguments/)).

Support quantified premises in function and nominal contracts, implementation
conditions, supertraits and associated result bounds. Check unused declarations
and impl conformance as well as demanded calls. A caller bound may justify a
body operation only in that caller's environment. Preserve quantified proof
scopes through normalization, header waits, specialization and concrete body
instance validation. A semantic inspection alone is not a completed region proof.

Check a [written aggregate type](tests/spec/binders/nominal-uses/) even
when no constructor runs. If `Row<T>` requires `T: for<'a> Read<'a>`,
then a parameter, field, constant or unused local of that type needs
the same proof. For `Row<_>`, wait until later field reads or assignments
determine the argument. Check it in the caller's scope, including any
higher-ranked bounds on the caller. An implementation for `'static`
alone cannot satisfy this requirement.

Use user-defined traits and scalar or reference programs to exercise these
rules. Later assignments cover trait objects, closures, and library iterators.
See the pinned
[trait-bound rules](../doc/rust-reference/src/trait-bounds.md#higher-ranked-trait-bounds).

### Generic associated type families

Support lifetime, type and const parameters on associated type declarations and
impl definitions. A projection retains its declaring trait/member, complete Self
and trait inputs, and separate family arguments. Validate arity, parameter kinds,
visibility, result bounds and each family's where clauses, including unused impls.
A definition cannot strengthen the declared application requirements.

Check each [family's result bounds](tests/spec/families/member-bounds/)
under its own parameter bounds and where clauses. For example,
`type Map<K>: Lookup<K::Id> where K: Key` can use the associated type
`Id` from `Key`. The clause applies only to `Map`.
A [family equality](tests/spec/families/member-bounds/borrow.rs) that
borrows `Self::Word` for `'a` can use the family's own `Self::Word: 'a`
clause. Reject the equality if that [bound is missing](tests/spec/families/member-bounds/borrow-reject.rs)
and no other premise proves it.

Use the enclosing impl's equalities together with the family's own bounds.
For example, [`T: View<Item = u8>`](tests/spec/families/sized-equality.rs)
proves that a family defined as `T::Item` satisfies its default `Sized`
requirement even if `View` permits unsized items.

Apply those equalities inside composite results as well. For a
[family returning `(X::Out, u16)`](tests/spec/families/tuple-result.rs),
the family's own `X: Slot<Out = u8>` determines the first element.
Use the resulting pair both when checking `Copy` at the definition
and when a caller uses the selected type.

Apply the pinned rules for required where clauses on GAT declarations, including
requirements inferred from method uses, their intersection across multiple uses
and propagation through associated result bounds. Do not assume every GAT needs
`Self: 'a`, or omit a required clause because the current impl happens to work.
Use the retained typed signatures and contracts to compute these requirements.
For `fn view<'a>(&'a self) -> Self::View<'a, Self::Id<u16>>`, the
[projected argument](tests/spec/families/required/projected-argument.rs)
outlives the borrow. The declaration of `View<'a, T>` therefore requires
both `Self: 'a` and `T: 'a`.

A projection outlives a lifetime when every input of its application does, even
when no bound states it. Apply this in impl headers and associated definitions
as well as in bodies, including a family application whose Self is itself a
projection, such as `<<N as Divide<M>>::Output as Size>::Storage<T>`.

In a [higher-ranked requirement](tests/spec/contracts/quantified-projection-lifetimes/),
`for<'a> View<&'a Self>` can require a projected field to outlive
every choice of `'a`. When each input to the projection is `'static`,
the field meets that requirement. A borrow valid for one call
does not establish it for every lifetime.

Normalize each demanded family application with its own complete substitutions
and proof environment. Repeated applications may share structural work; a result
from one family argument or caller must not authorize another. Associated outputs
remain non-injective. In a generic body, passing `M::Value<E>` to a
parameter `M::Value<T>` can identify `T` as `E` while both uses retain
the same abstract family and parent. A different parent cannot supply
that argument, and a concrete implementation whose output is always `()`
leaves the input unknown
([examples](tests/spec/families/rigid-inputs/cases/lowir/)).

[Borrowed results](tests/spec/families/borrowed-results/) can be used
before all the inputs to a family are known. A method call or field
access can rely on the record type of a uniquely matching implementation
while a later annotation still determines a numeric parameter. Check the
implementation's bounds after inference and keep the receiver's lifetime
on the result.

A family application's declared bounds hold wherever its
application requirements do, without becoming premises of the scope. Like
premises, they take precedence over impl headers: a blanket impl whose header
also matches the rigid application does not normalize the outputs of a trait
those bounds already implement. An unused generic definition still has to
establish its result contract. Associated type defaults and inherent associated
types remain outside the pinned stable profile. See
[associated types](../doc/rust-reference/src/items/associated-items.md#associated-types).

### Opaque types and capture

Support argument-position `impl Trait` as an anonymous generic parameter, with
its proper call-site generic argument rules. Support return-position `impl Trait`
in free/inherent functions and trait methods. Give each opaque declaration its
own identity and checked hidden concrete type; callers use the published bounds.
A matching hidden representation does not make two opaque declarations equal.
Return values must establish one compatible hidden type and satisfy its declared
bounds through ordinary body typing.

Use the [public bound](tests/spec/opaque/bound-inputs/element.rs)
of an opaque receiver to determine the argument coercion, even for a
projected return type. In the defining body, prove the result's bounds
before defaulting a [literal inside a constructor](tests/spec/opaque/bound-inputs/hidden-literal.rs).
A [higher-ranked bound](tests/spec/binders/argument-coercion/reborrow.rs)
opens a fresh lifetime for each call. Reborrow a mutable argument as shared
for that call and permit a later write when the borrow has ended.

A [default argument that uses `Self`](tests/spec/opaque/default-self/)
refers to the result itself. In `fn key(n: u32) -> impl Pair`, the
bound `Pair<Rhs = Self>` lets callers pair two results of `key`.
A result of a second function with the same bound has a different
identity. When proving the definition and selecting a concrete method,
replace both occurrences of the result with its hidden type. Apply
the same rule inside tuple arguments and respect an explicit `Rhs`.

Two calls to [the same producer](tests/spec/opaque/default-self/borrowed-direct.rs)
can capture different input lifetimes. Preserve each call's own borrows
when selecting the concrete method. This applies when the operand lies
inside a tuple and when a generic argument carries a borrow. A difference
in the producer or its input element type still matters.

An [adapter](tests/spec/opaque/item-borrows/borrow.rs) can require
`R: Read<Item = &'a T>` while the caller is still inferring `T`.
Use the producer's public `Read` bound during lookup. Once inference
settles, check the associated equality and the adapter's `Copy`
requirement. The [copied value](tests/spec/opaque/item-borrows/scope.rs)
can outlive its source. The [reader](tests/spec/opaque/item-borrows/late.rs)
retains the source borrow until the call.

A [nested iterator-like result](tests/spec/opaque/nested-pairs/) can
hide a chain of pairs. The public item bound still checks the lifetimes
of both inputs at each step. An unrelated shorter input cannot supply
the advertised borrow, and a generic input cannot become static.

A [generic constructor](tests/spec/opaque/adapter-inputs/value.rs)
can supply the hidden type. Use the declared trait bound to infer its
remaining arguments. For example, `impl Value<u8>` constrains `T` in
`Producer<T>` when `Producer<T>` implements `Value<T>`. A captured
lifetime does not prevent a caller from matching a type parameter
in a direct public bound. Check the complete bound afterwards.

An [unsuffixed literal](tests/spec/opaque/numeric-results/) can be
the hidden type. For example, if only `u16` implements `Number`,
returning `31` from `fn sample() -> impl Number` selects `u16`.
Apply the declared bounds before numeric fallback. When several integer
types remain possible, the default `i32` must satisfy every bound.

Compare [anonymous method inputs](tests/spec/opaque/method-equalities/)
under the trait's associated equalities. When an implementation repeats
`impl Feed<Item = Self::Part>`, the selected definition of `Part` also
fixes the anonymous parameter's item type. The method cannot demand
another item type.

A declared associated type can determine the hidden type's missing
argument. If a blanket implementation also matches the hidden type's
shape, check its premises before deciding which result to use
([example](tests/spec/opaque/competing-headers/cases/lowir/inferred.rs)).
A constant result leaves the argument undetermined. Check the selected
implementation's bounds after inferring the argument.

At a call site, use an explicit associated equality on an opaque result
to infer a captured argument. In the [tag example](tests/spec/opaque/capture-equations/cases/lowir/tag.rs),
the consumer requires `View<u8, Tag = u16>` and the producer declares
`impl View<I, Tag = T>`. These bounds determine `I` and `T`. Omitting
`Tag = T` or returning a constant tag leaves `T` undetermined.

An opaque operand's declared result can also determine a method's
type argument. In [this pair](tests/spec/opaque/operand-equations/cases/lowir/pair.rs),
`after(sep, second)` supplies the output type needed by `and`.
Keep bounds for different inputs of the same trait distinct
([ambiguous tag](tests/spec/opaque/operand-equations/cases/lowir/ambiguous.rs)).

The [expected method result](tests/spec/opaque/receiver-results/cases/lowir/receiver.rs)
can determine a type parameter of the opaque receiver through its
declared associated equality. Match the trait arguments too. A
[blanket implementation](tests/spec/opaque/receiver-results/cases/lowir/blanket.rs)
of `Tag<u16>` cannot determine a type exposed only by `Tag<u8>`.

An equality such as `Output = Maybe<F::Output>` lets a
[method call](tests/spec/opaque/optional-results/cases/lowir/nested.rs)
on the result constrain the element type before all of `F` is known.
Resolve `F::Output` under the caller's bounds and check the element
type and its [borrow lifetime](tests/spec/opaque/optional-results/cases/lowir/escape.rs).

A later method argument can infer the generic argument of the function
that produced the opaque receiver. Use the public trait bound to connect
those inputs, even across an [adapter call](tests/spec/opaque/receiver-inputs/chained.rs).
Check the full bound, including associated type projections, when the
arguments are known.

In [this input](tests/spec/opaque/anonymous-equalities/nested.rs),
`impl Source<Item = impl Value>` introduces two anonymous parameters.
The caller chooses the source, whose `Item` fixes the second parameter.
Check the `Value` bound for that item. An associated equality can in turn
contain another such equality. A positional argument such as
`impl Source<impl Value>` cannot introduce the inner parameter.

In this [parser call](tests/spec/opaque/projected-inputs/project.rs),
the method's input fixes the stream type, and the expected result fixes
the error type. Normalize `Input::Slice` from the public parser bound
using that stream. A caller cannot request a different slice type or
extend its lifetime.

The same inference applies to a [forwarded opaque result](tests/spec/opaque/forwarded-inputs/direct.rs).
If the declared result is `impl Produce<T>` and the returned call produces
`impl Produce<U>`, the shared trait bound can determine `U`. Check the
producer's requirements on that argument and the caller's full return
contract.

A [forwarder](tests/spec/opaque/forwarded-equations/cases/lowir/direct.rs)
may also fix the producer's type arguments through public equations
such as `Output = u8` and `Error = E`. Apply the same rule to a
[structured result](tests/spec/opaque/forwarded-equations/cases/lowir/nested.rs).
An equation omitted from the producer's public bound cannot supply
an argument.

For a [pair of opaque values](tests/spec/opaque/primitive-results/cases/lowir/pair.rs),
a public `Output = u8` determines a type argument of `pair`. The enclosing
return type can determine the error type of both operands later. Reject
[an incompatible error type](tests/spec/opaque/primitive-results/cases/lowir/wrong-error.rs).
When the returned call supplies a different error type from the one
promised by `impl Parser<..., Error = E>`, report the mismatch at the
declared return bound. Inserting another adapter inside the call must
leave that location unchanged.

Implement edition-2024 generic capture and explicit `use<...>` capture bounds
under the pinned rules. Preserve type, const and lifetime capture, including
nested binders and implicit trait Self. Diagnose excluded captures and malformed
capture lists. Hidden types become available to concrete layout, destruction and
lowering only through the checked defining context and complete substitutions;
they must not leak back into generic caller inference.

Type-alias `impl Trait`, local/field opaque type syntax and unstable associated
opaque definitions are not part of this stable profile. Async opaque state and
closure construction remain later assignments. Exercise opaque results first
with ordinary structs, references and user traits. See
[`impl Trait` and capture](../doc/rust-reference/src/types/impl-trait.md).

### Variance and generic destruction

Extend the existing variance, outlives and destruction machinery to the new
binder, family and opaque identities. Reuse declared field structure for variance
and checked normalized storage for execution. Keep covariance, contravariance
and invariance distinct, and preserve nested callable binder depth. A projection
or opaque result is not a structural promise about its inputs.

Complete generic drop checking for the supported safe source profile. Retain the
required lifetime/type dependencies of actual owned storage and selected drop
behavior through family normalization and hidden-type substitution. Preserve
initialization, conditional cleanup, borrow validity and destruction order from
earlier stages. Check outlives requirements in the actual caller environment,
including for inputs erased by normalization.

When a [temporary receiver](tests/spec/dropck/temporary-receivers/tail.rs)
produces an opaque value, run the value's destructor before ending
its borrow of that receiver. A value stored beyond the statement
still needs a valid borrow for its entire lifetime.

Library hooks such as PhantomData and UnsafeCell, unstable `may_dangle` promises,
unsafe operations and trait-object destruction are separate responsibilities.
Do not require them implicitly in the first safe generic controls. The existing
[variance rules](../doc/rust-reference/src/subtyping.md) remain authoritative for
the supported constructors.

When an aggregate needs destruction, follow its owned fields through
[nested tuples](tests/spec/dropck/opaque-tuple-nested.rs). A public
opaque field can keep its captured lifetime live even when it promises
`Copy`. Compare [the same borrow without a destructor](tests/spec/dropck/opaque-tuple-valid.rs)
and [a plain reference](tests/spec/dropck/opaque-tuple-shared.rs).

## Command-line interface

```text
rustgm --emit-generic-semantics [--cfg OPTION]... [--edition=2024] [-o OUTPUT] [SOURCE|-]
rustgm --emit-lowir [--cfg OPTION]... [--edition=2024] [-o OUTPUT] [SOURCE|-]
```

Use PA11's input and output options. The inspection command reports
retained typed facts. Keep PA19 and PA20's existing inspection formats.
Use the complete proof and lowering pipeline in LowIR mode.

## Output format

Begin the inspection with `generic-semantics 1`. Use the following records.

- First come PA19's type, definition, owner, parameter, predicate, implementation,
  dispatch and pending lifetime records, then PA20's associated member, constant
  and normalization records. Quantified predicates use `forall=<quantifier-id>`
  in place of an ordinary predicate. Type rows expose opaque identities with
  their complete mixed capture arguments and projections with separate family
  arguments. All identifiers retain their typed arena identity.
- `quantifier <id> regions=<count> <predicate>` records each canonical quantified
  clause in arena order. Bound lifetime spelling follows the existing type view;
  binder depth and slot distinguish local names from enclosing captures.
- `family def=<id> captures=<count> regions=<count> complete=<bool>` introduces
  a family, sorted by definition identity. Its `family-bound def=<id> index=<n>
  <clause>` and `family-region def=<id> index=<n> longer=<region>
  shorter=<region>` rows retain contract order. Parent captures and total
  lifetime slots are separate counts; ordinary parameter rows supply type and
  const parameter identities and kinds.
- `opaque <id> owner=<def> source=<file>:<node> application=<type> hidden=<type|->
  role=<trait-result|defining-result> storage-proof=pending` records each opaque
  declaration in identity order. `opaque-bound id=<id> index=<n> <clause>` keeps
  the published bound order. The application type contains exactly the selected
  edition-2024 or precise captures. A retained hidden type is private defining
  evidence, not permission for a caller to equate it with the public identity.
- `opaque-body-result def=<id> type=<type>` records the private body result,
  sorted by defining function. `opaque-implementation owner=<impl> id=<opaque>
  type=<type> parent-regions=<count> regions=[<region>,...]` records a proved
  trait-method override template, sorted by impl owner and opaque identity.
  Its ordered region map translates trait method slots into template coordinates.
- `proof <id> body=<file>:<node> source=<file>:<node> pending` introduces a
  retained proof in insertion order. Its ordered `proof-source`, `proof-scope`,
  `proof-owned`, `proof-block`, `proof-relation` and `proof-type` rows preserve
  source indices, parent scopes, universal counts, scope depths, half-open owned
  lifetime intervals, restoration blocks, equalities/outlives and type-outlives
  debts. Scope zero is the body root; nested scopes have explicit parents.
  Block `aliases` and `source` flags describe restoration, not new assumptions.
- `eof <counts>` ends the full view. Counts extend PA20's totals in this order:
  `quantifiers`, `families`, `family-bounds`, `family-regions`, `opaques`,
  `opaque-bounds`, `hidden-types`, `opaque-body-results`, `opaque-implementations`,
  `proofs`, `proof-scopes`, `proof-blocks`, `proof-sources`, `proof-owned`,
  `proof-relations`, `proof-types`. Each counts its matching records;
  `hidden-types` counts opaque records with a non-dash hidden value.

Numbers are decimal, booleans are `true`/`false`, and list commas have no spaces.
Order the records deterministically. The `pending` marker denotes an obligation
that the complete region, loan, or storage proof must still check before LowIR.

The supplemental `--emit-lowir` lane proves complete region, ownership,
destruction and layout obligations before emitting the existing LowIR contract.
Build and run executable examples through CPPGM using the PA11 procedure.
Implement Rust frontend phases within your compiler. Success exits 0 with newline-terminated stdout and empty stderr. Diagnosed
rejection exits 1 with empty stdout. Panics, signals, timeouts and exit 86 are
implementation failures, never accepted negative outcomes.

## Implementation and performance

Reuse the parsed syntax, canonical type graph, binder substitution and lifetime
proof machinery. Represent quantified clauses explicitly, binding both subject
and predicate inputs. Ordinary goals must retain their existing fast path; do not
copy or rescan whole caller environments for each quantified application.

Keep universal proof, assumption instantiation and opaque reveal as distinct
operations. Scope-aware cache keys include the full environment, mode and binder
identity. Pending work retains its exact continuation and owned allocations.
Successful structural sharing never shares caller permissions. Traverse recursive
obligations iteratively with charged work and diagnosed limits; unfinished or
cycle-cutoff answers are not completed negative evidence.

When testing efficiency, vary binder depth, the number of quantified
premises, the number of independent callers, and repeated generic or
opaque applications.

### Debugging quantified proofs

Compare two uses under one binder with a use under a fresh binder. Check
which lifetimes are shared and which proof owns each relation. Try a failed
candidate before a successful one and reverse their search order. Discarded
probes must leave the selected evidence intact. When inspection differs,
start with the first changed `proof-scope` or `proof-owned` record.

This release deliberately rejects three proofs accepted by pinned rustc.
Compare the [raw environment premise](tests/spec/assoc-bounds/certified-premises/raw-environment-premise.rs)
with a caller-lifetime premise, the [projected supertrait key](tests/spec/assoc-bounds/elaborated-premises/elaborated-projection-argument.rs)
with a concrete key, and the [conditional method with its own bound](tests/spec/assoc-bounds/projection-conditions/cond-method-bound.rs)
with a method without that bound. Keep these limits local to the stated
proofs. Each control still needs its ordinary proof.

## Run the tests

Run the PA21 test target from the repository root.

```sh
make -C pa21 test
```

[The manifest](tests/manifest.json) selects generic inspection and
executable LowIR cases. Pair successful cases with nearby failures to
check that the compiler enforced the intended lifetime, capture, or
conformance rule. Use the
[PA11 backend procedure](../pa11/README.md#run-the-tests-and-an-executable)
to run executable examples.

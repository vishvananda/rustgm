# RustGM Programming Assignment 20 — Trait solving

Build on [PA19](../pa19/README.md) to resolve associated items, normalize
types, and check the coherence of trait implementations. Use Rust 1.98.0,
edition 2024, on Linux x86-64 with aborting panics, checked arithmetic,
and disabled debug assertions.

## Required implementation

PA19 supplies trait identities, methods, dispatch and basic bounds. PA20 completes
associated items, normalized trait obligations and coherence using that machinery.
An inventory entry or a matching impl header alone never proves an operation valid.

### Associated types and their contracts

Support required associated type declarations and their implementation definitions,
qualified projections such as `<T as Trait<Args>>::Item`, and unambiguous shorthand
paths. Validate member identity, visibility, arity and complete mixed arguments;
the same member name in another trait does not supply evidence. Check missing,
extra and conflicting definitions even when no executable root uses the impl.

Retain result bounds separately from assumptions about Self and the trait's inputs.
Support the profile's Sized, Copy, Clone, user-trait and outlives requirements,
including inherited contracts and associated equalities. An impl must establish
the promised result under its actual parameter environment. A caller can use that
promise only after proving the parent trait application. A requirement on an
associated result does not imply the same requirement on its inputs.

Normalize each element of a composite result before checking its storage.
For [`type Result = (T::Out, u16)`](tests/spec/associated-types/equality-formation/tuple-result.rs),
the impl's `T: Slot<Out = u8>` proves that the first element is sized
and that the pair is `Copy`. If `Slot` allows unsized outputs,
[`T: Slot` alone](tests/spec/associated-types/equality-formation/tuple-result-unproved.rs)
leaves the first element's size unproved.

Check the types written in [associated equalities](tests/spec/associated-types/sibling-borrow.rs)
at the declaration. In `type View: Values<Item = &'static Self::Word>`,
the reference requires [`Self::Word: 'static`](tests/spec/associated-types/sibling-borrow-reject.rs)
even when the trait has no implementations.

The same check applies to a [function's own bounds](tests/spec/associated-types/equality-formation/unbounded.rs).
For `View<Item = &'static U>`, prove
[`U: 'static`](tests/spec/associated-types/equality-formation/static.rs) from
the function's premises. Normalize [sibling projections](tests/spec/associated-types/equality-formation/sibling.rs)
with known equalities before checking references or nested types such as
[`Packet<Self::Word>`](tests/spec/associated-types/equality-formation/copy.rs).
A reference to a [container of projected values](tests/spec/associated-types/equality-formation/projected-borrow.rs)
can lend a value for the lifetime of that borrow.

In a [default method](tests/spec/projections/member-promise/), a declaration
`type Entry: Row<Item = T>` lets a bound on `<Self::Entry as Row>::Item`
supply that same bound on `T`. Use it when looking up methods on `T`.
It gives no permission to call those methods on another parameter.

A callee type parameter that only an associated equality determines, as `U` in
`fn record<M, U>(m: &M) where M: Measure<Unit = U>`, is inferred at each call
from the normal form of `<M as Measure>::Unit`, through the caller's premise or
the selected implementation, even when the call's result is already known. A
parameter inside a structured result, as `E` in `Item = &'a Pair<E>`, `[E; 2]`
or `(E, u8)`, is fixed by unifying that structure with the normal form.
Equalities chain: the subject of one may be a parameter that another fixes, as
`G` in `P: Elem<Item = G>, G: Elem<Item = Opt<N>>`, in either clause order. The
projection's inputs may name the call's own lifetime arguments, as `'b` in
`F: Call<&'b u8, Out = X>`, or another projection, as in
`F: Call<Self::Output, Out = X>`. A caller premise normalizes every application
whose parent trait it proves: matching it equates the call's lifetimes with the
premise's, and those equalities remain region obligations of the call. The
inferred argument must still meet the callee's other bounds, and one parameter
cannot take two distinct caller results
(`tests/spec/projections/equality-arguments/`).

An [inferred collection](tests/spec/projections/collection-inputs/empty.rs)
can have a bound `C: Store<Self::Item>`. If the source already supplies
a tuple containing a slice, a later insertion can coerce an array borrow
to that slice while the element type is still open. Check the lifetime
of [each inserted borrow](tests/spec/projections/collection-inputs/short.rs).

A [constant array](tests/spec/projections/collection-inputs/constant.rs)
of static references may supply a shorter borrow through an associated
equality. That equality cannot extend the lifetime of a
[local input](tests/spec/projections/collection-inputs/escape.rs).

A method bound can contain a projection in a trait argument.
In the [drain example](tests/spec/projections/method-inputs/drain.rs),
the implementation sets `Self::Item = T`. The bound
`C: Consumer<Self::Item>` therefore supplies `C: Consumer<T>` when
the method calls `bridge`. Use the same implementation to determine
`C::Result`. A consumer for a different input type cannot satisfy
the call, even if it has the same result type.

A call can [infer a type argument](tests/spec/projections/linked-input/pair.rs)
from an operand and immediately use it in another bound. Once the operand
identifies `O` in `O: Split<I::Item>`, use the selected implementation to
interpret both `O::Left` and `O::Right`. Each result still needs the
required `Store` implementation.

When [a projected type in an impl header](tests/spec/projections/header-results/associated.rs)
depends on another equality, use all the information from the match.
For example, `F: Transform<T, Output = U>` determines `U`. That lets
you interpret `C::Value` through `C: Sink<U::Element>`. Check the
selected implementation's bounds and its promised result equality.
A fixed replacement such as `u16` still needs evidence that it equals
the required `C::Value`.

An [implementation header](tests/spec/projections/array-header-arguments/)
can name the associated type of its parameter. In
`impl<A: Array> Make<A::Item> for Rows<A>`, a known item can fix the
element of `Rows<[_; 1]>` when `[T; 1]` implements `Array<Item = T>`.
Check the resulting implementation and all its bounds. A different
array length still needs its own implementation.

When the first argument fixes `S` in a [call](tests/spec/projections/borrow-arguments/)
to `fn accept<S: Values>(&S, &S::Item)`, use that choice to check the
second argument. A value of type `&&S::Item` can then coerce to
`&S::Item` whether the caller infers `S` or writes it explicitly. The
caller still needs evidence that an unrelated element type matches.

In a call taking `&C` and `C::Item`, allow a [shared borrow inside a wrapper](tests/spec/projections/borrow-arguments/wrapped.rs)
to shorten covariantly in either argument order. A [mutable reference](tests/spec/projections/borrow-arguments/wrapped-mut-reject.rs)
to `C` keeps its referent invariant. A result cannot
[outlive the source of the borrow](tests/spec/projections/borrow-arguments/wrapped-escape-reject.rs).

When a [method](tests/spec/projections/method-equalities/) requires
`F: Feed<Item = Self::Part>`, an implementation can repeat that equality.
If it defines `type Part = Self`, both spellings supply the same result
for `F::Item`. Use that result when comparing signatures. An implementation
that requires a different item type adds an invalid restriction.

An associated constructor can name a projection with a freshly inferred
trait lifetime. Once that lifetime and the caller's lifetime must outlive
each other, both uses of the same projection share its outlives bounds.
The source borrow must still last as long as the value stores it
(`tests/spec/projections/constructor-lifetimes/`).

Definition-time bound classification also examines the associated equality's
result. A nested nonempty function-pointer lifetime binder defers satisfaction
of that equality until use, even if no lifetime escapes the callable. Such a
declaration grants no proof to callers; incompatible equalities still reject
when demanded. PA19 owns the corresponding subject and trait-argument rule.

When two inherent impls define a method with the same name, compare
their [receiver types](tests/spec/projections/overlap-projections/).
For example, a view holding `&T` cannot be the same type as a view
holding `&mut U`. An associated type in a default argument can
remain unknown when the rest of the header proves the two disjoint.
Reject duplicate methods if the headers can still overlap.

A method receiver may be an [aliased view](tests/spec/projections/aliased-views/)
with a projected default argument. When an associated result identifies
the view, use its storage type to determine the element and select the
method. A change in dimension must preserve the original borrow.

An [input view](tests/spec/projections/view-inputs/) can have a
default argument such as `<ViewRepr<&'a i64> as Storage>::Elem`. Resolve
the associated type under the input lifetime when forwarding the view
to a generic call. The element type can be concrete even while the
reference has a lifetime bound by the signature. When a method takes
the view [by value](tests/spec/projections/view-inputs/by-value.rs),
use that element type for both the parameter's storage and the call,
even if the method has no type parameters.

An [associated type bound](tests/spec/projections/member-inputs/)
can use another associated type as an input. With
`S::Pending: Replace<S::Elem, Output = S>` and `S::Elem = R`, a call
through `Replace<R>` must still return `S`. Without the output equality,
the call alone cannot justify returning `S`.

Resolve the [type before `::`](tests/spec/projections/constructor-prefix/)
using the caller's associated type equalities. If the last argument of
`Row<S, D>` defaults to `S::Item` and the impl requires
`S: Store<Item = A>`, `Self::create` sees `Row<S, D, A>`.
The constructor still needs its own bounds on `S` and `D`.

The expected type of a [method call](tests/spec/projections/method-outputs/)
can determine a trait argument. For example, suppose `View<A>` has a
single implementation of `Change<B>` and it defines `Output = View<B>`.
If the caller expects `View<u8>` from `change()`, infer `B = u8`.
The call still needs to satisfy the impl's bounds. When different
impls are possible, the associated output alone cannot choose one.

For [a call through the trait](tests/spec/projections/method-outputs/semantics/),
`Source::read(&source)` infers `Self` from its argument. A caller bound
`S: Source` then supplies `S::Item` even inside a result such as
`Packet<Self::Item>`. Apply the same rule in semantic listings. A unique
bound can determine the trait's other inputs. Two applicable bounds
with different inputs still require a choice from the caller.

For [a function taking only `S::Item`](tests/spec/projections/member-inference/semantics/),
the item cannot determine `S`, even if only one type implements `Source`.
If `receive<S: Source>(item: S::Item)` returns `S`, discarding its result
still leaves `receive(1)` ambiguous. An explicit type argument, a separate
parameter such as `&S`, or an expected result of type `Sensor` can fix
`S`. Check the item against the associated type once `S` is known.

Use a [method’s bounds](tests/spec/projections/method-premises/)
in its body after resolving projections. Suppose `Holder<T>` implements
`Storage` with `Item = T`. A method that requires `Self::Item: Duplicate`
can call `Duplicate` methods on the stored `T`. A bound on a different
associated type applies only to the type that member selects.

Keep the lifetime bounds implied by [borrowed types in impl headers](tests/spec/projections/borrowed-header/)
when normalizing projections. Suppose the default argument for
`Row<S>` is `S::Item`. If `S: Storage<Item = A>`, an input
`&'a Row<S>` implies `A: 'a`. This holds for both the receiver type
and a trait argument. A different lifetime still needs its own proof.

A default argument can be a projection in the impl's
[receiver type](tests/spec/projections/default-receivers/). For
`struct Bucket<S, A = <S as Storage>::Item>`, the bound
`S: Storage<Item = A>` in an impl of `Bucket<S>` establishes that
`Self` is `Bucket<S, A>`. Apply the same equations to the receiver
and its target when checking the signature.

Parameter-default eligibility uses the original bound before projection
normalization. An erased lifetime still defers that bound, while a lifetime
introduced by the normalized result does not. Type/const default subjects are
indexed from normalized clauses separately. `tests/spec/default-requirements/`
checks both directions and keeps actual uses subject to the complete bound.

Normalize projections through aliases, nominal fields, callable signatures,
method contracts and demanded bodies. Preserve declaration-time formation and
lifetime obligations even if the resulting type no longer mentions their inputs.
Keep retained declaration field types available for variance while layout consumes
normalized storage. Associated equality is not injective: equal output types do
not establish equality of Self or any trait argument. An associated equality
whose subject still holds inference variables, such as `<E<?X> as It>::Item ==
u16` from a blanket implementation's condition, infers them through the member
of the only implementation header that can match that subject; ambiguous headers
and a differing member still reject. A subject whose trait input is itself a
projection, such as a flattened iterator's
`<<I as Iter>::Item as IntoIter>::Item` while its element is an open integer,
leaves the member to ordinary normalization. A selected implementation's member
that names a header variable only a projection premise determines, as `T` in
`impl<'a, T: 'a + Copy, I: Iter<Item = &'a T>> Iter for Copied<I>`, takes that
premise's own normal form, so `next` on a `Copied` chain over open integers
yields the slice's own integer before `+=` or an `Iter<Item = u8>` bound fixes
it. That normal form may itself still be open: through a blanket
`impl<I: Source> IntoSource for I`, `B` in `impl<B, P: Out<Value = B>> Source
for Wrap<P>` is the caller's open `T` of `P = (T,)`, which an
`IntoSource<Item = Big>` bound then fixes, and a bound the premise's own
type cannot meet rejects (`tests/spec/projections/member-inference/`).

In [nested pairs](tests/spec/projections/nested-pairs/), the rule
`A: Sequence, B: Sequence<Item = A::Item>` uses the left input twice.
After proving the two trait bounds, reuse the left proof when checking
the equality in the same context. Both a borrowed item and a copied
value can pass through many pairs. Keep the lifetime requirements
of the copying implementation and reject a mismatched final item.

A [forwarded item](tests/spec/projections/forwarded-items/) can also pass
through a receiver that an equality determines. For example, if
`I::Item: IntoValues<Iter = U>` fixes `U`, use that receiver to resolve
`U::Item` before defaulting a literal. A call requiring `Item = u16`
can then infer a nested integer's type. Reject an explicit `u32` there.
This works in either direction. When the first source forwards
`U::Item`, the second one can determine a type argument missing
from a fieldless enum variant in the first source.

Use the same rule when the caller supplies a tuple with an open element.
For example, `impl<O, A: Alignment, S> Invariants for (O, A, S)` may define
`type Align = A`. If a method requires `I: Invariants<Align = Aligned>`
and the receiver supplies `I = (u8, ?A, bool)`, that member fixes `?A` to
`Aligned`. Check the impl's bounds after inference. Two applicable impls
with the same member leave the choice ambiguous
(`tests/spec/projections/tuple-inference/`).

In [a method on a nested field](tests/spec/projections/nested-receivers/),
`T: Table` can imply `T::Row: Row` and then
`<T::Row as Row>::Cell: Field`. Use this last bound to check the
method's projected input even if the caller did not spell out the
intermediate bounds. The field's `Item` remains abstract unless a
separate equality fixes it.

A function can forward an operand with a known associated result such as
`F: Call<&'a u8, Output = (&'a u8, E)>`. Instantiate the callee's lifetimes
before matching the tuple or nominal result with that member. This fixes
`E` even when the call returns only `E::Mapped`. Check the resulting bounds
on `E` as usual (`tests/spec/projections/structured-results/`).

A projection on a caller parameter whose parent no premise names, as
`<T as KeySizeUser>::KeySize` under `T: Wrap` with `trait Wrap: InnerUser` and
only `impl<T: InnerUser> KeySizeUser for T`, takes the one applicable impl's
member once that impl's conditions follow from the premises. A function body
normalizes its parameter and result types this way in its own environment, also
below a reference, field or aggregate. The member may itself be a projection,
even of the same trait, as crypto-common's
`type KeySize = <T::Inner as KeySizeUser>::KeySize`. A premise naming the
parent, written or inherited from a supertrait, precedes the impl and keeps
the projection rigid. A condition the premises cannot prove rejects
(`tests/spec/projections/blanket-normalization/`).

The same body normalization applies to a projection on a nominal type that
still names parameters, such as `<Wrapper<T> as BlockSizeUser>::BlockSize`
below a slice. A closed subject normalizes where the type is written, but this
one waits for the body, whose premises prove the impl's conditions. digest's
`CtOutWrapper` forwards `&[Block<Self>]` to its inner core's
`&[Block<T>]` this way. The impl may name the wrapper or apply to it as a
blanket impl. A different member, an unprovable condition, or a premise
naming the wrapper's parent, which keeps the projection rigid, rejects
(`tests/spec/projections/nominal-normalization/`).

The receiver can also be an array, tuple or reference. For example,
if `impl<T: Element> Element for [T; 2]` defines `Word = T::Word`, a
function taking `&[Cell<<[T; 2] as Element>::Word>]` can return that
slice as `&[Cell<T::Word>]`. Prove the implementation's conditions
and respect an explicit bound on the receiver itself
([`structural-normalization`](tests/spec/projections/structural-normalization/)).

When [a function input](tests/spec/projections/forwarded-inputs/)
projects a member of another associated type, follow forwarding
definitions through the selected implementations. For example,
`<&str as Encode>::Output` may forward to `<&[u8] as Encode>::Output`.
Check the lifetime of each shared input and the resulting argument
type at the call.

In [a forwarding implementation](tests/spec/projections/shared-self/),
`Trait::method(self, &local)` may infer a shorter shared reference as
`Self` when both arguments must have the same type. An associated
output spelled with static arguments can normalize to an owned value.
Reject a return that would let the reference to `local` escape.
For [two shared inputs](tests/spec/selection/shared-referents/compare.rs)
of type `&Self`, the caller can also supply two `&&u8` values whose
inner lifetimes differ. Infer a common borrow for the call. A returned
reference still needs both inputs to live for its declared lifetime.
An exclusive `&mut Self` keeps its referent invariant.

A [record literal](tests/spec/projections/record-literals/) can name
its struct through a supertrait's `Self::Record` or a parameter's
`T::Record`. Normalize that path with the same bounds as a type
annotation. Check field values against the resulting type arguments
and lifetimes. If the associated type stays abstract, the field names
alone cannot determine the struct.

Inside a generic trait implementation, `Self::Member` normally resolves to
the implementation's selected type. A trait method's bound can imply the
implementation's own trait, directly or through a supertrait, as
`Self: MappedGenericSequence<T, U>` does in generic-array 0.14's
`inverted_zip`. Compare the signature and clauses with the member still
abstract. An [explicit projection](tests/spec/contracts/member-requirements/lowir/projected-parameter.rs)
can match `Self::Member`. Writing the selected type in its place can make
the [signature incompatible](tests/spec/contracts/member-requirements/lowir/selected-parameter.rs)
(E0053) or a clause stronger than the trait promises (E0276).

Keep the same `Self::Item` inside a parameter, a bound on
`Packet<Self::Item>` and a [return type alias](tests/spec/contracts/member-requirements/lowir/aliased-result.rs).
If `Extract<P>` names `<P as Unpack>::Value`, expanding
`Extract<Packet<Self::Item>>` must give the same result as
[writing the projection directly](tests/spec/contracts/member-requirements/lowir/qualified-result.rs).

Check the [body](tests/spec/contracts/member-requirements/lowir/assumed-supertrait.rs)
under the bounds the implementation method declares. With the same
`Self` bound, it cannot treat a parameter of type `Self::Member` as the
selected type without proof of equality. If it
[omits the bound](tests/spec/contracts/member-requirements/lowir/omitted-parent.rs),
the signature still owes the trait's contract, but the body can select
the implementation's definition. If the bounds supply two applications
of the same trait with [different arguments](tests/spec/contracts/member-requirements/lowir/ambiguous-parent.rs),
the shorthand is ambiguous.

An impl for `&'a u8` is generic in `'a`. The same rule keeps
[`Self::Item`](tests/spec/contracts/member-requirements/lowir/reference-projected.rs)
abstract in its [method signature](tests/spec/contracts/member-requirements/lowir/reference-selected.rs)
and [body](tests/spec/contracts/member-requirements/lowir/reference-body.rs)
when the method assumes a subtrait of the implemented trait.

Support inherent associated type aliases on concrete closed owners when the
source enables `inherent_associated_types`. A type and function of the same
name in one impl conflict. Distinct owners can use the names independently.
Generic owners, generic or lifetime-bearing members, and extra owner or
member conditions are beyond this subset. See the Rust Reference on
[associated types](../doc/rust-reference/src/items/associated-items.md#associated-types).
PA21 handles generic associated type families and higher-ranked bounds.

### Associated constants

Support required trait constants, default trait values, impl overrides and
inherent associated constants using the existing constant-expression language.
Resolve qualified and unambiguous shorthand uses through typed declaration and
selection facts. Default values and overrides retain distinct selected identities.
Do not implement constant lookup by rendering an associated path and reparsing it.
Associated constants share the member inventory with methods and never hide a
method from receiver lookup. Beside two impls of a trait with a constant,
`(map.0).conv().0` still selects the one impl of `Conv<T>` for the receiver and
settles `T` before the field read; with two such impls the type stays unknown
(`tests/spec/constants/member-lookup/`).

A [value path inside a trait impl](tests/spec/constants/impl-value-paths/)
can name an inherent constant that has the same spelling as a trait
method. For example, `Self::answer` denotes the constant even in the
body of `fn answer()`. To name the method as a function item use
`<Self as Properties>::answer`.

A private inherent constant can be used from its defining module.
Outside that module, consider a [visible trait constant](tests/spec/constants/member-lookup/private-fallback.rs)
of the same name. An [implementation for an unrelated type](tests/spec/constants/member-lookup/private-unavailable.rs)
does not grant access.

For an associated constant declared as `Self`, use the written receiver
as the expression type. A [call or later assignment](tests/spec/constants/inferred-self/by-use.rs)
can then fill in the argument of `<Cell<_> as Seed>::START`. Require a
unique applicable implementation once the argument is known. Reject an
[unresolved choice](tests/spec/constants/inferred-self/ambiguous.rs)
and a [receiver with no implementation](tests/spec/constants/inferred-self/missing.rs).

As in a free constant, an elided reference lifetime in an associated constant's
type is `'static` when its trait or impl has no lifetime in scope
(`tests/spec/constants/constant/lowir/elided-static.rs`).

A [static slice constant](tests/spec/constants/projected-slices/) of
type `&'static [<Self::Input as Source>::Item]` needs a static item type.
A bound on `Item`, including one inherited through a supertrait, can
prove this. When each projection has just one input, a static
`Self::Input` or a static `Self` also suffices. Check the override's
element type against the selected input's item type.

When a generic implementation [forwards a slice](tests/spec/constants/forwarded-slices/)
from `T::ITEMS`, use `T::Item: 'static` to check its initializer too.
The slice must still have the promised lifetime and element type.

As for PA19's inherent functions, a value path to an inherent constant leaves
its owner's omitted arguments open even where they have defaults, also in a
const argument such as `Encoder<{ Oid::MAX }>`. The one inherent impl with that
constant fixes them: for `struct Oid<const N: usize = 3>` and only
`impl Oid<4> { const MAX: usize = 4; }`, `Oid::MAX` is 4. Two applicable impls
are ambiguous. For a generic impl, the expected result can still supply
arguments. For instance, assigning `Fill::ARRAY` of type `[Slot<T>; N]` to
a field of type `[Slot<U>; K]` determines both `T` and `N`. An argument
absent from the result still needs another constraint. A type path, such
as `<Oid>::MAX` or an alias `type A = Oid;`, applies the defaults
(`tests/spec/constants/omitted-owner-arguments/`).

Try using an associated constant as an array length before calling any
function in its crate. Compare a type that inherits the default with an
implementation that overrides it. The selected value must already be
available when the array type is checked.

Validate declaration types and unused definitions; instantiate generic values in
the selected owner's complete argument environment. Share evaluation for repeated
demands of the same identity, diagnose dependency cycles and retain the existing
overflow and invalid-value rules. Preserve parameter bounds and lifetimes when a
selected value reaches an expression, initializer or supported type-level use.
General constant statements and const functions remain PA25 responsibilities.

Use selected values in constant patterns and range endpoints. Constrain their
types during body inference, then evaluate and check structural equality and
coverage after initializer typing. Values must be available before function
specialization: unused owner parameters are permitted, but parameter-dependent
initializers and opaque caller assumptions cannot supply a pattern value. Keep
the requesting body's complete bound and lifetime proof when reusing a value.

### Selection, inference and normalization

Use typed goals, explicit parameter environments and isolated candidate equations.
Caller parameters are rigid; inference variables may settle from ordinary call
arguments or result context. An unresolved candidate can remain possible during
lookup, but cannot authorize the completed body. Retrying after inference must
use the completed goal without retaining assignments from failed probes.

Check every compatible assumption. A blocked opaque equation must not hide an
independent complete match; two complete matches remain ambiguous. Unresolved
inputs cannot be chosen by ignoring an alternative. Method-name ambiguity remains
a lookup error: later call arguments or expected return types cannot choose between
different applicable methods. Selected lifetime equations remain obligations of
the caller's ordinary region proof.

When a generic receiver has nested wrappers, use the known wrapper types
to rule out incompatible implementations. A recursive implementation must
still prove its innermost bound, as in the
[recursive method calls](tests/spec/selection/recursive-walk/lowir/).

A trait method comparing two tuples can use a common, shorter lifetime
for independent reference fields. Preserve any unsolved integer types in
the other fields. If the method returns a tuple, a reference in its result
must still satisfy the caller's lifetime requirements
([tuple receivers](tests/spec/selection/tuple-receiver/)).

When a call takes `&mut C` and `C::Input`, the selected impl can give
`Input` a lifetime from `C`. A shared reference passed for that input can
borrow for the shorter lifetime. If the impl requires `'static`, the
argument must meet that requirement
([projected inputs](tests/spec/selection/projected-input/)).

An environment's premises hold at their normal form under its own associated
equalities. With `I: Iter<Item = A>`, the premise `I::Item: Dup` proves `A: Dup`
for calls, methods, nominal bounds and an associated type's declared bounds.
Under `R: Source<Item = u32>`, a member bound `View<Cell<Self::Item>>` on
`R::Results` and a premise `R::Results: View<Cell<u32>>` are one view, not two.
Associated type shorthand such as `A::Out` still names only bounds written on
the parameter (`tests/spec/projections/normalized-premises/`).

Qualified local projections may contain inference holes in Self and the trait's
type or const arguments. A unique header can refine those inputs while its own
premises remain pending, and its associated result shape can supply later type
constraints. Keep the selected parent proof and original application alive until
every condition completes. Defaults, including defaults involving Self, use those
same inference variables. Nested callable scopes preserve independent lifetime
slots through this process. See `tests/spec/selection/inferred-parents/lowir/`.

Normalize complete subject and argument graphs with bounded worklists. Retain
the selected impl, member, substitutions and proof obligations for later phases.
Keep immutable environments fixed for each query. A compatible candidate
must satisfy its input equations under the current assumptions. Reject a
candidate that would have to equate a rigid associated type with an
unjustified parameter or concrete type. A projection left in two complete
normal forms is a rigid alias: relate it to an application of the same
associated item through its inputs, whose lifetimes become region obligations.
An impl header whose trait argument projects through an impl lifetime, as in
`impl<'de, A: Seq<'de>> Convert<'de, A::Error> for D<A>`, therefore applies to
`<D<A> as Convert<'de, A::Error>>` and satisfies its own result bounds (see
`tests/spec/projected-lifetime-headers/`). Applications of one associated item
to identical inputs are one type before those inputs are known. Two pending
projections of `Res<?V, ?E>` are therefore equal without inferring either
variable; applications to different inputs stay distinct. A copy of a
projection under new regions, such as a projected receiver mapped into a
method's lifetimes, is a new application and needs its own normal form even
when no other projection is pending (`tests/spec/pending-projections/`).
A caller premise can supply the
projection that fixes an inferred trait argument. Preserve that projection
when checking the argument's type and coercion. The premise outranks a
blanket implementation that also matches while the argument is open:
under `Serde<A>: TryConvert<&'a Attribute, Error = Problem>`,
`Serde::<A>::try_convert(attribute)` normalizes its error to `Problem` beside
`impl<T, U: IntoValue<T>> TryConvert<U> for T`, and the operand must meet the
premise's argument (`tests/spec/selection/premise-precedence/`). Do not
publish an unfinished declaration environment to break a dependency cycle.
Structural type caches must not become caches of permission learned from a
particular caller.

Projection selection during header elaboration must wait for the exact compatible
impl header and then the selected associated definition. Resume the retained
query, including opened lifetimes and input proofs, rather than restarting the
normalizer. Interleaved body allocations remain outside its proof. Generic and
lifetime-bearing results must retain unused declaration debts after normalization.

When checking an impl method, normalize projections that use a lifetime
bound by the method itself. For example, an impl of
`Offset<<Cursor<'a, T> as Stream>::Checkpoint>` can accept
`&<Cursor<'_, T> as Stream>::Checkpoint` in its method. The local lifetime
may be more general than `'a`. Use the impl's trait premises in the new
scope while keeping its lifetime slots distinct from the method's. Reject a
fixed `'static` input or a projection that needs a stronger premise
(`tests/spec/projections/signature-binders/`).

Check the lifetime relationships of a method's [normalized result](tests/spec/contracts/member-requirements/lowir/normalized-method-result.rs).
If `impl<Q> Key<Q> for u8` defines `Item = u8`, the result
`<u8 as Key<&'a &'b u8>>::Item` imposes no `'b: 'a` requirement.
Selection must still prove the impl's declared bounds.

A method on `&Row` may use `Self::Slice` from another impl for `&Row`.
Use the selected member when checking the method's parameters and passing
them to generic functions. The [constructor examples](tests/spec/selection/reference-members/lowir/)
cover both named and elided receiver lifetimes.

A [field equality](tests/spec/projections/open-field/equality.rs)
such as `A: Source<Value = B>` can fix the other field's type after
a use determines `A`. Normalize the associated type for that subject
before reporting an unconstrained `B`.

### Coherence and recursive obligations

Validate all impls, including unused ones, for orphan legality and overlap within
the supported crate and builtin-trait profile. Keep local trait/type identity and
covered parameter rules explicit. Compare full type and const argument equations;
lifetimes or a different associated value do not make overlapping impls disjoint.

Coherence asks whether headers can coexist, separately from whether a particular
caller proves their predicates. Missing implementations in the current registry
are not general negative evidence about other compatible implementations. Preserve
the existing special rules for builtin traits, derives and Drop conformance.

Relate both headers before resolving a [projected argument](tests/spec/coherence/projected-arguments/closed.rs)
such as `Emit<T::Part> for Bag<T>`. A second header for `Bag<Row>` fixes
`T` to `Row`. If `Row::Part` is `u8`, an implementation for `u16` can
coexist. An [open input](tests/spec/coherence/projected-arguments/open.rs)
can still produce a conflict.

A condition can rule out a shared input when its projection has a known
value. If `<u8 as Erase>::Repr` is `u8`, then
`impl<T: Erase<Repr = Handle>> Write for T` can coexist with
`impl Write for u8`. A matching member causes a conflict. When both
subjects remain open, two different required values alone cannot establish
disjointness (`tests/spec/coherence/member-conditions/`).

Consider [two blanket implementations](../pa19/tests/spec/impl-selection/recursive-literal.rs)
that require one another. Replacing the argument with an unsuffixed
integer can introduce fresh inference variables on each turn. The
obligation still needs a finite answer even if the variables make every
query look different. Check the fully typed input and a concrete proof
as controls. Preserve PA23's separate rules for auto traits.

Traverse recursive obligations iteratively, with explicit pending, active and
completed states and bounded work. An inductive cycle is not a proof. A cycle
cutoff is also not a reusable negative answer for its ancestors. Cache only
completed results under the full environment, query mode and binder scope.
Reused evidence with fresh lifetime identities must be rebased before use.
Repeated subgoals should share work without sharing permissions across callers.

Record formation requirements on the written type before normalization.
A projection can reduce to `u8` while an inner reference still has to outlive
an outer borrow. Test both a static input and a short local borrow at the
call site. Compare [incompatible inherited equalities](tests/spec/contracts/equations/lowir/unused-conflict.rs)
with a diamond that repeats the same result. An inherited requirement can
need a proof even without a call. Keep the assumptions and substitutions
that justify a normalization with any result you reuse.

### Where an associated bound applies

A method's extra clause is local to that method. Check
[its sibling](tests/spec/associated-types/sibling-copy-reject.rs) in the
sibling's own environment. A bound on an associated type
is a promise to every user of that projection.

In [the projected implementation](tests/spec/assoc-bounds/projected-supertrait-valid.rs),
the trait argument determines the owner of the projection. Check that
the selected field satisfies the declared supertraits when validating
the owner's definition. Assuming the promise at that point would let
[the missing Copy bound](tests/spec/assoc-bounds/projected-supertrait-reject.rs)
prove itself.

## Command-line interface

```text
rustgm --emit-trait-semantics [--cfg OPTION]... [--edition=2024] [-o OUTPUT] [SOURCE|-]
rustgm --emit-lowir [--cfg OPTION]... [--edition=2024] [-o OUTPUT] [SOURCE|-]
```

Use PA11's input and output options. Keep PA19's `--emit-semantics` format.
Trait inspection reports the associated declarations, result contracts,
selected definitions, and normalized uses. LowIR lowering also requires
the complete lifetime and ownership proofs.

## Output format

Start the inspection with `trait-semantics 1`, followed by PA19's typed
records. Write the additional rows before the `eof` summary.

| Row | Retained fact |
| --- | --- |
| `impl-type owner=O declaration=D definition=S` | The selected implementation of an associated type. |
| `associated-type def=D type=T` | An associated type declaration's formal projection or an impl definition's type. |
| `associated-constant def=D type=T` | The member's declared type. |
| `result-contract def=D projection=T` | The trait member's formal result application. |
| `result-bound def=D index=I subject=T bound=B` | A result requirement in retained contract order, using PA19's predicate vocabulary. |
| `impl-constant owner=O declaration=D selected=S default=BOOL` | A validated impl's selected override or checked trait default. |
| `constant-use source=F:N definition=D arguments=[...]` | A typed associated use with complete lifetime, Self, type and const arguments. |
| `constant-dispatch declaration=D arguments=[...] selected=S arguments=[...]` | A completed value dispatch with the original and selected initializer's arguments. |
| `normalized-node source=F:N original=T result=U` | A retained original source type paired with its current normal form. |
| `normalized-definition def=D original=T result=U` | A retained original declaration template paired with its current normal form. |

Type/member records follow associated declaration order. Impl constants follow
impl and member order. Uses and normalized nodes sort by file/node identity;
normalized definitions sort by declaration identity. Completed value dispatches
sort by declaration and canonical argument identity. Generic argument spelling
uses the existing canonical writer. Hash iteration must not determine any row order.

For a minimal example, [this fixture](tests/spec/contracts/associated-type-declarations/semantics/concrete.rs)
defines `trait A { type Out; }` and implements `A` for `u8` with `Out = u16`.
Its [expected output](tests/spec/contracts/associated-type-declarations/semantics/concrete.rs.ref)
contains the records below.

```text
impl-type owner=16 declaration=15 definition=17
associated-type def=15 type=22
result-contract def=15 projection=22
result-bound def=15 index=0 subject=22 bound=sized
associated-type def=17 type=12
```

The preceding type and definition rows identify `22` as the trait's formal
projection and `12` as `u16`; the implementation mapping connects the declared
member to its selected definition. The expected output also includes the other
shared records and the exact count line.

The count line retains PA19's fields, then appends `type-members`,
`constant-members`, `result-contracts`, `result-bounds`, `impl-constants`,
`constant-uses`, `constant-dispatches`, `normalized-nodes` and
`normalized-definitions`, in that order. Each counts the corresponding added row.

A constant use is not necessarily a completed value dispatch: ordinary executable
uses may wait for specialization, whereas a declaration-time const argument may
already demand a selected initializer. Report only dispatches that actually exist.
A symbolic normal form may remain an opaque projection, including an unchanged
original/result identity. These records expose retained source and declaration
normalizations, not every transient internal fold. Keep their original types so
erased inputs and later proof obligations remain inspectable. Work counters are
not language decisions and must never be serialized into the grading contract.

The supplemental `--emit-lowir` lane is required. It runs complete body, lifetime,
ownership, destruction and layout checks before emitting the existing LowIR
contract. Selected associated values and methods must reach executable code through
the ordinary specialization pipeline. CPPGM remains the external LowIR-to-native
backend; neither CPPGM nor rustc may implement a Rust frontend phase.

Success exits 0 with newline-terminated stdout and empty stderr. Diagnosed
rejection exits 1 with empty stdout. Signals, timeouts, panics and exit 86 are
implementation failures, never acceptable negative language outcomes. Earlier
stage views and their committed byte contracts remain available.

## Run the tests

Run the PA20 test target from the repository root.

```sh
make -C pa20 test
```

[The manifest](tests/manifest.json) selects inspection and executable cases.
Use the [PA11 backend procedure](../pa11/README.md#run-the-tests-and-an-executable)
to run executable examples. Exercise repeated subgoals and shared projections
to check that the implementation stays within its work limits.

PA21 covers higher-ranked trait premises, generic associated types, opaque
types, and generic projection drop checking. PA22 and PA23 add unsized
execution and trait objects. PA25 adds const functions and general
statements in constant evaluation.

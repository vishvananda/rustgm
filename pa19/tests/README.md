# PA19 fixture ownership

The [open fields](spec/trait-inference/open-fields/) cover an inferred
field, a caller assumption, a method receiver, a literal pattern and
two competing implementations.

The manifest owns 1,370 fixtures, with 473 semantic inspection cases and 897
LowIR cases. Expected outcomes were recorded before compiler probes and reference
creation. The source corpus comes from the independently qualified maintainer
trait/method tests, with `maintainer_origin` preserving each source's origin.
The declaration and extraction records remain in `obj/pa19-work/course-v1`.
These are RustGM-authored cases; no new third-party corpus was imported.

The feature directories cover trait/inherent headers, complete predicates,
conformance, impl selection, caller assumptions, qualified and implicit paths,
lexical visibility, default/required dispatch, receiver adjustments, callable
binders, lifetime equality, generic Drop requirements and execution. Native
programs use the same `check`/`fail` helper as their original maintainer checks.
The LowIR cases include 396 accepted programs and 501 required rejections.
Semantic inspection contributes 457 accepted cases and 16 required early
rejections.

The [numeric fields](spec/trait-inference/aggregate-numbers/) use
a trait bound to infer a literal's type in a constructor or field write.
Reading a field as the left operand of an overloaded addition can leave
the field's type unknown even when the right operand is a literal.

The [string input patterns](spec/trait-inference/string-inputs/) infer
a borrowed type from a literal in a match. The lookup can use a local
or borrowed receiver. Requiring a static borrow, returning a reference
past its owner or selecting an unsupported type must fail.

In `trait-bounds/inferred-item-casts/` a function pointer parameter
determines the generic argument of an item cast with `as _`. The
negative program lacks the required implementation for that argument.

The instantiated-storage receiver controls pair shared, mutable, nested,
generic, reference-field, enum and const-argument receivers with invalid
mutability, loan and argument-type uses. They exercise implicit storage places
introduced by method adjustment, including callees not otherwise demanded from
the entry function.

`impl-lifetimes/` covers independent omitted and named lifetime inputs in Self
and trait arguments, nested references, callable binders and result ownership.
A `&'a self` method of `impl<'a> D<'a>` is reached through a shorter `&self`
autoref by shortening `'a`, except to return the longer lifetime or through a
mutable, invariant receiver. Its 20 accepted programs execute with both
compilers; nine negatives preserve method conformance, caller escape, receiver
invariance and coherence requirements. The associated
output-only lifetime rejection belongs to PA20.

`inferred-self-paths/` looks up `<_>::name` among the traits in scope. Eight
programs execute: the expected type, a receiver argument or a type parameter
decides Self, an inherent function of the settled type is not consulted, and
an unimported homonym does not compete. Six negatives reject two traits in
scope, no trait in scope, an inherent-only function, a bound whose trait is not
in scope, an undecided Self and an unimplemented Self.

`qualified-methods/omitted-owner-instance.rs` calls `Oid::max()`, `Oid::wide()`
and a function value for `struct Oid<const N: usize = 3>`: the one inherent
impl with each function fixes `N`, as 3 or as the non-default 4.
`omitted-owner-type-path.rs` rejects `<Oid>::wide()`, whose type path is
`Oid<3>` (rustc E0599). PA20's `constants/omitted-owner-arguments/` applies the
same rule to inherent constants.

`receiver-subtyping/` instantiates the selected impl afresh for each call. A
by-value `Res<Cow<'de>, u8>` receiver, or the same argument to `Res::map` or a
free function, is a subtype of the instance, so a mapper whose impl requires
`R: Conv<Cow<'a>>` applies under `'de: 'a`. Two programs execute; three
negatives reject unrelated lifetimes, an invariant argument and a result
outliving its receiver.

`signature-implied-bounds/` compares an impl method with the trait method
instantiated for the impl, assuming the well-formedness of that signature's
inputs and output, as bincode's `SliceReader::peek_read` needs. An impl
returns `&'s u8` where the trait returns a borrow of `&mut self` or `&self`.
The program executes; three negatives reject a result no input relates, a
`'static` promise and a caller that keeps the trait's result past the
receiver's scope.

`trait-bounds/written-self/` keeps a `Self` written among a trait path's
arguments as the enclosing trait's `Self`, not the bound's subject: a method
bound `T: Fill<Self>` in its declaration, conformance and a call, with an
unsatisfied-call opponent. Three controls show the identity cases that remain:
a `Sub: Super<Self>` supertrait used through `Sub`, `where Self: Fill<Self>`
inside the trait, and `impl<T> Fill<T> for Wrap<T>`.

`migrated/` preserves the original PA17/PA18 inherent-method boundaries, and
`receiver-lookup/receiver-former-pa18-boundary.rs` preserves PA18's trait-method
boundary. Their accepted source bytes are unchanged.

`boundaries/` has one remaining later-assignment difference. The former
trait-object boundary is preserved as an accepted PA23 fixture, and the unchanged
general-constant-statements source is in PA25's draft migrated fixtures. `inspection/` has
one pending-lifetime view paired with the existing rejecting LowIR source in
`receiver-contracts/`. `compiler-differences/` has three explicit redundant-binder
acceptance differences from the default pinned compiler; see
[the review](../../docs/pa19-validation.md). Differences must never be counted as
same-outcome rustc parity.

Every input is listed in `manifest.json`, and every oracle triple is generated by
the reference command. Repeated candidate output, independent rustc checking and
native execution accompany byte-for-byte text comparison. `student.tests/` or an
unregistered file cannot silently contribute to the default suite.

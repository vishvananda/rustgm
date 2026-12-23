# RustGM Programming Assignment 23 — Trait objects

Build on [PA22](../pa22/README.md) to check trait object formation and
lower vtables, object upcasts, and dynamic calls. Use Rust 1.98.0,
edition 2024, on Linux x86-64.

## Required implementation

Extend PA22's unsized storage and coercions with trait-object types, their proof
obligations, vtables and dynamic calls. Preserve typed phase boundaries and the
existing LowIR backend contract.

- Canonicalize the principal trait, complete type/const arguments, associated
  equalities, quantified lifetimes, object lifetime and auto-trait set. Support
  marker-only objects and aliases. Distinguish user traits from builtin markers
  by resolved identity. Retain the binding time of defaulted object lifetimes,
  including defaults supplied by container parameters and supertraits.
  [Permuting bound lifetimes](tests/spec/lifetimes/binder-order.rs)
  or leaving one unused preserves the object type. Two independent
  lifetime slots still differ from [one repeated slot](tests/spec/lifetimes/binder-repeat-reject.rs).
  A function pointer in a local annotation introduces its own lifetime
  binder. In `fn(&dyn Query, &Ask) -> u32`, the object borrows for the
  first reference's lifetime. A function requiring `&'static dyn Query`
  cannot fill that slot ([example](tests/spec/lifetimes/local-pointers/static.rs)).
  An object also keeps the equalities that its principal's supertraits bind
  for `Self`. Their results' outlives requirements are the object's own:
  required where its type is written and implied by a signature that names it.
  The trait's own where-clauses are neither; see
  `tests/spec/lifetimes/supertrait-bindings/`.
- A [conversion to `Holder<dyn View + 'a>`](tests/spec/lifetimes/wrapped-result/)
  can select a producer of `Holder<dyn View + 'static>` when the
  wrapper is covariant. Determine the producer's type first and
  check that its output can shorten to the required lifetime.
  A written trait receiver still has to match an implementation.
- If a [method returns `&T`](tests/spec/conversions/borrowed-result/),
  and a single implementation determines `T`, its result can coerce
  to a borrowed object. If several implementations remain, the
  expected object can determine `T` itself, including its principal
  trait and marker set. The borrow must remain valid.
- Use the principal trait to constrain the type being erased even
  when the trait takes no type arguments. In the
  [literal case](tests/spec/conversions/implementor-input/numeric-input.rs),
  a single implementation determines the integer type before fallback.
  In the [extra borrow](tests/spec/conversions/implementor-input/borrowed-implementor.rs),
  the implementor is `&T`. Use that constraint to resolve the method
  returning `&T`. Keep all applicable candidates until the type is
  determined, then check every object bound.
- In an [associated function call](tests/spec/lifetimes/impl-selection/),
  a lifetime omitted from `Handle::<dyn Value>` can be inferred from
  an implementation for `Handle<dyn Value + 'static>`. This also
  applies through a wrapper. A named lifetime in the caller must
  still satisfy every constraint imposed by the implementation.
- In [a callback taking `&mut dyn Seed`](tests/spec/lifetimes/elided-principal/factory.rs),
  the reference and the omitted lifetime argument of `Seed` introduce
  independent input lifetimes. The object lifetime defaults to that of
  the reference. Apply the ordinary output elision rules to the trait
  arguments. If any lifetime arguments are supplied, require all of them.
- Preserve the invariant principal arguments of an object nested in a
  function pointer signature. For `fn(&mut dyn Seed<'de>)`, the lifetime
  of the reference is bound by the pointer. The argument `'de` still has
  to agree with the one in the assigned function's signature
  (`tests/spec/lifetimes/callback-inputs/`).
- Check dyn compatibility before forming an object. Reject incompatible
  supertraits, associated constants, unrestricted generic methods, required
  generic associated types and forbidden uses of `Self`. Respect `Self: Sized`
  opt-outs. By-value `Self` methods cannot be invoked through borrowed objects.
- Prove concrete-to-object coercions and object upcasts through the ordinary
  trait, equality and lifetime machinery. Upcasts require the principal's own
  supertrait evidence; an unrelated implementation for an object is insufficient.
  Dropping markers is permitted, while adding one requires retained principal
  evidence. Preserve full quantified and associated-type obligations.
  A [local upcast](tests/spec/upcasts/inferred-equality/inherited.rs)
  may omit the associated result. Infer it from the source object's
  own or inherited equality before checking the full conversion.
- A forwarding impl can require `T: Erased<'a>` when its input is
  `&mut T` and `T` is `dyn Erased<'de>`. Use the principal's arguments
  to infer the required lifetime and prove the resulting equality.
  A bound requiring `Erased<'static>` still rejects an arbitrary `'de`
  (`tests/spec/members/forwarded-object/`).
- For coherence, an object supplies its principal and its supertraits even
  without a written impl. For example, `impl<T: ?Sized + Read> Read for &mut T`
  conflicts with an impl for `&mut dyn Child` if `Child: Read`. A distinct
  trait with the same name supplies no such evidence. Check whether any
  implementation could apply to the object before ruling out overlap.
  Even when `A` is open, `dyn Read<A>` is unsized. An impl for `&T` with
  the implicit `T: Sized` cannot match `&dyn Read<A>`. With `T: ?Sized`
  instead, the two impls can overlap. An open argument also leaves the
  object's principal unchanged. A forwarding impl whose bound the object
  cannot meet does not cause a conflict, even through a generic wrapper.
  Check for a matching supertrait or written implementation first
  (`tests/spec/members/object-coherence/`). Compare the arguments of
  each supplied trait and the associated types the object specifies.
  An object with `Item = u8` cannot supply `Item = u16`. A single
  `Read<'a>` bound cannot supply `for<'b> Read<'b>`.
- Permit nominal struct-tail reference `as` casts through the existing object
  coercion proof and selected terminal conversion. Preserve single evaluation,
  prefix storage, virtual dispatch, mutability and borrowed object lifetimes.
  An argument of `dyn Evaluate<T>` may determine the missing argument of
  [its implementor](tests/spec/conversions/object-arguments/inferred.rs).
  Reject [an independent parameter](tests/spec/conversions/object-arguments/ambiguous.rs)
  that remains ambiguous.
  In a local cast or coercion to `&dyn Read<Value = _>`, infer the
  [associated result](tests/spec/conversions/inferred-equality/cast.rs)
  from the pointee. Check inherited bindings, marker requirements and
  the object lifetime after inference.
  A [previous method call](tests/spec/conversions/after-dispatch/read.rs)
  leaves its object contract available for that receiver. When a
  different implementor is coerced to an object, use the new
  implementor's associated result to infer its type arguments.
  A reborrow may shorten the object lifetime in an
  [unsized tail](tests/spec/lifetimes/object-tail/mutable.rs) when the other
  arguments stay unchanged. Keep a parameter fixed when an
  [invariant prefix](tests/spec/lifetimes/object-tail/invariant-prefix.rs)
  also uses it.
- Support shared/mutable references and raw-pointer metadata, nominal unsized
  tails, constants and promotions. Compute dynamic tail alignment from the
  selected table without changing the established packing and validity checks.
  Raw dereference semantics remain owned by PA27.
- Dispatch shared/mutable receiver methods, inherited and default methods,
  associated argument/results (including a result an inherited binding fixes to
  the object's lifetime), and lifetime-generic methods. Reified methods use
  ordinary callable identities. Prove additional method conditions at the call
  or reification site; an absent conditional method slot is no proof of a bound.
- Implement structural `Send`, `Sync`, `Unpin`, `UnwindSafe` and `RefUnwindSafe`
  obligations for the supported language, including explicit local nominal
  implementations and inherited object markers. An explicit implementation
  replaces the nominal family's structural default; its conditions and unsafe
  declaration rules still apply. Negative impls are outside the PA23 profile.
  Every thread can read a static that is not `mut`, so its type must be
  `Sync`, as in the [shared statics](tests/spec/markers/shared-statics/static-sync-object.rs).
  For [recursive fields](tests/spec/markers/shared-statics/recursive/),
  a cycle of `Send` and `Sync` obligations can close provisionally. Check
  every other field, including those visited after the cycle closes.
  The same rule applies to [an inferred function argument](tests/spec/markers/recursive-inputs/ring.rs).
  Reuse repeated proofs within the same search only while the assumptions
  they rely on still hold.
  A [blanket implementation](tests/spec/markers/nested-obligations/ring.rs)
  can require both markers. Share results across its recursive marker
  obligations, keeping them within that implementation's proof.
  Two [fields of a record](tests/spec/markers/sibling-fields/) can
  require the same proof through different wrappers, even if each
  implementation has only one bound. Reuse that proof within the
  current search. Discard conditional results that depend on a
  failed candidate and check the rest of the record for raw pointers.
  A [cycle through another ordinary trait](tests/spec/markers/nested-obligations/inductive.rs)
  cannot use a provisional marker result to prove itself. If a
  [sibling field](tests/spec/markers/nested-obligations/sibling.rs)
  establishes the same marker through an independent marker cycle,
  the ordinary trait may use that proof in either field order.
  This includes [bounds on the same implementation](tests/spec/markers/proof-scope/)
  written in either order. A proof that already relies on another
  ordinary-trait back edge cannot supply an independent cycle.
  When [several methods](tests/spec/markers/nested-obligations/table.rs)
  share a trait object table, select the implementation once for each
  trait and its arguments. Resolve default and overridden methods
  individually.
- Auto-trait demands on return-position `impl Trait` may require a completed
  defining body. Retain the pending proof, finish that body once, and close its
  hidden lifetimes using the actual CFG and borrow proof. Keep private hidden
  types out of ordinary trait/equality permissions. Distinct precise capture
  lists must retain separate identities. When destructuring a
  [tuple of opaque results](tests/spec/hidden-results/defining-regions/disjoint-captures.rs),
  keep each binding's loan live through its own drop point. A destructor-free
  tuple needs no runtime cleanup for the intermediate value.
  Cyclic defining dependencies diagnose;
  structural coinduction cannot turn an opaque reveal into a completed proof.

The pinned language reference covers [trait objects](../doc/rust-reference/src/types/trait-object.md),
[dyn compatibility](../doc/rust-reference/src/items/traits.md#dyn-compatibility),
[lifetime defaults](../doc/rust-reference/src/lifetime-elision.md), and
[coercions](../doc/rust-reference/src/type-coercions.md).
Owning library pointers such as `Box` belong to PA26. This assignment implements
borrowed objects and their destruction metadata without requiring an owning
object pointer, closure call traits, procedural macros or a Rust standard library.

When a [borrow becomes a trait object](tests/spec/conversions/principal-input/),
the concrete type's unique implementation can determine an open trait
argument. Use all the call's operands before numeric fallback. An
unsuffixed argument must dispatch like its explicitly typed counterpart.
Reject an explicit argument that conflicts with the implementation.

### Using an object to satisfy a bound

[Mentioning a binding](tests/spec/members/mention-noncopy.rs) and
[using the object as an implementation](tests/spec/members/concrete-copy-reject.rs)
make different demands. At the use site, substitute the bindings and
prove the declared bounds in the caller's environment. Check generic
parameters, outlives promises and [equalities with an inherited member](tests/spec/members/inherited-equality-reject.rs).
A caller cannot acquire a missing `Copy` bound by writing a binding.

Keep the type variables in an object conversion connected to the body.
A [later use](tests/spec/conversions/open-storage/late-input.rs) can fix
the source type, and a [virtual call's expected result](tests/spec/conversions/open-storage/virtual-result.rs)
can fix the argument in `dyn Sample<_>`. Resolve an omitted associated
binding even in a [struct tail](tests/spec/conversions/open-storage/tail.rs).
Prove the full implementation and lifetime requirements before emitting
a vtable. Reject a [failed bound](tests/spec/conversions/open-storage/bad-bound.rs)
or an [ambiguous target](tests/spec/conversions/open-storage/ambiguous.rs).

Before unsizing a shared reference, a covariant field can use a
[shorter borrow](tests/spec/lifetimes/shorten-view-inline.rs). Check
[mutable storage](tests/spec/lifetimes/shorten-view-mutable.rs) and
[an invariant field](tests/spec/lifetimes/shorten-view-invariant.rs)
separately. Exercise a virtual call through the resulting object.

## Runtime and text contract

Use PA11's `rustgm --emit-lowir` interface and input/output options.
Success exits 0 with deterministic LowIR and empty standard error.
A source error exits 1 with a diagnostic and empty standard output.

An object reference occupies 16 bytes, with the data address first and the vtable address second.
The course table starts with destructor address, concrete size and alignment,
then method slots and demanded upcast-table pointers. A null destructor entry
means no destruction work; a null conditional method entry remains uncallable
without proof. Use this course ABI for LowIR. Reuse the aggregate and
out-pointer calling convention, instance discovery, and destructor recipes.

Build tables lazily from selected concrete implementations. Deduplicate by the
complete runtime object shape and concrete type. Reserve identities before
following table dependencies, and drain dependencies iteratively. Runtime lifetime
erasure follows proof; it cannot strengthen an object's lifetime or marker set.

## Implementation and performance

Keep source parsing, resolution, semantic proof, CFG construction and LowIR
lowering separate. Consume typed decisions, never rendered views or reparsed
source. Reuse the existing trait-selection, region, promotion and cleanup engines.
Retain canonical queries and completed work across readiness waits. Keep dense
ordinary body scratch; suspend only the waiting body's touched state. Preserve
completed constant-pattern batches when restoring an ancestor body.

An orchestration layer may request an early defining CFG and borrow proof, then
retain that CFG and contract for ordinary lowering. Consume appended lifetime
facts once and reuse constant-definition indexes. Test long chains of demanded bodies and growth in unrelated definitions.
Check that completing one body resumes its dependents without rescanning
the entire crate.

## Run the tests

Run the PA23 test target from the repository root.

```sh
make -C pa23 test
```

[The manifest](tests/manifest.json) covers object formation, upcasts,
dynamic dispatch, and destruction metadata. Use the
[PA11 backend procedure](../pa11/README.md#run-the-tests-and-an-executable)
to run examples that exercise inherited and default virtual methods.

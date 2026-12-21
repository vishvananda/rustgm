# PA15 fixture ownership

Every source is explicitly registered in `manifest.json`, with independently
declared acceptance and pinned-rustc outcomes. These are original RustGM tests,
including cases promoted from the maintainer invariants; `maintainer_origin`
records their source. No upstream reference text is copied.

`declarations/`, `contracts/` and `provenance/` cover lifetime identity,
elision, explicit/implied bounds, variance, callable quantifiers and local versus
referent storage. `former-boundaries/` preserves earlier lifetime cases under
this assignment's actual contract proof. These cases inspect `--emit-regions`
and count only toward lifetime checks.

The [constructor cases](spec/contracts/array-elements/join-constructor.rs)
start an array with an enum constructor. Its payload and a later element
borrow for different lifetimes. Compare the reversed order and a nested
constructor, then try returning the array with and without a bound.

The [record updates](spec/contracts/record-update/) replace shared,
mutable and invariant references. Other cases inherit a borrowed field,
with and without the bound needed to return it.

The [slice branches](spec/contracts/slice-branches/) tests select
between slices or between a slice and an array. They check a shorter
shared lifetime, an explicit bound, invariant fields and escaping borrows.

The `copy-*` [reference arrays](spec/contracts/reference-arrays/) copy an
immutable singleton into a mutable binding, then write a second borrow.
Returning the new element for longer than the second borrow must fail.
The `slice-array-refs` case also checks the separate element lifetime in
`[state]`.

[Reference arrays](spec/contracts/reference-arrays/) store references to arrays
and generic records. Both a singleton and repeated static inputs allow
a later write with a shorter lifetime. Three controls reject returning
a short borrow as a static reference.

The [slice elements](spec/contracts/slice-elements/) cases borrow an
inferred slice cursor exclusively. The cursor can hold a shorter view
of shared elements. A returned reference must respect the outer borrow,
and an existing mutable referent cannot change its type.

The `alternative-bindings` cases select a reference from different tuple
elements. They check reading the binding, returning it under a suitable
bound, an invalid return, and incompatible mutable referents.

Only the explicit `ref-test` target regenerates sidecars. Review exact output,
diagnostics and status together with independent evidence before accepting a
new reference. Missing cases, missing oracles and infrastructure failures fail.

In `binders/invariant-shared.rs` and `binders/invariant-renamed.rs`,
both mutable references are reborrowed. Each listing must retain the
direct outlives requirement from the input to the fresh loan even when
a wildcard discards its result. Renaming the bound lifetime leaves the
constraints unchanged. The `late-binder` pair separates a legal function
pointer from a lifetime parameter with a forbidden bound.

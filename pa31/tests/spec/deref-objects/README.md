# Deref receivers with trait-object targets

Each input repeats the authored source-core prefix of
[deref-methods](../deref-methods/README.md), adds core's `Unsize`,
`CoerceUnsized` and `DispatchFromDyn` declarations with the shared-reference
dispatch impl, and calls a method through `W<T: ?Sized>: Deref<Target = T>`
on `W<dyn Tr<'a> + 'a>`. Attribution follows that packet and the repository
NOTICE.

`manifest.json` freezes the bytes and the rustc 1.98.0 outcomes, recorded
before the candidate ran: two accepts and one lifetime rejection. The harness
test `implicit_receivers_through_object_targets_relate_outer_lifetimes`
checks the full body and LowIR of each, and requires the rejection to name
an unmet outlives requirement.

Resolving the `Deref` target produces the object type after the method's
receiver equation was postponed. The object's principal arguments sit below
its own binder, so an outer lifetime there is shifted. Plain unification
recorded such a lifetime unshifted, and the region check then refused it as
an invalid lifetime constraint identity, the rejection included. Object
pairs now go through the binder-aware comparison, which keeps the object's
own lifetimes rigid and records an outer lifetime at body depth.
syn's `Iter::clone` through `Box<NoDrop<dyn IterTrait<'a, T> + 'a>>` has
this shape.

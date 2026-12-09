# PA27 raw validity closure

The retained suite covers typed raw addresses, slice and rest bounds, reference
formation, packed and union storage, and live versus expired local backing.
The hosted cases check original UnsafeCell mutation, including length-bearing
and dynamically aligned vtable-bearing products. Typed prefixes preserve their
actual physical coordinates and original shared-write authority.

Reference-bearing byte views into a cyclic initializer retain their actual
symbolic words. Each word's typed proof must complete before publication.
If it refers to another initializer, preparation can suspend and resume that
proof without exposing a partially validated constant. The comparison suite
covers valid self and peer targets and rejects invalid Boolean targets in
both cases. Pinned Rust compiles the formation-only invalid controls, which
are never executed.

The component retains separate bounds, validity, provenance and write
permission checks. The selected profile does not grant mutable or foreign
storage authority or permit fabricating slice or vtable metadata.

- [Retained course inventory](../pa27/tests/units/raw-validity.json)
- [Original dynamic product cell](../pa27/tests/hosted-dynamic-cell-product.json)
- [Independent static target](../pa27/tests/hosted-cyclic-transitive-peer.json)
- [Invalid independent target](../pa27/tests/hosted-cyclic-transitive-peer-invalid.json)

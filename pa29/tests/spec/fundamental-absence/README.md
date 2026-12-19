# Coherence against an imported fundamental trait

`outcomes.json` declares one provider, four clients and their independent
outcomes. They were declared before any oracle or candidate run of these files.

The provider declares `#[fundamental] pub trait Marker`, an ordinary
`pub trait Plain`, and `Tag`, which implements both. Core's `Fn`, `FnMut`,
`FnOnce` and `Sized` are fundamental in the same way: adding an
implementation of one for an existing type is a breaking change, so a
downstream crate may rely on its absence.

Each client declares a local `Score` trait, a blanket
`impl<T: Marker> Score for T` (or over `Plain`) and one more impl. The two
headers are disjoint only if the other impl's type cannot implement the
blanket's bound in any compatible crate graph.

The two accepted clients execute:

- `foreign-self` keeps `impl Score for u8` beside the `Marker` blanket.
- `foreign-reference` keeps `impl Score for &u8` beside it.

Two opponents are rejected (E0119):

- `plain-foreign-self` pairs `impl Score for u8` with the `Plain` blanket.
  The provider may add `impl Plain for u8` in a compatible release.
- `implemented-self` pairs `impl Score for Tag` with the `Marker` blanket,
  which `Tag` satisfies.

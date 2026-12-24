# PA23 fixtures

[Principal inputs](spec/conversions/principal-input/) check inference,
dispatch and an incompatible argument. [Marker proofs](spec/markers/proof-scope/)
pair independent sibling obligations with a cycle through ordinary bounds.

The manifest owns 584 course-authored LowIR fixtures. Of these, 365 accept and 219 reject.
All outcomes were declared and checked with pinned rustc before generating text
oracles. Accepted inputs include 175 native execution controls and 190 explicit
compile-only controls. The latter check acceptance and unused bodies without
claiming to execute those bodies.

| Family | Cases | Responsibility |
| --- | ---: | --- |
| annotations | 62 | Dyn compatibility (including deferred alias checking), associated bindings, quantified principals and default binding time |
| conversions | 76 | Concrete implementations, equalities and object coercion proof |
| members | 84 | Intrinsic object evidence, method selection and scoped requirements |
| markers | 177 | Structural and explicit builtin markers, object marker sets and proof cycles |
| hidden-results | 25 | Defining-body readiness, hidden lifetimes, independent captures and retained proofs |
| dispatch | 47 | Virtual/default/inherited calls, ABI, conditional method slots and reification |
| lifetimes | 61 | Container defaults, object extents, erased referent obligations and supertrait binding bounds |
| upcasts | 29 | Supertrait conversions, raw metadata and inherited associated equalities |
| storage | 18 | Nested dynamic tails, alignment, constants and promotion |
| nominal-reference-casts | 5 | Selected object-tail casts, real shared/mutable dispatch and borrowed object extents |

The [implementor inputs](spec/conversions/implementor-input/) select
`usize` for two literals and `&u8` for a borrowed method result. The
method can feed the call directly or through a local. Adding a second
candidate leaves the method ambiguous. When the integer falls back
to `i32`, that type must implement the trait too.

The `lifetimes/wrapped-result` cases compare inferred and explicit
conversion targets when a wrapper contains a trait object. The
outer return can shorten a result, but selecting a producer with
an explicit type still requires the exact implementation.

The [conversions after method calls](spec/conversions/after-dispatch/)
use a trait object before or after inferring another implementor's
type. The two associated results can differ. Negative cases use
conflicting types or an argument that the result cannot determine.

The [upcast targets](spec/upcasts/inferred-equality/) infer a result
through a supertrait or after dropping auto traits. Shared, mutable
and raw pointers all retain the same result. The negative cases try
to add a marker, require a longer lifetime, reverse the upcast or
consume the result with the wrong type.

The [inferred equalities](spec/conversions/inferred-equality/) use the
associated result of a concrete or generic implementor to fill in a local
object type. The controls vary the principal, return type and lifetime
and try to bind the same member twice.

The `conversions/borrowed-result` tests distinguish selecting
`AsRef<dyn Value>` by the result type from widening a concrete
result after dispatch. A different principal or an expired
borrow fails.

The `lifetimes/impl-selection` cases compare inferred object
lifetimes with a written `'static` and a shorter named lifetime.
A different principal does not satisfy the same implementation.

The `markers/shared-statics/recursive/` ring needs both `Send` and `Sync`
at every link. A raw pointer in either field position breaks the proof.
The [recursive inputs](spec/markers/recursive-inputs/) pair checks the same
obligations at a generic call whose type is inferred from the argument.
The [nested obligations](spec/markers/nested-obligations/) move the two
marker requirements into a blanket impl. A ring of nineteen links must
fit within the normal proof budget. An unconditional helper bound works,
but a helper that depends on the same marker introduces an ordinary
trait into the cycle and must fail. A separate client dispatches two
overrides and a default method through one trait object.

`members/forwarded-object/` checks a reference impl whose own bound
requires the object's principal with a fresh lifetime. The executable case
forwards a method through that impl. The negative case requires `'static`.

`members/object-coherence/` exercises a forwarding impl on `&mut T` and an
impl on `&mut dyn Access`, with two traits named `Access` in separate modules.
The executable case calls through both impls. The rejection cases supply the
forwarded trait through the principal itself, an indirect supertrait or a
written impl for the object. A second pair compares implicit `Sized` with
`?Sized` when the object principal has an open type argument. The
`open-*` cases check forwarding through references and wrappers. They
also check that a supertrait or one matching explicit impl still causes
an overlap.

The totals include the earlier 15 local-dyn-principal inherent cases (eight
accept, seven reject) and five new nominal reference casts (three executions,
two rejections). The cast sources need ordinary object coercions; actual source
Unsize protocol counterparts belong to PA31.

`maintainer_origin` identifies the independently qualified source table. The
prior PA19 future-object boundary is preserved byte-for-byte in
`dispatch/prerequisite-boundary/`; it now declares acceptance. Inputs with
runtime assertions use the existing `check`/`fail` helper. No fixture was
imported from a new third-party source.

Source tests cannot directly inspect rustc's unspecified vtable layout.
Maintainer typed-IR tests separately inspect the course destructor header and
invoke it on valid storage, comparing the observable destructor result with
ordinary Rust destruction. Keep that evidence distinct from source acceptance
and the text oracle.

Every source belongs to `manifest.json`; `.ref`, `.ref.stderr` and
`.ref.exit_status` are generated together by the explicit reference command.
Signals, exit 86, timeouts and panics in the compiler are never valid rejections.
Unregistered files and personal tests do not contribute to the default totals.
See the handout and `docs/pa23-release.md` for the contract and release checks.

The quantified outer-result conversion independently executes through both compilers.
Its associated result keeps the caller lifetime outside the object quantifier;
source qualification is shared with `dev/tests/captured_dispatch/quantifiers.rs`.

`lifetimes/elided-principal/` tests omitted lifetime arguments on trait
objects in function inputs, return types, pointer fields and struct fields.
The callback accepts a fresh input lifetime at each call. A callback that
requires a static trait argument cannot fill the same slot.

`lifetimes/callback-inputs/` compares a function item's object input
with the one in a function pointer field. A matching lifetime executes
through the pointer. An unrelated lifetime rejects.

`lifetimes/supertrait-bindings/` checks the bounds an object takes from its
principal's elaborated supertrait bindings. With `trait Tr<'a, T: 'a>:
It<Item = &'a T>`, `dyn Tr<'a, T>` implies `T: 'a` in a signature, through a
nested supertrait and nested result as well, and requires it where the type is
written. A result `&'a &'b u8` implies `'b: 'a`. A binding whose result names no
reference implies nothing, and the trait's own bounds are never implied. RustGM
rejected the first shape, from syn's `punctuated::Iter`, until PA39. Its
outcomes were declared, and rustc 1.98.0 confirmed them, before any RustGM run
of these bytes; the three accepted cases execute.

`object-projected-field.rs` and `object-projected-drop-field.rs` convert a
value whose field is the projection `<R<'a> as It>::Item` to an object. The
vtable's concrete type has erased lifetimes, so its projected fields are
normalized again before its drop glue is catalogued; both execute with both
compilers.

[Sibling fields](spec/markers/sibling-fields/) use two wrappers at
each of twenty levels. A finite chain, a cycle and a supertrait
requirement each have a companion in which a raw pointer defeats
`Send`. A work limit failure cannot satisfy these rejections.

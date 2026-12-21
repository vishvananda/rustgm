# PA31 fixture ownership

- For a [boxed array assigned to a boxed slice](spec/hosted-wide-drop/main.rs),
  infer the array from the constructor argument before converting the
  result. When the slice drops, run each destructor once in index order.
  [Dropping a subslice in a constant](spec/hosted-explicit-slice-drop/main.rs)
  must start at the selected element, use the length from the pointer
  and leave the other elements alone.

- A [slice at the end of a record](spec/source-offset-of/hosted/selected-slice-field.rs)
  has the alignment of its elements. With `offset_of_slice`, use that
  alignment to compute its offset without a length. Reject a trait
  object field whose alignment depends on its vtable.

- Pass a [pair of machine words](spec/hosted-compact-receivers/main.rs)
  through a trait object, a capturing closure and a function pointer.
  The caller and callee must agree on the receiver and result at each step.
  Check that the adapter for a function with `#[track_caller]` also preserves
  both words when the caller uses a plain function pointer.

- [Converting a box to a shared pointer](spec/hosted-shared-pointer-metadata/main.rs)
  can require `Pointee::Metadata` for a generic record used only behind
  a raw pointer. Substitute the last field's type before selecting the
  metadata. A slice needs its length, including zero, and a trait object
  needs its vtable.

- A [function pointer parameter](spec/hosted-object-input-choice/main.rs)
  such as `&dyn Data` can select which `AsRef` implementation a boxed
  argument uses. Check the selected object's lifetime independently of
  the shorter borrow used for the call. The two functions in this
  example must read different values.

- An [implementation for a boxed trait object](spec/hosted-forward-object-header/main.rs)
  can appear before its principal trait. Resolve the trait and its bounds
  before checking the implementation. If a box has two `AsRef` implementations,
  a cast to `&dyn Read` can select the one returning that exact reference.
  An unconstrained call remains ambiguous.

- For [a borrowed collection passed to an `AsRef<[T]>` parameter](spec/hosted-forwarded-slices/main.rs),
  the implementation for a reference requires its referent to implement
  the same trait. Use that requirement to infer `T`. Check the sizing
  bounds on the completed slice type. A slice satisfies `PointeeSized`
  and `MetaSized` while remaining unsized.

- When [dropping a record with an unsized last field](spec/hosted-record-tail-drop/main.rs),
  pass the slice length or vtable to the record's own destructor. Preserve
  that metadata even for a slice of trivial elements. Use the tail's
  actual alignment to locate the field before running its destructor.

The active finite contract composes 54 `source-declarations` cases and 23
`source-runtime` cases. The declaration cases cover 15 local declarations,
one capped lint case and 38 separate-compilation cases. The two negative
clients in `grading/transport/client-identity/` use the same source provider
as the local valid declaration case. They check an unavailable crate under
an unused alias and a second declaration of the provider's `Sized` role.
Three local cases from `spec/diagnostic-values/` check expansion through a
renamed builtin, missing `rustc_attrs` permission, and duplicate names after
expansion. The independent C observer calls the exported function from
`native.rs` and expects 7. Two local cases and two clients in
`spec/derive-crate-roots/` check builtin derives that copy `$crate` from
macro-written items.

The [initial release](../../docs/pa31-source-declarations-release.md)
describes the original scope.

`spec/box-receivers/` calls object methods whose receivers are library
pointers to `Self`, with a no_core prelude and the owned-box observer. Three
programs move `Box<Self>`, `mut self: Box<Self>` and `Pin<Box<Self>>` boxes
into the concrete method, which drops them, and one calls a `Pin<&mut Self>`
method. Method syntax also reaches inherent and trait `Pin<Box<Self>>`
methods on a concrete pinned box. A `where Self: Sized` function stays
outside the object. The controls
call an `Rc<Self>` method through `&dyn T` and form objects of traits with a
receiverless function or a `&Box<Self>` receiver.

`spec/source-export-census/outcomes.json` declares a source-provider control
for observing declaration and nominal shape admission failures in a standalone
provider and a source graph. The host's `RangeFull` role passes the range
declaration contract. Run
`scripts/check_export_census.py` against a prebuilt compiler. A census writes
an analysis report and the compiler exits with failure. Use `--hosted alloc`
or `--hosted std` with the pinned source dependencies to observe those library
graphs. The report includes preflight refusals ahead of declaration rows.

`spec/source-runtime-imports/outcomes.json` declares six exact runtime
imports over an authored nominal pointee. Fresh clients exercise native
calls and check unsafe, argument-type and const-context errors. One Rust
declaration uses `link_name` for `strlen`.
`scripts/check_runtime_import_transport.py` checks the pinned oracle and
rejects malformed ownership, body and symbol rows.

`spec/source-const-parameter-role/outcomes.json` declares a provider with
renamed marker traits and a fresh client with two aggregate const arguments.
`scripts/check_const_parameter_role_transport.py` checks the native result,
the pinned source diagnostics and malformed diagnostic-role bindings.

`spec/source-promoted-references/outcomes.json` declares a provider whose
promoted function table has two checked noncapturing handlers. A fresh
client reads its typed field during constant evaluation and calls both
handlers after native linkage. Pinned rustc checks the source contracts.
`scripts/check_promoted_references.py` also checks malformed allocation
ownership and handler signatures. The borrowed variant uses a higher-ranked
handler returning an enum and checks an out-of-range lifetime slot. The
relocated variant observes the same allocation through a static initializer
in a fresh crate and checks the relocation's actual owner. The interior
and projected variants check writable storage and the separate rules for
const and static initializers. The projected variant requires a validated
imported trait implementation to determine the initializer's field type.

`spec/source-reference-cast-transport/outcomes.json` checks a generic
reference-to-pointer cast in a fresh client, both in a constant and
as a runtime call.
`spec/source-marker-trait-transport/outcomes.json` checks an empty unsafe
marker trait and native calls with provider and client implementations.
`spec/source-derived-sizing-transport/outcomes.json` checks derived `Clone`
on pointer-transparent wrappers declared with `T: ?Sized`. A fresh client
uses sizing bounds derived from `T: Clone` and rejects a slice instantiation
that requires `Sized`.
`spec/source-empty-feature-policy/outcomes.json` checks an imported provider
with guarded impls and a fresh client that requests no library features. The
client calls its stable API. Requesting a guarded function's API feature alone
still leaves its separate feature predicate unsatisfied.
`spec/source-offset-intrinsic-transport/outcomes.json` uses the pinned
`offset_of` intrinsic. A fresh client evaluates two fields of the same
record type through one imported generic wrapper.
`spec/source-slice-length-transport/outcomes.json` runs the pinned slice
`len` body in a constant and at runtime. Both calls cross the crate boundary
and use the provider’s pointer metadata operation. A fresh client also
checks that the provider's `Pointee` declaration prohibits explicit impls.
`spec/source-range-transport/outcomes.json` checks half-open and inclusive
range syntax in a fresh client using the provider’s pinned declarations.
`spec/source-promotion-transport/outcomes.json` checks a static borrow of an
imported promotable call and rejects the same borrow when the marker is absent.
`spec/source-transmute-options-transport/outcomes.json` checks construction
and field reads of the provider’s four Boolean `Assume` settings.
`spec/source-transmute-trait-transport/outcomes.json` imports the restricted
`TransmuteFrom` trait with its unsized source and typed `Assume` parameter.
The native client observes the imported options.
`spec/source-contract-helper-transport/outcomes.json` calls the pinned
`build_check_ensures` in a fresh crate and rejects a predicate limited to
`'static` borrows.
`spec/source-fn-pointer-transport/outcomes.json` calls the required address
method on the actual `FnPtr` trait through a fresh generic function.
`spec/source-receiver-transport/outcomes.json` uses a fresh `Receiver`
implementation and normalizes its declared `Target`.
`spec/source-poll-transport/outcomes.json` constructs and matches the
provider's pinned `Poll` and `CoroutineState` variants in a fresh crate.
`spec/source-cstr-transport/outcomes.json` checks the bytes and terminating
nul of a C string literal using the pinned imported `CStr` declaration.
`spec/source-into-future-transport/outcomes.json` implements the pinned
`IntoFuture` in a fresh crate and calls it through its associated result bound.
`spec/source-async-generator-helpers/outcomes.json` calls the pinned ready
helper in a fresh crate and checks both imported associated constants.
`spec/source-async-fn-transport/outcomes.json` checks the owned and
mutable-borrowed result families of the pinned async callable traits.
`spec/source-trait-prefix-transport/outcomes.json` exercises an inherited
associated equality and an owned associated-type bound in one fresh client.
`spec/source-trait-lifetime-transport/outcomes.json` checks an imported
lifetime bound and rejects a short-lived implementation of a `'static` trait.
`spec/source-field-transport/outcomes.json` checks the pinned `Field`
selection and `OFFSET` default using a structure from the fresh client.
`spec/source-dynamic-transport/outcomes.json` checks transported trait objects
with a generic principal, associated result equality, auto-trait markers, outer
lifetime, provider dispatch, higher-ranked object bounds, and rejection of an
unsatisfied `Send` obligation in a fresh client.
`spec/source-enum-policy-and-dyn-inherent/outcomes.json` checks zero-variant
uninhabited enums, `#[must_use]` enum contracts, and inherent methods on
`dyn Trait` / `dyn Trait + Send` targets across separate crates.
`spec/source-fn-lifetime-transport/outcomes.json` checks lifetime-capturing and
higher-ranked `fn` pointer types across nominal fields, provider bodies,
reification, pointer calls, and fresh client invariance enforcement.
`spec/source-static-aggregate-transport/outcomes.json` checks closed scalar
struct array statics (const and runtime), promoted byte-array reference statics,
slice-bearing struct statics, function-owned cyclic vtable statics in `const fn`,
and private-static access rejection in fresh clients.
`spec/source-early-lifetime-transport/outcomes.json` checks early-bound function
lifetimes, function and impl region outlives bounds, interleaved late/early
lifetimes, unused declared lifetimes, captured-plus-early inherent and trait
methods (const and runtime), provider-to-provider early applications, and fresh
client outlives rejection.
`spec/source-private-c-import-transport/outcomes.json` checks private
module-owned `safe fn` C imports (`libm` shape) and function-local `extern "C"`
imports duplicating a runtime-role symbol (`c_str::strlen` shape), plus private
module access rejection in fresh clients.
`spec/source-pointer-lint-transport/outcomes.json` checks a free function and
an inherent method carrying `#[rustc_as_ptr]` across a separate crate boundary.
The free function also carries a `#[must_use]` reason. The client reads the
returned pointers and a wrong-result client checks the regular type rule.
`spec/source-final-method-transport/outcomes.json` checks a provided final
trait method, an overridable sibling, and an attempted override of the final
method in a fresh client.
`spec/source-specialization-transport/outcomes.json` checks a blanket array
impl and a specializing impl in one provider. The fresh client observes the
default and overriding methods, the inherited const argument and the
inherited associated type. The rejection checks an override of a final
parent method.
`spec/source-specialization-policies/outcomes.json` checks the blanket and
specialized calls for both specialization-trait policies. One fresh client
also specializes using the imported trait. A client that implements the
always-applicable trait without requesting specialization is rejected.
`spec/source-feature-relationships/outcomes.json` checks that a fresh client
can request the feature named directly by an imported API's `implied_by`.
It checks reverse and chained implication, a missing request, and the
diagnostic for the previous name of a feature.
`spec/source-unwind-marker-transport/outcomes.json` checks the diagnostic
identities of two safe auto traits across a separate crate boundary. Native
clients prove the owned and shared cases, a unique reference fails the
provider's negative impl, and a foreign diagnostic owner is rejected.
`spec/source-rust-call-impl-transport/outcomes.json` publishes an
`extern "rust-call"` implementation and calls the implementation's body
with two different inputs in a fresh native client.
`spec/source-pinned-receiver-transport/outcomes.json` calls a trait method
with `Pin<&mut Self>` and a const method with `Pin<&Self>`. Both
implementations' `Self` types already contain a distinct captured lifetime.
`spec/source-internal-c-transport/outcomes.json` tests the PA30 calling
convention in a source artifact. A fresh client instantiates a generic
provider that calls a private, mangled C-ABI definition with a record.
`spec/source-nested-receiver-transport/outcomes.json` calls methods whose
receivers contain two reference layers. Fresh native clients observe a
change to both a shared and a mutable reference through the outer borrow.
`spec/source-deprecated-macro-transport/outcomes.json` covers direct and aliased
macro calls through a separately compiled provider, caller lint policy,
scheduled deprecation, and annotations on re-exports with current and
deprecated targets. The native observer checks the results of all five calls.
`spec/source-const-trait-transport/outcomes.json` checks general v14 non-role
`const trait` and `const unsafe trait` declarations, `const impl` and
`const unsafe impl` unwritten-const methods (including lifetime-capturing
impls), conditional provided defaults, `[const]` and `const` trait bounds, and
`#[rustc_non_const_trait_method]` runtime-only methods across fresh clients.
`spec/source-declared-intrinsic-transport/outcomes.json` checks general v14
`#[rustc_intrinsic]` declarations (bodyless, fallback-bodied, and
`miri::intrinsic_fallback_is_spec`) and `#[rustc_comptime]` free and inherent
functions across fresh clients, including runtime-call rejection and v13
refusal.
`spec/source-async-drop-transport/outcomes.json` checks v14 transport of
`AsyncDrop`, `async_drop_in_place`, and required trait `async fn` opaque future
signatures across fresh clients, plus v13 refusal.
`spec/source-rpit-transport/outcomes.json` checks general v14 return-position
`impl Trait` transport across fresh clients: lifetime-capturing inherent RPIT
with a private concrete hidden type, `+ use<...>` precise captures,
`impl [const] Trait` bounds evaluated at compile time, higher-ranked and
conditional closure-returning helpers, hidden-type opacity enforcement, and v13
refusal.
`spec/source-function-header-extensions/outcomes.json` checks v14 transport of
destructured tuple/struct function parameters and generic tuple projections,
private `unsafe extern "unadjusted"` imports (including tuple-returning and
nominal/pointer forms), and safe/`const` free and inherent `#[target_feature]`
functions with contextual safe call/coercion enforcement and v13 refusal.
`spec/source-inherent-const-and-tracked-traits/outcomes.json` checks v14
transport of inherent `const impl` methods (compile-time and runtime, plus
non-const bound rejection), Core builtin inherent impls (`str`, `[u8]`,
`[T; N]`, `*const T`, `*mut T`), and trait/trait-impl `#[track_caller]`
propagation (including client impl inheritance and caller line forwarding).
`spec/source-free-and-inherent-const-originals/outcomes.json` checks v14
original-body transport of free non-scalar constants (arrays, `&str`, `&[u8]`,
`&[u8; N]`, nominal records with interior mutability, and function-local
arrays), closed inherent non-ADT constants, and inherent `const impl`
constants, across both CTFE and runtime client reads plus non-const bound and
v13 rejections.
Run `scripts/check_source_artifact_clients.py --case CASE` with the case
directory name and the pinned compiler.

`spec/source-comparison-role-transport/outcomes.json` checks the
`PartialEq::ne` default through its actual required `eq` member. A
fresh client selects implementations with both the default and an
explicit, different `Rhs` type. It also calls the provided ordering
methods and checks comparisons where `partial_cmp` returns `None`. Run
`scripts/check_comparison_role_transport.py` with the pinned compiler.

`spec/source-bounded-alias-transport/outcomes.json` declares a source library
with the two associated-type projections used by `core`'s `ChangeOutputType`.
Fresh clients exercise a valid application, a missing implementation and
an inaccessible alias. A separate provider uses a block-local type alias
within a function and a fresh client calls that exported function. The
const-parameter provider exercises a named array length and its type.

`spec/non-exhaustive-transport/outcomes.json` covers construction and matching
with non-exhaustive structs and an enum. `spec/source-nominal-layout/outcomes.json`
covers alignment, packing, and indirect C ABI arguments.
`spec/source-storage-transport/outcomes.json` covers imported storage wrapper
roles and a structurally similar ordinary type.
`spec/source-union-transport/outcomes.json` covers overlapping storage and
active-field rules for imported unions.
`spec/source-wrapper-transport/outcomes.json` checks the imported variadic
cursor's C ABI and the coherence rule for the fundamental Pin wrapper.
`spec/source-pin-constructor-transport/outcomes.json` checks the actual
`Ptr: Deref` constructor bound and observes the pointer recovered from an
imported Pin in a separately linked client. Run
`scripts/check_pin_constructor_transport.py` with the pinned Rust compiler.
`spec/source-const-deref-transport/outcomes.json` checks the const `Deref`
and `DerefMut` reference implementations through const evaluation and native
Pin mutation in a fresh client. A provider function also calls the constructor
with an opened borrow inside its Pin type argument.
Run `scripts/check_const_deref_transport.py`.
`spec/source-drop-default-transport/outcomes.json` uses the pinned `Drop`
forwarding body with a reference-based Pin companion. A fresh client
observes one destructor effect from its own pinned implementation and
another through the provider’s pinned override and `drop_glue`. A separate
provider gives the default body its own fixture feature so the test can
check that using the default requires that feature. Run
`scripts/check_source_drop_defaults.py` with the prebuilt compilers.
`spec/source-discriminant-transport/outcomes.json` checks the pinned
DiscriminantKind declaration and its associated bounds. A fresh client
normalizes the result for an imported enum, a local enum and a record.
Run `scripts/check_discriminant_transport.py` with the prebuilt compilers.
`spec/source-alloc-layout-transport/outcomes.json` checks the pinned Layout
fields and the transparent Alignment storage with its complete x86-64 enum.
A fresh client observes the imported type’s const size and alignment. Run
`scripts/check_alloc_layout_transport.py` with the prebuilt compilers.
`spec/source-panic-format-transport/outcomes.json` checks the imported
panic and formatting structures, field types, member visibility, and the
fresh crate's own panic handler.
`spec/source-nominal-outlives/outcomes.json` checks explicit lifetime bounds
in imported struct and enum headers.
Run the declared case with
`scripts/check_source_nominal_transport.py` to check fresh RustGM clients
against the pinned Rust compiler.
`spec/source-weak-panic-transport/outcomes.json` checks the two private weak
panic imports, the fresh handler link, and forged exact-symbol rows.
`spec/source-regional-impl-transport/outcomes.json` checks trait selection
and native execution with an impl's captured lifetime, its associated type
definition, and a trait's own written lifetime.
`spec/source-associated-family-transport/outcomes.json` checks that a fresh
client can implement an imported associated type family and must preserve its
lifetime requirements. Run `scripts/check_associated_family_transport.py`
with the prebuilt RustGM and pinned Rust compilers.
`spec/source-impl-associated-family-transport/outcomes.json` checks the other
direction. A fresh client projects the provider's family and observes the
lifetime declared by the member and the lifetime captured from its impl.
`spec/source-impl-associated-where-transport/outcomes.json` exercises the
same provider-owned family with a written `Self: 'a` requirement.
`spec/source-runtime-panic-transport/outcomes.json` checks the fresh
`panic_fmt` and `panic_nounwind` call signatures, caller location, and
invalid role bindings. Run `scripts/check_runtime_panic_transport.py` with
the pinned Rust compiler.
`spec/source-panic-display-transport/outcomes.json` checks the fresh
`panic_display` call's actual `Display` bound, runtime body, and caller
location. A fresh const function also calls the independent checked formatting
helper. The const-evaluation cases cover a reached string panic and an
inadmissible non-string payload. Run `scripts/check_panic_display_transport.py`
with pinned Rust.
`spec/source-try-protocol-transport/outcomes.json` checks both branches of a
fresh client's `?` operation against ordinary and const trait declarations,
including the associated bounds on the residual. Run
`scripts/check_try_protocol_transport.py` with the prebuilt compilers.
`spec/source-clone-transport/outcomes.json` checks a fresh implementation of
the provider's const `Clone` and `TrivialClone` declarations. Run
`scripts/check_clone_role_transport.py` with the prebuilt compilers.
The `--case default` variant runs the actual `clone_from` body and checks its
late borrow binders and conditional `Destruct` premise.
The `--case constant` variant also evaluates the imported body for a
constant initializer and rejects an ordinary implementation at that call.
`spec/source-iteration-transport/outcomes.json` checks item and empty paths
through a fresh client's imported `Iterator::next`, `IntoIterator::into_iter`,
and `Option` declarations. Run `scripts/check_iteration_role_transport.py`
with the prebuilt compilers.
The `--case blanket` variant uses the provider's const blanket with a local
ordinary iterator. The `--case blanket-const` variant also evaluates the
imported `into_iter` body in a constant initializer. The `--case size-hint`
variant calls the actual provided default in native and const execution and
checks both fields of its returned tuple.
The `--case by-ref` variant updates the original iterator through the default's
returned borrow in both paths and checks that the borrow cannot escape.
The `--case fold` variant runs the actual conditional `Iterator::fold` default
in native and const execution across multi-item and empty iterators without
enabling `const_precise_live_drops` in the reader, and rejects non-const
iterators, non-const callbacks, and altered callback premises.
The `--case last` variant runs the actual `Iterator::last` default calling
`self.fold(Maybe::Absent, some)` with its nested function-item helper in native
and const execution, and rejects non-const iterators and altered item premises.
The `--case count` variant runs the actual `Iterator::count` default alongside
the transported `const trait Add` companion role and `const impl Add for usize`
in native and const execution (with a nested `const fn add_one` helper, as
unchanged pinned `core::iter::Iterator::count`'s non-capturing `const` closure
callback stays gated on separate closure-body transport), and rejects non-const
iterators, non-const `Add` implementations, and altered item premises.
`spec/source-precise-cleanup-transport/outcomes.json` checks an imported generic
enum move in native and const execution. Its reader has no precise-drop feature,
and the same provider without the feature rejects the potential destructor.
Run `scripts/check_precise_cleanup_transport.py` with the prebuilt compilers.
`spec/source-enum-role-transport/outcomes.json` checks the provider's actual
Option, Result, and Ordering declarations in fresh clients. It also rejects
swapped Option variants and a redirected Result diagnostic owner. Run
`scripts/check_enum_role_transport.py` with the prebuilt compilers.
`spec/source-nominal-const-formals/outcomes.json` checks fresh applications of
imported enum and record const parameters and rejects a different nominal
type. Run `scripts/check_nominal_const_formals.py` with the prebuilt compilers.

`spec/source-type-default-transport/outcomes.json` checks omitted type
arguments for an enum, a struct with a function pointer, and traits with
closed and projection defaults. Run `scripts/check_type_default_transport.py`
with the prebuilt compilers.
`spec/source-const-default-transport/outcomes.json` checks the default array
length and a record-valued trait argument in a fresh client. Run
`scripts/check_const_default_transport.py` with the prebuilt compilers.
`spec/source-enum-const-arguments/outcomes.json` checks distinct enum values
in const arguments inside imported generic bodies. Run
`scripts/check_enum_const_arguments.py` with the prebuilt compilers.

`spec/source-guard-transport/outcomes.json` covers the exact overflow hook
selected while lowering arithmetic in a fresh client. Run
`scripts/check_guard_role_transport.py` with the prebuilt RustGM and pinned Rust
compilers.

`spec/source-location-transport/outcomes.json` declares the caller records for
a tracked overflow guard and a direct call. Run
`scripts/check_location_role_transport.py` to check each hidden pointer, the
filename bytes and source coordinates, and invalid role bindings.
The forwarding variant imports `Location::caller()` itself and observes
runtime and const-initializer coordinates in both compilers. Run
`scripts/check_caller_location_forwarding.py` for that case.

`spec/source-layout-intrinsics/outcomes.json` declares bodyless layout
intrinsics and their `SizedTypeProperties` defaults. Run
`scripts/check_layout_intrinsic_transport.py` to compare a fresh native
client with pinned rustc and check malformed metadata and older readers.

`spec/source-drop-glue-transport/outcomes.json` declares an imported glue
helper, a local destructor, and an ordinary provider function. Run
`scripts/check_drop_glue_transport.py` to compare direct and private-wrapper
calls with pinned rustc and check explicit destructor calls and invalid role
bindings. Other cases observe provider-owned destructors for a closed type
and a generic record with its implementation type parameters declared in
reverse order.

The `spec/future-deprecation-lint/`, `spec/staged-impl-lint/`,
`spec/bootstrap-doc-options/`, and `spec/source-diagnostic-lints/` cases declare diagnostics needed before the
pinned `core` build. Run their `lint-cases.json` manifests with
`scripts/check_bootstrap_lints.py` against a prebuilt compiler.

`spec/explicit-dynamic-call-members/outcomes.json` declares the borrowed dynamic
rust-call member cases, the Box callable foundation and the ordered C observer
traces. The ownership suite selects them through `box_contents`.

`spec/bool-niches/` owns21 source layout/value contracts and three C observers:
bool payloads use bytes0/1, and the companion uses2. Source constants, validity,
runtime construction, statics and actual destructor selection agree with Rust;
the course policy stays separate. One further unused-value nesting positive
remains required in pending.json. See the
[checkpoint](../../docs/pa31-bool-niches.md) for exact qualification.

`spec/zero-sized-niche-companions/` retains eleven independently declared source
layout outcomes for core's `Result<(), Repr>` assertion: unit, PhantomData and
aligned zero-sized fields share an existing carrier in either variant order.
CLI typing, const matching/transmute, prepared lowering and scalar/out-pointer
ABI checks pass; tagged and Option controls remain. See the
[checkpoint](../../docs/pa31-zero-sized-niche-companions.md) for exact qualification
and remaining bool/general-niche work.

`spec/field-source/` retains the complete pinned Field module and sixteen
independently frozen no_core header/consumer controls, each checked in metadata
and object modes. Actual original headers, unused alternatives, unrelated trait
and inherent member owners accept; target/arity/body/explicit-impl/packed-demand
opponents reject for their recorded causes. Earlier setup failures are preserved.
Compiler-built Field proof, OFFSET CTFE, full reflection and transport remain
separate demanded contracts; no RustGM candidate or native execution is claimed.

`spec/source-negative-patterns/` freezes five no_core negative literal pattern
outcomes. A negated literal pattern requires the `neg` language item and
`T: Neg`; positive ranges need neither. The candidate matches all five.

`spec/full-drop-source/` retains the complete pinned Drop source in twelve
independently predicted providers, with four real ordinary/pinned/generic native
traces. The selected runtime callable retains the actual provided body rather
than assuming every override has the ordinary destructor ABI. Declaration-only
legality, implementation registration and executable proof remain distinct.

`spec/type-reflection/` owns 27 independently declared source outcomes for
`type_info`/`type_id`, actual renamed/generic/field data, target/duplicate/feature
opponents and an ordinary native field observer. Its versioned contracts preserve
no_core setup failures separately from the qualified v3 inputs. Actual reflection
provenance/constant evaluation and imported consumers remain PA25/29 dependencies.

`spec/diagnostic-values/` freezes22 independently declared source outcomes and
one native observer for nested attribute macros, opaque expression forwarding,
real aliases/shadowing, inline/external module scope, cfg removal and hard
payload/feature/duplicate rejection. The contract binds the actual upstream
legacy integer-module attribute and every source/data file. This is a source
identity consumer of PA8 expansion; complete attribute consumers and imported
authority retain PA41/29 requirements. See the packet README and qualification.

`spec/source-optimize/` owns the declared 49-case source optimizer-intent packet,
including body/closure/trait targets, macro authority, independent inline policy,
const/unsafe/borrow opponents and a native C observer. Its contract and primary
map distinguish local source intent from imported transport and whole-library
artifacts. Independent and candidate outcomes are recorded separately in its
qualification file.

`spec/source-object-autos/` has 14 inputs on how source-declared auto traits
classify PA23 object bounds. Their pinned Rust outcomes (28 checks) were frozen
before observation, and six v1 no_core setup failures are kept. A custom auto
trait beside a principal is still a recorded candidate gap. See the
[checkpoint](../../docs/parallel/object-auto-principals.md).

`spec/source-offset-of/provider/reached-contract.json` adds an independently
frozen direct intrinsic consumer; it does not replace the original macro exit.
The actual source pipeline and locked backend now match `1 4 8 0 0 8 16`,
including generic tagged/niche layouts and same-instance fields. The
[kernel record](../../docs/pa31-reached-offset-kernel.md) retains the original
layout mismatch, current source/operand guards and remaining builtin/DST work.

`spec/metavariable-expressions/` retains independently declared count/ignore/
index/len/escaped-dollar protocols, genuine feature/hygiene opponents and a
separate executable consumer. The 69-test combined gate and PA7/PA8 text suites
pass. The native companion matches pinned Rust's `3 3 2 33`; source macro
metadata transport and whole-library execution remain required. The protocol
README records the retained failed hypotheses and development-build overhead.

`spec/metavariable-concat/` retains LIB-039's original invoked-name reducer and
feature opponent plus twenty protocol sources. Forty new pinned library-metadata
observations cover operand categories, repetition, forwarding, definition-site
hygiene and unused/disabled feature authority. Their predictions all match;
the integrated compiler now passes those syntax and lookup controls.
See the protocol README for the current qualified scope; no native concat claim.
`spec/formatter-derives/` freezes the actual Alignment, Sign, DebugAsHex,
FormattingOptions, Error and Ordering declaration fragments for the source panic
prerequisite family. Their original enabled derive lists and attributes remain
unchanged. The contract separates this source freeze from the still-required
complete independent protocol, candidate consumers and runtime qualification.

`spec/foreign-types/` freezes 17 new no_core provider inputs for genuine extern
type identity, pointer metadata, direct/tail sizing, privacy/forms and exact
feature-token authority. Three separate source Freeze opponents bring the actual
independent total to 40 metadata observations, retaining six prediction
differences and genuine explicit raw-pointer impl authority. The contracts separate
metadata observations from
candidate support, layout and runtime permission; no opaque type is modeled as
an empty aggregate.

`spec/pointee-normalization/` freezes ten new source-provider hypotheses for
actual Pointee selection and Metadata normalization, with separate 2021/2024
metadata expectations. The sources cover unit/length results, generic tails,
unresolved versus Sized parameters, real DynMetadata applications/regions and
input/result obligations. Their twenty metadata observations retain ten
hypothesis disagreements, including missing Copy protocol prerequisites; the
initial predictions and all original source bytes remain retained. Six separately
frozen setup successors isolate those prerequisites and input formation.
A separately frozen `stack-selection.rs` source directs a genuine Metadata
result into another trait's argument and a real generic body call. Its two
edition predictions are status zero/no warnings; it does not repeat the 38
collected observations. Six focused candidate groups now pass with source-identical production across
retained runs; they exercise both normalizers, body typing and real region proof.
The stack source has not received a new independent oracle observation. This
does not grant pointer intrinsic, foreign VTable layout, runtime or transport
permission. See [the consumer checkpoint](../../docs/pointee-metadata-consumers.md).

`spec/declarative-macros/trait-members/` retains seven independently checked
scoped trait-method contracts for LIB-002, with fourteen metadata/object
observations and five native programs. They separate opaque trait discovery,
definition-site versus captured imports, and sibling member identities. The
candidate consumers and scoped invocation remain required; the directory's
review records the evidence without activating a grading manifest.

`spec/library-stability/` retains 31 independently qualified local/client
hypotheses and two providers. Its `contract.json` binds exact sources, declared
outcomes and original evidence. Eight clients executed with pinned rustc; local
library cases are metadata-only checks. Candidate implementation and maintainer
registration remain pending. See the [stability investigation](../../docs/pa31-library-stability.md),
including the retained module-stability confounder and corrected controls.

`spec/needs-drop/` retains independently declared source-provider inputs for the
actual `needs_drop<T: ?Sized>` intrinsic and its ordinary const-block wrapper.
The grouped maintainer `needs_drop_provider` tests discover these files directly;
this does not activate PA31. `contract.json` records the fifteen original
positive/negative source hashes and independent expected outcomes. `work/`
contains thirteen separately declared width/repetition/noise controls.

The small provider uses actual attributed declarations, not the complete pinned
Drop/Pin implementation. Full default-method, Freeze/drop_glue and conditional
destruction support remain required. Public generic/trait metadata and executable
entry readiness are distinct from checked LowIR/native kernel qualification.
See [the source-query review](../../docs/pa28-source-needs-drop.md).

`spec/drop-glue/` retains exact independently declared helper/cleanup sources and
C observers. Its contract separates the initial runtime family and semantic
opposites from still-required const and extra-role contexts. The grouped
`glue_provider` maintainer tests use the runtime inputs directly; registration
does not claim complete Drop/Pin, const or unsized support. See
[the destruction-helper review](../../docs/pa31-source-drop-glue.md).

`spec/source-freeze/formation/typed-depth-*.rs` retains six byte-identical
copies of the frozen whole-caller alias-depth inputs (depth 8/32/128, with
0/128 unrelated nominal declarations). Their explicit hashes, source profile,
independent observations and required native 7 outcomes are recorded in
[typed-depth-contract.json](spec/source-freeze/formation/typed-depth-contract.json).
The private `typed_sizing_work` controls measure actual caller inference and
canonical work plus retained proof-map storage; the grouped `provider_traits`
native test executes every copied source. This is development coverage, not a
PA31 manifest or whole-core acceptance. See the
[source-sizing review](../../docs/pa31-source-sizing-reuse.md).

Required families: lang-item identity and signatures; intrinsic declarations and const eligibility; builtin expansion and capability answers; duplicate and forged bindings; panic-abort runtime boundary.

`spec/trait-default-effects/` preserves the original const-trait provided-body
hypotheses, their independent falsifications, and a distinct declared no_core
provider family. Grouped `provider_traits::default_methods` controls check
defining Conditional context separately from executable const eligibility.
See the [default-body context review](../../docs/pa31-default-defining-context.md).

`spec/source-const-callable/` retains the unchanged const function-item/u8
callback positive, runtime pointer opposites, declared root-entry controls and
8/32/128 repeated reached calls. Its contract records twelve independent
source/object outcomes and nine native expectations. Grouped `provider_traits`
tests use the sources directly; actual candidate execution, per-use payment,
private ownership checks and native observations remain distinct. The callback
with its own Conditional debt is Rust-positive and remains required beyond the
first executable profile. See the
[const callable review](../../docs/pa31-const-callable-execution.md).

Follow the [owning brief](../README.md) and
[library bootstrap plan](../../docs/library-bootstrap-roadmap.md).
Declare independent outcomes before creating text references. Register every
input in a nonempty `manifest.json` when the stage is ready for activation;
no undiscovered fixtures or empty-suite success. Preserve upstream checksums,
configuration/build provenance and linked native output evidence.

`spec/unsizing-roles/` preserves actual Unsize/CoerceUnsized source declarations,
independent goal/opposing contracts and dyn requirement width/caller controls.
Grouped `coercion_provider` tests qualify the bounded source-role family while
retaining valid unsupported nominal/header sources as required positives. This
is a prerequisite for runtime unsized cleanup, not cleanup completion. See
[the source unsizing review](../../docs/pa31-source-unsizing.md).

`spec/source-const-payment/` retains declared const-impl overlap/body legality and
intrinsic-versus-ordinary-name controls. `work/` contains exact copies of the
previously independently qualified reached-call, caller-definition, full-instance
and unrelated-definition inputs. The grouped `provider_traits` source/native
tests and private `reached_work` controls consume them; the Rust-positive
conditional intrinsic stays explicitly unsupported. No references or PA31
activation are implied. See [the per-use payment review](../../docs/pa31-reached-const-payment.md).

`spec/drop-glue-slices/` retains the original ZST slice helper and14 independently
settled runtime/borrow controls. Grouped `glue_provider::unsized_elements` tests
own its focused source/native coverage. The worker slice implementation is focused source/native qualified; combined
publication is separate. Dyn, owned Box and CTFE remain required work.
See [the slice-helper boundary](../../docs/pa31-slice-drop-glue.md).

`spec/source-header-transport/` records source-provider/client hypotheses for
actual sizing, Copy/Clone/default-method, Destruct/Freeze and receiver transport.
Its historical hypothesis disagreements are retained separately from corrected
Rust/native controls. This preparation does not enable generic source-role
metadata or source-sysroot client policy; see the scoped interface review.

`spec/drop-glue-dyn/` retains 14 independently settled source contracts and ten
native observers, including the unchanged original dyn helper. Grouped
`glue_provider::virtual_receivers` tests own its focused runtime/null/ordered
cleanup coverage. Lazy exposed-only recipes preserve ordinary body proof flags;
CTFE, Box ordering and unsized tails remain required separately. See
[the dynamic-helper boundary](../../docs/pa31-dyn-drop-glue.md).

`spec/const-eval-select-runtime/` retains21 independently settled source contexts
for runtime callback selection, including13 native observers and the full
attributed declaration. Grouped `callback_provider` tests cover runtime
items/pointers, owned tuple transport and source opposites. The accepted CTFE
program remains required; the malformed-header rustc ICE is a separate compiler
robustness observation. Candidate qualification is pending.

`spec/source-macro-paths/` retains six authored source-provider macro lookup
controls with twelve independent metadata/object observations. The corrected
candidate contract uses complete expansion and resolution; the earlier names
view alone does not qualify macro-call semantics. Grouped
`provider_traits::environment_names` tests check forward/renamed actual macro
identity and intended missing-name diagnostics without bootstrap declarations.
See [the preserved input and view distinction](spec/source-macro-paths/README.md).

`spec/declarative-macros/method-scopes/` retains eleven independent trait-lookup
scope controls: 22 metadata/object observations and six native programs. Original
parenthesized-tail hypothesis disagreements remain visible beside the distinct
brace/semicolon recovery contract. The consumer implementation must retain actual
item/statement-macro block boundaries before expansion, including empty results.
These contracts do not activate scoped invocation or the assignment.

`spec/declarative-macros/member-conformance/` retains eight independent impl-member
contracts: sixteen metadata/object observations and four native programs. Methods,
associated types and constants match after adjustment against the actual trait
container; duplicate canonical mappings must be rejected. Captured names and
unrelated opaque declarations remain distinct. Candidate conformance is separate
from these independent observations and from complete scoped invocation support.

`spec/early-copy-readiness/` declares LIB-004's unchanged early selector source,
fifteen additive source cases and native observers. Its contract distinguishes
pending implementation validation from absent Copy. The generic Clone
prerequisite now uses its real defining environment and is a required positive;
other unsupported const/lifetime/nominal owner families remain explicit. See the
[readiness review](../../docs/pa31-early-copy-readiness.md). Independent outcomes
are separate from the pending compiler qualification; PA31 remains planned.

`spec/source-phantom/` freezes the actual source unit-marker and selected impl
bodies for logical variance/ownership versus physical fieldless storage. Its
contract records independent outcomes separately from candidate qualification;
Location/caller tracking and the complete panic path remain required.

`spec/final-methods/` freezes eighteen new final-associated-function sources
with separate metadata predictions in both editions and four still-unrun native
outcomes. They distinguish final trait bodies/override prohibition, ordinary
provided overrides, dynamic static-versus-virtual calls, actual source Share,
exact keyword authority and inactive syntax. The initial contract is retained
even when observations disprove a prediction. This does not activate PA31.

`spec/source-location/` plans genuine source `Location` Copy/Clone expansion and
field obligations, with NonNull/PhantomData fields preserved. Caller tracking,
Debug/formatting and false assertion execution remain separate requirements.

`spec/builtin-derive-helpers/` freezes nineteen new source builtin helper-list
declarations and opposing owner/form/gate/scope inputs, with 38 independent
metadata predictions. Declaration data grants neither derive execution nor
helper use; actual selected-derive ownership is a separate consumer requirement.

`spec/source-try-blocks/` freezes genuine source feature/endpoint and residual
opponents for the original `ops/index_range.rs` try blocks. The pinned checks
collected 38 metadata observations, zero infrastructure failures; four initial
predictions disagreed and remain bound to raw diagnostics. A forwarded keyword
with a definition-owned block accepts, while whole-expression and both-endpoint
caller captures retain caller gating. Homogeneous try-block residuals differ from
function-level conversion. The first grammar checkpoint retains explicit semantic
unsupported at active TryBlock/`?` checking; real Try/FromResidual/branch/from_output,
residual reconstruction, ownership and native execution remain required PA26/31
work. No Default derive or assignment activation follows from this syntax work.

The grammar/feature producer is focused-qualified at
`cd80733707747600e0c70449246b4304f5acaa86`: one standard six-control gate passed
metadata, full formatting, global architecture, strict private Clippy, build and
all six tests in 119.03 seconds. Receipt
`obj/qualification/fast/1793056439747228259/receipt.json`, SHA-256
`af6f11d1a34da7ddac65a2ec43f01ecb34e988005b552aae2c5cd846a2edf48b`.
The separate cold timeout and continuation's five-pass/one-fail result remain
retained as failures; neither is combined into a claimed five-minute pass.

The same sparse gate owner now measures 88 bytes (previously 56) for every
existing item-gate owner as well as new expression owners. A try expression row is
32 bytes and retains its actual node/body edge, block/keyword spans and both
sealed contexts. Item rows stay 24 bytes. Packed original/transfer prefixes stay
8 bytes. Actual Kind28, Node36, Item64, Syntax312, Unit688, Extent104,
Original160/Saved44, Report3040 and Engine4088 are unchanged. Widths 8/32/128
retain capacities 8/32/128 and total column payload 344/1112/4184 bytes; attempted
work is 54/222/894 steps. Ordinary no-gate syntax has no sparse owner allocation.
These are type/capacity/accounting observations, not allocator counts.

The PA4 `control/try-block.rs` and `control/try-needs-block.rs` inputs declare
syntax-only outcomes; their official selected references are pending integration.
The executable source Try protocol, homogeneous residual reconstruction, real
branch/constructor calls, scope exits and native proof remain required. Language
roles 35–41 and runtime plans are approved next work, not implemented by this
qualified grammar producer.

`spec/source-const-closures/` records pinned keyword authority, cfg-removal and
edition-fragment observations. Grammar gates do not grant PA25 execution.
`spec/scoped-builtin-declarations/` wraps the unchanged original Iter declaration
for LIB-038. Independent metadata accepts it; current RustGM explicitly rejects
its scoped declaration kind. No coroutine expansion or native execution is claimed.

The separate executable successor freezes seven genuine no-core protocol sources
in `source-try-blocks/execution-contract.json`. Fourteen pinned metadata
observations completed without infrastructure failures. Four initial predictions
were wrong: removing the Try trait tag alone still accepts when the actual
methods remain tagged, and the unused wrong-output body reports E0271. Initial
predictions and all source bytes/raw diagnostics remain retained. At the initial freeze the two native
outcomes were separate, unobserved predictions; metadata acceptance alone did not
qualify them.

The executable consumer retains the actual tagged method parents, associated
Output/Residual declarations and two single-field variants of the same real
ControlFlow enum. It instantiates ordinary source callables, retains two calls
for question-mark sites under the existing call-context owner, and uses existing
lexical frames, CFG branches, moves and drop exits. A homogeneous try block calls
the actual into_try_type function on residual exit; a function exit calls actual
from_residual. No residual algebra law or synthetic Option/Result constructor is
substituted for those bodies. Imported protocol/plan transport and typed
heterogeneous try syntax remain closed. Compiler and body-proof controls are qualified below; candidate CLI/native
execution remains a separate pending check. Actual cold capacities and enclosing
layout observations are recorded below.

The executable compiler/body checkpoint is qualified at `1cae78716`: standard
focused validation `1793063696757195473` passed all six exact controls in 114.86s,
including metadata, format, global architecture, strict private Clippy and build.
The actual full source protocol, optional trait tag, nearest lexical targets,
loop/drop exits, move and lifetime opponents, changed-image/gate authentication
and cumulative failure controls pass. The original seven source files remain
byte-identical to the independent 14-observation contract. Native outcomes remain
separate, pending predictions; two C observers now freeze the actual exported
functions and drop-event stream. No native result is inferred from CFG success.

The shared PA21 correction closes a pre-existing ordinary result-supertrait gap:
one completed result closure builds one exact projection-equality index, then
uses one existing Normalizer across consequence argument roots. Missing,
conflicting, cyclic and quantified cases gain no guessed equality. Existing
ResultBound selection still requires its real parent proof. The real implicit
`into_try_type` function also demands the same callable template as a written
function use, through the existing declaration kernel; no ItemUse is invented.
The ordinary PA21 bridge and missing-equality opponent both pass. Its one new
active text case still requires official selected generation after integration.

Actual retained Try Plan is 48 bytes. CallContexts is 48 (the earlier observed
owner was 24); CallTypes=704, Frame=48, State=2776, Operation=16, NodeFacts=80 and
Catalog=1000. Frame/CallTypes/State before widths were not observed, so no before
values are inferred. The transient and retained plan Vec fields each occupy 24
bytes even when empty; the no-Try source leaves the optional retained owner absent.
At widths 8/32/128, plan capacities are exactly 8/32/128 and plan payloads
384/1536/6144 bytes, with inference steps 4885/16069/60805. The shared 32-level
consequence DAG paid work1127/bytes10944, with Normalizer=368; warm reads and
failed attempts remain charged. No Normalizer fields or ordinary fold mode changed.

The earlier static helper-arity failure and 276.22s build timeout are retained as
failed observations. The following warm run passed statics/build but only 2/6
controls, exposing the genuine implicit-template demand gap; that source was
corrected before the six-control passing run. Imported protocol/plan transport,
typed heterogeneous try syntax and unrelated const-closure execution stay closed.

Independent native observations now distinguish the language bodies from no-core
codegen prerequisites. The original protocol source executes exactly
`7 23 31 17 23 43 19\n`. The original Drop source passes metadata but object
generation requires Freeze; the first separately frozen Freeze companion then
requires drop_glue. Both failed codegen predictions and original sources remain
retained. `source-native-complete-drop.rs` preserves every original Drop program
body and appends the genuine Freeze and existing source Destruct/drop_glue
declarations from `source-freeze/automatic-cleanup.rs`; its pinned native output
is exactly `21\n`. These are new native observations, not repeated metadata
checks. RustGM native parity remains pending the integrated qualified CLI and
locked prebuilt backend against the two frozen observers. No original-input or
original-Drop native success is claimed from these companions.

The final public CLI execution adapters are `source-execute-protocol.rs` and
`source-execute-drop.rs`. Each retains its complete provider as an exact prefix
and appends only an exported observer entry plus genuine Rust main. Its paired C
observer supplies main only for the Rust object link; the candidate LowIR program
supplies its own actual entry. Both adapters independently execute the expected
outputs with pinned Rust (six commands, 0.349s, no disagreements). Candidate
commands use `--emit-lowir --edition=2024 --source-core minicore@try_protocol
--crate-name minicore --crate-disambiguator try_protocol`; no library/publication
profile is requested. Actual combined CLI and locked-backend native executions
remain pending, with the imported protocol and artifact fences retained.

The persistent-accounting successor is qualified at `30ffca330` on the normally
merged current root source. The shared observed Folder now prepays canonical
Store nodes, child/lifetime lists, mixed arguments and trait applications before
growth, including normalization resume and binder completion. Consequence
lookups use existing canonical identities without insertion. Ordinary public
interner signatures and canonicalize/probe/validate ordering remain unchanged;
no Store, Bound or Normalizer fields were added.

The exact six-control gate `1793066606130575832` passed in 171.74s with both
production and private strict Clippy, metadata, format, global architecture and
build. Failed Store-growth attempts preserve all prior identities and charge
cumulative retries; warm hits, shared inputs and real binder reconstruction pass.
The transient Mutable Folder measures 24 bytes; no predecessor measurement was
retained, so only its additional borrowed payer reference is reported as a source
delta. Normalizer remains 368 bytes. The shared 32-level control now pays
work2064/bytes30336, covering persistent Store growth omitted from the earlier
1127/10944 accounting. The dedicated Store reconstruction control pays1984 bytes.
Every reported Try capacity, plan payload, enclosing size and inference-step
observation above remains unchanged. The first same-source attempt retained
successful static checks but timed out during build; the following unchanged
warm run is the actual passing bounded gate. Native execution and source
observations were not repeated for this accounting correction.

The frozen public CLI execution adapters are now candidate-native qualified on
combined source `346f598ba`, immutable CLI SHA
`4585cb94c2611a367b2cebc3a89eada35fd14931893a3b09d4f5eabe9a983e50`.
The unchanged plan/runner completed eight commands and both native executions in
4.935s, with exact outputs `7 23 31 17 23 43 19\n` and `21\n` and empty
compiler/backend/link/runtime stderr. Binding
`a4352f3508e4b2baf87a3889680e6be93b247a872207248826ead757c5af6d30`
and results `4b6a8bda85013d8f29e7d833db912413434697c7f330fa8be0bc17dc09f9034b`
retain source-prefix, current source-production, compiler and locked backend
identity. Successful objects/executables were removed after hashing; LowIR and
raw streams remain retained. Original missing-Freeze/drop_glue codegen failures,
all seven original source bytes and independent observations remain preserved.
No artifact/foreign protocol transport or const-closure execution is implied.


`spec/higher-ranked-const-bounds/contract.json` freezes LIB-040's binder/modifier
order, impl Trait, reversed-order, lifetime and feature-gate sources. These
maintainer protocol fixtures do not activate the planned assignment.

`spec/source-slice-methods/` freezes the genuine string/slice len/as_bytes body chain, inherent role target and no-implicit-autoref marker contracts. The independent safe-reference consumer executes `6 3 4`; setup ICE and generic Copy-prerequisite disagreement remain retained. Candidate source/const/body proof and locked-backend native execution now pass on e08a1cd56; source CLI missing/wrong-owner opponents retain real method-lookup denial. The full upstream Metadata/DynMetadata and panic/Formatter path remain required.


`spec/source-format-macros/display/` freezes default Display/Debug pair identity,
first-use/evaluation order and trait-negative independent controls. Real source
constructor/native observations use genuine pinned shared-reference Copy/Clone
impls. The original Rust-positive no-Copy source now also reaches genuine
constructor/native execution through ordinary PA16 shared call reborrowing;
its original failure remains historical evidence. See the
[shared call checkpoint](../../docs/pa16-shared-call-reborrow.md). Full
Formatter/write/PanicInfo/handler execution remains required.

`spec/source-offset-of/` retains 57 independently qualified full requirement
fixtures plus nine separately frozen parser setup controls. The exact original
mem macro, generic tagged/niche offsets, same-instance field results, source
feature/capture opponents and DST cases stay required. Syntax controls isolate
root API-inventory setup; their expansion-only observations do not grant layout,
constant execution or std macro availability. See the directory contract and
README for retained prediction disagreements and upstream runtime-intrinsic ICEs.

`spec/alloc-layout-identity/` freezes genuine language-item Struct targets,
unconstrained generic acceptance and wrong-target/duplicate controls. The
complete upstream Layout attrs/fields remain source data for the formatter/UB
helper composition. Identity recognition grants no completed layout, allocator,
body or old-profile transport permission.

`spec/source-format-macros/static-options/` retains LIB052's original LowerHex
constructor and static option recipe. Independent options/trait-negative and
real source template/pair-storage native observations are distinct from full
Formatter/write invocation. Named inputs and all nine constructor recipes have
separate qualified checkpoints; dynamic count execution and full Formatter/write
remain required, without a scalar-formatting factory.

`spec/source-format-macros/named-captures/` freezes named RHS order, first-use
capture/trait pairs, macro hygiene, exact Unicode symbols and ordinary borrow/
unsafe failures. Four real source constructor protocols pass independent Rust
and locked native observations without invoking a fabricated Formatter. The
same anchored Captured origin retains caller context and grants no feature or
transport permission. Dynamic count execution and actual Formatter/write/
PanicInfo/handler execution remain required.

`spec/shared-call-reborrow/` retains source-owned sizing/Copy/Clone declarations
with no reference impls, independent positive and move/loan opponents, typed
unsizing foundations and two thin native profiles. Ordinary counterparts belong
to PA16. Generic value moves remain separate from contextual reference reborrows.


`spec/source-format-macros/constructor-family/` retains the complete nine-trait
constructor/Count recipe packet and a real six-new-trait source provider.
Independent scalar-count/evaluation/overflow observations remain separate from
candidate Count execution. The full checked original `from_usize` body and real
comparison/panic dependencies are retained, with no scalar Count shortcut or
claim of full Formatter/handler execution.

`spec/source-integer-niches/contract.json` freezes six unsigned widths, actual selected
original niche constructor/accessor bodies and a separate standard NonZero layout/
FFI observer. `cleanup/contract.json` separately freezes a non-Copy transparent
payload and actual source destructor trace; inactive None must not run Drop.
`signed/contract.json` separately freezes the six signed widths written
`..=-1 | 1..`, with the same invalid Some0 and unsupported partial-range opponents.
The exact source intervals and authored protocol boundaries are retained in
`source-provenance.json`. These fixtures do not replace the original generic
NonZero/ZeroablePrimitive or full Option/Drop source graphs.

`spec/cstr-source/` retains the original CStr nominal/method intervals and
independently predicted literal, header, ordinary-error and native cases. Local
source companions add real constant/static typed backing, fat-reference slot
roundtrip and immutable/end-of-allocation controls, with all failed hypotheses
and no_core setup predecessors preserved. See its README and `local-reference.json`.
Grouped `cstr_sources` owns candidate coverage; neither this preparation nor finite
source qualification activates PA31 or claims an original library artifact.

`spec/demanded-header-facts/` freezes five declared no_core impl-header
controls: array-length self types whose `Sub` impl follows them, a chain, an
overlap opponent, a missing `Sub` impl and a genuine constant cycle. Each
outcome was declared before its rustc 1.98.0 oracle. A private invariant checks
them; there is no graded manifest.

`spec/demanded-header-facts/` also holds two declared `static` controls that
read a negated `const` through another `const` into an array length.
`spec/builtin-binop-types/` freezes twelve declared no_core controls for
rustc's builtin binary operand rule, including two mismatched-width opponents
and a non-numeric operand that still selects by trait. Each outcome was declared
before its rustc 1.98.0 oracle. Private invariants check them; there is no
graded manifest.

`spec/undeclared-opaque-storage/` and `spec/elided-opaque-outlives/` freeze ten
declared no_core controls from census batch 4: opaque applications interned
before their declaration during storage preparation and `'_` in result
outlives bounds as the elided output lifetime, each with opponents. Each
outcome was declared before its rustc 1.98.0 oracle. Private invariants check
them; there is no graded manifest.

`spec/static-constant-modules/` freezes three declared no_core controls from
census batch 4 for the lexical module of const and static annotation
constants: two `pub(super)` array lengths and a crate-root initializer
opponent. Each outcome was declared before its rustc 1.98.0 oracle. A private
invariant checks them; there is no graded manifest.

`spec/signature-constant-privacy/`, `spec/projection-object-equalities/` and
`spec/declaration-constant-execution/` freeze twenty-seven declared no_core
controls from census batch 5: type privacy in signature and body anonymous
constants, rigid projection equalities beside trait objects, and
declaration-phase bit counts, implicit discriminants and later-declared
nominals, each with opponents. Each outcome was declared before its rustc
1.98.0 oracle. Private invariants check them; there is no graded manifest.

`spec/fn-sugar-impl-parameters/` freezes eleven declared no_core controls for
impl parameters that only a parenthesized callable bound determines (core
`FromFn`, `Map`, `RepeatWith` shapes), with mismatch, non-`Option` and region
opponents and one recorded gap. Each outcome was declared before its rustc
1.98.0 oracle. A private invariant checks them; there is no graded manifest.

`spec/specialization-selection/` freezes nine declared no_core controls for
rustc's `min_specialization` selection: the most specific applicable impl is
selected and an omitted associated type comes from its nearest defining
ancestor (core `StepBy`, `Fuse`, `Zip` shapes). Its opponents are an unordered
overlap, a final method override, a non-always-applicable child, a final type
override, an inherited type mismatch and `default type`. Each outcome was
declared before its rustc 1.98.0 oracle. A private invariant checks them;
there is no graded manifest.

`spec/user-callable-output/` freezes four declared no_core controls for a user
impl of a callable trait on a struct or on `&mut Adapter` (core `SyncView`,
`array::Drain` shapes) that normalizes its own `Self::Output`, with a
mismatched-output and a missing-impl opponent. Each outcome was declared
before its rustc 1.98.0 oracle. A private invariant checks them; there is no
graded manifest.

`spec/generic-copy-waits/` and `spec/generic-non-null-patterns/` freeze
seventeen declared no_core controls from census batch 6: declaration-phase
constants that wait for a generic nominal `Copy` impl's validation (core
`Option` and `NonZero` shapes), with length, move, non-`Copy` field and cycle
opponents and one recorded gap, and non-null pattern types over type
parameters (core's pattern-type `DispatchFromDyn`), with missing-impl and
shape opponents and three bases rustc accepts that this analysis rejects by
name. Each outcome was declared before its rustc 1.98.0 oracle. Private
invariants check them; there is no graded manifest.

`spec/pattern-coercions/` freezes sixteen declared no_core controls from census
batch 16 for `CoerceUnsized` between pattern types (core's non-null raw pointer
impl and `NonNull` shape): one identical pattern, then an ordinary
`CoerceUnsized` obligation on the bases, with pattern, base, mutability,
`Unsize`, missing-impl and `DispatchFromDyn` opponents and three controls rustc
accepts that this analysis rejects by name. Each outcome was declared before
its rustc 1.98.0 oracle. A private invariant checks them; there is no graded
manifest.

`spec/override-projection-bounds/` freezes eight declared no_core controls for
override conformance of a trait method bound that names `Self::Item` (core
`Scan` fold and `Flatten` shapes): the override repeats it, writes the impl's
definition or uses callable sugar, with a wrong-type and two stronger-bound
opponents. Each outcome was declared before its rustc 1.98.0 oracle. A private
invariant checks them; there is no graded manifest.

`spec/region-sugar-impl-parameters/` freezes eight declared no_core controls
for impl parameters that only a region-binding callable bound determines (core
`Scan` and `MapWindows` shapes), with caller premises, two generic bodies, a
mismatch opponent and an opponent whose output names the bound region. Each
outcome was declared before its rustc 1.98.0 oracle. A private invariant
checks them; there is no graded manifest.

`spec/scoped-body-selections/` freezes thirty-nine declared no_core controls for
generic bodies that select an impl with a region-binding condition (core
`Scan` adapter and `MapWindows` shapes) by method, path and qualified calls,
with two mismatch opponents and two E0599 opponents. Seventeen more cover a
caller premise that names a caller lifetime in a body: impl selections whose
parameter it determines, premises that let annotations, annotated
well-formedness, turbofish, qualified paths and closure signatures name,
`'static` and type-parameter outputs, ten repeated selections, and an E0284
opponent with two premises whose results differ in a type. Seven more select
through such a premise in a closure body before any body step aliases a
caller lifetime, with annotation-only, explicit-lifetime, `'static` and
lifetime-free controls and an E0261 opponent. Each outcome was declared before
its rustc 1.98.0 oracle. A private invariant checks them; there is no graded
manifest.

`spec/impl-header-projections/` freezes fifteen declared no_core controls for
an impl header that names a projection of its own parameter (core
`ControlFlow` `from_try` shape), inline, qualified, where-clause, trait-impl
and `Self` where-clause forms, with an unbounded and an unconstrained (E0207)
opponent. Five more name the impl's own `Self` in its bounds: nested, as a
trait argument, beside a header without a projection, unbounded (E0277), and
beside a projection that normalizes to `u8`, which is the one recorded gap.
Each outcome was declared before its rustc 1.98.0 oracle. A private invariant
checks them; there is no graded manifest.

`spec/assume-constant-execution/`, `spec/declaration-lifetime-contracts/`,
`spec/intrinsic-fallback-exposure/`, `spec/quantified-drop-bounds/` and
`spec/pattern-const-destruct/` freeze thirty-three declared no_core controls
from census batch 7: declaration-phase constants that execute core's
`assume` without its fallback body (true, false and empty-fallback
conditions), that relate lifetime nominals by their declared variance and
outlives contracts before the crate-wide inference (covariant, invariant,
implied-bound and escape opponents), core's `cold_path` fallback exposed from
a recursively const-checked body (bodiless and const-unstable opponents),
Drop impls that repeat paren-sugar `FnOnce` bounds (core's `DropGuard`, with
added and stronger opponents) and const Drop fields of pattern types (core's
`NonNull` and array `Drain`, with an unbounded parameter-base opponent). Each
outcome was declared before its rustc 1.98.0 oracle. Private invariants check
them; there is no graded manifest. Lane B's linear-waits batch adds three
declared controls to `spec/declaration-lifetime-contracts/`: a nominal that
completes before another waits, and a covariant chain of referenced nominals
with its invariant opponent.

`spec/rigid-projection-lifetimes/` freezes twenty-one declared no_core
controls from Lane B's nested projection batch: census batch 9's `Option<&'a
<H::Inner as Deref>::Target>` without `[const]`, where only an associated
type's item bound forms the projection, with its elided, lang, nested,
supertrait, method and tuple forms, three controls and two opponents; and the
same shape under source `Freeze` and `Destruct` bounds, with its premise,
three ordinary controls and an unsized opponent.

`spec/projection-sizedness/` and `spec/normalized-projection-sizing/` freeze
thirteen declared no_core controls from census batch 8: rigid projections as
sizing arguments under rustc 1.98's sizedness hierarchy. They cover core's
`PartialEq<Rhs: PointeeSized>` and `Pin` PartialEq impl header, a `MetaSized`
argument from a `?Sized` Deref target in a function and a tuple struct
where-clause, `PointeeSized`-only and default associated types, and core's
`Flatten` Iterator impl, whose `Option<U::Item>` needs a sized item while the
environment assumes sizing of another projection (impl method, inherent and
free function forms), and a `MetaSized` argument from a `?Sized` item in that
environment. Three opponents are E0277: an implicitly `Sized` argument, a
`MetaSized` argument from a `PointeeSized`-only associated type and `Option`
of a `?Sized` item. Each outcome was declared before its rustc 1.98.0 oracle.
A private invariant checks them; there is no graded manifest.

`spec/const-bound-projections/` freezes fourteen declared no_core controls from
census batch 9: projections named through a `[const]` or `const` trait bound,
which rustc 1.98 elaborates to its ordinary trait bound. They cover core's
`Option::as_deref` (census 9's crate record), `Option::as_deref_mut`,
`Result::as_deref`, `Pin::as_ref` and `<[T]>::get` signature shapes, a named
lifetime, a parameter type and an always-`const` bound, with guards for a
`'static` reference, a raw pointer, a plain `Deref` bound and a bare reference.
Two opponents are E0277: `Option` of a `?Sized` target and a projection with
no bound on its subject. Each outcome was declared before its rustc 1.98.0
oracle; the one amendment, adding the `Freeze` lang item that rustc's const
checking requires, was declared before the amended oracle and before any
candidate run. A private invariant checks them; there is no graded manifest.

`spec/dynamic-tail-layouts/` freezes eight declared no_core controls from census
batch 9: declarations whose last field is or ends in a trait object, which has
no fixed layout. They cover core's `Request` over `Tagged<dyn Erased<'a> + 'a>`
with and without `repr(transparent)`, tuple, record and transparent trait
object tails, and a slice tail guard. Two opponents are E0277: a trait object
before another field and as an enum variant field. Each outcome was declared
before its rustc 1.98.0 oracle; its two prefix amendments were each declared
before the next oracle and before any candidate run. A private invariant checks
them; there is no graded manifest.

`spec/fn-pointer-coherence/` freezes fourteen declared no_core controls from
census batch 10: impls beside a blanket `impl<F: FnPtr> Trait for F`, as in
core's `PartialEq` (census 10's crate record). Only a function pointer
implements `FnPtr`. With `with_negative_coherence`, which core enables, the
builtin `impl !FnPtr for T` makes core's reference impls, a fundamental
nominal, a tuple and a trait object disjoint from the blanket; without it, a
reference or fundamental nominal over an unknown type overlaps (E0119). The
opponents are a parameter and a function pointer. Each outcome was declared
before its rustc 1.98.0 oracle. A private invariant checks them; there is no
graded manifest.

`spec/lifetime-specialization/` freezes nine declared no_core
`min_specialization` controls from census batch 10: core's `&mut I` iterator
specializations and related reference and nominal shapes, where each parent
header lifetime is the child's corresponding one, with a `'static`
specialization and a repeated lifetime as opponents. Each outcome was declared
before its rustc 1.98.0 oracle. A private invariant checks them; there is no
graded manifest.

`spec/callable-sugar-coherence/` freezes nine declared no_core controls from
census batch 10: impls beside core's `impl<F> MultiCharEq for F where F:
FnMut(char) -> bool`, whose sugar binder binds no region, so its condition
proves disjointness like any where clause. The opponents are a second blanket
over another argument tuple and an impl for `&T` (each E0119). Three controls
with core's const callable reference impls, a recorded `[const]` requirement
gap until census batch 12, now pass. Each outcome was declared before its rustc 1.98.0 oracle; its
one fixture amendment was declared before the amended oracle and before any
candidate run. A private invariant checks them; there is no graded manifest.

`spec/deep-reject/` freezes nineteen declared no_core controls from census
batch 11: pairs of impls of one trait whose trait references differ at a rigid
constructor, which rustc's `overlapping_impls` rejects before instantiating
either header, beside guards past the eight-level depth and opponents whose
difference is a parameter, a lifetime, a const parameter, an alias or a
projection (each E0119). Each outcome was declared before its rustc 1.98.0
oracle. A private invariant checks them and audits every coherence and
specialization control; there is no graded manifest.

`spec/specialization-fixpoint/` freezes four declared no_core
`min_specialization` controls from census batch 11: core's `SpecExtend` pair,
whose parent names `T` only in a where clause, and the same child over `u8`,
both specializing once every parent obligation is solved to a fixpoint, beside
an opponent that infers a different `T` and one that leaves it ambiguous (each
E0119). Each outcome was declared before its rustc 1.98.0 oracle. A private
invariant checks them; there is no graded manifest.

`spec/determined-parents/` freezes six declared no_core `min_specialization`
controls from census batch 11: a repeated parameter and a `'static` lifetime
among a parent's arguments that the parent's own associated equality
determines, which rustc's `unconstrained_parent_impl_args` omits from its
checks, beside guards without the equality and two unmarked lifetime pairs
(E0119). Each outcome was declared before its rustc 1.98.0 oracle; one
prediction was wrong and is recorded. A private invariant checks them; there
is no graded manifest.

`spec/feature-bound-const-parameters/` freezes five declared staged-API
`min_adt_const_params` controls from census batch 11: core's
`TransmuteFrom<Src, const ASSUME: Assume>`, whose `ConstParamTy_` impl holds
only under the owner's `#[unstable_feature_bound(transmutability)]`, and a
function with the same bound, beside an unbound trait, a trait bound to another
feature and a global where clause that cannot stand in for the bound. Each
outcome was declared before its rustc 1.98.0 oracle, and the one fixture
amendment is recorded. A private invariant checks them; there is no graded
manifest.

`spec/const-parameter-environments/` freezes five declared staged-API
`min_adt_const_params` controls from census batch 11: core's
`Arguments::new<const N, const M>` in `impl<'a> Arguments<'a>`, three const
parameters under two lifetimes, a function and a trait method with two, and an
opponent whose second const parameter type does not implement `ConstParamTy_`.
Each outcome was declared before its rustc 1.98.0 oracle. A private invariant
checks them; there is no graded manifest.

`spec/const-specialization-bounds/` freezes seven declared `min_specialization`
controls from census batch 12: core's `SpecNextChunk` pair, whose `[const]`
parent bound stands for the ordinary trait clause a `TrustedLen` marker
supertrait elaborates to, with a plain supertrait, a `[const]` child over an
ordinary parent and the ordinary pair, beside a non-const and a weaker const
child that do not specialize and a `const` marker bound. Each outcome was
declared before its rustc 1.98.0 oracle. A private invariant checks them;
there is no graded manifest.

`spec/const-supertrait-requirements/` freezes seven declared no_core controls
from census batch 12: const impls of `const trait Shared: [const] Once` whose
`[const] Once` holds through a const impl over the impl's own `[const]`
premises, directly or by elaboration, a plain supertrait and ordinary impls,
beside an ordinary supertrait impl, an ordinary premise and a `const` premise
that do not satisfy it (E0277). Each outcome was declared before its rustc
1.98.0 oracle. A private invariant checks them; there is no graded manifest.

`spec/const-supertrait-lookup/` freezes twenty-two declared no_core controls
from census batch 20: a method of `const trait Cmp` with `[const]`
supertraits, called through a non-const impl or an ordinary `T: Cmp`
premise in the type-qualified and method-call forms, as core's
`<*const VTable>::cmp`, is accepted, beside the plain hierarchy, a plain
const trait, const impls, `[const]` premises and four binder controls. The
same calls in a const fn or const item (E0277) and beside a second
applicable `cmp` (E0034) are rejected. Each outcome was declared before its
rustc 1.98.0 oracle. A private invariant checks them; there is no graded
manifest.

`spec/quantified-lookup-conditions/` freezes twenty-two declared no_core
controls from census batch 21. An inherent candidate under callable sugar
that names no lifetime, such as core's `Drain::new` under `F: FnMut(T) -> U`
beside `ZipImpl::new`, is accepted in the type-qualified and method-call
forms, from const and non-const callers, beside a trait `new` it falls back
to, and through a sugar supertrait. The six bound-region shapes that rustc
accepts, including core's `Split::new`, now pass after the PA21 scoped lookup
checkpoint; their original bytes are unchanged. Non-callable arguments are rejected (E0277, E0599). Each
outcome was declared before its rustc 1.98.0 oracle. A private invariant
checks them; there is no graded manifest.

`spec/projection-lookup-conditions/` freezes thirteen declared no_core controls
from census batch 22. Unresolved associated projections remain possible while
filtering an inherent candidate, including core's `Intersperse::new` shape and
an unresolved receiver. The selected callable still proves all bounds. Resolved
rigid, concrete and method-receiver projections retain the named normalization
fence as known rejects-valid; an applicable trait fallback stays accepted.
The files preserve the exact bytes of independently checked rustc 1.98.0 probes.
The private `unresolved_projection_lookups` invariant checks their outcomes,
reachable resolution work, sticky exhaustion and affine lookup work. Every
input appears in the packet's outcomes.json; there is no graded manifest.

`spec/copy-impl-targets/` freezes thirteen declared no_core Copy impl targets
from census batch 13: core's `impl Copy for !`, scalars, raw pointers and
arrays, including an array whose element is only Clone, are accepted without
fields; `&mut T`, `str` and `[T]` targets (E0206), `!` without Clone (E0277)
and written tuple and fn pointer impls (E0206) are rejected. The tuple and fn
pointer cases are recorded gaps. Each outcome was declared before its rustc
1.98.0 oracle, one by recorded amendment. A private invariant checks them;
there is no graded manifest.

`spec/pointer-composition/reference-corrections.json`,
`spec/source-format-macros/arguments/reference-corrections.json` and
`spec/unadjusted-request/reference-corrections.json` record, from census batch
13, rustc 1.98.0's witnesses for six superseded fixtures that write tuple or
fn-pointer Copy and Clone impls (E0206). Each names the frozen declaration, its
recorded outcome, the witnessed result and the active successor that already
fixes it. No superseded declaration or fixture changed.

`spec/defaulted-impl-arguments/` freezes eight declared no_core impls from
census batch 14 whose trait path leaves an argument to a default naming an
associated type. The omitted `FromResidual` default, the same default written
out, a default naming another member, the omitted default under `Self`-naming
bounds, core's `NeverShortCircuit<T>` shape and a scaling control are
accepted. A default naming another trait's member is accepted when it
satisfies the parameter's bound and rejected when it does not (E0277); the
accepted case is a recorded gap. Each outcome was declared before its rustc
1.98.0 oracle. A private invariant checks them; there is no graded manifest.

`spec/dereference-source/` now lists39 actual source-role inputs in its contract
and cases.tsv, including the existing128-layer receiver and two independently
checked sixteen-layer static/unpaid lifetime controls. The selected-chain private
regression preserves the whole parent proof after resolving the common output;
source formation, borrowing and native behavior retain their existing tests.

`spec/closed-projected-layout/` freezes independently accepted projected and
direct-field alignment assertions for the AtomicPtr storage-layout blocker, and
a callee `SIZE` whose projected field borrows from its caller's body, laid out
without the caller's lifetimes. `outcomes.json` declares acceptance and the
exact baseline failures; the private regressions check actual normalized
fields, repeated layout preparation and the erased layout.

`spec/nested-projection-work/` freezes eight independently checked, authored
source-role reductions for repeated projected-size proofs: generic depths1,4,12,
16,31,32 and closed12/31. Every source appears with its hash and accepted rustc
1.98.0/RustGM outcome in `outcomes.json`. Private checks enforce linear
normalization count, bounded total work, live work/depth errors and immutable
caller ownership. There is no graded manifest or assignment activation.

`spec/negative-metasized/` freezes thirteen declared no_core controls from
Lane B's MetaSized batch: pairs that only a `?Sized` negative impl
(`impl<T: ?Sized> !Seal for &T`) makes disjoint. rustc negates one impl's
predicates under the other impl's `param_env`, so the other header's own
`MetaSized` premises prove the negative impl's condition. A client's `?Sized`,
written `MetaSized`, Sized or supertrait-implied premise is accepted, under
strict coherence too. A `PointeeSized` premise, a `Sized` negative impl, the
pair without `with_negative_coherence` and a premise of the negated clause's
own impl are rejected (E0119). Two specialization edges are accepted.
`sized-premise-side`, a recorded accepts-invalid until the premise-sides
batch, is now rejected as rustc rejects it. Each outcome was declared before
its rustc 1.98.0 oracle, with three recorded amendments. A private invariant
checks them; there is no graded manifest.

`spec/negative-premise-sides/` freezes sixty-one declared no_core controls
from Lane B's premise-sides batch, its nested-sizedness item and item B. rustc
negates each impl's predicates under the other impl's `param_env`, in both
orders, so a negated clause's own header pays none of its debts. A rigid parameter's Sized and `MetaSized` come
only from the other header's premises, never from the declaration `freeze`
chose. A lifetime obligation holds only through the other header's written
type-outlives premises, with no WF types and no region-region bound. Sized,
Copy, `MetaSized`, region, type-outlives and nested-sizedness twins are each
checked with either header first. A type built from a rigid parameter, such
as `Wrap<V>`, a tuple tail or an array, is Sized by rustc's
`sized_conditions` under the other header's premises, and a projected-size
nominal is decided by its nested trait proof under the same premises. All
match rustc but four: the `probe-trait-premise` and
`probe-projection-premise` probe pairs, known rejects-valid until the other
header's trait premises are assumed. Each outcome was declared before its
rustc 1.98.0 oracle, with recorded amendments for one fixture correction and
ten wrong predictions. A private invariant checks them and the symmetry of
every swapped pair's diagnostic text; there is no graded manifest.

`spec/whole-slice-validity/` freezes five independently accepted named slice
result-validity inputs. Three reproduce original core's missing normalized range
only under the actual MaybeDangling role; ordinary-wrapper and string controls
retain acceptance. The contract lists all input hashes and baseline outcomes.

`spec/static-knowledge/` freezes six source declaration/CTFE controls and a native
observer for is_val_statically_known. Copy rejection, one-time argument evaluation,
ordinary-name opposition and the conservative CTFE choice are independently
checked. Either runtime boolean must preserve the observer's result.

`spec/overflow-query/outcomes.json` freezes five original-source intrinsic
reductions and a native observer: CTFE true across both independent overflow
profiles, fixed checked-profile runtime, inherited-word and ordinary-name controls,
and a malformed-signature rejection without a reference compiler ICE.

`spec/declaration-query-budget/contract.json` registers the typed caller-state
reduction for source operator, comparison and range-header query budgets. It
reuses exact source inputs and keeps genuine producer exhaustion sticky; a
cumulative work observation is not a local allowance.

`spec/unsizing-upcasts/manifest.json` declares ten source Unsize object-upcast
reductions, including an unrelated ordinary implementation opponent, associated
equality, auto-marker and lifetime controls, and actual reference dispatch.

`spec/inclusive-calls/manifest.json` owns22 active source outcomes and two retained
Rust-positive early header constants for actual inclusive constructor calls.
The original source-ranges/old-inclusive-form.rs now passes unchanged. Two native
traces check the actual swapped/reordered private representation, const body,
endpoint evaluation and Drop; ordinary generic/const/unsafe/lifetime/move proof
and source header image identity remain required. Full original modules and
metadata transport remain open.

`spec/rigid-candidate-headers/` freezes seven declared no_core reductions of
core's `Peekable::next_if_eq` on the `fn-pointer-coherence` core prefix.
`&I::Item == &T` under `I::Item: PartialEq<T>` must not keep the `FnPtr`
blanket as an alternative: its header needs `T == <I as Iterator>::Item`, and
rustc relates that rigid alias structurally. Projected, sized, closure and
impl-parameter forms accept, as do two plain-parameter controls; a missing
premise rejects (E0277). Each outcome was declared before its rustc 1.98.0
oracle. A maintainer integration test checks them through the CLI; the
ordinary course forms are PA20's `rigid-candidate-headers`. There is no graded
manifest.

`spec/source-copy-captures/` freezes twelve declared no_core reductions of
core's `StepBy` `first_size`/`other_size` on the `source-div` foundation prefix.
A `move` closure that copies a captured `NonZero<usize>`, which is Copy only
through a source `impl Copy`, must stay `Fn`. Nine positives cover returned,
inner, conditional, `FnMut`, `F: Fn`-bound and parameter-premise captures, and
two of them lower from a root `main`. Three captures that are not Copy reject
(E0507). Each outcome was declared before its rustc 1.98.0 oracle. A
maintainer integration test checks them through the CLI. There is no graded
manifest.

`spec/source-copy-repeats/` freezes twelve declared no_core reductions of core's
`DisplayBuffer::new` on the same prefix. A repeated operand that is Copy only
through a source `impl Copy` is accepted, including a const generic length in a
const fn, which also lowers from a root `main`. A length-one control accepts,
and two Clone-only operands reject (E0277). Three more repeat a `T: Copy`
premise operand into a const generic length beside a `Drop` implementation:
one accepts, one lowers from a root `main`, and a `T: Clone` one rejects. The same maintainer test checks
them through the CLI. There is no graded manifest.

`spec/source-object-calls/` freezes four declared no_core programs that call a
`dyn Fn` or `dyn FnMut` object whose call traits the source core declares. The
object call selects its slot through the library's own `#[lang = "fn"]` and
`#[lang = "fn_mut"]` traits. Shared, mutable and nested-reference calls lower
from a root `main`, and a call through `&dyn FnMut` rejects (E0596). A
maintainer integration test checks them through the CLI. There is no graded
manifest.

`spec/source-call-members/` freezes six declared no_core programs that call a
generic callable parameter whose actual type is a nominal receiver with source
call-trait impls, as core's `try_from_fn_erased` calls `&mut Drain`. The call
executes the impl member that ordinary dispatch selects, with the operands
passed as one `Args` tuple: `FnMut`, `FnOnce`, const-fn, nested-reference and
owned forms accept and run natively against a C observer, and a `&Relay` that
implements no call trait rejects (E0277). A maintainer integration test checks
every case. There is no graded manifest.

`spec/runtime-const-closures/` freezes six declared no_core programs whose
const closure calls an ordinary closure, as core's `NeverShortCircuit::wrap_mut_1`
and `wrap_mut_2` do. Executed natively, the const closure is an ordinary
closure: one- and two-argument, capturing and direct forms accept and run
against a C observer. An ordinary closure for a `[const]` bound in a const item
(E0277) and an ordinary function called inside a const closure (E0015) reject.
A maintainer integration test checks every case. There is no graded manifest.

`spec/projected-captures/` freezes five declared no_core programs that return a
closure capturing `&mut Option<T::IntoIter>`, as core's `flatten` does for
`Fuse::try_fold`. Callers store the revealed closure with that environment
normalized, so its checked execution matches the call: direct, assigned-capture,
trait-default `fold` and unprojected control forms accept and run against a C
observer, and reading the captured `Option` while the closure holds it rejects
(E0503). A maintainer integration test checks every case. There is no graded
manifest.

`spec/source-index-deref/` freezes eighteen declared no_core programs that
index a value whose type reaches its indexed place through source `Deref`
implementations, as `shared.borrow()[0]` does. The operand takes one actual
`deref` call per step, or `deref_mut` in a mutable index place, before the
array, slice or source `Index` is applied; a type's own `Index` wins over its
`Deref`. Ten forms accept and one runs natively against a C observer of the
calls, six reject (E0608, E0596, E0594, E0308), and two forms rustc accepts
are recorded gaps that fail closed. A maintainer integration test checks every
case through the borrow checker. There is no graded manifest.

`spec/specialized-trait-inputs/` freezes nine declared no_core reductions of
core's `Zip` `fold`. `ZImpl::size(..)` inside a specializing impl leaves the
trait inputs to inference while two or three specializing impls all resolve
them identically; rustc selects the most specialized impl. Seven positives
(two controls) and a lowered concrete call accept, and two unrelated impls with
different inputs reject (E0283). A maintainer integration test checks them
through the CLI. There is no graded manifest.

`spec/default-const-closures/` freezes ten declared no_core reductions of
core's `Iterator::count`. A const closure defined in a const trait's default
body must meet `fold`'s `[const] FnMut` bound through the trait's
`Self: [const] Trait` premise. Seven positives, including concrete calls from a
library function and a root `main` and a `[const] Clone` premise, and an
ordinary control accept. A non-const closure and a clone under only `Clone`
reject (E0277). A maintainer integration test checks them through the CLI.
There is no graded manifest.

`spec/conditional-const-items/` freezes eleven declared no_core reductions of
core's `Iterator::last`, `Option::as_deref` and `get_or_insert_default`. A
conditional const fn item, or a const trait member's item, must meet a
`[const]` callable bound through its substituted const conditions. Six
positives (a nested conditional fn, `T::default`, `Deref::deref` and a const
impl member) and an unconditional control accept. Four items with an unmet
condition reject (E0277). A maintainer integration test checks them through
the CLI. There is no graded manifest.

`spec/abstract-callable-inputs/` freezes eleven declared no_core reductions of
core's `Iterator::max` and `max_by_key`. A function item whose inputs are
inferred only through a callable bound must meet an abstract projection input
such as `Self::Item`. Six positives (`Ord::cmp`, core's local `compare` through
`Map`, and generic local items) and two controls accept. A missing `Ord` bound
rejects (E0277), and a concrete item or one item for two projections rejects
(E0631). A maintainer integration test checks them through the CLI. There is no
graded manifest.

`spec/premise-inputs/` freezes nine declared no_core reductions of core's `Pin`
comparison forwarding. A caller premise selects the inferred `Rhs` of
`Ptr::Target::e(self, other)`, and the `&Pin<Q>` argument deref-coerces to the
premise's `&Q::Target`. Six positives (core's impl, inherent and other-trait
callers, free functions over `&**b`, and an `Rhs`-only coercion) and two controls
accept. Dropping the premise rejects (E0599). A maintainer integration test
checks them through the CLI. There is no graded manifest.

`spec/negative-receivers/` freezes ten declared no_core reductions of core's
`Result<&mut T, E>::cloned`. At the autoref step `&&mut T`, `t.clone()` meets
core's negative `impl !Clone for &mut T`, whose lifetime equations stay unpaid.
That step does not apply, and autoderef reaches `T: Clone`. Five method-call
positives and three controls (`T::clone(t)`, no negative impl, the `&T` form)
accept. Dropping the premise rejects (E0599), and an ordinary
`need::<&mut u8>()` bound keeps its conditional-negative rejection (E0277). A
maintainer integration test checks them through the CLI. There is no graded
manifest.

`spec/parameterized-storage/` freezes fifteen declared no_core reductions of
core's `AtomicPtr::new` and `into_inner`. A transmute between `*mut T` and
`Atomic<*mut T>` reads the field `<*mut T as AtomicPrimitive>::Storage`, which
the implementation for `*mut T` normalizes without a caller premise. Six
positives (core's two forms, a runtime transmute, a field without `UnsafeCell`,
a nested `Outer<T>`, and a premise without associated types) and three controls
accept. A parameter's own `Storage` and a sixteen-byte storage reject (E0512).
So do three bodies whose `where *mut T: AtomicPrimitive` keeps the projection
rigid, including a sibling of `new` and a nested `Outer<T>` (E0512). The same
premise rejects a value of the projection (E0308). A maintainer integration
test checks them through the CLI. There is no graded manifest.

`spec/comparison-rhs/` freezes twelve declared no_core reductions of core's
`small_sort_network`, whose `region.as_ptr() != v_base` compares a `*const T`
with a `*mut T`. The right operand coerces to the `Rhs` that selection fixed.
Seven positives accept: core's form, `!=` and `==` between `*const` and `*mut`
(generic and concrete), a callee's `*mut U` inferred through the coercion, and
shared and mutable references. Two controls also accept. `*mut T` on the left
rejects a `*const T` (E0308). So does a where clause that selects `Rhs = *mut
T`, under the builtin pointer rule (E0308). A second `PartialEq` impl for
`*const u8` leaves `Rhs` ambiguous (E0308, E0277). A maintainer integration
test checks them through the CLI and lowers each positive. There is no graded
manifest.

`spec/captured-copies/` freezes seven declared no_core programs that copy a
`T: Copy` value in a capturing closure of a generic function, as core's
`copy_fold` does with `move |acc, &elt| f(acc, elt)`. Like rustc, the closure
keeps its creator's where-clauses whether or not it captures, including when
its execution borrows a receiver: a pattern copy beside another capture, `move
|| *x`, a copy passed to a captured callee, a `FnOnce` closure, `copy_fold`
itself and core's `Take::try_fold` over it accept and run against a C
observer, and `copy_fold` without the bound rejects (E0507). A maintainer
integration test checks every case. There is no graded manifest.

`spec/forwarded-calls/` freezes six declared no_core programs that call a
generic callable whose actual type is a reference to a nominal callable, as
core's `Filter::next` calls `&mut IsNotEmpty` for `split_whitespace`. Like
rustc's core `&F` and `&mut F` impls, the reference forwards to its referent's
`FnMut` or `Fn` impl, whose `Output` and member it uses: `&mut Count` as
`FnMut` and `FnOnce`, `&mut &mut Count`, `&NonZero` and `&&NonZero`, and the
`Filter::next` shape accept and run against a C observer, and `&mut Count` as
`Fn` rejects (E0277). A maintainer integration test checks every case. There
is no graded manifest.

`spec/type-names/` freezes three declared no_core programs that call
`type_name::<T>()` directly in statics and through a generic function's inline
constant, as core's `any::type_name` does. The strict executable graph evaluates
the supported forms, including `'_` for a path's lifetime argument, function
pointers, function items, constructors and closures (`callables.rs`). A C
observer compares its text with rustc 1.98.0. A maintainer integration test
checks both forms.

`spec/closure-entry-roots/` freezes four declared no_core programs that pass
a closure to core's `Option::and_then`, as pinned core's generic callers pass
`|slot| slot.as_ref()`. A closure created in a generic body reads its public
and specialized execution signatures at its entry, and their nominal roots
are prepared with the instantiated closure body: concrete, generic-function
and generic-method creators accept in the strict executable graph and run
against a C observer. Returning the closure's input reference where an `Option`
is expected rejects (E0308). A maintainer integration test checks both the
strict executable and the bring-up library profiles.
There is no graded manifest.

`spec/opaque-capture-premises/` freezes three declared no_core programs that
reduce core's `GenericShunt::try_fold` under its `fold`, which passes the
opaque `NeverShortCircuit::wrap_mut_2(fold)` to a closure capturing it as
`&mut F`. The opaque application that the closure's actual execution names
gets its storage head before the declared `Output` premise is matched against
it: non-generic and core-shaped generic forms accept under the bring-up
profile and run against a C observer, and passing the opaque callable after
moving it rejects (E0382). A maintainer integration test checks every case. There is no
graded manifest.

`spec/struct-update-fields/` freezes four declared no_core programs that build
a struct with functional update syntax, as core's `str::split_terminator`
builds `SplitInternal { allow_trailing_empty: false, ..self.split(pat).0 }`.
Each field taken from the base is moved at the constructed struct's instance
type, which type checking records with the update, not at the declaration's
template type: a generic struct, core's generic shape with an associated type
projection field and its concrete instance accept under the bring-up profile
and run against a C observer, and reading the base's moved field afterwards
rejects (E0382). A maintainer integration test checks every case. There is no
graded manifest.

`spec/coercion-target-storage/` freezes three declared no_core programs that
coerce a value whose nominal type has an associated type projection field to
another lifetime instance of that type, as core's `str::lines` passes its
`Map<SplitInclusive<'_, char>, LinesMap>` to the `Lines` constructor. The
coercion's target instance gets the same field normal form as the body's
value types: a constructor argument and core's adapter shape accept under the
bring-up profile and run against a C observer, and lengthening the invariant
result to `'static` leaves its lifetime proof unproven, as rustc rejects it.
A maintainer integration test checks every case. There is no graded manifest.

`spec/replacement-qualification/` freezes five declared no_core programs that
assign through a reference in a const fn, as core's
`FormattingOptions::width`, `split_off_first` and `ascii::Char::make_uppercase`
do. Const qualification asks about each store destination's exact place
type, which behind a reference need not be any local's: field stores, a
reference replacement, an enum replacement and a generic `&'a T` replacement
accept under the bring-up profile and run against a C observer, and
replacing a value with a non-const destructor leaves its const cleanup
unproven, as rustc rejects it (E0493). A maintainer integration test checks
every case. There is no graded manifest.

`spec/abstract-cleanup/` freezes six declared no_core programs that move an
abstract value conditionally in a generic body, as core's `TakeWhile::next`
does with `x: I::Item`. A rigid projection or opaque value has no structure to
move from, so its possible cleanup is the whole value, as for a parameter:
projected, `TakeWhile`, opaque, drop-observing and parameter-control forms
accept and run against a C observer, and borrowing `x` after the conditional
move rejects (E0382). A maintainer integration test checks every case. There is
no graded manifest.

`spec/owned-boxes/` freezes twenty-three declared no_core programs over a mini
alloc whose `#[lang = "owned_box"]` `Box` keeps alloc's `(Unique<T>, A)`
shape. `*b` is a place of its own: moving the content out, a partial move out
of a boxed struct, reassigning moved content, nested boxes, a field move out
of `self: Box<Self>`, borrowed content, conditionally initialized slice and
trait-object contents, field reads through `&Box` and conversions to
trait-object and slice boxes,
including through core's `*const T is !null` pattern type and to a generic
function's `Box<Wrap<dyn Speak<T>>>`, also behind a padded prefix field,
accept and run against a C observer that prints each allocation, free and
drop. Using a moved content (E0382), moving
out of a `&Box` (E0507), using a partially moved box (E0382), moving a field
out of a `Drop` content (E0509), assigning through an immutable box (E0594)
and converting to a trait the content does not implement (E0277) reject.
The maintainer integration checks the baseline packet. The conditional
case uses the same C observer with a standalone source program. There is
no graded manifest.

The [hosted direct closure case](hosted-callable-iterator-output.json) runs
the original iterator adapters. Its closure returns an opaque iterator
whose lifetime arguments come from both the captured body and the call
argument. The checked output premise carries both into the selected call.

`spec/promoted-calls/` freezes six declared no_core programs that return a
borrowed const function call as `'static`. A `#[rustc_promotable]` call with
constant arguments, in a concrete and in a generic function, is promoted, as
rustc promotes alloc's `&RawWakerVTable::new(..)`, and runs against a C
observer. An unmarked const function and a marked call with a runtime argument
keep their temporaries and reject (E0515). A maintainer integration test checks
every case. `generic-callee.rs`, `generic-unmarked.rs` and
`generic-runtime-argument.rs` repeat the contract with a type parameter on
the callee itself. Every input is declared in `outcomes.json`. There is no
graded manifest.

`spec/tagged-option-constants/` freezes three declared no_core programs that
read `Option<u8>` and `Option<u32>`, whose one-byte tag rustc keeps where the
payload has no niche, from bytes in constants: integers transmuted to both
options, and a local option filled by `write_bytes` as core's
`MaybeUninit::zeroed` fills one, which only the bring-up profile executes.
They accept and run against C observers. Transmuting tag byte 2 rejects
(E0080). A maintainer integration test checks every case. There is no graded
manifest.

`spec/pointer-ordering/` freezes six declared no_core programs that order raw
pointers, as core's quicksort partition does with `state.right < right_end`.
Every comparison of two raw pointers is a builtin scalar operation, ordered
ones included, so core's raw pointer `PartialOrd` bodies `*self < *other`
compare addresses rather than call themselves. Operators on `*const T` and
`*mut T`, explicit `lt`/`le`/`gt`/`ge` calls, a generic `T: PartialOrd` caller
and a nominal control with reversed impls accept and run against a C observer.
The operator in a `const fn` rejects (E0277), as does `*const u8 < *const u16`
(E0308). A maintainer integration test checks every case. There is no graded
manifest.

`spec/destructuring-assignment/` freezes seventeen declared no_core reductions
of core's `bidirectional_merge` assignment, `(left, right, dst) = merge_up(...)`.
Eleven positives accept: core's form, a swap, nested and grouped tuples, `_`
leaves and a whole `_`, field and dereference leaves, deferred initialization,
non-Copy moves, `() = ()` and a closure that captures its leaves mutably. Typing
rejects a literal leaf (E0070), a tuple of the wrong arity (E0308) and a compound
destructuring assignment (E0067, E0368). Ownership rejects a second assignment
to an immutable leaf (E0384), a move out of a shared reference (E0507) and a
use of the moved right operand (E0382). A maintainer integration test checks
them through the CLI and prepared lowering. Rest, array, struct and tuple
struct assignees are recorded gaps, not graded cases. There is no graded
manifest.

`spec/branch-unsizing/` freezes fourteen declared no_core reductions of core's
`Split::as_slice` (`if self.finished { &[] } else { &self.v }`) and
`SplitInclusive::next_back` branches. With an expected `&[T]`, an empty array
unsizes, `&&[T]` dereferences and two array lengths share the annotation.
Without one, an earlier `&[_; N]` unsizes to a later `&[T]` in `if`, `match`
and else-if chains, including after an earlier `&mut` array has become shared.
Typing rejects two array lengths with no expectation, a shared array against a
`&mut [T]`, and a `&&[T]` against an earlier array (E0308). A maintainer
integration test checks them through the CLI and prepared lowering, and an
ignored native test runs four ordinary-mode programs. There is no graded
manifest.

`spec/closure-input-regions/` freezes thirteen declared no_core reductions of
core's `partial_compare` and `compare`, which bind
`const |a, b| match PartialOrd::partial_cmp(a, b) { ... }` before
`chaining_impl` fixes the parameter types. Core's form, a `match` body,
annotated and direct-argument controls, and a `'static` caller accept. A local
borrow reaching a `'static` requirement is rejected by the enclosing body's
lifetime proof (E0521), and a non-const impl by typing (E0277). Six const
accepts type and stop at existing const closure lowering gaps. A maintainer
integration test checks them through the CLI and prepared lowering, and an
ignored native test runs two ordinary-mode programs. There is no graded
manifest.

`spec/array-length-patterns/` freezes thirteen declared no_core reductions of
core's `is_sorted_by`, whose `array_windows().all(|[a, b]| ...)` closure
pattern fixes the window length. Closure, `let`, reference, by-value and nested
patterns fix inferred lengths, and three known-length controls accept. Typing
rejects a rest with an unknown length (E0730), a disagreeing known or
first-arm length (E0527) and a const parameter length (E0308). Core's form and
its known-length control type and stop at an existing closure lifetime gap in
prepared lowering. A maintainer integration test checks them through the CLI
and prepared lowering, and an ignored native test runs four ordinary-mode
programs. There is no graded manifest. With the closure creator requirement
change, core's form and its control also lower.

`spec/closure-creator-requirements/` freezes eleven declared no_core
reductions of the prepared-lowering failure of core's `is_sorted_by` closure.
That closure passes a parameter whose region comes from the callee to a
captured `FnMut(&'a T, &'a T)`. Plain, tuple, array and nested closure forms
accept, along with explicit-bound, concrete and `'static` controls. Prepared
lowering rejects a closure needing the callee region to be `'static` (E0521)
and one needing `T: 'static` (E0310). Typing rejects an unimplied where clause
(E0309). A maintainer integration test checks them through the CLI and
prepared lowering, and an ignored native test runs four ordinary-mode
programs. There is no graded manifest.

`spec/closure-capture-patterns/` freezes twenty-nine declared no_core
reductions of core's `fmt_decimal` closure, which tests a captured `Option`
with `if let`.

- Accepted forms: `match`, `if let`, `while let`, let-else, `let`, guard, or,
  `@` and nested patterns. They include copied, moved and `ref mut` payloads,
  nested and `move` closures, and two edition-2018 whole-variable forms.
- Rejected by prepared lowering: borrow conflicts (E0382, E0502, E0505).
- Recorded gaps, which rustc accepts:
  - an uncaptured wildcard scrutinee stops in prepared lowering;
  - a precise tuple-field capture fails closed at typing;
  - so does a captured reference's referent.

A maintainer integration test checks them through the CLI and prepared
lowering, in each case's edition. An ignored native test runs six
ordinary-mode programs. There is no graded manifest.

`spec/always-const-premises/` freezes eighteen declared no_core reductions of
core's `simd.rs` `Simd` `eq`, which compares `[T; N]` under an always-const
`const PartialEq` supertrait.

- Accepted forms: core's form, array and element comparisons through the
  supertrait, an impl with a `const` premise, `const` requirements from
  `const` premises, and three controls.
- Rejected at typing: `const` from a `[const]` premise or an ordinary
  supertrait (E0277), and a `const` beside a `[const]` premise (E0284).
- Recorded prepared lowering gap, which the base shares: a trait member call
  in a const body whose `Self` an impl proves. The `&T == &T` gap closed with
  the comparison body lifetime checkpoint, so `scalar-refs-op`, a const body,
  now reaches the member gap.

A maintainer integration test checks typing through the CLI and prepared
lowering for every accepted case. There is no graded manifest or native test.

`spec/blanket-candidate-winnowing/` freezes eleven declared no_core reductions
of core's `Default` for `slice::Iter` and `IterMut`, `(&[]).into_iter()`,
whose subject `&[?E; 0]` matches the blanket `IntoIterator` impl's header.

- Accepted forms: core's two forms, a `let` annotation, a path call, a
  nominal subject and three controls.
- Rejected forms: an element left unknown (E0282), a wrong result type
  (E0308), and a subject for which the blanket candidate may still apply
  (E0283).

A maintainer integration test checks typing through the CLI, each rejection's
site and prepared lowering for every accepted case. There is no graded
manifest or native test.

`spec/body-projection-normalization/` freezes seventeen declared no_core
reductions of portable-simd's `first_set`, whose `let min_index: T::Unsigned`
no signature names, and `TryFrom<&[T]>` for `Simd`, whose
`slice.try_into()?` coerces a pending projected error type.

- Accepted forms: core's masks sequence and four narrower masks forms, core's
  two `try_from` forms, a `let` annotation and a concrete slice, and four
  controls.
- Rejected forms: a missing method (E0599), a wrong result (E0308), an
  unbounded projection (E0277) and an unconvertible `?` error (E0271).

A maintainer integration test checks typing through the CLI, each rejection's
site and prepared lowering for every accepted case. There is no graded
manifest or native test.

`spec/global-clause-premises/` freezes twenty-five declared no_core
reductions of portable-simd's `int_divrem_guard` `Div` for `Simd<i8, N>`,
whose global where clause `i8: SimdElement` names no parameter.

- Accepted forms: core's guard for `i8`, for `u8`, for both in one library
  and for `i8` without its clause; five of its parts under the clause, three
  projections of `i8`'s mask and a generic companion bound; and eight
  controls without the clause.
- Rejected forms: a wrong splat element, a wrong projected result and a wrong
  selected output (E0308), and `select` on `u8` (E0599).

A maintainer integration test checks typing through the CLI, each rejection's
site and prepared lowering for every accepted case. There is no graded
manifest or native test.

`spec/derive-projection-bounds/` freezes sixteen declared no_core reductions
of core's derived `Clone` and `Debug` of `Peekable`, `ArrayChunks` and
`Intersperse`, whose field types name `I::Item`.

- Accepted forms: core's four forms, a reference field, an enum variant field,
  `Copy`, `PartialEq`, two parameters, an enum's `Default` without the bound,
  and two controls.
- Rejected forms: `<I as Iter>::Item`, which gets no predicate (E0277); two
  uses whose `Item` lacks the derived trait (E0277), one refused only by the
  predicate; and a type macro in a generic item's field.
- Recorded prepared lowering gap, which a manual impl shares: an impl instance
  reading a projected field of a struct with a lifetime parameter
  (`reference-field`).

A maintainer integration test checks typing through the CLI, each rejection's
site and prepared lowering for every accepted case. There is no graded
manifest or native test.

`spec/comparison-body-lifetimes/` freezes twenty-one declared no_core
reductions of core's derived `eq` of `marker/variance.rs:107`, whose operands
carry a body lifetime.

- Accepted forms: function and impl lifetimes, covariant operands with
  unrelated lifetimes, invariant operands with one lifetime, `!=`, a value
  right operand, two local borrows as places and as values, and four
  controls.
- Rejected in prepared lowering's lifetime proof ("lifetime may not live long
  enough" in rustc): invariant operands with unrelated lifetimes, and with
  `'static` against a local lifetime.

A maintainer integration test checks typing through the CLI and prepared
lowering for every case. There is no graded manifest or native test.

`spec/configured-tails/` freezes sixteen declared no_core reductions of
core's `fmt/num.rs` `Display` bodies, whose written tail is configured out.

- Accepted forms: a removed tail after one or more enabled blocks, the shape
  in a `let`, a method and a `macro_rules` impl, a second attribute, an
  `unsafe` block, a unit function, and three controls.
- Rejected at typing (E0308): a semicolon after the enabled block, two
  non-unit blocks, a promoted `bool` block, a non-unit `if` statement and an
  interpolated `$s;`.

A maintainer integration test checks typing through the CLI and prepared
lowering for every accepted case. There is no graded manifest or native test.

`spec/derive-field-privacy/` freezes seventeen declared no_core reductions of
core's derived `PartialEq` and `Debug` impls on private tuple fields, such as
`TryFromSliceError(())`.

- Accepted forms: one, two and eleven fields, a nested module, mixed
  visibility, a generic field, a `macro_rules` item, `Debug` alone and with
  `PartialEq`, and three controls.
- Rejected at typing: `.0` read from outside the module by a function and by
  manual `PartialEq` and `Debug` impls (E0616).

A maintainer integration test checks typing through the CLI and prepared
lowering for every accepted case. There is no graded manifest or native test.

`spec/gat-region-premises/` freezes fifteen declared no_core reductions of
core's `SplitInclusive` `clone`, whose `SplitInternal` impl needs
`Searcher<'a>: Clone` for a fresh region.

- Accepted forms: core's form, a path call, a projection where clause, a free
  function, a `Copy` bound, a second wrapper, mutual outlives bounds and three
  controls.
- Rejected at typing: a missing associated type bound (E0599).
- Rejected by prepared lowering's lifetime proof: a premise for another
  lifetime, which rustc's borrow checker rejects.

A maintainer integration test checks typing through the CLI and prepared
lowering for every case that types. There is no graded manifest or native
test.

The `spec/inherited-input-regions/` packet freezes independently declared inferred
reference/closure input contracts and their lifetime opponents. See its manifest
and README; qualification is recorded with the implementation checkpoint.

The [inferred-input repair](../../docs/pa24-inferred-inputs.md) records the new packet contracts, declared outcomes, focused/native evidence and remaining qualification.

- [Structural constant patterns](spec/structural-constant-patterns/README.md):19 actual-source outcomes (one initial rejection prediction corrected to required acceptance); prepared/native qualification is recorded in [the checkpoint](../../docs/pa31-structural-patterns.md).

The [anonymous associated-value borrow packet](spec/anonymous-associated-borrows/README.md) retains18 independent outcomes,16 selected prepared contracts, one additional source-pipeline positive, two required complete consumers and an executed five-export native observer.

The [anonymous implied-bound packet](spec/anonymous-implied-bounds/README.md)
retains eleven independent receiver/input lifetime contracts and actual native
output7. Its ordinary counterparts belong to PA25.

`spec/capture-dereferences/` declares six source-core inputs in
`outcomes.json`: `shared.rs`, `generic.rs`, `method.rs`, `mutable.rs`,
`rejected.rs` and `rejected-alloc.rs`. The shared `observe.c` prints
`41 59` for each accepted case. The two opponents retain conflicting loans.
The registered `bringup_stubs` root checks compilation and native behavior.

`spec/closure-type-outlives/outcomes.json` declares `cursor.rs`, `front.rs`,
`generic.rs`, `direct.rs`, `rejected-local.rs` and `rejected-captured.rs`, with
`observe.c`. Closures retain their creator's generic type-outlives debts;
references to closure locals and local captured storage remain rejected.

`spec/vacuous-callable-formation/outcomes.json` declares `new.rs`,
`angleout.rs`, `rejected.rs` and shared `observe.c`: an empty callable
binder preserves DropGuard formation while unpaid const Drop still rejects.

`spec/generic-pattern-storage/` declares six accepted source-core reference
patterns and two lifetime/move opponents in `outcomes.json`; `observe.c` checks
actual generic tuple/record/ergonomic bindings. The registered frontend root
`destructured_storage` checks source outcomes and native `41 59` output.

`spec/scalar-niche-suffixes/outcomes.json` declares three accepted source/native
programs and two invalid scalar opponents for bounded integer and nested bool
encodings. Its manifest includes every Rust input and the shared C observer.

`spec/output-only-trait-inference/` freezes three independently checked source
outcomes for an impl parameter determined only by an associated-output equality.
The original inferred positive remains a required regression; explicit `u32`
accepts and a closed `i32`/`u32` mismatch rejects. The existing maintainer traits
root checks actual source-pipeline acceptance and integer types without making
lowering or native claims. See its outcome manifest for the retained failed
baseline and independent oracle provenance.

The authored `spec/derive-cabi-fields/` packet independently declares twelve
source outcomes for actual staged derive field copying: C function-pointer
strings retain their literal owners; other ABI and binder profiles keep their
existing fences. `outcomes.json` binds every source byte and distinguishes
RustGM profile outcomes from pinned rustc acceptance.

`spec/derive-trait-object-fields/outcomes.json` declares the staged derive
cases for parsed trait-object field bounds, including the original std
`EHContext` item and the independent foundation inputs. The existing
`derived_field_bounds` suite checks expansion, typed clone calls and loans.

`spec/query-instability/outcomes.json` declares the source-only internal
lint marker used on std's `HashMap::keys`. The attribute contract suite
checks its exact spelling, feature request, form and declaration owner.

`spec/deprecated-safe-2024/outcomes.json` records the source marker used on
std's environment functions. The memory suite checks actual local callees
and call-site editions. Import and source metadata cases require transport
for the retained migration contract.

`spec/coercion-casts/` preserves16 independently qualified nominal coercion-cast
source contracts, two frozen ordinary controls and the existing allocation/drop
observer. The manifest records required source/full-proof/native outcomes before
candidate execution. Actual Box casts require their selected source CoerceUnsized
proof and retained adjustment; no scalar aggregate cast or bootstrap authority is
introduced. Candidate and two native traces remain pending qualification.

Source cfg root-comma inputs and independent outcomes are registered in
[spec/source-cfg-root-commas/README.md](spec/source-cfg-root-commas/README.md).

`spec/operator-rhs/` freezes the source-only operator coercion packet. Every input
is listed in `cases.tsv` and `outcomes.json`: `direct.rs`, `borrowed.rs`,
`temporary.rs`, `nested.rs`, `generic-lhs.rs`, `chain.rs`, `mutable.rs`,
`borrowed-output.rs`, `independent-input-lifetimes.rs`, `missing-deref.rs`,
`wrong-target.rs`, `bound-expects-original.rs`, `wrong-output.rs`,
`missing-mutable-deref.rs`, `shared-cannot-be-mut.rs`, `moved-lhs.rs` and
`static-escape.rs`; auxiliary `prefix.rs` and `observe.c` retain their exact
qualified hashes. Nine native trace predictions accompany seventeen independent
metadata outcomes. Ordinary PA24, compound assignments and actual full String/std
qualification remain separate.

The operator packet also declares `direct-rhs.rs` and `closed-missing-rhs.rs`
for same-lhs multiple-Rhs selection, with one additional native trace.

`spec/literal-predicates/` owns source-profile Boolean-literal cfg forwarding.
Every complete input appears in `cases.tsv` and `outcomes.json`: `io-ext-shape.rs`, `attribute-true.rs`, `attribute-false.rs`, `value-true.rs`, `value-false.rs`, `nested-predicates.rs`, `forwarded-attribute.rs`, `forwarded-value.rs`, `cfg-attr-true.rs`, `cfg-attr-false.rs`, `wrong-integer.rs`, `wrong-negative.rs`, `wrong-string.rs`, `wrong-character.rs`, `wrong-byte.rs`, `wrong-bytes.rs`, `boolean-as-string-value.rs`, `literal-with-call.rs`, `literal-with-value.rs`, `literal-trailing-predicate.rs`, `invalid-after-true.rs`, `expression-root-attribute.rs`, `expression-root-value.rs`, `expression-group.rs`, `expression-string-value.rs`, `expression-group-string.rs`, `false-selection-opponent.rs`.
Auxiliary `prefix.rs` and setup `setup.rs` retain independent setup bytes.
The 27 independent statuses and seven reviewed diagnostic-matcher corrections
are recorded without source/status changes. Two valid expression-root programs
remain explicit required source-profile gaps; ordinary PA8/PA24 is unchanged.

`spec/source-compound-rhs/outcomes.json` declares six standalone source compound
assignment cases, the foundation and the C observer. The RHS integration suite
owns the source and native selectors. The packet records pinned source outcomes
and the two independently matched ordered traces.

Source borrowed-rvalue expectation inputs are registered in
[spec/unsized-borrow-expectations/outcomes.json](spec/unsized-borrow-expectations/outcomes.json).
The complete standalone sources cover inferred, direct, explicit, block, macro,
inline-const and thin-nominal inputs, retaining the independently rejected sized
opponent. Focused candidate inference passes; private controls, successor CI
and the original String replay remain required.

`spec/source-nonnull-parameter-pattern/outcomes.json` checks version-14
transport of non-null pattern types over type parameters (`pattern_type!(T is !null)`),
matching `core`'s `DispatchFromDyn` impl header and fresh-client `NonNull<dyn Trait>`
dispatch, while retaining the version-13 refusal and unsatisfied-dispatch rejection.
Run `scripts/check_source_artifact_clients.py --case source-nonnull-parameter-pattern`
with the prebuilt compilers.

`spec/source-generic-associated-definitions/outcomes.json` checks version-14
transport of type- and mixed-lifetime/type-parameterized GAT impl definitions
with trait and outlives bounds (`Cast<T: Element>`, `View<'a, T: Element> where Self: 'a`,
`CastPtr<U>`), matching `core_simd`'s `SimdFloat`/`SimdConstPtr` impls, while
retaining version-13 refusal and unsatisfied GAT bound rejection in fresh clients.
Run `scripts/check_source_artifact_clients.py --case source-generic-associated-definitions`
with the prebuilt compilers.

`spec/source-core-structural-inherents/outcomes.json` checks version-14
transport of `#![rustc_coherence_is_core]` inherent impls on `()`, `(T,)`,
`&T`, `&mut T`, and `fn(T) -> Ret` (including `core/src/primitive_docs.rs`'s
empty doc impls, inherent methods/constants on unit, tuple, and reference
types, and rustc's exclusion of function-pointer inherent method lookup),
while retaining version-13 refusal.
Run `scripts/check_source_artifact_clients.py --case source-core-structural-inherents`
with the prebuilt compilers.

`spec/source-primitive-reexports/outcomes.json` checks version-14 transport of
primitive type module re-exports (`pub use bool; ...`, matching `core/src/primitive.rs`),
including fresh-client primitive type paths, primitive associated constants, and
per-binding `#[stable]`/`#[unstable]` availability enforcement, while retaining
version-13 refusal.
Run `scripts/check_source_artifact_clients.py --case source-primitive-reexports`
with the prebuilt compilers.

`spec/source-internal-alias-reexports/outcomes.json` checks version-14 transport
of module-scoped restricted-visibility closed type aliases (`pub(crate) type`,
direct/glob imports and crate-visible re-exports matching `core_arch/src/simd.rs`)
alongside `#[stable]` public aliases and statics, while preserving private alias
rejection in fresh clients and version-13 refusal.
Run `scripts/check_source_artifact_clients.py --case source-internal-alias-reexports`
with the prebuilt compilers.

`spec/source-caller-site-transport/outcomes.json` checks version-14 transport of
both chained `#[track_caller]` forwarding and non-tracked body sealed caller
sites (including multi-branch bodies and trait impl dispatch selecting tracked
versus untracked implementations) across both native and `const` fresh-client
execution, while retaining private helper rejection and version-13 refusal.
Run `scripts/check_source_artifact_clients.py --case source-caller-site-transport`
with the prebuilt compilers.

`spec/source-extended-body-ops/outcomes.json` checks version-14 transport of
extended body value and projection IR nodes (`Unary`, `Rem`/`Shl`/`Shr`,
`Address`/`RawDereference`, `Union`/`UnionField`, `Repeat`, `Index`/`IndexParameter`/
`SliceIndex`/`ConstantIndex`/`FromEnd`/`Subslice`/`Subarray`, `Length`,
`TextEquals`, `Validate`, direct enum casts, and pointer-thin/int/fn-pointer
casts) across native and `const` fresh-client execution, while retaining private
union field rejection and version-13 refusal.
Run `scripts/check_source_artifact_clients.py --case source-extended-body-ops`
with the prebuilt compilers.

`spec/source-scoped-normalization-transport/outcomes.json` checks version-14
transport of multi-scope and owned-region normalization proofs, proof-gap
compaction, and quantified original type assumptions (`for<'a>` `Clause::ForAll`)
across native and `const` fresh-client execution, while retaining missing
higher-ranked bound rejection and version-13 refusal.
Run `scripts/check_source_artifact_clients.py --case source-scoped-normalization-transport`
with the prebuilt compilers.

`spec/source-protocol-calls-transport/outcomes.json` checks version-14 transport
of protocol-synthesized calls (`for` loops via `ForPlan`, `?` via `Try`/
`FromResidual`, `Deref` auto-deref in field/method-receiver/coercion/index
operations, and `offset_of!`) including shared-site late-bound openings across
native and `const` fresh-client execution, while retaining missing trait-bound
rejection and version-13 refusal.
Run `scripts/check_source_artifact_clients.py --case source-protocol-calls-transport`
with the prebuilt compilers.

`spec/source-closure-transport/outcomes.json` checks version-14 transport of
closure declarations, closure types, nested output links, capture boundaries,
unique immutable capture borrows, non-capturing `const` closures (in both
`const` and native evaluation), closure-to-`fn`-pointer reification, capturing
`Fn`/`FnMut`/`FnOnce` closures with receiver adapters, nested reference-capturing
closures, and RPIT-returned capturing closures, while retaining non-callable
rejection and version-13 refusal.
Run `scripts/check_source_artifact_clients.py --case source-closure-transport`
with the prebuilt compilers.

`spec/source-unsizing-and-literals-transport/outcomes.json` checks version-14
transport of direct temporary places in actions, guards, and mutable borrows,
non-`&str` text literals (`&'static [u8; N]`, non-UTF-8 byte pattern `TextEquals`,
and `&'static CStr`), and all five `Rvalue::Unsize` conversions (`Slice`,
`Object`, `Upcast`, `Bound`, and `Nominal` through imported `CoerceUnsized`
implementations) across native and `const` fresh-client execution, while
retaining unsatisfied-bound rejection and version-13 refusal.
Run `scripts/check_source_artifact_clients.py --case source-unsizing-and-literals-transport`
with the prebuilt compilers.

`spec/source-unchecked-const-body-transport/outcomes.json` checks version-14
transport of `#[rustc_do_not_const_check]` `const fn` declarations (free,
generic, inherent, and fallback-bodied `#[rustc_intrinsic]` functions alongside
`#[rustc_comptime]` functions) and raw-pointer binary comparisons, preserving
`Constness::Const` headers with runtime defining-body context across fresh
native and `const` clients while refusing constant execution of unchecked
bodies and refusing version-13 export.
Run `scripts/check_source_artifact_clients.py --case source-unchecked-const-body-transport`
with the prebuilt compilers.

`spec/source-inline-const-transport/outcomes.json` declares the version-14
anonymous-body transport contract. Its separately compiled clients observe
non-generic and const-generic inline constants, a closure-owned constant, nested
inline constants, and a constant initializer. Pinned rustc independently checks
the eight native observations, including type-dependent sizes, and the
wrong-result-type rejection. Version 13 must refuse the anonymous body instead
of publishing incomplete metadata.
Run `scripts/check_source_artifact_clients.py --case source-inline-const-transport`
with the prebuilt compilers.

`spec/source-comptime-call-transport/outcomes.json` declares mandatory compile-time
call effects for transported `#[rustc_comptime]` bodies. Its fresh clients cover
free and forwarded calls, const-generic substitution, an inherent receiver, and
an ordinary runtime-call control. The inherent impl appears before the trait
impls in source. Publication checks the method's owner by declaration identity.
Pinned rustc independently checks the six native observations and rejects a
runtime call to the comptime function.
Version 13 must refuse these defining bodies. Run
`scripts/check_source_artifact_clients.py --case source-comptime-call-transport`
with the prebuilt compilers.

`spec/source-nested-item-arguments/outcomes.json` declares composition of named
function-item types in version-14 function application arguments. Its fresh
native clients pass tuples, nominal wrappers, arrays, and references through a
generic identity function, distinguish two function identities, and preserve a
late-bound reference result. Pinned rustc checks all six observations and the
escaping-lifetime rejection; version 13 keeps its callable-argument refusal.
Run `scripts/check_source_artifact_clients.py --case source-nested-item-arguments`
with the prebuilt compilers.


`spec/source-wide-scalar-transport/outcomes.json` declares version-14 body
literal transport for `f16` and `f128`, with bit-exact fresh-client constant
evaluation. Its eleven native integer observations cover low significand bits,
subnormals, signed zero, binary128 pi and generic const bodies. Pinned rustc
checks each result independently. The older profile refuses the wide type,
and both compilers reject an implicit width change. Run
`scripts/check_source_artifact_clients.py --case source-wide-scalar-transport`.
The separate `runtime_provider.rs` / `runtime_client.rs` acceptance case remains
unqualified: native wide-floating lowering is still an explicit open requirement.

`source-initializer-numbering` preserves the separate semantic initializer of a
closure-rooted constant in its syntax root's numbering unit. Six fresh native
observations cover named function-pointer constants, a higher-ranked borrowed
result, a block-rooted control, an unnamed compile-time closure check and a
forwarder. The borrowed result must still reject a local reference escaping the
client. Version thirteen refuses pointer constants; the v14 metadata does not
include a nested closure's allocations in its initializer's allocation order.

`source-wide-cast-transport` retains `f16`/`f128` numeric conversion kinds in
version fourteen without changing legacy scalar or cast tags. Thirty-three independent
constant-evaluated native integer observations cover float-width conversions,
round-to-even at normal/subnormal boundaries, direct binary128-to-binary32
rounding, integer limits, infinities, NaN-to-integer zero, signed conversion and
generic functions. Invalid float-to-bool casts reject in both compilers and
version thirteen refuses wide type rows. A separate dynamic runtime program is
still an accepting, unqualified case in `pending_runtime`; constant evaluation
does not close the native wide-lowering requirement.

`source-selected-projection-calls` checks nine native observations from fresh
clients of methods whose implementation signatures retain associated result
projections. It covers distinct implementations, a borrowed result, generic
forwarding and immutable/mutable indexing through a generic selector's associated
output, matching core's Index/SliceIndex shape, plus implicit Deref calls with
a projected Target. Version 14 consumes the exact
completed original-body dispatch result, scoped by body, source site and full
original callable. The fresh reader rebuilds ordinary call requests and reuses its dispatcher's
completed override normalization. Self-contained query obligations are checked
universally; caller-local debts retain their existing proof path.
A local-reference escape rejects in both compilers. Version 13 refuses the
fixture's early/captured callable frames. Run the source-artifact client driver
with the prebuilt compilers.

`source-captured-callable-equalities` checks seven native observations through
fresh clients of a method that accepts a mutable captured callback and returns
its borrowed receiver. Nested reference assignment requires the provider's solved
callable-lifetime identities. Version 14 transports the original operations and
obligations; each client recomputes its own loan-derived target map. The cases
observe callback mutation, replacement and retention of the referenced value,
and a free-function control. Assigning a borrowed local into a longer-lived
reference slot remains a lifetime error. The source-artifact client driver checks
the pinned compiler and the older-profile refusal.

`source-override-late-binders` checks eight native observations from fresh
clients of reference-forwarding equality implementations. The selected override
binds three late lifetimes while its checked trait call opens two. Version 14
publishes that call's exact original trait operand and opening, leaving selection
and its lifetime obligations to each fresh consumer. Nested references, generic
forwarding, equal and unequal values remain distinct. A wrong right-hand operand
rejects for incompatible types in both compilers; version 13 refuses the callable
frames. The private witness requires the actual binder difference and rejects
foreign, incomplete and missing openings without weakening raw validation.

`source-shared-method-sites` checks eight native observations for method calls
through one or two implicit dereferences, generic receivers and a final selected
trait method. Each implicit receiver call has its own checked protocol plan; the
source node's method entry belongs to the final call. Version 14 restores a
method's original binder only for that final call. A private witness requires
several calls at one source site, distinct targets and complete one/two-lifetime
openings. A wrong argument rejects semantically in both compilers; version 13
refuses the Deref role form.

`source-dispatched-call-signatures` qualifies nine native observations where
an implementation-selected function item is an argument of a generic call,
matching core's `Option::map(char::from)` shape. The original dispatch fold
retains the complete rewritten call signature by body, source site and original
type. Version 14 publication reads that exact result. Unsafe-call context stays
keyed by its original semantic signature. Free/method calls, tuple/nominal/array
containers, distinct implementations, forwarding and both lexical unsafe forms
are checked in fresh clients. Missing unsafe context rejects in both compilers;
v13 refuses nested callable arguments. The private witness checks exact retention
boundaries and rejects a same-arity signature naming a different implementation.

`source-captured-protocol-requests` qualifies eleven native observations through
receivers whose implementations capture a lifetime. A protocol's completed plan
retains its own exact semantic callable, so publication can preserve the original
request instead of exporting the selected implementation's private lifetime
frame. Unchanged method signatures use the same rule; rewritten higher-order
signatures retain their completed applications. Fresh consumers select and
prove implementations anew. The cases cover borrowed results, nested receivers,
coercions, fields, indexing and mutable dereferencing. The anchored escape of a
local reference rejects in both compilers; v13 refuses the role form. The private
witness requires a real selected-frame mismatch and verifies the original
Deref/DerefMut/Index requests survive fresh metadata.

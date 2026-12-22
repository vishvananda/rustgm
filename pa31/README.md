# RustGM Programming Assignment 31 — Compiler and library bindings

Run the grading suite with `make -C pa31 test`. The finite contract covers
local declarations, lint policies, cross-crate metadata, and native
transport checks.

Connect the compiler's typed language operations to declarations in the
selected source sysroot. Use the pinned Rust 1.98.0 source for Linux x86-64
with aborting panics. Complete the declaration work before integrating
the source bodies that use those declarations.

## Source declarations

- Establish explicit source sysroot and crate identities. Bind language items,
  diagnostic items, builtin macros and derives, and intrinsic declarations by
  validated source identity. Check the actual owner, signature, parameter
  kinds, feature permission, and duplicate or missing bindings. A builtin
  derive copies the item's field types, bounds and where clauses into its
  impls. A `$crate` in that text still names the crate of the macro that
  wrote it, not the crate that defines the derive. Transport
  the diagnostic-owned unwind-safety traits by their actual declarations so
  fresh clients retain the auto-trait roles.
- Carry the [PA19 inlining hints](../pa19/README.md) with a checked body.
  When a client instantiates the [slice length method](tests/grading/transport/slice-length-transport/provider.rs),
  its LowIR must retain the provider's `#[inline]`. The same rule applies
  to [generated equality methods](tests/spec/derive-crate-roots/client.rs).
  Emit `inline_hint=yes` on the definition. The optimizer decides which
  calls to inline.
- Expand each active `rustc_diagnostic_item` value in the declaring module.
  Check the feature permission on that attribute, then compare the decoded
  strings within the crate. For example, `concat!("du", "p")` and `"dup"`
  designate the same diagnostic item. A declaration removed by `cfg` reserves
  no name.
- Check every active `extern crate` against the supplied dependencies, even
  if its alias goes unused. A client inherits its provider's language items.
  Check duplicate declarations against those inherited bindings as well as
  local ones, including in clients without `staged_api`.
- Keep compiler language requests, library API stability, const API
  eligibility, body policies, and unsafe permission distinct. Retain the
  exact macro expansion that grants an internal allowance. A declaration's
  name or an unrelated feature request cannot grant its permission.
- Preserve checked library feature relationships on the availability policy.
  A fresh client can request the feature named by `implied_by` to use that
  API. A request using `old_name` diagnoses the replacement.
- Check the stability and documentation attributes used by the pinned
  source. Distinguish current and scheduled deprecation and apply the
  scoped lint at the call, import or macro expansion. Preserve the exported
  macro definition's deprecation for fresh clients, including through aliases.
  A deprecation attribute on a re-export leaves the target's policy in force.
  For unstable trait
  implementations, use the stability of the types and traits named in
  the checked header. Validate `doc(cfg)`, `doc(auto_cfg)` and
  `doc(notable_trait)` where the source uses them. Check the placement, options,
  and format arguments of `diagnostic::on_const` and
  `diagnostic::on_unmatched_args`.
- Support the declarations used by the pinned library, including
  `no_core`, explicit prelude imports, internal attributes, nominal roles,
  trait aliases and compiler-provided traits. Use the expanded item identities
  and ordinary resolver scopes. Later edition-specific implicit prelude
  selection belongs to PA34.
- Compute which public declarations a fresh crate can reach. Follow public
  re-exports and the types exposed by public signatures, then apply scoped
  `unreachable_pub` settings to public declarations outside that reach.
  Include types exposed by checked associated-type implementations and use
  the actual `Debug` trait identity for `missing_debug_implementations`.
  Use the exported names and retained documentation attributes for
  `missing_docs`. For `multiple_supertrait_upcastable`, reuse typed direct
  bounds and dyn compatibility.
- Preserve exact declaration and member identities across aliases and imports.
  A source provider must supply the actual declaration. Keep an explicitly
  selected source provider free of duplicate bootstrap declarations.

## Source runtime

Reuse the constant machines, operator and iteration hooks, pointer and
intrinsic kernels, and C ABI developed in PA25–PA30. Connect them to the
actual source signatures and selected bodies.

- For an intrinsic call, check declaration authority, the selected typed
  operation, and its safety and const rules. The operation's producer and
  the scope that may call it are separate facts. Resolve language items,
  declared intrinsics (including SIMD intrinsics, `const_eval_select`, and
  direct intrinsics that also carry Rust fallback bodies), sizing fallbacks
  (`Sized`/`MetaSized`/`PointeeSized`), and compiler-synthesized shims
  (tuple/closure/function `Clone`, `FnPtr`, and drop glue) through the same
  role and intrinsic lookup whether the declaration is local or imported.
- [Converting a box to a shared pointer](tests/spec/hosted-shared-pointer-metadata/main.rs)
  can require `Pointee::Metadata` for a generic record used only behind
  a raw pointer. Substitute the last field's type before selecting the
  metadata. A slice needs its length, including zero, and a trait object
  needs its vtable.
  For a [record ending in a trait object](tests/spec/hosted-object-tail-metadata/main.rs),
  the metadata reports the size and alignment of the concrete tail.

- When [dropping a record with an unsized last field](tests/spec/hosted-record-tail-drop/main.rs),
  pass the slice length or vtable to the record's own destructor. Preserve
  that metadata even for a slice of trivial elements. Use the tail's
  actual alignment to locate the field before running its destructor.
  [Unsizing a boxed record](tests/spec/hosted-boxed-tail-drop/main.rs)
  preserves the prefix fields, including the lifetimes of borrowed fields.

- A [function pointer parameter](tests/spec/hosted-object-input-choice/main.rs)
  such as `&dyn Data` can select which `AsRef` implementation a boxed
  argument uses. Check the selected object's lifetime independently of
  the shorter borrow used for the call. The two functions in this
  example must read different values.

- An [implementation for a boxed trait object](tests/spec/hosted-forward-object-header/main.rs)
  can appear before its principal trait. Resolve the trait and its bounds
  before checking the implementation. If a box has two `AsRef` implementations,
  a cast to `&dyn Read` can select the one returning that exact reference.
  An unconstrained call remains ambiguous. Ask for a type annotation
  when both target types provide the requested method.

- For [a borrowed collection passed to an `AsRef<[T]>` parameter](tests/spec/hosted-forwarded-slices/main.rs),
  the implementation for a reference requires its referent to implement
  the same trait. Use that requirement to infer `T`. Check the sizing
  bounds on the completed slice type. A slice satisfies `PointeeSized`
  and `MetaSized` while remaining unsized.

- For a [boxed array assigned to a boxed slice](tests/spec/hosted-wide-drop/main.rs),
  infer the array from the constructor argument before converting the
  result. When the slice drops, run each destructor once in index order.
  [Dropping a subslice in a constant](tests/spec/hosted-explicit-slice-drop/main.rs)
  must start at the selected element, use the length from the pointer
  and leave the other elements alone.

- A [slice at the end of a record](tests/spec/source-offset-of/hosted/selected-slice-field.rs)
  has the alignment of its elements. With `offset_of_slice`, use that
  alignment to compute its offset without a length. Reject a trait
  object field whose alignment depends on its vtable.
  For [nested records](tests/spec/source-offset-of/hosted/nested-slice-field.rs),
  follow the last field to determine whether the alignment is known.

- Pass a [pair of machine words](tests/spec/hosted-compact-receivers/main.rs)
  through a trait object, a capturing closure and a function pointer.
  The caller and callee must agree on the receiver and result at each step.
  Check that the adapter for a function with `#[track_caller]` also preserves
  both words when the caller uses a plain function pointer.

- Bind the actual callable traits, tuple elements, and associated result
  before implementing dependent callable intrinsics. Preserve tuple
  spreading and the selected normal or const invocation path. Pass
  ownership, region, and cleanup facts through the ordinary pipeline.
- With a source sysroot, start with 512 MiB for retained generic bodies
  and contracts and 1,000,000 callable dependency steps. Allow 96 KiB per
  distinct template whose dependency list the program needs and 8 KiB
  per distinct ordinary body with a nonempty dependency list. Cap the
  total at 1 GiB. Each 512 bytes above the initial allowance adds one
  dependency step. Each added step can also refund one unit of trait
  work already spent discovering concrete calls. Discovery starts with
  1,000,000 units of trait work and the total refund cannot exceed
  1,048,576 units. A single proof still has at most 1,000,000 units.
  Count an ordinary body once even if several callers need it.
  [Reusing a template](../pa18/tests/spec/demand/shared-leaf.rs) with
  different arguments earns no extra space or work. A lookup that
  reuses a selected function without lifetime arguments or borrowed
  types consumes no further dependency step. Keep checking intrinsic
  dependencies and [calls with lifetimes](../pa18/tests/hosted-shared-borrows.json)
  in their requesting scope. The [incorrect return](../pa18/tests/hosted-wrong-borrow.json)
  must still fail.
  Keep PA18's limit of 128 simultaneously active instances per declaration.
- Use real source definitions for operators, iteration, conversions,
  primitive and aggregate helpers, and builtin-backed derives and
  formatting. Reuse selected trait and associated item proofs.
- Dispatch object methods whose receiver is a library pointer to `Self`:
  `Box<Self>`, `Rc<Self>`, `Arc<Self>`, or `Pin<P>` of such a pointer or a
  reference. Such a receiver is dispatchable when its pointer has a
  `DispatchFromDyn` implementation. A valid receiver without one, such as
  `&Box<Self>`, makes the trait dyn incompatible, as does a function without
  a receiver unless it requires `Self: Sized`. The vtable slot receives the
  thin pointer with the object's data address. The concrete method owns a
  moved box and drops it. A borrowed object holds no `Rc`, so it cannot call
  an `Rc<Self>` method. Method lookup steps through `Pin<Box<T>>` as it
  does through `Pin<&mut T>`.
- Establish the panic-abort entry and handler path using real library
  declarations and executed bodies. PA40 adds unwinding.
- Preserve the relevant declaration, feature, and body facts when importing
  checked metadata. PA29 introduces declaration artifacts. Preserve the order
  and ownership of type alias requirements, including dependent associated
  type projections and const parameters. Preserve associated constant owners
  and the construction and pattern rules for `#[non_exhaustive]` structs and
  enums. Fresh clients must be able to check these rules against the artifact.
  Retain the checked `#[rustc_as_ptr]` diagnostic marker on the function or
  method that declares it. Preserve a trait method's written `final` policy
  through metadata so a separate client uses the provided body and rejects
  an attempted override. Carry a specializing impl's parent, generic
  substitution and written method defaultness. Fresh clients use inherited
  methods and associated types through the provider's checked impls.
  Preserve both specialization-trait policies on their defining trait
  headers. Check the client's feature request when it supplies a new
  implementation of an imported always-applicable trait. When instantiating an
  imported generic body, evaluate its internal unstable features and edition
  rules under its defining provider's permissions rather than the client's
  feature list. Because an untracked trait method (such as `Into::into`,
  `Mul::mul`, or `BitXor::bitxor`) can dispatch to a `#[track_caller]`
  implementation in the provider, retain caller-site locations on symbolic and
  overloaded trait calls whenever `Location` is available.

Repeat the PA24 closure checks with the source library's `Clone` declaration.
Try a returned opaque wrapper and exercise both the bound and the clone call.
An environment owning a byte can be cloned. One holding an exclusive borrow
cannot be duplicated that way.

Link the [provider](tests/grading/transport/instance-linkage/provider.rs)
with the [left](tests/grading/transport/instance-linkage/left.rs) and
[right](tests/grading/transport/instance-linkage/right.rs) clients. The three
exports must return 11, 22 and 33 respectively. Inspect the global symbol
table when a client exports a provider specialization.

Distinguish a bound from a qualified path. With `fn_traits`, a client can
take [the method item](tests/spec/hosted-call-trait-valid/main.rs)
`<F as Fn<(u32,)>>::call` and call it with a receiver and tuple. Spelling
the bound itself as `F: Fn<(u32,)>` needs `unboxed_closures`. Check the
client's own feature permissions in each case. Also preserve
`#[track_caller]` inherited from a trait declaration. An
[imported implementation](tests/grading/transport/caller-site-transport/inherited.rs)
must see the line of its caller.

## Check your implementation

Start with small source providers. Exercise valid and invalid language-item
owners, duplicate requests, signature mismatches, and incorrect caller
permissions. Check that macro-generated requests retain their origin. Then
compile separate consumers that select actual source operations, including
both runtime and const calls where permitted. Use CPPGM to link and run
the runtime controls. PA32 completes the build and execution of consumers
against the original `core` crate.

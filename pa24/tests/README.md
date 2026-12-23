# PA24 fixture ownership

The [closure input pair](spec/closures/aggregate-inputs/) checks a
field read and an assignment to a numeric field of the parameter.

The manifest covers 1,715 source files, with 1,108 accepted
and 607 rejected. Every source outcome was independently checked with pinned
rustc before reference generation.

The accepted native classifications comprise 1,007 runtime comparisons, five
code-generation-only controls for intentionally unused bodies, and 96
library object controls. Object generation does not establish runtime behavior.
Negative tests must reach their intended capture, permission, type or lifetime
rule rather than an unrelated unsupported-feature diagnostic.

The inventory covers these families:

- Anonymous identity, contextual inference, generic inputs and nested closures.
  [Callback contracts](spec/callback-contracts/) separate bounds on the
  creator from assumptions used inside a closure. They follow inferred
  input types through method arguments and check the lifetimes required
  by higher-ranked inputs and associated types at the call site.
  In [match-write](spec/match-write/), the first call fills an empty
  enum and the second reads the stored value or borrow. A different
  enum used as the input still needs its own element type. A reference
  guaranteed valid only for one invocation cannot be retained across calls.
  The [returned signatures](spec/returned-signatures/) keep named
  input lifetimes distinct from each invocation's borrow. They include
  an inferred error type, captured data and invalid lifetime extensions.
  [Borrowed reader inputs](spec/borrowed-reader-inputs/) distinguish
  the lifetime of the call from the lifetime of the data. Check stores,
  captures and calls with a higher-ranked input.
  [Repeated callback borrows](spec/repeated-callback-borrow/) allow
  independent item lifetimes to take the same input lifetime. The
  reverse direction must preserve independent mutable borrows.
  [Mapped tuples](spec/mapped-tuple-fields/) carry a borrowed field
  into a new record. The mapper can destructure or index its input.
  [Nested parsers](spec/nested-parser-inputs/) infer a mutable input
  through a second parser and keep references tied to its data.
  [Parser factories](spec/parser-factories/) check a closure that builds a
  parser before the caller determines how long its input lives.
  [Projected pairs](spec/projected-pairs/) check a callback that uses one
  field before the next call determines the other field's associated type.
  [Mapped references](spec/mapped-references/) retain a nested borrow
  through a cast with an inferred or explicit result type.
  A [wrong closure input](spec/mapped-opaque-receiver/wrong-closure.rs)
  contradicts the receiver's public output. Report the incompatible
  type at the parameter that states it.
  The [parser callbacks](spec/parser-callbacks/) infer a closure input
  from a function item or from a wrapper in a public bound. They
  check named input lifetimes and three ways a borrow could escape.
  The [borrowed dispatch inputs](spec/borrowed-dispatch/) cover array
  unsizing through an inferred trait argument, reborrows, generic
  function items and escapes of a local borrow.
  A [parser adapter](spec/borrowed-adapters/) discards an associated
  result borrowed from the input. The enclosing factory must produce
  the requested output even when that result is discarded.
  The [reader factories](spec/reader-factories/) use a projected
  result through a returned adapter. The [pointer cases](spec/reader-pointers/)
  compare owned and borrowed outputs with an incompatible result and
  an unsafe function. The [fold cases](spec/fold-results/) exercise
  method lookup on an accumulator inferred from a constructor.
  The [scoped calls](spec/scoped-captures/) compare an inferred scope
  with a static bound. The [opaque callbacks](spec/opaque-drop/) test
  moves of the borrowed owner, an inner block and a public Copy bound.
  The [producer and consumer](spec/producer-consumer/) cases check
  projected item types, predicate lookup and mapped tuple fields.
  The [predicate inputs](spec/predicate-inputs/) test shared and
  mutable callbacks and two collections with projected element types.
  The negative cases change a collection bound, an item type or a
  predicate's output.
  The [projected pair](spec/projected-pair/) tests store one field
  of a generic call result in a captured variable. The other field
  must be valid for the inner call.
  The [output cases](spec/callable-output/) use callback results in
  signatures and trait implementations. The [late fields](spec/late-fields/)
  cover ignored fields of a tuple and the borrowed data inside a
  reader. They reject attempts to return borrowed data for `'static`.
  The [reader and header cases](spec/callback-results/) check
  function items passed in pairs, opaque results of callbacks and
  projected types that depend on a callback's output. The negative
  cases change a promised output or try to extend a borrow.
  The [reader arguments](spec/reader-arguments/) call a method on a
  projected result directly or inside a closure. Returning that result
  for `'static` would outlive the input.
  The [callback cases](spec/callback-inputs/) read through a mutable
  reference or destructure a tuple containing a borrowed field. Both
  direct and mapped calls must keep borrows tied to their source.
  The [conversion cases](spec/conversion-fallback/) infer an array
  result through a blanket implementation. A fallback receives a
  borrowed error even when its body never returns. The controls check
  lifetime escape, an incorrect write and an unknown field type.
  The [fallback cases](spec/borrowed-fallback/) choose between an
  existing borrow and a captured one. The result may be used locally
  or returned for a common shorter lifetime. The rejection cases try
  to keep it past one input or use a fixed result without its bound.
  A [producer](spec/borrowed-producers/) visits an element of a borrowed
  collection, alone or alongside other elements. The write in the callback
  determines the element type. Controls require a mutable reference,
  a compatible element type, sufficient bounds and a valid lifetime.
  The [stored borrow](spec/stored-borrows/) can outlive the call if it
  came from the caller. Exercise a typed collection, an inferred element
  type and a moved capture. A local borrow cannot become static.
  [Mapped alternatives](spec/mapped-alternatives/) pair a generic
  function with an opaque callable. The callback reads the borrowed
  value while both alternatives must agree on the error type.
  [Captured call inputs](spec/captured-call-input/) exercise nested
  closure calls with borrowed arguments in either order. They also
  check the result of returning a shorter borrow, including through
  one arm of a conditional.
  [Opaque callable arguments](spec/opaque-call-argument/) cover
  an error type determined by the consuming function, including
  partially explicit arguments, wrong inputs and a static escape.
  [Function item inputs](spec/item-callback-input/) combine generic
  functions, closures and opaque callables. Each alternative must meet
  the shared input, output and error bounds. A forwarded error may
  borrow the caller's input only as long as the input lives.
  [Tuple callback inputs](spec/tuple-callback-input/) read a method or
  field of one inferred tuple element. An explicit pattern annotation
  must agree with that type. Missing fields and methods are errors.
  [Open alternative results](spec/open-alternatives/) ask a second
  callback to infer a missing type argument from another's result.
  Reversing the alternatives and annotating the tuple are both valid.
  An incompatible element or a promise to return a static borrow fails.
  [Borrowed alternatives](spec/borrowed-alternatives/) cover a projected
  tuple passed to a closure, a shared error type inherited from each
  opaque producer and the input lifetime carried by that error.
  Check each branch and reject attempts to return a static borrow.
  A [projected callback input](spec/projection-inputs/) puts a borrowed
  element into a temporary view and lets a closure replace it. Check
  explicit and elided binders, independent lifetimes and a pending
  row that becomes usable after the callback. A temporary borrow cannot
  escape the call or satisfy an unrelated outlives bound.
  The [wrapped results](spec/wrapped-output/) use a trait's associated
  type to relay a callback result. Captures may be shared, exclusive or
  moved. The controls include invalid result types and escaping references.
  In a [nested transaction](spec/deferred-transaction/), an immediately
  invoked closure borrows a mutable context and returns an enum. Compare
  inferred and written result types and a second nested invocation.
  Reject longer borrows and unrelated context lifetimes.
  The [inherited callback bounds](spec/inherited-callback-lifetimes/)
  apply inside immediate, stored and nested closures. Reading the second
  argument first must preserve the association between each mutable
  context and its declared lifetime. Swapping unrelated contexts or
  requiring an overly long mutable borrow must fail.
  The [string patterns](spec/pattern-policies/string-return.rs)
  determine that the input is a shared string slice. Test both arm
  orders, a static function result, repeated use of the parameter and
  a call whose result would let the input escape.
  The [projected error](spec/pending-callback-inputs/projected-error/outer.rs)
  comes from a lifetime in the caller. Tests move the open type between
  the first and second argument, use a borrowed error and reject a
  callback choosing its own incompatible error type.
  The [static callback](spec/pending-callback-inputs/collections/literal.rs)
  returns text alongside an input borrow. Controls require the declared
  lifetime for a named function and a written closure result.
  The [inferred collections](spec/pending-callback-inputs/collections/)
  constrain the container in one branch and infer the borrowed element
  from a trait bound in the other. The lifetime controls distinguish an
  input borrow from local storage and a static promise.
  The [slice patterns](spec/captured-slice-patterns/) destructure a
  shared input in immediate, stored and nested closures. Cases include
  a returned field, rejection of a borrow from a local array, and a
  forbidden write through a shared reference.
  The [shared result](spec/shared-callback-output/) tests a pair of
  callbacks that select different inputs. The result may be used
  locally, but a reference cannot outlive either possible source.
  The [inferred captures](spec/inferred-captures/) consume a generic
  wrapper with an inferred pointee, then reuse the pointee. Reusing the
  wrapper is an error. A second group returns a record whose fields
  borrow a capture and a closure parameter. Returning it from the
  enclosing function requires both borrows to reach the caller.
  The [captured slot](spec/captured-slot/) starts empty. Each pair
  stores a borrow through a mutable method, then reads the value
  outside the closure. Only the source array moves between scopes.
  The [mutable argument](spec/captured-slot/mutable-index.rs) passes
  the same slot to a helper on two calls. The second write determines
  the value read later. A read after its array expires must fail.
  Follow the [borrowed result](spec/callback-projection-borrow/inner.rs)
  of a callback through a second associated type. Compare a function
  pointer, an explicit lifetime and an attempt to [keep the result](spec/callback-projection-borrow/returned.rs)
  for longer than the input lives.
  The [slice defaults](spec/slice-default/) test an empty array
  passed to a generic parameter that also determines the return type.
  Compare closure and item arguments, an explicit type and a shorter
  result lifetime. The receiver pair tests a borrow from the input.
  The [borrowed input](spec/borrowed-callback-input/later.rs) of a
  callback can contain a value inferred by a subsequent insertion.
  Compare a [named lifetime](spec/borrowed-callback-input/named.rs),
  a [fresh borrow](spec/borrowed-callback-input/temporary-borrow.rs)
  and a [borrow of a local](spec/borrowed-callback-input/local.rs)
  whose value cannot leave the function.
  A [nested closure](spec/nested-closure-inputs/wrapped.rs) moves
  an argument of the enclosing closure into its environment. A later
  call supplies the argument type. Compare an inferred primitive,
  a [copyable record](spec/nested-closure-inputs/record.rs) and a
  [move out of a captured record](spec/nested-closure-inputs/consume.rs).
  A [mutable callback](spec/nested-closure-inputs/mutable.rs) can
  be called through a mutable field. The same receiver requirement
  applies to the [captureless callback](spec/nested-closure-inputs/captureless.rs).
  The [visitor](spec/captured-slot/associated-item/visitor.rs)
  fills the slot through a method whose input supplies an associated item.
  Compare a borrow tied to the caller, a call-local temporary and a
  callback that must work for any input lifetime. The [copier](spec/captured-slot/associated-item/copier.rs)
  borrows briefly and stores an owned value. A [pair](spec/captured-slot/associated-item/mixed.rs)
  supplies two borrows with different lifetimes. Only the selected one
  must outlive the slot's use.
  With [two associated bounds](spec/captured-slot/associated-item/two-bounds.rs),
  the first can constrain a constant type or a [method parameter](spec/captured-slot/associated-item/transient.rs).
  Check both equalities and keep just the stored borrow alive.
  The [inferred selector](spec/captured-slot/projected-inferred.rs)
  leaves the parameter type open until the first call. The associated
  result must preserve the lifetime of the borrowed slice in both cases.
  A [nested call](spec/inferred-captures/nested-pick.rs) passes the
  first borrowed result into a second method on the same capture.
  An explicit input reference or an escaping result must still fail
  when it would require an arbitrary lifetime.
  The [mapped object borrows](spec/mapped-object-borrows/) test a cast
  of a borrowed value through one or two generic adapters. A local
  reference cannot supply a `'static` object bound.
  The [borrowed results](spec/closures-with-borrowed-results/) compare
  an inferred callback with written return types containing a type or
  lifetime hole. They try local and captured borrows, independent
  input lifetimes, an explicit static result and a wrong error type.
  The [immediate calls](spec/immediate-object/) select an object method
  through a field of a generic receiver. They compare a written type
  with one inferred from `self`. A conflicting annotation must fail.
  The [array builders](spec/array-result-inputs/) infer a closure's
  output from the element type, then infer a field from an associated
  argument. A conflicting written input is rejected.
  The [scoped callables](spec/scoped-callables/) require the captured
  callback and its result to outlive a lifetime chosen at each call.
  Fixing the environment lifetime tests each missing bound separately.
  The [nested callbacks](spec/scoped-callables/nested.rs) share a
  callable across repeated invocations while each inner closure takes
  ownership of its task. Check explicit and implicit loans, disjoint
  fields and attempts to lend a short-lived or exclusive capture.
  The [deferred callbacks](spec/deferred-callbacks/) cover a borrowed mapper
  with an inferred result and callback inputs fixed by an associated equality.
  Paired rejections check escaping storage and an incompatible field type.
  [Projected pairs](spec/projected-pair-inputs/) test callbacks whose
  two constructors get a common argument from the consumer. Compare
  fully inferred, partially written and explicit inputs. The second
  element still has to accept the same argument as the first.
- Shared, mutable, unique and moved captures; field precision, prefix merging,
  wildcard/rest patterns, discriminants and shared-reference truncation.
- Environment Copy/Clone/auto-trait obligations, partial moves and destruction.
  The [recursive capture](spec/recursive-captures/) cases move a whole value
  into a callback. An unprotected raw pointer breaks the cycle's proof.
  The [returned callbacks](spec/hidden-callback/) test a job that requires
  `Send` through a hidden capture. A raw pointer in that environment
  must disqualify the job's implementation. Check both direct method
  selection and the associated result of a generic call.
- Fn/FnMut/FnOnce selection, generic and nested reference receivers, call
  permissions and noncapturing function-pointer conversion.
  The [item input lifetimes](spec/item-input-lifetimes/) check that
  a callable can keep a receiver lifetime independent of a borrowed
  field. The result may borrow the input chosen by the signature.
  Reject a different source or an unsupported static input.
  The [method result cases](spec/method-item-results/) choose one of
  two fields through a callback, directly or after another call.
  They reject a missing or ambiguous implementation, a conflicting
  explicit choice and a result that outlives the receiver.
  The [copied inputs](spec/copied-inputs/) cases pass a captured
  parameter or associated type by value on two calls. A missing
  `Copy` bound or a `Clone` bound alone makes the second call invalid.
  The [trait constructors](spec/trait-constructors/) return a
  wrapper from a callback. Both inferred and written type arguments
  leave the wrapper lifetime open. Test an input borrow with sufficient
  lifetime, a short one, a local borrow and a different element type.
- Callable bounds with projected inputs distinguish a marker from an
  overlapping function pointer (`spec/projected-matchers/`).
- A generator closure returns an element while its method returns a
  projected container type (`spec/projected-generators/`).
- A closure in a record initializer gets its argument types from the
  record's callable bound and earlier fields (`spec/record-callbacks/`).
- A [callback result](spec/callback-result-drop/) carries an owned
  replacement inside an enum. The callback lives in a generic field,
  and the caller inspects its temporary result with `if let`.
- An [opaque parser closure](spec/opaque-closure-errors/) builds a
  generic error whose argument is fixed by the public parser bound.
  An incompatible error and an escaping capture are both rejected.
- Two [opaque parser fields](spec/opaque-callables/) hold different
  instances of the same generic function. The declared output of each
  parser determines the type for that field.
- A [generic function item](spec/item-binders/) uses an inferred or
  explicit reference type as its input under a fresh mutable borrow.
  The caller can return a token borrowed from the input. Requiring static
  storage for either the input or the returned token fails.
- Borrowed callable objects, projected and quantified inputs, distinct signature
  slots, captured input conditions and returned references.
- Function pointers returned in a closure result, with a trait object's
  lifetime argument fixed by the chosen function. By-value method calls
  in nested callbacks preserve input lifetimes alongside inferred arguments
  (`spec/open-closure-results/`).
- A [shared borrow](spec/borrowed-fallback/) can infer the missing type
  of an empty slot from the expected argument. The lifetime of the
  borrowed element still has to satisfy the consumer.
- [Whole projected items](spec/pending-callback-inputs/whole-item/) passed
  to a closure that destructures the item. Check fields and arithmetic
  on the components, including items constructed by nested closures
  with an open numeric input. An unknown field fails even in that case.
- [Shared reads](spec/pending-callback-inputs/observed/) of an empty
  container before a later write determines the element's type and
  lifetime. A reference to a local still cannot outlive that local.
- [Nested calls](spec/open-closure-results/nested-borrow.rs) to a closure
  whose result already has a borrowed field and still needs a type for
  another field. The escaping variant requires an invalid static borrow.
- [Tuple storage](spec/tuple-storage/) after nested closures return records,
  including explicit lifetimes, escaping results and conflicting writes.
- Original and demanded body proof, unused nested closures and library body
  failures before metadata export selection.

The owning [handout](../README.md) defines the required behavior and ABI.
The [release review](../../docs/pa24-release-review.md) maps those requirements to
fixture families and records independent qualification, the reviewed diagnostic
correction and release qualification. It is the consolidated inventory; an early
32-case capture plan is not the assignment's complete scope.

Existing `*-hypotheses.json`, `*-outcomes.json` and other draft outcome files
retain independently declared expectations and source hashes for their respective
implementation checkpoints. Their historical unsupported observations are not
current language expectations. In particular, the input-only lifetime bridge
now accepts `formation-truncation/reference-result.rs`, while
`output-interfaces/escape-outer.rs` must fail its ordinary lifetime proof.

Required regressions belong here when PA24 is the earliest assignment owning all
their features. Preserve upstream bytes and attribution. Every input
must appear in `manifest.json` with its explicit source/native classification;
generated `.ref`, `.ref.stderr`, `.ref.exit_status` and `reference.json` files ship
together. Never hand-edit the generated answers or add a synthetic main to an
entry-free source merely to make a test executable.

The `spec/shared-reborrow-captures/` controls distinguish identical shared return
values from fresh call/partial-annotation reborrows. Keep actual source capture
ancestry across final coercion resets and branch joins. Explicit dereferences,
move closures and genuine call reborrows retain their independently checked
positive behavior; short-lived carriers and local references still reject.

The `spec/callable-proof-width/` reductions freeze three independently accepted
width128 callable/context/object inputs. Their original scaling invariants and
negative context controls remain in the maintainer suites.

The `spec/callable-results/` packet adds 52 reductions for generic callable
outputs before structural consumers: 39 executable programs and 13 language
rejections. Associated outputs, opaque adapters, moves, borrowed results and
quantified correlation retain their ordinary proof. Six width/noise cases
exercise bounded work without scanning unrelated types. See the
[checkpoint review](../../docs/pa24-callable-results.md).

The `spec/inherited-input-regions/` packet freezes independently declared inferred
reference/closure input contracts and their lifetime opponents. See its manifest
and README; qualification is recorded with the implementation checkpoint.

The [inferred-input repair](../../docs/pa24-inferred-inputs.md) records the new packet contracts, declared outcomes, focused/native evidence and remaining qualification.

The `spec/receiver-value-cleanup/` packet preserves four predeclared ordinary
receiver-adapter contracts: three executable Copy/owned/transfer cases and one
moved-result rejection. Its separate outcome manifest retains the original input
hashes and pending qualification; the main manifest declares every input/native
classification. New references require independent review and generated receipts.

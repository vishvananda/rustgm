# RustGM Programming Assignment 24 — Closures

Build on [PA23](../pa23/README.md) to infer closure types, form precise
capture environments, and lower callable adapters. Use Rust 1.98.0,
edition 2024, on Linux x86-64. PA34 adds edition 2021 and PA41 covers
the remaining editions.

## Required implementation

Extend PA23's callable and object machinery with anonymous closure types,
precise environments and checked call adapters. Implement the source contract
through typed capture facts, ordinary ownership/lifetime proof and demanded
LowIR instances.

- Check the binders of callable bounds, even in unused declarations.
  The [same restriction](tests/spec/captures/callable-binder-reject.rs)
  applies as for a function pointer in PA15.
- Compare a [wildcard mention](tests/spec/captures/discard-mention.rs)
  with an [annotated reborrow](tests/spec/captures/discard-reborrow.rs).
  The reborrow needs access to the referent when the closure runs. Check
  whether capturing that access conflicts with an existing loan.
  Coercing a captured `&mut T` to a [discarded shared reference](tests/spec/captures/discard-reborrow-reject.rs)
  also borrows the referent. Keep that loan live through the closure's last use.
- Give each closure expression a distinct anonymous identity. Infer its inputs
  and result from annotations, calls and contextual callable requirements.
  A [match assigned back to a capture](tests/spec/match-write/write-back.rs)
  can determine its element type one arm at a time. Use the first
  determined result to check a later method call on that element.
  Decide whether a binding copies or moves once its type is available.
  A [stored borrow](tests/spec/match-write/borrowed-value.rs) must live
  long enough for the captured variable in the enclosing function.
  A borrow valid only for one callback invocation cannot escape this way.
  A callback promised for every input lifetime may write a
  [partial result](tests/spec/closures-with-borrowed-results/loader.rs)
  such as `Result<_, E>` or `Result<View<'_>, E>`. Use the promised
  result to fill those holes before checking the body. When two
  inputs have independent lifetimes, only the input named by the
  result can supply an arbitrary borrow.
  A [generic function item](tests/spec/repeated-callback-borrow/repeated.rs)
  accepting independent borrows can satisfy a callback that uses the
  same lifetime for `&'a Context<'a>`. Infer the item's type parameters
  from the other callback inputs. A [less general item](tests/spec/repeated-callback-borrow/less-general.rs)
  requiring those lifetimes to coincide cannot accept an arbitrary
  `&'a mut Context<'b>`.
  A [producer](tests/spec/producer-consumer/chunk.rs) can yield a
  borrowed slice. Resolve its item type when selecting the consumer's
  result, preserving the borrow from the caller. In a chain of
  [map and collect calls](tests/spec/producer-consumer/index.rs), use
  the mapped item to infer the tuple fields of the collected value.
  When a consumer stores [a predicate](tests/spec/predicate-inputs/find.rs)
  with the bound `P: Fn(&T) -> bool`, use its argument tuple to infer
  `T` in another implementation where the predicate is the only
  link to the item type. A [partition](tests/spec/predicate-inputs/partition.rs)
  can use such a predicate to split items into two collections.
  Check both collection bounds and the predicate's result.
  A call may return [two projected values](tests/spec/projected-pair/unzip.rs).
  Infer both field types from the call's bounds. A nested closure can
  put the outer value into a captured variable and return the inner
  value. [Swapping them](tests/spec/projected-pair/swapped-reject.rs)
  would let a loan outlive its call, even when both values contain
  the same element type.
  A [callback's output](tests/spec/callable-output/apply-tuple.rs)
  can be written as `F::Output` when the bounds on `F` identify one
  application of `Fn`, `FnMut` or `FnOnce`. Use that application's
  result, including [its lifetime](tests/spec/callable-output/apply-lifetime.rs).
  Check any bounds on the result. Reject ambiguous applications and
  shorthand that would leave a higher-ranked input lifetime unspecified.
  A [later assignment](tests/spec/late-fields/tuple.rs) can supply the
  type of a tuple field ignored by a callback. Keep the field's borrow
  tied to the assigned value. In a [reader](tests/spec/late-fields/reader.rs)
  written as `|input: &mut _| ...`, a later call may determine what
  `input` points to. Distinguish the short borrow of the cursor from
  the lifetime of the data it reads.
  If a [pair of readers](tests/spec/callback-results/pair.rs) contains
  a generic function item, a call on the pair can determine the item's
  input and its projected result. This also works when the pair is
  [stored in a local](tests/spec/callback-results/binding.rs).
  A call that takes [one reader](tests/spec/reader-arguments/reader.rs)
  or [a stored pair](tests/spec/reader-arguments/scan.rs) as an argument
  can also determine that result. Use the inferred type when a closure
  calls a method on the result. Preserve the borrow from the input.
  A mapper may return a field with a [shorter lifetime](tests/spec/callback-results/shorter.rs)
  if the original borrow outlives it. Reject an unrelated lifetime.
  When a callback returns [an opaque reader](tests/spec/callback-results/token.rs)
  or [a choice of readers](tests/spec/callback-results/choice.rs), use
  the caller's input type to check the reader's result. Keep the
  lifetimes of the captured inputs distinct.
  A [callback bound](tests/spec/callback-results/header.rs) such as
  `F: Fn(T) -> U` may also determine the parameter needed to look up
  a projected type in an implementation header, as in PA20.
  When a [function item](tests/spec/callback-inputs/item.rs) reads a
  `&'s Row` through `&mut I`, infer the result using `I = &'s Row`.
  The outer mutable borrow can end at the call. The result can keep
  the inner borrow or [shorten it](tests/spec/callback-inputs/item-shorter.rs)
  when the caller supplies the necessary bound.
  A later argument may determine the borrowed field of a
  [tuple pattern](tests/spec/callback-inputs/mapped-borrow.rs) in a
  closure. Check the field's lifetime when the closure returns it.
  Reject a result that needs an unrelated lifetime or `'static`.
  For a function returning [an opaque reader](tests/spec/callback-inputs/opaque-tuple.rs)
  with result `(A, T)`, use the pattern `|((), part)| part` to infer
  `A = ()` and preserve the reader's type for `part`. Follow nested
  tuple fields too. If `A` is unconstrained and several types meet its
  bound, the call is ambiguous.
  A [named fallback](tests/spec/borrowed-fallback/named.rs) may
  capture a reference and return it from a closure with no arguments.
  Infer a result lifetime that works for both the capture and the
  alternative value. A hole such as `Choice<_>` leaves the borrow open.
  A written `Choice<&'a Row>` fixes its lifetime. Check that the chosen
  result can be returned from every possible branch, including when the
  reference is mutable.
  Check a [written closure parameter](tests/spec/callback-formation/unused-short.rs)
  even if no call follows. If `Held<'a>` requires `'a: 'static`, the
  [enclosing function](tests/spec/callback-formation/read.rs) must supply
  that bound. Inside the closure, retain the enclosing generic bounds
  when checking a [local type](tests/spec/callback-formation/stored.rs).
  Compare the [same declaration without the bound](tests/spec/callback-formation/stored-short.rs).
  Distinguish a declared static bound from a relation that follows
  from a particular [nested reference](tests/spec/callback-contracts/uninvoked.rs)
  or [type argument](tests/spec/callback-contracts/nominal.rs).
  Writing the latter in a parameter does not impose that relation on
  the creator. Keep implied type bounds available to a
  [nested closure](tests/spec/callback-contracts/inner.rs). Returning
  a borrow still needs a [proof](tests/spec/callback-contracts/nested-borrow.rs)
  when two [enclosing lifetimes](tests/spec/callback-contracts/missing-order.rs)
  are independent. Check the type formed by [calling the closure](tests/spec/callback-contracts/result.rs)
  or [inferring a generic argument](tests/spec/callback-contracts/inferred.rs)
  from its signature.
  In an [immediate call](tests/spec/immediate-object/inferred.rs), the
  argument can fill in an omitted type inside a closure's written parameter
  before a method is selected through one of its fields. Preserve the
  parameter's own borrow lifetime and check the actual argument.
  When the argument is a [constructor or tuple](tests/spec/immediate-inputs/caller.rs),
  use the lifetimes of the enclosing function to check the inferred
  parameter and result together. Keep independent lifetimes distinct.
  A [swapped result](tests/spec/immediate-inputs/swapped.rs) or a
  [borrow of a local](tests/spec/immediate-inputs/local.rs) must fail.
  A call that builds an array through a [generic callback](tests/spec/array-result-inputs/)
  uses the expected element type when checking the callback's result.
  This can determine an associated input of a trait constructor inside it.
  Preserve enclosing generic parameters and nested body identities. An input
  used in a closure's signature is not automatically an environment field.
  A closure that matches an empty enum with no arms may supply a required
  output type. If the output stays open, apply the same fallback as for a
  diverging arm. An unconstrained generic call still needs a type
  (`tests/spec/empty-match/`).
- Check `Send` and `Sync` on the fields a closure captures. Moving a
  [recursive structure](tests/spec/recursive-captures/ring.rs) into a
  callback requires proving those bounds on every reachable field unless
  an explicit implementation supplies the proof.
  A [job holding a returned callback](tests/spec/hidden-callback/send.rs)
  can require `Send` even if the function only promises `impl FnOnce`.
  Check the hidden closure's actual captures when selecting the job's
  method. A [captured raw pointer](tests/spec/hidden-callback/raw.rs)
  prevents that selection. Apply the same check when determining
  the [associated result](tests/spec/hidden-callback/associated.rs)
  of a generic call.
- Collect typed capture paths and the required shared, unique immutable,
  mutable or by-value permission. Merge overlapping prefixes using the
  strongest required permission. Respect explicit `move` and the difference
  between copying a value, moving it and merely mentioning a place.
- Preserve disjoint field captures and the source rules for shared-reference
  truncation, wildcard/rest patterns and discriminant reads. Indexing and
  subslicing capture the containing array or slice. Unused places do not gain
  reads, moves or loans merely because they occur in a pattern.
  A match in a closure can borrow a field through a reference returned
  by a call in the body. Preserve the origin of that borrow even when
  the closure has no borrowed parameters. Only a field reached through
  a static reference can supply a static result in the
  [lookup example](tests/spec/pattern-borrow-results/static.rs).
  A wildcard discarding a computed value still evaluates that expression's
  operands. Computed match, `if let`, and `while let` scrutinees retain their
  ordinary move and initialization effects. A try block consumes its tail
  through the actual source protocol;
  a discarded result must not hide an owned capture's move.
- Build the actual environment layout, moves and destruction from its stored
  captures. Derive applicable Copy, Clone and auto-trait obligations from those
  fields and their permissions. Preserve partial moves and independent field
  lifetimes; an unused owner parameter must not create a fictitious capture.
- Determine Fn, FnMut and FnOnce from the closure body's use of its captures.
  A `move` closure may still implement Fn or FnMut. Implement the call-trait
  hierarchy, complete argument tuples and Output, generic bounds, method
  selection and shared/mutable/consuming receiver adapters. A shared receiver
  does not authorize mutation or consumption of its referent.
  A [string literal pattern](tests/spec/pattern-policies/string-return.rs)
  can determine that an unannotated closure parameter has type `&str`.
  The input may borrow a local string. When one arm returns the input
  and another returns static text, the caller may keep the result only
  as long as the input permits.

  A [callback result](tests/spec/pending-callback-inputs/projected-error/outer.rs)
  such as `Step<u32, _>` can acquire its missing type from a caller's
  later use. If that type is `<S as Source<'a>>::Error`, keep the
  caller's `'a` when using the type inside the callback signature.
  The same rule applies to a missing first argument.
  For a [closure returning a literal](tests/spec/pending-callback-inputs/collections/literal.rs),
  an inferred shared reference can shorten to the lifetime required by
  another item. A written `-> &'static str` fixes the associated output.
  The same rule applies to a function with that signature.
  An [inferred collection](tests/spec/pending-callback-inputs/collections/)
  may obtain its type from two branches. The empty branch determines
  the container and the other branch supplies the item through a trait
  requirement. Resolve that item before checking which input supports
  the returned borrow.
  When a closure [destructures a captured slice](tests/spec/captured-slice-patterns/),
  it may read through the original shared reference. A local `let`
  pattern can borrow the elements for a shorter time. Returning a
  borrowed field requires the original input to live long enough.
  Two [callbacks returning the same type](tests/spec/shared-callback-output/)
  may borrow different inputs. Infer a common lifetime that both can
  supply, including for a reference inside a tuple. Reject returning
  that reference for longer than either input allows.
  In the [inferred capture cases](tests/spec/inferred-captures/),
  consuming a wrapper can move it into the closure before the
  type of its borrowed integer is known. Keep the loan in the
  environment until the call consumes that environment. If a
  returned record shares a lifetime between a captured reference
  and a parameter, choose a lifetime that both can supply.
  A closure can [fill a captured slot](tests/spec/captured-slot/)
  before its element type has been inferred. Track how long the
  inserted borrow remains valid even if it comes from an inferred
  argument or a method result. Reading the slot after the closure
  returns is valid only while the borrowed value is still alive.
  A [helper taking a mutable slot](tests/spec/captured-slot/mutable.rs)
  may read its previous value and store another one. The lifetime
  inside the slot must agree in both directions. Check this even
  when a closure supplies the value by indexing a captured array.
  A callback can [return its input](tests/spec/callback-projection-borrow/inner.rs)
  inside another value. If this result determines an associated type,
  preserve the input lifetime through each projection. Returning
  [a longer borrow](tests/spec/callback-projection-borrow/longer.rs)
  still needs an outlives proof.
  A callback and a [default argument](tests/spec/slice-default/closure.rs)
  can supply the same result type. When the caller expects a slice,
  coerce the default `&[]` to that slice. A returned borrow can be
  [shortened](tests/spec/slice-default/shorter.rs) if its source lives
  long enough. Reject [an unrelated lifetime](tests/spec/slice-default/unrelated.rs).
  A [callback on a borrowed slot](tests/spec/borrowed-callback-input/later.rs)
  can write an empty variant before a later argument supplies the
  element type. For `F: FnOnce(&mut T)`, keep the call's borrow of `T`
  independent of any reference inside `T`. A [local reference](tests/spec/borrowed-callback-input/local.rs)
  still cannot escape through the slot.
  A [closure returning another closure](tests/spec/nested-closure-inputs/wrapped.rs)
  can capture one of its parameters before the parameter type is known.
  Once a call supplies the argument, determine how the inner closure
  uses it. Reading a copyable value is compatible with `FnMut`.
  Moving a non-copyable field out of its environment requires `FnOnce`.
  When a function requires `FnMut`, a returned callback may need
  a [mutable binding](tests/spec/nested-closure-inputs/mutable.rs),
  even if its fields are copyable.
  A [visitor](tests/spec/captured-slot/associated-item/visitor.rs)
  may infer the slot type through a method bound such as
  `I: Supply<Item = T>`. Use the input lifetime from the visitor's
  callable bound even when the visitor is passed by mutable reference.
  A borrowed item must stay live while the caller uses the slot.
  If the item is a [copy](tests/spec/captured-slot/associated-item/copier.rs),
  its source borrow can end inside the visitor.
  When [several associated types](tests/spec/captured-slot/associated-item/transient.rs)
  constrain an operand, distinguish the one that fixes the slot from
  one that fixes a method parameter. A second borrow used only by
  the method can end before the slot is read.
  If an [inferred parameter](tests/spec/captured-slot/projected-inferred.rs)
  selects an associated type, the first call can determine the slot's
  element type. Preserve the lifetime of the selected value when the
  closure finishes checking.
  In a [nested method call](tests/spec/inferred-captures/nested-pick.rs)
  a captured receiver and an inferred parameter can supply the inner
  borrow together. Keep its outlives requirement on the final result.
  An explicit `|item: &u8|` still requires the body to work for any
  input lifetime.
  A [captured input](tests/spec/copied-inputs/) can be passed by
  value on every invocation when its type has a `Copy` bound.
  This also works when a supertrait of the parameter or associated
  type requires `Copy`. A `Clone` bound alone does not allow copying.
  When [a trait constructor](tests/spec/trait-constructors/) returns
  `Self` without taking it as input, the caller can supply the lifetime
  omitted from a result such as `View::build(v)`. The arguments still
  have to satisfy the constructor's bounds. In particular, a borrow
  stored in the view must last as long as that view.
  A closure written where an `FnOnce` bound is expected, or one whose body
  moves a capture out, is consumed by its call, so it may return an exclusive
  loan it holds, such as `&mut *cursor` for a uniquely borrowed `cursor`.
  Otherwise the closure is `FnMut` and may not, even if it is later passed
  to an `FnOnce` parameter (`tests/spec/consuming-capture-loans/`).
- The call traits stand for core's `#[fundamental]` `Fn`, `FnMut` and
  `FnOnce`, which no crate implements explicitly. Coherence may therefore rely
  on a type being uncallable: `impl<T, F: FnMut(&T, &T) -> bool> P<T> for F`
  is disjoint from `impl P<u8> for Local` and, for `P`, from `impl P for u8`.
  `&F` is callable only through `F: Fn` and `&mut F` through `F: FnMut`.
  A safe Rust function pointer can satisfy a callable bound when its
  input types, arity and output match. An unsafe or foreign function
  pointer cannot. Check the call trait and signature supplied by a
  callable object before declaring an overlap
  (`tests/spec/callable-coherence/`).
- Coerce noncapturing closures to compatible function pointers through the
  existing calling convention. Check inputs, result and callable safety. A
  captured closure must not silently discard its environment during coercion.
  When a generic result fixes the pointer to `fn(&(K, V)) -> (&K, &V)`,
  the closure must work for every input lifetime, even if this call only
  needs one (`tests/spec/pending-callback-inputs/pointer-argument/`).
  Without an expected type, `if` branches, `match` arms and array elements that
  are distinct noncapturing closures, or such closures with function items or
  pointers, join at a function pointer. A capturing closure does not join.
- For a [borrowed collection](tests/spec/borrowed-producers/), follow the
  associated type of the iterator or producer that visits its elements.
  A callback can assign through a mutable element reference and thereby
  determine the element type of the original collection. Check the
  selected trait bounds and the lifetime of any reference it stores.
  If that [stored reference](tests/spec/stored-borrows/) comes from
  the caller, its lifetime stays in the caller's scope. Check this even
  when the callback argument is the first place that determines the
  element type of the collection.
- When [mapping a choice](tests/spec/mapped-alternatives/choice.rs),
  infer the callback input from the shared output type. An alternative
  can infer a generic error type from the caller. A conflicting error
  type on the other alternative still rules out the call.
- A [direct call](tests/spec/captured-call-input/borrowed.rs) inside a
  closure can pass a borrowed capture alongside its own parameter.
  Check each argument in the calling closure's scope. The result
  can borrow from the parameter even when the capture lives for
  less time. Returning the shorter borrow still requires proof.
- A [borrowed error](tests/spec/opaque-call-argument/opaque.rs)
  can supply an opaque function's remaining argument through the
  bound `P: Parser<&'i u8, Error = Mark<&'i u8>>`. Match both the input
  and the error type. Preserve the borrow when checking the result.
- An [associated function](tests/spec/item-callback-input/associated.rs)
  can consume the projected output of a generic function item.
  Its input may determine the item's type arguments. Keep a borrow
  inferred from the caller in the caller's lifetime scope, including
  when an adapter forwards another parser's error type.
  When the mapper fixes the input to `&i8`, diagnose the
  [conflicting argument](tests/spec/item-callback-input/wrong-argument.rs)
  of the later method call.
- Use a unique method bound such as `X: Apply<(fn(u8) -> u8, u8)>`
  to type a closure inside a [tuple](tests/spec/callback-contracts/expected-input.rs)
  or [constructor](tests/spec/callback-contracts/constructor-input.rs).
  Coerce each noncapturing closure to the required function pointer.
- A [mapping callback](tests/spec/tuple-callback-input/method.rs)
  can use a method or field of its first tuple element before the
  producer's second result type is known. Infer the first element from
  the public tuple equality. Verify the entire tuple and the producer's
  trait bounds once both results are known.
- A [second alternative](tests/spec/open-alternatives/inferred.rs)
  can return `Value::None` when the first returns `Value::Some(byte)`.
  Infer the shared output through the producers' public associated
  equalities, including when each infers its own borrow of the same
  input. Check both output types and the lifetime of the returned error.
- A [pair of alternatives](tests/spec/borrowed-alternatives/full.rs)
  can wrap two opaque results whose error values borrow the input.
  Infer the tuple for each mapping closure from the producer's public
  `Output` equality. Keep the lifetime of its `Error` when matching the
  alternatives. Both must accept the same input and agree on the result
  and error types, even when only one alternative is called.
- In `F: for<'a> FnMut(L::Item<'a>)`, each call can borrow the lender
  for a fresh lifetime. The associated type's `where Self: 'a` clause
  applies when the callback input is formed. Check it with the actual
  lender. A [second visit](tests/spec/lending-inputs/twice.rs) can see
  the first visit's update. The same rule applies to a [stored
  callback](tests/spec/lending-inputs/filter.rs).
  Reject a [borrow that escapes](tests/spec/lending-inputs/escape.rs)
  or a [lender that cannot support the bound](tests/spec/lending-inputs/short.rs).
  At a [generic call](tests/spec/callback-contracts/borrowed-lender.rs)
  or [method call](tests/spec/callback-contracts/receiver.rs), check
  every lifetime covered by the bound. A second argument that borrows
  the lender for one such lifetime cannot discharge this obligation.
  A [fixed input](tests/spec/lending-inputs/fixed.rs) needs its outlives
  proof at the declaration. For a higher-ranked callable, open its
  [whole input tuple](tests/spec/callback-contracts/input-tuple.rs)
  together, including [associated types](tests/spec/callback-contracts/bound-input.rs).
  Check the [output](tests/spec/callback-contracts/output.rs) separately.
  A [nominal argument](tests/spec/callback-contracts/nominal-input.rs)
  like `Checked<T>` still requires evidence for its trait bounds, even
  when the callback is never called.
  A struct field of type `&'a T` [implies](tests/spec/callback-contracts/implied-field.rs)
  `T: 'a`. Separate [fields](tests/spec/callback-contracts/missing-field.rs)
  of types `&'a u8` and `T` do not.
- A [callback view](tests/spec/projection-inputs/) can use a projected
  default such as `<Borrow<&'v mut T> as Raw>::Elem`. When checking
  `for<'v> FnOnce(View<'v, T>)`, the borrow in the input gives
  `T: 'v` at each invocation. If [`T` is a reference](tests/spec/projection-inputs/borrowed.rs),
  keep its caller lifetime in both the referent and the projected element.
  A callback receiving [just the element](tests/spec/projection-inputs/element.rs)
  may use it for that lifetime. Requiring [`'static`](tests/spec/projection-inputs/element-static-reject.rs)
  or returning the borrowed view still needs a separate proof.
- A [wrapper](tests/spec/wrapped-output/) can implement a trait with
  `type Output = R` when its callback implements `FnOnce() -> R`.
  Infer the result before using its fields or methods, including when
  the callback borrows a local variable. Check that a returned reference
  lives long enough for its use.
- Support borrowed callable objects, nested reference receivers, associated
  and projected callable inputs, quantified lifetimes and returned closures.
  Keep public late-bound slots, enclosing capture lifetimes and local proof
  variables distinct. A result reborrowed through a captured shared reference
  needs only that reference's lifetime, even when the closure borrows the whole
  binding that holds it. Use inferred callable inputs through aliases and
  associated projections while retaining their original proof obligations.
  A required input projected from a borrowed receiver, as
  `<&mut T as Cursor>::Item` through `impl Cursor for &mut I`, is normalized
  before it is compared with a closure, function pointer or callable premise
  that takes `T::Item` (`tests/spec/borrowed-receiver-projections/`).
  In a [nested transaction](tests/spec/deferred-transaction/deferred.rs),
  the surrounding function may determine the error type of a closure's
  result after it runs. The calls inside the closure still constrain the
  lifetime of the mutable context. Check these constraints in the scope
  that supplied the context, including across [two nested calls](tests/spec/deferred-transaction/nested.rs).
  In a [nested call](tests/spec/inherited-callback-lifetimes/nested-pair.rs),
  a bound like `FnOnce(&mut Context<'a>, &mut Context<'b>)` keeps the
  enclosing function's `'a` and `'b` even if the closure captures the
  second argument first. Each call may reborrow both contexts briefly.
  It cannot [swap the contexts](tests/spec/inherited-callback-lifetimes/swapped.rs)
  or [extend a reborrow](tests/spec/inherited-callback-lifetimes/too-short.rs)
  to the lifetime of the reference stored inside a context.
  An item lifetime named by the caller's bound, as in
  `impl Iterator<Item = &'a u8>`, stays that caller lifetime in an adapter's
  callable premise, also under the premise's own binders
  (`tests/spec/borrowed-item-premises/`).
  During method selection, a bound such as `P: FnMut(&I::Item) -> bool`
  may still require a lifetime check. If a later callback needs an
  associated type from that implementation, keep the projection pending
  until the bound can be checked. A callback with the wrong input must
  still fail (`tests/spec/pending-callback-inputs/`).
  Use earlier arguments with the same abstract family application to type
  a later callback. The family can belong to a projected type, as in
  [combining two values](tests/spec/family-callable-inputs/combine.rs).
  The expected family result can also determine a missing type inside
  the [closure result](tests/spec/family-callable-inputs/nested-output.rs).
  An earlier call can return a type with an unknown argument, such as
  `M::Value<Buffer<_>>`. When the next call takes that same abstract
  family, the closure can use the [buffer's methods](tests/spec/family-callable-inputs/accumulator/assignment.rs)
  to determine the missing element type. This also applies when the
  [first call is nested](tests/spec/family-callable-inputs/accumulator/nested.rs)
  inside the second. Keep both family applications subject to their
  original bounds.
  An opaque result that captures a callback can still expose its
  declared associated item type. Use that type to choose between
  implementations taking owned or borrowed items, even when the
  callback's capture types have yet to settle
  ([append example](tests/spec/opaque-callback-items/append.rs)).
  When a [callback returns an opaque parser](tests/spec/opaque-callback-captures/chain.rs),
  use `H: Parser<I, Error = Self::Error>` to infer the new parser's
  error type from the first parser. Both parsers must expose the required
  associated type through their public bounds.
  A [returned closure](tests/spec/opaque-invocations/result.rs) can take
  its input type from the next call and its remaining type arguments
  from the expected result. Check the public `Fn`, `FnMut` or `FnOnce`
  signature and enforce the corresponding borrow or move of the receiver.
  A [captured parser](tests/spec/captured-opaque-receivers/process.rs)
  can also get its error type from the method result inside a closure.
  Use the receiver's public equality and check the method's full bounds.
  A [blanket implementation](tests/spec/opaque-callback-results/choice.rs)
  can connect those arguments to the public signature of a callback.
  Check each callback's inputs, result and required call trait. An
  [`FnOnce` promise](tests/spec/opaque-callback-results/once.rs) alone
  cannot satisfy `FnMut`. If two alternatives promise
  [different outputs](tests/spec/opaque-callback-results/wrong-output.rs),
  report the failed trait requirement.
  For a [tuple of parsers](tests/spec/opaque-callback-results/composed.rs),
  infer the shared error type across the operands and give each map
  closure its own tuple of outputs. Keep the same result when an operand
  has [explicit type arguments](tests/spec/opaque-callback-results/fixed.rs).
  A [mapping method](tests/spec/mapped-opaque-receiver/blanket.rs)
  can change a parser's output while preserving its error type. Infer
  the receiver's error argument from the enclosing result through the
  mapping implementation's `Error = E` bound. Check the callback
  against the receiver's original output and the mapped result.
  If the public output is `u8`, diagnose a [conflicting annotation](tests/spec/mapped-opaque-receiver/wrong-closure.rs)
  at the closure parameter `x: u16`. The output is already known there,
  even while the error argument is still being inferred.
  An [opaque operand](tests/spec/opaque-primitive-results/mapped.rs)
  may fix one element of the callback's input tuple with a public
  `Output = u8` equation. Infer that element even if the producer's
  error argument still depends on the enclosing call. Check the same
  equation in a [nested tuple](tests/spec/opaque-primitive-results/composed.rs).
  A closure can take a function pointer with an elided object
  lifetime. In `|f: fn(&dyn Query, &Ask) -> u32| ...`, the pointer
  binds two lifetimes. The `dyn Query` object inherits its reference's
  lifetime even when this type is written inside a function
  ([callback example](tests/spec/object-pointer-inputs/elided.rs)).
  A function item can satisfy an abstract callable input when its full
  signature matches that input. Required callable goals may wait for inference.
  For a [generic function item](tests/spec/item-binders/inferred.rs)
  satisfying `FnMut(&mut I)`, the caller may infer `I = &'a u8` from a
  method argument. Keep the caller's `'a` distinct from the fresh borrow
  of `I` for each call. Writing the type argument explicitly gives the
  same result. A projected output may borrow the input's contents for
  `'a`, and cannot keep that borrow for `'static` without a bound.
  When a [factory returns a closure](tests/spec/returned-signatures/open.rs),
  keep the lifetime of the input data separate from the fresh borrow
  used to call it. This applies even if the caller still has to infer
  the error type. An [elided input](tests/spec/returned-signatures/open-elide.rs)
  can accept the lifetime chosen at each call. A [borrowed result](tests/spec/returned-signatures/open-pass.rs)
  can live as long as its source. Returning it as
  [static](tests/spec/returned-signatures/open-escape-reject.rs) needs
  a static source.
  A [reader](tests/spec/borrowed-reader-inputs/capture.rs) can take
  `|i: &mut _|` and consult a captured slice. The outer borrow lasts
  for one call. Infer the type behind it from the body and the caller.
  [Storing a reference](tests/spec/borrowed-reader-inputs/store.rs)
  requires that reference to outlive the borrow stored in the input.
  A [hole](tests/spec/borrowed-reader-inputs/hole-reject.rs) cannot
  introduce the second quantified lifetime of an
  [explicit input](tests/spec/borrowed-reader-inputs/every.rs).
  A [mapper](tests/spec/mapped-tuple-fields/map.rs) can store a
  borrowed tuple field in a result. Infer the [tuple fields](tests/spec/mapped-tuple-fields/tuple.rs)
  even when their lifetimes are still open. A lifetime inferred while
  checking the mapper constrains its caller, just as one inferred
  before checking the mapper does. A [helper](tests/spec/mapped-tuple-fields/reborrow.rs)
  may reborrow that field. A helper that returns [independent static data](tests/spec/mapped-tuple-fields/shorten.rs)
  can supply a shorter covariant result without demanding a static input.
  The mapper cannot [return the field as static](tests/spec/mapped-tuple-fields/tuple-reject.rs)
  unless its input permits that.
  A [nested callback](tests/spec/nested-parser-inputs/closure.rs)
  can determine the referent of an outer `&mut _` parameter. The data
  may [outlive the call](tests/spec/nested-parser-inputs/output.rs).
  A callback requiring [static data](tests/spec/nested-parser-inputs/three-escape-reject.rs)
  still cannot be called on an arbitrary input.
  A [factory](tests/spec/parser-factories/map.rs) can return a parser
  whose callback takes a reference into the input. Infer the lifetime
  from the eventual input even when the callback is [another closure](tests/spec/parser-factories/closure.rs).
  The caller must still satisfy a [static requirement](tests/spec/parser-factories/static-reject.rs).
  A returned reference cannot [outlive the input](tests/spec/parser-factories/local-reject.rs).
  A callback can receive [a pair](tests/spec/projected-pairs/map.rs)
  whose first field is known before the input stream fixes the second.
  Check the first field using the function's return type. The eventual
  call still has to prove the [associated type](tests/spec/projected-pairs/part-wrong-reject.rs)
  and the [stream bound](tests/spec/projected-pairs/missing-reject.rs).
  A [mapping closure](tests/spec/mapped-references/borrow.rs) can cast
  a borrowed record with `as _` when the result fixes its type.
  The borrow still cannot [escape](tests/spec/mapped-references/escape-reject.rs).
  A [parser adapter](tests/spec/parser-callbacks/map.rs) can take a
  closure whose input comes from the parser's result. Infer that input
  before checking field access or method calls in the closure. Use
  the [public type arguments](tests/spec/parser-callbacks/pair.rs)
  of an opaque parser. If a [condition uses the wrong field](tests/spec/parser-callbacks/pair-reject.rs),
  diagnose the incompatible type at the field used as a boolean.
  A [borrowed result](tests/spec/parser-callbacks/returned.rs)
  can keep the lifetime of the input data through the adapter.
  An [unrelated lifetime](tests/spec/parser-callbacks/unrelated-reject.rs)
  cannot replace it.
  When a [function item](tests/spec/borrowed-dispatch/slice.rs)
  implements a trait through `FnMut(&mut I)`, the argument can supply
  the borrow for `I` while the function determines its referent. This
  lets an array borrow coerce to a slice. A [returned slice](tests/spec/borrowed-dispatch/borrow.rs)
  still borrows that array and cannot [escape](tests/spec/borrowed-dispatch/escape-reject.rs).
  When a [wrapped closure](tests/spec/wrapped-inputs/static.rs) forwards a
  method argument through a generic function, the result keeps the
  argument's lifetime. A [short borrow](tests/spec/wrapped-inputs/escape-reject.rs)
  cannot supply a static result.
  This also applies when [one opaque result](tests/spec/wrapped-inputs/relay.rs)
  exposes the associated output of another. Resolve that output using
  the lifetime of the actual argument.
  A [factory that returns a parser](tests/spec/borrowed-adapters/adapter.rs)
  can wrap a generic function whose associated output borrows the input.
  Resolve that output before determining which borrows the parser carries.
  Discarding the parsed value produces unit. A caller that requires
  [a boolean](tests/spec/borrowed-adapters/adapter-reject.rs) is invalid.
  A [factory with no inputs](tests/spec/reader-factories/discard.rs)
  can return an adapter holding two function items. When the caller
  chooses the input type, use it to resolve the second reader's
  associated output. Preserve both lifetimes when the input is a
  [borrowed view](tests/spec/reader-factories/nominal.rs).
  A [safe function pointer](tests/spec/reader-pointers/ptr-borrow.rs)
  can supply the output of a blanket callable implementation. Its
  result can borrow the contents of the input beyond the call.
  An [initializer](tests/spec/fold-results/fold-method.rs) can determine
  the accumulator type before the combining closure uses its methods.
  Infer the input and result from the adapter's public bounds, including
  type parameters of its enclosing implementation.
  A [function item](tests/spec/item-input-lifetimes/) may bind
  two independent lifetimes while its caller chooses one of them.
  For example, `fn(&mut Self, Field<'_>)` can satisfy `Fn(&mut Self, T)`
  when the caller fixes `T` to `Field<'a>`. Infer the receiver's
  type parameters even if another argument will determine `T`.
  A returned borrow must still come from the required argument.
  A [method used as a callback](tests/spec/method-item-results/through-self.rs)
  may have several implementations for one receiver. In
  `Wrap(r).map(View::read).same()`, the expected result of `same`
  determines which field `read` borrows. Infer the receiver from
  `r` and use the eventual result type to select the implementation.
  The returned reference still borrows the input. If no context
  distinguishes the implementations, reject the ambiguous call.
  A [callback field](tests/spec/callback-result-drop/) can return a
  generic enum by value. Plan cleanup for that result at its concrete
  type, including when a pattern moves out its payload and a replacement
  assignment drops the previous value.
  A returned [parser closure](tests/spec/opaque-closure-errors/inferred.rs)
  can construct an error without spelling its generic argument. Infer
  that argument from the declared parser result. Check the closure's
  captured references against the stated lifetime bound.
  An [opaque parser](tests/spec/opaque-callables/inferred.rs) returned in
  a record can use a generic function item. Apply the parser's callable
  bound to infer the item's input and output types. Two fields may use
  the same function at different types. Check each instance's bounds.
  A blanket implementation whose condition is a quantified callable bound
  normalizes its members for a closure whose result is still being inferred,
  keeping that condition's binders below the projection's own scope. A member
  that another blanket implementation forwards, as `IntoSource::Item` names
  `Source::Item` for `Mapped<F>` with `F: FnMut(u8) -> B`, takes the
  closure's still-open result, which the caller's bound then fixes
  (`tests/spec/blanket-callable-projections/`).
  When a [closure returns a pointer](tests/spec/closure-pointer-results/inferred.rs),
  the caller can infer its pointee from a cast inside the closure.
  An [expected element pointer](tests/spec/closure-pointer-results/element.rs)
  still takes precedence for a reference to an array.
  A [conversion](tests/spec/conversion-fallback/borrow.rs) can use the
  array pattern in a `let` binding to select an implementation. This
  fixes both the success type and the error passed to a fallback.
  If the fallback never returns, it still has the chosen result type
  and receives the original borrowed error. A
  [static result](tests/spec/conversion-fallback/escape.rs) cannot
  borrow a local variable.
  When only the creator's later inference settles a closure's result, check
  the closure body with that result in the body's own lifetime frame. The
  creator proves what the body requires between the creator's lifetimes
  (`tests/spec/settled-closure-results/`). A closure body may leave its
  result's type open, as a `collect` naming no collection does, until the
  creator's own collection fixes its element type; if nothing fixes it,
  the type is ambiguous. A result that fills an open type
  of the expected callable, such as `U` in `F: FnMut(T) -> U` or in an
  expected `Slot<U>`, reaches the creator only with the lifetimes the closure
  exports, such as a static's, a capture's or one free through a raw
  pointer, never with a lifetime of the body's own frame
  (`tests/spec/open-closure-results/`).
  When a closure moves an argument into a method, its result may keep a
  borrow from that argument even if a different type argument still awaits
  inference. For example, `|pair| pair.map(|data| Read(data))` preserves
  the input lifetime of `Data<'a>` in `Pair<Data<'a>, Extra<U>>` while
  a later use determines `U`. An unrelated output lifetime still rejects
  (`tests/spec/open-closure-results/map-pending.rs` and `map-escape.rs`).
  A nested closure can call a captured closure whose result contains a
  borrow and an open type argument. Import the borrow from the body that
  defines the captured closure. Each nested call retains its lifetime
  even when only the final use fixes the open type
  ([lookup example](tests/spec/open-closure-results/nested-borrow.rs)).
  A returned function pointer field can name a lifetime of the creator.
  For example, the field `visit: fn(&mut dyn Seed<'de>)` in a closure's
  inferred result takes `'de` from the assigned function. Keep that
  equality even if a later use supplies the type expected of the result.
  An unrelated caller lifetime still rejects
  (`tests/spec/open-closure-results/object-visit.rs`).
  When the body settles a hole of the creator's contextual signature, as a
  fold's accumulator `List<?E>` becomes `List<&[u8]>`, the creator reads the
  hole with its own lifetimes: a captured, imported or enclosing slot
  becomes the lifetime it stands for. A reborrow of a captured slice that
  the accumulator receives is named by the capture it equals, in the
  signature and in the hole. A borrow of a body local or of a moved capture
  has no caller name and stays rejected. A borrow of an
  [enclosing local](tests/spec/context-hole-lifetimes/enclosing-local.rs)
  can instead use the lifetime of the shared capture. An input hole that only the body
  settles, as digest's `buf.try_into().map(|buf| finalize_into(self, buf))`
  makes `try_into`'s open target `&mut Output<D>`, takes a lifetime the caller
  owns, just as for a written or elided annotation of the input. The caller
  reads the hole and the closure's input with a fresh lifetime of its own, so
  a result that returns the input keeps the caller's loan live (E0506), and a
  `'static` the body requires falls to the caller (E0521)
  (`tests/spec/context-hole-lifetimes/`).
  A [nested callback](tests/spec/scoped-captures/scoped.rs) that moves
  a generic value into a scoped call needs the value to outlive the
  scope. Check this requirement where the caller chooses the lifetime.
  A borrowed value cannot meet an arbitrary [static requirement](tests/spec/scoped-captures/static-reject.rs).
  An [opaque callback](tests/spec/opaque-drop/mutable-reject.rs) can use
  its borrowed inputs when it is dropped. Keep the loans live through
  the end of the binding's scope unless the caller knows that the
  callback implements [Copy](tests/spec/opaque-drop/shared-copy.rs)
  or has already moved it away.
  The same rule applies to a [tuple field](tests/spec/opaque-drop/tuple-reject.rs).
  Accessing a sibling leaves the opaque value in place.
  When a callback returns a tuple, a record moved out of the tuple
  can take a shorter lifetime in a new local. Check the record's variance
  and keep any borrowed value alive through the last use of that field,
  including when the caller is itself a closure
  (`tests/spec/tuple-storage/`).
  Apply the same rule when the closure fixes the type of a captured
  place, for example by assigning `Some(view)` to a variable initialized
  with `None`. The creator must keep the borrow live through the last use
  of the stored value. This also holds when an inner closure writes the
  value, when the creator reads it through another inferred type, or when
  a `move` closure stores a copy of a reference.
  A closure can read a container before the first insertion determines
  its element type. For example, `|| bin.empty()` can check a bin that
  later holds a reference. Use the lifetime inferred by the caller when
  checking the read. The caller must still keep each stored value alive
  through the last use ([examples](tests/spec/pending-callback-inputs/observed/)).
  When a later call supplies the type of an outer closure parameter,
  use the same lifetime for that parameter in nested captures. Keep a
  reference stored through a nested closure live for every subsequent use
  (`tests/spec/pending-callback-inputs/nested-input/`).
  A closure whose input lifetime comes from the creator's inference, as
  `|p| &p.1` passed where `FnOnce(&'a Pair) -> U` is expected, can return a
  borrow reached from that input, also through the associated item of a
  cursor the body creates, which only the finished body normalizes. The
  creator proves what the body requires of the input. A borrow of a creator
  local that dies first, a result of an unrelated lifetime and an annotated
  input stored in a capture stay rejected
  (`tests/spec/contextual-closure-requirements/`).
  An [object cast in a callback](tests/spec/mapped-object-borrows/)
  requires its concrete type to outlive the object. If that type
  contains an input borrow, check the borrow against the returned
  object's lifetime in the body that supplies the input.
  A [scoped callback](tests/spec/scoped-callables/) can receive
  `&'scope Scope<'scope, 'env>` for any `'scope` that `'env` outlives.
  If the callback uses a generic value or produces a generic result
  required to live for all of `'scope`, check that type against `'env`
  in the body that creates the callback. That body may infer a short
  enough environment. When another argument fixes `'env`, the types
  must satisfy the bound at that lifetime.
  In a [nested callback](tests/spec/scoped-callables/nested.rs),
  a function called repeatedly can lend a shared capture to a closure
  that lives for the entire scope. Check that loan where the shared
  capture originates. A task owned by the current call must move into
  the inner closure if a borrow of it would outlive the call. A
  repeatable callback cannot lend an exclusive capture for the scope.
  An implementation the body selects can equate a result's lifetime with an
  input's, as `impl<'a> Conv<&'a u8> for &'a [u8]` ties a converted element
  to its slice. Before naming the result's lifetimes, select every goal the
  body already determines, as rustc does. The result then carries the input's
  lifetime, while a conversion of a body local stays rejected. The same holds
  when the creator's declared type names the result's lifetime first, as when
  `x.map(|s| s.conv())` is the tail of a function returning `Opt<&'a u8>`: the
  creator proves that the input outlives `'a`
  (`tests/spec/impl-proved-results/`).
  A projected callback input can already have a known shape while one
  argument is still open. In a fold over mapped results, the accumulator
  may supply the error type only after an inner closure calls a method
  that takes the result by value. Keep that constraint through capture
  selection and reject a conflicting error type
  ([fold inputs](tests/spec/fold-inputs/)).
  If the mapper borrows its caller, keep that lifetime distinct from the
  fold callback's bound lifetimes even while the error type is open.
  A bound such as `I: Values<Item = &'a T>` can also supply the referent
  of a later closure input `&T` before a field access. Check its field
  type and reject any borrow that escapes the owner
  ([deferred callbacks](tests/spec/deferred-callbacks/)).
  A [callback returning a pair](tests/spec/projected-pair-inputs/)
  can leave both constructors' type arguments open. If a consumer
  requires both elements of the projected pair to implement
  `Read<E>`, use its inferred `E` for both constructors. Check
  every bound after inference, including on a written argument.
  With `I: Values<Item = (K, T)>`, a callback on `T` can read its fields
  as soon as the source determines that component. The type of a numeric
  key can remain open until later in the call
  ([tuple items](tests/spec/pending-callback-inputs/tuple-item/)).
  When `I: Values<Item = T>` supplies the [whole item](tests/spec/pending-callback-inputs/whole-item/)
  to a closure, a tuple pattern can name its components. Use the earlier
  source's associated type before checking field reads on those components.
  This also applies when a mapper constructs the tuple inside another source.
  A literal can remain open while one callback builds a row and a later
  callback uses that literal together with a known field.
  In nested calls to `collect`, the outer call can determine the shape of
  a callback's result. Use the inner call's bounds to infer the remaining
  arguments, including the error type. An incompatible element or error
  type must fail ([nested collection](tests/spec/pending-callback-inputs/gather/)).
  Point to the inner collection call when its element requirement
  fails after the outer result type becomes known.
  A [method bound](tests/spec/bound-inputs/function.rs) can give a closure
  its parameter types and the function pointer it must coerce to.
  Reject a [capturing closure](tests/spec/bound-inputs/capture.rs) in
  that same position.

  The expected type of a [trait constructor's result](tests/spec/bound-inputs/trait-result.rs)
  can also expose a function pointer input. For a closure that
  [casts its argument](tests/spec/bound-inputs/casts.rs), wait for the caller
  to determine the input type before checking the cast. Preserve the
  input borrow on a returned slice and reject a [slice that escapes](tests/spec/bound-inputs/cast-escape.rs).
  When [building a reader](tests/spec/bound-inputs/adapter.rs), let a
  function item determine its stored input independently of the borrow
  used for each call. Exclude a competing method whose associated type
  requires an implementation missing on that input.

  A closure may [borrow an empty slot](tests/spec/borrowed-fallback/borrow.rs)
  before its element type is known. If a call inside the closure determines
  that type, check its lifetime in the body that owns the slot. The borrow
  of the slot itself can be shorter.
  In nested callbacks, check a requirement on a captured input in the body
  that chose its lifetime. A callback passed a row of string literals can
  give its elements to a function requiring `&'static str`. A row holding
  references to locals fails the same requirement
  (`tests/spec/nested-callback-lifetimes/`).
  When a function takes `&dyn Fn(&[u8], &u8) -> K`, infer `K` from a borrowed
  closure or function item's signature. Prove the bounds on `K` and the
  callable's receiver and lifetime requirements before erasing its type
  (`tests/spec/callable-object-inference/`).
  A blanket implementation for `F: FnMut(&A::Value, &B::Value) -> bool`
  can coexist with one for a non-callable local marker. Check the
  receiver even while the argument projections remain open. Reject an
  overlap with a function pointer that satisfies the bound
  ([projected inputs](tests/spec/projected-matchers/)).
  When a method returns `Self::Values` and takes `F: FnMut(usize) -> T`,
  the generator closure returns one `T`. The method returns the selected
  container type. Check both signatures independently for a method
  invoked as `Self::generate` or `<Self as Sequence<T>>::generate`
  ([generator methods](tests/spec/projected-generators/)).
  In a record literal, earlier fields can determine the inputs of a
  closure stored in a later generic field. Use the record's bound
  `F: FnMut(&D, &mut T)` to check `|&n, target| **target = n as u16`
  when the earlier fields supply `D = u8` and `T = &mut u16`. Assigning
  the byte directly still fails the type check
  ([record callbacks](tests/spec/record-callbacks/)).
  A closure that returns another closure inside a struct must preserve
  its captured borrows even when the caller supplies the inner input
  type later. A returned predicate can borrow a local of its creator,
  but the borrow must remain valid until its last use
  (`tests/spec/nested-filter/`).
  Cache completed results only after caller terms are settled.
- Settle a generic call's actual callable-output constraints before consuming
  its result as a tuple, nominal, array or callable. Retain complete argument,
  receiver, ownership, lifetime and quantified proof; a field use supplies no
  result shape. Normalize projections introduced by the selected output in the
  existing body environment. A closure written in a generic function names
  that function's parameters, so a goal such as `Guard<{closure}>: Call` is
  not closed; its implementation still settles the call's result before the
  next expression reads a field of it
  (`tests/spec/constrained-call-outputs/generic-closure-subject.rs`).
- Prove original bodies, including unused closures and unused nested children,
  before accepting the program. Prove demanded substitutions and adapters as
  well. Returned references require actual source lifetime evidence; selection
  of a callable implementation or an object table cannot establish that proof.
  A method call's automatic receiver borrow is such evidence, exactly like the
  explicit `&place` or `&mut place` it stands for: a closure may return it
  from a static, but not from one of its own locals
  (`tests/spec/receiver-borrow-results/`).
  Entry-free library validation must report an ordinary body failure before
  rejecting an otherwise unsupported metadata transport shape.

Consult the pinned [closure type rules](../doc/rust-reference/src/types/closure.md),
[closure expressions](../doc/rust-reference/src/expressions/closure-expr.md),
[call expressions](../doc/rust-reference/src/expressions/call-expr.md) and
[coercions](../doc/rust-reference/src/type-coercions.md). Unsafe capture operations
with raw pointers or packed storage belong to PA27; owning library pointers
belong to PA26. Async closures belong to PA43/PA44. PA29 owns cross-crate transport
of exposed closure and opaque types. These boundaries do not excuse missing
ordinary capture, call or lifetime checks in this assignment.

Check three decisions separately. What does the environment store, how does
the body use it, and which receiver does this call permit? Passing a closure
to an `FnOnce` parameter alone says little about the first two. Compare
an [owned byte](tests/spec/captures/clone-owned.rs) and a
[mutable borrow](tests/spec/captures/clone-mutable.rs) under the same
`Clone` requirement.

Follow a returned reference through tuple fields to its last use. Compare
[writing while it is live](tests/spec/callable-results/active-loan.rs)
with [writing afterwards](tests/spec/callable-results/returned-loan-last-use.rs).
Try reusing one inferred closure on two temporary arguments, then repeat with
longer-lived bindings and with two direct generic calls. Check which lifetime
choices persist between calls.

Before lowering a closure, try a call whose last argument fixes the type of
the first argument's closure parameter. Call a method on that parameter.
Compare the inferred and explicitly annotated versions. A numeric index
inside the closure can likewise constrain a literal captured from outside.

For a closure that moves a captured mutable reference out of its environment,
compare a single consuming call, a second call and a call through a shared
reference. Repeat with a closure that only reborrows the referent.
Check which value remains owned after each call.

For a [closure parameter with an open field](tests/spec/closures/aggregate-inputs/),
apply the enclosing type's bounds to reads and writes in the body.
An unused closure still needs a well-typed parameter and body.

### Callback arguments and results

A callback that accepts any input lifetime can be
[passed for a particular borrow](tests/spec/reference-objects/callback-input.rs).
A callback restricted to [static inputs](tests/spec/reference-objects/callback-static.rs)
cannot do the same. A [nested callback](tests/spec/reference-objects/callback-nested.rs)
can supply a promoted constant as its result. A reference to a
[local variable](tests/spec/reference-objects/callback-local.rs) must
still meet the caller's lifetime requirement.

With [a mapping closure](tests/spec/opaque-callback-results/opaque-map.rs),
use the producer's public associated equality to constrain the callback.
When the caller supplies the concrete input, resolve its item type for
both the expression and the call signature. Check the
[annotated caller](tests/spec/opaque-callback-results/opaque-map-annotated.rs)
and [a producer without a closure](tests/spec/opaque-callback-results/opaque-forward.rs)
independently.

## Runtime and text contract

Use PA11's `rustgm --emit-lowir` interface and input/output options.
Preserve the earlier inspection modes and their proof boundaries.
Success exits 0 with deterministic LowIR and empty standard error.
A source error exits 1 with a diagnostic and empty standard output.

Use the course's aggregate/out-pointer ABI and PA23 object layout. A closure
environment carries its selected capture fields. Fn and FnMut adapters borrow
that environment with their respective permissions; FnOnce transfers ownership
and performs ordinary cleanup. Noncapturing pointer adapters use the ordinary
function-pointer ABI. Borrowed callable objects use checked method tables and
the existing data/table pair. Use the course's environment layout and
callable symbol rules for LowIR.

## Implementation and performance

Consume typed uses and places produced by the ordinary body checker. Capture
merging must use an indexed path representation rather than repeatedly comparing
every pair of captures. Retain the checked source conditions needed by truncated
captures and explicit reference results; do not reconstruct them from rendered
types or lower away a still-unproved lifetime requirement.

Reuse source CFGs, trait selection, canonical argument identities, region proof,
instance discovery and destructor recipes. Suspension must retain the exact
owner's inference and proof state without taking authority over another body's
fresh regions. Share completed selection and projection work; repeated callers
must not repeatedly scan unrelated declarations or regenerate the same adapter.

Test distinct and repeated captures, nested receivers, generic callable
inputs, and growth in unrelated declarations. Verify that repeated demands
reuse adapters and that adding unrelated bodies does not increase capture
analysis work.

## Run the tests

Run the PA24 test target from the repository root.

```sh
make -C pa24 test
```

[The manifest](tests/manifest.json) covers closure creation, invocation,
captured storage, and callable types, including library cases without a
`main`. For an executable case, use the
[PA11 backend procedure](../pa11/README.md#run-the-tests-and-an-executable).

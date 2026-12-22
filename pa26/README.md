# RustGM Programming Assignment 26 — Language and library hooks

Extend [PA24](../pa24/README.md) and [PA25](../pa25/README.md) with operators,
indexing, library values, and iteration. Use Rust 1.98.0, edition 2024, on
Linux x86-64 with checked arithmetic and aborting panics. The
[PA26 manifest](tests/manifest.json) covers the operator, indexing, iteration,
question-mark/residual control flow, built-in derive, and formatting kernels
below. PA45 exercises them in combination with later
language features and hosted `std` runs.

## Operators and indexing

Identify canonical library traits and members by resolved identity. Aliases,
re-exports, and imports retain that identity. A user trait with the same name
has its own rules. Publish the supported library declarations on demand as
typed records. Prove the complete selected trait application, including its
arguments, associated output, and ordinary method requirements.

- Use the selected `Neg`, `Not`, arithmetic, bitwise, and shift operations.
  Overloaded operands evaluate in source order and pass through the normal
  call, move, and cleanup rules. Selected primitive methods retain PA11's
  checked arithmetic and use the correct scalar widths. A primitive shift
  takes its result type from the left operand. A borrowed shift count can
  have a different width, even when the surrounding expression determines
  the left operand's type ([example](tests/spec/borrowed-shifts/mask.rs)).
  For `&'a T: Neg`, the fresh borrow in `-&self.0` can use the bound
  when the field lives for `'a`. Select `<&'a T as Neg>::Output` even
  if `T` has no owned negation. A bound on `&'static T` still requires
  that the borrow can live for `'static`
  ([accepted](tests/spec/hosted-borrowed-negation/main.rs),
  [rejected](tests/spec/hosted-borrowed-negation-short/main.rs)).
  The operand of `-`
  or `!` takes the whole expression's expected type, which may still be an
  inference variable, such as an unannotated local's. A block, `if`,
  `match`, or `loop` operand coerces its result to it, so it can fix the
  operand's type before the operator is selected, and the operator's
  result must then coerce to the same type. A call, path, or borrow
  operand gets no type from it. When a call returns a reference consumed
  by `Neg` or `Not`, evaluate the call once and pass its returned pointer
  directly to the operator. See [the call operand](tests/spec/operators/unary-uncoerced-reference.rs).
- Pass an expected result through nested unary operators to a block,
  including a labeled block. Check each operator using the resulting
  operand type. For [inferred closure operands](tests/spec/hosted-deferred-operands/main.rs),
  use the first call to resolve open types before numeric fallback.
  A shift count may have a different width and an overloaded operation
  may return a type distinct from either input. Prove the selected
  operator and its associated output in each case.
- For [loop and labeled exits](tests/spec/hosted-coercion-joins/main.rs),
  find a common reference target and adjust each exit independently.
  A later array element can provide the wide destination for earlier
  elements. Retain the selected dereference calls and object metadata,
  including in casts inside a closure.

- For shared indexing, borrow the receiver, evaluate the index, and dereference
  the selected `Index` call's returned reference as a place. Use `IndexMut`
  for writes and mutable borrows, with the same `Index::Output` and the
  selected mutable receiver and result. A `match`, `let`, `if let` or
  `while let` source whose pattern binds by `ref mut` is such a borrow
  (`tests/spec/index-mut/ref-mut-binding.rs`). Preserve one-time evaluation
  and place identity through nested indexing, receiver adjustment, and
  capture.
- Select the `Index` implementation before normalizing its `Output`. An
  index operand whose type still holds integer literals takes the input of
  the one implementation that can accept it, so `c[1]` is a `usize` for
  `impl<T> Index<usize> for Chunk<T>`, also beside an
  `Index<Range<usize>>` implementation, whose `c[1..2]` then takes the
  range. When two integer inputs can accept the literal, the indexing is
  rejected (`tests/spec/index-mut/literal-index.rs`).
- Prefer an exact borrowed key. Otherwise a unique shared input can supply
  the target for a normal coercion, such as `&[u8; 2]` to `&[u8]` or
  `&String` to `&str`. Reject a key that cannot coerce to that target
  ([borrowed keys](tests/spec/borrowed-keys/)).
- Preserve PA10's right-hand-side-first order for primitive compound
  assignments. An overloaded assignment evaluates its destination before
  the right-hand side and uses the selected mutable receiver call. Preserve
  two-phase receiver reservation where applicable. A borrow for mutable
  square indexing itself is immediate. When a [mutable place](tests/spec/assignment/trait-order.rs)
  comes from a call, keep its returned address across the evaluation of
  the right-hand side. A single reborrow for the assignment method needs
  no extra pointer slot. Check the [generic case](tests/spec/assignment/generic-order.rs)
  for the same order of effects.
- Select canonical methods through the same qualified, lexical, and
  parameter-bound lookup used for user traits. Retain the usual orphan and
  overlap checks, and verify normal call and reification requirements.

When an operator implementation uses the same type for both operands,
infer a common lifetime for covariant borrows in their fields. Try
[swapping the operands](tests/spec/operators/result-borrow-reverse.rs).
The result still cannot promise a static borrow of caller data. For an
indexed closure, check whether the call needs a mutable receiver before
choosing between `Index` and `IndexMut`. Exercise manual `Copy` implementations
against the hosted declarations as in [the wrapper test](tests/spec/hosted-copy-u8/main.rs).

For an [implementation restricted to a lifetime](tests/spec/hosted-conditional-copy/main.rs),
check the lifetime at each by-value read, including the first read of a
wrapper such as `Option<Byte<'a>>`. Borrowing the wrapper or reading just
its reference field does not require copying the wrapper.
When a method requires `T: 'a` and calls a [visitor](tests/spec/hosted-callback-copy/main.rs)
with a value containing `'a`, first prove the bound at the call. Inside
the visitor, the same bound can justify copying an extracted entry.
Without the bound, a generic function cannot duplicate that entry.

## Comparisons and library values

Support the graded `PartialEq`, `Eq`, `PartialOrd`, and `Ord` cases.
Both comparison operands are borrowed in source order. Each borrow views its
operand through a supertype, so `Option<&'static str>` compares with
`Option<&'a str>` without requiring `'a: 'static`. An invariant operand type
or an implementation for a named lifetime still constrains the operands.
When one type argument is still unknown, as in
[`result.as_ref() == Ok(item)`](tests/spec/hosted-open-comparison/main.rs),
give the known reference fields a fresh covariant view for the comparison.
This lets a borrow end on each loop iteration. A [reference used
after a write](tests/spec/hosted-open-comparison-loan/main.rs) still
prevents the write.

For [three-way comparisons](tests/spec/hosted-orderings/main.rs), preserve
the signedness of the inputs. Form the ordering from the two comparisons
at the width of their results, then narrow it to the enum tag. Subtracting
the original inputs could overflow.

When a [comparison](tests/spec/inferred-operand/option.rs) determines
the element type of an empty option, infer its lifetime from the borrow
for the comparison. A later assignment may supply a shorter borrow,
including a [word read in a loop](tests/spec/hosted-inferred-operand/loop.rs).
An explicit [static lifetime](tests/spec/inferred-operand/static-reject.rs)
still applies to every assignment.
This also applies to a tuple of options. In
[`(id, label) == (7, "map")`](tests/spec/hosted-tuple-comparison-literal/main.rs),
infer the integer from `id` and borrow the two strings for the comparison.
The same rule applies when [both integers](tests/spec/hosted-tuple-comparison-nested/main.rs)
are unsuffixed. The comparison cannot extend the lifetime of a string
[returned by the function](tests/spec/hosted-tuple-comparison-escape/main.rs).
A vector of borrowed values
can compare with an array that borrows a temporary. The vector remains
usable after the temporary drops
([`hosted-operator-hooks`](tests/spec/hosted-operator-hooks/main.rs)).
A comparison with string literals
lets both local borrows end before the next mutation.
When comparing [two opaque keys](tests/spec/hosted-opaque-comparison/main.rs)
returned by one function, each key can capture its own input borrow.
Select the hidden implementation of `PartialEq` for both `==` and `!=`
while keeping the public result opaque to the caller.
Honor selected overrides and prove default bodies under their own
assumptions. Keep floating NaN behavior and the canonical comparison
`Ordering` distinct from atomic ordering. Reference and sequence
implementations use the selected element or referent comparison with the
ordinary borrow and lifetime rules.
`Ord::min` returns the first equal input and `Ord::max` returns the second.
`clamp` with invalid bounds aborts. A comparison is the primitive operator
once both operands are the same primitive, even when inference settles the
right operand only from the comparison, so a const fn may use it without the
library's unstable const trait. An explicit `v.lt(&max)` call keeps the
library's policy (`tests/hosted-const-inferred-comparison*.json`).

In a generic function, the [first call to a closure](tests/spec/hosted-generic-add-operands/main.rs)
can supply the operand types of `|a, b| a + b`. Select the operator
using those types and the caller's bounds. For `T: Add<U>`, the
result is `<T as Add<U>>::Output`. The bound says nothing about
`U + T`. An [immediate call in a macro](tests/spec/hosted-generic-add-table/main.rs)
uses the same rules for indexed operands.

An [index passed to a closure](tests/spec/hosted-numeric-input/arrays.rs)
may be an unsuffixed integer. In `|index| stride * index` the known
`usize` stride and the argument's numeric class together can determine
the implementation before the literal defaults to `i32`. Check both
operand orders and the [result of the call](tests/spec/hosted-numeric-input/reverse.rs).
A [user-defined operand](tests/spec/hosted-numeric-input/overload.rs)
can select another implementation. A shift count can have a different
width from the value being shifted. An [explicit `u32` index](tests/spec/hosted-numeric-input/typed-reject.rs)
cannot be inferred as `usize`. Report the incompatible operands of
`stride * index` even when the closure is called by a macro.

In a sort callback, `(key(a), a).cmp(&(key(b), b))` can shorten both
borrows to the comparison. In a nested closure, a later call can supply
an unsuffixed integer that rules out an otherwise possible comparison
with a user type. Resolve that obligation before numeric fallback
([hosted operator examples](tests/spec/hosted-operator-hooks/main.rs)).

A filter predicate returns `bool`, but the operations inside it can
still constrain its inputs. When you [zip a range with a slice](tests/spec/hosted-range-filter/main.rs),
a lookup in a map with `u32` keys can determine the type of `0..`.
Resolve the lookup's bound before applying the integer default. An
explicit `i32` range must still fail.

Provide the canonical `Option`, `Result`, and `ManuallyDrop` identities for the
graded declarations and expressions. Their constructors and fields obey
ordinary visibility and type rules. `ManuallyDrop<T>` preserves the
transparent layout of `T` while suppressing automatic destruction of that
field. Distinguish actual constructors from calls such as
`ManuallyDrop::new` when deciding whether storage can be promoted.

When a [generic record contains a box](tests/spec/hosted-boxed-cleanup/main.rs),
its layout needs only the box pointer. Cleanup also needs the type
inside the box. Follow owned boxes through a recursive enum and run the
leaf destructor once, even when the function reads only a scalar field.

A const function can [match a borrowed enum](tests/spec/hosted-const-box-role/main.rs)
and read a field through a `Box` in one arm. A constant initializer can
select an arm with no box, while a runtime call reads the boxed field.
Support explicit dereferences, nested boxes, const methods on the
pointee and [coercion from `&Box<T>` to `&T`](tests/spec/hosted-const-box-coercion/main.rs).
An explicit `Deref::deref` call and `Box::new` still require const calls. The returned borrow must still fit the input lifetime. Reject
non-const methods and non-const user-defined dereference operations in
every arm.

Support the declared integer `MAX` constants and slice length operations
through the selected type or receiver. A const function can read a slice
length when building an array passed to another const function in a static
initializer. Keep the [borrowed array](tests/spec/hosted-initializer-length/main.rs)
alive for the resulting static. A named constant computed by a library
call such as `"abcd".len()` can also determine the length of an array
field while its enclosing type is being checked.

An [array length](tests/spec/hosted-length-table/main.rs) can depend
on entries copied from a constant table while checking a type declaration.
Check the entry's `Copy` implementation at the read. A [derived generic
wrapper](tests/spec/hosted-length-wrapper/main.rs) can require a second
`Copy` proof for its field. A `Clone` implementation alone cannot justify
copying through an index, through a shared borrow, or from a static.

Mark a derived `Clone::clone` method `#[inline]`. When an item derives
both `Clone` and `Copy` and has no type parameters, its generated clone
can return `*self`. If the library supplies the `trivial_clone` trait,
emit `unsafe impl TrivialClone` for that case, or `const unsafe impl` for
a const derive. This lets the library copy a slice in bulk. Lifetime and
const parameters are fine. A generic wrapper can still need to call a
field's own `clone` even when the field implements `Copy`. The
[slice example](tests/spec/hosted-trivial-clone-derive/main.rs)
counts those calls both directly and inside a wrapper.

`option_env!` gets its result
from the compilation's source provider and constructs the canonical
`Option<&'static str>`. A missing value selects `None`. Disabled or unused
macro input does not request a lookup.

## Borrowing a result

For [a callback that takes a string slice](tests/spec/hosted-borrowed-try/main.rs),
`f(&CString::new(text).map_err(|_| 1u8)?)` first produces a `CString`.
On success, borrow it and coerce the borrow to `&CStr` for the call.
On failure, return the error before calling `f`. Apply the same rule
when the producer returns a `String` and the callback takes `&str`.

## Iteration

Lower a `for` loop through separately selected `IntoIterator::into_iter` and
`Iterator::next` calls. Evaluate the source once. Use the canonical
`Option` variants to select the item or end the loop. Apply the same borrow,
move, and destruction rules as for explicit calls, including break and
normal exhaustion.

In `for mut item in items`, the [binding](tests/spec/iteration/loop-binding/scalar.rs)
can hold a reference to a local created in the current iteration.
The next iteration takes its item from the iterator again. The local
borrow cannot [escape the loop](tests/spec/iteration/loop-binding/escape.rs)
or survive a [write to its referent](tests/spec/iteration/loop-binding/overwrite.rs).
Apply the same rule when [a method on a cloned record](tests/spec/hosted-reassigned-loop-borrow/main.rs)
supplies the new reference.

The iterator can be a family such as `B::Pairs<'a>` with an
[`Item` bound](tests/spec/hosted-family-pairs/main.rs) that fixes the
shape of each pair. Use the proven equality for both the result of
`next` and its pattern. A key whose type is itself associated still
needs ordinary move and drop checks.

An explicit reference cast may use dereference coercion. A
[borrowed map key](tests/spec/hosted-borrowed-key-cast/main.rs)
of type `&Cow<'a, str>` can be cast to `&str` in an iterator callback.
Use the selected `Deref` method and keep the borrow of the key alive
for the resulting view.

A closure mapping [chunks of samples](tests/spec/hosted-chunk-mask/main.rs)
can use a precomputed mask by value on each call. Determine whether the
mask is `Copy` from the associated type's declared bounds and inherited
traits, including when its type was inferred at a trait constructor call.

An [array passed to `Vec::extend`](tests/spec/hosted-extended-references/main.rs)
can contain static references even when the vector already borrows a
local value. The extension preserves the original borrow's lifetime.

A [matched argument](tests/spec/hosted-matched-argument/main.rs)
such as `Some("value")` can determine the result of a generic lookup.
The associated type equality lets the result borrow the receiver
for that call. The literal itself has static storage.

The [template builder](tests/spec/hosted-borrowed-template/main.rs)
borrows two strings through different smart pointers while its
closure writes `Result<_, E>`. The [state builder](tests/spec/hosted-borrowed-state/main.rs)
writes the result's lifetime as `'_`. In both builders check the
borrow against the input lifetime of each call.

Calling `skip` on a [boxed iterator](tests/spec/hosted-iterator-after-dispatch/main.rs)
in one branch leaves the other branch free to select a different
iterator implementation. The result's `Item` binding can determine
the type of `None.into_iter()` in that branch.

A [pending row](tests/spec/hosted-pending-view/main.rs) can be filled by
a callback that receives a fresh mutable view. The element type may
contain a borrowed value. Check each input lifetime at the invocation
and reject an attempt to keep the temporary view for longer.

An [aliased view](tests/spec/hosted-aliased-view/main.rs) can supply
a by-value trait method while its dereference target offers a borrowed
method of the same name. Look up the view's method first, including
when an associated type supplies the view. Without that method, the
borrowed result may not escape the temporary.

A [callback wrapped in `AssertUnwindSafe`](tests/spec/hosted-wrapped-callback/main.rs)
can borrow a local and return a pair of collections. Infer the pair
through `catch_unwind` before resolving a method on either collection.
A mismatched element type in the expected pair must still fail.

A callback can take a [borrowed view](tests/spec/hosted-borrowed-item-view/main.rs)
whose default type argument is an associated item. The elided lifetime
in this `FnOnce` bound belongs to the callback input. Check its
projection with that lifetime and require the correct element type.

A [boxed iterator](tests/spec/hosted-upcast-iterator/main.rs) returned
by a callback and an [iterator in an Arc](tests/spec/hosted-upcast-arc/main.rs)
may drop auto traits with `Item = _` on the destination. Preserve
the source lifetime and the associated type while checking the
remaining bounds.

An `if` can return a [boxed iterator](tests/spec/hosted-branch-iterator/main.rs)
from two different adapters or a [boxed slice](tests/spec/hosted-branch-slice/main.rs)
from two different array lengths. Coerce both branches independently
to the promised result. Check the item type in each branch.

For a [nested iterator callback](tests/spec/hosted-nested-object-result/main.rs),
an elided lifetime on a boxed object may be inferred from the converted
iterator. A callback may return an owned iterator or one borrowing the
input. An iterator borrowing a local that dies on return must fail.
An [immediately called closure](tests/spec/hosted-immediate-object/main.rs)
can infer a generic parameter from `self` before dispatch through
an `Arc<dyn Trait<T>>` field.

A [boxed iterator](tests/spec/hosted-inferred-iterator/main.rs) can
infer its `Item` binding from the concrete iterator in an `as` cast.
Carry the borrow from a callback's input through the boxed result.
When a [mapped array](tests/spec/hosted-array-callback/main.rs)
fills a field, its expected elements constrain the callback result even
if the array length still needs inference. Check that length separately.

A [tuple pattern](tests/spec/hosted-tuple-arity/main.rs) can select an
implementation by its arity. When a call returns `Option<P>` with
`P: Pair<Item = Self::Item>`, the pattern `(a, b)` can determine that
`P` is a pair. Use the selected implementation's associated type to
infer both elements before checking field accesses in a closure or
match arm. The same reasoning applies to `Self: Iterator<Item = P::Item>`.
A pattern with `..` leaves the full arity open.

An earlier argument can fix the associated type of a [callback
parameter](tests/spec/hosted-projected-callback-input/main.rs). If that
type is `Vec<u32>`, borrowing the parameter as a slice inside the
closure leaves the parameter itself a vector. Apply the same rule
when the associated type is an element of a collection.

When [a zipped iterator](tests/spec/hosted-nested-zip-pattern/main.rs)
already fixes the outer pair, the pattern `((a, b), item)` can still
determine the first iterator's item type. Apply the inner tuple's
associated type equality before checking dereferences in the callback.

In [`iter().find(predicate)`](tests/spec/hosted-tuple-predicate/main.rs),
a forwarded predicate can constrain a numeric literal inside a tuple.
Use its declared input before defaulting integers or floats. The call
still has to prove the full predicate, including both reference lifetimes.

When checking an iterator adapter, keep `I: Iterator<Item = Self::Item>`
available if the implementation names its own item as `T`. The two spellings
describe the same requirement when the receiver implements
`Iterator<Item = T>`
([paired iterators](tests/spec/hosted-iterator-equality/main.rs)).
If `Data<T>: IntoIterator<Item = T>`, a callback taking
`(B, <Data<T> as IntoIterator>::Item)` keeps its declared output
type when a [zip adapter](tests/spec/hosted-projected-zip/main.rs)
passes it a `B` and a `T`. Use that output to check the collection's
`FromIterator` bound.
In a fold over a tuple, an explicit callback result such as
`(usize, bool)` also fixes the type of the initial `0` in `(0, false)`.
Use that type when looking up methods on the accumulator in the callback.

When [multiple adapters](tests/spec/hosted-projected-dispatch/main.rs)
map the same source, select each associated item with the full trait
arguments. The same receiver can produce different element and
collection types. Reuse a concrete projection only when its inputs
and result survive candidate probing and no caller obligations are lost.

When [a method forwards its operands](tests/spec/hosted-forwarded-sequence/main.rs),
wait for the operands to determine the type arguments of a nominal
receiver before selecting an implementation for its associated type.
A caller bound on `Self` applies when the receiver becomes `Self`,
even when a more concrete implementation also matches.

The [item of an empty iterator](tests/spec/hosted-static-iterator-item/main.rs)
can be inferred from a parameter bound such as
`impl IntoIterator<Item = &'static u32>`. The same rule applies to
`Option<&'static u32>`. A reference to a local variable cannot
satisfy either requirement.

A [generic accumulator](tests/spec/hosted-family-accumulator/main.rs)
can pass `Vec::new` to one method and a closure to another. When both
methods use the same associated family, retain the vector type so that
`acc.push(item)` can infer its element type. The vector can come from
[a nested call](tests/spec/hosted-nested-family-accumulator/main.rs)
or an array of results of the same family.

When an iterator supplies `Item = A`, a [bound on the item](tests/spec/hosted-projected-copy/main.rs)
such as `I::Item: Copy` lets the body copy and clone values of `A`.
This includes iterators declared as associated types. Keep the bound
local to the body that requires it.

A [parser chain](tests/spec/hosted-opaque-capture/main.rs) can produce its
next parser inside a callback. Its marker field can use an error type
determined by the chain's associated equality.

An [opaque callback](tests/spec/hosted-opaque-borrow/main.rs) can take
a reference for a fresh lifetime on each call. Use its declared
`FnMut(&str) -> bool` signature even when a captured counter still has
an inferred integer type. Check the completed signature, mutable access
to the callback and the type of every argument.

An [optional function pointer](tests/spec/hosted-optional-function/main.rs)
can use a null pointer to represent `None`, including when the pointer
is the sole field of a wrapper. Storing that value requires the width
of the pointer. A call still needs its checked signature and argument
and result layouts.

When [boxing a generic function](tests/spec/hosted-box-callable/main.rs),
use the expected `dyn Fn` signature to infer the function's type arguments.
Check both its own bounds and the object's marker bounds. For example,
`Vec<Score>` satisfies `IntoIterator<Item = Score>` and `Vec<u32>` fails it.

A [borrowed callback](tests/spec/hosted-forwarded-callback/main.rs)
can be called directly and passed to `Iterator::any` in the same program.
The direct call uses the data pointer and virtual method table of the
trait object. The iterator can borrow the callback again, so its call
receives a pointer to that pair. Preserve the receiver type when sharing
call adapters.

Use the same information when a [visitor](tests/spec/hosted-dyn-visitor/main.rs)
is passed by mutable reference. A parameter of type `&mut dyn FnMut(u32)`
can determine the element type of a vector captured by the visitor.
Reject a visitor whose vector requires `u16`.

The [job's result type](tests/spec/hosted-job-result/main.rs) must match
the output of its callback. Check this equality even when the job type
appears in a pointer cast. Use the bounds of the function containing the
cast, regardless of which function is checked next.

In a [chain of iterator adapters](tests/spec/hosted-borrowed-chain/main.rs),
track the lifetimes in the closure signature and captures. The iterator
may return references to table entries while the table is borrowed.
Copying the entries into a vector is valid. Returning the references
as `'static` would let them outlive the table.

When a factory returns [a trait object with an inferred input](tests/spec/hosted-object-method-input/main.rs),
keep that input connected to the object's methods. A call through
`Arc<dyn Process<T>>` can determine `T` from a mutable slice argument
even when the calling module has no import of `Process`. Later calls
must agree on `T` and respect the declared borrow.

A [repeated reader](tests/spec/hosted-repeated-reader/main.rs)
collects lengths into an owned vector, but its error still borrows
the input. When resolving both associated types through the public
bounds, preserve the input lifetime in the error. A shorter input
cannot yield an error that promises a `'static` borrow.

A [nested reader](tests/spec/hosted-nested-reader/main.rs) can learn
its input lifetime after a callback has used its output type. A
lifetime supplied by the caller still belongs to the caller. The
callback cannot turn it into a fresh lifetime or extend it to
`'static`.

A [pair of callbacks](tests/spec/hosted-reader-pair/main.rs) can
return different types. The expected pair can determine the numeric
type of the first callback while the second returns a length. Keep
the two output types separate and check their common input.

The public bound of a [returned reader](tests/spec/hosted-projected-reader-output/main.rs)
can name `F::Output` directly or as the element of `Vec<F::Output>`.
Resolve both with the actual input type, including its borrow.

For [a pair of readers](tests/spec/hosted-reader-choice/main.rs), the
caller can determine their common input and error types through the
pair's implementation. Use the public callable signatures to infer
those types. Both readers must satisfy the full bounds, even when
the implementation only calls the first.

In [a transposed parse](tests/spec/hosted-transposed-parse/main.rs),
`Option<u32>` after `transpose()?` determines the target of
`s.parse()` inside `map`. Resolve that target's `FromStr::Err`
before checking the enclosing conversion. Preserve absence, success
and failure as three distinct outcomes.

A [conversion from a borrowed value](tests/spec/hosted-borrowed-conversion/main.rs)
can use a bound such as `B: for<'a> TryFrom<&'a A, Error = E>`.
Let the operand determine the borrowed input before selecting an
implementation. Use the bound's error type when checking `?`.

In [a local function pointer type](tests/spec/hosted-object-factory-pointer/main.rs),
a return type of `Box<dyn View>` defaults to a static object lifetime.
An explicit `+ '_` uses output lifetime elision and needs a suitable
input borrow.

When [one branch already returns a boxed trait object](tests/spec/hosted-box-branch-result/main.rs),
its type can serve as the result of the entire `if`. The other branch
must support the conversion even when it appears first.

For a [cast inside an `if` branch](tests/spec/hosted-box-branch-cast/main.rs),
the expected type of the whole expression can determine the target of
`as _`. Check each branch against that target, including the required
trait implementation.

An [`as _` cast](tests/spec/hosted-deferred-box-cast/main.rs) can obtain its
target from a later use of the local, even inside `Some`. Apply the
unsizing coercion at the original cast. A boxed array can become a boxed
slice, and a boxed or shared value can become a trait object only if
its concrete type implements the trait.

For [owned tails](tests/spec/hosted-owned-tails/main.rs), infer the
sized input to `Box::new` or `Rc::new` before widening the result.
Follow nested last fields to infer the array element type from a slice
or prove the concrete value implements the expected trait. Keep all
prefix fields at the same offsets. Reject a [different element
type](tests/spec/hosted-owned-tail-elements/main.rs) even if the
surrounding record matches.

In [calls through the closure traits](tests/spec/hosted-closure-calls/main.rs),
an adapter can pass the caller's return place through to the closure.
Forward an owned argument at its last use when the callee may reuse its
storage. Preserve the receiver and any value still needed by another call.

When [erasing a boxed value](tests/spec/hosted-box-markers/main.rs)
to `Box<dyn Any + Send + Sync>`, prove both markers for the concrete
type. Repeated fields of one type share the same obligations, even
when a coercion triggers the search. A raw pointer in a nested field
still prevents the conversion.

A [pinned box](tests/spec/hosted-pinned-box/main.rs) can widen from
`Pin<Box<T>>` to `Pin<Box<dyn Width + Send + Sync>>`. Infer the concrete
`T` from the input to `Box::pin`. Check the coercion through both
wrappers even though the inner box already has a known size. The
same rule permits an array to become a slice inside a pinned box.
Each wrapper must support the conversion and the concrete type must
meet every requested marker bound.

A [worker borrowing a map](tests/spec/hosted-scoped-map/main.rs)
can share `&Mutex<BTreeMap<u8, u64>>` across threads. A previous
`Send` or `Sync` check in another function must leave all field
types available for this check. Reject the same borrow when the
map stores raw pointers.

A [scoped worker](tests/spec/hosted-scoped-tasks/main.rs) can own
each task while borrowing a shared function from outside the scope.
A callback that starts workers may return before a worker finishes.
Check both a named borrow and one inferred from the worker body.
Reject a worker that borrows the callback's local task.

Keep stack use bounded when many branches construct the same large
result. The [record example](tests/spec/hosted-branch-records/main.rs)
returns a tagged 32 KiB array on a thread with a 2 MiB stack.
Its recursive parser constructs smaller records on the same stack.
Each call must keep its own live values while sharing space between
mutually exclusive branches. A copy needs both its input and its
output to remain live.

In a [nested label lookup](tests/spec/hosted-match-label/main.rs),
one match arm uses a captured default and another borrows a local
`String`. The result can keep the reference long enough to copy the
label. Reject an attempt to give both references the static lifetime.

A [name lookup](tests/spec/hosted-match-fallback/main.rs) can
match an optional static name against a name borrowed from a
`String`. Let the result use the shorter borrow, even when a
fallback closure returns a static name. Reject a use that would
require the borrowed name to outlive its owner.

When [collecting mutable references](tests/spec/hosted-row-loans/plain.rs)
from a vector in each row, the vector can be borrowed as a slice.
An iterator yields a fresh row on each visit. Collecting from
[the same row twice](tests/spec/hosted-row-loans/double-reject.rs)
while both sets of references remain live must fail.

A [slice pattern](tests/spec/hosted-joined-choice/full.rs) can inspect
a vector selected by a branch, either the original vector or a child
borrowed through one of its elements. Keep that choice through the
length test. The vector can be replaced after the last use of the fields.
[Clearing it earlier](tests/spec/hosted-joined-choice/conflict-reject.rs)
conflicts with their borrows.

A [vector of borrowed strings](tests/spec/hosted-branch-words/main.rs)
can hold both a function argument and a shorter local borrow.
Check all elements and both arms of an inferred branch against a
common lifetime where the container allows shortening. A borrowed
element must remain valid whenever the vector can still use it.

An [optional opaque iterator](tests/spec/hosted-optional-iterator/main.rs)
has the same representation as the option of its concrete iterator.
When the iterator leaves an invalid bit pattern for `None`, both the
constructor and the consumer must agree on that pattern and on the
position of the `Some` payload.

A [pending list](tests/spec/hosted-pending-children/main.rs) can hold
an input reference and a depth, then receive children from a second
argument. Infer a lifetime that each inserted borrow can satisfy.
The initial pair alone need not determine that lifetime.

In a [parser pair](tests/spec/hosted-opaque-operand/main.rs) the second
operand supplies the output type through its own opaque bound. This
inference also applies when callable types implement the parsing trait.
For a [returned callback](tests/spec/hosted-opaque-call-input/main.rs),
match the argument against the input tuple of its public `Fn` bound.
A shared reference to that callback and adapters that forward its output
preserve the argument's lifetime. A supertrait such as `Fn(I) -> I`
also constrains the output.
When a [parser factory](tests/spec/hosted-opaque-invocation/main.rs)
returns `impl Fn`, invoking it can determine the input type. Use
the result of `and_then` to determine the remaining output and error types.
A [parser held by a closure](tests/spec/hosted-opaque-receiver/main.rs)
can get its error type from the closure's expected `Result`, including
when a method also maps that type through an associated type family.
The [choice adapter](tests/spec/hosted-opaque-choice/main.rs) combines
two opaque callbacks. Infer their error types through `?` and their
shared output through `Option::unwrap_or`. A [tuple of parsers](tests/spec/hosted-tuple-outputs/main.rs)
can combine generic function items and opaque callbacks, with each
mapped result sharing the error type of its enclosing parser.
A [numeric parser](tests/spec/hosted-forwarded-equations/main.rs)
can infer its integer type from the enclosing function's public
`Output` equality. Check that the integer satisfies the producer's
shift, addition and conversion bounds.

A [generic writer](tests/spec/hosted-writer-item/main.rs) can pass
a method to a consumer of filtered fields. The writer's mutable
borrow is fresh for each call. The fields borrow from the input,
so [requiring static fields](tests/spec/hosted-writer-static/main.rs) fails.

A [path visitor](tests/spec/hosted-path-visitor/main.rs) uses
`str::from_utf8(bytes).map(AsRef::as_ref).map_err(...)`.
The visitor's associated result selects `Path` even though the final
callback changes only the error type. Preserve the input borrow on
the path. Requiring a static path from arbitrary bytes must fail.

A [boxed iterator](tests/spec/hosted-step-size/main.rs) can call
`size_hint` on `step_by` before and after its first element. Test
both the lower and upper bounds and the values yielded by the iterator.
The adapter passes each bound to a closure that captures the step.

A [mapped optional string](tests/spec/hosted-mapped-object/main.rs)
can become a boxed `Display` object without cloning the string.
The caller must keep the original string alive for as long as it
uses the object. Reject a [longer object lifetime](tests/spec/hosted-mapped-long/main.rs).

When a [collection of mapped values](tests/spec/hosted-collected-callback/main.rs)
has type `Result<Vec<_>, E>`, its element can itself be an
`Option<T>`. Use the callback's output to determine `T` before looking
up a method on the borrowed value in a `Some` pattern. A later
annotation must agree with the same element type.

An [iterator adapter](tests/spec/hosted-mapped-entry/main.rs)
can require a common error type for both halves of a mapped pair.
When the surrounding call fixes that type, apply it to both
constructors in the callback and verify both requirements.

A [mapping callback](tests/spec/hosted-mapped-opaque-receiver/main.rs)
can convert a byte to a signed integer and preserve the parser's error
type through the mapping implementation.
A [tuple of opaque parsers](tests/spec/hosted-primitive-results/main.rs)
can supply a callback with a byte through a nested optional pair.

A [lock guard](tests/spec/hosted-destructor-field-bounds/main.rs) uses
`PhantomData<&'a mut T>` to require `T: 'a` even though it stores a raw
pointer. Check its destructor against the guard's inferred bounds.

Use a cast in an [optional pointer](tests/spec/hosted-pointer-result/main.rs)
to resolve the pointee before checking `ptr::null()`. An
[`Arc` cast](tests/spec/hosted-arc-object-arguments/main.rs) to a trait
object can determine the type argument of its source. A shortened
[object lifetime](tests/spec/hosted-object-tail/main.rs) can pass through
the unsized tail of `RefCell`. It cannot extend to `'static`.

A closure can capture an `Option` whose element type depends on the
callback implementation that the compiler selects. Use the closure's
known signature to infer the implementation arguments. Keep the bound
lifetime in `F: FnOnce(&A) -> R` local to the call and check the full
requirement once the captures are known
([callback selection](tests/spec/hosted-quantified-callback/main.rs)).
When choosing among [three callback implementations](tests/spec/hosted-callback-inputs/main.rs),
a closure taking no arguments cannot satisfy `FnOnce(&A)`. A closure
taking an arbitrary type parameter by value also cannot promise to
accept `&A` for every lifetime. Use the known input types to rule out
those candidates while the captured element type is still unknown.

A move closure may read an empty `Rc<RefCell<Option<_>>>` before its
creator stores the first element. Preserve a `'static` lifetime in the
stored value when inferring the shared element type. Reject a local
borrow if the closure must satisfy `'static`
([static](tests/spec/hosted-captured-storage/main.rs),
[local](tests/spec/hosted-captured-storage-short/main.rs)).

A [filter predicate](tests/spec/hosted-copied-filter/main.rs) can call a
method that takes a captured value by value on each iteration when
the captured type inherits `Copy` from a supertrait. The closure can
then satisfy the `FnMut` requirement of `filter`.

A [wrapper around a pointer](tests/spec/hosted-captured-pointer/main.rs)
can be `Copy` even when the pointee is an associated type with no
`Copy` bound. A move closure that consumes a copy of this wrapper
on each call can satisfy `Fn`. Removing the wrapper's `Copy`
implementation makes this closure callable only once.

A [method that returns `Result<Mapped<F>, E>`](tests/spec/hosted-mapped-callback/main.rs)
can forward `F` through a `Result::map` closure to a method taking
`F: FnMut(&Row<'_>) -> Result<B, E>`. Infer `B` from the forwarded
callback's signature even when the surrounding return type has already
fixed `F`.

A [double-ended iterator](tests/spec/hosted-forwarded-rfind/main.rs)
can forward a predicate on `&Self::Item` to an inner iterator with
the same item type. Keep the iterator's lifetime separate from the
fresh borrow of each item, even with an explicit outlives bound on
the item type. A [predicate restricted to static borrows](tests/spec/hosted-forwarded-rfind-static/main.rs)
does not satisfy the call.

A [stored iterator adapter](tests/spec/hosted-stored-map/main.rs)
can get the function pointer type for `map(item as _)` from a later
record field. Infer the mapped item from that pointer's result.
A [callable requirement alone](tests/spec/hosted-stored-map-open/main.rs)
leaves the cast target ambiguous.

When [zipping a mutable slice with a borrowed iterator](tests/spec/hosted-borrowed-zip/main.rs),
use the tuple from `Iterator::Item` to check the closure pattern even
if the slice element type is still open. Its first field is a mutable
reference. Passing that field to a shared parameter reborrows it.

Support user-defined iterators, the declared shared and mutable slice and
array cases, and half-open integer ranges. Shared slice iterator cloning
copies cursor state independently of the elements. Every numeric type is
`Copy`, so a `Clone` requirement on a literal whose type is not yet inferred
holds, and a tuple's follows from its elements. Method lookup on such a
receiver selects the implementation and leaves the literal's type to later
inference. A tuple with a non-`Clone` element is still rejected. Mutable
iteration returns disjoint items and preserves the remaining slice. The
item's source lifetime and the short borrow of the iterator receiver remain
distinct. Empty slices and zero-sized elements retain their logical length.
See the
[half-open range example](tests/spec/iteration/integer-ranges/range-exclusive.rs).

For [an option with an inferred element](tests/spec/hosted-callable-lookup/inferred.rs),
consider a blanket trait's `take(self)` only when the receiver can implement
its callable bound. This also applies to the shared reference considered
before the mutable borrow for `Option::take`. A [closure](tests/spec/hosted-callable-lookup/closure.rs)
can still use the blanket method.

An iterator method can share a name with a method from a blanket impl
for `F: FnMut(&mut I) -> Result<O, E>`. Unknown trait inputs alone cannot
make an ordinary collection iterator callable. Keep an impl in the set of
candidates when a callable bound or a matching impl can supply that ability
([hosted adapter example](tests/spec/hosted-source-adapters/main.rs)).

An [iterator borrowing a temporary](tests/spec/hosted-temporary-filter/main.rs)
can feed `filter_map` and `any` in the same expression. The receiver
must remain valid through cleanup of the resulting iterator chain.

In a [stateful mapping adapter](tests/spec/hosted-producer-consumer/map-released.rs),
dropping an opaque callback releases its borrow of the adapter's field.
Moving the adapter while the callback still holds the borrow is an error.
A [mapped window](tests/spec/hosted-producer-consumer/win-output.rs) can
name its item as `F::Output` where a bound gives the same result as `R`.
Use that equality when collecting [pairs](tests/spec/hosted-producer-consumer/index-output.rs)
into a vector. Check the element type and lifetime of each projected item.

A [mapping closure](tests/spec/hosted-collected-fields/move.rs)
can move one field into a captured vector and return a different field
for collection. Keep checking which fields are still initialized after
the move, even when the iterator has already determined the input type.

Apply the source call traits to a
[returned closure](tests/spec/hosted-returned-signatures/open-pass.rs)
whose input includes a named borrow. Keep that lifetime when the
caller supplies the missing type argument in the result.

Resolve the [borrowed output of a parser](tests/spec/hosted-borrowed-adapters/adapter.rs)
inside the returned adapter using the source call traits. Check the
output required at the call even when the adapter discards a value.

A [fold over strings](tests/spec/hosted-reader-inference/simple.rs)
uses the output of `String::new` to select methods on the accumulator.
Use the source call traits to check function pointers and the items
inside a [returned adapter](tests/spec/hosted-reader-inference/nominal.rs).
A [projected borrow](tests/spec/hosted-reader-inference/escape-reject.rs)
cannot outlive its input.

With the source definitions of the call traits, use a
[predicate bound](tests/spec/hosted-predicate-inputs/find.rs) to infer
a method's missing item type. The bound `P: Fn(&T) -> bool` describes
a fresh borrow for each call. Check the full bound after inferring
the type. If the predicate has distinct possible argument tuples, a
single tuple cannot be assumed.

A [reader returned by a function](tests/spec/hosted-predicate-inputs/skip-pair.rs)
may determine a callback's input through its public bounds. Preserve
the borrowed data in the cursor across successive calls. The cursor's
borrow for one call can end before the next one starts.

For a [mapping iterator](tests/spec/hosted-callback-results/output.rs)
with `F: Fn(I::Item) -> R`, the shorthand `F::Output` means the
output of `FnOnce` for the argument tuple `(I::Item,)`. A requirement
such as `Item: Send` must follow from the bounds on that result.

In the [suffix reader](tests/spec/hosted-callback-results/suffix.rs), a
callback creates an opaque parser. A second callback pairs it with a
generic function item and selects the parsed value. The result can
borrow from the input string for as long as the string lives.

If a [reader is a function item](tests/spec/hosted-callback-inputs/borrow.rs),
`take.read(input)?` may return a string slice tied to the text behind
the cursor. The caller can advance the cursor and still use the slice.
Use the input to determine [the reader's associated type](tests/spec/hosted-callback-inputs/projected.rs)
before checking methods on that result. The same input may determine a
[tuple field returned by a mapper](tests/spec/hosted-callback-inputs/tuple.rs).
Reject an attempt to return the field for an unrelated lifetime.

When a [pair of readers](tests/spec/hosted-reader-tail/main.rs) is an
argument to `scan`, use its input to determine the type of the slice
returned through `?`. A predicate passed to `find` can index the slice
and call a method on an element. Keep the input lifetime on the slice.

A [parser with a projected output](tests/spec/hosted-parser-output/main.rs)
can return `impl Parser<I, I::Part>`. Once the caller selects `I`, use the
same associated type in the local tuple, the mapper and its callback
argument. For a borrowed string part, keep the input lifetime even when
the callback discards the part.

In a [pair of parsers](tests/spec/hosted-callable-pair/main.rs), a generic
function item can implement the parser trait through its callable signature.
Infer the item's input and both parsers' common error type before checking a
callback on that error. The bound must still hold for every input lifetime.
In the `wrong_error` case, the second parser returns `()` as its error.
The first parser's error `E` is fixed by the caller, so the method cannot
apply even if the second parser's success type is still unknown.

Check [competing methods](tests/spec/hosted-callable-lookup/competing.rs)
before choosing one. An implementation requiring a callback to return
`Result<T, u8>` cannot use a function returning `Result<u32, u16>`, even
while `T` is unknown. When both methods apply, reject the ambiguous call
and allow the caller to name the intended trait explicitly.

A [transaction callback](tests/spec/hosted-transaction-callback/main.rs)
can call another function that borrows the same mutable context.
An intervening closure that propagates errors with `?` must preserve
the caller's lifetime requirements. The caller restores the context
after success and failure.

Passing `&mut f` to a parameter of type `impl FnMut(&T) -> Result<R, E>`
can determine both `R` and `E` from the caller's bound on `f`. Use those
types when checking [a fallible call inside a closure](tests/spec/hosted-forwarded-try/main.rs).
The reference still has to meet the full callable bound, including any
explicit error type.

A [map callback](tests/spec/hosted-owned-entries/main.rs) can keep
borrowed keys and convert borrowed values to owned data. Its caller
may choose the value lifetime after conversion. Retaining a borrowed
value or returning the key still requires its source to live long enough.

A [membership check](tests/spec/hosted-first-membership/main.rs)
can determine the type of an empty vector captured by a callback.
When `contains(&item)` supplies the element type before the first
`push`, the argument borrow belongs to this call. Check the references
inside stored elements against the lifetime of the vector's uses.

An [iterator over a tree](tests/spec/hosted-iterator-stack/main.rs)
uses a `move` closure to keep a stack of iterators over sibling nodes.
The first push can determine the element type of an empty vector
created outside the closure. The closure owns the stack. The references
in its elements must remain valid for later calls and cannot outlive
the tree. A borrow of a callback-local array cannot escape in this way.

A [mutable cursor](tests/spec/hosted-cursor-child/main.rs) can advance
down a tree by matching a borrowed enum in a vector. This works even
when [two branches](tests/spec/hosted-cursor-branches/main.rs) can
choose the child. Keep the parent inaccessible until the child's last use.

A [visitor stored by reference](tests/spec/hosted-cursor-visitor/main.rs)
can accept a mix of per-call borrows and a value borrowed for the
enclosing lifetime. When checking a method's `FnMut` bound, use the
same lifetime equalities to check its `FnOnce::Output`. Keep the
obligation that the value outlives the visitor's required lifetime.

A [stored closure](tests/spec/hosted-stored-result/main.rs) can acquire
its error type from a later parameter of type
`&mut impl FnMut() -> Result<u32, String>`. Use that output to check
`.into()` and `?` inside the closure, including when the bound has no
lifetime parameters. An explicit incompatible error type still fails.

A [parser closure](tests/spec/hosted-parser-closure/main.rs) can still
be inferring the error type of its `Result` when you select an impl with
a `FnMut(&mut I) -> Result<O, E>` bound. Match the signature with the
impl's inputs, keeping the reference lifetime bound. Check the full bound
when the types are known.

In the [nested parser](tests/spec/hosted-deferred-parser/main.rs), a
method call inside a closure fixes one component of the result before
the closure input is known. Resolve the available method bounds before
choosing the enclosing parser implementation. Keep the remaining
arguments open for the caller.
The caller can then settle the error type needed by `?` in the nested
closure. Revisit the closure's pending bounds before resolving
`Try::Output` and `Try::Residual`. The `residual` case checks this
when a second call depends on the first result.

A [literal parser](tests/spec/hosted-literal-parser/main.rs) uses
a character and a function as a pair of parsers. The implementation
for `char` determines the first result type. Check whether the
character can satisfy the callable bound before considering the
competing blanket implementation.

An [opaque iterator](tests/spec/hosted-pair-conversions/main.rs)
can expose `IntoIterator::Item` while keeping `IntoIter` private.
Type-check the client using the declared bounds. When selecting
executable methods, resolve the iterator's representation from the
hidden implementation, including when an adapter stores that iterator.

In a [fallible search](tests/spec/hosted-fallible-map/main.rs), the
`map` closure uses `?` twice. Propagate both operations' input and
output types before resolving the item received by `try_fold`. The
fold determines the error type of the mapped result. Its short-circuit
expression may skip a later error once a match has been found.

When [collecting groups](tests/spec/hosted-fallible-groups/main.rs),
the outer collection fixes the inner result's container type. Use the
inner iterator's items to infer its error type even if the caller can
convert several kinds of errors. Keep the lifetimes of borrowed inputs
in their own scopes.

A [collection of borrowed words](tests/spec/hosted-borrowed-words/main.rs)
keeps the lifetime of the caller's input. The inner `collect` gets its
result type from the outer collection. Check that each word lives long
enough for that result, even when the closure parameter is inferred.

In a [vector conversion](tests/spec/hosted-array-conversion/main.rs),
`let [word] = words.try_into().ok()?` supplies the array length.
For a `Vec<String>`, infer `word` as an owned `String` before
coercing `&word` to `&str`. A different vector length returns `None`.

In an [array of borrows](tests/spec/hosted-array-deref/main.rs),
a later element may determine the common target. For example, use
`&str` for `[&String::from("a"), "b"]`. Apply each required `Deref`
coercion and check the lifetime of every reference.

A [generic function used as a callback](tests/spec/hosted-inferred-callback-item/main.rs)
can receive its type argument after the caller has opened the signature.
If that argument is a slice borrowed from the caller, keep its lifetime
in the caller's scope. Opening the callback's own binder must preserve it.

A [parser adapter](tests/spec/hosted-opaque-adapter/main.rs) has both
a direct implementation for text and a blanket implementation restricted
to callbacks. Check the call requirement before treating the two as
competing matches. Use the declared result bound to infer the adapter's
input and error types. A [reader](tests/spec/hosted-reader-inputs/main.rs)
also keeps the input lifetime when its result discards the character read.

A [forwarding method](tests/spec/hosted-borrowed-argument/main.rs)
borrows an owned argument and calls another implementation. Match
the receiver at its declared lifetime. Instantiate the quantified
argument lifetime at the call and carry its associated output equality
through the implementation's bounds. For a direct call, use the
declared output to decide which borrows can reach the caller. Keep
the argument's lifetime when the output borrows the argument.

An [iterator](tests/spec/hosted-iterator-order/main.rs) matches a
mutable enum, advances one field and reads another through a reference
inside a callback. Carry the associated type's supertrait bounds into
the callback so that reading a `Copy` field leaves the enum intact.

A [writer](tests/spec/hosted-finish-writer/main.rs) borrows a vector
whose element type is inferred. Calling `finish(self)` in an
`and_then` callback moves the writer into the callback. The vector
becomes available after the call. A second use of the writer must fail.

A [writer for archive members](tests/spec/hosted-archive-members/main.rs)
takes a slice of records containing boxed trait objects. Apply the
[PA17 temporary rule](../pa17/README.md) to the whole array. Its
borrow can end after the write. Reading a borrowed slice from one
of the boxes after the array is dropped must fail.

A [directory lookup](tests/spec/hosted-borrowed-table/main.rs) uses
`find` on an iterator whose items borrow the directory. Keep the
source's lifetime distinct from the borrow of each item passed to
the predicate. A lookup result may outlive the query string, but
it still borrows the directory. In a default method, infer the
predicate parameter from the bound on `Self::Iter<'s>`. Check the
method using that bound before any implementation is chosen.

A [shared callback](tests/spec/hosted-shared-reader/main.rs) can visit
both individual values and nested groups. Use the item type expected
by each `collect` to infer the callback's result. Check the callback's
`?` conversions with the inferred error type.

A [borrowed cursor](tests/spec/hosted-conditional-cursor-projected/main.rs)
can carry an associated error type in `PhantomData`. A manual `Copy`
implementation may require only that the source outlive the view.
Check this bound before treating a second read as valid, even when
the concrete error type is `String`. Compare a [derived implementation](tests/spec/hosted-conditional-cursor-derived/main.rs)
and an implementation that [also requires the reverse lifetime bound](tests/spec/hosted-conditional-cursor-reverse/main.rs).

A [table lookup](tests/spec/hosted-captured-pool/main.rs) passes a
captured pool by value on each predicate call. Use the source bound
at the pool's declared lifetime to check its derived `Copy` implementation.
A conditional implementation may require additional evidence.

A [lookup by format](tests/spec/hosted-captured-projection/main.rs)
passes the format's byte order by value in an iterator predicate.
Use the associated type's supertrait bounds to decide whether each
call can copy the captured value.

A [`Borrow` implementation](tests/spec/hosted-borrowed-object-result/main.rs)
can select between `AsRef` implementations by its return type.
Use the expected reference to determine the object and keep
the lifetime of the receiver borrow.

A [conversion from `&str`](tests/spec/hosted-boxed-text/main.rs)
can build an owned `String` and call `From::from` again. The
second call can produce a `Box` with a `'static` object. Shorten
the object's lifetime when returning that value to the caller.

A [conversion to a boxed object](tests/spec/hosted-boxed-output/main.rs)
can first produce `Box<dyn Describe + Send + Sync>` and then drop
the markers to return `Box<dyn Describe>`. Check each `From`
implementation with the object lifetime required by its own header.

A [record conversion](tests/spec/hosted-mapped-field/main.rs) returns
elements of the associated type `P::Mapped<T>`. Infer `T` from the
callback and use the selected implementation to check the field of
an indexed element, even without a type annotation on the result.

A [labeled group](tests/spec/hosted-labeled-items/main.rs) splits into
an iterator of labeled elements. Use the declared `Iterator::Item`
equality when only the outer `Vec<_>` is known. Each label still carries
the element type selected by the group's `IntoIterator` implementation.
Infer each call independently. An earlier group of bytes must leave
the next group's unsuffixed integers free to become `i32`. Infer the
index type from the available `Index` implementations before defaulting.

The [numbered rows](tests/spec/hosted-numbered-rows/main.rs) use a
range as the second input of `zip`. Carry the field's required type
through the tuple pattern to the range before defaulting integer literals.

A [fixed-size borrow](tests/spec/hosted-fixed-borrow/main.rs) converts
a borrowed slice to a borrowed array inside `Option::and_then`. The
surrounding result can determine the array length and the reference
lifetime after the closure is formed. Keep the borrow tied to the
group that owns the elements. A different length returns an error.

An `if let` or `match` may select a supplied slice or borrow a
[local vector](tests/spec/hosted-borrowed-fallback/main.rs) as a fallback.
If their elements contain shared references, the common view must
respect the lifetime of both element sources.

A [macro-generated match](tests/spec/hosted-qualified-variant-macro/main.rs)
can expand to `Ok(<Ordering>::Less)`. Resolve each unit variant through
its library type or an alias. In a [borrowed option](tests/spec/hosted-qualified-variant-borrow/main.rs),
the argument of `<Option<u8>>::None` still has to match the scrutinee.

In a [single-element conversion](tests/spec/hosted-array-recovery-borrow/main.rs),
the array pattern determines the target of `try_into()`. The fallback
passed to `unwrap_or_else` can panic. Its argument still owns the vector
of borrowed elements on failure. The successful conversion preserves
those borrows and [cannot make them static](tests/spec/hosted-array-recovery-escape/main.rs).

A [prefix parser](tests/spec/hosted-prefix-output/prefix.rs) can
infer a borrowed output from a closure returning `Result<O, E>`.
The caller can use methods on `O` immediately after `?`. Distinguish a
slice borrowed from the original input from a
[borrow of the parser argument](tests/spec/hosted-prefix-output/call-reject.rs)
that lasts only for the call. Check the error type as well.

A [reader callback](tests/spec/hosted-borrowed-reader-inputs/capture.rs)
can use a slice from its environment when reading from a stream over
the same data. A [write](tests/spec/hosted-borrowed-reader-inputs/store.rs)
through the stream must respect the stream's data lifetime.

A [choice of parsers](tests/spec/hosted-mapped-tuple-fields/alt.rs)
can include a function that maps a borrowed slice and a number to
an enum variant. The slice still borrows the original input, including
when the [mapper names its input type](tests/spec/hosted-mapped-tuple-fields/input.rs).

A [fallible parser](tests/spec/hosted-nested-parser-inputs/fallible-result.rs)
can specify the lifetime of its successful result before the caller
determines the error type. Both branches must respect the lifetime
of the input, including when the [generic item comes first](tests/spec/hosted-nested-parser-inputs/fallible-reverse.rs).

A [parser factory](tests/spec/hosted-parser-factories/pass.rs) can
return an adapter that passes a borrowed value through a callback.
The input lifetime applies to the returned value, including when
the caller determines the input type after checking the factory.

A [method on a parser result](tests/spec/hosted-parser-projections/rest.rs)
needs the associated type of the input stream before method lookup.
A [function used as a callback](tests/spec/hosted-parser-projections/clone.rs)
can also need this type before the compiler can infer its own output.
Check the output against the requested collection element.

When a [parser returns a pair](tests/spec/hosted-projected-pairs/map.rs),
the callback can use the parsed record before the next call determines
the stream's slice type. The slice still borrows from the original input.

After an [iterator search](tests/spec/hosted-mapped-references/find.rs),
a cast in `Option::map` can return a reference to the matching record.
Keep the borrow of the collection separate from the record's borrowed fields.

An [optional parser](tests/spec/hosted-parser-callbacks/option.rs)
exposes `Option<T>` in its public bound. Its mapping closure can call
`unwrap_or` before the caller supplies the parser input. Check the
[default value](tests/spec/hosted-parser-callbacks/option-reject.rs)
against the parser's output type.

A [parser function](tests/spec/hosted-borrowed-dispatch/string.rs) can
accept a borrow of a string through a generic method. Use the function's
input type to coerce `&String` to `&str`, including when an associated
type in the result depends on that same input.

When a [generic loop](tests/spec/hosted-mapped-loans/push.rs) receives
an iterator made with `map(String::from)`, the mapper's input borrow
belongs to the caller. Each push can borrow the destination vector
again. Check the loop's loans in the generic body, even for an
[unused function](tests/spec/hosted-mapped-loans/unused.rs). A
[reference used after the push](tests/spec/hosted-mapped-loans/conflict.rs)
still conflicts with the mutation.

For an [opaque iterator](tests/spec/hosted-copied-items-array/main.rs)
of references, check `copied().collect()` with the iterator's published
`Item` equality. Keep the element type open for a
[later annotation](tests/spec/hosted-copied-items-later/main.rs).
An iterator still borrows its input until the final read, even when
the [collected elements](tests/spec/hosted-copied-items-scope/main.rs)
are independent copies.

A [collected tuple](tests/spec/hosted-iterator-fields-collect/main.rs)
can contain both an inferred integer and a slice. Preserve the slice
type when a later `push` supplies an empty array reference. When
[`chain` takes a constant array](tests/spec/hosted-iterator-fields-chain/main.rs),
a local borrow can determine how long both iterators' items live.

A [`for` loop](tests/spec/hosted-iterator-fields-cursor/main.rs) over
`impl Iterator<Item = T>` can use the blanket `IntoIterator`
implementation even if `T` depends on an unsuffixed number. Use the
iterator's public contract once the captured arguments settle. An
[item containing a borrowed slice](tests/spec/hosted-iterator-fields-cursor-rows/main.rs)
must preserve the borrow of its source.

In `map_or(&[], Vec::as_slice)`, the [empty default](tests/spec/hosted-slice-default-item/main.rs)
coerces to the slice type of the result. A [closure](tests/spec/hosted-slice-default-closure/main.rs)
can also supply the slice after another callback selects a record.
When the [elements](tests/spec/hosted-slice-default-pair/main.rs) are
references, check the lifetime of the slice and each element separately.

A [mapping function](tests/spec/hosted-mapped-flatten-item/main.rs)
may return an option containing its borrowed input. After `flatten()`,
the item still borrows from the original slice. Check the same lifetime
when the callback is a [function pointer](tests/spec/hosted-mapped-flatten-pointer/main.rs)
or the mapping is [cloned](tests/spec/hosted-mapped-flatten-cloned/main.rs)
before iteration. The item cannot be [returned as static](tests/spec/hosted-mapped-flatten-longer/main.rs)
unless the slice lives that long. With [two zipped slices](tests/spec/hosted-mapped-flatten-paired/main.rs),
the callback can return the [second element](tests/spec/hosted-mapped-flatten-second/main.rs).
Its borrow belongs to that slice.

An array such as `[Some(first), second]` can combine two independently
borrowed arguments before [flattening the options](tests/spec/hosted-borrowed-option-array-flatten/main.rs).
The array can hold both borrows for the duration of the iteration
without making the arguments share a declared lifetime. A
[static element type](tests/spec/hosted-borrowed-option-array-longer/main.rs)
still requires a static borrow.

In a [map of borrowed records](tests/spec/hosted-inferred-entry-tree/main.rs),
`entry(key).and_modify(|slot| *slot = None).or_insert(Some(value))`
uses the insertion to infer the value type. A reference in that value
may outlive the borrow used to modify its slot. Check the reference
against the map's use even when a [filter](tests/spec/hosted-inferred-entry-filter/main.rs)
supplies the value.

A [retention predicate](tests/spec/hosted-retained-reference-set/main.rs)
can insert copied string references into a captured set. Preserve the
lifetime of the copied element. A borrow of the callback argument itself
cannot escape the predicate.

A closure can return a [mapped iterator](tests/spec/hosted-nested-map-chain/main.rs)
whose `move` callback captures an outer parameter. Infer the parameter
from calls before proving the callback implements `FnMut`. An
[iterator chain](tests/spec/hosted-nested-map-group/main.rs) can also
supply the element type of a collection returned by that callback.

In a [fallible map](tests/spec/hosted-projected-error-collect/main.rs),
a conversion callback returns `Result<Item, _>`. Its caller can infer
the error from `collect::<Result<Vec<_>, _>>()?`. A projection such as
`<D as Input<'a>>::Error` keeps the caller's `'a` when the compiler
checks the callback. A [different error](tests/spec/hosted-projected-error-conversion/main.rs)
needs the corresponding `From` implementation for `?`.

A visitor can [extend a captured vector](tests/spec/hosted-visitor-storage-collection/main.rs)
with references from the visited page. Check the iterator's associated
`Item` against the lifetime needed by the vector. An [opaque iterator](tests/spec/hosted-visitor-storage-opaque/main.rs)
can yield borrowed text. A [cloning iterator](tests/spec/hosted-visitor-storage-cloned/main.rs)
can borrow a local collection and yield owned strings.

When a [menu iterator](tests/spec/hosted-borrowing-collection-literal/main.rs)
chains borrowed names with a mapped literal, the implicit callback result
can use the menu's lifetime. A written `-> &'static str` fixes the output
of the mapping callback. Likewise, borrowed menu entries cannot supply
a static item.

A [nested iterator](tests/spec/hosted-nested-cell-map/main.rs)
can return another adapter whose callback borrows an input element.
Keep that borrow tied to the source collection while inferring the
callback's result. A cloned vector local to the callback cannot
supply those elements after the callback returns.

When [an iterator yields arrays of references](tests/spec/hosted-array-group-pattern/main.rs),
a fixed pattern such as `[left, right]` can determine the array length.
Preserve the lifetime of each element while inferring the length.
Reject a pattern that disagrees with an explicit length.

In a [`flat_map` callback](tests/spec/hosted-borrowing-collection/main.rs),
one match arm returns `Vec::new()` while another calls `collect()`.
Use the empty arm to infer the collection type. Then use the iterator's
item type to check where the borrowed elements come from. They may
borrow from the input but cannot outlive a local collection.

When a program [collects two segments](tests/spec/hosted-cloned-segments/main.rs)
of one vector, the destination types can determine the source element
type. Follow the item type through both `cloned().take(n)` and
`copied().skip(n)`. The borrow of the source can be known before the
element type. Reject a later annotation that conflicts with it.

For [chained copies](tests/spec/hosted-chain-copied/main.rs), each
`copied` adapter infers a referent and the lifetime of its borrow.
Each `chain` requires the two item types to agree. Reuse a proof within
that branch, including its lifetime constraints. The same rules apply
to [mixed adapters](tests/spec/hosted-chain-adapters/main.rs) that
combine an opaque iterator with `filter_map` and `flat_map`.

A [closure that checks a path](tests/spec/hosted-pattern-slice-step/main.rs)
may match a captured slice with `let ... else`, inspect an enum field,
and bind the remaining slice in one pattern. It can also [append a
computed value](tests/spec/hosted-pattern-slice-fallible/main.rs) to
a separately captured vector. Borrowed elements remain tied to the
lifetime of the input slice.

In [`Option::map_or_else`](tests/spec/hosted-optional-fallback/main.rs),
the fallback may borrow a field of one argument and the mapper may
return a borrow of another. Infer a common result lifetime. Once the
borrow's last use has passed, the original option may be replaced.
An assignment before that use still conflicts with the loan.

When iterating over [optional enum variants](tests/spec/hosted-flatten-variants/main.rs),
the loop body can supply their type arguments through `push`. Retain
that connection across `flatten`, including when the vector comes from a
[map entry](tests/spec/hosted-flatten-entry/main.rs).

A [series of maps](tests/spec/hosted-map-series/main.rs) alternates
closures and function items. Each adapter's item type depends on the
previous iterator. Reuse completed projections within the same proof
when the inputs and result are settled and no lifetime constraints
need to be replayed. Check the final item against the consumer's bound.

When [chaining iterators](tests/spec/hosted-chain-flatten/main.rs),
use the first iterator's `u16` item type for unsuffixed integers in
`flag.then_some([0, 1]).into_iter().flatten()`. The same inference
works in a `for` loop and a [sum](tests/spec/hosted-chain-sum/main.rs).
An explicit `u32` still conflicts.

A [flattened iterator](tests/spec/hosted-flat-map-item/main.rs) can yield
a tuple of a copied rule and a borrowed item. Infer the whole tuple from
`IntoIterator<Item = T>` before checking a callback that destructures `T`.
The borrowed item still depends on its source.

When a mapper returns `Ok(Request { ... })`, infer the element type
of `collect::<Result<Vec<_>, _>>()?` early enough to
[sort and deduplicate by a field](tests/spec/hosted-collected-fields/main.rs).
Reject unknown fields and incompatible error types.

A [fallible iterator](tests/spec/hosted-collected-error/main.rs) can
give its callback an error type through `collect`. When that happens,
retry the callback's pending `?` conversions with the new type.
An explicitly different error type still needs a conversion.

A closure can call a method on a [field reached through
`Deref`](tests/spec/hosted-rc-method/main.rs). Track the borrow of the
captured receiver across the field access and each automatic dereference.
The result can be read during the call chain. It cannot become a static
reference to the field.

A [borrowed fallback](tests/spec/hosted-captured-fallback/main.rs)
can capture an empty vector by shared reference. When a callback
uses the fallback, its expected input can determine the vector's
element type, including a lifetime on a callable object. Keep the
vector in its owner's lifetime scope.

For a [borrowed receiver](tests/spec/hosted-deref-negation/main.rs),
a bound such as `&'a A: Neg<Output = A>` can also determine the lifetime
of a reborrow used in `(&**self).neg()`. Resolve the associated output
under the caller's bound. Reject a call that would need a static borrow
of an input supplied for a shorter lifetime.

For [method calls through a pointer](tests/spec/hosted-receiver-inference/main.rs),
determine the final dereference target when looking up the method.
For example, `value.clone()` on `Rc<_>` needs a known target even though
`Rc` itself implements `Clone`. A later annotation can still supply the
type for `Rc::clone(&value)`. Follow the selected `Deref::Target` of
a user-defined pointer. A known target such as `[T]` can contain an
inferred element type, and a numeric literal can await its final width.

Resolve the result of an [inferred range index](tests/spec/hosted-range-receiver/main.rs)
before checking the next method call. In a closure, the range in
`values.get(start..)` can determine that the borrowed result is a slice
even if the call that supplies the closure's input comes later. Check
the index type against the selected implementation.

When an argument defaults to an [associated element type](tests/spec/hosted-open-deref/main.rs),
a method call can determine the element through `Deref::Target`. Use
the unique target to look up the method, then check the receiver and
its trait bounds with the inferred element type. An exclusive borrow
still needs `DerefMut`.

In a [match on a borrowed option](tests/spec/hosted-match-deref/main.rs),
`Some(name) => name` can produce `&Arc<str>` while `None => "none"` gives
`&str`. Choose a common target and coerce each arm to it. For a mutable
target, require `DerefMut` and keep the resulting loan active through the
last use.

A [struct update](tests/spec/hosted-inherited-copy/main.rs) reads each
inherited field. Determine whether that field implements `Copy` with
the same bounds as an explicit read. A pointer like `NonNull<T::Output>`
can be copied from a shared reference even if its target lacks `Copy`.
An owned box must stay in its borrowed owner.

For mutable iteration, check the receiver update, element read and drop
order on a small array and on a non-`Copy` element. For a remaining symbol
difference, `rg.intrinsic.NAME.tN` uses the zero-based order of first demand
for distinct emitted helpers in the unit, across intrinsic names. Repeated
uses share that number. Unrelated interned types cannot change it. Definitions
carry `[binding=internal]` and every use must agree. The grader compares the
complete spelling.

## Run the tests

Use PA11's `rustgm --emit-lowir` interface. Run the PA26 test target from
the repository root.

```sh
make -C pa26 test
```

The manifest declares file-input cases and their expected diagnostics and
LowIR. Use the [PA11 backend procedure](../pa11/README.md#run-the-tests-and-an-executable)
for cases with runtime assertions. Include source order, receiver
adjustment, and early loop exits in additional examples.

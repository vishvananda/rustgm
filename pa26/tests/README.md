# PA26 fixture development

A [borrowed callback](spec/hosted-forwarded-callback/main.rs)
can be called directly and passed to `Iterator::any` in the same program.
The direct call uses the data pointer and virtual method table of the
trait object. The iterator can borrow the callback again, so its call
receives a pointer to that pair. Preserve the receiver type when sharing
call adapters.

The [item of an empty iterator](spec/hosted-static-iterator-item/main.rs)
can be inferred from a parameter bound such as
`impl IntoIterator<Item = &'static u32>`. The same rule applies to
`Option<&'static u32>`. A reference to a local variable cannot
satisfy either requirement.

The [operator inputs](spec/hosted-deferred-operands/main.rs) include a
borrowed number, a shift count, a user-defined multiplier, and a string
concatenation. The [coercion cases](spec/hosted-coercion-joins/main.rs)
exercise both exit paths and read through converted references.

A [worker borrowing a map](spec/hosted-scoped-map/main.rs)
can share `&Mutex<BTreeMap<u8, u64>>` across threads. A previous
`Send` or `Sync` check in another function must leave all field
types available for this check. Reject the same borrow when the
map stores raw pointers.

When a program [collects two segments](spec/hosted-cloned-segments/main.rs)
of one vector, the destination types can determine the source element
type. Follow the item type through both `cloned().take(n)` and
`copied().skip(n)`. The borrow of the source can be known before the
element type. Reject a later annotation that conflicts with it.

When a [collection of mapped values](spec/hosted-collected-callback/main.rs)
has type `Result<Vec<_>, E>`, its element can itself be an
`Option<T>`. Use the callback's output to determine `T` before looking
up a method on the borrowed value in a `Some` pattern. A later
annotation must agree with the same element type.

In [a transposed parse](spec/hosted-transposed-parse/main.rs),
`Option<u32>` after `transpose()?` determines the target of
`s.parse()` inside `map`. Resolve that target's `FromStr::Err`
before checking the enclosing conversion. Preserve absence, success
and failure as three distinct outcomes.

A [nested reader](spec/hosted-nested-reader/main.rs) can learn
its input lifetime after a callback has used its output type. A
lifetime supplied by the caller still belongs to the caller. The
callback cannot turn it into a fresh lifetime or extend it to
`'static`.

A [pair of callbacks](spec/hosted-reader-pair/main.rs) can
return different types. The expected pair can determine the numeric
type of the first callback while the second returns a length. Keep
the two output types separate and check their common input.

A [repeated reader](spec/hosted-repeated-reader/main.rs)
collects lengths into an owned vector, but its error still borrows
the input. When resolving both associated types through the public
bounds, preserve the input lifetime in the error. A shorter input
cannot yield an error that promises a `'static` borrow.

The public bound of a [returned reader](spec/hosted-projected-reader-output/main.rs)
can name `F::Output` directly or as the element of `Vec<F::Output>`.
Resolve both with the actual input type, including its borrow.

For [a pair of readers](spec/hosted-reader-choice/main.rs), the
caller can determine their common input and error types through the
pair's implementation. Use the public callable signatures to infer
those types. Both readers must satisfy the full bounds, even when
the implementation only calls the first.

An earlier argument can fix the associated type of a [callback
parameter](spec/hosted-projected-callback-input/main.rs). If that
type is `Vec<u32>`, borrowing the parameter as a slice inside the
closure leaves the parameter itself a vector. Apply the same rule
when the associated type is an element of a collection.

In `for mut item in items`, the [binding](spec/iteration/loop-binding/scalar.rs)
can hold a reference to a local created in the current iteration.
The next iteration takes its item from the iterator again. The local
borrow cannot [escape the loop](spec/iteration/loop-binding/escape.rs)
or survive a [write to its referent](spec/iteration/loop-binding/overwrite.rs).
Apply the same rule when [a method on a cloned record](spec/hosted-reassigned-loop-borrow/main.rs)
supplies the new reference.

When [a zipped iterator](spec/hosted-nested-zip-pattern/main.rs)
already fixes the outer pair, the pattern `((a, b), item)` can still
determine the first iterator's item type. Apply the inner tuple's
associated type equality before checking dereferences in the callback.

A [conversion from a borrowed value](spec/hosted-borrowed-conversion/main.rs)
can use a bound such as `B: for<'a> TryFrom<&'a A, Error = E>`.
Let the operand determine the borrowed input before selecting an
implementation. Use the bound's error type when checking `?`.

In [a local function pointer type](spec/hosted-object-factory-pointer/main.rs),
a return type of `Box<dyn View>` defaults to a static object lifetime.
An explicit `+ '_` uses output lifetime elision and needs a suitable
input borrow.

A [nested iterator](spec/hosted-nested-cell-map/main.rs)
can return another adapter whose callback borrows an input element.
Keep that borrow tied to the source collection while inferring the
callback's result. A cloned vector local to the callback cannot
supply those elements after the callback returns.

When [an iterator yields arrays of references](spec/hosted-array-group-pattern/main.rs),
a fixed pattern such as `[left, right]` can determine the array length.
Preserve the lifetime of each element while inferring the length.
Reject a pattern that disagrees with an explicit length.

When [one branch already returns a boxed trait object](spec/hosted-box-branch-result/main.rs),
its type can serve as the result of the entire `if`. The other branch
must support the conversion even when it appears first.

When a factory returns [a trait object with an inferred input](spec/hosted-object-method-input/main.rs),
keep that input connected to the object's methods. A call through
`Arc<dyn Process<T>>` can determine `T` from a mutable slice argument
even when the calling module has no import of `Process`. Later calls
must agree on `T` and respect the declared borrow.

For a [cast inside an `if` branch](spec/hosted-box-branch-cast/main.rs),
the expected type of the whole expression can determine the target of
`as _`. Check each branch against that target, including the required
trait implementation.

An [`as _` cast](spec/hosted-deferred-box-cast/main.rs) can obtain its
target from a later use of the local, even inside `Some`. Apply the
unsizing coercion at the original cast. A boxed array can become a boxed
slice, and a boxed or shared value can become a trait object only if
its concrete type implements the trait.

A [tuple pattern](spec/hosted-tuple-arity/main.rs) can select an
implementation by its arity. When a call returns `Option<P>` with
`P: Pair<Item = Self::Item>`, the pattern `(a, b)` can determine that
`P` is a pair. Use the selected implementation's associated type to
infer both elements before checking field accesses in a closure or
match arm. The same reasoning applies to `Self: Iterator<Item = P::Item>`.
A pattern with `..` leaves the full arity open.

The [operator kernel](units/operator-kernel.json),
[iteration kernel](units/iteration-kernel.json),
[format and derive](units/format-derive.json) and
[operator hooks](units/hook-closure.json) units publish the text cases and
their reference files. The [operator](../../docs/pa26-operator-kernel-release.md)
and [iteration](../../docs/pa26-iteration-kernel-release.md) release records
describe the original cases. The draft tables below still feed the
maintainer suites.

PA26 is closed at its finite contract: `manifest.json` is exactly the union of
the released unit manifests, written by
`python3 scripts/finite_contracts.py compose pa26` and never by hand. It has no
reference receipt of its own; the released units own every sidecar.

`spec/borrowed-keys/` checks direct slice keys, array-to-slice coercion,
priority of an exact implementation and incompatible element types.
`spec/inferred-operand/` covers an initially empty enum that is
compared with a string literal before receiving a borrowed value.
`hosted-inferred-operand-*.json` also checks loop bodies, ordering,
iterator input and a method returning a borrowed word.
`hosted-tuple-comparison-*.json` checks equality and order with borrowed
strings and unsuffixed numeric fields. The controls change the field type,
require a longer lifetime, introduce an invariant field or mutate a string
before the last use of its borrow.
`hosted-opaque-comparison.json` checks equality and inequality of
opaque keys from separate borrows, including a tuple that stores
a borrowed generic input.
`hosted-numeric-input-*.json` checks immediate and named closures
whose calls supply numeric operands. It includes a user overload,
a floating-point argument, two shift counts and an invalid integer width.

The `hosted-generic-add-*` programs check addition inside untyped
closures whose calls supply operand types. They cover different left
and right types, indexed arrays, nested calls and ordinary integers.
Reversing the operands, omitting the bound or omitting the output
equality must fail.

`hosted-operator-hooks.json` also checks a `String` key borrowed from
an iterator, a tuple sort and an inferred integer inside `find_map`.
`hosted-range-filter.json` infers the integer in an unbounded range through
a nested filter. The `wrong_index` variant fixes the wrong integer type.
`hosted-projected-dispatch.json` maps through two implementations of
the same trait for one table. Distinct trait arguments select distinct
item and collection types. The `wrong_item` variant exchanges the two.
`hosted-projected-zip.json` collects a mapped zip whose callback input
is spelled as the item of a generic collection.
`hosted-forwarded-sequence.json` preserves the caller's associated
type through a method that forwards both a sequence and a callback.
`hosted-borrowed-negation*.json` checks the associated output of a freshly
borrowed generic field and rejects a bound requiring a longer borrow.
`hosted-family-accumulator.json` checks a vector built by a generic
function item and extended by a closure through the same associated family.
`hosted-opaque-capture.json` uses the first parser's error type to
determine the type of a `PhantomData` field in the next parser.
`hosted-temporary-filter.json` checks destruction of an iterator
returned by an opaque method on a temporary view.

`hosted-collected-fields-*.json` checks a mapping closure that moves a
vector out of each row. The rejection reads the moved field again.

`hosted-returned-signatures-*.json` checks the PA24 factory cases with
the source call traits. The negative cases require an unrelated lifetime
or a static result.

`hosted-borrowed-adapters-*.json` repeats the PA24 borrowed adapter
cases with the source call traits.

`hosted-reader-inference-*.json` covers pointer signatures, reader
factories, borrowed outputs and accumulator methods with the source
definitions of the call traits.
`hosted-producer-consumer-*.json` checks the borrows of an opaque
callback up to its explicit or implicit drop, borrowed slices, window
lengths and the fields of pairs collected into a vector.
`hosted-opaque-borrow.json` calls an opaque wrapper on two separately
borrowed strings. The negative configurations require mutable access,
a string argument and a callback that accepts any input lifetime.

`hosted-boxed-cleanup.json` counts the drops of a leaf reached through
the boxed field of a generic record. Reading only the record's status
code must still drop the leaf once.
`hosted-box-callable.json` boxes an associated function and a free
function with generic iterator inputs. The `wrong_item` configuration
requires a callback whose input violates the iterator item equality.

The [optional function pointers](hosted-optional-function.json) appear
in one-field wrappers with Rust and C calling conventions. Check absent
values for unused inputs and outputs, then call a present reader. The
`wrong_result` configuration rejects an incompatible reader.

`hosted-box-markers.json` erases a twenty-level value and checks
its concrete identity. `hosted-box-markers-raw.json` changes the leaf
to a raw pointer, which fails the required marker bounds.

The [pinned box](hosted-pinned-box.json) checks a virtual call on
a generic result and the length and contents of a pinned slice.
The [marker case](hosted-pinned-box-marker.json) changes the payload
to one containing a raw pointer. It implements the principal trait
but fails the required `Send` bound.

`hosted-scoped-tasks.json` starts two scoped threads through a reusable
callback. The `explicit` configuration names the shared borrow before
moving it into the thread. The `borrow_task` configuration tries to
lend a task that the callback drops before the thread has to finish.

`hosted-branch-records.json` chooses among 24 arms on a thread with
a 2 MiB stack. It checks the tag and payload at the first, middle and
last selected arms and checks the error case. It also parses through
96 recursive calls and validates bytes written at different depths
while the frames return.

`hosted-match-label.json` chooses a label inside a nested callback.
It checks a captured default, a present or missing local name, and
an unmatched key. The `-escape` case claims a static borrow.

`hosted-match-fallback.json` joins a static name with an optional
borrow via `as_deref` and `or_else`. The `escape` configuration tries
to keep the borrowed name for the static lifetime.

`hosted-branch-words.json` joins two vectors of borrowed strings
with the local borrow in each branch position. Its escape configuration
tries to keep both elements for the static lifetime.

`hosted-optional-iterator.json` returns a one-element iterator or
`None` with an opaque iterator type. The consumer checks the borrowed
key, the sum of the values and the absent case.

`hosted-pending-children.json` visits a root and two children from
different sources. The push configuration starts with an empty vector.
The escape configuration requires every element to live for the static
lifetime.

`hosted-opaque-operand.json` checks a parser pair with an opaque
second argument and a blanket implementation for callbacks.
`hosted-opaque-invocation.json` invokes a parser that returns a
`Result` and checks the parsed value in an `and_then` closure.
`hosted-opaque-receiver.json` infers an opaque receiver's error
type from a method result in a closure.
`hosted-opaque-choice.json` checks a parser choice behind an optional
output, including a blanket implementation for `FnMut`.
`hosted-tuple-outputs.json` infers a common error type through
nested tuple parsers and mapped outputs.
`hosted-forwarded-equations.json` checks a forwarded opaque numeric
parser whose public output determines the arithmetic type.
`hosted-writer-item.json` sends filtered fields to a generic writer
through a method item. `hosted-writer-static.json` rejects the same
call with a method that requires static field contents.
`hosted-path-visitor.json` checks a borrowed path and an invalid
UTF-8 error. Its `-wrong` companion promises a static borrow of the
caller's bytes.

`hosted-step-size.json` checks the size bounds of two stepped iterators
before consuming them, after one element and after exhaustion.

`hosted-mapped-object.json` formats a boxed reference obtained by
mapping an optional string. `hosted-mapped-long.json` requests a
`'static` object from the same local borrow and must fail.
`hosted-mapped-entry.json` checks both sides of a mapped pair
when the caller fixes the common error type through a projection.
`hosted-mapped-opaque-receiver.json` checks that a parser can change
its output type while forwarding its error type.
`hosted-primitive-results.json` checks an inferred byte in a nested
parser result passed to a callback.
`hosted-destructor-field-bounds.json` checks a reference inside
`PhantomData` in a generic guard that implements `Drop`.
`hosted-pointer-result.json` combines an inferred raw-pointer cast in
`Option::map` with `ptr::null()`. `hosted-arc-object-arguments.json` checks
inference through an `Arc` cast. `hosted-object-tail.json` and
`hosted-object-tail-escape.json` check shortening and attempted extension
of a trait-object lifetime through a `RefCell` tail.
`hosted-callback-inputs.json` selects callbacks accepting no arguments,
a generic value or a reference. The first two infer a shared slot's
element type through the call.
`hosted-owned-entries.json` preserves keys and wraps owned numbers with
`Cow::Owned`. The `escape` and `escape_key` configurations try to extend
the lifetime of a borrowed value or key.
`hosted-first-membership.json` deduplicates a callback's borrowed
arguments by searching a captured vector before inserting a pair.
The `escape` and `wrong_item` configurations demand a static borrow
and attempt to insert a mismatched element, respectively.
`hosted-cursor-child.json` and `hosted-cursor-branches.json` follow
mutable children inside vectors. The `-read` and `-borrow` cases reject
a second access to the parent while a child is borrowed.

`hosted-iterator-stack.json` visits a leaf and an empty sibling via
`from_fn`. The `hosted-stored-view` cases move an empty vector into a
closure. Each invocation infers an iterator over borrowed elements.
The rejected cases try to retain a callback argument, return a reference
to a local array or claim a static result.

`hosted-cursor-visitor.json` calls a borrowed visitor with a mix of
bound and enclosing lifetimes. The `short_input` and `wrong_output`
configurations break the captured lifetime and the result separately.
`hosted-stored-result.json` infers the error conversion of a named
closure when it is passed by mutable reference. The `wrong_error`
configuration fixes the error to an incompatible byte.
`hosted-transaction-callback.json` checks a nested mutable callback whose
result uses `?`. The outer closure must restore its context on either path.
`hosted-forwarded-try.json` passes a borrowed generic callback by value,
checks both paths of `?` and then reuses the callback. Its paired rejection
requires an incompatible error type in the callee's signature.
`hosted-copied-filter.json` calls a by-value method on a captured
generic graph that inherits `Copy`.
`hosted-mapped-callback.json` forwards a quantified callback through
`Result::map` when only the callback's output type needs inference.
`hosted-forwarded-rfind*.json` checks a predicate forwarded by a
borrowed iterator and rejects one restricted to static borrows.
`hosted-stored-map*.json` checks an inferred function pointer cast in
a stored adapter with and without a field supplying the target type.
`hosted-borrowed-zip.json` passes a mutable slice item to a shared
parameter inside a closure over a zipped pair.
`hosted-predicate-inputs-*.json` covers the source call traits, a
shared predicate stored in a consumer and opaque readers used through
the same cursor. It also checks a mismatched output, incompatible
requirements on the predicate and a borrow that would escape.

`hosted-callback-results-*.json` checks an iterator's `F::Output`
and a parser pair. The negative cases omit `Send` and require a
borrowed suffix to live for `'static`.

`hosted-callback-inputs-*.json` exercises a borrowed result from a
function item, a method on a projected slice and tuple fields inferred
through a mapper. The escape cases ask for a longer lifetime than the
input supplies.
`hosted-parser-output*.json` checks a borrowed part produced by an opaque
parser. The direct call reads the string slice, the mapped call discards it
and the rejection tries to keep it for the static lifetime.
`hosted-callable-pair.json` executes both results of a parser pair whose
second component is a generic function item. `hosted-callable-pair-wrong-error.json`
requires rejection when the second component returns a different error type.

[Competing callback bounds](spec/hosted-callable-lookup/competing.rs)
leave one method for the wide error type. The narrow error type supports
both traits. Run once with the qualified call, then pass `--cfg ambiguous`
to check that the unqualified call fails.

`hosted-borrowed-try.json` checks success and early return for a callback
that borrows a temporary C string or UTF-8 string after `?`.
`hosted-parser-closure.json` checks a parser closure whose two branches
infer their common error type from the call. The `wrong_error` variant
fixes the error type to `bool`, incompatible with the generic caller.
`hosted-deferred-parser.json` uses the result of a method inside a nested
closure to select the parser implementation for a pair. Both parsers
must advance the cursor once. In the `residual` case, the first
parser uses `?` and reads the cursor a second time on success. The
caller determines the common error type.
`hosted-literal-parser.json` uses a character parser beside a function
item. The resulting pair must consume both elements and produce the
value selected by the caller.
`hosted-pair-conversions.json` collects pairs of shared strings from
an opaque `IntoIterator` via `map`. Each key and value has a conversion
target inferred from the collection.
`hosted-fallible-map.json` checks a fallible map consumed directly by a
fold. It covers a missing input both before and after a match. The
`wrong` control requires the extracted `u32` to be a `u16` without a
conversion and must fail.
`hosted-fallible-groups.json` converts a borrowed group through a captured
lookup. An extra `From` implementation prevents the outer `?` from choosing
the error type by itself.
`hosted-borrowed-words.json` collects borrowed strings into sets and
checks the intersection. Its `-wrong` case tries to keep the words
for `'static` regardless of the input lifetime.

`hosted-array-conversion.json` converts vectors of owned strings to
arrays, then borrows each binding as `&str`. It checks exact lengths
and failed conversions. The `-wrong` case requests a byte slice.

`hosted-array-deref.json` joins a borrowed string with a literal,
a vector with a slice and a user-defined wrapper with its target.
The `wrong` case mixes references to incompatible integer types.
The `wrong-slice` case tries to borrow a vector of integers as a slice
of string references.

`hosted-inferred-callback-item.json` reads a slice with a generic
function and rejects an attempt to require a static input.
`hosted-opaque-adapter.json` checks a parser's inferred input and rejects
a wrong result. `hosted-reader-inputs.json` checks inference through
an opaque reader and rejects the wrong error type.
`hosted-reader-tail.json` searches labels with `find` using a slice
returned by a pair of readers. The `escape` case requires the borrowed
slice to live for `'static`.

`hosted-borrowed-argument.json` passes a local argument by reference.
The higher-ranked bound permits a short borrow. The `wrong` control
requires the local to live for the entire receiver lifetime. A
direct call with `Output = T` returns an owned value. The `escape`
case changes that equality to `Output = &'b u8` and tries to
return a reference to the argument.

`hosted-family-pairs.json` visits a borrowed table with a `for` loop and
then explicit `next` calls. The table's iterator family promises a pair
containing an associated key and a borrowed string. Its `-wrong` case
tries to unpack three elements.

`hosted-borrowed-key-cast.json` explicitly casts a borrowed `Cow` key
to `&str` while mapping an iterator. Its `-escape` case requires the
borrowed result to be static.

`hosted-chunk-mask.json` uses an inferred mask twice while collecting
groups of samples. Its `-noncopy` case removes the inherited `Copy`
guarantee and keeps the same concrete mask.

`hosted-extended-references.json` extends a vector of references
first with chained iterators and then with an array. The `-escape`
case tries to extract a static reference to the original input.

`hosted-matched-argument.json` extracts an optional string from an
owned argument and uses a literal pattern to test its value. The
`-escape` case asks for a static reference to the local string.

`hosted-borrowed-template.json` constructs a view of an `Arc<str>` and
a `Box<str>` with a captured configuration. `hosted-borrowed-state.json`
returns a state borrowing the input beside an owned string. Their
`-escape` cases try to borrow from local storage instead.

`hosted-iterator-after-dispatch.json` runs both arms of a choice
between a `skip` adapter over a trait object and an empty iterator
over `None`. The `-wrong` case gives `None` a different element type.

`hosted-wrapped-callback.json` extracts two vectors from the result
of `catch_unwind`. The `-wrong` case annotates one vector with an
incompatible element type.

`hosted-borrowed-item-view.json` updates a local slot through the
callback's view. The `-wrong` case annotates the callback with a
different slot type.

`hosted-upcast-iterator.json` drops auto traits when calling a
generic function with a boxed iterator. The `-escape` variant
requires a static borrow. `hosted-upcast-arc.json` repeats the
conversion through `Arc`. Its `-marker` case tries to add `Send`.

`hosted-branch-iterator.json` chooses between a lazy iterator and a
`take` adapter, and `hosted-branch-slice.json` uses different array
lengths. Each `-wrong` case changes the item type in just one branch.

`hosted-nested-object-result.json` returns both owned and borrowing
iterators from `flat_map` callbacks. Its `-escape` case borrows a local.
`hosted-immediate-object.json` invokes a closure with a partially
written receiver type and dispatches through a field. Its `-wrong`
case requires a conflicting type argument.

`hosted-inferred-iterator.json` casts a borrowed iterator to
`Box<dyn Iterator<Item = _> + Send + Sync>` inside a callback.
Its `-wrong` case changes the yielded element.
`hosted-array-callback.json` infers both the type of a pair and the
array length through two `map` calls. Its `-wrong` case supplies an
array of the wrong length.

`hosted-tuple-predicate.json` forwards a predicate on a double reference
to a tuple. The integer and float fields take their types from that
predicate. Its `-wrong` case gives the integer a conflicting explicit type.

`hosted-iterator-order.json` reads the byte order twice through a
borrowed enum. Removing the `Copy` supertrait makes the same generic
body attempt a move through a reference.

`hosted-finish-writer.json` passes a writer by value to a
one-shot callback and checks the bytes it flushed. The `wrong` case
tries to reuse the moved writer.

`hosted-archive-members.json` passes a temporary array of boxed byte
sources to a writer and checks its output. The `-wrong` case holds a
slice of those bytes past the end of the statement.

`hosted-borrowed-table.json` compares names in a `find` predicate
both in a trait's default method and in its implementation. The
associated iterator declaration supplies the item type in the
default method. The `-wrong` and `-default-escape` cases try to keep
the two results' borrows of a local directory for `'static`.

`hosted-shared-reader.json` borrows one closure in several iterators.
Its `-wrong` case returns an error without the required conversion.

`hosted-conditional-cursor-*.json` checks two reads of a borrowed cursor
with a marker for a generic or associated error type. Compare an
explicit lifetime bound with an implied bound, then add an extra
`Copy` or outlives requirement that the caller cannot establish.

`hosted-captured-pool.json` visits two entries using the same captured
pool. Its `-wrong` case restricts copying to sources with an extra trait.

`hosted-captured-pointer.json` calls a by-value method twice on a
pointer wrapper whose pointee is an associated type. The `-noncopy`
case removes the wrapper's derive.
`hosted-captured-projection.json` copies a format's associated type
in a predicate. Its `-wrong` case removes the `Copy` supertrait while
keeping the same concrete format.

`hosted-borrowed-object-result.json` obtains a reference through
`Borrow`, selects `AsRef` by its result and calls an object method.
`hosted-const-box-*.json` exercises a borrowed box inside a const
function. The constant and runtime calls select different arms.
The `nonconst`, `borrow` and `wrapper` cases check non-const calls,
escaping borrows and a non-const user-defined dereference.
The `coercion` and `trait` fixtures distinguish an implicit box
dereference from an explicit trait call. The `temporary` case borrows
a direct enum variant. The `create` case rejects `Box::new` in const code.
`hosted-boxed-text.json` converts a borrowed string into a boxed
object by way of an owned string and checks its text.
`hosted-boxed-output.json` selects two `From` implementations with
different marker sets, then calls the stored object's method.
`hosted-mapped-field.json` converts a record and checks the first
element's string key. Its `-wrong` case asks for a field missing from
the converted type.

`hosted-labeled-items.json` collects a method's opaque iterator with
both explicit and inferred integer types. Its `-wrong` case expects a string
reference from a label containing an integer.

`hosted-numbered-rows.json` infers a range's item type from a
record field. Its `-wrong` case supplies an incompatible signed range.

`hosted-fixed-borrow.json` checks a borrowed slice converted inside
`and_then` to an array reference of the requested length. The `-escape`
case attempts to return that reference for `'static`.

`hosted-borrowed-fallback*.json` selects between a slice and a
borrowed vector with independent element lifetimes, in either order.
The `escape` case attempts to keep a fallback element too long.
`hosted-qualified-variant-*.json` matches an imported enum through a type
fragment and a borrowed option through an explicit argument. Controls
use a missing name or an incompatible option type. The scalar controls
compare `<u8>::MIN` on a value with `&<u8>::MIN` on a reference.
`hosted-array-recovery-*.json` uses an array pattern to determine a
conversion result. The fallback receives the original vector, which can
contain shared or mutable references. The controls try to extend a
reference to static storage or write the wrong element type.
`hosted-callable-lookup-*.json` checks eligibility for a blanket method
on a function, a closure and an enum with an inferred element. The
`Copy` and `Clone` cases have a competing method that really does apply.

`hosted-prefix-output-*.json` checks a reader whose output is
inferred through `Result` and used by method, field or index lookup.
The controls vary the callback, lifetime, element and error type.

`hosted-borrowed-reader-inputs-*.json` checks inference behind a
borrowed closure input. The caller must satisfy lifetime constraints
on captured slices. Include a higher-ranked reader as a control.

`hosted-mapped-tuple-fields-*.json` checks the lifetime of a
tuple field returned through a mapping closure and parser alternatives.
The rejections cover lifetime extension, field type and field index.

`hosted-nested-parser-inputs-*.json` checks a nested parser that
determines the input of its caller. The fallible cases exercise both
branches of a parser with an inferred or explicit error type.

`hosted-parser-factories-*.json` checks borrowed callback arguments in
a returned adapter, including a tuple, nested calls and a captured offset.
The negative cases check escape, callback lifetime and result constraints.

`hosted-parser-projections-*.json` checks a projected result used for
slice methods and the element type of a collection built through a callback.

`hosted-projected-pairs-*.json` checks parser results with a projected
field, including both tuple orders and a borrowed slice. If the parser
lacks a required bound, reject the call to `map` during method lookup.

`hosted-mapped-references-*.json` checks a reference cast after
`find` or `first` and rejects a borrow that escapes the collection.

`hosted-parser-callbacks-*.json` checks how the standard call traits
propagate a parser's borrowed result or an `Option` into a closure.

`hosted-borrowed-dispatch-*.json` exercises inferred parser inputs
with source call traits, string dereferencing, slice coercion and
lifetime checks on borrowed results.

`hosted-row-loans-*.json` collects mutable references across rows
and recursive enum variants. The rejections mutate a borrowed row
or borrow it a second time.

`hosted-joined-choice-*.json` follows mutable references selected
from a vector or its child through pattern tests. The executable
checks both branches and the rejection mutates a borrowed vector.

`hosted-mapped-loans-*.json` tests loops over a mapped iterator
borrowed from the caller or moved into the loop. It varies the
caller's own borrows and checks a real conflict with and without a call.

`hosted-copied-items-*.json` collects references and owned elements
from an opaque iterator. It checks later numeric constraints, a borrowed
receiver and the lifetime of the source. The controls request a copy
of an owned string, a different item type or an expired source.
`hosted-iterator-fields-*.json` checks collection followed by insertion,
chaining local and static strings, and looping over opaque iterators
whose item type depends on an unsuffixed literal. The controls change an
input field, a result field or the required lifetime.
`hosted-slice-default-*.json` chooses an empty slice or a borrow from
a record or map. Compare a closure with a function item and an explicit
type argument. Controls change the element type or lengthen a borrow.
`hosted-mapped-flatten-*.json` follows a borrow through a mapping
function and two iterator adapters. Compare the item, pointer and
closure versions, a cloned iterator, a collected result and an invalid
static return. The mapped value can be an option, array, result or slice.
For two zipped inputs, check which borrow the callback returns.
`hosted-borrowed-option-array-*.json` checks an inferred array beginning
with `Some(first)` and a second independent borrow. Compare consuming
and shared iteration, nested options, a vector and a static annotation.
`hosted-inferred-entry-*.json` covers a duplicate key in a map of
borrowed records. A callback can clear the earlier record before a
later method in the chain supplies the type. Check a filtered iterator,
a hash map, a split chain and two invalid lifetimes.
`hosted-retained-reference-*.json` covers a captured ordered set and
a hash set. The failures try to retain a temporary, a call-local borrow
or an input with insufficient lifetime.
`hosted-nested-map-*.json` checks a captured input inferred by a later
call and an empty set whose element comes from a chained iterator. The
controls reject moving a string out of a reusable callback and passing
inconsistent arguments.
`hosted-projected-error-*.json` checks a mapped callback whose error
type comes from a caller's lifetime-parameterized trait. Exercise both
returning the collection directly and using `?`, including a missing
conversion and an unsupported bound on the error type.
`hosted-visitor-storage-*.json` checks borrowed entries from vectors,
arrays, mapped and opaque iterators. The lifetime controls reject
temporary entries and an escaping input to a higher-ranked callback.
Copied and cloned entries can outlive the visitor's temporary iterator.
`hosted-borrowing-collection*.json` checks an inferred collection of
`&String` or `&str` in a callback and rejects borrowed text from local
storage or a claim that input text is static. The `literal` cases add
a fixed label to a borrowed iterator and check both lifetime constraints.
`hosted-map-series.json` runs twelve consecutive maps with a mix of
function items and closures that borrow the step size, then repeats a
function item alone to check a closed projection. The `-wrong`
case changes the last item to `u16` before a consumer requires `u32`.

`hosted-chain-*.json` counts items from repeated iterator pairs and
mixed adapters. It rejects a final item with a different integer type
and a static lifetime on a borrowed item.
`hosted-pattern-slice-*.json` covers an enum field and a rest binding
inside a closure, an early error before a vector update, and a rejected
attempt to return a borrowed index as a static reference.
`hosted-optional-fallback*.json` covers borrowed results from
`map_or_else`, including a tuple containing an owned vector and
a borrowed field. Replacing the option before using the reference
or returning a borrow beyond one of the inputs fails.
`hosted-flatten-variants.json` and `hosted-flatten-entry.json` infer
arguments of enum variants from their destination vector. Both
`-wrong` cases supply a conflicting explicit argument.
`hosted-chain-flatten.json`, `hosted-chain-set.json` and
`hosted-chain-sum.json` infer a flattened array's element type from the
first iterator in a chain. `hosted-chain-mismatch.json` rejects a
different explicit element type.
`hosted-flat-map-item.json` and `hosted-flat-map-move.json` pass tuples
from nested iterators to a callback. The rejection cases check tuple
fields, element types and the lifetime of the iterated slice.
`hosted-collected-fields.json` sorts and deduplicates records after a
fallible collection. `hosted-collected-member.json` rejects an unknown
field and `hosted-collected-mismatch.json` checks error conversion.
`hosted-collected-error.json` infers an error type parameter through
`collect` and exercises success and failure. The `wrong_error` variant
requires a conversion the caller cannot provide.
`hosted-rc-method.json` reads an element through an overloaded field
projection and `Rc<Vec<_>>` inside an `and_then` callback. The
`hosted-rc-method-escape.json` variant tries to retain a static borrow.
`hosted-captured-fallback.json` passes a borrowed empty collection to
`unwrap_or` after mapping a function pointer over an option. The
inner closure infers the collection's callable element type.
`hosted-pending-view.json` passes a view with a projected default to
the standard `FnOnce` trait. It fills a row with a borrowed value.
The `-escape` control asks for a static borrow of the destination.

`hosted-aliased-view.json` checks a by-value trait method that returns
a borrow from the input view. The `-missing` case removes the impl.
A method found after dereferencing borrows the temporary instead.

`hosted-deref-negation.json` calls `neg` on a borrowed target
after automatic dereference. The shared input's lifetime permits that
call. The `-escape` case replaces the input bound with a static one.

[`hosted-receiver-inference.json`](spec/hosted-receiver-inference/main.rs)
keeps a direct `Rc::clone` call, a numeric target and an open vector
element. The rejection cases require method lookup before the
target is known for a box, nested shared and raw pointers, a borrowed
element and a user-defined pointer whose second parameter is its target.

[`hosted-range-receiver.json`](spec/hosted-range-receiver/main.rs)
uses the output of a range index as the receiver of another slice call.
Two closure calls check that the selected windows start at different offsets.

`hosted-open-deref.json` obtains a mutable view through a receiver
with an inferred element type. The call that consumes the view supplies
the type. The controls require compatible elements and permission to
dereference the receiver mutably.

`hosted-match-deref.json` checks a string default and a three-arm
mutable reference match. The `wrong_target` case requires rejection of
a wrapper with an incompatible dereference target.

[`hosted-callback-copy.json`](spec/hosted-callback-copy/main.rs) checks
a visitor that copies an entry twice using the method's outlives bound.
The `-missing` control duplicates an entry without proving the bound.

The `hosted-length-*` cases build array types from constants that
read an enum table, a generic wrapper, a shared borrow or a static.
Each `no_copy` variant removes one required implementation and checks
that the read fails.

`hosted-inherited-copy.json` and its `owned` variant compare a pointer and
a box inherited from a borrowed record through struct update syntax.

`operator-outcomes.json` declares the draft operator and
shared-index outcomes before reference generation; it is not an executed course
manifest. Its inputs belong to the `spec/operators` family. The maintainer
`language_operators` integration test independently qualifies these outcomes with
the pinned rustc, checks full typed lowering, and runs native controls with both
rustc and the external CPPGM LowIR backend.

The controls distinguish different RHS and result types, generic bounds, aliases,
spelling-only lookalikes, method conformance, moved operands, shared-index writes
and receiver loans during index argument evaluation. Native programs additionally
check operand evaluation order and actual selected method execution.

Text sidecars exist only for released component cases. Whole-PA release requires the remaining PA26 families,
reviewed complete outcomes and references, the cumulative source/native suites,
and the assignment activation reviewed by the integrator.

`library-type-outcomes.json` declares the separate `spec/library-types` family.
The maintainer `library_nominals` test qualifies enum construction and matching,
aliases and namespace shadowing, private fields, conditional Copy and destructor
lifetime obligations. Native controls execute both enum variants and compare
nested `ManuallyDrop` cleanup suppression with ordinary field destruction.
These draft declarations do not activate PA26 or publish text references.

`environment-outcomes.json` declares `spec/environment` controls for option_env's
canonical Option result, macro aliases/shadowing, prelude controls, eager argument
validation, const initializers and rejected syntax contexts. Provider snapshot
and error checks are in `option_environment`; its ignored native test compares
present, absent, shadowed and constant payload programs with pinned rustc and
the external CPPGM backend. These declarations remain draft fixtures.

`dot-method-outcomes.json` declares `spec/dot-methods` controls. The
`language_operators::methods` tests independently qualify source outcomes,
exercise full typed lowering and compare accepted native programs with rustc.
The separate scaling invariant checks cached visibility work and receiver probes.
These tests do not constitute an activated course manifest or text references.

`comparison-outcomes.json` declares the canonical equality family in
`spec/comparison`. The comparison module of `language_operators` independently
qualifies all 52 outcomes and executes 31 accepted controls through both pinned
compilers. Its CPPGM-dependent native test is explicitly ignored by default.
Reference forwarding and derive execution are Rust-valid implementation
boundaries, not language rejection controls. See `docs/pa26-comparisons.md`.

`ordering-outcomes.json` declares 42 `spec/ordering` outcomes for canonical
PartialOrd/Ord, including 28 implemented native programs and one Rust-valid
Ord-helper boundary. `language_operators::ordering` independently qualifies the
source matrix; its explicitly ignored CPPGM native test executes 27 controls.
The no-prelude program also has retained standalone native qualification.
See `docs/pa26-ordering.md` for contracts, evidence and remaining scope.

`ord-helper-outcomes.json` declares 28 `spec/ord-helpers` outcomes: 21 native
programs (three checked failures) and seven rejections. The extrema module of
`language_operators` qualifies the source matrix and its explicitly ignored
native test compares execution with Rust and the external CPPGM backend.
The unchanged earlier `ordering/ord-helpers.rs` control is now accepted/native.
See `docs/pa26-ord-helpers.md`; Ordering's own trait implementations remain pending.


`ordering-impl-outcomes.json` declares the canonical `spec/ordering-impls`
family: 21 implemented positive programs, seven language rejections and two
Rust-valid reference/array boundaries. The ranks module of language_operators
qualifies all 30 source outcomes; its explicitly ignored native test compares
20 selected programs with Rust and CPPGM. The no-prelude program also has
standalone direct-backend qualification. Exact schema/instance and compact
representation controls live beside the existing primitive factory invariants.


`shared-iteration-outcomes.json` declares 26 `spec/iteration/shared-collections`
outcomes: 18 accepted native programs and eight language rejections. The
shared_iterators module of language_operators qualifies the unchanged sources;
its explicitly ignored backend test compares execution with pinned Rust. These
include empty/ZST and non-Copy elements, source/item lifetimes, qualified/reified
lookup, one-time formation and ordinary Drop observers. The Clone-bound case
does not invoke clone; executable clone has its own later checkpoint.
See `docs/pa26-shared-iteration.md`.

`mutable-iteration-outcomes.json` declares 27 `spec/iteration/mutable-collections`
outcomes: 19 native positives and eight language rejections. The
mutable_collections module of language_operators independently qualifies the
unchanged sources and explicitly ignores its backend-dependent native test.
Controls include successive live items, non-Copy Drop elements, independent
source/receiver lifetimes, generic extents, shorter slice metadata, one-time
formation and lookup precedence. Owned collections and range iteration remain
required; see `docs/pa26-mutable-iteration.md`.

`spec/place-session/contract.json` registers the typed body-session reduction for
stale indexing call offsets across function and constant resets, using the active
shared-index fixture. Current-body mutable refinement retains its existing tests.

The [slice cloning program](spec/hosted-trivial-clone-derive/main.rs)
exercises `slice::to_vec`, `Vec::clone` and `clone_from_slice` on structs,
enums, packed records and generic wrappers. The [hosted fixture](hosted-trivial-clone-derive.json)
also covers a non-`Copy` owner. Its control type derives `Copy` and implements
`Clone` by hand. It counts calls both on the values and inside wrappers.

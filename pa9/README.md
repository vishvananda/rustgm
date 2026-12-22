# RustGM Programming Assignment 9 — Types and inference

Build on [PA8](../pa8/README.md) to elaborate types and infer the types of
scalar expressions and bodies. Use Rust 1.98.0, edition 2024, on Linux x86-64.

## Required implementation

Consume PA8's expanded, resolved syntax and publish canonical types and body
facts. Parse no source again. Use resolved declaration identities, decoded PA2
literals, compact type/term IDs, shared child lists and per-body constraint
storage. Intern typed structures; printed type names are never semantic keys.
Separate unification from coercion. Detect cyclic aliases and occurs-check
failures, and diagnose exhausted work budgets without recursion or panics.

The initial semantic profile covers nongeneric aliases, scalar functions,
constant/static annotations and initializer types. Canonical shapes include
unit/never, all primitive types, tuples, arrays/slices, references, raw pointers,
function-pointer signatures and distinct function items. Structural shapes can
exist without being usable: unused aliases are not eagerly rejected for
well-formedness obligations that Rust demands only at a use. Actual function
parameters/results and local bindings must be sized; a function-pointer type
can describe an unsized argument/result without itself being unsized.

Elaborate signature lifetime binders and elision using resolved lifetime
identities. Preserve binder depth, alpha-equivalence and function-item identity.
Elision considers the lifetimes written within each input parameter; it does
not discover hidden candidates by expanding aliases or traversing nested
function-pointer binders. Output-only function lifetime parameters, lifetime
bounds and generic aliases belong to later lifetime/generic contracts.

Body values in this assignment are numbers, booleans, characters, bytes, unit,
function items and function pointers. Type simple identifier/wildcard locals,
parenthesized and attributed expressions, plain blocks, `if`, `loop`, `while`,
labeled blocks, `break`, `continue`, return, known function calls, assignments,
scalar unary/binary operators and casts. Record control targets and selected
assignment places. Numeric shifts may have different integer operand types;
ordinary scalar arithmetic does not implicitly widen numeric types. Compound
assignments select the corresponding built-in operator. Iterator loops,
nontrivial patterns, aggregate values, methods and closures retain their later
owners even though their grammar was already parsed in PA4/PA5.

A [recursive statement macro](tests/spec/expansion/recursive-statements.rs)
can generate a long sequence of assignments. Check each one in order
and retain its operator, even when the macro invokes itself on the
remaining tokens. An [empty final expansion](tests/spec/expansion/empty-tail.rs)
contributes no value. Keep the statements that preceded it.
The last expression left by configuration and expansion supplies the
block's value if it has no semicolon. Compare [nested expansions](tests/spec/expansion/spliced-tail.rs)
with a [terminated invocation](tests/spec/expansion/spliced-semicolon.rs).

Definite control transfer is separate from contextual value type. For example,
`fn f()->! { if loop {} {}; }` has a diverging statement and no tail value;
removing the semicolon leaves an explicit unit-valued `if` tail and is rejected.
Control-flow propagation respects short-circuit operators and each loop or
labeled block's own breaks. This transient analysis does not enlarge retained
node facts or replace the expression types consumed by later phases.

Local annotations may contain `_`; item signatures may not. Concrete local
annotations share declaration elaboration, while incomplete shapes become
inference constraints. General, integer and floating variables are distinct.
Apply i32/f64 numeric defaults only after constraints. An unconstrained general
variable is an error, except for edition-2024 fallback at never-coercion sites.

Coercions include never-to-expected-type and function-item reification at an
expected function-pointer type. Compatible different function items can join
in `if` expressions. Propagate expected types through local initializers,
blocks, branches, returns, assignments and call arguments; in particular,
function-item loop results may require an explicit function-pointer expectation.
Numeric conversions require `as`; boolean/character casts follow Rust's
restricted conversion set. Explicit function-item-to-function-pointer casts
check the signature. Other pointer casts and unsafe operations arrive later.

Materialize scalar literal bits using the inferred target type. The course
profile uses the default rejection of out-of-range integer/float literals.
Grouped negative signed-minimum literals are valid; retain their unary-literal
exception for later overflow lowering. Round floating literals directly to
their selected IEEE width. Uses of `f16` and `f128` require their source
feature or an actual macro allowance for the literal. Preserve selected
operations, call signatures,
coercion targets, directed region requirements and initializer identities as typed facts
for later phases.

## Phase boundaries

This view checks types, not complete Rust program validity. PA14 owns definite
initialization and binding write permissions; PA15/PA16 own lifetime contracts
and borrow/region proofs; PA25 owns constant-expression validity; PA27 owns
unsafe access. Retain the facts those phases need and leave their obligations pending.
The `boundary/` fixtures show programs that can pass this type inspection
and later receive a diagnostic in the phase that owns the check.

Directed region coercions and genuine equality obligations are retained with
the body identity. A coercion must not equate unrelated signature lifetimes. Reference borrowing,
dereferencing, coercion variance and lifetime-polymorphic calls require later
contracts. Text literals and aggregate expressions require their later value
and layout semantics. Foreign/async signatures, generic types, associated
methods and general lint-attribute interpretation are outside this profile.
PA11 adds runtime arithmetic checks. PA25 checks constant expressions,
including whether an initializer may call a particular function.

## Command-line interface

```text
rustgm --emit-types [--cfg OPTION]... [--crate-name NAME] [--edition=2024] [-o OUTPUT] [SOURCE|-]
```

Use the PA8 pipeline for file loading, configuration, expansion, hygiene,
includes, and name resolution. A successful run exits 0 with empty standard
error. On a source error, exit 1 with empty standard output and PA8's
`ERROR: file FILE: OFFSET: MESSAGE` diagnostic, including expansion
locations where applicable. With `-o`, the compiler opens the destination
before compilation.

## Text vocabulary

The version line is `typed-crate 1`. Records are LF-terminated with decimal
IDs and no trailing spaces. Canonical types precede definition, function,
initializer, pending-region and node records. Type IDs reflect deterministic
canonical construction; definition and source-node IDs are PA8 identities.
Definitions are ordered by ID; node facts by file ID, then node ID. Per-node
scalar, operation and adjustment records immediately follow their node record.
Unused type slots on syntax nodes are omitted. Shared canonical types have one
record; equivalent spelling does not create another type.

The first type records are `type 0 never`, `type 1 tuple []`, then primitives
in this order: bool, char, str, i8, i16, i32, i64, i128, isize, u8, u16, u32,
u64, u128, usize, f32, f64, f16, f128. Use `type ID primitive NAME` for
these types. The records below describe subsequent types.

```text
type ID tuple [CHILD,...]
type ID array element=TYPE length=COUNT
type ID slice element=TYPE
type ID pointer mutable=BOOL pointee=TYPE
type ID reference mutable=BOOL region=REGION referent=TYPE
type ID function binders=COUNT parameters=[TYPE,...] result=TYPE unsafe=BOOL
type ID function-item def=DEFINITION signature=TYPE
```

A region is `static`, `bound:DEPTH:INDEX`, or `region:ID`. Type lists contain
commas without spaces. Definition names use the common deterministic byte
quoting: printable ASCII, escaped quote/backslash/newline/CR/tab and lowercase
`\xNN` for other bytes. The remaining forms are:

```text
def ID type=TYPE name="NAME" [source=FILE:NODE]
function def=ID source=FILE:NODE signature=TYPE body=FILE:NODE
initializer KIND def=ID type=TYPE source=FILE:NODE value=FILE:NODE
region-equal body=FILE:NODE left=REGION right=REGION
region-var region:N body=FILE:NODE source=FILE:NODE origin=ORIGIN pending
region-coercion body=FILE:NODE source=FILE:NODE actual=TYPE expected=TYPE kind=KIND pending
region-outlives body=FILE:NODE source=FILE:NODE longer=REGION shorter=REGION pending
node FILE:NODE type=TYPE span=START:END [binding=DEFINITION] [control=FILE:NODE]
scalar FILE:NODE KIND VALUE
operation FILE:NODE DETAILS
adjustment FILE:NODE KIND target=TYPE
eof types=N definitions=N nodes=N functions=N initializers=N
```

Pending region variables are numbered from one within their body's numbering
unit. A function or initializer shares a unit with nested bodies in the same
inference graph. Compare a pending region ID within its unit, which is
identified through the `body` on its record. The same number in unrelated
units names distinct regions. Origins are
`annotation`, `inference`, `item-argument`, `call-argument`, `universal-alias`,
`expression-borrow`, `pattern-borrow` or `pattern-input`. Coercion kinds are
`never`, `function-pointer`, `array-to-slice`, `reborrow` and `same-shape`.
These are obligations, not successful lifetime proofs; PA15 checks them.

Bracketed optional fields above omit their brackets in actual output.
Initializer kinds are `const`, `static`, `static-mut`. Scalar forms are
`integer bits=0xHEX` (32 lowercase hex digits, zero-extended target bits),
`f16/f32/f64/f128 bits=0xHEX` (4/8/16/32 lowercase hex digits at the
selected width), `bool true|false`, or `char U+HEX` (6 uppercase digits).
Unary signs remain operations.

Operations are `unary NAME operand=TYPE literal=BOOL`,
`binary OP left=TYPE right=TYPE`, `cast KIND source=TYPE target=TYPE`,
`call signature=TYPE`, or
`assign def=ID operator=OP left=TYPE right=TYPE`. Unary names are `negate` and
`not`. Binary OP uses PA4's typed punctuation name (`Plus`, `ShiftLeft`,
`EqualEqual`, etc.); assignment uses the underlying operator or `=` for plain
assignment. Cast kinds are `IntegerToInteger`, `IntegerToFloat`,
`FloatToInteger`, `FloatToFloat`, `BoolToInteger`, `CharToInteger`, `U8ToChar`,
and `FunctionPointer`. Adjustment kinds are `never`, `function-pointer` and
`equality`. An `equality` adjustment records the destination type when equality
depends on pending region obligations; it does not prove those obligations.

As a numbering check, duplicate a function that introduces a pending borrow.
The two region variables can both print as `region:1`. Resolve their uses
within the owning body even if your internal identifiers are global.

## Run the tests

Run the PA9 test target from the repository root.

```sh
make -C pa9 test
```

[The manifest](tests/manifest.json) covers scalar inference, constraints,
aliases, control flow, lifetime elision, and phase boundaries. It includes an
occurs-check case that constrains a function-pointer parameter to contain
its own type. Keep canonical types and operation facts available to PA10
and PA11 so they can build bodies and LowIR without repeating this work.

# PA18 fixture ownership

The [array assignments](spec/arguments/array-pattern/assignment.rs)
include an inferred generic result and a nested destination. The
[negative control](spec/arguments/array-pattern/assignment-length.rs)
supplies the wrong number of elements.

[Guard storage](spec/demand/guard-storage.rs) calls a short ordinary
function after a generic match with many arms. The first guard fails,
the next matching arm supplies 17, and the pending destructor checks it.

The manifest declares the complete source, exit status, rustc classification and
native outcome before oracle generation. These are original RustGM fixtures
promoted from maintainer tests or authored for the public generic contract.
`maintainer_origin` records that provenance. No upstream diagnostic or IR is
used as a RustGM oracle.

Of the 590 cases, 365 accept and 225 reject. Accepted cases include 352
executed programs, six code-generation-only cases,
four pattern inspections and three library object checks.
The former method, associated-item and opaque boundaries belong to their later
owning assignments; PA21 accepts the migrated opaque-return source.
Growing generic demand requires rustc object generation;
metadata alone cannot demonstrate the expected recursion rejection.
The [tuple and callback](spec/demand/nested-substitutions.rs) use the
same type parameter at two binder depths. An integer call before and after
a call with mutable references checks that a substitution belongs to one
argument list. The [hosted test](hosted-nested-substitutions.json) exercises
both unoptimized and optimized code.
The [borrowed arguments](spec/demand/shared-borrows.rs) pass through
the same generic helper as repeated integers. The
[wrong result](spec/demand/wrong-borrow.rs) would give one argument
the other argument's lifetime.
The [shared helper](spec/demand/shared-leaf.rs) checks repeated calls
in two different specializations. One specialization takes an argument
with a destructor. The same program also runs with the
[installed library](hosted-shared-leaf.json).
The [constructor comparison](spec/constructors/direct-and-pointer.rs)
builds the same nested value directly and through two function pointers.
Each ticket must be dropped once. Check the tag, the fields around the
zero-sized argument and the two drops in both the course program and
the [hosted run](hosted-direct-and-pointer.json).
The [repeated cleanup](spec/demand/repeated-cleanup.rs) case checks
that both fields of a pair run their destructor on a return and after
a move. Its [hosted run](hosted-repeated-cleanup.json) checks the same
counts with the installed standard library.
The [hosted control](hosted-growing-function.json) checks the same runaway
instantiation through the installed standard library.

Clusters separate callable/constructor/destructor execution, aliases and default
queries, generic declarations, argument inference, bounds, aggregates, template
ownership/regions/loans, scalar const operands, Drop conformance, entry checks,
demand and later-stage boundaries. Accepted unused-body fixtures intentionally
prove a source body that need not have an executable instance. Runtime fixtures
include in-source value and cleanup counter assertions.

[Constructor defaults](spec/constructors/defaults/) use an enum,
a tuple struct and a fixed array. Compare an explicit prefix with a
fully inferred application and change the expected type, dependent field
or length in the rejection cases.

[Qualified unit patterns](spec/constructors/qualified/) check an
explicit argument, a type alias and a placeholder. A different argument
must be rejected even when the matched variant has no fields.

In `arguments/branch-lifetimes/`, one branch constructs an enum with a
static reference and an unknown error type. The other supplies a shorter
borrow and fixes the error type. Both branch orders accept for `if` and
`match`, including a third arm that only supplies an error. Returning
the shorter reference as static fails. The `short-*` cases join a
reference from the caller with a local borrow and consume the result
before the local leaves scope. Returning the local borrow fails.

The two `moved-pa12.rs` / `moved-pa17.rs` sources retain their original bytes and
now belong to their earliest complete feature owner. Their obsolete earlier
rejection oracles are removed, and PA18 generates accepted LowIR oracles only
after independent qualification. Every required `.rs` input is in the manifest.

`shared-call-reborrow/` adds four library LowIR controls (three accepts, one reject)
for generic reference heads, generic value arguments, Copy bounds and mutable
reference moves. They are byte-identical relocations from the initial ordinary
freeze to their earliest type-generic owner; the directory contract binds that
evidence. Plain reference contexts remain in PA16 and source-owned providers in
PA31. Reviewed text oracles are integrator-owned.

The generic loan-view attempt is retained as an explicit inspection boundary;
these cases use the existing defining-template/LowIR pipeline. Accepted generic
libraries export no runtime root and their empty object checks claim no execution.
Each declares `native.lowir: "empty"`: the native runner accepts its empty LowIR
unit only because of that declaration, compiles it through the CPPGM object bridge
and requires that neither rustc's object nor CPPGM's defines code or data.
The ordinary/source general call profiles carry separate real native traces.

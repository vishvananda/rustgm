# RustGM Programming Assignment 41 — Editions and attributes

Complete Rust 2015, 2018, 2021, and 2024 behavior beyond the subset used
by [PA34](../pa34/README.md)'s selected crate graph. Extend the typed
attribute checks and diagnostic policies from [PA31](../pa31/README.md).
Features already required by an earlier library build belong to that
build's prerequisites.

## Edition behavior

Retain the edition of the source and each relevant macro token.
Apply edition-dependent rules to parsing, paths and preludes, fragment
matching, captures, and temporary destruction scopes. Check mixed-edition
macro and crate boundaries using the edition at the deciding location.

Preserve the library attribute `#[rustc_deprecated_safe_2024(...)]` in
the declaration metadata. Before 2024 a direct call to a marked item such
as `std::env::set_var` is allowed in safe code. From 2024 on, require an
unsafe context. An unsafe function pointer requires an unsafe context in
every edition. Use the call site's edition even if the library came from
a prebuilt sysroot or the item was renamed on import.
Before 2018 a leading `::` names the crate root, as `crate::` does, and a
visibility restriction path that does not start with `crate`, `self` or
`super` is crate-relative too. That root holds the crate's `extern crate`
items and the injected standard library. Later editions read `::name` as
a crate name.
Before 2021 a non-move closure borrows each binding it names whole. That
changes which places it borrows, not the lifetime of a result it
reborrows through a captured shared reference.

## Attributes and diagnostics

Validate the placement, form, owner, and required permissions of retained
attributes. Separate documentation and advisory metadata from attributes
that change semantic eligibility. For example, a primitive documentation
label describes an item and leaves the type namespace and body checks
unchanged.

Extend [PA31's source library diagnostics](../pa31/README.md#source-declarations)
to the remaining attribute and edition cases. Carry scoped lint levels and
expectations through expansion, imports, and checked bodies. Associate
deprecation and visibility events with their actual source or import.
Report unmet expectations after their scope has completed.
A lint cap can suppress optional diagnostics.
Hard errors and semantic checks still apply.

For an explicit `dead_code` request, start from the entry point, public
items and native exports. Follow references to free functions, constants
and statics. A cycle of private helpers can remain unused even if they
call each other. Distinguish the variants of an enum and keep each lint
expectation attached to the item that declared it. In the
[cycle example](tests/spec/hosted-dead-code/cycle.rs), enabling
`--cfg reachable` makes both functions live and leaves the crate's
expectation unfulfilled.

Do not report an unused item inside another unused item, even if the
outer name begins with `_` or its lint is allowed. The [inner expectation](tests/spec/hosted-dead-code/nested.rs)
then goes unfulfilled. A nested module or an unnamed constant remains
live. For `non_camel_case_types`, check the [declared type name](tests/spec/hosted-type-names/naming.rs)
before deciding whether its expectation was fulfilled.

The installed compiler warns about type names by default. For a typed
listing, request this lint explicitly. Point to the name, including a
raw identifier's `r#` prefix. Check [type parameters and associated types](tests/spec/type-names/trait-parameters.rs)
where they are declared. The [trait implementation](tests/spec/type-names/associated.rs)
repeats a required name, and a built-in derive reuses the item's type
parameters. Neither introduces a second naming warning. A parameter can
[fulfill its owner's expectation](tests/spec/type-names/parameter-expect.rs).
When reporting an unfulfilled expectation on the installed command line,
point to the lint name inside `#[expect(...)]`.

Ignore leading and trailing underscores. Compare `X86_64` with `X86__64`
and `A_B`. Flag consecutive internal underscores and a separator next to
a cased letter. Flag a lowercase initial such as `é` in `étoile`. Georgian
Mkhedruli keeps its spelling in title case, so `აბ` is allowed.
The [spelling controls](tests/spec/type-names/repr-and-spelling.rs) also
show how `#[repr(C)]` exempts a type name. Keep checking the
[variants](tests/spec/type-names/variant-reject.rs) of that enum.
For a [macro-generated declaration](tests/spec/type-names/expanded.rs),
use the declaration's lint scope and trace each name to the token in
the invocation or the macro definition.

For an explicit `unreachable_code` request, check the first active
statement or tail expression after control has left a block. Keep its
attributes in scope, including those introduced by a macro. A
[labelled break](tests/spec/hosted-unreachable/tail.rs) skips the tail
of its block, while the caller can still use the value of the block.
When configuration removes the break, the tail is reachable and the
expectation goes unfulfilled.

## Tool surface

Use the compiler's edition option and the crate graph's per-crate
configuration. Use the existing typed inspection and LowIR modes to
compare edition-dependent results. The pinned Rust Reference describes
[attributes](../doc/rust-reference/src/attributes.md).

## Check your implementation

Compare a warning with the corresponding `#[expect]`. Check which source
location triggered the lint and whether the expectation was fulfilled.
If the typed listings differ, compare the receiver type, selected method,
dereferences and borrow at the first differing expression. Recheck a
method on a captured receiver as a control.

Repeat the lint check on a declaration imported from metadata. Its
definition may have no span in the local file. Rebuild a small PA38 host
and check that each reported span names the right input file.

Compare the [2018 token pair](tests/spec/edition-tokens/reserved-string-2018-joint.rs)
with [2021](tests/spec/edition-tokens/reserved-string-2021-joint.rs). The
source edition determines when an unknown prefix is reserved. Diagnose
it before choosing a macro rule, even when the matcher accepts either
token. Inserting a space keeps the two tokens separate in both editions.

Use paired programs that differ only in edition or attribute placement.
Cover capture, drop scope, macro fragments, inherited lint levels,
and expected diagnostics. Check cases with disabled syntax, imported
bindings, and actual macro allowances. Run executable examples when the
edition changes evaluation or destruction behavior.

Run `make test` in the assignment directory or `make test-pa41` from the
maintainer repository root. The suite checks typed output, diagnostics and
native execution. The [hosted edition graph](tests/hosted-editions.json)
compiles guests from all four editions over original std and compares their
exit status and output with pinned rustc. The program observes array method
dispatch, macro fragment and token origins, closure captures and `if let`
temporary destruction.

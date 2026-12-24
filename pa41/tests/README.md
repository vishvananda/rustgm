# PA41 fixture ownership

The [edition-closure unit](units/edition-closure.json) compares legacy
syntax, scoped lints and retained attributes with pinned rustc. Its native
controls exercise trait dispatch, pattern matching, and the effect of
documentation and diagnostic attributes on executable code. Its
`spec/edition-captures/` pairs compare whole-binding captures before 2021
with disjoint captures, and its controls reject a closure result that
outlives a captured local or referent. Its `spec/edition-paths/` cases
resolve `::` paths, imports, macro paths and visibility restrictions at the
2015 crate root, and reject the same program in 2018. The
[hosted graph](hosted-editions.json) checks mixed-edition execution against
original std, with pinned source hashes and an exact output prediction.

The six `hosted-unreachable-*.json` cases cover an early return, a
labelled break and a local allowance. Their second configurations
make the expected lint disappear or remove its allowance.

The original eight `hosted-dead-code-*.json` cases run four programs with
and without `--cfg reachable`. They check a cycle of helpers, two
separate expectations, a variant and a static that reads a constant.
Changing reachability reverses the expected outcome in each pair.
The nested-item cases check when a local function can be reported and
when an expectation on it remains unfulfilled. The type-name cases
change only the spelling selected for a public alias.
The [type-name listings](spec/type-names/) check identifier locations,
generic parameters, trait declarations, macro tokens and the limits of
the `repr(C)` exemption. They request the naming lint explicitly.

The four `hosted-edition-safety-*.json` cases run the same source with the
original standard library. Compare the 2021 and 2024 calls, an explicit
unsafe block, and a call through an unsafe function pointer in 2021.
`spec/public-lints/` additionally checks `#[doc(hidden)]`, out-of-line
module inner docs, sealed traits reached through public projections or
bounds, `dead_code` on inherent methods, and pre-2024 `unsafe_op_in_unsafe_fn`
under `#![deny(warnings)]`. `hosted-drop-and-derive-lints.json` checks
`dead_code` on `Drop` impls and `deprecated` inside built-in derives.
[PA45](../../pa45/README.md) includes these checks in
`make -C pa45 test-regressions`.

Required families: 2015/2018/2021/2024 differences; capture; drop scope; fragment editions.

Follow the [owning brief](../README.md) and
[library bootstrap plan](../../docs/library-bootstrap-roadmap.md).
Declare independent outcomes before creating text references. Register every
input in `manifest.json` and preserve upstream checksums, configuration and
build provenance, and linked native output evidence.

The prediction packets in `spec/` preserve the prior independent contracts.
The two original diagnostic-directive removal cases use names outside their
removed scopes and are rejected. Their revised counterparts put those uses
inside the removed scopes. The Rust-call ABI case checks syntax in the
ordinary driver and the source-profile case checks typed admission. The
future-deprecation C observer qualifies local code generation through the
maintainer suite.

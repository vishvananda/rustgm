# PA32 fixture ownership

A [nested optional pair](spec/hosted-nested-niches/main.rs)
can reuse invalid tag values in the first stored tuple element. A
nonempty array can carry the same information through its first element.
For a larger enum, check whether the other variants fit beside the tag
when fields are grouped by alignment. Preserve each field's identity
when moving it and check all variants at runtime. Match the pinned
target's sizes in this example. Only the `repr(C)` control requires a
particular field order.

The [shared payload regression](hosted-shared-payload.json) checks that
copying an enum preserves both high and low bits in a byte that can also
hold a boolean in a different variant. The installed compiler runs all
three variants at both optimization levels.

Check [nested optional values](spec/hosted-record-niches/main.rs)
through a constant, a function call and a match. If a payload field
supplies the tag, use its actual position and width. An impossible
variant needs no separate tag value. An empty slice is distinct from
a missing slice. The example leaves ordinary Rust field order open.

The [integer consumer](spec/core-consumers/integers.rs) checks that an
unsuffixed field becomes a `u16` and that destructuring the iterator
item yields a population count of three.

Active consumer grading suite (`suite_kind: "consumers"`, `core-artifact`
released). [suite.json](suite.json) is run by
`scripts/grade_consumers.py pa32` (or `make -C pa32 test`): it compiles
unmodified pinned Rust 1.98.0 `core` standalone twice in strict zero-bringup
mode to verify byte-identical `core.rgcrate` / `core.lowir` /
`core.native-links.json`, compiles and executes all 18 `no_std` consumers in
`spec/core-consumers/` against the pinned `rustc 1.98.0` `.stdout` oracles
declared in `core-consumer-outcomes.json`, and checks the 2 panic-abort FFI
unwind lint controls in `spec/ffi-unwind-lint/cases.json`. See
[pa32-core-bootstrap-release.md](../../docs/pa32-core-bootstrap-release.md).

Regenerate or compare the independent `rustc` stdout oracles with
`scripts/consumer_oracle.py m1` (see the
[runtime tracker](../../docs/self-hosting-runtime.md)).

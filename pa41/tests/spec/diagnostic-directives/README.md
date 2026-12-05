# Diagnostic-only const, move and macro directives

The original PA41 prediction packet covers `diagnostic_on_const` and
`diagnostic_on_unmatched_args` in the pinned Rust 1.98.0 source. The active
prediction contract is `contract-v4.json`; `cases-v4.tsv` selects 59 original
fixtures in both the 2021 and 2024 editions. Primary implementation paths and
hashes, fixture hashes, required outcomes and the native C observer are bound
in the contract. These course-authored fixtures are not upstream test copies.

The requests grant no const, unsafe, trait, macro-matching or ABI capability.
Without the feature, Rust ignores these diagnostic directives with an optional
warning. Under the authenticated explicit Allow profile, RustGM admits their
metadata without allocating message-rendering tables. Syntax-owned attribute
forests supply the original literal tokens; escape/Unicode validity remains a
hard check, including disabled owners and nested `cfg_attr` input. Literal
suffix complaints and malformed/duplicate/unknown diagnostic options are soft
under this profile. Active unsafe wrappers, unknown/removed feature requests,
const or unsafe permission failures and failed macro matching remain errors.

The C observer calls actual trait and macro consumers and must print `7 9`.
Its attribute-free control must have the same behavior. Do not replace these
calls with a constant-output driver or use another Rust frontend to lower them.

The uncapped checks validate the active directive's owner and options. The
custom diagnostic cases check messages, labels and notes for a failed macro
match, an ordinary implementation selected for a failed const obligation,
and a type consumed by a move. The controls cover an inactive feature,
a missing implementation and a read of conditionally initialized storage.
The same hard error keeps its authored text under an Allow cap.

The first prediction packet is retained as failed investigation evidence. Its
independent oracle disproved hard suffix errors and exposed two incorrectly
scoped disabled fixtures. Version 2 corrected these predictions and wrapped the
whole removed owner in a disabled module. Version 3 adds active/inactive nested
configuration and an attribute-free native control. Version 4 adds required strict
successes for inactive directives, fixing the original offset_of provider regression.
Only version 4 is active; earlier predictions do not establish the current profile.

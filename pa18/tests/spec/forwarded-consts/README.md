# Forwarded const arguments

These PA18 cases preserve real macro capture grammar through const-generic
arguments. The matching captured literal AST supplies integer, boolean,
character and signed syntax; expression/block fragments retain their actual
literal or block root. No rendered spelling is reparsed or promoted into a type.
Ordinary constant evaluation, argument kind/type checks and instance proof still
apply. Repetition and double forwarding retain the opaque fragment identity.

Pinned Rust 1.98 observations were frozen before implementation and run in both
2021 and 2024. All actual results agree across these editions. Literal/signed
expression fragments, plain block fragments, captured expression blocks and
unsafe blocks are accepted; ordinary type contexts, malformed separators,
unbraced arithmetic and invalid constant values reject.

Two independent hypotheses disagreed with observations and remain retained:
`opaque-expression.rs` predicted acceptance, but unbraced `1+2` requires braces;
`opaque-unsafe-block.rs` predicted rejection, but the genuine block is accepted.
These observations determine the manifest outcomes, not replacement fixtures.
The original predictions/raw receipts are retained in the maintainer evidence.

A forwarded one-segment path is an argument exactly as a written one is:
`opaque-expression-path.rs` names a constant and a const parameter, while
`opaque-runtime-expression.rs` still rejects its runtime local, now during
resolution. A path with more segments needs braces, as
`opaque-expression-qualified-path.rs` shows.

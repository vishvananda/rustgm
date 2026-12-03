# Native link modifiers

`cases.tsv` declares nine `#[link(..., modifiers = ...)]` fixtures and their
outcomes in Rust 2021 and 2024. They were declared on 2026-12-03, before the
pinned rustc 1.98.0 checked them as a library (`--emit=metadata,link`, an
explicit Allow lint cap, with `libcandidate.a` on the search path). rustc
agreed with all 18 rows.

The PA38 host graph needs these cases: the original libc names `-bundle`
static libraries under `cfg(target_feature = "crt-static")` in its
`rustc-dep-of-std` configuration. RustGM accepts `+bundle` and `-bundle` on
static libraries. It applies rustc's rules for prefixes, duplicates, unknown
words and the static kind. Bundling decides only what an rlib carries, and
RustGM links each program whole, so neither form changes the native plan.
The other modifiers fail closed until a graph needs them.

`sema::link_dependencies::tests::link_modifiers_follow_rustc` runs the table.

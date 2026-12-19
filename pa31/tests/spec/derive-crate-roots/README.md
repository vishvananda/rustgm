# Crate roots in derived item text

bitflags 2.11.1 writes `$vis struct $Name(<$Name as $crate::__private::PublicFlags>::Internal);`
and passes the caller's `#[derive(..., Eq, ...)]` onto that struct. Against a
source sysroot the builtin derives copy the item's field types, parameter
bounds and where clauses into the impls they write. A `$crate` in that text
was written by a macro and still names that macro's crate: this crate for a
local macro, the provider for an exported one. It does not name the crate
that defines the derive.

These authored no_core libraries are a small source core with the
`PartialEq` and `Eq` derives, `cmp::Eq`, `cmp::AssertParamIsEq` and the
structural marker:

- `local-macro.rs` (accepted): a local macro writes `$crate` into a field
  type, a parameter bound and a where clause. The derived `PartialEq` and
  `Eq` impls copy all three.
- `local-macro-unequal.rs` (rejected, E0277): the copied `$crate::Holder`
  has no `Eq`, so the derived `Eq` rejects it.
- `client.rs` (accepted): `provider.rs` supplies the derives and
  `base::declare!`. A client macro writes `$crate::Inner`, which names the
  client's `Inner` with `Eq`, not the provider's `Inner` without it. The
  provider macro's `$crate::Holder` names the provider's `Holder`.
- `client-unequal.rs` (rejected, E0277): `base::declare!` writes
  `$crate::Inner`, which names the provider's `Inner` even though the client
  defines an `Inner` with `Eq`.

Outcomes were declared before running the pinned rustc 1.98.0 and RustGM,
and rustc agrees with each one. Before this change, RustGM rejected all four
cases with "expected path segment", or "expected punctuation" for the copied
bound, because the copied `$crate` was read again as `$` and `crate`.

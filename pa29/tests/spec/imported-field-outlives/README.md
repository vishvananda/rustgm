# Field outlives bounds across a crate boundary

`outcomes.json` declares one provider, four clients and their independent
outcomes. They were declared before any oracle or candidate run of these files.

The provider declares `trait Base: 'static`, `trait Flags: Base`,
`Names<B: 'static>` holding a `&'static [B]`, and `Equal<T: Flags>` holding a
`Names<T>`. Like bitflags 2.13's `IterEqualNames<T: Flags>`, `Equal`'s field is
well formed only because the bound `T: Flags` implies the supertrait's
`T: 'static`. The provider proves that once; a client relies on it.

The two accepted clients execute:

- `imported-field` uses `Equal<T>` under `T: Flags` and reads through its
  field. The client does not prove the imported type's fields again.
- `local-field` declares its own `Mine<T: Flags>(Names<T>)`. The imported
  supertrait `Base: 'static` gives `T: 'static`.

Two opponents are rejected:

- `unbounded-field` declares `Mine<T>(Names<T>)` with no bound (E0310).
- `unflagged-use` names `Equal<T>` under `T: Base`, which does not satisfy
  `T: Flags` (E0277).

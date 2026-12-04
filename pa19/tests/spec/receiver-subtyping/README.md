# Receivers and arguments as subtypes of a fresh impl instance (PA19)

Original serde_core 1.0.229 `private/de.rs` maps a `Result<Cow<'de, str>, E>`
through `From::from` into a `Cow<'a, str>` under `'de: 'a`. rustc
instantiates `Result<T, E>::map` afresh and subtypes the by-value receiver
into it, so `T` may be `Cow<'a>`. RustGM equated the impl's Self type with the
receiver unless another argument named one of the impl's parameters. That
fixed `T` to `Cow<'de>` and left the callback's bound at `'a` unprovable. A path
call `Res::map(r, f)` failed in the same way. Its parameter `Res<T, E>` had a
known head, so the argument was related without a fresh copy of its lifetimes.

The cases keep to PA19's features: the callback is `ByConv`, whose impl of a
`Mapper<Cow<'a>, R>` trait requires `R: Conv<Cow<'a>>`, in place of the
original's callable bound.

- `value-receiver` passes `ByConv` to a by-value receiver directly, as a local
  value and with an explicit `map::<R, ByConv>` turbofish;
- `path-argument` makes the same call as `Res::map(r, f)` and through a free
  `apply(Option<T>, f)`;
- `unrelated-lifetimes` drops `'de: 'a`;
- `invariant-argument` uses an invariant `Cell<'a>`, which `'de: 'a` cannot
  shorten;
- `result-escape` returns the impl's `&'a u8` at a lifetime longer than the
  receiver's.

The positives execute and check their results. rustc 1.98.0 rejects each
negative with "lifetime may not live long enough". The reduced shapes had
exploratory RustGM and rustc runs in scratch. Outcomes were declared when these
bytes were written, and rustc confirmed them before any RustGM run of these
bytes.

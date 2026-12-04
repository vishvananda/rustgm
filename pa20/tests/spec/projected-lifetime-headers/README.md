# Projected impl-header arguments with impl lifetimes (PA20)

Original serde_core 1.0.229 declares
`impl<'de, A: SeqAccess<'de>> IntoDeserializer<'de, A::Error> for
SeqAccessDeserializer<A>` (`de/value.rs`). The header's trait argument is a
projection through the impl's own lifetime. Selecting the impl for
`<D<A> as Convert<'de, A::Error>>` leaves the equation
`<A as Seq<'r>>::Error == <A as Seq<'de>>::Error`, with `'r` the candidate's
lifetime. Both sides are already normal: `A::Error` is rigid under the caller's
`A: Seq<'de>`. rustc relates rigid aliases structurally, so the equation holds
with `'r == 'de`. RustGM compared the normal forms by identity only, so the
lifetime made the candidate ambiguous. The same comparison also failed the
impl's own result-bound check.

- `trait-argument` selects the impl through a qualified call, with the
  projection under a trait lifetime;
- `self-lifetime` carries the lifetime only in the self type;
- `associated-output` normalizes the selected impl's associated type in a
  signature;
- `result-bound` is serde_core's shape, where the impl's associated type must
  satisfy `Decoder<'de, Error = E>` with `E` the projected argument;
- `other-argument` names `u8` instead of the projection, so no impl applies;
  rustc rejects it (E0271).

Every positive executes and checks its result. The reduced shapes had
exploratory RustGM and rustc runs in scratch first. Outcomes were declared when
these bytes were written, and rustc 1.98.0 confirmed them before any RustGM run
of these bytes.

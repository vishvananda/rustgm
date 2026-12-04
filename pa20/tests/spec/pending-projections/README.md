# Pending projections and their region-mapped copies (PA20)

Two shapes from serde_derive 1.0.229's generated code for the original serde
round trip. They are reduced here to course traits.

`congruent-results` is the residual conversion of `missing_field(...)?`. Neither
`V` nor `E` of `missing::<V, E>()` is known when the branch's output and
residual meet other applications of the same associated items to
`Res<?V, ?E>`. Only the later residual conversion fixes `?E` to `A::Error`.
Equal inputs give equal results, so those applications are one type; RustGM
reported that the projection required normalization. `distinct-inputs` is the
opponent: two pending `<W<?a> as Tr>::Out` and `<W<?b> as Tr>::Out` are not
congruent, and the later `u8` and `u32` make them `u16` and `u64` (E0271).

`region-mapped-variant` is serde's derived `visit_enum`. The variant access type
`A::Variant` is copied under the method call's regions. That copy is a new
application whose normal form was requested only while another projection was
pending. Otherwise its receiver graph was invalid. `unrelated-variant-error`
drops the bound's `Error = Self::Error`, so the returned variant error is
another type (E0308).

Both positives execute and check their results. The reduced shapes had
exploratory RustGM and rustc runs in scratch first, including a build with
each fix disabled: each positive failed only without its own fix. Outcomes
were declared when these bytes were written, and rustc 1.98.0 confirmed them
before any RustGM run of these bytes.

# Imported inherent parameters fixed by an associated equality

`outcomes.json` declares one provider, four clients and their independent
outcomes. They were declared before any oracle or candidate run of these files.

The provider follows `rand_core` 0.10's `BlockRng`. An inherent impl declares
parameters that its target does not name. Only an associated equality in its
`Generator` bound determines them:

- `impl<W: Copy, G: Generator<Output = W>> Block<G>` with `new` and `next`;
- `impl<W: Copy, const N: usize, G: Generator<Output = [W; N]>> Blocks<G>`
  with `new` and `next_word`, whose body indexes the field of type
  `G::Output` as `[W; N]`;
- `impl<G: Generator> Blocks<G>` with `raw`, which needs no equality.

A client infers `W` and `N` at each call by normalizing its generator's
`Output` and matching it with the impl's equality. The impl comes from crate
metadata, so the client must rebuild that inference plan when it reads the impl.

The two accepted clients execute:

- `word` reads a scalar word through `Some(block.next())` and a local binding.
- `array` reads `u32` words through a field, as `chacha20` calls
  `Ok(self.core.next_word())`, and `u8` words from a second generator. Each
  comparison with a literal needs the inferred word type.

Two opponents are rejected:

- `wrong-word` annotates the inferred `u32` word as `u16` (E0308).
- `scalar-blocks` calls `next_word` on a generator whose output is not an
  array (E0599).

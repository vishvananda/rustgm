# Imported constants that hold trait object references

`outcomes.json` declares one provider, two clients and their independent
outcomes. They were declared when these bytes were written, and the pinned
rustc confirmed them before any RustGM run of these bytes.

The provider follows cantrip-api's
`const OF_ONE_GRAVEYARD: Part = part(&(of_one_graveyard as SelectFn), 0, ..)`,
whose `Part` holds a `&'static (dyn Any + Send + Sync)`. A constant's value
travels in metadata with the data it refers to, as rustc encodes a
constant's allocations. A reference to a trait object keeps its referent's
concrete type, which names the virtual table behind it. RustGM rejected
every such constant with "constant reference is outside the metadata
profile", so the provider itself did not compile.

- `objects` declares `Judge`, implemented for `fn(u32) -> u32` and for
  `Scale`, and `Part { judge: &'static dyn Judge, n: u32 }`. `DOUBLE` refers
  to a private function through a function pointer, `TRIPLE` to a `Scale`
  value, and `MADE` is built by the const fn `part`. The private `PRIVATE`
  is read by the provider's own `private_part`.

The accepted client executes:

- `client` calls `judge` through `DOUBLE`, `TRIPLE` and `MADE`, through
  `private_part`, and through a local constant built with `objects::part`.
  The client copies each imported value, so it emits the virtual tables of
  its object references beside the copy.

One opponent is rejected with E0015:

- `reject-const-call` calls `judge` through `DOUBLE` in a constant
  initializer. A trait object's method is not a const function.

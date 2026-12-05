# PA42 assembly component

The [course manifest](../pa42/tests/units/assembly.json) contains eight Linux
x86-64 cases for Rust 1.98.0 in edition 2024. Four compile and execute with
independent C observers. Four check explicit register aliases or unsafe and
typed calls across an artifact boundary.

- The original `_mm_stream_ps` retains its pinned stdarch body and template
  macro. The C observer checks all input bits and both surrounding sentinels
  across calls, assignments, operand evaluation and generic instances. The
  [native instruction contract](../pa42/tests/spec/asm-native/contract.json)
  also checks for `movntps`.
- The local operand fixture checks a computed constant, a const generic,
  a static load and a function address against the C observer. The
  [operand contract](../pa42/tests/spec/asm-native/operand-control.json)
  also checks relocations and emitted instructions.
- Two fresh clients load the declared v14 source artifact with typed memory
  effects. The C driver observes an imported store and increment yielding
  42, and calls two instances of an imported generic assembly body.

The source-program cases preserve the original Rust inputs. The pinned Rust
oracle uses a C entry and the host libc. RustGM uses its normal Rust entry.
Both invoke the same observer functions.

The broader selected-target work remains in `target-closure`. The active
AVX-512 consumers have object checks. Execution requires an AVX-512 host or
an emulator with suitable instruction support.

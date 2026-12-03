# Type names in source constants

Three no_core source-core libraries call `type_name::<T>()` the way pinned core
does: directly in statics and through the inline constant of a generic
`const fn`, as `any::type_name` does, including in a function that runs. A C
observer prints every name. The strict executable graph evaluates the
supported forms through checked constant calls. The recorded text in
`names.stdout` comes from the rustc 1.98.0 object.

Like rustc's type name printer, a nominal type is its declaration's crate and
module path followed by its arguments, with each lifetime argument erased to
`'_` (`minicore::Holder<'_>`); a reference leaves its lifetime out (`&str`).
Const arguments and array lengths print without a type suffix (`Signed<-3>`,
`[u8; 4]`), tuples keep the one-element comma, and primitives, `str`,
slices and raw pointers print as Rust writes them.

`refused.rs` adds a function pointer, which rustc names `fn(u8) -> u8`. It
was refused at the generic function's inline constant until the printer spelled
function pointers; it is now accepted with that name.

`callables.rs` names function pointers, function items, constructors and
closures, and `callables.c` prints them; `callables.stdout` is the rustc 1.98.0
object's output. A function pointer prints its `unsafe`, its ABI other than
Rust's, its inputs with a C variadic `...`, and a result other than `()`; a
lifetime its binder holds prints `'_` and there is no `for<>`. A function item
or constructor is its declaration's path followed by its own arguments
(`minicore::early<'_>`, `minicore::Wrap<u8>::{{constructor}}`), and a foreign
declaration adds `{{extern}}`. A member of an impl beside its self type or
trait is `Self::member` or `<Self as Trait>::member`, otherwise
`parent::<impl Trait for Self>::member`; a function item value of a trait
impl member always takes the `<Self as Trait>` form. A closure is its owner's
path with one `{{closure}}` for itself and each closure around it, and a
declaration in a function body follows that function's path. Trailing
arguments equal to their defaults are left out. Trait objects, opaque, future
and pattern types, declarations in closures, inline constants and async
bodies, and imported declarations still fail at the inline constant that
names them. `outcomes.json` records the declared and observed outcomes.

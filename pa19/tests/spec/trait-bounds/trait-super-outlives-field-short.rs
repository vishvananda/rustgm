#![allow(dead_code)]
// `T: Scoped<'a>` gives only `T: 'a`, not the `T: 'static` that `Names<T>` needs.
trait Scoped<'a>: 'a {}
struct Names<B: 'static>(&'static [B]);
struct Equal<'a, T: Scoped<'a>>(Names<T>, &'a u8);
fn main() {}

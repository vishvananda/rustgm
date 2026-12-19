#![allow(dead_code)]
// Without an outlives supertrait, `T: Flags` does not give `T: 'static`.
trait Flags {}
struct Names<B: 'static>(&'static [B]);
struct Equal<T: Flags>(Names<T>);
fn main() {}

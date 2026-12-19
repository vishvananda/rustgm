#![allow(dead_code)]
// A bound implies its supertraits' outlives requirements in a type's fields:
// `T: Flags` gives `T: 'static`, which `Names<T>` requires (bitflags 2.13).
trait Base: 'static {}
trait Flags: Sized + Base {}
trait Scoped<'a>: 'a {}
struct Names<B: 'static> {
    flags: &'static [B],
    index: usize,
}
struct Equal<T: Flags> {
    inner: Names<T>,
    bits: u8,
}
struct Written<T>(Names<T>)
where
    T: Flags;
enum Either<T: Base> {
    Left(Names<T>),
    Right,
}
struct Static<T: Scoped<'static>>(Names<T>);
impl Base for u8 {}
impl Flags for u8 {}
fn main() {
    let names = Names::<u8> { flags: &[1, 2], index: 1 };
    let equal = Equal { inner: names, bits: 3 };
    let _ = 1 / (equal.inner.flags[equal.inner.index] as i32 + equal.bits as i32 - 4);
}

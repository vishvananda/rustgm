#![allow(dead_code)]
// `u8` is `Copy`, so both `Ext<u8>` and `Ext<&u8>` stay applicable and the
// argument of `make` remains ambiguous.
trait Ext<A> { fn ext(&mut self, a: A); }
struct Bag<T> { last: T }
impl<T> Ext<T> for Bag<T> { fn ext(&mut self, a: T) { self.last = a; } }
impl<'a, T: Copy> Ext<&'a T> for Bag<T> { fn ext(&mut self, a: &'a T) { self.last = *a; } }
trait Make { fn make(seed: u8) -> Self; }
impl Make for u8 { fn make(seed: u8) -> Self { seed } }
impl<'a> Make for &'a u8 { fn make(_: u8) -> Self { &7 } }
fn make<T: Make>(seed: u8) -> T { T::make(seed) }
fn main() {
    let mut bag = Bag { last: 0u8 };
    bag.ext(make(5));
}

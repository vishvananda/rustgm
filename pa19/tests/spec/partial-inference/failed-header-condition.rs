#![allow(dead_code)]
// `Ext<&'a T>` needs `T: Copy`, which `Big` lacks, so only `Ext<T>` remains
// and settles the inferred argument of `make`.
trait Ext<A> { fn ext(&mut self, a: A); }
struct Bag<T> { last: T }
impl<T> Ext<T> for Bag<T> { fn ext(&mut self, a: T) { self.last = a; } }
impl<'a, T: Copy> Ext<&'a T> for Bag<T> { fn ext(&mut self, a: &'a T) { self.last = *a; } }
struct Big(u8);
trait Make { fn make(seed: u8) -> Self; }
impl Make for Big { fn make(seed: u8) -> Self { Big(seed) } }
impl Make for u8 { fn make(seed: u8) -> Self { seed + 1 } }
fn make<T: Make>(seed: u8) -> T { T::make(seed) }
fn main() {
    let mut bag = Bag { last: Big(0) };
    bag.ext(make(5));
    let values = [0u8];
    let _ = values[if bag.last.0 == 5 { 0 } else { 1 }];
}

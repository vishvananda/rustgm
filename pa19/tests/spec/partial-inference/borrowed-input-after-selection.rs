#![allow(dead_code)]
// The impl conditions select `Join<&u8>` before the argument is coerced, so
// `&&u8` dereferences to the selected input.
trait Like<T> {}
struct Text(u8);
impl Like<u8> for Text {}
struct List<S>(S, S);
trait Join<Sep> { fn join(&self, sep: Sep) -> u8; }
impl<'a, S: Like<u8>> Join<&'a u8> for List<S> { fn join(&self, sep: &'a u8) -> u8 { *sep + 2 } }
impl<'a, T, V: Like<(T,)>> Join<&'a (T,)> for List<V> { fn join(&self, _: &'a (T,)) -> u8 { 0 } }
fn join<S: Join<Sep>, Sep>(items: &S, sep: Sep) -> u8 { items.join(sep) }
fn main() {
    let items = List(Text(1), Text(2));
    let five = 5u8;
    let sep = &five;
    let values = [0u8];
    let _ = values[if items.join(&sep) == 7 && join(&items, &sep) == 7 { 0 } else { 1 }];
}

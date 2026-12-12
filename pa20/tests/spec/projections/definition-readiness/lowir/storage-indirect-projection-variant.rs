fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Array {
    type Item:'static;
}
impl<T:'static> Array for [T; 4] {
    type Item = T;
}
struct List<T:'static> {
    first: &'static T,
    len: usize,
}
// A variant stores a projection of the parameter behind a reference only.
enum Small<A: Array> {
    Inline(A, u16),
    Heap(List<A::Item>),
}
struct Decompositions {
    buffer: Small<[(u8, char); 4]>,
    ready: usize,
}
fn main() {
    const PAIR: (u8, char) = (7, 'a');
    let heap = Decompositions { buffer: Small::Heap(List { first: &PAIR, len: 1 }), ready: 0 };
    let inline = Decompositions { buffer: Small::Inline([PAIR; 4], 3), ready: 1 };
    check(length(heap) == 1 && length(inline) == 4);
}
fn length(d: Decompositions) -> usize {
    match d.buffer {
        Small::Inline(items, n) => {
            check(items[3].1 == 'a');
            n as usize + d.ready
        }
        Small::Heap(list) => {
            check((*list.first).0 == 7);
            list.len + d.ready
        }
    }
}

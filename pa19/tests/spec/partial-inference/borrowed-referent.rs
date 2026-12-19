// `A: Lend<K>` has one candidate, the reflexive impl, so it settles `K = A`
// before `&&A` coerces to `&K`; the argument then dereferences once.
trait Lend<B> {
    fn lend(&self) -> &B;
}
impl<T> Lend<T> for T {
    fn lend(&self) -> &T {
        self
    }
}
trait Same {
    fn same(&self, other: &Self) -> bool;
}
impl Same for u8 {
    fn same(&self, other: &u8) -> bool {
        *self == *other
    }
}
fn holds<A: Lend<K>, K: Same>(stored: &A, key: &K) -> bool {
    stored.lend().same(key)
}
struct Node<A> {
    first: A,
}
impl<A> Node<A> {
    fn holds<K: Same>(&self, key: &K) -> bool
    where
        A: Lend<K>,
    {
        self.first.lend().same(key)
    }
}
fn generic<A: Same>(stored: &A, value: &A) -> bool {
    holds(stored, &value)
}
fn method<A: Same>(node: &Node<A>, value: &A) -> bool {
    node.holds(&value)
}
fn main() {
    let stored = 3u8;
    let value = 3u8;
    let other = 4u8;
    let node = Node { first: 3u8 };
    let values = [0u8];
    let held = generic(&stored, &value) && method(&node, &value) && holds(&stored, &&value);
    let _ = values[if held && !node.holds(&&other) { 0 } else { 1 }];
}

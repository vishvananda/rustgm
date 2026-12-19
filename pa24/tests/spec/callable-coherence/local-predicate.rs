fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait DedupPredicate<T> {
    fn dedup_pair(&mut self, a: &T, b: &T) -> bool;
}
struct DedupEq;
impl DedupPredicate<u8> for DedupEq {
    fn dedup_pair(&mut self, a: &u8, b: &u8) -> bool {
        *a == *b
    }
}
// `DedupEq` is a local nominal type. Only callable values, callable objects
// and references to them implement the call traits, and no crate can give
// `DedupEq` an implementation, so the two headers are disjoint.
impl<T, F: FnMut(&T, &T) -> bool> DedupPredicate<T> for F {
    fn dedup_pair(&mut self, a: &T, b: &T) -> bool {
        self(a, b)
    }
}
fn kept<P: DedupPredicate<u8>>(mut predicate: P, values: [u8; 4]) -> u8 {
    let mut kept = 1;
    let mut index = 1;
    while index < 4 {
        if !predicate.dedup_pair(&values[index - 1], &values[index]) {
            kept += 1;
        }
        index += 1;
    }
    kept
}
fn main() {
    check(kept(DedupEq, [1, 1, 2, 2]) == 2);
    let mut calls = 0u8;
    check(kept(|a: &u8, b: &u8| {
        calls += 1;
        *a / 2 == *b / 2
    }, [1, 2, 3, 6]) == 3);
    check(calls == 3);
}

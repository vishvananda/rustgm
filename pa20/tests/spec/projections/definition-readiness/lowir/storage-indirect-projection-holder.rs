fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
trait Query {
    type Value:'static;
}
struct Surrounding(u8);
impl Query for Surrounding {
    type Value = bool;
}
// The projection is stored only behind a shared reference, so the walk over by-value fields meets none.
struct Raw<T:'static> {
    first: &'static T,
    len: usize,
}
struct Occurrences<Q: Query> {
    query: Q,
    raw: Raw<Q::Value>,
    direct: &'static Q::Value,
}
struct Holder {
    occurrences: Occurrences<Surrounding>,
    count: u32,
}
fn main() {
    const FLAG: bool = true;
    let h = Holder {
        occurrences: Occurrences {
            query: Surrounding(4),
            raw: Raw { first: &FLAG, len: 3 },
            direct: &FLAG,
        },
        count: 2,
    };
    check(h.count == 2 && h.occurrences.query.0 == 4 && h.occurrences.raw.len == 3);
    check(*h.occurrences.raw.first && *h.occurrences.direct);
}

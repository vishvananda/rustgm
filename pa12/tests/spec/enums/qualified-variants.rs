enum E {
    Unit,
    Tuple(u8),
}
const C: E = <E>::Unit;
fn main() {
    let f: fn(u8) -> E = <E>::Tuple;
    let _ = f(7);
    let _ = C;
}

struct Pair<'a, T: 'a>(&'a u8, T);

fn check<'a, 'b>(_: &'a u8, _: &'b u8) {
    let unused = |_: Pair<'a, &'b u8>| {};
}

fn main() {
    check(&1, &2);
}

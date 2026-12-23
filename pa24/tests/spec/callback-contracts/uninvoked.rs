fn check<'a>(_: &'a u8) {
    let unused = |_: &'static &'a u8| {};
}

fn main() {
    let byte = 7;
    check(&byte);
}

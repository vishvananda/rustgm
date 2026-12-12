fn traced(x: &u8) -> &u8 {
    x
}
fn read(v: &u8) -> u8 {
    *v
}
fn check(v: bool) {
    if !v {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
fn main() {
    let x = 9u8;
    let rs = (&x,);
    let f: fn(&u8) -> u8 = read;
    check(read(rs.0) == 9);
    check(f(rs.0) == 9);
    check(read(traced(rs.0)) == 9);
    check(f(traced(rs.0)) == 9);
    let mut y = 13;
    let r = &mut y;
    check(read(r) == 13);
    check(read(r) == 13);
}

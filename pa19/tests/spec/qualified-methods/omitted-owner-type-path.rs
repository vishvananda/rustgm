// `<Oid>` is a type path, so it is `Oid<3>`; only `Oid<4>` has `wide`.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

struct Oid<const N: usize = 3> {
    bytes: [u8; N],
}

impl Oid<4> {
    fn wide() -> usize {
        4
    }
}

fn main() {
    check(<Oid>::wide() == 4);
    let oid = Oid { bytes: [0; 4] };
    check(oid.bytes[0] == 0);
}

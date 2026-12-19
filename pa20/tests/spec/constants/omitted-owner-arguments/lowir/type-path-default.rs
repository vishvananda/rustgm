// `<Oid>` is a type path, so it is `Oid<3>`, which has no `MAX`.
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
    const MAX: usize = 4;
}

fn main() {
    check(<Oid>::MAX == 4);
    let oid = Oid { bytes: [0; 4] };
    check(oid.bytes[0] == 0);
}

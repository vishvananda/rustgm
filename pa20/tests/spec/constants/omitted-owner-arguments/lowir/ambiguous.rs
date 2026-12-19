// Both inherent impls apply to `Oid<_>`. The default does not choose one.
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

impl Oid {
    const MAX: usize = 3;
}

impl Oid<4> {
    const MAX: usize = 4;
}

fn main() {
    let max = Oid::MAX;
    check(max == 3);
    let oid = Oid { bytes: [0; 3] };
    check(oid.bytes[0] == 0);
}

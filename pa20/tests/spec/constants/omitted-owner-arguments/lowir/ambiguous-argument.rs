// A const argument's body is a value context too: both impls apply there.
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

struct Encoder<const M: usize> {
    bytes: [u8; M],
}

struct Parser {
    encoder: Encoder<{ Oid::MAX }>,
}

fn main() {
    let parser = Parser { encoder: Encoder { bytes: [1, 2, 3] } };
    check(parser.encoder.bytes[2] == 3);
    let oid = Oid { bytes: [0; 3] };
    check(oid.bytes[0] == 0);
}

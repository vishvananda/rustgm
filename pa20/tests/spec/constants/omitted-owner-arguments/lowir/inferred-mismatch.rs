// The selected impl makes the argument 4, so a three-byte array does not fit.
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

struct Encoder<const M: usize> {
    bytes: [u8; M],
}

struct Parser {
    encoder: Encoder<{ Oid::MAX }>,
}

fn main() {
    let parser = Parser { encoder: Encoder { bytes: [1, 2, 3] } };
    check(parser.encoder.bytes[2] == 3);
    let oid = Oid { bytes: [0; 4] };
    check(oid.bytes[0] == 0);
}

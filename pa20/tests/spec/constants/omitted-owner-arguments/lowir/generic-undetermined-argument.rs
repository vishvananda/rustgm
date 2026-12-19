// Inside a const argument, a generic impl leaves `N` undetermined too.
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

impl<const N: usize> Oid<N> {
    const LEN: usize = N;
}

struct Encoder<const M: usize> {
    bytes: [u8; M],
}

struct Parser {
    encoder: Encoder<{ Oid::LEN }>,
}

fn main() {
    let parser = Parser { encoder: Encoder { bytes: [1, 2, 3] } };
    check(parser.encoder.bytes[2] == 3);
    let oid = Oid { bytes: [0; 3] };
    check(oid.bytes[0] == 0);
}

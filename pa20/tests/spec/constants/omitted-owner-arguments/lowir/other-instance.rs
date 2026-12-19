// A value path infers the owner's arguments from the selected impl rather
// than applying defaults: `Oid::MAX` is `Oid<4>::MAX` although `N`
// defaults to 3, and `Raw::LEN` needs no default at all.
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

struct Raw<const N: usize> {
    bytes: [u8; N],
}

impl Raw<2> {
    const LEN: usize = 2;
}

struct Encoder<const M: usize> {
    bytes: [u8; M],
}

struct Parser {
    encoder: Encoder<{ Oid::MAX }>,
    raw: Encoder<{ Raw::LEN }>,
}

type Four = Oid<4>;

fn main() {
    let parser = Parser { encoder: Encoder { bytes: [0, 0, 0, 9] }, raw: Encoder { bytes: [5, 6] } };
    check(parser.encoder.bytes[3] == 9);
    check(parser.raw.bytes[1] == 6);
    check(Oid::MAX == 4);
    check(Raw::LEN == 2);
    check(Four::MAX == 4);
    let oid = Oid { bytes: [1; 4] };
    let raw = Raw { bytes: [2; 2] };
    check(oid.bytes[3] + raw.bytes[1] == 3);
}

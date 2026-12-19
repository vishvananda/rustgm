// The value path `Oid::MAX` leaves `N` open. The only inherent impl with
// `MAX` is for `Oid<3>`, so it fixes `N` in the field's const argument, a
// repeat length and an expression. The alias and `<Oid>` are type paths
// and use the default.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

const DEFAULT: usize = 3;

struct Oid<const N: usize = DEFAULT> {
    bytes: [u8; N],
}

impl Oid {
    const MAX: usize = DEFAULT;
}

struct Encoder<const M: usize> {
    bytes: [u8; M],
}

struct Parser {
    encoder: Encoder<{ Oid::MAX }>,
}

type Alias = Oid;

fn main() {
    let parser = Parser { encoder: Encoder { bytes: [1, 2, 3] } };
    check(parser.encoder.bytes[2] == 3);
    let max = Oid::MAX;
    check(max == 3);
    check(Alias::MAX == 3);
    check(<Oid>::MAX == 3);
    let oid = Oid { bytes: [7; Oid::MAX] };
    check(oid.bytes[2] == 7);
}

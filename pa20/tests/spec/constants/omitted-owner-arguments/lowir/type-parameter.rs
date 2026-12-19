// An omitted type argument is open in a value path as well: the impl for
// `W<u16>` fixes `T` although it defaults to `u8`.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

struct W<T = u8> {
    value: T,
}

impl W<u16> {
    const SIZE: usize = 2;
}

struct Encoder<const M: usize> {
    bytes: [u8; M],
}

struct Parser {
    encoder: Encoder<{ W::SIZE }>,
}

fn main() {
    let parser = Parser { encoder: Encoder { bytes: [4, 5] } };
    check(parser.encoder.bytes[1] == 5);
    check(W::SIZE == 2);
    let w = W { value: 300u16 };
    check(w.value == 300);
}

// A type path to `Raw` must supply `N`, which has no default.
fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

struct Raw<const N: usize> {
    bytes: [u8; N],
}

impl Raw<2> {
    const LEN: usize = 2;
}

fn main() {
    check(<Raw>::LEN == 2);
    let raw = Raw { bytes: [0; 2] };
    check(raw.bytes[0] == 0);
}

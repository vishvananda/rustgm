// The generic impl applies to every `Oid<N>` and fixes nothing, and the
// default does not decide `N` in a value path.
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

fn main() {
    let len = Oid::LEN;
    check(len == 3);
    let oid = Oid { bytes: [0; 3] };
    check(oid.bytes[0] == 0);
}

// A value path leaves `N` open; the one inherent impl with the function fixes
// it, even the non-default instance `Oid<4>`, for a call and a function value.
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
    fn first(self) -> u8 {
        self.bytes[0]
    }

    fn max() -> usize {
        3
    }
}

impl Oid<4> {
    fn wide() -> usize {
        4
    }
}

fn main() {
    check(Oid::max() == 3);
    check(Oid::wide() == 4);
    let max = Oid::max;
    check(max() == 3);
    check(Oid::first(Oid { bytes: [5, 6, 7] }) == 5);
}

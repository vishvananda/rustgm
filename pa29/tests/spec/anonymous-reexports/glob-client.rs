use narrow::prelude::*;

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(zero: u8) -> u8 {
    1 / zero
}

fn main() {
    check(300u32.truncate() == 44);
    check(300u32.shorten() == 44);
    check(7u8.widen() == 7);
}

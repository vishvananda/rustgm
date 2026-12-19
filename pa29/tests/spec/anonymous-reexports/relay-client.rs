use relay::prelude::*;

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(zero: u8) -> u8 {
    1 / zero
}

fn main() {
    check(812u32.truncate() == 44);
    check(3u8.widen() == 3);
}

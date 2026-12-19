use narrow::nested::*;

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(zero: u8) -> u8 {
    1 / zero
}

fn main() {
    check(556u32.shorten() == 44);
    check(9u8.widen() == 9);
}

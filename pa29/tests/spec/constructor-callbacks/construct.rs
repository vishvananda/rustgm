extern crate wrappers;

fn main() {
    let make = wrappers::CODE;
    let wrap = wrappers::WRAP;
    if make(41).0 + wrap(1).0 != 42 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

const fn inverse(x: u8) -> u8 {
    12 / x
}

const fn first(table: &'static [u8]) -> u8 {
    table[0]
}

const BAD: u8 = first(&[inverse(0)]);

fn main() {
    let _ = BAD;
}

const fn double(x: u8) -> u8 {
    2 * x
}

fn first(table: &'static [u8]) -> u8 {
    table[0]
}

fn main() {
    let _ = first(&[double(3)]);
}

extern crate rows;

enum Mark<'a> {
    Digit(&'a u8),
    Gap,
}

fn main() {
    let _: &[Mark<'_>] = rows::ROWS[1].marks;
}

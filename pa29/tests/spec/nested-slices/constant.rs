extern crate numbers;
const LAST: u8 = match numbers::SET.0[0] {
    numbers::Group::Rows(rows) => *rows[1][1],
    numbers::Group::Any => 0,
};
fn main() {
    let _ = 1 / ((LAST == 3) as u32);
}

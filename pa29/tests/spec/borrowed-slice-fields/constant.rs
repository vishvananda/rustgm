extern crate markers;
extern crate rows;

const LAST: u8 = match rows::ROWS[1].marks[2] {
    markers::Mark::Gap => 0,
    markers::Mark::Digit(n) => *n,
};

fn main() {
    let _ = 1 / ((LAST == 1) as u32);
}

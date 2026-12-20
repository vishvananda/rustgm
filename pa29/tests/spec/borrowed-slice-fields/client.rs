extern crate markers;
extern crate rows;
use markers::Mark;

fn value(mark: Mark<'_>) -> u8 {
    match mark {
        Mark::Gap => 0,
        Mark::Digit(n) => *n,
    }
}

fn main() {
    let left = rows::ROWS[0].marks;
    let right = rows::ROWS[1].marks;
    let passed =
        value(left[0]) == 4 && value(left[1]) == 0 && value(right[1]) == 8 && value(right[2]) == 1;
    let _ = 1 / (passed as u32);
}

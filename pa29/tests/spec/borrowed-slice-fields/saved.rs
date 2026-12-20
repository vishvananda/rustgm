extern crate markers;
extern crate rows;

fn main() {
    let n = match rows::saved()[0].marks[0] {
        markers::Mark::Gap => 0,
        markers::Mark::Digit(n) => *n,
    };
    let _ = 1 / ((n == 7) as u32);
}

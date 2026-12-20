extern crate markers;
extern crate rows;

fn main() {
    let target: &mut [markers::Mark<'_>] = rows::ROWS[0].marks;
    target[0] = markers::Mark::Gap;
}

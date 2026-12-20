extern crate arrays;
fn main() {
    let passed = match arrays::SET.0[0] {
        arrays::Group::Rows(rows) => *rows[0][0] == 1 && *rows[1][1] == 4,
        arrays::Group::Any => false,
    };
    let _ = 1 / (passed as u32);
}

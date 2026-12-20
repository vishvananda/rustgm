extern crate pairs;
fn main() {
    let passed = match pairs::SET.0[0] {
        pairs::Group::Rows(rows) => {
            *rows[0].0 == 1 && rows[0].1 == 2 && *rows[1].0 == 3 && rows[1].1 == 4
        }
        pairs::Group::Any => false,
    };
    let _ = 1 / (passed as u32);
}

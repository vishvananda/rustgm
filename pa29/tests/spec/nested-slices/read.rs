extern crate words;
fn main() {
    let passed = match words::SET.0[0] {
        words::Group::Rows(rows) => {
            rows.len() == 2
                && rows[0].len() == 1
                && rows[1].len() == 2
                && match rows[0][0] {
                    "red" => true,
                    _ => false,
                }
                && match rows[1][0] {
                    "green" => true,
                    _ => false,
                }
                && match rows[1][1] {
                    "blue" => true,
                    _ => false,
                }
        }
        words::Group::Any => false,
    };
    let _ = 1 / (passed as u32);
}

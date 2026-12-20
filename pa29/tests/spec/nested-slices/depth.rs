extern crate deep;
fn main() {
    let passed = match deep::SET.0[0] {
        deep::Group::Rows(rows) => {
            (match rows[0][1][0] {
                "green" => true,
                _ => false,
            }) && (match rows[1][0][0] {
                "pink" => true,
                _ => false,
            })
        }
        deep::Group::Any => false,
    };
    let _ = 1 / (passed as u32);
}

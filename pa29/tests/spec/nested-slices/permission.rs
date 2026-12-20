extern crate numbers;
fn main() {
    match numbers::SET.0[0] {
        numbers::Group::Rows(rows) => {
            let _: &mut [&u8] = rows[1];
        }
        numbers::Group::Any => {}
    }
}

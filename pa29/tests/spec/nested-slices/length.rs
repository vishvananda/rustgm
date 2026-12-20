extern crate arrays;
fn main() {
    match arrays::SET.0[0] {
        arrays::Group::Rows(rows) => {
            let _: &[&u8; 3] = rows[0];
        }
        arrays::Group::Any => {}
    }
}

macro_rules! empty { () => {} }
macro_rules! value { () => { 12u8 } }

fn main() {
    let _: u8 = {
        value!{};
        empty!{}
    };
}

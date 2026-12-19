macro_rules! named {
    ($value:expr) => {
        unsafe extern "C" {
            #[link_name = $value]
            safe fn imported(x: i32) -> i32;
        }
    };
}
named!(1 + 2);
fn main() { let _ = imported(1); }

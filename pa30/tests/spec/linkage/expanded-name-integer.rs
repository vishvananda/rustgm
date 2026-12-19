unsafe extern "C" {
    #[link_name = line!()]
    safe fn imported(x: i32) -> i32;
}
fn main() { let _ = imported(1); }

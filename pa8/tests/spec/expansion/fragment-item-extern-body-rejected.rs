macro_rules! item { ($i:item) => { $i }; }
unsafe extern "C" {
    item!(fn abs(value: i32) -> i32 { value });
}
fn main() {}

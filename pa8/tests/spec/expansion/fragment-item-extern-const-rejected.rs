macro_rules! item { ($i:item) => { $i }; }
unsafe extern "C" {
    item!(const LIMIT: u8;);
}
fn main() {}

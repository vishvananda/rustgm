macro_rules! item { ($i:item) => { $i }; }
fn main() {
    item!(fn missing() -> u8;);
}

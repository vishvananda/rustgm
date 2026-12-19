macro_rules! item { ($i:item) => { $i }; }
item!(fn missing(value: i32) -> i32;);
fn main() {}

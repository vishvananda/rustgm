macro_rules! item { ($i:item) => { $i }; }
unsafe extern "C" {
    item!(static environ: u8 = 1;);
}
fn main() {}

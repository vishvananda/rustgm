mod graph {
    macro_rules! restricted { ($p:path) => { pub(in $p) struct Inner; }; }
    pub mod deep { restricted!(crate::graph<u8>); }
}
fn main() {}

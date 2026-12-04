macro_rules! root { () => { introspect::describe!($crate::x) } }
const OUT: &str = root!();

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

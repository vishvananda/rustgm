macro_rules! forward { ($e:expr, $t:ty, $i:ident, $l:lifetime, $tt:tt) => { introspect::describe!($e; $t; $i; $l; $tt) } }
const OUT: &str = forward!(1 + 2, Vec<u8>, name, 'a, +);

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

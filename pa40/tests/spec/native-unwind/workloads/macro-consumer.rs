const OUT: &str = pa40_macro::caught_panic!();

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

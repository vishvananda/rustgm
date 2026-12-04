const OUT: &str = introspect::construct!();

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

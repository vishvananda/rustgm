const OUT: &str = introspect::literal_parsing!();

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

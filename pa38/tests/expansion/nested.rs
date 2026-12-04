const OUT: &str = isolation::nested!();

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

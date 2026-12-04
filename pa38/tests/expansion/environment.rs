const OUT: &str = isolation::environment!();

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

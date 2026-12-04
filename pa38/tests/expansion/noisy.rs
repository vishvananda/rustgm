const OUT: &str = isolation::noisy!();

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

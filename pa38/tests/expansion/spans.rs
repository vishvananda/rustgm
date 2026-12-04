const OUT: &str = introspect::spans!(first + middle
    last);

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

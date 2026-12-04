introspect::echo! { const OUT: &str = stringify!(a+b {x} (y)z); }

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

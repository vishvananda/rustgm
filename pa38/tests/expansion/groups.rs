const OUT: &str = introspect::describe!({ a } [b] (c) {a}(d)[e]{});

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

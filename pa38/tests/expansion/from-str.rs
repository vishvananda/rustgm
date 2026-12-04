const OUT: &str = introspect::describe_str!("a+b c :: d /// doc\n e 'f g!(h) {i} -1");

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

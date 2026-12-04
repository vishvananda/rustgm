const OUT: &str = introspect::describe!(a+b a + b a+=b -> :: ..= ... x.0 #[a] #!c $d);

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

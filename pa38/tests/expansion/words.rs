const OUT: &str = introspect::describe!('a 'static r#type _ self Self r#fn x_);

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

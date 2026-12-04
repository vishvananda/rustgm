const OUT: &str = introspect::describe!('c' b'x' "s" r#"raw"# b"bs" br"x" c"c" 1u8 0x1F 1.5 1e10 "a\"b" '\n' 1_000i64);

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", OUT);
}

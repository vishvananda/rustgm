#[macro_use(describe)]
extern crate introspect as tools;

mod inner {
    pub const OUT: &str = describe!(item(42));
}

#[cfg(rustc_oracle)]
fn main() {
    print!("{}", inner::OUT);
}

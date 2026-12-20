#[macro_use]
extern crate probe;

mod inner {
    #[derive(Describe)]
    #[describe(whole)]
    struct Record {
        #[describe(field)]
        value: u8,
    }

    #[stamp(inner)]
    fn check() {}

    #[cfg(rustc_oracle)]
    pub fn show() {
        println!("{}", DESCRIBE_RECORD);
        println!("{}", STAMP_INNER);
    }
}

#[cfg(rustc_oracle)]
fn main() {
    inner::show();
}

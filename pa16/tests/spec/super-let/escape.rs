#![feature(super_let)]

fn observe(_: &u8) {}

fn main() {
    let escaped;
    {
        escaped = {
            super let value = 9u8;
            &value
        };
    }
    observe(escaped);
}

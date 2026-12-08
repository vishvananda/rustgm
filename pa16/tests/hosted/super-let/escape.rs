#![feature(super_let)]

fn main() {
    let escaped;
    {
        escaped = {
            super let value = 9;
            &value
        };
    }
    assert_eq!(*escaped, 9);
}

// A leading `::` starts at the crate root, not at the enclosing module.
mod m {
    pub fn inner() -> u8 {
        1
    }

    pub fn f() -> u8 {
        ::inner()
    }
}

fn main() {
    let _ = m::f();
}

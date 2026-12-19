// The 2015 crate root holds the injected `std` but not `core`: without
// an `extern crate core` item, `::core` names nothing.
mod m {
    pub fn f() -> ::core::cmp::Ordering {
        1u8.cmp(&2)
    }
}

fn main() {
    let _ = m::f();
}

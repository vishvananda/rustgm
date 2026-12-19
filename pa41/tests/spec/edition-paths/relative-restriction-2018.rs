// From 2018 a restriction path must start with `crate`, `self` or
// `super`.
mod m {
    pub mod n {
        pub(in m) fn g() -> u8 {
            4
        }
    }

    pub fn f() -> u8 {
        n::g()
    }
}

fn main() {
    let _ = m::f();
}

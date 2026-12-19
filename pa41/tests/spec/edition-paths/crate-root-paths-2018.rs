// Before 2018 a leading `::` names the crate root, as `crate::` does:
// in expressions, types, patterns, imports, macro paths and visibility
// restrictions. The root holds its `extern crate` items and the injected
// `std`. A restriction path without `crate`, `self` or `super` is also
// crate-relative. From 2018 the head of `::name` must be a crate.
extern crate core as k;

struct Unit;
struct Pair(u8, u8);

fn helper() -> u8 {
    3
}

#[macro_export]
macro_rules! seven {
    () => {
        7u8
    };
}

mod decode {
    pub fn stream(x: u8) -> u8 {
        x + 1
    }
}
pub use decode::stream;

mod m {
    use ::helper as h;

    pub mod n {
        pub(in ::m) fn g() -> u8 {
            4
        }
        pub(in m) const K: u8 = 5;
    }

    pub fn total() -> u8 {
        let _: ::Unit = ::Unit;
        let ::Pair(a, b) = ::Pair(1, 2);
        ::helper() + h() + ::m::n::g() + ::m::n::K + ::stream(a) + b + ::seven!()
    }

    pub fn order() -> ::k::cmp::Ordering {
        1u8.cmp(&2)
    }

    pub fn reverse() -> ::std::cmp::Ordering {
        2u8.cmp(&1)
    }
}

unsafe extern "C" {
    fn abort() -> !;
}

fn main() {
    if m::total() != 26 {
        unsafe { abort() }
    }
    match (m::order(), m::reverse()) {
        (::std::cmp::Ordering::Less, ::k::cmp::Ordering::Greater) => {}
        _ => unsafe { abort() },
    }
}

#![feature(stdarch_x86_rtm)]

fn main() {
    let value = unsafe { std::arch::x86_64::_xtest() };
    std::hint::black_box(value);
}

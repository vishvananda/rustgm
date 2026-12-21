#![no_std]
#![no_main]
#![recursion_limit = "32"]
macro_rules! descend {
    () => { 0 };
    ($head:tt $($rest:tt)*) => { 1 + descend!($($rest)*) };
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo<'_>) -> ! {
    loop {}
}

#[unsafe(no_mangle)]
pub extern "C" fn main() -> i32 {
    descend!(a b c d e f g h i j k l) - 12
}

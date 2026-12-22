trait Check {}
impl Check for extern "C" fn(u8) -> bool {}
impl Check for unsafe fn(u8) -> bool {}
impl Check for fn(u8, u8) -> bool {}
impl Check for fn(u8) -> u16 {}
impl Check for fn(u16) -> bool {}
impl<F: FnMut(u8) -> bool> Check for F {}

fn main() {}

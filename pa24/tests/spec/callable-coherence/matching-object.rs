trait Check {}

impl Check for &dyn Fn(u8) -> bool {}
impl<F: FnMut(u8) -> bool> Check for F {}

fn main() {}

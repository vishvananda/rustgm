trait Check {}
trait Print {}

impl Check for &dyn Print {}
impl Check for &mut dyn FnMut(u8) -> bool {}
impl<F: Fn(u8) -> bool> Check for F {}

fn main() {}

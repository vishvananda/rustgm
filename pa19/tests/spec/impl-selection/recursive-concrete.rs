trait Left {}
trait Right {}
impl<T: Left> Right for T {}
impl Left for i32 {}
fn demand<T: Left>(_: T) {}
fn main() { demand(4); }

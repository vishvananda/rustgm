trait Left {}
trait Right {}
impl<T: Left> Right for T {}
impl<T: Right> Left for T {}
fn demand<T: Left>(_: T) {}
fn main() { demand(4i32); }

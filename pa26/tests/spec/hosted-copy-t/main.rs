#[derive(Clone)]
struct Wrap<T>(T);
impl<T: Copy> Copy for Wrap<T> {}
fn main() {}

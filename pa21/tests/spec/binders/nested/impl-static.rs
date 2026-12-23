trait Read<'a> {}
struct Window<T: for<'a> Read<'a>>(T);
trait Mark {}

impl Read<'static> for u8 {}
impl Mark for Option<Window<u8>> {}

fn main() {}

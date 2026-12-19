pub struct Code(pub u8);
pub struct Wrapper<T>(pub T);

pub const CODE: fn(u8) -> Code = Code;
pub const WRAP: fn(u8) -> Wrapper<u8> = Wrapper;

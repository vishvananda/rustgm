use provider::*;
mod inner { pub const N: u8 = crate::compat::value!(); }
const _: u8 = value!();
mod local {
    use provider::*;
    mod compat { pub(crate) use crate::other as value; }
    const _: bool = self::compat::value!();
}
#[macro_export]
macro_rules! other { () => {true}; }

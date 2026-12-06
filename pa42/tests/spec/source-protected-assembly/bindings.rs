#[lang = "freeze"]
pub unsafe auto trait Freeze {}

#[lang = "drop"]
#[rustc_const_unstable(feature = "const_destruct", issue = "133214")]
pub const trait Drop {
    fn drop(&mut self);
}

impl Clone for i32 {
    fn clone(&self) -> Self { *self }
}
impl Copy for i32 {}

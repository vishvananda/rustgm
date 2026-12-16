// Appended to PA31's declared-intrinsic provider. The identity fallback
// distinguishes checking the body from actually implementing rotations.
#[rustc_intrinsic]
pub const fn rotate_left<T: Copy>(x: T, _shift: u32) -> T {
    x
}
#[rustc_intrinsic]
pub const fn rotate_right<T: Copy>(x: T, _shift: u32) -> T {
    x
}

impl Clone for i8 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for i8 {}
impl Clone for u128 {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for u128 {}

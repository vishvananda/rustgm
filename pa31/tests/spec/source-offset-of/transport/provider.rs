// Authored provider appended to the unchanged original macro and intrinsic prefix.
#[lang = "legacy_receiver"]
pub trait LegacyReceiver: PointeeSized {}
impl<T: PointeeSized> LegacyReceiver for &T {}
#[lang = "clone"]
pub trait Clone: Sized {
    #[lang = "clone_fn"]
    fn clone(&self) -> Self;
}
#[lang = "copy"]
pub trait Copy: Clone {}
impl Clone for usize {
    fn clone(&self) -> Self {
        *self
    }
}
impl Copy for usize {}

#[repr(C)]
pub struct Inner<T> {
    pub lead: u16,
    pub value: T,
}

#[repr(C)]
pub struct Product<T> {
    pub tag: u8,
    pub inner: Inner<T>,
    pub end: u8,
}

#[rustc_const_unstable(feature = "offset_provider", issue = "none")]
pub const fn nested<T>() -> usize {
    offset_of!(Product<T>, inner.value)
}

pub fn nested_runtime<T>() -> usize {
    offset_of!(Product<T>, inner.value)
}

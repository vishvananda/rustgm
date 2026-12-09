// Authored provider appended to the unchanged original macro and intrinsic prefix.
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

pub const fn nested<T>() -> usize {
    offset_of!(Product<T>, inner.value)
}

pub fn nested_runtime<T>() -> usize {
    offset_of!(Product<T>, inner.value)
}

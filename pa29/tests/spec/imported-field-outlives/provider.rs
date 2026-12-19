// `T: Flags` implies `T: Base`, and so `T: 'static`, which the field
// `Names<T>` requires. This crate proves `Equal`'s fields once.
pub trait Base: 'static {
    fn bits(&self) -> u8;
}

pub trait Flags: Base {}

pub struct Names<B: 'static> {
    pub flags: &'static [B],
    pub index: usize,
}

pub struct Equal<T: Flags> {
    pub inner: Names<T>,
    pub bits: u8,
}

impl Base for u8 {
    fn bits(&self) -> u8 {
        *self
    }
}

impl Flags for u8 {}

pub fn equal<T: Flags>(flags: &'static [T], index: usize) -> Equal<T> {
    let bits = flags[index].bits();
    Equal {
        inner: Names { flags, index },
        bits,
    }
}

use std::marker::PhantomData;

#[repr(transparent)]
pub struct ZeroSlice<T> {
    _marker: PhantomData<T>,
    bytes: [u8],
}

impl<T> ZeroSlice<T> {
    pub const fn from_bytes(bytes: &[u8]) -> &Self {
        // SAFETY: ZeroSlice<T> is #[repr(transparent)] over [u8].
        unsafe { &*(bytes as *const [u8] as *const Self) }
    }

    pub const fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    pub const fn len(&self) -> usize {
        self.bytes.len()
    }
}

pub const EMPTY: &ZeroSlice<u16> = ZeroSlice::from_bytes(&[]);
pub const DATA: &ZeroSlice<u16> = ZeroSlice::from_bytes(&[10, 20, 30, 40]);

pub struct Holder<T>(pub T);

pub const HOLDER: &Holder<u32> = &Holder(99);

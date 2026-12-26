use std::marker::PhantomData;

// Generic ?Sized #[repr(transparent)] pointer transmute (rancor).
#[repr(transparent)]
struct TransparentWrap<T: ?Sized>(T);

fn wrap_ref<T: ?Sized>(value: &T) -> &TransparentWrap<T> {
    // SAFETY: TransparentWrap<T> has the exact layout and metadata of T.
    unsafe { &*std::mem::transmute::<*const T, *const TransparentWrap<T>>(value as *const T) }
}

// Multi-field #[repr(transparent)] unsized DST with ZST marker + [u8] tail
// (icu_collections / icu_properties ZeroSlice/VarZeroSlice).
#[repr(transparent)]
struct ByteSlice<T> {
    _marker: PhantomData<T>,
    bytes: [u8],
}

impl<T> ByteSlice<T> {
    const fn from_bytes(bytes: &[u8]) -> &Self {
        // SAFETY: ByteSlice<T> is #[repr(transparent)] over [u8].
        unsafe { &*(bytes as *const [u8] as *const Self) }
    }

    const fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    const fn len(&self) -> usize {
        self.bytes.len()
    }
}

const STATIC_SLICE: &ByteSlice<u16> = ByteSlice::from_bytes(&[10, 20, 30, 40]);
const STATIC_LEN: usize = STATIC_SLICE.len();
const STATIC_FIRST: u8 = STATIC_SLICE.as_bytes()[0];
const STATIC_LAST: u8 = STATIC_SLICE.as_bytes()[3];

#[cfg(bad_transmute)]
fn bad_wrap_ptr<T: ?Sized>(p: *const T) -> *const u8 {
    unsafe { std::mem::transmute::<*const T, *const u8>(p) }
}

fn main() {
    let text: &str = "hello";
    let wrapped_str = wrap_ref(text);
    let arr: &[u8] = &[1, 2, 3];
    let wrapped_slice = wrap_ref(arr);
    let num: u32 = 99;
    let wrapped_num = wrap_ref(&num);

    assert_eq!(&wrapped_str.0, "hello");
    assert_eq!(&wrapped_slice.0, &[1, 2, 3]);
    assert_eq!(wrapped_num.0, 99);
    assert_eq!(STATIC_LEN, 4);
    assert_eq!(STATIC_FIRST, 10);
    assert_eq!(STATIC_LAST, 40);
    assert_eq!(STATIC_SLICE.as_bytes(), &[10, 20, 30, 40]);

    println!(
        "{} {} {} {} {} {}",
        &wrapped_str.0,
        wrapped_slice.0.len(),
        wrapped_num.0,
        STATIC_LEN,
        STATIC_FIRST,
        STATIC_LAST
    );
}

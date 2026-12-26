use core::ptr::NonNull;
use core::slice;

const A: [u8; 2] = [3, 7];
const A2: [[u8; 2]; 2] = [[1, 2], [3, 4]];
const S: &[u8] = &[10, 20, 30, 40];
const Z: [(); 2] = [(), ()];
const BIG_STR: &str = "abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789abcdefghijklmnopqrstuvwxyz";
const BIG_REP: [u8; 100_000] = [0x5a; 100_000];

const ARR_PTR: u8 = unsafe { slice::from_raw_parts(&A as *const [u8; 2], 1)[0][1] };
const NESTED: u8 = unsafe { slice::from_raw_parts(A2.as_ptr().add(1), 1)[0][1] };
const SUBSLICE: u8 = unsafe { slice::from_raw_parts(S.as_ptr().add(1), 2)[1] };
const ONE_PAST_EMPTY: usize = unsafe { slice::from_raw_parts(A.as_ptr().add(2), 0).len() };
const WRAP_BACK: u8 = unsafe { *A.as_ptr().wrapping_sub(3).wrapping_add(4) };
const ZST_LEN: usize = unsafe { slice::from_raw_parts(Z.as_ptr().add(17), 4).len() };
const STR_FIRST_LAST: (u8, u8) = unsafe {
    let p = BIG_STR.as_bytes().as_ptr();
    (*p, *p.add(BIG_STR.len() - 1))
};
const REP_ENDS: (u8, u8) = unsafe {
    let p = BIG_REP.as_ptr();
    (*p, *p.add(99_999))
};

#[repr(transparent)]
struct Ule2([u8; 2]);

const fn from_bytes(bytes: &[u8]) -> NonNull<[Ule2]> {
    let sl = unsafe { slice::from_raw_parts(bytes.as_ptr() as *const Ule2, bytes.len() / 2) };
    unsafe { NonNull::new_unchecked(sl as *const [Ule2] as *mut [Ule2]) }
}

const fn slice_len(p: NonNull<[Ule2]>) -> usize {
    unsafe { &*(p.as_ptr() as *const [Ule2]) }.len()
}

const BYTES: &[u8] = b"\x01\x02\x03\x04\x05\x06";
const ULE_SLICE: &[Ule2] = unsafe { slice::from_raw_parts(BYTES.as_ptr() as *const Ule2, BYTES.len() / 2) };
const ULE_BYTE: u8 = ULE_SLICE[1].0[1];
const V: NonNull<[Ule2]> = from_bytes(BYTES);
const _: () = assert!(slice_len(V) == 3);

#[repr(u8)]
#[derive(Copy, Clone)]
enum AsciiByte { B0 = 0, S = b's', D = b'd' }

const fn first_ascii() -> usize {
    let a = [AsciiByte::S, AsciiByte::D];
    let b: &[u8; 2] = unsafe { &*(a.as_ptr() as *const [u8; 2]) };
    b[0] as usize
}

const ASCII_ARR: [u8; first_ascii()] = [1; first_ascii()];

#[cfg(oob_read)]
const BAD_OOB: u8 = unsafe { *A.as_ptr().wrapping_add(5) };

#[cfg(one_past_read)]
const BAD_ONE_PAST: u8 = unsafe { *A.as_ptr().add(2) };

fn main() {
    println!("{} {} {} {} {} {} {} {} {} {} {} {} {}",
        ARR_PTR, NESTED, SUBSLICE, ONE_PAST_EMPTY, WRAP_BACK, ZST_LEN,
        STR_FIRST_LAST.0, STR_FIRST_LAST.1, REP_ENDS.0, REP_ENDS.1,
        ULE_BYTE, slice_len(V), ASCII_ARR.len());
}

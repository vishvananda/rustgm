// Predeclared output: 8 45 31 23 3 11
#[repr(C, packed)]
struct Payload {
    byte: u8,
    word: u16,
}

unsafe extern "C" {
    fn report(a: u32, b: u32, c: u32, d: u32, length: usize, last: u8);
}

fn main() {
    let mut payload = Payload { byte: 8, word: 45 };
    let replace: unsafe fn(*mut Payload, Payload) = core::ptr::write_volatile::<Payload>;
    let first = unsafe { core::ptr::read_volatile(&raw const payload) };
    unsafe { replace(&raw mut payload, Payload { byte: 31, word: 23 }); }
    let second = unsafe { core::ptr::read_volatile(&raw const payload) };
    let one = [2u8];
    let three = [4u8, 8, 11];
    let mut slice: &[u8] = &one;
    unsafe { core::ptr::write_volatile(&raw mut slice, &three); }
    let loaded = unsafe { core::ptr::read_volatile(&raw const slice) };
    unsafe {
        report(first.byte as u32, first.word as u32, second.byte as u32,
               second.word as u32, loaded.len(), loaded[2]);
    }
}

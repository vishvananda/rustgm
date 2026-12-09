use std::slice;

#[repr(C, align(8))]
struct Frozen {
    bytes: [u8; 8],
    words: &'static [u16],
}

static FROZEN: Frozen = Frozen {
    bytes: [0x22, 0x11, 0x10, 0x05, 0xcd, 0xab, 0x0b, 0x00],
    words: unsafe {
        let from = if cfg!(reject_misaligned) { 1 } else { 2 };
        let count = if cfg!(reject_wide) {
            20
        } else if cfg!(reject_word) {
            5
        } else {
            3
        };
        let start = (&raw const FROZEN.bytes).cast::<u8>().add(from);
        slice::from_raw_parts(start.cast::<u16>(), count)
    },
};

#[cfg(reject_word)]
const _: u16 = FROZEN.words[3];

#[repr(align(4))]
struct Backing([u8; 8]);

const fn change_backing() -> (u8, u8, u8, u8, u16) {
    let mut store = Backing([1, 2, 3, 4, 5, 6, 7, 8]);
    let pointer = (&raw mut store.0).cast::<u8>();
    let words = unsafe { slice::from_raw_parts_mut(pointer.cast::<u16>(), 4) };
    words[1] = 0xabcd;
    let next = words[2];
    (store.0[1], store.0[2], store.0[3], store.0[4], next)
}

const CHANGED: (u8, u8, u8, u8, u16) = change_backing();
static EMPTY: &[u16] = unsafe { slice::from_raw_parts(16 as *const u16, 0) };
static UNITS: &[()] = unsafe { slice::from_raw_parts(32 as *const (), 5) };

fn main() {
    let words = FROZEN.words;
    let same = words.as_ptr().cast::<u8>() == unsafe { FROZEN.bytes.as_ptr().add(2) };
    let details = match words {
        [head, rest @ ..] => (*head, rest.len(), rest[0], rest[1]),
        _ => (0, 0, 0, 0),
    };
    println!(
        "{} {} {} {} {}",
        details.0, details.1, details.2, details.3, same
    );
    println!(
        "{} {} {} {} {}",
        CHANGED.0, CHANGED.1, CHANGED.2, CHANGED.3, CHANGED.4
    );
    println!(
        "{} {} {} {}",
        EMPTY.as_ptr() as usize,
        EMPTY.len(),
        UNITS.as_ptr() as usize,
        UNITS.len()
    );
}

#[derive(Clone, Copy)]
struct Words {
    pointer: *const u8,
    length: usize,
}

union Slot {
    words: Words,
    number: usize,
}

static SLOT: Slot = Slot { number: 0 };

fn main() {
    let _ = unsafe { SLOT.number };
}

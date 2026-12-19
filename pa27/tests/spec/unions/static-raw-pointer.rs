union Word {
    pointer: *const u8,
    number: usize,
}

static WORD: Word = Word { number: 0 };

fn main() {
    let _ = unsafe { WORD.number };
}

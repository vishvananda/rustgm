#[inline(never)]
fn replace_byte(word: &mut u32, index: usize, value: u8) {
    assert!(index < 4);
    let bytes = (&raw mut *word).cast::<u8>();
    // The entire word is initialized, every bit pattern is valid for u32,
    // and the exclusive borrow covers the selected byte.
    unsafe { bytes.add(index).write(value) }
}

#[inline(never)]
fn advance(seed: u32, mut word: u32, steps: u32) -> (u32, u32) {
    let mut carried = seed;
    let mut i = 0;
    while i < steps {
        let byte = if i % 2 == 0 { carried + 1 } else { seed };
        replace_byte(&mut word, i as usize, byte as u8);
        carried = byte + i;
        i += 1;
    }
    (word, carried)
}

#[derive(Clone, Copy)]
struct Label(u32);

#[inline(never)]
fn copies(mut label: Label) -> (Label, Label) {
    let before = label;
    replace_byte(&mut label.0, 1, 0xab);
    let after = label;
    replace_byte(&mut label.0, 3, 0xcd);
    assert_eq!(label.0, 0xcd22ab44);
    (before, after)
}

fn main() {
    let seed = 7;
    let word = 0x11223344;
    let (before, after) = copies(Label(word));
    assert_eq!(before.0, word);
    assert_eq!(after.0, 0x1122ab44);

    assert_eq!(advance(seed, word, 0), (word, 7));
    assert_eq!(advance(seed, word, 1), (0x11223308, 8));
    assert_eq!(advance(seed, word, 2), (0x11220708, 8));
    assert_eq!(advance(seed, word, 3), (0x11090708, 11));
    assert_eq!(advance(seed, word, 4), (0x07090708, 10));
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Word(u64);

#[inline(never)]
extern "C" fn bump(word: Word) -> Word {
    Word(word.0 + 1)
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Pair(u64, u64);

#[repr(C)]
#[derive(Clone, Copy)]
struct Frame {
    sides: [Pair; 2],
    count: u64,
}

#[inline(never)]
extern "C" fn update(mut frame: Frame, increment: Pair) -> Frame {
    let old = frame.sides[0];
    frame.sides[0] = frame.sides[1];
    frame.sides[1] = Pair(old.0 + increment.0, old.1 + increment.1);
    frame.count += 1;
    frame
}

#[inline(never)]
fn change(pair: &mut Pair) {
    pair.0 += 100;
}

// Both ends are Rust functions using the target's C calling convention.
#[allow(improper_ctypes_definitions)]
#[unsafe(no_mangle)]
#[inline(never)]
pub extern "C" fn advance(row: &[u32], step: (u32, u8), weights: [f32; 2]) -> (&[u32], f32) {
    let start = step.1 as usize;
    let score = (row[0] + step.0) as f32 * weights[0] + weights[1];
    (&row[start..], score)
}

fn main() {
    let row = [7u32, 13, 21, 34];
    let (tail, score) = advance(&row, (3, 2), [0.5, 1.25]);
    assert_eq!(tail.as_ptr(), row[2..].as_ptr());
    assert_eq!(tail, &[21, 34]);
    assert_eq!(score, 6.25);

    let word = Word(10);
    assert_eq!(bump(word).0, 11);
    assert_eq!(word.0, 10);
    let input = Frame {
        sides: [Pair(10, 11), Pair(20, 21)],
        count: 0,
    };
    let mut left = update(input, input.sides[0]);
    let right = update(left, left.sides[1]);
    change(&mut left.sides[0]);

    assert_eq!(input.count, 0);
    assert_eq!((input.sides[0].0, input.sides[1].1), (10, 21));
    assert_eq!(left.count, 1);
    assert_eq!((left.sides[0].0, left.sides[1].1), (120, 22));
    assert_eq!(right.count, 2);
    assert_eq!((right.sides[0].0, right.sides[0].1), (20, 22));
    assert_eq!((right.sides[1].0, right.sides[1].1), (40, 43));
}

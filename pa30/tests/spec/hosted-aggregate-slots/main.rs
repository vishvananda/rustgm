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

fn main() {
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

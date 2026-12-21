// Check every compact width, including unaligned fields next to live bytes.
#[repr(transparent)]
#[derive(Clone, Copy)]
struct Bytes<const N: usize>([u8; N]);

#[inline(never)]
fn bump<const N: usize>(mut word: Bytes<N>) -> Bytes<N> {
    word.0[N - 1] += word.0[0];
    word
}

#[repr(C)]
struct Row<const N: usize> {
    before: u8,
    data: Bytes<N>,
    after: u8,
}
#[inline(never)]
fn check<const N: usize>() -> usize {
    let mut row = Row {
        before: 27,
        data: Bytes([5; N]),
        after: 63,
    };
    let pointer = &raw mut row.data;
    let indirect = std::hint::black_box(bump::<N> as fn(Bytes<N>) -> Bytes<N>);
    // SAFETY: pointer denotes the live and initialized data field throughout.
    unsafe {
        let a = std::ptr::read_volatile(pointer);
        std::ptr::write_volatile(pointer, indirect(a));
        let b = std::ptr::read(pointer);
        std::ptr::write(pointer, bump(b));
    }
    assert_eq!(row.before, 27);
    assert_eq!(row.after, 63);
    let end = row.data.0[N - 1];
    assert_eq!(end, if N == 1 { 20 } else { 15 });
    usize::from(end)
}
fn main() {
    let sum = check::<1>()
        + check::<2>()
        + check::<3>()
        + check::<4>()
        + check::<5>()
        + check::<6>()
        + check::<7>()
        + check::<8>()
        + check::<9>()
        + check::<10>()
        + check::<11>()
        + check::<12>()
        + check::<13>()
        + check::<14>()
        + check::<15>()
        + check::<16>()
        + check::<17>();
    println!("{sum}");
}

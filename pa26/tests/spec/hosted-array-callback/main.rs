trait Number: Copy {
    fn sample() -> Self;
}
impl Number for u32 {
    fn sample() -> Self {
        7
    }
}
impl Number for u64 {
    fn sample() -> Self {
        9
    }
}
#[derive(Clone, Copy)]
struct Pair<T> {
    a: T,
    b: T,
}
fn samples<const N: usize, T: Number>() -> [Pair<T>; N] {
    [(); N].map(|_| Pair {
        a: T::sample(),
        b: T::sample(),
    })
}
trait Broadcast {
    type Element;
    fn repeat(value: Self::Element) -> Self;
}
#[derive(Copy, Clone)]
struct Word(u32);
impl Broadcast for Word {
    type Element = u32;
    fn repeat(value: u32) -> Word {
        Word(value)
    }
}
impl Broadcast for u64 {
    type Element = u64;
    fn repeat(value: u64) -> u64 {
        value
    }
}
struct Batch {
    a: [Word; 3],
    b: [Word; 3],
}
impl Batch {
    fn build() -> Self {
        #[cfg(not(wrong))]
        let values = samples();
        #[cfg(wrong)]
        let values = samples::<4, u32>();
        Self {
            a: values.map(|t| Broadcast::repeat(t.a)),
            b: values.map(|t| Broadcast::repeat(t.b)),
        }
    }
}
fn main() {
    let x = Batch::build();
    println!("{}", (x.a[0].0 + x.b[1].0) * 3);
}

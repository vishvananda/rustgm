trait Scalar: Copy {
    type Group: Wide<Element = Self>;
}
#[cfg(not(noncopy))]
trait Group: Copy {
    const LEN: usize;
    fn combine(a: Self, b: Self) -> Self;
}
#[cfg(noncopy)]
trait Group {
    const LEN: usize;
    fn combine(a: Self, b: Self) -> Self;
}
trait Wide: Group {
    type Element: Scalar<Group = Self>;
    fn repeat(x: Self::Element) -> Self;
    fn read(chunk: &[Sample<Self::Element>]) -> Self;
}
#[derive(Clone, Copy)]
struct Sample<T>(T);
trait Load<T: Scalar>: std::ops::Deref {
    fn read_group(&self) -> T::Group;
}
impl<T: Scalar> Load<T> for &[Sample<T>] {
    fn read_group(&self) -> T::Group {
        Wide::read(self)
    }
}
#[derive(Clone, Copy)]
struct Pair(u8, u8);
impl Scalar for u8 {
    type Group = Pair;
}
impl Group for Pair {
    const LEN: usize = 2;
    fn combine(a: Self, b: Self) -> Self {
        Pair(a.0 + b.0, a.1 + b.1)
    }
}
impl Wide for Pair {
    type Element = u8;
    fn repeat(x: u8) -> Self {
        Pair(x, x)
    }
    fn read(chunk: &[Sample<u8>]) -> Self {
        Pair(chunk[0].0, chunk[1].0)
    }
}
fn grouped<T: Scalar>(input: Vec<Sample<T>>, offset: T) -> Box<[T::Group]> {
    let mask = Wide::repeat(offset);
    let blocks = input
        .chunks_exact(T::Group::LEN)
        .map(|chunk| {
            let part = chunk.read_group();
            Group::combine(part, mask)
        })
        .collect::<Vec<_>>()
        .into_boxed_slice();
    blocks
}
fn main() {
    let x = grouped(vec![Sample(8u8), Sample(10), Sample(4), Sample(5)], 12u8);
    assert_eq!(x[1].0 + x[1].1, 33);
    println!("{}", x[0].0 + x[0].1);
}

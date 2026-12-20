trait Sequence {
    type Item;
}
struct Pair<A, B>(A, B);
struct Slice<'a>(&'a [u8]);

impl<A, B> Sequence for Pair<A, B>
where
    A: Sequence,
    B: Sequence<Item = A::Item>,
{
    type Item = A::Item;
}

impl<'a> Sequence for Slice<'a> {
    type Item = &'a u8;
}

fn join<A: Sequence, B: Sequence<Item = A::Item>>(left: A, right: B) -> Pair<A, B> {
    Pair(left, right)
}

struct Values<I>(I);
impl<'a, T: 'a + Copy, I: Sequence<Item = &'a T>> Sequence for Values<I> {
    type Item = T;
}

fn build<'a>(input: &'a [u8]) {
    let all = Values(Slice(input));
    let all = join(all, Values(Slice(input)));
    let all = join(all, Values(Slice(input)));
    let all = join(all, Values(Slice(input)));
    let all = join(all, Values(Slice(input)));
    let all = join(all, Values(Slice(input)));
    let all = join(all, Values(Slice(input)));
    let all = join(all, Values(Slice(input)));
    let all = join(all, Values(Slice(input)));
    let all = join(all, Values(Slice(input)));
    let all = join(all, Values(Slice(input)));
    let all = join(all, Values(Slice(input)));
    let all = join(all, Values(Slice(input)));
    let _ = join(all, Values(Slice(input)));
}

fn main() {
    build(&[3, 7]);
}

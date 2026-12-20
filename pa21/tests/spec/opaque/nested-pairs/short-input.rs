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

fn build<'a>(input: &'a [u8], other: &[u8]) -> impl Sequence<Item = &'a u8> + 'a {
    let all = Slice(input);
    let all = join(all, Slice(input));
    let all = join(all, Slice(input));
    let all = join(all, Slice(input));
    let all = join(all, Slice(input));
    let all = join(all, Slice(input));
    let all = join(all, Slice(input));
    let all = join(all, Slice(input));
    let all = join(all, Slice(input));
    let all = join(all, Slice(input));
    let all = join(all, Slice(input));
    let all = join(all, Slice(input));
    let all = join(all, Slice(input));
    join(all, Slice(other))
}

fn main() {
    let _ = build(&[3, 7], &[1]);
}

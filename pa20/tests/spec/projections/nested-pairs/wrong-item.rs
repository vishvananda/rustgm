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

struct Different;
impl Sequence for Different {
    type Item = u32;
}

fn build<'a>(input: &'a [u8]) {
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
    let _ = join(all, Different);
}

fn main() {
    build(&[3, 7]);
}

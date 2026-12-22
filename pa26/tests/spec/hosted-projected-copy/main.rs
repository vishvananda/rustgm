trait Values<A> {
    type Source: Iterator<Item = A>;

    fn duplicate(item: &A) -> (A, A)
    where
        <Self::Source as Iterator>::Item: Copy,
    {
        (*item, item.clone())
    }

    #[cfg(wrong)]
    fn unrelated<B>(other: &B) -> B
    where
        <Self::Source as Iterator>::Item: Copy,
    {
        *other
    }
}

struct Numbers;
impl Values<u8> for Numbers {
    type Source = std::iter::Empty<u8>;
}

fn duplicate<I: Iterator<Item = A>, A>(item: &A) -> A
where
    I::Item: Copy,
{
    *item
}

fn main() {
    let (left, right) = Numbers::duplicate(&7);
    println!("{} {}", left, duplicate::<std::iter::Empty<u8>, u8>(&right));
}

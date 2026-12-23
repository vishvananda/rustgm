trait Values {
    type Item;
}
trait Source {
    type Word;
    type View<'a>: Values<Item = &'a Self::Word>
    where
        Self::Word: 'a;
}
fn main() {}

trait View {
    type Item;
}
trait Source {
    type Word;
    type Reader: for<'a> View<Item = &'a Self::Word>;
}

fn main() {}

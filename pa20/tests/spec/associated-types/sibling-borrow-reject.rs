trait Values {
    type Item;
}
trait Source {
    type Word;
    type View: Values<Item = &'static Self::Word>;
}
fn main() {}

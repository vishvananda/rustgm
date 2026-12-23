trait Values {
    type Item;
}
trait Source {
    type Word: 'static;
    type View: Values<Item = &'static Self::Word>;
}
fn main() {}

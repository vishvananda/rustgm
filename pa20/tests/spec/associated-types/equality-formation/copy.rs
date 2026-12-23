trait View {
    type Item;
}

struct Packet<T: Copy>(T);
trait Source {
    type Word;
    type Reader: View<Item = Packet<Self::Word>>;
}

fn main() {}

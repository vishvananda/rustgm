trait View {
    type Item;
}

trait Source: View<Item = &'static u8> {
    type Reader: View<Item = &'static Self::Item>;
}

fn main() {}

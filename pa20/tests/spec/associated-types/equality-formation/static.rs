trait View {
    type Item;
}

fn read<T: View<Item = &'static U>, U: 'static>() {}

fn main() {}

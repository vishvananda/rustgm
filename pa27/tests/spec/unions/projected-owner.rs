trait View {
    type Item;
}
struct Owner(u8);
union Slot<T: View<Item = Owner>> {
    projected: T::Item,
    byte: u8,
}

fn main() {}

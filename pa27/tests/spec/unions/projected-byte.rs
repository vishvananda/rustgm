trait View {
    type Item;
}
impl View for u8 {
    type Item = u8;
}
union Slot<T: View<Item = u8>> {
    projected: T::Item,
    byte: u8,
}
fn read<T: View<Item = u8>>(value: Slot<T>) -> u8 {
    // Both fields contain a single initialized byte.
    unsafe { value.projected }
}
fn main() {
    let _ = 1 / ((read::<u8>(Slot { byte: 9 }) == 9) as u8);
}

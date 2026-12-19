struct Slot<'a, 'b> {
    value: &'b mut &'a u32,
}

fn join(left: Slot<'_, '_>, right: Slot<'_, '_>) {
    let _ = [left, right];
}

fn main() {
    let mut a = &17;
    let mut b = &25;
    join(Slot { value: &mut a }, Slot { value: &mut b });
}

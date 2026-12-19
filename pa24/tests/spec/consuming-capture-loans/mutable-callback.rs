// An `FnMut` closure lends its environment for one call only, so it cannot
// return the unique loan it holds on `cursor`.
fn read<'a, F: FnMut() -> &'a mut u8>(mut f: F) -> &'a mut u8 {
    f()
}

fn main() {
    let mut first = 1u8;
    let cursor = &mut first;
    let result = read(|| &mut *cursor);
    *result += 1;
}

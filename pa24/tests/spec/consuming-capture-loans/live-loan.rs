// The returned reborrow keeps the closure's unique loan on `cursor` alive.
// Writing through `cursor` before the result's last use conflicts with it.
fn read<'a, F: FnOnce() -> &'a mut u8>(f: F) -> &'a mut u8 {
    f()
}

fn main() {
    let mut first = 1u8;
    let cursor = &mut first;
    let result = read(|| &mut *cursor);
    *cursor += 1;
    *result += 1;
}

// A closure written where `FnOnce` is expected may hand out the unique loan
// it holds on a captured reference: the call consumes the closure. `cursor`
// is borrowed, not moved, so it is usable again once the result is dead.
fn check(ok:bool){if !ok{let _=fail(0);}}fn fail(x:u8)->u8{1/x}

fn read<'a, F: FnOnce() -> &'a mut u8>(f: F) -> &'a mut u8 {
    f()
}

fn main() {
    let mut first = 1u8;
    let cursor = &mut first;
    let result = read(|| &mut *cursor);
    *result += 1;
    *cursor += 1;
    check(first == 3);
}

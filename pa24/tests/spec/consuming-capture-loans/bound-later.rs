// No `FnOnce` bound is expected where this closure is written, so its body
// makes it `FnMut`. Passing it to `read` afterwards cannot let the result
// escape with the loan.
fn read<'a, F: FnOnce() -> &'a mut u8>(f: F) -> &'a mut u8 {
    f()
}

fn main() {
    let mut first = 1u8;
    let cursor = &mut first;
    let f = || &mut *cursor;
    let result = read(f);
    *result += 1;
}

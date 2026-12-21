fn check(ptr: &u8) {
    let loan = &*ptr;
    let saved = ptr;
    let read = *loan;
}
fn main() {}

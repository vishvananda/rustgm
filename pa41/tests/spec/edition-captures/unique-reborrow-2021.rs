// The closure reads through a captured `&mut u8` and returns a shared
// reborrow of its referent. Before 2021 the closure borrows `cursor`
// itself, so assigning `cursor` while the result is live conflicts.
// From 2021 it borrows only `*cursor`, and the assignment is allowed.
fn read<'a, F: FnOnce() -> &'a u8>(f: F) -> &'a u8 {
    f()
}

unsafe extern "C" {
    fn abort() -> !;
}

fn main() {
    let mut first = 1;
    let mut second = 2;
    let mut cursor = &mut first;
    let result = read(|| &*cursor);
    cursor = &mut second;
    if *result + *cursor != 3 {
        unsafe { abort() }
    }
}

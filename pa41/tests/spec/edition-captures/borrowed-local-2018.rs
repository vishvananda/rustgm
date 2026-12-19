// The closure returns a reference to its captured local, which each
// round drops while `kept` holds the result.
fn read<'a, T, F: FnOnce() -> &'a T>(f: F) -> &'a T {
    f()
}

fn walk(start: &u8) -> u8 {
    let mut kept = &start;
    let mut round = 0;
    while round < 2 {
        let local = *kept;
        kept = read(|| &local);
        round += 1;
    }
    **kept
}

fn main() {
    let _value = walk(&3);
}

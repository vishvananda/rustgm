fn read(_: &[u8]) {}
fn choose(first: bool) {
    let a = [4u8];
    let b = [5u8, 6];
    read(loop {
        if first { break &a; }
        break &b;
    });
}
fn main() {}

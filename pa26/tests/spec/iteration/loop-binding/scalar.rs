fn sum(items: &[u8]) -> u8 {
    let mut total = 0;
    for mut next in items {
        let row = 7u8;
        if *next == 2 {
            next = &row;
        }
        total += *next;
    }
    total
}
fn main() {
    if sum(&[1, 2, 3]) != 11 {
        loop {}
    }
}

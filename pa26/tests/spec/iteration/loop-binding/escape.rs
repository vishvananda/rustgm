fn first(items: &[u8]) -> &u8 {
    for mut next in items {
        let row = 7u8;
        if *next == 2 {
            next = &row;
        }
        if *next == 7 {
            return next;
        }
    }
    &0
}
fn main() {
    let _ = first(&[1, 2, 3]);
}

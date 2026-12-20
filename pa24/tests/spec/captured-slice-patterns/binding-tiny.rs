fn first(path: &[u8]) -> u8 {
    (|| {
        let [first, ..] = path else {
            return 0;
        };
        *first
    })()
}
fn main() {
    let _ = 1 / ((first(&[7, 9]) == 7 && first(&[]) == 0) as i32);
}

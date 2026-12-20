fn adjacent(path: &[u8]) -> bool {
    (|| {
        let [first, .., last] = path else {
            return false;
        };
        *first == *last + 1
    })()
}
fn main() {
    let _ = 1 / ((adjacent(&[4, 8, 3]) && !adjacent(&[4])) as i32);
}

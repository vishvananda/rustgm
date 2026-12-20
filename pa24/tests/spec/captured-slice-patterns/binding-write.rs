fn update(inputs: &[u8]) {
    (|| {
        let [first, ..] = inputs else {
            return;
        };
        *first = 1;
    })()
}
fn main() {}

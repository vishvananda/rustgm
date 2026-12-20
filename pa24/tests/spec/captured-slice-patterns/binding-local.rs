fn escape(_: &u8) -> &u8 {
    let array = [1u8, 2];
    let inputs: &[u8] = &array;
    (|| {
        let [first, ..] = inputs else {
            return &0;
        };
        first
    })()
}
fn main() {}

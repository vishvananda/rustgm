struct Register {
    index: u16,
}
fn check(inputs: &[Register]) -> &u16 {
    (|| {
        let [_, player, _] = inputs else {
            return &inputs[0].index;
        };
        &player.index
    })()
}
fn main() {
    let inputs = [
        Register { index: 7 },
        Register { index: 11 },
        Register { index: 13 },
    ];
    let _ = 1 / ((*check(&inputs) == 11) as i32);
}

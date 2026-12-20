struct Register {
    index: u16,
}
fn check(inputs: &[Register]) -> &'static u16 {
    (|| {
        let [_, player, _] = inputs else {
            return &0;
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

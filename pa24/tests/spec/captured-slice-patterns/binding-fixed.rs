struct Register {
    index: u16,
}
fn check(inputs: &[Register; 3]) -> u16 {
    (|| {
        let [target, player, source] = inputs;
        target.index + player.index + source.index
    })()
}
fn main() {
    let inputs = [
        Register { index: 7 },
        Register { index: 11 },
        Register { index: 13 },
    ];
    let _ = 1 / ((check(&inputs) == 31) as i32);
}

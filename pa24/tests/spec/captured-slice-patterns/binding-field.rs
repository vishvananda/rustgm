struct Register {
    index: u16,
}
struct Pair<'a> {
    inputs: &'a [Register],
}
fn check(data: &Pair<'_>) -> u16 {
    (|| {
        let [target, player, source] = data.inputs else {
            return 0;
        };
        target.index + player.index + source.index
    })()
}
fn main() {
    let inputs = [
        Register { index: 7 },
        Register { index: 11 },
        Register { index: 13 },
    ];
    let _ =
        1 / ((check(&Pair { inputs: &inputs }) == 31 && check(&Pair { inputs: &[] }) == 0) as i32);
}

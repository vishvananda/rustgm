fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}
fn fail(x: u8) -> u8 {
    1 / x
}
fn main() {
    let parse = |value| match value {
        "yes" => 1u8,
        _ => 2,
    };
    check(parse("yes") == 1 && parse("no") == 2);
}

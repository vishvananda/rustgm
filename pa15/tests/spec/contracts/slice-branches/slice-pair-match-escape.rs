struct Part<'a> {
    key: &'a u16,
}
fn read<'a>(left: &[Part<'a>], right: &[Part<'_>], yes: bool) -> &'a u16 {
    let chosen = match yes {
        true => left,
        false => right,
    };
    chosen[0].key
}
fn main() {}

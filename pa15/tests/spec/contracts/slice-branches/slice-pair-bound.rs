struct Part<'a> {
    key: &'a u16,
}
fn read<'a, 'b: 'a>(left: &[Part<'a>], right: &[Part<'b>], yes: bool) -> &'a u16 {
    let chosen = if yes { left } else { right };
    chosen[0].key
}
fn main() {}

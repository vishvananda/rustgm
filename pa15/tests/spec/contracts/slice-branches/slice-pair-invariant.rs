struct Part<'a> {
    key: &'a mut &'a u16,
}
fn read(left: &[Part<'_>], right: &[Part<'_>], yes: bool) -> u16 {
    let chosen = if yes { left } else { right };
    **chosen[0].key
}
fn main() {}

struct Part<'a> {
    key: &'a u16,
}
fn read<'a, 'b>(left: &mut [Part<'a>], right: &mut [Part<'b>], yes: bool) -> u16 {
    let chosen = if yes { left } else { right };
    *chosen[0].key
}
fn main() {}

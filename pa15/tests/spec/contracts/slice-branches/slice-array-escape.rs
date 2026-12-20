struct Part<'a> {
    key: &'a u16,
}
fn value<'a>(state: &u16, supplied: &[Part<'a>], yes: bool) -> &'a u16 {
    let fallback = [Part { key: state }];
    let chosen = if yes { supplied } else { &fallback };
    chosen[0].key
}
fn main() {}

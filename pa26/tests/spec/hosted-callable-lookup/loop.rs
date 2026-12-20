trait Read<I, O>: Sized {
    fn take(self) -> u8 {
        1
    }
}
impl<I, O, F: FnMut(&mut I) -> O> Read<I, O> for F {}
fn chunks(tokens: &[u8]) -> Vec<&[u8]> {
    let mut parts = Vec::new();
    let mut open = None;
    for (i, x) in tokens.iter().enumerate() {
        if *x == 0 {
            if let Some(start) = open.take() {
                if start < i {
                    parts.push(&tokens[start..i]);
                }
            } else {
                open = Some(i + 1);
            }
        }
    }
    if let Some(start) = open
        && start < tokens.len()
    {
        parts.push(&tokens[start..]);
    }
    parts
}
fn main() {
    let tokens = [0u8, 2, 0, 0, 7];
    assert_eq!(chunks(&tokens).len(), 2);
}

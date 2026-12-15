pub fn sum(a: &[u8; 1], b: &[u8; 1]) -> u8 {
    let pair = [a, b];
    pair[0][0] + pair[1][0]
}

#[cfg(escape)]
pub fn escape<'a>(a: &'a [u8; 1], b: &[u8; 1]) -> &'a [u8; 1] {
    let pair = [a, b];
    pair[1]
}

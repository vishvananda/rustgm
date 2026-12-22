#[unsafe(no_mangle)]
#[inline(never)]
pub fn shared(row: &[u8]) -> &[u8] {
    let raw = row as *const [u8];
    // The exact original slice remains live and shared.
    unsafe { &*raw }
}

#[unsafe(no_mangle)]
#[inline(never)]
pub fn unique(row: &mut [u16]) -> &mut [u16] {
    let raw = row as *mut [u16];
    // No competing reference is used while this reborrow is live.
    unsafe { &mut *raw }
}

#[inline(never)]
fn replace<'a>(row: &mut &'a [u8], other: &'a [u8]) -> &'a [u8] {
    let previous = &**row;
    *row = other;
    previous
}

#[inline(never)]
fn shorten(text: &str, end: usize) -> &str {
    &text[..end]
}

fn main() {
    let bytes = [4, 7, 8, 10, 12];
    let mut part = shared(&bytes[1..4]);
    assert_eq!(part.as_ptr(), bytes[1..].as_ptr());
    assert_eq!(part, [7, 8, 10]);
    let previous = replace(&mut part, &bytes[..1]);
    assert_eq!(previous, [7, 8, 10]);
    assert_eq!(part, [4]);
    let tail = shared(&bytes[bytes.len()..]);
    assert!(tail.is_empty());
    assert_eq!(tail.as_ptr(), bytes[5..].as_ptr());
    let mut words = [1, 2, 3, 4];
    let window = unique(&mut words[1..3]);
    assert_eq!(window.len(), 2);
    window[1] = 17;
    assert_eq!(words, [1, 2, 17, 4]);
    assert_eq!(shorten("piñata", 4), "piñ");
    println!("slice reborrow ok");
}

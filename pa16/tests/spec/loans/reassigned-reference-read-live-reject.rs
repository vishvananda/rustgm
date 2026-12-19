// A reborrow taken through the new reference still conflicts with reading
// the local while it is live.

fn tail(s: &mut [u8]) -> &mut [u8] {
    match s {
        [_, rest @ ..] => rest,
        [] => &mut [],
    }
}

fn read(s: &[u8]) -> u8 {
    match s {
        [first, ..] => *first,
        [] => 0,
    }
}

fn advanced(buf: &mut [u8]) -> &mut [u8] {
    let mut state = buf;
    state = tail(&mut *state);
    let next = tail(&mut *state);
    let n = read(&state);
    if let [first, ..] = next {
        *first += n;
    }
    next
}

fn main() {
    let mut buf = [1, 2, 3, 4];
    let _ = advanced(&mut buf);
}

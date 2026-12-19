// A local overwritten on only one branch still holds the old reference on
// the other, so reading it there conflicts with the reborrow kept in `kept`.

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

fn advanced<'a>(buf: &'a mut [u8], other: &'a mut [u8], swap: bool) -> &'a mut [u8] {
    let mut state = buf;
    let kept = tail(&mut *state);
    if swap {
        state = other;
    }
    let n = read(&state);
    if let [first, ..] = kept {
        *first += n;
    }
    kept
}

fn main() {
    let mut buf = [1, 2, 3, 4];
    let mut other = [5, 6];
    let _ = advanced(&mut buf, &mut other, true);
}

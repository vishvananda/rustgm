// Overwriting a local ends the loans reached through the reference it held
// before. Reading the local itself afterwards, as `&state` does, reads the
// new reference and does not conflict with the old value's reborrow, even
// when that reborrow lives on in the new value and leaves the function.

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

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

fn count(s: &[u8]) -> u8 {
    match s {
        [_, rest @ ..] => 1 + count(rest),
        [] => 0,
    }
}

fn split(s: &mut [u8]) -> (&mut [u8], &mut [u8]) {
    (s, &mut [])
}

fn empty() -> &'static mut [u8] {
    &mut []
}

// The shape of a sparse automaton's `state_mut`.
fn state_mut(buf: &mut [u8], is_match: bool) -> (&mut [u8], &mut [u8]) {
    let mut state = buf;
    state = tail(&mut *state);
    let (pattern_ids, state) = if is_match {
        let n = read(&state);
        check(n == 2);
        split(tail(&mut *state))
    } else {
        (empty(), state)
    };
    let accel = tail(&mut *state);
    (pattern_ids, accel)
}

fn advanced(buf: &mut [u8]) -> &mut [u8] {
    let mut state = buf;
    state = tail(&mut *state);
    let n = read(&state);
    if let [first, ..] = state {
        *first += n;
    }
    state
}

// Each visit reads the cursor itself after the previous visit replaced it.
fn skip_small(buf: &mut [u8]) -> &mut [u8] {
    let mut rest = buf;
    while read(&rest) < 3 {
        rest = tail(&mut *rest);
        let seen = &rest;
        check(count(seen) < 4);
    }
    rest
}

fn main() {
    let mut buf = [1, 2, 3, 4];
    let (ids, accel) = state_mut(&mut buf, true);
    check(count(ids) == 2 && count(accel) == 0);
    let (ids, accel) = state_mut(&mut buf, false);
    check(count(ids) == 0 && count(accel) == 2);
    let state = advanced(&mut buf);
    check(state[0] == 4 && count(state) == 3);
    let mut small = [1, 2, 3, 4];
    let rest = skip_small(&mut small);
    check(count(rest) == 2 && rest[0] == 3);
}

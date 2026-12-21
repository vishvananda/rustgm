struct Window(u8, u8);

const fn advance(Window(a, b): Window, (steps, step): (u8, u8), _: bool) -> u8 {
    if steps == 0 {
        a + b
    } else {
        advance(Window(b, a + step), (steps - 1, step), false) + a
    }
}

const fn first(Window(ref value, _): Window) -> u8 {
    *value
}

const TOTAL: u8 = advance(Window(2, 5), (2, 3), true);
const START: u8 = first(Window(6, 7));

fn main() {
    verify(TOTAL == 20);
    verify(START == 6);
    verify(advance(Window(1, 4), (1, 2), true) == 8);
    verify(first(Window(3, 9)) == 3);
}

fn verify(ok: bool) {
    if !ok {
        let _ = fault(0);
    }
}

fn fault(divisor: u8) -> u8 {
    1 / divisor
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

#[derive(PartialEq, Eq)]
struct P(u8);

const ONE: P = P(1);

const fn product(p: P) -> u8 {
    match p {
        ONE => 1,
        _ => 2,
    }
}

const fn pick(p: P) -> P {
    match p {
        ONE => P(20),
        _ => P(30),
    }
}

// A pattern constant whose value comes from another constant pattern.
const PICKED: P = pick(P(5));

const fn picked(p: P) -> u8 {
    match p {
        PICKED => 1,
        _ => 2,
    }
}

const PICKS: [u8; 2] = [picked(P(30)), picked(P(20))];

// Discriminants are evaluated before constant items.
#[repr(u8)]
enum Selected {
    Matched = product(P(1)),
    Other = product(P(5)) + 10,
}

fn main() {
    check(PICKS[0] == 1 && PICKS[1] == 2);
    check(picked(P(30)) == 1 && picked(P(20)) == 2);
    check(Selected::Matched as u8 == 1 && Selected::Other as u8 == 12);
    // A repeat count is evaluated while the body is checked.
    let counted: [u8; 2] = [0; product(P(5)) as usize];
    check(counted[1] == 0);
}

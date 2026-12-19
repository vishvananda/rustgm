// Each closure captures the whole `&Level` binding because it also
// assigns or borrows the binding itself. Its result reborrows through
// that reference and keeps only the referent's lifetime, so the next
// round can bind the captured local again.
struct Level(u8);

static FALLBACK: Level = Level(5);

fn read<'a, F: FnOnce() -> &'a Level>(f: F) -> &'a Level {
    f()
}

fn walk(start: &Level) -> u8 {
    let mut kept = start;
    let mut total = 0;
    let mut round = 0;
    while round < 3 {
        let mut unique = kept;
        kept = read(|| {
            if unique.0 > 7 {
                unique = &FALLBACK;
            }
            unique
        });
        let shared = kept;
        kept = read(|| {
            let whole = &shared;
            if whole.0 == 0 { &FALLBACK } else { shared }
        });
        total += kept.0;
        round += 1;
    }
    total
}

fn check(ok: bool) {
    if !ok {
        let _ = fail(0);
    }
}

fn fail(divisor: u8) -> u8 {
    1 / divisor
}

fn main() {
    check(walk(&Level(9)) == 15);
    check(walk(&Level(2)) == 6);
    check(walk(&Level(0)) == 15);
}

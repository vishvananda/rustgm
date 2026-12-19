// Each closure's result reborrows through a captured `&Level`. Before
// 2021 each non-move closure borrows the whole binding; from 2021 only
// the one that assigns it does. Either way the result keeps only the
// referent's lifetime, so the next round can bind the local again.
struct Level(u8);

impl Level {
    fn same(&self) -> &Level {
        self
    }
}

static FALLBACK: Level = Level(5);

fn read<'a, F: FnOnce() -> &'a Level>(f: F) -> &'a Level {
    f()
}

fn walk(start: &Level) -> u8 {
    let mut kept = start;
    let mut total = 0;
    let mut round = 0;
    while round < 3 {
        let shared = kept;
        kept = read(|| shared);
        let explicit = kept;
        kept = read(|| &*explicit);
        let receiver = kept;
        kept = read(|| receiver.same());
        let mut unique = kept;
        kept = read(|| {
            if unique.0 > 7 {
                unique = &FALLBACK;
            }
            unique
        });
        let moved = kept;
        kept = read(move || moved);
        total += kept.0;
        round += 1;
    }
    total
}

unsafe extern "C" {
    fn abort() -> !;
}

fn main() {
    if walk(&Level(9)) != 15 || walk(&Level(2)) != 6 {
        unsafe { abort() }
    }
}

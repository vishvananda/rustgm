// The closure captures the whole binding `shared`, and its result
// reborrows through it. That result still needs the referent `local`,
// which each round drops while `kept` holds the result.
struct Level(u8);

static FALLBACK: Level = Level(5);

fn read<'a, F: FnOnce() -> &'a Level>(f: F) -> &'a Level {
    f()
}

fn walk() -> u8 {
    let mut kept = &FALLBACK;
    let mut round = 0;
    while round < 2 {
        let local = Level(round);
        let shared = &local;
        kept = read(|| shared);
        round += 1;
    }
    kept.0
}

fn main() {
    let _value = walk();
}

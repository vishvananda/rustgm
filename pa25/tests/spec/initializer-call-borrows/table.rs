struct Entry(fn(u8) -> u8);
struct Table(&'static [Entry]);

const fn entry(f: fn(u8) -> u8) -> Entry {
    Entry(f)
}

impl Table {
    const fn with(self, entries: &'static [Entry]) -> Self {
        Self(entries)
    }
}

fn increment(x: u8) -> u8 {
    x + 1
}

const SMALL: Table = Table(&[]).with(&[entry(increment)]);
static LARGE: Table = Table(&[]).with(&[entry(increment), entry(increment)]);

fn main() {
    if (SMALL.0[0].0)(41) != 42 || (LARGE.0[1].0)(2) != 3 {
        let _ = fail(0);
    }
}

fn fail(x: u8) -> u8 {
    1 / x
}

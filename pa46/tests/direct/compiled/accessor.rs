unsafe extern "C" {
    safe fn optional_fallback() -> u64;
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Entry {
    pub words: [u64; 8],
}

pub struct Table {
    items: [Entry; 4],
}

impl Table {
    pub fn contains_index(idx: usize) -> bool {
        idx < 4
    }

    pub fn new(base: u64) -> Self {
        Self {
            items: [
                Entry { words: [base; 8] },
                Entry {
                    words: [base + 1; 8],
                },
                Entry {
                    words: [base + 2; 8],
                },
                Entry {
                    words: [base + 3; 8],
                },
            ],
        }
    }

    pub fn entry(&self, idx: usize) -> &Entry {
        &self.items[idx]
    }

    #[inline]
    pub fn lookup(&self, idx: usize, external: bool) -> u64 {
        if external {
            optional_fallback()
        } else {
            self.entry(idx).words[0]
        }
    }
}

pub fn free_entry(table: &Table, idx: usize) -> &Entry {
    table.entry(idx)
}

#[inline(never)]
pub fn entry_fn() -> fn(&Table, usize) -> &Entry {
    Table::entry
}

#[inline(never)]
pub fn clone_fn() -> fn(&Entry) -> Entry {
    Entry::clone
}

fn read_once(f: impl FnOnce() -> u64) -> u64 {
    f()
}

pub fn read_first(table: &Table) -> u64 {
    read_once(|| table.entry(0).words[0])
}

fn push_with<T>(items: &mut Vec<T>, make: fn() -> T) {
    items.push(make());
}

fn initial() -> u64 {
    17
}

pub fn record(items: &mut Vec<u64>) {
    push_with(items, initial);
}

#[inline]
pub fn record_choice(items: &mut Vec<u64>, external: bool) {
    if external {
        push_with(items, fallback);
    } else {
        push_with(items, initial);
    }
}

fn fallback() -> u64 {
    optional_fallback()
}

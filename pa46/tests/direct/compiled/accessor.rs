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

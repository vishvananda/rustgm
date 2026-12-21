use accessor::{Entry, Table};

pub struct Dispatch {
    pub entry: fn(&Table, usize) -> &Entry,
    pub free: fn(&Table, usize) -> &Entry,
    pub clone: fn(&Entry) -> Entry,
}

pub const DISPATCH: Dispatch = Dispatch {
    entry: Table::entry,
    free: accessor::free_entry,
    clone: Entry::clone,
};

pub static STATIC_DISPATCH: Dispatch = Dispatch {
    entry: Table::entry,
    free: accessor::free_entry,
    clone: Entry::clone,
};

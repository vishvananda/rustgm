use accessor::Table;

#[unsafe(no_mangle)]
pub extern "C" fn optional_fallback() -> u64 {
    99
}

fn main() {
    let table = Table::new(10);
    let contains: fn(usize) -> bool = Table::contains_index;
    assert!(contains(3));
    assert!(!contains(4));
    let lookup: fn(&Table, usize, bool) -> u64 = Table::lookup;
    assert_eq!(lookup(&table, 2, true), 99);
    assert_eq!(lookup(&table, 2, false), 12);
    let free: fn(&Table, usize) -> &accessor::Entry = accessor::free_entry;
    assert_eq!(table.entry(3).words, [13; 8]);
    assert_eq!(free(&table, 3), accessor::free_entry(&table, 3));
}

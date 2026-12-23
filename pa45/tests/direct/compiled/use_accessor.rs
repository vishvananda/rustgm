use accessor::Table;

unsafe extern "C" {
    safe fn missing_entry();
}

static LOCAL_FREE: fn(&Table, usize) -> &accessor::Entry = accessor::free_entry;

fn main() {
    // The library has no inline hint on this predicate. Its source is gone.
    if !Table::contains_index(3) {
        missing_entry();
    }
    let table = Table::new(10);
    assert_eq!(accessor::read_first(&table), 10);
    let mut log = Vec::new();
    accessor::record(&mut log);
    accessor::record_choice(&mut log, false);
    assert_eq!(log, [17, 17]);
    let get = accessor::entry_fn();
    let cloner = accessor::clone_fn();
    for i in 0..4 {
        let direct = table.entry(i);
        let via_ptr = get(&table, i);
        let via_const = (reexport_accessor::DISPATCH.entry)(&table, i);
        let via_free_const = (reexport_accessor::DISPATCH.free)(&table, i);
        let via_free_static = (reexport_accessor::STATIC_DISPATCH.free)(&table, i);
        let via_local_static = LOCAL_FREE(&table, i);
        assert_eq!(direct, via_ptr);
        assert_eq!(direct, via_const);
        assert_eq!(direct, via_free_const);
        assert_eq!(direct, via_free_static);
        assert_eq!(direct, via_local_static);
        assert_eq!(table.lookup(i, false), 10 + i as u64);
        assert_eq!(direct.clone(), cloner(direct));
        assert_eq!(direct.clone(), (reexport_accessor::DISPATCH.clone)(direct));
    }
    let slice = [
        *table.entry(0),
        *table.entry(1),
        *table.entry(2),
        *table.entry(3),
    ];
    let cloned = slice.to_vec();
    assert_eq!(cloned.as_slice(), &slice);
}

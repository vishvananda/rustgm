use std::cell::UnsafeCell;
use std::mem::ManuallyDrop;

#[repr(C)]
union Slot {
    cell: ManuallyDrop<UnsafeCell<u32>>,
    bits: u32,
}

#[repr(C)]
struct Record {
    prefix: u32,
    slot: Slot,
    suffix: u32,
}

const fn replace(value: u32) -> (u32, u32, u32) {
    let record = Record {
        prefix: 17,
        slot: Slot {
            cell: ManuallyDrop::new(UnsafeCell::new(23)),
        },
        suffix: 37,
    };
    let record_view = &record;
    let slot_view = &record_view.slot;
    unsafe {
        let cell = (&raw const slot_view.cell).cast::<UnsafeCell<u32>>();
        *UnsafeCell::raw_get(cell) = value;
        (record.prefix, slot_view.bits, record.suffix)
    }
}

const COMPUTED: (u32, u32, u32) = replace(41);

fn main() {
    let (prefix, bits, suffix) = COMPUTED;
    println!("{prefix} {bits} {suffix}");
    let (prefix, bits, suffix) = replace(73);
    println!("{prefix} {bits} {suffix}");
}

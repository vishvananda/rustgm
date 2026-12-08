struct Record {
    first: u64,
    rest: [u8; 2],
}

const fn transfer(base: u64) -> (u64, u8, u8, u64) {
    let mut storage = Record {
        first: 1,
        rest: [2, 3],
    };
    let pointer = &raw mut storage;
    unsafe {
        pointer.write(Record {
            first: base + 17,
            rest: [29, 47],
        });
        let copy = pointer.read();
        pointer.write(Record {
            first: base + 53,
            rest: [59, 61],
        });
        (copy.first, copy.rest[0], copy.rest[1], storage.first)
    }
}

const VALUE: (u64, u8, u8, u64) = transfer(100);

fn main() {
    assert_eq!(VALUE, (117, 29, 47, 153));
    let current = transfer(200);
    assert_eq!(current, (217, 29, 47, 253));
    println!("typed source reads and owned writes preserve independent snapshots");
}

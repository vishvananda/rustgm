use std::cell::UnsafeCell;

#[repr(C)]
struct Envelope<T: ?Sized> {
    guard: u64,
    cell: UnsafeCell<Record<T>>,
}

#[repr(C)]
struct Record<T: ?Sized> {
    header: u64,
    payload: Payload<T>,
}

#[repr(C)]
struct Payload<T: ?Sized> {
    marker: u8,
    tail: T,
}

const fn populated() -> (u64, u64, u8, [u16; 3]) {
    let backing = Envelope {
        guard: 17,
        cell: UnsafeCell::new(Record {
            header: 19,
            payload: Payload {
                marker: 23,
                tail: [29u16, 31, 37],
            },
        }),
    };
    let view: &Envelope<[u16]> = &backing;
    let ptr = view.cell.get().cast::<Record<[u16; 3]>>();
    unsafe {
        (*ptr).header = 41;
        (*ptr).payload.marker = 43;
        (*ptr).payload.tail[2] = 47;
    }
    let changed = backing.cell.into_inner();
    (
        backing.guard,
        changed.header,
        changed.payload.marker,
        changed.payload.tail,
    )
}

const fn empty() -> u64 {
    let backing = UnsafeCell::new(Record {
        header: 53,
        payload: Payload {
            marker: 59,
            tail: [0u16; 0],
        },
    });
    let view: &UnsafeCell<Record<[u16]>> = &backing;
    let ptr = view.get().cast::<Record<[u16; 0]>>();
    unsafe { (*ptr).header = 61 };
    backing.into_inner().header
}

const POPULATED: (u64, u64, u8, [u16; 3]) = populated();
const EMPTY: u64 = empty();

fn main() {
    assert_eq!(POPULATED, (17, 41, 43, [29, 31, 47]));
    assert_eq!(EMPTY, 61);
    assert_eq!(populated(), POPULATED);
    assert_eq!(empty(), EMPTY);
    println!(
        "{} {} {} {} {} {} {}",
        POPULATED.0, POPULATED.1, POPULATED.2, POPULATED.3[0], POPULATED.3[1], POPULATED.3[2], EMPTY,
    );
}

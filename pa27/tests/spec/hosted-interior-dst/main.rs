use std::cell::UnsafeCell;

#[repr(C)]
struct Envelope<T: ?Sized> {
    frozen: u32,
    writable: UnsafeCell<u32>,
    payload: Packet<T>,
}

#[repr(C)]
struct Packet<T: ?Sized> {
    marker: u8,
    tail: T,
}

const fn update() -> (u32, u32, u8, [u32; 3]) {
    let backing = Envelope {
        frozen: 17,
        writable: UnsafeCell::new(23),
        payload: Packet {
            marker: 41,
            tail: UnsafeCell::new([5u32, 7, 11]),
        },
    };
    let view: &Envelope<UnsafeCell<[u32]>> = &backing;
    let tail = view.payload.tail.get();
    unsafe {
        *view.writable.get() = 31;
        (*tail)[0] = 29;
        (*tail)[2] = 37;
    }
    (
        backing.frozen,
        backing.writable.into_inner(),
        backing.payload.marker,
        backing.payload.tail.into_inner(),
    )
}

const OBSERVED: (u32, u32, u8, [u32; 3]) = update();

fn main() {
    assert_eq!(OBSERVED, (17, 31, 41, [29, 7, 37]));
    assert_eq!(update(), OBSERVED);
    println!("nested slice tail and prefix cell writable, both ordinary prefixes unchanged");
}

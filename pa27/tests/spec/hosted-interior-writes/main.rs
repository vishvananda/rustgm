use std::cell::UnsafeCell;

#[repr(C)]
struct Mixed {
    frozen: u32,
    cell: UnsafeCell<[u32; 2]>,
}

const fn mutate(value: u32) -> (u32, u32, u32) {
    let mixed = Mixed {
        frozen: 91,
        cell: UnsafeCell::new([13, 17]),
    };
    let shared = &mixed;
    let pointer = shared.cell.get();
    let relocated = (pointer, 0u8);
    unsafe {
        (*relocated.0)[1] = value;
        let unique = &mut *pointer;
        unique[0] = value + 7;
    }
    let [first, second] = mixed.cell.into_inner();
    (mixed.frozen, first, second)
}

const fn nested() -> (u8, u8) {
    let cells = [UnsafeCell::new(10u8), UnsafeCell::new(20u8)];
    let shared = &cells;
    let second = &shared[1];
    unsafe {
        *second.get() = 47;
        *shared[0].get() = 31;
    }
    let [first, second] = cells;
    (first.into_inner(), second.into_inner())
}

const COMPUTED: (u32, u32, u32) = mutate(23);
const ARRAY: (u8, u8) = nested();

fn main() {
    let (frozen, first, second) = COMPUTED;
    println!("const {frozen} {first} {second}");
    let (frozen, first, second) = mutate(37);
    println!("runtime {frozen} {first} {second}");
    let (first, second) = ARRAY;
    println!("cells {first} {second}");
}

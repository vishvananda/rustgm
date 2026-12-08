use std::{cell::UnsafeCell, ptr};

const fn transfer(value: u8) -> [u8; 4] {
    #[repr(C)]
    struct Mixed {
        prefix: u8,
        cell: UnsafeCell<[u8; 4]>,
        suffix: u8,
    }
    let mixed = Mixed {
        prefix: 91,
        cell: UnsafeCell::new([13, 17, 19, 23]),
        suffix: 97,
    };
    let borrowed = &mixed;
    let pointer = borrowed.cell.get() as *mut u8;
    let input = [value, value + 1];
    unsafe {
        ptr::copy_nonoverlapping(&raw const input[0], pointer, 2);
        let end = pointer.add(3);
        ptr::copy(end.offset(-3), end.offset(-2), 2);
        ptr::write_bytes(end, 81, 1);
    }
    let bytes = mixed.cell.into_inner();
    assert!(mixed.prefix == 91 && mixed.suffix == 97);
    bytes
}

const COMPUTED: [u8; 4] = transfer(19);

fn main() {
    println!("const {:?}", COMPUTED);
    println!("runtime {:?}", transfer(43));
}

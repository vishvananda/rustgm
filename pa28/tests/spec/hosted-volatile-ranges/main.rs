#![feature(core_intrinsics)]
#![allow(internal_features)]

use std::hint::black_box;
use std::intrinsics::{
    volatile_copy_memory, volatile_copy_nonoverlapping_memory, volatile_set_memory,
};
use std::ptr::NonNull;

fn main() {
    let mut overlap = black_box([10u16, 20, 30, 40, 50, 60]);
    let mut output = black_box([0xaaaa_u16, 0xbbbb, 0xcccc, 0xdddd]);
    let data = black_box([0x0155_u16, 0x2345, 0x6601, 0x7799]);
    unsafe {
        let p = overlap.as_mut_ptr();
        volatile_copy_memory(p.add(1), p, black_box(4));
        assert_eq!(overlap, [10, 10, 20, 30, 40, 60]);
        let p = overlap.as_mut_ptr();
        volatile_copy_memory(p, p.add(1), black_box(4));
        assert_eq!(overlap, [10, 20, 30, 40, 40, 60]);

        let dst = output.as_mut_ptr();
        volatile_copy_nonoverlapping_memory(dst.add(1), data.as_ptr().add(1), black_box(2));
        assert_eq!(output, [0xaaaa, 0x2345, 0x6601, 0xdddd]);
        volatile_set_memory(output.as_mut_ptr().add(2), 0x5a, black_box(1));
        assert_eq!(output, [0xaaaa, 0x2345, 0x5a5a, 0xdddd]);

        let empty = NonNull::<u16>::dangling().as_ptr();
        volatile_copy_memory(empty, empty, black_box(0));
        volatile_copy_nonoverlapping_memory(empty, empty, 0);
        volatile_set_memory(empty, 0x42, 0);
        let zst = NonNull::<()>::dangling().as_ptr();
        volatile_copy_memory(zst, zst, black_box(usize::MAX));
        volatile_copy_nonoverlapping_memory(zst, zst, usize::MAX);
        volatile_set_memory(zst, 0x42, usize::MAX);
    }
    println!("typed volatile moves and fills preserved both directions and sentinels");
}

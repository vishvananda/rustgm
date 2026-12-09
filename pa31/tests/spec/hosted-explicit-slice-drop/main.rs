#![feature(const_destruct, const_drop_in_place, const_trait_impl)]

use std::{mem::ManuallyDrop, ptr};

struct Guard {
    log: *mut u32,
    digit: u32,
}

const impl Drop for Guard {
    fn drop(&mut self) {
        unsafe { *self.log = *self.log * 10 + self.digit };
    }
}

const fn drop_range(mut trace: u32, from: usize, count: usize) -> u32 {
    let log = &raw mut trace;
    let mut storage = ManuallyDrop::new([
        Guard { log, digit: 5 },
        Guard { log, digit: 7 },
        Guard { log, digit: 9 },
        Guard { log, digit: 2 },
    ]);
    let data = (&raw mut storage).cast::<Guard>();
    let begin = unsafe { data.add(from) };
    let slice = ptr::slice_from_raw_parts_mut(begin, count);
    unsafe { ptr::drop_in_place(slice) };
    trace
}

const MIDDLE: u32 = drop_range(1, 1, 2);
const EMPTY: u32 = drop_range(2, 4, 0);
const WHOLE: u32 = drop_range(3, 0, 4);

fn main() {
    println!("{MIDDLE} {EMPTY} {WHOLE}");
    let seed = std::hint::black_box(4);
    println!("{} {} {}", drop_range(seed, 1, 2), drop_range(seed, 4, 0), drop_range(seed, 0, 4));
}

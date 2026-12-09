#![feature(const_destruct, const_drop_in_place, const_trait_impl)]

use std::{mem::ManuallyDrop, ptr};

struct Guard {
    log: *mut u32,
    digit: u32,
}

const impl Drop for Guard {
    fn drop(&mut self) {
        unsafe {
            *self.log = *self.log * 10 + self.digit;
        }
    }
}

struct Product {
    first: Guard,
    second: Guard,
}

enum Selected {
    Active(Product),
    Ordinary,
}

const fn in_place(seed: u32, active: bool) -> u32 {
    let mut trace = seed;
    let log = &raw mut trace;
    let selected = if active {
        Selected::Active(Product {
            first: Guard { log, digit: 7 },
            second: Guard { log, digit: 9 },
        })
    } else {
        Selected::Ordinary
    };
    let mut value = ManuallyDrop::new(selected);
    let pointer = (&raw mut value).cast::<Selected>();
    unsafe { ptr::drop_in_place(pointer) };

    let mut array = ManuallyDrop::new([Guard { log, digit: 2 }, Guard { log, digit: 4 }]);
    let pointer = (&raw mut array).cast::<[Guard; 2]>();
    unsafe { ptr::drop_in_place(pointer) };
    trace
}

const CTFE_ACTIVE: u32 = in_place(1, true);
const CTFE_EMPTY: u32 = in_place(3, false);

fn main() {
    println!("{CTFE_ACTIVE} {CTFE_EMPTY} {}", in_place(2, true));
}

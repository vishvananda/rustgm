#![no_std]

fn split(_input: &mut u8) -> (&mut u8, &mut u8) {
    // Only the signature is visible to the caller's borrow checker.
    loop {}
}

pub fn walk<'a>(mut next: &'a mut u8, mut previous: &'a mut u8) {
    loop {
        let (left, right) = split(next);
        #[cfg(not(overlap))]
        let read = &*previous;
        #[cfg(overlap)]
        let read = &*right;
        #[cfg(overlap_previous)]
        let write = &mut *previous;
        #[cfg(not(overlap_previous))]
        let write = &mut *right;
        *write = *read;
        previous = right;
        next = left;
    }
}

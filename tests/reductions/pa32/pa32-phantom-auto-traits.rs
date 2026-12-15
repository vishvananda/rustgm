#![no_std]

use core::marker::{PhantomData, PhantomPinned};

fn movable<T: Unpin>() {}
fn send<T: Send>() {}

pub fn check() {
    movable::<PhantomData<&PhantomPinned>>();
    send::<PhantomData<u8>>();
    #[cfg(pinned)]
    movable::<PhantomData<PhantomPinned>>();
    #[cfg(raw)]
    send::<PhantomData<*const u8>>();
}

#![feature(no_core)]
#![no_core]

extern crate base;

#[unsafe(no_mangle)]
pub extern "C" fn poll_word(value: u32) -> u32 {
    let marker = ();
    let mut context = base::Context { _marker: &marker };
    let mut future = base::ready(value);
    let pinned = base::Pin { pointer: &mut future };
    match base::Future::poll(pinned, &mut context) {
        base::Poll::Ready(value) => value,
        base::Poll::Pending => 0,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn poll_byte(value: u8) -> u8 {
    let marker = ();
    let mut context = base::Context { _marker: &marker };
    let mut future = base::ready(value);
    let pinned = base::Pin { pointer: &mut future };
    match base::Future::poll(pinned, &mut context) {
        base::Poll::Ready(value) => value,
        base::Poll::Pending => 0,
    }
}

#![cfg_attr(not(rustc_oracle), feature(no_core))]
#![cfg_attr(not(rustc_oracle), no_core)]

extern crate base;

#[cfg(not(rustc_oracle))]
use base::{
    Iterator,
    Maybe::{Absent, Present},
};
#[cfg(rustc_oracle)]
use core::option::Option::{None as Absent, Some as Present};

fn observe() -> (u8, u32, u32, u32, u32) {
    let mut stream = base::owned_stream();
    let first;
    let id = match Iterator::next(&mut stream) {
        Present(token) => {
            first = base::read_trace();
            token.0
        }
        Absent => {
            first = 0u32;
            0u8
        }
    };
    let caller = base::read_trace();
    match Iterator::next(&mut stream) {
        Present(_) => return (0u8, 0u32, 0u32, 0u32, 0u32),
        Absent => {}
    }
    let finish = base::read_trace();
    match Iterator::next(&mut stream) {
        Present(_) => return (0u8, 0u32, 0u32, 0u32, 0u32),
        Absent => {}
    }
    (id, first, caller, finish, base::read_trace())
}

#[cfg(rustc_oracle)]
fn main() {
    let (id, at_yield, caller, exhaust, repeat) = observe();
    println!("{id} {at_yield} {caller} {exhaust} {repeat}");
}

#[cfg(not(rustc_oracle))]
unsafe extern "C" {
    fn report_owned_iterator(id: u8, at_yield: u32, caller: u32, exhaust: u32, repeat: u32);
}

#[cfg(not(rustc_oracle))]
#[unsafe(no_mangle)]
pub extern "C" fn inspect_owned_iterator() {
    let (id, at_yield, caller, exhaust, repeat) = observe();
    unsafe { report_owned_iterator(id, at_yield, caller, exhaust, repeat) };
}

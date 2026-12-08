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

fn observe() -> (u8, u8, u8, u8) {
    let mut narrow = base::generic_stream::<u8, 3, 4>(11);
    let mut flag = base::generic_stream::<bool, 19, 20>(true);
    let first = match Iterator::next(&mut narrow) {
        Present((value, 3)) => value,
        _ => 0,
    };
    let second = match Iterator::next(&mut flag) {
        Present((true, value)) => value,
        _ => 0,
    };
    let third = match Iterator::next(&mut narrow) {
        Present((11, value)) => value,
        _ => 0,
    };
    let fourth = match Iterator::next(&mut flag) {
        Present((true, value)) => value,
        _ => 0,
    };
    match (
        Iterator::next(&mut narrow),
        Iterator::next(&mut flag),
        Iterator::next(&mut narrow),
        Iterator::next(&mut flag),
    ) {
        (Absent, Absent, Absent, Absent) => (first, second, third, fourth),
        _ => (0, 0, 0, 0),
    }
}

#[cfg(rustc_oracle)]
fn main() {
    let (first, second, third, fourth) = observe();
    println!("{first} {second} {third} {fourth}");
}

#[cfg(not(rustc_oracle))]
unsafe extern "C" {
    fn report_generator(first: u8, second: u8, third: u8, fourth: u8);
}

#[cfg(not(rustc_oracle))]
#[unsafe(no_mangle)]
pub extern "C" fn inspect_generator() {
    let (first, second, third, fourth) = observe();
    unsafe { report_generator(first, second, third, fourth) };
}

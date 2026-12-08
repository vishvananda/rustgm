#![cfg_attr(not(rustc_oracle), feature(no_core))]
#![cfg_attr(not(rustc_oracle), no_core)]

extern crate base;

#[cfg(not(rustc_oracle))]
use base::{
    Iterator, Maybe,
    Maybe::{Absent, Present},
};
#[cfg(rustc_oracle)]
use core::option::{
    Option as Maybe,
    Option::{None as Absent, Some as Present},
};

fn item(value: Maybe<u8>) -> u8 {
    match value {
        Present(value) => value,
        Absent => 255u8,
    }
}

fn observe() -> (u8, u8, u8, u8) {
    let mut iterator = base::stream(19u8);
    (
        item(Iterator::next(&mut iterator)),
        item(Iterator::next(&mut iterator)),
        item(Iterator::next(&mut iterator)),
        item(Iterator::next(&mut iterator)),
    )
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

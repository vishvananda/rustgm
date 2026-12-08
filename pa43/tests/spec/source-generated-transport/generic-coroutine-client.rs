#![cfg_attr(not(rustc_oracle), feature(no_core))]
#![cfg_attr(not(rustc_oracle), no_core)]
#![cfg_attr(rustc_oracle, feature(coroutine_trait))]

extern crate base;

#[cfg(not(rustc_oracle))]
use base::{Coroutine, Pin, State};
#[cfg(rustc_oracle)]
use core::{
    ops::{Coroutine, CoroutineState as State},
    pin::Pin,
};

#[cfg(rustc_oracle)]
fn pin<T>(value: &mut T) -> Pin<&mut T> {
    unsafe { Pin::new_unchecked(value) }
}

#[cfg(not(rustc_oracle))]
fn pin<T>(value: &mut T) -> Pin<&mut T> {
    Pin { pointer: value }
}

fn observe() -> (u8, u8, u8, u32) {
    let mut first = base::generic_coroutine::<u32, 3>(131);
    let mut second = base::generic_coroutine::<u32, 19>(151);
    let start = match Coroutine::resume(pin(&mut first), 11) {
        State::Yielded((11, mark)) => mark,
        _ => 0,
    };
    let distinct = match Coroutine::resume(pin(&mut second), 13) {
        State::Yielded((13, mark)) => mark,
        _ => 0,
    };
    let saved = match Coroutine::resume(pin(&mut first), 170_003) {
        State::Yielded((131, mark)) => mark,
        _ => 0,
    };
    let complete = match Coroutine::resume(pin(&mut first), 41) {
        State::Complete(value) => value,
        _ => 0,
    };
    (start, distinct, saved, complete)
}

#[cfg(rustc_oracle)]
fn main() {
    let (first, second, third, returned) = observe();
    println!("{first} {second} {third} {returned}");
}

#[cfg(not(rustc_oracle))]
unsafe extern "C" {
    fn report_coroutine(first: u8, second: u8, third: u8, returned: u32);
}

#[cfg(not(rustc_oracle))]
#[unsafe(no_mangle)]
pub extern "C" fn inspect_coroutine() {
    let (first, second, third, returned) = observe();
    unsafe { report_coroutine(first, second, third, returned) };
}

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

fn yielded(state: State<u8, u32>) -> u8 {
    match state {
        State::Yielded(value) => value,
        State::Complete(_) => 0u8,
    }
}

fn observe() -> (u8, u8, u8, u32) {
    let mut coroutine = base::coroutine(19u8);
    let first = yielded(Coroutine::resume(pin(&mut coroutine), 11u8));
    let second = yielded(Coroutine::resume(pin(&mut coroutine), 42u8));
    let third = yielded(Coroutine::resume(pin(&mut coroutine), 3u8));
    let returned = match Coroutine::resume(pin(&mut coroutine), 7u8) {
        State::Complete(value) => value,
        State::Yielded(_) => 0u32,
    };
    (first, second, third, returned)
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

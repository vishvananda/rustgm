#![cfg_attr(not(rustc_oracle), feature(no_core))]
#![cfg_attr(not(rustc_oracle), no_core)]

extern crate base;

#[cfg(not(rustc_oracle))]
use base::{Context, Future, Pin, Poll};
#[cfg(rustc_oracle)]
use std::{
    future::Future,
    pin::Pin,
    task::{Context, Poll, Waker},
};

#[cfg(not(rustc_oracle))]
fn context(marker: &()) -> Context<'_> {
    Context { _marker: marker }
}

#[cfg(rustc_oracle)]
fn context(_: &()) -> Context<'static> {
    Context::from_waker(Waker::noop())
}

fn pinned<T>(future: &mut T) -> Pin<&mut T> {
    #[cfg(rustc_oracle)]
    return unsafe { Pin::new_unchecked(future) };
    #[cfg(not(rustc_oracle))]
    Pin { pointer: future }
}

macro_rules! single {
    ($name:ident, $constructor:ident) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(value: u32) -> u32 {
            let mut future = base::$constructor(value);
            let marker = ();
            let mut context = context(&marker);
            match Future::poll(pinned(&mut future), &mut context) {
                Poll::Ready(_) => 0,
                Poll::Pending => match Future::poll(pinned(&mut future), &mut context) {
                    Poll::Ready(result) => result,
                    Poll::Pending => 1,
                },
            }
        }
    };
}

single!(resume, suspends);
single!(resume_block, suspends_in_block);

macro_rules! sequence {
    ($name:ident, $ty:ty) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(saved: $ty, left: &mut u32, right: &mut u32) -> $ty {
            let marker = ();
            let mut context = context(&marker);
            let mut future = base::suspends_twice(saved, *left, *right);
            match Future::poll(pinned(&mut future), &mut context) {
                Poll::Pending => {}
                Poll::Ready(_) => return 0,
            }
            *left = 0;
            match Future::poll(pinned(&mut future), &mut context) {
                Poll::Pending => {}
                Poll::Ready(_) => return 1,
            }
            *right = 0;
            match Future::poll(pinned(&mut future), &mut context) {
                Poll::Ready((kept, first, second)) => {
                    *left = first;
                    *right = second;
                    kept
                }
                Poll::Pending => 2,
            }
        }
    };
}

sequence!(resume_byte, u8);
sequence!(resume_word, u32);

macro_rules! generic_block {
    ($name:ident, $ty:ty, $value:literal) => {
        #[unsafe(no_mangle)]
        pub extern "C" fn $name(saved: $ty, copy: &mut $ty, value: &mut u32) -> $ty {
            let marker = ();
            let mut context = context(&marker);
            let mut future = base::generic_block::<$ty, $value>(saved);
            match Future::poll(pinned(&mut future), &mut context) {
                Poll::Pending => {}
                Poll::Ready(_) => return 0,
            }
            match Future::poll(pinned(&mut future), &mut context) {
                Poll::Ready((saved, kept, result)) => {
                    *copy = kept;
                    *value = result;
                    saved
                }
                Poll::Pending => 1,
            }
        }
    };
}

generic_block!(block_byte, u8, 0x8000_0023);
generic_block!(block_word, u32, 0x8000_0041);

#[unsafe(no_mangle)]
pub extern "C" fn resume_partial(first: &mut u32, second: &mut u32) -> u32 {
    let marker = ();
    let mut context = context(&marker);
    let mut future = base::partial_pair(*first, *second);
    match Future::poll(pinned(&mut future), &mut context) {
        Poll::Pending => {}
        Poll::Ready(_) => return 0,
    }
    *first = 0;
    *second = 0;
    match Future::poll(pinned(&mut future), &mut context) {
        Poll::Ready((saved, rest, child)) => {
            *first = saved;
            *second = rest;
            child
        }
        Poll::Pending => 1,
    }
}

#[cfg(rustc_oracle)]
fn main() {
    assert_eq!(resume(37), 37);
    assert_eq!(resume(0x8000_0007), 0x8000_0007);
    assert_eq!(resume_block(29), 29);
    assert_eq!(resume_block(0x8000_001f), 0x8000_001f);
    let (mut left, mut right) = (41, 0x8000_000b);
    assert_eq!(resume_byte(173, &mut left, &mut right), 173);
    assert_eq!((left, right), (41, 0x8000_000b));
    let (mut left, mut right) = (57, 0x8000_0011);
    assert_eq!(resume_word(0x8000_0019, &mut left, &mut right), 0x8000_0019);
    assert_eq!((left, right), (57, 0x8000_0011));
    let (mut byte, mut value) = (0, 0);
    assert_eq!(block_byte(173, &mut byte, &mut value), 173);
    assert_eq!((byte, value), (173, 0x8000_0023));
    let (mut word, mut value) = (0, 0);
    assert_eq!(block_word(0x8000_00e1, &mut word, &mut value), 0x8000_00e1);
    assert_eq!((word, value), (0x8000_00e1, 0x8000_0041));
    let (mut first, mut second) = (37, 0x8000_0047);
    assert_eq!(resume_partial(&mut first, &mut second), 71);
    assert_eq!((first, second), (37, 0x8000_0047));
    println!("separate client resumed imported functions and async blocks with their saved locals");
}

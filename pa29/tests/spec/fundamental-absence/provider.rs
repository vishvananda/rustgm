#![feature(fundamental)]
#![allow(internal_features)]

// Like core's `Fn` traits and `Sized`, a `#[fundamental]` trait promises that
// this crate will not add an implementation for an existing type later.
#[fundamental]
pub trait Marker {
    fn mark(&self) -> u8;
}

// An ordinary trait makes no such promise.
pub trait Plain {
    fn plain(&self) -> u8;
}

pub struct Tag;

impl Marker for Tag {
    fn mark(&self) -> u8 {
        40
    }
}

impl Plain for Tag {
    fn plain(&self) -> u8 {
        40
    }
}

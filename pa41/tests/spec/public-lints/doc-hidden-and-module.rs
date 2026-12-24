//! Crate documentation.
#![deny(missing_docs, unreachable_pub)]

pub mod sub;

mod sealed {
    pub trait Tag<const N: usize> {
        type Out;
    }
    impl Tag<1> for () {
        type Out = u8;
    }

    pub trait Bound {}
    impl Bound for u8 {}
}

/// Public trait taking a marker argument from a private module.
pub trait Marked<A> {}

mod inner {
    pub enum Marker {}
    impl super::Marked<Marker> for u8 {}
}

/// Public type using a sealed trait projection.
pub type Tagged<const N: usize> = <() as sealed::Tag<N>>::Out;

/// Public function using a sealed trait bound.
pub fn bounded<T: sealed::Bound>(x: T) -> T {
    x
}

/// Public documented type.
pub struct Visible(pub u8);

impl Visible {
    /// Inherent public method on a reachable type.
    pub fn get(&self) -> u8 {
        self.0
    }
}

#[doc(hidden)]
impl Visible {
    pub fn hidden_method(&self) -> u8 {
        self.0
    }
}

#[doc(hidden)]
pub struct Hidden(pub u8);

impl Hidden {
    pub fn omitted(&self) -> u8 {
        self.0
    }
}

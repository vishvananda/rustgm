#![deny(private_bounds, missing_docs)]
//! Crate docs.

trait Hidden {}
struct Private;
impl Hidden for u32 {}

mod sealed {
    pub trait Sealed {}
    impl Sealed for u32 {}
}

/// Exported alias with a sealed (pub-in-private-mod) trait bound is allowed.
pub type GoodSealed<T: sealed::Sealed> = T;

/// Public wrapper.
pub struct S<T>(T);

impl S<Private> {
    /// Allowed because receiver type is private.
    pub fn f<U: Hidden>() -> u32 { 17 }
}

#[doc(hidden)]
pub struct DocHiddenOwner;

impl DocHiddenOwner {
    pub fn undocumented_method() -> u32 { 25 }
}

#[cfg(alias_private_bound)]
/// Exported alias with private trait bound must fail.
pub type BadAlias<T: Hidden> = T;

fn main() {
    let x: GoodSealed<u32> = 1;
    println!("{}", x + S::<Private>::f::<u32>() + DocHiddenOwner::undocumented_method());
}

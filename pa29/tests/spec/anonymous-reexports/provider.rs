pub trait Truncate {
    fn truncate(self) -> u8;
    fn shorten(self) -> u8;
}

impl Truncate for u32 {
    fn truncate(self) -> u8 {
        self as u8
    }

    fn shorten(self) -> u8 {
        (self % 256) as u8
    }
}

pub trait Widen {
    fn widen(self) -> u64;
}

impl Widen for u8 {
    fn widen(self) -> u64 {
        self as u64
    }
}

pub trait Hidden {
    fn hidden(self) -> u8;
}

impl Hidden for u8 {
    fn hidden(self) -> u8 {
        self
    }
}

pub trait Quiet {
    fn quiet(self) -> u8;
}

impl Quiet for u8 {
    fn quiet(self) -> u8 {
        self
    }
}

// The num_conv shape: a public module of unnamed public re-exports.
pub mod prelude {
    pub use crate::{Truncate as _, Widen as _};
}

// A glob inside the provider carries the unnamed re-exports onward.
pub mod nested {
    pub use crate::prelude::*;
}

// Unnamed imports that are not public do not reach another crate's glob.
pub mod limited {
    pub(crate) use crate::Hidden as _;
    #[allow(unused_imports)]
    use crate::Quiet as _;

    pub fn local(value: u8) -> u8 {
        value.hidden() + value.quiet()
    }
}

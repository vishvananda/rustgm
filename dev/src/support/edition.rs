//! Defining language semantics, shared by source parsing and imported bodies.
//! This identity is not a metadata wire tag or a claim of driver support.

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Edition {
    Rust2015,
    Rust2018,
    Rust2021,
    #[default]
    Rust2024,
}

/// An edition before 2021.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Legacy {
    Rust2015,
    Rust2018,
}

impl Edition {
    /// Returns the older edition for rules whose pre-2021 behavior differs.
    #[must_use]
    pub const fn legacy(self) -> Option<Legacy> {
        match self {
            Self::Rust2015 => Some(Legacy::Rust2015),
            Self::Rust2018 => Some(Legacy::Rust2018),
            Self::Rust2021 | Self::Rust2024 => None,
        }
    }

    /// Rules that changed only in 2024 keep one shared behavior before it.
    #[must_use]
    pub const fn before_2024(self) -> bool {
        match self {
            Self::Rust2015 | Self::Rust2018 | Self::Rust2021 => true,
            Self::Rust2024 => false,
        }
    }
}

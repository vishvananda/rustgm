#[derive(Clone, Copy, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
#[repr(u8)]
pub(crate) enum Edition {
    E2015,
    E2018,
    E2021,
    #[default]
    E2024,
}

impl Edition {
    pub(crate) fn prelude(self) -> [&'static str; 2] {
        [
            "prelude",
            match self {
                Self::E2015 => "rust_2015",
                Self::E2018 => "rust_2018",
                Self::E2021 => "rust_2021",
                Self::E2024 => "rust_2024",
            },
        ]
    }

    pub(crate) fn from_wire(value: u8) -> Option<Self> {
        Some(match value {
            0 => Self::E2015,
            1 => Self::E2018,
            2 => Self::E2021,
            3 => Self::E2024,
            _ => return None,
        })
    }

    pub(crate) fn parse(value: &[u8]) -> Option<Self> {
        Some(match value {
            b"2015" => Self::E2015,
            b"2018" => Self::E2018,
            b"2021" => Self::E2021,
            b"2024" => Self::E2024,
            _ => return None,
        })
    }
}

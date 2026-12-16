//! Binary operators shared by parsing, numeric evaluation and lowering.
pub(crate) const ASSIGNMENT: u8 = 1;
pub(crate) const RANGE: u8 = 2;
pub(crate) const LOGICAL_OR: u8 = 3;
pub(crate) const LOGICAL_AND: u8 = 4;
pub(crate) const COMPARISON: u8 = 5;
pub(crate) const CAST: u8 = 12;

macro_rules! binary_operators {
    ($($precedence:expr => {$($operator:ident $spelling:literal),+}),+ $(,)?) => {
        #[derive(Clone, Copy, PartialEq, Eq)]
        pub(crate) enum BinaryOp { $($($operator),+),+ }

        impl BinaryOp {
            pub(crate) fn parse(spelling: &str) -> Option<Self> {
                match spelling {
                    $($($spelling => Some(Self::$operator),)+)+
                    _ => None,
                }
            }

            pub(crate) fn spelling(self) -> &'static str {
                match self { $($ (Self::$operator => $spelling,)+)+ }
            }

            pub(crate) fn precedence(self) -> u8 {
                match self { $($(Self::$operator)|+ => $precedence,)+ }
            }
        }
    };
}

binary_operators! {
    ASSIGNMENT => { Assign "=", AddAssign "+=", SubAssign "-=", MulAssign "*=",
                    DivAssign "/=", RemAssign "%=", AndAssign "&=", OrAssign "|=",
                    XorAssign "^=", ShlAssign "<<=", ShrAssign ">>=" },
    LOGICAL_OR => { Or "||" },
    LOGICAL_AND => { And "&&" },
    COMPARISON => { Eq "==", Ne "!=", Lt "<", Le "<=", Gt ">", Ge ">=" },
    6 => { BitOr "|" },
    7 => { BitXor "^" },
    8 => { BitAnd "&" },
    9 => { Shl "<<", Shr ">>" },
    10 => { Add "+", Sub "-" },
    11 => { Mul "*", Div "/", Rem "%" },
}

impl BinaryOp {
    pub(crate) fn compound_operator(self) -> Self {
        use BinaryOp::{
            Add, AddAssign, AndAssign, BitAnd, BitOr, BitXor, Div, DivAssign, Mul, MulAssign,
            OrAssign, Rem, RemAssign, Shl, ShlAssign, Shr, ShrAssign, Sub, SubAssign, XorAssign,
        };
        match self {
            AddAssign => Add,
            SubAssign => Sub,
            MulAssign => Mul,
            DivAssign => Div,
            RemAssign => Rem,
            AndAssign => BitAnd,
            OrAssign => BitOr,
            XorAssign => BitXor,
            ShlAssign => Shl,
            ShrAssign => Shr,
            _ => unreachable!(),
        }
    }
}

//! Checked integer operations shared by CFG construction and native emission.
use super::Primitive;
use crate::{lex::token::Punctuation, support::bindings::LangItem};

#[derive(Clone, Copy)]
pub(crate) enum ArithmeticCheck {
    Overflow(LangItem),
    Division {
        zero: LangItem,
        overflow: Option<LangItem>,
    },
    Shift(LangItem),
}

impl ArithmeticCheck {
    pub(crate) fn binary(operator: Punctuation, primitive: Primitive) -> Option<Self> {
        let (signed, _) = primitive.integer()?;
        Some(match operator {
            Punctuation::Plus => Self::Overflow(LangItem::PanicAddOverflow),
            Punctuation::Minus => Self::Overflow(LangItem::PanicSubOverflow),
            Punctuation::Star => Self::Overflow(LangItem::PanicMulOverflow),
            Punctuation::Slash => Self::Division {
                zero: LangItem::PanicDivZero,
                overflow: signed.then_some(LangItem::PanicDivOverflow),
            },
            Punctuation::Percent => Self::Division {
                zero: LangItem::PanicRemZero,
                overflow: signed.then_some(LangItem::PanicRemOverflow),
            },
            Punctuation::ShiftLeft => Self::Shift(LangItem::PanicShlOverflow),
            Punctuation::ShiftRight => Self::Shift(LangItem::PanicShrOverflow),
            _ => return None,
        })
    }

    pub(crate) const fn roles(self) -> [Option<LangItem>; 2] {
        match self {
            Self::Overflow(cause) | Self::Shift(cause) => [Some(cause), None],
            Self::Division { zero, overflow } => [Some(zero), overflow],
        }
    }
}

pub(crate) fn negation(primitive: Primitive, literal: bool) -> Option<u16> {
    let (signed, bits) = primitive.integer()?;
    (signed && !literal).then_some(bits)
}

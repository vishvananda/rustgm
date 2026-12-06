//! Value reductions return the declared vector's lane type.
use super::{Declarations, Kind, SIMD_VECTOR_REQUIRED, SimdSelection, SimdShape, TypeId};
use crate::lex::token::Punctuation;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LaneReduction {
    Add { ordered: bool },
    Mul { ordered: bool },
    And,
    Or,
    Xor,
    Min,
    Max,
}

impl LaneReduction {
    pub(crate) const fn seeded(self) -> bool {
        matches!(
            self,
            Self::Add { ordered: true } | Self::Mul { ordered: true }
        )
    }

    pub(super) const fn const_executable(self) -> bool {
        !matches!(
            self,
            Self::Add { ordered: false } | Self::Mul { ordered: false }
        )
    }

    const fn arithmetic(self) -> bool {
        matches!(self, Self::Add { .. } | Self::Mul { .. })
    }

    pub(crate) const fn operator(self) -> Punctuation {
        match self {
            Self::Add { .. } => Punctuation::Plus,
            Self::Mul { .. } => Punctuation::Star,
            Self::And => Punctuation::And,
            Self::Or => Punctuation::Or,
            Self::Xor => Punctuation::Caret,
            Self::Min => Punctuation::Less,
            Self::Max => Punctuation::Greater,
        }
    }
}

impl SimdSelection {
    pub(crate) fn reduction_lanes(
        &self,
        facts: &Declarations,
        operation: LaneReduction,
    ) -> Result<(TypeId, u64), &'static str> {
        let SimdShape::Ready { lane, count } =
            facts.aggregates.simd_shape(&facts.types, self.inputs[0])?
        else {
            return Err(SIMD_VECTOR_REQUIRED);
        };
        if !matches!(facts.types.kind(lane), Some(Kind::Primitive(primitive))
            if primitive.integer().is_some() || operation.arithmetic() && primitive.is_float())
        {
            return Err(
                "invalid monomorphization of a SIMD reduction: unsupported vector element type",
            );
        }
        if self.output != lane || operation.seeded() && self.inputs[1] != lane {
            return Err(
                "invalid monomorphization of a SIMD reduction: expected the vector element type for the scalar input and result",
            );
        }
        Ok((lane, count))
    }
}

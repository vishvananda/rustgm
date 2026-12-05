//! Straight-line scalar operations retain their authored values and evaluation order.
use crate::{
    body::ir::{Action, BinaryOperands, Body, Rvalue, ScalarId, Statement, Terminator, ValueId},
    lex::token::Punctuation,
    sema::model::Cast,
    syntax::ast::Unary,
    types::TypeId,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Segment {
    pub(super) values: u32,
    pub(super) scalars: u32,
    pub(super) result: ValueId,
}

impl Segment {
    pub(super) const START: u32 = 11;
    pub(super) const ADDED_STATEMENTS: usize = 15;
    pub(super) const ADDED_SCALARS: usize = 3;
    pub(super) const ADDED_VALUES: usize = 6;

    pub(super) fn from_source(body: &Body) -> Result<Self, &'static str> {
        let [block] = body.blocks.as_slice() else {
            return Err("scalar future source requires one checked block");
        };
        let Terminator::Return(result) = block.terminator else {
            return Err("scalar future source requires an actual return value");
        };
        let segment = Self::new(body.values.len(), body.scalars.len(), result)?;
        if block.start != 0 || block.end != segment.values {
            return Err("scalar future source has an invalid evaluation range");
        }
        segment.validate(body, &body.statements, body.result)?;
        Ok(segment)
    }

    pub(super) fn from_poll(body: &Body, result: TypeId) -> Result<Self, &'static str> {
        let [returned] = body.arguments.as_slice() else {
            return Err("poll Ready construction requires the actual source return");
        };
        let values = body
            .values
            .len()
            .checked_sub(Self::ADDED_VALUES)
            .ok_or("poll lost its checked source values")?;
        let scalars = body
            .scalars
            .len()
            .checked_sub(Self::ADDED_SCALARS)
            .ok_or("poll lost its checked source scalars")?;
        let segment = Self::new(values, scalars, *returned)?;
        let statements = segment.statements(body)?;
        segment.validate(body, statements, result)?;
        Ok(segment)
    }

    fn new(values: usize, scalars: usize, result: ValueId) -> Result<Self, &'static str> {
        let values = u32::try_from(values).map_err(|_| "too many scalar poll values")?;
        let scalars = u32::try_from(scalars).map_err(|_| "too many scalar poll literals")?;
        if values.checked_add(16).is_none() || scalars > values || result.0 >= values {
            return Err("scalar poll source range is invalid");
        }
        Ok(Self {
            values,
            scalars,
            result,
        })
    }

    pub(super) const fn value(self, offset: u32) -> ValueId {
        ValueId(self.values + offset)
    }

    pub(super) const fn scalar(self, offset: u32) -> ScalarId {
        ScalarId(self.scalars + offset)
    }

    pub(super) const fn ready_at(self) -> u32 {
        Self::START + self.values
    }

    fn statements(self, body: &Body) -> Result<&[Statement], &'static str> {
        body.statements
            .get(Self::START as usize..self.ready_at() as usize)
            .ok_or("poll lost its checked source statements")
    }

    fn validate(
        self,
        body: &Body,
        statements: &[Statement],
        result: TypeId,
    ) -> Result<(), &'static str> {
        if statements.len() != self.values as usize
            || body.values[self.result.0 as usize].ty != result
        {
            return Err("scalar poll source has a different evaluation range or result");
        }
        for (id, statement) in (0..self.values).zip(statements) {
            let value = body.values[id as usize];
            let operation = Operation::of(value.kind).filter(|op| op.precedes(id, self.scalars));
            if operation.is_none()
                || !matches!(statement.action, Action::Evaluate(actual) if actual==ValueId(id))
            {
                return Err("future poll requires checked straight-line scalar operations");
            }
        }
        Ok(())
    }

    pub(super) fn matches(self, source: &Body, poll: &Body) -> Result<bool, &'static str> {
        let source_statements = self.statements(poll)?;
        Ok(
            poll.scalars.get(..self.scalars as usize) == Some(source.scalars.as_slice())
                && source
                    .values
                    .iter()
                    .zip(&poll.values)
                    .all(|(original, retained)| {
                        original.ty == retained.ty
                            && Operation::of(original.kind) == Operation::of(retained.kind)
                    })
                && source
                    .statements
                    .iter()
                    .zip(source_statements)
                    .all(|(original, retained)| original.source == retained.source),
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Literal(ScalarId),
    Unary(Unary, ValueId, bool),
    Binary(Punctuation, BinaryOperands, ValueId, ValueId),
    Convert(Cast, ValueId),
}

impl Operation {
    fn of(value: Rvalue) -> Option<Self> {
        Some(match value {
            Rvalue::Scalar(id) => Self::Literal(id),
            Rvalue::Unary {
                operator: operator @ (Unary::Negate | Unary::Not),
                operand,
                literal,
            } => Self::Unary(operator, operand, literal),
            Rvalue::Binary {
                operator,
                operands,
                left,
                right,
            } => Self::Binary(operator, operands, left, right),
            Rvalue::Cast {
                kind:
                    kind @ (Cast::IntegerToInteger
                    | Cast::IntegerToFloat
                    | Cast::FloatToInteger
                    | Cast::FloatToFloat
                    | Cast::BoolToInteger
                    | Cast::CharToInteger
                    | Cast::U8ToChar),
                operand,
                direct_variant: false,
            } => Self::Convert(kind, operand),
            _ => return None,
        })
    }

    fn precedes(self, value: u32, scalars: u32) -> bool {
        match self {
            Self::Literal(id) => id.0 < scalars,
            Self::Unary(_, input, _) | Self::Convert(_, input) => input.0 < value,
            Self::Binary(_, _, left, right) => left.0 < value && right.0 < value,
        }
    }
}

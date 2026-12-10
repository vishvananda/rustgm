//! Straight-line scalar operations retain their authored values and evaluation order.
use crate::{
    body::ir::{
        Action, BinaryOperands, Body, LocalId, LocalKind, Place, ProjectionId, ProjectionKind,
        Rvalue, ScalarId, Statement, Terminator, ValueId,
    },
    lex::token::Punctuation,
    sema::model::Cast,
    syntax::ast::Unary,
    types::TypeId,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Segment {
    pub(super) values: u32,
    pub(super) scalars: u32,
    pub(super) captures: u32,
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
        let segment = Self::new(
            body.values.len(),
            body.scalars.len(),
            body.locals.len(),
            result,
        )?;
        let before = segment.source_exit() as usize;
        let end = before + usize::from(segment.captures != 0);
        if block.start != 0 || block.end as usize != end || body.statements.len() != end {
            return Err("scalar future source has an invalid evaluation range");
        }
        for (index, (local, statement)) in
            (0..segment.captures).zip(body.locals.iter().zip(&body.statements))
        {
            if local.kind != LocalKind::Parameter(index)
                || local.storage_parent != index.checked_sub(1).map(LocalId)
                || !matches!(statement.action, Action::StorageLive(id) if id == LocalId(index))
            {
                return Err("scalar future capture differs from its authored parameter storage");
            }
        }
        if let Some(statement) = body.statements.get(before)
            && !segment.ends_captures(statement.action, 0)
        {
            return Err("scalar future source lost its parameter storage endpoint");
        }
        segment.validate(
            body,
            &body.statements[segment.captures as usize..before],
            body.result,
            0,
        )?;
        Ok(segment)
    }

    pub(super) fn from_poll(
        body: &Body,
        result: TypeId,
        guards: usize,
    ) -> Result<Self, &'static str> {
        let [returned] = body.arguments.as_slice() else {
            return Err("poll Ready construction requires the actual source return");
        };
        let values = body
            .values
            .len()
            .checked_sub(Self::ADDED_VALUES + guards)
            .ok_or("poll lost its checked source values")?;
        let scalars = body
            .scalars
            .len()
            .checked_sub(Self::ADDED_SCALARS)
            .ok_or("poll lost its checked source scalars")?;
        let captures = body
            .locals
            .len()
            .checked_sub(2)
            .ok_or("poll lost its actual frame parameters")?;
        let segment = Self::new(values, scalars, captures, *returned)?;
        let statements = segment.statements(body)?;
        segment.validate(body, statements, result, 2)?;
        Ok(segment)
    }

    fn new(
        values: usize,
        scalars: usize,
        captures: usize,
        result: ValueId,
    ) -> Result<Self, &'static str> {
        let values = u32::try_from(values).map_err(|_| "too many scalar poll values")?;
        let scalars = u32::try_from(scalars).map_err(|_| "too many scalar poll literals")?;
        let captures = u32::try_from(captures).map_err(|_| "too many scalar captures")?;
        let fits = captures
            .checked_mul(3)
            .and_then(|steps| steps.checked_add(values))
            .and_then(|steps| steps.checked_add(16))
            .is_some();
        if !fits || scalars > values || result.0 >= values {
            return Err("scalar poll source range is invalid");
        }
        Ok(Self {
            values,
            scalars,
            captures,
            result,
        })
    }

    pub(super) const fn value(self, offset: u32) -> ValueId {
        ValueId(self.values + offset)
    }

    pub(super) const fn scalar(self, offset: u32) -> ScalarId {
        ScalarId(self.scalars + offset)
    }

    pub(super) const PIN: LocalId = LocalId(0);
    pub(super) const CONTEXT: LocalId = LocalId(1);

    pub(super) const fn capture_local(index: u32) -> LocalId {
        LocalId(2 + index)
    }

    pub(super) const fn ready_at(self) -> u32 {
        self.transfers_at() + 2 * self.captures + self.values
    }

    pub(super) const fn source_exit(self) -> u32 {
        self.captures + self.values
    }

    pub(super) const fn transfers_at(self) -> u32 {
        Self::START + self.captures
    }

    pub(super) fn end(self) -> u32 {
        self.ready_at() + 4 + u32::from(self.captures != 0)
    }

    pub(super) const fn ends_captures(self, action: Action, base: u32) -> bool {
        match action {
            Action::StorageDead(LocalId(id)) => self.captures == 1 && id == base,
            Action::StorageEnd {
                first: LocalId(first),
                last: LocalId(last),
            } => self.captures > 1 && first == base && last == base + self.captures - 1,
            _ => false,
        }
    }

    fn statements(self, body: &Body) -> Result<&[Statement], &'static str> {
        body.statements
            .get((self.transfers_at() + 2 * self.captures) as usize..self.ready_at() as usize)
            .ok_or("poll lost its checked source statements")
    }

    fn validate(
        self,
        body: &Body,
        statements: &[Statement],
        result: TypeId,
        local_base: u32,
    ) -> Result<(), &'static str> {
        if statements.len() != self.values as usize
            || body.values[self.result.0 as usize].ty != result
        {
            return Err("scalar poll source has a different evaluation range or result");
        }
        for (id, statement) in (0..self.values).zip(statements) {
            let value = body.values[id as usize];
            let operation = Operation::of(value.kind, local_base)
                .filter(|op| op.precedes(id, self.scalars, self.captures));
            if operation.is_none()
                || !matches!(statement.action, Action::Evaluate(actual) if actual==ValueId(id))
            {
                return Err("future poll requires checked straight-line scalar operations");
            }
        }
        Ok(())
    }

    pub(super) fn validate_captures(
        self,
        body: &Body,
        captures: &[TypeId],
    ) -> Result<(), &'static str> {
        if captures.len() != self.captures as usize {
            return Err("poll capture count differs from its actual frame");
        }
        for (index, &ty) in (0..self.captures).zip(captures) {
            let binding = Self::capture_local(index);
            let local = &body.locals[binding.0 as usize];
            let parent = LocalId(binding.0 - 1);
            let projection = ProjectionId(index + 3);
            let field = &body.projections[projection.0 as usize];
            let live = &body.statements[(Self::START + index) as usize];
            let transfer = (self.transfers_at() + 2 * index) as usize;
            let project = &body.statements[transfer];
            let take = &body.statements[transfer + 1];
            if local.kind != LocalKind::Binding
                || local.ty != ty
                || local.storage_parent != Some(parent)
                || field.ty != ty
                || field.base != Place::Projection(ProjectionId(1))
                || !matches!(field.kind, ProjectionKind::FutureField(actual) if actual == index + 1)
                || !matches!(live.action, Action::StorageLive(id) if id == binding)
                || project.source != body.root_site()
                || take.source != body.root_site()
                || !matches!(project.action, Action::Project(id) if id == projection)
                || !matches!(take.action, Action::FutureTake { projection: actual, target } if actual == projection && target == binding)
            {
                return Err(
                    "poll changes its actual owned capture transfer after entering the running state",
                );
            }
        }
        Ok(())
    }

    pub(super) fn matches(self, source: &Body, poll: &Body) -> Result<bool, &'static str> {
        let source_statements = self.statements(poll)?;
        let captured = self.captures as usize;
        let poll_live = poll
            .statements
            .get(Self::START as usize..self.transfers_at() as usize)
            .ok_or("poll lost its authored input initialization")?;
        let source_exit = source.statements.get(self.source_exit() as usize);
        let poll_exit = if captured != 0 {
            poll.statements.get(self.ready_at() as usize + 2)
        } else {
            None
        };
        Ok(
            poll.scalars.get(..self.scalars as usize) == Some(source.scalars.as_slice())
                && source
                    .values
                    .iter()
                    .zip(&poll.values)
                    .all(|(original, retained)| {
                        original.ty == retained.ty
                            && Operation::of(original.kind, 0) == Operation::of(retained.kind, 2)
                    })
                && source.locals.iter().zip(poll.locals.iter().skip(2)).all(
                    |(original, retained)| {
                        original.ty == retained.ty
                            && original.scope == retained.scope
                            && original.definition == retained.definition
                            && original.mutable == retained.mutable
                            && original.source == retained.source
                    },
                )
                && source.statements[..self.source_exit() as usize]
                    .iter()
                    .zip(poll_live.iter().chain(source_statements))
                    .all(|(original, retained)| original.source == retained.source)
                && source_exit.map(|statement| statement.source)
                    == poll_exit.map(|statement| statement.source),
        )
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Operation {
    Literal(ScalarId),
    Capture(LocalId),
    Unary(Unary, ValueId, bool),
    Binary(Punctuation, BinaryOperands, ValueId, ValueId),
    Convert(Cast, ValueId),
}

impl Operation {
    fn of(value: Rvalue, local_base: u32) -> Option<Self> {
        Some(match value {
            Rvalue::Scalar(id) => Self::Literal(id),
            Rvalue::Read(Place::Local(id)) => Self::Capture(LocalId(id.0.checked_sub(local_base)?)),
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
                    | Cast::U8ToChar
                    | Cast::Identity),
                operand,
                direct_variant: false,
            } => Self::Convert(kind, operand),
            _ => return None,
        })
    }

    fn precedes(self, value: u32, scalars: u32, captures: u32) -> bool {
        match self {
            Self::Literal(id) => id.0 < scalars,
            Self::Capture(id) => id.0 < captures,
            Self::Unary(_, input, _) | Self::Convert(_, input) => input.0 < value,
            Self::Binary(_, _, left, right) => left.0 < value && right.0 < value,
        }
    }
}

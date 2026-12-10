//! Evaluated values refine type-level destruction when active variants need no cleanup.
use super::{Constant, Reader, View};
use crate::support::hash::HashSet;
use crate::types::{
    ItemId, Kind, Primitive, TypeId,
    aggregate::{FieldDestruction, ShapeReadiness},
};

struct Inspection<'a> {
    reader: Reader<'a>,
    pending: Vec<(TypeId, Constant)>,
    seen: HashSet<(TypeId, Constant)>,
    steps: usize,
}

impl Reader<'_> {
    /// Whether the outer nominal type itself owns a custom destructor, so no
    /// concrete value of this type can ever be drop-free.
    #[must_use]
    pub(crate) fn always_needs_drop(self, ty: TypeId) -> bool {
        let Some(Kind::Adt(item, _)) = self.facts.types.kind(ty) else {
            return false;
        };
        if self.facts.aggregates.destruction(item) == Some(FieldDestruction::Never) {
            return false;
        }
        self.facts.destructors.has_declared(item)
            || self.facts.destructors.async_item(item).is_some()
    }

    /// Check whether an evaluated constant value still requires runtime cleanup.
    /// Active enum variants and empty arrays refine the conservative type fact,
    /// while custom `Drop`/`AsyncDrop` implementations and unresolved forms stay required.
    /// # Errors
    /// Rejects malformed typed values and exhausted value-graph work.
    pub(crate) fn value_needs_drop_work(
        self,
        ty: TypeId,
        value: Constant,
    ) -> Result<(bool, usize), &'static str> {
        let mut inspection = Inspection {
            reader: self,
            pending: vec![(ty, value)],
            seen: HashSet::default(),
            steps: 0,
        };
        let needed = inspection.inspect()?;
        Ok((needed, inspection.steps))
    }
}

impl Inspection<'_> {
    fn inspect(&mut self) -> Result<bool, &'static str> {
        while let Some((ty, value)) = self.pending.pop() {
            self.charge(1)?;
            if !self.seen.insert((ty, value)) {
                continue;
            }
            let kind = self
                .reader
                .facts
                .types
                .kind(ty)
                .ok_or("invalid constant drop value type")?;
            if self.inspect_kind(ty, kind, value)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn inspect_kind(
        &mut self,
        ty: TypeId,
        kind: Kind,
        value: Constant,
    ) -> Result<bool, &'static str> {
        match kind {
            Kind::Never
            | Kind::Primitive(_)
            | Kind::Pointer { .. }
            | Kind::Reference { .. }
            | Kind::Function { .. }
            | Kind::FunctionItem { .. }
            | Kind::Array { length: 0, .. } => Ok(false),
            Kind::Adt(item, _) => self.nominal(item, ty, value),
            Kind::Array { element, length } => self.sequence(element, Some(length), value),
            Kind::Slice(element) => self.sequence(element, None, value),
            Kind::Tuple(fields) => self.push_fields(fields, value),
            Kind::Pattern {
                base: environment, ..
            }
            | Kind::Closure { environment, .. } => {
                self.push(environment, value)?;
                Ok(false)
            }
            Kind::Opaque(id, _) => Ok(!self
                .reader
                .facts
                .types
                .opaque_declaration(id)
                .is_some_and(|decl| decl.copies.copy)),
            Kind::Future { .. }
            | Kind::Dynamic { .. }
            | Kind::Foreign(_)
            | Kind::ArrayTerm { .. }
            | Kind::Parameter(_)
            | Kind::Projection(_) => Ok(true),
        }
    }

    fn nominal(&mut self, item: ItemId, ty: TypeId, value: Constant) -> Result<bool, &'static str> {
        let Some(policy) = self.reader.facts.aggregates.destruction(item) else {
            return Ok(true);
        };
        if policy == FieldDestruction::Never {
            return Ok(false);
        }
        if self.reader.facts.destructors.has_declared(item)
            || self.reader.facts.destructors.async_item(item).is_some()
        {
            return Ok(true);
        }
        if policy == FieldDestruction::Suppressed {
            return Ok(false);
        }
        let ShapeReadiness::Ready(shape) = self
            .reader
            .facts
            .aggregates
            .try_shape(&self.reader.facts.types, ty)?
        else {
            return Ok(true);
        };
        let View::Product { variant, .. } = self.reader.view(value)? else {
            return Ok(true);
        };
        let ordinal = match variant {
            Some(variant) => {
                let info = self
                    .reader
                    .facts
                    .members
                    .variants
                    .get(variant.0 as usize)
                    .ok_or("invalid constant drop variant")?;
                if info.owner != item {
                    return Err("constant drop variant differs from its nominal owner");
                }
                info.ordinal as usize
            }
            None if shape.variants().len() == 1 => 0,
            None => return Ok(true),
        };
        let fields = shape
            .variants()
            .nth(ordinal)
            .ok_or("constant drop variant exceeds its shape")?
            .fields;
        self.push_fields(fields, value)
    }

    fn sequence(
        &mut self,
        element: TypeId,
        expected: Option<u64>,
        value: Constant,
    ) -> Result<bool, &'static str> {
        match self.reader.view(value)? {
            View::Repeat {
                value: item,
                length,
            } if expected.is_none_or(|want| want == length) => {
                if length != 0 {
                    self.push(element, item)?;
                }
                Ok(false)
            }
            View::Product {
                length,
                variant: None,
            } if expected.is_none_or(|want| want == length) => {
                for index in 0..length {
                    self.push(element, self.reader.field(value, index)?)?;
                }
                Ok(false)
            }
            View::Image { .. } | View::Bytes(_) | View::ByteRange { .. }
                if element == TypeId::primitive(Primitive::U8) =>
            {
                Ok(false)
            }
            _ => Ok(true),
        }
    }

    fn push_fields(
        &mut self,
        fields: crate::types::ListId,
        value: Constant,
    ) -> Result<bool, &'static str> {
        let types = self
            .reader
            .facts
            .types
            .list(fields)
            .ok_or("invalid constant drop fields")?;
        let View::Product { length, .. } = self.reader.view(value)? else {
            return Ok(true);
        };
        if usize::try_from(length).ok() != Some(types.len()) {
            return Err("constant drop product arity differs from its field types");
        }
        for (index, &ty) in types.iter().enumerate() {
            self.push(ty, self.reader.field(value, index as u64)?)?;
        }
        Ok(false)
    }

    fn push(&mut self, ty: TypeId, value: Constant) -> Result<(), &'static str> {
        self.charge(1)?;
        self.pending.push((ty, value));
        Ok(())
    }

    fn charge(&mut self, count: usize) -> Result<(), &'static str> {
        self.steps = self
            .steps
            .checked_add(count)
            .filter(|steps| *steps <= 4_000_000)
            .ok_or("evaluated destruction inspection work budget exceeded")?;
        Ok(())
    }
}

//! Evaluated storage refines the conservative type fact without following pointer slots.
mod ranges;
use super::{Constant, Error, Evaluator, Origin, Reader, View};
use crate::support::hash::HashSet;
use crate::types::{
    Kind, TypeId,
    aggregate::{ShapeReadiness, SharedMutation},
    interior_mutability::{Answer, Query},
};

struct Inspection<'a> {
    reader: Reader<'a>,
    types: Query<'a>,
    pending: Vec<(TypeId, Constant, bool)>,
    seen: HashSet<(TypeId, Constant, bool)>,
    steps: usize,
    references: bool,
    may_dangle: bool,
}
impl Reader<'_> {
    /// Refine owned storage using its actual array length and active variant.
    /// References and raw pointers describe their own slots, not their referents.
    /// This fact grants no auto trait, const write, or ordinary reference write.
    /// # Errors
    /// Rejects malformed typed values and exhausted storage-graph work.
    pub fn shared_mutation(self, ty: TypeId, value: Constant) -> Result<Answer, &'static str> {
        self.shared_mutation_work(ty, value)
            .map(|(answer, _)| answer)
    }
    pub(crate) fn shared_mutation_work(
        self,
        ty: TypeId,
        value: Constant,
    ) -> Result<(Answer, usize), &'static str> {
        self.inspect_storage(ty, value, false)
    }
    /// Check escaped references independently of owned storage and raw addresses.
    /// Named static backing is permitted by its actual symbolic origin. An owned
    /// value may contain interior storage, but a reference to a fresh allocation
    /// containing that storage cannot escape constant evaluation.
    /// # Errors
    /// Rejects malformed references, unfinished backing and exhausted graph work.
    pub fn shared_reference_storage(
        self,
        ty: TypeId,
        value: Constant,
    ) -> Result<Answer, &'static str> {
        self.shared_reference_work(ty, value)
            .map(|(answer, _)| answer)
    }
    pub(crate) fn shared_reference_work(
        self,
        ty: TypeId,
        value: Constant,
    ) -> Result<(Answer, usize), &'static str> {
        self.inspect_storage(ty, value, true)
    }
    fn inspect_storage(
        self,
        ty: TypeId,
        value: Constant,
        references: bool,
    ) -> Result<(Answer, usize), &'static str> {
        if !self.facts.aggregates.has_shared_mutation() {
            return Ok((Answer::Ordinary, 0));
        }
        let mut inspection = Inspection {
            reader: self,
            types: Query::new(&self.facts.types, &self.facts.aggregates),
            pending: vec![(ty, value, false)],
            seen: HashSet::default(),
            steps: 0,
            references,
            may_dangle: false,
        };
        let answer = inspection.inspect()?;
        Ok((answer, inspection.steps + inspection.types.work().steps))
    }
}
impl Evaluator<'_> {
    pub(super) fn checked_reference_result(
        &mut self,
        query: super::Query,
        ty: TypeId,
        value: Constant,
    ) -> Result<Constant, Error> {
        self.checked_reference_result_with(ty, value, |queries, message| {
            queries.error(query, message)
        })
    }

    pub(super) fn checked_reference_result_origin(
        &mut self,
        origin: crate::resolve::body_origin::BodyOrigin,
        ty: TypeId,
        value: Constant,
    ) -> Result<Constant, Error> {
        self.checked_reference_result_with(ty, value, |queries, message| {
            queries.report.body_error(origin, message)
        })
    }

    fn checked_reference_result_with(
        &mut self,
        ty: TypeId,
        value: Constant,
        error: impl Fn(&super::Queries<'_>, &'static str) -> Error,
    ) -> Result<Constant, Error> {
        if !self.facts().aggregates.has_shared_mutation() {
            return Ok(value);
        }
        let (answer, work) = Reader::new(self.facts())
            .shared_reference_work(ty, value)
            .map_err(|e| error(&self.queries, e))?;
        self.queries.steps = self
            .queries
            .steps
            .checked_add(work)
            .filter(|steps| *steps <= self.queries.limit)
            .ok_or_else(|| {
                error(
                    &self.queries,
                    "constant reference storage work budget exceeded",
                )
            })?;
        match answer {
            Answer::Ordinary => Ok(value),
            Answer::Interior => Err(error(
                &self.queries,
                "constant reference cannot escape with interior mutable allocation backing",
            )),
            Answer::Unresolved => Err(error(
                &self.queries,
                "constant reference storage requires completed type and value facts",
            )),
        }
    }
}
impl Inspection<'_> {
    fn inspect(&mut self) -> Result<Answer, &'static str> {
        let mut unresolved = false;
        while let Some((ty, value, may_dangle)) = self.pending.pop() {
            self.may_dangle = may_dangle;
            self.charge(1)?;
            if !self.seen.insert((ty, value, may_dangle)) {
                continue;
            }
            if !self.references && self.types.contains(ty)? == Answer::Ordinary {
                continue;
            }
            match self
                .reader
                .facts
                .types
                .kind(ty)
                .ok_or("invalid stored value type")?
            {
                Kind::Adt(item, _) => match self.nominal(item, ty, value)? {
                    Answer::Interior => return Ok(Answer::Interior),
                    Answer::Unresolved => unresolved = true,
                    Answer::Ordinary => {}
                },
                Kind::Array { element, length } => self.array(ty, element, length, value)?,
                Kind::Slice(element) => {
                    let length = self.reader.field_types(ty, value)?.len();
                    self.array(ty, element, length, value)?;
                }
                Kind::Tuple(fields) => self.fields(fields, value, false)?,
                Kind::Future { .. } => {
                    return Err("authored future state is not a constant value representation");
                }
                Kind::Pattern {
                    base: environment, ..
                }
                | Kind::Closure { environment, .. } => self.push(environment, value)?,
                Kind::Reference { .. } if self.references && !self.may_dangle => {
                    match self.reference(value)? {
                        Answer::Interior => return Ok(Answer::Interior),
                        Answer::Unresolved => unresolved = true,
                        Answer::Ordinary => {}
                    }
                }
                Kind::Foreign(_)
                | Kind::ArrayTerm { .. }
                | Kind::Parameter(_)
                | Kind::Projection(_)
                | Kind::Opaque(..)
                | Kind::Dynamic { .. } => unresolved = true,
                Kind::Never
                | Kind::Primitive(_)
                | Kind::Pointer { .. }
                | Kind::Reference { .. }
                | Kind::Function { .. }
                | Kind::FunctionItem { .. } => {}
            }
        }
        Ok(if unresolved {
            Answer::Unresolved
        } else {
            Answer::Ordinary
        })
    }
    fn nominal(
        &mut self,
        item: crate::types::ItemId,
        ty: TypeId,
        value: Constant,
    ) -> Result<Answer, &'static str> {
        if !self.references
            && self.reader.facts.aggregates.shared_mutation(item) == Some(SharedMutation::Interior)
        {
            return Ok(Answer::Interior);
        }
        let ShapeReadiness::Ready(shape) = self
            .reader
            .facts
            .aggregates
            .try_shape(&self.reader.facts.types, ty)?
        else {
            return Ok(Answer::Unresolved);
        };
        if let View::Image { .. } = self.reader.view(value)? {
            if shape.definition.kind != crate::types::aggregate::Kind::Union
                || self.reader.image(value)?.ty != ty
            {
                return Err("constant union image differs from its nominal storage");
            }
            // A union has no active variant from which to refine owned storage.
            // Pointer words do not grant reference permissions or manufacture an active field.
            return if self.references {
                Ok(Answer::Ordinary)
            } else {
                self.types.contains(ty)
            };
        }
        let View::Product { variant, .. } = self.reader.view(value)? else {
            return Err("nominal storage lacks a product value");
        };
        let ordinal = if let Some(variant) = variant {
            let variant = self
                .reader
                .facts
                .members
                .variants
                .get(variant.0 as usize)
                .ok_or("invalid stored value variant")?;
            if variant.owner != item {
                return Err("stored value variant differs from its nominal owner");
            }
            variant.ordinal as usize
        } else if shape.variants().len() == 1 {
            0
        } else {
            return Err("enum storage lacks an active variant");
        };
        let fields = shape
            .variants()
            .nth(ordinal)
            .ok_or("stored value variant exceeds its shape")?
            .fields;
        self.fields(fields, value, self.reader.field_may_dangle(ty, 0))?;
        Ok(Answer::Ordinary)
    }
    fn reference(&mut self, value: Constant) -> Result<Answer, &'static str> {
        let mut location = match self.reader.view(value)? {
            View::Reference(id) => id,
            // These carry no mutable symbolic allocation to inspect. This
            // query does not grant permission or validate reference bits.
            View::Address { .. }
            | View::Text(_)
            | View::Bytes(_)
            | View::ByteRange { .. }
            | View::BytePointer { .. } => return Ok(Answer::Ordinary),
            _ => return Err("constant reference lacks symbolic backing"),
        };
        let pointed = self.reader.location(location)?;
        loop {
            self.charge(1)?;
            match self.reader.location(location)?.origin {
                Origin::Projection { base, .. }
                | Origin::Subsequence { base, .. }
                | Origin::ByteOffset { base, .. } => {
                    location = base;
                }
                Origin::Static(_) => return Ok(Answer::Ordinary),
                Origin::Allocation => break,
            }
        }
        if let Origin::Subsequence { base, from, length } = pointed.origin {
            return self.range_reference(pointed.ty, base, from, length);
        }
        let value = pointed
            .value
            .ok_or("constant reference backing is unfinished")?;
        let (answer, work) = self.reader.shared_mutation_work(pointed.ty, value)?;
        self.charge(work)?;
        if answer == Answer::Ordinary {
            self.push(pointed.ty, value)?;
        }
        Ok(answer)
    }
    fn fields(
        &mut self,
        fields: crate::types::ListId,
        value: Constant,
        relax_first: bool,
    ) -> Result<(), &'static str> {
        let fields = self
            .reader
            .facts
            .types
            .list(fields)
            .ok_or("invalid stored value fields")?;
        let View::Product { length, .. } = self.reader.view(value)? else {
            return Err("stored fields lack a product value");
        };
        if usize::try_from(length).ok() != Some(fields.len()) {
            return Err("stored product arity differs from its field types");
        }
        for (index, &ty) in fields.iter().enumerate() {
            self.charge(1)?;
            self.pending.push((
                ty,
                self.reader.field(value, index as u64)?,
                self.may_dangle || relax_first && index == 0,
            ));
        }
        Ok(())
    }
    fn array(
        &mut self,
        ty: TypeId,
        element: TypeId,
        length: u64,
        value: Constant,
    ) -> Result<(), &'static str> {
        match self.reader.view(value)? {
            View::Repeat {
                value,
                length: actual,
            } if actual == length => {
                if length != 0 {
                    self.push(element, value)?;
                }
            }
            View::Product {
                length: actual,
                variant: None,
            } if actual == length => {
                self.charge(
                    usize::try_from(length).map_err(|_| "stored array exceeds host size")?,
                )?;
                for index in 0..length {
                    self.push(element, self.reader.field(value, index)?)?;
                }
            }
            View::Image { size } if element == TypeId::primitive(crate::types::Primitive::U8) => {
                let image = self
                    .reader
                    .array_image(value)?
                    .ok_or("stored byte array lacks its exact image type")?;
                if size != length || image.bytes.len() as u64 != length {
                    return Err("stored byte array image differs from its type length");
                }
            }
            View::Bytes(_) | View::ByteRange { .. } => {
                self.reader.stored_bytes(ty, value)?;
            }
            _ => return Err("stored array value differs from its type length"),
        }
        Ok(())
    }
    fn push(&mut self, ty: TypeId, value: Constant) -> Result<(), &'static str> {
        self.charge(1)?;
        self.pending.push((ty, value, self.may_dangle));
        Ok(())
    }
    fn charge(&mut self, count: usize) -> Result<(), &'static str> {
        self.steps = self
            .steps
            .checked_add(count)
            .filter(|steps| *steps <= 4_000_000)
            .ok_or("evaluated shared mutation work budget exceeded")?;
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../../tests/invariants/evaluated_storage.rs"]
mod tests;

use crate::names::types::FactResult;
use std::fmt;
use std::hash::BuildHasher;
use std::num::NonZeroU32;

use crate::arena_index::ArenaIndex;

use crate::syntax::PatternFlavor;

use super::declarations::generics::ConstArgument;
use super::patterns::ranks;
use super::store::{Primitive, Shape};
use super::{Checker, Children, Missing, Result, Site, Syntax, TypeId, Types};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(super) struct PatternId(NonZeroU32);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[repr(u8)]
pub(super) enum Form {
    Range,
    LowerFirst,
    UpperFirst,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) struct TypePattern {
    // Keep the mathematical ranks densely packed in the cold interner.
    start: [u8; 16],
    end: [u8; 16],
    pub(super) form: Form,
}

impl TypePattern {
    pub(super) fn new(form: Form, start: u128, end: u128) -> Self {
        Self {
            start: start.to_ne_bytes(),
            end: end.to_ne_bytes(),
            form,
        }
    }

    pub(super) fn bounds(self) -> (u128, u128) {
        (
            u128::from_ne_bytes(self.start),
            u128::from_ne_bytes(self.end),
        )
    }

    pub(super) fn admits(self, primitive: Primitive, bits: u128) -> bool {
        let Some(rank) = ranks::rank(primitive, bits) else {
            return false;
        };
        let (start, end) = self.bounds();
        match self.form {
            Form::Range => (start..=end).contains(&rank),
            Form::LowerFirst | Form::UpperFirst => rank >= start || rank <= end,
        }
    }
}

#[cfg(test)]
const _: () = assert!(std::mem::size_of::<TypePattern>() == 33);

#[derive(Default)]
pub(super) struct TypePatterns {
    nodes: Vec<TypePattern>,
    interned: ArenaIndex<PatternId>,
    hash: crate::fasthash::Build,
}

impl TypePatterns {
    pub(super) fn intern(&mut self, pattern: TypePattern) -> FactResult<PatternId> {
        let hash = self.hash.hash_one(pattern);
        if let Some(&id) = self
            .interned
            .find(hash, |id| self.nodes[id.index()] == pattern)
        {
            return Ok(id);
        }
        let id = PatternId(
            NonZeroU32::MIN
                .checked_add(crate::source::output_index(self.nodes.len())?)
                .ok_or(Missing("type pattern index"))?,
        );
        self.nodes.push(pattern);
        self.interned
            .insert_unique(hash, id, |id| self.hash.hash_one(self.nodes[id.index()]));
        Ok(id)
    }

    pub(super) fn get(&self, id: PatternId) -> &TypePattern {
        &self.nodes[id.index()]
    }

    pub(super) fn checkpoint(&self) -> usize {
        self.nodes.len()
    }

    pub(super) fn rewind(&mut self, checkpoint: usize) {
        for index in (checkpoint..self.nodes.len()).rev() {
            let hash = self.hash.hash_one(self.nodes[index]);
            assert!(self.interned.remove(hash, |id| id.index() == index));
        }
        self.nodes.truncate(checkpoint);
    }
}

impl PatternId {
    fn index(self) -> usize {
        (self.0.get() - 1) as usize
    }
}

impl Types {
    pub(super) fn storage_base(&self, mut ty: TypeId) -> TypeId {
        while let Shape::Pattern(base, _) = self.get(ty) {
            ty = base;
        }
        ty
    }

    /// Whether a range pattern at `ty` holds a raw-pointer constant's address
    /// rather than a scalar's rank.
    pub(super) fn address_pattern(&self, ty: TypeId) -> bool {
        matches!(self.get(self.storage_base(ty)), Shape::Pointer(..))
    }

    pub(super) fn scalar_pattern_storage(&self, mut ty: TypeId) -> Option<(TypeId, Primitive)> {
        loop {
            match self.get(ty) {
                Shape::Primitive(primitive) => return Some((ty, primitive)),
                Shape::Pattern(base, _) => ty = base,
                _ => return None,
            }
        }
    }

    pub(super) fn describe_pattern(
        &self,
        out: &mut impl fmt::Write,
        base: TypeId,
        id: Option<PatternId>,
    ) -> fmt::Result {
        let Some(id) = id else {
            return out.write_str("!null");
        };
        let Shape::Primitive(primitive) = self.get(base) else {
            unreachable!()
        };
        let pattern = *self.type_patterns.as_ref().ok_or(fmt::Error)?.get(id);
        let (start, end) = pattern.bounds();
        let (start, end) = (
            ranks::describe(primitive, start).map_err(|_| fmt::Error)?,
            ranks::describe(primitive, end).map_err(|_| fmt::Error)?,
        );
        match pattern.form {
            Form::Range => write!(out, "{start}..={end}"),
            Form::LowerFirst => write!(out, "(..={end} | {start}..)"),
            Form::UpperFirst => write!(out, "({start}.. | ..={end})"),
        }
    }
}

impl Checker<'_> {
    pub(super) fn lower_type_pattern(&mut self, site: Site, base: TypeId) -> Result<PatternId> {
        let Shape::Primitive(primitive @ (Primitive::Integer(_) | Primitive::Char)) =
            self.typed.types.get(base)
        else {
            return Err(self.error(site, "range pattern types require an integer or char base"));
        };
        let site = self.type_pattern_group(site)?;
        let pattern = if let Syntax::Pattern(PatternFlavor::Or, _, list) = self.syntax(site) {
            self.lower_wrapping_pattern(site, base, primitive, list)?
        } else {
            let (start, end) = self.type_pattern_range(site, base, primitive)?;
            TypePattern::new(Form::Range, start, end)
        };
        Ok(self
            .typed
            .types
            .type_patterns
            .get_or_insert_with(Box::default)
            .intern(pattern)?)
    }

    fn lower_wrapping_pattern(
        &mut self,
        site: Site,
        base: TypeId,
        primitive: Primitive,
        list: Children,
    ) -> Result<TypePattern> {
        if !matches!(primitive, Primitive::Integer(kind) if kind.is_signed()) {
            return Err(self.error(
                site,
                "only signed integer base types support alternatives in pattern types",
            ));
        }
        let mut operands = self.graph.modules.file(site.file).arena.children(list);
        if operands.len() != 2 {
            return Err(self.error(
                site,
                "a wrapping type pattern requires two range alternatives",
            ));
        }
        let first = operands.next().ok_or(Missing("operand"))?;
        let second = operands.next().ok_or(Missing("operand"))?;
        drop(operands);
        let first = self.type_pattern_range(site.child(first), base, primitive)?;
        let second = self.type_pattern_range(site.child(second), base, primitive)?;
        let maximum =
            ranks::numeric_max(primitive).ok_or(Missing("numeric bound for a type pattern"))?;
        let (form, start, end) = if first.0 == 0 && second.1 == maximum {
            (Form::LowerFirst, second.0, first.1)
        } else if second.0 == 0 && first.1 == maximum {
            (Form::UpperFirst, first.0, second.1)
        } else {
            return Err(self.error(
                site,
                "type pattern alternatives must meet across the signed overflow boundary",
            ));
        };
        if start <= end {
            return Err(self.error(site, "type pattern alternatives must not overlap"));
        }
        Ok(TypePattern::new(form, start, end))
    }

    fn type_pattern_group(&self, mut site: Site) -> FactResult<Site> {
        loop {
            site = self.graph.unwrapped(site).unwrap_or(site);
            let child = match self.syntax(site) {
                Syntax::Group(child) => child,
                Syntax::Pattern(PatternFlavor::Or, _, list) => {
                    let mut alternatives = self.graph.modules.file(site.file).arena.children(list);
                    if alternatives.len() != 1 {
                        return Ok(site);
                    }
                    alternatives
                        .next()
                        .ok_or(Missing("type pattern alternative"))?
                }
                _ => return Ok(site),
            };
            site = site.child(child);
        }
    }

    fn type_pattern_range(
        &mut self,
        site: Site,
        base: TypeId,
        primitive: Primitive,
    ) -> Result<(u128, u128)> {
        let site = self.type_pattern_group(site)?;
        let Syntax::PatternRange(lower, upper, end) = self.syntax(site) else {
            return Err(self.error(site, "pattern not supported in pattern types"));
        };
        if let crate::syntax::RangeEnd::Ellipsis(at) = end {
            self.lint_range_ellipsis(site, at)?;
        }
        let start = lower
            .map(|bound| self.pattern_type_endpoint(site.child(bound), base, primitive))
            .transpose()?
            .unwrap_or(0);
        let end = if let Some(bound) = upper {
            let bound = site.child(bound);
            let rank = self.pattern_type_endpoint(bound, base, primitive)?;
            if end.inclusive() {
                rank
            } else {
                rank.checked_sub(1).ok_or_else(|| {
                    self.error(bound, "exclusive pattern bound is the minimum scalar value")
                })?
            }
        } else {
            ranks::numeric_max(primitive).ok_or(Missing("numeric bound for a type pattern"))?
        };
        if start > end {
            return Err(self.error(
                site,
                "lower range endpoint is greater than the upper endpoint",
            ));
        }
        Ok((start, end))
    }

    fn pattern_type_endpoint(
        &mut self,
        site: Site,
        base: TypeId,
        primitive: Primitive,
    ) -> Result<u128> {
        let ConstArgument::Scalar { bits, .. } = self.const_argument(site, base, true)? else {
            return Err(self.error(site, "type pattern endpoint requires a concrete scalar"));
        };
        ranks::rank(primitive, u128::from_ne_bytes(bits))
            .ok_or_else(|| self.error(site, "invalid scalar range endpoint"))
    }
}

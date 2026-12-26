use super::{
    Argument, Body, DefId, Missing, Region, RegionOrigin, Result, Shape, Site, Term,
    item_region_slots, store,
};
use crate::names::types::regions::LIMIT;
use std::num::NonZeroU32;

const EXHAUSTED: &str = "region contract work budget exhausted";

enum Task {
    Field(Term, u32),
    List {
        original: Term,
        shape: Shape<Term>,
        count: usize,
        first: NonZeroU32,
    },
    Unary {
        original: Term,
        shape: Shape<Term>,
        first: NonZeroU32,
    },
    Aggregate {
        original: Term,
        def: DefId,
        nominal: u32,
        regions: store::List,
        arguments: store::List,
        type_count: usize,
        first: NonZeroU32,
    },
}

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn fresh_open_tuple(
        &mut self,
        source: Site,
        root: Term,
        _fields: store::List,
    ) -> Result<Option<Term>> {
        self.fresh_open_storage(source, root, RegionOrigin::Inference)
    }

    pub(in crate::names::types::body) fn fresh_open_aggregate(
        &mut self,
        source: Site,
        root: Term,
        origin: RegionOrigin,
    ) -> Result<Option<Term>> {
        let (root, shape) = self.shape(root);
        if root.concrete().is_some() || !matches!(shape, Some(Shape::Aggregate(..))) {
            return Ok(None);
        }
        self.fresh_open_storage(source, root, origin)
    }

    pub(in crate::names::types::body) fn fresh_open_storage(
        &mut self,
        site: Site,
        input: Term,
        origin: RegionOrigin,
    ) -> Result<Option<Term>> {
        let (input, _) = self.shape(input);
        if let Some(ty) = input.concrete() {
            if !self.checker.typed.types.has_regions(ty) {
                return Ok(None);
            }
            let result = self.fresh_regions_at(site, ty, 0, origin)?;
            return Ok((result != ty).then_some(result.into()));
        }
        // An aggregate or tuple may still contain unsolved type or numeric
        // arguments. Keep those terms open and freshen every known region.
        let mut tasks = vec![Task::Field(input, 0)];
        let mut fields = Vec::new();
        let mut args_scratch = Vec::new();
        let mut remaining = LIMIT;
        while let Some(task) = tasks.pop() {
            remaining = remaining
                .checked_sub(1)
                .ok_or_else(|| self.checker.error(site, EXHAUSTED))?;
            match task {
                Task::Field(field, depth) => self.push_open_storage_field(
                    site,
                    (field, depth),
                    origin,
                    remaining,
                    (&mut tasks, &mut fields),
                )?,
                Task::List {
                    original,
                    mut shape,
                    count,
                    first,
                } => {
                    if let Shape::Function { result, .. } = &mut shape {
                        *result = fields.pop().ok_or(Missing("field"))?;
                    }
                    let start = fields.len() - count;
                    let field = if first == self.regions.next {
                        original
                    } else {
                        self.scratch.terms.structure(
                            &mut self.checker.typed.types,
                            shape,
                            &fields[start..],
                        )
                    };
                    fields.truncate(start);
                    fields.push(field);
                }
                Task::Unary {
                    original,
                    shape,
                    first,
                } => {
                    let child = fields.pop().ok_or(Missing("field"))?;
                    let field = if first == self.regions.next {
                        original
                    } else {
                        let shape = shape.map(|_| child, std::convert::identity);
                        if matches!(shape, Shape::Reference(..)) && self.defers_inline_reference() {
                            self.scratch.terms.defer_structure(shape, &[])
                        } else {
                            self.scratch
                                .terms
                                .structure(&mut self.checker.typed.types, shape, &[])
                        }
                    };
                    fields.push(field);
                }
                Task::Aggregate {
                    original,
                    def,
                    nominal,
                    regions,
                    arguments,
                    type_count,
                    first,
                } => {
                    let start = fields.len() - type_count;
                    let field = if first == self.regions.next {
                        original
                    } else {
                        self.rebuild_open_aggregate(
                            original,
                            (def, nominal, regions, arguments),
                            &fields[start..],
                            &mut args_scratch,
                        )
                    };
                    fields.truncate(start);
                    fields.push(field);
                }
            }
        }
        let result = fields.pop().ok_or(Missing("field"))?;
        Ok((result != input).then_some(result))
    }

    fn push_open_storage_field(
        &mut self,
        site: Site,
        (field, depth): (Term, u32),
        origin: RegionOrigin,
        remaining: usize,
        (tasks, fields): (&mut Vec<Task>, &mut Vec<Term>),
    ) -> Result<()> {
        let (field, shape) = self.shape(field);
        if let Some(ty) = field.concrete() {
            let ty = if self.checker.typed.types.has_regions(ty) {
                self.fresh_regions_at(site, ty, depth, origin)?
            } else {
                ty
            };
            fields.push(ty.into());
            return Ok(());
        }
        match shape {
            Some(shape @ Shape::Tuple(list)) => {
                let types = &self.checker.typed.types;
                let terms = &self.scratch.terms;
                let count = terms.list_len(types, field, list);
                if count >= remaining.saturating_sub(tasks.len()) {
                    return Err(self.checker.error(site, EXHAUSTED));
                }
                tasks.push(Task::List {
                    original: field,
                    shape,
                    count,
                    first: self.regions.next,
                });
                for index in (0..count).rev() {
                    let child = terms.list_child(types, field, list, index);
                    tasks.push(Task::Field(child, depth));
                }
            }
            Some(
                shape @ Shape::Function {
                    parameters, result, ..
                },
            ) => {
                let types = &self.checker.typed.types;
                let terms = &self.scratch.terms;
                let count = terms.list_len(types, field, parameters);
                if count + 1 >= remaining.saturating_sub(tasks.len()) {
                    return Err(self.checker.error(site, EXHAUSTED));
                }
                let inner = depth + 1;
                tasks.push(Task::List {
                    original: field,
                    shape,
                    count,
                    first: self.regions.next,
                });
                tasks.push(Task::Field(result, inner));
                for index in (0..count).rev() {
                    let child = terms.list_child(types, field, parameters, index);
                    tasks.push(Task::Field(child, inner));
                }
            }
            Some(Shape::Reference(mutable, region, referent)) => {
                let first = self.regions.next;
                let region = if region != Region::Erased
                    && !matches!(region, Region::Bound { depth: d, .. } if d < depth)
                {
                    self.region_var(site, origin)
                } else {
                    region
                };
                tasks.push(Task::Unary {
                    original: field,
                    shape: Shape::Reference(mutable, region, referent),
                    first,
                });
                tasks.push(Task::Field(referent, depth));
            }
            Some(
                shape @ (Shape::Pointer(_, child)
                | Shape::Slice(child)
                | Shape::Array(child, _)
                | Shape::DependentArray(child, _)
                | Shape::Pattern(child, _)),
            ) => {
                tasks.push(Task::Unary {
                    original: field,
                    shape,
                    first: self.regions.next,
                });
                tasks.push(Task::Field(child, depth));
            }
            Some(Shape::Aggregate(def, nominal, regions, arguments)) => {
                let first = self.regions.next;
                let regions = self.fresh_region_list(site, regions, depth, origin);
                let args =
                    self.scratch
                        .terms
                        .item_arguments(&self.checker.typed.types, field, arguments);
                let type_count = args
                    .iter()
                    .filter(|arg| matches!(arg, Argument::Type(_)))
                    .count();
                if type_count >= remaining.saturating_sub(tasks.len()) {
                    return Err(self.checker.error(site, EXHAUSTED));
                }
                tasks.push(Task::Aggregate {
                    original: field,
                    def,
                    nominal,
                    regions,
                    arguments,
                    type_count,
                    first,
                });
                for &arg in args.iter().rev() {
                    if let Argument::Type(child) = arg {
                        tasks.push(Task::Field(child, depth));
                    }
                }
            }
            _ => fields.push(field),
        }
        Ok(())
    }

    fn fresh_region_list(
        &mut self,
        site: Site,
        regions: store::List,
        depth: u32,
        origin: RegionOrigin,
    ) -> store::List {
        let list = self.checker.typed.types.region_lists.get(regions);
        let freshable = |region| {
            region != Region::Erased
                && !matches!(region, Region::Bound { depth: d, .. } if d < depth)
        };
        if !list.iter().copied().any(freshable) {
            return regions;
        }
        let count = list.len();
        let mut inline = [Region::Erased; 4];
        let mut wide = Vec::new();
        let slots = item_region_slots(count, (&mut inline, &mut wide), Region::Erased);
        for (index, slot) in slots.iter_mut().enumerate() {
            let region = self.checker.typed.types.region_lists.get(regions)[index];
            *slot = if freshable(region) {
                self.region_var(site, origin)
            } else {
                region
            };
        }
        self.checker.typed.types.region_lists.intern(slots)
    }

    fn rebuild_open_aggregate(
        &mut self,
        original: Term,
        (def, nominal, regions, arguments): (DefId, u32, store::List, store::List),
        replacements: &[Term],
        args_scratch: &mut Vec<Argument>,
    ) -> Term {
        args_scratch.clear();
        let mut next_type = 0;
        for &arg in
            self.scratch
                .terms
                .item_arguments(&self.checker.typed.types, original, arguments)
        {
            args_scratch.push(match arg {
                Argument::Type(_) => {
                    let ty = replacements[next_type];
                    next_type += 1;
                    Argument::Type(ty)
                }
                Argument::Const(value) => Argument::Const(value),
            });
        }
        self.scratch.terms.nominal(
            &mut self.checker.typed.types,
            def,
            nominal,
            regions,
            args_scratch,
        )
    }
}

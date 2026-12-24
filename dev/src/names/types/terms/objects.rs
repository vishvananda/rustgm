use super::{
    Alpha, Argument, Entry, Failure, INVARIANT_INPUT, List, Lists, OBJECT_INPUT, Region, Relation,
    Shape, Term, Terms, TypeId, Types, captures_inner_region, watch,
};
use crate::names::types::store::{ObjectBound, ObjectInputs};

#[derive(Default)]
pub(super) struct ObjectTable {
    objects: Vec<(Region, List)>,
    bounds: Lists<ObjectBound<Term>>,
    canonical: Vec<ObjectBound>,
    equalities: Vec<(Region, Region)>,
}

pub(super) struct ObjectTerm {
    pub(super) region: Region,
    bounds: List,
    open: bool,
}

pub(super) enum ObjectRows<'a> {
    Known(&'a [ObjectBound]),
    Open(&'a [ObjectBound<Term>]),
}

impl ObjectRows<'_> {
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Known(rows) => rows.len(),
            Self::Open(rows) => rows.len(),
        }
    }

    pub(super) fn get(&self, index: usize) -> ObjectBound<Term> {
        match self {
            Self::Known(rows) => rows[index].map(|inputs| inputs, Into::into),
            Self::Open(rows) => rows[index],
        }
    }
}

impl ObjectTerm {
    pub(super) fn bounds<'a>(&self, terms: &'a Terms, types: &'a Types) -> ObjectRows<'a> {
        if self.open {
            ObjectRows::Open(terms.objects.indexed().bounds.get(self.bounds))
        } else {
            ObjectRows::Known(types.object_bound_list(self.bounds))
        }
    }

    pub(super) fn arguments<'a>(
        &self,
        terms: &'a Terms,
        types: &'a Types,
        list: List,
    ) -> &'a [Argument] {
        if self.open {
            terms.arguments.get(list)
        } else {
            types.arguments.get(list)
        }
    }
}

impl ObjectTable {
    pub(super) fn clear(&mut self) {
        self.objects.clear();
        self.bounds.clear();
        self.canonical.clear();
        self.equalities.clear();
    }

    pub(super) fn checkpoint(&self) -> (usize, usize) {
        (self.objects.len(), self.bounds.checkpoint())
    }

    pub(super) fn rewind(&mut self, (objects, bounds): (usize, usize)) {
        self.objects.truncate(objects);
        self.bounds.rewind(bounds);
    }

    pub(super) fn bounds(&self, index: u32) -> &[ObjectBound<Term>] {
        self.bounds.get(self.objects[index as usize].1)
    }
}

impl Terms {
    pub(super) fn relate_object_input_regions(
        &mut self,
        scope: u32,
        relation: Relation,
        first: usize,
    ) -> Result<(), Failure> {
        if scope & OBJECT_INPUT != 0 && self.region_pairs[first..].iter().any(|(a, b)| a != b) {
            match relation {
                Relation::CoerceObjectRegions => self.retain_object_equalities(first),
                Relation::ObjectInference
                | Relation::Equal
                | Relation::CallPremise
                | Relation::TraitEqual
                | Relation::CallableProof
                | Relation::ClosureInference
                | Relation::CallableInference { .. } => {}
                _ => return Err(Failure::Mismatch),
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn object_equalities(&self) -> &[(Region, Region)] {
        self.objects
            .get()
            .map_or(&[], |objects| &objects.equalities)
    }

    pub(super) fn clear_object_equalities(&mut self) {
        if let Some(objects) = self.objects.get_mut() {
            objects.equalities.clear();
        }
    }

    pub(super) fn retain_object_equalities(&mut self, first: usize) {
        let pairs = &self.region_pairs[first..];
        if !pairs.is_empty() {
            self.objects.ensure().equalities.extend_from_slice(pairs);
        }
    }

    pub(in crate::names::types) fn object_bound_terms<'a>(
        &'a self,
        types: &'a Types,
        term: Term,
    ) -> Option<impl Iterator<Item = (ObjectBound<Term>, &'a [Argument])> + 'a> {
        let object = self.object_term(types, self.find_root(term))?;
        let bounds = object.bounds(self, types);
        Some((0..bounds.len()).map(move |index| {
            let bound = bounds.get(index);
            let arguments = bound.inputs().map_or(&[][..], |inputs| {
                object.arguments(self, types, inputs.arguments)
            });
            (bound, arguments)
        }))
    }

    pub(super) fn object_term(&self, types: &Types, term: Term) -> Option<ObjectTerm> {
        if let Some(ty) = term.concrete() {
            let Shape::Object(region, bounds) = types.get(ty) else {
                return None;
            };
            return Some(ObjectTerm {
                region,
                bounds,
                open: false,
            });
        }
        let Entry::Object(index) = self.entries[term.0 as usize] else {
            return None;
        };
        let (region, bounds) = self.objects.get()?.objects[index as usize];
        Some(ObjectTerm {
            region,
            bounds,
            open: true,
        })
    }

    pub(in crate::names::types) fn infer_object_match(
        &mut self,
        types: &Types,
        left: Term,
        right: Term,
    ) -> Result<(), Failure> {
        let left = self.root(left);
        let right = self.root(right);
        if !self.is_deferred_object(left) && !self.is_deferred_object(right)
            || self.object_term(types, left).is_none()
            || self.object_term(types, right).is_none()
        {
            return Ok(());
        }
        let mark = self.checkpoint();
        // Infer type and const arguments across opened region slots. The
        // coercion separately proves the destination's full object contract.
        let matched = self.relate(types, left, right, Relation::ObjectInference, true);
        self.resolve_checkpoint(mark, matched.is_ok());
        match matched {
            Ok(()) | Err(Failure::Mismatch) => Ok(()),
            Err(failure) => Err(failure),
        }
    }

    pub(super) fn relate_open_objects(
        &mut self,
        types: &Types,
        left: Term,
        right: Term,
        (scope, rigid, contracts, relation): (u32, bool, bool, Relation),
        alpha: &mut Option<Alpha>,
    ) -> Result<(), Failure> {
        let left = self.object_term(types, left).ok_or(Failure::Mismatch)?;
        let right = self.object_term(types, right).ok_or(Failure::Mismatch)?;
        let infer_object = relation == Relation::ObjectInference;
        let retain_object_regions = relation == Relation::CoerceObjectRegions;
        let allow_object_regions = matches!(
            relation,
            Relation::ObjectInference
                | Relation::CoerceObjectRegions
                | Relation::Equal
                | Relation::CallPremise
                | Relation::TraitEqual
                | Relation::CallableProof
                | Relation::ClosureInference
                | Relation::CallableInference { .. }
        );
        let depth = scope & !INVARIANT_INPUT;
        let alpha = alpha.get_or_insert_with(Alpha::default);
        if rigid {
            if let Some((left, right)) = alpha.align(depth, left.region, right.region, false)?
                && left != right
            {
                if scope & OBJECT_INPUT != 0 && !allow_object_regions {
                    return Err(Failure::Mismatch);
                }
                self.region_pairs.push((left, right));
            }
        } else if left.region != right.region {
            if !contracts
                && (captures_inner_region(left.region, depth)
                    || captures_inner_region(right.region, depth))
            {
                return Err(Failure::Mismatch);
            }
            self.region_pairs.push((left.region, right.region));
        }
        let invariant_start = self.region_pairs.len();
        let count = left.bounds(self, types).len();
        if count != right.bounds(self, types).len() {
            return Err(Failure::Mismatch);
        }
        let frame = if rigid { depth } else { 0 };
        let compare_regions = contracts && (infer_object || !left.open && !right.open);
        for index in 0..count {
            self.spend()?;
            let l = left.bounds(self, types).get(index);
            let r = right.bounds(self, types).get(index);
            if compare_regions
                && let (ObjectBound::SelfOutlives(a), ObjectBound::SelfOutlives(b)) = (l, r)
            {
                if let Some((a, b)) = alpha.align(frame, a, b, false)?
                    && a != b
                {
                    self.region_pairs.push((a, b));
                }
                continue;
            }
            // Compare the same interface. Erasure and upcasts require their
            // own proof and may only run once the target is concrete.
            if !same_bound_head(l, r) {
                return Err(Failure::Mismatch);
            }
            let (Some(a), Some(b)) = (l.inputs(), r.inputs()) else {
                continue;
            };
            if a.binders != b.binders {
                return Err(Failure::Mismatch);
            }
            if a.lifetimes != b.lifetimes {
                if !compare_regions || a.binders != 0 {
                    return Err(Failure::Mismatch);
                }
                // Inherent receiver substitution can open these slots while
                // retaining the same principal interface and argument types.
                let a = types.region_lists.get(a.lifetimes);
                let b = types.region_lists.get(b.lifetimes);
                if a.len() != b.len() {
                    return Err(Failure::Mismatch);
                }
                for (&a, &b) in a.iter().zip(b) {
                    if let Some((a, b)) = alpha.align(frame, a, b, false)?
                        && a != b
                    {
                        self.region_pairs.push((a, b));
                    }
                }
            }
            let frame = if a.binders == 0 {
                frame
            } else {
                alpha.enter(frame)
            };
            let scope = frame | OBJECT_INPUT;
            let width = left.arguments(self, types, a.arguments).len();
            if width != right.arguments(self, types, b.arguments).len() {
                return Err(Failure::Mismatch);
            }
            if let (Some(l), Some(r)) = (l.result(), r.result()) {
                self.pairs.push((l, r, scope));
            }
            for index in (0..width).rev() {
                let l = left.arguments(self, types, a.arguments)[index];
                let r = right.arguments(self, types, b.arguments)[index];
                match (l, r) {
                    (Argument::Type(l), Argument::Type(r)) => self.pairs.push((l, r, scope)),
                    (Argument::Const(l), Argument::Const(r)) => self.unify_consts(l, r)?,
                    _ => return Err(Failure::Mismatch),
                }
            }
        }
        if retain_object_regions && scope & OBJECT_INPUT == 0 {
            self.retain_object_equalities(invariant_start);
        }
        Ok(())
    }

    pub(in crate::names::types) fn defer_object(
        &mut self,
        region: Region,
        bounds: &[ObjectBound<Term>],
    ) -> crate::names::types::FactResult<Term> {
        let objects = self.objects.ensure();
        let index = crate::source::output_index(objects.objects.len())?;
        let bounds = objects.bounds.intern(bounds);
        objects.objects.push((region, bounds));
        Ok(self.push(Entry::Object(index)))
    }

    pub(in crate::names::types) fn defer_object_arguments(
        &mut self,
        arguments: &[Argument],
    ) -> List {
        self.arguments.intern(arguments)
    }

    pub(in crate::names::types) fn is_deferred_object(&self, term: Term) -> bool {
        let term = self.find_root(term);
        term.concrete().is_none() && matches!(self.entries[term.0 as usize], Entry::Object(_))
    }

    pub(in crate::names::types) fn has_deferred_objects(&self) -> bool {
        self.objects
            .get()
            .is_some_and(|objects| !objects.objects.is_empty())
    }

    pub(super) fn push_object_children(&mut self, index: u32) {
        for &bound in self.objects.indexed().bounds(index) {
            self.walk.extend(bound.result());
            if let Some(inputs) = bound.inputs() {
                self.walk
                    .extend(
                        self.arguments
                            .get(inputs.arguments)
                            .iter()
                            .filter_map(|&argument| match argument {
                                Argument::Type(ty) => Some(ty),
                                Argument::Const(_) => None,
                            }),
                    );
            }
        }
    }

    pub(super) fn object_dependencies(
        &mut self,
        index: u32,
        dependencies: &mut Vec<watch::Dependency>,
    ) {
        self.push_object_children(index);
        let count = self.objects.indexed().bounds(index).len();
        for bound in 0..count {
            let Some(inputs) = self.objects.indexed().bounds(index)[bound].inputs() else {
                continue;
            };
            for i in 0..self.arguments.get(inputs.arguments).len() {
                if let Argument::Const(value) = self.arguments.get(inputs.arguments)[i] {
                    self.const_dependency(value, dependencies);
                }
            }
        }
    }

    pub(super) fn finish_object(
        &mut self,
        types: &mut Types,
        index: u32,
        resolve: impl Fn(&mut Self, Term) -> Term,
    ) -> Result<TypeId, Failure> {
        let objects = self.objects.get_mut().ok_or(Failure::Unresolved)?;
        objects.canonical.clear();
        let count = objects.bounds(index).len();
        let region = objects.objects[index as usize].0;
        for bound in 0..count {
            let bound = self.objects.get().ok_or(Failure::Unresolved)?.bounds(index)[bound];
            let arguments = match bound.inputs() {
                Some(inputs) => self.finish_arguments(types, inputs.arguments, &resolve)?,
                None => List::EMPTY,
            };
            let mapped = bound.try_map(
                |inputs| ObjectInputs {
                    arguments,
                    ..inputs
                },
                |result| resolve(self, result).concrete().ok_or(Failure::Unresolved),
            )?;
            self.objects
                .get_mut()
                .ok_or(Failure::Unresolved)?
                .canonical
                .push(mapped);
        }
        let canonical =
            types.intern_object_bounds(&self.objects.get().ok_or(Failure::Unresolved)?.canonical);
        Ok(types.intern(Shape::Object(region, canonical)))
    }
}

fn same_bound_head(left: ObjectBound<Term>, right: ObjectBound<Term>) -> bool {
    match (left, right) {
        (ObjectBound::Principal(a, _), ObjectBound::Principal(b, _))
        | (ObjectBound::Supertrait(a, _), ObjectBound::Supertrait(b, _))
        | (ObjectBound::Equality(a, ..), ObjectBound::Equality(b, ..))
        | (ObjectBound::Marker(a), ObjectBound::Marker(b))
        | (ObjectBound::InheritedMarker(a), ObjectBound::InheritedMarker(b)) => a == b,
        (ObjectBound::SelfOutlives(a), ObjectBound::SelfOutlives(b)) => a == b,
        _ => false,
    }
}

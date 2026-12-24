use super::{
    Argument, Failure, HashSet, List, Region, Shape, Term, Terms, TypeId, Types,
    captures_inner_region,
};
use crate::fasthash::HashMap;
use crate::names::types::store::ObjectBound;

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum OuterBinder {
    #[default]
    Closed,
    Open,
    InstantiateInputs,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Local(u32),
    Input(Region),
}

#[derive(Default)]
pub(super) struct Alpha {
    // The root has no binder. Each frame records its nesting and parent.
    frames: Vec<(u32, u32)>,
    names: HashMap<(u32, bool, u32), Slot>,
    outer: OuterBinder,
    report_callable_lifetimes: bool,
    pub(super) unquantified_requirement: bool,
    callable_lifetime_mismatch: bool,
}

impl Alpha {
    pub(super) fn new(report_callable_lifetimes: bool) -> Self {
        Self {
            report_callable_lifetimes,
            ..Self::default()
        }
    }

    pub(super) fn callable_lifetime_mismatch(&self) -> bool {
        self.callable_lifetime_mismatch
    }

    pub(super) fn reject_binder_capture(&mut self) -> Result<(), Failure> {
        if !self.report_callable_lifetimes && self.outer == OuterBinder::Open {
            // A preview can still infer a method's receiver from another
            // parameter. Leave the caller's hole unbound until then.
            return Ok(());
        }
        self.mismatch(false).map(|_| ())
    }

    fn mismatch(&mut self, method_family_input: bool) -> Result<Option<(Region, Region)>, Failure> {
        if self.report_callable_lifetimes {
            // Continue checking the remaining type structure. Another type
            // mismatch takes precedence over a binder mismatch.
            self.callable_lifetime_mismatch = true;
            Ok(None)
        } else if method_family_input {
            Err(Failure::FamilyLifetimeIdentity)
        } else {
            Err(Failure::Mismatch)
        }
    }

    pub(super) fn allow_outer_opening(&mut self) {
        if self.outer == OuterBinder::Closed {
            self.outer = OuterBinder::Open;
        }
    }

    pub(super) fn instantiate_outer_inputs(&mut self) {
        self.outer = OuterBinder::InstantiateInputs;
    }

    pub(super) fn enter(&mut self, parent: u32) -> u32 {
        let depth = self.depth(parent) + 1;
        let frame = crate::arena_index::slot(self.frames.len()).get();
        self.frames.push((parent, depth));
        frame
    }

    pub(super) fn depth(&self, frame: u32) -> u32 {
        if frame == 0 {
            0
        } else {
            self.frames[(frame - 1) as usize].1
        }
    }

    pub(super) fn align(
        &mut self,
        mut frame: u32,
        left: Region,
        right: Region,
        method_family_input: bool,
    ) -> Result<Option<(Region, Region)>, Failure> {
        let nesting = self.depth(frame);
        let leave = |region| match region {
            Region::Bound { depth, index } => Region::Bound {
                depth: depth - nesting,
                index,
            },
            _ => region,
        };
        // A later consumer can supply a type after it has already
        // been substituted into a callable signature. When the outer
        // requirement introduces no lifetimes, this slot can only name
        // a borrow in the caller. Leave inner binders unchanged.
        let right = match right {
            Region::Bound { depth, index }
                if self.unquantified_requirement && depth + 1 == nesting =>
            {
                Region::Bound {
                    depth: nesting,
                    index,
                }
            }
            _ => right,
        };
        match (left, right) {
            (
                Region::Bound {
                    depth: a,
                    index: left,
                },
                Region::Bound {
                    depth: b,
                    index: right,
                },
            ) if a == b && a < nesting => {
                for _ in 0..a {
                    frame = self.frames[(frame - 1) as usize].0;
                }
                for (side, from, to) in [(false, left, right), (true, right, left)] {
                    // Two independent callable inputs may take the same
                    // lifetime in a call. Each input still maps consistently.
                    if side && frame == 1 && self.outer != OuterBinder::Closed {
                        continue;
                    }
                    let to = Slot::Local(to);
                    if *self.names.entry((frame, side, from)).or_insert(to) != to {
                        return self.mismatch(false);
                    }
                }
                Ok(None)
            }
            (Region::Bound { depth, index }, _)
                if self.outer != OuterBinder::Closed
                    && depth + 1 == nesting
                    && !captures_inner_region(right, nesting) =>
            {
                if !self.report_callable_lifetimes {
                    // Inference only matches the signature's type structure.
                    return Ok(None);
                }
                // A function item may bind a lifetime that the caller fixes,
                // as in fn(&mut Self, Field<'_>) for Fn(&mut Self, T).
                // Every use of that slot must agree with its first match.
                let right = leave(right);
                match *self
                    .names
                    .entry((1, false, index))
                    .or_insert(Slot::Input(right))
                {
                    Slot::Input(first) => Ok(Some((first, right))),
                    Slot::Local(_) => self.mismatch(false),
                }
            }
            _ if captures_inner_region(left, nesting) || captures_inner_region(right, nesting) => {
                self.mismatch(method_family_input)
            }
            _ => Ok(Some((leave(left), leave(right)))),
        }
    }

    fn caller_region(&self, region: Region, nesting: u32) -> Option<Region> {
        use crate::names::types::regions::substitute::shift;

        match region {
            Region::Bound { depth, index } if depth == nesting => {
                // The outermost signature is the first frame. A local
                // or unmapped slot has no spelling in the caller.
                if let Some(&Slot::Input(input)) = self.names.get(&(1, false, index)) {
                    Some(shift(input, nesting))
                } else {
                    None
                }
            }
            Region::Bound { depth, index } if depth > nesting => Some(Region::Bound {
                depth: depth - 1,
                index,
            }),
            _ => Some(region),
        }
    }

    fn caller_result(&self, types: &mut Types, result: TypeId, base: u32) -> Option<TypeId> {
        use crate::names::types::regions::substitute::Substituter;

        let complete = std::cell::Cell::new(true);
        let mapped = Substituter::default().rewrite(types, result, base, &|region, nesting| {
            if let Some(mapped) = self.caller_region(region, nesting) {
                mapped
            } else {
                complete.set(false);
                region
            }
        });
        complete.get().then_some(mapped)
    }

    fn caller_region_list(&self, types: &mut Types, list: List, nesting: u32) -> Option<List> {
        if list == List::EMPTY {
            return Some(List::EMPTY);
        }
        let mapped = types
            .region_lists
            .get(list)
            .iter()
            .map(|&region| self.caller_region(region, nesting))
            .collect::<Option<Vec<_>>>()?;
        Some(types.region_lists.intern(&mapped))
    }

    fn caller_arguments(
        &self,
        terms: &mut Terms,
        types: &mut Types,
        owner: Term,
        list: List,
        nesting: u32,
    ) -> Result<Option<Vec<Argument>>, Failure> {
        let args = terms.item_arguments(types, owner, list).to_vec();
        let mut mapped = Vec::with_capacity(args.len());
        for arg in args {
            match arg {
                Argument::Type(child) => {
                    let Some(child) = self.caller_term(terms, types, child, nesting)? else {
                        return Ok(None);
                    };
                    mapped.push(Argument::Type(child));
                }
                Argument::Const(value) => mapped.push(Argument::Const(value)),
            }
        }
        Ok(Some(mapped))
    }

    fn caller_term(
        &self,
        terms: &mut Terms,
        types: &mut Types,
        term: Term,
        nesting: u32,
    ) -> Result<Option<Term>, Failure> {
        terms.spend()?;
        let term = terms.find_root(term);
        if let Some(ty) = term.concrete() {
            return Ok(self.caller_result(types, ty, nesting).map(Into::into));
        }
        if terms.variable_class(term).is_some() {
            return Ok(Some(term));
        }
        let Some(shape) = terms.shape(types, term) else {
            return Ok(None);
        };
        match shape {
            Shape::Reference(mutable, region, referent) => {
                let Some(region) = self.caller_region(region, nesting) else {
                    return Ok(None);
                };
                let Some(referent) = self.caller_term(terms, types, referent, nesting)? else {
                    return Ok(None);
                };
                Ok(Some(terms.structure(
                    types,
                    Shape::Reference(mutable, region, referent),
                    &[],
                )))
            }
            Shape::Pointer(mutable, pointee) => {
                let Some(pointee) = self.caller_term(terms, types, pointee, nesting)? else {
                    return Ok(None);
                };
                Ok(Some(terms.structure(
                    types,
                    Shape::Pointer(mutable, pointee),
                    &[],
                )))
            }
            Shape::Slice(element) => {
                let Some(element) = self.caller_term(terms, types, element, nesting)? else {
                    return Ok(None);
                };
                Ok(Some(terms.structure(types, Shape::Slice(element), &[])))
            }
            Shape::Array(element, len) => {
                let Some(element) = self.caller_term(terms, types, element, nesting)? else {
                    return Ok(None);
                };
                Ok(Some(terms.structure(
                    types,
                    Shape::Array(element, len),
                    &[],
                )))
            }
            Shape::DependentArray(element, len) => {
                let Some(element) = self.caller_term(terms, types, element, nesting)? else {
                    return Ok(None);
                };
                Ok(Some(terms.structure(
                    types,
                    Shape::DependentArray(element, len),
                    &[],
                )))
            }
            Shape::Tuple(elements) => {
                let count = terms.list_len(types, term, elements);
                let mut mapped = Vec::with_capacity(count);
                for index in 0..count {
                    let child = terms.list_child(types, term, elements, index);
                    let Some(child) = self.caller_term(terms, types, child, nesting)? else {
                        return Ok(None);
                    };
                    mapped.push(child);
                }
                Ok(Some(terms.structure(
                    types,
                    Shape::Tuple(List::EMPTY),
                    &mapped,
                )))
            }
            Shape::Aggregate(..) | Shape::Opaque(..) | Shape::Future(..) => {
                let (Shape::Aggregate(_, _, regions, arguments)
                | Shape::Opaque(_, _, regions, arguments)
                | Shape::Future(_, regions, arguments)) = shape
                else {
                    unreachable!()
                };
                let Some(regions) = self.caller_region_list(types, regions, nesting) else {
                    return Ok(None);
                };
                let Some(args) = self.caller_arguments(terms, types, term, arguments, nesting)?
                else {
                    return Ok(None);
                };
                let mapped = match shape {
                    Shape::Aggregate(def, index, ..) => {
                        terms.nominal(types, def, index, regions, &args)
                    }
                    Shape::Opaque(id, flags, ..) => terms.opaque(types, id, flags, regions, &args),
                    Shape::Future(id, ..) => terms.future(types, id, regions, &args),
                    _ => unreachable!(),
                };
                Ok(Some(mapped))
            }
            Shape::Function {
                binders,
                parameters,
                result,
                unsafe_,
                abi,
                variadic,
            } => {
                let inner = nesting + 1;
                let count = terms.list_len(types, term, parameters);
                let mut mapped = Vec::with_capacity(count);
                for index in 0..count {
                    let child = terms.list_child(types, term, parameters, index);
                    let Some(child) = self.caller_term(terms, types, child, inner)? else {
                        return Ok(None);
                    };
                    mapped.push(child);
                }
                let Some(result) = self.caller_term(terms, types, result, inner)? else {
                    return Ok(None);
                };
                Ok(Some(terms.structure(
                    types,
                    Shape::Function {
                        binders,
                        parameters: List::EMPTY,
                        result,
                        unsafe_,
                        abi,
                        variadic,
                    },
                    &mapped,
                )))
            }
            _ => Ok(None),
        }
    }
}

impl Terms {
    // Infer an associated result that depends on an input of a more
    // general function item. For instance, matching fn(&mut &'a str)
    // -> &'a str against for<'b> FnMut(&'b mut I) -> O with I = &'s str
    // fixes 'a to 's. The callback's own 'b must stay under its binder.
    pub(in crate::names::types) fn infer_callback_result(
        &mut self,
        types: &mut Types,
        actual: Term,
        expected: Term,
    ) -> Result<(), Failure> {
        use super::Relation;

        let actual = self.find_root(actual);
        let expected = self.find_root(expected);
        let Some(Shape::Function {
            binders, result, ..
        }) = self.shape(types, actual)
        else {
            return Ok(());
        };
        if binders == 0 || result.concrete().is_some_and(|ty| !types.has_regions(ty)) {
            return Ok(());
        }
        let Some(Shape::Function {
            result: output,
            binders: required,
            ..
        }) = self.shape(types, expected)
        else {
            return Ok(());
        };
        if binders <= required || self.find_root(output).concrete().is_some() {
            return Ok(());
        }
        // The preview can use the caller's bindings. Only the final
        // proof may impose equalities between separate input positions.
        let checkpoint = self.checkpoint();
        let mut alignment = Some(Alpha::new(true));
        let matched = self.relate_in_scope(
            types,
            actual,
            expected,
            Relation::CallableInference { inputs_only: true },
            true,
            &mut alignment,
        );
        self.resolve_checkpoint(checkpoint, false);
        match matched {
            Err(Failure::Budget) => return Err(Failure::Budget),
            Err(_) => return Ok(()),
            Ok(()) => {}
        }
        let Some(alignment) = alignment.filter(|a| !a.callable_lifetime_mismatch()) else {
            return Ok(());
        };
        if let Some(output_type) = alignment.caller_term(self, types, result, 0)? {
            self.relate(types, output_type, output, Relation::TraitEqual, true)?;
        }
        Ok(())
    }

    pub(super) fn captures_trait_binder(
        &mut self,
        types: &Types,
        value: Term,
        outer: u32,
    ) -> Result<bool, Failure> {
        self.contains_free_region(types, &[value], Some(outer), false)
    }

    pub(in crate::names::types) fn has_free_bound_regions(
        &mut self,
        types: &Types,
        value: Term,
    ) -> Result<bool, Failure> {
        self.contains_free_region(types, &[value], None, false)
    }

    /// Pending regions also need translation when the terms move from a
    /// caller's inference context into a closure's own lifetime frame.
    pub(in crate::names::types) fn needs_region_translation(
        &mut self,
        types: &Types,
        components: &[Term],
    ) -> Result<bool, Failure> {
        self.contains_free_region(types, components, None, true)
    }

    fn contains_free_region(
        &mut self,
        types: &Types,
        components: &[Term],
        outer: Option<u32>,
        include_pending: bool,
    ) -> Result<bool, Failure> {
        let mut work: Vec<_> = components.iter().map(|&term| (term, 0)).collect();
        let mut seen = HashSet::default();
        while let Some((term, inner)) = work.pop() {
            self.spend()?;
            let term = self.root(term);
            if term.concrete().is_some_and(|ty| !types.has_regions(ty))
                || !seen.insert((term, inner))
            {
                continue;
            }
            let captures = |region, inner| match region {
                Region::Pending(_) => include_pending,
                Region::Bound { depth, .. } if depth >= inner => {
                    outer.is_none_or(|outer| depth - inner < outer)
                }
                _ => false,
            };
            if let Some(object) = self.object_term(types, term) {
                if captures(object.region, inner) {
                    return Ok(true);
                }
                let bounds = object.bounds(self, types);
                for index in 0..bounds.len() {
                    let bound = bounds.get(index);
                    if let Some(inputs) = bound.inputs() {
                        let depth = inner + u32::from(inputs.binders != 0);
                        if types
                            .region_lists
                            .get(inputs.lifetimes)
                            .iter()
                            .any(|&region| captures(region, depth))
                        {
                            return Ok(true);
                        }
                        work.extend(bound.result().map(|result| (result, depth)));
                        work.extend(
                            object
                                .arguments(self, types, inputs.arguments)
                                .iter()
                                .filter_map(|arg| match *arg {
                                    Argument::Type(ty) => Some((ty, depth)),
                                    Argument::Const(_) => None,
                                }),
                        );
                    } else if let ObjectBound::SelfOutlives(region) = bound
                        && captures(region, inner)
                    {
                        return Ok(true);
                    }
                }
                continue;
            }
            match self.shape(types, term) {
                Some(Shape::Reference(_, region, _)) if captures(region, inner) => return Ok(true),
                Some(
                    Shape::Aggregate(_, _, regions, _)
                    | Shape::Opaque(_, _, regions, _)
                    | Shape::Item(_, _, _, regions)
                    | Shape::Projection(_, _, regions, ..),
                ) if types
                    .region_lists
                    .get(regions)
                    .iter()
                    .any(|&region| captures(region, inner)) =>
                {
                    return Ok(true);
                }
                Some(Shape::Projection(_, _, _, arguments))
                    if types
                        .region_lists
                        .get(types.arguments.family_arguments(arguments).0)
                        .iter()
                        .any(|&region| captures(region, inner)) =>
                {
                    return Ok(true);
                }
                Some(shape) => {
                    let inner = inner + u32::from(matches!(shape, Shape::Function { .. }));
                    self.walk.clear();
                    // Canonical and deferred nodes use distinct child lists.
                    if let Some(ty) = term.concrete() {
                        self.walk_canonical_children(types, ty, shape);
                    } else {
                        self.push_children(types, term, shape);
                    }
                    work.extend(self.walk.iter().copied().map(|child| (child, inner)));
                }
                None => {}
            }
        }
        Ok(false)
    }

    fn walk_canonical_children(&mut self, types: &Types, ty: TypeId, shape: Shape<Term>) {
        let (arguments, family_args) = match shape {
            Shape::Item(_, signature, arguments, _) => {
                self.walk.push(signature);
                (arguments, List::EMPTY)
            }
            Shape::Closure(_, signature, arguments, environment) => {
                self.walk.extend([signature, environment]);
                (arguments, List::EMPTY)
            }
            Shape::Aggregate(_, _, _, arguments) | Shape::Opaque(_, _, _, arguments) => {
                (arguments, List::EMPTY)
            }
            Shape::Projection(_, subject, _, arguments) => {
                self.walk.push(subject);
                (arguments, types.arguments.family_arguments(arguments).1)
            }
            _ => {
                self.push_children(types, ty.into(), shape);
                return;
            }
        };
        self.walk.extend(
            types
                .arguments
                .get(arguments)
                .iter()
                .chain(types.arguments.get(family_args))
                .filter_map(|arg| match arg {
                    Argument::Type(term) => Some(*term),
                    Argument::Const(_) => None,
                }),
        );
    }
}

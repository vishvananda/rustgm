use super::{
    Body, Capability, DefId, Missing, Predicate, Result, Shape, Site, Terms, TypeId, declarations,
    store,
};
use crate::fasthash::HashSet;
use declarations::traits::{Application, Goal, Outcome, UNSATISFIED};

impl Body<'_, '_> {
    pub(super) fn retain_body_const_drops(&mut self) -> Result<()> {
        let typed = &self.checker.typed;
        if !self.execution.const_function
            || self.const_query
            || typed.aggregates.destructors.is_empty()
        {
            return Ok(());
        }
        let Some(definition) = self
            .checker
            .graph
            .role(crate::names::source_bindings::Role::Destruct)
        else {
            return Ok(());
        };
        let scope = self.scratch.closure_contract_owner;
        let parameters = scope.and_then(|owner| typed.function_body(owner)).map_or(
            store::List::EMPTY,
            |function| {
                let Shape::Function { parameters, .. } = typed.types.get(function.signature) else {
                    unreachable!()
                };
                parameters
            },
        );
        let candidates = self
            .scratch
            .nodes
            .iter()
            .map(|&(site, _)| {
                typed.facts[site.file.index()][site.node.index()].ok_or(Missing("expression type"))
            })
            .chain(
                self.scratch
                    .local_types
                    .iter()
                    .map(|&(def, _)| typed.definition_type(def)),
            )
            .chain(typed.types.lists.get(parameters).iter().copied().map(Ok));
        let mut required = Vec::new();
        for candidate in candidates {
            let ty = candidate?;
            let needs_proof = if let Some(method) = typed.custom_drop(ty) {
                typed.imported_const_functions.contains(&method)
                    || typed
                        .const_methods
                        .as_ref()
                        .is_some_and(|methods| methods.contains(&method))
            } else {
                typed.types.storage_needs_drop(ty)
                    && matches!(
                        typed.types.get(ty),
                        Shape::Aggregate(..)
                            | Shape::Tuple(..)
                            | Shape::Array(..)
                            | Shape::DependentArray(..)
                            | Shape::Slice(..)
                            | Shape::Closure(..)
                            | Shape::Projection(..)
                    )
            };
            if needs_proof {
                required.push(ty);
            }
        }
        required.sort_unstable_by_key(|ty| ty.index());
        required.dedup();
        if required.is_empty() {
            return Ok(());
        }
        let root = self.regions.root;
        let mut proved = Vec::new();
        let mut terms = Terms::default();
        let work = &mut self.scratch.trait_work;
        for ty in required {
            let application = Application {
                definition,
                subject: ty,
                lifetimes: store::List::EMPTY,
                arguments: store::List::EMPTY,
            };
            match self.checker.check_const_trait_call(
                root,
                scope,
                application,
                (&mut work.proof, &mut terms),
            ) {
                Ok(()) => proved.push(ty),
                Err(error) if error.has_message(UNSATISFIED) => {}
                Err(error) => return Err(error),
            }
        }
        if !proved.is_empty() {
            self.checker
                .typed
                .contracts
                .body_const_drops
                .get_or_insert_with(Box::default)
                .insert(root, proved.into_boxed_slice());
        }
        Ok(())
    }

    pub(super) fn retain_body_copies(&mut self) -> Result<()> {
        if !self.checker.for_lowir || self.const_query {
            return Ok(());
        }
        let Some(owner) = self.trait_owner.or(self.scratch.closure_contract_owner) else {
            return Ok(());
        };
        let Some(definition) = self
            .checker
            .graph
            .role(crate::names::source_bindings::Role::Copy)
        else {
            // Without a source sysroot, Copy is a capability. Its
            // inherited proofs still belong to this closure's body.
            if let Some(types) = self
                .scratch
                .copy_captures
                .get()
                .filter(|set| !set.is_empty())
            {
                let mut copies: Vec<_> = types.iter().copied().collect();
                copies.sort_unstable_by_key(|ty| ty.index());
                self.publish_body_copies(copies);
            }
            return Ok(());
        };
        let mut seen = HashSet::default();
        let mut proved = Vec::new();
        let mut conditional = Vec::new();
        let mut terms = None;
        let mut inherited_copies = None;
        let mut components = Vec::new();
        // An inherited field is a value read even though no field
        // expression appears in a struct update. Use the instantiated
        // field type that the IR will read and the same per-body proofs
        // as for an explicit field expression.
        let inherited = self.scratch.inherited_fields.as_slice();
        if !inherited.is_empty() {
            self.checker.prepare_applications()?;
            let typed = &self.checker.typed;
            for &(site, field) in inherited {
                let owner = typed.facts[site.file.index()][site.node.index()]
                    .ok_or(Missing("struct update type"))?;
                components.push((site, typed.aggregates.field_type(owner, field)));
            }
        }
        let expressions = self.scratch.nodes.len();
        let locals = expressions + self.scratch.local_types.len();
        let calls = locals + self.scratch.method_calls.len();
        for index in 0.. {
            let (site, ty) = if index < expressions {
                let site = self.scratch.nodes[index].0;
                (
                    site,
                    self.checker.typed.facts[site.file.index()][site.node.index()]
                        .ok_or(Missing("expression type"))?,
                )
            } else if index < locals {
                // Destructuring can read a field without an expression of
                // that type. Its binding still needs the body's Copy proof.
                let def = self.scratch.local_types[index - expressions].0;
                (
                    self.checker
                        .graph
                        .def(def)
                        .site
                        .unwrap_or(self.regions.root),
                    self.checker.typed.definition_type(def)?,
                )
            } else if index < calls {
                // A by-value receiver reached by autoderef has the inner
                // type, while its source expression still has the outer type.
                let Some((site, receiver)) =
                    self.scratch.method_calls[index - locals].value_receiver()
                else {
                    continue;
                };
                (site, self.finish_term(receiver)?)
            } else if let Some(&component) = components.get(index - calls) {
                component
            } else {
                break;
            };
            let types = &self.checker.typed.types;
            // Copying an array or a tuple copies each element. The region
            // check proves the compound from its elements' Copy proofs here.
            match types.get(ty) {
                Shape::Tuple(fields) => {
                    if open_compound(types, ty) && seen.insert(ty) {
                        let fields = types.lists.get(fields).iter();
                        components.extend(fields.map(|&field| (site, field)));
                    }
                    continue;
                }
                Shape::Array(element, _) | Shape::DependentArray(element, _) => {
                    if open_compound(types, ty) && seen.insert(ty) {
                        components.push((site, element));
                    }
                    continue;
                }
                Shape::Closure(_, _, _, env) => {
                    if env != super::UNIT && seen.insert(ty) {
                        components.push((site, env));
                    }
                    continue;
                }
                _ => {}
            }
            // Equality can transfer a bound on an associated type to a
            // parameter. Keep the resulting Copy proof local to this body.
            if matches!(types.get(ty), Shape::Projection(..) | Shape::Parameter(..))
                && !types.is_copy(ty)
                && seen.insert(ty)
            {
                let application = Application {
                    definition,
                    subject: ty,
                    lifetimes: store::List::EMPTY,
                    arguments: store::List::EMPTY,
                };
                let available = if self.trait_owner.is_some() {
                    self.assumed_copy(site, application)?
                } else {
                    // Region-free caller premises use the same type IDs in
                    // a closure. Its regions and local proofs remain separate.
                    inherited_copies
                        .get_or_insert_with(|| {
                            self.checker
                                .owner_predicates(owner)
                                .iter()
                                .filter_map(|&(_, predicate)| match predicate {
                                    Predicate::Trait(copy)
                                        if copy.definition == definition
                                            && !self
                                                .checker
                                                .typed
                                                .types
                                                .has_regions(copy.subject) =>
                                    {
                                        Some(copy)
                                    }
                                    _ => None,
                                })
                                .collect::<HashSet<_>>()
                        })
                        .contains(&application)
                };
                if available {
                    proved.push(ty);
                }
                continue;
            }
            if !matches!(types.get(ty), Shape::Aggregate(..))
                || !open_compound(types, ty)
                || !seen.insert(ty)
            {
                continue;
            }
            if self
                .scratch
                .copy_captures
                .get()
                .is_some_and(|copies| copies.contains(&ty))
            {
                proved.push(ty);
                continue;
            }
            if let Some(requirements) =
                self.body_copy_requirements(site, definition, ty, &mut terms)?
            {
                let regions: Box<[_]> = requirements
                    .iter()
                    .copied()
                    .filter(|predicate| {
                        matches!(predicate, Predicate::Type(..) | Predicate::Region(..))
                    })
                    .collect();
                if regions.is_empty() {
                    proved.push(ty);
                } else {
                    conditional.push(super::super::regions::ConditionalCopy { ty, regions });
                }
            }
        }
        if !proved.is_empty() {
            self.publish_body_copies(proved);
        }
        if !conditional.is_empty() {
            self.checker
                .typed
                .contracts
                .conditional_copies
                .get_or_insert_with(Box::default)
                .insert(self.regions.root, conditional.into_boxed_slice());
        }
        Ok(())
    }

    fn publish_body_copies(&mut self, types: Vec<TypeId>) {
        self.checker
            .typed
            .contracts
            .body_copies
            .get_or_insert_with(Box::default)
            .insert(self.regions.root, types.into_boxed_slice());
    }

    pub(super) fn nominal_capture_may_copy(
        &mut self,
        site: Site,
        owner: DefId,
        nominal: u32,
    ) -> Result<bool> {
        let Some(copy) = self
            .checker
            .graph
            .role(crate::names::source_bindings::Role::Copy)
        else {
            return Ok(self.checker.typed.aggregates.nominals[nominal as usize]
                .derives
                .copy);
        };
        if self.checker.has_nominal_candidate(site, copy, owner)? {
            return Ok(true);
        }
        self.prepare_trait_assumptions()?;
        let assumptions = &self.scratch.trait_work.assumptions;
        Ok(assumptions.has_quantified_trait(copy)
            || assumptions.matching(copy).iter().any(|bound| {
                matches!(self.checker.typed.types.get(bound.subject), Shape::Aggregate(def, ..) if def == owner)
            }))
    }

    // Capture classification and the later move check must see the same
    // Copy bounds, including those declared on an associated type.
    fn assumed_copy(&mut self, site: Site, application: Application) -> Result<bool> {
        self.prepare_trait_assumptions()?;
        let assumptions = &mut self.scratch.trait_work.assumptions;
        if assumptions.contains(application) {
            return Ok(true);
        }
        if !matches!(
            self.checker.typed.types.get(application.subject),
            Shape::Projection(..)
        ) {
            return Ok(false);
        }
        assumptions.extend_projection_contracts(self.checker, site, application.subject)?;
        Ok(assumptions.contains(application))
    }

    pub(super) fn repeat_operand_is_copy(&mut self, site: Site, ty: TypeId) -> Result<bool> {
        if self.checker.copy_property_for_use(ty)? {
            return Ok(true);
        }
        if !self.checker.for_lowir || !self.checker.graph.has_source_sysroot() {
            return Ok(false);
        }
        let Some(copy) = self
            .checker
            .graph
            .role(crate::names::source_bindings::Role::Copy)
        else {
            return Ok(false);
        };
        let mut pending = vec![ty];
        let mut seen = HashSet::default();
        while let Some(current) = pending.pop() {
            if self.checker.copy_property_for_use(current)? || !seen.insert(current) {
                continue;
            }
            match self.checker.typed.types.get(current) {
                Shape::Tuple(items) => {
                    pending.extend_from_slice(self.checker.typed.types.lists.get(items));
                }
                Shape::Array(element, _) | Shape::DependentArray(element, _) => {
                    pending.push(element);
                }
                Shape::Aggregate(..) => {
                    let Some(requirements) =
                        self.body_copy_requirements(site, copy, current, &mut None)?
                    else {
                        return Ok(false);
                    };
                    let requirements = requirements.to_vec();
                    for predicate in requirements {
                        if matches!(predicate, Predicate::Type(..) | Predicate::Region(..)) {
                            self.require_predicate(site, predicate);
                        }
                    }
                }
                _ => return Ok(false),
            }
        }
        Ok(true)
    }

    pub(super) fn captured_value_is_copy(&mut self, site: Site, ty: TypeId) -> Result<bool> {
        if self.checker.copy_property_for_use(ty)? {
            return Ok(true);
        }
        if self.trait_owner.is_none() || !self.checker.for_lowir {
            return Ok(false);
        }
        let copy = self
            .checker
            .graph
            .role(crate::names::source_bindings::Role::Copy);
        match self.checker.typed.types.get(ty) {
            Shape::Aggregate(..) => {
                return match copy {
                    Some(definition) => self.copied_nominal_capture(site, definition, ty),
                    None => Ok(false),
                };
            }
            Shape::Parameter(..) | Shape::Projection(..) => {}
            _ => return Ok(false),
        }
        if let Some(definition) = copy {
            return self.assumed_copy(
                site,
                Application {
                    definition,
                    subject: ty,
                    lifetimes: store::List::EMPTY,
                    arguments: store::List::EMPTY,
                },
            );
        }
        self.prepare_trait_assumptions()?;
        if matches!(self.checker.typed.types.get(ty), Shape::Projection(..)) {
            self.scratch
                .trait_work
                .assumptions
                .extend_projection_contracts(self.checker, site, ty)?;
        }
        let assumptions = &self.scratch.trait_work.assumptions;
        let copied = assumptions.implied.iter().any(|&(_, predicate)| {
            matches!(predicate, Predicate::Capability(subject, Capability::Copy, _) if subject == ty)
        });
        if copied {
            self.scratch.copy_captures.ensure().insert(ty);
        }
        Ok(copied)
    }

    // Global Copy bits exclude applications containing associated types.
    // A move closure can still read such a field by value if its body's
    // premises suffice without additional lifetime requirements.
    fn copied_nominal_capture(
        &mut self,
        site: Site,
        definition: DefId,
        ty: TypeId,
    ) -> Result<bool> {
        if !open_compound(&self.checker.typed.types, ty) {
            return Ok(false);
        }
        if self
            .scratch
            .copy_captures
            .get()
            .is_some_and(|copies| copies.contains(&ty))
        {
            return Ok(true);
        }
        let Some(requirements) = self.body_copy_requirements(site, definition, ty, &mut None)?
        else {
            return Ok(false);
        };
        if requirements
            .iter()
            .any(|p| matches!(p, Predicate::Type(..) | Predicate::Region(..)))
        {
            return Ok(false);
        }
        self.scratch.copy_captures.ensure().insert(ty);
        Ok(true)
    }

    fn body_copy_requirements(
        &mut self,
        site: Site,
        definition: DefId,
        ty: TypeId,
        terms: &mut Option<Terms>,
    ) -> Result<Option<&[Predicate]>> {
        if !self.checker.has_copy_candidate(site, definition, ty)? {
            return Ok(None);
        }
        self.prepare_trait_assumptions()?;
        let work = &mut self.scratch.trait_work;
        let terms = terms.get_or_insert_with(Terms::default);
        terms.reset();
        let goal = Goal {
            definition,
            subject: ty.into(),
            arguments: Vec::new(),
            lifetimes: store::List::EMPTY,
            assumption_only: false,
            origin: None,
        };
        let outcome =
            work.proof
                .prove(self.checker, site, terms, &work.assumptions, &goal, None)?;
        if !matches!(outcome, Outcome::Proven(_))
            || !self
                .checker
                .copy_requirements_are_formed(ty, &work.proof, true)
        {
            return Ok(None);
        }
        // Matching an impl for a fixed lifetime, including inside a type
        // argument of another Copy impl, also requires its slot equalities.
        for &(left, right) in &work.proof.equalities {
            work.proof.requirements.extend([
                Predicate::Region(left, right),
                Predicate::Region(right, left),
            ]);
        }
        Ok(Some(&work.proof.requirements))
    }
}

/// Whether a compound's Copy property can depend on the body's bounds.
fn open_compound(types: &store::Types, ty: store::TypeId) -> bool {
    !types.is_copy(ty) && (types.has_parameters(ty) || types.has_regions(ty))
}

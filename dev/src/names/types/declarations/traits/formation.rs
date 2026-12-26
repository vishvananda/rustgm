use super::proof::{Elaboration, PredicateTypeGraph};
use super::{
    Application, Argument, Assumptions, Checker, DefId, Goal, HashMap, HashSet, ItemKind, List,
    Missing, NonZeroU32, OwnerKind, Predicate, Region, Result, Shape, Site, Syntax, Terms,
    TraitProof, TypeEnvironment, TypeId, Types, regions, results, retain_condition_shape,
    selection,
};
use crate::names::Kind;
use crate::names::types::FactResult;

impl Checker<'_> {
    /// Supertrait equalities must be well formed at the trait declaration.
    /// There need not be an impl, or even a use of the declared trait.
    pub(super) fn check_supertrait_equalities(&self) -> Result<()> {
        let mut proof = regions::Proof::default();
        for owner in &self.typed.associated.owners {
            let OwnerKind::Trait(definition) = owner.kind else {
                continue;
            };
            let Some(predicates) = self.typed.associated.predicates.get(&definition) else {
                continue;
            };
            let mut obligations = predicates
                .iter()
                .filter_map(|&(site, predicate)| match predicate {
                    Predicate::ProjectionEq(_, rhs) if self.typed.types.has_regions(rhs) => {
                        Some((site, rhs, 0u32))
                    }
                    Predicate::ForAll(id) => match self.typed.quantified(id).predicate {
                        Predicate::ProjectionEq(_, rhs) if self.typed.types.has_regions(rhs) => {
                            Some((site, rhs, 1u32))
                        }
                        _ => None,
                    },
                    _ => None,
                })
                .peekable();
            let Some(&(source, _, _)) = obligations.peek() else {
                continue;
            };
            proof.start(self.typed.traits.schemas[&definition].lifetimes, 0, &[]);
            for &(site, predicate) in predicates {
                proof.predicate(&self.typed, predicate, true, site);
            }
            for (site, rhs, binders) in obligations {
                if binders == 0 {
                    proof.well_formed(&self.typed, rhs, false, site);
                } else {
                    proof.well_formed_under_binders(&self.typed, rhs, binders, site);
                }
            }
            proof.check(self.graph, source)?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn impl_header_has_unstable_input(
        &self,
        source: Site,
        goal: Application,
    ) -> bool {
        let graph = self.graph;
        if graph.unstable_api_policy(goal.definition) {
            return true;
        }
        let ItemKind::Impl {
            target,
            trait_path: Some(path),
            ..
        } = self.item(source).kind
        else {
            unreachable!();
        };
        // Use the resolved names from the checked header. Normalization can
        // erase an unstable alias and implementation premises are not inputs.
        let mut pending = vec![source.child(path), source.child(target)];
        while let Some(site) = pending.pop() {
            if self.references.get(&site).is_some_and(|&def| {
                matches!(
                    graph.def(def).kind,
                    Kind::Struct
                        | Kind::Enum
                        | Kind::Alias
                        | Kind::Trait
                        | Kind::TraitAlias
                        | Kind::ForeignType
                ) && graph.unstable_api_policy(def)
            }) {
                return true;
            }
            match self.syntax(site) {
                Syntax::NeverType => return true,
                Syntax::Path(_, children) | Syntax::TraitType(_, children) => {
                    pending.extend(self.children(site, children));
                }
                Syntax::Type(crate::syntax::TypeFlavor::Array, children) => {
                    pending.extend(self.children(site, children).take(1));
                }
                Syntax::Type(_, children) => pending.extend(self.children(site, children)),
                Syntax::Group(node)
                | Syntax::Attributed(_, _, node)
                | Syntax::Expansion(_, Some(node))
                | Syntax::Bound(_, _, node, _) => {
                    pending.push(site.child(node));
                }
                Syntax::Qualified(subject, trait_path, member) => {
                    pending.extend([site.child(subject), site.child(member)]);
                    pending.extend(trait_path.map(|node| site.child(node)));
                }
                Syntax::Applied(name, arguments, result, _)
                | Syntax::Constraint(name, result, arguments) => {
                    pending.push(site.child(name));
                    pending.extend(self.children(site, arguments));
                    pending.extend(result.map(|node| site.child(node)));
                }
                Syntax::FunctionType(id) => {
                    let signature =
                        &graph.modules.file(site.file).arena.items.function_types[id as usize];
                    if matches!(
                        crate::names::types::linkage::callable_convention(
                            graph,
                            site,
                            signature.abi
                        ),
                        Some(
                            crate::names::types::store::Abi::RustCall
                                | crate::names::types::store::Abi::Unadjusted
                        )
                    ) {
                        return true;
                    }
                    pending.extend(
                        signature
                            .result
                            .map(|node| site.child(node))
                            .filter(|&result| !matches!(self.syntax(result), Syntax::NeverType)),
                    );
                    pending.extend(
                        self.children(site, signature.parameters)
                            .filter_map(|param| {
                                let param = graph.unwrapped(param)?;
                                self.syntax(param).field().map(|(_, _, ty)| param.child(ty))
                            }),
                    );
                }
                _ => {}
            }
        }
        false
    }

    pub(in crate::names::types::declarations) fn normalize_impl_application(
        &mut self,
        owner: DefId,
        application: Application,
        predicates: &[(Site, Predicate)],
        (inputs, binders): (&mut List, u32),
    ) -> Result<Application> {
        if !application.contains_projection(&self.typed.types) {
            return Ok(application);
        }
        let source = self.graph.def(owner).source_site()?;
        let ItemKind::Impl {
            target,
            trait_path: Some(path),
            ..
        } = self.item(source).kind
        else {
            unreachable!();
        };
        let mut work = self
            .header_readiness
            .as_mut()
            .ok_or(Missing("header readiness state"))?
            .predicate_shapes
            .take()
            .unwrap_or_default();
        work.assumptions.clear();
        work.solver.start_body();
        // Self and the trait inputs share one binder and a complete set of
        // premises. A member proved from either can supply both.
        work.shapes.graph.clear();
        work.assumptions
            .extend_predicates(self, source, predicates)?;
        let mut subject = [application.subject];
        let target = source.child(target);
        work.solver.normalize_header_inputs(
            self,
            target,
            &work.assumptions,
            &mut subject,
            (owner, binders, *inputs),
            &mut work.shapes.graph,
        )?;
        if self.inspect_traits && subject[0] != application.subject {
            let original = self
                .typed
                .normalized_node(target)
                .map_or(application.subject, |(original, _)| original);
            self.typed
                .retain_normalized_node(target, original, subject[0]);
        }
        let types = &self.typed.types;
        work.shapes.arguments.clear();
        work.shapes
            .arguments
            .extend_from_slice(types.arguments.get(application.arguments));
        work.shapes.roots.clear();
        work.shapes
            .roots
            .extend(work.shapes.arguments.iter().filter_map(|arg| match arg {
                Argument::Type(ty) => ty.concrete(),
                Argument::Const(_) => None,
            }));
        work.solver.normalize_header_inputs(
            self,
            source.child(path),
            &work.assumptions,
            &mut work.shapes.roots,
            (owner, binders, *inputs),
            &mut work.shapes.graph,
        )?;
        let mut roots = work.shapes.roots.iter().copied();
        // A written borrow of a projection implies the same outlives
        // bound on its normalized referent. Keep both input forms,
        // but never infer a new borrow from an erased projection.
        let types = &self.typed.types;
        let mut borrowed = None;
        let mut keep_borrow = |written, normalized| {
            if written != normalized && matches!(types.get(written), Shape::Reference(..)) {
                borrowed
                    .get_or_insert_with(|| types.lists.get(*inputs).to_vec())
                    .push(normalized);
            }
        };
        keep_borrow(application.subject, subject[0]);
        for argument in &mut work.shapes.arguments {
            if let Argument::Type(ty) = argument {
                let normalized = roots.next().ok_or(Missing("root expression"))?;
                keep_borrow(ty.resolved_type()?, normalized);
                *ty = normalized.into();
            }
        }
        if let Some(forms) = borrowed {
            *inputs = self.typed.types.lists.intern(&forms);
        }
        let arguments = self.typed.types.arguments.intern(&work.shapes.arguments);
        self.header_readiness
            .as_mut()
            .ok_or(Missing("header readiness state"))?
            .predicate_shapes = Some(work);
        if subject[0] != application.subject || arguments != application.arguments {
            self.record_normalized_impl_header(owner);
        }
        Ok(Application {
            subject: subject[0],
            arguments,
            ..application
        })
    }
}

pub(super) const ARGUMENT_LIFETIME: &str = "trait argument lifetime requirement is not satisfied: required lifetime does not outlive its target";

#[derive(Default)]
pub(in crate::names::types::declarations) struct ReceiverCandidateViews {
    retained: HashSet<(DefId, DefId, NonZeroU32)>,
    substitute: regions::substitute::Substituter,
    lifetimes: Vec<Region>,
}

impl ReceiverCandidateViews {
    pub(super) fn retain(
        &mut self,
        checker: &mut Checker<'_>,
        definition: DefId,
        subject: TypeId,
        base: NonZeroU32,
    ) -> FactResult<()> {
        let typed = &mut checker.typed;
        let Shape::Aggregate(head, ..) = typed.types.get(subject) else {
            return Ok(());
        };
        let headers = typed
            .traits
            .candidates_for((definition, selection::Head::Nominal(head)), false);
        if headers.len() < 2 || !self.retained.insert((definition, head, base)) {
            return Ok(());
        }
        // Inspection keeps the written candidate headers in the local
        // witness scope. Selection still proves the original application.
        for &header in headers {
            let implementation = typed.traits.implementations[header as usize];
            if implementation.universals == 0 {
                continue;
            }
            self.substitute.reset();
            self.lifetimes.clear();
            for slot in 0..implementation.universals {
                self.lifetimes.push(Region::pending_at(base, slot)?);
            }
            self.substitute.apply(
                &mut typed.types,
                implementation.application.subject,
                0,
                &regions::substitute::Substitution {
                    arguments: &self.lifetimes,
                    captures: &[],
                    remove_binder: false,
                },
            );
        }
        Ok(())
    }
}

#[derive(Default)]
pub(in crate::names::types) struct DeclarationAliases {
    pub(in crate::names::types) regions: Vec<Region>,
    pub(in crate::names::types) substitute: regions::substitute::Substituter,
    static_shape: Option<Box<regions::substitute::Substituter>>,
}

impl DeclarationAliases {
    pub(in crate::names::types::declarations) fn equation(
        &mut self,
        types: &mut Types,
        (left, right): (TypeId, TypeId),
    ) -> (TypeId, TypeId) {
        if self.regions.is_empty() {
            return (left, right);
        }
        let env = regions::substitute::Substitution {
            arguments: &self.regions,
            captures: &[],
            remove_binder: false,
        };
        (
            self.substitute.apply(types, left, 0, &env),
            self.substitute.apply(types, right, 0, &env),
        )
    }

    pub(in crate::names::types) fn open(
        &mut self,
        checker: &Checker<'_>,
        proof: &mut regions::Proof,
        binders: u32,
        source: Site,
    ) -> Result<()> {
        self.regions.clear();
        self.substitute.reset();
        if !checker.listing.semantics || binders == 0 {
            return Ok(());
        }
        let start = proof.declaration_witness_base();
        let end = start
            .checked_add(binders)
            .filter(|end| end.get() as usize <= regions::LIMIT)
            .ok_or_else(|| checker.error(source, "region contract work budget exhausted"))?;
        proof.register_declaration_witnesses(end, source);
        self.regions.extend(Region::pending_between(start, end));
        for (index, &alias) in self.regions.iter().enumerate() {
            let bound = Region::Bound {
                depth: 0,
                index: u32::try_from(index)?,
            };
            for (left, right) in [(alias, bound), (bound, alias)] {
                proof.predicate(
                    &checker.typed,
                    Predicate::Region(left, right),
                    false,
                    source,
                );
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn application(
        &mut self,
        types: &mut Types,
        goal: Application,
    ) -> Application {
        if self.regions.is_empty() {
            return goal;
        }
        goal.substitute_regions(
            types,
            &mut self.substitute,
            &regions::substitute::Substitution {
                arguments: &self.regions,
                captures: &[],
                remove_binder: false,
            },
        )
    }

    pub(super) fn retain_source_impl_inputs(
        &mut self,
        checker: &mut Checker<'_>,
        goal: Application,
    ) -> FactResult<()> {
        use crate::names::source_bindings::Role;

        let pointer = (checker.inspect_legacy_receivers()
            && checker.graph.role(Role::LegacyReceiver) == Some(goal.definition))
        .then(|| checker.legacy_reference_input(goal.subject))
        .flatten();
        let types = &mut checker.typed.types;
        if let Some(pointer) = pointer {
            let (opened, _) = self.equation(types, (pointer, pointer));
            self.retain_static_inputs(
                types,
                Application {
                    subject: opened,
                    ..goal
                },
            )?;
        }
        let opened = self.application(types, goal);
        self.retain_static_inputs(types, opened)?;
        Ok(())
    }

    pub(super) fn retain_static_inputs(
        &mut self,
        types: &mut Types,
        opened: Application,
    ) -> FactResult<()> {
        let scratch = self.static_shape.get_or_insert_with(Box::default);
        scratch.reset();
        retain_condition_shape(types, scratch, opened.subject);
        for index in 0..types.arguments.get(opened.arguments).len() {
            if let Argument::Type(ty) = types.arguments.get(opened.arguments)[index] {
                retain_condition_shape(
                    types,
                    scratch,
                    ty.concrete().ok_or(Missing("concrete trait argument"))?,
                );
            }
        }
        Ok(())
    }
}

impl Checker<'_> {
    pub(in crate::names::types::declarations) fn retain_inherited_header_predicates(
        &mut self,
        owner: DefId,
    ) -> Result<()> {
        let identity = self.typed.traits.identities[&owner];
        let inherited_equations =
            self.has_associated_equations() && self.typed.traits.supertraits.contains_key(&owner);
        if !inherited_equations
            && !self.owner_predicates(owner).iter().any(|&(_, predicate)| {
                matches!(predicate, Predicate::Trait(_))
                    && results::result_predicate_member(&self.typed.types, identity, predicate)
                        .is_some()
            })
        {
            return Ok(());
        }
        let source = self.graph.def(owner).source_site()?;
        let mut trace = Elaboration::default();
        Assumptions::default().extend_owner(self, owner, source, Some(&mut trace))?;
        for &(_, predicate) in &trace.derived {
            let Predicate::ProjectionEq(left, _) = predicate else {
                continue;
            };
            let receiver = self.projection_goal(left).1.subject;
            let Shape::Projection(member, ..) = self.typed.types.get(receiver) else {
                continue;
            };
            if self.typed.definitions[member.index()] == Some(receiver)
                && self.typed.types.declaring_trait(member) == owner
            {
                self.typed
                    .traits
                    .results_mut()?
                    .retain_inherited_header_equation(member);
            }
        }
        if !trace.derived.is_empty() {
            self.typed.traits.elaborated.insert(owner, trace.derived);
        }
        Ok(())
    }

    pub(super) fn permits_bound_features(&self, scope: Option<DefId>, required: DefId) -> bool {
        let bounds = &self.graph.feature_bounds;
        if bounds.is_empty() {
            return true;
        }
        let Some(needed) = bounds.get(&required) else {
            return true;
        };
        let inherited = scope.and_then(|def| self.typed.associated.method_predicate_owner(def));
        needed.iter().all(|name| {
            scope.into_iter().chain(inherited).any(|def| {
                bounds
                    .get(&def)
                    .is_some_and(|provided| provided.contains(name))
            })
        })
    }

    fn validate_bound_features(&self, owner: DefId, members: &[(Site, Predicate)]) -> Result<()> {
        for &(site, clause) in self.owner_predicates(owner).iter().chain(members) {
            let predicate = if let Predicate::ForAll(id) = clause {
                self.typed.quantified(id).predicate
            } else {
                clause
            };
            if let Predicate::Trait(goal) = predicate
                && !self.permits_bound_features(Some(owner), goal.definition)
            {
                return Err(self.error(
                    site,
                    "trait argument does not satisfy its declaration requirements",
                ));
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn validate_trait_applications(&mut self) -> Result<()> {
        if !self.has_trait_predicates() {
            return Ok(());
        }
        let (owners, bounded_members) = self.trait_application_owners();
        let mut bounded_members = bounded_members.into_iter().peekable();
        let mut assumptions = Assumptions::default();
        if self.has_associated_equations() {
            assumptions.track_equation_conflicts();
        }
        let mut proof = regions::Proof::default();
        let mut solver = TraitProof::default();
        let mut terms = Terms::default();
        let mut trace = Elaboration::default();
        let mut shapes = AssumptionShapes::default();
        let mut applications = Vec::new();
        let mut equalities = Vec::new();
        let mut quantified_inputs = Vec::new();
        let mut argument_requirements = HashMap::default();
        let mut nominals = super::generics::NominalApplications::default();
        let mut projected_outlives = results::ProjectionOutlives::default();
        let mut written_bounds = Vec::new();
        let mut written_members = Vec::new();
        let mut normalized = PredicateShapes::default();
        let mut pending_annotations = self
            .typed
            .traits
            .results
            .as_mut()
            .and_then(|results| results.projections.predicate_annotations.take());
        // Each owner's declared requirements are one item for trait work.
        let budgets = self.start_item_trait_budgets();
        for owner in owners {
            self.next_item_trait_budget(budgets);
            if self
                .graph
                .metadata
                .as_ref()
                .is_some_and(|metadata| metadata.locate(owner).is_some())
            {
                // Formation of a published header belongs to its provider.
                // Concrete obligations still run at the consumer's use sites.
                continue;
            }
            applications.clear();
            written_bounds.clear();
            written_members.clear();
            applications.extend(self.proof_predicates(owner).iter().filter_map(
                |&(site, predicate)| match predicate {
                    Predicate::Trait(goal) => Some((site, goal)),
                    _ => None,
                },
            ));
            if let Some(supers) = self.typed.traits.supertraits.get(&owner) {
                applications.extend_from_slice(supers);
            }
            while let Some((_, member)) =
                bounded_members.next_if(|&(bound_owner, _)| bound_owner == owner)
            {
                written_bounds
                    .extend_from_slice(self.typed.traits.results()?.written_contract(member));
                if self.inspect_traits {
                    written_members.push((member, written_bounds.len()));
                }
            }
            applications.extend(written_bounds.iter().filter_map(|&(site, predicate)| {
                match predicate {
                    Predicate::Trait(goal) => Some((site, goal)),
                    _ => None,
                }
            }));
            if !self.graph.feature_bounds.is_empty() {
                self.validate_bound_features(owner, &written_bounds)?;
            }
            let predicate_annotations = pending_annotations
                .as_mut()
                .and_then(|annotations| annotations.remove(&owner));
            quantified_inputs.clear();
            if self.for_lowir && self.typed.contracts.quantifiers.get().is_some() {
                self.quantified_formation_inputs(owner, &written_bounds, &mut quantified_inputs);
            }
            equalities.clear();
            equalities.extend(
                self.owner_predicates(owner)
                    .iter()
                    .chain(&written_bounds)
                    .copied()
                    .filter(|&(_, p)| matches!(p, Predicate::ProjectionEq(..))),
            );
            if applications.is_empty()
                && equalities.is_empty()
                && quantified_inputs.is_empty()
                && predicate_annotations.is_none()
            {
                continue;
            }
            let (source, signature) = self.trait_bound_context(owner)?;
            let checkpoint = ((!self.bound_signature_equations(owner).is_empty()
                || !self.caller_signature_equations(owner).is_empty()
                || self.captured_result_proof(owner).is_some()
                || self.has_conditional_receiver(owner))
                && written_bounds.is_empty()
                && predicate_annotations.is_none())
            .then(|| {
                (
                    self.typed.types.checkpoint(),
                    self.type_publication_revision(),
                )
            });
            assumptions.clear();
            let retain =
                self.listing.semantics && !self.typed.traits.elaborated.contains_key(&owner);
            assumptions.extend_owner(self, owner, source, retain.then_some(&mut trace))?;
            assumptions.check_equation_conflicts(self, source)?;
            let publishes = retain && !trace.derived.is_empty();
            if publishes {
                if self.typed.contracts.signatures.contains_key(&owner)
                    && !trace.quantified_parents.is_empty()
                {
                    self.typed
                        .traits
                        .inherited_callable_quantifiers
                        .get_or_insert_with(Box::default)
                        .insert(owner, trace.quantified_parents.as_slice().into());
                }
                self.typed
                    .traits
                    .elaborated
                    .insert(owner, std::mem::take(&mut trace.derived));
            }
            if written_members.is_empty() {
                if !written_bounds.is_empty() {
                    assumptions.extend_predicates(self, source, &written_bounds)?;
                }
            } else {
                let mut start = 0;
                for &(member, end) in &written_members {
                    let bounds = &written_bounds[start..end];
                    if self.typed.traits.elaborated.contains_key(&member) {
                        assumptions.extend_predicates(self, source, bounds)?;
                    } else {
                        assumptions.extend_member(self, member, source, bounds, &mut trace)?;
                    }
                    start = end;
                }
            }
            shapes.check(self, &applications, &assumptions, (&mut solver, &mut terms))?;
            if let Some(signature) = signature {
                let Shape::Function { binders, .. } = self.typed.types.get(signature) else {
                    unreachable!();
                };
                proof.start(binders, 0, &[]);
                proof.signature(&self.typed, signature, owner, source);
            } else {
                let arity = self
                    .typed
                    .contracts
                    .arities
                    .get(&owner)
                    .copied()
                    .unwrap_or(0);
                proof.start(arity, 0, &[]);
                if self.graph.def(owner).kind == Kind::SelfType
                    && matches!(self.item(source).kind, ItemKind::Impl { .. })
                {
                    if let Some(&inputs) = self.typed.associated.header_inputs.get(&owner) {
                        proof.assume_input_formation(&self.typed, inputs, source);
                    }
                    if let Some(subject) = self.typed.definitions[owner.index()] {
                        proof.well_formed(&self.typed, subject, true, source);
                    }
                }
                if self.typed.contracts.nominals.contains_key(&owner)
                    && let Some(subject) = self.typed.definitions[owner.index()]
                {
                    proof.well_formed(&self.typed, subject, true, source);
                }
            }
            for &(site, predicate) in &assumptions.implied {
                proof.predicate(&self.typed, predicate, true, site);
            }
            if !quantified_inputs.is_empty()
                || applications
                    .iter()
                    .any(|&(_, goal)| self.typed.types.has_regions(goal.subject))
            {
                for &(site, goal) in &applications {
                    proof.well_formed(&self.typed, goal.subject, false, site);
                }
                for &(site, input) in &quantified_inputs {
                    proof.well_formed_under_binders(&self.typed, input, 1, site);
                }
                proof.check(self.graph, source)?;
            }
            for &(site, goal) in &applications {
                self.validate_trait_arguments(
                    (source, site),
                    goal,
                    &assumptions,
                    (&mut proof, &mut solver, &mut terms),
                    &mut argument_requirements,
                    &mut nominals,
                )?;
            }
            self.form_result_equalities(
                &equalities,
                &mut nominals,
                &assumptions,
                (&mut proof, &mut solver, &mut terms),
            )?;
            proof.prove_capabilities(&self.typed, self.graph, source, [])?;
            let outlives = proof.check_outlives(self.graph, source, ARGUMENT_LIFETIME);
            if outlives.is_err()
                && projected_outlives.add_premises(self, source, &assumptions, &mut proof)?
            {
                proof.check_outlives(self.graph, source, ARGUMENT_LIFETIME)?;
            } else {
                outlives?;
            }
            if let Some(annotations) = predicate_annotations
                && normalized.form(self, source, &assumptions, &mut solver, &annotations)?
            {
                for index in 0..self.owner_predicates(owner).len() {
                    let (_, predicate) = self.owner_predicates(owner)[index];
                    normalized.retain(self, owner, index, predicate);
                }
            }
            if let Some((checkpoint, revision)) = checkpoint
                && !publishes
                && revision == self.type_publication_revision()
                && checkpoint.has_new_shapes(&self.typed.types)
            {
                // The signature already owns the folded equation's retained
                // types. Elaboration may instantiate further result types
                // while checking this owner without publishing those types.
                assumptions.clear();
                proof.forget_type_summaries();
                solver.start_body();
                self.typed.types.rewind(checkpoint);
            }
        }
        self.finish_item_trait_budgets(budgets);
        Ok(())
    }

    // In `type Y: C<Z = &'a Self::W>`, the equality promises the type
    // of Z. Forming the reference still requires `Self::W: 'a`, even
    // when the trait has no implementation.
    fn form_result_equalities(
        &mut self,
        bounds: &[(Site, Predicate)],
        nominals: &mut super::generics::NominalApplications,
        assumptions: &Assumptions,
        (proof, solver, terms): (&mut regions::Proof, &mut TraitProof, &mut Terms),
    ) -> Result<()> {
        for &(site, predicate) in bounds {
            let Predicate::ProjectionEq(left, mut right) = predicate else {
                continue;
            };
            if self.typed.types.contains_projection(right) {
                assumptions.normalize_equations(self, site, std::slice::from_mut(&mut right), 0)?;
            }
            nominals.start([right]);
            self.require_header_nominals(site, nominals, assumptions, (proof, solver, terms))?;
            if !self.typed.types.has_regions(right) {
                continue;
            }
            if let Shape::Projection(_, subject, ..) = self.typed.types.get(left)
                && let Shape::Projection(member, ..) = self.typed.types.get(subject)
                && let Some(family) = self.family(member)
            {
                // A family's local lifetimes and where clause apply only here.
                let mut local = regions::Proof::default();
                local.start(family.regions, 0, &[]);
                for &(site, premise) in assumptions.implied.iter().chain(&family.predicates) {
                    local.predicate(&self.typed, premise, true, site);
                }
                local.well_formed(&self.typed, right, false, site);
                local.check_outlives(self.graph, site, ARGUMENT_LIFETIME)?;
            } else {
                proof.well_formed(&self.typed, right, false, site);
            }
        }
        Ok(())
    }

    fn trait_bound_context(&self, owner: DefId) -> Result<(Site, Option<TypeId>)> {
        let source = self
            .graph
            .def(owner)
            .site
            .or_else(|| self.graph.operator_trait(owner).map(|header| header.source))
            .or_else(|| {
                self.graph.iteration_trait(owner)?;
                Some(self.graph.iteration.as_ref()?.1)
            })
            .or_else(|| {
                let header = self.graph.comparison.as_ref()?;
                header.trait_kind(owner).map(|_| header.source)
            })
            .ok_or(Missing("iteration entry"))?;
        let signature = self.typed.definitions[owner.index()].and_then(|ty| {
            if let Shape::Item(_, signature, ..) = self.typed.types.get(ty) {
                Some(signature)
            } else {
                None
            }
        });
        Ok((source, signature))
    }

    fn trait_application_owners(&self) -> (Vec<DefId>, Vec<(DefId, DefId)>) {
        let mut owners: Vec<_> = self
            .typed
            .associated
            .predicates
            .keys()
            .chain(self.typed.contracts.signatures.keys())
            .chain(self.typed.contracts.nominals.keys())
            .chain(self.typed.traits.supertraits.keys())
            .copied()
            .collect();
        let mut bounded_members: Vec<_> = self
            .typed
            .traits
            .results
            .iter()
            .flat_map(|results| results.bounded_members(&self.typed.types))
            .filter(|(owner, _)| {
                self.graph
                    .metadata
                    .as_ref()
                    .is_none_or(|metadata| metadata.locate(*owner).is_none())
            })
            .collect();
        bounded_members.sort_unstable();
        owners.extend(bounded_members.iter().map(|&(owner, _)| owner));
        owners.sort_unstable();
        owners.dedup();
        (owners, bounded_members)
    }

    fn quantified_formation_inputs(
        &self,
        owner: DefId,
        member_bounds: &[(Site, Predicate)],
        inputs: &mut Vec<(Site, TypeId)>,
    ) {
        let types = &self.typed.types;
        for &(site, predicate) in self.owner_predicates(owner).iter().chain(member_bounds) {
            let Predicate::ForAll(id) = predicate else {
                continue;
            };
            match self.typed.quantified(id).predicate {
                Predicate::Trait(goal) => {
                    let arguments =
                        types
                            .arguments
                            .get(goal.arguments)
                            .iter()
                            .filter_map(|&argument| match argument {
                                Argument::Type(ty) => ty.concrete(),
                                Argument::Const(_) => None,
                            });
                    inputs.extend(
                        std::iter::once(goal.subject)
                            .chain(arguments)
                            .filter(|&input| types.has_regions(input))
                            .map(|input| (site, input)),
                    );
                }
                Predicate::ProjectionEq(_, right) if types.has_regions(right) => {
                    inputs.push((site, right));
                }
                _ => {}
            }
        }
    }

    pub(in crate::names::types::declarations) fn form_impl_projection_predicates(
        &mut self,
        owner: DefId,
        application: Application,
        predicates: &[(Site, Predicate)],
    ) -> Result<()> {
        let Some(annotations) = self.typed.traits.results.as_ref().and_then(|results| {
            results
                .projections
                .predicate_annotations
                .as_ref()?
                .get(&owner)
        }) else {
            return Ok(());
        };
        let types = &self.typed.types;
        let inherited_self = annotations.iter().all(|&(_, ty)| {
            matches!(types.get(ty), Shape::Projection(member, subject, ..)
                if subject == application.subject && types.declaring_trait(member) != application.definition)
        });
        let dependent_result = annotations.iter().any(|&(_, ty)| {
            matches!(types.get(ty), Shape::Projection(member, subject, ..)
                if types.declaring_trait(member) != application.definition
                    && matches!(types.get(subject), Shape::Projection(member, ..)
                        if self.has_written_result_bounds(member)))
        });
        if !inherited_self && !dependent_result {
            return Ok(());
        }
        // Normalize inherited Self items and dependent result contracts
        // while the complete written predicates are private to this header.
        let annotations = self
            .typed
            .traits
            .results_mut()?
            .projections
            .predicate_annotations
            .as_mut()
            .ok_or(Missing("predicate annotations"))?
            .remove(&owner)
            .ok_or(Missing("predicate annotation"))?;
        let source = self.graph.def(owner).source_site()?;
        let mut work = self
            .header_readiness
            .as_mut()
            .ok_or(Missing("header readiness state"))?
            .predicate_shapes
            .take()
            .unwrap_or_default();
        work.assumptions.clear();
        work.solver.start_body();
        let checkpoint = self.typed.types.checkpoint();
        let revision = self.type_publication_revision();
        work.assumptions
            .extend_predicates(self, source, predicates)?;
        if work.shapes.form(
            self,
            source,
            &work.assumptions,
            &mut work.solver,
            &annotations,
        )? {
            for (index, &(_, predicate)) in predicates.iter().enumerate() {
                work.shapes.retain(self, owner, index, predicate);
            }
        } else {
            if revision == self.type_publication_revision() {
                work.assumptions.clear();
                work.solver.start_body();
                self.typed.types.rewind(checkpoint);
            }
            self.typed
                .traits
                .results_mut()?
                .projections
                .predicate_annotations
                .as_mut()
                .ok_or(Missing("predicate annotations"))?
                .insert(owner, annotations);
        }
        self.header_readiness
            .as_mut()
            .ok_or(Missing("header readiness state"))?
            .predicate_shapes = Some(work);
        Ok(())
    }

    /// A trait argument's requirement in a trait implementation's method can
    /// name `<Self as Trait>::Member` where the method's own clauses spell
    /// the member's selected type.
    fn prove_own_member_requirement(
        checker: &mut Checker<'_>,
        (owner, assumptions): (Site, &Assumptions),
        requirement: Predicate,
        (proof, solver, terms): (&mut regions::Proof, &mut TraitProof, &mut Terms),
    ) -> Result<bool> {
        let Some(implementation) = assumptions
            .feature_owner
            .and_then(|method| checker.typed.associated.trait_impl_method_owner(method))
            .and_then(|def| {
                checker
                    .typed
                    .traits
                    .implementations
                    .iter()
                    .find(|implementation| implementation.owner == def)
                    .copied()
            })
        else {
            return Ok(false);
        };
        let Some(spelled) =
            checker.own_member_spelling(implementation, (owner, Some(assumptions)), requirement)?
        else {
            return Ok(false);
        };
        solver.prove_type_requirement(checker, owner, terms, assumptions, spelled, proof)
    }

    // A bound is evidence about its subject. It does not discharge the
    // obligations of a nested nominal used to write that subject or its inputs.
    pub(super) fn require_header_nominals(
        &mut self,
        site: Site,
        applications: &mut super::generics::NominalApplications,
        assumptions: &Assumptions,
        (proof, solver, terms): (&mut regions::Proof, &mut TraitProof, &mut Terms),
    ) -> Result<()> {
        if !self.generics.has_nominal_requirements() {
            return Ok(());
        }
        let mut substitutions = regions::substitute::Substituter::default();
        while let Some((ty, depth)) = applications.next(&self.typed.types) {
            for bound in self.nominal_requirements(site, ty, false)? {
                let Some(requirement) = super::generics::storage_requirement(
                    &mut self.typed,
                    &mut substitutions,
                    bound,
                    depth,
                ) else {
                    continue;
                };
                if let Predicate::Capability(..) = requirement {
                    proof.predicate(&self.typed, requirement, false, site);
                } else if !solver.prove_type_requirement(
                    self,
                    site,
                    terms,
                    assumptions,
                    requirement,
                    proof,
                )? {
                    return Err(self.error(
                        site,
                        "nominal type argument must implement its declared trait",
                    ));
                }
            }
        }
        Ok(())
    }

    fn validate_trait_arguments(
        &mut self,
        (owner, site): (Site, Site),
        goal: Application,
        assumptions: &Assumptions,
        (proof, solver, terms): (&mut regions::Proof, &mut TraitProof, &mut Terms),
        argument_requirements: &mut HashMap<DefId, Vec<Predicate>>,
        applications: &mut super::generics::NominalApplications,
    ) -> Result<()> {
        let types = &self.typed.types;
        applications.start(
            std::iter::once(goal.subject).chain(
                types
                    .arguments
                    .get(goal.arguments)
                    .iter()
                    .filter_map(|&arg| match arg {
                        Argument::Type(ty) => ty.concrete(),
                        Argument::Const(_) => None,
                    }),
            ),
        );
        self.require_header_nominals(site, applications, assumptions, (proof, solver, terms))?;
        let types = &self.typed.types;
        // A trait bound may assume its subject implements the trait, but its
        // storage must still be well formed, even for an unused declaration.
        if !types.well_formed(goal.subject)
            && !self
                .typed
                .storage_formation([(goal.subject, false)], |needed| {
                    assumptions.implied.iter().any(|&(_, predicate)| {
                        matches!(predicate, Predicate::Capability(ty, cap, _)
                        if ty == needed && cap.implies(regions::Capability::Sized))
                    })
                })
        {
            return Err(self.error(site, "trait subject must be well-formed"));
        }
        let Some(schema) = self.typed.traits.schemas.get(&goal.definition).copied() else {
            for &argument in types.arguments.get(goal.arguments) {
                let Argument::Type(signature) = argument else {
                    unreachable!()
                };
                let signature = signature.resolved_type()?;
                if !types.well_formed(signature) {
                    return Err(self.error(site, "call trait signature must be well-formed"));
                }
                if let Shape::Function {
                    binders, result, ..
                } = types.get(signature)
                    && binders != 0
                {
                    // A higher-ranked call takes one tuple of inputs, opened
                    // at instantiation. Its output is a separate obligation.
                    proof.well_formed_under_binders(&self.typed, result, 1, site);
                } else {
                    proof.well_formed(&self.typed, signature, false, site);
                }
            }
            return Ok(());
        };
        let arguments = types.arguments.get(goal.arguments);
        let failure = "trait argument does not satisfy its declaration requirements";
        for (parameter, actual) in self.generics.parameters[self.generics.range(goal.definition)]
            .iter()
            .zip(arguments)
        {
            if let Argument::Type(term) = *actual {
                let argument = term.resolved_type()?;
                if !types.well_formed(argument) {
                    return Err(self.error(site, "trait argument must be well-formed"));
                }
                proof.well_formed(&self.typed, argument, false, site);
                if parameter.sized && !types.sized(argument) {
                    proof.predicate(
                        &self.typed,
                        Predicate::Capability(
                            argument,
                            regions::Capability::Sized,
                            regions::CapabilityCause::TraitArgument,
                        ),
                        false,
                        site,
                    );
                }
            }
        }
        let predicates = self.owner_predicates(goal.definition);
        if predicates.is_empty() {
            return Ok(());
        }
        // Classification is a property of the completed trait declaration.
        // Substitution and proof still use each application's own environment.
        let requirements = argument_requirements
            .entry(goal.definition)
            .or_insert_with(|| self.trait_argument_requirements(goal.definition, predicates));
        if requirements.is_empty() {
            return Ok(());
        }
        let arguments = arguments.to_vec();
        let lifetimes = types.region_lists.get(goal.lifetimes).to_vec();
        // A result bound is formed under its own family's clauses. Do not
        // add those assumptions to the shared trait or a sibling member.
        let mut local;
        let assumptions = if let Shape::Projection(member, ..) = types.get(goal.subject)
            && let Some(family) = self.family(member)
            && assumptions.feature_owner == Some(family.parent)
            && !family.predicates.is_empty()
            && self.typed.definition_type(member)? == goal.subject
        {
            let parent = family.parent;
            let clauses = family.predicates.clone();
            let written = self
                .typed
                .traits
                .results()?
                .written_contract(member)
                .to_vec();
            local = Assumptions::default();
            local.extend(self, parent, owner)?;
            local.extend_predicates(self, site, &clauses)?;
            local.extend_predicates(self, site, &written)?;
            &local
        } else {
            assumptions
        };
        let mut env = TypeEnvironment::new(
            self,
            site,
            (schema.self_def, goal.subject),
            goal.definition,
            &lifetimes,
            &arguments,
        );
        for &requirement in requirements.iter() {
            let requirement = env.predicate(requirement)?;
            let requirement = solver.normalize_declaration_predicate(
                env.checker,
                site,
                assumptions,
                requirement,
                proof,
            )?;
            if env.checker.inspect_generics
                && let Predicate::ForAll(id) = requirement
                && let clause = env.checker.typed.quantified(id)
                && matches!(clause.predicate, Predicate::ProjectionEq(..))
                && env.checker.typed.types.contains_projection(goal.subject)
            {
                if !solver.prove_quantified_argument_equality(
                    env.checker,
                    owner,
                    assumptions,
                    clause,
                    proof,
                )? {
                    return Err(env.checker.error(site, failure));
                }
            } else if matches!(requirement, Predicate::Trait(_) | Predicate::ForAll(_)) {
                if !solver.prove_type_requirement(
                    env.checker,
                    owner,
                    terms,
                    assumptions,
                    requirement,
                    proof,
                )? && !Self::prove_own_member_requirement(
                    env.checker,
                    (owner, assumptions),
                    requirement,
                    (proof, solver, terms),
                )? {
                    return Err(env.checker.error(site, failure));
                }
            } else if let Predicate::Capability(ty, capability, _) = requirement {
                if !capability.holds(&env.checker.typed.types, ty) {
                    proof.predicate(
                        &env.checker.typed,
                        Predicate::Capability(
                            ty,
                            capability,
                            regions::CapabilityCause::TraitArgument,
                        ),
                        false,
                        site,
                    );
                }
            } else if let Predicate::ProjectionEq(left, right) = requirement {
                if !solver.prove_projection_equality(
                    env.checker,
                    owner,
                    assumptions,
                    (left, right),
                    proof,
                )? {
                    return Err(env.checker.error(site, failure));
                }
            } else {
                proof.predicate(&env.checker.typed, requirement, false, site);
            }
        }
        Ok(())
    }

    fn trait_argument_requirements(
        &self,
        definition: DefId,
        predicates: &[(Site, Predicate)],
    ) -> Vec<Predicate> {
        let identity = self.typed.traits.identities[&definition];
        let types = &self.typed.types;
        predicates
            .iter()
            .filter_map(|&(site, predicate)| {
                if results::result_contract_member(
                    types,
                    self.typed.contracts.quantifiers.get(),
                    identity,
                    predicate,
                )
                .is_some()
                {
                    return None;
                }
                if !self.indirect_self_bound(site) {
                    let self_bound = match predicate {
                        Predicate::Trait(required) => required.subject == identity.subject,
                        Predicate::ForAll(id) => match self.typed.quantified(id).predicate {
                            Predicate::Trait(required) => required.subject == identity.subject,
                            Predicate::Type(ty, _) | Predicate::Capability(ty, ..) => {
                                ty == identity.subject
                            }
                            _ => false,
                        },
                        Predicate::Type(ty, _) | Predicate::Capability(ty, ..) => {
                            ty == identity.subject
                        }
                        Predicate::ProjectionEq(left, _) => matches!(types.get(left),
                        Shape::Projection(_, base, ..) if base == identity.subject),
                        _ => false,
                    };
                    if self_bound {
                        return None;
                    }
                }
                Some(predicate)
            })
            .collect()
    }
}

#[derive(Default)]
pub(in crate::names::types::declarations) struct HeaderPredicateShapes {
    assumptions: Assumptions,
    solver: TraitProof,
    shapes: PredicateShapes,
}

#[derive(Default)]
struct PredicateShapes {
    graph: PredicateTypeGraph,
    slots: HashMap<TypeId, usize>,
    roots: Vec<TypeId>,
    arguments: Vec<Argument>,
}

impl PredicateShapes {
    fn form(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        assumptions: &Assumptions,
        solver: &mut TraitProof,
        annotations: &[(Site, TypeId)],
    ) -> Result<bool> {
        self.slots.clear();
        self.roots.clear();
        for &(_, ty) in annotations {
            if let std::collections::hash_map::Entry::Vacant(slot) = self.slots.entry(ty) {
                slot.insert(self.roots.len());
                self.roots.push(ty);
            }
        }
        let checkpoint = checker.typed.types.checkpoint();
        let revision = checker.type_publication_revision();
        solver.normalize_formed_predicate_types(
            checker,
            source,
            assumptions,
            &mut self.roots,
            &mut self.graph,
        )?;
        if self.slots.iter().all(|(&ty, &slot)| ty == self.roots[slot]) {
            if revision == checker.type_publication_revision() {
                checker.typed.types.rewind(checkpoint);
                solver.start_body();
            }
            return Ok(false);
        }
        if checker.inspect_traits {
            for &(site, ty) in annotations {
                let result = self.roots[self.slots[&ty]];
                if ty != result {
                    let typed = &mut checker.typed;
                    let original = typed
                        .normalized_node(site)
                        .map_or(ty, |(original, _)| original);
                    typed.retain_normalized_node(site, original, result);
                }
            }
        }
        Ok(true)
    }

    fn retain(
        &mut self,
        checker: &mut Checker<'_>,
        owner: DefId,
        index: usize,
        predicate: Predicate,
    ) {
        let revised = self.predicate(&mut checker.typed.types, predicate);
        if revised != predicate {
            checker
                .typed
                .traits
                .normalized_predicates
                .get_or_insert_with(Box::default)
                .insert((owner, index), revised);
        }
    }

    fn predicate(&mut self, types: &mut Types, predicate: Predicate) -> Predicate {
        let replace = |ty| self.slots.get(&ty).map_or(ty, |&slot| self.roots[slot]);
        match predicate {
            Predicate::Capability(ty, capability, cause) => {
                Predicate::Capability(replace(ty), capability, cause)
            }
            Predicate::Type(ty, lifetime) => Predicate::Type(replace(ty), lifetime),
            Predicate::ProjectionEq(left, right) => Predicate::ProjectionEq(left, replace(right)),
            Predicate::Trait(goal) => {
                self.arguments.clear();
                let mut changed = false;
                for &argument in types.arguments.get(goal.arguments) {
                    let revised = match argument {
                        Argument::Type(ty) => {
                            ty.concrete().map_or(argument, |id| replace(id).into())
                        }
                        Argument::Const(_) => argument,
                    };
                    changed |= revised != argument;
                    self.arguments.push(revised);
                }
                let arguments = if changed {
                    types.arguments.intern(&self.arguments)
                } else {
                    goal.arguments
                };
                Predicate::Trait(Application {
                    subject: replace(goal.subject),
                    arguments,
                    ..goal
                })
            }
            _ => predicate,
        }
    }
}

#[derive(Default)]
struct AssumptionShapes {
    shapes: HashMap<Application, (Site, Application)>,
    rewrite: regions::substitute::Substituter,
    arguments: Vec<Argument>,
}

impl AssumptionShapes {
    fn check(
        &mut self,
        checker: &mut Checker<'_>,
        goals: &[(Site, Application)],
        assumptions: &Assumptions,
        (solver, terms): (&mut TraitProof, &mut Terms),
    ) -> Result<()> {
        if goals.len() < 2 && assumptions.quantified.is_none() {
            return Ok(());
        }
        self.shapes.clear();
        self.rewrite.reset();
        let checkpoint = checker.typed.types.checkpoint();
        let mut ambiguous = None;
        for &(site, original) in goals {
            let ordinary_overlap = goals.len() >= 2 && original.has_regions(&checker.typed.types);
            let quantified_overlap = assumptions
                .quantified
                .as_ref()
                .is_some_and(|premises| premises.has_trait(original.definition));
            if !ordinary_overlap && !quantified_overlap {
                continue;
            }
            solver.start_application_normalization();
            let goal = solver.normalize_application(checker, site, assumptions, original)?;
            if quantified_overlap {
                let query = Goal::from_application(&checker.typed.types, goal);
                if solver.competing_quantified_assumption(
                    checker,
                    site,
                    terms,
                    assumptions,
                    &query,
                    Some(goal),
                )? {
                    ambiguous = Some(site);
                    break;
                }
            }
            if !ordinary_overlap {
                continue;
            }
            let types = &mut checker.typed.types;
            let erase = |region, nesting| match region {
                Region::Bound { depth, .. } if depth < nesting => region,
                _ => Region::Erased,
            };
            let subject = self.rewrite.rewrite(types, goal.subject, 0, &erase);
            self.arguments.clear();
            for index in 0..types.arguments.get(goal.arguments).len() {
                let argument = types.arguments.get(goal.arguments)[index];
                self.arguments.push(match argument {
                    Argument::Type(ty) => self
                        .rewrite
                        .rewrite(types, ty.resolved_type()?, 0, &erase)
                        .into(),
                    argument @ Argument::Const(_) => argument,
                });
            }
            let key = Application {
                subject,
                lifetimes: List::EMPTY,
                arguments: types.arguments.intern(&self.arguments),
                ..goal
            };
            let (first, previous) = *self.shapes.entry(key).or_insert((site, original));
            if previous != original {
                ambiguous = Some(first);
                break;
            }
        }
        checker.typed.types.rewind(checkpoint);
        if let Some(site) = ambiguous {
            return Err(checker.error(site, "ambiguous trait assumptions in declaration"));
        }
        Ok(())
    }
}

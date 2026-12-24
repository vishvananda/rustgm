use crate::fasthash::HashSet;

use super::{
    Argument, Checker, DefId, HashMap, List, NonZeroU32, Predicate, Region, Result, Shape, Site,
    Terms, TypeId, TypedCrate, Types, regions,
};
use crate::names::types::aggregates::Aggregates;

impl Checker<'_> {
    pub(in crate::names::types) fn check_alias_storage_arguments(&mut self) -> Result<()> {
        use super::super::traits::Assumptions;
        use regions::{Capability, CapabilityCause};
        let aliases = std::mem::take(&mut self.generics.aliases_with_bounds);
        if !self.typed.types.scoped_storage_requirements {
            return Ok(());
        }
        let mut applications = NominalApplications::default();
        let mut proof = regions::Proof::default();
        let mut assumptions = Assumptions::default();
        let mut predicates = Vec::new();
        for owner in aliases {
            let source = self.graph.def(owner).source_site()?;
            let ty = self.typed.definition_type(owner)?;
            let types = &self.typed.types;
            let mut started = false;
            applications.start([ty]);
            while let Some((ty, _)) = applications.next(types) {
                let Shape::Aggregate(def, _, _, args) = types.get(ty) else {
                    unreachable!()
                };
                for (slot, arg) in self.generics.range(def).zip(types.arguments.get(args)) {
                    if self.generics.parameters[slot].sized
                        && let Argument::Type(ty) = *arg
                        && let Some(ty) = ty.concrete()
                        && !types.sized(ty)
                    {
                        if !started {
                            started = true;
                            proof.start(
                                self.typed
                                    .contracts
                                    .arities
                                    .get(&owner)
                                    .copied()
                                    .unwrap_or(0),
                                0,
                                &[],
                            );
                        }
                        proof.predicate(
                            &self.typed,
                            Predicate::Capability(
                                ty,
                                Capability::Sized,
                                CapabilityCause::NominalArgument,
                            ),
                            false,
                            source,
                        );
                    }
                }
            }
            if started {
                assumptions.clear();
                predicates.clear();
                if let Some(bounds) = self
                    .typed
                    .associated
                    .alias_predicates
                    .as_ref()
                    .and_then(|aliases| aliases.get(&owner))
                {
                    predicates.extend_from_slice(bounds);
                }
                assumptions.extend_predicates(self, source, &predicates)?;
                for &(site, premise) in &assumptions.implied {
                    if matches!(premise, Predicate::Capability(..)) {
                        proof.predicate(&self.typed, premise, true, site);
                    }
                }
                proof.prove_capabilities(&self.typed, self.graph, source, [])?;
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn check_static_field_bounds(&mut self) -> Result<()> {
        if !self.typed.types.has_generic_aggregates() {
            return Ok(());
        }
        let bounded: HashSet<_> = self
            .typed
            .contracts
            .nominals
            .iter()
            .filter_map(|(&def, nominal)| {
                nominal
                    .declared
                    .iter()
                    .any(|&(_, bound)| matches!(bound, Predicate::Type(..)))
                    .then_some(def)
            })
            .collect();
        let mut proof = regions::Proof::default();
        let mut assumptions = super::super::traits::Assumptions::default();
        let mut projection_demands = Vec::new();
        let mut pending = Vec::new();
        let mut seen = HashSet::default();
        let mut work = regions::LIMIT.saturating_mul(16);
        for index in 0..self.typed.aggregates.nominals.len() {
            let nominal = &self.typed.aggregates.nominals[index];
            let Shape::Aggregate(def, _, arguments, generic) = self.typed.types.get(nominal.ty)
            else {
                unreachable!();
            };
            // The crate that declares an imported nominal proved its fields.
            if generic == List::EMPTY && bounded.is_empty() || self.graph.def(def).site.is_none() {
                continue;
            }
            let source = nominal.source;
            let fields = self.typed.aggregates.variants(u32::try_from(index)?);
            pending.extend(fields.iter().flat_map(|v| {
                self.typed
                    .aggregates
                    .fields(v)
                    .iter()
                    .map(|f| (f.ty, v.source, 0))
            }));
            if pending.is_empty() {
                continue;
            }
            let binders = u32::try_from(self.typed.types.region_lists.get(arguments).len())?;
            proof.start(binders, 0, &[]);
            if let Some(contract) = self.typed.contracts.nominals.get(&def) {
                for &(site, bound) in &contract.declared {
                    if matches!(bound, Predicate::Type(..) | Predicate::Region(..)) {
                        proof.predicate(&self.typed, bound, true, site);
                    }
                }
                for &(longer, shorter) in &contract.bounds {
                    if shorter != Region::Static {
                        proof.predicate(
                            &self.typed,
                            Predicate::Region(longer, shorter),
                            true,
                            source,
                        );
                    }
                }
                for &(index, shorter) in &contract.parameter_bounds {
                    if let Some(Argument::Type(ty)) =
                        self.typed.types.arguments.get(generic).get(index as usize)
                        && let Some(ty) = ty.concrete()
                    {
                        proof.predicate(&self.typed, Predicate::Type(ty, shorter), true, source);
                    }
                }
            }
            seen.clear();
            while let Some((ty, site, depth)) = pending.pop() {
                work = work
                    .checked_sub(1)
                    .ok_or_else(|| self.error(site, "region contract work budget exhausted"))?;
                if !seen.insert((ty, depth)) {
                    continue;
                }
                self.static_field_type(&bounded, &mut proof, &mut pending, (ty, site, depth))?;
            }
            proof.collect_projection_demands(&mut projection_demands);
            // A trait bound implies the outlives bounds of the trait's
            // supertraits, such as `T: 'static` from `T: Flags` where
            // `Flags: 'static`, which a field's own bounds may require.
            let supertrait_outlives = proof.requirement_count() > 0
                && self.generics.nominals_with_trait_bounds.contains_key(&def);
            if supertrait_outlives || !projection_demands.is_empty() {
                assumptions.clear();
                assumptions.extend(self, def, source)?;
                if !projection_demands.is_empty() {
                    assumptions.extend_storage_projection_contracts(
                        self,
                        source,
                        projection_demands.iter().copied(),
                    )?;
                }
                for &premise in &assumptions.derived {
                    if matches!(premise, Predicate::Type(..) | Predicate::Region(..)) {
                        proof.predicate(&self.typed, premise, true, source);
                    }
                }
                let equations = projection_demands.drain(..).filter_map(|ty| {
                    assumptions
                        .equation_result(&self.typed.types, ty)
                        .map(|value| (ty, value))
                });
                proof.prove_static_equations(&self.typed, self.graph, source, equations)?;
            }
            proof.check(self.graph, source)?;
        }
        Ok(())
    }

    fn static_field_type(
        &mut self,
        bounded: &HashSet<DefId>,
        proof: &mut regions::Proof,
        pending: &mut Vec<(TypeId, Site, u32)>,
        (ty, site, depth): (TypeId, Site, u32),
    ) -> Result<()> {
        let types = &self.typed.types;
        if !types.has_regions(ty) && !types.has_parameters(ty) {
            return Ok(());
        }
        match types.get(ty) {
            Shape::Reference(_, region, child) => {
                if region == Region::Static && types.has_parameters(child) {
                    proof.require_static_type(
                        &self.typed,
                        self.graph,
                        site,
                        (child, depth),
                        false,
                    )?;
                }
                pending.push((child, site, depth));
            }
            Shape::Aggregate(def, _, lifetimes, arguments) => {
                for &argument in types.arguments.get(arguments) {
                    if let Argument::Type(ty) = argument {
                        pending.push((ty.resolved_type()?, site, depth));
                    }
                }
                if types.region_lists.get(lifetimes).contains(&Region::Static)
                    && self.typed.aggregates.has_applied_fields(ty)
                {
                    proof.require_static_type(&self.typed, self.graph, site, (ty, depth), true)?;
                }
                if bounded.contains(&def) {
                    for bound in self.nominal_requirements(site, ty, false)? {
                        if let Predicate::Type(ty, Region::Static) = bound {
                            proof.require_static_type(
                                &self.typed,
                                self.graph,
                                site,
                                (ty, depth),
                                false,
                            )?;
                        }
                    }
                }
            }
            Shape::Function {
                parameters, result, ..
            } => {
                pending.push((result, site, depth + 1));
                pending.extend(
                    types
                        .lists
                        .get(parameters)
                        .iter()
                        .map(|&ty| (ty, site, depth + 1)),
                );
            }
            Shape::Tuple(fields) => {
                pending.extend(types.lists.get(fields).iter().map(|&ty| (ty, site, depth)));
            }
            Shape::Array(child, _)
            | Shape::DependentArray(child, _)
            | Shape::Pattern(child, _)
            | Shape::Pointer(_, child)
            | Shape::Slice(child) => pending.push((child, site, depth)),
            _ => {}
        }
        Ok(())
    }
}

#[derive(Default)]
pub(in crate::names::types) struct NominalApplications {
    pending: Vec<(TypeId, u32)>,
    seen: HashSet<(TypeId, u32)>,
}

impl NominalApplications {
    pub(in crate::names::types) fn has_callable_projection(
        &mut self,
        types: &Types,
        root: TypeId,
    ) -> bool {
        if !types.has_regions(root) || !types.contains_projection(root) {
            return false;
        }
        self.start([root]);
        while let Some((projection, depth)) = self.next_projection(types) {
            if depth != 0 && types.has_regions(projection) {
                return true;
            }
        }
        false
    }

    pub(in crate::names::types) fn push_root(&mut self, ty: TypeId) {
        debug_assert!(self.pending.is_empty());
        self.pending.push((ty, 0));
    }

    pub(in crate::names::types) fn start(&mut self, types: impl IntoIterator<Item = TypeId>) {
        self.start_at_depth(types, 0);
    }

    pub(in crate::names::types) fn start_at_depth(
        &mut self,
        types: impl IntoIterator<Item = TypeId>,
        depth: u32,
    ) {
        self.start_scoped(types.into_iter().map(|ty| (ty, depth)));
    }

    pub(in crate::names::types) fn start_scoped(
        &mut self,
        types: impl IntoIterator<Item = (TypeId, u32)>,
    ) {
        self.pending.clear();
        self.seen.clear();
        self.pending.extend(types);
    }

    pub(in crate::names::types) fn next(&mut self, types: &Types) -> Option<(TypeId, u32)> {
        self.next_application(types, false, None)
    }

    pub(in crate::names::types) fn next_projection(
        &mut self,
        types: &Types,
    ) -> Option<(TypeId, u32)> {
        self.next_application(types, true, None)
    }

    pub(in crate::names::types) fn next_storage_projection(
        &mut self,
        typed: &TypedCrate,
    ) -> Option<(TypeId, u32)> {
        self.next_application(&typed.types, true, Some(&typed.aggregates))
    }

    fn next_application(
        &mut self,
        types: &Types,
        projections: bool,
        storage: Option<&Aggregates>,
    ) -> Option<(TypeId, u32)> {
        while let Some((ty, depth)) = self.pending.pop() {
            if !self.seen.insert((ty, depth)) {
                continue;
            }
            match types.get(ty) {
                Shape::Projection(_, subject, _, args) if projections => {
                    self.pending.push((subject, depth));
                    let (_, family_args) = types.arguments.family_arguments(args);
                    self.pending.extend(
                        types
                            .arguments
                            .get(args)
                            .iter()
                            .chain(types.arguments.get(family_args))
                            .filter_map(|arg| match *arg {
                                Argument::Type(ty) => Some((ty.canonical_type(), depth)),
                                Argument::Const(_) => None,
                            }),
                    );
                    return Some((ty, depth));
                }
                Shape::Aggregate(_, nominal, _, args) => {
                    self.pending
                        .extend(
                            types
                                .arguments
                                .get(args)
                                .iter()
                                .filter_map(|arg| match *arg {
                                    Argument::Type(ty) => Some((ty.canonical_type(), depth)),
                                    Argument::Const(_) => None,
                                }),
                        );
                    if !projections {
                        return Some((ty, depth));
                    }
                    if let Some(aggregates) = storage
                        && types.has_parameters(ty)
                        && aggregates.has_applied_fields(ty)
                    {
                        self.pending.extend(
                            aggregates
                                .application_fields(nominal)
                                .iter()
                                .filter_map(|&field| {
                                    aggregates
                                        .applied_field(ty, field)
                                        .resolved()
                                        .map(|ty| (ty, depth))
                                }),
                        );
                    }
                }
                Shape::Function {
                    parameters, result, ..
                } => {
                    self.pending.push((result, depth + 1));
                    self.pending.extend(
                        types
                            .lists
                            .get(parameters)
                            .iter()
                            .map(|&ty| (ty, depth + 1)),
                    );
                }
                Shape::Object(_, bounds) if types.scoped_storage_requirements => {
                    for &bound in types.object_bound_list(bounds) {
                        let Some(inputs) = bound.inputs() else {
                            continue;
                        };
                        let nesting = depth + u32::from(inputs.binders != 0);
                        self.pending
                            .extend(bound.result().map(|result| (result, nesting)));
                        self.pending.extend(
                            types.arguments.get(inputs.arguments).iter().filter_map(
                                |arg| match *arg {
                                    Argument::Type(ty) => Some((ty.canonical_type(), nesting)),
                                    Argument::Const(_) => None,
                                },
                            ),
                        );
                    }
                }
                Shape::Tuple(list) => {
                    self.pending
                        .extend(types.lists.get(list).iter().map(|&ty| (ty, depth)));
                }
                Shape::Reference(_, _, child)
                | Shape::Pointer(_, child)
                | Shape::Array(child, _)
                | Shape::DependentArray(child, _)
                | Shape::Pattern(child, _)
                | Shape::Slice(child) => self.pending.push((child, depth)),
                _ => {}
            }
        }
        None
    }
}

fn rebase_region(
    region: Region,
    nesting: u32,
    enclosing: u32,
    captured: &std::cell::Cell<bool>,
) -> Region {
    match region {
        Region::Bound { depth, index } if depth >= nesting + enclosing => Region::Bound {
            depth: depth - enclosing,
            index,
        },
        Region::Bound { depth, .. } if depth >= nesting => {
            captured.set(true);
            region
        }
        _ => region,
    }
}

pub(in crate::names::types::declarations) fn storage_requirement(
    typed: &mut TypedCrate,
    substitute: &mut regions::substitute::Substituter,
    predicate: Predicate,
    enclosing: u32,
) -> Option<Predicate> {
    if matches!(
        predicate,
        Predicate::Capability(_, regions::Capability::Copy | regions::Capability::Clone, _)
    ) {
        return Some(predicate);
    }
    rebase_nominal_requirement(typed, substitute, predicate, enclosing)
}

pub(super) fn rebase_nominal_requirement(
    typed: &mut TypedCrate,
    substitute: &mut regions::substitute::Substituter,
    predicate: Predicate,
    enclosing: u32,
) -> Option<Predicate> {
    let Predicate::ForAll(id) = predicate else {
        return rebase_callable_requirement(&mut typed.types, substitute, predicate, enclosing);
    };
    if enclosing == 0 {
        return Some(predicate);
    }
    // Keep the clause's own binder when removing intervening function
    // pointers. A lifetime captured from one of those pointers stays local.
    let mut clause = typed.quantified(id);
    let captured = std::cell::Cell::new(false);
    let checkpoint = typed.types.checkpoint();
    clause.predicate = regions::quantified::rewrite(
        &mut typed.types,
        substitute,
        clause.predicate,
        &|region, nesting| rebase_region(region, nesting + 1, enclosing, &captured),
    );
    if captured.get() {
        typed.types.rewind(checkpoint);
        return None;
    }
    Some(typed.intern_quantified(clause))
}

pub(in crate::names::types) fn rebase_callable_goal(
    types: &mut Types,
    substitute: &mut regions::substitute::Substituter,
    goal: super::super::traits::Application,
    enclosing: u32,
) -> Option<super::super::traits::Application> {
    if enclosing == 0 {
        return Some(goal);
    }
    let captured = std::cell::Cell::new(false);
    let rebase = |region, nesting| rebase_region(region, nesting, enclosing, &captured);
    let checkpoint = types.checkpoint();
    let goal = rewrite_goal_regions(types, substitute, goal, &rebase);
    if captured.get() {
        types.rewind(checkpoint);
        return None;
    }
    Some(goal)
}

pub(in crate::names::types) fn rewrite_goal_regions(
    types: &mut Types,
    substitute: &mut regions::substitute::Substituter,
    goal: super::super::traits::Application,
    rewrite: &impl Fn(Region, u32) -> Region,
) -> super::super::traits::Application {
    substitute.reset();
    substitute.application(types, goal, rewrite)
}

fn rebase_callable_equation(
    types: &mut Types,
    substitute: &mut regions::substitute::Substituter,
    (left, right): (TypeId, TypeId),
    enclosing: u32,
) -> Option<(TypeId, TypeId)> {
    let [left, right] = rebase_callable_types(types, substitute, [left, right], enclosing)?;
    Some((left, right))
}

pub(in crate::names::types) fn rebase_callable_types<const N: usize>(
    types: &mut Types,
    substitute: &mut regions::substitute::Substituter,
    mut roots: [TypeId; N],
    enclosing: u32,
) -> Option<[TypeId; N]> {
    if enclosing == 0 || !roots.iter().any(|&ty| types.has_regions(ty)) {
        return Some(roots);
    }
    let captured = std::cell::Cell::new(false);
    let rebase = |region, nesting| rebase_region(region, nesting, enclosing, &captured);
    let checkpoint = types.checkpoint();
    substitute.reset();
    for ty in &mut roots {
        *ty = substitute.rewrite(types, *ty, 0, &rebase);
    }
    if captured.get() {
        types.rewind(checkpoint);
        return None;
    }
    Some(roots)
}

pub(in crate::names::types) fn rebase_callable_requirement(
    types: &mut Types,
    substitute: &mut regions::substitute::Substituter,
    predicate: Predicate,
    enclosing: u32,
) -> Option<Predicate> {
    match predicate {
        Predicate::Trait(goal) => {
            rebase_callable_goal(types, substitute, goal, enclosing).map(Predicate::Trait)
        }
        Predicate::ProjectionEq(left, right) => {
            rebase_callable_equation(types, substitute, (left, right), enclosing)
                .map(|(left, right)| Predicate::ProjectionEq(left, right))
        }
        _ => None,
    }
}

impl Checker<'_> {
    pub(super) fn check_initializer_nominal_traits(&mut self) -> Result<()> {
        use super::super::traits::{Assumptions, Evidence, TraitProof};
        let mut applications = NominalApplications::default();
        let assumptions = Assumptions::default();
        let mut solver = TraitProof::default();
        let mut terms = Terms::default();
        let mut proof = regions::Proof::default();
        let mut substitutions = regions::substitute::Substituter::default();
        for index in 0..self.typed.initializers.len() {
            let initializer = self.typed.initializers[index];
            if self.typed.traits.constant_owner(initializer.def).is_some() {
                // The associated member's declaration owns its initializer
                // contract and proves it in the enclosing parameter environment.
                continue;
            }
            let source = initializer.value;
            applications.start([initializer.ty]);
            let mut started = false;
            while let Some((ty, depth)) = applications.next(&self.typed.types) {
                for predicate in self.nominal_requirements(source, ty, false)? {
                    let Some(requirement) =
                        storage_requirement(&mut self.typed, &mut substitutions, predicate, depth)
                    else {
                        continue;
                    };
                    if !started {
                        started = true;
                        proof.start(0, 0, &[]);
                    }
                    if let Predicate::Capability(..) = requirement {
                        proof.predicate(&self.typed, requirement, false, source);
                        continue;
                    }
                    let Predicate::Trait(goal) = requirement else {
                        if !solver.prove_type_requirement(
                            self,
                            source,
                            &mut terms,
                            &assumptions,
                            requirement,
                            &mut proof,
                        )? {
                            let message = if matches!(requirement, Predicate::ForAll(_)) {
                                "nominal type argument must satisfy its quantified bound"
                            } else {
                                "nominal type argument must satisfy its associated type equality"
                            };
                            return Err(self.error(source, message));
                        }
                        continue;
                    };
                    let Some(evidence) = solver.check_application(
                        self,
                        source,
                        &mut terms,
                        &assumptions,
                        goal,
                        &mut proof,
                    )?
                    else {
                        return Err(self.error(
                            source,
                            "nominal type argument must implement its declared trait",
                        ));
                    };
                    if self.listing.semantics
                        && let Evidence::Implemented {
                            implementation,
                            lifetimes,
                            arguments,
                        } = evidence
                    {
                        self.typed.traits.uses.push((
                            source,
                            implementation.owner,
                            lifetimes,
                            arguments,
                        ));
                    }
                }
            }
            if started {
                proof.prove_capabilities(&self.typed, self.graph, source, [])?;
                proof.check(self.graph, source)?;
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn check_nominal_field_traits(
        &mut self,
        witness_ends: &mut HashMap<DefId, NonZeroU32>,
    ) -> Result<()> {
        use super::super::traits::{Assumptions, DeclarationAliases, TraitProof};
        if !self.generics.has_nominal_requirements() {
            return Ok(());
        }
        let mut applications = NominalApplications::default();
        let mut assumptions = Assumptions::default();
        let mut solver = TraitProof::default();
        let mut terms = Terms::default();
        let mut proof = regions::Proof::default();
        let mut aliases = DeclarationAliases::default();
        let mut substitutions = regions::substitute::Substituter::default();
        let mut previous = None;
        let mut requirements = Vec::new();
        // Each nominal's field requirements are one item for trait work.
        let budgets = self.start_item_trait_budgets();
        for index in 0..self.typed.aggregates.nominals.len() {
            self.next_item_trait_budget(budgets);
            let nominal = &self.typed.aggregates.nominals[index];
            let (ty, source) = (nominal.ty, nominal.source);
            let Shape::Aggregate(owner, _, lifetimes, _) = self.typed.types.get(ty) else {
                unreachable!();
            };
            let binders = u32::try_from(self.typed.types.region_lists.get(lifetimes).len())?;
            applications.start(
                self.typed
                    .aggregates
                    .variants(u32::try_from(index)?)
                    .iter()
                    .flat_map(|variant| {
                        self.typed
                            .aggregates
                            .fields(variant)
                            .iter()
                            .map(|field| field.ty)
                    }),
            );
            let mut started = false;
            while let Some((field, depth)) = applications.next(&self.typed.types) {
                if !self
                    .generics
                    .has_nominal_trait_bounds(Some(self.typed.types.get(field)))
                    && !matches!(self.typed.types.get(field), Shape::Aggregate(def,..) if self.generics.nominals_with_capabilities.contains(&def))
                {
                    continue;
                }
                if previous != Some(field) {
                    requirements = self.nominal_requirements(source, field, false)?;
                    previous = Some(field);
                }
                for &predicate in &requirements {
                    let Some(requirement) =
                        storage_requirement(&mut self.typed, &mut substitutions, predicate, depth)
                    else {
                        continue;
                    };
                    if !started {
                        started = true;
                        proof.start(binders, 0, &[]);
                        aliases.open(self, &mut proof, binders, source)?;
                        assumptions.clear();
                        if aliases.regions.is_empty() {
                            assumptions.extend(self, owner, source)?;
                        } else {
                            assumptions.extend_body(
                                self,
                                owner,
                                source,
                                (&aliases.regions, &mut aliases.substitute),
                            )?;
                        }
                        proof.well_formed(&self.typed, ty, true, source);
                        for &(site, predicate) in &assumptions.implied {
                            proof.predicate(&self.typed, predicate, true, site);
                        }
                    }
                    if let Predicate::Capability(..) = requirement {
                        proof.predicate(&self.typed, requirement, false, source);
                        continue;
                    }
                    if let Predicate::ForAll(id) = requirement {
                        let mut clause = self.typed.quantified(id);
                        clause.substitute_outer(
                            &mut self.typed.types,
                            &mut aliases.substitute,
                            &aliases.regions,
                        );
                        if !solver.prove_quantified_requirement(
                            self,
                            source,
                            &mut terms,
                            &assumptions,
                            clause,
                            &mut proof,
                        )? {
                            return Err(self.error(
                                source,
                                "nominal type argument must satisfy its quantified bound",
                            ));
                        }
                        continue;
                    }
                    if let Predicate::ProjectionEq(left, right) = requirement {
                        let equation = aliases.equation(&mut self.typed.types, (left, right));
                        if !solver.prove_projection_equality(
                            self,
                            source,
                            &assumptions,
                            equation,
                            &mut proof,
                        )? {
                            return Err(self.error(
                                source,
                                "nominal type argument must satisfy its associated type equality",
                            ));
                        }
                        continue;
                    }
                    let Predicate::Trait(goal) = requirement else {
                        unreachable!()
                    };
                    let goal = aliases.application(&mut self.typed.types, goal);
                    if !solver.prove_opened_declaration(
                        self,
                        source,
                        &mut terms,
                        &assumptions,
                        goal,
                        &mut proof,
                    )? {
                        return Err(self.error(
                            source,
                            "nominal type argument must implement its declared trait",
                        ));
                    }
                }
            }
            if started {
                proof.prove_capabilities(&self.typed, self.graph, source, [])?;
                proof.check(self.graph, source).map_err(|_| self.error(
                    source,
                    "trait argument lifetime requirement is not satisfied: required lifetime does not outlive its target",
                ))?;
                let end = proof.declaration_witness_base();
                if self.listing.semantics
                    && end.get() > 1
                    && self.generics.parameters[self.generics.range(owner)]
                        .iter()
                        .any(|parameter| parameter.default.is_some())
                {
                    witness_ends.insert(owner, end);
                }
            }
        }
        self.finish_item_trait_budgets(budgets);
        Ok(())
    }
}

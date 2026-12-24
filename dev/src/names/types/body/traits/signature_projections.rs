use super::{
    Application, Argument, Body, DefId, Error, Function, Goal, HashMap, NonZeroU32, Position,
    Predicate, Region, RegionFact, RegionOrigin, Result, Shape, Site, Syntax, Term, Terms,
    TraitProof, TypeId, WitnessRebase,
};
use crate::names::types::FactResult;
use crate::names::types::declarations::generics::substitute::{
    DeferredProjection, LexicalScopes, Substitute,
};
use crate::names::types::declarations::traits::SignatureProjection;
use crate::names::types::regions::{
    scoped_proofs::{BinderGroups, SourceBlocks, Step},
    substitute::Substituter,
};
use crate::names::types::terms::Relation;
use crate::source::Missing;
use crate::syntax::items::ItemKind;
use std::cell::{Cell, RefCell};

#[derive(Default)]
pub(super) struct SignatureProofWork {
    solver: TraitProof,
    terms: Terms,
    substitute: Substituter,
    rebase: WitnessRebase,
    anchors: SignatureAnchors,
    path: Vec<u32>,
    groups: BinderGroups,
    lexical: LexicalScopes,
    written: Vec<Option<TypeId>>,
    outer: Vec<(Site, DefId, Application)>,
}

#[derive(Default)]
struct SignatureAnchors {
    slots: HashMap<Region, u32>,
    regions: Vec<Region>,
}

impl SignatureAnchors {
    fn reset(&mut self) -> RefCell<&mut Self> {
        self.slots.clear();
        self.regions.clear();
        RefCell::new(self)
    }

    fn slot(&mut self, region: Region) -> FactResult<u32> {
        let entry = self.slots.entry(region);
        match entry {
            std::collections::hash_map::Entry::Occupied(slot) => Ok(*slot.get()),
            std::collections::hash_map::Entry::Vacant(slot) => {
                let index = crate::source::output_index(self.regions.len())?;
                self.regions.push(region);
                slot.insert(index);
                Ok(index)
            }
        }
    }
}

impl SignatureProofWork {
    fn scope(
        &mut self,
        scopes: &mut LexicalScopes,
        mut lexical: u32,
        join: bool,
        first: u32,
    ) -> FactResult<u32> {
        let mut parent = 0;
        while lexical != 0 {
            let entry = scopes.get(lexical);
            if join && entry.proof != 0 {
                parent = entry.proof;
                break;
            }
            self.path.push(lexical);
            lexical = entry.parent;
        }
        while let Some(lexical) = self.path.pop() {
            parent = self
                .groups
                .append(first, scopes.get(lexical).binders, parent)?;
            if join {
                scopes.set_proof(lexical, parent);
            }
        }
        Ok(parent)
    }
}

impl Body<'_, '_> {
    /// Normalize the signature before unifying the result of an invocation
    /// with the callable's ABI. A family bound or higher-ranked equality
    /// can determine the output even when the parent trait is a premise.
    pub(super) fn invocation_needs_normalization(&self, evidence: &super::Evidence) -> bool {
        let super::Evidence::Assumed(application) = evidence else {
            return matches!(evidence, super::Evidence::Implemented { .. });
        };
        // A producer can promise Item = S::Item. Substitution alone
        // then leaves the projection on its concrete input in the
        // invocation and in the callable's ABI.
        if self.checker.for_lowir
            && matches!(
                self.checker.typed.types.get(application.subject),
                Shape::Opaque(..)
            )
        {
            return true;
        }
        let assumptions = &self.scratch.trait_work.assumptions;
        matches!(self.checker.typed.types.get(application.subject),
            Shape::Projection(member, ..) if self.checker.family(member).is_some())
            || self.checker.for_lowir
                && assumptions.has_quantified_trait(application.definition)
                && assumptions.has_quantified_equations()
    }

    pub(in crate::names::types::body) fn check_body_result(
        &mut self,
        f: Function,
        result: TypeId,
    ) -> Result<(Term, Option<TypeId>)> {
        let expected = self.return_expectation(f.def, result)?;
        if self.checker.for_lowir
            && self.checker.graph.has_source_sysroot()
            && let Some(ty) = expected.concrete()
            && self.checker.typed.types.contains_projection(ty)
        {
            // The body can prove an inherited associated result using the
            // selected implementation and its local premises.
            let normalized = self.normalize_required_type(f.body, ty)?;
            self.retain_normalized_signature_formation(f.def, ty, normalized);
            let expected = normalized.into();
            self.return_type = Some(expected);
            let native = (!self.scratch.retain_template
                && normalized != result
                && !self.checker.typed.types.has_parameters(normalized))
            .then_some(normalized);
            return Ok((expected, native));
        }
        if let Some(ty) = expected.concrete()
            && self.may_take_impl_member(f.body, ty)?
        {
            // As for a parameter, the body checks its result against the
            // normal form in its own environment.
            let normalized = self.normalize_required_type(f.body, ty)?;
            if normalized != ty {
                self.retain_normalized_signature_formation(f.def, ty, normalized);
                self.return_type = Some(normalized.into());
                return Ok((normalized.into(), None));
            }
        }
        Ok((expected, None))
    }

    /// A parameter's declared type is normalized in the body's environment,
    /// as rustc normalizes the liberated signature. With no premise naming
    /// `T: KeySizeUser`, `<T as KeySizeUser>::KeySize` under `T: InnerUser`
    /// takes the member of `impl<T: InnerUser> KeySizeUser for T`, even below
    /// a reference or field. Normalization prefers a premise naming the
    /// parent, which keeps the projection rigid.
    pub(in crate::names::types::body) fn normalize_parameter_type(
        &mut self,
        site: Site,
        ty: TypeId,
    ) -> Result<TypeId> {
        if !self.may_take_impl_member(site, ty)? {
            return Ok(ty);
        }
        let normalized = self.normalize_required_type(site, ty)?;
        if let Some(owner) = self.trait_owner.or(self.scratch.closure_contract_owner) {
            self.retain_normalized_signature_formation(owner, ty, normalized);
        }
        Ok(normalized)
    }

    fn retain_normalized_signature_formation(
        &mut self,
        owner: DefId,
        original: TypeId,
        normalized: TypeId,
    ) {
        if normalized != original && self.checker.typed.types.has_regions(normalized) {
            // A generic signature keeps its written projections while the body
            // uses their normalized form. Carry the normalized type's implied
            // well-formedness into the body's region proof.
            self.checker
                .typed
                .contracts
                .nominal_implied_types
                .entry(owner)
                .or_default()
                .push(Predicate::WellFormed(normalized));
        }
    }

    /// Whether `ty` holds a projection that an impl may normalize. On a rigid
    /// parameter or projection, only an impl for a bare type parameter can
    /// match; without one, only premises give the projection a normal form,
    /// and comparisons apply those where needed. A receiver such as
    /// `W<T>`, `&T` or `[T; 2]` can also match an impl for its outer shape.
    /// A subject free of both parameters and regions is normalized
    /// where the type is written. A default such as `View<&'a i64>::Item`
    /// can still name an input lifetime, even without a type parameter.
    fn may_take_impl_member(&mut self, site: Site, ty: TypeId) -> Result<bool> {
        let types = &self.checker.typed.types;
        if !types.contains_projection(ty) {
            return Ok(false);
        }
        let argument_types = |arguments| {
            types
                .arguments
                .get(arguments)
                .iter()
                .filter_map(|argument| match *argument {
                    Argument::Type(ty) => ty.concrete(),
                    Argument::Const(_) => None,
                })
        };
        let mut traits = Vec::new();
        let mut receivers = Vec::new();
        let mut pending = vec![ty];
        while let Some(ty) = pending.pop() {
            if !types.contains_projection(ty) {
                continue;
            }
            match types.get(ty) {
                Shape::Projection(member, subject, _, arguments) => {
                    match types.get(subject) {
                        Shape::Parameter(..) | Shape::Projection(..) => {
                            traits.push(types.declaring_trait(member));
                        }
                        Shape::Aggregate(..)
                        | Shape::Array(..)
                        | Shape::DependentArray(..)
                        | Shape::Reference(..)
                        | Shape::Slice(..)
                        | Shape::Pointer(..)
                        | Shape::Tuple(_)
                            if types.has_parameters(subject) || types.has_regions(subject) =>
                        {
                            receivers.push((types.declaring_trait(member), subject));
                        }
                        _ => {}
                    }
                    pending.push(subject);
                    pending.extend(argument_types(arguments));
                }
                Shape::Aggregate(_, _, _, arguments) => {
                    pending.extend(argument_types(arguments));
                }
                Shape::Tuple(list) => pending.extend(types.lists.get(list).iter().copied()),
                Shape::Function {
                    parameters, result, ..
                } => {
                    pending.push(result);
                    pending.extend(types.lists.get(parameters).iter().copied());
                }
                Shape::Pointer(_, child)
                | Shape::Reference(_, _, child)
                | Shape::Array(child, _)
                | Shape::DependentArray(child, _)
                | Shape::Pattern(child, _)
                | Shape::Slice(child) => pending.push(child),
                // Objects, opaque results and callable items keep their
                // projections to their own normalization.
                _ => {}
            }
        }
        receivers.sort_unstable_by_key(|&(definition, subject)| (definition, subject.index()));
        receivers.dedup();
        for (definition, subject) in receivers {
            let shape = self.checker.typed.types.get(subject).map_types();
            self.checker
                .demand_impls_for_shape(site, definition, Some(shape))?;
            let crate_data = &self.checker.typed;
            if crate_data
                .traits
                .has_open_header(&crate_data.types, definition, subject)
            {
                return Ok(true);
            }
            traits.push(definition);
        }
        traits.sort_unstable();
        traits.dedup();
        for definition in traits {
            if self.checker.has_blanket_candidate(site, definition)? {
                return Ok(true);
            }
        }
        Ok(false)
    }

    pub(in crate::names::types::body) fn retain_signature_projection_assumptions(
        &mut self,
        f: Function,
    ) -> Result<()> {
        if !self.checker.inspect_generics || !self.has_quantified_signature_projections(f.def) {
            return Ok(());
        }
        let Shape::Function {
            parameters, result, ..
        } = self.checker.typed.types.get(f.signature)
        else {
            unreachable!()
        };
        let ItemKind::Function {
            parameters: written,
            ..
        } = self.checker.item(f.source).kind
        else {
            unreachable!()
        };
        let inputs: Vec<_> = self
            .checker
            .children(f.source, written)
            .filter_map(|site| self.checker.graph.unwrapped(site))
            .zip(
                self.checker
                    .typed
                    .types
                    .lists
                    .get(parameters)
                    .iter()
                    .copied(),
            )
            .filter_map(|(site, ty)| {
                matches!(self.checker.syntax(site), Syntax::Parameter(_, Some(_)))
                    .then_some((site, ty))
            })
            .collect();
        self.prepare_trait_assumptions()?;
        let mut work = self
            .scratch
            .trait_work
            .signature_projections
            .take()
            .unwrap_or_default();
        let mut pending = Vec::new();
        let mut scopes = std::mem::take(&mut work.lexical);
        for (source, ty) in inputs.into_iter().chain([(f.body, result)]) {
            if !self.checker.typed.types.contains_projection(ty) {
                continue;
            }
            scopes.clear();
            work.groups.clear();
            work.terms.reset();
            Substitute::new(
                &mut self.checker.typed.types,
                &mut work.terms,
                self.checker.graph,
                source,
                |_| None,
            )
            .collect_projections(&mut pending)
            .in_callable_scopes(Some(&mut scopes))
            .apply(ty)?;
            let start = Position::body(&self.checker.typed, self.regions.next.get())?;
            let steps = self.signature_step_position()?;
            for request in pending.drain(..) {
                if request.family.is_some() {
                    continue;
                }
                let (_, application) = self.checker.projection_goal(request.original);
                if request.depth == 0 {
                    if self
                        .scratch
                        .trait_work
                        .assumptions
                        .has_quantified_trait(application.definition)
                    {
                        work.outer.push((source, request.member, application));
                    }
                    continue;
                }
                if !self.checker.typed.types.has_regions(request.original) {
                    continue;
                }
                if self
                    .prove_signature_projection(
                        source,
                        (request.member, application),
                        scopes.depth(request.depth),
                        false,
                        &mut work,
                    )?
                    .is_some()
                {
                    self.retain_signature_step(
                        source,
                        work.scope(&mut scopes, request.depth, true, start.region)?,
                    )?;
                }
            }
            self.finish_signature_proof(source, start, steps, &work.groups)?;
        }
        scopes.clear();
        work.lexical = scopes;
        self.scratch.trait_work.signature_projections = Some(work);
        Ok(())
    }

    pub(in crate::names::types::body) fn finish_outer_signature_premises(&mut self) -> Result<()> {
        let Some(work) = &mut self.scratch.trait_work.signature_projections else {
            return Ok(());
        };
        for (source, member, application) in work.outer.drain(..) {
            if let Some(premise) = work.solver.select_annotation_premise(
                self.checker,
                source,
                &mut work.terms,
                &self.scratch.trait_work.assumptions,
                application,
            )? {
                if application.has_closed_regions(&self.checker.typed.types) {
                    premise.open(&mut self.regions, &mut self.checker.typed.regions, source)?;
                    continue;
                }
                let bounds = work.anchors.reset();
                let map = |region: Region, inner: u32| -> FactResult<Region> {
                    if let Region::Bound { depth, index } = region
                        && depth == inner
                    {
                        bounds
                            .borrow_mut()
                            .slot(Region::Bound { depth: 0, index })?;
                        let alias = NonZeroU32::MIN
                            .checked_add(index)
                            .ok_or(Missing("signature alias"))?;
                        Ok(Region::Pending(alias))
                    } else {
                        Ok(region)
                    }
                };
                let typed = &mut self.checker.typed;
                work.substitute.reset();
                let canonical =
                    work.substitute
                        .try_application(&mut typed.types, application, &map)?;
                typed.types.intern(Shape::Projection(
                    member,
                    canonical.subject,
                    canonical.lifetimes,
                    canonical.arguments,
                ));
                let first = self.regions.next;
                for &anchor in &work.anchors.regions {
                    let fresh =
                        self.regions
                            .fresh(&mut typed.regions, source, RegionOrigin::Inference);
                    typed.regions.push(RegionFact::equality(
                        self.regions.root,
                        source,
                        fresh,
                        anchor,
                    ));
                }
                premise.open_with_anchors(
                    &mut self.regions,
                    &mut typed.regions,
                    source,
                    &work.anchors.slots,
                    first,
                )?;
            }
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn has_quantified_signature_projections(
        &self,
        def: DefId,
    ) -> bool {
        self.checker.has_projected_signature(def) && self.checker.owner_predicates(def).iter().any(|&(_, predicate)| {
            matches!(predicate, Predicate::ForAll(id) if matches!(self.checker.typed.quantified(id).predicate, Predicate::Trait(_)))
        })
    }

    pub(in crate::names::types::body) fn take_signature_scopes(&mut self) -> LexicalScopes {
        self.scratch
            .trait_work
            .signature_projections
            .as_mut()
            .map(|work| std::mem::take(&mut work.lexical))
            .unwrap_or_default()
    }

    pub(in crate::names::types::body) fn return_signature_scopes(
        &mut self,
        mut scopes: LexicalScopes,
    ) {
        scopes.clear();
        self.scratch
            .trait_work
            .signature_projections
            .get_or_insert_with(Box::default)
            .lexical = scopes;
    }

    pub(in crate::names::types::body) fn retain_applied_signature_projections(
        &mut self,
        source: Site,
        pending: &mut Vec<DeferredProjection>,
        scopes: &mut LexicalScopes,
    ) -> Result<()> {
        self.prepare_trait_assumptions()?;
        let mut work = self
            .scratch
            .trait_work
            .signature_projections
            .take()
            .unwrap_or_default();
        work.written.clear();
        if pending.len() > 1 {
            for request in pending.iter_mut() {
                let written = if scopes.depth(request.depth) >= 2 && request.family.is_none() {
                    self.resolve_written_signature_projection(source, request)?
                } else {
                    None
                };
                work.written.push(written);
            }
        }
        let mut requests = std::mem::take(pending);
        for (index, mut request) in requests.drain(..).enumerate() {
            let lexical = request.depth;
            request.depth = scopes.depth(lexical);
            if request.depth < 2 || request.family.is_some() {
                pending.push(request);
                continue;
            }
            let written = match work.written.get(index).copied().flatten() {
                Some(written) => Some(written),
                None => self.resolve_written_signature_projection(source, &mut request)?,
            };
            let Some(written) = written else {
                pending.push(request);
                continue;
            };
            let (_, application) = self.checker.projection_goal(written);
            let start = Position::body(&self.checker.typed, self.regions.next.get())?;
            let steps = self.signature_step_position()?;
            if let Some(SignatureProjection::Normalized(ty)) = self.prove_signature_projection(
                source,
                (request.member, application),
                request.depth,
                true,
                &mut work,
            )? {
                self.scratch
                    .terms
                    .relate(
                        &self.checker.typed.types,
                        request.result,
                        ty.into(),
                        Relation::Equal,
                        false,
                    )
                    .map_err(|failure| self.checker.error(source, failure.message()))?;
                work.groups.clear();
                self.retain_signature_step(
                    source,
                    work.scope(scopes, lexical, false, start.region)?,
                )?;
                self.finish_signature_proof(source, start, steps, &work.groups)?;
            } else {
                pending.push(request);
            }
        }
        self.scratch.trait_work.signature_projections = Some(work);
        Ok(())
    }

    fn resolve_written_signature_projection(
        &mut self,
        source: Site,
        request: &mut DeferredProjection,
    ) -> Result<Option<TypeId>> {
        let goal = Goal {
            definition: self.checker.typed.types.declaring_trait(request.member),
            subject: request.subject,
            lifetimes: request.regions,
            arguments: std::mem::take(&mut request.arguments),
            assumption_only: false,
            origin: None,
        };
        let application = goal
            .resolve(&mut self.checker.typed.types, &mut self.scratch.terms)
            .map_err(|failure| self.checker.error(source, failure.message()))?;
        request.arguments = goal.arguments;
        Ok(application.map(|application| {
            self.checker.typed.types.intern(Shape::Projection(
                request.member,
                application.subject,
                application.lifetimes,
                application.arguments,
            ))
        }))
    }

    fn prove_signature_projection(
        &mut self,
        source: Site,
        (member, application): (DefId, Application),
        depth: u32,
        instantiated: bool,
        work: &mut SignatureProofWork,
    ) -> Result<Option<SignatureProjection>> {
        let mark = self.checker.typed.types.checkpoint();
        let revision = self.checker.type_publication_revision();
        let start = self.regions.next;
        let slots = work.anchors.reset();
        work.substitute.reset();
        let opened = work.substitute.try_application(
            &mut self.checker.typed.types,
            application,
            &|region, inner| {
                let Region::Bound {
                    depth: owner,
                    index,
                } = region
                else {
                    return Ok(region);
                };
                let Some(owner) = owner.checked_sub(inner) else {
                    return Ok(region);
                };
                if owner >= depth {
                    return Ok(Region::Bound {
                        depth: owner + inner - depth,
                        index,
                    });
                }
                let offset = slots.borrow_mut().slot(Region::Bound {
                    depth: owner,
                    index,
                })?;
                let id = start
                    .checked_add(offset)
                    .ok_or(Missing("signature projection region"))?;
                Ok(Region::Pending(id))
            },
        )?;
        let first = start
            .checked_add(u32::try_from(work.anchors.regions.len())?)
            .ok_or_else(|| Error::internal("region index exceeds representation"))?;
        let selected = if work.anchors.regions.is_empty() {
            None
        } else {
            work.solver.prove_signature_projection(
                self.checker,
                source,
                &mut work.terms,
                &self.scratch.trait_work.assumptions,
                (member, opened),
                (first, depth, instantiated),
            )?
        };
        let selected = if let Some(SignatureProjection::Normalized(result)) = selected {
            work.rebase
                .prepare(first, work.solver.equalities.iter().copied());
            let escaping_witness = Cell::new(false);
            let result = work.rebase.rewrite_type_with(
                &mut self.checker.typed.types,
                result,
                &|region, inner| {
                    if let Region::Pending(id) = region
                        && let Some(index) = id.get().checked_sub(start.get())
                    {
                        if let Some(&anchor) = work.anchors.regions.get(index as usize) {
                            return crate::names::types::regions::substitute::shift(anchor, inner);
                        }
                        escaping_witness.set(true);
                    }
                    match region {
                        Region::Bound {
                            depth: owner,
                            index,
                        } if owner >= inner => Region::Bound {
                            depth: owner + depth,
                            index,
                        },
                        _ => region,
                    }
                },
            );
            (!escaping_witness.get() && !self.checker.typed.types.contains_projection(result))
                .then_some(SignatureProjection::Normalized(result))
        } else {
            selected
        };
        let Some(result) = selected else {
            if revision == self.checker.type_publication_revision() {
                self.checker.typed.types.rewind(mark);
            }
            return Ok(None);
        };
        for &anchor in &work.anchors.regions {
            let fresh = self.regions.fresh(
                &mut self.checker.typed.regions,
                source,
                RegionOrigin::QuantifiedUniversal(depth),
            );
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                source,
                fresh,
                anchor,
            ));
        }
        work.solver.publish_quantified_witnesses(
            source,
            &mut self.regions,
            &mut self.checker.typed.regions,
        );
        for (left, right) in work.solver.equalities.drain(..) {
            self.checker.typed.regions.push(RegionFact::equality(
                self.regions.root,
                source,
                left,
                right,
            ));
        }
        for predicate in work.solver.requirements.drain(..) {
            self.require_predicate(source, predicate);
        }
        Ok(Some(result))
    }

    fn signature_step_position(&self) -> FactResult<u32> {
        crate::source::output_index(
            self.checker
                .typed
                .contracts
                .scoped_proofs
                .as_ref()
                .map_or(0, |proofs| proofs.steps.len()),
        )
    }

    fn retain_signature_step(&mut self, source: Site, scope: u32) -> FactResult<()> {
        let end = Position::body(&self.checker.typed, self.regions.next.get())?;
        self.checker
            .typed
            .contracts
            .scoped_proofs
            .get_or_insert_with(Box::default)
            .steps
            .push(Step {
                source,
                end,
                scope,
                opened: None,
            });

        Ok(())
    }

    fn finish_signature_proof(
        &mut self,
        source: Site,
        start: Position,
        steps: u32,
        groups: &BinderGroups,
    ) -> FactResult<()> {
        let end = self.signature_step_position()?;
        if end == steps {
            return Ok(());
        }
        let index = self.checker.typed.contracts.dispatch_proofs.len();
        self.retain_dispatch_proof(source, Some(start))?;
        let proofs = self
            .checker
            .typed
            .contracts
            .scoped_proofs
            .as_mut()
            .ok_or(Missing("scoped proofs"))?;
        let groups = proofs.add_groups(groups)?;
        proofs.push_signature(
            index,
            SourceBlocks {
                groups,
                steps: steps..end,
            },
        )?;
        Ok(())
    }
}

use super::super::{
    flow::{Checks, Inspector, Ownership},
    loans::{LoanInspection, Verifier},
};
use super::{
    BlockId, Body, BodyKind, Builder, CapturedCfg, DefId, Graph, HashMap, InitializerKind,
    Instruction, Model, Place, ProjectionKind, PromotedTemporary, Range, ReadKind, RegionFact,
    Result, Rvalue, Scratch, Shape, Site, TypeId, TypedCrate, Types, destruction,
};
use crate::names::types::constants::{PromotionOwner, TypedValue};
use crate::names::types::instances::Instance;
use crate::names::types::regions::capture::{CaptureProof, Pending};
use crate::names::types::regions::substitute::{Substituter, shift};
use crate::names::types::regions::{Capability, CapabilityCause, Contracts, Predicate, Proof};
use crate::names::types::site_key;
use crate::names::types::{Region, layout::Alignments};

mod capture;

impl Model {
    pub(super) fn apply_scoped_copies(
        &mut self,
        body_values: Range<usize>,
        copies: super::HashSet<TypeId>,
    ) {
        if !copies.is_empty() {
            for value in &mut self.values[body_values] {
                if let Rvalue::Read(_, kind @ ReadKind::Move) = &mut value.kind
                    && copies.contains(&value.ty)
                {
                    *kind = ReadKind::Copy;
                }
            }
        }
        self.scoped_copies = copies;
    }
}

fn opaque_capture_template(
    types: &mut Types,
    substitute: &mut Substituter,
    replacements: &mut HashMap<Region, Region>,
    hidden: TypeId,
    regions: Vec<Region>,
    selected: &mut impl Iterator<Item = Region>,
) -> TypeId {
    replacements.clear();
    replacements.extend(regions.into_iter().zip(selected));
    substitute.reset();
    substitute.rewrite(types, hidden, 0, &|region, depth| {
        replacements
            .get(&region)
            .map_or(region, |&choice| shift(choice, depth))
    })
}

#[derive(Default)]
pub(in crate::names::types) struct CaptureWork {
    walk: crate::names::types::regions::types::Walk,
    scratch: Option<Scratch>,
    model: Model,
    proof: Proof,
    captures: CaptureProof,
    substitute: Substituter,
    replacements: HashMap<Region, Region>,
    alignments: Alignments,
    loans: Verifier,
    orders: Vec<BlockId>,
}

impl CaptureWork {
    pub(in crate::names::types) fn pending(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        owner: DefId,
    ) -> Result<Vec<Pending>> {
        let returns = typed
            .opaque_returns
            .as_ref()
            .ok_or(crate::names::Missing("opaque return table"))?;
        let mut pending = Vec::new();
        for index in returns.indices(owner) {
            let opaque = &returns.declarations[index as usize];
            let Some(hidden) = opaque.hidden.filter(|&ty| typed.types.has_regions(ty)) else {
                continue;
            };
            let regions: Vec<_> = self
                .walk
                .summary(typed, hidden)
                .free
                .iter()
                .copied()
                .filter(|region| matches!(region, Region::Pending(_)))
                .collect();
            if self.walk.exhausted {
                return Err(graph
                    .type_diagnostic(opaque.source, "opaque capture proof work budget exhausted"));
            }
            if !regions.is_empty() {
                let Shape::Opaque(id, _, captures, _) = typed.types.get(opaque.application) else {
                    unreachable!()
                };
                pending.push(Pending {
                    id,
                    hidden,
                    captures,
                    source: opaque.source,
                    regions,
                });
            }
        }
        // The declarations are indexed newest first.
        pending.reverse();
        Ok(pending)
    }
}

#[derive(Default)]
pub(super) struct ContractInputs {
    facts: HashMap<Site, (u32, Range<usize>)>,
    capture_equalities: HashMap<Site, Vec<RegionFact>>,
    // Requirements a resumed closure placed on its creator, by creator.
    closure_requirements: HashMap<Site, Vec<(Site, Predicate)>>,
    annotations: HashMap<Site, Range<usize>>,
    uses: HashMap<Site, Range<usize>>,
}

impl ContractInputs {
    pub(super) fn new(typed: &TypedCrate) -> Self {
        let mut facts = HashMap::default();
        let mut captures = capture::Origins::default();
        let mut closure_requirements = HashMap::<Site, Vec<_>>::default();
        let mut next_variable = 1;
        let mut first = 0;
        while first < typed.regions.len() {
            if let RegionFact::ClosureRequirement {
                body,
                enclosing,
                regions,
            } = typed.regions[first]
            {
                let [longer, shorter] = RegionFact::equality_regions(regions);
                closure_requirements
                    .entry(enclosing)
                    .or_default()
                    .push((body, Predicate::Region(longer, shorter)));
                first += 1;
                continue;
            }
            let body = typed.regions[first].body();
            let start_variable = next_variable;
            let mut end = first;
            while end < typed.regions.len() {
                let fact = typed.regions[end];
                if matches!(fact, RegionFact::ClosureRequirement { .. }) || fact.body() != body {
                    break;
                }
                match fact {
                    RegionFact::Variable { .. } => next_variable += 1,
                    _ => captures.collect(fact),
                }
                end += 1;
            }
            facts.insert(body, (start_variable, first..end));
            first = end;
        }
        Self {
            capture_equalities: captures.inherited_equalities(typed, &facts),
            closure_requirements,
            facts,
            annotations: grouped(&typed.contracts.annotations),
            uses: grouped(&typed.contracts.uses),
        }
    }

    pub(super) fn function<'a>(
        &self,
        typed: &'a TypedCrate,
        proof: &mut Proof,
        function: &super::super::super::Function,
    ) -> &'a [RegionFact] {
        let body = function.body;
        let (first, range) = self.facts.get(&body).cloned().unwrap_or_default();
        let facts = &typed.regions[range];
        let universals = typed
            .contracts
            .body_universals
            .get(&function.def)
            .copied()
            .unwrap_or_else(|| binders(&typed.types, function.signature));
        proof.start(universals, first, facts);
        proof.signature(typed, function.signature, function.def, body);
        inherit_closure_capabilities(typed, proof, function.def, body);
        self.apply(typed, proof, body, facts);
        facts
    }

    pub(super) fn has_function_contract(
        &self,
        typed: &TypedCrate,
        function: &super::super::super::Function,
    ) -> bool {
        let contract_owner = typed
            .closure_contract_owners
            .as_deref()
            .and_then(|owners| owners.get(&function.def).copied());
        typed.types.has_regions(function.signature)
            || typed
                .contracts
                .signatures
                .get(&function.def)
                .is_some_and(|signature| !signature.predicates.is_empty())
            || contract_owner.is_some_and(|owner| {
                typed
                    .contracts
                    .signatures
                    .get(&owner)
                    .is_some_and(|signature| !signature.predicates.is_empty())
                    || typed.contracts.nominal_implied_types.contains_key(&owner)
            })
            || self.facts.contains_key(&function.body)
            || self.closure_requirements.contains_key(&function.body)
            || self.annotations.contains_key(&function.body)
            || self.uses.contains_key(&function.body)
            || typed
                .contracts
                .body_copies
                .as_ref()
                .is_some_and(|copies| copies.contains_key(&function.body))
            || typed
                .contracts
                .conditional_copies
                .as_ref()
                .is_some_and(|copies| copies.contains_key(&function.body))
            || typed
                .contracts
                .nominal_implied_types
                .contains_key(&function.def)
    }

    pub(super) fn initializer<'a>(
        &self,
        typed: &'a TypedCrate,
        proof: &mut Proof,
        init: &super::super::super::Initializer,
    ) -> &'a [RegionFact] {
        let body = init.value;
        let (first, range) = self.facts.get(&body).cloned().unwrap_or_default();
        let facts = &typed.regions[range];
        let arity = typed.contracts.arities.get(&init.def).copied().unwrap_or(0);
        proof.start(arity, first, facts);
        if let Some(owner) = typed.traits.constant_environment(init.def) {
            if let Some(predicates) = typed.associated.predicates.get(&owner) {
                for &(site, predicate) in predicates {
                    proof.predicate(typed, predicate, true, site);
                }
            }
            if let Some(&inputs) = typed.associated.header_inputs.get(&owner) {
                for &input in typed.types.lists.get(inputs) {
                    proof.well_formed(typed, input, true, body);
                }
            }
            // The body's trait environment publishes what its bounds imply,
            // such as the outlives bound of a bound's supertrait.
            if let Some(implied) = typed.contracts.nominal_implied_types.get(&owner) {
                for &predicate in implied {
                    proof.predicate(typed, predicate, true, body);
                }
            }
        }
        if let Some(implied) = typed.contracts.nominal_implied_types.get(&init.def) {
            for &predicate in implied {
                proof.predicate(typed, predicate, true, body);
            }
        }
        proof.well_formed(typed, init.ty, false, body);
        self.apply(typed, proof, body, facts);
        proof.relabel_dependent_initializer(typed, body);
        facts
    }

    fn apply(&self, typed: &TypedCrate, proof: &mut Proof, body: Site, facts: &[RegionFact]) {
        if let Some(copies) = typed
            .contracts
            .body_copies
            .as_ref()
            .and_then(|copies| copies.get(&body))
        {
            for &ty in copies {
                let predicate =
                    Predicate::Capability(ty, Capability::Copy, CapabilityCause::Argument);
                proof.predicate(typed, predicate, true, body);
            }
        }
        if let Some(annotations) = self.annotations.get(&body) {
            for &(_, site, ty) in &typed.contracts.annotations[annotations.clone()] {
                proof.well_formed(typed, ty, false, site);
            }
        }
        if let Some(uses) = self.uses.get(&body) {
            for &(_, site, predicate) in &typed.contracts.uses[uses.clone()] {
                proof.predicate(typed, predicate, false, site);
            }
        }
        for &(site, predicate) in self.closure_requirements.get(&body).into_iter().flatten() {
            proof.predicate(typed, predicate, false, site);
        }
        if typed
            .contracts
            .conditional_copies
            .as_ref()
            .is_some_and(|all| all.contains_key(&body))
        {
            self.import_copy_bounds(typed, proof, facts);
        }
        proof.facts(typed, facts, body);
        if let Some(equalities) = self.capture_equalities.get(&body) {
            proof.facts(typed, equalities, body);
        }
    }
    // A method can require T: 'a before passing an argument containing 'a
    // into a callback. The caller proves that obligation. A conditional
    // Copy inside the callback refers to the imported slot for the same 'a.
    fn import_copy_bounds(&self, typed: &TypedCrate, proof: &mut Proof, facts: &[RegionFact]) {
        let mut origins = HashMap::default();
        let mut parent = None;
        for &fact in facts {
            if let RegionFact::ClosureCapture {
                enclosing,
                slot,
                origin,
                ..
            } = fact
                && let region @ Region::Pending(_) = RegionFact::unpack_region(origin)
            {
                parent = Some(enclosing);
                origins.insert(
                    region,
                    Region::Bound {
                        depth: 0,
                        index: slot,
                    },
                );
            }
        }
        let Some(uses) = parent.and_then(|owner| self.uses.get(&owner)) else {
            return;
        };
        for &(_, site, predicate) in &typed.contracts.uses[uses.clone()] {
            if let Predicate::Type(ty, region) = predicate
                && let Some(&slot) = origins.get(&region)
                && matches!(typed.types.get(ty), Shape::Parameter(..))
            {
                proof.predicate(typed, Predicate::Type(ty, slot), true, site);
            }
        }
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn check_opaque_defining_body(
        &mut self,
        graph: &Graph,
        function: &super::super::super::Function,
        pending: Vec<Pending>,
        (region_start, use_start, annotation_start): (usize, usize, usize),
        work: &mut CaptureWork,
    ) -> Result<()> {
        let facts = &self.regions[region_start..];
        let proof = &mut work.proof;
        let body = function.body;
        let universals = self
            .contracts
            .body_universals
            .get(&function.def)
            .copied()
            .unwrap_or_else(|| binders(&self.types, function.signature));
        proof.start(universals, 1, facts);
        proof.signature(self, function.signature, function.def, body);
        inherit_closure_capabilities(self, proof, function.def, body);
        for &(_, site, ty) in &self.contracts.annotations[annotation_start..] {
            proof.well_formed(self, ty, false, site);
        }
        for &(_, site, predicate) in &self.contracts.uses[use_start..] {
            proof.predicate(self, predicate, false, site);
        }
        proof.facts(self, facts, body);
        let model = &mut work.model;
        model.plan_destruction =
            !self.aggregates.destructors.is_empty() || self.templates.contains_key(&function.def);
        let scratch = work
            .scratch
            .get_or_insert_with(|| Scratch::new(self.definitions.len()));
        self.build_function(graph, model, scratch, function)?;
        if model.reference_operation.is_some() {
            self.place_contracts(graph, model, proof, Some(&mut work.alignments))?;
        }
        let selected = proof.choose_opaque_captures(graph, self, &pending, &mut work.captures)?;
        proof.check_body(self, graph, function, facts)?;
        self.prove_capabilities(graph, model, proof, None)?;
        let mut ownership = Checks::new(graph, self, None);
        ownership.enable_borrow_checks();
        ownership.enable_destructor_checks();
        ownership.body(model, &model.bodies[0], &mut work.orders)?;
        work.loans.body(graph, self, model, proof, None)?;
        ownership.check_guard_aliases()?;
        if !model.bodies[0].has(Body::DESTRUCTION) && self.aggregates.destructors.is_empty() {
            let first_scalar = self.body_facts[function.facts as usize].scalars;
            let body = &model.bodies[0];
            if body.has(Body::IMAGINARY) {
                ownership.real_order(model, body, &mut work.orders);
            }
            self.captured_cfgs.get_or_insert_with(Box::default).insert(
                function.def,
                CapturedCfg {
                    model: Box::new(std::mem::take(model)),
                    first_scalar,
                    order: work.orders.as_slice().into(),
                },
            );
        } else {
            model.clear();
        }
        work.orders.clear();
        Self::commit_opaque_captures(
            &mut self.types,
            self.opaque_returns.as_deref_mut(),
            pending,
            selected,
            &mut work.substitute,
            &mut work.replacements,
        )
    }

    pub(in crate::names::types) fn close_opaque_captures(&mut self, graph: &Graph) -> Result<()> {
        let Some(returns) = self.opaque_returns.as_ref() else {
            return Ok(());
        };
        let mut pending = HashMap::<DefId, Vec<Pending>>::default();
        let mut walk = crate::names::types::regions::types::Walk::default();
        for opaque in &returns.declarations {
            let Some(hidden) = opaque.hidden.filter(|&ty| self.types.has_regions(ty)) else {
                continue;
            };
            let regions: Vec<_> = walk
                .summary(self, hidden)
                .free
                .iter()
                .copied()
                .filter(|region| matches!(region, Region::Pending(_)))
                .collect();
            if walk.exhausted {
                return Err(graph
                    .type_diagnostic(opaque.source, "opaque capture proof work budget exhausted"));
            }
            if !regions.is_empty() {
                let Shape::Opaque(id, _, captures, _) = self.types.get(opaque.application) else {
                    unreachable!();
                };
                pending.entry(id.owner).or_default().push(Pending {
                    id,
                    hidden,
                    captures,
                    source: opaque.source,
                    regions,
                });
            }
        }
        if pending.is_empty() {
            return Ok(());
        }
        drop(walk);

        // The body signature keeps its inferred regions for body checking.
        // The opaque declaration's storage template uses its chosen captures.
        let inputs = ContractInputs::new(self);
        let mut model = Model::default();
        let mut scratch = Scratch::new(self.definitions.len());
        let mut proof = Proof::default();
        let mut captures = CaptureProof::default();
        let mut alignments = Alignments::default();
        let mut substitute = Substituter::default();
        let mut replacements = HashMap::default();
        for function in &self.functions {
            let Some(pending) = pending.remove(&function.def) else {
                continue;
            };
            let facts = inputs.function(self, &mut proof, function);
            self.build_function(graph, &mut model, &mut scratch, function)?;
            if model.reference_operation.is_some() {
                self.place_contracts(graph, &model, &mut proof, None)?;
            }
            let selected = match proof.choose_opaque_captures(graph, self, &pending, &mut captures)
            {
                Ok(selected) => selected,
                Err(error) => {
                    // A failed storage choice can mask a failure in the
                    // source closure's independently checked result.
                    for capture in &pending {
                        let Shape::Closure(id, ..) = self.types.get(capture.hidden) else {
                            continue;
                        };
                        let closure = self
                            .closure_body(id.symbol())
                            .ok_or(crate::names::Missing("checked closure body"))?;
                        model.clear();
                        self.build_function(graph, &mut model, &mut scratch, closure)?;
                        self.prove_function_regions(
                            graph,
                            &mut model,
                            (closure, None),
                            &inputs,
                            &mut proof,
                            &mut alignments,
                        )?;
                    }
                    return Err(error);
                }
            };
            proof.check_body(self, graph, function, facts)?;
            model.clear();

            // This walk only reads the typed crate. Publish after the proof's
            // last use of its immutable borrow.
            Self::commit_opaque_captures(
                &mut self.types,
                self.opaque_returns.as_deref_mut(),
                pending,
                selected,
                &mut substitute,
                &mut replacements,
            )?;
        }
        debug_assert!(pending.is_empty());
        Ok(())
    }

    fn commit_opaque_captures(
        types: &mut Types,
        returns: Option<&mut crate::names::types::declarations::OpaqueReturns>,
        pending: Vec<Pending>,
        selected: &[Region],
        substitute: &mut Substituter,
        replacements: &mut HashMap<Region, Region>,
    ) -> Result<()> {
        let Some(returns) = returns else {
            if pending.is_empty() {
                return Ok(());
            }
            return Err(crate::names::Missing("opaque return table").into());
        };
        let mut selected = selected.iter().copied();
        for capture in pending {
            let template = opaque_capture_template(
                types,
                substitute,
                replacements,
                capture.hidden,
                capture.regions,
                &mut selected,
            );
            returns.get_mut(capture.id).hidden = Some(template);
        }
        debug_assert!(selected.next().is_none());
        Ok(())
    }

    pub(in crate::names::types) fn check_regions(&self, graph: &Graph) -> Result<Contracts> {
        self.pending_destruction_boundary(graph)?;
        let mut output = Contracts::default();
        self.prove_body_regions(graph, ContractOutput::Regions(&mut output))?;
        Ok(output)
    }

    pub(in crate::names::types) fn check_ownership(&self, graph: &Graph) -> Result<Ownership> {
        self.pending_destruction_boundary(graph)?;
        let mut inspector = Inspector::default();
        self.prove_body_regions(graph, ContractOutput::Ownership(&mut inspector))?;
        Ok(inspector.finish())
    }

    pub(in crate::names::types) fn check_loans(&self, graph: &Graph) -> Result<LoanInspection> {
        self.pending_destruction_boundary(graph)?;
        let mut output = LoanInspection::default();
        self.prove_body_regions(graph, ContractOutput::Loans(&mut output))?;
        Ok(output)
    }

    pub(in crate::names::types) fn check_constant_types(&self, graph: &Graph) -> Result<()> {
        self.prove_body_regions(graph, ContractOutput::ConstantTypes)
    }

    pub(in crate::names::types) fn check_constant_bodies(&mut self, graph: &Graph) -> Result<()> {
        let mut promotions = Vec::new();
        self.prove_body_regions(graph, ContractOutput::Constants(&mut promotions))?;
        promotions.sort_unstable_by_key(|&(owner, expression, _)| match owner {
            PromotionOwner::Definition(def) => (def, expression),
            PromotionOwner::Inline(_) => unreachable!(),
        });
        if !promotions.is_empty() {
            let data = self
                .data
                .as_mut()
                .ok_or(crate::names::Missing("constant data"))?;
            promotions.append(&mut data.inspected_promotions);
            data.inspected_promotions = promotions;
        }
        Ok(())
    }

    pub(in crate::names::types) fn check_inline_regions(
        &mut self,
        graph: &Graph,
        inspect: bool,
    ) -> Result<()> {
        let mut groups = HashMap::<Site, Vec<_>>::default();
        for entry in self.inline_body_sources() {
            let (owner, source, ty) = entry?;
            groups.entry(owner).or_default().push((source, ty));
        }
        if groups.is_empty() {
            return Ok(());
        }
        let inputs = ContractInputs::new(self);
        let mut work = InlineRegions {
            scratch: Scratch::new(self.definitions.len()),
            ..InlineRegions::default()
        };
        for function in self.functions.iter().chain(&self.closures) {
            if let Some(rows) = groups.remove(&function.body)
                && has_borrow_places(inputs.function(self, &mut work.proof, function))
            {
                work.bodies(
                    self,
                    graph,
                    (function.def, function.body, function.facts),
                    rows,
                    inspect,
                )?;
            }
        }
        for init in &self.initializers {
            if let Some(rows) = groups.remove(&init.value)
                && has_borrow_places(inputs.initializer(self, &mut work.proof, init))
            {
                work.bodies(
                    self,
                    graph,
                    (init.def, init.value, init.facts),
                    rows,
                    inspect,
                )?;
            }
        }
        work.promotions
            .sort_unstable_by_key(|&(owner, expression, _)| match owner {
                PromotionOwner::Inline(site) => (site_key(site), expression),
                PromotionOwner::Definition(_) => unreachable!(),
            });
        if let Some(data) = &mut self.data {
            data.inspected_promotions = work.promotions;
        }
        Ok(())
    }

    fn prove_body_regions(&self, graph: &Graph, mut output: ContractOutput<'_>) -> Result<()> {
        let mut proof = Proof::default();
        let mut model = Model::default();
        let mut scratch = Scratch::new(self.definitions.len());
        let mut alignments = Alignments::default();
        let mut ownership = Checks::new(graph, self, None);
        let mut orders = Vec::new();
        let mut loans = Verifier::default();
        let inspect_loans = !matches!(output, ContractOutput::Regions(_));
        if inspect_loans {
            ownership.enable_borrow_checks();
        }
        let inputs = ContractInputs::new(self);
        let mut cleanup = None;
        let closures = match output {
            ContractOutput::Constants(_)
            | ContractOutput::Loans(_)
            | ContractOutput::Ownership(_) => self.closures.as_slice(),
            ContractOutput::Regions(_) | ContractOutput::ConstantTypes => &[],
        };
        let check_constants = matches!(
            output,
            ContractOutput::Constants(_) | ContractOutput::ConstantTypes
        );
        let mut finish_body = |model: &mut Model,
                               proof: &mut Proof,
                               (body, initializer): (Site, bool),
                               output: &mut ContractOutput<'_>|
         -> Result<()> {
            if model.plan_destruction {
                ownership.enable_destructor_checks();
            }
            match output {
                ContractOutput::Regions(out) => {
                    if initializer {
                        proof.finish_initializer(self, graph, out, body)?;
                    } else {
                        proof.finish(graph, out, body)?;
                    }
                    proof.prove_capabilities(self, graph, body, [])?;
                }
                ContractOutput::Ownership(_)
                | ContractOutput::Loans(_)
                | ContractOutput::Constants(_)
                | ContractOutput::ConstantTypes => {
                    if initializer {
                        proof.check_initializer(self, graph, body)?;
                    } else {
                        proof.check(graph, body)?;
                    }
                    self.prove_capabilities(graph, model, proof, None)?;
                    ownership.body(model, &model.bodies[0], &mut orders)?;
                    if model.bodies[0].has(Body::DESTRUCTION) {
                        let cleanup = cleanup.get_or_insert_with(Box::<SourceCleanup>::default);
                        cleanup.check(graph, self, model, &ownership)?;
                    }
                    loans.body(graph, self, model, proof, output.loan_inspection())?;
                    ownership.check_guard_aliases()?;
                    if let ContractOutput::Ownership(inspector) = output {
                        inspector.record(&mut ownership, model, &mut orders)?;
                    }
                    self.inspect_body_promotions(model, output)?;
                    orders.clear();
                }
            }
            model.clear();
            Ok(())
        };
        for function in self.functions.iter().chain(closures) {
            let body = function.body;
            model.plan_destruction = check_constants && graph.is_const_function(function.source);
            if matches!(output, ContractOutput::ConstantTypes) && !model.plan_destruction {
                continue;
            }
            let facts = inputs.function(self, &mut proof, function);
            if inspect_loans || has_borrow_places(facts) {
                self.build_function(graph, &mut model, &mut scratch, function)?;
                self.place_contracts(graph, &model, &mut proof, Some(&mut alignments))?;
            }
            finish_body(&mut model, &mut proof, (body, false), &mut output)?;
        }
        for init in &self.initializers {
            let body = init.value;
            model.plan_destruction = check_constants && self.check_initializer_destruction(init);
            let facts = inputs.initializer(self, &mut proof, init);
            if inspect_loans || has_borrow_places(facts) {
                self.build_initializer(graph, &mut model, &mut scratch, init)?;
                self.place_contracts(graph, &model, &mut proof, Some(&mut alignments))?;
            }
            finish_body(&mut model, &mut proof, (body, true), &mut output)?;
        }
        self.prove_constructor_regions(graph, &mut output, &mut proof)?;
        // The ownership view includes constructor bodies in type order.
        // Their signatures were proved above, separately from ordinary functions.
        if let ContractOutput::Ownership(inspector) = output {
            for &shape in &self.types.shapes {
                if let Shape::Item(def, signature, ..) = shape
                    && self.build_constructor(graph, &mut model, &mut scratch, def, signature)?
                {
                    ownership.body(&model, model.current_body()?, &mut orders)?;
                    inspector.record(&mut ownership, &model, &mut orders)?;
                    orders.clear();
                    model.clear();
                }
            }
        }
        Ok(())
    }

    fn prove_constructor_regions(
        &self,
        graph: &Graph,
        output: &mut ContractOutput<'_>,
        proof: &mut Proof,
    ) -> Result<()> {
        for &(def, signature) in &self.contracts.constructors {
            let (_, variant) = self.aggregates.constructors[&def];
            let source = self.aggregates.variants[variant as usize].source;
            proof.start(binders(&self.types, signature), 0, &[]);
            proof.signature(self, signature, def, source);
            match output {
                ContractOutput::Regions(out) => proof.finish(graph, out, source)?,
                ContractOutput::Loans(out) => {
                    proof.check(graph, source)?;
                    out.empty(source);
                }
                ContractOutput::Ownership(_)
                | ContractOutput::Constants(_)
                | ContractOutput::ConstantTypes => {
                    proof.check(graph, source)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn check_initializer_destruction(
        &self,
        init: &super::super::super::Initializer,
    ) -> bool {
        !self.aggregates.destructors.is_empty() || self.traits.constant_owner(init.def).is_some()
    }

    fn inspect_body_promotions(
        &self,
        model: &Model,
        output: &mut ContractOutput<'_>,
    ) -> Result<()> {
        if let ContractOutput::Constants(out) = output {
            let body = model.current_body()?;
            self.record_promotions(model, PromotionOwner::Definition(body.def), out)?;
        }
        Ok(())
    }

    fn record_promotions(
        &self,
        model: &Model,
        owner: PromotionOwner,
        output: &mut Vec<(PromotionOwner, u32, TypedValue)>,
    ) -> Result<()> {
        let Some(data) = &self.data else {
            return Ok(());
        };
        let body = model.current_body()?;
        for (&id, &backing) in &model.promoted_temporaries {
            let value = match backing {
                PromotedTemporary::Local(site) => {
                    data.promoted(body.def, site).map(|(_, value)| value)
                }
                PromotedTemporary::Imported(inline) => data
                    .imported_inline
                    .as_ref()
                    .and_then(|values| values.get(&(body.def, inline)))
                    .copied(),
            };
            if let Some(value) = value {
                let offset = id
                    .checked_sub(body.values.first())
                    .and_then(|index| u32::try_from(index).ok())
                    .ok_or(crate::names::Missing("body-relative promoted value index"))?;
                output.push((owner, offset, value));
            }
        }
        Ok(())
    }

    pub(super) fn prove_function_regions(
        &self,
        graph: &Graph,
        model: &mut Model,
        (function, instance): (&super::super::super::Function, Option<&Instance>),
        inputs: &ContractInputs,
        proof: &mut Proof,
        alignments: &mut Alignments,
    ) -> Result<()> {
        if model.reference_operation.is_some() || inputs.has_function_contract(self, function) {
            let facts = inputs.function(self, proof, function);
            if model.reference_operation.is_some() {
                self.place_contracts(graph, model, proof, Some(alignments))?;
            }
            self.require_copy_reads(model, proof, instance)?;
            proof.check_body(self, graph, function, facts)?;
            self.prove_capabilities(graph, model, proof, instance)?;
        }
        Ok(())
    }

    // Selection ignores lifetimes when classifying a read. Prove the
    // selected impl's conditions where the place is read by value, not
    // when its type is only mentioned, borrowed or destructured.
    fn require_copy_reads(
        &self,
        model: &Model,
        proof: &mut Proof,
        instance: Option<&Instance>,
    ) -> Result<()> {
        let body = model.current_body()?;
        let Some(candidates) = self
            .contracts
            .conditional_copies
            .as_ref()
            .and_then(|all| all.get(&body.source))
        else {
            return Ok(());
        };
        let mut reads = HashMap::default();
        for statement in &model.statements[model.statement_start..] {
            if let Instruction::Eval(id) = statement.kind {
                let value = model.value(body, id);
                if matches!(
                    value.kind,
                    Rvalue::Read(Place::Local(_) | Place::Projection(_), ReadKind::Move)
                ) {
                    reads
                        .entry(value.ty)
                        .or_insert(body.source.child(statement.source));
                }
            }
        }
        for candidate in candidates {
            let ty = instance.map_or(candidate.ty, |instance| instance.ty(candidate.ty));
            if let Some(&site) = reads.get(&ty) {
                for &predicate in &candidate.regions {
                    proof.predicate(self, predicate, false, site);
                }
            }
        }
        Ok(())
    }

    pub(super) fn prove_capabilities(
        &self,
        graph: &Graph,
        model: &mut Model,
        proof: &mut Proof,
        instance: Option<&Instance>,
    ) -> Result<()> {
        let body = model.current_body()?;
        proof.retain_conditional_copies(self, graph, body.source, instance)?;
        let body_values = body.values.indices();
        let values = &model.values[body_values.clone()];
        let moves = values.iter().filter_map(|value| {
            matches!(value.kind, Rvalue::Read(_, ReadKind::Move)).then_some(value.ty)
        });
        let storage = model
            .locals(body)
            .iter()
            .map(|local| local.ty)
            .chain(values.iter().map(|value| value.ty))
            .chain(
                model.projections[body.projections.indices()]
                    .iter()
                    .map(|place| place.ty),
            );
        let drop_candidates = model
            .plan_destruction
            .then_some(storage.filter(|&ty| self.types.storage_needs_drop(ty)));
        let copies = proof.prove_capabilities(
            self,
            graph,
            body.source,
            moves.chain(drop_candidates.into_iter().flatten()),
        )?;
        model.apply_scoped_copies(body_values, copies);
        Ok(())
    }

    pub(in crate::names::types::ir) fn place_contracts(
        &self,
        graph: &Graph,
        model: &Model,
        proof: &mut Proof,
        alignments: Option<&mut Alignments>,
    ) -> Result<()> {
        self.place_contracts_with_storage(graph, model, proof, alignments, false)
    }

    pub(in crate::names::types::ir) fn place_contracts_with_storage(
        &self,
        graph: &Graph,
        model: &Model,
        proof: &mut Proof,
        mut alignments: Option<&mut Alignments>,
        const_owned_backing: bool,
    ) -> Result<()> {
        let body = model.current_body()?;
        for statement in &model.statements[model.statement_start..] {
            let site = body.source.child(statement.source);
            if let Instruction::Eval(id) = statement.kind {
                let value = model.value(body, id);
                if let Rvalue::Borrow(place, kind) = value.kind
                    && let Shape::Reference(_, region, referent) = self.types.get(value.ty)
                {
                    if const_owned_backing && body.owns_const_temporary(place, kind) {
                        continue;
                    }
                    let packing = self.borrow_contract(model, body, proof, place, region, site);
                    if packing != u32::MAX
                        && let Some(alignments) = alignments.as_deref_mut()
                        && alignments.get(&self.types, &self.aggregates, graph, referent, |id| {
                            self.aggregates.discriminant(id)
                        })? > packing
                    {
                        return Err(
                            graph.type_diagnostic(site, "reference to an unaligned packed field")
                        );
                    }
                }
            }
        }
        Ok(())
    }

    fn borrow_contract(
        &self,
        model: &Model,
        body: &Body,
        proof: &mut Proof,
        mut place: Place,
        region: crate::names::types::Region,
        site: Site,
    ) -> u32 {
        use crate::names::types::Region;
        let mut through_reference = false;
        let mut packing = u32::MAX;
        while let Place::Projection(id) = place {
            let p = model.projection(body, id);
            match p.kind {
                // The pointer slot does not bound a reference created
                // through its raw address. Any safe dereferences between
                // the raw pointer and the borrowed place still do.
                ProjectionKind::Dereference { raw: true, .. } => return packing,
                ProjectionKind::Dereference {
                    region: bound,
                    mutable,
                    ..
                } => {
                    proof.provenance(Some(bound), region, site);
                    through_reference = true;
                    if !mutable {
                        break;
                    }
                }
                ProjectionKind::Field { owner, .. } if !through_reference => {
                    if let Shape::Aggregate(_, nominal, _, _) = self.types.get(owner) {
                        let packed = self.aggregates.nominals[nominal as usize].repr.packed;
                        if packed != 0 {
                            packing = packing.min(packed);
                        }
                    }
                }
                _ => {}
            }
            place = p.base;
        }
        if through_reference {
            return packing;
        }
        let bound = match place {
            Place::Static(_) => Some(Region::Static),
            Place::Temporary(id)
                if model
                    .promoted_temporaries
                    .contains_key(&(body.values.first() + id.index())) =>
            {
                Some(Region::Static)
            }
            _ => None,
        };
        proof.provenance(bound, region, site);
        packing
    }
}

#[derive(Default)]
struct InlineRegions {
    scratch: Scratch,
    model: Model,
    proof: Proof,
    alignments: Alignments,
    promotions: Vec<(PromotionOwner, u32, TypedValue)>,
}

impl InlineRegions {
    fn bodies(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        (def, owner, facts): (DefId, Site, u32),
        rows: Vec<(Site, TypeId)>,
        inspect: bool,
    ) -> Result<()> {
        self.scratch.facts.load(typed, facts);
        for (source, ty) in rows {
            let mut builder = Builder::new(
                graph,
                typed,
                &mut self.model,
                &mut self.scratch,
                def,
                source,
                ty,
                BodyKind::Initializer(InitializerKind::Const),
                None,
            )?;
            builder.root.expand_inline = true;
            builder.finish()?;
            // An inline constant can return a closure only if the
            // environment survives the constant's local storage.
            if let Shape::Closure(_, _, _, environment) = typed.types.get(ty) {
                self.proof
                    .require_retained_borrows(typed, environment, source);
            }
            typed.place_contracts(
                graph,
                &self.model,
                &mut self.proof,
                Some(&mut self.alignments),
            )?;
            if inspect {
                typed.record_promotions(
                    &self.model,
                    PromotionOwner::Inline(source),
                    &mut self.promotions,
                )?;
            }
            self.model.clear();
        }
        self.proof.check(graph, owner)
    }
}

#[derive(Default)]
pub(super) struct SourceCleanup {
    planner: destruction::Planner,
    layout: crate::names::types::layout::LayoutWork,
    recipes: destruction::Recipes,
}

impl SourceCleanup {
    pub(super) fn check(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        model: &mut Model,
        checks: &Checks<'_>,
    ) -> Result<()> {
        let body = &model.bodies[0];
        let candidates = model
            .locals(body)
            .iter()
            .map(|local| local.ty)
            .chain(
                model.values[body.values.indices()]
                    .iter()
                    .map(|value| value.ty),
            )
            .chain(
                model.projections[body.projections.indices()]
                    .iter()
                    .map(|place| place.ty),
            );
        self.layout.prepare_destruction_roots(
            typed,
            graph,
            candidates.filter(|&ty| typed.types.storage_needs_drop(ty)),
        )?;
        self.planner.prepare(
            graph,
            typed,
            &self.layout.layouts,
            model,
            &mut self.recipes,
            checks.move_paths(),
        )
    }
}

enum ContractOutput<'a> {
    Regions(&'a mut Contracts),
    Ownership(&'a mut Inspector),
    Loans(&'a mut LoanInspection),
    ConstantTypes,
    Constants(&'a mut Vec<(PromotionOwner, u32, TypedValue)>),
}

impl ContractOutput<'_> {
    fn loan_inspection(&mut self) -> Option<&mut LoanInspection> {
        match self {
            Self::Loans(output) => Some(output),
            _ => None,
        }
    }
}

fn has_borrow_places(facts: &[RegionFact]) -> bool {
    use crate::names::types::{RegionCoercion, RegionOrigin};
    facts.iter().any(|fact| {
        matches!(
            fact,
            RegionFact::Variable {
                origin: RegionOrigin::ExpressionBorrow | RegionOrigin::PatternBorrow,
                ..
            } | RegionFact::Coercion {
                kind: RegionCoercion::Reborrow,
                ..
            }
        )
    })
}

fn inherit_closure_capabilities(typed: &TypedCrate, proof: &mut Proof, def: DefId, body: Site) {
    let Some(&owner) = typed
        .closure_contract_owners
        .as_deref()
        .and_then(|owners| owners.get(&def))
    else {
        return;
    };
    let Some(implied) = typed.contracts.nominal_implied_types.get(&owner) else {
        return;
    };
    let Some(Shape::Item(_, signature, ..)) =
        typed.definitions[owner.index()].map(|item| typed.types.get(item))
    else {
        return;
    };
    let enclosing = typed
        .contracts
        .body_universals
        .get(&owner)
        .copied()
        .unwrap_or_else(|| binders(&typed.types, signature));
    let in_enclosing = |region| match region {
        Region::Static | Region::Erased => true,
        Region::Bound { depth: 0, index } => index < enclosing,
        _ => false,
    };
    let mut walk = None;
    for &predicate in implied {
        let Predicate::Capability(ty, _, _) = predicate else {
            continue;
        };
        let valid = !typed.types.has_regions(ty) || {
            let walk = walk.get_or_insert_with(crate::names::types::regions::types::Walk::default);
            !walk.any_free_region(typed, ty, |region| !in_enclosing(region)) && !walk.exhausted
        };
        if valid {
            proof.predicate(typed, predicate, true, body);
        }
    }
}

fn binders(types: &Types, signature: TypeId) -> u32 {
    let Shape::Function { binders, .. } = types.get(signature) else {
        unreachable!()
    };
    binders
}

fn grouped<T>(facts: &[(Site, Site, T)]) -> HashMap<Site, Range<usize>> {
    let mut ranges = HashMap::default();
    let mut first = 0;
    for group in facts.chunk_by(|a, b| a.0 == b.0) {
        let end = first + group.len();
        ranges.insert(group[0].0, first..end);
        first = end;
    }
    ranges
}

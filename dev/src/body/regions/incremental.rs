//! Append-only semantic facts are consumed once, independently of defining-body order.
use super::{Contract, Contracts, Declarations, Kind, NodeKey, Obligation, Proof};
use crate::resolve::model::DefId;
use crate::sema::model::{AdjustmentKind, BodyRegionOrigin, Function, RegionEquality};
use crate::support::hash::HashMap;

#[derive(Default)]
struct Bucket {
    // Preserve the public contract order even when foreign bodies interleave.
    obligations: [Vec<Obligation>; 6],
    proofs: Vec<Proof>,
    /// Region log positions visited while reserved for proof evidence. A
    /// pattern proof published without gaps later reclassifies its reserved
    /// regions as inference variables, possibly after they were visited.
    reserved: Vec<usize>,
}

/// Retained completed contracts and cursors over the shared semantic fact streams.
#[derive(Default)]
pub struct Collector {
    library: Option<Box<Contract>>,
    cursor: Cursor,
    pending: HashMap<NodeKey, Bucket>,
    completed: HashMap<NodeKey, Contract>,
    consuming: HashMap<DefId, Contract>,
    creators: super::creator::Creators,
}
impl Collector {
    pub(crate) fn expression(
        &mut self,
        facts: &Declarations,
        source: NodeKey,
    ) -> Result<Contract, &'static str> {
        self.update(facts)?;
        let mut contract = Contract::constant(source);
        self.populate(facts, &mut contract)?;
        super::anonymous_header(facts, &mut contract, &mut self.creators)?;
        Ok(contract)
    }
    pub(crate) fn initializer(
        &mut self,
        facts: &Declarations,
        initializer: &crate::sema::model::Initializer,
    ) -> Result<Contract, &'static str> {
        self.update(facts)?;
        let mut contract = super::initializer_contract(facts, initializer)?;
        self.populate(facts, &mut contract)?;
        Ok(contract)
    }
    pub(crate) fn closure(
        &mut self,
        facts: &Declarations,
        closure: &crate::sema::closures::Body,
    ) -> Result<Contract, &'static str> {
        self.update(facts)?;
        let mut contract = super::closure_contract(facts, closure, &mut self.creators)?;
        self.populate(facts, &mut contract)?;
        Ok(contract)
    }
    /// Number of semantic facts visited, excluding fixed body-header construction.
    #[must_use]
    pub const fn observations(&self) -> usize {
        self.cursor.observations
    }

    /// Build one completed function's contract without scanning preceding facts again.
    /// # Errors
    /// Rejects missing bodies, inconsistent ownership and late additions to a sealed contract.
    pub fn function(
        &mut self,
        facts: &Declarations,
        function: &Function,
    ) -> Result<&Contract, &'static str> {
        if let Some(length) = facts.methods.length_definition(function.definition) {
            length.validate(facts, function)?;
            if self.library.is_none() {
                self.library = Some(Box::new(crate::body::length_methods::contract(
                    facts, function,
                )?));
            }
            let contract = self.library.as_deref().ok_or("missing library contract")?;
            if contract.key != super::super::ir::BodyKey::Declaration(function.definition)
                || contract.signature != Some(function.signature)
            {
                return Err("cached library original changed declaration identity");
            }
            return Ok(contract);
        }
        self.update(facts)?;
        let source = function
            .body
            .ok_or("lifetime contract requires a function body")?;
        let (primary, consuming) = facts
            .lending_family_functions(*function)
            .map_or((*function, None), |(base, alternative)| {
                (base, Some(alternative))
            });
        if !self.completed.contains_key(&source) {
            self.complete_function(facts, source, primary, consuming)?;
        }
        if primary.definition != function.definition {
            return self
                .consuming
                .get(&function.definition)
                .ok_or("completed consuming lifetime contract disappeared");
        }
        self.completed
            .get(&source)
            .ok_or("completed lifetime contract disappeared")
    }

    fn complete_function(
        &mut self,
        facts: &Declarations,
        source: NodeKey,
        primary: Function,
        consuming: Option<Function>,
    ) -> Result<(), &'static str> {
        let mut contract = super::function_contract(facts, &primary, source, &mut self.creators)?;
        self.populate(facts, &mut contract)?;
        if let Some(consuming) = consuming {
            let mut alternative =
                super::function_contract(facts, &consuming, source, &mut self.creators)?;
            super::output_interface(facts, &mut alternative)?;
            super::carry_async_source_facts(facts, &contract, &mut alternative)?;
            super::append_function_obligations(facts, consuming.definition, &mut alternative)?;
            self.consuming.insert(consuming.definition, alternative);
        }
        super::append_function_obligations(facts, primary.definition, &mut contract)?;
        self.completed.insert(source, contract);
        Ok(())
    }

    /// Finish in declaration order, reusing every previously built contract.
    /// # Errors
    /// Rejects missing/duplicate owners, late facts and invalid declaration contracts.
    pub fn finish(self, facts: &Declarations) -> Result<Contracts<'_>, &'static str> {
        self.finish_except(facts, |_| false)
    }
    /// Like `finish`, dropping the facts of every nested body for which
    /// `dropped` holds and that has no owner: one inside a bring-up stub whose
    /// body did not type, which proves nothing.
    pub(crate) fn finish_except(
        mut self,
        facts: &Declarations,
        dropped: impl Fn(NodeKey) -> bool,
    ) -> Result<Contracts<'_>, &'static str> {
        self.update(facts)?;
        let mut bodies = Vec::new();
        let mut index = HashMap::default();
        for function in &facts.functions {
            if let Some(source) = function.body {
                if let Some(contract) = self.consuming.remove(&function.definition) {
                    bodies.push(contract);
                    continue;
                }
                self.function(facts, function)?;
                let contract = self
                    .completed
                    .remove(&source)
                    .ok_or("missing completed function contract")?;
                index.insert(source, bodies.len());
                bodies.push(contract);
            }
        }
        for closure in facts.closures.all() {
            if facts.registered_lending_original(closure) {
                continue;
            }
            let mut contract = super::closure_contract(facts, closure, &mut self.creators)?;
            self.populate(facts, &mut contract)?;
            if index
                .insert(closure.semantic_source(), bodies.len())
                .is_some()
            {
                return Err("duplicate closure lifetime owner");
            }
            bodies.push(contract);
        }
        for initializer in &facts.initializers {
            let mut contract = super::initializer_contract(facts, initializer)?;
            self.populate(facts, &mut contract)?;
            index.insert(initializer.semantic_source(), bodies.len());
            bodies.push(contract);
        }
        for (source, _) in facts.constant_bodies() {
            if index.insert(source, bodies.len()).is_some() {
                return Err("duplicate anonymous constant lifetime owner");
            }
            let mut contract = Contract::constant(source);
            self.populate(facts, &mut contract)?;
            super::anonymous_header(facts, &mut contract, &mut self.creators)?;
            bodies.push(contract);
        }
        for (source, generator) in facts.generator_blocks() {
            if index.insert(source, bodies.len()).is_some() {
                return Err("duplicate generator lifetime owner");
            }
            let mut contract = super::generator_contract(facts, source, generator)?;
            self.populate(facts, &mut contract)?;
            bodies.push(contract);
        }
        let start = bodies.len();
        super::constructors(facts, &mut bodies, &mut index)?;
        for contract in &mut bodies[start..] {
            self.populate(facts, contract)?;
        }
        self.pending.retain(|&body, _| !dropped(body));
        if !self.pending.is_empty() || !self.completed.is_empty() || !self.consuming.is_empty() {
            return Err("lifetime obligation has no body owner");
        }
        for source in facts.generics.builtin_requirements.keys() {
            if !index.contains_key(source) {
                return Err("builtin requirement has no body contract");
            }
        }
        if let Some(length) = facts.methods.demanded_length() {
            let function = facts
                .function_indices
                .get(&length.definition)
                .and_then(|&i| facts.functions.get(i))
                .ok_or("missing registered library function")?;
            self.function(facts, function)?;
            let contract = self
                .library
                .take()
                .ok_or("missing retained library contract")?;
            bodies.push(*contract);
        }
        Ok(Contracts {
            bodies,
            callables: &facts.lifetimes.callables,
            nominal_requirements: &facts.lifetimes.nominal_requirements,
        })
    }

    fn populate(
        &mut self,
        facts: &Declarations,
        contract: &mut Contract,
    ) -> Result<(), &'static str> {
        let source = contract
            .source
            .source()
            .ok_or("source collector cannot populate an imported contract")?;
        super::output_interface(facts, contract)?;
        if let Some(mut bucket) = self.pending.remove(&source) {
            for &position in &bucket.reserved {
                let Some(allocated) = facts.body_regions.log().get(position) else {
                    continue;
                };
                let origin = allocated.region.origin;
                if !matches!(origin, BodyRegionOrigin::QuantifiedProof) {
                    bucket.obligations[0].push(Obligation {
                        source: allocated.region.source.into(),
                        kind: variable(allocated.id, origin),
                    });
                }
            }
            contract
                .obligations
                .extend(bucket.obligations.into_iter().flatten());
            contract.proofs = bucket.proofs;
        }
        if let Some(requirements) = facts.generics.builtin_requirements.get(&source) {
            super::BuiltinRequirements::replace_source(&mut contract.builtins, requirements);
        }
        Ok(())
    }

    fn update(&mut self, facts: &Declarations) -> Result<(), &'static str> {
        self.cursor.visit(facts, |body, source, fact| {
            if self.completed.contains_key(&body) {
                // An instance's source caller reserves proof identities in its
                // original's numbering unit after that contract is sealed. The
                // instance keeps their proof; the sealed contract gains nothing.
                if matches!(fact, Fact::Reserved(_)) {
                    return Ok(());
                }
                return Err("completed lifetime contract received additional facts");
            }
            let bucket = self.pending.entry(body).or_default();
            match fact {
                Fact::Obligation(order, kind) => {
                    bucket.obligations[order].push(Obligation {
                        source: source.into(),
                        kind,
                    });
                }
                Fact::Proof(proof) => bucket.proofs.push(Proof::from_source(proof)),
                Fact::Reserved(position) => bucket.reserved.push(position),
            }
            Ok(())
        })
    }
}

#[cfg(test)]
#[path = "../../../tests/invariants/sealed_contracts.rs"]
mod tests;

pub(super) enum Fact<'a> {
    Obligation(usize, Kind),
    Proof(&'a crate::sema::model::LifetimeProof),
    /// A region log position reserved for proof evidence when visited.
    Reserved(usize),
}
fn variable(id: crate::types::RegionId, origin: BodyRegionOrigin) -> Kind {
    Kind::Variable {
        id,
        needs_provenance: matches!(
            origin,
            BodyRegionOrigin::ExpressionBorrow | BodyRegionOrigin::PatternBorrow
        ),
    }
}

fn equality_source(facts: &Declarations, value: RegionEquality) -> NodeKey {
    if !facts.closures.inputs.contains_key(&value.body) {
        return value.body;
    }
    // A generic input bridge can fail against its referent's type-outlives
    // requirement. Keep that reference node even inside a tuple annotation;
    // monomorphic input bridges retain the closure's original diagnostic site.
    [(value.left, value.right), (value.right, value.left)]
        .into_iter()
        .find_map(|(input, universal)| {
            let (0, _) = universal.bound_parts()? else {
                return None;
            };
            let input = facts.body_regions.get(value.body, input)?;
            let ty = facts.node(input.source)?.ty?;
            let crate::types::Kind::Reference { referent, .. } = facts.types.kind(ty)? else {
                return None;
            };
            (input.body == value.body
                && matches!(input.origin, BodyRegionOrigin::Annotation)
                && facts.types.contains_parameters(referent) == Some(true))
            .then_some(input.source)
        })
        .unwrap_or(value.body)
}

#[derive(Default)]
pub(super) struct Cursor {
    cursors: [usize; 7],
    observations: usize,
}
impl Cursor {
    fn frontier(&self, facts: &Declarations) -> Result<[usize; 7], &'static str> {
        let next = [
            facts.body_regions.log().len(),
            facts.region_equalities.len(),
            facts.outlives.len(),
            facts.coercions.len(),
            facts.well_formed.len(),
            facts.type_outlives.len(),
            facts.quantified_proofs.len(),
        ];
        if self
            .cursors
            .iter()
            .zip(next)
            .any(|(&before, after)| before > after)
        {
            return Err("semantic lifetime facts moved backwards");
        }
        Ok(next)
    }
    pub(super) fn visit(
        &mut self,
        facts: &Declarations,
        mut add: impl FnMut(NodeKey, NodeKey, Fact<'_>) -> Result<(), &'static str>,
    ) -> Result<(), &'static str> {
        let next = self.frontier(facts)?;
        let log = facts.body_regions.log();
        for (position, allocated) in log.iter().enumerate().skip(self.cursors[0]) {
            let value = &allocated.region;
            if matches!(value.origin, BodyRegionOrigin::QuantifiedProof) {
                add(value.body, value.source, Fact::Reserved(position))?;
            } else {
                add(
                    value.body,
                    value.source,
                    Fact::Obligation(0, variable(allocated.id, value.origin)),
                )?;
            }
        }
        for value in &facts.region_equalities[self.cursors[1]..] {
            add(
                value.body,
                equality_source(facts, *value),
                Fact::Obligation(1, Kind::Equality((value.left, value.right))),
            )?;
        }
        for value in &facts.outlives[self.cursors[2]..] {
            add(
                value.body,
                value.source,
                Fact::Obligation(2, Kind::Outlives((value.longer, value.shorter))),
            )?;
        }
        for value in &facts.coercions[self.cursors[3]..] {
            add(
                value.body,
                value.source,
                Fact::Obligation(
                    3,
                    Kind::Coercion {
                        actual: value.actual,
                        expected: value.expected,
                        unsize: value.kind == AdjustmentKind::ArrayToSlice,
                        reference: value.reference,
                    },
                ),
            )?;
        }
        for value in &facts.well_formed[self.cursors[4]..] {
            add(
                value.body,
                value.source,
                Fact::Obligation(4, Kind::WellFormed(value.ty)),
            )?;
        }
        for value in &facts.type_outlives[self.cursors[5]..] {
            add(
                value.body,
                value.source,
                Fact::Obligation(
                    5,
                    Kind::TypeOutlives {
                        ty: value.ty,
                        shorter: value.shorter,
                    },
                ),
            )?;
        }
        for value in &facts.quantified_proofs[self.cursors[6]..] {
            add(
                value.body,
                value.evidence.source,
                Fact::Proof(&value.evidence),
            )?;
        }
        self.observations += self
            .cursors
            .iter()
            .zip(next)
            .map(|(&before, after)| after - before)
            .sum::<usize>();
        self.cursors = next;
        Ok(())
    }
}

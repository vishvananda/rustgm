use super::{
    Adjustment, BodyScratch, Checker, DefId, FactOffsets, HashMap, Missing, NodeLink, Operation,
    Predicate, RegionFact, Result, Scalar, Site, Terms, TypeId, TypedCrate, closure, ir, patterns,
};
use crate::fasthash::HashSet;
use crate::names::types::store::OpaqueId;

#[derive(Default)]
pub(in crate::names::types) struct Readiness {
    outer: usize,
    owners: Option<HashMap<DefId, usize>>,
    active: HashSet<usize>,
    completed: HashMap<usize, Completed>,
    spare: Option<Box<BodyScratch>>,
    captures: Option<Box<ir::CaptureWork>>,
}

pub(super) struct Starts {
    facts: FactOffsets,
    regions: usize,
    uses: usize,
    annotations: usize,
    promotions: usize,
    patterns: patterns::BodyPatternStart,
}

struct Completed {
    links: Vec<(Site, NodeLink)>,
    scalars: Vec<Scalar>,
    operations: Vec<(Site, Operation<TypeId>)>,
    adjustments: Vec<(Site, Adjustment<TypeId>, TypeId)>,
    regions: Vec<RegionFact>,
    uses: Vec<(Site, Site, Predicate)>,
    annotations: Vec<(Site, Site, TypeId)>,
    promotions: Vec<(u32, Site)>,
    patterns: patterns::BodyPatterns,
    transfer: bool,
    closures: Option<Box<(Terms, Vec<closure::Pending>)>>,
}

impl Starts {
    fn new(typed: &TypedCrate) -> Result<Self> {
        Ok(Self {
            facts: typed.fact_offsets()?,
            regions: typed.regions.len(),
            uses: typed.contracts.uses.len(),
            annotations: typed.contracts.annotations.len(),
            promotions: typed.contracts.promotion_inputs.len(),
            patterns: patterns::BodyPatternStart::new(&typed.patterns),
        })
    }

    fn take(self, typed: &mut TypedCrate, transfer: bool) -> Completed {
        Completed {
            links: typed.links.split_off(self.facts.links as usize),
            scalars: typed.scalars.split_off(self.facts.scalars as usize),
            operations: typed.operations.split_off(self.facts.operations as usize),
            adjustments: typed.adjustments.split_off(self.facts.adjustments as usize),
            regions: typed.regions.split_off(self.regions),
            uses: typed.contracts.uses.split_off(self.uses),
            annotations: typed.contracts.annotations.split_off(self.annotations),
            promotions: typed.contracts.promotion_inputs.split_off(self.promotions),
            patterns: self.patterns.extract(&mut typed.patterns),
            transfer,
            closures: None,
        }
    }
}

impl Completed {
    fn publish(self, typed: &mut TypedCrate) -> Result<()> {
        typed.links.extend(self.links);
        typed.scalars.extend(self.scalars);
        typed.operations.extend(self.operations);
        typed.adjustments.extend(self.adjustments);
        typed.regions.extend(self.regions);
        typed.contracts.uses.extend(self.uses);
        typed.contracts.annotations.extend(self.annotations);
        let body = u32::try_from(typed.body_facts.len())?;
        typed
            .contracts
            .promotion_inputs
            .extend(self.promotions.into_iter().map(|(_, site)| (body, site)));
        self.patterns.publish(&mut typed.patterns);
        Ok(())
    }
}

impl Checker<'_> {
    pub(super) fn start_opaque_readiness(&mut self) {
        if self.for_lowir
            && self.typed.opaque_returns.is_some()
            && (self.graph.auto_markers.is_some() || self.features.traits.auto_traits)
        {
            self.opaque_readiness = Some(Box::default());
        }
    }

    pub(super) fn opaque_body_start(&self, owner: DefId) -> Result<Option<Starts>> {
        (self.opaque_readiness.is_some()
            && self
                .typed
                .opaque_returns
                .as_ref()
                .is_some_and(|returns| returns.contains_owner(owner)))
        .then(|| Starts::new(&self.typed))
        .transpose()
    }

    pub(super) fn close_defining_body(
        &mut self,
        index: usize,
        starts: &Starts,
        transfer: bool,
    ) -> Result<()> {
        let mut function = self.typed.functions[index];
        let mut work = self
            .opaque_readiness
            .as_mut()
            .ok_or(Missing("opaque type readiness state"))?
            .captures
            .take()
            .unwrap_or_default();
        let pending = work.pending(&self.typed, self.graph, function.def)?;
        if !pending.is_empty() {
            let mut patterns = starts.patterns.extract(&mut self.typed.patterns);
            patterns.exchange(&mut self.typed.patterns);
            self.prepare_capture_constant_patterns()?;
            self.complete_text_patterns()?;
            self.typed
                .patterns
                .classify_body(&self.typed.types, &self.typed.aggregates)?;
            self.check_coverage()?;
            self.typed.patterns.bindings.clear();
            self.typed.patterns.sort_sites(true);
            function.facts = u32::try_from(self.typed.body_facts.len())?;
            let end = self.typed.fact_offsets()?;
            self.typed.body_facts.extend([starts.facts, end]);
            self.prepare_capture_promotions(function, starts.facts, starts.promotions);
            let transfer = transfer
                && (!self.typed.aggregates.destructors.is_empty()
                    || !self.typed.templates.is_empty());
            if transfer {
                self.typed.transfer_bodies.push(function.facts);
            }
            self.typed.check_opaque_defining_body(
                self.graph,
                &function,
                pending,
                (starts.regions, starts.uses, starts.annotations),
                &mut work,
            )?;
            if transfer {
                self.typed.transfer_bodies.pop();
            }
            self.typed.body_facts.truncate(function.facts as usize);
            patterns.exchange(&mut self.typed.patterns);
            patterns.publish(&mut self.typed.patterns);
        }
        self.opaque_readiness
            .as_mut()
            .ok_or(Missing("opaque type readiness state"))?
            .captures = Some(work);
        Ok(())
    }

    pub(super) fn enter_opaque_body(&mut self, index: usize) {
        if let Some(readiness) = &mut self.opaque_readiness {
            readiness.outer = index;
        }
    }

    pub(super) fn leave_opaque_body(&mut self, index: usize) {
        if let Some(readiness) = &mut self.opaque_readiness {
            readiness.outer = index + 1;
        }
    }

    pub(super) fn restore_opaque_body(
        &mut self,
        index: usize,
        scratch: &mut BodyScratch,
    ) -> Result<bool> {
        let Some(readiness) = &mut self.opaque_readiness else {
            return Ok(false);
        };
        let Some(mut body) = readiness.completed.remove(&index) else {
            return Ok(false);
        };
        readiness.outer = index + 1;
        scratch.transfer_seen = body.transfer;
        if let Some(children) = body.closures.take() {
            (scratch.terms, scratch.pending_closures) = *children;
        }
        body.publish(&mut self.typed)?;
        Ok(true)
    }

    pub(in crate::names::types) fn require_opaque_body(
        &mut self,
        source: Site,
        id: OpaqueId,
    ) -> Result<bool> {
        let returns = self
            .typed
            .opaque_returns
            .as_ref()
            .ok_or(Missing("opaque return table"))?;
        if returns.get(id).trait_result {
            return Ok(false);
        }
        // Method selection and associated storage can still need a
        // callback's auto traits after body checking has closed its
        // queue. Only use a hidden type the producer already supplied.
        let Some(readiness) = &mut self.opaque_readiness else {
            return Ok(returns.get(id).hidden.is_some());
        };
        let owners = readiness.owners.get_or_insert_with(|| {
            let mut owners = HashMap::default();
            for (index, function) in self.typed.functions.iter().enumerate() {
                if returns.contains_owner(function.def) {
                    owners.insert(function.def, index);
                }
                for &alias in self.graph.defining_opaque_aliases(function.source) {
                    owners.entry(alias).or_insert(index);
                }
            }
            owners
        });
        let Some(&index) = owners.get(&id.owner) else {
            return Ok(false);
        };
        if index < readiness.outer || readiness.completed.contains_key(&index) {
            return Ok(true);
        }
        if index == readiness.outer || !readiness.active.insert(index) {
            return Err(self.error(source, "cycle in opaque hidden-type proof dependencies"));
        }
        // Ordinary chains run on the calling stack. Transfer the checker
        // exclusively to another stack on deeper chains so the live proof
        // and body scratch can stay where they are until the demand returns.
        if readiness.active.len() % 128 == 0 {
            let graph = self.graph;
            return std::thread::scope(|scope| {
                let worker = std::thread::Builder::new()
                    .stack_size(8 * 1024 * 1024)
                    .spawn_scoped(scope, || self.type_demanded_body(index))
                    .map_err(|err| {
                        graph.type_diagnostic(
                            source,
                            format!("opaque proof could not allocate a worker stack: {err}"),
                        )
                    })?;
                match worker.join() {
                    Ok(result) => result,
                    Err(payload) => std::panic::resume_unwind(payload),
                }
            });
        }
        self.type_demanded_body(index)
    }

    fn type_demanded_body(&mut self, index: usize) -> Result<bool> {
        let readiness = self
            .opaque_readiness
            .as_mut()
            .ok_or(Missing("opaque type readiness state"))?;
        let mut scratch = readiness.spare.take().unwrap_or_default();
        let starts = Starts::new(&self.typed)?;
        // A nested body publishes types and links used after the enclosing
        // trait probe has rolled back its inference transaction.
        self.typed.types.publication_revision += 1;
        let function = self.typed.functions[index];
        self.type_function_body(index, function, &mut scratch, starts.uses, false)?;
        self.close_defining_body(index, &starts, scratch.transfer_seen)?;
        let mut completed = starts.take(&mut self.typed, scratch.transfer_seen);
        if !scratch.pending_closures.is_empty() {
            completed.closures = Some(Box::new((
                std::mem::take(&mut scratch.terms),
                std::mem::take(&mut scratch.pending_closures),
            )));
        }
        let readiness = self
            .opaque_readiness
            .as_mut()
            .ok_or(Missing("opaque type readiness state"))?;
        readiness.active.remove(&index);
        readiness.completed.insert(index, completed);
        readiness.spare = Some(scratch);
        Ok(true)
    }
}

use crate::names::types::FactResult;
use std::ops::Deref;

use super::super::declarations::generics::ConstArgument;
use super::super::regions::Predicate;
use super::{
    Adjustment, Checker, ConstantRange, DefId, Evaluation, ExpansionError, FactOffsets, HashMap,
    HashSet, IntType, Key, Missing, NodeLink, Operation, Primitive, Range, Region, RegionFact,
    RegionOrigin, Result, Scalar, Shape, Site, Task, TypeId, TypedCrate, Types, Use, Value,
    control, enum_readiness, products, site_key, store,
};
use crate::names::ModuleId;
use crate::names::types::body::BodyScratch;

pub(super) enum Access<'a, 'g> {
    Read(&'a Checker<'g>),
    Complete(&'a mut Checker<'g>),
    Query(&'a mut Checker<'g>),
}

impl<'g> Deref for Access<'_, 'g> {
    type Target = Checker<'g>;

    fn deref(&self) -> &Self::Target {
        match self {
            Self::Read(checker) => checker,
            Self::Complete(checker) | Self::Query(checker) => checker,
        }
    }
}

#[derive(Default)]
pub(in crate::names::types) struct Queries {
    pub(super) facts: Facts,
    active: Vec<(Site, QueryKind)>,
    transient: Vec<(Key, ConstantRange)>,
    pending: Vec<(Key, Site)>,
    scratch: Vec<BodyScratch>,
    cache: Cache,
    header_argument_revision: u32,
    proof: super::super::regions::Proof,
    properties: super::super::layout::DependencyOrder,
    property_order: Vec<TypeId>,
    checked_argument_bodies: Option<Box<HashSet<Site>>>,
    after_initializers: Option<Box<HashMap<usize, Vec<ContractRange>>>>,
    referent_fields: Option<Box<ReferentFields>>,
    schemas: SchemaWalk,
    declared_function: bool,
}

#[derive(Default)]
struct ReferentFields {
    active: Option<ReferentFieldDemand>,
    prepared: HashMap<TypeId, Option<ReferentFieldDemand>>,
}

#[derive(Clone, Copy, Default)]
struct ReferentFieldDemand {
    initializer: Option<usize>,
    constructors_ready: bool,
}

impl ReferentFieldDemand {
    fn record(&mut self, index: usize) {
        self.initializer = Some(self.initializer.map_or(index, |earlier| earlier.max(index)));
    }
}

#[derive(Default)]
struct SchemaWalk {
    pending: Vec<(TypeId, usize)>,
    seen: HashSet<TypeId>,
    active_applications: HashMap<u32, u32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::types) enum QueryKind {
    Ordinary,
    Argument,
    AssociatedArgument(Option<usize>),
    AssociatedDeclaration,
    AssociatedBody,
    FunctionSignature,
    FunctionBody,
}

#[derive(Default)]
pub(super) struct Facts {
    pub(super) ranges: HashMap<Key, ConstantRange>,
    pub(super) scalars: Vec<Scalar>,
    pub(super) operations: Vec<(Site, Operation<TypeId>)>,
    pub(super) adjustments: Vec<(Site, Adjustment<TypeId>, TypeId)>,
    links: Vec<(Site, NodeLink)>,
    retained_links: HashMap<Key, Range<usize>>,
    contracts: QueryContracts,
}

#[derive(Default)]
struct QueryContracts {
    ranges: HashMap<Key, ContractRange>,
    regions: Vec<RegionFact>,
    uses: Vec<(Site, Site, super::super::regions::Predicate)>,
    annotations: Vec<(Site, Site, TypeId)>,
}

type ContractRange = (ContractOffsets, ContractOffsets);

#[derive(Clone, Copy, PartialEq, Eq)]
struct ContractOffsets {
    regions: usize,
    uses: usize,
    annotations: usize,
}

#[derive(Default)]
pub(super) struct Cache {
    variants: HashMap<u32, [u8; 16]>,
    initializers: HashMap<usize, Value>,
    products: products::Products,
    layouts: HashSet<TypeId>,
    alignments: super::super::layout::Alignments,
    scratch: EvaluationScratch,
    associated_values: Option<Box<super::associated::Values>>,
    inline: HashMap<Site, Value>,
}

#[derive(Default)]
struct EvaluationScratch {
    scalars: HashMap<Site, Scalar>,
    operations: HashMap<Site, Operation<TypeId>>,
    checked_roots: HashSet<Site>,
    tasks: Vec<Task>,
    values: Vec<Value>,
    syntax: Vec<(Site, Use)>,
    eligibility: Vec<(Key, Site)>,
    pattern_index: Option<Box<control::PatternIndex>>,
    enum_requirements: Option<Box<enum_readiness::Requirements>>,
}

impl Facts {
    fn offsets(&self) -> FactResult<FactOffsets> {
        FactOffsets::checked(
            self.links.len(),
            self.scalars.len(),
            self.operations.len(),
            self.adjustments.len(),
        )
    }

    fn capture(&mut self, key: Key, typed: &mut TypedCrate, start: FactOffsets) -> FactResult<()> {
        let offset = self.offsets()?;
        self.scalars
            .extend(typed.scalars.drain(start.scalars as usize..));
        self.operations
            .extend(typed.operations.drain(start.operations as usize..));
        self.adjustments
            .extend(typed.adjustments.drain(start.adjustments as usize..));
        if matches!(key, Key::Initializer(_) | Key::Function(_)) {
            self.links.extend(typed.links.drain(start.links as usize..));
            self.retained_links
                .insert(key, offset.links as usize..self.links.len());
        } else {
            typed.links.truncate(start.links as usize);
        }
        self.ranges
            .insert(key, ConstantRange::new(offset, self.offsets()?));
        Ok(())
    }

    fn replay(&self, key: Key, typed: &mut TypedCrate) -> bool {
        let Some(range) = self.ranges.get(&key) else {
            return false;
        };
        typed.scalars.extend_from_slice(
            &self.scalars[range.scalars.start as usize..range.scalars.end as usize],
        );
        typed.operations.extend_from_slice(
            &self.operations[range.operations.start as usize..range.operations.end as usize],
        );
        typed.adjustments.extend_from_slice(
            &self.adjustments[range.adjustments.start as usize..range.adjustments.end as usize],
        );
        if matches!(key, Key::Initializer(_) | Key::Function(_)) {
            typed
                .links
                .extend_from_slice(&self.links[self.retained_links[&key].clone()]);
        }
        self.contracts.replay(key, typed);
        true
    }
}

impl ContractOffsets {
    fn from_typed(typed: &TypedCrate) -> Self {
        Self {
            regions: typed.regions.len(),
            uses: typed.contracts.uses.len(),
            annotations: typed.contracts.annotations.len(),
        }
    }

    fn truncate(self, typed: &mut TypedCrate) {
        typed.regions.truncate(self.regions);
        typed.contracts.uses.truncate(self.uses);
        typed.contracts.annotations.truncate(self.annotations);
    }
}

impl QueryContracts {
    fn capture(&mut self, key: Key, typed: &mut TypedCrate, start: ContractOffsets) {
        let range = self.capture_range(typed, start, false);
        self.ranges.insert(key, range);
    }

    fn capture_range(
        &mut self,
        typed: &mut TypedCrate,
        start: ContractOffsets,
        checked_argument: bool,
    ) -> ContractRange {
        let first = self.offsets();
        self.regions.extend(
            typed
                .regions
                .drain(start.regions..)
                .filter(const_region_fact_pending),
        );
        if checked_argument {
            self.uses.extend(
                typed
                    .contracts
                    .uses
                    .drain(start.uses..)
                    .filter(const_argument_outlives),
            );
        } else {
            self.uses.extend(typed.contracts.uses.drain(start.uses..));
            self.annotations
                .extend(typed.contracts.annotations.drain(start.annotations..));
        }
        (first, self.offsets())
    }

    fn replay(&self, key: Key, typed: &mut TypedCrate) {
        if let Some(&range) = self.ranges.get(&key) {
            self.replay_range(range, typed);
        }
    }

    fn replay_range(&self, (start, end): ContractRange, typed: &mut TypedCrate) {
        typed
            .regions
            .extend_from_slice(&self.regions[start.regions..end.regions]);
        typed
            .contracts
            .uses
            .extend_from_slice(&self.uses[start.uses..end.uses]);
        typed
            .contracts
            .annotations
            .extend_from_slice(&self.annotations[start.annotations..end.annotations]);
    }

    fn offsets(&self) -> ContractOffsets {
        ContractOffsets {
            regions: self.regions.len(),
            uses: self.uses.len(),
            annotations: self.annotations.len(),
        }
    }
}

impl Queries {
    fn capture_dependent_argument(
        &mut self,
        initializer: usize,
        typed: &mut TypedCrate,
        offsets: ContractOffsets,
    ) {
        // The argument has already checked its executable and annotation
        // obligations. Retain the same evidence as an immediate argument.
        let (start, end) = self.facts.contracts.capture_range(typed, offsets, true);
        let ranges = self
            .after_initializers
            .get_or_insert_with(Box::default)
            .entry(initializer)
            .or_default();
        // Consecutive demands on the same initializer can replay together.
        if let Some((_, previous_end)) = ranges.last_mut().filter(|(_, end)| *end == start) {
            *previous_end = end;
        } else {
            ranges.push((start, end));
        }
    }
}

fn const_region_fact_pending(fact: &RegionFact) -> bool {
    !matches!(
        fact,
        RegionFact::Variable {
            origin: RegionOrigin::ConstantDeclarationProof,
            ..
        }
    )
}

fn const_argument_outlives(&(_, _, predicate): &(Site, Site, Predicate)) -> bool {
    matches!(predicate, Predicate::Region(..) | Predicate::Type(..))
}

impl Checker<'_> {
    fn const_queries(&mut self) -> &mut Queries {
        self.const_queries.get_or_insert_with(Box::default)
    }

    pub(in crate::names::types) fn require_const_type_properties(
        &mut self,
        ty: TypeId,
    ) -> Result<()> {
        self.require_const_type_properties_after_fields(ty, None)
    }

    pub(in crate::names::types) fn require_const_type_properties_after_fields(
        &mut self,
        ty: TypeId,
        before_projected_storage: Option<&mut dyn FnMut(&mut Types)>,
    ) -> Result<()> {
        if self.status.aggregate_properties_ready
            || !self.typed.types.has_aggregate_storage()
            || self.const_queries().properties.completed(ty)
        {
            return Ok(());
        }
        self.complete_const_schemas(ty, before_projected_storage)?;
        let queries = self
            .const_queries
            .as_mut()
            .ok_or(Missing("const queries"))?;
        let typed = &mut self.typed;
        if queries.properties.states.len() < typed.types.shapes.len() {
            queries
                .properties
                .states
                .resize(typed.types.shapes.len(), 0);
        }
        queries.properties.visit(
            &typed.types,
            &typed.aggregates,
            ty,
            |ty| {
                queries.property_order.push(ty);
                Ok(())
            },
            self.graph,
        )?;
        for ty in queries.property_order.drain(..) {
            super::super::layout::complete_nominal_properties(
                &mut typed.types,
                &typed.aggregates,
                self.graph,
                ty,
                true,
            )?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn require_const_schemas(&mut self, root: TypeId) -> Result<()> {
        self.complete_const_schemas(root, None)
    }

    fn complete_const_schemas(
        &mut self,
        root: TypeId,
        before_projected_storage: Option<&mut dyn FnMut(&mut Types)>,
    ) -> Result<()> {
        let mut walk = std::mem::take(&mut self.const_queries().schemas);
        let result = walk.complete(self, root, before_projected_storage);
        walk.pending.clear();
        walk.seen.clear();
        walk.active_applications.clear();
        self.const_queries().schemas = walk;
        result
    }

    pub(in crate::names::types) fn start_const_query(
        &mut self,
        source: Site,
        root: Site,
        kind: QueryKind,
    ) -> Result<()> {
        let active = &mut self.const_queries().active;
        if active.len() == 128 {
            return Err(self.error(source, "constant expression work budget exhausted"));
        }
        if let Some(index) = active.iter().position(|&(site, _)| site == root) {
            let argument = active[index + 1..].last().and_then(|&(site, kind)| {
                matches!(kind, QueryKind::Argument | QueryKind::AssociatedArgument(_))
                    .then_some(site)
            });
            let kind = active[index].1;
            return Err(self.const_query_cycle(source, root, kind, argument));
        }
        active.push((root, kind));
        Ok(())
    }

    fn const_query_cycle(
        &self,
        source: Site,
        root: Site,
        kind: QueryKind,
        argument: Option<Site>,
    ) -> ExpansionError {
        const DECLARATION: &str = "cycle in constant initializer declaration dependencies";
        match kind {
            QueryKind::AssociatedDeclaration | QueryKind::FunctionSignature => {
                self.error(source, DECLARATION)
            }
            QueryKind::AssociatedBody => {
                if let Some(argument) = argument.filter(|argument| {
                    argument.file == root.file
                        && self.span(root).start <= self.span(*argument).start
                        && self.span(*argument).end <= self.span(root).end
                }) {
                    self.error(argument, DECLARATION)
                } else {
                    self.error(source, "cycle in constant initializer body dependencies")
                }
            }
            _ => self.error(
                source,
                "cycle in enum discriminant or constant dependencies",
            ),
        }
    }

    pub(in crate::names::types) fn checking_associated_constant(&self) -> bool {
        self.const_queries.as_ref().is_some_and(|queries| {
            queries.active.iter().any(|&(_, kind)| {
                matches!(
                    kind,
                    QueryKind::AssociatedArgument(_)
                        | QueryKind::AssociatedDeclaration
                        | QueryKind::AssociatedBody
                )
            })
        })
    }

    pub(in crate::names::types) fn note_associated_constant_argument(&mut self) {
        if let Some((_, kind @ QueryKind::Argument)) = self.const_queries().active.last_mut() {
            *kind = QueryKind::AssociatedArgument(None);
        }
    }

    pub(in crate::names::types) fn const_argument_header_revision(&self) -> u32 {
        self.const_queries
            .as_ref()
            .map_or(0, |queries| queries.header_argument_revision)
    }

    pub(in crate::names::types) fn nested_header_const_argument(&self) -> bool {
        self.demanding_trait_header()
            && self.const_queries.as_ref().is_some_and(|queries| {
                matches!(
                    &queries.active[..],
                    [
                        ..,
                        (_, QueryKind::Argument | QueryKind::AssociatedArgument(_)),
                        (_, QueryKind::Argument | QueryKind::AssociatedArgument(_))
                    ]
                )
            })
    }

    pub(in crate::names::types) fn note_nested_header_const_argument(&mut self) {
        self.const_queries().header_argument_revision += 1;
    }

    pub(in crate::names::types) fn retain_const_argument_quantifiers(
        &mut self,
        source: Site,
        lifetimes: &[Region],
    ) {
        let Some(&(body, QueryKind::Argument | QueryKind::AssociatedArgument(_))) =
            self.const_queries().active.last()
        else {
            return;
        };
        let evidence = self
            .typed
            .contracts
            .const_arguments
            .get_or_insert_with(Box::default);
        evidence.facts.extend(
            lifetimes
                .iter()
                .copied()
                .map(|region| RegionFact::Variable {
                    body,
                    source,
                    region,
                    origin: RegionOrigin::QuantifiedProof,
                }),
        );
    }

    pub(in crate::names::types) fn retain_const_argument_after_initializer(
        &mut self,
        selected: DefId,
    ) {
        let Ok(index) = self
            .typed
            .initializers
            .binary_search_by_key(&selected, |init| init.def)
        else {
            return;
        };
        self.retain_const_argument_after(index);
    }

    fn retain_const_argument_after(&mut self, index: usize) {
        if let Some((_, kind @ QueryKind::Argument)) = self.const_queries().active.last_mut() {
            *kind = QueryKind::AssociatedArgument(Some(index));
        } else if let Some((_, QueryKind::AssociatedArgument(dependency))) =
            self.const_queries().active.last_mut()
        {
            *dependency = Some(dependency.map_or(index, |earlier| earlier.max(index)));
        }
    }

    pub(in crate::names::types) fn require_const_referent_fields(
        &mut self,
        site: Site,
        referent: TypeId,
    ) -> Result<bool> {
        let Shape::Aggregate(_, nominal, regions, store::List::EMPTY) =
            self.typed.types.get(referent)
        else {
            return Ok(false);
        };
        if regions == store::List::EMPTY || self.typed.aggregates.nominals[nominal as usize].is_enum
        {
            return Ok(false);
        }
        let fields = self
            .const_queries()
            .referent_fields
            .get_or_insert_with(Box::default);
        let prepared = if let Some(&prepared) = fields.prepared.get(&referent) {
            prepared
        } else {
            // Nested const evaluation supplies the initializer dependency
            // while the declaration's applied field types are completed.
            let parent = fields.active.replace(ReferentFieldDemand::default());
            let result = self.prepare_const_referent_declarations(site, nominal);
            let fields = self
                .const_queries()
                .referent_fields
                .as_mut()
                .ok_or(Missing("referent fields"))?;
            let demand = std::mem::replace(&mut fields.active, parent)
                .ok_or(Missing("active referent fields"))?;
            let prepared = result?.then_some(demand);
            fields.prepared.insert(referent, prepared);
            prepared
        };
        if let Some(index) = prepared.and_then(|demand| demand.initializer) {
            if let Some(parent) = &mut self
                .const_queries()
                .referent_fields
                .as_mut()
                .ok_or(Missing("referent fields"))?
                .active
            {
                parent.record(index);
            }
            self.retain_const_argument_after(index);
        }
        Ok(prepared.is_some())
    }

    pub(in crate::names::types) fn publish_const_referent_constructors(
        &mut self,
        referent: TypeId,
    ) -> FactResult<()> {
        let fields = self
            .const_queries()
            .referent_fields
            .as_mut()
            .ok_or(Missing("constant referent fields"))?;
        let ready = &mut fields
            .prepared
            .get_mut(&referent)
            .ok_or(Missing("prepared referent fields"))?
            .as_mut()
            .ok_or(Missing("prepared referent constructor"))?
            .constructors_ready;
        if !std::mem::replace(ready, true) {
            self.finish_const_referent_constructors(referent)?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn finish_const_query(&mut self, root: Site) {
        debug_assert_eq!(
            self.const_queries().active.last().map(|entry| entry.0),
            Some(root)
        );
        self.const_queries().active.pop();
    }

    fn check_const_function_query(&mut self, def: DefId) -> Result<()> {
        let index = self.const_facts.functions[&def];
        let function = self.typed.functions[index];
        debug_assert_eq!(function.def, def);
        if function.facts != u32::MAX {
            return Ok(());
        }
        let root = function.body;
        self.start_const_query(root, root, QueryKind::FunctionBody)?;
        let start = self.typed.fact_offsets()?;
        let contracts = ContractOffsets::from_typed(&self.typed);
        let patterns = self.typed.patterns.pending_text.len();
        let mut scratch = self.const_queries().scratch.pop().unwrap_or_default();
        self.type_function_body(index, function, &mut scratch, contracts.uses, true)?;
        self.finish_closures(&mut scratch)?;
        if self.for_lowir {
            self.complete_text_patterns_from(patterns)?;
        }
        let typed = &mut self.typed;
        let queries = self
            .const_queries
            .as_mut()
            .ok_or(Missing("const queries"))?;
        queries.scratch.push(scratch);
        let key = Key::Function(def);
        queries.facts.contracts.capture(key, typed, contracts);
        queries.facts.capture(key, typed, start)?;
        self.finish_const_query(root);
        Ok(())
    }

    pub(in crate::names::types) fn replay_const_function(&mut self, def: DefId) -> bool {
        self.replay_constant(Key::Function(def))
    }

    pub(in crate::names::types) fn note_early_function_declaration(&mut self) {
        self.const_queries().declared_function = true;
    }

    pub(in crate::names::types) fn restore_function_declaration_order(&mut self) {
        if self
            .const_queries
            .as_ref()
            .is_some_and(|queries| queries.declared_function)
        {
            self.sort_function_declarations();
        }
    }

    pub(in crate::names::types) fn sort_function_declarations(&mut self) {
        self.typed
            .functions
            .sort_unstable_by_key(|function| function.def);
        if !self.const_facts.functions.is_empty() {
            for (index, function) in self.typed.functions.iter().enumerate() {
                if let Some(position) = self.const_facts.functions.get_mut(&function.def) {
                    *position = index;
                }
            }
        }
    }

    pub(in crate::names::types) fn type_level_argument(
        &mut self,
        site: Site,
        ty: TypeId,
        legacy: bool,
    ) -> Result<ConstArgument> {
        use crate::names::ROOT;

        let source = self.graph.unwrapped(site).unwrap_or(site);
        let module = self
            .graph
            .expression_modules
            .get(&site)
            .or_else(|| self.graph.expression_modules.get(&source))
            .copied()
            .unwrap_or(ROOT);
        let key = Key::Argument(site);
        self.start_const_query(site, site, QueryKind::Argument)?;
        let start = self.typed.fact_offsets()?;
        let transient = self.status.aggregate_properties_ready;
        let deref_steps = self.typed.deref_steps.len();
        self.check_const_query(key, site, ty, module, legacy)?;
        let mut evaluation = Evaluation::with_access(Access::Query(self));
        evaluation.load_query_cache();
        evaluation.root(key, site)?;
        let value = evaluation.evaluate_tasks(site, false)?;
        evaluation.check_packed_borrows()?;
        let argument = evaluation.typed_argument(site, ty, value)?;
        evaluation.save_query_cache();
        if transient {
            self.const_queries().transient.pop();
            self.typed.links.truncate(start.links as usize);
            self.typed.scalars.truncate(start.scalars as usize);
            self.typed.operations.truncate(start.operations as usize);
            self.typed.deref_steps.truncate(deref_steps);
            self.typed.adjustments.truncate(start.adjustments as usize);
        }
        self.finish_const_query(site);
        Ok(argument)
    }

    pub(in crate::names::types) fn type_level_initializer(
        &mut self,
        site: Site,
        def: DefId,
        ty: TypeId,
    ) -> Result<ConstArgument> {
        if let Some(value) = self.typed.imported_constants.get(&def) {
            if value.ty != ty {
                return Err(self.error(site, "incompatible types"));
            }
            return Ok(ConstArgument::Scalar {
                ty,
                bits: value.value.bits().to_ne_bytes(),
            });
        }
        if let Some(graph) = self.typed.imported_value_graphs.get(&def) {
            if graph.ty != ty {
                return Err(self.error(site, "incompatible types"));
            }
            let mut evaluation = Evaluation::with_access(Access::Query(self));
            evaluation.load_query_cache();
            let value = evaluation.metadata_constant(site, def)?;
            let argument = evaluation.typed_argument(site, ty, value)?;
            evaluation.save_query_cache();
            return Ok(argument);
        }
        let index = self
            .typed
            .initializers
            .binary_search_by_key(&def, |init| init.def)
            .map_err(|_| self.error(site, "unsupported value declaration"))?;
        self.require_initializer_type(def, site)?;
        let init = self.typed.initializers[index];
        if init.ty != ty {
            return Err(self.error(site, "incompatible types"));
        }
        if let Some(&Value::Scalar(bits)) = self.const_queries().cache.initializers.get(&index) {
            return Ok(ConstArgument::Scalar { ty, bits });
        }
        let early = !self.status.aggregate_properties_ready;
        // The body query ends after type checking. Its evaluation can
        // still need layout for a const call in a field's array length.
        if early {
            self.start_const_query(site, site, QueryKind::Argument)?;
        }
        let key = Key::Initializer(index);
        let mut evaluation = Evaluation::with_access(Access::Query(self));
        evaluation.load_query_cache();
        let value = evaluation.evaluate(key, site)?;
        evaluation.check_packed_borrows()?;
        let argument = evaluation.typed_argument(site, ty, value)?;
        evaluation.save_query_cache();
        if early {
            self.finish_const_query(site);
            self.const_queries().pending.push((key, init.value));
        }
        Ok(argument)
    }

    fn check_const_query(
        &mut self,
        key: Key,
        site: Site,
        ty: TypeId,
        module: ModuleId,
        legacy_argument: bool,
    ) -> Result<()> {
        let start = self.typed.fact_offsets()?;
        let contracts = ContractOffsets::from_typed(&self.typed);
        let patterns = self.typed.patterns.pending_text.len();
        let mut scratch = self.const_queries().scratch.pop().unwrap_or_default();
        let initializer = match key {
            Key::Initializer(index) => Some(self.typed.initializers[index].def),
            _ => None,
        };
        let checked_body = self.type_const_query(
            &mut scratch,
            site,
            ty,
            module,
            (initializer, legacy_argument),
        )?;
        if self.for_lowir {
            self.complete_text_patterns_from(patterns)?;
        }
        let queries = self
            .const_queries
            .as_mut()
            .ok_or(Missing("const queries"))?;
        queries.scratch.push(scratch);
        if let Key::Argument(_) | Key::Variant(_) = key {
            self.typed.check_const_contract(
                self.graph,
                site,
                &self.typed.regions[contracts.regions..],
                &self.typed.contracts.uses[contracts.uses..],
                &self.typed.contracts.annotations[contracts.annotations..],
                &mut queries.proof,
            )?;
            if matches!(key, Key::Argument(_)) && (checked_body || self.inspect_traits) {
                let typed = &mut self.typed;
                let facts = &typed.regions[contracts.regions..];
                let mut outlives = typed.contracts.uses[contracts.uses..]
                    .iter()
                    .copied()
                    .filter(const_argument_outlives)
                    .peekable();
                let inspect =
                    self.inspect_traits && (!facts.is_empty() || outlives.peek().is_some());
                // Record checked bodies even when inspection is disabled.
                let first = (checked_body || inspect)
                    && queries
                        .checked_argument_bodies
                        .get_or_insert_with(Box::default)
                        .insert(site);
                if first && inspect {
                    if let Some((_, QueryKind::AssociatedArgument(Some(initializer)))) =
                        queries.active.last()
                    {
                        queries.capture_dependent_argument(*initializer, typed, contracts);
                    } else {
                        let evidence = typed
                            .contracts
                            .const_arguments
                            .get_or_insert_with(Box::default);
                        evidence
                            .facts
                            .extend(facts.iter().copied().filter(const_region_fact_pending));
                        evidence.outlives.extend(outlives);
                    }
                }
            }
            contracts.truncate(&mut self.typed);
        } else {
            queries
                .facts
                .contracts
                .capture(key, &mut self.typed, contracts);
        }
        match key {
            Key::Argument(_) if self.status.aggregate_properties_ready => {
                queries
                    .transient
                    .push((key, ConstantRange::new(start, self.typed.fact_offsets()?)));
            }
            Key::Argument(site) => {
                queries.facts.capture(key, &mut self.typed, start)?;
                queries.pending.push((key, site));
            }
            _ => queries.facts.capture(key, &mut self.typed, start)?,
        }
        Ok(())
    }

    pub(in crate::names::types) fn validate_early_const_arguments(&mut self) -> Result<()> {
        if self.for_lowir {
            self.recheck_early_constant_storage()?;
        }
        let Some(queries) = &mut self.const_queries else {
            return Ok(());
        };
        queries.referent_fields = None;
        let pending = std::mem::take(&mut queries.pending);
        if pending.is_empty() {
            return Ok(());
        }
        let mut evaluation = Evaluation::with_access(Access::Query(self));
        evaluation.load_query_cache();
        evaluation.checked_roots.clear();
        for (key, site) in pending {
            evaluation.validate(key, site)?;
        }
        evaluation.check_packed_borrows()?;
        evaluation.save_query_cache();
        Ok(())
    }

    fn recheck_early_constant_storage(&self) -> Result<()> {
        use crate::names::types::declarations::generics::Argument;
        use crate::names::types::declarations::receivers::OwnerKind;
        let Some(constants) = &self.typed.traits.constants else {
            return Ok(());
        };
        let types = &self.typed.types;
        let bad_argument = |owner, arguments: &[Argument]| {
            self.generics.range(owner).zip(arguments).any(|(slot, argument)| {
                self.generics.parameters[slot].sized && matches!(*argument, Argument::Type(ty)
                    if ty.concrete().is_some_and(|ty| !types.has_parameters(ty) && !types.sized(ty)))
            })
        };
        let invalid = constants
            .uses()
            .filter_map(|(site, _)| {
                let (written, selected) = constants.use_at(site)?;
                let owner = self.typed.traits.constant_owner(written.declaration)?;
                let OwnerKind::Trait(trait_) = owner.kind else {
                    return None;
                };
                let inputs = types.arguments.get(written.arguments);
                if bad_argument(trait_, inputs.get(1..).unwrap_or_default()) {
                    return Some((site, site, "early generic argument must be sized"));
                }
                let selected = selected?.implementation?;
                if bad_argument(selected.owner, types.arguments.get(selected.arguments)) {
                    let declaration = self.graph.def(selected.owner).site.unwrap_or(site);
                    return Some((
                        site,
                        declaration,
                        "trait callable requires an unambiguous concrete implementation",
                    ));
                }
                None
            })
            .min_by_key(|&(site, ..)| site_key(site));
        if let Some((_, site, message)) = invalid {
            return Err(self.error(site, message));
        }
        Ok(())
    }

    pub(super) fn take_const_cache(&mut self) -> Cache {
        self.const_queries
            .take()
            .map_or_else(Cache::default, |queries| queries.cache)
    }

    pub(super) fn restore_capture_products(&mut self, products: products::Products) {
        self.const_queries().cache.products = products;
    }

    pub(super) fn checked_argument_bodies(&self) -> usize {
        self.const_queries
            .as_ref()
            .and_then(|queries| queries.checked_argument_bodies.as_deref())
            .map_or(0, HashSet::len)
    }

    pub(in crate::names::types) fn record_folded_source_argument_body(&mut self, site: Site) {
        if self.for_lowir && self.graph.source_client() {
            self.const_queries()
                .checked_argument_bodies
                .get_or_insert_with(Box::default)
                .insert(site);
        }
    }

    pub(in crate::names::types) fn replay_initializer(&mut self, index: usize) -> bool {
        self.replay_constant(Key::Initializer(index))
    }

    pub(in crate::names::types) fn publish_dependent_const_arguments(&mut self, index: usize) {
        let Some(queries) = &mut self.const_queries else {
            return;
        };
        if let Some(ranges) = queries
            .after_initializers
            .as_mut()
            .and_then(|pending| pending.remove(&index))
        {
            for range in ranges {
                queries.facts.contracts.replay_range(range, &mut self.typed);
            }
        }
    }

    pub(in crate::names::types) fn replay_discriminant(&mut self, index: u32) -> bool {
        self.replay_constant(Key::Variant(index))
    }

    fn replay_constant(&mut self, key: Key) -> bool {
        self.const_queries
            .as_ref()
            .is_some_and(|queries| queries.facts.replay(key, &mut self.typed))
    }
}

impl SchemaWalk {
    fn complete(
        &mut self,
        checker: &mut Checker<'_>,
        root: TypeId,
        mut before_projected_storage: Option<&mut dyn FnMut(&mut Types)>,
    ) -> Result<()> {
        let &(source, _) = checker
            .const_queries()
            .active
            .last()
            .ok_or(Missing("active query"))?;
        let mut budget = 1_000_000usize;
        self.pending.push((root, 0));
        while let Some(&(ty, field)) = self.pending.last() {
            budget = budget.checked_sub(1).ok_or_else(|| {
                checker.error(source, "constant storage dependency work budget exhausted")
            })?;
            let aggregate = match checker.typed.types.get(ty) {
                Shape::Aggregate(_, index, _, args) => Some((index, args)),
                _ => None,
            };
            if field == 0 {
                if checker.const_queries().properties.completed(ty) || !self.seen.insert(ty) {
                    self.pending.pop();
                    continue;
                }
                if let Some((index, args)) = aggregate {
                    let site = checker.typed.aggregates.nominals[index as usize].source;
                    if args != store::List::EMPTY {
                        let active = self.active_applications.entry(index).or_default();
                        if *active == 128 {
                            return Err(checker.error(
                                site,
                                "aggregate field substitution work budget exhausted",
                            ));
                        }
                        *active += 1;
                    }
                    checker.require_nominal_fields(index, site)?;
                    if before_projected_storage.is_some()
                        && checker.typed.aggregates.nominals[index as usize].projected_fields
                        && let Some(publish) = before_projected_storage.take()
                    {
                        publish(&mut checker.typed.types);
                    }
                    checker.prepare_const_application(ty)?;
                    if checker.graph.has_source_sysroot()
                        && checker.typed.aggregates.nominals[index as usize].projected_fields
                        && !checker.typed.types.has_parameters(ty)
                        && checker.typed.aggregates.has_applied_fields(ty)
                    {
                        checker.normalize_const_storage_fields(ty, index)?;
                    }
                }
            }
            let typed = &checker.typed;
            // Applied fields identify storage dependencies. An argument used
            // only behind a pointer or callable does not supply a field layout.
            if let Some(child) =
                super::super::layout::dependency(&typed.types, &typed.aggregates, ty, field)
            {
                self.pending
                    .last_mut()
                    .ok_or(Missing("pending obligation"))?
                    .1 += 1;
                self.pending.push((child, 0));
            } else {
                self.pending.pop();
                if let Some((index, args)) = aggregate
                    && args != store::List::EMPTY
                {
                    *self
                        .active_applications
                        .get_mut(&index)
                        .ok_or(Missing("active trait application"))? -= 1;
                }
            }
        }
        Ok(())
    }
}

impl Evaluation<'_, '_> {
    pub(super) fn note_const_referent_initializer(&mut self, selected: DefId) {
        let Access::Query(checker) = &mut self.checker else {
            return;
        };
        if let Some(demand) = checker
            .const_queries
            .as_mut()
            .and_then(|queries| queries.referent_fields.as_mut())
            .and_then(|fields| fields.active.as_mut())
            && let Ok(index) = checker
                .typed
                .initializers
                .binary_search_by_key(&selected, |init| init.def)
        {
            demand.record(index);
        }
    }

    fn typed_argument(&mut self, site: Site, ty: TypeId, value: Value) -> Result<ConstArgument> {
        if let Value::Scalar(bits) = value {
            Ok(ConstArgument::Scalar { ty, bits })
        } else if let Some(variant) = self.metadata_variant(value)
            && let Shape::Aggregate(_, nominal, ..) = self.checker.typed.types.get(ty)
            && let Some(ordinal) = variant.checked_sub(
                self.checker.typed.aggregates.nominals[nominal as usize]
                    .variants
                    .start,
            )
            && self.checker.typed.const_unit_variant(ty, ordinal).is_some()
        {
            Ok(ConstArgument::Variant { ty, ordinal })
        } else if matches!(
            self.checker.typed.types.get(ty),
            Shape::Aggregate(..) | Shape::Array(..) | Shape::Tuple(_)
        ) {
            Ok(ConstArgument::Aggregate {
                ty,
                value: self.intern_argument(site, ty, value)?,
            })
        } else {
            Err(self.checker.error(site, "invalid const parameter value"))
        }
    }

    pub(super) fn require_facts(&mut self, key: Key) -> Result<()> {
        let Access::Query(checker) = &mut self.checker else {
            return Ok(());
        };
        let facts = &checker
            .const_queries
            .as_ref()
            .ok_or(Missing("const queries"))?
            .facts;
        if matches!(key, Key::Argument(_) | Key::Body { .. })
            || facts.ranges.contains_key(&key)
            || checker.const_facts.get(key).is_some()
        {
            return Ok(());
        }
        if let Key::Function(def) = key {
            return checker.check_const_function_query(def);
        }
        let (root, ty, def, kind) = match key {
            Key::Initializer(index) => {
                let init = checker.typed.initializers[index];
                let kind = if checker.typed.traits.constant_owner(init.def).is_some() {
                    checker.require_associated_constant_type(init.def, init.source)?;
                    QueryKind::AssociatedBody
                } else {
                    checker.require_initializer_type(init.def, init.source)?;
                    QueryKind::Ordinary
                };
                (
                    init.value,
                    checker.typed.initializers[index].ty,
                    init.def,
                    kind,
                )
            }
            Key::Variant(index) => {
                let variant = &checker.typed.aggregates.variants[index as usize];
                let nominal = &checker.typed.aggregates.nominals[variant.owner as usize];
                let Shape::Aggregate(def, ..) = checker.typed.types.get(nominal.ty) else {
                    unreachable!()
                };
                let ty = Primitive::Integer(nominal.repr.integer.unwrap_or(IntType::Isize)).ty();
                (
                    variant
                        .source
                        .child(variant.expression.ok_or(Missing("expression"))?),
                    ty,
                    def,
                    QueryKind::Ordinary,
                )
            }
            _ => unreachable!(),
        };
        let module = checker.graph.scope(checker.graph.def(def).scope).module;
        checker.start_const_query(root, root, kind)?;
        checker.check_const_query(key, root, ty, module, false)?;
        checker.finish_const_query(root);
        Ok(())
    }

    pub(super) fn load_query_cache(&mut self) {
        if let Access::Query(checker) = &mut self.checker {
            let cache = std::mem::take(&mut checker.const_queries().cache);
            self.use_cache(cache);
        }
    }

    pub(super) fn use_cache(&mut self, cache: Cache) {
        self.variants = cache.variants;
        self.initializers = cache.initializers;
        self.products = cache.products;
        self.complete_layouts = cache.layouts;
        self.alignments = cache.alignments;
        self.scalars = cache.scratch.scalars;
        self.operations = cache.scratch.operations;
        self.checked_roots = cache.scratch.checked_roots;
        self.tasks = cache.scratch.tasks;
        self.values = cache.scratch.values;
        self.syntax = cache.scratch.syntax;
        self.eligibility = cache.scratch.eligibility;
        self.pattern_index = cache.scratch.pattern_index;
        self.enum_requirements = cache.scratch.enum_requirements;
        self.associated_values = cache.associated_values;
        self.use_queried_inline(cache.inline);
    }

    pub(super) fn save_query_cache(&mut self) {
        let inline = self.take_queried_inline();
        let Access::Query(checker) = &mut self.checker else {
            unreachable!();
        };
        self.products.clear_promotion();
        self.scalars.clear();
        self.operations.clear();
        checker.const_queries().cache = Cache {
            variants: std::mem::take(&mut self.variants),
            initializers: std::mem::take(&mut self.initializers),
            products: std::mem::take(&mut self.products),
            layouts: std::mem::take(&mut self.complete_layouts),
            alignments: std::mem::take(&mut self.alignments),
            associated_values: self.associated_values.take(),
            inline,
            scratch: EvaluationScratch {
                scalars: std::mem::take(&mut self.scalars),
                operations: std::mem::take(&mut self.operations),
                checked_roots: std::mem::take(&mut self.checked_roots),
                tasks: std::mem::take(&mut self.tasks),
                values: std::mem::take(&mut self.values),
                syntax: std::mem::take(&mut self.syntax),
                eligibility: std::mem::take(&mut self.eligibility),
                pattern_index: self.pattern_index.take(),
                enum_requirements: self.enum_requirements.take(),
            },
        };
    }

    pub(super) fn query_range(&self, key: Key) -> FactResult<(ConstantRange, bool)> {
        let queries = self
            .checker
            .const_queries
            .as_ref()
            .ok_or(Missing("constant queries"))?;
        let cached = queries.facts.ranges.get(&key);
        // A transient argument still occupies the live typed tables. Only
        // captured queries use the separate operation and scalar vectors.
        let range = queries
            .transient
            .last()
            .filter(|(root, _)| *root == key)
            .map(|(_, range)| range)
            .or(cached)
            .ok_or(Missing("constant fact range"))?;
        Ok((
            range.clone(),
            matches!(self.checker, Access::Query(_)) && cached.is_some(),
        ))
    }
}

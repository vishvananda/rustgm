use crate::on_demand::OnDemand;
mod binder_scope;
mod borrow_slots;
mod capabilities;
pub(super) mod capture;
mod diagnostic;
mod metadata;
pub(super) mod nominals;
pub(super) mod quantified;
pub(super) mod scoped_proofs;
mod solve;
pub(super) mod substitute;
pub(super) mod types;

use std::io::{self, BufWriter, Write};
use std::ops::Range;

use super::store::{Shape, TypeId};
use super::{
    Checker, ClosureId, DefId, Function, Graph, HashMap, HashSet, Missing, NodeLink, NonZeroU32,
    Region, RegionCoercion, RegionFact, RegionOrigin, RegionUnit, Result, Site, Syntax, TypedCrate,
    Types, declarations, store,
};

pub(super) use borrow_slots::BorrowSlots;
pub(super) use diagnostic::{tail as tail_expression, tail_call_operand};
pub(super) use solve::Equivalence;

pub(super) const LIMIT: usize = 1_000_000;
const BUDGET: &str = "region contract work budget exhausted";
pub(super) const OUTLIVES: &str = "required lifetime does not outlive its target";
const TYPE_OUTLIVES: &str = "required type does not outlive its target";

pub(super) struct BodyAliases<'a> {
    pub(super) annotation_start: NonZeroU32,
    pub(super) count: u32,
    pub(super) aliases: &'a mut Vec<Region>,
    pub(super) deferred: &'a mut Option<Site>,
    pub(super) named: &'a mut Option<Box<NamedAliasScopes>>,
}

#[derive(Default)]
pub(super) struct NamedAliasScopes {
    pub(super) proofs: Vec<NamedAliasProof>,
    pub(super) references: crate::fasthash::HashSet<(TypeId, Region)>,
}

pub(super) struct NamedAliasProof {
    pub(super) source: Site,
    pub(super) written: Region,
    pub(super) input: Region,
    pub(super) result: Region,
    pub(super) declaration: Region,
    pub(super) header: Region,
    pub(super) premise: Region,
}

impl NamedAliasProof {
    pub(super) fn facts(self, body: Site) -> impl Iterator<Item = RegionFact> {
        let Self {
            source,
            written,
            input,
            result,
            declaration,
            header,
            premise,
        } = self;
        [
            Some((result, result)),
            Some((declaration, written)),
            Some((declaration, header)),
            Some((header, result)),
            (input != result).then_some((input, input)),
            Some((result, result)),
            Some((input, premise)),
            Some((premise, result)),
        ]
        .into_iter()
        .flatten()
        .map(move |(left, right)| RegionFact::equality(body, source, left, right))
    }
}

impl BodyAliases<'_> {
    pub(super) fn open(&mut self, unit: &mut RegionUnit, typed: &mut TypedCrate, source: Site) {
        if unit.allocate_aliases(&mut typed.regions, source, self.count, self.aliases) {
            *self.deferred = Some(source);
        }
    }

    pub(super) fn alias(&self, region: Region) -> Option<Region> {
        let Region::Bound { depth: 0, index } = region else {
            return None;
        };
        self.aliases.get(index as usize).copied()
    }
}

pub(super) fn universal_alias_index(aliases: &[Region], region: Region) -> Option<usize> {
    // The body allocates its aliases as a contiguous interval before it
    // opens private witnesses for any projection or callable.
    let (Some(Region::Pending(start)), Region::Pending(found)) = (aliases.first(), region) else {
        return None;
    };
    let index = found.get().wrapping_sub(start.get()) as usize;
    (index < aliases.len()).then_some(index)
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Predicate {
    Region(Region, Region),
    Type(TypeId, Region),
    WellFormed(TypeId),
    Capability(TypeId, Capability, CapabilityCause),
    Trait(super::declarations::traits::Application),
    ProjectionEq(TypeId, TypeId),
    ForAll(quantified::Id),
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Capability {
    Sized,
    Copy,
    Clone,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum CapabilityCause {
    Argument,
    GenericTypeArgument,
    QuantifiedStorage,
    NominalArgument,
    TraitArgument,
    TraitResult,
    FamilyApplication,
    OpaqueMethodArgument,
    OpaqueResult,
    RepeatOperand,
    LocalBinding,
    ValueNominalArgument,
}

impl CapabilityCause {
    pub(super) fn diagnostic(self, capability: Capability) -> &'static str {
        match self {
            Self::RepeatOperand => "repeated array element must implement Copy",
            Self::LocalBinding => "local bindings must be sized",
            Self::GenericTypeArgument => "generic type argument must be sized",
            Self::QuantifiedStorage => {
                "trait obligation requires an unambiguous matching assumption or implementation"
            }
            Self::TraitArgument => "trait argument does not satisfy its declaration requirements",
            Self::TraitResult => "associated type definition does not satisfy its declared bounds",
            Self::FamilyApplication => "associated type requires an unambiguous implementation",
            Self::Argument
            | Self::OpaqueMethodArgument
            | Self::OpaqueResult
            | Self::ValueNominalArgument => match capability {
                Capability::Sized => "generic argument must be sized",
                Capability::Copy => "generic argument must implement Copy",
                Capability::Clone => "generic argument must implement Clone",
            },
            Self::NominalArgument => match capability {
                Capability::Sized => "nominal type argument must be sized",
                Capability::Copy => "nominal type argument must implement Copy",
                Capability::Clone => "nominal type argument must implement Clone",
            },
        }
    }
}

impl Capability {
    pub(super) fn implies(self, required: Self) -> bool {
        self == required || required == Self::Sized || self == Self::Copy && required == Self::Clone
    }

    pub(super) fn holds(self, types: &Types, ty: TypeId) -> bool {
        match self {
            Self::Sized => types.sized(ty),
            Self::Copy => types.is_copy(ty),
            Self::Clone => types.is_clone(ty),
        }
    }
}

#[derive(Default)]
pub(super) struct Signature {
    pub(super) predicates: Vec<(Site, Predicate)>,
    pub(super) early: Vec<EarlyParameter>,
}

#[derive(Clone, Copy, Default)]
pub(super) struct EarlyParameter {
    pub(super) index: u32,
    pub(super) input: bool,
    pub(super) output: bool,
}

pub(super) struct DispatchProof {
    pub(super) body: Site,
    pub(super) source: Site,
    pub(super) owned: Range<u32>,
    pub(super) facts: Range<u32>,
    pub(super) requirements: Range<u32>,
}

#[derive(Default)]
pub(super) struct Declarations {
    pub(super) arities: HashMap<DefId, u32>,
    pub(super) enclosing_inputs: OnDemand<HashMap<DefId, (DefId, store::List)>>,
    pub(super) callable_receivers: OnDemand<HashMap<DefId, Vec<TypeId>>>,
    pub(super) body_universals: HashMap<DefId, u32>,
    pub(super) alias_uses: HashMap<DefId, Vec<bool>>,
    pub(super) nominals: HashMap<DefId, nominals::Nominal>,
    pub(super) constructors: Vec<(DefId, TypeId)>,
    pub(super) promotion_inputs: Vec<(u32, Site)>,
    pub(super) promoted: crate::fasthash::HashSet<Site>,
    pub(super) drop_free_scrutinees: crate::fasthash::HashSet<Site>,
    pub(super) static_item_arguments: crate::fasthash::HashSet<(Site, TypeId)>,
    pub(super) signatures: HashMap<DefId, Signature>,
    pub(super) nominal_implied_types: HashMap<DefId, Vec<Predicate>>,
    pub(super) body_copies: Option<Box<HashMap<Site, Box<[TypeId]>>>>,
    pub(super) conditional_copies: Option<Box<HashMap<Site, Box<[ConditionalCopy]>>>>,
    pub(super) body_const_drops: Option<Box<HashMap<Site, Box<[TypeId]>>>>,
    pub(super) uses: Vec<(Site, Site, Predicate)>,
    pub(super) dispatch_proofs: Vec<DispatchProof>,
    pub(super) scoped_proofs: Option<Box<scoped_proofs::ScopedProofs>>,
    pub(super) quantifiers: OnDemand<quantified::Arena>,
    pub(super) annotations: Vec<(Site, Site, TypeId)>,
    pub(super) callable_annotations: OnDemand<Vec<usize>>,
    pub(super) local_annotation_facts: OnDemand<Vec<Range<u32>>>,
    pub(super) const_arguments: Option<Box<ConstArgumentEvidence>>,
}

pub(super) struct ConditionalCopy {
    pub(super) ty: TypeId,
    pub(super) regions: Box<[Predicate]>,
}

#[derive(Default)]
pub(super) struct ConstArgumentEvidence {
    pub(super) facts: Vec<RegionFact>,
    pub(super) outlives: Vec<(Site, Site, Predicate)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Node {
    Static,
    Local,
    Universal(u32),
    Variable(u32),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Edge {
    longer: u32,
    shorter: u32,
}

#[derive(Default)]
pub(crate) struct Contracts {
    bodies: Vec<Body>,
    nodes: Vec<Node>,
    assumptions: Vec<Edge>,
    requirements: Vec<Edge>,
}

struct Body {
    source: Site,
    universals: u32,
    variables: u32,
    first_variable: u32,
    nodes: Range<usize>,
    assumptions: Range<usize>,
    requirements: Range<usize>,
}

#[derive(Default)]
pub(super) struct Proof {
    nodes: Vec<Node>,
    assumptions: Vec<Edge>,
    requirements: Vec<Edge>,
    causes: Vec<Site>,
    retain_static_sources: bool,
    family_requirements: Vec<Range<usize>>,
    universals: u32,
    variables: u32,
    first_variable: u32,
    local_variable_offset: u32,
    declaration_witnesses: Vec<u32>,
    declaration_offset: u32,
    closure_inputs: Vec<(NonZeroU32, u32)>,
    probe_regions: Option<Box<CandidateRegions>>,
    universes: u32,
    overflow: bool,
    unopened_quantifier: Option<Site>,
    walk: types::Walk,
    solver: solve::Solver,
    compare_scratch: types::CompareScratch,
    capabilities: capabilities::Capabilities,
    type_parameters: HashMap<DefId, u32>,
    type_projections: Option<Box<HashMap<TypeId, u32>>>,
}

#[derive(Default)]
struct CandidateRegions {
    aliases: Range<u32>,
    nodes: HashMap<Region, u32>,
}

/// What a rejected outlives requirement can still consult.
#[derive(Clone, Copy)]
enum OutlivesScope<'a> {
    /// Only the recorded premises.
    Premises,
    /// A declaration's formation proof or an initializer's body proof. A
    /// projection bound can follow from the inputs of its application.
    Projections(&'a TypedCrate),
    /// A body proof, which also attributes a failure to its operands.
    Body(&'a TypedCrate, &'a super::Function, &'a [RegionFact]),
}

impl RegionFact {
    pub(super) fn equality(body: Site, source: Site, left: Region, right: Region) -> Self {
        Self::Equal {
            body,
            source,
            regions: [Self::pack_region(left), Self::pack_region(right)],
        }
    }

    pub(super) fn alias_equality(body: Site, source: Site, left: Region, right: Region) -> Self {
        Self::AliasEqual {
            body,
            source,
            regions: [Self::pack_region(left), Self::pack_region(right)],
        }
    }

    pub(super) fn family_requirement(
        body: Site,
        source: Site,
        predicate: Predicate,
    ) -> Option<Self> {
        Some(match predicate {
            Predicate::Region(longer, shorter) => Self::FamilyRegion {
                body,
                source,
                regions: [Self::pack_region(longer), Self::pack_region(shorter)],
            },
            Predicate::Type(ty, shorter) => Self::FamilyType {
                body,
                source,
                ty,
                target: Self::pack_region(shorter),
            },
            _ => return None,
        })
    }

    pub(super) fn pack_region(region: Region) -> [u32; 2] {
        // Binder depth is limited by type nesting. The spare encodings keep
        // an equality with its blame site within the existing fact size.
        match region {
            Region::Static => [u32::MAX, 0],
            Region::Erased => [u32::MAX, 1],
            Region::Pending(id) => [u32::MAX - 1, id.get()],
            Region::Bound { depth, index } => {
                debug_assert!(depth < u32::MAX - 1);
                [depth, index]
            }
        }
    }

    pub(super) fn equality_regions(pair: [[u32; 2]; 2]) -> [Region; 2] {
        pair.map(Self::unpack_region)
    }

    pub(super) fn unpack_region([binder, value]: [u32; 2]) -> Region {
        match binder {
            u32::MAX if value == 0 => Region::Static,
            u32::MAX => Region::Erased,
            depth if depth == u32::MAX - 1 => {
                let Some(id) = NonZeroU32::new(value) else {
                    unreachable!("pending region facts encode one-based slots");
                };
                Region::Pending(id)
            }
            depth => Region::Bound {
                depth,
                index: value,
            },
        }
    }

    pub(super) fn body(self) -> Site {
        match self {
            Self::Equal { body, .. }
            | Self::AliasEqual { body, .. }
            | Self::FamilyRegion { body, .. }
            | Self::FamilyType { body, .. }
            | Self::BoundInput { body, .. }
            | Self::Variable { body, .. }
            | Self::ClosureInput { body, .. }
            | Self::ClosureArgument { body, .. }
            | Self::ClosureReceiver { body, .. }
            | Self::ClosureCapture { body, .. }
            | Self::ClosureRequirement { body, .. }
            | Self::Coercion { body, .. }
            | Self::DiscardedRepeat { body, .. } => body,
        }
    }
}

impl TypedCrate {
    pub(super) fn check_const_contract(
        &self,
        graph: &Graph,
        root: Site,
        facts: &[RegionFact],
        uses: &[(Site, Site, Predicate)],
        annotations: &[(Site, Site, TypeId)],
        proof: &mut Proof,
    ) -> Result<()> {
        if facts.is_empty() && uses.is_empty() && annotations.is_empty() {
            return Ok(());
        }
        proof.start(0, 0, facts);
        for &(_, site, ty) in annotations {
            proof.well_formed(self, ty, false, site);
        }
        for &(_, site, predicate) in uses {
            proof.predicate(self, predicate, false, site);
        }
        proof.facts(self, facts, root);
        proof.check(graph, root)?;
        proof.prove_capabilities(self, graph, root, [])?;
        Ok(())
    }
}

impl Proof {
    pub(super) fn forget_type_summaries(&mut self) {
        self.walk.clear();
    }

    pub(super) fn start(&mut self, universals: u32, first_variable: u32, facts: &[RegionFact]) {
        self.start_at(universals, first_variable, 0, facts);
    }

    fn start_at(
        &mut self,
        universals: u32,
        first_variable: u32,
        local_variable_offset: u32,
        facts: &[RegionFact],
    ) {
        self.capabilities.clear();
        self.nodes.clear();
        self.assumptions.clear();
        self.requirements.clear();
        self.causes.clear();
        self.family_requirements.clear();
        self.type_parameters.clear();
        if let Some(projections) = &mut self.type_projections {
            projections.clear();
        }
        self.declaration_witnesses.clear();
        self.declaration_offset = 0;
        self.closure_inputs.clear();
        self.universals = universals;
        self.variables = 0;
        self.first_variable = first_variable;
        self.local_variable_offset = local_variable_offset;
        self.universes = 0;
        self.overflow = false;
        self.unopened_quantifier = None;
        self.compare_scratch.start_body();
        self.walk.include_applied_fields();
        self.walk.use_opaque_results();
        self.nodes.extend([Node::Static, Node::Local]);
        for _ in 0..universals {
            self.node(Node::Universal(0));
        }
        for &fact in facts {
            if let RegionFact::Variable {
                region,
                source,
                origin,
                ..
            } = fact
            {
                let node = match origin {
                    RegionOrigin::ProjectionBinder => Node::Universal(1),
                    RegionOrigin::QuantifiedUniversal(depth) => Node::Universal(depth),
                    RegionOrigin::QuantifiedWitness(depth) => Node::Variable(depth),
                    RegionOrigin::ProjectionWitness
                    | RegionOrigin::QuantifiedProof
                    | RegionOrigin::ConstantDeclarationProof => Node::Variable(1),
                    _ => Node::Variable(0),
                };
                let id = self.node(node);
                self.variables += 1;
                debug_assert!(self.overflow || Some(id) == self.resolve(region));
                if matches!(node, Node::Variable(0)) {
                    self.require(id, 1, source);
                }
            } else if let RegionFact::ClosureInput { caller, slot, .. } = fact {
                self.closure_inputs.push((caller, slot + 2));
                if !super::body::closure::is_shared_input(caller) {
                    self.declaration_offset = self.declaration_offset.max(caller.get());
                }
            } else if let RegionFact::ClosureArgument { shared, local, .. } = fact
                && let Some(node) = self.resolve(RegionFact::unpack_region(local))
            {
                self.closure_inputs.push((shared, node));
            }
        }
        self.closure_inputs
            .sort_unstable_by_key(|&(caller, _)| caller);
    }

    fn node(&mut self, node: Node) -> u32 {
        let Some(id) = u32::try_from(self.nodes.len())
            .ok()
            .filter(|_| self.nodes.len() < LIMIT)
        else {
            self.overflow = true;
            return 0;
        };
        self.nodes.push(node);
        id
    }

    pub(super) fn make_existential(&mut self, slot: u32, source: Site) {
        if self.overflow {
            return;
        }
        let id = slot + 2;
        debug_assert_eq!(self.nodes[id as usize], Node::Universal(0));
        self.nodes[id as usize] = Node::Variable(0);
        self.require(id, 1, source);
    }

    pub(super) fn declaration_witness_base(&mut self) -> NonZeroU32 {
        if let Ok(count) = u32::try_from(self.declaration_witnesses.len())
            && let Some(first) = NonZeroU32::MIN.checked_add(self.declaration_offset)
            && let Some(base) = first.checked_add(self.variables)
            && let Some(id) = base.checked_add(count)
        {
            return id;
        }
        // As for a full node table, every solver rejects the exhausted proof.
        self.overflow = true;
        NonZeroU32::MIN
    }

    pub(super) fn start_default_scope(&mut self, preceding_slots: u32) {
        self.start_declaration_scope(0, preceding_slots);
    }

    pub(super) fn start_declaration_scope(&mut self, binders: u32, preceding_slots: u32) {
        self.start(binders, 0, &[]);
        self.declaration_offset = preceding_slots;
    }

    pub(super) fn start_candidate_scope(&mut self, base: NonZeroU32, aliases: &[Region]) {
        self.start_declaration_scope(0, base.get() - 1);
        let regions = self.probe_regions.get_or_insert_with(Box::default);
        regions.nodes.clear();
        let start = match aliases.first() {
            Some(Region::Pending(id)) => id.get(),
            _ => 0,
        };
        if let Ok(count) = u32::try_from(aliases.len())
            && let Some(end) = start.checked_add(count)
        {
            regions.aliases = start..end;
        } else {
            regions.aliases = 0..0;
            self.overflow = true;
        }
    }

    pub(super) fn register_declaration_witnesses(&mut self, end: NonZeroU32, source: Site) {
        for _ in self.declaration_witness_base().get()..end.get() {
            let node = self.node(Node::Variable(0));
            if self.overflow {
                break;
            }
            self.declaration_witnesses.push(node);
            self.require(node, 1, source);
        }
    }

    pub(super) fn register_quantified_witness(&mut self, depth: u32, universal: bool) {
        let node = if universal {
            Node::Universal(depth)
        } else {
            Node::Variable(depth)
        };
        let node = self.node(node);
        if !self.overflow {
            self.declaration_witnesses.push(node);
        }
    }

    pub(super) fn alias_declaration_region(
        &mut self,
        typed: &TypedCrate,
        source: Site,
        region: Region,
    ) -> Region {
        let start = self.declaration_witness_base();
        let Some(end) = start.checked_add(1) else {
            self.overflow = true;
            return region;
        };
        self.register_declaration_witnesses(end, source);
        let alias = Region::Pending(start);
        self.predicate(typed, Predicate::Region(alias, region), false, source);
        self.predicate(typed, Predicate::Region(region, alias), false, source);
        alias
    }

    pub(super) fn alias_quantified_region(
        &mut self,
        typed: &TypedCrate,
        source: Site,
        region: Region,
    ) -> Region {
        let alias = Region::Pending(self.declaration_witness_base());
        self.register_quantified_witness(1, false);
        self.predicate(typed, Predicate::Region(alias, region), false, source);
        self.predicate(typed, Predicate::Region(region, alias), false, source);
        alias
    }

    pub(super) fn open_projection_binder(&mut self) -> Region {
        let id = self.declaration_witness_base();
        let node = self.node(Node::Universal(1));
        if !self.overflow {
            self.declaration_witnesses.push(node);
        }
        Region::Pending(id)
    }

    pub(super) fn resolve(&self, region: Region) -> Option<u32> {
        match region {
            Region::Static | Region::Erased => Some(0),
            Region::Bound { depth: 0, index } if index < self.universals => Some(index + 2),
            Region::Bound { .. } => None,
            Region::Pending(id)
                if id.get().wrapping_sub(self.local_variable_offset + 1) < self.variables =>
            {
                Some(self.universals + (id.get() - self.local_variable_offset) + 1)
            }
            Region::Pending(id) => {
                if let Ok(index) = self
                    .closure_inputs
                    .binary_search_by_key(&id, |&(caller, _)| caller)
                {
                    return Some(self.closure_inputs[index].1);
                }
                let start = self.declaration_offset + self.variables + 1;
                self.declaration_witnesses
                    .get(id.get().checked_sub(start)? as usize)
                    .copied()
            }
        }
    }

    fn resolve_constraint(&mut self, region: Region) -> Option<u32> {
        if let Some(node) = self.resolve(region) {
            return Some(node);
        }
        let regions = self.probe_regions.as_ref()?;
        let region = match region {
            Region::Pending(id) if regions.aliases.contains(&id.get()) => Region::Bound {
                depth: 0,
                index: id.get() - regions.aliases.start,
            },
            _ => region,
        };
        let node = match region {
            Region::Pending(id) if id.get() <= self.declaration_offset => Node::Variable(0),
            Region::Bound { depth: 0, .. } => Node::Universal(0),
            _ => return None,
        };
        if let Some(&id) = regions.nodes.get(&region) {
            return Some(id);
        }
        // A probe borrows only the outer slots its constraints actually use.
        let id = self.node(node);
        self.probe_regions.as_mut()?.nodes.insert(region, id);
        Some(id)
    }

    pub(super) fn runtime_nodes(&self) -> (usize, u32) {
        (self.nodes.len(), self.universals + 2)
    }

    pub(super) fn runtime_edges(&self) -> impl Iterator<Item = (u32, u32)> + '_ {
        self.requirements
            .iter()
            .chain(&self.assumptions)
            .filter(|edge| edge.longer != 1 && edge.shorter != 1)
            .map(|edge| (edge.shorter, edge.longer))
    }

    pub(super) fn runtime_equivalence(&self, equivalence: &mut Equivalence) {
        equivalence.prepare(
            self.nodes.len(),
            &self.assumptions,
            &self.requirements,
            false,
        );
    }

    fn append(&mut self, edge: Edge, assumption: bool, source: Site) {
        if self.requirements.len() + self.assumptions.len() == LIMIT {
            self.overflow = true;
            return;
        }
        if assumption {
            self.assumptions.push(edge);
        } else {
            self.requirements.push(edge);
            self.causes.push(source);
        }
    }

    fn require(&mut self, longer: u32, shorter: u32, source: Site) {
        if (longer != 0 || self.retain_static_sources) && longer != shorter {
            self.append(Edge { longer, shorter }, false, source);
        }
    }

    pub(super) fn require_retained_borrows(
        &mut self,
        typed: &TypedCrate,
        ty: TypeId,
        source: Site,
    ) {
        // Only borrows introduced by this body can point into its frame.
        // A generic type in a captured function signature does not need
        // a static bound merely to store the function pointer.
        if !typed.types.has_regions(ty) {
            return;
        }
        let mut walk = std::mem::take(&mut self.walk);
        for &region in &walk.outlives_summary(typed, ty).free {
            if matches!(region, Region::Pending(_)) {
                self.provenance(Some(region), Region::Static, source);
            }
        }
        self.overflow |= walk.outlives_exhausted();
        self.walk = walk;
    }

    pub(super) fn provenance(&mut self, longer: Option<Region>, shorter: Region, source: Site) {
        if let Some(short) = self.resolve(shorter) {
            let long = longer.and_then(|r| self.resolve(r)).unwrap_or(1);
            self.require(long, short, source);
        }
    }

    pub(super) fn well_formed(
        &mut self,
        typed: &TypedCrate,
        ty: TypeId,
        assumption: bool,
        source: Site,
    ) {
        self.well_formed_in_scope(typed, ty, (assumption, 0), source, |_| true);
    }

    pub(super) fn assume_input_formation(
        &mut self,
        typed: &TypedCrate,
        inputs: store::List,
        source: Site,
    ) {
        // The written input may contain a projection which normalizes away.
        // Its subject and arguments still imply their structural well-formedness.
        let inputs = typed.types.lists.get(inputs);
        let written = inputs
            .iter()
            .any(|&ty| typed.types.contains_projection(ty))
            .then(|| {
                let walk = std::mem::take(&mut self.walk);
                self.walk.include_applied_fields();
                self.walk.use_opaque_results();
                self.walk.include_projection_inputs();
                walk
            });
        for &ty in inputs {
            self.well_formed(typed, ty, true, source);
        }
        if let Some(written) = written {
            self.walk = written;
        }
    }

    /// Requires the formation of `ty`, written under `binders` enclosing
    /// lifetime binders, in the scope outside them.
    pub(super) fn well_formed_under_binders(
        &mut self,
        typed: &TypedCrate,
        ty: TypeId,
        binders: u32,
        source: Site,
    ) {
        self.well_formed_in_scope(typed, ty, (false, binders), source, |_| true);
    }

    pub(super) fn assume_bound_borrows(
        &mut self,
        typed: &TypedCrate,
        ty: TypeId,
        source: Site,
        first: NonZeroU32,
    ) {
        self.well_formed_in_scope(
            typed,
            ty,
            (true, 0),
            source,
            |target| matches!(target, Region::Pending(slot) if slot >= first),
        );
    }

    fn well_formed_in_scope(
        &mut self,
        typed: &TypedCrate,
        ty: TypeId,
        (assumption, binders): (bool, u32),
        source: Site,
        include_target: impl Fn(Region) -> bool,
    ) {
        if !typed.types.has_regions(ty) && !typed.types.has_parameters(ty) {
            return;
        }
        // Formation checks the captured inputs in their declaration scope.
        // A debt that names a lifetime of an enclosing binder belongs to
        // each application that instantiates it, as rustc skips formation
        // obligations with escaping bound lifetimes.
        let quantified = binders != 0;
        let outer = |region| match region {
            Region::Bound { depth, .. } if depth < binders => None,
            Region::Bound { depth, index } => Some(Region::Bound {
                depth: depth - binders,
                index,
            }),
            _ => Some(region),
        };
        let target = |region| outer(region).filter(|&region| include_target(region));
        if let Shape::Reference(_, region, referent) = typed.types.get(ty) {
            if let Shape::Parameter(parameter, _) = typed.types.get(referent) {
                if let Some(shorter) = target(region) {
                    self.relate_parameter(parameter, shorter, assumption, source);
                }
                return;
            }
            if !typed.types.has_regions(referent) && !typed.types.has_parameters(referent) {
                return;
            }
        }
        let mut walk = std::mem::take(&mut self.walk);
        let summary = walk.summary(typed, ty);
        for &(longer, shorter) in &summary.well_formed {
            if let Some((longer, shorter)) = outer(longer).zip(target(shorter)) {
                self.relate_regions(longer, shorter, assumption, false, source);
            }
        }
        if let Some(rigid) = &summary.rigid {
            for &(parameter, shorter) in &rigid.bounds {
                if let Some(shorter) = target(shorter) {
                    self.relate_parameter(parameter, shorter, assumption, source);
                }
            }
            if let Some(projections) = &rigid.projections {
                for &(ty, shorter) in &projections.bounds {
                    if (!quantified || !typed.types.has_regions(ty))
                        && let Some(shorter) = target(shorter)
                    {
                        self.relate_projection(typed, ty, shorter, assumption, source);
                    }
                }
            }
        }
        self.overflow |= walk.exhausted;
        self.walk = walk;
    }

    pub(super) fn predicate(
        &mut self,
        typed: &TypedCrate,
        predicate: Predicate,
        assumption: bool,
        source: Site,
    ) {
        match predicate {
            Predicate::Trait(_) | Predicate::ProjectionEq(..) => {}
            Predicate::ForAll(id) => {
                // Trait clauses go through selection. Outlives assumptions
                // supply their static instance in the surrounding scope.
                if assumption {
                    let clause = typed.quantified(id);
                    match clause.predicate {
                        Predicate::Capability(ty, cap, _) => {
                            self.capabilities.record_quantified(
                                &typed.types,
                                ty,
                                cap,
                                clause.regions,
                            );
                        }
                        Predicate::Type(ty, shorter) => {
                            self.relate_type(typed, ty, shorter, (true, true), source);
                        }
                        Predicate::Region(longer, shorter) => {
                            self.relate_regions(
                                Self::static_instance(longer),
                                Self::static_instance(shorter),
                                true,
                                true,
                                source,
                            );
                        }
                        _ => {}
                    }
                } else {
                    self.unopened_quantifier.get_or_insert(source);
                }
            }
            Predicate::WellFormed(ty) => self.well_formed(typed, ty, assumption, source),
            Predicate::Capability(ty, capability, message) => {
                self.capabilities
                    .record(ty, capability, source, assumption, message);
            }
            Predicate::Region(longer, shorter) => {
                self.relate_regions(longer, shorter, assumption, true, source);
            }
            Predicate::Type(ty, shorter) => {
                self.relate_type(typed, ty, shorter, (assumption, false), source);
            }
        }
    }

    fn static_instance(region: Region) -> Region {
        match region {
            Region::Bound { depth: 0, .. } => Region::Static,
            Region::Bound { depth, index } => Region::Bound {
                depth: depth - 1,
                index,
            },
            _ => region,
        }
    }

    fn relate_type(
        &mut self,
        typed: &TypedCrate,
        ty: TypeId,
        shorter: Region,
        (assumption, quantified): (bool, bool),
        source: Site,
    ) {
        let apply = |region| {
            if quantified {
                Self::static_instance(region)
            } else {
                region
            }
        };
        let local_target = quantified && matches!(shorter, Region::Bound { depth: 0, .. });
        let shorter = apply(shorter);
        let shape = typed.types.get(ty);
        if let Shape::Parameter(parameter, _) = shape {
            self.relate_parameter(parameter, shorter, assumption, source);
            return;
        }
        if !quantified {
            self.well_formed(typed, ty, false, source);
        }
        if let Shape::Object(region, _) = shape {
            self.relate_regions(apply(region), shorter, assumption, false, source);
            return;
        }
        if !assumption
            && !quantified
            && let Shape::Opaque(id, _, lifetimes, _) = shape
        {
            let opaque = typed.opaque_by_id(id);
            // One public promise subsumes the structural obligation on all
            // captures. Multiple promises can provide alternative proofs.
            if let &[Region::Bound { depth: 0, index }] =
                typed.types.region_lists.get(opaque.outlives)
            {
                let captures = typed.types.region_lists.get(lifetimes);
                let longer = opaque.captured_region(captures, index as usize);
                self.relate_regions(longer, shorter, false, false, source);
                return;
            }
        }
        let mut walk = std::mem::take(&mut self.walk);
        let summary = if !assumption && !quantified {
            walk.outlives_summary(typed, ty)
        } else {
            walk.summary(typed, ty)
        };
        if local_target
            && summary
                .free
                .iter()
                .any(|region| matches!(region, Region::Bound { depth: 0, .. }))
        {
            // A dependent subject and target must be proved together in
            // their opened scope before a result can escape that binder.
            self.overflow |= walk.outlives_exhausted();
            self.walk = walk;
            return;
        }
        for &longer in &summary.free {
            self.relate_regions(apply(longer), shorter, assumption, false, source);
        }
        if let Some(rigid) = &summary.rigid {
            for &parameter in &rigid.parameters {
                self.relate_parameter(parameter, shorter, assumption, source);
            }
            if let Some(projections) = &rigid.projections {
                for &ty in &projections.types {
                    // Regional projections need a rebased type identity before
                    // they can become premises of the outer proof.
                    if !quantified || !typed.types.has_regions(ty) {
                        self.relate_projection(typed, ty, shorter, assumption, source);
                    }
                }
            }
        }
        self.overflow |= walk.outlives_exhausted();
        self.walk = walk;
    }

    fn relate_parameter(&mut self, parameter: DefId, shorter: Region, assume: bool, source: Site) {
        let Some(shorter) = self.resolve_constraint(shorter) else {
            return;
        };
        // A rigid parameter contributes an unknown lower bound on all of
        // its contained lifetimes. Only assumptions may relate it to a
        // caller-visible lifetime.
        let longer = self.parameter_node(parameter);
        self.relate_rigid(longer, shorter, assume, source);
    }

    fn parameter_node(&mut self, parameter: DefId) -> u32 {
        if let Some(&node) = self.type_parameters.get(&parameter) {
            node
        } else {
            let node = self.node(Node::Universal(0));
            self.type_parameters.insert(parameter, node);
            node
        }
    }

    fn relate_projection(
        &mut self,
        typed: &TypedCrate,
        ty: TypeId,
        shorter: Region,
        assume: bool,
        source: Site,
    ) {
        let Some(shorter) = self.resolve_constraint(shorter) else {
            return;
        };
        let longer =
            if let Some(&node) = self.type_projections.as_ref().and_then(|map| map.get(&ty)) {
                node
            } else {
                let node = self.node(Node::Universal(0));
                // With Self as the only input, T: 'a implies T::Item: 'a.
                // Keep the implication one-way. Additional trait or family
                // arguments would each have to outlive the target as well.
                if let Shape::Projection(_, subject, store::List::EMPTY, store::List::EMPTY) =
                    typed.types.get(ty)
                    && let Shape::Parameter(parameter, _) = typed.types.get(subject)
                {
                    let input = self.parameter_node(parameter);
                    self.relate_rigid(node, input, true, source);
                }
                self.type_projections
                    .get_or_insert_with(Box::default)
                    .insert(ty, node);
                node
            };
        self.relate_rigid(longer, shorter, assume, source);
    }

    pub(super) fn prove_projection_bound(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        source: Site,
        (ty, shorter): (TypeId, Region),
        implied: &mut Vec<bool>,
    ) -> Result<()> {
        if !matches!(typed.types.get(ty), Shape::Projection(..)) {
            return Ok(());
        }
        let first = self.requirement_count();
        self.require_projection_inputs(typed, source, ty, shorter)?;
        self.implied_outlives(graph, source, first, implied)?;
        if implied.iter().all(|&holds| holds) {
            self.relate_projection(typed, ty, shorter, true, source);
        }
        Ok(())
    }

    fn require_projection_inputs(
        &mut self,
        typed: &TypedCrate,
        source: Site,
        ty: TypeId,
        shorter: Region,
    ) -> Result<()> {
        let Shape::Projection(_, subject, lifetimes, arguments) = typed.types.get(ty) else {
            return Ok(());
        };
        // The projection can outlive the target through its own bounds
        // or because every input to its trait application outlives it.
        // Prove the second case from the caller's existing premises.
        let (family_regions, family_arguments) = typed.types.arguments.family_arguments(arguments);
        for &region in typed
            .types
            .region_lists
            .get(lifetimes)
            .iter()
            .chain(typed.types.region_lists.get(family_regions))
        {
            self.relate_regions(region, shorter, false, false, source);
        }
        self.relate_type(typed, subject, shorter, (false, false), source);
        for &argument in typed
            .types
            .arguments
            .get(arguments)
            .iter()
            .chain(typed.types.arguments.get(family_arguments))
        {
            if let super::declarations::generics::Argument::Type(argument) = argument {
                self.relate_type(
                    typed,
                    argument.resolved_type()?,
                    shorter,
                    (false, false),
                    source,
                );
            }
        }
        Ok(())
    }

    // The call may spell a projection with a fresh lifetime while its
    // caller spells it with a universal. Equating the trait inputs makes
    // the two projections the same type. The solver must still prove every
    // region requirement that supplied the equality.
    fn equate_projection_applications(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        source: Site,
    ) -> Result<bool> {
        let Some(nodes) = self.type_projections.as_ref().filter(|map| map.len() > 1) else {
            return Ok(false);
        };
        let mut classes = None;
        let mut applications = HashMap::default();
        let mut aliases = Vec::new();
        let mut work = LIMIT;
        for (&ty, &node) in nodes.iter() {
            let Shape::Projection(member, subject, lifetimes, arguments) = typed.types.get(ty)
            else {
                continue;
            };
            if lifetimes == store::List::EMPTY {
                continue;
            }
            let inputs = typed.types.region_lists.get(lifetimes);
            work = work
                .checked_sub(inputs.len())
                .ok_or_else(|| graph.type_diagnostic(source, BUDGET))?;
            let classes = classes.get_or_insert_with(|| {
                solve::equivalent_regions(self.nodes.len(), &self.assumptions, &self.requirements)
            });
            let Some(regions) = inputs
                .iter()
                .map(|&region| {
                    let id = self.resolve(region)?;
                    (region != Region::Erased).then_some(classes[id as usize])
                })
                .collect::<Option<Vec<_>>>()
            else {
                continue;
            };
            let first = *applications
                .entry((member, subject, arguments, regions))
                .or_insert(node);
            if node != first {
                aliases.push((node, first));
            }
        }
        for &(left, right) in &aliases {
            self.relate_rigid(left, right, true, source);
            self.relate_rigid(right, left, true, source);
        }
        Ok(!aliases.is_empty())
    }

    // A projection bound can also follow from all the inputs of its
    // application. Query the rejected demands together, so no demand can
    // serve as a premise for another in the same round.
    fn prove_rejected_projections(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        source: Site,
        rejected: &[Edge],
    ) -> Result<bool> {
        let Some(nodes) = self.type_projections.as_deref() else {
            return Ok(false);
        };
        let by_node: HashMap<_, _> = nodes.iter().map(|(&ty, &node)| (node, ty)).collect();
        let first = self.requirement_count();
        let mut demands = Vec::new();
        let mut seen = HashSet::default();
        let mut inputs = types::Walk::signature_export();
        for mut edge in rejected.iter().copied() {
            let Some(&ty) = by_node.get(&edge.longer) else {
                continue;
            };
            // When every input is 'static, a projection outlives every
            // fresh placeholder. Prove that once for the whole binder
            // without exposing any placeholder to an earlier universe.
            if matches!(self.nodes[edge.shorter as usize], Node::Universal(1..)) {
                edge.shorter = 0;
            }
            let shorter = match edge.shorter {
                0 => Region::Static,
                id if id >= 2 && id - 2 < self.universals => Region::Bound {
                    depth: 0,
                    index: id - 2,
                },
                _ => continue,
            };
            if !seen.insert((ty, shorter))
                || inputs.any_free_region(typed, ty, |region| self.resolve(region).is_none())
            {
                continue;
            }
            if inputs.exhausted {
                return Err(graph.type_diagnostic(source, BUDGET));
            }
            let start = self.requirement_count() - first;
            self.require_projection_inputs(typed, source, ty, shorter)?;
            demands.push((edge, start..self.requirement_count() - first));
        }
        if demands.is_empty() {
            return Ok(false);
        }
        let queries: Vec<_> = self.requirements[first..].to_vec();
        let mut implied = Vec::new();
        self.implied_outlives(graph, source, first, &mut implied)?;
        let mut added = false;
        for (edge, range) in demands {
            let mut has_variables = false;
            let holds = range.clone().all(|index| {
                if implied[index] {
                    return true;
                }
                if matches!(
                    (
                        self.nodes[queries[index].longer as usize],
                        self.nodes[queries[index].shorter as usize],
                    ),
                    (Node::Variable(_), _) | (_, Node::Variable(_))
                ) {
                    has_variables = true;
                    return true;
                }
                false
            });
            if holds {
                self.append(edge, true, source);
                if has_variables {
                    // An inferred lifetime input is constrained by the body's
                    // requirements rather than its assumptions; prove it there.
                    for index in range {
                        if !implied[index] {
                            let query = queries[index];
                            self.require(query.longer, query.shorter, source);
                        }
                    }
                }
                added = true;
            }
        }
        Ok(added)
    }

    fn relate_rigid(&mut self, longer: u32, shorter: u32, assume: bool, source: Site) {
        if assume {
            self.append(Edge { longer, shorter }, true, source);
        } else {
            self.require(longer, shorter, source);
        }
    }

    // A field bound on an associated result can follow from a declared
    // equality even when the receiver contains a short borrow. Prove the
    // right-hand sides first, under the declaration's premises alone.
    pub(super) fn prove_static_equations(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        source: Site,
        equations: impl Iterator<Item = (TypeId, TypeId)>,
    ) -> Result<()> {
        let first = self.requirement_count();
        let mut queries = Vec::new();
        for (projection, value) in equations {
            let start = self.requirement_count() - first;
            self.require_static_type(typed, graph, source, (value, 0), false)?;
            queries.push((projection, start..self.requirement_count() - first));
        }
        if queries.is_empty() {
            return Ok(());
        }
        let mut implied = Vec::new();
        self.implied_outlives(graph, source, first, &mut implied)?;
        for (projection, range) in queries {
            if implied[range].iter().all(|&holds| holds) {
                self.relate_projection(typed, projection, Region::Static, true, source);
            }
        }
        Ok(())
    }

    pub(super) fn require_static_type(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        source: Site,
        (ty, nesting): (TypeId, u32),
        well_formed: bool,
    ) -> Result<()> {
        if let Shape::Parameter(parameter, _) = typed.types.get(ty) {
            if !well_formed {
                self.relate_parameter(parameter, Region::Static, false, source);
            }
            return Ok(());
        }
        let mut walk = std::mem::take(&mut self.walk);
        let summary = if well_formed || !typed.types.has_regions(ty) {
            walk.summary(typed, ty)
        } else {
            walk.outlives_summary(typed, ty)
        };
        let free = summary.free.iter().copied().filter(|_| !well_formed);
        let fields = summary.well_formed.iter().filter_map(|&(longer, shorter)| {
            (well_formed && shorter == Region::Static).then_some(longer)
        });
        for region in free.chain(fields) {
            let region = match region {
                Region::Bound { depth, index } => {
                    let depth = depth
                        .checked_sub(nesting)
                        .ok_or_else(|| graph.type_diagnostic(source, OUTLIVES))?;
                    Region::Bound { depth, index }
                }
                region => region,
            };
            self.relate_regions(region, Region::Static, false, false, source);
        }
        if let Some(rigid) = &summary.rigid {
            let free = rigid.parameters.iter().copied().filter(|_| !well_formed);
            let fields = rigid.bounds.iter().filter_map(|&(parameter, shorter)| {
                (well_formed && shorter == Region::Static).then_some(parameter)
            });
            for parameter in free.chain(fields) {
                self.relate_parameter(parameter, Region::Static, false, source);
            }
            if let Some(projections) = &rigid.projections {
                let free = projections.types.iter().copied().filter(|_| !well_formed);
                let fields = projections.bounds.iter().filter_map(|&(ty, shorter)| {
                    (well_formed && shorter == Region::Static).then_some(ty)
                });
                for ty in free.chain(fields) {
                    self.relate_projection(typed, ty, Region::Static, false, source);
                }
            }
        }
        self.overflow |= walk.outlives_exhausted();
        self.walk = walk;
        Ok(())
    }

    fn relate_regions(
        &mut self,
        longer: Region,
        shorter: Region,
        assume: bool,
        explicit: bool,
        source: Site,
    ) {
        if let (Some(longer), Some(shorter)) = (
            self.resolve_constraint(longer),
            self.resolve_constraint(shorter),
        ) {
            if assume {
                if explicit || (longer != 0 && longer != shorter) {
                    self.append(Edge { longer, shorter }, true, source);
                }
            } else {
                self.require(longer, shorter, source);
            }
        }
    }

    pub(super) fn signature(
        &mut self,
        typed: &TypedCrate,
        signature: TypeId,
        def: DefId,
        source: Site,
    ) {
        let Shape::Function {
            parameters, result, ..
        } = typed.types.get(signature)
        else {
            unreachable!()
        };
        let mut enclosing = 0;
        if let Some(owner) = typed
            .closure_contract_owners
            .as_ref()
            .and_then(|owners| owners.get(&def))
        {
            // Signature import preserves the enclosing function's universal
            // prefix. Use its declared signature so the premises come from
            // source types, including when the body inferred an opaque result.
            self.signature_predicates(typed, *owner);
            // The defining impl's input can imply bounds without naming them
            // on the method, even for an associated call with no receiver.
            for &ty in typed
                .types
                .lists
                .get(typed.associated.method_inputs(*owner))
            {
                self.well_formed(typed, ty, true, source);
            }
            let Some(Shape::Item(_, signature, ..)) =
                typed.definitions[owner.index()].map(|item| typed.types.get(item))
            else {
                unreachable!("implied signature predicates require a function item");
            };
            let Shape::Function {
                parameters,
                result,
                binders,
                ..
            } = typed.types.get(signature)
            else {
                unreachable!();
            };
            enclosing = typed
                .contracts
                .body_universals
                .get(owner)
                .copied()
                .unwrap_or(binders);
            if let Some(implied) = typed.contracts.nominal_implied_types.get(owner) {
                let in_enclosing = |region| match region {
                    Region::Static | Region::Erased => true,
                    Region::Bound { depth: 0, index } => index < enclosing,
                    _ => false,
                };
                let mut walk = std::mem::take(&mut self.walk);
                let mut inherited = Vec::new();
                for &predicate in implied {
                    // These premises use the same rigid type parameters and
                    // universal prefix in both bodies, with no local region slots.
                    let ok = match predicate {
                        Predicate::Type(ty, shorter) => {
                            in_enclosing(shorter)
                                && !walk.any_free_region(typed, ty, |region| !in_enclosing(region))
                        }
                        Predicate::Region(longer, shorter) => {
                            in_enclosing(longer) && in_enclosing(shorter)
                        }
                        Predicate::WellFormed(ty) => {
                            !walk.any_free_region(typed, ty, |region| !in_enclosing(region))
                        }
                        _ => false,
                    };
                    if ok {
                        inherited.push(predicate);
                    }
                }
                self.overflow |= walk.exhausted;
                self.walk = walk;
                for predicate in inherited {
                    self.predicate(typed, predicate, true, source);
                }
            }
            for ty in typed
                .types
                .lists
                .get(parameters)
                .iter()
                .copied()
                .chain([result])
            {
                self.well_formed(typed, ty, true, source);
            }
        }
        self.signature_predicates(typed, def);
        if let Some(implied) = typed.contracts.nominal_implied_types.get(&def) {
            for &predicate in implied {
                self.predicate(typed, predicate, true, source);
            }
        }
        for &ty in typed.types.lists.get(typed.associated.method_inputs(def)) {
            self.well_formed(typed, ty, true, source);
        }
        if enclosing != 0 {
            // The closure may assume a type outlives an input or that its
            // late-bound arguments are well formed. Its written signature
            // cannot give two independent outer lifetimes a new ordering.
            let start = self.assumptions.len();
            let mut current = def;
            while let Some(&(parent, inputs)) = typed
                .contracts
                .enclosing_inputs
                .get()
                .and_then(|m| m.get(&current))
            {
                self.assume_input_formation(typed, inputs, source);
                current = parent;
            }
            self.assume_input_formation(typed, parameters, source);
            self.well_formed(typed, result, true, source);
            self.assumptions
                .extract_if(start.., |edge| {
                    edge.longer < enclosing + 2 && edge.shorter < enclosing + 2
                })
                .for_each(drop);
            return;
        }
        self.assume_input_formation(typed, parameters, source);
        if !typed.aggregates.constructors.contains_key(&def) {
            for &ty in typed.types.lists.get(parameters) {
                self.well_formed(typed, ty, false, source);
            }
        }
        self.well_formed(typed, result, true, source);
    }

    fn signature_predicates(&mut self, typed: &TypedCrate, def: DefId) {
        if let Some(signature) = typed.contracts.signatures.get(&def) {
            for &(site, predicate) in &signature.predicates {
                self.predicate(typed, predicate, true, site);
            }
        }
    }

    pub(super) fn facts(&mut self, typed: &TypedCrate, facts: &[RegionFact], body: Site) {
        for &fact in facts {
            match fact {
                RegionFact::Equal {
                    source, regions, ..
                }
                | RegionFact::AliasEqual {
                    source, regions, ..
                } => {
                    let [left, right] = RegionFact::equality_regions(regions);
                    self.relate_regions(left, right, false, false, source);
                    self.relate_regions(right, left, false, false, source);
                }
                RegionFact::FamilyRegion {
                    source, regions, ..
                } => {
                    let [longer, shorter] = RegionFact::equality_regions(regions);
                    let first = self.requirement_count();
                    self.relate_regions(longer, shorter, false, true, source);
                    self.record_family_requirements(first);
                }
                RegionFact::ClosureReceiver { lexical, input, .. } => {
                    let lexical = Region::Bound {
                        depth: 0,
                        index: lexical,
                    };
                    let input = Region::Bound {
                        depth: 0,
                        index: input,
                    };
                    self.relate_regions(lexical, input, true, false, body);
                    self.relate_regions(input, lexical, true, false, body);
                }
                RegionFact::BoundInput {
                    source, ty, first, ..
                } => {
                    self.assume_bound_borrows(typed, ty, source, first);
                }
                RegionFact::FamilyType {
                    source, ty, target, ..
                } => {
                    let first = self.requirement_count();
                    self.predicate(
                        typed,
                        Predicate::Type(ty, RegionFact::unpack_region(target)),
                        false,
                        source,
                    );
                    self.record_family_requirements(first);
                }
                RegionFact::Coercion {
                    actual,
                    expected,
                    source,
                    kind,
                    ..
                } => {
                    self.convert(typed, actual, expected, kind, source, body);
                }
                RegionFact::DiscardedRepeat {
                    source,
                    actual,
                    expected,
                    first,
                    ..
                } => {
                    self.compare_with_free(typed, actual, expected, source, Some(first));
                }
                RegionFact::Variable { .. }
                | RegionFact::ClosureInput { .. }
                | RegionFact::ClosureArgument { .. }
                | RegionFact::ClosureCapture { .. }
                | RegionFact::ClosureRequirement { .. } => {}
            }
        }
    }

    pub(super) fn finish(
        &mut self,
        graph: &Graph,
        out: &mut Contracts,
        source: Site,
    ) -> Result<()> {
        self.check(graph, source)?;
        self.publish(out, source);
        Ok(())
    }

    pub(super) fn finish_initializer(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        out: &mut Contracts,
        source: Site,
    ) -> Result<()> {
        self.check_initializer(typed, graph, source)?;
        self.publish(out, source);
        Ok(())
    }

    fn publish(&mut self, out: &mut Contracts, source: Site) {
        let mut body = Body {
            source,
            universals: self.universals,
            variables: self.variables,
            first_variable: self.first_variable,
            nodes: out.nodes.len()..0,
            assumptions: out.assumptions.len()..0,
            requirements: out.requirements.len()..0,
        };
        self.assumptions
            .sort_unstable_by_key(|e| (e.longer, e.shorter));
        self.requirements
            .sort_unstable_by_key(|e| (e.longer, e.shorter));
        out.nodes.extend_from_slice(&self.nodes);
        out.assumptions.extend_from_slice(&self.assumptions);
        out.requirements.extend_from_slice(&self.requirements);
        body.nodes.end = out.nodes.len();
        body.assumptions.end = out.assumptions.len();
        body.requirements.end = out.requirements.len();
        out.bodies.push(body);
    }

    pub(super) fn check(&mut self, graph: &Graph, source: Site) -> Result<()> {
        self.solve_outlives(
            graph,
            source,
            OutlivesScope::Premises,
            Self::outlives_message,
        )
    }

    /// Checks an initializer's body proof, which has no function to
    /// attribute a failure to.
    pub(super) fn check_initializer(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        source: Site,
    ) -> Result<()> {
        self.solve_outlives(
            graph,
            source,
            OutlivesScope::Projections(typed),
            Self::outlives_message,
        )
    }

    pub(super) fn check_body(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        function: &super::Function,
        facts: &[RegionFact],
    ) -> Result<()> {
        self.infer_nominal_capability_regions(typed, facts);
        self.solve_outlives(
            graph,
            function.body,
            OutlivesScope::Body(typed, function, facts),
            |proof, failed| {
                if proof.failed_alias_equation(failed, facts) {
                    "source caller inputs do not prove its lifetime alias equations"
                } else {
                    proof.outlives_message(failed)
                }
            },
        )
    }

    fn failed_alias_equation(&self, failed: usize, facts: &[RegionFact]) -> bool {
        let edge = self.requirements[failed];
        let source = self.causes[failed];
        facts.iter().any(|&fact| {
            let RegionFact::AliasEqual {
                source: site,
                regions,
                ..
            } = fact
            else {
                return false;
            };
            if site != source {
                return false;
            }
            let [left, right] = RegionFact::equality_regions(regions).map(|r| self.resolve(r));
            matches!((left, right), (Some(a), Some(b)) if
                (edge.longer, edge.shorter) == (a, b) || (edge.longer, edge.shorter) == (b, a))
        })
    }

    fn outlives_message(&self, failed: usize) -> &'static str {
        let index = self
            .family_requirements
            .partition_point(|range| range.end <= failed);
        if self
            .family_requirements
            .get(index)
            .is_some_and(|range| range.contains(&failed))
        {
            return super::declarations::traits::projections::ASSOCIATED_LIFETIME;
        }
        let longer = self.requirements[failed].longer;
        // A structural link to Self is not a declared lifetime bound.
        if self.assumptions.iter().any(|edge| {
            edge.longer == longer
                && !self
                    .type_parameters
                    .values()
                    .any(|&node| node == edge.shorter)
        }) && self
            .type_projections
            .as_ref()
            .is_some_and(|projections| projections.values().any(|&node| node == longer))
        {
            TYPE_OUTLIVES
        } else {
            OUTLIVES
        }
    }

    pub(super) fn check_outlives(
        &mut self,
        graph: &Graph,
        source: Site,
        message: &str,
    ) -> Result<()> {
        self.check_outlives_with(graph, source, |_, _| message)
    }

    pub(super) fn requirement_count(&self) -> usize {
        self.requirements.len()
    }

    pub(super) fn collect_projection_demands(&self, roots: &mut Vec<TypeId>) {
        let Some(projections) = self
            .type_projections
            .as_deref()
            .filter(|map| !map.is_empty())
        else {
            return;
        };
        let demanded: HashSet<_> = self.requirements.iter().map(|edge| edge.longer).collect();
        roots.extend(
            projections
                .iter()
                .filter_map(|(&ty, node)| demanded.contains(node).then_some(ty)),
        );
        roots.sort_unstable_by_key(|ty| ty.index());
    }

    fn record_family_requirements(&mut self, first: usize) {
        let end = self.requirements.len();
        if first < end {
            self.family_requirements.push(first..end);
        }
    }

    pub(in crate::names::types) fn implied_outlives(
        &mut self,
        graph: &Graph,
        source: Site,
        first: usize,
        implied: &mut Vec<bool>,
    ) -> Result<()> {
        if self.overflow {
            return Err(graph.type_diagnostic(source, BUDGET));
        }
        let result = self.solver.implied_edges(
            self.nodes.len(),
            &self.assumptions,
            &self.requirements[first..],
            implied,
        );
        self.requirements.truncate(first);
        self.causes.truncate(first);
        result.map_err(|_| graph.type_diagnostic(source, BUDGET))
    }

    pub(super) fn retain_conditional_copies(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        body: Site,
        instance: Option<&super::instances::Instance>,
    ) -> Result<()> {
        let Some(candidates) = typed
            .contracts
            .conditional_copies
            .as_ref()
            .and_then(|entries| entries.get(&body))
        else {
            return Ok(());
        };
        let original = self.requirements.len();
        let assumptions = self.assumptions.len();
        let mut ranges = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            let start = self.requirements.len() - original;
            for &predicate in &candidate.regions {
                self.predicate(typed, predicate, false, body);
            }
            ranges.push(start..self.requirements.len() - original);
        }
        // The caller has checked the body's lifetime constraints. Its
        // equations also relate the inferred lifetimes in Copy impl inputs.
        self.assumptions
            .extend_from_slice(&self.requirements[..original]);
        let mut implied = Vec::new();
        let result = self.implied_outlives(graph, body, original, &mut implied);
        self.assumptions.truncate(assumptions);
        result?;
        for (candidate, range) in candidates.iter().zip(ranges) {
            if implied[range].iter().all(|&holds| holds) {
                // The predicates use the template's lifetime slots. The
                // value read by a concrete body uses its selected type.
                let ty = instance.map_or(candidate.ty, |instance| instance.ty(candidate.ty));
                self.capabilities.record(
                    ty,
                    Capability::Copy,
                    body,
                    true,
                    CapabilityCause::Argument,
                );
            }
        }
        Ok(())
    }

    pub(super) fn outlives_satisfiable(&mut self, graph: &Graph, source: Site) -> Result<bool> {
        if self.overflow {
            return Err(graph.type_diagnostic(source, BUDGET));
        }
        if self.unopened_quantifier.is_some() {
            return Ok(false);
        }
        match self
            .solver
            .check(&self.nodes, &self.assumptions, &self.requirements)
        {
            Ok(()) => Ok(true),
            Err(solve::Failure::Edge(_)) => Ok(false),
            Err(solve::Failure::Budget) => Err(graph.type_diagnostic(source, BUDGET)),
        }
    }

    pub(super) fn relabel_requirements(&mut self, start: usize, source: Site) {
        self.causes[start..].fill(source);
    }

    pub(super) fn relabel_dependent_initializer(&mut self, typed: &TypedCrate, root: Site) {
        let Some(constants) = typed
            .traits
            .constants
            .as_ref()
            .filter(|constants| constants.dependencies.contains_key(&root))
        else {
            return;
        };
        for cause in &mut self.causes {
            if constants
                .use_at(*cause)
                .is_some_and(|(_, dispatch)| dispatch.is_none())
            {
                *cause = root;
            }
        }
    }

    pub(super) fn check_outlives_with<'message>(
        &mut self,
        graph: &Graph,
        source: Site,
        message: impl FnOnce(&Self, usize) -> &'message str,
    ) -> Result<()> {
        self.solve_outlives(graph, source, OutlivesScope::Premises, message)
    }

    /// Checks a declaration's formation proof. As in a body, a projection
    /// bound that no premise states can follow from the inputs of its
    /// application.
    pub(super) fn check_formation_outlives_with<'message>(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        source: Site,
        message: impl FnOnce(&Self, usize) -> &'message str,
    ) -> Result<()> {
        self.solve_outlives(graph, source, OutlivesScope::Projections(typed), message)
    }

    fn solve_outlives<'message>(
        &mut self,
        graph: &Graph,
        source: Site,
        scope: OutlivesScope<'_>,
        message: impl FnOnce(&Self, usize) -> &'message str,
    ) -> Result<()> {
        if self.overflow {
            return Err(graph.type_diagnostic(source, BUDGET));
        }
        if let Some(source) = self.unopened_quantifier {
            return Err(
                graph.type_diagnostic(source, "quantified requirement needs a scoped proof")
            );
        }
        let (typed, function) = match scope {
            OutlivesScope::Premises => (None, None),
            OutlivesScope::Projections(typed) => (Some(typed), None),
            OutlivesScope::Body(typed, function, facts) => {
                (Some(typed), Some((typed, function, facts)))
            }
        };
        let projections = typed.filter(|_| {
            self.type_projections
                .as_ref()
                .is_some_and(|nodes| !nodes.is_empty())
        });
        let mut rejected = Vec::new();
        let mut result = self.solver.check_ordered(
            &self.nodes,
            &self.assumptions,
            &self.requirements,
            u32::min,
            projections.is_some().then_some(&mut rejected),
        );
        // Each round assumes only the bounds whose inputs the earlier premises
        // prove. A projection whose subject is itself a projection can use
        // the subject's bound from an earlier round.
        let mut first = true;
        while let Err(solve::Failure::Edge(_)) = result
            && !rejected.is_empty()
            && let Some(typed) = projections
        {
            // Only a failed proof needs to compare projection inputs, and
            // their lifetime equivalence is fixed across the proof rounds.
            let equated = first && self.equate_projection_applications(typed, graph, source)?;
            first = false;
            if !equated && !self.prove_rejected_projections(typed, graph, source, &rejected)? {
                break;
            }
            if self.overflow {
                return Err(graph.type_diagnostic(source, BUDGET));
            }
            rejected.clear();
            result = self.solver.check_ordered(
                &self.nodes,
                &self.assumptions,
                &self.requirements,
                u32::min,
                Some(&mut rejected),
            );
        }
        result.map_err(|failure| match failure {
            solve::Failure::Edge(index) => {
                let index = function.map_or(index, |(typed, function, _)| {
                    self.return_tuple_failure(typed, function, graph, index)
                });
                let message = message(self, index);
                let body = function
                    .map(|(typed, function, facts)| diagnostic::Body::new(typed, function, facts));
                if matches!(message, OUTLIVES | TYPE_OUTLIVES)
                    && let Some(operand) = body.and_then(|body| {
                        self.closure_call_cause(body, graph, source, index)
                            .or_else(|| self.projected_call_cause(body, graph, source, index))
                    })
                {
                    return graph.type_diagnostic(operand, OUTLIVES);
                }
                graph.type_diagnostic(self.outlives_cause(graph, source, index, body), message)
            }
            solve::Failure::Budget => graph.type_diagnostic(source, BUDGET),
        })
    }
}

impl Contracts {
    pub(crate) fn write(&self, output: impl Write) -> io::Result<()> {
        let mut out = BufWriter::new(output);
        writeln!(out, "regions-crate 1")?;
        for (index, body) in self.bodies.iter().enumerate() {
            writeln!(out, "body {index} source={}", body.source)?;
            for index in 0..body.universals {
                writeln!(out, "  universal b{index}=g{}", index + 2)?;
            }
            for index in 0..body.variables {
                writeln!(
                    out,
                    "  variable r{}=g{}",
                    body.first_variable + index,
                    body.universals + index + 2
                )?;
            }
            for (index, node) in self.nodes[body.nodes.clone()].iter().enumerate() {
                match node {
                    Node::Static => writeln!(out, "  region g{index} static")?,
                    Node::Local => writeln!(out, "  region g{index} local")?,
                    Node::Universal(u) => {
                        writeln!(out, "  region g{index} universal universe={u}")?;
                    }
                    Node::Variable(u) => writeln!(out, "  region g{index} variable universe={u}")?,
                }
            }
            for (name, edges) in [
                ("assume", &self.assumptions[body.assumptions.clone()]),
                ("require", &self.requirements[body.requirements.clone()]),
            ] {
                for Edge { longer, shorter } in edges {
                    writeln!(out, "  {name} g{longer}:g{shorter}")?;
                }
            }
            writeln!(out, "end-body")?;
        }
        out.write_all(b"eof ")?;
        self.write_counts(&mut out)?;
        out.flush()
    }

    pub(crate) fn write_counts(&self, mut out: impl Write) -> io::Result<()> {
        let mut universals = 0u64;
        let mut variables = 0u64;
        for body in &self.bodies {
            universals += u64::from(body.universals);
            variables += u64::from(body.variables);
        }
        writeln!(
            out,
            "bodies={} universals={universals} variables={variables} regions={} assumptions={} requirements={}",
            self.bodies.len(),
            self.nodes.len(),
            self.assumptions.len(),
            self.requirements.len()
        )
    }
}

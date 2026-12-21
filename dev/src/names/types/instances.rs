use crate::names::source_bindings::SourceIntrinsic;
use crate::names::types::FactResult;
use crate::source::output_index;
mod async_drop;
pub(super) use async_drop::{
    AsyncDropBody, AsyncDropComponents, Component, ComponentPlace, ComponentsKind,
};
mod callable;
mod clone;
mod comparison;
pub(super) use comparison::ComparisonCalls;
mod constants;
mod dependencies;
mod intrinsic;
mod iteration;
mod resumable;
pub(super) use intrinsic::const_select_parameters;
pub(super) use intrinsic::{AtomicInstance, Intrinsic, IntrinsicOp};
pub(super) mod object;
mod opaque;
pub(super) use opaque::Storage as OpaqueStorage;

use super::constants::{ConstantCallable, RuntimeConstants};
use super::declarations::generics::{Argument, ConstArgument, substitute::Substitute};
use super::regions::substitute::Substituter;
use super::store::{List, Primitive, Shape};
use super::terms::{Term, Terms};
use super::{
    Checker, ClosureId, DefId, Function, Graph, HashMap, HashSet, Missing, Namespace, NodeLink,
    NonZeroU32, Region, Result, Scalar, ScalarKind, Site, TypeId, TypedCrate, Types, declarations,
    ir, layout, regions, store, table_slot,
};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

struct TableImplementation {
    inputs: (DefId, List, List),
    implementation: declarations::traits::Implementation,
    captures: (List, List),
}

pub(super) struct Template {
    parameters: Box<[(DefId, u32)]>,
    enclosing: Option<DefId>,
    pub(super) types: Vec<TypeId>,
    pub(super) promotions: Vec<(Site, Site)>,
}

impl Template {
    pub(super) fn has_parameters(&self) -> bool {
        !self.parameters.is_empty()
    }

    pub(super) fn argument(
        &self,
        templates: &HashMap<DefId, Self>,
        applied: &[Argument],
        parameter: DefId,
    ) -> Option<Argument> {
        let formals = self.formals(templates);
        let index = formals
            .binary_search_by_key(&parameter, |&(def, _)| def)
            .ok()?;
        applied.get(formals[index].1 as usize).copied()
    }
    pub(super) fn metadata_parameters<'a>(
        &'a self,
        templates: &'a HashMap<DefId, Self>,
    ) -> &'a [(DefId, u32)] {
        self.formals(templates)
    }

    fn formals<'a>(&'a self, templates: &'a HashMap<DefId, Self>) -> &'a [(DefId, u32)] {
        &self
            .enclosing
            .map_or(self, |owner| &templates[&owner])
            .parameters
    }

    pub(super) fn new(parameters: impl Iterator<Item = DefId>) -> Self {
        let mut parameters: Vec<_> = parameters
            .enumerate()
            .map(|(index, def)| (def, crate::arena_index::offset(index)))
            .collect();
        parameters.sort_unstable_by_key(|&(def, _)| def);
        Self {
            parameters: parameters.into_boxed_slice(),
            enclosing: None,
            types: Vec::new(),
            promotions: Vec::new(),
        }
    }

    pub(super) fn closure(enclosing: DefId, types: Vec<TypeId>) -> Self {
        Self {
            parameters: Box::default(),
            enclosing: Some(enclosing),
            types,
            promotions: Vec::new(),
        }
    }

    pub(super) fn complete_closure(&mut self, owner: DefId, types: Vec<TypeId>) {
        debug_assert_eq!(self.enclosing, Some(owner));
        self.types = types;
    }

    pub(super) fn rigid_inputs(
        &self,
        typed: &TypedCrate,
        graph: &Graph,
    ) -> FactResult<Vec<Argument>> {
        let mut arguments = vec![Argument::Type(store::UNIT.into()); self.parameters.len()];
        for &(def, index) in &self.parameters {
            arguments[index as usize] = if graph.def(def).namespace == Namespace::Value {
                Argument::Const(ConstArgument::Parameter(def))
            } else {
                Argument::Type(typed.definition_type(def)?.into())
            };
        }
        Ok(arguments)
    }
}

pub(super) struct Instance {
    pub(super) def: DefId,
    pub(super) symbol: DefId,
    pub(super) signature: TypeId,
    pub(super) ordinal: u32,
    pub(super) arguments: List,
    substitution: InstanceSubstitution,
    capture_calls: Option<Box<CaptureCalls>>,
    use_kind: BodyUse,
}

enum CaptureCalls {
    Source(HashMap<Site, TypeId>),
    Imported(BTreeMap<u32, (TypeId, Option<DefId>)>),
}

#[derive(Clone, Copy)]
struct BoundCall {
    signature: TypeId,
    borrow: Option<TypeId>,
    value: Option<u32>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BodyUse {
    Referenced,
    Closure,
    ForwardingOnly,
}

#[derive(Clone, Default)]
struct Substitution {
    types: Box<[(TypeId, TypeId)]>,
    constants: Box<[(DefId, InstanceConstant)]>,
}

#[derive(Clone, Copy)]
pub(super) enum InstanceConstant {
    Scalar(u32),
    Variant(u32),
    Aggregate(u32),
}

enum InstanceSubstitution {
    Owned(Substitution),
    Shared(Arc<Substitution>),
}

impl InstanceSubstitution {
    const SHARED_BYTES: usize = size_of::<Substitution>() + 2 * size_of::<usize>();

    fn get(&self) -> &Substitution {
        match self {
            Self::Owned(substitution) => substitution,
            Self::Shared(substitution) => substitution,
        }
    }

    fn reuse_storage(&self) -> usize {
        match self {
            Self::Owned(substitution) => Self::SHARED_BYTES.min(
                size_of_val(substitution.types.as_ref())
                    + size_of_val(substitution.constants.as_ref()),
            ),
            Self::Shared(_) => 0,
        }
    }

    fn reuse(&mut self, storage: usize) -> Self {
        if let Self::Owned(substitution) = self {
            if storage < Self::SHARED_BYTES {
                return Self::Owned(substitution.clone());
            }
            *self = Self::Shared(Arc::new(std::mem::take(substitution)));
        }
        let Self::Shared(substitution) = self else {
            unreachable!()
        };
        Self::Shared(Arc::clone(substitution))
    }
}

impl Instance {
    pub(super) fn needs_native_body(&self) -> bool {
        self.use_kind != BodyUse::ForwardingOnly
    }

    pub(super) fn ty(&self, ty: TypeId) -> TypeId {
        let types = &self.substitution.get().types;
        types
            .binary_search_by_key(&ty.index(), |(template, _)| template.index())
            .map_or(ty, |index| types[index].1)
    }

    pub(super) fn capture_call(&self, site: Site) -> Option<TypeId> {
        match self.capture_calls.as_deref()? {
            CaptureCalls::Source(calls) => calls.get(&site).copied(),
            CaptureCalls::Imported(_) => None,
        }
    }

    pub(super) fn imported_capture_calls(
        &self,
    ) -> impl Iterator<Item = (u32, TypeId, Option<DefId>)> + '_ {
        self.capture_calls
            .as_deref()
            .and_then(|calls| match calls {
                CaptureCalls::Imported(calls) => Some(calls.iter()),
                CaptureCalls::Source(_) => None,
            })
            .into_iter()
            .flatten()
            .map(|(&value, &(signature, adapter))| (value, signature, adapter))
    }

    /// The instance's arguments with their free lifetimes erased. A
    /// caller-scoped instance keeps its caller's lifetimes for executable
    /// selection. Constant evaluation follows the template's region proof,
    /// as rustc evaluates constants with erased regions, so it reads the
    /// application of an unscoped instance.
    pub(super) fn erased_arguments(&self, types: &mut Types) -> FactResult<List> {
        let arguments = types.arguments.get(self.arguments).to_vec();
        let mut regions = Substituter::default();
        let mut erased = Vec::with_capacity(arguments.len());
        for &argument in &arguments {
            erased.push(match argument {
                Argument::Type(ty) => Argument::Type(
                    regions
                        .rewrite(types, ty.resolved_type()?, 0, &erase_free_region)
                        .into(),
                ),
                Argument::Const(_) => argument,
            });
        }
        Ok(if erased == arguments {
            self.arguments
        } else {
            types.arguments.intern(&erased)
        })
    }

    pub(super) fn constant(&self, def: DefId) -> FactResult<InstanceConstant> {
        let constants = &self.substitution.get().constants;
        let index = constants
            .binary_search_by_key(&def, |&(def, _)| def)
            .map_err(|_| crate::source::Missing("constant instance argument"))?;
        Ok(constants[index].1)
    }
}

#[derive(Default)]
pub(super) struct Instances {
    pub(super) startup: Option<super::startup::Startup>,
    pub(super) bodies: Vec<Instance>,
    pub(super) intrinsics: Vec<Intrinsic>,
    pub(super) symbols: HashMap<TypeId, DefId>,
    pub(super) scoped_symbols: Option<Box<HashMap<(DefId, TypeId), DefId>>>,
    pub(super) resume_scopes: Option<Box<HashMap<DefId, DefId>>>,
    pub(super) storage_aliases: Option<Box<HashMap<DefId, DefId>>>,
    pub(super) ordinary: crate::fasthash::HashSet<DefId>,
    pub(super) drop_methods: HashMap<(DefId, TypeId), DefId>,
    pub(super) retained_storage: usize,
    pub(super) storage_limit: usize,
    pub(super) cleanup_layout: Option<Box<layout::LayoutWork>>,
    pub(super) validity_panic: Option<(DefId, TypeId)>,
    pub(super) prepared: Option<Box<ir::PreparedInstances>>,
    pub(super) constant_demands: Vec<constants::ConstantDemand>,
    pub(super) objects: Option<Box<object::Objects>>,
    pub(super) comparison_calls: Option<Box<HashMap<DefId, ComparisonCalls>>>,
    pub(super) iterator_calls: Option<Box<HashMap<DefId, TypeId>>>,
    pub(super) tuple_clone_calls: Option<Box<HashMap<DefId, Box<[TypeId]>>>>,
}

pub(super) const STORAGE_LIMIT: usize = 64 * 1024 * 1024;
const METADATA_STORAGE_LIMIT: usize = 4 * STORAGE_LIMIT;

// Decode and instance replay both retain bodies. Grow each allowance
// with the number of distinct templates it can actually use.
pub(super) fn template_storage_limit(templates: usize) -> usize {
    templates
        .saturating_mul(32 * 1024)
        .clamp(STORAGE_LIMIT, METADATA_STORAGE_LIMIT)
}

const STANDALONE_BODY_LIMIT: usize = 100_000;

struct InstanceStorage {
    used: usize,
    limit: usize,
    ceiling: usize,
    ordinary_bodies: usize,
}

impl InstanceStorage {
    fn new(graph: &Graph, templates: usize) -> Self {
        // A source graph can generate the same instances through a native
        // import or a replayed template. Its retained CFG limit must not
        // depend on which unrelated signatures happened to be decoded.
        if graph.has_source_sysroot() {
            return Self::source();
        }
        let ceiling = if graph.metadata.is_some() {
            METADATA_STORAGE_LIMIT
        } else {
            STORAGE_LIMIT
        };
        let mut storage = Self {
            used: 0,
            limit: STORAGE_LIMIT,
            ceiling,
            ordinary_bodies: 0,
        };
        storage.limit = storage.limit_for(templates);
        storage
    }

    fn source() -> Self {
        Self {
            used: 0,
            limit: 8 * STORAGE_LIMIT,
            ceiling: 16 * STORAGE_LIMIT,
            ordinary_bodies: 0,
        }
    }

    // Independent ordinary callers can specialize the same library
    // templates with unrelated arguments. Scale with both sets of
    // distinct bodies, never with the number of calls or specializations.
    fn admit_source_bodies(&mut self, templates: usize) -> usize {
        let limit = templates
            .saturating_mul(96 * 1024)
            .saturating_add(self.ordinary_bodies.saturating_mul(8 * 1024))
            .clamp(self.limit, self.ceiling);
        // Keep roughly the initial ratio of one link to 512 bytes of CFG.
        let links = (limit - self.limit) / 512;
        self.limit = limit;
        links
    }

    fn limit_for(&self, templates: usize) -> usize {
        template_storage_limit(templates).clamp(self.limit, self.ceiling)
    }

    fn fits(&mut self, additional: usize, templates: usize) -> bool {
        if additional > self.limit - self.used {
            // Replay can publish more distinct templates after discovery
            // starts. Revisit the allowance only when the current one
            // runs out. Another use of a known template earns no credit.
            self.limit = self.limit_for(templates);
        }
        additional <= self.limit - self.used
    }

    fn charge(&mut self, bytes: usize, checker: &Checker<'_>, site: Site) -> Result<()> {
        if !self.fits(bytes, checker.typed.templates.len()) {
            return Err(checker.error(site, "generic instantiation storage budget exhausted"));
        }
        self.used += bytes;
        Ok(())
    }
}

struct Selection {
    instances: Instances,
    intrinsic_symbols: HashMap<(DefId, TypeId), DefId>,
    identities: HashMap<(DefId, List, List, Option<DefId>), usize>,
    slice_bodies: Option<Box<HashMap<(DefId, List), usize>>>,
    callable_regions: Option<Box<callable::Regions>>,
    active: HashMap<DefId, usize>,
    dependencies: dependencies::Index,
    work: Vec<Work>,
    closure_demands: Vec<ClosureDemand>,
    direct_closures: Vec<ClosureDemand>,
    relocations: VecDeque<RelocationDemand>,
    named_pointers: Vec<(Site, DefId)>,
    value_callables: Vec<(Site, ConstantCallable)>,
    constant_storage: Option<Box<RuntimeConstants>>,
    inline: Option<Box<super::constants::inline::InstanceInline>>,
    terms: Terms,
    regions: Substituter,
    opaque_storage: opaque::Storage,
    resumable_frames: Option<Box<(ir::FramePlanner, HashMap<TypeId, usize>)>>,
    resume_owners: Option<Box<HashMap<u32, DefId>>>,
    normalized: Vec<Argument>,
    normalized_lists: Vec<List>,
    scalar_ids: HashMap<ConstArgument, u32>,
    storage: InstanceStorage,
    body_limit: usize,
    budget: usize,
    next_instance_ordinal: usize,
    cleanups: Option<Box<ir::CleanupDemand>>,
    methods: Vec<(DefId, Option<TypeId>)>,
    trait_proof: declarations::traits::TraitProof,
    object_work: Option<Box<object::ObjectWork>>,
}

#[derive(Clone, Copy)]
enum BodyContext {
    Concrete,
    Drop,
    Caller(DefId),
    Closure,
    Forwarded(usize),
}

struct Work {
    def: DefId,
    instance: Option<usize>,
    arguments: List,
    next: u32,
    end: u32,
    cleanup: Option<(usize, usize)>,
    closure_start: u32,
    direct_start: u32,
    direct_next: u32,
    value_start: u32,
    completed_inline: bool,
    links: dependencies::Kind,
}

#[derive(Clone, Copy)]
enum ClosureDemand {
    Ordinary(DefId),
    Application {
        site: Site,
        closure: TypeId,
        receiver: Option<(TypeId, TypeId, u32)>,
    },
}

// Keep the queue entry bounded when a compiler stores explicit enum tags
// for the demand and its optional receiver.
#[cfg(test)]
const _: () = assert!(size_of::<ClosureDemand>() <= 32);

enum RelocationDemand {
    Named(Site, DefId),
    Callable(Site, ConstantCallable),
}

impl Checker<'_> {
    pub(super) fn select_instances(
        &mut self,
        entries: &[DefId],
        static_roots: &[DefId],
        opaque_storage: OpaqueStorage,
    ) -> Result<Instances> {
        if self.graph.has_source_sysroot() {
            self.with_instance_trait_budget(|checker| {
                checker.discover_instances(entries, static_roots, opaque_storage)
            })
        } else {
            self.discover_instances(entries, static_roots, opaque_storage)
        }
    }

    /// A body's checked arithmetic, bounds check or division calls the
    /// unwind runtime's panic functions, so a crate with bodies selects them
    /// even when nothing else in it needs instances.
    pub(super) fn needs_unwind_runtime(&self) -> bool {
        !self.typed.functions.is_empty() && self.graph.unwind_runtime_roots().next().is_some()
    }

    fn discover_instances(
        &mut self,
        entries: &[DefId],
        static_roots: &[DefId],
        opaque_storage: OpaqueStorage,
    ) -> Result<Instances> {
        if self.typed.templates.is_empty()
            && self.typed.traits.constants.is_none()
            && !self.typed.types.has_object_types()
            && self.graph.memory.is_none()
            && !self.typed.body_features.direct_source_call
            && self.executable_start().is_none()
            && !self.needs_unwind_runtime()
        {
            return Ok(Instances::default());
        }
        let body_limit = if self.graph.has_source_sysroot() || self.graph.metadata.is_some() {
            usize::MAX
        } else {
            STANDALONE_BODY_LIMIT
        };
        let mut selection = Selection {
            instances: Instances::default(),
            identities: HashMap::default(),
            intrinsic_symbols: HashMap::default(),
            slice_bodies: None,
            callable_regions: None,
            active: HashMap::default(),
            dependencies: dependencies::Index::default(),
            work: Vec::new(),
            closure_demands: Vec::new(),
            direct_closures: Vec::new(),
            relocations: VecDeque::new(),
            named_pointers: Vec::new(),
            value_callables: Vec::new(),
            constant_storage: None,
            inline: None,
            terms: Terms::default(),
            regions: Substituter::default(),
            opaque_storage,
            resumable_frames: None,
            resume_owners: None,
            normalized: Vec::new(),
            normalized_lists: Vec::new(),
            scalar_ids: HashMap::default(),
            storage: InstanceStorage::new(self.graph, self.typed.templates.len()),
            body_limit,
            budget: 1_000_000,
            next_instance_ordinal: 0,
            cleanups: self
                .typed
                .tracks_destruction()
                .then(|| Box::new(ir::CleanupDemand::new(&self.typed, false))),
            methods: Vec::new(),
            trait_proof: declarations::traits::TraitProof::default(),
            object_work: None,
        };
        let start = self
            .executable_start()
            .map(|start| {
                self.start_arguments()
                    .map(|(main, arguments, site)| (start, main, arguments, site))
            })
            .transpose()?;
        let template_main = start
            .map(|(_, main, ..)| main)
            .filter(|main| self.typed.templates.contains_key(main));
        let graph = self.graph;
        let runtime = graph.unwind_runtime_roots();
        if let Some(source) = self.typed.functions.first().map(|function| function.source) {
            for def in graph.unwind_runtime_roots() {
                if self.typed.definitions[def.index()].is_none() {
                    self.demand_imported_declaration(def, source)?;
                }
            }
        }
        for entry in entries.iter().chain(static_roots).copied().chain(runtime) {
            if Some(entry) == template_main {
                continue;
            }
            selection.push_ordinary(&self.typed, entry)?;
            if self.graph.def(entry).kind == super::super::Kind::Static
                && let Some(site) = self.graph.def(entry).site
            {
                selection
                    .relocations
                    .push_back(RelocationDemand::Named(site, entry));
            }
            selection.visit(self)?;
        }
        if let Some((start, mut main, arguments, source)) = start {
            if template_main.is_some() {
                main = selection.select(
                    self,
                    source,
                    (main, List::EMPTY, List::EMPTY),
                    BodyContext::Concrete,
                )?;
                selection.visit(self)?;
            }
            let symbol = selection.select(
                self,
                source,
                (start, arguments, List::EMPTY),
                BodyContext::Concrete,
            )?;
            let signature =
                selection.instances.bodies[symbol.index() - self.graph.definitions.len()].signature;
            selection.instances.startup = Some(super::startup::Startup {
                main,
                symbol,
                signature,
            });
            selection.visit(self)?;
        }
        selection.complete_instance_values(self)?;
        if self.graph.has_source_sysroot() {
            self.prepare_instance_layouts(&selection.instances)?;
        }
        selection.instances.storage_limit = selection.storage.limit_for(self.typed.templates.len());
        selection.instances.retained_storage = selection.storage.used
            + selection.instances.intrinsics.capacity() * size_of::<Intrinsic>()
            + selection.instances.symbols.len() * size_of::<(TypeId, DefId)>()
            + selection
                .instances
                .scoped_symbols
                .as_ref()
                .map_or(0, |symbols| {
                    symbols.len() * size_of::<(DefId, TypeId, DefId)>()
                })
            + selection
                .instances
                .resume_scopes
                .as_ref()
                .map_or(0, |entries| entries.len() * size_of::<(DefId, DefId)>())
            + selection.instances.drop_methods.len() * size_of::<(DefId, TypeId, DefId)>()
            + selection
                .instances
                .objects
                .as_ref()
                .map_or(0, |objects| objects.callable_storage());
        if let Some(demand) = selection.cleanups {
            let (prepared, layout) = demand.finish();
            selection.instances.prepared = Some(prepared);
            selection.instances.cleanup_layout = layout;
        }
        Ok(selection.instances)
    }

    fn prepare_instance_layouts(&mut self, instances: &Instances) -> Result<()> {
        let types = &self.typed.types;
        let mut seen = HashSet::default();
        let mut pending = Vec::new();
        for ty in instances.bodies.iter().flat_map(|instance| {
            instance
                .substitution
                .get()
                .types
                .iter()
                .map(|&(_, selected)| selected)
        }) {
            if let Shape::Function {
                parameters, result, ..
            } = types.get(ty)
                && seen.insert(ty)
            {
                pending.extend(types.lists.get(parameters).iter().copied());
                pending.push(result);
            }
        }
        // A function pointer has pointer-sized storage, so field completion
        // can skip its parameter and result types. A selected call needs
        // those ABI types even when they come from a field's substitution.
        // A layout intrinsic can demand a slice or array whose element
        // was only substituted behind a pointer. Finish those applications
        // before handing the same roots to the immutable layout pass.
        let mut roots = instances
            .intrinsics
            .iter()
            .filter_map(|i| i.operation.layout_root());
        while let Some(ty) = pending.pop().or_else(|| roots.next()) {
            if !seen.insert(ty) {
                continue;
            }
            let crate_data = &self.typed;
            match crate_data.types.get(ty) {
                Shape::Aggregate(_, _, _, arguments)
                    if arguments != List::EMPTY
                        && !crate_data.types.has_parameters(ty)
                        && !crate_data.aggregates.has_applied_fields(ty) =>
                {
                    self.prepare_application(ty)?;
                }
                Shape::Function {
                    parameters, result, ..
                } => {
                    pending.extend(crate_data.types.lists.get(parameters).iter().copied());
                    pending.push(result);
                }
                Shape::Tuple(fields) => {
                    pending.extend(crate_data.types.lists.get(fields).iter().copied());
                }
                Shape::Array(child, _) | Shape::Slice(child) => pending.push(child),
                _ => {}
            }
        }
        Ok(())
    }
}

impl Selection {
    fn body_range(typed: &TypedCrate, def: DefId) -> Option<(u32, u32, bool)> {
        if typed.templates.contains_key(&def)
            && let Some(imported) = typed.imported_bodies.get(&def)
        {
            return Some((imported.links.0, imported.links.1, true));
        }
        if typed
            .data
            .as_ref()
            .is_some_and(|data| data.folded_definitions.contains(&def))
        {
            return None;
        }
        let facts = if let Some(body) = typed.function_body(def) {
            body.facts
        } else {
            let index = typed
                .initializers
                .binary_search_by_key(&def, |init| init.def)
                .ok()?;
            typed.initializers[index].facts
        } as usize;
        Some((
            typed.body_facts[facts].links,
            typed.body_facts[facts + 1].links,
            false,
        ))
    }

    fn push_ordinary(&mut self, typed: &TypedCrate, def: DefId) -> FactResult<()> {
        if self.instances.ordinary.insert(def) {
            self.push_body(typed, def)?;
        }
        Ok(())
    }

    fn push_body(&mut self, typed: &TypedCrate, def: DefId) -> FactResult<()> {
        if let Some((next, end, imported)) = Self::body_range(typed, def) {
            // Both callers insert into instances.ordinary before scheduling
            // a body. Declarations without a dependency list add no credit.
            self.storage.ordinary_bodies += usize::from(next != end);
            self.work.push(Work {
                def,
                instance: None,
                arguments: List::EMPTY,
                next,
                end,
                cleanup: None,
                closure_start: output_index(self.closure_demands.len())?,
                direct_start: output_index(self.direct_closures.len())?,
                direct_next: output_index(self.direct_closures.len())?,
                value_start: output_index(self.value_callables.len())?,
                completed_inline: false,
                links: dependencies::Kind::raw(imported),
            });
        }
        Ok(())
    }

    fn visit(&mut self, checker: &mut Checker<'_>) -> Result<()> {
        self.visit_dependencies(checker, 0)
    }

    fn visit_dependencies(&mut self, checker: &mut Checker<'_>, parent_depth: usize) -> Result<()> {
        let graph = checker.graph;
        loop {
            if parent_depth != 0 && self.work.len() == parent_depth {
                return Ok(());
            }
            let Some(work) = self.work.last_mut() else {
                if !self.visit_pending_relocation(checker)? {
                    return Ok(());
                }
                continue;
            };
            if self.value_callables.len() > work.value_start as usize {
                let (site, callable) = self
                    .value_callables
                    .pop()
                    .ok_or(Missing("callable value"))?;
                self.select_value_callable(checker, site, callable)?;
                continue;
            }
            let crate_data = &mut checker.typed;
            if work.next == work.end {
                let demand =
                    if let Some(&demand) = self.direct_closures.get(work.direct_next as usize) {
                        work.direct_next += 1;
                        Some(demand)
                    } else if self.closure_demands.len() != work.closure_start as usize {
                        self.closure_demands.pop()
                    } else {
                        None
                    };
                if let Some(demand) = demand {
                    let instance = work.instance;
                    let requester = instance.map_or(work.def, |i| self.instances.bodies[i].symbol);
                    self.visit_closure_demand(checker, demand, (instance, requester))?;
                    continue;
                }
                if self.cleanups.is_none() && crate_data.tracks_destruction() {
                    // Opening an imported body can expose its private destructor.
                    self.cleanups = Some(Box::new(ir::CleanupDemand::new(crate_data, true)));
                }
                if let Some(cleanups) = &mut self.cleanups {
                    if work.cleanup.is_none() {
                        self.opaque_storage.complete(
                            checker,
                            &mut self.terms,
                            &mut self.trait_proof,
                        )?;
                        checker.prepare_applications()?;
                        let start = self.methods.len();
                        cleanups.collect(
                            checker,
                            work.instance
                                .map_or(work.def, |i| self.instances.bodies[i].def),
                            work.instance.map(|i| &self.instances.bodies[i]),
                            &mut self.methods,
                        )?;
                        if !self
                            .storage
                            .fits(cleanups.retained_storage(), checker.typed.templates.len())
                        {
                            let site = checker
                                .typed
                                .function_body(work.def)
                                .map(|body| body.source)
                                .or_else(|| graph.def(work.def).site)
                                .unwrap_or_else(|| checker.metadata_site());
                            return Err(graph.type_diagnostic(
                                site,
                                "generic instantiation storage budget exhausted",
                            ));
                        }
                        work.cleanup = Some((start, start));
                    }
                    let (start, next) = work.cleanup.as_mut().ok_or(Missing("cleanup state"))?;
                    if *next != self.methods.len() {
                        let (method, owner) = self.methods[*next];
                        *next += 1;
                        if let Some(owner) = owner {
                            self.select_drop(checker, method, owner)?;
                        } else {
                            self.push_ordinary(&checker.typed, method)?;
                        }
                        continue;
                    }
                    self.methods.truncate(*start);
                }
                let symbol = work
                    .instance
                    .map_or(work.def, |i| self.instances.bodies[i].symbol);
                let ordinary = work.instance.is_none();
                self.direct_closures.truncate(work.direct_start as usize);
                if work.instance.is_some() {
                    *self
                        .active
                        .get_mut(&work.def)
                        .ok_or(Missing("active query"))? -= 1;
                }
                self.work.pop();
                if ordinary {
                    self.request_inline_tables(checker, symbol)?;
                }
                self.complete_callable_targets(checker, symbol)?;
                continue;
            }
            let link_index = self.dependencies.original(work.links, work.next);
            let links = work.links.get(crate_data);
            let (site, link) = links[link_index as usize];
            work.next += 1;
            if graph.has_source_sysroot()
                && matches!(link, NodeLink::Binding(_) | NodeLink::Control(_))
            {
                // Ordinary bodies are scanned once. As with a template's
                // filtered schedule, local CFG facts cannot open a demand.
                continue;
            }
            // A hosted function item may already have a reusable
            // symbol. Defer this debit until the ordinary cache check.
            let charge_item = graph.has_source_sysroot()
                && matches!(
                    link,
                    NodeLink::Callable(_)
                        | NodeLink::BoundCallable(_)
                        | NodeLink::ClosurePointer(_)
                );
            if !charge_item {
                Self::charge_dependency(graph, site, &mut self.budget)?;
            }
            match link {
                NodeLink::InlineConstant(length) => {
                    work.next += work.links.inline_skip(length);
                    self.visit_inline_value(checker, site)?;
                }
                NodeLink::ImportedConstant(id) => {
                    let use_ = crate_data.traits.constants()?.imported_use(id);
                    let owner = (work.def, work.instance);
                    let operand = declarations::traits::constants::ConstantOperand::Imported(id);
                    self.select_constant_operand(
                        checker,
                        (site, operand),
                        owner,
                        use_.ty,
                        (use_.declared, use_.selected),
                    )?;
                }
                NodeLink::Data(_)
                    if crate_data
                        .traits
                        .constants
                        .as_ref()
                        .is_some_and(|constants| constants.contains_use(site)) =>
                {
                    let instance = work.instance;
                    let def = work.def;
                    self.select_constant(checker, site, def, instance)?;
                }
                NodeLink::Callable(ty)
                | NodeLink::BoundCallable(ty)
                | NodeLink::ClosurePointer(ty) => {
                    let receiver_template = ty;
                    let subject = work
                        .instance
                        .map_or(ty, |index| self.instances.bodies[index].ty(ty));
                    let bound = matches!(link, NodeLink::BoundCallable(_));
                    let mut ty = crate_data.types.callable_leaf(subject);
                    let opaque = matches!(crate_data.types.get(ty), Shape::Opaque(..));
                    while bound && matches!(checker.typed.types.get(ty), Shape::Opaque(..)) {
                        let hidden = self.opaque_storage.reveal(
                            checker,
                            &mut self.terms,
                            &mut self.trait_proof,
                            site,
                            ty,
                        )?;
                        ty = checker.typed.types.callable_leaf(hidden);
                    }
                    let shape = checker.typed.types.get(ty);
                    if charge_item && !matches!(shape, Shape::Item(..)) {
                        Self::charge_dependency(graph, site, &mut self.budget)?;
                    }
                    match shape {
                        Shape::Item(def, _, arguments, ..) => {
                            let owner = work.def;
                            let requester = work
                                .instance
                                .map_or(owner, |i| self.instances.bodies[i].symbol);
                            self.select_item(
                                checker,
                                site,
                                Some((owner, requester)),
                                (ty, def, arguments),
                                charge_item,
                            )?;
                        }
                        Shape::Closure(id, _, arguments, env) => {
                            if bound
                                && checker.typed.is_async_closure(id)
                                && let Some(result) = Self::bound_call_result(
                                    &checker.typed,
                                    &self.instances.bodies,
                                    work,
                                    (site, link_index),
                                )?
                                && let frame = self.opaque_storage.reveal(
                                    checker,
                                    &mut self.terms,
                                    &mut self.trait_proof,
                                    site,
                                    result,
                                )?
                                && checker.typed.async_closure_owner(frame) == Some(id)
                            {
                                self.select_closure(checker, site, ty, id, arguments)?;
                                continue;
                            }
                            let demand = ClosureDemand::Application {
                                site,
                                closure: ty,
                                receiver: (env != store::UNIT && bound).then_some((
                                    receiver_template,
                                    subject,
                                    link_index,
                                )),
                            };
                            // Open stored callable views after direct dependencies.
                            if matches!(link, NodeLink::ClosurePointer(_)) || bound && opaque {
                                self.closure_demands.push(demand);
                                continue;
                            }
                            // Independent callees of a specialized body are
                            // discovered in call order after its own instances.
                            if bound
                                && work.instance.is_some()
                                && (env == store::UNIT
                                    || !checker.typed.templates.contains_key(&id.symbol()))
                            {
                                self.direct_closures.push(demand);
                                continue;
                            }
                            let instance = work.instance;
                            let requester =
                                instance.map_or(work.def, |i| self.instances.bodies[i].symbol);
                            self.visit_closure_demand(checker, demand, (instance, requester))?;
                        }
                        Shape::Object(..) if bound => {
                            let instance = work.instance;
                            let requester =
                                instance.map_or(work.def, |i| self.instances.bodies[i].symbol);
                            let call =
                                Self::bound_receiver(&checker.typed, work.def, site, link_index)?;
                            self.select_object_call(
                                checker,
                                site,
                                (instance, requester),
                                subject,
                                &call,
                            )?;
                        }
                        Shape::Aggregate(..) if bound && checker.graph.has_source_sysroot() => {
                            let instance = work.instance;
                            let owner = work.def;
                            let requester =
                                instance.map_or(owner, |i| self.instances.bodies[i].symbol);
                            let call =
                                Self::bound_receiver(&checker.typed, owner, site, link_index)?;
                            self.select_written_call(
                                checker,
                                site,
                                (instance, owner, requester),
                                subject,
                                call,
                            )?;
                        }
                        _ => {}
                    }
                }
                NodeLink::Closure(id) => {
                    // Ordinary closures follow the owner's direct dependencies.
                    let def = id.symbol();
                    let queued = &self.closure_demands[work.closure_start as usize..];
                    if !matches!(queued.last(), Some(ClosureDemand::Ordinary(last)) if *last == def)
                        && !self.instances.ordinary.contains(&def)
                    {
                        self.closure_demands.push(ClosureDemand::Ordinary(def));
                    }
                }
                NodeLink::ObjectConversion(types) => {
                    let [from, to] = crate_data.types.lists.get(types) else {
                        unreachable!()
                    };
                    let convert = |ty| {
                        work.instance
                            .map_or(ty, |i| self.instances.bodies[i].ty(ty))
                    };
                    let (from, to) = (convert(*from), convert(*to));
                    let specialized = work.instance.is_some();
                    self.request_object_conversion(checker, site, from, to, specialized)?;
                    if specialized {
                        self.next_callable_table(checker)?;
                    }
                }
                NodeLink::Data(def)
                    if graph.def(def).kind == super::super::Kind::Const
                        && (crate_data
                            .imported_value_graphs
                            .get(&def)
                            .is_some_and(super::metadata::ValueGraph::has_template_callables)
                            || crate_data.definitions[def.index()].is_some_and(|ty| {
                                matches!(crate_data.types.get(ty), Shape::Function { .. })
                            })) =>
                {
                    self.request_constant_callables(checker, site, def)?;
                }
                NodeLink::Direct(def)
                    if graph.def(def).site.is_none() && crate_data.templates.contains_key(&def) =>
                {
                    // A concrete call in a published provider body can point to
                    // an imported body that needs a client-side instance.
                    let item = crate_data.definition_type(def)?;
                    let owner = work.def;
                    let requester = work
                        .instance
                        .map_or(owner, |i| self.instances.bodies[i].symbol);
                    self.select_callable(
                        checker,
                        site,
                        Some((owner, requester)),
                        item,
                        def,
                        List::EMPTY,
                    )?;
                }
                NodeLink::Data(def) => {
                    if self.instances.ordinary.insert(def) {
                        self.push_body(crate_data, def)?;
                        if let Some(data) = &crate_data.data
                            && (!data.folded_definitions.contains(&def)
                                || crate_data.types.has_object_types())
                            && graph.def(def).site.is_some()
                        {
                            self.relocations
                                .push_back(RelocationDemand::Named(site, def));
                        }
                        self.request_imported_tables(checker, site, def)?;
                    }
                }
                NodeLink::Direct(def) => {
                    if let Some(operation) = checker.native_target_intrinsic(def) {
                        let item = checker.typed.definition_type(def)?;
                        self.select_target_intrinsic(checker, site, def, item, operation)?;
                        continue;
                    }
                    checker.validate_native_import(site, def)?;
                    let crate_data = &checker.typed;
                    self.push_ordinary(crate_data, def)?;
                }
                NodeLink::Binding(_) | NodeLink::Control(_) => {}
            }
        }
    }

    fn request_constant_callables(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        def: DefId,
    ) -> Result<()> {
        // A function-pointer constant contributes relocations.
        // Finish the runtime body walk before opening its named
        // pointer roots, with the latest demand first.
        if self.instances.ordinary.insert(def) {
            self.request_imported_tables(checker, site, def)?;
            let crate_data = &checker.typed;
            if let Some(value) = crate_data
                .imported_value_graphs
                .get(&def)
                .filter(|value| value.has_template_callables())
            {
                self.relocations
                    .extend(value.template_callables().map(|item| {
                        RelocationDemand::Callable(site, ConstantCallable::Specialized(item))
                    }));
            } else {
                self.named_pointers.push((site, def));
            }
        }
        Ok(())
    }

    fn visit_pending_relocation(&mut self, checker: &mut Checker<'_>) -> Result<bool> {
        if let Some((site, callable)) = self.value_callables.pop() {
            self.select_value_callable(checker, site, callable)?;
            return Ok(true);
        }
        let demand = self.relocations.pop_front().or_else(|| {
            self.named_pointers
                .pop()
                .map(|(site, def)| RelocationDemand::Named(site, def))
        });
        match demand {
            None => return self.next_object_table(checker),
            Some(RelocationDemand::Named(site, def)) => {
                if let Some(data) = &checker.typed.data
                    && let Some(entry) = data.local_named(def)
                {
                    if !data.folded_definitions.contains(&def) {
                        let work = self.constant_storage.get_or_insert_with(Box::default);
                        work.collect_value(data, site, entry.value.value);
                        self.value_callables.extend(work.callables.drain(..).rev());
                    }
                    // An imported const fn can erase a reference to a local
                    // function pointer. The value needs both the callable and
                    // its table, even without a conversion in this crate.
                    if checker.typed.types.has_object_types() {
                        self.request_constant_tables(checker, site, entry.value)?;
                    }
                }
            }
            Some(RelocationDemand::Callable(site, callable)) => {
                self.select_value_callable(checker, site, callable)?;
            }
        }
        Ok(true)
    }

    fn bound_call_result(
        typed: &TypedCrate,
        instances: &[Instance],
        work: &Work,
        (site, link): (Site, u32),
    ) -> FactResult<Option<TypeId>> {
        let call = Self::bound_receiver(typed, work.def, site, link)?;
        let signature = work
            .instance
            .map_or(call.signature, |index| instances[index].ty(call.signature));
        Ok(match typed.types.get(signature) {
            Shape::Function { result, .. } => Some(result),
            _ => None,
        })
    }

    fn visit_closure_demand(
        &mut self,
        checker: &mut Checker<'_>,
        demand: ClosureDemand,
        requester: (Option<usize>, DefId),
    ) -> Result<()> {
        let (site, closure, receiver) = match demand {
            ClosureDemand::Ordinary(def) => {
                self.push_ordinary(&checker.typed, def)?;
                return Ok(());
            }
            ClosureDemand::Application {
                site,
                closure,
                receiver,
            } => (site, closure, receiver),
        };
        let work = self.work.last().ok_or(Missing("work item"))?;
        let application = (work.def, work.arguments);
        let Shape::Closure(id, _, arguments, _) = checker.typed.types.get(closure) else {
            unreachable!()
        };
        let body = self.select_closure(checker, site, closure, id, arguments)?;
        if let Some((template, subject, link)) = receiver {
            let call = Self::bound_receiver(&checker.typed, application.0, site, link)?;
            self.capture_bound_call(
                checker,
                site,
                requester,
                closure,
                (template, subject, call),
                application,
            )?;
        } else {
            self.reference_closure(checker.graph, body);
        }
        Ok(())
    }

    fn select_drop(
        &mut self,
        checker: &mut Checker<'_>,
        method: DefId,
        owner: TypeId,
    ) -> Result<()> {
        if self.instances.drop_methods.contains_key(&(method, owner)) {
            return Ok(());
        }
        if checker.typed.imported_symbols.contains_key(&method)
            && checker
                .typed
                .templates
                .get(&method)
                .is_none_or(|frame| !frame.has_parameters())
        {
            self.instances.drop_methods.insert((method, owner), method);
            self.push_ordinary(&checker.typed, method)?;
            return Ok(());
        }
        let typed = &mut checker.typed;
        let Shape::Aggregate(_, nominal, ..) = typed.types.get(owner) else {
            unreachable!()
        };
        let (arguments, lifetimes) = typed.drop_captures(owner);
        let source = typed.function_body(method).map_or(
            typed.aggregates.nominals[nominal as usize].source,
            |function| function.body,
        );
        // A cleanup recipe selects a method for this nominal owner. Keep
        // the owner's lifetime application in the key, as for constructors.
        let symbol = self.select(
            checker,
            source,
            (method, arguments, lifetimes),
            BodyContext::Drop,
        )?;
        self.instances.drop_methods.insert((method, owner), symbol);
        Ok(())
    }

    fn select_callable(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        requester: Option<(DefId, DefId)>,
        item: TypeId,
        def: DefId,
        arguments: List,
    ) -> Result<()> {
        self.select_item(checker, site, requester, (item, def, arguments), false)
    }

    fn charge_dependency(graph: &Graph, site: Site, budget: &mut usize) -> Result<()> {
        *budget = budget.checked_sub(1).ok_or_else(|| {
            graph.type_diagnostic(site, "callable dependency work budget exhausted")
        })?;
        Ok(())
    }

    fn select_item(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        requester: Option<(DefId, DefId)>,
        (item, def, arguments): (TypeId, DefId, List),
        charge: bool,
    ) -> Result<()> {
        // A concrete item without caller regions cannot need a scoped
        // symbol. Reuse it before repeating native role and import checks.
        // Intrinsics can open dependencies in the requesting body.
        let selected = self.instances.symbols.get(&item).copied();
        if selected.is_some_and(|symbol| Intrinsic::ordinal(symbol).is_none())
            && !checker.typed.types.has_regions(item)
            && matches!(
                checker.typed.types.get(item),
                Shape::Item(_, _, _, List::EMPTY)
            )
        {
            return Ok(());
        }
        if charge {
            Self::charge_dependency(checker.graph, site, &mut self.budget)?;
        }
        if checker
            .graph
            .role(crate::names::source_bindings::Role::DropGlue)
            == Some(def)
        {
            return self.select_drop_glue(checker, site, def, item);
        }
        if checker
            .graph
            .role(crate::names::source_bindings::Role::FnPtrAddr)
            == Some(def)
        {
            return self.select_fn_pointer_addr(checker, site, def, item);
        }
        if checker
            .graph
            .role(crate::names::source_bindings::Role::AsyncDropInPlace)
            == Some(def)
        {
            return self.select_async_drop_constructor(checker, site, def, item);
        }
        if let Some(operation) = checker.graph.memory_op(def) {
            let Shape::Item(_, signature, ..) = checker.typed.types.get(item) else {
                unreachable!()
            };
            self.select_intrinsic(
                def,
                item,
                Intrinsic {
                    operation: IntrinsicOp::Memory(operation),
                    signature,
                },
            );
            return Ok(());
        }
        if let Some(operation) = checker.graph.atomic_op(def) {
            let declared = checker.typed.definition_type(def)?;
            let Shape::Item(_, signature, ..) = checker.typed.types.get(declared) else {
                unreachable!()
            };
            self.select_intrinsic(
                def,
                item,
                Intrinsic {
                    operation: IntrinsicOp::Atomic(operation),
                    signature,
                },
            );
            return Ok(());
        }
        if let Some(operation) = checker
            .graph
            .source_intrinsic(def)
            .filter(|operation| operation.direct())
        {
            return self
                .select_direct_source_intrinsic(checker, site, requester, def, item, operation);
        }
        if let Some(operation) = checker.native_target_intrinsic(def) {
            return self.select_target_intrinsic(checker, site, def, item, operation);
        }
        checker.validate_native_import(site, def)?;
        let scoped = match requester {
            Some((owner, _))
                if self.retains_callable_regions(&checker.typed, arguments)
                    || owner == def && Self::has_recursive_opaque_opening(&checker.typed, item)
                    || self.retains_imported_inherent_regions(checker, site, item)? =>
            {
                requester
            }
            _ => None,
        };
        let known = if let Some((_, requester)) = scoped {
            self.instances
                .scoped_symbols
                .as_ref()
                .is_some_and(|symbols| symbols.contains_key(&(requester, item)))
        } else {
            selected.is_some()
        };
        if known {
            return Ok(());
        }
        if checker.typed.traits.const_qualifications.is_some() {
            checker.check_const_callable_bounds(
                site,
                item,
                (false, None),
                (&mut self.trait_proof, &mut self.terms),
            )?;
        }
        let Shape::Item(_, signature, _, lifetimes) = checker.typed.types.get(item) else {
            unreachable!()
        };
        if checker
            .typed
            .async_closure_call_method(checker.graph, def)
            .is_some()
            && let Shape::Function { result, .. } = checker.typed.types.get(signature)
        {
            let frame = self.opaque_storage.reveal(
                checker,
                &mut self.terms,
                &mut self.trait_proof,
                site,
                result,
            )?;
            if checker.typed.async_closure_owner(frame).is_some() {
                return Ok(());
            }
        }
        let lifetimes = if checker.typed.aggregates.constructors.contains_key(&def) {
            let Shape::Function { result, .. } = checker.typed.types.get(signature) else {
                unreachable!()
            };
            let Shape::Aggregate(_, _, result_lifetimes, result_arguments) =
                checker.typed.types.get(result)
            else {
                unreachable!()
            };
            if result_arguments != List::EMPTY {
                checker.prepare_result_application(result)?;
            }
            if lifetimes == List::EMPTY {
                result_lifetimes
            } else {
                lifetimes
            }
        } else {
            lifetimes
        };
        let trait_def = checker
            .typed
            .traits
            .method_traits
            .get(&def)
            .map(|&(trait_def, _)| trait_def);
        let virtual_method = if trait_def.is_some() && checker.typed.types.has_object_types() {
            self.virtual_callable(checker, def, signature, arguments, lifetimes)
        } else {
            None
        };
        self.reveal_pinned_resume_receiver(checker, site, def, signature)?;
        if let Some(frame) = checker
            .typed
            .future_poll_receiver(checker.graph, def, signature)
            && let Some(target) = checker.typed.async_drop_target(checker.graph, frame)
        {
            return self.select_async_drop_poll(
                checker,
                site,
                (def, item, signature),
                (frame, target),
            );
        }
        let symbol = if let Some(symbol) = virtual_method {
            symbol
        } else if let Some(definition) = trait_def
            && let Some(target) = self.borrowed_call_target(checker, site, definition, arguments)?
        {
            target
        } else if let Some(frame) = checker
            .typed
            .future_poll_receiver(checker.graph, def, signature)
            .or_else(|| {
                checker
                    .typed
                    .coroutine_resume_receiver(checker.graph, def, signature)
            })
        {
            self.select_generated_resume(checker, site, def, frame, Some(signature))?
        } else {
            let identity = if let Some(trait_def) = trait_def {
                self.resolve_trait_callable(
                    checker,
                    site,
                    (def, arguments, lifetimes),
                    trait_def,
                    None,
                )?
            } else {
                (def, arguments, lifetimes)
            };
            if let Some(frame) =
                checker
                    .typed
                    .generator_next_receiver(checker.graph, identity.0, signature)
            {
                self.select_generated_resume(checker, site, identity.0, frame, None)?
            } else if checker.typed.templates.contains_key(&identity.0) {
                let context = scoped.map_or(BodyContext::Concrete, |(owner, _)| {
                    BodyContext::Caller(owner)
                });
                let selected = self.select(checker, site, identity, context)?;
                if checker.typed.async_function(identity.0).is_some() {
                    let body =
                        &self.instances.bodies[selected.index() - checker.graph.definitions.len()];
                    if let Shape::Function { result, .. } = checker.typed.types.get(body.signature)
                        && let Some(frame) = checker.typed.types.revealed(result)
                    {
                        checker.typed.reveal_constructed_future(signature, frame);
                    }
                }
                selected
            } else {
                self.push_ordinary(&checker.typed, identity.0)?;
                identity.0
            }
        };
        if let Some((_, requester)) = scoped {
            self.instances
                .scoped_symbols
                .get_or_insert_with(Box::default)
                .insert((requester, item), symbol);
        } else {
            self.instances.symbols.insert(item, symbol);
        }
        Ok(())
    }

    fn select_direct_source_intrinsic(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        requester: Option<(DefId, DefId)>,
        def: DefId,
        item: TypeId,
        operation: SourceIntrinsic,
    ) -> Result<()> {
        if operation.requires_const_evaluation() {
            // Its callers have already been qualified for compile-time execution.
            return Ok(());
        }
        if let Some(atomic) = operation.atomic() {
            return self.select_source_atomic(checker, site, def, item, operation, atomic);
        }
        if operation.type_assertion().is_some()
            || operation.layout_query()
            || operation == SourceIntrinsic::NeedsDrop
        {
            return self.select_type_query(checker, site, def, item, operation);
        }
        if operation.scalable_vector() {
            return Err(checker.error(
                site,
                "scalable-vector intrinsic requires an AArch64 SVE target",
            ));
        }
        if operation == SourceIntrinsic::RustcPeek {
            return Err(checker.error(
                site,
                "rustc_peek is only available to compiler dataflow tests",
            ));
        }
        let Shape::Item(_, signature, ..) = checker.typed.types.get(item) else {
            unreachable!()
        };
        if operation == SourceIntrinsic::ConstEvalSelect {
            self.select_const_runtime(checker, site, requester, signature)?;
        }
        checker.check_runtime_scalar_intrinsic(site, signature, operation)?;
        let types = &checker.typed.types;
        let arithmetic = operation.simd_arithmetic();
        let reduction = operation.simd_reduction();
        let comparing = operation.simd_comparison().is_some();
        let operation = if operation == SourceIntrinsic::Transmute {
            IntrinsicOp::Transmute
        } else if operation == SourceIntrinsic::WriteBoxViaMove {
            IntrinsicOp::WriteBox(checker.prepare_box_write(signature, site)?)
        } else if operation.scalar_pointer() {
            let plan = layout::pointer::intrinsic(types, item, operation)
                .map_err(|message| checker.error(site, message))?;
            IntrinsicOp::Pointer(operation, plan.pointee)
        } else if operation.volatile_memory() {
            let Shape::Function { parameters, .. } = types.get(signature) else {
                unreachable!()
            };
            let Shape::Pointer(_, element) = types.get(types.lists.get(parameters)[0]) else {
                unreachable!()
            };
            IntrinsicOp::Volatile(operation, element)
        } else if operation.simd_lane()
            || operation.simd_conversion()
            || arithmetic.is_some()
            || comparing
            || operation == SourceIntrinsic::SimdShuffle
            || operation.simd_memory()
            || reduction.is_some()
            || operation.simd_mask()
            || operation.simd_pointer()
        {
            return self.select_simd_intrinsic(
                checker,
                site,
                (def, item, signature),
                operation,
                (arithmetic, reduction, comparing),
            );
        } else if operation.float_math().is_some_and(|(math, _)| {
            matches!(
                math.bits(),
                Some(crate::names::source_bindings::FloatBits::Extremum { .. })
            )
        }) {
            IntrinsicOp::FloatExtremum(operation)
        } else {
            IntrinsicOp::Source(operation)
        };
        self.select_intrinsic(
            def,
            item,
            Intrinsic {
                operation,
                signature,
            },
        );
        Ok(())
    }

    fn select_simd_intrinsic(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        (def, item, signature): (DefId, TypeId, TypeId),
        operation: SourceIntrinsic,
        (arithmetic, reduction, comparing): (
            Option<crate::names::source_bindings::SimdArithmetic>,
            Option<crate::names::source_bindings::SimdReduction>,
            bool,
        ),
    ) -> Result<()> {
        use super::layout::simd;
        use crate::names::source_bindings::SimdIntrinsic;
        let packed =
            SimdIntrinsic::from_source(operation).ok_or(Missing("SIMD intrinsic ordinal"))?;
        if operation.simd_masked_memory() {
            simd::masked_alignment(&checker.typed, item)
                .map_err(|message| checker.error(site, message))?;
        }
        if let Some(&symbol) = self.intrinsic_symbols.get(&(def, signature)) {
            self.instances.symbols.insert(item, symbol);
            return Ok(());
        }
        checker.prepare_simd_signature(signature, site)?;
        let types = &checker.typed.types;
        let operation = if let Some(arithmetic) = arithmetic {
            let Shape::Function { result, .. } = types.get(signature) else {
                unreachable!()
            };
            let vector =
                simd::arithmetic_intrinsic(types, &checker.typed.aggregates, result, arithmetic)
                    .map_err(|message| checker.error(site, message))?;
            IntrinsicOp::SimdArithmetic(packed, u16::try_from(vector.count)?, vector.lane)
        } else if let Some(reduction) = reduction {
            let Shape::Function {
                parameters, result, ..
            } = types.get(signature)
            else {
                unreachable!()
            };
            let vector = simd::reduction_intrinsic(
                types,
                &checker.typed.aggregates,
                types.lists.get(parameters)[0],
                result,
                reduction,
            )
            .map_err(|message| checker.error(site, message))?;
            IntrinsicOp::SimdReduction(packed, u16::try_from(vector.count)?, vector.lane)
        } else if operation.simd_mask() {
            let (vector, mask) =
                simd::mask_intrinsic(types, &checker.typed.aggregates, signature, operation)
                    .map_err(|message| checker.error(site, message))?;
            IntrinsicOp::SimdMask(
                packed,
                u16::try_from(vector.count)?,
                u8::try_from(vector.width)?,
                mask.map(|mask| u8::try_from(mask.width))
                    .transpose()?
                    .unwrap_or(0),
            )
        } else if operation.simd_pointer() {
            let (vector, _, pointee) =
                simd::pointer_intrinsic(types, &checker.typed.aggregates, signature, operation)
                    .map_err(|message| checker.error(site, message))?;
            IntrinsicOp::SimdPointer(packed, u16::try_from(vector.count)?, pointee)
        } else if operation.simd_conversion() || comparing {
            let Shape::Function {
                parameters, result, ..
            } = types.get(signature)
            else {
                unreachable!()
            };
            let input = types.lists.get(parameters)[0];
            let aggregates = &checker.typed.aggregates;
            let (input, result) = if comparing {
                simd::comparison_intrinsic(types, aggregates, input, result)
            } else {
                simd::conversion_intrinsic(types, aggregates, input, result)
            }
            .map_err(|message| checker.error(site, message))?;
            let primitive = |lane| match types.get(lane) {
                Shape::Primitive(kind) => kind,
                _ => unreachable!(),
            };
            let count = u16::try_from(result.count)?;
            if comparing {
                IntrinsicOp::SimdCompare(
                    packed,
                    count,
                    primitive(input.lane),
                    primitive(result.lane),
                )
            } else {
                IntrinsicOp::SimdCast(packed, count, primitive(input.lane), primitive(result.lane))
            }
        } else if operation == SourceIntrinsic::SimdShuffle {
            let Shape::Function {
                parameters, result, ..
            } = types.get(signature)
            else {
                unreachable!()
            };
            let inputs = types.lists.get(parameters);
            let (input, output) = simd::shuffle_intrinsic(
                types,
                &checker.typed.aggregates,
                inputs[0],
                inputs[2],
                result,
            )
            .map_err(|message| checker.error(site, message))?;
            IntrinsicOp::SimdShuffle {
                input: u16::try_from(input.count)?,
                output: u16::try_from(output.count)?,
                width: u8::try_from(input.width)?,
            }
        } else if operation.simd_memory() {
            let Shape::Function { parameters, .. } = types.get(signature) else {
                unreachable!()
            };
            let params = simd::memory_operands(operation, types.lists.get(parameters));
            let (value, mask) =
                simd::memory_intrinsic(types, &checker.typed.aggregates, params, operation)
                    .map_err(|message| checker.error(site, message))?;
            IntrinsicOp::SimdMemory {
                operation: packed,
                lanes: u16::try_from(value.count)?,
                width: u8::try_from(value.width)?,
                mask_width: u8::try_from(mask.width)?,
            }
        } else {
            let vector =
                simd::lane_intrinsic(types, &checker.typed.aggregates, signature, operation)
                    .map_err(|message| checker.error(site, message))?;
            IntrinsicOp::SimdLane(packed, u16::try_from(vector.count)?)
        };
        self.select_intrinsic(
            def,
            item,
            Intrinsic {
                operation,
                signature,
            },
        );
        Ok(())
    }

    fn select_closure(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        ty: TypeId,
        id: ClosureId,
        arguments: List,
    ) -> Result<DefId> {
        let def = id.symbol();
        if checker
            .typed
            .imported_async_closure_frames
            .as_ref()
            .is_some_and(|frames| frames.contains_key(&id))
        {
            // The imported closure has no synchronous body. Its call
            // constructs a frame and the frame owns the resume instance.
            return Ok(def);
        }
        if !checker.typed.templates.contains_key(&def) {
            self.push_ordinary(&checker.typed, def)?;
            return Ok(def);
        }
        if let Some(&symbol) = self.instances.symbols.get(&ty) {
            return Ok(symbol);
        }
        let symbol = self.select(
            checker,
            site,
            (def, arguments, List::EMPTY),
            BodyContext::Closure,
        )?;
        self.instances.symbols.insert(ty, symbol);
        Ok(symbol)
    }

    fn reference_closure(&mut self, graph: &Graph, symbol: DefId) {
        if let Some(body) = symbol
            .index()
            .checked_sub(graph.definitions.len())
            .and_then(|index| self.instances.bodies.get_mut(index))
        {
            body.use_kind = BodyUse::Referenced;
        }
    }

    fn resolve_trait_callable(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        (method, arguments, lifetimes): (DefId, List, List),
        definition: DefId,
        table: Option<&mut Option<TableImplementation>>,
    ) -> Result<(DefId, List, List)> {
        use declarations::traits::{Evidence, Outcome, UNSATISFIED};
        let inputs = (definition, arguments, lifetimes);
        if let Some(Some(previous)) = table.as_deref()
            && previous.inputs == inputs
        {
            return checker.selected_trait_callable(
                site,
                (method, arguments, lifetimes),
                previous.implementation,
                previous.captures,
            );
        }
        let mut goal = checker.trait_callable_goal(definition, arguments, lifetimes);
        let subject = goal.subject.resolved_type()?;
        let storage = self.opaque_storage.callable_receiver(
            checker,
            &mut self.terms,
            &mut self.trait_proof,
            site,
            subject,
        )?;
        goal.subject = storage.into();
        // A trait such as PartialEq defaults its second operand to
        // Self. Dispatch must use the same representation for both.
        if storage != subject
            && let Shape::Opaque(owner, ..) = checker.typed.types.get(subject)
        {
            for argument in &mut goal.arguments {
                let Argument::Type(value) = *argument else {
                    continue;
                };
                let ty = value.resolved_type()?;
                if ty == subject {
                    *argument = storage.into();
                    continue;
                }
                // The same producer can capture different regions on each call,
                // including inside generic arguments. Use each application's
                // own checked hidden type, even inside a compound operand.
                self.opaque_storage
                    .complete(checker, &mut self.terms, &mut self.trait_proof)?;
                let operand = Substitute::new(
                    &mut checker.typed.types,
                    &mut self.terms,
                    checker.graph,
                    site,
                    |_| None,
                )
                .with_dispatch_receiver(owner)
                .apply(ty)?;
                *argument = Argument::Type(operand);
            }
        }
        // A default method keeps its caller's generic arguments. Select
        // that method with the same receiver as the implementation proof.
        let arguments = if storage != subject && checker.typed.types.contains_projection(subject) {
            let mut actual = checker.typed.types.arguments.get(arguments).to_vec();
            actual[0] = Argument::Type(storage.into());
            checker.typed.types.arguments.intern(&actual)
        } else {
            arguments
        };
        self.terms.reset();
        let outcome =
            self.trait_proof
                .select_callable_instance(checker, site, &mut self.terms, &goal)?;
        if let Outcome::Proven(Evidence::Assumed(application)) = outcome
            && matches!(
                checker.typed.types.get(application.subject),
                Shape::Object(..)
            )
            && checker
                .graph
                .policy_flag(method, crate::names::api_policy::FINAL)
        {
            return Ok((method, arguments, lifetimes));
        }
        if let Outcome::Proven(Evidence::BuiltinIterator { item, cursor }) = outcome {
            if matches!(checker.typed.types.get(cursor), Shape::Generator(..)) {
                return Ok((method, arguments, lifetimes));
            }
            let header = checker
                .graph
                .iteration
                .as_ref()
                .ok_or(Missing("iteration protocol"))?
                .0;
            let conversion = method == header.into_iterator.method;
            if let Some(identity) = Self::resolve_slice_cursor(
                checker,
                goal.subject.resolved_type()?,
                (item, cursor),
                conversion,
            ) {
                return Ok(identity);
            }
            if conversion {
                let types = &mut checker.typed.types;
                let arguments = types.arguments.intern(&[Argument::Type(goal.subject)]);
                return Ok((header.identity, arguments, List::EMPTY));
            }
            if checker
                .graph
                .range_element(&checker.typed.types, cursor)
                .is_some()
            {
                let next = checker
                    .graph
                    .range_next_method(&checker.typed.types, item)
                    .ok_or(Missing("range iterator method"))?;
                return Ok((next, List::EMPTY, List::EMPTY));
            }
            let types = &mut checker.typed.types;
            let Shape::Reference(true, _, referent) = types.get(goal.subject.resolved_type()?)
            else {
                unreachable!();
            };
            let arguments = types.arguments.intern(&[referent.into()]);
            return Ok((header.reference_next, arguments, List::EMPTY));
        }
        if matches!(outcome, Outcome::Proven(Evidence::BuiltinOperator(_)))
            || matches!(outcome, Outcome::Proven(Evidence::Builtin))
                && checker
                    .graph
                    .comparison
                    .as_ref()
                    .is_some_and(|header| header.method_kind(method).is_some())
        {
            return Ok((method, arguments, lifetimes));
        }
        if matches!(outcome, Outcome::Proven(Evidence::Builtin))
            && let Some(header) = &checker.graph.clone_hook
            && header.method == method
        {
            return Ok((header.cursor_clone, arguments, lifetimes));
        }
        if matches!(outcome, Outcome::Proven(Evidence::Builtin))
            && checker
                .graph
                .role(crate::names::source_bindings::Role::Clone)
                == Some(definition)
            && let Some(subject) = goal.subject.concrete()
            && (checker.typed.types.tuple_storage(subject).is_some()
                || checker.builtin_copy_trait(definition, subject))
        {
            return Ok((method, arguments, lifetimes));
        }
        let Outcome::Proven(Evidence::Implemented {
            implementation,
            arguments: captures,
            lifetimes: impl_lifetimes,
        }) = outcome
        else {
            return Err(checker.error(site, UNSATISFIED));
        };
        if let Some(table) = table {
            *table = Some(TableImplementation {
                inputs: (definition, arguments, lifetimes),
                implementation,
                captures: (captures, impl_lifetimes),
            });
        }
        checker.selected_trait_callable(
            site,
            (method, arguments, lifetimes),
            implementation,
            (captures, impl_lifetimes),
        )
    }

    fn select(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        identity: (DefId, List, List),
        context: BodyContext,
    ) -> Result<DefId> {
        let (def, arguments, lifetimes) = identity;
        if checker.graph.metadata.is_some() {
            checker.demand_imported_body(def, site)?;
            if checker.graph.source_options.bodies.inline_calls
                == crate::names::InlineCalls::PreferNative
                && arguments == List::EMPTY
                && matches!(context, BodyContext::Concrete | BodyContext::Caller(_))
                && Self::can_use_inline_entry(checker, def)
            {
                // The provider already compiled the entire dependency
                // closure. Retain the symbol without queuing that work.
                self.instances.ordinary.insert(def);
                return Ok(def);
            }
        }
        let graph = checker.graph;
        let typed = &mut checker.typed;
        let cursor = graph.slice_cursor_method(def).map(|(header, _)| header);
        let shared_body = cursor.is_some_and(|header| header.next == def)
            || graph
                .slice_length
                .is_some_and(|length| length.method == def);
        let cursor_identity = graph.iteration.as_ref().is_some_and(|header| header.0.identity == def)
            && typed.types.arguments.get(arguments).first().is_some_and(|argument| {
                matches!(argument, Argument::Type(ty)
                    if ty.concrete().is_some_and(|ty| graph.slice_cursor_parts(&typed.types, ty).is_some()))
            });
        // Cursor construction preserves its established storage identity.
        // The length and next methods also retain the selected application
        // for symbol numbering, while sharing their region-independent code.
        let slice_storage = cursor_identity
            || cursor.is_some() && !shared_body
            || graph
                .clone_hook
                .as_ref()
                .is_some_and(|header| header.cursor_clone == def);
        let arguments = if slice_storage {
            self.normalize(&mut typed.types, arguments)?
        } else {
            arguments
        };
        let scope = match context {
            BodyContext::Caller(owner) => Some(owner),
            _ => None,
        };
        let range = if graph.has_source_sysroot() {
            self.dependencies.template(typed, def)
        } else {
            dependencies::Range::raw(Self::body_range(typed, def))
        };
        let canonical = graph.has_source_sysroot()
            && matches!(context, BodyContext::Concrete)
            && !shared_body
            && !slice_storage
            && !range.has_bound_call
            && !typed.aggregates.constructors.contains_key(&def);
        // Method selection still uses the complete application. After that,
        // an unscoped body without receiver openings only uses its normalized
        // substitution. Nominal cleanup and forwarded bodies own other keys.
        let identity = if canonical {
            (
                def,
                self.normalize(&mut typed.types, arguments)?,
                List::EMPTY,
                None,
            )
        } else {
            (def, arguments, lifetimes, scope)
        };
        if let Some(&index) = self.identities.get(&identity) {
            return Ok(self.instances.bodies[index].symbol);
        }
        if graph.has_source_sysroot() && self.storage.limit < self.storage.ceiling {
            let links = self
                .storage
                .admit_source_bodies(self.dependencies.template_count());
            self.budget += links;
            typed.traits.credit_instance_work(links);
        }
        let function = typed.function_body(def).copied();
        let source = function.map_or_else(|| graph.def(def).site.unwrap_or(site), |f| f.body);
        let index = self.instances.bodies.len();
        let symbol = graph.definitions.len() + index;
        if index == self.body_limit || symbol >= object::CallableTarget::SYMBOL_BASE {
            return Err(graph.type_diagnostic(site, "generic instantiation body limit exceeded"));
        }
        // The lowering queue uses declaration keys. Reserve disjoint keys
        // for concrete bodies and retain their original declarations for names.
        // Instance records and prepared CFGs are bounded by their byte costs.
        let symbol = DefId::new(symbol);
        let storage = if canonical {
            identity.1
        } else if !matches!(context, BodyContext::Forwarded(_))
            && (shared_body || !slice_storage && scope.is_none())
        {
            self.normalize(&mut typed.types, arguments)?
        } else {
            arguments
        };
        if shared_body {
            debug_assert!(function.is_none());
            let sources = self.slice_bodies.get_or_insert_with(Box::default);
            if let Some(&canonical) = sources.get(&(def, storage)) {
                let original = &self.instances.bodies[canonical];
                let signature = original.signature;
                let body = original.symbol;
                self.storage.charge(
                    size_of::<Instance>() + size_of::<(DefId, DefId)>(),
                    checker,
                    site,
                )?;
                self.instances.bodies.push(Instance {
                    def,
                    symbol,
                    signature,
                    ordinal: u32::try_from(self.next_instance_ordinal)?,
                    arguments: storage,
                    substitution: InstanceSubstitution::Owned(Substitution::default()),
                    capture_calls: None,
                    use_kind: BodyUse::Referenced,
                });
                self.instances
                    .storage_aliases
                    .get_or_insert_with(Box::default)
                    .insert(symbol, body);
                self.next_instance_ordinal += 1;
                self.identities.insert(identity, index);
                return Ok(symbol);
            }
            sources.insert((def, storage), index);
        }
        let active = self.active.entry(def).or_default();
        if *active >= 128 {
            return Err(graph.type_diagnostic(
                source,
                "recursive generic instantiation exceeds 128 active instances",
            ));
        }
        *active += 1;
        // The complete item arguments determine instance identity. The
        // body ABI can reuse representatives with erased free lifetimes.
        let mut body = if let BodyContext::Forwarded(canonical) = context {
            self.specialize_forwarding(checker, site, canonical, symbol)?
        } else {
            self.specialize(checker, site, (def, function), symbol, storage)?
        };
        if matches!(context, BodyContext::Closure) {
            body.use_kind = BodyUse::Closure;
        }
        self.instances.bodies.push(body);
        if checker.typed.async_closures.is_some() {
            // Substitution can close a callable's associated future after
            // the ordinary-frame pass. Resolve its storage before sealing
            // any specialized frame that saves it across suspension.
            for &(_, ty) in &self.instances.bodies[index].substitution.get().types {
                if checker.typed.async_closure_owner(ty).is_some()
                    || OpaqueStorage::async_future_projection(checker, ty).is_some()
                {
                    self.opaque_storage.reveal(
                        checker,
                        &mut self.terms,
                        &mut self.trait_proof,
                        site,
                        ty,
                    )?;
                }
            }
        }
        let async_function = checker.typed.async_function(def).is_some();
        let resumable_blocks = checker.typed.has_resumable_templates(def);
        if async_function || resumable_blocks {
            checker.prepare_applications()?;
            let (planner, frame_owners) = self
                .resumable_frames
                .get_or_insert_with(|| {
                    Box::new((
                        ir::FramePlanner::new(&checker.typed, true),
                        HashMap::default(),
                    ))
                })
                .as_mut();
            let instance = &self.instances.bodies[index];
            if resumable_blocks {
                planner.specialize_blocks(graph, &mut checker.typed, instance, |frame| {
                    frame_owners.entry(frame).or_insert(index);
                })?;
            }
            if async_function {
                let frame = planner.specialize_future(graph, &mut checker.typed, instance)?;
                frame_owners.entry(frame).or_insert(index);
            }
        }
        self.next_instance_ordinal += 1;
        self.identities.insert(identity, index);
        self.work.push(Work {
            def,
            instance: Some(index),
            arguments,
            next: range.next,
            end: range.end,
            cleanup: None,
            closure_start: u32::try_from(self.closure_demands.len())?,
            direct_start: u32::try_from(self.direct_closures.len())?,
            direct_next: u32::try_from(self.direct_closures.len())?,
            value_start: u32::try_from(self.value_callables.len())?,
            completed_inline: false,
            links: range.kind,
        });
        self.prepare_comparison_call(checker, site, index)?;
        self.prepare_iterator_call(checker, site, index)?;
        self.prepare_tuple_clone(checker, site, index)?;
        Ok(symbol)
    }

    fn specialize_forwarding(
        &mut self,
        checker: &Checker<'_>,
        site: Site,
        canonical: usize,
        symbol: DefId,
    ) -> Result<Instance> {
        let source = &mut self.instances.bodies[canonical];
        if source.use_kind == BodyUse::Closure {
            source.use_kind = BodyUse::ForwardingOnly;
        }
        let substitution_storage = source.substitution.reuse_storage();
        let estimate = size_of::<Instance>()
            + promotion_storage(&checker.typed.templates[&source.def])
            + substitution_storage;
        self.storage.charge(estimate, checker, site)?;
        // Reuse the completed type and const substitution. Copy small
        // maps when that takes less space than allocating shared storage.
        Ok(Instance {
            def: source.def,
            symbol,
            ordinal: u32::try_from(self.next_instance_ordinal)?,
            signature: source.signature,
            arguments: source.arguments,
            substitution: source.substitution.reuse(substitution_storage),
            capture_calls: None,
            use_kind: BodyUse::Referenced,
        })
    }

    fn normalize(&mut self, types: &mut Types, arguments: List) -> FactResult<List> {
        // Selection keeps the argument arena live for its entire worklist.
        // Only ordinary, post-dispatch substitutions have a dense list id.
        // Preserve projection family inputs and their binders verbatim.
        if arguments == List::EMPTY || types.arguments.trait_arguments(arguments) != arguments {
            return Ok(arguments);
        }
        let slot = arguments.raw() as usize;
        if let Some(&list) = self.normalized_lists.get(slot)
            && list != List::EMPTY
        {
            return Ok(list);
        }
        self.normalized.clear();
        for index in 0..types.arguments.get(arguments).len() {
            let argument = types.arguments.get(arguments)[index];
            self.normalized.push(match argument {
                Argument::Type(ty) => Argument::Type(
                    self.regions
                        .rewrite(types, ty.resolved_type()?, 0, &erase_free_region)
                        .into(),
                ),
                Argument::Const(_) => argument,
            });
        }
        let result = if types.arguments.get(arguments) == self.normalized {
            arguments
        } else {
            types.arguments.intern(&self.normalized)
        };
        if self.normalized_lists.len() <= slot {
            self.normalized_lists.resize(slot + 1, List::EMPTY);
        }
        self.normalized_lists[slot] = result;
        Ok(result)
    }

    fn specialize(
        &mut self,
        checker: &mut Checker<'_>,
        site: Site,
        (def, function): (DefId, Option<Function>),
        symbol: DefId,
        arguments: List,
    ) -> Result<Instance> {
        let (mut body, bytes) = Instance::specialize_application(
            checker,
            site,
            (def, function),
            symbol,
            arguments,
            (&mut self.terms, &mut self.scalar_ids),
        )?;
        self.storage.charge(bytes, checker, site)?;
        body.ordinal = u32::try_from(self.next_instance_ordinal)?;
        Ok(body)
    }
}

impl Instance {
    fn specialize_application(
        checker: &mut Checker<'_>,
        site: Site,
        (def, function): (DefId, Option<Function>),
        symbol: DefId,
        arguments: List,
        (terms, scalar_ids): (&mut Terms, &mut HashMap<ConstArgument, u32>),
    ) -> Result<(Self, usize)> {
        use std::mem::size_of;

        let graph = checker.graph;
        let projected_signature = checker.has_projected_signature(def);
        let crate_data = &mut checker.typed;
        let parameters =
            function.map_or(0..0, |f| f.parameters.0 as usize..f.parameters.1 as usize);
        let template_signature = if let Some(function) = function {
            function.signature
        } else if let Some(body) = crate_data.imported_bodies.get(&def) {
            body.signature()
        } else {
            let Shape::Item(_, signature, ..) =
                crate_data.types.get(crate_data.definition_type(def)?)
            else {
                return Err(Missing("callable instance signature").into());
            };
            signature
        };
        let template = &crate_data.templates[&def];
        let projected = projected_signature
            || (function.is_none()
                || template.enclosing.is_some()
                || crate_data
                    .opaque_returns
                    .as_ref()
                    .is_some_and(|returns| returns.contains_owner(def)))
                && crate_data.types.contains_projection(template_signature);
        let formals = template.formals(&crate_data.templates);
        let argument_id = arguments;
        let arguments = crate_data.types.arguments.get(arguments);
        let promotions = promotion_storage(template);
        let arguments = arguments.to_vec();
        let argument = |parameter| {
            let slot = formals
                .binary_search_by_key(&parameter, |&(def, _)| def)
                .ok()?;
            Some(arguments[formals[slot].1 as usize])
        };
        let mut constants = Vec::new();
        for &(parameter, slot) in formals {
            if let Argument::Const(value @ ConstArgument::Scalar { ty, bits }) =
                arguments[slot as usize]
            {
                let id = *scalar_ids.entry(value).or_insert_with(|| {
                    let id = crate::arena_index::offset(crate_data.scalars.len());
                    let kind = match crate_data.types.get(ty) {
                        Shape::Primitive(store::Primitive::Bool) => ScalarKind::Bool,
                        Shape::Primitive(store::Primitive::Char) => ScalarKind::Char,
                        _ => ScalarKind::Integer,
                    };
                    crate_data.scalars.push(Scalar { site, kind, bits });
                    id
                });
                constants.push((parameter, InstanceConstant::Scalar(id)));
            } else if let Argument::Const(ConstArgument::Aggregate { value, .. }) =
                arguments[slot as usize]
            {
                constants.push((parameter, InstanceConstant::Aggregate(value)));
            } else if let Argument::Const(ConstArgument::Variant { ty, ordinal }) =
                arguments[slot as usize]
            {
                let variant = crate_data
                    .const_unit_variant(ty, ordinal)
                    .ok_or_else(|| graph.type_diagnostic(site, "invalid const enum argument"))?;
                constants.push((parameter, InstanceConstant::Variant(variant)));
            }
        }
        terms.reset();
        let substitute = Substitute::new(&mut crate_data.types, terms, graph, site, argument);
        let mut types = Vec::with_capacity(template.types.len());
        let roots = crate_data.parameters[parameters]
            .iter()
            .map(|p| p.ty)
            .chain(template.types.iter().copied());
        let signature = if projected {
            let mut pending = Vec::new();
            let mut substitute = substitute.collect_projections(&mut pending);
            let signature = substitute.apply(template_signature)?;
            let mut substituted = Vec::with_capacity(types.capacity());
            for original in roots {
                substituted.push((original, substitute.apply(original)?));
            }
            checker.finish_executable_projections(site, terms, pending)?;
            let signature = Self::finish_projected_type(checker, terms, site, signature)?;
            for (original, selected) in substituted {
                let selected = Self::finish_projected_type(checker, terms, site, selected)?;
                if original != selected {
                    types.push((original, selected));
                }
            }
            signature
        } else {
            let mut substitute = substitute;
            let signature = substitute.apply(template_signature)?;
            let signature = substitute.finish_term(signature)?;
            let mut has_projected_types = false;
            for original in roots {
                let selected = substitute.apply(original)?;
                let selected = substitute.finish_term(selected)?;
                let projected = substitute.types().contains_projection(selected);
                has_projected_types |= projected;
                if original != selected || projected {
                    types.push((original, selected));
                }
            }
            if has_projected_types {
                // The checked body can introduce projections even when
                // its signature provides no indication of them.
                for (_, selected) in &mut types {
                    *selected = checker.normalize_projected_storage(site, *selected)?;
                }
                types.retain(|(original, selected)| original != selected);
            }
            signature
        };
        types.sort_unstable_by_key(|(ty, _)| ty.index());
        types.dedup_by_key(|(ty, _)| *ty);
        // Charge the retained substitution, not all of its inputs. Identity
        // mappings disappear and the argument list is owned by the interner.
        let bytes = size_of::<Instance>()
            + size_of_val(types.as_slice())
            + size_of_val(constants.as_slice())
            + promotions;
        Ok((
            Instance {
                capture_calls: None,
                ordinal: 0,
                def,
                symbol,
                signature,
                arguments: argument_id,
                substitution: InstanceSubstitution::Owned(Substitution {
                    types: types.into_boxed_slice(),
                    constants: constants.into_boxed_slice(),
                }),
                use_kind: BodyUse::Referenced,
            },
            bytes,
        ))
    }

    fn finish_projected_type(
        checker: &mut Checker<'_>,
        terms: &mut Terms,
        site: Site,
        term: Term,
    ) -> Result<TypeId> {
        terms
            .finish(&mut checker.typed.types, term)
            .map_err(|failure| checker.error(site, failure.message()))
    }
}

/// Keeps `'static` and the lifetimes bound inside a type; erases the rest.
pub(super) fn erase_free_region(region: Region, depth: u32) -> Region {
    match region {
        Region::Bound { depth: binder, .. } if binder < depth => region,
        Region::Static => region,
        _ => Region::Erased,
    }
}

fn promotion_storage(template: &Template) -> usize {
    template.promotions.len()
        * (size_of::<(DefId, Site)>() + size_of::<super::constants::TypedValue>())
}

#[cfg(test)]
mod tests {
    use super::InstanceStorage;

    #[test]
    fn repeated_source_demands_do_not_expand_allowances() {
        let mut storage = InstanceStorage::source();
        let initial = storage.limit;
        assert_eq!(storage.admit_source_bodies(5_000), 0);
        assert_eq!(storage.limit, initial);
        storage.ordinary_bodies = 12_000;
        let mut credit = storage.admit_source_bodies(5_000);
        let expanded = storage.limit;
        assert!(expanded > initial && credit > 0);
        for _ in 0..1024 {
            assert_eq!(storage.admit_source_bodies(5_000), 0);
        }
        assert_eq!(storage.limit, expanded);
        let next = storage.admit_source_bodies(5_001);
        assert!(storage.limit > expanded && next > 0);
        credit += next;
        storage.ordinary_bodies = usize::MAX;
        credit += storage.admit_source_bodies(5_001);
        assert_eq!(storage.limit, storage.ceiling);
        assert!(credit <= 1_048_576);
        assert_eq!(storage.admit_source_bodies(usize::MAX), 0);
    }
}

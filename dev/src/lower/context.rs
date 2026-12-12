//! Demand and ABI identities are indexed by already selected semantic definitions/types.
mod adapters;
mod c_boundary;
mod callsite_owners;
mod disposal;
mod niches;
mod reification;
mod startup_native;
use super::{Error, data, function, remainder};
use crate::support::hash::HashMap;
use crate::{
    abi::layout::{Layout, Layouts},
    body::ir::{self, Owner},
    lowir::{
        builder::Builder,
        program::{MemorySpan, Operand, Program, SignatureId, SymbolId, Terminator},
        vocabulary::Type,
    },
    resolve::model::DefId,
    sema::{
        members::Members,
        model::{Declarations, Initializer},
        values::Reader,
    },
    types::{Kind, Primitive, Store, TypeId, aggregate::Definitions, instance::Instance},
};

pub(super) struct Context<'a> {
    pub intrinsics: &'a crate::resolve::model::Intrinsics,
    pub intrinsic_symbols: HashMap<Instance, SymbolId>,
    pub types: &'a Store,
    pub aggregates: &'a Definitions,
    pub members: &'a Members,
    pub constants: Reader<'a>,
    pub definitions: &'a [Option<TypeId>],
    pub initializers: &'a [Initializer],
    pub(super) foreign: Option<&'a crate::sema::foreign::Registry>,
    pub(super) crates: Option<&'a crate::sema::crates::Linkage>,
    imported_symbols: HashMap<DefId, SymbolId>,
    pub layouts: &'a mut Layouts,
    bodies: Bodies<'a>,
    pub destruction: Option<&'a crate::borrow::destruction::Proof>,
    /// Owned body plans, released with their body after emission.
    plans: Option<Plans>,
    forwarding: Option<&'a crate::borrow::incremental::Forwarding>,
    /// Function lowering vectors reused across bodies.
    pub(super) lowering: function::Scratch,
    pub output: Program,
    pub data: data::Storage,
    pub storage_mutation: Option<crate::types::interior_mutability::Query<'a>>,
    body_indices: Vec<Option<usize>>,
    closure_indices: HashMap<crate::types::closure::ClosureId, usize>,
    adapter_indices: HashMap<Generated, usize>,
    instance_indices: HashMap<Instance, usize>,
    symbols: Vec<Option<SymbolId>>,
    signatures: HashMap<(TypeId, bool), SignatureId>,
    reified_symbols: HashMap<Instance, SymbolId>,
    representations: Vec<Option<Representation>>,
    c_abi: Option<Box<crate::abi::classification::Plans>>,
    queue: Vec<usize>,
    pub drop_queue: Vec<crate::body::drops::glue::Id>,
    pub drop_symbols: Vec<Option<SymbolId>>,
    pub objects: &'a crate::sema::vtable_plans::Objects,
    pub virtual_symbols: HashMap<(crate::sema::vtable_plans::ShapeId, u32), SymbolId>,
    pub object_callables: Option<Box<super::virtual_dispatch::Callables>>,
    pub table_symbols: HashMap<crate::sema::vtable_plans::TableId, crate::lowir::data::GlobalId>,
    pub table_queue: Vec<crate::sema::vtable_plans::TableId>,
    pub(super) opaque_value_barrier: Option<crate::lowir::asm::AssemblyId>,
    pub(super) source_fences: [Option<crate::lowir::asm::AssemblyId>; 2],
    abort: Option<SymbolId>,
    unwind_resume: Option<SymbolId>,
    remainders: [Option<SymbolId>; 2],
    /// The ledger whose demand scopes route demanded bodies' charges.
    pub(super) ledger: &'a Declarations,
    /// The demand budget's bytes, carried from its traversal, and the work
    /// demanded bodies' emission paid it.
    demand: [usize; 2],
}
/// Pay what a demanded body's emission scope collected to the demand budget
/// carried from its traversal, against the same fixed cap.
fn pay_demand(demand: &mut [usize; 2], [steps, bytes]: [usize; 2]) -> Result<(), &'static str> {
    let [paid, work] = *demand;
    *demand = [paid.saturating_add(bytes), work.saturating_add(steps)];
    if demand[0] > super::instances::BODY_BYTES {
        return Err(super::instances::BODIES_EXCEEDED);
    }
    Ok(())
}
/// Charge an emission input for proof `index`: a demanded body's charge pays
/// the demand budget, an original's charges lowering's account.
fn charge_indexed(
    demand: &mut [usize; 2],
    facts: &Declarations,
    index: usize,
    (work, bytes): (usize, usize),
) -> Result<(), &'static str> {
    let (charged, demanded) =
        facts.pay_demand_emission(index, || facts.charge_caller_inputs(work, bytes));
    pay_demand(demand, demanded)?;
    charged
}
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Generated {
    Adapter(crate::types::closure::Adapter),
    Future(crate::types::future::EntryKey),
}
#[cfg(test)]
const _: [(); 12] = [(); size_of::<Generated>()];
#[cfg(test)]
const _: [(); 24] = [(); size_of::<(Generated, usize)>()];
#[cfg(test)]
const _: [(); 32] = [(); size_of::<HashMap<Generated, usize>>()];
/// Owned per-body cleanup plans, indexed like the checked bodies.
type Plans = Vec<Option<Box<crate::borrow::destruction::Plan>>>;
/// Checked bodies in final proof order. Lowering consumes an owned body once and
/// leaves only the owner, instance and source header that later demands read.
enum Bodies<'a> {
    Shared(&'a [ir::Body]),
    Owned(Vec<ir::Body>),
}
#[expect(
    clippy::large_enum_variant,
    reason = "one short-lived local per lowered body moves the owned CFG without another allocation"
)]
enum Taken<'a> {
    Shared(&'a ir::Body),
    Owned(ir::Body),
}
impl std::ops::Deref for Taken<'_> {
    type Target = ir::Body;
    fn deref(&self) -> &ir::Body {
        match self {
            Self::Shared(body) => body,
            Self::Owned(body) => body,
        }
    }
}
impl<'a> Bodies<'a> {
    fn as_slice(&self) -> &[ir::Body] {
        match self {
            Self::Shared(bodies) => bodies,
            Self::Owned(bodies) => bodies,
        }
    }
    fn take(&mut self, index: usize) -> Option<Taken<'a>> {
        match self {
            Self::Shared(bodies) => {
                let bodies: &'a [ir::Body] = bodies;
                bodies.get(index).map(Taken::Shared)
            }
            Self::Owned(bodies) => {
                let slot = bodies.get_mut(index)?;
                let header = slot.header();
                Some(Taken::Owned(std::mem::replace(slot, header)))
            }
        }
    }
}
pub(super) fn build(
    facts: &mut Declarations,
    checked: &crate::borrow::Checked<'_>,
    roots: super::roots::Selected<'_>,
) -> Result<Program, Error> {
    let bodies = Bodies::Shared(&checked.program().bodies);
    run(
        facts,
        bodies,
        checked.destruction(),
        None,
        checked.forwarding(),
        roots,
    )
}
/// Lower owned proved bodies, releasing each body and plan after emission.
pub(super) fn build_owned(
    facts: &mut Declarations,
    bodies: Vec<ir::Body>,
    destruction: Option<&crate::borrow::destruction::Proof>,
    plans: Option<Plans>,
    forwarding: &crate::borrow::incremental::Forwarding,
    roots: super::roots::Selected<'_>,
) -> Result<Program, Error> {
    run(
        facts,
        Bodies::Owned(bodies),
        destruction,
        plans,
        Some(forwarding),
        roots,
    )
}
fn run(
    facts: &mut Declarations,
    bodies: Bodies<'_>,
    destruction: Option<&crate::borrow::destruction::Proof>,
    plans: Option<Plans>,
    forwarding: Option<&crate::borrow::incremental::Forwarding>,
    roots: super::roots::Selected<'_>,
) -> Result<Program, Error> {
    if roots.functions.entry.is_some()
        && roots.startup.is_none()
        && crate::sema::entry::source_start(facts)
            .map_err(|message| Error {
                node: None,
                message,
            })?
            .is_some()
    {
        return Err(Error {
            node: None,
            message: "selected Source start requires checked startup instance lowering",
        });
    }
    if let Some(forwarding) = forwarding {
        for (&index, bridge) in forwarding {
            bridge
                .caller(&facts.types, index, |index| {
                    bodies
                        .as_slice()
                        .get(index)
                        .ok_or("factory forwarding lost its actual native body")
                })
                .map_err(|message| Error {
                    node: None,
                    message,
                })?;
        }
    }
    let result = prepare_runtime_entries(facts, bodies.as_slice(), forwarding).and_then(|()| {
        let mut layouts = std::mem::take(&mut facts.layouts);
        let result = Context::build(
            facts,
            &mut layouts,
            (bodies, destruction, plans, forwarding),
            roots,
        );
        facts.layouts = layouts;
        result
    });
    facts.settle_demand();
    let (program, steps) = result?;
    // Demanded bodies' emission work joins the demand traversal's.
    facts.body_work.canonical_steps = facts.body_work.canonical_steps.saturating_add(steps);
    Ok(program)
}
#[derive(Clone, Copy)]
pub(super) struct ScalarStorage {
    pub bytes: u64,
    pub align: u32,
    pub ty: Type,
}
impl ScalarStorage {
    pub const fn span(self) -> MemorySpan {
        MemorySpan {
            bytes: self.bytes,
            align: self.align,
        }
    }
}
#[derive(Clone, Copy)]
pub(super) enum Representation {
    Scalar(Type),
    Object(MemorySpan),
    ScalarObject(ScalarStorage),
}
impl Representation {
    pub const fn span(self) -> Option<MemorySpan> {
        match self {
            Self::Object(span) => Some(span),
            Self::ScalarObject(storage) => Some(storage.span()),
            Self::Scalar(_) => None,
        }
    }
    pub const fn parameter(self) -> Type {
        match self {
            Self::Scalar(ty) => ty,
            Self::Object(_) => Type::Ptr,
            Self::ScalarObject(storage) => storage.ty,
        }
    }
    pub const fn result(self) -> Type {
        match self {
            Self::Scalar(ty) => ty,
            Self::Object(_) => Type::Void,
            Self::ScalarObject(storage) => storage.ty,
        }
    }
}
fn prepare_runtime_entries(
    facts: &mut Declarations,
    bodies: &[crate::body::ir::Body],
    forwarding: Option<&crate::borrow::incremental::Forwarding>,
) -> Result<(), Error> {
    for (index, body) in bodies.iter().enumerate() {
        let error = |message| Error {
            node: Some(body.source.root_site()),
            message,
        };
        if matches!(body.owner, Owner::Closure { .. }) && body.instance.is_none() {
            // The original body has an opened result. Its public callable
            // keeps the source binder and can have different field identities.
            crate::body::instantiate::prepare_signature(facts, body.owner).map_err(error)?;
            continue;
        }
        if let Owner::FutureEntry { key, .. } = body.owner {
            let Some(crate::borrow::incremental::Bridge::Factory(permit)) =
                forwarding.and_then(|origins| origins.get(&index))
            else {
                return Err(error(
                    "future entry requires its actual retained generated-family permit",
                ));
            };
            let future = permit
                .future()
                .ok_or_else(|| error("future entry has an unrelated ordinary factory permit"))?;
            future.require_current(&facts.types, body).map_err(error)?;
            if future.entry() != Some(key) {
                return Err(error("future entry changed its actual generated operation"));
            }
            facts.checked_future_definition(key.future).map_err(error)?;
            continue;
        }
        if matches!(
            body.owner,
            Owner::AsyncBody { .. } | Owner::AsyncApplication { .. } | Owner::FutureEntry { .. }
        ) {
            return Err(error(
                "future body requires its checked generated runtime entry before native lowering",
            ));
        }
        if matches!(body.owner, Owner::GeneratorBody { .. }) {
            return Err(error(
                "generator body requires its checked runtime entry before native lowering",
            ));
        }
        let Owner::Function { definition, .. } = body.owner else {
            continue;
        };
        if facts
            .authored_async_family(definition)
            .map_err(error)?
            .is_none()
        {
            continue;
        }
        let Some(crate::borrow::incremental::Bridge::Factory(permit)) =
            forwarding.and_then(|origins| origins.get(&index))
        else {
            return Err(error(
                "async constructor requires its actual retained generated-family permit",
            ));
        };
        let future = permit
            .future()
            .ok_or_else(|| error("async constructor has an unrelated ordinary factory permit"))?;
        future.require_current(&facts.types, body).map_err(error)?;
        if facts
            .checked_future_definition(future.future())
            .map_err(error)?
            != definition
        {
            return Err(error(
                "async constructor permit belongs to another actual source function",
            ));
        }
    }
    Ok(())
}
impl<'a> Context<'a> {
    pub(super) fn future_pins(&self, index: usize) -> &'a [crate::body::coroutines::PinnedLocal] {
        let Some(crate::borrow::incremental::Bridge::Factory(permit)) = self
            .forwarding
            .and_then(|forwarding| forwarding.get(&index))
        else {
            return &[];
        };
        permit
            .future()
            .map_or(&[], crate::body::coroutines::Permit::pinned_locals)
    }

    pub(super) fn generator_replay(
        &self,
        index: usize,
    ) -> Option<&'a crate::body::generators::coordinates::Replay> {
        let crate::borrow::incremental::Bridge::Factory(permit) = self.forwarding?.get(&index)?
        else {
            return None;
        };
        permit
            .generator()
            .map(crate::body::generators::Permit::replay)
    }

    fn build(
        facts: &'a Declarations,
        layouts: &'a mut Layouts,
        (bodies, destruction, plans, forwarding): (
            Bodies<'a>,
            Option<&'a crate::borrow::destruction::Proof>,
            Option<Plans>,
            Option<&'a crate::borrow::incremental::Forwarding>,
        ),
        roots: super::roots::Selected<'_>,
    ) -> Result<(Program, usize), Error> {
        let source = bodies
            .as_slice()
            .first()
            .map(|body| body.source.root_site());
        let size = bodies
            .as_slice()
            .iter()
            .filter_map(|body| match body.owner.key(body.source) {
                ir::BodyKey::Declaration(definition) => Some(definition.0 as usize + 1),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        let mut context = Self {
            intrinsics: &facts.intrinsics,
            intrinsic_symbols: HashMap::default(),
            types: &facts.types,
            aggregates: &facts.aggregates,
            members: &facts.members,
            constants: Reader::new(facts),
            definitions: &facts.definitions,
            initializers: &facts.initializers,
            foreign: facts.foreign.as_deref(),
            crates: facts.crates.as_deref(),
            imported_symbols: HashMap::default(),
            layouts,
            symbols: vec![None; bodies.as_slice().len()],
            bodies,
            destruction,
            plans,
            forwarding,
            lowering: function::Scratch::default(),
            output: Program::default(),
            data: data::Storage::default(),
            storage_mutation: None,
            body_indices: vec![None; size],
            closure_indices: HashMap::default(),
            adapter_indices: HashMap::default(),
            instance_indices: HashMap::default(),
            signatures: HashMap::default(),
            reified_symbols: HashMap::default(),
            representations: Vec::new(),
            c_abi: None,
            queue: Vec::new(),
            drop_queue: Vec::new(),
            drop_symbols: vec![None; destruction.map_or(0, |d| d.recipes().recipes().len())],
            objects: &facts.objects,
            virtual_symbols: HashMap::default(),
            object_callables: None,
            table_symbols: HashMap::default(),
            table_queue: Vec::new(),
            opaque_value_barrier: None,
            source_fences: [None; 2],
            abort: None,
            unwind_resume: None,
            remainders: [None; 2],
            ledger: facts,
            demand: [facts.carried_demand().map_or(0, |[_, bytes]| bytes), 0],
        };
        let error = |message| Error {
            node: source,
            message,
        };
        context.index_bodies(facts).map_err(error)?;
        context.select_panic_runtime().map_err(error)?;
        for definition in roots.functions.iter() {
            context.demand_definition(definition).map_err(error)?;
        }
        for &definition in roots.globals.iter().chain(roots.weak_storage) {
            context.static_data(definition).map_err(error)?;
        }
        context.emit_module_assemblies()?;
        if let Some(linkage) = facts.crates.as_deref() {
            for &location in linkage.exported_promotions() {
                context.constant_pointer(location).map_err(error)?;
            }
        }
        let startup = roots
            .startup
            .map(|startup| context.demand_startup(startup))
            .transpose()
            .map_err(error)?;
        context.emit_pending(source)?;
        if let Some(startup) = startup {
            context.startup_entry(startup).map_err(error)?;
        } else if let Some(entry) = roots.functions.entry {
            let root = context.demand_definition(entry).map_err(error)?;
            context.entry(root).map_err(error)?;
        } else if context.requires_address_initialization() {
            return Err(error(
                "entry-free library requires packed address initialization support",
            ));
        }
        Ok(context.finish())
    }
    fn select_panic_runtime(&mut self) -> Result<(), &'static str> {
        use crate::support::{bindings::LangItem, runtime_checks::PanicStrategy};
        self.output.panic_strategy = self.ledger.panic_strategy;
        if self.ledger.panic_strategy == PanicStrategy::Unwind
            && let Some(catalog) = self.ledger.source_bindings.as_deref()
            && let Some(definition) = catalog.role_definition(LangItem::EhPersonality)?
        {
            let personality = self.demand_definition(definition)?;
            self.output.bind_rust_personality(personality)?;
        }
        Ok(())
    }
    /// The emitted program and the work demanded bodies' emission paid.
    fn finish(self) -> (Program, usize) {
        let [_, steps] = self.demand;
        #[cfg(test)]
        if self.ledger.carried_demand().is_some() {
            super::instances::record_demand(self.demand[0], steps);
        }
        (self.output, steps)
    }
    /// Demand queues own their identities before any dependency is emitted.
    /// Newly discovered functions, drop glue and data append without recursion.
    fn emit_pending(&mut self, source: Option<crate::body::ir::ProofSite>) -> Result<(), Error> {
        let destruction = self.destruction;
        let mut runtime_cleanup =
            super::runtime_cleanup::State::new(self.types, self.aggregates, self.constants)
                .map_err(|message| Error {
                    node: source,
                    message,
                })?;
        let (mut next, mut next_data, mut next_drop, mut next_table) = (0, 0, 0, 0);
        // Bring-up reports every body that does not lower, then still fails.
        let mut deferred = None;
        while next < self.queue.len()
            || next_data < self.data.pending.len()
            || next_drop < self.drop_queue.len()
            || next_table < self.table_queue.len()
        {
            if next == self.queue.len() {
                if next_drop < self.drop_queue.len() {
                    let id = self.drop_queue[next_drop];
                    let lowered = super::cleanup::glue(self, id).map_err(|message| Error {
                        node: source,
                        message,
                    })?;
                    let symbol = self.drop_symbols[id.0 as usize].ok_or(Error {
                        node: source,
                        message: "missing demanded cleanup symbol",
                    })?;
                    self.output
                        .define(symbol, lowered)
                        .map_err(|message| Error {
                            node: source,
                            message,
                        })?;
                    next_drop += 1;
                    continue;
                }
                if next_table < self.table_queue.len() {
                    self.initialize_table(self.table_queue[next_table])
                        .map_err(|message| Error {
                            node: source,
                            message,
                        })?;
                    next_table += 1;
                    continue;
                }
                self.initialize_data(next_data).map_err(|message| Error {
                    node: source,
                    message,
                })?;
                next_data += 1;
                continue;
            }
            let index = self.queue[next];
            let symbol = self.symbols[index].ok_or(Error {
                node: source,
                message: "missing demanded symbol",
            })?;
            let body = self.bodies.take(index).ok_or(Error {
                node: source,
                message: "missing demanded body",
            })?;
            let owned_plan = self
                .plans
                .as_mut()
                .and_then(|plans| plans.get_mut(index))
                .and_then(Option::take);
            let plan = owned_plan
                .as_deref()
                .or_else(|| destruction.and_then(|proof| proof.plan(index)));
            let signature = self.output.symbols[symbol.0 as usize].signature;
            // A demanded body's emission pays the demand budget, not lowering's
            // input-proportional account.
            let ledger = self.ledger;
            let (lowered, demanded) = ledger.pay_demand_emission(index, || {
                if let Some(lowered) = runtime_cleanup.lower(self, index, &body, signature)? {
                    Ok((lowered, false))
                } else {
                    function::lower(self, index, &body, plan, signature)
                }
            });
            pay_demand(&mut self.demand, demanded).map_err(|message| Error {
                node: Some(body.source.into()),
                message,
            })?;
            let (lowered, naked) = match lowered {
                Ok(lowered) => lowered,
                Err(failure) => {
                    deferred = Some(set_aside(failure, body.source.into())?);
                    next += 1;
                    continue;
                }
            };
            self.output
                .define_body(symbol, lowered, naked)
                .map_err(|message| Error {
                    node: Some(body.source.into()),
                    message,
                })?;
            // An owned body and plan are released here; only its header remains.
            next += 1;
        }
        deferred.map_or(Ok(()), Err)
    }
    /// Whether a static is `#[thread_local]`.
    pub(super) fn thread_local_static(&self, id: DefId) -> bool {
        self.ledger.thread_local_static(id)
    }
    /// The emission boundary retains the original proved owner/instance header.
    pub(super) fn source_body_site(&self, index: usize) -> Option<crate::body::ir::ProofSite> {
        self.bodies
            .as_slice()
            .get(index)
            .map(|body| body.source.into())
    }
    pub(super) fn require_source_body(
        &self,
        index: usize,
        body: &ir::Body,
    ) -> Result<(), &'static str> {
        let retained = self
            .bodies
            .as_slice()
            .get(index)
            .ok_or("source cleanup has no retained proved body")?;
        let instance = body
            .instance
            .ok_or("source cleanup lacks its full instance")?;
        if self.instance_indices.get(&instance) != Some(&index) {
            return Err("source cleanup differs from its retained proved body");
        }
        super::runtime_cleanup::retained_header(retained, body)
    }
    fn index_bodies(&mut self, facts: &Declarations) -> Result<(), &'static str> {
        for (index, body) in self.bodies.as_slice().iter().enumerate() {
            if let Owner::FutureEntry { key, .. } = body.owner {
                if key.operation == crate::types::future::Operation::Poll {
                    let instance = body
                        .instance
                        .ok_or("poll entry lost its actual required function item")?;
                    let growth = crate::support::retained::Growth::map::<Instance, usize>(
                        self.instance_indices.len(),
                        self.instance_indices.capacity(),
                        1,
                    );
                    charge_indexed(
                        &mut self.demand,
                        facts,
                        index,
                        (growth.work.saturating_add(1), growth.bytes),
                    )?;
                    if self.instance_indices.insert(instance, index).is_some() {
                        return Err("duplicate checked future poll instance");
                    }
                    continue;
                }
                let growth = crate::support::retained::Growth::map::<Generated, usize>(
                    self.adapter_indices.len(),
                    self.adapter_indices.capacity(),
                    1,
                );
                charge_indexed(
                    &mut self.demand,
                    facts,
                    index,
                    (
                        growth.work.saturating_add(1),
                        growth.bytes.saturating_add(size_of::<Self>()),
                    ),
                )?;
                if body.instance.is_some()
                    || key.operation != crate::types::future::Operation::Drop
                    || self
                        .adapter_indices
                        .insert(Generated::Future(key), index)
                        .is_some()
                {
                    return Err("duplicate or inconsistent checked future Drop entry");
                }
                continue;
            }
            if let Owner::ClosureAdapter { adapter, .. } = body.owner {
                if body.instance != Some(adapter.instance())
                    || self
                        .adapter_indices
                        .insert(Generated::Adapter(adapter), index)
                        .is_some()
                {
                    return Err("duplicate or inconsistent checked receiver adapter");
                }
                continue;
            }
            if let Owner::Closure { identity, .. } = body.owner {
                if let Some(instance) = body.instance {
                    if !matches!(self.types.kind(instance.ty()), Some(Kind::Closure { identity: selected, .. }) if selected == identity)
                        || self.instance_indices.insert(instance, index).is_some()
                    {
                        return Err("duplicate or inconsistent specialized closure body");
                    }
                } else if self.closure_indices.insert(identity, index).is_some() {
                    return Err("closure body requires a distinct source identity");
                }
                continue;
            }
            let Owner::Function {
                definition,
                signature,
                ..
            } = body.owner
            else {
                if body.instance.is_some() {
                    return Err("non-function body has a callable instance");
                }
                continue;
            };
            if let Some(instance) = body.instance {
                if !matches!(self.types.kind(instance.ty()), Some(Kind::FunctionItem { item, signature: selected, .. }) if item.0 == definition.0 && selected == signature)
                {
                    return Err("specialized body differs from its callable instance");
                }
                if self.instance_indices.insert(instance, index).is_some() {
                    return Err("duplicate specialized callable body");
                }
            } else if self.body_indices[definition.0 as usize]
                .replace(index)
                .is_some()
            {
                return Err("duplicate function body");
            }
        }
        Ok(())
    }
    /// A checked body, or the header an already lowered owned body left behind.
    fn body(&self, index: usize) -> &ir::Body {
        &self.bodies.as_slice()[index]
    }
    pub fn signature(&mut self, ty: TypeId) -> Result<SignatureId, &'static str> {
        self.caller_signature(ty, false)
    }
    pub(super) fn caller_signature(
        &mut self,
        ty: TypeId,
        tracked: bool,
    ) -> Result<SignatureId, &'static str> {
        if let Some(id) = self.signatures.get(&(ty, tracked)) {
            return Ok(*id);
        }
        let Some(Kind::Function {
            bound_regions: _,
            parameters,
            result,
            unsafe_: _,
            convention,
        }) = self.types.kind(ty)
        else {
            return Err("missing selected function signature");
        };
        if tracked && convention != crate::types::callable::Convention::RUST {
            return Err("tracked caller ABI requires an actual Rust signature");
        }
        let mut native = Vec::new();
        let result_type = self.representation(result)?;
        self.require_unadjusted_scalar(convention, result, result_type)?;
        if convention.abi.uses_c_calling_convention()
            && (matches!(result_type, Representation::Object(_))
                || (!matches!(result_type, Representation::ScalarObject(_))
                    && self.non_scalar_boundary(result)?))
        {
            return self.object_signature(ty);
        }
        if matches!(result_type, Representation::Object(_)) {
            native.push(Type::Ptr);
        }
        for (index, parameter) in self
            .types
            .list(parameters)
            .ok_or("missing parameter list")?
            .iter()
            .enumerate()
        {
            if index == 0
                && convention == crate::types::callable::Convention::RUST_CALL
                && matches!(self.types.kind(*parameter), Some(Kind::Dynamic { .. }))
            {
                native.push(Type::Ptr);
                continue;
            }
            let representation = self.representation(*parameter)?;
            self.require_unadjusted_scalar(convention, *parameter, representation)?;
            if convention.abi.uses_c_calling_convention()
                && (self.indirect_argument(*parameter)?.is_some()
                    || matches!(representation, Representation::Object(_))
                    || (!matches!(representation, Representation::ScalarObject(_))
                        && self.non_scalar_boundary(*parameter)?))
            {
                return self.object_signature(ty);
            }
            let representation = representation.parameter();
            if representation != Type::Void {
                native.push(representation);
            }
        }
        if tracked {
            native.push(Type::Ptr);
        }
        let signature = self.output.signature_with_arity(
            &native,
            result_type.result(),
            result == TypeId::NEVER,
            convention.variadic,
        )?;
        self.signatures.insert((ty, tracked), signature);
        Ok(signature)
    }
    pub fn layout(&mut self, ty: TypeId) -> Result<Layout, &'static str> {
        let id = self
            .layouts
            .demand(self.types, self.aggregates, ty)
            .map_err(|e| e.message)?;
        self.layouts
            .at(id)
            .copied()
            .ok_or("missing demanded storage layout")
    }
    /// Native value representation, memoized per canonical type: storage heads,
    /// layouts and pointer metadata are fixed once queried.
    pub fn representation(&mut self, ty: TypeId) -> Result<Representation, &'static str> {
        if let Some(&Some(known)) = self.representations.get(ty.0 as usize) {
            return Ok(known);
        }
        let known = self.represent(ty)?;
        let index = ty.0 as usize;
        if index >= self.representations.len() {
            self.representations
                .resize(index.max(self.types.len()) + 1, None);
        }
        self.representations[index] = Some(known);
        Ok(known)
    }
    fn represent(&mut self, ty: TypeId) -> Result<Representation, &'static str> {
        let ty = self.types.storage_head(ty)?;
        if let Some(Kind::Pattern { base, .. }) = self.types.kind(ty) {
            return self.represent(base);
        }
        if let Some(
            Kind::Reference { referent, .. }
            | Kind::Pointer {
                pointee: referent, ..
            },
        ) = self.types.kind(ty)
        {
            if !self.wide_referent(referent)? {
                return Ok(Representation::Scalar(Type::Ptr));
            }
            let layout = self.layout(ty)?;
            return Ok(Representation::Object(MemorySpan {
                bytes: layout.size,
                align: layout.align,
            }));
        }
        if matches!(
            self.types.kind(ty),
            Some(
                Kind::Tuple(_)
                    | Kind::Array { .. }
                    | Kind::Adt(..)
                    | Kind::Closure { .. }
                    | Kind::Future { .. }
            )
        ) && ty != TypeId::UNIT
        {
            let layout = self.layout(ty)?;
            if let Some(scalar) = self.scalar_object(ty, &layout)? {
                return Ok(Representation::ScalarObject(ScalarStorage {
                    ty: scalar,
                    bytes: layout.size,
                    align: layout.align,
                }));
            }
            return Ok(if layout.size == 0 {
                Representation::Scalar(Type::Void)
            } else {
                Representation::Object(MemorySpan {
                    bytes: layout.size,
                    align: layout.align,
                })
            });
        }
        if matches!(
            self.types.kind(ty),
            Some(Kind::Primitive(Primitive::F16 | Primitive::F128))
        ) {
            let layout = self.layout(ty)?;
            return Ok(Representation::Object(MemorySpan {
                bytes: layout.size,
                align: layout.align,
            }));
        }
        representation(self.types, ty).map(Representation::Scalar)
    }
    pub fn wide_referent(&mut self, ty: TypeId) -> Result<bool, &'static str> {
        use crate::abi::metadata::Metadata;
        match self
            .layouts
            .pointer_metadata(self.types, self.aggregates, ty)?
        {
            Metadata::Thin => Ok(false),
            Metadata::Length | Metadata::VTable(_) => Ok(true),
            Metadata::Unknown(_) => Err("lowering requires resolved pointer metadata"),
        }
    }
    pub fn demand_closure(&mut self, ty: TypeId) -> Result<SymbolId, &'static str> {
        if !matches!(
            self.types.kind(ty),
            Some(Kind::Closure {
                environment: TypeId::UNIT,
                ..
            })
        ) {
            return Err("closure requires a checked environment adapter");
        }
        self.closure_symbol(ty, None)
    }
    pub fn demand_closure_entry(
        &mut self,
        entry: crate::body::invocation_entries::Entry,
    ) -> Result<SymbolId, &'static str> {
        self.demand_captured(entry.target())
    }
    pub(in crate::lower) fn demand_captured(
        &mut self,
        entry: crate::sema::vtable_plans::Captured,
    ) -> Result<SymbolId, &'static str> {
        if entry.adapter.is_some() {
            return self.adapter_symbol(entry);
        }
        let requested = match entry.requested {
            crate::support::call_traits::CallTrait::Fn => crate::types::closure::CallKind::Shared,
            crate::support::call_traits::CallTrait::FnMut => {
                crate::types::closure::CallKind::Mutable
            }
            crate::support::call_traits::CallTrait::FnOnce => crate::types::closure::CallKind::Once,
        };
        let Some(Kind::Closure {
            identity,
            environment,
            ..
        }) = self.types.kind(entry.instance.ty())
        else {
            return Err("selected closure entry has no canonical identity");
        };
        if self.types.closure_kind(identity) != Some(requested) || environment == TypeId::UNIT {
            return Err("selected closure entry permission or environment differs");
        }
        self.closure_symbol(entry.instance.ty(), Some(entry.execution))
    }
    fn closure_symbol(
        &mut self,
        ty: TypeId,
        entry: Option<TypeId>,
    ) -> Result<SymbolId, &'static str> {
        let Some(Kind::Closure { identity, .. }) = self.types.kind(ty) else {
            return Err("closure requires a checked environment adapter");
        };
        let promotion = self
            .ledger
            .crates
            .as_deref()
            .and_then(|linkage| linkage.promoted_handler(ty));
        if let Some(binding) = promotion.filter(|binding| binding.source.is_none()) {
            if entry.is_some() {
                return Err("imported promotion handler cannot acquire a closure receiver");
            }
            let signature = self.signature(binding.signature)?;
            return self
                .output
                .declare(binding.symbol.clone(), signature, false);
        }
        let instance = Instance::closure(self.types, ty)?;
        let &index = self
            .instance_indices
            .get(&instance)
            .or_else(|| self.closure_indices.get(&identity))
            .ok_or("missing checked closure body")?;
        let Owner::Closure {
            signature,
            execution,
            ..
        } = self.body(index).owner
        else {
            return Err("closure body identity mismatch");
        };
        let signature = match (entry, execution) {
            (None, None) => signature,
            (None, Some(execution))
                if matches!(
                    self.types.kind(ty),
                    Some(Kind::Closure {
                        environment: TypeId::UNIT,
                        ..
                    })
                ) =>
            {
                self.entry_abi(signature, execution)?;
                execution
            }
            (Some(entry), Some(execution)) => {
                self.entry_abi(entry, execution)?;
                execution
            }
            _ => return Err("closure demand does not match checked receiver contract"),
        };
        if let Some(symbol) = self.symbols[index] {
            return Ok(symbol);
        }
        let name = if let Some(binding) = promotion {
            self.entry_abi(binding.signature, signature)?;
            binding.symbol.clone()
        } else if self.body(index).instance.is_some() {
            self.internal_name(format!("rg.closure.{}.i{index}", identity.0))?
        } else {
            self.internal_name(format!("rg.closure.{}", identity.0))?
        };
        let signature = self.signature(signature)?;
        let symbol = self.output.declare(name, signature, false)?;
        self.symbols[index] = Some(symbol);
        self.queue.push(index);
        Ok(symbol)
    }
    pub(super) fn demand_reified(&mut self, instance: Instance) -> Result<SymbolId, &'static str> {
        if let Some(Kind::FunctionItem {
            item, signature, ..
        }) = self.types.kind(instance.ty())
            && self.constants.caller_tracking(DefId(item.0))?
        {
            return self.tracked_reification(instance, DefId(item.0), signature);
        }
        self.demand(instance)
    }
    pub fn demand_definition(&mut self, definition: DefId) -> Result<SymbolId, &'static str> {
        let ty = self
            .definitions
            .get(definition.0 as usize)
            .copied()
            .flatten()
            .ok_or("missing demanded function definition")?;
        self.demand(Instance::new(self.types, ty)?)
    }
    pub fn demand(&mut self, instance: Instance) -> Result<SymbolId, &'static str> {
        self.demand_called(instance, None)
    }
    /// A direct call supplies its opened signature. A virtual entry has no body
    /// of its own, and its method item's signature keeps the late-bound binder,
    /// under which the instance's lifetimes sit one level deeper than in the
    /// types the instance prepared.
    pub fn demand_call(
        &mut self,
        instance: Instance,
        signature: TypeId,
    ) -> Result<SymbolId, &'static str> {
        self.demand_called(instance, Some(signature))
    }
    fn demand_called(
        &mut self,
        instance: Instance,
        opened: Option<TypeId>,
    ) -> Result<SymbolId, &'static str> {
        if matches!(self.types.kind(instance.ty()), Some(Kind::Closure { .. })) {
            return self.demand_closure(instance.ty());
        }
        if let Some(member) = self.objects.member(instance) {
            return self.object_member(member);
        }
        if let Some(call) = self.objects.call(instance) {
            return self.virtual_method(instance, call, opened);
        }
        let Some(Kind::FunctionItem { item, .. }) = self.types.kind(instance.ty()) else {
            return Err("invalid demanded callable instance");
        };
        let definition = DefId(item.0);
        if let Some(function) = self.foreign.and_then(|r| r.function(definition))
            && function.linkage == crate::support::linkage::Linkage::Import
        {
            if let Some(&symbol) = self.imported_symbols.get(&definition) {
                return Ok(symbol);
            }
            if let crate::support::linkage::Naming::Exact(name) = function.naming
                && let Some(intrinsic) = self
                    .foreign
                    .and_then(|registry| registry.names().llvm(name))
            {
                return self.demand_llvm(instance, function, intrinsic);
            }
            if let Some(export) = self.runtime_abort_export(function)? {
                let symbol = self.demand_definition(export)?;
                self.imported_symbols.insert(definition, symbol);
                return Ok(symbol);
            }
            let signature = self.signature(function.signature)?;
            let name = super::linkage::select(
                self.foreign.map(crate::sema::foreign::Registry::names),
                function.naming,
                super::linkage::Identity::Callable(instance),
                |identity| self.rust_name(identity, None),
            )?;
            let symbol = self.output.declare(name, signature, false)?;
            self.imported_symbols.insert(definition, symbol);
            return Ok(symbol);
        }
        if let Some(intrinsic) = self.intrinsics.identify(definition) {
            return self.demand_intrinsic(intrinsic, instance);
        }
        let index = if let Some(&index) = self.instance_indices.get(&instance) {
            index
        } else {
            if self
                .definitions
                .get(definition.0 as usize)
                .copied()
                .flatten()
                .is_some_and(|ty| self.types.contains_parameters(ty) == Some(true))
            {
                return Err("generic callable execution requires demanded instances");
            }
            self.body_indices
                .get(definition.0 as usize)
                .copied()
                .flatten()
                .ok_or("missing called function body")?
        };
        if let Some(symbol) = self.symbols[index] {
            return Ok(symbol);
        }
        let symbol = self.declare_body_symbol(instance, definition, index)?;
        self.symbols[index] = Some(symbol);
        self.queue.push(index);
        Ok(symbol)
    }
    fn declare_body_symbol(
        &mut self,
        instance: Instance,
        definition: DefId,
        index: usize,
    ) -> Result<SymbolId, &'static str> {
        let signature = match self.body(index).owner {
            Owner::Function { signature, .. } => signature,
            Owner::FutureEntry { key, signature, .. }
                if key.operation == crate::types::future::Operation::Poll =>
            {
                signature
            }
            _ => return Err("call target is not a checked callable entry"),
        };
        let tracked = self.constants.caller_tracking(definition)?;
        let signature = self.caller_signature(signature, tracked)?;
        let naming = self
            .foreign
            .and_then(|r| r.function(definition))
            .map_or(crate::support::linkage::Naming::Rust, |f| f.naming);
        let specialization = self.body(index).instance.map(|_| index);
        let name = super::linkage::select(
            self.foreign.map(crate::sema::foreign::Registry::names),
            naming,
            super::linkage::Identity::Callable(instance),
            |identity| self.rust_name(identity, specialization),
        )?;
        // The provider identity may cross a crate boundary. Its body
        // index is private to each emitting unit, including the provider.
        if specialization.is_some()
            && matches!(naming, crate::support::linkage::Naming::Rust)
            && self.crates.is_some_and(|linkage| {
                linkage.prefix().is_some() || linkage.rust_symbol(definition).is_some()
            })
        {
            self.output.internal_function(name, signature)
        } else {
            self.output.declare(name, signature, false)
        }
    }
    pub fn abort(&mut self) -> Result<SymbolId, &'static str> {
        if let Some(symbol) = self.abort {
            return Ok(symbol);
        }
        let signature = self.output.signature(&[], Type::Void, true)?;
        let symbol = self.output.declare("abort".into(), signature, false)?;
        self.abort = Some(symbol);
        Ok(symbol)
    }
    pub(super) fn unwind_resume(&mut self) -> Result<SymbolId, &'static str> {
        if let Some(symbol) = self.unwind_resume {
            return Ok(symbol);
        }
        let signature = self.output.signature(&[Type::Ptr], Type::Void, true)?;
        let symbol = self
            .output
            .declare("_Unwind_Resume".into(), signature, false)?;
        self.unwind_resume = Some(symbol);
        Ok(symbol)
    }
    pub fn remainder(&mut self, ty: Type) -> Result<SymbolId, &'static str> {
        let index = match ty {
            Type::F32 => 0,
            Type::F64 => 1,
            _ => return Err("nonfloating remainder helper"),
        };
        if let Some(symbol) = self.remainders[index] {
            return Ok(symbol);
        }
        let signature = self.output.signature(&[ty, ty], ty, false)?;
        let symbol = self.output.declare(
            self.internal_name(format!("rg.rem.{}", ty.name()))?,
            signature,
            false,
        )?;
        self.output.define(symbol, remainder::build(ty)?)?;
        self.remainders[index] = Some(symbol);
        Ok(symbol)
    }
    fn entry(&mut self, root: SymbolId) -> Result<(), &'static str> {
        let signature = self.output.signature(&[], Type::I64, false)?;
        let symbol = self.output.declare("main".into(), signature, true)?;
        let target = self.output.symbols[root.0 as usize].signature;
        let mut builder = Builder::default();
        let entry = builder.block()?;
        builder.enter(entry)?;
        self.initialize_addresses(&mut builder)?;
        builder.call(target, Type::Void, Operand::Symbol(root), &[])?;
        if self.output.noreturn(target)? {
            builder.terminate(Terminator::Unreachable)?;
        } else {
            let zero = builder.integer(Type::I64, 0)?;
            builder.terminate(Terminator::Return(Some(zero)))?;
        }
        self.output.define(symbol, builder.finish()?)?;
        Ok(())
    }
}
pub(super) fn representation(types: &Store, ty: TypeId) -> Result<Type, &'static str> {
    let ty = types.storage_head(ty)?;
    if ty == TypeId::UNIT || ty == TypeId::NEVER {
        return Ok(Type::Void);
    }
    Ok(match types.kind(ty).ok_or("missing canonical type")? {
        Kind::FunctionItem { .. } => Type::Void,
        Kind::Pattern { base, .. } => return representation(types, base),
        Kind::Function { .. } | Kind::Pointer { .. } => Type::Ptr,
        Kind::Primitive(p) => match p {
            Primitive::Bool => Type::I1,
            Primitive::Char | Primitive::U32 => Type::U32,
            Primitive::I8 => Type::I8,
            Primitive::U8 => Type::U8,
            Primitive::I16 => Type::I16,
            Primitive::U16 => Type::U16,
            Primitive::I32 => Type::I32,
            Primitive::I64 | Primitive::U64 | Primitive::Isize | Primitive::Usize => Type::I64,
            Primitive::I128 | Primitive::U128 => Type::I128,
            Primitive::F32 => Type::F32,
            Primitive::F64 => Type::F64,
            Primitive::F16 | Primitive::F128 => {
                return Err("wide floating runtime lowering is not implemented");
            }
            Primitive::Str => return Err("unsized values require later lowering"),
        },
        Kind::Reference { referent, .. } => {
            if types.is_sized(referent) != Some(true) {
                return Err("unsized pointer metadata requires later layout support");
            }
            Type::Ptr
        }
        _ => return Err("aggregate values require layout lowering"),
    })
}

/// Set aside a body that does not lower, at its own site, so that a bring-up
/// compilation reports every such body; the failure is returned to stop
/// emission outside the bring-up profile or when it names no source site.
fn set_aside(failure: Error, body: crate::body::ir::ProofSite) -> Result<Error, Error> {
    let node = failure.node.or(Some(body));
    if crate::body::bringup::defer_site(
        crate::support::bringup::Stage::Lowering,
        node,
        failure.message,
    ) {
        Ok(Error {
            node,
            message: failure.message,
        })
    } else {
        Err(failure)
    }
}

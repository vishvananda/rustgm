use crate::names::types::ir::build::BuildResult;
use crate::source::{Missing, output_index};
mod async_closure;
mod coroutine;
mod future;
pub(in crate::names::types::ir) use future::RESUME_PARAMETER;
mod liveness;

use super::super::destruction::FrameCleanup;
use super::super::flow::Checks;
use super::super::loans::Verifier;
use super::regions::ContractInputs;
use super::{
    AggregateOp, AwaitPoint, Block, BlockId, Body, BodyKind, BorrowKind, Builder, CallOperands,
    DefId, Graph, HashMap, HashSet, Instruction, LocalId, LocalRole, Model, NEVER, NodeId,
    NonZeroU32, Operation, Place, ProjectionKind, Range, ReadKind, Result, Rvalue, Scratch, Shape,
    Site, SliceProjection, Syntax, Task, Terminator, TypeId, TypedCrate, UNIT, ValueId, selected,
};
use crate::names::source_bindings::Role;
use crate::names::types::body::closure::Environment;
use crate::names::types::declarations::generics::Argument;
use crate::names::types::instances::Instance;
use crate::names::types::layout::{Alignments, LayoutWork};
use crate::names::types::{ClosureId, Region};
use crate::numeric::IntType;
pub(in crate::names::types::ir) use liveness::Storage;
use std::sync::Arc;

type FrameDropWork<'a> = (
    &'a mut Option<Box<super::super::destruction::Planner>>,
    &'a mut Option<Box<LayoutWork>>,
    &'a mut Vec<(LocalId, u32)>,
    &'a mut Vec<(u32, u32)>,
);

pub(in crate::names::types) struct GeneratorBody {
    source: Site,
    facts: Option<NonZeroU32>,
    bounds_panic: bool,
    pub(in crate::names::types::ir) frame: GeneratorFrame,
}

impl GeneratorBody {
    pub(in crate::names::types) fn local_facts(&self) -> Option<u32> {
        self.facts.map(|facts| facts.get() - 1)
    }

    pub(in crate::names::types) fn runtime_panics(&self, unwind: bool) -> [Option<Role>; 3] {
        [
            self.frame.kind.completed_panic(),
            self.frame.kind.poisoned_panic(unwind),
            self.bounds_panic.then_some(Role::PanicBoundsCheck),
        ]
    }
}

#[derive(Clone)]
pub(in crate::names::types::ir) struct GeneratorFrame {
    pub(in crate::names::types::ir) storage: TypeId,
    pub(in crate::names::types::ir) saved: Box<[Storage]>,
    first_pinned: u32,
    pub(in crate::names::types::ir) capture_projections: u32,
    pub(in crate::names::types::ir) reloads: Box<[(BlockId, ValueId)]>,
    pub(in crate::names::types::ir) variants: [u32; 2],
    pub(in crate::names::types::ir) loop_exits: Box<[(BlockId, BlockId)]>,
    pub(in crate::names::types::ir) await_blocks: Box<[BlockId]>,
    pub(in crate::names::types::ir) kind: FrameKind,
    pub(in crate::names::types::ir) cleanup: Option<Arc<FrameCleanup>>,
}

impl GeneratorFrame {
    pub(in crate::names::types::ir) fn slot(&self, storage: Storage) -> Option<usize> {
        liveness::frame_slot(&self.saved, self.first_pinned as usize, storage)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(in crate::names::types::ir) enum FrameKind {
    Generator,
    Future,
    Coroutine,
}

fn frame_discriminant(state: usize) -> Result<TypeId> {
    let kind = if u8::try_from(state).is_ok() {
        IntType::U8
    } else if u16::try_from(state).is_ok() {
        IntType::U16
    } else {
        u32::try_from(state)?;
        IntType::U32
    };
    Ok(Primitive::Integer(kind).ty())
}

impl FrameKind {
    fn variants(self, typed: &TypedCrate) -> Result<[u32; 2]> {
        Ok(match self {
            FrameKind::Future => typed.poll_variants()?,
            FrameKind::Coroutine => typed
                .coroutine_variants
                .ok_or(crate::names::Missing("coroutine variants"))?,
            FrameKind::Generator => {
                typed
                    .generator_contract
                    .ok_or(crate::names::Missing("generator contract"))?
                    .variants
            }
        })
    }

    pub(in crate::names::types::ir) fn pinned(self) -> bool {
        self != Self::Generator
    }

    pub(in crate::names::types::ir) fn completed_panic(self) -> Option<Role> {
        match self {
            Self::Future => Some(Role::PanicAsyncFnResumed),
            Self::Coroutine => Some(Role::PanicCoroutineResumed),
            Self::Generator => None,
        }
    }

    pub(in crate::names::types::ir) fn poisoned_panic(self, unwind: bool) -> Option<Role> {
        match self {
            Self::Future => Some(Role::PanicAsyncFnResumedPanic),
            Self::Coroutine => Some(Role::PanicCoroutineResumedPanic),
            Self::Generator => unwind.then_some(Role::PanicGenFnNonePanic),
        }
    }
}

use crate::names::types::regions::{BorrowSlots, Proof, types::Walk};
use crate::names::types::store::{Abi, List, Primitive};

impl TypedCrate {
    pub(in crate::names::types) fn prepare_generator_frames(
        &mut self,
        graph: &Graph,
        native: bool,
    ) -> Result<()> {
        if self.generator_contract.is_none()
            && self.await_variants.is_none()
            && self.coroutine_variants.is_none()
        {
            self.frames_prepared = true;
            return Ok(());
        }
        let unit_signature = self.types.intern(Shape::Function {
            binders: 0,
            parameters: List::EMPTY,
            result: UNIT,
            unsafe_: false,
            abi: Abi::Rust,
            variadic: false,
        });
        let mut planner = FramePlanner::new(self, native);
        let sources = self
            .generator_sources()?
            .into_iter()
            .map(|(site, facts)| (site, facts, None));
        let futures = self
            .functions
            .iter()
            .copied()
            .filter(|f| {
                self.async_function(f.def).is_some_and(|(frame, _)| {
                    matches!(self.types.get(frame), Shape::Future(_, _, List::EMPTY))
                })
            })
            .map(|f| (f.body, f.facts, Some(f)));
        let mut sources: Vec<_> = sources.chain(futures).collect();
        for &(_, _, function) in &sources {
            if let Some(function) = function {
                let (ty, _) = self
                    .async_function(function.def)
                    .ok_or(crate::names::Missing("async function"))?;
                self.reveal_constructed_future(function.signature, ty);
            }
        }
        let async_closure_facts: HashSet<_> = self
            .closures
            .iter()
            .filter(|function| {
                ClosureId::from_symbol(function.def, self.closure_count)
                    .is_some_and(|id| self.is_async_closure(id))
            })
            .map(|function| function.facts)
            .collect();
        let mut closure_blocks: HashMap<u32, Vec<(Site, TypeId)>> = HashMap::default();
        let mut retained = 0;
        for index in 0..sources.len() {
            let (site, facts, function) = sources[index];
            if function.is_none() {
                let ty = self.facts[site.file.index()][site.node.index()]
                    .ok_or(Missing("resumable expression type"))?;
                if self.types.has_parameters(ty) {
                    self.resumable_templates
                        .get_or_insert_with(Box::default)
                        .entry(facts)
                        .or_default()
                        .push((site, ty));
                    continue;
                }
                if async_closure_facts.contains(&facts) {
                    closure_blocks.entry(facts).or_default().push((site, ty));
                }
            }
            sources[retained] = sources[index];
            retained += 1;
        }
        sources.truncate(retained);
        planner.prepare_async_closures(graph, self, unit_signature, &mut closure_blocks)?;
        for (site, facts, function) in sources {
            if let Some(function) = function {
                planner.scratch.facts.load_reused(self, facts);
                let (ty, _) = self
                    .async_function(function.def)
                    .ok_or(crate::names::Missing("async function"))?;
                self.build_future_cfg(
                    graph,
                    (&mut planner.model, &mut planner.scratch),
                    &function,
                    (function.signature, None),
                    ty,
                )?;
                let captures = (function.parameters.1 - function.parameters.0) as usize;
                planner.seal(graph, self, (site, Some(facts)), ty, captures)?;
            } else {
                let ty = self.facts[site.file.index()][site.node.index()]
                    .ok_or(crate::names::Missing("expression type"))?;
                if self.generator_body(ty).is_none() {
                    planner.prepare_authored_block(
                        graph,
                        self,
                        (site, facts, ty),
                        unit_signature,
                    )?;
                }
            }
        }
        self.frames_prepared = true;
        Ok(())
    }

    pub(in crate::names::types) fn async_marker_storage(
        &mut self,
        graph: &Graph,
        def: DefId,
    ) -> Result<Option<TypeId>> {
        if let Some(cached) = self
            .types
            .async_marker_storage
            .as_ref()
            .and_then(|map| map.get(&def))
        {
            return Ok(*cached);
        }
        let Some((template, _)) = self.async_function(def) else {
            return self.async_block_marker_storage(graph, def);
        };
        if let Some(storage) = self.types.frame_storage(template) {
            self.types
                .async_marker_storage
                .get_or_insert_with(Box::default)
                .insert(def, Some(storage));
            return Ok(Some(storage));
        }
        if self.await_variants.is_none() {
            return Ok(None);
        }
        let Some(function) = self.function_body(def).copied() else {
            return Ok(None);
        };
        let mut planner = FramePlanner::new(self, true);
        planner.scratch.facts.load_reused(self, function.facts);
        self.build_future_cfg(
            graph,
            (&mut planner.model, &mut planner.scratch),
            &function,
            (function.signature, None),
            template,
        )?;
        let captures = (function.parameters.1 - function.parameters.0) as usize;
        let storage = planner.marker_storage(self, captures);
        self.types
            .async_marker_storage
            .get_or_insert_with(Box::default)
            .insert(def, Some(storage));
        Ok(Some(storage))
    }

    fn async_block_marker_storage(&mut self, graph: &Graph, def: DefId) -> Result<Option<TypeId>> {
        let Some((facts, site, template)) = self.resumable_templates.as_deref().and_then(|map| {
            map.iter().find_map(|(&facts, entries)| {
                entries.iter().find_map(|&(site, ty)| {
                    matches!(self.types.get(ty), Shape::Future(id, ..) if id.owner == def)
                        .then_some((facts, site, ty))
                })
            })
        }) else {
            return Ok(None);
        };
        if let Some(storage) = self.types.frame_storage(template) {
            self.types
                .async_marker_storage
                .get_or_insert_with(Box::default)
                .insert(def, Some(storage));
            return Ok(Some(storage));
        }
        if self.await_variants.is_none() {
            return Ok(None);
        }
        let unit_signature = self.types.intern(Shape::Function {
            binders: 0,
            parameters: crate::names::types::store::List::EMPTY,
            result: UNIT,
            unsafe_: false,
            abi: crate::names::types::store::Abi::Rust,
            variadic: false,
        });
        let mut planner = FramePlanner::new(self, true);
        planner.scratch.facts.load_reused(self, facts);
        self.build_resumable_block(
            graph,
            (&mut planner.model, &mut planner.scratch),
            (def, site, template),
            (unit_signature, None),
        )?;
        let captures = self
            .resumable_environment(def)
            .map_or(0, |env| env.fields.len());
        let storage = planner.marker_storage(self, captures);
        self.types
            .async_marker_storage
            .get_or_insert_with(Box::default)
            .insert(def, Some(storage));
        Ok(Some(storage))
    }

    pub(in crate::names::types) fn generator_body(&self, ty: TypeId) -> Option<&GeneratorBody> {
        self.generator_bodies.as_ref()?.get(&ty)
    }

    pub(in crate::names::types) fn frame_owner(&self, ty: TypeId) -> Option<DefId> {
        match self.types.get(ty) {
            Shape::Future(id, ..) => Some(id.owner),
            Shape::Generator(def, ..) | Shape::Coroutine(def, ..) => Some(def),
            _ => None,
        }
    }

    pub(in crate::names::types) fn resumable_result(&self, ty: TypeId) -> TypeId {
        self.future_output(ty)
            .or_else(|| self.coroutine_types(ty).map(|[_, _, result]| result))
            .unwrap_or(UNIT)
    }

    pub(in crate::names::types) fn generator_next_receiver(
        &self,
        graph: &Graph,
        method: DefId,
        signature: TypeId,
    ) -> Option<TypeId> {
        if graph.role(crate::names::source_bindings::Role::IteratorNext) != Some(method) {
            return None;
        }
        let Shape::Function { parameters, .. } = self.types.get(signature) else {
            return None;
        };
        let &[receiver] = self.types.lists.get(parameters) else {
            return None;
        };
        let Shape::Reference(true, _, frame) = self.types.get(receiver) else {
            return None;
        };
        let frame = self.types.revealed(frame).unwrap_or(frame);
        matches!(self.types.get(frame), Shape::Generator(..)).then_some(frame)
    }

    pub(in crate::names::types) fn generator_resume_signature(
        &mut self,
        ty: TypeId,
    ) -> Result<TypeId> {
        let types = &mut self.types;
        let Shape::Generator(_, item, _) = types.get(ty) else {
            unreachable!()
        };
        let option = self
            .generator_contract
            .ok_or(Missing("generator contract"))?
            .option;
        let Shape::Aggregate(def, nominal, lifetimes, _) = types.get(option) else {
            unreachable!()
        };
        let arguments = types.arguments.intern(&[Argument::Type(item.into())]);
        let result = types.intern(Shape::Aggregate(def, nominal, lifetimes, arguments));
        let reference = types.intern(Shape::Reference(
            true,
            Region::Bound { depth: 0, index: 0 },
            ty,
        ));
        let parameters = types.lists.intern(&[reference]);
        Ok(types.intern(Shape::Function {
            binders: 1,
            parameters,
            result,
            unsafe_: false,
            abi: Abi::Rust,
            variadic: false,
        }))
    }

    fn resumable_environment(&self, def: DefId) -> Option<&Environment> {
        self.resumable_environments.as_ref()?.get(&def)
    }

    pub(in crate::names::types) fn resumable_block_captures(
        &self,
        def: DefId,
    ) -> Option<Vec<TypeId>> {
        let env = self.resumable_environment(def)?;
        Some(env.fields.iter().map(|field| field.storage).collect())
    }

    pub(in crate::names::types) fn resumable_capture_types(&self, def: DefId) -> Vec<TypeId> {
        self.resumable_environment(def)
            .into_iter()
            .flat_map(|env| env.fields.iter())
            .map(|field| field.storage)
            .collect()
    }

    pub(in crate::names::types) fn has_resumable_templates(&self, def: DefId) -> bool {
        self.function_body(def).is_some_and(|body| {
            self.resumable_templates
                .as_ref()
                .is_some_and(|templates| templates.contains_key(&body.facts))
        }) || self
            .imported_bodies
            .get(&def)
            .is_some_and(|body| !body.authored_frames().is_empty())
    }

    fn build_resumable_block(
        &self,
        graph: &Graph,
        (model, scratch): (&mut Model, &mut Scratch),
        (def, site, ty): (DefId, Site, TypeId),
        (signature, instance): (TypeId, Option<&Instance>),
    ) -> BuildResult<()> {
        scratch.generator_loop_exits.clear();
        scratch.await_children.clear();
        let output = self.future_output(ty);
        let coroutine = self.coroutine_types(ty);
        let mut builder = Builder::new(
            graph,
            self,
            model,
            scratch,
            def,
            site,
            output
                .or(coroutine.map(|[_, _, result]| result))
                .unwrap_or(UNIT),
            BodyKind::Function(signature),
            None,
        )?;
        builder.instance = instance;
        builder.bind_resumable_environment(def)?;
        if let Some([input, _, _]) = coroutine {
            builder.finish_coroutine(input)?;
            return Ok(());
        }
        builder.root.generator = true;
        if output.is_some() {
            builder.bind_poll_context()?;
        }
        builder.finish()?;
        Ok(())
    }

    pub(super) fn build_generator_resume(
        &self,
        graph: &Graph,
        (model, scratch): (&mut Model, &mut Scratch),
        ty: TypeId,
        instance: &Instance,
    ) -> BuildResult<()> {
        let signature = instance.signature;
        let generator = self.generator_body(ty).ok_or(Missing("generator body"))?;
        let imported_resume = self
            .imported_async_closure_frame(ty)
            .map(|(resume, _)| resume)
            .or_else(|| self.frame_owner(ty));
        if let Some(def) = imported_resume
            && let Some(imported) = self.imported_bodies.get(&def)
        {
            imported.append_resume(self, model, instance)?;
            model
                .bodies
                .last_mut()
                .ok_or(Missing("last generated body"))?
                .def = instance.symbol;
            model
                .generator_frames
                .get_or_insert_with(Box::default)
                .insert(instance.symbol, generator.frame.clone());
            return Ok(());
        }
        scratch.facts.load_reused(
            self,
            generator
                .facts
                .ok_or(Missing("generator body facts"))?
                .get()
                - 1,
        );
        match self.types.get(ty) {
            Shape::Generator(def, ..) | Shape::Coroutine(def, _) => {
                self.build_resumable_block(
                    graph,
                    (model, scratch),
                    (def, generator.source, ty),
                    (signature, Some(instance)),
                )?;
            }
            Shape::Future(id, ..) if let Some(function) = self.function_body(id.owner) => {
                self.build_future_cfg(
                    graph,
                    (model, scratch),
                    function,
                    (signature, Some(instance)),
                    ty,
                )?;
            }
            Shape::Future(id, ..) => {
                self.build_resumable_block(
                    graph,
                    (model, scratch),
                    (id.owner, generator.source, ty),
                    (signature, Some(instance)),
                )?;
            }
            _ => unreachable!(),
        }
        model
            .generator_frames
            .get_or_insert_with(Box::default)
            .insert(instance.symbol, generator.frame.clone());
        Ok(())
    }

    pub(in crate::names::types) fn generator_sources(&self) -> BuildResult<Vec<(Site, u32)>> {
        let mut body = 0;
        let mut sources = Vec::new();
        for (index, &(site, operation)) in self.operations.iter().enumerate() {
            if matches!(
                operation,
                Operation::Generator | Operation::AsyncBlock | Operation::Coroutine
            ) {
                while self.body_facts[body + 1].operations as usize <= index {
                    body += 1;
                }
                sources.push((site, output_index(body)?));
            }
        }
        Ok(sources)
    }

    pub(super) fn capture_generated_blocks(
        &self,
        graph: &Graph,
        (model, scratch): (&mut Model, &mut Scratch),
        metadata: &mut crate::names::types::metadata::MetadataWriter<'_>,
    ) -> Result<()> {
        let blocks = metadata.generated_block_entries();
        if blocks.is_empty() {
            return Ok(());
        }
        model.clear();
        model.native_calls = true;
        model.plan_destruction = true;
        let mut checks = Checks::new(graph, self, None);
        checks.enable_borrow_checks();
        checks.enable_destructor_checks();
        let mut order = Vec::new();
        let mut loans = GeneratorLoans::new(self);
        let mut loaded = None;
        for block in blocks {
            if loaded != Some(block.facts) {
                scratch.facts.load_reused(self, block.facts);
                loaded = Some(block.facts);
            }
            let start = model.template_start()?;
            if block.capture_projections.is_some() {
                let function = self
                    .closure_body(block.owner)
                    .ok_or(crate::names::Missing("checked closure body"))?;
                self.build_future_cfg(
                    graph,
                    (model, scratch),
                    function,
                    (block.signature, None),
                    block.frame,
                )?;
            } else {
                self.build_resumable_block(
                    graph,
                    (model, scratch),
                    (block.def, block.site, block.frame),
                    (block.signature, None),
                )?;
            }
            if model.reference_operation.is_some() {
                loans.prepare(graph, self, model, block.facts)?;
                loans
                    .verifier
                    .body(graph, self, model, &loans.proof, None)?;
            }
            checks.body(model, &model.bodies[0], &mut order)?;
            checks.check_guard_aliases()?;
            self.capture_metadata_with_frame(
                graph,
                block.def,
                model,
                (start, &loans.proof),
                Some(scratch),
                metadata,
            );
            order.clear();
            model.clear();
        }
        Ok(())
    }
}

pub(in crate::names::types) struct FramePlanner {
    model: Model,
    scratch: Scratch,
    order: Vec<BlockId>,
    work: super::super::flow::CheckWork,
    liveness: liveness::Work,
    loans: Option<GeneratorLoans>,
    capture_regions: Option<Box<Walk>>,
    fields: Vec<TypeId>,
    saved: Vec<Storage>,
    cancellation: Option<Box<super::super::destruction::Planner>>,
    cancellation_layout: Option<Box<LayoutWork>>,
    owned_slots: Vec<(LocalId, u32)>,
    owned_temporaries: HashMap<ValueId, LocalId>,
}

impl FramePlanner {
    fn prepare_authored_block(
        &mut self,
        graph: &Graph,
        typed: &mut TypedCrate,
        (site, facts, ty): (Site, u32, TypeId),
        signature: TypeId,
    ) -> Result<()> {
        self.scratch.facts.load_reused(typed, facts);
        let def = typed
            .frame_owner(ty)
            .ok_or(crate::names::Missing("frame owner"))?;
        typed.build_resumable_block(
            graph,
            (&mut self.model, &mut self.scratch),
            (def, site, ty),
            (signature, None),
        )?;
        let captures = typed
            .resumable_environment(def)
            .map_or(0, |env| env.fields.len());
        self.seal(graph, typed, (site, Some(facts)), ty, captures)
    }

    pub(in crate::names::types) fn new(typed: &TypedCrate, native: bool) -> Self {
        Self {
            model: Model {
                native_calls: native,
                plan_destruction: native && typed.tracks_destruction(),
                ..Model::default()
            },
            scratch: Scratch::new(typed.definitions.len()),
            order: Vec::new(),
            work: super::super::flow::CheckWork::default(),
            liveness: liveness::Work::default(),
            loans: None,
            capture_regions: None,
            fields: Vec::new(),
            saved: Vec::new(),
            cancellation: None,
            cancellation_layout: None,
            owned_slots: Vec::new(),
            owned_temporaries: HashMap::default(),
        }
    }

    pub(in crate::names::types) fn specialize_future(
        &mut self,
        graph: &Graph,
        typed: &mut TypedCrate,
        instance: &crate::names::types::instances::Instance,
    ) -> Result<TypeId> {
        let Shape::Function {
            result, parameters, ..
        } = typed.types.get(instance.signature)
        else {
            unreachable!()
        };
        let Shape::Opaque(id, _, _, arguments) = typed.types.get(result) else {
            unreachable!()
        };
        let ty = typed.types.intern(
            typed
                .named_future_storage(id, arguments)
                .ok_or(crate::names::Missing("named future storage"))?,
        );
        if typed.generator_body(ty).is_none() {
            let source = if let Some(function) = typed.function_body(instance.def) {
                self.scratch.facts.load_reused(typed, function.facts);
                typed.build_future_cfg(
                    graph,
                    (&mut self.model, &mut self.scratch),
                    function,
                    (instance.signature, Some(instance)),
                    ty,
                )?;
                (function.body, Some(function.facts))
            } else {
                let imported = &typed.imported_bodies[&instance.def];
                imported.frame_control(
                    &mut self.scratch.generator_loop_exits,
                    &mut self.scratch.await_children,
                )?;
                imported.append_resume(typed, &mut self.model, instance)?;
                (imported.source(), None)
            };
            let captures = typed.types.lists.get(parameters).len();
            self.seal(graph, typed, source, ty, captures)?;
        }
        let (_, output) = typed
            .async_function(instance.def)
            .ok_or(crate::names::Missing("async function"))?;
        typed
            .future_outputs
            .get_or_insert_with(Box::default)
            .insert(ty, instance.ty(output));
        typed.reveal_constructed_future(instance.signature, ty);
        Ok(ty)
    }

    pub(in crate::names::types) fn specialize_blocks(
        &mut self,
        graph: &Graph,
        typed: &mut TypedCrate,
        instance: &Instance,
        mut planned: impl FnMut(TypeId),
    ) -> Result<()> {
        if let Some(imported) = typed.imported_bodies.get(&instance.def).cloned() {
            for &frame in imported.authored_frames() {
                let frame = instance.ty(frame);
                let def = typed
                    .frame_owner(frame)
                    .ok_or(crate::names::Missing("frame owner"))?;
                if typed.generator_body(frame).is_none() {
                    let resume = &typed.imported_bodies[&def];
                    resume.frame_control(
                        &mut self.scratch.generator_loop_exits,
                        &mut self.scratch.await_children,
                    )?;
                    resume.append_resume(typed, &mut self.model, instance)?;
                    let Shape::Function { parameters, .. } = typed.types.get(resume.signature())
                    else {
                        unreachable!()
                    };
                    let captures = typed.types.lists.get(parameters).len();
                    let site = resume.source();
                    self.seal(graph, typed, (site, None), frame, captures)?;
                }
                planned(frame);
            }
            return Ok(());
        }
        let facts = typed
            .function_body(instance.def)
            .ok_or(crate::names::Missing("checked function body"))?
            .facts;
        let unit_signature = typed.types.intern(Shape::Function {
            binders: 0,
            parameters: List::EMPTY,
            result: UNIT,
            unsafe_: false,
            abi: Abi::Rust,
            variadic: false,
        });
        self.scratch.facts.load_reused(typed, facts);
        let count = typed
            .resumable_templates
            .as_ref()
            .ok_or(crate::names::Missing("resumable templates"))?[&facts]
            .len();
        for index in 0..count {
            let (site, template) = typed
                .resumable_templates
                .as_ref()
                .ok_or(crate::names::Missing("resumable templates"))?[&facts][index];
            let ty = instance.ty(template);
            if typed.generator_body(ty).is_none() {
                let def = match typed.types.get(ty) {
                    Shape::Future(id, ..) => id.owner,
                    Shape::Generator(def, ..) | Shape::Coroutine(def, _) => def,
                    _ => unreachable!(),
                };
                typed.build_resumable_block(
                    graph,
                    (&mut self.model, &mut self.scratch),
                    (def, site, ty),
                    (unit_signature, Some(instance)),
                )?;
                let captures = typed
                    .resumable_environment(def)
                    .map_or(0, |env| env.fields.len());
                self.seal(graph, typed, (site, Some(facts)), ty, captures)?;
            }
            planned(ty);
        }
        Ok(())
    }

    fn seal(
        &mut self,
        graph: &Graph,
        typed: &mut TypedCrate,
        (site, facts): (Site, Option<u32>),
        ty: TypeId,
        captures: usize,
    ) -> Result<()> {
        let Self {
            model,
            scratch,
            order,
            work,
            liveness,
            loans,
            capture_regions,
            fields,
            saved,
            cancellation,
            cancellation_layout,
            owned_slots,
            owned_temporaries,
        } = self;
        let future = matches!(typed.types.get(ty), Shape::Future(..));
        let kind = match typed.types.get(ty) {
            Shape::Future(..) => FrameKind::Future,
            Shape::Coroutine(..) => FrameKind::Coroutine,
            _ => FrameKind::Generator,
        };
        let loan_work = if let Some(facts) = facts.filter(|_| model.reference_operation.is_some()) {
            let loans = loans.get_or_insert_with(|| GeneratorLoans::new(typed));
            loans.prepare(graph, typed, model, facts)?;
            Some(loans)
        } else {
            None
        };
        let mut checks = Checks::new(graph, typed, None).reuse(std::mem::take(work));
        checks.enable_borrow_checks();
        checks.enable_destructor_checks();
        order.clear();
        let body = &model.bodies[0];
        let capture_projections = async_closure::capture_projection_count(typed, model, body, ty)?;
        checks.body(model, body, order)?;
        if let Some(loans) = loan_work {
            loans
                .verifier
                .body(graph, typed, model, &loans.proof, None)?;
        }
        checks.check_guard_aliases()?;
        let awaits = future.then_some(scratch.await_children.as_slice());
        let SelectedFrameFields {
            state,
            first_pinned,
        } = select_frame_fields(
            (typed, model, body),
            (awaits, captures, future),
            (liveness, saved, fields, owned_temporaries),
        );
        if let Shape::Future(id, regions, _) = typed.types.get(ty)
            && typed.async_function(id.owner).is_none()
            && typed.async_closure_owner(ty).is_none()
            && saved[..first_pinned]
                .iter()
                .zip(fields.iter().copied())
                .take_while(
                    |&(slot, _)| matches!(slot, Storage::Local(local) if local.index() < captures),
                )
                .any(|(_, ty)| {
                    if !typed.types.has_regions(ty) {
                        return false;
                    }
                    let walk = capture_regions.get_or_insert_with(|| Box::new(Walk::loan_use()));
                    let carried = typed.types.region_lists.get(regions);
                    walk.any_free_region(typed, ty, |region| !carried.contains(&region))
                        || walk.exhausted
                })
        {
            return Err(graph.type_diagnostic(
                site,
                "async block capture requires a checked frame lifetime",
            ));
        }
        if fields
            .iter()
            .any(|&ty| typed.types.storage_has_parameters(ty) || !typed.types.sized(ty))
        {
            return Err(
                graph.type_diagnostic(site, "generator frame contains unspecialized storage")
            );
        }
        if !future && fields.iter().any(|&ty| typed.types.has_regions(ty)) {
            return Err(graph.type_diagnostic(
                site,
                "generator frame requires checked loans for references live across yield",
            ));
        }
        let mut drops = Vec::new();
        let mut cleanup = None;
        if future {
            let blocks = model.blocks(body);
            scratch
                .await_children
                .retain(|point| liveness.reachable(point.pending));
            scratch.await_children.sort_unstable_by_key(
                |&AwaitPoint { pending: block, .. }| {
                    (blocks[block.index()].statements.start, block)
                },
            );
            let paths = checks.move_paths();
            cleanup = plan_future_drops(
                graph,
                typed,
                (model, body),
                (saved, fields, captures, owned_temporaries),
                (&scratch.await_children, liveness.pending_owners()),
                (cancellation, cancellation_layout, owned_slots, &mut drops),
                paths,
            )?;
        } else if fields.iter().any(|&ty| typed.types.storage_needs_drop(ty)) {
            return Err(graph.type_diagnostic(
                site,
                "generator frame requires checked destruction for values live across yield",
            ));
        }
        *work = checks.into_work();
        if let Some(count) = cleanup
            .as_ref()
            .map(FrameCleanup::flag_count)
            .filter(|&count| count != 0)
        {
            let u8_ty = Primitive::Integer(IntType::U8).ty();
            fields.push(typed.types.intern(Shape::Array(u8_ty, [count, 0])));
        }
        fields.insert(0, frame_discriminant(state)?);
        let fields_list = typed.types.lists.intern(fields);
        let storage = typed.types.intern(Shape::Tuple(fields_list));
        typed
            .types
            .frame_storage
            .get_or_insert_with(Box::default)
            .insert(ty, storage);
        if !drops.is_empty() {
            typed
                .future_drops
                .get_or_insert_with(Box::default)
                .insert(ty, drops.into_boxed_slice());
        }
        let variants = kind.variants(typed)?;
        let bounds_panic = !graph.source_options.unwind
            && graph.role(Role::PanicBoundsCheck).is_some()
            && model.projections[body.projections.indices()]
                .iter()
                .any(|projection| matches!(projection.kind, ProjectionKind::Index { .. }));
        if let Shape::Future(id, regions, arguments) = typed.types.get(ty)
            && regions != List::EMPTY
            && typed.async_function(id.owner).is_none()
            && typed.async_closure_owner(ty).is_none()
        {
            // Caller reborrows may change the capture regions, but the
            // checked block still provides the same resume body and layout.
            let erased = typed.types.erase_block_arguments(arguments);
            let blocks = typed.types.borrowed_blocks.get_or_insert_with(Box::default);
            blocks.insert((id, arguments), ty);
            blocks.insert((id, erased), ty);
        }
        typed
            .generator_bodies
            .get_or_insert_with(Box::default)
            .insert(
                ty,
                GeneratorBody {
                    source: site,
                    facts: facts.and_then(|facts| NonZeroU32::new(facts + 1)),
                    bounds_panic,
                    frame: GeneratorFrame {
                        storage,
                        saved: saved.as_slice().into(),
                        first_pinned: u32::try_from(first_pinned)?,
                        capture_projections,
                        reloads: liveness.reloads(saved, first_pinned).into(),
                        variants,
                        loop_exits: scratch.generator_loop_exits.as_slice().into(),
                        await_blocks: if future {
                            scratch
                                .await_children
                                .iter()
                                .map(|point| point.pending)
                                .collect()
                        } else {
                            Box::default()
                        },
                        kind,
                        cleanup: cleanup.map(Arc::new),
                    },
                },
            );
        model.clear();
        Ok(())
    }

    fn marker_storage(&mut self, typed: &mut TypedCrate, captures: usize) -> TypeId {
        let Self {
            model,
            scratch,
            liveness,
            fields,
            saved,
            owned_temporaries,
            ..
        } = self;
        let body = &model.bodies[0];
        select_frame_fields(
            (typed, model, body),
            (Some(scratch.await_children.as_slice()), captures, true),
            (liveness, saved, fields, owned_temporaries),
        );
        fields.sort_unstable_by_key(|ty| ty.index());
        fields.dedup();
        let list = typed.types.lists.intern(fields);
        let storage = typed.types.intern(Shape::Tuple(list));
        model.clear();
        storage
    }
}

struct SelectedFrameFields {
    state: usize,
    first_pinned: usize,
}

fn select_frame_fields(
    (typed, model, body): (&TypedCrate, &Model, &Body),
    (awaits, captures, future): (Option<&[AwaitPoint]>, usize, bool),
    (liveness, saved, fields, owned_temporaries): (
        &mut liveness::Work,
        &mut Vec<Storage>,
        &mut Vec<TypeId>,
        &mut HashMap<ValueId, LocalId>,
    ),
) -> SelectedFrameFields {
    fields.clear();
    let state = liveness.frame_fields(typed, model, body, awaits);
    saved.clear();
    saved.extend((0..captures).map(|index| Storage::Local(LocalId::new(index))));
    saved.extend(
        liveness
            .saved()
            .iter()
            .copied()
            .filter(|storage| !matches!(storage, Storage::Local(id) if id.index() < captures)),
    );
    owned_temporaries.clear();
    if future {
        for storage in &mut *saved {
            if let Storage::Local(local) = *storage
                && let binding = &model.locals(body)[local.index()]
                && let LocalRole::Temporary(Some(value)) = binding.role
                && model.storage_needs_drop(&typed.types, binding.ty)
            {
                // The temporary local and its operand use the same
                // address in ordinary lowering. Preserve that alias
                // in the frame and use the local's initialization state.
                owned_temporaries.insert(value, local);
                *storage = Storage::Value(value);
            }
        }
        if !owned_temporaries.is_empty() {
            saved.sort_unstable();
            saved.dedup();
        }
    }
    let materialized = |&storage: &Storage| {
        let ty = storage.ty(model, body);
        ty != UNIT
            && ty != NEVER
            && !matches!(typed.types.get(ty), Shape::Item(..))
            && !matches!(storage, Storage::Local(local) if matches!(
                model.locals(body)[local.index()].role,
                LocalRole::Temporary(Some(_)) | LocalRole::Parameter(future::RESUME_PARAMETER)
            ))
    };
    saved.retain(materialized);
    let first_pinned = saved.len();
    // Cluster the extra backing slots after the ordinary saved values.
    // A row of small referents then shares alignment padding instead of
    // interleaving each referent with its wide pointer.
    saved.extend(liveness.pinned().iter().copied().filter(|storage| {
        !matches!(storage, Storage::Local(id) if id.index() < captures)
            && !matches!(storage, Storage::Value(value) if owned_temporaries.contains_key(value))
            && materialized(storage)
    }));
    fields.extend(saved.iter().map(|&storage| storage.ty(model, body)));
    SelectedFrameFields {
        state,
        first_pinned,
    }
}

fn plan_future_drops(
    graph: &Graph,
    typed: &TypedCrate,
    (model, body): (&Model, &Body),
    (saved, fields, captures, temporaries): (
        &[Storage],
        &[TypeId],
        usize,
        &HashMap<ValueId, LocalId>,
    ),
    (awaits, pending_owners): (&[AwaitPoint], &[Option<LocalId>]),
    (planner, layout, owners, drops): FrameDropWork<'_>,
    paths: &super::super::flow::Paths,
) -> Result<Option<FrameCleanup>> {
    owners.clear();
    for (index, (&slot, &ty)) in saved.iter().zip(fields).enumerate() {
        if !model.storage_needs_drop(&typed.types, ty) {
            continue;
        }
        let local = match slot {
            Storage::Local(local) => local,
            Storage::Value(value) => *temporaries.get(&value).ok_or_else(|| {
                graph.type_diagnostic(
                    body.source,
                    "future cancellation requires checked destruction of a saved temporary",
                )
            })?,
        };
        let field = u32::try_from(index)? + 1;
        owners.push((local, field));
        if local.index() < captures {
            drops.push((0, field));
        }
    }
    owners.sort_unstable_by_key(|&(local, _)| local);
    if awaits.is_empty() || owners.is_empty() {
        return Ok(None);
    }
    // The common await-only case already has exactly one active child
    // selected by each poll. Skip the ownership solve for that case.
    if drops.is_empty()
        && awaits
            .iter()
            .filter(|point| {
                owners
                    .binary_search_by_key(&point.child, |&(local, _)| local)
                    .is_ok()
            })
            .count()
            == owners.len()
    {
        for (index, point) in awaits.iter().enumerate() {
            if let Ok(slot) = owners.binary_search_by_key(&point.child, |&(local, _)| local) {
                drops.push((u32::try_from(index)? + 3, owners[slot].1));
            }
        }
        return Ok(None);
    }
    let fresh = drops.len();
    let planner = planner.get_or_insert_with(Box::default);
    let whole = planner
        .frame_owners(model, body, paths, owners, (awaits, pending_owners), drops)
        .map_err(|message| graph.type_diagnostic(body.source, message))?;
    if whole {
        return Ok(None);
    }
    drops.truncate(fresh);
    let cleanup = planner.frame_parts(
        (graph, typed),
        (model, body, paths),
        owners,
        (awaits, pending_owners),
        fresh,
        layout,
    )?;
    drops.clear();
    Ok(Some(cleanup))
}

impl Storage {
    fn ty(self, model: &Model, body: &Body) -> TypeId {
        match self {
            Self::Local(local) => model.locals(body)[local.index()].ty,
            Self::Value(value) => model.value(body, value).ty,
        }
    }
}

struct GeneratorLoans {
    inputs: ContractInputs,
    functions: HashMap<u32, crate::names::types::Function>,
    initializers: HashMap<u32, crate::names::types::Initializer>,
    slots: HashMap<u32, Option<BorrowSlots>>,
    regions: Walk,
    proof: Proof,
    alignments: Alignments,
    verifier: Verifier,
}

impl GeneratorLoans {
    fn new(typed: &TypedCrate) -> Self {
        Self {
            inputs: ContractInputs::new(typed),
            functions: typed
                .functions
                .iter()
                .chain(&typed.closures)
                .map(|&f| (f.facts, f))
                .collect(),
            initializers: typed
                .initializers
                .iter()
                .map(|&init| (init.facts, init))
                .collect(),
            slots: HashMap::default(),
            regions: Walk::runtime(),
            proof: Proof::default(),
            alignments: Alignments::default(),
            verifier: Verifier::default(),
        }
    }

    fn prepare(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        model: &mut Model,
        facts: u32,
    ) -> Result<()> {
        // The generated CFG owns its storage and borrows. Its types
        // use region variables checked with the enclosing body.
        let body = &model.bodies[0];
        if let Some(function) = self.functions.get(&facts) {
            let slots = self.slots.entry(facts).or_insert_with(|| {
                let regions = self.inputs.function(typed, &mut self.proof, function);
                self.proof.borrow_slots(regions)
            });
            if let Some(slots) = slots {
                let opened = Self::region_window(typed, model, body, &mut self.regions)
                    .is_some_and(|window| slots.open(&mut self.proof, window));
                if !opened {
                    self.inputs.function(typed, &mut self.proof, function);
                }
            } else {
                self.inputs.function(typed, &mut self.proof, function);
            }
        } else if let Some(initializer) = self.initializers.get(&facts) {
            self.inputs.initializer(typed, &mut self.proof, initializer);
        } else {
            unreachable!("generator has no enclosing body");
        }
        typed.place_contracts(graph, model, &mut self.proof, Some(&mut self.alignments))?;
        self.proof.check(graph, body.source)?;
        typed.prove_capabilities(graph, model, &mut self.proof, None)
    }

    fn region_window(
        typed: &TypedCrate,
        model: &Model,
        body: &Body,
        walk: &mut Walk,
    ) -> Option<Range<usize>> {
        walk.clear();
        let mut start = usize::MAX;
        let mut end = 0;
        let mut include = |region| {
            if let Region::Pending(slot) = region {
                let index = slot.get() as usize - 1;
                start = start.min(index);
                end = end.max(index + 1);
            }
        };
        let projections = &model.projections[body.projections.indices()];
        for projection in projections {
            if let ProjectionKind::Dereference { region, .. } = projection.kind {
                include(region);
            }
        }
        let storage = model
            .locals(body)
            .iter()
            .map(|local| local.ty)
            .chain(
                model.values[body.values.indices()]
                    .iter()
                    .map(|value| value.ty),
            )
            .chain(projections.iter().map(|projection| projection.ty));
        for ty in storage.filter(|&ty| typed.types.has_regions(ty)) {
            for &region in &walk.summary(typed, ty).free {
                include(region);
            }
        }
        (!walk.exhausted).then_some(start.min(end)..end)
    }
}

impl Builder<'_> {
    fn bind_resumable_environment(&mut self, def: DefId) -> BuildResult<()> {
        let Some(environment) = self.typed.resumable_environment(def) else {
            return Ok(());
        };
        self.environment = Some(environment);
        for (index, field) in environment.fields.iter().enumerate() {
            let root = environment.path(field).is_empty().then_some(field.root);
            let ty = self.specialize(field.storage);
            let local = self.local(
                self.body.source.node,
                ty,
                root,
                LocalRole::Parameter(output_index(index)?),
            );
            let declaration = self
                .graph
                .def(field.root)
                .site
                .ok_or(Missing("captured binding declaration"))?;
            self.model.locals[self.body.locals.first() + local.index()].mutable = matches!(
                self.graph
                    .modules
                    .file(declaration.file)
                    .arena
                    .node(declaration.node)
                    .kind,
                Syntax::Binding { mutable: true, .. }
            );
            self.bind_capture(self.body.source.node, Place::Local(local), ty, field.owned);
        }
        self.capture_projection_end = self.model.projections.len() - self.body.projections.first();
        Ok(())
    }

    pub(super) fn enter_generator_root(&mut self, source: NodeId, discarded: bool) -> bool {
        if !self.root.generator || source != self.body.source.node {
            return false;
        }
        let Syntax::Block(_, children, tail) = self.syntax(source) else {
            unreachable!()
        };
        self.begin_block(source, children, tail, discarded);
        true
    }

    pub(super) fn form_generator(&mut self, source: NodeId) -> BuildResult<()> {
        let ty = self.ty(source);
        let def = match self.typed.types.get(ty) {
            Shape::Generator(def, ..) | Shape::Coroutine(def, _) => def,
            Shape::Future(id, ..) => id.owner,
            _ => unreachable!(),
        };
        let first = self.scratch.fields.len();
        self.closure_mentions(source)?;
        self.captured_mentions(source)?;
        if let Some(env) = self.typed.resumable_environment(def) {
            for index in 0..env.fields.len() {
                let (value, ty) = self.capture_value(source, env, index)?;
                self.capture_frame_field(ty, value, first)?;
            }
        }
        self.make_aggregate(source, ty, None, first)?;
        self.scratch.fields.truncate(first);
        Ok(())
    }

    fn capture_frame_field(&mut self, ty: TypeId, value: ValueId, first: usize) -> BuildResult<()> {
        if self.typed.types.has_frame_field(ty) {
            let field = output_index(self.scratch.fields.len() - first)? + 1;
            self.scratch.fields.push((field, value));
        }
        Ok(())
    }

    pub(super) fn begin_yield(&mut self, source: NodeId, operand: Option<NodeId>) {
        self.push(Task::Yield(source));
        if let Some(operand) = operand {
            self.push(Task::Eval(operand));
        } else {
            self.unit(source);
        }
    }

    pub(super) fn suspend_yield(&mut self, source: NodeId) -> BuildResult<()> {
        if self.current.is_none() {
            return Ok(());
        }
        let yielded = self.value.ok_or(Missing("lowered expression value"))?;
        let resume = self.block(source);
        self.terminate(source, Terminator::Yield(yielded, resume));
        self.enter(resume);
        if let Some(input) = self.poll_context {
            self.emit(source, Instruction::Live(input));
            self.read(source, self.ty(source), Place::Local(input));
        } else {
            self.unit(source);
        }
        Ok(())
    }
}

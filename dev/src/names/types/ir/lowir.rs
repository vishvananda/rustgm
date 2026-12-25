mod aggregates;
mod argument_facts;
mod assembly;
mod async_closure;
mod async_drop;
mod atomic;
mod bits;
mod callable_abi;
mod caller;
mod calls;
mod compact;
mod data;
mod destruction;
mod float_assembly;
mod immediates;
mod inline_assembly;
mod intrinsic;
mod masked_assembly;
mod memory;
mod memory_assembly;
mod model;
mod native_object;
mod resumable;
mod scalar_assembly;
mod simd;
mod value_layout;
use super::super::instances::{AtomicInstance, Intrinsic, IntrinsicOp};
mod float;
mod object;
mod output;
mod pointers;
mod references;
mod remainder;
mod result_places;
mod scalar;
mod transfers;
mod unsized_place;
mod unwind;
pub(in crate::names::types) use float::owns_float_symbol;
mod text;

use crate::fasthash::{HashMap, HashSet};
use std::collections::VecDeque;
use std::fmt::Write as _;
use std::num::NonZeroU32;

use crate::numeric::{FloatType, IntType};
use crate::source::Missing;
use crate::syntax::BinaryOp;

use super::destruction::RecipeId;
use super::flow::{Orders, Traversal};
use super::{
    BlockId, Body, BodyCrate, BodyKind, Cast, DefId, Instruction, LocalId, LocalRole, Place,
    ProjectionKind, ReadKind, Rvalue, Terminator, TypeId, ValueId,
};
use crate::names::types::store::{Abi, NEVER, Primitive, Shape, Types, UNIT, array_length};
use crate::names::types::{
    ExpansionError, Graph, Result,
    layout::{Layout, Layouts},
};

use aggregates::{Address, Selection};
pub(crate) use model::Program;
use model::{
    Builder, Callee, Convert, End, Memory, Operand, Procedure, SignatureId, Slot, Symbol, Ty,
};
pub(crate) use native_object::ObjectWriter;
pub(crate) use output::UnitWriter;

type ScalarType = (Ty, bool);
type LowerResult<T> = std::result::Result<T, Missing>;

pub(in crate::names::types) struct Prepared {
    order: Orders,
    native: Vec<Option<ScalarType>>,
    layouts: Layouts,
    recipe_numbers: Vec<u32>,
    intrinsic_operands: HashMap<usize, immediates::CheckedOperand>,
}

pub(in crate::names::types) struct NativeTypes(Vec<Option<ScalarType>>);

pub(super) const UNSUPPORTED: &str = "type is outside the PA11 scalar executable profile";

impl NativeTypes {
    pub(in crate::names::types) fn new(types: &super::Types, layouts: &Layouts) -> Self {
        let mut native: Vec<Option<ScalarType>> = Vec::with_capacity(types.shapes.len());
        for (index, &shape) in types.shapes.iter().enumerate() {
            let ty = match shape {
                Shape::Opaque(..) | Shape::Projection(..) => types
                    .revealed(TypeId::new(index))
                    .and_then(|hidden| match types.get(hidden) {
                        Shape::Primitive(kind) => primitive(kind),
                        Shape::Pointer(..) | Shape::Reference(..) | Shape::Function { .. } => {
                            Some((Ty::Ptr, false))
                        }
                        _ => layouts.get(hidden).map(|layout| {
                            (if layout.size == 0 { Ty::Void } else { Ty::Ptr }, false)
                        }),
                    }),
                // A function item is zero-sized even if a parameter of its
                // declared signature has no demanded layout. Calls and
                // reifications check their own instantiated signatures.
                Shape::Never | Shape::Item(..) => Some((Ty::Void, false)),
                Shape::Tuple(_) if TypeId::new(index) == UNIT => Some((Ty::Void, false)),
                Shape::Primitive(Primitive::Str) | Shape::Object(..) => Some((Ty::Ptr, false)),
                Shape::Primitive(kind) => primitive(kind),
                Shape::Slice(_) if !types.has_parameters(TypeId::new(index)) => {
                    Some((Ty::Ptr, false))
                }
                Shape::Pattern(base, _) => native[base.index()],
                Shape::Tuple(_)
                | Shape::Array(..)
                | Shape::Aggregate(..)
                | Shape::Generator(..)
                | Shape::Coroutine(..)
                | Shape::Future(..) => layouts
                    .get(TypeId::new(index))
                    .map(|layout| (if layout.size == 0 { Ty::Void } else { Ty::Ptr }, false))
                    .or_else(|| {
                        layouts
                            .unsized_alignment(TypeId::new(index))
                            .map(|_| (Ty::Ptr, false))
                    }),
                Shape::Pointer(_, pointee) | Shape::Reference(_, _, pointee)
                    if types.thin_pointee(pointee)
                        || layouts.unsized_alignment(pointee).is_some()
                        // Passing a wide pointer only needs the pointer's own
                        // layout. Dereferencing it can separately demand the
                        // layout and alignment of its unsized pointee.
                        || layouts.get(TypeId::new(index)).is_some_and(|layout| layout.size == 16)
                        || matches!(
                            types.get(pointee),
                            Shape::Slice(_) | Shape::Object(..) | Shape::Primitive(Primitive::Str)
                        ) =>
                {
                    Some((Ty::Ptr, false))
                }
                Shape::Function {
                    result,
                    parameters,
                    abi,
                    ..
                } => {
                    // The interner assigns IDs after their constituent types.
                    let foreign = abi.uses_sysv();
                    let supported = |ty: TypeId| {
                        native[ty.index()].is_some()
                            && !(foreign
                                && layouts
                                    .get(ty)
                                    .is_some_and(|layout| layout.vector() && !layout.vector_128()))
                    };
                    let supported = types.sized(result)
                        && supported(result)
                        && types.lists.get(parameters).iter().copied().all(|ty| {
                            supported(ty)
                                && (matches!(abi, Abi::Rust | Abi::RustCall) || types.sized(ty))
                        })
                        && (abi != Abi::RustCall
                            || crate::names::types::linkage::rust_call_inputs(types, parameters)
                                .is_some_and(|(_, arguments)| {
                                    arguments.iter().all(|&ty| types.sized(ty))
                                }));
                    supported.then_some((Ty::Ptr, false))
                }
                Shape::Closure(_, signature, _, env) if native[signature.index()].is_some() => {
                    native[env.index()]
                }
                _ => None,
            };
            native.push(ty);
        }
        Self(native)
    }

    pub(super) fn unsupported(
        &self,
        types: &Types,
        model: &super::Model,
        body: &Body,
        real_order: &[BlockId],
        real_locals: &mut Vec<bool>,
    ) -> Option<super::Site> {
        if body.has(Body::IMAGINARY) {
            record_live_locals(model, body, real_order, real_locals);
        }
        let BodyKind::Function(signature) = body.kind else {
            unreachable!()
        };
        if self.0[signature.index()].is_none() {
            return Some(body.source);
        }
        if let Some(local) = model
            .locals(body)
            .iter()
            .enumerate()
            .find_map(|(index, local)| {
                ((!body.has(Body::IMAGINARY) || real_locals[index])
                    && (self.0[local.ty.index()].is_none()
                        || !types.sized(local.ty)
                            && !matches!(
                                local.role,
                                LocalRole::Parameter(_) | LocalRole::Temporary(Some(_))
                            )))
                .then_some(local)
            })
        {
            return Some(body.source.child(local.source));
        }
        let blocks = model.blocks(body);
        let find = |block: &super::Block| {
            model.statements(block).iter().find_map(|statement| {
                let Instruction::Eval(id) = statement.kind else {
                    return None;
                };
                let value = model.value(body, id);
                (self.0[value.ty.index()].is_none()
                    || !types.sized(value.ty) && !matches!(value.kind, Rvalue::Read(..)))
                .then_some(body.source.child(statement.source))
            })
        };
        if body.has(Body::IMAGINARY) {
            real_order
                .iter()
                .filter_map(|id| find(&blocks[id.index()]).map(|site| (*id, site)))
                .min_by_key(|&(id, _)| id)
                .map(|(_, site)| site)
        } else {
            blocks.iter().find_map(find)
        }
    }
}

pub(in crate::names::types) struct StaticLinkage {
    pub(in crate::names::types) libc: bool,
    pub(in crate::names::types) imports: HashMap<DefId, super::super::constants::ImportedStatic>,
    pub(in crate::names::types) exports: Vec<DefId>,
}

impl BodyCrate {
    pub(in crate::names::types) fn has_caller_locations(&self) -> bool {
        self.caller_layout.is_some()
    }

    pub(in crate::names::types) fn prepare_lowir(
        &mut self,
        graph: &Graph,
        layouts: Layouts,
        order: Orders,
        entries: &[DefId],
        native: NativeTypes,
    ) -> Result<Prepared> {
        self.overflow_checks = graph.source_options.overflow_checks;
        self.model
            .destruction
            .check_emission(&self.recipes)
            .map_err(|message| graph.type_diagnostic(self.model.bodies[0].source, message))?;
        if self.types.has_aggregate_storage() || self.types.has_object_types() {
            self.validate_demands(graph, &native, &order, entries)?;
        }
        let intrinsic_operands = self.check_intrinsic_operands(graph)?;
        self.target_features = None;
        Ok(Prepared {
            intrinsic_operands,
            order,
            native: native.0,
            layouts,
            recipe_numbers: std::mem::take(&mut self.recipe_numbers),
        })
    }

    fn validate_demands(
        &self,
        graph: &Graph,
        native: &NativeTypes,
        orders: &Orders,
        entries: &[DefId],
    ) -> Result<()> {
        let mut unsupported = HashMap::default();
        let model = &self.model;
        let mut real_locals = Vec::new();
        let check_objects = self.types.has_object_types();
        // Executable assembly checked each appended instance as it was kept.
        for (index, body) in model.bodies.iter().enumerate() {
            if self.instance_names.contains_key(&body.def) {
                continue;
            }
            if let Some(site) = native.unsupported(
                &self.types,
                model,
                body,
                orders.get(index),
                &mut real_locals,
            ) {
                unsupported.insert(body.def, site);
            }
        }
        if unsupported.is_empty() && !check_objects {
            return Ok(());
        }
        let index: HashMap<_, _> = self
            .model
            .bodies
            .iter()
            .enumerate()
            .map(|(index, body)| (body.def, (index, body)))
            .collect();
        let mut work = entries.to_vec();
        let mut seen = crate::fasthash::HashSet::default();
        let mut recipe_work = Vec::new();
        let mut recipes = crate::fasthash::HashSet::default();
        let mut traversal = Traversal::default();
        let mut object_order = Vec::new();
        while let Some(def) = work.pop() {
            if !seen.insert(def) {
                continue;
            }
            if let Some(&site) = unsupported.get(&def) {
                return Err(graph.type_diagnostic(site, UNSUPPORTED));
            }
            if let Some(Intrinsic {
                operation:
                    IntrinsicOp::DropGlue(Some(recipe)) | IntrinsicOp::AsyncDropPoll(Some(recipe)),
                ..
            }) = Intrinsic::get(&self.intrinsics, def)
            {
                recipe_work.push(recipe);
                self.drop_dependencies(&mut recipe_work, &mut recipes, &mut work);
            }
            if let Some(Intrinsic {
                operation: IntrinsicOp::AsyncDropPoll(_),
                signature,
            }) = Intrinsic::get(&self.intrinsics, def)
            {
                let frame = self.async_drop_receiver(signature)?;
                if let Some(body) = self.async_drop_body(frame) {
                    work.extend(self.callable_in(def, body.constructor));
                    work.extend(body.resume.map(|(resume, _)| resume));
                }
                if let Some(components) = self
                    .types
                    .async_drop_components
                    .as_ref()
                    .and_then(|plans| plans.get(&frame))
                {
                    work.extend(
                        components
                            .fields
                            .iter()
                            .filter_map(|field| field.resume.map(|(resume, _)| resume)),
                    );
                    recipe_work.extend(components.fields.iter().filter_map(|field| field.sync));
                    self.drop_dependencies(&mut recipe_work, &mut recipes, &mut work);
                }
            }
            let Some(&(body_index, body)) = index.get(&def) else {
                continue;
            };
            if check_objects {
                let mut real = orders.get(body_index);
                if real.is_empty() {
                    object_order.clear();
                    traversal.order(model.blocks(body), &mut object_order, false);
                    real = &object_order;
                }
                if let Some(site) = self.unsupported_object_conversion(body, real)? {
                    return Err(graph.type_diagnostic(
                        site,
                        "object table requires virtual methods or destruction metadata",
                    ));
                }
            }
            for block in model.blocks(body) {
                for statement in model.statements(block) {
                    match statement.kind {
                        Instruction::Destroy(id) => {
                            recipe_work.push(model.destruction.operations[id as usize].recipe);
                        }
                        Instruction::DestroyParts(id) => {
                            let plan = model.destruction.partials[id as usize];
                            recipe_work.extend(
                                model.destruction.steps[plan.start as usize..plan.end as usize]
                                    .iter()
                                    .filter_map(|step| step.recipe()),
                            );
                        }
                        _ => {}
                    }
                }
            }
            self.drop_dependencies(&mut recipe_work, &mut recipes, &mut work);
            for value in &model.values[body.values.indices()] {
                let input = match value.kind {
                    Rvalue::Call { callee, .. } => {
                        self.types.callable_leaf(model.value(body, callee).ty)
                    }
                    Rvalue::Reify(callee)
                    | Rvalue::Cast(
                        Cast::FunctionPointer | Cast::FunctionToPointer | Cast::FunctionToInteger,
                        callee,
                    ) => model.value(body, callee).ty,
                    _ => continue,
                };
                if let Some(target) = self.callable_in(body.def, input) {
                    work.push(target);
                }
            }
        }
        Ok(())
    }

    fn drop_dependencies(
        &self,
        pending: &mut Vec<RecipeId>,
        seen: &mut crate::fasthash::HashSet<RecipeId>,
        methods: &mut Vec<DefId>,
    ) {
        while let Some(id) = pending.pop() {
            if seen.insert(id) {
                let recipe = self.recipes.get(id);
                methods.extend(recipe.method.map(|method| {
                    recipe
                        .method_type
                        .map_or(method, |ty| self.drop_methods[&(method, ty)])
                }));
                self.recipes.children(id, pending);
            }
        }
    }

    pub(in crate::names::types) fn lower_lowir(
        &mut self,
        prepared: Prepared,
        entries: &[DefId],
        (main, startup): (Option<DefId>, Option<super::super::startup::Startup>),
        imports: &HashMap<DefId, TypeId>,
        (statics, exact_aliases): (&StaticLinkage, &HashMap<DefId, DefId>),
        (graph, unwind): (&Graph, bool),
    ) -> Result<Program> {
        use crate::names::types::instances::object::{CallableReceiver, CallableTarget};

        let mut index = HashMap::with_capacity_and_hasher(
            self.model.bodies.len() + imports.len() + self.intrinsics.len(),
            crate::fasthash::Build,
        );
        for (ordinal, body) in self.model.bodies.iter().enumerate() {
            let number = NonZeroU32::new(u32::try_from(ordinal + 1)?);
            index.insert(
                body.def,
                Demand {
                    body: number,
                    queued: false,
                },
            );
        }
        for def in imports
            .keys()
            .copied()
            .chain((0..self.intrinsics.len()).map(Intrinsic::symbol))
        {
            index.insert(def, Demand::default());
        }
        if let Some(objects) = &self.object_instances {
            for id in 0..objects.methods.len() {
                index.insert(
                    crate::names::types::instances::object::VirtualMethod::symbol(id),
                    Demand::default(),
                );
            }
            for id in 0..objects.targets.len() {
                index.insert(CallableTarget::symbol(id), Demand::default());
            }
        }
        let shared_sources = if let Some(aliases) = &self.storage_aliases {
            let mut sources = HashMap::default();
            for (&alias, &original) in aliases.iter() {
                let demand = *index.get(&original).ok_or(Missing("shared LowIR body"))?;
                index.insert(alias, demand);
                sources.insert(original, None);
            }
            Some(Box::new(sources))
        } else {
            None
        };
        if let Some(objects) = &self.object_instances {
            for (target, callable) in objects.targets.iter().enumerate() {
                if matches!(callable.receiver, CallableReceiver::DirectOwned(_)) {
                    let callee = callable.callee.ok_or(Missing("owned callable callee"))?;
                    let body = index
                        .get(&callee)
                        .ok_or(Missing("owned callable demand"))?
                        .body;
                    index
                        .get_mut(&CallableTarget::symbol(target))
                        .ok_or(Missing("callable target"))?
                        .body = body;
                }
            }
        }
        let imported_closures = std::mem::take(&mut self.imported_closures);
        let caller_graph = (unwind || self.has_caller_locations()).then_some(graph);
        let mut lower = Lower {
            source: self,
            imports,
            caller_graph,
            unwind,
            caller_parameter: None,
            owned_capture: None,
            tracked_signatures: None,
            caller_shims: None,
            statics,
            exact_aliases,
            native: &prepared.native,
            layouts: &prepared.layouts,
            intrinsic_operands: &prepared.intrinsic_operands,
            x86_immediates: None,
            index,
            import_signatures: HashMap::default(),
            shared_sources,
            signatures: vec![None; self.types.shapes.len()],
            slice_read: None,
            remainders: [None; 2],
            float_runtime: None,
            abort: None,
            unwind_resume: None,
            memory_runtime: [None; 4],
            drop_signature: None,
            dynamic_drop_signatures: [None; 2],
            demanded_recipes: crate::fasthash::HashSet::default(),
            drop_flags: Vec::new(),
            frame_drop_flags: None,
            demands: VecDeque::new(),
            drop_dependencies: VecDeque::new(),
            building_glue: false,
            slots: Vec::new(),
            local_order: Vec::new(),
            frame_locals: None,
            frame_values: HashMap::default(),
            frame_base: None,
            frame_saved: None,
            generator_result: None,
            guard_values: HashMap::default(),
            values: Vec::new(),
            objects: HashMap::default(),
            result_places: Vec::new(),
            merge_homes: Vec::new(),
            inline_results: None,
            unsized_operands: None,
            vtables: None,
            virtual_shapes: HashMap::default(),
            spills: HashMap::default(),
            spill_roots: Vec::new(),
            reference_uses: Vec::new(),
            reference_slots: None,
            zero_locals: Vec::new(),
            addressed: Vec::new(),
            projections: Vec::new(),
            selections: HashMap::default(),
            projection_work: Vec::new(),
            call_args: Vec::new(),
            parameter_types: Vec::new(),
            c_aggregates: HashMap::default(),
            c_abi_visited: HashSet::default(),
            c_transparent_path: Vec::new(),
            field_values: Vec::new(),
            data: data::DataLowering::default(),
            interior_mutability: None,
            unpin_noalias: HashMap::default(),
            text_indices: crate::arena_index::ArenaIndex::new(),
            text_hash: crate::fasthash::Build,
            visited: Vec::new(),
            real_locals: Vec::new(),
            unwind_layout: unwind::BlockLayout::default(),
            program: Program {
                instance_names: self.instance_names.clone(),
                imported_closures,
                intrinsics: self.intrinsics.clone(),
                recipe_numbers: prepared.recipe_numbers,
                closure_count: self.closure_count,
                ..Program::default()
            },
            lowering: None,
            rejected_demand: None,
        };
        lower.program.linkage.mode = if graph.compact_layout() {
            model::CodegenMode::Hosted
        } else if graph.has_source_sysroot() {
            model::CodegenMode::Standalone
        } else {
            model::CodegenMode::Bootstrap
        };
        match lower.run(&prepared.order, entries, (main, startup)) {
            Ok(()) => {
                if lower.program.hosted()
                    && graph.source_options.bodies.inline_calls
                        == crate::names::InlineCalls::PreferNative
                {
                    lower
                        .program
                        .forward_imported_calls(|template| graph.has_metadata_body(template));
                }
                Ok(lower.program)
            }
            Err(error) => Err(match lower.rejected_demand {
                Some(RejectedDemand::Missing(def)) => {
                    self.missing_demand(graph, def, lower.lowering)
                }
                Some(RejectedDemand::MicrosoftAbi) => graph.project_type_diagnostic(
                    crate::names::FileId::new(0),
                    0,
                    "Microsoft x64 calling convention is unavailable for native emission",
                ),
                None => error,
            }),
        }
    }

    /// A demanded procedure that instance selection never collected. Name it
    /// and the procedure whose lowering demanded it.
    #[cold]
    fn missing_demand(&self, graph: &Graph, def: DefId, demander: Option<DefId>) -> ExpansionError {
        let describe = |text: &mut String, def: DefId| {
            let (definition, instance) = self
                .instance_names
                .get(&def)
                .map_or((def, false), |&(definition, _)| (definition, true));
            if instance {
                text.push_str("an instance of ");
            }
            if definition.index() < graph.definitions.len() {
                text.push('`');
                graph.write_defining_path(text, definition);
                text.push('`');
            } else {
                let _ = write!(text, "synthesized procedure {}", definition.index());
            }
            definition
        };
        let mut text = String::from("missing Rust procedure demand for ");
        let definition = describe(&mut text, def);
        if let Some(demander) = demander {
            text.push_str(", demanded while lowering ");
            describe(&mut text, demander);
        }
        let site = (definition.index() < graph.definitions.len())
            .then(|| graph.def(definition).site)
            .flatten();
        graph.internal_error(site, text)
    }
}

impl Lower<'_> {
    fn run(
        &mut self,
        order: &Orders,
        entries: &[DefId],
        (main, startup): (Option<DefId>, Option<super::super::startup::Startup>),
    ) -> Result<()> {
        let source = self.source;
        for &def in &self.statics.exports {
            self.static_address(def)?;
        }
        for &entry in entries {
            self.demand_rust(entry)?;
        }
        for def in &source.global_assembly {
            let index = self
                .index
                .get(def)
                .and_then(|demand| demand.body)
                .ok_or(Missing("global assembly body"))?
                .get() as usize
                - 1;
            self.standalone_assembly(&source.model.bodies[index])?;
        }
        self.program.global_assembly_count = self.program.inline_assembly.len();
        let mut traversal = Traversal::default();
        let mut order_scratch = Vec::new();
        while let Some(symbol) = self.next_demand()? {
            self.lowering = match symbol {
                Symbol::Rust(def) => Some(def),
                _ => None,
            };
            let procedure = match symbol {
                Symbol::Rust(def) if let Some(target) = self.caller_shim_target(def) => {
                    self.caller_shim(def, target)?
                }
                Symbol::Rust(def) if let Some(body) = self.index[&def].body => {
                    let index = body.get() as usize - 1;
                    let mut blocks_order = order.get(index);
                    if blocks_order.is_empty() {
                        order_scratch.clear();
                        let blocks = source.model.blocks(&source.model.bodies[index]);
                        traversal.order(blocks, &mut order_scratch, false);
                        blocks_order = &order_scratch;
                    }
                    self.procedure_for(def, index, blocks_order)?
                }
                Symbol::Rust(def) if let Some(method) = source.virtual_method(def) => {
                    self.virtual_procedure(def, method)?
                }
                Symbol::Rust(def) if let Some(target) = source.callable_target(def) => {
                    self.callable_target_procedure(def, target)?
                }
                Symbol::Rust(def)
                    if let Some(intrinsic) = Intrinsic::get(&source.intrinsics, def) =>
                {
                    match intrinsic.operation {
                        IntrinsicOp::Pointer(
                            crate::names::source_bindings::SourceIntrinsic::Offset,
                            pointee,
                        ) => self.pointer_add_procedure(symbol, intrinsic.signature, pointee)?,
                        IntrinsicOp::Memory(op) => {
                            self.memory_procedure(symbol, intrinsic.signature, op)?
                        }
                        IntrinsicOp::Volatile(op, element) => {
                            self.volatile_procedure(symbol, intrinsic.signature, op, element)?
                        }
                        IntrinsicOp::Atomic(op) => {
                            self.atomic_procedure(symbol, intrinsic.signature, op)?
                        }
                        IntrinsicOp::DropGlue(recipe) => {
                            self.drop_glue_procedure(symbol, intrinsic.signature, recipe)?
                        }
                        IntrinsicOp::AsyncDropStart(frame) => {
                            self.async_drop_start(symbol, intrinsic.signature, frame)?
                        }
                        IntrinsicOp::AsyncDropPoll(recipe) => {
                            self.async_drop_poll(symbol, intrinsic.signature, recipe)?
                        }
                        IntrinsicOp::Transmute => {
                            self.transmute_procedure(symbol, intrinsic.signature)?
                        }
                        IntrinsicOp::IntegerBits(bits, _) => {
                            self.integer_bits_procedure(symbol, intrinsic.signature, bits)?
                        }
                        IntrinsicOp::Pause => self.pause_procedure(symbol, intrinsic.signature)?,
                        IntrinsicOp::Xgetbv => {
                            self.xgetbv_procedure(symbol, intrinsic.signature)?
                        }
                        IntrinsicOp::X86(operation) => {
                            self.x86_procedure(symbol, intrinsic.signature, operation, [0; 4])?
                        }
                        IntrinsicOp::FloatExtremum(op) => {
                            self.float_extremum_procedure(symbol, intrinsic.signature, op)?
                        }
                        IntrinsicOp::Source(_)
                        | IntrinsicOp::SimdLane(..)
                        | IntrinsicOp::SimdArithmetic(..)
                        | IntrinsicOp::SimdCast(..)
                        | IntrinsicOp::SimdCompare(..)
                        | IntrinsicOp::SimdShuffle { .. }
                        | IntrinsicOp::SimdMemory { .. }
                        | IntrinsicOp::SimdReduction(..)
                        | IntrinsicOp::SimdMask(..)
                        | IntrinsicOp::SimdPointer(..)
                        | IntrinsicOp::SourceAtomic(_)
                        | IntrinsicOp::TypeAssertion(..)
                        | IntrinsicOp::NeedsDrop(_)
                        | IntrinsicOp::Pointer(..)
                        | IntrinsicOp::LayoutQuery(..)
                        | IntrinsicOp::WriteBox(_) => {
                            return Err(Missing("callable intrinsic procedure").into());
                        }
                    }
                }
                Symbol::Rust(def) => {
                    let signature = match self.imports.get(&def).copied() {
                        Some(ty) if self.native[ty.index()].is_some() => {
                            self.call_signature(ty, source.tracks_caller(def))?
                        }
                        _ => self
                            .import_signatures
                            .get(&def)
                            .map(|boundary| boundary.procedure)
                            .ok_or(Missing("imported function signature"))?,
                    };
                    Procedure {
                        symbol,
                        signature,
                        body: None,
                    }
                }
                Symbol::ReadSliceCursor => self.slice_read_procedure()?,
                Symbol::X86Immediate(index) => self.x86_immediate_procedure(index)?,
                Symbol::RemF32 | Symbol::RemF64 => {
                    let ty = if matches!(symbol, Symbol::RemF32) {
                        Ty::F32
                    } else {
                        Ty::F64
                    };
                    Procedure {
                        symbol,
                        signature: self.remainder(ty)?.1,
                        body: Some(remainder::build(ty)),
                    }
                }
                Symbol::Abort => Procedure {
                    symbol,
                    signature: self.abort.ok_or(Missing("abort signature"))?,
                    body: None,
                },
                Symbol::UnwindResume => Procedure {
                    symbol,
                    signature: self.unwind_resume.ok_or(Missing("unwind signature"))?,
                    body: None,
                },
                Symbol::Memory(op) => Procedure {
                    symbol,
                    signature: self.memory_runtime[op as usize]
                        .ok_or(Missing("memory runtime signature"))?,
                    body: None,
                },
                Symbol::FloatRuntime(operation) => Procedure {
                    symbol,
                    signature: self.float_runtime_signature(operation)?,
                    body: None,
                },
                Symbol::Drop(recipe) => {
                    self.building_glue = true;
                    let procedure = self.drop_procedure(recipe)?;
                    self.building_glue = false;
                    procedure
                }
                Symbol::Entry => return Err(Missing("non-entry procedure demand").into()),
            };
            self.program.push_procedure(procedure);
        }
        if let Some(main) = main {
            self.entry(main, startup)?;
        }
        self.finish_vtables()?;
        for (owner, borrowed) in self.program.owned_closure_names.values_mut() {
            *borrowed = self.index[owner].queued;
        }
        self.program.caller_shim_count = self
            .caller_shims
            .as_ref()
            .map_or(0, |shims| shims.targets.len());
        Ok(())
    }
}

fn record_live_locals(
    model: &super::Model,
    body: &Body,
    order: &[BlockId],
    locals: &mut Vec<bool>,
) {
    locals.clear();
    locals.resize(model.locals(body).len(), false);
    for &id in order {
        for statement in model.statements(&model.blocks(body)[id.index()]) {
            if let Instruction::Live(local) = statement.kind {
                locals[local.index()] = true;
            }
        }
    }
}

fn record_local_order(model: &super::Model, body: &Body, locals: &mut Vec<LocalId>) {
    locals.clear();
    // Statement storage preserves construction order through cleanup
    // selection. Basic block IDs and execution order can differ from it.
    let ranges = model.blocks(body).iter().map(|block| &block.statements);
    let (start, end) = ranges
        .filter(|range| !range.is_empty())
        .fold((u32::MAX, 0), |(start, end), range| {
            (start.min(range.start), end.max(range.end))
        });
    for statement in &model.statements[start.min(end) as usize..end as usize] {
        if let Instruction::Live(local) = statement.kind {
            locals.push(local);
        }
    }
}

fn integer(int: IntType) -> ScalarType {
    use IntType::{I8, I16, I32, I64, I128, Isize, U8, U16, U32, U64, U128, Usize};
    let ty = match int {
        I8 => Ty::I8,
        U8 => Ty::U8,
        I16 => Ty::I16,
        U16 => Ty::U16,
        I32 => Ty::I32,
        U32 => Ty::U32,
        I64 | U64 | Isize | Usize => Ty::I64,
        I128 | U128 => Ty::I128,
    };
    (ty, int.is_signed())
}

fn primitive(kind: Primitive) -> Option<ScalarType> {
    Some(match kind {
        Primitive::Bool => (Ty::I1, false),
        Primitive::Char => (Ty::U32, false),
        Primitive::Integer(int) => integer(int),
        Primitive::Float(kind) => (Ty::float(kind), true),
        Primitive::Str => return None,
    })
}

#[derive(Clone, Copy, Default)]
struct Demand {
    body: Option<NonZeroU32>,
    queued: bool,
}

enum RejectedDemand {
    Missing(DefId),
    MicrosoftAbi,
}

#[derive(Clone, Copy)]
struct ImportBoundary {
    procedure: SignatureId,
    untracked: Option<SignatureId>,
}

struct Lower<'a> {
    source: &'a BodyCrate,
    imports: &'a HashMap<DefId, TypeId>,
    caller_graph: Option<&'a Graph>,
    unwind: bool,
    caller_parameter: Option<Operand>,
    owned_capture: Option<TypeId>,
    tracked_signatures: Option<Box<HashMap<TypeId, SignatureId>>>,
    caller_shims: Option<Box<caller::Shims>>,
    statics: &'a StaticLinkage,
    exact_aliases: &'a HashMap<DefId, DefId>,
    native: &'a [Option<ScalarType>],
    layouts: &'a Layouts,
    intrinsic_operands: &'a HashMap<usize, immediates::CheckedOperand>,
    x86_immediates: Option<Box<inline_assembly::X86Immediates>>,
    index: HashMap<DefId, Demand>,
    import_signatures: HashMap<DefId, ImportBoundary>,
    shared_sources: Option<Box<HashMap<DefId, Option<usize>>>>,
    signatures: Vec<Option<SignatureId>>,
    slice_read: Option<(SignatureId, Layout)>,
    remainders: [Option<SignatureId>; 2],
    float_runtime: Option<Box<HashMap<float::Runtime, SignatureId>>>,
    abort: Option<SignatureId>,
    unwind_resume: Option<SignatureId>,
    memory_runtime: [Option<SignatureId>; 4],
    drop_signature: Option<SignatureId>,
    dynamic_drop_signatures: [Option<SignatureId>; 2],
    demanded_recipes: crate::fasthash::HashSet<super::destruction::RecipeId>,
    drop_flags: Vec<Slot>,
    frame_drop_flags: Option<(Address, u32)>,
    demands: VecDeque<Symbol>,
    drop_dependencies: VecDeque<Symbol>,
    building_glue: bool,
    slots: Vec<Option<Slot>>,
    local_order: Vec<LocalId>,
    frame_locals: Option<Box<[Option<Address>]>>,
    frame_values: HashMap<ValueId, Address>,
    frame_base: Option<(TypeId, Address)>,
    frame_saved: Option<&'a super::build::resumable::GeneratorFrame>,
    generator_result: Option<TypeId>,
    unwind_layout: unwind::BlockLayout,
    guard_values: HashMap<super::LocalId, Slot>,
    values: Vec<Option<Operand>>,
    objects: HashMap<ValueId, Slot>,
    result_places: Vec<result_places::Destination>,
    merge_homes: Vec<(LocalId, LocalId)>,
    inline_results: Option<Box<inline_assembly::Results>>,
    unsized_operands: Option<Box<unsized_place::Operands>>,
    vtables: Option<Box<object::Vtables>>,
    virtual_shapes: HashMap<crate::names::types::store::List, u32>,
    spills: HashMap<ValueId, Option<Slot>>,
    spill_roots: Vec<Option<Place>>,
    reference_uses: Vec<u8>,
    reference_slots: Option<Box<HashMap<ValueId, (BlockId, Slot)>>>,
    zero_locals: Vec<bool>,
    addressed: Vec<references::Demand>,
    projections: Vec<Option<Address>>,
    selections: HashMap<super::ProjectionId, Selection>,
    projection_work: Vec<super::ProjectionId>,
    call_args: Vec<Operand>,
    parameter_types: Vec<Ty>,
    c_aggregates: HashMap<TypeId, callable_abi::AggregateAbi>,
    c_abi_visited: HashSet<(TypeId, u8)>,
    c_transparent_path: Vec<TypeId>,
    field_values: Vec<Option<ValueId>>,
    data: data::DataLowering,
    interior_mutability: Option<Box<super::super::aggregates::InteriorMutability>>,
    unpin_noalias: HashMap<TypeId, bool>,
    text_indices: crate::arena_index::ArenaIndex<u32>,
    text_hash: crate::fasthash::Build,
    visited: Vec<bool>,
    real_locals: Vec<bool>,
    program: Program,
    /// The Rust procedure being lowered, for a missing-demand report.
    lowering: Option<DefId>,
    /// A demanded procedure or signature we could not lower.
    rejected_demand: Option<RejectedDemand>,
}

impl Lower<'_> {
    fn next_demand(&mut self) -> Result<Option<Symbol>> {
        if let Some(symbol) = self.demands.pop_front() {
            return Ok(Some(symbol));
        }
        // Data and table dependencies are demanded outside any procedure.
        self.lowering = None;
        self.finish_data()?;
        if let Some(symbol) = self
            .demands
            .pop_front()
            .or_else(|| self.drop_dependencies.pop_front())
        {
            return Ok(Some(symbol));
        }
        self.demand_table_dependencies()?;
        Ok(self.demands.pop_front())
    }

    fn procedure_for(&mut self, def: DefId, index: usize, order: &[BlockId]) -> Result<Procedure> {
        use crate::names::types::instances::object::CallableReceiver;

        let source = &self.source.model.bodies[index];
        let original = source.def;
        if let Some(target) = self.source.callable_target(def)
            && let CallableReceiver::DirectOwned(environment) = target.receiver
        {
            self.program
                .owned_closure_names
                .insert(def, (original, false));
            self.owned_capture = Some(environment);
            let mut procedure = self.procedure(index, order, Some(target.signature))?;
            self.owned_capture = None;
            procedure.symbol = Symbol::Rust(def);
            return Ok(procedure);
        }
        if self
            .source
            .naked_assembly
            .as_deref()
            .is_some_and(|bodies| bodies.contains_key(&original))
        {
            let BodyKind::Function(signature) = source.kind else {
                return Err(Missing("naked function signature").into());
            };
            let assembly = self.standalone_assembly(source)?;
            self.program
                .naked_assembly
                .get_or_insert_with(Box::default)
                .insert(def, assembly);
            return Ok(Procedure {
                symbol: Symbol::Rust(def),
                signature: self.signature(signature)?,
                body: None,
            });
        }
        if let Some(shared) = &mut self.shared_sources
            && let Some(first) = shared.get_mut(&original)
        {
            if let Some(&first) = first.as_ref() {
                self.program
                    .shared_bodies
                    .get_or_insert_with(Box::default)
                    .insert(def, first);
                return Ok(Procedure {
                    symbol: Symbol::Rust(def),
                    signature: self.program.procedures[first].signature,
                    body: None,
                });
            }
            *first = Some(self.program.procedures.len());
        }
        let mut procedure = self.procedure(index, order, None)?;
        procedure.symbol = Symbol::Rust(def);
        Ok(procedure)
    }

    fn demand(&mut self, symbol: Symbol) {
        if self.building_glue {
            self.drop_dependencies.push_back(symbol);
        } else {
            self.demands.push_back(symbol);
        }
    }

    fn publish_import_boundary(
        &mut self,
        def: DefId,
        procedure: SignatureId,
        untracked: Option<SignatureId>,
    ) -> LowerResult<()> {
        match self.import_signatures.entry(def) {
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(ImportBoundary {
                    procedure,
                    untracked,
                });
            }
            std::collections::hash_map::Entry::Occupied(mut entry) => {
                let existing = entry.get_mut();
                if !self
                    .program
                    .same_signature_abi(existing.procedure, procedure)
                {
                    return Err(Missing("incompatible imported function ABI boundary"));
                }
                if let Some(untracked) = untracked {
                    if let Some(prior) = existing.untracked
                        && !self.program.same_signature_abi(prior, untracked)
                    {
                        return Err(Missing("incompatible imported caller shim ABI boundary"));
                    }
                    existing.untracked = Some(untracked);
                }
            }
        }
        Ok(())
    }

    pub(super) fn record_import_signature(
        &mut self,
        def: DefId,
        procedure: SignatureId,
        untracked: Option<SignatureId>,
    ) -> LowerResult<()> {
        if self
            .imports
            .get(&def)
            .is_some_and(|&ty| self.native[ty.index()].is_none())
        {
            self.publish_import_boundary(def, procedure, untracked)?;
        }
        Ok(())
    }

    pub(super) fn record_import_untracked_signature(
        &mut self,
        def: DefId,
        untracked: SignatureId,
    ) -> LowerResult<()> {
        if self
            .imports
            .get(&def)
            .is_some_and(|&ty| self.native[ty.index()].is_none())
        {
            if self.source.tracks_caller(def) {
                let procedure = self.append_caller_parameter(untracked)?;
                self.publish_import_boundary(def, procedure, Some(untracked))?;
            } else {
                self.publish_import_boundary(def, untracked, None)?;
            }
        }
        Ok(())
    }

    fn reify_callable(
        &mut self,
        body: &Body,
        input: ValueId,
        ty: TypeId,
        build: &mut Builder,
    ) -> Result<Operand> {
        if let Some(def) = self.source.callable_in(body.def, ty) {
            let raw = self.demand_rust(self.address_owner(def))?;
            self.record_import_callable_type(raw, ty)?;
            let target = self.addressable_callable(def)?;
            Ok(build.addr(target))
        } else {
            self.operand(input)
        }
    }

    fn record_import_callable_type(&mut self, def: DefId, item: TypeId) -> LowerResult<()> {
        if self
            .imports
            .get(&def)
            .is_some_and(|&ty| self.native[ty.index()].is_none())
            && let Shape::Item(_, sig, ..) = self.source.types.get(item)
            && self.native[sig.index()].is_some()
        {
            let tracked = self.source.tracks_caller(def);
            let untracked = self.signature(sig)?;
            let procedure = if tracked {
                self.call_signature(sig, true)?
            } else {
                untracked
            };
            self.publish_import_boundary(def, procedure, tracked.then_some(untracked))?;
        }
        Ok(())
    }

    fn demand_rust(&mut self, def: DefId) -> LowerResult<DefId> {
        let def = self.exact_aliases.get(&def).copied().unwrap_or(def);
        let Some(demand) = self.index.get_mut(&def) else {
            self.rejected_demand = Some(RejectedDemand::Missing(def));
            return Err(Missing("Rust procedure demand"));
        };
        if !demand.queued {
            demand.queued = true;
            if let Some(intrinsic) = Intrinsic::get(&self.source.intrinsics, def) {
                let ordinal = self.program.intrinsic_ordinals.len()
                    + usize::from(self.program.slice_read_ordinal.is_some());
                self.program.intrinsic_ordinals.insert(def, ordinal);
                if matches!(intrinsic.operation, IntrinsicOp::Atomic(_)) {
                    self.demand_abort()?;
                }
            }
            self.demand(Symbol::Rust(def));
        }
        Ok(def)
    }

    fn demand_abort(&mut self) -> LowerResult<SignatureId> {
        if let Some(id) = self.abort {
            return Ok(id);
        }
        let id = self.program.signature([], Ty::Void, true)?;
        self.abort = Some(id);
        self.demand(Symbol::Abort);
        Ok(id)
    }

    fn remainder(&mut self, ty: Ty) -> LowerResult<(Symbol, SignatureId)> {
        let (symbol, index) = match ty {
            Ty::F32 => (Symbol::RemF32, 0),
            Ty::F64 => (Symbol::RemF64, 1),
            _ => unreachable!(),
        };
        let id = if let Some(id) = self.remainders[index] {
            id
        } else {
            let id = self.program.signature([ty, ty], ty, false)?;
            self.remainders[index] = Some(id);
            self.demand(symbol);
            id
        };
        Ok((symbol, id))
    }

    fn ty(&self, ty: TypeId) -> ScalarType {
        // validate_demands has already rejected reachable unsupported types.
        let Some(scalar) = self.native[ty.index()] else {
            unreachable!("unvalidated native type {ty:?}");
        };
        scalar
    }

    fn signature(&mut self, ty: TypeId) -> LowerResult<SignatureId> {
        if let Some(id) = self.signatures[ty.index()] {
            return Ok(id);
        }
        let Shape::Function {
            parameters,
            result,
            abi,
            variadic,
            ..
        } = self.source.types.get(ty)
        else {
            unreachable!()
        };
        // The metadata type is valid, but Microsoft x64 calls require
        // different registers and stack space, including calls to imports.
        if abi.uses_win64() {
            self.rejected_demand = Some(RejectedDemand::MicrosoftAbi);
            return Err(Missing("Microsoft x64 calling convention"));
        }
        if abi.uses_sysv() {
            let id = self.c_signature(self.source.types.lists.get(parameters), result)?;
            self.program.signatures[id.index()].variadic = variadic;
            self.signatures[ty.index()] = Some(id);
            return Ok(id);
        }
        let (prefix, tuple) = if abi == Abi::RustCall {
            crate::names::types::linkage::rust_call_inputs(&self.source.types, parameters)
                .ok_or(Missing("Rust call inputs"))?
        } else {
            (self.source.types.lists.get(parameters), &[][..])
        };
        let parameters = prefix.iter().chain(tuple);
        let unsized_parameters = !self.source.types.function_io_sized(ty);
        let id = if unsized_parameters
            || self.program.hosted()
            || self.source.types.has_aggregate_storage()
            || self.indirect(result)
            || parameters.clone().any(|&ty| self.indirect(ty))
        {
            let has_result = self.indirect(result);
            let mut scratch = std::mem::take(&mut self.parameter_types);
            let start = crate::source::output_index(self.program.parameters.len())?;
            let rust_abi = self.program.hosted() && matches!(abi, Abi::Rust | Abi::RustCall);
            scratch.extend(has_result.then_some(Ty::Ptr));
            for &param in parameters {
                if unsized_parameters && !self.source.types.sized(param) {
                    scratch.extend([Ty::Ptr, self.unsized_metadata_type(param)]);
                } else {
                    let param_ty = self.abi_type(param);
                    if param_ty != Ty::Void {
                        if rust_abi && param_ty == Ty::Ptr {
                            let index = start
                                .checked_add(crate::source::output_index(scratch.len())?)
                                .ok_or(Missing("signature parameter index"))?;
                            self.rust_pointer_facts(param, index);
                        }
                        scratch.push(param_ty);
                    }
                }
            }
            let result_ty = if has_result {
                Ty::Void
            } else {
                self.abi_type(result)
            };
            let id = self
                .program
                .signature(scratch.drain(..), result_ty, result == NEVER)?;
            self.parameter_types = scratch;
            // Ordinary Rust aggregate calls allocate a fresh output slot
            // and pass its address before the explicit arguments.
            if rust_abi {
                if has_result {
                    let bytes = self
                        .object_layout(result)
                        .ok_or(Missing("indirect result layout"))?
                        .size;
                    self.program.signatures[id.index()].result_storage =
                        model::ResultStorage::Indirect(bytes);
                } else if result != NEVER
                    && result_ty == Ty::Ptr
                    && self.layouts.nonnull_pointer(&self.source.types, result)
                {
                    self.program.signatures[id.index()].result_storage =
                        model::ResultStorage::NonNull;
                }
            }
            id
        } else {
            let params = parameters
                .map(|param| {
                    self.native[param.index()]
                        .map(|(ty, _)| ty)
                        .ok_or(Missing("native parameter type"))
                })
                .filter(|ty| !matches!(ty, Ok(Ty::Void)));
            let result_ty = self.native[result.index()]
                .ok_or(Missing("native result type"))?
                .0;
            self.program
                .try_signature(params, result_ty, result == NEVER)?
        };
        self.signatures[ty.index()] = Some(id);
        Ok(id)
    }

    fn prepare_procedure_storage(&mut self, body: &Body, order: &[BlockId]) -> Result<()> {
        self.values.clear();
        self.values.resize(body.values.indices().len(), None);
        self.slots.clear();
        self.guard_values.clear();
        self.objects.clear();
        self.result_places.clear();
        self.merge_homes.clear();
        if let Some(results) = &mut self.inline_results {
            results.clear();
        }
        if let Some(operands) = &mut self.unsized_operands {
            operands.clear();
        }
        self.prepare_spills(body);
        self.record_drop_backing(body, order);
        self.projections.clear();
        self.projections
            .resize(body.projections.indices().len(), None);
        self.demand_projections(body, order)?;
        self.prepare_selections(body)?;
        Ok(())
    }

    fn procedure(
        &mut self,
        index: usize,
        order: &[BlockId],
        adjusted_signature: Option<TypeId>,
    ) -> Result<Procedure> {
        let model = &self.source.model;
        let body = &model.bodies[index];
        let BodyKind::Function(signature) = body.kind else {
            return Err(Missing("procedure signature").into());
        };
        let signature = adjusted_signature.unwrap_or(signature);
        let frame = model
            .generator_frames
            .as_ref()
            .and_then(|frames| frames.get(&body.def));
        self.generator_result = if frame.is_some() {
            let Shape::Function { result, .. } = self.source.types.get(signature) else {
                return Err(Missing("generator signature").into());
            };
            Some(result)
        } else {
            None
        };
        let tracked = self.source.tracks_caller(body.def);
        let source_signature = signature;
        let signature = self.call_signature(signature, tracked)?;
        self.caller_parameter = if tracked {
            let parameters = &self.program.signatures[signature.index()].params;
            let caller = parameters
                .len()
                .checked_sub(1)
                .ok_or(Missing("caller location parameter"))?;
            Some(Operand::parameter(u32::try_from(caller)?))
        } else {
            None
        };
        let abi_result = self.program.signatures[signature.index()].result;
        let foreign_wide = self.program.signatures[signature.index()].foreign_wide_float;
        let wide_result = foreign_wide
            .then(|| {
                self.c_aggregate(body.result)
                    .scalar()
                    .unwrap_or_else(|| self.abi_type(body.result))
            })
            .filter(|ty| ty.wide_float());
        let blocks = model.blocks(body);

        self.prepare_procedure_storage(body, order)?;
        let mut build = Builder::new(blocks.len());
        // Bootstrap programs retain their specified copy and index forms.
        build.mode = self.program.linkage.mode;
        build.body.hints = body.hints;
        build.wrapping = !self.source.checks_overflow(body.def);
        self.frame_saved = frame;
        let mut generator = frame
            .map(|frame| resumable::GeneratorDispatch::new(self, &mut build, body, order, frame))
            .transpose()?;
        let result = self.object_layout(body.result);
        let first_parameter = u32::from(self.generator_result.map_or_else(
            || abi_result == Ty::Void && result.is_some(),
            |result| self.indirect(result),
        ));
        let signature = if body.has(Body::CAPTURE_RECEIVER) && self.program.hosted() {
            self.capture_signature(source_signature, signature, first_parameter)?
        } else {
            signature
        };
        self.bind_procedure_locals(
            &mut build,
            body,
            order,
            (source_signature, foreign_wide, first_parameter),
            frame,
        )?;
        let frame_flags = frame
            .and_then(|frame| frame.cleanup.as_deref())
            .map_or(0, super::destruction::FrameCleanup::flag_count);
        self.prepare_drop_flags(body, &mut build, frame_flags);

        if let Some(generator) = &mut generator {
            generator.start(
                self,
                &mut build,
                body,
                frame.ok_or(Missing("generator frame"))?,
            )?;
        }
        let order = generator
            .as_ref()
            .map_or(order, |generator| generator.order.as_slice());
        let direct_unwind = self.unwind && self.program.hosted() && frame.is_none();
        let mut exceptions = unwind::Exceptions::collect(model, blocks, order, direct_unwind);
        let mut unwind_layout = std::mem::take(&mut self.unwind_layout);
        if self.unwind {
            exceptions.layout(blocks, &mut unwind_layout);
        }
        let order = if unwind_layout.order.is_empty() {
            order
        } else {
            &unwind_layout.order
        };
        let mut abort_exit = (!self.unwind).then(|| exceptions.abort_exit()).flatten();
        for &id in order {
            build.current = id;
            let block = &blocks[id.index()];
            if !self.unwind && matches!(block.terminator, Terminator::TerminateUnwind) {
                continue;
            }
            if let Some(generator) = &generator {
                generator.enter(
                    self,
                    &mut build,
                    body,
                    frame.ok_or(Missing("generator frame"))?,
                )?;
            }
            let cleanup = exceptions.begin_drops(model, block, id, &mut build);
            let statements = model.statements(block);
            for (position, statement) in statements.iter().enumerate() {
                match statement.kind {
                    Instruction::Eval(id) => {
                        let protected = match block.terminator {
                            Terminator::Invoke(value, _, cleanup) if value == id => {
                                exceptions.begin_invoke(&mut build, cleanup)?
                            }
                            _ => false,
                        };
                        let mut value = self.value(body, statement.source, id, &mut build)?;
                        if protected {
                            build.end_unwind_region();
                        }
                        if let Some(operand) = value
                            && self.reference_snapshot(body, id)?
                        {
                            let backing = build.slot(Ty::Ptr);
                            build.store(Ty::Ptr, operand, backing);
                            value = Some(build.load(Ty::Ptr, backing));
                            self.retain_reference_slot(id, build.current, backing);
                        }
                        self.values[id.index()] = value;
                        if generator.is_some() {
                            resumable::GeneratorDispatch::save(self, &mut build, body, id);
                        }
                        if let Some(operand) = value
                            && let Some(slot) = self.spills.get_mut(&id)
                        {
                            let ty = self.native[model.value(body, id).ty.index()]
                                .ok_or(Missing("native operand type"))?
                                .0;
                            let backing = build.slot(ty);
                            build.store(ty, operand, backing);
                            *slot = Some(backing);
                        }
                    }
                    Instruction::Store(place, value) => {
                        if let Place::Local(local) = place
                            && matches!(
                                model.locals(body)[local.index()].role,
                                LocalRole::Temporary(_)
                            )
                        {
                            continue;
                        }
                        let ty = model.value(body, value).ty;
                        if let Place::Local(local) = place
                            && let Some(operand) = self.values[value.index()]
                            && let Some(slot) = self.slots[local.index()]
                        {
                            build.store(self.ty(ty).0, operand, slot);
                        } else if self.ty(ty).0 != Ty::Void {
                            let target = self
                                .address(body, place, &mut build)?
                                .ok_or(Missing("assignment address"))?;
                            if let Place::Projection(projection) = place
                                && let ProjectionKind::Field {
                                    selection: super::AggregateOp::Field(field),
                                    ..
                                } = model.projection(body, projection).kind
                                && let Some(operand) = self.values[value.index()]
                            {
                                self.require_nonzero(&mut build, field, operand);
                            }
                            self.store_value(&mut build, ty, value, target);
                        }
                    }
                    Instruction::Project(id) => {
                        let protected = match block.terminator {
                            Terminator::CheckBounds(projection, _, cleanup) if projection == id => {
                                exceptions.begin_invoke(&mut build, cleanup)?
                            }
                            _ => false,
                        };
                        self.checked_projection(body, statement.source, id, &mut build)?;
                        if protected {
                            build.end_unwind_region();
                        }
                    }
                    Instruction::Destroy(index) => self.destroy(body, index, &mut build)?,
                    Instruction::DestroyParts(index) => {
                        self.destroy_parts(body, index, &mut build)?;
                    }
                    Instruction::DropFlag(index, initialized) => {
                        if !initialized
                            && Self::flag_overwritten(&statements[position + 1..], index)
                        {
                            continue;
                        }
                        let value = build.int(u128::from(initialized));
                        let flag = self.drop_flag(&mut build, index);
                        build.store_memory(Ty::U8, value, flag);
                    }
                    Instruction::EndTemporary(_) => {
                        return Err(Missing("selected cleanup candidate").into());
                    }
                    Instruction::Probe(place) => {
                        self.address(body, place, &mut build)?;
                    }
                    Instruction::ProbeValue(place) => {
                        // A test of a zero-sized value needs no address.
                        // A later borrow still computes one for the place.
                        if self.native[self.place_type(body, place)?.index()]
                            .is_none_or(|(ty, _)| ty != Ty::Void)
                        {
                            self.address(body, place, &mut build)?;
                        }
                    }
                    Instruction::BindView(local, place) => {
                        self.bind_view(body, local, place, &mut build)?;
                    }
                    Instruction::Select(_)
                    | Instruction::GuardStart(_)
                    | Instruction::GuardEnd(_)
                    | Instruction::GuardUse(_)
                    | Instruction::Validate(_)
                    | Instruction::CaptureInput(_)
                    | Instruction::Mention(_)
                    | Instruction::TransferTemporary(_)
                    | Instruction::EndBorrowedTemporary(_)
                    | Instruction::RequireDestruction(_)
                    | Instruction::Live(_)
                    | Instruction::Dead(_)
                    | Instruction::EndStorage { .. } => {}
                }
            }
            let end = match block.terminator {
                Terminator::Return(value) if let Some(generator) = &generator => generator
                    .complete(
                        self,
                        &mut build,
                        frame.ok_or(Missing("generator frame"))?,
                        value,
                    )?,
                Terminator::Return(value)
                    if matches!(
                        self.result_places.get(value.index()),
                        Some(result_places::Destination::Packed(_))
                    ) =>
                {
                    End::Return(Some(self.operand(value)?))
                }
                Terminator::Return(value) => {
                    if let Some(ty) = wide_result {
                        let value = if let Some(&slot) = self.objects.get(&value) {
                            build.load(ty, slot)
                        } else {
                            self.operand(value)?
                        };
                        End::Return(Some(build.pack_float(ty, value)))
                    } else if let Some(layout) = result {
                        let slot = self.objects[&value];
                        if abi_result == Ty::Object {
                            End::Return(Some(build.exact_object(slot, layout.size, layout.align())))
                        } else if abi_result != Ty::Void {
                            End::Return(Some(self.abi_load_slot(
                                &mut build,
                                body.result,
                                abi_result,
                                slot,
                            )))
                        } else {
                            build.copy_object(
                                layout.size,
                                layout.align(),
                                Memory::Slot(slot),
                                Memory::Pointer(Operand::parameter(0)),
                            );
                            End::Return(None)
                        }
                    } else {
                        End::Return(self.values[value.index()])
                    }
                }
                Terminator::Jump(next) | Terminator::FalseEdge(next, _) => End::Jump(next),
                Terminator::Invoke(_, normal, _) | Terminator::CheckBounds(_, normal, _) => {
                    End::Jump(normal)
                }
                Terminator::DropScope(normal, cleanup) => {
                    exceptions.end_drop_scope(self, &mut build, normal, cleanup)?
                }
                Terminator::Branch(cond, yes, no) => End::Branch(self.operand(cond)?, yes, no),
                Terminator::TerminateUnwind => {
                    self.terminate_unwind(&mut build, false)?;
                    End::Unreachable
                }
                Terminator::Abort => End::Jump(build.panic_block()),
                Terminator::Resume => {
                    exceptions.resume(self, &mut build)?;
                    End::Unreachable
                }
                Terminator::Yield(item, _) => generator
                    .as_ref()
                    .ok_or(Missing("yielding generator"))?
                    .yield_item(
                        self,
                        &mut build,
                        (id, item),
                        frame.ok_or(Missing("generator frame"))?,
                    )?,
                Terminator::Unreachable => End::Unreachable,
            };
            if let Some(landing) = cleanup {
                exceptions.end_cleanup(landing, end, self, &mut build)?;
            } else {
                build.end(end);
            }
            if matches!(block.terminator, Terminator::Invoke(..))
                && let Some(exit) = abort_exit.take()
            {
                build.current = exit;
                self.terminate_unwind(&mut build, false)?;
                build.end(End::Unreachable);
            }
        }
        exceptions.finish(self, &mut build)?;
        if let Some(generator) = generator {
            generator.finish(self, &mut build, frame.ok_or(Missing("generator frame"))?)?;
        } else {
            self.finish_function_blocks(&mut build, order, blocks.len())?;
        }
        self.frame_locals = None;
        self.frame_values.clear();
        self.frame_base = None;
        self.frame_saved = None;
        self.generator_result = None;
        if frame.is_none() && !unwind_layout.numbers.is_empty() {
            build.number_source_blocks(&unwind_layout.numbers);
        }
        self.unwind_layout = unwind_layout;
        Ok(Procedure {
            symbol: Symbol::Rust(body.def),
            signature,
            body: Some(build.finish_procedure(
                self.program.linkage.mode != model::CodegenMode::Bootstrap && frame.is_none(),
            )),
        })
    }

    fn bind_procedure_locals(
        &mut self,
        build: &mut Builder,
        body: &Body,
        order: &[BlockId],
        (signature, foreign_wide, mut param): (TypeId, bool, u32),
        frame: Option<&super::build::resumable::GeneratorFrame>,
    ) -> LowerResult<()> {
        let model = &self.source.model;
        let expanded_parameter = self.expanded_rust_call_parameter(signature);
        let unsized_parameters = !self.source.types.function_io_sized(signature);
        let c_abi = matches!(
            self.source.types.get(signature),
            Shape::Function { abi, .. } if abi.uses_sysv()
        );
        let rust_storage = self.program.hosted()
            && frame.is_none()
            && matches!(
                self.source.types.get(signature),
                Shape::Function {
                    abi: Abi::Rust | Abi::RustCall,
                    ..
                }
            );
        let returned = if rust_storage && param == 1 {
            self.returned_binding(body)
        } else {
            if rust_storage
                && !body.deferred_locals
                && let Some(layout) = self.object_layout(body.result)
                && layout.size < 16
                && !layout.size.is_power_of_two()
                && let Some(tag) = self.abi_tag(body.result)
                && layout.size < u64::from(tag.width() / 8)
            {
                self.plan_results(body, result_places::Destination::Packed(tag));
            }
            None
        };
        let mut saved_locals = Vec::new();
        if let Some(frame) = frame {
            param += u32::from(frame.kind.pinned());
            saved_locals.resize(model.locals(body).len(), false);
            for &storage in &frame.saved {
                if let super::build::resumable::Storage::Local(local) = storage {
                    saved_locals[local.index()] = true;
                }
            }
        }
        if body.has(Body::IMAGINARY) {
            record_live_locals(model, body, order, &mut self.real_locals);
        }
        let locals = model.locals(body);
        self.slots.resize(locals.len(), None);
        if rust_storage && !body.deferred_locals {
            self.reserve_joins(body, returned, build);
        }
        let mut local_order = std::mem::take(&mut self.local_order);
        let (deferred, ordinary) = if body.deferred_locals {
            record_local_order(model, body, &mut local_order);
            (local_order.as_slice(), 0)
        } else {
            (&[][..], locals.len())
        };
        for index in deferred.iter().map(|id| id.index()).chain(0..ordinary) {
            // Joins can already occupy their binding's slot. A new
            // live range can reuse the same slot. Coroutine resumes
            // reload one ABI input even when several blocks mark it live.
            if saved_locals.get(index).copied().unwrap_or(false) || self.slots[index].is_some() {
                continue;
            }
            let local = &locals[index];
            let capture = self
                .owned_capture
                .filter(|_| matches!(local.role, LocalRole::Parameter(0)));
            let local_ty = capture.unwrap_or(local.ty);
            if body.has(Body::IMAGINARY) && !self.real_locals[index] {
                continue;
            }
            if matches!(local.role, LocalRole::Temporary(_)) {
                continue;
            }
            if unsized_parameters
                && matches!(local.role, LocalRole::Parameter(_))
                && !self.source.types.sized(local_ty)
            {
                self.bind_unsized_parameter(super::LocalId::new(index), param);
                param += 2;
                continue;
            }
            let ty = self.ty(local_ty).0;
            if let LocalRole::Parameter(number) = local.role
                && rust_storage
                && expanded_parameter != Some(number as usize)
                && !(number == 0 && body.has(Body::CAPTURE_RECEIVER) && capture.is_none())
                && self.indirect(local_ty)
            {
                // An indirect Rust value is a private snapshot supplied
                // by the caller. This is the parameter's storage, including
                // for mutations, borrows and destruction on either exit.
                self.slots[index] = Some(Slot::at(Operand::parameter(param)));
                param += 1;
                continue;
            }
            let slot = if returned.is_some_and(|id| id.index() == index) {
                Some(Slot::at(Operand::parameter(0)))
            } else if ty == Ty::Void {
                (self.zero_locals.get(index).copied().unwrap_or(false) || capture.is_some()).then(
                    || {
                        let align = self.slot_alignment(local_ty);
                        build.object(u64::from(align), align)
                    },
                )
            } else if let LocalRole::GuardView(id) = local.role {
                Some(self.guard_slot(body, id, build))
            } else {
                let layout = self.object_layout(local_ty);
                let slot = if let Some(layout) = layout {
                    build.object(layout.size, layout.align())
                } else {
                    build.slot(ty)
                };
                if let LocalRole::Parameter(index) = local.role {
                    if expanded_parameter == Some(index as usize) {
                        self.store_rust_call_tuple(build, slot, local_ty, param)?;
                    } else {
                        let tag = if c_abi && layout.is_some() {
                            self.c_aggregate(local_ty).scalar()
                        } else {
                            None
                        };
                        let tag = tag.or_else(|| {
                            if c_abi || (index == 0 && body.has(Body::CAPTURE_RECEIVER)) {
                                self.declared_tag(local_ty)
                            } else {
                                self.abi_tag(local_ty)
                            }
                        });
                        let storage = tag.unwrap_or(ty);
                        if foreign_wide && storage.wide_float() {
                            let value = build.unpack_float(storage, Operand::parameter(param));
                            build.store(storage, value, slot);
                        } else {
                            self.store_parameter(build, slot, local_ty, layout, param, tag);
                        }
                        param += 1;
                    }
                }
                Some(slot)
            };
            self.slots[index] = slot;
        }
        self.local_order = local_order;
        Ok(())
    }

    fn finish_function_blocks(
        &mut self,
        build: &mut Builder,
        order: &[BlockId],
        count: usize,
    ) -> LowerResult<()> {
        if order.len() != count {
            self.visited.clear();
            self.visited.resize(count, false);
            for &id in order {
                self.visited[id.index()] = true;
            }
            for (index, &visited) in self.visited.iter().enumerate() {
                if !visited {
                    build.current = BlockId::new(index);
                    build.end(End::Unreachable);
                }
            }
        }
        self.finish_panic_block(build)?;
        Ok(())
    }

    fn finish_panic_block(&mut self, build: &mut Builder) -> LowerResult<()> {
        if let Some(panic) = build.panic {
            let signature = self.demand_abort()?;
            build.current = panic;
            build.call(Callee::Direct(Symbol::Abort), signature, Ty::Void, []);
            build.end(End::Unreachable);
        }
        Ok(())
    }

    fn operand(&self, id: ValueId) -> Result<Operand> {
        self.values
            .get(id.index())
            .copied()
            .flatten()
            .ok_or_else(|| Missing("scalar LowIR operand").into())
    }

    fn value(
        &mut self,
        body: &Body,
        source: super::NodeId,
        id: ValueId,
        build: &mut Builder,
    ) -> Result<Option<Operand>> {
        let model = &self.source.model;
        let value = model.value(body, id);
        let ty = self.ty(value.ty);
        let value_type = |id| model.value(body, id).ty;
        let typed_operand = |input: ValueId| -> Result<_> {
            Ok((self.operand(input)?, self.ty(value_type(input)).0))
        };
        let kind = match value.kind {
            Rvalue::Read(Place::Local(local), access)
                if self.slots[local.index()].is_none()
                    && let LocalRole::Temporary(Some(input)) =
                        model.locals(body)[local.index()].role =>
            {
                Rvalue::Read(Place::Temporary(input), access)
            }
            kind => kind,
        };
        let lowered = match kind {
            Rvalue::Unit | Rvalue::AssemblySymbol(_) => return Ok(None),
            Rvalue::StreamingStore(op, address, input) => {
                let input_ty = model.value(body, input).ty;
                self.streaming_store(op, address, (input, input_ty), build)?;
                return Ok(None);
            }
            Rvalue::StreamingLoad(op, address) => {
                self.streaming_load(op, address, (id, value.ty), build)?;
                return Ok(None);
            }
            Rvalue::ScalarAssembly(op, inputs) => {
                let [first, second] = inputs;
                let inputs = [
                    first.map(typed_operand).transpose()?,
                    second.map(typed_operand).transpose()?,
                ];
                if matches!(op, crate::assembly::ScalarAssembly::RegisterBarrier { .. }) {
                    self.register_barrier((id, value.ty), inputs, build)?;
                    return Ok(None);
                }
                return Ok(self.scalar_assembly(op, inputs, build)?);
            }
            Rvalue::CpuId(leaf, subleaf) => {
                let inputs = [typed_operand(leaf)?, typed_operand(subleaf)?];
                self.cpuid((id, value.ty), inputs, build)?;
                return Ok(None);
            }
            Rvalue::DivideWide(inputs) => {
                let [high, low, denominator] = inputs;
                let inputs = [
                    typed_operand(high)?,
                    typed_operand(low)?,
                    typed_operand(denominator)?,
                ];
                self.divide_wide((id, value.ty), inputs, build)?;
                return Ok(None);
            }
            Rvalue::FloatAssembly(op, inputs) => {
                let [first, second, third] = inputs;
                let read = |input: Option<ValueId>| input.map(|id| self.operand(id)).transpose();
                let inputs = [read(first)?, read(second)?, read(third)?];
                self.float_assembly(op, inputs, build)?
            }
            Rvalue::MemoryAssembly(op, first) => {
                let contexts =
                    &model.arguments[first as usize..first as usize + op.operands().len()];
                let mut inputs = [None; 5];
                for (slot, &input) in inputs.iter_mut().zip(contexts) {
                    *slot = Some(typed_operand(input)?);
                }
                self.memory_assembly(op, (id, value.ty), inputs.into_iter().flatten(), build)?;
                return Ok(None);
            }
            Rvalue::InlineAssembly(template, first) => {
                self.inline_assembly(body, (id, value.ty), (template, first), build)?;
                return Ok(None);
            }
            Rvalue::InlineOutput(packet, index) => {
                return Ok(self.inline_output((id, value.ty), (packet, index), build)?);
            }
            Rvalue::MaskedAssembly(op, inputs) => {
                self.masked_assembly(op, (id, value.ty), (inputs, body), build)?;
                return Ok(None);
            }
            Rvalue::ConstParameter(_) => return Err(Missing("concrete constant argument").into()),
            Rvalue::AggregateArgument(argument) => {
                return Ok(self.aggregate_argument(argument, value.ty, id, build)?);
            }
            Rvalue::InlineConstant(site) => {
                return Ok(self.inline_constant(body.def, site, id, build)?);
            }
            Rvalue::ImportedInline(inline) => {
                return Ok(self.imported_inline_constant(body.def, inline, id, build)?);
            }
            Rvalue::LayoutOffset(owner, start, count) => {
                let steps = &model.offset_steps()[start as usize..(start + count) as usize];
                let offset = self
                    .layouts
                    .offset_path(&self.source.types, &self.source.aggregates, owner, steps)
                    .ok_or(Missing("offset path"))?;
                build.int(offset.into())
            }
            Rvalue::Immediate(bits) => build.int(bits.into()),
            Rvalue::TextTest(place, text) => self.test_text(body, place, text, build)?,
            Rvalue::TextLiteral(text) => return Ok(self.text_literal(id, value.ty, text, build)?),
            Rvalue::Length(place) => match self.source.types.get(self.place_type(body, place)?) {
                Shape::Array(_, length) => build.int(array_length(length).into()),
                _ => self
                    .address(body, place, build)?
                    .and_then(|address| address.metadata)
                    .ok_or(Missing("wide pointer metadata"))?,
            },
            Rvalue::SliceTest(place, minimum, exact) => {
                let length = self
                    .address(body, place, build)?
                    .and_then(|address| address.metadata)
                    .ok_or(Missing("wide pointer metadata"))?;
                let limit = build.int(minimum.into());
                let cmp = if exact {
                    model::Cmp::Eq
                } else {
                    model::Cmp::UGe
                };
                build.cmp(cmp, Ty::I64, length, limit)
            }
            Rvalue::RangeTest(place, range) => self.test_range(body, place, range, build)?,
            Rvalue::Function(def) => {
                debug_assert!(
                    matches!(self.source.types.get(value.ty), Shape::Item(target, ..) if target == def)
                );
                return Ok(None);
            }
            Rvalue::Scalar(index) => {
                let bits = u128::from_le_bytes(self.source.scalars[index as usize].bits);
                build.scalar_literal(ty.0, bits)
            }
            Rvalue::ImportedScalar(index) => {
                let bits = u128::from_le_bytes(self.source.imported_scalars[index as usize]);
                build.scalar_literal(ty.0, bits)
            }
            Rvalue::Read(place, ReadKind::SliceCursor) => {
                self.read_slice_cursor(body, place, id, value.ty, build)?;
                return Ok(None);
            }
            Rvalue::Read(place, _) if !self.source.types.sized(value.ty) => {
                self.move_unsized(body, id, place, build)?;
                return Ok(None);
            }
            Rvalue::Read(Place::Temporary(input), _) if self.object_layout(value.ty).is_none() => {
                if ty.0 != Ty::Void
                    && let Some(address) = self.pinned_value(input, build)
                {
                    return Ok(Some(build.load_memory(ty.0, address.memory)));
                }
                if body.has(Body::DESTRUCTION)
                    && let Some(Some(slot)) = self.spills.get(&input)
                {
                    return Ok(Some(build.load(ty.0, *slot)));
                }
                return Ok(self.values[input.index()]);
            }
            Rvalue::Read(Place::Local(local), _)
                if !matches!(
                    model.locals(body)[local.index()].role,
                    LocalRole::GuardView(_)
                ) && ty.0 != Ty::Void
                    && self.object_layout(value.ty).is_none() =>
            {
                if let Some(address) = self.frame_local(local, build) {
                    build.load_memory(ty.0, address.memory)
                } else {
                    let Some(slot) = self.slots[local.index()] else {
                        return Ok(None);
                    };
                    build.load(ty.0, slot)
                }
            }
            Rvalue::Read(place, _) => {
                if ty.0 == Ty::Void {
                    return Ok(None);
                }
                let source = self
                    .address(body, place, build)?
                    .ok_or(Missing("read address"))?;
                if let Some(layout) = self.object_layout(value.ty) {
                    // A sole-use load of a short object can form the
                    // return register directly. Read exactly the source
                    // bytes here, before cleanup can change the place.
                    if let Some(&result_places::Destination::Packed(tag)) =
                        self.result_places.get(id.index())
                    {
                        return Ok(Some(self.abi_load_memory(
                            build,
                            value.ty,
                            tag,
                            source.memory,
                            source.align,
                        )));
                    }
                    if self.forward_read(body, id, place, layout, source) {
                        return Ok(None);
                    }
                    let target = self.object_slot(body, id, layout, build);
                    build.copy_object(
                        layout.size,
                        layout.align().min(source.align),
                        source.memory,
                        Memory::Slot(target),
                    );
                    return Ok(None);
                }
                build.load_memory(ty.0, source.memory)
            }
            Rvalue::Borrow(place, _) => return Ok(self.borrow(body, place, value.ty, id, build)?),
            Rvalue::Aggregate(index) => {
                self.aggregate_value(body, id, index, build)?;
                return Ok(None);
            }
            Rvalue::Variant(variant) => {
                if let Some(layout) = self.object_layout(value.ty) {
                    let slot = build.object(layout.size, layout.align());
                    self.objects.insert(id, slot);
                    self.store_tag(build, slot, value.ty, layout, variant);
                }
                return Ok(None);
            }
            Rvalue::Repeat(input) => {
                self.repeat(body, id, input, build)?;
                return Ok(None);
            }
            Rvalue::Constant(def) => return Ok(self.constant_value(def, id, build)?),
            Rvalue::AssociatedConstant(_, site) => {
                use super::super::declarations::traits::constants::ConstantOperand;
                return Ok(self.associated_value(
                    body.def,
                    ConstantOperand::Local(site),
                    id,
                    build,
                )?);
            }
            Rvalue::ImportedAssociatedConstant(operand) => {
                use super::super::declarations::traits::constants::ConstantOperand;
                return Ok(self.associated_value(
                    body.def,
                    ConstantOperand::Imported(operand),
                    id,
                    build,
                )?);
            }
            Rvalue::VariantTest(place, variant) => {
                self.test_variant(body, place, variant, build)?
            }
            Rvalue::Constrain(input) => {
                if let Some(&slot) = self.objects.get(&input) {
                    self.objects.insert(id, slot);
                }
                return Ok(self.values[input.index()]);
            }
            Rvalue::Reify(input) | Rvalue::Cast(Cast::FunctionPointer, input) => {
                self.reify_callable(body, input, value_type(input), build)?
            }
            Rvalue::Unary(op, input, literal) => {
                if ty.0.wide_float() {
                    let sign = build.int(1 << (ty.0.width() - 1));
                    build.binary(model::Binary::Xor, ty.0, self.operand(input)?, sign)
                } else {
                    let input = self.operand(input)?;
                    if self.unwind
                        && op == crate::syntax::UnaryOp::Negate
                        && !literal
                        && !ty.0.is_float()
                    {
                        build.scalar_panics[0] = self.runtime_panic(
                            crate::names::source_bindings::Role::PanicNegOverflow,
                            Some((body, source, Some(id))),
                            build,
                        )?;
                    }
                    let value = build.scalar_unary(op, ty.0, input, literal);
                    build.scalar_panics[0] = None;
                    value
                }
            }
            Rvalue::Binary(op, left, right) => {
                let left_ty = self.ty(value_type(left));
                if self.wide_pointer(value_type(left)) {
                    return Ok(Some(self.compare_wide_pointers(op, left, right, build)));
                }
                if left_ty.0 == Ty::Void {
                    // Both unit operands have already evaluated, including any
                    // calls or stores that computed them.
                    let result = matches!(op, BinaryOp::Eq | BinaryOp::Le | BinaryOp::Ge);
                    return Ok(Some(build.int(u128::from(result))));
                }
                if left_ty.0.wide_float() || op == BinaryOp::Rem && left_ty.0.is_float() {
                    let (a, b) = (self.operand(left)?, self.operand(right)?);
                    return Ok(Some(self.float_binary(op, left_ty.0, a, b, build)?));
                }
                let right_ty = self.ty(value_type(right)).0;
                let (left, right) = (self.operand(left)?, self.operand(right)?);
                if self.unwind && !left_ty.0.is_float() {
                    build.scalar_panics =
                        self.scalar_panic_targets((body, source, id), op, build)?;
                }
                let value = build.scalar_binary(op, left_ty, right_ty, left, right);
                build.scalar_panics = [None; 2];
                value
            }
            Rvalue::Cast(Cast::EnumToInteger, input) => {
                self.enum_cast(build, ty, value_type(input), input)?
            }
            Rvalue::Cast(Cast::RawPointer | Cast::ReferenceUnsize, input) => {
                return Ok(self.cast_raw_pointer(value_type(input), value.ty, input, id, build)?);
            }
            Rvalue::Cast(kind @ (Cast::FunctionToInteger | Cast::FunctionToPointer), input) => {
                let pointer = self.reify_callable(body, input, value_type(input), build)?;
                if matches!(kind, Cast::FunctionToInteger) {
                    build.scalar_cast(Cast::PointerToInteger, ty, (Ty::Ptr, false), pointer)
                } else {
                    pointer
                }
            }
            Rvalue::Cast(kind, input) => {
                let from = self.ty(value_type(input));
                let value = self.operand(input)?;
                if from.0.wide_float() || ty.0.wide_float() {
                    self.float_cast(kind, from, ty, value, build)?
                } else {
                    build.scalar_cast(kind, ty, from, value)
                }
            }
            Rvalue::Call {
                signature,
                callee,
                args,
                ..
            } => {
                return self.lower_call(
                    body,
                    (id, source, value.ty),
                    (signature, callee, args),
                    build,
                );
            }
        };
        Ok(Some(lowered))
    }

    fn entry(
        &mut self,
        main: DefId,
        startup: Option<super::super::startup::Startup>,
    ) -> LowerResult<()> {
        let mut build = Builder::new(1);
        self.initialize_fixups(&mut build)?;
        let signature = if let Some(startup) = startup {
            let start = self.signature(startup.signature)?;
            let main = build.addr(main);
            let argc = build.convert(Convert::SExt, Ty::I64, Ty::I32, Operand::parameter(0));
            let arguments = Operand::parameter(1);
            // The std start ABI uses zero for the platform's default policy.
            let default_sigpipe = build.int(0);
            let status = build
                .call(
                    Callee::Direct(Symbol::Rust(startup.symbol)),
                    start,
                    Ty::I64,
                    [main, argc, arguments, default_sigpipe],
                )
                .ok_or(Missing("startup status"))?;
            let status = build.convert(Convert::Trunc, Ty::I32, Ty::I64, status);
            build.end(End::Return(Some(status)));
            self.program.signature([Ty::I32, Ty::Ptr], Ty::I32, false)?
        } else {
            let main_signature = self.program.procedures[0].signature;
            build.call(
                Callee::Direct(Symbol::Rust(main)),
                main_signature,
                Ty::Void,
                [],
            );
            if self.program.signatures[main_signature.index()].never {
                build.end(End::Unreachable);
            } else {
                let status = build.int(0);
                build.end(End::Return(Some(status)));
            }
            self.program.signature([], Ty::I64, false)?
        };
        self.program.push_procedure(Procedure {
            symbol: Symbol::Entry,
            signature,
            body: Some(build.body),
        });
        Ok(())
    }
}

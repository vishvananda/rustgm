use crate::names::types::ir::BuildResult;
use crate::source::{Missing, output_index};
mod call;
use crate::names::types::body::closure::AdjustmentPath;
mod adjustment;
mod asm_statements;
mod assignment;
mod clone;
mod comparison;
mod conditions;
mod demand;
mod environment;
mod executable;
mod guards;
mod iteration;
mod operators;
mod regions;
pub(in crate::names::types) use regions::CaptureWork;
pub(super) mod resumable;
mod retry;
mod selected;
mod super_let;
mod temporaries;
mod unwind;
mod wildcard;

pub(in crate::names::types) use demand::{CleanupDemand, PreparedInstances};

use crate::fasthash::{HashMap, HashSet};

use crate::syntax::{ASSIGNMENT, Arena, Children, Syntax};

use super::super::patterns::{Edges, PatternId};
use super::super::store::{NEVER, Shape, UNIT};
use super::super::{Adjustment, Graph, Operation, ReborrowKind, Result, TypedCrate};
use super::facts::Facts;
use super::{
    AggregateOp, AggregateValue, ArenaRange, AwaitPoint, BinaryOp, Block, BlockId, Body, BodyCrate,
    BodyKind, BorrowKind, CallOperands, CapturedCfg, Cast, DefId, DereferenceUse, Guard, GuardBody,
    GuardView, InitializerKind, Instruction, Local, LocalId, LocalRole, Model, NodeId, NonZeroU32,
    Place, Projection, ProjectionId, ProjectionKind, PromotedTemporary, Range, ReadKind,
    RegionFact, Rvalue, ScalarAssembly, Site, SliceProjection, Statement, StreamingMove,
    TemporaryEnd, Terminator, TypeId, Types, UnaryOp, Value, ValueId, destruction,
};
use crate::names::Kind;

#[derive(Clone, Copy)]
struct Target {
    exit: BlockId,
    header: Option<BlockId>,
    merge: Option<LocalId>,
    scope: usize,
    discarded: bool,
}

#[derive(Clone, Copy)]
struct Join {
    source: NodeId,
    block: BlockId,
    merge: Option<LocalId>,
    discarded: bool,
    scope: usize,
}

#[derive(Clone, Copy)]
enum Arm {
    Expr(NodeId),
    Forward(ValueId),
    Empty,
}

#[derive(Clone, Copy)]
struct MatchArms {
    join: Join,
    place: Option<Place>,
    arms: Edges,
    next: u32,
    composite_edges: bool,
    guard_tests: Edges,
}

#[derive(Clone, Copy)]
enum PlaceExpression {
    Definition(DefId),
    Dereference(NodeId, NodeId),
    Aggregate(NodeId),
}

struct CallArgs {
    source: NodeId,
    children: Children,
    operator_rhs: Option<NodeId>,
    index_result: bool,
    borrowed_rhs: bool,
    next: usize,
    callee: Option<ValueId>,
    base: usize,
    signature: TypeId,
    adapted_receiver: bool,
}

enum Task {
    Await(NodeId),
    Eval(NodeId),
    EvalDiscarded(NodeId),
    EvalPlace(NodeId),
    PromotePlace(NodeId),
    Mention(NodeId),
    AsPlace(NodeId, bool),
    Dereference(NodeId, TypeId, bool),
    Field(NodeId, TypeId, bool),
    IndexBase(
        NodeId,
        NodeId,
        TypeId,
        bool,
        std::ops::Range<u32>,
        Option<TypeId>,
    ),
    Index(NodeId, Place, TypeId, bool, usize),
    RangeIndex(NodeId, ValueId, TypeId, TypeId, bool),
    Repeat(NodeId),
    RangeStart(NodeId, NodeId),
    RangeEnd(NodeId, u32),
    MatchStart(NodeId, bool),
    MatchNext(u32, BlockId, Option<guards::Fallback>),
    MatchGuard(NodeId, [BlockId; 2], Option<usize>),
    GuardSuccess(guards::Success),
    GuardFailure(NodeId, BlockId, BlockId, Option<(u32, usize)>),
    Chain {
        entry: Option<BlockId>,
        source: NodeId,
        target: conditions::ConditionTarget,
    },
    ChainValue(NodeId, conditions::ConditionTarget, usize),
    ChainPattern(NodeId, PatternId, conditions::ConditionTarget),
    LetElse(NodeId, PatternId, NodeId, usize),
    LetElseResume(NodeId, BlockId, usize),

    AggregateFields {
        source: NodeId,
        children: Children,
        next: u32,
        saved: Option<u32>,
        first: u32,
        rest: Option<NodeId>,
    },
    AggregateFinish(NodeId, u32, bool),
    AssignBase(NodeId, NodeId),
    AssignProject(NodeId, ValueId, Option<LocalId>),
    CompoundPlace(NodeId, NodeId),
    OperatorReceiver(NodeId, TypeId),
    ComparisonOperand(NodeId, TypeId),
    IndexCallReceiver(NodeId, NodeId, TypeId, std::ops::Range<u32>),
    IndexCallResult(NodeId, TypeId, bool),
    CompoundCall(NodeId, ValueId),
    Borrow(NodeId, BorrowKind),
    Readdress(NodeId),
    CallOperand(NodeId, NodeId, Option<TypeId>, u32),
    AdjustPlace(NodeId, NonZeroU32),
    Adjust(NodeId, NonZeroU32),
    Unit(NodeId),
    Statements {
        source: NodeId,
        children: Children,
        next: usize,
        tail: Option<NodeId>,
        scope: Option<usize>,
        discarded: bool,
    },
    EndScope(NodeId, usize),
    EndBlockExpression(NodeId, usize),
    EndSuperScope(NodeId, usize, usize, Option<usize>),
    RestoreSuperScope(Option<usize>),
    EndLegacyTail(NodeId, usize, usize, usize, Option<LocalId>),
    RestoreLegacyTailScope(LocalId),
    EndCallTemporaries(usize, bool),
    EndShortDrops(NodeId, usize),
    Bind(NodeId, NodeId),
    SelectedBind(NodeId, PatternId, bool),
    Unary(NodeId),
    PairLeft(NodeId, NodeId),
    PairRight(NodeId, ValueId),
    StreamingLoad(NodeId, StreamingMove),
    UnaryScalarAssembly(NodeId, ScalarAssembly),
    AssemblyOutputs(NodeId, Children),
    InlineAssemblyWrites(NodeId, Children, ValueId, u8),
    AssemblyOperand(NodeId, [Option<ValueId>; 3], u8),
    MemoryAssemblyOperand(NodeId, [Option<ValueId>; 5], u8),
    InlineAssemblyOperands(NodeId, usize, usize),
    Assign(NodeId),
    Cast(NodeId),
    MethodReceiver {
        source: NodeId,
        receiver: NodeId,
        children: Children,
        callee: ValueId,
    },
    CallArgs(CallArgs),
    If {
        join: Join,
        blocks: [BlockId; 2],
        then: NodeId,
        otherwise: Option<NodeId>,
    },
    LegacyIfLet(Join, [BlockId; 2], PatternId, [Arm; 2]),
    Predicate {
        entry: Option<BlockId>,
        source: NodeId,
        blocks: [BlockId; 2],
    },
    BranchValue(NodeId, [BlockId; 2], usize),
    Logical {
        join: Join,
        blocks: [BlockId; 2],
        right: NodeId,
        op: BinaryOp,
    },
    Arm {
        block: BlockId,
        arm: Arm,
        join: Join,
    },
    FinishArm(Join),
    FinishJoin(Join),
    LoopCondition(NodeId, NodeId, BlockId, Target, bool),
    ForInit(NodeId, NodeId, usize, bool),
    LoopBack(NodeId, Target),
    EndTarget(NodeId, Target),
    Break(NodeId, Target),
    Return(NodeId),
    Yield(NodeId),
}

#[derive(Default)]
struct Scratch {
    template_copies: Option<Box<HashMap<DefId, HashSet<TypeId>>>>,
    tasks: Vec<Task>,
    incoming: Vec<bool>,
    generator_loop_exits: Vec<(BlockId, BlockId)>,
    await_children: Vec<AwaitPoint>,
    storage: Vec<LocalId>,
    arguments: Vec<ValueId>,
    fields: Vec<(u32, ValueId)>,
    supplied_fields: Vec<bool>,
    matches: Vec<MatchArms>,
    locals: Vec<Option<LocalId>>,
    targets: HashMap<NodeId, Target>,
    facts: Facts,
    choices: HashMap<PatternId, selected::Choice>,
    variant_choices: HashSet<u32>,
    proof_choices: bool,
    composite_match_decision: bool,
    capture_locals: HashMap<DefId, LocalId>,
    capture_places: Vec<(Place, TypeId)>,
    capture_variant_addresses: Vec<ProjectionId>,
    captured_binding: bool,
    guard_tests: Vec<(PatternId, Option<Place>)>,
    guard_choices: Vec<PatternId>,
    guard_borrows: HashMap<u32, (DefId, LocalId)>,
    next_guard_choice: u32,
    saved_choices: Vec<(PatternId, selected::Choice)>,
    saved_storage: Vec<LocalId>,
    implicit_mutable: HashSet<ValueId>,
    call_temporaries: Vec<ValueId>,
    argument_fields: Vec<ValueId>,
    index_projections: Vec<Statement>,
    index_reads: Vec<NodeId>,
    extended_temporaries: HashMap<NodeId, Option<LocalId>>,
    extended_values: HashSet<ValueId>,
    extension_work: Vec<temporaries::ExtensionTask>,
    extension_candidates: Vec<NodeId>,
    short_drops: Vec<(usize, LocalId)>,
    tail_storage: Vec<LocalId>,
    legacy_temporaries: Vec<(LocalId, LocalId)>,
    storage_end_events: Vec<(usize, Option<LocalId>)>,
    super_bindings: HashMap<DefId, LocalId>,
    super_cleanup: super_let::Cleanup,
    super_work: Vec<(NodeId, bool)>,
    super_pattern_work: Vec<NodeId>,
    guard_storage_ends: Vec<Instruction>,
    pending_transfers: HashMap<ValueId, LocalId>,
    unwind_scopes: HashMap<LocalId, BlockId>,
    let_else_scope: Option<(NodeId, usize)>,
}

#[derive(Default)]
struct StoragePlan {
    explicit_transfers: bool,
    unwind_exit: bool,
    split: bool,
}

#[derive(Default)]
struct RootContext {
    expand_inline: bool,
    generator: bool,
}

struct Builder<'a> {
    graph: &'a Graph,
    typed: &'a TypedCrate,
    instance: Option<&'a super::super::instances::Instance>,
    model: &'a mut Model,
    scratch: &'a mut Scratch,
    arena: &'a Arena,
    body: Body,
    guard_body: GuardBody,
    environment: Option<&'a super::super::body::closure::Environment>,
    capture_projection_end: usize,
    storage_plan: StoragePlan,
    unwind_exit: Option<BlockId>,
    reserving_super_binding: bool,
    block_tail: bool,
    legacy_tail_scope: Option<LocalId>,
    root: RootContext,
    poll_context: Option<LocalId>,
    current: Option<BlockId>,
    value: Option<ValueId>,
    place: Option<Place>,
}

#[derive(Clone, Copy)]
struct GeneratedDependencies<'a> {
    comparison: Option<super::super::instances::ComparisonCalls>,
    iterator: Option<TypeId>,
    tuple_clone: Option<&'a [TypeId]>,
}

impl TypedCrate {
    pub(in crate::names::types) fn build_bodies(
        self,
        graph: &Graph,
        warnings: Vec<super::super::attributes::Warning>,
    ) -> BuildResult<BodyCrate> {
        let mut model = Model {
            bodies: Vec::with_capacity(self.functions.len() + self.initializers.len()),
            ..Model::default()
        };
        let mut scratch = Scratch::new(self.definitions.len());
        for function in &self.functions {
            self.build_function(graph, &mut model, &mut scratch, function)?;
        }
        for init in &self.initializers {
            self.build_initializer(graph, &mut model, &mut scratch, init)?;
        }
        self.finish_bodies(graph, model, warnings, destruction::Recipes::default())
    }

    fn finish_bodies(
        self,
        graph: &Graph,
        mut model: Model,
        warnings: Vec<super::super::attributes::Warning>,
        recipes: destruction::Recipes,
    ) -> BuildResult<BodyCrate> {
        let symbolic_inputs = self
            .traits
            .method_traits
            .keys()
            .chain(self.templates.keys())
            .chain(
                self.contracts
                    .signatures
                    .iter()
                    .filter_map(|(def, signature)| {
                        signature
                            .predicates
                            .iter()
                            .any(|&(_, predicate)| {
                                matches!(predicate, super::super::regions::Predicate::Trait(_))
                            })
                            .then_some(def)
                    }),
            )
            .filter_map(|&def| {
                let signature = if let Some(body) = self.closure_body(def) {
                    body.signature
                } else {
                    let Shape::Item(_, signature, ..) =
                        self.types.get(self.definitions[def.index()]?)
                    else {
                        return None;
                    };
                    signature
                };
                let Shape::Function { parameters, .. } = self.types.get(signature) else {
                    unreachable!();
                };
                self.types
                    .lists
                    .get(parameters)
                    .iter()
                    .any(|&ty| {
                        matches!(
                            self.types.get(ty),
                            Shape::Parameter(..) | Shape::Projection(..)
                        )
                    })
                    .then_some((def, parameters))
            })
            .collect();
        model.guard_decisions = Vec::new();
        model.temporary_ends = HashMap::default();
        let mut object_methods = HashMap::default();
        if self.types.has_object_types() {
            for &shape in &self.types.shapes {
                if let Shape::Object(_, bounds) = shape
                    && let std::collections::hash_map::Entry::Vacant(entry) =
                        object_methods.entry(self.types.object_runtime_key(bounds))
                {
                    entry.insert(output_index(
                        self.traits.object_slots(graph, &self.types, bounds).count(),
                    )?);
                }
            }
        }
        let async_call_methods = crate::names::external::CallTrait::ALL.map(|kind| {
            let (role, method) = kind.async_method();
            let owner = graph.role(role)?;
            let name = graph.names.find(method)?;
            self.traits.method_names.get(&(owner, name)).copied()
        });
        let (unpin_negative, unpin_negative_blanket) = self.unpin_exclusions(graph);
        Ok(BodyCrate {
            unpin_negative,
            unpin_negative_blanket,
            warnings,
            recipes,
            poll_ready: self
                .await_variants
                .map(|[ready, _]| self.aggregates.constructors[&ready].1),
            types: self.types,
            aggregates: self.aggregates,
            regions: self.regions,
            scalars: self.scalars,
            imported_scalars: self.imported_scalars,
            pattern_ranges: self.patterns.ranges,
            text: self.patterns.text,
            data: self.data,
            model,
            recipe_numbers: Vec::new(),
            intrinsics: Vec::new(),
            target_features: self.target_features,
            overflow_checks: false,
            arithmetic: graph.source_options.arithmetic,
            wrapping_bodies: self.wrapping_bodies,
            validity_panic: None,
            caller_tracking: self.caller_tracking,
            caller_layout: self.caller_layout,
            naked_assembly: self.naked_assembly,
            global_assembly: graph.global_assembly.iter().map(|&(def, _)| def).collect(),
            inline_assembly: self.inline_assembly,
            instance_symbols: HashMap::default(),
            scoped_instance_symbols: None,
            resume_scopes: None,
            instance_names: HashMap::default(),
            storage_aliases: None,
            drop_methods: HashMap::default(),
            symbolic_inputs,
            object_methods,
            object_instances: None,
            callable_adapter_base: 0,
            closure_count: self.closure_count,
            async_call_methods,
            imported_closures: Box::default(),
        })
    }

    fn build_function(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        function: &super::super::Function,
    ) -> BuildResult<()> {
        self.build_function_with(graph, model, scratch, function, None)?;
        Ok(())
    }

    fn replay_imported_function(
        &self,
        graph: &Graph,
        (model, scratch): (&mut Model, &mut Scratch),
        instance: &super::super::instances::Instance,
        imported: &super::template::ImportedBody,
    ) -> BuildResult<()> {
        if self.async_function(instance.def).is_some() {
            self.build_imported_future_constructor(
                graph,
                (model, scratch),
                instance,
                imported.source(),
            )?;
        } else {
            imported.append(self, model, instance)?;
        }
        Ok(())
    }

    fn build_function_with(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        function: &super::super::Function,
        instance: Option<&super::super::instances::Instance>,
    ) -> BuildResult<()> {
        let signature = instance.map_or(function.signature, |instance| instance.signature);
        let Shape::Function { result, .. } = self.types.get(signature) else {
            unreachable!()
        };
        let mut builder = Builder::new(
            graph,
            self,
            model,
            scratch,
            function.def,
            function.body,
            result,
            BodyKind::Function(signature),
            Some(function.facts),
        )?;
        builder.body.hints = function.hints;
        builder.instance = instance;
        if let Some((frame, _)) = self.async_function(function.def) {
            builder.finish_future_constructor(
                function,
                self.types.revealed(result).unwrap_or(frame),
            )?;
            return Ok(());
        }
        let hidden = builder.capture_receiver(signature)?;
        for parameter in
            &self.parameters[function.parameters.0 as usize..function.parameters.1 as usize]
        {
            let local = builder.local(
                parameter.source,
                parameter.ty,
                parameter.def,
                LocalRole::Parameter(parameter.index + hidden),
            );
            if let Some(pattern) = self.patterns.root(function.body.child(parameter.source)) {
                builder.bind_selected(pattern, Some(Place::Local(local)), true)?;
            }
        }
        if crate::names::types::ClosureId::from_symbol(function.def, self.closure_count)
            .is_some_and(|id| self.is_async_closure(id))
        {
            builder.bind_poll_context()?;
        }
        builder.finish()?;
        Ok(())
    }

    fn build_initializer(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        init: &super::super::Initializer,
    ) -> BuildResult<()> {
        Builder::new(
            graph,
            self,
            model,
            scratch,
            init.def,
            init.value,
            init.ty,
            BodyKind::Initializer(init.kind),
            Some(init.facts),
        )?
        .finish()?;
        Ok(())
    }

    fn build_constructor(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        def: DefId,
        signature: TypeId,
    ) -> BuildResult<bool> {
        let Shape::Function { result: ty, .. } = self.types.get(signature) else {
            unreachable!()
        };
        let variant = if let Some(&(_, variant)) = self.aggregates.constructors.get(&def) {
            variant
        } else if graph
            .manually_drop
            .as_deref()
            .is_some_and(|(manual, _)| manual.new == def)
            || graph.atomic_constructor(def).is_some()
        {
            let Shape::Aggregate(_, nominal, ..) = self.types.get(ty) else {
                unreachable!()
            };
            self.aggregates.nominals[nominal as usize].variants.start
        } else {
            return Ok(false);
        };
        let data = &self.aggregates.variants[variant as usize];
        Builder::new(
            graph,
            self,
            model,
            scratch,
            def,
            data.source,
            ty,
            BodyKind::Function(signature),
            None,
        )?
        .finish_constructor(variant)?;
        Ok(true)
    }

    fn build_generated_callable(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        def: DefId,
        dependencies: GeneratedDependencies<'_>,
        signature: TypeId,
    ) -> BuildResult<bool> {
        if let Some(calls) = dependencies.tuple_clone {
            self.build_tuple_clone(graph, model, scratch, def, signature, calls)?;
            return Ok(true);
        }
        if graph.role(crate::names::source_bindings::Role::CloneFn) == Some(def)
            && let Shape::Function { result, .. } = self.types.get(signature)
            && self.has_builtin_copy_clone(result)
        {
            self.build_copy_clone(graph, model, scratch, def, signature)?;
            return Ok(true);
        }
        if let Some(header) = &graph.comparison
            && let Some(kind) = header.method_kind(def)
        {
            self.build_comparison(
                graph,
                model,
                scratch,
                header,
                (kind, dependencies.comparison),
                signature,
            )?;
            return Ok(true);
        }
        if let Some(header) = graph.operator_method(def) {
            self.build_operator(
                graph,
                model,
                scratch,
                (header.operator, header.method, header.source),
                signature,
            )?;
            return Ok(true);
        }
        if let Some(header) = graph.assignments.iter().find(|header| header.method == def) {
            let operator = crate::names::external::Operator::Binary(header.op);
            self.build_operator(
                graph,
                model,
                scratch,
                (operator, header.method, header.source),
                signature,
            )?;
            return Ok(true);
        }
        if let Some(&(header, site)) = graph.iteration.as_deref() {
            if def == header.identity {
                self.build_iterator_identity(graph, model, scratch, (def, site), signature)?;
                return Ok(true);
            }
            if def == header.reference_next {
                self.build_iterator_forward(
                    graph,
                    model,
                    scratch,
                    (def, site),
                    signature,
                    dependencies
                        .iterator
                        .ok_or(Missing("iterator dependency"))?,
                )?;
                return Ok(true);
            }
        }
        if let Some(&(range, site)) = graph.range.as_deref()
            && range.methods.iter().any(|method| def == method.next)
        {
            self.build_range_next(graph, model, scratch, (def, site), signature)?;
            return Ok(true);
        }
        if let Some((header, site)) = graph.slice_cursor_method(def) {
            self.build_slice_cursor(graph, model, scratch, (def, site), signature, header)?;
            return Ok(true);
        }
        if let Some(header) = &graph.clone_hook
            && header.cursor_clone == def
        {
            self.build_copy_clone(graph, model, scratch, def, signature)?;
            return Ok(true);
        }
        let Some(length) = graph.slice_length.filter(|length| length.method == def) else {
            return self.build_constructor(graph, model, scratch, def, signature);
        };
        let Shape::Function {
            parameters, result, ..
        } = self.types.get(signature)
        else {
            unreachable!();
        };
        let parameter = self.types.lists.get(parameters)[0];
        let source = length.source;
        let mut builder = Builder::new(
            graph,
            self,
            model,
            scratch,
            def,
            source,
            result,
            BodyKind::Function(signature),
            None,
        )?;
        let receiver = builder.local(source.node, parameter, None, LocalRole::Parameter(0));
        let slice = builder.project(source.node, Place::Local(receiver), parameter);
        let value = builder.eval(source.node, result, Rvalue::Length(slice));
        builder.return_value(source.node, value);
        builder.commit()?;
        Ok(true)
    }
}

impl Scratch {
    fn new(definitions: usize) -> Self {
        Self {
            locals: vec![None; definitions],
            ..Self::default()
        }
    }
}

impl<'a> Builder<'a> {
    #[expect(
        clippy::too_many_arguments,
        reason = "body construction borrows the shared graph, type results and mutable lowering arenas for different lifetimes"
    )]
    fn new(
        graph: &'a Graph,
        typed: &'a TypedCrate,
        model: &'a mut Model,
        scratch: &'a mut Scratch,
        def: DefId,
        source: Site,
        result: TypeId,
        kind: BodyKind,
        facts: Option<u32>,
    ) -> BuildResult<Self> {
        if let Some(facts) = facts {
            scratch.facts.load(typed, facts);
        }
        scratch.matches.clear();
        scratch.capture_places.clear();
        scratch.next_guard_choice = 0;
        scratch.guard_borrows.clear();
        scratch.implicit_mutable.clear();
        scratch.call_temporaries.clear();
        model.guard_decisions.clear();
        model.temporary_ends.clear();
        model.scoped_copies.clear();
        scratch.extended_temporaries.clear();
        scratch.super_cleanup.clear();
        scratch.extended_values.clear();
        scratch.short_drops.clear();
        scratch.tail_storage.clear();
        scratch.legacy_temporaries.clear();
        scratch.guard_storage_ends.clear();
        scratch.pending_transfers.clear();
        scratch.unwind_scopes.clear();
        scratch.let_else_scope = None;
        model.reference_operation = None;
        model.statement_start = model.statements.len();
        let body = Body {
            def,
            source,
            result,
            kind,
            flags: 0,
            hints: super::super::store::CodegenHints::default(),
            deferred_locals: false,
            portable_reborrows: graph.source_provider() && graph.source_options.bodies.portable,
            guard_index: None,
            locals: ArenaRange::start(model.locals.len())?,
            projections: ArenaRange::start(model.projections.len())?,
            values: ArenaRange::start(model.values.len())?,
            blocks: ArenaRange::start(model.blocks.len())?,
        };
        let guard_body = GuardBody {
            guards: ArenaRange::start(model.guards.len())?,
            selections: ArenaRange::start(model.selections.len())?,
            tests: ArenaRange::start(model.guard_tests.len())?,
        };
        let has_explicit_transfers = model.plan_destruction
            && (model.native_calls && graph.source_options.unwind
                || facts.is_some_and(|id| typed.transfer_bodies.binary_search(&id).is_ok()));
        let mut builder = Self {
            graph,
            typed,
            instance: None,
            arena: &graph.modules.file(source.file).arena,
            model,
            scratch,
            body,
            guard_body,
            environment: None,
            capture_projection_end: 0,
            storage_plan: StoragePlan {
                explicit_transfers: has_explicit_transfers,
                unwind_exit: false,
                split: false,
            },
            unwind_exit: None,
            reserving_super_binding: false,
            block_tail: false,
            legacy_tail_scope: None,
            root: RootContext::default(),
            poll_context: None,
            current: None,
            value: None,
            place: None,
        };
        let entry = builder.block(source.node);
        builder.activate(entry);
        builder.enter(entry);
        Ok(builder)
    }

    fn finish(self) -> BuildResult<()> {
        let source = self.body.source.node;
        self.finish_at(source)?;
        Ok(())
    }

    fn finish_at(mut self, source: NodeId) -> BuildResult<()> {
        let body_scope = self.scratch.storage.len();
        if self.before_2024(source) {
            self.eval_full_expression(source);
        } else {
            self.eval_scoped_value(source, false);
        }
        while let Some(task) = self.scratch.tasks.pop() {
            self.step(task)?;
        }
        if let Some(value) = self.value {
            // On fallthrough, the body block closes after evaluating its
            // result and before the function's enclosing parameter scope.
            self.end_scope(body_scope, source);
            self.return_value(source, value);
        }
        self.commit()?;
        Ok(())
    }

    fn finish_constructor(mut self, variant: u32) -> BuildResult<()> {
        let source = self.body.source.node;
        let fields = self.typed.aggregates.variants[variant as usize]
            .fields
            .clone();
        for (index, field) in fields.clone().enumerate() {
            let ty = self.typed.aggregates.field_type(self.body.result, field);
            self.local(source, ty, None, LocalRole::Parameter(output_index(index)?));
        }
        for (index, field) in fields.enumerate() {
            let local = LocalId::new(index);
            let ty = self.model.locals[self.body.locals.first() + index].ty;
            let value = self.read(source, ty, Place::Local(local));
            self.scratch.fields.push((field, value));
        }
        self.make_aggregate(source, self.body.result, Some(variant), 0)?;
        self.scratch.fields.clear();
        self.return_value(
            source,
            self.value.ok_or(Missing("lowered expression value"))?,
        );
        self.commit()?;
        Ok(())
    }

    fn commit(mut self) -> BuildResult<()> {
        self.body.locals.finish(self.model.locals.len())?;
        self.body.projections.finish(self.model.projections.len())?;
        self.body.values.finish(self.model.values.len())?;
        self.body.blocks.finish(self.model.blocks.len())?;
        self.guard_body.guards.finish(self.model.guards.len())?;
        self.guard_body
            .selections
            .finish(self.model.selections.len())?;
        self.guard_body.tests.finish(self.model.guard_tests.len())?;
        if !self.guard_body.guards.indices().is_empty()
            || !self.guard_body.selections.indices().is_empty()
        {
            self.body.flags |= Body::MOVES;
            self.model.guard_bodies.push(self.guard_body);
            self.body.guard_index = NonZeroU32::new(output_index(self.model.guard_bodies.len())?);
        }
        for local in &self.model.locals[self.body.locals.indices()] {
            if let Some(def) = local.def {
                self.scratch.locals[def.index()] = None;
            }
        }
        self.scratch.storage.clear();
        self.scratch.super_bindings.clear();
        self.scratch.incoming.clear();
        debug_assert!(self.scratch.targets.is_empty());
        debug_assert!(self.scratch.arguments.is_empty());
        self.model.bodies.push(self.body);
        Ok(())
    }

    fn push(&mut self, task: Task) {
        self.scratch.tasks.push(task);
    }

    fn ty(&self, node: NodeId) -> TypeId {
        self.specialize(self.template_ty(node))
    }

    fn template_ty(&self, node: NodeId) -> TypeId {
        self.typed.expression_type(self.body.source.child(node))
    }

    fn specialize(&self, ty: TypeId) -> TypeId {
        self.instance.map_or(ty, |instance| instance.ty(ty))
    }

    fn selected(&self, id: PatternId) -> super::super::patterns::Selected<TypeId> {
        let mut node = self.typed.patterns.nodes[id.index()];
        if self.instance.is_some() {
            node.input = self.specialize(node.input);
            if let super::super::patterns::Kind::Bind { local, .. } = &mut node.kind {
                *local = self.specialize(*local);
            }
        }
        node
    }

    fn syntax(&self, node: NodeId) -> Syntax {
        self.arena.node(node).kind
    }

    fn active(&self, node: NodeId) -> bool {
        self.graph
            .modules
            .file(self.body.source.file)
            .configuration
            .is_active_syntax(self.arena, node)
    }

    fn operation(&self, node: NodeId) -> Operation<TypeId> {
        let operation = self.scratch.facts.operation(self.typed, node);
        if self.instance.is_none() {
            return operation;
        }
        let ty = |ty| self.specialize(ty);
        match operation {
            Operation::Unary(op, operand, literal) => Operation::Unary(op, ty(operand), literal),
            Operation::Dereference(reference) => Operation::Dereference(ty(reference)),
            Operation::Binary(op, left, right) => Operation::Binary(op, ty(left), ty(right)),
            Operation::Assign(def, op, left, right) => {
                Operation::Assign(def, op, ty(left), ty(right))
            }
            Operation::AssignProject(op, left, right) => {
                Operation::AssignProject(op, ty(left), ty(right))
            }
            Operation::OperatorCall(item, signature) => {
                Operation::OperatorCall(ty(item), ty(signature))
            }
            Operation::ComparisonCall(item, signature) => {
                Operation::ComparisonCall(ty(item), ty(signature))
            }
            Operation::IndexCall(item, signature, first, count) => {
                Operation::IndexCall(ty(item), ty(signature), first, count)
            }
            Operation::CompoundCall(item, borrow) => Operation::CompoundCall(ty(item), ty(borrow)),
            Operation::Cast(kind, from, to) => Operation::Cast(kind, ty(from), ty(to)),
            Operation::Call(signature) => Operation::Call(ty(signature)),
            Operation::CallDeref(signature, dereferences) => {
                Operation::CallDeref(ty(signature), dereferences)
            }
            Operation::CallBorrow(signature, borrow, dereferences) => {
                Operation::CallBorrow(ty(signature), ty(borrow), dereferences)
            }
            Operation::CallDerefChain(signature, chain) => {
                Operation::CallDerefChain(ty(signature), chain)
            }
            Operation::CallBorrowDerefChain(signature, borrow, chain) => {
                Operation::CallBorrowDerefChain(ty(signature), ty(borrow), chain)
            }
            Operation::MethodDeref(signature, first, count) => {
                Operation::MethodDeref(ty(signature), first, count)
            }
            operation => operation,
        }
    }

    fn local(
        &mut self,
        source: NodeId,
        ty: TypeId,
        def: Option<DefId>,
        role: LocalRole,
    ) -> LocalId {
        if self.arena.has_super_let
            && matches!(role, LocalRole::Binding { .. })
            && let Some(def) = def
            && let Some(&local) = self.scratch.super_bindings.get(&def)
        {
            if !self.reserving_super_binding {
                self.scratch.super_bindings.remove(&def);
                self.scratch.super_cleanup.activate(local);
                self.emit(source, Instruction::Live(local));
            }
            return local;
        }
        let ty = self.specialize(ty);
        // Even without runtime destructors, a revealed opaque local
        // can need a drop point for loan checking. Source inspections
        // without storage layouts must not select concrete recipes.
        let store = &self.typed.types;
        self.body.record(
            Body::DESTRUCTION,
            self.model.plan_destruction && store.needs_drop(ty) || store.opaque_drop_borrows(ty),
        );
        let local = LocalId::new(self.model.locals.len() - self.body.locals.first());
        self.model.locals.push(Local {
            ty,
            def,
            source,
            storage_parent: self.scratch.storage.last().copied(),
            role,
            mutable: matches!(
                role,
                LocalRole::Merge | LocalRole::PatternChoice | LocalRole::Temporary(_)
            ) || matches!(role, LocalRole::Parameter(_)) && def.is_none()
                || matches!(self.syntax(source), Syntax::Binding { mutable: true, .. }),
            assigned: false,
        });
        if let Some(def) = def {
            self.scratch.locals[def.index()] = Some(local);
        }
        self.scratch.storage.push(local);
        if self.reserving_super_binding {
            self.body.deferred_locals = true;
        } else {
            self.emit(source, Instruction::Live(local));
        }
        local
    }

    fn merge(&mut self, source: NodeId) -> Option<LocalId> {
        let ty = self.ty(source);
        (ty != UNIT && ty != NEVER).then(|| self.local(source, ty, None, LocalRole::Merge))
    }

    fn operand_place(&self, place: Option<Place>) -> BuildResult<Place> {
        place
            .or_else(|| self.value.map(Place::Temporary))
            .ok_or(Missing("operand place or temporary"))
    }

    fn place(&mut self, source: NodeId, def: DefId) -> BuildResult<Place> {
        let place = self.definition_place(def)?;
        if let Place::Local(local) = place
            && let LocalRole::GuardView(view) =
                self.model.locals[self.body.locals.first() + local.index()].role
        {
            self.emit(source, Instruction::GuardUse(view));
        }
        Ok(place)
    }

    fn definition_place(&self, def: DefId) -> BuildResult<Place> {
        Ok(match self.graph.def(def).kind {
            Kind::Static => Place::Static(def),
            Kind::Local | Kind::Parameter => {
                Place::Local(self.scratch.locals[def.index()].ok_or(Missing("local definition"))?)
            }
            _ => unreachable!(),
        })
    }

    fn emit(&mut self, source: NodeId, kind: Instruction) {
        debug_assert!(self.current.is_some());
        if !self.scratch.unwind_scopes.is_empty() {
            self.invalidate_unwind_scope(kind);
        }
        self.model.statements.push(Statement { source, kind });
    }

    fn eval(&mut self, source: NodeId, ty: TypeId, kind: Rvalue) -> ValueId {
        self.body.record(
            Body::DESTRUCTION,
            self.model.plan_destruction && self.typed.types.needs_drop(ty),
        );
        self.body
            .record(Body::MOVES, matches!(kind, Rvalue::Read(_, ReadKind::Move)));
        self.body
            .record(Body::BORROWS, matches!(kind, Rvalue::Borrow(..)));
        self.body
            .record(Body::TEXT_LITERALS, matches!(kind, Rvalue::TextLiteral(..)));
        self.body.record(
            Body::POINTER_SNAPSHOTS,
            matches!(
                kind,
                Rvalue::Borrow(..)
                    | Rvalue::Call {
                        symbolic_result: false,
                        ..
                    }
                    | Rvalue::TextLiteral(..)
                    | Rvalue::Constant(_)
                    | Rvalue::InlineConstant(_)
                    | Rvalue::AssociatedConstant(..)
            ) && matches!(self.typed.types.get(ty), Shape::Reference(..)),
        );
        if matches!(
            kind,
            Rvalue::Borrow(..) | Rvalue::SliceTest(..) | Rvalue::Length(..) | Rvalue::TextTest(..)
        ) {
            self.model
                .reference_operation
                .get_or_insert(self.body.source.child(source));
        }
        let id = ValueId::new(self.model.values.len() - self.body.values.first());
        self.model.values.push(Value { ty, kind });
        self.emit(source, Instruction::Eval(id));
        if self.model.native_calls {
            self.value_unwind_edge(source, kind, id);
        }
        self.value = Some(id);
        id
    }

    fn read_kind(&self, ty: TypeId) -> ReadKind {
        if self.typed.types.is_copy(ty) {
            ReadKind::Copy
        } else {
            ReadKind::Move
        }
    }

    fn read(&mut self, source: NodeId, ty: TypeId, place: Place) -> ValueId {
        self.eval(source, ty, Rvalue::Read(place, self.read_kind(ty)))
    }

    fn call_operand(
        &mut self,
        source: NodeId,
        callee: NodeId,
        borrow: Option<TypeId>,
        dereferences: u32,
    ) -> BuildResult<()> {
        let owner = self.ty(callee);
        let (place, ty) = if let Some(chain) = self.operation(source).call_deref_chain() {
            let target = self.overloaded_deref_chain(
                source,
                owner,
                chain.first..chain.first + u32::from(chain.count),
            )?;
            self.dereference_place(source, target, dereferences)?
        } else {
            self.receiver_place(source, owner, dereferences)?
        };
        self.place = None;
        if let Some(borrow) = borrow {
            let mutable = matches!(self.typed.types.get(borrow), Shape::Reference(true, ..));
            self.eval(
                source,
                borrow,
                Rvalue::Borrow(
                    place,
                    if self.typed.types.captured_callable(ty) {
                        BorrowKind::receiver(mutable)
                    } else {
                        BorrowKind::new(mutable)
                    },
                ),
            );
        } else {
            let site = if matches!(self.typed.types.get(ty), Shape::Closure(_, _, _, env) if env != UNIT)
            {
                self.pattern(callee)
            } else {
                source
            };
            self.read(site, ty, place);
        }
        Ok(())
    }

    fn unit(&mut self, source: NodeId) {
        self.eval(source, UNIT, Rvalue::Unit);
    }

    fn end_temporary(&mut self, source: NodeId, value: ValueId) {
        if self.body.has(Body::DESTRUCTION)
            && self
                .typed
                .types
                .needs_drop(self.model.value(&self.body, value).ty)
        {
            let scope = self.can_unwind_drops();
            if scope {
                self.begin_drop_scope(source);
            }
            self.emit(source, Instruction::EndTemporary(value));
            if scope {
                self.end_drop_scope(self.scratch.storage.len(), source);
            }
        }
    }

    fn project(&mut self, source: NodeId, base: Place, reference: TypeId) -> Place {
        self.project_pointer(source, base, reference, DereferenceUse::Place)
    }

    fn project_pointer(
        &mut self,
        source: NodeId,
        base: Place,
        reference: TypeId,
        usage: DereferenceUse,
    ) -> Place {
        let (mutable, region, ty, raw) = match self.typed.types.get(reference) {
            Shape::Reference(mutable, region, ty) => (mutable, region, ty, false),
            Shape::Pointer(mutable, ty) => {
                self.body
                    .record(Body::POINTER_SNAPSHOTS, matches!(base, Place::Temporary(_)));
                (mutable, crate::names::types::Region::Erased, ty, true)
            }
            _ => unreachable!(),
        };
        self.new_projection(
            source,
            base,
            ty,
            ProjectionKind::Dereference {
                region,
                mutable,
                usage,
                raw,
            },
        )
    }

    fn new_projection(
        &mut self,
        source: NodeId,
        base: Place,
        ty: TypeId,
        kind: ProjectionKind,
    ) -> Place {
        if matches!(
            kind,
            ProjectionKind::Dereference { .. }
                | ProjectionKind::OwnedDeref { .. }
                | ProjectionKind::Slice(_)
        ) {
            self.model
                .reference_operation
                .get_or_insert(self.body.source.child(source));
        }
        let id = self.projection(base, ty, kind);
        self.emit(source, Instruction::Project(id));
        if self.model.native_calls && matches!(kind, ProjectionKind::Index { .. }) {
            self.bounds_unwind_edge(source, id);
        }
        Place::Projection(id)
    }

    fn projection(&mut self, base: Place, ty: TypeId, kind: ProjectionKind) -> ProjectionId {
        self.body.record(
            Body::MOVES,
            self.typed.loan_profile
                && matches!(kind, ProjectionKind::Field { owner, .. }
                if self.typed.aggregates.is_union(&self.typed.types, owner)),
        );
        let id = ProjectionId::new(self.model.projections.len() - self.body.projections.first());
        self.model.projections.push(Projection { base, ty, kind });
        id
    }

    fn project_aggregate(&mut self, source: NodeId, read: bool) {
        if let Some(place) = self.captured_place(source) {
            if read {
                self.read(source, self.ty(source), place);
            } else {
                self.place = Some(place);
            }
            return;
        }
        match self.syntax(source) {
            Syntax::Field(base, _) => {
                self.push(Task::Field(source, self.ty(base), read));
                if self
                    .captured_adjustment(source, AdjustmentPath::Projection)
                    .is_none()
                    && self
                        .captured_adjustment(source, AdjustmentPath::Receiver)
                        .is_none()
                {
                    self.push(Task::EvalPlace(base));
                }
            }
            Syntax::Index(base, index) => {
                let operation = (self.graph.has_index_trait() || self.graph.range.is_some())
                    .then(|| self.scratch.facts.operation_at(self.typed, source))
                    .flatten();
                let mut range_receiver = None;
                let steps = match operation {
                    Some(Operation::IndexCall(item, signature, first, count)) => {
                        self.begin_index_call(
                            source,
                            base,
                            index,
                            read,
                            (item, signature),
                            first..first + count,
                        );
                        return;
                    }
                    Some(Operation::IndexDeref(first, count, _)) => first..first + count,
                    Some(Operation::IndexRange(receiver, first, count)) => {
                        range_receiver = Some(receiver);
                        first..first + count
                    }
                    _ => 0..0,
                };
                let uses_capture = if steps.is_empty() {
                    if let Some((place, _, _)) =
                        self.captured_adjustment(source, AdjustmentPath::Projection)
                    {
                        self.place = Some(place);
                        true
                    } else {
                        false
                    }
                } else {
                    self.captured_adjustment(source, AdjustmentPath::Receiver)
                        .is_some()
                };
                self.push(Task::IndexBase(
                    source,
                    index,
                    self.ty(base),
                    read,
                    steps,
                    range_receiver,
                ));
                if !uses_capture {
                    self.push(Task::EvalPlace(base));
                }
            }
            _ => unreachable!(),
        }
    }

    fn use_projected(&mut self, source: NodeId, base: Place, kind: ProjectionKind, read: bool) {
        let ty = self.ty(source);
        let place = self.new_projection(source, base, ty, kind);
        if read {
            self.read(source, ty, place);
            if ty == NEVER {
                self.terminate(source, Terminator::Unreachable);
            }
        } else {
            self.place = Some(place);
        }
    }

    fn autoderef_place(&mut self, source: NodeId, ty: TypeId) -> BuildResult<(Place, TypeId)> {
        let count = self
            .typed
            .autoderefs
            .get(&self.body.source.child(source))
            .copied()
            .unwrap_or(0);
        Ok(
            if let Some((place, ty, count)) =
                self.captured_adjustment(source, AdjustmentPath::Projection)
            {
                self.place = Some(place);
                self.dereference_place(source, ty, count)?
            } else {
                self.dereference_place(source, ty, count)?
            },
        )
    }

    fn receiver_place(
        &mut self,
        source: NodeId,
        ty: TypeId,
        count: u32,
    ) -> BuildResult<(Place, TypeId)> {
        Ok(
            if let Some((place, ty, count)) =
                self.captured_adjustment(source, AdjustmentPath::Receiver)
            {
                self.place = Some(place);
                self.dereference_place(source, ty, count)?
            } else {
                self.dereference_place(source, ty, count)?
            },
        )
    }

    fn dereference_place(
        &mut self,
        source: NodeId,
        mut ty: TypeId,
        count: u32,
    ) -> BuildResult<(Place, TypeId)> {
        let mut place = self.place.ok_or(Missing("lowered place"))?;
        for _ in 0..count {
            place = self.project(source, place, ty);
            let Shape::Reference(_, _, referent) = self.typed.types.get(ty) else {
                unreachable!()
            };
            ty = referent;
        }
        Ok((place, ty))
    }

    fn block(&mut self, source: NodeId) -> BlockId {
        let id = BlockId::new(self.model.blocks.len() - self.body.blocks.first());
        self.scratch.incoming.push(false);
        self.model.blocks.push(Block {
            statements: 0..0,
            terminator: Terminator::Unreachable,
            source,
        });
        id
    }

    fn activate(&mut self, block: BlockId) {
        self.scratch.incoming[block.index()] = true;
    }

    fn enter(&mut self, id: BlockId) {
        debug_assert!(self.current.is_none());
        let block = &mut self.model.blocks[self.body.blocks.first() + id.index()];
        if self.scratch.incoming[id.index()] {
            block.statements.start = crate::arena_index::offset(self.model.statements.len());
            self.current = Some(id);
        }
        self.value = None;
    }

    fn terminate(&mut self, source: NodeId, kind: Terminator) {
        let Some(current) = self.current.take() else {
            unreachable!("cannot terminate a closed basic block at {source:?}");
        };
        self.body
            .record(Body::IMAGINARY, matches!(kind, Terminator::FalseEdge(..)));
        match kind {
            Terminator::Jump(block) | Terminator::Yield(_, block) => self.activate(block),
            Terminator::Branch(_, yes, no)
            | Terminator::FalseEdge(yes, no)
            | Terminator::Invoke(_, yes, no)
            | Terminator::CheckBounds(_, yes, no)
            | Terminator::DropScope(yes, no) => {
                self.activate(yes);
                self.activate(no);
            }
            _ => {}
        }
        let block = &mut self.model.blocks[self.body.blocks.first() + current.index()];
        block.statements.end = crate::arena_index::offset(self.model.statements.len());
        block.terminator = kind;
        block.source = source;
        self.value = None;
    }

    fn storage_end_run(&self, scope: usize, end: usize) -> (usize, Instruction) {
        let storage = &self.scratch.storage;
        let last = storage[end - 1];
        let mut start = scope;
        if self.storage_plan.split {
            let locals = &self.model.locals[self.body.locals.first()..];
            start = end - 1;
            while start > scope
                && locals[storage[start].index()].storage_parent == Some(storage[start - 1])
                && self
                    .scratch
                    .super_cleanup
                    .group(storage[start - 1])
                    .is_none()
            {
                start -= 1;
            }
        }
        let first = storage[start];
        (
            start,
            if first == last {
                Instruction::Dead(last)
            } else {
                Instruction::EndStorage { first, last }
            },
        )
    }

    fn end_scope(&mut self, scope: usize, source: NodeId) {
        if self.current.is_some() {
            self.end_storage(scope, source);
        }
        self.scratch.storage.truncate(scope);
    }

    fn return_value(&mut self, source: NodeId, value: ValueId) {
        self.end_storage(0, source);
        if self.storage_plan.unwind_exit
            && self.can_unwind_drops()
            && self.explicit_unwind_boundaries()
        {
            // Keep the return separate from the normal cleanup continuation.
            self.end_drop_scope(0, source);
        }
        self.terminate(source, Terminator::Return(value));
    }

    fn join(
        &mut self,
        source: NodeId,
        block: BlockId,
        merge: Option<LocalId>,
        discarded: bool,
    ) -> Join {
        Join {
            source,
            block,
            merge,
            discarded,
            scope: self.scratch.storage.len(),
        }
    }

    fn finish_arm(&mut self, join: Join) {
        if let (Some(local), Some(value)) = (join.merge, self.value) {
            self.emit(join.source, Instruction::Store(Place::Local(local), value));
        }
        self.end_scope(join.scope, join.source);
        if self.current.is_some() {
            self.terminate(join.source, Terminator::Jump(join.block));
        }
    }

    fn finish_join(&mut self, join: Join) {
        self.enter(join.block);
        if self.current.is_some() {
            if let Some(local) = join.merge {
                let ty = self.model.locals[self.body.locals.first() + local.index()].ty;
                self.read(join.source, ty, Place::Local(local));
            } else {
                self.unit(join.source);
            }
        }
    }

    fn pattern(&self, mut node: NodeId) -> NodeId {
        while let Syntax::Group(inner)
        | Syntax::Attributed(_, _, inner)
        | Syntax::Expansion(_, Some(inner)) = self.syntax(node)
        {
            node = inner;
        }
        node
    }

    fn place_expression(&self, mut node: NodeId) -> Option<PlaceExpression> {
        loop {
            match self.syntax(node) {
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => node = inner,
                Syntax::Expansion(children, Some(inner))
                    if self.arena.children(children).len() == 0 =>
                {
                    node = inner;
                }
                Syntax::Name | Syntax::Path(..) => {
                    return self
                        .scratch
                        .facts
                        .definition(node)
                        .filter(|&def| {
                            matches!(
                                self.graph.def(def).kind,
                                Kind::Local | Kind::Parameter | Kind::Static
                            )
                        })
                        .map(PlaceExpression::Definition);
                }
                Syntax::Field(..) | Syntax::Index(..) => {
                    return Some(PlaceExpression::Aggregate(node));
                }
                Syntax::Unary(UnaryOp::Deref, operand) => {
                    return Some(PlaceExpression::Dereference(node, operand));
                }
                _ => return None,
            }
        }
    }

    fn prepare_place(&mut self, source: NodeId, place: PlaceExpression) -> BuildResult<()> {
        match place {
            PlaceExpression::Definition(def) => {
                self.place = Some(match self.captured_place(source) {
                    Some(captured) => captured,
                    None => self.place(source, def)?,
                });
            }
            PlaceExpression::Aggregate(node) => self.project_aggregate(node, false),
            PlaceExpression::Dereference(source, operand) => {
                self.dereference(source, operand, false);
            }
        }
        Ok(())
    }

    fn binding_value(&mut self, source: NodeId, def: DefId, ty: TypeId) -> BuildResult<Rvalue> {
        Ok(match self.graph.def(def).kind {
            Kind::Function => Rvalue::Function(def),
            Kind::Constructor | Kind::Variant => {
                if matches!(self.typed.types.get(ty), Shape::Item(..)) {
                    Rvalue::Function(def)
                } else {
                    Rvalue::Variant(self.typed.aggregates.constructors[&def].1)
                }
            }
            Kind::Struct if self.typed.aggregates.constructors.contains_key(&def) => {
                Rvalue::Variant(self.typed.aggregates.constructors[&def].1)
            }
            Kind::Const
                if self
                    .typed
                    .traits
                    .constants
                    .as_ref()
                    .is_some_and(|facts| facts.contains_use(self.body.source.child(source))) =>
            {
                Rvalue::AssociatedConstant(def, self.body.source.child(source))
            }
            Kind::Const => Rvalue::Constant(def),
            Kind::Generic => match self.instance {
                Some(instance) => instance.constant(def)?.into(),
                None => Rvalue::ConstParameter(def),
            },
            _ => {
                let place = match self.captured_place(source) {
                    Some(captured) => captured,
                    None => {
                        if self.typed.loan_profile {
                            self.definition_place(def)?
                        } else {
                            self.place(source, def)?
                        }
                    }
                };
                Rvalue::Read(place, self.read_kind(ty))
            }
        })
    }

    fn expression(&mut self, source: NodeId, discarded: bool) -> BuildResult<()> {
        self.value = None;
        self.place = None;
        if self.current.is_none() || !self.active(source) {
            return Ok(());
        }
        if self.enter_generator_root(source, discarded) {
            return Ok(());
        }
        if let Some(adjustment) = self.scratch.facts.adjustments(source) {
            let mut cursor = Some(adjustment);
            if let Some((
                Adjustment::Dereference | Adjustment::DerefCall(_) | Adjustment::Reborrow(..),
                _,
            )) = self.scratch.facts.next_adjustment(self.typed, &mut cursor)
                && let Some(place) = self.place_expression(source)
            {
                self.push(Task::AdjustPlace(source, adjustment));
                if let Some((place, _, _)) =
                    self.captured_adjustment(source, AdjustmentPath::Reborrow)
                {
                    self.place = Some(place);
                } else {
                    self.prepare_place(source, place)?;
                }
                return Ok(());
            }
            self.push(Task::Adjust(source, adjustment));
        }

        match self.syntax(source) {
            Syntax::Literal(literal) => {
                let kind = self
                    .scratch
                    .facts
                    .scalar(source)
                    .map_or(Rvalue::TextLiteral(literal), Rvalue::Scalar);
                self.eval(source, self.ty(source), kind);
            }
            Syntax::Path(..) | Syntax::Qualified(..)
                if let Some(scalar) = self.scratch.facts.scalar(source) =>
            {
                self.eval(source, self.ty(source), Rvalue::Scalar(scalar));
            }
            // The type view records a unit constructor as an operation
            // in the same fact slot otherwise used for its binding.
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                if let Some(Operation::Aggregate(AggregateOp::Constructor(variant))) =
                    self.scratch.facts.operation_at(self.typed, source) =>
            {
                self.eval(source, self.ty(source), Rvalue::Variant(variant));
            }
            Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..) => {
                let def = self
                    .scratch
                    .facts
                    .definition(source)
                    .ok_or(Missing("resolved definition"))?;
                let ty = self.ty(source);
                let kind = self.binding_value(source, def, ty)?;
                self.eval(source, ty, kind);
                if ty == NEVER {
                    self.terminate(source, Terminator::Unreachable);
                }
            }
            Syntax::Group(inner) | Syntax::Attributed(_, _, inner) | Syntax::Label(_, inner) => {
                if matches!(self.syntax(source), Syntax::Label(..))
                    && let Syntax::Block(_, children, tail) = self.syntax(inner)
                {
                    self.labeled_block(inner, children, tail, discarded);
                } else {
                    self.eval_value(inner, discarded);
                }
            }
            Syntax::Tuple(_) if self.ty(source) == UNIT => self.unit(source),
            Syntax::EmptyStatement => self.unit(source),
            Syntax::Array(children)
            | Syntax::Tuple(children)
            | Syntax::Struct(_, children, None) => {
                self.push(Task::AggregateFields {
                    source,
                    children,
                    next: 0,
                    saved: None,
                    first: output_index(self.scratch.fields.len())?,
                    rest: None,
                });
            }
            Syntax::Struct(_, children, rest) => {
                self.push(Task::AggregateFields {
                    source,
                    children,
                    next: 0,
                    saved: None,
                    first: output_index(self.scratch.fields.len())?,
                    rest,
                });
            }
            Syntax::Repeat(operand, _) => {
                if matches!(
                    self.scratch.facts.operation_at(self.typed, source),
                    Some(Operation::ConstantRepeat)
                ) && matches!(
                    self.typed.types.get(self.ty(source)),
                    Shape::Array(_, [0, 0])
                ) {
                    self.make_aggregate(source, self.ty(source), None, self.scratch.fields.len())?;
                } else {
                    self.push(Task::Repeat(source));
                    self.push(Task::Eval(operand));
                }
            }
            Syntax::Range(_, Some(start), Some(end)) => {
                self.push(Task::RangeStart(source, end));
                self.push(Task::Eval(start));
            }
            Syntax::Range(_, Some(endpoint), None) | Syntax::Range(_, None, Some(endpoint)) => {
                self.push(Task::RangeEnd(
                    source,
                    output_index(self.scratch.fields.len())?,
                ));
                self.push(Task::Eval(endpoint));
            }
            Syntax::Range(_, None, None) => {
                let (ty, variant) = self.range_constructor(source);
                self.make_aggregate(source, ty, Some(variant), self.scratch.fields.len())?;
            }
            Syntax::Field(..) | Syntax::Index(..) => self.project_aggregate(source, true),
            syntax @ (Syntax::StreamingStore(..)
            | Syntax::StreamingLoad(..)
            | Syntax::AssemblyAssignment(..)
            | Syntax::AssemblyOutputs(..)
            | Syntax::CpuId(..)
            | Syntax::DivideWide(..)
            | Syntax::MemoryAssembly(..)
            | Syntax::InlineAssembly(..)
            | Syntax::FloatAssembly(..)
            | Syntax::ScalarAssembly(..)
            | Syntax::MaskedAssembly(..)
            | Syntax::GlobalAssembly(..)
            | Syntax::NakedAssembly(..)) => self.begin_assembly(source, syntax)?,
            Syntax::LayoutOffset(owner, _) => self.layout_offset(source, owner)?,
            Syntax::Block(crate::syntax::BlockFlavor::Const, ..)
                if !(self.root.expand_inline && source == self.body.source.node)
                    && self
                        .typed
                        .inline_constants
                        .as_ref()
                        .is_some_and(|constants| {
                            constants.contains_key(&self.body.source.child(source))
                        }) =>
            {
                self.eval(
                    source,
                    self.ty(source),
                    Rvalue::InlineConstant(self.body.source.child(source)),
                );
            }
            Syntax::Block(
                crate::syntax::BlockFlavor::Gen
                | crate::syntax::BlockFlavor::GenMove
                | crate::syntax::BlockFlavor::Async
                | crate::syntax::BlockFlavor::AsyncMove,
                ..,
            ) => {
                self.form_generator(source)?;
            }
            Syntax::Closure { .. }
                if matches!(self.typed.types.get(self.ty(source)), Shape::Coroutine(..)) =>
            {
                self.form_generator(source)?;
            }
            Syntax::Expansion(children, tail) | Syntax::Block(_, children, tail) => {
                self.begin_block(source, children, tail, discarded);
            }
            Syntax::Statement(inner, _) => {
                if self.active(inner) {
                    self.push(Task::Unit(source));
                    self.push(Task::EvalDiscarded(inner));
                }
            }
            Syntax::Item(..) => {}
            Syntax::Let { pattern, value, .. } => self.local_statement(source, pattern, value)?,
            Syntax::Unary(UnaryOp::Borrow | UnaryOp::BorrowMut, operand) => {
                let Operation::Borrow(mutable) = self.operation(source) else {
                    unreachable!()
                };
                self.push(Task::Borrow(source, BorrowKind::new(mutable)));
                if let Some(place) = self.direct_guard_borrow(operand) {
                    self.place = Some(place);
                } else {
                    self.push(Task::EvalPlace(operand));
                }
            }
            Syntax::Unary(UnaryOp::RawConst | UnaryOp::RawMut, operand) => {
                self.raw_address(source, operand);
            }
            Syntax::Unary(UnaryOp::Deref, operand) => self.dereference(source, operand, true),
            Syntax::Unary(UnaryOp::Await, operand) => {
                self.push(Task::Await(source));
                self.push(Task::Eval(operand));
            }
            Syntax::Unary(_, operand) => {
                if self.begin_operator_call(source, operand, None, false) {
                    return Ok(());
                }
                self.push(Task::Unary(source));
                self.push(Task::Eval(operand));
            }
            Syntax::Binary(operator, left, right) => {
                let op = operator.kind;
                if op.precedence() == crate::syntax::COMPARISON
                    && self.begin_comparison_call(source, left, right)
                    || self.begin_operator_call(
                        source,
                        left,
                        Some(right),
                        op.precedence() == ASSIGNMENT,
                    )
                {
                    return Ok(());
                }
                if op.precedence() == ASSIGNMENT {
                    match self.operation(source) {
                        Operation::AssignProject(..) => {
                            self.push(Task::AssignBase(source, left));
                            self.push(Task::Eval(right));
                        }
                        Operation::CompoundCall(..) => {
                            self.push(Task::CompoundPlace(source, left));
                            self.push(Task::Eval(right));
                        }
                        _ => {
                            self.push(Task::Assign(source));
                            self.push(Task::Eval(right));
                        }
                    }
                } else if matches!(op, BinaryOp::And | BinaryOp::Or) {
                    let (join, blocks) = self.fork(source, false);
                    self.push(Task::Logical {
                        join,
                        blocks,
                        right,
                        op,
                    });
                    self.eval_scoped_value(left, false);
                } else {
                    self.push(Task::PairLeft(source, right));
                    self.push(Task::Eval(left));
                }
            }
            Syntax::Cast(inner, _) => {
                self.push(Task::Cast(source));
                self.push(Task::Eval(inner));
            }
            Syntax::Closure { .. } => self.form_closure(source)?,
            Syntax::ConstClosure(closure) => self.push(Task::Eval(closure)),
            Syntax::Call(callee, children) => self.begin_call(source, callee, children),
            Syntax::MethodCall(receiver, _, arguments)
            | Syntax::GenericMethodCall(receiver, _, arguments) => {
                self.begin_method_call(source, receiver, arguments);
            }
            Syntax::If(condition, then, otherwise) => {
                let (join, blocks) = self.fork(source, discarded);
                if self.is_chain(condition) {
                    let arms = [
                        self::Arm::Expr(then),
                        otherwise.map_or(self::Arm::Empty, self::Arm::Expr),
                    ];
                    self.if_let(condition, join, blocks, arms);
                    return Ok(());
                }
                self.push(Task::If {
                    join,
                    blocks,
                    then,
                    otherwise,
                });
                self.eval_condition(source, condition, blocks);
            }
            Syntax::Match(subject, _) => {
                self.push(Task::MatchStart(source, discarded));
                self.eval_pattern_subject(subject);
            }
            Syntax::Loop(body) => self.loop_expr(source, None, body, discarded),
            Syntax::While(condition, body) => self.loop_expr(source, Some(condition), body, true),
            Syntax::For(_, value, body) => {
                self.push(Task::ForInit(
                    source,
                    body,
                    self.scratch.storage.len(),
                    discarded,
                ));
                self.push(Task::Eval(value));
            }
            Syntax::Break(_, value) => {
                let target = self.target(source);
                self.push(Task::Break(source, target));
                if let Some(value) = value {
                    if target.discarded {
                        self.push(Task::EvalDiscarded(value));
                    } else if self.typed.loan_profile
                        && target.merge.is_some()
                        && self.typed.types.has_regions(self.ty(value))
                    {
                        self.eval_temporary_scope(value, value, true, false);
                    } else {
                        self.push(Task::Eval(value));
                    }
                }
            }
            Syntax::Continue(_) => {
                let target = self.target(source);
                self.end_storage(target.scope, source);
                self.terminate(
                    source,
                    Terminator::Jump(target.header.ok_or(Missing("loop header"))?),
                );
            }
            Syntax::Yield(value) => self.begin_yield(source, value),
            Syntax::Return(value) => {
                self.push(Task::Return(source));
                if let Some(value) = value {
                    self.push(Task::Eval(value));
                } else {
                    self.unit(source);
                }
            }
            _ => unreachable!("untyped expression reached body construction at {source}"),
        }
        Ok(())
    }

    fn local_statement(
        &mut self,
        source: NodeId,
        pattern: NodeId,
        value: Option<NodeId>,
    ) -> BuildResult<()> {
        if self.typed.closure_mentions.is_some()
            && matches!(
                self.scratch.facts.operation_at(self.typed, source),
                Some(Operation::ClosureMention)
            )
        {
            self.unit(source);
            return Ok(());
        }
        if let Some(condition) = self
            .typed
            .patterns
            .condition_at(self.body.source.child(source))
        {
            let scope = self
                .scratch
                .let_else_scope
                .take()
                .filter(|&(statement, _)| statement == source)
                .map_or(self.scratch.storage.len(), |(_, scope)| scope);
            self.push(Task::LetElse(
                source,
                condition.pattern,
                condition
                    .otherwise
                    .ok_or(Missing("alternative branch"))?
                    .node,
                scope,
            ));
            self.eval_pattern_subject(condition.input.node);
            return Ok(());
        }
        if let Some(selected) = self.typed.patterns.root(self.body.source.child(pattern)) {
            self.push(Task::SelectedBind(source, selected, value.is_some()));
            if let Some(value) = value {
                self.eval_pattern_subject(value);
            }
            return Ok(());
        }
        let pattern = self.pattern(pattern);
        self.push(Task::Bind(source, pattern));
        if let Some(value) = value {
            if matches!(self.syntax(pattern), Syntax::Wildcard)
                && !self.wildcard_reborrows(value)
                && let Some(place) = self.place_expression(value)
            {
                self.value = None;
                if self.typed.loan_profile {
                    self.push(Task::Mention(value));
                }
                self.prepare_place(value, place)?;
            } else {
                self.push(Task::Eval(value));
            }
        }
        Ok(())
    }

    fn fork(&mut self, source: NodeId, discarded: bool) -> (Join, [BlockId; 2]) {
        let merge = self.merge(source);
        let blocks = [self.block(source), self.block(source)];
        let end = self.block(source);
        (self.join(source, end, merge, discarded), blocks)
    }

    fn dereference(&mut self, source: NodeId, operand: NodeId, read: bool) {
        if let Some(place) = self.captured_place(source) {
            if read {
                self.read(source, self.ty(source), place);
            } else {
                self.place = Some(place);
            }
            return;
        }
        if self.ty(operand) == NEVER {
            self.push(Task::Eval(operand));
            return;
        }
        match self.operation(source) {
            Operation::Dereference(ty) => {
                self.push(Task::Dereference(source, ty, read));
                self.push(Task::EvalPlace(operand));
            }
            Operation::DerefCall(_) => {
                self.push(Task::Field(source, self.ty(operand), read));
                if self
                    .captured_adjustment(source, AdjustmentPath::Receiver)
                    .is_none()
                {
                    self.push(Task::EvalPlace(operand));
                }
            }
            _ => unreachable!(),
        }
    }

    fn eval_place(&mut self, source: NodeId) -> BuildResult<()> {
        self.value = None;
        self.place = None;
        let promoted = self
            .typed
            .contracts
            .promoted
            .contains(&self.body.source.child(source));
        if promoted {
            self.push(Task::PromotePlace(source));
        }
        if let Some(place) = self.place_expression(source) {
            self.prepare_place(source, place)?;
        } else {
            self.push(Task::AsPlace(source, promoted));
            self.push(Task::Eval(source));
        }
        Ok(())
    }

    fn branch_value(&mut self, source: NodeId, blocks: [BlockId; 2], scope: usize) {
        self.end_scope(scope, source);
        if let Some(condition) = self.value {
            self.terminate(source, Terminator::Branch(condition, blocks[0], blocks[1]));
        }
    }

    fn branch_arms(&mut self, mut join: Join, blocks: [BlockId; 2], arms: [Arm; 2]) {
        self.push(Task::FinishJoin(join));
        let destinations = arms.map(|arm| match arm {
            Arm::Expr(value) => self.branch_destination(&mut join, value),
            _ => join,
        });
        for ((block, arm), join) in blocks.into_iter().zip(arms).zip(destinations).rev() {
            self.push(Task::Arm { block, arm, join });
        }
    }

    fn branch_destination(&self, join: &mut Join, value: NodeId) -> Join {
        let current = *join;
        if join.discarded
            && self.typed.loan_profile
            && self.active(value)
            && matches!(self.typed.types.get(self.ty(value)), Shape::Reference(..))
        {
            // Once an arm supplies the reference type for the join, later
            // arms may read their result to coerce it to that type.
            join.discarded = false;
        }
        current
    }

    fn eval_condition(&mut self, source: NodeId, condition: NodeId, blocks: [BlockId; 2]) {
        if self.scratch.facts.predicate_edges(self.typed, source) {
            self.push(Task::Predicate {
                entry: None,
                source: condition,
                blocks,
            });
        } else {
            self.eval_scoped_value(condition, false);
        }
    }

    fn predicate(&mut self, mut source: NodeId, mut blocks: [BlockId; 2]) {
        while self.current.is_some() && self.active(source) {
            match self.syntax(source) {
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => source = inner,
                Syntax::Expansion(children, Some(inner))
                    if self.arena.children(children).len() == 0 =>
                {
                    source = inner;
                }
                Syntax::Unary(UnaryOp::Not, inner) => {
                    blocks.swap(0, 1);
                    source = inner;
                }
                Syntax::Binary(op, left, right)
                    if matches!(op.kind, BinaryOp::And | BinaryOp::Or) =>
                {
                    let next = self.block(right);
                    let mut left_blocks = blocks;
                    left_blocks[usize::from(op.kind == BinaryOp::Or)] = next;
                    self.push(Task::Predicate {
                        entry: Some(next),
                        source: right,
                        blocks,
                    });
                    source = left;
                    blocks = left_blocks;
                }
                _ => {
                    self.push(Task::BranchValue(
                        source,
                        blocks,
                        self.scratch.storage.len(),
                    ));
                    self.eval_scoped_value(source, false);
                    return;
                }
            }
        }
    }

    fn target(&self, transfer: NodeId) -> Target {
        self.scratch.targets[&self.scratch.facts.target(transfer)]
    }

    fn finish_break(&mut self, source: NodeId, target: Target) {
        if self.can_unwind_drops() {
            self.end_storage(target.scope, source);
        }
        if let (Some(local), Some(value)) = (target.merge, self.value) {
            self.emit(source, Instruction::Store(Place::Local(local), value));
        }
        if !self.can_unwind_drops() {
            self.end_storage(target.scope, source);
        }
        self.terminate(source, Terminator::Jump(target.exit));
    }

    fn loop_expr(
        &mut self,
        source: NodeId,
        condition: Option<NodeId>,
        body: NodeId,
        discarded: bool,
    ) {
        let merge = self.merge(source);
        let header = self.block(source);
        let chain_body = condition
            .filter(|&node| self.is_chain(node))
            .map(|_| self.block(source));
        let exit = self.block(source);
        if self.root.generator {
            self.scratch.generator_loop_exits.push((exit, header));
        }
        let target = Target {
            exit,
            header: Some(header),
            merge,
            scope: self.scratch.storage.len(),
            discarded,
        };
        self.scratch.targets.insert(source, target);
        self.terminate(source, Terminator::Jump(header));
        self.enter(header);
        self.push(Task::EndTarget(source, target));
        self.push(Task::LoopBack(source, target));
        if let Some(condition) = condition {
            let body_block = chain_body.unwrap_or_else(|| self.block(source));
            let chain = chain_body.is_some();
            self.push(Task::LoopCondition(source, body, body_block, target, chain));
            if chain {
                self.push_chain(condition, [body_block, target.exit], target.scope, true);
            } else {
                self.eval_condition(source, condition, [body_block, target.exit]);
            }
        } else {
            self.eval_scoped_value(body, false);
        }
    }

    fn labeled_block(
        &mut self,
        source: NodeId,
        children: Children,
        tail: Option<NodeId>,
        discarded: bool,
    ) {
        let merge = self.merge(source);
        let exit = self.block(source);
        let join = self.join(source, exit, merge, discarded);
        let target = Target {
            exit,
            header: None,
            merge,
            scope: join.scope,
            discarded,
        };
        self.scratch.targets.insert(source, target);
        self.push(Task::EndTarget(source, target));
        self.push(Task::FinishArm(join));
        if let Some(adjustment) = self.scratch.facts.adjustments(source) {
            self.push(Task::Adjust(source, adjustment));
        }
        self.push(Task::Statements {
            source,
            children,
            next: 0,
            tail,
            scope: Some(join.scope),
            discarded,
        });
    }

    fn aggregate_fields(
        &mut self,
        source: NodeId,
        children: Children,
        mut next: u32,
        saved: Option<u32>,
        first: u32,
        rest: Option<NodeId>,
    ) -> BuildResult<()> {
        if self.current.is_none() {
            self.finish_fields(source, first, false);
            return Ok(());
        }
        let completed = if let Some(field) = saved {
            let value = self.value.ok_or(Missing("aggregate field value"))?;
            self.scratch.fields.push((field, value));
            Some(value)
        } else {
            None
        };
        while let Some(node) = self.arena.child_at(children, next as usize) {
            let ordinal = output_index(self.scratch.fields.len())? - first;
            next += 1;
            let Some(node) = self.graph.unwrapped(self.body.source.child(node)) else {
                continue;
            };
            let (field, operand) = if let Syntax::FieldInit(_, value) = self.syntax(node.node) {
                let Operation::Aggregate(AggregateOp::Field(field)) = self.operation(node.node)
                else {
                    unreachable!()
                };
                (field, value)
            } else {
                (ordinal, node.node)
            };
            if let Some(value) = completed {
                self.hold_for_transfer(source, value);
            }
            self.push(Task::AggregateFields {
                source,
                children,
                next,
                saved: Some(field),
                first,
                rest,
            });
            self.push(Task::Eval(operand));
            return Ok(());
        }
        let rest = rest.filter(|&base| !self.elides_capture_place(base));
        self.push(Task::AggregateFinish(source, first, rest.is_some()));
        if let Some(base) = rest {
            if let Some(value) = completed {
                self.hold_for_transfer(source, value);
            }
            if self.captured_update_fields(source).is_none() {
                self.push(Task::EvalPlace(base));
            }
        }
        Ok(())
    }

    fn aggregate_finish(&mut self, source: NodeId, first: u32, has_base: bool) -> BuildResult<()> {
        if self.current.is_some() {
            let variant = if matches!(self.syntax(source), Syntax::Struct(..)) {
                let Operation::Aggregate(AggregateOp::Constructor(id)) = self.operation(source)
                else {
                    unreachable!()
                };
                Some(id)
            } else {
                None
            };
            let ty = self.ty(source);
            if let Some(variant) = variant
                && has_base
                && !self.read_captured_update_fields(source, ty)
            {
                self.inherited_fields(
                    source,
                    ty,
                    variant,
                    first,
                    self.place.ok_or(Missing("lowered place"))?,
                );
            }
            self.make_aggregate(source, ty, variant, first as usize)?;
        }
        self.finish_fields(source, first, self.current.is_some());
        Ok(())
    }

    fn finish_fields(&mut self, source: NodeId, first: u32, transferred: bool) {
        if !self.scratch.pending_transfers.is_empty() {
            for index in first as usize..self.scratch.fields.len() {
                let value = self.scratch.fields[index].1;
                self.finish_transfer(source, value, transferred);
            }
        }
        self.scratch.fields.truncate(first as usize);
    }

    fn inherited_fields(
        &mut self,
        source: NodeId,
        owner: TypeId,
        variant: u32,
        first: u32,
        base: Place,
    ) {
        let fields = self.typed.aggregates.variants[variant as usize]
            .fields
            .clone();
        let supplied = &self.scratch.fields[first as usize..];
        if fields.len() == supplied.len() {
            return;
        }
        self.scratch.supplied_fields.clear();
        self.scratch.supplied_fields.resize(fields.len(), false);
        for &(field, _) in supplied {
            self.scratch.supplied_fields[(field - fields.start) as usize] = true;
        }
        for (ordinal, field) in fields.enumerate() {
            if !self.scratch.supplied_fields[ordinal] {
                let ty = self.typed.aggregates.field_type(owner, field);
                // This field can derive its address directly from the
                // evaluated update base. It needs no extra project effect.
                let projection = self.projection(
                    base,
                    ty,
                    ProjectionKind::Field {
                        owner,
                        selection: AggregateOp::Field(field),
                    },
                );
                let value = self.read(source, ty, Place::Projection(projection));
                self.scratch.fields.push((field, value));
            }
        }
    }

    fn make_aggregate(
        &mut self,
        source: NodeId,
        ty: TypeId,
        variant: Option<u32>,
        first: usize,
    ) -> BuildResult<()> {
        let start = output_index(self.model.fields.len())?;
        self.model
            .fields
            .extend_from_slice(&self.scratch.fields[first..]);
        let end = output_index(self.model.fields.len())?;
        let id = output_index(self.model.aggregates.len())?;
        self.model.aggregates.push(AggregateValue {
            variant,
            fields: start..end,
        });
        self.eval(source, ty, Rvalue::Aggregate(id));
        Ok(())
    }

    fn eval_full_expression(&mut self, source: NodeId) {
        self.eval_temporary_scope(source, source, false, false);
    }

    fn eval_temporary_scope(
        &mut self,
        source: NodeId,
        scope_source: NodeId,
        block_tail: bool,
        discarded: bool,
    ) {
        if (self.model.plan_destruction || self.typed.loan_profile || self.arena.has_super_let)
            && let Syntax::Let {
                super_let,
                pattern,
                value: Some(value),
                otherwise,
                ..
            } = self.syntax(self.pattern(source))
        {
            if self.model.plan_destruction && otherwise.is_some() {
                self.scratch.let_else_scope =
                    Some((self.pattern(source), self.scratch.storage.len()));
            }
            if !super_let
                && (self.arena.has_super_let
                    || self.model.plan_destruction
                    || self.typed.types.has_regions(self.ty(value)))
            {
                self.extend_temporary_places(value, pattern);
            }
        }
        if self.typed.loan_profile {
            self.push(Task::EndCallTemporaries(
                self.scratch.call_temporaries.len(),
                self.block_tail,
            ));
            self.block_tail = block_tail;
        }
        // Tasks run in reverse. A short-lived destructor can read
        // an operand it borrowed while evaluating this expression.
        // Retire these borrows only after the short drops have run.
        if self.model.plan_destruction {
            self.push(Task::EndShortDrops(source, self.scratch.short_drops.len()));
        }
        self.eval_scoped_value_at(source, scope_source, discarded);
    }

    fn eval_value(&mut self, source: NodeId, discarded: bool) {
        self.push(if discarded {
            Task::EvalDiscarded(source)
        } else {
            Task::Eval(source)
        });
    }

    fn start_projected_assignment(&mut self, source: NodeId, left: NodeId) -> BuildResult<()> {
        let right = self.value.ok_or(Missing("lowered expression value"))?;
        let held = self.hold_value(source, right);
        self.push(Task::AssignProject(source, right, held));
        self.push(Task::EvalPlace(left));
        Ok(())
    }

    fn assign_projection(
        &mut self,
        source: NodeId,
        right: ValueId,
        held: Option<LocalId>,
    ) -> BuildResult<()> {
        let Operation::AssignProject(op, ty, _) = self.operation(source) else {
            unreachable!()
        };
        let place = self.place.ok_or(Missing("lowered place"))?;
        match self.model.place_root(&self.body, place) {
            Some(Place::Local(local)) => {
                self.model.locals[self.body.locals.first() + local.index()].assigned = true;
            }
            Some(Place::Static(_)) => self.body.flags |= Body::MOVES,
            _ => {}
        }
        let value = if op == BinaryOp::Assign {
            right
        } else {
            let left = self.read(source, ty, place);
            self.eval(
                source,
                ty,
                Rvalue::Binary(op.compound_operator(), left, right),
            )
        };
        self.replace_storage(source, place, value, held);
        self.unit(source);
        Ok(())
    }

    fn begin_block(
        &mut self,
        source: NodeId,
        children: Children,
        tail: Option<NodeId>,
        discarded: bool,
    ) {
        use crate::syntax::BlockFlavor;
        let scope = match self.syntax(source) {
            Syntax::Block(BlockFlavor::AssemblyUnreachable, ..) => {
                self.terminate(source, Terminator::Unreachable);
                return;
            }
            Syntax::Block(..) if source != self.body.source.node || self.before_2024(source) => {
                Some(self.scratch.storage.len())
            }
            _ => None,
        };
        self.push(Task::Statements {
            source,
            children,
            next: 0,
            tail,
            scope,
            discarded,
        });
    }

    fn evaluate_statements(
        &mut self,
        source: NodeId,
        children: Children,
        mut next: usize,
        tail: Option<NodeId>,
        scope: Option<usize>,
        discarded: bool,
    ) {
        while self.current.is_some() {
            if let Some(child) = self.arena.child_at(children, next) {
                next += 1;
                if self.active(child) {
                    self.push(Task::Statements {
                        source,
                        children,
                        next,
                        tail,
                        scope,
                        discarded,
                    });
                    if self.arena.has_super_let
                        && matches!(
                            self.syntax(self.pattern(child)),
                            Syntax::Let {
                                super_let: true,
                                ..
                            }
                        )
                    {
                        self.push(Task::Eval(child));
                    } else {
                        self.eval_temporary_scope(child, source, false, false);
                    }
                    return;
                }
            } else {
                let tail = tail.filter(|&tail| self.active(tail));
                let legacy = scope.is_some() && tail.is_some() && self.before_2024(source);
                if let Some(scope) = scope {
                    let end = if legacy && self.model.plan_destruction {
                        let previous = self.legacy_tail_scope;
                        if self.model.native_calls && previous.is_none() {
                            self.legacy_tail_scope = self.scratch.storage.get(scope).copied();
                        }
                        Task::EndLegacyTail(
                            source,
                            scope,
                            self.scratch.storage.len(),
                            self.scratch.short_drops.len(),
                            previous,
                        )
                    } else {
                        Task::EndBlockExpression(source, scope)
                    };
                    self.push(end);
                }
                if let Some(tail) = tail {
                    if legacy {
                        self.eval_value(tail, discarded);
                    } else if matches!(self.syntax(source), Syntax::Block(..)) {
                        self.eval_temporary_scope(tail, source, !discarded, discarded);
                    } else if self.block_tail {
                        // Expansion nodes have no independent temporary scope.
                        self.eval_value(tail, discarded);
                    } else {
                        self.eval_temporary_scope(tail, source, false, discarded);
                    }
                } else {
                    self.unit(source);
                }
                return;
            }
        }
        if let Some(scope) = scope {
            self.end_scope(scope, source);
        }
    }

    fn evaluated_pair(&mut self, source: NodeId, left: ValueId) -> BuildResult<()> {
        let right = self.value.ok_or(Missing("lowered expression value"))?;
        let kind = match self.syntax(source) {
            Syntax::StreamingStore(op, _, address_first) => {
                let (address, input) = if address_first {
                    (left, right)
                } else {
                    (right, left)
                };
                Rvalue::StreamingStore(op, address, input)
            }
            Syntax::ScalarAssembly(op, _, invert) => {
                let inputs = if invert { [right, left] } else { [left, right] };
                Rvalue::ScalarAssembly(op, inputs.map(Some))
            }
            Syntax::CpuId(_, reverse) => {
                let (leaf, subleaf) = if reverse {
                    (right, left)
                } else {
                    (left, right)
                };
                Rvalue::CpuId(leaf, subleaf)
            }
            _ => {
                let Operation::Binary(op, _, _) = self.operation(source) else {
                    unreachable!()
                };
                Rvalue::Binary(op, left, right)
            }
        };
        self.eval(source, self.ty(source), kind);
        Ok(())
    }

    fn layout_offset(&mut self, source: NodeId, owner: NodeId) -> BuildResult<()> {
        let steps = &self
            .typed
            .layout_offsets
            .as_ref()
            .ok_or(Missing("layout offset table"))?[&self.body.source.child(source)];
        let start = self.model.extend_offset_steps(steps)?;
        self.eval(
            source,
            self.ty(source),
            Rvalue::LayoutOffset(self.ty(owner), start, output_index(steps.len())?),
        );
        Ok(())
    }

    fn finish_named_assignment(&mut self, source: NodeId, right: ValueId) -> BuildResult<()> {
        let Operation::Assign(def, op, ty, _) = self.operation(source) else {
            unreachable!()
        };
        let (Syntax::Binary(_, left, _) | Syntax::AssemblyAssignment(left, _)) =
            self.syntax(source)
        else {
            return Err(Missing("assignment target"));
        };
        let place = match self.captured_place(left) {
            Some(captured) => captured,
            None => self.place(source, def)?,
        };
        if let Place::Local(local) = place {
            self.model.locals[self.body.locals.first() + local.index()].assigned = true;
        } else {
            self.body.flags |= Body::MOVES;
        }
        let value = if op == BinaryOp::Assign {
            right
        } else {
            let left = self.read(source, ty, place);
            self.eval(
                source,
                ty,
                Rvalue::Binary(op.compound_operator(), left, right),
            )
        };
        self.replace_storage(source, place, value, None);
        Ok(())
    }

    fn step(&mut self, task: Task) -> BuildResult<()> {
        match task {
            Task::Yield(source) => self.suspend_yield(source)?,
            Task::Await(source) => self.lower_await(source)?,
            Task::Eval(source) => self.expression(source, false)?,
            Task::EvalDiscarded(source) => self.expression(source, true)?,
            Task::EndScope(source, scope) => self.end_scope(scope, source),
            Task::EndBlockExpression(source, scope) => self.end_block_expression(scope, source),
            Task::EndSuperScope(source, start, end, previous) => {
                self.end_super_scope(source, start, end);
                self.scratch.super_cleanup.current = previous;
            }
            Task::RestoreSuperScope(previous) => self.scratch.super_cleanup.current = previous,
            Task::EndLegacyTail(source, scope, tail, short, previous) => {
                self.end_legacy_tail(source, scope, tail, short);
                self.legacy_tail_scope = previous;
            }
            Task::RestoreLegacyTailScope(scope) => self.legacy_tail_scope = Some(scope),
            Task::EndShortDrops(source, start) => self.end_short_drops(source, start)?,
            Task::EndCallTemporaries(start, outer_tail) => {
                self.end_call_temporaries(start)?;
                self.block_tail = outer_tail;
            }
            Task::Statements {
                source,
                children,
                next,
                tail,
                scope,
                discarded,
            } => self.evaluate_statements(source, children, next, tail, scope, discarded),
            Task::MatchNext(id, fail, continuation) => self.match_next(id, fail, continuation)?,
            Task::Chain {
                entry,
                source,
                target,
            } => {
                if let Some(entry) = entry {
                    self.enter(entry);
                }
                self.chain(source, target);
            }
            Task::ChainValue(source, target, scope) => self.chain_value(source, target, scope),
            Task::ChainPattern(source, pattern, target) => {
                self.chain_pattern(source, pattern, target)?;
            }
            Task::LetElse(source, pattern, otherwise, scope) => {
                self.let_else(source, pattern, otherwise, scope)?;
            }
            Task::LetElseResume(source, next, saved) => {
                self.scratch
                    .storage
                    .extend(self.scratch.saved_storage.drain(saved..));
                self.enter(next);
                self.unit(source);
            }
            Task::MatchGuard(guard, targets, release) => {
                self.branch_on_guard(guard, targets, release);
            }
            Task::GuardSuccess(success) => self.guard_success(&success)?,
            Task::GuardFailure(source, no, failed, release) => {
                self.guard_failure(source, no, failed, release);
            }
            Task::AggregateFields {
                source,
                children,
                next,
                saved,
                first,
                rest,
            } => self.aggregate_fields(source, children, next, saved, first, rest)?,
            Task::AggregateFinish(source, first, has_base) => {
                self.aggregate_finish(source, first, has_base)?;
            }
            Task::MethodReceiver {
                source,
                receiver,
                children,
                callee,
            } => {
                self.method_receiver(source, receiver, children, callee)?;
            }
            Task::CallArgs(args) => self.call_args(&args)?,
            Task::If {
                join,
                blocks,
                then,
                otherwise,
            } => {
                self.branch_value(join.source, blocks, join.scope);
                self.branch_arms(
                    join,
                    blocks,
                    [Arm::Expr(then), otherwise.map_or(Arm::Empty, Arm::Expr)],
                );
            }
            Task::LegacyIfLet(join, blocks, pattern, arms) => {
                self.legacy_if_let(join, blocks, pattern, arms)?;
            }
            Task::Predicate {
                entry,
                source,
                blocks,
            } => {
                if let Some(entry) = entry {
                    self.enter(entry);
                }
                self.predicate(source, blocks);
            }
            Task::BranchValue(source, blocks, scope) => self.branch_value(source, blocks, scope),
            Task::Logical {
                join,
                blocks,
                right,
                op,
            } => {
                if let Some(left) = self.value {
                    let (yes, no) = (Arm::Expr(right), Arm::Forward(left));
                    let arms = if op == BinaryOp::And {
                        [yes, no]
                    } else {
                        [no, yes]
                    };
                    self.branch_value(join.source, blocks, join.scope);
                    self.branch_arms(join, blocks, arms);
                } else {
                    self.end_scope(join.scope, join.source);
                }
            }
            Task::Arm { block, arm, join } => {
                self.enter(block);
                if self.current.is_some() {
                    self.push(Task::FinishArm(join));
                    match arm {
                        Arm::Expr(node) => self.eval_scoped_value(node, join.discarded),
                        Arm::Forward(value) => self.value = Some(value),
                        Arm::Empty => {}
                    }
                }
            }
            Task::FinishArm(join) => self.finish_arm(join),
            Task::FinishJoin(join) => self.finish_join(join),
            Task::LoopCondition(source, body, block, target, chain) => {
                if !chain {
                    self.branch_value(source, [block, target.exit], target.scope);
                }
                self.enter(block);
                self.eval_scoped_value(body, false);
            }
            Task::ForInit(source, body, base, discarded) => {
                self.for_init(source, body, base, discarded)?;
            }
            Task::RangeEnd(source, first) => self.range_end(source, first)?,
            Task::LoopBack(source, target) => {
                self.end_scope(target.scope, source);
                if self.current.is_some() {
                    self.terminate(
                        source,
                        Terminator::Jump(target.header.ok_or(Missing("loop header"))?),
                    );
                }
            }
            Task::EndTarget(source, target) => {
                self.scratch.targets.remove(&source);
                self.finish_join(Join {
                    source,
                    block: target.exit,
                    merge: target.merge,
                    discarded: target.discarded,
                    scope: target.scope,
                });
            }
            Task::Index(.., saved) if self.current.is_none() => {
                self.scratch.index_projections.truncate(saved);
            }
            _ if self.current.is_none() => {}
            Task::RangeStart(source, end) => self.range_start(source, end)?,
            Task::Break(source, target) => self.finish_break(source, target),
            Task::Return(source) => {
                if let Some(value) = self.value {
                    self.return_value(source, value);
                }
            }
            Task::Unit(source) => {
                if let Some(value) = self.value {
                    self.end_temporary(source, value);
                }
                self.unit(source);
            }
            Task::Adjust(source, adjustment) => self.adjust_from(source, adjustment, None)?,
            Task::AdjustPlace(source, adjustment) => {
                if let Some(place) = self.place.take() {
                    self.adjust_from(source, adjustment, Some(place))?;
                }
            }
            Task::EvalPlace(source) => self.eval_place(source)?,
            Task::AsPlace(source, promoted) => self.materialize_temporary(source, promoted),
            Task::PromotePlace(source) => {
                if let Some(Place::Temporary(id)) = self
                    .place
                    .and_then(|place| self.model.place_root(&self.body, place))
                {
                    // A promoted projection may be recognized after its
                    // base was registered for temporary storage.
                    self.model.temporary_ends.remove(&id);
                    self.model.promoted_temporaries.insert(
                        self.body.values.first() + id.index(),
                        PromotedTemporary::Local(self.body.source.child(source)),
                    );
                }
            }
            Task::Mention(source) => self.mention(source)?,
            Task::MatchStart(source, discarded) => self.match_start(source, discarded)?,
            Task::Field(source, owner, read) => self.field_projection(source, owner, read)?,
            Task::IndexBase(source, index, array, read, steps, range_receiver) => {
                self.index_base(source, index, array, read, steps, range_receiver)?;
            }
            Task::Index(source, base, array, read, saved) => {
                self.index_projection(source, base, array, read, saved)?;
            }
            Task::RangeIndex(source, receiver, reference, array, read) => {
                let index = self.value.ok_or(Missing("lowered expression value"))?;
                let base = self.project(source, Place::Temporary(receiver), reference);
                let kind = self.range_index(source, array, index);
                self.use_projected(source, base, kind, read);
            }
            Task::Repeat(source) => {
                let input = self.value.ok_or(Missing("lowered expression value"))?;
                let ty = self.ty(source);
                if matches!(self.typed.types.get(ty), Shape::Array(_, [0, 0])) {
                    self.end_temporary(source, input);
                }
                self.eval(source, ty, Rvalue::Repeat(input));
            }
            Task::AssignBase(source, left) => self.start_projected_assignment(source, left)?,
            Task::AssignProject(source, right, held) => {
                self.assign_projection(source, right, held)?;
            }
            Task::ComparisonOperand(source, borrow) => self.comparison_operand(source, borrow),
            Task::OperatorReceiver(source, borrow) => self.operator_receiver(source, borrow),
            Task::IndexCallReceiver(source, base, borrow, steps) => {
                self.index_call_receiver(source, base, borrow, steps)?;
            }
            Task::IndexCallResult(source, reference, read) => {
                self.index_call_result(source, reference, read);
            }
            Task::CompoundPlace(source, left) => self.compound_place(source, left)?,
            Task::CompoundCall(source, right) => self.compound_call(source, right)?,
            Task::Dereference(source, ty, read) => {
                let place = self.project(source, self.place.ok_or(Missing("lowered place"))?, ty);
                if read {
                    let ty = self.ty(source);
                    self.read(source, ty, place);
                    if ty == NEVER {
                        self.terminate(source, Terminator::Unreachable);
                    }
                } else {
                    self.place = Some(place);
                }
            }
            Task::Borrow(source, kind) => self.borrow_place(source, kind)?,
            Task::Readdress(source) => {
                self.eval(
                    source,
                    self.ty(source),
                    Rvalue::Cast(
                        Cast::RawPointer,
                        self.value.ok_or(Missing("lowered expression value"))?,
                    ),
                );
            }
            Task::CallOperand(source, callee, borrow, count) => {
                self.call_operand(source, callee, borrow, count)?;
            }
            Task::SelectedBind(source, pattern, initialized) => {
                if self.current.is_some() {
                    let place = self.place.take();
                    self.bind_selected(pattern, place, initialized)?;
                    self.unit(source);
                }
            }
            Task::Bind(source, pattern) => self.bind_local(source, pattern),
            Task::Unary(source) => {
                let Operation::Unary(op, _, literal) = self.operation(source) else {
                    unreachable!()
                };
                self.eval(
                    source,
                    self.ty(source),
                    Rvalue::Unary(
                        op,
                        self.value.ok_or(Missing("lowered expression value"))?,
                        literal,
                    ),
                );
            }
            Task::PairLeft(source, right) => {
                self.push(Task::PairRight(
                    source,
                    self.value.ok_or(Missing("lowered expression value"))?,
                ));
                self.push(Task::Eval(right));
            }
            Task::PairRight(source, left) => self.evaluated_pair(source, left)?,
            task @ (Task::StreamingLoad(..)
            | Task::UnaryScalarAssembly(..)
            | Task::AssemblyOutputs(..)
            | Task::InlineAssemblyWrites(..)
            | Task::AssemblyOperand(..)
            | Task::InlineAssemblyOperands(..)
            | Task::MemoryAssemblyOperand(..)) => self.assembly_step(&task)?,
            Task::Assign(source) => {
                self.finish_named_assignment(
                    source,
                    self.value.ok_or(Missing("lowered expression value"))?,
                )?;
                self.unit(source);
            }
            Task::Cast(source) => {
                let Operation::Cast(kind, from, ty) = self.operation(source) else {
                    unreachable!()
                };
                if matches!(kind, Cast::ReferenceUnsize | Cast::Identity) {
                    // The operand's checked representation is the result.
                    return Ok(());
                }
                if matches!(kind, Cast::EnumToInteger)
                    && let Shape::Aggregate(_, nominal, _, _) = self.typed.types.get(from)
                    && self.typed.aggregates.variants(nominal).is_empty()
                {
                    // The operand has evaluated, but an empty enum has no tag or value.
                    self.terminate(source, Terminator::Unreachable);
                } else {
                    self.eval(
                        source,
                        ty,
                        Rvalue::Cast(kind, self.value.ok_or(Missing("lowered expression value"))?),
                    );
                }
            }
        }
        Ok(())
    }

    fn mention(&mut self, source: NodeId) -> BuildResult<()> {
        let place = self.place.ok_or(Missing("lowered place"))?;
        let ty = self.ty(source);
        if matches!(place, Place::Static(_)) && self.typed.types.is_copy(ty) {
            self.read(source, ty, place);
            return Ok(());
        }
        if self.typed.types.has_regions(ty) {
            self.emit(source, Instruction::Mention(place));
        }
        if let Place::Projection(id) = place {
            let projection =
                &mut self.model.projections[self.body.projections.first() + id.index()];
            match &mut projection.kind {
                ProjectionKind::Field { .. } => self.emit(source, Instruction::Probe(place)),
                ProjectionKind::Dereference { usage, .. } => {
                    // Its Project point already checks the pointer operand.
                    *usage = DereferenceUse::Wildcard;
                }
                _ => {}
            }
        }
        Ok(())
    }
}

//! Iterative construction visits executable syntax once and consumes PA9 selections.
mod addresses;
mod aggregates;
mod assembly;
mod awaiting;
mod closures;
mod conditions;
mod constructors;
pub(super) use constructors::{finish_factory, finish_factory_block, finish_factory_through};
pub(crate) use constructors::{
    prepare_concrete as prepare_constructors, single_template as constructor_template,
};
pub(in crate::body) use drops::factory_values as factory_owned_values;
mod adjusted;
#[path = "build/site_inputs.rs"]
mod caller_sites;
mod decisions;
mod destructuring;
mod drops;
mod environments;
mod for_loops;
mod generators;
mod guards;
mod initializers;
mod inline_roots;
use initializers::body as initializer_body;
mod intrinsics;
mod invocations;
mod layout_offsets;
mod matches;
mod methods;
mod operators;
mod pattern_tests;
mod patterns;
mod place_paths;
mod references;
mod residual_edges;
mod retries;
mod storage;
pub mod templates;
mod unwind;
mod vararg;
use super::ir::{
    Action, Block, BlockId, Body, Local, LocalId, LocalKind, Owner, Place, Program, Rvalue,
    ScalarId, Statement, Terminator, Value, ValueId, ValueList,
};
use super::{scopes, storage::Range as ScopeRange};
use crate::support::hash::HashMap;
use crate::{
    lex::token::Punctuation as Op,
    resolve::{
        expansion::Report,
        model::{DefId, DefKind, Target},
        package::Error,
        unit::NodeKey,
    },
    sema::model::{AdjustmentKind, Declarations, NodeFacts, Operation, Scalar},
    syntax::ast::{BlockFlavor, Kind, List, NodeId},
    types::{Kind as Type, TypeId},
};

/// Construct function and initializer CFGs from the completed type-checking result.
///
/// # Errors
/// Diagnoses missing typed facts, exhausted identities and unsupported body forms.
pub fn build(report: &Report, facts: &Declarations) -> Result<Program, Error> {
    facts
        .generics
        .require_concrete_bodies(report, &facts.functions)?;
    concrete(report, facts)
}
/// Build ordinary bodies and their lifetime inspection tables beside generic templates.
/// # Errors
/// Reports ordinary CFG construction and destruction errors.
pub fn concrete(report: &Report, facts: &Declarations) -> Result<Program, Error> {
    let program = concrete_except(report, facts, |_| false)?;
    Ok(Program {
        region_equalities: facts.region_equalities.clone(),
        coercions: facts.coercions.clone(),
        outlives: facts.outlives.clone(),
        body_regions: facts.body_regions.log().to_vec(),
        ..program
    })
}

pub(crate) fn concrete_except(
    report: &Report,
    facts: &Declarations,
    template: impl Fn(DefId) -> bool,
) -> Result<Program, Error> {
    concrete_prepared(report, facts, template, HashMap::default())
}
pub(crate) fn concrete_prepared(
    report: &Report,
    facts: &Declarations,
    template: impl Fn(DefId) -> bool,
    prepared: HashMap<super::ir::BodyKey, Body>,
) -> Result<Program, Error> {
    concrete_selected(
        report,
        facts,
        template,
        prepared,
        super::Selection::Complete,
    )
}
/// Build executable candidates whose proofs read per-body lifetime contracts.
pub(crate) fn concrete_selected(
    report: &Report,
    facts: &Declarations,
    template: impl Fn(DefId) -> bool,
    mut prepared: HashMap<super::ir::BodyKey, Body>,
    selection: super::Selection,
) -> Result<Program, Error> {
    let cleanup_origin = drops::origin(report, facts)?;
    let mut drop_query = cleanup_origin.is_some().then(|| {
        crate::types::destruction::NeedsDrop::new(
            facts.destructors.implementations().iter().map(|i| i.item),
        )
    });
    let mut scratch = Scratch::new(facts);
    let mut program = Program {
        drops: None,
        bodies: Vec::with_capacity(facts.functions.len()),
        region_equalities: Vec::new(),
        coercions: Vec::new(),
        outlives: Vec::new(),
        body_regions: Vec::new(),
    };
    let mut deferral = super::bringup::Deferral::new(crate::support::bringup::Stage::Cfg);
    for function in &facts.functions {
        if !selection.includes(facts, function.definition)
            || function.body.is_none()
            || facts.generics.has_parameters(function.definition)
            || template(function.definition)
        {
            continue;
        }
        super::coroutines::require_ordinary_original(facts, function.definition)
            .map_err(|message| report.body_error(function.node, message))?;
        if let Some(body) = prepared
            .remove(&super::ir::BodyKey::Declaration(function.definition))
            .filter(|_| !super::bringup::stub(report, function.node))
        {
            program.bodies.push(body);
            continue;
        }
        let built = function_body(report, facts, &mut scratch, function, drop_query.as_mut());
        let built = deferral.admit(built)?;
        if built.is_none() {
            // The failed construction left the shared scratch inside its body.
            scratch = Scratch::new(facts);
        }
        program.bodies.extend(built);
    }
    deferral.finish()?;
    initializers::concrete(
        report,
        facts,
        &mut scratch,
        &mut program,
        &mut prepared,
        drop_query.as_mut(),
    )?;
    inline_roots::concrete(
        report,
        facts,
        &mut scratch,
        &mut program,
        &mut prepared,
        drop_query.as_mut(),
    )?;
    generators::concrete(
        report,
        facts,
        &mut scratch,
        &mut program,
        drop_query.as_mut(),
        &template,
    )?;
    closures::concrete(
        report,
        facts,
        &mut scratch,
        &mut program,
        drop_query.as_mut(),
        &template,
        selection,
    )?;
    constructors::concrete(report, facts, &mut program, drop_query.as_mut())?;
    if let Some(body) = prepared.values().next() {
        return Err(report.body_error(body.source, "retained constant CFG owner was not consumed"));
    }
    drops::finish(
        report,
        facts,
        &mut program,
        cleanup_origin,
        drop_query.as_mut(),
    )?;
    Ok(program)
}
/// The bring-up stub of a listed function whose body did not type: no fact of
/// that body exists, so the stub binds each parameter at its checked signature
/// type and traps. A result whose hidden type the failed body would have
/// defined stays opaque; whatever needs its hidden type fails in turn.
fn signature_stub(
    report: &Report,
    facts: &Declarations,
    scratch: &mut Scratch,
    function: &crate::sema::model::Function,
    query: Option<&mut crate::types::destruction::NeedsDrop>,
) -> Result<Body, Error> {
    let source = function
        .body
        .ok_or_else(|| report.body_error(function.node, "missing function body"))?;
    let Some(Type::Function { result, .. }) = facts.types.kind(function.signature) else {
        return Err(report.body_error(function.node, "missing function signature"));
    };
    let owner = Owner::Function {
        definition: function.definition,
        signature: function.signature,
        execution: None,
    };
    let mut body = Body::new(owner, source, result);
    body.const_context = facts.is_const_function(function.definition)
        && facts
            .source_function_context(report, function.definition, source)
            .map_err(|error| report.body_error(source, error))?
            .checks_const();
    let scope_plan = scopes::Facts::synthetic(source.node);
    Builder::new(report, facts, scratch, body, scope_plan, query)?
        .stubbed(true)
        .run(Some(function.parameters))
        .map_err(|e| report.diagnostic(e))
}
fn function_body(
    report: &Report,
    facts: &Declarations,
    scratch: &mut Scratch,
    function: &crate::sema::model::Function,
    query: Option<&mut crate::types::destruction::NeedsDrop>,
) -> Result<Body, Error> {
    if super::bringup::stub(report, function.node)
        && !facts.typed_function_bodies.contains(&function.definition)
    {
        return signature_stub(report, facts, scratch, function, query);
    }
    if let Some(closure) = facts.lending_constructor(function) {
        return closures::deferred(report, facts, scratch, function, closure, query);
    }
    crate::sema::compiler_items::require_async_glue_body(report, facts, function)?;
    let asynchronous = facts
        .async_body_output(report, function)?
        .map(|_| {
            facts
                .authored_async_body(function)
                .map_err(|error| report.body_error(function.node, error))?
                .ok_or_else(|| {
                    report.body_error(
                        function.node,
                        "async body requires its actual authored shape",
                    )
                })
        })
        .transpose()?;
    if let Some(mut body) = super::length_methods::build(facts, function)
        .map_err(|e| report.body_error(function.node, e))?
    {
        if let Some(query) = query {
            factory_owned_values(facts, &mut body, query)
                .map_err(|e| report.body_error(function.node, e))?;
        }
        return Ok(body);
    }
    let source = function
        .body
        .ok_or_else(|| report.body_error(function.node, "missing function body"))?;
    let Some(Type::Function { result, .. }) = facts.types.kind(function.signature) else {
        return Err(Error::at(source.file, 0, "missing function signature"));
    };
    let result = asynchronous.as_ref().map_or_else(
        || {
            facts
                .opaques
                .body_results
                .get(&function.definition)
                .copied()
                .unwrap_or(result)
        },
        |body| body.output,
    );
    let owner = asynchronous.map_or(
        Owner::Function {
            definition: function.definition,
            signature: function.signature,
            execution: None,
        },
        |body| Owner::AsyncBody {
            identity: body.identity,
            future: body.future,
            signature: body.signature,
        },
    );
    let mut body = Body::new(owner, source, result);
    body.const_context = facts.is_const_function(function.definition)
        && facts
            .source_function_context(report, function.definition, source)
            .map_err(|error| report.body_error(source, error))?
            .checks_const();
    let scope_plan = scopes::function_with_scratch(
        report,
        facts,
        function,
        std::mem::take(&mut scratch.scopes),
    )?;
    let mut body = Builder::new(report, facts, scratch, body, scope_plan, query)?
        .stubbed(super::bringup::stub(report, function.node))
        .run(Some(function.parameters))
        .map_err(|e| report.diagnostic(e))?;
    if super::vararg::variadic(&facts.types, &body) {
        facts
            .source_bindings
            .as_deref()
            .ok_or_else(|| report.body_error(source, "variadic source catalog is missing"))?
            .require_provider_report(report)
            .map_err(|message| report.body_error(source, message))?;
        super::vararg::Start::prepare(crate::sema::values::Reader::new(facts), &facts.types, &body)
            .map_err(|message| report.body_error(source, message))?;
    }
    crate::body::instantiate::close_inline_operands(facts, &mut body)
        .map_err(|e| report.body_error(source, e))?;
    facts
        .body_work
        .cfg_functions
        .set(facts.body_work.cfg_functions.get().saturating_add(1));
    Ok(body)
}
impl Body {
    pub(super) fn new(owner: Owner, source: NodeKey, result: TypeId) -> Self {
        Self::original(owner, source.into(), result)
    }
    pub(crate) fn original(
        owner: Owner,
        source: crate::body::ir::BodyOrigin,
        result: TypeId,
    ) -> Self {
        Self {
            assembly: None,
            static_permissions: None,
            static_types: None,
            const_context: matches!(
                owner,
                Owner::Initializer { .. }
                    | Owner::InitializerInstance { .. }
                    | Owner::AnonymousConstant
            ),
            instance: None,
            owned: None,
            storage: None,
            promotions: None,
            resolved_callables: None,
            closure_calls: None,
            temporaries: Vec::new(),
            guards: Vec::new(),
            guard_places: Vec::new(),
            projections: Vec::new(),
            owner,
            source,
            result,
            locals: Vec::new(),
            values: Vec::new(),
            scalars: Vec::new(),
            arguments: Vec::new(),
            statements: Vec::new(),
            blocks: Vec::new(),
        }
    }
}
#[derive(Clone, Copy)]
struct Control {
    exit: BlockId,
    repeat: Option<BlockId>,
    merge: Option<LocalId>,
    live_base: usize,
    scope: scopes::Id,
}
#[derive(Default)]
struct Reach {
    incoming: bool,
    opened: bool,
}
#[derive(Clone, Copy)]
enum Work {
    AssemblyReadPlace(NodeId),
    TryFinish {
        node: NodeId,
        body: NodeId,
    },
    ForInitialize {
        node: NodeId,
        base: usize,
    },
    ForRepeat {
        node: NodeId,
        header: BlockId,
        base: usize,
    },
    ForFinish {
        node: NodeId,
        exit: BlockId,
        base: usize,
    },
    CloseScope {
        node: NodeId,
        scopes: ScopeRange,
    },
    Conditional(conditions::Work),
    MatchStart(NodeId),
    MatchNext(usize),
    GuardFinish(usize),
    BindPattern {
        node: NodeId,
        pattern: crate::sema::patterns::PatternId,
        has_value: bool,
    },
    Place(NodeId),
    /// A destructuring assignment, after its right operand's place.
    Destructure(NodeId),
    /// One leaf's store of its element's value, after its place.
    DestructureStore {
        node: NodeId,
        leaf: NodeId,
        value: Option<ValueId>,
    },
    CoercedPlace(NodeId),
    AdjustedPlace {
        operand: NodeId,
        site: NodeId,
        kind: crate::sema::closures::AccessKind,
    },
    FinishPlace(NodeId),
    /// An index operand's Deref calls, after its place and before its index.
    IndexOperand(NodeId),
    TemporaryPlace(NodeId),
    ReadPlace(NodeId),
    DiscardPlace(NodeId),
    Enter(NodeId),
    EnterUnadjusted(NodeId),
    Reborrow(NodeId),
    MethodReceiver(NodeId),
    LanguageReceiver(NodeId),
    ComparisonArgument(NodeId),
    InvocationReceiver(NodeId, NodeId),
    SaveBinaryLeft {
        node: NodeId,
        left: NodeId,
        right: NodeId,
    },
    FinishSavedBinary {
        node: NodeId,
        left: NodeId,
        right: NodeId,
        saved: LocalId,
        base: usize,
    },
    SaveOperand {
        owner: NodeId,
        operand: NodeId,
    },
    RestoreOperands {
        owner: NodeId,
        callee: Option<NodeId>,
    },
    Finish(NodeId),
    EndBlock {
        node: NodeId,
        tail: Option<NodeId>,
        base: Option<usize>,
    },
    Switch(BlockId),
    Branch {
        node: NodeId,
        condition: NodeId,
        yes: BlockId,
        no: BlockId,
        base: usize,
        failure_exit: Option<ScopeRange>,
    },
    Arm {
        node: Option<NodeId>,
        source: NodeId,
        merge: Option<LocalId>,
        target: BlockId,
        base: usize,
        scope_exit: Option<ScopeRange>,
    },
    Join {
        node: NodeId,
        target: BlockId,
        merge: Option<LocalId>,
        control: bool,
    },
    Repeat {
        node: NodeId,
        target: BlockId,
        scope_exit: ScopeRange,
    },
}
struct Scratch {
    receivers: HashMap<NodeId, ValueId>,
    comparison_arguments: Option<Box<HashMap<NodeId, ValueId>>>,
    unadjusted: Vec<NodeId>,
    scopes: scopes::Scratch,
    conditional_live: Vec<LocalId>,
    match_frames: Vec<matches::Frame>,
    guard_frames: Vec<Option<guards::Frame>>,
    match_patterns: Vec<crate::sema::patterns::PatternId>,
    pattern_work: Vec<patterns::Work>,
    places: Vec<Option<Place>>,
    field_values: Vec<Option<ValueId>>,
    /// Evaluated value per syntax node, `NO_VALUE` when absent; reset through `touched`.
    values: Vec<Vec<u32>>,
    definitions: Vec<Option<LocalId>>,
    touched: Vec<NodeId>,
    bindings: Vec<DefId>,
    work: Vec<Work>,
    live: Vec<LocalId>,
    controls: HashMap<NodeId, Control>,
    reach: Vec<Reach>,
    cfg: Cfg,
}
/// Absent node value. Value identities stay below `u32::MAX` (see `Builder::index`).
const NO_VALUE: u32 = u32::MAX;
/// Construction vectors reused across bodies. Each finished body receives
/// exact-size copies, so retained CFGs carry no growth slack and later bodies
/// do not regrow their vectors from empty.
#[derive(Default)]
struct Cfg {
    statements: Vec<Statement>,
    values: Vec<Value>,
    blocks: Vec<Block>,
    locals: Vec<Local>,
    arguments: Vec<ValueId>,
    scalars: Vec<crate::sema::model::Scalar>,
    projections: Vec<super::ir::Projection>,
    exits: Vec<super::storage::Exit>,
}
/// Lend reusable capacity to an empty construction vector.
fn lend<T>(target: &mut Vec<T>, scratch: &mut Vec<T>) {
    if target.capacity() == 0 {
        std::mem::swap(target, scratch);
    }
}
/// Replace a construction vector with an exact copy, keeping the larger
/// allocation for the next body.
fn settle<T: Copy>(target: &mut Vec<T>, scratch: &mut Vec<T>) {
    if target.capacity() == target.len() {
        return;
    }
    let mut used = std::mem::replace(target, target.as_slice().to_vec());
    if used.capacity() > scratch.capacity() {
        used.clear();
        *scratch = used;
    }
}
struct Builder<'a> {
    drop_query: Option<&'a mut crate::types::destruction::NeedsDrop>,
    report: &'a Report,
    facts: &'a Declarations,
    /// The owner file's configured syntax and typed node facts, resolved once.
    unit: &'a crate::resolve::unit::Unit,
    node_facts: &'a [NodeFacts],
    scratch: &'a mut Scratch,
    body: Body,
    /// Source builders never interpret imported operation ordinals as AST nodes.
    source: NodeKey,
    current: Option<BlockId>,
    resume: Option<BlockId>,
    drop_scopes: Vec<bool>,
    scope_plan: scopes::Facts,
    scope_exits: Vec<super::storage::Exit>,
    suspension_nodes: Option<Box<awaiting::Suspensions>>,
    capture_places: Option<Box<environments::Places>>,
    /// Bring-up profile only: trap after binding parameters.
    stub: bool,
}
impl Scratch {
    fn new(facts: &Declarations) -> Self {
        Self {
            receivers: HashMap::default(),
            comparison_arguments: None,
            scopes: scopes::Scratch::default(),
            unadjusted: Vec::new(),
            values: facts
                .nodes
                .iter()
                .map(|n| vec![NO_VALUE; n.len()])
                .collect(),
            definitions: vec![None; facts.definitions.len()],
            touched: Vec::new(),
            bindings: Vec::new(),
            work: Vec::new(),
            live: Vec::new(),
            controls: HashMap::default(),
            reach: Vec::new(),
            places: Vec::new(),
            field_values: Vec::new(),
            pattern_work: Vec::new(),
            match_frames: Vec::new(),
            guard_frames: Vec::new(),
            match_patterns: Vec::new(),
            conditional_live: Vec::new(),
            cfg: Cfg::default(),
        }
    }
}
impl<'a> Builder<'a> {
    fn new(
        report: &'a Report,
        facts: &'a Declarations,
        scratch: &'a mut Scratch,
        mut body: Body,
        scope_plan: scopes::Facts,
        drop_query: Option<&'a mut crate::types::destruction::NeedsDrop>,
    ) -> Result<Self, Error> {
        let source = body
            .source
            .source()
            .ok_or_else(|| Error::unlocated("syntax construction requires a real source body"))?;
        body.static_permissions
            .clone_from(&facts.static_permissions);
        let cfg = &mut scratch.cfg;
        lend(&mut body.statements, &mut cfg.statements);
        lend(&mut body.values, &mut cfg.values);
        lend(&mut body.blocks, &mut cfg.blocks);
        lend(&mut body.locals, &mut cfg.locals);
        lend(&mut body.arguments, &mut cfg.arguments);
        lend(&mut body.scalars, &mut cfg.scalars);
        lend(&mut body.projections, &mut cfg.projections);
        let mut scope_exits = Vec::new();
        lend(&mut scope_exits, &mut cfg.exits);
        let file = source.file;
        Ok(Self {
            drop_query,
            report,
            facts,
            unit: report.package.unit(file),
            node_facts: facts.nodes.get(file.0 as usize).map_or(&[], Vec::as_slice),
            scratch,
            body,
            source,
            current: None,
            resume: None,
            drop_scopes: Vec::new(),
            scope_plan,
            scope_exits,
            suspension_nodes: None,
            capture_places: None,
            stub: false,
        })
    }
    /// The unqualified bring-up profile replaces a listed function's authored
    /// body by a trap. Its parameters are still bound, so its ABI is unchanged.
    fn stubbed(mut self, stub: bool) -> Self {
        self.stub = stub;
        self
    }
    /// Give the finished body exact-size vectors and recycle construction capacity.
    fn settle(&mut self) {
        let (body, cfg) = (&mut self.body, &mut self.scratch.cfg);
        settle(&mut body.statements, &mut cfg.statements);
        settle(&mut body.values, &mut cfg.values);
        settle(&mut body.blocks, &mut cfg.blocks);
        settle(&mut body.locals, &mut cfg.locals);
        settle(&mut body.arguments, &mut cfg.arguments);
        settle(&mut body.scalars, &mut cfg.scalars);
        settle(&mut body.projections, &mut cfg.projections);
        settle(&mut self.scope_exits, &mut cfg.exits);
    }
    fn error(&self, node: NodeId, message: impl Into<String>) -> Error {
        Error::at(
            self.source.file,
            self.unit.configured.ast.node(node).span.start,
            message,
        )
    }
    fn index(&self, node: NodeId, n: usize) -> Result<u32, Error> {
        u32::try_from(n)
            .ok()
            .filter(|&n| n != NO_VALUE)
            .ok_or_else(|| self.error(node, "body identity space exhausted"))
    }
    fn kind(&self, node: NodeId) -> Kind {
        self.unit.configured.ast.node(node).kind
    }
    fn active(&self, node: NodeId) -> bool {
        self.unit.configured.active[node.get() as usize]
    }
    fn fact(&self, node: NodeId) -> Result<&NodeFacts, Error> {
        if let Some(root) = self.deferred_root(node) {
            return Ok(&root.node);
        }
        self.node_facts
            .get(node.get() as usize)
            .ok_or_else(|| self.error(node, "missing node facts"))
    }
    fn ty(&self, node: NodeId) -> Result<TypeId, Error> {
        self.fact(node)?
            .ty
            .ok_or_else(|| self.error(node, "missing solved type"))
    }
    fn value(&self, node: NodeId) -> Result<ValueId, Error> {
        let value = self.scratch.values[self.source.file.0 as usize][node.get() as usize];
        if value == NO_VALUE {
            return Err(self.error(node, "missing evaluated value"));
        }
        Ok(ValueId(value))
    }
    fn save(&mut self, node: NodeId, mut value: ValueId) -> Result<(), Error> {
        // A transparent wrapper can add a coercion after the tail scope closed.
        // Its input is the forwarded result until that coercion consumes it.
        self.forward_owned(node, value);
        if self.scratch.unadjusted.last() != Some(&node)
            && let Some(adjustment) = self.fact(node)?.adjustment
        {
            match adjustment.kind {
                AdjustmentKind::FunctionPointer => {
                    if self.body.values[value.0 as usize].ty != adjustment.target {
                        value = self.evaluate(node, adjustment.target, Rvalue::Reify(value))?;
                    }
                }
                AdjustmentKind::ArrayToSlice | AdjustmentKind::Equality => {
                    if self.body.values[value.0 as usize].ty != adjustment.target {
                        value = self.evaluate(node, adjustment.target, Rvalue::Constrain(value))?;
                    }
                }
                AdjustmentKind::Unsize => {
                    value = self.selected_unsizing(node, value, adjustment.target)?;
                }
                AdjustmentKind::Pointer => {
                    value = self.selected_pointer(node, value, adjustment.target)?;
                }
                AdjustmentKind::Reborrow
                | AdjustmentKind::PointerReborrow
                | AdjustmentKind::GenericReborrow
                | AdjustmentKind::CoerceShared => {
                    if self.body.values[value.0 as usize].ty != adjustment.target {
                        return Err(self.error(node, "missing selected reference adjustment"));
                    }
                }
                // A labeled block's fallthrough can diverge while its break join yields a value.
                AdjustmentKind::Never
                    if self.current.is_some()
                        && self.body.values[value.0 as usize].ty != adjustment.target =>
                {
                    return Err(self.error(node, "reachable never adjustment"));
                }
                AdjustmentKind::Never => {}
            }
        }
        let slot = &mut self.scratch.values[self.source.file.0 as usize][node.get() as usize];
        if *slot == NO_VALUE {
            self.scratch.touched.push(node);
        }
        *slot = value.0;
        self.forward_owned(node, value);
        Ok(())
    }
    fn statement(&mut self, node: NodeId, action: Action) -> Result<(), Error> {
        let block = self
            .current
            .ok_or_else(|| self.error(node, "statement without an open block"))?;
        let end = self.index(node, self.body.statements.len() + 1)?;
        self.body.statements.push(Statement {
            source: node.into(),
            action,
        });
        self.body.blocks[block.0 as usize].end = end;
        Ok(())
    }
    fn evaluate(&mut self, node: NodeId, ty: TypeId, kind: Rvalue) -> Result<ValueId, Error> {
        let value = ValueId(self.index(node, self.body.values.len())?);
        self.body.values.push(Value { ty, kind });
        self.record_caller_site(node, value)?;
        self.statement(node, Action::Evaluate(value))?;
        if self.evaluation_can_unwind(node, kind)? {
            self.unwind_after(node)?;
        } else if self.unwinds()
            && let Rvalue::Repeat {
                value: element,
                mode: super::ir::RepeatMode::Once,
            } = kind
            && matches!(
                self.facts.types.kind(ty),
                Some(Type::Array { length: 0, .. })
            )
            && self.needs_drop(node, self.body.values[element.0 as usize].ty)?
        {
            let before = self.index(node, self.body.statements.len() - 1)?;
            let outer = Some(self.node_scope(node)?);
            self.unwind_after_cleanup(node, before, outer, None)?;
        }
        self.create_owned(node, value)?;
        Ok(value)
    }
    fn unit(&mut self, node: NodeId) -> Result<ValueId, Error> {
        self.evaluate(node, TypeId::UNIT, Rvalue::Unit)
    }
    fn new_block(&mut self, node: NodeId) -> Result<BlockId, Error> {
        let id = BlockId(self.index(node, self.body.blocks.len())?);
        self.body.blocks.push(Block {
            start: 0,
            end: 0,
            source: node.into(),
            terminator: Terminator::Unreachable,
        });
        self.scratch.reach.push(Reach::default());
        Ok(id)
    }
    fn switch(&mut self, node: NodeId, block: BlockId) -> Result<(), Error> {
        if self.current.is_some() || self.scratch.reach[block.0 as usize].opened {
            return Err(self.error(node, "block construction revisited an open block"));
        }
        self.scratch.reach[block.0 as usize].opened = true;
        let start = self.index(node, self.body.statements.len())?;
        let target = &mut self.body.blocks[block.0 as usize];
        target.start = start;
        target.end = start;
        self.current = self.scratch.reach[block.0 as usize]
            .incoming
            .then_some(block);
        Ok(())
    }
    fn terminate(&mut self, node: NodeId, terminator: Terminator) {
        if let Some(block) = self.current.take() {
            match terminator {
                Terminator::Jump(target) => self.scratch.reach[target.0 as usize].incoming = true,
                Terminator::Branch { yes, no, .. }
                | Terminator::Unwind {
                    normal: yes,
                    cleanup: no,
                }
                | Terminator::UnwindCleanup {
                    normal: yes,
                    cleanup: no,
                    ..
                }
                | Terminator::FalseEdge {
                    real: yes,
                    imaginary: no,
                } => {
                    self.scratch.reach[yes.0 as usize].incoming = true;
                    self.scratch.reach[no.0 as usize].incoming = true;
                }
                Terminator::Return(_)
                | Terminator::Unreachable
                | Terminator::Panic
                | Terminator::Resume => {}
            }
            let block = &mut self.body.blocks[block.0 as usize];
            block.terminator = terminator;
            block.source = node.into();
        }
    }
    fn local(
        &mut self,
        node: NodeId,
        ty: TypeId,
        kind: LocalKind,
        binding: Option<DefId>,
        mutable: bool,
    ) -> Result<LocalId, Error> {
        let local = LocalId(self.index(node, self.body.locals.len())?);
        let scope = binding
            .and_then(|id| self.scope_plan.binding(id))
            .or_else(|| self.scope_plan.node(node).map(|n| n.scope))
            .unwrap_or(scopes::Id(0));
        let ends_at_scope = binding.is_some_and(|id| self.scope_plan.super_binding(id));
        if self.unwinds() && !matches!(kind, LocalKind::Guard(_)) && self.needs_drop(node, ty)? {
            self.mark_drop_scope(scope);
        }
        self.body.locals.push(Local {
            scope,
            storage_parent: if ends_at_scope {
                None
            } else {
                self.scratch.live.last().copied()
            },
            ty,
            kind,
            definition: binding,
            mutable,
            source: node.into(),
        });
        if let Some(definition) = binding {
            self.scratch.definitions[definition.0 as usize] = Some(local);
            self.scratch.bindings.push(definition);
        }
        if !ends_at_scope {
            self.scratch.live.push(local);
        }
        self.statement(node, Action::StorageLive(local))?;
        Ok(local)
    }
    fn merge(&mut self, node: NodeId) -> Result<Option<LocalId>, Error> {
        let ty = self.ty(node)?;
        if ty == TypeId::UNIT || ty == TypeId::NEVER {
            return Ok(None);
        }
        self.local(node, ty, LocalKind::Merge, None, true).map(Some)
    }
    fn cleanup(&mut self, node: NodeId, base: usize) -> Result<(), Error> {
        if self.current.is_some() && base < self.scratch.live.len() {
            let first = self.scratch.live[base];
            let last = self.scratch.live[self.scratch.live.len() - 1];
            self.statement(node, Action::end_storage(first, last))?;
            if !self.drop_scopes.is_empty()
                && self.scratch.live[base..]
                    .iter()
                    .any(|id| self.drop_scopes[self.body.locals[id.0 as usize].scope.0 as usize])
            {
                let before = self.index(node, self.body.statements.len() - 1)?;
                let outer = Some(self.node_scope(node)?);
                self.unwind_after_cleanup(node, before, outer, None)?;
            }
        }
        Ok(())
    }
    fn store(&mut self, node: NodeId, place: Place, value: ValueId) -> Result<(), Error> {
        let ty = match place {
            Place::Local(id) => Some(self.body.locals[id.0 as usize].ty),
            Place::Static(id) => self.facts.definitions[id.0 as usize],
            Place::Temporary(id) => Some(self.body.values[id.0 as usize].ty),
            Place::Projection(id) => Some(self.body.projections[id.0 as usize].ty),
        };
        if ty != Some(self.body.values[value.0 as usize].ty) {
            return Err(self.error(node, "store disagrees with solved type"));
        }
        self.statement(node, Action::Store { place, value })
    }
    fn binding(
        &mut self,
        mut node: NodeId,
        ty: TypeId,
        kind: LocalKind,
    ) -> Result<Option<LocalId>, Error> {
        while let Kind::Group(inner) | Kind::Attributed { value: inner, .. } = self.kind(node) {
            node = inner;
        }
        match self.kind(node) {
            Kind::Binding { mutable, .. } => {
                let definition = self
                    .fact(node)?
                    .binding
                    .ok_or_else(|| self.error(node, "missing binding identity"))?;
                self.local(node, ty, kind, Some(definition), mutable)
                    .map(Some)
            }
            Kind::Wildcard if matches!(kind, LocalKind::Parameter(_)) => {
                self.local(node, ty, kind, None, false).map(Some)
            }
            Kind::Wildcard => Ok(None),
            _ => Err(self.error(node, "unsupported body binding pattern")),
        }
    }
    /// Whether this function's body did not type, so that no fact of it exists.
    fn untyped(&self) -> bool {
        matches!(self.body.owner, Owner::Function { definition, .. }
            if !self.facts.typed_function_bodies.contains(&definition))
    }
    /// Bind a stub's parameters at the types of its checked signature, in
    /// order, without reading any fact of the body it replaces. A C-variadic
    /// tail is not a declared parameter.
    fn declared_parameters(&mut self, list: List) -> Result<(), Error> {
        let Owner::Function { signature, .. } = self.body.owner else {
            return Err(self.error(self.source.node, "a signature stub requires a function"));
        };
        let declared = match self.facts.types.kind(signature) {
            Some(Type::Function { parameters, .. }) => self.facts.types.list(parameters),
            _ => None,
        }
        .ok_or_else(|| self.error(self.source.node, "missing function signature"))?
        .to_vec();
        let mut types = declared.into_iter();
        let nodes = self.unit.configured.ast.list(list);
        let mut index = 0;
        for &node in nodes {
            let mut parameter = node;
            while let Kind::Attributed { value, .. } = self.kind(parameter) {
                parameter = value;
            }
            let variadic = match self.kind(parameter) {
                Kind::Variadic => true,
                Kind::Parameter { ty: Some(ty), .. } => matches!(self.kind(ty), Kind::Variadic),
                _ => false,
            };
            if !self.active(node) || variadic {
                continue;
            }
            let ty = types.next().ok_or_else(|| {
                self.error(
                    parameter,
                    "stub parameters disagree with the checked signature",
                )
            })?;
            self.local(parameter, ty, LocalKind::Parameter(index), None, false)?;
            index += 1;
        }
        if types.next().is_some() {
            return Err(self.error(
                self.source.node,
                "stub parameters disagree with the checked signature",
            ));
        }
        Ok(())
    }
    fn parameters(&mut self, list: List) -> Result<(), Error> {
        if matches!(self.body.owner, Owner::AsyncBody { .. })
            && let Some(block) = self.facts.async_block(self.source)
        {
            if let Some(environment) = block.environment.as_deref() {
                self.prepare_resumable_captures(environment)?;
            } else {
                self.block_capture_parameters(&block.inputs)?;
            }
        }
        let mut index = match self.body.owner {
            Owner::GeneratorBody { .. } => self.index(self.source.node, self.body.locals.len())?,
            Owner::Closure {
                execution: Some(_), ..
            } => 1,
            _ => 0,
        };
        let nodes = self.unit.configured.ast.list(list);
        for &node in nodes {
            if !self.active(node) {
                continue;
            }
            let mut parameter = node;
            while let Kind::Attributed { value, .. } = self.kind(parameter) {
                parameter = value;
            }
            let Kind::Parameter { pattern, .. } = self.kind(parameter) else {
                if matches!(self.kind(parameter), Kind::Variadic) {
                    return Err(self.error(parameter,"source varargs_without_pattern lint policy requires its actual implementation"));
                }
                return Err(self.error(parameter, "missing parameter syntax"));
            };
            if self.variadic_parameter(parameter, pattern)? {
                continue;
            }
            if let Some(receiver) = self.facts.receivers.get(&NodeKey {
                file: self.source.file,
                node: parameter,
            }) {
                self.local(
                    receiver.binding.node,
                    receiver.ty,
                    LocalKind::Parameter(index),
                    Some(receiver.definition),
                    receiver.mutable,
                )?;
                index += 1;
                continue;
            }
            if let Some(id) = self
                .facts
                .patterns
                .roots
                .get(&NodeKey {
                    file: self.source.file,
                    node: pattern,
                })
                .copied()
            {
                let local = self.local(
                    pattern,
                    self.ty(parameter)?,
                    LocalKind::Parameter(index),
                    None,
                    false,
                )?;
                self.bind_pattern(id, Some(Place::Local(local)))?;
            } else {
                self.binding(pattern, self.ty(parameter)?, LocalKind::Parameter(index))?;
            }
            index += 1;
        }
        Ok(())
    }
    fn run(self, parameters: Option<List>) -> Result<Body, Error> {
        let root = self.source.node;
        self.run_root(root, parameters)
    }
    fn initialize_parameters(&mut self, parameters: Option<List>) -> Result<(), Error> {
        if matches!(self.body.owner, Owner::GeneratorBody { .. })
            && let Some(block) = self.facts.generator_block(self.source)
        {
            if let Some(environment) = block.environment.as_deref() {
                self.prepare_resumable_captures(environment)?;
            } else {
                self.block_capture_parameters(&block.inputs)?;
            }
        }
        let Some(parameters) = parameters else {
            return Ok(());
        };
        if self.stub && self.untyped() {
            self.declared_parameters(parameters)
        } else {
            self.parameters(parameters)
        }
    }
    fn run_root(mut self, root: NodeId, parameters: Option<List>) -> Result<Body, Error> {
        if self.facts.patterns.pending_bodies.contains(&self.source) {
            return Err(self.error(
                root,
                "body patterns require completed constant dependencies",
            ));
        }
        let entry = self.new_block(root)?;
        self.scratch.reach[entry.0 as usize].incoming = true;
        self.switch(root, entry)?;
        self.prepare_capture_receiver()?;
        self.initialize_parameters(parameters)?;
        if self.stub {
            self.terminate(root, Terminator::Panic);
        } else {
            self.scratch.work.push(Work::Enter(root));
        }
        while let Some(work) = self.scratch.work.pop() {
            self.step(work)?;
        }
        if self.current.is_some() {
            let value = self.value(root)?;
            if self.body.values[value.0 as usize].ty != self.body.result {
                return Err(self.error(root, "return disagrees with solved result"));
            }
            self.return_value(root, value, self.boundary(root, scopes::Kind::Body)?)?;
        }
        if let Some(resume) = self.resume {
            self.switch(root, resume)?;
            self.terminate(root, Terminator::Resume);
        }
        for node in self.scratch.touched.drain(..) {
            self.scratch.values[self.source.file.0 as usize][node.get() as usize] = NO_VALUE;
        }
        for definition in self.scratch.bindings.drain(..) {
            self.scratch.definitions[definition.0 as usize] = None;
        }
        self.scratch.receivers.clear();
        if let Some(arguments) = self.scratch.comparison_arguments.as_deref_mut() {
            arguments.clear();
        }
        self.scratch.live.clear();
        self.scratch.controls.clear();
        self.scratch.reach.clear();
        self.scratch.match_frames.clear();
        self.scratch.guard_frames.clear();
        self.scratch.match_patterns.clear();
        if !self.scratch.conditional_live.is_empty() {
            return Err(self.error(root, "unbalanced conditional storage continuations"));
        }
        if !self.scratch.places.is_empty() {
            return Err(self.error(root, "unbalanced place construction stack"));
        }
        if !self.scratch.unadjusted.is_empty() {
            return Err(self.error(root, "unbalanced reference adjustment continuations"));
        }
        self.settle();
        self.body
            .seal_caller_sites(self.facts)
            .map_err(|error| self.error(root, error))?;
        let scope_work = self.scope_plan.work;
        let (source_scopes, scratch) = self.scope_plan.finish();
        let scope_work = scope_work.saturating_add(source_scopes.len());
        let mut scopes = source_scopes
            .into_iter()
            .map(super::storage::Scope::from)
            .collect::<Vec<_>>();
        scopes.shrink_to_fit();
        self.scratch.scopes = scratch;
        self.body.storage = Some(super::storage::Facts {
            scope_work,
            scopes,
            exits: self.scope_exits,
        });
        if matches!(self.body.owner, Owner::AnonymousConstant) {
            self.facts
                .body_work
                .cfg_expressions
                .set(self.facts.body_work.cfg_expressions.get().saturating_add(1));
            if self
                .facts
                .inline_constants
                .as_deref()
                .is_some_and(|registry| registry.get(self.source).is_some())
            {
                self.facts.body_work.cfg_inline_expressions.set(
                    self.facts
                        .body_work
                        .cfg_inline_expressions
                        .get()
                        .saturating_add(1),
                );
            }
        }
        Ok(self.body)
    }
    #[expect(
        clippy::too_many_lines,
        reason = "flat worklist dispatch keeps storage and control-flow continuations explicit within the file audit limit"
    )]
    fn step(&mut self, work: Work) -> Result<(), Error> {
        match work {
            Work::CloseScope { node, scopes } => self.exit_scopes(node, scopes)?,
            Work::Conditional(work) => self.conditional_step(work)?,
            Work::MatchStart(node) => self.start_match(node)?,
            Work::MatchNext(frame) => self.next_match_arm(frame)?,
            Work::GuardFinish(frame) => self.finish_guard(frame)?,
            Work::BindPattern {
                node,
                pattern,
                has_value,
            } => {
                let place = if has_value {
                    self.pop_place(node)?
                } else {
                    None
                };
                if self.current.is_some() {
                    self.bind_pattern(pattern, place)?;
                    let value = self.unit(node)?;
                    self.save(node, value)?;
                }
            }
            Work::Place(node) => self.enter_place(node, false)?,
            Work::CoercedPlace(node) => self.enter_place(node, true)?,
            Work::Destructure(node) => self.destructure(node)?,
            Work::DestructureStore { node, leaf, value } => {
                self.destructure_store(node, leaf, value)?;
            }
            Work::AdjustedPlace {
                operand,
                site,
                kind,
            } => {
                self.enter_adjusted_place(operand, site, kind)?;
            }
            Work::FinishPlace(node) => self.finish_place(node)?,
            Work::IndexOperand(node) => self.index_operand_place(node)?,
            Work::TemporaryPlace(node) => {
                let place = if self.current.is_some() {
                    let value = self.value(node)?;
                    self.materialize_place(node, value)?
                } else {
                    None
                };
                self.scratch.places.push(place);
            }
            Work::ReadPlace(node) => self.read_place(node)?,
            Work::AssemblyReadPlace(node) => self.assembly_read_place(node)?,
            Work::DiscardPlace(node) => {
                if let Some(place) = self.pop_place(node)? {
                    let ty = self.ty(node)?;
                    if self.facts.types.contains_regions(ty) != Some(false)
                        || self.facts.types.contains_parameters(ty) != Some(false)
                    {
                        self.statement(node, Action::Mention(place))?;
                    }
                }
            }
            Work::Reborrow(node) => self.finish_reborrow(node)?,
            Work::MethodReceiver(node) => self.method_receiver(node)?,
            Work::LanguageReceiver(node) => self.language_receiver(node)?,
            Work::ComparisonArgument(node) => self.comparison_argument(node)?,
            Work::InvocationReceiver(node, callee) => self.invocation_receiver(node, callee)?,
            Work::SaveBinaryLeft { node, left, right } if self.current.is_some() => {
                self.save_binary_left(node, left, right)?;
            }
            Work::FinishSavedBinary {
                node,
                left,
                right,
                saved,
                base,
            } => self.finish_saved_binary(node, left, right, saved, base)?,
            Work::SaveOperand { owner, operand } if self.current.is_some() => {
                self.save_operand(owner, operand)?;
            }
            Work::RestoreOperands { owner, callee } => {
                self.restore_operands(owner, callee)?;
            }
            Work::EnterUnadjusted(node) if self.current.is_some() && self.active(node) => {
                self.enter(node)?;
            }
            Work::Enter(node) if self.current.is_some() && self.active(node) => {
                if let Some(scopes) = self.expression_exit(node) {
                    self.scratch.work.push(Work::CloseScope { node, scopes });
                }
                if self.fact(node)?.adjustment.is_some_and(|a| {
                    matches!(
                        a.kind,
                        AdjustmentKind::Reborrow
                            | AdjustmentKind::PointerReborrow
                            | AdjustmentKind::GenericReborrow
                            | AdjustmentKind::CoerceShared
                    )
                }) {
                    self.scratch.unadjusted.push(node);
                    self.scratch.work.push(Work::Reborrow(node));
                    let place = self.receiver_place_work(
                        node,
                        node,
                        crate::sema::closures::AccessKind::Reference,
                    );
                    self.scratch.work.push(place);
                } else {
                    self.enter(node)?;
                }
            }
            Work::Finish(node) if self.current.is_some() => self.finish(node)?,
            Work::Finish(node) => self.discard_unreachable_place(node)?,
            Work::SaveBinaryLeft { .. }
            | Work::SaveOperand { .. }
            | Work::EnterUnadjusted(_)
            | Work::Enter(_) => {}
            Work::EndBlock { node, tail, base } => self.finish_scope(node, tail, base)?,
            Work::Switch(target) => {
                self.switch(
                    self.body
                        .syntax_site(self.body.blocks[target.0 as usize].source)
                        .map_err(|message| self.report.body_error(self.body.source, message))?
                        .node,
                    target,
                )?;
            }
            Work::Branch {
                node,
                condition,
                yes,
                no,
                base,
                failure_exit,
            } => {
                if self.current.is_some() {
                    self.cleanup(node, base)?;
                    self.branch_after_cleanup(node, self.value(condition)?, yes, no, failure_exit)?;
                }
                self.scratch.live.truncate(base);
            }
            Work::Arm {
                node,
                source,
                merge,
                target,
                base,
                scope_exit,
            } => {
                if self.current.is_some() {
                    if let Some(local) = merge {
                        let value = if let Some(node) = node {
                            self.value(node)?
                        } else {
                            self.unit(source)?
                        };
                        self.store(source, Place::Local(local), value)?;
                    }
                    if let Some(scopes) = scope_exit {
                        self.exit_scopes_with_result(source, scopes, merge.map(Place::Local))?;
                    }
                    self.cleanup(source, base)?;
                    self.terminate(source, Terminator::Jump(target));
                }
                self.scratch.live.truncate(base);
            }
            Work::Join {
                node,
                target,
                merge,
                control,
            } => {
                if control {
                    self.scratch.controls.remove(&node);
                }
                self.switch(node, target)?;
                if self.current.is_some() {
                    let value = if let Some(local) = merge {
                        self.evaluate(node, self.ty(node)?, Rvalue::Read(Place::Local(local)))?
                    } else {
                        self.unit(node)?
                    };
                    self.save(node, value)?;
                }
            }
            Work::ForInitialize { node, base } => self.initialize_for(node, base)?,
            Work::ForRepeat { node, header, base } => self.repeat_for(node, header, base)?,
            Work::ForFinish { node, exit, base } => self.finish_for(node, exit, base)?,
            Work::TryFinish { node, body } => self.finish_try_block(node, body)?,
            Work::Repeat {
                node,
                target,
                scope_exit,
            } => {
                self.exit_scopes(node, scope_exit)?;
                self.terminate(node, Terminator::Jump(target));
            }
        }
        Ok(())
    }
    fn children(&mut self, list: List) {
        let children = self.unit.configured.ast.list(list);
        self.scratch
            .work
            .extend(children.iter().rev().copied().map(Work::Enter));
    }
    fn finish_scope(
        &mut self,
        node: NodeId,
        tail: Option<NodeId>,
        base: Option<usize>,
    ) -> Result<(), Error> {
        if self.current.is_some() {
            let value = if let Some(tail) = tail {
                self.value(tail)?
            } else {
                self.unit(node)?
            };
            self.save(node, value)?;
            if let Some(base) = base {
                self.exit_scopes_with_result(
                    node,
                    self.boundary_range(node, scopes::Kind::Block)?,
                    Some(Place::Temporary(self.value(node)?)),
                )?;
                self.cleanup(node, base)?;
            }
        }
        if let Some(base) = base {
            self.scratch.live.truncate(base);
        }
        Ok(())
    }
    #[expect(
        clippy::too_many_lines,
        reason = "cohesive syntax dispatch exposes evaluation order and work-stack scheduling"
    )]
    fn enter(&mut self, node: NodeId) -> Result<(), Error> {
        let source = NodeKey {
            node,
            ..self.source
        };
        if matches!(
            self.kind(node),
            Kind::Block {
                flavor: BlockFlavor::Const,
                ..
            }
        ) && source != self.source
        {
            if self.current.is_some() {
                let value =
                    self.evaluate(node, self.ty(node)?, Rvalue::InlineConstant(source.into()))?;
                self.save(node, value)?;
            }
            return Ok(());
        }
        if matches!(self.kind(node), Kind::Repeat { .. })
            && self.facts.constant_repeats.contains(&source)
            && matches!(
                self.facts.types.kind(self.ty(node)?),
                Some(Type::Array { length: 0, .. })
            )
        {
            if self.current.is_some() {
                let start = self.index(node, self.body.arguments.len())?;
                let value = self.evaluate(
                    node,
                    self.ty(node)?,
                    Rvalue::Aggregate {
                        variant: None,
                        fields: ValueList { start, end: start },
                    },
                )?;
                self.save(node, value)?;
            }
            return Ok(());
        }
        if let Kind::Let {
            value: Some(value),
            otherwise: Some(_),
            ..
        } = self.kind(node)
        {
            self.scratch
                .work
                .push(Work::Conditional(conditions::Work::Else {
                    node,
                    temporaries: self.index(node, self.body.temporaries.len())?,
                }));
            let work = self.pattern_input_work(value);
            self.scratch.work.push(work);
            return Ok(());
        }
        if let Kind::Let { pattern, value, .. } = self.kind(node)
            && let Some(pattern) = self.pattern_root(pattern)
        {
            let pattern = if let Some(value) = value {
                self.pattern_after_input(value, pattern, self.pattern_input_depth(value))?
            } else {
                pattern
            };
            self.scratch.work.push(Work::BindPattern {
                node,
                pattern,
                has_value: value.is_some(),
            });
            if let Some(value) = value {
                let work = self.pattern_input_work(value);
                self.scratch.work.push(work);
            }
            return Ok(());
        }
        match self.kind(node) {
            Kind::TryBlock { body, .. } => self.enter_try_block(node, body)?,
            Kind::Match { value, .. } => {
                let work = self.pattern_input_work(value);
                self.scratch.work.push(Work::MatchStart(node));
                self.scratch.work.push(work);
            }
            Kind::Block {
                flavor: BlockFlavor::Async | BlockFlavor::AsyncMove,
                ..
            } if node != self.source.node => {
                let value = self.async_block(node)?;
                self.save(node, value)?;
            }
            Kind::Block {
                flavor: BlockFlavor::Gen | BlockFlavor::GenMove,
                ..
            } if node != self.source.node => self.construct_generator(node)?,
            Kind::Block {
                flavor:
                    BlockFlavor::Plain
                    | BlockFlavor::Unsafe
                    | BlockFlavor::Const
                    | BlockFlavor::Async
                    | BlockFlavor::AsyncMove
                    | BlockFlavor::Gen
                    | BlockFlavor::GenMove,
                statements,
                tail,
            }
            | Kind::Expansion {
                children: statements,
                tail,
            } => {
                self.scratch.work.push(Work::EndBlock {
                    node,
                    tail,
                    // A statement expansion adds statements to its enclosing
                    // scope; only a source block ends their bindings' storage.
                    base: matches!(self.kind(node), Kind::Block { .. })
                        .then_some(self.scratch.live.len()),
                });
                if let Some(tail) = tail {
                    self.scratch.work.push(Work::Enter(tail));
                }
                self.children(statements);
            }
            Kind::If {
                condition,
                then,
                otherwise,
            } if self.conditional_chain(condition) => {
                self.conditional_choice(node, condition, then, otherwise)?;
            }
            Kind::If {
                condition,
                then,
                otherwise,
            } => self.choice(node, condition, Some(then), otherwise)?,
            Kind::Binary {
                op: Op::AndAnd,
                left,
                right,
            } => self.choice(node, left, Some(right), Some(left))?,
            Kind::Binary {
                op: Op::OrOr,
                left,
                right,
            } => self.choice(node, left, Some(left), Some(right))?,
            Kind::Binary { left, right, .. } if self.binary_suspends(node, left, right)? => {
                self.scratch
                    .work
                    .push(Work::SaveBinaryLeft { node, left, right });
                self.scratch.work.push(Work::Enter(left));
            }
            Kind::Loop { body } => self.loop_body(node, body, None)?,
            Kind::For { iterator, .. } => {
                self.scratch.work.push(Work::ForInitialize {
                    node,
                    base: self.scratch.live.len(),
                });
                self.scratch.work.push(Work::Enter(iterator));
            }
            Kind::While { condition, body } if self.conditional_chain(condition) => {
                self.conditional_loop(node, condition, body)?;
            }
            Kind::While { condition, body } => self.loop_body(node, body, Some(condition))?,
            Kind::Label { value, .. } if matches!(self.kind(value), Kind::Block { .. }) => {
                let merge = self.merge(value)?;
                let exit = self.new_block(value)?;
                self.scratch.controls.insert(
                    value,
                    Control {
                        exit,
                        repeat: None,
                        merge,
                        live_base: self.scratch.live.len(),
                        scope: self.node_scope(value)?,
                    },
                );
                self.scratch.work.push(Work::Finish(node));
                self.scratch.work.push(Work::Join {
                    node: value,
                    target: exit,
                    merge,
                    control: true,
                });
                self.scratch.work.push(Work::Arm {
                    node: Some(value),
                    source: value,
                    merge,
                    target: exit,
                    base: self.scratch.live.len(),
                    scope_exit: None,
                });
                self.scratch.work.push(Work::Enter(value));
            }
            kind => {
                if self.projected_syntax(node) {
                    self.scratch.work.push(Work::ReadPlace(node));
                    self.scratch.work.push(Work::Place(node));
                    return Ok(());
                }
                self.scratch.work.push(Work::Finish(node));
                match kind {
                    Kind::Let {
                        pattern,
                        value: Some(value),
                        ..
                    } if self.discarded_local(pattern, value)? => {
                        self.scratch.work.push(Work::DiscardPlace(value));
                        self.scratch.work.push(Work::Place(value));
                    }
                    Kind::Let { value, .. }
                    | Kind::Return(value)
                    | Kind::Yield(value)
                    | Kind::Break { value, .. } => {
                        if let Some(value) = value {
                            self.scratch.work.push(Work::Enter(value));
                        }
                    }
                    Kind::Unary { .. }
                        if matches!(
                            self.fact(node)?.operation,
                            Some(Operation::PointerAddress { .. })
                        ) =>
                    {
                        let Some(Operation::PointerAddress { operand }) =
                            self.fact(node)?.operation
                        else {
                            return Err(self.error(node, "missing raw pointer address operand"));
                        };
                        self.scratch.work.push(Work::Enter(operand));
                    }
                    Kind::Unary { operand, .. }
                        if matches!(
                            self.fact(node)?.operation,
                            Some(Operation::Borrow | Operation::Address)
                        ) =>
                    {
                        self.scratch.work.push(Work::Place(operand));
                    }
                    Kind::Unary { operand, .. }
                    | Kind::Group(operand)
                    | Kind::Statement { value: operand, .. }
                    | Kind::Attributed { value: operand, .. }
                    | Kind::ConstClosure {
                        closure: operand, ..
                    }
                    | Kind::Label { value: operand, .. }
                    | Kind::Cast { value: operand, .. } => {
                        self.scratch.work.push(Work::Enter(operand));
                    }
                    Kind::Binary { left, right, .. } => {
                        if self.borrowed_language_operator(node) {
                            if self.comparison_operator(node) {
                                self.scratch.work.push(Work::ComparisonArgument(node));
                                self.scratch.work.push(Work::CoercedPlace(right));
                            } else {
                                self.scratch.work.push(Work::Enter(right));
                            }
                            self.scratch.work.push(Work::LanguageReceiver(node));
                            self.scratch.work.push(Work::Place(left));
                            return Ok(());
                        }
                        if matches!(
                            self.fact(node)?.operation,
                            Some(Operation::AssignPlace { .. })
                        ) {
                            self.stage_assignment_value(node, left, right)?;
                            return Ok(());
                        }
                        if self.fact(node)?.operation == Some(Operation::Destructure) {
                            self.scratch.work.push(Work::Destructure(node));
                            self.scratch.work.push(Work::Place(right));
                            return Ok(());
                        }
                        self.scratch.work.push(Work::Enter(right));
                        if !matches!(self.fact(node)?.operation, Some(Operation::Assign { .. })) {
                            self.scratch.work.push(Work::Enter(left));
                        }
                    }
                    Kind::MethodCall {
                        receiver,
                        arguments,
                        ..
                    }
                    | Kind::GenericMethodCall {
                        receiver,
                        arguments,
                        ..
                    } => {
                        self.children(arguments);
                        self.scratch.work.push(Work::MethodReceiver(node));
                        let place = self.receiver_place_work(
                            receiver,
                            node,
                            crate::sema::closures::AccessKind::Method,
                        );
                        self.scratch.work.push(place);
                    }
                    Kind::Call { callee, arguments } => {
                        if self.invocation(node).is_some() {
                            self.children(arguments);
                            self.scratch
                                .work
                                .push(Work::InvocationReceiver(node, callee));
                            let place = self.receiver_place_work(
                                callee,
                                node,
                                crate::sema::closures::AccessKind::Invocation,
                            );
                            self.scratch.work.push(place);
                        } else {
                            self.sequence_operands(
                                node,
                                self.unit.configured.ast.list(arguments).iter().copied(),
                                awaiting::Operands::Call(callee),
                            )?;
                            self.scratch.work.push(Work::Enter(callee));
                        }
                    }
                    Kind::Tuple(elements) | Kind::Array(elements) => {
                        self.sequence_operands(
                            node,
                            self.unit.configured.ast.list(elements).iter().copied(),
                            awaiting::Operands::Elements,
                        )?;
                    }
                    Kind::Range { start, end, .. } => {
                        self.sequence_operands(
                            node,
                            start.into_iter().chain(end),
                            awaiting::Operands::Elements,
                        )?;
                    }
                    Kind::InlineAssembly(args) => self.assembly_children(args)?,
                    Kind::LibraryValue { value, .. } => {
                        self.scratch.work.extend(value.map(Work::Enter));
                    }
                    Kind::Repeat { value, .. } | Kind::FieldInit { value, .. } => {
                        self.scratch.work.push(Work::Enter(value));
                    }
                    Kind::Struct { fields, base, .. } => {
                        self.sequence_operands(
                            node,
                            self.unit.configured.ast.list(fields).iter().copied(),
                            awaiting::Operands::Fields { base },
                        )?;
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }
    fn discarded_local(&self, mut pattern: NodeId, mut value: NodeId) -> Result<bool, Error> {
        while let Kind::Group(inner) | Kind::Attributed { value: inner, .. } = self.kind(pattern) {
            pattern = inner;
        }
        if !matches!(self.kind(pattern), Kind::Wildcard) {
            return Ok(false);
        }
        while let Kind::Group(inner) | Kind::Attributed { value: inner, .. } = self.kind(value) {
            value = inner;
        }
        if self.projected_syntax(value) {
            return Ok(true);
        }
        if !matches!(self.kind(value), Kind::Path { .. } | Kind::Name(..)) {
            return Ok(false);
        }
        let Some(Target::Definition(definition)) = self.fact(value)?.reference else {
            return Ok(false);
        };
        // A wildcard does not read/move a place. Calls and block values still evaluate.
        Ok(matches!(
            self.report.resolution.definitions[definition.0 as usize].kind,
            DefKind::Local | DefKind::Parameter
        ))
    }
    fn choice(
        &mut self,
        node: NodeId,
        condition: NodeId,
        yes_value: Option<NodeId>,
        no_value: Option<NodeId>,
    ) -> Result<(), Error> {
        let branch_exit = if matches!(self.kind(node), Kind::If { .. }) {
            Some(self.boundary_range(node, scopes::Kind::IfThen)?)
        } else {
            None
        };
        let merge = self.merge(node)?;
        let yes = self.new_block(node)?;
        let no = self.new_block(node)?;
        let join = self.new_block(node)?;
        self.scratch.work.push(Work::Join {
            node,
            target: join,
            merge,
            control: false,
        });
        for (target, value) in [(no, no_value), (yes, yes_value)] {
            self.scratch.work.push(Work::Arm {
                node: value,
                source: node,
                merge,
                target: join,
                base: self.scratch.live.len(),
                scope_exit: if target == yes { branch_exit } else { None },
            });
            if let Some(value) = value
                && value != condition
            {
                self.scratch.work.push(Work::Enter(value));
            }
            self.scratch.work.push(Work::Switch(target));
        }
        self.scratch.work.push(Work::Branch {
            node,
            condition,
            yes,
            no,
            base: self.scratch.live.len(),
            failure_exit: branch_exit,
        });
        self.scratch.work.push(Work::Enter(condition));
        Ok(())
    }
    fn loop_body(
        &mut self,
        node: NodeId,
        body: NodeId,
        condition: Option<NodeId>,
    ) -> Result<(), Error> {
        let scope_exit = self.boundary_range(node, scopes::Kind::Iteration)?;
        let merge = self.merge(node)?;
        let header = self.new_block(node)?;
        let exit = self.new_block(node)?;
        self.scratch.controls.insert(
            node,
            Control {
                exit,
                repeat: Some(header),
                merge,
                live_base: self.scratch.live.len(),
                scope: self.node_scope(node)?,
            },
        );
        self.terminate(node, Terminator::Jump(header));
        self.scratch.work.push(Work::Join {
            node,
            target: exit,
            merge,
            control: true,
        });
        self.scratch.work.push(Work::Repeat {
            node,
            target: header,
            scope_exit,
        });
        self.scratch.work.push(Work::Enter(body));
        if let Some(condition) = condition {
            let block = self.new_block(body)?;
            self.scratch.work.push(Work::Switch(block));
            self.scratch.work.push(Work::Branch {
                node,
                condition,
                yes: block,
                no: exit,
                base: self.scratch.live.len(),
                failure_exit: Some(scope_exit),
            });
            self.scratch.work.push(Work::Enter(condition));
        }
        self.scratch.work.push(Work::Switch(header));
        Ok(())
    }
    fn local_place(&self, node: NodeId, definition: DefId) -> Result<Place, Error> {
        self.scratch.definitions[definition.0 as usize]
            .map(Place::Local)
            .ok_or_else(|| self.error(node, "missing local place"))
    }
    fn path(&mut self, node: NodeId) -> Result<Rvalue, Error> {
        if let Some(value) = crate::sema::primitive_constants::selected(
            self.facts,
            NodeKey {
                file: self.source.file,
                node,
            },
        )
        .map_err(|e| self.error(node, e))?
        {
            use crate::sema::primitive_constants::Value as Member;
            return match value {
                Member::Argument(_, id) => Ok(Rvalue::ConstArgument(id)),
                Member::Float(_, bits) => self.scalar_rvalue(node, Scalar::Float(bits)),
            };
        }
        if let Some(Operation::Construct { variant }) = self.fact(node)?.operation {
            let start = self.index(node, self.body.arguments.len())?;
            return Ok(Rvalue::Aggregate {
                variant: Some(variant),
                fields: ValueList { start, end: start },
            });
        }
        let Some(Target::Definition(definition)) = self.fact(node)?.reference else {
            return Err(self.error(node, "missing resolved value identity"));
        };
        Ok(
            match self.report.resolution.definitions[definition.0 as usize].kind {
                DefKind::Local | DefKind::Parameter => {
                    Rvalue::Read(self.local_place(node, definition)?)
                }
                DefKind::Function | DefKind::Constructor | DefKind::Variant => {
                    Rvalue::Function(definition)
                }
                DefKind::Const => {
                    if let Some(&instance) = self.facts.constant_uses.get(&NodeKey {
                        file: self.source.file,
                        node,
                    }) {
                        Rvalue::AssociatedConstant(instance)
                    } else {
                        Rvalue::Constant(definition)
                    }
                }
                DefKind::Generic => Rvalue::ConstArgument(
                    *self
                        .facts
                        .generics
                        .constants
                        .get(&definition)
                        .ok_or_else(|| self.error(node, "missing const parameter value"))?,
                ),
                DefKind::Static => Rvalue::Read(self.static_place(node, definition)?),
                _ => return Err(self.error(node, "unsupported resolved body value")),
            },
        )
    }
    fn literal_value(&mut self, node: NodeId, ty: TypeId) -> Result<ValueId, Error> {
        if matches!(
            self.facts.types.kind(ty),
            Some(crate::types::Kind::Reference { .. })
        ) {
            let key = NodeKey {
                node,
                ..self.source
            };
            let text = self
                .facts
                .text_literals
                .get(&key)
                .copied()
                .ok_or_else(|| self.error(node, "missing selected text literal"))?;
            return self.evaluate(node, ty, Rvalue::Text(text));
        }
        let scalar = self
            .fact(node)?
            .scalar
            .ok_or_else(|| self.error(node, "missing scalar value"))?;
        let value = self.scalar_rvalue(node, scalar)?;
        self.evaluate(node, ty, value)
    }
    fn scalar_rvalue(&mut self, node: NodeId, scalar: Scalar) -> Result<Rvalue, Error> {
        let id = ScalarId(self.index(node, self.body.scalars.len())?);
        self.body.scalars.push(scalar);
        Ok(Rvalue::Scalar(id))
    }
    fn finish(&mut self, node: NodeId) -> Result<(), Error> {
        let ty = self.ty(node)?;
        let value = match self.kind(node) {
            Kind::Closure { .. }
                if self
                    .facts
                    .generator_block(NodeKey {
                        node,
                        ..self.source
                    })
                    .is_some() =>
            {
                return self.construct_generator(node);
            }
            Kind::Closure { .. } => self.closure_value(node, ty)?,
            Kind::Tuple(elements) if elements.start != elements.end => {
                self.aggregate_elements(node, elements)?
            }
            Kind::InlineAssembly(args) => return self.finish_assembly(node, args),
            Kind::OffsetOf { .. } => self.offset_value(node)?,
            Kind::LibraryValue { value, .. } => self.library_value(node, value)?,
            Kind::Array(elements) => self.aggregate_elements(node, elements)?,
            Kind::Repeat { value, .. } => self.repeat(node, value)?,
            Kind::Range { start, end, .. } => self.range_value(node, start, end)?,
            Kind::Struct { fields, base, .. } => self.construct(node, fields, base)?,
            Kind::FieldInit { value, .. }
            | Kind::Group(value)
            | Kind::Attributed { value, .. }
            | Kind::Label { value, .. }
            | Kind::ConstClosure { closure: value, .. } => self.value(value)?,
            Kind::Literal(_) => self.literal_value(node, ty)?,
            Kind::Path { .. }
            | Kind::Name(..)
            | Kind::Qualified { .. }
            | Kind::PatternEndpoint { .. } => {
                let value = self.path(node)?;
                self.evaluate(node, ty, value)?
            }
            Kind::EmptyStatement | Kind::Item(_) | Kind::Statement { .. } => self.unit(node)?,
            Kind::Tuple(list) if list.start == list.end => self.unit(node)?,
            Kind::Let {
                mut pattern, value, ..
            } => {
                while let Kind::Group(inner) | Kind::Attributed { value: inner, .. } =
                    self.kind(pattern)
                {
                    pattern = inner;
                }
                let local = self.binding(pattern, self.ty(pattern)?, LocalKind::Binding)?;
                if let (Some(local), Some(value)) = (local, value) {
                    self.store(node, Place::Local(local), self.value(value)?)?;
                }
                self.unit(node)?
            }
            Kind::Unary {
                op: crate::syntax::ast::Unary::Try,
                operand,
            } => self.question_mark(node, operand)?,
            Kind::Unary {
                op: crate::syntax::ast::Unary::Await,
                operand,
            } => self.awaiting(node, operand)?,
            Kind::Unary { operand, .. } => self.unary_value(node, operand)?,
            Kind::Binary { left, right, .. } => self.binary(node, left, right, None)?,
            Kind::Cast { value, .. } => match self.fact(node)?.operation {
                Some(Operation::Cast { kind, .. }) => self.cast_value(node, value, ty, kind)?,
                Some(Operation::CoercionCast { source, target }) => {
                    self.coercion_cast_value(node, value, source, target)?
                }
                _ => return Err(self.error(node, "missing cast selection")),
            },
            Kind::Call { callee, arguments } => self.call(node, callee, arguments)?,
            Kind::MethodCall { arguments, .. } | Kind::GenericMethodCall { arguments, .. } => {
                self.method_call(node, arguments)?
            }
            Kind::Return(value) => {
                let value = if let Some(value) = value {
                    self.value(value)?
                } else {
                    self.unit(node)?
                };
                self.return_value(node, value, self.node_scope(node)?)?;
                return Ok(());
            }
            Kind::Yield(value) => self.yield_item(node, value)?,
            Kind::Break { value, .. } => {
                self.transfer(node, value)?;
                return Ok(());
            }
            Kind::Continue(_) => {
                self.transfer(node, None)?;
                return Ok(());
            }
            _ => return Err(self.error(node, "unsupported typed body syntax")),
        };
        if ty == TypeId::NEVER {
            self.terminate(node, Terminator::Unreachable);
        }
        self.save(node, value)?;
        Ok(())
    }
    fn binary(
        &mut self,
        node: NodeId,
        left: NodeId,
        right: NodeId,
        saved: Option<ValueId>,
    ) -> Result<ValueId, Error> {
        if self.fact(node)?.operation == Some(Operation::Destructure) {
            return self.unit(node);
        }
        if let Some(value) = self.language_call(node, &[left, right])? {
            return Ok(value);
        }
        let operator = match self.fact(node)?.operation {
            Some(Operation::Binary { operator, .. }) => Some(operator),
            Some(Operation::Assign { operator, .. } | Operation::AssignPlace { operator, .. }) => {
                operator
            }
            _ => None,
        };
        let operands = if matches!(operator, Some(Op::Slash | Op::Percent)) {
            self.binary_operands(left, right)?
        } else {
            crate::body::ir::BinaryOperands::NotRequired
        };
        let right = self.value(right)?;
        match self.fact(node)?.operation {
            Some(Operation::AssignPlace {
                operator, left: ty, ..
            }) => {
                let place = self
                    .pop_place(node)?
                    .ok_or_else(|| self.error(node, "missing assignment place"))?;
                let value = if let Some(operator) = operator {
                    let left = self.evaluate(node, ty, Rvalue::Read(place))?;
                    self.evaluate(
                        node,
                        ty,
                        Rvalue::Binary {
                            operands,
                            operator,
                            left,
                            right,
                        },
                    )?
                } else {
                    right
                };
                self.assign_with_cleanup(node, place, value)?;
                self.unit(node)
            }
            Some(Operation::Binary { operator, .. }) => self.evaluate(
                node,
                self.ty(node)?,
                Rvalue::Binary {
                    operands,
                    operator,
                    left: saved.map_or_else(|| self.value(left), Ok)?,
                    right,
                },
            ),
            Some(Operation::Assign {
                target,
                operator,
                left: ty,
                ..
            }) => {
                let place = match self.captured_place(left)? {
                    environments::Access::Place(place) => place,
                    environments::Access::Ordinary => self.local_place(node, target)?,
                    environments::Access::Uncaptured => {
                        return Err(self.error(left, "assignment has no covering capture"));
                    }
                };
                let value = if let Some(operator) = operator {
                    // Primitive compound assignment evaluates the RHS before reading the place.
                    let left = self.evaluate(node, ty, Rvalue::Read(place))?;
                    self.evaluate(
                        node,
                        ty,
                        Rvalue::Binary {
                            operands,
                            operator,
                            left,
                            right,
                        },
                    )?
                } else {
                    right
                };
                self.assign_with_cleanup(node, place, value)?;
                self.unit(node)
            }
            _ => Err(self.error(node, "missing binary selection")),
        }
    }
    fn call(&mut self, node: NodeId, callee: NodeId, arguments: List) -> Result<ValueId, Error> {
        if let Some(selected) = self.invocation(node) {
            let receiver = self
                .scratch
                .receivers
                .remove(&node)
                .ok_or_else(|| self.error(node, "missing call operator receiver"))?;
            if let Some(kind) = selected.kind {
                return self.invoke_operator(node, kind, receiver, arguments);
            }
            return self.invoke(node, receiver, arguments, None);
        }
        self.invoke(node, self.value(callee)?, arguments, None)
    }
    fn invoke(
        &mut self,
        node: NodeId,
        callee: ValueId,
        arguments: List,
        receiver: Option<ValueId>,
    ) -> Result<ValueId, Error> {
        let signature = if let Some(Operation::Call { signature, .. }) = self.fact(node)?.operation
        {
            signature
        } else {
            self.receiver_call_signature(node, callee)?
        };
        let arguments = self.call_inputs(node, arguments, receiver)?;
        if let Some(operation) = self.intrinsic_call(node, callee, arguments)? {
            return self.evaluate(node, self.ty(node)?, operation);
        }
        self.evaluate(
            node,
            self.ty(node)?,
            Rvalue::Call {
                signature,
                callee,
                arguments,
            },
        )
    }
    fn transfer(&mut self, node: NodeId, value: Option<NodeId>) -> Result<(), Error> {
        let Some(Operation::Transfer { target, continuing }) = self.fact(node)?.operation else {
            return Err(self.error(node, "missing control-transfer target"));
        };
        let control = *self
            .scratch
            .controls
            .get(&target)
            .ok_or_else(|| self.error(node, "inactive control-transfer target"))?;
        let target = if continuing {
            control
                .repeat
                .ok_or_else(|| self.error(node, "continue without loop header"))?
        } else {
            if let Some(local) = control.merge {
                let value = if let Some(value) = value {
                    self.value(value)?
                } else {
                    self.unit(node)?
                };
                self.store(node, Place::Local(local), value)?;
            }
            control.exit
        };
        self.exit_scopes_with_result(
            node,
            ScopeRange {
                inner: self.node_scope(node)?,
                outer: Some(control.scope),
            },
            control.merge.filter(|_| !continuing).map(Place::Local),
        )?;
        self.cleanup(node, control.live_base)?;
        self.terminate(node, Terminator::Jump(target));
        Ok(())
    }
}

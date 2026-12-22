use super::super::caller::CallSite;
use super::super::declarations::generics::{Argument, ConstArgument};
use super::super::declarations::traits::constants::ConstantUse;
use super::super::patterns::{Capture, Edges, Kind, Match, Member, PatternId};
use super::places::RawPlace;
use super::places::{Place, SliceView, StorageProjection};
use super::{
    AggregateOp, BinaryOp, BodyEvaluation, Checker, Children, ClosureId, ConstantPointer, DefId,
    Evaluation, ExpansionError, Function, HashMap, Key, MethodCall, Missing, NodeId, NonZeroU32,
    Operation, PointerAddress, Primitive, Result, Sequence, Shape, Site, Syntax, Task, TypeId,
    TypedValue, Types, Use, Value, pop_value, ranks, statements, store,
};
use crate::names::source_bindings::Role;
use crate::names::types::FactResult;
use crate::on_demand::OnDemand;

#[derive(Clone, Copy)]
struct PatternInput<'a> {
    value: Value,
    storage: PatternStorage<'a>,
}

#[derive(Clone, Copy)]
enum PatternStorage<'a> {
    Place(Place),
    Slice { view: SliceView, owned: bool },
    // Decision tests carry a stack path. Only a reference binding needs a
    // retained storage location for that path.
    Projection(&'a PatternStorage<'a>, TypeId, StorageProjection),
}

#[derive(Clone, Copy)]
pub(super) struct Call {
    pub(super) def: DefId,
    pub(super) item: TypeId,
    pub(super) source: Site,
    pub(super) method: Option<MethodCall>,
}

impl Call {
    pub(super) fn direct(def: DefId, item: TypeId, source: Site) -> Self {
        Self {
            def,
            item,
            source,
            method: None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum ConstantFrame {
    Callable(TypeId),
    Associated(ConstantUse),
}

impl ConstantFrame {
    pub(super) fn parts(self, types: &Types) -> Option<(DefId, store::List, store::List)> {
        match self {
            Self::Callable(item) => super::metadata::constant_application(types, item),
            Self::Associated(use_) => Some((use_.declaration, use_.arguments, use_.lifetimes)),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum SlotBinding {
    Named(DefId, Option<u32>),
    Parameter { slot: u32, ty: TypeId },
}

#[derive(Default)]
pub(super) struct Control {
    pub(super) locals: HashMap<DefId, u32>,
    pub(super) bindings: Vec<SlotBinding>,
    pub(super) slots: Vec<Value>,
    pub(super) roots: Vec<Option<NonZeroU32>>,
    pub(super) calls: Vec<(Site, ConstantFrame)>,
    pub(super) closure_receivers: Vec<(usize, Place)>,
    callers: Vec<(usize, CallSite)>,
    pub(super) specialized: HashMap<(ConstantFrame, TypeId), TypeId>,
    pub(super) imported_inline:
        HashMap<(ConstantFrame, crate::names::metadata::InlineId), TypedValue>,
    pub(super) imported_promotions:
        Option<Box<HashMap<(ConstantFrame, crate::names::metadata::InlineId), u32>>>,
    pub(super) trait_calls: Option<Box<super::const_traits::Calls>>,
    call_arguments: Vec<(DefId, Value)>,
    guards: Option<Box<Guards>>,
    pattern_moves: OnDemand<Vec<(usize, Site, Place)>>,
}

#[derive(Default)]
pub(super) struct PatternIndex {
    roots: PatternSites<PatternId>,
    matches: PatternSites<Match>,
    conditions: PatternSites<PatternId>,
    qualification: Vec<PatternId>,
    // Wildcards in patterns that const evaluation tests. A constant pattern
    // is one until it is expanded, which checks it for raw pointers.
    constant_wildcards: Vec<Site>,
    // The constants that placeholder patterns stand for until expansion.
    pending_constants: PatternSites<DefId, PatternId>,
}

struct PatternSites<T, K = Site> {
    indexed: usize,
    last: Option<K>,
    sites: HashMap<K, T>,
}

impl<T, K> Default for PatternSites<T, K> {
    fn default() -> Self {
        Self {
            indexed: 0,
            last: None,
            sites: HashMap::default(),
        }
    }
}

impl<T: Copy, K: Copy + Eq + std::hash::Hash> PatternSites<T, K> {
    fn get<R>(&mut self, rows: &[R], site: K, entry: impl Fn(&R) -> (K, T)) -> Option<T> {
        // Queries can append more checked bodies while the evaluator runs.
        // Opaque body checking can temporarily replace the current table.
        if self.indexed != 0 && rows.get(self.indexed - 1).map(|row| entry(row).0) != self.last {
            self.sites.clear();
            self.indexed = 0;
        }
        self.sites.extend(rows[self.indexed..].iter().map(&entry));
        self.indexed = rows.len();
        self.last = rows.last().map(|row| entry(row).0);
        self.sites.get(&site).copied()
    }
}

#[derive(Default)]
struct PatternChoices {
    path: Vec<(usize, usize)>,
    used: usize,
}

impl PatternChoices {
    fn advance(&mut self) -> bool {
        self.path.truncate(self.used);
        while let Some((choice, end)) = self.path.last_mut() {
            *choice += 1;
            if *choice < *end {
                self.used = 0;
                return true;
            }
            self.path.pop();
        }
        self.used = 0;
        false
    }
}

struct GuardAttempt {
    site: Site,
    place: Place,
    arm: usize,
    mark: usize,
    choices: PatternChoices,
}

#[derive(Default)]
struct Guards {
    pending: Vec<GuardAttempt>,
    scratch: PatternChoices,
}

impl Guards {
    fn recycle(&mut self, mut choices: PatternChoices) {
        if choices.path.capacity() >= self.scratch.path.capacity() {
            choices.path.clear();
            choices.used = 0;
            self.scratch = choices;
        }
    }
}

impl Control {
    pub(super) fn pop_call(&mut self) {
        if self
            .callers
            .last()
            .is_some_and(|&(depth, _)| depth == self.calls.len())
        {
            self.callers.pop();
        }
        if self
            .closure_receivers
            .last()
            .is_some_and(|&(depth, _)| depth == self.calls.len())
        {
            self.closure_receivers.pop();
        }
        self.calls.pop();
    }

    pub(super) fn bind(&mut self, def: DefId, value: Value) {
        let id = self.push_slot(value);
        self.bindings
            .push(SlotBinding::Named(def, self.locals.insert(def, id)));
    }

    fn push_slot(&mut self, value: Value) -> u32 {
        let id = crate::arena_index::offset(self.slots.len());
        self.slots.push(value);
        self.roots.push(None);
        id
    }

    pub(super) fn restore(&mut self, mark: usize) {
        if let Some(moves) = self.pattern_moves.get_mut() {
            moves.truncate(moves.partition_point(|&(binding, ..)| binding <= mark));
        }
        while self.bindings.len() > mark
            && let Some(binding) = self.bindings.pop()
        {
            self.slots.pop();
            self.roots.pop();
            let SlotBinding::Named(def, previous) = binding else {
                continue;
            };
            if let Some(previous) = previous {
                self.locals.insert(def, previous);
            } else {
                self.locals.remove(&def);
            }
        }
    }
}

fn item_def(types: &Types, item: TypeId) -> DefId {
    let Shape::Item(def, ..) = types.get(item) else {
        unreachable!()
    };
    def
}

impl Evaluation<'_, '_> {
    pub(super) fn caller_origin(&self, site: CallSite) -> CallSite {
        if let Some(control) = &self.control
            && let Some(&(depth, caller)) = control.callers.last()
            && depth == control.calls.len()
        {
            caller
        } else {
            site
        }
    }

    pub(super) fn tracked_call_origin(&self, def: DefId, site: CallSite) -> Option<CallSite> {
        (self.checker.typed.caller_layout.is_some() && self.checker.typed.tracks_caller(def))
            .then(|| self.caller_origin(site))
    }

    pub(super) fn retain_caller(&mut self, caller: Option<CallSite>) -> FactResult<()> {
        if let Some(caller) = caller {
            let control = self
                .control
                .as_mut()
                .ok_or(Missing("constant control stack"))?;
            control.callers.push((control.calls.len(), caller));
        }
        Ok(())
    }

    pub(super) fn local_slot(&self, site: Site) -> Option<u32> {
        let control = self.control.as_ref()?;
        let def = self.checker.references.get(&site)?;
        control.locals.get(def).copied()
    }

    pub(super) fn local_constant(&self, site: Site) -> Option<Value> {
        Some(self.control.as_ref()?.slots[self.local_slot(site)? as usize])
    }

    pub(super) fn const_local_definition(&self, site: Site) -> Option<DefId> {
        self.checker.references.get(&site).copied().filter(|&def| {
            matches!(
                self.checker.graph.def(def).kind,
                crate::names::Kind::Local | crate::names::Kind::Parameter
            )
        })
    }

    pub(super) fn const_call(&self, source: Site, mut callee: Site) -> Option<Call> {
        if !self.checker.constants.calls {
            return None;
        }
        let method = self.checker.typed.associated.calls.get(&source).copied();
        let item = if let Some(method) = method {
            method.callable
        } else {
            loop {
                callee = match self.checker.syntax(callee) {
                    Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => callee.child(inner),
                    Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..) => break,
                    _ => return None,
                };
            }
            self.constant_type(callee)
        };
        self.const_item_call(source, item, method)
    }

    pub(super) fn const_item_call(
        &self,
        source: Site,
        item: TypeId,
        method: Option<MethodCall>,
    ) -> Option<Call> {
        let Shape::Item(def, ..) = self.checker.typed.types.get(item) else {
            return None;
        };
        (self.checker.const_facts.functions.contains_key(&def)
            || self.checker.typed.imported_const_functions.contains(&def)
            || self.const_trait_call(def).is_some()
            || self.slice_length_intrinsic(def)
            || self.checker.graph.memory_op(def).is_some()
            || self.checker.graph.atomic_op(def).is_some()
            || self
                .checker
                .graph
                .source_intrinsic(def)
                .is_some_and(|op| op.direct() && op.const_callable()))
        .then_some(Call {
            def,
            item,
            source,
            method,
        })
    }

    pub(super) fn const_range_call(&self, source: Site) -> Option<Call> {
        let Operation::OperatorCall(item, _) = self.operations.get(&source).copied()? else {
            return None;
        };
        let Shape::Item(def, ..) = self.checker.typed.types.get(item) else {
            return None;
        };
        (self.checker.const_facts.functions.contains_key(&def)
            || self.checker.typed.imported_const_functions.contains(&def))
        .then_some(Call {
            def,
            item,
            source,
            method: None,
        })
    }

    pub(super) fn operator_call_kind(&self, source: Site) -> Option<(TypeId, Use)> {
        match self.operations.get(&source).copied()? {
            Operation::ComparisonCall(item, _) => Some((item, Use::Place)),
            Operation::OperatorCall(item, _) => Some((item, Use::Value)),
            _ => None,
        }
    }

    pub(super) fn validate_const_operator(
        &mut self,
        site: Site,
        operands: &[NodeId],
        (key, root): (Key, Site),
        (promotion, context): (bool, Option<BodyEvaluation>),
    ) -> Result<()> {
        let (item, usage) = self
            .operator_call_kind(site)
            .ok_or(Missing("operator call kind"))?;
        let call = self
            .const_item_call(site, item, None)
            .filter(|call| {
                !promotion
                    || self
                        .checker
                        .graph
                        .policy_flag(call.def, crate::names::api_policy::PROMOTABLE)
            })
            .ok_or_else(|| self.non_const_call(root, context))?;
        self.require_const_call(call, root, key)?;
        if let Key::Initializer(index) = key {
            self.initializer_calls.insert(index);
        }
        self.syntax.extend(
            operands
                .iter()
                .rev()
                .map(|&operand| (site.child(operand), usage)),
        );
        Ok(())
    }

    pub(super) fn queue_const_operator(
        &mut self,
        site: Site,
        (item, usage): (TypeId, Use),
        operands: &[NodeId],
    ) -> Result<()> {
        use super::places::Task as PlaceTask;

        let call = self
            .const_item_call(site, item, None)
            .ok_or_else(|| self.non_const_call(site, None))?;
        self.tasks.push(Task::InvokeConst(call));
        for &operand in operands.iter().rev() {
            let operand = site.child(operand);
            if usage == Use::Place {
                self.tasks.extend([
                    Task::Place(PlaceTask::Borrow {
                        source: operand,
                        operand,
                        mutable: false,
                    }),
                    Task::Place(PlaceTask::Eval(operand)),
                ]);
            } else {
                self.tasks.push(Task::Eval(operand));
            }
        }
        Ok(())
    }

    pub(super) fn validate_const_range(
        &mut self,
        key: Key,
        root: Site,
        site: Site,
        promotion: bool,
        context: Option<BodyEvaluation>,
    ) -> Result<()> {
        let call = self
            .const_range_call(site)
            .filter(|call| {
                !promotion
                    || self
                        .checker
                        .graph
                        .policy_flag(call.def, crate::names::api_policy::PROMOTABLE)
            })
            .ok_or_else(|| self.non_const_call(root, context))?;
        if let Key::Initializer(index) = key {
            self.initializer_calls.insert(index);
        }
        self.require_const_call(call, root, key)
    }

    pub(super) fn require_const_call(
        &mut self,
        mut call: Call,
        root: Site,
        key: Key,
    ) -> Result<()> {
        let scope = self.const_call_scope(key);
        let body = match key {
            Key::Function(owner) => Some(owner),
            _ => None,
        };
        self.require_const_api(call.source, call.def, body)?;
        self.validate_const_callable_bounds(call.source, call.item, scope)?;
        if let Some(trait_def) = self.const_trait_call(call.def) {
            let Some(item) = self.validate_const_trait_call(call, trait_def, key)? else {
                return Ok(());
            };
            if self.const_tuple_clone_result(item).is_some() || self.is_const_trivial_clone(item) {
                return Ok(());
            }
            call.def = item_def(&self.checker.typed.types, item);
        }
        let memory = self.checker.graph.memory_op(call.def);
        if memory.is_some_and(crate::names::external::MemoryOp::runtime_only)
            || self.checker.graph.atomic_op(call.def).is_some()
        {
            return Err(self.checker.error(
                root,
                "runtime-only intrinsic is not allowed during constant evaluation",
            ));
        }
        if memory.is_some()
            || self
                .checker
                .graph
                .source_intrinsic(call.def)
                .is_some_and(|op| op.direct() && op.const_callable())
        {
            return Ok(());
        }
        if self.slice_length_intrinsic(call.def) {
            return Ok(());
        }
        if self.const_panic_hook(call.def) {
            return self.validate_const_panic_payload(call.source, call.def, call.item);
        }
        if self
            .checker
            .typed
            .imported_const_functions
            .contains(&call.def)
        {
            return Ok(());
        }
        let key = Key::Function(call.def);
        self.require_facts(key)?;
        let function = self
            .checked_const_body(call.def)
            .ok_or(Missing("checked constant body"))?;
        self.eligibility.push((key, function.body));
        Ok(())
    }

    // Type inference may retain a comparison call when the RHS was
    // initially unknown. Once both inputs resolve to the same primitive,
    // the operator has the same stability as a directly typed comparison.
    // An explicit call to the trait method still uses the library policy.
    fn primitive_comparison(&self, site: Site) -> bool {
        let Some(&Operation::ComparisonCall(_, signature)) = self.operations.get(&site) else {
            return false;
        };
        let types = &self.checker.typed.types;
        let Shape::Function { parameters, .. } = types.get(signature) else {
            return false;
        };
        let &[left, right] = types.lists.get(parameters) else {
            return false;
        };
        let (Shape::Reference(_, _, a), Shape::Reference(_, _, b)) =
            (types.get(left), types.get(right))
        else {
            return false;
        };
        a == b
            && matches!(
                types.get(a),
                Shape::Primitive(
                    Primitive::Integer(_) | Primitive::Float(_) | Primitive::Bool | Primitive::Char
                )
            )
    }

    pub(super) fn require_const_api(
        &self,
        source: Site,
        def: DefId,
        body: Option<DefId>,
    ) -> Result<()> {
        let graph = self.checker.graph;
        // A primitive comparison is a builtin operator, without the
        // library's feature gate or const-stability policy.
        let primitive = self.primitive_comparison(source);
        if !primitive && let Some(feature) = graph.unavailable_const_feature(def, source, body) {
            return Err(self.checker.error(
                source,
                format!("use of unstable library API requires feature `{feature}`"),
            ));
        }
        // Inline constants must be const-evaluable and authorized at
        // their definition. Their calls are resolved before the enclosing
        // function is exposed to stable const callers.
        if self.inline_validation_base.is_none()
            && !primitive
            && let Some(body) = body
            && let Some(owner) = self.checker.typed.const_call_scope(body)
            && !graph.const_stable_body_can_call(owner, body, def, source)
        {
            return Err(self.checker.error(
                source,
                "const-stable body calls a function without const-stable API policy",
            ));
        }
        Ok(())
    }

    pub(super) fn execution_diagnostic_site(&self, site: Site) -> Site {
        self.control.as_ref().and_then(|control| control.calls.last().map(|&(source, _)| source))
            .or_else(|| self.memory_source.filter(|&root| matches!(self.checker.syntax(root), Syntax::Block(crate::syntax::BlockFlavor::Const, ..))))
            .or_else(|| self.executed_associated_initializer().filter(|&root| {
                matches!(self.checker.syntax(root), Syntax::Block(_, statements, _)
                    if self.checker.children(root, statements).any(|site| self.checker.active(site)))
            }))
            .unwrap_or(site)
    }

    pub(super) fn const_callable_body(&self) -> Option<Site> {
        let &(_, ConstantFrame::Callable(item)) = self.control.as_ref()?.calls.last()? else {
            return None;
        };
        let Shape::Item(def, ..) = self.checker.typed.types.get(item) else {
            return None;
        };
        self.checked_const_body(def).map(|function| function.body)
    }

    pub(super) fn memory_diagnostic_site(&self, fallback: Site) -> Site {
        self.memory_use_site().unwrap_or(fallback)
    }

    pub(super) fn memory_use_site(&self) -> Option<Site> {
        self.control
            .as_ref()
            .and_then(|control| control.calls.last().map(|&(source, _)| source))
            .or(self.memory_source)
    }

    pub(super) fn queue_const_call(
        &mut self,
        receiver: Site,
        call: Call,
        arguments: Children,
    ) -> Result<()> {
        use super::places::Task as Place;
        self.tasks.push(Task::InvokeConst(call));
        self.tasks.extend(
            self.checker
                .children(call.source, arguments)
                .rev()
                .filter_map(|site| self.checker.graph.unwrapped(site))
                .map(Task::Eval),
        );
        if let Some(method) = call.method {
            if let Some(borrow) = method.borrow {
                let mutable = matches!(
                    self.checker.typed.types.get(borrow),
                    Shape::Reference(true, ..)
                );
                self.tasks.push(Task::Place(Place::Borrow {
                    source: receiver,
                    operand: receiver,
                    mutable,
                }));
            } else {
                self.tasks.push(Task::Place(Place::Read(receiver)));
            }
            self.queue_deref_steps(
                call.source,
                receiver,
                self.deref_call_steps(call.source),
                method.dereferences,
            )?;
        }
        Ok(())
    }

    fn slice_length_intrinsic(&self, def: DefId) -> bool {
        self.checker
            .graph
            .slice_length
            .is_some_and(|length| length.method == def)
    }

    /// rustc evaluates a constant `panic_fmt` call as the source
    /// `const_panic_fmt` body, which reads the payload and stops at the
    /// `panic_display` hook. Returns that body's item.
    pub(super) fn const_panic_redirect(
        &mut self,
        source: Site,
        def: DefId,
    ) -> Result<Option<TypeId>> {
        if self.checker.graph.role(Role::PanicFmt) != Some(def) {
            return Ok(None);
        }
        let Some(target) = self.checker.graph.role(Role::ConstPanicFmt) else {
            return Ok(None);
        };
        if self.checker.typed.definitions[target.index()].is_none()
            && let super::query::Access::Query(checker) | super::query::Access::Complete(checker) =
                &mut self.checker
        {
            checker.demand_imported_declaration(target, source)?;
        }
        Ok(self.checker.typed.definitions[target.index()].filter(|_| {
            self.checker
                .typed
                .imported_const_functions
                .contains(&target)
        }))
    }

    pub(super) fn const_panic_hook(&self, def: DefId) -> bool {
        self.checker.graph.role(Role::PanicFmt) == Some(def)
            || self.checker.graph.role(Role::PanicDisplay) == Some(def)
            || self.checker.graph.role(Role::BeginPanic) == Some(def)
    }

    pub(super) fn validate_const_panic_payload(
        &self,
        source: Site,
        def: DefId,
        item: TypeId,
    ) -> Result<()> {
        if self.checker.graph.role(Role::BeginPanic) != Some(def) {
            return Ok(());
        }
        let types = &self.checker.typed.types;
        if let Shape::Item(_, signature, ..) = types.get(item)
            && let Shape::Function { parameters, .. } = types.get(signature)
            && let [payload] = types.lists.get(parameters)
            && matches!(types.get(*payload), Shape::Reference(false, _, referent)
                if matches!(types.get(referent), Shape::Primitive(Primitive::Str)))
        {
            return Ok(());
        }
        Err(self.checker.error(
            source,
            "argument to `panic!()` in a const context must have type `&str`",
        ))
    }

    pub(super) fn const_panic(&self, source: Site) -> ExpansionError {
        self.checker.error(source, "constant evaluation panicked")
    }

    pub(super) fn invoke_const(&mut self, call: Call, root: Site) -> Result<()> {
        if self.slice_length_intrinsic(call.def) {
            return self.const_slice_length(call.source);
        }
        let item = self.specialize_call_type(call.source, call.item)?;
        let item = self.specialize_associated_type(call.source, item)?;
        self.validate_const_callable_bounds(call.source, item, None)?;
        let item = self.select_const_trait_item(call.source, item)?;
        if let Some(ty) = self.const_drop_target(call.source, item)? {
            let receiver = pop_value(&mut self.values)?;
            self.const_drop_reference(call.source, receiver, ty)?;
            self.push_const_unit();
            return Ok(());
        }
        if self.is_const_trivial_clone(item) {
            let receiver = pop_value(&mut self.values)?;
            let result = self.const_trivial_clone(call.source, receiver)?;
            self.values.push(result);
            return Ok(());
        }
        if let Some(tuple) = self.const_tuple_clone_result(item) {
            let receiver = pop_value(&mut self.values)?;
            self.queue_tuple_clone(call.source, tuple, receiver);
            return Ok(());
        }
        let mut def = item_def(&self.checker.typed.types, item);
        let item = match self.const_panic_redirect(call.source, def)? {
            Some(target) => {
                def = item_def(&self.checker.typed.types, target);
                target
            }
            None => item,
        };
        if self.const_panic_hook(def) {
            self.validate_const_panic_payload(call.source, def, item)?;
            return Err(self.const_panic(call.source));
        }
        if let Some(operation) = self.checker.graph.memory_op(def) {
            return self.const_memory(operation, item, self.memory_diagnostic_site(root));
        }
        if let Some(operation) = self
            .checker
            .graph
            .source_intrinsic(def)
            .filter(|operation| operation.eval_intrinsic())
        {
            return self.const_source_intrinsic(
                item,
                call.source,
                operation,
                CallSite::Local(call.source),
            );
        }
        if self.checker.typed.imported_const_functions.contains(&def) {
            let Shape::Item(_, signature, ..) = self.checker.typed.types.get(item) else {
                unreachable!();
            };
            let Shape::Function { parameters, .. } = self.checker.typed.types.get(signature) else {
                unreachable!();
            };
            let first = self.values.len() - self.checker.typed.types.lists.get(parameters).len();
            let arguments = self.values.split_off(first);
            let value = self.execute_imported_const(
                call.source,
                CallSite::Local(call.source),
                item,
                &arguments,
                &mut 16_000_000,
            )?;
            self.values.push(value);
            return Ok(());
        }
        self.enter_const_function(call.source, def, item, None)
    }

    pub(super) fn enter_const_function(
        &mut self,
        source: Site,
        def: DefId,
        item: TypeId,
        receiver: Option<Place>,
    ) -> Result<()> {
        let Some(function) = self.checked_const_body(def) else {
            return Err(self
                .checker
                .error(source, "constant call requires an executable const body"));
        };
        // A previous query can have validated this callee and its dependencies.
        // Scalar and operation indexes belong to the current evaluation.
        if !self.indexed_functions.contains(&def) {
            let key = Key::Function(def);
            self.require_facts(key)?;
            self.index_facts(key)?;
        }
        // A value returned through impl Trait can immediately become a
        // field of a wrapper. Resolve its storage before laying out that
        // wrapper, without substituting the hidden type in the signature.
        let table = &self.checker.typed.types;
        if let Shape::Item(_, signature, ..) = table.get(item)
            && let Shape::Function { result, .. } = table.get(signature)
            && matches!(table.get(result), Shape::Opaque(..))
            && !table.has_parameters(result)
            && table.revealed(result).is_none()
            && !matches!(self.checker, super::query::Access::Read(_))
        {
            self.reveal_const_storage(source, result)?;
        }
        let typed = &self.checker.typed;
        let caller = self.tracked_call_origin(def, CallSite::Local(source));
        let control = self.control.get_or_insert_with(Box::default);
        if control.calls.len() >= 128 {
            return Err(self
                .checker
                .error(function.body, "constant execution frame limit exceeded"));
        }
        control
            .calls
            .push((function.body, ConstantFrame::Callable(item)));
        if let Some(receiver) = receiver {
            control
                .closure_receivers
                .push((control.calls.len(), receiver));
        }
        if let Some(caller) = caller {
            control.callers.push((control.calls.len(), caller));
        }
        let mark = control.bindings.len();
        let params = function.parameters.0 as usize..function.parameters.1 as usize;
        let first = self.values.len() - params.len();
        let mut arguments_to_bind = std::mem::take(&mut control.call_arguments);

        let (_, arguments, _) = super::metadata::constant_application(&typed.types, item)
            .ok_or(Missing("constant application"))?;
        // The call template includes impl parameters before the method's own
        // parameters. Its entries are sorted by definition, not by position.
        let count = typed.templates.get(&function.def).map_or(0, |template| {
            template.metadata_parameters(&typed.templates).len()
        });
        for index in 0..count {
            let typed = &self.checker.typed;
            let (def, position) =
                typed.templates[&function.def].metadata_parameters(&typed.templates)[index];
            let Some(&Argument::Const(argument)) =
                typed.types.arguments.get(arguments).get(position as usize)
            else {
                continue;
            };
            let value = match argument {
                ConstArgument::Scalar { .. }
                | ConstArgument::Aggregate { .. }
                | ConstArgument::Variant { .. } => self.bound_const_argument(argument),
                ConstArgument::Parameter(outer) => {
                    if let Some(&slot) = self
                        .control
                        .as_ref()
                        .ok_or(Missing("constant evaluation control state"))?
                        .locals
                        .get(&outer)
                    {
                        Some(
                            self.control
                                .as_ref()
                                .ok_or(Missing("constant evaluation control state"))?
                                .slots[slot as usize],
                        )
                    } else if let Some(argument) = self.associated_parameter(outer) {
                        self.bound_const_argument(argument)
                    } else {
                        return Err(self.checker.error(
                            source,
                            "constant call retains an unresolved const parameter",
                        ));
                    }
                }
                ConstArgument::Infer(_) => unreachable!(),
            }
            .ok_or_else(|| self.checker.error(source, "invalid const enum argument"))?;
            arguments_to_bind.push((def, value));
        }
        let control = self
            .control
            .as_mut()
            .ok_or(Missing("constant evaluation control state"))?;
        while let Some((def, value)) = arguments_to_bind.pop() {
            control.bind(def, value);
        }
        control.call_arguments = arguments_to_bind;
        // A pattern can depend on the callee's const arguments. Bind those
        // first, then match each already evaluated argument as a local.
        for (position, index) in params.enumerate() {
            let formal = self.checker.typed.parameters[index];
            let value = self.values[first + position];
            if let Some(def) = formal.def {
                self.control
                    .as_mut()
                    .ok_or(Missing("constant evaluation control state"))?
                    .bind(def, value);
            } else {
                let pattern = function.body.child(formal.source);
                if matches!(self.checker.syntax(pattern), Syntax::Wildcard) {
                    continue;
                }
                // Keep the unnamed argument live until its captures have
                // been dropped. A ref binding needs an address, and moved
                // fields must be absent when the remaining argument drops.
                let ty = self.specialize_call_type(pattern, formal.ty)?;
                let ty = self.specialize_associated_type(pattern, ty)?;
                let control = self
                    .control
                    .as_mut()
                    .ok_or(Missing("constant evaluation control state"))?;
                let slot = control.push_slot(value);
                control.bindings.push(SlotBinding::Parameter { slot, ty });
                let place = self.local_place(slot, ty)?;
                self.bind_const_pattern_at(pattern, place)?;
            }
        }
        self.values.truncate(first);
        self.tasks.extend([
            Task::Control(statements::Task::EndCall {
                mark,
                values: first,
                places: self.place_stack.len(),
            }),
            Task::Eval(function.body),
        ]);
        self.queue_enum_requirements(Key::Function(def));
        Ok(())
    }

    fn checked_const_body(&self, def: DefId) -> Option<Function> {
        let &index = self.checker.const_facts.functions.get(&def)?;
        let typed = &self.checker.typed;
        if def.index() >= ClosureId::FIRST_SYMBOL {
            typed
                .closure_body(def)
                .filter(|body| body.def == def)
                .or_else(|| typed.closures.get(index))
                .copied()
        } else {
            Some(typed.functions[index])
        }
    }

    pub(super) fn bind_const_pattern(&mut self, pattern: Site) -> Result<()> {
        let place = self.pop_place()?;
        self.bind_const_pattern_at(pattern, place)
    }

    fn bind_const_pattern_at(&mut self, pattern: Site, place: Place) -> Result<()> {
        let roots = &self.checker.typed.patterns.roots;
        let index = self.pattern_index.get_or_insert_with(Box::default);
        let pattern = index
            .roots
            .get(roots, pattern, |&root| root)
            .ok_or_else(|| self.unsupported_pattern(pattern))?;
        let source = self.checker.typed.patterns.nodes[pattern.index()].source;
        let value = self.pattern_place_value(place, source)?;
        let input = PatternInput {
            value,
            storage: PatternStorage::Place(place),
        };
        let mark = self.pattern_binding_mark();
        if !self.const_pattern(pattern, input, 0, None)? {
            return Err(self
                .checker
                .error(source, "constant local pattern does not match"));
        }
        self.commit_const_pattern_moves(mark)
    }

    fn const_match(&mut self, site: Site) -> Result<Match> {
        let index = self.pattern_index.get_or_insert_with(Box::default);
        index
            .matches
            .get(&self.checker.typed.patterns.matches, site, |&row| {
                (row.source, row)
            })
            .ok_or_else(|| {
                self.checker
                    .error(site, "constant match requires a checked pattern")
            })
    }

    pub(super) fn const_condition(&mut self, site: Site) -> Option<PatternId> {
        let index = self.pattern_index.get_or_insert_with(Box::default);
        index
            .conditions
            .get(&self.checker.typed.patterns.conditions, site, |row| {
                (row.source, row.pattern)
            })
    }

    pub(super) fn queue_binary_validation(
        &mut self,
        site: Site,
        op: BinaryOp,
        left: NodeId,
        right: NodeId,
        usage: Use,
    ) {
        let operand = if usage == Use::Guard && op == BinaryOp::And {
            Use::Guard
        } else {
            Use::Value
        };
        self.syntax
            .extend([(site.child(right), operand), (site.child(left), operand)]);
    }

    pub(super) fn validate_const_pattern_expression(
        &mut self,
        key: Key,
        root: Site,
        site: Site,
        syntax: Syntax,
        usage: Use,
    ) -> Result<bool> {
        let input = match syntax {
            Syntax::Match(input, _) => {
                let selected = self.const_match(site)?;
                let patterns = &self.checker.typed.patterns;
                let index = self
                    .pattern_index
                    .as_deref_mut()
                    .ok_or(Missing("pattern index"))?;
                for arm in selected.arms.indices().rev() {
                    let arm = patterns.arms[arm];
                    Self::validate_const_pattern_tests(&self.checker, index, root, arm.pattern)?;
                    self.syntax.push((arm.value, Use::Value));
                    self.syntax
                        .extend(arm.guard.map(|guard| (guard, Use::Guard)));
                }
                input
            }
            Syntax::LetCondition(_, input) if usage == Use::Guard => {
                let Some(pattern) = self.const_condition(site) else {
                    return Ok(false);
                };
                let index = self
                    .pattern_index
                    .as_deref_mut()
                    .ok_or(Missing("pattern index"))?;
                Self::validate_const_pattern_tests(&self.checker, index, root, pattern)?;
                input
            }
            _ => return Ok(false),
        };
        let input = site.child(input);
        // Only a known constructor (possibly named by a constant) proves
        // that no active field needs destruction. An ordinary call still
        // has to qualify for every variant its result type admits.
        if matches!(key, Key::Initializer(_))
            && self
                .checker
                .typed
                .types
                .needs_drop(self.constant_type(input))
            && !self.promotion_may_drop(input, &mut super::HashSet::default())
        {
            self.lifetimes.drop_free_scrutinees.insert(input);
        }
        self.syntax.push((input, Use::Place));
        Ok(true)
    }

    fn validate_const_pattern_tests(
        checker: &Checker<'_>,
        index: &mut PatternIndex,
        root: Site,
        pattern: PatternId,
    ) -> Result<()> {
        let patterns = &checker.typed.patterns;
        let work = &mut index.qualification;
        work.push(pattern);
        while let Some(pattern) = work.pop() {
            let node = patterns.nodes[pattern.index()];
            match node.kind {
                // Like `==` on raw pointers, a raw-pointer constant pattern
                // compares addresses, which const evaluation cannot do.
                Kind::Range(_) if checker.typed.types.address_pattern(node.input) => {
                    return Err(checker.error(root, super::POINTER_COMPARISON));
                }
                Kind::Wildcard => index.constant_wildcards.push(node.source),
                Kind::Text(_) if !checker.graph.requests_feature("const_cmp") => {
                    return Err(checker.error(root, super::TEXT_COMPARISON));
                }
                Kind::Bind { subpattern, .. } => work.extend(subpattern),
                Kind::Deref { pattern, .. } => work.push(pattern),
                Kind::Product { fields, .. } | Kind::Slice { fields, .. } => {
                    work.extend(fields.indices().map(|index| patterns.fields[index].pattern));
                }
                Kind::Or(edges) => work.extend_from_slice(&patterns.alternatives[edges.indices()]),
                Kind::Range(_) | Kind::Text(_) => {}
            }
        }
        Ok(())
    }

    /// The sites of wildcards in patterns that const evaluation tests.
    pub(super) fn take_constant_wildcards(&mut self) -> Vec<Site> {
        self.pattern_index
            .as_deref_mut()
            .map(|index| std::mem::take(&mut index.constant_wildcards))
            .unwrap_or_default()
    }

    /// The constant that a placeholder pattern stands for while the checker
    /// has not yet expanded it.
    fn pending_constant(&mut self, pattern: PatternId) -> Option<DefId> {
        let pending = &self.checker.typed.patterns.pending_products;
        if pending.is_empty() {
            return None;
        }
        self.pattern_index
            .get_or_insert_with(Box::default)
            .pending_constants
            .get(pending, pattern, |&(root, def)| (root, def))
    }

    /// Const evaluation can test a constant pattern before the checker
    /// expands it, as when a constant item calls a const function that
    /// matches on another constant. Evaluate the constant and expand its
    /// placeholder now, so the test compares its value. Final expansion
    /// skips a root expanded here.
    fn expand_pending_constant(&mut self, root: PatternId, def: DefId) -> Result<()> {
        let site = self.checker.typed.patterns.nodes[root.index()].source;
        let outermost = self.pattern_borrows.is_none();
        if outermost {
            self.pattern_borrows = Some(Box::default());
        }
        let value = self
            .pattern_constant(site, def)
            .and_then(|(value, source)| self.pattern_referents(source, value).map(|()| value));
        if outermost {
            self.pattern_borrows = None;
        }
        let value = value?;
        let (super::query::Access::Complete(checker) | super::query::Access::Query(checker)) =
            &mut self.checker
        else {
            return Err(self.unsupported_pattern(site));
        };
        // The pattern is tested by const evaluation, so expansion rejects a
        // raw pointer in it as for any constant-context pattern.
        self.products.expand(checker, vec![(root, value)], &[site])
    }

    pub(super) fn match_const(&mut self, site: Site) -> Result<()> {
        let place = self.pop_place()?;
        let arms = self.const_match(site)?.arms;
        self.match_const_from(site, place, arms.start as usize, None)
    }

    fn match_const_from(
        &mut self,
        site: Site,
        place: Place,
        first: usize,
        mut retry: Option<PatternChoices>,
    ) -> Result<()> {
        let value = self.pattern_place_value(place, site)?;
        let input = PatternInput {
            value,
            storage: PatternStorage::Place(place),
        };
        let end = self.const_match(site)?.arms.end as usize;
        for index in first..end {
            let arm = self.checker.typed.patterns.arms[index];
            let mark = self.pattern_binding_mark();
            if let Some(guard) = arm.guard {
                let mut choices = retry
                    .take()
                    .unwrap_or_else(|| std::mem::take(&mut self.const_guards().scratch));
                let resumed = !choices.path.is_empty();
                loop {
                    if self.const_pattern(arm.pattern, input, 0, Some(&mut choices))? {
                        self.const_guards().pending.push(GuardAttempt {
                            site,
                            place,
                            arm: index,
                            mark,
                            choices,
                        });
                        self.tasks
                            .extend([Task::Control(statements::Task::Guard), Task::Eval(guard)]);
                        return Ok(());
                    }
                    self.restore_pattern_bindings(mark);
                    if !resumed || !choices.advance() {
                        break;
                    }
                }
                self.const_guards().recycle(choices);
            } else if self.const_pattern(arm.pattern, input, 0, None)? {
                self.commit_const_pattern_moves(mark)?;
                self.eval_const_arm(arm.value, mark);
                return Ok(());
            }
            self.restore_pattern_bindings(mark);
        }
        Err(self
            .checker
            .error(site, "constant match has no matching arm"))
    }

    fn const_guards(&mut self) -> &mut Guards {
        self.control
            .get_or_insert_with(Box::default)
            .guards
            .get_or_insert_with(Box::default)
    }

    pub(super) fn finish_const_guard(&mut self) -> Result<()> {
        let mut attempt = self
            .const_guards()
            .pending
            .pop()
            .ok_or(Missing("pending obligation"))?;
        if pop_value(&mut self.values)?.bits() != 0 {
            let arm = self.checker.typed.patterns.arms[attempt.arm];
            self.commit_const_pattern_moves(attempt.mark)?;
            self.eval_const_arm(arm.value, attempt.mark);
            self.const_guards().recycle(attempt.choices);
            return Ok(());
        }
        self.restore_pattern_bindings(attempt.mark);
        if attempt.choices.advance() {
            self.match_const_from(
                attempt.site,
                attempt.place,
                attempt.arm,
                Some(attempt.choices),
            )
        } else {
            self.const_guards().recycle(attempt.choices);
            self.match_const_from(attempt.site, attempt.place, attempt.arm + 1, None)
        }
    }

    pub(super) fn cancel_const_guard(&mut self) -> FactResult<()> {
        let attempt = self
            .const_guards()
            .pending
            .pop()
            .ok_or(Missing("pending constant guard"))?;
        self.restore_pattern_bindings(attempt.mark);
        self.const_guards().recycle(attempt.choices);
        Ok(())
    }

    pub(super) fn match_const_condition(
        &mut self,
        pattern: PatternId,
        source: Site,
    ) -> Result<bool> {
        let place = self.pop_place()?;
        let value = self.pattern_place_value(place, source)?;
        let input = PatternInput {
            value,
            storage: PatternStorage::Place(place),
        };
        let mark = self.pattern_binding_mark();
        let matched = self.const_pattern(pattern, input, 0, None)?;
        if matched {
            self.commit_const_pattern_moves(mark)?;
        } else {
            self.restore_pattern_bindings(mark);
        }
        Ok(matched)
    }

    pub(super) fn select_const_branch(
        &mut self,
        site: Site,
        yes: NodeId,
        no: Option<NodeId>,
        mark: usize,
    ) -> FactResult<()> {
        if pop_value(&mut self.values)?.bits() != 0 {
            self.eval_const_arm(site.child(yes), mark);
        } else {
            self.restore_pattern_bindings(mark);
            if let Some(no) = no {
                self.tasks.push(Task::Eval(site.child(no)));
            } else {
                self.push_const_unit();
            }
        }
        Ok(())
    }

    pub(super) fn eval_const_arm(&mut self, value: Site, mark: usize) {
        if self.pattern_binding_mark() != mark {
            self.tasks
                .push(Task::Control(statements::Task::EndBlock(value, mark)));
        }
        self.tasks.push(Task::Eval(value));
    }

    pub(super) fn pattern_binding_mark(&self) -> usize {
        self.control
            .as_ref()
            .map_or(0, |control| control.bindings.len())
    }

    pub(super) fn restore_pattern_bindings(&mut self, mark: usize) {
        if let Some(control) = &mut self.control {
            control.restore(mark);
        }
    }

    fn commit_const_pattern_moves(&mut self, mark: usize) -> Result<()> {
        while let Some((_, source, place)) = self.control.as_mut().and_then(|control| {
            let moves = control.pattern_moves.get_mut()?;
            moves.pop_if(|(binding, ..)| *binding > mark)
        }) {
            self.move_const_place(source, place)?;
        }
        Ok(())
    }

    fn retain_const_pattern_move(
        &mut self,
        source: Site,
        ty: TypeId,
        storage: PatternStorage<'_>,
    ) -> Result<()> {
        let place = match storage {
            PatternStorage::Slice { view, owned: true } => {
                if self.checker.typed.types.is_copy(ty) {
                    return Ok(());
                }
                let mut backing = self.slice_backing_place(view);
                if backing.origin.is_none() {
                    return Ok(());
                }
                backing.writable = true;
                self.subarray_place(source, backing, view.first, view.length)?
            }
            PatternStorage::Slice { owned: false, .. } => return Ok(()),
            storage if self.const_storage_type(source, ty)?.is_some() => self
                .pattern_capture_place(storage)
                .ok_or_else(|| self.unsupported_pattern(source))?,
            _ => return Ok(()),
        };
        if place.origin.is_some() || place.through.is_some() {
            let control = self
                .control
                .as_mut()
                .ok_or(Missing("constant evaluation control state"))?;
            let binding = control.bindings.len();
            control
                .pattern_moves
                .ensure()
                .push((binding, source, place));
        }
        Ok(())
    }

    fn unsupported_pattern(&self, site: Site) -> ExpansionError {
        self.checker
            .error(site, "constant pattern is outside the supported profile")
    }

    fn pattern_storage_root(&self, mut storage: PatternStorage<'_>) -> Place {
        loop {
            match storage {
                PatternStorage::Place(place) => return place,
                PatternStorage::Slice { view, .. } => return self.slice_backing_place(view),
                PatternStorage::Projection(parent, ..) => storage = *parent,
            }
        }
    }

    fn pattern_capture_place(&mut self, storage: PatternStorage<'_>) -> Option<Place> {
        match storage {
            PatternStorage::Place(place) => Some(place),
            PatternStorage::Projection(parent, ty, projection) => {
                let place = self.pattern_capture_place(*parent)?;
                self.project_pattern_place(place, ty, projection)
            }
            PatternStorage::Slice { .. } => None,
        }
    }

    fn const_pattern(
        &mut self,
        id: PatternId,
        input: PatternInput<'_>,
        depth: usize,
        mut choices: Option<&mut PatternChoices>,
    ) -> Result<bool> {
        let node = self.checker.typed.patterns.nodes[id.index()];
        let value = input.value;
        if depth == 128 {
            return Err(self.unsupported_pattern(node.source));
        }
        let view = match input.storage {
            PatternStorage::Slice { view, .. } => Some(view),
            PatternStorage::Place(place)
                if matches!(
                    self.checker.typed.types.get(node.input),
                    Shape::Slice(_) | Shape::Array(..)
                ) =>
            {
                self.slice_view(place)
            }
            _ => None,
        };
        let (fields, sequence_length) = match node.kind {
            Kind::Wildcard => {
                let Some(def) = self.pending_constant(id) else {
                    return Ok(true);
                };
                self.expand_pending_constant(id, def)?;
                return self.const_pattern(id, input, depth, choices);
            }
            Kind::Range(range) => {
                let (Some((_, primitive)), Value::Scalar(bits)) = (
                    self.checker.typed.types.scalar_pattern_storage(node.input),
                    value,
                ) else {
                    return Err(self.unsupported_pattern(node.source));
                };
                let range = self.resolve_pattern_range(range)?;
                return Ok(ranks::rank(primitive, u128::from_ne_bytes(bits))
                    .is_some_and(|rank| range.low <= rank && rank <= range.high));
            }
            Kind::Text(text) => {
                return Ok(self.constant_text_matches(value, text));
            }
            Kind::Deref { pattern, .. } => {
                let place = self.dereference_place(node.source, value)?;
                let value = if self.slice_view(place).is_some() {
                    place.value
                } else {
                    self.pattern_place_value(place, node.source)?
                };
                let input = PatternInput {
                    value,
                    storage: PatternStorage::Place(place),
                };
                return self.const_pattern(pattern, input, depth + 1, choices);
            }
            Kind::Or(edges) => {
                let mark = self.pattern_binding_mark();
                let position = choices.as_ref().map_or(0, |choices| choices.used);
                let end = edges.end as usize;
                let first = choices
                    .as_ref()
                    .and_then(|choices| choices.path.get(position))
                    .map_or(edges.start as usize, |&(index, _)| index);
                for index in first..end {
                    if let Some(choices) = choices.as_deref_mut() {
                        if position == choices.path.len() {
                            choices.path.push((index, end));
                        } else {
                            choices.path[position] = (index, end);
                        }
                        choices.used = position + 1;
                    }
                    let alternative = self.checker.typed.patterns.alternatives[index];
                    if self.const_pattern(alternative, input, depth + 1, choices.as_deref_mut())? {
                        return Ok(true);
                    }
                    self.restore_pattern_bindings(mark);
                    if let Some(choices) = choices.as_deref_mut() {
                        choices.path.truncate(position + 1);
                    }
                }
                if let Some(choices) = choices {
                    choices.used = position;
                    choices.path.truncate(position);
                }
                return Ok(false);
            }
            Kind::Product { variant, fields } => {
                let actual = match value {
                    Value::Variant(id) => Some(id),
                    Value::Product(id) => self.products.product(id).0,
                    _ => None,
                };
                if variant.is_some() && variant != actual {
                    return Ok(false);
                }
                (fields, None)
            }
            Kind::Slice {
                minimum,
                exact,
                fields,
            } => {
                let length = match (view, value) {
                    (Some(view), _) => view.length,
                    (None, Value::Text(id)) => self.products.text(id).len() as u64,
                    (None, Value::Image(id)) => self.products.image(id).len() as u64,
                    (None, Value::Product(id)) => match self.products.product(id).1 {
                        Sequence::Fields(fields) => fields.len() as u64,
                        Sequence::Repeat(_, length) => length,
                        Sequence::Union(..) => unreachable!(),
                    },
                    _ => return Err(self.unsupported_pattern(node.source)),
                };
                if length < u64::from(minimum) || exact && length != u64::from(minimum) {
                    return Ok(false);
                }
                (fields, Some(length))
            }
            Kind::Bind {
                def,
                capture,
                subpattern,
                ..
            } => {
                if let Some(child) = subpattern
                    && !self.const_pattern(child, input, depth + 1, choices.as_deref_mut())?
                {
                    return Ok(false);
                }
                let mut binding_ty = node.input;
                let captured = match capture {
                    Capture::Value => {
                        binding_ty = self.specialize_call_type(node.source, node.input)?;
                        binding_ty = self.specialize_associated_type(node.source, binding_ty)?;
                        if !self.checker.typed.types.is_copy(binding_ty)
                            && !matches!(input.storage, PatternStorage::Slice { owned: true, .. })
                        {
                            let root = self.pattern_storage_root(input.storage);
                            self.check_place_read(root, binding_ty, node.source)?;
                        }
                        if let Some(view) = view
                            && matches!(self.checker.typed.types.get(node.input), Shape::Array(..))
                        {
                            let value = if matches!(value, Value::Unfilled) {
                                self.pattern_place_value(
                                    self.slice_backing_place(view),
                                    node.source,
                                )?
                            } else {
                                value
                            };
                            self.copy_const_array_range(node.source, value, view)?
                        } else {
                            value
                        }
                    }
                    Capture::Ref(_, mutable) if let Some(view) = view => {
                        if mutable && !self.products.referent(view.referent).writable {
                            return Err(self.checker.error(
                                node.source,
                                "constant execution cannot borrow shared storage mutably",
                            ));
                        }
                        self.constant_pointer(ConstantPointer {
                            address: PointerAddress::Subslice {
                                referent: view.referent,
                                first: view.first,
                            },
                            metadata: view.length,
                        })
                    }
                    Capture::Ref(_, mutable) => {
                        let mut place = self
                            .pattern_capture_place(input.storage)
                            .ok_or_else(|| self.unsupported_pattern(node.source))?;
                        place.ty.get_or_insert(node.input);
                        self.borrow_const_place(node.source, place, mutable)?
                    }
                };
                self.products.share(captured);
                self.control
                    .get_or_insert_with(Box::default)
                    .bind(def, captured);
                if matches!(capture, Capture::Value) {
                    self.retain_const_pattern_move(node.source, binding_ty, input.storage)?;
                }
                return Ok(true);
            }
        };
        self.const_pattern_fields(
            (node.source, node.input),
            (input, view),
            fields,
            sequence_length,
            depth,
            choices,
        )
    }

    fn const_pattern_fields(
        &mut self,
        (source, ty): (Site, TypeId),
        (input, view): (PatternInput<'_>, Option<SliceView>),
        fields: Edges,
        sequence_length: Option<u64>,
        depth: usize,
        mut choices: Option<&mut PatternChoices>,
    ) -> Result<bool> {
        let mut value = input.value;
        let backing = view.map(|view| PatternStorage::Place(self.slice_backing_place(view)));
        for index in fields.indices() {
            let field = self.checker.typed.patterns.fields[index];
            let child_node = self.checker.typed.patterns.nodes[field.pattern.index()];
            if matches!(child_node.kind, Kind::Wildcard)
                && self.pending_constant(field.pattern).is_none()
            {
                continue;
            }
            if let PatternStorage::Place(place) = input.storage
                && (place.raw == RawPlace::Slice || self.element_backed_slice(place))
                && let Some(index) = match field.member {
                    Member::Index(index) => Some(store::array_length(index)),
                    Member::FromEnd(offset) => {
                        Some(sequence_length.ok_or(Missing("sequence length"))? - u64::from(offset))
                    }
                    _ => None,
                }
            {
                let element = self.specialize_call_type(source, child_node.input)?;
                let element = self.specialize_associated_type(source, element)?;
                let diagnostic = self.memory_diagnostic_site(source);
                let place = self.slice_element(place, index, element, diagnostic)?;
                let value = self.pattern_place_value(place, diagnostic)?;
                let child = PatternInput {
                    value,
                    storage: PatternStorage::Place(place),
                };
                if !self.const_pattern(field.pattern, child, depth + 1, choices.as_deref_mut())? {
                    return Ok(false);
                }
                continue;
            }
            let projection = match field.member {
                Member::Tuple(index) => {
                    StorageProjection::Field(ty, AggregateOp::TupleField(index))
                }
                Member::Nominal(field) => StorageProjection::Field(ty, AggregateOp::Field(field)),
                Member::Index(index) => {
                    self.pattern_element_projection(ty, view, store::array_length(index))?
                }
                Member::FromEnd(offset) => {
                    let index =
                        sequence_length.ok_or(Missing("sequence length"))? - u64::from(offset);
                    self.pattern_element_projection(ty, view, index)?
                }
                Member::Subslice(prefix, suffix) if let Some(view) = view => {
                    let view = SliceView {
                        first: view.first + u64::from(prefix),
                        length: view.length - u64::from(prefix) - u64::from(suffix),
                        ..view
                    };
                    let rest = PatternInput {
                        value,
                        storage: PatternStorage::Slice { view, owned: false },
                    };
                    if !self.const_pattern(
                        field.pattern,
                        rest,
                        depth + 1,
                        choices.as_deref_mut(),
                    )? {
                        return Ok(false);
                    }
                    continue;
                }
                Member::Subarray(first, end) => {
                    let first = store::array_length(first);
                    let last = store::array_length(end);
                    let prior = view.map_or(0, |view| view.first);
                    let (referent, owned) = if let Some(view) = view {
                        let owned =
                            matches!(input.storage, PatternStorage::Slice { owned: true, .. });
                        (view.referent, owned)
                    } else {
                        let mut place = self
                            .pattern_capture_place(input.storage)
                            .ok_or_else(|| self.unsupported_pattern(source))?;
                        if place.ty.is_none() {
                            let ty = self.specialize_call_type(source, ty)?;
                            place.ty = Some(self.specialize_associated_type(source, ty)?);
                        }
                        let owned = place.through.is_none()
                            && !place
                                .origin
                                .is_some_and(|id| self.products.location(id).root.is_static());
                        let mutable = matches!(
                            child_node.kind,
                            Kind::Bind {
                                capture: Capture::Ref(_, true),
                                ..
                            }
                        );
                        let Value::Reference(id) =
                            self.borrow_const_place(source, place, mutable)?
                        else {
                            return Err(self.unsupported_pattern(source));
                        };
                        (id, owned)
                    };
                    let view = SliceView {
                        referent,
                        first: first + prior,
                        length: last - first,
                    };
                    let rest = PatternInput {
                        value,
                        storage: PatternStorage::Slice { view, owned },
                    };
                    if !self.const_pattern(
                        field.pattern,
                        rest,
                        depth + 1,
                        choices.as_deref_mut(),
                    )? {
                        return Ok(false);
                    }
                    continue;
                }
                Member::Subslice(..) => return Err(self.unsupported_pattern(source)),
            };
            if matches!(value, Value::Unfilled)
                && let Some(PatternStorage::Place(place)) = backing
            {
                value = self.pattern_place_value(place, source)?;
            }
            let value = self
                .project_const_value(value, projection, source)?
                .ok_or_else(|| self.unsupported_pattern(source))?;
            let parent = backing.as_ref().unwrap_or(&input.storage);
            let storage = PatternStorage::Projection(parent, child_node.input, projection);
            let child = PatternInput { value, storage };
            if !self.const_pattern(field.pattern, child, depth + 1, choices.as_deref_mut())? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn pattern_element_projection(
        &self,
        ty: TypeId,
        view: Option<SliceView>,
        index: u64,
    ) -> FactResult<StorageProjection> {
        Ok(if let Some(view) = view {
            StorageProjection::Index(
                self.products
                    .referent(view.referent)
                    .ty
                    .ok_or(Missing("constant referent type"))?,
                view.first + index,
            )
        } else {
            StorageProjection::Index(ty, index)
        })
    }

    pub(in crate::names::types) fn constant_text_matches(&self, value: Value, text: u32) -> bool {
        matches!(value, Value::Text(id) if self.products.text(id) == self.checker.typed.patterns.text.get(text))
    }
}

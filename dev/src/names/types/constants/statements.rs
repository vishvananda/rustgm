use super::places::RawPlace;
use super::{
    BinaryOp, BlockFlavor, Children, DefId, Evaluation, Missing, NodeId, Operation, Result, Site,
    Syntax, Task as EvalTask, TypeId, UnaryOp, Use, Value,
    places::{Place, Task as PlaceTask},
    pop_value, store,
};

#[derive(Clone, Copy)]
pub(super) enum Transfer {
    Return,
    Break,
    LabeledBreak(DefId),
    Continue,
}

pub(super) enum Task {
    Block(Site, Children, usize, Option<NodeId>),
    EndBlock(Site, usize),
    EndLabel {
        source: Site,
        label: DefId,
        mark: u32,
        values: u32,
        places: u32,
    },
    EndCall {
        mark: usize,
        values: usize,
        places: usize,
    },
    DropValue(Site),
    DiscardPlace,
    Bind(Site),
    BindPattern(Site),
    LetCondition(crate::names::types::patterns::PatternId, Site),
    LetElse(crate::names::types::patterns::PatternId, Site, NodeId),
    Guard,
    LoopTest(Site, NodeId, usize),
    LoopBody(Site, usize, usize),
    Transfer(Site, Transfer),
    Assign(Site),
    Store(Site, Place),
    StoreLocal(Site, u32, (BinaryOp, TypeId, TypeId)),
}

impl Evaluation<'_, '_> {
    pub(super) fn validate_statement(
        &mut self,
        root: Site,
        site: Site,
        usage: Use,
        syntax: Syntax,
    ) -> Result<bool> {
        let child = |node| (site.child(node), Use::Value);
        match syntax {
            Syntax::Block(
                BlockFlavor::Plain | BlockFlavor::Unsafe | BlockFlavor::Const,
                statements,
                tail,
            ) => {
                self.validate_statements(site, statements, tail, Use::Value);
            }
            Syntax::Expansion(statements, tail) => {
                self.validate_statements(site, statements, tail, usage);
            }
            Syntax::Statement(value, _) | Syntax::Loop(value) => self.syntax.push(child(value)),
            Syntax::While(condition, body) => self
                .syntax
                .extend([child(body), (site.child(condition), Use::Guard)]),
            Syntax::Return(value) | Syntax::Break(None, value) => {
                self.syntax.extend(value.map(child));
            }
            Syntax::Label(_, body)
                if self.checker.graph.has_source_sysroot()
                    && matches!(
                        self.checker.syntax(site.child(body)),
                        Syntax::Block(BlockFlavor::Plain, ..)
                    ) =>
            {
                self.syntax.push(child(body));
            }
            Syntax::Break(Some(_), value) if self.checker.graph.has_source_sysroot() => {
                self.syntax.extend(value.map(child));
            }
            Syntax::Continue(None) | Syntax::Item(..) | Syntax::EmptyStatement => {}
            Syntax::Let {
                pattern,
                value,
                otherwise: None,
                ..
            } => {
                if let Some(value) = value {
                    let value = site.child(value);
                    let (_, usage) = self.const_let_input(site.child(pattern), value);
                    if matches!(self.checker.syntax(site.child(pattern)), Syntax::Wildcard) {
                        self.check_inline_discard(root, value)?;
                    }
                    self.syntax.push((value, usage));
                }
            }
            Syntax::Let {
                value: Some(value),
                otherwise: Some(otherwise),
                ..
            } if self.checker.graph.has_source_sysroot() => {
                self.syntax
                    .extend([child(otherwise), (site.child(value), Use::Place)]);
            }
            Syntax::Binary(op, lhs, rhs) if op.kind.precedence() == crate::syntax::ASSIGNMENT => {
                self.syntax
                    .extend([(site.child(lhs), Use::Place), child(rhs)]);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    fn check_inline_discard(&self, root: Site, mut source: Site) -> Result<()> {
        loop {
            match self.checker.syntax(source) {
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => {
                    source = source.child(inner);
                }
                Syntax::Block(BlockFlavor::Const, ..) => break,
                _ => return Ok(()),
            }
        }
        let typed = &self.checker.typed;
        let Some(ty) = typed.facts[source.file.index()][source.node.index()] else {
            return Ok(());
        };
        if typed.types.contains_projection(ty)
            && typed.types.storage_needs_drop(ty)
            && !typed
                .contracts
                .body_copies
                .as_ref()
                .and_then(|copies| copies.get(&root))
                .is_some_and(|copies| copies.contains(&ty))
        {
            return Err(self
                .checker
                .error(root, "constant evaluation cannot run destructors"));
        }
        Ok(())
    }

    fn const_let_input(&self, mut pattern: Site, mut value: Site) -> (Site, Use) {
        while let Syntax::Group(inner) | Syntax::Attributed(_, _, inner) =
            self.checker.syntax(pattern)
        {
            pattern = pattern.child(inner);
        }
        if !self.checker.graph.has_source_sysroot()
            || !matches!(self.checker.syntax(pattern), Syntax::Wildcard)
        {
            return (pattern, Use::Value);
        }
        loop {
            value = match self.checker.syntax(value) {
                Syntax::Group(inner) | Syntax::Attributed(_, _, inner) => value.child(inner),
                Syntax::Expansion(statements, Some(inner))
                    if self.checker.children(value, statements).len() == 0 =>
                {
                    value.child(inner)
                }
                Syntax::Name | Syntax::Path(..) | Syntax::Qualified(..)
                    if self.const_local_definition(value).is_some()
                        || self.imported_static(value).is_some()
                        || self.const_access(value) == super::places::Access::Static =>
                {
                    return (pattern, Use::Place);
                }
                Syntax::Field(..) | Syntax::Index(..) | Syntax::Unary(UnaryOp::Deref, _) => {
                    return (pattern, Use::Place);
                }
                _ => return (pattern, Use::Value),
            };
        }
    }

    fn validate_statements(
        &mut self,
        site: Site,
        statements: Children,
        tail: Option<NodeId>,
        usage: Use,
    ) {
        let start = self.syntax.len();
        for statement in self
            .checker
            .children(site, statements)
            .filter_map(|child| self.checker.graph.unwrapped(child))
        {
            self.syntax.push((statement, Use::Value));
            if self.diverges_in_const(statement) {
                self.syntax[start..].reverse();
                return;
            }
        }
        self.syntax
            .extend(tail.map(|node| (site.child(node), usage)));
        self.syntax[start..].reverse();
    }

    fn diverges_in_const(&self, mut site: Site) -> bool {
        loop {
            match self.checker.syntax(site) {
                Syntax::Attributed(_, _, next)
                | Syntax::Group(next)
                | Syntax::Statement(next, _) => {
                    site = site.child(next);
                }
                Syntax::Return(_) | Syntax::Break(..) | Syntax::Continue(_) => return true,
                _ => {
                    return self.checker.typed.facts[site.file.index()][site.node.index()]
                        == Some(store::NEVER);
                }
            }
        }
    }

    pub(super) fn push_const_unit(&mut self) {
        let unit = self
            .products
            .storage(self.active.is_empty() && !self.retaining_promotion)
            .unit();
        self.values.push(unit);
    }

    pub(super) fn queue_block(&mut self, site: Site, statements: Children, tail: Option<NodeId>) {
        if self.checker.children(site, statements).len() == 0 {
            if let Some(tail) = tail {
                self.tasks.push(EvalTask::Eval(site.child(tail)));
            } else {
                self.push_const_unit();
            }
            return;
        }
        let control = self.control.get_or_insert_with(Box::default);
        self.tasks.extend([
            EvalTask::Control(Task::EndBlock(site, control.bindings.len())),
            EvalTask::Control(Task::Block(site, statements, 0, tail)),
        ]);
    }

    pub(super) fn eval_control(&mut self, site: Site) -> Result<()> {
        let child = |node| EvalTask::Eval(site.child(node));
        match self.checker.syntax(site) {
            Syntax::Statement(value, _) => {
                if self.has_const_storage_cleanup() {
                    self.tasks
                        .push(EvalTask::Control(Task::DropValue(site.child(value))));
                }
                self.tasks.push(child(value));
            }
            Syntax::Let {
                value: Some(value),
                otherwise: Some(otherwise),
                ..
            } => {
                let pattern = self.const_condition(site).ok_or_else(|| {
                    self.checker
                        .error(site, "constant let else requires a checked pattern")
                })?;
                self.tasks.extend([
                    EvalTask::Control(Task::LetElse(pattern, site, otherwise)),
                    EvalTask::Place(PlaceTask::Eval(site.child(value))),
                ]);
            }
            Syntax::Let {
                pattern,
                value,
                otherwise: None,
                ..
            } => {
                let pattern = site.child(pattern);
                let (pattern, usage) = value.map_or((pattern, Use::Value), |value| {
                    self.const_let_input(pattern, site.child(value))
                });
                if usage == Use::Place {
                    self.tasks.extend([
                        EvalTask::Control(Task::DiscardPlace),
                        EvalTask::Place(PlaceTask::Eval(
                            site.child(value.ok_or(Missing("evaluated value"))?),
                        )),
                    ]);
                } else if !self.checker.bindings.contains_key(&pattern)
                    && !matches!(self.checker.syntax(pattern), Syntax::Wildcard)
                    && let Some(value) = value
                {
                    self.tasks.extend([
                        EvalTask::Control(Task::BindPattern(pattern)),
                        EvalTask::Place(PlaceTask::Eval(site.child(value))),
                    ]);
                } else {
                    self.tasks.push(EvalTask::Control(Task::Bind(pattern)));
                    if let Some(value) = value {
                        self.tasks.push(child(value));
                    } else {
                        self.values.push(Value::Unfilled);
                    }
                }
            }
            Syntax::Item(..) | Syntax::EmptyStatement => self.push_const_unit(),
            Syntax::Loop(body) => self.queue_loop_body(site, body, self.pattern_binding_mark()),
            Syntax::While(condition, body) => self.tasks.extend([
                EvalTask::Control(Task::LoopTest(site, body, self.pattern_binding_mark())),
                child(condition),
            ]),
            Syntax::Label(_, body) => {
                let label = self.checker.bindings[&site];
                let mark = u32::try_from(self.pattern_binding_mark())?;
                let (values, places) = (
                    u32::try_from(self.values.len())?,
                    u32::try_from(self.place_stack.len())?,
                );
                self.tasks.extend([
                    EvalTask::Control(Task::EndLabel {
                        source: site,
                        label,
                        mark,
                        values,
                        places,
                    }),
                    child(body),
                ]);
            }
            Syntax::Return(value) | Syntax::Break(_, value) => {
                let transfer = match self.checker.syntax(site) {
                    Syntax::Return(_) => Transfer::Return,
                    Syntax::Break(Some(_), _) => {
                        Transfer::LabeledBreak(self.checker.references[&site])
                    }
                    _ => Transfer::Break,
                };
                self.tasks
                    .push(EvalTask::Control(Task::Transfer(site, transfer)));
                if let Some(value) = value {
                    self.tasks.push(child(value));
                } else {
                    self.push_const_unit();
                }
            }
            Syntax::Continue(None) => {
                self.push_const_unit();
                self.transfer(site, Transfer::Continue)?;
            }
            _ => {
                return Err(self
                    .checker
                    .error(site, "expression is outside the constant execution profile"));
            }
        }
        Ok(())
    }

    pub(super) fn control_task(&mut self, task: &Task, root: Site) -> Result<()> {
        match *task {
            Task::Block(site, statements, index, tail) => {
                let next = self
                    .checker
                    .children(site, statements)
                    .enumerate()
                    .skip(index)
                    .find_map(|(index, statement)| {
                        self.checker
                            .graph
                            .unwrapped(statement)
                            .map(|site| (index, site))
                    });
                if let Some((index, statement)) = next {
                    self.tasks.extend([
                        EvalTask::Control(Task::Block(site, statements, index + 1, tail)),
                        EvalTask::Discard,
                        EvalTask::Eval(statement),
                    ]);
                } else if let Some(tail) = tail {
                    self.tasks.push(EvalTask::Eval(site.child(tail)));
                } else {
                    self.push_const_unit();
                }
            }
            Task::EndBlock(site, mark) => self.finish_const_bindings(site, mark)?,
            Task::EndLabel { source, mark, .. } => {
                self.finish_const_bindings(source, mark as usize)?;
            }
            Task::EndCall { mark, .. } => {
                let source = self
                    .control
                    .as_ref()
                    .ok_or(Missing("constant evaluation control state"))?
                    .calls
                    .last()
                    .ok_or(Missing("active constant call"))?
                    .0;
                self.finish_const_bindings(source, mark)?;
                self.control
                    .as_mut()
                    .ok_or(Missing("constant evaluation control state"))?
                    .pop_call();
            }
            Task::DropValue(source) => {
                let value = pop_value(&mut self.values)?;
                self.discard_const_value(source, value, self.constant_type(source))?;
                self.push_const_unit();
            }
            Task::DiscardPlace => {
                self.pop_place()?;
                self.push_const_unit();
            }
            Task::Bind(pattern) => {
                let value = pop_value(&mut self.values)?;
                if let Some(&def) = self.checker.bindings.get(&pattern) {
                    self.control
                        .get_or_insert_with(Box::default)
                        .bind(def, value);
                } else if !matches!(self.checker.syntax(pattern), Syntax::Wildcard) {
                    return Err(self
                        .checker
                        .error(pattern, "constant local requires a binding or wildcard"));
                }
                self.push_const_unit();
            }
            Task::BindPattern(pattern) => {
                self.bind_const_pattern(pattern)?;
                self.push_const_unit();
            }
            Task::LetCondition(pattern, site) => {
                let matched = self.match_const_condition(pattern, site)?;
                self.values.push(Value::scalar(u128::from(matched)));
            }
            Task::LetElse(pattern, site, otherwise) => {
                if self.match_const_condition(pattern, site)? {
                    self.push_const_unit();
                } else {
                    self.tasks.push(EvalTask::Eval(site.child(otherwise)));
                }
            }
            Task::Guard => self.finish_const_guard()?,
            Task::LoopTest(site, body, mark) => {
                if pop_value(&mut self.values)?.bits() != 0 {
                    self.queue_loop_body(site, body, mark);
                } else {
                    self.restore_pattern_bindings(mark);
                    self.push_const_unit();
                }
            }
            Task::LoopBody(site, ..) => {
                pop_value(&mut self.values)?;
                self.tasks.push(EvalTask::Eval(site));
            }
            Task::Transfer(site, transfer) => self.transfer(site, transfer)?,
            Task::Assign(site) => self.assign_const(site)?,
            Task::Store(site, place) => self.store_const(site, place, root)?,
            Task::StoreLocal(site, slot, operation) => {
                self.store_const_local(site, slot, operation)?;
            }
        }
        Ok(())
    }

    fn queue_loop_body(&mut self, site: Site, body: NodeId, mark: usize) {
        self.tasks.push(EvalTask::Control(Task::LoopBody(
            site,
            self.values.len(),
            self.place_stack.len(),
        )));
        self.eval_const_arm(site.child(body), mark);
    }

    fn transfer(&mut self, site: Site, transfer: Transfer) -> Result<()> {
        let result = pop_value(&mut self.values)?;
        while let Some(task) = self.tasks.pop() {
            match task {
                EvalTask::Control(Task::EndBlock(_, mark)) => {
                    self.finish_const_bindings(site, mark)?;
                }
                EvalTask::Control(Task::Guard) => self.cancel_const_guard()?,
                EvalTask::Control(Task::EndLabel {
                    label,
                    mark,
                    values,
                    places,
                    ..
                }) => {
                    self.finish_const_bindings(site, mark as usize)?;
                    if matches!(transfer, Transfer::LabeledBreak(target) if target == label) {
                        self.values.truncate(values as usize);
                        self.place_stack.truncate(places as usize);
                        self.values.push(result);
                        return Ok(());
                    }
                }
                EvalTask::Control(Task::EndCall {
                    mark,
                    values,
                    places,
                }) if matches!(transfer, Transfer::Return) => {
                    self.values.truncate(values);
                    self.place_stack.truncate(places);
                    self.values.push(result);
                    return self.control_task(
                        &Task::EndCall {
                            mark,
                            values,
                            places,
                        },
                        site,
                    );
                }
                EvalTask::Control(Task::LoopBody(loop_site, values, places))
                    if matches!(transfer, Transfer::Break | Transfer::Continue) =>
                {
                    self.values.truncate(values);
                    self.place_stack.truncate(places);
                    if matches!(transfer, Transfer::Break) {
                        self.values.push(result);
                    } else {
                        self.tasks.push(EvalTask::Eval(loop_site));
                    }
                    return Ok(());
                }
                EvalTask::Complete(_)
                | EvalTask::CompleteAssociated(_)
                | EvalTask::Control(Task::EndCall { .. }) => break,
                _ => {}
            }
        }
        Err(self
            .checker
            .error(site, "constant control transfer has no target"))
    }

    pub(super) fn queue_assignment(&mut self, site: Site, left: Site, right: Site) {
        if let Some(&Operation::Assign(def, op, lhs, rhs)) = self.operations.get(&site)
            && let Some(control) = &self.control
            && let Some(&slot) = control.locals.get(&def)
        {
            // An ordinary local has already selected its frame slot. The
            // right operand can still mutate it before the store executes.
            self.tasks.push(EvalTask::Control(Task::StoreLocal(
                site,
                slot,
                (op, lhs, rhs),
            )));
        } else {
            self.tasks.extend([
                EvalTask::Control(Task::Assign(site)),
                EvalTask::Place(PlaceTask::Eval(left)),
            ]);
        }
        self.tasks.push(EvalTask::Eval(right));
    }

    fn assign_const(&mut self, site: Site) -> Result<()> {
        let place = self.pop_place()?;
        let Some(operation) = self.operations.get(&site) else {
            return Err(self.checker.error(site, "unsupported constant assignment"));
        };
        let (op, _, _) = assignment_parts(*operation)
            .ok_or_else(|| self.checker.error(site, "unsupported constant assignment"))?;
        self.tasks.push(EvalTask::Control(Task::Store(site, place)));
        if op != BinaryOp::Assign {
            self.tasks.push(EvalTask::Place(PlaceTask::Load(place)));
        }
        Ok(())
    }

    fn store_const(&mut self, site: Site, place: Place, root: Site) -> Result<()> {
        let diagnostic = self.index_diagnostic_site(root, site);
        if place.raw != RawPlace::None {
            self.raw_store_type_check(site, diagnostic)?;
            self.check_raw_write(place, diagnostic)?;
        } else if !place.byte_addressed && place.through.is_some() && !place.writable {
            return Err(self
                .checker
                .error(diagnostic, "cannot assign through a shared reference"));
        }
        let operation =
            assignment_parts(self.operations[&site]).ok_or(Missing("assignment operands"))?;
        let previous = (operation.0 != BinaryOp::Assign)
            .then(|| pop_value(&mut self.values))
            .transpose()?;
        let value = self.assigned_value(site, operation, previous)?;
        if operation.0 == BinaryOp::Assign
            && let Some(ty) = self.const_storage_type(site, operation.1)?
        {
            self.const_drop_place(site, place, ty)?;
        }
        self.write_const_place(
            if place.raw == RawPlace::None {
                site
            } else {
                diagnostic
            },
            place,
            value,
        )?;
        self.push_const_unit();
        Ok(())
    }

    fn store_const_local(
        &mut self,
        site: Site,
        slot: u32,
        operation: (BinaryOp, TypeId, TypeId),
    ) -> Result<()> {
        let previous = (operation.0 != BinaryOp::Assign)
            .then(|| self.metadata_slot(slot))
            .transpose()?;
        let value = self.assigned_value(site, operation, previous)?;
        if operation.0 == BinaryOp::Assign {
            self.drop_const_slot(site, slot, operation.1)?;
        }
        self.metadata_store_slot(slot, value)?;
        self.push_const_unit();
        Ok(())
    }

    fn assigned_value(
        &mut self,
        site: Site,
        (op, lhs, rhs): (BinaryOp, TypeId, TypeId),
        previous: Option<Value>,
    ) -> Result<Value> {
        let value = pop_value(&mut self.values)?;
        let Some(previous) = previous else {
            return Ok(value);
        };
        let Value::Scalar(old) = previous else {
            return Err(self
                .checker
                .error(site, "local may be uninitialized at this read"));
        };
        Ok(Value::scalar(self.scalar_binary(
            site,
            (op.compound_operator(), lhs, rhs),
            (u128::from_ne_bytes(old), value.bits()),
            false,
        )?))
    }
}

fn assignment_parts(operation: Operation<TypeId>) -> Option<(BinaryOp, TypeId, TypeId)> {
    match operation {
        Operation::Assign(_, op, left, right) | Operation::AssignProject(op, left, right) => {
            Some((op, left, right))
        }
        _ => None,
    }
}

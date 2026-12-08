//! Definite control transfer is separate from an expression's contextual value type.
use super::{Checker, Constructor, Error, Kind, List, NodeId, Op, TermId, TypeId};
impl Checker<'_> {
    pub(super) fn block_result(
        &mut self,
        node: NodeId,
        statements: List,
        tail: Option<NodeId>,
    ) -> Result<TermId, Error> {
        if let Some(tail) = tail {
            return self.term(tail);
        }
        let unit = self.report.package.unit(self.state.file);
        let diverges = unit
            .configured
            .ast
            .list(statements)
            .iter()
            .any(|&statement| {
                self.active(statement) && self.state.diverges[statement.get() as usize]
            });
        let result = if diverges {
            TypeId::NEVER
        } else {
            TypeId::UNIT
        };
        self.known(node, result)
    }

    pub(super) fn finish_divergence(
        &mut self,
        node: NodeId,
        local_exit: bool,
    ) -> Result<(), Error> {
        // An unresolved associated result is not yet definitely Never. This
        // provisional observation grants no normal-completion/type permission:
        // the existing projection/effect/type worklist must still finish.
        let never = self.contextual_head(node, self.term(node)?)? == Some(Constructor::Never);
        let transferred = if never || local_exit {
            never
        } else {
            match self.kind(node) {
                Kind::If {
                    condition,
                    then,
                    otherwise,
                } => {
                    self.state.diverges[condition.get() as usize]
                        || (self.state.diverges[then.get() as usize]
                            && otherwise.is_some_and(|n| self.state.diverges[n.get() as usize]))
                }
                Kind::LetCondition { value, .. }
                | Kind::Group(value)
                | Kind::Attributed { value, .. }
                | Kind::Label { value, .. }
                | Kind::Statement { value, .. }
                | Kind::Cast { value, .. }
                | Kind::Unary { operand: value, .. }
                | Kind::Field { value, .. }
                | Kind::FieldInit { value, .. }
                | Kind::Repeat { value, .. } => self.state.diverges[value.get() as usize],
                Kind::LibraryValue { value, .. } | Kind::Let { value, .. } => {
                    value.is_some_and(|n| self.state.diverges[n.get() as usize])
                }
                Kind::Binary {
                    op: Op::AndAnd | Op::OrOr,
                    left,
                    ..
                } => self.state.diverges[left.get() as usize],
                Kind::Binary { left, right, .. } => {
                    self.state.diverges[left.get() as usize]
                        || self.state.diverges[right.get() as usize]
                }
                Kind::Index { value, index } => {
                    self.state.diverges[value.get() as usize]
                        || self.state.diverges[index.get() as usize]
                }
                Kind::Tuple(elements) | Kind::Array(elements) => self.list_diverges(elements),
                Kind::MethodCall {
                    receiver: callee,
                    arguments,
                    ..
                }
                | Kind::GenericMethodCall {
                    receiver: callee,
                    arguments,
                    ..
                }
                | Kind::Call { callee, arguments } => {
                    self.state.diverges[callee.get() as usize] || self.list_diverges(arguments)
                }
                Kind::Struct { fields, base, .. } => {
                    self.list_diverges(fields)
                        || base.is_some_and(|n| self.state.diverges[n.get() as usize])
                }
                Kind::Block {
                    statements, tail, ..
                }
                | Kind::Expansion {
                    children: statements,
                    tail,
                } => {
                    self.list_diverges(statements)
                        || tail.is_some_and(|n| self.state.diverges[n.get() as usize])
                }
                Kind::Match { value, arms } => {
                    self.state.diverges[value.get() as usize]
                        || self
                            .report
                            .package
                            .unit(self.state.file)
                            .configured
                            .ast
                            .list(arms)
                            .iter()
                            .filter(|n| self.active(**n))
                            .all(|n| self.state.diverges[n.get() as usize])
                }
                Kind::Arm { guard, value, .. } => {
                    guard.is_some_and(|n| self.state.diverges[n.get() as usize])
                        || self.state.diverges[value.get() as usize]
                }
                // Loop exits were checked against their own control frame, so an
                // internal break is not an escape from the enclosing expression.
                Kind::Loop { .. } | Kind::While { .. } | Kind::TryBlock { .. } => {
                    self.state.diverges[node.get() as usize]
                }
                _ => false,
            }
        };
        self.state.diverges[node.get() as usize] = transferred;
        Ok(())
    }
    fn list_diverges(&self, nodes: List) -> bool {
        self.report
            .package
            .unit(self.state.file)
            .configured
            .ast
            .list(nodes)
            .iter()
            .any(|n| self.state.diverges[n.get() as usize])
    }
}

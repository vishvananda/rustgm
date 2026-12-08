//! Raw address syntax selects a place without introducing a reference lifetime.
use super::{Checker, Constructor, Declarations, Error, Kind, NodeId, Operation, TermId};
use crate::resolve::unit::NodeKey;
use crate::syntax::ast::Unary;

impl Checker<'_> {
    pub(super) fn ungroup_place(&self, mut key: NodeKey) -> Result<NodeKey, Error> {
        let ast = &self.report.package.unit(key.file).configured.ast;
        for _ in 0..1_000_000 {
            match ast.node(key.node).kind {
                Kind::Group(value) | Kind::Attributed { value, .. } => key.node = value,
                _ => return Ok(key),
            }
        }
        Err(Declarations::error(
            self.report,
            key,
            "address operand work budget exceeded",
        ))
    }
    pub(super) fn enter_address(
        &mut self,
        node: NodeId,
        operand: NodeId,
        expected: Option<TermId>,
    ) -> Result<(), Error> {
        let direct = self.ungroup_place(self.key(operand))?.node;
        self.state.raw_address_places.insert(direct);
        if matches!(
            self.kind(direct),
            Kind::Unary {
                op: Unary::Dereference,
                ..
            }
        ) {
            self.state.address_dereferences.insert(direct);
        }
        self.enter_borrow(node, operand, expected)
    }
    pub(super) fn address(
        &mut self,
        node: NodeId,
        operand: NodeId,
        mutable: bool,
    ) -> Result<TermId, Error> {
        let direct = self.ungroup_place(self.key(operand))?.node;
        let operation = if self.facts.node(self.key(direct)).and_then(|f| f.operation)
            == Some(Operation::AddressDereference)
        {
            let Kind::Unary {
                operand: pointer, ..
            } = self.kind(direct)
            else {
                return Err(self.error(node, "missing raw address dereference"));
            };
            if mutable
                && self.head(node, self.term(pointer)?)?
                    != Some(Constructor::Pointer { mutable: true })
            {
                return Err(self.error(node, "raw address cannot strengthen pointer mutability"));
            }
            if !self.report.package.lint_cap().suppresses_lints() {
                self.state
                    .reference_cast_addresses
                    .push((node, pointer, mutable));
            }
            Operation::PointerAddress { operand: pointer }
        } else {
            Operation::Address
        };
        let referent = self.term(operand)?;
        let ty = self
            .state
            .infer
            .construct(Constructor::Pointer { mutable }, &[referent])
            .map_err(|e| self.error(node, e))?;
        self.selected(node, operation)?;
        Ok(ty)
    }
}

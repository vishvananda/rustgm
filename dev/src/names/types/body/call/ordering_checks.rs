use super::{Body, Children, Missing, Result, Shape, Site, Term};
use crate::names::external::AtomicOp;

impl Body<'_, '_> {
    pub(super) fn check_atomic_order(
        &mut self,
        site: Site,
        receiver: bool,
        callable: Option<Shape<Term>>,
        arguments: Children,
    ) -> Result<()> {
        if !receiver {
            return Ok(());
        }
        let Some(Shape::Item(def, ..)) = callable else {
            return Ok(());
        };
        let graph = self.checker.graph;
        let (op, index) = match graph.atomic_op(def) {
            Some(op @ AtomicOp::Load) => (op, 0),
            Some(op @ AtomicOp::Store) => (op, 1),
            Some(op @ (AtomicOp::CompareExchange | AtomicOp::CompareExchangeWeak)) => (op, 3),
            _ => return Ok(()),
        };
        let Some(arg) = self
            .checker
            .children(site, arguments)
            .filter(|&arg| self.checker.active(arg))
            .nth(index)
        else {
            return Ok(());
        };
        let arg = self.transparent(arg);
        let Some(&def) = self.checker.references.get(&arg) else {
            return Ok(());
        };
        let ordering = graph
            .atomic_ordering
            .as_deref()
            .ok_or(Missing("atomic ordering"))?;
        if let Some(index) = ordering
            .variants
            .iter()
            .position(|variant| variant.contains(def))
            && !op.valid_order(index, op.exchange())
            && let Some(attributes) = &mut self.checker.attributes
        {
            attributes.invalid_atomic_ordering(graph, arg)?;
        }
        Ok(())
    }
}

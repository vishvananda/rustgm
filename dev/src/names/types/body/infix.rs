use super::{
    ASSIGNMENT, BOOL, BinaryOp, Body, COMPARISON, Infix, Missing, Operation, PendingOp, Result,
    Shape, Site, Syntax, Value, closure,
};

impl Body<'_, '_> {
    pub(super) fn binary(
        &mut self,
        mut site: Site,
        mut op: BinaryOp,
        mut left: Site,
        mut right: Site,
        reachable: bool,
    ) -> Result<Value> {
        if op.precedence() == ASSIGNMENT {
            let value = self.assign(site, op, left, right, reachable)?;
            return Ok(self.simple(site, value));
        }
        // Pratt parsing can produce a long left spine with shallow source
        // nesting. Keep only pending operators on the heap for that spine.
        let base = self.scratch.infix.len();
        loop {
            self.scratch.infix.push(Infix {
                site,
                op,
                left,
                right,
            });
            let Syntax::Binary(next, l, r) = self.checker.syntax(left) else {
                break;
            };
            if next.kind.precedence() == ASSIGNMENT {
                break;
            }
            site = left;
            op = next.kind;
            left = site.child(l);
            right = site.child(r);
        }
        let hint = matches!(op, BinaryOp::And | BinaryOp::Or).then_some(BOOL.into());
        let borrowed = self.comparison_places(op);
        let mut value = self.expression_in_context(left, hint, reachable, borrowed)?;
        while self.scratch.infix.len() > base {
            let frame = self.scratch.infix.pop().ok_or(Missing("infix entry"))?;
            value = self.binary_right(frame, value, reachable)?;
        }
        Ok(value)
    }

    fn scalar_operand(&mut self, site: Site, term: super::Term) -> Result<super::Term> {
        if let Some(ty) = self.scratch.terms.root(term).concrete()
            && matches!(self.checker.typed.types.get(ty), Shape::Projection(..))
        {
            let selected = self.normalize_required_type(site, ty)?;
            if self.checker.requests.bodies
                && matches!(self.checker.typed.types.get(selected), Shape::Primitive(_))
            {
                // Ownership and lowering consume the same scalar that the
                // selected operator reads, including a generic parameter use.
                self.record(site, selected.into(), None, None);
            }
            return Ok(selected.into());
        }
        Ok(term)
    }

    fn binary_right(
        &mut self,
        Infix {
            site,
            op,
            left,
            right,
        }: Infix,
        lhs: Value,
        reachable: bool,
    ) -> Result<Value> {
        let logical = matches!(op, BinaryOp::And | BinaryOp::Or);
        if logical {
            self.coerce(lhs.term, BOOL.into(), left, left)?;
        }
        let reachable = reachable && !lhs.diverges;
        let borrowed = self.comparison_places(op);
        let rhs = if logical {
            self.expect(right, BOOL.into(), right, reachable)?
        } else {
            let hint = if borrowed && !lhs.diverges {
                self.comparison_constructor_context(site, op, lhs.term, right)?
            } else {
                None
            };
            self.expression_in_context(right, hint, reachable, borrowed)?
        };
        if borrowed {
            if let Some(value) =
                self.comparison_call(site, op, [(left, lhs), (right, rhs)], reachable)?
            {
                return Ok(self.simple(site, value));
            }
            if self.scratch.capture_uses.is_some() {
                self.capture_access(left, lhs.term, closure::CaptureAccess::Consume)?;
                self.capture_access(right, rhs.term, closure::CaptureAccess::Consume)?;
            }
        }
        if let Some(value) = self.operator_call(
            site,
            crate::names::external::Operator::Binary(op),
            lhs,
            Some((right, rhs)),
            reachable,
        )? {
            return Ok(self.simple(site, value));
        }
        let comparison = op.precedence() == COMPARISON;
        let (result, left, right) = if logical {
            (BOOL.into(), BOOL.into(), BOOL.into())
        } else if comparison && self.is_never(rhs.term) {
            self.coerce(rhs.term, lhs.term, right, site)?;
            (BOOL.into(), lhs.term, lhs.term)
        } else if comparison
            && self.checker.for_lowir
            && matches!(self.shape(lhs.term).1, Some(Shape::Pointer(..)))
            && matches!(
                self.shape(rhs.term).1,
                Some(Shape::Pointer(..) | Shape::Reference(..))
            )
        {
            self.coerce(rhs.term, lhs.term, right, right)?;
            (BOOL.into(), lhs.term, lhs.term)
        } else {
            // Builtin operators need the selected operand types, even when
            // both sides name the same associated type and unify unchanged.
            let lhs = self.scalar_operand(left, lhs.term)?;
            let rhs = self.scalar_operand(right, rhs.term)?;
            self.operand_types(op, lhs, rhs, site)?;
            let result = if comparison { BOOL.into() } else { lhs };
            (result, lhs, rhs)
        };
        self.scratch
            .operations
            .push((site, PendingOp::Known(Operation::Binary(op, left, right))));
        Ok(self.simple(
            site,
            Value {
                term: result,
                diverges: lhs.diverges || (!logical && rhs.diverges),
            },
        ))
    }
}

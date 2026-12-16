use super::{
    BinaryOp, Body, Capability, CapabilityCause, Class, Operation, PendingOp, RegionOrigin, Result,
    Shape, Site, Syntax, Term, TypeId, UNIT, UnaryOp, Value, closure, declarations,
};
use crate::names::Kind;
use crate::names::types::declarations::generics::Argument;
use crate::names::types::store::{Abi, List};

impl Body<'_, '_> {
    pub(super) fn assign(
        &mut self,
        site: Site,
        op: BinaryOp,
        left: Site,
        right: Site,
        reachable: bool,
    ) -> Result<Value> {
        let place = self.transparent(left);
        if self.primitive_path_constant(place)?.is_some() {
            return Err(self.checker.error(left, "assignment requires a place"));
        }
        if !self.scratch.guard_bindings.is_empty()
            && let Some(def) = self.write_place_definition(place)
            && self.scratch.guard_bindings.contains(&def)
        {
            return Err(self
                .checker
                .error(left, "cannot assign through a guard binding"));
        }
        if matches!(
            self.checker.syntax(place),
            Syntax::Field(..) | Syntax::Index(..)
        ) || (self.checker.flow.loans || self.checker.listing.semantics)
            && matches!(self.checker.syntax(place), Syntax::Unary(UnaryOp::Deref, _))
        {
            let lhs = if self.checker.for_lowir
                && op == BinaryOp::Assign
                && matches!(self.checker.syntax(place), Syntax::Field(..))
            {
                let outer_field = self.field_write.replace(place);
                let outer_union = self.union_write.take();
                let value = self.mutable_place(left, None, reachable);
                self.field_write = outer_field;
                self.union_write = outer_union;
                value?
            } else {
                self.mutable_place(left, None, reachable)?
            };
            self.capture_place_access(left, lhs.term, closure::CaptureAccess::Mutable)?;
            let (rhs, deferred) = if op == BinaryOp::Assign {
                match self.captured_assignment_value(left, right, lhs.term, reachable)? {
                    Some(value) => (value, false),
                    None => (self.expect(right, lhs.term, right, reachable)?, false),
                }
            } else {
                self.compound_operand(site, op, lhs, right, reachable)?
            };
            if !deferred {
                self.scratch.operations.push((
                    site,
                    PendingOp::Known(Operation::AssignProject(
                        op,
                        lhs.term,
                        if op == BinaryOp::Assign {
                            lhs.term
                        } else {
                            rhs.term
                        },
                    )),
                ));
            }
            return Ok(if lhs.diverges || rhs.diverges {
                Value::never()
            } else {
                Value::new(UNIT)
            });
        }
        if !matches!(self.checker.syntax(place), Syntax::Name | Syntax::Path(..)) {
            return Err(self.checker.error(left, "assignment requires a place"));
        }
        let def = self
            .checker
            .references
            .get(&place)
            .copied()
            .filter(|&def| {
                matches!(
                    self.checker.graph.def(def).kind,
                    Kind::Local | Kind::Parameter | Kind::Static
                )
            })
            .ok_or_else(|| {
                self.checker
                    .error(left, "assignment requires a local place")
            })?;
        let lhs = self.expression_in_context(left, None, reachable, true)?;
        self.capture_place_access(left, lhs.term, closure::CaptureAccess::Mutable)?;
        let reachable = reachable && !lhs.diverges;
        let (rhs, deferred) = if op == BinaryOp::Assign {
            match self.captured_assignment_value(left, right, lhs.term, reachable)? {
                Some(value) => (value, false),
                None => (
                    self.assignment_value(right, lhs.term, site, reachable)?,
                    false,
                ),
            }
        } else {
            self.compound_operand(site, op, lhs, right, reachable)?
        };
        if self.checker.flow.regions && op == BinaryOp::Assign {
            self.retain_item_call_requirements(def, lhs.term, rhs.term)?;
        }
        let right = if op == BinaryOp::Assign {
            lhs.term
        } else {
            rhs.term
        };
        if self.checker.for_lowir && self.checker.graph.def(def).kind != Kind::Static {
            self.local_writes += 1;
        }
        if !deferred {
            self.scratch.operations.push((
                site,
                PendingOp::Known(Operation::Assign(def, op, lhs.term, right)),
            ));
        }
        Ok(if lhs.diverges || rhs.diverges {
            Value::never()
        } else {
            Value::new(UNIT)
        })
    }

    pub(super) fn check_assignment_storage(&mut self, source: Site, ty: TypeId) -> Result<()> {
        let types = &self.checker.typed.types;
        if types.sized(ty) || !self.checker.graph.requests_feature("unsized_fn_params") {
            return Ok(());
        }
        if types.contains_projection(ty) {
            return self.require_capability(
                source,
                ty,
                Capability::Sized,
                CapabilityCause::LocalBinding,
            );
        }
        Err(self
            .checker
            .error(source, "assignment destination must be sized"))
    }

    pub(super) fn compound_operand(
        &mut self,
        source: Site,
        op: BinaryOp,
        left: Value,
        right: Site,
        reachable: bool,
    ) -> Result<(Value, bool)> {
        let reachable = reachable && !left.diverges;
        let operand = self.expression(right, None, reachable)?;
        if self
            .operator_call(
                source,
                crate::names::external::Operator::Binary(op),
                left,
                Some((right, operand)),
                reachable,
            )?
            .is_some()
        {
            return Ok((operand, true));
        }
        if self.checker.for_lowir
            && !left.diverges
            && !operand.diverges
            && (!self.scalar_operator_operand(left.term)
                || !self.scalar_operator_operand(operand.term))
        {
            self.implicit_assignment(source, op, left.term, operand.term, reachable)?;
            return Ok((operand, true));
        }
        let terms = &self.scratch.terms;
        let deferred = self.scratch.closure_body
            && self.checker.for_lowir
            && self
                .checker
                .graph
                .assignments
                .iter()
                .any(|header| header.op == op)
            && terms.variable_class(terms.find_root(operand.term)) == Some(Class::Any);
        self.operand_types(op, left.term, operand.term, source)?;
        if deferred {
            self.record_implicit_assignment(
                source,
                op,
                (left.term, operand.term),
                reachable,
                true,
            )?;
        }
        Ok((operand, deferred))
    }

    fn implicit_assignment(
        &mut self,
        source: Site,
        op: BinaryOp,
        left: Term,
        right: Term,
        reachable: bool,
    ) -> Result<()> {
        use declarations::traits::{UNSATISFIED, operators::primitive_binary_operator};
        let (_, Some(Shape::Reference(false, _, referent))) = self.shape(right) else {
            return Err(self.checker.error(source, UNSATISFIED));
        };
        let op_kind = op.compound_operator();
        let left_shape = self.shape(left).1;
        let right_shape = self.shape(referent).1;
        if (left_shape.is_none() || right_shape.is_none())
            && !matches!(op_kind, BinaryOp::Shl | BinaryOp::Shr)
        {
            self.unify(left, referent, source)?;
        }
        let (Some(Shape::Primitive(lhs)), Some(Shape::Primitive(rhs))) =
            (self.shape(left).1, self.shape(referent).1)
        else {
            return Err(self.checker.error(source, UNSATISFIED));
        };
        if !primitive_binary_operator(op_kind, lhs, rhs) {
            return Err(self.checker.error(source, UNSATISFIED));
        }
        self.record_implicit_assignment(source, op, (left, right), reachable, false)
    }

    fn record_implicit_assignment(
        &mut self,
        source: Site,
        op: BinaryOp,
        (left, right): (Term, Term),
        reachable: bool,
        primitive_order: bool,
    ) -> Result<()> {
        let Some(header) = self
            .checker
            .graph
            .assignments
            .iter()
            .find(|header| header.op == op)
        else {
            if primitive_order {
                return Ok(());
            }
            return Err(self
                .checker
                .error(source, declarations::traits::UNSATISFIED));
        };
        self.checker.reserve_assignment_method(header)?;
        let region = self.region_var(source, RegionOrigin::Inference);
        let terms = &mut self.scratch.terms;
        let types = &mut self.checker.typed.types;
        let borrow = terms.structure(types, Shape::Reference(true, region, left), &[]);
        let signature = terms.structure(
            types,
            Shape::Function {
                binders: 0,
                parameters: List::EMPTY,
                result: UNIT.into(),
                unsafe_: false,
                abi: Abi::Rust,
                variadic: false,
            },
            &[borrow, right],
        );
        let item = terms.item(
            header.method,
            signature,
            List::EMPTY,
            &[Argument::Type(left), Argument::Type(right)],
        );
        if reachable {
            self.record_callable(source, item);
        }
        let operation = if primitive_order {
            Operation::CompoundCall(item, borrow)
        } else {
            Operation::OperatorCall(item, signature)
        };
        self.scratch
            .operations
            .push((source, PendingOp::Known(operation)));
        Ok(())
    }

    pub(super) fn finish_compound_assignment(
        &mut self,
        source: Site,
        item: Term,
        borrow: Term,
    ) -> Result<Operation<TypeId>> {
        let borrow = self.finish_term(borrow)?;
        let Shape::Reference(true, _, left) = self.checker.typed.types.get(borrow) else {
            unreachable!()
        };
        let Syntax::Binary(op, ..) = self.checker.syntax(source) else {
            unreachable!()
        };
        if !self.valid_binary(op.kind, left) {
            return Err(self
                .checker
                .error(source, "compound assignment is not defined for these types"));
        }
        Ok(Operation::CompoundCall(self.finish_term(item)?, borrow))
    }
}

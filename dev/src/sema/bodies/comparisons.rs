//! Equality syntax retains canonical member selection and two independent shared borrows.
use super::{Checker, Constructor, Dependency, Error, NodeId, TermId, Type, Work};
use crate::{
    lex::token::Punctuation,
    support::comparisons::Method,
    syntax::ast::Kind,
    types::{
        ItemId,
        infer::{arguments::Argument, predicates::Predicate},
    },
};
const fn method(op: Punctuation) -> Option<Method> {
    match op {
        Punctuation::EqualEqual => Some(Method::Eq),
        Punctuation::BangEqual => Some(Method::Ne),
        Punctuation::Less => Some(Method::Lt),
        Punctuation::LessEqual => Some(Method::Le),
        Punctuation::Greater => Some(Method::Gt),
        Punctuation::GreaterEqual => Some(Method::Ge),
        _ => None,
    }
}

impl Checker<'_> {
    pub(super) fn schedule_source_comparison(
        &mut self,
        node: NodeId,
        expected: Option<TermId>,
    ) -> bool {
        if let Kind::Binary { op, left, .. } = self.kind(node)
            && self.report.package.uses_source_bindings()
            && matches!(
                self.availability,
                crate::sema::traits::implementations::Availability::Validated
            )
            && let Some(method) = method(op)
        {
            self.state
                .work
                .push(Work::PrepareComparisonRhs(node, method, expected));
            self.state.work.push(Work::Enter(left, None));
            true
        } else {
            false
        }
    }

    pub(super) fn comparison_expression(
        &mut self,
        node: NodeId,
        op: Punctuation,
        (left, right): (NodeId, NodeId),
    ) -> Result<Option<TermId>, Error> {
        let Some(method) = method(op) else {
            return Ok(None);
        };
        if self.report.package.uses_source_bindings() {
            return self
                .source_comparison_operator(node, method, left, right)
                .map(Some);
        }
        if self.uses_comparison(node, method, left, right)? {
            return self.comparison(node, method, left, right).map(Some);
        }
        Ok(None)
    }

    pub(super) fn comparison_readiness(
        &mut self,
        node: NodeId,
    ) -> Result<Option<super::Requirement>, Error> {
        let Kind::Binary { op, left, right } = self.kind(node) else {
            return Ok(None);
        };
        let Some(method) = method(op) else {
            return Ok(None);
        };
        let declaration = self
            .report
            .resolution
            .builtin_traits
            .comparison(method.owner());
        let Some(declaration) = declaration else {
            return Ok(None);
        };
        if self
            .facts
            .associated
            .comparison(declaration.definition)
            .is_some()
        {
            return Ok(None);
        }
        if !self.uses_comparison(node, method, left, right)? {
            return Ok(None);
        }
        if matches!(
            self.availability,
            crate::sema::traits::implementations::Availability::Declarations
        ) {
            return Ok(Some(super::Requirement::Definition(declaration.definition)));
        }
        // Only this source-free latent family can be completed synchronously;
        // every ordinary Validated dependency retains its existing invariant.
        crate::sema::declarations::prepare_comparison(
            self.report,
            self.facts,
            declaration.definition,
        )?;
        Ok(None)
    }
    fn uses_comparison(
        &mut self,
        node: NodeId,
        method: Method,
        left: NodeId,
        right: NodeId,
    ) -> Result<bool, Error> {
        if self
            .report
            .resolution
            .builtin_traits
            .comparison(method.owner())
            .is_none()
        {
            return Ok(false);
        }
        for operand in [left, right] {
            let term = self.term(operand)?;
            match self.head(node, term)? {
                Some(
                    Constructor::Primitive(_) | Constructor::Never | Constructor::Pointer { .. },
                ) => {}
                None => {
                    if !matches!(
                        self.state
                            .infer
                            .unresolved_domain(term)
                            .map_err(|e| self.error(node, e))?,
                        Some(super::Domain::Integer | super::Domain::Float)
                    ) {
                        return Ok(true);
                    }
                }
                _ => return Ok(true),
            }
        }
        Ok(false)
    }
    fn comparison(
        &mut self,
        node: NodeId,
        method: Method,
        left: NodeId,
        right: NodeId,
    ) -> Result<TermId, Error> {
        let declaration = self
            .report
            .resolution
            .builtin_traits
            .comparison(method.owner())
            .ok_or_else(|| self.error(node, "comparison requires PartialEq implementation"))?;
        let methods = declaration
            .methods
            .ok_or_else(|| self.error(node, "missing comparison methods"))?;
        let method = methods
            .get(method)
            .ok_or_else(|| self.error(node, "comparison method is not in canonical owner"))?;
        let actual_subject = self.term(left)?;
        let actual_right = self.term(right)?;
        let (subject, right_type) = if declaration.kind
            == crate::support::comparisons::Comparison::PartialOrd
            && self.sequence_operand(node, actual_subject)?
        {
            (
                self.inferred_regions(node, actual_subject)?,
                self.inferred_regions(node, actual_right)?,
            )
        } else {
            (actual_subject, actual_right)
        };
        let rhs = declaration
            .argument
            .ok_or_else(|| self.error(node, "missing comparison argument"))?;
        let bindings = [
            (
                self.operator_parameter(node, declaration.self_parameter)?,
                Argument::Type(subject),
            ),
            (
                self.operator_parameter(node, rhs)?,
                Argument::Type(right_type),
            ),
        ];
        self.state.call_types.obligations.push((
            node,
            Predicate::trait_application(
                subject,
                ItemId(declaration.definition.0),
                vec![Argument::Type(right_type)],
            ),
        ));
        let Some(Type::FunctionItem { signature, .. }) =
            self.facts.definitions[method.0 as usize].and_then(|ty| self.facts.types.kind(ty))
        else {
            return Err(self.error(node, "missing comparison method signature"));
        };
        let signature = self
            .state
            .infer
            .instantiate(&mut self.facts.types, signature, &bindings)
            .map_err(|e| self.error(node, e))?;
        let callable = self
            .state
            .infer
            .function_item(
                ItemId(method.0),
                signature,
                &[Argument::Type(subject), Argument::Type(right_type)],
            )
            .map_err(|e| self.error(node, e))?;
        let signature = self.call_signature(node, signature)?;
        let receiver = self.child(node, signature, 0)?;
        let actual = self.operand_borrow(node, actual_subject, receiver, false)?;
        let pending =
            self.retain_language_borrow(node, left, method, callable, actual_subject, actual);
        self.state.call_types.methods[pending]
            .1
            .expect_receiver(receiver);
        let expected = self.child(node, signature, 1)?;
        let actual = self.operand_borrow(node, actual_right, expected, false)?;
        self.state.call_types.field_receivers.push(actual_right);
        self.state
            .call_types
            .comparison_borrows
            .push((node, actual, expected));
        self.state.alignment.borrows.push((node, right));
        self.state.calls.push((node, signature));
        self.child(node, signature, 2)
    }
    fn sequence_operand(&mut self, node: NodeId, mut term: TermId) -> Result<bool, Error> {
        loop {
            match self.state.infer.head(&self.facts.types, term) {
                Ok(Some(Constructor::Reference { .. })) => {
                    term = self
                        .state
                        .infer
                        .child(&self.facts.types, term, 0)
                        .map_err(|error| self.error(node, error))?;
                }
                Ok(Some(
                    Constructor::Array(_)
                    | Constructor::ArrayTerm(_)
                    | Constructor::ArrayInfer(_)
                    | Constructor::Slice,
                )) => return Ok(true),
                Ok(_)
                | Err(
                    crate::types::infer::Error::Normalization
                    | crate::types::infer::Error::Unresolved,
                ) => return Ok(false),
                Err(error) => return Err(self.error(node, error)),
            }
        }
    }
    /// When the finished left operand rules out the builtin scalar path, the
    /// actual comparison can supply a constructor or call with its expected type.
    pub(super) fn prepare_comparison_rhs(
        &mut self,
        node: NodeId,
        method: Method,
        result_context: Option<TermId>,
    ) -> Result<(), Error> {
        let Kind::Binary { left, right, .. } = self.kind(node) else {
            return Err(self.error(node, "invalid comparison operand preparation"));
        };
        let subject = self.term(left)?;
        if !self.comparison_requires_selection(node, subject)? {
            self.state.work.push(Work::Exit(node, result_context));
            self.state.work.push(Work::Enter(right, None));
            return Ok(());
        }
        let (self_type, rhs, coerce) = self.comparison_rhs(node, right, subject)?;
        let result =
            self.source_comparison_call(node, method, (left, right), (subject, self_type, rhs))?;
        self.state.work.push(Work::CompleteExpression(node, result));
        self.state.work.push(coerce);
        self.state.work.push(Work::EnterComparisonRhs {
            node,
            operand: right,
            expected: rhs,
        });
        Ok(())
    }

    pub(super) fn enter_comparison_rhs(
        &mut self,
        node: NodeId,
        operand: NodeId,
        expected: TermId,
    ) -> Result<Option<Dependency>, Error> {
        if let Some(dependency) = self.refine_call_inputs(node, expected)? {
            return Ok(Some(dependency));
        }
        let context = if self.contextual_head(node, expected)?.is_some() {
            // Context can settle the operand's shape before its own call
            // inputs. Give it independent regions until the final coercion
            // relates the actual operand to the comparison parameter.
            let context = match self.try_inferred_regions(operand, expected)? {
                Ok(context) => context,
                Err(crate::types::infer::Error::Normalization) => expected,
                Err(error) => return Err(self.error(operand, error)),
            };
            Some(context)
        } else {
            None
        };
        self.state.work.push(Work::Enter(operand, context));
        Ok(None)
    }

    fn source_comparison_operator(
        &mut self,
        node: NodeId,
        method: Method,
        left: NodeId,
        right: NodeId,
    ) -> Result<TermId, Error> {
        let subject = self.term(left)?;
        let actual_right = self.term(right)?;
        let (self_type, right_type) = if self.builtin_comparison(node, subject, actual_right)? {
            (subject, actual_right)
        } else {
            let (self_type, rhs, coerce) = self.comparison_rhs(node, right, subject)?;
            self.state.work.push(coerce);
            (self_type, rhs)
        };
        self.source_comparison_call(
            node,
            method,
            (left, right),
            (subject, self_type, right_type),
        )
    }

    fn comparison_rhs(
        &mut self,
        node: NodeId,
        operand: NodeId,
        subject: TermId,
    ) -> Result<(TermId, TermId, Work), Error> {
        // Fresh regions let trait selection fix Rhs without equating the
        // lifetimes of the two operand places. Actual borrows relate them later.
        let rhs = self.variable(node, super::Domain::Any)?;
        self.state.coerced_operands.insert(node, rhs);
        let coerce = Work::CoerceOperatorRhs {
            node,
            operand,
            expected: rhs,
            borrow: self.state.call_types.comparison_borrows.len(),
        };
        // Keep a not-yet-normalized subject intact. Its pending projection
        // proof can complete before selection, but it cannot supply fresh
        // lifetime ports until its actual form is known.
        Ok((self.directed_source(node, subject, rhs)?, rhs, coerce))
    }

    fn source_comparison_call(
        &mut self,
        node: NodeId,
        method: Method,
        (left, right): (NodeId, NodeId),
        (subject, self_type, right_type): (TermId, TermId, TermId),
    ) -> Result<TermId, Error> {
        let selected = crate::sema::compiler_items::source_comparison(
            self.report,
            self.facts,
            self.key(node),
            method,
        )?;
        self.state.call_types.obligations.push((
            node,
            Predicate::trait_application(
                self_type,
                ItemId(selected.definition.0),
                vec![Argument::Type(right_type)],
            ),
        ));
        self.complete_method_arguments(node, selected.method)?;
        let ty = self.facts.definitions[selected.method.0 as usize]
            .ok_or_else(|| self.error(node, "source comparison lost its actual callable"))?;
        if !matches!(self.facts.types.kind(ty), Some(Type::FunctionItem {item, signature, ..})
            if item.0 == selected.method.0 && signature == selected.signature)
        {
            return Err(self.error(
                node,
                "source comparison callable differs from its current header",
            ));
        }
        let callable = self.generic_function(node, selected.method, ty)?;
        let signature = self.child(node, callable, 0)?;
        let signature = self.call_signature(node, signature)?;
        let receiver = self.child(node, signature, 0)?;
        if self_type != subject {
            let bound = self.child(node, receiver, 0)?;
            self.shape_equation(node, self_type, bound)?;
        }
        let actual = self.operand_borrow(node, subject, receiver, false)?;
        let pending =
            self.retain_language_borrow(node, left, selected.method, callable, subject, actual);
        self.state.call_types.methods[pending]
            .1
            .expect_receiver(receiver);
        let expected = self.child(node, signature, 1)?;
        let actual = self.operand_borrow(node, right_type, expected, false)?;
        self.state.call_types.field_receivers.push(right_type);
        self.state
            .call_types
            .comparison_borrows
            .push((node, actual, expected));
        self.state.alignment.borrows.push((node, right));
        self.state.calls.push((node, signature));
        self.child(node, signature, 2)
    }
    /// After this comparison's own goals have been selected where possible,
    /// its right operand coerces to `Rhs`. Two raw pointers are then builtin
    /// scalar operands, so the coerced right type must equal the left
    /// (`enforce_builtin_binop_types`).
    pub(super) fn coerce_operator_rhs(
        &mut self,
        node: NodeId,
        operand: NodeId,
        expected: TermId,
        borrow: usize,
    ) -> Result<Option<Dependency>, Error> {
        if let Some(dependency) = self.refine_call_inputs(node, expected)? {
            return Ok(Some(dependency));
        }
        let mark = self.state.adjustments.len();
        self.coerce(operand, expected)?;
        self.borrow_unconverted_rhs(node, operand, mark, borrow)?;
        let crate::syntax::ast::Kind::Binary { left, .. } = self.kind(node) else {
            return Err(self.error(node, "invalid comparison operand continuation"));
        };
        let subject = self.term(left)?;
        if let (Some(left), Some(right)) = (
            self.raw_pointer_operand(node, subject)?,
            self.raw_pointer_operand(node, expected)?,
        ) {
            self.equate(node, left, right)?;
        }
        Ok(None)
    }
    /// An identity coercion to `Rhs` leaves the right operand in its own type,
    /// which can differ from `Rhs` in regions. The operand is then borrowed in
    /// that type, and the borrow is related to the `Rhs` parameter as a
    /// receiver borrow is. A converted operand keeps its borrow of `Rhs`.
    fn borrow_unconverted_rhs(
        &mut self,
        node: NodeId,
        operand: NodeId,
        mark: usize,
        borrow: usize,
    ) -> Result<(), Error> {
        let Some(index) = (mark..self.state.adjustments.len())
            .rev()
            .find(|&index| self.state.adjustments[index].node == operand)
        else {
            return Ok(());
        };
        let adjustment = &mut self.state.adjustments[index];
        if adjustment.kind != super::AdjustmentKind::Equality
            || adjustment.reset
            || self.state.callable_adjustments.contains_key(&index)
        {
            return Ok(());
        }
        adjustment.expected = adjustment.actual;
        let actual = adjustment.actual;
        let previous = self
            .state
            .call_types
            .comparison_borrows
            .get(borrow)
            .filter(|(site, ..)| *site == node)
            .map(|&(_, previous, _)| previous)
            .ok_or_else(|| self.error(node, "comparison lost its right operand borrow"))?;
        let Some(Constructor::Reference {
            mutable: false,
            region,
        }) = self.head(node, previous)?
        else {
            return Err(self.error(node, "comparison right borrow is not shared"));
        };
        let borrowed = self
            .state
            .infer
            .construct(
                Constructor::Reference {
                    mutable: false,
                    region,
                },
                &[actual],
            )
            .map_err(|e| self.error(node, e))?;
        self.state.call_types.comparison_borrows[borrow].1 = borrowed;
        Ok(())
    }
    /// One shared reference layer is peeled, as rustc's builtin rule does.
    fn raw_pointer_operand(&mut self, node: NodeId, term: TermId) -> Result<Option<TermId>, Error> {
        let (term, head) = match self.settled_head(node, term)? {
            Some(Constructor::Reference { mutable: false, .. }) => {
                let referent = self.child(node, term, 0)?;
                (referent, self.settled_head(node, referent)?)
            }
            head => (term, head),
        };
        Ok(matches!(head, Some(Constructor::Pointer { .. })).then_some(term))
    }
    pub(super) fn operand_borrow(
        &mut self,
        node: NodeId,
        subject: TermId,
        expected: TermId,
        mutable: bool,
    ) -> Result<TermId, Error> {
        let region =
            self.body_region(node, crate::sema::model::BodyRegionOrigin::ExpressionBorrow)?;
        let actual = self
            .state
            .infer
            .construct(Constructor::Reference { mutable, region }, &[subject])
            .map_err(|e| self.error(node, e))?;
        self.shape_equation(node, actual, expected)?;
        Ok(actual)
    }
}

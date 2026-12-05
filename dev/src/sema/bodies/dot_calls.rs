//! A selected receiver call shares ordinary callable inference and explicit-place borrowing.
use super::{Checker, Constructor, DefId, Error, NodeId, TermId};
use crate::{
    sema::{
        methods::{Call, receiver, selection::Caller},
        model::{AdjustmentKind, BodyRegionOrigin, Coercion},
    },
    types::infer::Solved,
};
#[cfg(test)]
#[path = "../../../tests/invariants/waiting_headers.rs"]
mod header_tests;

/// One real receiver adjustment also owns its single unsized conversion.
struct Adjusted {
    dereferences: u32,
    borrow: Option<TermId>,
    actual: TermId,
    converted: TermId,
}

pub(super) struct Pending {
    method: DefId,
    pub(super) callable: TermId,
    dereferences: u32,
    borrow: Option<TermId>,
    actual: TermId,
    expected: TermId,
    unsize: bool,
}
impl Pending {
    pub(super) const fn borrowed(
        method: DefId,
        callable: TermId,
        dereferences: u32,
        actual: TermId,
        expected: TermId,
    ) -> Self {
        Self {
            method,
            callable,
            dereferences,
            borrow: Some(actual),
            actual,
            expected,
            unsize: false,
        }
    }
    pub(super) fn expect_receiver(&mut self, expected: TermId) {
        self.expected = expected;
    }
    pub(super) const fn method(&self) -> DefId {
        self.method
    }
    pub(super) const fn capture_receiver(&self) -> (u32, Option<TermId>) {
        (self.dereferences, self.borrow)
    }
    pub(super) fn value_types(&self, solved: &Solved) -> [crate::types::TypeId; 3] {
        [self.callable, self.actual, self.expected].map(|term| solved.types[term.0 as usize])
    }
}

impl Checker<'_> {
    #[expect(
        clippy::too_many_lines,
        reason = "one method-call protocol: receiver choice, adjustment, signature, then the expected result before arguments"
    )]
    pub(super) fn method_arguments(
        &mut self,
        node: NodeId,
        headers: Option<Box<std::vec::IntoIter<DefId>>>,
        expectation: super::Expectation,
    ) -> Result<Option<super::Dependency>, Error> {
        if let Some(headers) = headers {
            return self.method_headers(node, headers, expectation);
        }
        let site = self
            .report
            .resolution
            .method_calls
            .get(&self.key(node))
            .copied()
            .ok_or_else(|| self.error(node, "missing resolved method call site"))?;
        let term = self.method_receiver_term(node, site.receiver)?;
        if let Some(dependency) = self.receiver_readiness(node, term)? {
            self.state
                .work
                .push(super::Work::MethodArguments(node, None, expectation));
            return Ok(Some(dependency));
        }
        let environment = self.trait_query_environment(node)?;
        let traits = self.trait_assumptions(node)?;
        let key = self.key(node);
        let progress = receiver::choose(
            self.report,
            self.facts,
            &mut self.state.infer,
            key,
            term,
            site,
            Caller {
                availability: self.availability,
                environment: environment.as_ref(),
                traits: traits.as_deref(),
            },
        )?;
        let selected = match progress {
            receiver::Progress::Ready(selected) => selected,
            receiver::Progress::Absent(message, tail) => {
                return if self.advance_method_receiver(
                    node,
                    site.receiver,
                    (term, tail),
                    expectation,
                )? {
                    Ok(None)
                } else {
                    Err(self.error(node, message))
                };
            }
            receiver::Progress::Prepare(members) => {
                return self.method_headers(node, Box::new(members), expectation);
            }
        };
        if selected.from_bound {
            self.facts.methods.bound_uses.insert(key, selected.method);
        }
        let adjusted = self.bind_selected_receiver(node, site.receiver, term, selected)?;
        self.facts.methods.demand_library_method(selected.method);
        self.complete_method_arguments(node, selected.method)?;
        let ty = self.facts.definitions[selected.method.0 as usize]
            .ok_or_else(|| self.error(node, "missing selected method type"))?;
        let callable = self.generic_function(node, selected.method, ty)?;
        let signature = self.child(node, callable, 0)?;
        let signature = self.call_signature(node, signature)?;
        let expected = self.child(node, signature, 0)?;
        let Adjusted {
            dereferences,
            borrow,
            actual,
            converted,
        } = if let Some(adjusted) = adjusted {
            adjusted
        } else {
            self.receiver_adjustment(node, site.receiver, term, selected)?
        };
        if selected.borrow.is_some()
            && let Some(borrow) = borrow
            && !selected.unsize
        {
            self.check_array_into_iter(node, site, selected.method, borrow)?;
        }
        if borrow.is_some() && self.report.package.uses_source_bindings() {
            self.check_raw_implicit_receiver(node, site.receiver, selected.method)?;
        }
        if let Some(borrow) = borrow
            && matches!(
                self.head(node, borrow)?,
                Some(Constructor::Reference { mutable: true, .. })
            )
        {
            self.mark_mutable_language_place(site.receiver)?;
        }
        let shape = if selected.from_bound {
            converted
        } else {
            self.refine_trait_receiver_regions(node, selected.method, ty, converted)?
        };
        self.shape_equation(node, shape, expected)?;
        self.state.call_types.methods.push((
            node,
            Pending {
                method: selected.method,
                callable,
                dereferences,
                borrow,
                actual,
                expected,
                unsize: selected.unsize,
            },
        ));
        self.complete_method_receiver(
            node,
            borrow,
            super::protocol_control::OpenCall {
                callable,
                signature,
            },
        )?;
        self.retain_active_call(node, signature, callable)?;
        self.expect_call_result(node, signature, expectation, false)?;
        self.schedule_call_arguments(node, signature, site.arguments, 1)?;
        Ok(None)
    }

    fn check_array_into_iter(
        &mut self,
        node: NodeId,
        site: crate::resolve::model::MethodCall,
        method: DefId,
        borrow: TermId,
    ) -> Result<(), Error> {
        use crate::{support::diagnostics::WarningCode, support::iteration::Trait};
        let key = self.key(node);
        if self.facts.safety_policies.array_into_iter(key)
            == crate::resolve::lint_policy::Level::Allow
            || self
                .report
                .resolution
                .builtin_traits
                .iteration()
                .is_none_or(|iteration| iteration.get(Trait::IntoIterator).method != method)
        {
            return Ok(());
        }
        let referent = self.child(node, borrow, 0)?;
        if !receiver::array(self.head(node, referent)?) {
            return Ok(());
        }
        let span = crate::sema::methods::names::receiver_span(self.report, key, site)
            .map_err(|message| self.error(node, message))?;
        self.facts.must_use_diagnostic(
            self.report,
            key,
            span.start,
            0,
            WarningCode::ArrayIntoIter,
            "this call iterates by reference in older editions and by value in Rust 2021".into(),
        )
    }

    /// Retain the exact candidate allocation across waits rather than probing
    /// the growing ready prefix again after every completed declaration.
    fn method_headers(
        &mut self,
        node: NodeId,
        mut members: Box<std::vec::IntoIter<DefId>>,
        expectation: super::Expectation,
    ) -> Result<Option<super::Dependency>, Error> {
        for definition in members.by_ref() {
            self.state.steps = self.state.steps.saturating_add(1);
            if self.state.steps > 1_000_000 {
                return Err(self.error(node, "method header work budget exceeded"));
            }
            if self
                .facts
                .definitions
                .get(definition.0 as usize)
                .is_some_and(Option::is_none)
            {
                self.state.work.push(super::Work::MethodArguments(
                    node,
                    Some(members),
                    expectation,
                ));
                return Ok(Some(super::Dependency {
                    requirement: super::Requirement::Definition(definition),
                    source: self.key(node),
                }));
            }
        }
        self.state
            .work
            .push(super::Work::MethodArguments(node, None, expectation));
        Ok(None)
    }

    /// Method syntax consults the actual diagnostic marker independently of
    /// unsafe permission; projections below have a real generated borrow.
    pub(in crate::sema::bodies) fn check_raw_implicit_receiver(
        &mut self,
        call: NodeId,
        receiver: NodeId,
        method: DefId,
    ) -> Result<(), Error> {
        self.raw_implicit_receiver(call, receiver, method, false, false)
    }
    pub(in crate::sema::bodies) fn check_published_raw_receiver(
        &mut self,
        call: NodeId,
        receiver: NodeId,
        method: DefId,
    ) -> Result<(), Error> {
        self.check_raw_projection_borrow(call, receiver, method, true)
    }
    pub(in crate::sema::bodies) fn check_raw_projection_borrow(
        &mut self,
        call: NodeId,
        receiver: NodeId,
        method: DefId,
        published: bool,
    ) -> Result<(), Error> {
        self.raw_implicit_receiver(call, receiver, method, published, true)
    }
    fn raw_implicit_receiver(
        &mut self,
        call: NodeId,
        mut receiver: NodeId,
        method: DefId,
        published: bool,
        projection: bool,
    ) -> Result<(), Error> {
        use crate::syntax::ast::{Kind, Unary};
        loop {
            self.state.steps = self.state.steps.saturating_add(1);
            if self.state.steps > 1_000_000 {
                return Err(self.error(call, "raw receiver place work budget exceeded"));
            }
            match self.kind(receiver) {
                Kind::Group(base)
                | Kind::Attributed { value: base, .. }
                | Kind::Field { value: base, .. }
                | Kind::Index { value: base, .. } => receiver = base,
                Kind::Unary {
                    op: Unary::Dereference,
                    operand,
                } => {
                    let pointer = if published {
                        matches!(
                            self.facts.types.kind(self.ty(operand)?),
                            Some(crate::types::Kind::Pointer { .. })
                        )
                    } else {
                        let term = self.term(operand)?;
                        matches!(self.head(call, term)?, Some(Constructor::Pointer { .. }))
                    };
                    if pointer {
                        let marked = if projection {
                            true
                        } else {
                            match self.facts.no_implicit_autorefs(self.report, method)? {
                                crate::sema::header_attributes::ContractKnowledge::KnownPresent(()) => true,
                                crate::sema::header_attributes::ContractKnowledge::KnownAbsent => false,
                                crate::sema::header_attributes::ContractKnowledge::Unknown
                                    if self.report.resolution.definitions[method.0 as usize]
                                        .node
                                        .is_none() =>
                                {
                                    false
                                }
                                crate::sema::header_attributes::ContractKnowledge::Unknown => return Err(self.error(call,
                                    "source raw-pointer receiver lacks its actual diagnostic contract")),
                            }
                        };
                        if marked {
                            let key = self.key(call);
                            let offset = self
                                .report
                                .package
                                .unit(key.file)
                                .configured
                                .ast
                                .node(call)
                                .span
                                .start;
                            self.facts.must_use_diagnostic(self.report, key, offset, 0,
                                crate::support::diagnostics::WarningCode::DangerousImplicitAutorefs,
                                "implicit autoref creates a reference to the dereference of a raw pointer".to_owned(),
                            )?;
                        }
                        return Ok(());
                    }
                    receiver = operand;
                }
                // An explicit reference is not an implicit raw-pointer borrow.
                _ => return Ok(()),
            }
        }
    }

    /// Bind structural Self to the exact fresh borrow before generic arguments.
    fn bind_selected_receiver(
        &mut self,
        node: NodeId,
        receiver: NodeId,
        term: TermId,
        selected: receiver::Selected,
    ) -> Result<Option<Adjusted>, Error> {
        let structural = selected.self_term.is_some()
            && self
                .facts
                .associated
                .schema(selected.method)
                .is_some_and(|schema| {
                    !matches!(
                        self.facts.types.kind(schema.self_type),
                        Some(crate::types::Kind::Adt(..))
                    )
                });
        // A structural Self may itself be an autoref. Bind it to the real fresh
        // borrow, never the static region used only in isolated shape probes.
        let adjusted = if structural {
            Some(self.receiver_adjustment(node, receiver, term, selected)?)
        } else {
            None
        };
        if let Some(mut subject) = selected.self_term {
            if let Some(adjusted) = &adjusted {
                subject = adjusted.converted;
                let references = self
                    .facts
                    .methods
                    .receivers
                    .get(&selected.method)
                    .ok_or_else(|| self.error(node, "missing structural receiver shape"))?
                    .1;
                for _ in 0..references {
                    subject = self.child(node, subject, 0)?;
                }
            }
            let implementation = self
                .facts
                .associated
                .member_owner(selected.method)
                .ok_or_else(|| self.error(node, "missing selected receiver owner"))?;
            self.state
                .call_types
                .method_owners
                .insert(node, (implementation, subject));
        }
        Ok(adjusted)
    }

    fn receiver_adjustment(
        &mut self,
        node: NodeId,
        receiver: NodeId,
        term: TermId,
        selected: receiver::Selected,
    ) -> Result<Adjusted, Error> {
        let (dereferences, borrow, actual) =
            self.adjust_method_receiver(node, receiver, term, selected)?;
        let converted = if selected.unsize {
            self.unsize_method_receiver(node, actual)?
        } else {
            actual
        };
        Ok(Adjusted {
            dereferences,
            borrow,
            actual,
            converted,
        })
    }

    fn unsize_method_receiver(&mut self, node: NodeId, actual: TermId) -> Result<TermId, Error> {
        let Some(reference @ Constructor::Reference { .. }) = self.head(node, actual)? else {
            return Err(self.error(node, "unsized method receiver requires a reference"));
        };
        let array = self.child(node, actual, 0)?;
        let element = self.child(node, array, 0)?;
        let slice = self
            .state
            .infer
            .construct(Constructor::Slice, &[element])
            .map_err(|e| self.error(node, e))?;
        self.state
            .infer
            .construct(reference, &[slice])
            .map_err(|e| self.error(node, e))
    }

    fn adjust_method_receiver(
        &mut self,
        node: NodeId,
        source: NodeId,
        term: TermId,
        selected: receiver::Selected,
    ) -> Result<(u32, Option<TermId>, TermId), Error> {
        let mut actual = self.builtin_method_dereferences(node, term, selected.dereferences)?;
        let mut dereferences = selected.dereferences;
        let mut borrow = selected.borrow;
        if borrow.is_none()
            && let Some(Constructor::Reference { mutable, .. }) = self.head(node, actual)?
        {
            dereferences += 1;
            actual = self.child(node, actual, 0)?;
            borrow = Some(mutable);
        }
        if dereferences != 0 {
            // Reborrowing creates a storage place absent from source node facts.
            // Prepare its fields before immutable ownership/loan queries consume
            // that place, including plain generic fields with no projections.
            self.state.call_types.field_receivers.push(actual);
        }
        let borrow = if let Some(mutable) = borrow {
            let region = self.body_region(node, BodyRegionOrigin::ExpressionBorrow)?;
            let value = self
                .state
                .infer
                .construct(Constructor::Reference { mutable, region }, &[actual])
                .map_err(|e| self.error(node, e))?;
            if dereferences == 0 {
                self.state.alignment.borrows.push((node, source));
            }
            actual = value;
            Some(value)
        } else {
            None
        };
        Ok((dereferences, borrow, actual))
    }

    pub(super) fn publish_methods(&mut self, solved: &Solved) -> Result<(), Error> {
        for index in 0..self.state.call_types.comparison_borrows.len() {
            let (node, actual, expected) = self.state.call_types.comparison_borrows[index];
            let key = self.key(node);
            let (actual, expected) = (
                solved.types[actual.0 as usize],
                solved.types[expected.0 as usize],
            );
            self.facts.methods.retain_comparison_borrow(key, actual);
            self.facts.retain_coercion(Coercion {
                body: self.state.body,
                source: key,
                actual,
                expected,
                kind: AdjustmentKind::Equality,
                reference: None,
            });
        }
        for index in 0..self.state.call_types.methods.len() {
            let (node, pending) = &self.state.call_types.methods[index];
            let key = self.key(*node);
            let actual = solved.types[pending.actual.0 as usize];
            let expected = solved.types[pending.expected.0 as usize];
            // An erased index keeps no call of its own; its operand's Deref
            // steps are actual calls at the same expression.
            if self.source_scalar_assignment_solved(*node, solved)?
                || (self.source_primitive_index_solved(*node, solved)?
                    && !self.access_step_method(*node, index))
            {
                continue;
            }
            if self.source_scalar_unary_type(*node, actual)
                || self.source_scalar_binary_solved(*node, actual, solved)?
                || self.source_scalar_comparison_solved(*node, solved)?
            {
                // Its actual source clauses were checked by the ordinary solver;
                // emitting the primitive operation must not call its own body.
                self.state.checks.push(*node);
                continue;
            }
            if !self.access_step_method(*node, index)
                && !matches!(self.kind(*node), crate::syntax::ast::Kind::Field { .. })
            {
                self.facts.methods.calls.insert(
                    key,
                    Call {
                        method: pending.method,
                        callable: solved.types[pending.callable.0 as usize],
                        dereferences: pending.dereferences,
                        borrow: pending.borrow.map(|term| solved.types[term.0 as usize]),
                        receiver: expected,
                    },
                );
            }
            self.facts.retain_coercion(Coercion {
                body: self.state.body,
                source: key,
                actual,
                expected,
                kind: if pending.unsize {
                    AdjustmentKind::ArrayToSlice
                } else {
                    AdjustmentKind::Equality
                },
                reference: None,
            });
        }
        Ok(())
    }
}

impl Checker<'_> {
    pub(super) fn retain_language_method(
        &mut self,
        node: NodeId,
        method: DefId,
        callable: TermId,
        receiver: TermId,
    ) {
        self.state.call_types.methods.push((
            node,
            Pending {
                method,
                callable,
                dereferences: 0,
                borrow: None,
                actual: receiver,
                expected: receiver,
                unsize: false,
            },
        ));
    }
}

impl Checker<'_> {
    pub(super) fn retain_language_borrow(
        &mut self,
        node: NodeId,
        source: NodeId,
        method: DefId,
        callable: TermId,
        subject: TermId,
        receiver: TermId,
    ) -> usize {
        self.state.call_types.field_receivers.push(subject);
        self.state.alignment.borrows.push((node, source));
        let pending = (
            node,
            Pending::borrowed(method, callable, 0, receiver, receiver),
        );
        if let Some(index) = self.language_index_method(node) {
            self.state.call_types.methods[index] = pending;
            index
        } else {
            let index = self.state.call_types.methods.len();
            self.state.call_types.methods.push(pending);
            index
        }
    }
}

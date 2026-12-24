use crate::names::source_bindings::Role;
use crate::names::types::FactResult;

use super::declarations::generics::Argument;
use super::{
    AwaitPlan, Body, Checker, Children, Class, DefId, Function, Graph, Kind, Missing, NodeId,
    Operation, PendingOp, Predicate, Region, Result, Shape, Site, Syntax, Term, TypeId, UNIT,
    Value, store,
};

#[derive(Clone, Copy)]
pub(in crate::names::types) struct GeneratorContract {
    pub(in crate::names::types) item: DefId,
    pub(in crate::names::types) option: TypeId,
    pub(in crate::names::types) variants: [u32; 2],
}

mod await_contract;
mod coroutine;
mod generator_contract;
mod inspection;
mod source_sum;

#[derive(Clone, Copy)]
pub(super) enum Suspension {
    None,
    AsyncFunction,
    AsyncBlock {
        def: DefId,
        moving: bool,
    },
    Generator {
        def: DefId,
        item: Term,
        moving: bool,
    },
    Coroutine {
        def: DefId,
        input: Term,
        item: Term,
        moving: bool,
    },
}

impl Suspension {
    pub(super) fn block_capture(self) -> Option<(DefId, bool)> {
        match self {
            Self::Generator { def, moving, .. }
            | Self::Coroutine { def, moving, .. }
            | Self::AsyncBlock { def, moving } => Some((def, moving)),
            _ => None,
        }
    }
}

impl Body<'_, '_> {
    // Only the completed frame tells us which locals cross a suspension.
    // Keep these obligations until liveness has selected the frame fields.
    pub(super) fn defer_future_marker(
        &mut self,
        site: Site,
        goal: &super::declarations::traits::Goal,
    ) -> bool {
        use crate::names::external::AutoMarker;
        if !self.checker.for_lowir
            || self.checker.listing.types
            || !self.checker.requests.bodies
            || goal.assumption_only
            || self.scratch.trait_work.proof.evidence.rejected_negative
            || !matches!(
                self.checker.graph.auto_marker(goal.definition),
                Some(AutoMarker::Send | AutoMarker::Sync)
            )
        {
            return false;
        }
        let Ok(Some(subject)) = self
            .scratch
            .terms
            .finish_known(&mut self.checker.typed.types, goal.subject)
        else {
            return false;
        };
        if !self
            .scratch
            .trait_work
            .proof
            .evidence
            .deferred_future_marker
            && !matches!(self.checker.typed.types.get(subject), Shape::Future(..))
        {
            return false;
        }
        self.checker.future_markers.push((
            site,
            goal.definition,
            subject,
            self.trait_owner.or(self.scratch.closure_contract_owner),
        ));
        true
    }

    pub(super) fn async_function_output(&self, owner: DefId, result: TypeId) -> Option<TypeId> {
        if let Shape::Opaque(id, ..) = self.checker.typed.types.get(result)
            && id.owner == owner
            && self.checker.graph.written_async_function(owner)
        {
            let declaration = self.checker.typed.opaque_returns.as_ref()?.get(id);
            // The declaration contributes the Future obligation and the
            // equality between its Output and the authored body result.
            let [_, (_, Predicate::ProjectionEq(_, output))] = &*declaration.bounds else {
                unreachable!("checked async signature is missing its output equality");
            };
            return Some(*output);
        }
        None
    }

    pub(super) fn await_value(
        &mut self,
        site: Site,
        operand: Site,
        reachable: bool,
    ) -> Result<Value> {
        if !matches!(
            self.suspension,
            Suspension::AsyncFunction | Suspension::AsyncBlock { .. }
        ) {
            return Err(self
                .checker
                .error(site, "await is only allowed inside an async body"));
        }
        let value = self.expression(operand, None, reachable)?;
        let errors = (
            "await requires its source IntoFuture and Future methods",
            "source await method must belong to a trait",
        );
        let conversion =
            self.checker
                .source_trait_method(site, Role::IntoFutureIntoFuture, errors)?;
        let poll = self
            .checker
            .source_trait_method(site, Role::FuturePoll, errors)?;
        if !self.checker.typed.await_conversion_checked {
            self.checker.check_await_conversion(site, conversion)?;
        }
        if self.checker.typed.await_variants.is_none() {
            self.checker.check_poll_contract(site, poll)?;
        }
        let executes = reachable && !value.diverges;
        let (conversion, conversion_sig, future) =
            self.implicit_trait_call(site, conversion, value.term, executes)?;
        self.settle_pattern_input(future)?;
        let (poll, poll_sig, state) = self.implicit_trait_call(site, poll, future, executes)?;
        self.settle_pattern_input(state)?;
        let item = self.await_poll_result(site, state)?;
        let index = u32::try_from(self.scratch.await_plans.len())?;
        self.scratch.await_plans.push(AwaitPlan {
            conversion: (conversion, conversion_sig),
            poll: (poll, poll_sig),
        });
        self.scratch
            .operations
            .push((site, PendingOp::Known(Operation::Await(index))));
        Ok(Value {
            term: item,
            diverges: value.diverges,
        })
    }

    fn await_poll_result(&mut self, site: Site, state: Term) -> Result<Term> {
        let graph = self.checker.graph;
        let invalid = "Future::poll must return its source Poll type";
        let (state, shape) = self.shape(state);
        let Some(Shape::Aggregate(def, _, _, arguments)) = shape else {
            return Err(self.checker.error(site, invalid));
        };
        if Some(def) != graph.role(Role::Poll) {
            return Err(self.checker.error(site, invalid));
        }
        let arguments = if state.concrete().is_some() {
            self.checker.typed.types.arguments.get(arguments)
        } else {
            self.scratch.terms.deferred_arguments(arguments)
        };
        let [Argument::Type(item)] = arguments else {
            return Err(self.checker.error(site, invalid));
        };
        Ok(*item)
    }

    pub(super) fn finish_await(&mut self, index: u32) -> Result<u32> {
        let AwaitPlan { conversion, poll } = self.scratch.await_plans[index as usize];
        let conversion = (
            self.finish_term(conversion.0)?,
            self.finish_term(conversion.1)?,
        );
        let poll = (self.finish_term(poll.0)?, self.finish_term(poll.1)?);
        let plans = &mut self.checker.typed.await_plans;
        let index = u32::try_from(plans.len())?;
        plans.push(AwaitPlan { conversion, poll });
        Ok(index)
    }

    pub(super) fn generator(
        &mut self,
        site: Site,
        statements: Children,
        tail: Option<NodeId>,
        moving: bool,
    ) -> Result<Value> {
        let graph = self.checker.graph;
        if !graph.requests_feature("gen_blocks")
            && !graph.expansion.as_ref().is_some_and(|expanded| {
                expanded.permits_feature(site.file, self.checker.span(site).start, "gen_blocks")
            })
        {
            return Err(self
                .checker
                .error(site, "generator blocks require gen_blocks"));
        }
        let def = self.checker.bindings[&site];
        let item = self.scratch.terms.variable(Class::Any);
        self.resumable_block(
            site,
            (statements, tail),
            Suspension::Generator { def, item, moving },
            UNIT.into(),
        )?;
        self.checker.require_generator_contract(site)?;
        if self.checker.requests.bodies && !self.checker.listing.types {
            self.scratch
                .operations
                .push((site, PendingOp::Known(Operation::Generator)));
        }
        let item = self.scratch.terms.root(item);
        let arguments = self.frame_arguments()?;
        let ty = self
            .scratch
            .terms
            .generator(&mut self.checker.typed.types, def, item, &arguments);
        Ok(self.simple(site, Value::new(ty)))
    }

    pub(super) fn async_block(
        &mut self,
        site: Site,
        children: (Children, Option<NodeId>),
        moving: bool,
    ) -> Result<Value> {
        let def = self.checker.bindings[&site];
        let output = self.scratch.terms.variable(Class::Any);
        let captures = self.resumable_block(
            site,
            children,
            Suspension::AsyncBlock { def, moving },
            output,
        )?;
        self.checker.require_poll_contract(site)?;
        let output = Argument::Type(self.scratch.terms.root(output));
        let mut arguments = self.frame_arguments()?;
        let arguments = if arguments.is_empty() {
            std::slice::from_ref(&output)
        } else {
            arguments.insert(0, output);
            &arguments
        };
        let identity = store::OpaqueId {
            owner: def,
            index: 0,
        };
        let frame =
            self.scratch
                .terms
                .future(&mut self.checker.typed.types, identity, captures, arguments);
        if self.checker.requests.bodies && !self.checker.listing.types {
            self.scratch
                .operations
                .push((site, PendingOp::Known(Operation::AsyncBlock)));
        }
        Ok(self.simple(site, Value::new(frame)))
    }

    fn frame_arguments(&self) -> FactResult<Vec<Argument>> {
        let typed = &self.checker.typed;
        self.scratch
            .closure_contract_owner
            .and_then(|owner| typed.templates.get(&owner))
            .map_or_else(
                || Ok(Vec::new()),
                |template| template.rigid_inputs(typed, self.checker.graph),
            )
    }

    fn resumable_block(
        &mut self,
        site: Site,
        (statements, tail): (Children, Option<NodeId>),
        suspension: Suspension,
        result: Term,
    ) -> Result<store::List> {
        self.check_resumable_body(site, suspension, result, |body| {
            let value = body.block(site, statements, tail, Some(result), true, None)?;
            // The enclosing expression has the frame type.
            let (root, _) = body
                .scratch
                .nodes
                .pop()
                .ok_or(Missing("resumable block root"))?;
            debug_assert_eq!(root, site);
            if !body.is_never(value.term) {
                body.coerce(
                    value.term,
                    result,
                    tail.map_or(site, |tail| site.child(tail)),
                    site,
                )?;
            }
            Ok(())
        })
    }

    fn check_resumable_body(
        &mut self,
        site: Site,
        suspension: Suspension,
        result: Term,
        check: impl FnOnce(&mut Self) -> Result<()>,
    ) -> Result<store::List> {
        let (def, _) = suspension
            .block_capture()
            .ok_or(Missing("suspension block capture"))?;
        let outer = std::mem::replace(&mut self.suspension, suspension);
        if let Some((parent, _)) = outer.block_capture() {
            self.enclosing_resumables.ensure().push(parent);
        }
        let enclosing_captures = self.scratch.capture_uses.take();
        let outer_result = self.return_type.replace(result);
        let outer_controls =
            std::mem::replace(&mut self.inline_control_start, self.scratch.controls.len());
        let checked = check(self);
        self.inline_control_start = outer_controls;
        self.return_type = outer_result;
        self.suspension = outer;
        if outer.block_capture().is_some() {
            self.enclosing_resumables
                .get_mut()
                .ok_or(Missing("enclosing resumables"))?
                .pop();
        }
        let captures = std::mem::replace(&mut self.scratch.capture_uses, enclosing_captures);
        checked?;
        if self.scratch.terms.root(result) == result
            && self.scratch.terms.variable_class(result).is_some()
        {
            self.scratch.terms.bottom(result);
        }
        match captures {
            Some(uses) => self.form_resumable_environment(site, def, *uses),
            None => Ok(store::List::EMPTY),
        }
    }

    pub(super) fn resumable_capture(&self, def: DefId) -> Option<bool> {
        let (generator, moving) = self.suspension.block_capture()?;
        Self::outside_resumable(self.checker.graph, def, generator).then_some(moving)
    }

    pub(super) fn outside_resumable(graph: &Graph, def: DefId, generator: DefId) -> bool {
        let binding = graph.def(def);
        if !matches!(binding.kind, Kind::Local | Kind::Parameter) {
            return false;
        }
        let boundary = graph.def(generator).scope;
        let mut scope = Some(binding.scope);
        while let Some(current) = scope {
            if current == boundary {
                return false;
            }
            scope = graph.scope(current).parent;
        }
        true
    }

    pub(super) fn check_resumable_capture(&self, site: Site, moving: bool) -> Result<()> {
        if !moving && !matches!(self.suspension, Suspension::AsyncBlock { .. }) {
            return Err(self.checker.error(
                site,
                "generator capture requires a checked frame environment",
            ));
        }
        Ok(())
    }

    pub(super) fn yield_value(
        &mut self,
        site: Site,
        operand: Option<Site>,
        reachable: bool,
    ) -> Result<Value> {
        let (item, input) = match self.suspension {
            Suspension::Generator { item, .. } => (item, UNIT.into()),
            Suspension::Coroutine { item, input, .. } => (item, input),
            _ => {
                return Err(self
                    .checker
                    .error(site, "yield requires a generator or coroutine body"));
            }
        };
        let diverges = if let Some(operand) = operand {
            self.expect(operand, item, operand, reachable)?.diverges
        } else {
            self.unify(UNIT.into(), item, site)?;
            false
        };
        Ok(Value {
            term: input,
            diverges,
        })
    }
}

impl Checker<'_> {
    pub(super) fn finish_async_function(
        &mut self,
        function: Function,
        opaque: TypeId,
        output: TypeId,
    ) -> FactResult<()> {
        let Shape::Opaque(id, _, regions, arguments) = self.typed.types.get(opaque) else {
            unreachable!()
        };
        let ty = self
            .typed
            .types
            .intern(Shape::Future(id, regions, arguments));
        self.typed
            .opaque_returns
            .as_mut()
            .ok_or(Missing("opaque return table"))?
            .get_mut(id)
            .hidden = Some(ty);
        if !self.listing.types {
            self.typed
                .async_functions
                .get_or_insert_with(Box::default)
                .insert(function.def, (ty, output));
        }
        Ok(())
    }
}

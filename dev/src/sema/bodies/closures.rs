//! Closure bodies retain separate control state and exchange only interface constraints.
mod bindings;
mod completion;
mod contextual;
mod environment;
pub(super) mod expectations;
mod interface;
mod places;
pub(super) mod universes;
pub(super) mod uses;
use super::{Checker, Constructor, Domain, Error, Kind, NodeId, Scratch, TermId, TypeId, Work};
use crate::{
    syntax::ast::List,
    types::{
        closure::{CallKind, ClosureId},
        infer::{arguments::Argument, refinement::Refinement},
        substitute::Bound,
    },
};

pub(super) type Scheduler = super::nested::Scheduler<super::nested::Payload>;
type Entry = super::nested::Entry<super::nested::Payload>;
use super::nested::{InputRefresh, Payload};
pub(super) struct Metadata {
    root: crate::resolve::unit::NodeKey,
    identity: ClosureId,
    deferred: Option<crate::resolve::model::DefId>,
    constant: Option<NodeId>,
    parameters: List,
    signature: TermId,
    self_ty: TermId,
    bindings: Vec<(crate::resolve::model::DefId, TermId)>,
    captures: Option<Box<uses::Captures>>,
    expected_kind: Option<CallKind>,
    fields: Vec<TermId>,
    pub(super) lifetimes: universes::Interface,
}
impl Metadata {
    /// The body's own callable signature, whose inputs may hold private regions.
    pub(super) fn signature(&self) -> TermId {
        self.signature
    }
    /// The body's imported types of the parent locals it names. They share the
    /// parent's inference holes, which this body may resolve.
    pub(super) fn captured_types(&self) -> Vec<TermId> {
        self.bindings.iter().map(|&(_, term)| term).collect()
    }
    pub(super) const fn identity(&self) -> ClosureId {
        self.identity
    }
}
struct ClosureInput {
    parameters: List,
    result: Option<NodeId>,
    root: NodeId,
    deferred: Option<crate::resolve::model::DefId>,
}

impl Checker<'_> {
    fn closure_input(&self, node: NodeId, constant: Option<NodeId>) -> Result<ClosureInput, Error> {
        let Kind::Closure {
            parameters,
            result,
            body,
            asynchronous,
            immovable,
            ..
        } = self.kind(node)
        else {
            return Err(self.error(node, "missing closure syntax"));
        };
        let deferred = if asynchronous {
            if constant.is_some() {
                return Err(self.error(
                    node,
                    "async closure cannot be checked as a constant closure",
                ));
            }
            let owner = self
                .report
                .resolution
                .async_closure(self.state.module, node)
                .ok_or_else(|| {
                    self.error(node, "async closure lost its own deferred body declaration")
                })?;
            if self.report.resolution.definitions[owner.0 as usize].node != Some(self.key(node)) {
                return Err(self.error(
                    node,
                    "async closure changed its own deferred body declaration",
                ));
            }
            Some(owner)
        } else {
            None
        };
        if immovable || self.facts.marked_coroutine(self.key(node)) {
            return Err(self.error(
                node,
                "coroutine closures require generated coroutine lowering",
            ));
        }
        Ok(ClosureInput {
            parameters,
            result,
            root: body,
            deferred,
        })
    }

    pub(super) fn enter_closure(
        &mut self,
        node: NodeId,
        expected: Option<TermId>,
        constant: Option<NodeId>,
    ) -> Result<(), Error> {
        if self.facts.marked_coroutine(self.key(node)) && constant.is_none() {
            return self.enter_coroutine(node, expected);
        }
        self.require_source_closure_bindings(node)?;
        let ClosureInput {
            parameters,
            result,
            root: body,
            deferred,
        } = self.closure_input(node, constant)?;
        let (nodes, terms) = self.closure_signature_inputs(node, parameters)?;
        let count =
            u32::try_from(nodes.len()).map_err(|_| self.error(node, "too many closure inputs"))?;
        let annotations = self
            .facts
            .closures
            .inputs
            .get(&self.key(node))
            .cloned()
            .unwrap_or_default();
        let (expected, expected_kind) = self.closure_expectation(node, expected, count)?;
        let bound_regions = expected
            .map_or_else(
                || u32::try_from(annotations.len()),
                |expected| Ok(expected.regions),
            )
            .map_err(|_| self.error(node, "too many closure lifetimes"))?;
        let signature = self
            .state
            .infer
            .construct(
                Constructor::Function {
                    bound_regions,
                    parameters: count,
                    unsafe_: false,
                    convention: crate::types::callable::Convention::RUST,
                },
                &terms,
            )
            .map_err(|e| self.error(node, e))?;
        let bindings::Constructed {
            identity,
            self_ty: closure,
            bindings,
        } = self.closure_identity(node, signature, deferred.is_some())?;
        self.closure_slot_ownership(node, closure, signature, &terms, bound_regions)?;
        self.save(node, closure);
        self.state.work.push(Work::Exit(node, None));
        let imported_bindings: Vec<_> =
            bindings.iter().map(|&(definition, _)| definition).collect();
        let mut lifetimes = universes::Interface::new(
            &self.state.call_types.universal_arguments(),
            annotations,
            expected.map(|expected| expected.regions),
        )
        .map_err(|e| self.error(node, e))?;
        let (inputs, imported) = self.closure_body_interface(
            node,
            interface::Inputs {
                terms: &terms,
                self_ty: closure,
                bindings,
            },
            count,
            &mut lifetimes,
            expected,
        )?;
        let signature = imported.signature;
        self.switch_closure_body(Entry {
            source: node,
            inputs,
            state: None,
            payload: Payload::Closure(Metadata {
                root: self.key(body),
                identity,
                deferred,
                constant,
                parameters,
                signature,
                self_ty: imported.self_ty,
                bindings: imported.bindings,
                captures: None,
                expected_kind,
                fields: Vec::new(),
                lifetimes,
            }),
        })?;
        // Importing a captured type transfers its shape, not the parent's
        // normalization evidence. Register every selected root in this body
        // before an expression can inspect its head.
        for definition in imported_bindings {
            let term = self.state.locals[definition.0 as usize]
                .ok_or_else(|| self.error(node, "missing imported closure binding"))?;
            self.defer_normalization(node, crate::types::lifetime_proof::ScopeId::ROOT, term)?;
        }
        self.normalize_closure_inputs(node, signature)?;
        self.advance_projections(node)?;
        // Annotations and structural patterns inspect these imported heads.
        self.closure_parameters(node, signature, nodes, result)?;
        self.state.work.push(Work::CollectClosure(None));
        self.start_body(body)
    }

    /// This signature binds the current body's universals, not another callable.
    /// Its inputs and result are already in this body's lifetime namespace.
    fn normalize_closure_inputs(&mut self, node: NodeId, signature: TermId) -> Result<(), Error> {
        let Some(Constructor::Function { parameters, .. }) = self.head(node, signature)? else {
            return Err(self.error(node, "missing closure body signature"));
        };
        for index in 0..=parameters as usize {
            let term = self.child(node, signature, index)?;
            self.defer_normalization(node, crate::types::lifetime_proof::ScopeId::ROOT, term)?;
        }
        Ok(())
    }

    fn closure_parameters(
        &mut self,
        node: NodeId,
        signature: TermId,
        nodes: Vec<NodeId>,
        result: Option<NodeId>,
    ) -> Result<(), Error> {
        let output = self.child(node, signature, nodes.len())?;
        self.state.result_term = Some(output);
        for (index, mut parameter) in nodes.into_iter().enumerate() {
            while let Kind::Attributed { value, .. } = self.kind(parameter) {
                parameter = value;
            }
            let Kind::Parameter { pattern, ty, .. } = self.kind(parameter) else {
                return Err(self.error(parameter, "missing closure parameter"));
            };
            let term = self.child(parameter, signature, index)?;
            if let Some(ty) = ty {
                let annotation = self.annotation(ty)?;
                self.equate(parameter, term, annotation)?;
            }
            self.binding(pattern, term, None)?;
            self.save(parameter, term);
        }
        if let Some(result) = result {
            let annotation = self.annotation(result)?;
            self.equate(result, output, annotation)?;
        }
        Ok(())
    }

    fn switch_closure_body(&mut self, mut entry: Entry) -> Result<(), Error> {
        let metadata = entry
            .payload
            .closure_mut()
            .map_err(|e| self.error(entry.source, e))?;
        let environment =
            self.nested_projection_environment(entry.source, &mut metadata.lifetimes)?;
        let mapped_environment = environment.is_some();
        let mut scratch = Scratch::default();
        scratch.resumable();
        let mut child = Checker::with_scratch(self.report, self.facts, scratch).state;
        child.infer = std::mem::take(&mut entry.inputs.context);
        child.body = self.key(entry.source);
        child.module = self.state.module;
        child.in_function = true;
        child.safety = self.state.safety;
        if let Some(environment) = environment {
            child
                .projections
                .inherit_environment(environment)
                .map_err(|e| self.error(entry.source, e))?;
        }
        let metadata = entry
            .payload
            .closure()
            .map_err(|e| self.error(entry.source, e))?;
        for &(definition, term) in &metadata.bindings {
            child.locals[definition.0 as usize] = Some(term);
        }
        child.body_binders = metadata
            .lifetimes
            .count()
            .map_err(|e| self.error(entry.source, e))?;
        child.infer.region_equalities.extend(
            metadata
                .lifetimes
                .equations()
                .map_err(|e| self.error(entry.source, e))?,
        );
        child.environment_owner = self.state.environment_owner;
        child
            .method_environment
            .clone_from(&self.state.method_environment);
        child.prepare_parameter_queries();
        if !mapped_environment {
            child
                .trait_environment
                .clone_from(&self.state.trait_environment);
        }
        child.completion = if metadata.constant.is_some() {
            super::readiness::Completion::ConstClosure
        } else {
            super::readiness::Completion::Ordinary
        };
        let source = entry.source;
        self.park_nested(child, entry)?;
        // The inherited view names interface binders. Its first fold needs
        // their aliases even before any body expression has aliased one.
        if mapped_environment {
            self.prepare_universals(source)?;
        }
        Ok(())
    }

    fn lending_interface_ready(&mut self, source: &Metadata) -> Result<bool, Error> {
        use crate::types::infer::Error as Inference;
        if source.deferred().is_none() || self.facts.source_bindings.is_none() {
            return Ok(false);
        }
        for input in [source.signature, source.self_ty] {
            match self.state.infer.resolved(&mut self.facts.types, input) {
                Ok(_) => {}
                Err(Inference::Unresolved | Inference::Normalization) => return Ok(false),
                Err(error) => return Err(self.error(self.state.body.node, error)),
            }
        }
        Ok(true)
    }

    pub(super) fn collect_closure(
        &mut self,
        casts: Option<super::pointer_casts::QueuedCasts>,
    ) -> Result<(), Error> {
        // This child's fresh work queue placed CollectClosure below Enter and
        // CoerceElement. Dependencies resume above it, and mutable-place choices
        // have settled. The enclosing and sibling states remain parked. Prepare
        // only this child's calls; ordinary finish reuses the idempotent cursor
        // before solving and proving all const, region and loan obligations.
        self.finish_field_calls()?;
        let body = self.state.body.node;
        let mut scheduler = self
            .state
            .closures
            .take()
            .ok_or_else(|| self.error(body, "missing closure scheduler"))?;
        let index = scheduler
            .active
            .ok_or_else(|| self.error(body, "missing active closure"))?;
        let (active, mut parent) = scheduler
            .stack
            .pop()
            .ok_or_else(|| self.error(body, "missing enclosing closure state"))?;
        let (entries, descendants) = scheduler.entries.split_at_mut(index + 1);
        let children = uses::children(
            descendants,
            index + 1,
            &self.state.closure_children,
            scheduler
                .resumable_children
                .get(&index)
                .map_or(&[], Vec::as_slice),
        )
        .map_err(|e| self.error(body, e))?;
        self.facts.body_work.canonical_steps += children.len();
        let entry = &mut entries[index];
        let kind = self.collect_capture_environment(entry, parent.body, children)?;
        let metadata = entry
            .payload
            .closure_mut()
            .map_err(|e| self.error(entry.source, e))?;
        let completed = if metadata.constant.is_some() {
            self.facts
                .types
                .complete_const_closure(metadata.identity, kind)
        } else {
            self.facts.types.complete_closure(metadata.identity, kind)
        };
        completed.map_err(|e| self.error(body, e))?;
        let signature = metadata.signature;
        let captured = metadata.captured_types();
        self.prepare_nested_output(
            &mut metadata.lifetimes,
            parent.body,
            Some(signature),
            &captured,
        )?;
        self.closure_result_boundary(&metadata.lifetimes)?;
        // The child resumes these after its real incoming caller constraints.
        // Existing Exit work then performs the full original cast preparation.
        self.resume_closure_casts(casts)?;
        if self.lending_interface_ready(metadata)? {
            // Later uses can ask for a concrete GAT projection before the
            // parent's final inference pass. Complete a determined authored
            // child through the normal publication path now.
            if parent.closure_children.pop() != Some(index) {
                return Err(self.error(body, "authored closure is not its latest collected child"));
            }
            scheduler.stack.push((active, parent));
            self.state.closures = Some(scheduler);
            return Ok(());
        }
        if metadata.deferred.is_some() {
            let growth = crate::support::retained::Growth::map::<ClosureId, (Option<usize>, usize)>(
                scheduler.lending_children.len(),
                scheduler.lending_children.capacity(),
                1,
            );
            self.pay_closure_qualification(body, growth.work.saturating_add(1), growth.bytes)?;
            if scheduler
                .lending_children
                .insert(metadata.identity, (active, index))
                .is_some()
            {
                return Err(self.error(body, "duplicate collected lending child"));
            }
        }
        std::mem::swap(&mut entry.inputs.context, &mut self.state.infer);
        let mut identity = metadata
            .lifetimes
            .closing(&self.state.call_types, false)
            .map_err(|e| self.error(body, e))?;
        let pairs = entry
            .inputs
            .outgoing_regions(&mut self.facts.types, &mut parent.infer, &mut identity)
            .map_err(|e| self.error(body, e))?;
        std::mem::swap(&mut entry.inputs.context, &mut self.state.infer);
        let source = entry.source;
        entry.state = Some(Box::new(std::mem::replace(&mut self.state, *parent)));
        scheduler.active = active;
        self.state.closures = Some(scheduler);
        self.state
            .work
            .push(Work::BodyInputs(Box::new(InputRefresh::outgoing(
                source, pairs,
            ))));
        // Importing interface constraints grants no normalization proof in the
        // receiving body. Register the new occurrences under this owner.
        self.defer_normalization(
            source,
            crate::types::lifetime_proof::ScopeId::ROOT,
            self.term(source)?,
        )?;
        Ok(())
    }
}

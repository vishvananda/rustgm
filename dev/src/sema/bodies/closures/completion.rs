//! Finalize nested bodies iteratively after caller constraints determine their inputs.
use super::{Checker, Error, InputRefresh, Scheduler, Work};
use crate::{
    sema::{
        bodies::{finalization::Finalization, nested::ResumeParent},
        closures::Body,
    },
    types::{Kind, infer::Solved},
};

impl Checker<'_> {
    pub(in crate::sema::bodies) fn finish_closure_child(
        &mut self,
        index: usize,
        resume: ResumeParent,
    ) -> Result<(), Error> {
        let body = self.state.body.node;
        let mut scheduler = self
            .state
            .closures
            .take()
            .ok_or_else(|| self.error(body, "missing closure completion scheduler"))?;
        let entry = &mut scheduler.entries[index];
        let metadata = entry
            .payload
            .closure_mut()
            .map_err(|e| self.error(entry.source, e))?;
        let mut child = entry
            .state
            .take()
            .ok_or_else(|| self.error(body, "missing collected closure body"))?;
        std::mem::swap(&mut entry.inputs.context, &mut child.infer);
        let pairs = entry
            .inputs
            .incoming_regions(
                &mut self.facts.types,
                &mut self.state.infer,
                &mut metadata.lifetimes.opening,
            )
            .map_err(|e| self.error(entry.source, e))?;
        std::mem::swap(&mut entry.inputs.context, &mut child.infer);
        child.body_binders = metadata
            .lifetimes
            .count()
            .map_err(|e| self.error(entry.source, e))?;
        let source = entry.source;
        let signature = metadata.signature;
        if let ResumeParent::Finalization(evidence) = resume {
            self.state.finalization = Some(Box::new(Finalization::Closures(evidence)));
        }
        scheduler.lending_children.remove(&metadata.identity);
        let parent = std::mem::replace(&mut self.state, *child);
        scheduler.stack.push((scheduler.active, Box::new(parent)));
        scheduler.active = Some(index);
        self.state.closures = Some(scheduler);
        self.normalize_closure_inputs(source, signature)?;
        self.state
            .work
            .push(Work::BodyInputs(Box::new(InputRefresh::incoming(
                source, pairs,
            ))));
        Ok(())
    }

    /// Process the actual child's collected body only when this parent's
    /// checked arguments have determined its full input and output shape.
    pub(in crate::sema::bodies) fn complete_lending_child_use(
        &mut self,
        node: super::NodeId,
        subject: super::TermId,
        child: usize,
    ) -> Result<(), Error> {
        use crate::types::infer::Error as Inference;
        let Some(entry) = self
            .state
            .closures
            .as_ref()
            .and_then(|s| s.entries.get(child))
        else {
            return Err(self.error(node, "lending call lost its collected child"));
        };
        if entry.state.is_none() {
            return Ok(());
        }
        match self.state.infer.resolved(&mut self.facts.types, subject) {
            Ok(_) => self.finish_closure_child(child, ResumeParent::Work),
            Err(Inference::Unresolved | Inference::Normalization) => Ok(()),
            Err(error) => Err(self.error(node, error)),
        }
    }

    pub(in crate::sema::bodies) fn export_closure_inputs(
        &mut self,
        scheduler: &mut Scheduler,
    ) -> Result<(), Error> {
        let Some(index) = scheduler.active else {
            return Ok(());
        };
        let body = self.state.body.node;
        let (_, parent) = scheduler
            .stack
            .last_mut()
            .ok_or_else(|| self.error(body, "missing closure inference parent"))?;
        let entry = &mut scheduler.entries[index];
        let metadata = entry
            .payload
            .closure_mut()
            .map_err(|e| self.error(entry.source, e))?;
        self.closure_result_boundary(&metadata.lifetimes)?;
        let mut children = Vec::new();
        let Some(super::Constructor::Function {
            parameters,
            unsafe_,
            convention,
            ..
        }) = self.head(body, metadata.signature)?
        else {
            return Err(self.error(body, "missing closure body signature"));
        };
        for index in 0..=parameters as usize {
            children.push(self.child(body, metadata.signature, index)?);
        }
        metadata.signature = self
            .state
            .infer
            .construct(
                super::Constructor::Function {
                    bound_regions: self.state.body_binders,
                    parameters,
                    unsafe_,
                    convention,
                },
                &children,
            )
            .map_err(|e| self.error(body, e))?;
        let inputs = &mut entry.inputs;
        // Defaults belong to completed body inference, after all caller constraints.
        self.state
            .infer
            .default_numbers()
            .map_err(|e| self.error(body, e))?;
        std::mem::swap(&mut inputs.context, &mut self.state.infer);
        let mut identity = metadata
            .lifetimes
            .closing(&self.state.call_types, false)
            .map_err(|e| self.error(body, e))?;
        let pairs = inputs
            .outgoing_regions(&mut self.facts.types, &mut parent.infer, &mut identity)
            .map_err(|e| self.error(body, e))?;
        parent
            .work
            .push(Work::BodyInputs(Box::new(InputRefresh::outgoing(
                entry.source,
                pairs,
            ))));
        std::mem::swap(&mut inputs.context, &mut self.state.infer);
        Ok(())
    }

    pub(in crate::sema::bodies) fn checking_async_closure(&self) -> bool {
        self.state.closures.as_deref().is_some_and(|scheduler| {
            let Some(entry) = scheduler
                .active
                .and_then(|active| scheduler.entries.get(active))
            else {
                return false;
            };
            entry.source == self.state.body.node
                && entry.payload.closure().is_ok_and(|metadata| {
                    metadata.root.file == self.state.body.file && metadata.deferred.is_some()
                })
        })
    }

    pub(in crate::sema::bodies) fn publish_closure_body(
        &mut self,
        solved: &Solved,
    ) -> Result<(), Error> {
        let Some(scheduler) = &self.state.closures else {
            return Ok(());
        };
        let Some(index) = scheduler.active else {
            return Ok(());
        };
        let entry = &scheduler.entries[index];
        let metadata = entry
            .payload
            .closure()
            .map_err(|e| self.error(entry.source, e))?;
        let source = entry.source;
        if self
            .facts
            .types
            .closure_declaration(metadata.identity)
            .is_none_or(|declaration| declaration.deferred() != metadata.deferred.is_some())
        {
            return Err(self.error(source, "closure changed its actual deferred source kind"));
        }
        let identity = metadata.identity;
        let deferred = metadata.deferred;
        let constant = metadata.constant;
        let root = metadata.root;
        let parameters = metadata.parameters;
        let inherited = metadata
            .lifetimes
            .inherited()
            .map_err(|e| self.error(source, e))?;
        let signature = solved.types[metadata.signature.0 as usize];
        let Some(Kind::Function {
            result: internal_result,
            ..
        }) = self.facts.types.kind(signature)
        else {
            return Err(self.error(source, "missing solved closure result"));
        };
        let signature = self.closure_contract_signature(source, signature, solved)?;
        let Some(Kind::Function { result, .. }) = self.facts.types.kind(signature) else {
            return Err(self.error(source, "missing completed closure signature"));
        };
        self.state.result = internal_result;
        let execution = self.publish_capture_environment(solved, signature)?;
        let body = Body {
            identity,
            source: self.key(source),
            constant,
            body: root,
            parameters,
            signature,
            internal_result: (internal_result != result).then_some(internal_result),
            owner: crate::resolve::model::OptionalDef::new(self.state.environment_owner)
                .map_err(|error| self.error(source, error))?,
            deferred: crate::resolve::model::OptionalDef::new(deferred)
                .map_err(|error| self.error(source, error))?,
            universals: self.state.body_binders,
            inherited,
            execution,
        };
        self.retain_closure_copy_context(body)?;
        let growth = self.facts.closures.publication_growth();
        self.pay_closure_qualification(source, growth.work.saturating_add(1), growth.bytes)?;
        body.check_const_source(self.report)
            .map_err(|e| self.error(source, e))?;
        let constructor = self.facts.declare_lending_result(self.report, body)?;
        let consuming = self
            .facts
            .declare_consuming_closure_future(self.report, body)?;
        self.facts
            .closures
            .insert(body)
            .map_err(|e| self.error(source, e))?;
        for constructor in [constructor, consuming].into_iter().flatten() {
            self.publish_function_shape(constructor)?;
        }
        Ok(())
    }

    pub(in crate::sema::bodies) fn pay_closure_qualification(
        &mut self,
        node: super::NodeId,
        work: usize,
        bytes: usize,
    ) -> Result<(), Error> {
        // A source client's own closures have no completed local source
        // retention ledger; they pay the inference work budget instead.
        if self.report.package.source_client().is_none()
            && (self.facts.source_bindings.is_some()
                || self
                    .facts
                    .must_use_contracts
                    .as_deref()
                    .is_some_and(|c| c.headers.is_some()))
        {
            self.facts
                .charge_caller_inputs(work, bytes)
                .map_err(|e| self.error(node, e))
        } else {
            // Source-free inference has a work budget, not a retained-byte
            // ledger. Its existing payer admits marginal slot bytes as work.
            self.state
                .infer
                .account_work(work.saturating_add(bytes))
                .map_err(|e| self.error(node, e))
        }
    }
}

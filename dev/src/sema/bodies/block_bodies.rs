//! An async block owns a deferred body and a separate enclosing expression.
use super::{Checker, Domain, Error, NodeId, Scratch, TermId, Work};
use crate::{
    resolve::model::DefId,
    sema::{
        bodies::{
            closures::universes::Interface,
            nested::{Entry, Payload},
        },
        model::Function,
    },
    syntax::ast::{BlockFlavor, Kind as Syntax, List},
    types::{
        GenericArgs, ItemId, Kind,
        callable::Convention,
        infer::{Solved, refinement::Refinement},
    },
};

pub(super) struct Metadata {
    pub owner: DefId,
    pub lifetimes: Interface,
    result: TermId,
}

impl Checker<'_> {
    pub(super) fn enter_deferred_block(
        &mut self,
        node: NodeId,
        expected: Option<TermId>,
    ) -> Result<bool, Error> {
        let Syntax::Block { flavor, .. } = self.kind(node) else {
            return Ok(false);
        };
        if self.key(node) == self.state.body {
            return Ok(false);
        }
        match flavor {
            BlockFlavor::Const => self.enter_inline(node, expected)?,
            BlockFlavor::Async | BlockFlavor::AsyncMove => {
                self.state.work.push(Work::Exit(node, expected));
                self.enter_async_block(node)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn checking_async_block(&self) -> bool {
        self.state.environment_owner.is_some_and(|owner| {
            self.report.resolution.async_blocks.get(&self.state.body) == Some(&owner)
        })
    }

    fn enter_async_block(&mut self, node: NodeId) -> Result<(), Error> {
        let source = self.key(node);
        let resolution = &self.report.resolution;
        let owner = *resolution
            .async_blocks
            .get(&source)
            .ok_or_else(|| self.error(node, "async block has no authored body identity"))?;
        if self.facts.typed_function_bodies.contains(&owner) {
            return self.complete_async_block_expression(node, owner);
        }
        let scope = resolution.definitions[owner.0 as usize].scope;
        let captures = self
            .facts
            .closures
            .lexical_bindings(resolution, scope)
            .map_err(|error| Self::async_block_error(self.report, source, error))?;
        if !captures.is_empty() {
            return Err(self.error(
                node,
                "async block captures require their checked future storage",
            ));
        }
        if self.state.body_binders != 0
            || self
                .state
                .environment_owner
                .is_some_and(|owner| self.facts.generics.has_parameters(owner))
        {
            return Err(self.error(
                node,
                "async blocks in generic bodies require their enclosing binder",
            ));
        }

        let (mut inputs, _) = Refinement::new(&self.facts.types, &mut self.state.infer, &[])
            .map_err(|e| self.error(node, e))?;
        let lifetimes = Interface::new(&[], Vec::new(), None).map_err(|e| self.error(node, e))?;
        let mut scratch = Scratch::default();
        scratch.resumable();
        let mut child = Checker::with_scratch(self.report, self.facts, scratch).state;
        child.body = source;
        child.module = self.state.module;
        child.safety = self.state.safety;
        child.environment_owner = Some(owner);
        child.completion = super::readiness::Completion::Ordinary;
        child.infer = std::mem::take(&mut inputs.context);
        let result = child
            .infer
            .variable(Domain::Any)
            .map_err(|e| self.error(node, e))?;
        child.result_term = Some(result);
        self.park_nested(
            child,
            Entry {
                source: node,
                inputs,
                state: None,
                payload: Payload::Async(Metadata {
                    owner,
                    lifetimes,
                    result,
                }),
            },
        )?;
        self.facts.body_regions.activate(source);
        self.start_body(node)
    }

    pub(super) fn infer_async_block_output(&mut self, solved: &Solved) -> Result<(), Error> {
        let source = self.state.body;
        let metadata = self
            .state
            .closures
            .as_ref()
            .and_then(|scheduler| {
                let entry = scheduler.entries.get(scheduler.active?)?;
                let Payload::Async(metadata) = &entry.payload else {
                    return None;
                };
                Some(metadata)
            })
            .ok_or_else(|| self.error(source.node, "async block lost its active nested owner"))?;
        let output = *solved
            .types
            .get(metadata.result.0 as usize)
            .ok_or_else(|| self.error(source.node, "async block lost its inferred output"))?;
        if self.facts.types.needs_region_context(output) != Some(false) {
            return Err(self.error(
                source.node,
                "async block output requires its enclosing lifetime binder",
            ));
        }
        self.state.result = output;
        Ok(())
    }

    pub(super) fn publish_async_block(&mut self, owner: DefId) -> Result<(), Error> {
        let source = self.state.body;
        let schemes = &self.facts.lifetimes.functions;
        let growth = crate::support::retained::Growth::map::<
            DefId,
            crate::sema::lifetimes::FunctionRegions,
        >(schemes.len(), schemes.capacity(), 1);
        crate::sema::header_attributes::reserve_source_contracts(
            self.facts,
            growth.work,
            growth.bytes,
        )?;
        let roles =
            crate::sema::compiler_items::resumable::signature_roles(self.report, self.facts)?;
        let future = self.facts.bind_authored_future(
            self.report,
            source,
            owner,
            GenericArgs::EMPTY,
            self.state.result,
            roles,
        )?;
        let error = |message| Self::async_block_error(self.report, source, message);
        let signature = self
            .facts
            .types
            .intern(Kind::Function {
                bound_regions: 0,
                parameters: crate::types::ListId(0),
                result: future,
                unsafe_: false,
                convention: Convention::RUST,
            })
            .map_err(error)?;
        let constructor = self
            .facts
            .types
            .intern(Kind::FunctionItem {
                item: ItemId(owner.0),
                signature,
                arguments: GenericArgs::EMPTY,
            })
            .map_err(error)?;
        let function = Function {
            definition: owner,
            node: source,
            signature,
            parameters: List { start: 0, end: 0 },
            body: Some(source),
        };
        self.facts.definitions[owner.0 as usize] = Some(constructor);
        self.facts
            .lifetimes
            .functions
            .insert(owner, crate::sema::lifetimes::FunctionRegions::empty());
        self.facts
            .function_indices
            .insert(owner, self.facts.functions.len());
        self.facts.functions.push(function);
        self.publish_function_shape(function)
    }

    pub(super) fn complete_async_block_expression(
        &mut self,
        node: NodeId,
        owner: DefId,
    ) -> Result<(), Error> {
        let header = self
            .facts
            .function_header(owner)
            .map_err(|e| self.error(node, e))?
            .ok_or_else(|| self.error(node, "async block constructor was not published"))?;
        let Some(Kind::Function { result, .. }) = self.facts.types.kind(header.signature) else {
            return Err(self.error(node, "async block constructor lost its future type"));
        };
        let term = self.known(node, result)?;
        self.save(node, term);
        Ok(())
    }

    pub(super) fn retain_async_block_root(&mut self) -> Result<(), Error> {
        if !self.checking_async_block() {
            return Ok(());
        }
        let source = self.state.body;
        let root = crate::sema::inline_constants::RootFacts {
            node: *self
                .facts
                .node(source)
                .ok_or_else(|| self.error(source.node, "missing solved async block root"))?,
            reference: self.facts.reference_adjustments.get(&source).copied(),
            pointer: self.facts.pointer_adjustments.get(&source).copied(),
            unsizing: self.facts.unsizing_adjustments.get(&source).copied(),
        };
        self.facts.async_block_roots.insert(source, root);
        Ok(())
    }

    fn async_block_error(
        report: &crate::resolve::expansion::Report,
        source: crate::resolve::unit::NodeKey,
        message: &'static str,
    ) -> Error {
        super::super::model::Declarations::error(report, source, message)
    }
}

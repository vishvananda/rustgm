//! An async block owns a deferred body and a separate enclosing expression.
use super::{Checker, Constructor, Domain, Error, NodeId, Scratch, State, TermId, TypeId, Work};
use crate::{
    resolve::model::DefId,
    sema::{
        bodies::{
            closures::universes::Interface,
            nested::{Entry, Payload},
        },
        model::Function,
        nested_outputs::{AsyncBlock, BlockInput},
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
    captures: Box<[BlockInput]>,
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
            BlockFlavor::Gen | BlockFlavor::GenMove => {
                self.state.work.push(Work::Exit(node, expected));
                self.enter_generator_block(node)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(super) fn checking_async_block(&self) -> bool {
        self.state.environment_owner.is_some_and(|owner| {
            self.report
                .resolution
                .async_block(self.state.module, self.state.body.node)
                == Some(owner)
        })
    }

    fn enter_async_block(&mut self, node: NodeId) -> Result<(), Error> {
        let source = self.key(node);
        let resolution = &self.report.resolution;
        let owner = resolution
            .async_block(self.state.module, source.node)
            .ok_or_else(|| self.error(node, "async block has no authored body identity"))?;
        if self.facts.typed_function_bodies.contains(&owner) {
            return self.complete_async_block_expression(node, owner);
        }
        let scope = resolution.definitions[owner.0 as usize].scope;
        let captures = self.resumable_capture_inputs(node, scope)?;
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

        let (mut child, inputs, lifetimes) = self.open_resumable_block(node, owner)?;
        let result = child
            .infer
            .variable(Domain::Any)
            .map_err(|e| self.error(node, e))?;
        child.result_term = Some(result);
        self.seed_block_inputs(node, &mut child, &captures)?;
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
                    captures,
                }),
            },
        )?;
        self.facts.body_regions.activate(source);
        self.start_body(node)
    }

    pub(super) fn open_resumable_block(
        &mut self,
        node: NodeId,
        owner: DefId,
    ) -> Result<(State, Refinement, Interface), Error> {
        let (mut inputs, _) = Refinement::new(&self.facts.types, &mut self.state.infer, &[])
            .map_err(|e| self.error(node, e))?;
        let lifetimes = Interface::new(&[], Vec::new(), None).map_err(|e| self.error(node, e))?;
        let mut scratch = Scratch::default();
        scratch.resumable();
        let mut child = Checker::with_scratch(self.report, self.facts, scratch).state;
        child.body = self.key(node);
        child.module = self.state.module;
        child.safety = self.state.safety;
        child.environment_owner = Some(owner);
        child.completion = super::readiness::Completion::Ordinary;
        child.infer = std::mem::take(&mut inputs.context);
        Ok((child, inputs, lifetimes))
    }

    pub(super) fn seed_block_inputs(
        &self,
        node: NodeId,
        child: &mut State,
        captures: &[BlockInput],
    ) -> Result<(), Error> {
        for input in captures {
            let term = child
                .infer
                .known(&self.facts.types, input.ty)
                .map_err(|e| self.error(node, e))?;
            child.locals[input.binding.0 as usize] = Some(term);
        }
        Ok(())
    }

    pub(super) fn resumable_capture_inputs(
        &mut self,
        node: NodeId,
        scope: crate::resolve::model::ScopeId,
    ) -> Result<Box<[BlockInput]>, Error> {
        let source = self.key(node);
        let syntax = self.kind(node);
        let bindings = self
            .facts
            .closures
            .lexical_bindings(&self.report.resolution, scope)
            .map_err(|e| Self::async_block_error(self.report, source, e))?;
        if bindings.is_empty() {
            return Ok(Box::default());
        }
        let (body, allows_aggregate) = match syntax {
            Syntax::Block {
                flavor: BlockFlavor::AsyncMove,
                ..
            } => ("async", false),
            Syntax::Block {
                flavor: BlockFlavor::GenMove,
                ..
            } => ("gen", true),
            Syntax::Closure { moving: true, .. } => ("coroutine", true),
            Syntax::Block {
                flavor: BlockFlavor::Async,
                ..
            } => {
                return Err(self.error(
                    node,
                    "borrowed async block captures require their checked future storage",
                ));
            }
            Syntax::Closure { .. } => {
                return Err(self.error(
                    node,
                    "coroutine closure captures require their checked storage",
                ));
            }
            _ => {
                return Err(self.error(
                    node,
                    "generator block captures require their checked storage",
                ));
            }
        };
        let bindings = bindings.to_vec();
        crate::sema::header_attributes::reserve_source_contracts(
            self.facts,
            bindings.len(),
            bindings
                .len()
                .saturating_mul(size_of::<DefId>() + size_of::<BlockInput>()),
        )?;
        bindings
            .into_iter()
            .map(|binding| {
                let term = self.state.locals[binding.0 as usize].ok_or_else(|| {
                    self.error(
                        node,
                        format!("{body} capture is outside its enclosing body"),
                    )
                })?;
                let ty = match self.head(node, term)? {
                    Some(Constructor::Primitive(ty)) => TypeId::primitive(ty),
                    _ if allows_aggregate => self
                        .state
                        .infer
                        .resolved(&mut self.facts.types, term)
                        .map_err(|e| self.error(node, e))?,
                    _ => {
                        return Err(self.error(
                            node,
                            format!("{body} move capture requires its closed scalar type"),
                        ));
                    }
                };
                if self.facts.types.is_sized(ty) != Some(true) {
                    return Err(
                        self.error(node, format!("{body} move capture must have sized storage"))
                    );
                }
                if self.facts.types.contains_regions(ty) != Some(false) {
                    return Err(self.error(
                        node,
                        format!("{body} capture requires its lifetime interface"),
                    ));
                }
                let origin = self.report.resolution.definitions[binding.0 as usize]
                    .node
                    .ok_or_else(|| {
                        self.error(node, format!("{body} capture has no actual binding"))
                    })?;
                let syntax = self
                    .report
                    .package
                    .unit(origin.file)
                    .configured
                    .ast
                    .node(origin.node)
                    .kind;
                let Syntax::Binding { mutable, .. } = syntax else {
                    return Err(self.error(
                        node,
                        format!("{body} capture has a different binding owner"),
                    ));
                };
                Ok(BlockInput {
                    binding,
                    ty,
                    mutable,
                })
            })
            .collect()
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
        let parameters = self
            .facts
            .async_block(source)
            .ok_or_else(|| error("async constructor lost its checked body inputs"))?
            .inputs
            .iter()
            .map(|input| input.ty)
            .collect::<Vec<_>>();
        let parameters = self.facts.types.intern_list(&parameters).map_err(error)?;
        let signature = self
            .facts
            .types
            .intern(Kind::Function {
                bound_regions: 0,
                parameters,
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
        let root = self.resumable_root(source)?;
        let (owner, inputs) = self
            .state
            .closures
            .as_mut()
            .and_then(|scheduler| {
                let entry = scheduler.entries.get_mut(scheduler.active?)?;
                let Payload::Async(metadata) = &mut entry.payload else {
                    return None;
                };
                Some((metadata.owner, std::mem::take(&mut metadata.captures)))
            })
            .ok_or_else(|| {
                self.error(source.node, "async block lost its inferred capture inputs")
            })?;
        self.facts
            .nested_outputs
            .get_or_insert_with(Box::default)
            .retain_async_block(
                source,
                AsyncBlock {
                    owner,
                    root,
                    inputs,
                },
            )
            .map_err(|e| self.error(source.node, e))
    }

    pub(super) fn resumable_root(
        &self,
        source: crate::resolve::unit::NodeKey,
    ) -> Result<crate::sema::inline_constants::RootFacts, Error> {
        let node = self
            .facts
            .node(source)
            .copied()
            .ok_or_else(|| self.error(source.node, "missing solved resumable body root"))?;
        Ok(crate::sema::inline_constants::RootFacts {
            node,
            reference: self.facts.reference_adjustments.get(&source).copied(),
            pointer: self.facts.pointer_adjustments.get(&source).copied(),
            unsizing: self.facts.unsizing_adjustments.get(&source).copied(),
        })
    }

    fn async_block_error(
        report: &crate::resolve::expansion::Report,
        source: crate::resolve::unit::NodeKey,
        message: &'static str,
    ) -> Error {
        super::super::model::Declarations::error(report, source, message)
    }
}

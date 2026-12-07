//! An async block owns a deferred body and a separate enclosing expression.
use super::resumable_captures::CaptureState;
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
        arguments::Argument,
        callable::Convention,
        infer::{Solved, refinement::Refinement},
    },
};

pub(super) struct Metadata {
    pub owner: DefId,
    pub lifetimes: Interface,
    result: TermId,
    pub(super) captures: CaptureState,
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
        let select_captures = captures
            .iter()
            .any(|input| !matches!(self.facts.types.kind(input.ty), Some(Kind::Primitive(_))));
        if self.state.body_binders != 0 {
            return Err(self.error(
                node,
                "async blocks in lifetime-generic bodies require their enclosing binder",
            ));
        }

        let (mut child, inputs, lifetimes) = self.open_resumable_block(node, owner)?;
        self.inherit_resumable_scope(node, owner, &mut child)?;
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
                    captures: CaptureState::new(captures),
                }),
            },
        )?;
        self.facts.body_regions.activate(source);
        if let Some(environment) = self.state.method_environment.clone()
            && self.facts.source_bindings.is_some()
        {
            self.prepare_source_copy_context(node, Some(environment))?;
        }
        if select_captures {
            self.state.work.push(Work::CollectResumableCaptures);
        }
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

    pub(super) fn inherit_resumable_scope(
        &mut self,
        node: NodeId,
        owner: DefId,
        child: &mut State,
    ) -> Result<(), Error> {
        let Some(parent) = self
            .state
            .environment_owner
            .filter(|parent| self.facts.generics.has_parameters(*parent))
        else {
            return Ok(());
        };
        let parents = &self.facts.generics.parents;
        let growth = crate::support::retained::Growth::map::<DefId, DefId>(
            parents.len(),
            parents.capacity(),
            1,
        );
        crate::sema::header_attributes::reserve_source_contracts(
            self.facts,
            growth.work,
            growth.bytes,
        )?;
        self.facts.generics.parents.insert(owner, parent);
        let environment = self.state.method_environment.clone().ok_or_else(|| {
            self.error(node, "generic resumable body lost its enclosing premises")
        })?;
        self.retain_body_environment(node, owner, environment.clone())?;
        child.method_environment = Some(environment);
        child
            .trait_environment
            .clone_from(&self.state.trait_environment);
        child.prepare_parameter_queries();
        Ok(())
    }

    pub(super) fn resumable_parameters(
        &mut self,
        node: NodeId,
        owner: DefId,
    ) -> Result<(GenericArgs, Vec<crate::types::parameters::ParameterId>), Error> {
        let (owners, formals) = self
            .facts
            .generics
            .callable_parameters(&self.facts.types, owner)
            .map_err(|e| self.error(node, e))?;
        let arguments = owners
            .iter()
            .flat_map(|item| {
                self.facts
                    .generics
                    .parameters
                    .get(&DefId(item.0))
                    .into_iter()
                    .flatten()
            })
            .map(|parameter| parameter.argument)
            .filter(|argument| !matches!(argument, Argument::Lifetime(_)))
            .collect::<Vec<_>>();
        let arguments = self
            .facts
            .types
            .intern_arguments(&arguments)
            .map_err(|e| self.error(node, e))?;
        Ok((arguments, formals))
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
        let body = match syntax {
            Syntax::Block {
                flavor: BlockFlavor::AsyncMove,
                ..
            } => Ok("async"),
            Syntax::Block {
                flavor: BlockFlavor::GenMove,
                ..
            } => Ok("gen"),
            Syntax::Closure { moving: true, .. } => Ok("coroutine"),
            Syntax::Block {
                flavor: BlockFlavor::Async,
                ..
            } => Err("borrowed async block captures require their checked future storage"),
            Syntax::Closure { .. } => {
                Err("coroutine closure captures require their checked storage")
            }
            _ => Err("generator block captures require their checked storage"),
        }
        .map_err(|message| Self::async_block_error(self.report, source, message))?;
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
                    _ => self
                        .state
                        .infer
                        .resolved(&mut self.facts.types, term)
                        .map_err(|e| self.error(node, e))?,
                };
                if !self.body_is_sized(node, ty)? {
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
        self.seal_resumable_captures(source.node, solved)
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
        let report = self.report;
        let error = |message| Self::async_block_error(report, source, message);
        let (arguments, formals) = self.resumable_parameters(source.node, owner)?;
        let future = self.facts.bind_authored_future(
            self.report,
            source,
            owner,
            arguments,
            self.state.result,
            roles,
        )?;
        let parameters = self
            .facts
            .async_block(source)
            .ok_or_else(|| error("async constructor lost its checked body inputs"))?
            .capture_types()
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
                arguments,
            })
            .map_err(error)?;
        if !formals.is_empty() {
            self.facts
                .lifetimes
                .callables
                .insert_scoped(&self.facts.types, &owners, signature, 0, &[], &formals)
                .map_err(error)?;
        }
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
        let (owner, (inputs, environment)) = self
            .state
            .closures
            .as_mut()
            .and_then(|scheduler| {
                let entry = scheduler.entries.get_mut(scheduler.active?)?;
                let Payload::Async(metadata) = &mut entry.payload else {
                    return None;
                };
                Some((metadata.owner, metadata.captures.finish()))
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
                    environment,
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

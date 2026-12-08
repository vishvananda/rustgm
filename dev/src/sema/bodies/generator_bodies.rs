//! A generator body checks its own completion and one common item type.
use super::{
    Checker, Domain, Error, NodeId, TermId, TypeId, Work,
    closures::universes::Interface,
    nested::{Entry, Payload},
    resumable_captures::CaptureState,
};
use crate::{
    resolve::{bindings::FeatureName, model::DefId},
    sema::{
        compiler_items::{for_roles, resumable},
        header_attributes,
        nested_outputs::{CoroutineSource, GeneratorBlock, GeneratorProtocol, ResumableBody},
        opaque::GeneratedResult,
    },
    syntax::{
        ast::{Kind as Syntax, List},
        token_tree::Span,
    },
    types::{GenericArgs, Kind, arguments::Argument, callable::Convention, infer::Solved},
};

pub(super) struct Metadata {
    pub lifetimes: Interface,
    owner: DefId,
    yielded: Option<TermId>,
    item: Option<TypeId>,
    iterator: Option<for_roles::GeneratorOutput>,
    pub(super) captures: CaptureState,
    coroutine: Option<Coroutine>,
}

struct Coroutine {
    source_body: NodeId,
    parameters: List,
    resume: TermId,
    types: Option<(TypeId, TypeId)>,
}

impl Metadata {
    pub(super) fn capture_root(&self, node: NodeId) -> NodeId {
        self.coroutine
            .as_ref()
            .map_or(node, |body| body.source_body)
    }
}

impl Checker<'_> {
    pub(super) fn enter_generator_block(
        &mut self,
        node: NodeId,
        expected: Option<TermId>,
    ) -> Result<(), Error> {
        let owner = self.require_generator_owner(node)?;
        let source = self.key(node);
        let scope = self.report.resolution.definitions[owner.0 as usize].scope;
        let captures = self.resumable_capture_inputs(node, scope)?;
        let select_captures = !captures.is_empty();
        if self.state.body_binders != 0 {
            return Err(self.error(
                node,
                "generator blocks require their enclosing lifetime binder",
            ));
        }
        let context = self.expected_generator_item(node, expected)?;
        header_attributes::reserve_source_contracts(self.facts, 1, size_of::<Metadata>())?;
        let (mut child, inputs, lifetimes) = self.open_resumable_block(node, owner)?;
        self.inherit_resumable_scope(node, owner, &mut child)?;
        child.result_term = Some(
            child
                .infer
                .known(&self.facts.types, TypeId::UNIT)
                .map_err(|e| self.error(node, e))?,
        );
        let yielded = context
            .map(|(_, item)| child.infer.known(&self.facts.types, item))
            .transpose()
            .map_err(|e| self.error(node, e))?;
        self.seed_block_inputs(node, &mut child, &captures)?;
        self.park_nested(
            child,
            Entry {
                source: node,
                inputs,
                state: None,
                payload: Payload::Generator(Box::new(Metadata {
                    owner,
                    lifetimes,
                    yielded,
                    item: None,
                    iterator: context.map(|(iterator, _)| iterator),
                    captures: CaptureState::new(captures),
                    coroutine: None,
                })),
            },
        )?;
        self.facts.body_regions.activate(source);
        self.prepare_generator_copy_context(node)?;
        if select_captures {
            self.state.work.push(Work::CollectResumableCaptures);
        }
        self.start_body(node)
    }

    pub(super) fn enter_coroutine(
        &mut self,
        node: NodeId,
        expected: Option<TermId>,
    ) -> Result<(), Error> {
        let Syntax::Closure {
            parameters,
            result,
            body,
            asynchronous: false,
            ..
        } = self.kind(node)
        else {
            return Err(self.error(node, "coroutine requires its authored closure"));
        };
        let source = self.key(node);
        let owner = self
            .report
            .resolution
            .generator_block(self.state.module, node)
            .ok_or_else(|| self.error(node, "coroutine closure has no authored body identity"))?;
        let scope = self.report.resolution.definitions[owner.0 as usize].scope;
        let captures = self.resumable_capture_inputs(node, scope)?;
        let select_captures = !captures.is_empty();
        if self.state.body_binders != 0 {
            return Err(self.error(
                node,
                "coroutine closure requires its enclosing lifetime binder",
            ));
        }
        header_attributes::reserve_source_contracts(self.facts, 1, size_of::<Metadata>())?;
        let (mut child, inputs, lifetimes) = self.open_resumable_block(node, owner)?;
        self.inherit_resumable_scope(node, owner, &mut child)?;
        child.in_function = true;
        let resume = child
            .infer
            .variable(Domain::Any)
            .map_err(|e| self.error(node, e))?;
        child.result_term = Some(
            child
                .infer
                .variable(Domain::Any)
                .map_err(|e| self.error(node, e))?,
        );
        self.seed_block_inputs(node, &mut child, &captures)?;
        self.state.work.push(Work::Exit(node, expected));
        self.park_nested(
            child,
            Entry {
                source: node,
                inputs,
                state: None,
                payload: Payload::Generator(Box::new(Metadata {
                    owner,
                    lifetimes,
                    yielded: None,
                    item: None,
                    iterator: None,
                    captures: CaptureState::new(captures),
                    coroutine: Some(Coroutine {
                        source_body: body,
                        parameters,
                        resume,
                        types: None,
                    }),
                })),
            },
        )?;
        self.facts.body_regions.activate(source);
        self.prepare_generator_copy_context(node)?;
        self.coroutine_parameters(node, parameters, resume, result)?;
        if select_captures {
            self.state.work.push(Work::CollectResumableCaptures);
        }
        self.start_body(body)
    }

    fn prepare_generator_copy_context(&mut self, node: NodeId) -> Result<(), Error> {
        if let Some(environment) = self.state.method_environment.clone()
            && self.facts.source_bindings.is_some()
        {
            self.prepare_source_copy_context(node, Some(environment))?;
        }
        Ok(())
    }

    fn coroutine_parameters(
        &mut self,
        node: NodeId,
        parameters: List,
        resume: TermId,
        result: Option<NodeId>,
    ) -> Result<(), Error> {
        let parameter = match self
            .report
            .package
            .unit(self.state.file)
            .configured
            .ast
            .list(parameters)
        {
            [] => None,
            &[parameter] => Some(parameter),
            _ => return Err(self.error(node, "coroutine accepts at most one resume parameter")),
        };
        if let Some(mut parameter) = parameter {
            while let Syntax::Attributed { value, .. } = self.kind(parameter) {
                parameter = value;
            }
            let Syntax::Parameter { pattern, ty, .. } = self.kind(parameter) else {
                return Err(self.error(parameter, "missing coroutine parameter"));
            };
            if let Some(ty) = ty {
                let annotation = self.annotation(ty)?;
                self.equate(parameter, resume, annotation)?;
            }
            self.binding(pattern, resume, None)?;
            self.save(parameter, resume);
        } else {
            let unit = self.known(node, TypeId::UNIT)?;
            self.equate(node, resume, unit)?;
        }
        if let Some(result) = result {
            let annotation = self.annotation(result)?;
            let output = self.result_term(node)?;
            self.equate(result, output, annotation)?;
        }
        Ok(())
    }

    fn require_generator_owner(&self, node: NodeId) -> Result<DefId, Error> {
        let key = self.key(node);
        let unit = self.report.package.unit(key.file);
        let start = unit.configured.ast.node(node).span.start;
        let keyword = Span {
            start,
            end: start + 3,
        };
        let feature = FeatureName::new("gen_blocks").map_err(|e| self.error(node, e))?;
        if !self
            .report
            .package
            .requested_gen_blocks()
            .map_err(|e| self.error(node, e))?
            && !self
                .report
                .macro_allowances()
                .allows_at(key.file, keyword, &feature)?
        {
            return Err(self.error(node, "generator blocks require gen_blocks"));
        }
        self.report
            .resolution
            .generator_block(self.state.module, node)
            .ok_or_else(|| self.error(node, "generator block has no authored body identity"))
    }

    fn current_generator(&self) -> Option<&Metadata> {
        let scheduler = self.state.closures.as_ref()?;
        let entry = scheduler.entries.get(scheduler.active?)?;
        let Payload::Generator(metadata) = &entry.payload else {
            return None;
        };
        (self.state.environment_owner == Some(metadata.owner)
            && self.key(entry.source) == self.state.body)
            .then_some(metadata.as_ref())
    }

    fn current_generator_mut(&mut self) -> Option<&mut Metadata> {
        let scheduler = self.state.closures.as_mut()?;
        let entry = scheduler.entries.get_mut(scheduler.active?)?;
        let Payload::Generator(metadata) = &mut entry.payload else {
            return None;
        };
        (self.state.environment_owner == Some(metadata.owner)
            && entry.source == self.state.body.node
            && self.state.file == self.state.body.file)
            .then_some(metadata.as_mut())
    }

    pub(super) fn enter_yield(&mut self, node: NodeId, value: Option<NodeId>) -> Result<(), Error> {
        let metadata = self
            .current_generator()
            .ok_or_else(|| self.error(node, "yield requires an actual generated body"))?;
        let term = match metadata.yielded {
            Some(term) => term,
            None => self.begin_generator_item(node)?,
        };
        self.state
            .work
            .extend(value.map(|value| Work::Enter(value, Some(term))));
        Ok(())
    }

    fn begin_generator_item(&mut self, node: NodeId) -> Result<TermId, Error> {
        let term = self
            .state
            .infer
            .variable(Domain::Any)
            .map_err(|e| self.error(node, e))?;
        let Some(metadata) = self.current_generator_mut() else {
            return Err(self.error(node, "yield lost its inference owner"));
        };
        metadata.yielded = Some(term);
        Ok(term)
    }

    pub(super) fn yield_result(
        &mut self,
        node: NodeId,
        value: Option<NodeId>,
    ) -> Result<TermId, Error> {
        let metadata = self
            .current_generator()
            .ok_or_else(|| self.error(node, "yield lost its actual body"))?;
        let item = metadata
            .yielded
            .ok_or_else(|| self.error(node, "yield lost its actual item type"))?;
        let resume = metadata
            .coroutine
            .as_ref()
            .map(|coroutine| coroutine.resume);
        let unit = self.known(node, TypeId::UNIT)?;
        if let Some(value) = value {
            self.coerce(value, item)?;
        } else {
            self.equate(node, unit, item)?;
        }
        Ok(resume.unwrap_or(unit))
    }

    pub(super) fn check_generator_output(&mut self, solved: &Solved) -> Result<(), Error> {
        let node = self.state.body.node;
        let metadata = self
            .current_generator()
            .ok_or_else(|| self.error(node, "generator block lost its actual inference owner"))?;
        let solve = |term: TermId| {
            solved
                .types
                .get(term.0 as usize)
                .copied()
                .ok_or_else(|| self.error(node, "generator lost a solved interface type"))
        };
        let item = metadata.yielded.map(solve).transpose()?;
        let coroutine = metadata
            .coroutine
            .as_ref()
            .map(|coroutine| {
                let returned = self
                    .state
                    .result_term
                    .ok_or_else(|| self.error(node, "coroutine lost its return term"))?;
                Ok::<_, Error>((solve(coroutine.resume)?, solve(returned)?))
            })
            .transpose()?;
        for ty in item.into_iter().chain(
            coroutine
                .into_iter()
                .flat_map(|(resume, returned)| [resume, returned]),
        ) {
            if !self.body_is_sized(node, ty)? {
                return Err(self.error(node, "generated body requires sized interface types"));
            }
        }
        self.seal_resumable_captures(node, solved)?;
        let Some(metadata) = self.current_generator_mut() else {
            return Err(self.error(node, "generator block lost its item type owner"));
        };
        metadata.item = item;
        if let Some(metadata) = metadata.coroutine.as_mut() {
            metadata.types = coroutine;
        }
        Ok(())
    }

    fn publish_generator_result(
        &mut self,
        (source, owner): (crate::resolve::unit::NodeKey, DefId),
        item: TypeId,
        metadata: &Metadata,
    ) -> Result<(TypeId, GeneratorProtocol), Error> {
        let (owners, _) = self
            .facts
            .generics
            .callable_parameters(&self.facts.types, owner)
            .map_err(|e| self.error(source.node, e))?;
        let captures = self.resumable_arguments(source.node, &owners)?;
        if let Some(coroutine) = metadata.coroutine.as_ref() {
            let (resume, returned) = coroutine.types.ok_or_else(|| {
                self.error(
                    source.node,
                    "coroutine lost its solved input or return type",
                )
            })?;
            let output = resumable::coroutine_output(self.report, self.facts, source.into())?;
            let arguments = self
                .facts
                .types
                .intern_arguments(&[Argument::Type(resume)])
                .map_err(|e| self.error(source.node, e))?;
            let result = self.facts.bind_generated_result(
                self.report,
                source,
                owner,
                captures,
                GeneratedResult {
                    trait_: output.trait_,
                    arguments,
                    associated: &[
                        (output.yield_member, item),
                        (output.return_member, returned),
                    ],
                    marker: None,
                },
            )?;
            return Ok((
                result,
                GeneratorProtocol::Coroutine {
                    output,
                    resume,
                    returned,
                },
            ));
        }
        let output = metadata.iterator.map_or_else(
            || for_roles::generator_output(self.report, self.facts, source.into()),
            Ok,
        )?;
        let result = self.facts.bind_generated_result(
            self.report,
            source,
            owner,
            captures,
            GeneratedResult {
                trait_: output.iterator,
                arguments: GenericArgs::EMPTY,
                associated: &[(output.item, item)],
                marker: Some(output.fused),
            },
        )?;
        Ok((result, GeneratorProtocol::Iterator(output)))
    }

    pub(super) fn publish_generator_block(
        &mut self,
        source: NodeId,
        metadata: &mut Metadata,
    ) -> Result<TypeId, Error> {
        if self.state.environment_owner != Some(metadata.owner)
            || self.key(source) != self.state.body
        {
            return Err(self.error(source, "generator block changed its authored body"));
        }
        let output = metadata.item.ok_or_else(|| {
            self.error(
                source,
                "generator without a yield requires its empty item type",
            )
        })?;
        let key = self.key(source);
        let (result, protocol) =
            self.publish_generator_result((key, metadata.owner), output, metadata)?;
        let coroutine = metadata
            .coroutine
            .as_ref()
            .map(|coroutine| CoroutineSource {
                body: coroutine.source_body,
                parameters: coroutine.parameters,
            });
        let body = coroutine.map_or(source, |coroutine| coroutine.body);
        let returned = match protocol {
            GeneratorProtocol::Iterator(_) => TypeId::UNIT,
            GeneratorProtocol::Coroutine { returned, .. } => returned,
        };
        let root = self.resumable_root(self.key(body))?;
        if self.facts.types.existing_arena_identity().is_none() {
            header_attributes::reserve_source_contracts(
                self.facts,
                1,
                crate::types::arena::Identity::allocation_bytes(),
            )?;
            self.facts.types.arena_identity();
        }
        let (captures, environment) = metadata.captures.finish();
        let mut inputs = environment.as_ref().map_or_else(
            || captures.iter().map(|input| input.ty).collect(),
            |environment| environment.field_types.clone(),
        );
        let initial_parameter =
            coroutine.is_some_and(|source| source.parameters.start != source.parameters.end);
        if initial_parameter && let GeneratorProtocol::Coroutine { resume, .. } = protocol {
            inputs.push(resume);
        }
        let parameters = self
            .facts
            .types
            .intern_list(&inputs)
            .map_err(|e| self.error(source, e))?;
        let signature = self
            .facts
            .types
            .intern(Kind::Function {
                parameters,
                result: returned,
                bound_regions: 0,
                unsafe_: false,
                convention: Convention::RUST,
            })
            .map_err(|e| self.error(source, e))?;
        self.facts
            .nested_outputs
            .get_or_insert_with(Box::default)
            .retain_generator_block(
                key,
                GeneratorBlock {
                    body: ResumableBody {
                        owner: metadata.owner,
                        origin: key.into(),
                        result,
                        item: output,
                        signature,
                        protocol,
                        initial_parameter,
                    },
                    root,
                    coroutine,
                    inputs: captures,
                    environment,
                },
            )
            .map_err(|e| self.error(source, e))?;
        Ok(result)
    }
}

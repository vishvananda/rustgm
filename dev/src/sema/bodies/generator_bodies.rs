//! A generator body checks its own completion and one common item type.
use super::{
    Checker, Domain, Error, NodeId, TermId, TypeId, Work,
    closures::universes::Interface,
    nested::{Entry, Payload},
};
use crate::{
    resolve::{bindings::FeatureName, model::DefId},
    sema::{
        compiler_items::for_roles,
        header_attributes,
        nested_outputs::{BlockInput, GeneratorBlock},
        opaque::GeneratedResult,
    },
    syntax::token_tree::Span,
    types::{GenericArgs, Kind, callable::Convention, infer::Solved},
};

pub(super) struct Metadata {
    pub lifetimes: Interface,
    owner: DefId,
    yielded: Option<TermId>,
    item: Option<TypeId>,
    captures: Box<[BlockInput]>,
}

impl Checker<'_> {
    pub(super) fn enter_generator_block(&mut self, node: NodeId) -> Result<(), Error> {
        let owner = self.require_generator_owner(node)?;
        let source = self.key(node);
        let scope = self.report.resolution.definitions[owner.0 as usize].scope;
        let captures = self.scalar_block_inputs(node, scope)?;
        if self.state.body_binders != 0
            || self
                .state
                .environment_owner
                .is_some_and(|owner| self.facts.generics.has_parameters(owner))
        {
            return Err(self.error(node, "generator blocks require their enclosing binder"));
        }
        header_attributes::reserve_source_contracts(self.facts, 1, size_of::<Metadata>())?;
        let (mut child, inputs, lifetimes) = self.open_resumable_block(node, owner)?;
        child.result_term = Some(
            child
                .infer
                .known(&self.facts.types, TypeId::UNIT)
                .map_err(|e| self.error(node, e))?,
        );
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
                    yielded: None,
                    item: None,
                    captures,
                })),
            },
        )?;
        self.facts.body_regions.activate(source);
        self.start_body(node)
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
        let item = self
            .current_generator()
            .and_then(|metadata| metadata.yielded)
            .ok_or_else(|| self.error(node, "yield lost its actual item type"))?;
        let resume = self.known(node, TypeId::UNIT)?;
        if let Some(value) = value {
            self.coerce(value, item)?;
        } else {
            self.equate(node, resume, item)?;
        }
        Ok(resume)
    }

    pub(super) fn check_generator_output(&mut self, solved: &Solved) -> Result<(), Error> {
        let node = self.state.body.node;
        let metadata = self
            .current_generator()
            .ok_or_else(|| self.error(node, "generator block lost its actual inference owner"))?;
        if let Some(term) = metadata.yielded {
            let ty = *solved
                .types
                .get(term.0 as usize)
                .ok_or_else(|| self.error(node, "generator block lost its solved item type"))?;
            if self.facts.types.is_sized(ty) != Some(true) {
                return Err(self.error(node, "generator block items require sized types"));
            }
            let Some(metadata) = self.current_generator_mut() else {
                return Err(self.error(node, "generator block lost its item type owner"));
            };
            metadata.item = Some(ty);
        }
        Ok(())
    }

    pub(super) fn publish_generator_block(
        &mut self,
        source: NodeId,
        metadata: &Metadata,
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
        let protocol = for_roles::generator_output(self.report, self.facts, key)?;
        let result = self.facts.bind_generated_result(
            self.report,
            key,
            metadata.owner,
            GenericArgs::EMPTY,
            GeneratedResult {
                trait_: protocol.iterator,
                member: protocol.item,
                output,
                marker: Some(protocol.fused),
            },
        )?;
        let root = self.resumable_root(key)?;
        if self.facts.types.existing_arena_identity().is_none() {
            header_attributes::reserve_source_contracts(
                self.facts,
                1,
                crate::types::arena::Identity::allocation_bytes(),
            )?;
            self.facts.types.arena_identity();
        }
        let capture_types = metadata
            .captures
            .iter()
            .map(|input| input.ty)
            .collect::<Vec<_>>();
        let parameters = self
            .facts
            .types
            .intern_list(&capture_types)
            .map_err(|e| self.error(source, e))?;
        let signature = self
            .facts
            .types
            .intern(Kind::Function {
                parameters,
                result: TypeId::UNIT,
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
                    owner: metadata.owner,
                    result,
                    item: output,
                    signature,
                    root,
                    iteration: protocol,
                    inputs: metadata.captures.clone(),
                },
            )
            .map_err(|e| self.error(source, e))?;
        Ok(result)
    }
}

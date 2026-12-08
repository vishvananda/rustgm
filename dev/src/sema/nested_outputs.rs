//! Output ports are semantic identities, not lifetime proof or execution authority.
mod resumption_contracts;
use crate::support::hash::{HashMap, HashSet};
use crate::{
    resolve::{body_origin::BodyOrigin, model::DefId, unit::NodeKey},
    support::retained::Growth,
    types::{RegionId, TypeId},
};
pub(in crate::sema) use resumption_contracts::ImportedHeader;
use std::sync::Arc;

#[derive(Default)]
pub struct Registry {
    links: HashMap<NodeKey, Arc<Link>>,
    async_blocks: Option<Box<HashMap<NodeKey, AsyncBlock>>>,
    generators: Option<Box<HashMap<NodeKey, GeneratorBlock>>>,
    imported_resumables: Option<Box<resumption_contracts::Imported>>,
    coroutine_closures: Option<Box<HashSet<NodeKey>>>,
    pub ports: usize,
    pub bridges: usize,
    pub retained_bytes: usize,
}

pub(crate) struct AsyncBlock {
    pub owner: DefId,
    pub root: super::inline_constants::RootFacts,
    pub inputs: Box<[BlockInput]>,
    pub environment: Option<Box<super::closures::Environment>>,
}

impl AsyncBlock {
    pub(crate) fn capture_types(&self) -> impl Iterator<Item = TypeId> + '_ {
        self.inputs.iter().map(|input| input.ty).chain(
            self.environment
                .iter()
                .flat_map(|environment| environment.field_types.iter().copied()),
        )
    }
}

/// A generated body's typed interface, independent of the provider's syntax.
#[derive(Clone, Copy)]
pub(crate) struct ResumableBody {
    pub owner: DefId,
    pub origin: BodyOrigin,
    pub result: TypeId,
    pub item: TypeId,
    pub signature: TypeId,
    pub protocol: GeneratorProtocol,
    pub initial_parameter: bool,
}

pub(crate) struct GeneratorBlock {
    pub body: ResumableBody,
    pub root: super::inline_constants::RootFacts,
    pub coroutine: Option<CoroutineSource>,
    pub inputs: Box<[BlockInput]>,
    pub environment: Option<Box<super::closures::Environment>>,
}

#[derive(Clone, Copy)]
pub(crate) struct CoroutineSource {
    pub body: crate::syntax::ast::NodeId,
    pub parameters: crate::syntax::ast::List,
}

#[derive(Clone, Copy)]
pub(crate) enum GeneratorProtocol {
    Iterator(super::compiler_items::for_roles::GeneratorOutput),
    Coroutine {
        output: super::compiler_items::resumable::CoroutineOutput,
        resume: TypeId,
        returned: TypeId,
    },
}

impl GeneratorBlock {
    pub(crate) fn authored_body(
        &self,
        source: crate::syntax::ast::NodeId,
    ) -> crate::syntax::ast::NodeId {
        self.coroutine.map_or(source, |coroutine| coroutine.body)
    }
}

impl ResumableBody {
    pub(crate) fn captures<'a>(
        &self,
        types: &'a crate::types::Store,
    ) -> Result<&'a [TypeId], &'static str> {
        use crate::types::{Kind, callable::Convention};

        let Some(Kind::Function {
            parameters,
            result,
            unsafe_: false,
            convention: Convention::RUST,
            bound_regions: 0,
        }) = types.kind(self.signature)
        else {
            return Err("generated body requires its actual typed signature");
        };
        let parameters = types
            .list(parameters)
            .ok_or("generated body lost its actual inputs")?;
        if result != self.returned() {
            return Err("generated body changed its actual return type");
        }
        if !self.initial_parameter {
            return Ok(parameters);
        }
        let Some((&initial, captures)) = parameters.split_last() else {
            return Err("generated body lost its initial resume formal");
        };
        if !matches!(self.protocol, GeneratorProtocol::Coroutine { resume, .. } if resume == initial)
        {
            return Err("generated body changed its initial resume formal");
        }
        Ok(captures)
    }

    pub(crate) const fn iteration(
        &self,
    ) -> Option<super::compiler_items::for_roles::GeneratorOutput> {
        match self.protocol {
            GeneratorProtocol::Iterator(output) => Some(output),
            GeneratorProtocol::Coroutine { .. } => None,
        }
    }

    pub(crate) const fn returned(&self) -> TypeId {
        match self.protocol {
            GeneratorProtocol::Iterator(_) => TypeId::UNIT,
            GeneratorProtocol::Coroutine { returned, .. } => returned,
        }
    }

    pub(crate) const fn resumed(&self) -> TypeId {
        match self.protocol {
            GeneratorProtocol::Iterator(_) => TypeId::UNIT,
            GeneratorProtocol::Coroutine { resume, .. } => resume,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct BlockInput {
    pub binding: DefId,
    pub ty: TypeId,
    pub mutable: bool,
}

impl super::model::Declarations {
    pub(in crate::sema) fn marked_coroutine(&self, source: NodeKey) -> bool {
        self.nested_outputs
            .as_deref()
            .and_then(|registry| registry.coroutine_closures.as_deref())
            .is_some_and(|closures| closures.contains(&source))
    }

    pub(crate) fn async_block(&self, source: NodeKey) -> Option<&AsyncBlock> {
        self.nested_outputs
            .as_deref()?
            .async_blocks
            .as_deref()?
            .get(&source)
    }

    pub(crate) fn generator_block(&self, source: NodeKey) -> Option<&GeneratorBlock> {
        self.nested_outputs
            .as_deref()?
            .generators
            .as_deref()?
            .get(&source)
    }

    pub(crate) fn generator_blocks(&self) -> impl Iterator<Item = (NodeKey, &GeneratorBlock)> {
        self.nested_outputs
            .as_deref()
            .and_then(|registry| registry.generators.as_deref())
            .into_iter()
            .flatten()
            .map(|(&source, block)| (source, block))
    }

    pub(crate) fn generated_resumable(&self, ty: TypeId) -> Option<&ResumableBody> {
        use crate::types::Kind;
        let registry = self.nested_outputs.as_deref()?;
        let Kind::Opaque(id, _) = self.types.kind(ty)? else {
            return None;
        };
        let declaration = self.opaques.declarations.get(&id)?;
        let body = if let Some(source) = declaration.origin.source() {
            &self.generator_block(source)?.body
        } else {
            registry
                .imported_resumables
                .as_deref()?
                .bodies
                .get(&declaration.owner)?
        };
        (declaration.application == body.result && declaration.owner == body.owner).then_some(body)
    }

    pub(crate) fn resumable_application(
        &mut self,
        ty: TypeId,
    ) -> Result<ResumableBody, &'static str> {
        use crate::types::Kind;
        let mut body = *self
            .generated_resumable(ty)
            .ok_or("resumption requires its checked body family")?;
        if body.result == ty {
            return Ok(body);
        }
        let Some(Kind::Opaque(id, arguments)) = self.types.kind(ty) else {
            return Err("resumption lost its opaque application");
        };
        let mut fold = self.opaques.declarations[&id].substitution(&self.types, arguments)?;
        body.result = ty;
        body.signature = fold.apply(&mut self.types, body.signature)?;
        body.item = fold.apply(&mut self.types, body.item)?;
        if let GeneratorProtocol::Coroutine {
            resume, returned, ..
        } = &mut body.protocol
        {
            *resume = fold.apply(&mut self.types, *resume)?;
            *returned = fold.apply(&mut self.types, *returned)?;
        }
        self.charge_caller_inputs(fold.steps, 0)?;
        Ok(body)
    }

    pub(crate) fn imported_resumables(&self) -> impl Iterator<Item = &ResumableBody> {
        self.nested_outputs
            .as_deref()
            .and_then(|registry| registry.imported_resumables.as_deref())
            .into_iter()
            .flat_map(|imported| imported.bodies.values())
    }

    pub(in crate::sema) fn has_async_blocks(&self) -> bool {
        self.nested_outputs
            .as_deref()
            .is_some_and(|registry| registry.async_blocks.is_some())
    }
}

impl Registry {
    pub(in crate::sema) fn retain_generator_block(
        &mut self,
        source: NodeKey,
        block: GeneratorBlock,
    ) -> Result<(), &'static str> {
        let (len, capacity) = self
            .generators
            .as_ref()
            .map_or((0, 0), |blocks| (blocks.len(), blocks.capacity()));
        if len >= 65_536
            || self
                .generators
                .as_ref()
                .is_some_and(|blocks| blocks.contains_key(&source))
        {
            return Err("generator body is duplicate or exceeds budget");
        }
        let bytes = Growth::map::<NodeKey, GeneratorBlock>(len, capacity, 1)
            .bytes
            .saturating_add(size_of_val(block.inputs.as_ref()));
        self.charge(bytes)?;
        self.generators
            .get_or_insert_with(Box::default)
            .insert(source, block);
        Ok(())
    }

    pub(in crate::sema) fn retain_coroutine_marker(
        &mut self,
        source: NodeKey,
    ) -> Result<(), &'static str> {
        let closures = self.coroutine_closures.as_deref();
        let (len, capacity) =
            closures.map_or((0, 0), |closures| (closures.len(), closures.capacity()));
        if closures.is_some_and(|closures| closures.contains(&source)) {
            return Err("multiple coroutine attributes on one closure");
        }
        self.charge(Growth::map::<NodeKey, ()>(len, capacity, 1).bytes)?;
        self.coroutine_closures
            .get_or_insert_with(Box::default)
            .insert(source);
        Ok(())
    }

    pub(in crate::sema) fn retain_async_block(
        &mut self,
        source: NodeKey,
        block: AsyncBlock,
    ) -> Result<(), &'static str> {
        let blocks = self.async_blocks.as_deref();
        let (len, capacity) = blocks.map_or((0, 0), |blocks| (blocks.len(), blocks.capacity()));
        if len >= 65_536 || blocks.is_some_and(|blocks| blocks.contains_key(&source)) {
            return Err("nested async body is duplicate or exceeds budget");
        }
        let bytes = Growth::map::<NodeKey, AsyncBlock>(len, capacity, 1)
            .bytes
            .saturating_add(block.inputs.len().saturating_mul(size_of::<BlockInput>()));
        self.charge(bytes)?;
        self.async_blocks
            .get_or_insert_with(Box::default)
            .insert(source, block);
        Ok(())
    }

    pub(crate) fn reserve_port(&mut self) -> Result<(), &'static str> {
        if self.ports >= 65_536 {
            return Err("nested output port budget exceeded");
        }
        // Charge a complete minimal map per pair, covering separate interfaces
        // and geometric capacity without depending on allocator observations.
        self.charge(
            crate::support::retained::new_map::<RegionId, RegionId>(1)
                + size_of::<HashMap<RegionId, RegionId>>()
                + size_of::<NodeKey>(),
        )?;
        self.ports += 1;
        Ok(())
    }
    pub(crate) fn insert(&mut self, source: NodeKey, link: Link) -> Result<(), &'static str> {
        if link.source.source() != Some(source)
            || link.parent.source().is_none()
            || link.parent.source() == Some(source)
        {
            return Err("nested output link has mismatched source ownership");
        }
        if link
            .bridges
            .iter()
            .any(|bridge| u32::from(bridge.slot) >= link.universals)
            || link
                .bridges
                .windows(2)
                .any(|pair| pair[0].slot >= pair[1].slot)
            || link
                .formation
                .as_ref()
                .is_some_and(|formation| !formation.valid_slots(link.universals))
            || link.creator_only_from.is_some_and(|first| {
                link.revision != 0
                    || link.formation.is_some()
                    || link
                        .bridges
                        .last()
                        .is_none_or(|bridge| u32::from(bridge.slot) < first)
            })
            || usize::try_from(link.revision).ok()
                != Some(link.bridges.iter().filter(|bridge| bridge.output).count())
        {
            return Err("nested output link has inconsistent interface slots");
        }
        let bridges = self
            .bridges
            .checked_add(
                link.bridges.len()
                    + link.formation.as_ref().map_or(0, |formation| {
                        formation
                            .inputs
                            .len()
                            .saturating_add(formation.callable_slots.len())
                    }),
            )
            .filter(|&count| count <= 1_000_000)
            .ok_or("nested output bridge budget exceeded")?;
        if self.links.len() >= 65_536 || self.links.contains_key(&source) {
            return Err("nested output source is duplicate or exceeds budget");
        }
        let formation = link.formation.as_ref().map_or(0, |formation| {
            size_of::<Formation>()
                + formation
                    .inputs
                    .len()
                    .saturating_mul(size_of::<super::closures::FormationInput>())
                + formation
                    .callable_slots
                    .len()
                    .saturating_mul(size_of::<u16>())
        });
        self.charge(
            size_of::<Link>()
                + crate::support::retained::new_map::<NodeKey, Arc<Link>>(1)
                + link.bridges.len().saturating_mul(size_of::<Bridge>())
                + formation,
        )?;
        self.bridges = bridges;
        self.links.insert(source, Arc::new(link));
        Ok(())
    }
    fn charge(&mut self, additional: usize) -> Result<(), &'static str> {
        self.retained_bytes = self
            .retained_bytes
            .checked_add(additional)
            .filter(|&bytes| bytes <= 64 * 1024 * 1024)
            .ok_or("nested output interfaces exceed 64 MiB budget")?;
        Ok(())
    }
    #[must_use]
    pub fn get(&self, source: &NodeKey) -> Option<&Arc<Link>> {
        self.links.get(source)
    }
}

#[derive(Clone, Copy)]
pub struct Bridge {
    pub slot: u16,
    pub parent: RegionId,
    pub output: bool,
}
pub struct Link {
    pub source: BodyOrigin,
    pub parent: BodyOrigin,
    pub revision: u32,
    pub universals: u32,
    pub bridges: Box<[Bridge]>,
    pub formation: Option<Formation>,
    /// Imported inference slots that have no occurrence in the sealed callable
    /// signature or capture field types. Their private debts belong to the creator.
    pub creator_only_from: Option<u32>,
}
#[derive(Clone)]
pub struct Formation {
    pub identity: crate::types::closure::ClosureId,
    pub inputs: Box<[super::closures::FormationInput]>,
    pub(crate) inherited: u32,
    pub(crate) callable_slots: Box<[u16]>,
}
impl Formation {
    fn valid_slots(&self, universals: u32) -> bool {
        self.inherited <= universals
            && self
                .callable_slots
                .iter()
                .all(|&slot| (self.inherited..universals).contains(&u32::from(slot)))
            && self.callable_slots.windows(2).all(|pair| pair[0] < pair[1])
    }

    pub(crate) fn has_caller_slot(&self, region: RegionId) -> bool {
        region == RegionId::STATIC
            || region.bound_parts().is_some_and(|(depth, slot)| {
                depth == 0
                    && (u32::from(slot) < self.inherited
                        || self.callable_slots.binary_search(&slot).is_ok())
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::resolve::unit::FileId;
    use crate::syntax::ast::NodeId;
    fn source(node: u32) -> NodeKey {
        NodeKey {
            file: FileId(0),
            node: NodeId::new(node),
        }
    }
    fn link() -> Link {
        Link {
            source: source(1).into(),
            parent: source(2).into(),
            revision: 0,
            universals: 0,
            bridges: Box::new([]),
            formation: None,
            creator_only_from: None,
        }
    }
    #[test]
    fn foreign_links_and_changed_slots_are_rejected_before_publication() {
        let mut registry = Registry::default();
        assert!(registry.insert(source(3), link()).is_err());
        let mut changed = link();
        changed.revision = 1;
        assert!(registry.insert(source(1), changed).is_err());
        let mut changed = link();
        changed.bridges = vec![Bridge {
            slot: 0,
            parent: RegionId::STATIC,
            output: false,
        }]
        .into_boxed_slice();
        assert!(registry.insert(source(1), changed).is_err());
        assert_eq!(registry.retained_bytes, 0);
    }
    #[test]
    fn formation_exports_only_inherited_and_callable_slots() -> Result<(), &'static str> {
        let formation = Formation {
            identity: crate::types::closure::ClosureId(0),
            inputs: Box::new([]),
            inherited: 1,
            callable_slots: Box::new([2]),
        };
        assert!(formation.valid_slots(3));
        assert!(!formation.valid_slots(2));
        assert!(formation.has_caller_slot(RegionId::STATIC));
        assert!(formation.has_caller_slot(RegionId::bound(0, 0)?));
        assert!(!formation.has_caller_slot(RegionId::bound(0, 1)?));
        assert!(formation.has_caller_slot(RegionId::bound(0, 2)?));
        assert!(!formation.has_caller_slot(RegionId::bound(1, 2)?));
        Ok(())
    }

    #[test]
    fn output_port_limit_is_deterministic_and_has_no_partial_charge() -> Result<(), &'static str> {
        let mut registry = Registry::default();
        for _ in 0..65_536 {
            registry.reserve_port()?;
        }
        let bytes = registry.retained_bytes;
        assert!(registry.reserve_port().is_err());
        assert_eq!(registry.ports, 65_536);
        assert_eq!(registry.retained_bytes, bytes);
        Ok(())
    }
}

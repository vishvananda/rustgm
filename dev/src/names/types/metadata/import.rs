use crate::fasthash::HashSet;
use crate::names::metadata::wire_index;

use super::{
    DefId, Graph, HashMap, Kind, List, Namespace, Reader, Shape, Site, TypeId, TypedCrate,
    ValueGraph, WireResult, cache, declarations, layout, types,
};
use super::{traits::ImplMembers, types::TypeReference};
use crate::names::metadata::{
    Artifact, BodyFlavor, ImplHead, ImplRow, InlineId, ItemRef, MetadataInputs,
};
use declarations::generics::{Argument, ConstArgument};

pub(in crate::names::types) struct ImportWork<'a> {
    inputs: &'a MetadataInputs,
    proof_regions: bool,
    types: Vec<cache::TypeCache>,
    linked: Vec<bool>,
    dependencies: Vec<Box<[usize]>>,
    nominal_indices: HashMap<DefId, u32>,
    pending: Vec<DefId>,
    pub(super) demanded: cache::Demanded,
    pub(super) nominal_methods: super::inherent::Directory,
    stack: Vec<(u32, bool)>,
    children: Vec<TypeId>,
    pub(super) impl_members: HashMap<DefId, ImplMembers>,
    pub(super) loaded_buckets: HashSet<(DefId, Option<ImplHead>)>,
    pub(super) inherent_constants: Vec<(DefId, DefId)>,
    pub(super) inherent_methods: Vec<super::inherent::ImportedMethod>,
    pub(super) constant_overrides: Vec<(DefId, DefId, DefId)>,
    pub(super) family_projections: Vec<TypeId>,
    pub(super) family_overrides: Vec<(DefId, DefId, DefId)>,
    pub(super) opaque_shapes: Vec<TypeId>,
    pub(super) object_shapes: Vec<TypeId>,
    pub(super) argument_defaults: Vec<(DefId, ValueGraph)>,
    pub(super) layouts: layout::DependencyOrder,
    pub(super) reference_layouts: Option<Box<layout::LayoutWork>>,
    pub(super) generated_blocks: Option<Box<HashMap<DefId, (DefId, TypeId)>>>,
    pub(super) generated_contracts: u8,
}

impl<'a> ImportWork<'a> {
    pub(super) fn register_builtin_nominals(&mut self, graph: &Graph, typed: &TypedCrate) {
        self.init_linked_crates(graph);
        let ordering = graph
            .atomic_ordering
            .as_ref()
            .map(|header| header.definition);
        let atomic = graph.atomic.as_ref().map(|header| header.storage);
        let result = graph
            .external_result
            .as_deref()
            .map(|(header, _)| header.definition);
        let option = graph
            .external_option
            .as_deref()
            .map(|(header, _)| header.definition);
        for def in ordering
            .into_iter()
            .chain(atomic)
            .chain(result)
            .chain(option)
        {
            if let Some(ty) = typed.definitions[def.index()]
                && let Shape::Aggregate(_, nominal, ..) = typed.types.get(ty)
            {
                self.nominal_indices.insert(def, nominal);
            }
        }
    }

    pub(super) fn new(inputs: &'a MetadataInputs, proof_regions: bool) -> Self {
        let count = inputs.artifacts().len();
        Self {
            inputs,
            proof_regions,
            types: (0..count).map(|_| cache::TypeCache::default()).collect(),
            linked: vec![false; count],
            dependencies: Vec::new(),
            nominal_indices: HashMap::default(),
            pending: Vec::new(),
            demanded: cache::Demanded::default(),
            nominal_methods: super::inherent::Directory::default(),
            stack: Vec::new(),
            children: Vec::new(),
            impl_members: HashMap::default(),
            loaded_buckets: HashSet::default(),
            inherent_constants: Vec::new(),
            inherent_methods: Vec::new(),
            constant_overrides: Vec::new(),
            family_projections: Vec::new(),
            family_overrides: Vec::new(),
            opaque_shapes: Vec::new(),
            object_shapes: Vec::new(),
            argument_defaults: Vec::new(),
            layouts: layout::DependencyOrder::default(),
            reference_layouts: None,
            generated_blocks: None,
            generated_contracts: 0,
        }
    }

    fn init_linked_crates(&mut self, graph: &Graph) {
        use crate::names::Origin;

        let artifacts = self.inputs.artifacts();
        self.dependencies = artifacts
            .iter()
            .map(|artifact| {
                let mut deps = Vec::new();
                for dep in 1u32.. {
                    let Ok(root) = self.inputs.reference(
                        graph,
                        artifact,
                        ItemRef {
                            krate: dep,
                            ordinal: 0,
                        },
                    ) else {
                        break;
                    };
                    if let Some((index, _)) = self.inputs.locate(root) {
                        deps.push(index);
                    }
                }
                deps.into_boxed_slice()
            })
            .collect();
        for (index, artifact) in artifacts.iter().enumerate() {
            if artifact.is_source_provider() {
                self.mark_linked(index);
            }
        }
        if !graph.modules.no_std
            && let Some(name) = graph.names.find("std")
            && let Some(&root) = graph.extern_aliases.get(&name)
            && let Some((index, _)) = self.inputs.locate(root)
        {
            self.mark_linked(index);
        }
        for &target in graph.extern_targets.values() {
            if let Some((index, _)) = self.inputs.locate(target) {
                self.mark_linked(index);
            }
        }
        for (_, def) in graph
            .imports
            .iter()
            .flat_map(crate::names::imports::Import::resolved_targets)
        {
            if let Some((index, _)) = self.inputs.locate(def) {
                self.mark_linked(index);
            }
        }
        for slot in &graph.slots {
            if let Some(binding) = slot.binding
                && !matches!(binding.origin, Origin::Direct)
                && let Some((index, _)) = self.inputs.locate(binding.def)
            {
                self.mark_linked(index);
            }
        }
    }

    fn mark_linked(&mut self, start: usize) {
        if self.linked.get(start).copied().unwrap_or(true) {
            return;
        }
        let mut stack = vec![start];
        while let Some(krate) = stack.pop() {
            if self.linked[krate] {
                continue;
            }
            self.linked[krate] = true;
            if let Some(deps) = self.dependencies.get(krate) {
                for &dep in deps {
                    if !self.linked[dep] {
                        stack.push(dep);
                    }
                }
            }
        }
    }

    pub(super) fn is_linked(&self, krate: usize) -> bool {
        self.linked.get(krate).copied().unwrap_or(false)
    }

    pub(super) fn demand(&mut self, def: DefId) {
        if let Some((krate, _)) = self.inputs.locate(def) {
            self.mark_linked(krate);
            if self.demanded.insert(def) {
                self.pending.push(def);
            }
        }
    }

    pub(super) fn pop(&mut self) -> WireResult<Option<(DefId, (usize, u32))>> {
        let Some(def) = self.pending.pop() else {
            return Ok(None);
        };
        let location = self
            .inputs
            .locate(def)
            .ok_or("missing metadata for demanded definition")?;
        Ok(Some((def, location)))
    }

    pub(super) fn artifact(&self, index: usize) -> &'a Artifact {
        &self.inputs.artifacts()[index]
    }

    pub(super) fn impl_candidates(
        &self,
        definition: DefId,
        head: Option<ImplHead>,
    ) -> [&'a [ImplRow]; 2] {
        self.inputs.impl_candidates(definition, head)
    }

    pub(super) fn implementations(&self) -> &'a [ImplRow] {
        self.inputs.implementations()
    }

    pub(super) fn flavor(&self, def: DefId) -> Option<BodyFlavor> {
        let (krate, ordinal) = self.inputs.locate(def)?;
        self.artifact(krate).flavor(ordinal)
    }

    pub(super) fn body(&self, def: DefId) -> WireResult<Option<(usize, BodyFlavor, Reader<'a>)>> {
        let Some((krate, ordinal)) = self.inputs.locate(def) else {
            return Ok(None);
        };
        Ok(self
            .artifact(krate)
            .body(ordinal)?
            .map(|(flavor, row)| (krate, flavor, row)))
    }

    pub(super) fn read_type(
        &mut self,
        graph: &Graph,
        crate_data: &mut TypedCrate,
        source: Site,
        krate: usize,
        input: &mut Reader<'_>,
    ) -> WireResult<TypeId> {
        let index = input.word()?;
        let artifact = self.artifact(krate);
        if index as usize >= artifact.types.len() {
            return Err("metadata type index out of bounds");
        }
        if let Some(ty) = self.types[krate].get(index) {
            return Ok(ty);
        }
        self.stack.push((index, false));
        while let Some((index, ready)) = self.stack.pop() {
            if self.types[krate].get(index).is_some() {
                continue;
            }
            let mut row = artifact.row(&artifact.types[index as usize]);
            row.proof_regions = self.proof_regions;
            let children = row.indices()?;
            if !ready {
                self.stack.push((index, true));
                self.stack.extend(children.filter_map(|child| {
                    self.types[krate]
                        .get(child)
                        .is_none()
                        .then_some((child, false))
                }));
                continue;
            }
            self.children.clear();
            for child in children {
                let ty = self.types[krate]
                    .get(child)
                    .ok_or("missing imported child type")?;
                self.children.push(ty);
            }
            let (types, aggregates, opaques) = (
                &mut crate_data.types,
                &mut crate_data.aggregates,
                &mut crate_data.opaque_returns,
            );
            let shape = types::read_shape(
                &mut row,
                types,
                &self.children,
                artifact.capabilities(),
                |item, role| {
                    let def = self.inputs.reference(graph, artifact, item)?;
                    let definition = graph.def(def);
                    match role {
                        TypeReference::Nominal
                            if matches!(definition.kind, Kind::Struct | Kind::Enum) => {}
                        TypeReference::Foreign if definition.kind == Kind::ForeignType => {
                            if !item.is_builtin() && self.demanded.insert(def) {
                                self.pending.push(def);
                            }
                            return Ok((def, 0));
                        }
                        TypeReference::Callable
                            if matches!(
                                definition.kind,
                                Kind::Function | Kind::Constructor | Kind::Variant
                            ) && definition.namespace == Namespace::Value =>
                        {
                            if !item.is_builtin() && self.demanded.insert(def) {
                                self.pending.push(def);
                            }
                            return Ok((def, 0));
                        }
                        TypeReference::Closure if self.inputs.is_closure(def) => {
                            if self.demanded.insert(def) {
                                self.pending.push(def);
                            }
                            return Ok((def, 0));
                        }
                        TypeReference::AsyncBlock | TypeReference::YieldingBlock
                            if matches!(
                                (role, definition.kind),
                                (TypeReference::AsyncBlock, Kind::AsyncBlock)
                                    | (TypeReference::YieldingBlock, Kind::GeneratorBlock)
                            ) =>
                        {
                            if self.demanded.insert(def) {
                                self.pending.push(def);
                            }
                            return Ok((def, 0));
                        }
                        TypeReference::Opaque(ordinal) | TypeReference::AsyncFrame(ordinal)
                            if matches!(definition.kind, Kind::Function | Kind::Alias)
                                && self.inputs.locate(def).is_some() =>
                        {
                            if matches!(role, TypeReference::AsyncFrame(_))
                                && (definition.kind != Kind::Function
                                    || self.inputs.locate(def).is_none_or(|(krate, ordinal)| {
                                        self.inputs.artifacts()[krate]
                                            .flavor(ordinal)
                                            .is_none_or(|flavor| !flavor.async_fn())
                                    }))
                            {
                                return Err("metadata future has no async function body");
                            }
                            if self.demanded.insert(def) {
                                self.pending.push(def);
                            }
                            let returns = opaques.get_or_insert_with(Box::default);
                            let id = returns
                                .reserve_imported(def, ordinal, source)
                                .map_err(|missing| missing.0)?;
                            return Ok((def, id.index));
                        }
                        TypeReference::TypeParameter
                            if matches!(definition.kind, Kind::Generic | Kind::SelfType)
                                && definition.namespace == Namespace::Type =>
                        {
                            return Ok((def, 0));
                        }
                        TypeReference::ConstParameter
                            if definition.kind == Kind::Generic
                                && definition.namespace == Namespace::Value =>
                        {
                            return Ok((def, 0));
                        }
                        TypeReference::ResultMember
                        | TypeReference::Trait
                        | TypeReference::AutoTrait
                            if matches!(
                                (role, definition.kind),
                                (TypeReference::ResultMember, Kind::Alias)
                                    | (
                                        TypeReference::Trait | TypeReference::AutoTrait,
                                        Kind::Trait
                                    )
                            ) || matches!(role, TypeReference::Trait)
                                && graph.call_trait(def).is_some()
                                || matches!(role, TypeReference::AutoTrait)
                                    && graph.auto_marker(def).is_some() =>
                        {
                            if self.inputs.locate(def).is_some() && self.demanded.insert(def) {
                                self.pending.push(def);
                            }
                            return Ok((def, 0));
                        }
                        _ => return Err("invalid metadata type declaration identity"),
                    }
                    if item.is_builtin() {
                        return self
                            .nominal_indices
                            .get(&def)
                            .copied()
                            .map(|nominal| (def, nominal))
                            .ok_or("metadata builtin nominal has no declaration");
                    }
                    let nominal = match self.nominal_indices.entry(def) {
                        std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                        std::collections::hash_map::Entry::Vacant(entry) => {
                            let index = aggregates.reserve_imported_nominal(source)?;
                            if self.demanded.insert(def) {
                                self.pending.push(def);
                            }
                            *entry.insert(index)
                        }
                    };
                    Ok((def, nominal))
                },
            )?;
            row.finish()?;
            if let Shape::Item(def, signature, arguments, regions) = shape
                && let Some(operation) = graph.memory_op(def)
            {
                let [Argument::Type(element)] = types.arguments.get(arguments) else {
                    return Err("invalid metadata memory intrinsic arguments");
                };
                let element = element
                    .concrete()
                    .ok_or("invalid metadata memory intrinsic element")?;
                if regions != List::EMPTY || types.memory_signature(operation, element) != signature
                {
                    return Err("invalid metadata memory intrinsic signature");
                }
            }
            if let Shape::Item(def, ..) = shape
                && (graph.atomic_op(def).is_some() || graph.atomic_constructor(def).is_some())
                && crate_data.definitions[def.index()]
                    .is_none_or(|declared| types.get(declared) != shape)
            {
                return Err("invalid metadata atomic callable signature");
            }
            let ty = types.intern(shape);
            if let Shape::Projection(_, _, _, inputs) = shape
                && types.arguments.family_arguments(inputs) != (List::EMPTY, List::EMPTY)
            {
                self.family_projections.push(ty);
            }
            if matches!(shape, Shape::Object(..)) {
                self.object_shapes.push(ty);
            }
            if matches!(shape, Shape::Opaque(..)) {
                self.opaque_shapes.push(ty);
            }
            self.types[krate].insert(index, ty);
        }
        self.types[krate]
            .get(index)
            .ok_or("unknown metadata type index")
    }
}

pub(in crate::names::types) struct DeclarationReader<'a, 'b> {
    pub(in crate::names::types) row: Reader<'a>,
    pub(super) work: &'b mut ImportWork<'a>,
    pub(super) krate: usize,
    pub(super) graph: &'a Graph,
    pub(in crate::names::types) source: Site,
    pub(super) const_arguments: Option<Box<[ConstArgument]>>,
}

impl DeclarationReader<'_, '_> {
    pub(in crate::names::types) fn portable_source_body(&self, def: DefId) -> bool {
        self.graph.portable_source_declaration(def)
    }

    pub(in crate::names::types) fn proof_regions(&self) -> bool {
        self.work.proof_regions
    }

    pub(in crate::names::types) fn proof_payload(
        &mut self,
    ) -> WireResult<Option<(u32, std::ops::Range<u32>)>> {
        let replay = self.proof_regions();
        let range = self
            .work
            .artifact(self.krate)
            .proof_range(&mut self.row, replay)?;
        range
            .map(|range| wire_index(self.krate).map(|krate| (krate, range)))
            .transpose()
    }

    pub(in crate::names::types) fn shared_inline_proof(
        &mut self,
        owner: DefId,
    ) -> WireResult<Option<InlineId>> {
        let ordinal = self.row.word()?;
        let (origin, _) = self
            .work
            .artifact(self.krate)
            .inline_owner(ordinal)
            .ok_or("metadata proof owner index out of bounds")?;
        if owner != origin {
            return Err("metadata proof crosses lexical owners");
        }
        Ok(self.proof_regions().then_some(InlineId {
            krate: wire_index(self.krate)?,
            ordinal,
        }))
    }

    pub(in crate::names::types) fn inline(
        &mut self,
        typed: &mut TypedCrate,
        ordinal: u32,
        owner: DefId,
        parent: u32,
        ty: TypeId,
    ) -> WireResult<InlineId> {
        let (expected_owner, expected_parent, mut row) = self
            .work
            .artifact(self.krate)
            .inline(ordinal)?
            .ok_or("metadata inline index out of bounds")?;
        if (expected_owner, expected_parent) != (owner, parent) {
            return Err("metadata inline constant belongs to a different lexical scope");
        }
        if self
            .work
            .read_type(self.graph, typed, self.source, self.krate, &mut row)?
            != ty
        {
            return Err("metadata inline result type disagrees with its use");
        }
        Ok(InlineId {
            krate: wire_index(self.krate)?,
            ordinal,
        })
    }

    pub(in crate::names::types) fn item_kind(&self, def: DefId) -> Kind {
        self.graph.def(def).kind
    }
    pub(super) fn next_item(&mut self, kind: Kind) -> WireResult<DefId> {
        let def = self.next_identity(kind)?;
        self.work.demand(def);
        Ok(def)
    }

    pub(super) fn next_identity(&mut self, kind: Kind) -> WireResult<DefId> {
        let item = ItemRef::read(&mut self.row)?;
        let def = self.resolve_item(item)?;
        if self.graph.def(def).kind != kind {
            return Err("invalid metadata declaration reference kind");
        }
        Ok(def)
    }

    pub(super) fn next_native_function(&mut self) -> WireResult<DefId> {
        let def = self.next_item(Kind::Function)?;
        let message = "metadata constant function has no native symbol";
        let (krate, ordinal) = self.work.inputs.locate(def).ok_or(message)?;
        let artifact = self.work.artifact(krate);
        let mut row = artifact.row(&artifact.definitions[ordinal as usize]);
        row.byte()?;
        artifact.name(&mut row)?;
        if artifact.symbol(&mut row)?.1.is_empty() {
            return Err(message);
        }
        Ok(def)
    }

    pub(in crate::names::types) fn ty(&mut self, typed: &mut TypedCrate) -> WireResult<TypeId> {
        self.work
            .read_type(self.graph, typed, self.source, self.krate, &mut self.row)
    }

    pub(in crate::names::types) fn item(&mut self, item: ItemRef) -> WireResult<DefId> {
        let def = self.resolve_item(item)?;
        self.work.demand(def);
        Ok(def)
    }

    fn resolve_item(&self, item: ItemRef) -> WireResult<DefId> {
        self.work
            .inputs
            .reference(self.graph, self.work.artifact(self.krate), item)
    }

    pub(super) fn argument(
        &mut self,
        typed: &mut TypedCrate,
    ) -> WireResult<declarations::generics::Argument> {
        let tag = self.row.byte()?;
        if tag == 4 {
            let index = self.row.word()? as usize;
            return self
                .const_arguments
                .as_ref()
                .and_then(|args| args.get(index))
                .copied()
                .map(Argument::Const)
                .ok_or("metadata const argument index out of bounds");
        }
        let inputs = self.work.inputs;
        let artifact = self.work.artifact(self.krate);
        let (graph, source, krate) = (self.graph, self.source, self.krate);
        types::read_argument_payload(
            tag,
            &mut self.row,
            |row| self.work.read_type(graph, typed, source, krate, row),
            |item| {
                let def = inputs.reference(graph, artifact, item)?;
                let definition = graph.def(def);
                if definition.kind != Kind::Generic || definition.namespace != Namespace::Value {
                    return Err("invalid metadata const parameter argument");
                }
                Ok(def)
            },
        )
    }
}

use super::store::List;
use crate::fasthash::HashSet;
use crate::names::metadata::wire_index;
use crate::names::source_bindings::Role;
use crate::names::types::FactResult;
use crate::on_demand::OnDemand;
use crate::source::output_index;

use super::{
    AggregateOp, DeclarationReader, DefId, Error, Exports, FileId, Graph, HashMap,
    InlinePublication, Kind, Missing, NodeLink, Operation, Result, Shape, Site, TypeEncoder,
    TypeId, TypedCrate, WireResult, Writer, attributes, declarations, ir, linkage, regions, store,
};
use crate::names::{
    Access,
    metadata::{BodyFlavor, BodyOwner, ItemRef},
};
use declarations::receivers::{Member, OwnerKind};
use declarations::traits::families::Family;

pub(in crate::names::types) struct ExportPlan {
    pub(in crate::names::types) exports: Exports,
    pub(in crate::names::types) bodies: HashMap<DefId, BodyFlavor>,
    pub(super) concrete_overrides: HashSet<DefId>,
    pub(super) initializers: Vec<usize>,
    pub(super) closures: HashMap<DefId, super::closure::ClosureOwner>,
    pub(super) generated_blocks: super::resumable::GeneratedBlockExports,
    pub(super) traits: ExportTraits,
    pub(super) inline: InlinePublication,
    pub(super) types: TypeEncoder,
    pub(super) values: super::values::NamedValues,
    pub(in crate::names::types) native: Vec<DefId>,
    pub(in crate::names::types) deferred_native: HashSet<DefId>,
}

#[derive(Default)]
pub(super) struct ExportTraits {
    hidden_constants: Vec<(DefId, DefId)>,
    pub(super) implementations: Vec<u32>,
    pub(super) members: HashMap<DefId, Vec<Member>>,
    pub(super) results: HashMap<DefId, Vec<DefId>>,
    pub(super) result_definitions: HashMap<DefId, Vec<(DefId, DefId)>>,
    pub(super) result_contracts: HashMap<DefId, Vec<(Site, regions::Predicate)>>,
    pub(super) result_families: HashMap<DefId, Family>,
    pub(super) inherent_constants: HashMap<DefId, Vec<DefId>>,
    pub(super) inherent_owners: HashSet<DefId>,
    pub(super) inherent_methods: HashMap<DefId, Vec<(Member, DefId)>>,
    pub(super) foreign_methods: Vec<(DefId, Member, DefId)>,
    pub(super) opaque_overrides: HashMap<DefId, Vec<u32>>,
}

impl ExportTraits {
    pub(super) fn record_hidden_constants(
        &self,
        graph: &Graph,
        exports: &Exports,
    ) -> Vec<(usize, Box<str>)> {
        self.hidden_constants
            .iter()
            .filter_map(|&(owner, member)| {
                let ordinal = exports.ordinal(owner)?;
                let name = graph.names.get(graph.def(member).name);
                Some((ordinal as usize, name.into()))
            })
            .collect()
    }

    fn publish_inherent(
        &self,
        graph: &Graph,
        def: DefId,
        exports: &mut Exports,
        native: &mut Vec<DefId>,
    ) -> FactResult<()> {
        let primitive_heads = (graph.source_provider()
            && graph.source_inherent_root() == Some(def))
        .then_some(0..output_index(super::super::METADATA_PRIMITIVES)?)
        .into_iter()
        .flatten()
        .filter_map(|ordinal| graph.primitive_definition(ordinal));
        for head in std::iter::once(def).chain(primitive_heads) {
            if let Some(methods) = self.inherent_methods.get(&head) {
                for &(member, owner) in methods {
                    exports.reference(graph, owner);
                    exports.reference(graph, member.def);
                    native.push(member.def);
                }
            }
            if let Some(members) = self.inherent_constants.get(&head) {
                for &member in members {
                    exports.reference(graph, member);
                }
            }
        }
        Ok(())
    }
}

type LocalImplementations = HashMap<DefId, Vec<u32>>;

impl ExportPlan {
    // Only roots from the actual linkage plan are callable across crates.
    // A spelling in Library::names may instead be a specialization prefix.
    pub(in crate::names::types) fn use_native_entries(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        library: &linkage::Library,
        entries: &[DefId],
        attributes: Option<&attributes::Attributes>,
    ) {
        if !graph.source_options.bodies.portable || !graph.source_options.layout.pointer_abi {
            return;
        }
        let ordering = graph.role(Role::OrderingEnum);
        // Clients can inline a concrete iterator step only if its cursor
        // helpers travel with it. Match the receiver by type so methods
        // such as len and next_unchecked stay available across impls.
        let mut iterators = HashSet::default();
        if graph.compact_layout()
            && let Some(iterator) = graph.role(Role::Iterator)
        {
            for implementation in &typed.traits.implementations {
                // Specializing borrowed iterators (notably str) duplicates
                // decoding work in each client. Keep their native entries.
                let subject = implementation.application.subject;
                if implementation.application.definition == iterator
                    && matches!(
                        typed.types.get(subject),
                        Shape::Aggregate(_, _, List::EMPTY, List::EMPTY)
                    )
                {
                    iterators.insert(subject);
                }
            }
        }
        for &def in entries {
            let Some(body) = self.bodies.get_mut(&def) else {
                continue;
            };
            if !body.generic
                || !matches!(body.owner, BodyOwner::Function)
                || !library.names.contains_key(&def)
                || typed.templates.contains_key(&def)
                || typed.tracks_caller(def)
                || !typed.target_features(def).is_empty()
                || typed
                    .opaque_returns
                    .as_ref()
                    .is_some_and(|r| r.contains_owner(def))
                || library.aliases.contains_key(&def)
                || library
                    .weak_definitions
                    .as_ref()
                    .is_some_and(|weak| weak.contains(&def))
            {
                continue;
            }
            let Some(function) = typed.function_body(def) else {
                continue;
            };
            // The body checker may have normalized an associated result.
            // Importers receive the written signature. Keep the template
            // when that signature still needs a caller's projection proof.
            let Some(Shape::Item(_, written, ..)) =
                typed.definitions[def.index()].map(|ty| typed.types.get(ty))
            else {
                continue;
            };
            if written != function.signature
                || graph.library_body_abi(function.source) != Some(store::Abi::Rust)
                || attributes
                    .and_then(|a| a.always_inline(function.source))
                    .is_some()
                || typed.types.contains_projection(function.signature)
            {
                continue;
            }
            if graph.compact_layout() {
                // An out-of-line assume hides the bound of an unchecked read.
                // Keep its checked body and the native entry for function values.
                if graph.source_intrinsic(def)
                    == Some(crate::names::source_bindings::SourceIntrinsic::Assume)
                {
                    continue;
                }
                if function.hints.0 == store::CodegenHints::INLINE
                && let Shape::Function { parameters, result, .. } = typed.types.get(function.signature)
                && let [receiver] = typed.types.lists.get(parameters)
                && let Shape::Reference(mutable, _, target) = typed.types.get(*receiver)
                // Const evaluation already needs these bodies. A direct call can
                // then use a scalar receiver or the length word of a string
                // without spilling the receiver to form an argument.
                && (iterators.contains(&target)
                    || body.const_
                        && !mutable
                        && match typed.types.get(result) {
                            Shape::Primitive(store::Primitive::Bool) => {
                                super::is_scalar_value(&typed.types, target)
                            }
                            Shape::Primitive(store::Primitive::Integer(
                                crate::literal::number::IntType::Usize,
                            )) => target == store::Primitive::Str.ty(),
                            Shape::Reference(false, _, inner) => {
                                target == store::Primitive::Str.ty()
                                    && matches!(typed.types.get(inner), Shape::Slice(_))
                            }
                            _ => false,
                        })
                {
                    continue;
                }
                // Keep the scalar comparison and its Ordering accessors together.
                // Otherwise a client must materialize Option<Ordering> between
                // two native calls just to compare discriminants.
                if function.hints.0 == store::CodegenHints::INLINE
                    && let Some(ordering) = ordering
                    && let Shape::Function {
                        parameters, result, ..
                    } = typed.types.get(function.signature)
                {
                    let is_ordering = |ty| matches!(typed.types.get(ty), Shape::Aggregate(owner, ..) if owner == ordering);
                    let args = typed.types.lists.get(parameters);
                    if let [receiver] = args
                        && body.const_
                        && is_ordering(*receiver)
                        && super::is_scalar_value(&typed.types, result)
                    {
                        continue;
                    }
                    if let [lhs, rhs] = args
                        && let Shape::Reference(false, _, a) = typed.types.get(*lhs)
                        && let Shape::Reference(false, _, b) = typed.types.get(*rhs)
                        && a == b
                    {
                        // A partition_point client can fold the Ordering equality
                        // into the predicate instead of spilling both arguments.
                        if is_ordering(a) && result == store::Primitive::Bool.ty() {
                            continue;
                        }
                        if super::is_scalar_value(&typed.types, a)
                            && let Shape::Aggregate(owner, _, _, arguments) =
                                typed.types.get(result)
                        {
                            if owner == ordering {
                                continue;
                            }
                            if Some(owner) == graph.role(Role::Option)
                                && let [declarations::generics::Argument::Type(arg)] =
                                    typed.types.arguments.get(arguments)
                                && arg.concrete().is_some_and(is_ordering)
                            {
                                continue;
                            }
                        }
                    }
                }
                // Keep private parameterless inline helpers portable. This lets
                // clients fold configuration checks and their const_eval_select
                // callbacks without assuming that const and runtime agree.
                if function.parameters.0 == function.parameters.1
                    && function.hints.0 == store::CodegenHints::INLINE
                    && graph.def(def).access != Access::PUBLIC
                {
                    continue;
                }
                // These bodies already travel for CTFE. Let direct calls use
                // the template too, so checked arithmetic and its cold-path
                // hint can disappear together in the client. Reified pointers
                // still use the provider's native entry.
                if body.const_
                    && (graph.source_intrinsic(def)
                        == Some(crate::names::source_bindings::SourceIntrinsic::ColdPath)
                        || function.hints.0 == store::CodegenHints::INLINE
                            && matches!(
                                typed.types.get(function.signature),
                                Shape::Function { parameters, .. }
                                    if parameters != List::EMPTY
                                        && typed.types.lists.get(parameters).iter()
                                            .all(|&ty| matches!(typed.types.get(ty), Shape::Primitive(_)))
                            ))
                {
                    continue;
                }
            }
            // Publish a const-only body when CTFE needs it. Runtime calls,
            // pointers and vtables then use the same ordinary external item.
            if body.const_ {
                body.generic = false;
            } else {
                self.bodies.remove(&def);
            }
        }
    }

    pub(in crate::names::types) fn retain_result_records(
        &mut self,
        results: &mut declarations::traits::results::AssociatedResults,
    ) {
        for &def in &self.exports.definitions {
            if let Some(predicates) = results.take_metadata_contract(def) {
                self.traits.result_contracts.insert(def, predicates);
            }
            if let Some(definitions) = results.take_metadata_definitions(def) {
                self.traits.result_definitions.insert(def, definitions);
            }
            if let Some(family) = results
                .families
                .as_mut()
                .and_then(|families| families.members.remove(&def))
            {
                self.traits.result_families.insert(def, family);
            }
        }
    }
}

impl TypedCrate {
    fn portable_concrete_overrides(&self, graph: &Graph) -> HashSet<DefId> {
        if !graph.source_options.bodies.provided_methods {
            return HashSet::default();
        }
        self.traits
            .methods
            .iter()
            .filter(|method| {
                method.selected != method.declaration
                    && !self.templates.contains_key(&method.selected)
                    && self.function_body(method.declaration).is_some()
                    && self.function_body(method.selected).is_some_and(|function| {
                        graph.library_body_abi(function.source) == Some(store::Abi::Rust)
                    })
            })
            .map(|method| method.selected)
            .collect()
    }

    pub(in crate::names::types) fn plan_metadata(
        &mut self,
        graph: &Graph,
        library: &linkage::Library,
        attributes: Option<&attributes::Attributes>,
    ) -> Result<()> {
        let mut exports =
            Exports::collect(graph).map_err(|message| Error::new(FileId::new(0), 0, message))?;
        let mut bodies = HashMap::<DefId, BodyFlavor>::default();
        let concrete_overrides = self.portable_concrete_overrides(graph);
        let mut traits = ExportTraits::default();
        let (mut native, mut local_implementations) =
            self.plan_trait_exports(graph, &mut exports, &mut traits)?;
        let mut types = TypeEncoder::default();
        let mut values = super::values::NamedValues::default();
        let mut addresses = Vec::new();
        let (closures, mut closure_children) = self.metadata_closures()?;
        let local_frames = self.local_frame_consumers(graph, &closures);
        let mut generated_blocks = self.metadata_generated_blocks(graph)?;
        let mut closure_work = Vec::new();
        let mut initializers = Vec::new();
        let mut index = 0;
        while let Some(&def) = exports.definitions.get(index) {
            index += 1;
            if closures.contains_key(&def) {
                let Some(flavor) = bodies.get(&def) else {
                    return Err(Error::new(
                        FileId::new(0),
                        0,
                        "metadata closure has no planned lexical owner",
                    )
                    .into());
                };
                let code = flavor.has_code();
                if code {
                    self.metadata_async_closure_frames(graph, def, &mut generated_blocks)?;
                    generated_blocks.publish(graph, def, &mut exports, &mut bodies);
                    if let Some(children) = closure_children.remove(&def) {
                        super::closure::publish_children(
                            (graph, self),
                            &mut exports,
                            &mut bodies,
                            &children,
                            true,
                        );
                    }
                    self.plan_body_dependencies(
                        graph,
                        self.function_body(def)
                            .ok_or(Missing("checked function body"))?
                            .facts,
                        &mut exports,
                        &mut native,
                    );
                    if generated_blocks.closure_frames.contains_key(&def) {
                        // The closure declaration describes call selection.
                        // Its executable bodies belong to the two frames.
                        bodies.get_mut(&def).ok_or(Missing("current body"))?.generic = false;
                    }
                } else if let Some(children) = closure_children.get(&def) {
                    super::closure::publish_children(
                        (graph, self),
                        &mut exports,
                        &mut bodies,
                        children,
                        false,
                    );
                }
                continue;
            }
            if generated_blocks.blocks.contains_key(&def) {
                continue;
            }
            self.publish_trait_diagnostic(graph, attributes, def);
            let declaration = graph.def(def);
            if matches!(declaration.kind, Kind::AsyncBlock | Kind::GeneratorBlock) {
                continue;
            }
            let native_resumable = if let Some(function) = self.function_body(def) {
                self.resumable_export(graph, function, local_frames.contains(&def))?
            } else {
                false
            };
            if native_resumable {
                native.push(def);
            }
            if exports.publishes_macro_scope(declaration.scope)
                && (self.function_body(def).is_some()
                    || declaration.kind == Kind::Static && declaration.site.is_some())
            {
                native.push(def);
            }
            self.plan_bound_traits(graph, def, &mut exports);
            if let Some(&(owner, _)) = self.traits.method_traits.get(&def) {
                exports.reference(graph, owner);
            }
            traits.publish_inherent(graph, def, &mut exports, &mut native)?;
            if let Some(constants) = &self.traits.constants {
                for &(member, _) in constants.trait_members(def) {
                    exports.reference(graph, member);
                }
                if let Some(owner) = self.traits.constant_owner(def) {
                    exports.reference(graph, owner.self_def);
                    if let OwnerKind::Trait(trait_def) | OwnerKind::TraitImpl(trait_def) =
                        owner.kind
                    {
                        exports.reference(graph, trait_def);
                    }
                    if let Ok(index) = self
                        .initializers
                        .binary_search_by_key(&def, |init| init.def)
                    {
                        let initializer = self.initializers[index];
                        initializers.push(index);
                        bodies.insert(
                            def,
                            BodyFlavor {
                                wraps: false,
                                generic: false,
                                const_: false,
                                owner: BodyOwner::Initializer,
                            },
                        );
                        if let Some(children) = closure_children.remove(&def) {
                            super::closure::publish_children(
                                (graph, self),
                                &mut exports,
                                &mut bodies,
                                &children,
                                true,
                            );
                        }
                        self.plan_body_dependencies(
                            graph,
                            initializer.facts,
                            &mut exports,
                            &mut native,
                        );
                        continue;
                    }
                }
            }
            if let Some(results) = traits.results.get(&def) {
                for &member in results {
                    exports.reference(graph, member);
                }
            }
            self.plan_named_value(
                graph,
                def,
                &mut types,
                (&mut exports, &mut addresses, &mut values),
            )
            .map_err(|message| match graph.def(def).site {
                Some(site) => graph.type_diagnostic(site, message),
                None => Error::new(FileId::new(0), 0, message).into(),
            })?;
            for closure in values.callable_closures.drain(..) {
                self.plan_value_closure(
                    graph,
                    closure,
                    index,
                    (&closures, &mut closure_children, &mut closure_work),
                    (&mut exports, &mut bodies, &mut native),
                )?;
            }
            if !self.aggregates.destructors.is_empty()
                || self.types.has_object_types()
                || self
                    .opaque_returns
                    .as_ref()
                    .is_some_and(|returns| returns.contains_owner(def))
            {
                self.plan_type_dependencies(graph, def, &mut exports, &mut types, &mut native);
            }
            if let Some(implementations) = local_implementations.remove(&def) {
                for &index in &implementations {
                    self.plan_implementation(graph, index, &mut exports, &mut native);
                }
                traits.implementations.extend(implementations);
            }
            let flavor = (!native_resumable)
                .then(|| self.portable_function_flavor(graph, def, &concrete_overrides))
                .flatten();
            if let Some(mut children) = closure_children.remove(&def)
                && !native_resumable
            {
                if declaration.kind == Kind::Const
                    && self.definitions[def.index()]
                        .is_some_and(|ty| matches!(self.types.get(ty), Shape::Primitive(_)))
                {
                    // The exported scalar has already consumed these closures.
                    // Only an initializer with portable code needs them again.
                    children.retain(|&child| !self.is_const_closure(child));
                }
                super::closure::publish_children(
                    (graph, self),
                    &mut exports,
                    &mut bodies,
                    &children,
                    flavor.is_some(),
                );
            }
            if let Some(flavor) = flavor {
                bodies.insert(def, flavor);
                generated_blocks.publish(graph, def, &mut exports, &mut bodies);
                self.plan_body_dependencies(
                    graph,
                    self.function_body(def)
                        .ok_or(Missing("checked function body"))?
                        .facts,
                    &mut exports,
                    &mut native,
                );
            }
        }
        native.extend_from_slice(&addresses);
        native.sort_unstable();
        native.dedup();
        traits.implementations.sort_unstable();
        let mut inline = InlinePublication::collect(self, &exports)?;
        inline.add_promotions(self, &bodies)?;
        self.metadata_promotions = OnDemand::default();
        let deferred_native =
            self.deferred_native_bodies(graph, library, attributes, &bodies, &addresses);
        self.metadata_plan = Some(Box::new(ExportPlan {
            exports,
            bodies,
            concrete_overrides,
            initializers,
            closures,
            generated_blocks,
            traits,
            inline,
            types,
            values,
            native,
            deferred_native,
        }));
        Ok(())
    }

    fn portable_function_flavor(
        &self,
        graph: &Graph,
        def: DefId,
        concrete_overrides: &HashSet<DefId>,
    ) -> Option<BodyFlavor> {
        let async_fn = self.async_function(def).is_some();
        self.function_body(def)
            .filter(|_| {
                !graph
                    .source_intrinsic(def)
                    .is_some_and(crate::names::source_bindings::SourceIntrinsic::direct)
            })
            .map(|function| BodyFlavor {
                wraps: false,
                generic: async_fn
                    || self.templates.contains_key(&def)
                    || concrete_overrides.contains(&def)
                    || graph.source_options.bodies.portable
                        && !self.traits.method_traits.contains_key(&def)
                        && graph.library_body_abi(function.source) == Some(super::store::Abi::Rust),
                const_: self.can_eval_function(graph, def, function.source),
                owner: if async_fn {
                    BodyOwner::AsyncFunction
                } else {
                    BodyOwner::Function
                },
            })
            .filter(|flavor| flavor.has_code())
    }

    fn resumable_export(
        &self,
        graph: &Graph,
        function: &super::super::Function,
        local_frame: bool,
    ) -> Result<bool> {
        let def = function.def;
        if self.async_function(def).is_some() {
            if graph.source_options.bodies.generated {
                return Ok(false);
            }
            return Err(graph.type_diagnostic(
                function.source,
                "authored async state-machine construction/storage export requires its complete typed ownership profile",
            ));
        }
        if local_frame && !self.templates.contains_key(&def) {
            let Shape::Function { result, .. } = self.types.get(function.signature) else {
                unreachable!()
            };
            if !self.exported_resumable_result(result)? {
                return Ok(true);
            }
        }
        if self.generator_contract.is_none()
            && self.await_variants.is_none()
            && self.coroutine_variants.is_none()
        {
            return Ok(false);
        }
        let first = self.body_facts[function.facts as usize].operations as usize;
        let last = self.body_facts[function.facts as usize + 1].operations as usize;
        if graph.source_options.bodies.generated {
            return Ok(false);
        }
        let constructs = self.operations[first..last].iter().find(|(_, operation)| {
            matches!(
                operation,
                Operation::Generator | Operation::AsyncBlock | Operation::Coroutine
            )
        });
        let mut calls_frame_constructor = false;
        for &(_, link) in self.export_body_links(function.facts) {
            let target = match link {
                NodeLink::Direct(def) => def,
                NodeLink::Callable(item) | NodeLink::BoundCallable(item) => {
                    let Shape::Item(def, ..) = self.types.get(item) else {
                        continue;
                    };
                    def
                }
                _ => continue,
            };
            if self.async_function(target).is_some() {
                calls_frame_constructor = true;
                break;
            }
            if let Some(body) = self.function_body(target)
                && let Shape::Function { result, .. } = self.types.get(body.signature)
                && self.exported_resumable_result(result)?
            {
                calls_frame_constructor = true;
                break;
            }
        }
        if constructs.is_none() && !calls_frame_constructor {
            return Ok(false);
        }
        let Shape::Function { result, .. } = self.types.get(function.signature) else {
            unreachable!()
        };
        if self.templates.contains_key(&def) || self.exported_resumable_result(result)? {
            let site = constructs.map_or(function.source, |&(site, _)| site);
            return Err(
                graph.type_diagnostic(site, "generated body export requires a portable frame")
            );
        }
        Ok(true)
    }

    fn exported_resumable_result(&self, result: TypeId) -> FactResult<bool> {
        let result = match self.types.get(result) {
            Shape::Opaque(id, ..) => self
                .opaque_returns
                .as_ref()
                .ok_or(Missing("opaque return table"))?
                .get(id)
                .hidden
                .unwrap_or(result),
            _ => result,
        };
        Ok(matches!(
            self.types.get(result),
            Shape::Future(..) | Shape::Generator(..) | Shape::Coroutine(..)
        ))
    }

    fn publish_trait_diagnostic(
        &mut self,
        graph: &Graph,
        attributes: Option<&attributes::Attributes>,
        def: DefId,
    ) {
        if graph.def(def).kind == Kind::Trait
            && let Some(site) = graph.def(def).site
            && let Some(diagnostic) =
                attributes.and_then(|attrs| attrs.exported_trait_diagnostic(site))
        {
            self.traits
                .diagnostics
                .get_or_insert_with(Box::default)
                .insert(def, diagnostic.clone());
        }
    }

    fn plan_trait_exports(
        &self,
        graph: &Graph,
        exports: &mut Exports,
        traits: &mut ExportTraits,
    ) -> FactResult<(Vec<DefId>, LocalImplementations)> {
        if let Some(returns) = &self.opaque_returns {
            for &(owner, index) in returns.overrides.keys() {
                if graph.def(owner).site.is_some() {
                    traits
                        .opaque_overrides
                        .entry(owner)
                        .or_default()
                        .push(index);
                }
            }
            for indices in traits.opaque_overrides.values_mut() {
                indices.sort_unstable();
            }
        }
        let mut native = Vec::new();
        let mut local_implementations = LocalImplementations::default();
        for (index, implementation) in self.traits.implementations.iter().enumerate() {
            if graph.def(implementation.owner).site.is_none() {
                continue;
            }
            let index = output_index(index)?;
            let definition = implementation.application.definition;
            if graph.auto_marker(definition).is_some()
                || graph
                    .metadata
                    .as_ref()
                    .is_some_and(|inputs| inputs.locate(definition).is_some())
            {
                self.plan_implementation(graph, index, exports, &mut native);
                traits.implementations.push(index);
            } else {
                local_implementations
                    .entry(definition)
                    .or_default()
                    .push(index);
            }
        }
        let slice_length = graph.role(crate::names::source_bindings::Role::SliceLen);
        for &member in &self.associated.members {
            let owner = self.associated.owners[member.owner as usize];
            if graph.def(member.def).kind == Kind::Function
                && let OwnerKind::Trait(owner) = owner.kind
            {
                traits.members.entry(owner).or_default().push(member);
            } else if (graph.source_provider() || graph.source_options.bodies.portable)
                && graph.def(member.def).kind == Kind::Function
                && graph.def(member.def).site.is_some()
                && owner.kind == OwnerKind::Inherent
            {
                let exposed = graph.def(member.def).access == Access::PUBLIC
                    || slice_length == Some(member.def);
                if self
                    .opaque_returns
                    .as_ref()
                    .is_some_and(|returns| returns.contains_owner(member.def))
                {
                    traits.inherent_owners.insert(owner.self_def);
                }
                if exposed
                    && let Some(target) = self.definitions[owner.self_def.index()]
                    && let Some(head) = declarations::receivers::inherent_head(
                        graph,
                        &self.types,
                        self.types.get(target),
                    )
                {
                    traits.inherent_owners.insert(owner.self_def);
                    if graph.source_provider() || graph.def(head).site.is_some() {
                        traits
                            .inherent_methods
                            .entry(head)
                            .or_default()
                            .push((member, owner.self_def));
                    } else if graph.def(member.def).access == Access::PUBLIC {
                        traits.foreign_methods.push((head, member, owner.self_def));
                        exports.reference(graph, owner.self_def);
                        exports.reference(graph, member.def);
                        native.push(member.def);
                    }
                }
            } else if graph.def(member.def).kind == Kind::Const && owner.kind == OwnerKind::Inherent
            {
                traits.inherent_owners.insert(owner.self_def);
                if let Some(ty) = self.definitions[owner.self_def.index()]
                    && matches!(
                        self.types.get(ty),
                        Shape::Aggregate(..) | Shape::Primitive(_)
                    )
                    && let Some(nominal) = declarations::receivers::inherent_head(
                        graph,
                        &self.types,
                        self.types.get(ty),
                    )
                {
                    if graph.def(member.def).access == Access::PUBLIC {
                        traits
                            .inherent_constants
                            .entry(nominal)
                            .or_default()
                            .push(member.def);
                    } else if graph.compact_layout() {
                        traits.hidden_constants.push((nominal, member.def));
                    }
                }
            }
        }
        if let Some(associated) = &self.traits.results {
            for (owner, member) in associated.metadata_members() {
                traits.results.entry(owner).or_default().push(member);
            }
            for members in traits.results.values_mut() {
                members.sort_unstable();
            }
        }
        Ok((native, local_implementations))
    }

    // These items have to retain portable code for the caller's target or
    // inline policy. An unreferenced one needs no parallel native definition.
    // Retain every producer-side reference, including uses as a value, since
    // the producer can expose an address through a private call or static.
    fn defer_portable_leaves(
        &self,
        graph: &Graph,
        library: &linkage::Library,
        attributes: Option<&attributes::Attributes>,
        bodies: &HashMap<DefId, BodyFlavor>,
        addresses: &[DefId],
        deferred: &mut HashSet<DefId>,
    ) {
        let mut candidates = HashSet::default();
        for function in &self.functions {
            let def = function.def;
            if self.target_features(def).is_empty()
                && attributes
                    .and_then(|attrs| attrs.always_inline(function.source))
                    .is_none()
            {
                continue;
            }
            if bodies
                .get(&def)
                .is_some_and(|body| body.generic && body.owner == BodyOwner::Function)
                && !self.templates.contains_key(&def)
                && !self.traits.method_traits.contains_key(&def)
                && !self.tracks_caller(def)
                && !library.names.contains_key(&def)
                && !library.aliases.contains_key(&def)
                && !library
                    .weak_definitions
                    .as_ref()
                    .is_some_and(|weak| weak.contains(&def))
                && graph.source_intrinsic(def).is_none()
            {
                candidates.insert(def);
            }
        }
        if candidates.is_empty() {
            return;
        }
        for &def in addresses.iter().chain(&library.exports) {
            candidates.remove(&def);
        }
        for def in graph
            .unwind_runtime_roots()
            .chain(
                graph
                    .source_roles
                    .iter()
                    .flat_map(|roles| roles.iter().map(|(_, def)| def)),
            )
            .chain(graph.global_assembly.iter().map(|&(def, _)| def))
        {
            candidates.remove(&def);
        }
        for &(_, operation) in &self.operations {
            if let Operation::AssemblySymbol(def) = operation {
                candidates.remove(&def);
            }
        }
        for &(_, link) in &self.links {
            match link {
                NodeLink::Direct(def) | NodeLink::Data(def) | NodeLink::Binding(def) => {
                    candidates.remove(&def);
                }
                NodeLink::Callable(ty)
                | NodeLink::BoundCallable(ty)
                | NodeLink::ClosurePointer(ty) => {
                    if let Shape::Item(def, ..) = self.types.get(self.types.callable_leaf(ty)) {
                        candidates.remove(&def);
                    }
                }
                _ => {}
            }
        }
        deferred.extend(candidates);
    }

    fn deferred_native_bodies(
        &self,
        graph: &Graph,
        library: &linkage::Library,
        attributes: Option<&attributes::Attributes>,
        bodies: &HashMap<DefId, BodyFlavor>,
        addresses: &[DefId],
    ) -> HashSet<DefId> {
        if !graph.source_provider() || !graph.source_options.bodies.portable {
            return HashSet::default();
        }
        let mut deferred = self.intrinsic_callers(library, bodies);
        if graph.source_options.layout.pointer_abi {
            self.defer_portable_leaves(
                graph,
                library,
                attributes,
                bodies,
                addresses,
                &mut deferred,
            );
        }
        deferred
    }

    fn intrinsic_callers(
        &self,
        library: &linkage::Library,
        bodies: &HashMap<DefId, BodyFlavor>,
    ) -> HashSet<DefId> {
        let mut work: Vec<_> = library
            .imports
            .keys()
            .copied()
            .filter(|def| {
                library
                    .names
                    .get(def)
                    .is_some_and(|name| linkage::unlowered_backend_intrinsic(name))
            })
            .collect();
        if work.is_empty() {
            return HashSet::default();
        }
        let mut callers = HashMap::<DefId, Vec<DefId>>::default();
        for function in &self.functions {
            for &(_, link) in self.export_body_links(function.facts) {
                let callee = match link {
                    NodeLink::Direct(def) => def,
                    NodeLink::Callable(ty)
                    | NodeLink::BoundCallable(ty)
                    | NodeLink::ClosurePointer(ty) => {
                        let Shape::Item(def, ..) = self.types.get(self.types.callable_leaf(ty))
                        else {
                            continue;
                        };
                        def
                    }
                    _ => continue,
                };
                let owners = callers.entry(callee).or_default();
                if owners.last() != Some(&function.def) {
                    owners.push(function.def);
                }
            }
        }
        let mut deferred = HashSet::default();
        while let Some(callee) = work.pop() {
            for caller in callers.remove(&callee).into_iter().flatten() {
                if deferred.insert(caller) {
                    work.push(caller);
                }
            }
        }
        deferred.retain(|def| bodies.get(def).is_some_and(|flavor| flavor.generic));
        deferred
    }

    fn plan_value_closure(
        &self,
        graph: &Graph,
        def: DefId,
        next: usize,
        (closures, children, pending): (
            &HashMap<DefId, super::closure::ClosureOwner>,
            &mut super::closure::ClosureChildren,
            &mut Vec<DefId>,
        ),
        (exports, bodies, native): (
            &mut Exports,
            &mut HashMap<DefId, BodyFlavor>,
            &mut Vec<DefId>,
        ),
    ) -> Result<()> {
        if !closures.contains_key(&def) {
            return Err(Error::new(
                FileId::new(0),
                0,
                "constant closure has no metadata lexical owner",
            )
            .into());
        }
        if bodies.get(&def).is_some_and(|flavor| flavor.has_code()) {
            return Ok(());
        }
        if exports.ordinal(def).is_none() {
            let mut owner = def;
            while exports.ordinal(owner).is_none()
                && let Some(closure) = closures.get(&owner)
            {
                pending.push(owner);
                owner = closure.declaration;
            }
            exports.reference(graph, owner);
            while let Some(child) = pending.pop() {
                super::closure::publish_children((graph, self), exports, bodies, &[child], false);
            }
        }
        pending.push(def);
        while let Some(def) = pending.pop() {
            let visited = exports
                .ordinal(def)
                .is_some_and(|ordinal| (ordinal as usize) < next);
            let needs_code = bodies.get(&def).is_none_or(|flavor| !flavor.has_code());
            super::closure::publish_children((graph, self), exports, bodies, &[def], true);
            if visited && needs_code {
                self.plan_body_dependencies(
                    graph,
                    self.closure_body(def)
                        .ok_or(Missing("checked closure body"))?
                        .facts,
                    exports,
                    native,
                );
                if let Some(nested) = children.remove(&def) {
                    pending.extend(nested.into_iter().rev());
                }
            }
        }
        Ok(())
    }

    fn plan_implementation(
        &self,
        graph: &Graph,
        index: u32,
        exports: &mut Exports,
        native: &mut Vec<DefId>,
    ) {
        let implementation = self.traits.implementations[index as usize];
        exports.reference(graph, implementation.application.definition);
        exports.reference(graph, implementation.owner);
        if let Some(parent) = self.traits.specialization_parent(implementation.owner) {
            exports.reference(graph, parent.owner);
        }
        if let Some(results) = &self.traits.results {
            for &(member, definition) in results.members(implementation.owner) {
                exports.reference(graph, member);
                exports.reference(graph, definition);
            }
        }
        let (first, end) = implementation.methods;
        if let Some(constants) = &self.traits.constants {
            for choice in constants.implementations(implementation.owner) {
                exports.reference(graph, choice.selected);
            }
        }
        for method in &self.traits.methods[first as usize..end as usize] {
            if method.declaration != method.selected
                && exports.reference(graph, method.selected).krate == 0
                && !self.templates.contains_key(&method.selected)
            {
                native.push(method.selected);
            }
        }
    }

    fn plan_body_dependencies(
        &self,
        graph: &Graph,
        facts: u32,
        exports: &mut Exports,
        native: &mut Vec<DefId>,
    ) {
        if !self.aggregates.destructors.is_empty() {
            let start = self.body_facts[facts as usize].operations as usize;
            let end = self.body_facts[facts as usize + 1].operations as usize;
            for &(site, operation) in &self.operations[start..end] {
                if matches!(operation, Operation::Aggregate(AggregateOp::Constructor(_)))
                    && let Some(ty) = self.facts[site.file.index()][site.node.index()]
                    && let Shape::Aggregate(def, ..) = self.types.get(ty)
                {
                    // A literal has no constructor call to publish its type
                    // and the destructors needed by its eventual cleanup.
                    exports.reference(graph, def);
                }
            }
        }
        for &(site, link) in self.export_body_links(facts) {
            if (graph.source_options.bodies.portable
                || graph.source_options.bodies.provided_methods)
                && matches!(link, NodeLink::Binding(_) | NodeLink::Data(_))
                && let Some(ty) = self.facts[site.file.index()][site.node.index()]
                && let Shape::Aggregate(def, ..) = self.types.get(ty)
            {
                // The portable body can name a private nominal through a
                // place even when the type is absent from its signature.
                exports.reference(graph, def);
            }
            let target = match link {
                NodeLink::Direct(def) | NodeLink::Data(def) => def,
                NodeLink::Binding(def)
                    if matches!(graph.def(def).kind, Kind::Const | Kind::Static) =>
                {
                    def
                }
                NodeLink::Binding(def)
                    if (graph.source_options.bodies.portable
                        || graph.source_options.bodies.provided_methods)
                        && graph.def(def).kind == Kind::Function
                        && self.function_body(def).is_some() =>
                {
                    def
                }
                NodeLink::Callable(ty)
                | NodeLink::BoundCallable(ty)
                | NodeLink::ClosurePointer(ty) => {
                    let Shape::Item(def, signature, ..) =
                        self.types.get(self.types.callable_leaf(ty))
                    else {
                        continue;
                    };
                    if graph.source_intrinsic(def)
                        == Some(crate::names::source_bindings::SourceIntrinsic::ConstEvalSelect)
                    {
                        self.plan_selected_callbacks(graph, signature, exports, native);
                    }
                    def
                }
                _ => continue,
            };
            let kind = graph.def(target).kind;
            if kind == Kind::Const
                && let Some((declared, dispatch)) = self
                    .traits
                    .constants
                    .as_ref()
                    .and_then(|facts| facts.use_at(site))
            {
                exports.reference(graph, declared.declaration);
                if let Some(dispatch) = dispatch {
                    exports.reference(graph, dispatch.selected.declaration);
                }
                continue;
            }
            let reference = exports.reference(graph, target);
            if reference.krate == 0
                && (kind == Kind::Static
                    || kind == Kind::Function
                        && !self.templates.contains_key(&target)
                        && !graph
                            .source_intrinsic(target)
                            .is_some_and(crate::names::source_bindings::SourceIntrinsic::direct))
            {
                native.push(target);
            }
        }
    }

    fn plan_selected_callbacks(
        &self,
        graph: &Graph,
        signature: TypeId,
        exports: &mut Exports,
        native: &mut Vec<DefId>,
    ) {
        let Shape::Function { parameters, .. } = self.types.get(signature) else {
            unreachable!()
        };
        for &callback in &self.types.lists.get(parameters)[1..] {
            if let Shape::Item(def, ..) = self.types.get(callback) {
                let reference = exports.reference(graph, def);
                if reference.krate == 0
                    && !graph.source_options.bodies.portable
                    && !self.templates.contains_key(&def)
                {
                    native.push(def);
                }
            }
        }
    }

    fn plan_bound_traits(&self, graph: &Graph, def: DefId, exports: &mut Exports) {
        for &(_, parent) in self.traits.supertraits.get(&def).into_iter().flatten() {
            exports.reference(graph, parent.definition);
        }
        let predicates = self
            .contracts
            .signatures
            .get(&def)
            .map(|frame| frame.predicates.as_slice())
            .or_else(|| {
                self.contracts
                    .nominals
                    .get(&def)
                    .map(|frame| frame.declared.as_slice())
            })
            .or_else(|| self.associated.predicates.get(&def).map(Vec::as_slice))
            .unwrap_or_default();
        let results = self.traits.results.as_ref();
        let result_bounds = results.map_or(&[][..], |results| results.written_contract(def));
        let family_bounds = results
            .and_then(|results| results.families.as_ref())
            .and_then(|families| families.members.get(&def))
            .map_or(&[][..], |family| family.predicates.as_slice());
        let opaque_bounds = self.opaque_returns.iter().flat_map(|returns| {
            returns
                .indices(def)
                .flat_map(|index| returns.declarations[index as usize].bounds.iter())
        });
        for &(_, predicate) in predicates
            .iter()
            .chain(result_bounds)
            .chain(family_bounds)
            .chain(opaque_bounds)
        {
            let predicate = match predicate {
                regions::Predicate::ForAll(id) => self.quantified(id).predicate,
                _ => predicate,
            };
            match predicate {
                regions::Predicate::Trait(goal) => {
                    exports.reference(graph, goal.definition);
                }
                regions::Predicate::ProjectionEq(left, _)
                    if let Shape::Projection(member, ..) = self.types.get(left) =>
                {
                    exports.reference(graph, self.types.declaring_trait(member));
                }
                _ => {}
            }
        }
    }

    fn plan_type_dependencies(
        &self,
        graph: &Graph,
        def: DefId,
        exports: &mut Exports,
        types: &mut TypeEncoder,
        native: &mut Vec<DefId>,
    ) {
        let Some(mut ty) = self.definitions[def.index()] else {
            return;
        };
        let start = types.types.len();
        if let Some(returns) = &self.opaque_returns {
            for hidden in returns
                .indices(def)
                .filter_map(|index| returns.declarations[index as usize].hidden)
                .chain(returns.compound_result(def))
            {
                types.index(&self.types, hidden);
            }
            // A hidden function item needs its native body even though its value has no storage.
            for &hidden in &types.types[start..] {
                if let Shape::Item(target, ..) = self.types.get(hidden)
                    && graph.def(target).kind == Kind::Function
                    && exports.reference(graph, target).krate == 0
                    && !self.templates.contains_key(&target)
                {
                    native.push(target);
                }
            }
        }
        if let Shape::Item(_, signature, ..) = self.types.get(ty) {
            ty = signature;
        }
        types.index(&self.types, ty);
        if matches!(graph.def(def).kind, Kind::Struct | Kind::Enum)
            && let Shape::Aggregate(_, nominal, ..) = self.types.get(ty)
        {
            for variant in self.aggregates.variants(nominal) {
                for field in self.aggregates.fields(variant) {
                    types.index(&self.types, field.ty);
                }
            }
            if let Some(&method) = self.aggregates.destructors.get(&nominal)
                && exports.reference(graph, method).krate == 0
                && !self.templates.contains_key(&method)
            {
                native.push(method);
            }
        }
        if let Some(template) = self.templates.get(&def) {
            for &ty in &template.types {
                types.index(&self.types, ty);
            }
        }
        types.reference_declarations(graph, &self.types, start, exports);
    }

    pub(super) fn export_body_links(&self, facts: u32) -> &[(Site, NodeLink)] {
        let facts = facts as usize;
        let first = self.body_facts[facts].links as usize;
        let end = self.body_facts[facts + 1].links as usize;
        &self.links[first..end]
    }
}

pub(super) fn write_links(
    graph: &Graph,
    crate_data: &TypedCrate,
    (def, mut call_value): (DefId, impl FnMut(Site) -> WireResult<u32>),
    generated: &super::resumable::GeneratedBlockExports,
    types: &mut TypeEncoder,
    exports: &mut Exports,
    out: &mut Writer,
) -> WireResult<()> {
    let count_index = out.0.len();
    out.word(0);
    let links = out;
    let mut count = 0u32;
    let author = generated
        .blocks
        .get(&def)
        .filter(|block| block.capture_projections.is_some())
        .map_or(def, |block| block.owner);
    if let Some(children) = generated.children.get(&author) {
        for child in children {
            links.byte(6);
            links.word(types.index(&crate_data.types, generated.blocks[child].frame));
            count += 1;
        }
    }
    // Only bound calls refer to a particular CFG value. Direct callees
    // remain in the enclosing function's shared inventory.
    let source_links = crate_data.function_body(author).map_or_else(
        || {
            generated
                .bound_links
                .get(&def)
                .map_or(&[][..], Vec::as_slice)
        },
        |function| crate_data.export_body_links(function.facts),
    );
    for &(site, link) in source_links {
        match link {
            NodeLink::Data(_)
                if crate_data
                    .traits
                    .constants
                    .as_ref()
                    .is_some_and(|facts| facts.contains_use(site)) =>
            {
                continue;
            }
            NodeLink::Direct(target) | NodeLink::Data(target) => {
                links.byte(u8::from(!matches!(link, NodeLink::Direct(_))));
                exports.reference(graph, target).write(links);
            }
            NodeLink::Callable(ty) | NodeLink::ClosurePointer(ty) => {
                links.byte(if matches!(link, NodeLink::Callable(_)) {
                    2
                } else {
                    4
                });
                links.word(types.index(&crate_data.types, ty));
            }
            NodeLink::BoundCallable(ty) => {
                if let Some(&frame) = crate_data
                    .generated_bound_calls
                    .as_ref()
                    .and_then(|calls| calls.get(&site))
                    && frame != def
                    && generated.blocks.contains_key(&frame)
                {
                    continue;
                }
                let &(_, borrow) = crate_data
                    .bound_call_receivers
                    .as_ref()
                    .and_then(|calls| calls.get(&site))
                    .ok_or("metadata bound call has no receiver facts")?;
                links.byte(3);
                links.word(types.index(&crate_data.types, ty));
                links.word(call_value(site)?);
                links.byte(borrow.is_some().into());
            }
            NodeLink::Closure(id) => {
                let closure = crate_data
                    .closure_body(id.symbol())
                    .ok_or("metadata closure has no checked body")?;
                let ty = crate_data.facts[closure.source.file.index()][closure.source.node.index()]
                    .ok_or("metadata closure has no checked type")?;
                if !matches!(crate_data.types.get(ty), Shape::Closure(found, ..) if found == id) {
                    return Err("metadata closure type disagrees with its identity");
                }
                links.byte(2);
                links.word(types.index(&crate_data.types, ty));
            }
            NodeLink::ObjectConversion(inputs) => {
                let &[from, to] = crate_data.types.lists.get(inputs) else {
                    unreachable!()
                };
                links.byte(5);
                links.word(types.index(&crate_data.types, from));
                links.word(types.index(&crate_data.types, to));
            }
            NodeLink::Binding(_) | NodeLink::Control(_) | NodeLink::InlineConstant(_) => continue,
            NodeLink::ImportedConstant(_) => {
                return Err("callable dependencies are outside the metadata profile");
            }
        }
        count += 1;
    }
    links.0[count_index..count_index + 4].copy_from_slice(&count.to_le_bytes());
    Ok(())
}

pub(super) fn read_links(
    typed: &mut TypedCrate,
    input: &mut DeclarationReader<'_, '_>,
) -> WireResult<ir::BodyDependencies> {
    let start = wire_index(typed.imported_links.len())?;
    let mut bound_calls = Vec::new();
    let mut frames = Vec::new();
    let count = input.row.count(5)?;
    for _ in 0..count {
        let link = match input.row.byte()? {
            kind @ (0 | 1) => {
                let item = ItemRef::read(&mut input.row)?;
                let def = input.item(item)?;
                input.work.demand(def);
                if kind == 0 {
                    NodeLink::Direct(def)
                } else {
                    NodeLink::Data(def)
                }
            }
            2 => NodeLink::Callable(input.ty(typed)?),
            3 => {
                let subject = input.ty(typed)?;
                let value = input.row.word()?;
                let borrowed = input.row.boolean()?;
                bound_calls.push((
                    wire_index(typed.imported_links.len())?,
                    ir::MetadataCall { value, borrowed },
                ));
                NodeLink::BoundCallable(subject)
            }
            4 => NodeLink::ClosurePointer(input.ty(typed)?),
            5 => {
                let from = input.ty(typed)?;
                let to = input.ty(typed)?;
                if !matches!(
                    typed.types.get(to),
                    Shape::Object(..) | Shape::Parameter(..) | Shape::Projection(..)
                ) {
                    return Err("invalid metadata object conversion target");
                }
                NodeLink::ObjectConversion(typed.types.lists.intern(&[from, to]))
            }
            6 => {
                frames.push(input.ty(typed)?);
                continue;
            }
            _ => return Err("invalid metadata body dependency"),
        };
        typed.imported_links.push((input.source, link));
    }
    Ok(ir::BodyDependencies {
        links: (start, wire_index(typed.imported_links.len())?),
        bound_calls,
        frames,
    })
}

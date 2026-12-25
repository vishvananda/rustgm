mod associated;
mod bodies;
mod cache;
mod closure;
mod generics;
mod implementations;
mod import;
mod inherent;
mod inline;
mod nominal;
mod objects;
mod results;
mod resumable;
mod return_frames;
mod traits;
mod types;
mod values;

// A one-byte foreign-static frame is distinct from scalar data and the
// 0/1 flag preceding a defined aggregate static's optional value graph.
const SAFE_STATIC_IMPORT: u8 = 2;
const UNSAFE_STATIC_IMPORT: u8 = 3;
const SAFE_WEAK_STATIC_IMPORT: u8 = 4;
const UNSAFE_WEAK_STATIC_IMPORT: u8 = 5;

use crate::names::metadata::wire_index;
pub(super) use bodies::ExportPlan;
use bodies::ExportTraits;

use super::{
    AggregateOp, Checker, ClosureId, DefId, Error, FileId, Graph, HashMap, HashSet,
    LibraryIdentity, Missing, Namespace, NodeLink, NonZeroU32, Operation, Region, Result, Site,
    Target, TypeId, TypedCrate, Types, aggregates, attributes, constants, declarations, instances,
    ir, layout, linkage, regions, site_key, store, terms,
};
use crate::names::Kind;
use crate::names::metadata::{
    Exports, MetadataCapabilities, MetadataOutput, Reader, WRAPPING_BODY, WireResult, Writer,
};
pub(super) use associated::{read_constant_operand, write_constant_operand};
pub(super) use import::{DeclarationReader, ImportWork};
pub(super) use inline::{ImportedInline, InlinePayload, InlinePublication};
use regions::{Capability, CapabilityCause};
pub(super) use resumable::GeneratedBlockExport;
use store::{List, Shape};
pub(super) use types::TypeEncoder;
pub(super) use types::{
    read_region as read_template_region, write_type_region as write_template_region,
};
pub(super) use values::ValueGraph;

struct SpecializationSymbol<'a> {
    spelling: &'a str,
    crate_relative: bool,
}

pub(super) struct MetadataWriter<'a> {
    plan: ExportPlan,
    types: TypeEncoder,
    bodies: Writer,
    body_count: usize,
    inline_rows: Writer,
    failure: Option<&'static str>,
    identity: &'a LibraryIdentity,
    library: &'a linkage::Library,
}

impl<'a> MetadataWriter<'a> {
    pub(super) fn new(
        mut plan: ExportPlan,
        identity: &'a LibraryIdentity,
        library: &'a linkage::Library,
    ) -> Self {
        let types = std::mem::take(&mut plan.types);
        Self {
            plan,
            identity,
            library,
            types,
            bodies: Writer::default(),
            body_count: 0,
            inline_rows: Writer::default(),
            failure: None,
        }
    }

    pub(super) fn capture(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        def: DefId,
        call_value: impl FnMut(Site) -> WireResult<u32>,
        write: impl FnOnce(
            &mut TypeEncoder,
            &mut Exports,
            &InlinePublication,
            &mut Writer,
        ) -> WireResult<()>,
    ) {
        let Some(flavor) = self.plan.bodies.get(&def).copied() else {
            return;
        };
        if self.failure.is_some() {
            return;
        }
        let ordinal = self.plan.exports.reference(graph, def).ordinal;
        let result = self.bodies.row(|row| {
            row.word(ordinal);
            let wraps = flavor.generic && typed.exports_wrapping_body(graph, def);
            row.byte(flavor.flags() | if wraps { WRAPPING_BODY } else { 0 });
            if !flavor.initializer() {
                bodies::write_links(
                    graph,
                    typed,
                    (def, call_value),
                    &self.plan.generated_blocks,
                    &mut self.types,
                    &mut self.plan.exports,
                    row,
                )?;
            }
            write(
                &mut self.types,
                &mut self.plan.exports,
                &self.plan.inline,
                row,
            )
        });
        self.failure = result
            .and_then(|()| {
                check_contract_bytes(graph, &self.bodies, &self.inline_rows, &self.plan.exports)
            })
            .err();
        self.body_count += 1;
    }

    pub(super) fn captures(&self, def: DefId) -> bool {
        self.plan
            .bodies
            .get(&def)
            .is_some_and(|flavor| flavor.has_code())
    }

    pub(super) fn initializer_entries(&self) -> &[usize] {
        &self.plan.initializers
    }

    pub(super) fn generated_block_entries(&self) -> Vec<GeneratedBlockExport> {
        if self.plan.generated_blocks.blocks.is_empty() {
            return Vec::new();
        }
        self.plan
            .exports
            .definitions
            .iter()
            .filter_map(|def| {
                self.plan
                    .generated_blocks
                    .blocks
                    .get(def)
                    .copied()
                    .filter(|_| self.captures(*def))
            })
            .collect()
    }

    pub(super) fn finish(
        mut self,
        graph: &Graph,
        typed: &TypedCrate,
    ) -> WireResult<MetadataOutput> {
        if let Some(failure) = self.failure {
            return Err(failure);
        }
        let capabilities = MetadataCapabilities::from_options(&graph.source_options);
        let exports = &mut self.plan.exports;
        let encoder = &mut self.types;
        let mut impl_rows = Writer::default();
        typed.write_implementations(
            graph,
            &self.plan.traits,
            capabilities,
            exports,
            encoder,
            &mut impl_rows,
        )?;
        let mut definitions = Writer::default();
        let mut index = 0;
        let crate_prefix = self
            .identity
            .prefix()
            .strip_suffix("internal$")
            .ok_or("invalid internal symbol prefix")?;
        encoder.reference_declarations(graph, &typed.types, 0, exports);
        let mut seen_types = encoder.types.len();
        while let Some(&def) = exports.definitions.get(index) {
            definitions.row(|row| {
                if let Some(&owner) = self.plan.closures.get(&def) {
                    let blocks = &self.plan.generated_blocks;
                    let capture = |frame: Option<DefId>| {
                        frame
                            .map(|def| {
                                let projections = blocks
                                    .blocks
                                    .get(&def)
                                    .and_then(|block| block.capture_projections)
                                    .ok_or("missing closure frame capture projections")?;
                                Ok::<_, &'static str>((def, projections))
                            })
                            .transpose()
                    };
                    let frames = blocks
                        .closure_frames
                        .get(&def)
                        .filter(|frames| {
                            frames
                                .iter()
                                .flatten()
                                .all(|frame| self.plan.bodies.contains_key(frame))
                        })
                        .map(|&[first, second]| -> WireResult<_> {
                            Ok([capture(first)?, capture(second)?])
                        })
                        .transpose()?;
                    return typed.write_closure_declaration(
                        def,
                        owner,
                        (graph, &self.plan.inline, frames),
                        exports,
                        encoder,
                        row,
                    );
                }
                if let Some(block) = self.plan.generated_blocks.blocks.get(&def) {
                    if !self.plan.bodies.contains_key(&def) {
                        return Err("metadata async block is missing its authored body");
                    }
                    let kind = if block.capture_projections.is_some() {
                        Kind::AsyncBlock
                    } else {
                        graph.def(def).kind
                    };
                    exports.write_generated_block_header(kind, row)?;
                    row.word(
                        exports
                            .ordinal(block.owner)
                            .ok_or("missing metadata async block owner")?,
                    );
                    row.word(encoder.index(&typed.types, block.frame));
                    row.word(encoder.index(&typed.types, block.signature));
                    return Ok(());
                }
                let portable = self.plan.bodies.get(&def).is_some_and(|body| body.generic);
                let templated = portable || typed.traits.method_traits.contains_key(&def);
                let native = self.library.names.get(&def).map(Box::as_ref);
                let intrinsic = graph
                    .source_intrinsic(def)
                    .is_some_and(super::super::source_bindings::SourceIntrinsic::direct)
                    || graph.role(crate::names::source_bindings::Role::AsyncDropInPlace)
                        == Some(def);
                let symbol = if intrinsic {
                    Some("")
                } else if templated {
                    // Portable code can accompany an ordinary native body.
                    // A published value can refer to that body's address.
                    if self.plan.concrete_overrides.contains(&def)
                        || graph.source_options.bodies.portable
                            && (graph.source_provider()
                                || !typed.templates.contains_key(&def)
                                    && self.plan.native.binary_search(&def).is_ok())
                    {
                        native.or(Some(""))
                    } else {
                        Some("")
                    }
                } else {
                    native
                };
                let specialization = native
                    .filter(|_| portable && !intrinsic && symbol.is_none_or(str::is_empty))
                    .map(|name| {
                        let relative = name.strip_prefix(crate_prefix);
                        SpecializationSymbol {
                            spelling: relative.unwrap_or(name),
                            crate_relative: relative.is_some(),
                        }
                    });
                exports.write_header(graph, def, symbol, crate_prefix, row)?;
                typed.write_declaration(
                    graph,
                    def,
                    (
                        &self.plan.traits,
                        &self.plan.values,
                        portable,
                        specialization,
                        self.library.static_imports.get(&def).copied(),
                        self.library
                            .imports
                            .get(&def)
                            .is_some_and(|import| import.abi.is_ffi_unwind()),
                    ),
                    exports,
                    encoder,
                    row,
                )
            })?;
            encoder.reference_declarations(graph, &typed.types, seen_types, exports);
            seen_types = encoder.types.len();
            index += 1;
        }
        for (ordinal, def) in exports.definitions.iter().enumerate() {
            if let Some(flavor) = self
                .plan
                .bodies
                .get(def)
                .filter(|flavor| !flavor.has_code())
            {
                self.bodies.row(|row| {
                    row.count(ordinal)?;
                    row.byte(flavor.flags());
                    Ok(())
                })?;
                self.body_count += 1;
            }
        }
        check_contract_bytes(graph, &self.bodies, &self.inline_rows, exports)?;
        let mut output = MetadataOutput::new(
            self.identity.crate_identity(),
            graph.metadata.as_deref(),
            capabilities,
        )?;
        output.tail.count(index)?;
        output.privacy = std::mem::take(&mut exports.privacy);
        output.privacy.constants = self.plan.traits.record_hidden_constants(graph, exports);
        output.append_section(definitions);
        exports.write_bindings(graph, &mut output.tail)?;
        encoder.write(graph, typed, capabilities, exports, &mut output.tail)?;
        output.templates(
            self.body_count,
            self.bodies,
            self.plan.inline.entries().len(),
            self.inline_rows,
            exports.proofs.take(),
        )?;
        output.append_section(impl_rows);
        let mut slice_methods: Vec<_> = graph
            .role(crate::names::source_bindings::Role::SliceLen)
            .and_then(|head| self.plan.traits.inherent_methods.get(&head))
            .into_iter()
            .flatten()
            .map(|(member, _)| {
                exports
                    .ordinal(member.def)
                    .ok_or("missing exported slice method")
            })
            .collect::<WireResult<_>>()?;
        slice_methods.sort_unstable();
        let source_ordinals = graph.has_source_sysroot()
            || graph.source_options.bodies.portable
            || self.plan.bodies.values().any(|body| body.generic);
        exports.write_source_roles(
            graph,
            &slice_methods,
            source_ordinals.then_some(&self.plan.concrete_overrides),
            capabilities.indexed,
            &mut output.tail,
        )?;
        output.write_edition(graph.edition());
        if graph.source_options.unwind {
            output.write_unwind_profile(typed.body_features.requires_unwind);
        }
        debug_assert_eq!(index, exports.definitions.len());
        output.seal_directory()?;
        Ok(output)
    }
}

fn check_contract_bytes(
    graph: &Graph,
    bodies: &Writer,
    inline: &Writer,
    exports: &Exports,
) -> WireResult<()> {
    let limits = graph.source_options.contract_limits;
    // Preserve the contract budget in unpooled wire bytes.
    let bytes = bodies.0.len() as u64
        + inline.0.len() as u64
        + exports
            .proofs
            .as_ref()
            .map_or(0, super::super::metadata::Proofs::attempted);
    if [limits.attempted, limits.retained]
        .into_iter()
        .flatten()
        .any(|limit| bytes > u64::from(limit))
    {
        return Err("source contract work or retention exceeds its input-graph bound");
    }
    Ok(())
}

impl TypedCrate {
    fn exported_type(&self, site: Site) -> super::FactResult<TypeId> {
        self.facts
            .get(site.file.index())
            .and_then(|facts| facts.get(site.node.index()))
            .copied()
            .flatten()
            .ok_or(Missing("exported expression type"))
    }

    fn write_declaration(
        &self,
        graph: &Graph,
        def: DefId,
        (traits, values, portable, specialization, foreign_static, foreign_unwind): (
            &ExportTraits,
            &values::NamedValues,
            bool,
            Option<SpecializationSymbol<'_>>,
            Option<linkage::StaticImport>,
            bool,
        ),
        exports: &mut Exports,
        encoder: &mut TypeEncoder,
        out: &mut Writer,
    ) -> WireResult<()> {
        let kind = graph.def(def).kind;
        if kind == Kind::Macro {
            return graph
                .expansion
                .as_ref()
                .ok_or("missing expansion state")?
                .write_macro(graph, def, exports, out);
        }
        if kind == Kind::SelfType && traits.inherent_owners.contains(&def) {
            return self.write_inherent_owner_frame(graph, def, exports, encoder, out);
        }
        if kind == Kind::Module
            && graph.source_provider()
            && graph.source_inherent_root() == Some(def)
        {
            self.write_source_root_members(graph, def, traits, exports, encoder, out)?;
        } else if kind == Kind::Module
            && def == exports.definitions[0]
            && !traits.foreign_methods.is_empty()
        {
            self.write_foreign_inherent_members(graph, traits, exports, encoder, out)?;
        }
        if matches!(kind, Kind::Module | Kind::Generic | Kind::SelfType) {
            return Ok(());
        }
        if kind == Kind::TraitAlias {
            return self.write_trait_alias(graph, def, exports, encoder, out);
        }
        if kind == Kind::Trait {
            self.write_trait(graph, def, traits, exports, encoder, out)?;
            if traits.inherent_methods.contains_key(&def) {
                self.write_inherent_methods(graph, def, traits, exports, encoder, out)?;
            }
            return Ok(());
        }
        let ty = self.definitions[def.index()].ok_or("export has no checked type")?;
        let written = match self.types.get(ty) {
            Shape::Item(_, signature, ..) => signature,
            _ => ty,
        };
        out.word(encoder.index(&self.types, written));
        if kind == Kind::Alias {
            out.word(self.contracts.arities.get(&def).copied().unwrap_or(0));
        }
        if kind == Kind::Alias || has_nominal_frame(&self.types, kind, written) {
            self.write_generic_frame(graph, def, exports, encoder, out)?;
        }
        if kind == Kind::Function {
            self.write_function_frame(
                graph,
                def,
                (portable, specialization, foreign_unwind),
                exports,
                encoder,
                out,
            )?;
            if graph.role(crate::names::source_bindings::Role::SliceLen) == Some(def) {
                self.write_inherent_methods(graph, def, traits, exports, encoder, out)?;
            }
        }
        match kind {
            Kind::Alias => self.write_result_frame(graph, def, traits, exports, encoder, out)?,
            Kind::Function | Kind::Constructor | Kind::Variant | Kind::ForeignType => {}
            Kind::Const => {
                if self.write_associated_constant(graph, def, exports, out) {
                    return Ok(());
                }
                if is_scalar_value(&self.types, ty) || ty == store::UNIT {
                    let data = self
                        .data
                        .as_ref()
                        .ok_or("export has no evaluated constant")?
                        .named(def)
                        .map_err(|missing| missing.0)?;
                    let bits = match data.value.value {
                        constants::Value::Scalar(bits) => u128::from_ne_bytes(bits),
                        _ if ty == store::UNIT => 0,
                        _ => return Err("export has no evaluated scalar constant"),
                    };
                    out.bits(bits);
                } else {
                    out.0.extend_from_slice(
                        values
                            .get(def)
                            .ok_or("export has no planned constant value graph")?,
                    );
                }
            }
            Kind::Static => {
                if let Some(import) = foreign_static {
                    out.byte(match (import.weak, import.unsafe_) {
                        (false, false) => SAFE_STATIC_IMPORT,
                        (false, true) => UNSAFE_STATIC_IMPORT,
                        (true, false) => SAFE_WEAK_STATIC_IMPORT,
                        (true, true) => UNSAFE_WEAK_STATIC_IMPORT,
                    });
                } else if is_scalar_value(&self.types, ty) {
                    let data = self
                        .data
                        .as_ref()
                        .ok_or("export has no evaluated static")?
                        .named(def)
                        .map_err(|missing| missing.0)?;
                    let constants::Value::Scalar(bits) = data.value.value else {
                        return Err("export has no evaluated scalar static");
                    };
                    out.bits(u128::from_ne_bytes(bits));
                } else if let Some(value) = values.get(def) {
                    out.byte(1);
                    out.0.extend_from_slice(value);
                } else {
                    out.byte(0);
                }
            }
            Kind::Struct | Kind::Enum => {
                self.write_nominal(graph, ty, exports, encoder, out)?;
                let members = traits
                    .inherent_constants
                    .get(&def)
                    .map_or(&[][..], Vec::as_slice);
                let has_methods = traits.inherent_methods.contains_key(&def);
                if !members.is_empty() || has_methods {
                    out.count(members.len())?;
                    for &member in members {
                        exports.reference(graph, member).write(out);
                    }
                }
                if has_methods {
                    self.write_inherent_methods(graph, def, traits, exports, encoder, out)?;
                }
            }
            _ => unreachable!(),
        }
        if let Some(&(_, variant)) = self.aggregates.constructors.get(&def) {
            let nominal = &self.aggregates.nominals
                [self.aggregates.variants[variant as usize].owner as usize];
            out.word(variant - nominal.variants.start);
        }
        if matches!(kind, Kind::Function | Kind::Constructor | Kind::Variant)
            && matches!(self.types.get(written), Shape::Function { .. })
        {
            let contract = self.contracts.signatures.get(&def);
            write_signature(contract, graph, self, exports, encoder, out)?;
        }
        if matches!(kind, Kind::Function | Kind::Alias) {
            self.write_opaque_frame(graph, def, exports, encoder, out)?;
        }
        Ok(())
    }
}

impl<'g> Checker<'g> {
    pub(super) fn import_metadata(&mut self) -> Result<()> {
        let Some(inputs) = self.graph.metadata.as_deref() else {
            return Ok(());
        };
        self.install_metadata(inputs)
            .map_err(|message| Error::new(FileId::new(0), 0, message).into())
    }

    fn install_metadata(&mut self, inputs: &'g crate::names::MetadataInputs) -> WireResult<()> {
        let mut work = ImportWork::new(inputs, self.requests.metadata_self_check);
        if inputs.uses_atomic_builtins() {
            self.reserve_memory_declarations()
                .map_err(|missing| missing.0)?;
        }
        if inputs.uses_result_builtin() {
            self.reserve_library_result().map_err(|missing| missing.0)?;
        }
        if inputs.uses_option_builtin() {
            self.reserve_library_option().map_err(|missing| missing.0)?;
        }
        work.register_builtin_nominals(self.graph, &self.typed);
        if self.requests.metadata_self_check {
            for artifact in inputs.artifacts() {
                for ordinal in 0..artifact.definitions.len() {
                    work.demand(artifact.def(ordinal));
                }
            }
            for &entry in self.graph.foreign_inherent_members() {
                self.load_foreign_inherent_member(&mut work, entry, self.metadata_site())?;
            }
        } else {
            use crate::names::source_bindings::{RangeForm, Role};

            for reference in &self.graph.references {
                match reference.target {
                    Target::Def(def) | Target::Associated(def) | Target::SelfConstructor(def) => {
                        work.demand(def);
                    }
                    Target::PendingExpansion(_) => {}
                }
            }
            if let Some(main) = self.graph.main_binding() {
                work.demand(main);
            }
            if let Some(start) = self.executable_start() {
                work.demand(start);
            }
            if let Some(def) = self.caller_intrinsic
                && self
                    .attributes
                    .as_ref()
                    .is_some_and(|attrs| !attrs.caller_tracking.is_empty())
            {
                work.demand(def);
            }
            if let Some(members) = self
                .graph
                .source_inherent_members
                .as_deref()
                .filter(|members| members.root_used)
            {
                work.demand(members.root);
            }

            let ranges = self.graph.source_range_uses;
            let range_types = RangeForm::ALL
                .into_iter()
                .filter(|form| ranges & form.mask() != 0)
                .map(RangeForm::role);
            for role in [
                (ranges & RangeForm::Inclusive.mask() != 0).then_some(Role::RangeInclusiveNew),
                self.graph.source_slice_method_use.then_some(Role::SliceLen),
                self.graph
                    .syntax_features
                    .async_signatures
                    .then_some(Role::Future),
                self.graph
                    .syntax_features
                    .async_signatures
                    .then_some(Role::FutureOutput),
            ]
            .into_iter()
            .flatten()
            .chain(range_types)
            {
                if let Some(def) = self.graph.role(role) {
                    work.demand(def);
                }
            }
            for def in self.graph.visible_imported_traits() {
                work.demand(def);
            }
        }
        self.finish_imports(&mut work)?;
        self.typed.associated.index_imported_members(0);
        if !inputs.implementations().is_empty()
            || inputs
                .artifacts()
                .iter()
                .any(crate::names::metadata::Artifact::has_templates)
            || self
                .graph
                .role(crate::names::source_bindings::Role::PanicNounwind)
                .is_some()
            || self
                .graph
                .role(crate::names::source_bindings::Role::CStr)
                .is_some()
            || !work.nominal_methods.is_empty()
            || self.graph.imports_primitive_members()
            || !self.graph.foreign_inherent_members().is_empty()
        {
            self.metadata_work = Some(Box::new(work));
        }
        Ok(())
    }

    pub(super) fn verify_metadata(&mut self) -> Result<()> {
        let Some(inputs) = self.graph.metadata.as_ref() else {
            return Ok(());
        };
        let source = self.metadata_site();
        self.verify_imported_impls(source)?;
        self.check_opaque_template_cycles()?;
        let bodies = inputs
            .artifacts()
            .iter()
            .flat_map(|artifact| {
                artifact
                    .body_owners()
                    .filter(|(_, flavor)| flavor.has_code())
                    .map(|(ordinal, _)| artifact.def(ordinal as usize))
            })
            .collect::<Vec<_>>();
        for &def in &bodies {
            self.demand_imported_body(def, source)?;
        }
        let mut inline_ids = Vec::new();
        for (krate, artifact) in inputs.artifacts().iter().enumerate() {
            for ordinal in 0..artifact.inline_count() {
                inline_ids.push(crate::names::metadata::InlineId {
                    krate: u32::try_from(krate)?,
                    ordinal: u32::try_from(ordinal)?,
                });
            }
        }
        for &id in &inline_ids {
            self.demand_imported_inline(id, source)?;
        }
        self.prepare_applications()?;
        // A constant can store the concrete representation of a field
        // written with an associated type. Replay needs the same normalized
        // field types as the producer before it compares child identities.
        let mut products: Vec<_> = self
            .typed
            .imported_value_graphs
            .values()
            .flat_map(values::ValueGraph::product_types)
            .collect();
        products.sort_unstable_by_key(|ty| ty.index());
        products.dedup();
        for ty in products {
            if let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(ty)
                && self.typed.aggregates.nominals[nominal as usize].projected_fields
                && !self.typed.types.has_parameters(ty)
            {
                self.normalize_application_fields(ty, nominal)?;
            }
        }
        let mut values: Vec<_> = self.typed.imported_value_graphs.iter().collect();
        values.sort_unstable_by_key(|(def, _)| **def);
        for (_, values) in values {
            values
                .materialize(&self.typed, &mut constants::ProductStorage::default())
                .map_err(|message| self.error(source, message))?;
        }
        let mut checks = ir::MetadataChecks::new(self.graph, &self.typed);
        for def in bodies {
            self.typed.imported_bodies[&def].verify(&mut checks)?;
        }
        for id in inline_ids {
            self.typed
                .imported_inline
                .as_ref()
                .ok_or(Missing("imported inline"))?[&id]
                .verify(self, source, &mut checks)?;
        }
        Ok(())
    }

    fn finish_imports(&mut self, work: &mut ImportWork<'g>) -> WireResult<()> {
        let source = self.metadata_site();
        let mut deferred = Vec::new();
        let mut projected = Vec::new();
        let mut traits = Vec::new();
        let mut enum_intrinsics = Vec::new();
        while let Some((def, (krate, ordinal))) = work.pop()? {
            let artifact = work.artifact(krate);
            let mut row = artifact.row(&artifact.definitions[ordinal as usize]);
            row.byte()?;
            artifact.name(&mut row)?;
            let mut reader = DeclarationReader {
                row,
                work,
                krate,
                source,
                graph: self.graph,
                const_arguments: None,
            };
            self.read_declaration(def, &mut reader, &mut deferred)?;
            reader.row.finish()?;
            let kind = self.graph.def(def).kind;
            if kind == Kind::Function
                && let Some(head) = work.nominal_methods.receiver(def)
            {
                self.load_nominal_methods(work, head, self.graph.def(def).name, source)?;
            }
            if kind == Kind::Function
                && let Some(operation) = self.graph.source_intrinsic(def)
                && (operation.simd_masked_memory()
                    || operation.atomic().is_some()
                    || operation == crate::names::source_bindings::SourceIntrinsic::ThreeWayCompare)
            {
                let item = self.typed.definitions[def.index()]
                    .ok_or("missing metadata definition type")?;
                let Shape::Item(_, signature, ..) = self.typed.types.get(item) else {
                    unreachable!()
                };
                enum_intrinsics.push((def, signature, operation));
            }
            if kind == Kind::Trait {
                traits.push(def);
            }
            if kind == Kind::Function
                && let Some(ty) = self.typed.definitions[def.index()]
                && let Shape::Item(_, signature, ..) = self.typed.types.get(ty)
                && self.typed.types.contains_projection(signature)
            {
                projected.push((def, signature));
            }
        }
        for (def, signature, operation) in enum_intrinsics {
            self.check_intrinsic_enum(def, signature, operation)?;
        }
        self.finish_const_defaults(work)?;
        self.finish_constant_headers(work)?;
        self.finish_inherent_methods(work)?;
        self.finish_family_frames(work)?;
        self.finish_object_headers(work)?;
        self.finish_opaque_headers(work)?;
        if !traits.is_empty() {
            // Parent declarations were demanded when their edges were read.
            // A completed import can have no edge into this new cohort.
            let admitted: crate::fasthash::HashSet<_> = traits.iter().copied().collect();
            if self
                .supertrait_cycle(traits.into_iter(), |def| admitted.contains(&def))
                .is_some()
            {
                return Err("cycle in metadata supertrait requirements");
            }
        }
        for (def, ty, variant) in deferred {
            self.install_constructor(def, ty, variant)?;
        }
        for (def, signature) in projected {
            self.typed.traits.results.get_or_insert_with(Box::default);
            self.record_projected_signature(def, signature)
                .map_err(|missing| missing.0)?;
        }
        self.finish_generated_contracts(source, work)?;
        Ok(())
    }

    pub(super) fn demand_imported_body(&mut self, def: DefId, site: Site) -> Result<()> {
        if self.typed.imported_bodies.contains_key(&def) {
            return Ok(());
        }
        let async_fn =
            self.typed.async_function(def).is_some() && self.graph.def(def).site.is_none();
        if async_fn {
            self.require_poll_contract(site)?;
        }
        self.with_metadata_templates(site, |checker, work| {
            checker.load_imported_body(def, site, work)
        })
    }

    pub(super) fn demand_imported_declaration(&mut self, def: DefId, site: Site) -> Result<()> {
        self.with_metadata_templates(site, |checker, work| {
            work.demand(def);
            checker.finish_imports(work)
        })
    }

    fn with_metadata_templates(
        &mut self,
        site: Site,
        load: impl FnOnce(&mut Self, &mut ImportWork<'g>) -> WireResult<()>,
    ) -> Result<()> {
        let Some(mut work) = self.metadata_work.take() else {
            return Ok(());
        };
        let first_nominal = self.typed.aggregates.nominals.len();
        let first_type = self.typed.types.shapes.len();
        let first_member = self.typed.associated.members.len();
        let result = load(self, &mut work)
            .map_err(|message| self.error(site, message))
            .and_then(|()| {
                // Const queries can select imported members before local
                // declarations are merged into the sorted inventory.
                self.typed.associated.index_imported_members(first_member);
                if self.status.aggregate_properties_ready {
                    self.complete_caller_location()?;
                }
                if self.status.aggregate_properties_ready
                    && self.typed.aggregates.nominals.len() != first_nominal
                {
                    if self.graph.has_source_sysroot() {
                        self.form_imported_storage(first_nominal)?;
                    }
                    work.layouts.extend_imported(
                        self.graph,
                        &mut self.typed,
                        first_nominal,
                        first_type,
                    )?;
                }
                Ok(())
            });
        self.metadata_work = Some(work);
        result
    }

    fn form_imported_storage(&mut self, first_nominal: usize) -> Result<()> {
        let mut pending: Vec<_> = self.typed.aggregates.nominals[first_nominal..]
            .iter()
            .map(|nominal| nominal.ty)
            .collect();
        let mut seen = HashSet::default();
        while let Some(ty) = pending.pop() {
            if !seen.insert(ty) {
                continue;
            }
            if matches!(self.typed.types.get(ty), Shape::Aggregate(..)) {
                self.prepare_const_value_fields(ty)?;
            }
            let typed = &self.typed;
            pending.extend(
                (0..).map_while(|index| {
                    layout::dependency(&typed.types, &typed.aggregates, ty, index)
                }),
            );
        }
        Ok(())
    }

    fn load_imported_body(
        &mut self,
        def: DefId,
        site: Site,
        work: &mut ImportWork<'g>,
    ) -> WireResult<()> {
        let Some((krate, flavor, row)) = work.body(def)? else {
            return Ok(());
        };
        if !flavor.has_code() {
            return Err("metadata closure is missing a callable body");
        }
        if flavor.wraps {
            self.typed.set_body_wraps(def);
        }
        let mut reader = DeclarationReader {
            row,
            work,
            krate,
            source: site,
            graph: self.graph,
            const_arguments: None,
        };
        let dependencies = if flavor.initializer() {
            ir::BodyDependencies {
                links: (0, 0),
                bound_calls: Vec::new(),
                frames: Vec::new(),
            }
        } else {
            bodies::read_links(&mut self.typed, &mut reader)?
        };
        let mut body =
            ir::ImportedBody::read(&mut self.typed, def, flavor, dependencies, &mut reader)?;
        reader.row.finish()?;
        self.finish_imports(work)?;
        body.resolve_aggregates(&self.typed)?;
        let mut author = def;
        if flavor.resumable() {
            let frame = if flavor.generated_block() {
                let &(owner, frame) = work
                    .generated_blocks
                    .as_ref()
                    .and_then(|blocks| blocks.get(&def))
                    .ok_or("missing metadata generated block identity")?;
                if self.typed.frame_owner(frame) == Some(owner) {
                    if self
                        .typed
                        .imported_async_closure_frame(frame)
                        .is_none_or(|(resume, _)| resume != def)
                    {
                        return Err("invalid metadata async closure frame owner");
                    }
                    author = owner;
                }
                Some(frame)
            } else {
                None
            };
            body.validate_frame(self.graph, &self.typed, frame)?;
        }
        self.load_authored_blocks((def, author), site, &body, work)?;
        self.typed.charge_template_storage(body.storage())?;
        self.typed
            .imported_bodies
            .insert(def, std::sync::Arc::new(body));
        Ok(())
    }

    fn load_authored_blocks(
        &mut self,
        (def, author): (DefId, DefId),
        site: Site,
        body: &ir::ImportedBody,
        work: &mut ImportWork<'g>,
    ) -> WireResult<()> {
        if body.authored_frames().is_empty() {
            if work.generated_blocks.is_some() && self.graph.def(author).kind == Kind::Function {
                body.validate_frame_constructors(self.graph, &self.typed, &HashMap::default())?;
            }
            return Ok(());
        }
        if self.graph.def(author).kind != Kind::Function {
            return Err("invalid metadata generated block container");
        }
        let mut children = HashMap::default();
        let mut roots = Vec::new();
        for &frame in body.authored_frames() {
            let owner = self
                .typed
                .frame_owner(frame)
                .ok_or("invalid metadata generated block dependency")?;
            if work
                .generated_blocks
                .as_ref()
                .and_then(|blocks| blocks.get(&owner))
                != Some(&(author, frame))
                || children.contains_key(&owner)
            {
                return Err("invalid metadata generated block ownership");
            }
            if !self.typed.imported_bodies.contains_key(&owner) {
                self.load_imported_body(owner, site, work)?;
            }
            self.typed.imported_bodies[&owner].validate_frame_constructors(
                self.graph,
                &self.typed,
                &children,
            )?;
            children.insert(owner, frame);
            roots.push(frame);
            roots.extend_from_slice(&self.typed.templates[&owner].types);
        }
        body.validate_frame_constructors(self.graph, &self.typed, &children)?;
        let template = self
            .typed
            .templates
            .get_mut(&def)
            .ok_or("metadata generated block owner is not portable")?;
        let mut seen: crate::fasthash::HashSet<_> = template.types.iter().copied().collect();
        template
            .types
            .extend(roots.into_iter().filter(|ty| seen.insert(*ty)));
        Ok(())
    }

    fn read_declaration(
        &mut self,
        def: DefId,
        input: &mut DeclarationReader<'_, '_>,
        deferred: &mut Vec<(DefId, TypeId, u32)>,
    ) -> WireResult<()> {
        let kind = self.graph.def(def).kind;
        if kind == Kind::Macro {
            crate::names::metadata::MacroFrame::read(
                &mut input.row,
                input.work.artifact(input.krate),
            )?;
            return Ok(());
        }
        if kind == Kind::SelfType && !input.row.finished() {
            return self.read_inherent_owner_frame(def, input);
        }
        let artifact = input.work.artifact(input.krate);
        if kind == Kind::Module
            && !input.row.finished()
            && artifact.is_source_provider()
            && def == artifact.def(0)
        {
            self.read_inherent_methods(def, input)?;
            artifact.finish_source_root(&mut input.row, self.graph)?;
        } else if kind == Kind::Module && def == artifact.def(0) {
            crate::names::metadata::Artifact::finish_foreign_inherent_root(&mut input.row)?;
        }
        if matches!(kind, Kind::Module | Kind::Generic | Kind::SelfType) {
            return Ok(());
        }
        if kind == Kind::TraitAlias {
            return self.read_trait_alias(def, input);
        }
        if kind == Kind::Trait {
            self.read_trait(def, input)?;
            // Portable libraries can publish methods from `impl dyn Trait`
            // on the principal trait, just as source providers do.
            if !input.row.finished()
                && (artifact.is_source_provider() || artifact.portable_bodies())
            {
                self.read_inherent_methods(def, input)?;
            }
            return Ok(());
        }
        let body = input.work.flavor(def);
        if matches!(kind, Kind::AsyncBlock | Kind::GeneratorBlock) {
            return self.read_generated_block_declaration(def, input);
        }
        if body.is_some_and(|body| body.const_) {
            self.typed.imported_const_functions.insert(def);
        }
        let native_symbol = if matches!(kind, Kind::Function | Kind::Static) {
            let (relative, symbol) = artifact.symbol(&mut input.row)?;
            if !symbol.is_empty() {
                let symbol = if relative {
                    format!("{}{symbol}", artifact.symbol_prefix()).into_boxed_str()
                } else {
                    symbol.into()
                };
                self.typed.imported_symbols.insert(def, symbol);
            }
            !symbol.is_empty()
        } else {
            false
        };
        if kind == Kind::Function {
            let _positions = input.row.indices()?;
        }
        if let Some(flavor) = body.filter(|body| body.closure()) {
            return self.read_closure_declaration(def, flavor, input);
        }
        let mutable = kind == Kind::Static && input.row.boolean()?;
        let ty = input.ty(&mut self.typed)?;
        self.typed.definitions[def.index()] = Some(ty);
        if kind == Kind::Alias {
            let arity = input.row.word()?;
            if arity > 65_536 {
                return Err("metadata alias binder count is too large");
            }
            if arity != 0 {
                self.typed.contracts.arities.insert(def, arity);
            }
        }
        if kind == Kind::Alias || has_nominal_frame(&self.typed.types, kind, ty) {
            self.read_generic_frame(def, input)?;
        }
        if kind == Kind::Function {
            self.read_function_frame(
                def,
                input,
                body.is_some_and(|body| body.generic),
                native_symbol,
            )?;
            let artifact = input.work.artifact(input.krate);
            if artifact.has_source_role(
                crate::names::source_bindings::Role::SliceLen,
                wire_index(def.index() - artifact.def(0).index())?,
            ) {
                self.read_inherent_methods(def, input)?;
            }
            if let Some(operation) = self.graph.source_intrinsic(def)
                && (self.typed.traits.method_traits.contains_key(&def)
                    || operation.direct() && (body.is_some() || native_symbol)
                    || !operation.direct()
                        && (operation.const_callable()
                            && !body.is_some_and(|flavor| flavor.const_)
                            || !operation.const_callable() && !native_symbol))
            {
                return Err("invalid metadata source intrinsic body");
            }
        }
        match kind {
            Kind::Function => {
                let Shape::Function { .. } = self.typed.types.get(ty) else {
                    return Err("invalid metadata function signature");
                };
                self.typed.definitions[def.index()] = Some(self.typed.types.intern(Shape::Item(
                    def,
                    ty,
                    List::EMPTY,
                    List::EMPTY,
                )));
            }
            Kind::Const => {
                if self.read_associated_constant(def, body.is_some(), input)? {
                    return Ok(());
                }
                if is_scalar_value(&self.typed.types, ty) || ty == store::UNIT {
                    self.typed.imported_constants.insert(
                        def,
                        constants::TypedValue {
                            ty,
                            value: constants::Value::Scalar(input.row.bits()?.to_ne_bytes()),
                        },
                    );
                } else {
                    let values = ValueGraph::read(ty, input, &mut self.typed)?;
                    self.typed.imported_value_graphs.insert(def, values);
                }
            }
            Kind::Static => {
                use constants::ImportedStaticValue;

                let foreign = match input.row.remaining() {
                    [SAFE_STATIC_IMPORT] => Some((false, false)),
                    [UNSAFE_STATIC_IMPORT] => Some((true, false)),
                    [SAFE_WEAK_STATIC_IMPORT] => Some((false, true)),
                    [UNSAFE_WEAK_STATIC_IMPORT] => Some((true, true)),
                    _ => None,
                };

                let value = if foreign.is_some() {
                    input.row.byte()?;
                    ImportedStaticValue::Foreign
                } else if is_scalar_value(&self.typed.types, ty) {
                    ImportedStaticValue::Scalar(input.row.bits()?.to_ne_bytes())
                } else {
                    if input.row.boolean()? {
                        let values = ValueGraph::read(ty, input, &mut self.typed)?;
                        self.typed.imported_value_graphs.insert(def, values);
                    }
                    ImportedStaticValue::Defined
                };
                let (unsafe_, weak) = foreign.unwrap_or_default();
                self.typed.imported_statics.insert(
                    def,
                    constants::ImportedStatic {
                        ty,
                        mutable,
                        unsafe_,
                        weak,
                        value,
                    },
                );
            }
            Kind::Struct | Kind::Enum => {
                self.read_nominal(def, ty, input)?;
                if !input.row.finished() {
                    for _ in 0..input.row.count(8)? {
                        let member = input.next_item(Kind::Const)?;
                        input.work.inherent_constants.push((def, member));
                    }
                }
                if !input.row.finished() {
                    self.read_inherent_methods(def, input)?;
                }
            }
            Kind::Constructor | Kind::Variant => deferred.push((def, ty, input.row.word()?)),
            Kind::ForeignType => match self.typed.types.get(ty) {
                Shape::Foreign(owner) if owner == def => {}
                _ => return Err("invalid metadata foreign type"),
            },
            Kind::Alias => {
                self.read_result_frame(def, ty, input)?;
                // An alias that projects from its parameters, such as
                // `Block<B> = Array<u8, <B as BlockSizeUser>::BlockSize>`,
                // is a template in its consumers too: each application
                // establishes and normalizes its projections there.
                let types = &self.typed.types;
                if types.contains_projection(ty) && types.projection_header(def).is_none() {
                    self.generics.projection_aliases.insert(def);
                }
            }
            _ => unreachable!(),
        }
        if matches!(kind, Kind::Function | Kind::Constructor | Kind::Variant)
            && let Shape::Function { binders, .. } = self.typed.types.get(ty)
            && let Some(signature) = read_signature(input, &mut self.typed, def, binders)?
        {
            if self.graph.has_source_sysroot()
                && !signature.predicates.is_empty()
                && let Some(&(_, subject)) = self.typed.traits.method_traits.get(&def)
            {
                // The decoded contract already carries the equality.
                // Derive the same inference hint without a wire flag.
                self.typed
                    .traits
                    .results
                    .get_or_insert_with(Box::default)
                    .record_method_inputs(
                        def,
                        &self.typed.types,
                        Some(subject),
                        &self.typed.definitions,
                        &signature.predicates,
                    );
            }
            self.typed.contracts.signatures.insert(def, signature);
        }
        if kind == Kind::Function
            && let Some(operation) = self.graph.source_intrinsic(def)
        {
            self.check_intrinsic_signature(def, ty, operation)?;
            self.typed.body_features.direct_source_call |=
                operation.direct() && !operation.has_parameters();
        }
        if matches!(kind, Kind::Function | Kind::Alias) && !input.row.finished() {
            self.read_opaque_frame(def, input)?;
        }
        if kind == Kind::Function
            && self
                .graph
                .role(crate::names::source_bindings::Role::AsyncDropInPlace)
                == Some(def)
        {
            if body.is_some() || native_symbol {
                return Err("invalid metadata async drop body");
            }
            self.check_async_drop_signature(def, ty)?;
        }
        Ok(())
    }

    pub(super) fn metadata_site(&self) -> Site {
        Site {
            file: FileId::new(0),
            node: self.root_node,
        }
    }

    fn install_constructor(&mut self, def: DefId, ty: TypeId, ordinal: u32) -> WireResult<()> {
        let signature = self.typed.types.get(ty);
        let result = match signature {
            Shape::Function { result, .. } => result,
            _ => ty,
        };
        let Shape::Aggregate(owner, nominal, ..) = self.typed.types.get(result) else {
            return Err("invalid metadata constructor type");
        };
        let nominal = self
            .typed
            .aggregates
            .nominals
            .get_mut(nominal as usize)
            .ok_or("invalid metadata constructor owner")?;
        let variant = nominal
            .variants
            .start
            .checked_add(ordinal)
            .filter(|variant| nominal.variants.contains(variant))
            .ok_or("invalid metadata variant ordinal")?;
        self.typed
            .aggregates
            .constructors
            .insert(def, (result, variant));
        if !nominal.is_enum && self.graph.def(def).namespace == Namespace::Value {
            nominal.constructor = Some(def);
        }
        if matches!(signature, Shape::Function { .. }) {
            let range = self.generics.range(owner);
            if !range.is_empty()
                || self.graph.source_client()
                || self.graph.portable_declaration(def)
            {
                self.typed.templates.insert(
                    def,
                    instances::Template::new(
                        self.generics.parameters[range]
                            .iter()
                            .map(|parameter| parameter.def),
                    ),
                );
            }
            self.typed.definitions[def.index()] = Some(self.typed.types.intern(Shape::Item(
                def,
                ty,
                List::EMPTY,
                List::EMPTY,
            )));
        }
        Ok(())
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn charge_template_storage(
        &mut self,
        storage: usize,
    ) -> WireResult<()> {
        self.imported_body_storage = self
            .imported_body_storage
            .checked_add(storage)
            .filter(|size| {
                // Only decoded templates earn extra capacity. A large
                // export directory or repeated lookups earn none.
                *size <= instances::STORAGE_LIMIT
                    || *size <= instances::template_storage_limit(self.imported_bodies.len())
            })
            .ok_or("metadata template storage budget exhausted")?;
        Ok(())
    }
}

fn is_scalar_value(types: &Types, ty: TypeId) -> bool {
    matches!(types.get(ty), Shape::Primitive(kind) if kind != store::Primitive::Str)
}

fn has_nominal_frame(types: &Types, kind: Kind, ty: TypeId) -> bool {
    matches!(kind, Kind::Struct | Kind::Enum)
        && matches!(types.get(ty), Shape::Aggregate(_, _, _, args) if args != List::EMPTY)
}

fn write_signature(
    signature: Option<&regions::Signature>,
    graph: &Graph,
    typed: &TypedCrate,
    exports: &mut Exports,
    encoder: &mut TypeEncoder,
    out: &mut Writer,
) -> WireResult<()> {
    let Some(signature) = signature else {
        out.byte(0);
        return Ok(());
    };
    out.byte(1);
    out.count(signature.early.len())?;
    for parameter in &signature.early {
        out.word(parameter.index);
        out.byte(parameter.input.into());
        out.byte(parameter.output.into());
    }
    write_predicates(&signature.predicates, graph, typed, exports, encoder, out)
}

fn write_predicates(
    predicates: &[(Site, regions::Predicate)],
    graph: &Graph,
    typed: &TypedCrate,
    exports: &mut Exports,
    encoder: &mut TypeEncoder,
    out: &mut Writer,
) -> WireResult<()> {
    write_predicates_inner(
        predicates,
        graph,
        typed,
        exports,
        encoder,
        out,
        (None, None),
    )
}

fn write_trait_predicates(
    owner: DefId,
    predicates: &[(Site, regions::Predicate)],
    graph: &Graph,
    typed: &TypedCrate,
    exports: &mut Exports,
    encoder: &mut TypeEncoder,
    out: &mut Writer,
) -> WireResult<()> {
    write_predicates_inner(
        predicates,
        graph,
        typed,
        exports,
        encoder,
        out,
        (None, Some(owner)),
    )
}

fn write_predicates_with_arguments(
    predicates: &[(Site, regions::Predicate)],
    graph: &Graph,
    crate_data: &TypedCrate,
    exports: &mut Exports,
    encoder: &mut TypeEncoder,
    out: &mut Writer,
    arguments: Option<&traits::ConstArguments>,
) -> WireResult<()> {
    write_predicates_inner(
        predicates,
        graph,
        crate_data,
        exports,
        encoder,
        out,
        (arguments, None),
    )
}

const IMPLIED_SUPERTRAIT_PREDICATE: u8 = 0x80;

fn write_predicates_inner(
    predicates: &[(Site, regions::Predicate)],
    graph: &Graph,
    crate_data: &TypedCrate,
    exports: &mut Exports,
    encoder: &mut TypeEncoder,
    out: &mut Writer,
    (arguments, trait_owner): (Option<&traits::ConstArguments>, Option<DefId>),
) -> WireResult<()> {
    out.count(predicates.len())?;
    let types = &crate_data.types;
    for (index, &(site, predicate)) in predicates.iter().enumerate() {
        let supertrait = if trait_owner
            .is_some_and(|def| crate_data.traits.is_supertrait_predicate(def, index))
        {
            IMPLIED_SUPERTRAIT_PREDICATE
        } else {
            0
        };
        let (predicate, tag_flag) = if let regions::Predicate::ForAll(id) = predicate {
            let clause = crate_data.quantified(id);
            out.byte(6 | supertrait);
            out.word(clause.regions);
            (clause.predicate, 0)
        } else {
            (predicate, supertrait)
        };
        match predicate {
            regions::Predicate::Region(longer, shorter) => {
                out.byte(tag_flag);
                types::write_region(out, longer)?;
                types::write_region(out, shorter)?;
            }
            regions::Predicate::Type(ty, lifetime) => {
                out.byte(1 | tag_flag);
                out.word(encoder.index(types, ty));
                types::write_region(out, lifetime)?;
            }
            regions::Predicate::WellFormed(ty) => {
                out.byte(2 | tag_flag);
                out.word(encoder.index(types, ty));
            }
            regions::Predicate::Capability(ty, capability, cause) => {
                out.byte(3 | tag_flag);
                out.word(encoder.index(types, ty));
                out.byte(
                    u8::try_from(
                        CAPABILITIES
                            .iter()
                            .position(|&value| value == capability)
                            .ok_or("unknown capability")?,
                    )
                    .map_err(|_| "metadata tag exceeds one byte")?,
                );
                out.byte(
                    u8::try_from(
                        CAPABILITY_CAUSES
                            .iter()
                            .position(|&value| value == cause)
                            .ok_or("unknown capability cause")?,
                    )
                    .map_err(|_| "metadata tag exceeds one byte")?,
                );
            }
            regions::Predicate::Trait(application) => {
                use crate::syntax::BoundConst;
                out.byte(
                    match declarations::traits::source_const_bound(graph, site) {
                        BoundConst::None => 4,
                        BoundConst::Conditional => 7,
                        BoundConst::Always => 8,
                    } | tag_flag,
                );
                exports.reference(graph, application.definition).write(out);
                traits::write_application(
                    application,
                    graph,
                    types,
                    exports,
                    encoder,
                    out,
                    arguments,
                )?;
            }
            regions::Predicate::ProjectionEq(left, right) => {
                out.byte(5 | tag_flag);
                out.word(encoder.index(types, left));
                out.word(encoder.index(types, right));
            }
            regions::Predicate::ForAll(_) => {
                return Err("region predicate is outside the metadata profile");
            }
        }
    }
    Ok(())
}

fn read_signature(
    input: &mut DeclarationReader<'_, '_>,
    typed: &mut TypedCrate,
    owner: DefId,
    binders: u32,
) -> WireResult<Option<regions::Signature>> {
    if !input.row.boolean()? {
        return Ok(None);
    }
    let early = (0..input.row.count(6)?)
        .map(|_| {
            Ok(regions::EarlyParameter {
                index: input.row.word()?,
                input: input.row.boolean()?,
                output: input.row.boolean()?,
            })
        })
        .collect::<WireResult<Vec<_>>>()?;
    if early.iter().any(|parameter| parameter.index >= binders) {
        return Err("metadata early lifetime index out of bounds");
    }
    let predicates = read_predicates_for(input, typed, Some(owner))?;
    Ok(Some(regions::Signature { predicates, early }))
}

fn read_predicates(
    input: &mut DeclarationReader<'_, '_>,
    typed: &mut TypedCrate,
) -> WireResult<Vec<(Site, regions::Predicate)>> {
    read_predicates_for(input, typed, None)
}

fn read_predicates_for(
    input: &mut DeclarationReader<'_, '_>,
    typed: &mut TypedCrate,
    owner: Option<DefId>,
) -> WireResult<Vec<(Site, regions::Predicate)>> {
    (0..input.row.count(2)?)
        .map(|index| {
            let raw_tag = input.row.byte()?;
            let implied_supertrait = raw_tag & IMPLIED_SUPERTRAIT_PREDICATE != 0;
            let mut tag = raw_tag & !IMPLIED_SUPERTRAIT_PREDICATE;
            if implied_supertrait {
                let Some(trait_def) = owner.filter(|def| typed.traits.schemas.contains_key(def))
                else {
                    return Err("invalid metadata supertrait predicate origin");
                };
                typed.traits.record_supertrait_predicate(trait_def, index);
            }
            let quantifier = if tag == 6 {
                let regions = input.row.word()?;
                if regions > 65_536 {
                    return Err("metadata predicate binder count is too large");
                }
                tag = input.row.byte()?;
                Some(regions)
            } else {
                None
            };
            let predicate = match tag {
                0 => regions::Predicate::Region(
                    types::read_region(&mut input.row)?,
                    types::read_region(&mut input.row)?,
                ),
                1 => {
                    regions::Predicate::Type(input.ty(typed)?, types::read_region(&mut input.row)?)
                }
                2 => regions::Predicate::WellFormed(input.ty(typed)?),
                3 => {
                    let ty = input.ty(typed)?;
                    let capability = *CAPABILITIES
                        .get(input.row.byte()? as usize)
                        .ok_or("invalid metadata capability")?;
                    let cause = *CAPABILITY_CAUSES
                        .get(input.row.byte()? as usize)
                        .ok_or("invalid metadata capability cause")?;
                    regions::Predicate::Capability(ty, capability, cause)
                }
                4 | 7 | 8 => {
                    let application = traits::read_trait_application(input, typed)?;
                    if tag != 4 {
                        use crate::syntax::BoundConst;
                        if !input.graph.policy_flag(
                            application.definition,
                            crate::names::api_policy::CONST_TRAIT,
                        ) {
                            return Err("metadata const bound must name a const trait");
                        }
                        if let Some(owner) = owner {
                            let qualifier = if tag == 7 {
                                BoundConst::Conditional
                            } else {
                                BoundConst::Always
                            };
                            typed
                                .traits
                                .const_qualifications
                                .get_or_insert_with(Box::default)
                                .bounds
                                .entry(owner)
                                .or_default()
                                .push((application, qualifier));
                        }
                    }
                    regions::Predicate::Trait(application)
                }
                5 => {
                    let projection = input.ty(typed)?;
                    if !matches!(typed.types.get(projection), Shape::Projection(..)) {
                        return Err("metadata result equality requires a projection");
                    }
                    typed.note_result_equation();
                    regions::Predicate::ProjectionEq(projection, input.ty(typed)?)
                }
                _ => return Err("invalid metadata predicate"),
            };
            let predicate = quantifier.map_or(predicate, |regions| {
                typed.intern_quantified(regions::quantified::Clause { regions, predicate })
            });
            Ok((input.source, predicate))
        })
        .collect()
}

const CAPABILITIES: &[Capability] = &[Capability::Sized, Capability::Copy, Capability::Clone];
const CAPABILITY_CAUSES: &[CapabilityCause] = &[
    CapabilityCause::Argument,
    CapabilityCause::GenericTypeArgument,
    CapabilityCause::QuantifiedStorage,
    CapabilityCause::NominalArgument,
    CapabilityCause::TraitArgument,
    CapabilityCause::TraitResult,
    CapabilityCause::FamilyApplication,
    CapabilityCause::OpaqueMethodArgument,
    CapabilityCause::OpaqueResult,
    CapabilityCause::RepeatOperand,
    CapabilityCause::LocalBinding,
    CapabilityCause::ValueNominalArgument,
];

use super::super::super::{
    NodeLink, Result,
    instances::{Instances, STORAGE_LIMIT},
    layout::{Alignments, Layouts},
    metadata::MetadataWriter,
    regions::Proof,
    store::List,
};
use super::super::flow::{Checks, Orders};
use super::super::loans::Verifier;
use super::super::lowir::{NativeTypes, UNSUPPORTED};
use super::super::template::TemplateProof;
use super::regions::{ContractInputs, SourceCleanup};
use super::{
    BlockId, Body, BodyCrate, BodyKind, Builder, CapturedCfg, DefId, GeneratedDependencies, Graph,
    HashMap, HashSet, InitializerKind, Kind, Model, NonZeroU32, PreparedInstances, Rvalue, Scratch,
    Shape, TypeId, TypedCrate, destruction,
};
use crate::names::metadata::MetadataOutput;
use crate::names::types::ir::build::BuildResult;

struct NativeInstanceInputs<'a> {
    bodies: Vec<super::super::super::instances::Instance>,
    indices: &'a [Option<NonZeroU32>],
    real_locals: &'a mut Vec<bool>,
    storage_aliases: Option<&'a HashMap<DefId, DefId>>,
    comparison_calls: Option<&'a HashMap<DefId, super::super::super::instances::ComparisonCalls>>,
    iterator_calls: Option<&'a HashMap<DefId, TypeId>>,
    tuple_clone_calls: Option<&'a HashMap<DefId, Box<[TypeId]>>>,
    ordinary_bodies: usize,
    ordinary_storage: usize,
    retained_storage: usize,
    storage_limit: usize,
}

impl Scratch {
    // Instances assembled after their templates can reuse the checked
    // read permissions, including Copy impls with lifetime conditions.
    fn retain_template_copies(
        &mut self,
        typed: &TypedCrate,
        function: &super::super::super::Function,
        template: bool,
        model: &mut Model,
    ) {
        if template
            && !model.scoped_copies.is_empty()
            && typed
                .contracts
                .conditional_copies
                .as_ref()
                .is_some_and(|copies| copies.contains_key(&function.body))
        {
            self.template_copies
                .get_or_insert_with(Box::default)
                .insert(function.def, std::mem::take(&mut model.scoped_copies));
        }
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn executable_bodies(
        mut self,
        graph: &Graph,
        (entries, static_roots): (&[DefId], &[DefId]),
        layouts: &Layouts,
        native: &NativeTypes,
        mut instances: Result<Instances>,
        mut metadata: Option<MetadataWriter<'_>>,
    ) -> Result<(BodyCrate, Orders, Option<MetadataOutput>)> {
        // The scalar executable profile diagnoses unsupported bodies even
        // outside main's call graph. The aggregate profile already checks
        // executable support on demand. Either profile proves ownership
        // for every body, including unused functions and initializers.
        let scalar_profile = !self.types.has_aggregate_storage();
        let prepared = instances
            .as_mut()
            .ok()
            .and_then(|select| select.prepared.take());
        let numbered_recipes = prepared.is_some();
        let retained = self.ordinary_definitions(graph, (entries, static_roots), &instances);
        let plan_destruction = self.tracks_destruction();
        // Recovery still checks source ownership, but a failed instance
        // can leave a concrete frame without storage for native cleanup.
        let cleanup_layouts = instances.is_ok().then_some(layouts);
        let PreparedInstances {
            mut model,
            mut recipes,
            mut order,
            indices,
            mut ordinary_storage,
            ordinary_may_be_missing,
            contracts,
        } = prepared.map(|prepared| *prepared).unwrap_or_default();
        let prepared_ordinary = ordinary_may_be_missing.then(|| {
            model
                .bodies
                .iter()
                .map(|body| body.def)
                .collect::<HashSet<_>>()
        });
        model.plan_destruction = plan_destruction;
        model.native_calls = true;
        let before_ordinary = model.retained_storage() + order.storage();
        let mut temporary = Model {
            plan_destruction,
            ..Model::default()
        };
        let mut template_recipes = destruction::Recipes::default();
        let generic_cleanup = !self.aggregates.drop_arguments.is_empty();
        let mut planner = destruction::Planner::default();
        let mut scratch = Scratch::new(self.definitions.len());
        let mut captured = self.captured_cfgs.take();
        let mut checks = Checks::new(graph, &self, Some(layouts));
        checks.enable_borrow_checks();
        checks.enable_destructor_checks();
        let inputs = contracts.unwrap_or_else(|| ContractInputs::new(&self));
        let mut proof = Proof::default();
        let mut loans = Verifier::default();
        let mut alignments = Alignments::default();
        let mut proof_order = Vec::new();
        let mut real_locals = Vec::new();
        let mut unsupported = None;
        for function in self.functions.iter().chain(&self.closures) {
            let template = self.templates.contains_key(&function.def);
            let demanded = retained.contains(&function.def);
            let keep = demanded && !template;
            let mut export = metadata
                .as_mut()
                .filter(|metadata| metadata.captures(function.def));
            if self.async_function(function.def).is_some()
                && let Some(export) = export.take()
            {
                self.capture_async_function(
                    graph,
                    function,
                    (&mut temporary, &mut scratch),
                    (&inputs, &mut proof, &mut alignments),
                    (&mut checks, &mut loans, &mut proof_order),
                    export,
                )?;
            }
            if numbered_recipes
                && keep
                && prepared_ordinary
                    .as_ref()
                    .is_none_or(|bodies| bodies.contains(&function.def))
            {
                if let Some(export) = export {
                    self.capture_prepared_function(
                        graph,
                        function,
                        (&mut temporary, &mut scratch),
                        (&inputs, &mut proof, &mut alignments),
                        export,
                    )?;
                }
                continue;
            }
            let target = if keep { &mut model } else { &mut temporary };
            // Publish the edges for the selected panic profile so a fresh
            // client can select the concrete cleanup at specialization.
            target.native_calls = keep || export.is_some();
            target.plan_destruction = plan_destruction || template;
            let cfg = captured
                .as_mut()
                .and_then(|cfgs| cfgs.remove(&function.def))
                .filter(|cfg| {
                    !target.native_calls
                        || !(graph.source_options.unwind || cfg.needs_native_unwind(&self))
                });
            let start = export
                .as_ref()
                .map(|_| target.template_start())
                .transpose()?;
            let captured_order = self.executable_function(
                graph,
                function,
                (target, &mut scratch, cfg),
                (&inputs, &mut proof, &mut alignments),
                start.is_some(),
            )?;
            if let Some((start, export)) = start.zip(export) {
                self.capture_metadata(graph, function.def, target, (start, &proof), export);
            }
            if let Some(blocks) = &captured_order {
                if keep {
                    order.append_real(blocks)?;
                } else {
                    proof_order.extend_from_slice(blocks);
                }
            } else {
                let recipes = if !keep && (template || generic_cleanup || numbered_recipes) {
                    &mut template_recipes
                } else {
                    &mut recipes
                };
                self.check_executable_function(
                    (graph, cleanup_layouts),
                    target,
                    recipes,
                    (&mut checks, &mut planner),
                    keep,
                    (&mut order, &mut proof_order),
                )?;
                loans.body(graph, &self, target, &proof, None)?;
                checks.check_guard_aliases()?;
            }
            if scalar_profile && !template && unsupported.is_none() {
                let body = target.current_body()?;
                if !keep && captured_order.is_none() && body.has(Body::IMAGINARY) {
                    checks.real_order(target, body, &mut proof_order);
                }
                let real_order = if keep { order.last() } else { &proof_order };
                unsupported =
                    native.unsupported(&self.types, target, body, real_order, &mut real_locals);
            }
            proof_order.clear();
            if !keep {
                scratch.retain_template_copies(&self, function, template, target);
                target.clear();
            }
        }
        self.check_executable_initializers(
            graph,
            (&mut temporary, &mut scratch),
            (&inputs, &mut proof, &mut alignments),
            (&mut checks, &mut loans, &mut proof_order),
        )?;
        if let Some(site) = unsupported {
            return Err(graph.type_diagnostic(site, UNSUPPORTED));
        }
        for &shape in &self.types.shapes {
            if let Shape::Item(def, signature, List::EMPTY, ..) = shape
                && retained.contains(&def)
                && self.build_constructor(graph, &mut model, &mut scratch, def, signature)?
            {
                checks.keep_body(&model, &mut order)?;
            }
        }
        let ordinary_bodies = instances.as_ref().map_or(0, |selection| {
            self.ordinary_body_count(graph, selection, &retained)
        });
        let Instances {
            bodies,
            intrinsics,
            validity_panic,
            symbols,
            scoped_symbols,
            resume_scopes,
            storage_aliases,
            retained_storage,
            storage_limit,
            drop_methods,
            objects,
            comparison_calls,
            iterator_calls,
            tuple_clone_calls,
            ..
        } = instances?;
        let storage_limit = storage_limit.max(STORAGE_LIMIT);
        ordinary_storage += model.retained_storage() + order.storage() - before_ordinary;
        let retained_storage = retained_storage + std::mem::size_of_val(indices.as_slice());
        let instance_names = self.assemble_native_instances(
            (graph, layouts, native),
            NativeInstanceInputs {
                bodies,
                indices: &indices,
                real_locals: &mut real_locals,
                storage_aliases: storage_aliases.as_deref(),
                comparison_calls: comparison_calls.as_deref(),
                iterator_calls: iterator_calls.as_deref(),
                tuple_clone_calls: tuple_clone_calls.as_deref(),
                ordinary_bodies,
                ordinary_storage,
                retained_storage,
                storage_limit,
            },
            (&mut model, &mut scratch),
            (&mut checks, &mut order, &mut proof_order),
            (&mut planner, &mut recipes, numbered_recipes),
        )?;
        drop(checks);
        drop(planner);
        drop(loans);
        let metadata = self.finish_executable_metadata(
            graph,
            temporary,
            scratch,
            metadata,
            (&inputs, &mut proof),
        )?;
        drop(inputs);
        drop(proof);
        let mut crate_bodies =
            self.finish_executable_body_model(graph, model, &instance_names, recipes)?;
        crate_bodies.intrinsics = intrinsics;
        crate_bodies.validity_panic = validity_panic;
        crate_bodies.instance_symbols = symbols;
        crate_bodies.scoped_instance_symbols = scoped_symbols;
        crate_bodies.resume_scopes = resume_scopes;
        crate_bodies.instance_names = instance_names;
        crate_bodies.storage_aliases = storage_aliases;
        crate_bodies.drop_methods = drop_methods;
        crate_bodies.callable_adapter_base = ordinary_bodies;
        crate_bodies.install_object_instances(objects)?;
        Ok((crate_bodies, order, metadata))
    }

    fn check_executable_initializers(
        &self,
        graph: &Graph,
        (model, scratch): (&mut Model, &mut Scratch),
        (inputs, proof, alignments): (&ContractInputs, &mut Proof, &mut Alignments),
        (checks, loans, order): (&mut Checks<'_>, &mut Verifier, &mut Vec<BlockId>),
    ) -> Result<()> {
        let mut initializer_cleanup = None;
        model.native_calls = false;
        for init in &self.initializers {
            model.plan_destruction = self.check_initializer_destruction(init);
            self.build_initializer(graph, model, scratch, init)?;
            inputs.initializer(self, proof, init);
            if model.reference_operation.is_some() {
                self.place_contracts(graph, model, proof, Some(alignments))?;
            }
            proof.check_initializer(self, graph, init.value)?;
            self.prove_capabilities(graph, model, proof, None)?;
            checks.body(model, &model.bodies[0], order)?;
            if model.bodies[0].has(Body::DESTRUCTION) {
                let cleanup = initializer_cleanup.get_or_insert_with(Box::<SourceCleanup>::default);
                cleanup.check(graph, self, model, checks)?;
            }
            loans.body(graph, self, model, proof, None)?;
            checks.check_guard_aliases()?;
            order.clear();
            model.clear();
        }
        Ok(())
    }

    fn ordinary_definitions<'a>(
        &self,
        graph: &Graph,
        (entries, static_roots): (&[DefId], &[DefId]),
        instances: &'a Result<Instances>,
    ) -> std::borrow::Cow<'a, HashSet<DefId>> {
        use std::borrow::Cow;
        if !self.templates.is_empty()
            && let Ok(selected) = instances
        {
            return Cow::Borrowed(&selected.ordinary);
        }
        let mut fallback = self.linked_executable_bodies(graph, entries, static_roots);
        if (self.traits.constants.is_some() || self.types.has_object_types())
            && let Ok(selected) = instances
        {
            // Ordinary callables obtained from evaluated constants have
            // no direct link from the source expression to their bodies.
            fallback.extend(selected.ordinary.iter().copied());
        }
        Cow::Owned(fallback)
    }

    fn linked_executable_bodies(
        &self,
        graph: &Graph,
        entries: &[DefId],
        static_roots: &[DefId],
    ) -> HashSet<DefId> {
        let mut runtime = graph.unwind_runtime_roots().peekable();
        if runtime.peek().is_some() {
            let entries: Vec<_> = entries.iter().copied().chain(runtime).collect();
            self.linked_bodies(graph, &entries, static_roots)
        } else {
            self.linked_bodies(graph, entries, static_roots)
        }
    }

    fn finish_executable_body_model(
        mut self,
        graph: &Graph,
        mut model: Model,
        instance_names: &HashMap<DefId, (DefId, usize)>,
        mut recipes: destruction::Recipes,
    ) -> Result<BodyCrate> {
        self.retain_imported_constants(graph)?;
        self.check_executable_constant_values(graph, &model)?;
        self.intern_body_text(graph, &mut model, instance_names);
        let imported_closures = self
            .imported_closure_kinds
            .take()
            .map_or_else(Vec::new, |kinds| {
                let mut owners: Vec<_> = instance_names
                    .values()
                    .filter_map(|&(def, _)| {
                        super::super::super::ClosureId::imported(def)
                            .is_some_and(|id| kinds.contains_key(&id))
                            .then_some(def)
                    })
                    .collect();
                owners.sort_unstable();
                owners.dedup();
                owners
            });
        self.imported_bodies.clear();
        self.imported_inline = None;
        let recipe_numbers = recipes.finish().map_err(crate::source::Missing)?;
        let mut crate_bodies = self.finish_bodies(graph, model, Vec::new(), recipes)?;
        crate_bodies.recipe_numbers = recipe_numbers;
        crate_bodies.imported_closures = imported_closures.into_boxed_slice();
        Ok(crate_bodies)
    }

    fn assemble_native_instances(
        &self,
        (graph, layouts, native): (&Graph, &Layouts, &NativeTypes),
        NativeInstanceInputs {
            bodies,
            indices,
            real_locals,
            storage_aliases,
            comparison_calls,
            iterator_calls,
            tuple_clone_calls,
            ordinary_bodies,
            ordinary_storage,
            retained_storage,
            storage_limit,
        }: NativeInstanceInputs<'_>,
        (model, scratch): (&mut Model, &mut Scratch),
        (checks, order, proof_order): (&mut Checks<'_>, &mut Orders, &mut Vec<BlockId>),
        (planner, recipes, numbered_recipes): (
            &mut destruction::Planner,
            &mut destruction::Recipes,
            bool,
        ),
    ) -> Result<HashMap<DefId, (DefId, usize)>> {
        let mut instance_names = HashMap::default();
        for (ordinal, instance) in bodies.into_iter().enumerate() {
            if !numbered_recipes && !instance.needs_native_body() {
                // Discovery reserved this application's ordinal. Native
                // callers use the forwarded body with the same checked
                // substitution, so its CFG suffices for concrete checking.
                continue;
            }
            let source = if storage_aliases
                .as_ref()
                .is_some_and(|aliases| aliases.contains_key(&instance.symbol))
            {
                graph
                    .slice_cursor_method(instance.def)
                    .map(|(_, source)| source)
                    .or_else(|| graph.slice_length.as_ref().map(|binding| binding.source))
                    .ok_or(crate::source::Missing("slice cursor method source"))?
            } else {
                let index = if let Some(index) = indices.get(ordinal).copied().flatten() {
                    index.get() as usize - 1
                } else {
                    let comparison = comparison_calls
                        .as_ref()
                        .and_then(|calls| calls.get(&instance.symbol).copied());
                    let iterator = iterator_calls
                        .as_ref()
                        .and_then(|calls| calls.get(&instance.symbol).copied());
                    let tuple_clone = tuple_clone_calls
                        .as_ref()
                        .and_then(|calls| calls.get(&instance.symbol).map(Box::as_ref));
                    let dependencies = GeneratedDependencies {
                        comparison,
                        iterator,
                        tuple_clone,
                    };
                    self.assemble_instance(
                        (graph, layouts),
                        &instance,
                        dependencies,
                        (model, scratch),
                        (checks, order, proof_order),
                        (planner, recipes, numbered_recipes),
                    )?
                };
                let body = &model.bodies[index];
                if let Some(site) =
                    native.unsupported(&self.types, model, body, order.get(index), real_locals)
                {
                    return Err(graph.type_diagnostic(site, UNSUPPORTED));
                }
                body.source
            };
            if retained_storage + model.retained_storage() + order.storage() - ordinary_storage
                + (instance_names.len() + 1) * size_of::<(DefId, DefId, usize)>()
                > storage_limit
            {
                return Err(
                    graph.type_diagnostic(source, "generic instantiation storage budget exhausted")
                );
            }
            instance_names.insert(
                instance.symbol,
                (instance.def, ordinary_bodies + instance.ordinal as usize),
            );
        }
        Ok(instance_names)
    }

    fn ordinary_body_count(
        &self,
        graph: &Graph,
        selection: &Instances,
        retained: &HashSet<DefId>,
    ) -> usize {
        let needs_ordinals = !selection.bodies.is_empty()
            || selection.objects.as_ref().is_some_and(|objects| {
                objects
                    .targets
                    .iter()
                    .any(|target| target.closure.is_some())
            });
        if !needs_ordinals {
            return 0;
        }
        self.functions
            .iter()
            .chain(&self.closures)
            .filter(|f| !self.templates.contains_key(&f.def))
            .count()
            + self
                .initializers
                .iter()
                .filter(|init| self.traits.constant_owner(init.def).is_none())
                .count()
            + self
                .aggregates
                .constructors
                .keys()
                .filter(|&&def| self.count_constructor_body(graph, def, retained))
                .count()
            // Const arguments with body contracts reserve an ordinal even
            // though their value is folded before native lowering.
            + self.checked_const_argument_bodies
            + self.data.as_ref().map_or(0, |data| data.inline_body_count)
    }

    fn count_constructor_body(&self, graph: &Graph, def: DefId, retained: &HashSet<DefId>) -> bool {
        let Some(Shape::Item(_, signature, ..)) =
            self.definitions[def.index()].map(|ty| self.types.get(ty))
        else {
            return false;
        };
        let local = graph.def(def).site.is_some();
        if graph.source_client() {
            // A concrete local constructor reserves its declaration body's
            // ordinal, even when calls use the checked instance instead.
            return local
                && self
                    .templates
                    .get(&def)
                    .is_none_or(|template| !template.has_parameters())
                && !self.types.contains_projection(signature);
        }
        !self.templates.contains_key(&def)
            && (!graph.has_source_sysroot() || local || retained.contains(&def))
    }

    fn executable_function(
        &self,
        graph: &Graph,
        function: &super::super::super::Function,
        (target, scratch, cfg): (&mut Model, &mut Scratch, Option<CapturedCfg>),
        (inputs, proof, alignments): (&ContractInputs, &mut Proof, &mut Alignments),
        publishing: bool,
    ) -> Result<Option<Box<[BlockId]>>> {
        if let Some(cfg) = cfg {
            let order =
                target.append_captured(cfg, self.body_facts[function.facts as usize].scalars)?;
            if publishing && target.reference_operation.is_some() {
                self.prove_function_regions(
                    graph,
                    target,
                    (function, None),
                    inputs,
                    proof,
                    alignments,
                )?;
            }
            return Ok(Some(order));
        }
        self.build_function(graph, target, scratch, function)?;
        self.prove_function_regions(graph, target, (function, None), inputs, proof, alignments)?;
        Ok(None)
    }

    fn capture_prepared_function(
        &self,
        graph: &Graph,
        function: &super::super::super::Function,
        (model, scratch): (&mut Model, &mut Scratch),
        (inputs, proof, alignments): (&ContractInputs, &mut Proof, &mut Alignments),
        metadata: &mut MetadataWriter<'_>,
    ) -> Result<()> {
        model.native_calls = true;
        let start = model.template_start()?;
        self.build_function(graph, model, scratch, function)?;
        self.prove_function_regions(graph, model, (function, None), inputs, proof, alignments)?;
        self.capture_metadata(graph, function.def, model, (start, proof), metadata);
        model.clear();
        Ok(())
    }

    fn capture_async_function(
        &self,
        graph: &Graph,
        function: &super::super::super::Function,
        (model, scratch): (&mut Model, &mut Scratch),
        (inputs, proof, alignments): (&ContractInputs, &mut Proof, &mut Alignments),
        (checks, loans, order): (&mut Checks<'_>, &mut Verifier, &mut Vec<BlockId>),
        metadata: &mut MetadataWriter<'_>,
    ) -> Result<()> {
        model.native_calls = true;
        model.plan_destruction = true;
        scratch.facts.load_reused(self, function.facts);
        let start = model.template_start()?;
        self.build_future_cfg(
            graph,
            (model, scratch),
            function,
            (function.signature, None),
            self.async_function(function.def)
                .ok_or(crate::names::Missing("async function"))?
                .0,
        )?;
        self.prove_function_regions(graph, model, (function, None), inputs, proof, alignments)?;
        checks.body(model, model.current_body()?, order)?;
        loans.body(graph, self, model, proof, None)?;
        checks.check_guard_aliases()?;
        order.clear();
        self.capture_metadata_with_frame(
            graph,
            function.def,
            model,
            (start, proof),
            Some(scratch),
            metadata,
        );
        model.clear();
        Ok(())
    }

    fn capture_metadata(
        &self,
        graph: &Graph,
        def: DefId,
        model: &Model,
        (start, proof): (super::super::template::TemplateStart, &Proof),
        metadata: &mut MetadataWriter<'_>,
    ) {
        self.capture_metadata_with_frame(graph, def, model, (start, proof), None, metadata);
    }

    pub(super) fn capture_metadata_with_frame(
        &self,
        graph: &Graph,
        def: DefId,
        model: &Model,
        (start, proof): (super::super::template::TemplateStart, &Proof),
        frame: Option<&Scratch>,
        metadata: &mut MetadataWriter<'_>,
    ) {
        let mut call_values = None;
        metadata.capture(
            graph,
            self,
            def,
            |site| {
                call_values
                    .get_or_insert_with(|| model.bound_call_values(self, &start))
                    .as_ref()
                    .map_err(|&message| message)?
                    .get(&site.node)
                    .copied()
                    .ok_or("metadata bound call has no checked value")
            },
            |types, exports, inline, row| {
                if let Some(scratch) = frame {
                    super::super::template::write_frame_control(
                        &scratch.generator_loop_exits,
                        &scratch.await_children,
                        row,
                    )?;
                }
                model.write_template(
                    graph,
                    self,
                    start,
                    (types, exports, inline),
                    row,
                    (
                        model
                            .reference_operation
                            .map(|_| TemplateProof::Direct(proof)),
                        frame.is_some(),
                    ),
                )
            },
        );
    }

    fn finish_executable_metadata(
        &self,
        graph: &Graph,
        mut model: Model,
        mut scratch: Scratch,
        metadata: Option<MetadataWriter<'_>>,
        (inputs, proof): (&ContractInputs, &mut Proof),
    ) -> Result<Option<MetadataOutput>> {
        let Some(mut metadata) = metadata else {
            return Ok(None);
        };
        self.capture_generated_blocks(graph, (&mut model, &mut scratch), &mut metadata)?;
        if !metadata.inline_entries().is_empty() || !metadata.initializer_entries().is_empty() {
            model.clear();
            model.plan_destruction = false;
            let mut loaded = None;
            for index in 0..metadata.initializer_entries().len() {
                let entry = self.initializers[metadata.initializer_entries()[index]];
                if loaded != Some(entry.facts) {
                    scratch.facts.load(self, entry.facts);
                    loaded = Some(entry.facts);
                }
                let start = model.template_start()?;
                Builder::new(
                    graph,
                    self,
                    &mut model,
                    &mut scratch,
                    entry.def,
                    entry.value,
                    entry.ty,
                    BodyKind::Initializer(InitializerKind::Const),
                    None,
                )?
                .finish()?;
                if model.reference_operation.is_some() {
                    inputs.initializer(self, proof, &entry);
                    self.place_contracts(graph, &model, proof, None)?;
                }
                self.capture_metadata(graph, entry.def, &model, (start, proof), &mut metadata);
                model.clear();
            }
            let mut inline_proofs = HashMap::default();
            for index in 0..metadata.inline_entries().len() {
                let entry = metadata.inline_entries()[index];
                metadata.capture_inline(graph, self, index, |types, exports, inline, row| {
                    if loaded != Some(entry.facts) {
                        scratch.facts.load(self, entry.facts);
                        loaded = Some(entry.facts);
                    }
                    let start = model.template_start().map_err(|missing| missing.0)?;
                    let mut builder = Builder::new(
                        graph,
                        self,
                        &mut model,
                        &mut scratch,
                        entry.owner,
                        entry.source,
                        entry.ty,
                        BodyKind::Initializer(InitializerKind::Const),
                        None,
                    )
                    .map_err(|missing| missing.0)?;
                    builder.root.expand_inline = !entry.is_promotion();
                    builder.finish().map_err(|missing| missing.0)?;
                    let proof = if model.reference_operation.is_some() {
                        use std::collections::hash_map::Entry;
                        Some(match inline_proofs.entry(entry.owner) {
                            Entry::Occupied(prior) => TemplateProof::Inline(*prior.get()),
                            Entry::Vacant(first) => {
                                first.insert(u32::try_from(index).map_err(
                                    |_| "inline proof index exceeds the metadata limit",
                                )?);
                                if let Some(function) = self.function_body(entry.owner) {
                                    inputs.function(self, proof, function);
                                } else {
                                    let initializer = self
                                        .initializers
                                        .binary_search_by_key(&entry.owner, |init| init.def)
                                        .map_err(|_| "missing inline initializer")?;
                                    inputs.initializer(
                                        self,
                                        proof,
                                        &self.initializers[initializer],
                                    );
                                }
                                TemplateProof::Direct(proof)
                            }
                        })
                    } else {
                        None
                    };
                    let result = model.write_template(
                        graph,
                        self,
                        start,
                        (types, exports, inline),
                        row,
                        (proof, false),
                    );
                    model.clear();
                    result
                });
            }
        }
        drop(model);
        drop(scratch);
        Ok(Some(metadata.finish(graph, self).map_err(|message| {
            crate::names::Error::new(crate::names::FileId::new(0), 0, message)
        })?))
    }

    fn check_executable_function(
        &self,
        (graph, layouts): (&Graph, Option<&Layouts>),
        target: &mut Model,
        recipes: &mut destruction::Recipes,
        (checks, planner): (&mut Checks<'_>, &mut destruction::Planner),
        keep: bool,
        (order, proof_order): (&mut Orders, &mut Vec<BlockId>),
    ) -> Result<()> {
        if keep {
            checks.keep_body(target, order)?;
        } else {
            checks.body(target, &target.bodies[0], proof_order)?;
        }
        if let Some(layouts) = layouts {
            planner.prepare(graph, self, layouts, target, recipes, checks.move_paths())?;
        }
        Ok(())
    }

    fn check_executable_constant_values(&self, graph: &Graph, model: &Model) -> Result<()> {
        if self.traits.constants.is_some() {
            for body in &model.bodies {
                for value in &model.values[body.values.indices()] {
                    use super::super::super::declarations::traits::constants::ConstantOperand;
                    let (operand, source) = match value.kind {
                        Rvalue::AssociatedConstant(_, source) => {
                            (ConstantOperand::Local(source), source)
                        }
                        Rvalue::ImportedAssociatedConstant(id) => {
                            (ConstantOperand::Imported(id), body.source)
                        }
                        _ => continue,
                    };
                    if self
                        .data
                        .as_ref()
                        .and_then(|data| data.associated_value(body.def, operand))
                        .is_none()
                    {
                        return Err(graph.type_diagnostic(
                            source,
                            "associated constant has no completed executable value",
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    fn intern_body_text(
        &mut self,
        graph: &Graph,
        model: &mut Model,
        instance_names: &HashMap<DefId, (DefId, usize)>,
    ) {
        let mut literals = HashMap::default();
        for body in model
            .bodies
            .iter()
            .filter(|body| body.has(Body::TEXT_LITERALS))
        {
            if instance_names
                .get(&body.def)
                .is_some_and(|&(def, _)| self.imported_bodies.contains_key(&def))
            {
                continue;
            }
            let file = graph.modules.file(body.source.file);
            for value in &mut model.values[body.values.indices()] {
                let Rvalue::TextLiteral(id) = &mut value.kind else {
                    continue;
                };
                *id = *literals.entry((body.source.file, *id)).or_insert_with(|| {
                    file.arena.literals.with(&file.source, *id, |literal| {
                        let Some((bytes, _)) = literal.text_bytes() else {
                            unreachable!()
                        };
                        self.patterns.text.intern(&bytes)
                    })
                });
            }
        }
    }

    fn linked_bodies(
        &self,
        graph: &Graph,
        entries: &[DefId],
        static_roots: &[DefId],
    ) -> HashSet<DefId> {
        // Binding links are already resolved to canonical definitions.
        // They are a conservative dependency set, including function item
        // values and constructors that can flow through an indirect call.
        let mut pending = entries.to_vec();
        pending.extend_from_slice(static_roots);
        let mut retained: HashSet<_> = pending.iter().copied().collect();
        for &method in self.aggregates.destructors.values() {
            if retained.insert(method) {
                pending.push(method);
            }
        }
        while let Some(def) = pending.pop() {
            if self
                .data
                .as_ref()
                .is_some_and(|data| data.folded_definitions.contains(&def))
            {
                continue;
            }
            let facts = if let Some(function) = self.function_body(def) {
                function.facts
            } else if let Ok(index) = self
                .initializers
                .binary_search_by_key(&def, |init| init.def)
            {
                self.initializers[index].facts
            } else {
                continue;
            };
            let facts = facts as usize;
            let start = self.body_facts[facts].links as usize;
            let end = self.body_facts[facts + 1].links as usize;
            for &(_, link) in &self.links[start..end] {
                if let NodeLink::Closure(id) = link {
                    if retained.insert(id.symbol()) {
                        pending.push(id.symbol());
                    }
                    continue;
                }
                if let NodeLink::Binding(target) | NodeLink::Data(target) = link
                    && (matches!(graph.def(target).kind, Kind::Const | Kind::Static)
                        || self.definitions[target.index()].is_some_and(|ty| {
                            matches!(self.types.get(ty), Shape::Item(item, ..) if item == target)
                        }))
                    && retained.insert(target)
                {
                    pending.push(target);
                }
            }
        }
        retained
    }
}

impl TypedCrate {
    fn assemble_instance(
        &self,
        (graph, layouts): (&Graph, &Layouts),
        instance: &super::super::super::instances::Instance,
        dependencies: GeneratedDependencies<'_>,
        (model, scratch): (&mut Model, &mut Scratch),
        (checks, order, proof_order): (&mut Checks<'_>, &mut Orders, &mut Vec<BlockId>),
        (planner, recipes, numbered_recipes): (
            &mut destruction::Planner,
            &mut destruction::Recipes,
            bool,
        ),
    ) -> Result<usize> {
        let index = model.bodies.len();
        self.build_instance_body(graph, model, scratch, instance, dependencies)?;
        if let Some(copies) = scratch
            .template_copies
            .as_ref()
            .and_then(|copies| copies.get(&instance.def))
        {
            let mapped = copies.iter().map(|&ty| instance.ty(ty)).collect();
            model.apply_scoped_copies(model.bodies[index].values.indices(), mapped);
        }
        model.bodies[index].def = instance.symbol;
        if self.imported_bodies.contains_key(&instance.def) && !model.plan_destruction {
            checks.real_order(model, &model.bodies[index], proof_order);
            order.append_real(proof_order)?;
        } else {
            checks.keep_body(model, order)?;
            checks.check_guard_aliases()?;
            if numbered_recipes && model.bodies[index].has(Body::DESTRUCTION) {
                recipes.start_body(instance.symbol);
            }
            planner.prepare(graph, self, layouts, model, recipes, checks.move_paths())?;
        }
        Ok(index)
    }

    fn build_instance_body(
        &self,
        graph: &Graph,
        model: &mut Model,
        scratch: &mut Scratch,
        instance: &super::super::super::instances::Instance,
        dependencies: GeneratedDependencies<'_>,
    ) -> BuildResult<()> {
        if let Some(frame) = self
            .generator_next_receiver(graph, instance.def, instance.signature)
            .or_else(|| self.future_poll_receiver(graph, instance.def, instance.signature))
            .or_else(|| self.coroutine_resume_receiver(graph, instance.def, instance.signature))
        {
            self.build_generator_resume(graph, (model, scratch), frame, instance)?;
        } else if let Some(imported) = self.imported_bodies.get(&instance.def) {
            self.replay_imported_function(graph, (model, scratch), instance, imported)?;
        } else if let Some(function) = self.function_body(instance.def) {
            self.build_function_with(graph, model, scratch, function, Some(instance))?;
        } else if !self.build_generated_callable(
            graph,
            model,
            scratch,
            instance.def,
            dependencies,
            instance.signature,
        )? {
            return Err(crate::source::Missing("generated callable"));
        }
        Ok(())
    }
}

use super::super::destruction::{RecipeId, Recipes};
use super::super::flow::{CheckWork, Checks, Orders};
use super::super::loans::Verifier;
use super::regions::ContractInputs;
use super::{
    Body, Cast, DefId, Graph, HashSet, Instruction, Model, NonZeroU32, ProjectionKind, Result,
    Rvalue, Scratch, Shape, Site, TypeId, TypedCrate, destruction,
};
use crate::names::types::{
    Checker,
    instances::Instance,
    layout::{Alignments, LayoutWork},
    regions::Proof,
    store::List,
};

#[derive(Default)]
pub(in crate::names::types) struct PreparedInstances {
    pub(super) model: Model,
    pub(super) order: Orders,
    pub(super) recipes: Recipes,
    pub(super) indices: Vec<Option<NonZeroU32>>,
    pub(super) ordinary_storage: usize,
    pub(super) ordinary_may_be_missing: bool,
    pub(super) contracts: Option<ContractInputs>,
}

pub(in crate::names::types) struct CleanupDemand {
    prepared: Box<PreparedInstances>,
    scratch: Scratch,
    planner: destruction::Planner,
    layout: Option<Box<LayoutWork>>,
    checks: CheckWork,
    proof: Proof,
    alignments: Alignments,
    loans: Verifier,
    roots: Vec<RecipeId>,
    visited: HashSet<RecipeId>,
    work: usize,
}

impl CleanupDemand {
    pub(in crate::names::types) fn layout_work(&mut self) -> &mut LayoutWork {
        self.layout.get_or_insert_with(Box::default)
    }

    pub(in crate::names::types) fn new(typed: &TypedCrate, ordinary_may_be_missing: bool) -> Self {
        Self {
            prepared: Box::new(PreparedInstances {
                model: Model {
                    plan_destruction: true,
                    native_calls: true,
                    ..Model::default()
                },
                contracts: Some(ContractInputs::new(typed)),
                ordinary_may_be_missing,
                ..PreparedInstances::default()
            }),
            scratch: Scratch::new(typed.definitions.len()),
            planner: destruction::Planner::default(),
            layout: None,
            checks: CheckWork::default(),
            proof: Proof::default(),
            alignments: Alignments::default(),
            loans: Verifier::default(),
            roots: Vec::new(),
            visited: HashSet::default(),
            work: 1_000_000,
        }
    }

    pub(in crate::names::types) fn finish(
        self,
    ) -> (Box<PreparedInstances>, Option<Box<LayoutWork>>) {
        (self.prepared, self.layout)
    }

    pub(in crate::names::types) fn retained_storage(&self) -> usize {
        // The ordinary subtotal includes both model and move order storage.
        self.prepared.model.retained_storage() + self.prepared.order.storage()
            - self.prepared.ordinary_storage
            + self.prepared.indices.len() * size_of::<Option<NonZeroU32>>()
    }

    pub(in crate::names::types) fn collect(
        &mut self,
        checker: &mut Checker<'_>,
        def: DefId,
        instance: Option<&Instance>,
        methods: &mut Vec<(DefId, Option<TypeId>)>,
    ) -> Result<()> {
        let graph = checker.graph;
        let typed = &checker.typed;
        let function = typed.function_body(def).copied();
        let imported = typed.imported_bodies.get(&def).zip(instance);
        let generator = instance.and_then(|instance| {
            typed
                .generator_next_receiver(graph, def, instance.signature)
                .or_else(|| typed.future_poll_receiver(graph, def, instance.signature))
                .or_else(|| typed.coroutine_resume_receiver(graph, def, instance.signature))
                .map(|frame| (frame, instance))
        });
        if function.is_none() && imported.is_none() && generator.is_none() {
            return Ok(());
        }
        let prepared = &mut self.prepared;
        let model = &mut prepared.model;
        let before = model.retained_storage() + prepared.order.storage();
        let replayed = imported.is_some();
        if let Some((frame, instance)) = generator {
            typed.build_generator_resume(graph, (model, &mut self.scratch), frame, instance);
        } else if let Some((imported, instance)) = imported {
            typed.replay_imported_function(graph, (model, &mut self.scratch), instance, imported);
        } else if let Some(function) = &function {
            typed.build_function_with(graph, model, &mut self.scratch, function, instance);
        }
        let body = model.current_body()?;
        for local in model.locals(body) {
            Self::prepare_replayed_storage(checker, local.ty)?;
        }
        for value in &model.values[body.values.indices()] {
            if let Rvalue::Cast(Cast::RawPointer | Cast::ReferenceUnsize, input) = value.kind {
                // A pointer can reach lowering without a by-value use of
                // its pointee. An unsizing cast needs both exact tails to
                // select and construct the metadata.
                for pointer in [value.ty, model.value(body, input).ty] {
                    if let Shape::Pointer(_, pointee) | Shape::Reference(_, _, pointee) =
                        checker.typed.types.get(pointer)
                    {
                        Self::prepare_replayed_storage(checker, pointee)?;
                    }
                }
            } else {
                Self::prepare_replayed_storage(checker, value.ty)?;
            }
        }
        for projection in &model.projections[body.projections.indices()] {
            let owner = match projection.kind {
                ProjectionKind::Field { owner, .. } | ProjectionKind::OwnedDeref { owner } => owner,
                ProjectionKind::Dereference { .. } => projection.ty,
                _ => continue,
            };
            Self::prepare_replayed_storage(checker, owner)?;
            let typed = &checker.typed;
            if matches!(projection.kind, ProjectionKind::OwnedDeref { .. })
                && let Some((_, payload)) = typed.aggregates.box_storage(&typed.types, owner)
            {
                Self::prepare_replayed_storage(checker, payload)?;
            }
        }
        let typed = &checker.typed;
        if !replayed
            && let Some(function) = &function
            && (instance.is_none() || model.reference_operation.is_some())
        {
            typed.prove_function_regions(
                graph,
                model,
                function,
                prepared
                    .contracts
                    .as_ref()
                    .ok_or(crate::names::Missing("contracts"))?,
                &mut self.proof,
                &mut self.alignments,
            )?;
        }
        if let Some(instance) = instance {
            let index = model.bodies.len();
            model.bodies[index - 1].def = instance.symbol;
            let ordinal = instance.symbol.index() - graph.definitions.len();
            if prepared.indices.len() <= ordinal {
                prepared.indices.resize(ordinal + 1, None);
            }
            prepared.indices[ordinal] = NonZeroU32::new(u32::try_from(index)?);
        }
        let body = model.current_body()?;
        let source = body.source;
        let destroys = body.has(Body::DESTRUCTION);
        let types = &typed.types;
        let layout = if destroys {
            let owned = model
                .locals(body)
                .iter()
                .map(|local| local.ty)
                .chain(
                    model.values[body.values.indices()]
                        .iter()
                        .map(|value| value.ty),
                )
                .chain(
                    model.projections[body.projections.indices()]
                        .iter()
                        .map(|p| p.ty),
                );
            let work = self.layout.get_or_insert_with(Box::default);
            work.prepare_destruction_roots(
                typed,
                graph,
                owned.filter(|&ty| types.storage_needs_drop(ty)),
            )?;
            Some(&work.layouts)
        } else {
            None
        };
        let mut checks = Checks::new(graph, typed, layout).reuse(std::mem::take(&mut self.checks));
        checks.enable_borrow_checks();
        checks.enable_destructor_checks();
        checks.keep_body(model, &mut prepared.order)?;
        if let Some(layout) = layout {
            prepared.recipes.start_body(body.def);
            if instance.is_none() && !typed.aggregates.drop_arguments.is_empty() {
                self.planner
                    .reserve(graph, typed, layout, model, &mut prepared.recipes)?;
            }
            self.planner.prepare(
                graph,
                typed,
                layout,
                model,
                &mut prepared.recipes,
                checks.move_paths(),
            )?;
            Self::selected_roots(model, &mut self.roots);
        }
        if !replayed && generator.is_none() {
            self.loans.body(graph, typed, model, &self.proof, None)?;
        }
        checks.check_guard_aliases()?;
        self.checks = checks.into_work();
        if instance.is_none() {
            prepared.ordinary_storage +=
                model.retained_storage() + prepared.order.storage() - before;
        }
        self.collect_recipes(graph, source, methods)
    }

    fn prepare_replayed_storage(checker: &mut Checker<'_>, owner: TypeId) -> Result<()> {
        let typed = &checker.typed;
        if matches!(typed.types.get(owner), Shape::Aggregate(.., arguments) if arguments != List::EMPTY)
            && !typed.types.has_parameters(owner)
            && !typed.aggregates.has_applied_fields(owner)
        {
            // Replay may introduce an application through a pointer or a
            // projection after the regular application cursor passed it.
            checker.prepare_application(owner)?;
        }
        Ok(())
    }

    pub(in crate::names::types) fn callable_storage_recipe(
        &mut self,
        typed: &TypedCrate,
        graph: &Graph,
        source: Site,
        concrete: TypeId,
        table: bool,
        methods: &mut Vec<(DefId, Option<TypeId>)>,
    ) -> Result<RecipeId> {
        let work = self.layout.get_or_insert_with(Box::default);
        work.prepare_destruction_roots(typed, graph, [concrete].into_iter())?;
        let recipes = &mut self.prepared.recipes;
        recipes.start_table();
        let recipe = if table
            || work
                .layouts
                .get(concrete)
                .is_some_and(|layout| layout.size != 0)
        {
            recipes.select_table_entry(typed, &work.layouts, concrete, table)
        } else {
            recipes.select(typed, &work.layouts, concrete)
        }
        .map_err(|message| graph.type_diagnostic(source, message))?;
        self.roots.push(recipe);
        self.collect_recipes(graph, source, methods)?;
        Ok(recipe)
    }

    fn collect_recipes(
        &mut self,
        graph: &Graph,
        source: Site,
        methods: &mut Vec<(DefId, Option<TypeId>)>,
    ) -> Result<()> {
        let recipes = &self.prepared.recipes;
        while let Some(recipe) = self.roots.pop() {
            self.work = self.work.checked_sub(1).ok_or_else(|| {
                graph.type_diagnostic(source, "destructor recipe budget exhausted")
            })?;
            if !self.visited.insert(recipe) {
                continue;
            }
            let value = recipes.get(recipe);
            if let Some(method) = value.method {
                methods.push((method, value.method_type));
            }
            let next = self.roots.len();
            recipes.children(recipe, &mut self.roots);
            self.roots[next..].reverse();
        }
        Ok(())
    }

    fn selected_roots(model: &Model, roots: &mut Vec<RecipeId>) {
        let plans = &model.destruction;
        for block in model.blocks(model.bodies.last().unwrap()) {
            for statement in model.statements(block) {
                match statement.kind {
                    Instruction::Destroy(id) => roots.push(plans.operations[id as usize].recipe),
                    Instruction::DestroyParts(id) => {
                        let part = plans.partials[id as usize];
                        roots.extend(
                            plans.steps[part.start as usize..part.end as usize]
                                .iter()
                                .filter_map(|step| step.recipe()),
                        );
                    }
                    _ => {}
                }
            }
        }
    }
}

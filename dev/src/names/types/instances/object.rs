use super::super::constants::{TypedValue, object_tables::RuntimeTables};
use super::{
    Argument, BodyContext, BoundCall, Checker, DefId, Graph, HashMap, List, Missing, Region,
    Result, Selection, Shape, Site, TypeId, TypedCrate, Types, VecDeque, declarations, ir, regions,
    store,
};
use crate::names::external::CallTrait;
use crate::on_demand::OnDemand;
use declarations::traits::Application;
use regions::{Predicate, quantified::Clause};
use std::num::NonZeroU32;
use store::ObjectInputs;
mod method_targets;

type UpcastViews = HashMap<List, Box<[(List, List)]>>;

#[derive(Clone, Copy)]
pub(in crate::names::types) struct VirtualMethod {
    pub(in crate::names::types) bounds: List,
    pub(in crate::names::types) slot: u32,
    pub(in crate::names::types) signature: TypeId,
    pub(in crate::names::types) callable_layers: Option<u32>,
}

impl VirtualMethod {
    pub(in crate::names::types) fn symbol(index: usize) -> DefId {
        // Source definitions and ordinary instances grow from the low end.
        DefId::new(u32::MAX as usize - 1 - index)
    }

    pub(in crate::names::types) fn index(symbol: DefId, len: usize) -> Option<usize> {
        let index = u32::MAX as usize - 1 - symbol.index();
        (index < len).then_some(index)
    }
}

#[derive(Default)]
pub(in crate::names::types) struct Objects {
    pub(in crate::names::types) methods: Vec<VirtualMethod>,
    pub(in crate::names::types) tables: HashMap<(TypeId, List), ObjectTable>,
    pub(in crate::names::types) calls: HashMap<(DefId, Site), DefId>,
    pub(in crate::names::types) targets: Vec<CallableTarget>,
    pub(in crate::names::types) upcast_views: Option<Box<UpcastViews>>,
}

impl Objects {
    pub(super) fn callable_storage(&self) -> usize {
        self.calls.capacity() * size_of::<((DefId, Site), DefId)>()
            + self.targets.capacity() * size_of::<CallableTarget>()
            + self.methods.capacity() * size_of::<VirtualMethod>()
    }
}

pub(in crate::names::types) struct CallableTarget {
    pub(in crate::names::types) signature: TypeId,
    pub(in crate::names::types) callee: Option<DefId>,
    pub(in crate::names::types) receiver: CallableReceiver,
    pub(in crate::names::types) closure: Option<ClosureTarget>,
}

pub(in crate::names::types) struct ClosureTarget {
    pub(in crate::names::types) kind: CallTrait,
    pub(in crate::names::types) ordinal: Option<NonZeroU32>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::names::types) enum CallableReceiver {
    Borrowed(u32),
    ByValueFunction,
    DirectOwned(TypeId),
    Owned {
        environment: TypeId,
        recipe: Option<ir::RecipeId>,
        erased: bool,
    },
    Method {
        receiver: TypeId,
        target: DefId,
    },
}

#[derive(Clone, Copy)]
pub(super) enum AdapterSource {
    BoundCall {
        regions: List,
        open_body_first: bool,
    },
    ObjectTable(List),
}

impl CallableTarget {
    pub(super) const SYMBOL_BASE: usize = 1 << 30;

    pub(in crate::names::types) fn symbol(index: usize) -> DefId {
        DefId::new(Self::SYMBOL_BASE + index)
    }

    pub(in crate::names::types) fn index(symbol: DefId, len: usize) -> Option<usize> {
        let index = symbol.index().checked_sub(Self::SYMBOL_BASE)?;
        (index < len).then_some(index)
    }
}

pub(in crate::names::types) struct ObjectTable {
    pub(in crate::names::types) concrete: TypeId,
    pub(in crate::names::types) methods: Box<[Option<DefId>]>,
    pub(in crate::names::types) recipe: Option<ir::RecipeId>,
}

#[derive(Default)]
pub(super) struct ObjectWork {
    callables: HashMap<(List, u32, Option<u32>), DefId>,
    targets: HashMap<(TypeId, CallableReceiver, Option<CallTrait>, List), DefId>,
    targets_after_body: HashMap<DefId, Vec<usize>>,
    forward_after_body: HashMap<DefId, (Site, TypeId, List)>,
    slots: HashMap<List, HashMap<DefId, MethodSlots>>,
    pending: VecDeque<(TypeId, List, Site)>,
    callable_pending: VecDeque<(TypeId, List, Site)>,
    known: crate::fasthash::HashSet<(TypeId, List)>,
    concretes: HashMap<List, Vec<TypeId>>,
    upcasts: HashMap<List, Vec<(List, Site)>>,
    edges: crate::fasthash::HashSet<(List, List)>,
    regions: regions::substitute::Substituter,
    recipes: HashMap<(TypeId, bool), ir::RecipeId>,
    constant_tables: Option<Box<RuntimeTables>>,
}

#[derive(Clone, Copy)]
struct Slot {
    index: u32,
    parent: u32,
}

// The common case needs no allocation. Preserve trait order when a
// method appears more than once through different supertraits.
struct MethodSlots {
    first: Slot,
    additional: OnDemand<Vec<Slot>>,
}

impl MethodSlots {
    fn unique(&self) -> Option<u32> {
        self.additional
            .as_slice()
            .is_empty()
            .then_some(self.first.index)
    }

    fn iter(&self) -> impl Iterator<Item = &Slot> {
        std::iter::once(&self.first).chain(self.additional.as_slice())
    }
}

impl ObjectWork {
    fn request(
        &mut self,
        source: Site,
        concrete: TypeId,
        bounds: List,
        key: (TypeId, List),
        callable: bool,
    ) {
        if self.known.insert(key) {
            let work = if callable {
                &mut self.callable_pending
            } else {
                &mut self.pending
            };
            work.push_back((concrete, bounds, source));
        }
    }

    fn slot(
        &mut self,
        (graph, typed): (&Graph, &TypedCrate),
        bounds: List,
        runtime_key: List,
        method: DefId,
        arguments: List,
        regions: List,
    ) -> Option<u32> {
        let slots = self.method_slots(graph, typed, runtime_key, method)?;
        if let Some(index) = slots.unique() {
            return Some(index);
        }
        let args = &typed.types.arguments.get(arguments)[1..];
        let captures = typed.types.region_lists.get(regions);
        // Erasure preserves the order of the principal and supertraits.
        // Read the inputs of repeated methods from this call's semantic view.
        let bounds = typed.types.object_bound_list(bounds);
        let mut compatible = slots.iter().filter_map(|slot| {
            let inputs = bounds[slot.parent as usize].inputs()?;
            let required = typed.types.arguments.get(inputs.arguments);
            args.starts_with(required).then_some((slot.index, inputs))
        });
        let first = compatible.next()?;
        let Some(second) = compatible.next() else {
            return Some(first.0);
        };
        [first, second]
            .into_iter()
            .chain(compatible)
            .find_map(|(index, inputs)| {
                let required = typed.types.region_lists.get(inputs.lifetimes);
                (inputs.binders == 0 && captures.starts_with(required)).then_some(index)
            })
    }

    fn method_slots(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        runtime_key: List,
        method: DefId,
    ) -> Option<&MethodSlots> {
        use std::collections::hash_map::Entry;
        let slots = match self.slots.entry(runtime_key) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let mut slots = HashMap::default();
                for (index, (method, _, _, parent)) in typed
                    .traits
                    .object_slots(graph, &typed.types, runtime_key)
                    .enumerate()
                {
                    let slot = Slot {
                        index: u32::try_from(index).ok()?,
                        parent: u32::try_from(parent).ok()?,
                    };
                    match slots.entry(method) {
                        Entry::Vacant(entry) => {
                            entry.insert(MethodSlots {
                                first: slot,
                                additional: OnDemand::default(),
                            });
                        }
                        Entry::Occupied(mut entry) => {
                            entry.get_mut().additional.ensure().push(slot);
                        }
                    }
                }
                entry.insert(slots)
            }
        };
        slots.get(&method)
    }
}

impl Selection {
    pub(super) fn virtual_callable(
        &mut self,
        checker: &mut Checker<'_>,
        method: DefId,
        signature: TypeId,
        arguments: List,
        lifetimes: List,
    ) -> Option<DefId> {
        let typed = &mut checker.typed;
        let Some(&Argument::Type(subject)) = typed.types.arguments.get(arguments).first() else {
            return None;
        };
        let Shape::Object(_, bounds) = typed.types.get(subject.concrete()?) else {
            return None;
        };
        let work = self.object_work.get_or_insert_with(Box::default);
        let runtime_key = typed
            .types
            .intern_object_runtime_key(bounds, &mut work.regions);
        let slot = work.slot(
            (checker.graph, typed),
            bounds,
            runtime_key,
            method,
            arguments,
            lifetimes,
        )?;
        Some(self.intern_virtual_method(runtime_key, slot, signature, None))
    }

    fn intern_virtual_method(
        &mut self,
        bounds: List,
        slot: u32,
        signature: TypeId,
        callable_layers: Option<u32>,
    ) -> DefId {
        let work = self.object_work.get_or_insert_with(Box::default);
        let objects = self.instances.objects.get_or_insert_with(Box::default);
        *work
            .callables
            .entry((bounds, slot, callable_layers))
            .or_insert_with(|| {
                let symbol = VirtualMethod::symbol(objects.methods.len());
                objects.methods.push(VirtualMethod {
                    bounds,
                    slot,
                    signature,
                    callable_layers,
                });
                symbol
            })
    }

    pub(super) fn request_constant_tables(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        value: TypedValue,
    ) -> Result<()> {
        let typed = &checker.typed;
        // Folding prunes the initializer's executable dependencies, so its
        // retained value supplies the table dependencies of its relocations.
        let work = self.object_work.get_or_insert_with(Box::default);
        let tables = work
            .constant_tables
            .get_or_insert_with(Box::default)
            .collect(
                typed,
                typed.data.as_ref().ok_or(Missing("constant data"))?,
                value,
            )?;
        for (concrete, object) in tables {
            self.request_object_conversion(checker, source, concrete, object, false)?;
        }
        Ok(())
    }

    /// A client copies an imported constant's value, so it emits the virtual
    /// tables of that value's object references as rustc does.
    pub(super) fn request_imported_tables(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        def: DefId,
    ) -> Result<()> {
        let typed = &checker.typed;
        if !typed.types.has_object_types()
            || !matches!(checker.graph.def(def).kind, crate::names::Kind::Const)
        {
            return Ok(());
        }
        let Some(values) = typed.imported_value_graphs.get(&def) else {
            return Ok(());
        };
        let tables: Vec<_> = values.object_tables(typed).collect();
        for (concrete, object) in tables {
            self.request_object_conversion(checker, source, concrete, object, false)?;
        }
        Ok(())
    }

    pub(super) fn request_inline_tables(
        &mut self,
        checker: &mut Checker<'_>,
        def: DefId,
    ) -> Result<()> {
        let typed = &checker.typed;
        if !typed.types.has_object_types() || typed.inline_constants.is_none() {
            return Ok(());
        }
        let source = if let Some(body) = typed.function_body(def) {
            body.body
        } else if let Ok(index) = typed
            .initializers
            .binary_search_by_key(&def, |init| init.def)
        {
            typed.initializers[index].value
        } else {
            return Ok(());
        };
        let work = self.object_work.get_or_insert_with(Box::default);
        let values = work
            .constant_tables
            .get_or_insert_with(Box::default)
            .body_inline(
                typed,
                typed.data.as_ref().ok_or(Missing("constant data"))?,
                source,
            )?;
        for (source, value) in values {
            self.request_constant_tables(checker, source, value)?;
        }
        Ok(())
    }

    pub(super) fn object_tables_pending(&self) -> bool {
        self.object_work
            .as_ref()
            .is_some_and(|work| !work.pending.is_empty() || !work.callable_pending.is_empty())
    }

    pub(super) fn request_object_conversion(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        from: TypeId,
        to: TypeId,
        specialized: bool,
    ) -> Result<()> {
        let Shape::Object(_, target) = checker.typed.types.get(to) else {
            return Ok(());
        };
        let from = self.opaque_storage.reveal(
            checker,
            &mut self.terms,
            &mut self.trait_proof,
            source,
            from,
        )?;
        let types = &mut checker.typed.types;
        let work = self.object_work.get_or_insert_with(Box::default);
        let key = types.intern_object_runtime_key(target, &mut work.regions);
        if let Shape::Object(_, bounds) = types.get(from) {
            if types.portable_objects {
                return Ok(());
            }
            let bounds = types.intern_object_runtime_key(bounds, &mut work.regions);
            if bounds != key && work.edges.insert((bounds, key)) {
                work.upcasts
                    .entry(bounds)
                    .or_default()
                    .push((target, source));
                for &concrete in work.concretes.get(&bounds).into_iter().flatten() {
                    if work
                        .known
                        .insert((types.object_runtime_concrete(concrete), key))
                    {
                        work.pending.push_back((concrete, target, source));
                    }
                }
            }
        } else {
            let callable = specialized
                && types
                    .object_bound_list(target)
                    .iter()
                    .any(|bound| match *bound {
                        store::ObjectBound::Principal(def, _)
                        | store::ObjectBound::Supertrait(def, _) => {
                            checker.graph.call_trait(def).is_some()
                                || checker.graph.source_call_trait(def)
                        }
                        _ => false,
                    });
            let concrete_key = types.intern_object_runtime_concrete(from, &mut work.regions);
            work.request(source, from, target, (concrete_key, key), callable);
        }
        Ok(())
    }

    pub(super) fn next_callable_table(&mut self, checker: &mut Checker<'_>) -> Result<()> {
        if let Some(entry) = self
            .object_work
            .as_mut()
            .and_then(|work| work.callable_pending.pop_front())
        {
            self.build_object_table(checker, entry)?;
        }
        Ok(())
    }

    pub(super) fn next_object_table(&mut self, checker: &mut Checker<'_>) -> Result<bool> {
        if let Some((source, concrete, object)) = checker
            .typed
            .reflected_tables
            .get_mut()
            .and_then(VecDeque::pop_front)
        {
            self.request_object_conversion(checker, source, concrete, object, true)?;
            return Ok(true);
        }
        let Some(work) = self.object_work.as_mut() else {
            return Ok(false);
        };
        let Some(entry) = work
            .callable_pending
            .pop_front()
            .or_else(|| work.pending.pop_front())
        else {
            return Ok(false);
        };
        self.build_object_table(checker, entry)?;
        Ok(true)
    }

    fn build_object_table(
        &mut self,
        checker: &mut Checker<'_>,
        (concrete, bounds, source): (TypeId, List, Site),
    ) -> Result<()> {
        let key = checker.typed.types.object_runtime_key(bounds);
        let concrete_key = checker.typed.types.object_runtime_concrete(concrete);
        if checker.typed.types.portable_objects {
            self.select_object_views(checker, source, concrete, bounds, (concrete_key, key))?;
        }
        let work = self
            .object_work
            .as_mut()
            .ok_or(Missing("trait object work queue"))?;
        let types = &checker.typed.types;
        work.concretes.entry(key).or_default().push(concrete);
        for &(target, site) in work.upcasts.get(&key).into_iter().flatten() {
            if work
                .known
                .insert((concrete_key, types.object_runtime_key(target)))
            {
                work.pending.push_back((concrete, target, site));
            }
        }
        let count = checker
            .typed
            .traits
            .object_slots(checker.graph, &checker.typed.types, bounds)
            .count();
        self.budget = self.budget.checked_sub(count + 1).ok_or_else(|| {
            checker.error(source, "object table dependency work budget exhausted")
        })?;
        self.storage.charge(
            size_of::<((TypeId, List), ObjectTable)>() + count * size_of::<Option<DefId>>(),
            checker,
            source,
        )?;
        let slots = checker
            .typed
            .traits
            .object_slots(checker.graph, &checker.typed.types, bounds)
            .map(|(method, definition, inputs, _)| (method, definition, inputs))
            .collect::<Vec<_>>();
        let mut methods = Vec::with_capacity(slots.len());
        let peeled = self.peel_callable_target(checker, source, concrete, CallTrait::Once)?;
        let builtin_callable = matches!(
            checker.typed.types.get(peeled.leaf),
            Shape::Item(..) | Shape::Function { .. } | Shape::Closure(..)
        );
        // Adjacent methods of one trait view use the same implementation.
        // Select it once for this table and apply each method separately.
        let mut selected = None;
        for (method, definition, inputs) in slots {
            if let Some(kind) = checker.graph.call_trait(definition).or_else(|| {
                builtin_callable
                    .then(|| checker.graph.source_call_kind(definition))
                    .flatten()
            }) {
                methods.push(self.callable_table_entry(checker, source, concrete, kind, inputs)?);
                continue;
            }
            let inputs = self.object_slot_inputs(&mut checker.typed.types, definition, inputs);
            if !checker.object_method_applicable(
                source,
                method,
                definition,
                concrete,
                inputs,
                (&mut self.trait_proof, &mut self.terms),
            )? {
                methods.push(None);
                continue;
            }
            if let Some(symbol) = self.resumable_object_entry(checker, source, method, concrete)? {
                methods.push(Some(symbol));
                continue;
            }
            let mut arguments = vec![Argument::Type(concrete.into())];
            arguments.extend_from_slice(checker.typed.types.arguments.get(inputs.arguments));
            let arguments = checker.typed.types.arguments.intern(&arguments);
            let regions = inputs.lifetimes;
            let identity = self.resolve_trait_callable(
                checker,
                source,
                (method, arguments, regions),
                definition,
                Some(&mut selected),
            )?;
            let symbol = if checker.typed.templates.contains_key(&identity.0) {
                self.select(checker, source, identity, BodyContext::Concrete)?
            } else {
                self.push_ordinary(&checker.typed, identity.0)?;
                identity.0
            };
            let target = if checker.graph.source_call_kind(definition) == Some(CallTrait::Once) {
                self.consuming_method_target(checker, concrete, symbol)?
            } else {
                symbol
            };
            methods.push(Some(target));
        }
        let recipe = self.callable_storage_recipe(checker, source, concrete, true)?;
        self.instances
            .objects
            .get_or_insert_with(Box::default)
            .tables
            .insert(
                (concrete_key, key),
                ObjectTable {
                    concrete,
                    methods: methods.into_boxed_slice(),
                    recipe,
                },
            );
        Ok(())
    }

    fn select_object_views(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        concrete: TypeId,
        bounds: List,
        (concrete_key, key): (TypeId, List),
    ) -> Result<()> {
        let objects = self.instances.objects.get_or_insert_with(Box::default);
        let views = objects.upcast_views.get_or_insert_with(Box::default);
        let work = self
            .object_work
            .as_mut()
            .ok_or(Missing("trait object work queue"))?;
        let targets = match views.entry(key) {
            std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
            std::collections::hash_map::Entry::Vacant(entry) => {
                let targets = checker.portable_object_views(source, bounds)?;
                self.storage
                    .charge(targets.len() * size_of::<(List, List)>(), checker, source)?;
                entry.insert(
                    targets
                        .into_iter()
                        .map(|target| {
                            let key = checker
                                .typed
                                .types
                                .intern_object_runtime_key(target, &mut work.regions);
                            (target, key)
                        })
                        .collect(),
                )
            }
        };
        for &(target, key) in targets.iter() {
            work.request(source, concrete, target, (concrete_key, key), false);
        }
        Ok(())
    }

    fn object_slot_inputs(
        &mut self,
        types: &mut Types,
        definition: DefId,
        inputs: ObjectInputs,
    ) -> ObjectInputs {
        if inputs.binders == 0 {
            return inputs;
        }
        // Formation already proved the implementation for every opening.
        // An erased ABI needs only one representative of this application.
        let clause = Clause {
            regions: inputs.binders,
            predicate: Predicate::Trait(Application {
                definition,
                subject: store::UNIT,
                lifetimes: inputs.lifetimes,
                arguments: inputs.arguments,
            }),
        };
        self.regions.reset();
        let Predicate::Trait(goal) = clause.static_instance(types, &mut self.regions, &[]) else {
            unreachable!()
        };
        self.regions.reset();
        ObjectInputs {
            binders: 0,
            lifetimes: goal.lifetimes,
            arguments: goal.arguments,
        }
    }

    pub(super) fn ensure_storage_drop_properties(
        checker: &mut Checker<'_>,
        source: Site,
        ty: TypeId,
    ) -> Result<()> {
        if checker.typed.types.storage_needs_drop(ty)
            || checker.typed.types.storage_has_parameters(ty)
            || checker.storage_use_prepared(ty)
        {
            return Ok(());
        }
        checker.prepare_storage_use(ty)?;
        if checker.typed.types.storage_needs_drop(ty) || checker.storage_use_prepared(ty) {
            return Ok(());
        }
        // A concrete record interned during field substitution (for example,
        // the element of a Vec inside a Box payload) can precede the normal
        // application cursor with a provisional no-drop bit.
        let target = checker.typed.types.revealed(ty).unwrap_or(ty);
        let mut current = target;
        let mut wrappers = Vec::new();
        loop {
            match checker.typed.types.get(current) {
                Shape::Slice(element) => {
                    wrappers.push(current);
                    current = element;
                }
                Shape::Pattern(base, _) => {
                    wrappers.push(current);
                    current = base;
                }
                Shape::Closure(_, _, _, env) => {
                    wrappers.push(current);
                    current = env;
                }
                _ => break,
            }
        }
        checker
            .with_demanded_storage(|checker| checker.require_storage_properties(source, current))?;
        for wrapper in wrappers.into_iter().rev() {
            checker.typed.types.refresh_properties(wrapper);
        }
        if target != ty {
            checker.typed.types.refresh_properties(ty);
        }
        Ok(())
    }

    pub(super) fn callable_storage_recipe(
        &mut self,
        checker: &mut Checker<'_>,
        source: Site,
        concrete: TypeId,
        table: bool,
    ) -> Result<Option<ir::RecipeId>> {
        // Specializing drop glue can introduce a record whose fields
        // (including an unsized tail) have not acquired drop properties yet.
        checker.prepare_applications()?;
        Self::ensure_storage_drop_properties(checker, source, concrete)?;
        if !checker.typed.types.storage_needs_drop(concrete) {
            return Ok(None);
        }
        let owner = if table {
            checker.typed.types.object_runtime_concrete(concrete)
        } else {
            concrete
        };
        let key = (owner, table);
        let work = self.object_work.get_or_insert_with(Box::default);
        if let Some(&recipe) = work.recipes.get(&key) {
            return Ok(Some(recipe));
        }
        self.opaque_storage
            .complete(checker, &mut self.terms, &mut self.trait_proof)?;
        checker.prepare_applications()?;
        // A callable can acquire an environment with drop obligations
        // when its opaque captures are specialized. Earlier bodies may
        // already have completed without requesting cleanup plans.
        let cleanups = self
            .cleanups
            .get_or_insert_with(|| Box::new(ir::CleanupDemand::new(&checker.typed, true)));
        let start = self.methods.len();
        let recipe = cleanups.callable_storage_recipe(
            checker,
            source,
            concrete,
            table,
            &mut self.methods,
        )?;
        // An enclosing body can still have cleanup methods queued when
        // one of its destructors requests a storage recipe of its own.
        for index in start..self.methods.len() {
            let (method, owner) = self.methods[index];
            if let Some(owner) = owner {
                self.select_drop(checker, method, owner)?;
            } else {
                self.push_ordinary(&checker.typed, method)?;
            }
        }
        self.methods.truncate(start);
        self.object_work
            .as_mut()
            .ok_or(Missing("trait object work queue"))?
            .recipes
            .insert(key, recipe);
        Ok(Some(recipe))
    }
}

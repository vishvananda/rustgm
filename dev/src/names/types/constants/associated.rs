use super::super::declarations::generics::{Argument, ConstArgument};
use super::super::declarations::receivers::OwnerKind;
use super::super::declarations::traits::constants::{
    ConstantDispatch, ConstantImpl, ConstantOperand, ConstantUse,
};
use super::control::ConstantFrame;
use super::{
    Checker, Data, DefId, Evaluation, Function, HashMap, HashSet, Key, LocationRoot, Missing,
    NamedValue, Region, RegionFact, RegionOrigin, RegionUnit, Result, Sequence, Shape, Site,
    Syntax, Task, TypeId, TypedCrate, TypedValue, Types, Value, instances, products, query,
    regions, store,
};
use crate::names::types::FactResult;

mod dependencies;
pub(super) mod patterns;
mod selection;

type DependentSelections =
    HashMap<(selection::DependencyOwner, Option<Site>, ConstantUse), ConstantDispatch>;

#[derive(Default)]
pub(in crate::names::types) struct Values {
    by_selection: HashMap<(ConstantUse, Option<Site>), u32>,
    instances: Vec<SelectedValue>,
    active: Vec<(u32, Option<ReplayScope>)>,
    dependencies: dependencies::Checks,
    dependent_selections: Option<Box<DependentSelections>>,
    instantiated_selections:
        Option<Box<HashMap<(ConstantUse, ConstantDispatch), ConstantDispatch>>>,
    scopes: Option<Box<selection::ReplayScopes>>,
    inspection: Option<Box<Inspection>>,
    pub(super) expressions: HashMap<(DefId, ConstantOperand), (u32, TypeId)>,
}

#[derive(Clone, Copy)]
pub(super) struct ReplayScope {
    body: Site,
    blame: Site,
}

#[derive(Clone, Copy)]
struct SelectedValue {
    dispatch: ConstantDispatch,
    value: Option<Value>,
    inspection_type: Option<TypeId>,
}

#[derive(Default)]
struct Inspection {
    replayed: HashSet<u32>,
    written: HashMap<u32, ConstantUse>,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::names::types) enum ConstantCallable {
    Ordinary(DefId),
    Specialized(TypeId),
}

#[derive(Default)]
pub(in crate::names::types) struct RuntimeConstants {
    initializers: Option<HashMap<usize, Value>>,
    products: HashSet<u32>,
    references: HashSet<u32>,
    images: HashSet<u32>,
    pending: Vec<Value>,
    known: HashSet<ConstantCallable>,
    pub(in crate::names::types) callables: Vec<(Site, ConstantCallable)>,
}

impl RuntimeConstants {
    pub(in crate::names::types) fn collect_value(&mut self, data: &Data, site: Site, value: Value) {
        self.walk(&data.products, Some(site), value, |index| {
            data.named.get(index).map(|entry| entry.value.value)
        });
    }

    pub(in crate::names::types) fn static_backing(data: &Data, exports: &[DefId]) -> Vec<DefId> {
        let mut work = Self::default();
        let mut backing = HashSet::default();
        for &def in exports {
            if let Some(entry) = data.local_named(def) {
                work.walk(&data.products, None, entry.value.value, |index| {
                    backing.insert(index).then(|| data.named[index].value.value)
                });
            }
        }
        backing
            .into_iter()
            .map(|index| data.named[index].def)
            .collect()
    }

    fn walk(
        &mut self,
        products: &products::Products,
        site: Option<Site>,
        value: Value,
        mut static_value: impl FnMut(usize) -> Option<Value>,
    ) {
        self.pending.push(value);
        while let Some(value) = self.pending.pop() {
            let callable = match value {
                Value::Function(def) | Value::Constructor(_, def) => {
                    ConstantCallable::Ordinary(def)
                }
                Value::SpecializedFunction(ty) => ConstantCallable::Specialized(ty),
                Value::Product(id) if self.products.insert(id) => {
                    match products.product(id).1 {
                        Sequence::Fields(fields) => self.pending.extend(fields.iter().rev()),
                        Sequence::Union(_, value) => self.pending.push(value),
                        Sequence::Repeat(element, length) if length != 0 => {
                            self.pending.push(element);
                        }
                        Sequence::Repeat(..) => {}
                    }
                    continue;
                }
                Value::Reference(id) if self.references.insert(id) => {
                    let place = products.referent(id);
                    if let Some(origin) = place.origin {
                        match products.location(origin).root {
                            LocationRoot::Static(index) => {
                                self.pending.extend(static_value(index as usize));
                            }
                            LocationRoot::Local(_) | LocationRoot::ImportedStatic(_) => {}
                            LocationRoot::Referent(root) => {
                                self.pending.push(Value::Reference(root));
                            }
                        }
                    } else {
                        self.pending.push(place.value);
                    }
                    continue;
                }
                Value::Pointer(id) => {
                    if let Some(id) = products.pointer(id).address.referent() {
                        self.pending.push(Value::Reference(id));
                    }
                    continue;
                }
                Value::Image(id) if self.images.insert(id) => {
                    self.pending.extend(
                        products
                            .image(id)
                            .relocations()
                            .map(|(_, _, _, value)| value),
                    );
                    continue;
                }
                _ => continue,
            };
            if let Some(site) = site
                && self.known.insert(callable)
            {
                self.callables.push((site, callable));
            }
        }
    }
}

impl Values {
    pub(super) fn inspection_selections(
        &self,
    ) -> impl Iterator<Item = (ConstantUse, Option<Site>, Option<TypedValue>)> + '_ {
        self.by_selection
            .iter()
            .flat_map(|(&(selected, owner), &id)| {
                let entry = self.instances[id as usize];
                let completed = entry.value.map(|value| {
                    let typed = entry.inspection_type.map(|ty| TypedValue { ty, value });
                    (selected, owner, typed)
                });
                let written = self
                    .inspection
                    .as_ref()
                    .and_then(|inspection| inspection.written.get(&id))
                    .map(|&written| (written, owner, None));
                [completed, written].into_iter().flatten()
            })
    }

    pub(super) fn get(&self, body: DefId, operand: ConstantOperand) -> Option<(u32, TypedValue)> {
        let &(id, ty) = self.expressions.get(&(body, operand))?;
        let value = self.instances[id as usize];
        Some((
            id,
            TypedValue {
                ty,
                value: value.value?,
            },
        ))
    }

    pub(super) fn retained_values(&self) -> impl Iterator<Item = TypedValue> + '_ {
        self.expressions
            .values()
            .filter_map(|&(id, ty)| {
                let value = self.instances[id as usize].value?;
                Some(TypedValue { ty, value })
            })
            .chain(self.instances.iter().filter_map(|entry| {
                Some(TypedValue {
                    ty: entry.inspection_type?,
                    value: entry.value?,
                })
            }))
    }

    fn release_queries(&mut self) {
        self.by_selection = HashMap::default();
        self.active = Vec::new();
        self.dependencies = dependencies::Checks::default();
        self.dependent_selections = None;
        self.instantiated_selections = None;
        self.scopes = None;
    }
}

impl Checker<'_> {
    pub(in crate::names::types) fn evaluate_runtime_associated_constants(
        &mut self,
        instances: &instances::Instances,
        first: usize,
        work: &mut RuntimeConstants,
    ) -> Result<()> {
        let mut data = self.typed.data.take().unwrap_or_default();
        let mut evaluation = Evaluation::with_access(query::Access::Complete(self));
        std::mem::swap(&mut evaluation.products, &mut data.products);
        std::mem::swap(&mut evaluation.associated_values, &mut data.associated);
        evaluation.initializers = work.initializers.take().unwrap_or_else(|| {
            data.named
                .iter()
                .enumerate()
                .filter_map(|(i, entry)| {
                    let value = entry.value.value;
                    (!matches!(value, Value::Unfilled)).then_some((i, value))
                })
                .collect()
        });
        let mut added = Vec::new();
        for demand in &instances.constant_demands[first..] {
            let scope = evaluation.replay_scope(demand.source);
            let id = evaluation.associated_id(demand.dispatch, scope);
            let body = demand
                .body
                .index()
                .checked_sub(evaluation.checker.graph.definitions.len())
                .and_then(|index| instances.bodies.get(index))
                .map_or(demand.body, |instance| instance.def);
            evaluation
                .tasks
                .push(Task::Associated(id, Some(body), scope));
            let value = evaluation.evaluate_tasks(demand.source, false)?;
            added.push(TypedValue {
                ty: demand.ty,
                value,
            });
            if matches!(
                value,
                Value::Function(_)
                    | Value::SpecializedFunction(_)
                    | Value::Constructor(..)
                    | Value::Product(_)
                    | Value::Reference(_)
                    | Value::Pointer(_)
                    | Value::Image(_)
            ) {
                work.walk(&evaluation.products, Some(demand.source), value, |index| {
                    evaluation.initializers.get(&index).copied()
                });
            }
            evaluation
                .associated_values
                .as_mut()
                .ok_or(Missing("associated values"))?
                .expressions
                .insert((demand.body, demand.operand), (id, demand.ty));
        }
        evaluation.check_packed_borrows()?;
        work.initializers = Some(std::mem::take(&mut evaluation.initializers));
        data.products = std::mem::take(&mut evaluation.products);
        data.associated = evaluation.associated_values.take();
        drop(evaluation);
        self.typed.data = Some(data);
        self.prepare_constant_values(&added)?;
        Ok(())
    }

    pub(in crate::names::types) fn finish_runtime_associated_constants(&mut self, used: bool) {
        if let Some(data) = &mut self.typed.data {
            if !used {
                data.associated = None;
            } else if let Some(values) = &mut data.associated {
                values.release_queries();
            }
        }
    }
}

impl Evaluation<'_, '_> {
    pub(super) fn complete_source_associated(&mut self) -> Result<()> {
        let query::Access::Complete(checker) = &mut self.checker else {
            return Ok(());
        };
        let Some(constants) = &mut checker.typed.traits.constants else {
            return Ok(());
        };
        for site in std::mem::take(&mut constants.inspection_uses) {
            let Some((declared, Some(dispatch))) = self.associated_use(site) else {
                continue;
            };
            if selection::parameterized_arguments(
                &self.checker.typed.types,
                dispatch.selected.arguments,
            ) {
                continue;
            }
            let scope = self.replay_scope(site);
            self.queue_selected_constant(declared, dispatch, None, scope)?;
            self.evaluate_tasks(site, false)?;
        }
        Ok(())
    }

    pub(super) fn check_source_constant_premises(&mut self) -> Result<()> {
        let Some(constants) = &self.checker.typed.traits.constants else {
            return Ok(());
        };
        let sources = constants.replay_expressions().to_vec();
        for site in sources {
            let Some((_, Some(dispatch))) = self.associated_use(site) else {
                continue;
            };
            let scope = self.replay_scope(site);
            self.check_dependencies(site, dispatch, dependencies::Check::Source, None, scope)?;
        }
        Ok(())
    }

    pub(super) fn folded_definitions(&self, named: &[NamedValue]) -> HashSet<DefId> {
        let mut work = RuntimeConstants::default();
        let mut folded = HashSet::default();
        for &index in &self.initializer_calls {
            let Some(entry) = named.get(index) else {
                continue;
            };
            // For this query we need to know whether each root contains a
            // callable, including those inside otherwise shared products.
            work.known.clear();
            work.products.clear();
            work.references.clear();
            work.images.clear();
            work.callables.clear();
            work.walk(
                &self.products,
                Some(self.checker.typed.initializers[index].value),
                entry.value.value,
                |index| self.initializers.get(&index).copied(),
            );
            if work.callables.is_empty() {
                folded.insert(entry.def);
            }
        }
        folded
    }

    pub(super) fn pattern_constant(&mut self, source: Site, def: DefId) -> Result<(Value, Site)> {
        if self.checker.typed.has_imported_constant(def) {
            return Ok((self.metadata_constant(source, def)?, source));
        }
        let floor = self.tasks.len();
        if let Some((declared, dispatch)) = self.associated_use(source) {
            let scope = self.replay_scope(source);
            let (dispatch, _) =
                self.resolve_associated_use(source, declared, dispatch, None, scope)?;
            self.pattern_replay.load(&mut self.checker);
            let (written, dispatch) = self
                .pattern_replay
                .selection(&mut self.checker, source, declared, dispatch)?
                .map_or((None, dispatch), |(written, dispatch)| {
                    (Some(written), dispatch)
                });
            self.check_dependencies(source, dispatch, dependencies::Check::Pattern, None, scope)?;
            let id = self.queue_selected_constant(declared, dispatch, written, scope)?;
            let value = self.evaluate_tasks_above(source, false, floor)?;
            self.retain_written_pattern(source, id)?;
            return Ok((value, source));
        }
        let index = self
            .checker
            .typed
            .initializers
            .binary_search_by_key(&def, |init| init.def)
            .map_err(|_| {
                self.checker
                    .error(source, "pattern constant has no initializer")
            })?;
        let value = self.checker.typed.initializers[index].value;
        self.tasks.push(Task::Need(Key::Initializer(index)));
        Ok((self.evaluate_tasks_above(value, false, floor)?, value))
    }

    fn retain_written_pattern(&mut self, source: Site, id: u32) -> FactResult<()> {
        let values = self
            .associated_values
            .as_mut()
            .ok_or(Missing("associated constant values"))?;
        let Some(inspection) = &mut values.inspection else {
            return Ok(());
        };
        if !inspection.replayed.contains(&id) {
            return Ok(());
        }
        let selected = values.instances[id as usize].dispatch.selected;
        let typed = &self.checker.typed;
        if !typed
            .traits
            .constant_owner(selected.declaration)
            .is_some_and(|owner| matches!(owner.kind, OwnerKind::Inherent))
        {
            return Ok(());
        }
        let constants = typed.traits.constants()?;
        if let Some(written) = constants.written_use(source)
            && written != selected
        {
            // A projected pattern keeps the source application's identity.
            // Its value computation uses the captures opened for the initializer.
            inspection.written.entry(id).or_insert(written);
        }
        Ok(())
    }

    pub(super) fn complete_initializers(
        &mut self,
        retain: bool,
        check: bool,
    ) -> Result<Vec<NamedValue>> {
        let count = self.checker.typed.initializers.len();
        self.check_closed_alias_cycles()?;
        let mut named = Vec::new();
        if retain {
            named.reserve(count);
        }
        for index in 0..count {
            let init = self.checker.typed.initializers[index];
            let typed = &self.checker.typed;
            let key = Key::Initializer(index);
            let value = if typed.traits.constant_owner(init.def).is_some() {
                self.validate(key, init.value)?;
                Value::Unfilled
            } else if retain
                || check
                || typed
                    .traits
                    .constants
                    .as_ref()
                    .is_some_and(|facts| facts.compile_time_roots.contains(&init.value))
            {
                let mark = self.products.location_mark();
                let value = self.evaluate(key, init.value)?;
                self.products.retire_locations(mark);
                value
            } else {
                Value::Unfilled
            };
            if retain {
                named.push(NamedValue::new(init, value));
            }
        }
        Ok(named)
    }

    fn check_closed_alias_cycles(&self) -> Result<()> {
        let typed = &self.checker.typed;
        let Some(facts) = &typed.traits.constants else {
            return Ok(());
        };
        let mut edges = HashMap::default();
        for init in &typed.initializers {
            if !typed
                .traits
                .constant_owner(init.def)
                .is_some_and(|owner| matches!(owner.kind, OwnerKind::Inherent))
            {
                continue;
            }
            let mut value = init.value;
            while let Syntax::Group(inner) | Syntax::Attributed(_, _, inner) =
                self.checker.syntax(value)
            {
                value = value.child(inner);
            }
            if let Some((_, Some(dispatch))) = facts.use_at(value)
                && dispatch.selected.arguments == store::List::EMPTY
                && dispatch.selected.lifetimes == store::List::EMPTY
                && typed
                    .traits
                    .constant_owner(dispatch.selected.declaration)
                    .is_some_and(|owner| matches!(owner.kind, OwnerKind::Inherent))
            {
                edges.insert(init.def, (dispatch.selected.declaration, value));
            }
        }
        let mut done = HashSet::default();
        let mut active = HashSet::default();
        for init in &typed.initializers {
            let mut def = init.def;
            while let Some(&(next, site)) = edges.get(&def) {
                if done.contains(&def) {
                    break;
                }
                if !active.insert(def) {
                    return Err(self.checker.error(site, "cycle in closed constant aliases"));
                }
                def = next;
            }
            done.extend(active.drain());
        }
        Ok(())
    }

    pub(super) fn has_associated_use(&self, site: Site) -> bool {
        self.checker
            .typed
            .traits
            .constants
            .as_ref()
            .is_some_and(|facts| facts.contains_use(site))
    }

    pub(super) fn symbolic_associated_path(&self, key: Key, site: Site) -> bool {
        if self.has_associated_use(site) {
            return true;
        }
        let Key::Initializer(index) = key else {
            return false;
        };
        let typed = &self.checker.typed;
        typed
            .traits
            .constant_owner(typed.initializers[index].def)
            .is_some()
            && self.const_parameter_at(site).is_some()
    }

    pub(super) fn executed_associated_initializer(&self) -> Option<Site> {
        let def = self.active_dispatch()?.selected.declaration;
        let index = self
            .checker
            .typed
            .initializers
            .binary_search_by_key(&def, |init| init.def)
            .ok()?;
        Some(self.checker.typed.initializers[index].value)
    }

    pub(super) fn active_associated(&self) -> bool {
        self.associated_values
            .as_ref()
            .is_some_and(|values| !values.active.is_empty())
    }

    pub(super) fn clear_associated_work(&mut self) {
        if let Some(values) = &mut self.associated_values {
            values.active.clear();
        }
    }

    pub(super) fn associated_parameter(&self, def: DefId) -> Option<ConstArgument> {
        self.selected_parameter(self.active_dispatch()?.selected, def)
    }

    pub(super) fn selected_parameter(
        &self,
        selected: ConstantUse,
        def: DefId,
    ) -> Option<ConstArgument> {
        let typed = &self.checker.typed;
        let owner = typed.traits.constant_owner(selected.declaration)?;
        let arguments = typed.types.arguments.get(selected.arguments);
        let argument = match owner.kind {
            OwnerKind::Trait(definition) => {
                self.checker
                    .generics
                    .argument(definition, &arguments[1..], def)
            }
            _ => self
                .checker
                .generics
                .argument(owner.self_def, arguments, def),
        };
        match argument {
            Some(Argument::Const(value)) if value.is_closed() => Some(value),
            _ => None,
        }
    }

    fn associated_id(&mut self, dispatch: ConstantDispatch, scope: Option<ReplayScope>) -> u32 {
        let owner = scope
            .filter(|_| dispatch.selected.has_regions(&self.checker.typed.types))
            .map(|scope| scope.body);
        let values = self.associated_values.get_or_insert_with(Box::default);
        *values
            .by_selection
            .entry((dispatch.selected, owner))
            .or_insert_with(|| {
                let id = crate::arena_index::offset(values.instances.len());
                values.instances.push(SelectedValue {
                    dispatch,
                    value: None,
                    inspection_type: None,
                });
                id
            })
    }

    pub(super) fn start_associated(
        &mut self,
        id: u32,
        source: Site,
        body: Option<DefId>,
        scope: Option<ReplayScope>,
    ) -> Result<()> {
        let value = self
            .associated_values
            .as_ref()
            .ok_or(Missing("associated values"))?
            .instances[id as usize];
        if let Some(value) = value.value {
            self.values.push(value);
            return Ok(());
        }
        if self
            .checker
            .graph
            .def(value.dispatch.selected.declaration)
            .site
            .is_none()
        {
            return self.start_imported_associated(id, source, value.dispatch, scope);
        }
        self.check_dependencies(
            source,
            value.dispatch,
            dependencies::Check::Value,
            body,
            scope,
        )?;
        let typed = &self.checker.typed;
        let index = typed
            .initializers
            .binary_search_by_key(&value.dispatch.selected.declaration, |init| init.def)
            .map_err(|_| {
                self.checker
                    .error(source, "selected associated constant has no initializer")
            })?;
        let init = typed.initializers[index];
        if !self.active.insert(Key::Associated(id)) {
            return Err(self
                .checker
                .error(init.value, "cycle in associated constant dependencies"));
        }
        self.associated_values
            .as_mut()
            .ok_or(Missing("associated values"))?
            .active
            .push((id, scope));
        self.tasks.push(Task::CompleteAssociated(id));
        self.root(Key::Initializer(index), init.value)
    }

    pub(super) fn finish_associated(&mut self, id: u32) -> Result<()> {
        let inspect = self.checker.constants.inspect
            && self.checker.typed.source_constant_ids.is_none()
            && self.control.as_ref().is_some_and(|control| {
                matches!(control.calls.last(), Some((_, ConstantFrame::Callable(_))))
            });
        let value = *self.values.last().ok_or(Missing("operand"))?;
        let mut inspection_type = None;
        if (self.checker.constants.inspect || self.lifetimes.has_transient_borrows)
            && let Some(root) = self.executed_associated_initializer()
        {
            let ty = self.specialized_constant_type(root)?;
            self.validate_retained_storage(root, ty, value)?;
            inspection_type = inspect.then_some(ty);
        }
        self.products.share(value);
        let values = self
            .associated_values
            .as_mut()
            .ok_or(Missing("associated values"))?;
        let active = values.active.pop();
        debug_assert_eq!(active.map(|(id, _)| id), Some(id));
        self.active.remove(&Key::Associated(id));
        values.instances[id as usize].value = Some(value);
        values.instances[id as usize].inspection_type = inspection_type;
        Ok(())
    }

    fn start_imported_associated(
        &mut self,
        id: u32,
        site: Site,
        dispatch: ConstantDispatch,
        scope: Option<ReplayScope>,
    ) -> Result<()> {
        let selected = dispatch.selected;
        let def = selected.declaration;
        if let query::Access::Query(checker) | query::Access::Complete(checker) = &mut self.checker
        {
            // A checked dispatch can reach the initializer without querying
            // its impl. Load the frame that binds the body type parameters.
            if let Some(implementation) = dispatch.implementation
                && let Some(owner) = checker.typed.traits.constant_owner(def)
                && let OwnerKind::TraitImpl(definition) = owner.kind
                && checker.typed.traits.constant_impl(owner.self_def).is_none()
                && let Some(&Argument::Type(subject)) = checker
                    .typed
                    .types
                    .arguments
                    .get(implementation.trait_arguments)
                    .first()
            {
                checker.demand_impls_for_subject(site, definition, subject.resolved_type()?)?;
            }
            checker.demand_imported_body(def, site)?;
        }
        let body = self
            .checker
            .typed
            .imported_bodies
            .get(&def)
            .cloned()
            .ok_or_else(|| {
                self.checker.error(
                    site,
                    "selected metadata associated constant has no initializer",
                )
            })?;
        let control = self.control.get_or_insert_with(Box::default);
        if control.calls.len() >= 128 {
            return Err(self
                .checker
                .error(site, "constant execution frame limit exceeded"));
        }
        if !self.active.insert(Key::Associated(id)) {
            return Err(self
                .checker
                .error(site, "cycle in associated constant dependencies"));
        }
        self.associated_values
            .as_mut()
            .ok_or(Missing("associated values"))?
            .active
            .push((id, scope));
        control
            .calls
            .push((site, ConstantFrame::Associated(selected)));
        let mut steps = 1_000_000;
        let result = body
            .execute_constant(self, site, &[], &mut steps)
            .and_then(|value| {
                let ty = self.metadata_type(site, self.checker.typed.definition_type(def)?)?;
                self.validate_retained_storage(site, ty, value)?;
                Ok(value)
            });
        self.control
            .as_mut()
            .ok_or(Missing("constant evaluation control state"))?
            .calls
            .pop();
        self.values.push(result?);
        self.finish_associated(id)
    }

    pub(in crate::names::types) fn metadata_associated_constant(
        &mut self,
        site: Site,
        id: u32,
    ) -> Result<Value> {
        let operand = self.checker.typed.traits.constants()?.imported_use(id);
        let declared = operand.declared;
        let dispatch = operand.selected;
        let scope = self.replay_scope(site);
        let frame = self
            .control
            .as_ref()
            .and_then(|control| control.calls.last())
            .map(|&(_, frame)| frame);
        let dispatch = match frame {
            Some(ConstantFrame::Associated(_)) => {
                self.resolve_associated_use(
                    site,
                    declared,
                    dispatch,
                    self.active_dispatch(),
                    scope,
                )?
                .0
            }
            _ if dispatch.is_some() => {
                self.specialize_call_dispatch(site, dispatch.ok_or(Missing("dispatch"))?)?
            }
            _ => self.select_associated_dependency(site, declared, None, scope)?,
        };
        let floor = self.tasks.len();
        let id = self.associated_id(dispatch, scope);
        self.tasks.push(Task::Associated(id, None, scope));
        self.evaluate_tasks_above(site, false, floor)
    }

    pub(super) fn queue_associated_use(&mut self, site: Site) -> Result<bool> {
        let Some((declared, dispatch)) = self.associated_use(site) else {
            return Ok(false);
        };
        let scope = self.replay_scope(site);
        let (dispatch, independently_selected) =
            self.resolve_associated_use(site, declared, dispatch, self.active_dispatch(), scope)?;
        let dispatch = self.specialize_call_dispatch(site, dispatch)?;
        if independently_selected
            && self.checker.constants.inspect
            && let Some(scope) = scope
            && dispatch.selected.has_regions(&self.checker.typed.types)
            && let Some(values) = &mut self.associated_values
            && let Some(&(parent, _)) = values.active.last()
        {
            values
                .inspection
                .get_or_insert_with(Box::default)
                .replayed
                .insert(parent);
            if let query::Access::Query(checker) | query::Access::Complete(checker) =
                &mut self.checker
            {
                checker.publish_constant_computation(
                    scope.body,
                    values.instances[parent as usize].dispatch.selected,
                    dispatch,
                )?;
            }
        }
        if independently_selected
            && self.checker.inspect_traits
            && let query::Access::Query(checker) | query::Access::Complete(checker) =
                &mut self.checker
        {
            checker
                .typed
                .traits
                .constants_mut()?
                .concrete_dependencies
                .get_or_insert_with(Box::default)
                .insert(site);
        }
        self.queue_selected_constant(declared, dispatch, None, scope)?;
        Ok(true)
    }

    fn associated_use(&self, site: Site) -> Option<(ConstantUse, Option<ConstantDispatch>)> {
        self.checker.typed.traits.constants.as_ref()?.use_at(site)
    }

    fn active_dispatch(&self) -> Option<ConstantDispatch> {
        let values = self.associated_values.as_ref()?;
        Some(values.instances[values.active.last()?.0 as usize].dispatch)
    }

    fn replay_scope(&self, site: Site) -> Option<ReplayScope> {
        if let Some((_, scope)) = self
            .associated_values
            .as_ref()
            .and_then(|values| values.active.last())
        {
            return *scope;
        }
        let (body, blame) = self
            .checker
            .typed
            .traits
            .constants
            .as_ref()?
            .replay_scope(site)?;
        Some(ReplayScope { body, blame })
    }

    fn resolve_associated_use(
        &mut self,
        site: Site,
        declared: ConstantUse,
        dispatch: Option<ConstantDispatch>,
        parent: Option<ConstantDispatch>,
        scope: Option<ReplayScope>,
    ) -> Result<(ConstantDispatch, bool)> {
        let (dispatch, independently_selected) = if let Some(dispatch) = dispatch {
            let dispatch = match parent {
                Some(parent) => self.instantiate_associated_dependency(site, dispatch, parent)?,
                None => dispatch,
            };
            (dispatch, false)
        } else if let Some(dispatch) = self.associated_use_in_default(declared, parent) {
            (dispatch, false)
        } else {
            if parent.is_none()
                && self.instance.is_none()
                && self
                    .control
                    .as_ref()
                    .is_none_or(|control| control.calls.is_empty())
            {
                return Err(self.checker.error(site, selection::SYMBOLIC));
            }
            (
                self.select_associated_dependency(site, declared, parent, scope)?,
                true,
            )
        };
        if let Some(selection) = dispatch.implementation
            && let query::Access::Query(checker) = &mut self.checker
        {
            checker.check_early_constant_override(
                declared.declaration,
                dispatch.selected.declaration,
                selection.owner,
                None,
            )?;
        }
        Ok((dispatch, independently_selected))
    }

    fn queue_selected_constant(
        &mut self,
        declared: ConstantUse,
        dispatch: ConstantDispatch,
        written: Option<ConstantUse>,
        scope: Option<ReplayScope>,
    ) -> FactResult<u32> {
        let typed = &self.checker.typed;
        if self.checker.inspect_traits
            && matches!(
                typed
                    .traits
                    .constant_owner(declared.declaration)
                    .ok_or(Missing("declared constant owner"))?
                    .kind,
                OwnerKind::Trait(_)
            )
        {
            let declared = written.unwrap_or_else(|| {
                dispatch.implementation.map_or(declared, |implementation| {
                    implementation.member(declared.declaration)
                })
            });
            self.record_associated_dispatch(declared, dispatch.selected)?;
        }
        let id = self.associated_id(dispatch, scope);
        self.tasks.push(Task::Associated(id, None, scope));
        Ok(id)
    }

    fn record_associated_dispatch(
        &mut self,
        declared: ConstantUse,
        selected: ConstantUse,
    ) -> FactResult<()> {
        if let query::Access::Query(checker) | query::Access::Complete(checker) = &mut self.checker
        {
            // Nested declaration queries may suspend this evaluator and use
            // another value arena. Selections refer to canonical type and
            // declaration IDs, so their inspection evidence belongs to the crate.
            checker
                .typed
                .traits
                .constants_mut()?
                .dispatches
                .insert((declared, selected));
        }
        Ok(())
    }

    fn rebase_owner_dependency(
        &self,
        dispatch: ConstantDispatch,
        parent: ConstantDispatch,
    ) -> FactResult<ConstantDispatch> {
        let typed = &self.checker.typed;
        let child = dispatch.selected;
        let captures = |value: ConstantDispatch| -> FactResult<_> {
            Ok(match value.implementation {
                Some(implementation) => (
                    implementation.owner,
                    implementation.arguments,
                    implementation.lifetimes,
                ),
                None => (
                    typed
                        .traits
                        .constant_owner(value.selected.declaration)
                        .ok_or(Missing("selected constant owner"))?
                        .self_def,
                    value.selected.arguments,
                    value.selected.lifetimes,
                ),
            })
        };
        let (owner, arguments, lifetimes) = captures(dispatch)?;
        let (parent_owner, parent_arguments, _) = captures(parent)?;
        if owner != parent_owner || lifetimes != store::List::EMPTY || arguments == parent_arguments
        {
            return Ok(dispatch);
        }
        let arguments = typed.types.arguments.get(arguments);
        let definitions = &self.checker.generics.parameters[self.checker.generics.range(owner)];
        if arguments.len() != definitions.len() {
            return Ok(dispatch);
        }
        for (&argument, parameter) in arguments.iter().zip(definitions) {
            let def = match argument {
                Argument::Type(ty) => {
                    let Shape::Parameter(def, _) = typed.types.get(ty.resolved_type()?) else {
                        return Ok(dispatch);
                    };
                    def
                }
                Argument::Const(ConstArgument::Parameter(def)) => def,
                Argument::Const(_) => return Ok(dispatch),
            };
            if def != parameter.def {
                return Ok(dispatch);
            }
        }
        // A sibling with the impl's rigid arguments inherits the active
        // captures. A trait default uses the complete trait application.
        let owner_kind = typed
            .traits
            .constant_owner(child.declaration)
            .ok_or(Missing("associated constant owner"))?
            .kind;
        let selected = if matches!(owner_kind, OwnerKind::Trait(_)) {
            parent
                .implementation
                .ok_or(Missing("constant implementation"))?
                .member(child.declaration)
        } else {
            ConstantUse {
                arguments: parent_arguments,
                ..child
            }
        };
        Ok(ConstantDispatch {
            selected,
            implementation: parent.implementation,
        })
    }

    fn associated_use_in_default(
        &self,
        declared: ConstantUse,
        parent: Option<ConstantDispatch>,
    ) -> Option<ConstantDispatch> {
        let parent = parent?;
        let typed = &self.checker.typed;
        let owner = typed.traits.constant_owner(declared.declaration)?;
        let OwnerKind::Trait(definition) = owner.kind else {
            return None;
        };
        let parent_owner = typed.traits.constant_owner(parent.selected.declaration)?;
        if !matches!(parent_owner.kind, OwnerKind::Trait(trait_def) if trait_def == definition) {
            return None;
        }
        let identity = typed.traits.identities.get(&definition)?;
        let (subject, args) = typed
            .types
            .arguments
            .get(declared.arguments)
            .split_first()?;
        if *subject != Argument::Type(identity.subject.into())
            || args != typed.types.arguments.get(identity.arguments)
            || declared.lifetimes != identity.lifetimes
        {
            return None;
        }
        Self::associated_member(typed, parent.implementation?, declared.declaration)
    }

    fn associated_member(
        typed: &TypedCrate,
        implementation: ConstantImpl,
        declaration: DefId,
    ) -> Option<ConstantDispatch> {
        let facts = typed.traits.constants.as_ref()?;
        let selected = facts.selected(implementation.owner, declaration)?;
        let selected = if selected == declaration {
            implementation.member(selected)
        } else {
            ConstantUse {
                declaration: selected,
                arguments: implementation.arguments,
                lifetimes: implementation.lifetimes,
            }
        };
        Some(ConstantDispatch {
            selected,
            implementation: Some(implementation),
        })
    }
}

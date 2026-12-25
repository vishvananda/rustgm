//! RFC 2145 `private_bounds` lint: warn when a type or trait referenced in a
//! declaration's written bounds has a nominal visibility strictly narrower than
//! the declaration's effective visibility.

use crate::fasthash::HashSet;
use crate::names::types::declarations::generics::Argument;
use crate::names::types::regions::Predicate;
use crate::names::types::store::{List, ObjectBound, Shape};
use crate::names::types::{TypeId, TypedCrate};
use crate::names::{Access, DefId, Graph, Kind, ROOT};
use crate::source::Missing;

use super::{Attributes, Level, LintKind, OwnerIndex, Result};

fn covers(graph: &Graph, target: Access, required: Access) -> bool {
    if target == Access::PUBLIC {
        return true;
    }
    if required == Access::PUBLIC || target == Access::LIBRARY_PRIVATE {
        return false;
    }
    required
        .0
        .is_some_and(|module| graph.allows(target, module))
}

fn narrower(graph: &Graph, a: Access, b: Access) -> Access {
    if a == Access::PUBLIC {
        return b;
    }
    if b == Access::PUBLIC {
        return a;
    }
    if a == Access::LIBRARY_PRIVATE || b == Access::LIBRARY_PRIVATE {
        return Access::LIBRARY_PRIVATE;
    }
    if let Some(module) = b.0
        && graph.allows(a, module)
    {
        return b;
    }
    if let Some(module) = a.0
        && graph.allows(b, module)
    {
        return a;
    }
    Access::LIBRARY_PRIVATE
}

fn join(graph: &Graph, old: Access, new: Access) -> Access {
    if old == Access::LIBRARY_PRIVATE {
        return new;
    }
    if new == Access::LIBRARY_PRIVATE {
        return old;
    }
    if old == Access::PUBLIC || new == Access::PUBLIC {
        return Access::PUBLIC;
    }
    let (Some(a), Some(b)) = (old.0, new.0) else {
        return Access::PUBLIC;
    };
    if graph.allows(old, b) {
        return old;
    }
    if graph.allows(new, a) {
        return new;
    }
    let mut current = a;
    while let Some(parent) = graph.modules.get(current).parent {
        if graph.allows(Access::local(parent), b) {
            return Access::local(parent);
        }
        current = parent;
    }
    Access::local(ROOT)
}

fn effective_type_visibility(
    graph: &Graph,
    typed: &TypedCrate,
    effective: &[Access],
    root: TypeId,
    seen: &mut HashSet<TypeId>,
    stack: &mut Vec<TypeId>,
) -> Access {
    seen.clear();
    stack.clear();
    stack.push(root);
    let mut visibility = Access::PUBLIC;
    let push_arguments = |stack: &mut Vec<TypeId>, arguments: List| {
        for argument in typed.types.arguments.get(arguments) {
            if let Argument::Type(ty) = argument
                && let Some(ty) = ty.concrete()
            {
                stack.push(ty);
            }
        }
    };
    let narrow_def = |visibility: &mut Access, def: DefId| {
        if def.index() >= effective.len() {
            return;
        }
        let definition = graph.def(def);
        if definition.site.is_none()
            || matches!(
                definition.kind,
                Kind::Generic | Kind::SelfType | Kind::Primitive | Kind::Module
            )
        {
            return;
        }
        *visibility = narrower(graph, *visibility, effective[def.index()]);
    };
    while let Some(ty) = stack.pop() {
        if !seen.insert(ty) {
            continue;
        }
        match typed.types.get(ty) {
            Shape::Aggregate(def, _, _, args) => {
                narrow_def(&mut visibility, def);
                push_arguments(stack, args);
            }
            Shape::Foreign(def) => narrow_def(&mut visibility, def),
            Shape::Item(def, signature, args, _) => {
                narrow_def(&mut visibility, def);
                stack.push(signature);
                push_arguments(stack, args);
            }
            Shape::Function {
                parameters, result, ..
            } => {
                stack.extend(typed.types.lists.get(parameters));
                stack.push(result);
            }
            Shape::Tuple(items) => stack.extend(typed.types.lists.get(items)),
            Shape::Array(inner, _)
            | Shape::DependentArray(inner, _)
            | Shape::Slice(inner)
            | Shape::Pointer(_, inner)
            | Shape::Reference(_, _, inner)
            | Shape::Pattern(inner, _) => stack.push(inner),
            Shape::Projection(member, subject, _, args) => {
                narrow_def(&mut visibility, typed.types.declaring_trait(member));
                stack.push(subject);
                push_arguments(stack, args);
            }
            Shape::Object(_, bounds) => {
                for &entry in typed.types.object_bound_list(bounds) {
                    match entry {
                        ObjectBound::Principal(def, _) | ObjectBound::Marker(def) => {
                            narrow_def(&mut visibility, def);
                        }
                        ObjectBound::Equality(member, _, _) => {
                            narrow_def(&mut visibility, typed.types.declaring_trait(member));
                        }
                        ObjectBound::Supertrait(..)
                        | ObjectBound::InheritedMarker(_)
                        | ObjectBound::SelfOutlives(_) => continue,
                    }
                    if let Some(result) = entry.result() {
                        stack.push(result);
                    }
                    if let Some(inputs) = entry.inputs() {
                        push_arguments(stack, inputs.arguments);
                    }
                }
            }
            Shape::Opaque(_, _, _, args) => push_arguments(stack, args),
            _ => {}
        }
        if visibility == Access::LIBRARY_PRIVATE {
            break;
        }
    }
    visibility
}

fn compute_effective_visibility(
    graph: &Graph,
    typed: &TypedCrate,
    owners: &OwnerIndex,
) -> Result<Vec<Access>> {
    let mut effective = vec![Access::LIBRARY_PRIVATE; graph.definitions.len()];
    let root = graph
        .modules
        .get(ROOT)
        .definition
        .ok_or(Missing("root module"))?;
    effective[root.index()] = Access::PUBLIC;
    let mut pending = vec![root];

    let widen = |effective: &mut [Access], pending: &mut Vec<DefId>, def: DefId, vis: Access| {
        if def.index() >= effective.len() || graph.def(def).site.is_none() {
            return;
        }
        let updated = join(graph, effective[def.index()], vis);
        if updated != effective[def.index()] {
            effective[def.index()] = updated;
            pending.push(def);
        }
    };

    while let Some(def) = pending.pop() {
        let owner_vis = effective[def.index()];
        let kind = graph.def(def).kind;
        if !matches!(kind, Kind::Module | Kind::Trait) {
            continue;
        }
        let Some(scope) = graph.def(def).members else {
            continue;
        };
        let mut slot = graph.scope(scope).first;
        while let Some(id) = slot {
            let entry = &graph.slots[id.index()];
            slot = entry.next;
            let Some(binding) = entry.binding.filter(|binding| !binding.ambiguous) else {
                continue;
            };
            let granted = if kind == Kind::Trait {
                owner_vis
            } else {
                narrower(graph, owner_vis, binding.access)
            };
            if granted != Access::LIBRARY_PRIVATE {
                widen(&mut effective, &mut pending, binding.def, granted);
            }
        }
    }

    let mut seen_types = HashSet::default();
    let mut type_stack = Vec::new();
    for owner in &owners.inherent_owners {
        let impl_vis = owner.self_ty.map_or(Access::PUBLIC, |ty| {
            effective_type_visibility(
                graph,
                typed,
                &effective,
                ty,
                &mut seen_types,
                &mut type_stack,
            )
        });
        let updated_owner = join(graph, effective[owner.self_def.index()], impl_vis);
        effective[owner.self_def.index()] = updated_owner;
        for &member_def in &owners.owner_members[owner.members.clone()] {
            let member_vis = narrower(graph, updated_owner, graph.def(member_def).access);
            effective[member_def.index()] = join(graph, effective[member_def.index()], member_vis);
        }
    }

    Ok(effective)
}

struct BoundChecker<'a> {
    graph: &'a Graph,
    typed: &'a TypedCrate,
    item_vis: Access,
    seen_types: HashSet<TypeId>,
    seen_targets: HashSet<DefId>,
    private_targets: Vec<DefId>,
}

impl BoundChecker<'_> {
    fn reset(&mut self, item_vis: Access) {
        self.item_vis = item_vis;
        self.seen_types.clear();
        self.seen_targets.clear();
        self.private_targets.clear();
    }

    fn check_def(&mut self, def: DefId) {
        if def.index() >= self.graph.definitions.len() {
            return;
        }
        let definition = self.graph.def(def);
        if definition.site.is_none()
            || matches!(
                definition.kind,
                Kind::Generic | Kind::SelfType | Kind::Primitive | Kind::Module
            )
        {
            return;
        }
        if !covers(self.graph, definition.access, self.item_vis) && self.seen_targets.insert(def) {
            self.private_targets.push(def);
        }
    }

    fn check_arguments(&mut self, arguments: List) {
        for argument in self.typed.types.arguments.get(arguments) {
            if let Argument::Type(ty) = argument
                && let Some(ty) = ty.concrete()
            {
                self.check_type(ty);
            }
        }
    }

    fn check_type(&mut self, ty: TypeId) {
        if !self.seen_types.insert(ty) {
            return;
        }
        match self.typed.types.get(ty) {
            Shape::Aggregate(def, _, _, args) => {
                self.check_def(def);
                self.check_arguments(args);
            }
            Shape::Foreign(def) => self.check_def(def),
            Shape::Item(def, signature, args, _) => {
                self.check_def(def);
                self.check_type(signature);
                self.check_arguments(args);
            }
            Shape::Function {
                parameters, result, ..
            } => {
                for &param in self.typed.types.lists.get(parameters) {
                    self.check_type(param);
                }
                self.check_type(result);
            }
            Shape::Tuple(items) => {
                for &item in self.typed.types.lists.get(items) {
                    self.check_type(item);
                }
            }
            Shape::Array(inner, _)
            | Shape::DependentArray(inner, _)
            | Shape::Slice(inner)
            | Shape::Pointer(_, inner)
            | Shape::Reference(_, _, inner) => self.check_type(inner),
            Shape::Projection(member, subject, _, args) => {
                self.check_def(self.typed.types.declaring_trait(member));
                self.check_type(subject);
                self.check_arguments(args);
            }
            Shape::Object(_, bounds) => {
                for &entry in self.typed.types.object_bound_list(bounds) {
                    match entry {
                        ObjectBound::Principal(def, _) | ObjectBound::Marker(def) => {
                            self.check_def(def);
                        }
                        ObjectBound::Equality(member, _, _) => {
                            self.check_def(self.typed.types.declaring_trait(member));
                        }
                        ObjectBound::Supertrait(..)
                        | ObjectBound::InheritedMarker(_)
                        | ObjectBound::SelfOutlives(_) => continue,
                    }
                    if let Some(result) = entry.result() {
                        self.check_type(result);
                    }
                    if let Some(inputs) = entry.inputs() {
                        self.check_arguments(inputs.arguments);
                    }
                }
            }
            Shape::Opaque(_, _, _, args) => self.check_arguments(args),
            _ => {}
        }
    }

    fn check_predicate(&mut self, predicate: Predicate) {
        let predicate = match predicate {
            Predicate::ForAll(id) => self.typed.quantified(id).predicate,
            other => other,
        };
        match predicate {
            Predicate::Trait(goal) => {
                self.check_def(goal.definition);
                self.check_type(goal.subject);
                self.check_arguments(goal.arguments);
            }
            Predicate::ProjectionEq(left, right) => {
                self.check_type(left);
                self.check_type(right);
            }
            _ => {}
        }
    }
}

impl Attributes {
    pub(super) fn private_bounds(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        owners: &OwnerIndex,
    ) -> Result<()> {
        let lint = LintKind::PrivateBounds;
        let effective = compute_effective_visibility(graph, typed, owners)?;
        let mut checker = BoundChecker {
            graph,
            typed,
            item_vis: Access::LIBRARY_PRIVATE,
            seen_types: HashSet::default(),
            seen_targets: HashSet::default(),
            private_targets: Vec::new(),
        };

        for (index, definition) in graph.definitions.locals() {
            let item_vis = effective[index];
            if item_vis == Access::LIBRARY_PRIVATE {
                continue;
            }
            let Some(site) = definition.site else {
                continue;
            };
            let def = DefId::new(index);
            let check = match definition.kind {
                Kind::Trait | Kind::TraitAlias | Kind::Struct | Kind::Enum | Kind::Alias => true,
                Kind::Function => typed.associated.trait_impl_method_owner(def).is_none(),
                Kind::SelfType => owners.is_inherent_owner(def),
                _ => false,
            };
            if !check {
                continue;
            }
            let at = graph.modules.file(site.file).span(site.node).start;
            let levels = self.levels_at(graph, site.file, at);
            if levels[lint as usize] == Level::Allow {
                continue;
            }

            checker.reset(item_vis);

            if let Some(parents) = typed.traits.supertraits.get(&def) {
                for &(_, parent) in parents {
                    checker.check_def(parent.definition);
                    checker.check_arguments(parent.arguments);
                }
            }
            if let Some(contract) = typed.contracts.signatures.get(&def) {
                for &(_, predicate) in &contract.predicates {
                    checker.check_predicate(predicate);
                }
            }
            if let Some(nominal) = typed.contracts.nominals.get(&def) {
                for &(_, predicate) in &nominal.declared {
                    checker.check_predicate(predicate);
                }
            }
            if let Some(predicates) = typed.associated.predicates.get(&def) {
                for &(_, predicate) in predicates {
                    checker.check_predicate(predicate);
                }
            }
            if let Some(predicates) = typed
                .associated
                .alias_predicates
                .as_ref()
                .and_then(|map| map.get(&def))
            {
                for &(_, predicate) in predicates {
                    checker.check_predicate(predicate);
                }
            }
            if let Some(results) = &typed.traits.results {
                for &(_, predicate) in results.written_contract(def) {
                    checker.check_predicate(predicate);
                }
            }

            let item_name = graph.names.get(definition.name);
            for &target in &checker.private_targets {
                let target_def = graph.def(target);
                let target_kind = target_def.kind.label();
                let target_name = graph.names.get(target_def.name);
                self.lint(
                    graph,
                    site.file,
                    at,
                    lint,
                    levels,
                    format!("{target_kind} `{target_name}` is more private than `{item_name}`"),
                )?;
            }
        }
        Ok(())
    }
}

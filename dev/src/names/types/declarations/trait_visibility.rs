use super::{Checker, DefId, Graph, HashMap, List, Namespace, Result, Site, store};
use crate::names::{Access, ModuleId, NameId, ScopeId};

#[derive(Default)]
pub(in crate::names::types) struct TraitVisibility {
    pub(super) collected: bool,
    sources: HashMap<Site, ScopeId>,
    scopes: HashMap<ScopeId, Vec<DefId>>,
    inherited: HashMap<ScopeId, Option<ScopeId>>,
    indexed: HashMap<(ScopeId, NameId), List>,
    source_prelude: Vec<(DefId, Access)>,
    by_name: Vec<(NameId, DefId)>,
    candidate_lists: store::Lists<DefId>,
    scope_stack: Vec<ScopeId>,
    candidate_stack: Vec<ScopeId>,
    matching: Vec<DefId>,
    work: usize,
}

impl TraitVisibility {
    pub(in crate::names::types) fn collect(checker: &Checker<'_>) -> Self {
        let mut result = Self {
            collected: true,
            ..Self::default()
        };
        if checker.typed.traits.schemas.is_empty() {
            return result;
        }
        let graph = checker.graph;
        result.sources.extend(graph.trait_lookup_sites());
        if result.sources.is_empty() {
            return result;
        }
        result.by_name.extend(
            checker
                .typed
                .traits
                .method_names
                .keys()
                .map(|&(definition, name)| (name, definition)),
        );
        if let Some(constants) = &checker.typed.traits.constants {
            result
                .by_name
                .extend(constants.trait_names().map(|(def, name)| (name, def)));
        }
        result.by_name.sort_unstable();
        result.by_name.dedup();
        let source_prelude = graph.source_prelude_scope();
        for slot in &graph.slots {
            if slot.key.namespace == Namespace::Type
                && let Some(binding) = slot.binding
                && checker.typed.traits.schemas.contains_key(&binding.def)
                && graph.allows(binding.access, graph.scope(slot.key.scope).module)
            {
                if source_prelude == Some(slot.key.scope) && slot.key.context == 0 {
                    result.source_prelude.push((binding.def, binding.access));
                }
                // The retained contribution is eligible even when a direct
                // reference to the glob name would diagnose ambiguity.
                result
                    .scopes
                    .entry(slot.key.scope)
                    .or_default()
                    .push(binding.def);
            }
        }
        for &(scope, def, access) in graph.anonymous_types() {
            if checker.typed.traits.schemas.contains_key(&def) {
                if source_prelude == Some(scope) {
                    result.source_prelude.push((def, access));
                }
                result.scopes.entry(scope).or_default().push(def);
            }
        }
        result
            .source_prelude
            .sort_unstable_by_key(|&(definition, _)| definition);
        result.source_prelude.dedup();
        for owner in &checker.typed.associated.owners {
            if let super::receivers::OwnerKind::TraitImpl(def) = owner.kind
                && checker.typed.traits.schemas.contains_key(&def)
            {
                let scope = graph.def(owner.self_def).scope;
                result.scopes.entry(scope).or_default().push(def);
            }
        }
        for local in result.scopes.values_mut() {
            local.sort_unstable();
            local.dedup();
        }
        result
    }

    pub(in crate::names::types) fn candidates(
        &mut self,
        graph: &Graph,
        traits: &super::traits::TraitTable,
        site: Site,
        method: NameId,
    ) -> Result<List> {
        let Some(&scope) = self.sources.get(&site) else {
            return Ok(List::EMPTY);
        };
        let module = graph.scope(scope).module;
        let scope = self.contributing_scope(graph, site, Some(scope))?;
        if let Some(list) = scope.and_then(|scope| self.indexed.get(&(scope, method)).copied()) {
            return Ok(list);
        }
        let first = self.by_name.partition_point(|&(name, _)| name < method);
        let last = self.by_name[first..].partition_point(|&(name, _)| name == method) + first;
        if first == last {
            return Ok(List::EMPTY);
        }
        let prelude = self.prelude_candidates(graph, site, module, method, first..last)?;
        let Some(scope) = scope else {
            return Ok(prelude);
        };
        // Cache the inherited candidates for this name only. A local import
        // of an unrelated trait can reuse its parent's list directly.
        let mut scope = scope;
        let mut inherited = loop {
            self.charge(graph, site, 1)?;
            self.candidate_stack.push(scope);
            let Some(parent) = self.contributing_scope(graph, site, Self::parent(graph, scope))?
            else {
                break prelude;
            };
            if let Some(&list) = self.indexed.get(&(parent, method)) {
                break list;
            }
            scope = parent;
        };
        while let Some(scope) = self.candidate_stack.pop() {
            let local_count = self.scopes[&scope].len();
            let indexed_work = (last - first) * (local_count.ilog2() as usize + 1);
            self.charge(graph, site, local_count.min(indexed_work))?;
            let local = &self.scopes[&scope];
            if indexed_work < local_count {
                self.matching.extend(
                    self.by_name[first..last]
                        .iter()
                        .map(|&(_, def)| def)
                        .filter(|def| local.binary_search(def).is_ok()),
                );
            } else {
                self.matching.extend(local.iter().copied().filter(|&def| {
                    traits.method_names.contains_key(&(def, method))
                        || traits
                            .constants
                            .as_ref()
                            .is_some_and(|constants| constants.declaration(def, method).is_some())
                }));
            }
            if !self.matching.is_empty() {
                if inherited != List::EMPTY {
                    let work = self.matching.len() + self.candidate_lists.get(inherited).len();
                    self.charge(graph, site, work)?;
                    self.matching
                        .extend_from_slice(self.candidate_lists.get(inherited));
                    self.matching.sort_unstable();
                    self.matching.dedup();
                }
                inherited = self.candidate_lists.intern(&self.matching);
                self.matching.clear();
            }
            self.indexed.insert((scope, method), inherited);
        }
        Ok(inherited)
    }

    fn prelude_candidates(
        &mut self,
        graph: &Graph,
        site: Site,
        module: ModuleId,
        method: NameId,
        matches: std::ops::Range<usize>,
    ) -> Result<List> {
        if graph.modules.get(module).no_prelude {
            return Ok(List::EMPTY);
        }
        if self.source_prelude.is_empty() {
            let Some(definition) = prelude_method(graph, method) else {
                return Ok(List::EMPTY);
            };
            return Ok(self.candidate_lists.intern(&[definition]));
        }
        self.charge(
            graph,
            site,
            matches.len() * (self.source_prelude.len().ilog2() as usize + 1),
        )?;
        for &(_, definition) in &self.by_name[matches] {
            let first = self
                .source_prelude
                .partition_point(|&(def, _)| def < definition);
            if self.source_prelude[first..]
                .iter()
                .take_while(|&&(def, _)| def == definition)
                .any(|&(_, access)| graph.allows(access, module))
            {
                self.matching.push(definition);
            }
        }
        let list = self.candidate_lists.intern(&self.matching);
        self.matching.clear();
        Ok(list)
    }

    pub(in crate::names::types) fn get(&self, list: List) -> &[DefId] {
        self.candidate_lists.get(list)
    }

    pub(in crate::names::types) fn declares(&self, name: NameId) -> bool {
        self.by_name
            .binary_search_by_key(&name, |&(name, _)| name)
            .is_ok()
    }

    fn contributing_scope(
        &mut self,
        graph: &Graph,
        site: Site,
        mut next: Option<ScopeId>,
    ) -> Result<Option<ScopeId>> {
        while let Some(scope) = next {
            if let Some(&cached) = self.inherited.get(&scope) {
                next = cached;
                break;
            }
            if self.scopes.contains_key(&scope) {
                break;
            }
            self.charge(graph, site, 1)?;
            self.scope_stack.push(scope);
            next = Self::parent(graph, scope);
        }
        for scope in self.scope_stack.drain(..) {
            self.inherited.insert(scope, next);
        }
        Ok(next)
    }

    fn parent(graph: &Graph, scope: ScopeId) -> Option<ScopeId> {
        let child = graph.scope(scope);
        child
            .parent
            .filter(|&parent| graph.scope(parent).module == child.module)
    }

    fn charge(&mut self, graph: &Graph, site: Site, amount: usize) -> Result<()> {
        self.work = self.work.saturating_add(amount);
        if self.work > 1_000_000 {
            return Err(graph.type_diagnostic(site, "trait visibility work budget exhausted"));
        }
        Ok(())
    }
}

fn prelude_method(graph: &Graph, name: NameId) -> Option<DefId> {
    use crate::names::external::ComparisonMethod;
    if let Some(header) = &graph.clone_hook
        && graph
            .role(crate::names::source_bindings::Role::Clone)
            .is_none()
        && graph.def(header.method).name == name
    {
        return Some(header.definition);
    }
    if let Some((header, _)) = graph.iteration.as_deref() {
        for owner in [header.iterator, header.into_iterator] {
            if graph.def(owner.method).name == name {
                return Some(owner.definition);
            }
        }
    }
    let kind = ComparisonMethod::named(graph.names.get(name))?;
    Some(
        graph
            .comparison
            .as_ref()?
            .declaration(kind.owner())?
            .definition,
    )
}

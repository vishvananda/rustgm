//! Reachability for explicitly requested dead-code diagnostics on free
//! functions, constants, statics and enum variants.

use super::{Attributes, DefId, Graph, HashMap, HashSet, Kind, Level, LintKind, Result, Site};
use crate::names::types::linkage::Library;
use crate::names::types::{NodeLink, TypedCrate, store::Shape};
use crate::names::{Access, ScopeFlags, Target};
use crate::source::Offset;

enum Event {
    Body(Site, Offset),
    Invocation(Site),
    Use(Site),
}

struct Uses {
    events: Vec<Vec<(Offset, Event)>>,
    declarations: HashSet<Site>,
    live: HashSet<Site>,
}

impl Uses {
    fn collect(
        graph: &Graph,
        typed: &TypedCrate,
        library: Option<&Library>,
        public: &[bool],
    ) -> Self {
        let mut uses = Self {
            events: graph.modules.files.iter().map(|_| Vec::new()).collect(),
            declarations: HashSet::default(),
            live: HashSet::default(),
        };
        let main = graph.main_binding();
        let destructors: HashSet<DefId> = typed.aggregates.destructors.values().copied().collect();
        for (index, definition) in graph.definitions.locals() {
            if !matches!(
                definition.kind,
                Kind::Function | Kind::Const | Kind::Static | Kind::Variant | Kind::Module
            ) {
                continue;
            }
            let flags = graph.scope(definition.scope).flags;
            let def = DefId::new(index);
            if flags.has(ScopeFlags::EXTERN)
                || flags.has(ScopeFlags::ASSOCIATED)
                    && (definition.kind != Kind::Function
                        || flags.has(ScopeFlags::TRAIT_BODY)
                        || destructors.contains(&def)
                        || typed.associated.trait_impl_method_owner(def).is_some())
            {
                continue;
            }
            let Some(site) = definition.site else {
                continue;
            };
            // A module introduces a fresh lint root. An anonymous
            // constant is evaluated even inside a function never called.
            if public[index]
                || Some(def) == main
                || definition.kind == Kind::Module
                || definition.kind == Kind::Const && graph.names.get(definition.name) == "_"
                || flags.has(ScopeFlags::ASSOCIATED) && definition.access == Access::PUBLIC
            {
                uses.live.insert(site);
            }
            if uses.declarations.insert(site) {
                let span = graph.modules.file(site.file).span(site.node);
                uses.events[site.file.index()].push((span.start, Event::Body(site, span.end)));
                if let Some((file, at)) = graph
                    .expansion
                    .as_ref()
                    .and_then(|expansion| expansion.invocation_at(site.file, span.start))
                {
                    uses.events[file.index()].push((at, Event::Invocation(site)));
                }
            }
        }
        if let Some(library) = library {
            uses.live.extend(
                library
                    .native_exports
                    .iter()
                    .filter_map(|&def| graph.def(def).site),
            );
        }
        for reference in &graph.references {
            let (Target::Def(def) | Target::SelfConstructor(def) | Target::Associated(def)) =
                reference.target
            else {
                continue;
            };
            uses.reference(graph, reference.site, def);
        }
        // Method syntax and associated paths do not always have a path reference to their callee.
        for &(site, link) in &typed.links {
            let def = match link {
                NodeLink::Direct(def) | NodeLink::Binding(def) | NodeLink::Data(def) => def,
                NodeLink::Callable(ty) | NodeLink::BoundCallable(ty) => {
                    let Shape::Item(def, ..) = typed.types.get(ty) else {
                        continue;
                    };
                    def
                }
                _ => continue,
            };
            if def.index() < graph.definitions.len() {
                uses.reference(graph, site, def);
            }
        }
        for (&site, call) in &typed.associated.calls {
            let Shape::Item(def, ..) = typed.types.get(call.callable) else {
                continue;
            };
            if def.index() < graph.definitions.len() {
                uses.reference(graph, site, def);
            }
        }
        uses
    }

    fn reference(&mut self, graph: &Graph, site: Site, def: DefId) {
        if let Some(target) = graph.def(def).site
            && self.declarations.contains(&target)
        {
            let at = graph.modules.file(site.file).span(site.node).start;
            self.events[site.file.index()].push((at, Event::Use(target)));
        }
    }

    fn unused(self) -> HashSet<Site> {
        let Self {
            events,
            mut declarations,
            mut live,
        } = self;
        let mut edges: HashMap<Site, Vec<Site>> = HashMap::default();
        let mut scopes = Vec::new();
        let mut parents = HashMap::default();
        for mut rows in events {
            // Attribute a reference to its innermost definition. An item
            // can contain another item whose body is never entered.
            rows.sort_unstable_by_key(|(at, event)| (*at, !matches!(event, Event::Body(..))));
            scopes.clear();
            for (at, event) in rows {
                while scopes.last().is_some_and(|&(_, end)| end <= at) {
                    scopes.pop();
                }
                match event {
                    Event::Body(site, end) => {
                        if let Some(&(parent, _)) = scopes.last() {
                            parents.insert(site, parent);
                        }
                        scopes.push((site, end));
                    }
                    Event::Invocation(site) => {
                        // Generated text is stored separately. Its own
                        // enclosing item takes precedence over the caller.
                        if let Some(&(parent, _)) = scopes.last() {
                            parents.entry(site).or_insert(parent);
                        }
                    }
                    Event::Use(target) => {
                        if let Some(&(source, _)) = scopes.last() {
                            edges.entry(source).or_default().push(target);
                        } else {
                            live.insert(target);
                        }
                    }
                }
            }
        }
        // References within an unreachable cycle do not make it live.
        let mut pending: Vec<_> = live.into_iter().collect();
        while let Some(site) = pending.pop() {
            if declarations.remove(&site)
                && let Some(children) = edges.remove(&site)
            {
                pending.extend(children);
            }
        }
        // Report the enclosing dead item once, even if its name or
        // level suppresses that diagnostic. A hidden child cannot fulfill
        // a lint expectation. Decide all parents before filtering.
        let hidden: Vec<_> = parents
            .into_iter()
            .filter_map(|(child, parent)| declarations.contains(&parent).then_some(child))
            .collect();
        for child in hidden {
            declarations.remove(&child);
        }
        declarations
    }
}

impl Attributes {
    pub(super) fn dead_values(
        &mut self,
        graph: &Graph,
        typed: &TypedCrate,
        library: Option<&Library>,
        public: &[bool],
    ) -> Result<()> {
        let mut unused = Uses::collect(graph, typed, library, public).unused();
        // A variant can occupy both namespaces. Emit once in declaration
        // order even when its type and constructor share a source site.
        for (_, definition) in graph.definitions.locals() {
            let Some(site) = definition.site.filter(|site| unused.remove(site)) else {
                continue;
            };
            let name = graph.names.get(definition.name);
            if name.starts_with('_') {
                continue;
            }
            let at = graph.modules.file(site.file).span(site.node).start;
            let levels = self.levels_at(graph, site.file, at);
            if levels[LintKind::DeadCode as usize] != Level::Allow {
                let action = if definition.kind == Kind::Variant {
                    "constructed"
                } else {
                    "used"
                };
                self.lint(
                    graph,
                    site.file,
                    at,
                    LintKind::DeadCode,
                    levels,
                    format!("{} `{name}` is never {action}", definition.kind.label()),
                )?;
            }
        }
        Ok(())
    }
}

//! Reachability for explicitly requested dead-code diagnostics on free
//! functions, constants, statics and enum variants.

use super::{Attributes, DefId, Graph, HashMap, HashSet, Kind, Level, LintKind, Result, Site};
use crate::names::types::linkage::Library;
use crate::names::{ScopeFlags, Target};
use crate::source::Offset;

enum Event {
    Body(Site, Offset),
    Use(Site),
}

struct Uses {
    events: Vec<Vec<(Offset, Event)>>,
    declarations: HashSet<Site>,
    live: HashSet<Site>,
}

impl Uses {
    fn collect(graph: &Graph, library: Option<&Library>, public: &[bool]) -> Self {
        let mut uses = Self {
            events: graph.modules.files.iter().map(|_| Vec::new()).collect(),
            declarations: HashSet::default(),
            live: HashSet::default(),
        };
        let main = graph.main_binding();
        for (index, definition) in graph.definitions.locals() {
            if !matches!(
                definition.kind,
                Kind::Function | Kind::Const | Kind::Static | Kind::Variant
            ) {
                continue;
            }
            let flags = graph.scope(definition.scope).flags;
            if flags.has(ScopeFlags::ASSOCIATED) || flags.has(ScopeFlags::EXTERN) {
                continue;
            }
            let Some(site) = definition.site else {
                continue;
            };
            if public[index] || Some(DefId::new(index)) == main {
                uses.live.insert(site);
            }
            if uses.declarations.insert(site) {
                let span = graph.modules.file(site.file).span(site.node);
                uses.events[site.file.index()].push((span.start, Event::Body(site, span.end)));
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
            if let Some(target) = graph.def(def).site
                && uses.declarations.contains(&target)
            {
                let site = reference.site;
                let at = graph.modules.file(site.file).span(site.node).start;
                uses.events[site.file.index()].push((at, Event::Use(target)));
            }
        }
        uses
    }

    fn unused(self) -> HashSet<Site> {
        let Self {
            events,
            mut declarations,
            mut live,
        } = self;
        let mut edges: HashMap<Site, Vec<Site>> = HashMap::default();
        let mut scopes = Vec::new();
        for mut rows in events {
            // Attribute a reference to its innermost definition. An item
            // can contain another item whose body is never entered.
            rows.sort_unstable_by_key(|(at, event)| (*at, matches!(event, Event::Use(_))));
            scopes.clear();
            for (at, event) in rows {
                while scopes.last().is_some_and(|&(_, end)| end <= at) {
                    scopes.pop();
                }
                match event {
                    Event::Body(site, end) => scopes.push((site, end)),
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
        declarations
    }
}

impl Attributes {
    pub(super) fn dead_values(
        &mut self,
        graph: &Graph,
        library: Option<&Library>,
        public: &[bool],
    ) -> Result<()> {
        let mut unused = Uses::collect(graph, library, public).unused();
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

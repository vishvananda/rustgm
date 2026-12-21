use super::history::History;
use super::{
    Binding, Context, DefId, Expanded, FileId, Graph, HashMap, ItemKind, Kind, Location, MacroKind,
    MacroRecord, ModuleId, NameId, Namespace, Offset, ScopeFlags, ScopeId, Site, Syntax, imported,
    metadata,
};
use crate::source::Missing;

#[derive(Clone, Copy)]
struct Anchor {
    scope: ScopeId,
    before: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    scope: ScopeId,
    name: NameId,
    context: Context,
    namespace: Namespace,
}

#[derive(Default)]
pub(in crate::names) struct Hygiene {
    revisions: u32,
    anchors: HashMap<Site, Anchor>,
    by_name: HashMap<Key, History<(DefId, Offset)>>,
}

impl Expanded {
    // A generated definition may mix literal tokens with identifiers
    // captured by the enclosing macro. Peel marks from the token itself.
    // Invocation arguments forwarded unchanged introduce no mark.
    fn local_marks(&self, at: Location) -> impl Iterator<Item = Context> + Clone {
        std::iter::successors(self.marked_origin(at), |&(context, source)| {
            let record = self.context_record(context)?;
            if record.introduction == 0 || !matches!(record.kind, MacroKind::Declarative { .. }) {
                return None;
            }
            self.marked_origin(source)
                .filter(|&(outer, _)| outer < context)
        })
        .map(|(context, _)| context)
    }

    pub(super) fn item_context(&self, mut context: Context) -> Context {
        while let Some(call) = context
            .checked_sub(1)
            .and_then(|i| self.calls.get(i as usize))
        {
            let record = &self.records[call.selected as usize];
            if matches!(
                record.kind,
                MacroKind::Declarative {
                    opaque_items: true,
                    ..
                }
            ) || self.imported_item_scope(record).is_some()
            {
                return context;
            }
            if !matches!(
                record.kind,
                MacroKind::Declarative { .. } | MacroKind::Imported(_)
            ) {
                return 0;
            }
            let inherited = self.context_at(Location {
                file: call.site.file,
                offset: call.original.start,
            });
            context = if inherited == 0 {
                record.context
            } else {
                inherited
            };
        }
        0
    }

    pub(super) fn imported_item_scope(
        &self,
        record: &MacroRecord,
    ) -> Option<(imported::Definition, &[u32])> {
        let MacroKind::Imported(index) = record.kind else {
            return None;
        };
        let def = self.imported_definitions[index as usize];
        let scopes = &self.imported_item_scopes[(def.item_scopes?.get() - 1) as usize];
        Some((def, scopes))
    }

    pub(super) fn context_record(&self, context: Context) -> Option<&MacroRecord> {
        let call = self.calls.get(context.checked_sub(1)? as usize)?;
        self.records.get(call.selected as usize)
    }
}

impl Graph {
    pub(in crate::names) fn edition_at(
        &self,
        file: FileId,
        offset: Offset,
    ) -> crate::edition::Edition {
        let location = Location { file, offset };
        let Some(expansion) = self
            .expansion
            .as_ref()
            .filter(|expansion| expansion.foreign_editions)
        else {
            return self.edition();
        };
        expansion.origin_edition(self, location)
    }

    pub(in crate::names) fn mark_macro_definition(&mut self, site: Site, scope: ScopeId) {
        if let Some(expansion) = &mut self.expansion {
            let hygiene = &mut expansion.hygiene;
            hygiene.anchors.insert(
                site,
                Anchor {
                    scope,
                    before: hygiene.revisions,
                },
            );
        }
    }

    pub(in crate::names) fn syntax_context(&self, file: FileId, offset: Offset) -> Context {
        self.expansion.as_ref().map_or(0, |expansion| {
            expansion.context_at(Location { file, offset })
        })
    }

    pub(in crate::names) fn item_context_at(&self, file: FileId, offset: Offset) -> Context {
        self.expansion.as_ref().map_or(0, |expansion| {
            if let Some(provenance) = &expansion.proc_macros
                && let Some(&context) = provenance.def_site.get(&(file, offset))
            {
                return context;
            }
            if self.has_source_sysroot() {
                expansion.item_context(expansion.context_at(Location { file, offset }))
            } else {
                0
            }
        })
    }

    pub(in crate::names) fn item_binding_context(&self, site: Site) -> Context {
        if !self.has_source_sysroot()
            && self
                .expansion
                .as_ref()
                .is_none_or(|e| e.proc_macros.is_none())
        {
            return 0;
        }
        let file = self.modules.file(site.file);
        let name = match self.syntax(site) {
            Syntax::Item(id, _) => file.arena.items.records[id.0 as usize].name,
            Syntax::Generic(id) => Some(file.arena.items.generics[id as usize].name),
            _ => None,
        };
        let Some(name) = name else { return 0 };
        self.item_context_at(site.file, name.start)
    }

    pub(in crate::names) fn item_definition_scope(
        &self,
        context: Context,
    ) -> Option<(ScopeId, Context)> {
        let expansion = self.expansion.as_ref()?;
        let record = expansion.context_record(context)?;
        if let Some((def, scopes)) = expansion.imported_item_scope(record) {
            let owner = self
                .metadata
                .as_ref()?
                .macro_definition(metadata::MacroKey {
                    ordinal: scopes[0],
                    ..def.key
                });
            return Some((self.def(owner).members?, 0));
        }
        let MacroKind::Declarative { site, .. } = record.kind else {
            return None;
        };
        let def = expansion.macro_definitions.get(&site).copied().flatten()?;
        Some((self.def(def).scope, expansion.item_context(record.context)))
    }

    pub(in crate::names) fn imported_macro_scope(
        &self,
        context: Context,
        parents: Option<usize>,
    ) -> Option<ScopeId> {
        let expansion = self.expansion.as_ref()?;
        let (def, scopes) = expansion.imported_item_scope(expansion.context_record(context)?)?;
        let ordinal = match parents {
            Some(parents) => *scopes.get(parents)?,
            None => 0,
        };
        let owner = self
            .metadata
            .as_ref()?
            .macro_definition(metadata::MacroKey { ordinal, ..def.key });
        self.def(owner).members
    }

    pub(in crate::names) fn opaque_macro_module(&self, def: DefId) -> Option<ModuleId> {
        if !self.has_source_sysroot() || self.def(def).kind != Kind::Macro {
            return None;
        }
        let site = self.def(def).site?;
        let attrs = self
            .expansion
            .as_ref()?
            .macro_attributes(site)
            .unwrap_or_default();
        let opaque = attrs.opaque_items.unwrap_or(matches!(
            self.item_kind_at(site),
            Some(ItemKind::MacroDeclaration(..))
        ));
        (opaque && attrs.builtin.is_none()).then(|| self.scope(self.def(def).scope).module)
    }

    pub(in crate::names) fn module_ancestors(
        &self,
        module: ModuleId,
    ) -> impl Iterator<Item = ModuleId> + '_ {
        std::iter::successors(Some(module), |&module| self.modules.get(module).parent)
    }

    pub(in crate::names) fn bind_hygienic(
        &mut self,
        def: DefId,
        offset: Offset,
    ) -> Result<(), Missing> {
        let declaration = self.def(def);
        let context = self.syntax_context(
            declaration
                .site
                .ok_or(Missing("binding declaration site"))?
                .file,
            offset,
        );
        let hygiene = &mut self
            .expansion
            .as_mut()
            .ok_or(Missing("binding expansion state"))?
            .hygiene;
        hygiene.revisions += 1;
        hygiene
            .by_name
            .entry(Key {
                scope: declaration.scope,
                name: declaration.name,
                context,
                namespace: declaration.namespace,
            })
            .and_modify(|history| history.append(hygiene.revisions, (def, offset)))
            .or_insert(History::First(hygiene.revisions, (def, offset)));
        Ok(())
    }

    pub(in crate::names) fn hygienic_name(
        &self,
        mut scope: ScopeId,
        name: NameId,
        namespace: Namespace,
        file: FileId,
        offset: Offset,
    ) -> Option<Binding> {
        let expansion = self.expansion.as_ref()?;
        let hygiene = &expansion.hygiene;
        let mut marks = expansion.local_marks(Location { file, offset });
        let mut before = hygiene.revisions;
        loop {
            let context = marks.next().unwrap_or(0);
            let record = expansion.context_record(context);
            let generated = record.is_some_and(|record| record.introduction != 0);
            let mut cursor = scope;
            loop {
                let key = Key {
                    scope: cursor,
                    name,
                    context,
                    namespace,
                };
                if let Some((def, _)) = hygiene.by_name.get(&key).and_then(|history| {
                    history.find(before, |(def, offset)| {
                        !generated
                            || self.def(def).site.is_some_and(|site| {
                                let at = Location {
                                    file: site.file,
                                    offset,
                                };
                                expansion.local_marks(at).skip(1).eq(marks.clone())
                            })
                    })
                }) {
                    return Some(Binding::direct(def, self.def(def).access));
                }
                let region = self.scope(cursor);
                if region.flags.has(ScopeFlags::BARRIER)
                    || namespace == Namespace::Label && region.flags.has(ScopeFlags::CLOSURE)
                {
                    break;
                }
                let Some(parent) = region.parent else { break };
                cursor = parent;
            }
            let MacroKind::Declarative { site, .. } = record?.kind else {
                return None;
            };
            let anchor = hygiene.anchors.get(&site)?;
            scope = anchor.scope;
            before = anchor.before;
        }
    }
}

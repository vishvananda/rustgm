use super::{
    DefId, Error, Found, Graph, HashMap, Kind, NameId, Namespace, Query, Resolver, Result, ScopeId,
    Site,
};
use crate::source::Offset;
use crate::token_tree::TreeId;

#[derive(Default)]
pub(in crate::names) struct Attributes(Vec<(Site, Offset, Option<TreeId>)>);

impl Attributes {
    pub(in crate::names) fn record(&mut self, site: Site, offset: Offset, group: Option<TreeId>) {
        self.0.push((site, offset, group));
    }
}

impl Graph {
    pub(in crate::names) fn defining_opaque_aliases(&self, site: Site) -> &[DefId] {
        self.opaque_defining_aliases
            .as_ref()
            .and_then(|definitions| definitions.get(&site))
            .map_or(&[], Box::as_ref)
    }
}

impl Resolver {
    pub(in crate::names) fn resolve_opaque_definers(&mut self) -> Result {
        let Some(attributes) = self
            .graph
            .expansion
            .as_mut()
            .and_then(|expansion| expansion.define_opaque_attributes.take())
        else {
            return Ok(());
        };
        let mut scopes: HashMap<_, _> = attributes
            .0
            .iter()
            .map(|&(site, ..)| (site, None))
            .collect();
        for (_, definition) in self.graph.definitions.locals() {
            if definition.kind == Kind::Function
                && let Some(scope) = definition.site.and_then(|site| scopes.get_mut(&site))
            {
                *scope = Some(definition.scope);
            }
        }
        let mut definitions = HashMap::<Site, Vec<DefId>>::default();
        let mut names = Vec::new();
        for (site, offset, group) in attributes.0 {
            if !self.graph.requests_feature("type_alias_impl_trait") {
                return Err(Error::new(
                    site.file,
                    offset,
                    "define_opaque requires type_alias_impl_trait",
                ));
            }
            let Some(scope) = scopes[&site] else {
                return Err(Error::new(
                    site.file,
                    offset,
                    "define_opaque requires a function definition",
                ));
            };
            let aliases = definitions.entry(site).or_default();
            // Each attribute replaces the preceding list on this item.
            // Still resolve earlier paths so malformed attributes are diagnosed.
            aliases.clear();
            self.resolve_opaque_attribute(site, scope, offset, group, aliases, &mut names)?;
        }
        self.graph.opaque_defining_aliases = Some(Box::new(
            definitions
                .into_iter()
                .map(|(site, mut aliases)| {
                    aliases.sort_unstable_by_key(|alias| alias.index());
                    aliases.dedup();
                    (site, aliases.into_boxed_slice())
                })
                .collect(),
        ));
        Ok(())
    }

    fn resolve_opaque_attribute(
        &mut self,
        site: Site,
        scope: ScopeId,
        offset: Offset,
        group: Option<TreeId>,
        aliases: &mut Vec<DefId>,
        names: &mut Vec<NameId>,
    ) -> Result {
        use crate::lexer::Kind as TokenKind;
        let file = self.graph.modules.file(site.file);
        let invalid = || {
            Error::new(
                site.file,
                offset,
                "define_opaque requires a list of type alias paths",
            )
        };
        let group = group.ok_or_else(invalid)?;
        let mut tokens = file.arena.forest.group_contents(group);
        let mut paths = Vec::new();
        while let Some((_, start)) = tokens.peek() {
            let absolute = tokens.eat(&file.source, TokenKind::Punctuation, "::");
            let first = tokens
                .peek()
                .map_or(start.span.start, |(_, tree)| tree.span.start);
            loop {
                let lexed = tokens
                    .next()
                    .and_then(|(_, tree)| tree.lexed())
                    .ok_or_else(invalid)?;
                let spelling = file.source.spelling(lexed.token.span);
                let name = if lexed.token.kind == TokenKind::CrateRoot {
                    self.graph
                        .expansion
                        .as_ref()
                        .and_then(|expansion| expansion.imported_root(site.file, lexed.token.span))
                        .or_else(|| self.graph.names.find("crate"))
                        .ok_or_else(invalid)?
                } else {
                    if !matches!(
                        lexed.token.kind,
                        TokenKind::Identifier | TokenKind::RawIdentifier
                    ) {
                        return Err(invalid());
                    }
                    self.graph.names.intern(spelling)
                };
                names.push(name);
                if !tokens.eat(&file.source, TokenKind::Punctuation, "::") {
                    break;
                }
            }
            paths.push((first, absolute, names.len()));
            if tokens.peek().is_some() && !tokens.eat(&file.source, TokenKind::Punctuation, ",") {
                return Err(invalid());
            }
        }
        let mut start = 0;
        for (offset, absolute, end) in paths {
            let query = Query {
                scope,
                namespace: Namespace::Type,
                absolute,
                context: self.graph.item_context_at(site.file, offset),
                importing: false,
                library_prefixes: false,
            };
            let path = &names[start..end];
            start = end;
            let Ok(Found::Binding(binding)) = self.lookup_path(query, path, |_| {}) else {
                return Err(Error::new(
                    site.file,
                    offset,
                    "unresolved define_opaque type alias",
                ));
            };
            let def = self.graph.def(binding.def);
            if def.kind != Kind::Alias || def.site.is_none() {
                return Err(Error::new(
                    site.file,
                    offset,
                    "define_opaque requires a local type alias",
                ));
            }
            aliases.push(binding.def);
        }
        names.clear();
        Ok(())
    }
}

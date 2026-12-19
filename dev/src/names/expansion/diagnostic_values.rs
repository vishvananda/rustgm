use crate::literal::{Literal, StringKind};

use super::{
    Context, ExpandResult, FileId, MacroSite, ModuleId, NameAttribute, NodeId, Session, Site, Span,
    Syntax, Task, TokenKind, Work, load, parser,
};

pub(super) struct Demand {
    start: u32,
    end: u32,
    value: Value,
}

/// Where an expanded attribute value is kept for its consumer.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Value {
    Diagnostic,
    Language,
    Linkage,
}

impl Demand {
    pub(super) fn attribute(
        file: &load::File,
        attr: NameAttribute,
        source_provider: bool,
    ) -> Option<Self> {
        match attr {
            NameAttribute::DiagnosticValue { start, end } => Some(Self {
                start,
                end,
                value: Value::Diagnostic,
            }),
            NameAttribute::LinkageValue { start, end } => Some(Self {
                start,
                end,
                value: Value::Linkage,
            }),
            NameAttribute::SourceLanguage { start, end, .. }
                if source_provider
                    && start < end
                    && (end > start + 1
                        || file.arena.forest.nodes[start as usize].lexed().is_some_and(
                            |token| token.token.kind == TokenKind::OpaqueFragment,
                        )) =>
            {
                Some(Self {
                    start,
                    end,
                    value: Value::Language,
                })
            }
            _ => None,
        }
    }
}

impl Session<'_> {
    /// Attribute expressions can expand in a different order from their
    /// declarations. Compare their decoded strings once expansion is complete.
    pub(super) fn check_diagnostic_values(&self) -> ExpandResult<()> {
        let mut names = crate::fasthash::HashSet::default();
        for &(site, root) in &self.diagnostic_values {
            let file = self.graph.modules.file(site.file);
            let name = super::builtins::string_arg(file, root)
                .ok_or(crate::source::Missing("expanded diagnostic item literal"))?;
            if !names.insert(name) {
                return Err(self.error(
                    site.file,
                    file.span(site.node).start,
                    "duplicate diagnostic item",
                    None,
                ));
            }
        }
        Ok(())
    }

    pub(super) fn demand_values(
        &mut self,
        site: Site,
        module: ModuleId,
        parent: Context,
        depth: u32,
    ) -> ExpandResult<()> {
        let Some(ranges) = self.value_demands.remove(&site) else {
            return Ok(());
        };
        let file_id = site.file;
        for Demand { start, end, value } in ranges {
            let offset = self.graph.modules.file(file_id).arena.forest.nodes[start as usize]
                .span
                .start;
            if value == Value::Diagnostic
                && !self.graph.requests_feature("rustc_attrs")
                && !self
                    .expansion
                    .permits_feature(file_id, offset, "rustc_attrs")
            {
                return Err(self.error(
                    file_id,
                    offset,
                    "rustc_diagnostic_item requires rustc_attrs",
                    Some(parent),
                ));
            }
            let atomic = self.crate_atomic();
            let expansion = &*self.expansion;
            let allowance = |offset| expansion.allows_atomic_at(file_id, offset);
            let file = &mut self.graph.modules.files[file_id.index()];
            let span = Span {
                start: offset,
                end: file.arena.forest.nodes[end as usize - 1].span.end,
            };
            self.tokens.clear();
            self.tokens.extend(file.arena.forest.classified(start..end));
            let result = parser::parse_expansion(
                &file.source,
                &mut self.tokens.iter().copied(),
                MacroSite::Expression,
                span,
                &mut file.arena,
                &mut self.parser,
                (
                    self.options,
                    &mut file.configuration,
                    &self.opaque,
                    crate::cfg::ExpansionFacts {
                        atomic,
                        allowance: Some(&allowance),
                        captured: Some(&self.opaque),
                    },
                ),
            );
            let (root, _) = result.map_err(|error| self.diagnostic(file_id, error, None))?;
            let pending = self.require_metadata(file_id, root, None)?;
            match value {
                Value::Language => {
                    self.expansion.language_values.insert((site, start), root);
                }
                Value::Linkage => {
                    self.expansion.linkage_values.insert((site, start), root);
                }
                Value::Diagnostic => self.diagnostic_values.push((site, root)),
            }
            if pending {
                let Syntax::Macro(path, _) = self.graph.modules.file(file_id).arena.node(root).kind
                else {
                    unreachable!();
                };
                self.ready.push_back(Work::Deferred(Task {
                    site: Site {
                        file: file_id,
                        node: root,
                    },
                    path,
                    module,
                    grammar: MacroSite::Expression,
                    parent,
                    depth,
                    waiting: None,
                    lexical: self.scope.snapshot(),
                    literal_metadata: true,
                }));
            }
        }
        Ok(())
    }

    pub(super) fn require_metadata(
        &self,
        file: FileId,
        root: NodeId,
        context: Option<Context>,
    ) -> ExpandResult<bool> {
        let unit = self.graph.modules.file(file);
        let node = unit.arena.node(root);
        match node.kind {
            Syntax::Macro(..) => return Ok(true),
            Syntax::Literal(id)
                if unit.arena.literals.with(&unit.source, id, |value| {
                    matches!(value, Literal::String(StringKind::Utf8, _))
                }) =>
            {
                return Ok(false);
            }
            _ => {}
        }
        Err(self.error(
            file,
            node.span.start,
            "attribute value requires a string literal",
            context,
        ))
    }
}

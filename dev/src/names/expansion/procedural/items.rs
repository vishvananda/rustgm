use crate::source::Missing;
use std::collections::BTreeMap;

use crate::attribute::{self, Effect, Input as AttributeInput};
use crate::procedural::Kind;
use crate::syntax::items::Item;
use crate::token_tree::{Style, TreeId};

use super::{
    Diagnostic, Event, ExpandResult, ExpansionError, FileId, Graph, HashMap, HashSet, Input,
    ItemKind, Lexed, Lexer, MacroEvent, MacroId, MacroKind, NameId, Names, NodeId, Offset,
    OutputMarks, Range, Session, Site, Span, Syntax, Task, Token, TokenKind, Tree, Work, load,
};

#[derive(Default)]
pub(in crate::names::expansion) struct Items {
    owners: HashMap<Site, Range<u32>>,
    indexed: HashMap<FileId, usize>,
    derive_owners: HashMap<Site, NodeId>,
    forwarded_helpers: HashMap<(FileId, Offset), NameId>,
    pending: BTreeMap<Site, (Vec<Event>, ExpansionError)>,
    tapes: BTreeMap<(FileId, Offset), Vec<Lexed>>,
    replaced: HashMap<FileId, HashMap<NodeId, NodeId>>,
}

pub(in crate::names::expansion) struct ItemInput {
    parts: Vec<Part>,
    pub(super) helpers: HashMap<Offset, NameId>,
}

struct Attribute {
    capture: u32,
    replacement: Option<(TreeId, Range<TreeId>)>,
    path: Range<TreeId>,
    arguments: AttributeInput,
}

#[derive(Clone)]
enum Part {
    Source(Span),
    Selected {
        capture: u32,
        bracket: TreeId,
        tokens: Range<TreeId>,
    },
}

impl Items {
    pub(super) fn forwarded_helper(&self, file: FileId, offset: Offset) -> Option<&NameId> {
        self.forwarded_helpers.get(&(file, offset))
    }

    pub(super) fn forward_helper(&mut self, file: FileId, offset: Offset, name: NameId) {
        self.forwarded_helpers.insert((file, offset), name);
    }

    fn attributes(&mut self, graph: &Graph, site: Site) -> ExpandResult<Vec<Attribute>> {
        let file = graph.modules.file(site.file);
        let rows = &file.configuration.owners;
        let indexed = self.indexed.entry(site.file).or_default();
        self.owners.extend(rows[*indexed..].iter().map(|row| {
            (
                Site {
                    node: row.node,
                    ..site
                },
                row.effects.clone(),
            )
        }));
        *indexed = rows.len();
        effective_attributes(
            file,
            self.owners.get(&site).cloned().unwrap_or_default(),
            false,
        )
    }

    pub(super) fn tape(&self, file: FileId, span: Span) -> Option<&[Lexed]> {
        let (&(owner, _), tokens) = self.tapes.range(..=(file, span.start)).next_back()?;
        if owner != file || span.start >= tokens.last()?.token.span.end {
            return None;
        }
        let start = tokens.partition_point(|token| token.token.span.start < span.start);
        if start > 0 && tokens[start - 1].token.span.end > span.start {
            return None;
        }
        let count = tokens[start..].partition_point(|token| token.token.span.start < span.end);
        Some(&tokens[start..start + count])
    }

    pub(in crate::names::expansion) fn retain_tokens(
        &mut self,
        file: FileId,
        span: Span,
        tokens: &[Lexed],
        events: &[MacroEvent],
    ) {
        if events
            .iter()
            .any(|event| matches!(event, MacroEvent::EnterAttributed(..)))
            && !tokens.is_empty()
        {
            self.tapes
                .entry((file, span.start))
                .or_insert_with(|| tokens.to_vec());
        }
    }
}

fn effective_attributes(
    file: &load::File,
    effects: Range<u32>,
    keep_cfg: bool,
) -> ExpandResult<Vec<Attribute>> {
    let forest = &file.arena.forest;
    let mut attributes = Vec::new();
    for effect in effects {
        let row = &file.configuration.effects[effect as usize];
        if !(matches!(row.effect, Effect::Keep)
            || keep_cfg && matches!(row.effect, Effect::Cfg(true)))
        {
            continue;
        }
        let capture = &file.arena.attributes[row.capture as usize];
        let replacement = file.configuration.selected_attribute(effect);
        let (path, arguments) = if let Some(bracket) = capture.bracket {
            let tokens = if let Some(range) = &replacement {
                forest.siblings(range.clone())
            } else {
                forest.group_contents(bracket)
            };
            attribute::meta_syntax(&file.source, tokens, capture.span, capture.style)
                .map_err(|_| Missing("configured attribute syntax"))?
        } else {
            (0..0, AttributeInput::Word)
        };
        let replacement = match replacement {
            Some(tokens) => Some((
                capture
                    .bracket
                    .ok_or(Missing("selected attribute brackets"))?,
                tokens,
            )),
            None => None,
        };
        attributes.push(Attribute {
            capture: row.capture,
            replacement,
            path,
            arguments,
        });
    }
    Ok(attributes)
}

impl Attribute {
    fn span(&self, file: &load::File) -> Span {
        self.replacement.as_ref().map_or(
            file.arena.attributes[self.capture as usize].span,
            |(_, tokens)| file.arena.forest.nodes[tokens.start as usize].span,
        )
    }

    fn part(&self, file: &load::File) -> Part {
        self.replacement.clone().map_or_else(
            || Part::Source(file.arena.attributes[self.capture as usize].span),
            |(bracket, tokens)| Part::Selected {
                bracket,
                capture: self.capture,
                tokens,
            },
        )
    }

    fn word<'a>(&self, file: &'a load::File) -> Option<&'a str> {
        (self.path.end == self.path.start + 1).then(|| word(file, self.path.start))
    }
}

impl Session<'_> {
    fn configured_attributes(&mut self, site: Site) -> ExpandResult<Vec<Attribute>> {
        self.proc_items
            .as_mut()
            .ok_or(Missing("procedural item state"))?
            .attributes(self.graph, site)
    }

    pub(in crate::names::expansion) fn may_replace_item(
        &mut self,
        site: Site,
    ) -> ExpandResult<bool> {
        if self.proc_items.is_none() {
            return Ok(false);
        }
        let attributes = self.configured_attributes(site)?;
        let file = self.graph.modules.file(site.file);
        Ok(attributes.iter().any(|attribute| {
            !inert(file, attribute) || derive_attribute(file, attribute) && attribute.path.len() > 1
        }))
    }

    pub(in crate::names::expansion) fn expand_attributed_item(
        &mut self,
        task: Task,
    ) -> ExpandResult<()> {
        if self.proc_items.is_none() {
            return Ok(());
        }
        let owner = task.site;
        let file = self.graph.modules.file(owner.file);
        let Some(subject) = file.unwrap(owner.node) else {
            return Ok(());
        };
        let site = Site {
            node: subject,
            ..owner
        };
        let attributes = self.configured_attributes(owner)?;
        let mut names = Vec::new();
        let mut helpers = HashSet::default();
        let mut consumed = Vec::new();
        for (index, attribute) in attributes.iter().enumerate() {
            if self
                .attribute_helper(owner.file, attribute, &helpers)
                .is_some()
            {
                continue;
            }
            if let Some(selected) = self.resolve_attribute(task, attribute, &mut names) {
                if !consumed.is_empty() {
                    if let Some(span) = self.unresolved_preceding_derive(task, &consumed) {
                        let error = self.error(
                            owner.file,
                            span.start,
                            "unresolved derive macro",
                            Some(task.parent),
                        );
                        return self.wait_for_item_attribute(task, None, &consumed, error);
                    }
                    self.expand_derives_before_attribute(task, site, &consumed)?;
                }
                return self.replace_attributed_item(
                    task,
                    selected,
                    &attributes,
                    index,
                    &consumed,
                    &helpers,
                );
            }
            let file = self.graph.modules.file(owner.file);
            if derive_attribute(file, attribute)
                && let AttributeInput::Group(group) = attribute.arguments
            {
                consumed.push(group);
                self.proc_items
                    .as_mut()
                    .ok_or(Missing("procedural item state"))?
                    .derive_owners
                    .insert(site, owner.node);
                self.derive_helpers(task, site, group, &mut helpers)?;
                continue;
            }
            if !inert(file, attribute) {
                let error = self.error(
                    owner.file,
                    attribute.span(file).start,
                    "unresolved attribute macro is not in path scope",
                    Some(task.parent),
                );
                return self.wait_for_item_attribute(task, Some(attribute), &consumed, error);
            }
        }

        if !consumed.is_empty()
            && let Err(error) = self.validate_member_attributes(Task { site, ..task }, &helpers)
        {
            return self.wait_for_item_attribute(task, None, &consumed, error);
        }
        Ok(())
    }

    fn unresolved_preceding_derive(&mut self, task: Task, derives: &[TreeId]) -> Option<Span> {
        let mut names = Vec::new();
        let mut paths = Vec::new();
        for &group in derives {
            let file = self.graph.modules.file(task.site.file);
            names.clear();
            super::super::derives::derive_paths(
                file,
                group,
                &mut self.graph.names,
                &mut names,
                &mut paths,
            );
            for (span, path, absolute) in paths.drain(..) {
                let path = &names[path];
                if !self.graph.has_source_sysroot()
                    && !absolute
                    && let &[name] = path
                    && matches!(
                        self.graph.names.get(name),
                        "Copy" | "Clone" | "PartialEq" | "Eq"
                    )
                {
                    continue;
                }
                if self
                    .derive_macro(task.module, task.lexical, path, absolute)
                    .is_none()
                {
                    return Some(span);
                }
            }
        }
        None
    }

    fn wait_for_item_attribute(
        &mut self,
        task: Task,
        attribute: Option<&Attribute>,
        derives: &[TreeId],
        error: ExpansionError,
    ) -> ExpandResult<()> {
        let mut dependencies = Vec::new();
        let file = self.graph.modules.file(task.site.file);
        let mut names = Vec::new();
        if let Some(attribute) = attribute {
            let (path, absolute) =
                attribute_path(file, &mut self.graph.names, &attribute.path, &mut names);
            self.host_dependencies(task, path, absolute, Kind::Attribute, &mut dependencies);
        }
        let mut paths = Vec::new();
        for &group in derives {
            let file = self.graph.modules.file(task.site.file);
            names.clear();
            super::super::derives::derive_paths(
                file,
                group,
                &mut self.graph.names,
                &mut names,
                &mut paths,
            );
            for (_, path, absolute) in paths.drain(..) {
                self.host_dependencies(
                    task,
                    &names[path],
                    absolute,
                    Kind::Derive,
                    &mut dependencies,
                );
            }
        }
        if dependencies.is_empty() {
            return Err(error);
        }
        let mut events = Vec::new();
        self.consume_item_events(task, Some(&mut events))?;
        events.reverse();
        self.proc_items
            .as_mut()
            .ok_or(Missing("procedural item state"))?
            .pending
            .insert(task.site, (events, error));
        self.paths.delay(task, dependencies);
        Ok(())
    }

    pub(in crate::names::expansion) fn resume_attributed_item(
        &mut self,
        task: Task,
    ) -> ExpandResult<bool> {
        let Some((events, _)) = self
            .proc_items
            .as_mut()
            .and_then(|items| items.pending.remove(&task.site))
        else {
            return Ok(false);
        };
        self.work.extend(events.into_iter().map(Work::Event));
        self.expand_attributed_item(task)?;
        Ok(true)
    }

    pub(in crate::names::expansion) fn unresolved_item_attribute(&mut self) -> ExpandResult<()> {
        if let Some(items) = &mut self.proc_items
            && let Some((_, (_, error))) = items.pending.pop_first()
        {
            return Err(error);
        }
        Ok(())
    }

    fn derive_helpers(
        &mut self,
        task: Task,
        site: Site,
        group: TreeId,
        helpers: &mut HashSet<NameId>,
    ) -> ExpandResult<()> {
        let owner = task.site;
        let mut names = Vec::new();
        let mut paths = Vec::new();
        let file = self.graph.modules.file(owner.file);
        super::super::derives::derive_paths(
            file,
            group,
            &mut self.graph.names,
            &mut names,
            &mut paths,
        );
        for (span, path, absolute) in paths.drain(..) {
            let Some(selected) = self.host_macro(
                task.module,
                task.lexical,
                &names[path],
                absolute,
                Kind::Derive,
            ) else {
                continue;
            };
            self.check_procedural_derive(Task { site, ..task }, span)?;
            let MacroKind::Procedural(entry) = self.expansion.records[selected as usize].kind
            else {
                unreachable!();
            };
            for helper in self
                .provider
                .proc_macros()
                .ok_or(Missing("procedural macro provider"))?
                .helpers(entry)
            {
                helpers.insert(self.graph.names.intern(helper));
            }
        }
        Ok(())
    }

    fn check_procedural_derive(&self, task: Task, span: Span) -> ExpandResult<()> {
        let site = task.site;
        let file = self.graph.modules.file(site.file);
        let message = if !self.graph.has_source_sysroot() && !self.options.parsing.expansion_view {
            "a course crate derives only Copy, Clone, PartialEq and Eq"
        } else if !matches!(file.arena.node(site.node).kind, Syntax::Item(id, _)
            if matches!(file.arena.items.records[id.0 as usize].kind,
                ItemKind::Struct(..) | ItemKind::Enum(_) | ItemKind::Union(_)))
        {
            "a derive macro applies only to a struct, enum, or union"
        } else {
            return Ok(());
        };
        Err(self.error(site.file, span.start, message, Some(task.parent)))
    }

    pub(in crate::names::expansion) fn check_member_attributes(
        &mut self,
        task: Task,
    ) -> ExpandResult<()> {
        let Some(items) = &self.proc_items else {
            return Ok(());
        };
        if items.derive_owners.contains_key(&task.site) {
            return Ok(());
        }
        self.validate_member_attributes(task, &HashSet::default())
    }

    fn validate_member_attributes(
        &mut self,
        task: Task,
        helpers: &HashSet<NameId>,
    ) -> ExpandResult<()> {
        let site = task.site;
        let file = self.graph.modules.file(site.file);
        let Syntax::Item(item, _) = file.arena.node(site.node).kind else {
            return Ok(());
        };
        let members = member_sites(file, &file.arena.items.records[item.0 as usize]);
        for member in members {
            let site = Site {
                node: member,
                ..site
            };
            let file = self.graph.modules.file(site.file);
            if !file.configuration.is_active(member)
                || !matches!(file.arena.node(member).kind, Syntax::Attributed(..))
            {
                continue;
            }
            let attributes = self.configured_attributes(site)?;
            self.validate_non_item_attributes(task, &attributes, helpers)?;
        }
        Ok(())
    }

    pub(in crate::names::expansion) fn check_non_item_attributes(
        &mut self,
        task: Task,
    ) -> ExpandResult<()> {
        if self.proc_items.is_none()
            || !self
                .graph
                .modules
                .file(task.site.file)
                .configuration
                .is_active(task.site.node)
        {
            return Ok(());
        }
        let attributes = self.configured_attributes(task.site)?;
        self.validate_non_item_attributes(task, &attributes, &HashSet::default())
    }

    fn resolve_attribute(
        &mut self,
        task: Task,
        attribute: &Attribute,
        names: &mut Vec<NameId>,
    ) -> Option<MacroId> {
        let file = self.graph.modules.file(task.site.file);
        if inert(file, attribute)
            && !(derive_attribute(file, attribute) && attribute.path.len() > 1)
        {
            return None;
        }
        let (names, absolute) = attribute_path(file, &mut self.graph.names, &attribute.path, names);
        self.host_macro(task.module, task.lexical, names, absolute, Kind::Attribute)
    }

    fn validate_non_item_attributes(
        &mut self,
        task: Task,
        attributes: &[Attribute],
        helpers: &HashSet<NameId>,
    ) -> ExpandResult<()> {
        let mut names = Vec::new();
        for attribute in attributes {
            let file = self.graph.modules.file(task.site.file);
            if self
                .attribute_helper(task.site.file, attribute, helpers)
                .is_some()
            {
                continue;
            }
            let span = attribute.span(file);
            let style = file.arena.attributes[attribute.capture as usize].style;
            let derive = derive_attribute(file, attribute);
            let inert = inert(file, attribute);
            let message = if self
                .resolve_attribute(task, attribute, &mut names)
                .is_some()
            {
                if style == Style::Inner {
                    "an attribute macro must be an outer attribute"
                } else {
                    "an attribute macro applies only to an item"
                }
            } else if derive {
                "a derive attribute applies only to a struct, enum, or union"
            } else if inert {
                continue;
            } else {
                "unresolved attribute macro is not in path scope"
            };
            return Err(self.error(task.site.file, span.start, message, Some(task.parent)));
        }
        Ok(())
    }

    fn attribute_helper(
        &self,
        file: FileId,
        attribute: &Attribute,
        helpers: &HashSet<NameId>,
    ) -> Option<(Offset, NameId)> {
        let unit = self.graph.modules.file(file);
        let name = self.graph.names.find(attribute.word(unit)?)?;
        let offset = unit.arena.forest.nodes[attribute.path.start as usize]
            .span
            .start;
        (helpers.contains(&name)
            || self
                .proc_items
                .as_ref()
                .and_then(|items| items.forwarded_helper(file, offset))
                == Some(&name))
        .then_some((offset, name))
    }

    fn replace_attributed_item(
        &mut self,
        task: Task,
        selected: MacroId,
        attributes: &[Attribute],
        index: usize,
        consumed: &[TreeId],
        helpers: &HashSet<NameId>,
    ) -> ExpandResult<()> {
        let site = task.site;
        let file = self.graph.modules.file(site.file);
        let Syntax::Attributed(_, _, inner) = file.arena.node(site.node).kind else {
            unreachable!();
        };
        let subject = file.unwrap(inner).ok_or(Missing("attribute subject"))?;
        let attribute = &attributes[index];
        let arguments = match attribute.arguments {
            AttributeInput::Word => 0..0,
            AttributeInput::Group(group) => {
                group + 1..file.arena.forest.nodes[group as usize].after(group)
            }
            AttributeInput::Value(_) => {
                return Err(self.error(
                    site.file,
                    attribute.span(file).start,
                    "key-value macro attributes are not supported",
                    Some(task.parent),
                ));
            }
        };
        let mut parts: Vec<_> = attributes
            .iter()
            .enumerate()
            .filter(|&(position, attribute)| {
                position != index
                    && !matches!(attribute.arguments,
                    AttributeInput::Group(group) if consumed.contains(&group))
            })
            .map(|(_, attribute)| attribute.part(file))
            .collect();
        parts.push(Part::Source(file.span(inner)));
        let original = attribute.span(file);
        let marks = OutputMarks::new(file);
        let mut retained_helpers: HashMap<_, _> = attributes
            .iter()
            .filter_map(|attribute| self.attribute_helper(site.file, attribute, helpers))
            .collect();
        if !helpers.is_empty()
            && let Syntax::Item(item, _) = file.arena.node(subject).kind
        {
            let members = member_sites(file, &file.arena.items.records[item.0 as usize]);
            for node in members {
                let attributes = self.configured_attributes(Site { node, ..site })?;
                retained_helpers.extend(
                    attributes.iter().filter_map(|attribute| {
                        self.attribute_helper(site.file, attribute, helpers)
                    }),
                );
            }
        }
        let (context, root, events) = self.invoke_procedural_item(
            task,
            selected,
            original,
            &ItemInput {
                parts,
                helpers: retained_helpers,
            },
            Some(arguments),
        )?;
        self.intern_procedural_items(task, root, &marks)?;
        let first = self.consume_item_events(task, None)?;

        // The surrounding item list still references this slot. It now contains
        // the same splice used by an item-position function-like macro.
        let file = &mut self.graph.modules.files[site.file.index()];
        file.configuration.disable(file.arena.len(), first, inner);
        let definition =
            crate::syntax::items::ItemId(u32::try_from(file.arena.items.records.len())?);
        file.arena.items.records.push(Item {
            name: None,
            visibility: crate::syntax::items::Visibility::Private,
            generics: crate::syntax::Children::default(),
            where_clause: crate::syntax::Children::default(),
            kind: ItemKind::MacroInvocation(root),
        });
        file.arena
            .set_kind(site.node, Syntax::Item(definition, None));
        if let Some(derived) = self.expansion.derived_items.remove(&Site {
            node: subject,
            ..site
        }) {
            self.expansion.derived_items.insert(site, derived);
        }
        if let Some(allocators) = &mut self.allocator_attributes {
            allocators.remove(Site {
                node: subject,
                ..site
            });
        }
        self.proc_items
            .as_mut()
            .ok_or(Missing("procedural item state"))?
            .replaced
            .entry(site.file)
            .or_default()
            .insert(site.node, inner);
        self.push_procedural_events(task, context, events);
        Ok(())
    }

    pub(in crate::names::expansion) fn finish_replaced_items(&mut self) {
        let Some(items) = &mut self.proc_items else {
            return;
        };
        for (file_id, replaced) in items.replaced.drain() {
            let configuration = &mut self.graph.modules.files[file_id.index()].configuration;
            for (owner, _) in &mut configuration.name_attributes {
                if let Some(&inner) = replaced.get(owner) {
                    *owner = inner;
                }
            }
            for (owner, _) in &mut configuration.body_attributes {
                if let Some(&inner) = replaced.get(owner) {
                    *owner = inner;
                }
            }
        }
    }

    pub(in crate::names::expansion) fn procedural_derive_input(
        &mut self,
        site: Site,
        group: TreeId,
    ) -> ExpandResult<ItemInput> {
        let owner = *self
            .proc_items
            .as_ref()
            .and_then(|items| items.derive_owners.get(&site))
            .ok_or(Missing("derive owner"))?;
        let attributes = self.configured_attributes(Site {
            node: owner,
            ..site
        })?;
        let file = self.graph.modules.file(site.file);
        let mut parts = Vec::new();
        let mut consumed = false;
        for attribute in &attributes {
            if consumed || !derive_attribute(file, attribute) {
                parts.push(attribute.part(file));
            } else if matches!(attribute.arguments, AttributeInput::Group(id) if id == group) {
                consumed = true;
            }
        }
        self.configured_item_body(site, &mut parts)?;
        Ok(ItemInput {
            parts,
            helpers: HashMap::default(),
        })
    }

    fn configured_item_body(&self, site: Site, parts: &mut Vec<Part>) -> ExpandResult<()> {
        let file = self.graph.modules.file(site.file);
        let Syntax::Item(item, _) = file.arena.node(site.node).kind else {
            unreachable!();
        };
        let members = member_sites(file, &file.arena.items.records[item.0 as usize]);
        let subject = file.span(site.node);
        let mut start = subject.start;
        for member in members {
            let file = self.graph.modules.file(site.file);
            let Syntax::Attributed(first, _, inner) = file.arena.node(member).kind else {
                continue;
            };
            let span = file.span(member);
            if span.start < start {
                continue;
            }
            parts.push(Part::Source(Span {
                start,
                end: span.start,
            }));
            if file.configuration.is_active(member) {
                start = file.span(inner).start;
                let capture_start = file.arena.attributes[first as usize].span.start;
                debug_assert_eq!(capture_start, span.start);
                let member = Site {
                    node: member,
                    ..site
                };
                let file = self.graph.modules.file(site.file);
                let effects = self
                    .proc_items
                    .as_ref()
                    .ok_or(Missing("procedural item state"))?
                    .owners
                    .get(&member)
                    .cloned()
                    .unwrap_or_default();
                let attributes = effective_attributes(file, effects, true)?;
                parts.extend(attributes.iter().map(|attribute| attribute.part(file)));
            } else {
                let mut lexer = Lexer::from_offset(&file.source, span.end);
                start = lexer
                    .next_significant()
                    .ok()
                    .flatten()
                    .filter(|token| file.source.spelling(token.token.span) == ",")
                    .map_or(span.end, |token| token.token.span.end);
            }
        }
        parts.push(Part::Source(Span {
            start,
            end: subject.end,
        }));
        Ok(())
    }

    fn intern_procedural_items(
        &mut self,
        task: Task,
        root: NodeId,
        marks: &OutputMarks,
    ) -> ExpandResult<()> {
        let file = &mut self.graph.modules.files[task.site.file.index()];
        let expansion = &*self.expansion;
        file.intern_appended(
            &mut self.graph.names,
            |_| false,
            |span| expansion.imported_root(task.site.file, span),
        );
        self.index_expanded_test_attributes(task, root, marks.body_attributes);
        self.index_harness_tests(task.site.file, marks.body_attributes);
        self.index_attributes(task.site.file, marks.name_attributes)
    }

    pub(in crate::names::expansion) fn append_procedural_derive(
        &mut self,
        task: Task,
        selected: MacroId,
        original: Span,
        input: &ItemInput,
    ) -> ExpandResult<()> {
        self.check_procedural_derive(task, original)?;
        let marks = OutputMarks::new(self.graph.modules.file(task.site.file));
        let (context, root, events) =
            self.invoke_procedural_item(task, selected, original, input, None)?;
        self.intern_procedural_items(task, root, &marks)?;
        let file = self.graph.modules.file(task.site.file);
        let Syntax::Expansion(items, None) = file.arena.node(root).kind else {
            unreachable!();
        };
        self.expansion
            .derived_items
            .entry(task.site)
            .or_default()
            .extend(file.arena.children(items));
        self.enter_deferred(task)?;
        self.push_procedural_events(task, context, events);
        self.walk()
    }
}

impl Input<'_> {
    pub(super) fn item(
        &mut self,
        file: FileId,
        input: &ItemInput,
        items: &Items,
    ) -> std::result::Result<Vec<Tree>, Diagnostic> {
        let unit = self.graph.modules.file(file);
        let forest = &unit.arena.forest;
        let tokens = input
            .parts
            .iter()
            .filter_map(|part| {
                Some(match part {
                    Part::Source(span) if span.start < span.end => {
                        items.tape(file, *span).map_or_else(
                            || {
                                PartTokens::Source(
                                    Lexer::from_offset(&unit.source, span.start),
                                    span.end,
                                )
                            },
                            |tokens| PartTokens::Retained(tokens.iter()),
                        )
                    }
                    Part::Source(_) => return None,
                    Part::Selected {
                        capture,
                        bracket,
                        tokens: contents,
                    } => {
                        let capture = &unit.arena.attributes[*capture as usize];
                        let bracket = forest.nodes[*bracket as usize].span;
                        PartTokens::Selected {
                            open: [punct(capture.span.start), punct(bracket.start)].into_iter(),
                            contents: forest.classified(contents.clone()),
                            close: Some(punct(bracket.end - 1)),
                        }
                    }
                })
            })
            .flatten();
        self.tokens(file, &unit.source, tokens, 0, None)
    }
}

enum PartTokens<'a> {
    Source(Lexer<'a>, Offset),
    Retained(std::slice::Iter<'a, Lexed>),
    Selected {
        open: std::array::IntoIter<Lexed, 2>,
        contents: crate::token_tree::Classified<'a>,
        close: Option<Lexed>,
    },
}

impl Iterator for PartTokens<'_> {
    type Item = std::result::Result<Lexed, Diagnostic>;

    fn next(&mut self) -> Option<Self::Item> {
        match self {
            Self::Source(lexer, end) => match lexer.next_significant() {
                Ok(Some(token)) if token.token.span.start < *end => Some(Ok(token)),
                Err(error) if error.offset < *end => Some(Err(error)),
                Ok(_) | Err(_) => None,
            },
            Self::Retained(tokens) => tokens.next().copied().map(Ok),
            Self::Selected {
                open,
                contents,
                close,
            } => open
                .next()
                .or_else(|| contents.next())
                .or_else(|| close.take())
                .map(Ok),
        }
    }
}

fn punct(start: Offset) -> Lexed {
    let end = start + 1;
    Lexed {
        token: Token {
            kind: TokenKind::Punctuation,
            span: Span { start, end },
        },
        suffix_start: end,
    }
}

fn member_sites(file: &load::File, item: &Item) -> Vec<NodeId> {
    let mut result = Vec::new();
    match item.kind {
        ItemKind::Struct(_, fields) | ItemKind::Union(fields) => {
            result.extend(file.arena.children(fields));
        }
        ItemKind::Enum(variants) => {
            for variant in file.arena.children(variants) {
                result.push(variant);
                if let Some(active) = file.unwrap(variant)
                    && let Syntax::Variant(index) = file.arena.node(active).kind
                {
                    result.extend(
                        file.arena
                            .children(file.arena.items.variants[index as usize].fields),
                    );
                }
            }
        }
        _ => {}
    }
    result
}

fn word(file: &load::File, token: TreeId) -> &str {
    let text = file
        .source
        .spelling(file.arena.forest.nodes[token as usize].span);
    text.strip_prefix("r#").unwrap_or(text)
}

fn attribute_path<'n>(
    file: &load::File,
    names: &mut Names,
    range: &Range<TreeId>,
    path: &'n mut Vec<NameId>,
) -> (&'n [NameId], bool) {
    path.clear();
    let absolute = word(file, range.start) == "::";
    path.extend(
        (range.start + u32::from(absolute)..range.end)
            .step_by(2)
            .map(|index| names.intern(word(file, index))),
    );
    (path, absolute)
}

fn derive_attribute(file: &load::File, attribute: &Attribute) -> bool {
    !attribute.path.is_empty()
        && matches!(
            word(file, attribute.path.end - 1),
            "derive" | "derive_const"
        )
}

fn inert(file: &load::File, attribute: &Attribute) -> bool {
    if attribute.path.is_empty() || derive_attribute(file, attribute) {
        return true;
    }
    if attribute.path.end > attribute.path.start + 1 {
        return matches!(
            word(file, attribute.path.start),
            "clippy" | "rustfmt" | "diagnostic" | "miri" | "rust_analyzer"
        );
    }
    inert_word(word(file, attribute.path.start))
}

pub(in crate::names::expansion) fn inert_word(name: &str) -> bool {
    name.starts_with("rustc_")
        || matches!(
            name,
            "allow"
                | "expect"
                | "warn"
                | "deny"
                | "forbid"
                | "deprecated"
                | "must_use"
                | "doc"
                | "debugger_visualizer"
                | "inline"
                | "cold"
                | "target_feature"
                | "naked"
                | "no_builtins"
                | "track_caller"
                | "instruction_set"
                | "coverage"
                | "repr"
                | "align"
                | "default"
                | "non_exhaustive"
                | "path"
                | "test"
                | "ignore"
                | "should_panic"
                | "bench"
                | "no_mangle"
                | "export_name"
                | "link"
                | "link_name"
                | "link_section"
                | "link_ordinal"
                | "used"
                | "crate_name"
                | "crate_type"
                | "feature"
                | "no_implicit_prelude"
                | "no_std"
                | "no_core"
                | "no_main"
                | "recursion_limit"
                | "type_length_limit"
                | "macro_use"
                | "macro_export"
                | "automatically_derived"
                | "global_allocator"
                | "alloc_error_handler"
                | "panic_handler"
                | "register_tool"
                | "proc_macro"
                | "proc_macro_attribute"
                | "proc_macro_derive"
                | "fundamental"
                | "may_dangle"
                | "lang"
                | "stable"
                | "unstable"
                | "const_trait"
                | "prelude_import"
                | "allow_internal_unstable"
                | "allow_internal_unsafe"
                | "define_opaque"
        )
}

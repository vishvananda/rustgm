//! Complete a whole list before consuming its configured effect or visiting impls.
use super::{Body, Builtin, Effect, Engine, Error, ExpansionId, Range, Sources, receipt};
use crate::{
    expand::{
        builtin::derive_output,
        marks::{SyntaxContextId, Transparency},
    },
    lex::token::LexError,
    resolve::unit::Unit,
    syntax::{
        ast::{Kind, NodeId},
        attribute::Input,
        item::ItemKind,
        token_tree::{Delimiter, TreeKind, error},
    },
};

const MEMBERS: [Builtin; derive_output::MEMBERS.len()] = derive_output::MEMBERS;
type Selected = [Option<(usize, usize)>; MEMBERS.len()];

/// Inspect the active owner attributes. The nominal checker validates the
/// representation itself, including the optional packing alignment.
fn packed_debug(
    unit: &Unit,
    owner: NodeId,
    charge: &impl Fn(usize, usize) -> Result<(), LexError>,
) -> Result<bool, LexError> {
    let owner = unit.owner_indices[owner.get() as usize]
        .and_then(|index| unit.configured.owners.get(index.get() as usize - 1))
        .ok_or_else(|| error(0, "derive lost its configured representation owner"))?;
    let source = unit.source.text();
    for (attribute, forest) in unit.retained_attributes(owner.attributes.clone()) {
        charge(1, 0)?;
        let Input::Delimited(group) = attribute.input else {
            continue;
        };
        if attribute.name(forest, source) != Some("repr")
            || !forest.tree(group).is_some_and(|tree| {
                matches!(
                    tree.kind,
                    TreeKind::Group {
                        delimiter: Delimiter::Parenthesis,
                        ..
                    }
                )
            })
        {
            continue;
        }
        let range = forest.children(group).ok_or_else(|| {
            error(
                attribute.span.start,
                "derive representation has no hint list",
            )
        })?;
        let mut hint = range.start;
        while hint < range.end {
            charge(1, 0)?;
            if forest.name(source, hint) == Some("packed") {
                return Ok(true);
            }
            hint = forest.after(hint);
        }
    }
    Ok(false)
}

impl<S: Sources> Engine<'_, S> {
    pub(in crate::resolve::expansion) fn finish_derive(
        &mut self,
        index: usize,
    ) -> Result<(), Error> {
        let entry = self.derive_entry(index)?;
        if entry.output.is_some() {
            return self.completed(index);
        }
        if entry.pending != 0 {
            return Ok(());
        }
        receipt::current(&self.loader.package, &self.paths.state.facts, entry, false)?;
        let children = entry.children.clone();
        let parent = self.invocations[entry.invocation].context;
        let (file, effect) = (entry.owner.file, entry.effect);
        let ledger = super::required_ledger(
            &self.loader.package,
            "derive selection lost its source provider",
        )
        .map_err(|message| self.calls[index].diagnostic(message))?;
        ledger
            .charge(
                MEMBERS.len(),
                size_of::<Selected>()
                    + 2 * size_of::<[(SyntaxContextId, ExpansionId); MEMBERS.len()]>()
                    + size_of::<[Option<derive_output::MemberContext>; MEMBERS.len()]>(),
            )
            .map_err(|message| self.calls[index].diagnostic(message))?;
        let (selected, procedural) = self.derive_selection(children)?;
        let start = self.invocations.len();
        let contexts = self.derive_contexts(index, selected, parent)?;
        let choice = selected[3]
            .map(|(_, definition)| self.selected_default(index, definition))
            .transpose()?
            .flatten();
        if let Some(choice) = choice {
            self.reserve_default_helper(index, choice)?;
        }
        let generated = self.derive_generated(index, contexts, selected, choice)?;
        let (span, root) = self.loader.package.units[file.0 as usize]
            .append_derived(
                &generated.stream.source,
                generated.syntax,
                &generated.stream.origins,
            )
            .map_err(|failure| Error::at(file, failure.offset, failure.message))?;
        for invocation in &mut self.invocations[start..] {
            invocation.generated = span;
        }
        let members = start..self.invocations.len();
        let procedural = self.expand_procedural_derives(index, &procedural, (effect, parent))?;
        let position = self
            .derive_position(index)
            .ok_or_else(|| self.calls[index].diagnostic("derive transaction disappeared"))?;
        let entry = &mut self
            .attribute_effects
            .as_deref_mut()
            .and_then(|effects| effects.derives.as_deref_mut())
            .ok_or_else(|| Error::unlocated("missing derive output owner"))?
            .entries[position];
        entry.contexts = members;
        entry.output = Some(root);
        entry.procedural = procedural.iter().map(|&(root, _)| root).collect();
        entry.enum_default = choice;
        let invocation = entry.invocation;
        if let Some(choice) = choice {
            self.attribute_effects
                .as_deref_mut()
                .and_then(|effects| effects.derives.as_deref_mut())
                .ok_or_else(|| Error::unlocated("Default helper transaction disappeared"))?
                .index
                .insert((file, choice.effect), position);
        }
        self.loader.package.units[file.0 as usize]
            .configured
            .effects[effect]
            .attribute
            .effect = Effect::ExpandedDerive;
        self.invocations[invocation].generated = span;
        self.invocations[invocation].parser_calls = 1;
        self.visit_procedural_derives(index, &procedural)?;
        self.resume_derived_owner(index, root, parent)
    }
    /// The builtin members by slot, and the procedural members in order.
    fn derive_selection(
        &self,
        children: Range<usize>,
    ) -> Result<(Selected, Vec<(usize, usize)>), Error> {
        let mut selected = [None; MEMBERS.len()];
        let mut procedural = Vec::new();
        for child in children {
            let definition = self.calls[child].selected.ok_or_else(|| {
                self.calls[child].diagnostic("derive member has no actual selected definition")
            })?;
            if matches!(self.definitions[definition].body, Body::Procedural { .. }) {
                procedural.push((child, definition));
                continue;
            }
            let Body::Builtin(role) = self.definitions[definition].body else {
                return Err(self.calls[child]
                    .diagnostic("this source derive has no executable member consumer"));
            };
            let slot = MEMBERS
                .iter()
                .position(|&member| member == role)
                .ok_or_else(|| {
                    self.calls[child]
                        .diagnostic("this source derive has no executable member consumer")
                })?;
            self.checked_source_builtin(definition, role)?;
            if selected[slot].replace((child, definition)).is_some() {
                return Err(
                    self.calls[child].diagnostic("conflicting derived trait implementations")
                );
            }
        }
        Ok((selected, procedural))
    }
    fn derive_contexts(
        &mut self,
        index: usize,
        selected: Selected,
        parent: ExpansionId,
    ) -> Result<[(SyntaxContextId, ExpansionId); MEMBERS.len()], Error> {
        let file = self.calls[index].file;
        let mut contexts = [(SyntaxContextId::ROOT, ExpansionId(0)); MEMBERS.len()];
        for (slot, selected) in selected.iter().enumerate() {
            if let Some(&(child, definition)) = selected.as_ref() {
                let context = self.derive_invocation(child, definition, parent)?;
                let call_site = self
                    .loader
                    .package
                    .syntax_context(file, self.calls[index].offset)?;
                let raw = self
                    .loader
                    .package
                    .marks
                    .apply(
                        self.definitions[definition].context,
                        context,
                        Transparency::Opaque,
                        call_site,
                    )
                    .map_err(|message| self.calls[index].diagnostic(message))?;
                contexts[slot] = (raw, context);
            }
        }
        Ok(contexts)
    }
    fn derive_generated(
        &self,
        index: usize,
        contexts: [(SyntaxContextId, ExpansionId); MEMBERS.len()],
        selected: Selected,
        choice: Option<super::variant_defaults::Choice>,
    ) -> Result<crate::expand::builtin::delegation::Delegated, Error> {
        let entry = self.derive_entry(index)?;
        let (file, owner, effect) = (entry.owner.file, entry.owner.node, entry.effect);
        let unit = self.loader.package.unit(file);
        let mut node = owner;
        while let Kind::Attributed { value, .. } = unit.configured.ast.node(node).kind {
            node = value;
        }
        let Kind::Item(item) = unit.configured.ast.node(node).kind else {
            return Err(self.calls[index].diagnostic("source derive requires an actual item owner"));
        };
        let ledger = super::required_ledger(&self.loader.package, "missing derive provider")
            .map_err(|message| self.calls[index].diagnostic(message))?;
        let original = unit.configured.effects[effect].attribute.attribute.span;
        let charge = |steps, bytes| {
            ledger
                .charge(steps, bytes)
                .map_err(|message| error(original.start, message))
        };
        let list = self.calls[index].selected.ok_or_else(|| {
            self.calls[index].diagnostic("derive list lost its selected definition")
        })?;
        let item = unit.configured.ast.items[item as usize];
        let packed_debug = selected[2].is_some()
            && matches!(item.kind, ItemKind::Struct { .. })
            && packed_debug(unit, owner, &charge)
                .map_err(|failure| Error::at(file, failure.offset, failure.message))?;
        let generated = derive_output::build(
            &derive_output::Site {
                file,
                source: unit.source.text(),
                ast: &unit.configured.ast,
                literals: &unit.literals,
                active: &unit.configured.active,
                item,
                original,
                crate_id: super::super::transported_macros::imported(&self.paths.state.facts, list)
                    .map_or_else(
                        || {
                            self.loader
                                .package
                                .macro_crate(self.definitions[list].module)
                        },
                        |imported| imported.crate_id,
                    ),
                members: std::array::from_fn(|slot| {
                    selected[slot].map(|(_, definition)| derive_output::MemberContext {
                        context: contexts[slot],
                        edition: self.definitions[definition].edition,
                    })
                }),
                const_: matches!(
                    self.definitions[list].body,
                    Body::Builtin(Builtin::DeriveConst)
                ),
                prior_copy: self.completed_copy(index)?,
                packed_debug,
                enum_default: choice.map(|choice| choice.variant),
            },
            self.loader.package.crate_config(self.config, file).1,
            &charge,
        )
        .map_err(|failure| Error::at(file, failure.offset, failure.message))?;
        ledger
            .charge(1, generated.payload_bytes().saturating_mul(4))
            .map_err(|message| self.calls[index].diagnostic(message))?;
        Ok(generated)
    }
    /// Visit generated items under `parent`, then their kept owner.
    pub(in crate::resolve::expansion) fn resume_derived_owner(
        &mut self,
        index: usize,
        root: super::super::NodeId,
        parent: ExpansionId,
    ) -> Result<(), Error> {
        let call = &self.calls[index];
        let (visit, scope) = (call.visit, call.scope);
        let tail = self.lint_call_tail(index)?;
        self.work.push(super::super::Work::Restore(self.head));
        self.head = scope;
        self.push_visit_with_tail(
            super::super::Visit {
                node: root,
                owner: None,
                introduction: parent,
                depth: visit.depth + 1,
                ..visit
            },
            tail,
        )?;
        self.scan()?;
        self.work.push(super::super::Work::Restore(self.head));
        self.head = scope;
        self.push_visit_with_tail(visit, tail)?;
        self.scan()?;
        self.completed(index)
    }
    /// Place every derive's and allocator attribute's generated items after
    /// their kept owners.
    pub(in crate::resolve::expansion) fn attach_derives(&mut self) -> Result<(), Error> {
        let entries = self
            .attribute_effects
            .as_deref()
            .and_then(|effects| effects.derives.as_deref())
            .map_or(&[][..], |transactions| transactions.entries.as_slice());
        let count = entries
            .iter()
            .map(|entry| 1 + entry.procedural.len())
            .sum::<usize>()
            + self.allocators.len()
            + self.procedural_outputs().count();
        if count == 0 {
            return Ok(());
        }
        let source = self
            .loader
            .package
            .source
            .as_deref()
            .and_then(crate::resolve::bindings::Source::source_expansion_contracts);
        // Only a procedural attribute's output is placed in a course crate.
        if source.is_none() && (!entries.is_empty() || !self.allocators.is_empty()) {
            return Err(Error::unlocated("derive installation lost its provider"));
        }
        let pay = |steps, bytes| source.map_or(Ok(()), |source| source.charge(steps, bytes));
        pay(
            count,
            count.saturating_mul(8 * size_of::<(super::super::NodeId, super::super::NodeId)>()),
        )
        .map_err(Error::unlocated)?;
        let mut outputs: Vec<_> = entries
            .iter()
            .map(|entry| {
                entry
                    .output
                    .map(|root| (entry.owner.file, entry.owner.node, root))
                    .ok_or_else(|| Error::unlocated("derive transaction is incomplete"))
            })
            .chain(entries.iter().flat_map(|entry| {
                entry
                    .procedural
                    .iter()
                    .map(|&root| Ok((entry.owner.file, entry.owner.node, root)))
            }))
            .chain(
                self.allocator_outputs()
                    .chain(self.procedural_outputs())
                    .map(|(owner, root)| Ok((owner.file, owner.node, root))),
            )
            .collect::<Result<_, _>>()?;
        pay(
            outputs
                .len()
                .saturating_mul(outputs.len().checked_ilog2().unwrap_or(0) as usize + 1),
            0,
        )
        .map_err(Error::unlocated)?;
        outputs.sort_unstable_by_key(|(file, owner, root)| (file.0, owner.get(), root.get()));
        let mut start = 0;
        while start < outputs.len() {
            let file = outputs[start].0;
            let end = start + outputs[start..].partition_point(|(next, _, _)| *next == file);
            let mut items: Vec<_> = outputs[start..end]
                .iter()
                .map(|(_, owner, root)| (*owner, *root))
                .collect();
            let charge = |steps, bytes| pay(steps, bytes).map_err(|message| error(0, message));
            self.loader.package.units[file.0 as usize]
                .attach_derived(&mut items, &charge)
                .map_err(|failure| Error::at(file, failure.offset, failure.message))?;
            start = end;
        }
        Ok(())
    }
}

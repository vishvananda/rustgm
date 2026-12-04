//! One cold transaction owns each demanded list until all actual members resolve.
mod literal_grants;
mod paired_impls;
mod placed_owner;
#[cfg(test)]
#[path = "../../../tests/invariants/emitted_storage.rs"]
mod storage_tests;
use placed_owner::Placement;
#[cfg(test)]
#[path = "../../../tests/invariants/parameter_derivations.rs"]
mod parameter_tests;
mod prior_copy;
mod receipt;
#[cfg(test)]
#[path = "../../../tests/invariants/derived_locations.rs"]
mod tests;
mod variant_defaults;
mod vocabulary;
use super::{
    Body, Builtin, Call, CallGrammar, Engine, Error, ExpansionId, Invocation, NodeKey, Sources,
    State,
};
use crate::{
    expand::configured::{ConfiguredAttribute, Effect},
    lex::token::Punctuation,
    resolve::{bindings::panic_contracts, unit::FileId},
    support::{hash::HashMap, source::OriginalImage},
    syntax::{
        attribute::Input,
        token_tree::{Tree, TreeRange},
    },
};
use std::{ops::Range, sync::Arc};

fn derive_ledger(
    package: &super::Package,
) -> Result<Option<&panic_contracts::Contracts>, &'static str> {
    if package.source_core().is_none() && package.source_client().is_none() {
        return Ok(None);
    }
    package.source_contract_payer()
}

pub(super) fn supported_role(
    role: Builtin,
    package: &super::Package,
    facts: &crate::resolve::model::Resolution,
    definition: usize,
) -> bool {
    (matches!(role, Builtin::Derive | Builtin::DeriveConst)
        || crate::expand::builtin::derive_output::MEMBERS.contains(&role))
        && super::transported_macros::source_builtin(package, facts, definition, role).is_some()
}
/// The derive ledger a step requires, or `missing` by name.
pub(super) fn required_ledger<'a>(
    package: &'a super::Package,
    missing: &'static str,
) -> Result<&'a panic_contracts::Contracts, &'static str> {
    derive_ledger(package)?.ok_or(missing)
}

#[derive(Default)]
pub(super) struct Transactions {
    entries: Vec<Transaction>,
    index: HashMap<(FileId, usize), usize>,
}
struct Transaction {
    enum_default: Option<variant_defaults::Choice>,
    outer: usize,
    placement: Placement,
    owner: NodeKey,
    effect: usize,
    capture: u32,
    attribute: ConfiguredAttribute,
    trees: Vec<Tree>,
    spelling: Box<str>,
    image: Arc<OriginalImage>,
    children: Range<usize>,
    pending: usize,
    invocation: usize,
    contexts: Range<usize>,
    output: Option<super::NodeId>,
    /// The roots of the procedural members' outputs, in member order.
    procedural: Vec<super::NodeId>,
}
impl<S: Sources> Engine<'_, S> {
    pub(super) fn derive_outer(&self, index: usize) -> bool {
        self.derive_position(index).is_some()
    }
    fn derive_position(&self, index: usize) -> Option<usize> {
        let call = self.calls.get(index)?;
        let owner = self.attribute_effects.as_deref()?.derives.as_deref()?;
        let position = *owner.index.get(&(call.file, call.capture as usize))?;
        owner
            .entries
            .get(position)
            .filter(|entry| entry.outer == index)
            .map(|_| position)
    }
    fn derive_entry(&self, index: usize) -> Result<&Transaction, Error> {
        let position = self
            .derive_position(index)
            .ok_or_else(|| Error::unlocated("missing actual derive transaction"))?;
        Ok(&self
            .attribute_effects
            .as_deref()
            .and_then(|effects| effects.derives.as_deref())
            .ok_or_else(|| Error::unlocated("missing derive transaction owner"))?
            .entries[position])
    }
    pub(super) fn derive_consumed(&self, index: usize) -> Result<bool, Error> {
        let outer = if matches!(self.calls[index].grammar, CallGrammar::Derive) {
            self.calls[index]
                .visit
                .eager
                .map(super::eager::Parent::index)
                .ok_or_else(|| self.calls[index].diagnostic("derive member lost its actual list"))?
        } else {
            index
        };
        let Some(position) = self.derive_position(outer) else {
            return Ok(false);
        };
        let entry = &self
            .attribute_effects
            .as_deref()
            .and_then(|effects| effects.derives.as_deref())
            .ok_or_else(|| Error::unlocated("missing derive owner"))?
            .entries[position];
        receipt::current(
            &self.loader.package,
            &self.paths.state.facts,
            entry,
            entry.output.is_some(),
        )?;
        Ok(entry.output.is_some())
    }
    pub(super) fn derive_completed(&mut self, outer: usize) -> Result<(), Error> {
        let position = self
            .derive_position(outer)
            .ok_or_else(|| Error::unlocated("derive completion has no actual list"))?;
        let entry = &mut self
            .attribute_effects
            .as_deref_mut()
            .and_then(|effects| effects.derives.as_deref_mut())
            .ok_or_else(|| Error::unlocated("missing derive completion owner"))?
            .entries[position];
        entry.pending = entry
            .pending
            .checked_sub(1)
            .ok_or_else(|| Error::unlocated("derive member counter underflow"))?;
        if entry.pending == 0 {
            self.wake(outer);
        }
        Ok(())
    }
    pub(super) fn begin_derive(&mut self, index: usize, definition: usize) -> Result<(), Error> {
        let Body::Builtin(role @ (Builtin::Derive | Builtin::DeriveConst)) =
            self.definitions[definition].body
        else {
            return Err(
                self.calls[index].diagnostic("derive list has no actual source attribute role")
            );
        };
        self.checked_source_builtin(definition, role)?;
        let ranges = self.derive_ranges(index)?;
        let mut transaction = self.prepare_derive_transaction(index, ranges.len())?;
        self.calls
            .try_reserve(ranges.len())
            .map_err(|_| self.calls[index].diagnostic("derive member allocation failed"))?;
        self.ready
            .try_reserve(ranges.len())
            .map_err(|_| self.calls[index].diagnostic("derive queue allocation failed"))?;
        let parent = self.calls[index].visit.introduction;
        let context = self.derive_invocation(index, definition, parent)?;
        let first = self.calls.len();
        for range in ranges {
            self.queue_derive_member(index, context, range)?;
        }
        transaction.children = first..self.calls.len();
        let owner = self
            .attribute_effects
            .get_or_insert_default()
            .derives
            .get_or_insert_default();
        owner
            .index
            .try_reserve(1)
            .map_err(|_| Error::unlocated("derive effect index allocation failed"))?;
        if owner
            .index
            .insert(
                (transaction.owner.file, transaction.effect),
                owner.entries.len(),
            )
            .is_some()
        {
            return Err(Error::unlocated("duplicate derive effect transaction"));
        }
        owner.entries.push(transaction);
        self.calls[index].selected = Some(definition);
        self.calls[index].state = State::InProgress;
        if first == self.calls.len() {
            self.wake(index);
        }
        Ok(())
    }
    fn prepare_derive_transaction(&self, index: usize, count: usize) -> Result<Transaction, Error> {
        let call = &self.calls[index];
        let (file, owner, effect) = (call.file, call.visit.node, call.capture as usize);
        if count > 1_000_000_usize.saturating_sub(self.calls.len()) {
            return Err(call.diagnostic("derive member count exceeds the macro work budget"));
        }
        let unit = self.loader.package.unit(file);
        let actual = &unit.configured.effects[effect];
        let ledger = required_ledger(
            &self.loader.package,
            "derive requires its actual local provider",
        )
        .map_err(|message| call.diagnostic(message))?;
        ledger
            .charge(
                count,
                size_of::<Transactions>()
                    + size_of::<super::attribute_effects::Effects>()
                    + 4 * size_of::<Transaction>()
                    + crate::support::retained::new_map::<(FileId, usize), usize>(1)
                    + (actual
                        .attribute
                        .attribute
                        .span
                        .end
                        .saturating_sub(actual.attribute.attribute.span.start)
                        as usize)
                        .saturating_mul(4)
                    + unit.configured.ast.attributes[actual.capture as usize]
                        .forest
                        .payload_bytes()
                        .saturating_mul(4)
                    + count.saturating_mul(4 * (size_of::<Call>() + size_of::<usize>())),
            )
            .map_err(|message| call.diagnostic(message))?;
        Ok(Transaction {
            enum_default: None,
            outer: index,
            placement: Placement::capture(&self.loader.package, &self.paths.state.facts, call)?,
            owner: NodeKey { file, node: owner },
            effect,
            capture: actual.capture,
            attribute: actual.attribute,
            spelling: unit
                .source
                .text()
                .get(
                    actual.attribute.attribute.span.start as usize
                        ..actual.attribute.attribute.span.end as usize,
                )
                .ok_or_else(|| call.diagnostic("derive capture is outside its actual source"))?
                .into(),
            trees: unit.configured.ast.attributes[actual.capture as usize]
                .forest
                .nodes()
                .to_vec(),
            image: Arc::clone(unit.source.original_image()),
            children: self.calls.len()..self.calls.len(),
            pending: count,
            invocation: self.invocations.len(),
            contexts: 0..0,
            output: None,
            procedural: Vec::new(),
        })
    }
    fn queue_derive_member(
        &mut self,
        index: usize,
        context: ExpansionId,
        range: TreeRange,
    ) -> Result<(), Error> {
        let (file, effect, offset) = (
            self.calls[index].file,
            self.calls[index].capture as usize,
            self.calls[index].offset,
        );
        let (absolute, path) =
            super::decorated_calls::path_range(&mut self.loader.package, file, effect, range)?;
        let call = &self.calls[index];
        let child = self.calls.len();
        self.calls.push(Call {
            visit: super::Visit {
                eager: Some(
                    super::eager::Parent::new(index)
                        .ok_or_else(|| call.diagnostic("derive parent identity overflow"))?,
                ),
                introduction: context,
                ..call.visit
            },
            file,
            capture: call.capture,
            grammar: CallGrammar::Derive,
            absolute,
            path: path.save(),
            scope: call.scope,
            output: None,
            state: State::Unresolved,
            queued: true,
            selected: None,
            error: None,
            offset,
            eager: None,
            notified: false,
        });
        // Child membership is the contiguous range just prepared from this exact capture.
        self.lint_derive_call(child, index)?;
        self.ready.push_back(child);
        Ok(())
    }
    fn derive_ranges(&self, index: usize) -> Result<Vec<TreeRange>, Error> {
        let call = &self.calls[index];
        let unit = self.loader.package.unit(call.file);
        let effect = &unit.configured.effects[call.capture as usize];
        let attribute = effect.attribute.attribute;
        let Input::Delimited(group) = attribute.input else {
            return Err(call.diagnostic("derive requires a parenthesized path list"));
        };
        if attribute.unsafe_wrapper {
            return Err(call.diagnostic("derive cannot use an unsafe attribute wrapper"));
        }
        let forest = &unit.configured.ast.attributes[effect.capture as usize].forest;
        let range = forest
            .children(group)
            .ok_or_else(|| call.diagnostic("derive lost its actual argument list"))?;
        required_ledger(&self.loader.package, "missing derive provider")
            .map_err(|message| call.diagnostic(message))?
            .charge(
                (range.end - range.start) as usize,
                (range.end - range.start) as usize * 4 * size_of::<TreeRange>(),
            )
            .map_err(|message| call.diagnostic(message))?;
        let mut result = Vec::new();
        let mut start = range.start;
        for cursor in range.start..range.end {
            if forest.punctuation(cursor, Punctuation::Comma) {
                if cursor == start {
                    return Err(call.diagnostic("derive list requires an actual macro path"));
                }
                result.push(TreeRange { start, end: cursor });
                start = cursor + 1;
            }
        }
        if start != range.end {
            result.push(TreeRange {
                start,
                end: range.end,
            });
        }
        Ok(result)
    }
    pub(in crate::resolve::expansion) fn checked_source_builtin(
        &self,
        definition: usize,
        expected: Builtin,
    ) -> Result<(), Error> {
        let entry = self
            .definitions
            .get(definition)
            .ok_or_else(|| Error::unlocated("unknown selected derive definition"))?;
        if !matches!(entry.body, Body::Builtin(role) if role == expected) {
            return Err(Error::unlocated(
                "derive changed its actual selected source role",
            ));
        }
        if supported_role(
            expected,
            &self.loader.package,
            &self.paths.state.facts,
            definition,
        ) {
            return Ok(());
        }
        let key = self
            .paths
            .checked_source_macro(definition, entry)
            .map_err(Error::unlocated)?;
        let header =
            panic_contracts::published(&self.loader.package, key, entry.header.as_ref(), 1)?;
        if header.builtin != Some(expected) || header.edition != entry.edition {
            return Err(Error::unlocated(
                "derive changed its defining source contract",
            ));
        }
        Ok(())
    }
    /// Register the invocation of a selected attribute-position builtin.
    pub(super) fn derive_invocation(
        &mut self,
        index: usize,
        definition: usize,
        parent: ExpansionId,
    ) -> Result<ExpansionId, Error> {
        let call = &self.calls[index];
        let context = ExpansionId(
            u32::try_from(self.invocations.len() + 1)
                .map_err(|_| call.diagnostic("derive invocation overflow"))?,
        );
        // A builtin step has already required its ledger; a procedural
        // attribute in a course crate has none.
        if let Some(ledger) =
            derive_ledger(&self.loader.package).map_err(|message| call.diagnostic(message))?
        {
            ledger
                .charge(1, 4 * size_of::<Invocation>())
                .map_err(|message| call.diagnostic(message))?;
        }
        self.paths
            .invocation(context, parent, (definition, &self.definitions[definition]))
            .map_err(|message| call.diagnostic(message))?;
        let original = self.loader.package.unit(call.file).configured.effects
            [call.capture as usize]
            .attribute
            .attribute
            .span;
        self.invocations.push(Invocation {
            context,
            node: NodeKey {
                file: call.file,
                node: call.visit.node,
            },
            original,
            definition,
            rule: None,
            generated: original,
            parser_calls: 0,
            parent,
        });
        Ok(context)
    }
}

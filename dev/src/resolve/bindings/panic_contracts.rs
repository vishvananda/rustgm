//! Source-owned macro claims and the one implemented internal edition permission.
use super::KnownFeature;
mod allowance;
mod grants;
mod helpers;
#[cfg(test)]
#[path = "../../../tests/invariants/exhaustion_limits.rs"]
mod limit_tests;
mod lists;
mod witness;
use crate::{
    expand::{builtin::Builtin, config::SourceContractLimits, marks::ExpansionId},
    resolve::{
        package::{Error, ModuleId, Package},
        unit::{NodeKey, Unit},
    },
    support::{edition::Edition, hash::HashMap},
    syntax::{
        ast::Kind,
        attribute::{Attribute, Input},
        item::ItemKind,
        token_tree::{Forest, Span},
    },
};
use grants::Entry;
pub(in crate::resolve) use grants::{CheckedHeader, HeaderData, HelperAttribute};
use std::{cell::RefCell, rc::Rc};
use witness::{Node as WitnessNode, Witness};

#[derive(Clone, Copy)]
pub(in crate::resolve) struct Allowance {
    declaration: NodeKey,
    attribute: Attribute,
}
impl Allowance {
    pub(in crate::resolve) fn matches(self, key: NodeKey, attribute: Attribute) -> bool {
        self.declaration == key && self.attribute == attribute
    }
}
#[derive(Clone, Copy)]
pub(in crate::resolve) struct Declaration {
    pub node: NodeKey,
    owner: NodeKey,
    attributes: (usize, usize),
    pub builtin: Option<Builtin>,
    pub has_allowance: bool,
    /// Suppresses only the unsafe-code lint; it grants no unsafe operation.
    pub unsafe_lint: bool,
    consumers: u8,
    pub edition: Edition,
}
impl Declaration {
    /// The configured attributed owner retained by the actual header producer.
    pub(in crate::resolve) const fn source_owner(self) -> NodeKey {
        self.owner
    }
    pub(in crate::resolve) fn allows(self, feature: KnownFeature) -> bool {
        self.consumers & feature.mask() != 0
    }
}
#[derive(Default)]
struct State {
    declarations: HashMap<NodeKey, Entry>,
    editions: HashMap<ExpansionId, (Frame, Edition)>,
    steps: usize,
    bytes: usize,
    failed: Option<Exhaustion>,
    limits: SourceContractLimits,
    granted: allowance::Allowance,
    witness_bytes: usize,
    inventory_bytes: usize,
}
#[derive(Clone, Copy)]
enum Exhaustion {
    Work,
    Attempted,
    Retained,
}
impl Exhaustion {
    const fn message(self) -> &'static str {
        match self {
            Self::Work => "source macro contracts exceed their work budget",
            Self::Attempted => "source macro contracts exceed their attempted storage budget",
            Self::Retained => "source macro contracts exceed their retained storage budget",
        }
    }
}
impl State {
    fn charge(&mut self, steps: usize, bytes: usize) -> Result<(), &'static str> {
        let work_overflow = self.steps.checked_add(steps).is_none();
        let storage_overflow = self.bytes.checked_add(bytes).is_none();
        self.steps = self.steps.saturating_add(steps);
        self.bytes = self.bytes.saturating_add(bytes);
        if self.failed.is_none() {
            let limit = self.granted.capped(self.limits);
            self.failed = if work_overflow || self.steps > limit.work {
                Some(Exhaustion::Work)
            } else if storage_overflow || self.bytes > limit.attempted {
                Some(Exhaustion::Attempted)
            } else {
                None
            };
        }
        if let Some(failure) = self.failed {
            return Err(failure.message());
        }
        Ok(())
    }
    /// Payload accounting is additional to conservative attempted allocation charges.
    fn payload(&mut self, extra: usize) -> Result<(), &'static str> {
        let bytes = self
            .declarations
            .capacity()
            .checked_mul(size_of::<(NodeKey, Entry)>())
            .and_then(|bytes| {
                self.editions
                    .capacity()
                    .checked_mul(size_of::<(ExpansionId, (Frame, Edition))>())
                    .and_then(|editions| bytes.checked_add(editions))
            })
            .and_then(|bytes| bytes.checked_add(self.witness_bytes))
            .and_then(|bytes| bytes.checked_add(self.inventory_bytes))
            .and_then(|bytes| bytes.checked_add(extra));
        if self.failed.is_none()
            && bytes.is_none_or(|bytes| bytes > self.granted.capped(self.limits).retained)
        {
            self.failed = Some(Exhaustion::Retained);
        }
        self.charge(0, 0)
    }
}
#[derive(Default)]
pub(in crate::resolve) struct Contracts(RefCell<State>);

/// A cold cache authenticates its actual frame, never only an arena integer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::resolve) struct Frame {
    pub context: ExpansionId,
    pub definition: usize,
    pub call: NodeKey,
    pub original: Span,
    pub parent: ExpansionId,
    pub owner: Option<NodeKey>,
    pub module: ModuleId,
    pub edition: Edition,
    pub skip: bool,
}

struct Owner<'a> {
    unit: &'a Unit,
    key: NodeKey,
    node: NodeKey,
    attributes: std::ops::Range<usize>,
}
fn owner(package: &Package, key: NodeKey) -> Result<Option<Owner<'_>>, Error> {
    let unit = package
        .units
        .get(key.file.0 as usize)
        .ok_or_else(|| Error::at(key.file, 0, "unknown source macro file"))?;
    if key.node.get() as usize >= unit.configured.ast.nodes.len() {
        return Err(Error::at(key.file, 0, "unknown source macro node"));
    }
    let Some(index) = unit.owner_indices[key.node.get() as usize] else {
        return Ok(
            (unit.configured.active[key.node.get() as usize] && is_macro(unit, key)).then_some(
                Owner {
                    unit,
                    key,
                    node: key,
                    attributes: 0..0,
                },
            ),
        );
    };
    let owner = &unit.configured.owners[index.get() as usize - 1];
    if !owner.enabled {
        return Ok(None);
    }
    let mut node = owner.node;
    while let Kind::Attributed { value, .. } = unit.configured.ast.node(node).kind {
        node = value;
    }
    Ok(Some(Owner {
        unit,
        key: NodeKey {
            node: owner.node,
            ..key
        },
        node: NodeKey { node, ..key },
        attributes: owner.attributes.clone(),
    }))
}
pub(in crate::resolve) fn checked(
    package: &Package,
    key: NodeKey,
) -> Result<Option<CheckedHeader<'_>>, Error> {
    let Some(owner) = owner(package, key)? else {
        return Ok(None);
    };
    let error = |message| {
        Error::at(
            key.file,
            owner.unit.configured.ast.node(owner.node.node).span.start,
            message,
        )
    };
    if let Some(context) = package.macro_context().map_err(error)? {
        let mut state = context
            .contracts()
            .0
            .try_borrow_mut()
            .map_err(|_| error("reentrant source macro contract query"))?;
        state.charge(1, 0).map_err(error)?;
        if let Some((declaration, cost)) = state
            .declarations
            .get(&owner.node)
            .map(|entry| (entry.declaration(), entry.work()))
        {
            state.charge(cost, 0).map_err(error)?;
            // A macro forwarded through an `item` fragment has nested
            // attribute owners, the transcription's and the capture's. Either
            // names the one definition the cache already holds; the bare item
            // inside them is no attribute owner.
            let same_owner = declaration.owner == owner.key
                && declaration.attributes == (owner.attributes.start, owner.attributes.end);
            if !(same_owner || nested(owner.unit, declaration.owner, owner.key))
                || !is_macro(owner.unit, owner.node)
                || state
                    .declarations
                    .get(&owner.node)
                    .is_none_or(|entry| !entry.valid(owner.unit))
            {
                return Err(error("source macro attribute owner changed"));
            }
            require_features(package, declaration).map_err(error)?;
        } else if let Some(entry) = lists::collect(package, &owner, &mut state)? {
            state
                .charge(1, 4 * size_of::<(NodeKey, Entry)>())
                .map_err(error)?;
            state
                .declarations
                .try_reserve(1)
                .map_err(|_| error("source macro contract allocation failed"))?;
            let bytes = entry.payload();
            state.payload(bytes).map_err(error)?;
            state.witness_bytes = state.witness_bytes.saturating_add(bytes);
            state.declarations.insert(entry.declaration().node, entry);
        }
        Ok(state
            .declarations
            .get(&owner.node)
            .map(|entry| CheckedHeader::new(package, entry)))
    } else {
        Ok(lists::collect(package, &owner, &mut State::default())?
            .as_ref()
            .map(|entry| CheckedHeader::new(package, entry)))
    }
}
#[cfg(test)]
pub(in crate::resolve) fn declaration(
    package: &Package,
    key: NodeKey,
) -> Result<Option<Declaration>, Error> {
    Ok(checked(package, key)?.map(|header| header.summary()))
}
/// Only a private expansion owner or a borrowed immutable report session may
/// consume a published snapshot without repeating its source authentication.
pub(in crate::resolve) fn published(
    package: &Package,
    key: NodeKey,
    expected: Option<&Rc<HeaderData>>,
    steps: usize,
) -> Result<Declaration, Error> {
    let error = |message| Error::at(key.file, 0, message);
    let context = package
        .macro_context()
        .map_err(error)?
        .ok_or_else(|| error("missing source macro provider"))?;
    let mut state = context
        .contracts()
        .0
        .try_borrow_mut()
        .map_err(|_| error("reentrant published macro query"))?;
    state.charge(steps, 0).map_err(error)?;
    let actual = state
        .declarations
        .get(&key)
        .ok_or_else(|| error("unknown published macro header"))?;
    let matches = match (actual, expected) {
        (Entry::Plain(_), None) => true,
        (Entry::Owned(actual), Some(expected)) => Rc::ptr_eq(actual, expected),
        _ => false,
    };
    if !matches {
        return Err(error("published macro header owner changed"));
    }
    let declaration = actual.declaration();
    if declaration.node != key {
        return Err(error("published macro header node changed"));
    }
    state.charge(2, 0).map_err(error)?;
    let current = owner(package, declaration.source_owner())?
        .ok_or_else(|| error("published macro owner is inactive"))?;
    if current.key != declaration.owner
        || current.node != declaration.node
        || (current.attributes.start, current.attributes.end) != declaration.attributes
        || !is_macro(current.unit, current.node)
        || expected.is_some_and(|data| !data.image_matches(current.unit))
    {
        return Err(error("published macro owner or attribute range changed"));
    }
    require_features(package, declaration).map_err(error)?;
    Ok(declaration)
}
#[cfg(test)]
pub(in crate::resolve) fn existing(
    package: &Package,
    key: NodeKey,
) -> Result<Option<Declaration>, Error> {
    Ok(checked_definition(package, key)?.map(|header| header.summary()))
}
/// Follow an already-published actual declaration to its configured wrapper;
/// inner item nodes intentionally have no entry in the owner's dense index.
pub(in crate::resolve) fn checked_definition(
    package: &Package,
    key: NodeKey,
) -> Result<Option<CheckedHeader<'_>>, Error> {
    let context = package
        .macro_context()
        .map_err(|message| Error::at(key.file, 0, message))?
        .ok_or_else(|| Error::at(key.file, 0, "missing source macro provider"))?;
    let owner = {
        let mut state = context
            .contracts()
            .0
            .try_borrow_mut()
            .map_err(|_| Error::at(key.file, 0, "reentrant source macro contract query"))?;
        state
            .charge(1, 0)
            .map_err(|message| Error::at(key.file, 0, message))?;
        let declaration = state.declarations.get(&key).map(Entry::declaration);
        if declaration.is_some_and(|declaration| declaration.node != key) {
            return Err(Error::at(
                key.file,
                0,
                "source macro declaration key changed",
            ));
        }
        declaration.map(|declaration| declaration.owner)
    };
    owner
        .map(|owner| checked(package, owner))
        .transpose()
        .map(Option::flatten)
}
fn require_features(package: &Package, entry: Declaration) -> Result<(), &'static str> {
    package
        .macro_context()?
        .ok_or("internal macro contracts require an actual source provider")?
        .require_header(entry)
}

/// Whether one owner encloses the other through `Attributed` layers.
/// Whether `first` and `second` are two attribute owners of one item, one
/// wrapping the other.
fn nested(unit: &Unit, first: NodeKey, second: NodeKey) -> bool {
    let attributed = |key: NodeKey| {
        matches!(
            unit.configured.ast.node(key.node).kind,
            Kind::Attributed { .. }
        )
    };
    let encloses = |outer: NodeKey, inner: NodeKey| {
        let mut node = outer.node;
        while let Kind::Attributed { value, .. } = unit.configured.ast.node(node).kind {
            node = value;
            if node == inner.node {
                return true;
            }
        }
        false
    };
    first.file == second.file
        && attributed(first)
        && attributed(second)
        && (encloses(first, second) || encloses(second, first))
}
fn is_macro(unit: &Unit, key: NodeKey) -> bool {
    let Kind::Item(index) = unit.configured.ast.node(key.node).kind else {
        return false;
    };
    matches!(
        unit.configured.ast.items[index as usize].kind,
        ItemKind::MacroRules { .. } | ItemKind::DeclarativeMacro { .. }
    )
}
impl Contracts {
    /// Snapshot explicit caps and admit the crate root before any charge.
    pub(in crate::resolve) fn admitted(
        limits: SourceContractLimits,
        root: &crate::support::source::SourceFile,
    ) -> Self {
        Self(RefCell::new(State {
            limits,
            granted: allowance::Allowance::SETUP.admit(root.original().len()),
            ..State::default()
        }))
    }
    /// Explicit caps alone, for tests of cap and sticky-failure mechanics.
    #[cfg(test)]
    pub(in crate::resolve) fn new(limits: SourceContractLimits) -> Self {
        Self(RefCell::new(State {
            limits,
            granted: allowance::Allowance::UNBOUNDED,
            ..State::default()
        }))
    }
    /// A newly parsed authenticated source file grants before any charge reads it.
    /// Granting never clears a sticky exhaustion or refunds earlier attempts.
    pub(in crate::resolve) fn admit(
        &self,
        source: &crate::support::source::SourceFile,
    ) -> Result<(), &'static str> {
        let mut state = self
            .0
            .try_borrow_mut()
            .map_err(|_| "reentrant source admission accounting")?;
        state.granted = state.granted.admit(source.original().len());
        Ok(())
    }
    #[cfg(test)]
    pub(in crate::resolve) fn usage(&self) -> (usize, usize, usize) {
        let state = self.0.borrow();
        (state.steps, state.bytes, state.witness_bytes)
    }
    /// The effective work limit: the granted allowance under its cap.
    #[cfg(test)]
    pub(in crate::resolve) fn work_limit(&self) -> usize {
        let state = self.0.borrow();
        state.granted.capped(state.limits).work
    }
    /// The effective attempted-storage limit: the granted allowance under its cap.
    #[cfg(test)]
    pub(in crate::resolve) fn attempted_limit(&self) -> usize {
        let state = self.0.borrow();
        state.granted.capped(state.limits).attempted
    }
    pub(in crate::resolve) fn memo_payload(&self, bytes: usize) -> Result<(), &'static str> {
        self.0
            .try_borrow_mut()
            .map_err(|_| "reentrant macro memo accounting")?
            .payload(bytes)
    }
    pub(in crate::resolve) fn charge(
        &self,
        steps: usize,
        bytes: usize,
    ) -> Result<(), &'static str> {
        self.0
            .try_borrow_mut()
            .map_err(|_| "reentrant source macro contract query")?
            .charge(steps, bytes)
    }
    /// One inventory's conservative live reservation shares this source payer.
    /// Updating it supplies costs only, never a declaration or macro permission.
    pub(in crate::resolve) fn inventory_charge(
        &self,
        steps: usize,
        bytes: usize,
        retained: usize,
    ) -> Result<(), &'static str> {
        let mut state = self
            .0
            .try_borrow_mut()
            .map_err(|_| "reentrant library inventory accounting")?;
        state.charge(steps, bytes)?;
        state.inventory_bytes = retained;
        state.payload(0)
    }
    /// Ordering's synchronous scratch is additional to the retained inventory.
    /// Comparisons only borrow labels; no persistent owner grows while that
    /// scratch is live. Failed preflight remains sticky in this same source.
    pub(in crate::resolve) fn inventory_order_charge(
        &self,
        steps: usize,
        attempted: usize,
        transient: usize,
    ) -> Result<(), &'static str> {
        let mut state = self
            .0
            .try_borrow_mut()
            .map_err(|_| "reentrant library request ordering")?;
        state.charge(steps, attempted)?;
        state.payload(transient)
    }
    pub(in crate::resolve) fn edition(
        &self,
        frame: Frame,
    ) -> Result<Option<Edition>, &'static str> {
        let mut state = self
            .0
            .try_borrow_mut()
            .map_err(|_| "reentrant panic edition query")?;
        state.charge(1, 0)?;
        if let Some(&(actual, edition)) = state.editions.get(&frame.context) {
            if actual != frame {
                return Err("panic edition frame identity changed");
            }
            return Ok(Some(edition));
        }
        Ok(None)
    }
    pub(in crate::resolve) fn retain_editions(
        &self,
        frames: &[Frame],
        edition: Edition,
    ) -> Result<(), &'static str> {
        let mut state = self
            .0
            .try_borrow_mut()
            .map_err(|_| "reentrant panic edition query")?;
        state.charge(
            frames.len(),
            frames
                .len()
                .saturating_mul(4 * size_of::<(ExpansionId, (Frame, Edition))>()),
        )?;
        if frames.iter().any(|frame| {
            frame.context.0 == 0
                || state
                    .editions
                    .get(&frame.context)
                    .is_some_and(|value| *value != (*frame, edition))
        }) {
            return Err("panic edition frame identity changed");
        }
        state
            .editions
            .try_reserve(frames.len())
            .map_err(|_| "panic edition cache allocation failed")?;
        state.payload(0)?;
        for &frame in frames {
            state.editions.insert(frame.context, (frame, edition));
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "../../../tests/invariants/panic_permissions.rs"]
mod tests;

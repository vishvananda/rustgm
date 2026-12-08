//! Scope and owned-value coordinates stay explicit before normal storage reproof.
use super::{DomainIndex, Work, g, s};

impl DomainIndex<'_, '_> {
    pub(in super::super) fn storage_ports(
        &mut self,
        original: &s::Original,
        async_body: bool,
        work: &mut Work,
    ) -> Result<bool, &'static str> {
        self.scratch(
            original
                .statements
                .len()
                .saturating_add(original.values.len()),
            work,
        )?;
        Self::scopes(original, work)?;
        let has_exceptional = self.statements(original, async_body, work)?;
        self.guards(original, work)?;
        Self::texts(original, work)?;
        for exit in &original.exits {
            Self::location(original, exit.location, work)?;
            match exit.end {
                g::End::Scopes { inner, outer }
                    if inner as usize >= original.scopes.len()
                        || outer.is_some_and(|outer| outer >= inner) =>
                {
                    return Err("source cleanup exit has foreign scope coordinates");
                }
                g::End::Temporaries(range) => {
                    range.slice(&original.temporaries)?;
                }
                g::End::InterruptedLocal(local) => {
                    Self::interrupted_edge(original, exit.location)?;
                    self.place(original, s::Place::Local(local), None, work)?;
                }
                g::End::InterruptedTemporary(value) => {
                    Self::interrupted_edge(original, exit.location)?;
                    self.place(original, s::Place::Temporary(value), None, work)?;
                }
                g::End::Scopes { .. } => {}
            }
        }
        if has_exceptional {
            exceptional_edges(original, work)?;
        }
        for temporary in &original.temporaries {
            Self::temporary(original, temporary, work)?;
        }
        if let Some(owned) = &original.owned {
            work.charge(original.values.len())?;
            let mut created = vec![false; original.values.len()];
            for temporary in &owned.created {
                Self::temporary(original, temporary, work)?;
                if std::mem::replace(&mut created[temporary.value as usize], true) {
                    return Err("source owned rvalue has duplicate creation coordinates");
                }
            }
            for release in &owned.returned {
                Self::location(original, release.location, work)?;
                if created.get(release.value as usize) != Some(&true)
                    || release.exits_before as usize > original.exits.len()
                {
                    return Err("source owned return has no exact creation/exit domain");
                }
                let g::Location::At { block, .. } = release.location else {
                    return Err("source owned return requires its actual return block");
                };
                if original.blocks[block as usize].terminator
                    != g::Terminator::Return(release.value)
                {
                    return Err("source owned return belongs to another actual terminator value");
                }
            }
        }
        Ok(has_exceptional)
    }
    fn scopes(original: &s::Original, work: &mut Work) -> Result<(), &'static str> {
        if original.scopes.is_empty()
            || original.scopes[0].parent.is_some()
            || original.scopes[0].kind != g::ScopeKind::Body
        {
            return Err("source original lost its genuine body scope");
        }
        for (index, scope) in original.scopes.iter().enumerate() {
            Self::site(original, scope.site, work)?;
            if index > 0 && scope.parent.is_none_or(|parent| parent as usize >= index) {
                return Err("source lexical scopes are forward, cyclic or multiply rooted");
            }
        }
        for local in &original.locals {
            work.charge(1)?;
            if local.scope as usize >= original.scopes.len()
                || local
                    .storage_parent
                    .is_some_and(|parent| parent as usize >= original.locals.len())
            {
                return Err("source local storage has foreign scope or parent coordinates");
            }
        }
        Ok(())
    }
    fn statements(
        &mut self,
        original: &s::Original,
        async_body: bool,
        work: &mut Work,
    ) -> Result<bool, &'static str> {
        for statement in &original.statements {
            Self::site(original, statement.site, work)?;
            self.observed.operation_ports = self.observed.operation_ports.saturating_add(1);
            match statement.action {
                s::Action::StorageLive(local) | s::Action::StorageDead(local) => {
                    if local as usize >= original.locals.len() {
                        return Err("source storage local is unknown");
                    }
                }
                s::Action::StorageEnd { first, last } => {
                    if first > last || last as usize >= original.locals.len() {
                        return Err("source storage suffix is reversed or foreign");
                    }
                }
                s::Action::Project(projection) => {
                    self.place(original, s::Place::Projection(projection), None, work)?;
                }
                s::Action::Evaluate(value) => {
                    if value as usize >= original.values.len() {
                        return Err("source evaluated value is unknown");
                    }
                }
                s::Action::Store { place, value } => {
                    self.place(original, place, None, work)?;
                    if value as usize >= original.values.len() {
                        return Err("source stored value is unknown");
                    }
                }
                s::Action::CheckInitialized(place) | s::Action::Mention(place) => {
                    self.place(original, place, None, work)?;
                }
                s::Action::GuardStart(guard) | s::Action::GuardUse(guard) => {
                    Self::guard(original, guard)?;
                }
                s::Action::BindView { view, place } => {
                    self.place(original, place, None, work)?;
                    let Some(g::LocalKind::Guard(guard)) =
                        original.locals.get(view as usize).map(|local| local.kind)
                    else {
                        return Err("source guard view binds an ordinary local");
                    };
                    Self::guard(original, guard)?;
                }
                s::Action::Select { projection, anchor } => {
                    self.place(original, s::Place::Projection(projection), None, work)?;
                    self.place(original, anchor, None, work)?;
                }
            }
        }
        work.charge(original.statements.len())?;
        let mut covered = vec![false; original.statements.len()];
        if original.blocks.is_empty() {
            return Err("source original has no actual entry block");
        }
        let mut has_exceptional = false;
        for block in &original.blocks {
            Self::site(original, block.site, work)?;
            block_statements(original, block, async_body, &mut covered, work)?;
            match block.terminator {
                g::Terminator::Return(value) if value as usize >= original.values.len() => {
                    return Err("source return value is unknown");
                }
                g::Terminator::Branch { condition, .. }
                    if condition as usize >= original.values.len() =>
                {
                    return Err("source branch condition is unknown");
                }
                _ => {}
            }
            has_exceptional |= block.terminator.exceptional();
            if block
                .terminator
                .successors()
                .into_iter()
                .flatten()
                .any(|target| target as usize >= original.blocks.len())
            {
                return Err("source CFG successor is foreign");
            }
        }
        work.charge(covered.len())?;
        if covered.contains(&false) {
            return Err("source CFG statements have incomplete block coverage");
        }
        Ok(has_exceptional)
    }
    /// Text ordinals follow value order densely and cover the text column.
    fn texts(original: &s::Original, work: &mut Work) -> Result<(), &'static str> {
        let mut next = 0_u32;
        for value in &original.values {
            work.charge(1)?;
            if let s::ValueKind::Text(ordinal) | s::ValueKind::TextEquals { text: ordinal, .. } =
                value.kind
            {
                if ordinal != next {
                    return Err("source text ordinal leaves its value order");
                }
                next = next.saturating_add(1);
            }
        }
        let count = original.texts.as_ref().map_or(0, |texts| texts.rows.len());
        if count != next as usize {
            return Err("source text column differs from its text values");
        }
        Ok(())
    }
    fn guard(original: &s::Original, guard: u32) -> Result<(), &'static str> {
        if original
            .guards
            .as_ref()
            .is_none_or(|guards| guard as usize >= guards.rows.len())
        {
            return Err("source guard ordinal is outside its guard table");
        }
        Ok(())
    }
    /// Each guard owns one contiguous range of guard-view locals and of
    /// tested places, and is started by the body; every guard view lies in
    /// its own guard's range. Which places a guard protects is re-proved by
    /// the consumer's ownership checker over the rebuilt body.
    fn guards(&self, original: &s::Original, work: &mut Work) -> Result<(), &'static str> {
        let Some(guards) = original.guards.as_deref() else {
            return Ok(());
        };
        work.charge(
            guards
                .rows
                .len()
                .saturating_add(guards.places.len())
                .saturating_add(original.locals.len())
                .saturating_add(original.statements.len()),
        )?;
        for &place in &guards.places {
            self.place(original, place, None, work)?;
        }
        let mut started = vec![false; guards.rows.len()];
        for statement in &original.statements {
            if let s::Action::GuardStart(guard) = statement.action
                && let Some(slot) = started.get_mut(guard as usize)
            {
                *slot = true;
            }
        }
        if started.contains(&false) {
            return Err("source guard table names a guard its body never starts");
        }
        let mut owner = vec![None; original.locals.len()];
        for (ordinal, guard) in (0_u32..).zip(&guards.rows) {
            guard.tested.slice(&guards.places)?;
            for local in guard.views.start..guard.views.end {
                let slot = owner
                    .get_mut(local as usize)
                    .ok_or("source guard views leave their body locals")?;
                if slot.replace(ordinal).is_some() {
                    return Err("source guard view ranges overlap");
                }
            }
        }
        for (local, owner) in original.locals.iter().zip(owner) {
            match (local.kind, owner) {
                (g::LocalKind::Guard(guard), Some(owner)) if guard == owner => {}
                (g::LocalKind::Guard(_), _) | (_, Some(_)) => {
                    return Err("source guard view belongs to another guard");
                }
                _ => {}
            }
        }
        Ok(())
    }
    fn location(
        original: &s::Original,
        location: g::Location,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        work.charge(1)?;
        let valid = match location {
            g::Location::At { block, before } => {
                original.blocks.get(block as usize).is_some_and(|block| {
                    before >= block.statements.start && before <= block.statements.end
                })
            }
            g::Location::Edge { block, target } => original
                .blocks
                .get(block as usize)
                .is_some_and(|block| block.terminator.successors().contains(&Some(target))),
        };
        if !valid {
            return Err("source storage location is foreign to its actual CFG");
        }
        Ok(())
    }
    fn temporary(
        original: &s::Original,
        temporary: &g::Temporary,
        work: &mut Work,
    ) -> Result<(), &'static str> {
        Self::site(original, temporary.site, work)?;
        Self::location(
            original,
            g::Location::At {
                block: temporary.block,
                before: temporary.before,
            },
            work,
        )?;
        if temporary.value as usize >= original.values.len()
            || temporary.exits_before as usize > original.exits.len()
            || matches!(temporary.lifetime, g::Lifetime::Scope(scope) if scope as usize >= original.scopes.len())
        {
            return Err("source temporary has foreign value/scope/exit coordinates");
        }
        Ok(())
    }
    fn interrupted_edge(original: &s::Original, location: g::Location) -> Result<(), &'static str> {
        if matches!(
            location, g::Location::Edge { block, target }
                if matches!(original.blocks[block as usize].terminator,
                    g::Terminator::UnwindCleanup { cleanup, .. } if cleanup == target)
        ) {
            Ok(())
        } else {
            Err("source interrupted result requires an exceptional cleanup edge")
        }
    }
}

fn block_statements(
    original: &s::Original,
    block: &g::Block,
    async_body: bool,
    covered: &mut [bool],
    work: &mut Work,
) -> Result<(), &'static str> {
    let statements = block.statements.slice(&original.statements)?;
    let mut previous = None;
    for (index, statement) in (block.statements.start..block.statements.end).zip(statements) {
        work.charge(1)?;
        if std::mem::replace(&mut covered[index as usize], true) {
            return Err("source CFG blocks overlap actual statement ownership");
        }
        if async_body
            && let s::Action::Evaluate(value) = statement.action
            && let s::ValueKind::Await { poll, .. } = original.values[value as usize].kind
            && previous != Some(s::Action::Evaluate(poll))
        {
            return Err("source await lost the immediately preceding poll evaluation in its block");
        }
        previous = Some(statement.action);
    }
    Ok(())
}

#[derive(Clone, Copy, Default)]
struct ResumeExits {
    scope: Option<u32>,
    interrupted: bool,
    protected: ProtectedExit,
    predecessor: Predecessor,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum ProtectedExit {
    #[default]
    Missing,
    Scope(Option<u32>),
}

#[derive(Clone, Copy, Default)]
enum Predecessor {
    #[default]
    Missing,
    Single(usize),
    Multiple,
}

const SCOPES: &str = "source assembly cleanup lacks its complete scope exit";

impl ResumeExits {
    fn edge(&mut self, end: g::End) -> Result<(), &'static str> {
        match end {
            g::End::Scopes { inner, outer: None } => {
                if self.scope.replace(inner).is_some() {
                    return Err(SCOPES);
                }
            }
            g::End::InterruptedLocal(_) | g::End::InterruptedTemporary(_)
                if self.scope.is_none() && !std::mem::replace(&mut self.interrupted, true) => {}
            _ => return Err(SCOPES),
        }
        Ok(())
    }
}

fn exceptional_edges(original: &s::Original, work: &mut Work) -> Result<(), &'static str> {
    const ROUTE: &str = "source assembly cleanup does not exclusively reach its resume block";
    const PROTECTED: &str = "source protected cleanup requires its actual lexical scope exit";
    if original.assembly.is_none() || original.blocks[0].terminator == g::Terminator::Resume {
        return Err(ROUTE);
    }
    work.charge(original.blocks.len())?;
    let mut incoming = vec![false; original.blocks.len()];
    let mut exits = vec![ResumeExits::default(); original.blocks.len()];
    for (index, block) in original.blocks.iter().enumerate() {
        let cleanup = match block.terminator {
            g::Terminator::Unwind { normal, cleanup }
            | g::Terminator::UnwindCleanup {
                normal, cleanup, ..
            } if normal != cleanup => Some(cleanup),
            g::Terminator::Unwind { .. } | g::Terminator::UnwindCleanup { .. } => {
                return Err(ROUTE);
            }
            _ => None,
        };
        for target in block.terminator.successors().into_iter().flatten() {
            let destination = &original.blocks[target as usize];
            let resumes = destination.terminator == g::Terminator::Resume;
            if resumes != (Some(target) == cleanup) {
                return Err(ROUTE);
            }
            incoming[target as usize] |= resumes;
            let predecessor = &mut exits[target as usize].predecessor;
            *predecessor = match predecessor {
                Predecessor::Missing => Predecessor::Single(index),
                _ => Predecessor::Multiple,
            };
        }
    }
    for exit in &original.exits {
        work.charge(1)?;
        match exit.location {
            g::Location::Edge { block, target } if incoming[target as usize] => {
                exits[block as usize].edge(exit.end)?;
            }
            g::Location::At { block, before }
                if matches!(original.blocks[block as usize].terminator,
                    g::Terminator::UnwindCleanup { before: at, .. } if before == at) =>
            {
                if let g::End::Scopes { outer, .. } = exit.end {
                    // Multiple ordinary scope exits can share an instruction
                    // boundary. The one that ends this block is the last one.
                    exits[block as usize].protected = ProtectedExit::Scope(outer);
                }
            }
            _ => {}
        }
    }
    for (index, block) in original.blocks.iter().enumerate() {
        match block.terminator {
            g::Terminator::Unwind { .. } if exits[index].scope.is_none() => return Err(SCOPES),
            g::Terminator::UnwindCleanup { before, .. }
                if !protected_exit(original, &exits, index, before) =>
            {
                return Err(PROTECTED);
            }
            g::Terminator::Resume
                if !incoming[index] || block.statements.start != block.statements.end =>
            {
                return Err(ROUTE);
            }
            _ => {}
        }
    }
    Ok(())
}

fn protected_exit(
    original: &s::Original,
    exits: &[ResumeExits],
    index: usize,
    before: u32,
) -> bool {
    let block = &original.blocks[index];
    let exit = exits[index];
    let expected = ProtectedExit::Scope(exit.scope);
    if before == block.statements.end {
        return exit.protected == expected;
    }
    // The builder can end the local suffix after its lexical exit. The two
    // cleanup blocks then share the same remaining scope on unwind.
    let Predecessor::Single(previous) = exit.predecessor else {
        return false;
    };
    let predecessor = &original.blocks[previous];
    before == block.statements.start
        && before.checked_add(1) == Some(block.statements.end)
        && block.site == predecessor.site
        && !exit.interrupted
        && exits[previous].protected == expected
        && matches!(predecessor.terminator, g::Terminator::UnwindCleanup { normal, before, .. }
            if normal as usize == index && before == predecessor.statements.end)
        && matches!(
            original.statements[before as usize].action,
            s::Action::StorageEnd { .. }
        )
}

//! Authored blocks keep their execution edges and lexical scope exits.
use super::super::super::framing::relocate_place;
use super::{AwaitPoint, Body, Emit, Exit, Statement, Suspension, index};
use crate::body::{
    drops::values::{Release, return_delivery},
    ir::{
        Action, Block, BlockId, LocalId, LocalKind, Place, ProjectionId, ProjectionKind, Rvalue,
        Temporary, Terminator, ValueId, VariantId,
    },
    storage::{End, Location},
};
use crate::support::hash::HashMap;
use std::ops::Range;

pub(super) fn sites(
    body: &Body,
    points: &[AwaitPoint],
    captures: u32,
    ready: VariantId,
) -> Result<Vec<Suspension>, &'static str> {
    let mut inventory = Inventory::new(body)?;
    if inventory.captures != captures {
        return Err("generated poll lost its actual capture inventory");
    }
    points
        .iter()
        .map(|point| {
            let suspension = inventory.next(point.block, point.result, point.statement)?;
            if point.future != suspension.converted {
                return Err("suspending poll lost its ordered checked await sites");
            }
            if suspension.ready != ready {
                return Err("suspending poll changed its actual child Ready variant");
            }
            Ok(suspension)
        })
        .collect()
}

/// Authored stack roots whose address could survive a suspension. A raw
/// address or unknown place retains its separate capability boundary. Using
/// lexical storage is conservative even when a particular reference is dead.
pub(crate) fn suspended_borrow_roots(
    body: &Body,
    points: &[AwaitPoint],
) -> Result<Option<Box<[LocalId]>>, &'static str> {
    let roots = borrow_roots(body);
    let mut addressed = vec![false; body.locals.len()];
    for value in &body.values {
        match value.kind {
            Rvalue::Borrow { place, .. } | Rvalue::Reborrow { place, .. } => {
                match borrow_root(&roots, place) {
                    BorrowRoot::Local(id) => {
                        *addressed
                            .get_mut(id.0 as usize)
                            .ok_or("unknown borrowed stack local")? = true;
                    }
                    BorrowRoot::Existing => {}
                    BorrowRoot::Unsupported => return Ok(None),
                }
            }
            Rvalue::Address(_) => return Ok(None),
            _ => {}
        }
    }
    if !addressed.contains(&true) {
        return Ok(Some(Box::default()));
    }
    let mut inventory = Inventory::read(body, capture_count(body)?)?;
    let mut visited = vec![false; body.locals.len()];
    for point in points {
        let site = inventory.next(point.block, point.result, point.statement)?;
        let mut cursor = site.storage.map(|(_, top)| top);
        while let Some(local) = cursor {
            let ordinal = local.0 as usize;
            // Any ancestor of an already visited local is also visited.
            // Even deeply nested storage is walked at most once per local.
            if std::mem::replace(&mut visited[ordinal], true) {
                break;
            }
            cursor = body.locals[ordinal].storage_parent;
        }
    }
    Ok(Some(
        (0_u32..)
            .zip(addressed.into_iter().zip(visited))
            .filter_map(|(id, (addressed, visited))| (addressed && visited).then_some(LocalId(id)))
            .collect(),
    ))
}

#[derive(Clone, Copy)]
enum BorrowRoot {
    Local(LocalId),
    /// A static already has stable storage. A reference dereference does not
    /// create a new address for its pointer slot. The authored proof keeps the
    /// original loan, and any borrow of its local referent is checked separately.
    Existing,
    Unsupported,
}

fn borrow_roots(body: &Body) -> Vec<BorrowRoot> {
    let mut roots = Vec::with_capacity(body.projections.len());
    for projection in &body.projections {
        let root = match projection.kind {
            // The capture boundary restricts access, without creating new
            // storage. A captured reference keeps the dereference's backing.
            ProjectionKind::CaptureBoundary { .. }
            | ProjectionKind::Field(_)
            | ProjectionKind::ConstantIndex(_)
            | ProjectionKind::Index { .. } => borrow_root(&roots, projection.base),
            ProjectionKind::Dereference { .. } => BorrowRoot::Existing,
            _ => BorrowRoot::Unsupported,
        };
        roots.push(root);
    }
    roots
}

fn borrow_root(roots: &[BorrowRoot], place: Place) -> BorrowRoot {
    match place {
        Place::Local(id) => BorrowRoot::Local(id),
        Place::Static(_) => BorrowRoot::Existing,
        Place::Projection(id) => roots
            .get(id.0 as usize)
            .copied()
            .unwrap_or(BorrowRoot::Unsupported),
        Place::Temporary(_) => BorrowRoot::Unsupported,
    }
}

#[derive(Clone, Copy)]
pub(super) enum BlockStorage {
    Unreached,
    Live(Option<LocalId>),
}
impl BlockStorage {
    fn top(self) -> Result<Option<LocalId>, &'static str> {
        match self {
            Self::Unreached => Err("suspend site is outside the reachable source CFG"),
            Self::Live(top) => Ok(top),
        }
    }
}

pub(super) struct Inventory<'a> {
    body: &'a Body,
    pub(super) captures: u32,
    entries: Vec<BlockStorage>,
    roots: Vec<LocalId>,
    previous: Option<Suspension>,
}
impl<'a> Inventory<'a> {
    pub(super) fn new(body: &'a Body) -> Result<Self, &'static str> {
        let captures = check_locals(body)?;
        Self::read(body, captures)
    }

    fn read(body: &'a Body, captures: u32) -> Result<Self, &'static str> {
        Ok(Self {
            body,
            captures,
            entries: local_entries(body)?,
            roots: storage_roots(body)?,
            previous: None,
        })
    }

    pub(super) fn next(
        &mut self,
        block: BlockId,
        awaited: ValueId,
        at: u32,
    ) -> Result<Suspension, &'static str> {
        let Some(Rvalue::Await {
            future,
            poll,
            signature,
            ready,
        }) = self
            .body
            .values
            .get(awaited.0 as usize)
            .map(|value| value.kind)
        else {
            return Err("suspending poll lost its actual await");
        };
        let source = self
            .body
            .blocks
            .get(block.0 as usize)
            .ok_or("suspending poll lost its source await block")?;
        let method = at
            .checked_sub(1)
            .ok_or("suspending poll lost its actual poll site")?;
        if !(source.start..source.end).contains(&method)
            || at >= source.end
            || self.body.statements[method as usize].action != Action::Evaluate(poll)
            || self.body.statements[at as usize].action != Action::Evaluate(awaited)
        {
            return Err("suspending poll lost its actual poll and await statements");
        }
        let storage = self.storage_before(block, source.start, method)?;
        let cleanup = match source.terminator {
            Terminator::Unwind { cleanup, .. } if at + 1 == source.end => Some(cleanup),
            _ => None,
        };
        let site = Suspension {
            source_block: block,
            source_end: method,
            storage,
            cleanup,
            converted: future,
            method: poll,
            signature,
            ready,
            awaited,
        };
        self.previous = Some(site);
        Ok(site)
    }

    fn storage_before(
        &self,
        block: BlockId,
        start: u32,
        end: u32,
    ) -> Result<Option<(LocalId, LocalId)>, &'static str> {
        let (start, mut top) = match self.previous {
            Some(site) if site.source_block == block => {
                (site.source_end + 2, site.storage.map(|(_, last)| last))
            }
            _ => (start, self.entries[block.0 as usize].top()?),
        };
        let span = self
            .body
            .statements
            .get(start as usize..end as usize)
            .ok_or("suspending poll changed the authored await order")?;
        for statement in span {
            top = advance_local(self.body, top, statement.action)?;
        }
        Ok(top.map(|last| (self.roots[last.0 as usize], last)))
    }
}

pub(super) fn capture_count(body: &Body) -> Result<u32, &'static str> {
    let captures = body
        .locals
        .iter()
        .take_while(|local| matches!(local.kind, LocalKind::Parameter(_)))
        .count();
    if body
        .blocks
        .first()
        .is_none_or(|block| block.start != 0 || (block.end as usize) < captures)
    {
        return Err("suspending poll lost its authored capture entry");
    }
    let transfers = body
        .statements
        .get(..captures)
        .ok_or("suspending poll lost its capture transfers")?;
    for (ordinal, (local, statement)) in (0..).zip(body.locals.iter().zip(transfers)) {
        if local.kind != LocalKind::Parameter(ordinal)
            || statement.action != Action::StorageLive(LocalId(ordinal))
        {
            return Err("suspending poll changed the authored capture transfers");
        }
    }
    index(captures)
}

fn authored_projections(body: &Body) -> bool {
    body.projections
        .iter()
        .enumerate()
        .all(|(ordinal, projection)| {
            matches!(
                projection.kind,
                ProjectionKind::CaptureBoundary { .. }
                    | ProjectionKind::Field(_)
                    | ProjectionKind::ConstantIndex(_)
                    | ProjectionKind::Index { .. }
                    | ProjectionKind::Dereference { .. }
                    | ProjectionKind::RawDereference { .. }
            ) && match projection.base {
                Place::Local(id) => (id.0 as usize) < body.locals.len(),
                Place::Projection(id) => (id.0 as usize) < ordinal,
                Place::Temporary(value) => (value.0 as usize) < body.values.len(),
                // The original static remains the base in the generated
                // body. Only evaluated local inputs, such as an array
                // index, can need suspension storage.
                Place::Static(_) => body.place_type(projection.base).is_some(),
            }
        })
}

fn check_locals(body: &Body) -> Result<u32, &'static str> {
    let captures = capture_count(body)?;
    if !authored_projections(body)
        || body.assembly.is_some()
        || body.locals[captures as usize..].iter().any(|local| {
            !matches!(
                local.kind,
                LocalKind::Binding | LocalKind::Merge | LocalKind::Guard(_)
            )
        })
    {
        return Err("suspending poll requires cleanup-free local storage");
    }
    Ok(captures)
}

fn storage_roots(body: &Body) -> Result<Vec<LocalId>, &'static str> {
    let mut roots = Vec::with_capacity(body.locals.len());
    for (ordinal, local) in (0..).zip(&body.locals) {
        let root = if let Some(parent) = local.storage_parent {
            *roots
                .get(parent.0 as usize)
                .ok_or("invalid authored storage ancestry")?
        } else {
            LocalId(ordinal)
        };
        roots.push(root);
    }
    Ok(roots)
}

fn local_entries(body: &Body) -> Result<Vec<BlockStorage>, &'static str> {
    let mut entries = vec![BlockStorage::Unreached; body.blocks.len()];
    entries[0] = BlockStorage::Live(None);
    let mut work = vec![BlockId(0)];
    while let Some(id) = work.pop() {
        let block = &body.blocks[id.0 as usize];
        let mut top = entries[id.0 as usize].top()?;
        for statement in body.statements(block) {
            top = advance_local(body, top, statement.action)?;
        }
        let targets = match block.terminator {
            Terminator::Jump(target)
            | Terminator::Unwind { normal: target, .. }
            | Terminator::UnwindCleanup { normal: target, .. } => [Some(target), None],
            Terminator::Branch { yes, no, .. }
            | Terminator::FalseEdge {
                real: yes,
                imaginary: no,
            } => [Some(yes), Some(no)],
            Terminator::Return(_) | Terminator::Resume | Terminator::Unreachable => [None; 2],
            Terminator::Panic => {
                return Err("suspending poll requires an explicit authored panic call");
            }
        };
        for target in targets.into_iter().flatten() {
            let entry = entries
                .get_mut(target.0 as usize)
                .ok_or("suspending poll lost an authored branch target")?;
            match *entry {
                BlockStorage::Live(known) if known == top => {}
                BlockStorage::Live(_) => {
                    return Err("suspending poll requires equal local storage at source joins");
                }
                BlockStorage::Unreached => {
                    *entry = BlockStorage::Live(top);
                    work.push(target);
                }
            }
        }
    }
    Ok(entries)
}

fn advance_local(
    body: &Body,
    top: Option<LocalId>,
    action: Action,
) -> Result<Option<LocalId>, &'static str> {
    let parent = |local: LocalId| {
        body.locals
            .get(local.0 as usize)
            .map(|row| row.storage_parent)
            .ok_or("suspending poll lost an authored local storage endpoint")
    };
    match action {
        Action::StorageLive(local) if parent(local)? == top => Ok(Some(local)),
        Action::StorageDead(local) if top == Some(local) => parent(local),
        Action::StorageEnd { first, last } if top == Some(last) => parent(first),
        Action::Evaluate(_)
        | Action::Project(_)
        | Action::Select { .. }
        | Action::GuardStart(_)
        | Action::GuardUse(_)
        | Action::BindView { .. }
        | Action::CheckInitialized(_)
        | Action::Mention(_)
        | Action::Store {
            place: Place::Local(_) | Place::Projection(_),
            ..
        } => Ok(top),
        _ => Err("suspending poll changed the authored local storage stack"),
    }
}

pub(super) struct Original {
    pub(super) statements: Vec<Statement>,
    pub(super) blocks: Vec<Block>,
    exits: Vec<(usize, Exit)>,
    edges: Vec<(usize, Exit)>,
    projection_offset: u32,
    places: Vec<(usize, Temporary)>,
    births: Vec<(usize, Temporary)>,
    keep_exit_order: bool,
    pub(super) returns: HashMap<BlockId, (Release, BlockId)>,
}

pub(super) fn original_returns(body: &Body) -> Result<HashMap<BlockId, Release>, &'static str> {
    let mut result = HashMap::default();
    let Some(owned) = &body.owned else {
        return Ok(result);
    };
    for &release in &owned.returned {
        let Location::At { block, .. } = release.location else {
            return Err("async owned return has no authored statement point");
        };
        if result.insert(block, release).is_some() {
            return Err("async return block contains conflicting ownership transfers");
        }
    }
    Ok(result)
}

#[derive(Clone, Copy)]
pub(super) enum ReturnPhase {
    Unsplit,
    Before(Release),
    After(Release),
}

impl ReturnPhase {
    fn belongs(self, location: Location, ordinal: usize, birth: bool) -> bool {
        let (release, before) = match self {
            Self::Unsplit => return true,
            Self::Before(release) => (release, true),
            Self::After(release) => (release, false),
        };
        if release.location != location {
            return !before;
        }
        let limit = release.exits_before as usize;
        before == (ordinal < limit || birth && ordinal == limit)
    }
}

impl Original {
    pub(super) fn take(body: &mut Body, first: u32) -> Result<Self, &'static str> {
        let returns = original_returns(body)?
            .into_iter()
            .map(|(block, release)| Ok((block, (release, return_delivery(&body.blocks, release)?))))
            .collect::<Result<_, &'static str>>()?;
        let exits = &mut body
            .storage
            .as_mut()
            .ok_or("suspending poll lost its actual scope exits")?
            .exits;
        let mut previous = first;
        let mut valid_edges = true;
        for exit in &*exits {
            if !matches!(
                exit.end,
                End::Scopes(_) | End::InterruptedResult(Place::Local(_) | Place::Temporary(_))
            ) {
                return Err("suspending poll requires lexical source scope exits");
            }
            match exit.location {
                Location::At { block, before } => {
                    if previous > before
                        || body
                            .blocks
                            .get(block.0 as usize)
                            .is_none_or(|data| !(data.start..=data.end).contains(&before))
                    {
                        return Err("suspending poll changed the authored scope order");
                    }
                    previous = before;
                }
                Location::Edge { block, target } => {
                    valid_edges &= (block.0 as usize + 1) < body.blocks.len()
                        && (target.0 as usize) < body.blocks.len();
                }
            }
        }
        if !valid_edges {
            return Err("suspending poll changed an authored scope edge");
        }
        let mut births = Vec::new();
        if let Some(owned) = &mut body.owned {
            owned.returned.clear();
            births.extend(
                owned
                    .created
                    .iter()
                    .copied()
                    .enumerate()
                    .filter(|(_, birth)| {
                        // The generated Ready edge, not a source interval, evaluates this read.
                        !matches!(
                            body.values[birth.value.0 as usize].kind,
                            Rvalue::Await { .. }
                        )
                    }),
            );
            for original in &mut owned.created {
                original.block = BlockId(u32::MAX);
            }
            births.sort_unstable_by_key(|(_, birth)| (birth.before, birth.block.0));
        }
        let mut places: Vec<_> = body.temporaries.iter().copied().enumerate().collect();
        for place in &mut body.temporaries {
            place.block = BlockId(u32::MAX);
        }
        places.sort_unstable_by_key(|(_, place)| (place.before, place.block.0));
        let keep_exit_order = body.owned.is_some() || !places.is_empty();
        let saved = std::mem::take(exits);
        if keep_exit_order {
            exits.extend(saved.iter().map(|exit| Exit {
                location: Location::At {
                    block: BlockId(u32::MAX),
                    before: u32::MAX,
                },
                end: exit.end,
            }));
        }
        let (exits, mut edges): (Vec<_>, Vec<_>) = saved
            .into_iter()
            .enumerate()
            .partition(|(_, exit)| matches!(exit.location, Location::At { .. }));
        edges.sort_by_key(|(_, exit)| edge_from(exit));
        Ok(Self {
            statements: std::mem::take(&mut body.statements),
            blocks: std::mem::take(&mut body.blocks),
            exits,
            edges,
            projection_offset: first + 3,
            places,
            births,
            keep_exit_order,
            returns,
        })
    }

    pub(super) fn append(
        &self,
        emit: &mut Emit<'_>,
        original: BlockId,
        range: Range<u32>,
        phase: ReturnPhase,
    ) -> Result<(), &'static str> {
        self.relocate(emit, original, range.clone(), phase)?;
        for &source in &self.statements[range.start as usize..range.end as usize] {
            emit.body.statements.push(Statement {
                source: source.source,
                action: shift_action(source.action, self.projection_offset)?,
            });
        }
        Ok(())
    }

    pub(super) fn require_relocated(&self, body: &Body) -> Result<(), &'static str> {
        if !self.keep_exit_order {
            return Ok(());
        }
        let storage = body
            .storage
            .as_ref()
            .ok_or("suspending poll lost its relocated scopes")?;
        let exits = storage
            .exits
            .get(..self.exits.len() + self.edges.len())
            .ok_or("suspending poll lost its authored exit inventory")?;
        if exits.iter().any(|exit| {
            matches!(
                exit.location,
                Location::At {
                    block: BlockId(u32::MAX),
                    ..
                }
            )
        }) || body
            .temporaries
            .iter()
            .chain(body.owned.iter().flat_map(|owned| &owned.created))
            .any(|row| row.block == BlockId(u32::MAX))
        {
            return Err("suspending poll omitted an authored cleanup event");
        }
        Ok(())
    }

    pub(super) fn relocate(
        &self,
        emit: &mut Emit<'_>,
        original: BlockId,
        range: Range<u32>,
        phase: ReturnPhase,
    ) -> Result<(), &'static str> {
        let destination = index(emit.body.statements.len())?;
        let block = BlockId(index(emit.body.blocks.len())?);
        let exits = &mut emit
            .body
            .storage
            .as_mut()
            .ok_or("suspending poll lost its actual scope exits")?
            .exits;
        let index = self.exits.partition_point(
            |(_, exit)| matches!(exit.location, Location::At { before, .. } if before < range.start),
        );
        for (ordinal, exit) in &self.exits[index..] {
            let Location::At {
                block: source,
                before,
            } = exit.location
            else {
                return Err("suspending poll lost an authored scope exit");
            };
            if before >= range.end {
                break;
            }
            if source != original || !phase.belongs(exit.location, *ordinal, false) {
                continue;
            }
            let relocated = Exit {
                location: Location::At {
                    block,
                    before: destination + before - range.start,
                },
                end: exit.end,
            };
            self.record_exit(exits, *ordinal, relocated)?;
        }
        let destination = (block, destination);
        relocate_temporaries(
            &self.places,
            &mut emit.body.temporaries,
            original,
            range.clone(),
            destination,
            phase,
        )?;
        if !self.births.is_empty() {
            let owned = emit
                .body
                .owned
                .as_mut()
                .ok_or("suspending poll lost its owned births")?;
            relocate_temporaries(
                &self.births,
                &mut owned.created,
                original,
                range,
                destination,
                phase,
            )?;
        }
        Ok(())
    }

    pub(super) fn relocate_edges(
        &self,
        body: &mut Body,
        original: BlockId,
        target: impl Fn(BlockId) -> Result<Option<BlockId>, &'static str>,
    ) -> Result<(), &'static str> {
        let generated = BlockId(index(body.blocks.len())?);
        let exits = &mut body
            .storage
            .as_mut()
            .ok_or("suspending poll lost its authored edge exits")?
            .exits;
        let first = self
            .edges
            .partition_point(|(_, exit)| edge_from(exit) < original.0);
        for (ordinal, exit) in self.edges[first..]
            .iter()
            .take_while(|(_, exit)| edge_from(exit) == original.0)
        {
            let Location::Edge {
                target: destination,
                ..
            } = exit.location
            else {
                return Err("suspending poll lost its source edge");
            };
            if let Some(target) = target(destination)? {
                self.record_exit(
                    exits,
                    *ordinal,
                    Exit {
                        location: Location::Edge {
                            block: generated,
                            target,
                        },
                        end: match exit.end {
                            End::InterruptedResult(Place::Local(local)) => {
                                End::InterruptedResult(Place::Local(shift_local(local)))
                            }
                            end => end,
                        },
                    },
                )?;
            }
        }
        Ok(())
    }

    fn record_exit(
        &self,
        exits: &mut Vec<Exit>,
        ordinal: usize,
        exit: Exit,
    ) -> Result<(), &'static str> {
        if self.keep_exit_order {
            let saved = exits
                .get_mut(ordinal)
                .ok_or("suspending poll lost a scoped exit ordinal")?;
            if !matches!(
                saved.location,
                Location::At {
                    block: BlockId(u32::MAX),
                    ..
                }
            ) {
                return Err("suspending poll relocated a scoped exit twice");
            }
            *saved = exit;
        } else {
            exits.push(exit);
        }
        Ok(())
    }

    pub(super) fn endpoints(
        &self,
        emit: &mut Emit<'_>,
        original: BlockId,
        block: &Block,
        phase: ReturnPhase,
        target: impl Fn(BlockId) -> Result<Option<BlockId>, &'static str>,
    ) -> Result<(), &'static str> {
        self.relocate(emit, original, block.end..block.end + 1, phase)?;
        self.relocate_edges(emit.body, original, target)
    }
}

fn relocate_temporaries(
    rows: &[(usize, Temporary)],
    relocated: &mut [Temporary],
    original: BlockId,
    range: Range<u32>,
    (block, destination): (BlockId, u32),
    phase: ReturnPhase,
) -> Result<(), &'static str> {
    let first = rows.partition_point(|(_, row)| row.before < range.start);
    for &(ordinal, row) in rows[first..]
        .iter()
        .take_while(|(_, row)| row.before < range.end)
    {
        let location = Location::At {
            block: row.block,
            before: row.before,
        };
        if row.block != original || !phase.belongs(location, row.exits_before as usize, true) {
            continue;
        }
        let target = relocated
            .get_mut(ordinal)
            .ok_or("suspending poll lost a temporary place ordinal")?;
        if target.block != BlockId(u32::MAX) {
            return Err("suspending poll relocated a temporary place twice");
        }
        target.block = block;
        target.before = destination + row.before - range.start;
    }
    Ok(())
}

pub(super) fn relocate_await_birth(body: &mut Body, awaited: ValueId) -> Result<(), &'static str> {
    let block = BlockId(index(body.blocks.len())?);
    let before = index(body.statements.len())?;
    let birth = body
        .owned
        .as_mut()
        .and_then(|owned| owned.creation_mut(awaited))
        .ok_or("generated await lost its authored owned value")?;
    if birth.block != BlockId(u32::MAX) {
        return Err("suspending poll relocated an owned await twice");
    }
    birth.block = block;
    birth.before = before;
    Ok(())
}

fn edge_from(exit: &Exit) -> u32 {
    if let Location::Edge { block, .. } = exit.location {
        block.0
    } else {
        u32::MAX
    }
}

pub(super) fn after_await(
    terminator: Terminator,
    moved_cleanup: Option<BlockId>,
) -> Result<Terminator, &'static str> {
    let Some(moved) = moved_cleanup else {
        return Ok(terminator);
    };
    match terminator {
        Terminator::Unwind { normal, cleanup } if cleanup == moved => Ok(Terminator::Jump(normal)),
        _ => Err("suspending poll lost the source await's unwind successor"),
    }
}

pub(super) fn terminator(
    terminator: Terminator,
    (original_start, generated_start): (u32, u32),
    inserted: Option<u32>,
    target: impl Fn(BlockId) -> Result<BlockId, &'static str>,
) -> Result<Terminator, &'static str> {
    Ok(match terminator {
        Terminator::Jump(block) => Terminator::Jump(target(block)?),
        Terminator::Branch { condition, yes, no } => Terminator::Branch {
            condition,
            yes: target(yes)?,
            no: target(no)?,
        },
        Terminator::FalseEdge { real, imaginary } => Terminator::FalseEdge {
            real: target(real)?,
            imaginary: target(imaginary)?,
        },
        Terminator::Unwind { normal, cleanup } => Terminator::Unwind {
            normal: target(normal)?,
            cleanup: target(cleanup)?,
        },
        Terminator::UnwindCleanup {
            normal,
            cleanup,
            before,
        } => Terminator::UnwindCleanup {
            normal: target(normal)?,
            cleanup: target(cleanup)?,
            before: before
                .checked_sub(original_start)
                .and_then(|offset| generated_start.checked_add(offset))
                .and_then(|point| {
                    point.checked_add(u32::from(inserted.is_some_and(|at| at <= before)))
                })
                .ok_or("async cleanup must be inside the active source segment")?,
        },
        Terminator::Return(_) | Terminator::Resume | Terminator::Unreachable => terminator,
        Terminator::Panic => {
            return Err("suspending poll requires an explicit authored panic call");
        }
    })
}

fn shift_local(local: LocalId) -> LocalId {
    LocalId(local.0 + 2)
}

fn shift_action(action: Action, projections: u32) -> Result<Action, &'static str> {
    Ok(match action {
        Action::StorageLive(local) => Action::StorageLive(shift_local(local)),
        Action::StorageDead(local) => Action::StorageDead(shift_local(local)),
        Action::StorageEnd { first, last } => {
            Action::end_storage(shift_local(first), shift_local(last))
        }
        Action::Project(id) => Action::Project(ProjectionId(id.0 + projections)),
        Action::Select { projection, anchor } => Action::Select {
            projection: ProjectionId(projection.0 + projections),
            anchor: relocate_place(anchor, projections),
        },
        Action::CheckInitialized(place) => {
            Action::CheckInitialized(relocate_place(place, projections))
        }
        Action::Mention(place) => Action::Mention(relocate_place(place, projections)),
        Action::BindView { view, place } => Action::BindView {
            view: shift_local(view),
            place: relocate_place(place, projections),
        },
        Action::Store {
            place: place @ (Place::Local(_) | Place::Projection(_)),
            value,
        } => Action::Store {
            place: relocate_place(place, projections),
            value,
        },
        Action::Evaluate(_) | Action::GuardStart(_) | Action::GuardUse(_) => action,
        _ => return Err("suspending poll requires a straight-line local operation"),
    })
}

pub(super) fn require_retained(
    body: &Body,
    start: usize,
    source: &[Statement],
    projection_offset: u32,
) -> Result<(), &'static str> {
    let retained = body
        .statements
        .get(start..start + source.len())
        .ok_or("suspending poll lost its checked source expressions")?;
    for (source, actual) in source.iter().zip(retained) {
        if source.source != actual.source
            || shift_action(source.action, projection_offset)? != actual.action
        {
            return Err("suspending poll changed the source's execution order");
        }
    }
    Ok(())
}

pub(super) fn require_guards(
    original: &Body,
    body: &Body,
    offset: u32,
) -> Result<(), &'static str> {
    if original.guards.len() != body.guards.len()
        || original.guard_places.len() != body.guard_places.len()
    {
        return Err("suspending poll changed its source guard inventory");
    }
    for (source, target) in original.guards.iter().zip(&body.guards) {
        if source.tested_start != target.tested_start
            || source.tested_end != target.tested_end
            || source.views_start.checked_add(2) != Some(target.views_start)
            || source.views_end.checked_add(2) != Some(target.views_end)
        {
            return Err("suspending poll changed its source guard range");
        }
    }
    for (&source, &target) in original.guard_places.iter().zip(&body.guard_places) {
        if target != relocate_place(source, offset) {
            return Err("suspending poll changed its source guard place");
        }
    }
    Ok(())
}

/// Revalidate projections against the authored graph. Replay of the
/// specialized body proves their concrete types, bounds and access permissions.
pub(super) fn require_selections(
    original: &Body,
    body: &Body,
    offset: u32,
) -> Result<(), &'static str> {
    if !authored_projections(original) {
        return Err("suspending poll requires supported authored projections");
    }
    // Instantiation keeps the original static-type and permission tables.
    // The permission table is stripped when the body uses no statics.
    if !retains_static_facts(original, body) {
        return Err("suspending poll changed its authored static storage facts");
    }
    if original.temporaries.len() != body.temporaries.len()
        || original
            .temporaries
            .iter()
            .zip(&body.temporaries)
            .any(|(source, target)| {
                source.value != target.value
                    || source.lifetime != target.lifetime
                    || source.source != target.source
                    || source.exits_before != target.exits_before
                    || body
                        .blocks
                        .get(target.block.0 as usize)
                        .is_none_or(|block| !(block.start..=block.end).contains(&target.before))
            })
    {
        return Err("suspending poll changed an authored temporary place");
    }
    let start = offset as usize;
    let relocated = body
        .projections
        .get(start..start + original.projections.len())
        .ok_or("suspending poll lost its authored projections")?;
    for (source, target) in original.projections.iter().zip(relocated) {
        let same_selection = match (source.kind, target.kind) {
            (
                ProjectionKind::CaptureBoundary { mutable },
                ProjectionKind::CaptureBoundary { mutable: actual },
            ) => mutable == actual,
            (ProjectionKind::Field(expected), ProjectionKind::Field(actual)) => expected == actual,
            (ProjectionKind::ConstantIndex(expected), ProjectionKind::ConstantIndex(actual)) => {
                expected == actual
            }
            (
                ProjectionKind::Index { index, length },
                ProjectionKind::Index {
                    index: actual_index,
                    length: actual_length,
                },
            ) => index == actual_index && length == actual_length,
            (
                ProjectionKind::Dereference { region, mutable },
                ProjectionKind::Dereference {
                    region: actual_region,
                    mutable: actual_mutable,
                },
            ) => region == actual_region && mutable == actual_mutable,
            (
                ProjectionKind::RawDereference { mutable },
                ProjectionKind::RawDereference { mutable: actual },
            ) => mutable == actual,
            _ => false,
        };
        if target.base != relocate_place(source.base, offset) || !same_selection {
            return Err("suspending poll changed an authored projection");
        }
    }
    Ok(())
}

fn retains_static_facts(original: &Body, body: &Body) -> bool {
    use std::sync::Arc;
    match (&original.static_types, &body.static_types) {
        (None, None) => body.static_permissions.is_none(),
        (Some(source), Some(generated)) => {
            Arc::ptr_eq(source, generated)
                && match (&original.static_permissions, &body.static_permissions) {
                    (None, None) => true,
                    (Some(source), Some(generated)) => Arc::ptr_eq(source, generated),
                    _ => false,
                }
        }
        _ => false,
    }
}

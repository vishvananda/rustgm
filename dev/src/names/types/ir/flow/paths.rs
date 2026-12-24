use crate::names::types::ir::table_index;
mod inspection;

pub(super) use inspection::Inspection;
pub(crate) use inspection::Ownership;

use crate::fasthash::{HashMap, HashSet};
use std::num::NonZeroU32;
use std::ops::Range;

use crate::names::DefId;
use crate::names::types::aggregates::Aggregates;
use crate::names::types::store::{Shape, array_length};

use super::super::{
    AggregateOp, BOX_PAYLOAD, Body, LocalId, LocalRole, Model, Place, Projection, ProjectionId,
    ProjectionKind, ReadKind, Rvalue, TypeId, Types, ValueId,
};

const MAX_ARRAY_BOUNDARIES: usize = 1_000_000;

#[derive(Clone, Copy, Default)]
pub(in crate::names::types::ir) struct Bits {
    pub(in crate::names::types::ir) start: u32,
    pub(in crate::names::types::ir) end: u32,
}

impl Bits {
    pub(super) fn one(start: u32) -> Self {
        Self {
            start,
            end: start + 1,
        }
    }
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(in crate::names::types::ir) enum Root {
    Local(LocalId),
    Temporary(ValueId),
}

#[derive(Clone, Copy)]
pub(super) enum Origin {
    Local(LocalId),
    Temporary(ValueId),
    Static(DefId),
    Borrowed,
}

impl Origin {
    fn root(self) -> Option<Root> {
        match self {
            Self::Local(id) => Some(Root::Local(id)),
            Self::Temporary(id) => Some(Root::Temporary(id)),
            Self::Static(_) | Self::Borrowed => None,
        }
    }
}

#[derive(Clone, Copy)]
enum Selection {
    Path(u32),
    Union(u32, UnionAccess),
    Elements {
        array: u32,
        start: u64,
        end: u64,
        indexed: bool,
    },
    Indexed(u32),
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum UnionAccess {
    None,
    Field,
    Subfield,
}

#[derive(Clone, Copy)]
enum Member {
    Field(u32),
    Boundary(u64),
}

impl Member {
    fn ordinal(&self) -> u64 {
        match *self {
            Self::Field(field) => u64::from(field),
            Self::Boundary(index) => index,
        }
    }
}

struct Path {
    parent: Option<NonZeroU32>,
    owner: Option<TypeId>,
    bits: Bits,
    edges: Range<u32>,
}

struct Edge {
    ordinal: u64,
    owner: u32,
    child: Option<NonZeroU32>,
    position: u32,
    array: bool,
}

#[derive(Clone, Copy)]
pub(in crate::names::types::ir) struct Access {
    pub(in crate::names::types::ir) bits: Bits,
    parent: Option<NonZeroU32>,
    pub(in crate::names::types::ir) empty: bool,
    pub(in crate::names::types::ir) indexed: bool,
    pub(super) union: UnionAccess,
}

impl Access {
    pub(super) fn whole(bits: Bits) -> Self {
        Self {
            bits,
            parent: None,
            empty: false,
            indexed: false,
            union: UnionAccess::None,
        }
    }

    pub(super) fn parent(&self) -> Option<u32> {
        self.parent.map(|bit| bit.get() - 1)
    }
}

#[derive(Default)]
pub(in crate::names::types::ir) struct Paths {
    roots: HashMap<Root, u32>,
    view_origins: HashMap<LocalId, Place>,
    // Keep the access through a view distinct from its resolved move path.
    view_projections: Vec<bool>,
    pub(super) has_views: bool,
    guard_test_sets: HashSet<Range<u32>>,
    // Locals a mutable borrow can modify while a guard protects them.
    mutably_borrowed: HashSet<LocalId>,
    nodes: Vec<Path>,
    members: HashMap<(u32, u64), u32>,
    edges: Vec<Edge>,
    array_boundaries: usize,
    origins: Vec<Origin>,
    slots: Vec<Option<NonZeroU32>>,
    selections: Vec<Selection>,
    projections: Vec<Access>,
    union_members: HashSet<u32>,
    union_move_bits: Vec<u64>,
    stack: Vec<(u32, u32)>,
    temporaries: Vec<ValueId>,
}

impl Paths {
    fn reset(&mut self) {
        self.roots.clear();
        self.view_origins.clear();
        self.view_projections.clear();
        self.has_views = false;
        self.mutably_borrowed.clear();
        self.nodes.clear();
        self.members.clear();
        self.edges.clear();
        self.array_boundaries = 0;
        self.origins.clear();
        self.slots.clear();
        self.selections.clear();
        self.projections.clear();
        self.union_members.clear();
        self.union_move_bits.clear();
        self.temporaries.clear();
    }

    pub(super) fn gather(
        &mut self,
        model: &Model,
        types: &Types,
        aggregates: &Aggregates,
        body: &Body,
    ) -> Result<(), &'static str> {
        self.reset();
        if !body.has(Body::MOVES) {
            return Ok(());
        }
        let guards = &model.guards[model.guard_range(body)];
        for guard in guards {
            self.has_views |= !guard.views.is_empty();
            for view in &model.guard_views[guard.views.start as usize..guard.views.end as usize] {
                if let Some(origin) = view.origin {
                    self.view_origins
                        .insert(view.local, self.resolve_view(origin));
                }
            }
        }
        let projections = &model.projections[body.projections.indices()];
        if self.has_views {
            self.view_projections.reserve(projections.len());
        }
        for (index, projection) in projections.iter().enumerate() {
            if self.has_views {
                self.view_projections.push(
                    !matches!(projection.kind, ProjectionKind::Dereference { .. })
                        && self.through_view(model, body, projection.base),
                );
            }
            let origin = match projection.kind {
                ProjectionKind::Dereference { .. } | ProjectionKind::Slice(_) => Origin::Borrowed,
                _ => self.origin(projection.base),
            };
            self.origins.push(origin);
            if matches!(projection.kind, ProjectionKind::Field { owner, .. } if aggregates.is_union(types, owner))
                && matches!(origin, Origin::Local(_))
            {
                self.track(Place::Projection(ProjectionId::new(index)));
            }
        }
        let mut moves_local = false;
        for value in &model.values[body.values.indices()] {
            match value.kind {
                Rvalue::Read(place, ReadKind::Move) => {
                    self.track(place);
                    moves_local |= matches!(self.origin(place), Origin::Local(_));
                }
                Rvalue::Borrow(place, kind) if kind.mutable() && !guards.is_empty() => {
                    if let Some(Root::Local(local)) = self.root(place) {
                        self.mutably_borrowed.insert(local);
                    }
                }
                _ => {}
            }
        }
        self.guard_test_sets.clear();
        for guard in &model.guards[model.guard_range(body)] {
            if !guard.tests.is_empty() && self.guard_test_sets.insert(guard.tests.clone()) {
                for &place in
                    &model.guard_tests[guard.tests.start as usize..guard.tests.end as usize]
                {
                    self.track_guard_place(place, model, body);
                }
            }
            for &place in
                &model.guard_bindings[guard.bindings.start as usize..guard.bindings.end as usize]
            {
                self.track_guard_place(place, model, body);
            }
        }
        if self.roots.is_empty() {
            return Ok(());
        }
        self.slots.resize(projections.len(), None);
        let mut has_union_fields = false;
        for (index, projection) in projections.iter().enumerate() {
            if matches!(
                self.select_projection(index, projection, types, aggregates)?,
                Some(Selection::Union(_, UnionAccess::Field))
            ) && let Origin::Local(local) = self.origins[index]
                && model.locals(body)[local.index()].mutable
            {
                has_union_fields = true;
            }
        }
        if has_union_fields && moves_local {
            for statement in model
                .blocks(body)
                .iter()
                .flat_map(|block| model.statements(block))
            {
                if let super::Instruction::Store(Place::Projection(id), _) = statement.kind
                    && let Some(Selection::Union(path, UnionAccess::Field)) =
                        self.selected_at(id.index())
                    && let Origin::Local(local) = self.origins[id.index()]
                    && model.locals(body)[local.index()].mutable
                    && let ProjectionKind::Field { owner, .. } = projections[id.index()].kind
                    && !types.storage_needs_drop(owner)
                {
                    self.union_members.insert(path);
                }
            }
        }

        self.order_edges(0);
        Ok(())
    }

    fn select_projection(
        &mut self,
        index: usize,
        projection: &Projection,
        types: &Types,
        aggregates: &Aggregates,
    ) -> Result<Option<Selection>, &'static str> {
        if let Some(selection) = self.selected_at(index) {
            return Ok(Some(selection));
        }
        let mut selection = None;
        if !matches!(
            projection.kind,
            ProjectionKind::Dereference { .. } | ProjectionKind::Slice(_)
        ) && let Some(base) = self.selection(projection.base)
        {
            selection = Some(match (base, projection.kind) {
                (Selection::Union(parent, _), _) => Selection::Union(parent, UnionAccess::Subfield),
                (Selection::Indexed(array), _)
                | (Selection::Path(array), ProjectionKind::Index { .. }) => {
                    Selection::Indexed(array)
                }
                (range @ Selection::Elements { indexed: true, .. }, _) => range,
                (Selection::Path(parent), ProjectionKind::Field { owner, .. })
                    if aggregates.is_union(types, owner) =>
                {
                    Selection::Union(parent, UnionAccess::Field)
                }
                (Selection::Path(parent), ProjectionKind::Field { owner, selection }) => {
                    self.nodes[parent as usize].owner.get_or_insert(owner);
                    let field = match selection {
                        AggregateOp::Field(field) | AggregateOp::TupleField(field) => field,
                        AggregateOp::Constructor(_) => unreachable!(),
                    };
                    Selection::Path(self.child(parent, Member::Field(field))?)
                }
                (Selection::Path(parent), ProjectionKind::OwnedDeref { owner }) => {
                    self.nodes[parent as usize].owner.get_or_insert(owner);
                    Selection::Path(self.child(parent, Member::Field(BOX_PAYLOAD))?)
                }
                (
                    _,
                    ProjectionKind::Elements {
                        array: owner,
                        first,
                    },
                ) => {
                    let (array, start) = Self::array_base(base);
                    if matches!(base, Selection::Path(_)) {
                        self.nodes[array as usize].owner.get_or_insert(owner);
                    }
                    let index = start + array_length(first);
                    self.array_edges(array, owner, start, types)?;
                    let child = self.child(array, Member::Boundary(index))?;
                    Selection::Path(child)
                }
                (
                    _,
                    ProjectionKind::Subarray {
                        array: owner,
                        first,
                    },
                ) => {
                    let (array, offset) = Self::array_base(base);
                    if matches!(base, Selection::Path(_)) {
                        self.nodes[array as usize].owner.get_or_insert(owner);
                    }
                    let Shape::Array(_, length) = types.get(projection.ty) else {
                        unreachable!()
                    };
                    let start = offset + array_length(first);
                    let end = start + array_length(length);
                    if start != end {
                        self.array_edges(array, owner, offset, types)?;
                        self.edge(array, &Member::Boundary(start))?;
                        self.edge(array, &Member::Boundary(end))?;
                    }
                    Selection::Elements {
                        array,
                        start,
                        end,
                        indexed: false,
                    }
                }
                (
                    Selection::Elements {
                        array, start, end, ..
                    },
                    ProjectionKind::Index { .. },
                ) => Selection::Elements {
                    array,
                    start,
                    end,
                    indexed: true,
                },
                _ => unreachable!(),
            });
        }
        if let Some(selected) = selection {
            self.selections.push(selected);
            self.slots[index] = NonZeroU32::new(table_index(self.selections.len())?);
        }
        Ok(selection)
    }

    fn order_edges(&mut self, first: usize) {
        self.edges[first..].sort_unstable_by_key(|edge| {
            (
                edge.owner,
                if edge.array {
                    edge.ordinal
                } else {
                    u64::from(edge.position)
                },
            )
        });
        self.members.clear();
        let mut start = first;
        while start < self.edges.len() {
            let owner = self.edges[start].owner;
            let end = start + self.edges[start..].partition_point(|edge| edge.owner == owner);
            self.nodes[owner as usize].edges =
                crate::arena_index::offset(start)..crate::arena_index::offset(end);
            start = end;
        }
    }

    fn track(&mut self, place: Place) {
        if let Some(root) = self.root(place)
            && !self.roots.contains_key(&root)
        {
            if let Root::Temporary(id) = root {
                self.temporaries.push(id);
            }
            let path = self.node(None);
            self.roots.insert(root, path);
        }
    }

    fn track_guard_place(&mut self, place: Place, model: &Model, body: &Body) {
        // Ordinary move demands are already registered. A guard only needs
        // additional paths for storage that can be assigned or mutably
        // borrowed during its run.
        if let Some(Root::Local(id)) = self.root(place) {
            let local = &model.locals(body)[id.index()];
            if local.assigned || self.mutably_borrowed.contains(&id) {
                self.track(place);
            }
        }
    }

    pub(super) fn resolve_view(&self, place: Place) -> Place {
        match place {
            Place::Local(id) => self.view_origins.get(&id).copied().unwrap_or(place),
            _ => place,
        }
    }

    pub(super) fn through_view(&self, model: &Model, body: &Body, place: Place) -> bool {
        match place {
            Place::Local(id) => {
                matches!(model.locals(body)[id.index()].role, LocalRole::GuardView(_))
            }
            Place::Projection(id) => self
                .view_projections
                .get(id.index())
                .copied()
                .unwrap_or(false),
            _ => false,
        }
    }

    pub(super) fn root(&self, place: Place) -> Option<Root> {
        self.origin(place).root()
    }

    pub(super) fn origin(&self, place: Place) -> Origin {
        match self.resolve_view(place) {
            Place::Local(local) => Origin::Local(local),
            Place::Temporary(value) => Origin::Temporary(value),
            Place::Projection(id) => self.origins[id.index()],
            Place::Static(def) => Origin::Static(def),
        }
    }

    fn selection(&self, place: Place) -> Option<Selection> {
        if let Place::Projection(id) = self.resolve_view(place) {
            self.selected_at(id.index())
        } else {
            let root = match self.resolve_view(place) {
                Place::Local(id) => Root::Local(id),
                Place::Temporary(id) => Root::Temporary(id),
                Place::Static(_) | Place::Projection(_) => return None,
            };
            self.roots.get(&root).copied().map(Selection::Path)
        }
    }

    fn selected_at(&self, index: usize) -> Option<Selection> {
        let slot = self.slots.get(index).copied().flatten()?;
        Some(self.selections[(slot.get() - 1) as usize])
    }

    fn array_base(selection: Selection) -> (u32, u64) {
        match selection {
            Selection::Path(array) => (array, 0),
            Selection::Elements { array, start, .. } => (array, start),
            Selection::Indexed(_) | Selection::Union(..) => unreachable!(),
        }
    }

    fn array_edges(
        &mut self,
        array: u32,
        ty: TypeId,
        offset: u64,
        types: &Types,
    ) -> Result<(), &'static str> {
        let Shape::Array(_, length) = types.get(ty) else {
            unreachable!()
        };
        self.edge(array, &Member::Boundary(offset))?;
        self.edge(array, &Member::Boundary(offset + array_length(length)))?;
        Ok(())
    }

    fn edge(&mut self, owner: u32, member: &Member) -> Result<usize, &'static str> {
        // The parent's type determines whether its ordinals are nominal
        // field identities, tuple offsets or array boundaries.
        let ordinal = member.ordinal();
        if let Some(&index) = self.members.get(&(owner, ordinal)) {
            return Ok(index as usize);
        }
        let array = matches!(member, Member::Boundary(_));
        if array {
            if self.array_boundaries == MAX_ARRAY_BOUNDARIES {
                return Err("selected array partitions exceed 1000000 boundaries");
            }
            self.array_boundaries += 1;
        }
        let index = self.edges.len();
        let position = table_index(index)?;
        self.members.insert((owner, ordinal), position);
        self.edges.push(Edge {
            owner,
            ordinal,
            child: None,
            position,
            array,
        });
        Ok(index)
    }

    fn node(&mut self, parent: Option<u32>) -> u32 {
        let path = crate::arena_index::offset(self.nodes.len());
        self.nodes.push(Path {
            parent: parent.and_then(|id| NonZeroU32::new(id + 1)),
            owner: None,
            bits: Bits::default(),
            edges: 0..0,
        });
        path
    }

    fn child(&mut self, parent: u32, member: Member) -> Result<u32, &'static str> {
        let index = self.edge(parent, &member)?;
        if let Some(path) = self.edges[index].child {
            return Ok(path.get() - 1);
        }
        let path = self.node(Some(parent));
        self.edges[index].child = NonZeroU32::new(path + 1);
        if let Member::Boundary(index) = member {
            self.edge(parent, &Member::Boundary(index + 1))?;
        }
        Ok(path)
    }

    pub(super) fn allocate(&mut self, root: Root, count: &mut u32) -> bool {
        let Some(&first) = self.roots.get(&root) else {
            return false;
        };
        self.begin(first, count);
        while let Some((path, next)) = self.stack.pop() {
            let end = self.nodes[path as usize].edges.end;
            if next == end {
                self.nodes[path as usize].bits.end = *count;
                continue;
            }
            let edge = &mut self.edges[next as usize];
            edge.position = *count;
            self.stack.push((path, next + 1));
            if let Some(child) = edge.child {
                self.begin(child.get() - 1, count);
            } else if next + 1 < end {
                // All unobserved elements between these two boundaries
                // have the same state, regardless of the interval length.
                *count += 1;
            }
        }
        true
    }

    fn begin(&mut self, path: u32, count: &mut u32) {
        let node = &mut self.nodes[path as usize];
        node.bits.start = *count;
        *count += 1;
        self.stack.push((path, node.edges.start));
    }

    pub(super) fn finish(&mut self) -> Result<(), &'static str> {
        for selection in self.selections.iter().copied() {
            let access = self.access(selection)?;
            self.projections.push(access);
        }
        let bits = || {
            self.union_members
                .iter()
                .map(|&path| self.nodes[path as usize].bits.start as usize)
        };
        if let Some(last) = bits().max() {
            self.union_move_bits.resize(last / 64 + 1, 0);
            for bit in bits() {
                self.union_move_bits[bit / 64] |= 1 << (bit % 64);
            }
        }
        Ok(())
    }

    pub(super) fn allocate_temporaries(&mut self, count: &mut u32) {
        for index in 0..self.temporaries.len() {
            self.allocate(Root::Temporary(self.temporaries[index]), count);
        }
    }

    pub(super) fn union_move_mask(&self, word: usize) -> u64 {
        self.union_move_bits.get(word).copied().unwrap_or(0)
    }

    pub(super) fn temporary_span(&self, id: ValueId) -> Option<Bits> {
        if self.temporaries.is_empty() {
            return None;
        }
        self.span(Root::Temporary(id))
    }

    fn access(&self, selection: Selection) -> Result<Access, &'static str> {
        let union = match selection {
            Selection::Union(_, union) => union,
            _ => UnionAccess::None,
        };
        let (bits, parent, empty, indexed) = match selection {
            Selection::Path(path) | Selection::Union(path, _) => {
                let node = &self.nodes[path as usize];
                (
                    node.bits,
                    node.parent.and_then(|parent| {
                        NonZeroU32::new(self.nodes[(parent.get() - 1) as usize].bits.start + 1)
                    }),
                    false,
                    false,
                )
            }
            Selection::Elements {
                array,
                start,
                end,
                indexed,
            } => {
                let node = &self.nodes[array as usize];
                let bits = if start == end {
                    Bits::one(node.bits.start)
                } else {
                    let edges = &self.edges[node.edges.start as usize..node.edges.end as usize];
                    let boundary = |x| {
                        edges
                            .binary_search_by_key(&x, |edge| edge.ordinal)
                            .map(|i| edges[i].position)
                            .map_err(|_| "missing array path boundary")
                    };
                    Bits {
                        start: boundary(start)?,
                        end: boundary(end)?,
                    }
                };
                (
                    bits,
                    NonZeroU32::new(node.bits.start + 1),
                    start == end,
                    indexed,
                )
            }
            Selection::Indexed(path) => (self.nodes[path as usize].bits, None, false, true),
        };
        Ok(Access {
            bits,
            parent,
            empty,
            indexed,
            union,
        })
    }

    fn empty_position(&self, selection: Selection) -> u32 {
        let Selection::Elements { array, start, .. } = selection else {
            unreachable!()
        };
        let node = &self.nodes[array as usize];
        let edges = &self.edges[node.edges.start as usize..node.edges.end as usize];
        let index = edges.partition_point(|edge| edge.ordinal < start);
        edges.get(index).map_or(node.bits.end, |edge| edge.position)
    }

    pub(in crate::names::types::ir) fn projected_local(&self, id: ProjectionId) -> Option<LocalId> {
        match self.origins.get(id.index())? {
            Origin::Local(local) => Some(*local),
            _ => None,
        }
    }

    pub(in crate::names::types::ir) fn root_path(&self, root: Root) -> Option<u32> {
        self.roots.get(&root).copied()
    }

    pub(in crate::names::types::ir) fn split_ancestors(
        &self,
        projection: ProjectionId,
        mut split: impl FnMut(u32) -> bool,
    ) {
        let mut next = match self.selected_at(projection.index()) {
            Some(Selection::Path(path)) => self.nodes[path as usize].parent,
            Some(Selection::Elements { array, .. }) => NonZeroU32::new(array + 1),
            _ => None,
        };
        while let Some(path) = next {
            let id = path.get() - 1;
            if !split(id) {
                break;
            }
            next = self.nodes[id as usize].parent;
        }
    }

    pub(in crate::names::types::ir) fn projected_path(&self, id: ProjectionId) -> Option<u32> {
        match self.selected_at(id.index())? {
            Selection::Path(path) => Some(path),
            _ => None,
        }
    }

    pub(in crate::names::types::ir) fn path_bits(&self, path: u32) -> Bits {
        self.nodes[path as usize].bits
    }

    pub(in crate::names::types::ir) fn path_owner(&self, path: u32) -> Option<TypeId> {
        self.nodes[path as usize].owner
    }

    pub(in crate::names::types::ir) fn path_edges(
        &self,
        path: u32,
    ) -> impl DoubleEndedIterator<Item = (u64, u32, Option<u32>)> + '_ {
        let range = self.nodes[path as usize].edges.clone();
        self.edges[range.start as usize..range.end as usize]
            .iter()
            .map(|edge| {
                (
                    edge.ordinal,
                    edge.position,
                    edge.child.map(|child| child.get() - 1),
                )
            })
    }

    pub(super) fn span(&self, root: Root) -> Option<Bits> {
        self.roots
            .get(&root)
            .map(|&id| self.nodes[id as usize].bits)
    }

    pub(in crate::names::types::ir) fn projection(&self, id: ProjectionId) -> Option<&Access> {
        let slot = self.slots.get(id.index()).copied().flatten()?;
        Some(&self.projections[(slot.get() - 1) as usize])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn array_partition_limit_counts_only_new_boundaries() {
        let mut paths = Paths {
            array_boundaries: MAX_ARRAY_BOUNDARIES - 1,
            ..Paths::default()
        };
        let array = paths.node(None);
        let tuple = paths.node(None);
        assert_eq!(paths.edge(array, &Member::Boundary(0)), Ok(0));
        assert_eq!(paths.edge(array, &Member::Boundary(0)), Ok(0));
        assert!(paths.edge(array, &Member::Boundary(1)).is_err());
        assert_eq!(paths.edge(tuple, &Member::Field(0)), Ok(1));

        paths.reset();
        assert_eq!(paths.array_boundaries, 0);
    }
}

use super::{
    AggregateOp, Body, CapturedRegions, Class, ClosureId, DefId, HashMap, HashSet, Lexical, List,
    Missing, NonZeroU32, Predicate, Region, RegionOrigin, Relation, Result, Scope, Shape, Site,
    Syntax, Term, Terms, TypeId, TypedCrate, Types, UNIT, Value, declarations, methods,
};
use crate::names::external::CallTrait;
use crate::names::types::FactResult;
use crate::names::types::patterns::PatternId;
use crate::names::types::regions::OUTLIVES;
use crate::on_demand::OnDemand;
use crate::source::output_index;
use std::collections::hash_map::Entry;

mod async_capture;
mod pattern;

type UpdateSlots = Vec<(u32, u32)>;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(in crate::names::types) enum Access {
    Read,
    Unique,
    Mutable,
    // The closure transfers the exclusive loan held by its environment.
    Transfer,
    Consume,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::names::types) enum Projection {
    Field(AggregateOp),
    Dereference,
    OwnedBox,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(in crate::names::types) enum AdjustmentPath {
    Projection,
    Receiver,
    Reborrow,
}

#[derive(Clone, Copy)]
struct Path {
    root: DefId,
    ty: Term,
    parent: Option<(u32, Projection)>,
    capture: u32,
    dereferenced: bool,
    box_ancestor: bool,
    shared_slot: Option<NonZeroU32>,
    access: Option<(Access, usize)>,
}

#[derive(Clone, Copy)]
struct View {
    path: u32,
    exact: bool,
}

#[derive(Clone, Copy)]
struct CaptureWrite {
    rhs: Site,
    owner: Site,
    storage: Term,
}

#[derive(Default)]
struct FormationTypes {
    mapped: HashMap<Term, Term>,
    unmapped: Vec<Term>,
}

#[derive(Clone, Copy)]
enum ReadType {
    Reference(bool),
    Inferred(Term),
}

enum MoveCheck {
    Pattern(Site, u32, Term),
    Value(Site),
}

#[derive(Clone, Copy)]
enum StorageDirection {
    Mutable,
    Read,
    Write,
}

struct PendingMoves {
    first: MoveCheck,
    rest: Vec<MoveCheck>,
}

#[derive(Default)]
pub(in crate::names::types::body) struct Uses {
    roots: HashMap<DefId, u32>,
    projections: HashMap<(u32, Projection), u32>,
    paths: Vec<Path>,
    dereference_regions: Vec<Region>,
    views: HashMap<Site, View>,
    pattern_paths: Option<Box<PatternPaths>>,
    update_paths: OnDemand<Vec<(Site, UpdateSlots)>>,
    formations: HashMap<(Site, u32), u32>,
    next_use: usize,
    place_reads: HashMap<Site, (View, ReadType, usize)>,
    pending_write: Option<CaptureWrite>,
    pending_moves: Option<Box<PendingMoves>>,
    pub(super) borrows: Option<Box<Borrows>>,
    pub(super) moving: bool,
    elided_place: bool,
    adjusted: HashMap<(Site, AdjustmentPath), (u32, u32)>,
}

#[derive(Default)]
struct PatternPaths {
    nodes: Vec<(PatternId, u32)>,
    subjects: Vec<(Site, u32)>,
}

#[derive(Default)]
pub(super) struct Borrows {
    pub(super) origins: HashMap<Region, u32>,
    pub(super) anchors: HashMap<u32, Region>,
    pub(super) shared_arguments: Vec<(NonZeroU32, Region, Site)>,
    pub(super) storage_writes: Vec<(Region, Site)>,
}

pub(in crate::names::types) struct Environment<T = TypeId> {
    pub(in crate::names::types) owner: Site,
    pub(in crate::names::types) kind: CallTrait,
    pub(in crate::names::types) fields: Vec<Field<T>>,
    paths: Vec<(Projection, T)>,
    adjusted: HashMap<(Site, AdjustmentPath), (u32, u32)>,
    accesses: HashMap<Site, AccessRoute>,
    pattern_slots: Option<Box<HashMap<PatternId, u32>>>,
    update_slots: Option<Box<HashMap<Site, UpdateSlots>>>,
    pub(in crate::names::types) formations: HashMap<(Site, u32), (u32, usize)>,
    pub(in crate::names::types) mentions: HashMap<Site, Vec<(u32, std::ops::Range<u32>)>>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct AccessRoute(u32);

impl AccessRoute {
    // The place itself is not stored, but its captured ancestor lets the
    // ordinary place evaluator reconstruct it for a pattern.
    const PATTERN_SUBJECT: Self = Self(u32::MAX);
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::names::types) enum CaptureAccess {
    Ordinary,
    Unique,
    Transfer,
}

impl Access {
    fn capture_access(self, owned: bool) -> CaptureAccess {
        match self {
            Self::Transfer => CaptureAccess::Transfer,
            Self::Unique if !owned => CaptureAccess::Unique,
            _ => CaptureAccess::Ordinary,
        }
    }
}

pub(in crate::names::types) struct Field<T = TypeId> {
    pub(in crate::names::types) root: DefId,
    pub(in crate::names::types) root_ty: T,
    path: std::ops::Range<u32>,
    pub(in crate::names::types) storage: T,
    pub(in crate::names::types) owned: bool,
    access: CaptureAccess,
    pub(in crate::names::types) dereferenced: bool,
    proof_ty: T,
    proof_region: Option<Region>,
}

impl<T> Field<T> {
    pub(in crate::names::types) fn unique(&self) -> bool {
        self.access == CaptureAccess::Unique
    }
}

pub(super) struct CaptureInputs {
    /// Number of ordinary signature holes before the storage holes.
    pub(super) signature: usize,
    id: ClosureId,
    fields: Vec<(usize, super::settled::CaptureProofTemplate)>,
}

struct PendingEnvironment {
    source: Site,
    id: ClosureId,
    creator: Option<ClosureId>,
    environment: Environment<Term>,
    unmapped: Vec<Term>,
}

#[derive(Default)]
pub(in crate::names::types::body) struct PendingEnvironments {
    // The first call can settle a stored projection or the access mode
    // of a nested closure capturing one of the supplied arguments.
    pub(super) calls: Option<Box<HashMap<ClosureId, usize>>>,
    formed: Vec<PendingEnvironment>,
    late: Vec<(usize, Vec<LateField>)>,
    resumables: Vec<(Site, DefId, Environment<Term>)>,
}

struct LateField {
    slot: usize,
    operand: Site,
}

impl<T> Field<T> {
    fn resolve(self, mut ty: impl FnMut(T) -> Result<TypeId>) -> Result<Field> {
        Ok(Field {
            root: self.root,
            root_ty: ty(self.root_ty)?,
            path: self.path,
            storage: ty(self.storage)?,
            owned: self.owned,
            access: self.access,
            dereferenced: self.dereferenced,
            proof_ty: ty(self.proof_ty)?,
            proof_region: self.proof_region,
        })
    }
}

impl Environment {
    pub(in crate::names::types) fn captured_reference(
        &self,
        types: &Types,
        region: Region,
    ) -> Option<Region> {
        let mut origins = self.fields.iter().filter_map(|field| {
            let Shape::Reference(_, captured, _) = types.get(field.proof_ty) else {
                return None;
            };
            if captured != region {
                return None;
            }
            let ty = if field.owned {
                field.storage
            } else {
                let Shape::Reference(_, _, ty) = types.get(field.storage) else {
                    unreachable!()
                };
                ty
            };
            let Shape::Reference(_, origin, _) = types.get(ty) else {
                unreachable!()
            };
            Some(origin)
        });
        let origin = origins.next()?;
        origins.all(|other| other == origin).then_some(origin)
    }

    pub(in crate::names::types) fn path(&self, field: &Field) -> &[(Projection, TypeId)] {
        &self.paths[field.path.start as usize..field.path.end as usize]
    }

    pub(in crate::names::types) fn access(&self, site: Site) -> Option<u32> {
        let route = *self.accesses.get(&site)?;
        (route != AccessRoute::PATTERN_SUBJECT).then_some(route.0)
    }

    pub(in crate::names::types) fn evaluates_pattern_subject(&self, site: Site) -> bool {
        self.accesses.get(&site) == Some(&AccessRoute::PATTERN_SUBJECT)
    }

    pub(in crate::names::types) fn pattern_slot(&self, pattern: PatternId) -> Option<u32> {
        self.pattern_slots.as_ref()?.get(&pattern).copied()
    }

    pub(in crate::names::types) fn update_slots(&self, site: Site) -> Option<&[(u32, u32)]> {
        self.update_slots.as_ref()?.get(&site).map(Vec::as_slice)
    }

    pub(in crate::names::types) fn adjusted(
        &self,
        site: Site,
        kind: AdjustmentPath,
    ) -> Option<(u32, u32)> {
        self.adjusted.get(&(site, kind)).copied()
    }
}

impl Uses {
    pub(super) fn can_defer_formation(&self, locals: &HashMap<DefId, Term>) -> FactResult<bool> {
        let moves = self
            .pending_moves
            .as_ref()
            .ok_or(Missing("pending closure moves"))?;
        let mut roots = HashSet::default();
        for pending in std::iter::once(&moves.first).chain(&moves.rest) {
            let MoveCheck::Value(site) = pending else {
                return Ok(false);
            };
            let (view, _, _) = self.place_reads[site];
            let path = self.paths[view.path as usize];
            // A late decision must not change which prefix is selected or
            // forward a new permission to the enclosing environment.
            if !view.exact
                || path.parent.is_some()
                || !locals.contains_key(&path.root)
                || path
                    .access
                    .is_some_and(|(access, _)| access != Access::Read)
                || self
                    .borrows
                    .as_ref()
                    .is_some_and(|borrows| borrows.anchors.contains_key(&view.path))
            {
                return Ok(false);
            }
            roots.insert(path.root);
        }
        Ok(!self
            .paths
            .iter()
            .any(|path| path.parent.is_some() && roots.contains(&path.root)))
    }

    fn late_reads(&mut self) -> Option<HashMap<u32, Site>> {
        let moves = self.pending_moves.take()?;
        let mut reads = HashMap::default();
        for pending in std::iter::once(moves.first).chain(moves.rest) {
            let MoveCheck::Value(site) = pending else {
                unreachable!()
            };
            reads.entry(self.place_reads[&site].0.path).or_insert(site);
        }
        Some(reads)
    }

    fn update_slots(&mut self, slots: &[Option<u32>]) -> Option<Box<HashMap<Site, UpdateSlots>>> {
        let paths = self.update_paths.take()?;
        let updates: HashMap<_, _> = (*paths)
            .into_iter()
            .filter_map(|(site, mut fields)| {
                // An ancestor capture covers the update's base as a place.
                // Only bypass that base when every field has its own slot.
                for (_, path) in &mut fields {
                    *path = slots[*path as usize]?;
                }
                Some((site, fields))
            })
            .collect();
        (!updates.is_empty()).then(|| Box::new(updates))
    }

    pub(super) fn consumes_capture(&self) -> bool {
        self.paths
            .iter()
            .any(|path| matches!(path.access, Some((Access::Consume, _))))
    }

    pub(super) fn moved_reference_origin(
        &self,
        path: u32,
        types: &Types,
        terms: &Terms,
    ) -> Option<(Region, bool)> {
        let capture = self.paths[path as usize].capture;
        let mut child = path;
        let mut origin = None;
        while child != capture {
            let (parent, projection) = self.paths[child as usize].parent?;
            if projection == Projection::Dereference {
                let reference = self.paths[parent as usize].ty;
                if let Some(Shape::Reference(mutable, region, _)) =
                    terms.shape(types, terms.find_root(reference))
                {
                    if !mutable {
                        // A reborrow stops at the innermost shared dereference:
                        // copying that shared reference out of an outer borrow
                        // or moved binding preserves its lifetime.
                        return Some((region, false));
                    }
                    origin = Some((region, true));
                }
            }
            child = parent;
        }
        origin
    }

    pub(super) fn transfer_loan(&mut self, path: u32) {
        self.require(self.paths[path as usize].capture, Access::Transfer, None);
    }

    pub(super) fn transfer_scoped_loan(&mut self, path: u32) {
        let capture = self.paths[path as usize].capture;
        if self.paths[capture as usize]
            .access
            .is_some_and(|(access, _)| matches!(access, Access::Unique | Access::Mutable))
        {
            // A call that lends an exclusive capture to a scope can consume
            // the loan held by the environment.
            self.transfer_loan(path);
        }
    }

    pub(super) fn shared_capture(&self, path: u32) -> bool {
        let capture = self.paths[path as usize].capture;
        self.paths[capture as usize]
            .access
            .is_some_and(|(access, _)| access == Access::Read)
    }

    pub(super) fn has_reborrow(&self) -> bool {
        !self.moving
            && self
                .adjusted
                .keys()
                .any(|&(_, kind)| kind == AdjustmentPath::Reborrow)
    }

    pub(super) fn reborrow_path(&self, source: Site) -> Option<u32> {
        if self.moving {
            return None;
        }
        self.adjusted
            .get(&(source, AdjustmentPath::Reborrow))
            .map(|&(path, _)| path)
    }

    pub(super) fn has_inferred_places(&self, terms: &Terms) -> bool {
        self.paths
            .iter()
            .any(|path| terms.find_root(path.ty).concrete().is_none())
    }

    fn root(&mut self, root: DefId, ty: Term) -> FactResult<u32> {
        let vacant = match self.roots.entry(root) {
            Entry::Occupied(entry) => return Ok(*entry.get()),
            Entry::Vacant(entry) => entry,
        };
        let index = output_index(self.paths.len())?;
        self.paths.push(Path {
            root,
            ty,
            parent: None,
            capture: index,
            dereferenced: false,
            box_ancestor: false,
            shared_slot: None,
            access: None,
        });
        vacant.insert(index);
        Ok(index)
    }

    fn project(
        &mut self,
        parent: u32,
        projection: Projection,
        ty: Term,
        shared: Option<Region>,
    ) -> FactResult<u32> {
        let vacant = match self.projections.entry((parent, projection)) {
            Entry::Occupied(entry) => return Ok(*entry.get()),
            Entry::Vacant(entry) => entry,
        };
        let index = output_index(self.paths.len())?;
        let base = self.paths[parent as usize];
        let deref = projection == Projection::Dereference;
        let capture = if self.moving && deref && !base.dereferenced {
            parent
        } else if shared.is_some() && !self.moving {
            index
        } else if base.capture != parent || base.shared_slot.is_some() {
            base.capture
        } else {
            index
        };
        let shared_slot = if let Some(region) = shared {
            self.dereference_regions.push(region);
            NonZeroU32::new(output_index(self.dereference_regions.len())?)
        } else {
            None
        };
        self.paths.push(Path {
            root: base.root,
            ty,
            parent: Some((parent, projection)),
            capture,
            dereferenced: deref || base.dereferenced,
            box_ancestor: projection == Projection::OwnedBox || base.box_ancestor,
            shared_slot,
            access: None,
        });
        vacant.insert(index);
        Ok(index)
    }

    fn require(&mut self, mut path: u32, access: Access, order: Option<usize>) {
        if access == Access::Consume && self.paths[path as usize].box_ancestor {
            // Moving a payload field captures the allocation's owner.
            // Borrowed uses can still capture only the projected field.
            let mut cursor = path;
            while let Some((owner, projection)) = self.paths[cursor as usize].parent {
                if projection == Projection::OwnedBox {
                    path = self.paths[owner as usize].capture;
                }
                cursor = owner;
            }
        }
        let path = &mut self.paths[path as usize];
        let (previous, first) = match (path.access, order) {
            (Some((previous, first)), Some(order)) => (previous, first.min(order)),
            (Some(previous), None) => previous,
            (None, Some(order)) => (access, order),
            (None, None) => {
                let first = self.next_use;
                self.next_use += 1;
                (access, first)
            }
        };
        path.access = Some((previous.max(access), first));
    }

    fn queue_move(&mut self, pending: MoveCheck) {
        if let Some(moves) = &mut self.pending_moves {
            moves.rest.push(pending);
        } else {
            self.pending_moves = Some(Box::new(PendingMoves {
                first: pending,
                rest: Vec::new(),
            }));
        }
    }

    fn record_place_read(&mut self, site: Site, view: View, read: ReadType) {
        self.place_reads.insert(site, (view, read, self.next_use));
        self.next_use += 1;
    }

    fn select(&self, whole_bindings: bool) -> FactResult<Vec<(u32, Access)>> {
        // The parent is allocated first. Propagate the strongest request
        // upwards, then let the first requested prefix cover its children.
        let mut strongest: Vec<_> = self.paths.iter().map(|path| path.access).collect();
        for (index, path) in self.paths.iter().enumerate().rev() {
            if let Some((parent, projection)) = path.parent
                && let Some((mut mode, first)) = strongest[index]
            {
                if projection == Projection::Dereference && mode == Access::Mutable {
                    mode = Access::Unique;
                }
                let target = &mut strongest[parent as usize];
                let (previous, earliest) = target.unwrap_or((mode, first));
                *target = Some((previous.max(mode), earliest.min(first)));
            }
        }
        let mut covered = vec![false; self.paths.len()];
        let mut selected = vec![None; self.next_use];
        for (index, path) in self.paths.iter().enumerate() {
            if path
                .parent
                .is_some_and(|(parent, _)| covered[parent as usize])
            {
                covered[index] = true;
            } else if let Some((mode, first)) = strongest[index]
                && (if whole_bindings {
                    path.parent.is_none()
                } else {
                    path.access.is_some()
                })
            {
                covered[index] = true;
                selected[first] = Some((output_index(index)?, mode));
            }
        }
        Ok(selected.into_iter().flatten().collect())
    }

    /// The shared dereference nearest to `path` among the projections below
    /// its selected capture.
    fn shared_dereference_below(&self, slots: &[Option<u32>], mut path: u32) -> Option<Region> {
        while slots[path as usize].is_none() {
            let place = &self.paths[path as usize];
            let (parent, projection) = place.parent?;
            if projection == Projection::Dereference
                && let Some(slot) = place.shared_slot
            {
                return Some(self.dereference_regions[slot.get() as usize - 1]);
            }
            path = parent;
        }
        None
    }

    fn append_path(
        &self,
        index: u32,
        paths: &mut Vec<(Projection, Term)>,
        mut resolve: impl FnMut(Term) -> Result<Term>,
    ) -> Result<(Term, std::ops::Range<u32>)> {
        let start = paths.len();
        let mut cursor = self.paths[index as usize];
        while let Some((parent, projection)) = cursor.parent {
            paths.push((projection, resolve(cursor.ty)?));
            cursor = self.paths[parent as usize];
        }
        paths[start..].reverse();
        Ok((
            resolve(cursor.ty)?,
            u32::try_from(start)?..u32::try_from(paths.len())?,
        ))
    }
}

impl Body<'_, '_> {
    pub(in crate::names::types::body) fn lexical_capture(
        &mut self,
        source: Site,
        def: DefId,
    ) -> FactResult<Option<Term>> {
        let ty = if let Some(path) = self.scratch.capture_uses.as_ref().and_then(|uses| {
            uses.roots
                .get(&def)
                .map(|&index| uses.paths[index as usize])
        }) {
            path.ty
        } else {
            let Some(scope) = self.closure_lexical.as_ref() else {
                return Ok(None);
            };
            let Some(ty) = scope.import_local(
                def,
                &mut self.checker.typed.types,
                &mut self.scratch.terms,
                &mut self.scratch.substitutions,
            ) else {
                return Ok(None);
            };
            ty
        };
        let uses = self.capture_uses();
        let path = uses.root(def, ty)?;
        uses.views.insert(source, View { path, exact: true });
        Ok(Some(ty))
    }

    pub(super) fn require_enclosing_argument(
        &mut self,
        site: Site,
        input: NonZeroU32,
        region: Region,
    ) {
        self.capture_uses()
            .borrows
            .get_or_insert_with(Box::default)
            .shared_arguments
            .push((input, region, site));
    }

    fn capture_uses(&mut self) -> &mut Uses {
        self.scratch.capture_uses.get_or_insert_with(|| {
            let moving = self.suspension.block_capture().map_or_else(
                || {
                    self.closure_lexical.as_ref().is_some_and(|scope| {
                        matches!(
                            self.checker.syntax(scope.source),
                            Syntax::Closure { moving: true, .. }
                        )
                    })
                },
                |(_, moving)| moving,
            );
            Box::new(Uses {
                moving,
                ..Uses::default()
            })
        })
    }

    pub(in crate::names::types::body) fn capture_resumable_place(
        &mut self,
        site: Site,
        def: DefId,
        ty: Term,
    ) -> Result<()> {
        if let Some(moving) = self.resumable_capture(def) {
            self.check_resumable_capture(site, moving)?;
            let uses = self.capture_uses();
            let path = uses.root(def, ty)?;
            uses.views.insert(site, View { path, exact: true });
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn project_capture(
        &mut self,
        source: Site,
        base: Site,
        base_ty: Term,
        field: Option<AggregateOp>,
        ty: Term,
    ) -> FactResult<()> {
        if self.scratch.capture_uses.is_none() {
            return Ok(());
        }
        let count = self
            .checker
            .typed
            .autoderefs
            .get(&source)
            .copied()
            .unwrap_or(0);
        let Some((mut view, owner)) = self.capture_dereferences(
            source,
            base,
            base_ty,
            count,
            Some(AdjustmentPath::Projection),
        )?
        else {
            return Ok(());
        };
        if let Some(field) = field.filter(|_| view.exact && !self.capture_field_boundary(owner)) {
            view.path =
                self.capture_uses()
                    .project(view.path, Projection::Field(field), ty, None)?;
        } else {
            view.exact = false;
        }
        self.capture_uses().views.insert(source, view);
        Ok(())
    }

    fn capture_field_boundary(&mut self, owner: Term) -> bool {
        let Some(Shape::Aggregate(_, nominal, ..)) = self.shape(owner).1 else {
            return false;
        };
        let nominal = &self.checker.typed.aggregates.nominals[nominal as usize];
        nominal.is_union || nominal.repr.packed != 0
    }

    pub(in crate::names::types::body) fn capture_record_update(
        &mut self,
        source: Site,
        base: Site,
        owner: Term,
        fields: std::ops::Range<u32>,
        supplied: &[Option<Site>],
    ) -> Result<()> {
        if self.scratch.capture_uses.is_none() {
            return Ok(());
        }
        let Some(view) = self.capture_view(self.transparent(base)) else {
            return Ok(());
        };
        if supplied.iter().all(Option::is_some) {
            if view.exact {
                self.mention_elided_capture_place(base, view.path)?;
                return Ok(());
            }
            // Indexing and other computed places must still be evaluated.
            return self.require_capture(base, view, owner, Access::Read);
        }
        let split = view.exact && !self.capture_field_boundary(owner);
        let mut routes = Vec::new();
        for (field, supplied) in fields.zip(supplied) {
            if supplied.is_some() {
                continue;
            }
            let ty = if self.checker.flow.regions {
                self.nominal_field(base, owner, field)?
            } else {
                self.checker.typed.aggregates.fields[field as usize]
                    .ty
                    .into()
            };
            let mut selected = view;
            if split {
                let projection = Projection::Field(AggregateOp::Field(field));
                selected.path = self
                    .capture_uses()
                    .project(view.path, projection, ty, None)?;
                routes.push((field, selected.path));
            }
            // Inherited fields are value reads with no argument coercion.
            self.require_value_capture(base, selected, ty, true)?;
        }
        if !routes.is_empty() {
            self.capture_uses()
                .update_paths
                .ensure()
                .push((source, routes));
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn explicit_capture_dereference(
        &mut self,
        source: Site,
        base: Site,
        reference: Term,
    ) -> Result<()> {
        if !self.has_capture_place(base) {
            return Ok(());
        }
        if matches!(self.shape(reference).1, Some(Shape::Pointer(..))) {
            if self.wildcard_upvar.is_some() {
                return Ok(());
            }
            return self.capture_place_access(base, reference, Access::Read);
        }
        if !matches!(self.shape(reference).1, Some(Shape::Reference(..))) {
            return Err(self
                .checker
                .error(source, "captured dereference requires a safe reference"));
        }
        let Some((view, _)) = self.capture_dereferences(source, base, reference, 1, None)? else {
            unreachable!()
        };
        self.capture_uses().views.insert(source, view);
        Ok(())
    }

    fn capture_dereferences(
        &mut self,
        source: Site,
        base: Site,
        mut ty: Term,
        count: u32,
        kind: Option<AdjustmentPath>,
    ) -> FactResult<Option<(View, Term)>> {
        let Some(mut view) = self.capture_view(self.transparent(base)) else {
            return Ok(None);
        };
        for _ in 0..count {
            let Some(Shape::Reference(mutable, region, child)) = self.shape(ty).1 else {
                unreachable!()
            };
            if view.exact {
                view.path = self.capture_uses().project(
                    view.path,
                    Projection::Dereference,
                    child,
                    (!mutable).then_some(region),
                )?;
            }
            ty = child;
        }
        if view.exact
            && count != 0
            && let Some(kind) = kind
        {
            self.capture_uses()
                .adjusted
                .insert((source, kind), (view.path, count));
        }
        Ok(Some((view, ty)))
    }

    pub(in crate::names::types::body) fn capture_receiver_access(
        &mut self,
        source: Site,
        base: Site,
        ty: Term,
        dereferences: u32,
        access: Access,
    ) -> Result<()> {
        if self.scratch.capture_uses.is_some()
            && let Some((view, ty)) = self.capture_dereferences(
                source,
                base,
                ty,
                dereferences,
                Some(AdjustmentPath::Receiver),
            )?
        {
            // A by-value receiver can still have open type arguments.
            // Its method's other arguments or result may decide Copy.
            if access == Access::Consume && dereferences == 0 {
                return self.require_value_capture(self.transparent(base), view, ty, false);
            }
            self.require_capture(base, view, ty, access)?;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn can_capture_box_field(&self, base: Site) -> bool {
        self.scratch
            .capture_uses
            .as_ref()
            .is_some_and(|uses| !uses.moving)
            && self
                .capture_view(self.transparent(base))
                .is_some_and(|view| view.exact)
    }

    pub(in crate::names::types::body) fn capture_box_field(
        &mut self,
        (source, base): (Site, Site),
        base_ty: Term,
        (references, single): (u32, bool),
        (owner, field, ty): (Term, AggregateOp, Term),
        access: Access,
    ) -> Result<()> {
        if !single || self.capture_field_boundary(owner) {
            // Keep the original capture boundary for additional deref
            // steps or a field that cannot be borrowed independently.
            self.capture_receiver_access(source, base, base_ty, references, access)?;
            self.capture_owned_deref_place(source, base, base_ty, references)?;
            return Ok(());
        }
        let (mut view, _) = self
            .capture_dereferences(
                source,
                base,
                base_ty,
                references,
                Some(AdjustmentPath::Receiver),
            )?
            .ok_or(Missing("captured place projection"))?;
        view.path = self
            .capture_uses()
            .project(view.path, Projection::OwnedBox, owner, None)?;
        view.path = self
            .capture_uses()
            .project(view.path, Projection::Field(field), ty, None)?;
        self.capture_uses().views.insert(source, view);
        Ok(())
    }

    pub(in crate::names::types::body) fn capture_owned_deref_place(
        &mut self,
        source: Site,
        base: Site,
        ty: Term,
        references: u32,
    ) -> FactResult<()> {
        if let Some((view, _)) =
            self.capture_dereferences(source, base, ty, references, Some(AdjustmentPath::Receiver))?
        {
            // Access to this place uses the allocation owned by the capture.
            // The body still performs the Box projection on each use.
            self.capture_uses().views.insert(
                source,
                View {
                    exact: false,
                    ..view
                },
            );
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn capture_owned_deref_receiver(
        &mut self,
        source: Site,
        base: Site,
        owner: Term,
        references: u32,
        payload: Term,
        access: Access,
    ) -> Result<()> {
        if let Some((view, _)) = self.capture_dereferences(
            source,
            base,
            owner,
            references,
            Some(AdjustmentPath::Receiver),
        )? {
            self.require_capture(source, view, payload, access)?;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn capture_access(
        &mut self,
        site: Site,
        ty: Term,
        access: Access,
    ) -> Result<()> {
        let source = self.transparent(site);
        if source != site && access == Access::Consume {
            // Transparent value expressions already check the inner value.
            // Explicit consumers use capture_place_access instead.
            return Ok(());
        }
        let Some(view) = self.capture_view(source) else {
            return Ok(());
        };
        if access != Access::Consume {
            return self.require_capture(source, view, ty, access);
        }
        if let Some(Shape::Reference(mutable, ..)) = self.shape(ty).1 {
            // Coercion can reborrow this place instead of reading its value.
            self.capture_uses()
                .record_place_read(source, view, ReadType::Reference(mutable));
            return Ok(());
        }
        self.require_value_capture(source, view, ty, false)
    }

    pub(in crate::names::types::body) fn capture_reborrow(
        &mut self,
        source: Site,
        (reference, dereferences): (Term, u32),
        mutable: bool,
    ) -> FactResult<Option<u32>> {
        if self.scratch.capture_uses.is_none() {
            return Ok(None);
        }
        let Some((view, _)) = self.capture_dereferences(
            source,
            source,
            reference,
            dereferences + 1,
            Some(AdjustmentPath::Reborrow),
        )?
        else {
            return Ok(None);
        };
        let uses = self.capture_uses();
        let order = uses.place_reads.remove(&source).map(|(_, _, order)| order);
        let path = uses.paths[view.path as usize].capture;
        let access = if mutable {
            Access::Mutable
        } else {
            Access::Read
        };
        uses.require(path, access, order);
        Ok(Some(view.path))
    }

    pub(in crate::names::types::body) fn capture_deref_coercion(
        &mut self,
        source: Site,
        original: (Term, u32),
        region: Region,
        mutable: bool,
    ) -> FactResult<()> {
        // The first selected call borrows the captured place. Subsequent
        // dereferences are backed by that loan, not by another capture.
        if let Some(path) = self.capture_reborrow(source, original, mutable)? {
            self.record_capture_path_borrow(path, region);
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn moved_capture_result(
        &self,
        source: Site,
        target: Region,
    ) -> Option<bool> {
        let lexical = self.closure_lexical.as_ref()?;
        let uses = self.scratch.capture_uses.as_ref()?;
        let (view, read, _) = uses.place_reads.get(&source)?;
        let mutable = match *read {
            ReadType::Reference(mutable) => mutable,
            ReadType::Inferred(term) => {
                let terms = &self.scratch.terms;
                matches!(
                    terms.shape(&self.checker.typed.types, terms.find_root(term)),
                    Some(Shape::Reference(true, ..))
                )
            }
        };
        if !mutable || uses.paths[view.path as usize].dereferenced {
            return None;
        }
        if uses.moving
            && matches!(target, Region::Pending(slot) if lexical.result_slots.contains(&slot))
        {
            return Some(view.exact);
        }
        // A direct value result can consume a captured reference even when
        // other captures in the same closure are by reference.
        (view.exact
            && self.checker.graph.has_source_sysroot()
            && self.reborrow_source(self.regions.root) == source)
            .then_some(true)
    }

    pub(in crate::names::types::body) fn capture_place_access(
        &mut self,
        site: Site,
        ty: Term,
        access: Access,
    ) -> Result<()> {
        let source = self.transparent(site);
        let Some(view) = self.capture_view(source) else {
            return Ok(());
        };
        self.require_capture(source, view, ty, access)
    }

    fn require_capture(
        &mut self,
        source: Site,
        view: View,
        ty: Term,
        mut access: Access,
    ) -> Result<()> {
        let uses = self
            .scratch
            .capture_uses
            .as_ref()
            .ok_or(Missing("closure capture uses"))?;
        let path = uses.paths[view.path as usize];
        if access == Access::Consume && (path.dereferenced || { self.capture_is_copy(source, ty)? })
        {
            access = Access::Read;
        }
        if access == Access::Mutable && !path.dereferenced {
            self.check_capture_mutability(source, path.root)?;
        }
        self.capture_uses().require(path.capture, access, None);
        Ok(())
    }

    fn check_capture_mutability(&self, site: Site, root: DefId) -> Result<()> {
        if self.closure_lexical.as_ref().is_some_and(|lexical| {
            matches!(
                self.checker.syntax(lexical.source),
                Syntax::Closure { moving: true, .. }
            )
        }) && !self.checker.graph.def(root).site.is_some_and(|site| {
            matches!(
                self.checker.syntax(site),
                Syntax::Binding {
                    mutable: true,
                    by_ref: false,
                    ..
                }
            )
        }) {
            return Err(self
                .checker
                .error(site, "cannot assign through an immutable captured binding"));
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn shared_capture_region(
        &self,
        source: Site,
    ) -> Option<Region> {
        let uses = self.scratch.capture_uses.as_ref()?;
        let mut cursor = self.capture_view(self.transparent(source))?.path;
        while let Some((parent, projection)) = uses.paths[cursor as usize].parent {
            if projection == Projection::Dereference {
                let slot = uses.paths[cursor as usize].shared_slot?;
                return Some(uses.dereference_regions[slot.get() as usize - 1]);
            }
            cursor = parent;
        }
        None
    }

    pub(in crate::names::types::body) fn record_capture_borrow(
        &mut self,
        operand: Site,
        region: Region,
    ) {
        if let Some(path) = self.capture_borrow_origin(operand) {
            self.record_capture_path_borrow(path, region);
        }
    }

    fn capture_borrow_origin(&self, mut operand: Site) -> Option<u32> {
        let uses = self.scratch.capture_uses.as_ref()?;
        let mut computed = false;
        let path = loop {
            operand = self.transparent(operand);
            if let Some(view) = uses.views.get(&operand) {
                if !computed {
                    return Some(view.path);
                }
                break view.path;
            }
            // Computed places (including fields reached through an index)
            // cannot be stored captures. Their loans are still backed by
            // the receiver selected for evaluating the place.
            let (base, adjustment) = match self.checker.syntax(operand) {
                Syntax::Field(base, _) => (base, AdjustmentPath::Projection),
                Syntax::Index(base, _) => (base, AdjustmentPath::Receiver),
                _ => return None,
            };
            if let Some(&(path, _)) = uses.adjusted.get(&(operand, adjustment)) {
                break path;
            }
            // A field reached through Deref is computed by a trait
            // call. Its input loan belongs to the captured receiver,
            // which can itself be behind a reference.
            if adjustment == AdjustmentPath::Projection
                && let Some(&(path, _)) = uses.adjusted.get(&(operand, AdjustmentPath::Receiver))
            {
                break path;
            }
            computed = true;
            operand = operand.child(base);
        };
        // A route may have been probed but not requested. Forming an
        // origin requires the selected receiver or one of its ancestors.
        let mut cursor = path;
        loop {
            let base = uses.paths[cursor as usize];
            if base.access.is_some() {
                return Some(path);
            }
            cursor = base.parent?.0;
        }
    }

    pub(in crate::names::types::body) fn record_capture_receiver_borrow(
        &mut self,
        source: Site,
        region: Region,
        mutable: bool,
    ) -> FactResult<()> {
        let Some(uses) = &self.scratch.capture_uses else {
            return Ok(());
        };
        if let Some(&(path, _)) = uses.adjusted.get(&(source, AdjustmentPath::Receiver)) {
            let place = uses.paths[path as usize];
            if mutable
                && uses.moving
                && place.dereferenced
                && self.checker.graph.has_source_sysroot()
            {
                // A mutable receiver reached through a moved reference
                // can write into storage owned by the forming body.
                let targets = self.signature_regions(place.ty, |region| {
                    matches!(region, Region::Bound { depth: 0, .. })
                });
                if !targets.is_empty() {
                    let uses = self
                        .scratch
                        .capture_uses
                        .as_mut()
                        .ok_or(Missing("capture uses"))?;
                    uses.borrows
                        .get_or_insert_with(Box::default)
                        .storage_writes
                        .extend(targets.into_iter().map(|target| (target, source)));
                }
            }
            self.record_capture_path_borrow(path, region);
        } else if let Syntax::MethodCall(receiver, ..) | Syntax::GenericMethodCall(receiver, ..) =
            self.checker.syntax(source)
        {
            self.record_capture_borrow(source.child(receiver), region);
        }
        Ok(())
    }

    fn record_capture_path_borrow(&mut self, path: u32, region: Region) {
        if let Some(uses) = &mut self.scratch.capture_uses
            && (!uses.moving || uses.paths[path as usize].dereferenced)
        {
            uses.borrows
                .get_or_insert_with(Box::default)
                .origins
                .insert(region, path);
        }
    }

    pub(in crate::names::types::body) fn has_capture_place(&self, site: Site) -> bool {
        self.capture_view(self.transparent(site)).is_some()
    }

    pub(in crate::names::types::body) fn inferred_captured_receiver(
        &mut self,
        site: Site,
        receiver: methods::SelectedReceiver,
    ) -> Option<(Term, Site)> {
        if receiver.borrow.is_none() || receiver.dereferences != 0 || !self.checker.for_lowir {
            return None;
        }
        // A captured container's element type belongs to the creator
        // whether the closure borrows the container or takes ownership.
        // A first insertion can fill a missing lifetime in that type.
        let uses = self.scratch.capture_uses.as_ref()?;
        let (Syntax::MethodCall(base, ..) | Syntax::GenericMethodCall(base, ..)) =
            self.checker.syntax(site)
        else {
            return None;
        };
        let view = self
            .capture_view(self.transparent(site.child(base)))
            .filter(|view| view.exact)?;
        let root = uses.paths[view.path as usize].root;
        let (base, shape) = self.shape(receiver.base);
        if base.concrete().is_some()
            || !matches!(
                (receiver.borrow, shape),
                (Some(true), Some(Shape::Aggregate(..))) | (Some(false), Some(Shape::Slice(_)))
            )
        {
            return None;
        }
        Some((base, self.capture_storage_owner(root)?))
    }

    pub(in crate::names::types::body) fn infer_captured_receiver_operand(
        &mut self,
        site: Site,
        (receiver, owner): (Term, Site),
        actual: Term,
        expected: Term,
    ) -> Result<()> {
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let receiver = terms.find_root(receiver);
        let (actual, expected) = (terms.find_root(actual), terms.find_root(expected));
        let (actual, expected) = match terms.shape(types, receiver) {
            Some(Shape::Aggregate(_, _, _, arguments))
                if terms.item_arguments(types, receiver, arguments).iter().any(|&argument| {
                    matches!(argument, declarations::generics::Argument::Type(ty) if terms.find_root(ty) == expected)
                }) => (actual, expected),
            Some(Shape::Slice(element)) => {
                // A shared slice method such as contains(&T) can infer the
                // captured container's element before its first insertion.
                // Keep the argument borrow local and name only T's regions
                // in the creator of the captured storage.
                let (Some(Shape::Reference(false, _, value)), Some(Shape::Reference(false, _, slot))) =
                    (terms.shape(types, actual), terms.shape(types, expected))
                else {return Ok(())};
                let slot=terms.find_root(slot);
                if slot != terms.find_root(element) {
                    return Ok(());
                }
                (value, slot)
            }
            _ => return Ok(()),
        };
        if terms.variable_class(expected) != Some(Class::Any) {
            return Ok(());
        }
        self.infer_storage_write(owner, site, actual, expected, None)
    }

    pub(in crate::names::types::body) fn infer_storage_write(
        &mut self,
        owner: Site,
        site: Site,
        actual: Term,
        expected: Term,
        projected: Option<&[Region]>,
    ) -> Result<()> {
        let next = self.regions.next;
        // An inserted static reference can be shortened by a later use.
        // Give the shared view a name before ordinary argument coercion.
        let top_static = matches!(
            self.shape(actual).1,
            Some(Shape::Reference(false, Region::Static, _))
        );
        let mut regions = self.signature_regions(actual, |region| {
            matches!(region, Region::Bound { depth: 0, .. })
                || top_static && region == Region::Static
                || matches!(region, Region::Pending(id) if id < next)
        });
        if let Some(stored) = projected {
            regions.retain(|region| stored.contains(region));
        }
        // Bound inputs already have names in the standalone environment.
        // A temporary borrow or a callee result can instead carry a local
        // inference variable. Give it a name in the storage owner's frame.
        if !self.checker.graph.has_source_sysroot()
            && !regions.iter().any(|reg| matches!(reg, Region::Pending(_)))
        {
            return Ok(());
        }
        self.infer_captured_storage_type(
            owner,
            site,
            actual,
            expected,
            regions,
            StorageDirection::Write,
        )
    }

    pub(in crate::names::types::body) fn captured_assignment_value(
        &mut self,
        left: Site,
        right: Site,
        expected: Term,
        reachable: bool,
    ) -> Result<Option<Value>> {
        if !self.checker.for_lowir || self.scratch.capture_uses.is_none() {
            return Ok(None);
        }
        let Some(view) = self.capture_view(self.transparent(left)) else {
            return Ok(None);
        };
        let (target, shape) = self.shape(expected);
        let uses = self
            .scratch
            .capture_uses
            .as_ref()
            .ok_or(Missing("closure capture uses"))?;
        if uses.moving
            || !matches!(
                shape,
                Some(
                    Shape::Reference(..)
                        | Shape::Tuple(..)
                        | Shape::Array(..)
                        | Shape::Aggregate(..)
                )
            )
        {
            return Ok(None);
        }
        let storage = self.signature_regions(target, |region| {
            matches!(region, Region::Bound { depth: 0, .. })
        });
        if !storage.is_empty() {
            let value = self.expect(right, target, right, reachable)?;
            for region in storage {
                self.require_capture_storage(region, right);
            }
            return Ok(Some(value));
        }
        if target.concrete().is_some() {
            return Ok(None);
        }
        let uses = self
            .scratch
            .capture_uses
            .as_ref()
            .ok_or(Missing("closure capture uses"))?;
        let root = uses.paths[view.path as usize].root;
        let Some(owner) = self.capture_storage_owner(root) else {
            return Ok(None);
        };
        // The RHS may supply the first reference stored in this nominal.
        // Infer it before equating the shared storage term with its type.
        let write = CaptureWrite {
            rhs: self.transparent(right),
            owner,
            storage: target,
        };
        let previous = self.capture_uses().pending_write.replace(write);
        let value = self.expression(right, None, reachable);
        let pending = std::mem::replace(&mut self.capture_uses().pending_write, previous);
        let value = value?;
        if let Some(write) = pending {
            self.infer_capture_write(write, value.term)?;
        }
        self.coerce(value.term, expected, right, right)?;
        Ok(Some(value))
    }

    fn infer_capture_write(&mut self, write: CaptureWrite, value: Term) -> Result<()> {
        let next = self.regions.next;
        let regions = self.signature_regions(
            value,
            |region| matches!(region, Region::Pending(id) if id < next),
        );
        self.infer_captured_storage_type(
            write.owner,
            write.rhs,
            value,
            write.storage,
            regions,
            StorageDirection::Write,
        )
    }

    // A match writing back a captured enum can also read it. Use the
    // first fully determined arm of that enum to infer its element type
    // before a later arm calls a method on the element. Name any stored
    // loans in the owner's scope, just as for a direct assignment.
    pub(in crate::names::types::body) fn infer_match_write(
        &mut self,
        site: Site,
        value: Term,
    ) -> Result<()> {
        if let Some(write) = self
            .scratch
            .capture_uses
            .as_ref()
            .and_then(|uses| uses.pending_write)
            && write.rhs == site
            && let Some(Shape::Aggregate(def, ..)) = self.shape(value).1
            && matches!(self.shape(write.storage).1, Some(Shape::Aggregate(target, ..)) if target == def)
            && let Some(ty) = self
                .scratch
                .terms
                .finish_known(&mut self.checker.typed.types, value)
                .map_err(|failure| self.checker.error(site, failure.message()))?
        {
            if self.checker.typed.types.has_regions(ty) {
                self.infer_capture_write(write, value)?;
            } else {
                self.relate(ty.into(), write.storage, Relation::Equal, site)?;
            }
            self.capture_uses().pending_write = None;
        }
        Ok(())
    }

    fn capture_storage_owner(&self, root: DefId) -> Option<Site> {
        let mut lexical = self.closure_lexical.as_ref()?;
        while !lexical.locals.contains_key(&root) {
            lexical = lexical.enclosing?;
        }
        Some(lexical.body)
    }

    // The referent of a shared borrow can still be missing an element
    // type. If the argument supplies it, name its regions in the captured
    // place's owner, leaving the borrow itself in the consumer.
    pub(in crate::names::types::body) fn infer_borrowed_capture_storage(
        &mut self,
        site: Site,
        storage: Term,
        expected: Term,
        mutable: bool,
    ) -> Result<()> {
        use declarations::generics::Argument;
        let Some(view) = self
            .capture_view(self.transparent(site))
            .filter(|view| view.exact)
        else {
            return Ok(());
        };
        let terms = &self.scratch.terms;
        let types = &self.checker.typed.types;
        let storage = terms.find_root(storage);
        let expected = terms.find_root(expected);
        if storage.concrete().is_some() {
            return Ok(());
        }
        let (
            Some(Shape::Aggregate(def, _, _, elements)),
            Some(Shape::Aggregate(target, _, _, arguments)),
        ) = (terms.shape(types, storage), terms.shape(types, expected))
        else {
            return Ok(());
        };
        let Some(uses) = self.scratch.capture_uses.as_ref() else {
            return Ok(());
        };
        if def != target
            || uses.moving
            || terms.find_root(uses.paths[view.path as usize].ty) != storage
        {
            return Ok(());
        }
        let Some(owner) = self.capture_storage_owner(uses.paths[view.path as usize].root) else {
            return Ok(());
        };
        let mut inferred = Vec::new();
        for (&element, &arg) in terms
            .deferred_arguments(elements)
            .iter()
            .zip(terms.item_arguments(types, expected, arguments))
        {
            let (Argument::Type(slot), Argument::Type(ty)) = (element, arg) else {
                continue;
            };
            if terms.variable_class(terms.find_root(slot)) == Some(Class::Any)
                && terms
                    .find_root(ty)
                    .concrete()
                    .is_some_and(|ty| types.has_regions(ty))
            {
                inferred.push((slot, ty));
            }
        }
        let next = self.regions.next;
        for (slot, ty) in inferred {
            let regions = self.signature_regions(ty, |region| {
                matches!(region, Region::Bound { depth: 0, .. })
                    || matches!(region, Region::Pending(id) if id < next)
            });
            self.infer_captured_storage_type(
                owner,
                site,
                ty,
                slot,
                regions,
                if mutable {
                    StorageDirection::Mutable
                } else {
                    StorageDirection::Read
                },
            )?;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn infer_captured_value_storage(
        &mut self,
        site: Site,
        storage: Term,
        expected: Term,
    ) -> Result<()> {
        let site = self.reborrow_source(site);
        let uses = self
            .scratch
            .capture_uses
            .as_ref()
            .ok_or(Missing("closure capture uses"))?;
        let Some(&(view, ReadType::Inferred(read), _)) = uses.place_reads.get(&site) else {
            return Ok(());
        };
        let terms = &self.scratch.terms;
        if terms.find_root(read) != terms.find_root(storage) {
            return Ok(());
        }
        let Some(owner) = self.capture_storage_owner(uses.paths[view.path as usize].root) else {
            return Ok(());
        };
        let next = self.regions.next;
        let regions = self.signature_regions(expected, |region| {
            matches!(region, Region::Bound { depth: 0, .. })
                || matches!(region, Region::Pending(id) if id < next)
        });
        self.infer_captured_storage_type(
            owner,
            site,
            expected,
            storage,
            regions,
            StorageDirection::Read,
        )
    }

    fn infer_captured_storage_type(
        &mut self,
        owner: Site,
        site: Site,
        value: Term,
        storage: Term,
        regions: Vec<Region>,
        direction: StorageDirection,
    ) -> Result<()> {
        let mut replacements = HashMap::default();
        for region in regions {
            if let std::collections::hash_map::Entry::Vacant(entry) = replacements.entry(region) {
                let (shared, local) = self.open_capture_storage(owner, site)?;
                // A write must keep the stored loan valid. A read instead
                // needs the stored reference to outlive the consumer.
                let (long, short) = match direction {
                    StorageDirection::Mutable => {
                        self.require_predicate(site, Predicate::Region(region, local));
                        (local, region)
                    }
                    StorageDirection::Read => (local, region),
                    StorageDirection::Write => (region, local),
                };
                self.require_predicate(site, Predicate::Region(long, short));
                entry.insert(shared);
            }
        }
        if !replacements.is_empty() {
            self.scratch.substitutions.reset();
            let inferred =
                self.rewrite_deferred_regions(value, &replacements, &mut HashMap::default());
            self.relate(inferred, storage, Relation::Equal, site)?;
        }
        Ok(())
    }

    pub(super) fn require_capture_storage(&mut self, region: Region, site: Site) {
        let Some(lexical) = &self.closure_lexical else {
            return;
        };
        if lexical
            .signature
            .is_captured_storage(region, lexical.regions)
            && let Some(uses) = &mut self.scratch.capture_uses
            && !uses.moving
        {
            uses.borrows
                .get_or_insert_with(Box::default)
                .storage_writes
                .push((region, site));
        }
    }

    pub(in crate::names::types::body) fn expose_capture_storage(
        &mut self,
        place: Site,
        ty: Term,
        source: Site,
    ) {
        if !self.has_capture_place(place)
            || self
                .scratch
                .capture_uses
                .as_ref()
                .is_some_and(|uses| uses.moving)
        {
            return;
        }
        for region in self.signature_regions(ty, |region| {
            matches!(region, Region::Bound { depth: 0, .. })
        }) {
            self.require_capture_storage(region, source);
        }
    }

    fn capture_view(&self, site: Site) -> Option<View> {
        self.scratch
            .capture_uses
            .as_ref()?
            .views
            .get(&site)
            .copied()
    }

    fn capture_copy_status(&mut self, site: Site, ty: Term) -> Result<Option<bool>> {
        let (ty, shape) = self.shape(ty);
        if let Some(ty) = ty.concrete() {
            return self.captured_value_is_copy(site, ty).map(Some);
        }
        match shape {
            Some(Shape::Reference(mutable, ..)) => return Ok(Some(!mutable)),
            Some(Shape::Pointer(..) | Shape::Function { .. } | Shape::Item(..)) => {
                return Ok(Some(true));
            }
            Some(Shape::Closure(_, _, _, storage)) => {
                // The signature can still be inferred from a later use.
                // Only capture storage participates in Copy.
                return self.capture_copy_status(site, storage);
            }
            Some(Shape::Array(element, _) | Shape::DependentArray(element, _)) => {
                return self.capture_copy_status(site, element);
            }
            Some(Shape::Tuple(fields)) => {
                let terms = &self.scratch.terms;
                let types = &self.checker.typed.types;
                let mut unknown = false;
                for index in 0..terms.list_len(types, ty, fields) {
                    let field =
                        self.scratch
                            .terms
                            .list_child(&self.checker.typed.types, ty, fields, index);
                    match self.capture_copy_status(site, field)? {
                        Some(true) => {}
                        Some(false) => return Ok(Some(false)),
                        None => unknown = true,
                    }
                }
                return Ok((!unknown).then_some(true));
            }
            None if matches!(
                self.scratch.terms.variable_class(ty),
                Some(Class::Integer | Class::Float)
            ) =>
            {
                return Ok(Some(true));
            }
            _ => {}
        }
        let types = &mut self.checker.typed.types;
        let known = self
            .scratch
            .terms
            .finish_known(types, ty)
            .map_err(|failure| self.checker.error(site, failure.message()))?;
        if let Some(ty) = known {
            return self.captured_value_is_copy(site, ty).map(Some);
        }
        // Waiting for unrelated element inference can leave an owned
        // capture's borrows in the creator's frame. Decide Copy now when
        // no implementation or caller premise can satisfy it, or when an
        // implementation holds without constraining any open variable.
        if self.checker.for_lowir
            && let Some(Shape::Aggregate(owner, nominal, _, arguments)) = shape
        {
            return self.open_nominal_capture_copy(site, ty, (owner, nominal, arguments));
        }
        Ok(None)
    }

    fn open_nominal_capture_copy(
        &mut self,
        site: Site,
        ty: Term,
        (owner, nominal, arguments): (DefId, u32, List),
    ) -> Result<Option<bool>> {
        if !self.nominal_capture_may_copy(site, owner, nominal)? {
            return Ok(Some(false));
        }
        let Some(copy) = self
            .checker
            .graph
            .role(crate::names::source_bindings::Role::Copy)
        else {
            if self
                .checker
                .typed
                .aggregates
                .slice_iter_nominal
                .is_none_or(|slice_iter| slice_iter.get() != nominal + 1)
            {
                let args: Vec<_> = self
                    .scratch
                    .terms
                    .item_arguments(&self.checker.typed.types, ty, arguments)
                    .to_vec();
                for arg in args {
                    if let declarations::generics::Argument::Type(arg) = arg
                        && self.capture_copy_status(site, arg)? == Some(false)
                    {
                        return Ok(Some(false));
                    }
                }
            }
            return Ok(None);
        };
        let complete_assumptions = self.trait_owner.is_some()
            || self
                .scratch
                .closure_contract_owner
                .is_none_or(|contract| self.checker.owner_predicates(contract).is_empty());
        if !complete_assumptions {
            return Ok(None);
        }
        self.prepare_trait_assumptions()?;
        let checkpoint = self.scratch.terms.checkpoint();
        let goal = declarations::traits::Goal {
            definition: copy,
            subject: ty,
            arguments: Vec::new(),
            lifetimes: List::EMPTY,
            assumption_only: false,
            origin: None,
        };
        let work = &mut self.scratch.trait_work;
        let outcome = work.proof.prove(
            self.checker,
            site,
            &mut self.scratch.terms,
            &work.assumptions,
            &goal,
            None,
        );
        let preserved = self.scratch.terms.preserves_bindings(&checkpoint);
        let unconditional = !work
            .proof
            .requirements
            .iter()
            .any(|predicate| matches!(predicate, Predicate::Type(..) | Predicate::Region(..)))
            && work.proof.equalities.is_empty();
        self.scratch.terms.resolve_checkpoint(checkpoint, false);
        match outcome? {
            declarations::traits::Outcome::Missing => Ok(Some(false)),
            declarations::traits::Outcome::Proven(_) if preserved && unconditional => {
                Ok(Some(true))
            }
            _ => Ok(None),
        }
    }

    fn capture_is_copy(&mut self, site: Site, ty: Term) -> Result<bool> {
        self.capture_copy_status(site, ty)?.ok_or_else(|| {
            self.checker
                .error(site, "captured place requires a known type")
        })
    }

    fn require_value_pattern_capture(&mut self, site: Site, view: View, ty: Term) -> Result<()> {
        self.require_value_capture(site, view, ty, true)
    }

    fn require_value_capture(
        &mut self,
        site: Site,
        view: View,
        ty: Term,
        pattern: bool,
    ) -> Result<()> {
        let path = self
            .scratch
            .capture_uses
            .as_ref()
            .ok_or(Missing("closure capture uses"))?
            .paths[view.path as usize];
        let copy = if path.dereferenced {
            Some(true)
        } else {
            self.capture_copy_status(site, ty)?
        };
        let uses = self.capture_uses();
        match copy {
            Some(copy) => uses.require(
                path.capture,
                if copy { Access::Read } else { Access::Consume },
                None,
            ),
            None if pattern => {
                // Match arms can determine a binding selected by a pattern.
                uses.require(path.capture, Access::Read, None);
                uses.queue_move(MoveCheck::Pattern(site, path.capture, ty));
            }
            None => {
                // A value's coercion can still constrain its type or replace
                // this use with a reborrow. Reserve its position for either.
                uses.record_place_read(site, view, ReadType::Inferred(ty));
                uses.queue_move(MoveCheck::Value(site));
            }
        }
        Ok(())
    }

    pub(super) fn complete_capture_accesses(&mut self) -> Result<Option<Site>> {
        if self
            .scratch
            .capture_uses
            .as_ref()
            .is_none_or(|uses| uses.pending_moves.is_none())
        {
            return Ok(None);
        }
        let mut uses = self
            .scratch
            .capture_uses
            .take()
            .ok_or(Missing("capture uses entry"))?;
        let result = self.settle_capture_accesses(&mut uses);
        self.scratch.capture_uses = Some(uses);
        result
    }

    fn settle_capture_accesses(&mut self, uses: &mut Uses) -> Result<Option<Site>> {
        let Some(moves) = uses.pending_moves.take() else {
            return Ok(None);
        };
        let PendingMoves { first, rest } = *moves;
        let mut first_blocked = None;
        for pending in std::iter::once(first).chain(rest) {
            let blocked = match pending {
                MoveCheck::Pattern(site, path, ty) => match self.capture_copy_status(site, ty)? {
                    Some(copy) => {
                        if !copy {
                            uses.require(path, Access::Consume, None);
                        }
                        None
                    }
                    None => Some(site),
                },
                MoveCheck::Value(site) => (!self.complete_place_read(site, uses)?).then_some(site),
            };
            if let Some(site) = blocked {
                first_blocked.get_or_insert(site);
                uses.queue_move(pending);
            }
        }
        Ok(first_blocked)
    }

    fn complete_place_read(&mut self, site: Site, uses: &mut Uses) -> Result<bool> {
        let Some(&(view, ReadType::Inferred(ty), order)) = uses.place_reads.get(&site) else {
            return Ok(true);
        };
        if let Some(Shape::Reference(mutable, ..)) = self.shape(ty).1 {
            uses.place_reads
                .get_mut(&site)
                .ok_or(Missing("recorded place read"))?
                .1 = ReadType::Reference(mutable);
        } else if let Some(copy) = self.capture_copy_status(site, ty)? {
            uses.place_reads.remove(&site);
            uses.require(
                uses.paths[view.path as usize].capture,
                if copy { Access::Read } else { Access::Consume },
                Some(order),
            );
        } else {
            return Ok(false);
        }
        Ok(true)
    }

    pub(super) fn has_pending_formations(scratch: &super::BodyScratch) -> bool {
        scratch
            .pending_environments
            .as_ref()
            .is_some_and(|pending| !pending.late.is_empty())
    }

    // A nested closure can capture an untyped input to its creator.
    // Once a call supplies that input, the environment and its callable
    // kind can participate in the caller's projection proof.
    pub(super) fn advance_capture_formations(&mut self) -> Result<()> {
        let Some(work) = self.scratch.pending_environments.as_ref() else {
            return Ok(());
        };
        if work.late.is_empty() {
            return Ok(());
        }
        let terms = &self.scratch.terms;
        for (index, fields) in &work.late {
            let pending = &work.formed[*index];
            for field in fields {
                let ty = terms.find_root(pending.environment.fields[field.slot].proof_ty);
                if !matches!(
                    terms.variable_class(ty),
                    Some(Class::Integer | Class::Float)
                ) && ty
                    .concrete()
                    .is_none_or(|ty| self.checker.typed.types.has_regions(ty))
                {
                    return Ok(());
                }
            }
        }
        self.finish_capture_formations_with(false)
    }

    pub(in crate::names::types::body) fn finish_capture_formations(&mut self) -> Result<()> {
        self.finish_capture_formations_with(true)
    }

    fn finish_capture_formations_with(&mut self, defaulting: bool) -> Result<()> {
        if self
            .scratch
            .pending_environments
            .as_ref()
            .is_none_or(|work| work.late.is_empty())
        {
            return Ok(());
        }
        let mut work = self
            .scratch
            .pending_environments
            .take()
            .ok_or(Missing("pending environments entry"))?;
        for (index, fields) in work.late.drain(..) {
            let pending = &mut work.formed[index];
            let Syntax::Closure { moving, .. } = self.checker.syntax(pending.source) else {
                unreachable!()
            };
            for LateField { slot, operand } in fields {
                let field = &mut pending.environment.fields[slot];
                if self.finish_capture_field(
                    pending.source,
                    operand,
                    field,
                    (moving, defaulting),
                )? {
                    pending.environment.kind = CallTrait::Once;
                }
            }
            self.checker
                .typed
                .pending_closure_kinds
                .as_mut()
                .ok_or(Missing("pending closure kinds"))?
                .insert(pending.id, Some(pending.environment.kind));
        }
        self.scratch.pending_environments = Some(work);
        Ok(())
    }

    fn finish_capture_field(
        &mut self,
        source: Site,
        operand: Site,
        field: &mut Field<Term>,
        (moving, defaulting): (bool, bool),
    ) -> Result<bool> {
        let copy = match self.capture_copy_status(operand, field.proof_ty)? {
            Some(copy) => copy,
            None if defaulting => {
                let ty = self
                    .scratch
                    .terms
                    .finish(&mut self.checker.typed.types, field.proof_ty)
                    .map_err(|failure| match failure {
                        super::terms::Failure::Unresolved => self
                            .checker
                            .error(operand, "captured place requires a known type"),
                        other => self.checker.error(operand, other.message()),
                    })?;
                self.captured_value_is_copy(operand, ty)?
            }
            None => {
                return Err(self
                    .checker
                    .error(operand, "captured place requires a known type"));
            }
        };
        let place = self.capture_term(operand, field.proof_ty)?;
        // The place's type was shared before its shape could be imported
        // into the child. No unimported caller region may cross that frame.
        if let Some(ty) = place.concrete()
            && self
                .scratch
                .region_types
                .any_free_region(&self.checker.typed, ty, |region| {
                    !matches!(region, Region::Static | Region::Erased)
                })
        {
            return Err(self.checker.error(operand, OUTLIVES));
        }
        field.owned = moving || !copy;
        let storage = if field.owned {
            place
        } else {
            let region = self.region_var(source, RegionOrigin::ExpressionBorrow);
            self.scratch.terms.structure(
                &mut self.checker.typed.types,
                Shape::Reference(false, region, place),
                &[],
            )
        };
        self.relate(field.storage, storage, Relation::Equal, source)?;
        field.storage = storage;
        Ok(!copy)
    }

    pub(super) fn form_environment(
        &mut self,
        source: Site,
        id: ClosureId,
        uses: Option<Box<Uses>>,
        scopes: (&Scope, &CapturedRegions),
    ) -> Result<Term> {
        if self.callback_kind == Some((source, CallTrait::Mutable)) {
            self.checker
                .typed
                .mutable_callbacks
                .get_or_insert_with(Box::default)
                .insert(id);
        }
        let env = match uses {
            Some(uses) => self.form_capture_fields(source, id, *uses, scopes)?,
            None => UNIT.into(),
        };
        Ok(env)
    }

    fn form_capture_fields(
        &mut self,
        source: Site,
        id: ClosureId,
        mut uses: Uses,
        scopes: (&Scope, &CapturedRegions),
    ) -> Result<Term> {
        let mut late_reads = uses.late_reads();
        for (_, (view, read, order)) in std::mem::take(&mut uses.place_reads) {
            let path = uses.paths[view.path as usize];
            let access = if matches!(read, ReadType::Reference(true)) && !path.dereferenced {
                Access::Consume
            } else {
                Access::Read
            };
            uses.require(path.capture, access, Some(order));
        }
        let edition = self
            .checker
            .graph
            .edition_at(source.file, self.checker.span(source).start);
        let selected = uses.select(edition < crate::edition::Edition::E2021)?;
        if selected.is_empty() {
            if !uses.views.is_empty() && !uses.elided_place {
                return Err(self
                    .checker
                    .error(source, "captured place has no checked access"));
            }
            return Ok(UNIT.into());
        }
        let Syntax::Closure { moving, .. } = self.checker.syntax(source) else {
            unreachable!()
        };
        self.scratch.substitutions.reset();
        let mut fields = Vec::with_capacity(selected.len());
        let mut paths = Vec::new();
        let mut storage_types = Vec::with_capacity(selected.len());
        let mut slots = vec![None; uses.paths.len()];
        // An expected FnOnce fixes the receiver before capture analysis.
        // A read-only body can still own a non-Copy environment.
        let mut kind = if scopes.0.consuming {
            CallTrait::Once
        } else {
            CallTrait::Shared
        };
        let mut formation = FormationTypes::default();
        let mut late_fields = Vec::new();
        let first_capture_borrow = self.regions.next;
        for (index, access) in selected {
            let selected = uses.paths[index as usize];
            let ty = self.capture_term(source, selected.ty)?;
            let (root_ty, path) = uses.append_path(index, &mut paths, |ty| {
                self.formation_type(source, ty, scopes, &mut formation)
            })?;
            let shared_region = selected
                .shared_slot
                .map(|slot| uses.dereference_regions[slot.get() as usize - 1]);
            let owned = moving || access == Access::Consume;
            if owned
                && let Some(ty) = ty.concrete()
                && !self.checker.typed.types.sized(ty)
                && self.checker.graph.requests_feature("unsized_fn_params")
                && !self.checker.typed.types.contains_projection(ty)
            {
                return Err(self
                    .checker
                    .error(source, "owned closure captures must be sized"));
            }
            // Keep the requested permission so formation checks the loan
            // against the original place, including its shared dereferences.
            let mutable = matches!(access, Access::Unique | Access::Mutable | Access::Transfer);
            let place_ty = paths[path.start as usize..]
                .last()
                .map_or(root_ty, |&(_, ty)| ty);
            let storage =
                if let Some(operand) = late_reads.as_mut().and_then(|reads| reads.remove(&index)) {
                    late_fields.push(LateField {
                        slot: fields.len(),
                        operand,
                    });
                    self.scratch.terms.variable(Class::Any)
                } else if owned {
                    place_ty
                } else {
                    let region = match shared_region {
                        Some(region) => scopes.0.capture_origin(region, 0, scopes.1),
                        None => self.region_var(source, RegionOrigin::ExpressionBorrow),
                    };
                    self.scratch.terms.structure(
                        &mut self.checker.typed.types,
                        Shape::Reference(mutable, region, place_ty),
                        &[],
                    )
                };
            kind = kind.max(match access {
                Access::Read => CallTrait::Shared,
                Access::Unique | Access::Mutable => CallTrait::Mutable,
                Access::Transfer | Access::Consume => CallTrait::Once,
            });
            slots[index as usize] = Some(u32::try_from(fields.len())?);
            fields.push(Field {
                root: selected.root,
                root_ty,
                path,
                storage,
                owned,
                access: access.capture_access(owned),
                dereferenced: selected.dereferenced,
                proof_ty: ty,
                proof_region: shared_region,
            });
            storage_types.push(storage);
        }
        debug_assert!(late_reads.is_none_or(|reads| reads.is_empty()));
        for (slot, field) in fields.iter().enumerate() {
            let path = &paths[field.path.start as usize..field.path.end as usize];
            self.forward_capture(
                source,
                u32::try_from(slot)?,
                field,
                path,
                first_capture_borrow,
            )?;
        }
        if let Some(borrows) = uses
            .borrows
            .take()
            .filter(|borrows| !borrows.anchors.is_empty())
        {
            self.bind_capture_borrows(
                source,
                id,
                scopes,
                &uses,
                &slots,
                &mut fields,
                &borrows.anchors,
            )?;
        }
        let environment =
            self.route_capture_environment(source, uses, (kind, fields, paths), slots)?;
        let types = &mut self.checker.typed.types;
        let env = self
            .scratch
            .terms
            .structure(types, Shape::Tuple(List::EMPTY), &storage_types);
        let pending = PendingEnvironment {
            source,
            id,
            creator: self.closure_lexical.as_ref().map(|scope| scope.id),
            unmapped: formation.unmapped,
            environment,
        };
        if late_fields.is_empty() && pending.unmapped.is_empty() && env.concrete().is_some() {
            self.publish_capture_environment(pending, false)?;
        } else {
            let known = late_fields.is_empty().then_some(kind);
            self.checker
                .typed
                .pending_closure_kinds
                .get_or_insert_with(Box::default)
                .insert(id, known);
            let work = self
                .scratch
                .pending_environments
                .get_or_insert_with(Box::default);
            if !late_fields.is_empty() {
                work.late.push((work.formed.len(), late_fields));
            }
            work.formed.push(pending);
        }
        Ok(env)
    }

    fn route_capture_environment(
        &mut self,
        source: Site,
        mut uses: Uses,
        (kind, fields, paths): (CallTrait, Vec<Field<Term>>, Vec<(Projection, Term)>),
        mut slots: Vec<Option<u32>>,
    ) -> FactResult<Environment<Term>> {
        let adjusted = uses
            .adjusted
            .iter()
            .filter_map(|(&key, &(mut path, count))| {
                for remaining in 0..=count {
                    if let Some(slot) = slots[path as usize] {
                        return Some((key, (slot, remaining)));
                    }
                    let Some((parent, _)) = uses.paths[path as usize].parent else {
                        break;
                    };
                    path = parent;
                }
                None
            })
            .collect();
        let formations = uses
            .formations
            .iter()
            .map(|(&formation, &path)| {
                let mut ancestor = path;
                let mut suffix = 0;
                loop {
                    if let Some(slot) = slots[ancestor as usize] {
                        return Ok((formation, (slot, suffix)));
                    }
                    ancestor = uses.paths[ancestor as usize]
                        .parent
                        .ok_or(Missing("capture formation ancestor"))?
                        .0;
                    suffix += 1;
                }
            })
            .collect::<FactResult<_>>()?;
        let mut routed = HashMap::<_, Vec<_>>::default();
        if let Some(mentions) = &mut self.checker.typed.closure_mentions {
            for route in mentions.take_routes(source) {
                let Some(&root) = uses.roots.get(&route.root) else {
                    continue;
                };
                let fields = mentions.stored_fields(route.fields.clone());
                let mut path = root;
                for depth in 0..=fields.len() {
                    if let Some(slot) = slots[path as usize] {
                        let suffix = route.fields.start + output_index(depth)?..route.fields.end;
                        routed
                            .entry(route.formation)
                            .or_default()
                            .push((slot, suffix));
                        break;
                    }
                    let Some(&child) = fields
                        .get(depth)
                        .and_then(|&field| uses.projections.get(&(path, Projection::Field(field))))
                    else {
                        break;
                    };
                    path = child;
                }
            }
        }
        let update_slots = uses.update_slots(&slots);
        let mut accesses = uses
            .views
            .into_iter()
            .filter_map(|(site, view)| {
                view.exact
                    .then(|| slots[view.path as usize])
                    .flatten()
                    .map(|slot| (site, AccessRoute(slot)))
            })
            .collect();
        let pattern_slots = uses.pattern_paths.take().and_then(|paths| {
            Self::finish_pattern_paths(*paths, &uses.paths, &mut slots, &mut accesses)
        });
        Ok(Environment {
            owner: self.regions.root,
            kind,
            fields,
            paths,
            adjusted,
            accesses,
            pattern_slots,
            update_slots,
            mentions: routed,
            formations,
        })
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "capture paths, slots and fields are borrowed separately while assigning regions and writing loans"
    )]
    fn bind_capture_borrows(
        &mut self,
        source: Site,
        id: ClosureId,
        (scope, regions): (&Scope, &CapturedRegions),
        uses: &Uses,
        slots: &[Option<u32>],
        fields: &mut [Field<Term>],
        borrows: &HashMap<u32, Region>,
    ) -> Result<()> {
        let mut selected = Vec::<Option<u32>>::with_capacity(uses.paths.len());
        for (index, path) in uses.paths.iter().enumerate() {
            let field = slots[index].or_else(|| {
                path.parent
                    .and_then(|(parent, _)| selected[parent as usize])
            });
            selected.push(field);
            let index = u32::try_from(index)?;
            let Some(&borrow) = borrows.get(&index) else {
                continue;
            };
            let slot = field.ok_or(Missing("selected borrowed capture"))?;
            let field = &mut fields[slot as usize];
            let origin = if let Some(region) = uses.shared_dereference_below(slots, index) {
                // A reborrow stops at the first shared dereference. The
                // field's own loan, or moving an enclosing binding, does
                // not bound the result.
                scope.capture_origin(region, 0, regions)
            } else if field.owned {
                // The child's place proof rejects a result borrowed from an
                // owned field through its receiver. This origin supplies no
                // premise to that proof.
                self.region_var(source, RegionOrigin::Inference)
            } else {
                let Some(Shape::Reference(_, origin, _)) = self.shape(field.storage).1 else {
                    unreachable!();
                };
                let proof = *field.proof_region.get_or_insert(borrow);
                if proof != borrow {
                    self.checker
                        .typed
                        .contracts
                        .signatures
                        .entry(id.symbol())
                        .or_default()
                        .predicates
                        .push((source, Predicate::Region(proof, borrow)));
                }
                if let Some(uses) = &mut self.scratch.capture_uses
                    && !uses.moving
                    && let Some(&path) = uses.formations.get(&(source, slot))
                {
                    // The child's result can reach our enclosing capture
                    // through the borrow created at its formation site.
                    uses.borrows
                        .get_or_insert_with(Box::default)
                        .origins
                        .insert(origin, path);
                }
                origin
            };
            regions.bind_borrow(borrow, origin)?;
        }
        Ok(())
    }

    pub(in crate::names::types::body) fn finish_capture_environments(&mut self) -> Result<()> {
        let Some(mut environments) = self.scratch.pending_environments.take() else {
            return Ok(());
        };
        debug_assert!(environments.late.is_empty());
        environments.calls = None;
        for pending in environments.formed.drain(..) {
            self.checker
                .typed
                .pending_closure_kinds
                .as_mut()
                .ok_or(Missing("pending closure kinds"))?
                .remove(&pending.id);
            self.publish_capture_environment(pending, true)?;
        }
        for (source, def, environment) in environments.resumables.drain(..) {
            let environment = self.resolve_capture_environment(source, environment, true)?;
            self.checker
                .typed
                .resumable_environments
                .get_or_insert_with(Box::default)
                .insert(def, environment);
        }
        self.scratch.pending_environments = Some(environments);
        Ok(())
    }

    // A borrow of a local can precede the call that supplies a
    // generic field's type. The closure cannot have chosen the missing
    // regions if those holes are still variables at formation. Import
    // their final values on resumption under the same proof as an open
    // result, leaving the stored environment in its owner's frame.
    pub(super) fn deferred_input_capture(
        &mut self,
        id: ClosureId,
        state: &mut super::State,
    ) -> Option<CaptureInputs> {
        let super::State::Deferred(child) = state else {
            return None;
        };
        let pending = self.scratch.pending_environments.as_mut()?;
        let env = pending.formed.last_mut()?;
        if env.id != id
            || env.unmapped.is_empty()
            || env.creator.is_some()
            || !child.owned_inputs.is_empty()
            || !child.body_holes.is_empty()
            || env
                .unmapped
                .iter()
                .any(|&term| self.scratch.terms.variable_class(term) != Some(Class::Any))
        {
            return None;
        }
        // An ordinary signature hole and a storage hole belong to
        // different binders. Keep both only when the input of a pending
        // projection can settle the stored type at the first invocation.
        let signature = child.open_components.len();
        if signature != 0 {
            let work = child
                .scratch
                .full()
                .and_then(|s| s.local_projections.pending.as_deref())?;
            let terms = &self.scratch.terms;
            if !env.unmapped.iter().all(|&term| {
                work.captured_projection(terms, term)
                    .is_some_and(|(_, goal)| {
                        child
                            .open_components
                            .iter()
                            .any(|&input| terms.find_root(input) == terms.find_root(goal.subject))
                    })
            }) {
                return None;
            }
        }
        let mut fields = Vec::new();
        let is_hole = |root: Term| {
            env.unmapped
                .iter()
                .chain(&child.open_components)
                .any(|&term| self.scratch.terms.find_root(term) == root)
        };
        for (index, field) in env.environment.fields.iter().enumerate() {
            if field.proof_ty.concrete().is_some() {
                continue;
            }
            let types = &self.checker.typed.types;
            if field.owned
                || !field.path.is_empty()
                || !self.scratch.locals.contains_key(&field.root)
                || !matches!(
                    self.scratch.terms.shape(types, field.storage),
                    Some(Shape::Reference(..))
                )
            {
                return None;
            }
            let template = super::settled::CaptureProofTemplate::from_term(
                types,
                &self.scratch.terms,
                field.proof_ty,
                &is_hole,
                64,
            )?;
            fields.push((index, template));
        }
        if signature != 0 {
            pending
                .calls
                .get_or_insert_with(Box::default)
                .insert(id, self.scratch.pending_closures.len());
            child.open_components.append(&mut env.unmapped);
        } else {
            child.open_components = std::mem::take(&mut env.unmapped);
        }
        Some(CaptureInputs {
            signature,
            id,
            fields,
        })
    }

    pub(super) fn import_capture_proofs(
        &mut self,
        capture: &CaptureInputs,
        translated: &impl Fn(Term) -> Option<TypeId>,
    ) -> Result<()> {
        let mut materialized = Vec::with_capacity(capture.fields.len());
        for (index, template) in &capture.fields {
            let ty = template
                .materialize(
                    &mut self.checker.typed.types,
                    &mut self.scratch.terms,
                    translated,
                )
                .map_err(|failure| self.checker.error(self.regions.root, failure.message()))?;
            materialized.push((*index, ty));
        }
        let env = self
            .checker
            .typed
            .closure_environments
            .as_mut()
            .and_then(|envs| envs.get_mut(&capture.id))
            .ok_or(Missing("settled capture environment"))?;
        for (index, ty) in materialized {
            env.fields[index].proof_ty = ty;
        }
        Ok(())
    }

    fn publish_capture_environment(
        &mut self,
        pending: PendingEnvironment,
        deferred: bool,
    ) -> Result<()> {
        let PendingEnvironment {
            source,
            id,
            creator,
            environment,
            unmapped,
        } = pending;
        for term in unmapped {
            let ty = self.finish_term(term)?;
            let inputs = self.checker.body_regions.shared_closure_inputs.as_deref();
            if self
                .scratch
                .region_types
                .any_free_region(&self.checker.typed, ty, |region| {
                    // A later call may have filled an outer parameter after
                    // the nested closure captured it. Its shared slot names
                    // the creator's input and is imported when it resumes.
                    !matches!(region, Region::Static | Region::Erased)
                        && !inputs.is_some_and(|inputs| {
                            inputs.is_storage(region)
                                || creator.is_some_and(|id| inputs.is_input_of(id, region))
                        })
                })
            {
                return Err(self
                    .checker
                    .error(source, "required lifetime does not outlive its target"));
            }
        }
        let environment = self.resolve_capture_environment(source, environment, deferred)?;
        self.checker
            .typed
            .closure_environments
            .get_or_insert_with(Box::default)
            .insert(id, environment);
        Ok(())
    }

    fn resolve_capture_environment(
        &mut self,
        source: Site,
        environment: Environment<Term>,
        deferred: bool,
    ) -> Result<Environment> {
        let Environment {
            owner,
            kind,
            fields,
            paths,
            adjusted,
            accesses,
            pattern_slots,
            update_slots,
            formations,
            mentions,
        } = environment;
        let mut resolve = |term: Term| {
            if let Some(ty) = term.concrete() {
                return Ok(ty);
            }
            debug_assert!(deferred);
            self.scratch
                .terms
                .finish(&mut self.checker.typed.types, term)
                .map_err(|failure| self.checker.error(source, failure.message()))
        };
        let fields: Vec<_> = fields
            .into_iter()
            .map(|field| field.resolve(&mut resolve))
            .collect::<Result<_>>()?;
        let paths: Vec<_> = paths
            .into_iter()
            .map(|(projection, ty)| Ok((projection, resolve(ty)?)))
            .collect::<Result<_>>()?;
        if self.scratch.retain_template {
            for field in &fields {
                self.scratch
                    .template_types
                    .extend([field.root_ty, field.storage]);
            }
            self.scratch
                .template_types
                .extend(paths.iter().map(|&(_, ty)| ty));
        }
        Ok(Environment {
            owner,
            kind,
            fields,
            paths,
            adjusted,
            accesses,
            pattern_slots,
            update_slots,
            formations,
            mentions,
        })
    }

    fn capture_term(&mut self, site: Site, term: Term) -> Result<Term> {
        let term = self.scratch.terms.root(term);
        if term.concrete().is_some() {
            return Ok(term);
        }
        self.scratch
            .terms
            .finish_known(&mut self.checker.typed.types, term)
            .map(|known| known.map_or(term, Into::into))
            .map_err(|failure| self.checker.error(site, failure.message()))
    }

    fn formation_type(
        &mut self,
        source: Site,
        term: Term,
        (scope, captures): (&Scope, &CapturedRegions),
        formation: &mut FormationTypes,
    ) -> Result<Term> {
        let term = self.scratch.terms.root(term);
        let Some(ty) = term.concrete() else {
            if let Some(&mapped) = formation.mapped.get(&term) {
                return Ok(mapped);
            }
            let shape = match self.shape(term).1 {
                Some(Shape::Reference(mutable, region, referent)) => {
                    if !scope.has_capture_origin(region, captures)
                        && !self.is_inferred_capture_storage(region)
                    {
                        return Err(self.checker.error(source, OUTLIVES));
                    }
                    let child =
                        self.formation_type(source, referent, (scope, captures), formation)?;
                    Shape::Reference(mutable, scope.capture_origin(region, 0, captures), child)
                }
                Some(Shape::Array(child, length)) => {
                    let child = self.formation_type(source, child, (scope, captures), formation)?;
                    Shape::Array(child, length)
                }
                Some(Shape::Closure(id, signature, arguments, environment)) => {
                    let environment =
                        self.formation_type(source, environment, (scope, captures), formation)?;
                    let mapped = self.scratch.terms.defer_structure(
                        Shape::Closure(id, signature, arguments, environment),
                        &[],
                    );
                    formation.mapped.insert(term, mapped);
                    return Ok(mapped);
                }
                Some(Shape::Tuple(list)) => {
                    let count = self
                        .scratch
                        .terms
                        .list_len(&self.checker.typed.types, term, list);
                    let mut fields = Vec::with_capacity(count);
                    for index in 0..count {
                        let ty = self.scratch.terms.list_child(
                            &self.checker.typed.types,
                            term,
                            list,
                            index,
                        );
                        fields.push(self.formation_type(
                            source,
                            ty,
                            (scope, captures),
                            formation,
                        )?);
                    }
                    let mapped = self.scratch.terms.structure(
                        &mut self.checker.typed.types,
                        Shape::Tuple(List::EMPTY),
                        &fields,
                    );
                    formation.mapped.insert(term, mapped);
                    return Ok(mapped);
                }
                Some(Shape::Aggregate(def, index, regions, arguments)) => {
                    let mut regions = self.checker.typed.types.region_lists.get(regions).to_vec();
                    for region in &mut regions {
                        if !scope.has_capture_origin(*region, captures)
                            && !self.is_inferred_capture_storage(*region)
                        {
                            return Err(self.checker.error(source, OUTLIVES));
                        }
                        *region = scope.capture_origin(*region, 0, captures);
                    }
                    let mut arguments = self.scratch.terms.deferred_arguments(arguments).to_vec();
                    for argument in &mut arguments {
                        if let declarations::generics::Argument::Type(child) = argument {
                            *child =
                                self.formation_type(source, *child, (scope, captures), formation)?;
                        }
                    }
                    let types = &mut self.checker.typed.types;
                    let regions = types.region_lists.intern(&regions);
                    let mapped = self
                        .scratch
                        .terms
                        .nominal(types, def, index, regions, &arguments);
                    formation.mapped.insert(term, mapped);
                    return Ok(mapped);
                }
                _ => return self.finish_formation_type(source, term, (scope, captures), formation),
            };
            let mapped = self
                .scratch
                .terms
                .structure(&mut self.checker.typed.types, shape, &[]);
            formation.mapped.insert(term, mapped);
            return Ok(mapped);
        };
        self.map_formation_regions(source, ty, scope, captures)
    }

    fn finish_formation_type(
        &mut self,
        source: Site,
        term: Term,
        (scope, captures): (&Scope, &CapturedRegions),
        formation: &mut FormationTypes,
    ) -> Result<Term> {
        if let Some(ty) = self.capture_term(source, term)?.concrete() {
            self.map_formation_regions(source, ty, scope, captures)
        } else {
            self.scratch.terms.mark_captured_input(term);
            formation.unmapped.push(term);
            Ok(term)
        }
    }

    fn map_formation_regions(
        &mut self,
        source: Site,
        ty: TypeId,
        scope: &Scope,
        captures: &CapturedRegions,
    ) -> Result<Term> {
        let typed = &mut self.checker.typed;
        let storage = self.checker.body_regions.shared_closure_inputs.as_deref();
        if typed.types.has_regions(ty)
            && self
                .scratch
                .region_types
                .any_free_region(typed, ty, |region| {
                    !scope.has_capture_origin(region, captures)
                        && !storage.is_some_and(|storage| storage.is_storage(region))
                })
        {
            return Err(self
                .checker
                .error(source, "required lifetime does not outlive its target"));
        }
        Ok(self
            .scratch
            .substitutions
            .rewrite(&mut typed.types, ty, 0, &|region, depth| {
                scope.capture_origin(region, depth, captures)
            })
            .into())
    }

    fn is_inferred_capture_storage(&self, region: Region) -> bool {
        self.checker
            .body_regions
            .shared_closure_inputs
            .as_deref()
            .is_some_and(|inputs| inputs.is_storage(region))
    }

    fn forward_capture(
        &mut self,
        source: Site,
        slot: u32,
        field: &Field<Term>,
        path: &[(Projection, Term)],
        first_capture_borrow: NonZeroU32,
    ) -> Result<()> {
        match self.resumable_capture(field.root) {
            Some(moving) => self.check_resumable_capture(source, moving)?,
            None if self.closure_lexical.is_none()
                || self.scratch.locals.contains_key(&field.root) =>
            {
                return Ok(());
            }
            None => {}
        }
        let access = if field.owned {
            if self.capture_is_copy(source, field.storage)? {
                Access::Read
            } else {
                Access::Consume
            }
        } else if field.access == CaptureAccess::Transfer {
            Access::Transfer
        } else if field.unique() {
            Access::Unique
        } else if matches!(
            self.shape(field.storage).1,
            Some(Shape::Reference(true, ..))
        ) {
            Access::Mutable
        } else {
            Access::Read
        };
        let mut owner = field.root_ty;
        let mut shared_walk = false;
        let mut prefix = self.capture_uses().root(field.root, field.root_ty)?;
        for &(selection, ty) in path {
            let shared = if selection == Projection::Dereference {
                shared_walk = true;
                match self.shape(owner).1 {
                    Some(Shape::Reference(false, region, _)) => Some(region),
                    _ => None,
                }
            } else {
                None
            };
            prefix = self.capture_uses().project(prefix, selection, ty, shared)?;
            owner = ty;
        }
        if matches!(access, Access::Mutable | Access::Transfer) && !shared_walk {
            self.check_capture_mutability(source, field.root)?;
        }
        let uses = self.capture_uses();
        uses.require(uses.paths[prefix as usize].capture, access, None);
        uses.formations.insert((source, slot), prefix);
        let track = self.scratch.selection.track_borrow_origins;
        if !field.owned
            && let Some(Shape::Reference(_, region @ Region::Pending(id), _)) =
                self.shape(field.storage).1
            && (track || (first_capture_borrow..self.regions.next).contains(&id))
        {
            // A nested closure can itself be stored in our result. Carry
            // its new loan back to the original place even when our own
            // signature had no contextual lifetime parameters.
            self.record_capture_path_borrow(prefix, region);
        }
        Ok(())
    }
}

impl Lexical<'_> {
    pub(super) fn import_local(
        &self,
        def: DefId,
        types: &mut Types,
        terms: &mut Terms,
        substitutions: &mut crate::names::types::regions::substitute::Substituter,
    ) -> Option<Term> {
        let term = if let Some(&local) = self.locals.get(&def) {
            local
        } else {
            self.enclosing?
                .import_local(def, types, terms, substitutions)?
        };
        substitutions.reset();
        Some(self.import_type(types, terms, substitutions, term))
    }

    fn import_type(
        &self,
        types: &mut Types,
        terms: &mut Terms,
        substitutions: &mut crate::names::types::regions::substitute::Substituter,
        term: Term,
    ) -> Term {
        let import = |region, depth| self.regions.import(self.signature, region, depth);
        let term = terms.root(term);
        if term.concrete().is_none() {
            // Known reference slots belong to the enclosing body even when
            // a tuple field or array element still contains inference terms.
            let shape = match terms.shape(types, term) {
                Some(Shape::Reference(mutable, region, referent)) => {
                    let child = self.import_type(types, terms, substitutions, referent);
                    Some(Shape::Reference(mutable, import(region, 0), child))
                }
                Some(Shape::Array(child, length)) => {
                    let mapped = self.import_type(types, terms, substitutions, child);
                    if mapped == child && mapped.concrete().is_none() {
                        return term;
                    }
                    Some(Shape::Array(mapped, length))
                }
                Some(Shape::Closure(id, signature, arguments, environment)) => {
                    if let Ok(Some(ty)) = terms.finish_known(types, term) {
                        return substitutions.rewrite(types, ty, 0, &import).into();
                    }
                    // The callable's unresolved signature still belongs to
                    // its defining scope. Its environment is already a local
                    // place and carries the enclosing body's storage regions.
                    let mapped = self.import_type(types, terms, substitutions, environment);
                    if mapped == environment {
                        return term;
                    }
                    return terms
                        .defer_structure(Shape::Closure(id, signature, arguments, mapped), &[]);
                }
                Some(Shape::Tuple(list)) => {
                    let count = terms.list_len(types, term, list);
                    let mut fields = Vec::with_capacity(count);
                    let mut changed = false;
                    for index in 0..count {
                        let child = terms.list_child(types, term, list, index);
                        let mapped = self.import_type(types, terms, substitutions, child);
                        fields.push(mapped);
                        changed |= mapped != child;
                    }
                    if changed || fields.iter().all(|field| field.concrete().is_some()) {
                        return terms.structure(types, Shape::Tuple(List::EMPTY), &fields);
                    }
                    return term;
                }
                Some(Shape::Aggregate(def, index, regions, arguments)) => {
                    let mut changed = false;
                    let mut lifetime_arguments = types.region_lists.get(regions).to_vec();
                    for region in &mut lifetime_arguments {
                        let mapped = import(*region, 0);
                        changed |= mapped != *region;
                        *region = mapped;
                    }
                    let mut arguments = terms.deferred_arguments(arguments).to_vec();
                    for argument in &mut arguments {
                        if let declarations::generics::Argument::Type(child) = argument {
                            let mapped = self.import_type(types, terms, substitutions, *child);
                            changed |= mapped != *child;
                            *child = mapped;
                        }
                    }
                    if !changed {
                        return term;
                    }
                    let lifetimes = types.region_lists.intern(&lifetime_arguments);
                    return terms.nominal(types, def, index, lifetimes, &arguments);
                }
                _ => None,
            };
            if let Some(shape) = shape {
                return terms.structure(types, shape, &[]);
            }
        }
        terms
            .finish_known(types, term)
            .ok()
            .flatten()
            .map_or(term, |ty| {
                substitutions.rewrite(types, ty, 0, &import).into()
            })
    }
}

impl TypedCrate {
    pub(in crate::names::types) fn environment(&self, id: ClosureId) -> Option<&Environment> {
        self.closure_environments.as_ref()?.get(&id)
    }

    pub(in crate::names::types) fn known_closure_kind(&self, id: ClosureId) -> Option<CallTrait> {
        let kind = self.capture_kind(id)?;
        // A contextual FnMut requirement applies even to a captureless
        // callback. Its body can still use a shared receiver behind the
        // ordinary FnMut adapter.
        if kind == CallTrait::Shared
            && self
                .mutable_callbacks
                .as_ref()
                .is_some_and(|callbacks| callbacks.contains(&id))
        {
            Some(CallTrait::Mutable)
        } else {
            Some(kind)
        }
    }

    fn capture_kind(&self, id: ClosureId) -> Option<CallTrait> {
        if let Some(kind) = self
            .pending_closure_kinds
            .as_ref()
            .and_then(|kinds| kinds.get(&id))
        {
            return *kind;
        }
        Some(
            self.environment(id)
                .map(|env| env.kind)
                .or_else(|| self.imported_closure_kinds.as_ref()?.get(&id).copied())
                .unwrap_or(CallTrait::Shared),
        )
    }

    pub(in crate::names::types) fn closure_kind(&self, id: ClosureId) -> FactResult<CallTrait> {
        self.capture_kind(id)
            .ok_or(Missing("resolved closure capture access"))
    }

    pub(super) fn closure_body_signature(&mut self, id: ClosureId, signature: TypeId) -> TypeId {
        let Some(env) = self
            .closure_environments
            .as_ref()
            .and_then(|envs| envs.get(&id))
        else {
            return signature;
        };
        let types = &mut self.types;
        let Shape::Function { binders, .. } = types.get(signature) else {
            unreachable!()
        };
        let region = Region::Bound {
            depth: 0,
            index: binders,
        };
        let mut fields = Vec::with_capacity(env.fields.len());
        for field in &env.fields {
            let ty = if field.owned {
                field.proof_ty
            } else {
                let Shape::Reference(mutable, ..) = types.get(field.storage) else {
                    unreachable!()
                };
                types.intern(Shape::Reference(
                    mutable,
                    field.proof_region.unwrap_or(region),
                    field.proof_ty,
                ))
            };
            fields.push(ty);
        }
        let list = types.lists.intern(&fields);
        let tuple = types.intern(Shape::Tuple(list));
        let receiver = if env.kind == CallTrait::Once {
            tuple
        } else {
            types.intern(Shape::Reference(
                env.kind == CallTrait::Mutable,
                region,
                tuple,
            ))
        };
        prepend_receiver(types, signature, receiver, binders + 1)
    }
}

pub(in crate::names::types) fn prepend_receiver(
    types: &mut Types,
    signature: TypeId,
    receiver: TypeId,
    binders: u32,
) -> TypeId {
    let Shape::Function {
        parameters,
        result,
        unsafe_,
        abi,
        variadic,
        ..
    } = types.get(signature)
    else {
        unreachable!();
    };
    let mut inputs = Vec::with_capacity(types.lists.get(parameters).len() + 1);
    inputs.push(receiver);
    inputs.extend_from_slice(types.lists.get(parameters));
    let parameters = types.lists.intern(&inputs);
    types.intern(Shape::Function {
        binders,
        parameters,
        result,
        unsafe_,
        abi,
        variadic,
    })
}

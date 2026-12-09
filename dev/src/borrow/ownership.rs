//! Move/initialization proof for owned values. Loans and regions remain separate proofs.
mod cleanup;
mod consumption;
mod destructors;
mod guards;
pub mod initialization;
mod move_diagnostic;
mod paths;
mod state;
pub mod templates;
mod variant_liveness;
pub(crate) use variant_liveness::Selected;
pub mod view;
pub struct Error {
    pub node: crate::body::ir::ProofSite,
    pub message: &'static str,
    pub(crate) moved: Option<crate::types::TypeId>,
}
use crate::{
    body::ir::{
        Action, Body, FrameVacancyKind, LocalKind, Place, Program, ProjectionId, ProjectionKind,
        Rvalue,
    },
    types::{
        ItemId, Kind, Store,
        aggregate::Definitions,
        copy::{Copies, Declaration},
    },
};
use move_diagnostic::InspectionError;
use paths::Access;
pub use paths::{Component, Path, PathId, Paths, Root, Segment};
use state::State;
use std::hash::BuildHasher;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Use {
    #[default]
    Other,
    Copy,
    Move,
    /// An owned source move using its actual generated frame coordinate.
    FrameMove,
}

impl Use {
    #[must_use]
    pub const fn moves(self) -> bool {
        matches!(self, Self::Move | Self::FrameMove)
    }
}
pub struct BodyFacts {
    pub paths: Paths,
    /// One selection per value; uses retain Copy/Move independently of memory transfers.
    pub uses: Vec<Use>,
    pub reachable: Vec<bool>,
}
pub struct Checked<'a> {
    program: &'a Program,
}
pub struct Analysis<'a> {
    checked: Checked<'a>,
    pub bodies: Vec<BodyFacts>,
}
impl Analysis<'_> {
    #[must_use]
    pub const fn program(&self) -> &Program {
        self.checked.program
    }
    #[must_use]
    pub const fn checked(&self) -> &Checked<'_> {
        &self.checked
    }
}
impl Checked<'_> {
    #[must_use]
    pub const fn program(&self) -> &Program {
        self.program
    }
}
impl<'a> Analysis<'a> {
    pub(super) fn from_proved(program: &'a Program, bodies: Vec<BodyFacts>) -> Self {
        Self {
            checked: Checked { program },
            bodies,
        }
    }
}
/// # Errors
/// Rejects moved/uninitialized reads, invalid projected writes, repeated immutable
/// initialization, moving through indexing, and unsatisfied array-repeat Copy bounds.
/// This is not a loan or region proof and must not authorize reference erasure.
pub fn check<'a, S: BuildHasher>(
    types: &Store,
    definitions: &Definitions,
    derives: &std::collections::HashMap<ItemId, Declaration, S>,
    copies: &mut Copies,
    program: &'a Program,
) -> Result<Analysis<'a>, Error> {
    let mut bodies = Vec::with_capacity(program.bodies.len());
    let checked = visit(types, definitions, derives, copies, program, |facts| {
        bodies.push(facts);
    })?;
    Ok(Analysis { checked, bodies })
}
/// Run the identical proof while releasing each body's inspection records before
/// executable lowering. Later analyses that need move paths use `check` instead.
///
/// # Errors
/// Reports the same ownership, initialization and resource errors as `check`.
pub fn verify<'a, S: BuildHasher>(
    types: &Store,
    definitions: &Definitions,
    derives: &std::collections::HashMap<ItemId, Declaration, S>,
    copies: &mut Copies,
    program: &'a Program,
) -> Result<Checked<'a>, Error> {
    visit(types, definitions, derives, copies, program, drop)
}
fn visit<'a, S: BuildHasher>(
    types: &Store,
    definitions: &Definitions,
    derives: &std::collections::HashMap<ItemId, Declaration, S>,
    copies: &mut Copies,
    program: &'a Program,
    mut record: impl FnMut(BodyFacts),
) -> Result<Checked<'a>, Error> {
    if let Some(pending) = &program.drops {
        return Err(Error {
            moved: None,
            node: pending.source,
            message: crate::body::drops::PENDING_MESSAGE,
        });
    }
    let mut pending = None;
    for body in &program.bodies {
        let facts = analyze_body(types, definitions, derives, copies, body)?;
        record(facts);
        if pending.is_none()
            && (body
                .values
                .iter()
                .any(|v| matches!(v.kind, Rvalue::Borrow { .. } | Rvalue::Reborrow { .. }))
                || body.projections.iter().any(|p| p.kind.is_dereference()))
        {
            pending = Some(body.source);
        }
    }
    if let Some(node) = pending {
        return Err(Error {
            moved: None,
            node: node.into(),
            message: "reference expression execution requires region and loan proofs",
        });
    }
    Ok(Checked { program })
}
/// Prove owned initialization/access facts for one body without granting an
/// executable token. Loan and lifetime checks consume these same typed facts.
///
/// # Errors
/// Rejects invalid moves, initialization, permissions and resource exhaustion.
pub fn analyze_body<S: BuildHasher>(
    types: &Store,
    definitions: &Definitions,
    derives: &std::collections::HashMap<ItemId, Declaration, S>,
    copies: &mut Copies,
    body: &Body,
) -> Result<BodyFacts, Error> {
    analyze_body_ordered(
        types,
        definitions,
        derives,
        &mut super::copy_view::CopyView::ordinary(copies),
        body,
        None,
    )
}
/// `analyze_body`, reusing a reverse-postorder walk already computed for it.
pub(crate) fn analyze_body_ordered<S: BuildHasher>(
    types: &Store,
    definitions: &Definitions,
    derives: &std::collections::HashMap<ItemId, Declaration, S>,
    copies: &mut super::copy_view::CopyView<'_>,
    body: &Body,
    order: Option<&super::order::Order>,
) -> Result<BodyFacts, Error> {
    if let Some(assembly) = &body.assembly {
        let error = |message| Error {
            moved: None,
            node: body.source.into(),
            message,
        };
        crate::body::assembly::validate(body).map_err(error)?;
        for ty in assembly
            .operands
            .iter()
            .flat_map(|operand| operand.register_types(body))
        {
            if !copies
                .demand(types, definitions, derives, ty)
                .map_err(error)?
            {
                return Err(error("assembly register operands must implement Copy"));
            }
        }
    }
    let mut facts = prepare(types, definitions, derives, copies, body, false)?;
    state::verify::<()>(body, &mut facts, types, None, order, None)?;
    guards::verify(body, &facts, types)?;
    Ok(facts)
}
fn prepare<S: BuildHasher>(
    types: &Store,
    definitions: &Definitions,
    derives: &std::collections::HashMap<ItemId, Declaration, S>,
    copies: &mut super::copy_view::CopyView<'_>,
    body: &Body,
    retain_initialization: bool,
) -> Result<BodyFacts, Error> {
    let error = |message| Error {
        moved: None,
        node: body.source.into(),
        message,
    };
    let mut uses = vec![Use::Other; body.values.len()];
    for (index, value) in body.values.iter().enumerate() {
        if let Rvalue::Read(place) = value.kind {
            uses[index] = if copies.state_read(types, body, place).map_err(error)?
                || copies
                    .demand(types, definitions, derives, value.ty)
                    .map_err(error)?
            {
                Use::Copy
            } else if copies.relocated_move(
                crate::body::ir::ValueId(
                    u32::try_from(index).map_err(|_| error("too many move values"))?,
                ),
                place,
            ) {
                Use::FrameMove
            } else {
                Use::Move
            };
        }
        if let Rvalue::Repeat { mode, .. } = value.kind {
            let (element, repeats) = match types.kind(value.ty) {
                Some(Kind::Array { element, length }) => (element, length > 1),
                Some(Kind::ArrayTerm { element, .. }) => (element, true),
                _ => return Err(error("repeat has no canonical array type")),
            };
            // A constant operand is evaluated independently for each element;
            // an ordinary value is evaluated once, including lengths zero/one.
            if repeats
                && mode == crate::body::ir::RepeatMode::Once
                && !copies
                    .demand(types, definitions, derives, element)
                    .map_err(error)?
            {
                return Err(error("repeated array element must implement Copy"));
            }
        }
    }
    let facts = BodyFacts {
        paths: Paths::build(body, types, retain_initialization).map_err(error)?,
        uses,
        reachable: Vec::new(),
    };
    Ok(facts)
}
impl BodyFacts {
    fn transfer(
        &self,
        body: &Body,
        state: &mut impl state::Mutations,
        action: Action,
    ) -> Result<(), &'static str> {
        match action {
            Action::FutureTake { target, .. } => {
                let path = &self.paths.entries[target.0 as usize];
                state.fill(path, true)?;
                state.written(path.start, true);
            }
            Action::FutureSave { source, .. } | Action::FutureAnchor { source, .. } => {
                state.fill(&self.paths.entries[source.0 as usize], false)?;
            }
            Action::FutureFlag { projection, flag } => {
                state.save_flag(self.flag_path(projection)?, flag)?;
            }
            Action::FutureHole {
                projection,
                kind,
                flag,
                ..
            } => {
                let path = self.flag_path(projection)?;
                match kind {
                    FrameVacancyKind::Vacant => state.fill(path, false)?,
                    FrameVacancyKind::MaybeShallow => state.conditional_shallow(
                        path,
                        flag.map(crate::body::ir::FrameFlagSlot::projection),
                    )?,
                }
            }
            Action::BindView { view, .. } => {
                let path = &self.paths.entries[view.0 as usize];
                state.fill(path, true)?;
                state.written(path.start, true);
            }
            Action::StorageLive(id) | Action::StorageDead(id) => {
                let path = &self.paths.entries[id.0 as usize];
                let initialized = matches!(action, Action::StorageLive(_))
                    && matches!(
                        body.locals[id.0 as usize].kind,
                        LocalKind::Parameter(_) | LocalKind::Variadic
                    );
                state.fill(path, initialized)?;
                state.written(path.start, initialized);
            }
            Action::StorageEnd { first, last } => {
                for local in body.storage_range(first, last) {
                    let path = &self.paths.entries[local?.0 as usize];
                    state.fill(path, false)?;
                    state.written(path.start, false);
                }
            }
            Action::Evaluate(id) => {
                if self.uses[id.0 as usize].moves()
                    && let Rvalue::Read(place) = body.values[id.0 as usize].kind
                {
                    let info = self.paths.place(place)?;
                    if !info.indexed
                        && info.access == Access::Owned
                        && !info.empty
                        && let Some(path) = info.path
                    {
                        state.fill(&self.paths.entries[path.0 as usize], false)?;
                    }
                }
                if let Some(path) = self.paths.temporaries.get(id) {
                    state.fill(&self.paths.entries[path.0 as usize], true)?;
                }
            }
            Action::Store { place, .. } => {
                let info = self.paths.place(place)?;
                if !info.indexed
                    && info.access == Access::Owned
                    && let Some(path) = info.path
                {
                    let path = &self.paths.entries[path.0 as usize];
                    state.fill(path, true)?;
                    if path.parent.is_none() {
                        state.written(path.start, true);
                    }
                }
            }
            Action::FutureDrop(_)
            | Action::FutureDropIf { .. }
            | Action::CheckInitialized(_)
            | Action::Mention(_)
            | Action::GuardStart(_)
            | Action::GuardUse(_)
            | Action::Project(_)
            | Action::Select { .. } => {}
        }
        Ok(())
    }
    fn inspect_suspension<I: initialization::Maybe>(
        &self,
        body: &Body,
        types: &Store,
        state: &mut State<I>,
        action: Action,
    ) -> Result<(), InspectionError> {
        match action {
            Action::FutureTake { projection, target } => {
                crate::body::coroutines::transfer(types, body, projection, target)?;
                let source = self.paths.place(Place::Projection(projection))?;
                if source.access != Access::Mutable {
                    return Err("future transfer requires its actual exclusive frame".into());
                }
                if let Some(path) = source.path
                    && !state.initialized(&self.paths.entries[path.0 as usize])?
                {
                    return Err("future transfer receiver may be uninitialized or moved".into());
                }
                let target = &self.paths.entries[target.0 as usize];
                if state.was_written(target.start) {
                    return Err("future transfer target was already initialized".into());
                }
            }
            Action::FutureAnchor { projection, source } => {
                crate::body::coroutines::transfer(types, body, projection, source)?;
                let root = &self.paths.entries[source.0 as usize];
                if !state.initialized(root)? {
                    return Err(
                        "pinned frame transfer requires its fully initialized original local"
                            .into(),
                    );
                }
            }
            Action::FutureSave { projection, source } => {
                crate::body::coroutines::transfer(types, body, projection, source)?;
                let target = self.paths.place(Place::Projection(projection))?;
                let root = &self.paths.entries[source.0 as usize];
                if target.access != Access::Mutable || !state.shallow(root.start) {
                    return Err(
                        "future partial save requires initialized backing and an exclusive frame"
                            .into(),
                    );
                }
            }
            Action::FutureFlag { projection, flag } => {
                crate::body::coroutines::flag_slot(types, body, flag)?;
                self.flag_path(projection)?;
            }
            Action::FutureHole {
                projection,
                target,
                flag,
                kind,
            } => {
                if let Some(flag) = flag {
                    if kind != FrameVacancyKind::MaybeShallow {
                        return Err("vacant frame field cannot restore a runtime flag".into());
                    }
                    crate::body::coroutines::flag_slot(types, body, flag.projection())?;
                }
                crate::body::coroutines::hole(body, projection, target)?;
                let info = self.paths.place(Place::Projection(projection))?;
                if info.access != Access::Owned || info.union || info.indexed || info.path.is_none()
                {
                    return Err("future vacancy requires its actual owned fixed move path".into());
                }
            }
            Action::FutureDrop(id) | Action::FutureDropIf { projection: id, .. } => {
                if let Action::FutureDropIf { flag, .. } = action {
                    crate::body::coroutines::flag_slot(types, body, flag)?;
                }
                crate::body::coroutines::cleanup_projection(types, body, id)?;
                let place = self.paths.place(Place::Projection(id))?;
                if place.access != Access::Mutable {
                    return Err("future cleanup requires its actual exclusive frame".into());
                }
            }
            _ => return Err("expected a generated suspension transfer".into()),
        }
        Ok(())
    }
    fn flag_path(&self, projection: ProjectionId) -> Result<&Path, &'static str> {
        let info = self.paths.place(Place::Projection(projection))?;
        if info.access != Access::Owned || info.union || info.indexed {
            return Err("future flag requires its actual owned fixed move path");
        }
        info.path
            .and_then(|id| self.paths.entries.get(id.0 as usize))
            .filter(|path| path.parent.is_some() && path.start < path.end)
            .ok_or("future flag lost its actual move path")
    }

    fn inspect<I: initialization::Maybe>(
        &self,
        body: &Body,
        types: &Store,
        state: &mut State<I>,
        action: Action,
    ) -> Result<(), InspectionError> {
        match action {
            Action::FutureTake { .. }
            | Action::FutureSave { .. }
            | Action::FutureAnchor { .. }
            | Action::FutureFlag { .. }
            | Action::FutureHole { .. }
            | Action::FutureDrop(_)
            | Action::FutureDropIf { .. } => {
                self.inspect_suspension(body, types, state, action)?;
            }
            Action::CheckInitialized(place) => {
                let info = self.paths.place(place)?;
                if let Some(path) = info.path
                    && !state.initialized(&self.paths.entries[path.0 as usize])?
                {
                    return Err("closure wildcard input may be uninitialized or moved".into());
                }
            }
            Action::GuardUse(id) => {
                let guard = body
                    .guards
                    .get(id.0 as usize)
                    .ok_or("missing guard use owner")?;
                for local in guard.views_start..guard.views_end {
                    let path = self
                        .paths
                        .entries
                        .get(local as usize)
                        .ok_or("invalid guard view")?;
                    if !state.initialized(path)? {
                        return Err("guard binding may be uninitialized at guard completion".into());
                    }
                }
            }
            Action::BindView { view, place } => {
                if !matches!(
                    body.locals.get(view.0 as usize).map(|l| l.kind),
                    Some(LocalKind::Guard(_))
                ) {
                    return Err("view binding requires an internal guard local".into());
                }
                let (path, shallow) = self.paths.guard_target(self.paths.place(place)?);
                if let Some(path) = path {
                    let path = &self.paths.entries[path.0 as usize];
                    let initialized = if shallow {
                        state.shallow(path.start)
                    } else {
                        state.initialized(path)?
                    };
                    if !initialized {
                        return Err("guard binding may be uninitialized or moved".into());
                    }
                }
            }
            Action::Evaluate(id) => self.inspect_value(body, types, state, id)?,
            Action::Project(id) | Action::Select { projection: id, .. } => {
                let projection = &body.projections[id.0 as usize];
                let info = if matches!(projection.kind, ProjectionKind::RawDereference { .. }) {
                    self.paths.place(projection.base)?
                } else {
                    self.paths.projections[id.0 as usize]
                };
                if (projection.kind.is_dereference()
                    || info.indexed
                    || info.access != Access::Owned)
                    && let Some(path) = info.path
                    && !state.initialized(&self.paths.entries[path.0 as usize])?
                {
                    return Err(if info.access == Access::Owned {
                        "indexed array may be uninitialized or moved"
                    } else {
                        "dereferenced pointer may be uninitialized or moved"
                    }
                    .into());
                }
            }
            Action::Store { place, .. } => self.inspect_store(body, state, place)?,
            _ => {}
        }
        Ok(())
    }
    fn inspect_value<I: initialization::Maybe>(
        &self,
        body: &Body,
        types: &Store,
        state: &mut State<I>,
        id: crate::body::ir::ValueId,
    ) -> Result<(), InspectionError> {
        let borrowing = match body.values[id.0 as usize].kind {
            Rvalue::Borrow { place, .. } | Rvalue::Address(place) => {
                let Some(Kind::Reference { mutable, .. } | Kind::Pointer { mutable, .. }) =
                    types.kind(body.values[id.0 as usize].ty)
                else {
                    return Err("borrow value has no reference type".into());
                };
                Some((place, mutable, false))
            }
            Rvalue::Reborrow { place, mutable } => {
                body.value_reborrow(types, id)?;
                Some((place, mutable, true))
            }
            _ => None,
        };
        if let Some((place, mutable, generic)) = borrowing {
            let info = self.paths.place(place)?;
            let (path, shallow) = self.paths.guard_target(info);
            if let Some(path) = path {
                let entry = &self.paths.entries[path.0 as usize];
                let initialized = if shallow {
                    state.shallow(entry.start)
                } else {
                    state.initialized(entry)?
                };
                if !initialized {
                    return Err(InspectionError::unavailable(
                        path,
                        "borrowed place may be uninitialized or moved",
                    ));
                }
            }
            let unique = generic
                || matches!(
                    body.values[id.0 as usize].kind,
                    Rvalue::Borrow {
                        kind: crate::body::ir::BorrowKind::UniqueImmutable,
                        ..
                    }
                );
            if unique && !mutable && !generic {
                return Err("unique capture requires an exclusive reference".into());
            }
            if mutable {
                self.mutable_borrow(body, info, unique)?;
            }
        }
        if let Rvalue::IsVariant { place, .. }
        | Rvalue::Length(place)
        | Rvalue::TextEquals { place, .. }
        | Rvalue::Validate(place) = body.values[id.0 as usize].kind
        {
            let info = self.paths.place(place)?;
            if let Some(path) = info.path
                && !state.initialized(&self.paths.entries[path.0 as usize])?
            {
                return Err(InspectionError::unavailable(
                    path,
                    "pattern input may be uninitialized or moved",
                ));
            }
        }
        if let Rvalue::Read(place) = body.values[id.0 as usize].kind {
            let info = self.paths.place(place)?;
            if (!info.empty || info.access != Access::Owned)
                && let Some(path) = info.path
                && !state.initialized(&self.paths.entries[path.0 as usize])?
            {
                return Err(InspectionError::unavailable(
                    path,
                    if self.uses[id.0 as usize] == Use::Copy {
                        "local may be uninitialized at this read"
                    } else {
                        "local may be uninitialized or moved at this read"
                    },
                ));
            }
            if self.uses[id.0 as usize].moves() && self.paths.view_root(body, info.path).is_some() {
                return Err("cannot move a non-Copy value out of a guard binding".into());
            }
            // Eligibility to move through a place still applies to an
            // empty subarray, even though it reads no initialization bits.
            let selection = self.uses[id.0 as usize];
            if info.access != Access::Owned
                && selection.moves()
                && !(selection == Use::FrameMove && info.access == Access::Mutable)
            {
                return Err("cannot move a non-Copy value out of a reference".into());
            }
            if info.path.is_none() && self.uses[id.0 as usize].moves() {
                return Err("cannot move a non-Copy value out of static storage".into());
            }
            if info.indexed && self.uses[id.0 as usize].moves() {
                return Err("cannot move a non-Copy value through array indexing".into());
            }
        }
        Ok(())
    }
    fn inspect_store<I: initialization::Maybe>(
        &self,
        body: &Body,
        state: &mut State<I>,
        place: Place,
    ) -> Result<(), &'static str> {
        let info = self.paths.place(place)?;
        if info.binding == paths::BindingAuthority::ImmutableCapture {
            return Err("cannot assign through an immutable captured binding");
        }
        if self.paths.view_root(body, info.path).is_some() {
            return Err("cannot assign through a guard binding");
        }
        if info.access != Access::Owned {
            if matches!(info.access, Access::Shared | Access::RawShared) {
                return Err("cannot assign through a shared reference");
            }
            return Ok(());
        }
        let Some(path) = info.path else {
            return Err("cannot assign to immutable static storage");
        };
        let path = &self.paths.entries[path.0 as usize];
        let projected = path.parent.is_some() || info.indexed || info.union;
        if let Root::Local(local) = path.root
            && !body.locals[local.0 as usize].mutable
        {
            if projected {
                return Err("cannot assign through an immutable local");
            }
            if state.was_written(path.start) {
                return Err("cannot assign twice to an immutable local");
            }
        }
        if let Some(parent) = path.parent
            && !state.shallow(self.paths.entries[parent.0 as usize].start)
        {
            return Err("cannot assign a field of an uninitialized or wholly moved value");
        }
        if info.indexed && !state.initialized(path)? {
            return Err("indexed array may be uninitialized or moved");
        }
        if info.union && !state.initialized(path)? {
            return Err("cannot assign a union field of an uninitialized or wholly moved value");
        }
        Ok(())
    }
    fn mutable_borrow(
        &self,
        body: &Body,
        info: paths::PlaceInfo,
        unique: bool,
    ) -> Result<(), &'static str> {
        if info.binding == paths::BindingAuthority::ImmutableCapture && !unique {
            return Err("cannot mutably borrow an immutable captured binding");
        }
        if self.paths.view_root(body, info.path).is_some() {
            return Err("cannot mutably borrow through a guard binding");
        }
        if matches!(info.access, Access::Shared | Access::RawShared)
            || (info.path.is_none()
                && !matches!(info.access, Access::RawMutable | Access::StaticMutable))
        {
            return Err("cannot mutably borrow shared or static storage");
        }
        if info.access == Access::Owned
            && let Some(path) = info.path
            && let Root::Local(local) = self.paths.entries[path.0 as usize].root
        {
            let local = &body.locals[local.0 as usize];
            // An unnamed parameter is owned input storage used by a pattern,
            // just like an rvalue temporary, rather than an immutable binding.
            let input = local.definition.is_none() && matches!(local.kind, LocalKind::Parameter(_));
            if !local.mutable && !input && !unique {
                return Err("cannot mutably borrow an immutable local");
            }
        }
        Ok(())
    }
}

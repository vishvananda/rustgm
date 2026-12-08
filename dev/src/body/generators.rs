//! Generated resumption entries run the checked body at its saved yield.
pub(crate) mod coordinates;
mod interface;
mod relocation;
use super::{
    coroutines::{YieldPoint, trap},
    ir::{
        Action, BinaryOperands, Block, BlockId, Body, Guard, Local, LocalId, LocalKind, Owner,
        Place, Projection, ProjectionId, ProjectionKind, Rvalue, ScalarId, Selection, Statement,
        Temporary, Terminator, Value, ValueId, ValueList, VariantId,
    },
    regions::Contract,
};
use crate::{
    lex::token::Punctuation,
    sema::{
        compiler_items::FutureGuards,
        dispatch::GeneratorMethod,
        model::{Declarations, Scalar},
        nested_outputs::ResumableBody,
    },
    types::{Kind, Primitive, Store, TypeId, instance::Instance},
};
use coordinates::{Inventory, Replay};
use interface::{Interface, Receiver};

const DORMANT: u32 = 0;
const EXHAUSTED: u32 = 1;
const RUNNING: u32 = 2;
const FIRST_YIELD: u32 = 3;

pub(crate) struct Permit {
    selected: GeneratorMethod,
    signature: TypeId,
    // Indexed in original value order. Only an ordinary owned source read
    // relocated to its exact frame slot can use the original move proof.
    reads: Box<[(ValueId, Place)]>,
    replay: Replay,
}
impl Permit {
    pub(crate) const fn instance(&self) -> Instance {
        self.selected.instance()
    }

    pub(crate) fn relocated_read(&self, id: ValueId, place: Place) -> bool {
        self.reads
            .binary_search_by_key(&id.0, |(value, _)| value.0)
            .is_ok_and(|index| self.reads[index].1 == place)
    }

    pub(crate) const fn replay(&self) -> &Replay {
        &self.replay
    }

    pub(crate) fn require_current(&self, types: &Store, body: &Body) -> Result<(), &'static str> {
        let Some(Kind::FunctionItem {
            item, signature, ..
        }) = types.kind(self.selected.instance().ty())
        else {
            return Err("generator entry lost its actual required method");
        };
        if body.instance != Some(self.selected.instance())
            || signature != self.signature
            || !matches!(body.owner, Owner::Function { definition, signature: public, .. }
                if definition.0 == item.0 && public == signature)
            || !body
                .locals
                .first()
                .is_some_and(|local| interface::receiver_matches(types, signature, local.ty))
        {
            return Err("generator entry changed its actual selected owner or receiver");
        }
        Ok(())
    }
}

pub(crate) struct Constructed {
    pub(crate) body: Body,
    pub(crate) contract: Contract,
    pub(crate) permit: Permit,
}

pub(crate) fn original<'a>(
    facts: &'a Declarations,
    body: &Body,
) -> Result<&'a ResumableBody, &'static str> {
    let Owner::GeneratorBody {
        definition,
        generator,
        signature,
    } = body.owner
    else {
        return Err("generated resumption requires its actual authored original");
    };
    let block = facts
        .generated_resumable(generator)
        .ok_or("generated resumption lost its checked body identity")?;
    if definition != block.owner
        || generator != block.result
        || signature != block.signature
        || body.instance.is_some()
        || body.const_context
        || body.result != block.returned()
        || body.source != block.origin
    {
        return Err("generated resumption changed its checked authored original");
    }
    Ok(block)
}

pub(crate) fn build(
    facts: &mut Declarations,
    selected: GeneratorMethod,
    (template, input): (&super::templates::Template, &Contract),
    (points, preserve_scopes): (&[YieldPoint], bool),
    guards: FutureGuards,
) -> Result<Constructed, String> {
    let block = facts.resumable_application(selected.generator())?;
    let specialized = super::instantiate::generator_application(facts, template, input, block)?;
    let (specialized, mut contract) = match specialized {
        Some(application) => (Some(application.body), application.contract),
        None => (None, input.clone()),
    };
    let original = specialized.as_ref().unwrap_or(&template.body);
    if contract.key != original.key()
        || contract.source != original.source
        || contract.universals != 0
        || !contract.parameters.is_empty()
        || contract.output.is_some()
        || contract.require_result_formation
    {
        return Err("generator next requires the actual closed original lifetime context".into());
    }
    let capture_count = block.captures(&facts.types)?.len();
    let initial = if block.initial_parameter {
        Some(LocalId(number(capture_count)?))
    } else {
        None
    };
    let interface = Interface::new(facts, selected, &block)?;
    let mut body = Body::original(interface.owner, original.source, interface.result);
    body.instance = Some(selected.instance());
    let source = body.root_site();
    body.storage = Some(super::storage::Facts::entry(source));
    let lexical = preserve_scopes
        .then(|| relocation::Relocation::new(facts, original, &mut body))
        .transpose()?;
    for (index, ty) in std::iter::once(interface.receiver.ty)
        .chain(interface.resume)
        .enumerate()
    {
        let index = number(index)?;
        body.locals.push(Local {
            scope: super::scopes::Id(0),
            storage_parent: index.checked_sub(1).map(LocalId),
            ty,
            kind: LocalKind::Parameter(index),
            definition: None,
            mutable: false,
            source,
        });
        facts.aggregates.prepare(&mut facts.types, ty)?;
    }
    facts.aggregates.prepare(&mut facts.types, body.result)?;
    let owned_result = super::drops::values::needs_output(facts, body.result)?;
    let places = Places::new(
        &facts.types,
        &mut body,
        original,
        points,
        selected,
        interface.receiver,
        (capture_count, initial, preserve_scopes),
    )?;
    let mut next = Entry {
        body,
        places,
        yielded: interface.yielded,
        complete: interface.complete,
        returned: interface.returned,
        resume: interface.resume,
        initial,
        lexical,
        owned_result,
        relocated_reads: Vec::new(),
    };
    next.copy_original(original)?;
    next.emit(facts, original, points, guards)?;
    let mut body = next.body;
    // Authored borrow and call operations retain the original region variables
    // and obligations. The generated frame receiver adds its own universal;
    // move/Copy decisions are recomputed for the relocated places.
    contract.key = body.key();
    contract.signature = Some(interface.execution);
    contract.universals = 1;
    contract.builtins = None;
    super::dispatch::resolve(facts, &mut body, &mut contract)?;
    let permit = frame_permit(
        facts,
        selected,
        interface.signature,
        next.relocated_reads,
        next.places.replay,
    )?;
    permit.require_current(&facts.types, &body)?;
    Ok(Constructed {
        body,
        contract,
        permit,
    })
}

fn frame_permit(
    facts: &Declarations,
    selected: GeneratorMethod,
    signature: TypeId,
    reads: Vec<(ValueId, Place)>,
    replay: Replay,
) -> Result<Permit, &'static str> {
    facts.charge_caller_inputs(
        reads.len(),
        crate::support::retained::vector(&reads).saturating_add(replay.retained_bytes()),
    )?;
    Ok(Permit {
        selected,
        signature,
        reads: reads.into_boxed_slice(),
        replay,
    })
}

struct Places {
    state: Place,
    state_type: TypeId,
    locals: Vec<Place>,
    first_source_projection: u32,
    fixed_sources: Vec<Option<FixedRoot>>,
    replay: Replay,
}

impl Places {
    fn new(
        types: &Store,
        body: &mut Body,
        original: &Body,
        points: &[YieldPoint],
        selected: GeneratorMethod,
        receiver: Receiver,
        (capture_count, initial, preserve_scopes): (usize, Option<LocalId>, bool),
    ) -> Result<Self, &'static str> {
        let shape = types.storage_head(selected.generator())?;
        let Some(Kind::Tuple(fields)) = types.kind(shape) else {
            return Err("generator next lost its sealed frame tuple");
        };
        let Some((&state_type, fields)) = types.list(fields).and_then(<[_]>::split_first) else {
            return Err("generator next lost its checked state field");
        };
        let mut pointer = Place::Local(LocalId(0));
        if let Some(field) = receiver.field {
            pointer = project(
                body,
                pointer,
                receiver.pointer,
                ProjectionKind::Field(Selection::Nominal(field)),
            )?;
        }
        let frame = project(
            body,
            pointer,
            receiver.subject,
            ProjectionKind::Dereference {
                region: receiver.region,
                mutable: true,
            },
        )?;
        let state = project(
            body,
            frame,
            state_type,
            ProjectionKind::Field(Selection::Tuple(0)),
        )?;
        let mut saved = vec![None; original.locals.len()];
        let mut slots = fields.iter().copied().enumerate();
        bind_captures(body, frame, original, capture_count, &mut saved, &mut slots)?;
        let inventory = Inventory::collect(original, points)?;
        for &place in points.iter().flat_map(|point| &point.live_after) {
            let Some(FixedRoot::Local(id)) = inventory.root(place) else {
                continue;
            };
            let local = original
                .locals
                .get(id.0 as usize)
                .ok_or("missing generator binding")?;
            if saved[id.0 as usize].is_some() {
                continue;
            }
            if local.ty == TypeId::UNIT {
                continue;
            }
            if !matches!(local.kind, LocalKind::Binding | LocalKind::Merge) && initial != Some(id) {
                return Err("generator next requires checked local storage");
            }
            saved[id.0 as usize] = Some(frame_slot(body, frame, local.ty, slots.next())?);
        }
        let (base, indexes) = inventory.bind_indexes(body, frame, &mut slots)?;
        if slots.next().is_some() {
            return Err("generator next lost the owner of a checked suspended field");
        }
        let locals: Vec<_> = original
            .locals
            .iter()
            .copied()
            .zip(saved)
            .enumerate()
            .map(|(index, (mut local, field))| {
                if initial.is_some_and(|id| id.0 as usize == index) {
                    local.kind = LocalKind::Binding;
                }
                field.map_or_else(|| stack_binding(types, body, local, preserve_scopes), Ok)
            })
            .collect::<Result<_, _>>()?;
        let replay = Replay::new(&inventory, original, indexes, base, |place| match place {
            Place::Local(id) => locals
                .get(id.0 as usize)
                .copied()
                .ok_or("missing generator array base"),
            Place::Static(_) => Ok(place),
            _ => Err("generator replay must start from checked root storage"),
        })?;
        Ok(Self {
            state,
            state_type,
            locals,
            first_source_projection: base,
            fixed_sources: inventory.fixed,
            replay,
        })
    }

    fn relocate(&self, place: Place) -> Result<Place, &'static str> {
        match place {
            Place::Local(id) => self
                .locals
                .get(id.0 as usize)
                .copied()
                .ok_or("generator next lost its checked local storage"),
            Place::Projection(id) => self.projection(id).map(Place::Projection),
            Place::Static(_) | Place::Temporary(_) => Ok(place),
        }
    }

    fn projection(&self, id: ProjectionId) -> Result<ProjectionId, &'static str> {
        id.0.checked_add(self.first_source_projection)
            .map(ProjectionId)
            .ok_or("generator next exceeded its projection capacity")
    }

    fn frame_owned(&self, place: Place) -> bool {
        // Static-relative places are not owned by the generator, nor are
        // places behind an authored pointer. A fixed field of a relocated
        // local still denotes that logical local's actual frame storage.
        let local = match place {
            Place::Local(id) => Some(id),
            Place::Projection(id) => match self.fixed_sources.get(id.0 as usize) {
                Some(Some(FixedRoot::Local(id))) => Some(*id),
                _ => None,
            },
            Place::Static(_) | Place::Temporary(_) => None,
        };
        local.is_some_and(|id| matches!(self.locals.get(id.0 as usize), Some(Place::Projection(_))))
    }

    fn eager(&self, id: ProjectionId) -> bool {
        id.0.checked_sub(self.first_source_projection)
            .is_none_or(|source| {
                self.fixed_sources
                    .get(source as usize)
                    .is_some_and(Option::is_some)
            })
    }
}

#[derive(Clone, Copy)]
pub(crate) enum FixedRoot {
    Local(LocalId),
    Static(crate::resolve::model::DefId),
}

/// Classify addresses that need neither an authored operation nor a saved
/// coordinate to be rebuilt. Earlier projections precede their users.
pub(crate) fn fixed_projection_roots(body: &Body) -> Result<Vec<Option<FixedRoot>>, &'static str> {
    let mut roots = Vec::with_capacity(body.projections.len());
    for projection in &body.projections {
        let base = projection_root(projection.base, &roots)?;
        roots.push(
            if matches!(
                projection.kind,
                ProjectionKind::Field(_)
                    | ProjectionKind::UnionField(_)
                    | ProjectionKind::CaptureBoundary { .. }
                    | ProjectionKind::ConstantIndex(_)
                    | ProjectionKind::Subarray { .. }
            ) {
                base
            } else {
                None
            },
        );
    }
    Ok(roots)
}

fn projection_root(
    place: Place,
    roots: &[Option<FixedRoot>],
) -> Result<Option<FixedRoot>, &'static str> {
    match place {
        Place::Local(id) => Ok(Some(FixedRoot::Local(id))),
        Place::Static(id) => Ok(Some(FixedRoot::Static(id))),
        Place::Projection(id) => roots
            .get(id.0 as usize)
            .copied()
            .ok_or("generator projection lost its earlier base"),
        Place::Temporary(_) => Ok(None),
    }
}

fn bind_captures(
    body: &mut Body,
    frame: Place,
    original: &Body,
    count: usize,
    saved: &mut [Option<Place>],
    slots: &mut impl Iterator<Item = (usize, TypeId)>,
) -> Result<(), &'static str> {
    let captures = original
        .locals
        .get(..count)
        .ok_or("generator lost its checked captures")?;
    for (index, (capture, saved)) in captures.iter().zip(saved).enumerate() {
        if capture.kind != LocalKind::Parameter(number(index)?) {
            return Err("generator next changed its checked capture order");
        }
        *saved = Some(frame_slot(body, frame, capture.ty, slots.next())?);
    }
    Ok(())
}

fn frame_slot(
    body: &mut Body,
    frame: Place,
    expected: TypeId,
    slot: Option<(usize, TypeId)>,
) -> Result<Place, &'static str> {
    let (index, ty) = slot.ok_or("generator next lost a checked frame field")?;
    if ty != expected {
        return Err("generator next changed the type of a checked frame field");
    }
    let field = number(index + 1)?;
    project(
        body,
        frame,
        ty,
        ProjectionKind::Field(Selection::Tuple(field)),
    )
}

// The authored body has already proved that the bindings need no cleanup.
// Each incoming state must still initialize its stack slots before reading them.
fn stack_binding(
    types: &Store,
    body: &mut Body,
    mut local: Local,
    preserve_scopes: bool,
) -> Result<Place, &'static str> {
    if !matches!(
        local.kind,
        LocalKind::Binding | LocalKind::Merge | LocalKind::Guard(_)
    ) || types.is_sized(local.ty) != Some(true)
    {
        return Err("generator next requires sized stack bindings");
    }
    let id = LocalId(number(body.locals.len())?);
    if !preserve_scopes {
        local.scope = super::scopes::Id(0);
    }
    local.storage_parent = id.0.checked_sub(1).map(LocalId);
    // The authored proof already checked each binding. A generated stack slot
    // can serve successive iterations of that binding in the same call.
    local.definition = None;
    local.mutable = !matches!(local.kind, LocalKind::Guard(_));
    body.locals.push(local);
    Ok(Place::Local(id))
}

/// Every jump enters the first segment of the original block. A suspension
/// enters the following segment of that same block through the state selector.
struct Segments {
    starts: Vec<BlockId>,
    resume: Vec<BlockId>,
}

impl Segments {
    fn new(blocks: usize, points: &[YieldPoint]) -> Result<Self, &'static str> {
        let mut next = points
            .len()
            .checked_add(4)
            .ok_or("generator block count overflow")?;
        let mut starts = Vec::with_capacity(blocks);
        let mut resume = Vec::with_capacity(points.len());
        let mut points = points.iter().peekable();
        for index in 0..blocks {
            let ordinal = BlockId(number(index)?);
            starts.push(BlockId(number(next)?));
            next += 1;
            while points.next_if(|site| site.block == ordinal).is_some() {
                resume.push(BlockId(number(next)?));
                next += 1;
            }
        }
        if points.next().is_some() {
            return Err("generator next lost a checked source block");
        }
        Ok(Self { starts, resume })
    }

    fn block(&self, id: BlockId) -> Result<BlockId, &'static str> {
        self.starts
            .get(id.0 as usize)
            .copied()
            .ok_or("generator next lost an authored successor")
    }
}

struct Entry {
    body: Body,
    places: Places,
    yielded: VariantId,
    complete: VariantId,
    returned: TypeId,
    resume: Option<TypeId>,
    initial: Option<LocalId>,
    lexical: Option<relocation::Relocation>,
    owned_result: bool,
    relocated_reads: Vec<(ValueId, Place)>,
}

impl Entry {
    fn copy_original(&mut self, original: &Body) -> Result<(), &'static str> {
        if original.assembly.is_some() {
            return Err("generator next requires checked relocation of assembly");
        }
        self.body.static_types.clone_from(&original.static_types);
        self.body
            .static_permissions
            .clone_from(&original.static_permissions);
        self.copy_guards(original)?;
        for projection in &original.projections {
            self.body.projections.push(Projection {
                base: self.places.relocate(projection.base)?,
                ..*projection
            });
        }
        self.body.scalars.clone_from(&original.scalars);
        self.body.arguments.clone_from(&original.arguments);
        for value in &original.values {
            let kind = match value.kind {
                Rvalue::Read(place) => {
                    let relocated = self.places.relocate(place)?;
                    if self.places.frame_owned(place) {
                        self.relocated_reads
                            .push((ValueId(number(self.body.values.len())?), relocated));
                    }
                    Rvalue::Read(relocated)
                }
                Rvalue::Borrow { place, kind } => Rvalue::Borrow {
                    place: self.places.relocate(place)?,
                    kind,
                },
                Rvalue::IsVariant { place, variant } => Rvalue::IsVariant {
                    place: self.places.relocate(place)?,
                    variant,
                },
                Rvalue::Validate(place) => Rvalue::Validate(self.places.relocate(place)?),
                Rvalue::Yield { .. } if Some(value.ty) == self.resume => {
                    Rvalue::Read(Place::Local(LocalId(1)))
                }
                Rvalue::Yield { .. } if value.ty == TypeId::UNIT => Rvalue::Unit,
                Rvalue::Unit
                | Rvalue::Scalar(_)
                | Rvalue::ConstArgument(_)
                | Rvalue::Unary { .. }
                | Rvalue::Binary { .. }
                | Rvalue::Cast { .. }
                | Rvalue::Constrain(_)
                | Rvalue::Aggregate { .. }
                | Rvalue::Function(_)
                | Rvalue::Reify(_)
                | Rvalue::Call { .. }
                | Rvalue::Generator { .. } => value.kind,
                _ => return Err("generator next requires relocation of an authored operation"),
            };
            self.body.values.push(Value { kind, ty: value.ty });
        }
        Ok(())
    }

    fn copy_guards(&mut self, original: &Body) -> Result<(), &'static str> {
        for &place in &original.guard_places {
            self.body.guard_places.push(self.places.relocate(place)?);
        }
        for &guard in &original.guards {
            let views = self
                .places
                .locals
                .get(guard.views_start as usize..guard.views_end as usize)
                .ok_or("generator guard lost its checked view range")?;
            let start = match views.first() {
                Some(Place::Local(id)) => id.0,
                None => 0,
                _ => return Err("generator guard cannot retain a view in its frame"),
            };
            let end = start
                .checked_add(number(views.len())?)
                .ok_or("generator guard ranges exceed local capacity")?;
            if !(start..end)
                .zip(views)
                .all(|(id, &place)| place == Place::Local(LocalId(id)))
            {
                return Err("generator guard views lost their contiguous stack range");
            }
            self.body.guards.push(Guard {
                views_start: start,
                views_end: end,
                ..guard
            });
        }
        Ok(())
    }

    fn emit(
        &mut self,
        facts: &Declarations,
        original: &Body,
        points: &[YieldPoint],
        guards: FutureGuards,
    ) -> Result<(), &'static str> {
        let segments = Segments::new(original.blocks.len(), points)?;
        self.dispatch(facts, &segments, guards)?;
        let mut deliveries = crate::support::hash::HashMap::default();
        let mut yields = points.iter().enumerate().peekable();
        let mut births = vec![Vec::new(); original.blocks.len()];
        if self.lexical.is_none() {
            for temporary in &original.temporaries {
                births
                    .get_mut(temporary.block.0 as usize)
                    .ok_or("generator temporary lost its original block")?
                    .push(temporary);
            }
        }
        for (index, block) in original.blocks.iter().enumerate() {
            let ordinal = BlockId(number(index)?);
            let mut births = births[index].iter().copied().peekable();
            let mut first = block.start;
            let mut resumed = None;
            while let Some((point, site)) = yields.next_if(|(_, site)| site.block == ordinal) {
                let start = self.segment_start(index, resumed)?;
                if site.statement < first || site.statement >= block.end {
                    return Err("generator next lost a checked yield location");
                }
                self.copy_statements(original, first..site.statement, &mut births)?;
                if let Some(lexical) = &mut self.lexical {
                    lexical.statement(site.statement, &self.body)?;
                }
                self.suspend(original, site, number(point)? + FIRST_YIELD)?;
                let returned = self.aggregate(self.yielded, Some(site.item))?;
                self.return_from(start, returned)?;
                first = site.statement + 1;
                resumed = Some(site.result);
            }
            let start = self.segment_start(index, resumed)?;
            let completed = if let Some((release, destination)) = self
                .lexical
                .as_ref()
                .and_then(|map| map.authored_return(ordinal))
            {
                let direct = destination == ordinal;
                let completed = self.prepare_owned_return(
                    original,
                    (ordinal, direct),
                    &mut first,
                    release,
                    &mut births,
                )?;
                if direct {
                    Some(completed)
                } else {
                    if deliveries.insert(destination, completed).is_some() {
                        return Err("coroutine cleanup has conflicting normal delivery paths");
                    }
                    None
                }
            } else {
                None
            };
            self.copy_statements(original, first..block.end, &mut births)?;
            if let Some(lexical) = &mut self.lexical {
                lexical.end(index, &self.body)?;
            }
            if births.next().is_some() {
                return Err("generator temporary lost its checked materialization point");
            }
            let completed = if let Some(output) = deliveries.remove(&ordinal) {
                self.set_state(EXHAUSTED)?;
                Some(output)
            } else {
                completed
            };
            self.complete_block(
                original,
                &segments,
                start,
                block.terminator,
                ordinal,
                completed,
            )?;
        }
        if !deliveries.is_empty() {
            return Err("coroutine cleanup lost the normal delivery of an owned result");
        }
        if let Some(lexical) = &self.lexical {
            lexical.finish(original, &mut self.body, &self.places, |id| {
                segments.block(id)
            })?;
        }
        Ok(())
    }

    fn prepare_owned_return<'a>(
        &mut self,
        original: &Body,
        (block, direct): (BlockId, bool),
        cursor: &mut u32,
        release: super::drops::values::Release,
        births: &mut std::iter::Peekable<impl Iterator<Item = &'a Temporary>>,
    ) -> Result<ValueId, &'static str> {
        use super::storage::Location;
        let Location::At { before, .. } = release.location else {
            return Err("generator lost its checked owned return point");
        };
        if before < *cursor || !self.owned_result || self.resume.is_none() {
            return Err("generator cannot transfer its actual owned return");
        }
        self.copy_statements(original, *cursor..before, births)?;
        let source = relocation::generated_point(&self.body)?;
        if direct {
            self.set_state(EXHAUSTED)?;
        }
        let completed = self.aggregate(self.complete, Some(release.value))?;
        super::drops::values::return_output(&mut self.body, completed, Some(release.exits_before))?;
        self.lexical
            .as_mut()
            .ok_or("generator lost its return relocation")?
            .finish_return(block, source, &self.body)?;
        *cursor = before;
        Ok(completed)
    }

    fn segment_start(
        &mut self,
        original: usize,
        resumed: Option<ValueId>,
    ) -> Result<u32, &'static str> {
        let start = self.start()?;
        if original == 0 || resumed.is_some() {
            self.set_state(RUNNING)?;
        }
        if original == 0
            && resumed.is_none()
            && let (Some(initial), Some(ty)) = (self.initial, self.resume)
        {
            let place = self.places.relocate(Place::Local(initial))?;
            let value = self.value(ty, Rvalue::Read(Place::Local(LocalId(1))))?;
            self.statement(Action::Evaluate(value));
            self.statement(Action::Store { place, value });
        }
        self.resume_value(resumed);
        Ok(start)
    }

    fn complete_block(
        &mut self,
        original: &Body,
        segments: &Segments,
        start: u32,
        source: Terminator,
        ordinal: BlockId,
        prepared: Option<ValueId>,
    ) -> Result<(), &'static str> {
        if let Some(prepared) = prepared {
            return super::build::finish_factory_block(&mut self.body, start, prepared);
        }
        let terminator = match source {
            Terminator::Return(result) => {
                if original
                    .values
                    .get(result.0 as usize)
                    .is_none_or(|value| value.ty != self.returned)
                {
                    return Err("resumption completion changed its checked return type");
                }
                self.set_state(EXHAUSTED)?;
                let payload = self.resume.map(|_| result);
                let completed = self.aggregate(self.complete, payload)?;
                return self.return_from(start, completed);
            }
            Terminator::Jump(target) => Terminator::Jump(segments.block(target)?),
            Terminator::FalseEdge { real, imaginary } => Terminator::FalseEdge {
                real: segments.block(real)?,
                imaginary: segments.block(imaginary)?,
            },
            Terminator::Branch { condition, yes, no } => Terminator::Branch {
                condition,
                yes: segments.block(yes)?,
                no: segments.block(no)?,
            },
            Terminator::Panic | Terminator::Unreachable | Terminator::Resume => source,
            Terminator::Unwind { normal, cleanup } => Terminator::Unwind {
                normal: segments.block(normal)?,
                cleanup: segments.block(cleanup)?,
            },
            Terminator::UnwindCleanup {
                normal,
                cleanup,
                before,
            } => Terminator::UnwindCleanup {
                normal: segments.block(normal)?,
                cleanup: segments.block(cleanup)?,
                before: self.cleanup_position(original, ordinal, before)?,
            },
        };
        self.block(start, terminator)
    }

    fn cleanup_position(
        &self,
        original: &Body,
        block: BlockId,
        before: u32,
    ) -> Result<u32, &'static str> {
        use super::storage::Location;
        let lexical = self
            .lexical
            .as_ref()
            .ok_or("generator next requires checked destructor cleanup edges")?;
        let Location::At { before, .. } =
            lexical.relocate(original, Location::At { block, before }, Ok)?
        else {
            return Err("generator cleanup statement moved to a CFG edge");
        };
        Ok(before)
    }

    fn resume_value(&mut self, resumed: Option<ValueId>) {
        if let Some(value) = resumed {
            self.statement(Action::Evaluate(value));
        }
    }

    fn dispatch(
        &mut self,
        facts: &Declarations,
        segments: &Segments,
        guards: FutureGuards,
    ) -> Result<(), &'static str> {
        let cases = number(segments.resume.len())?
            .checked_add(2)
            .ok_or("generator state count overflow")?;
        let dormant = segments.block(BlockId(0))?;
        let exhausted = BlockId(cases + 1);
        let stored = self.value(self.places.state_type, Rvalue::Read(self.places.state))?;
        let targets = [exhausted, dormant]
            .into_iter()
            .chain(segments.resume.iter().copied());
        let states = [EXHAUSTED, DORMANT].into_iter().chain(FIRST_YIELD..=cases);
        for (index, (state, target)) in states.zip(targets).enumerate() {
            let start = self.start()?;
            if index == 0 {
                self.entry_storage()?;
                for ordinal in 0..self.body.projections.len() {
                    let projection = ProjectionId(number(ordinal)?);
                    if self.places.eager(projection) {
                        self.statement(Action::Project(projection));
                    }
                }
                self.statement(Action::Evaluate(stored));
            }
            let expected = self.state_value(state)?;
            let condition = self.value(
                TypeId::primitive(Primitive::Bool),
                Rvalue::Binary {
                    operands: BinaryOperands::NotRequired,
                    operator: Punctuation::EqualEqual,
                    left: stored,
                    right: expected,
                },
            )?;
            self.statement(Action::Evaluate(condition));
            self.block(
                start,
                Terminator::Branch {
                    condition,
                    yes: target,
                    no: BlockId(number(index + 1)?),
                },
            )?;
        }
        if self.resume.is_some() {
            trap(facts, &mut self.body, guards.poisoned)?;
            return trap(facts, &mut self.body, guards.completed);
        }
        let start = self.start()?;
        self.block(start, Terminator::Panic)?;
        let none = self.aggregate(self.complete, None)?;
        self.return_from(start, none)
    }

    fn return_from(&mut self, start: u32, result: ValueId) -> Result<(), &'static str> {
        if self.owned_result {
            super::drops::values::return_output(&mut self.body, result, None)?;
        }
        super::build::finish_factory_block(&mut self.body, start, result)
    }

    fn entry_storage(&mut self) -> Result<(), &'static str> {
        if self.lexical.is_none() {
            for local in 0..self.body.locals.len() {
                self.statement(Action::StorageLive(LocalId(number(local)?)));
            }
        } else {
            let parameters = 1 + u32::from(self.resume.is_some());
            for local in 0..parameters {
                self.statement(Action::StorageLive(LocalId(local)));
            }
            if let Some(initial) = self.initial
                && let Place::Local(local) = self.places.relocate(Place::Local(initial))?
            {
                self.statement(Action::StorageLive(local));
            }
        }
        Ok(())
    }

    fn copy_statements<'a>(
        &mut self,
        original: &Body,
        range: std::ops::Range<u32>,
        births: &mut std::iter::Peekable<impl Iterator<Item = &'a Temporary>>,
    ) -> Result<(), &'static str> {
        let end = range.end;
        for before in range {
            self.materialize_temporaries(before, births)?;
            if let Some(lexical) = &mut self.lexical {
                lexical.statement(before, &self.body)?;
            }
            let source = original.statements[before as usize];
            let action = match source.action {
                Action::Evaluate(value)
                    if !matches!(original.values[value.0 as usize].kind, Rvalue::Yield { .. }) =>
                {
                    Action::Evaluate(value)
                }
                Action::Store { place, value } => Action::Store {
                    place: self.places.relocate(place)?,
                    value,
                },
                Action::Project(source) => {
                    let projection = self.places.projection(source)?;
                    if self.places.eager(projection) {
                        continue;
                    }
                    if let Some(place) = self.places.replay.slot(projection) {
                        let kind = original.projections[source.0 as usize].kind;
                        let ProjectionKind::Index { index, .. } = kind else {
                            return Err(
                                "generator replay requires its actual concrete array index",
                            );
                        };
                        self.body.statements.push(Statement {
                            source: original.statements[before as usize].source,
                            action: Action::Store {
                                place,
                                value: index,
                            },
                        });
                    }
                    Action::Project(projection)
                }
                Action::Select { projection, anchor } => Action::Select {
                    projection: self.places.projection(projection)?,
                    anchor: self.places.relocate(anchor)?,
                },
                Action::CheckInitialized(place) => {
                    Action::CheckInitialized(self.places.relocate(place)?)
                }
                Action::Mention(place) => Action::Mention(self.places.relocate(place)?),
                Action::GuardStart(_) | Action::GuardUse(_) => source.action,
                Action::BindView { view, place } => {
                    let Place::Local(view) = self.places.relocate(Place::Local(view))? else {
                        return Err("generator guard view is not stack-local");
                    };
                    Action::BindView {
                        view,
                        place: self.places.relocate(place)?,
                    }
                }
                Action::StorageLive(_) | Action::StorageDead(_) | Action::StorageEnd { .. } => {
                    self.scope_statement(original, source)?;
                    continue;
                }
                _ => return Err("generator next requires relocation of an authored statement"),
            };
            self.body.statements.push(Statement {
                source: source.source,
                action,
            });
        }
        self.materialize_temporaries(end, births)
    }

    fn scope_statement(&mut self, original: &Body, source: Statement) -> Result<(), &'static str> {
        let Some(lexical) = &mut self.lexical else {
            return Ok(());
        };
        let action = match source.action {
            Action::StorageLive(id) if Some(id) == self.initial => return Ok(()),
            Action::StorageLive(id) | Action::StorageDead(id) => {
                let Place::Local(local) = self.places.relocate(Place::Local(id))? else {
                    return Ok(());
                };
                if matches!(source.action, Action::StorageLive(_)) {
                    Action::StorageLive(local)
                } else {
                    Action::StorageDead(local)
                }
            }
            Action::StorageEnd { first, last } => {
                for id in original.storage_range(first, last) {
                    lexical.charge()?;
                    if let Place::Local(local) = self.places.relocate(Place::Local(id?))? {
                        self.body.statements.push(Statement {
                            action: Action::StorageDead(local),
                            ..source
                        });
                    }
                }
                return Ok(());
            }
            _ => return Err("generator storage relocation requires a lifetime statement"),
        };
        self.body.statements.push(Statement { action, ..source });
        Ok(())
    }

    fn materialize_temporaries<'a>(
        &mut self,
        before: u32,
        births: &mut std::iter::Peekable<impl Iterator<Item = &'a Temporary>>,
    ) -> Result<(), &'static str> {
        while let Some(source) = births.next_if(|temporary| temporary.before == before) {
            let storage = self
                .body
                .storage
                .as_ref()
                .ok_or("missing generator entry storage")?;
            // The original already proved lexical uses. Stack temporaries
            // have no continuation slot and this entry ends their storage
            // when returning, including on the suspension edge.
            self.body.temporaries.push(Temporary {
                block: BlockId(number(self.body.blocks.len())?),
                lifetime: super::scopes::Lifetime::Scope(super::scopes::Id(0)),
                before: self.start()?,
                exits_before: number(storage.exits.len())?,
                ..*source
            });
        }
        Ok(())
    }

    fn suspend(
        &mut self,
        original: &Body,
        point: &YieldPoint,
        state: u32,
    ) -> Result<(), &'static str> {
        if !matches!(original.statements[point.statement as usize].action,
            Action::Evaluate(id) if id == point.result)
            || !matches!(original.values[point.result.0 as usize].kind,
                Rvalue::Yield { value } if value == point.item)
        {
            return Err("generator next changed the source of its checked yield");
        }
        self.set_state(state)
    }

    fn aggregate(
        &mut self,
        variant: VariantId,
        item: Option<ValueId>,
    ) -> Result<ValueId, &'static str> {
        let start = number(self.body.arguments.len())?;
        self.body.arguments.extend(item);
        let fields = ValueList {
            start,
            end: number(self.body.arguments.len())?,
        };
        let value = self.value(
            self.body.result,
            Rvalue::Aggregate {
                variant: Some(variant),
                fields,
            },
        )?;
        self.statement(Action::Evaluate(value));
        Ok(value)
    }

    fn set_state(&mut self, state: u32) -> Result<(), &'static str> {
        let value = self.state_value(state)?;
        self.statement(Action::Store {
            place: self.places.state,
            value,
        });
        Ok(())
    }

    fn state_value(&mut self, state: u32) -> Result<ValueId, &'static str> {
        let scalar = ScalarId(number(self.body.scalars.len())?);
        self.body.scalars.push(Scalar::Integer(u128::from(state)));
        let value = self.value(self.places.state_type, Rvalue::Scalar(scalar))?;
        self.statement(Action::Evaluate(value));
        Ok(value)
    }

    fn start(&self) -> Result<u32, &'static str> {
        number(self.body.statements.len())
    }

    fn block(&mut self, start: u32, terminator: Terminator) -> Result<(), &'static str> {
        self.body.blocks.push(Block {
            start,
            end: self.start()?,
            source: self.body.root_site(),
            terminator,
        });
        Ok(())
    }

    fn statement(&mut self, action: Action) {
        self.body.statements.push(Statement {
            source: self.body.root_site(),
            action,
        });
    }

    fn value(&mut self, ty: TypeId, kind: Rvalue) -> Result<ValueId, &'static str> {
        let id = ValueId(number(self.body.values.len())?);
        self.body.values.push(Value { ty, kind });
        Ok(id)
    }
}

fn project(
    body: &mut Body,
    base: Place,
    ty: TypeId,
    kind: ProjectionKind,
) -> Result<Place, &'static str> {
    let id = ProjectionId(number(body.projections.len())?);
    body.projections.push(Projection { base, kind, ty });
    Ok(Place::Projection(id))
}

fn number(value: usize) -> Result<u32, &'static str> {
    u32::try_from(value).map_err(|_| "generator entry exceeded its indexed graph capacity")
}

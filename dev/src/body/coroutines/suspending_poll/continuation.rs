//! Source locations and values retained across an awaited child's pending polls.
use super::{CONTEXT, Emit, FRAME, Suspension, index};
use crate::{
    body::{
        ir::{
            Action, BlockId, Body, LocalId, Place, Projection, ProjectionId, ProjectionKind,
            Rvalue, Statement, ValueId,
        },
        storage::{End, Exit, Location},
    },
    sema::{
        coroutine_methods::Entry,
        members::{FieldId, Selection},
        model::Declarations,
    },
    types::Store,
};

pub(super) struct Slot {
    local: LocalId,
    projection: ProjectionId,
}

pub(super) struct Continuation {
    saved: Vec<Slot>,
    suffix: Vec<Statement>,
    exits: Vec<Exit>,
}

fn shift_local(local: LocalId, offset: u32) -> LocalId {
    LocalId(local.0 + offset)
}

pub(super) fn shift_action(action: Action, offset: u32) -> Result<Action, &'static str> {
    Ok(match action {
        Action::StorageLive(local) => Action::StorageLive(shift_local(local, offset)),
        Action::StorageDead(local) => Action::StorageDead(shift_local(local, offset)),
        Action::StorageEnd { first, last } => {
            Action::end_storage(shift_local(first, offset), shift_local(last, offset))
        }
        Action::Store {
            place: Place::Local(local),
            value,
        } => Action::Store {
            place: Place::Local(shift_local(local, offset)),
            value,
        },
        Action::Evaluate(_) => action,
        _ => return Err("suspending poll requires a straight-line local operation"),
    })
}

pub(super) fn split(
    types: &Store,
    body: &mut Body,
    suspension: Suspension,
    saved: &[Place],
    forwards: bool,
) -> Result<(Vec<Statement>, Option<Continuation>), &'static str> {
    let suffix_at = suspension.source_end as usize + 1;
    let source_length = index(body.statements.len())?;
    let storage = body
        .storage
        .as_mut()
        .ok_or("suspending poll lost its checked storage")?;
    let continuation = if forwards {
        storage.exits.clear();
        None
    } else {
        if storage.exits.iter().any(|exit| {
            !matches!(
                exit.location,
                Location::At { block: BlockId(0), before }
                    if (suspension.captures..=source_length).contains(&before)
            ) || !matches!(exit.end, End::Scopes(_))
        }) {
            return Err("suspending poll requires authored straight-line scope exits");
        }
        let suffix = body.statements.split_off(suffix_at);
        let exits = std::mem::take(&mut storage.exits);
        resume_locals(body, &suffix, suspension.live_locals);
        Some(Continuation {
            suffix,
            exits,
            saved: field_slots(types, body, suspension, saved)?,
        })
    };
    body.statements.truncate(suspension.source_end as usize);
    let prefix = body.statements.split_off(suspension.captures as usize);
    body.statements.clear();
    body.blocks.clear();
    Ok((prefix, continuation))
}

fn resume_locals(body: &mut Body, suffix: &[Statement], live: u32) {
    let resumed = live as usize + 2;
    body.locals.extend_from_within(2..resumed);
    body.locals[resumed..].rotate_right(live as usize);
    for local in &mut body.locals[resumed..] {
        if let Some(parent) = &mut local.storage_parent
            && *parent != CONTEXT
        {
            *parent = shift_local(*parent, live);
        }
    }
    for statement in suffix {
        if let Action::Evaluate(id) = statement.action {
            super::super::framing::offset_value_locals(&mut body.values[id.0 as usize].kind, live);
        }
    }
}

fn field_slots(
    types: &Store,
    body: &mut Body,
    suspension: Suspension,
    saved: &[Place],
) -> Result<Vec<Slot>, &'static str> {
    let mut slots = Vec::with_capacity(saved.len());
    for (offset, place) in saved.iter().enumerate() {
        let Place::Local(local) = *place else {
            return Err("suspending poll requires live values in scalar locals");
        };
        if local.0 >= suspension.live_locals {
            return Err("suspending poll changed the authored lifetime of a saved local");
        }
        let local = shift_local(local, 2);
        let ty = body.locals[local.0 as usize].ty;
        if !super::super::framing::native_scalar(types, ty) {
            return Err("suspending poll requires cleanup-free scalar saved locals");
        }
        let projection = ProjectionId(index(body.projections.len())?);
        let field = Projection {
            base: Place::Projection(FRAME),
            kind: ProjectionKind::FutureField(suspension.captures + 2 + index(offset)?),
            ty,
        };
        super::super::framing::field(types, body, &field)?;
        body.projections.push(field);
        slots.push(Slot { local, projection });
    }
    Ok(slots)
}

impl Continuation {
    pub(super) fn project(&self, emit: &mut Emit<'_>) {
        for slot in &self.saved {
            emit.statement(Action::Project(slot.projection));
        }
    }

    pub(super) fn save(
        &self,
        emit: &mut Emit<'_>,
        suspension: Suspension,
        prefix: u32,
    ) -> Result<(), &'static str> {
        for slot in &self.saved {
            let ty = emit.body.locals[slot.local.0 as usize].ty;
            let value = emit.value(ty, Rvalue::Read(Place::Local(slot.local)))?;
            emit.statement(Action::Store {
                place: Place::Projection(slot.projection),
                value,
            });
        }
        self.relocate(
            emit.body,
            suspension.captures,
            suspension.source_end + 1,
            BlockId(1),
            prefix,
        )
    }

    pub(super) fn resume(
        self,
        facts: &Declarations,
        emit: &mut Emit<'_>,
        suspension: Suspension,
        result: LocalId,
        entry: &Entry,
        returned: ValueId,
    ) -> Result<(), &'static str> {
        let offset = suspension.live_locals + 2;
        for local in (0..suspension.live_locals).map(|local| shift_local(LocalId(local), offset)) {
            emit.statement(Action::StorageLive(local));
        }
        for slot in &self.saved {
            emit.statement(Action::FutureTake {
                projection: slot.projection,
                target: shift_local(slot.local, suspension.live_locals),
            });
        }
        ready_payload(facts, emit, result, suspension.awaited, entry)?;
        let suffix = index(emit.body.statements.len())?;
        let start = suspension.source_end + 1;
        self.relocate(
            emit.body,
            start,
            start + index(self.suffix.len())? + 1,
            BlockId(5),
            suffix,
        )?;
        for mut statement in self.suffix {
            statement.action = shift_action(statement.action, offset)?;
            emit.body.statements.push(statement);
        }
        let fields = emit.arguments(&[suspension.completion])?;
        let output = emit.value(
            entry.result,
            Rvalue::Aggregate {
                variant: Some(entry.ready),
                fields,
            },
        )?;
        emit.state(returned);
        emit.finish(output)
    }

    fn relocate(
        &self,
        body: &mut Body,
        start: u32,
        end: u32,
        block: BlockId,
        destination: u32,
    ) -> Result<(), &'static str> {
        let exits = &mut body
            .storage
            .as_mut()
            .ok_or("suspending poll lost its scope exits")?
            .exits;
        for exit in &self.exits {
            let Location::At {
                block: BlockId(0),
                before,
            } = exit.location
            else {
                return Err("suspending poll requires its authored straight-line scope exits");
            };
            if !matches!(exit.end, End::Scopes(_)) {
                return Err("suspending poll requires lexical scope exits");
            }
            if (start..end).contains(&before) {
                exits.push(Exit {
                    location: Location::At {
                        block,
                        before: destination + (before - start),
                    },
                    end: exit.end,
                });
            }
        }
        Ok(())
    }
}

fn ready_payload(
    facts: &Declarations,
    emit: &mut Emit<'_>,
    result: LocalId,
    awaited: ValueId,
    entry: &Entry,
) -> Result<(), &'static str> {
    let field = facts
        .members
        .variants
        .get(entry.ready.0 as usize)
        .ok_or("suspension lost its actual Ready payload")?
        .start;
    let projection = ProjectionId(index(emit.body.projections.len())?);
    let output = &mut emit.body.values[awaited.0 as usize];
    emit.body.projections.push(Projection {
        base: Place::Local(result),
        kind: ProjectionKind::Field(Selection::Nominal(FieldId(field))),
        ty: output.ty,
    });
    output.kind = Rvalue::Read(Place::Projection(projection));
    emit.statement(Action::Project(projection));
    Ok(())
}

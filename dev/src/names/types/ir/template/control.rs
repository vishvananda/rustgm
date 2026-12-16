use super::{
    AggregateOp, BlockId, Decode, DereferenceUse, Encode, Instruction, Local, LocalId, LocalRole,
    Place, Projection, ProjectionId, ProjectionKind, Shape, SliceProjection, Terminator, ValueId,
    WireResult, Writer,
};
use crate::names::Kind;

impl Encode<'_> {
    pub(super) fn local(&mut self, local: &Local) -> WireResult<()> {
        self.ty(local.ty);
        self.row.byte(local.mutable.into());
        self.row.byte(local.assigned.into());
        write_optional(self.row, local.storage_parent.map(LocalId::index))?;
        match local.role {
            LocalRole::Parameter(index) => {
                self.row.byte(0);
                self.row.word(index);
            }
            LocalRole::Binding { initialized } => {
                self.row.byte(1);
                self.row.byte(initialized.into());
            }
            LocalRole::Merge => self.row.byte(2),
            LocalRole::PatternChoice => self.row.byte(3),
            LocalRole::Temporary(value) => {
                self.row.byte(4);
                write_optional(self.row, value.map(ValueId::index))?;
            }
            LocalRole::GuardView(id) => {
                self.row.byte(5);
                self.row.word(id - self.guard_indices[1]);
            }
        }
        Ok(())
    }

    pub(super) fn place(&mut self, place: Place) -> WireResult<()> {
        match place {
            Place::Local(local) => {
                self.row.byte(0);
                self.row.count(local.index())?;
            }
            Place::Projection(projection) => {
                self.row.byte(1);
                self.row.count(projection.index())?;
            }
            Place::Temporary(value) => {
                self.row.byte(2);
                self.row.count(value.index())?;
            }
            Place::Static(def) => {
                self.row.byte(3);
                self.item(def);
            }
        }
        Ok(())
    }

    pub(super) fn projection(&mut self, projection: &Projection) -> WireResult<()> {
        self.place(projection.base)?;
        self.ty(projection.ty);
        match projection.kind {
            ProjectionKind::Dereference {
                region,
                mutable,
                usage,
                raw,
                ..
            } => {
                self.row.byte(0);
                self.row.byte(mutable.into());
                self.row.byte(usage as u8);
                self.row.byte(raw.into());
                super::super::super::metadata::write_template_region(self.row, region)?;
            }
            ProjectionKind::OwnedDeref { owner } => {
                self.row.byte(7);
                self.ty(owner);
            }
            ProjectionKind::Field {
                owner,
                selection: AggregateOp::TupleField(field),
            } => {
                self.row.byte(1);
                self.ty(owner);
                self.row.word(field);
            }
            ProjectionKind::Field {
                owner,
                selection: AggregateOp::Field(field),
            } => {
                let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(owner) else {
                    return Err("invalid metadata field owner");
                };
                let first = self.typed.aggregates.variants(nominal)[0].fields.start;
                self.row.byte(6);
                self.ty(owner);
                self.row.word(field - first);
            }
            ProjectionKind::Index { array, index } => {
                self.row.byte(2);
                self.ty(array);
                self.row.count(index.index())?;
            }
            ProjectionKind::Elements { array, first }
            | ProjectionKind::Subarray { array, first } => {
                self.row.byte(
                    if matches!(projection.kind, ProjectionKind::Elements { .. }) {
                        3
                    } else {
                        4
                    },
                );
                self.ty(array);
                self.row.word(first[0]);
                self.row.word(first[1]);
            }
            ProjectionKind::Slice(slice) => {
                self.row.byte(5);
                match slice {
                    SliceProjection::Index(index) => {
                        self.row.byte(0);
                        self.row.word(index);
                    }
                    SliceProjection::FromEnd(index, length)
                    | SliceProjection::Subslice(index, length) => {
                        self.row
                            .byte(if matches!(slice, SliceProjection::FromEnd(..)) {
                                1
                            } else {
                                2
                            });
                        self.row.word(index);
                        self.row.word(length);
                    }
                    SliceProjection::Range(start, end) => {
                        self.row.byte(3);
                        self.row.count(start.index())?;
                        self.row.count(end.index())?;
                    }
                }
            }
            ProjectionKind::Field { .. } => {
                return Err("nominal projection is outside the metadata body profile");
            }
        }
        Ok(())
    }

    pub(super) fn terminator(&mut self, terminator: &Terminator) -> WireResult<()> {
        match *terminator {
            Terminator::Yield(value, next) if self.resumable => {
                self.row.byte(11);
                self.row.count(value.index())?;
                self.row.count(next.index())?;
            }
            Terminator::Yield(..) => return Err("suspension requires a portable frame"),
            Terminator::Jump(block) => {
                self.row.byte(0);
                self.row.count(block.index())?;
            }
            Terminator::Branch(value, yes, no) => {
                self.row.byte(1);
                self.row.count(value.index())?;
                self.row.count(yes.index())?;
                self.row.count(no.index())?;
            }
            Terminator::FalseEdge(yes, no) => {
                self.row.byte(2);
                self.row.count(yes.index())?;
                self.row.count(no.index())?;
            }
            Terminator::Return(value) => {
                self.row.byte(3);
                self.row.count(value.index())?;
            }
            Terminator::Abort => self.row.byte(4),
            Terminator::Unreachable => self.row.byte(5),
            Terminator::Invoke(value, normal, cleanup) => {
                self.row.byte(6);
                self.row.count(value.index())?;
                self.row.count(normal.index())?;
                self.row.count(cleanup.index())?;
            }
            Terminator::Resume => self.row.byte(7),
            Terminator::DropScope(normal, cleanup) => {
                self.row.byte(8);
                self.row.count(normal.index())?;
                self.row.count(cleanup.index())?;
            }
            Terminator::TerminateUnwind => self.row.byte(9),
            Terminator::CheckBounds(projection, normal, cleanup) => {
                self.row.byte(10);
                self.row.count(projection.index())?;
                self.row.count(normal.index())?;
                self.row.count(cleanup.index())?;
            }
        }
        Ok(())
    }

    pub(super) fn statement(&mut self, instruction: Instruction) -> WireResult<()> {
        match instruction {
            Instruction::Live(local)
            | Instruction::Dead(local)
            | Instruction::TransferTemporary(local)
            | Instruction::RequireDestruction(local) => {
                self.row.byte(match instruction {
                    Instruction::Live(_) => 0,
                    Instruction::Dead(_) => 1,
                    Instruction::TransferTemporary(_) => 2,
                    _ => 3,
                });
                self.row.count(local.index())?;
            }
            Instruction::EndStorage { first, last } => {
                self.row.byte(4);
                self.row.count(first.index())?;
                self.row.count(last.index())?;
            }
            Instruction::Store(place, value) => {
                self.row.byte(5);
                self.place(place)?;
                self.row.count(value.index())?;
            }
            Instruction::Project(projection) | Instruction::Select(projection) => {
                self.row
                    .byte(if matches!(instruction, Instruction::Project(_)) {
                        6
                    } else {
                        7
                    });
                self.row.count(projection.index())?;
            }
            Instruction::Probe(place)
            | Instruction::ProbeValue(place)
            | Instruction::Mention(place)
            | Instruction::Validate(place)
            | Instruction::CaptureInput(place) => {
                self.row.byte(match instruction {
                    Instruction::Probe(_) => 8,
                    Instruction::ProbeValue(_) => 19,
                    Instruction::Mention(_) => 9,
                    Instruction::Validate(_) => 10,
                    _ => 11,
                });
                self.place(place)?;
            }
            Instruction::Eval(value)
            | Instruction::EndTemporary(value)
            | Instruction::EndBorrowedTemporary(value) => {
                self.row.byte(match instruction {
                    Instruction::Eval(_) => 12,
                    Instruction::EndTemporary(_) => 13,
                    _ => 14,
                });
                self.row.count(value.index())?;
            }
            Instruction::GuardStart(id) | Instruction::GuardEnd(id) => {
                self.row
                    .byte(if matches!(instruction, Instruction::GuardStart(_)) {
                        15
                    } else {
                        16
                    });
                self.row.word(id - self.guard_indices[0]);
            }
            Instruction::GuardUse(id) => {
                self.row.byte(17);
                self.row.word(id - self.guard_indices[1]);
            }
            Instruction::BindView(local, place) => {
                self.row.byte(18);
                self.row.count(local.index())?;
                self.place(place)?;
            }
            _ => return Err("instruction is outside the metadata body profile"),
        }
        Ok(())
    }
}

impl Decode<'_, '_, '_> {
    pub(super) fn local(&mut self) -> WireResult<Local> {
        let ty = self.ty()?;
        let mutable = self.input.row.boolean()?;
        let assigned = self.input.row.boolean()?;
        let storage_parent = self.optional(self.bounds.locals)?.map(LocalId::new);
        let role = match self.input.row.byte()? {
            0 => {
                let index = self.input.row.word()?;
                if (index as usize) >= self.bounds.parameters
                    && !(self.resumable
                        && index == super::super::build::resumable::RESUME_PARAMETER)
                {
                    return Err("metadata parameter index out of bounds");
                }
                LocalRole::Parameter(index)
            }
            1 => LocalRole::Binding {
                initialized: self.input.row.boolean()?,
            },
            2 => LocalRole::Merge,
            3 => LocalRole::PatternChoice,
            4 => LocalRole::Temporary(self.optional(self.bounds.values)?.map(ValueId::new)),
            5 => LocalRole::GuardView(self.guard_index(1)?),
            _ => return Err("invalid metadata local role"),
        };
        Ok(Local {
            ty,
            def: None,
            source: self.input.source.node,
            storage_parent,
            role,
            mutable,
            assigned,
        })
    }

    fn optional(&mut self, bound: usize) -> WireResult<Option<usize>> {
        if self.input.row.boolean()? {
            Ok(Some(self.index(bound)?))
        } else {
            Ok(None)
        }
    }

    pub(super) fn place(&mut self, projections: usize) -> WireResult<Place> {
        match self.input.row.byte()? {
            0 => Ok(Place::Local(self.local_id()?)),
            1 => Ok(Place::Projection(ProjectionId::new(
                self.index(projections)?,
            ))),
            2 => Ok(Place::Temporary(self.value_id()?)),
            3 => {
                let def = self.item()?;
                if self.item_kind(def) != Kind::Static {
                    return Err("invalid metadata static place");
                }
                Ok(Place::Static(def))
            }
            _ => Err("invalid metadata place tag"),
        }
    }

    pub(super) fn projection(&mut self, index: usize) -> WireResult<Projection> {
        let base = self.place(index)?;
        let ty = self.ty()?;
        let kind = match self.input.row.byte()? {
            0 => ProjectionKind::Dereference {
                mutable: self.input.row.boolean()?,
                usage: match self.input.row.byte()? {
                    0 => DereferenceUse::Place,
                    1 => DereferenceUse::CastAddress,
                    2 => DereferenceUse::SelectedVariant,
                    3 => DereferenceUse::Wildcard,
                    _ => return Err("invalid metadata dereference use"),
                },
                raw: self.input.row.boolean()?,
                region: super::super::super::metadata::read_template_region(&mut self.input.row)?,
            },
            1 => {
                let owner = self.ty()?;
                let selection = AggregateOp::TupleField(self.input.row.word()?);
                ProjectionKind::Field { owner, selection }
            }
            2 => ProjectionKind::Index {
                array: self.ty()?,
                index: self.value_id()?,
            },
            tag @ (3 | 4) => {
                let array = self.ty()?;
                let first = [self.input.row.word()?, self.input.row.word()?];
                if tag == 3 {
                    ProjectionKind::Elements { array, first }
                } else {
                    ProjectionKind::Subarray { array, first }
                }
            }
            5 => ProjectionKind::Slice(match self.input.row.byte()? {
                0 => SliceProjection::Index(self.input.row.word()?),
                1 => SliceProjection::FromEnd(self.input.row.word()?, self.input.row.word()?),
                2 => SliceProjection::Subslice(self.input.row.word()?, self.input.row.word()?),
                3 => SliceProjection::Range(self.value_id()?, self.value_id()?),
                _ => return Err("invalid metadata slice projection"),
            }),
            6 => ProjectionKind::Field {
                owner: self.ty()?,
                selection: AggregateOp::Field(self.input.row.word()?),
            },
            7 => ProjectionKind::OwnedDeref { owner: self.ty()? },
            _ => return Err("invalid metadata projection"),
        };
        Ok(Projection { base, ty, kind })
    }

    fn block(&mut self) -> WireResult<BlockId> {
        Ok(BlockId::new(self.index(self.bounds.blocks)?))
    }

    pub(super) fn terminator(&mut self) -> WireResult<Terminator> {
        match self.input.row.byte()? {
            0 => Ok(Terminator::Jump(self.block()?)),
            1 => Ok(Terminator::Branch(
                self.value_id()?,
                self.block()?,
                self.block()?,
            )),
            2 => Ok(Terminator::FalseEdge(self.block()?, self.block()?)),
            3 => Ok(Terminator::Return(self.value_id()?)),
            4 => Ok(Terminator::Abort),
            5 => Ok(Terminator::Unreachable),
            6 => Ok(Terminator::Invoke(
                self.value_id()?,
                self.block()?,
                self.block()?,
            )),
            7 => Ok(Terminator::Resume),
            8 => Ok(Terminator::DropScope(self.block()?, self.block()?)),
            9 => Ok(Terminator::TerminateUnwind),
            10 => Ok(Terminator::CheckBounds(
                ProjectionId::new(self.index(self.bounds.projections)?),
                self.block()?,
                self.block()?,
            )),
            11 if self.resumable => Ok(Terminator::Yield(self.value_id()?, self.block()?)),
            _ => Err("invalid metadata terminator"),
        }
    }

    pub(super) fn statement(&mut self) -> WireResult<Instruction> {
        let tag = self.input.row.byte()?;
        let projections = self.bounds.projections;
        Ok(match tag {
            0 => Instruction::Live(self.local_id()?),
            1 => Instruction::Dead(self.local_id()?),
            2 => Instruction::TransferTemporary(self.local_id()?),
            3 => Instruction::RequireDestruction(self.local_id()?),
            4 => Instruction::EndStorage {
                first: self.local_id()?,
                last: self.local_id()?,
            },
            5 => Instruction::Store(self.place(projections)?, self.value_id()?),
            6 => Instruction::Project(ProjectionId::new(self.index(projections)?)),
            7 => {
                self.guard_references[2] += 1;
                Instruction::Select(ProjectionId::new(self.index(projections)?))
            }
            8 => Instruction::Probe(self.place(projections)?),
            9 => Instruction::Mention(self.place(projections)?),
            10 => Instruction::Validate(self.place(projections)?),
            11 => Instruction::CaptureInput(self.place(projections)?),
            12 => Instruction::Eval(self.value_id()?),
            13 => Instruction::EndTemporary(self.value_id()?),
            14 => Instruction::EndBorrowedTemporary(self.value_id()?),
            15 => Instruction::GuardStart(self.guard_index(0)?),
            16 => Instruction::GuardEnd(self.guard_index(0)?),
            17 => Instruction::GuardUse(self.guard_index(1)?),
            18 => {
                self.guard_references[1] = self.guard_references[1].max(1);
                Instruction::BindView(self.local_id()?, self.place(projections)?)
            }
            19 => Instruction::ProbeValue(self.place(projections)?),
            _ => return Err("invalid metadata statement"),
        })
    }
}

fn write_optional(out: &mut Writer, index: Option<usize>) -> WireResult<()> {
    out.byte(index.is_some().into());
    if let Some(index) = index {
        out.count(index)?;
    }
    Ok(())
}

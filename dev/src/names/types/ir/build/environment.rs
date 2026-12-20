use super::{
    AggregateOp, Body, BorrowKind, Builder, Instruction, LocalRole, NodeId, PatternId, Place,
    ProjectionKind, Rvalue, Shape, Task, TypeId, ValueId,
};
use crate::names::types::ClosureId;
use crate::names::types::body::closure::{AdjustmentPath, CaptureProjection, Environment};
use crate::names::types::ir::build::BuildResult;
use crate::source::{Missing, output_index};

impl<'a> Builder<'a> {
    pub(super) fn borrow_place(&mut self, source: NodeId, kind: BorrowKind) -> BuildResult<()> {
        let place = self.place.ok_or(Missing("lowered place"))?;
        let kind = match kind {
            BorrowKind::Shared if self.borrowed_capture_place(place) => {
                BorrowKind::SharedCapturedPlace
            }
            BorrowKind::Mutable if self.borrowed_capture_place(place) => {
                BorrowKind::MutableCapturedPlace
            }
            _ => kind,
        };
        self.eval(source, self.ty(source), Rvalue::Borrow(place, kind));
        Ok(())
    }

    fn borrowed_capture_place(&self, mut place: Place) -> bool {
        if self.capture_projection_end == 0 {
            return false;
        }
        let mut boundary = false;
        while let Place::Projection(id) = place {
            let projection = self.model.projection(&self.body, id);
            if id.index() < self.capture_projection_end {
                return matches!(projection.kind, ProjectionKind::Dereference { .. })
                    && (boundary || self.place == Some(place));
            }
            let ProjectionKind::Field { owner, .. } = projection.kind else {
                return false;
            };
            if let Shape::Aggregate(_, nominal, ..) = self.typed.types.get(owner) {
                let nominal = &self.typed.aggregates.nominals[nominal as usize];
                boundary |= nominal.is_union || nominal.repr.packed != 0;
            }
            place = projection.base;
        }
        false
    }

    pub(super) fn capture_receiver(&mut self, signature: TypeId) -> BuildResult<u32> {
        self.capture_frame_receiver(signature, false)
    }

    pub(super) fn capture_frame_receiver(
        &mut self,
        signature: TypeId,
        consuming: bool,
    ) -> BuildResult<u32> {
        let Some(id) = ClosureId::from_symbol(self.body.def, self.typed.closure_count) else {
            return Ok(0);
        };
        let Some(env) = self.typed.environment(id) else {
            return Ok(0);
        };
        self.environment = Some(env);
        self.body.record(Body::CAPTURE_RECEIVER, true);
        let Shape::Function { parameters, .. } = self.typed.types.get(signature) else {
            unreachable!()
        };
        let mut ty = self.typed.types.lists.get(parameters)[0];
        if consuming && let Shape::Reference(_, _, tuple) = self.typed.types.get(ty) {
            ty = tuple;
        }
        let source = self.body.source.node;
        let local = self.local(source, ty, None, LocalRole::Parameter(0));
        self.model.locals[self.body.locals.first() + local.index()].mutable = true;
        let receiver = Place::Local(local);
        let (tuple, base) = match self.typed.types.get(ty) {
            Shape::Reference(_, _, tuple) => (tuple, self.project(source, receiver, ty)),
            Shape::Tuple(_) => (ty, receiver),
            _ => unreachable!(),
        };
        let Shape::Tuple(fields) = self.typed.types.get(tuple) else {
            unreachable!()
        };
        for (slot, (&ty, field)) in self
            .typed
            .types
            .lists
            .get(fields)
            .iter()
            .zip(&env.fields)
            .enumerate()
        {
            let selection = AggregateOp::TupleField(output_index(slot)?);
            let place = self.new_projection(
                source,
                base,
                ty,
                ProjectionKind::Field {
                    owner: tuple,
                    selection,
                },
            );
            self.bind_capture(source, place, ty, field.owned);
        }
        // These projections read only the hidden receiver and its stored
        // pointers. Their addresses dominate every source use.
        self.capture_projection_end = self.model.projections.len() - self.body.projections.first();
        Ok(1)
    }

    pub(super) fn bind_capture(&mut self, source: NodeId, place: Place, ty: TypeId, owned: bool) {
        let address = if owned {
            (place, ty)
        } else {
            let Shape::Reference(_, _, referent) = self.typed.types.get(ty) else {
                unreachable!()
            };
            (self.project(source, place, ty), referent)
        };
        self.scratch.capture_places.push(address);
    }

    pub(super) fn captured_place(&self, source: NodeId) -> Option<Place> {
        let env = self.environment?;
        let slot = env.access(self.body.source.child(self.pattern(source)))?;
        Some(self.scratch.capture_places[slot as usize].0)
    }

    pub(super) fn captured_pattern_place(&self, pattern: PatternId) -> Option<Place> {
        let slot = self.environment?.pattern_slot(pattern)?;
        Some(self.scratch.capture_places[slot as usize].0)
    }

    pub(super) fn eval_pattern_subject(&mut self, source: NodeId) {
        if self.elides_capture_place(source)
            && !self
                .environment
                .is_some_and(|env| env.evaluates_pattern_subject(self.body.source.child(source)))
        {
            // Pattern decisions and bindings select their own environment places.
            self.place = None;
        } else {
            self.push(Task::EvalPlace(source));
        }
    }

    pub(super) fn elides_capture_place(&self, source: NodeId) -> bool {
        self.typed
            .closure_mentions
            .as_ref()
            .is_some_and(|mentions| mentions.elides_place(self.body.source.child(source)))
    }

    pub(super) fn captured_update_fields(&self, source: NodeId) -> Option<&'a [(u32, u32)]> {
        self.environment?
            .update_slots(self.body.source.child(source))
    }

    pub(super) fn read_captured_update_fields(&mut self, source: NodeId, owner: TypeId) -> bool {
        let Some(fields) = self.captured_update_fields(source) else {
            return false;
        };
        for &(field, slot) in fields {
            let place = self.scratch.capture_places[slot as usize].0;
            let value = self.read(
                source,
                self.typed.aggregates.field_type(owner, field),
                place,
            );
            self.scratch.fields.push((field, value));
        }
        true
    }

    pub(super) fn captured_adjustment(
        &self,
        source: NodeId,
        kind: AdjustmentPath,
    ) -> Option<(Place, TypeId, u32)> {
        let env = self.environment?;
        let (slot, count) = env.adjusted(self.body.source.child(source), kind)?;
        let (place, ty) = self.scratch.capture_places[slot as usize];
        Some((place, ty, count))
    }

    pub(super) fn captured_mentions(&mut self, source: NodeId) -> BuildResult<()> {
        let Some(env) = self.environment else {
            return Ok(());
        };
        let site = self.body.source.child(source);
        let Some(mentions) = env.mentions.get(&site) else {
            return Ok(());
        };
        let storage = self
            .typed
            .closure_mentions
            .as_ref()
            .ok_or(Missing("closure mentions"))?;
        for (slot, fields) in mentions {
            let (mut place, mut ty) = self.scratch.capture_places[*slot as usize];
            for &selection in storage.stored_fields(fields.clone()) {
                let owner = ty;
                ty = match selection {
                    AggregateOp::Field(field) => self.typed.aggregates.field_type(owner, field),
                    AggregateOp::TupleField(index) => {
                        let Shape::Tuple(fields) = self.typed.types.get(owner) else {
                            unreachable!()
                        };
                        self.typed.types.lists.get(fields)[index as usize]
                    }
                    AggregateOp::Constructor(_) => unreachable!(),
                };
                place = self.new_projection(
                    source,
                    place,
                    ty,
                    ProjectionKind::Field { owner, selection },
                );
            }
            self.emit(source, Instruction::CaptureInput(place));
        }
        Ok(())
    }

    fn capture_formation(&mut self, source: NodeId, slot: u32) -> Option<(Place, TypeId, usize)> {
        let env = self.environment?;
        let &(parent, suffix) = env
            .formations
            .get(&(self.body.source.child(source), slot))?;
        let (place, ty) = self.scratch.capture_places[parent as usize];
        Some((place, ty, suffix))
    }

    fn capture_input(
        &mut self,
        source: NodeId,
        environment: &Environment,
        index: usize,
    ) -> BuildResult<(Place, TypeId)> {
        let field = &environment.fields[index];
        let path = environment.path(field);
        let (mut place, mut owner, suffix) =
            match self.capture_formation(source, output_index(index)?) {
                Some(captured) => captured,
                None => (
                    self.place(source, field.root)?,
                    self.specialize(field.root_ty),
                    path.len(),
                ),
            };
        for &(selection, ty) in &path[path.len() - suffix..] {
            let ty = self.specialize(ty);
            place = match selection {
                CaptureProjection::Field(selection) => self.new_projection(
                    source,
                    place,
                    ty,
                    ProjectionKind::Field { owner, selection },
                ),
                CaptureProjection::Dereference => self.project(source, place, owner),
                CaptureProjection::OwnedBox => {
                    self.new_projection(source, place, ty, ProjectionKind::OwnedDeref { owner })
                }
            };
            owner = ty;
        }
        Ok((place, self.specialize(field.storage)))
    }

    pub(super) fn capture_value(
        &mut self,
        source: NodeId,
        env: &Environment,
        index: usize,
    ) -> BuildResult<(ValueId, TypeId)> {
        let field = &env.fields[index];
        let (place, storage) = self.capture_input(source, env, index)?;
        let capture = if field.owned {
            self.read(source, storage, place)
        } else {
            let Shape::Reference(mutable, _, _) = self.typed.types.get(storage) else {
                unreachable!()
            };
            let borrow = if field.unique() {
                BorrowKind::UniqueCapture
            } else if mutable && field.dereferenced {
                BorrowKind::MutableCapture
            } else {
                BorrowKind::new(mutable)
            };
            self.eval(source, storage, Rvalue::Borrow(place, borrow))
        };
        Ok((capture, storage))
    }

    pub(super) fn form_closure(&mut self, source: NodeId) -> BuildResult<()> {
        self.closure_mentions(source)?;
        self.captured_mentions(source)?;
        let ty = self.ty(source);
        let Shape::Closure(id, _, _, _) = self.typed.types.get(ty) else {
            unreachable!()
        };
        let Some(env) = self.typed.environment(id) else {
            self.eval(source, ty, Rvalue::Unit);
            return Ok(());
        };
        let first = self.scratch.fields.len();
        for index in 0..env.fields.len() {
            let (capture, _) = self.capture_value(source, env, index)?;
            self.scratch.fields.push((output_index(index)?, capture));
        }
        self.make_aggregate(source, ty, None, first)?;
        self.scratch.fields.truncate(first);
        Ok(())
    }
}

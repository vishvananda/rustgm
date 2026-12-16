use super::super::build::resumable::RESUME_PARAMETER;
use super::{
    AggregateOp, AwaitPoint, BlockId, BodyKind, BorrowKind, DefId, Graph, HashSet, ImportedBody,
    Instruction, Local, LocalId, LocalRole, Model, Place, ProjectionKind, Rvalue, Shape,
    Terminator, TypeId, TypedCrate, ValueId, WireResult, Writer,
};
use crate::fasthash::HashMap;
use crate::names::metadata::Reader;
use crate::names::source_bindings::Role;
use crate::names::types::ir::BuildResult;
use crate::source::Missing;

pub(super) struct FrameControl {
    exits: Box<[(BlockId, BlockId)]>,
    awaits: Box<[AwaitPoint]>,
}

pub(in crate::names::types::ir) fn write_frame_control(
    exits: &[(BlockId, BlockId)],
    awaits: &[AwaitPoint],
    row: &mut Writer,
) -> WireResult<()> {
    row.count(exits.len())?;
    for &(exit, header) in exits {
        row.count(exit.index())?;
        row.count(header.index())?;
    }
    row.count(awaits.len())?;
    for AwaitPoint {
        pending,
        child,
        poll,
    } in awaits
    {
        row.count(pending.index())?;
        row.count(child.index())?;
        row.count(poll.index())?;
    }
    Ok(())
}

impl FrameControl {
    pub(super) fn read(row: &mut Reader<'_>) -> WireResult<Self> {
        // The count framing prevents the artifact from reserving more
        // entries than it has bytes for. CFG indices are checked below.
        let exits = (0..row.count(8)?)
            .map(|_| {
                Ok((
                    BlockId::new(frame_index(row)?),
                    BlockId::new(frame_index(row)?),
                ))
            })
            .collect::<WireResult<Box<[_]>>>()?;
        let awaits = (0..row.count(12)?)
            .map(|_| {
                Ok(AwaitPoint {
                    pending: BlockId::new(frame_index(row)?),
                    child: LocalId::new(frame_index(row)?),
                    poll: ValueId::new(frame_index(row)?),
                })
            })
            .collect::<WireResult<Box<[_]>>>()?;
        Ok(Self { exits, awaits })
    }

    pub(super) fn extra_storage(&self) -> usize {
        std::mem::size_of_val(self.exits.as_ref()) + std::mem::size_of_val(self.awaits.as_ref())
    }

    pub(super) fn validate(
        &self,
        graph: &Graph,
        typed: &TypedCrate,
        model: &Model,
        frame: Option<TypeId>,
    ) -> WireResult<()> {
        use super::super::super::store::UNIT;

        let body = &model.bodies[0];
        let BodyKind::Function(signature) = body.kind else {
            return Err("metadata resume body is missing its signature");
        };
        let Shape::Function { parameters, .. } = typed.types.get(signature) else {
            return Err("invalid metadata frame signature");
        };
        let (yielded, parameter, future) = match frame.map(|ty| typed.types.get(ty)) {
            Some(Shape::Generator(_, item, ..)) => (item, None, false),
            Some(Shape::Coroutine(..)) => {
                let [input, item, _] = typed
                    .coroutine_types(frame.ok_or("missing coroutine frame")?)
                    .ok_or("invalid metadata coroutine types")?;
                (item, Some(input), false)
            }
            Some(Shape::Future(..)) | None => {
                let context = typed
                    .poll_context_type(graph)
                    .ok_or("metadata frame has no poll context")?;
                (UNIT, Some(context), true)
            }
            _ => return Err("invalid metadata resume body type"),
        };
        let inputs = typed.types.lists.get(parameters);
        self.validate_parameters(model.locals(body), inputs, parameter)?;
        let blocks = model.blocks(body);
        for block in blocks {
            match block.terminator {
                Terminator::Return(value) if model.value(body, value).ty != body.result => {
                    return Err("metadata frame returns a different output type");
                }
                Terminator::Yield(value, _) if model.value(body, value).ty != yielded => {
                    return Err("metadata frame yields a different item type");
                }
                _ => {}
            }
        }
        if future {
            self.validate_awaits(graph, typed, model, LocalId::new(inputs.len()))?;
        } else if !self.awaits.is_empty() {
            return Err("ordinary yield frame has metadata await points");
        }
        let mut exits = HashSet::default();
        for &(exit, header) in &self.exits {
            if exit.index() >= blocks.len()
                || header.index() >= blocks.len()
                || exit == header
                || !exits.insert(exit)
            {
                return Err("invalid metadata frame loop block");
            }
        }
        Ok(())
    }

    fn validate_parameters(
        &self,
        locals: &[Local],
        inputs: &[TypeId],
        resume: Option<TypeId>,
    ) -> WireResult<()> {
        let (captures, rest) = locals
            .split_at_checked(inputs.len())
            .ok_or("metadata frame is missing its captures")?;
        if captures
            .iter()
            .zip(inputs)
            .enumerate()
            .any(|(index, (local, ty))| {
                local.ty != *ty
                    || !matches!(local.role, LocalRole::Parameter(slot) if slot as usize == index)
            })
        {
            return Err("invalid metadata frame captures");
        }
        let mut rest = rest.iter();
        if let Some(ty) = resume
            && !rest.next().is_some_and(|local| {
                local.ty == ty && matches!(local.role, LocalRole::Parameter(RESUME_PARAMETER))
            })
        {
            return Err("invalid metadata resume parameter");
        }
        if rest.any(|local| matches!(local.role, LocalRole::Parameter(_))) {
            return Err("unexpected metadata frame parameter");
        }
        Ok(())
    }

    fn validate_awaits(
        &self,
        graph: &Graph,
        typed: &TypedCrate,
        model: &Model,
        context: LocalId,
    ) -> WireResult<()> {
        let blocks = model.blocks(&model.bodies[0]);
        let mut suspend = vec![false; blocks.len()];
        let mut resume = vec![false; blocks.len()];
        for &point in &self.awaits {
            let Some(Terminator::Yield(_, next)) = blocks
                .get(point.pending.index())
                .map(|block| block.terminator)
            else {
                return Err("invalid metadata await suspension");
            };
            if std::mem::replace(&mut suspend[point.pending.index()], true)
                || std::mem::replace(&mut resume[next.index()], true)
            {
                return Err("invalid metadata await continuation");
            }
            self.validate_poll(graph, typed, model, point, next, context)?;
        }
        if blocks
            .iter()
            .zip(suspend)
            .any(|(block, await_)| matches!(block.terminator, Terminator::Yield(..)) != await_)
        {
            return Err("metadata frame has an unrecorded suspension");
        }
        Ok(())
    }

    fn validate_poll(
        &self,
        graph: &Graph,
        typed: &TypedCrate,
        model: &Model,
        point: AwaitPoint,
        resume: BlockId,
        context: LocalId,
    ) -> WireResult<()> {
        let failure = "invalid metadata await poll";
        let value = model.values.get(point.poll.index()).ok_or(failure)?;
        let Rvalue::Call {
            signature,
            callee,
            args,
            ..
        } = value.kind
        else {
            return Err(failure);
        };
        let Shape::Function {
            parameters,
            result,
            unsafe_: false,
            ..
        } = typed.types.get(signature)
        else {
            return Err(failure);
        };
        let &[pin, cx] = model.call_operands(args) else {
            return Err(failure);
        };
        if result != value.ty
            || typed.types.lists.get(parameters)
                != [model.values[pin.index()].ty, model.values[cx.index()].ty]
        {
            return Err(failure);
        }
        let pin_value = pin;
        let pin = &model.values[pin.index()];
        let Rvalue::Aggregate(carrier) = pin.kind else {
            return Err(failure);
        };
        let range = model.aggregates[carrier as usize].fields.clone();
        let &[(_, address)] = &model.fields[range.start as usize..range.end as usize] else {
            return Err(failure);
        };
        if !matches!(typed.types.get(value.ty), Shape::Aggregate(def, ..) if Some(def) == graph.role(Role::Poll))
            || !matches!(typed.types.get(pin.ty), Shape::Aggregate(def, ..) if Some(def) == graph.role(Role::Pin))
            || !matches!(model.values[address.index()].kind, Rvalue::Borrow(Place::Local(local), BorrowKind::Mutable) if local == point.child)
            || !matches!(model.values[cx.index()].kind, Rvalue::Read(Place::Local(local), _) if local == context)
        {
            return Err(failure);
        }
        let block = &model.blocks[resume.index()];
        let mut evaluations = model.statements(block).iter().filter_map(|statement| {
            if let Instruction::Eval(value) = statement.kind {
                Some(value)
            } else {
                None
            }
        });
        for operand in [address, pin_value, cx, callee, point.poll] {
            if !evaluations.any(|value| value == operand) {
                return Err("metadata poll evaluation is outside its resume block or out of order");
            }
        }
        if evaluations.any(|value| value == point.poll) {
            return Err("duplicate metadata poll evaluation");
        }
        let tail = if let Terminator::Invoke(call, normal, _) = block.terminator {
            if call != point.poll {
                return Err(failure);
            }
            &model.blocks[normal.index()]
        } else {
            block
        };
        let Terminator::Branch(condition, ready_block, pending) = tail.terminator else {
            return Err(failure);
        };
        let Rvalue::VariantTest(status, variant) = model.values[condition.index()].kind else {
            return Err(failure);
        };
        let ready = graph
            .role(Role::PollReady)
            .and_then(|ready| typed.aggregates.constructors.get(&ready))
            .ok_or(failure)?
            .1;
        let mut ready_test = model.statements(tail).iter();
        if pending != point.pending || ready_block == pending || variant != ready
            || !ready_test.any(|statement| {
                matches!(statement.kind, Instruction::Store(place, poll) if place == status && poll == point.poll)
            })
            || !ready_test.any(|statement| {
                matches!(statement.kind, Instruction::Eval(value) if value == condition)
            })
        {
            return Err(failure);
        }
        Ok(())
    }
}

fn frame_index(row: &mut Reader<'_>) -> WireResult<usize> {
    let word = row.word()?;
    if word == u32::MAX {
        return Err("invalid metadata frame index");
    }
    Ok(word as usize)
}

impl ImportedBody {
    pub(in crate::names::types) fn validate_frame_constructors(
        &self,
        graph: &Graph,
        typed: &TypedCrate,
        authored: &HashMap<DefId, TypeId>,
    ) -> WireResult<()> {
        use crate::names::Kind;
        for value in &self.model.values {
            let Rvalue::Aggregate(id) = value.kind else {
                continue;
            };
            let Some(def) = typed.frame_owner(value.ty) else {
                continue;
            };
            if !matches!(graph.def(def).kind, Kind::AsyncBlock | Kind::GeneratorBlock) {
                continue;
            }
            if authored.get(&def) != Some(&value.ty) {
                return Err("metadata frame constructor is outside its authoring body");
            }
            let signature = typed.imported_bodies[&def].signature();
            let Shape::Function { parameters, .. } = typed.types.get(signature) else {
                unreachable!();
            };
            let mut expected = typed
                .types
                .lists
                .get(parameters)
                .iter()
                .copied()
                .filter(|&ty| typed.types.has_frame_field(ty));
            let aggregate = &self.model.aggregates[id as usize];
            let fields =
                &self.model.fields[aggregate.fields.start as usize..aggregate.fields.end as usize];
            for (index, &(field, value)) in fields.iter().enumerate() {
                if field as usize != index + 1
                    || expected.next() != Some(self.model.values[value.index()].ty)
                {
                    return Err("invalid metadata frame constructor field");
                }
            }
            if aggregate.variant.is_some() || expected.next().is_some() {
                return Err("invalid metadata frame constructor layout");
            }
        }
        Ok(())
    }

    pub(in crate::names::types) fn validate_frame(
        &self,
        graph: &Graph,
        typed: &TypedCrate,
        frame: Option<TypeId>,
    ) -> WireResult<()> {
        if let Some((_, count)) = frame.and_then(|frame| typed.imported_async_closure_frame(frame))
        {
            let captures = self
                .model
                .projections
                .get(..count as usize)
                .ok_or("invalid metadata async closure capture projections")?;
            for (index, projection) in captures.iter().enumerate() {
                let from_receiver = match projection.base {
                    Place::Local(local) => local.index() == 0,
                    Place::Projection(base) => base.index() < index,
                    _ => false,
                };
                if !from_receiver
                    || !matches!(
                        projection.kind,
                        ProjectionKind::Dereference { .. }
                            | ProjectionKind::Field {
                                selection: AggregateOp::TupleField(_),
                                ..
                            }
                    )
                {
                    return Err("invalid metadata async closure capture projections");
                }
            }
        }
        self.resume_control()
            .ok_or("missing metadata async frame")?
            .validate(graph, typed, &self.model, frame)
    }

    pub(in crate::names::types::ir) fn frame_control(
        &self,
        exits: &mut Vec<(BlockId, BlockId)>,
        awaits: &mut Vec<AwaitPoint>,
    ) -> BuildResult<()> {
        let frame = self
            .resume_control()
            .ok_or(Missing("imported resume control"))?;
        exits.clear();
        awaits.clear();
        exits.extend_from_slice(&frame.exits);
        awaits.extend_from_slice(&frame.awaits);
        Ok(())
    }

    fn resume_control(&self) -> Option<&FrameControl> {
        self.generated.as_ref()?.control.as_ref()
    }
}

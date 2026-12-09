//! One bounded live path through the actual receiver, never a copied product.
use super::Plan;
use crate::{
    body::drops::glue::{self, Recipe, Shape},
    const_eval::{
        Constant, Failure, Frame, Machine, ReturnTo,
        code::Code,
        memory::{BytePlace, Read, Resolved, Terminal},
    },
    sema::values::{Origin, Reader, View, WordTarget, WritePermission},
    types::{Kind, TypeId, instance::Instance},
};
use std::rc::Rc;

#[derive(Clone, Copy)]
enum Phase {
    Method,
    Shape,
    Fields(glue::Range),
    Elements(u64),
}

#[derive(Clone, Copy)]
struct Node {
    address: Constant,
    recipe: glue::Id,
    phase: Phase,
}

pub(in crate::const_eval) struct Cursor {
    plan: Rc<Plan>,
    stack: Vec<Node>,
    waiting: Option<(Instance, usize, usize)>,
}

enum Step {
    Enter { code: usize, receiver: Constant },
    Pending,
    Done,
}

impl Cursor {
    pub(in crate::const_eval) fn slots(&self) -> usize {
        size_of::<Self>()
            .saturating_add(crate::support::retained::vector(&self.stack))
            .div_ceil(size_of::<Constant>())
    }

    fn phase(&mut self, phase: Phase) -> Result<(), Failure> {
        self.stack
            .last_mut()
            .ok_or("explicit cleanup lost its current receiver")?
            .phase = phase;
        Ok(())
    }

    fn push(
        &mut self,
        machine: &mut Machine<'_, '_>,
        address: Constant,
        recipe: glue::Id,
    ) -> Result<(), Failure> {
        let before = self.slots();
        let growth = crate::support::retained::Growth::vector::<Node>(
            self.stack.len(),
            self.stack.capacity(),
            1,
        );
        machine.reserve_cells(growth.bytes.div_ceil(size_of::<Constant>()))?;
        machine.charge(growth.work.saturating_add(1))?;
        self.stack
            .try_reserve(1)
            .map_err(|_| "explicit cleanup continuation allocation failed")?;
        machine.reserve_cells(self.slots().saturating_sub(before))?;
        machine.slots += self.slots().saturating_sub(before);
        self.stack.push(Node {
            address,
            recipe,
            phase: Phase::Method,
        });
        Ok(())
    }

    fn step(&mut self, machine: &mut Machine<'_, '_>) -> Result<Step, Failure> {
        if self.waiting.is_some() {
            return Err("explicit cleanup resumed before its actual Drop child returned".into());
        }
        while let Some(node) = self.stack.last().copied() {
            machine.charge(1)?;
            let recipe = self
                .plan
                .recipes
                .get(node.recipe)
                .copied()
                .ok_or("explicit cleanup lost its sealed recipe")?;
            let place = Resolved {
                address: node.address,
                ty: recipe.ty,
                raw: None,
                union: None,
            };
            match node.phase {
                Phase::Method => {
                    self.phase(Phase::Shape)?;
                    if let Some(method) = self.plan.method(node.recipe)? {
                        let (code, receiver) = machine.explicit_drop_receiver(place, method)?;
                        self.waiting = Some((method, code, machine.work.calls));
                        return Ok(Step::Enter { code, receiver });
                    }
                }
                Phase::Shape => {
                    if !self.select_shape(machine, place, recipe)? {
                        return Ok(Step::Pending);
                    }
                }
                Phase::Fields(range) => self.field(machine, place, range)?,
                Phase::Elements(index) => self.element(machine, place, recipe.kind, index)?,
            }
        }
        Ok(Step::Done)
    }

    fn select_shape(
        &mut self,
        machine: &mut Machine<'_, '_>,
        place: Resolved,
        recipe: Recipe,
    ) -> Result<bool, Failure> {
        let phase = match recipe.kind {
            Shape::Fields(range) => Phase::Fields(range),
            Shape::Variants(range) => {
                let Read::Value(tag) = machine.read_active_variant(place)? else {
                    return Ok(false);
                };
                let variants = self
                    .plan
                    .recipes
                    .variants(range)
                    .ok_or("explicit cleanup lost its enum variants")?;
                machine.charge(variants.len())?;
                let fields = variants
                    .iter()
                    .find(|variant| variant.selection == tag)
                    .ok_or("explicit cleanup tag lies outside the selected enum")?
                    .fields;
                Phase::Fields(fields)
            }
            Shape::Array { .. } | Shape::Slice { .. } => Phase::Elements(0),
            _ => return Err("explicit cleanup changed its selected storage shape".into()),
        };
        self.phase(phase)?;
        Ok(true)
    }

    fn field(
        &mut self,
        machine: &mut Machine<'_, '_>,
        place: Resolved,
        range: glue::Range,
    ) -> Result<(), Failure> {
        if range.start == range.end {
            self.stack.pop();
            return Ok(());
        }
        let next = range
            .start
            .checked_add(1)
            .ok_or("explicit cleanup field index overflow")?;
        let Some([field]) = self.plan.recipes.fields(glue::Range {
            start: range.start,
            end: next,
        }) else {
            return Err("explicit cleanup lost its next typed field".into());
        };
        let child = self
            .plan
            .recipes
            .get(field.recipe)
            .ok_or("explicit cleanup lost its field recipe")?;
        let projected = machine.project_field::<false>(place, field.selection, child.ty)?;
        let id = field.recipe;
        self.phase(Phase::Fields(glue::Range {
            start: next,
            end: range.end,
        }))?;
        self.push(machine, projected.address, id)
    }

    fn element(
        &mut self,
        machine: &mut Machine<'_, '_>,
        place: Resolved,
        shape: Shape,
        index: u64,
    ) -> Result<(), Failure> {
        let (element, length) = match shape {
            Shape::Array { element, length } => (element, length),
            Shape::Slice { element } => (
                element,
                place
                    .address
                    .length()
                    .ok_or("explicit cleanup slice lost its length")?,
            ),
            _ => return Err("explicit cleanup index lost its selected sequence".into()),
        };
        if index == length {
            self.stack.pop();
            return Ok(());
        }
        let child = self
            .plan
            .recipes
            .get(element)
            .ok_or("explicit cleanup lost its sequence element recipe")?;
        let kind = machine.evaluator.facts().types.kind(place.ty);
        if !matches!((shape, kind), (Shape::Array { .. }, Some(Kind::Array { element: ty, length: n })) if n == length && ty == child.ty)
            && !matches!((shape, kind), (Shape::Slice { .. }, Some(Kind::Slice(ty))) if ty == child.ty)
        {
            return Err("explicit cleanup element disagrees with its actual storage type".into());
        }
        let selected = machine.indexed_element(place, index, child.ty)?;
        self.phase(Phase::Elements(
            index
                .checked_add(1)
                .ok_or("explicit cleanup index overflow")?,
        ))?;
        self.push(machine, selected.address, element)
    }
}

impl Machine<'_, '_> {
    fn explicit_drop_receiver(
        &mut self,
        place: Resolved,
        method: Instance,
    ) -> Result<(usize, Constant), Failure> {
        let index = *self
            .bodies
            .functions
            .get(&method)
            .ok_or("explicit cleanup Drop Code is not available")?;
        self.validate_invoked_entry(index, method)?;
        let owned = self
            .bodies
            .code(index)
            .and_then(|code| code.owner.signatures())
            .map(|(_, owned)| owned)
            .ok_or("explicit cleanup Drop Code has no owned signature")?;
        let store = &self.evaluator.facts().types;
        let Some(Kind::Function {
            parameters,
            result: TypeId::UNIT,
            ..
        }) = store.kind(owned)
        else {
            return Err("explicit cleanup Drop Code changed its Unit signature".into());
        };
        let Some([receiver]) = store.list(parameters) else {
            return Err("explicit cleanup Drop Code changed its exact receiver arity".into());
        };
        let receiver = *receiver;
        if !matches!(store.kind(receiver), Some(Kind::Reference { mutable: true, referent, .. }) if referent == place.ty)
        {
            return Err("explicit cleanup Drop receiver changed its actual mutable place".into());
        }
        self.path(place.address)?;
        Ok((
            index,
            self.evaluator
                .adjust_reference(place.address, place.ty, receiver)?,
        ))
    }

    pub(in crate::const_eval) fn start_explicit_drop(
        &mut self,
        plan: Rc<Plan>,
        arguments: &[Constant],
    ) -> Result<Cursor, Failure> {
        let [address] = *arguments else {
            return Err("explicit cleanup lost its received mutable reference".into());
        };
        let location = address
            .location()
            .ok_or("explicit cleanup has no original storage")?;
        if !crate::sema::compiler_items::const_pointee_metadata(
            &self.evaluator.facts().types,
            plan.selected.element,
            address.metadata(),
        ) || address.write_permission() != Some(WritePermission::Writable)
        {
            return Err("explicit cleanup requires mutable storage and its exact metadata".into());
        }
        self.check_explicit_drop_backing(plan.selected.element, location, address)?;
        let mut cursor = Cursor {
            plan,
            stack: Vec::new(),
            waiting: None,
        };
        self.retain_explicit_slots(cursor.slots())?;
        if let Some(root) = cursor.plan.root {
            cursor.push(self, address, root)?;
        }
        Ok(cursor)
    }

    fn check_explicit_drop_backing(
        &mut self,
        element: TypeId,
        location: crate::sema::values::LocationId,
        address: Constant,
    ) -> Result<(), Failure> {
        let path = self.path(address)?;
        let reader = Reader::new(self.evaluator.facts());
        if !matches!(reader.location(path.root)?.origin, Origin::Allocation)
            || !self.memory.has_backed_value(path.root)
        {
            return Err("explicit cleanup requires its original live allocation".into());
        }
        if matches!(
            self.evaluator.facts().types.kind(element),
            Some(Kind::Slice(_))
        ) {
            return self.check_explicit_slice_span(address, path.root, element);
        }
        if reader.location(location)?.ty != element {
            return Err("explicit cleanup changed its actual sized storage type".into());
        }
        match path.terminal {
            None => Ok(()),
            Some(Terminal::Bytes { offset, ty }) if ty == element => {
                let place = Resolved {
                    address,
                    ty,
                    raw: None,
                    union: None,
                };
                let selected = BytePlace {
                    root: path.root,
                    offset,
                    ty,
                };
                self.check_byte_access(place, selected, true)?;
                self.check_typed_write_authority(address, path.root, offset, ty)
            }
            _ => Err("explicit cleanup requires its exact sized address".into()),
        }
    }

    fn check_explicit_slice_span(
        &mut self,
        address: Constant,
        root: crate::sema::values::LocationId,
        ty: TypeId,
    ) -> Result<(), Failure> {
        let (WordTarget::Value(data), _) = self.evaluator.pointer_words(address)? else {
            return Err("explicit cleanup slice lost its original data pointer".into());
        };
        let (data, work) = self
            .evaluator
            .word_address(data, self.limits.steps.saturating_sub(self.work.steps))?;
        self.charge(work)?;
        let span = self.reference_extent(address, ty)?;
        let root_ty = Reader::new(self.evaluator.facts()).location(root)?.ty;
        let backing = self.footprint(root_ty)?;
        let offset = data.offset();
        if data.root() != root
            || backing.align < span.align
            || !offset.is_multiple_of(u64::from(span.align))
        {
            return Err("explicit cleanup slice changed its original alignment or backing".into());
        }
        let end = offset
            .checked_add(span.size)
            .filter(|&end| end <= backing.size)
            .ok_or("explicit cleanup slice exceeds its original allocation")?;
        self.check_raw_write_authority(address, root, &(offset..end))
    }

    pub(in crate::const_eval) fn retain_explicit_slots(
        &mut self,
        count: usize,
    ) -> Result<(), Failure> {
        self.reserve_cells(count)?;
        self.charge(count)?;
        self.slots += count;
        self.work.peak_slots = self
            .work
            .peak_slots
            .max(self.slots.saturating_add(self.memory.retained_cells()));
        Ok(())
    }

    pub(in crate::const_eval) fn run_explicit_drop(
        &mut self,
        mut frame: Frame,
    ) -> Result<(), Failure> {
        let state = frame
            .cleanup
            .as_mut()
            .ok_or("explicit cleanup lost its actual frame state")?;
        let cursor = state
            .explicit
            .as_mut()
            .ok_or("explicit cleanup lost its sealed continuation")?;
        match cursor.step(self)? {
            Step::Enter { code, receiver } => {
                self.frames.push(frame);
                self.push(code, &[receiver], ReturnTo::ExplicitCleanup)?;
            }
            Step::Pending => {
                self.frames.push(frame);
                let requirement = self
                    .waiting
                    .take()
                    .ok_or("explicit cleanup lost its storage requirement")?;
                if !self.initialize_storage(requirement)? {
                    self.waiting = Some(requirement);
                }
            }
            Step::Done => {
                let body = self.bodies[frame.body].clone();
                let unit = self.evaluator.fields(&[], None)?;
                if self
                    .complete_return(frame, &body, unit, TypeId::UNIT)?
                    .is_some()
                {
                    return Err("explicit cleanup cannot return as a constant root".into());
                }
            }
        }
        Ok(())
    }

    pub(in crate::const_eval) fn explicit_drop_returned(
        &mut self,
        child: &Frame,
        code: &Code,
        result: Constant,
        ty: TypeId,
    ) -> Result<(), Failure> {
        if ty != TypeId::UNIT
            || code.result != TypeId::UNIT
            || !matches!(
                Reader::new(self.evaluator.facts()).view(result)?,
                View::Product {
                    length: 0,
                    variant: None
                }
            )
        {
            return Err("explicit cleanup Drop child did not return actual Unit".into());
        }
        let parent = self
            .frames
            .last_mut()
            .and_then(|frame| frame.cleanup.as_mut())
            .and_then(|state| state.explicit.as_mut())
            .ok_or("explicit cleanup child has no live glue parent")?;
        let (method, index, instance) = parent
            .waiting
            .take()
            .ok_or("explicit cleanup parent did not call this Drop child")?;
        if index != child.body
            || child.instance != instance
            || self.bodies.functions.get(&method) != Some(&index)
        {
            return Err("explicit cleanup returned from another selected body".into());
        }
        Ok(())
    }
}

use super::{
    BlockId, BorrowKind, CallOperands, Cast, DereferenceUse, ImportedBody, Instruction, LocalId,
    LocalRole, Model, Place, Projection, ProjectionId, ProjectionKind, PromotedTemporary, ReadKind,
    Rvalue, Shape, Site, SliceProjection, Terminator, TypeId, ValueId,
};
use crate::fasthash::HashMap;
use crate::names::types::Result;
use crate::names::types::caller::CallSite;
use crate::names::types::constants::{ConstantPlace, Evaluation, Value as Constant};
use crate::names::types::store::{List, array_length};

mod places;

struct Execution<'a> {
    model: &'a Model,
    site: Site,
    local_base: u32,
    value_base: u32,
    steps: &'a mut usize,
    dereferences: Option<Box<HashMap<ProjectionId, ConstantPlace>>>,
    projection_path: Vec<ProjectionId>,
    owned_borrows: Option<Box<HashMap<ValueId, Constant>>>,
    guard_aliases: Option<Box<HashMap<LocalId, ConstantPlace>>>,
}

impl ImportedBody {
    pub(in crate::names::types) fn execute_constant(
        &self,
        eval: &mut Evaluation<'_, '_>,
        site: Site,
        arguments: &[Constant],
        steps: &mut usize,
    ) -> Result<Constant> {
        let locals = self.model.locals.len();
        let count = locals + self.model.values.len();
        eval.metadata_check_storage(site, count)?;
        eval.metadata_frame(count, |eval, base| {
            let mut execution = Execution {
                model: &self.model,
                site,
                local_base: base,
                value_base: u32::try_from(base as usize + locals)?,
                steps,
                dereferences: None,
                projection_path: Vec::new(),
                owned_borrows: None,
                guard_aliases: None,
            };
            execution.run(eval, arguments)
        })
    }
}

impl Execution<'_> {
    fn run(&mut self, eval: &mut Evaluation<'_, '_>, arguments: &[Constant]) -> Result<Constant> {
        let site = self.site;
        let mut block = BlockId::new(0);
        loop {
            let current = &self.model.blocks[block.index()];
            let statements = self.model.statements(current);
            *self.steps = self
                .steps
                .checked_sub(statements.len() + 1)
                .ok_or_else(|| {
                    eval.metadata_error(site, "constant evaluation work limit exceeded")
                })?;
            eval.metadata_check_storage(site, 0)?;
            for statement in statements {
                self.step(eval, statement.kind, arguments)?;
            }
            match current.terminator {
                Terminator::Jump(next)
                | Terminator::FalseEdge(next, _)
                | Terminator::Invoke(_, next, _)
                | Terminator::CheckBounds(_, next, _)
                | Terminator::DropScope(next, _) => block = next,
                Terminator::Branch(condition, yes, no) => {
                    block = if scalar(eval, site, self.operand(eval, condition)?)? != 0 {
                        yes
                    } else {
                        no
                    };
                }
                Terminator::Return(value) => return self.read(eval, Place::Temporary(value)),
                Terminator::Yield(..) => {
                    return Err(eval.metadata_error(site, "constant execution cannot suspend"));
                }
                Terminator::Abort
                | Terminator::Resume
                | Terminator::TerminateUnwind
                | Terminator::Unreachable => {
                    return Err(eval.metadata_error(
                        site,
                        "constant execution reached an abort or unreachable block",
                    ));
                }
            }
        }
    }
    fn local(&self, local: LocalId) -> u32 {
        self.local_base + local.ordinal()
    }

    fn temporary(&self, value: ValueId) -> u32 {
        self.value_base + value.ordinal()
    }

    fn operand(&self, eval: &Evaluation<'_, '_>, value: ValueId) -> Result<Constant> {
        Ok(eval.metadata_slot(self.temporary(value))?)
    }

    fn step(
        &mut self,
        eval: &mut Evaluation<'_, '_>,
        instruction: Instruction,
        arguments: &[Constant],
    ) -> Result<()> {
        match instruction {
            Instruction::Live(local) => {
                let value = match self.model.locals[local.index()].role {
                    LocalRole::Parameter(index) => {
                        *arguments.get(index as usize).ok_or_else(|| {
                            eval.metadata_error(self.site, "metadata parameter index out of bounds")
                        })?
                    }
                    _ => Constant::Unfilled,
                };
                eval.metadata_start_slot(self.local(local), value)?;
            }
            Instruction::Dead(local) => self.end_local(eval, local)?,
            Instruction::EndStorage { first, last } if !eval.has_const_storage_cleanup() => {
                if first.index() <= last.index() {
                    eval.metadata_end_slots(
                        self.local(first) as usize..self.local(last) as usize + 1,
                    )?;
                }
            }
            Instruction::EndStorage { first, last } => {
                for local in
                    super::super::destruction::storage_chain(&self.model.locals, first, last)
                {
                    self.end_local(eval, local)?;
                }
            }
            Instruction::Store(Place::Local(local), value) => {
                let value = self.read(eval, Place::Temporary(value))?;
                eval.drop_const_slot(
                    self.site,
                    self.local(local),
                    self.model.locals[local.index()].ty,
                )?;
                eval.metadata_store_slot(self.local(local), value)?;
            }
            Instruction::Store(place, value) => {
                let value = self.read(eval, Place::Temporary(value))?;
                let ty = match place {
                    Place::Projection(id) => self.model.projections[id.index()].ty,
                    Place::Temporary(id) => self.model.values[id.index()].ty,
                    Place::Static(def) => eval.metadata_static_type(self.site, def)?,
                    Place::Local(_) => unreachable!(),
                };
                let place = self.address(eval, place)?;
                if let Some(ty) = eval.const_storage_type(self.site, ty)? {
                    eval.const_drop_place(self.site, place, ty)?;
                }
                eval.metadata_store_place(self.site, place, value)?;
            }
            Instruction::Project(id) => self.project_statement(eval, id)?,
            Instruction::EndTemporary(value) => {
                eval.drop_const_slot(
                    self.site,
                    self.temporary(value),
                    self.model.values[value.index()].ty,
                )?;
                eval.metadata_end_slot(self.temporary(value))?;
            }
            Instruction::EndBorrowedTemporary(value) => {
                eval.metadata_end_slot(self.temporary(value))?;
            }
            Instruction::Eval(value) => {
                if let Some(borrows) = &mut self.owned_borrows {
                    borrows.remove(&value);
                }
                let result = self.evaluate_value(eval, value)?;
                eval.metadata_start_slot(self.temporary(value), result)?;
            }
            Instruction::BindView(local, place) => {
                let LocalRole::GuardView(view) = self.model.locals[local.index()].role else {
                    return Err(eval.metadata_error(self.site, "invalid metadata guard binding"));
                };
                let address = self.address(eval, place)?;
                if self.model.guard_views[view as usize].by_ref {
                    let value = eval.metadata_borrow_place(self.site, address, false)?;
                    eval.metadata_store_slot(self.local(local), value)?;
                } else {
                    self.guard_aliases
                        .get_or_insert_with(Box::default)
                        .insert(local, address);
                }
            }
            Instruction::Select(_)
            | Instruction::GuardStart(_)
            | Instruction::GuardUse(_)
            | Instruction::GuardEnd(_)
            | Instruction::Probe(_)
            | Instruction::ProbeValue(_)
            | Instruction::Mention(_)
            | Instruction::Validate(_)
            | Instruction::CaptureInput(_)
            | Instruction::RequireDestruction(_) => {}
            Instruction::TransferTemporary(local) => {
                if eval.has_const_storage_cleanup() {
                    eval.metadata_end_slot(self.local(local))?;
                }
            }
            _ => {
                return Err(eval.metadata_error(
                    self.site,
                    "instruction is outside the metadata const execution profile",
                ));
            }
        }
        Ok(())
    }

    fn end_local(&self, eval: &mut Evaluation<'_, '_>, local: LocalId) -> Result<()> {
        let slot = self.local(local);
        let local = &self.model.locals[local.index()];
        if !matches!(local.role, LocalRole::GuardView(_)) {
            eval.drop_const_slot(self.site, slot, local.ty)?;
        }
        eval.metadata_end_slot(slot)?;
        Ok(())
    }

    fn evaluate_value(&mut self, eval: &mut Evaluation<'_, '_>, id: ValueId) -> Result<Constant> {
        let value = &self.model.values[id.index()];
        let site = self.site;
        let bits =
            |eval: &Evaluation<'_, '_>, id: ValueId| scalar(eval, site, self.operand(eval, id)?);
        match value.kind {
            Rvalue::Unit => Ok(eval.metadata_product(None, std::iter::empty())),
            Rvalue::Aggregate(index) => {
                let aggregate = &self.model.aggregates[index as usize];
                let fields = &self.model.fields
                    [aggregate.fields.start as usize..aggregate.fields.end as usize];
                if let Some(variant) = aggregate.variant {
                    let (slots, union) = eval.metadata_variant_fields(variant);
                    if union {
                        let &[(field, value)] = fields else {
                            return Err(eval.metadata_error(
                                site,
                                "metadata union requires a single active field",
                            ));
                        };
                        let value = self.read(eval, Place::Temporary(value))?;
                        return Ok(eval.metadata_union(variant, field, value));
                    }
                    let mut ordered = vec![Constant::Unfilled; slots.len()];
                    for &(field, value) in fields {
                        ordered[(field - slots.start) as usize] =
                            self.read(eval, Place::Temporary(value))?;
                    }
                    Ok(eval.metadata_product(Some(variant), ordered.into_iter()))
                } else {
                    Ok(eval
                        .metadata_product_slots(fields.iter().map(|&(_, id)| self.temporary(id)))?)
                }
            }
            Rvalue::Variant(variant) => Ok(Constant::Variant(variant)),
            Rvalue::VariantTest(place, variant) => {
                let input = self.read(eval, place)?;
                let matched = eval.metadata_variant(input) == Some(variant);
                Ok(Constant::Scalar(u128::from(matched).to_ne_bytes()))
            }
            Rvalue::RangeTest(place, range) => {
                let symbol = match place {
                    Place::Local(id) => self.model.locals[id.index()].ty,
                    Place::Temporary(id) => self.model.values[id.index()].ty,
                    Place::Projection(id) => self.model.projections[id.index()].ty,
                    Place::Static(def) => eval.metadata_static_type(site, def)?,
                };
                let ty = eval.metadata_type(site, symbol)?;
                let value = self.read(eval, place)?;
                let matched = eval.metadata_range_test(ty, range, scalar(eval, site, value)?);
                Ok(Constant::Scalar(u128::from(matched).to_ne_bytes()))
            }
            Rvalue::TextTest(place, text) => {
                let input = self.read(eval, place)?;
                Ok(Constant::Scalar(
                    u128::from(eval.constant_text_matches(input, text)).to_ne_bytes(),
                ))
            }
            Rvalue::Length(place) | Rvalue::SliceTest(place, ..) => {
                let address = self.address(eval, place)?;
                let len = eval.metadata_length(site, address)?;
                let bits = if let Rvalue::SliceTest(_, minimum, exact) = value.kind {
                    let min = u64::from(minimum);
                    u128::from(if exact { len == min } else { len >= min })
                } else {
                    u128::from(len)
                };
                Ok(Constant::Scalar(bits.to_ne_bytes()))
            }
            Rvalue::Repeat(id) => {
                let ty = eval.metadata_type(site, value.ty)?;
                let Shape::Array(_, length) = eval.metadata_types().get(ty) else {
                    return Err(eval.metadata_error(site, "invalid metadata repeat type"));
                };
                let count = array_length(length);
                if count == 0 {
                    return Ok(eval.metadata_product(None, std::iter::empty()));
                }
                let element = self.read(eval, Place::Temporary(id))?;
                Ok(eval.metadata_repeat(element, count))
            }
            Rvalue::Immediate(value) => Ok(Constant::Scalar(u128::from(value).to_ne_bytes())),
            Rvalue::ImportedScalar(id) => Ok(eval.metadata_scalar(id)),
            Rvalue::TextLiteral(id) => eval.metadata_text(site, value.ty, id),
            Rvalue::ConstParameter(def) => eval.metadata_parameter(site, def),
            Rvalue::Constant(def) => eval.metadata_constant(site, def),
            Rvalue::ImportedAssociatedConstant(id) => eval.metadata_associated_constant(site, id),
            Rvalue::ImportedInline(id) => eval
                .execute_imported_inline(site, id, self.steps)
                .map(|value| value.value),
            Rvalue::LayoutOffset(owner, start, count) => {
                let owner = eval.metadata_type(site, owner)?;
                let steps = &self.model.offset_steps()[start as usize..(start + count) as usize];
                let offset = u128::from(eval.const_offset(site, owner, steps)?);
                Ok(Constant::Scalar(offset.to_ne_bytes()))
            }
            Rvalue::Function(def) => Ok(Constant::Function(def)),
            Rvalue::Read(place, kind) => {
                let read = self.read(eval, place)?;
                if kind == ReadKind::Move && eval.const_storage_type(site, value.ty)?.is_some() {
                    let address = self.address(eval, place)?;
                    eval.move_const_place(site, address)?;
                }
                Ok(read)
            }
            Rvalue::Borrow(Place::Temporary(operand), BorrowKind::Shared)
                if self.model.bodies[0]
                    .owns_const_temporary(Place::Temporary(operand), BorrowKind::Shared) =>
            {
                if let Some(reference) = self
                    .owned_borrows
                    .as_ref()
                    .and_then(|borrows| borrows.get(&operand))
                {
                    return Ok(*reference);
                }
                let ty = eval.metadata_type(site, self.model.values[operand.index()].ty)?;
                let value = self.read(eval, Place::Temporary(operand))?;
                let reference = eval.metadata_owned_reference(ty, value);
                self.owned_borrows
                    .get_or_insert_with(Box::default)
                    .insert(operand, reference);
                Ok(reference)
            }
            Rvalue::Borrow(place, kind) => {
                let address = self.address(eval, place)?;
                eval.metadata_borrow_place(site, address, kind.mutable())
            }
            Rvalue::Constrain(id) => self.read(eval, Place::Temporary(id)),
            Rvalue::Reify(id)
            | Rvalue::Cast(Cast::FunctionPointer | Cast::FunctionToPointer, id) => {
                let operand = self.read(eval, Place::Temporary(id))?;
                let ty = self.model.values[id.index()].ty;
                match eval.metadata_types().get(ty) {
                    Shape::Item(_, _, arguments, lifetimes)
                        if arguments != List::EMPTY || lifetimes != List::EMPTY =>
                    {
                        Ok(Constant::SpecializedFunction(eval.metadata_type(site, ty)?))
                    }
                    Shape::Closure(..) => {
                        Ok(Constant::SpecializedFunction(eval.metadata_type(site, ty)?))
                    }
                    _ => Ok(operand),
                }
            }
            Rvalue::Cast(
                cast @ (Cast::RawPointer | Cast::IntegerToPointer | Cast::ReferenceUnsize),
                id,
            ) => {
                let from = eval.metadata_type(site, self.model.values[id.index()].ty)?;
                let to = eval.metadata_type(site, value.ty)?;
                let pointer = self.read(eval, Place::Temporary(id))?;
                eval.metadata_pointer_cast(site, cast, from, to, pointer)
            }
            Rvalue::Unary(op, id, literal) => {
                let ty = eval.metadata_type(site, self.model.values[id.index()].ty)?;
                eval.metadata_unary(site, op, ty, literal, bits(eval, id)?)
            }
            Rvalue::Binary(op, left, right) => {
                let lhs = eval.metadata_type(site, self.model.values[left.index()].ty)?;
                let rhs = eval.metadata_type(site, self.model.values[right.index()].ty)?;
                eval.metadata_binary(
                    site,
                    (op, lhs, rhs),
                    (bits(eval, left)?, bits(eval, right)?),
                )
            }
            Rvalue::Cast(Cast::EnumToInteger, id) => {
                let to = eval.metadata_type(site, value.ty)?;
                let operand = self.read(eval, Place::Temporary(id))?;
                eval.metadata_enum_cast(site, to, operand)
            }
            Rvalue::Cast(
                Cast::IntegerToInteger
                | Cast::IntegerToFloat
                | Cast::FloatToInteger
                | Cast::FloatToFloat
                | Cast::BoolToInteger
                | Cast::CharToInteger
                | Cast::U8ToChar,
                id,
            ) => {
                let from = eval.metadata_type(site, self.model.values[id.index()].ty)?;
                let to = eval.metadata_type(site, value.ty)?;
                Ok(eval.metadata_cast(from, to, bits(eval, id)?))
            }
            Rvalue::Call {
                signature,
                callee,
                args,
                ..
            } => self.invoke(eval, id, (callee, signature, args)),
            _ => Err(eval.metadata_error(
                site,
                "value is outside the metadata const execution profile",
            )),
        }
    }

    fn invoke(
        &mut self,
        eval: &mut Evaluation<'_, '_>,
        id: ValueId,
        (callee, signature, args): (ValueId, TypeId, CallOperands),
    ) -> Result<Constant> {
        let site = self.site;
        let callee_ty = eval.metadata_type(site, self.model.values[callee.index()].ty)?;
        let leaf = eval.metadata_types().callable_leaf(callee_ty);
        let item = eval.reveal_const_storage(site, leaf)?;
        let signature = eval.metadata_type(site, signature)?;
        if !matches!(
            eval.metadata_types().get(signature),
            Shape::Function {
                variadic: false,
                ..
            }
        ) {
            return Err(eval.metadata_error(site, "invalid metadata callee signature"));
        }
        let closure = matches!(eval.metadata_types().get(item), Shape::Closure(..));
        let operands = self.model.call_operands(args);
        let operands = if closure && operands.first() == Some(&callee) {
            &operands[1..]
        } else {
            operands
        };
        let mut small = [Constant::Unfilled; 3];
        let large;
        let arguments = if let Some(arguments) = small.get_mut(..operands.len()) {
            for (value, &id) in arguments.iter_mut().zip(operands) {
                *value = self.read(eval, Place::Temporary(id))?;
            }
            &*arguments
        } else {
            large = operands
                .iter()
                .map(|&id| self.read(eval, Place::Temporary(id)))
                .collect::<Result<Vec<_>>>()?;
            &large
        };
        let origin = self
            .model
            .caller_site(id.index())
            .map_or(CallSite::Local(site), CallSite::Imported);
        if closure {
            let mut receiver = self.address(eval, Place::Temporary(callee))?;
            let mut ty = callee_ty;
            while let Shape::Reference(_, _, referent) = eval.metadata_types().get(ty) {
                let value = eval.metadata_load_place(site, receiver)?;
                receiver = eval.metadata_dereference_place(site, value, None)?;
                ty = referent;
            }
            return eval.execute_const_closure(site, origin, item, receiver, arguments, self.steps);
        }
        eval.execute_imported_const(site, origin, item, arguments, self.steps)
    }
}

fn scalar(eval: &Evaluation<'_, '_>, site: Site, value: Constant) -> Result<u128> {
    match value {
        Constant::Scalar(bits) => Ok(u128::from_ne_bytes(bits)),
        _ => Err(eval.metadata_error(
            site,
            "metadata constant operation requires a scalar operand",
        )),
    }
}

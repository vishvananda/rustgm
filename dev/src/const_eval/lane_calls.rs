//! Execute authenticated SIMD calls over the actual constant array fields.
use super::{Constant, Failure, Frame, Machine, code::Code, executed_calls::Answer};
use crate::{
    body::ir::Rvalue,
    lex::token::Punctuation,
    sema::{
        compiler_items::{
            SHUFFLE_BOUND, SHUFFLE_CONSTANT, SHUFFLE_INDEX, SimdOperation, SimdSelection,
            checked_lane_index,
        },
        model::Scalar,
        values::Overflow,
    },
    types::{Kind, Primitive, TypeId, aggregate::SimdShape, instance::Instance, length::Length},
};

#[derive(Clone, Copy)]
enum SelectMask {
    Vector { lanes: Constant, true_bits: u128 },
    Packed(u64),
}

impl Machine<'_, '_> {
    pub(super) fn source_simd_call(
        &mut self,
        body: &Code,
        frame: &Frame,
        position: u32,
        target: Instance,
    ) -> Result<Option<Answer>, Failure> {
        let Some(selected) = self.evaluator.checked_source_simd(target, body.source)? else {
            return Ok(None);
        };
        if !selected.operation.const_executable() {
            return Err("source intrinsic constant execution is not implemented".into());
        }
        self.charge(64)?;
        self.bodies.validate_entry(frame.body)?;
        if self
            .bodies
            .code(frame.body)
            .is_none_or(|current| !std::ptr::eq(current, body))
        {
            return Err("source SIMD call belongs to another reached caller".into());
        }
        let facts = self.evaluator.facts();
        let arguments = super::reached_layout::checked_call_arguments_with_signature(
            facts,
            body,
            frame,
            position,
            target,
            (selected.definition, selected.output),
            |actual, public| {
                selected.opened_signature_matches(&facts.types, actual)
                    && selected.opened_signature_matches(&facts.types, public)
            },
        )?;
        facts
            .source_bindings
            .as_deref()
            .ok_or("source SIMD catalog disappeared")?
            .check_const_call(selected.definition)?;
        let inputs = body
            .arguments
            .get(arguments.start as usize..arguments.end as usize)
            .ok_or("source SIMD call lost its operands")?;
        if inputs.len() != selected.inputs().len()
            || inputs.iter().zip(selected.inputs()).any(|(id, &ty)| {
                body.values
                    .get(id.0 as usize)
                    .is_none_or(|value| value.ty != ty)
            })
        {
            return Err("source SIMD call changed its actual argument types".into());
        }
        let operation = selected.operation;
        if matches!(
            operation,
            SimdOperation::Extract { .. } | SimdOperation::Insert { .. }
        ) {
            let (_, count) = selected.accessed_lanes(facts)?;
            let value = self.const_simd_access(body, frame, &selected, inputs, count)?;
            self.work.calls += 1;
            return Ok(Some(Answer::Ready(value)));
        }
        if let SimdOperation::Reduce { all } = operation {
            let [input] = *inputs else {
                return Err("source SIMD mask reduction lost its input".into());
            };
            let value = self.const_simd_reduce(&selected, Self::value(frame, input)?, all)?;
            self.work.calls += 1;
            return Ok(Some(Answer::Ready(value)));
        }
        let lanes = match (inputs, selected.inputs()) {
            (&[first, second, third], _) => {
                self.const_simd_ternary(body, frame, &selected, [first, second, third])?
            }
            (&[input], &[lane_type]) => {
                self.const_simd_splat(selected.output, lane_type, Self::value(frame, input)?)?
            }
            (&[left, right], _) => {
                let (operator, lane, count, mask) = if let Some(operator) = operation.arithmetic() {
                    let (lane, _, count) = selected.arithmetic_lanes(facts)?;
                    (operator, lane, count, None)
                } else if let Some(operator) = operation.bitwise() {
                    let (lane, _, count) = selected.integer_lanes(facts)?;
                    (operator, lane, count, None)
                } else {
                    let operator = operation
                        .comparison()
                        .ok_or("source SIMD call has no constant operator")?;
                    let (lane, _, bits, count) = selected.comparison_lanes(facts)?;
                    (operator, lane, count, Some(u128::MAX >> (128 - bits)))
                };
                self.const_simd_pairs(
                    operator,
                    lane,
                    count,
                    [Self::value(frame, left)?, Self::value(frame, right)?],
                    mask,
                )?
            }
            _ => return Err("source SIMD call has a different operand count".into()),
        };
        let vector = self.evaluator.fields(&[lanes], None)?;
        self.work.calls += 1;
        Ok(Some(Answer::Ready(vector)))
    }

    fn const_simd_reduce(
        &mut self,
        selected: &SimdSelection,
        input: Constant,
        all: bool,
    ) -> Result<Constant, Failure> {
        let (_, width, count) = selected.integer_lanes(self.evaluator.facts())?;
        self.charge(usize::try_from(count).map_err(|_| "SIMD lane count overflow")?)?;
        let lanes = self.evaluator.field(input, 0)?;
        let true_bits = u128::MAX >> (128 - width);
        let mut result = all;
        for index in 0..count {
            let Scalar::Integer(bits) = self.evaluator.field(lanes, index)?.as_scalar()? else {
                return Err("source SIMD mask reduction lane is not an integer".into());
            };
            let set = bits & true_bits == true_bits;
            if !set && bits != 0 {
                return Err("source SIMD mask reduction lane must be zero or all ones".into());
            }
            result = if all { result & set } else { result | set };
        }
        Ok(Constant::scalar(Scalar::Boolean(result)))
    }

    fn const_simd_access(
        &mut self,
        body: &Code,
        frame: &Frame,
        selected: &SimdSelection,
        inputs: &[crate::body::ir::ValueId],
        count: u64,
    ) -> Result<Constant, Failure> {
        let [input, index, rest @ ..] = inputs else {
            return Err("source SIMD lane access lost its index".into());
        };
        if let Some(message) = selected.operation.lane_index_constant()
            && !is_immediate(body.values[index.0 as usize].kind)
        {
            return Err(message.into());
        }
        let Scalar::Integer(bits) = Self::value(frame, *index)?.as_scalar()? else {
            return Err("source SIMD lane index is not an integer".into());
        };
        let lane = checked_lane_index(bits, count)?;
        let source = self.evaluator.field(Self::value(frame, *input)?, 0)?;
        let [replacement] = rest else {
            return self.evaluator.field(source, lane);
        };
        let replacement = Self::value(frame, *replacement)?;
        let capacity = usize::try_from(count).map_err(|_| "SIMD lane count overflow")?;
        self.charge(capacity)?;
        let mut lanes = Vec::with_capacity(capacity);
        for index in 0..count {
            lanes.push(if index == lane {
                replacement
            } else {
                self.evaluator.field(source, index)?
            });
        }
        let lanes = self.evaluator.fields(&lanes, None)?;
        self.evaluator.fields(&[lanes], None)
    }

    fn const_simd_ternary(
        &mut self,
        body: &Code,
        frame: &Frame,
        selected: &SimdSelection,
        [first, second, third]: [crate::body::ir::ValueId; 3],
    ) -> Result<Constant, Failure> {
        let facts = self.evaluator.facts();
        match selected.operation {
            SimdOperation::Select => {
                let (_, bits, count) = selected.selection_lanes(facts)?;
                let mask = self.evaluator.field(Self::value(frame, first)?, 0)?;
                self.const_simd_select(
                    [Self::value(frame, second)?, Self::value(frame, third)?],
                    SelectMask::Vector {
                        lanes: mask,
                        true_bits: u128::MAX >> (128 - bits),
                    },
                    count,
                )
            }
            SimdOperation::SelectBitmask => {
                let (mask, _, count) = selected.selection_data(facts)?;
                let mask = self.const_selection_bits(mask, Self::value(frame, first)?, count)?;
                self.const_simd_select(
                    [Self::value(frame, second)?, Self::value(frame, third)?],
                    SelectMask::Packed(mask),
                    count,
                )
            }
            SimdOperation::Shuffle => {
                if !is_immediate(body.values[third.0 as usize].kind) {
                    return Err(SHUFFLE_CONSTANT.into());
                }
                let (_, inputs, outputs) = selected.shuffle_lanes(facts)?;
                self.const_simd_shuffle(
                    [Self::value(frame, first)?, Self::value(frame, second)?],
                    Self::value(frame, third)?,
                    (inputs, outputs),
                )
            }
            _ => Err("source SIMD call has a different ternary operation".into()),
        }
    }

    fn const_simd_select(
        &mut self,
        [yes, no]: [Constant; 2],
        mask: SelectMask,
        count: u64,
    ) -> Result<Constant, Failure> {
        let capacity = usize::try_from(count).map_err(|_| "SIMD lane count overflow")?;
        self.charge(capacity)?;
        let yes = self.evaluator.field(yes, 0)?;
        let no = self.evaluator.field(no, 0)?;
        let mut lanes = Vec::with_capacity(capacity);
        for index in 0..count {
            let choose_true = match mask {
                SelectMask::Packed(bits) => bits & (1u64 << index) != 0,
                SelectMask::Vector { lanes, true_bits } => {
                    let Scalar::Integer(bits) = self.evaluator.field(lanes, index)?.as_scalar()?
                    else {
                        return Err("source simd_select mask lane is not an integer".into());
                    };
                    let set = bits & true_bits == true_bits;
                    if !set && bits != 0 {
                        return Err("source simd_select mask lane must be zero or all ones".into());
                    }
                    set
                }
            };
            let source = if choose_true { yes } else { no };
            lanes.push(self.evaluator.field(source, index)?);
        }
        self.evaluator.fields(&lanes, None)
    }

    fn const_selection_bits(
        &mut self,
        ty: TypeId,
        value: Constant,
        count: u64,
    ) -> Result<u64, Failure> {
        if count > 64 {
            return Err("constant simd_select_bitmask supports up to 64 lanes".into());
        }
        let bytes = count.div_ceil(8);
        let types = &self.evaluator.facts().types;
        // The pinned evaluator accepts an unsigned carrier with enough bits for the lanes.
        match types.kind(ty) {
            Some(Kind::Primitive(primitive))
                if primitive
                    .integer()
                    .is_some_and(|(signed, width)| !signed && u64::from(width) >= bytes * 8) =>
            {
                let Scalar::Integer(bits) = value.as_scalar()? else {
                    return Err("constant simd_select_bitmask mask is not an integer".into());
                };
                u64::try_from(bits).map_err(|_| "constant SIMD bitmask exceeds 64 bits".into())
            }
            Some(Kind::Array { element, .. } | Kind::ArrayTerm { element, .. })
                if element == TypeId::primitive(Primitive::U8)
                    && Length::of(types, ty)?.known() == Some(bytes) =>
            {
                self.charge(usize::try_from(bytes).map_err(|_| "SIMD mask length overflow")?)?;
                let mut mask = 0;
                for index in 0..bytes {
                    let Scalar::Integer(byte) = self.evaluator.field(value, index)?.as_scalar()?
                    else {
                        return Err(
                            "constant simd_select_bitmask mask element is not a byte".into()
                        );
                    };
                    let byte = u8::try_from(byte)
                        .map_err(|_| "constant SIMD mask element exceeds a byte")?;
                    mask |= u64::from(byte) << (index * 8);
                }
                Ok(mask)
            }
            _ => Err("invalid constant simd_select_bitmask mask type".into()),
        }
    }

    fn const_simd_shuffle(
        &mut self,
        [left, right]: [Constant; 2],
        indices: Constant,
        (inputs, outputs): (u64, u64),
    ) -> Result<Constant, Failure> {
        let capacity = usize::try_from(outputs).map_err(|_| "SIMD lane count overflow")?;
        self.charge(capacity)?;
        let left = self.evaluator.field(left, 0)?;
        let right = self.evaluator.field(right, 0)?;
        let indices = self.evaluator.field(indices, 0)?;
        let mut lanes = Vec::with_capacity(capacity);
        for index in 0..outputs {
            let Scalar::Integer(lane) = self.evaluator.field(indices, index)?.as_scalar()? else {
                return Err(SHUFFLE_INDEX.into());
            };
            let lane = u32::try_from(lane).map_err(|_| SHUFFLE_BOUND)?;
            let lane = u64::from(lane);
            let (source, lane) = if lane < inputs {
                (left, lane)
            } else if lane - inputs < inputs {
                (right, lane - inputs)
            } else {
                return Err(SHUFFLE_BOUND.into());
            };
            lanes.push(self.evaluator.field(source, lane)?);
        }
        self.evaluator.fields(&lanes, None)
    }

    fn const_simd_splat(
        &mut self,
        output: TypeId,
        lane_type: TypeId,
        value: Constant,
    ) -> Result<Constant, Failure> {
        let facts = self.evaluator.facts();
        let SimdShape::Ready { lane, count } = facts.aggregates.simd_shape(&facts.types, output)?
        else {
            return Err("source simd_splat requires a closed SIMD vector type".into());
        };
        if lane != lane_type {
            return Err(
                "invalid monomorphization of simd_splat: the value's type is not the vector's element type"
                    .into(),
            );
        }
        self.charge(usize::try_from(count).map_err(|_| "simd_splat lane count overflow")?)?;
        self.evaluator.repeat(value, count)
    }

    fn const_simd_pairs(
        &mut self,
        operator: Punctuation,
        lane: TypeId,
        count: u64,
        [left, right]: [Constant; 2],
        mask: Option<u128>,
    ) -> Result<Constant, Failure> {
        let capacity = usize::try_from(count).map_err(|_| "SIMD lane count overflow")?;
        self.charge(capacity)?;
        let left = self.evaluator.field(left, 0)?;
        let right = self.evaluator.field(right, 0)?;
        let mut lanes = Vec::with_capacity(capacity);
        for index in 0..count {
            let value = self.evaluator.binary(
                operator,
                lane,
                self.evaluator.field(left, index)?,
                self.evaluator.field(right, index)?,
                Overflow::Wrapping,
            )?;
            let value = if let Some(mask) = mask {
                let Scalar::Boolean(condition) = value.as_scalar()? else {
                    return Err("source SIMD comparison did not produce a condition".into());
                };
                Constant::scalar(Scalar::Integer(if condition { mask } else { 0 }))
            } else {
                value
            };
            lanes.push(value);
        }
        self.evaluator.fields(&lanes, None)
    }
}

fn is_immediate(kind: Rvalue) -> bool {
    matches!(
        kind,
        Rvalue::Scalar(_)
            | Rvalue::InlineConstant(_)
            | Rvalue::InlineInstance(_)
            | Rvalue::Constant(_)
            | Rvalue::AssociatedConstant(_)
    )
}

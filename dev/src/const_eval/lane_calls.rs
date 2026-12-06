//! Execute authenticated SIMD calls over the actual constant array fields.
use super::{Constant, Failure, Frame, Machine, code::Code, executed_calls::Answer};
use crate::{
    body::ir::{Rvalue, ValueId},
    lex::token::Punctuation,
    sema::{
        compiler_items::{
            LaneReduction, SHUFFLE_BOUND, SHUFFLE_CONSTANT, SHUFFLE_INDEX, SimdOperation,
            SimdSelection, checked_lane_index,
        },
        model::{Declarations, Scalar},
        values::Overflow,
    },
    syntax::ast::Unary,
    types::{Primitive, TypeId, aggregate::SimdShape, instance::Instance},
};
mod address_lanes;
mod mask_values;
mod math_lanes;
mod memory_lanes;
use mask_values::mask_lane;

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
        let inputs = checked_arguments(
            self.evaluator.facts(),
            body,
            frame,
            position,
            target,
            &selected,
        )?;
        let value = match selected.operation {
            SimdOperation::MaskedMemory(operation) => {
                self.const_masked_memory(frame, &selected, inputs, operation)?
            }
            SimdOperation::Addresses(operation) => {
                self.const_address_lanes(frame, &selected, inputs, operation, target)?
            }
            _ => Some(self.execute_simd(body, frame, &selected, inputs)?),
        };
        let Some(value) = value else {
            return Ok(Some(Answer::Pending));
        };
        self.work.calls += 1;
        Ok(Some(Answer::Ready(value)))
    }

    fn execute_simd(
        &mut self,
        body: &Code,
        frame: &Frame,
        selected: &SimdSelection,
        inputs: &[ValueId],
    ) -> Result<Constant, Failure> {
        let facts = self.evaluator.facts();
        let operation = selected.operation;
        if let SimdOperation::FloatMath(operation) = operation {
            return self.const_float_math(frame, selected, inputs, operation);
        }
        if matches!(
            operation,
            SimdOperation::Extract { .. } | SimdOperation::Insert { .. }
        ) {
            let (_, count) = selected.accessed_lanes(facts)?;
            return self.const_simd_access(body, frame, selected, inputs, count);
        }
        if matches!(
            operation,
            SimdOperation::Reduce { .. } | SimdOperation::Bitmask
        ) {
            let [input] = *inputs else {
                return Err("source SIMD mask operation lost its input".into());
            };
            return self.const_simd_mask(selected, Self::value(frame, input)?);
        }
        if let SimdOperation::Cast { saturating } = operation {
            return self.const_simd_conversion(frame, selected, inputs, saturating);
        }
        if let SimdOperation::ReduceLanes(operation) = operation {
            return self.const_simd_fold(frame, selected, operation, inputs);
        }
        let lanes = match (inputs, selected.inputs()) {
            (&[first, second, third], _) => {
                self.const_simd_ternary(body, frame, selected, [first, second, third])?
            }
            (&[input], _)
                if matches!(
                    operation,
                    SimdOperation::Neg | SimdOperation::Abs | SimdOperation::Bits(_)
                ) =>
            {
                let (lane, primitive, count) = selected.arithmetic_lanes(facts)?;
                self.const_simd_unary(
                    operation,
                    lane,
                    primitive,
                    count,
                    Self::value(frame, input)?,
                )?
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
                    matches!(operation, SimdOperation::Saturate { .. }),
                )?
            }
            _ => return Err("source SIMD call has a different operand count".into()),
        };
        self.evaluator.fields(&[lanes], None)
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
            SimdOperation::Funnel { right } => {
                let (_, primitive, count) = selected.arithmetic_lanes(facts)?;
                let (_, width) = primitive
                    .integer()
                    .ok_or("SIMD funnel shift lost its lane width")?;
                self.const_funnel_lanes(
                    [
                        Self::value(frame, first)?,
                        Self::value(frame, second)?,
                        Self::value(frame, third)?,
                    ],
                    (count, u32::from(width)),
                    right,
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
                SelectMask::Vector { lanes, true_bits } => mask_lane(
                    self.evaluator.field(lanes, index)?,
                    true_bits,
                    "source simd_select mask lane must be zero or all ones",
                )?,
            };
            let source = if choose_true { yes } else { no };
            lanes.push(self.evaluator.field(source, index)?);
        }
        self.evaluator.fields(&lanes, None)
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

    fn const_funnel_lanes(
        &mut self,
        [high, low, counts]: [Constant; 3],
        (count, width): (u64, u32),
        right: bool,
    ) -> Result<Constant, Failure> {
        let capacity = usize::try_from(count).map_err(|_| "SIMD lane count overflow")?;
        self.charge(capacity)?;
        let high = self.evaluator.field(high, 0)?;
        let low = self.evaluator.field(low, 0)?;
        let counts = self.evaluator.field(counts, 0)?;
        let mask = u128::MAX >> (128 - width);
        let mut result = Vec::with_capacity(capacity);
        for lane in 0..count {
            let high = super::values::integer(self.evaluator.field(high, lane)?)? & mask;
            let low = super::values::integer(self.evaluator.field(low, lane)?)? & mask;
            let amount = super::values::integer(self.evaluator.field(counts, lane)?)?;
            let amount = u32::try_from(amount)
                .ok()
                .filter(|&amount| amount < width)
                .ok_or(Failure::Fault("constant shift amount is out of range"))?;
            let bits = match (right, amount) {
                (false, 0) => high,
                (true, 0) => low,
                (false, amount) => (high << amount) | (low >> (width - amount)),
                (true, amount) => (low >> amount) | (high << (width - amount)),
            };
            result.push(Constant::scalar(Scalar::Integer(bits & mask)));
        }
        self.evaluator.fields(&result, None)
    }

    fn const_simd_unary(
        &mut self,
        operation: SimdOperation,
        lane: TypeId,
        primitive: Primitive,
        count: u64,
        input: Constant,
    ) -> Result<Constant, Failure> {
        let capacity = usize::try_from(count).map_err(|_| "SIMD lane count overflow")?;
        self.charge(capacity)?;
        let source = self.evaluator.field(input, 0)?;
        let mut lanes = Vec::with_capacity(capacity);
        for index in 0..count {
            let value = self.evaluator.field(source, index)?;
            let value = match operation {
                SimdOperation::Abs => {
                    let Scalar::Float(bits) = value.as_scalar()? else {
                        return Err(
                            "source SIMD absolute value requires a floating-point lane".into()
                        );
                    };
                    Constant::scalar(Scalar::Float(bits.abs()))
                }
                SimdOperation::Bits(effect) => {
                    let (_, width) = primitive
                        .integer()
                        .ok_or("SIMD bit operation lost its lane width")?;
                    let bits = super::values::integer(value)?;
                    let bits = effect
                        .evaluate(width, bits, false)
                        .ok_or("invalid constant SIMD bit operation")?;
                    Constant::scalar(Scalar::Integer(bits))
                }
                _ => self
                    .evaluator
                    .unary(Unary::Negate, lane, value, false, Overflow::Wrapping)?,
            };
            lanes.push(value);
        }
        self.evaluator.fields(&lanes, None)
    }

    fn const_simd_conversion(
        &mut self,
        frame: &Frame,
        selected: &SimdSelection,
        inputs: &[ValueId],
        saturating: bool,
    ) -> Result<Constant, Failure> {
        let conversion = selected.conversion_lanes(self.evaluator.facts())?;
        let [input] = *inputs else {
            return Err("source SIMD cast lost its input".into());
        };
        let vector = self.evaluator.field(Self::value(frame, input)?, 0)?;
        let source = TypeId::primitive(conversion.source);
        let target = TypeId::primitive(conversion.target);
        let capacity = usize::try_from(conversion.count).map_err(|_| "SIMD lane count overflow")?;
        self.charge(capacity)?;
        let mut converted = Vec::with_capacity(capacity);
        for lane in 0..conversion.count {
            let value = self.evaluator.field(vector, lane)?;
            let value =
                if !saturating && conversion.kind == crate::sema::model::Cast::FloatToInteger {
                    self.evaluator
                        .unchecked_float_to_integer(source, target, value)?
                } else {
                    self.evaluator
                        .cast(conversion.kind, source, target, value)?
                };
            converted.push(value);
        }
        let array = self.evaluator.fields(&converted, None)?;
        self.evaluator.fields(&[array], None)
    }

    fn const_simd_fold(
        &mut self,
        frame: &Frame,
        selected: &SimdSelection,
        operation: LaneReduction,
        inputs: &[ValueId],
    ) -> Result<Constant, Failure> {
        let (lane, count) = selected.reduction_lanes(self.evaluator.facts(), operation)?;
        self.charge(usize::try_from(count).map_err(|_| "SIMD lane count overflow")?)?;
        let Some((&vector, seed)) = inputs.split_first() else {
            return Err("source SIMD reduction lost its vector".into());
        };
        let vector = self.evaluator.field(Self::value(frame, vector)?, 0)?;
        let mut result = match seed {
            [seed] if operation.seeded() => Self::value(frame, *seed)?,
            [] if !operation.seeded() => self.evaluator.field(vector, 0)?,
            _ => return Err("source SIMD reduction changed its seed".into()),
        };
        for index in u64::from(!operation.seeded())..count {
            let value = self.evaluator.field(vector, index)?;
            let combined = self.evaluator.binary(
                operation.operator(),
                lane,
                result,
                value,
                Overflow::Wrapping,
            )?;
            result = if matches!(operation, LaneReduction::Min | LaneReduction::Max) {
                match combined.as_scalar()? {
                    Scalar::Boolean(true) => result,
                    Scalar::Boolean(false) => value,
                    _ => return Err("source SIMD extrema did not produce a comparison".into()),
                }
            } else {
                combined
            };
        }
        Ok(result)
    }

    fn const_simd_pairs(
        &mut self,
        operator: Punctuation,
        lane: TypeId,
        count: u64,
        [left, right]: [Constant; 2],
        mask: Option<u128>,
        saturating: bool,
    ) -> Result<Constant, Failure> {
        let capacity = usize::try_from(count).map_err(|_| "SIMD lane count overflow")?;
        self.charge(capacity)?;
        let left = self.evaluator.field(left, 0)?;
        let right = self.evaluator.field(right, 0)?;
        let overflow = if matches!(
            operator,
            Punctuation::ShiftLeft
                | Punctuation::ShiftRight
                | Punctuation::Slash
                | Punctuation::Percent
        ) {
            Overflow::Checked
        } else {
            Overflow::Wrapping
        };
        let mut lanes = Vec::with_capacity(capacity);
        for index in 0..count {
            let a = self.evaluator.field(left, index)?;
            let b = self.evaluator.field(right, index)?;
            let value = if saturating {
                self.evaluator.saturating_integer(operator, lane, a, b)?
            } else {
                self.evaluator.binary(operator, lane, a, b, overflow)?
            };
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

pub(super) fn checked_arguments<'a>(
    facts: &Declarations,
    body: &'a Code,
    frame: &Frame,
    position: u32,
    target: Instance,
    selected: &SimdSelection,
) -> Result<&'a [ValueId], Failure> {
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
    Ok(inputs)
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

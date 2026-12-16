use super::simd::{MAX_UNROLLED_SHUFFLE, shuffle_index};
use super::{
    Body, BodyCrate, Cast, Graph, HashMap, Instruction, Intrinsic, IntrinsicOp, LocalId, LocalRole,
    Place, Primitive, Result, Rvalue, Shape, ValueId,
};
use crate::names::types::constants::{
    Sequence, Value as Constant, cast, integer_binary, integer_unary,
};
use crate::names::types::declarations::traits::constants::ConstantOperand;
use crate::names::types::x86_intrinsics::{OperandType, Operation};

#[derive(Clone, Copy)]
pub(super) enum CheckedOperand {
    Lane(u32),
    Shuffle(u32),
    X86([u8; 4]),
}

#[derive(Default)]
struct ImmediateWork {
    values: HashMap<ValueId, Option<u128>>,
    pending: Vec<(ValueId, bool)>,
    initializers: HashMap<LocalId, Option<ValueId>>,
    indexed: bool,
}

impl ImmediateWork {
    fn clear(&mut self) {
        self.values.clear();
        self.initializers.clear();
        self.indexed = false;
    }
}

impl BodyCrate {
    pub(super) fn check_intrinsic_operands(
        &self,
        graph: &Graph,
    ) -> Result<HashMap<usize, CheckedOperand>> {
        let mut indices = HashMap::default();
        if !self.intrinsics.iter().any(|entry| match entry.operation {
            IntrinsicOp::SimdLane(op, _) => op.source().simd_immediate().is_some(),
            IntrinsicOp::SimdShuffle { .. } => true,
            IntrinsicOp::X86(operation) => operation.instruction().has_immediate(),
            _ => false,
        }) {
            return Ok(indices);
        }
        let mut shuffle_maxima = HashMap::default();
        let mut scalar_work = ImmediateWork::default();
        let model = &self.model;
        for body in &model.bodies {
            scalar_work.clear();
            for block in model.blocks(body) {
                for statement in model.statements(block) {
                    let Instruction::Eval(call) = statement.kind else {
                        continue;
                    };
                    let Rvalue::Call { callee, args, .. } = model.value(body, call).kind else {
                        continue;
                    };
                    let item = self.types.callable_leaf(model.value(body, callee).ty);
                    let Some(intrinsic) = self
                        .callable_in(body.def, item)
                        .and_then(|def| Intrinsic::get(&self.intrinsics, def))
                    else {
                        continue;
                    };
                    let site = body.source.child(statement.source);
                    match intrinsic.operation {
                        IntrinsicOp::SimdLane(operation, lanes)
                            if operation.source().simd_immediate().is_some() =>
                        {
                            let value = self.evaluated_operand(body, model.call_operands(args)[1]);
                            let Some(Constant::Scalar(bits)) = value else {
                                return Err(graph.type_diagnostic(
                                    site,
                                    "SIMD lane index must be a constant operand",
                                ));
                            };
                            let bits = u128::from_ne_bytes(bits);
                            if bits >= u128::from(lanes) {
                                return Err(
                                    graph.type_diagnostic(site, "SIMD lane index is out of bounds")
                                );
                            }
                            indices.insert(
                                body.values.first() + call.index(),
                                CheckedOperand::Lane(u32::try_from(bits)?),
                            );
                        }
                        IntrinsicOp::SimdShuffle { input, output, .. } => {
                            let value = self.evaluated_operand(body, model.call_operands(args)[2]);
                            let Some(Constant::Product(index)) = value else {
                                return Err(graph.type_diagnostic(
                                    site,
                                    "SIMD shuffle indices must be a constant operand",
                                ));
                            };
                            let maximum = *shuffle_maxima
                                .entry(index)
                                .or_insert_with(|| self.shuffle_max(index));
                            let Some(maximum) = maximum else {
                                return Err(graph.type_diagnostic(
                                    site,
                                    "SIMD shuffle index vector has an uninitialized lane",
                                ));
                            };
                            if maximum >= 2 * u32::from(input) {
                                return Err(graph
                                    .type_diagnostic(site, "SIMD shuffle index is out of bounds"));
                            }
                            if output <= MAX_UNROLLED_SHUFFLE {
                                indices.insert(
                                    body.values.first() + call.index(),
                                    CheckedOperand::Shuffle(index),
                                );
                            }
                        }
                        IntrinsicOp::X86(operation) if operation.instruction().has_immediate() => {
                            let inputs = model.call_operands(args);
                            let mut checked = [0; 4];
                            let mut immediates = checked.iter_mut();
                            for (kind, &input) in operation.instruction().inputs.iter().zip(inputs)
                            {
                                let OperandType::Immediate(kind) = kind else {
                                    continue;
                                };
                                let Some(bits) =
                                    self.integer_immediate(body, input, &mut scalar_work)
                                else {
                                    return Err(graph.type_diagnostic(
                                        site,
                                        "x86 intrinsic immediate must be a constant operand",
                                    ));
                                };
                                let Some(byte) = kind.checked(bits) else {
                                    return Err(graph.type_diagnostic(
                                        site,
                                        "x86 intrinsic immediate is out of range",
                                    ));
                                };
                                *immediates
                                    .next()
                                    .ok_or(crate::names::Missing("immediate operand"))? = byte;
                            }
                            if operation == Operation::Prefetch {
                                let def = self
                                    .instance_names
                                    .get(&body.def)
                                    .map_or(body.def, |&(def, _)| def);
                                checked[3] = u8::from(
                                    self.target_features
                                        .as_ref()
                                        .and_then(|features| features.get(&def))
                                        .is_some_and(|features| features.enables("prfchw")),
                                );
                            }
                            indices.insert(
                                body.values.first() + call.index(),
                                CheckedOperand::X86(checked),
                            );
                        }
                        _ => {}
                    }
                }
            }
        }
        Ok(indices)
    }

    fn shuffle_max(&self, index: u32) -> Option<u32> {
        match self.shuffle_lanes(index)? {
            Sequence::Fields(lanes) => lanes
                .iter()
                .try_fold(0, |max, &lane| Some(max.max(shuffle_index(lane)?))),
            Sequence::Repeat(lane, _) => shuffle_index(lane),
            Sequence::Union(..) => None,
        }
    }

    fn integer_immediate(
        &self,
        body: &Body,
        input: ValueId,
        work: &mut ImmediateWork,
    ) -> Option<u128> {
        let input = self.immediate_source(body, input);
        work.pending.push((input, false));
        while let Some((index, ready)) = work.pending.pop() {
            if work.values.contains_key(&index) {
                continue;
            }
            let ty = |id| self.types.get(self.model.value(body, id).ty);
            let value = match self.model.value(body, index).kind {
                Rvalue::Unary(op, operand, literal) => {
                    let operand = self.immediate_source(body, operand);
                    match ty(operand) {
                        Shape::Primitive(Primitive::Integer(kind))
                            if operand.index() < index.index() =>
                        {
                            if !ready {
                                work.pending.extend([(index, true), (operand, false)]);
                                continue;
                            }
                            work.values[&operand]
                                .and_then(|value| integer_unary(op, kind, value, literal))
                        }
                        _ => None,
                    }
                }
                Rvalue::Binary(op, left, right) => {
                    let left = self.immediate_source(body, left);
                    let right = self.immediate_source(body, right);
                    match (ty(left), ty(right)) {
                        (
                            Shape::Primitive(Primitive::Integer(a)),
                            Shape::Primitive(Primitive::Integer(b)),
                        ) if left.index() < index.index() && right.index() < index.index() => {
                            if !ready {
                                work.pending
                                    .extend([(index, true), (right, false), (left, false)]);
                                continue;
                            }
                            work.values[&left]
                                .zip(work.values[&right])
                                .and_then(|(left, right)| {
                                    integer_binary(op, a, b, left, right, false).ok()
                                })
                        }
                        _ => None,
                    }
                }
                Rvalue::Cast(Cast::IntegerToInteger, operand) => {
                    let operand = self.immediate_source(body, operand);
                    match (ty(operand), ty(index)) {
                        (
                            Shape::Primitive(from @ Primitive::Integer(_)),
                            Shape::Primitive(to @ Primitive::Integer(_)),
                        ) if operand.index() < index.index() => {
                            if !ready {
                                work.pending.extend([(index, true), (operand, false)]);
                                continue;
                            }
                            work.values[&operand].map(|bits| cast(from, to, bits))
                        }
                        _ => None,
                    }
                }
                Rvalue::Read(Place::Local(local), _) => {
                    let source = self
                        .immediate_initializer(body, local, work)
                        .map(|value| self.immediate_source(body, value));
                    match source {
                        Some(source) if source.index() < index.index() => {
                            if !ready {
                                work.pending.extend([(index, true), (source, false)]);
                                continue;
                            }
                            work.values[&source]
                        }
                        _ => None,
                    }
                }
                _ => match self.evaluated_operand(body, index) {
                    Some(Constant::Scalar(bits)) => Some(u128::from_ne_bytes(bits)),
                    _ => None,
                },
            };
            work.values.insert(index, value);
        }
        work.values[&input]
    }

    fn immediate_initializer(
        &self,
        body: &Body,
        local: LocalId,
        work: &mut ImmediateWork,
    ) -> Option<ValueId> {
        let binding = &self.model.locals(body)[local.index()];
        if binding.mutable || !matches!(binding.role, LocalRole::Binding { initialized: true }) {
            return None;
        }
        if !work.indexed {
            for block in self.model.blocks(body) {
                for statement in self.model.statements(block) {
                    let Instruction::Store(Place::Local(local), value) = statement.kind else {
                        continue;
                    };
                    let binding = &self.model.locals(body)[local.index()];
                    if !binding.mutable
                        && matches!(binding.role, LocalRole::Binding { initialized: true })
                    {
                        work.initializers
                            .entry(local)
                            .and_modify(|value| *value = None)
                            .or_insert(Some(value));
                    }
                }
            }
            work.indexed = true;
        }
        work.initializers.get(&local).copied().flatten()
    }

    pub(super) fn shuffle_lanes(&self, index: u32) -> Option<Sequence<'_>> {
        let data = self.data.as_ref()?;
        let (_, Sequence::Fields([Constant::Product(lanes)])) = data.product(index) else {
            return None;
        };
        Some(data.product(*lanes).1)
    }

    fn immediate_source(&self, body: &Body, mut index: ValueId) -> ValueId {
        loop {
            let kind = self.model.value(body, index).kind;
            match kind {
                Rvalue::Constrain(operand) | Rvalue::Read(Place::Temporary(operand), _)
                    if operand.index() < index.index() =>
                {
                    index = operand;
                }
                _ => return index,
            }
        }
    }

    pub(super) fn evaluated_operand(&self, body: &Body, index: ValueId) -> Option<Constant> {
        let kind = self
            .model
            .value(body, self.immediate_source(body, index))
            .kind;
        let value = match kind {
            Rvalue::Immediate(bits) => {
                return Some(Constant::Scalar(u128::from(bits).to_ne_bytes()));
            }
            Rvalue::Scalar(scalar) => {
                return Some(Constant::Scalar(self.scalars[scalar as usize].bits));
            }
            Rvalue::ImportedScalar(scalar) => {
                return Some(Constant::Scalar(self.imported_scalars[scalar as usize]));
            }
            _ => self.data.as_ref()?,
        };
        let value = match kind {
            Rvalue::Constant(def) => value.named(def).ok()?.value,
            Rvalue::InlineConstant(source) => value.inline_value(body.def, source)?.1,
            Rvalue::ImportedInline(inline) => {
                *value.imported_inline.as_ref()?.get(&(body.def, inline))?
            }
            Rvalue::AssociatedConstant(_, source) => {
                value
                    .associated_value(body.def, ConstantOperand::Local(source))?
                    .1
            }
            Rvalue::ImportedAssociatedConstant(operand) => {
                value
                    .associated_value(body.def, ConstantOperand::Imported(operand))?
                    .1
            }
            Rvalue::AggregateArgument(argument) => {
                return value.arguments.get(argument as usize).copied();
            }
            _ => return None,
        };
        Some(value.value)
    }
}

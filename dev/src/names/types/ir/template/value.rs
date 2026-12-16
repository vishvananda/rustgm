use super::{
    BinaryOp, BorrowKind, Cast, Decode, Encode, FloatAssembly, Instance, MaskedMove,
    MemoryAssembly, Primitive, ReadKind, Rvalue, ScalarAssembly, ScalarKind, Shape, StreamingMove,
    TemplateStart, TypeId, TypedCrate, UnaryOp, Value, ValueId, WireResult,
};
use crate::names::Kind;
use crate::names::metadata::wire_index;
use crate::names::types::instances::InstanceConstant;
use crate::names::types::layout::OffsetStep;
use crate::on_demand::OnDemand;

impl Encode<'_> {
    pub(super) fn value(
        &mut self,
        value: &Rvalue,
        start: &TemplateStart,
        large_calls: &[(u32, u32)],
    ) -> WireResult<()> {
        match *value {
            Rvalue::Unit => self.row.byte(0),
            Rvalue::Aggregate(aggregate) => {
                self.row.byte(1);
                self.row.word(aggregate - start.aggregates);
            }
            Rvalue::Length(place) => {
                self.row.byte(2);
                self.place(place)?;
            }
            Rvalue::Immediate(bits) => {
                self.row.byte(3);
                self.row.word(bits);
            }
            Rvalue::Repeat(id) | Rvalue::Reify(id) | Rvalue::Constrain(id) => {
                self.row.byte(match value {
                    Rvalue::Repeat(_) => 4,
                    Rvalue::Reify(_) => 5,
                    _ => 6,
                });
                self.row.count(id.index())?;
            }
            Rvalue::Scalar(id) => {
                self.row.byte(7);
                self.row
                    .bits(u128::from_ne_bytes(self.typed.scalars[id as usize].bits));
            }
            Rvalue::ImportedScalar(id) => {
                self.row.byte(7);
                self.row.bits(u128::from_ne_bytes(
                    self.typed.imported_scalars[id as usize],
                ));
            }
            Rvalue::ConstParameter(def) | Rvalue::Function(def) | Rvalue::Constant(def) => {
                self.row.byte(match value {
                    Rvalue::ConstParameter(_) => 8,
                    Rvalue::Function(_) => 9,
                    _ => 10,
                });
                self.item(def);
            }
            Rvalue::Read(place, kind) => {
                self.row.byte(11);
                self.place(place)?;
                self.row.byte(kind as u8);
            }
            Rvalue::Borrow(place, kind) => {
                self.row.byte(12);
                self.place(place)?;
                self.row.byte(kind as u8);
            }
            Rvalue::Unary(operator, id, checked) => {
                self.row.byte(13);
                self.row.byte(operator as u8);
                self.row.count(id.index())?;
                self.row.byte(checked.into());
            }
            Rvalue::Binary(operator, left, right) => {
                self.row.byte(14);
                self.row.string(operator.spelling())?;
                self.row.count(left.index())?;
                self.row.count(right.index())?;
            }
            Rvalue::Cast(cast, id) => {
                self.row.byte(15);
                self.row.byte(cast as u8);
                self.row.count(id.index())?;
            }
            Rvalue::Call {
                signature,
                callee,
                args,
                symbolic_result,
                forward_call_arguments,
                index_result,
            } => {
                self.row.byte(16);
                self.ty(signature);
                self.row.count(callee.index())?;
                let (first, count) = args.bounds(large_calls);
                self.row.word(first - start.arguments);
                if matches!(
                    self.typed.types.get(signature),
                    Shape::Function { variadic: true, .. }
                ) {
                    self.row.word(count);
                }
                self.row.byte(symbolic_result.into());
                self.row.byte(forward_call_arguments.into());
                self.row.byte(index_result.into());
            }
            Rvalue::Variant(variant) => {
                self.row.byte(17);
                let owner = self.typed.aggregates.variants[variant as usize].owner;
                self.row.word(
                    variant
                        - self.typed.aggregates.nominals[owner as usize]
                            .variants
                            .start,
                );
            }
            Rvalue::VariantTest(place, variant) => {
                self.row.byte(18);
                self.place(place)?;
                self.variant(variant);
            }
            Rvalue::RangeTest(place, range) => {
                self.row.byte(19);
                self.place(place)?;
                let ranks = self.typed.patterns.ranges[range as usize];
                self.row.bits(ranks.low);
                self.row.bits(ranks.high);
            }
            Rvalue::SliceTest(place, length, exact) => {
                self.row.byte(20);
                self.place(place)?;
                self.row.word(length);
                self.row.byte(exact.into());
            }
            Rvalue::TextTest(place, text) => {
                self.row.byte(21);
                self.place(place)?;
                self.row.bytes(self.typed.patterns.text.get(text))?;
            }
            Rvalue::TextLiteral(literal) => {
                self.row.byte(22);
                let file = self.graph.modules.file(self.source.file);
                file.arena.literals.with(&file.source, literal, |literal| {
                    if let Some((bytes, _)) = literal.text_bytes() {
                        self.row.bytes(&bytes)?;
                        Ok(())
                    } else {
                        Err("invalid literal in metadata body")
                    }
                })?;
            }
            Rvalue::InlineConstant(site) => {
                self.row.byte(23);
                self.row.word(self.inline.ordinal(site)?);
            }
            Rvalue::AssociatedConstant(_, site) => {
                let operand = self
                    .typed
                    .traits
                    .constants
                    .as_ref()
                    .and_then(|facts| facts.use_at(site))
                    .ok_or("metadata associated constant has no checked application")?;
                self.row.byte(24);
                super::super::super::metadata::write_constant_operand(
                    self.graph,
                    &self.typed.types,
                    self.exports,
                    self.types,
                    self.row,
                    operand,
                )?;
            }
            Rvalue::StreamingStore(op, address, input) => {
                self.row.byte(25);
                self.row.byte(op.tag());
                self.row.count(address.index())?;
                self.row.count(input.index())?;
            }
            Rvalue::StreamingLoad(op, address) => {
                self.row.byte(26);
                self.row.byte(op.tag());
                self.row.count(address.index())?;
            }
            Rvalue::ScalarAssembly(op, inputs) => {
                self.row.byte(27);
                self.row.byte(op.tag());
                for operand in inputs.into_iter().flatten() {
                    self.row.count(operand.index())?;
                }
            }
            Rvalue::CpuId(leaf, subleaf) => {
                self.row.byte(28);
                self.row.count(leaf.index())?;
                self.row.count(subleaf.index())?;
            }
            Rvalue::DivideWide(inputs) => {
                self.row.byte(31);
                for input in inputs {
                    self.row.count(input.index())?;
                }
            }
            Rvalue::MemoryAssembly(op, first) => {
                self.row.byte(32);
                self.row.byte(op.tag());
                self.row.word(first - start.arguments);
            }
            Rvalue::AssemblySymbol(def) => {
                self.row.byte(36);
                self.item(def);
            }
            Rvalue::InlineAssembly(template, first) => {
                self.row.byte(34);
                self.row.word(first - start.arguments);
                self.write_inline_assembly(template)?;
            }
            Rvalue::InlineOutput(packet, index) => {
                self.row.byte(35);
                self.row.count(packet.index())?;
                self.row.byte(index);
            }
            Rvalue::FloatAssembly(op, inputs) => {
                self.row.byte(33);
                self.row.byte(op.tag());
                for input in inputs.into_iter().flatten() {
                    self.row.count(input.index())?;
                }
            }
            Rvalue::MaskedAssembly(op, inputs) => {
                self.row.byte(29);
                self.row.byte(op.tag());
                for input in inputs.into_iter().flatten() {
                    self.row.count(input.index())?;
                }
            }
            Rvalue::LayoutOffset(owner, start, count) => {
                self.row.byte(30);
                self.ty(owner);
                self.row.word(count);
                for step in &self.offset_steps[start as usize..(start + count) as usize] {
                    self.row.word(step.variant);
                    self.row.word(step.field);
                }
            }
            _ => return Err("value is outside the metadata body profile"),
        }
        Ok(())
    }
}

impl Decode<'_, '_, '_> {
    pub(super) fn check_streaming_value(
        &self,
        value: &Value,
        previous: &[Value],
    ) -> WireResult<()> {
        use crate::assembly::OperandKind::{
            Float32, Float64, Int32, Int64, Vector16, Vector32, Vector64,
        };
        let shape = |value: ValueId| {
            previous
                .get(value.index())
                .map(|value| self.typed.types.get(value.ty))
        };
        let (op, address, input) = match value.kind {
            Rvalue::StreamingStore(op, address, input) => (op, address, shape(input)),
            Rvalue::StreamingLoad(op, address) => {
                (op, address, Some(self.typed.types.get(value.ty)))
            }
            _ => return Ok(()),
        };
        if !matches!(shape(address), Some(Shape::Pointer(_, pointee)) if self.typed.types.sized(pointee))
        {
            return Err("invalid metadata streaming assembly address");
        }
        let kind = op.describe().operand;
        match (kind, input) {
            (Int32 | Int64, Some(Shape::Primitive(Primitive::Integer(width))))
                if width.width() == kind.bytes() * 8 =>
            {
                Ok(())
            }
            // Aggregate register operands have already been checked against
            // their SIMD layout by the producer.
            (Float32 | Float64 | Vector16 | Vector32 | Vector64, Some(Shape::Aggregate(..)))
            | (Float32, Some(Shape::Primitive(Primitive::Float(crate::numeric::FloatType::F32))))
            | (Float64, Some(Shape::Primitive(Primitive::Float(crate::numeric::FloatType::F64)))) => {
                Ok(())
            }
            _ => Err("invalid metadata streaming assembly value"),
        }
    }

    pub(super) fn check_scalar_assembly(
        &self,
        value: &Value,
        previous: &[Value],
    ) -> WireResult<()> {
        use crate::numeric::IntType;

        let Rvalue::ScalarAssembly(op, [first, second]) = value.kind else {
            unreachable!()
        };
        let types = &self.typed.types;
        let shape = |input: Option<ValueId>| {
            input
                .and_then(|id| previous.get(id.index()))
                .map(|value| types.get(value.ty))
        };
        let integer = |input, bits| matches!(shape(input), Some(Shape::Primitive(Primitive::Integer(kind))) if kind.width() == bits);

        let valid = match op {
            ScalarAssembly::ReadFlags => value.ty == Primitive::Integer(IntType::U64).ty(),
            ScalarAssembly::WriteFlags => {
                value.ty == super::super::super::store::UNIT && integer(first, 64)
            }
            ScalarAssembly::Bit(_, wide) => {
                value.ty == Primitive::Integer(IntType::U8).ty()
                    && matches!(shape(first), Some(Shape::Pointer(_, pointee)) if types.sized(pointee))
                    && integer(second, if wide { 64 } else { 32 })
            }
            ScalarAssembly::RegisterBarrier { .. } => {
                matches!(types.get(value.ty), Shape::Tuple(fields)
                if types.lists.get(fields).len() == op.arity()
                    && types.lists.get(fields).iter().zip([first, second]).all(|(&ty, input)| {
                        types.general_register_value(ty)
                            && input.and_then(|id| previous.get(id.index())).is_some_and(|value| value.ty == ty)
                    }))
            }
        };
        valid
            .then_some(())
            .ok_or("invalid metadata scalar assembly operands")
    }

    pub(super) fn check_assembly_packet(
        &self,
        value: &Value,
        previous: &[Value],
    ) -> WireResult<()> {
        use crate::numeric::IntType;
        let (inputs, count, width) = match &value.kind {
            Rvalue::CpuId(leaf, subleaf) => (&[*leaf, *subleaf][..], 4, IntType::U32),
            Rvalue::DivideWide(inputs) => (&inputs[..], 2, IntType::U64),
            _ => unreachable!(),
        };
        let types = &self.typed.types;
        let word = Primitive::Integer(width).ty();
        let result = matches!(types.get(value.ty), Shape::Tuple(words) if types.lists.get(words) == &[word; 4][..count]);
        let input = |id: ValueId| {
            previous.get(id.index()).is_some_and(|value| {
            matches!(types.get(value.ty), Shape::Primitive(Primitive::Integer(kind)) if kind.width() == width.width())
        })
        };
        let message = if width == IntType::U32 {
            "invalid metadata CPUID operands"
        } else {
            "invalid metadata wide division operands"
        };
        (result && inputs.iter().copied().all(input))
            .then_some(())
            .ok_or(message)
    }

    pub(super) fn check_float_assembly(value: &Value, previous: &[Value]) -> WireResult<()> {
        let Rvalue::FloatAssembly(op, inputs) = value.kind else {
            unreachable!()
        };
        let ty = Primitive::Float(op.float()).ty();
        if value.ty != ty
            || !inputs.into_iter().flatten().all(|input| {
                previous
                    .get(input.index())
                    .is_some_and(|value| value.ty == ty)
            })
        {
            return Err("invalid metadata floating-point assembly operands");
        }
        Ok(())
    }

    pub(super) fn check_memory_assembly(
        &self,
        op: MemoryAssembly,
        ty: TypeId,
        inputs: &[ValueId],
        previous: &[Value],
    ) -> WireResult<()> {
        let types = &self.typed.types;
        let mut pointers = [ty; 2];
        for (index, (&id, role)) in inputs.iter().zip(op.operands()).enumerate() {
            let input = previous
                .get(id.index())
                .ok_or("invalid metadata repeat operand")?;
            let bits = role.bits();
            match types.get(input.ty) {
                Shape::Pointer(_, pointee) if bits.is_empty() && types.sized(pointee) => {
                    pointers[index - 1] = input.ty;
                }
                Shape::Primitive(Primitive::Integer(width)) if bits.contains(&width.width()) => {}
                _ => return Err("invalid metadata repeat operand type"),
            }
        }
        let valid = if op.outputs() == 0 {
            ty == super::super::super::store::UNIT
        } else {
            matches!(types.get(ty), Shape::Tuple(words) if types.lists.get(words) == &pointers[usize::from(op.retained() == 2)..][..op.outputs()])
        };
        valid
            .then_some(())
            .ok_or("invalid metadata repeat result type")
    }

    pub(super) fn check_masked_assembly(
        &self,
        value: &Value,
        previous: &[Value],
    ) -> WireResult<()> {
        use crate::assembly::MaskedMode;
        let Rvalue::MaskedAssembly(op, [address, mask, source]) = value.kind else {
            unreachable!()
        };
        let types = &self.typed.types;
        let input = |value: Option<ValueId>| {
            value
                .and_then(|id| previous.get(id.index()))
                .map(|v| types.get(v.ty))
        };
        let (_, mode, _) = op.describe();
        let result = if mode == MaskedMode::Store {
            value.ty == super::super::super::store::UNIT
        } else {
            matches!(types.get(value.ty), Shape::Aggregate(..))
        };
        (result
            && matches!(input(address), Some(Shape::Pointer(_, pointee)) if types.sized(pointee))
            && matches!(input(mask), Some(Shape::Primitive(Primitive::Integer(width))) if width.width() == 8)
            && (mode == MaskedMode::Zero || matches!(input(source), Some(Shape::Aggregate(..)))))
            .then_some(()).ok_or("invalid metadata masked assembly operands")
    }

    pub(super) fn value(
        &mut self,
        ty: TypeId,
        large_calls: &mut Vec<(u32, u32)>,
        offset_steps: &mut OnDemand<Vec<OffsetStep>>,
    ) -> WireResult<Rvalue> {
        let projections = self.bounds.projections;
        Ok(match self.input.row.byte()? {
            0 => Rvalue::Unit,
            1 => Rvalue::Aggregate(wire_index(self.index(self.bounds.aggregates)?)?),
            2 => Rvalue::Length(self.place(projections)?),
            3 => Rvalue::Immediate(self.input.row.word()?),
            4 => Rvalue::Repeat(self.value_id()?),
            5 => Rvalue::Reify(self.value_id()?),
            6 => Rvalue::Constrain(self.value_id()?),
            7 => {
                let bits = self.input.row.bits()?.to_ne_bytes();
                if ScalarKind::of_type(&self.typed.types, ty).is_none() {
                    return Err("invalid metadata scalar operand type");
                }
                let id = wire_index(self.typed.imported_scalars.len())?;
                self.typed.imported_scalars.push(bits);
                Rvalue::ImportedScalar(id)
            }
            tag @ (8..=10) => {
                let def = self.item()?;
                match (tag, self.item_kind(def)) {
                    (8, Kind::Generic) => Rvalue::ConstParameter(def),
                    (9, Kind::Function | Kind::Constructor | Kind::Variant) => {
                        Rvalue::Function(def)
                    }
                    (10, Kind::Const) => Rvalue::Constant(def),
                    _ => return Err("invalid metadata value declaration"),
                }
            }
            11 => {
                let place = self.place(projections)?;
                let kind = self.variant(&[
                    ReadKind::Copy,
                    ReadKind::Move,
                    ReadKind::SliceCursor,
                    ReadKind::CoercionField,
                ])?;
                Rvalue::Read(place, kind)
            }
            12 => {
                let place = self.place(projections)?;
                let kind = self.variant(BORROWS)?;
                Rvalue::Borrow(place, kind)
            }
            13 => {
                let operator = self.variant(UNARY)?;
                Rvalue::Unary(operator, self.value_id()?, self.input.row.boolean()?)
            }
            14 => {
                let operator = BinaryOp::parse(self.input.row.string()?)
                    .ok_or("invalid metadata binary operator")?;
                Rvalue::Binary(operator, self.value_id()?, self.value_id()?)
            }
            15 => {
                let cast = self.variant(CASTS)?;
                Rvalue::Cast(cast, self.value_id()?)
            }
            16 => self.call(large_calls)?,
            17 => Rvalue::Variant(self.input.row.word()?),
            18 => {
                let place = self.place(projections)?;
                self.test_owner = Some(self.ty()?);
                Rvalue::VariantTest(place, self.input.row.word()?)
            }
            19 => {
                let place = self.place(projections)?;
                let low = self.input.row.bits()?;
                let high = self.input.row.bits()?;
                if low > high {
                    return Err("invalid metadata pattern range");
                }
                let id = wire_index(self.typed.patterns.ranges.len())?;
                self.typed
                    .patterns
                    .ranges
                    .push(crate::names::types::patterns::ranks::Ranks { low, high });
                Rvalue::RangeTest(place, id)
            }
            20 => Rvalue::SliceTest(
                self.place(projections)?,
                self.input.row.word()?,
                self.input.row.boolean()?,
            ),
            21 => {
                let place = self.place(projections)?;
                let text = self.typed.patterns.text.intern(self.input.row.bytes()?);
                Rvalue::TextTest(place, text)
            }
            22 => {
                let bytes = self.input.row.bytes()?;
                if let Shape::Reference(false, _, pointee) = self.typed.types.get(ty)
                    && let Some(backing) = self.typed.byte_slice_backing(pointee, bytes.len())
                {
                    self.typed.types.intern(backing);
                }
                Rvalue::TextLiteral(self.typed.patterns.text.intern(bytes))
            }
            23 => {
                let ordinal = self.input.row.word()?;
                let id =
                    self.input
                        .inline(self.typed, ordinal, self.owner, self.inline_parent, ty)?;
                self.inline.push(id);
                Rvalue::ImportedInline(id)
            }
            24 => {
                let operand = super::super::super::metadata::read_constant_operand(
                    self.input,
                    self.typed,
                    |ty| {
                        if let Some((seen, roots)) = &mut self.roots
                            && seen.insert(ty)
                        {
                            roots.push(ty);
                        }
                    },
                )?;
                let id = self
                    .typed
                    .traits
                    .constants
                    .get_or_insert_with(Box::default)
                    .import_use(ty, operand)
                    .map_err(|missing| missing.0)?;
                Rvalue::ImportedAssociatedConstant(id)
            }
            25 if ty == super::super::super::store::UNIT => Rvalue::StreamingStore(
                self.streaming_operation(false)?,
                self.value_id()?,
                self.value_id()?,
            ),
            26 => Rvalue::StreamingLoad(self.streaming_operation(true)?, self.value_id()?),
            27 => {
                let op = ScalarAssembly::from_tag(self.input.row.byte()?)
                    .ok_or("invalid metadata scalar assembly instruction")?;
                let mut inputs = [None; 2];
                for input in &mut inputs[..op.arity()] {
                    *input = Some(self.value_id()?);
                }
                Rvalue::ScalarAssembly(op, inputs)
            }
            28 => Rvalue::CpuId(self.value_id()?, self.value_id()?),
            31 => Rvalue::DivideWide([self.value_id()?, self.value_id()?, self.value_id()?]),
            32 => {
                let op = MemoryAssembly::from_tag(self.input.row.byte()?)
                    .ok_or("invalid metadata repeat instruction")?;
                let first = self.input.row.word()?;
                Rvalue::MemoryAssembly(op, first)
            }
            34 => {
                let first = self.input.row.word()?;
                Rvalue::InlineAssembly(self.read_inline_assembly()?, first)
            }
            35 => Rvalue::InlineOutput(self.value_id()?, self.input.row.byte()?),
            36 => {
                let def = self.item()?;
                let valid = match self.item_kind(def) {
                    Kind::Static => ty == crate::names::types::store::UNIT,
                    Kind::Function => {
                        matches!(self.typed.types.get(ty), Shape::Item(target, ..) if target == def)
                    }
                    _ => false,
                };
                if !valid {
                    return Err("invalid metadata assembly symbol");
                }
                Rvalue::AssemblySymbol(def)
            }
            33 => {
                let op = FloatAssembly::from_tag(self.input.row.byte()?)
                    .ok_or("invalid metadata floating-point instruction")?;
                let mut inputs = [None; 3];
                for input in &mut inputs[..op.inputs()] {
                    *input = Some(self.value_id()?);
                }
                Rvalue::FloatAssembly(op, inputs)
            }
            29 => {
                let op = MaskedMove::from_tag(self.input.row.byte()?)
                    .ok_or("invalid metadata masked assembly instruction")?;
                let mut inputs = [None; 3];
                for input in &mut inputs[..op.inputs()] {
                    *input = Some(self.value_id()?);
                }
                Rvalue::MaskedAssembly(op, inputs)
            }
            30 if ty == Primitive::Integer(crate::numeric::IntType::Usize).ty() => {
                let owner = self.ty()?;
                let count = self.input.row.count(8)?;
                if count == 0 {
                    return Err("metadata offset_of has an empty field path");
                }
                let offset_steps = offset_steps.ensure();
                let start = wire_index(offset_steps.len())?;
                for _ in 0..count {
                    offset_steps.push(OffsetStep {
                        variant: self.input.row.word()?,
                        field: self.input.row.word()?,
                    });
                }
                Rvalue::LayoutOffset(owner, start, wire_index(count)?)
            }
            _ => return Err("invalid metadata body value"),
        })
    }

    fn streaming_operation(&mut self, load: bool) -> WireResult<StreamingMove> {
        StreamingMove::from_tag(self.input.row.byte()?)
            .filter(|op| op.describe().load == load)
            .ok_or("invalid metadata streaming assembly instruction")
    }

    fn variant<T: Copy>(&mut self, values: &[T]) -> WireResult<T> {
        values
            .get(self.input.row.byte()? as usize)
            .copied()
            .ok_or("invalid metadata body operation")
    }

    fn call(&mut self, large_calls: &mut Vec<(u32, u32)>) -> WireResult<Rvalue> {
        let signature = self.ty()?;
        let callee = self.value_id()?;
        let args = self.input.row.word()?;
        let Shape::Function {
            parameters,
            variadic,
            ..
        } = self.typed.types.get(signature)
        else {
            return Err("invalid metadata callee signature");
        };
        let fixed = self.typed.types.lists.get(parameters).len();
        let count = if variadic {
            self.input.row.word()? as usize
        } else {
            fixed
        };
        if count < fixed {
            return Err("metadata variadic call lacks its fixed arguments");
        }
        if (args as usize).saturating_add(count) > self.bounds.arguments {
            return Err("metadata call argument range out of bounds");
        }
        let symbolic_result = self.input.row.boolean()?;
        let forward_call_arguments = self.input.row.boolean()?;
        let index_result = self.input.row.boolean()?;
        Ok(Rvalue::Call {
            signature,
            callee,
            args: super::super::CallOperands::new(large_calls, args, wire_index(count)?)
                .map_err(|missing| missing.0)?,
            symbolic_result,
            forward_call_arguments,
            index_result,
        })
    }
}

impl From<InstanceConstant> for Rvalue {
    fn from(value: InstanceConstant) -> Self {
        match value {
            InstanceConstant::Scalar(id) => Self::Scalar(id),
            InstanceConstant::Variant(variant) => Self::Variant(variant),
            InstanceConstant::Aggregate(id) => Self::AggregateArgument(id),
        }
    }
}

impl Rvalue {
    pub(super) fn specialize(
        self,
        typed: &TypedCrate,
        instance: &Instance,
        ty: TypeId,
    ) -> crate::names::types::FactResult<Self> {
        Ok(match self {
            Self::ConstParameter(def) => instance.constant(def)?.into(),
            Self::Read(place, ReadKind::Move) if typed.types.is_copy(ty) => {
                Self::Read(place, ReadKind::Copy)
            }
            Self::LayoutOffset(owner, start, count) => {
                Self::LayoutOffset(instance.ty(owner), start, count)
            }
            Self::Call {
                signature,
                callee,
                args,
                symbolic_result,
                forward_call_arguments,
                index_result,
            } => Self::Call {
                signature: instance.ty(signature),
                callee,
                args,
                symbolic_result,
                forward_call_arguments,
                index_result,
            },
            _ => self,
        })
    }
}

const BORROWS: &[BorrowKind] = &[
    BorrowKind::Shared,
    BorrowKind::SharedCapturedPlace,
    BorrowKind::Mutable,
    BorrowKind::SharedReceiver,
    BorrowKind::SharedComparison,
    BorrowKind::MutableReceiver,
    BorrowKind::UniqueCapture,
    BorrowKind::MutableCapture,
    BorrowKind::RawShared,
    BorrowKind::RawMutable,
    BorrowKind::MutableCapturedPlace,
];

const UNARY: &[UnaryOp] = &[
    UnaryOp::Negate,
    UnaryOp::Not,
    UnaryOp::Deref,
    UnaryOp::Borrow,
    UnaryOp::BorrowMut,
    UnaryOp::RawConst,
    UnaryOp::RawMut,
    UnaryOp::Try,
    UnaryOp::Await,
];

const CASTS: &[Cast] = &[
    Cast::IntegerToInteger,
    Cast::EnumToInteger,
    Cast::IntegerToFloat,
    Cast::FloatToInteger,
    Cast::FloatToFloat,
    Cast::BoolToInteger,
    Cast::CharToInteger,
    Cast::U8ToChar,
    Cast::FunctionPointer,
    Cast::RawPointer,
    Cast::ReferenceUnsize,
    Cast::IntegerToPointer,
    Cast::PointerToInteger,
    Cast::FunctionToPointer,
    Cast::FunctionToInteger,
];

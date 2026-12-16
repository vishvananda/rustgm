use super::model::{Binary, Cmp, Convert};
use super::{
    BinaryOp, Builder, Callee, Cast, End, FloatType, Lower, Operand, Procedure, ScalarType,
    SignatureId, Slot, Symbol, Ty, TypeId,
};
use crate::names::source_bindings::{FloatBits, FloatMath, SourceIntrinsic};
use crate::names::types::ir::lowir::LowerResult;
use crate::source::Missing;

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) enum Runtime {
    Math(FloatMath, FloatType),
    Convert(FloatType, FloatType),
    QuadBinary(QuadBinary),
    QuadCompare(QuadCompare),
    IntToQuad(Ty, bool),
    QuadToInt(Ty, bool),
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) enum QuadBinary {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
}

#[derive(Clone, Copy, Eq, Hash, PartialEq)]
pub(super) enum QuadCompare {
    Equal,
    Less,
    Greater,
}

impl Runtime {
    pub(super) fn symbol(self) -> &'static str {
        use FloatType::{F16, F32, F64, F128};
        match self {
            Self::Math(operation, width) => operation.symbol(width),
            Self::Convert(F16, F32) => "__extendhfsf2",
            Self::Convert(F16, F64) => "__extendhfdf2",
            Self::Convert(F16, F128) => "__extendhftf2",
            Self::Convert(F32, F16) => "__truncsfhf2",
            Self::Convert(F64, F16) => "__truncdfhf2",
            Self::Convert(F128, F16) => "__trunctfhf2",
            Self::Convert(F32, F128) => "__extendsftf2",
            Self::Convert(F64, F128) => "__extenddftf2",
            Self::Convert(F128, F32) => "__trunctfsf2",
            Self::Convert(F128, F64) => "__trunctfdf2",
            Self::QuadBinary(op) => match op {
                QuadBinary::Add => "__addtf3",
                QuadBinary::Sub => "__subtf3",
                QuadBinary::Mul => "__multf3",
                QuadBinary::Div => "__divtf3",
                QuadBinary::Rem => "fmodf128",
            },
            Self::QuadCompare(op) => match op {
                QuadCompare::Equal => "__eqtf2",
                QuadCompare::Less => "__letf2",
                QuadCompare::Greater => "__getf2",
            },
            Self::IntToQuad(Ty::I32, true) => "__floatsitf",
            Self::IntToQuad(Ty::U32, false) => "__floatunsitf",
            Self::IntToQuad(Ty::I64, true) => "__floatditf",
            Self::IntToQuad(Ty::I64, false) => "__floatunditf",
            Self::IntToQuad(Ty::I128, true) => "__floattitf",
            Self::IntToQuad(Ty::I128, false) => "__floatuntitf",
            Self::QuadToInt(Ty::I32, true) => "__fixtfsi",
            Self::QuadToInt(Ty::U32, false) => "__fixunstfsi",
            Self::QuadToInt(Ty::I64, true) => "__fixtfdi",
            Self::QuadToInt(Ty::I64, false) => "__fixunstfdi",
            Self::QuadToInt(Ty::I128, true) => "__fixtfti",
            Self::QuadToInt(Ty::I128, false) => "__fixunstfti",
            _ => unreachable!("unsupported floating runtime signature"),
        }
    }

    fn shape(self) -> ([Ty; 3], usize, Ty) {
        match self {
            Self::Math(operation, kind) => {
                let ty = Ty::float(kind);
                let inputs = if operation == FloatMath::PowI {
                    [ty, Ty::I32, Ty::Void]
                } else {
                    [ty; 3]
                };
                (inputs, operation.arity(), ty)
            }
            Self::Convert(from, to) => ([Ty::float(from), Ty::Void, Ty::Void], 1, Ty::float(to)),
            Self::QuadBinary(_) => ([Ty::F128; 3], 2, Ty::F128),
            Self::QuadCompare(_) => ([Ty::F128; 3], 2, Ty::I32),
            Self::IntToQuad(ty, _) => ([ty, Ty::Void, Ty::Void], 1, Ty::F128),
            Self::QuadToInt(ty, _) => ([Ty::F128, Ty::Void, Ty::Void], 1, ty),
        }
    }
}

pub(in crate::names::types) fn owns_float_symbol(name: &str) -> bool {
    FloatMath::owns_symbol(name)
        || matches!(
            name,
            "fmodf128"
                | "__extendhfsf2"
                | "__extendhfdf2"
                | "__extendhftf2"
                | "__truncsfhf2"
                | "__truncdfhf2"
                | "__trunctfhf2"
                | "__extendsftf2"
                | "__extenddftf2"
                | "__trunctfsf2"
                | "__trunctfdf2"
                | "__addtf3"
                | "__subtf3"
                | "__multf3"
                | "__divtf3"
                | "__eqtf2"
                | "__letf2"
                | "__getf2"
                | "__floatsitf"
                | "__floatunsitf"
                | "__floatditf"
                | "__floatunditf"
                | "__floattitf"
                | "__floatuntitf"
                | "__fixtfsi"
                | "__fixunstfsi"
                | "__fixtfdi"
                | "__fixunstfdi"
                | "__fixtfti"
                | "__fixunstfti"
        )
}

impl Ty {
    pub(super) fn float(kind: FloatType) -> Self {
        match kind {
            FloatType::F16 => Self::F16,
            FloatType::F32 => Self::F32,
            FloatType::F64 => Self::F64,
            FloatType::F128 => Self::F128,
        }
    }

    pub(super) fn float_kind(self) -> Option<FloatType> {
        Some(match self {
            Self::F16 => FloatType::F16,
            Self::F32 => FloatType::F32,
            Self::F64 => FloatType::F64,
            Self::F128 => FloatType::F128,
            _ => return None,
        })
    }

    pub(super) fn wide_float(self) -> bool {
        matches!(self, Self::F16 | Self::F128)
    }

    pub(super) fn foreign_scalar(self) -> Self {
        match self {
            Self::F16 => Self::F32,
            Self::F128 => Self::V128,
            _ => self,
        }
    }
}

impl Builder {
    fn float_bridge_slot(&mut self) -> Slot {
        if let Some(slot) = self.float_bridge {
            return slot;
        }
        let slot = self.object(16, 16);
        self.float_bridge = Some(slot);
        slot
    }

    pub(super) fn pack_float(&mut self, ty: Ty, value: Operand) -> Operand {
        let carrier = ty.foreign_scalar();
        if carrier == ty {
            return value;
        }
        let slot = self.float_bridge_slot();
        if ty == Ty::F16 {
            let word = self.convert(Convert::ZExt, Ty::U32, Ty::F16, value);
            self.store(Ty::U32, word, slot);
        } else {
            self.store(ty, value, slot);
        }
        self.load(carrier, slot)
    }

    pub(super) fn unpack_float(&mut self, ty: Ty, value: Operand) -> Operand {
        let carrier = ty.foreign_scalar();
        if carrier == ty {
            return value;
        }
        let slot = self.float_bridge_slot();
        self.store(carrier, value, slot);
        self.load(ty, slot)
    }

    pub(super) fn float_bits(
        &mut self,
        operation: FloatBits,
        kind: FloatType,
        inputs: &[Operand],
    ) -> LowerResult<Operand> {
        let float = Ty::float(kind);
        let integer = match kind {
            FloatType::F16 => Ty::I16,
            FloatType::F32 => Ty::I32,
            FloatType::F64 => Ty::I64,
            FloatType::F128 => Ty::I128,
        };
        let slot = self.float_bridge_slot();
        self.store(float, inputs[0], slot);
        let a = self.load(integer, slot);
        let b = inputs.get(1).map(|&value| {
            self.store(float, value, slot);
            self.load(integer, slot)
        });
        let encoding = crate::numeric::float::encoding(kind);
        let sign = self.int(encoding.sign);
        let magnitude = self.int(encoding.sign - 1);
        let a_magnitude = self.binary(Binary::And, integer, a, magnitude);
        let bits = match operation {
            FloatBits::Absolute => a_magnitude,
            FloatBits::CopySign => {
                let b_sign = self.binary(
                    Binary::And,
                    integer,
                    b.ok_or(Missing("second floating-point operand"))?,
                    sign,
                );
                self.binary(Binary::Or, integer, a_magnitude, b_sign)
            }
            FloatBits::Extremum {
                maximum,
                propagate_nan,
            } => self.float_extremum_bits(
                integer,
                (a, b.ok_or(Missing("second floating-point operand"))?),
                (maximum, propagate_nan),
                &encoding,
                a_magnitude,
            ),
        };
        self.store(integer, bits, slot);
        Ok(self.load(float, slot))
    }

    fn float_extremum_bits(
        &mut self,
        ty: Ty,
        (a, b): (Operand, Operand),
        (maximum, propagate): (bool, bool),
        encoding: &crate::numeric::float::FloatEncoding,
        a_magnitude: Operand,
    ) -> Operand {
        let sign = self.int(encoding.sign);
        let magnitude = self.int(encoding.sign - 1);
        let b_magnitude = self.binary(Binary::And, ty, b, magnitude);
        let infinity = self.int(encoding.infinity);
        let a_nan = self.cmp(Cmp::UGt, ty, a_magnitude, infinity);
        let b_nan = self.cmp(Cmp::UGt, ty, b_magnitude, infinity);
        let shift = self.int(u128::from(ty.width() - 1));
        let mut key = |value| {
            let sign_fill = self.binary(Binary::Shr, ty, value, shift);
            let mask = self.binary(Binary::Or, ty, sign, sign_fill);
            self.binary(Binary::Xor, ty, value, mask)
        };
        let a_key = key(a);
        let b_key = key(b);
        let ordered = self.cmp(if maximum { Cmp::UGt } else { Cmp::ULt }, ty, a_key, b_key);
        let one = self.int(1);
        let choose_left = if propagate {
            let ordered_b = self.binary(Binary::Xor, Ty::I64, b_nan, one);
            let numeric = self.binary(Binary::And, Ty::I64, ordered_b, ordered);
            self.binary(Binary::Or, Ty::I64, a_nan, numeric)
        } else {
            let ordered_a = self.binary(Binary::Xor, Ty::I64, a_nan, one);
            let preferred = self.binary(Binary::Or, Ty::I64, b_nan, ordered);
            self.binary(Binary::And, Ty::I64, ordered_a, preferred)
        };
        let bits = super::simd::choose_lane(self, ty, choose_left, a, b);
        if !propagate {
            return bits;
        }
        let nan = self.binary(Binary::Or, Ty::I64, a_nan, b_nan);
        let nan = match ty.width() {
            128 => self.convert(Convert::ZExt, ty, Ty::I64, nan),
            64 => nan,
            _ => self.convert(Convert::Trunc, ty, Ty::I64, nan),
        };
        let shift = self.int(u128::from(encoding.quiet.trailing_zeros()));
        let quiet = self.binary(Binary::Shl, ty, nan, shift);
        self.binary(Binary::Or, ty, bits, quiet)
    }
}

impl Lower<'_> {
    pub(super) fn float_extremum_procedure(
        &mut self,
        symbol: Symbol,
        signature: TypeId,
        operation: SourceIntrinsic,
    ) -> LowerResult<Procedure> {
        let (math, format) = operation
            .float_math()
            .ok_or(Missing("floating-point intrinsic operation"))?;
        let inputs = [Operand::parameter(0), Operand::parameter(1)];
        let mut build = Builder::new(1);
        let value = build.float_bits(
            math.bits().ok_or(Missing("floating-point width"))?,
            format,
            &inputs,
        )?;
        build.end(End::Return(Some(value)));
        Ok(Procedure {
            symbol,
            signature: self.signature(signature)?,
            body: Some(build.body),
        })
    }

    pub(super) fn float_runtime_signature(
        &mut self,
        operation: Runtime,
    ) -> LowerResult<SignatureId> {
        let signatures = self.float_runtime.get_or_insert_with(Box::default);
        if let Some(&signature) = signatures.get(&operation) {
            return Ok(signature);
        }
        let (inputs, count, result) = operation.shape();
        let signature = self.program.signature(
            inputs[..count].iter().copied().map(Ty::foreign_scalar),
            result.foreign_scalar(),
            false,
        )?;
        signatures.insert(operation, signature);
        self.demand(Symbol::FloatRuntime(operation));
        Ok(signature)
    }

    fn float_runtime_call(
        &mut self,
        operation: Runtime,
        inputs: &[Operand],
        build: &mut Builder,
    ) -> LowerResult<Operand> {
        let signature = self.float_runtime_signature(operation)?;
        let (types, count, result) = operation.shape();
        let mut arguments = [inputs[0]; 3];
        for ((target, &ty), &value) in arguments.iter_mut().zip(&types[..count]).zip(inputs) {
            *target = build.pack_float(ty, value);
        }
        let result_value = build
            .call(
                Callee::Direct(Symbol::FloatRuntime(operation)),
                signature,
                result.foreign_scalar(),
                arguments[..count].iter().copied(),
            )
            .ok_or(Missing("floating-point runtime result"))?;
        Ok(build.unpack_float(result, result_value))
    }

    pub(super) fn float_math(
        &mut self,
        operation: FloatMath,
        kind: FloatType,
        inputs: &[Operand],
        build: &mut Builder,
    ) -> LowerResult<Operand> {
        if let Some(bits) = operation.bits() {
            return build.float_bits(bits, kind, inputs);
        }
        if kind != FloatType::F16 {
            return self.float_runtime_call(Runtime::Math(operation, kind), inputs, build);
        }
        // Widen fused half arithmetic enough to avoid rounding a half-way
        // result before the final conversion. Other half math uses binary32.
        let wide = if operation == FloatMath::Fma {
            FloatType::F128
        } else {
            FloatType::F32
        };
        let mut args = [inputs[0]; 3];
        for (index, (&input, slot)) in inputs.iter().zip(args.iter_mut()).enumerate() {
            *slot = if index == 1 && operation == FloatMath::PowI {
                input
            } else {
                self.float_runtime_call(Runtime::Convert(kind, wide), &[input], build)?
            };
        }
        let value =
            self.float_runtime_call(Runtime::Math(operation, wide), &args[..inputs.len()], build)?;
        self.float_runtime_call(Runtime::Convert(wide, kind), &[value], build)
    }

    pub(super) fn float_binary(
        &mut self,
        op: BinaryOp,
        ty: Ty,
        a: Operand,
        b: Operand,
        build: &mut Builder,
    ) -> LowerResult<Operand> {
        use BinaryOp::{Add, Div, Eq, Ge, Gt, Le, Lt, Mul, Ne, Rem, Sub};
        let half = ty == Ty::F16;
        let (ty, a, b) = if half {
            let a = self.float_convert(Ty::F16, Ty::F32, a, build)?;
            let b = self.float_convert(Ty::F16, Ty::F32, b, build)?;
            (Ty::F32, a, b)
        } else {
            (ty, a, b)
        };
        if ty != Ty::F128 {
            let result = if op == Rem {
                let (symbol, signature) = self.remainder(ty)?;
                build
                    .call(Callee::Direct(symbol), signature, ty, [a, b])
                    .ok_or(Missing("remainder result"))?
            } else {
                build.scalar_binary(op, (ty, true), ty, a, b)
            };
            return Ok(if half && !matches!(op, Eq | Ne | Lt | Le | Gt | Ge) {
                self.float_convert(Ty::F32, Ty::F16, result, build)?
            } else {
                result
            });
        }
        if let Some(cmp) = super::scalar::comparison(op, true) {
            let kind = match op {
                Eq | Ne => QuadCompare::Equal,
                Lt | Le => QuadCompare::Less,
                Gt | Ge => QuadCompare::Greater,
                _ => unreachable!(),
            };
            let order = self.float_runtime_call(Runtime::QuadCompare(kind), &[a, b], build)?;
            let zero = build.int(0);
            let flag = build.cmp(cmp, Ty::I32, order, zero);
            return Ok(build.convert(Convert::Trunc, Ty::I1, Ty::I64, flag));
        }
        let kind = match op {
            Add => QuadBinary::Add,
            Sub => QuadBinary::Sub,
            Mul => QuadBinary::Mul,
            Div => QuadBinary::Div,
            Rem => QuadBinary::Rem,
            _ => unreachable!(),
        };
        self.float_runtime_call(Runtime::QuadBinary(kind), &[a, b], build)
    }

    pub(super) fn float_cast(
        &mut self,
        cast: Cast,
        from: ScalarType,
        to: ScalarType,
        value: Operand,
        build: &mut Builder,
    ) -> LowerResult<Operand> {
        Ok(match cast {
            Cast::FloatToFloat => self.float_convert(from.0, to.0, value, build)?,
            Cast::IntegerToFloat if to.0 == Ty::F16 => {
                let exact = build.scalar_cast(cast, (Ty::F64, true), from, value);
                self.float_convert(Ty::F64, Ty::F16, exact, build)?
            }
            Cast::IntegerToFloat => {
                let signed = from.1;
                let ty = integer_runtime_type(from.0, signed);
                let value = build.scalar_cast(Cast::IntegerToInteger, (ty, signed), from, value);
                self.float_runtime_call(Runtime::IntToQuad(ty, signed), &[value], build)?
            }
            Cast::FloatToInteger => self.float_to_integer(from.0, to, value, false, build)?,
            _ => unreachable!("wide-float cast requires a float conversion"),
        })
    }

    fn float_convert(
        &mut self,
        from: Ty,
        to: Ty,
        value: Operand,
        build: &mut Builder,
    ) -> LowerResult<Operand> {
        if from == to {
            return Ok(value);
        }
        self.float_runtime_call(
            Runtime::Convert(
                from.float_kind()
                    .ok_or(Missing("floating-point conversion type"))?,
                to.float_kind()
                    .ok_or(Missing("floating-point conversion type"))?,
            ),
            &[value],
            build,
        )
    }

    pub(super) fn float_to_integer(
        &mut self,
        from: Ty,
        (to, signed): ScalarType,
        value: Operand,
        unchecked: bool,
        build: &mut Builder,
    ) -> LowerResult<Operand> {
        let (from, value) = if from == Ty::F16 {
            (Ty::F32, self.float_convert(Ty::F16, Ty::F32, value, build)?)
        } else {
            (from, value)
        };
        if from != Ty::F128 {
            if unchecked {
                let how = if signed {
                    Convert::FPToSI
                } else {
                    Convert::FPToUI
                };
                return Ok(build.convert(how, to, from, value));
            }
            return Ok(build.scalar_cast(Cast::FloatToInteger, (to, signed), (from, true), value));
        }
        let runtime_ty = integer_runtime_type(to, signed);
        if unchecked {
            let raw =
                self.float_runtime_call(Runtime::QuadToInt(runtime_ty, signed), &[value], build)?;
            return Ok(build.scalar_cast(
                Cast::IntegerToInteger,
                (to, signed),
                (runtime_ty, signed),
                raw,
            ));
        }
        self.saturating_quad_cast((to, signed), runtime_ty, value, build)
    }

    fn saturating_quad_cast(
        &mut self,
        (to, signed): ScalarType,
        runtime_ty: Ty,
        value: Operand,
        build: &mut Builder,
    ) -> LowerResult<Operand> {
        let zero = build.int(0);
        let magnitude_mask = build.int(u128::MAX >> 1);
        let magnitude = build.binary(Binary::And, Ty::I128, value, magnitude_mask);
        let negative = build.cmp(Cmp::Lt, Ty::I128, value, zero);
        let infinity = build.int(0x7fff_u128 << 112);
        let nan = build.cmp(Cmp::UGt, Ty::I128, magnitude, infinity);
        let power = to.width() - u32::from(signed);
        let ceiling = build.int((16383u128 + u128::from(power)) << 112);
        let overflow = build.cmp(Cmp::UGe, Ty::I128, magnitude, ceiling);
        let slot = build.slot(to);
        let finite = build.allocate_block();
        let saturated = build.allocate_block();
        let convert = build.allocate_block();
        let done = build.allocate_block();
        let zero_result = if signed {
            nan
        } else {
            build.binary(Binary::Or, Ty::I64, nan, negative)
        };
        build.store(to, zero, slot);
        build.end(End::Branch(zero_result, done, finite));
        build.current = finite;
        build.end(End::Branch(overflow, saturated, convert));
        build.current = saturated;
        let max = build.int(u128::MAX >> (128 - power));
        let limit = if signed {
            let sign = build.convert(Convert::TruncExact, Ty::I1, Ty::I64, negative);
            let mask = build.convert(Convert::SExt, to, Ty::I1, sign);
            build.binary(Binary::Xor, to, max, mask)
        } else {
            max
        };
        build.store(to, limit, slot);
        build.end(End::Jump(done));
        build.current = convert;
        let raw =
            self.float_runtime_call(Runtime::QuadToInt(runtime_ty, signed), &[value], build)?;
        let value = build.scalar_cast(
            Cast::IntegerToInteger,
            (to, signed),
            (runtime_ty, signed),
            raw,
        );
        build.store(to, value, slot);
        build.end(End::Jump(done));
        build.current = done;
        Ok(build.load(to, slot))
    }
}

fn integer_runtime_type(ty: Ty, signed: bool) -> Ty {
    match ty.width() {
        64 => Ty::I64,
        128 => Ty::I128,
        _ if signed => Ty::I32,
        _ => Ty::U32,
    }
}

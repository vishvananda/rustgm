use crate::syntax::{BinaryOp, UnaryOp};

use super::Cast;
use super::model::{Binary, Builder, Cmp, Convert, End, Operand, Ty, Unary};
use crate::names::source_bindings::Role;

impl super::Lower<'_> {
    pub(super) fn scalar_panic_targets(
        &mut self,
        source: (&super::Body, super::super::NodeId, super::ValueId),
        operator: BinaryOp,
        build: &mut Builder,
    ) -> super::LowerResult<[Option<super::unwind::RuntimeCall>; 2]> {
        let (primary, overflow) = match operator {
            BinaryOp::Add => (Role::PanicAddOverflow, None),
            BinaryOp::Sub => (Role::PanicSubOverflow, None),
            BinaryOp::Mul => (Role::PanicMulOverflow, None),
            BinaryOp::Div => (Role::PanicDivZero, Some(Role::PanicDivOverflow)),
            BinaryOp::Rem => (Role::PanicRemZero, Some(Role::PanicRemOverflow)),
            BinaryOp::Shl => (Role::PanicShlOverflow, None),
            BinaryOp::Shr => (Role::PanicShrOverflow, None),
            _ => return Ok([None; 2]),
        };
        let source = Some((source.0, source.1, Some(source.2)));
        Ok([
            self.runtime_panic(primary, source, build)?,
            overflow
                .map(|role| self.runtime_panic(role, source, build))
                .transpose()?
                .flatten(),
        ])
    }
}

pub(super) fn comparison(op: BinaryOp, signed: bool) -> Option<Cmp> {
    use BinaryOp::{Eq, Ge, Gt, Le, Lt, Ne};
    Some(match op {
        Eq => Cmp::Eq,
        Ne => Cmp::Ne,
        Lt => {
            if signed {
                Cmp::Lt
            } else {
                Cmp::ULt
            }
        }
        Le => {
            if signed {
                Cmp::Le
            } else {
                Cmp::ULe
            }
        }
        Gt => {
            if signed {
                Cmp::Gt
            } else {
                Cmp::UGt
            }
        }
        Ge => {
            if signed {
                Cmp::Ge
            } else {
                Cmp::UGe
            }
        }
        _ => return None,
    })
}

impl Builder {
    pub(super) fn panic_block(&mut self) -> super::BlockId {
        if let Some(block) = self.panic {
            block
        } else {
            let block = self.allocate_block();
            self.panic = Some(block);
            block
        }
    }

    pub(super) fn guard(&mut self, failure: Operand) {
        let panic = self.panic_block();
        let next = self.allocate_block();
        if self.unwind_protected {
            // This fallback abort is shared with checks outside the protected
            // region. Close this edge's handler scope before joining it.
            let failed = self.allocate_block();
            self.end(End::Branch(failure, failed, next));
            self.current = failed;
            self.body.insts.push(super::model::Inst::EhEnd);
            self.end(End::Jump(panic));
        } else {
            self.end(End::Branch(failure, panic, next));
        }
        self.current = next;
    }

    pub(super) fn scalar_unary(
        &mut self,
        op: UnaryOp,
        ty: Ty,
        value: Operand,
        literal: bool,
    ) -> Operand {
        let kind = match op {
            UnaryOp::Negate => {
                // Inference selected the literal magnitude in the context of
                // its minus, including the one spelling of the signed minimum.
                if !literal && !ty.is_float() && !self.wrapping {
                    let min = self.int(signed_min(ty));
                    let failure = self.cmp(Cmp::Eq, ty, value, min);
                    self.guard_with_runtime(failure, self.scalar_panics[0], []);
                }
                Unary::Neg
            }
            UnaryOp::Not if ty == Ty::I1 => Unary::Not,
            UnaryOp::Not => Unary::BitNot,
            _ => unreachable!("non-scalar unary operation"),
        };
        self.unary(kind, ty, value)
    }

    pub(super) fn scalar_binary(
        &mut self,
        op: BinaryOp,
        (ty, signed): (Ty, bool),
        right: Ty,
        a: Operand,
        b: Operand,
    ) -> Operand {
        use BinaryOp::{Add, BitAnd, BitOr, BitXor, Div, Mul, Rem, Shl, Shr, Sub};
        if let Some(comparison) = comparison(op, signed) {
            let flag = self.cmp(comparison, ty, a, b);
            return self.convert(Convert::Trunc, Ty::I1, Ty::I64, flag);
        }
        match op {
            Add | Sub if !ty.is_float() => self.add_sub(op == Add, ty, signed, a, b),
            Mul if !ty.is_float() => self.multiply(ty, signed, a, b),
            Div | Rem if !ty.is_float() => self.divide(op == Div, ty, signed, a, b),
            Shl | Shr => self.shift(op == Shl, ty, signed, right, a, b),
            _ => self.binary(
                match op {
                    Add => Binary::Add,
                    Sub => Binary::Sub,
                    Mul => Binary::Mul,
                    Div => Binary::Div,
                    BitAnd => Binary::And,
                    BitOr => Binary::Or,
                    BitXor => Binary::Xor,
                    _ => unreachable!("non-scalar binary operation"),
                },
                ty,
                a,
                b,
            ),
        }
    }

    fn add_sub(&mut self, add: bool, ty: Ty, signed: bool, a: Operand, b: Operand) -> Operand {
        if self.wrapping {
            return self.binary(if add { Binary::Add } else { Binary::Sub }, ty, a, b);
        }
        let (result, failure) = self.overflowing_add_sub((add, ty, signed), a, b);
        self.guard_with_runtime(failure, self.scalar_panics[0], []);
        result
    }

    pub(super) fn overflowing_add_sub(
        &mut self,
        (add, ty, signed): (bool, Ty, bool),
        a: Operand,
        b: Operand,
    ) -> (Operand, Operand) {
        let result = self.binary(if add { Binary::Add } else { Binary::Sub }, ty, a, b);
        let failure = if signed {
            // Addition overflows if the result flips both input signs.
            // Subtraction overflows if the inputs differ and the result flips a.
            let changed = self.binary(Binary::Xor, ty, a, result);
            let other = self.binary(Binary::Xor, ty, if add { result } else { a }, b);
            let both = self.binary(Binary::And, ty, changed, other);
            let zero = self.int(0);
            self.cmp(Cmp::Lt, ty, both, zero)
        } else if add {
            self.cmp(Cmp::ULt, ty, result, a)
        } else {
            self.cmp(Cmp::ULt, ty, a, b)
        };
        (result, failure)
    }

    fn multiply(&mut self, ty: Ty, signed: bool, a: Operand, b: Operand) -> Operand {
        if self.wrapping {
            return self.binary(Binary::Mul, ty, a, b);
        }
        if ty == Ty::I128 {
            return self.multiply_128(signed, a, b);
        }
        let (result, failure) = self.overflowing_mul(ty, signed, a, b);
        self.guard_with_runtime(failure, self.scalar_panics[0], []);
        result
    }

    pub(super) fn overflowing_mul(
        &mut self,
        ty: Ty,
        signed: bool,
        a: Operand,
        b: Operand,
    ) -> (Operand, Operand) {
        let wide = match ty.width() {
            8 => Ty::I16,
            16 => Ty::I32,
            32 => Ty::I64,
            64 => Ty::I128,
            128 => return self.overflowing_mul_128(signed, a, b),
            _ => unreachable!(),
        };
        let extend = if signed { Convert::SExt } else { Convert::ZExt };
        let a = self.convert(extend, wide, ty, a);
        let b = self.convert(extend, wide, ty, b);
        let product = self.binary(Binary::Mul, wide, a, b);
        let result = self.convert(Convert::Trunc, ty, wide, product);
        // The low word is already the wrapped result. For an unsigned
        // 64-bit product, only the high word determines overflow.
        let failure = if !signed && wide == Ty::I128 {
            let shift = self.int(64);
            let upper = self.binary(Binary::UShr, wide, product, shift);
            let zero = self.int(0);
            self.cmp(Cmp::Ne, wide, upper, zero)
        } else {
            let extended = self.convert(extend, wide, ty, result);
            self.cmp(Cmp::Ne, wide, product, extended)
        };
        (result, failure)
    }

    fn overflowing_mul_128(&mut self, signed: bool, a: Operand, b: Operand) -> (Operand, Operand) {
        let ty = Ty::I128;
        let result = self.binary(Binary::Mul, ty, a, b);
        let zero = self.int(0);
        let zero_divisor = self.cmp(Cmp::Eq, ty, b, zero);
        let unrepresentable = if signed {
            self.division_overflow(ty, result, b)
        } else {
            zero
        };
        let exception = self.binary(Binary::Or, Ty::I64, zero_divisor, unrepresentable);
        let flag = self.slot(Ty::I64);
        let skip = self.allocate_block();
        let divide = self.allocate_block();
        let done = self.allocate_block();
        self.end(End::Branch(exception, skip, divide));
        self.current = skip;
        self.store(Ty::I64, unrepresentable, flag);
        self.end(End::Jump(done));
        self.current = divide;
        let overflow = self.multiply_mismatch(signed, result, a, b);
        self.store(Ty::I64, overflow, flag);
        self.end(End::Jump(done));
        self.current = done;
        (result, self.load(Ty::I64, flag))
    }

    fn multiply_128(&mut self, signed: bool, a: Operand, b: Operand) -> Operand {
        let ty = Ty::I128;
        let result = self.binary(Binary::Mul, ty, a, b);
        if signed {
            self.guard_min_and_minus_one(ty, a, b, 0);
        }
        let zero = self.int(0);
        let nonzero = self.cmp(Cmp::Ne, ty, b, zero);
        let check = self.allocate_block();
        let done = self.allocate_block();
        self.end(End::Branch(nonzero, check, done));
        self.current = check;
        if signed {
            self.guard_min_and_minus_one(ty, b, a, 0);
        }
        let failure = self.multiply_mismatch(signed, result, a, b);
        self.guard_with_runtime(failure, self.scalar_panics[0], []);
        self.end(End::Jump(done));
        self.current = done;
        result
    }

    fn multiply_mismatch(
        &mut self,
        signed: bool,
        result: Operand,
        a: Operand,
        b: Operand,
    ) -> Operand {
        // A product that fits recovers the original factor with an exact division.
        let divided = self.binary(
            if signed { Binary::Div } else { Binary::UDiv },
            Ty::I128,
            result,
            b,
        );
        self.cmp(Cmp::Ne, Ty::I128, divided, a)
    }

    fn guard_min_and_minus_one(&mut self, ty: Ty, a: Operand, b: Operand, panic: usize) {
        let failure = self.division_overflow(ty, a, b);
        self.guard_with_runtime(failure, self.scalar_panics[panic], []);
    }

    fn division_overflow(&mut self, ty: Ty, a: Operand, b: Operand) -> Operand {
        let min = self.int(signed_min(ty));
        let left = self.cmp(Cmp::Eq, ty, a, min);
        let minus_one = self.int(width_mask(ty.width()));
        let right = self.cmp(Cmp::Eq, ty, b, minus_one);
        self.binary(Binary::And, Ty::I64, left, right)
    }

    fn divide(&mut self, div: bool, ty: Ty, signed: bool, a: Operand, b: Operand) -> Operand {
        let zero = self.int(0);
        let failure = self.cmp(Cmp::Eq, ty, b, zero);
        self.guard_with_runtime(failure, self.scalar_panics[0], []);
        if signed {
            self.guard_min_and_minus_one(ty, a, b, 1);
        }
        self.integer_division((div, ty, signed), a, b)
    }

    pub(super) fn integer_division(
        &mut self,
        (div, ty, signed): (bool, Ty, bool),
        a: Operand,
        b: Operand,
    ) -> Operand {
        let op = match (div, signed) {
            (true, true) => Binary::Div,
            (true, false) => Binary::UDiv,
            (false, true) => Binary::Mod,
            (false, false) => Binary::UMod,
        };
        self.binary(op, ty, a, b)
    }

    fn shift(
        &mut self,
        left: bool,
        ty: Ty,
        signed: bool,
        right: Ty,
        a: Operand,
        b: Operand,
    ) -> Operand {
        if self.wrapping {
            // rustc's unchecked shift masks the amount to the width.
            let mask = self.int(u128::from(ty.width() - 1));
            let amount = self.binary(Binary::And, right, b, mask);
            return self.integer_shift((left, ty, signed, right), a, amount);
        }
        // Negative amounts also fail this unsigned comparison at the original
        // width. Check before any conversion can discard upper bits.
        let width = self.int(u128::from(ty.width()));
        let failure = self.cmp(Cmp::UGe, right, b, width);
        self.guard_with_runtime(failure, self.scalar_panics[0], []);
        self.integer_shift((left, ty, signed, right), a, b)
    }

    pub(super) fn integer_shift(
        &mut self,
        (left, ty, signed, right): (bool, Ty, bool, Ty),
        a: Operand,
        b: Operand,
    ) -> Operand {
        let amount = self.integer_cast(ty, right, false, b);
        let op = match (left, signed) {
            (true, _) => Binary::Shl,
            (false, true) => Binary::Shr,
            (false, false) => Binary::UShr,
        };
        self.binary(op, ty, a, amount)
    }

    pub(super) fn scalar_cast(
        &mut self,
        kind: Cast,
        to: (Ty, bool),
        from: (Ty, bool),
        value: Operand,
    ) -> Operand {
        let (to_ty, to_signed) = to;
        let (from_ty, from_signed) = from;
        match kind {
            // A canonical i1 already has zero upper bits in its byte.
            Cast::BoolToInteger if matches!(to_ty, Ty::I8 | Ty::U8) => self.copy(to_ty, value),
            Cast::IntegerToInteger | Cast::BoolToInteger | Cast::CharToInteger | Cast::U8ToChar => {
                self.integer_cast(to_ty, from_ty, from_signed, value)
            }
            Cast::IntegerToFloat => {
                let op = if from_signed {
                    Convert::SIToFP
                } else {
                    Convert::UIToFP
                };
                self.convert(op, to_ty, from_ty, value)
            }
            Cast::FloatToInteger => self.saturate(to_ty, to_signed, from_ty, value),
            Cast::FloatToFloat if to_ty == from_ty => value,
            Cast::FloatToFloat => {
                let op = if to_ty == Ty::F64 {
                    Convert::FPExt
                } else {
                    Convert::FPTrunc
                };
                self.convert(op, to_ty, from_ty, value)
            }
            Cast::IntegerToPointer => {
                let address = self.integer_cast(Ty::I64, from_ty, from_signed, value);
                self.copy(Ty::Ptr, address)
            }
            Cast::PointerToInteger => {
                let address = self.copy(Ty::I64, value);
                self.integer_cast(to_ty, Ty::I64, false, address)
            }
            _ => unreachable!("this conversion requires type-directed lowering"),
        }
    }

    fn integer_cast(&mut self, to: Ty, from: Ty, signed: bool, value: Operand) -> Operand {
        use std::cmp::Ordering;

        if to == from {
            return value;
        }

        let conversion = match to.width().cmp(&from.width()) {
            Ordering::Less => Convert::Trunc,
            Ordering::Equal => return self.copy(to, value),
            Ordering::Greater if signed => Convert::SExt,
            Ordering::Greater => Convert::ZExt,
        };
        self.convert(conversion, to, from, value)
    }

    fn saturate(&mut self, to: Ty, signed: bool, from: Ty, value: Operand) -> Operand {
        let slot = self.slot(to);
        let nan = self.allocate_block();
        let non_nan = self.allocate_block();
        let high = self.allocate_block();
        let below_high = self.allocate_block();
        let low = self.allocate_block();
        let in_range = self.allocate_block();
        let done = self.allocate_block();

        let exponent = to.width() - u32::from(signed);
        // Construct the exact power of two in the source format. For
        // f32 to u128 the exclusive upper bound encodes positive infinity.
        let (bias, fraction, sign) = match from {
            Ty::F32 => (127, 23, 31),
            Ty::F64 => (1023, 52, 63),
            _ => unreachable!(),
        };
        let ceiling = u128::from(bias + exponent) << fraction;
        let lower = if signed {
            ceiling | (1_u128 << sign)
        } else {
            0
        };

        let is_nan = self.cmp(Cmp::Ne, from, value, value);
        self.end(End::Branch(is_nan, nan, non_nan));
        self.current = nan;
        let zero = self.int(0);
        self.store(to, zero, slot);
        self.end(End::Jump(done));

        self.current = non_nan;
        let ceiling = self.literal(from, ceiling);
        let overflow = self.cmp(Cmp::Ge, from, value, ceiling);
        self.end(End::Branch(overflow, high, below_high));
        self.current = high;
        let maximum = self.int(width_mask(exponent));
        self.store(to, maximum, slot);
        self.end(End::Jump(done));

        self.current = below_high;
        let lower = self.literal(from, lower);
        let underflow = self.cmp(Cmp::Le, from, value, lower);
        self.end(End::Branch(underflow, low, in_range));
        self.current = low;
        let minimum = self.int(if signed { signed_min(to) } else { 0 });
        self.store(to, minimum, slot);
        self.end(End::Jump(done));

        self.current = in_range;
        let op = if signed {
            Convert::FPToSI
        } else {
            Convert::FPToUI
        };
        let converted = self.convert(op, to, from, value);
        self.store(to, converted, slot);
        self.end(End::Jump(done));

        self.current = done;
        self.load(to, slot)
    }

    pub(super) fn scalar_literal(&mut self, ty: Ty, bits: u128) -> Operand {
        let (integer, infinity, quiet_nan) = match ty {
            Ty::F32 => (Ty::U32, 0x7f80_0000, 0x7fc0_0000),
            Ty::F64 => (Ty::I64, 0x7ff0_0000_0000_0000, 0x7ff8_0000_0000_0000),
            _ => return self.int(bits & width_mask(ty.width())),
        };
        if bits & width_mask(ty.width() - 1) > infinity && bits != quiet_nan {
            let slot = self.slot(ty);
            let raw = self.int(bits);
            self.store(integer, raw, slot);
            self.load(ty, slot)
        } else {
            let value = self.literal(ty, bits);
            if ty == Ty::F32 && bits == quiet_nan {
                // CPPGM's object optimizer can drop the exponent of a textual
                // f32 NaN passed directly to an inlined call. Give it a typed
                // temporary, which carries the same bits through inlining.
                self.copy(ty, value)
            } else {
                value
            }
        }
    }
}

fn signed_min(ty: Ty) -> u128 {
    1 << (ty.width() - 1)
}

fn width_mask(width: u32) -> u128 {
    u128::MAX >> (128 - width)
}

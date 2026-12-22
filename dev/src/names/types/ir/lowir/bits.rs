use super::model::{Binary, Cmp, Convert, Unary};
use super::simd::choose_lane;
use super::{Builder, Cast, End, Lower, Operand, Procedure, Symbol, Ty, TypeId};
use crate::names::source_bindings::IntBits;
use crate::names::types::ir::lowir::LowerResult;

impl Lower<'_> {
    pub(super) fn integer_bits_procedure(
        &mut self,
        symbol: Symbol,
        signature: TypeId,
        operation: IntBits,
    ) -> LowerResult<Procedure> {
        let signature = self.signature(signature)?;
        let abi = &self.program.signatures[signature.index()];
        let input = self.program.params(abi)[0];
        let mut build = Builder::new(1);
        let result = lower(
            &mut build,
            operation,
            input,
            input,
            Operand::parameter(0),
            false,
        );
        // An equal-width signed/unsigned result may use a different LowIR
        // scalar view. Preserve every bit under the declaration's ABI.
        let result = if input == abi.result {
            result
        } else {
            build.copy(abi.result, result)
        };
        build.end(End::Return(Some(result)));
        Ok(Procedure {
            symbol,
            signature,
            body: Some(build.body),
        })
    }
}

pub(super) fn lower(
    build: &mut Builder,
    operation: IntBits,
    ty: Ty,
    result: Ty,
    value: Operand,
    nonzero: bool,
) -> Operand {
    match operation {
        IntBits::SwapBytes => byte_swap(build, ty, value),
        IntBits::Reverse => reverse_bits(build, ty, value),
        IntBits::LeadingZeros => count_zeros(build, ty, result, value, true, nonzero),
        IntBits::TrailingZeros => count_zeros(build, ty, result, value, false, nonzero),
        IntBits::Population => {
            let count = count_ones(build, ty, value);
            build.scalar_cast(Cast::IntegerToInteger, (result, false), (ty, false), count)
        }
    }
}

pub(super) fn lower_simd(
    build: &mut Builder,
    operation: IntBits,
    ty: Ty,
    value: Operand,
) -> Operand {
    let work = match ty.width() {
        8 => Ty::U8,
        16 => Ty::U16,
        32 => Ty::U32,
        _ => ty,
    };
    let mut value = if work == ty {
        value
    } else {
        build.copy(work, value)
    };
    let bits = match operation {
        IntBits::LeadingZeros => {
            let mut stride = 1;
            while stride < work.width() {
                let shift = build.int(stride.into());
                let high = build.binary(Binary::UShr, work, value, shift);
                value = build.binary(Binary::Or, work, value, high);
                stride *= 2;
            }
            let unset = build.unary(Unary::BitNot, work, value);
            count_ones(build, work, unset)
        }
        IntBits::TrailingZeros => {
            let one = build.int(1);
            let below = build.binary(Binary::Sub, work, value, one);
            let unset = build.unary(Unary::BitNot, work, value);
            let bits = build.binary(Binary::And, work, unset, below);
            count_ones(build, work, bits)
        }
        IntBits::Population => count_ones(build, work, value),
        IntBits::SwapBytes | IntBits::Reverse => {
            let mut stride = if matches!(operation, IntBits::SwapBytes) {
                8
            } else {
                1
            };
            while stride < work.width() {
                let mask = build.int((u128::MAX >> (128 - work.width())) / ((1u128 << stride) + 1));
                let shift = build.int(stride.into());
                let high = build.binary(Binary::UShr, work, value, shift);
                let high = build.binary(Binary::And, work, high, mask);
                let low = build.binary(Binary::And, work, value, mask);
                let low = build.binary(Binary::Shl, work, low, shift);
                value = build.binary(Binary::Or, work, low, high);
                stride *= 2;
            }
            value
        }
    };
    if work == ty {
        bits
    } else {
        build.copy(ty, bits)
    }
}

fn halves(build: &mut Builder, value: Operand) -> (Operand, Operand) {
    let shift = build.int(64);
    let high = build.binary(Binary::UShr, Ty::I128, value, shift);
    (
        build.convert(Convert::Trunc, Ty::I64, Ty::I128, high),
        build.convert(Convert::Trunc, Ty::I64, Ty::I128, value),
    )
}

fn byte_swap(build: &mut Builder, ty: Ty, value: Operand) -> Operand {
    match ty {
        Ty::I8 | Ty::U8 => value,
        Ty::U16 | Ty::U32 => {
            let machine = if ty == Ty::U16 { Ty::I16 } else { Ty::I32 };
            let value = build.copy(machine, value);
            let swapped = build.unary(Unary::Bswap, machine, value);
            build.copy(ty, swapped)
        }
        Ty::I128 => {
            let (high, low) = halves(build, value);
            let high = build.unary(Unary::Bswap, Ty::I64, high);
            let low = build.unary(Unary::Bswap, Ty::I64, low);
            let result_low = build.convert(Convert::ZExt, ty, Ty::I64, high);
            let result_high = build.convert(Convert::ZExt, ty, Ty::I64, low);
            let shift = build.int(64);
            let result_high = build.binary(Binary::Shl, ty, result_high, shift);
            build.binary(Binary::Or, ty, result_high, result_low)
        }
        _ => build.unary(Unary::Bswap, ty, value),
    }
}

fn reverse_bits(build: &mut Builder, ty: Ty, mut value: Operand) -> Operand {
    let mut stride = 1;
    while stride < 8 {
        let mask = build.int((u128::MAX >> (128 - ty.width())) / ((1 << stride) + 1));
        let shift = build.int(stride);
        let low = build.binary(Binary::And, ty, value, mask);
        let low = build.binary(Binary::Shl, ty, low, shift);
        let high = build.binary(Binary::UShr, ty, value, shift);
        let high = build.binary(Binary::And, ty, high, mask);
        value = build.binary(Binary::Or, ty, low, high);
        stride *= 2;
    }
    byte_swap(build, ty, value)
}

fn count_zeros(
    build: &mut Builder,
    ty: Ty,
    output: Ty,
    value: Operand,
    leading: bool,
    nonzero: bool,
) -> Operand {
    let op = if leading { Unary::Clz } else { Unary::Ctz };
    let width = ty.width();
    let (scan, count) = if width < 64 {
        // Widen *unsigned* even for a signed input. A marker just beyond
        // the scanned bits gives the original width for zero, without a
        // compare and correction. CLZ needs room on the low side.
        let scan = if width < 32 { Ty::U32 } else { Ty::I64 };
        let wide = build.convert(Convert::ZExt, scan, ty, value);
        let marked = if nonzero {
            wide
        } else if leading {
            let one = build.int(1);
            let shifted = build.binary(Binary::Shl, scan, wide, one);
            build.binary(Binary::Or, scan, shifted, one)
        } else {
            let marker = build.int(1 << width);
            build.binary(Binary::Or, scan, wide, marker)
        };
        let mut result = build.unary(op, scan, marked);
        if leading {
            let padding = scan.width() - width - u32::from(!nonzero);
            let padding = build.int(u128::from(padding));
            result = build.binary(Binary::Sub, scan, result, padding);
        }
        (scan, result)
    } else {
        let (word, empty_half) = if ty == Ty::I128 {
            let (high, low) = halves(build, value);
            let (first, second) = if leading { (high, low) } else { (low, high) };
            let zero = build.int(0);
            let empty = build.cmp(Cmp::Eq, Ty::I64, first, zero);
            (
                choose_lane(build, Ty::I64, empty, second, first),
                Some(empty),
            )
        } else {
            (value, None)
        };
        // A nonzero 128-bit operand also guarantees a nonzero selected
        // word. Otherwise mark its far bit and restore the hidden count.
        let mut result = if nonzero {
            build.unary(op, Ty::I64, word)
        } else {
            let sentinel = build.int(if leading { 1 } else { 1 << 63 });
            let marked = build.binary(Binary::Or, Ty::I64, word, sentinel);
            let count = build.unary(op, Ty::I64, marked);
            let zero = build.int(0);
            let empty = build.cmp(Cmp::Eq, Ty::I64, word, zero);
            build.binary(Binary::Add, Ty::I64, count, empty)
        };
        if let Some(empty_half) = empty_half {
            let six = build.int(6);
            let extra = build.binary(Binary::Shl, Ty::I64, empty_half, six);
            result = build.binary(Binary::Add, Ty::I64, result, extra);
        }
        (Ty::I64, result)
    };
    build.scalar_cast(
        Cast::IntegerToInteger,
        (output, false),
        (scan, false),
        count,
    )
}

fn count_ones(build: &mut Builder, ty: Ty, mut value: Operand) -> Operand {
    let width = ty.width();
    let mut shift = 1;
    while shift < width {
        let bits = (u128::MAX >> (128 - width)) / ((1u128 << shift) + 1);
        let amount = build.int(shift.into());
        let mask = build.int(bits);
        let high = build.binary(Binary::UShr, ty, value, amount);
        let high = build.binary(Binary::And, ty, high, mask);
        let low = build.binary(Binary::And, ty, value, mask);
        value = build.binary(Binary::Add, ty, low, high);
        shift *= 2;
    }
    value
}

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
        let result = lower(&mut build, operation, input, input, Operand::parameter(0));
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
) -> Operand {
    match operation {
        IntBits::SwapBytes => byte_swap(build, ty, value),
        IntBits::Reverse => reverse_bits(build, ty, value),
        IntBits::LeadingZeros => count_zeros(build, ty, result, value, true),
        IntBits::TrailingZeros => count_zeros(build, ty, result, value, false),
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

fn count_zeros(build: &mut Builder, ty: Ty, output: Ty, value: Operand, leading: bool) -> Operand {
    let narrow = ty.width() < 32;
    let (scan, value, empty_half) = if ty == Ty::I128 {
        let (high, low) = halves(build, value);
        let (first, second) = if leading { (high, low) } else { (low, high) };
        let zero = build.int(0);
        let empty = build.cmp(Cmp::Eq, Ty::I64, first, zero);
        (
            Ty::I64,
            choose_lane(build, Ty::I64, empty, second, first),
            Some(empty),
        )
    } else if narrow {
        (
            Ty::I32,
            build.convert(Convert::ZExt, Ty::I32, ty, value),
            None,
        )
    } else {
        (ty, value, None)
    };

    // Keep LowIR scans away from zero. A sentinel at the unused end of a
    // nonzero value leaves the result unchanged.
    let sentinel = if leading {
        1
    } else {
        1 << if narrow { ty.width() } else { scan.width() - 1 }
    };
    let sentinel = build.int(sentinel);
    let seeded = build.binary(Binary::Or, scan, value, sentinel);
    let mut result = build.unary(if leading { Unary::Clz } else { Unary::Ctz }, scan, seeded);
    if leading || !narrow {
        let zero = build.int(0);
        let empty = build.cmp(Cmp::Eq, scan, value, zero);
        let empty = build.scalar_cast(
            Cast::IntegerToInteger,
            (scan, false),
            (Ty::I64, false),
            empty,
        );
        result = build.binary(Binary::Add, scan, result, empty);
    }
    if narrow && leading {
        let padding = build.int(u128::from(scan.width() - ty.width()));
        result = build.binary(Binary::Sub, scan, result, padding);
    }
    if let Some(empty_half) = empty_half {
        let six = build.int(6);
        let extra = build.binary(Binary::Shl, scan, empty_half, six);
        result = build.binary(Binary::Add, scan, result, extra);
    }
    build.scalar_cast(
        Cast::IntegerToInteger,
        (output, false),
        (scan, false),
        result,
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

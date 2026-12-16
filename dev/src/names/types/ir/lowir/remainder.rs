use super::BlockId;
use super::model::{Binary, Builder, Cmp, Convert, End, Function, Operand, Slot, Ty, Unary};

pub(super) fn build(float: Ty) -> Function {
    let (fraction_bits, exponent_bits, integer, quiet_nan) = match float {
        Ty::F32 => (23, 8, Ty::U32, u128::from(f32::NAN.to_bits())),
        Ty::F64 => (52, 11, Ty::I64, u128::from(f64::NAN.to_bits())),
        _ => unreachable!(),
    };
    let word = Ty::I64;
    let [
        entry,
        invalid,
        compare,
        smaller,
        normalize,
        header,
        reduce,
        last_bit,
        zero,
        pack,
        normal,
        subnormal,
    ] = std::array::from_fn(BlockId::new);
    let mut ir = Builder::new(12);
    ir.current = entry;
    let significand = ir.slot(word);
    let exponent = ir.slot(word);
    let zero_bits = ir.slot(float);
    let normal_bits = ir.slot(float);
    let subnormal_bits = ir.slot(float);

    let left = Operand::parameter(0);
    let right = Operand::parameter(1);
    let a = widened_bits(&mut ir, integer, left);
    let b = widened_bits(&mut ir, integer, right);
    let sign_mask = ir.int(1 << (fraction_bits + exponent_bits));
    let sign = ir.binary(Binary::And, word, a, sign_mask);
    let magnitude_mask = ir.int((1 << (fraction_bits + exponent_bits)) - 1);
    let a = ir.binary(Binary::And, word, a, magnitude_mask);
    let b = ir.binary(Binary::And, word, b, magnitude_mask);
    let infinity = ir.int(((1 << exponent_bits) - 1) << fraction_bits);
    let invalid_left = ir.cmp(Cmp::UGe, word, a, infinity);
    let nan_right = ir.cmp(Cmp::UGt, word, b, infinity);
    let nil = ir.int(0);
    let zero_right = ir.cmp(Cmp::Eq, word, b, nil);
    let invalid_operands = ir.binary(Binary::Or, word, invalid_left, nan_right);
    let invalid_operands = ir.binary(Binary::Or, word, invalid_operands, zero_right);
    ir.end(End::Branch(invalid_operands, invalid, compare));

    ir.current = invalid;
    let nan = ir.literal(float, quiet_nan);
    ir.end(End::Return(Some(nan)));

    ir.current = compare;
    let unchanged = ir.cmp(Cmp::ULt, word, a, b);
    ir.end(End::Branch(unchanged, smaller, normalize));
    ir.current = smaller;
    ir.end(End::Return(Some(left)));

    // With a >= b > 0, both significands are nonzero. Align their leading
    // ones, treating subnormals as exponent 1 without an implicit bit.
    ir.current = normalize;
    let fraction_shift = ir.int(fraction_bits);
    let fraction_mask = ir.int((1 << fraction_bits) - 1);
    let leading_bias = ir.int(63 - fraction_bits);
    let (a, ae) = normalized(&mut ir, a, fraction_shift, fraction_mask, leading_bias, nil);
    let (b, be) = normalized(&mut ir, b, fraction_shift, fraction_mask, leading_bias, nil);
    ir.store(word, a, significand);
    ir.store(word, ae, exponent);
    ir.end(End::Jump(header));

    // Subtract one binary quotient digit, then advance to the next digit.
    // The significand in the loop is always less than twice the divisor's
    // significand after that alignment, so one trial subtraction suffices.
    ir.current = header;
    let a = ir.load(word, significand);
    let ae = ir.load(word, exponent);
    let more = ir.cmp(Cmp::Gt, word, ae, be);
    ir.end(End::Branch(more, reduce, last_bit));
    ir.current = reduce;
    let next = subtract_digit(&mut ir, a, b);
    let one = ir.int(1);
    let next = ir.binary(Binary::Shl, word, next, one);
    let next_exp = ir.binary(Binary::Sub, word, ae, one);
    ir.store(word, next, significand);
    ir.store(word, next_exp, exponent);
    ir.end(End::Jump(header));

    ir.current = last_bit;
    let rem = subtract_digit(&mut ir, a, b);
    let is_zero = ir.cmp(Cmp::Eq, word, rem, nil);
    ir.end(End::Branch(is_zero, zero, pack));
    ir.current = zero;
    return_bits(&mut ir, float, integer, sign, zero_bits);

    ir.current = pack;
    let (rem, exp) = normalize_significand(&mut ir, rem, ae, leading_bias);
    let is_normal = ir.cmp(Cmp::Gt, word, exp, nil);
    ir.end(End::Branch(is_normal, normal, subnormal));

    ir.current = normal;
    let fraction = ir.binary(Binary::And, word, rem, fraction_mask);
    let exp_field = ir.binary(Binary::Shl, word, exp, fraction_shift);
    let magnitude = ir.binary(Binary::Or, word, fraction, exp_field);
    let bits = ir.binary(Binary::Or, word, magnitude, sign);
    return_bits(&mut ir, float, integer, bits, normal_bits);

    ir.current = subnormal;
    let shift = ir.binary(Binary::Sub, word, one, exp);
    let magnitude = ir.binary(Binary::UShr, word, rem, shift);
    let bits = ir.binary(Binary::Or, word, magnitude, sign);
    return_bits(&mut ir, float, integer, bits, subnormal_bits);
    ir.body
}

fn widened_bits(ir: &mut Builder, integer: Ty, value: Operand) -> Operand {
    let bits = ir.copy(integer, value);
    if integer == Ty::I64 {
        bits
    } else {
        ir.convert(Convert::ZExt, Ty::I64, integer, bits)
    }
}

fn normalized(
    ir: &mut Builder,
    magnitude: Operand,
    fraction_shift: Operand,
    fraction_mask: Operand,
    leading_bias: Operand,
    zero: Operand,
) -> (Operand, Operand) {
    let ty = Ty::I64;
    let exponent = ir.binary(Binary::UShr, ty, magnitude, fraction_shift);
    let normal = ir.cmp(Cmp::Ne, ty, exponent, zero);
    let subnormal = ir.cmp(Cmp::Eq, ty, exponent, zero);
    let implicit = ir.binary(Binary::Shl, ty, normal, fraction_shift);
    let fraction = ir.binary(Binary::And, ty, magnitude, fraction_mask);
    let significand = ir.binary(Binary::Or, ty, fraction, implicit);
    let exponent = ir.binary(Binary::Add, ty, exponent, subnormal);
    normalize_significand(ir, significand, exponent, leading_bias)
}

fn normalize_significand(
    ir: &mut Builder,
    significand: Operand,
    exponent: Operand,
    leading_bias: Operand,
) -> (Operand, Operand) {
    let ty = Ty::I64;
    let leading = ir.unary(Unary::Clz, ty, significand);
    let shift = ir.binary(Binary::Sub, ty, leading, leading_bias);
    let significand = ir.binary(Binary::Shl, ty, significand, shift);
    let exponent = ir.binary(Binary::Sub, ty, exponent, shift);
    (significand, exponent)
}

fn subtract_digit(ir: &mut Builder, a: Operand, b: Operand) -> Operand {
    let ty = Ty::I64;
    let digit = ir.cmp(Cmp::UGe, ty, a, b);
    let subtract = ir.binary(Binary::Mul, ty, b, digit);
    ir.binary(Binary::Sub, ty, a, subtract)
}

fn return_bits(ir: &mut Builder, float: Ty, integer: Ty, bits: Operand, slot: Slot) {
    let bits = if integer == Ty::I64 {
        bits
    } else {
        ir.convert(Convert::Trunc, integer, Ty::I64, bits)
    };
    ir.store(integer, bits, slot);
    let value = ir.load(float, slot);
    ir.end(End::Return(Some(value)));
}

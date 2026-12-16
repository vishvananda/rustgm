// Decimal-to-IEEE conversion for formats without stable Rust FromStr support.

use std::cmp::Ordering;

use super::FloatType;
use crate::operator::BinaryOp;
use crate::source::Missing;

const PREFIX_DIGITS: usize = 38;
// An IEEE rounding midpoint is an integer of at most 114 bits times a
// power of two. The most negative power is -16495. Even after replacing
// that denominator with 5^16495 / 10^16495, it has fewer than 11600
// significant decimal digits. Positive powers fit well within that too.
const EXACT_DIGITS: usize = 11_600;

struct Format {
    fraction_bits: u8,
    bias: i32,
}

pub(crate) struct FloatEncoding {
    pub(crate) sign: u128,
    pub(crate) infinity: u128,
    pub(crate) quiet: u128,
}

pub(crate) fn encoding(kind: FloatType) -> FloatEncoding {
    let format = Format::new(kind);
    FloatEncoding {
        sign: format.sign_bit(),
        infinity: format.infinity(),
        quiet: 1 << (format.fraction_bits - 1),
    }
}

impl Format {
    fn infinity(&self) -> u128 {
        u128::from((2 * self.bias + 1).unsigned_abs()) << self.fraction_bits
    }
}

pub(crate) fn to_bits(spelling: &str, fraction_bits: u8, bias: i32) -> Result<u128, Missing> {
    let format = Format {
        fraction_bits,
        bias,
    };
    let (significand, exponent) = spelling.split_once(['e', 'E']).unwrap_or((spelling, ""));
    let Some(first) = significand.find(|ch: char| matches!(ch, '1'..='9')) else {
        return Ok(0);
    };
    let point = significand.find('.').unwrap_or(significand.len());
    let position = |offset| i64::try_from(offset).map_err(|_| Missing("decimal digit position"));
    let order = position(point)? - position(first)? - i64::from(first < point);
    let order = order.saturating_add(decimal_exponent(exponent));

    // Decimal orders containing the smallest rounding midpoint and infinity
    // threshold, respectively. Only orders strictly outside can return early.
    let (min, max) = if fraction_bits == 10 {
        (-8, 4)
    } else {
        (-4966, 4932)
    };
    if order < min {
        return Ok(0);
    }
    if order > max {
        return Ok(format.infinity());
    }
    let order = i32::try_from(order).map_err(|_| Missing("bounded decimal exponent"))?;

    let digits = || significand[first..].bytes().filter(|&byte| byte != b'.');
    let mut prefix = 0u128;
    let mut count = 0;
    let mut remaining = digits();
    for byte in remaining.by_ref().take(PREFIX_DIGITS) {
        prefix = prefix * 10 + u128::from(byte - b'0');
        count += 1;
    }
    let power = order + 1 - count;
    let sticky = remaining.any(|byte| byte != b'0');
    let tail = if sticky { Tail::Short } else { Tail::None };

    // The small workspace covers everyday magnitudes. The larger one covers
    // 5^5003 and the shifts needed for a 114-bit quotient or rounding compare.
    let rounded = if power.abs() <= 100 {
        round(Big::<8>::from(prefix), power, tail, &format)
    } else {
        round(Big::<192>::from(prefix), power, tail, &format)
    };
    if rounded.needs_more_digits {
        round_exact(digits().skip(PREFIX_DIGITS), prefix, order, &format)
    } else {
        Ok(rounded.bits)
    }
}

fn decimal_exponent(spelling: &str) -> i64 {
    let negative = spelling.starts_with('-');
    let mut value = 0i64;
    for byte in spelling.trim_start_matches(['+', '-']).bytes() {
        value = value
            .saturating_mul(10)
            .saturating_add(i64::from(byte - b'0'));
    }
    if negative { -value } else { value }
}

#[cold]
fn round_exact(
    mut remaining: impl Iterator<Item = u8>,
    prefix: u128,
    order: i32,
    format: &Format,
) -> Result<u128, Missing> {
    // At most 11600 decimal digits or 5^-power plus the quotient width.
    let mut numerator = Big::<608>::from(prefix);
    let mut count = PREFIX_DIGITS;
    let mut chunk = 0;
    let mut chunk_digits = 0;
    for digit in remaining.by_ref().take(EXACT_DIGITS - PREFIX_DIGITS) {
        chunk = chunk * 10 + u64::from(digit - b'0');
        count += 1;
        chunk_digits += 1;
        if chunk_digits == 19 {
            numerator.mul_add(10u64.pow(19), chunk);
            chunk = 0;
            chunk_digits = 0;
        }
    }
    if chunk_digits != 0 {
        numerator.mul_add(10u64.pow(chunk_digits), chunk);
    }
    // A midpoint cannot lie strictly between adjacent prefixes at this
    // precision. Discarded nonzero digits can only break an exact tie.
    let tail = if remaining.any(|digit| digit != b'0') {
        Tail::Bounded
    } else {
        Tail::None
    };
    let count = i32::try_from(count).map_err(|_| Missing("bounded decimal digit count"))?;
    Ok(round(numerator, order + 1 - count, tail, format).bits)
}

// Only a short decimal prefix can require another pass. Binary arithmetic
// and the bounded exact decimal conversion always produce final bits.
struct Rounded {
    bits: u128,
    needs_more_digits: bool,
}

impl Rounded {
    fn complete(bits: u128) -> Self {
        Self {
            bits,
            needs_more_digits: false,
        }
    }
}

#[derive(Clone, Copy)]
enum Tail {
    None,
    Short,
    Bounded,
}

fn round<const N: usize>(
    mut numerator: Big<N>,
    power: i32,
    tail: Tail,
    format: &Format,
) -> Rounded {
    // Build N/D * 2^power, with the power of five on just one side.
    let mut denominator = Big::from(1);
    if power >= 0 {
        numerator.mul_pow5(power.unsigned_abs());
    } else {
        denominator.mul_pow5(power.unsigned_abs());
    }
    round_ratio(numerator, denominator, power, tail, format)
}

fn round_ratio<const N: usize>(
    mut numerator: Big<N>,
    mut denominator: Big<N>,
    power: i32,
    tail: Tail,
    format: &Format,
) -> Rounded {
    if numerator.len == 0 {
        return Rounded::complete(0);
    }
    #[expect(
        clippy::cast_possible_truncation,
        clippy::cast_possible_wrap,
        reason = "the largest rounding workspace holds 608 limbs of 64 bits"
    )]
    let ratio_log = numerator.bits() as i32 - denominator.bits() as i32;
    let below = if ratio_log >= 0 {
        numerator.cmp_shifted(&denominator, ratio_log.unsigned_abs() as usize) == Ordering::Less
    } else {
        denominator.cmp_shifted(&numerator, ratio_log.unsigned_abs() as usize) == Ordering::Greater
    };
    let exponent = power + ratio_log - i32::from(below);
    if exponent > format.bias {
        return Rounded::complete(format.infinity());
    }

    // Scale to the unit of the final significand. Subnormals use the same
    // unit as the smallest normal, so they round in this division too.
    let min_normal = 1 - format.bias;
    if exponent < min_normal - i32::from(format.fraction_bits) - 1 {
        return Rounded::complete(0);
    }
    let shift = power + i32::from(format.fraction_bits) - exponent.max(min_normal);
    if shift >= 0 {
        numerator.shl(shift.unsigned_abs() as usize);
    } else {
        denominator.shl(shift.unsigned_abs() as usize);
    }
    let quotient = numerator.div_rem(&denominator);
    numerator.shl(1);
    let mut needs_more_digits = false;
    let up = match numerator.cmp_shifted(&denominator, 0) {
        Ordering::Greater => true,
        Ordering::Equal => quotient & 1 != 0 || !matches!(tail, Tail::None),
        Ordering::Less => {
            if matches!(tail, Tail::Short) {
                // The omitted tail changes the scaled value by less than
                // 2^113 / 10^37. A distance of at least 1/258 from the
                // midpoint is therefore sufficient to round the prefix.
                denominator.sub_shifted(&numerator, 0);
                needs_more_digits = denominator.cmp_shifted(&numerator, 7) != Ordering::Greater;
            }
            false
        }
    };
    let exponent_field = u128::from((exponent - min_normal).max(0).unsigned_abs());
    Rounded {
        bits: (exponent_field << format.fraction_bits) + quotient + u128::from(up),
        needs_more_digits,
    }
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "extract the low limb of a 128-bit product or bit pattern"
)]
fn low_word(value: u128) -> u64 {
    value as u64
}

#[expect(
    clippy::cast_possible_truncation,
    reason = "extract the low 32 IEEE bits from the scalar bit pattern"
)]
fn single(value: u128) -> f32 {
    f32::from_bits(value as u32)
}

// Limbs are little-endian and only the live prefix participates in arithmetic.
struct Big<const N: usize> {
    words: [u64; N],
    len: usize,
}

impl<const N: usize> Big<N> {
    fn from(value: u128) -> Self {
        let mut integer = Self {
            words: [0; N],
            len: 0,
        };
        integer.set_small(value);
        integer
    }

    fn set_small(&mut self, value: u128) {
        self.words[0] = low_word(value);
        self.words[1] = (value >> 64) as u64;
        self.len = if self.words[1] != 0 {
            2
        } else {
            usize::from(value != 0)
        };
    }

    fn small(&self) -> u128 {
        u128::from(self.word(0)) | (u128::from(self.word(1)) << 64)
    }

    fn word(&self, index: usize) -> u64 {
        self.words[..self.len].get(index).copied().unwrap_or(0)
    }

    fn bits(&self) -> usize {
        self.words[..self.len]
            .last()
            .map_or(0, |word| self.len * 64 - word.leading_zeros() as usize)
    }

    fn mul_add(&mut self, factor: u64, add: u64) {
        if factor == 0 {
            self.set_small(u128::from(add));
            return;
        }
        let mut carry = u128::from(add);
        for word in &mut self.words[..self.len] {
            carry += u128::from(*word) * u128::from(factor);
            *word = low_word(carry);
            carry >>= 64;
        }
        if carry != 0 {
            self.words[self.len] = low_word(carry);
            self.len += 1;
        }
    }

    fn mul_pow5(&mut self, power: u32) {
        for _ in 0..power / 27 {
            self.mul_add(5u64.pow(27), 0);
        }
        self.mul_add(5u64.pow(power % 27), 0);
    }

    fn shifted_word(&self, index: usize, shift: usize) -> u64 {
        let Some(index) = index.checked_sub(shift / 64) else {
            return 0;
        };
        let bits = shift % 64;
        let low = self.word(index) << bits;
        if bits == 0 || index == 0 {
            low
        } else {
            low | (self.word(index - 1) >> (64 - bits))
        }
    }

    fn shifted_len(&self, shift: usize) -> usize {
        if self.len == 0 {
            0
        } else {
            (self.bits() + shift).div_ceil(64)
        }
    }

    fn shl(&mut self, shift: usize) {
        if shift == 0 {
            return;
        }
        let len = self.shifted_len(shift);
        for index in (0..len).rev() {
            self.words[index] = self.shifted_word(index, shift);
        }
        self.len = len;
    }

    fn cmp_shifted(&self, other: &Self, shift: usize) -> Ordering {
        self.len.cmp(&other.shifted_len(shift)).then_with(|| {
            (0..self.len).rev().map(|index| self.words[index]).cmp(
                (0..self.len)
                    .rev()
                    .map(|index| other.shifted_word(index, shift)),
            )
        })
    }

    fn add_shifted(&mut self, other: &Self, shift: usize) {
        if other.len == 0 {
            return;
        }
        let len = self.len.max(other.shifted_len(shift));
        let mut carry = false;
        for index in 0..len {
            (self.words[index], carry) = self
                .word(index)
                .carrying_add(other.shifted_word(index, shift), carry);
        }
        self.len = len;
        if carry {
            self.words[self.len] = 1;
            self.len += 1;
        }
    }

    fn sub_shifted(&mut self, other: &Self, shift: usize) {
        let mut borrow = false;
        for index in shift / 64..self.len {
            (self.words[index], borrow) =
                self.words[index].borrowing_sub(other.shifted_word(index, shift), borrow);
        }
        debug_assert!(!borrow);
        self.len = self.words[..self.len]
            .iter()
            .rposition(|&word| word != 0)
            .map_or(0, |i| i + 1);
    }

    fn div_rem(&mut self, divisor: &Self) -> u128 {
        if self.len <= 2 && divisor.len <= 2 {
            let dividend = self.small();
            let divisor = divisor.small();
            let quotient = dividend / divisor;
            self.set_small(dividend % divisor);
            return quotient;
        }

        if divisor.len == 1 {
            // Bring down one word at a time. Scaling in round bounds the
            // final quotient to the target significand width.
            let divisor = u128::from(divisor.words[0]);
            let mut quotient = 0;
            let mut remainder = 0;
            for &word in self.words[..self.len].iter().rev() {
                let dividend = (remainder << 64) | u128::from(word);
                quotient = (quotient << 64) | (dividend / divisor);
                remainder = dividend % divisor;
            }
            self.set_small(remainder);
            return quotient;
        }

        let mut quotient = 0;
        let max_shift = self.bits().saturating_sub(divisor.bits());
        for shift in (0..=max_shift).rev() {
            if self.cmp_shifted(divisor, shift) != Ordering::Less {
                self.sub_shifted(divisor, shift);
                quotient |= 1u128 << shift;
            }
        }
        quotient
    }
}

impl Format {
    fn new(kind: FloatType) -> Self {
        let (fraction_bits, bias) = match kind {
            FloatType::F16 => (10, 15),
            FloatType::F32 => (23, 127),
            FloatType::F64 => (52, 1023),
            FloatType::F128 => (112, 16383),
        };
        Self {
            fraction_bits,
            bias,
        }
    }

    fn sign_bit(&self) -> u128 {
        u128::from((2 * self.bias + 2).unsigned_abs()) << self.fraction_bits
    }

    fn nan(&self) -> u128 {
        self.infinity() | 1 << (self.fraction_bits - 1)
    }

    fn round_binary(&self, numerator: Big<8>, denominator: u128, power: i32) -> u128 {
        round_ratio(numerator, Big::from(denominator), power, Tail::None, self).bits
    }

    fn decode(&self, bits: u128) -> Decoded {
        let sign = bits & self.sign_bit() != 0;
        let magnitude = bits & (self.sign_bit() - 1);
        let class = if magnitude >= self.infinity() {
            if magnitude == self.infinity() {
                Class::Infinite
            } else {
                Class::Nan
            }
        } else {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "removing the sign and fraction leaves at most 15 IEEE exponent bits"
            )]
            let exponent = (magnitude >> self.fraction_bits) as i32;
            let hidden = 1 << self.fraction_bits;
            Class::Finite {
                significant: (magnitude & (hidden - 1)) | if exponent != 0 { hidden } else { 0 },
                power: exponent.max(1) - self.bias - i32::from(self.fraction_bits),
            }
        };
        Decoded { sign, class }
    }
}

#[derive(Clone, Copy)]
enum Class {
    Nan,
    Infinite,
    Finite { significant: u128, power: i32 },
}

#[derive(Clone, Copy)]
struct Decoded {
    sign: bool,
    class: Class,
}

pub(crate) fn convert(from: FloatType, to: FloatType, bits: u128) -> u128 {
    let Decoded { sign, class } = Format::new(from).decode(bits);
    let target = Format::new(to);
    let bits = match class {
        Class::Nan => target.nan(),
        Class::Infinite => target.infinity(),
        Class::Finite { significant, power } => {
            target.round_binary(Big::from(significant), 1, power)
        }
    };
    bits | if sign { target.sign_bit() } else { 0 }
}

pub(crate) fn from_integer(kind: FloatType, negative: bool, magnitude: u128) -> u128 {
    let format = Format::new(kind);
    format.round_binary(Big::from(magnitude), 1, 0) | if negative { format.sign_bit() } else { 0 }
}

#[derive(Clone, Copy)]
pub(crate) enum IntegralRounding {
    Ceil,
    Floor,
    Away,
    Even,
    Trunc,
}

pub(crate) fn round_to_integral(kind: FloatType, bits: u128, mode: IntegralRounding) -> u128 {
    let format = Format::new(kind);
    let Decoded { sign, class } = format.decode(bits);
    let Class::Finite { significant, power } = class else {
        return if matches!(class, Class::Nan) {
            bits | (1 << (format.fraction_bits - 1))
        } else {
            bits
        };
    };
    if power >= 0 || significant == 0 {
        return bits;
    }
    let shift = power.unsigned_abs();
    let integer = significant.checked_shr(shift).unwrap_or(0);
    let fraction = significant - integer.checked_shl(shift).unwrap_or(0);
    let advance = match mode {
        IntegralRounding::Ceil => !sign && fraction != 0,
        IntegralRounding::Floor => sign && fraction != 0,
        IntegralRounding::Trunc => false,
        IntegralRounding::Away | IntegralRounding::Even => {
            let half = 1u128.checked_shl(shift - 1);
            half.is_some_and(|half| {
                fraction > half
                    || fraction == half
                        && (matches!(mode, IntegralRounding::Away) || integer & 1 != 0)
            })
        }
    };
    from_integer(kind, sign, integer + u128::from(advance))
}

pub(crate) fn fused_multiply_add(kind: FloatType, a: u128, b: u128, c: u128) -> u128 {
    use Class::{Finite, Infinite, Nan};

    match kind {
        FloatType::F32 => {
            return single(a).mul_add(single(b), single(c)).to_bits().into();
        }
        FloatType::F64 => {
            return f64::from_bits(low_word(a))
                .mul_add(f64::from_bits(low_word(b)), f64::from_bits(low_word(c)))
                .to_bits()
                .into();
        }
        FloatType::F16 | FloatType::F128 => {}
    }
    let format = Format::new(kind);
    let (a, b, extra) = (format.decode(a), format.decode(b), format.decode(c));
    let product_sign = a.sign ^ b.sign;
    let sign = |negative: bool| if negative { format.sign_bit() } else { 0 };

    let (mut product, product_power, mut addend, addend_power) =
        match (a.class, b.class, extra.class) {
            (Nan, _, _)
            | (_, Nan, _)
            | (_, _, Nan)
            | (Infinite, Finite { significant: 0, .. }, _)
            | (Finite { significant: 0, .. }, Infinite, _) => return format.nan(),
            (Infinite, _, Infinite) | (_, Infinite, Infinite) if product_sign != extra.sign => {
                return format.nan();
            }
            (Infinite, _, _) | (_, Infinite, _) => return sign(product_sign) | format.infinity(),
            (_, _, Infinite) => return c,
            (
                Finite {
                    significant: a,
                    power: ap,
                },
                Finite {
                    significant: b,
                    power: bp,
                },
                Finite {
                    significant: add,
                    power: cp,
                },
            ) => (
                multiply_significands(a, b),
                ap + bp,
                Big::<8>::from(add),
                cp,
            ),
        };
    if product.len == 0 {
        return if addend.len == 0 {
            sign(product_sign && extra.sign)
        } else {
            c
        };
    }
    if addend.len == 0 {
        return sign(product_sign) | format.round_binary(product, 1, product_power);
    }

    let difference = (product_power - addend_power).unsigned_abs() as usize;
    let wide = if product_power >= addend_power {
        product.bits()
    } else {
        addend.bits()
    };
    let opposite = product_sign != extra.sign;
    if wide + difference >= 512 {
        // The lower term lies below the dominant significand's least bit.
        // One fractional bit of the same sign breaks exactly the same ties.
        let (mut larger, power, negative) = if product_power >= addend_power {
            (product, product_power, product_sign)
        } else {
            (addend, addend_power, extra.sign)
        };
        larger.shl(2);
        if opposite {
            larger.sub_shifted(&Big::from(1), 0);
        } else {
            larger.add_shifted(&Big::from(1), 0);
        }
        return sign(negative) | format.round_binary(larger, 1, power - 2);
    }

    if product_power >= addend_power {
        product.shl(difference);
    } else {
        addend.shl(difference);
    }
    let (mut larger, smaller, negative) = if product.cmp_shifted(&addend, 0) == Ordering::Less {
        (addend, product, extra.sign)
    } else {
        (product, addend, product_sign)
    };
    if opposite {
        larger.sub_shifted(&smaller, 0);
        if larger.len == 0 {
            return 0;
        }
    } else {
        larger.add_shifted(&smaller, 0);
    }
    sign(negative) | format.round_binary(larger, 1, product_power.min(addend_power))
}

fn multiply_significands(a: u128, b: u128) -> Big<8> {
    let mut product = Big::from(a);
    product.mul_add(low_word(b), 0);
    let mut high = Big::from(a);
    high.mul_add((b >> 64) as u64, 0);
    product.add_shifted(&high, 64);
    product
}

pub(crate) fn truncate(kind: FloatType, bits: u128) -> (bool, u128) {
    let Decoded { sign, class } = Format::new(kind).decode(bits);
    let value = match class {
        Class::Nan => 0,
        Class::Infinite => u128::MAX,
        Class::Finite { significant, power } => {
            truncated_magnitude(significant, power).unwrap_or(u128::MAX)
        }
    };
    (sign, value)
}

pub(crate) fn truncate_finite(kind: FloatType, bits: u128) -> Option<(bool, u128)> {
    let Decoded { sign, class } = Format::new(kind).decode(bits);
    let Class::Finite { significant, power } = class else {
        return None;
    };
    Some((sign, truncated_magnitude(significant, power)?))
}

fn truncated_magnitude(significant: u128, power: i32) -> Option<u128> {
    if power < 0 {
        return Some(significant.checked_shr(power.unsigned_abs()).unwrap_or(0));
    }
    if significant == 0 {
        return Some(0);
    }
    let shift = power.unsigned_abs();
    (shift <= significant.leading_zeros()).then(|| significant << shift)
}

pub(crate) fn binary(op: BinaryOp, kind: FloatType, a: u128, b: u128) -> u128 {
    use BinaryOp::{Add, Div, Eq, Ge, Gt, Le, Lt, Mul, Ne, Rem, Sub};
    let format = Format::new(kind);
    let sign_bit = format.sign_bit();
    if matches!(op, Eq | Ne | Lt | Le | Gt | Ge) {
        let magnitude_a = a & (sign_bit - 1);
        let magnitude_b = b & (sign_bit - 1);
        let order = if magnitude_a > format.infinity() || magnitude_b > format.infinity() {
            None
        } else if magnitude_a | magnitude_b == 0 {
            Some(Ordering::Equal)
        } else {
            let ordered = |bits: u128| {
                if bits & sign_bit == 0 {
                    bits | sign_bit
                } else {
                    !bits & (sign_bit - 1)
                }
            };
            Some(ordered(a).cmp(&ordered(b)))
        };
        return u128::from(match op {
            Eq => order == Some(Ordering::Equal),
            Ne => order != Some(Ordering::Equal),
            Lt => order == Some(Ordering::Less),
            Le => matches!(order, Some(Ordering::Less | Ordering::Equal)),
            Gt => order == Some(Ordering::Greater),
            Ge => matches!(order, Some(Ordering::Greater | Ordering::Equal)),
            _ => unreachable!(),
        });
    }
    let b = if op == Sub { b ^ sign_bit } else { b };
    let left = format.decode(a);
    let right = format.decode(b);
    let xor_sign = if left.sign == right.sign { 0 } else { sign_bit };
    match (op, left.class, right.class) {
        (Add | Sub, Class::Infinite, Class::Infinite) if xor_sign != 0 => format.nan(),
        (_, Class::Nan, _)
        | (_, _, Class::Nan)
        | (Mul, Class::Infinite, Class::Finite { significant: 0, .. })
        | (Mul, Class::Finite { significant: 0, .. }, Class::Infinite)
        | (Div, Class::Infinite, Class::Infinite)
        | (Div, Class::Finite { significant: 0, .. }, Class::Finite { significant: 0, .. })
        | (Rem, Class::Infinite, _)
        | (Rem, _, Class::Finite { significant: 0, .. }) => format.nan(),
        (Add | Sub, Class::Infinite, _) | (Rem, _, Class::Infinite) => a,
        (Add | Sub, _, Class::Infinite) => b,
        (Mul | Div, Class::Infinite, _)
        | (Mul, _, Class::Infinite)
        | (Div, _, Class::Finite { significant: 0, .. }) => xor_sign | format.infinity(),
        (Div, _, Class::Infinite) => xor_sign,
        (
            op,
            Class::Finite {
                significant: lhs,
                power: lp,
            },
            Class::Finite {
                significant: rhs,
                power: rp,
            },
        ) => match op {
            Add | Sub => {
                if lhs == 0 && rhs == 0 {
                    return a & b;
                }
                if lhs == 0 {
                    return b;
                }
                if rhs == 0 {
                    return a;
                }
                let (large, small, shift, sign, large_bits) = if lp >= rp {
                    (lhs, rhs, lp.abs_diff(rp) as usize, left.sign, a)
                } else {
                    (rhs, lhs, lp.abs_diff(rp) as usize, right.sign, b)
                };
                if shift > usize::from(format.fraction_bits) + 3 {
                    return large_bits;
                }
                let mut large = Big::<8>::from(large);
                large.shl(shift);
                let mut small = Big::from(small);
                let (mut large, small, sign) = if large.cmp_shifted(&small, 0) == Ordering::Less {
                    std::mem::swap(&mut large, &mut small);
                    (large, small, sign ^ (xor_sign != 0))
                } else {
                    (large, small, sign)
                };
                if xor_sign == 0 {
                    large.add_shifted(&small, 0);
                } else {
                    large.sub_shifted(&small, 0);
                    if large.len == 0 {
                        return 0;
                    }
                }
                format.round_binary(large, 1, lp.min(rp)) | if sign { sign_bit } else { 0 }
            }
            Mul => xor_sign | format.round_binary(multiply_significands(lhs, rhs), 1, lp + rp),
            Div => xor_sign | format.round_binary(Big::from(lhs), rhs, lp - rp),
            Rem => {
                let (remainder, power) = if lp < rp {
                    let shift = lp.abs_diff(rp);
                    let Some(divisor) = rhs
                        .checked_shl(shift)
                        .filter(|_| shift <= rhs.leading_zeros())
                    else {
                        return a;
                    };
                    (lhs % divisor, lp)
                } else {
                    let mut remainder = lhs % rhs;
                    let mut shift = lp.abs_diff(rp);
                    let headroom = rhs.leading_zeros();
                    while remainder != 0 && shift > 0 {
                        let bits = headroom.min(shift);
                        remainder = (remainder << bits) % rhs;
                        shift -= bits;
                    }
                    (remainder, rp)
                };
                format.round_binary(Big::from(remainder), 1, power) | (a & sign_bit)
            }
            _ => unreachable!(),
        },
        _ => unreachable!(),
    }
}
